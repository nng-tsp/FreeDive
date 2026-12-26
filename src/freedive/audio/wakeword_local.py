"""Offline CPU wake-word spotter powered by sherpa-onnx KeywordSpotter (Apache-2.0).

Pre-warms during FreeDive's 10-second splash screen when KWS ONNX files are
present in ``~/.cache/freedive/models/kws/`` (or ``FREEDIVE_KWS_DIR``):
``encoder.onnx``, ``decoder.onnx``, ``joiner.onnx``, ``tokens.txt``, and
``keywords.txt`` (defaulting to ``hey freedive``). When models are absent or
``FREEDIVE_WAKEWORD=0``, stays a zero-overhead, zero-error standby no-op so
normal VAD / Push-to-Talk works out of the box.
"""

from __future__ import annotations

import os
import threading
import time
from pathlib import Path
from typing import Any

_LOCK = threading.Lock()
_SPOTTER: Any = None
_WARMUP_STARTED = False
_WARMUP_DONE = False
_WARMUP_ERROR: str | None = None


def model_dir() -> Path:
    custom = os.environ.get("FREEDIVE_KWS_DIR", "").strip()
    if custom:
        return Path(custom).expanduser()
    return Path.home() / ".cache/freedive/models/kws"


def is_enabled() -> bool:
    val = os.environ.get("FREEDIVE_WAKEWORD", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def model_files() -> dict[str, Path]:
    base = model_dir()
    return {
        "encoder": base / "encoder.onnx",
        "decoder": base / "decoder.onnx",
        "joiner": base / "joiner.onnx",
        "tokens": base / "tokens.txt",
        "keywords": base / "keywords.txt",
    }


def models_present() -> bool:
    files = model_files()
    try:
        return all(
            files[k].is_file() and files[k].stat().st_size > 0
            for k in ("encoder", "decoder", "joiner", "tokens", "keywords")
        )
    except OSError:
        return False


def wakeword_ready() -> bool:
    return _SPOTTER is not None


def warmup_error() -> str | None:
    return _WARMUP_ERROR


def _load_spotter() -> Any:
    global _SPOTTER, _WARMUP_STARTED, _WARMUP_DONE, _WARMUP_ERROR
    with _LOCK:
        if _SPOTTER is not None:
            return _SPOTTER
        if not is_enabled():
            _WARMUP_DONE = True
            return None
        if not models_present():
            _WARMUP_STARTED = False
            _WARMUP_DONE = True
            print(
                f"[wakeword] sherpa-onnx KWS standby (place KWS ONNX + keywords.txt in {model_dir()})",
                flush=True,
            )
            return None
        t0 = time.monotonic()
        try:
            import sherpa_onnx

            files = model_files()
            spotter = sherpa_onnx.KeywordSpotter(
                tokens=str(files["tokens"]),
                encoder=str(files["encoder"]),
                decoder=str(files["decoder"]),
                joiner=str(files["joiner"]),
                keywords_file=str(files["keywords"]),
                num_threads=2,
                provider="cpu",
            )
            _SPOTTER = spotter
            _WARMUP_ERROR = None
            elapsed = time.monotonic() - t0
            print(f"[wakeword] loaded sherpa-onnx KeywordSpotter in {elapsed:.2f}s", flush=True)
            return spotter
        except Exception as exc:  # noqa: BLE001
            _WARMUP_STARTED = False
            _WARMUP_ERROR = f"{type(exc).__name__}: {exc}"
            print(f"[wakeword] warmup error: {_WARMUP_ERROR}", flush=True)
            return None
        finally:
            _WARMUP_DONE = True


def warmup_async() -> None:
    """Pre-load sherpa-onnx KeywordSpotter on a daemon thread during splash standby."""
    global _WARMUP_STARTED
    if not is_enabled():
        return
    with _LOCK:
        if _WARMUP_STARTED or _SPOTTER is not None:
            return
        _WARMUP_STARTED = True
    threading.Thread(target=_load_spotter, name="freedive-kws-warmup", daemon=True).start()


def detect_pcm16(pcm_bytes: bytes, *, sample_rate: int = 16000) -> str | None:
    """Scan a mono signed 16-bit LE PCM buffer for a configured wake word."""
    if not pcm_bytes or not wakeword_ready():
        return None
    spotter = _SPOTTER
    if spotter is None:
        return None
    try:
        import numpy as np

        samples = np.frombuffer(pcm_bytes, dtype="<i2").astype(np.float32) / 32768.0
        stream = spotter.create_stream()
        stream.accept_waveform(sample_rate, samples)
        tail = np.zeros(int(sample_rate * 0.3), dtype=np.float32)
        stream.accept_waveform(sample_rate, tail)
        stream.input_finished()
        while spotter.is_ready(stream):
            spotter.decode_stream(stream)
        hit = (spotter.get_result(stream) or "").strip()
        return hit or None
    except Exception:  # noqa: BLE001
        return None
