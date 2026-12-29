"""OpenAI-compatible Chat Completions streaming: Ollama, LM Studio, vLLM, any
server that speaks /v1/chat/completions. OpenRouter subclasses this."""

from __future__ import annotations

from io import BytesIO
import base64
import re
from typing import AsyncIterator, Sequence
from urllib.parse import urlsplit

from ..commands import model_space
from ..config import _is_loopback
from ..redact import redact_provider_text
from ._http import is_vision_unsupported_error, sse_json, vision_unsupported_hint
from .base import Frame, Message, ProviderError, StreamTiming, ThinkStripper, ToolSpec

OLLAMA_PORT = 11434
# Thinking off on Ollama. /v1/chat/completions reads `reasoning_effort`
# ("none" turns thinking off; GPT-OSS maps it to "low"); the native /api/chat
# reads `think`. Ollama ignores fields it does not know, so both are sent and
# whichever this Ollama version reads takes effect.
OLLAMA_THINK_OFF = {"reasoning_effort": "none", "think": False}


LOCAL_VLM_MAX_DIM = 896  # Native Gemma 3 / SigLIP vision size — 3-4x faster CPU prefill.
_LOCAL_VLM_VENDORS = frozenset({"embedded_local", "ollama", "lmstudio", "vllm"})
_LOCAL_THINKING_RE = re.compile(r"(?:qwen3|deepseek|qwq|(?:^|[/:\-_])r1(?:$|[/:\-_.]))", re.I)


def _is_local_thinking_model(model: str) -> bool:
    return bool(_LOCAL_THINKING_RE.search(model))


def is_local_vlm_provider(provider_or_name: object) -> bool:
    """True when the provider is a local OpenAI-compatible endpoint that downscales frames."""
    fn = getattr(provider_or_name, "_is_local_endpoint", None)
    if callable(fn):
        try:
            return bool(fn())
        except Exception:
            pass
    name = provider_or_name if isinstance(provider_or_name, str) else getattr(provider_or_name, "name", "")
    if not isinstance(name, str) or not name.strip():
        return False
    vendor = name.split(":", 1)[0].strip().lower()
    return vendor in _LOCAL_VLM_VENDORS


def local_vlm_image_dims(width: int, height: int, provider_name: object) -> tuple[int, int]:
    """Return the exact ``(sent_w, sent_h)`` delivered to a local VLM after downscaling."""
    if width <= 0 or height <= 0:
        return (width, height)
    if not is_local_vlm_provider(provider_name) or max(width, height) <= LOCAL_VLM_MAX_DIM:
        return (width, height)
    scale = LOCAL_VLM_MAX_DIM / float(max(width, height))
    return (max(1, int(round(width * scale))), max(1, int(round(height * scale))))


def _image_data_url(frame: Frame, *, local_fast: bool) -> str:
    if not local_fast or not frame.jpeg or max(frame.width, frame.height) <= LOCAL_VLM_MAX_DIM:
        return frame.data_url()
    cached = getattr(frame, "_local_data_url", None)
    if cached is not None:
        return cached
    try:
        from PIL import Image

        with Image.open(BytesIO(frame.jpeg)) as img:
            rgb = img.convert("RGB")
            w, h = rgb.size
            if max(w, h) <= LOCAL_VLM_MAX_DIM:
                url = frame.data_url()
                object.__setattr__(frame, "_local_data_url", url)
                return url
            scale = LOCAL_VLM_MAX_DIM / float(max(w, h))
            resized = rgb.resize((max(1, int(round(w * scale))), max(1, int(round(h * scale)))), Image.Resampling.BILINEAR)
            buf = BytesIO()
            resized.save(buf, format="JPEG", quality=76, optimize=False)
            b64 = base64.b64encode(buf.getvalue()).decode("ascii")
            url = f"data:image/jpeg;base64,{b64}"
            object.__setattr__(frame, "_local_data_url", url)
            return url
    except Exception:
        return frame.data_url()


def build_payload(
    model: str,
    messages: list[Message],
    images: Sequence[Frame],
    max_tokens: int,
    *,
    local_fast: bool = False,
) -> dict:
    out: list[dict] = [{"role": m.role, "content": m.content} for m in messages]
    if images:
        if not out or out[-1]["role"] != "user":
            out.append({"role": "user", "content": ""})
        text = out[-1]["content"]
        parts: list[dict] = [
            {"type": "image_url", "image_url": {"url": _image_data_url(f, local_fast=local_fast)}} for f in images
        ]
        if text:
            parts.append({"type": "text", "text": text})
        out[-1]["content"] = parts
    return {
        "model": model,
        "messages": out,
        "stream": True,
        "max_tokens": min(max_tokens, 256) if local_fast else max_tokens,
        "temperature": 0.1 if local_fast else 0.2,
        "stream_options": {"include_usage": True},
    }


