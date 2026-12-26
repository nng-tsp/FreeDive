"""Microsecond fuzzy voice-command matching powered by ``rapidfuzz`` (MIT).

Recovers from minor speech-to-text typos (e.g. ``"scrol down"`` -> ``"scroll down"``,
``"mut volume"`` -> ``"mute volume"``, ``"nex tab"`` -> ``"next tab"``) without
calling any LLM.

Safety invariant: ONLY non-destructive, reversible navigation/media/HUD commands
are eligible for fuzzy matching. Destructive commands (``close tab``, ``close window``,
``delete``, ``cut``, ``quit``, ``shutdown``, ``reboot``, ``lock screen``) are
strictly excluded so an STT typo can never close a window or delete data.

Disable via ``FREEDIVE_FUZZY=0`` (wired for the upcoming Settings module toggles).
"""

from __future__ import annotations

import os

# Curated non-destructive canonical phrases eligible for STT typo recovery.
SAFE_PHRASES: tuple[str, ...] = (
    # Scrolling & page navigation
    "scroll down",
    "scroll up",
    "page down",
    "page up",
    "go to top",
    "go to bottom",
    "scroll to top",
    "scroll to bottom",
    # Tabs & browser navigation (non-destructive only — no close tab/window)
    "next tab",
    "previous tab",
    "new tab",
    "reopen tab",
    "reopen closed tab",
    "refresh page",
    "reload page",
    "go back",
    "go forward",
    "address bar",
    "open address bar",
    "search bar",
    "zoom in",
    "zoom out",
    "reset zoom",
    # Media & volume (non-destructive)
    "volume up",
    "volume down",
    "mute volume",
    "unmute volume",
    "play pause",
    "pause music",
    "resume music",
    "next track",
    "previous track",
    # Niri / window focus navigation (non-destructive)
    "focus left",
    "focus right",
    "focus up",
    "focus down",
    "workspace up",
    "workspace down",
    "next workspace",
    "previous workspace",
    "toggle overview",
    "open overview",
    "toggle fullscreen",
    "maximize window",
    "center window",
    "open terminal",
    "open browser",
    "open files",
    # Overlay & HUD (non-destructive)
    "clear overlay",
    "hide overlay",
    "undo overlay",
    "show hud",
    "hide hud",
    # Safe editing
    "copy that",
    "select all",
)

# Pre-grouped by word count so we only compare against same-word-count phrases.
_PHRASES_BY_WORDS: dict[int, tuple[str, ...]] = {}
for _p in SAFE_PHRASES:
    _wc = len(_p.split())
    _PHRASES_BY_WORDS[_wc] = (*_PHRASES_BY_WORDS.get(_wc, ()), _p)


def is_enabled() -> bool:
    """Return False only if explicitly disabled via FREEDIVE_FUZZY=0."""
    val = os.environ.get("FREEDIVE_FUZZY", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def suggest_safe_command(low: str, *, min_score: float = 86.0) -> str | None:
    """Return a canonical safe command phrase if ``low`` is a close STT typo.

    Returns ``None`` if fuzzy matching is disabled, ``rapidfuzz`` is unavailable,
    the phrase is outside safe length/word-count bounds, or no candidate clears
    ``min_score``.
    """
    if not is_enabled() or not low:
        return None
    cleaned = " ".join(low.split())
    if len(cleaned) < 5 or len(cleaned) > 36:
        return None
    # Only fuzzy-match plain alphabetic words (never punctuated/malformed clauses).
    if not all(ch.isalpha() or ch == " " for ch in cleaned):
        return None
    words = cleaned.split()
    candidates = _PHRASES_BY_WORDS.get(len(words))
    if not candidates:
        return None
    # Skip exact matches (caller already tried exact matching).
    if cleaned in candidates:
        return None
    try:
        from rapidfuzz import fuzz, process
    except ImportError:
        return None

    hit = process.extractOne(
        cleaned,
        candidates,
        scorer=fuzz.ratio,
        score_cutoff=min_score,
    )
    if hit is None:
        return None
    matched_phrase, _score, _idx = hit
    # Guard against wild length mismatches even if ratio is high.
    if abs(len(matched_phrase) - len(cleaned)) > 3:
        return None
    return str(matched_phrase)
