"""Two-tier local memory for FreeDive:

1. Ephemeral per-instance session cache (`~/.cache/freedive/sessions/<id>.json`):
   - Created when a FreeDive session starts (mode 0o600 in 0o700 dir).
   - Stores recent commands/outcomes and temporary things the user says to remember
     ("remember that ...").
   - Automatically deleted when the FreeDive instance exits (`cleanup()` + `atexit`),
     and dead/crashed caches are pruned on the next startup.

2. Persistent instance-wise Saved store (`~/.config/freedive/saved/`):
   - Survives across restarts and lives separate from the ephemeral temp cache.
   - Root dir mode 0o700, `index.json` mode 0o600 (atomic writes + `fcntl.flock`),
     `files/` dir mode 0o700 with saved blobs mode 0o600.
   - Supports notes, passwords (never injected into LLM prompts or logs),
     screenshots, images, and arbitrary files (<= 50 MiB).
   - Auto-migrates legacy `~/.config/freedive/memory.json` once into a
     "Legacy saved" instance without deleting the original file.
"""

from __future__ import annotations

import atexit
import fcntl
import json
import os
import re
import shutil
import tempfile
import threading
import time
import uuid
from contextlib import contextmanager
from datetime import datetime
from io import BytesIO
from pathlib import Path
from typing import Callable, Iterator

MAX_SESSION_COMMANDS = 20
MAX_SESSION_NOTES = 30
MAX_SAVED_NOTES = 100
MAX_FILE_BYTES = 50 * 1024 * 1024  # 50 MiB
SCHEMA_VERSION = 1
VALID_KINDS = ("note", "password", "screenshot", "image", "file")

_LEGACY_SAVED_PATH = Path.home() / ".config" / "freedive" / "memory.json"
_SAVED_PATH = _LEGACY_SAVED_PATH  # backward-compatible alias
_SAVED_DIR = Path.home() / ".config" / "freedive" / "saved"
_CACHE_DIR = Path.home() / ".cache" / "freedive" / "sessions"
_OVERLAY_CACHE_DIR = Path.home() / ".cache" / "freedive" / "overlays"
STALE_OVERLAY_AGE_S = 2 * 3600

_SAFE_EXT_RX = re.compile(r"^\.[a-z0-9]{1,12}$")

# Voice command patterns for managing local memory directly (0 LLM calls).
_SAVE_OVERLAY_PATTERNS = (
    re.compile(
        r"^(?:please\s+)?save(?:\s+(?:the|this|my))?\s+(?:screen|screenshot)\s+with\s+(?:the\s+)?overlay"
        r"(?:\s+(?:as|called|named)[:,\s]+(.+))?[.!?]*$",
        re.I,
    ),
    re.compile(
        r"^(?:please\s+)?save(?:\s+(?:the|this|my))?\s+overlay"
        r"(?:\s+(?:as|called|named)[:,\s]+(.+))?[.!?]*$",
        re.I,
    ),
)

_SAVE_SCREENSHOT_PATTERNS = (
    re.compile(
        r"^(?:please\s+)?(?:take\s+(?:a\s+)?(?:screen\s*shot|green\s*shot)\s+and\s+save(?:\s+(?:it|this))?)"
        r"(?:\s+(?:as|called|named)[:,\s]+(.+))?[.!?]*$",
        re.I,
    ),
    re.compile(
        r"^(?:please\s+)?(?:screen\s*shot|green\s*shot)(?:\s+(?:this|that|it|the\s+screen))?"
        r"(?:\s+and\s+save(?:\s+(?:it|this))?)?"
        r"(?:\s+(?:as|called|named)[:,\s]+(.+))?[.!?]*$",
        re.I,
    ),
    re.compile(
        r"^(?:please\s+)?save(?:\s+(?:a|the|this|my))?(?:\s+free\s*dive)?\s+"
        r"(?:screen\s*shot|green\s*shot|screen|image)(?:\s+(?:as|called|named)[:,\s]+(.+))?[.!?]*$",
        re.I,
    ),
    re.compile(
        r"^(?:please\s+)?(?:take|capture|grab)(?:\s+(?:a|the|this|my))?(?:\s+free\s*dive)?\s+"
        r"(?:screen\s*shot|green\s*shot|screen)(?:\s+(?:as|called|named)[:,\s]+(.+))?[.!?]*$",
        re.I,
    ),
    re.compile(r"^(?:please\s+)?save\s+this[.!?]*$", re.I),
)

_SAVE_PASSWORD_PATTERNS = (
    re.compile(
        r"^(?:please\s+)?save\s+(?:(?:this|my|the)\s+)?(?:password|secret|passcode|pin|api\s*key|token)[:,\s]+(.+)$",
        re.I,
    ),
)

_SAVE_PATTERNS = (
    re.compile(r"^(?:please\s+)?save\s+(?:(?:this|that|my|the)\s+)?note[:,\s]+(.+)$", re.I),
    re.compile(r"^(?:please\s+)?(?:note\s+down|jot\s+down|write\s+down)[:,\s]+(.+)$", re.I),
    re.compile(r"^(?:please\s+)?save\s+(?:to\s+)?(?:my\s+)?memory[:,\s]+(.+)$", re.I),
    re.compile(r"^(?:please\s+)?save\s+(?:this|that)[:,\s]+(.+)$", re.I),
    re.compile(r"^(?:please\s+)?save\s+(.+?)\s+(?:to\s+)?(?:my\s+)?(?:local\s+)?memory$", re.I),
    re.compile(
        r"^(?:please\s+)?(?:always\s+remember|remember\s+permanently|remember\s+forever)(?:\s+that)?[:,\s]+(.+)$",
        re.I,
    ),
    re.compile(r"^(?:please\s+)?remember\s+(.+?)\s+(?:permanently|forever|locally)$", re.I),
)

