"""Zero-LLM local CPU OCR powered by rapidocr-onnxruntime (Apache-2.0).

Pre-warmed in standby during FreeDive's 10-second splash screen so voice commands
like ``"click Submit"`` or ``"box Settings"`` resolve directly to screen pixel
coordinates in ~60-150 ms on CPU without calling any LLM.
"""

from __future__ import annotations

from collections import OrderedDict
import difflib
import hashlib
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
_OCR_CACHE: OrderedDict[str, tuple[int, int, float, list[Any]]] = OrderedDict()
_OCR_CACHE_MAX = 4

# Phrases already handled by instant.py at the current pointer position.
_POINTER_ONLY_TARGETS = frozenset(
    {"here", "there", "it", "this", "that", "left", "right", "middle", "back", "forward"}
)

_OCR_CMD_RE = re.compile(
    r"^(?:please\s+)?"
    r"(?P<verb>"
    r"double[\s-]+click|right[\s-]+click|click(?:\s+on)?|tap(?:\s+on)?|"
    r"hover(?:\s+over)?|move(?:\s+(?:the\s+)?cursor)?\s+to|"
    r"(?:draw\s+(?:a\s+)?|put\s+(?:a\s+)?)?box(?:\s+around)?|highlight|outline|frame|"
    r"(?:draw\s+(?:a\s+)?|put\s+(?:a\s+)?)?circle(?:\s+around)?|encircle|"
    r"underline|draw\s+(?:a\s+)?line\s+under|"
    r"(?:draw\s+(?:an?\s+)?)?arrow\s+(?:to|at)|point\s+(?:to|at)"
    r")\s+(?P<target>.+?)\s*$",
    re.IGNORECASE,
)

