"""Optional local CPU STT backend using TinyASR (`dkaraush/tinyasr`, GPL-3.0-or-later).

Zero-dependency INT4 Rust speech recognition (~30–38 MiB per language pack, ~45 MB RAM)
covering 75 languages with native decoder context biasing.

Models are downloaded on demand into `~/.cache/freedive/models/tinyasr/` only when the
user selects `tinyasr` in Settings. If `libtinyasr.so` is not installed or fails to load,
`TinyASRUnavailableError` is raised so `sherpa_local.transcribe_samples()` falls back
seamlessly to `auto`.
"""

from __future__ import annotations

import ctypes
import gzip
import json
import os
import shutil
import sys
import threading
import time
from pathlib import Path
from typing import Any

import httpx

try:
    import numpy as _np
except ImportError:  # pragma: no cover - optional speedup
    _np = None

SAMPLE_RATE = 16_000
NUM_THREADS = 4
TINYASR_DIR = Path.home() / ".cache" / "freedive" / "models" / "tinyasr"

_HF_BASE = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/"
_GH_BASE = "https://raw.githubusercontent.com/dkaraush/tinyasr/main/models/"

# ISO 639-1 (or dialect tag) -> TinyASR .tzf pack name (without .tzf.gz).
LANG_TO_PACK: dict[str, str] = {
    "en": "en-es-it-pt",
    "es": "en-es-it-pt",
    "it": "en-es-it-pt",
    "pt": "en-es-it-pt",
    "ru": "en-ru-uk",
    "uk": "en-ru-uk",
    "hi": "hi-mr-ur",
    "mr": "hi-mr-ur",
    "ur": "hi-mr-ur",
    "ta": "ta-te-kn-ml",
    "te": "ta-te-kn-ml",
    "kn": "ta-te-kn-ml",
    "ml": "ta-te-kn-ml",
    "gu": "gu-bn-pa-si-or-as",
    "bn": "gu-bn-pa-si-or-as",
    "pa": "gu-bn-pa-si-or-as",
    "si": "gu-bn-pa-si-or-as",
    "or": "gu-bn-pa-si-or-as",
    "as": "gu-bn-pa-si-or-as",
    "fr": "fr-de",
    "de": "fr-de",
    "ar": "ar",
    "zh": "zh",
    "ja": "ja",
    "ko": "ko",
    "yue": "yue",
    "vi": "vi",
    "id": "id-ms",
    "ms": "id-ms",
    "th": "th-lo",
    "lo": "th-lo",
    "nl": "nl-sv-no-da-is-af",
    "sv": "nl-sv-no-da-is-af",
    "no": "nl-sv-no-da-is-af",
    "da": "nl-sv-no-da-is-af",
    "is": "nl-sv-no-da-is-af",
    "af": "nl-sv-no-da-is-af",
    "pl": "pl-cs-sk",
    "cs": "pl-cs-sk",
    "sk": "pl-cs-sk",
    "tr": "tr-az",
    "az": "tr-az",
    "el": "el",
    "he": "he",
    "fa": "fa",
    "hu": "hu-fi-et",
    "fi": "hu-fi-et",
    "et": "hu-fi-et",
    "ro": "ro-sq",
    "sq": "ro-sq",
    "bg": "bg-sr-hr-bs-sl-mk",
    "sr": "bg-sr-hr-bs-sl-mk",
    "hr": "bg-sr-hr-bs-sl-mk",
    "bs": "bg-sr-hr-bs-sl-mk",
    "sl": "bg-sr-hr-bs-sl-mk",
    "mk": "bg-sr-hr-bs-sl-mk",
    "lt": "lt-lv",
    "lv": "lt-lv",
    "be": "be",
    "ka": "ka-hy",
    "hy": "ka-hy",
    "kk": "kk-ky",
    "ky": "kk-ky",
    "uz": "uz",
    "tg": "tg",
    "tk": "tk",
    "tt": "tt-ba",
    "ba": "tt-ba",
    "mn": "mn",
    "my": "my",
    "am": "am",
    "ku": "ku",
    "km": "en-km",
}

_LOAD_LOCK = threading.Lock()
_DOWNLOAD_LOCK = threading.Lock()
_LIB: ctypes.CDLL | None = None
_LIB_PATH: Path | None = None
_MODELS: dict[str, ctypes.c_void_p] = {}


class TinyASRUnavailableError(RuntimeError):
    """Raised when `libtinyasr.so` or model files cannot be loaded."""


