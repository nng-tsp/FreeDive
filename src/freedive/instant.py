"""Instant commands: a small English grammar matched before any model call.

    open <app or folder>       -> open "<name>"
    scroll up|down [N]         -> scroll X Y 0 DY   (N notches of 3 lines, default 3)
    scroll down a [full] page | page down | scroll up 2 pages | half a page
                               -> scroll X Y 0 DY   (a page is 85% of the frame height)
    next tab | previous tab    -> press control+tab | press control+shift+tab
    zoom in | zoom out         -> press cmd+= | press cmd+-   (ctrl on Windows and Linux)
    find | open the find bar | go back | go forward | reload | new tab | undo
    (and Spanish: buscar en esta página, atrás, adelante, recargar, nueva pestaña, deshacer)
                               -> press cmd+f | cmd+[ | cmd+] | cmd+r | cmd+t | cmd+z
                                  (ctrl+f, alt+left, alt+right, ctrl+r, ctrl+t, ctrl+z off macOS)
                                  all but undo only in a known browser (is_browser)
    press <key chord>          -> press <chord>
    click | double click | right click   -> at the pointer
    type <text>                -> type "<text>"
    again | a little more      -> within 15 s of a scroll: the same scroll
                                  (a little more: half of it)
    another page | one more page -> the same scroll again within 15 s, else one page down

A match becomes ordinary command lines. The session runs them through the
safety gate and its mode (dry-run, background, drive) exactly like lines a
model wrote. Anything else, including a phrase that only looks like one of
these ("open the settings and turn on dark mode", "type a reply to Anna"),
returns None and goes to the model as before. No model, network or key is
needed for a match.
"""

from __future__ import annotations

import math
import re
import unicodedata
from dataclasses import dataclass
from urllib.parse import quote_plus

from . import actions, fuzzy_local
from .act.keys import parse_combo
from .local_router import route
from .platforms import resolve_platform
from .commands import MAX_TYPE_CHARS, quote
from .commands import MAX_OPEN_CHARS as MAX_LINK_CHARS
from .open_links import instant_link, link_error

REPEAT_WINDOW_S = 15.0
NOTCH_PX = 120  # one scroll notch: 3 lines of 40 px in screenshot space
DEFAULT_NOTCHES = 3
MAX_NOTCHES = 30
MAX_OPEN_CHARS = 60
PAGE_FRACTION = 0.85  # a page: this much of the frame height, so a little context stays
MAX_PAGES = 10