_SESSION_NOTE_PATTERNS = (
    re.compile(r"^(?:please\s+)?remember(?:\s+that)?[:,\s]+(.+)$", re.I),
    re.compile(r"^(?:please\s+)?keep\s+in\s+mind(?:\s+that)?[:,\s]+(.+)$", re.I),
    re.compile(r"^(?:please\s+)?note(?:\s+that)?[:,\s]+(.+)$", re.I),
)

_FORGET_PATTERN = re.compile(r"^(?:please\s+)?forget(?:\s+about)?[:,\s]+(.+)$", re.I)

_PASSWORD_HEURISTIC_RX = re.compile(
    r"(?:^(?:my\s+)?(?:password|passcode|secret|pin|token|api\s*key)[:\s]"
    r"|\b(?:password|passcode|secret|pin|token|api\s*key)\s+is\b"
    r"|\bapi\s*key\b"
    r"|\bpasscode\b)",
    re.I,
)

_PASSWORD_KV_IS_RX = re.compile(r"^(?:for\s+)?(.+?)\s+(?:is|=)\s+(.+)$", re.I)
_PASSWORD_KV_COLON_RX = re.compile(r"^(?:for\s+)?([^:]{1,60}):\s*(.+)$", re.I)
_PASSWORD_PREFIX_RX = re.compile(
    r"^(?:my\s+)?(?:password|passcode|secret|pin|token|api\s*key)\s+(?:for\s+)?",
    re.I,
)


def _pid_alive(pid: int) -> bool:
    if pid <= 0:
        return False
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def _clean_fact(raw: str, limit: int = 300) -> str:
    return " ".join(raw.strip().rstrip(".!?").split())[:limit]


def _clean_title(raw: str, fallback: str = "Untitled", limit: int = 80) -> str:
    cleaned = " ".join(str(raw or "").strip().split())
    return (cleaned or fallback)[:limit]


def _format_instance_name(ts: float | None = None) -> str:
    dt = datetime.fromtimestamp(ts if ts is not None else time.time())
    return dt.strftime("%b %-d · %H:%M")


def _safe_ext(ext: str, default: str = "") -> str:
    raw = (ext or "").strip().lower()
    if raw and not raw.startswith("."):
        raw = "." + raw
    if _SAFE_EXT_RX.fullmatch(raw):
        return raw
    return default


def looks_like_password(text: str) -> bool:
    """True if freeform text clearly appears to contain a password/secret."""
    return bool(_PASSWORD_HEURISTIC_RX.search((text or "").strip()))


def split_password_payload(payload: str) -> tuple[str, str]:
    """Split a password phrase into `(safe_title, secret_value)`.

    Never copies the raw secret into `safe_title`.
    """
    raw = _clean_fact(payload, limit=500)
    if not raw:
        return ("Password", "")
    # Strip generic leading label words like "password for " before splitting.
    candidate = _PASSWORD_PREFIX_RX.sub("", raw, count=1).strip()
    if not candidate:
        return ("Password", raw)
    if m := _PASSWORD_KV_IS_RX.match(candidate):
        label = _clean_title(m.group(1), fallback="Password", limit=60)
        secret = m.group(2).strip()
        if secret and label.lower() not in ("it", "this", "that", "password", "secret", "pin", "token", "passcode", "api key"):
            return (label, secret)
        if secret:
            return ("Password", secret)
    if m := _PASSWORD_KV_COLON_RX.match(candidate):
        label = _clean_title(m.group(1), fallback="Password", limit=60)
        secret = m.group(2).strip()
        if secret:
            return (label, secret)
    return ("Password", raw)


def _atomic_write_bytes(path: Path, data: bytes, mode: int = 0o600) -> None:
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile("wb", dir=path.parent, delete=False) as out:
        tmp_name = out.name
        try:
            out.write(data)
            out.flush()
            os.chmod(tmp_name, mode)
            os.fsync(out.fileno())
            os.replace(tmp_name, path)
        finally:
            Path(tmp_name).unlink(missing_ok=True)


def _atomic_write_json(path: Path, payload: dict, mode: int = 0o600) -> None:
    raw = (json.dumps(payload, indent=2, ensure_ascii=False) + "\n").encode("utf-8")
    _atomic_write_bytes(path, raw, mode=mode)


def _empty_index() -> dict:
    return {"version": SCHEMA_VERSION, "instances": [], "items": []}


