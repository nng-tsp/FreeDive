"""In-app Local AI Model Manager for ``llama.cpp`` / ``llama-server`` + ``libmtmd``.

Provides:
- Curated local vision-language model catalog (GGUF + paired ``mmproj`` files).
- Zero-overhead hardware detection (CPU/AVX2, RAM, NVIDIA/Vulkan/DRM GPU VRAM, disk).
- Per-model compatibility recommendations for the current machine.
- Streaming, cancellable, atomic downloads into ``~/.cache/freedive/llm``.
- Managed ``llama-server`` subprocess bound strictly to ``127.0.0.1`` with KV prefix caching.

Zero-overhead invariant: importing this module NEVER creates directories,
downloads files, probes hardware, or spawns processes. Everything runs strictly
on demand when explicitly invoked by the user.
"""

from __future__ import annotations

import atexit
from collections.abc import Callable
from dataclasses import asdict, dataclass
import os
from pathlib import Path
import platform
import re
import shutil
import signal
import subprocess
import tarfile
import threading
import time
from typing import Any

import httpx

LLM_CACHE_DIR: Path = Path.home() / ".cache" / "freedive" / "llm"

BADGE_RECOMMENDED = "Recommended for this PC"
BADGE_FITS_GPU = "Fits GPU"
BADGE_CPU_SLOW = "CPU Slow"
BADGE_NEEDS_MORE = "Needs More RAM/VRAM"


class DownloadCancelled(Exception):
    """Raised when a model download is cancelled via ``cancel_event``."""


@dataclass(frozen=True)
class LocalModelSpec:
    """Catalog entry describing a quantized GGUF vision model and its ``mmproj``."""

    id: str
    name: str
    tier: str
    category: str
    description: str
    params_b: float
    size_gb: float
    min_ram_gb: float
    min_vram_gb: float
    model_file: str
    model_url: str
    mmproj_file: str
    mmproj_url: str

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


