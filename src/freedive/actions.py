"""User-configurable instant action registry (`~/.config/freedive/actions.toml`).

Auto-seeds sensible Linux/CachyOS/Niri defaults on first load (dir 0o700, file 0o600).
All matched actions expand to standard FreeDive command lines with strict allowlisting.
No shell execution or arbitrary command strings are ever emitted.
"""

from __future__ import annotations

import os
import re
import secrets
import shutil
import tempfile
import tomllib
from dataclasses import dataclass
from pathlib import Path

from .commands import quote

ACTIONS_PATH = Path.home() / ".config" / "freedive" / "actions.toml"

DEFAULT_TERMINAL_COMMANDS = frozenset(
    {
        "fastfetch",
        "htop",
        "btop",
        "nvtop",
        "cava",
        "yazi",
        "ncdu",
        "neofetch",
        "top",
        "fish",
    }
)

_TERMINAL_CANDIDATES = ("ghostty", "kitty", "alacritty", "foot", "wezterm", "konsole")
_BROWSER_CANDIDATES = ("chromium", "firefox", "brave", "google-chrome", "zen-browser", "vivaldi")
_NOTES_CANDIDATES = ("obsidian", "logseq", "joplin", "gnome-text-editor", "kate")
_EDITOR_CANDIDATES = ("zed", "code", "codium", "neovide", "kate", "gnome-text-editor")
_FILES_CANDIDATES = ("nautilus", "dolphin", "thunar", "nemo", "yazi", "pcmanfm")

_TERM_CMD_TOKEN_RX = re.compile(r"^[a-z0-9][a-z0-9_-]{0,31}$")
_SAFE_APP_NAME_RX = re.compile(r"^[a-z0-9][a-z0-9 ._+-]{0,47}$")
_CUSTOM_VERB_RX = re.compile(r"^(?:open|press|type)\s+\S")

_WORD_NUMS = {
    "one": 1,
    "two": 2,
    "three": 3,
    "four": 4,
    "five": 5,
    "six": 6,
    "seven": 7,
    "eight": 8,
    "nine": 9,
    "ten": 10,
    "eleven": 11,
    "twelve": 12,
    "sixteen": 16,
}

_OPEN_TERM_WITH_RX = re.compile(
    r"^(?:open|launch|start)\s+(?:(?:my|the|a|new)\s+)?terminal\s+(?:with|running)\s+([a-z0-9_-]+)$",
    re.I,
)
_TILE_TERM_RX = re.compile(
    r"^tile\s+([a-z0-9_-]+)(?:\s+(?:next\s+to\s+it|beside\s+it|next\s+to\s+that|beside\s+that))?$",
    re.I,
)
_RANDOM_DIGITS_RX = re.compile(
    r"^(?:generate|make|create)\s+(?:a\s+)?(?:random\s+)?(\d{1,3}|"
    + "|".join(_WORD_NUMS)
    + r")[-\s]+digit\s+(?:ticket|number|code|id)(?:\s+and\s+type\s+it)?$",
    re.I,
)
_BRING_FOCUS_RX = re.compile(r"^(?:bring|focus)\s+(?:up\s+)?(.+)$", re.I)
_HIDE_APP_RX = re.compile(r"^hide\s+(.+)$", re.I)

# Phrases that belong to Niri/browser/HUD/overlay built-in routes, never app focus/hide.
_RESERVED_FOCUS_TARGETS = frozenset(
    {
        "left",
        "right",
        "up",
        "down",
        "bar",
        "the bar",
        "freedive bar",
        "free dive bar",
        "overlay",
        "the overlay",
        "address bar",
        "the address bar",
        "location bar",
        "the location bar",
        "search bar",
        "the search bar",
        "url bar",
        "the url bar",
    }
)
_RESERVED_FOCUS_PREFIXES = (
    "window ",
    "the window",
    "column ",
    "the column",
    "monitor ",
    "the monitor",
    "left monitor",
    "right monitor",
    "the left monitor",
    "the right monitor",
    "workspace ",
    "the workspace",
    "desktop ",
    "the desktop",
    "back ",
    "it",
    "this",
    "that",
    "them",
)


@dataclass(frozen=True)
class ActionsConfig:
    aliases: dict[str, str]
    terminal_commands: frozenset[str]
    custom: dict[str, tuple[str, ...]]
    path: Path

    def resolve(self, name: str) -> str | None:
        return resolve_alias(name, self)

    def is_allowed_command(self, cmd: str) -> bool:
        return is_allowed_term_cmd(cmd, self)


def _first_installed(candidates: tuple[str, ...], fallback: str) -> str:
    for name in candidates:
        if shutil.which(name):
            return name
    return fallback


