"""Embedded local CPU STT pipeline using sherpa-onnx:
- Silero VAD (`silero_vad.onnx`)
- Selectable CPU engines:
  - `auto` (Recommended Hybrid: fast primary + cached high-accuracy fallback)
  - `moonshine_v2` (Moonshine v2 Base English quantized, MIT)
  - `sensevoice` (SenseVoice-Small int8, Apache-2.0)
  - `whisper_small_en` (Whisper small.en int8, MIT)
  - `parakeet_v2` (NVIDIA Parakeet-TDT 0.6B v2 int8, CC-BY-4.0)

Zero PyTorch, zero cloud STT calls, zero quota limits. Models are downloaded
once into `~/.cache/freedive/models/` on first use.
"""

from __future__ import annotations

import array
import asyncio
import collections
import io
import math
import os
import queue
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import wave
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Callable

import httpx

try:
    import numpy as _np
except ImportError:  # pragma: no cover - optional speedup
    _np = None

SAMPLE_RATE = 16_000
WINDOW_SAMPLES = 512  # 32 ms at 16 kHz (Silero VAD native window)
WINDOW_BYTES = WINDOW_SAMPLES * 2
LEADING_PAD_S = 0.15  # 150 ms leading silence so initial plosives aren't clipped
LEADING_PAD_SAMPLES = int(SAMPLE_RATE * LEADING_PAD_S)
TRAILING_PAD_S = 0.40  # 400 ms trailing zero-padding so final syllables aren't clipped
TRAILING_PAD_SAMPLES = int(SAMPLE_RATE * TRAILING_PAD_S)
PTT_PREROLL_S = 0.30  # 300 ms circular pre-roll so PTT never clips the first syllable
PTT_PREROLL_SAMPLES = int(SAMPLE_RATE * PTT_PREROLL_S)
DEFAULT_VAD_THRESHOLD = 0.45
DEFAULT_MIN_SILENCE_S = 0.52
DEFAULT_MIN_SPEECH_S = 0.15
DEFAULT_MAX_SPEECH_S = 10.0
BUFFER_SIZE_S = 60.0
DEBUG_WAV_PATH = Path("/tmp/freedive_last_utt.wav")
CACHE_DEBUG_WAV_PATH = Path.home() / ".cache" / "freedive" / "last_utt.wav"
NUM_THREADS = 4

MODELS_DIR = Path.home() / ".cache" / "freedive" / "models"
_RELEASE_BASE = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/"
SILERO_URL = f"{_RELEASE_BASE}silero_vad.onnx"
PARAKEET_DIR_NAME = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8"
PARAKEET_URL = f"{_RELEASE_BASE}{PARAKEET_DIR_NAME}.tar.bz2"
PARAKEET_V3_DIR_NAME = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8"
PARAKEET_V3_URL = f"{_RELEASE_BASE}{PARAKEET_V3_DIR_NAME}.tar.bz2"
PARAKEET_FILES = ("encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx", "tokens.txt")

STT_ENGINE_CHOICES = (
    "auto",
    "parakeet_v3",
    "parakeet_v2",
    "tinyasr",
    "sensevoice",
    "moonshine_v2",
    "whisper_small_en",
    "hex_local",
)
DEFAULT_STT_ENGINE = "parakeet_v2"

ENGINE_SPECS: dict[str, dict[str, object]] = {
    "moonshine_v2": {
        "dir": "sherpa-onnx-moonshine-base-en-quantized-2026-02-27",
        "url": f"{_RELEASE_BASE}sherpa-onnx-moonshine-base-en-quantized-2026-02-27.tar.bz2",
        "files": ("encoder_model.ort", "decoder_model_merged.ort", "tokens.txt"),
        "kind": "moonshine_v2",
    },
    "sensevoice": {
        "dir": "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2025-09-09",
        "url": f"{_RELEASE_BASE}sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2025-09-09.tar.bz2",
        "files": ("model.int8.onnx", "tokens.txt"),
        "kind": "sensevoice",
    },
    "whisper_small_en": {
        "dir": "sherpa-onnx-whisper-small.en",
        "url": f"{_RELEASE_BASE}sherpa-onnx-whisper-small.en.tar.bz2",
        "files": ("small.en-encoder.int8.onnx", "small.en-decoder.int8.onnx", "small.en-tokens.txt"),
        "kind": "whisper",
    },
    "parakeet_v2": {
        "dir": PARAKEET_DIR_NAME,
        "url": PARAKEET_URL,
        "files": PARAKEET_FILES,
        "kind": "parakeet",
    },
    "parakeet_v3": {
        "dir": PARAKEET_V3_DIR_NAME,
        "url": PARAKEET_V3_URL,
        "files": PARAKEET_FILES,
        "kind": "parakeet",
    },
}

# Fast-first primary order for Auto Hybrid; accuracy-first fallback order.
_AUTO_PRIMARY_ORDER = ("sensevoice", "moonshine_v2", "parakeet_v3", "parakeet_v2", "whisper_small_en")
_AUTO_FALLBACK_ORDER = ("parakeet_v3", "parakeet_v2", "whisper_small_en", "sensevoice", "moonshine_v2")
_HIGH_ACCURACY_ENGINES = frozenset({"parakeet_v3", "parakeet_v2", "whisper_small_en"})
_MAX_LOADED_RECOGNIZERS = 2
_CIRCUIT_BREAKER_THRESHOLD = 3
_CIRCUIT_BREAKER_COOLDOWN_S = 60.0
_ECHO_GATE_RMS = 0.065
_PTT_DOUBLE_TAP_S = 0.45

DEFAULT_STT_ALIASES: dict[str, str] = {
    "google chrome": "chromium",
    "sky dive": "SkyDev",
    "skydive": "SkyDev",
    "sky light": "SkyDev",
    "skylight": "SkyDev",
    "neary": "niri",
    "neery": "niri",
    "free dive": "freedive",
}

_DOWNLOAD_LOCK = threading.Lock()
_RECOGNIZER_LOCK = threading.Lock()
_ENGINE_LOAD_LOCKS: dict[str, threading.Lock] = {}
_BREAKER_LOCK = threading.Lock()
_RECOGNIZER = None
_RECOGNIZERS: collections.OrderedDict[str, object] = collections.OrderedDict()
_ENGINE_FAILURES: dict[str, int] = {}
_ENGINE_COOLDOWN_UNTIL: dict[str, float] = {}
_WARMUP_STARTED: set[str] = set()
_SECONDARY_WARMUP_STARTED: set[str] = set()
_CHIME_WAV: bytes | None = None
_WORKER_POOL = ThreadPoolExecutor(max_workers=1, thread_name_prefix="freedive-stt")
import atexit as _atexit
_atexit.register(_WORKER_POOL.shutdown, wait=False)


def _log(msg: str) -> None:
    print(msg, file=sys.stderr, flush=True)


def models_root() -> Path:
    return MODELS_DIR


def silero_path() -> Path:
    return models_root() / "silero_vad.onnx"


def parakeet_dir() -> Path:
    return models_root() / PARAKEET_DIR_NAME


def normalize_engine_name(raw: str | None) -> str:
    val = (raw or "").strip().lower()
    return val if val in STT_ENGINE_CHOICES else DEFAULT_STT_ENGINE


def active_engine() -> str:
    return normalize_engine_name(os.environ.get("FREEDIVE_STT_ENGINE", DEFAULT_STT_ENGINE))


def engine_dir(engine: str) -> Path:
    spec = ENGINE_SPECS[engine]
    return models_root() / str(spec["dir"])


def _nonempty_file(path: Path) -> bool:
    try:
        return path.is_file() and path.stat().st_size > 0
    except OSError:
        return False


def engine_cached(engine: str) -> bool:
    spec = ENGINE_SPECS.get(engine)
    if not spec:
        return False
    edir = models_root() / str(spec["dir"])
    files = spec["files"]
    assert isinstance(files, tuple)
    return all(_nonempty_file(edir / f) for f in files)