# Words that make a phrase a task for the model rather than an instant command.
_TASKY = re.compile(
    r"\b(and|then|in|into|on|onto|to|with|for|from|at|about|after|before|until|so|that|which|if)\b|[,;:!?]", re.I
)
_ARTICLE = re.compile(r"^(a|an|the|my|some|this|that|new)\b", re.I)
_OPEN_NAME = re.compile(r"^[\w .'&+~/-]+$")
_POLITE = re.compile(r"^(?:please\s+|(?:hey\s+)?(?:freefall|free\s*dive)[,\s]+|can you\s+|could you\s+)+", re.I)
# For trailing words (also app, folder and key below), match only the last
# separator and strip the rest. On a miss, \s+ retries at every space in a run.
_PLEASE_SUFFIX = re.compile(r"\splease[.!]*$", re.I)
_SCROLL = re.compile(
    r"^scroll\s+(up|down)(?:\s+(?:by\s+)?(\d{1,3})(?:\s+(?:times|notches|steps|lines))?|\s+(a\s+(?:little\s+)?bit|a\s+little|a\s+lot|more))?$",
    re.I,
)
_HSCROLL = re.compile(
    r"^scroll\s+(left|right)(?:\s+(?:by\s+)?(\d{1,3})(?:\s+(?:times|notches|steps|lines))?|\s+(a\s+(?:little\s+)?bit|a\s+little|a\s+lot|more))?$",
    re.I,
)
_NUM = {"a": 1, "one": 1, "1": 1, "two": 2, "three": 3, "four": 4, "five": 5}
_PAGE_SCROLL = re.compile(
    r"^(?:scroll|go|move)\s+(up|down)\s+(?:by\s+)?"
    r"(?:(half)\s+(?:a\s+|of\s+a\s+)?|(a|one|two|three|four|five|\d{1,2})\s+(?:full\s+|whole\s+|entire\s+)?)"
    r"(?:page|screen)s?$",
    re.I,
)
_PAGE_KEY = re.compile(r"^page\s+(up|down)$", re.I)
_ANOTHER_PAGE = re.compile(r"^(?:another|one\s+more|next)\s+(?:full\s+)?(?:page|screen)$|^another(?:\s+one)?$", re.I)
_TAB = re.compile(r"^(?:(?:go|switch)\s+to\s+)?(?:the\s+)?(next|previous|prev)\s+tab$", re.I)
_ZOOM = re.compile(r"^zoom\s+(in|out)$", re.I)
_CLICK = re.compile(r"^(?:(double|right)[\s-]+)?click(?:\s+(?:here|there|it|that))?$", re.I)
# Common app shortcuts, English and Spanish, by exact phrasing only: anything
# longer ("find Jev on this page", "go back to the inbox") goes to the model.
# Each is one key chord, so nothing is typed and no text field is involved.
_SHORTCUT_PHRASES = {
    "find": (
        r"find|find\s+(?:on|in)\s+(?:this\s+|the\s+)?page|(?:open|show)\s+(?:the\s+)?find(?:\s+bar)?"
        r"|search\s+(?:on\s+)?(?:this|the)\s+page"
        r"|abr[ea]\s+(?:la\s+)?barra\s+de\s+b[uú]squeda|buscar\s+en\s+(?:la|esta)\s+p[aá]gina"
    ),
    "back": r"(?:go\s+)?back|go\s+back\s+a\s+page|(?:ir\s+)?atr[aá]s|vuelve\s+atr[aá]s|volver(?:\s+atr[aá]s)?|regresar",
    "forward": r"go\s+forward|(?:ir\s+)?adelante|avanzar",  # a bare "forward" could mean an email
    "reload": (
        r"(?:reload|refresh)(?:\s+(?:the|this)\s+page)?"
        r"|(?:recarga|recargar|actualiza|actualizar)(?:\s+(?:la|esta)\s+p[aá]gina)?"
    ),
    "new_tab": r"(?:open\s+)?(?:a\s+)?new\s+tab|(?:abr[ea]\s+)?(?:una\s+)?nueva\s+pesta[nñ]a",
    "undo": r"undo(?:\s+(?:that|it|this))?|deshac(?:er|e)(?:\s+eso)?",
    "save": r"save(?:\s+(?:this|it|(?:the\s+)?(?:file|document)))?",
}
_SHORTCUT = re.compile("^(?:" + "|".join(f"(?P<{name}>{rx})" for name, rx in _SHORTCUT_PHRASES.items()) + ")$", re.I)
# These keys mean something else outside a browser: cmd+r is Run in Xcode and
# Reply in Mail, cmd+[ outdents in code editors, cmd+t opens the Fonts panel
# in Mail, cmd+f finds in the source, not on a page. They run locally only
# when the app input goes to is a known browser; anywhere else (or when the
# brain does not know the app) the phrase goes to the model. Undo is global.
BROWSER_ONLY = frozenset({"find", "back", "forward", "reload", "new_tab"})
# Browser app names as the clients report them (macOS localizedName, the
# Windows and Linux target's name), lowercased, without ".exe".
_BROWSER_NAMES = frozenset(
    {
        "chrome",
        "google-chrome",
        "google-chrome-stable",
        "brave-browser",
        "org.mozilla.firefox",
        "org.chromium.chromium",
        "com.google.chrome",
        "com.brave.browser",
        "app.zen_browser.zen",
        "microsoft-edge",
        "msedge",
        "edge",
        "arc",
        "orion",
        "zen",
        "zen browser",
        "duckduckgo",
        "librewolf",
        "tor browser",
        "mullvad browser",
        "waterfox",
        "floorp",
        "vivaldi",
        "sigmaos",
        "dia",
        "comet",
        "thorium",
        "yandex",
        "whale",
        "naver whale",
        "epiphany",
        "gnome web",
        "konqueror",
    }
)
# Families with channels and editions: "Google Chrome Canary", "Firefox
# Developer Edition", "Safari Technology Preview", "Microsoft Edge Beta".
_BROWSER_FAMILY = re.compile(
    r"^(?:google\s+chrome|chromium|microsoft\s+edge|mozilla\s+firefox|firefox|safari|brave(?:\s+browser)?|opera)"
    r"(?:\s.*)?$"
)


def is_browser(app: str | None) -> bool:
    """True when `app` (a reported or target app name) is a known web browser."""
    if not isinstance(app, str):
        return False
    name = re.sub(r"\.exe$", "", app.strip().lower()).strip()
    return name in _BROWSER_NAMES or bool(_BROWSER_FAMILY.match(name))


_SPOKEN_NUMS = {
    "0": "0",
    "zero": "0",
    "1": "1",
    "one": "1",
    "won": "1",
    "first": "1",
    "1st": "1",
    "2": "2",
    "two": "2",
    "to": "2",
    "too": "2",
    "second": "2",
    "2nd": "2",
    "3": "3",
    "three": "3",
    "tree": "3",
    "third": "3",
    "3rd": "3",
    "4": "4",
    "four": "4",
    "for": "4",
    "fore": "4",
    "fourth": "4",
    "4th": "4",
    "5": "5",
    "five": "5",
    "fifth": "5",
    "5th": "5",
    "6": "6",
    "six": "6",
    "sixth": "6",
    "6th": "6",
    "7": "7",
    "seven": "7",
    "seventh": "7",
    "7th": "7",
    "8": "8",
    "eight": "8",
    "ate": "8",
    "eighth": "8",
    "8th": "8",
    "9": "9",
    "nine": "9",
    "ninth": "9",
    "9th": "9",
}

_KEY_HOMOPHONES = frozenset({"won", "to", "too", "tree", "for", "fore", "ate"})
_PRESS_NUMS = {k: v for k, v in _SPOKEN_NUMS.items() if k not in _KEY_HOMOPHONES}

