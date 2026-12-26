"""Zero-LLM offline voice timers, reminders & local clock/date (stdlib only).

Uses ``threading.Timer`` (0% idle CPU, zero polling) and dispatches native
Wayland desktop notifications via ``notify-send`` + optional Kokoro TTS when
a timer completes.

Examples:
    - ``"set a timer for 5 minutes"``
    - ``"timer 30 seconds for tea"``
    - ``"remind me in 10 minutes to stretch"``
    - ``"how much time left"`` / ``"cancel timer"``
    - ``"what time is it"`` / ``"what is today's date"``

Disable via ``FREEDIVE_TIMERS=0`` (wired to the Settings tab).
"""

from __future__ import annotations

import datetime
import os
import re
import shutil
import subprocess
import threading
import time
from collections.abc import Callable
from dataclasses import dataclass

_MAX_ACTIVE_TIMERS = 20
_MAX_TIMER_SECONDS = 86_400  # 24 hours

_WAKE_PREFIX_RE = re.compile(
    r"^(?:(?:please\s+|(?:hey\s+)?(?:freefall|free\s*dive)[,\s]+)*)",
    re.IGNORECASE,
)

_TIME_QUERY_RE = re.compile(
    r"^(?:what(?:'s|’s|\s+is)?\s+(?:the\s+)?(?:current\s+)?time(?:\s+(?:is\s+it|now|right\s+now))?|"
    r"tell\s+me\s+the\s+time|current\s+time|time\s+now)\s*\??$",
    re.IGNORECASE,
)

_DATE_QUERY_RE = re.compile(
    r"^(?:what(?:'s|’s|\s+is)?\s+(?:today(?:'s|’s)?\s+)?(?:the\s+)?(?:date|day(?:\s+of\s+the\s+week)?)(?:\s+(?:is\s+it|today))?|"
    r"what\s+day\s+is\s+(?:it|today)|today(?:'s|’s)?\s+date)\s*\??$",
    re.IGNORECASE,
)

_CHECK_TIMERS_RE = re.compile(
    r"^(?:check|list|show)\s+(?:my\s+|active\s+)?timers?|"
    r"^(?:how\s+much\s+time(?:\s+is)?\s+left(?:\s+on\s+(?:my\s+|the\s+)?timers?)?|time\s+left(?:\s+on\s+timers?)?)\s*\??$",
    re.IGNORECASE,
)

_CANCEL_TIMERS_RE = re.compile(
    r"^(?:cancel|stop|clear|delete|remove)\s+(?:(?P<all>all)\s+)?(?:my\s+|the\s+)?(?:(?P<label>[a-zA-Z0-9][a-zA-Z0-9 _-]{0,39})\s+)?timers?\s*$",
    re.IGNORECASE,
)

_SET_TIMER_RE = re.compile(
    r"^(?:(?:set|start|create|add)\s+(?:a\s+)?(?:(?P<pre_dur>.+?)\s+)?timer(?:\s+(?:for\s+)?(?P<post_dur>.+?))?|"
    r"timer\s+(?:for\s+)?(?P<bare_dur>.+?)|"
    r"remind\s+me\s+in\s+(?P<rem_dur>.+?))\s*$",
    re.IGNORECASE,
)

_DURATION_PART_RE = re.compile(
    r"(?P<num>\d+(?:\.\d+)?)\s*(?P<unit>hours?|hrs?|h|minutes?|mins?|m|seconds?|secs?|s)\b",
    re.IGNORECASE,
)


