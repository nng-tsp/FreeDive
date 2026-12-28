"""Privacy-safe in-app issue reporter for FreeDive.

Collects a user's written description, optional screenshot (PNG/JPEG, resized
and capped cleanly), and auto-redacted system diagnostics, then submits them
directly to FreeDive's Cloudflare Worker relay (which delivers to both the
maintainer's private PC inbox and Discord #bug-reports) with zero user accounts
required.

Zero-overhead invariant: importing this module never makes network requests.
"""

from __future__ import annotations

import base64
from datetime import datetime, timezone
from io import BytesIO
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
from typing import Any
from urllib.parse import urlsplit

import httpx

import freedive
from . import redact

# Set this to your deployed Cloudflare Worker URL (e.g.
# "https://freedive-reports.<subdomain>.workers.dev/report") once deployed,
# or override at runtime with FREEDIVE_REPORT_URL.
DEFAULT_REPORT_URL = "https://freedive-reports.2bgz-nng.workers.dev/report"
MAX_SCREENSHOT_BYTES = 2 * 1024 * 1024  # 2 MiB max encoded image
MAX_DIAGNOSTICS_CHARS = 16_000
LOCAL_OUTBOX_DIR = Path.home() / ".cache" / "freedive" / "reports"
MY_REPORTS_PATH = Path.home() / ".config" / "freedive" / "my-reports.json"


class ReportError(RuntimeError):
    """Human-readable error raised when building or sending an issue report fails."""


def report_endpoint() -> str:
    return (os.environ.get("FREEDIVE_REPORT_URL") or DEFAULT_REPORT_URL or "").strip()


def _validate_endpoint(url: str) -> None:
    parts = urlsplit(url)
    host = (parts.hostname or "").lower()
    is_local = host in ("127.0.0.1", "localhost")
    if parts.scheme != "https" and not (parts.scheme == "http" and is_local):
        raise ReportError("Report endpoint must use HTTPS.")
    if not host:
        raise ReportError("Invalid report endpoint URL.")


def pick_screenshot_file() -> str:
    """Open a native Linux file picker for an optional PNG/JPG screenshot."""
    for cmd in (
        ["zenity", "--file-selection", "--title=Attach Screenshot", "--file-filter=Images | *.png *.jpg *.jpeg *.webp"],
        ["kdialog", "--getopenfilename", str(Path.home()), "*.png *.jpg *.jpeg *.webp|Images"],
    ):
        if shutil.which(cmd[0]):
            res = subprocess.run(cmd, capture_output=True, text=True, timeout=120)
            if res.returncode == 0:
                return res.stdout.strip()
            return ""
    raise ReportError("No system file dialog found (install zenity or kdialog, or paste the image path).")


def _encode_screenshot(path_str: str) -> tuple[str, str]:
    """Read, downscale if needed, and base64-encode an optional screenshot as JPEG/PNG."""
    p = Path(path_str).expanduser()
    if not p.is_file():
        raise ReportError(f"Screenshot file not found: {p}")
    raw = p.read_bytes()
    try:
        from PIL import Image

        with Image.open(BytesIO(raw)) as img:
            rgb = img.convert("RGB")
            w, h = rgb.size
            if max(w, h) > 1600:
                scale = 1600.0 / float(max(w, h))
                rgb = rgb.resize((max(1, int(round(w * scale))), max(1, int(round(h * scale)))), Image.Resampling.LANCZOS)
            buf = BytesIO()
            rgb.save(buf, format="JPEG", quality=82, optimize=True)
            data = buf.getvalue()
            if len(data) > MAX_SCREENSHOT_BYTES:
                buf = BytesIO()
                rgb.save(buf, format="JPEG", quality=62, optimize=True)
                data = buf.getvalue()
            if len(data) > MAX_SCREENSHOT_BYTES:
                raise ReportError("Screenshot is too large even after compression (max 2 MB).")
            return base64.b64encode(data).decode("ascii"), p.stem + ".jpg"
    except ReportError:
        raise
    except Exception as exc:
        raise ReportError(f"Could not read screenshot image: {exc}") from None