_WS_NUM_RX = re.compile(
    r"^(?:(?:go\s+to|switch\s+to|open|focus)\s+)?(?:the\s+)?"
    r"(?:(?:workspace|desktop)\s+(?P<a>\w+)|(?P<b>\w+)\s+(?:workspace|desktop)|(?:super|mod)\s+(?P<c>\w+))$",
    re.I,
)
_MOVE_WS_RX = re.compile(
    r"^move\s+(?:(?:this|the)\s+)?(?:window|column)?\s*(?:to\s+)?(?:the\s+)?"
    r"(?:(?:workspace|desktop)\s+(?P<a>\w+)|(?P<b>\w+)\s+(?:workspace|desktop))$",
    re.I,
)


_FILLER_PREFIX_RX = re.compile(
    r"^(?:(?:also|now|please|hey|ok|okay|and|then|can\s+you|could\s+you)[,\s]+)+",
    re.I,
)


_TAB_FILLER_RX = re.compile(r"\b(this|that|the|current|active)\s+(tab|window|page)\b", re.I)

_OVERLAY_CLEAR_RX = re.compile(
    r"^(?:(?:clear|hide)\s+(?:the\s+)?overlay|clear\s+(?:all\s+)?drawings)$",
    re.I,
)
_OVERLAY_UNDO_RX = re.compile(
    r"^(?:undo\s+(?:the\s+)?(?:overlay|last\s+drawing|drawing)|erase\s+last(?:\s+drawing)?)$",
    re.I,
)
_HUD_MOVE_RX = re.compile(
    r"^move\s+(?:the\s+)?(?:(?:freedive|free\s+dive)\s+)?(?:bar|hud)\s+to\s+(top|bottom)[-\s]+(left|center|middle|right)$",
    re.I,
)
_HUD_HIDE_RX = re.compile(r"^hide\s+(?:the\s+)?(?:(?:freedive|free\s+dive)\s+)?(?:bar|hud)$", re.I)
_HUD_SHOW_RX = re.compile(r"^show\s+(?:the\s+)?(?:(?:freedive|free\s+dive)\s+)?(?:bar|hud)$", re.I)

_VOLUME_STEP_RX = re.compile(r"^volume\s+(up|down)\s+(\d{1,3})\s*(?:%|percent)?$", re.I)
_VOLUME_SET_RX = re.compile(
    r"^(?:(?:set|turn)\s+(?:the\s+)?)?volume(?:\s+to)?\s+(\d{1,3})\s*(?:%|percent)?$",
    re.I,
)
_BROWSER_TAB_NUM_RX = re.compile(
    r"^(?:(?:switch|go|jump)\s+to\s+)?(?:the\s+)?tab\s+(?:number\s+)?(\w+)$",
    re.I,
)
_GOOGLE_SEARCH_RX = re.compile(
    r"^(?:(?:search\s+google\s+for|google)\s+(.+)|search\s+(?:for\s+)?(.+?)\s+(?:on|in)\s+google)$",
    re.I,
)
_YOUTUBE_SEARCH_RX = re.compile(
    r"^(?:(?:search\s+youtube\s+for|youtube)\s+(.+)|search\s+(?:for\s+)?(.+?)\s+(?:on|in)\s+youtube)$",
    re.I,
)
_WIKIPEDIA_SEARCH_RX = re.compile(
    r"^(?:(?:search\s+wikipedia\s+for|wikipedia\s+(?:search\s+)?(?:for\s+)?)(.+)|search\s+(?:for\s+)?(.+?)\s+(?:on|in)\s+wikipedia)$",
    re.I,
)
_WEB_SEARCH_RX = re.compile(r"^search\s+(?:(?:the\s+web|online)\s+)?for\s+(.+)$", re.I)
# Single-space separators only so abnormal padded strings (e.g. test_padded_requests) stay None.
_CHAIN_SPLIT_RX = re.compile(r"(?<! ) (?:and|then) (?! )|(?<! )\. (?! )", re.I)
_MAX_CHAIN_CLAUSES = 5

_BROWSER_GUARDED_LINUX = frozenset(
    {
        "go back",
        "back",
        "go forward",
        "forward",
        "reload",
        "refresh",
        "reload page",
        "refresh page",
        "new tab",
        "open new tab",
        "open a new tab",
        "close tab",
        "close this tab",
        "reopen tab",
        "reopen closed tab",
        "undo close tab",
        "last tab",
        "address bar",
        "open address bar",
        "focus address bar",
        "url bar",
        "search bar",
        "open search bar",
        "new private window",
        "private window",
        "incognito window",
        "reset zoom",
        "top",
        "scroll to top",
        "bottom",
        "scroll to bottom",
    }
)


def _match_overlay_hud(low: str) -> Intent | None:
    if _OVERLAY_CLEAR_RX.match(low):
        return Intent("open", text="freedive-overlay-clear")
    if _OVERLAY_UNDO_RX.match(low):
        return Intent("open", text="freedive-overlay-undo")
    if m := _HUD_MOVE_RX.match(low):
        vert = m.group(1).lower()
        horiz = m.group(2).lower()
        if horiz == "middle":
            horiz = "center"
        return Intent("open", text=f"freedive-hud-{vert}-{horiz}")
    if _HUD_HIDE_RX.match(low):
        return Intent("open", text="freedive-hud-hide")
    if _HUD_SHOW_RX.match(low):
        return Intent("open", text="freedive-hud-show")
    return None


