"""Zero-LLM local CPU OCR powered by rapidocr-onnxruntime (Apache-2.0).

Pre-warmed in standby during FreeDive's 10-second splash screen so voice commands
like ``"click Submit"`` or ``"box Settings"`` resolve directly to screen pixel
coordinates in ~60-150 ms on CPU without calling any LLM.
"""

from __future__ import annotations

import io
import os
import re
import threading
import time
from typing import Any

_LOCK = threading.Lock()
_ENGINE: Any = None
_WARMUP_STARTED = False
_WARMUP_DONE = False
_WARMUP_ERROR: str | None = None

# Phrases already handled by instant.py at the current pointer position.
_POINTER_ONLY_TARGETS = frozenset(
    {"here", "there", "it", "this", "that", "left", "right", "middle", "back", "forward"}
)

_OCR_CMD_RE = re.compile(
    r"^(?P<verb>double[\s-]+click|right[\s-]+click|click(?:\s+on)?|box|highlight|circle)\s+(?P<target>.+?)\s*$",
    re.IGNORECASE,
)


def is_enabled() -> bool:
    """Return False only if explicitly disabled via FREEDIVE_OCR=0."""
    val = os.environ.get("FREEDIVE_OCR", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def ocr_ready() -> bool:
    """True once RapidOCR ONNX sessions are loaded in memory."""
    return _ENGINE is not None


def warmup_error() -> str | None:
    return _WARMUP_ERROR


def _load_engine() -> Any:
    global _ENGINE, _WARMUP_DONE, _WARMUP_ERROR
    with _LOCK:
        if _ENGINE is not None:
            return _ENGINE
        if not is_enabled():
            _WARMUP_DONE = True
            return None
        t0 = time.monotonic()
        try:
            from rapidocr_onnxruntime import RapidOCR

            # Keep CPU thread count modest so potato PCs stay responsive.
            try:
                engine = RapidOCR(intra_op_num_threads=2, inter_op_num_threads=1)
            except TypeError:
                engine = RapidOCR()
            _ENGINE = engine
            _WARMUP_ERROR = None
            elapsed = time.monotonic() - t0
            print(f"[ocr] loaded rapidocr-onnxruntime in {elapsed:.2f}s", flush=True)
            return engine
        except Exception as exc:  # noqa: BLE001
            _WARMUP_ERROR = f"{type(exc).__name__}: {exc}"
            print(f"[ocr] warmup error: {_WARMUP_ERROR}", flush=True)
            return None
        finally:
            _WARMUP_DONE = True


def warmup_async() -> None:
    """Pre-load RapidOCR ONNX models on a daemon thread during splash standby."""
    global _WARMUP_STARTED
    if not is_enabled():
        print("[ocr] disabled via FREEDIVE_OCR=0", flush=True)
        return
    with _LOCK:
        if _WARMUP_STARTED or _ENGINE is not None:
            return
        _WARMUP_STARTED = True
    threading.Thread(target=_load_engine, name="freedive-ocr-warmup", daemon=True).start()


def parse_ocr_intent(text: str) -> tuple[str, str] | None:
    """Parse short zero-LLM OCR commands like ``click Settings`` or ``box Save``.

    Returns ``(action, target)`` where ``action`` is one of
    ``"click"``, ``"double_click"``, ``"right_click"``, ``"box"``, ``"circle"``,
    or ``None`` if the utterance should go to the normal planner.
    """
    cleaned = re.sub(r"[.?!,;]+$", "", (text or "").strip())
    if not cleaned:
        return None
    m = _OCR_CMD_RE.match(cleaned)
    if not m:
        return None
    verb = re.sub(r"[\s-]+", " ", m.group("verb").lower()).strip()
    target = re.sub(r"^(?:the\s+|button\s+|tab\s+)+", "", m.group("target").strip(), flags=re.IGNORECASE)
    target = re.sub(r"\s+(?:button|tab|link|icon)$", "", target, flags=re.IGNORECASE).strip(" \"'")
    if not target or target.lower() in _POINTER_ONLY_TARGETS:
        return None
    # Keep OCR fast-path focused on concise UI labels (1..4 words).
    if len(target.split()) > 4:
        return None
    if verb == "double click":
        return ("double_click", target)
    if verb == "right click":
        return ("right_click", target)
    if verb in ("click", "click on"):
        return ("click", target)
    if verb in ("box", "highlight"):
        return ("box", target)
    if verb == "circle":
        return ("circle", target)
    return None


def _score_match(query_norm: str, candidate_norm: str, ocr_conf: float) -> float:
    """Rank OCR text candidates against the spoken target."""
    if not candidate_norm:
        return 0.0
    if candidate_norm == query_norm:
        return 3.0 + ocr_conf
    if re.search(rf"(?<!\w){re.escape(query_norm)}(?!\w)", candidate_norm):
        # Prefer tight matches over long paragraphs containing the word.
        length_bonus = len(query_norm) / max(len(candidate_norm), 1)
        return 2.0 + 0.5 * length_bonus + 0.5 * ocr_conf
    if query_norm in candidate_norm:
        length_bonus = len(query_norm) / max(len(candidate_norm), 1)
        return 1.2 + 0.4 * length_bonus + 0.4 * ocr_conf
    q_tokens = set(query_norm.split())
    c_tokens = set(candidate_norm.split())
    if q_tokens and q_tokens.issubset(c_tokens):
        return 1.0 + 0.3 * (len(q_tokens) / max(len(c_tokens), 1)) + 0.3 * ocr_conf
    return 0.0


def find_text_bbox(
    image_bytes: bytes,
    query: str,
    *,
    min_confidence: float = 0.45,
) -> tuple[int, int, int, int, str, float] | None:
    """Locate ``query`` inside a JPEG/PNG screenshot using RapidOCR.

    Returns ``(x, y, w, h, matched_text, confidence)`` in image pixel coordinates,
    or ``None`` if no matching text is found.
    """
    if not image_bytes or not query or not is_enabled():
        return None
    engine = _ENGINE or _load_engine()
    if engine is None:
        return None
    try:
        import numpy as np
        from PIL import Image

        with Image.open(io.BytesIO(image_bytes)) as img:
            rgb = img.convert("RGB")
            img_w, img_h = rgb.size
            arr = np.asarray(rgb)
        results, _ = engine(arr)
    except Exception:  # noqa: BLE001
        return None
    if not results:
        return None

    query_norm = re.sub(r"\s+", " ", query.strip().lower())
    best: tuple[float, int, int, int, int, str, float] | None = None
    for item in results:
        if not item or len(item) < 3:
            continue
        try:
            box, raw_text, conf_raw = item[0], str(item[1] or ""), float(item[2] or 0.0)
            if conf_raw < min_confidence or not box:
                continue
            cand_norm = re.sub(r"\s+", " ", raw_text.strip().lower())
            rank = _score_match(query_norm, cand_norm, conf_raw)
            if rank <= 0.0:
                continue
            xs = [float(pt[0]) for pt in box]
            ys = [float(pt[1]) for pt in box]
            x0 = max(0, min(img_w - 1, int(round(min(xs)))))
            x1 = max(x0 + 1, min(img_w, int(round(max(xs)))))
            y0 = max(0, min(img_h - 1, int(round(min(ys)))))
            y1 = max(y0 + 1, min(img_h, int(round(max(ys)))))
        except (TypeError, ValueError, IndexError):
            continue
        w = max(1, x1 - x0)
        h = max(1, y1 - y0)
        if best is None or rank > best[0]:
            best = (rank, x0, y0, w, h, raw_text.strip(), conf_raw)

    if best is None:
        return None
    _, x, y, w, h, matched, conf = best
    return (x, y, w, h, matched, conf)


def plan_ocr_lines(
    action: str,
    bbox: tuple[int, int, int, int, str, float],
    *,
    mode: str | None = None,
) -> list[str]:
    """Turn a matched OCR bounding box into FreeDive action lines.

    In ``drive`` mode, overlay annotations (``box``, ``circle``) prepend a
    cursor ``move`` to the target center so the cursor glides smoothly in sync.
    ``guide`` (and any non-drive mode) never emits cursor motion.
    """
    from .commands import quote

    x, y, w, h, matched, _ = bbox
    cx = x + w // 2
    cy = y + h // 2
    cleaned = re.sub(r"[\r\n\t]+", " ", matched).strip()[:48]
    quoted_label = quote(cleaned)
    if action == "double_click":
        return [f"double {cx} {cy}"]
    if action == "right_click":
        return [f"click {cx} {cy} right"]
    if action == "click":
        return [f"click {cx} {cy}"]
    if action == "box":
        lines = [f"box {x} {y} {w} {h} {quoted_label} color=#68C7F0"]
        if mode == "drive":
            lines.insert(0, f"move {cx} {cy}")
        return lines
    if action == "circle":
        r = max(18, int(round(max(w, h) * 0.6)))
        lines = [f"circle {cx} {cy} {r} {quoted_label} color=#68C7F0"]
        if mode == "drive":
            lines.insert(0, f"move {cx} {cy}")
        return lines
    return []