def save_local_copy(payload: dict[str, Any]) -> Path:
    """Save a redacted copy of the report into ~/.cache/freedive/reports/."""
    LOCAL_OUTBOX_DIR.mkdir(parents=True, exist_ok=True)
    ts = datetime.now(timezone.utc).strftime("%Y%m%d-%H%M%S")
    out = LOCAL_OUTBOX_DIR / f"report-{ts}.json"
    safe = {k: v for k, v in payload.items() if k != "screenshot_b64"}
    if payload.get("screenshot_b64"):
        safe["has_screenshot"] = True
        safe["screenshot_name"] = payload.get("screenshot_name", "screenshot.jpg")
    out.write_text(json.dumps(safe, indent=2) + "\n", encoding="utf-8")
    return out


def submit_report(
    *,
    title: str,
    description: str,
    include_diagnostics: bool = True,
    diagnostics_text: str = "",
    screenshot_path: str = "",
    provider: str = "",
    model: str = "",
    endpoint: str | None = None,
    client: httpx.Client | None = None,
) -> dict[str, Any]:
    """Build a redacted report payload and send it to the configured relay endpoint."""
    clean_title = redact.redact(" ".join((title or "").strip().split()))[:140]
    clean_desc = redact.redact((description or "").strip())[:4000]
    if not clean_desc:
        raise ReportError("Please describe what went wrong before sending.")
    if not clean_title:
        clean_title = clean_desc.splitlines()[0][:80]

    safe_diag = redact.redact((diagnostics_text or "").strip())[:MAX_DIAGNOSTICS_CHARS] if include_diagnostics else ""
    screenshot_b64 = ""
    screenshot_name = ""
    if (screenshot_path or "").strip():
        screenshot_b64, screenshot_name = _encode_screenshot(screenshot_path.strip())

    payload: dict[str, Any] = {
        "schema": 1,
        "title": clean_title,
        "description": clean_desc,
        "app_version": freedive.__version__,
        "active_patch": freedive.TERMINAL_VELOCITY_PATCH,
        "os": f"{platform.system()} {platform.release()} ({platform.machine()})",
        "provider": (provider or "").strip(),
        "model": (model or "").strip(),
        "diagnostics": safe_diag,
        "screenshot_b64": screenshot_b64,
        "screenshot_name": screenshot_name,
        "created_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    }

    local_copy = save_local_copy(payload)
    target_url = (endpoint if endpoint is not None else report_endpoint()).strip()
    if not target_url:
        return {
            "sent": False,
            "saved_path": str(local_copy),
            "message": f"Report saved locally to {local_copy} (relay URL not configured yet).",
        }

    _validate_endpoint(target_url)
    owns_client = client is None
    http = client if client is not None else httpx.Client(
        timeout=httpx.Timeout(20.0),
        headers={"User-Agent": f"FreeDive-Reporter/{freedive.__version__}"},
    )
    try:
        try:
            resp = http.post(target_url, json=payload)
            if resp.status_code == 429:
                raise ReportError("Too many reports sent recently — please wait a bit and try again.")
            if resp.status_code >= 400:
                detail = resp.text.strip()[:160]
                raise ReportError(f"Report server returned HTTP {resp.status_code}" + (f": {detail}" if detail else ""))
            data = resp.json() if resp.headers.get("content-type", "").startswith("application/json") else {}
        except ReportError:
            raise
        except httpx.HTTPError as exc:
            raise ReportError(f"Could not send report (saved locally at {local_copy}): {exc}") from None

        report_id = str(data.get("id") or "").strip()
        reply_token = str(data.get("reply_token") or "").strip()
        if report_id:
            _record_submitted_report(
                {
                    "id": report_id,
                    "reply_token": reply_token,
                    "title": clean_title,
                    "description": clean_desc,
                    "created_at": payload["created_at"],
                    "status": "open",
                    "replies": [],
                }
            )
        return {
            "sent": True,
            "id": report_id,
            "saved_path": str(local_copy),
            "reports": list_my_reports(),
            "message": "Report sent directly to the FreeDive maintainer" + (f" (ID: {report_id})." if report_id else "."),
        }
    finally:
        if owns_client:
            http.close()


def _load_raw_reports(path: Path | None = None) -> list[dict[str, Any]]:
    p = path if path is not None else MY_REPORTS_PATH
    if not p.is_file():
        return []
    try:
        data = json.loads(p.read_text(encoding="utf-8"))
        return data if isinstance(data, list) else []
    except (OSError, ValueError):
        return []


def _save_raw_reports(items: list[dict[str, Any]], path: Path | None = None) -> None:
    p = path if path is not None else MY_REPORTS_PATH
    p.parent.mkdir(parents=True, exist_ok=True)
    tmp = p.with_suffix(".tmp")
    fd = os.open(str(tmp), os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as fh:
        json.dump(items[:50], fh, indent=2)
        fh.flush()
        os.fsync(fh.fileno())
    os.replace(tmp, p)


def _record_submitted_report(entry: dict[str, Any], path: Path | None = None) -> None:
    items = _load_raw_reports(path)
    items = [r for r in items if r.get("id") != entry.get("id")]
    items.insert(0, entry)
    _save_raw_reports(items, path)


def list_my_reports(path: Path | None = None) -> list[dict[str, Any]]:
    """Return user-safe list of submitted reports & cached replies (omits reply_token)."""
    out: list[dict[str, Any]] = []
    for r in _load_raw_reports(path):
        out.append(
            {
                "id": str(r.get("id") or ""),
                "title": str(r.get("title") or ""),
                "description": str(r.get("description") or ""),
                "created_at": str(r.get("created_at") or ""),
                "status": str(r.get("status") or "open"),
                "replies": list(r.get("replies") or []),
            }
        )
    return out


def refresh_replies(
    *,
    endpoint: str | None = None,
    path: Path | None = None,
    client: httpx.Client | None = None,
) -> dict[str, Any]:
    """Poll the relay for maintainer replies on all reports submitted from this PC."""
    items = _load_raw_reports(path)
    if not items:
        return {"reports": [], "new_replies": 0, "message": "No submitted reports yet."}

    base_url = (endpoint if endpoint is not None else report_endpoint()).strip().rstrip("/")
    if not base_url:
        return {"reports": list_my_reports(path), "new_replies": 0, "message": "Report server URL not configured."}
    _validate_endpoint(base_url)

    owns_client = client is None
    http = client if client is not None else httpx.Client(
        timeout=httpx.Timeout(15.0),
        headers={"User-Agent": f"FreeDive-Reporter/{freedive.__version__}"},
    )
    new_replies = 0
    changed = False
    try:
        for item in items:
            rid = str(item.get("id") or "").strip()
            tok = str(item.get("reply_token") or "").strip()
            if not rid or not tok:
                continue
            try:
                resp = http.get(f"{base_url}/{rid}", params={"token": tok})
                if resp.status_code != 200:
                    continue
                data = resp.json()
            except (httpx.HTTPError, ValueError):
                continue
            old_len = len(item.get("replies") or [])
            replies = data.get("replies") if isinstance(data.get("replies"), list) else []
            new_status = str(data.get("status") or item.get("status") or "open")
            if len(replies) > old_len:
                new_replies += len(replies) - old_len
            if replies != (item.get("replies") or []) or new_status != item.get("status"):
                item["replies"] = replies
                item["status"] = new_status
                changed = True
        if changed:
            _save_raw_reports(items, path)
    finally:
        if owns_client:
            http.close()

    msg = (
        f"{new_replies} new repl{'y' if new_replies == 1 else 'ies'} received!"
        if new_replies > 0
        else "Checked — no new replies yet."
    )
    return {"reports": list_my_reports(path), "new_replies": new_replies, "message": msg}
