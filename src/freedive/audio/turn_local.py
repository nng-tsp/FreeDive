"""Smart Turn v3 (`pipecat-ai/smart-turn`) audio-native semantic turn detector.

Uses an 8 MB int8 ONNX CPU model (~10-65 ms inference on CPU) to decide whether
a speaker has finished their turn or merely paused mid-sentence. Enabled by
default (`FREEDIVE_SMART_TURN=1`); when the ONNX model or `onnxruntime` is not
yet present, gracefully falls back to standard Silero VAD end-of-speech timing
with zero errors and 0% idle CPU.
"""

from __future__ import annotations

import os
import sys
import threading
import time
from pathlib import Path
from typing import Any, Callable

import httpx

SMART_TURN_MODEL_NAME = "smart-turn-v3.2-cpu.onnx"
SMART_TURN_URL = (
    "https://huggingface.co/pipecat-ai/smart-turn-v3/resolve/main/smart-turn-v3.2-cpu.onnx"
)
SMART_TURN_REPO_URL = "https://github.com/pipecat-ai/smart-turn"
SAMPLE_RATE = 16_000
MAX_AUDIO_SECONDS = 8.0
DEFAULT_THRESHOLD = 0.50

_LOCK = threading.Lock()
_SESSION: Any = None
_LOAD_ERROR: str | None = None
_INPUT_RANK: int | None = None
_INPUT_NAME: str = ""
_UNSUPPORTED_LOGGED = False


