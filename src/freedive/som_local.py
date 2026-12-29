"""Set-of-Mark (SoM) local visual grounding for icons, logos, and UI controls.

Detects salient visual elements (logos, icons, buttons, badges, inputs) on a
screenshot in ~10-25 ms on CPU using OpenCV (already bundled via RapidOCR) +
Pillow, draws compact numbered tags (#1, #2, ...) onto an internal copy of the
frame sent to the vision model, and resolves model commands like:

    circle #4 "FreeDive logo"
    box #4 "logo"
    click #4
    double #4
    move #4
    arrow #4 "logo"
    step 1 #4 "open"
    point #4 "logo"

directly into exact pixel coordinates so any small or general-purpose VLM
(Gemma 3 4B, SmolVLM2 2.2B, Qwen2.5-VL, Groq, Mistral, etc.) gets pixel-accurate
grounding on logos and icon-only controls with zero extra model RAM.
"""

from __future__ import annotations

from dataclasses import dataclass
from functools import lru_cache
from io import BytesIO
import os
import re
from typing import Any

from PIL import Image, ImageDraw, ImageFont

from .types import Frame

try:
    import cv2  # type: ignore[import-not-found]
    import numpy as np
except Exception:  # pragma: no cover - optional fallback when cv2 unavailable
    cv2 = None  # type: ignore[assignment]
    np = None  # type: ignore[assignment]

_DISABLED_VALUES = {"0", "false", "no", "off"}
_MAX_MARKS = 36

# Triggers SoM on cloud models too when the user targets visual/non-text items.
_VISUAL_TASK_RE = re.compile(
    r"\b(circle|box|highlight|underline|arrow|outline|mark|point|logo|icon|emblem|badge|avatar|symbol|button)\b",
    re.I,
)

# Local/small model prefixes where SoM is always helpful when no AX table exists.
_LOCAL_OR_COMPACT_RE = re.compile(
    r"(?:^(?:embedded_local|ollama|lmstudio|vllm):|smolvlm|moondream|gemma|minicpm|internvl|llava|granite|[-_:](?:0\.5b|500m|1b|1\.5b|2b|3b|4b)\b)",
    re.I,
)

_MARK_LINE_RE = re.compile(
    r"^(?P<prefix>(?:ink\s+)?)(?P<verb>circle|box|highlight|ellipse|underline|click|double|move|arrow|point|label)\s+#(?P<id>\d+)(?P<tail>(?:\s+.*)?)$",
    re.I,
)
_STEP_MARK_RE = re.compile(
    r"^(?P<prefix>(?:ink\s+)?)step\s+(?P<num>\d+)\s+#(?P<id>\d+)(?P<tail>(?:\s+.*)?)$",
    re.I,
)


@dataclass(frozen=True)
class VisualMark:
    """One detected visual region in screenshot pixel coordinates."""

    id: int
    x: int
    y: int
    w: int
    h: int

    @property
    def cx(self) -> int:
        return self.x + self.w // 2

    @property
    def cy(self) -> int:
        return self.y + self.h // 2

    @property
    def radius(self) -> int:
        return max(12, int(round(max(self.w, self.h) * 0.58)))

    def to_dict(self) -> dict[str, int]:
        return {
            "id": self.id,
            "x": self.x,
            "y": self.y,
            "w": self.w,
            "h": self.h,
            "cx": self.cx,
            "cy": self.cy,
            "r": self.radius,
        }


def is_enabled() -> bool:
    """True unless explicitly disabled via ``FREEDIVE_SOM=0``."""
    raw = os.environ.get("FREEDIVE_SOM", "1").strip().lower()
    return raw not in _DISABLED_VALUES


def should_annotate(provider_name: str | None, task: str, *, has_ax_table: bool) -> bool:
    """Decide whether to apply Set-of-Mark tagging on this turn."""
    if has_ax_table or not is_enabled() or cv2 is None or np is None:
        return False
    if provider_name and _LOCAL_OR_COMPACT_RE.search(provider_name):
        return True
    return bool(task and _VISUAL_TASK_RE.search(task))