def _match_web_search(raw: str) -> Intent | None:
    if m := _WIKIPEDIA_SEARCH_RX.match(raw):
        query = (m.group(1) or m.group(2) or "").strip()
        if not query or "\n" in query or any(q in query for q in "\"'"):
            return None
        url = f"https://en.wikipedia.org/wiki/Special:Search?search={quote_plus(query)}"
        return Intent("open", text=url) if len(url) <= MAX_LINK_CHARS else None
    if m := _GOOGLE_SEARCH_RX.match(raw):
        query = (m.group(1) or m.group(2) or "").strip()
        if not query or "\n" in query or any(q in query for q in "\"'"):
            return None
        url = f"https://www.google.com/search?q={quote_plus(query)}"
        return Intent("open", text=url) if len(url) <= MAX_LINK_CHARS else None
    if m := _YOUTUBE_SEARCH_RX.match(raw):
        query = (m.group(1) or m.group(2) or "").strip()
        if not query or "\n" in query or any(q in query for q in "\"'"):
            return None
        url = f"https://www.youtube.com/results?search_query={quote_plus(query)}"
        return Intent("open", text=url) if len(url) <= MAX_LINK_CHARS else None
    if m := _WEB_SEARCH_RX.match(raw):
        query = m.group(1).strip()
        if (
            not query
            or "\n" in query
            or any(q in query for q in "\"'")
            or re.search(r"\b(?:on|in)\s+(?:this|the)\s+page$", query, re.I)
        ):
            return None
        url = f"https://www.google.com/search?q={quote_plus(query)}"
        return Intent("open", text=url) if len(url) <= MAX_LINK_CHARS else None
    return None


def _intent_from_action_lines(lines: list[str]) -> Intent | None:
    if not lines:
        return None
    if len(lines) == 1:
        line = lines[0]
        verb, _, rest = line.partition(" ")
        if verb == "open" and rest:
            unq = _quoted(rest)
            return Intent("open", text=unq if unq is not None else rest)
        if verb == "type" and rest:
            unq = _quoted(rest)
            return Intent("type", text=unq if unq is not None else rest)
        if verb == "press" and rest:
            keys = parse_combo(rest)
            if keys:
                return Intent("press", keys=tuple(keys))
    return Intent("chain", lines=tuple(lines))


