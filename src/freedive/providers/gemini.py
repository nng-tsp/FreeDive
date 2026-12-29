"""Google Gemini `streamGenerateContent` (SSE) over httpx."""

from __future__ import annotations

import re
import sys
import time
from typing import AsyncIterator, Sequence

import httpx

from ..redact import redact_provider_text
from ._http import sse_json
from .base import Frame, Message, ProviderError, StreamTiming, ToolSpec

HELIUM_MODEL = "gemini-helium"
HELIUM_FALLBACK_MODEL = "gemini-3.5-flash-lite"
HELIUM_READ_TIMEOUT_S = 12.0
HELIUM_TIMEOUT = httpx.Timeout(connect=10.0, read=HELIUM_READ_TIMEOUT_S, write=30.0, pool=10.0)
# Sticky cooldowns so we do not ping-pong between Helium and Flash-Lite across
# turns or tasks (Session.brain() creates a new GeminiProvider per task).
HELIUM_429_COOLDOWN_S = 600.0
HELIUM_TRANSIENT_COOLDOWN_S = 60.0
_HELIUM_SKIP_UNTIL: float = 0.0


def _is_helium_fallback_error(exc: BaseException) -> str | None:
    """Return a short reason if `exc` should trigger Helium -> Flash-Lite fallback."""
    if isinstance(exc, httpx.TimeoutException):
        return f"timeout>{HELIUM_READ_TIMEOUT_S:g}s"
    status = getattr(exc, "status", None)
    if status in (429, 503):
        return f"HTTP {status}"
    text = str(exc)
    if "HTTP 503" in text:
        return "HTTP 503"
    if "HTTP 429" in text:
        return "HTTP 429"
    return None


def default_thinking(model: str) -> dict | None:
    """Lowest-latency thinking setting for a control loop.

    Gemini 2.x Flash takes `thinkingBudget: 0`; Gemini 2.5 Pro takes
    `thinkingBudget: 128`; Gemini 3.x Flash (except 3.8) uses
    `thinkingLevel: minimal`; Gemini 3.x/4.x Pro, Gemini 4 models,
    `gemini-helium`, and `gemini-3.8-flash` use `thinkingLevel: low`.
    """
    if "helium" in model:
        return {"thinkingLevel": "low"}
    m = re.search(r"gemini-(\d+)(?:\.(\d+))?", model)
    major = int(m.group(1)) if m else 2
    minor = int(m.group(2)) if m and m.group(2) is not None else 0
    if major >= 4:
        if any(tag in model for tag in ("live", "image", "tts", "embedding", "decision")):
            return None
        return {"thinkingLevel": "low"}
    if "pro" in model:
        if major >= 3:
            return {"thinkingLevel": "low"}
        if major == 2 and minor >= 5:
            return {"thinkingBudget": 128}
        return None
    if "flash" not in model:
        return None
    if major < 3:
        return {"thinkingBudget": 0}
    if major == 3 and minor >= 8:
        return {"thinkingLevel": "low"}
    return {"thinkingLevel": "minimal"}


# Gemini counts thinking tokens against maxOutputTokens: gemini-4-hydrogen at
# thinkingLevel low spent 53 to 183 of them on one planner turn, and with a
# budget below that it returned no text (finishReason MAX_TOKENS). A model
# that may think gets this much room on top of the turn's own max_tokens;
# unused room costs nothing.
THINKING_HEADROOM = 2048
# The lowest output cap among current models (gemini-4-argon and -carbon).
MAX_OUTPUT_CAP = 32768


def output_budget(max_tokens: int, thinking: dict | None) -> int:
    """maxOutputTokens for a turn of `max_tokens` visible tokens. No headroom
    when thinking is off (thinkingBudget 0) or minimal; otherwise the model
    may think, at the level asked or at its own default."""
    if thinking and (thinking.get("thinkingBudget") == 0 or thinking.get("thinkingLevel") == "minimal"):
        return max_tokens
    return max(max_tokens, min(max_tokens + THINKING_HEADROOM, MAX_OUTPUT_CAP))


def build_payload(messages: list[Message], images: Sequence[Frame], max_tokens: int, thinking: dict | None) -> dict:
    system = "\n\n".join(m.content for m in messages if m.role == "system")
    contents: list[dict] = []
    for m in messages:
        if m.role == "system":
            continue
        role = "model" if m.role == "assistant" else "user"
        contents.append({"role": role, "parts": [{"text": m.content}]})
    if images:
        if not contents or contents[-1]["role"] != "user":
            contents.append({"role": "user", "parts": []})
        parts = [{"inline_data": {"mime_type": f.mime, "data": f.b64()}} for f in images]
        contents[-1]["parts"] = parts + contents[-1]["parts"]
    gen: dict = {"maxOutputTokens": output_budget(max_tokens, thinking), "temperature": 0.2}
    if images and any(max(f.width, f.height) >= 1000 for f in images):
        gen["mediaResolution"] = "MEDIA_RESOLUTION_MEDIUM"
    if thinking:
        gen["thinkingConfig"] = dict(thinking)
    payload: dict = {"contents": contents, "generationConfig": gen}
    if system:
        payload["systemInstruction"] = {"parts": [{"text": system}]}
    return payload