def _iou(a: tuple[int, int, int, int], b: tuple[int, int, int, int]) -> float:
    ax1, ay1, aw, ah = a
    bx1, by1, bw, bh = b
    ax2, ay2 = ax1 + aw, ay1 + ah
    bx2, by2 = bx1 + bw, by1 + bh
    ix1, iy1 = max(ax1, bx1), max(ay1, by1)
    ix2, iy2 = min(ax2, bx2), min(ay2, by2)
    iw, ih = max(0, ix2 - ix1), max(0, iy2 - iy1)
    inter = iw * ih
    if inter <= 0:
        return 0.0
    union = aw * ah + bw * bh - inter
    return inter / max(1, union)


def _contains(outer: tuple[int, int, int, int], inner: tuple[int, int, int, int]) -> bool:
    ox, oy, ow, oh = outer
    ix, iy, iw, ih = inner
    return ix >= ox - 2 and iy >= oy - 2 and (ix + iw) <= (ox + ow + 2) and (iy + ih) <= (oy + oh + 2)


_BADGE_FONT_CANDIDATES = (
    "DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/liberation/LiberationSans-Bold.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    "/usr/share/fonts/noto/NotoSans-Bold.ttf",
    "/System/Library/Fonts/Helvetica.ttc",
)


@lru_cache(maxsize=16)
def _load_badge_font(size: int) -> Any:
    """Load a crisp scaled TrueType font for SoM badges, falling back safely."""
    px = max(12, int(size))
    for path in _BADGE_FONT_CANDIDATES:
        try:
            return ImageFont.truetype(path, size=px)
        except OSError:
            continue
    try:
        return ImageFont.load_default(size=px)
    except TypeError:
        return ImageFont.load_default()