def is_enabled() -> bool:
    """Return False only if explicitly disabled via FREEDIVE_TIMERS=0."""
    val = os.environ.get("FREEDIVE_TIMERS", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def format_duration(seconds: float) -> str:
    """Format a duration in seconds into a concise spoken string."""
    total = max(1, int(round(seconds)))
    hrs, rem = divmod(total, 3600)
    mins, secs = divmod(rem, 60)
    parts: list[str] = []
    if hrs:
        parts.append(f"{hrs} hour{'s' if hrs != 1 else ''}")
    if mins:
        parts.append(f"{mins} minute{'s' if mins != 1 else ''}")
    if secs or not parts:
        parts.append(f"{secs} second{'s' if secs != 1 else ''}")
    return " ".join(parts)


def parse_duration_and_label(raw: str) -> tuple[float, str] | None:
    """Extract total seconds and optional label from a spoken timer clause."""
    clause = raw.strip().rstrip(".!?")
    if not clause:
        return None
    if re.search(r"\bhalf\s+an\s+hour\b", clause, re.IGNORECASE):
        label = re.sub(r"\bhalf\s+an\s+hour\b", "", clause, count=1, flags=re.IGNORECASE).strip()
        label = re.sub(r"^(?:for|to|called|named)\s+", "", label, flags=re.IGNORECASE).strip()
        return (1800.0, label[:60])

    matches = list(_DURATION_PART_RE.finditer(clause))
    if not matches:
        return None

    total_sec = 0.0
    for m in matches:
        try:
            num = float(m.group("num"))
        except ValueError:
            return None
        unit = m.group("unit").lower()
        if unit.startswith("h"):
            total_sec += num * 3600.0
        elif unit.startswith("m"):
            total_sec += num * 60.0
        else:
            total_sec += num

    if total_sec < 1.0 or total_sec > _MAX_TIMER_SECONDS:
        return None

    # Anything after the last matched duration token (stripped of "for "/"to ") is the label.
    tail = clause[matches[-1].end() :].strip()
    tail = re.sub(r"^(?:for|to|called|named|about)\s+", "", tail, flags=re.IGNORECASE).strip()
    return (total_sec, tail[:60])


def _send_desktop_notification(title: str, body: str) -> None:
    """Fire a non-blocking native Wayland/Linux desktop notification if available."""
    if not shutil.which("notify-send"):
        return
    try:
        subprocess.Popen(
            ["notify-send", "-a", "FreeDive", "-u", "normal", title, body],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
    except OSError:
        pass


@dataclass
class _ActiveTimer:
    timer_id: int
    label: str
    duration_s: float
    expires_at: float
    handle: threading.Timer


class TimerManager:
    """Per-session offline timer & clock manager (0% idle CPU)."""

    def __init__(self, on_fire: Callable[[str], None] | None = None) -> None:
        self._lock = threading.Lock()
        self._timers: dict[int, _ActiveTimer] = {}
        self._next_id = 1
        self._closed = False
        self._on_fire = on_fire

    def active_count(self) -> int:
        with self._lock:
            return len(self._timers)

    def _fire(self, timer_id: int) -> None:
        with self._lock:
            item = self._timers.pop(timer_id, None)
            closed = self._closed
        if item is None or closed:
            return
        msg = f"Timer done: {item.label}" if item.label else f"{format_duration(item.duration_s)} timer done"
        _send_desktop_notification("FreeDive Timer", msg)
        try:
            from .audio import tts_local

            tts_local.speak_async(msg)
        except Exception:  # noqa: BLE001
            pass
        if self._on_fire is not None:
            try:
                self._on_fire(msg)
            except Exception:  # noqa: BLE001
                pass

    def add_timer(self, seconds: float, label: str = "") -> str:
        with self._lock:
            if self._closed:
                return "Session is closing"
            if len(self._timers) >= _MAX_ACTIVE_TIMERS:
                return f"Timer limit reached ({_MAX_ACTIVE_TIMERS} active)"
            tid = self._next_id
            self._next_id += 1
            handle = threading.Timer(seconds, self._fire, args=(tid,))
            handle.daemon = True
            self._timers[tid] = _ActiveTimer(
                timer_id=tid,
                label=label,
                duration_s=seconds,
                expires_at=time.monotonic() + seconds,
                handle=handle,
            )
            handle.start()
        dur_str = format_duration(seconds)
        return f"Timer set for {dur_str} ({label})" if label else f"Timer set for {dur_str}"

    def list_timers(self) -> str:
        now = time.monotonic()
        with self._lock:
            items = sorted(self._timers.values(), key=lambda t: t.expires_at)
        if not items:
            return "No active timers"
        parts = []
        for item in items:
            rem = max(1.0, item.expires_at - now)
            name = f"{item.label}: " if item.label else ""
            parts.append(f"{name}{format_duration(rem)} left")
        return " · ".join(parts)

    def cancel_timers(self, *, cancel_all: bool = False, label: str = "") -> str:
        needle = label.strip().lower()
        with self._lock:
            if not self._timers:
                return "No active timers to cancel"
            if needle:
                matched_ids = [tid for tid, item in self._timers.items() if needle in item.label.lower()]
                if not matched_ids:
                    return f"No active timer matching {label.strip()}"
                cancelled = [self._timers.pop(tid) for tid in matched_ids]
            elif cancel_all or len(self._timers) == 1:
                cancelled = list(self._timers.values())
                self._timers.clear()
            else:
                latest_id = max(self._timers)
                cancelled = [self._timers.pop(latest_id)]
        for item in cancelled:
            item.handle.cancel()
        if len(cancelled) == 1:
            lbl = f" ({cancelled[0].label})" if cancelled[0].label else ""
            return f"Cancelled timer{lbl}"
        return f"Cancelled {len(cancelled)} timers"

    def close(self) -> None:
        with self._lock:
            self._closed = True
            active = list(self._timers.values())
            self._timers.clear()
        for item in active:
            item.handle.cancel()

    def handle_spoken(self, text: str, *, now_dt: datetime.datetime | None = None) -> str | None:
        """Handle local clock, date, and timer commands. Returns reply or None."""
        if not is_enabled() or not isinstance(text, str):
            return None
        raw = text.strip()
        if not raw or len(raw) > 140 or "\n" in raw:
            return None
        cleaned = _WAKE_PREFIX_RE.sub("", raw).strip()
        if not cleaned:
            return None

        if _TIME_QUERY_RE.match(cleaned):
            dt = now_dt or datetime.datetime.now()
            hour = dt.strftime("%I").lstrip("0") or "12"
            return f"It's {hour}:{dt.strftime('%M %p')}"

        if _DATE_QUERY_RE.match(cleaned):
            dt = now_dt or datetime.datetime.now()
            return f"Today is {dt.strftime('%A, %B')} {dt.day}, {dt.year}"

        if _CHECK_TIMERS_RE.match(cleaned):
            return self.list_timers()

        m_cancel = _CANCEL_TIMERS_RE.match(cleaned)
        if m_cancel:
            return self.cancel_timers(
                cancel_all=bool(m_cancel.group("all")),
                label=m_cancel.group("label") or "",
            )

        m_set = _SET_TIMER_RE.match(cleaned)
        if m_set:
            clause = " ".join(
                part
                for part in (
                    m_set.group("pre_dur"),
                    m_set.group("post_dur"),
                    m_set.group("bare_dur"),
                    m_set.group("rem_dur"),
                )
                if part
            )
            parsed = parse_duration_and_label(clause)
            if parsed is not None:
                seconds, label = parsed
                return self.add_timer(seconds, label=label)

        return None