def _drop_thinking_for_retry(payload: dict, exc: ProviderError) -> bool:
    """Retry a bad request once, reusing the frames encoded for this turn."""
    # Only the prefix comes from the HTTP status. The error body or an SSE
    # error on a successful response can also mention "HTTP 400".
    if not str(exc).startswith("HTTP 400 from "):
        return False
    return payload["generationConfig"].pop("thinkingConfig", None) is not None


class GeminiProvider:
    supports_images = True
    supports_audio_in = True  # via inline audio parts; the MVP streams text only
    # Gemini writes points on a 0-1000 grid whatever the prompt asks; the brain
    # converts them to the frame's pixels (commands.grid_to_frame).
    coordinate_space = "norm1000"

    def __init__(self, model: str, api_key: str | None, base_url: str, thinking: dict | None | str = "auto"):
        self.model = model.removeprefix("models/")
        self.name = f"gemini:{self.model}"
        self._key = api_key
        self.base_url = base_url
        # Flash models think by default; for a control loop latency matters more.
        self.thinking = default_thinking(self.model) if thinking == "auto" else thinking
        self.timing = StreamTiming()

    async def stream(
        self,
        messages: list[Message],
        *,
        images: Sequence[Frame] = (),
        tools: Sequence[ToolSpec] = (),
        max_tokens: int = 800,
    ) -> AsyncIterator[str]:
        if not self._key:
            raise ProviderError("no Gemini API key (set GEMINI_API_KEY)")
        global _HELIUM_SKIP_UNTIL
        headers = {"x-goog-api-key": self._key, "content-type": "application/json"}
        self.timing = StreamTiming()
        use_fallback = self.model == HELIUM_MODEL and time.monotonic() < _HELIUM_SKIP_UNTIL
        active_model = HELIUM_FALLBACK_MODEL if use_fallback else self.model
        active_thinking = default_thinking(active_model) if use_fallback else self.thinking
        payload = build_payload(messages, images, max_tokens, active_thinking)
        retried = False
        fell_back = use_fallback
        while True:
            yielded = False
            model_url = f"{self.base_url}/models/{active_model}:streamGenerateContent?alt=sse"
            model_spec = f"gemini:{active_model}"
            req_timeout = HELIUM_TIMEOUT if active_model == HELIUM_MODEL else None
            try:
                async for ev in sse_json(
                    model_url,
                    headers=headers,
                    payload=payload,
                    timing=self.timing,
                    base_url=self.base_url,
                    model_spec=model_spec,
                    timeout=req_timeout,
                    max_retries=0,
                ):
                    if "error" in ev:
                        err = ev["error"] if isinstance(ev["error"], dict) else {}
                        status = err.get("status", "unknown")
                        detail = redact_provider_text(str(err.get("message") or ""))[:200]
                        raise ProviderError(f"Gemini error: {status}" + (f": {detail}" if detail else ""))
                    for cand in ev.get("candidates", []):
                        for part in cand.get("content", {}).get("parts", []):
                            text = part.get("text")
                            if text and not part.get("thought"):
                                self.timing.mark_token()
                                # Any output rules out retrying the first request.
                                # Only a nonblank reply confirms the fallback.
                                if not yielded:
                                    yielded = not retried or not text.isspace()
                                yield text
                        if cand.get("finishReason") == "MAX_TOKENS":
                            self.timing.truncated = True
                    usage = ev.get("usageMetadata")
                    if usage:
                        self.timing.input_tokens = usage.get("promptTokenCount")
                        self.timing.output_tokens = usage.get("candidatesTokenCount")
            except (ProviderError, httpx.TimeoutException) as exc:
                if (
                    not yielded
                    and not fell_back
                    and active_model == HELIUM_MODEL
                    and (reason := _is_helium_fallback_error(exc)) is not None
                ):
                    fell_back = True
                    cooldown = HELIUM_429_COOLDOWN_S if "429" in reason else HELIUM_TRANSIENT_COOLDOWN_S
                    _HELIUM_SKIP_UNTIL = time.monotonic() + cooldown
                    active_model = HELIUM_FALLBACK_MODEL
                    payload = build_payload(messages, images, max_tokens, default_thinking(active_model))
                    self.timing = StreamTiming()
                    print(
                        f"[provider] gemini:{HELIUM_MODEL} {reason}; switching to gemini:{active_model} "
                        f"for {int(cooldown)}s",
                        file=sys.stderr,
                        flush=True,
                    )
                    continue
                if not yielded and isinstance(exc, ProviderError) and _drop_thinking_for_retry(payload, exc):
                    retried = True
                    self.timing = StreamTiming()
                    continue
                raise
            if retried and yielded and not fell_back:
                self.thinking = None
            self.timing.mark_done()
            return


def create(model: str, config) -> GeminiProvider:
    return GeminiProvider(model, config.api_key("gemini"), config.base_url("gemini"))
