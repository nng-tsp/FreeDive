"""Custom multi-step voice macros stored atomically in ~/.config/freedive/macros.json."""

from __future__ import annotations

import json
import os
import re
from pathlib import Path
from typing import Any

_DEFAULT_MACROS: dict[str, list[str]] = {
    "study mode": ["mute", "start pomodoro"],
    "focus mode": ["mute", "start 25 minute focus"],
    "break time": ["take a 5 minute break"],
}

_RUN_MACRO_RE = re.compile(r"^(?:run|start|trigger|activate)\s+(?:macro\s+)?(.+)$", re.I)
_LIST_MACROS_RE = re.compile(r"^(?:list|show|what\s+are)\s+(?:my\s+)?macros$", re.I)


def is_enabled() -> bool:
    val = os.environ.get("FREEDIVE_MACROS", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def macros_path() -> Path:
    xdg = os.environ.get("XDG_CONFIG_HOME", "").strip()
    base = Path(xdg) if xdg and Path(xdg).is_absolute() else Path.home() / ".config"
    return base / "freedive" / "macros.json"


def load_macros() -> dict[str, list[str]]:
    path = macros_path()
    merged = {k: list(v) for k, v in _DEFAULT_MACROS.items()}
    if not path.is_file():
        return merged
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return merged
    if isinstance(data, dict):
        for k, v in data.items():
            if isinstance(k, str) and isinstance(v, list):
                steps = [str(s).strip() for s in v if str(s).strip()]
                if steps:
                    merged[k.strip().lower()] = steps
    return merged


def save_macro(name: str, steps: list[str]) -> dict[str, Any]:
    key = name.strip().lower()
    clean_steps = [s.strip() for s in steps if s.strip()]
    if not key or not clean_steps:
        raise ValueError("Macro name and at least one step are required.")
    current = load_macros()
    current[key] = clean_steps
    path = macros_path()
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.{os.getpid()}.tmp")
    with open(tmp, "w", encoding="utf-8") as fh:
        json.dump(current, fh, indent=2)
        fh.flush()
        os.fsync(fh.fileno())
    os.chmod(tmp, 0o600)
    os.replace(tmp, path)
    return {"name": key, "steps": clean_steps}


def match_spoken(text: str) -> tuple[str, list[str]] | None:
    """Return `(macro_name, steps)` if `text` invokes a known macro, else None."""
    if not is_enabled():
        return None
    s = (text or "").strip().rstrip(".!?").lower()
    if not s:
        return None
    macros = load_macros()
    if s in macros:
        return s, macros[s]
    m = _RUN_MACRO_RE.match(s)
    if m:
        target = m.group(1).strip()
        if target in macros:
            return target, macros[target]
    return None


def handle_list_spoken(text: str) -> str | None:
    if not is_enabled():
        return None
    s = (text or "").strip().rstrip(".!?")
    if _LIST_MACROS_RE.match(s):
        names = sorted(load_macros().keys())
        return "Available macros: " + ", ".join(names)
    return None