def _log(msg: str) -> None:
    print(msg, file=sys.stderr, flush=True)


def active_language(lang: str | None = None) -> str:
    """Resolve the active TinyASR language code (default: 'en')."""
    raw = (
        lang
        if lang is not None
        else (os.environ.get("FREEDIVE_TINYASR_LANG") or os.environ.get("FREEDIVE_STT_LANGUAGE") or "")
    )
    code = raw.strip().lower().replace("_", "-")
    if not code or code in {"auto", "detect"}:
        return "en"
    base = code.split("-", 1)[0]
    return base if base in LANG_TO_PACK else "en"


def pack_for_language(lang: str | None = None) -> tuple[str, str]:
    """Return `(lang_code, pack_name)` for `lang`."""
    code = active_language(lang)
    return code, LANG_TO_PACK.get(code, "en-es-it-pt")


def find_library() -> Path | None:
    """Locate `libtinyasr.so` in env override, user cache, bundled dirs, or system lib paths."""
    env_lib = (os.environ.get("FREEDIVE_TINYASR_LIB") or "").strip()
    candidates: list[Path] = []
    if env_lib:
        candidates.append(Path(env_lib).expanduser())
    candidates.extend([
        TINYASR_DIR / "libtinyasr.so",
        Path(__file__).resolve().parent / "_libs" / "libtinyasr.so",
        Path(sys.executable).resolve().parent / "libtinyasr.so",
        Path("/usr/lib/freedive/libtinyasr.so"),
        Path("/usr/local/lib/libtinyasr.so"),
    ])
    for cand in candidates:
        try:
            if cand.is_file() and cand.stat().st_size > 0:
                return cand
        except OSError:
            continue
    return None


def _bind_lib(path: Path) -> ctypes.CDLL:
    lib = ctypes.CDLL(str(path))
    lib.tinyasr_version.argtypes = []
    lib.tinyasr_version.restype = ctypes.c_uint32

    lib.tinyasr_load_file.argtypes = [
        ctypes.c_char_p,
        ctypes.c_char_p,
        ctypes.c_char_p,
        ctypes.c_size_t,
    ]
    lib.tinyasr_load_file.restype = ctypes.c_void_p

    lib.tinyasr_free.argtypes = [ctypes.c_void_p]
    lib.tinyasr_free.restype = None

    lib.tinyasr_set_threads.argtypes = [ctypes.c_void_p, ctypes.c_uint32]
    lib.tinyasr_set_threads.restype = None

    lib.tinyasr_file_new.argtypes = [
        ctypes.c_void_p,
        ctypes.c_char_p,
        ctypes.c_uint32,
        ctypes.c_char_p,
        ctypes.c_size_t,
    ]
    lib.tinyasr_file_new.restype = ctypes.c_void_p

    lib.tinyasr_file_set_context.argtypes = [
        ctypes.c_void_p,
        ctypes.c_char_p,
        ctypes.c_char_p,
        ctypes.c_char_p,
        ctypes.c_float,
    ]
    lib.tinyasr_file_set_context.restype = None

    lib.tinyasr_file_push.argtypes = [
        ctypes.c_void_p,
        ctypes.POINTER(ctypes.c_float),
        ctypes.c_size_t,
    ]
    lib.tinyasr_file_push.restype = None

    lib.tinyasr_file_finish.argtypes = [ctypes.c_void_p]
    lib.tinyasr_file_finish.restype = None

    lib.tinyasr_file_next.argtypes = [ctypes.c_void_p]
    lib.tinyasr_file_next.restype = ctypes.c_char_p

    lib.tinyasr_file_free.argtypes = [ctypes.c_void_p]
    lib.tinyasr_file_free.restype = None
    return lib


def _get_lib() -> ctypes.CDLL:
    global _LIB, _LIB_PATH
    with _LOAD_LOCK:
        if _LIB is not None:
            return _LIB
        path = find_library()
        if path is None:
            raise TinyASRUnavailableError(
                "libtinyasr.so not found (expected in ~/.cache/freedive/models/tinyasr/libtinyasr.so "
                "or FREEDIVE_TINYASR_LIB)"
            )
        try:
            _LIB = _bind_lib(path)
            _LIB_PATH = path
            return _LIB
        except OSError as exc:
            raise TinyASRUnavailableError(f"failed to load {path}: {exc}") from exc


