#!/usr/bin/env python3
"""Local-only POP3 + SMTP bridge for FreeDive bug reports (zero Gmail/external email needed).

Connect Flectar Mail or Thunderbird directly to:
  - POP3: 127.0.0.1:1110 (security: None)
  - SMTP: 127.0.0.1:1025 (security: None)
  - Email / Username: reports@freedive.local
  - Password: any non-empty string (e.g. freedive)

Incoming FreeDive reports (with screenshots & diagnostics) appear in your mail client
as messages from `Client 1`, `Client 2`, etc. Hitting Reply -> Send delivers your reply
straight back into the user's FreeDive Reports tab AND your Discord Forum thread.
"""

from __future__ import annotations

import asyncio
import base64
from datetime import datetime, timezone
from email import policy
from email.message import EmailMessage
from email.parser import BytesParser
from email.utils import format_datetime, formataddr
import html
import json
import os
from pathlib import Path
import re
import signal
import sys
import time
from typing import Any

import httpx

ENV_FILE = Path.home() / ".config" / "freedive" / "report-inbox.env"
STATE_FILE = Path.home() / ".cache" / "freedive" / "mail-bridge-state.json"

POP3_HOST = "127.0.0.1"
POP3_PORT = int(os.environ.get("FREEDIVE_MAIL_POP3_PORT", "1110"))
SMTP_HOST = "127.0.0.1"
SMTP_PORT = int(os.environ.get("FREEDIVE_MAIL_SMTP_PORT", "1025"))

_REPORT_ID_ADDR_RE = re.compile(r"report-([a-z0-9-]+)@freedive\.local", re.IGNORECASE)
_REPORT_ID_SUBJ_RE = re.compile(r"\(#([a-z0-9-]+)\)", re.IGNORECASE)


def _load_env() -> tuple[str, str]:
    saved: dict[str, str] = {}
    if ENV_FILE.is_file():
        for line in ENV_FILE.read_text(encoding="utf-8").splitlines():
            line = line.strip()
            if not line or line.startswith("#") or "=" not in line:
                continue
            k, v = line.split("=", 1)
            saved[k.strip()] = v.strip().strip('"').strip("'")
    base = (os.environ.get("FREEDIVE_REPORT_INBOX_URL") or saved.get("FREEDIVE_REPORT_INBOX_URL") or "").strip().rstrip("/")
    token = (os.environ.get("FREEDIVE_REPORT_ADMIN_TOKEN") or saved.get("FREEDIVE_REPORT_ADMIN_TOKEN") or "").strip()
    return base, token


def _load_deleted_ids() -> set[str]:
    try:
        if STATE_FILE.is_file():
            data = json.loads(STATE_FILE.read_text(encoding="utf-8"))
            return set(data.get("deleted_ids") or [])
    except Exception:
        pass
    return set()


def _save_deleted_ids(ids: set[str]) -> None:
    try:
        STATE_FILE.parent.mkdir(parents=True, exist_ok=True)
        STATE_FILE.write_text(
            json.dumps({"deleted_ids": sorted(ids)}, indent=2) + "\n",
            encoding="utf-8",
        )
    except Exception:
        pass


def _parse_iso_date(value: str) -> datetime:
    if not value:
        return datetime.now(timezone.utc)
    try:
        return datetime.fromisoformat(value.replace("Z", "+00:00"))
    except Exception:
        return datetime.now(timezone.utc)