def _engine_tripped(engine: str) -> bool:
    with _BREAKER_LOCK:
        until = _ENGINE_COOLDOWN_UNTIL.get(engine, 0.0)
        if until <= 0.0:
            return False
        if time.monotonic() >= until:
            _ENGINE_COOLDOWN_UNTIL.pop(engine, None)
            _ENGINE_FAILURES[engine] = 0
            return False
        return True


def _record_engine_failure(engine: str) -> None:
    tripped_count: int | None = None
    with _BREAKER_LOCK:
        count = _ENGINE_FAILURES.get(engine, 0) + 1
        _ENGINE_FAILURES[engine] = count
        if count >= _CIRCUIT_BREAKER_THRESHOLD:
            _ENGINE_COOLDOWN_UNTIL[engine] = time.monotonic() + _CIRCUIT_BREAKER_COOLDOWN_S
            tripped_count = count
    if tripped_count is not None:
        _log(f"[stt] circuit breaker opened for {engine} ({tripped_count} consecutive failures; cooldown {_CIRCUIT_BREAKER_COOLDOWN_S:.0f}s)")


def _record_engine_success(engine: str) -> None:
    with _BREAKER_LOCK:
        _ENGINE_FAILURES[engine] = 0
        _ENGINE_COOLDOWN_UNTIL.pop(engine, None)


def _system_ram_gib() -> float:
    try:
        with open("/proc/meminfo", encoding="utf-8") as fh:
            for line in fh:
                if line.startswith("MemTotal:"):
                    kb = int(line.split()[1])
                    return kb / (1024.0 * 1024.0)
    except Exception:  # noqa: BLE001
        pass
    return 0.0


def resolve_auto_engines() -> tuple[str, str | None]:
    """Return `(primary, secondary)` concrete engines for `auto` Recommended Hybrid mode.

    Prefers the fastest already-cached healthy engine as primary and pairs it with
    the highest-accuracy already-cached healthy secondary engine (zero surprise
    downloads). Falls back to `moonshine_v2` if nothing is cached yet.
    """
    cached_primaries = [e for e in _AUTO_PRIMARY_ORDER if engine_cached(e) and not _engine_tripped(e)]
    if not cached_primaries:
        cached_primaries = [e for e in _AUTO_PRIMARY_ORDER if engine_cached(e)]
    primary = cached_primaries[0] if cached_primaries else "moonshine_v2"
    secondary = next(
        (e for e in _AUTO_FALLBACK_ORDER if e != primary and engine_cached(e) and not _engine_tripped(e)),
        None,
    )
    if secondary is None:
        secondary = next((e for e in _AUTO_FALLBACK_ORDER if e != primary and engine_cached(e)), None)
    return primary, secondary


def _resolve_concrete_engine(engine: str | None = None) -> str:
    choice = normalize_engine_name(engine if engine is not None else active_engine())
    if choice in ("auto", "hex_local", "tinyasr"):
        return resolve_auto_engines()[0]
    return choice


def models_ready(engine: str | None = None) -> bool:
    choice = normalize_engine_name(engine if engine is not None else active_engine())
    if choice == "hex_local":
        from . import hex_local
        if _nonempty_file(silero_path()) and hex_local.is_api_running(timeout_s=0.3):
            return True
    if choice == "tinyasr":
        from . import tinyasr_local
        if _nonempty_file(silero_path()) and tinyasr_local.is_cached():
            return True
    concrete = _resolve_concrete_engine(engine)
    return _nonempty_file(silero_path()) and engine_cached(concrete)


def _download_file(url: str, dest: Path, label: str) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    tmp = dest.with_suffix(dest.suffix + ".part")
    _log(f"[stt] downloading {label} -> {dest}")
    t0 = time.perf_counter()
    with httpx.Client(follow_redirects=True, timeout=httpx.Timeout(60.0, read=120.0)) as client:
        with client.stream("GET", url) as resp:
            resp.raise_for_status()
            total = int(resp.headers.get("content-length", "0") or "0")
            done = 0
            last_pct = -10
            with tmp.open("wb") as fh:
                for chunk in resp.iter_bytes(chunk_size=1 << 20):
                    fh.write(chunk)
                    done += len(chunk)
                    if total > 0:
                        pct = int(done * 100 / total)
                        if pct >= last_pct + 20:
                            last_pct = pct
                            _log(f"[stt] {label}: {pct}% ({done // (1 << 20)}/{total // (1 << 20)} MiB)")
    tmp.replace(dest)
    _log(f"[stt] downloaded {label} in {time.perf_counter() - t0:.1f}s")


def ensure_models(engine: str | None = None) -> tuple[Path, Path]:
    """Ensure `silero_vad.onnx` and the selected STT engine's files are cached locally
    in `~/.cache/freedive/models/`. Returns `(silero_path, engine_dir)`."""
    concrete = _resolve_concrete_engine(engine)
    spec = ENGINE_SPECS[concrete]
    dir_name = str(spec["dir"])
    url = str(spec["url"])
    req_files = spec["files"]
    assert isinstance(req_files, tuple)
    edir = models_root() / dir_name
    if _nonempty_file(silero_path()) and all(_nonempty_file(edir / f) for f in req_files):
        return silero_path(), edir
    with _DOWNLOAD_LOCK:
        root = models_root()
        root.mkdir(parents=True, exist_ok=True)
        vad_file = silero_path()
        if not _nonempty_file(vad_file):
            _download_file(SILERO_URL, vad_file, "silero_vad.onnx")

        if not all(_nonempty_file(edir / f) for f in req_files):
            archive = root / f"{dir_name}.tar.bz2"
            try:
                _download_file(url, archive, f"{dir_name}.tar.bz2")
                _log(f"[stt] extracting {dir_name}...")
                with tempfile.TemporaryDirectory(dir=root) as tmpdir:
                    with tarfile.open(archive, "r:bz2") as tf:
                        for member in tf.getmembers():
                            base = Path(member.name).name
                            if base in req_files and member.isfile():
                                src = tf.extractfile(member)
                                if src is not None:
                                    out_f = Path(tmpdir) / base
                                    with out_f.open("wb") as dst:
                                        shutil.copyfileobj(src, dst)
                    edir.mkdir(parents=True, exist_ok=True)
                    for f in req_files:
                        src_f = Path(tmpdir) / f
                        if not src_f.is_file():
                            raise RuntimeError(f"missing {f} in {dir_name} archive")
                        src_f.replace(edir / f)
            finally:
                archive.unlink(missing_ok=True)
            _log(f"[stt] ready: {edir}")
        return vad_file, edir


def _build_recognizer(concrete: str, edir: Path):
    import sherpa_onnx

    spec = ENGINE_SPECS[concrete]
    kind = spec["kind"]
    # Keep decoding_method="greedy_search" across all engines (sherpa-onnx #3267).
    if kind == "moonshine_v2":
        return sherpa_onnx.OfflineRecognizer.from_moonshine_v2(
            encoder=str(edir / "encoder_model.ort"),
            decoder=str(edir / "decoder_model_merged.ort"),
            tokens=str(edir / "tokens.txt"),
            num_threads=NUM_THREADS,
            decoding_method="greedy_search",
            provider="cpu",
        )
    if kind == "sensevoice":
        return sherpa_onnx.OfflineRecognizer.from_sense_voice(
            model=str(edir / "model.int8.onnx"),
            tokens=str(edir / "tokens.txt"),
            num_threads=NUM_THREADS,
            sample_rate=SAMPLE_RATE,
            feature_dim=80,
            decoding_method="greedy_search",
            language="en",
            use_itn=True,
            provider="cpu",
        )
    if kind == "whisper":
        return sherpa_onnx.OfflineRecognizer.from_whisper(
            encoder=str(edir / "small.en-encoder.int8.onnx"),
            decoder=str(edir / "small.en-decoder.int8.onnx"),
            tokens=str(edir / "small.en-tokens.txt"),
            language="en",
            task="transcribe",
            num_threads=NUM_THREADS,
            decoding_method="greedy_search",
            provider="cpu",
        )
    return sherpa_onnx.OfflineRecognizer.from_transducer(
        encoder=str(edir / "encoder.int8.onnx"),
        decoder=str(edir / "decoder.int8.onnx"),
        joiner=str(edir / "joiner.int8.onnx"),
        tokens=str(edir / "tokens.txt"),
        num_threads=NUM_THREADS,
        sample_rate=SAMPLE_RATE,
        feature_dim=80,
        decoding_method="greedy_search",
        model_type="nemo_transducer",
        provider="cpu",
    )