def _download_gz(filename_gz: str, dest: Path, label: str) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    gz_part = dest.with_suffix(dest.suffix + ".gz.part")
    out_part = dest.with_suffix(dest.suffix + ".part")
    urls = [f"{_GH_BASE}{filename_gz}", f"{_HF_BASE}{filename_gz}"]
    last_exc: Exception | None = None
    for url in urls:
        try:
            _log(f"[stt] downloading tinyasr {label} -> {dest}")
            t0 = time.perf_counter()
            with httpx.Client(follow_redirects=True, timeout=httpx.Timeout(30.0, read=120.0)) as client:
                with client.stream("GET", url) as resp:
                    resp.raise_for_status()
                    total = int(resp.headers.get("content-length", "0") or "0")
                    done = 0
                    last_pct = -20
                    with gz_part.open("wb") as fh:
                        for chunk in resp.iter_bytes(chunk_size=1 << 20):
                            fh.write(chunk)
                            done += len(chunk)
                            if total > 0:
                                pct = int(done * 100 / total)
                                if pct >= last_pct + 20:
                                    last_pct = pct
                                    _log(
                                        f"[stt] tinyasr {label}: {pct}% "
                                        f"({done // (1 << 20)}/{total // (1 << 20)} MiB)"
                                    )
            with gzip.open(gz_part, "rb") as src, out_part.open("wb") as dst:
                shutil.copyfileobj(src, dst, length=1 << 20)
            out_part.replace(dest)
            gz_part.unlink(missing_ok=True)
            _log(f"[stt] tinyasr ready: {dest} ({time.perf_counter() - t0:.1f}s)")
            return
        except Exception as exc:  # noqa: BLE001
            last_exc = exc
            gz_part.unlink(missing_ok=True)
            out_part.unlink(missing_ok=True)
    raise TinyASRUnavailableError(f"failed to download {filename_gz}: {last_exc}")


def _nonempty(path: Path) -> bool:
    try:
        return path.is_file() and path.stat().st_size > 0
    except OSError:
        return False


def model_path(lang: str | None = None) -> Path:
    _, pack = pack_for_language(lang)
    return TINYASR_DIR / f"{pack}.tzf"


def vad_path() -> Path:
    """Prefer TinyASR's cached Silero VAD if downloaded, else reuse FreeDive's shared Silero VAD."""
    local_vad = TINYASR_DIR / "silero_vad.onnx"
    if _nonempty(local_vad):
        return local_vad
    shared = Path.home() / ".cache" / "freedive" / "models" / "silero_vad.onnx"
    if _nonempty(shared):
        return shared
    return local_vad


def is_cached(lang: str | None = None) -> bool:
    return find_library() is not None and _nonempty(model_path(lang)) and _nonempty(vad_path())


def ensure_models(lang: str | None = None) -> tuple[Path, Path]:
    """Ensure the `.tzf` model pack and `silero_vad.onnx` exist on disk."""
    _, pack = pack_for_language(lang)
    tzf = TINYASR_DIR / f"{pack}.tzf"
    vad = vad_path()
    if _nonempty(tzf) and _nonempty(vad):
        return tzf, vad
    with _DOWNLOAD_LOCK:
        TINYASR_DIR.mkdir(parents=True, exist_ok=True)
        if not _nonempty(tzf):
            _download_gz(f"{pack}.tzf.gz", tzf, f"{pack}.tzf")
        vad = vad_path()
        if not _nonempty(vad):
            _download_gz("silero_vad.onnx.gz", TINYASR_DIR / "silero_vad.onnx", "silero_vad.onnx")
            vad = TINYASR_DIR / "silero_vad.onnx"
    return tzf, vad