def _linux_fast_path(low: str, app: str | None = None) -> Intent | None:
    """Pre-LLM fast-path for Niri compositor actions and common Linux app shortcuts."""
    low = _FILLER_PREFIX_RX.sub("", low).strip()
    if not low:
        return None
    if hud := _match_overlay_hud(low):
        return hud
    if m := _VOLUME_STEP_RX.match(low):
        direction = m.group(1).lower()
        step = int(m.group(2))
        if 1 <= step <= 100:
            return Intent("open", text=f"freedive-media-volume-{direction}-{step}")
        return None
    if m := _VOLUME_SET_RX.match(low):
        level = int(m.group(1))
        if 0 <= level <= 100:
            return Intent("open", text=f"freedive-media-volume-{level}")
        return None
    if m := _MOVE_WS_RX.match(low):
        n = _SPOKEN_NUMS.get((m.group("a") or m.group("b") or "").lower())
        if n and n != "0":
            modifier = "shift" if "window" in low else "control"
            return Intent("press", keys=("cmd", modifier, n))
    if m := _WS_NUM_RX.match(low):
        n = _SPOKEN_NUMS.get((m.group("a") or m.group("b") or m.group("c") or "").lower())
        if n and n != "0":
            return Intent("press", keys=("cmd", n))

    # Ignore filler words like "this"/"the"/"current" in tab/window/page commands.
    low = _TAB_FILLER_RX.sub(r"\2", low)

    if m := _BROWSER_TAB_NUM_RX.match(low):
        tok = m.group(1).lower()
        if tok == "last":
            return Intent("press", keys=("control", "9")) if is_browser(app) else None
        n = _SPOKEN_NUMS.get(tok)
        if n is not None and n in "12345678":
            return Intent("press", keys=("control", n)) if is_browser(app) else None

    if line := route(low, is_browser(app)):
        verb, _, arg = line.partition(" ")
        if verb == "press":
            return Intent("press", keys=tuple(arg.split("+")))
        if verb == "open" and arg:
            return Intent("open", text=arg)

    media = {
        "volume up": "volume-up",
        "louder": "volume-up",
        "turn up the volume": "volume-up",
        "volume down": "volume-down",
        "quieter": "volume-down",
        "turn down the volume": "volume-down",
        "mute": "mute",
        "unmute": "unmute",
        "mute volume": "mute",
        "mute mic": "mute-mic",
        "mic mute": "mute-mic",
        "mute microphone": "mute-mic",
        "mute the mic": "mute-mic",
        "mute the microphone": "mute-mic",
        "unmute mic": "unmute-mic",
        "mic unmute": "unmute-mic",
        "unmute microphone": "unmute-mic",
        "unmute the mic": "unmute-mic",
        "unmute the microphone": "unmute-mic",
        "play": "play",
        "play music": "play",
        "pause": "pause",
        "pause music": "pause",
        "pause media": "pause",
        "play pause": "play-pause",
        "next track": "next",
        "previous track": "previous",
        "brightness up": "brighter",
        "brightness down": "dimmer",
    }
    if low in media:
        return Intent("open", text="freedive-media-" + media[low])

    if low in ("screenshot", "take a screenshot"):
        return Intent("open", text="screenshot")

    exact: dict[str, tuple[str, ...]] = {
        # Niri workspaces & overview
        "next workspace": ("cmd", "pagedown"),
        "workspace down": ("cmd", "pagedown"),
        "previous workspace": ("cmd", "pageup"),
        "prev workspace": ("cmd", "pageup"),
        "workspace up": ("cmd", "pageup"),
        "overview": ("cmd", "o"),
        "toggle overview": ("cmd", "o"),
        "open overview": ("cmd", "o"),
        "show overview": ("cmd", "o"),
        "flash overview": ("cmd", "o"),
        "show workspaces": ("cmd", "o"),
        "super o": ("cmd", "o"),
        # Niri windows & columns
        "close window": ("cmd", "q"),
        "close this window": ("cmd", "q"),
        "super q": ("cmd", "q"),
        "fullscreen": ("cmd", "shift", "f"),
        "full screen": ("cmd", "shift", "f"),
        "toggle fullscreen": ("cmd", "shift", "f"),
        "super f": ("cmd", "f"),
        "minimize": ("cmd", "m"),
        "minimize window": ("cmd", "m"),
        "maximize": ("cmd", "f"),
        "maximize window": ("cmd", "f"),
        "maximize column": ("cmd", "f"),
        "next window": ("alt", "tab"),
        "switch window": ("alt", "tab"),
        "previous window": ("alt", "shift", "tab"),
        "prev window": ("alt", "shift", "tab"),
        "float": ("cmd", "t"),
        "unfloat": ("cmd", "t"),
        "toggle float": ("cmd", "t"),
        "float window": ("cmd", "t"),
        "unfloat window": ("cmd", "t"),
        "toggle floating": ("cmd", "t"),
        "floating": ("cmd", "t"),
        "cycle layout": ("cmd", "r"),
        "switch layout": ("cmd", "r"),
        "center column": ("cmd", "c"),
        "center window": ("cmd", "c"),
        "focus left": ("cmd", "left"),
        "column left": ("cmd", "left"),
        "focus right": ("cmd", "right"),
        "column right": ("cmd", "right"),
        "focus up": ("cmd", "up"),
        "window up": ("cmd", "up"),
        "focus down": ("cmd", "down"),
        "window down": ("cmd", "down"),
        "move window up": ("cmd", "control", "up"),
        "move window down": ("cmd", "control", "down"),
        "move left": ("cmd", "control", "left"),
        "move column left": ("cmd", "control", "left"),
        "move window left": ("cmd", "control", "left"),
        "move right": ("cmd", "control", "right"),
        "move column right": ("cmd", "control", "right"),
        "move window right": ("cmd", "control", "right"),
        # Global safe editing chords
        "escape": ("escape",),
        "cancel": ("escape",),
        "press enter": ("return",),
        "hit enter": ("return",),
        "backspace": ("delete",),
        "delete": ("forwarddelete",),
        # Common app shortcuts (direct Wayland virtual keyboard; browser-only ones guarded below)
        "new tab": ("control", "t"),
        "open new tab": ("control", "t"),
        "open a new tab": ("control", "t"),
        "close tab": ("control", "w"),
        "close this tab": ("control", "w"),
        "reopen tab": ("control", "shift", "t"),
        "reopen closed tab": ("control", "shift", "t"),
        "undo close tab": ("control", "shift", "t"),
        "next tab": ("control", "tab"),
        "previous tab": ("control", "shift", "tab"),
        "prev tab": ("control", "shift", "tab"),
        "last tab": ("control", "9"),
        "new private window": ("control", "shift", "n"),
        "private window": ("control", "shift", "n"),
        "incognito window": ("control", "shift", "n"),
        "refresh": ("control", "r"),
        "reload": ("control", "r"),
        "refresh page": ("control", "r"),
        "reload page": ("control", "r"),
        "go back": ("alt", "left"),
        "back": ("alt", "left"),
        "go forward": ("alt", "right"),
        "forward": ("alt", "right"),
        "address bar": ("control", "l"),
        "open address bar": ("control", "l"),
        "focus address bar": ("control", "l"),
        "url bar": ("control", "l"),
        "search bar": ("control", "l"),
        "open search bar": ("control", "l"),
        "copy": ("control", "c"),
        "copy that": ("control", "c"),
        "paste": ("control", "v"),
        "paste it": ("control", "v"),
        "cut": ("control", "x"),
        "cut that": ("control", "x"),
        "undo": ("control", "z"),
        "redo": ("control", "shift", "z"),
        "select all": ("control", "a"),
        "save": ("control", "s"),
        "save file": ("control", "s"),
        "reset zoom": ("control", "0"),
        "top": ("home",),
        "go to top": ("home",),
        "scroll to top": ("home",),
        "bottom": ("end",),
        "go to bottom": ("end",),
        "scroll to bottom": ("end",),
    }
    if low in _BROWSER_GUARDED_LINUX and not is_browser(app):
        return None
    if keys := exact.get(low):
        return Intent("press", keys=keys)
    return None