def get_recognizer(engine: str | None = None):
    """Return the shared sherpa-onnx recognizer for `engine` (greedy_search, 4 threads)."""
    global _RECOGNIZER
    concrete = _resolve_concrete_engine(engine)
    with _RECOGNIZER_LOCK:
        if concrete in _RECOGNIZERS:
            _RECOGNIZERS.move_to_end(concrete)
            rec = _RECOGNIZERS[concrete]
            _RECOGNIZER = rec
            return rec
        eng_lock = _ENGINE_LOAD_LOCKS.setdefault(concrete, threading.Lock())
    with eng_lock:
        with _RECOGNIZER_LOCK:
            if concrete in _RECOGNIZERS:
                _RECOGNIZERS.move_to_end(concrete)
                rec = _RECOGNIZERS[concrete]
                _RECOGNIZER = rec
                return rec
        _, edir = ensure_models(concrete)
        t0 = time.perf_counter()
        rec = _build_recognizer(concrete, edir)
        with _RECOGNIZER_LOCK:
            _RECOGNIZERS[concrete] = rec
            _RECOGNIZERS.move_to_end(concrete)
            while len(_RECOGNIZERS) > _MAX_LOADED_RECOGNIZERS:
                _RECOGNIZERS.popitem(last=False)
            _RECOGNIZER = rec
        _log(f"[stt] loaded {concrete} ({ENGINE_SPECS[concrete]['dir']}) in {round((time.perf_counter() - t0) * 1000)}ms")
        return rec


def warmup_async() -> None:
    """Warm/load the active STT recognizer on a background daemon thread (idempotent)."""
    concrete = _resolve_concrete_engine()
    with _RECOGNIZER_LOCK:
        if concrete in _RECOGNIZERS or concrete in _WARMUP_STARTED:
            return
        _WARMUP_STARTED.add(concrete)

    def _run() -> None:
        try:
            get_recognizer(concrete)
        except Exception as exc:
            with _RECOGNIZER_LOCK:
                _WARMUP_STARTED.discard(concrete)
            _log(f"[stt] warmup error: {type(exc).__name__}: {exc}")

    threading.Thread(target=_run, name="freedive-stt-warmup", daemon=True).start()