LOCAL_MODEL_CATALOG: list[LocalModelSpec] = [
    LocalModelSpec(
        id="smolvlm-500m",
        name="SmolVLM-500M",
        tier="light",
        category="Light / CPU-capable",
        description="Ultra-light 500M vision model (~0.5 GB total). Runs smoothly on CPU-only PCs.",
        params_b=0.5,
        size_gb=0.5,
        min_ram_gb=4.0,
        min_vram_gb=1.0,
        model_file="SmolVLM-500M-Instruct-Q8_0.gguf",
        model_url=(
            "https://huggingface.co/ggml-org/SmolVLM-500M-Instruct-GGUF/resolve/main/"
            "SmolVLM-500M-Instruct-Q8_0.gguf"
        ),
        mmproj_file="mmproj-SmolVLM-500M-Instruct-f16.gguf",
        mmproj_url=(
            "https://huggingface.co/ggml-org/SmolVLM-500M-Instruct-GGUF/resolve/main/"
            "mmproj-SmolVLM-500M-Instruct-f16.gguf"
        ),
    ),
    LocalModelSpec(
        id="smolvlm2-2.2b",
        name="SmolVLM2 2.2B (Q4_K_M)",
        tier="light",
        category="Light / CPU-capable",
        description="Balanced 2.2B vision model (~1.7 GB total). Faster & smarter screen reading on CPU.",
        params_b=2.2,
        size_gb=1.7,
        min_ram_gb=6.0,
        min_vram_gb=2.5,
        model_file="SmolVLM2-2.2B-Instruct-Q4_K_M.gguf",
        model_url=(
            "https://huggingface.co/ggml-org/SmolVLM2-2.2B-Instruct-GGUF/resolve/main/"
            "SmolVLM2-2.2B-Instruct-Q4_K_M.gguf"
        ),
        mmproj_file="mmproj-SmolVLM2-2.2B-Instruct-Q8_0.gguf",
        mmproj_url=(
            "https://huggingface.co/ggml-org/SmolVLM2-2.2B-Instruct-GGUF/resolve/main/"
            "mmproj-SmolVLM2-2.2B-Instruct-Q8_0.gguf"
        ),
    ),
    LocalModelSpec(
        id="qwen2.5-vl-3b",
        name="Qwen2.5-VL-3B (Q4_K_M)",
        tier="light",
        category="Light / CPU-capable",
        description="Sharp 3B UI & text-reading vision model (~2.5 GB total). Great on CPU or 4 GB GPUs.",
        params_b=3.0,
        size_gb=2.5,
        min_ram_gb=8.0,
        min_vram_gb=3.5,
        model_file="Qwen2.5-VL-3B-Instruct-Q4_K_M.gguf",
        model_url=(
            "https://huggingface.co/ggml-org/Qwen2.5-VL-3B-Instruct-GGUF/resolve/main/"
            "Qwen2.5-VL-3B-Instruct-Q4_K_M.gguf"
        ),
        mmproj_file="mmproj-Qwen2.5-VL-3B-Instruct-Q8_0.gguf",
        mmproj_url=(
            "https://huggingface.co/ggml-org/Qwen2.5-VL-3B-Instruct-GGUF/resolve/main/"
            "mmproj-Qwen2.5-VL-3B-Instruct-Q8_0.gguf"
        ),
    ),
    LocalModelSpec(
        id="internvl2.5-4b",
        name="InternVL2.5-4B (Q4_K_M)",
        tier="light",
        category="Light / CPU-capable",
        description="Strong 4B OCR & document vision model (~3.0 GB total) for CPU or entry GPUs.",
        params_b=4.0,
        size_gb=3.0,
        min_ram_gb=8.0,
        min_vram_gb=4.0,
        model_file="InternVL2_5-4B-Q4_K_M.gguf",
        model_url=(
            "https://huggingface.co/ggml-org/InternVL2_5-4B-GGUF/resolve/main/"
            "InternVL2_5-4B-Q4_K_M.gguf"
        ),
        mmproj_file="mmproj-InternVL2_5-4B-Q8_0.gguf",
        mmproj_url=(
            "https://huggingface.co/ggml-org/InternVL2_5-4B-GGUF/resolve/main/"
            "mmproj-InternVL2_5-4B-Q8_0.gguf"
        ),
    ),
    LocalModelSpec(
        id="gemma-3-4b-it",
        name="Gemma 3 4B IT (Q4_K_M)",
        tier="light",
        category="Light / CPU-capable",
        description="Compact 4B multimodal model (~3.3 GB total). Great quality on CPU or entry GPUs.",
        params_b=4.0,
        size_gb=3.3,
        min_ram_gb=8.0,
        min_vram_gb=4.0,
        model_file="gemma-3-4b-it-Q4_K_M.gguf",
        model_url=(
            "https://huggingface.co/ggml-org/gemma-3-4b-it-GGUF/resolve/main/"
            "gemma-3-4b-it-Q4_K_M.gguf"
        ),
        mmproj_file="mmproj-gemma-3-4b-it-f16.gguf",
        mmproj_url=(
            "https://huggingface.co/ggml-org/gemma-3-4b-it-GGUF/resolve/main/"
            "mmproj-model-f16.gguf"
        ),
    ),
    LocalModelSpec(
        id="gemma-3-4b-it-qat",
        name="Gemma 3 4B IT QAT (Q4_0)",
        tier="light",
        category="Light / CPU-capable",
        description="Quantization-Aware Trained 4B vision model (~3.4 GB total). Near-BF16 quality at 4-bit speed.",
        params_b=4.0,
        size_gb=3.4,
        min_ram_gb=8.0,
        min_vram_gb=4.0,
        model_file="gemma-3-4b-it-qat-Q4_0.gguf",
        model_url=(
            "https://huggingface.co/ggml-org/gemma-3-4b-it-qat-GGUF/resolve/main/"
            "gemma-3-4b-it-qat-Q4_0.gguf"
        ),
        mmproj_file="mmproj-gemma-3-4b-it-qat-f16.gguf",
        mmproj_url=(
            "https://huggingface.co/ggml-org/gemma-3-4b-it-qat-GGUF/resolve/main/"
            "mmproj-model-f16-4B.gguf"
        ),
    ),
    LocalModelSpec(
        id="minicpm-v-2.6",
        name="MiniCPM-V 2.6 (Q4_K_M)",
        tier="mid",
        category="Mid GPU (6-8 GB VRAM)",
        description="High-resolution 8B vision model (~5.5 GB total) with strong OCR on 6-8 GB GPUs.",
        params_b=8.0,
        size_gb=5.5,
        min_ram_gb=12.0,
        min_vram_gb=6.0,
        model_file="MiniCPM-V-2_6-Q4_K_M.gguf",
        model_url=(
            "https://huggingface.co/openbmb/MiniCPM-V-2_6-gguf/resolve/main/"
            "ggml-model-Q4_K_M.gguf"
        ),
        mmproj_file="mmproj-MiniCPM-V-2_6-f16.gguf",
        mmproj_url=(
            "https://huggingface.co/openbmb/MiniCPM-V-2_6-gguf/resolve/main/"
            "mmproj-model-f16.gguf"
        ),
    ),
    LocalModelSpec(
        id="qwen2.5-vl-7b",
        name="Qwen2.5-VL-7B (Q4_K_M)",
        tier="mid",
        category="Mid GPU (6-8 GB VRAM)",
        description="Strong 7B vision-language model (~5.5 GB total) for desktop understanding on 6-8 GB GPUs.",
        params_b=7.0,
        size_gb=5.5,
        min_ram_gb=12.0,
        min_vram_gb=6.0,
        model_file="Qwen2.5-VL-7B-Instruct-Q4_K_M.gguf",
        model_url=(
            "https://huggingface.co/ggml-org/Qwen2.5-VL-7B-Instruct-GGUF/resolve/main/"
            "Qwen2.5-VL-7B-Instruct-Q4_K_M.gguf"
        ),
        mmproj_file="mmproj-Qwen2.5-VL-7B-Instruct-Q8_0.gguf",
        mmproj_url=(
            "https://huggingface.co/ggml-org/Qwen2.5-VL-7B-Instruct-GGUF/resolve/main/"
            "mmproj-Qwen2.5-VL-7B-Instruct-Q8_0.gguf"
        ),
    ),
    LocalModelSpec(
        id="ui-tars-7b",
        name="UI-TARS-1.5-7B (Q4_K_M · Apache-2.0)",
        tier="mid",
        category="Mid GPU (6-8 GB VRAM)",
        description="Specialized 7B GUI grounding vision model (~5.5 GB total, Apache-2.0) for 6-8 GB GPUs.",
        params_b=7.0,
        size_gb=5.5,
        min_ram_gb=12.0,
        min_vram_gb=6.0,
        model_file="UI-TARS-1.5-7B.Q4_K_M.gguf",
        model_url=(
            "https://huggingface.co/mradermacher/UI-TARS-1.5-7B-GGUF/resolve/main/"
            "UI-TARS-1.5-7B.Q4_K_M.gguf"
        ),
        mmproj_file="UI-TARS-1.5-7B.mmproj-Q8_0.gguf",
        mmproj_url=(
            "https://huggingface.co/mradermacher/UI-TARS-1.5-7B-GGUF/resolve/main/"
            "UI-TARS-1.5-7B.mmproj-Q8_0.gguf"
        ),
    ),
    LocalModelSpec(
        id="gemma-3-12b",
        name="Gemma 3 12B IT (Q4_K_M)",
        tier="strong",
        category="Strong PC (12-16+ GB VRAM)",
        description="High-accuracy 12B multimodal model (~8.5 GB total) for 12-16+ GB VRAM workstations.",
        params_b=12.0,
        size_gb=8.5,
        min_ram_gb=20.0,
        min_vram_gb=12.0,
        model_file="gemma-3-12b-it-Q4_K_M.gguf",
        model_url=(
            "https://huggingface.co/ggml-org/gemma-3-12b-it-GGUF/resolve/main/"
            "gemma-3-12b-it-Q4_K_M.gguf"
        ),
        mmproj_file="mmproj-gemma-3-12b-it-f16.gguf",
        mmproj_url=(
            "https://huggingface.co/ggml-org/gemma-3-12b-it-GGUF/resolve/main/"
            "mmproj-model-f16.gguf"
        ),
    ),
    LocalModelSpec(
        id="gemma-3-12b-it-qat",
        name="Gemma 3 12B IT QAT (Q4_0)",
        tier="strong",
        category="Strong PC (12-16+ GB VRAM)",
        description="Quantization-Aware Trained 12B vision model (~8.0 GB total). Near-BF16 accuracy in 4-bit.",
        params_b=12.0,
        size_gb=8.0,
        min_ram_gb=18.0,
        min_vram_gb=10.0,
        model_file="gemma-3-12b-it-qat-Q4_0.gguf",
        model_url=(
            "https://huggingface.co/ggml-org/gemma-3-12b-it-qat-GGUF/resolve/main/"
            "gemma-3-12b-it-qat-Q4_0.gguf"
        ),
        mmproj_file="mmproj-gemma-3-12b-it-qat-f16.gguf",
        mmproj_url=(
            "https://huggingface.co/ggml-org/gemma-3-12b-it-qat-GGUF/resolve/main/"
            "mmproj-model-f16-12B.gguf"
        ),
    ),
    LocalModelSpec(
        id="gemma-3-27b-it-qat",
        name="Gemma 3 27B IT QAT (Q4_0)",
        tier="strong",
        category="Strong PC (12-16+ GB VRAM)",
        description="Quantization-Aware Trained 27B workstation vision model (~16.8 GB total). Near-BF16 quality.",
        params_b=27.0,
        size_gb=16.8,
        min_ram_gb=32.0,
        min_vram_gb=18.0,
        model_file="gemma-3-27b-it-qat-Q4_0.gguf",
        model_url=(
            "https://huggingface.co/ggml-org/gemma-3-27b-it-qat-GGUF/resolve/main/"
            "gemma-3-27b-it-qat-Q4_0.gguf"
        ),
        mmproj_file="mmproj-gemma-3-27b-it-qat-f16.gguf",
        mmproj_url=(
            "https://huggingface.co/ggml-org/gemma-3-27b-it-qat-GGUF/resolve/main/"
            "mmproj-model-f16-27B.gguf"
        ),
    ),
    LocalModelSpec(
        id="gemma-4-26b-a4b",
        name="Gemma 4 26B A4B (Q4_0)",
        tier="strong",
        category="Strong PC (12-16+ GB VRAM)",
        description="Flagship 26B MoE (4B active) vision model (~16.5 GB total) for 16+ GB VRAM PCs.",
        params_b=26.0,
        size_gb=16.5,
        min_ram_gb=32.0,
        min_vram_gb=16.0,
        model_file="gemma-4-26B-A4B-it-Q4_0.gguf",
        model_url=(
            "https://huggingface.co/ggml-org/gemma-4-26B-A4B-it-GGUF/resolve/main/"
            "gemma-4-26B-A4B-it-Q4_0.gguf"
        ),
        mmproj_file="mmproj-gemma-4-26B-A4B-it-Q8_0.gguf",
        mmproj_url=(
            "https://huggingface.co/ggml-org/gemma-4-26B-A4B-it-GGUF/resolve/main/"
            "mmproj-gemma-4-26B-A4B-it-Q8_0.gguf"
        ),
    ),
]