def _shortcut_keys(name: str, platform: str | None) -> tuple[str, ...]:
    mac = resolve_platform(platform) == "macos"
    if name == "back":
        return ("cmd", "[") if mac else ("alt", "left")
    if name == "forward":
        return ("cmd", "]") if mac else ("alt", "right")
    key = {"find": "f", "reload": "r", "new_tab": "t", "undo": "z", "save": "s"}[name]
    return ("cmd" if mac else "control", key)


_REPEAT = re.compile(
    r"^(?:(again|once\s+more|one\s+more\s+time|keep\s+going|keep\s+scrolling|scroll\s+more|more)"
    r"|((?:a\s+)?(?:little|tiny|bit|wee)(?:\s+bit)?\s+more))$",
    re.I,
)


class InstantError(ValueError):
    """A matched command that cannot run here; the message is for the user."""


@dataclass(frozen=True)
class Intent:
    kind: str  # open | scroll | press | click | type | repeat | chain
    text: str = ""  # open: the name; type: the text
    keys: tuple[str, ...] = ()
    dx: int = 0
    dy: int = 0
    button: str = "left"
    count: int = 1
    scale: float = 1.0  # repeat: 1 = again, 0.5 = a little more
    pages: float = 0.0  # scroll: signed pages (down > 0); plan() turns it into pixels of the frame
    lines: tuple[str, ...] = ()  # chain: pre-resolved command lines


def _quoted(s: str) -> str | None:
    s = s.strip()
    if len(s) >= 2 and s[0] == s[-1] and s[0] in "\"'“":
        return s[1:-1]
    if len(s) >= 2 and s[0] == "“" and s[-1] == "”":
        return s[1:-1]
    return None