def parse_memory_command(text: str) -> tuple[str, str] | None:
    """Parse a spoken memory command.

    Returns `(action, payload)` where action is one of:
    - `"save_screenshot"`: capture current screen frame and save (optional title)
    - `"save_password"`: save a password/secret (never echoed or sent to LLM)
    - `"save"`: persist `payload` to the Saved store
    - `"note"`: store `payload` in the ephemeral instance cache
    - `"forget"`: remove matching entries containing `payload`
    - `"clear_saved"`: clear persistent saved memory
    - `"clear_session"`: clear ephemeral session cache
    - `"open_saved"`: open the Saved directory in the file manager
    - `"show"`: summarize current memory
    Or `None` if `text` is not a memory command.
    """
    s = " ".join(text.strip().split())
    if not s:
        return None
    low = s.lower().rstrip(".!?")
    if low in (
        "what do you remember",
        "what did i save",
        "show memory",
        "show my memory",
        "list memory",
        "read memory",
        "show saved",
        "list saved",
    ):
        return ("show", "")
    if low in ("open saved", "open saved folder", "show saved folder"):
        return ("open_saved", "")
    if low in ("clear saved memory", "delete saved memory", "clear all memory", "clear memory"):
        return ("clear_saved", "")
    if low in ("clear session memory", "clear cache", "clear session cache", "clear temp"):
        return ("clear_session", "")
    for rx in _SAVE_OVERLAY_PATTERNS:
        if m := rx.match(s):
            title = _clean_fact(m.group(1), limit=80) if m.lastindex and m.group(1) else ""
            return ("save_overlay", title)
    for rx in _SAVE_SCREENSHOT_PATTERNS:
        if m := rx.match(s):
            title = _clean_fact(m.group(1), limit=80) if m.lastindex and m.group(1) else ""
            return ("save_screenshot", title)
    for rx in _SAVE_PASSWORD_PATTERNS:
        if m := rx.match(s):
            payload = _clean_fact(m.group(1), limit=500)
            if payload:
                return ("save_password", payload)
    for rx in _SAVE_PATTERNS:
        if m := rx.match(s):
            fact = _clean_fact(m.group(1))
            if fact:
                return ("save", fact)
    for rx in _SESSION_NOTE_PATTERNS:
        if m := rx.match(s):
            fact = _clean_fact(m.group(1))
            if fact:
                return ("note", fact)
    if m := _FORGET_PATTERN.match(s):
        needle = _clean_fact(m.group(1))
        if needle:
            return ("forget", needle)
    return None