class OpenAICompatibleProvider:
    supports_images = True
    supports_audio_in = False
    vendor = "openai-compatible"

    def __init__(
        self,
        model: str,
        api_key: str | None,
        base_url: str,
        vendor: str | None = None,
        think_off: bool = False,
        reasoning_effort: str = "",
    ):
        if vendor:
            self.vendor = vendor
        # Ollama thinking models spend seconds thinking before the first
        # command line; off unless config keeps it on (is_ollama, create).
        self.think_off = think_off
        # Config reasoning_effort, only from create() below: the OpenRouter,
        # DeepSeek and Vercel subclasses build their own and never send it.
        self.reasoning_effort = reasoning_effort.strip()
        self.model = model
        self.name = f"{self.vendor}:{model}"
        self._key = api_key
        self.base_url = base_url
        self.timing = StreamTiming()
        self.coordinate_space = model_space(model)

    def headers(self) -> dict[str, str]:
        h = {"content-type": "application/json"}
        if self._key:
            h["authorization"] = f"Bearer {self._key}"
        return h

    def _is_local_endpoint(self) -> bool:
        if self.vendor in ("embedded_local", "ollama", "lmstudio", "vllm"):
            return True
        host = urlsplit(self.base_url).hostname or ""
        return _is_loopback(host)

    def payload(self, messages: list[Message], images: Sequence[Frame], max_tokens: int) -> dict:
        p = build_payload(self.model, messages, images, max_tokens, local_fast=self._is_local_endpoint())
        if self.vendor in ("embedded_local", "lmstudio") or (
            self._is_local_endpoint() and not is_ollama(self.vendor, self.base_url) and self.vendor != "vllm"
        ):
            p["cache_prompt"] = True
        if self.vendor in ("embedded_local", "lmstudio", "vllm") and _is_local_thinking_model(self.model):
            p["chat_template_kwargs"] = {"enable_thinking": False}
        if is_ollama(self.vendor, self.base_url):
            p["keep_alive"] = "15m"
        if self.think_off:
            p.update(OLLAMA_THINK_OFF)
        elif self.reasoning_effort:
            p["reasoning_effort"] = self.reasoning_effort
        return p

    async def stream(
        self,
        messages: list[Message],
        *,
        images: Sequence[Frame] = (),
        tools: Sequence[ToolSpec] = (),
        max_tokens: int = 800,
    ) -> AsyncIterator[str]:
        if not self.base_url:
            raise ProviderError(f"no base URL for {self.vendor}")
        self.timing = StreamTiming()
        stripper = ThinkStripper()
        async for ev in sse_json(
            f"{self.base_url}/chat/completions",
            headers=self.headers(),
            payload=self.payload(messages, images, max_tokens),
            timing=self.timing,
            base_url=self.base_url,
            model_spec=self.name,
            max_retries=0,
        ):
            if "error" in ev:
                err = ev["error"]
                msg = err.get("message", "") if isinstance(err, dict) else str(err)
                safe = redact_provider_text(msg)[:200]
                hint = vision_unsupported_hint(self.name) if is_vision_unsupported_error(safe) else ""
                raise ProviderError(f"{self.vendor} error: {safe}{hint}")
            for choice in ev.get("choices") or []:
                delta = choice.get("delta") or {}
                text = delta.get("content")
                if text:
                    clean = stripper.feed(text)
                    if clean:
                        self.timing.mark_token()
                        yield clean
                if choice.get("finish_reason") == "length":
                    self.timing.truncated = True
            usage = ev.get("usage")
            if usage:
                self.timing.input_tokens = usage.get("prompt_tokens")
                self.timing.output_tokens = usage.get("completion_tokens")
        tail = stripper.flush()
        if tail:
            self.timing.mark_token()
            yield tail
        self.timing.mark_done()


def is_ollama(vendor: str, base_url: str) -> bool:
    """The `ollama:` spec, or any compatible spec at Ollama's port on this Mac."""
    if vendor == "ollama":
        return True
    try:
        parts = urlsplit(base_url)
        return parts.port == OLLAMA_PORT and _is_loopback(parts.hostname)
    except ValueError:
        return False


def create(model: str, config, vendor: str = "openai-compatible") -> OpenAICompatibleProvider:
    key_vendor = vendor if vendor in config.key_envs else "openai-compatible"
    api_key = None if vendor == "embedded_local" else config.api_key(key_vendor)
    base_url = config.base_url(vendor)
    think_off = is_ollama(vendor, base_url) and not config.ollama_think(model)
    return OpenAICompatibleProvider(
        model,
        api_key,
        base_url,
        vendor=vendor,
        think_off=think_off,
        reasoning_effort=config.reasoning_effort,
    )