def _match_single(
    s: str,
    *,
    last_scroll: tuple[float, int, int] | None = None,
    now: float | None = None,
    platform: str | None = None,
    app: str | None = None,
    _allow_fuzzy: bool = True,
) -> Intent | None:
    if not s:
        return None
    low = s.lower()
    # Split the verb on any whitespace run, not just a literal space: pasted
    # or dictated text may carry a tab or nonbreaking space after the verb
    # ("press\tcmd+t"), which must not send the command to the model (#422).
    verb_match = re.match(r"^(\S+)(?:\s+(.*))?$", s, re.S)
    if verb_match is None:
        return None
    verb = verb_match.group(1).lower()
    rest = (verb_match.group(2) or "").strip()

    # Quoted words are text to act on, never a shortcut ("search 'undo'").
    if not any(q in s for q in "\"'“”‘«»"):
        if hud := _match_overlay_hud(low):
            return hud
        if resolve_platform(platform) == "linux":
            if fast := _linux_fast_path(low, app):
                return fast
        if act_lines := actions.match_action(low):
            if intent := _intent_from_action_lines(act_lines):
                return intent
        if search := _match_web_search(s):
            return search
        # Dictation and some keyboards send decomposed accents ("atra" plus a
        # combining acute), which the phrases below never match. Normalise
        # only this copy: the text that gets typed must stay as it was sent.
        m = _SHORTCUT.match(unicodedata.normalize("NFC", low).lstrip("¡¿").strip())
        if m and m.lastgroup:
            if m.lastgroup in BROWSER_ONLY and not is_browser(app):
                # Not here, and not as anything else either: "open the find
                # bar" must not become `open "find bar"`.
                return None
            return Intent("press", keys=_shortcut_keys(m.lastgroup, platform))

    if verb == "type" and rest:
        q = _quoted(rest)
        if q is not None:
            body = q
        else:
            # Unquoted: literal text only when it does not read like a task
            # ("type a reply to Anna" goes to the model; quote it to type it).
            body = rest
            if _ARTICLE.match(body) or _TASKY.search(body):
                return None
        if not body or len(body) > MAX_TYPE_CHARS or "\n" in body or not body.isprintable():
            return None
        return Intent("type", text=body)

    if verb == "open" and rest:
        if alias := actions.resolve_alias(rest):
            return Intent("open", text=alias)
        name = re.sub(r"^(the|my)\s+", "", rest, flags=re.I).strip()
        name = re.sub(r"\s(app|application)$", "", name, flags=re.I).strip()
        name = re.sub(r"\sfolder$", "", name, flags=re.I).strip()
        # On-screen UI targets ("open the first link", "open that video") must
        # go to the vision planner, never the desktop app launcher.
        on_screen = re.search(
            r"\b(link|links|result|results|button|video|page|email|message|article|post|"
            r"image|menu|game|chat|first|second|third|fourth|fifth|last|next|previous|top|bottom|this|that)\b",
            name,
            re.I,
        )
        if (
            not name
            or on_screen
            or len(name) > MAX_OPEN_CHARS
            or len(name.split()) > 4
            or not _OPEN_NAME.match(name)
            or _ARTICLE.match(name)
            or _TASKY.search(name)
            or name.lower()
            in {
                "tab",
                "window",
                "it",
                "this",
                "that",
                "up",
                "a new tab",
                "new tab",
                "search bar",
                "address bar",
                "url bar",
                "location bar",
                "find bar",
                "search box",
                "search field",
            }
        ):
            return None
        return Intent("open", text=name)

    m = _SCROLL.match(low)
    if m:
        sign = 1 if m.group(1) == "down" else -1
        notches = DEFAULT_NOTCHES
        if m.group(2):
            notches = int(m.group(2))
            if not 1 <= notches <= MAX_NOTCHES:
                return None
        elif m.group(3):
            word = m.group(3)
            notches = 8 if "lot" in word else DEFAULT_NOTCHES if word == "more" else 1
        return Intent("scroll", dy=sign * notches * NOTCH_PX)

    m = _HSCROLL.match(low)
    if m:
        sign = 1 if m.group(1) == "right" else -1
        notches = DEFAULT_NOTCHES
        if m.group(2):
            notches = int(m.group(2))
            if not 1 <= notches <= MAX_NOTCHES:
                return None
        elif m.group(3):
            word = m.group(3)
            notches = 8 if "lot" in word else DEFAULT_NOTCHES if word == "more" else 1
        return Intent("scroll", dx=sign * notches * NOTCH_PX)

    m = _PAGE_SCROLL.match(low)
    if m:
        sign = 1 if m.group(1) == "down" else -1
        if m.group(2):
            return Intent("scroll", pages=sign * 0.5)
        n = _NUM.get(m.group(3)) or int(m.group(3))
        if not 1 <= n <= MAX_PAGES:
            return None
        return Intent("scroll", pages=float(sign * n))

    m = _PAGE_KEY.match(low)
    if m:
        return Intent("scroll", pages=1.0 if m.group(1) == "down" else -1.0)

    if _ANOTHER_PAGE.match(low):
        if last_scroll is not None and now is not None:
            t, dx, dy = last_scroll
            if 0 <= now - t <= REPEAT_WINDOW_S and (dx or dy):
                return Intent("repeat", dx=dx, dy=dy)
        if low.startswith("another") and "page" not in low and "screen" not in low:
            return None  # a bare "another" means nothing without a scroll just before
        return Intent("scroll", pages=1.0)

    m = _TAB.match(low)
    if m:
        keys = ("control", "tab") if m.group(1) == "next" else ("control", "shift", "tab")
        return Intent("press", keys=keys)

    m = _ZOOM.match(low)
    if m:
        shortcut = "cmd" if resolve_platform(platform) == "macos" else "control"  # ctrl on Windows and Linux
        return Intent("press", keys=(shortcut, "=") if m.group(1) == "in" else (shortcut, "-"))

    if verb == "press" and rest:
        chord = re.sub(r"^(the\s+)", "", rest, flags=re.I)
        chord = re.sub(r"\s(key|keys)$", "", chord, flags=re.I).strip()
        raw_words = chord.replace("+", " ").split()
        words = [_PRESS_NUMS.get(w.lower(), w) for w in raw_words if w.lower() != "plus"]
        if not words or len(words) > 5:
            return None
        keys = parse_combo("+".join(words))
        if keys is None:
            return None
        return Intent("press", keys=tuple(keys))

    m = _CLICK.match(low)
    if m:
        modifier = m.group(1)
        if modifier == "double":
            return Intent("click", count=2)
        if modifier == "right":
            return Intent("click", button="right")
        return Intent("click")

    m = _REPEAT.match(low)
    if m and last_scroll is not None and now is not None:
        t, dx, dy = last_scroll
        if 0 <= now - t <= REPEAT_WINDOW_S and (dx or dy):
            return Intent("repeat", dx=dx, dy=dy, scale=0.5 if m.group(2) else 1.0)

    # Safe fuzzy recovery for minor STT typos (non-destructive commands only).
    if _allow_fuzzy and not any(q in s for q in "\"'“”‘«»"):
        if canonical := fuzzy_local.suggest_safe_command(low):
            return _match_single(
                canonical,
                last_scroll=last_scroll,
                now=now,
                platform=platform,
                app=app,
                _allow_fuzzy=False,
            )
    return None


