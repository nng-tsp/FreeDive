"""Stream text commands from the OpenAI Responses SSE endpoint."""

import json
import os
import re
from dataclasses import asdict

from ._http import _safe_error_text, sse_json
from .base import Frame, Message, ProviderError, StreamTiming

_REASONING_MODEL_RE = re.compile(r"^(?:o[134](?:$|[-.])|gpt-[56](?:$|[-.]))", re.I)


def _is_reasoning_model(model: str) -> bool:
    name = model.rsplit("/", 1)[-1].strip()
    return bool(_REASONING_MODEL_RE.match(name))


def image_part(frame: Frame):
    return {"type": "input_image", "image_url": frame.data_url()}


def inputs(messages, images):
    items = [{"role": m.role, "content": m.content} for m in messages]
    if images:
        if not items or items[-1]["role"] != "user":
            items.append({"role": "user", "content": ""})
        text = items[-1]["content"]
        parts = [{"type": "input_text", "text": text}] if text else []
        items[-1]["content"] = parts + [image_part(f) for f in images]
    return items


def build_payload(model: str, messages: list[Message], images=(), tools=(), max_tokens: int = 800) -> dict:
    reasoning = _is_reasoning_model(model)
    body = {
        "model": model,
        "input": inputs(messages, images),
        "stream": True,
        "store": False,
        "max_output_tokens": max(max_tokens, 1024) if reasoning else max_tokens,
    }
    if reasoning:
        body["reasoning"] = {"effort": "low"}
    else:
        body["temperature"] = 0.2
    if tools:
        body["tools"] = [{"type": "function", **asdict(t)} for t in tools]
    return body


class OpenAIResponses:
    supports_images = True
    supports_audio_in = False

    def __init__(self, model="gpt-6-luna", *, api_key=None, base_url="https://api.openai.com/v1"):
        self.model = model
        self.name = f"openai:{model}"
        self.api_key = api_key
        self.base_url = base_url.rstrip("/")

    async def stream(self, messages: list[Message], *, images=(), tools=(), max_tokens=800):
        self.timing = StreamTiming()
        body = build_payload(self.model, messages, images=images, tools=tools, max_tokens=max_tokens)
        key = self.api_key or os.environ.get("OPENAI_API_KEY")
        if not key:
            raise ProviderError("no OpenAI API key (set OPENAI_API_KEY)")
        async for event in sse_json(
            f"{self.base_url}/responses",
            headers={"Authorization": f"Bearer {key}", "content-type": "application/json"},
            payload=body,
            timing=self.timing,
            base_url=self.base_url,
            model_spec=self.name,
            max_retries=0,
        ):
            kind = event.get("type")
            if kind == "response.output_text.delta":
                delta = event.get("delta")
                if delta:
                    self.timing.mark_token()
                    yield delta
            elif kind == "response.completed":
                self.timing.mark_done()
                usage = (event.get("response") or {}).get("usage") or {}
                self.timing.input_tokens = usage.get("input_tokens")
                self.timing.output_tokens = usage.get("output_tokens")
                return
            elif kind in (
                "error",
                "response.failed",
                "response.incomplete",
                "response.refusal.done",
            ):
                raise ProviderError(f"OpenAI Responses: {kind}" + _event_reason(event))
        raise ProviderError("Responses stream ended prematurely")


def _event_reason(event: dict) -> str:
    """ ": <code>: <message>" of an error event, scrubbed, or ""."""
    err = event.get("error")
    if not isinstance(err, dict):
        response = event.get("response")
        err = response.get("error") or response.get("incomplete_details") if isinstance(response, dict) else None
    if not isinstance(err, dict):
        return ""
    text = _safe_error_text(json.dumps({"error": err}).encode(), limit=200)
    return f": {text}" if text else ""


def create(model, config):
    return OpenAIResponses(
        model,
        api_key=config.api_key("openai"),
        base_url=config.base_url("openai") or "https://api.openai.com/v1",
    )
