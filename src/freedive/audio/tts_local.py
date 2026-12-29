"""Optional offline CPU neural TTS powered by kokoro-onnx (MIT / Apache-2.0).

Pre-warms during FreeDive's 10-second splash screen when model files exist in
``~/.cache/freedive/models/kokoro/`` (``kokoro-v1.0.onnx`` and
``voices-v1.0.bin``) or ``FREEDIVE_TTS_DIR``. When models are absent or
``FREEDIVE_TTS=0``, stays a zero-overhead, zero-error no-op.
"""

from __future__ import annotations

import io
import os
import re
import shutil
import subprocess
import threading
import time
import wave
from pathlib import Path
from typing import Any, Callable

_LOCK = threading.Lock()
_SYNTH_LOCK = threading.Lock()
_KOKORO: Any = None
_WARMUP_STARTED = False
_WARMUP_DONE = False
_WARMUP_ERROR: str | None = None
_PLAY_LOCK = threading.Lock()
_PLAY_PROC: subprocess.Popen[bytes] | None = None
_LAST_SPOKE_AT: float = 0.0

DEFAULT_VOICE = "af_heart"
DEFAULT_SPEED = 1.05

KOKORO_MODEL_URL = (
    "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/kokoro-v1.0.onnx"
)
KOKORO_VOICES_URL = (
    "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/voices-v1.0.bin"
)

KOKORO_VOICES: tuple[tuple[str, str], ...] = (
    ("af_heart", "Heart · Warm US Female"),
    ("af_bella", "Bella · Expressive US Female"),
    ("af_nova", "Nova · Crisp US Female"),
    ("af_sky", "Sky · Bright US Female"),
    ("am_adam", "Adam · Deep US Male"),
    ("am_michael", "Michael · Natural US Male"),
    ("bf_emma", "Emma · British Female"),
    ("bm_george", "George · British Male"),
)

_MD_LINK_RE = re.compile(r"\[([^\]]+)\]\([^)]+\)")
_MD_CODE_RE = re.compile(r"`([^`]*)`")
_MD_HEADING_RE = re.compile(r"(?m)^\s*#{1,6}\s+")
_MD_BULLET_RE = re.compile(r"(?m)^\s*[-*•]\s+")
_MD_STYLE_RE = re.compile(r"(\*\*|__|\*|~~)")
_WS_RE = re.compile(r"\s+")


class DownloadCancelled(Exception):
    """Raised when a Kokoro model download is cancelled."""


def clean_for_speech(text: str) -> str:
    """Strip markdown syntax while preserving natural punctuation for prosody."""
    s = (text or "").strip()
    if not s:
        return ""
    s = _MD_LINK_RE.sub(r"\1", s)
    s = _MD_CODE_RE.sub(r"\1", s)
    s = _MD_HEADING_RE.sub("", s)
    s = _MD_BULLET_RE.sub("", s)
    s = _MD_STYLE_RE.sub("", s)
    s = s.replace("\n", ". ")
    s = _WS_RE.sub(" ", s).strip()
    s = re.sub(r"\.\s*\.", ".", s)
    if len(s) > 1200:
        head = s[:1200]
        sent_end = max(head.rfind(". "), head.rfind("! "), head.rfind("? "))
        if sent_end >= 400:
            s = head[: sent_end + 1]
        elif head[-1] in ".!?":
            s = head
        else:
            word_end = head.rfind(" ")
            s = head[:word_end].rstrip(" ,;:") if word_end > 0 else head
    return s


def configured_voice() -> str:
    return os.environ.get("FREEDIVE_TTS_VOICE", DEFAULT_VOICE).strip() or DEFAULT_VOICE


def configured_speed() -> float:
    raw = os.environ.get("FREEDIVE_TTS_SPEED", "").strip()
    if raw:
        try:
            return max(0.6, min(1.6, float(raw)))
        except ValueError:
            pass
    return DEFAULT_SPEED


def status() -> dict[str, Any]:
    return {
        "enabled": is_enabled(),
        "installed": models_present(),
        "ready": tts_ready(),
        "voice": configured_voice(),
        "speed": configured_speed(),
        "model_dir": str(model_dir()),
        "error": _WARMUP_ERROR or "",
    }