def default_aliases() -> dict[str, str]:
    return {
        "my terminal": _first_installed(_TERMINAL_CANDIDATES, "kitty"),
        "my browser": _first_installed(_BROWSER_CANDIDATES, "chromium"),
        "my notes": _first_installed(_NOTES_CANDIDATES, "obsidian"),
        "my editor": _first_installed(_EDITOR_CANDIDATES, "code"),
        "my files": _first_installed(_FILES_CANDIDATES, "files"),
    }


def _default_config(path: Path) -> ActionsConfig:
    return ActionsConfig(
        aliases=default_aliases(),
        terminal_commands=DEFAULT_TERMINAL_COMMANDS,
        custom={},
        path=path,
    )


def _seed_toml_text(aliases: dict[str, str]) -> str:
    alias_lines = "\n".join(f'"{k}" = "{v}"' for k, v in aliases.items())
    cmd_items = ", ".join(f'"{cmd}"' for cmd in sorted(DEFAULT_TERMINAL_COMMANDS))
    return (
        "# FreeDive instant action registry.\n"
        "# Edit safely; unknown commands are ignored and fall through to the planner.\n"
        "\n"
        "[aliases]\n"
        f"{alias_lines}\n"
        "\n"
        "[terminal_commands]\n"
        f"allowed = [{cmd_items}]\n"
        "\n"
        "[custom]\n"
        '# "standup notes" = "open obsidian | press control+n"\n'
    )


def _atomic_write_text(path: Path, text: str) -> None:
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    try:
        os.chmod(path.parent, 0o700)
    except OSError:
        pass
    with tempfile.NamedTemporaryFile("w", encoding="utf-8", dir=path.parent, delete=False) as out:
        tmp = out.name
        try:
            out.write(text)
            out.flush()
            os.chmod(tmp, 0o600)
            os.fsync(out.fileno())
            os.replace(tmp, path)
        finally:
            Path(tmp).unlink(missing_ok=True)


def _parse_custom_steps(raw: object) -> tuple[str, ...] | None:
    if isinstance(raw, str):
        parts = [p.strip() for p in raw.split("|")]
    elif isinstance(raw, list) and all(isinstance(p, str) for p in raw):
        parts = [p.strip() for p in raw]
    else:
        return None
    steps: list[str] = []
    for part in parts:
        if not part or "\n" in part or "\r" in part or not _CUSTOM_VERB_RX.match(part):
            return None
        steps.append(part)
    return tuple(steps) if steps else None


def load_actions(path: Path | None = None) -> ActionsConfig:
    """Load `~/.config/freedive/actions.toml`, auto-seeding defaults if absent."""
    target = Path(path) if path is not None else ACTIONS_PATH
    if not target.exists():
        aliases = default_aliases()
        try:
            _atomic_write_text(target, _seed_toml_text(aliases))
        except OSError:
            pass
        return ActionsConfig(
            aliases=aliases,
            terminal_commands=DEFAULT_TERMINAL_COMMANDS,
            custom={},
            path=target,
        )
    try:
        data = tomllib.loads(target.read_text(encoding="utf-8-sig"))
    except (OSError, tomllib.TOMLDecodeError):
        return _default_config(target)

    apps: dict[str, str] = {}
    raw_apps = data.get("apps")
    if isinstance(raw_apps, dict):
        for k, v in raw_apps.items():
            if isinstance(k, str) and isinstance(v, str) and k.strip() and v.strip():
                apps[k.strip().lower()] = v.strip()

    aliases: dict[str, str] = {}
    raw_aliases = data.get("aliases")
    if isinstance(raw_aliases, dict):
        for k, v in raw_aliases.items():
            if isinstance(k, str) and isinstance(v, str) and k.strip() and v.strip():
                val = v.strip()
                aliases[k.strip().lower()] = apps.get(val.lower(), val)
    for k, v in apps.items():
        aliases.setdefault(k, v)

    allowed_cmds: set[str] = set()
    raw_cmds = data.get("terminal_commands")
    if isinstance(raw_cmds, dict):
        raw_list = raw_cmds.get("allowed")
        if isinstance(raw_list, list):
            for entry in raw_list:
                if isinstance(entry, str):
                    tok = entry.strip().lower()
                    if _TERM_CMD_TOKEN_RX.fullmatch(tok):
                        allowed_cmds.add(tok)
        for k, v in raw_cmds.items():
            if k == "allowed":
                continue
            tok = k.strip().lower() if isinstance(k, str) else ""
            if _TERM_CMD_TOKEN_RX.fullmatch(tok) and (v is True or isinstance(v, str)):
                allowed_cmds.add(tok)
    elif isinstance(raw_cmds, list):
        for entry in raw_cmds:
            if isinstance(entry, str):
                tok = entry.strip().lower()
                if _TERM_CMD_TOKEN_RX.fullmatch(tok):
                    allowed_cmds.add(tok)

    if not allowed_cmds:
        allowed_cmds = set(DEFAULT_TERMINAL_COMMANDS)

    custom: dict[str, tuple[str, ...]] = {}
    raw_custom = data.get("custom")
    if isinstance(raw_custom, dict):
        for phrase, mapping in raw_custom.items():
            if not isinstance(phrase, str):
                continue
            key = " ".join(phrase.strip().lower().split())
            if not key:
                continue
            steps = _parse_custom_steps(mapping)
            if steps is not None:
                custom[key] = steps

    return ActionsConfig(
        aliases=aliases,
        terminal_commands=frozenset(allowed_cmds),
        custom=custom,
        path=target,
    )


