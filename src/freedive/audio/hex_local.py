"""Managed Hex (`anomalyco/hex`) local sidecar STT & MCP bridge (MIT).

Detects an installed `hex` binary on `PATH` or `~/.cache/freedive/hex/bin/hex`
and probes its local HTTP API (`FREEDIVE_HEX_URL`, `local-api.json`, or local
loopback port 8787). Sends 16 kHz mono WAV audio with a strict timeout and
returns `(text, elapsed_ms)` on success, raising `HexUnavailableError` on any
error so `sherpa_local.transcribe_samples()` falls back seamlessly to `auto`.
"""

from __future__ import annotations

import array
import io
import json
import os
import shutil
import time
import wave
from pathlib import Path
from typing import Any

import httpx

DEFAULT_HEX_BIN_DIR = Path.home() / ".cache" / "freedive" / "hex" / "bin"
DEFAULT_HEX_HOST = "127.0.0.1"
DEFAULT_HEX_PORT = 8787
INSTALL_HINT = "yay -S hex-bin"

_LOCAL_API_CANDIDATES: tuple[Path, ...] = (
    Path.home() / ".config" / "hex" / "local-api.json",
    Path.home() / ".local" / "share" / "hex" / "local-api.json",
    Path.home() / ".cache" / "hex" / "local-api.json",
    Path.home() / ".cache" / "freedive" / "hex" / "local-api.json",
)


class HexUnavailableError(RuntimeError):
    """Raised when Hex is not installed, not running, or fails to transcribe."""


def find_hex_binary() -> str | None:
    """Return the path to the `hex` binary if found on PATH or cache dir."""
    env_bin = (os.environ.get("FREEDIVE_HEX_BIN") or "").strip()
    if env_bin:
        p = Path(env_bin).expanduser()
        if p.is_file() and os.access(p, os.X_OK):
            return str(p)
    found = shutil.which("hex")
    if found:
        return found
    cached = DEFAULT_HEX_BIN_DIR / "hex"
    if cached.is_file() and os.access(cached, os.X_OK):
        return str(cached)
    return None


def _read_local_api_config() -> tuple[str | None, str | None]:
    """Read `(url, token)` from Hex's `local-api.json` if present."""
    for path in _LOCAL_API_CANDIDATES:
        if not path.is_file():
            continue
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except Exception:  # noqa: BLE001
            continue
        if not isinstance(data, dict):
            continue
        url = str(data.get("url") or data.get("base_url") or "").strip()
        if not url and data.get("port"):
            host = str(data.get("host") or DEFAULT_HEX_HOST).strip() or DEFAULT_HEX_HOST
            url = f"http://{host}:{int(data['port'])}"
        token = str(data.get("token") or data.get("api_key") or "").strip() or None
        if url:
            return url.rstrip("/"), token
    return None, None


def resolve_api_url() -> tuple[str, str | None]:
    """Resolve Hex local HTTP API base URL and optional bearer token."""
    env_url = (os.environ.get("FREEDIVE_HEX_URL") or "").strip()
    env_token = (os.environ.get("FREEDIVE_HEX_TOKEN") or "").strip() or None
    if env_url:
        return env_url.rstrip("/"), env_token
    cfg_url, cfg_token = _read_local_api_config()
    if cfg_url:
        return cfg_url, env_token or cfg_token
    return f"http://{DEFAULT_HEX_HOST}:{DEFAULT_HEX_PORT}", env_token


def is_api_running(timeout_s: float = 0.6) -> bool:
    """Quickly probe whether Hex's local HTTP API is reachable."""
    base_url, token = resolve_api_url()
    headers = {"Authorization": f"Bearer {token}"} if token else {}
    try:
        with httpx.Client(timeout=timeout_s) as client:
            for endpoint in ("/health", "/transcriptions", "/"):
                try:
                    resp = client.get(f"{base_url}{endpoint}", headers=headers)
                    if resp.status_code < 500:
                        return True
                except httpx.HTTPError:
                    continue
    except Exception:  # noqa: BLE001
        return False
    return False


def mcp_server_entry() -> dict[str, Any] | None:
    """Return an optional MCP server config entry (`hex mcp`) when installed."""
    hex_bin = find_hex_binary()
    if not hex_bin:
        return None
    return {
        "command": hex_bin,
        "args": ["mcp"],
    }


def status(*, probe_api: bool = True) -> dict[str, Any]:
    """Return structured Hex sidecar status for UI pills and diagnostics."""
    binary = find_hex_binary()
    api_url, _ = resolve_api_url()
    running = is_api_running() if probe_api else False
    return {
        "installed": binary is not None,
        "binary_path": binary or "",
        "running": running,
        "api_url": api_url,
        "install_hint": INSTALL_HINT,
        "mcp_available": binary is not None,
    }


def _samples_to_wav_bytes(samples: list[float], sample_rate: int = 16_000) -> bytes:
    pcm = array.array(
        "h",
        (max(-32768, min(32767, int(round(x * 32768.0)))) for x in samples),
    )
    buf = io.BytesIO()
    with wave.open(buf, "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(sample_rate)
        wf.writeframes(pcm.tobytes())
    return buf.getvalue()


def _extract_transcript(payload: Any) -> str:
    if isinstance(payload, str):
        return payload.strip()
    if isinstance(payload, dict):
        for key in ("text", "transcript", "result"):
            val = payload.get(key)
            if isinstance(val, str) and val.strip():
                return val.strip()
        data = payload.get("data")
        if isinstance(data, dict):
            return _extract_transcript(data)
    return ""


def transcribe_samples(
    samples: list[float],
    *,
    sample_rate: int = 16_000,
    timeout_s: float = 8.0,
) -> tuple[str, int]:
    """Send 16 kHz mono WAV audio to Hex's local `/transcriptions` endpoint.

    Raises `HexUnavailableError` on connection errors, non-2xx responses, or
    empty/invalid payloads so callers fall back cleanly to `sherpa_local`.
    """
    if not samples:
        return "", 0
    base_url, token = resolve_api_url()
    headers = {"Authorization": f"Bearer {token}"} if token else {}
    wav_bytes = _samples_to_wav_bytes(samples, sample_rate=sample_rate)
    t0 = time.perf_counter()
    try:
        with httpx.Client(timeout=timeout_s) as client:
            resp = client.post(
                f"{base_url}/transcriptions",
                headers=headers,
                files={"file": ("utterance.wav", wav_bytes, "audio/wav")},
            )
            if resp.status_code >= 400:
                raise HexUnavailableError(f"Hex API returned HTTP {resp.status_code}")
            ct = (resp.headers.get("content-type") or "").lower()
            if "json" in ct:
                text = _extract_transcript(resp.json())
            else:
                try:
                    text = _extract_transcript(resp.json())
                except Exception:  # noqa: BLE001
                    text = resp.text.strip()
    except HexUnavailableError:
        raise
    except Exception as exc:  # noqa: BLE001
        raise HexUnavailableError(f"Hex API request failed: {type(exc).__name__}: {exc}") from exc
    elapsed_ms = round((time.perf_counter() - t0) * 1000)
    return text, elapsed_ms
