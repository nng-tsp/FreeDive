"""FreeDive: voice-controlled Wayland desktop assistant for Arch Linux, CachyOS, and Niri."""

from __future__ import annotations

import json
import os
from pathlib import Path
import shutil

__version__ = "5.15.20"
__codename__ = "noob da"

TERMINAL_VELOCITY_DIR: Path = Path.home() / ".local" / "share" / "freedive" / "terminal_velocity"
TERMINAL_VELOCITY_PATCH: str = ""
TERMINAL_VELOCITY_REVISION: int = 0
TERMINAL_VELOCITY_ACTIVE: bool = False
TERMINAL_VELOCITY_ROLLED_BACK: bool = False


def _bootstrap_terminal_velocity() -> None:
    """Overlay a verified Terminal Velocity Python patch onto ``freedive.__path__``.

    Runs with zero network I/O and <1 ms overhead. Includes an automatic
    crash-guard: if the previous launch crashed before calling
    :func:`mark_terminal_velocity_healthy`, the patch is automatically disabled
    and FreeDive boots cleanly from its bundled code.
    """
    global TERMINAL_VELOCITY_PATCH, TERMINAL_VELOCITY_REVISION
    global TERMINAL_VELOCITY_ACTIVE, TERMINAL_VELOCITY_ROLLED_BACK

    if os.environ.get("FREEDIVE_NO_TERMINAL_VELOCITY", "").strip() in ("1", "true", "yes"):
        return

    tv_dir = TERMINAL_VELOCITY_DIR
    manifest_path = tv_dir / "manifest.json"
    if not manifest_path.is_file():
        return

    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return

    base_ver = str(manifest.get("base_version") or "").strip()
    if base_ver != __version__:
        # Base AppImage / AUR package was upgraded: clear stale patch cleanly.
        try:
            shutil.rmtree(tv_dir, ignore_errors=True)
        except OSError:
            pass
        return

    pending_path = tv_dir / ".boot_pending"
    if pending_path.exists():
        # Only treat as a crash if the previous process is actually dead (never trip on concurrent helpers).
        still_alive = False
        try:
            prev_pid = int(pending_path.read_text(encoding="utf-8").strip() or "0")
            if prev_pid > 0 and prev_pid != os.getpid():
                os.kill(prev_pid, 0)
                still_alive = True
        except (OSError, ValueError):
            still_alive = False
        if not still_alive:
            try:
                manifest_path.replace(tv_dir / "manifest.disabled.json")
            except OSError:
                pass
            try:
                pending_path.unlink(missing_ok=True)
            except OSError:
                pass
            TERMINAL_VELOCITY_ROLLED_BACK = True
            return

    patch_pkg = tv_dir / "freedive"
    if not patch_pkg.is_dir():
        return

    if not pending_path.exists():
        try:
            pending_path.write_text(str(os.getpid()), encoding="utf-8")
        except OSError:
            return

    pkg_str = str(patch_pkg)
    if pkg_str not in __path__:
        __path__.insert(0, pkg_str)
    TERMINAL_VELOCITY_PATCH = str(manifest.get("patch_id") or "").strip()
    try:
        TERMINAL_VELOCITY_REVISION = int(manifest.get("revision") or 0)
    except (TypeError, ValueError):
        TERMINAL_VELOCITY_REVISION = 0
    TERMINAL_VELOCITY_ACTIVE = True


def mark_terminal_velocity_healthy() -> None:
    """Clear the crash-guard sentinel once FreeDive reaches healthy startup."""
    pending_path = TERMINAL_VELOCITY_DIR / ".boot_pending"
    try:
        if pending_path.exists():
            pending_path.unlink(missing_ok=True)
    except OSError:
        pass


_bootstrap_terminal_velocity()