def is_enabled() -> bool:
    """Return True unless explicitly disabled via `FREEDIVE_SMART_TURN=0`."""
    val = os.environ.get("FREEDIVE_SMART_TURN", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def model_dir() -> Path:
    custom = (os.environ.get("FREEDIVE_SMART_TURN_DIR") or "").strip()
    if custom:
        return Path(custom).expanduser()
    return Path.home() / ".cache" / "freedive" / "models" / "smart_turn"


def model_path() -> Path:
    return model_dir() / SMART_TURN_MODEL_NAME


def model_present() -> bool:
    p = model_path()
    try:
        return p.is_file() and p.stat().st_size > 1024
    except OSError:
        return False


def _ort_available() -> bool:
    try:
        import onnxruntime  # noqa: F401
        return True
    except Exception:  # noqa: BLE001
        return False


def _load_session() -> Any:
    global _SESSION, _LOAD_ERROR, _INPUT_RANK, _INPUT_NAME, _UNSUPPORTED_LOGGED
    with _LOCK:
        if _SESSION is not None:
            return _SESSION
        if not is_enabled() or not model_present():
            return None
        try:
            import onnxruntime as ort

            opts = ort.SessionOptions()
            opts.intra_op_num_threads = 2
            opts.inter_op_num_threads = 1
            opts.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_ALL
            sess = ort.InferenceSession(
                str(model_path()),
                sess_options=opts,
                providers=["CPUExecutionProvider"],
            )
            inp = sess.get_inputs()[0]
            _INPUT_NAME = inp.name
            _INPUT_RANK = len(inp.shape)
            if _INPUT_RANK == 3 and not _UNSUPPORTED_LOGGED:
                _UNSUPPORTED_LOGGED = True
                print(
                    f"[turn] {SMART_TURN_MODEL_NAME} expects 3D mel features (shape={inp.shape}); "
                    "short-circuiting Smart Turn and using Silero VAD end-of-speech",
                    file=sys.stderr,
                    flush=True,
                )
            _SESSION = sess
            _LOAD_ERROR = None
            return _SESSION
        except Exception as exc:  # noqa: BLE001
            _LOAD_ERROR = f"{type(exc).__name__}: {exc}"
            return None


def is_usable() -> bool:
    """Return True only when Smart Turn is enabled, installed, and not an unsupported 3D mel model."""
    if not is_enabled() or not model_present():
        return False
    if _INPUT_RANK == 3:
        return False
    return True


def status() -> dict[str, Any]:
    """Return structured Smart Turn v3 availability & model status."""
    present = model_present()
    ort_ok = _ort_available()
    return {
        "enabled": is_enabled(),
        "installed": present,
        "ready": present and ort_ok and is_enabled(),
        "runtime_available": ort_ok,
        "model_path": str(model_path()),
        "model_url": SMART_TURN_URL,
        "repo_url": SMART_TURN_REPO_URL,
        "error": _LOAD_ERROR or "",
    }


def download_model(
    *,
    on_progress: Callable[[dict[str, Any]], None] | None = None,
    cancel_event: threading.Event | None = None,
) -> Path:
    """Download the 8 MB int8 Smart Turn v3 CPU ONNX model atomically."""
    dest = model_path()
    dest.parent.mkdir(parents=True, exist_ok=True)
    if model_present():
        if on_progress:
            on_progress({"file": SMART_TURN_MODEL_NAME, "pct": 100.0, "downloaded_mb": 0.0, "total_mb": 0.0})
        return dest
    part = dest.with_suffix(dest.suffix + ".part")
    try:
        with httpx.Client(follow_redirects=True, timeout=httpx.Timeout(connect=15.0, read=60.0, write=30.0, pool=15.0)) as client:
            with client.stream("GET", SMART_TURN_URL) as resp:
                resp.raise_for_status()
                total = int(resp.headers.get("content-length") or 0)
                done = 0
                last_emit = 0.0
                with part.open("wb") as fh:
                    for chunk in resp.iter_bytes(chunk_size=131072):
                        if cancel_event is not None and cancel_event.is_set():
                            raise RuntimeError("Smart Turn download cancelled")
                        if not chunk:
                            continue
                        fh.write(chunk)
                        done += len(chunk)
                        now = time.monotonic()
                        if on_progress and (now - last_emit >= 0.2 or (total and done >= total)):
                            last_emit = now
                            pct = (done / total * 100.0) if total else 0.0
                            on_progress(
                                {
                                    "file": SMART_TURN_MODEL_NAME,
                                    "pct": round(min(99.9, pct), 1),
                                    "downloaded_mb": round(done / (1024 * 1024), 1),
                                    "total_mb": round(total / (1024 * 1024), 1),
                                }
                            )
        os.replace(part, dest)
    except Exception:
        part.unlink(missing_ok=True)
        raise
    _load_session()
    if on_progress:
        on_progress({"file": "ready", "pct": 100.0, "downloaded_mb": 0.0, "total_mb": 0.0})
    return dest


def predict_turn_complete(
    samples: list[float],
    *,
    sample_rate: int = SAMPLE_RATE,
    threshold: float = DEFAULT_THRESHOLD,
) -> tuple[bool, float]:
    """Return `(is_complete, probability)` for a 16 kHz mono float32 utterance.

    When Smart Turn is disabled, model is absent, or ONNX inference cannot run,
    returns `(True, 1.0)` so Silero VAD end-of-speech proceeds with zero delay.
    """
    if not samples or not is_enabled():
        return True, 1.0
    if _INPUT_RANK == 3:
        return True, 1.0
    sess = _SESSION or _load_session()
    if sess is None or _INPUT_RANK == 3:
        return True, 1.0
    try:
        import numpy as np

        max_len = int(MAX_AUDIO_SECONDS * sample_rate)
        arr = np.asarray(samples[-max_len:], dtype=np.float32)
        if arr.size < max_len:
            padded = np.zeros(max_len, dtype=np.float32)
            padded[-arr.size :] = arr
            arr = padded
        feed: Any = arr.reshape(1, -1) if _INPUT_RANK == 2 else arr
        inp_name = _INPUT_NAME or sess.get_inputs()[0].name
        outputs = sess.run(None, {inp_name: feed})
        prob = float(np.asarray(outputs[0]).reshape(-1)[0])
        prob = max(0.0, min(1.0, prob))
        return prob >= threshold, prob
    except Exception:  # noqa: BLE001
        return True, 1.0