OLLAMA_VISION_MODELS: list[dict[str, Any]] = [
    {"id": "moondream", "name": "Moondream (1.8B)", "tier": "Light / CPU", "size_gb": 1.7, "note": "Fastest lightweight screen Q&A on CPU."},
    {"id": "granite3.2-vision:2b", "name": "Granite 3.2 Vision (2B)", "tier": "Light / CPU", "size_gb": 2.4, "note": "Compact document & UI OCR model."},
    {"id": "qwen2.5vl:3b", "name": "Qwen2.5-VL (3B)", "tier": "Light / CPU", "size_gb": 3.2, "note": "Best small CPU model for reading UI & text."},
    {"id": "gemma3:4b", "name": "Gemma 3 (4B)", "tier": "Light / CPU", "size_gb": 3.3, "note": "Strong general vision + reasoning on CPU/4 GB GPU."},
    {"id": "gemma3:4b-it-qat", "name": "Gemma 3 QAT (4B)", "tier": "Light / CPU", "size_gb": 4.0, "note": "Quantization-Aware Trained 4B — near-BF16 vision quality at 4-bit."},
    {"id": "llava:7b", "name": "LLaVA (7B)", "tier": "Mid GPU (6–8 GB)", "size_gb": 4.7, "note": "Classic open multimodal assistant."},
    {"id": "qwen2.5vl:7b", "name": "Qwen2.5-VL (7B)", "tier": "Mid GPU (6–8 GB)", "size_gb": 6.0, "note": "High-accuracy desktop grounding & UI control."},
    {"id": "minicpm-v:8b", "name": "MiniCPM-V (8B)", "tier": "Mid GPU (6–8 GB)", "size_gb": 5.5, "note": "High-resolution screenshot & OCR specialist."},
    {"id": "llama3.2-vision:11b", "name": "Llama 3.2 Vision (11B)", "tier": "Mid-High GPU (8–12 GB)", "size_gb": 7.9, "note": "Meta's native multimodal vision model."},
    {"id": "gemma3:12b", "name": "Gemma 3 (12B)", "tier": "Strong PC (12+ GB)", "size_gb": 8.1, "note": "High-accuracy vision & multi-step planning."},
    {"id": "gemma3:12b-it-qat", "name": "Gemma 3 QAT (12B)", "tier": "Strong PC (12+ GB)", "size_gb": 8.9, "note": "Quantization-Aware Trained 12B — near-BF16 vision & planning."},
    {"id": "gemma3:27b", "name": "Gemma 3 (27B)", "tier": "Strong PC (16–24 GB)", "size_gb": 17.0, "note": "Workstation-class local vision model."},
    {"id": "gemma3:27b-it-qat", "name": "Gemma 3 QAT (27B)", "tier": "Strong PC (18–24 GB)", "size_gb": 18.0, "note": "Quantization-Aware Trained 27B — near-BF16 workstation vision."},
    {"id": "qwen2.5vl:32b", "name": "Qwen2.5-VL (32B)", "tier": "Strong PC (24+ GB)", "size_gb": 21.0, "note": "Heavyweight open GUI & document reasoning."},
    {"id": "qwen2.5vl:72b", "name": "Qwen2.5-VL (72B)", "tier": "Workstation (48+ GB)", "size_gb": 49.0, "note": "Flagship open-weight vision-language model."},
    {"id": "llama4:scout", "name": "Llama 4 Scout (MoE)", "tier": "Workstation (64+ GB)", "size_gb": 67.0, "note": "Native multimodal MoE with huge context."},
]