def _build_email_bytes(rep: dict[str, Any]) -> bytes:
    rid = str(rep.get("id") or "unknown").strip()
    client_name = str(rep.get("client_name") or f"Client #{rid[-4:].upper()}").strip()
    title = str(rep.get("title") or "Bug Report").strip()
    created_at = _parse_iso_date(str(rep.get("created_at") or ""))
    version = str(rep.get("app_version") or "?")
    patch = str(rep.get("active_patch") or "").strip()
    os_str = str(rep.get("os") or "?")
    provider = str(rep.get("provider") or "")
    model = str(rep.get("model") or "")
    status = str(rep.get("status") or "open").upper()
    desc = str(rep.get("description") or "").strip()
    diag = str(rep.get("diagnostics") or "").strip()
    replies = rep.get("replies") if isinstance(rep.get("replies"), list) else []

    from_addr = f"report-{rid}@freedive.local"
    msg = EmailMessage()
    msg["From"] = formataddr((client_name, from_addr))
    msg["Reply-To"] = formataddr((client_name, from_addr))
    msg["To"] = formataddr(("FreeDive Maintainer", "reports@freedive.local"))
    msg["Subject"] = f"[FreeDive · {client_name}] (#{rid}) {title}"
    msg["Date"] = format_datetime(created_at)
    msg["Message-ID"] = f"<report-{rid}@freedive.local>"
    msg["X-FreeDive-Report-ID"] = rid
    msg["X-FreeDive-Client"] = client_name

    lines = [
        f"Reporter: {client_name}",
        f"Report ID: #{rid}",
        f"Status: {status}",
        f"Version: v{version}" + (f" ({patch})" if patch else ""),
        f"OS: {os_str}",
    ]
    if provider or model:
        lines.append(f"Provider / Model: {provider} / {model}".strip(" /"))
    lines.extend(["", "=== Description ===", desc or "(No description provided)"])

    if replies:
        lines.extend(["", "=== Previous Maintainer Replies ==="])
        for r in replies:
            ts = str(r.get("created_at") or "")[:19].replace("T", " ")
            lines.append(f"[{ts}] {r.get('message', '')}")

    if diag:
        lines.extend(["", "=== Redacted Diagnostics & Logs ===", diag])

    lines.extend([
        "",
        "---",
        "Tip: Hit Reply and send to deliver your message straight to this user's FreeDive Reports tab & Discord.",
        "Include [resolved] in your reply to also mark the report as resolved.",
    ])

    msg.set_content("\n".join(lines) + "\n", subtype="plain", charset="utf-8")

    b64_img = str(rep.get("screenshot_b64") or "").strip()
    if b64_img:
        try:
            raw_img = base64.b64decode(b64_img)
            fname = Path(str(rep.get("screenshot_name") or "screenshot.jpg")).name
            ext = Path(fname).suffix.lower()
            subtype = "png" if ext == ".png" else "jpeg"
            msg.add_attachment(raw_img, maintype="image", subtype=subtype, filename=fname)
        except Exception:
            pass

    return msg.as_bytes(policy=policy.SMTP)


def _dot_stuff(data: bytes) -> bytes:
    # Ensure CRLF and RFC 1939 dot-stuffing
    text = data.replace(b"\r\n", b"\n").replace(b"\r", b"\n")
    out_lines = []
    for line in text.split(b"\n"):
        if line.startswith(b"."):
            out_lines.append(b"." + line)
        else:
            out_lines.append(line)
    return b"\r\n".join(out_lines) + b"\r\n.\r\n"


def _strip_quoted_reply(text: str) -> str:
    cleaned: list[str] = []
    for raw_line in text.splitlines():
        line = raw_line.rstrip()
        stripped = line.strip()
        if stripped.startswith(">"):
            break
        if re.match(r"^On .+ wrote:\s*$", stripped, re.IGNORECASE):
            break
        if re.match(r"^-{2,}\s*(Original Message|Forwarded message)\s*-{2,}$", stripped, re.IGNORECASE):
            break
        if stripped.startswith("Reporter: Client ") or stripped.startswith("Tip: Hit Reply and send"):
            break
        if stripped == "--" or stripped == "---":
            break
        cleaned.append(line)
    return "\n".join(cleaned).strip()


def _extract_reply_body(msg: EmailMessage) -> str:
    plain_parts: list[str] = []
    html_parts: list[str] = []
    if msg.is_multipart():
        for part in msg.walk():
            if part.get_content_disposition() == "attachment":
                continue
            ctype = part.get_content_type()
            try:
                content = part.get_content()
            except Exception:
                continue
            if not isinstance(content, str):
                continue
            if ctype == "text/plain":
                plain_parts.append(content)
            elif ctype == "text/html":
                html_parts.append(content)
    else:
        try:
            content = msg.get_content()
            if isinstance(content, str):
                if msg.get_content_type() == "text/html":
                    html_parts.append(content)
                else:
                    plain_parts.append(content)
        except Exception:
            pass

    if plain_parts:
        raw_text = "\n".join(plain_parts)
    elif html_parts:
        raw_html = "\n".join(html_parts)
        raw_html = re.sub(r"<blockquote[\s\S]*?</blockquote>", "", raw_html, flags=re.IGNORECASE)
        raw_html = re.sub(r"<br\s*/?>", "\n", raw_html, flags=re.IGNORECASE)
        raw_html = re.sub(r"</p>|</div>", "\n", raw_html, flags=re.IGNORECASE)
        raw_text = html.unescape(re.sub(r"<[^>]+>", "", raw_html))
    else:
        raw_text = ""

    return _strip_quoted_reply(raw_text)