def _build_ready_chime_wav(sample_rate: int = SAMPLE_RATE) -> bytes:
    """Generate a gentle 2-note ascending chime (C5 -> G5, ~180 ms) as 16 kHz mono WAV."""
    global _CHIME_WAV
    if _CHIME_WAV is not None and sample_rate == SAMPLE_RATE:
        return _CHIME_WAV
    notes = ((523.25, 0.085), (783.99, 0.095))
    amp = 0.12
    pcm = array.array("h")
    for freq, dur_s in notes:
        n = int(sample_rate * dur_s)
        fade_in = max(1, int(sample_rate * 0.008))
        fade_out = max(1, int(sample_rate * 0.025))
        omega = 2.0 * math.pi * freq / sample_rate
        for i in range(n):
            if i < fade_in:
                env = i / fade_in
            elif i >= n - fade_out:
                env = (n - 1 - i) / fade_out
            else:
                env = 1.0
            sample = amp * env * math.sin(omega * i)
            pcm.append(max(-32768, min(32767, int(round(sample * 32767.0)))))
    buf = io.BytesIO()
    with wave.open(buf, "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(sample_rate)
        wf.writeframes(pcm.tobytes())
    data = buf.getvalue()
    if sample_rate == SAMPLE_RATE:
        _CHIME_WAV = data
    return data


def play_ready_chime() -> None:
    """Play a gentle non-blocking ready chime via `pw-play -` (or `paplay`/`aplay` fallback)."""
    cmds: list[list[str]] = []
    if p := shutil.which("pw-play"):
        cmds.append([p, "-"])
    if p := shutil.which("paplay"):
        cmds.append([p, "-"])
    if p := shutil.which("aplay"):
        cmds.append([p, "-q", "-"])
    if not cmds:
        return

    def _play() -> None:
        try:
            data = _build_ready_chime_wav()
            for cmd in cmds:
                try:
                    res = subprocess.run(
                        cmd,
                        input=data,
                        stdout=subprocess.DEVNULL,
                        stderr=subprocess.DEVNULL,
                        timeout=3.0,
                        check=False,
                    )
                    if res.returncode == 0:
                        return
                except (OSError, subprocess.SubprocessError):
                    continue
        except Exception:
            pass

    threading.Thread(target=_play, name="freedive-ready-chime", daemon=True).start()


def make_vad(
    threshold: float = DEFAULT_VAD_THRESHOLD,
    min_silence_duration: float = DEFAULT_MIN_SILENCE_S,
    min_speech_duration: float = DEFAULT_MIN_SPEECH_S,
    max_speech_duration: float = DEFAULT_MAX_SPEECH_S,
):
    import sherpa_onnx

    vad_file, _ = ensure_models()
    cfg = sherpa_onnx.VadModelConfig()
    cfg.silero_vad.model = str(vad_file)
    cfg.silero_vad.threshold = float(threshold)
    cfg.silero_vad.min_silence_duration = float(min_silence_duration)
    cfg.silero_vad.min_speech_duration = float(min_speech_duration)
    cfg.silero_vad.max_speech_duration = float(max_speech_duration)
    cfg.silero_vad.window_size = WINDOW_SAMPLES
    cfg.sample_rate = SAMPLE_RATE
    cfg.num_threads = 1
    cfg.provider = "cpu"
    return sherpa_onnx.VoiceActivityDetector(cfg, buffer_size_in_seconds=BUFFER_SIZE_S)


def pcm16_to_floats(pcm: bytes):
    n = len(pcm) - (len(pcm) % 2)
    if n <= 0:
        return _np.empty(0, dtype=_np.float32) if _np is not None else []
    if _np is not None:
        return _np.frombuffer(pcm[:n], dtype="<i2").astype(_np.float32) * _np.float32(1.0 / 32768.0)
    arr = array.array("h")
    arr.frombytes(pcm[:n])
    return [s / 32768.0 for s in arr]


def resample_16k(pcm: bytes, rate: int) -> bytes:
    if rate == SAMPLE_RATE or not pcm:
        return pcm
    from .sources import resample

    return resample(pcm, rate, SAMPLE_RATE)


def _drain_stderr(stream) -> None:
    try:
        while stream.read(4096):
            pass
    except Exception:
        pass
    finally:
        try:
            stream.close()
        except Exception:
            pass


_NOISE_TAG_RE = re.compile(
    r"(?:\[(?:blank_audio|music|applause|silence|noise|laughter|coughing?)\]"
    r"|\((?:music|applause|silence|noise|laughter|coughing?|blank_audio)\))",
    re.I,
)
_FILLER_LEAD_RE = re.compile(
    r"^(?:(?:um+|uh+|er+m?|ah+|hmm+|you know|i mean)\b[,\s]*)+(?=[A-Za-z0-9])",
    re.I,
)
_FILLER_MID_RE = re.compile(
    r"(?:,\s*|\s+)(?:um+|uh+|er+m?|ah+|hmm+)(?=[,\s]|$)",
    re.I,
)
_STUTTER_RE = re.compile(r"\b([A-Za-z]{2,})(?:\s+\1)+\b", re.I)
_MULTI_SPACE_RE = re.compile(r"\s{2,}")


def stt_cleanup_enabled() -> bool:
    val = os.environ.get("FREEDIVE_STT_CLEANUP", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def clean_transcript(text: str) -> str:
    """Remove non-speech noise tags, conversational fillers, and accidental word stutters."""
    cleaned = _NOISE_TAG_RE.sub(" ", text or "")
    cleaned = _MULTI_SPACE_RE.sub(" ", cleaned).strip()
    if not cleaned or not stt_cleanup_enabled():
        return cleaned
    out = _FILLER_LEAD_RE.sub("", cleaned)
    out = _FILLER_MID_RE.sub(" ", out)
    out = _STUTTER_RE.sub(r"\1", out)
    out = re.sub(r"\s+([,.!?;:])", r"\1", out)
    out = _MULTI_SPACE_RE.sub(" ", out).strip(" ,")
    return out or cleaned


def parse_custom_vocab(raw: str | None = None) -> dict[str, str]:
    """Parse `FREEDIVE_STT_VOCAB` (`src=dst`, `src->dst`, or plain preferred-casing terms)."""
    spec = raw if raw is not None else os.environ.get("FREEDIVE_STT_VOCAB", "")
    out: dict[str, str] = {}
    for entry in re.split(r"[,\n;]+", spec or ""):
        item = entry.strip()
        if not item:
            continue
        if "->" in item:
            src, dst = item.split("->", 1)
        elif "=" in item:
            src, dst = item.split("=", 1)
        else:
            src, dst = item, item
        src_k = src.strip().lower()
        dst_v = dst.strip()
        if src_k and dst_v:
            out[src_k] = dst_v
    return out


def apply_aliases(text: str, aliases: dict[str, str] | None = None) -> str:
    """Apply case-insensitive whole-word/phrase corrections and custom vocabulary."""
    if not text:
        return text
    merged = dict(DEFAULT_STT_ALIASES)
    merged.update(parse_custom_vocab())
    if aliases:
        for k, v in aliases.items():
            if isinstance(k, str) and isinstance(v, str) and k.strip():
                merged[k.strip().lower()] = v.strip()
    out = text
    # Longest phrases first so multi-word aliases ("sky dive") match before single words.
    for src in sorted(merged.keys(), key=len, reverse=True):
        dst = merged[src]
        out = re.sub(rf"(?i)\b{re.escape(src)}\b", lambda _m, d=dst: d, out)
    return out


def _hp_alpha(sample_rate: int = SAMPLE_RATE, cutoff_hz: float = 80.0) -> float:
    return 1.0 / (1.0 + (2.0 * math.pi * cutoff_hz) / sample_rate)


def highpass_filter(
    samples: list[float],
    sample_rate: int = SAMPLE_RATE,
    cutoff_hz: float = 80.0,
) -> list[float]:
    """First-order high-pass filter (default 80 Hz) to remove DC offset, fan hum, and desk pops."""
    if samples is None or len(samples) == 0 or cutoff_hz <= 0.0 or sample_rate <= 0:
        return samples
    alpha = _hp_alpha(sample_rate, cutoff_hz)
    out = [0.0] * len(samples)
    prev_x = samples[0]
    prev_y = 0.0
    for i, x in enumerate(samples):
        y = alpha * (prev_y + x - prev_x)
        out[i] = y
        prev_x = x
        prev_y = y
    return out


def _soft_clip(x: float, ceiling: float = 0.85) -> float:
    ax = abs(x)
    if ax <= ceiling:
        return x
    knee = max(1e-6, 1.0 - ceiling)
    y = ceiling + knee * math.tanh((ax - ceiling) / knee)
    return y if x > 0.0 else -y


def _declip_samples(samples: list[float], threshold: float = 0.985, max_run: int = 16) -> list[float]:
    """Smooth short hard-clipped flat-top runs so high-pass filtering does not ring on hot mics."""
    n = len(samples)
    if n < 3:
        return samples
    out = list(samples)
    i = 0
    while i < n:
        if abs(out[i]) < threshold:
            i += 1
            continue
        start = i
        sign = 1.0 if out[i] >= 0.0 else -1.0
        while i < n and abs(out[i]) >= threshold and (out[i] >= 0.0) == (sign > 0.0):
            i += 1
        run_len = i - start
        if run_len > max_run:
            continue
        left = out[start - 1] if start > 0 else sign * threshold
        right = out[i] if i < n else sign * threshold
        headroom = max(0.0, 1.0 - max(abs(left), abs(right)))
        arch = min(0.08, 0.015 * run_len, headroom)
        for k in range(run_len):
            t = (k + 1) / (run_len + 1)
            base = left + (right - left) * t
            out[start + k] = max(-1.0, min(1.0, base + sign * arch * math.sin(math.pi * t)))
    return out


def normalize_audio(
    samples,
    *,
    target_rms: float = 0.12,
    peak_ceiling: float = 0.85,
    max_gain: float = 12.0,
    min_rms: float = 0.008,
    already_filtered: bool = False,
):
    """De-clip hot mic peaks, high-pass filter (unless already filtered), and RMS-normalize speech."""
    if samples is None or len(samples) == 0:
        return samples
    if _np is not None:
        arr = _np.asarray(samples, dtype=_np.float32)
        if int(_np.count_nonzero(_np.abs(arr) >= 0.985)) >= 4:
            arr = _np.asarray(_declip_samples(arr.tolist()), dtype=_np.float32)
        if not already_filtered:
            arr = _np.asarray(highpass_filter(arr.tolist()), dtype=_np.float32)
        rms = float(_np.sqrt(_np.mean(arr * arr)))
        abs_arr = _np.abs(arr)
        peak = float(_np.max(abs_arr))
        if rms < min_rms or peak <= 0.0:
            return arr
        gain = min(max_gain, target_rms / rms)
        k = min(arr.size - 1, int(0.99 * (arr.size - 1)))
        p99 = float(_np.partition(abs_arr, k)[k])
        ref_peak = p99 if p99 > 0.0 else peak
        if ref_peak * gain > peak_ceiling:
            gain = peak_ceiling / ref_peak
        scaled = arr * _np.float32(gain)
        abs_s = _np.abs(scaled)
        over = abs_s > peak_ceiling
        if _np.any(over):
            knee = max(1e-6, 1.0 - peak_ceiling)
            scaled[over] = _np.copysign(
                peak_ceiling + knee * _np.tanh((abs_s[over] - peak_ceiling) / knee),
                scaled[over],
            )
        return scaled
    work = samples
    # Always check for cross-chunk clipped flat-tops even when high-pass was already applied.
    clipped_count = sum(1 for x in work if abs(x) >= 0.985)
    if clipped_count >= 4:
        work = _declip_samples(work)
    filtered = work if already_filtered else highpass_filter(work)
    n = len(filtered)
    sum_sq = 0.0
    abs_vals = [0.0] * n
    for i, x in enumerate(filtered):
        sum_sq += x * x
        abs_vals[i] = abs(x)
    rms = math.sqrt(sum_sq / n)
    abs_vals.sort()
    peak = abs_vals[-1]
    # Leave silence and very quiet background noise untouched.
    if rms < min_rms or peak <= 0.0:
        return filtered
    gain = min(max_gain, target_rms / rms)
    p99 = abs_vals[min(n - 1, int(0.99 * (n - 1)))]
    ref_peak = p99 if p99 > 0.0 else peak
    if ref_peak * gain > peak_ceiling:
        gain = peak_ceiling / ref_peak
    return [_soft_clip(x * gain, peak_ceiling) for x in filtered]


def pad_silence(
    samples,
    lead_samples: int = LEADING_PAD_SAMPLES,
    trail_samples: int = TRAILING_PAD_SAMPLES,
):
    """Pad leading and trailing silence so start/end syllables are not clipped by TDT decoding."""
    if samples is None or len(samples) == 0:
        return samples
    lead_n = max(0, lead_samples)
    trail_n = max(0, trail_samples)
    if _np is not None:
        return _np.pad(_np.asarray(samples, dtype=_np.float32), (lead_n, trail_n), mode="constant")
    lead = [0.0] * lead_n
    trail = [0.0] * trail_n
    return lead + samples + trail


def inspect_audio(samples: list[float], sample_rate: int = SAMPLE_RATE) -> dict[str, float | int]:
    """Return duration, peak, RMS, clipping count, and simple 180-320 ms lag autocorrelation."""
    n = len(samples)
    if n == 0:
        return {"duration_s": 0.0, "peak": 0.0, "rms": 0.0, "clipped": 0, "repeat_corr": 0.0}
    peak = max(abs(x) for x in samples)
    sum_sq = sum(x * x for x in samples)
    rms = math.sqrt(sum_sq / n)
    clipped = sum(1 for x in samples if abs(x) >= 0.999)
    best_corr = 0.0
    if sum_sq > 1e-6 and n > sample_rate // 2:
        span = min(n, sample_rate)
        for lag_ms in range(180, 321, 16):
            lag = lag_ms * sample_rate // 1000
            if lag >= span:
                break
            limit = span - lag
            num = sum(samples[i] * samples[i + lag] for i in range(limit))
            d1 = sum(samples[i] * samples[i] for i in range(limit))
            d2 = sum(samples[i + lag] * samples[i + lag] for i in range(limit))
            denom = math.sqrt(d1 * d2)
            if denom > 1e-6:
                best_corr = max(best_corr, num / denom)
    return {
        "duration_s": round(n / sample_rate, 3),
        "peak": round(peak, 4),
        "rms": round(rms, 4),
        "clipped": clipped,
        "repeat_corr": round(best_corr, 3),
    }


def save_debug_wav(
    samples: list[float],
    path: Path = CACHE_DEBUG_WAV_PATH,
    sample_rate: int = SAMPLE_RATE,
) -> dict[str, float | int]:
    """Save float32 samples (-1..1) as a private 0600 16 kHz mono int16 WAV."""
    pcm = array.array("h", (max(-32768, min(32767, int(round(x * 32768.0)))) for x in samples))
    raw_bytes = pcm.tobytes()
    target = path if path != DEBUG_WAV_PATH else CACHE_DEBUG_WAV_PATH
    try:
        target.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        os.chmod(target.parent, 0o700)
        with tempfile.NamedTemporaryFile(dir=target.parent, delete=False) as tmp:
            tmp_name = tmp.name
            os.chmod(tmp_name, 0o600)
            with wave.open(tmp, "wb") as wf:
                wf.setnchannels(1)
                wf.setsampwidth(2)
                wf.setframerate(sample_rate)
                wf.writeframes(raw_bytes)
        os.replace(tmp_name, target)
    except OSError:
        pass
    return inspect_audio(samples, sample_rate)


_WORD_RE = re.compile(r"[A-Za-z0-9']+")


def _has_repetition_loop(words: list[str]) -> bool:
    if len(words) < 4:
        return False
    run = 1
    for i in range(1, len(words)):
        if words[i].lower() == words[i - 1].lower():
            run += 1
            if run >= 4:
                return True
        else:
            run = 1
    return False


_AMBIGUOUS_COMMAND_RE = re.compile(
    r"\b(workstation|workspace|work\s+space|sky\s*dive|free\s*dive|neary|neery|nearly)\b",
    re.I,
)


def _needs_auto_fallback(text: str, duration_s: float) -> bool:
    """Decide whether an Auto-Hybrid primary transcript looks suspicious and warrants fallback."""
    cleaned = (text or "").strip()
    if not cleaned:
        return duration_s >= 0.35
    if "\ufffd" in cleaned:
        return True
    non_ascii = sum(1 for c in cleaned if ord(c) > 127)
    if non_ascii > max(2, len(cleaned) // 3):
        return True
    words = _WORD_RE.findall(cleaned)
    if not words:
        return True
    if len(cleaned) <= 2 and duration_s >= 0.6:
        return True
    if duration_s >= 3.5 and len(words) < 2:
        return True
    if _has_repetition_loop(words):
        return True
    return False


def _should_verify_with_high_accuracy(primary: str, fallback: str | None, text: str, duration_s: float) -> bool:
    """Verify fast-engine output with a cached high-accuracy engine on longer or ambiguous commands."""
    if not fallback or fallback == primary:
        return False
    if _needs_auto_fallback(text, duration_s):
        return True
    if primary not in _HIGH_ACCURACY_ENGINES and fallback in _HIGH_ACCURACY_ENGINES:
        if duration_s >= 2.0:
            return True
        if _AMBIGUOUS_COMMAND_RE.search(text or ""):
            return True
    return False


def _score_transcript(text: str, duration_s: float, *, high_accuracy: bool = False) -> float:
    """Heuristic quality score for picking between primary and fallback transcripts in Auto mode."""
    cleaned = (text or "").strip()
    if not cleaned:
        return -10.0
    words = _WORD_RE.findall(cleaned)
    if not words:
        return -5.0
    max_plausible_words = max(3.0, duration_s * 5.0)
    score = min(float(len(words)), max_plausible_words)
    if high_accuracy:
        score += 0.75
    if len(cleaned) <= 2 and duration_s >= 0.6:
        score -= 3.0
    if _has_repetition_loop(words):
        score -= 6.0
    if "\ufffd" in cleaned:
        score -= 5.0
    non_ascii = sum(1 for c in cleaned if ord(c) > 127)
    if non_ascii > max(2, len(cleaned) // 3):
        score -= 4.0
    return score


def _decode_with_engine(engine_name: str, padded: list[float]) -> tuple[str, int]:
    rec = get_recognizer(engine_name)
    t0 = time.perf_counter()
    stream = rec.create_stream()
    stream.accept_waveform(SAMPLE_RATE, padded)
    rec.decode_stream(stream)
    raw = (stream.result.text or "").strip()
    stt_ms = round((time.perf_counter() - t0) * 1000)
    return raw, stt_ms


def _safe_decode(engine_name: str, padded: list[float]) -> tuple[str | None, int]:
    try:
        raw, ms = _decode_with_engine(engine_name, padded)
        _record_engine_success(engine_name)
        return raw, ms
    except Exception as exc:  # noqa: BLE001
        _record_engine_failure(engine_name)
        _log(f"[stt] {engine_name} decode failed: {type(exc).__name__}: {exc}")
        return None, 0


def _transcribe_auto(padded: list[float], dur_s: float) -> tuple[str, int]:
    primary, fallback = resolve_auto_engines()
    raw_opt, stt_ms = _safe_decode(primary, padded)
    if raw_opt is None:
        # Primary failed — walk remaining cached engines so we never drop an utterance.
        candidates = [fallback] if fallback and fallback != primary else []
        for eng in _AUTO_FALLBACK_ORDER:
            if eng != primary and eng not in candidates and engine_cached(eng):
                candidates.append(eng)
        for cand in candidates:
            fb_opt, fb_ms = _safe_decode(cand, padded)
            stt_ms += fb_ms
            if fb_opt is not None:
                _log(f"[stt:auto] error-fallback {primary} -> {cand} ({fb_ms}ms)")
                return fb_opt, stt_ms
        return "", stt_ms
    raw = raw_opt
    if fallback and fallback != primary and _should_verify_with_high_accuracy(primary, fallback, raw, dur_s):
        fb_opt, fb_ms = _safe_decode(fallback, padded)
        stt_ms += fb_ms
        if fb_opt is not None:
            fb_score = _score_transcript(fb_opt, dur_s, high_accuracy=fallback in _HIGH_ACCURACY_ENGINES)
            prim_score = _score_transcript(raw, dur_s, high_accuracy=primary in _HIGH_ACCURACY_ENGINES)
            if fb_score >= prim_score:
                _log(f"[stt:auto] fallback {primary} -> {fallback} ({fb_ms}ms)")
                raw = fb_opt
    return raw, stt_ms


def transcribe_samples(
    samples: list[float],
    aliases: dict[str, str] | None = None,
    *,
    debug_save_audio: bool = False,
    already_filtered: bool = False,
    engine: str | None = None,
) -> tuple[str, int]:
    """Run the selected CPU STT engine (or Auto Hybrid / Hex sidecar) synchronously."""
    if samples is None or len(samples) == 0:
        return "", 0
    if not isinstance(samples, list) and not (_np is not None and isinstance(samples, _np.ndarray)):
        samples = list(samples)
    if debug_save_audio:
        stats = save_debug_wav(samples, DEBUG_WAV_PATH, SAMPLE_RATE)
        _log(
            f"[stt:debug] saved {DEBUG_WAV_PATH} dur={stats['duration_s']}s "
            f"peak={stats['peak']} rms={stats['rms']} clipped={stats['clipped']} "
            f"repeat_corr={stats['repeat_corr']}"
        )
    cleaned = (
        normalize_audio(samples, already_filtered=already_filtered)
        if os.getenv("FREEDIVE_NORMALIZE") != "0"
        else samples
    )
    padded = pad_silence(cleaned, LEADING_PAD_SAMPLES, TRAILING_PAD_SAMPLES)
    dur_s = len(samples) / SAMPLE_RATE
    selected = normalize_engine_name(engine) if engine is not None else active_engine()
    raw = ""
    stt_ms = 0
    if selected == "hex_local":
        from . import hex_local
        try:
            hex_samples = padded.tolist() if (_np is not None and isinstance(padded, _np.ndarray)) else padded
            raw, stt_ms = hex_local.transcribe_samples(hex_samples, sample_rate=SAMPLE_RATE)
            if not raw and dur_s >= 0.35:
                _log("[stt:hex] empty transcript -> falling back to auto")
                raw, fb_ms = _transcribe_auto(padded, dur_s)
                stt_ms += fb_ms
        except Exception as exc:  # noqa: BLE001
            _log(f"[stt:hex] unavailable ({exc}) -> falling back to auto")
            raw, stt_ms = _transcribe_auto(padded, dur_s)
    elif selected == "tinyasr":
        from . import tinyasr_local
        try:
            raw, stt_ms = tinyasr_local.transcribe_samples(padded, sample_rate=SAMPLE_RATE)
            if not raw and dur_s >= 0.35:
                _log("[stt:tinyasr] empty transcript -> falling back to auto")
                raw, fb_ms = _transcribe_auto(padded, dur_s)
                stt_ms += fb_ms
        except Exception as exc:  # noqa: BLE001
            _log(f"[stt:tinyasr] unavailable ({exc}) -> falling back to auto")
            raw, stt_ms = _transcribe_auto(padded, dur_s)
    elif selected == "auto":
        raw, stt_ms = _transcribe_auto(padded, dur_s)
    else:
        raw_opt, stt_ms = _safe_decode(selected, padded)
        if raw_opt is None:
            _log(f"[stt:{selected}] failed -> falling back to auto")
            raw, fb_ms = _transcribe_auto(padded, dur_s)
            stt_ms += fb_ms
        else:
            raw = raw_opt
    return apply_aliases(clean_transcript(raw), aliases), stt_ms


class SherpaParakeetSTT:
    """Freefall `STT` protocol implementation for `parakeet:v2` (Silero VAD + Parakeet v2)."""

    def __init__(
        self,
        vad_threshold: float = DEFAULT_VAD_THRESHOLD,
        aliases: dict[str, str] | None = None,
        run_vad: bool = False,
    ):
        self.name = "parakeet:v2"
        self.vad_threshold = float(vad_threshold)
        self.aliases = aliases or {}
        self.run_vad = bool(run_vad)
        self.last_ms = 0.0
        self.last_vad_ms = 0.0
        self._vad = None

    @property
    def key_missing(self) -> bool:
        return False

    def _run_sync(self, pcm: bytes, rate: int) -> str:
        pcm16 = resample_16k(pcm, rate)
        samples = pcm16_to_floats(pcm16)
        if len(samples) == 0:
            self.last_vad_ms = 0.0
            self.last_ms = 0.0
            return ""
        if not self.run_vad:
            self.last_vad_ms = 0.0
            text, stt_ms = transcribe_samples(samples, self.aliases)
            self.last_ms = float(stt_ms)
            return text
        t_vad = time.perf_counter()
        if self._vad is None:
            self._vad = make_vad(threshold=self.vad_threshold)
        else:
            self._vad.reset()
        vad = self._vad
        speech_samples: list[float] = []
        for i in range(0, len(samples), WINDOW_SAMPLES):
            chunk = samples[i : i + WINDOW_SAMPLES]
            if len(chunk) < WINDOW_SAMPLES:
                if _np is not None and isinstance(chunk, _np.ndarray):
                    chunk = _np.pad(chunk, (0, WINDOW_SAMPLES - len(chunk)), mode="constant")
                else:
                    chunk = chunk + [0.0] * (WINDOW_SAMPLES - len(chunk))
            vad.accept_waveform(chunk)
            while not vad.empty():
                speech_samples.extend(vad.front.samples)
                vad.pop()
        vad.flush()
        while not vad.empty():
            speech_samples.extend(vad.front.samples)
            vad.pop()
        self.last_vad_ms = round((time.perf_counter() - t_vad) * 1000, 1)
        if not speech_samples:
            self.last_ms = 0.0
            return ""
        text, stt_ms = transcribe_samples(speech_samples, self.aliases)
        self.last_ms = float(stt_ms)
        return text

    async def transcribe(self, pcm: bytes, rate: int) -> str:
        loop = asyncio.get_running_loop()
        return await loop.run_in_executor(_WORKER_POOL, self._run_sync, pcm, rate)


class SherpaMicPipeline:
    """Continuous 16 kHz `pw-record` -> Silero VAD -> worker-thread Parakeet v2 pipeline.

    Supports both hands-free VAD mode and `SIGUSR1` push-to-talk toggling.
    """

    def __init__(
        self,
        *,
        vad_threshold: float = DEFAULT_VAD_THRESHOLD,
        aliases: dict[str, str] | None = None,
        debug_save_audio: bool | None = None,
        on_speech_start: Callable[[], None] | None = None,
        on_recording: Callable[[], None] | None = None,
        on_transcribing: Callable[[], None] | None = None,
        on_transcript: Callable[[str, int, int], None] | None = None,
        on_ready: Callable[[], None] | None = None,
    ):
        self.vad_threshold = float(vad_threshold)
        self.aliases = aliases or {}
        if debug_save_audio is None:
            debug_save_audio = os.environ.get("FREEDIVE_DEBUG_SAVE_AUDIO", "").strip().lower() in ("1", "true", "yes")
        self.debug_save_audio = bool(debug_save_audio)
        self.ptt_only = os.environ.get("FREEDIVE_PTT_ONLY") == "1"
        self.on_speech_start = on_speech_start
        self.on_recording = on_recording
        self.on_transcribing = on_transcribing
        self.on_transcript = on_transcript
        self.on_ready = on_ready
        self._stop = threading.Event()
        self._ptt_lock = threading.Lock()
        self._ptt_active = False
        self._ptt_locked = False
        self._ptt_last_start_at = 0.0
        self._ptt_start_len = 0
        self._ptt_buf: list[float] = []
        self._ptt_preroll: collections.deque[float] = collections.deque(maxlen=PTT_PREROLL_SAMPLES)
        self._ptt_pending: list[list[float]] = []
        self._ptt_vad_reset = False
        self._proc: subprocess.Popen[bytes] | None = None
        self._seg_queue: queue.Queue[tuple[list[float], int] | None] = queue.Queue(maxsize=4)
        self._reader_thread: threading.Thread | None = None
        self._worker_thread: threading.Thread | None = None
        self.backend = "pw-record"

    def toggle_ptt(self) -> bool:
        """Toggle push-to-talk recording on/off (rapid double-tap locks hands-free)."""
        now = time.monotonic()
        with self._ptt_lock:
            if self._ptt_active:
                # Rapid double-tap (within 450 ms of starting) locks PTT hands-free.
                if (
                    not self._ptt_locked
                    and (now - self._ptt_last_start_at) <= _PTT_DOUBLE_TAP_S
                    and (len(self._ptt_buf) - self._ptt_start_len) <= int(_PTT_DOUBLE_TAP_S * SAMPLE_RATE)
                ):
                    self._ptt_locked = True
                    _log("[voice] PTT locked hands-free (tap again to stop, Escape to cancel)")
                    return True
                self._ptt_active = False
                self._ptt_locked = False
                if self._ptt_buf:
                    self._ptt_pending.append(self._ptt_buf)
                    self._ptt_buf = []
                self._ptt_vad_reset = True
                active = False
            else:
                self._ptt_active = True
                self._ptt_locked = False
                self._ptt_last_start_at = now
                # Prepend 300 ms circular pre-roll so starting to speak right as PTT is pressed never clips.
                self._ptt_buf = list(self._ptt_preroll)
                self._ptt_start_len = len(self._ptt_buf)
                self._ptt_preroll.clear()
                self._ptt_vad_reset = True
                active = True
        if not active:
            _log("[voice] PTT stopped -> transcribing")
            return False
        _log("[voice] PTT recording started (send SIGUSR1 again to stop)")
        if self.on_recording:
            self.on_recording()
        return True

    def cancel_ptt(self) -> bool:
        """Discard the active PTT recording without transcribing (Escape-to-cancel)."""
        with self._ptt_lock:
            was_active = self._ptt_active
            self._ptt_active = False
            self._ptt_locked = False
            self._ptt_buf = []
            self._ptt_vad_reset = True
        if was_active:
            _log("[voice] PTT cancelled")
            if self.on_transcript:
                try:
                    self.on_transcript("", 0, 0)
                except Exception:  # noqa: BLE001
                    pass
        return was_active

    def _spawn_recorder(self) -> subprocess.Popen[bytes]:
        attempts = [
            (
                "pw-record",
                [
                    "pw-record",
                    "--raw",
                    "--latency",
                    "32ms",
                    "--rate",
                    str(SAMPLE_RATE),
                    "--channels",
                    "1",
                    "--format",
                    "s16",
                    "-",
                ],
            ),
            (
                "parecord",
                [
                    "parecord",
                    "--raw",
                    "--latency-msec=32",
                    f"--rate={SAMPLE_RATE}",
                    "--channels=1",
                    "--format=s16le",
                ],
            ),
            (
                "arecord",
                [
                    "arecord",
                    "-q",
                    "-t",
                    "raw",
                    "-f",
                    "S16_LE",
                    "-c",
                    "1",
                    "-r",
                    str(SAMPLE_RATE),
                    "-",
                ],
            ),
        ]
        device = (os.environ.get("FREEDIVE_DEVICE") or "").strip()
        if device:
            attempts[0][1][1:1] = [f"--target={device}"]
            attempts[1][1].append(f"--device={device}")
            attempts[2][1][1:1] = ["-D", device]
        else:
            from . import aec_local

            if aec_local.is_enabled():
                aec_src = aec_local.detect_aec_source()
                if aec_src:
                    attempts[0][1][1:1] = [f"--target={aec_src}"]
                    _log(f"[voice] using PipeWire AEC source: {aec_src}")
        last_err = ""
        for name, argv in attempts:
            try:
                proc = subprocess.Popen(
                    argv,
                    stdin=subprocess.DEVNULL,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    bufsize=0,
                )
            except OSError as exc:
                last_err = f"{name}: {exc}"
                continue
            time.sleep(0.1)
            rc = proc.poll()
            if rc is not None:
                err_text = ""
                if proc.stderr is not None:
                    try:
                        err_text = proc.stderr.read().decode("utf-8", errors="replace").strip()
                    except OSError:
                        pass
                    proc.stderr.close()
                if proc.stdout is not None:
                    proc.stdout.close()
                last_err = f"{name} exited ({rc}): {err_text}" if err_text else f"{name} exited ({rc})"
                _log(f"[voice] {last_err}")
                continue
            if proc.stderr is not None:
                threading.Thread(
                    target=_drain_stderr,
                    args=(proc.stderr,),
                    name=f"freedive-{name}-stderr",
                    daemon=True,
                ).start()
            self._proc = proc
            self.backend = name
            return proc
        raise RuntimeError(f"could not start mic recorder: {last_err}")

    def start(self) -> None:
        # Ensure models are on disk (instant when cached); load STT engine in _worker_loop
        # so pw-record starts immediately without blocking on CPU model load.
        ensure_models()
        self._spawn_recorder()
        self._worker_thread = threading.Thread(target=self._worker_loop, name="freedive-parakeet", daemon=True)
        self._reader_thread = threading.Thread(target=self._reader_loop, name="freedive-silero-vad", daemon=True)
        self._worker_thread.start()
        self._reader_thread.start()

    def _enqueue_segment(self, samples: list[float], vad_ms: int) -> None:
        if self.on_transcribing:
            self.on_transcribing()
        try:
            self._seg_queue.put_nowait((samples, vad_ms))
        except queue.Full:
            # Drop the oldest stale segment so the newest utterance wins.
            try:
                self._seg_queue.get_nowait()
            except queue.Empty:
                pass
            try:
                self._seg_queue.put_nowait((samples, vad_ms))
            except queue.Full:
                pass

    def _reader_loop(self) -> None:
        from . import tts_local, turn_local

        assert self._proc is not None and self._proc.stdout is not None
        stdout = self._proc.stdout
        vad = make_vad(threshold=self.vad_threshold)
        raw_buf = bytearray()
        in_speech = False
        vad_acc_ms = 0.0
        hp_alpha = _hp_alpha(SAMPLE_RATE, 80.0)
        hp_prev_x: float | None = None
        hp_prev_y = 0.0
        pending_turn_seg: list[float] | None = None
        pending_turn_deadline = 0.0
        echo_gate_enabled = os.getenv("FREEDIVE_ECHO_GATE", "1").strip().lower() not in ("0", "false", "no", "off")
        in_echo_gate = False
        reconnect_delays = (0.5, 1.0, 2.0, 2.0, 2.0)
        reconnect_attempts = 0

        meter = os.getenv("FREEDIVE_GUI") == "1"
        meter_at = 0.0
        while not self._stop.is_set():
            chunk = stdout.read(WINDOW_BYTES - len(raw_buf))
            if not chunk:
                if self._stop.is_set():
                    break
                if isinstance(self._proc, subprocess.Popen) and reconnect_attempts < len(reconnect_delays):
                    old_proc = self._proc
                    try:
                        if old_proc.stdout is not None:
                            old_proc.stdout.close()
                    except OSError:
                        pass
                    try:
                        old_proc.wait(timeout=1.0)
                    except Exception:  # noqa: BLE001
                        try:
                            old_proc.kill()
                            old_proc.wait(timeout=1.0)
                        except Exception:  # noqa: BLE001
                            pass
                    delay = reconnect_delays[reconnect_attempts]
                    reconnect_attempts += 1
                    _log(
                        f"[voice] Microphone disconnected; reconnecting in {delay:.1f}s "
                        f"({reconnect_attempts}/{len(reconnect_delays)})..."
                    )
                    if self._stop.wait(delay):
                        break
                    try:
                        proc = self._spawn_recorder()
                        assert proc.stdout is not None
                        stdout = proc.stdout
                        raw_buf.clear()
                        vad.reset()
                        hp_prev_x = None
                        hp_prev_y = 0.0
                        in_speech = False
                        _log(f"[voice] Microphone reconnected ({self.backend})")
                        continue
                    except Exception as exc:  # noqa: BLE001
                        _log(f"[voice] Microphone reconnect attempt failed: {exc}")
                        continue
                _log("error: Microphone disconnected. Check the PipeWire source and restart.")
                break
            reconnect_attempts = 0
            raw_buf.extend(chunk)
            if len(raw_buf) < WINDOW_BYTES:
                continue
            raw = bytes(raw_buf)
            raw_buf.clear()
            raw_samples = pcm16_to_floats(raw)
            if len(raw_samples) > 0:
                if _np is not None and isinstance(raw_samples, _np.ndarray):
                    raw_peak = float(_np.max(_np.abs(raw_samples)))
                    raw_list = raw_samples.tolist()
                else:
                    raw_peak = max(abs(x) for x in raw_samples)
                    raw_list = raw_samples
                if raw_peak >= 0.985:
                    raw_list = _declip_samples(raw_list)
            else:
                raw_list = []
            samples = [0.0] * len(raw_list)
            if raw_list:
                prev_x = raw_list[0] if hp_prev_x is None else hp_prev_x
                prev_y = hp_prev_y
                for i, x in enumerate(raw_list):
                    y = hp_alpha * (prev_y + x - prev_x)
                    samples[i] = y
                    prev_x = x
                    prev_y = y
                hp_prev_x = prev_x
                hp_prev_y = prev_y

            rms = math.sqrt(sum(x * x for x in samples) / WINDOW_SAMPLES) if samples else 0.0
            if meter and time.monotonic() >= meter_at:
                _log(f"[level] {min(1.0, rms**0.5 * 2.8):.3f}")
                meter_at = time.monotonic() + 0.08
            # Push-to-talk mode (toggled via SIGUSR1)
            pending_segs: list[list[float]] = []
            reset_vad = False
            ptt_active = False
            hit_limit = False
            with self._ptt_lock:
                if self._ptt_pending:
                    pending_segs = self._ptt_pending
                    self._ptt_pending = []
                if self._ptt_vad_reset:
                    reset_vad = True
                    self._ptt_vad_reset = False
                if self._ptt_active:
                    ptt_active = True
                    self._ptt_buf.extend(samples)
                    max_ptt_s = DEFAULT_MAX_SPEECH_S * (3.0 if self._ptt_locked else 1.0)
                    if len(self._ptt_buf) >= int(max_ptt_s * SAMPLE_RATE):
                        self._ptt_active = False
                        self._ptt_locked = False
                        pending_segs.append(self._ptt_buf)
                        self._ptt_buf = []
                        reset_vad = True
                        hit_limit = True
                else:
                    self._ptt_preroll.extend(samples)
            for seg in pending_segs:
                self._enqueue_segment(seg, 0)
            if reset_vad:
                vad.reset()
                hp_prev_x = None
                hp_prev_y = 0.0
                in_speech = False
                vad_acc_ms = 0.0
                pending_turn_seg = None
            if hit_limit:
                _log("[voice] PTT stopped at time limit")
                continue
            if ptt_active:
                continue

            if self.ptt_only:
                continue

            # Flush any Smart Turn held segment once its brief grace window expires.
            if pending_turn_seg is not None and time.monotonic() >= pending_turn_deadline:
                self._enqueue_segment(pending_turn_seg, round(vad_acc_ms))
                pending_turn_seg = None
                vad_acc_ms = 0.0

            # TTS echo-suppression gate: ignore speaker echo while Kokoro is talking
            # unless the user barges in loudly above _ECHO_GATE_RMS or is already mid-speech.
            if echo_gate_enabled and not in_speech and tts_local.recently_spoke(0.25) and rms < _ECHO_GATE_RMS:
                if not in_echo_gate:
                    vad.reset()
                    in_echo_gate = True
                continue
            in_echo_gate = False

            # Hands-free Silero VAD mode: feed exact 512-sample windows and pass
            # vad.front.samples directly to STT (sherpa-onnx's VoiceActivityDetector
            # already keeps its own internal pre-roll buffer).
            t0 = time.perf_counter()
            vad.accept_waveform(samples)
            vad_acc_ms += (time.perf_counter() - t0) * 1000.0
            if vad.is_speech_detected() and not in_speech:
                in_speech = True
                if self.on_speech_start:
                    self.on_speech_start()

            while not vad.empty():
                seg = list(vad.front.samples)
                vad.pop()
                if pending_turn_seg is not None:
                    seg = pending_turn_seg + seg
                    pending_turn_seg = None
                    self._enqueue_segment(seg, round(vad_acc_ms))
                elif turn_local.is_usable() and len(seg) < int(6.0 * SAMPLE_RATE):
                    done, _prob = turn_local.predict_turn_complete(seg)
                    if done:
                        self._enqueue_segment(seg, round(vad_acc_ms))
                    else:
                        pending_turn_seg = seg
                        pending_turn_deadline = time.monotonic() + 0.65
                else:
                    self._enqueue_segment(seg, round(vad_acc_ms))
                in_speech = False
                vad_acc_ms = 0.0

    def _prewarm_secondary_async(self) -> None:
        if active_engine() != "auto" or _system_ram_gib() < 8.0:
            return
        primary, secondary = resolve_auto_engines()
        if not secondary or secondary == primary or primary in _HIGH_ACCURACY_ENGINES:
            return
        with _RECOGNIZER_LOCK:
            if secondary in _RECOGNIZERS or secondary in _SECONDARY_WARMUP_STARTED:
                return
            _SECONDARY_WARMUP_STARTED.add(secondary)

        def _warm() -> None:
            try:
                get_recognizer(secondary)
                _log(f"[stt:auto] pre-warmed secondary engine {secondary}")
            except Exception as exc:  # noqa: BLE001
                with _RECOGNIZER_LOCK:
                    _SECONDARY_WARMUP_STARTED.discard(secondary)
                _log(f"[stt:auto] secondary pre-warm skipped ({secondary}): {exc}")

        threading.Thread(target=_warm, name="freedive-stt-prewarm2", daemon=True).start()

    def _worker_loop(self) -> None:
        try:
            get_recognizer()
        except Exception as exc:
            _log(f"[stt] recognizer load error: {type(exc).__name__}: {exc}")
            return
        if not self._stop.is_set():
            _log("[voice] FreeDive is Diving")
            if self.on_ready is not None:
                try:
                    self.on_ready()
                except Exception as exc:
                    _log(f"[voice] on_ready error: {type(exc).__name__}: {exc}")
            self._prewarm_secondary_async()
        while not self._stop.is_set():
            item = self._seg_queue.get()
            if item is None:
                return
            samples, vad_ms = item
            try:
                text, stt_ms = transcribe_samples(
                    samples,
                    self.aliases,
                    debug_save_audio=self.debug_save_audio,
                    already_filtered=True,
                )
            except Exception as exc:
                _log(f"[stt] transcription error: {type(exc).__name__}: {exc}")
                text, stt_ms = "", 0
            # Zero-hang HUD guarantee: always notify on_transcript even on error/empty
            # so the HUD never remains stuck on "Transcribing...".
            if self.on_transcript:
                try:
                    self.on_transcript(text, vad_ms, stt_ms)
                except Exception as exc:
                    _log(f"[stt] on_transcript error: {type(exc).__name__}: {exc}")

    def stop(self) -> None:
        self._stop.set()
        if self._proc is not None:
            try:
                self._proc.terminate()
                self._proc.wait(timeout=1.0)
            except Exception:
                try:
                    self._proc.kill()
                    self._proc.wait(timeout=1.0)
                except Exception:
                    pass
            self._proc = None
        try:
            self._seg_queue.put_nowait(None)
        except queue.Full:
            try:
                self._seg_queue.get_nowait()
            except queue.Empty:
                pass
            try:
                self._seg_queue.put_nowait(None)
            except queue.Full:
                pass
        cur = threading.current_thread()
        for attr in ("_reader_thread", "_worker_thread"):
            th = getattr(self, attr, None)
            if th is not None and th.is_alive() and th is not cur:
                th.join(timeout=2.0)
            setattr(self, attr, None)