def ensure_ollama_running(base_url: str = "http://localhost:11434/v1", *, client: httpx.Client | None = None) -> bool:
    """Auto-start local ``ollama serve`` when installed and loopback port isn't responding yet."""
    root_url = (base_url or "http://localhost:11434/v1").rstrip("/").removesuffix("/v1")
    owns_client = client is None
    http = client if client is not None else httpx.Client(timeout=httpx.Timeout(2.0), trust_env=False)
    try:
        try:
            http.get(f"{root_url}/api/tags", timeout=1.5).raise_for_status()
            return True
        except httpx.HTTPError:
            pass
        ollama_bin = shutil.which("ollama")
        if not ollama_bin or ("127.0.0.1" not in root_url and "localhost" not in root_url):
            return False
        try:
            subprocess.Popen(
                [ollama_bin, "serve"],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                start_new_session=True,
            )
        except OSError:
            return False
        deadline = time.monotonic() + 8.0
        while time.monotonic() < deadline:
            try:
                http.get(f"{root_url}/api/tags", timeout=1.0).raise_for_status()
                return True
            except httpx.HTTPError:
                time.sleep(0.25)
        return False
    finally:
        if owns_client:
            http.close()


def pull_ollama_model(
    model_tag: str,
    *,
    base_url: str = "http://localhost:11434/v1",
    on_progress: Callable[[dict[str, Any]], None] | None = None,
    cancel_event: threading.Event | None = None,
    client: httpx.Client | None = None,
) -> dict[str, Any]:
    """Pull an Ollama vision model via Ollama's HTTP `/api/pull` with streaming progress."""
    import json as _json

    tag = (model_tag or "").strip()
    if not tag:
        raise ValueError("Enter an Ollama model tag to pull")
    root_url = base_url.rstrip("/").removesuffix("/v1")
    owns_client = client is None
    http = client if client is not None else httpx.Client(timeout=httpx.Timeout(30.0, read=120.0), trust_env=False)
    try:
        ensure_ollama_running(base_url, client=http)
        start_t = time.monotonic()
        with http.stream("POST", f"{root_url}/api/pull", json={"name": tag, "stream": True}) as resp:
            resp.raise_for_status()
            for raw_line in resp.iter_lines():
                if cancel_event is not None and cancel_event.is_set():
                    raise DownloadCancelled(f"Cancelled Ollama pull for {tag}")
                if not raw_line:
                    continue
                try:
                    ev = _json.loads(raw_line)
                except ValueError:
                    continue
                if "error" in ev:
                    raise RuntimeError(str(ev["error"]))
                completed = int(ev.get("completed") or 0)
                total = int(ev.get("total") or 0)
                status = str(ev.get("status") or "pulling")
                if on_progress is not None:
                    elapsed = max(time.monotonic() - start_t, 1e-3)
                    pct = (completed / total * 100.0) if total > 0 else (100.0 if status == "success" else 0.0)
                    on_progress(
                        {
                            "model_id": tag,
                            "file": status,
                            "pct": round(min(pct, 100.0), 1),
                            "downloaded_mb": round(completed / (1024.0 * 1024.0), 2),
                            "total_mb": round(total / (1024.0 * 1024.0), 2),
                            "speed_mbps": round((completed / (1024.0 * 1024.0)) / elapsed, 2),
                        }
                    )
        return {"ok": True, "model": tag}
    finally:
        if owns_client:
            http.close()

_CATALOG_BY_ID: dict[str, LocalModelSpec] = {m.id: m for m in LOCAL_MODEL_CATALOG}

_DRM_VENDORS: dict[str, str] = {
    "0x10de": "NVIDIA GPU",
    "0x1002": "AMD Radeon GPU",
    "0x8086": "Intel Integrated Graphics",
}


def get_model_spec(model_id: str) -> LocalModelSpec | None:
    """Return the ``LocalModelSpec`` for ``model_id``, or ``None`` if unknown."""
    return _CATALOG_BY_ID.get(model_id)


def find_llama_server(cache_dir: Path | None = None) -> str:
    """Locate ``llama-server`` on ``PATH`` or inside ``<cache_dir>/bin/llama-server``."""
    found = shutil.which("llama-server")
    if found:
        return found
    root = cache_dir if cache_dir is not None else LLM_CACHE_DIR
    local_bin = root / "bin" / "llama-server"
    if local_bin.is_file() and os.access(local_bin, os.X_OK):
        return str(local_bin)
    return ""


def _read_cpuinfo(path: Path = Path("/proc/cpuinfo")) -> tuple[str, bool]:
    cpu_model = ""
    avx2 = False
    try:
        text = path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return (platform.processor() or "Unknown CPU", False)

    for line in text.splitlines():
        low = line.lower()
        if not cpu_model and low.startswith("model name") and ":" in line:
            cpu_model = line.split(":", 1)[1].strip()
        elif low.startswith("flags") and ":" in line:
            flags = set(line.split(":", 1)[1].strip().split())
            if "avx2" in flags:
                avx2 = True
        if cpu_model and avx2:
            break
    return (cpu_model or platform.processor() or "Unknown CPU", avx2)


def _read_meminfo(path: Path = Path("/proc/meminfo")) -> tuple[float, float]:
    total_kb = 0
    avail_kb = 0
    try:
        text = path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return (0.0, 0.0)

    for line in text.splitlines():
        if line.startswith("MemTotal:"):
            parts = line.split()
            if len(parts) >= 2 and parts[1].isdigit():
                total_kb = int(parts[1])
        elif line.startswith("MemAvailable:"):
            parts = line.split()
            if len(parts) >= 2 and parts[1].isdigit():
                avail_kb = int(parts[1])
    gib = 1024.0 * 1024.0
    return (round(total_kb / gib, 1), round(avail_kb / gib, 1))