def _extract_report_id(rcpt_list: list[str], msg: EmailMessage) -> str:
    candidates = list(rcpt_list)
    for hdr in ("To", "Cc", "In-Reply-To", "References", "X-FreeDive-Report-ID"):
        val = str(msg.get(hdr) or "")
        if val:
            if hdr == "X-FreeDive-Report-ID":
                return val.strip()
            candidates.append(val)
    for item in candidates:
        m = _REPORT_ID_ADDR_RE.search(item)
        if m:
            return m.group(1).strip()
    subj = str(msg.get("Subject") or "")
    m = _REPORT_ID_SUBJ_RE.search(subj)
    if m:
        return m.group(1).strip()
    return ""


class ReportStore:
    def __init__(self) -> None:
        self._cache: list[tuple[str, bytes]] = []
        self._last_fetch: float = 0.0
        self._lock = asyncio.Lock()

    async def fetch_messages(self, force: bool = False) -> list[tuple[str, bytes]]:
        async with self._lock:
            now = time.monotonic()
            if not force and self._cache and (now - self._last_fetch) < 10.0:
                return list(self._cache)
            base, token = _load_env()
            if not base or not token:
                return list(self._cache)
            deleted = _load_deleted_ids()
            try:
                async with httpx.AsyncClient(timeout=20.0, headers={"Authorization": f"Bearer {token}"}) as http:
                    resp = await http.get(f"{base}/inbox", params={"all": "1"})
                    resp.raise_for_status()
                    reports = resp.json().get("reports") or []
            except Exception as exc:
                print(f"[mail-bridge] Worker fetch error: {exc}", file=sys.stderr, flush=True)
                return list(self._cache)

            # Oldest first so POP3 message numbers stay stable
            reports.sort(key=lambda r: str(r.get("created_at") or ""))
            msgs: list[tuple[str, bytes]] = []
            for rep in reports:
                rid = str(rep.get("id") or "").strip()
                if not rid or rid in deleted:
                    continue
                msgs.append((rid, _build_email_bytes(rep)))
            self._cache = msgs
            self._last_fetch = now
            return list(msgs)

    async def send_reply(self, report_id: str, message: str, status: str) -> tuple[bool, str]:
        base, token = _load_env()
        if not base or not token:
            return False, "Missing report-inbox.env credentials"
        try:
            async with httpx.AsyncClient(timeout=20.0, headers={"Authorization": f"Bearer {token}"}) as http:
                resp = await http.post(
                    f"{base}/inbox/{report_id}/reply",
                    json={"message": message, "status": status},
                )
                if resp.status_code == 404:
                    return False, f"Report #{report_id} not found"
                resp.raise_for_status()
                self._last_fetch = 0.0
                return True, f"Delivered to #{report_id} ({status})"
        except Exception as exc:
            return False, str(exc)


STORE = ReportStore()


