"""Instant voice quick-notes and to-do list stored atomically in ~/.config/freedive/saved/todos.json."""

from __future__ import annotations

import json
import os
import re
import time
from pathlib import Path
from typing import Any

from . import redact as redact_mod

_ADD_TODO_RE = re.compile(r"^(?:add\s+(?:to\s+)?(?:my\s+)?to[\s-]?do(?:\s+list)?|to[\s-]?do|quick\s+note)\s*[:,-]?\s*(.+)$", re.I)
_LIST_TODO_RE = re.compile(r"^(?:read|list|show|what(?:'s| is)\s+on)\s+(?:my\s+)?to[\s-]?dos?(?:\s+list)?$", re.I)
_DONE_TODO_RE = re.compile(r"^(?:complete|finish|check\s+off|done\s+with)\s+(?:to[\s-]?do\s+)?#?(\d+)$", re.I)
_CLEAR_TODO_RE = re.compile(r"^clear\s+(?:all\s+)?(?:my\s+)?to[\s-]?dos?(?:\s+list)?$", re.I)


def is_enabled() -> bool:
    val = os.environ.get("FREEDIVE_QUICKNOTES", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def todos_path() -> Path:
    xdg = os.environ.get("XDG_CONFIG_HOME", "").strip()
    base = Path(xdg) if xdg and Path(xdg).is_absolute() else Path.home() / ".config"
    return base / "freedive" / "saved" / "todos.json"


def load_todos() -> list[dict[str, Any]]:
    path = todos_path()
    if not path.is_file():
        return []
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
        if isinstance(data, list):
            return [x for x in data if isinstance(x, dict) and isinstance(x.get("text"), str)]
    except (OSError, ValueError):
        pass
    return []


def _save_todos(items: list[dict[str, Any]]) -> None:
    path = todos_path()
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.{os.getpid()}.tmp")
    with open(tmp, "w", encoding="utf-8") as fh:
        json.dump(items, fh, indent=2)
        fh.flush()
        os.fsync(fh.fileno())
    os.chmod(tmp, 0o600)
    os.replace(tmp, path)


def add_todo(text: str) -> str:
    clean = redact_mod.redact((text or "").strip())
    if not clean:
        return "Nothing to add."
    items = load_todos()
    items.append({"text": clean, "done": False, "created_at": round(time.time(), 1)})
    _save_todos(items)
    return f"Added to-do #{len(items)}: {clean}"


def list_todos() -> str:
    items = load_todos()
    open_items = [(i + 1, it["text"]) for i, it in enumerate(items) if not it.get("done")]
    if not open_items:
        return "Your to-do list is empty."
    lines = [f"{idx}. {txt}" for idx, txt in open_items[:8]]
    return "To-dos: " + " | ".join(lines)


def complete_todo(number: int) -> str:
    items = load_todos()
    idx = number - 1
    if idx < 0 or idx >= len(items):
        return f"To-do #{number} not found."
    items[idx]["done"] = True
    _save_todos(items)
    return f"Completed to-do #{number}: {items[idx]['text']}"


def clear_todos() -> str:
    _save_todos([])
    return "Cleared your to-do list."


def handle_spoken(text: str) -> str | None:
    if not is_enabled():
        return None
    s = (text or "").strip().rstrip(".!?")
    if _LIST_TODO_RE.match(s):
        return list_todos()
    if _CLEAR_TODO_RE.match(s):
        return clear_todos()
    if m := _DONE_TODO_RE.match(s):
        return complete_todo(int(m.group(1)))
    if m := _ADD_TODO_RE.match(s):
        return add_todo(m.group(1))
    return None