def resolve_alias(name: str, cfg: ActionsConfig | None = None) -> str | None:
    """Resolve an exact alias from `actions.toml` (case-insensitive)."""
    key = " ".join((name or "").strip().lower().split())
    if not key:
        return None
    config = cfg if cfg is not None else load_actions()
    return config.aliases.get(key)


def is_allowed_term_cmd(cmd: str, cfg: ActionsConfig | None = None) -> bool:
    """True only when `cmd` is a single safe token present in `[terminal_commands]`."""
    tok = (cmd or "").strip().lower()
    if not _TERM_CMD_TOKEN_RX.fullmatch(tok):
        return False
    config = cfg if cfg is not None else load_actions()
    return tok in config.terminal_commands


def generate_random_digits(count: int) -> str:
    """Generate `count` cryptographically random ASCII digits (clamped to 1..=32)."""
    n = max(1, min(32, int(count)))
    return "".join(str(secrets.randbelow(10)) for _ in range(n))


def _clean_app_target(raw: str, cfg: ActionsConfig) -> str | None:
    name = " ".join((raw or "").strip().lower().split())
    if not name or name in _RESERVED_FOCUS_TARGETS:
        return None
    if any(name.startswith(prefix) for prefix in _RESERVED_FOCUS_PREFIXES):
        return None
    if len(name.split()) > 4:
        return None
    resolved = cfg.aliases.get(name)
    target = (resolved or name).strip().lower()
    if target.startswith("the "):
        target = target[4:].strip()
    if not target or not _SAFE_APP_NAME_RX.fullmatch(target):
        return None
    return target.replace(" ", "-")


def match_action(text: str, cfg: ActionsConfig | None = None) -> list[str] | None:
    """Match user text against the local actions registry.

    Returns a list of FreeDive command lines, or `None` if no safe local action matches.
    """
    if not isinstance(text, str) or "\n" in text or "\r" in text:
        return None
    norm = " ".join(text.strip().rstrip(".!?").split())
    if not norm:
        return None
    low = norm.lower()
    config = cfg if cfg is not None else load_actions()

    # 1. Exact user-defined [custom] mapping.
    if steps := config.custom.get(low):
        return list(steps)

    # 2. "open [my] terminal with <cmd>" / "tile <cmd> next to it" (strictly allowlisted).
    if m := _OPEN_TERM_WITH_RX.match(low):
        cmd = m.group(1).lower()
        if is_allowed_term_cmd(cmd, config):
            return [f"open freedive-term-{cmd}"]
        return None

    if m := _TILE_TERM_RX.match(low):
        cmd = m.group(1).lower()
        if is_allowed_term_cmd(cmd, config):
            return [f"open freedive-term-{cmd}"]
        return None

    # 3. "generate [a] random <N>-digit (ticket|number|code|id) [and type it]".
    if m := _RANDOM_DIGITS_RX.match(low):
        token = m.group(1).lower()
        count = _WORD_NUMS.get(token) if token in _WORD_NUMS else int(token)
        digits = generate_random_digits(count)
        return [f"type {quote(digits)}"]

    # 4. "bring <app>" / "focus <app>" -> open freedive-focus-<app>.
    if m := _BRING_FOCUS_RX.match(low):
        target = _clean_app_target(m.group(1), config)
        if target:
            return [f"open freedive-focus-{target}"]
        return None

    # 5. "hide <app>" -> open freedive-hide-<app>.
    if m := _HIDE_APP_RX.match(low):
        target = _clean_app_target(m.group(1), config)
        if target:
            return [f"open freedive-hide-{target}"]
        return None

    return None