async def handle_pop3(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
    try:
        writer.write(b"+OK FreeDive Local Mail Bridge ready\r\n")
        await writer.drain()

        authed = False
        messages: list[tuple[str, bytes]] = []
        marked_delete: set[int] = set()

        while True:
            raw_line = await reader.readline()
            if not raw_line:
                break
            line = raw_line.decode("utf-8", errors="replace").strip()
            if not line:
                continue
            parts = line.split(" ", 2)
            cmd = parts[0].upper()

            if cmd == "CAPA":
                writer.write(
                    b"+OK Capability list follows\r\n"
                    b"USER\r\n"
                    b"UIDL\r\n"
                    b"TOP\r\n"
                    b"IMPLEMENTATION FreeDive-Mail-Bridge\r\n"
                    b".\r\n"
                )
            elif cmd == "USER":
                writer.write(b"+OK User accepted\r\n")
            elif cmd == "PASS":
                authed = True
                messages = await STORE.fetch_messages(force=True)
                writer.write(f"+OK {len(messages)} message(s)\r\n".encode())
            elif cmd == "NOOP":
                writer.write(b"+OK\r\n")
            elif cmd == "QUIT":
                if authed and marked_delete:
                    deleted = _load_deleted_ids()
                    for idx in marked_delete:
                        if 1 <= idx <= len(messages):
                            deleted.add(messages[idx - 1][0])
                    _save_deleted_ids(deleted)
                writer.write(b"+OK Bye\r\n")
                await writer.drain()
                break
            elif not authed:
                writer.write(b"-ERR Authenticate first\r\n")
            elif cmd == "STAT":
                active = [(i + 1, len(b)) for i, (_, b) in enumerate(messages) if (i + 1) not in marked_delete]
                total = sum(sz for _, sz in active)
                writer.write(f"+OK {len(active)} {total}\r\n".encode())
            elif cmd == "LIST":
                if len(parts) > 1:
                    idx = int(parts[1]) if parts[1].isdigit() else -1
                    if 1 <= idx <= len(messages) and idx not in marked_delete:
                        writer.write(f"+OK {idx} {len(messages[idx - 1][1])}\r\n".encode())
                    else:
                        writer.write(b"-ERR No such message\r\n")
                else:
                    active = [(i + 1, len(b)) for i, (_, b) in enumerate(messages) if (i + 1) not in marked_delete]
                    writer.write(f"+OK {len(active)} messages\r\n".encode())
                    for idx, sz in active:
                        writer.write(f"{idx} {sz}\r\n".encode())
                    writer.write(b".\r\n")
            elif cmd == "UIDL":
                if len(parts) > 1:
                    idx = int(parts[1]) if parts[1].isdigit() else -1
                    if 1 <= idx <= len(messages) and idx not in marked_delete:
                        writer.write(f"+OK {idx} freedive-{messages[idx - 1][0]}\r\n".encode())
                    else:
                        writer.write(b"-ERR No such message\r\n")
                else:
                    writer.write(b"+OK\r\n")
                    for i, (rid, _) in enumerate(messages):
                        idx = i + 1
                        if idx not in marked_delete:
                            writer.write(f"{idx} freedive-{rid}\r\n".encode())
                    writer.write(b".\r\n")
            elif cmd == "RETR":
                idx = int(parts[1]) if len(parts) > 1 and parts[1].isdigit() else -1
                if 1 <= idx <= len(messages) and idx not in marked_delete:
                    raw = messages[idx - 1][1]
                    writer.write(f"+OK {len(raw)} octets\r\n".encode())
                    writer.write(_dot_stuff(raw))
                else:
                    writer.write(b"-ERR No such message\r\n")
            elif cmd == "TOP":
                idx = int(parts[1]) if len(parts) > 1 and parts[1].isdigit() else -1
                nlines = int(parts[2]) if len(parts) > 2 and parts[2].isdigit() else 0
                if 1 <= idx <= len(messages) and idx not in marked_delete:
                    raw = messages[idx - 1][1].replace(b"\r\n", b"\n")
                    head, _, body = raw.partition(b"\n\n")
                    body_lines = body.split(b"\n")[:nlines] if nlines > 0 else []
                    snippet = head + b"\n\n" + b"\n".join(body_lines)
                    writer.write(b"+OK\r\n")
                    writer.write(_dot_stuff(snippet))
                else:
                    writer.write(b"-ERR No such message\r\n")
            elif cmd == "DELE":
                idx = int(parts[1]) if len(parts) > 1 and parts[1].isdigit() else -1
                if 1 <= idx <= len(messages) and idx not in marked_delete:
                    marked_delete.add(idx)
                    writer.write(b"+OK Marked for deletion\r\n")
                else:
                    writer.write(b"-ERR No such message\r\n")
            elif cmd == "RSET":
                marked_delete.clear()
                writer.write(b"+OK\r\n")
            else:
                writer.write(b"-ERR Unknown command\r\n")

            await writer.drain()
    except Exception as exc:
        print(f"[pop3] Connection closed: {exc}", file=sys.stderr, flush=True)
    finally:
        writer.close()
        try:
            await writer.wait_closed()
        except Exception:
            pass


async def handle_smtp(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
    try:
        writer.write(b"220 freedive.local ESMTP FreeDive Mail Bridge\r\n")
        await writer.drain()

        rcpts: list[str] = []

        while True:
            raw_line = await reader.readline()
            if not raw_line:
                break
            line = raw_line.decode("utf-8", errors="replace").strip()
            if not line:
                continue
            upper = line.upper()

            if upper.startswith("EHLO"):
                writer.write(
                    b"250-freedive.local\r\n"
                    b"250-SIZE 10485760\r\n"
                    b"250-8BITMIME\r\n"
                    b"250-AUTH PLAIN LOGIN\r\n"
                    b"250 OK\r\n"
                )
            elif upper.startswith("HELO"):
                writer.write(b"250 freedive.local\r\n")
            elif upper.startswith("AUTH PLAIN"):
                parts = line.split(" ", 2)
                if len(parts) < 3:
                    writer.write(b"334 \r\n")
                    await writer.drain()
                    await reader.readline()
                writer.write(b"235 2.7.0 Authentication successful\r\n")
            elif upper.startswith("AUTH LOGIN"):
                writer.write(b"334 VXNlcm5hbWU6\r\n")
                await writer.drain()
                await reader.readline()
                writer.write(b"334 UGFzc3dvcmQ6\r\n")
                await writer.drain()
                await reader.readline()
                writer.write(b"235 2.7.0 Authentication successful\r\n")
            elif upper.startswith("MAIL FROM:"):
                rcpts.clear()
                writer.write(b"250 2.1.0 OK\r\n")
            elif upper.startswith("RCPT TO:"):
                addr = line[8:].strip().strip("<>")
                rcpts.append(addr)
                writer.write(b"250 2.1.5 OK\r\n")
            elif upper == "DATA":
                writer.write(b"354 End data with <CR><LF>.<CR><LF>\r\n")
                await writer.drain()
                chunks: list[bytes] = []
                while True:
                    dline = await reader.readline()
                    if not dline or dline in (b".\r\n", b".\n"):
                        break
                    if dline.startswith(b".."):
                        dline = dline[1:]
                    chunks.append(dline)
                raw_email = b"".join(chunks)
                msg = BytesParser(policy=policy.default).parsebytes(raw_email)
                rid = _extract_report_id(rcpts, msg)
                if not rid:
                    # Allow self-test emails to reports@freedive.local during mail client setup
                    if any(r.lower().endswith("@freedive.local") for r in rcpts):
                        writer.write(b"250 2.0.0 Test message accepted\r\n")
                    else:
                        writer.write(b"550 5.1.1 Missing FreeDive report ID in recipient or subject\r\n")
                else:
                    body = _extract_reply_body(msg)
                    status = "replied"
                    if "[resolved]" in body.lower():
                        status = "resolved"
                        body = re.sub(r"\[resolved\]", "", body, flags=re.IGNORECASE).strip()
                    elif "[in_progress]" in body.lower():
                        status = "in_progress"
                        body = re.sub(r"\[in_progress\]", "", body, flags=re.IGNORECASE).strip()

                    if not body:
                        writer.write(b"550 5.6.0 Empty reply body\r\n")
                    else:
                        ok, info = await STORE.send_reply(rid, body, status)
                        if ok:
                            print(f"[smtp] {info}", flush=True)
                            writer.write(f"250 2.0.0 {info}\r\n".encode())
                        else:
                            print(f"[smtp] Reply failed for {rid}: {info}", file=sys.stderr, flush=True)
                            writer.write(f"451 4.3.0 Delivery failed: {info}\r\n".encode())
            elif upper == "RSET":
                rcpts.clear()
                writer.write(b"250 OK\r\n")
            elif upper == "NOOP":
                writer.write(b"250 OK\r\n")
            elif upper == "QUIT":
                writer.write(b"221 2.0.0 Bye\r\n")
                await writer.drain()
                break
            else:
                writer.write(b"502 Command not implemented\r\n")

            await writer.drain()
    except Exception as exc:
        print(f"[smtp] Connection closed: {exc}", file=sys.stderr, flush=True)
    finally:
        writer.close()
        try:
            await writer.wait_closed()
        except Exception:
            pass


async def main() -> None:
    base, token = _load_env()
    if not base or not token:
        print("Missing FREEDIVE_REPORT_INBOX_URL / FREEDIVE_REPORT_ADMIN_TOKEN in ~/.config/freedive/report-inbox.env", file=sys.stderr)
        raise SystemExit(2)

    pop3_server = await asyncio.start_server(handle_pop3, POP3_HOST, POP3_PORT)
    smtp_server = await asyncio.start_server(handle_smtp, SMTP_HOST, SMTP_PORT)
    print(
        f"FreeDive Local Mail Bridge listening on POP3 {POP3_HOST}:{POP3_PORT} and SMTP {SMTP_HOST}:{SMTP_PORT}",
        flush=True,
    )

    stop = asyncio.Event()
    loop = asyncio.get_running_loop()
    for sig in (signal.SIGINT, signal.SIGTERM):
        try:
            loop.add_signal_handler(sig, stop.set)
        except NotImplementedError:
            pass

    async with pop3_server, smtp_server:
        await stop.wait()


if __name__ == "__main__":
    asyncio.run(main())