_TRAILING_VISUAL_NOUN_RE = re.compile(
    r"\s+(?:logo|icon|button|tab|link|emblem|badge|bar|box|field|input|text|heading|title|word|label|menu|option|section|item)$",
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

            # Use physical cores (capped at 4) so CPU-only PCs stay fast and responsive.
            threads = max(2, min(4, (os.cpu_count() or 4) // 2 or 2))
            try:
                engine = RapidOCR(intra_op_num_threads=threads, inter_op_num_threads=1)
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
    raw_target = re.sub(r"^(?:the\s+|a\s+|an\s+|button\s+|tab\s+)+", "", m.group("target").strip(), flags=re.IGNORECASE)
    stripped_target = _TRAILING_VISUAL_NOUN_RE.sub("", raw_target).strip(" \"'")
    target = stripped_target or raw_target.strip(" \"'")
    if not target or target.lower() in _POINTER_ONLY_TARGETS:
        return None
    # Keep OCR fast-path focused on concise UI labels (1..4 words).
    if len(target.split()) > 4:
        return None
    if verb == "double click":
        return ("double_click", target)
    if verb == "right click":
        return ("right_click", target)
    if verb in ("click", "click on", "tap", "tap on"):
        return ("click", target)
    if verb.startswith(("hover", "move")):
        return ("move", target)
    if "underline" in verb or "line under" in verb:
        return ("underline", target)
    if "arrow" in verb or "point" in verb:
        return ("arrow", target)
    if "circle" in verb or verb == "encircle":
        return ("circle", target)
    if any(k in verb for k in ("box", "highlight", "outline", "frame")):
        return ("box", target)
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
    # Fuzzy typo fallback for slight STT mishearings (e.g. "Gogle" -> "Google").
    if len(query_norm) >= 4:
        ratio = difflib.SequenceMatcher(None, query_norm, candidate_norm).ratio()
        if ratio >= 0.78:
            return 0.85 * ratio + 0.2 * ocr_conf
        for tok in c_tokens:
            if len(tok) >= 4:
                tr = difflib.SequenceMatcher(None, query_norm, tok).ratio()
                if tr >= 0.82:
                    return 0.8 * tr + 0.15 * ocr_conf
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
    cache_key = hashlib.sha1(image_bytes).hexdigest()
    cached = _OCR_CACHE.get(cache_key)
    if cached is not None:
        _OCR_CACHE.move_to_end(cache_key)
        img_w, img_h, scale, results = cached
    else:
        try:
            import numpy as np
            from PIL import Image

            with Image.open(io.BytesIO(image_bytes)) as img:
                rgb = img.convert("RGB")
                img_w, img_h = rgb.size
                scale = 1.0
                if img_w > 1024:
                    scale = 1024.0 / float(img_w)
                    rgb = rgb.resize((1024, max(1, int(round(img_h * scale)))), Image.Resampling.BILINEAR)
                arr = np.asarray(rgb)
            try:
                results, _ = engine(arr, use_cls=False)
            except TypeError:
                results, _ = engine(arr)
        except Exception:  # noqa: BLE001
            return None
        results = list(results or [])
        _OCR_CACHE[cache_key] = (img_w, img_h, scale, results)
        while len(_OCR_CACHE) > _OCR_CACHE_MAX:
            _OCR_CACHE.popitem(last=False)
    if not results:
        return None

    inv_scale = 1.0 / scale
    query_norm = re.sub(r"\s+", " ", query.strip().lower())
    best: tuple[float, int, int, int, int, str, float] | None = None
    for item in results:
        if not item or len(item) < 3:
            continue
        try:
            box, raw_text, conf_raw = item[0], str(item[1] or ""), float(item[2] or 0.0)
            if conf_raw < min_confidence or not box:
                continue
            xs = [float(pt[0]) * inv_scale for pt in box]
            ys = [float(pt[1]) * inv_scale for pt in box]
            x0 = max(0, min(img_w - 1, int(round(min(xs)))))
            x1 = max(x0 + 1, min(img_w, int(round(max(xs)))))
            y0 = max(0, min(img_h - 1, int(round(min(ys)))))
            y1 = max(y0 + 1, min(img_h, int(round(max(ys)))))
            # Ignore FreeDive's own top-center HUD transcript echo (quoted command text at y < 64).
            if y0 < 64 and raw_text.lstrip().startswith(('"', "“", "'")):
                continue
            cand_norm = re.sub(r"\s+", " ", raw_text.strip().lower())
            rank = _score_match(query_norm, cand_norm, conf_raw)
            if rank <= 0.0:
                continue
            w = max(1, x1 - x0)
            h = max(1, y1 - y0)
            # Slightly prefer prominent headings/logos over tiny tab titles when text scores tie.
            rank += min(0.35, h / 120.0)
        except (TypeError, ValueError, IndexError):
            continue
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
    if action == "move":
        return [f"move {cx} {cy}"]
    if action == "double_click":
        return [f"double {cx} {cy}"]
    if action == "right_click":
        return [f"click {cx} {cy} right"]
    if action == "click":
        return [f"click {cx} {cy}"]
    if action == "box":
        bx = max(0, x - 6)
        by = max(0, y - 4)
        bw = w + 12
        bh = h + 8
        lines = [f"box {bx} {by} {bw} {bh} {quoted_label} color=#68C7F0"]
        if mode == "drive":
            lines.insert(0, f"move {cx} {cy}")
        return lines
    if action == "circle":
        if w > int(h * 1.45):
            # Wide wordmarks/logos (e.g. "Google") get a tight fitted oval instead of a huge circle.
            ex = max(0, x - 14)
            ey = max(0, y - 10)
            ew = w + 28
            eh = h + 20
            lines = [f"ellipse {ex} {ey} {ew} {eh} {quoted_label} color=#68C7F0"]
        else:
            r = max(18, int(round(max(w, h) * 0.58)))
            lines = [f"circle {cx} {cy} {r} {quoted_label} color=#68C7F0"]
        if mode == "drive":
            lines.insert(0, f"move {cx} {cy}")
        return lines
    if action == "underline":
        # Draw crisp horizontal underline directly BELOW the bottom edge (never through the middle).
        ux1 = max(0, x - 4)
        uy = y + h + 6
        dx = w + 8
        lines = [f"pen {ux1} {uy} {dx} 0 color=#68C7F0"]
        if mode == "drive":
            lines.insert(0, f"move {ux1} {uy}")
        return lines
    if action == "arrow":
        ax1 = max(12, cx - 75)
        ay1 = max(12, cy - 55)
        lines = [f"arrow {ax1} {ay1} {cx} {cy} {quoted_label} color=#68C7F0"]
        if mode == "drive":
            lines.insert(0, f"move {cx} {cy}")
        return lines
    return []