def _detect_gpu_nvidia() -> tuple[str, float] | None:
    if not shutil.which("nvidia-smi"):
        return None
    try:
        proc = subprocess.run(
            ["nvidia-smi", "--query-gpu=name,memory.total", "--format=csv,noheader,nounits"],
            capture_output=True,
            text=True,
            timeout=3.0,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    if proc.returncode != 0 or not proc.stdout.strip():
        return None
    best_name = ""
    best_vram = 0.0
    for line in proc.stdout.strip().splitlines():
        parts = [p.strip() for p in line.split(",")]
        if len(parts) >= 2:
            name = parts[0]
            try:
                vram_gb = round(float(parts[1]) / 1024.0, 1)
            except ValueError:
                vram_gb = 0.0
            if vram_gb >= best_vram:
                best_name = name
                best_vram = vram_gb
    return (best_name, best_vram) if best_name else None


def _detect_gpu_vulkan() -> str:
    if not shutil.which("vulkaninfo"):
        return ""
    try:
        proc = subprocess.run(
            ["vulkaninfo", "--summary"],
            capture_output=True,
            text=True,
            timeout=3.0,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return ""
    if proc.returncode != 0 or not proc.stdout:
        return ""
    names = re.findall(r"deviceName\s*=\s*(.+)", proc.stdout)
    non_sw = [n.strip() for n in names if "llvmpipe" not in n.lower() and "swiftshader" not in n.lower()]
    if non_sw:
        return non_sw[0]
    return names[0].strip() if names else ""


def _detect_gpu_drm(drm_root: Path = Path("/sys/class/drm")) -> tuple[str, float]:
    best_name = ""
    best_vram = 0.0
    if not drm_root.is_dir():
        return ("", 0.0)
    try:
        cards = sorted(drm_root.glob("card*/device"))
    except OSError:
        return ("", 0.0)
    for dev in cards:
        vendor_name = ""
        vram_gb = 0.0
        try:
            vendor_hex = (dev / "vendor").read_text(encoding="utf-8", errors="replace").strip().lower()
            vendor_name = _DRM_VENDORS.get(vendor_hex, vendor_hex)
        except OSError:
            pass
        try:
            vram_bytes = int((dev / "mem_info_vram_total").read_text(encoding="utf-8", errors="replace").strip())
            vram_gb = round(vram_bytes / (1024.0**3), 1)
        except (OSError, ValueError):
            pass
        if vram_gb > best_vram or (not best_name and vendor_name):
            best_name = vendor_name or best_name
            best_vram = max(best_vram, vram_gb)
    return (best_name, best_vram)


def detect_hardware(*, cache_dir: Path | None = None) -> dict[str, Any]:
    """Detect local CPU, RAM, GPU/VRAM, free disk space, and ``llama-server`` binary."""
    cpu_model, avx2 = _read_cpuinfo()
    ram_total_gb, ram_available_gb = _read_meminfo()

    gpu_name = ""
    vram_gb = 0.0
    nv = _detect_gpu_nvidia()
    if nv is not None:
        gpu_name, vram_gb = nv
    else:
        vk_name = _detect_gpu_vulkan()
        drm_name, drm_vram = _detect_gpu_drm()
        gpu_name = vk_name or drm_name
        vram_gb = drm_vram

    root = cache_dir if cache_dir is not None else LLM_CACHE_DIR
    disk_target = root if root.exists() else Path.home()
    try:
        disk_free_gb = round(shutil.disk_usage(disk_target).free / (1024.0**3), 1)
    except OSError:
        disk_free_gb = 0.0

    return {
        "cpu_model": cpu_model,
        "avx2": avx2,
        "ram_total_gb": ram_total_gb,
        "ram_available_gb": ram_available_gb,
        "gpu_name": gpu_name,
        "vram_gb": vram_gb,
        "disk_free_gb": disk_free_gb,
        "llama_server_bin": find_llama_server(cache_dir=root),
    }


def _is_model_installed(spec: LocalModelSpec, root: Path) -> bool:
    model_path = root / spec.model_file
    mmproj_path = root / spec.mmproj_file
    try:
        return (
            model_path.is_file()
            and mmproj_path.is_file()
            and model_path.stat().st_size > 0
            and mmproj_path.stat().st_size > 0
        )
    except OSError:
        return False


def _badge_for_model(spec: LocalModelSpec, *, ram_total_gb: float, vram_gb: float) -> str:
    # Strong GPU (16+ GB VRAM)
    if vram_gb >= 16.0:
        if spec.tier == "strong":
            return BADGE_RECOMMENDED if spec.min_vram_gb <= vram_gb else BADGE_FITS_GPU
        return BADGE_FITS_GPU

    # High-mid GPU (12-15.9 GB VRAM)
    if vram_gb >= 12.0:
        if spec.id in ("gemma-3-12b", "gemma-3-12b-it-qat"):
            return BADGE_RECOMMENDED
        if spec.min_vram_gb <= vram_gb:
            return BADGE_FITS_GPU
        return BADGE_NEEDS_MORE

    # Mid GPU (6-11.9 GB VRAM)
    if vram_gb >= 6.0:
        if spec.tier == "mid":
            return BADGE_RECOMMENDED if spec.id == "qwen2.5-vl-7b" else BADGE_FITS_GPU
        if spec.min_vram_gb <= vram_gb:
            return BADGE_FITS_GPU
        return BADGE_NEEDS_MORE

    # Entry GPU (4-5.9 GB VRAM)
    if vram_gb >= 4.0:
        if spec.id in ("gemma-3-4b-it", "gemma-3-4b-it-qat"):
            return BADGE_RECOMMENDED
        if spec.min_vram_gb <= vram_gb:
            return BADGE_FITS_GPU
        if spec.tier == "mid" and ram_total_gb >= spec.min_ram_gb:
            return BADGE_CPU_SLOW
        return BADGE_NEEDS_MORE

    # CPU-only (or integrated GPU with < 4 GB dedicated VRAM)
    if spec.tier == "light":
        return BADGE_RECOMMENDED if ram_total_gb >= spec.min_ram_gb else BADGE_NEEDS_MORE
    if spec.tier == "mid":
        return BADGE_CPU_SLOW if ram_total_gb >= spec.min_ram_gb else BADGE_NEEDS_MORE
    return BADGE_NEEDS_MORE


def recommend_models(hw: dict[str, Any], cache_dir: Path | None = None) -> list[dict[str, Any]]:
    """Return catalog models annotated with compatibility badge and install state."""
    root = cache_dir if cache_dir is not None else LLM_CACHE_DIR
    ram_total_gb = float(hw.get("ram_total_gb") or 0.0)
    vram_gb = float(hw.get("vram_gb") or 0.0)

    results: list[dict[str, Any]] = []
    for spec in LOCAL_MODEL_CATALOG:
        badge = _badge_for_model(spec, ram_total_gb=ram_total_gb, vram_gb=vram_gb)
        results.append(
            {
                "id": spec.id,
                "name": spec.name,
                "tier": spec.tier,
                "category": spec.category,
                "badge": badge,
                "description": spec.description,
                "installed": _is_model_installed(spec, root),
                "size_gb": spec.size_gb,
                "params_b": spec.params_b,
                "min_ram_gb": spec.min_ram_gb,
                "min_vram_gb": spec.min_vram_gb,
                "model_file": spec.model_file,
                "mmproj_file": spec.mmproj_file,
                "model_url": spec.model_url,
                "mmproj_url": spec.mmproj_url,
            }
        )
    return results


def _cleanup_paths(paths: list[Path]) -> None:
    for p in paths:
        try:
            if p.exists():
                p.unlink()
        except OSError:
            pass


def _stream_download_file(
    client: httpx.Client,
    *,
    model_id: str,
    url: str,
    dest: Path,
    on_progress: Callable[[dict[str, Any]], None] | None,
    cancel_event: threading.Event | None,
    part_paths: list[Path],
) -> None:
    if cancel_event is not None and cancel_event.is_set():
        raise DownloadCancelled(f"Download cancelled for {model_id}")

    part = dest.with_name(dest.name + ".part")
    part_paths.append(part)
    t0 = time.monotonic()
    downloaded = 0

    _validate_download_url(url)
    with client.stream("GET", url, follow_redirects=True) as resp:
        resp.raise_for_status()
        raw_len = resp.headers.get("content-length")
        total_bytes = int(raw_len) if raw_len and raw_len.isdigit() else 0

        with part.open("wb") as fh:
            for chunk in resp.iter_bytes(chunk_size=65536):
                if cancel_event is not None and cancel_event.is_set():
                    raise DownloadCancelled(f"Download cancelled for {model_id}")
                if not chunk:
                    continue
                fh.write(chunk)
                downloaded += len(chunk)
                if on_progress is not None:
                    elapsed = max(time.monotonic() - t0, 1e-6)
                    mb_done = downloaded / (1024.0 * 1024.0)
                    mb_total = total_bytes / (1024.0 * 1024.0) if total_bytes > 0 else mb_done
                    pct = round(min(100.0, (downloaded / total_bytes) * 100.0), 1) if total_bytes > 0 else 0.0
                    on_progress(
                        {
                            "model_id": model_id,
                            "pct": pct,
                            "downloaded_mb": round(mb_done, 2),
                            "total_mb": round(mb_total, 2),
                            "speed_mbps": round(mb_done / elapsed, 2),
                            "file": dest.name,
                        }
                    )

    if cancel_event is not None and cancel_event.is_set():
        raise DownloadCancelled(f"Download cancelled for {model_id}")

    os.replace(part, dest)
    if part in part_paths:
        part_paths.remove(part)


def download_model(
    model_id: str,
    *,
    cache_dir: Path | None = None,
    on_progress: Callable[[dict[str, Any]], None] | None = None,
    cancel_event: threading.Event | None = None,
    client: httpx.Client | None = None,
) -> dict[str, Any]:
    """Download a catalog model's GGUF and paired ``mmproj`` atomically."""
    spec = get_model_spec(model_id)
    if spec is None:
        raise ValueError(f"Unknown local model: {model_id!r}")

    root = cache_dir if cache_dir is not None else LLM_CACHE_DIR
    root.mkdir(parents=True, exist_ok=True)

    model_path = root / spec.model_file
    mmproj_path = root / spec.mmproj_file
    part_paths: list[Path] = []

    owns_client = client is None
    http_client = client if client is not None else httpx.Client(timeout=httpx.Timeout(30.0, read=120.0))
    try:
        for url, dest in ((spec.model_url, model_path), (spec.mmproj_url, mmproj_path)):
            _stream_download_file(
                http_client,
                model_id=spec.id,
                url=url,
                dest=dest,
                on_progress=on_progress,
                cancel_event=cancel_event,
                part_paths=part_paths,
            )
    except Exception:
        _cleanup_paths(part_paths)
        raise
    finally:
        if owns_client:
            http_client.close()

    return {
        "model_id": spec.id,
        "model_path": str(model_path),
        "mmproj_path": str(mmproj_path),
        "installed": True,
    }


LLAMA_CPP_RELEASES_API = "https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=8"
_ALLOWED_DOWNLOAD_HOSTS = frozenset(
    {
        "github.com",
        "objects.githubusercontent.com",
        "release-assets.githubusercontent.com",
        "huggingface.co",
        "hf.co",
        "cdn-lfs.hf.co",
        "cdn-lfs-us-1.hf.co",
    }
)


def _validate_download_url(url: str) -> str:
    parsed = httpx.URL(url)
    host = (parsed.host or "").lower()
    if parsed.scheme != "https" or (
        host not in _ALLOWED_DOWNLOAD_HOSTS and not host.endswith(".githubusercontent.com") and not host.endswith(".hf.co")
    ):
        raise RuntimeError(f"Blocked untrusted download host: {host or url}")
    return url


def _has_hardware_gpu(hw: dict[str, Any]) -> bool:
    """True when ``detect_hardware()`` found a real hardware GPU (excluding software renderers)."""
    gpu = str(hw.get("gpu_name") or "").strip().lower()
    vram = float(hw.get("vram_gb") or 0.0)
    if not gpu and vram <= 0.0:
        return False
    if any(sw in gpu for sw in ("llvmpipe", "swiftshader", "softpipe")):
        return False
    return bool(gpu) or vram > 0.0


def _resolve_llama_server_asset(http: httpx.Client) -> tuple[str, str]:
    """Return (asset_name, download_url) for the latest Linux x64 llama.cpp tarball.

    Prefers Vulkan (broadest AMD/Intel/NVIDIA support) or CUDA for NVIDIA GPUs when
    a hardware GPU is detected, falling back cleanly to the CPU build.
    """
    resp = http.get(
        LLAMA_CPP_RELEASES_API,
        headers={"Accept": "application/vnd.github+json", "User-Agent": "FreeDive"},
        timeout=15.0,
    )
    resp.raise_for_status()
    releases = resp.json()
    if not isinstance(releases, list):
        raise RuntimeError("Unexpected GitHub releases response")

    hw = detect_hardware()
    has_gpu = _has_hardware_gpu(hw)
    gpu_lower = str(hw.get("gpu_name") or "").lower()
    is_nvidia = "nvidia" in gpu_lower

    vulkan_match: tuple[str, str] | None = None
    cuda_match: tuple[str, str] | None = None
    cpu_match: tuple[str, str] | None = None

    for rel in releases:
        if not isinstance(rel, dict):
            continue
        for asset in rel.get("assets") or ():
            name = str(asset.get("name") or "")
            url = str(asset.get("browser_download_url") or "")
            if not (name.startswith("llama-") and name.endswith(".tar.gz") and "ubuntu" in name and "x64" in name and url):
                continue
            if "sycl" in name or "openvino" in name or "rocm" in name:
                continue
            if "vulkan" in name:
                if vulkan_match is None:
                    vulkan_match = (name, url)
            elif "cuda" in name:
                if cuda_match is None:
                    cuda_match = (name, url)
            elif name.endswith("-bin-ubuntu-x64.tar.gz"):
                if cpu_match is None:
                    cpu_match = (name, url)
        if has_gpu and (vulkan_match or (is_nvidia and cuda_match)):
            break
        if not has_gpu and cpu_match:
            break

    chosen: tuple[str, str] | None = None
    if has_gpu:
        if vulkan_match is not None:
            chosen = vulkan_match
        elif is_nvidia and cuda_match is not None:
            chosen = cuda_match
    if chosen is None:
        chosen = cpu_match
    if chosen is not None:
        return chosen[0], _validate_download_url(chosen[1])
    raise RuntimeError("No prebuilt Linux x64 llama-server release asset found")


def install_llama_server(
    cache_dir: Path | None = None,
    *,
    on_progress: Callable[[dict[str, Any]], None] | None = None,
    cancel_event: threading.Event | None = None,
    client: httpx.Client | None = None,
) -> str:
    """Download and extract official prebuilt Linux x64 ``llama-server`` + shared libs into ``<cache>/bin``."""
    root = cache_dir if cache_dir is not None else LLM_CACHE_DIR
    bin_dir = root / "bin"
    bin_dir.mkdir(parents=True, exist_ok=True)
    part_path = bin_dir / ".llama-server.tar.gz.part"
    owns_client = client is None
    http = client if client is not None else httpx.Client(follow_redirects=True, timeout=httpx.Timeout(30.0, read=60.0))
    try:
        asset_name, url = _resolve_llama_server_asset(http)
        start_t = time.monotonic()
        downloaded = 0
        with http.stream("GET", url) as resp:
            resp.raise_for_status()
            total_bytes = int(resp.headers.get("content-length") or 0)
            with part_path.open("wb") as fh:
                for chunk in resp.iter_bytes(chunk_size=131072):
                    if cancel_event is not None and cancel_event.is_set():
                        raise DownloadCancelled("Cancelled llama-server install")
                    if not chunk:
                        continue
                    fh.write(chunk)
                    downloaded += len(chunk)
                    if on_progress is not None:
                        elapsed = max(time.monotonic() - start_t, 1e-3)
                        pct = (downloaded / total_bytes * 100.0) if total_bytes > 0 else 0.0
                        on_progress(
                            {
                                "model_id": "llama-server",
                                "file": asset_name,
                                "pct": round(min(pct, 99.0), 1),
                                "downloaded_mb": round(downloaded / (1024.0 * 1024.0), 2),
                                "total_mb": round(total_bytes / (1024.0 * 1024.0), 2),
                                "speed_mbps": round((downloaded / (1024.0 * 1024.0)) / elapsed, 2),
                            }
                        )
        target_bin = bin_dir / "llama-server"
        resolved_bin_dir = bin_dir.resolve()
        with tarfile.open(part_path, "r:gz") as tf:
            for member in tf.getmembers():
                base = Path(member.name).name
                if not base or base in (".", "..") or "/" in base or "\\" in base:
                    continue
                want = base == "llama-server" or ".so" in base
                if not want:
                    continue
                dest = bin_dir / base
                if dest.parent.resolve() != resolved_bin_dir:
                    continue
                if member.issym():
                    link_target = Path(member.linkname).name
                    if not link_target or link_target in (".", ".."):
                        continue
                    if dest.exists() or dest.is_symlink():
                        dest.unlink()
                    os.symlink(link_target, dest)
                elif member.isfile():
                    src = tf.extractfile(member)
                    if src is None:
                        continue
                    tmp_dest = bin_dir / f".{base}.tmp"
                    with src, tmp_dest.open("wb") as out:
                        shutil.copyfileobj(src, out)
                    if base == "llama-server":
                        os.chmod(tmp_dest, 0o755)
                    os.replace(tmp_dest, dest)
        if not target_bin.is_file():
            raise RuntimeError("Downloaded llama.cpp archive did not contain llama-server")
        os.chmod(target_bin, 0o755)
        if on_progress is not None:
            on_progress(
                {
                    "model_id": "llama-server",
                    "file": asset_name,
                    "pct": 100.0,
                    "downloaded_mb": round(downloaded / (1024.0 * 1024.0), 2),
                    "total_mb": round(downloaded / (1024.0 * 1024.0), 2),
                    "speed_mbps": 0.0,
                }
            )
        return str(target_bin)
    except Exception:
        _cleanup_paths([part_path])
        raise
    finally:
        _cleanup_paths([part_path])
        if owns_client:
            http.close()


def delete_model(model_id: str, *, cache_dir: Path | None = None) -> bool:
    """Remove a model's GGUF, ``mmproj``, and any leftover ``.part`` files."""
    spec = get_model_spec(model_id)
    if spec is None:
        return False
    root = cache_dir if cache_dir is not None else LLM_CACHE_DIR
    targets = [
        root / spec.model_file,
        root / spec.mmproj_file,
        root / (spec.model_file + ".part"),
        root / (spec.mmproj_file + ".part"),
    ]
    removed = False
    for path in targets:
        try:
            if path.exists():
                path.unlink()
                removed = True
        except OSError:
            pass
    return removed


class LocalServerManager:
    """Manages a single localhost-only ``llama-server`` subprocess."""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._proc: subprocess.Popen[bytes] | None = None
        self._model_id: str | None = None
        self._port: int | None = None
        atexit.register(self.stop)

    def _poll_ready(self, port: int, proc: subprocess.Popen[bytes], timeout_s: float) -> bool:
        deadline = time.monotonic() + max(timeout_s, 0.1)
        health_url = f"http://127.0.0.1:{port}/health"
        models_url = f"http://127.0.0.1:{port}/v1/models"
        with httpx.Client(timeout=1.0, trust_env=False) as http:
            while time.monotonic() < deadline:
                if proc.poll() is not None:
                    return False
                try:
                    resp = http.get(health_url)
                    if resp.status_code == 200:
                        return True
                    if resp.status_code == 404:
                        resp2 = http.get(models_url)
                        if resp2.status_code == 200:
                            return True
                except httpx.HTTPError:
                    pass
                time.sleep(0.1)
        return False

    def start(
        self,
        model_id: str,
        *,
        port: int = 8088,
        cache_dir: Path | None = None,
        binary: str | None = None,
        ctx_size: int | None = None,
        ready_timeout_s: float = 120.0,
    ) -> dict[str, Any]:
        """Spawn ``llama-server`` strictly bound to ``127.0.0.1`` and wait until ready."""
        spec = get_model_spec(model_id)
        if spec is None:
            raise ValueError(f"Unknown local model: {model_id!r}")

        if ctx_size is None:
            ram_total_gb, _ = _read_meminfo()
            ctx_size = 4096 if ram_total_gb >= 6.0 else 2048

        root = cache_dir if cache_dir is not None else LLM_CACHE_DIR
        model_path = root / spec.model_file
        mmproj_path = root / spec.mmproj_file
        if not model_path.is_file() or not mmproj_path.is_file():
            raise FileNotFoundError(f"Model {model_id!r} is not installed in {root}")

        server_bin = binary or find_llama_server(cache_dir=root)
        if not server_bin:
            raise FileNotFoundError("llama-server binary not found on PATH or in ~/.cache/freedive/llm/bin")

        with self._lock:
            self._stop_locked()
            logical_cpus = max(2, os.cpu_count() or 4)
            # Physical cores for token generation avoids hyperthread contention on AVX2 CPUs;
            # full logical threads speed up vision + prompt batch prefill.
            gen_threads = max(2, logical_cpus // 2) if logical_cpus >= 4 else logical_cpus
            cmd = [
                server_bin,
                "--host",
                "127.0.0.1",
                "--port",
                str(port),
                "--model",
                str(model_path),
                "--mmproj",
                str(mmproj_path),
                "--threads",
                str(gen_threads),
                "--threads-batch",
                str(logical_cpus),
                "--batch-size",
                "1024",
                "--ubatch-size",
                "512",
                "--parallel",
                "1",
                "--flash-attn",
                "auto",
                "--cache-type-k",
                "q8_0",
                "--cache-type-v",
                "q8_0",
                "--cache-reuse",
                "256",
                "--ctx-size",
                str(ctx_size),
                "--jinja",
                "--no-webui",
            ]
            if _has_hardware_gpu(detect_hardware(cache_dir=root)):
                cmd.extend(["-ngl", "99"])
            child_env = os.environ.copy()
            bin_dir = str(Path(server_bin).resolve().parent)
            prev_ld = child_env.get("LD_LIBRARY_PATH", "")
            child_env["LD_LIBRARY_PATH"] = f"{bin_dir}:{prev_ld}" if prev_ld else bin_dir
            import tempfile as _tempfile

            err_file = _tempfile.TemporaryFile(mode="w+b")
            try:
                proc = subprocess.Popen(
                    cmd,
                    env=child_env,
                    stdout=subprocess.DEVNULL,
                    stderr=err_file,
                    start_new_session=True,
                )
            except Exception:
                err_file.close()
                raise
            self._proc = proc
            self._model_id = model_id
            self._port = port

        ready = self._poll_ready(port, proc, ready_timeout_s)
        err_tail = ""
        if not ready:
            try:
                err_file.seek(0)
                raw = err_file.read()[-4096:].decode("utf-8", errors="replace")
                lines = [ln.strip() for ln in raw.splitlines() if ln.strip()]
                err_tail = lines[-1][:180] if lines else ""
            except OSError:
                err_tail = ""
        try:
            err_file.close()
        except OSError:
            pass
        if not ready:
            self.stop()
            detail = f" ({err_tail})" if err_tail else ""
            raise RuntimeError(f"llama-server failed to become ready on 127.0.0.1:{port} for {model_id!r}{detail}")

        return {
            "running": True,
            "model_id": model_id,
            "port": port,
            "base_url": f"http://127.0.0.1:{port}/v1",
            "pid": proc.pid,
        }

    def _stop_locked(self) -> None:
        proc = self._proc
        self._proc = None
        self._model_id = None
        self._port = None
        if proc is None:
            return
        if proc.poll() is not None:
            return
        try:
            pgid = os.getpgid(proc.pid)
            os.killpg(pgid, signal.SIGTERM)
        except OSError:
            try:
                proc.terminate()
            except OSError:
                pass
        try:
            proc.wait(timeout=5.0)
            return
        except subprocess.TimeoutExpired:
            pass
        try:
            pgid = os.getpgid(proc.pid)
            os.killpg(pgid, signal.SIGKILL)
        except OSError:
            try:
                proc.kill()
            except OSError:
                pass
        try:
            proc.wait(timeout=2.0)
        except subprocess.TimeoutExpired:
            pass

    def stop(self) -> dict[str, Any]:
        """Terminate the managed ``llama-server`` process group cleanly."""
        with self._lock:
            self._stop_locked()
        return {"running": False}

    def status(self) -> dict[str, Any]:
        """Return current running state of the managed ``llama-server``."""
        with self._lock:
            if self._proc is not None and self._proc.poll() is None:
                return {
                    "running": True,
                    "model_id": self._model_id,
                    "port": self._port,
                    "base_url": f"http://127.0.0.1:{self._port}/v1",
                    "pid": self._proc.pid,
                }
            self._proc = None
            self._model_id = None
            self._port = None
            return {
                "running": False,
                "model_id": None,
                "port": None,
                "base_url": "",
            }


server_manager = LocalServerManager()


def get_server_manager() -> LocalServerManager:
    """Return the process-wide ``LocalServerManager`` singleton."""
    return server_manager
