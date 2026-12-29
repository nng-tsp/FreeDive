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
_CACHE_LOCK = threading.Lock()
# Latest pre-indexed screen snapshot: (monotonic_ts, img_w, img_h, scale, thumb_bytes, results)
_LATEST_INDEX: tuple[float, int, int, float, bytes, list[Any]] | None = None
_PREINDEX_LOCK = threading.Lock()
_PREINDEX_EVENT = threading.Event()
_PREINDEX_PENDING: bytes | None = None
_PREINDEX_THREAD_STARTED = False
_PREINDEX_MIN_INTERVAL_S = 1.5
_PREINDEX_DEBOUNCE_S = 0.35
_PREINDEX_THUMB_SIZE = (32, 18)
OCR_MAX_DIM = 1440

# Phrases already handled by instant.py at the current pointer position.
_POINTER_ONLY_TARGETS = frozenset(
    {"here", "there", "it", "this", "that", "left", "right", "middle", "back", "forward"}
)

_OCR_CMD_RE = re.compile(
    r"^(?:please\s+)?"
    r"(?P<verb>"
    r"double[\s-]+click|right[\s-]+click|middle[\s-]+click|click(?:\s+on)?|tap(?:\s+on)?|"
    r"press(?:\s+on)?|select|focus(?:\s+on)?|"
    r"hover(?:\s+over)?|move(?:\s+(?:the\s+)?cursor)?\s+to|"
    r"(?:draw\s+(?:a\s+)?|put\s+(?:a\s+)?)?box(?:\s+around)?|highlight|outline|frame|"
    r"(?:draw\s+(?:a\s+)?|put\s+(?:a\s+)?)?circle(?:\s+around)?|encircle|"
    r"underline|draw\s+(?:a\s+)?line\s+under|"
    r"(?:draw\s+(?:an?\s+)?)?arrow\s+(?:to|at)|point\s+(?:to|at)"
    r")\s+(?P<target>.+?)\s*$",
    re.IGNORECASE,
)

_TRAILING_VISUAL_NOUN_RE = re.compile(
    r"(?:\s+(?:logo|icon|image|picture|graphic|symbol|button|tab|link|emblem|badge|bar|box|field|input|text|heading|title|word|label|menu|option|section|item))+$",
    re.IGNORECASE,
)


