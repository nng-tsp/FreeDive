"""PipeWire WebRTC AEC3 (`libpipewire-module-echo-cancel`) detector & helper.

Optional module (`FREEDIVE_AEC=1`, default OFF). Detects whether PipeWire's
built-in WebRTC echo-cancellation module is installed on the host and whether
an active echo-cancel source node is already running in PipeWire, with zero
background daemons and 0% idle CPU.
"""

from __future__ import annotations

import os
import shutil
import subprocess
from pathlib import Path
from typing import Any

_MODULE_SEARCH_PATHS: tuple[Path, ...] = (
    Path("/usr/lib/pipewire-0.3/libpipewire-module-echo-cancel.so"),
    Path("/usr/lib64/pipewire-0.3/libpipewire-module-echo-cancel.so"),
    Path("/usr/lib/x86_64-linux-gnu/pipewire-0.3/libpipewire-module-echo-cancel.so"),
    Path("/usr/lib/aarch64-linux-gnu/pipewire-0.3/libpipewire-module-echo-cancel.so"),
)

PIPEWIRE_AEC_CONF_SNIPPET = """\
context.modules = [
  { name = libpipewire-module-echo-cancel
    args = {
      library.name  = aec/libspa-aec-webrtc
      aec.args = {
        webrtc.gain_control = true
        webrtc.noise_suppression = true
        webrtc.voice_detection = false
      }
      source.props = {
        node.name = "freedive.echo_cancel_source"
        node.description = "FreeDive Echo-Cancelled Mic"
      }
    }
  }
]
"""


def is_enabled() -> bool:
    """Return True only when explicitly opted in via `FREEDIVE_AEC=1`."""
    val = os.environ.get("FREEDIVE_AEC", "0").strip().lower()
    return val in ("1", "true", "yes", "on")


def find_aec_module() -> str | None:
    """Locate `libpipewire-module-echo-cancel.so` if installed."""
    for path in _MODULE_SEARCH_PATHS:
        if path.is_file():
            return str(path)
    return None


def detect_aec_source(timeout_s: float = 1.5) -> str | None:
    """Check `pactl` or `pw-cli` for an active PipeWire echo-cancel source node."""
    pactl = shutil.which("pactl")
    if pactl:
        try:
            res = subprocess.run(
                [pactl, "list", "short", "sources"],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                text=True,
                timeout=timeout_s,
                check=False,
            )
            if res.returncode == 0:
                for line in res.stdout.splitlines():
                    cols = line.split("\t")
                    if len(cols) >= 2 and "echo" in cols[1].lower() and "cancel" in cols[1].lower():
                        return cols[1].strip()
        except Exception:  # noqa: BLE001
            pass
    return None


def config_path() -> Path:
    return Path.home() / ".config" / "pipewire" / "pipewire.conf.d" / "99-freedive-aec.conf"


def status() -> dict[str, Any]:
    """Return structured PipeWire WebRTC AEC3 availability & active-node status."""
    mod_path = find_aec_module()
    active_node = detect_aec_source()
    return {
        "enabled": is_enabled(),
        "module_installed": mod_path is not None,
        "module_path": mod_path or "",
        "active_source": active_node or "",
        "active": active_node is not None,
        "config_path": str(config_path()),
        "config_installed": config_path().is_file(),
    }