def download_models(
    *,
    on_progress: Callable[[dict[str, Any]], None] | None = None,
    cancel_event: threading.Event | None = None,
) -> tuple[Path, Path]:
    """Download ``kokoro-v1.0.onnx`` and ``voices-v1.0.bin`` atomically into ``model_dir()``."""
    import httpx

    base = model_dir()
    base.mkdir(parents=True, exist_ok=True)
    model_path, voices_path = model_paths()
    files = [
        ("kokoro-v1.0.onnx", KOKORO_MODEL_URL, model_path),
        ("voices-v1.0.bin", KOKORO_VOICES_URL, voices_path),
    ]
    with httpx.Client(follow_redirects=True, timeout=httpx.Timeout(connect=15.0, read=60.0, write=30.0, pool=15.0)) as client:
        for idx, (label, url, dest) in enumerate(files):
            if dest.is_file() and dest.stat().st_size > 1024:
                if on_progress:
                    on_progress({"file": label, "pct": 100.0 if idx == len(files) - 1 else 50.0, "downloaded_mb": 0.0, "total_mb": 0.0})
                continue
            part = dest.with_suffix(dest.suffix + ".part")
            try:
                with client.stream("GET", url) as resp:
                    resp.raise_for_status()
                    total = int(resp.headers.get("content-length") or 0)
                    done = 0
                    last_emit = 0.0
                    with part.open("wb") as fh:
                        for chunk in resp.iter_bytes(chunk_size=131072):
                            if cancel_event is not None and cancel_event.is_set():
                                raise DownloadCancelled("Kokoro download cancelled")
                            if not chunk:
                                continue
                            fh.write(chunk)
                            done += len(chunk)
                            now = time.monotonic()
                            if on_progress and (now - last_emit >= 0.2 or (total and done >= total)):
                                last_emit = now
                                file_pct = (done / total * 100.0) if total else 0.0
                                overall_pct = (file_pct * 0.92) if idx == 0 else (92.0 + file_pct * 0.08)
                                on_progress(
                                    {
                                        "file": label,
                                        "pct": round(min(99.9, overall_pct), 1),
                                        "downloaded_mb": round(done / (1024 * 1024), 1),
                                        "total_mb": round(total / (1024 * 1024), 1),
                                    }
                                )
                os.replace(part, dest)
            except Exception:
                part.unlink(missing_ok=True)
                raise
    _load_engine()
    if on_progress:
        on_progress({"file": "ready", "pct": 100.0, "downloaded_mb": 0.0, "total_mb": 0.0})
    return (model_path, voices_path)


def model_dir() -> Path:
    custom = os.environ.get("FREEDIVE_TTS_DIR", "").strip()
    if custom:
        return Path(custom).expanduser()
    return Path.home() / ".cache/freedive/models/kokoro"


def model_paths() -> tuple[Path, Path]:
    base = model_dir()
    return (base / "kokoro-v1.0.onnx", base / "voices-v1.0.bin")


