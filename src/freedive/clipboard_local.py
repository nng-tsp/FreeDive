"""Event-driven Wayland Clipboard Intelligence (`wl-paste --watch` -> SQLite FTS5).

Listens for clipboard changes with 0% idle CPU via `wl-paste --watch` (no polling),
skips known password managers, redacts API keys/tokens/secrets via `redact.redact()`,
and indexes entries into `search_local.LocalSearchIndex` under `source="clipboard"`.

Enabled by default (`FREEDIVE_CLIPBOARD_INTEL=1`).
"""

from __future__ import annotations

import collections
import hashlib
import os
import re
import shutil
import subprocess
import threading
import time
from pathlib import Path
from typing import Any

from . import redact as redact_mod
from .search_local import LocalSearchIndex

MAX_HISTORY_ITEMS = 50
MAX_ENTRY_CHARS = 4000
_PASSWORD_MANAGER_HINTS = (
    "keepass",
    "keepassxc",
    "bitwarden",
    "1password",
    "enpass",
    "gopass",
    "passmenu",
    "rbw",
    "protonpass",
    "vaultwarden",
)

_LOCK = threading.Lock()
_RECENT: collections.deque[dict[str, Any]] = collections.deque(maxlen=MAX_HISTORY_ITEMS)
_WATCHER: "ClipboardWatcher | None" = None