def _detect_visual_regions_bgr(bgr: Any, *, max_marks: int = _MAX_MARKS) -> list[VisualMark]:
    """Detect logos, icons, buttons, and salient UI boxes from an already-decoded BGR array."""
    if cv2 is None or np is None or bgr is None or getattr(bgr, "size", 0) == 0:
        return []
    h_img, w_img = bgr.shape[:2]
    img_area = float(w_img * h_img)
    if img_area <= 0:
        return []

    gray = cv2.cvtColor(bgr, cv2.COLOR_BGR2GRAY)
    blur = cv2.GaussianBlur(gray, (3, 3), 0)

    # Combine Canny edges + local gradient so both colorful logos and subtle UI
    # buttons/cards are captured cleanly on dark or light themes.
    edges = cv2.Canny(blur, 35, 110)
    kernel = cv2.getStructuringElement(cv2.MORPH_RECT, (5, 5))
    closed = cv2.morphologyEx(edges, cv2.MORPH_CLOSE, kernel, iterations=2)

    contours, _ = cv2.findContours(closed, cv2.RETR_EXTERNAL, cv2.CHAIN_APPROX_SIMPLE)
    # Also grab inner icon/logo contours (e.g. a logo inside a header bar or card).
    contours_tree, _ = cv2.findContours(edges, cv2.RETR_LIST, cv2.CHAIN_APPROX_SIMPLE)

    candidates: list[tuple[float, tuple[int, int, int, int]]] = []
    min_dim = 16
    max_w = int(w_img * 0.45)
    max_h = int(h_img * 0.45)
    max_area = img_area * 0.18

    for cnt in (*contours, *contours_tree):
        x, y, w, h = cv2.boundingRect(cnt)
        if w < min_dim or h < min_dim or w > max_w or h > max_h:
            continue
        area = float(w * h)
        if area < 320.0 or area > max_area:
            continue
        aspect = max(w / max(1, h), h / max(1, w))
        if aspect > 9.0:
            continue

        # Score: prefer compact icons/logos/buttons with strong edge density and
        # color contrast (typical of logos, emblems, and interactive controls).
        roi_edges = edges[y : y + h, x : x + w]
        edge_density = float(np.count_nonzero(roi_edges)) / area
        if edge_density < 0.015:
            continue
        roi_bgr = bgr[y : y + h, x : x + w]
        color_std = float(np.std(roi_bgr))
        # Bonus for square-ish regions (logos/icons) and top/toolbar regions.
        square_bonus = 1.35 if aspect <= 1.8 else 1.0
        size_bonus = 1.2 if 24 <= max(w, h) <= 220 else 0.9
        score = (edge_density * 120.0 + color_std * 0.35) * square_bonus * size_bonus
        candidates.append((score, (int(x), int(y), int(w), int(h))))

    # Sort highest salience first and apply NMS + duplicate suppression.
    candidates.sort(key=lambda item: item[0], reverse=True)
    kept: list[tuple[int, int, int, int]] = []
    for _score, box in candidates:
        skip = False
        for existing in kept:
            if _iou(box, existing) > 0.45:
                skip = True
                break
            # Drop tiny nested noise inside an already-selected icon/button.
            if _contains(existing, box) and (box[2] * box[3]) < 0.65 * (existing[2] * existing[3]):
                skip = True
                break
        if not skip:
            kept.append(box)
            if len(kept) >= max_marks:
                break

    # Order reading-style (top-to-bottom bands, left-to-right) so #1, #2, ... are
    # intuitive for vision models to read.
    kept.sort(key=lambda b: (b[1] // 48, b[0]))
    return [VisualMark(id=idx, x=x, y=y, w=w, h=h) for idx, (x, y, w, h) in enumerate(kept, start=1)]


def detect_visual_regions(jpeg_bytes: bytes, *, max_marks: int = _MAX_MARKS) -> list[VisualMark]:
    """Detect logos, icons, buttons, and salient UI boxes in screenshot pixels."""
    if cv2 is None or np is None or not jpeg_bytes:
        return []
    arr = np.frombuffer(jpeg_bytes, dtype=np.uint8)
    bgr = cv2.imdecode(arr, cv2.IMREAD_COLOR)
    return _detect_visual_regions_bgr(bgr, max_marks=max_marks)


def annotate_frame(frame: Frame, *, max_marks: int = _MAX_MARKS) -> tuple[Frame, dict[int, VisualMark]]:
    """Return an internally annotated JPEG copy of ``frame`` and its ``#N`` map."""
    if cv2 is None or np is None or not frame.jpeg:
        return frame, {}
    arr = np.frombuffer(frame.jpeg, dtype=np.uint8)
    bgr = cv2.imdecode(arr, cv2.IMREAD_COLOR)
    marks = _detect_visual_regions_bgr(bgr, max_marks=max_marks)
    if not marks:
        return frame, {}

    # Convert the already-decoded BGR array directly to PIL (avoids duplicate JPEG decode).
    img = Image.fromarray(cv2.cvtColor(bgr, cv2.COLOR_BGR2RGB))
    draw = ImageDraw.Draw(img)
    w_img, h_img = img.size
    font_size = max(14, int(round(w_img / 72.0)))
    font = _load_badge_font(font_size)
    box_w = max(2, int(round(w_img / 720.0)))
    pad_x = max(5, font_size // 3)
    pad_y = max(3, font_size // 5)

    for m in marks:
        # Subtle high-contrast thin box around the region.
        x1, y1, x2, y2 = m.x, m.y, min(w_img - 1, m.x + m.w), min(h_img - 1, m.y + m.h)
        draw.rectangle([x1, y1, x2, y2], outline=(56, 189, 248), width=box_w)

        tag = f"#{m.id}"
        tb = draw.textbbox((0, 0), tag, font=font)
        tw, th = tb[2] - tb[0], tb[3] - tb[1]
        bw, bh = tw + pad_x * 2, th + pad_y * 2
        # Place badge at top-left corner of the box (clamped inside the frame).
        bx = max(0, min(w_img - bw - 1, x1))
        by = max(0, min(h_img - bh - 1, y1 - bh if y1 >= bh else y1))
        draw.rectangle([bx, by, bx + bw, by + bh], fill=(11, 18, 32), outline=(56, 189, 248), width=1)
        draw.text((bx + pad_x - tb[0], by + pad_y - tb[1]), tag, fill=(248, 250, 252), font=font)

    out = BytesIO()
    img.save(out, format="JPEG", quality=84)
    tagged = Frame(
        jpeg=out.getvalue(),
        width=frame.width,
        height=frame.height,
        t=frame.t,
        seq=frame.seq,
        display=frame.display,
        label=frame.label,
        meta=dict(frame.meta),
    )
    return tagged, {m.id: m for m in marks}


def resolve_mark_line(
    line: str,
    marks: dict[int, VisualMark],
    width: int,
    height: int,
    *,
    space: str = "pixels",
) -> str:
    """Rewrite a ``#N`` Set-of-Mark command into exact pixel or 0-1000 grid coordinates."""
    if not marks or "#" not in line:
        return line
    stripped = line.strip()
    norm = space == "norm1000"

    def _cx(px: int) -> int:
        return max(0, min(1000, int(round(px * 1000 / max(1, width))))) if norm else px

    def _cy(py: int) -> int:
        return max(0, min(1000, int(round(py * 1000 / max(1, height))))) if norm else py

    def _cw(pw: int, gx: int = 0) -> int:
        if not norm:
            return pw
        return max(1, min(1000 - gx, int(round(pw * 1000 / max(1, width)))))

    def _ch(ph: int, gy: int = 0) -> int:
        if not norm:
            return ph
        return max(1, min(1000 - gy, int(round(ph * 1000 / max(1, height)))))

    def _cr(pr: int) -> int:
        if not norm:
            return pr
        mean_dim = max(1.0, (width + height) / 2.0)
        return max(1, min(1000, int(round(pr * 1000 / mean_dim))))

    m_step = _STEP_MARK_RE.match(stripped)
    if m_step:
        mark = marks.get(int(m_step.group("id")))
        if mark is None:
            return line
        tail = m_step.group("tail") or ""
        return f"{m_step.group('prefix')}step {m_step.group('num')} {_cx(mark.cx)} {_cy(mark.cy)}{tail}"

    m = _MARK_LINE_RE.match(stripped)
    if not m:
        return line
    mark = marks.get(int(m.group("id")))
    if mark is None:
        return line

    prefix = m.group("prefix")
    verb = m.group("verb").lower()
    tail = m.group("tail") or ""

    if verb == "circle":
        if mark.w > int(mark.h * 1.45):
            ex = max(0, mark.x - 10)
            ey = max(0, mark.y - 8)
            ew = min(width - ex, mark.w + 20)
            eh = min(height - ey, mark.h + 16)
            gx, gy = _cx(ex), _cy(ey)
            return f"{prefix}ellipse {gx} {gy} {_cw(ew, gx)} {_ch(eh, gy)}{tail}"
        r = min(mark.radius, max(12, min(width, height) // 3))
        return f"{prefix}circle {_cx(mark.cx)} {_cy(mark.cy)} {_cr(r)}{tail}"
    if verb == "underline":
        ux = max(0, mark.x - 4)
        uy = min(height - 4, mark.y + mark.h + 6)
        dx = max(8, min(width - ux, mark.w + 8))
        gx, gy = _cx(ux), _cy(uy)
        return f"{prefix}pen {gx} {gy} {_cw(dx, gx)} 0"
    if verb in ("box", "highlight", "ellipse"):
        gx, gy = _cx(mark.x), _cy(mark.y)
        return f"{prefix}{verb} {gx} {gy} {_cw(mark.w, gx)} {_ch(mark.h, gy)}{tail}"
    if verb in ("click", "double", "move", "point", "label"):
        return f"{prefix}{verb} {_cx(mark.cx)} {_cy(mark.cy)}{tail}"
    if verb == "arrow":
        # Start the arrow cleanly offset from the target so it points inward.
        dx = -90 if mark.cx > width // 2 else 90
        dy = -70 if mark.cy > height // 2 else 70
        sx = max(8, min(width - 8, mark.cx + dx))
        sy = max(8, min(height - 8, mark.cy + dy))
        return f"{prefix}arrow {_cx(sx)} {_cy(sy)} {_cx(mark.cx)} {_cy(mark.cy)}{tail}"
    return line


def prompt_hint(marks: dict[int, VisualMark], *, draw_only: bool = False) -> str:
    """Static prompt hint telling the VLM how to reference visual #N tags (KV-cache friendly)."""
    if not marks:
        return ""
    hint = (
        "Visual tags #1, #2, ... are drawn on the screenshot over icons, logos, and buttons. "
        'Target any tag directly: circle #N "label", underline #N, box #N "label", click #N, double #N, arrow #N "label".'
    )
    if draw_only:
        hint += " Emit ONLY 1-2 commands for the exact requested item, then done. Never draw extra unrelated shapes."
    return hint