def is_enabled() -> bool:
    val = os.environ.get("FREEDIVE_TTS", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def models_present() -> bool:
    model_path, voices_path = model_paths()
    return model_path.is_file() and voices_path.is_file()


def tts_ready() -> bool:
    return _KOKORO is not None


def warmup_error() -> str | None:
    return _WARMUP_ERROR


def _load_engine() -> Any:
    global _KOKORO, _WARMUP_DONE, _WARMUP_ERROR
    with _LOCK:
        if _KOKORO is not None:
            return _KOKORO
        if not is_enabled():
            _WARMUP_DONE = True
            return None
        model_path, voices_path = model_paths()
        if not (model_path.is_file() and voices_path.is_file()):
            _WARMUP_DONE = True
            print(
                f"[tts] kokoro standby (place kokoro-v1.0.onnx & voices-v1.0.bin in {model_dir()})",
                flush=True,
            )
            return None
        t0 = time.monotonic()
        try:
            from kokoro_onnx import Kokoro

            engine = Kokoro(str(model_path), str(voices_path))
            _KOKORO = engine
            _WARMUP_ERROR = None
            elapsed = time.monotonic() - t0
            print(f"[tts] loaded kokoro-onnx in {elapsed:.2f}s", flush=True)
            return engine
        except Exception as exc:  # noqa: BLE001
            _WARMUP_ERROR = f"{type(exc).__name__}: {exc}"
            print(f"[tts] warmup error: {_WARMUP_ERROR}", flush=True)
            return None
        finally:
            _WARMUP_DONE = True


def warmup_async() -> None:
    """Pre-load Kokoro ONNX voice model on a daemon thread during splash standby."""
    global _WARMUP_STARTED
    if not is_enabled():
        return
    with _LOCK:
        if _WARMUP_STARTED or _KOKORO is not None:
            return
        _WARMUP_STARTED = True
    threading.Thread(target=_load_engine, name="freedive-tts-warmup", daemon=True).start()


def synthesize_wav(
    text: str,
    *,
    voice: str | None = None,
    speed: float | None = None,
    lang: str | None = None,
) -> bytes | None:
    """Synthesize ``text`` to WAV bytes using Kokoro ONNX, or None if unavailable."""
    cleaned = clean_for_speech(text)
    if not cleaned or not is_enabled():
        return None
    engine = _KOKORO or _load_engine()
    if engine is None:
        return None
    try:
        import numpy as np

        chosen = (voice or "").strip() or configured_voice()
        chosen_speed = configured_speed() if speed is None else max(0.6, min(1.6, float(speed)))
        resolved_lang = (lang or "").strip() or ("en-gb" if chosen.startswith(("bf_", "bm_")) else "en-us")
        with _SYNTH_LOCK:
            samples, sample_rate = engine.create(cleaned, voice=chosen, speed=chosen_speed, lang=resolved_lang)
        pcm = np.clip(np.asarray(samples, dtype=np.float32), -1.0, 1.0)
        pcm16 = (pcm * 32767.0).astype("<i2").tobytes()
        buf = io.BytesIO()
        with wave.open(buf, "wb") as wf:
            wf.setnchannels(1)
            wf.setsampwidth(2)
            wf.setframerate(int(sample_rate))
            wf.writeframes(pcm16)
        return buf.getvalue()
    except Exception:  # noqa: BLE001
        return None


def _wav_duration_s(wav: bytes) -> float:
    try:
        with wave.open(io.BytesIO(wav), "rb") as wf:
            rate = wf.getframerate()
            return (wf.getnframes() / rate) if rate > 0 else 0.0
    except Exception:  # noqa: BLE001
        return 0.0


def _player_command() -> list[str] | None:
    if shutil.which("pw-play"):
        return ["pw-play", "-"]
    if shutil.which("paplay"):
        return ["paplay", "-"]
    if shutil.which("aplay"):
        return ["aplay", "-q", "-"]
    return None


_PLAY_GEN = 0


def _reap_proc(proc: subprocess.Popen[bytes] | None) -> None:
    if proc is None:
        return
    if proc.poll() is None:
        try:
            proc.terminate()
            proc.wait(timeout=2.0)
        except Exception:  # noqa: BLE001
            try:
                proc.kill()
                proc.wait(timeout=2.0)
            except Exception:  # noqa: BLE001
                pass


def is_speaking() -> bool:
    """Return True while Kokoro TTS playback is actively running."""
    with _PLAY_LOCK:
        proc = _PLAY_PROC
    return proc is not None and proc.poll() is None


def recently_spoke(tail_s: float = 0.25) -> bool:
    """Return True if TTS is speaking now or finished within the last `tail_s` seconds."""
    if is_speaking():
        return True
    with _PLAY_LOCK:
        last = _LAST_SPOKE_AT
    return last > 0.0 and (time.monotonic() - last) <= max(0.0, tail_s)


def stop_speaking() -> None:
    global _PLAY_PROC, _PLAY_GEN, _LAST_SPOKE_AT
    with _PLAY_LOCK:
        _PLAY_GEN += 1
        proc = _PLAY_PROC
        _PLAY_PROC = None
        if proc is not None:
            _LAST_SPOKE_AT = time.monotonic()
    if proc is not None:
        threading.Thread(target=_reap_proc, args=(proc,), name="freedive-tts-reap", daemon=True).start()


def speak_async(text: str, *, voice: str | None = None, speed: float | None = None) -> bool:
    """Speak ``text`` asynchronously over PipeWire if Kokoro is enabled and installed."""
    global _PLAY_GEN, _PLAY_PROC
    cleaned = clean_for_speech(text)
    if not is_enabled() or not (tts_ready() or models_present()) or not cleaned:
        return False
    cmd = _player_command()
    if not cmd:
        return False
    with _PLAY_LOCK:
        _PLAY_GEN += 1
        gen = _PLAY_GEN
        prev = _PLAY_PROC
        _PLAY_PROC = None
    if prev is not None:
        threading.Thread(target=_reap_proc, args=(prev,), name="freedive-tts-reap", daemon=True).start()

    def _run() -> None:
        global _PLAY_PROC, _LAST_SPOKE_AT
        with _PLAY_LOCK:
            if gen != _PLAY_GEN:
                return
        wav = synthesize_wav(cleaned, voice=voice, speed=speed)
        if not wav:
            return
        play_timeout = max(30.0, _wav_duration_s(wav) + 10.0)
        with _PLAY_LOCK:
            if gen != _PLAY_GEN:
                return
            try:
                proc = subprocess.Popen(
                    cmd,
                    stdin=subprocess.PIPE,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                )
            except OSError:
                return
            _PLAY_PROC = proc
        try:
            proc.communicate(input=wav, timeout=play_timeout)
        except Exception:  # noqa: BLE001
            _reap_proc(proc)
        finally:
            with _PLAY_LOCK:
                if _PLAY_PROC is proc:
                    _PLAY_PROC = None
                _LAST_SPOKE_AT = time.monotonic()

    threading.Thread(target=_run, name="freedive-tts-play", daemon=True).start()
    return True
