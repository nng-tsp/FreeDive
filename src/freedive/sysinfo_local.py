"""Zero-LLM Linux system health & quick-control commands (0% idle CPU)."""

from __future__ import annotations

import os
import re
import shutil
import subprocess
from pathlib import Path

_BATTERY_RE = re.compile(r"^(?:check\s+|what(?:'s| is)\s+(?:my\s+)?)?battery(?:\s+level|\s+status)?$", re.I)
_RAM_RE = re.compile(r"^(?:check\s+|what(?:'s| is)\s+(?:my\s+)?)?(?:ram|memory)(?:\s+usage|\s+status)?$", re.I)
_CPU_RE = re.compile(r"^(?:check\s+|what(?:'s| is)\s+(?:my\s+)?)?cpu(?:\s+load|\s+usage|\s+status)?$", re.I)
_DISK_RE = re.compile(r"^(?:check\s+|what(?:'s| is)\s+(?:my\s+)?)?(?:disk|storage)(?:\s+space|\s+usage)?$", re.I)
_SYS_RE = re.compile(r"^(?:check\s+)?(?:system|pc)\s+(?:status|health|info)$", re.I)
_LOCK_RE = re.compile(r"^lock\s+(?:the\s+|my\s+)?(?:screen|pc|computer)$", re.I)


def is_enabled() -> bool:
    val = os.environ.get("FREEDIVE_SYSINFO", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def ram_summary() -> str:
    try:
        info: dict[str, int] = {}
        for line in Path("/proc/meminfo").read_text(encoding="utf-8").splitlines():
            parts = line.split()
            if len(parts) >= 2 and parts[1].isdigit():
                info[parts[0].rstrip(":")] = int(parts[1])
        total = info.get("MemTotal", 0) / (1024 * 1024)
        avail = info.get("MemAvailable", 0) / (1024 * 1024)
        used = max(0.0, total - avail)
        return f"RAM: {used:.1f} / {total:.1f} GiB used ({avail:.1f} GiB free)."
    except OSError:
        return "RAM info unavailable."


def cpu_summary() -> str:
    try:
        load1, load5, _ = os.getloadavg()
        cores = os.cpu_count() or 1
        return f"CPU load: {load1:.2f} (1m), {load5:.2f} (5m) across {cores} cores."
    except OSError:
        return "CPU load info unavailable."


def disk_summary() -> str:
    try:
        u = shutil.disk_usage(Path.home())
        free_gb = u.free / (1024**3)
        total_gb = u.total / (1024**3)
        return f"Disk: {free_gb:.1f} GiB free of {total_gb:.1f} GiB."
    except OSError:
        return "Disk info unavailable."


def battery_summary() -> str:
    ps = Path("/sys/class/power_supply")
    if ps.is_dir():
        for bat in sorted(ps.glob("BAT*")):
            cap = bat / "capacity"
            st = bat / "status"
            if cap.is_file():
                pct = cap.read_text(encoding="utf-8").strip()
                status = st.read_text(encoding="utf-8").strip() if st.is_file() else ""
                return f"Battery: {pct}% ({status})." if status else f"Battery: {pct}%."
    return "No battery detected (desktop AC power)."


def lock_screen() -> str:
    for cmd in (
        ["hyprlock"],
        ["swaylock"],
        ["gtklock"],
        ["loginctl", "lock-session"],
        ["xdg-screensaver", "lock"],
        ["gnome-screensaver-command", "-l"],
        ["dm-tool", "lock"],
    ):
        if shutil.which(cmd[0]):
            try:
                subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                return "Locking screen."
            except OSError:
                continue
    return "No screen locker (hyprlock, swaylock, loginctl, or xdg-screensaver) found."


def handle_spoken(text: str) -> str | None:
    if not is_enabled():
        return None
    s = (text or "").strip().rstrip(".!?")
    if _BATTERY_RE.match(s):
        return battery_summary()
    if _RAM_RE.match(s):
        return ram_summary()
    if _CPU_RE.match(s):
        return cpu_summary()
    if _DISK_RE.match(s):
        return disk_summary()
    if _SYS_RE.match(s):
        return f"{ram_summary()} {cpu_summary()} {disk_summary()}"
    if _LOCK_RE.match(s):
        return lock_screen()
    return None
