"""Wayland region capture and annotation helper powered by ``grim``, ``slurp``, and ``Satty``.

Provides clean detection and invocation of native Wayland screenshot tools with
graceful fallback to FreeDive's built-in overlay capture when disabled or when
``grim`` / ``slurp`` are not installed.

Disable via ``FREEDIVE_CAPTURE_TOOLS=0`` (enabled by default).
"""

from __future__ import annotations

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
from typing import Any


def is_enabled() -> bool:
    """Return False only if explicitly disabled via FREEDIVE_CAPTURE_TOOLS=0."""
    val = os.environ.get("FREEDIVE_CAPTURE_TOOLS", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def available_tools() -> dict[str, str | None]:
    """Return resolved paths (or ``None``) for Wayland, KDE, GNOME, and X11 capture tools."""
    return {
        "grim": shutil.which("grim"),
        "slurp": shutil.which("slurp"),
        "satty": shutil.which("satty"),
        "spectacle": shutil.which("spectacle"),
        "gnome-screenshot": shutil.which("gnome-screenshot"),
        "maim": shutil.which("maim"),
        "scrot": shutil.which("scrot"),
    }


def capture_region(
    output_path: Path | None = None,
    *,
    annotate: bool = False,
    timeout_s: float = 30.0,
) -> dict[str, Any]:
    """Interactively select and capture a screen region across Wayland, KDE, GNOME, and X11.

    Uses ``slurp`` + ``grim`` (+ optional ``satty``) on wlroots Wayland, with automatic
    fallbacks to ``spectacle`` (KDE), ``gnome-screenshot`` (GNOME), and ``maim``/``scrot`` (X11),
    and finally FreeDive's built-in overlay capture when no external tool is installed.
    """
    if not is_enabled():
        return {
            "ok": False,
            "fallback": "builtin_overlay_capture",
            "missing": [],
            "message": "Wayland capture tools disabled (FREEDIVE_CAPTURE_TOOLS=0). Falling back to built-in capture.",
        }

    tools = available_tools()
    if output_path is None:
        out = Path(tempfile.gettempdir()) / f"freedive-capture-{int(time.time() * 1000)}.png"
    else:
        out = Path(output_path).expanduser()
        out.parent.mkdir(parents=True, exist_ok=True)

    missing = [name for name in ("grim", "slurp") if not tools.get(name)]
    if missing:
        # Cross-DE / X11 fallbacks (KDE Spectacle, GNOME Screenshot, X11 maim/scrot)
        alt_cmds: list[tuple[str, list[str]]] = []
        if tools.get("spectacle"):
            alt_cmds.append(("spectacle", [tools["spectacle"], "-r", "-b", "-n", "-o", str(out)]))
        if tools.get("gnome-screenshot"):
            alt_cmds.append(("gnome-screenshot", [tools["gnome-screenshot"], "-a", "-f", str(out)]))
        if tools.get("maim"):
            alt_cmds.append(("maim", [tools["maim"], "-s", str(out)]))
        if tools.get("scrot"):
            alt_cmds.append(("scrot", [tools["scrot"], "-s", str(out)]))
        for tool_name, cmd in alt_cmds:
            try:
                proc = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout_s, check=False)
                if proc.returncode == 0 and out.is_file() and out.stat().st_size > 0:
                    return {
                        "ok": True,
                        "path": str(out),
                        "tool": tool_name,
                        "annotated": False,
                        "message": f"Captured region with {tool_name}.",
                    }
            except (OSError, subprocess.TimeoutExpired):
                continue
        return {
            "ok": False,
            "fallback": "builtin_overlay_capture",
            "missing": missing,
            "message": (
                f"Missing Wayland capture tool(s): {', '.join(missing)}. "
                "Falling back to built-in overlay capture."
            ),
        }

    slurp_bin = tools["slurp"]
    grim_bin = tools["grim"]
    assert slurp_bin is not None and grim_bin is not None

    try:
        slurp_proc = subprocess.run(
            [slurp_bin],
            capture_output=True,
            text=True,
            timeout=timeout_s,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        return {
            "ok": False,
            "fallback": "builtin_overlay_capture",
            "missing": [],
            "message": f"slurp failed: {exc}",
        }

    geom = (slurp_proc.stdout or "").strip()
    if slurp_proc.returncode != 0 or not geom:
        return {
            "ok": False,
            "cancelled": True,
            "fallback": "builtin_overlay_capture",
            "missing": [],
            "message": "Region selection cancelled.",
        }

    try:
        grim_proc = subprocess.run(
            [grim_bin, "-g", geom, str(out)],
            capture_output=True,
            text=True,
            timeout=timeout_s,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        return {
            "ok": False,
            "fallback": "builtin_overlay_capture",
            "missing": [],
            "message": f"grim failed: {exc}",
        }

    if grim_proc.returncode != 0:
        err = (grim_proc.stderr or "").strip() or f"exit code {grim_proc.returncode}"
        return {
            "ok": False,
            "fallback": "builtin_overlay_capture",
            "missing": [],
            "message": f"grim failed: {err}",
        }

    annotated = False
    satty_bin = tools.get("satty")
    if annotate and satty_bin:
        try:
            satty_proc = subprocess.run(
                [satty_bin, "--filename", str(out), "--output-filename", str(out)],
                capture_output=True,
                text=True,
                timeout=timeout_s,
                check=False,
            )
            annotated = satty_proc.returncode == 0
        except (OSError, subprocess.TimeoutExpired):
            annotated = False

    return {
        "ok": True,
        "path": str(out),
        "geometry": geom,
        "annotated": annotated,
        "tools": tools,
    }