def is_enabled() -> bool:
    """Return False only if explicitly disabled via FREEDIVE_OCR=0."""
    val = os.environ.get("FREEDIVE_OCR", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def preindex_enabled() -> bool:
    """True unless explicitly disabled via FREEDIVE_OCR_PREINDEX=0."""
    if not is_enabled():
        return False
    val = os.environ.get("FREEDIVE_OCR_PREINDEX", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def _frame_thumb(image_bytes: bytes) -> bytes | None:
    """Compute a tiny 32x18 grayscale fingerprint (~0.3 ms) for screen-change detection."""
    try:
        from PIL import Image

        with Image.open(io.BytesIO(image_bytes)) as img:
            return img.convert("L").resize(_PREINDEX_THUMB_SIZE, Image.Resampling.BILINEAR).tobytes()
    except Exception:  # noqa: BLE001
        return None


def _thumb_diff_stats(a: bytes | None, b: bytes | None) -> tuple[float, float]:
    """Return ``(mean_diff, max_4x4_block_diff)`` (0..255) between two thumbnails."""
    if not a or not b or len(a) != len(b):
        return (255.0, 255.0)
    w, h = _PREINDEX_THUMB_SIZE
    expected = w * h
    if len(a) != expected:
        mean = sum(abs(x - y) for x, y in zip(a, b)) / float(len(a))
        return (mean, mean)
    diffs = [abs(x - y) for x, y in zip(a, b)]
    mean_diff = sum(diffs) / float(expected)
    x_edges = [int(round(i * w / 4.0)) for i in range(5)]
    y_edges = [int(round(j * h / 4.0)) for j in range(5)]
    max_block = 0.0
    for gy in range(4):
        y0, y1 = y_edges[gy], y_edges[gy + 1]
        for gx in range(4):
            x0, x1 = x_edges[gx], x_edges[gx + 1]
            blk_sum = 0
            blk_cnt = 0
            for row in range(y0, y1):
                base = row * w
                for col in range(x0, x1):
                    blk_sum += diffs[base + col]
                    blk_cnt += 1
            if blk_cnt > 0:
                blk_mean = blk_sum / float(blk_cnt)
                if blk_mean > max_block:
                    max_block = blk_mean
    return (mean_diff, max_block)


def _thumb_diff(a: bytes | None, b: bytes | None) -> float:
    """Mean absolute pixel difference (0..255) between two thumbnails."""
    return _thumb_diff_stats(a, b)[0]


def _run_ocr_and_cache(image_bytes: bytes, engine: Any, *, thumb: bytes | None = None) -> tuple[int, int, float, list[Any]] | None:
    global _LATEST_INDEX
    try:
        import numpy as np
        from PIL import Image

        with Image.open(io.BytesIO(image_bytes)) as img:
            rgb = img.convert("RGB")
            img_w, img_h = rgb.size
            if thumb is None:
                thumb = rgb.convert("L").resize(_PREINDEX_THUMB_SIZE, Image.Resampling.BILINEAR).tobytes()
            scale = 1.0
            if img_w > OCR_MAX_DIM:
                scale = float(OCR_MAX_DIM) / float(img_w)
                rgb = rgb.resize((OCR_MAX_DIM, max(1, int(round(img_h * scale)))), Image.Resampling.BILINEAR)
            arr = np.asarray(rgb)
        try:
            results, _ = engine(arr, use_cls=False)
        except TypeError:
            results, _ = engine(arr)
    except Exception:  # noqa: BLE001
        return None
    res_list = list(results or [])
    cache_key = hashlib.sha1(image_bytes).hexdigest()
    now = time.monotonic()
    with _CACHE_LOCK:
        _OCR_CACHE[cache_key] = (img_w, img_h, scale, res_list)
        _OCR_CACHE.move_to_end(cache_key)
        while len(_OCR_CACHE) > _OCR_CACHE_MAX:
            _OCR_CACHE.popitem(last=False)
        if thumb:
            _LATEST_INDEX = (now, img_w, img_h, scale, thumb, res_list)
    return (img_w, img_h, scale, res_list)


def _preindex_worker() -> None:
    global _PREINDEX_PENDING
    last_run = 0.0
    while True:
        _PREINDEX_EVENT.wait()
        # Debounce rapid frame bursts (scrolling / video) so we only index settled screens.
        time.sleep(_PREINDEX_DEBOUNCE_S)
        with _PREINDEX_LOCK:
            payload = _PREINDEX_PENDING
            _PREINDEX_PENDING = None
            _PREINDEX_EVENT.clear()
        if not payload or not preindex_enabled():
            continue
        engine = _ENGINE
        if engine is None:
            continue
        now = time.monotonic()
        wait_s = _PREINDEX_MIN_INTERVAL_S - (now - last_run)
        if wait_s > 0.0:
            time.sleep(min(wait_s, _PREINDEX_MIN_INTERVAL_S))
            with _PREINDEX_LOCK:
                if _PREINDEX_PENDING is not None:
                    payload = _PREINDEX_PENDING
                    _PREINDEX_PENDING = None
                    _PREINDEX_EVENT.clear()
        cache_key = hashlib.sha1(payload).hexdigest()
        with _CACHE_LOCK:
            if cache_key in _OCR_CACHE:
                continue
            latest_thumb = _LATEST_INDEX[4] if _LATEST_INDEX is not None else None
        thumb = _frame_thumb(payload)
        if latest_thumb is not None:
            mean_d, max_blk_d = _thumb_diff_stats(thumb, latest_thumb)
            if mean_d < 1.8 and max_blk_d < 9.0:
                continue
        _run_ocr_and_cache(payload, engine, thumb=thumb)
        last_run = time.monotonic()


def schedule_preindex(image_bytes: bytes) -> None:
    """Queue the newest screen frame for debounced background OCR pre-indexing.

    Zero-overhead when idle: sleeps completely until a new frame arrives, only
    runs once RapidOCR is already warmed up, and skips unchanged screens.
    """
    global _PREINDEX_PENDING, _PREINDEX_THREAD_STARTED
    if not image_bytes or _ENGINE is None or not preindex_enabled():
        return
    with _PREINDEX_LOCK:
        _PREINDEX_PENDING = image_bytes
        if not _PREINDEX_THREAD_STARTED:
            _PREINDEX_THREAD_STARTED = True
            threading.Thread(
                target=_preindex_worker,
                name="freedive-ocr-preindex",
                daemon=True,
            ).start()
        _PREINDEX_EVENT.set()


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
    if verb == "middle click":
        return ("middle_click", target)
    if verb in ("click", "click on", "tap", "tap on", "press", "press on", "select", "focus", "focus on"):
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
    with _CACHE_LOCK:
        cached = _OCR_CACHE.get(cache_key)
        if cached is not None:
            _OCR_CACHE.move_to_end(cache_key)
        latest = _LATEST_INDEX

    if cached is not None:
        img_w, img_h, scale, results = cached
    else:
        # Fast path (~2-5 ms): reuse a fresh background pre-indexed screen only when
        # both whole-screen mean diff AND every 4x4 grid block diff stay tiny (so a
        # newly opened dropdown/context menu always triggers fresh OCR).
        reused = None
        thumb = None
        if latest is not None and (time.monotonic() - latest[0]) <= 6.0:
            thumb = _frame_thumb(image_bytes)
            mean_d, max_blk_d = _thumb_diff_stats(thumb, latest[4])
            if mean_d < 1.8 and max_blk_d < 9.0:
                reused = (latest[1], latest[2], latest[3], latest[5])
        if reused is not None:
            img_w, img_h, scale, results = reused
        else:
            fresh = _run_ocr_and_cache(image_bytes, engine, thumb=thumb)
            if fresh is None:
                return None
            img_w, img_h, scale, results = fresh
    if not results:
        return None

    inv_scale = 1.0 / scale
    query_norm = re.sub(r"\s+", " ", query.strip().lower())
    best: tuple[float, int, int, int, int, str, float] | None = None
    entries: list[tuple[int, int, int, int, str, float]] = []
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
            text_clean = raw_text.strip()
            if not text_clean:
                continue
            entries.append((x0, y0, x1, y1, text_clean, conf_raw))
            cand_norm = re.sub(r"\s+", " ", text_clean.lower())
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
            best = (rank, x0, y0, w, h, text_clean, conf_raw)

    # Adjacent same-row word-box merging so multi-word buttons like "Sign In",
    # "Save Changes", or "New Tab" match accurately when RapidOCR splits words.
    if len(entries) >= 2:
        row_sorted = sorted(entries, key=lambda e: (e[1], e[0]))
        max_chain = max(2, min(5, len(query_norm.split()) + 1))
        for i, (ax0, ay0, ax1, ay1, atext, aconf) in enumerate(row_sorted):
            mx0, my0, mx1, my1 = ax0, ay0, ax1, ay1
            mtext = atext
            mconf = aconf
            last_x1 = ax1
            last_cy = (ay0 + ay1) * 0.5
            last_h = max(1, ay1 - ay0)
            chain_len = 1
            for j in range(i + 1, len(row_sorted)):
                if chain_len >= max_chain:
                    break
                bx0, by0, bx1, by1, btext, bconf = row_sorted[j]
                bh = max(1, by1 - by0)
                bcy = (by0 + by1) * 0.5
                max_h = max(last_h, bh)
                min_h = min(last_h, bh)
                if abs(bcy - last_cy) > max_h * 0.55 or (max_h / float(min_h)) > 1.8:
                    continue
                gap = bx0 - last_x1
                if gap < -min_h * 0.3 or gap > max(28, int(max_h * 2.2)):
                    continue
                mx0 = min(mx0, bx0)
                my0 = min(my0, by0)
                mx1 = max(mx1, bx1)
                my1 = max(my1, by1)
                mtext = f"{mtext} {btext}"
                mconf = min(mconf, bconf)
                last_x1 = bx1
                last_cy = (last_cy + bcy) * 0.5
                last_h = max(last_h, bh)
                chain_len += 1
                cand_norm = re.sub(r"\s+", " ", mtext.lower())
                rank = _score_match(query_norm, cand_norm, mconf)
                if rank <= 0.0:
                    continue
                mw = max(1, mx1 - mx0)
                mh = max(1, my1 - my0)
                rank += min(0.35, mh / 120.0)
                if best is None or rank > best[0]:
                    best = (rank, mx0, my0, mw, mh, mtext, mconf)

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
    if action == "middle_click":
        return [f"click {cx} {cy} middle"]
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
        return [f"arrow {ax1} {ay1} {cx} {cy} {quoted_label} color=#68C7F0"]
    return []
