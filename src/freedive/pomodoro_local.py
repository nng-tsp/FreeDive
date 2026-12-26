"""Zero-CPU Focus Pomodoro & break coach with desktop notifications."""

from __future__ import annotations

import os
import re
import shutil
import subprocess
import threading
import time
from dataclasses import dataclass

_START_POMO_RE = re.compile(
    r"^(?:start|begin)\s+(?:a\s+)?(?:(\d{1,3})\s*(?:min|mins|minute|minutes)\s+)?(?:pomodoro|focus(?:\s+session)?)$",
    re.I,
)
_BREAK_RE = re.compile(
    r"^(?:take|start)\s+(?:a\s+)?(?:(\d{1,3})\s*(?:min|mins|minute|minutes)\s+)?break$",
    re.I,
)
_STATUS_RE = re.compile(r"^(?:pomodoro|focus)\s+(?:status|time|left)$|^how\s+much\s+(?:focus|pomodoro)\s+time\s+left$", re.I)
_STOP_RE = re.compile(r"^(?:stop|cancel|end)\s+(?:the\s+)?(?:pomodoro|focus(?:\s+session)?|break)$", re.I)


def is_enabled() -> bool:
    val = os.environ.get("FREEDIVE_POMODORO", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def _notify(title: str, body: str) -> None:
    ns = shutil.which("notify-send")
    if not ns:
        return
    try:
        subprocess.Popen(
            [ns, "-a", "FreeDive", title, body],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    except OSError:
        pass


@dataclass
class _PomoState:
    label: str
    ends_at: float
    timer: threading.Timer


class PomodoroManager:
    """Thread-safe zero-polling Pomodoro timer."""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._active: _PomoState | None = None

    def start(self, minutes: int, label: str = "Focus") -> str:
        mins = max(1, min(180, int(minutes)))
        with self._lock:
            if self._active is not None:
                self._active.timer.cancel()
            ends = time.monotonic() + mins * 60.0

            def _done() -> None:
                with self._lock:
                    self._active = None
                _notify(f"FreeDive · {label} complete", f"Your {mins}-minute {label.lower()} session finished.")

            t = threading.Timer(mins * 60.0, _done)
            t.daemon = True
            t.start()
            self._active = _PomoState(label=label, ends_at=ends, timer=t)
        return f"Started {mins}-minute {label.lower()} session."

    def status(self) -> str:
        with self._lock:
            if self._active is None:
                return "No active Pomodoro session."
            rem = max(0, int(self._active.ends_at - time.monotonic()))
            m, s = divmod(rem, 60)
            return f"{self._active.label} session: {m}m {s:02d}s remaining."

    def stop(self) -> str:
        with self._lock:
            if self._active is None:
                return "No active Pomodoro session to stop."
            label = self._active.label
            self._active.timer.cancel()
            self._active = None
            return f"Stopped {label.lower()} session."

    def handle_spoken(self, text: str) -> str | None:
        if not is_enabled():
            return None
        s = (text or "").strip().rstrip(".!?")
        if m := _START_POMO_RE.match(s):
            mins = int(m.group(1)) if m.group(1) else 25
            return self.start(mins, label="Focus")
        if m := _BREAK_RE.match(s):
            mins = int(m.group(1)) if m.group(1) else 5
            return self.start(mins, label="Break")
        if _STATUS_RE.match(s):
            return self.status()
        if _STOP_RE.match(s):
            return self.stop()
        return None


_DEFAULT = PomodoroManager()


def handle_spoken(text: str) -> str | None:
    return _DEFAULT.handle_spoken(text)