def is_enabled() -> bool:
    """Return True unless explicitly disabled via `FREEDIVE_CLIPBOARD_INTEL=0`."""
    val = os.environ.get("FREEDIVE_CLIPBOARD_INTEL", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def is_password_manager_app(app_name: str | None) -> bool:
    """Return True if `app_name` looks like a password manager."""
    low = (app_name or "").strip().lower()
    if not low:
        return False
    return any(hint in low for hint in _PASSWORD_MANAGER_HINTS)


def sanitize_clipboard_text(text: str, *, source_app: str | None = None) -> str | None:
    """Redact secrets and filter out empty or password-manager clipboard payloads."""
    if is_password_manager_app(source_app):
        return None
    cleaned = (text or "").strip()
    if not cleaned:
        return None
    if len(cleaned) > MAX_ENTRY_CHARS:
        cleaned = cleaned[:MAX_ENTRY_CHARS]
    redacted = redact_mod.redact(cleaned)
    # If the entire payload was a single secret/token, skip storing it.
    if redacted.strip() == redact_mod.MARK:
        return None
    return redacted


def record_clipboard_text(
    text: str,
    *,
    source_app: str | None = None,
    db_path: Path | None = None,
) -> dict[str, Any] | None:
    """Sanitize and record a clipboard entry into memory and SQLite FTS5."""
    if not is_enabled():
        return None
    safe = sanitize_clipboard_text(text, source_app=source_app)
    if not safe:
        return None
    digest = hashlib.sha256(safe.encode("utf-8", errors="ignore")).hexdigest()[:16]
    doc_id = f"clip:{digest}"
    now = time.time()
    entry = {
        "doc_id": doc_id,
        "text": safe,
        "preview": safe.replace("\n", " ")[:120],
        "source_app": (source_app or "").strip(),
        "timestamp": now,
    }
    with _LOCK:
        if _RECENT and _RECENT[0]["doc_id"] == doc_id:
            return _RECENT[0]
        _RECENT.appendleft(entry)
    try:
        with LocalSearchIndex(db_path=db_path) as idx:
            idx.upsert(
                doc_id=doc_id,
                source="clipboard",
                title=entry["preview"],
                body=safe,
                path=entry["source_app"],
            )
    except Exception:  # noqa: BLE001
        pass
    return entry


def recent_clipboard(limit: int = 5) -> list[dict[str, Any]]:
    """Return the most recent sanitized clipboard entries (newest first)."""
    lim = max(1, min(limit, MAX_HISTORY_ITEMS))
    with _LOCK:
        return list(_RECENT)[:lim]


def search_clipboard(query: str, *, limit: int = 5, db_path: Path | None = None) -> list[dict[str, Any]]:
    """Search recorded clipboard history via SQLite FTS5, with in-memory fallback."""
    q = (query or "").strip()
    if not q:
        return recent_clipboard(limit=limit)
    hits: list[dict[str, Any]] = []
    try:
        with LocalSearchIndex(db_path=db_path) as idx:
            rows = idx.search(q, limit=limit, sources=("clipboard",))
            for r in rows:
                hits.append(
                    {
                        "doc_id": r.get("doc_id", ""),
                        "text": r.get("snippet") or r.get("title") or "",
                        "preview": r.get("title") or "",
                        "score": r.get("score", 0.0),
                    }
                )
    except Exception:  # noqa: BLE001
        pass
    if hits:
        return hits[:limit]
    low = q.lower()
    with _LOCK:
        for item in _RECENT:
            if low in item["text"].lower():
                hits.append(dict(item))
                if len(hits) >= limit:
                    break
    return hits


def read_current_clipboard(timeout_s: float = 1.0) -> str:
    """Read current clipboard text via Wayland (`wl-paste`) or X11 (`xclip` / `xsel`)."""
    candidates: list[list[str]] = []
    if wl_paste := shutil.which("wl-paste"):
        candidates.append([wl_paste, "--no-newline", "--type", "text/plain"])
    if xclip := shutil.which("xclip"):
        candidates.append([xclip, "-o", "-selection", "clipboard"])
    if xsel := shutil.which("xsel"):
        candidates.append([xsel, "--clipboard", "--output"])
    for cmd in candidates:
        try:
            res = subprocess.run(
                cmd,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                timeout=timeout_s,
                check=False,
            )
            if res.returncode == 0 and res.stdout:
                return res.stdout.decode("utf-8", errors="replace")
        except Exception:  # noqa: BLE001
            continue
    return ""


class ClipboardWatcher:
    """Event-driven `wl-paste --watch` listener (0% idle CPU)."""

    def __init__(self, *, db_path: Path | None = None) -> None:
        self.db_path = db_path
        self._stop = threading.Event()
        self._proc: subprocess.Popen[bytes] | None = None
        self._thread: threading.Thread | None = None

    def start(self) -> bool:
        if not is_enabled():
            return False
        wl_paste = shutil.which("wl-paste")
        if not wl_paste:
            return False
        if self._thread is not None and self._thread.is_alive():
            return True
        self._stop.clear()
        self._thread = threading.Thread(
            target=self._loop,
            args=(wl_paste,),
            name="freedive-clipboard-watch",
            daemon=True,
        )
        self._thread.start()
        return True

    def _loop(self, wl_paste: str) -> None:
        # `wl-paste --type text/plain --watch printf '\n'` blocks in the kernel until
        # the Wayland compositor signals a clipboard selection change (0% idle CPU).
        try:
            proc = subprocess.Popen(
                [wl_paste, "--type", "text/plain", "--watch", "sh", "-c", "printf 'CLIP_EVENT\\n'"],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
            )
            self._proc = proc
        except OSError:
            return
        assert proc.stdout is not None
        try:
            while not self._stop.is_set():
                line = proc.stdout.readline()
                if not line:
                    break
                text = read_current_clipboard()
                if text:
                    record_clipboard_text(text, db_path=self.db_path)
        except Exception:  # noqa: BLE001
            pass
        finally:
            self._terminate_proc()

    def _terminate_proc(self) -> None:
        proc = self._proc
        self._proc = None
        if proc is not None and proc.poll() is None:
            try:
                proc.terminate()
                proc.wait(timeout=1.0)
            except Exception:  # noqa: BLE001
                try:
                    proc.kill()
                except Exception:  # noqa: BLE001
                    pass

    def stop(self) -> None:
        self._stop.set()
        self._terminate_proc()


def start_watcher() -> bool:
    """Start the singleton event-driven Wayland clipboard watcher if enabled."""
    global _WATCHER
    if not is_enabled():
        return False
    with _LOCK:
        if _WATCHER is None:
            _WATCHER = ClipboardWatcher()
        watcher = _WATCHER
    return watcher.start()


def stop_watcher() -> None:
    global _WATCHER
    with _LOCK:
        watcher = _WATCHER
        _WATCHER = None
    if watcher is not None:
        watcher.stop()


def status() -> dict[str, Any]:
    wl_paste = shutil.which("wl-paste")
    with _LOCK:
        count = len(_RECENT)
        running = _WATCHER is not None and _WATCHER._thread is not None and _WATCHER._thread.is_alive()
    return {
        "enabled": is_enabled(),
        "wl_paste_available": wl_paste is not None,
        "running": running,
        "recent_count": count,
    }


_CLIP_SEARCH_RE = re.compile(
    r"^(?:please\s+)?(?:search|find|look\s+up)\s+(?:in\s+)?(?:my\s+)?clipboard(?:\s+history)?\s+(?:for\s+)?(.+?)[.!?]*$",
    re.I,
)
_CLIP_RECENT_RE = re.compile(
    r"^(?:please\s+)?(?:what\s+did\s+i\s+(?:just\s+)?copy|show\s+(?:my\s+)?clipboard(?:\s+history)?|recent\s+clipboard)[.!?]*$",
    re.I,
)


def handle_spoken(text: str, *, db_path: Path | None = None) -> str | None:
    """Instant voice fast-path for clipboard search and recent copy recall."""
    if not is_enabled():
        return None
    s = (text or "").strip()
    if not s:
        return None
    m = _CLIP_SEARCH_RE.match(s)
    if m:
        query = m.group(1).strip()
        hits = search_clipboard(query, limit=3, db_path=db_path)
        if not hits:
            return f"No clipboard entries matched '{query}'."
        lines = [f"{i + 1}. {h.get('preview') or h.get('text', '')}" for i, h in enumerate(hits)]
        return "Clipboard matches:\n" + "\n".join(lines)
    if _CLIP_RECENT_RE.match(s):
        items = recent_clipboard(limit=3)
        if not items:
            cur = sanitize_clipboard_text(read_current_clipboard())
            if cur:
                return f"Current clipboard: {cur[:160]}"
            return "Clipboard history is empty."
        lines = [f"{i + 1}. {it['preview']}" for i, it in enumerate(items)]
        return "Recent clipboard:\n" + "\n".join(lines)
    return None