def match(
    text: str,
    *,
    last_scroll: tuple[float, int, int] | None = None,
    now: float | None = None,
    platform: str | None = None,
    app: str | None = None,
) -> Intent | None:
    """The instant command `text` asks for, or None (send it to the model).

    `last_scroll` is (time, dx, dy) of the last scroll that ran in this
    session; "again" and "a little more" match only within 15 s of it.
    `platform` (session.create; None: the brain's own OS): zoom uses ctrl off macOS.
    `app` is the app input goes to (the target app, else the frontmost app
    the client reports; None: unknown). Find, back, forward, reload and new
    tab match only when it is a known browser (BROWSER_ONLY).
    """
    if not isinstance(text, str) or "\n" in text.strip() or len(text) > MAX_TYPE_CHARS + 16:
        return None
    # Do this before stripping sentence punctuation: a final dot or ! may
    # belong to the address. Keep multi-part requests on the planner path.
    request = _POLITE.sub("", text.strip())
    if please := _PLEASE_SUFFIX.search(request):
        request = request[: please.start()].rstrip().removesuffix(",")
    if match_open := re.fullmatch(r"(?:open|go\s+to|visit)\s+(.+)", request, re.I):
        rest = match_open[1]
        quoted = _quoted(rest)
        if quoted is not None or not any(c.isspace() for c in rest):
            link = instant_link(quoted or rest)
            # A dictated sentence ends in a full stop: "Open Amazon.com."
            # Retry an unquoted bare name without one trailing period, and
            # keep the result only when it is an https link to a host with a
            # real TLD. Quoted addresses and anything with a path, query or
            # fragment keep the period, which may belong to the address.
            # App names win: "Notes." and "Safari.app." are no host, so they
            # stay app names below. The retry runs before accepting a
            # scheme-like reading ("example.org:8443." reads as a scheme).
            if (
                quoted is None
                and rest.endswith(".")
                and not any(c in rest for c in "/#?")
                and (link is None or not link.startswith("https://"))
            ):
                retry = instant_link(rest[:-1])
                if retry is not None and retry.startswith("https://"):
                    link = retry
            if link:
                return Intent("open", text=link)
    s = request.replace("’", "'").rstrip(" .!").strip()
    if not s:
        return None
    # Try whole-utterance match first (preserves single-step actions like
    # "generate a random 6-digit ticket and type it").
    single = _match_single(s, last_scroll=last_scroll, now=now, platform=platform, app=app)
    if single is not None:
        return single
    # Compound chaining: only when unquoted and EVERY clause resolves safely.
    if not any(q in s for q in "\"'“”‘«»"):
        parts = [p.strip(" .!") for p in _CHAIN_SPLIT_RX.split(s)]
        if 2 <= len(parts) <= _MAX_CHAIN_CLAUSES and all(parts):
            chained_lines: list[str] = []
            for part in parts:
                sub = _match_single(part, last_scroll=last_scroll, now=now, platform=platform, app=app)
                if sub is None or sub.kind in ("click", "scroll", "repeat"):
                    return None
                try:
                    chained_lines.extend(plan(sub, 1280, 720))
                except InstantError:
                    return None
            if chained_lines:
                return Intent("chain", lines=tuple(chained_lines))
    return None


def _scaled(v: int, k: float) -> int:
    """`v` times `k`, at least one 40 px line, same direction."""
    if not v:
        return 0
    return int(math.copysign(max(40, round(abs(v) * k)), v))


def plan(intent: Intent, width: int, height: int, pointer: tuple[int, int] | None = None) -> list[str]:
    """Command lines for `intent` on a frame of `width` x `height` pixels.

    `pointer` is the user's pointer in that frame's pixels, or None when it
    is unknown or outside the frame. Scrolls land at the pointer when known
    (the pointer then does not jump), else at the frame centre. A click
    needs the pointer.
    """
    if width <= 0 or height <= 0:
        raise InstantError("no screen frame yet")
    if pointer is not None and not (0 <= pointer[0] < width and 0 <= pointer[1] < height):
        pointer = None
    x, y = pointer if pointer is not None else (width // 2, height // 2)
    k = intent.kind
    if k == "scroll":
        dy = intent.dy
        if intent.pages:
            dy = int(math.copysign(max(NOTCH_PX, round(abs(intent.pages) * height * PAGE_FRACTION)), intent.pages))
        return [f"scroll {x} {y} {intent.dx} {dy}"]
    if k == "repeat":
        return [f"scroll {x} {y} {_scaled(intent.dx, intent.scale)} {_scaled(intent.dy, intent.scale)}"]
    if k == "press":
        return ["press " + "+".join(intent.keys)]
    if k == "type":
        return ["type " + quote(intent.text)]
    if k == "open":
        if error := link_error(intent.text):
            raise InstantError(error)
        if len(intent.text) > MAX_LINK_CHARS:
            raise InstantError(f"open address exceeds {MAX_LINK_CHARS} characters")
        return ["open " + quote(intent.text)]
    if k == "chain":
        if not intent.lines:
            raise InstantError("empty chained command")
        return list(intent.lines)
    if k == "click":
        if pointer is None:
            raise InstantError(
                "Point at what to click, then hold the talk keys and say “click”: "
                "the pointer is not over the screen Freefall sees."
            )
        if intent.count == 2:
            return [f"double {x} {y}"]
        return [f"click {x} {y}" + (" right" if intent.button == "right" else "")]
    raise InstantError(f"unknown instant command {k!r}")


def pointer_in_frame(gx: float, gy: float, frame, displays: dict) -> tuple[int, int] | None:
    """Global Quartz point -> pixels of `frame`, or None when outside it.

    A cropped frame (target-app capture) carries `region` [x, y, w, h] in
    global points; a whole-display frame maps through its display's origin
    and size from `session.create`.
    """
    if not (isinstance(gx, (int, float)) and isinstance(gy, (int, float)) and math.isfinite(gx) and math.isfinite(gy)):
        return None
    region = frame.meta.get("region")
    if isinstance(region, list) and len(region) == 4 and all(isinstance(v, (int, float)) for v in region):
        ox, oy, w_pt, h_pt = region
    else:
        d = displays.get(frame.meta.get("display"))
        if not d:
            return None
        try:
            ox, oy = float(d["origin"][0]), float(d["origin"][1])
            w_pt, h_pt = float(d["width_pt"]), float(d["height_pt"])
        except (KeyError, IndexError, TypeError, ValueError):
            return None
    if not (w_pt > 0 and h_pt > 0):
        return None
    lx, ly = gx - ox, gy - oy
    if not (0 <= lx < w_pt and 0 <= ly < h_pt):
        return None
    return int(lx * frame.width / w_pt), int(ly * frame.height / h_pt)