def ensure_loaded(lang: str | None = None) -> tuple[ctypes.CDLL, ctypes.c_void_p, str]:
    """Load `libtinyasr.so` and the model handle for `lang` (cached per pack)."""
    code, pack = pack_for_language(lang)
    lib = _get_lib()
    with _LOAD_LOCK:
        handle = _MODELS.get(pack)
        if handle:
            return lib, handle, code
    tzf, vad = ensure_models(code)
    err = ctypes.create_string_buffer(512)
    t0 = time.perf_counter()
    handle = lib.tinyasr_load_file(
        str(tzf).encode("utf-8"),
        str(vad).encode("utf-8"),
        err,
        len(err),
    )
    if not handle:
        # If shared silero_vad.onnx wasn't compatible, fetch TinyASR's own silero_vad.onnx.gz once.
        own_vad = TINYASR_DIR / "silero_vad.onnx"
        if vad != own_vad:
            with _DOWNLOAD_LOCK:
                if not _nonempty(own_vad):
                    _download_gz("silero_vad.onnx.gz", own_vad, "silero_vad.onnx")
            handle = lib.tinyasr_load_file(
                str(tzf).encode("utf-8"),
                str(own_vad).encode("utf-8"),
                err,
                len(err),
            )
    if not handle:
        reason = err.value.decode("utf-8", errors="replace").strip() or "unknown load error"
        raise TinyASRUnavailableError(f"tinyasr_load_file failed: {reason}")
    lib.tinyasr_set_threads(handle, NUM_THREADS)
    with _LOAD_LOCK:
        prev = _MODELS.get(pack)
        if prev:
            lib.tinyasr_free(handle)
            handle = prev
        else:
            _MODELS[pack] = handle
    _log(f"[stt] loaded tinyasr ({pack}, lang={code}) in {time.perf_counter() - t0:.2f}s")
    return lib, handle, code


def _context_hint() -> str:
    vocab = (os.environ.get("FREEDIVE_STT_VOCAB") or "").strip()
    base = "FreeDive, Niri, Wayland, PipeWire"
    return f"{base}, {vocab}" if vocab else base


def _join_words(words: list[dict[str, Any]]) -> str:
    parts: list[str] = []
    for item in words:
        text = str(item.get("text") or "")
        if not text:
            continue
        if parts and not item.get("join") and not text.startswith((" ", "\n")):
            parts.append(" ")
        parts.append(text)
    return "".join(parts)


def transcribe_samples(
    samples: Any,
    sample_rate: int = SAMPLE_RATE,
    *,
    lang: str | None = None,
    beam: int | None = None,
) -> tuple[str, int]:
    """Transcribe 16 kHz mono float32 samples with TinyASR. Returns `(text, elapsed_ms)`."""
    if samples is None or len(samples) == 0:
        return "", 0
    if sample_rate != SAMPLE_RATE:
        raise TinyASRUnavailableError(f"TinyASR expects {SAMPLE_RATE} Hz audio, got {sample_rate} Hz")
    lib, models, code = ensure_loaded(lang)
    if beam is None:
        raw_beam = (os.environ.get("FREEDIVE_TINYASR_BEAM") or "").strip()
        beam = int(raw_beam) if raw_beam.isdigit() else 0

    err = ctypes.create_string_buffer(512)
    t0 = time.perf_counter()
    fh = lib.tinyasr_file_new(models, code.encode("utf-8"), int(beam), err, len(err))
    if not fh:
        reason = err.value.decode("utf-8", errors="replace").strip() or "unknown file init error"
        raise TinyASRUnavailableError(f"tinyasr_file_new({code}) failed: {reason}")
    try:
        ctx = _context_hint()
        if ctx:
            lib.tinyasr_file_set_context(fh, ctx.encode("utf-8"), None, None, ctypes.c_float(1.5))

        if _np is not None:
            arr = _np.ascontiguousarray(samples, dtype=_np.float32)
            n = int(arr.size)
            ptr = arr.ctypes.data_as(ctypes.POINTER(ctypes.c_float))
        else:
            n = len(samples)
            buf = (ctypes.c_float * n)(*samples)
            ptr = ctypes.cast(buf, ctypes.POINTER(ctypes.c_float))

        lib.tinyasr_file_push(fh, ptr, n)
        lib.tinyasr_file_finish(fh)

        words: list[dict[str, Any]] = []
        while True:
            raw_json = lib.tinyasr_file_next(fh)
            if not raw_json:
                break
            chunk = json.loads(raw_json.decode("utf-8", errors="replace"))
            if isinstance(chunk, list):
                words.extend(w for w in chunk if isinstance(w, dict))
        text = _join_words(words).strip()
    finally:
        lib.tinyasr_file_free(fh)
    elapsed_ms = int((time.perf_counter() - t0) * 1000)
    return text, elapsed_ms


def status(lang: str | None = None) -> dict[str, Any]:
    """Return structured TinyASR status for diagnostics."""
    code, pack = pack_for_language(lang)
    lib_path = find_library()
    return {
        "available": lib_path is not None,
        "lib_path": str(lib_path) if lib_path else "",
        "language": code,
        "pack": pack,
        "model_cached": _nonempty(model_path(code)),
    }