class SavedStore:
    """Persistent, locked, instance-wise Saved store on disk.

    Safe to construct from both the voice session (`InstanceMemory`) and the
    desktop launcher (`desktop.py`) even when no voice session is running.
    """

    def __init__(self, saved_dir: Path = _SAVED_DIR, *, legacy_path: Path | None = None):
        self.saved_dir = Path(saved_dir)
        self.index_path = self.saved_dir / "index.json"
        self.files_dir = self.saved_dir / "files"
        self.lock_path = self.saved_dir / ".lock"
        self.legacy_path = Path(legacy_path) if legacy_path is not None else self.saved_dir.parent / "memory.json"

    def _ensure_dirs(self) -> None:
        self.saved_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
        self.files_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
        try:
            os.chmod(self.saved_dir, 0o700)
            os.chmod(self.files_dir, 0o700)
        except OSError:
            pass

    @contextmanager
    def _locked(self) -> Iterator[None]:
        self._ensure_dirs()
        with self.lock_path.open("a") as lock:
            try:
                os.chmod(self.lock_path, 0o600)
            except OSError:
                pass
            fcntl.flock(lock, fcntl.LOCK_EX)
            try:
                yield
            finally:
                fcntl.flock(lock, fcntl.LOCK_UN)

    def _safe_file_path(self, filename: str) -> Path | None:
        if not filename or "/" in filename or "\\" in filename or filename in (".", ".."):
            return None
        files_root = self.files_dir.resolve()
        candidate = (files_root / filename).resolve()
        if not candidate.is_relative_to(files_root) or candidate == files_root:
            return None
        return candidate

    def _unlink_file(self, filename: str) -> None:
        path = self._safe_file_path(filename)
        if path is not None:
            try:
                path.unlink(missing_ok=True)
            except OSError:
                pass

    def _quarantine_corrupt_index(self, reason: str) -> None:
        try:
            if self.index_path.is_file():
                ts = int(time.time())
                backup = self.index_path.with_name(f"{self.index_path.name}.corrupt-{ts}")
                os.replace(self.index_path, backup)
                os.chmod(backup, 0o600)
                print(f"[saved] quarantined corrupt index.json -> {backup.name} ({reason})", flush=True)
        except OSError:
            pass

    def _read_unlocked(self) -> dict:
        if not self.index_path.exists():
            data = self._migrate_legacy_unlocked()
            if data is not None:
                return data
            return _empty_index()
        try:
            raw = json.loads(self.index_path.read_text(encoding="utf-8"))
            if not isinstance(raw, dict):
                self._quarantine_corrupt_index("not a JSON object")
                return _empty_index()
            instances = raw.get("instances")
            items = raw.get("items")
            if not isinstance(instances, list):
                instances = []
            if not isinstance(items, list):
                items = []
            return {
                "version": SCHEMA_VERSION,
                "instances": [i for i in instances if isinstance(i, dict) and isinstance(i.get("id"), str)],
                "items": [i for i in items if isinstance(i, dict) and isinstance(i.get("id"), str)],
            }
        except ValueError as exc:
            self._quarantine_corrupt_index(type(exc).__name__)
            return _empty_index()
        except OSError:
            return _empty_index()

    def _write_unlocked(self, data: dict) -> None:
        data["version"] = SCHEMA_VERSION
        _atomic_write_json(self.index_path, data, mode=0o600)

    def _migrate_legacy_unlocked(self) -> dict | None:
        """Auto-migrate legacy `memory.json` once into a 'Legacy saved' instance."""
        if not self.legacy_path or not self.legacy_path.exists():
            return None
        try:
            raw = json.loads(self.legacy_path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return None
        notes = raw.get("saved", []) if isinstance(raw, dict) else []
        cleaned = [str(x).strip() for x in notes if isinstance(x, str) and x.strip()]
        if not cleaned:
            return None
        now = time.time()
        inst_id = "legacy"
        data = _empty_index()
        data["instances"].append({
            "id": inst_id,
            "name": "Legacy saved",
            "created_at": now,
            "updated_at": now,
        })
        for note in cleaned[-MAX_SAVED_NOTES:]:
            title = _clean_title(note.splitlines()[0][:48], fallback="Note")
            data["items"].append({
                "id": uuid.uuid4().hex,
                "instance_id": inst_id,
                "kind": "note",
                "title": title,
                "content": note,
                "file": "",
                "size_bytes": 0,
                "created_at": now,
                "updated_at": now,
            })
        self._write_unlocked(data)
        return data

    def _find_instance(self, data: dict, instance_id: str) -> dict | None:
        for inst in data["instances"]:
            if inst.get("id") == instance_id:
                return inst
        return None

    def _find_item(self, data: dict, item_id: str) -> dict | None:
        for item in data["items"]:
            if item.get("id") == item_id:
                return item
        return None

    def _ensure_instance_unlocked(self, data: dict, instance_id: str, name: str | None = None) -> tuple[dict, bool]:
        existing = self._find_instance(data, instance_id)
        if existing is not None:
            return existing, False
        now = time.time()
        inst = {
            "id": instance_id,
            "name": _clean_title(name or _format_instance_name(now), fallback="Session"),
            "created_at": now,
            "updated_at": now,
        }
        data["instances"].append(inst)
        return inst, True

    def _public_snapshot(self, data: dict) -> dict:
        return {
            "version": SCHEMA_VERSION,
            "instances": list(data["instances"]),
            "items": list(data["items"]),
            "dir": str(self.saved_dir),
        }

    def load(self) -> dict:
        with self._locked():
            return self._public_snapshot(self._read_unlocked())

    def ensure_instance(self, instance_id: str, name: str | None = None) -> dict:
        if not instance_id or not isinstance(instance_id, str):
            raise ValueError("Invalid instance id")
        with self._locked():
            data = self._read_unlocked()
            inst, created = self._ensure_instance_unlocked(data, instance_id, name=name)
            if created:
                self._write_unlocked(data)
            return dict(inst)

    def create_instance(self, name: str) -> dict:
        cleaned = _clean_title(name, fallback="")
        if not cleaned:
            raise ValueError("Enter a folder name")
        now = time.time()
        inst = {
            "id": "i_" + uuid.uuid4().hex[:12],
            "name": cleaned,
            "created_at": now,
            "updated_at": now,
        }
        with self._locked():
            data = self._read_unlocked()
            data["instances"].append(inst)
            self._write_unlocked(data)
        return dict(inst)

    def rename_instance(self, instance_id: str, name: str) -> dict:
        cleaned = _clean_title(name, fallback="")
        if not cleaned:
            raise ValueError("Enter a folder name")
        with self._locked():
            data = self._read_unlocked()
            inst = self._find_instance(data, instance_id)
            if inst is None:
                raise KeyError(f"Instance not found: {instance_id}")
            inst["name"] = cleaned
            inst["updated_at"] = time.time()
            self._write_unlocked(data)
            return dict(inst)

    def delete_instance(self, instance_id: str) -> int:
        with self._locked():
            data = self._read_unlocked()
            before_inst = len(data["instances"])
            data["instances"] = [i for i in data["instances"] if i.get("id") != instance_id]
            kept_items = []
            removed_items = []
            for item in data["items"]:
                if item.get("instance_id") == instance_id:
                    removed_items.append(item)
                else:
                    kept_items.append(item)
            if len(data["instances"]) == before_inst and not removed_items:
                return 0
            data["items"] = kept_items
            self._write_unlocked(data)
        for item in removed_items:
            if fname := item.get("file"):
                self._unlink_file(str(fname))
        return len(removed_items)

    def add_item(
        self,
        instance_id: str,
        kind: str,
        title: str,
        content: str = "",
        src_path: str | Path | None = None,
        raw_bytes: bytes | None = None,
        ext: str = "",
        instance_name: str | None = None,
    ) -> dict:
        if kind not in VALID_KINDS:
            raise ValueError(f"Invalid item kind: {kind}")
        if src_path is not None and raw_bytes is not None:
            raise ValueError("Provide either src_path or raw_bytes, not both")
        if not instance_id or not isinstance(instance_id, str):
            raise ValueError("Invalid instance id")

        item_id = uuid.uuid4().hex
        stored_file = ""
        size_bytes = 0
        fallback_title = kind.capitalize()

        with self._locked():
            if src_path is not None:
                src = Path(src_path).expanduser()
                if not src.exists() or not src.is_file():
                    raise ValueError("Selected file does not exist")
                st = src.stat()
                if st.st_size > MAX_FILE_BYTES:
                    raise ValueError("File exceeds the 50 MiB limit")
                safe_ext = _safe_ext(ext or src.suffix, default=".bin")
                stored_file = f"{item_id}{safe_ext}"
                dest = self._safe_file_path(stored_file)
                if dest is None:
                    raise ValueError("Invalid destination path")
                with tempfile.NamedTemporaryFile("wb", dir=self.files_dir, delete=False) as out:
                    tmp_name = out.name
                    try:
                        copied = 0
                        with src.open("rb") as inp:
                            while chunk := inp.read(1024 * 1024):
                                copied += len(chunk)
                                if copied > MAX_FILE_BYTES:
                                    raise ValueError("File exceeds the 50 MiB limit")
                                out.write(chunk)
                        out.flush()
                        os.chmod(tmp_name, 0o600)
                        os.fsync(out.fileno())
                        os.replace(tmp_name, dest)
                        size_bytes = copied
                    finally:
                        Path(tmp_name).unlink(missing_ok=True)
                fallback_title = src.name
            elif raw_bytes is not None:
                if len(raw_bytes) > MAX_FILE_BYTES:
                    raise ValueError("File exceeds the 50 MiB limit")
                default_ext = ".png" if kind == "screenshot" else ".bin"
                safe_ext = _safe_ext(ext, default=default_ext)
                stored_file = f"{item_id}{safe_ext}"
                dest = self._safe_file_path(stored_file)
                if dest is None:
                    raise ValueError("Invalid destination path")
                _atomic_write_bytes(dest, raw_bytes, mode=0o600)
                size_bytes = len(raw_bytes)

            now = time.time()
            item = {
                "id": item_id,
                "instance_id": instance_id,
                "kind": kind,
                "title": _clean_title(title, fallback=fallback_title),
                "content": str(content or ""),
                "file": stored_file,
                "size_bytes": size_bytes,
                "created_at": now,
                "updated_at": now,
            }
            try:
                data = self._read_unlocked()
                inst, _ = self._ensure_instance_unlocked(data, instance_id, name=instance_name)
                inst["updated_at"] = now
                data["items"].append(item)
                self._write_unlocked(data)
            except Exception:
                if stored_file:
                    self._unlink_file(stored_file)
                raise
            return dict(item)

    def update_item(
        self,
        item_id: str,
        *,
        title: str | None = None,
        content: str | None = None,
        kind: str | None = None,
        instance_id: str | None = None,
    ) -> dict:
        if kind is not None and kind not in VALID_KINDS:
            raise ValueError(f"Invalid item kind: {kind}")
        with self._locked():
            data = self._read_unlocked()
            item = self._find_item(data, item_id)
            if item is None:
                raise KeyError(f"Item not found: {item_id}")
            now = time.time()
            if instance_id is not None and instance_id != item.get("instance_id"):
                if self._find_instance(data, instance_id) is None:
                    raise KeyError(f"Instance not found: {instance_id}")
                item["instance_id"] = instance_id
            if title is not None:
                cleaned = _clean_title(title, fallback="")
                if not cleaned:
                    raise ValueError("Title cannot be empty")
                item["title"] = cleaned
            if content is not None:
                item["content"] = str(content)
            if kind is not None:
                item["kind"] = kind
            item["updated_at"] = now
            if inst := self._find_instance(data, item["instance_id"]):
                inst["updated_at"] = now
            self._write_unlocked(data)
            return dict(item)

    def delete_item(self, item_id: str) -> bool:
        removed_file = ""
        with self._locked():
            data = self._read_unlocked()
            kept = []
            found = False
            for item in data["items"]:
                if item.get("id") == item_id:
                    found = True
                    removed_file = str(item.get("file") or "")
                else:
                    kept.append(item)
            if not found:
                return False
            data["items"] = kept
            self._write_unlocked(data)
        if removed_file:
            self._unlink_file(removed_file)
        return True

    def item_path(self, item_id: str) -> Path | None:
        with self._locked():
            data = self._read_unlocked()
            item = self._find_item(data, item_id)
            if item is None:
                return None
            fname = str(item.get("file") or "")
        path = self._safe_file_path(fname)
        if path is not None and path.exists() and path.is_file():
            return path
        return None

    def clear_all(self) -> int:
        with self._locked():
            data = self._read_unlocked()
            files = [str(i.get("file") or "") for i in data["items"] if i.get("file")]
            count = len(data["items"])
            self._write_unlocked(_empty_index())
        for fname in files:
            self._unlink_file(fname)
        return count


class InstanceMemory:
    """Manages one FreeDive instance's ephemeral cache + persistent Saved store."""

    def __init__(
        self,
        session_id: str,
        *,
        saved_dir: Path | None = None,
        saved_path: Path | None = None,
        legacy_path: Path | None = None,
        cache_dir: Path = _CACHE_DIR,
        instance_name: str | None = None,
    ):
        self.session_id = session_id
        self.instance_name = instance_name or _format_instance_name()
        if saved_dir is not None:
            resolved_dir = Path(saved_dir)
            resolved_legacy = Path(legacy_path) if legacy_path is not None else resolved_dir.parent / "memory.json"
        elif saved_path is not None:
            sp = Path(saved_path)
            resolved_dir = sp.parent / "saved"
            resolved_legacy = Path(legacy_path) if legacy_path is not None else sp
        else:
            resolved_dir = _SAVED_DIR
            resolved_legacy = Path(legacy_path) if legacy_path is not None else _LEGACY_SAVED_PATH
        self.saved_store = SavedStore(resolved_dir, legacy_path=resolved_legacy)
        self.saved_path = self.saved_store.index_path
        self.cache_dir = Path(cache_dir)
        self.cache_path = self.cache_dir / f"{session_id}.json"
        self.pid = os.getpid()
        self.commands: list[dict[str, str]] = []
        self.session_notes: list[str] = []
        self._closed = False
        self._prune_dead_caches()
        self._flush_cache()
        atexit.register(self.cleanup)

    @property
    def saved_notes(self) -> list[str]:
        items = self.saved_store.load()["items"]
        return [
            str(i.get("content", ""))
            for i in items
            if i.get("kind") == "note" and str(i.get("content", "")).strip()
        ][-MAX_SAVED_NOTES:]

    def _prune_dead_caches(self) -> None:
        """Delete orphaned session caches left behind by crashed/killed instances."""
        try:
            if not self.cache_dir.exists():
                return
            for p in self.cache_dir.glob("*.json"):
                if p == self.cache_path:
                    continue
                try:
                    data = json.loads(p.read_text(encoding="utf-8"))
                    pid = int(data.get("pid", 0))
                    if not _pid_alive(pid):
                        p.unlink(missing_ok=True)
                except Exception:
                    p.unlink(missing_ok=True)
        except OSError:
            pass

    def _flush_cache(self) -> None:
        if self._closed:
            return
        try:
            self.cache_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
            payload = {
                "session_id": self.session_id,
                "pid": self.pid,
                "updated_at": round(time.time(), 2),
                "notes": self.session_notes[-MAX_SESSION_NOTES:],
                "commands": self.commands[-MAX_SESSION_COMMANDS:],
            }
            _atomic_write_json(self.cache_path, payload, mode=0o600)
        except OSError:
            pass

    def add_command(self, command: str, outcome: str) -> None:
        cmd = " ".join(command.strip().split())[:200]
        res = " ".join(outcome.strip().split())[:200]
        if not cmd:
            return
        self.commands.append({"command": cmd, "outcome": res})
        del self.commands[:-MAX_SESSION_COMMANDS]
        self._flush_cache()

    def add_session_note(self, fact: str) -> None:
        fact = _clean_fact(fact)
        if not fact:
            return
        if fact not in self.session_notes:
            self.session_notes.append(fact)
            del self.session_notes[:-MAX_SESSION_NOTES]
            self._flush_cache()

    def add_saved_password(self, payload: str) -> dict | None:
        title, secret = split_password_payload(payload)
        if not secret:
            return None
        return self.saved_store.add_item(
            self.session_id,
            "password",
            title=title,
            content=secret,
            instance_name=self.instance_name,
        )

    def add_saved_screenshot(self, raw_bytes: bytes, title: str = "Screenshot", ext: str = ".png") -> dict:
        clean = _clean_title(title, fallback="Screenshot", limit=80)
        return self.saved_store.add_item(
            self.session_id,
            "screenshot",
            title=clean,
            content="",
            raw_bytes=raw_bytes,
            ext=ext,
            instance_name=self.instance_name,
        )

    def add_saved_item(
        self,
        kind: str,
        title: str,
        content: str = "",
        src_path: str | Path | None = None,
        raw_bytes: bytes | None = None,
        ext: str = "",
    ) -> dict:
        if kind == "note" and looks_like_password(content):
            return self.add_saved_password(content) or self.saved_store.add_item(
                self.session_id,
                "password",
                title=_clean_title(title, fallback="Password"),
                content=content,
                instance_name=self.instance_name,
            )
        return self.saved_store.add_item(
            self.session_id,
            kind,
            title=title,
            content=content,
            src_path=src_path,
            raw_bytes=raw_bytes,
            ext=ext,
            instance_name=self.instance_name,
        )

    def add_saved_note(self, fact: str) -> dict | None:
        fact = _clean_fact(fact, limit=500)
        if not fact:
            return None
        if looks_like_password(fact):
            return self.add_saved_password(fact)
        existing = self.saved_store.load()["items"]
        for item in existing:
            if (
                item.get("instance_id") == self.session_id
                and item.get("kind") == "note"
                and item.get("content") == fact
            ):
                return item
        title = _clean_title(fact.splitlines()[0][:48], fallback="Note")
        return self.saved_store.add_item(
            self.session_id,
            "note",
            title=title,
            content=fact,
            instance_name=self.instance_name,
        )

    def forget(self, needle: str) -> int:
        low = needle.strip().lower()
        if not low:
            return 0
        before_s = len(self.session_notes)
        self.session_notes = [n for n in self.session_notes if low not in n.lower()]
        removed = before_s - len(self.session_notes)
        if removed:
            self._flush_cache()
        items = self.saved_store.load()["items"]
        for item in items:
            title_match = low in str(item.get("title", "")).lower()
            # Never match substrings inside password values.
            content_match = item.get("kind") != "password" and low in str(item.get("content", "")).lower()
            if title_match or content_match:
                if self.saved_store.delete_item(str(item["id"])):
                    removed += 1
        return removed

    def clear_session(self) -> None:
        self.session_notes.clear()
        self.commands.clear()
        self._flush_cache()

    def clear_saved(self) -> None:
        self.saved_store.clear_all()

    def summary(self) -> str:
        parts: list[str] = []
        items = self.saved_store.load()["items"]
        saved_descriptions: list[str] = []
        for item in items[-10:]:
            kind = item.get("kind", "note")
            if kind == "password":
                saved_descriptions.append(f"[password saved] {item.get('title', 'Password')}")
            elif kind in ("screenshot", "image", "file"):
                saved_descriptions.append(f"[{kind}] {item.get('title', kind)}")
            else:
                saved_descriptions.append(str(item.get("content") or item.get("title") or ""))
        saved_descriptions = [s for s in saved_descriptions if s]
        if saved_descriptions:
            parts.append("Saved: " + "; ".join(saved_descriptions))
        if self.session_notes:
            parts.append("This session: " + "; ".join(self.session_notes[-10:]))
        if not parts:
            return "Nothing saved in memory yet."
        return " | ".join(parts)

    def prompt_text(self) -> str:
        """Compact text block injected into the planner prompt.

        CRITICAL: Raw `content` of `kind == "password"` items is NEVER included.
        """
        sections: list[str] = []
        items = self.saved_store.load()["items"][-20:]
        if items:
            lines: list[str] = []
            for item in items:
                kind = item.get("kind", "note")
                title = str(item.get("title") or kind)
                if kind == "password":
                    lines.append(f"- [password saved] {title}")
                elif kind in ("screenshot", "image", "file"):
                    lines.append(f"- [{kind} saved] {title}")
                else:
                    body = str(item.get("content") or title).strip()
                    lines.append(f"- {body}")
            if lines:
                sections.append("Saved local memory:\n" + "\n".join(lines))
        if self.session_notes:
            sections.append("Session notes (this run only):\n" + "\n".join(f"- {n}" for n in self.session_notes[-15:]))
        if self.commands:
            sections.append(
                "Recent commands in this session (oldest first):\n"
                + "\n".join(f"- {c['command']} -> {c['outcome']}" for c in self.commands[-8:])
            )
        return "\n\n".join(sections)

    def cleanup(self) -> None:
        """Delete this instance's ephemeral cache file while keeping Saved store intact."""
        if self._closed:
            return
        self._closed = True
        try:
            self.cache_path.unlink(missing_ok=True)
        except OSError:
            pass


class DownloadWatcher:
    """Watches ~/Downloads and copies newly completed files into the current SavedStore instance."""

    _SKIP_SUFFIXES = (".part", ".crdownload", ".tmp", ".opdownload")
    _IMAGE_SUFFIXES = (".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg", ".bmp")

    def __init__(
        self,
        memory: InstanceMemory,
        downloads_dir: Path | None = None,
        on_saved: Callable[[dict], None] | None = None,
        poll_interval_s: float = 2.0,
    ):
        self.memory = memory
        self.downloads_dir = Path(downloads_dir) if downloads_dir is not None else (Path.home() / "Downloads")
        self.on_saved = on_saved
        self.poll_interval_s = poll_interval_s
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None
        # Maps filename -> (size, mtime_ns) so deleted/re-downloaded files are re-imported cleanly.
        self._seen: dict[str, tuple[int, int]] = {}
        self._pending: dict[str, int] = {}

    def _snapshot_existing(self) -> None:
        """Snapshot pre-existing downloads so only new downloads after startup are imported."""
        self._seen.clear()
        self._pending.clear()
        try:
            if not self.downloads_dir.is_dir():
                return
            for entry in self.downloads_dir.iterdir():
                try:
                    st = entry.stat()
                    self._seen[entry.name] = (st.st_size, st.st_mtime_ns)
                except OSError:
                    self._seen[entry.name] = (-1, -1)
        except OSError:
            pass

    def _resolve_candidate(self, entry: Path, root: Path) -> Path | None:
        name = entry.name
        if not name or name.startswith("."):
            return None
        low = name.lower()
        if any(low.endswith(suf) for suf in self._SKIP_SUFFIXES):
            return None
        try:
            if entry.is_dir():
                return None
            resolved = entry.resolve()
            if not resolved.is_relative_to(root) or not resolved.is_file():
                return None
            return resolved
        except OSError:
            return None

    def scan_once(self) -> list[dict]:
        """Poll `downloads_dir` once; saves files whose size stayed stable across two consecutive polls."""
        saved_items: list[dict] = []
        try:
            if not self.downloads_dir.is_dir():
                return saved_items
            root = self.downloads_dir.resolve()
            entries = list(self.downloads_dir.iterdir())
        except OSError:
            return saved_items

        present_names: set[str] = set()
        for entry in entries:
            name = entry.name
            present_names.add(name)
            resolved = self._resolve_candidate(entry, root)
            if resolved is None:
                self._pending.pop(name, None)
                continue
            try:
                st = resolved.stat()
                size = st.st_size
                fp = (size, st.st_mtime_ns)
            except OSError:
                self._pending.pop(name, None)
                continue
            if self._seen.get(name) == fp:
                continue
            if size > MAX_FILE_BYTES:
                self._seen[name] = fp
                self._pending.pop(name, None)
                continue
            prev_size = self._pending.get(name)
            if prev_size is None or prev_size != size:
                self._pending[name] = size
                continue
            # Size unchanged across two consecutive polls -> completed download.
            kind = "image" if entry.suffix.lower() in self._IMAGE_SUFFIXES else "file"
            try:
                item = self.memory.add_saved_item(kind, title=name, src_path=resolved)
            except (OSError, ValueError):
                self._pending.pop(name, None)
                continue
            self._seen[name] = fp
            self._pending.pop(name, None)
            saved_items.append(item)
            if self.on_saved is not None:
                try:
                    self.on_saved(item)
                except Exception:
                    pass

        for stale in [n for n in self._pending if n not in present_names]:
            self._pending.pop(stale, None)
        for gone in [n for n in self._seen if n not in present_names]:
            self._seen.pop(gone, None)
        return saved_items

    def _run(self) -> None:
        while not self._stop.wait(self.poll_interval_s):
            self.scan_once()

    def start(self) -> None:
        if self._thread is not None and self._thread.is_alive():
            return
        self._stop.clear()
        self._snapshot_existing()
        self._thread = threading.Thread(target=self._run, name="freedive-downloads", daemon=True)
        self._thread.start()

    def stop(self, timeout: float = 2.0) -> None:
        self._stop.set()
        thread = self._thread
        self._thread = None
        if thread is not None and thread.is_alive() and thread is not threading.current_thread():
            thread.join(timeout=timeout)


class OverlayCache:
    """Ephemeral per-session overlay state (`~/.cache/freedive/overlays/<session_id>/`).

    Tracks active draw command lines in `current_overlay.json` (0o600) and stores
    the latest rendered overlay snapshot in `current_overlay.png` (0o600) inside
    a 0o700 directory. Dead or expired (>2h) session directories are pruned on
    startup, and this session's directory is deleted on exit.
    """

    _SESSION_ID_RE = re.compile(r"^[A-Za-z0-9_-]{1,64}$")

    def __init__(self, session_id: str, cache_dir: Path = _OVERLAY_CACHE_DIR):
        if not isinstance(session_id, str) or not self._SESSION_ID_RE.fullmatch(session_id):
            raise ValueError(f"Invalid overlay session_id: {session_id!r}")
        self.session_id = session_id
        self.cache_dir = Path(cache_dir).resolve()
        self.session_dir = (self.cache_dir / session_id).resolve()
        if self.session_dir.parent != self.cache_dir:
            raise ValueError("Overlay session_dir escapes cache_dir")
        self.json_path = self.session_dir / "current_overlay.json"
        self.png_path = self.session_dir / "current_overlay.png"
        self.pid = os.getpid()
        self._commands: list[str] = []
        self._closed = False
        self._prune_stale()
        self._ensure_dir()
        self._flush()
        atexit.register(self.cleanup)

    def _check_containment(self) -> bool:
        try:
            return self.session_dir.resolve().parent == self.cache_dir.resolve()
        except OSError:
            return False

    def _ensure_dir(self) -> None:
        if not self._check_containment():
            return
        try:
            self.cache_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
            self.session_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
            os.chmod(self.cache_dir, 0o700)
            os.chmod(self.session_dir, 0o700)
        except OSError:
            pass

    def _prune_stale(self) -> None:
        try:
            if not self.cache_dir.is_dir():
                return
            now = time.time()
            for entry in self.cache_dir.iterdir():
                if entry == self.session_dir or not entry.is_dir():
                    continue
                if entry.resolve().parent != self.cache_dir:
                    continue
                stale = False
                meta_path = entry / "current_overlay.json"
                try:
                    if meta_path.is_file():
                        data = json.loads(meta_path.read_text(encoding="utf-8"))
                        pid = int(data.get("pid", 0))
                        # Never delete a directory belonging to a live process.
                        if not _pid_alive(pid):
                            stale = True
                    else:
                        if (now - entry.stat().st_mtime) > STALE_OVERLAY_AGE_S:
                            stale = True
                except Exception:
                    if (now - entry.stat().st_mtime) > STALE_OVERLAY_AGE_S:
                        stale = True
                if stale:
                    shutil.rmtree(entry, ignore_errors=True)
        except OSError:
            pass

    def _flush(self) -> None:
        if self._closed or not self._check_containment():
            return
        try:
            self._ensure_dir()
            payload = {
                "session_id": self.session_id,
                "pid": self.pid,
                "updated_at": round(time.time(), 2),
                "commands": list(self._commands),
            }
            _atomic_write_json(self.json_path, payload, mode=0o600)
        except OSError:
            pass

    @property
    def lines(self) -> list[str]:
        return list(self._commands)

    def record_line(self, line: str) -> None:
        raw = " ".join((line or "").strip().split())
        if not raw:
            return
        low = raw.lower()
        if low == "clear" or low.startswith("clear "):
            self.clear()
            return
        self._commands.append(raw)
        self._flush()

    def clear(self) -> None:
        self._commands.clear()
        try:
            self.png_path.unlink(missing_ok=True)
        except OSError:
            pass
        self._flush()

    def undo(self) -> str | None:
        if not self._commands:
            return None
        removed = self._commands.pop()
        self._flush()
        return removed

    def has_active(self) -> bool:
        if self._commands:
            return True
        try:
            return self.png_path.is_file() and self.png_path.stat().st_size > 0
        except OSError:
            return False

    def commands(self) -> list[str]:
        return list(self._commands)

    def cleanup(self) -> None:
        if self._closed:
            return
        self._closed = True
        try:
            atexit.unregister(self.cleanup)
        except Exception:
            pass
        if not self._check_containment():
            return
        try:
            shutil.rmtree(self.session_dir, ignore_errors=True)
        except OSError:
            pass


def composite_overlay_png(frame_bytes: bytes, overlay_png: Path | bytes | None) -> bytes:
    """Alpha-composite an optional RGBA overlay PNG over `frame_bytes` and return PNG bytes."""
    from PIL import Image

    with Image.open(BytesIO(frame_bytes)) as base_img:
        base = base_img.convert("RGBA")

    overlay_data: bytes | None = None
    if isinstance(overlay_png, Path):
        try:
            if overlay_png.is_file() and overlay_png.stat().st_size > 0:
                overlay_data = overlay_png.read_bytes()
        except OSError:
            overlay_data = None
    elif isinstance(overlay_png, (bytes, bytearray)) and len(overlay_png) > 0:
        overlay_data = bytes(overlay_png)

    if overlay_data:
        try:
            with Image.open(BytesIO(overlay_data)) as ov_img:
                overlay = ov_img.convert("RGBA")
                if overlay.size != base.size:
                    resample = getattr(getattr(Image, "Resampling", Image), "LANCZOS")
                    overlay = overlay.resize(base.size, resample)
                base = Image.alpha_composite(base, overlay)
        except Exception:
            pass

    out = BytesIO()
    base.save(out, format="PNG")
    return out.getvalue()
