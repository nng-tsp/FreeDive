//! Fullscreen transparent, non-focusable, 100% click-through Wayland drawing
//! overlay (`zwlr_layer_shell_v1` + double-buffered `wl_shm` ARGB8888).
//!
//! - Layer-shell namespace: `"freedive-overlay"`
//! - Anchored to all 4 edges (`ANCHOR_TOP | BOTTOM | LEFT | RIGHT = 15`),
//!   `exclusive_zone = 0`, `keyboard_interactivity = 0`, and an **empty**
//!   `wl_region` input region so every mouse click passes straight through.
//! - **0% idle CPU**: the compositor thread parks on `mpsc::Receiver::recv()`
//!   and wakes only when a command arrives or during a brief ~250 ms animation
//!   (~30 fps) after an update.
//! - Renders every verb from `src/freedive/draw.py` using pure Rust software
//!   rasterization + `ab_glyph` / `epaint_default_fonts` (zero new crates).
//! - Atomically persists `current_overlay.json` and `current_overlay.png` under
//!   `~/.cache/freedive/overlays/<session_id>/` (dir `0o700`, files `0o600`),
//!   pruning stale dirs on startup and cleaning up on shutdown.

#[cfg(target_os = "linux")]
use std::path::Path;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

pub const OVERLAY_NAMESPACE: &str = "freedive-overlay";
pub const DEFAULT_OUT_WIDTH: u32 = 1680;
pub const DEFAULT_OUT_HEIGHT: u32 = 1050;
pub const ANIM_DURATION: Duration = Duration::from_millis(250);
pub const ANIM_FRAME_INTERVAL: Duration = Duration::from_millis(33);
#[cfg(target_os = "linux")]
const STALE_CACHE_MAX_AGE: Duration = Duration::from_secs(2 * 60 * 60);

/// Twilight palette defaults (`[r, g, b, a]`).
pub const TWILIGHT_PANEL: [u8; 4] = [0x16, 0x20, 0x2E, 0xE6]; // #16202EE6
pub const TWILIGHT_SUBCARD: [u8; 4] = [0x10, 0x17, 0x22, 0xE6]; // #101722E6
pub const TWILIGHT_BORDER: [u8; 4] = [0x23, 0x33, 0x48, 0xE6]; // #233348E6
pub const TWILIGHT_SKY: [u8; 4] = [0x68, 0xC7, 0xF0, 0xFF]; // #68C7F0
pub const TWILIGHT_SOFT_SKY: [u8; 4] = [0x4B, 0x9E, 0xC8, 0xFF]; // #4B9EC8
pub const TWILIGHT_MINT: [u8; 4] = [0x6F, 0xD6, 0xA8, 0xFF]; // #6FD6A8
pub const TWILIGHT_RED: [u8; 4] = [0xE8, 0x8B, 0x8B, 0xFF]; // #E88B8B
const TWILIGHT_TEXT: [u8; 4] = [0xEA, 0xF4, 0xFC, 0xFF];
const TWILIGHT_MUTED_TEXT: [u8; 4] = [0xB6, 0xC6, 0xD8, 0xFF];

/// Scale factor from screenshot coordinates to logical output coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoordScale {
    pub out_w: u32,
    pub out_h: u32,
    pub frame_w: u32,
    pub frame_h: u32,
}

impl CoordScale {
    pub fn new(out_w: u32, out_h: u32, frame_w: u32, frame_h: u32) -> Self {
        let ow = out_w.max(1);
        let oh = out_h.max(1);
        let fw = if frame_w == 0 { ow } else { frame_w };
        let fh = if frame_h == 0 { oh } else { frame_h };
        Self {
            out_w: ow,
            out_h: oh,
            frame_w: fw,
            frame_h: fh,
        }
    }

    pub fn sx(self) -> f32 {
        self.out_w as f32 / self.frame_w as f32
    }

    pub fn sy(self) -> f32 {
        self.out_h as f32 / self.frame_h as f32
    }

    pub fn sr(self) -> f32 {
        (self.sx() + self.sy()) * 0.5
    }

    pub fn pt(self, x: f32, y: f32) -> (f32, f32) {
        (x * self.sx(), y * self.sy())
    }

    pub fn size(self, w: f32, h: f32) -> (f32, f32) {
        (w * self.sx(), h * self.sy())
    }

    pub fn radius(self, r: f32) -> f32 {
        (r * self.sr()).max(1.0)
    }
}

/// Parse a `draw.py` color name or `#RRGGBB[AA]` hex string into `[r, g, b, a]`.
pub fn parse_color(raw: &str) -> Option<[u8; 4]> {
    let s = raw.trim().to_ascii_lowercase();
    if let Some(hex) = s.strip_prefix('#') {
        return match hex.len() {
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some([r, g, b, 0xFF])
            }
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()?.max(0x40);
                Some([r, g, b, a])
            }
            _ => None,
        };
    }
    match s.as_str() {
        "red" => Some(TWILIGHT_RED),
        "orange" => Some([0xF5, 0xA9, 0x7F, 0xFF]),
        "yellow" => Some([0xEE, 0xD4, 0x9F, 0xFF]),
        "green" | "mint" => Some(TWILIGHT_MINT),
        "teal" => Some([0x5B, 0xC4, 0xC4, 0xFF]),
        "cyan" | "sky" => Some(TWILIGHT_SKY),
        "blue" => Some(TWILIGHT_SOFT_SKY),
        "indigo" => Some([0x8A, 0xAD, 0xF4, 0xFF]),
        "purple" => Some([0xB4, 0xA0, 0xF0, 0xFF]),
        "pink" => Some([0xF0, 0xA3, 0xC2, 0xFF]),
        "brown" => Some([0xC2, 0x9A, 0x7A, 0xFF]),
        "gray" | "grey" => Some([0x94, 0xA3, 0xB8, 0xFF]),
        "white" => Some([0xEA, 0xF4, 0xFC, 0xFF]),
        "black" => Some([0x0D, 0x12, 0x1A, 0xFF]),
        _ => None,
    }
}

/// Geometry of one rendered overlay item in screenshot coordinates.
#[derive(Debug, Clone, PartialEq)]
pub enum OverlayShape {
    Box {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        label: Option<String>,
    },
    Circle {
        x: f32,
        y: f32,
        r: f32,
        label: Option<String>,
    },
    Ellipse {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        label: Option<String>,
    },
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    },
    Arrow {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        label: Option<String>,
        straight: bool,
    },
    Stroke {
        pts: Vec<(f32, f32)>,
    },
    Pen {
        start: (f32, f32),
        moves: Vec<(f32, f32)>,
    },
    Marker {
        start: (f32, f32),
        moves: Vec<(f32, f32)>,
    },
    Step {
        n: u32,
        x: f32,
        y: f32,
        label: Option<String>,
    },
    Label {
        x: f32,
        y: f32,
        text: String,
    },
    Card {
        x: f32,
        y: f32,
        text: String,
    },
    Text {
        x: f32,
        y: f32,
        text: String,
    },
    Answer {
        x: Option<f32>,
        y: Option<f32>,
        text: String,
    },
}

/// Immutable snapshot of the active rendered premultiplied ARGB8888 overlay buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlaySnapshot {
    pub width: u32,
    pub height: u32,
    pub argb_premul: Vec<u8>,
}

/// Thread-safe handle to the latest active [`OverlaySnapshot`] (`None` when empty).
pub type SharedOverlaySnapshot = std::sync::Arc<std::sync::RwLock<Option<std::sync::Arc<OverlaySnapshot>>>>;

/// Cursor motion target or polyline path in screenshot coordinates derived from an overlay shape.
#[derive(Debug, Clone, PartialEq)]
pub enum CursorMotion {
    Point(f32, f32),
    Path(Vec<(f32, f32)>),
}

impl CursorMotion {
    /// Sample the cursor position at normalized progress `t` in `0.0..=1.0`.
    pub fn sample(&self, progress: f32) -> Option<(f32, f32)> {
        let t = progress.clamp(0.0, 1.0);
        match self {
            Self::Point(x, y) => Some((*x, *y)),
            Self::Path(pts) => match pts.as_slice() {
                [] => None,
                [only] => Some(*only),
                many => {
                    let mut total = 0.0f32;
                    for seg in many.windows(2) {
                        total += (seg[1].0 - seg[0].0).hypot(seg[1].1 - seg[0].1);
                    }
                    if total <= 1e-4 {
                        return many.last().copied();
                    }
                    let target = total * t;
                    let mut acc = 0.0f32;
                    for seg in many.windows(2) {
                        let len = (seg[1].0 - seg[0].0).hypot(seg[1].1 - seg[0].1);
                        if acc + len >= target || len <= 1e-4 {
                            let local = if len <= 1e-4 { 1.0 } else { ((target - acc) / len).clamp(0.0, 1.0) };
                            return Some((
                                seg[0].0 + (seg[1].0 - seg[0].0) * local,
                                seg[0].1 + (seg[1].1 - seg[0].1) * local,
                            ));
                        }
                        acc += len;
                    }
                    many.last().copied()
                }
            },
        }
    }

    /// Final resting point of this cursor motion.
    pub fn endpoint(&self) -> Option<(f32, f32)> {
        self.sample(1.0)
    }
}

impl OverlayShape {
    fn anchor(&self) -> Option<(f32, f32)> {
        match self {
            Self::Box { x, y, w, h, .. } | Self::Ellipse { x, y, w, h, .. } => Some((x + w * 0.5, y + h * 0.5)),
            Self::Circle { x, y, .. }
            | Self::Step { x, y, .. }
            | Self::Label { x, y, .. }
            | Self::Card { x, y, .. }
            | Self::Text { x, y, .. } => Some((*x, *y)),
            Self::Line { x1, y1, x2, y2 } | Self::Arrow { x1, y1, x2, y2, .. } => {
                Some(((x1 + x2) * 0.5, (y1 + y2) * 0.5))
            }
            Self::Stroke { pts } => pts.first().copied(),
            Self::Pen { start, .. } | Self::Marker { start, .. } => Some(*start),
            Self::Answer {
                x: Some(x), y: Some(y), ..
            } => Some((*x, *y)),
            Self::Answer { .. } => None,
        }
    }

    /// Extract the Drive-mode cursor motion target or path in screenshot coordinates.
    pub fn cursor_motion(&self) -> Option<CursorMotion> {
        match self {
            Self::Box { x, y, w, h, .. } | Self::Ellipse { x, y, w, h, .. } => {
                Some(CursorMotion::Point(x + w * 0.5, y + h * 0.5))
            }
            Self::Circle { x, y, .. }
            | Self::Step { x, y, .. }
            | Self::Label { x, y, .. }
            | Self::Card { x, y, .. }
            | Self::Text { x, y, .. } => Some(CursorMotion::Point(*x, *y)),
            Self::Answer {
                x: Some(x), y: Some(y), ..
            } => Some(CursorMotion::Point(*x, *y)),
            Self::Answer { .. } => None,
            Self::Line { x1, y1, x2, y2 } | Self::Arrow { x1, y1, x2, y2, .. } => {
                Some(CursorMotion::Path(vec![(*x1, *y1), (*x2, *y2)]))
            }
            Self::Stroke { pts } => (!pts.is_empty()).then(|| CursorMotion::Path(pts.clone())),
            Self::Pen { start, moves } | Self::Marker { start, moves } => {
                let mut pts = Vec::with_capacity(moves.len() + 1);
                let mut cur = *start;
                pts.push(cur);
                for &(dx, dy) in moves {
                    cur = (cur.0 + dx, cur.1 + dy);
                    pts.push(cur);
                }
                Some(CursorMotion::Path(pts))
            }
        }
    }
}

/// Extract Drive-mode cursor motion for a `draw.py` command line.
pub fn cursor_motion_for_line(raw: &str) -> Option<CursorMotion> {
    match parse_draw_line(raw)? {
        DrawDirective::Add(item) => item.shape.cursor_motion(),
        _ => None,
    }
}

/// Extract Drive-mode cursor motion for a live `ink.draw` wire payload.
pub fn cursor_motion_for_ink(shape: &str, params: &Value, color: Option<&str>) -> Option<CursorMotion> {
    match parse_ink_draw(shape, params, color)? {
        DrawDirective::Add(item) => item.shape.cursor_motion(),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OverlayItem {
    pub id: Option<String>,
    pub verb: String,
    pub shape: OverlayShape,
    pub color: [u8; 4],
    pub width: f32,
    pub raw: String,
}

impl OverlayItem {
    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "verb": self.verb,
            "color": format!("#{:02x}{:02x}{:02x}{:02x}", self.color[0], self.color[1], self.color[2], self.color[3]),
            "width": self.width,
            "raw": self.raw,
        })
    }
}

/// Parsed directive from one `draw.py` line.
#[derive(Debug, Clone, PartialEq)]
pub enum DrawDirective {
    Add(OverlayItem),
    EraseId(String),
    EraseLast,
    EraseRect { x: f32, y: f32, w: f32, h: f32 },
    Clear,
}

fn tokenize_draw(rest: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let chars: Vec<char> = rest.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && (chars[i].is_whitespace() || chars[i] == ',') {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let ch = chars[i];
        if ch == '"' || ch == '\'' {
            let quote = ch;
            i += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < chars.len() {
                let c = chars[i];
                if c == '\\' && i + 1 < chars.len() {
                    let next = chars[i + 1];
                    match next {
                        'n' => s.push('\n'),
                        't' => s.push('\t'),
                        '\\' | '"' | '\'' => s.push(next),
                        other => {
                            s.push('\\');
                            s.push(other);
                        }
                    }
                    i += 2;
                    continue;
                }
                if c == quote {
                    closed = true;
                    i += 1;
                    break;
                }
                s.push(c);
                i += 1;
            }
            if !closed {
                return None;
            }
            out.push(format!("\x00Q{s}"));
        } else {
            let mut tok = String::new();
            while i < chars.len() && !chars[i].is_whitespace() && chars[i] != ',' {
                let c = chars[i];
                tok.push(c);
                i += 1;
                if c == '=' && i < chars.len() && (chars[i] == '"' || chars[i] == '\'') {
                    let quote = chars[i];
                    i += 1;
                    let mut closed = false;
                    while i < chars.len() {
                        let qc = chars[i];
                        if qc == '\\' && i + 1 < chars.len() {
                            match chars[i + 1] {
                                'n' => tok.push('\n'),
                                't' => tok.push('\t'),
                                '\\' | '"' | '\'' => tok.push(chars[i + 1]),
                                other => {
                                    tok.push('\\');
                                    tok.push(other);
                                }
                            }
                            i += 2;
                            continue;
                        }
                        if qc == quote {
                            closed = true;
                            i += 1;
                            break;
                        }
                        tok.push(qc);
                        i += 1;
                    }
                    if !closed {
                        return None;
                    }
                    break;
                }
            }
            out.push(tok);
        }
    }
    Some(out)
}

fn as_quoted(tok: &str) -> Option<&str> {
    tok.strip_prefix("\x00Q")
}

fn as_num(tok: &str) -> Option<f32> {
    if tok.starts_with("\x00Q") {
        return None;
    }
    tok.parse::<f32>().ok().filter(|v| v.is_finite())
}

#[derive(Default)]
struct DrawOpts {
    id: Option<String>,
    color: Option<[u8; 4]>,
    width: Option<f32>,
    label: Option<String>,
    straight: bool,
}

fn parse_opts(tokens: &[String]) -> DrawOpts {
    let mut opts = DrawOpts::default();
    for tok in tokens {
        if as_quoted(tok).is_some() {
            continue;
        }
        if let Some(id) = tok.strip_prefix('@') {
            if !id.is_empty() && id.len() <= 24 {
                opts.id = Some(id.to_string());
            }
            continue;
        }
        let lower = tok.to_ascii_lowercase();
        if let Some((k, v)) = tok.split_once('=') {
            match k.to_ascii_lowercase().as_str() {
                "id" if !v.is_empty() && v.len() <= 24 => opts.id = Some(v.to_string()),
                "color" | "colour" => {
                    if let Some(c) = parse_color(v) {
                        opts.color = Some(c);
                    }
                }
                "width" => {
                    if let Ok(w) = v.parse::<f32>()
                        && w.is_finite()
                    {
                        opts.width = Some(w.clamp(1.0, 24.0));
                    }
                }
                "label" | "text" if !v.is_empty() => {
                    opts.label = Some(v.to_string());
                }
                _ => {} // ignore macOS-only speed/icon gracefully
            }
        } else if lower == "straight" {
            opts.straight = true;
        } else if lower == "keep" {
            // Layer stays persistent until clear/erase by default.
        } else if let Some(c) = parse_color(&lower) {
            opts.color = Some(c);
        }
    }
    opts
}

/// Parse one `src/freedive/draw.py` command line into a [`DrawDirective`].
pub fn parse_draw_line(raw: &str) -> Option<DrawDirective> {
    let mut trimmed = raw.trim();
    if let Some((head, after)) = trimmed.get(..4).zip(trimmed.get(4..))
        && head.eq_ignore_ascii_case("draw")
        && after.starts_with(char::is_whitespace)
    {
        trimmed = after.trim_start();
    }
    if trimmed.is_empty() {
        return None;
    }
    let end = trimmed
        .find(|c: char| !(c.is_ascii_alphabetic() || c == '_'))
        .unwrap_or(trimmed.len());
    if end == 0 {
        return None;
    }
    let (word, rest) = trimmed.split_at(end);
    if rest.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let word_lower = word.to_ascii_lowercase();
    let verb = match word_lower.as_str() {
        "rect" | "rectangle" => "box",
        "oval" => "ellipse",
        "polyline" => "stroke",
        "highlighter" => "marker",
        "badge" => "step",
        "eraser" => "erase",
        "callout" => "card",
        other => other,
    };
    let rest = rest.trim();
    if verb == "clear" {
        return Some(DrawDirective::Clear);
    }
    let toks = tokenize_draw(rest)?;
    if verb == "erase" {
        let first = toks.first()?;
        if first.eq_ignore_ascii_case("last") {
            return Some(DrawDirective::EraseLast);
        }
        if let Some(id) = first.strip_prefix('@') {
            return (!id.is_empty()).then(|| DrawDirective::EraseId(id.to_string()));
        }
        if let Some(id) = first.strip_prefix("id=") {
            return (!id.is_empty()).then(|| DrawDirective::EraseId(id.to_string()));
        }
        if toks.len() >= 4 {
            let x = as_num(&toks[0])?;
            let y = as_num(&toks[1])?;
            let w = as_num(&toks[2])?;
            let h = as_num(&toks[3])?;
            if w > 0.0 && h > 0.0 {
                return Some(DrawDirective::EraseRect { x, y, w, h });
            }
        }
        return None;
    }

    // Collect leading numbers (skipping optional `#N` element refs aren't resolved here).
    let mut nums = Vec::new();
    let mut idx = 0;
    if verb == "answer" && rest.starts_with(':') {
        let body = rest.trim_start_matches(':').trim();
        if body.is_empty() {
            return None;
        }
        return Some(DrawDirective::Add(OverlayItem {
            id: None,
            verb: "answer".into(),
            shape: OverlayShape::Answer {
                x: None,
                y: None,
                text: body.to_string(),
            },
            color: TWILIGHT_SKY,
            width: 2.0,
            raw: trimmed.to_string(),
        }));
    }
    while idx < toks.len() {
        if let Some(n) = as_num(&toks[idx]) {
            nums.push(n);
            idx += 1;
        } else {
            break;
        }
    }
    let text = if idx < toks.len() {
        if let Some(q) = as_quoted(&toks[idx]) {
            idx += 1;
            Some(q.to_string())
        } else {
            None
        }
    } else {
        None
    };
    let opts = parse_opts(&toks[idx..]);
    let text = text.or(opts.label);
    let default_color = match verb {
        "marker" => [0xEE, 0xD4, 0x9F, 0x66],
        "highlight" => [0x68, 0xC7, 0xF0, 0xFF],
        _ => TWILIGHT_SKY,
    };
    let mut color = opts.color.unwrap_or(default_color);
    if verb == "marker" && color[3] > 0x99 {
        color[3] = 0x66;
    }
    let default_width = match verb {
        "marker" => 18.0,
        "pen" => 3.0,
        "stroke" => 3.5,
        "line" | "arrow" => 3.0,
        _ => 2.5,
    };
    let width = opts.width.unwrap_or(default_width).clamp(1.0, 24.0);

    let shape = match verb {
        "box" | "highlight" if nums.len() >= 4 && nums[2] > 0.0 && nums[3] > 0.0 => OverlayShape::Box {
            x: nums[0],
            y: nums[1],
            w: nums[2],
            h: nums[3],
            label: text,
        },
        "circle" if nums.len() >= 3 && nums[2] > 0.0 => OverlayShape::Circle {
            x: nums[0],
            y: nums[1],
            r: nums[2],
            label: text,
        },
        "ellipse" if nums.len() >= 4 && nums[2] > 0.0 && nums[3] > 0.0 => OverlayShape::Ellipse {
            x: nums[0],
            y: nums[1],
            w: nums[2],
            h: nums[3],
            label: text,
        },
        "line" if nums.len() >= 4 => OverlayShape::Line {
            x1: nums[0],
            y1: nums[1],
            x2: nums[2],
            y2: nums[3],
        },
        "arrow" if nums.len() >= 4 => OverlayShape::Arrow {
            x1: nums[0],
            y1: nums[1],
            x2: nums[2],
            y2: nums[3],
            label: text,
            straight: opts.straight,
        },
        "stroke" if nums.len() >= 4 && nums.len() % 2 == 0 => OverlayShape::Stroke {
            pts: nums.chunks_exact(2).map(|p| (p[0], p[1])).collect(),
        },
        "pen" if nums.len() >= 4 && nums.len() % 2 == 0 => OverlayShape::Pen {
            start: (nums[0], nums[1]),
            moves: nums[2..].chunks_exact(2).map(|p| (p[0], p[1])).collect(),
        },
        "marker" if nums.len() >= 4 && nums.len() % 2 == 0 => OverlayShape::Marker {
            start: (nums[0], nums[1]),
            moves: nums[2..].chunks_exact(2).map(|p| (p[0], p[1])).collect(),
        },
        "step" if nums.len() >= 3 => {
            let n = (nums[0].round() as i32).clamp(1, 99) as u32;
            OverlayShape::Step {
                n,
                x: nums[1],
                y: nums[2],
                label: text,
            }
        }
        "label" if nums.len() >= 2 => OverlayShape::Label {
            x: nums[0],
            y: nums[1],
            text: text?,
        },
        "card" if nums.len() >= 2 => OverlayShape::Card {
            x: nums[0],
            y: nums[1],
            text: text?,
        },
        "text" if nums.len() >= 2 => OverlayShape::Text {
            x: nums[0],
            y: nums[1],
            text: text?,
        },
        "answer" => {
            let body = if let Some(t) = text {
                t
            } else if nums.is_empty() && !rest.is_empty() {
                rest.to_string()
            } else {
                return None;
            };
            let (x, y) = if nums.len() >= 2 {
                (Some(nums[0]), Some(nums[1]))
            } else {
                (None, None)
            };
            OverlayShape::Answer { x, y, text: body }
        }
        _ => return None,
    };

    Some(DrawDirective::Add(OverlayItem {
        id: opts.id,
        verb: verb.to_string(),
        shape,
        color,
        width,
        raw: trimmed.to_string(),
    }))
}

/// Convert a structured `ink.draw` wire payload into a [`DrawDirective`].
pub fn parse_ink_draw(shape: &str, params: &Value, color: Option<&str>) -> Option<DrawDirective> {
    let f = |k: &str| params.get(k).and_then(Value::as_f64).map(|v| v as f32);
    let s = |k: &str| params.get(k).and_then(Value::as_str).map(String::from);
    let point = |p: &Value| -> Option<(f32, f32)> {
        if let Some(a) = p.as_array() {
            Some((a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32))
        } else {
            let o = p.as_object()?;
            Some((o.get("x")?.as_f64()? as f32, o.get("y")?.as_f64()? as f32))
        }
    };
    let points = |key: &str| -> Option<Vec<(f32, f32)>> {
        params.get(key)?.as_array()?.iter().map(&point).collect()
    };
    let raw_verb = shape.trim().to_ascii_lowercase();
    let verb = match raw_verb.as_str() {
        "rect" | "rectangle" => "box",
        "oval" => "circle",
        "polyline" => "stroke",
        "highlighter" => "marker",
        "badge" => "step",
        "eraser" => "erase",
        "callout" => "card",
        other => other,
    }
    .to_string();
    let default_color = match verb.as_str() {
        "marker" => [0xEE, 0xD4, 0x9F, 0x66],
        _ => TWILIGHT_SKY,
    };
    let mut col = color
        .and_then(parse_color)
        .or_else(|| s("color").and_then(|c| parse_color(&c)))
        .unwrap_or(default_color);
    if verb == "marker" && col[3] > 0x99 {
        col[3] = 0x66;
    }
    let default_width = match verb.as_str() {
        "marker" => 18.0,
        "pen" => 3.0,
        "stroke" => 3.5,
        "line" | "arrow" => 3.0,
        _ => 2.5,
    };
    let width = f("width").unwrap_or(default_width).clamp(1.0, 24.0);
    let label = s("label").or_else(|| s("text"));
    let parsed_shape = match verb.as_str() {
        "clear" => return Some(DrawDirective::Clear),
        "erase" => {
            if params.get("last").and_then(Value::as_bool) == Some(true) {
                return Some(DrawDirective::EraseLast);
            }
            if let Some(id) = s("id").or_else(|| s("target")) {
                return (!id.is_empty()).then_some(DrawDirective::EraseId(id));
            }
            let x = f("x")?;
            let y = f("y")?;
            let w = f("w")?;
            let h = f("h")?;
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            return Some(DrawDirective::EraseRect { x, y, w, h });
        }
        "box" | "highlight" => OverlayShape::Box {
            x: f("x")?,
            y: f("y")?,
            w: f("w")?,
            h: f("h")?,
            label,
        },
        "circle" => {
            let r = if let Some(r) = f("r") {
                r
            } else {
                // Some live callers send a bounding box: convert to centre + radius.
                let w = f("w")?;
                let h = f("h").unwrap_or(w);
                if w <= 0.0 || h <= 0.0 {
                    return None;
                }
                return Some(DrawDirective::Add(OverlayItem {
                    id: s("id"),
                    verb: verb.clone(),
                    shape: OverlayShape::Circle {
                        x: f("x")? + w * 0.5,
                        y: f("y")? + h * 0.5,
                        r: w.min(h) * 0.5,
                        label,
                    },
                    color: col,
                    width,
                    raw: format!("ink.draw:{shape}"),
                }));
            };
            OverlayShape::Circle {
                x: f("x")?,
                y: f("y")?,
                r,
                label,
            }
        }
        "ellipse" => OverlayShape::Ellipse {
            x: f("x")?,
            y: f("y")?,
            w: f("w")?,
            h: f("h")?,
            label,
        },
        "line" => OverlayShape::Line {
            x1: f("x1")?,
            y1: f("y1")?,
            x2: f("x2")?,
            y2: f("y2")?,
        },
        "arrow" => OverlayShape::Arrow {
            x1: f("x1")?,
            y1: f("y1")?,
            x2: f("x2")?,
            y2: f("y2")?,
            label,
            straight: params.get("straight").and_then(Value::as_bool).unwrap_or(false),
        },
        "stroke" => {
            let pts = points("pts").or_else(|| points("points"))?;
            if pts.len() < 2 {
                return None;
            }
            OverlayShape::Stroke { pts }
        }
        "pen" | "marker" => {
            let start = (f("x")?, f("y")?);
            let moves = points("moves").or_else(|| points("points"))?;
            if moves.is_empty() {
                return None;
            }
            if verb == "marker" {
                OverlayShape::Marker { start, moves }
            } else {
                OverlayShape::Pen { start, moves }
            }
        }
        "step" => OverlayShape::Step {
            n: f("n").map(|v| v.round() as i32).unwrap_or(1).clamp(1, 99) as u32,
            x: f("x")?,
            y: f("y")?,
            label,
        },
        "label" => OverlayShape::Label {
            x: f("x")?,
            y: f("y")?,
            text: label?,
        },
        "card" => OverlayShape::Card {
            x: f("x")?,
            y: f("y")?,
            text: label?,
        },
        "text" => OverlayShape::Text {
            x: f("x")?,
            y: f("y")?,
            text: s("text")?,
        },
        "answer" => OverlayShape::Answer {
            x: f("x"),
            y: f("y"),
            text: s("text").or_else(|| s("label"))?,
        },
        _ => return None,
    };
    Some(DrawDirective::Add(OverlayItem {
        id: s("id"),
        verb,
        shape: parsed_shape,
        color: col,
        width,
        raw: format!("ink.draw:{shape}"),
    }))
}

/// Active multi-turn state of the overlay canvas.
#[derive(Debug, Clone)]
pub struct OverlayState {
    pub items: Vec<OverlayItem>,
    expires: Vec<Option<Instant>>,
    pub out_w: u32,
    pub out_h: u32,
    pub frame_w: u32,
    pub frame_h: u32,
}

/// Auto-dismiss duration for floating `answer` cards, scaled gently by text length.
pub fn answer_ttl(text: &str) -> Duration {
    let secs = (8.0 + (text.chars().count() as f32 / 28.0)).clamp(8.0, 18.0);
    Duration::from_secs_f32(secs)
}

impl OverlayState {
    pub fn new(out_w: u32, out_h: u32) -> Self {
        let ow = out_w.max(1);
        let oh = out_h.max(1);
        Self {
            items: Vec::new(),
            expires: Vec::new(),
            out_w: ow,
            out_h: oh,
            frame_w: ow,
            frame_h: oh,
        }
    }

    pub fn scale(&self) -> CoordScale {
        CoordScale::new(self.out_w, self.out_h, self.frame_w, self.frame_h)
    }

    pub fn set_frame_size(&mut self, w: u32, h: u32) -> bool {
        if w == 0 || h == 0 || (self.frame_w == w && self.frame_h == h) {
            return false;
        }
        self.frame_w = w;
        self.frame_h = h;
        true
    }

    pub fn apply_directive(&mut self, directive: DrawDirective) -> bool {
        self.apply_directive_at(directive, Instant::now())
    }

    pub fn apply_directive_at(&mut self, directive: DrawDirective, now: Instant) -> bool {
        match directive {
            DrawDirective::Clear => {
                if self.items.is_empty() {
                    return false;
                }
                self.items.clear();
                self.expires.clear();
                true
            }
            DrawDirective::EraseLast => {
                self.expires.pop();
                self.items.pop().is_some()
            }
            DrawDirective::EraseId(id) => {
                let before = self.items.len();
                let mut i = 0;
                while i < self.items.len() {
                    if self.items[i].id.as_deref() == Some(id.as_str()) {
                        self.items.remove(i);
                        self.expires.remove(i);
                    } else {
                        i += 1;
                    }
                }
                self.items.len() != before
            }
            DrawDirective::EraseRect { x, y, w, h } => {
                let before = self.items.len();
                let mut i = 0;
                while i < self.items.len() {
                    let hit = match self.items[i].shape.anchor() {
                        Some((ax, ay)) => ax >= x && ax <= x + w && ay >= y && ay <= y + h,
                        None => false,
                    };
                    if hit {
                        self.items.remove(i);
                        self.expires.remove(i);
                    } else {
                        i += 1;
                    }
                }
                self.items.len() != before
            }
            DrawDirective::Add(item) => {
                if let Some(ref id) = item.id
                    && let Some(pos) = self.items.iter().position(|it| it.id.as_deref() == Some(id.as_str()))
                {
                    // Move replaced item to the end so the reveal animation plays on it.
                    self.items.remove(pos);
                    self.expires.remove(pos);
                }
                let expiry = match &item.shape {
                    OverlayShape::Answer { text, .. } => {
                        // Replace any previous floating answer card so they never stack in the corner.
                        let mut i = 0;
                        while i < self.items.len() {
                            if matches!(self.items[i].shape, OverlayShape::Answer { .. }) {
                                self.items.remove(i);
                                self.expires.remove(i);
                            } else {
                                i += 1;
                            }
                        }
                        let keep = item.raw.split_whitespace().any(|t| t.eq_ignore_ascii_case("keep"));
                        if keep { None } else { Some(now + answer_ttl(text)) }
                    }
                    _ => None,
                };
                self.items.push(item);
                self.expires.push(expiry);
                true
            }
        }
    }

    pub fn next_expiry(&self) -> Option<Instant> {
        self.expires.iter().filter_map(|e| *e).min()
    }

    pub fn prune_expired(&mut self, now: Instant) -> bool {
        let before = self.items.len();
        let mut i = 0;
        while i < self.items.len() {
            if self.expires[i].is_some_and(|deadline| now >= deadline) {
                self.items.remove(i);
                self.expires.remove(i);
            } else {
                i += 1;
            }
        }
        self.items.len() != before
    }

    pub fn apply_line(&mut self, raw: &str) -> bool {
        parse_draw_line(raw).is_some_and(|d| self.apply_directive(d))
    }

    pub fn apply_ink(&mut self, shape: &str, params: &Value, color: Option<&str>) -> bool {
        parse_ink_draw(shape, params, color).is_some_and(|d| self.apply_directive(d))
    }

    pub fn clear(&mut self) -> bool {
        self.apply_directive(DrawDirective::Clear)
    }

    pub fn undo(&mut self) -> bool {
        self.apply_directive(DrawDirective::EraseLast)
    }

    pub fn snapshot_json(&self, session_id: &str) -> Value {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let items: Vec<Value> = self.items.iter().map(OverlayItem::to_json).collect();
        json!({
            "session_id": session_id,
            "pid": std::process::id(),
            "width": self.out_w,
            "height": self.out_h,
            "frame_width": self.frame_w,
            "frame_height": self.frame_h,
            "updated_at": now_ms,
            "count": items.len(),
            "items": items,
        })
    }
}

// ------------------------------------------------------------------ Rasterizer

#[inline]
fn argb_premul(rgba: [u8; 4], alpha_mul: f32) -> [u8; 4] {
    let a = ((rgba[3] as f32 * alpha_mul.clamp(0.0, 1.0)).round() as u16).min(255);
    let pr = ((rgba[0] as u16 * a + 127) / 255) as u8;
    let pg = ((rgba[1] as u16 * a + 127) / 255) as u8;
    let pb = ((rgba[2] as u16 * a + 127) / 255) as u8;
    [pb, pg, pr, a as u8]
}

#[inline]
fn blend_px(buf: &mut [u8], w: i32, h: i32, x: i32, y: i32, src: [u8; 4]) {
    if x < 0 || y < 0 || x >= w || y >= h {
        return;
    }
    let sa = src[3] as u16;
    if sa == 0 {
        return;
    }
    let i = ((y * w + x) * 4) as usize;
    if sa == 255 {
        buf[i..i + 4].copy_from_slice(&src);
        return;
    }
    let inv = 255 - sa;
    for c in 0..4 {
        buf[i + c] = (src[c] as u16 + ((buf[i + c] as u16 * inv + 127) / 255)).min(255) as u8;
    }
}

#[cfg(target_os = "linux")]
#[inline]
fn skia_paint_argb(rgba: [u8; 4], alpha_mul: f32) -> tiny_skia::Paint<'static> {
    let a = ((rgba[3] as f32 * alpha_mul.clamp(0.0, 1.0)).round() as u16).min(255) as u8;
    // Swap R and B so tiny-skia writes premultiplied [B, G, R, A] directly into Wayland ARGB8888.
    let mut paint = tiny_skia::Paint::default();
    paint.set_color(tiny_skia::Color::from_rgba8(rgba[2], rgba[1], rgba[0], a));
    paint.anti_alias = true;
    paint
}

#[cfg(target_os = "linux")]
fn rounded_rect_path(rx: f32, ry: f32, rw: f32, rh: f32, radius: f32) -> Option<tiny_skia::Path> {
    if rw <= 0.0 || rh <= 0.0 {
        return None;
    }
    let r = radius.clamp(0.0, rw.min(rh) * 0.5);
    let mut pb = tiny_skia::PathBuilder::new();
    if r <= 0.01 {
        let rect = tiny_skia::Rect::from_xywh(rx, ry, rw, rh)?;
        pb.push_rect(rect);
        return pb.finish();
    }
    // Cubic Bezier approximation of a circular arc (kappa = 0.55228475).
    let k = r * 0.552_284_8;
    let x0 = rx;
    let y0 = ry;
    let x1 = rx + rw;
    let y1 = ry + rh;
    pb.move_to(x0 + r, y0);
    pb.line_to(x1 - r, y0);
    pb.cubic_to(x1 - r + k, y0, x1, y0 + r - k, x1, y0 + r);
    pb.line_to(x1, y1 - r);
    pb.cubic_to(x1, y1 - r + k, x1 - r + k, y1, x1 - r, y1);
    pb.line_to(x0 + r, y1);
    pb.cubic_to(x0 + r - k, y1, x0, y1 - r + k, x0, y1 - r);
    pb.line_to(x0, y0 + r);
    pb.cubic_to(x0, y0 + r - k, x0 + r - k, y0, x0 + r, y0);
    pb.close();
    pb.finish()
}

#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
fn fill_rounded_rect(
    buf: &mut [u8],
    size: (i32, i32),
    rect: (f32, f32, f32, f32),
    radius: f32,
    fill: [u8; 4],
    border: [u8; 4],
    border_w: f32,
    alpha_mul: f32,
) {
    let (bw, bh) = size;
    if bw <= 0 || bh <= 0 {
        return;
    }
    let Some(mut pixmap) = tiny_skia::PixmapMut::from_bytes(buf, bw as u32, bh as u32) else {
        return;
    };
    let (rx, ry, rw, rh) = rect;
    let Some(path) = rounded_rect_path(rx, ry, rw, rh, radius) else {
        return;
    };
    if fill[3] > 0 {
        let paint = skia_paint_argb(fill, alpha_mul);
        pixmap.fill_path(
            &path,
            &paint,
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );
    }
    if border_w > 0.0 && border[3] > 0 {
        let paint = skia_paint_argb(border, alpha_mul);
        let stroke = tiny_skia::Stroke {
            width: border_w,
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..Default::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, tiny_skia::Transform::identity(), None);
    }
}

#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
fn draw_circle(
    buf: &mut [u8],
    size: (i32, i32),
    cx: f32,
    cy: f32,
    r: f32,
    fill: [u8; 4],
    stroke_col: [u8; 4],
    stroke_w: f32,
    alpha_mul: f32,
) {
    let (bw, bh) = size;
    if bw <= 0 || bh <= 0 || r <= 0.0 {
        return;
    }
    let Some(mut pixmap) = tiny_skia::PixmapMut::from_bytes(buf, bw as u32, bh as u32) else {
        return;
    };
    let Some(path) = tiny_skia::PathBuilder::from_circle(cx, cy, r) else {
        return;
    };
    if fill[3] > 0 {
        let paint = skia_paint_argb(fill, alpha_mul);
        pixmap.fill_path(
            &path,
            &paint,
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );
    }
    if stroke_w > 0.0 && stroke_col[3] > 0 {
        let paint = skia_paint_argb(stroke_col, alpha_mul);
        let stroke = tiny_skia::Stroke {
            width: stroke_w,
            ..Default::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, tiny_skia::Transform::identity(), None);
    }
}

#[cfg(target_os = "linux")]
fn draw_ellipse(
    buf: &mut [u8],
    size: (i32, i32),
    rect: (f32, f32, f32, f32),
    fill: [u8; 4],
    stroke_col: [u8; 4],
    stroke_w: f32,
    alpha_mul: f32,
) {
    let (bw, bh) = size;
    let (x, y, rw, rh) = rect;
    if bw <= 0 || bh <= 0 || rw <= 0.0 || rh <= 0.0 {
        return;
    }
    let Some(mut pixmap) = tiny_skia::PixmapMut::from_bytes(buf, bw as u32, bh as u32) else {
        return;
    };
    let Some(oval_rect) = tiny_skia::Rect::from_xywh(x, y, rw, rh) else {
        return;
    };
    let Some(path) = tiny_skia::PathBuilder::from_oval(oval_rect) else {
        return;
    };
    if fill[3] > 0 {
        let paint = skia_paint_argb(fill, alpha_mul);
        pixmap.fill_path(
            &path,
            &paint,
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );
    }
    if stroke_w > 0.0 && stroke_col[3] > 0 {
        let paint = skia_paint_argb(stroke_col, alpha_mul);
        let stroke = tiny_skia::Stroke {
            width: stroke_w,
            ..Default::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, tiny_skia::Transform::identity(), None);
    }
}

#[cfg(target_os = "linux")]
fn draw_segment(
    buf: &mut [u8],
    size: (i32, i32),
    p0: (f32, f32),
    p1: (f32, f32),
    stroke_col: [u8; 4],
    width: f32,
    alpha_mul: f32,
) {
    draw_polyline(buf, size, &[p0, p1], stroke_col, width, alpha_mul);
}

#[cfg(target_os = "linux")]
fn draw_polyline(
    buf: &mut [u8],
    size: (i32, i32),
    pts: &[(f32, f32)],
    stroke_col: [u8; 4],
    width: f32,
    alpha_mul: f32,
) {
    let (bw, bh) = size;
    if bw <= 0 || bh <= 0 || pts.len() < 2 || stroke_col[3] == 0 {
        return;
    }
    let Some(mut pixmap) = tiny_skia::PixmapMut::from_bytes(buf, bw as u32, bh as u32) else {
        return;
    };
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(pts[0].0, pts[0].1);
    for &(px, py) in &pts[1..] {
        pb.line_to(px, py);
    }
    let Some(path) = pb.finish() else { return };
    let paint = skia_paint_argb(stroke_col, alpha_mul);
    let stroke = tiny_skia::Stroke {
        width: width.max(1.0),
        line_cap: tiny_skia::LineCap::Round,
        line_join: tiny_skia::LineJoin::Round,
        ..Default::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, tiny_skia::Transform::identity(), None);
}

#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
fn draw_arrow(
    buf: &mut [u8],
    size: (i32, i32),
    p0: (f32, f32),
    p1: (f32, f32),
    straight: bool,
    color: [u8; 4],
    width: f32,
    alpha_mul: f32,
) {
    let (bw, bh) = size;
    if bw <= 0 || bh <= 0 || color[3] == 0 {
        return;
    }
    let Some(mut pixmap) = tiny_skia::PixmapMut::from_bytes(buf, bw as u32, bh as u32) else {
        return;
    };
    let dx = p1.0 - p0.0;
    let dy = p1.1 - p0.1;
    let dist = (dx * dx + dy * dy).sqrt().max(1.0);
    let head_len = (width * 4.5).clamp(12.0, 26.0);
    let head_w = head_len * 0.55;
    let paint = skia_paint_argb(color, alpha_mul);
    let stroke = tiny_skia::Stroke {
        width: width.max(1.0),
        line_cap: tiny_skia::LineCap::Round,
        line_join: tiny_skia::LineJoin::Round,
        ..Default::default()
    };

    let mut shaft = tiny_skia::PathBuilder::new();
    shaft.move_to(p0.0, p0.1);
    let (tan_x, tan_y) = if straight || dist < 24.0 {
        shaft.line_to(p1.0, p1.1);
        (dx / dist, dy / dist)
    } else {
        let mx = (p0.0 + p1.0) * 0.5;
        let my = (p0.1 + p1.1) * 0.5;
        let bend = (dist * 0.16).clamp(14.0, 84.0);
        let nx = -dy / dist;
        let ny = dx / dist;
        let ctrl = (mx + nx * bend, my + ny * bend);
        shaft.quad_to(ctrl.0, ctrl.1, p1.0, p1.1);
        let tx = p1.0 - ctrl.0;
        let ty = p1.1 - ctrl.1;
        let tlen = (tx * tx + ty * ty).sqrt().max(1.0);
        (tx / tlen, ty / tlen)
    };
    if let Some(path) = shaft.finish() {
        pixmap.stroke_path(&path, &paint, &stroke, tiny_skia::Transform::identity(), None);
    }

    let base = (p1.0 - tan_x * head_len, p1.1 - tan_y * head_len);
    let perp = (-tan_y, tan_x);
    let left = (base.0 + perp.0 * head_w, base.1 + perp.1 * head_w);
    let right = (base.0 - perp.0 * head_w, base.1 - perp.1 * head_w);
    let mut head = tiny_skia::PathBuilder::new();
    head.move_to(p1.0, p1.1);
    head.line_to(left.0, left.1);
    head.line_to(right.0, right.1);
    head.close();
    if let Some(path) = head.finish() {
        pixmap.fill_path(
            &path,
            &paint,
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );
    }
}

#[cfg(not(target_os = "linux"))]
#[allow(clippy::too_many_arguments)]
fn fill_rounded_rect(
    buf: &mut [u8],
    size: (i32, i32),
    rect: (f32, f32, f32, f32),
    radius: f32,
    fill: [u8; 4],
    border: [u8; 4],
    border_w: f32,
    alpha_mul: f32,
) {
    let (bw, bh) = size;
    let (rx, ry, rw, rh) = rect;
    let r = radius.clamp(0.0, rw.min(rh) * 0.5);
    let x0 = (rx - border_w - 1.0).floor().max(0.0) as i32;
    let y0 = (ry - border_w - 1.0).floor().max(0.0) as i32;
    let x1 = (rx + rw + border_w + 1.0).ceil().min(bw as f32) as i32;
    let y1 = (ry + rh + border_w + 1.0).ceil().min(bh as f32) as i32;
    let fill_p = argb_premul(fill, alpha_mul);
    let border_p = argb_premul(border, alpha_mul);
    for y in y0..y1 {
        let fy = y as f32 + 0.5;
        let dy = if fy < ry + r {
            (ry + r) - fy
        } else if fy > ry + rh - r {
            fy - (ry + rh - r)
        } else {
            0.0
        };
        for x in x0..x1 {
            let fx = x as f32 + 0.5;
            let dx = if fx < rx + r {
                (rx + r) - fx
            } else if fx > rx + rw - r {
                fx - (rx + rw - r)
            } else {
                0.0
            };
            let d = (dx * dx + dy * dy).sqrt() - r;
            if d <= -border_w && fill_p[3] > 0 {
                blend_px(buf, bw, bh, x, y, fill_p);
            } else if d <= 0.5 && border_w > 0.0 && border_p[3] > 0 {
                let outer = (0.5 - d).clamp(0.0, 1.0);
                if d < -border_w {
                    blend_px(buf, bw, bh, x, y, fill_p);
                } else {
                    if fill_p[3] > 0 && d < 0.0 {
                        blend_px(buf, bw, bh, x, y, fill_p);
                    }
                    let bp = [
                        (border_p[0] as f32 * outer).round() as u8,
                        (border_p[1] as f32 * outer).round() as u8,
                        (border_p[2] as f32 * outer).round() as u8,
                        (border_p[3] as f32 * outer).round() as u8,
                    ];
                    blend_px(buf, bw, bh, x, y, bp);
                }
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
#[allow(clippy::too_many_arguments)]
fn draw_circle(
    buf: &mut [u8],
    size: (i32, i32),
    cx: f32,
    cy: f32,
    r: f32,
    fill: [u8; 4],
    stroke: [u8; 4],
    stroke_w: f32,
    alpha_mul: f32,
) {
    let (bw, bh) = size;
    let half_w = stroke_w * 0.5;
    let pad = r + half_w + 2.0;
    let x0 = (cx - pad).floor().max(0.0) as i32;
    let y0 = (cy - pad).floor().max(0.0) as i32;
    let x1 = (cx + pad).ceil().min(bw as f32) as i32;
    let y1 = (cy + pad).ceil().min(bh as f32) as i32;
    let fill_p = argb_premul(fill, alpha_mul);
    for y in y0..y1 {
        let dy = y as f32 + 0.5 - cy;
        for x in x0..x1 {
            let dx = x as f32 + 0.5 - cx;
            let dist = (dx * dx + dy * dy).sqrt();
            if fill_p[3] > 0 && dist <= r {
                blend_px(buf, bw, bh, x, y, fill_p);
            }
            if stroke_w > 0.0 && stroke[3] > 0 {
                let edge = (dist - r).abs();
                if edge <= half_w + 1.0 {
                    let cov = (half_w + 0.75 - edge).clamp(0.0, 1.0);
                    blend_px(buf, bw, bh, x, y, argb_premul(stroke, alpha_mul * cov));
                }
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn draw_ellipse(
    buf: &mut [u8],
    size: (i32, i32),
    rect: (f32, f32, f32, f32),
    fill: [u8; 4],
    stroke: [u8; 4],
    stroke_w: f32,
    alpha_mul: f32,
) {
    let (bw, bh) = size;
    let (x, y, rw, rh) = rect;
    let rx = (rw * 0.5).max(1.0);
    let ry = (rh * 0.5).max(1.0);
    let cx = x + rx;
    let cy = y + ry;
    let half_w = stroke_w * 0.5;
    let x0 = (x - half_w - 2.0).floor().max(0.0) as i32;
    let y0 = (y - half_w - 2.0).floor().max(0.0) as i32;
    let x1 = (x + rw + half_w + 2.0).ceil().min(bw as f32) as i32;
    let y1 = (y + rh + half_w + 2.0).ceil().min(bh as f32) as i32;
    let fill_p = argb_premul(fill, alpha_mul);
    for py in y0..y1 {
        let dy = (py as f32 + 0.5 - cy) / ry;
        for px in x0..x1 {
            let dx = (px as f32 + 0.5 - cx) / rx;
            let k = (dx * dx + dy * dy).sqrt();
            let approx_dist = (k - 1.0) * rx.min(ry);
            if fill_p[3] > 0 && approx_dist <= 0.0 {
                blend_px(buf, bw, bh, px, py, fill_p);
            }
            let edge = approx_dist.abs();
            if edge <= half_w + 1.0 {
                let cov = (half_w + 0.75 - edge).clamp(0.0, 1.0);
                blend_px(buf, bw, bh, px, py, argb_premul(stroke, alpha_mul * cov));
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn draw_segment(
    buf: &mut [u8],
    size: (i32, i32),
    p0: (f32, f32),
    p1: (f32, f32),
    stroke: [u8; 4],
    width: f32,
    alpha_mul: f32,
) {
    let (bw, bh) = size;
    let half_w = (width * 0.5).max(0.5);
    let x0 = (p0.0.min(p1.0) - half_w - 1.5).floor().max(0.0) as i32;
    let y0 = (p0.1.min(p1.1) - half_w - 1.5).floor().max(0.0) as i32;
    let x1 = (p0.0.max(p1.0) + half_w + 1.5).ceil().min(bw as f32) as i32;
    let y1 = (p0.1.max(p1.1) + half_w + 1.5).ceil().min(bh as f32) as i32;
    let vx = p1.0 - p0.0;
    let vy = p1.1 - p0.1;
    let len_sq = (vx * vx + vy * vy).max(1e-4);
    for py in y0..y1 {
        let fy = py as f32 + 0.5;
        for px in x0..x1 {
            let fx = px as f32 + 0.5;
            let t = (((fx - p0.0) * vx + (fy - p0.1) * vy) / len_sq).clamp(0.0, 1.0);
            let cx = p0.0 + vx * t;
            let cy = p0.1 + vy * t;
            let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            if d <= half_w + 1.0 {
                let cov = (half_w + 0.75 - d).clamp(0.0, 1.0);
                blend_px(buf, bw, bh, px, py, argb_premul(stroke, alpha_mul * cov));
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn draw_polyline(buf: &mut [u8], size: (i32, i32), pts: &[(f32, f32)], stroke: [u8; 4], width: f32, alpha_mul: f32) {
    for pair in pts.windows(2) {
        draw_segment(buf, size, pair[0], pair[1], stroke, width, alpha_mul);
    }
}

#[cfg(not(target_os = "linux"))]
fn fill_triangle(
    buf: &mut [u8],
    size: (i32, i32),
    a: (f32, f32),
    b: (f32, f32),
    c: (f32, f32),
    color: [u8; 4],
    alpha_mul: f32,
) {
    let (bw, bh) = size;
    let x0 = a.0.min(b.0).min(c.0).floor().max(0.0) as i32;
    let y0 = a.1.min(b.1).min(c.1).floor().max(0.0) as i32;
    let x1 = a.0.max(b.0).max(c.0).ceil().min(bw as f32) as i32;
    let y1 = a.1.max(b.1).max(c.1).ceil().min(bh as f32) as i32;
    let edge = |p: (f32, f32), q: (f32, f32), r: (f32, f32)| (r.0 - p.0) * (q.1 - p.1) - (r.1 - p.1) * (q.0 - p.0);
    let px_col = argb_premul(color, alpha_mul);
    for py in y0..y1 {
        for px in x0..x1 {
            let p = (px as f32 + 0.5, py as f32 + 0.5);
            let w0 = edge(a, b, p);
            let w1 = edge(b, c, p);
            let w2 = edge(c, a, p);
            if (w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0) || (w0 <= 0.0 && w1 <= 0.0 && w2 <= 0.0) {
                blend_px(buf, bw, bh, px, py, px_col);
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
#[allow(clippy::too_many_arguments)]
fn draw_arrow(
    buf: &mut [u8],
    size: (i32, i32),
    p0: (f32, f32),
    p1: (f32, f32),
    straight: bool,
    color: [u8; 4],
    width: f32,
    alpha_mul: f32,
) {
    let dx = p1.0 - p0.0;
    let dy = p1.1 - p0.1;
    let dist = (dx * dx + dy * dy).sqrt().max(1.0);
    let head_len = (width * 4.5).clamp(12.0, 26.0);
    let head_w = head_len * 0.55;

    let (tan_x, tan_y) = if straight || dist < 24.0 {
        draw_segment(buf, size, p0, p1, color, width, alpha_mul);
        (dx / dist, dy / dist)
    } else {
        let mx = (p0.0 + p1.0) * 0.5;
        let my = (p0.1 + p1.1) * 0.5;
        let bend = (dist * 0.16).clamp(14.0, 84.0);
        let nx = -dy / dist;
        let ny = dx / dist;
        let ctrl = (mx + nx * bend, my + ny * bend);
        let steps = (dist / 8.0).clamp(14.0, 48.0) as usize;
        let mut prev = p0;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let inv = 1.0 - t;
            let cur = (
                inv * inv * p0.0 + 2.0 * inv * t * ctrl.0 + t * t * p1.0,
                inv * inv * p0.1 + 2.0 * inv * t * ctrl.1 + t * t * p1.1,
            );
            draw_segment(buf, size, prev, cur, color, width, alpha_mul);
            prev = cur;
        }
        let tx = p1.0 - ctrl.0;
        let ty = p1.1 - ctrl.1;
        let tlen = (tx * tx + ty * ty).sqrt().max(1.0);
        (tx / tlen, ty / tlen)
    };

    let base = (p1.0 - tan_x * head_len, p1.1 - tan_y * head_len);
    let perp = (-tan_y, tan_x);
    let left = (base.0 + perp.0 * head_w, base.1 + perp.1 * head_w);
    let right = (base.0 - perp.0 * head_w, base.1 - perp.1 * head_w);
    fill_triangle(buf, size, p1, left, right, color, alpha_mul);
}

#[cfg(target_os = "linux")]
fn font_ref() -> Option<&'static ab_glyph::FontRef<'static>> {
    use ab_glyph::FontRef;
    static FONT: std::sync::OnceLock<Option<FontRef<'static>>> = std::sync::OnceLock::new();
    FONT.get_or_init(|| FontRef::try_from_slice(epaint_default_fonts::UBUNTU_LIGHT).ok())
        .as_ref()
}

#[cfg(target_os = "linux")]
fn measure_text_width(text: &str, font_px: f32) -> f32 {
    use ab_glyph::{Font, ScaleFont};
    let Some(font) = font_ref() else {
        return text.chars().count() as f32 * font_px * 0.55;
    };
    let scaled = font.as_scaled(font_px);
    text.chars()
        .map(|ch| scaled.h_advance(scaled.scaled_glyph(ch).id))
        .sum()
}

#[cfg(not(target_os = "linux"))]
fn measure_text_width(text: &str, font_px: f32) -> f32 {
    text.chars().count() as f32 * font_px * 0.55
}

#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
fn draw_text(
    buf: &mut [u8],
    size: (i32, i32),
    origin: (f32, f32),
    font_px: f32,
    text: &str,
    rgba: [u8; 4],
    halo: bool,
    alpha_mul: f32,
) {
    use ab_glyph::{Font, ScaleFont, point};
    let Some(font) = font_ref() else { return };
    let (bw, bh) = size;
    let scaled = font.as_scaled(font_px);
    let baseline = origin.1 + scaled.ascent();
    let mut x = origin.0;
    for ch in text.chars() {
        let mut glyph = scaled.scaled_glyph(ch);
        glyph.position = point(x, baseline);
        x += scaled.h_advance(glyph.id);
        if x > (bw - 4) as f32 {
            break;
        }
        if let Some(outline) = font.outline_glyph(glyph) {
            let min = outline.px_bounds().min;
            if halo {
                let dark = argb_premul([0x0D, 0x12, 0x1A, 0xE0], alpha_mul);
                outline.draw(|col, row, cov| {
                    if cov < 0.25 {
                        return;
                    }
                    let gx = min.x as i32 + col as i32;
                    let gy = min.y as i32 + row as i32;
                    for (ox, oy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                        blend_px(buf, bw, bh, gx + ox, gy + oy, dark);
                    }
                });
            }
            outline.draw(|col, row, cov| {
                let gx = min.x as i32 + col as i32;
                let gy = min.y as i32 + row as i32;
                blend_px(buf, bw, bh, gx, gy, argb_premul(rgba, alpha_mul * cov));
            });
        }
    }
}

#[cfg(not(target_os = "linux"))]
#[allow(clippy::too_many_arguments)]
fn draw_text(
    _buf: &mut [u8],
    _size: (i32, i32),
    _origin: (f32, f32),
    _font_px: f32,
    _text: &str,
    _rgba: [u8; 4],
    _halo: bool,
    _alpha_mul: f32,
) {
}

fn wrap_lines(text: &str, max_width: f32, font_px: f32) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.split('\n') {
        if para.trim().is_empty() {
            out.push(String::new());
            continue;
        }
        let mut cur = String::new();
        for word in para.split_whitespace() {
            let candidate = if cur.is_empty() {
                word.to_string()
            } else {
                format!("{cur} {word}")
            };
            if !cur.is_empty() && measure_text_width(&candidate, font_px) > max_width {
                out.push(cur);
                cur = word.to_string();
            } else {
                cur = candidate;
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn draw_pill_label(buf: &mut [u8], size: (i32, i32), x: f32, y: f32, text: &str, accent: [u8; 4], alpha_mul: f32) {
    let font_px = 14.5;
    let tw = measure_text_width(text, font_px);
    let pw = (tw + 18.0).min((size.0 as f32 - 16.0).max(40.0));
    let ph = 26.0;
    let px = x.clamp(8.0, (size.0 as f32 - pw - 8.0).max(8.0));
    let py = y.clamp(8.0, (size.1 as f32 - ph - 8.0).max(8.0));
    fill_rounded_rect(buf, size, (px, py, pw, ph), 8.0, TWILIGHT_PANEL, accent, 1.5, alpha_mul);
    draw_text(
        buf,
        size,
        (px + 9.0, py + 5.0),
        font_px,
        text,
        TWILIGHT_TEXT,
        false,
        alpha_mul,
    );
}

fn draw_glass_card(buf: &mut [u8], size: (i32, i32), x: f32, y: f32, text: &str, accent: [u8; 4], alpha_mul: f32) {
    let font_px = 15.0;
    let max_w = 360.0f32.min((size.0 as f32 - 32.0).max(160.0));
    let lines = wrap_lines(text, max_w - 28.0, font_px);
    let content_w = lines
        .iter()
        .map(|l| measure_text_width(l, font_px))
        .fold(100.0f32, f32::max);
    let cw = (content_w + 28.0).min(max_w);
    let line_h = 21.0;
    let ch = lines.len() as f32 * line_h + 22.0;
    let cx = x.clamp(12.0, (size.0 as f32 - cw - 12.0).max(12.0));
    let cy = y.clamp(12.0, (size.1 as f32 - ch - 12.0).max(12.0));
    fill_rounded_rect(
        buf,
        size,
        (cx, cy, cw, ch),
        12.0,
        TWILIGHT_PANEL,
        accent,
        1.8,
        alpha_mul,
    );
    for (i, line) in lines.iter().enumerate() {
        draw_text(
            buf,
            size,
            (cx + 14.0, cy + 11.0 + i as f32 * line_h),
            font_px,
            line,
            TWILIGHT_TEXT,
            false,
            alpha_mul,
        );
    }
}

fn draw_answer_card(
    buf: &mut [u8],
    size: (i32, i32),
    pos: (Option<f32>, Option<f32>),
    text: &str,
    accent: [u8; 4],
    alpha_mul: f32,
) {
    let max_w = 460.0f32.min((size.0 as f32 - 48.0).max(200.0));
    let body_px = 14.5;
    let heading_px = 17.0;
    let mut rows: Vec<(f32, bool, bool, String)> = Vec::new(); // (font_px, is_heading, is_bullet, text)
    for raw_line in text.split('\n') {
        let t = raw_line.trim_end();
        if let Some(h) = t
            .strip_prefix("### ")
            .or_else(|| t.strip_prefix("## "))
            .or_else(|| t.strip_prefix("# "))
        {
            for w in wrap_lines(h, max_w - 32.0, heading_px) {
                rows.push((heading_px, true, false, w));
            }
        } else if let Some(b) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            for (idx, w) in wrap_lines(b, max_w - 48.0, body_px).into_iter().enumerate() {
                rows.push((body_px, false, idx == 0, w));
            }
        } else {
            for w in wrap_lines(t, max_w - 32.0, body_px) {
                rows.push((body_px, false, false, w));
            }
        }
    }
    if rows.is_empty() {
        return;
    }
    let ch: f32 = rows
        .iter()
        .map(|(px, h, _, _)| if *h { px + 10.0 } else { px + 7.0 })
        .sum::<f32>()
        + 28.0;
    let cw = max_w;
    let cx = pos
        .0
        .unwrap_or(size.0 as f32 - cw - 24.0)
        .clamp(12.0, (size.0 as f32 - cw - 12.0).max(12.0));
    let cy = pos.1.unwrap_or(82.0).clamp(12.0, (size.1 as f32 - ch - 12.0).max(12.0));
    fill_rounded_rect(
        buf,
        size,
        (cx, cy, cw, ch),
        14.0,
        TWILIGHT_PANEL,
        accent,
        1.8,
        alpha_mul,
    );

    let mut y = cy + 14.0;
    for (font_px, is_heading, is_bullet, line) in rows {
        let row_h = if is_heading { font_px + 10.0 } else { font_px + 7.0 };
        let mut x = cx + 16.0;
        if is_bullet {
            draw_circle(
                buf,
                size,
                x + 4.0,
                y + font_px * 0.55,
                2.8,
                TWILIGHT_MINT,
                TWILIGHT_MINT,
                0.0,
                alpha_mul,
            );
            x += 14.0;
        }
        if is_heading {
            draw_text(buf, size, (x, y), font_px, &line, TWILIGHT_SKY, false, alpha_mul);
        } else {
            // Render inline `backtick` spans with Twilight subcard tint and mint text.
            let mut in_code = false;
            for part in line.split('`') {
                if !part.is_empty() {
                    let pw = measure_text_width(part, font_px);
                    if in_code {
                        fill_rounded_rect(
                            buf,
                            size,
                            (x - 2.0, y - 1.0, pw + 4.0, font_px + 4.0),
                            4.0,
                            TWILIGHT_SUBCARD,
                            TWILIGHT_BORDER,
                            1.0,
                            alpha_mul,
                        );
                        draw_text(buf, size, (x, y), font_px, part, TWILIGHT_MINT, false, alpha_mul);
                    } else {
                        draw_text(buf, size, (x, y), font_px, part, TWILIGHT_MUTED_TEXT, false, alpha_mul);
                    }
                    x += pw;
                }
                in_code = !in_code;
            }
        }
        y += row_h;
    }
}

fn ease_out_cubic(t: f32) -> f32 {
    let c = t.clamp(0.0, 1.0);
    1.0 - (1.0 - c).powi(3)
}

/// Render all active items in `state` into a premultiplied ARGB8888 buffer.
/// `newest_progress` (`0.0..=1.0`) eases in the most recently added item.
pub fn render_overlay_frame(state: &OverlayState, newest_progress: f32) -> Vec<u8> {
    let w = state.out_w as i32;
    let h = state.out_h as i32;
    let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
    let scale = state.scale();
    let count = state.items.len();

    for (idx, item) in state.items.iter().enumerate() {
        let alpha_mul = if idx + 1 == count {
            ease_out_cubic(newest_progress)
        } else {
            1.0
        };
        let stroke_w = (item.width * scale.sr()).clamp(1.0, 36.0);
        let soft_fill = [item.color[0], item.color[1], item.color[2], 0x26];

        match &item.shape {
            OverlayShape::Box {
                x,
                y,
                w: rw,
                h: rh,
                label,
            } => {
                let (sx, sy) = scale.pt(*x, *y);
                let (sw, sh) = scale.size(*rw, *rh);
                fill_rounded_rect(
                    &mut buf,
                    (w, h),
                    (sx, sy, sw, sh),
                    10.0,
                    soft_fill,
                    item.color,
                    stroke_w,
                    alpha_mul,
                );
                if let Some(text) = label.as_deref().filter(|s| !s.is_empty()) {
                    draw_pill_label(&mut buf, (w, h), sx, (sy - 32.0).max(8.0), text, item.color, alpha_mul);
                }
            }
            OverlayShape::Circle { x, y, r, label } => {
                let (cx, cy) = scale.pt(*x, *y);
                let cr = scale.radius(*r);
                draw_circle(&mut buf, (w, h), cx, cy, cr, soft_fill, item.color, stroke_w, alpha_mul);
                if let Some(text) = label.as_deref().filter(|s| !s.is_empty()) {
                    draw_pill_label(&mut buf, (w, h), cx + cr + 10.0, cy - 13.0, text, item.color, alpha_mul);
                }
            }
            OverlayShape::Ellipse {
                x,
                y,
                w: rw,
                h: rh,
                label,
            } => {
                let (sx, sy) = scale.pt(*x, *y);
                let (sw, sh) = scale.size(*rw, *rh);
                draw_ellipse(
                    &mut buf,
                    (w, h),
                    (sx, sy, sw, sh),
                    soft_fill,
                    item.color,
                    stroke_w,
                    alpha_mul,
                );
                if let Some(text) = label.as_deref().filter(|s| !s.is_empty()) {
                    draw_pill_label(&mut buf, (w, h), sx, (sy - 32.0).max(8.0), text, item.color, alpha_mul);
                }
            }
            OverlayShape::Line { x1, y1, x2, y2 } => {
                draw_segment(
                    &mut buf,
                    (w, h),
                    scale.pt(*x1, *y1),
                    scale.pt(*x2, *y2),
                    item.color,
                    stroke_w,
                    alpha_mul,
                );
            }
            OverlayShape::Arrow {
                x1,
                y1,
                x2,
                y2,
                label,
                straight,
            } => {
                let p0 = scale.pt(*x1, *y1);
                let p1 = scale.pt(*x2, *y2);
                draw_arrow(&mut buf, (w, h), p0, p1, *straight, item.color, stroke_w, alpha_mul);
                if let Some(text) = label.as_deref().filter(|s| !s.is_empty()) {
                    draw_pill_label(
                        &mut buf,
                        (w, h),
                        (p0.0 + p1.0) * 0.5 - 30.0,
                        (p0.1 + p1.1) * 0.5 - 16.0,
                        text,
                        item.color,
                        alpha_mul,
                    );
                }
            }
            OverlayShape::Stroke { pts } => {
                let scaled: Vec<(f32, f32)> = pts.iter().map(|&(x, y)| scale.pt(x, y)).collect();
                draw_polyline(&mut buf, (w, h), &scaled, item.color, stroke_w, alpha_mul);
            }
            OverlayShape::Pen { start, moves } | OverlayShape::Marker { start, moves } => {
                let mut cur = *start;
                let mut scaled = Vec::with_capacity(moves.len() + 1);
                scaled.push(scale.pt(cur.0, cur.1));
                for (dx, dy) in moves {
                    cur = (cur.0 + dx, cur.1 + dy);
                    scaled.push(scale.pt(cur.0, cur.1));
                }
                draw_polyline(&mut buf, (w, h), &scaled, item.color, stroke_w, alpha_mul);
            }
            OverlayShape::Step { n, x, y, label } => {
                let (cx, cy) = scale.pt(*x, *y);
                let br = 16.0;
                draw_circle(&mut buf, (w, h), cx, cy, br, TWILIGHT_PANEL, item.color, 2.2, alpha_mul);
                let num = n.to_string();
                let tw = measure_text_width(&num, 16.0);
                draw_text(
                    &mut buf,
                    (w, h),
                    (cx - tw * 0.5, cy - 8.5),
                    16.0,
                    &num,
                    item.color,
                    false,
                    alpha_mul,
                );
                if let Some(text) = label.as_deref().filter(|s| !s.is_empty()) {
                    draw_pill_label(&mut buf, (w, h), cx + br + 8.0, cy - 13.0, text, item.color, alpha_mul);
                }
            }
            OverlayShape::Label { x, y, text } => {
                let (sx, sy) = scale.pt(*x, *y);
                draw_pill_label(&mut buf, (w, h), sx, sy, text, item.color, alpha_mul);
            }
            OverlayShape::Card { x, y, text } => {
                let (sx, sy) = scale.pt(*x, *y);
                draw_glass_card(&mut buf, (w, h), sx, sy, text, item.color, alpha_mul);
            }
            OverlayShape::Text { x, y, text } => {
                let (sx, sy) = scale.pt(*x, *y);
                draw_text(&mut buf, (w, h), (sx, sy), 18.0, text, item.color, true, alpha_mul);
            }
            OverlayShape::Answer { x, y, text } => {
                let pos = (x.map(|v| v * scale.sx()), y.map(|v| v * scale.sy()));
                draw_answer_card(&mut buf, (w, h), pos, text, item.color, alpha_mul);
            }
        }
    }

    buf
}

// ------------------------------------------------------------------ Pure-Rust PNG Writer

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn push_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let crc_start = out.len();
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let crc = crc32_ieee(&out[crc_start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Encode premultiplied little-endian ARGB8888 (`[B, G, R, A]`) pixels as an RGBA8 PNG.
pub fn encode_argb_png(width: u32, height: u32, argb_premul: &[u8]) -> Result<Vec<u8>, String> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or("png dimensions overflow")?;
    if argb_premul.len() != expected {
        return Err("png buffer length mismatch".into());
    }
    let row_bytes = (width as usize) * 4;
    let mut raw = Vec::with_capacity((row_bytes + 1) * height as usize);
    for y in 0..height as usize {
        raw.push(0); // filter type 0 (None)
        let row = &argb_premul[y * row_bytes..(y + 1) * row_bytes];
        for px in row.chunks_exact(4) {
            let a = px[3];
            if a == 0 {
                raw.extend_from_slice(&[0, 0, 0, 0]);
            } else if a == 255 {
                raw.extend_from_slice(&[px[2], px[1], px[0], 255]);
            } else {
                let af = a as f32 / 255.0;
                let un = |c: u8| ((c as f32 / af).round().clamp(0.0, 255.0)) as u8;
                raw.extend_from_slice(&[un(px[2]), un(px[1]), un(px[0]), a]);
            }
        }
    }

    // Stored DEFLATE blocks inside zlib container (zero external crates).
    let mut zlib = Vec::with_capacity(raw.len() + (raw.len() / 65535 + 1) * 5 + 6);
    zlib.extend_from_slice(&[0x78, 0x01]);
    let chunks: Vec<&[u8]> = if raw.is_empty() {
        vec![&[]]
    } else {
        raw.chunks(65535).collect()
    };
    for (idx, chunk) in chunks.iter().enumerate() {
        let is_last = idx + 1 == chunks.len();
        zlib.push(if is_last { 0x01 } else { 0x00 });
        let len = chunk.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(chunk);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // RGBA
    push_png_chunk(&mut png, b"IHDR", &ihdr);
    push_png_chunk(&mut png, b"IDAT", &zlib);
    push_png_chunk(&mut png, b"IEND", &[]);
    Ok(png)
}

// ------------------------------------------------------------------ Cache Management

fn sanitize_session_id(id: &str) -> String {
    let cleaned: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(48)
        .collect();
    if cleaned.is_empty() {
        format!("pid-{}", std::process::id())
    } else {
        cleaned
    }
}

pub fn overlay_cache_root() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME").filter(|s| !s.is_empty()) {
        return PathBuf::from(xdg).join("freedive").join("overlays");
    }
    if let Some(home) = std::env::var_os("HOME").filter(|s| !s.is_empty()) {
        return PathBuf::from(home).join(".cache").join("freedive").join("overlays");
    }
    std::env::temp_dir().join("freedive-overlays")
}

pub fn session_cache_dir(session_id: &str) -> PathBuf {
    overlay_cache_root().join(sanitize_session_id(session_id))
}

#[cfg(target_os = "linux")]
fn ensure_private_dir(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder
        .create(path)
        .map_err(|e| format!("overlay cache mkdir {}: {e}", path.display()))?;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
    Ok(())
}

#[cfg(target_os = "linux")]
fn write_private_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().ok_or("overlay cache path has no parent")?;
    ensure_private_dir(parent)?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(
        ".{}.tmp.{}.{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
        std::process::id(),
        seq
    ));
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| format!("overlay cache write {}: {e}", tmp.display()))?;
    if let Err(e) = file.write_all(bytes) {
        drop(file);
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("overlay cache write {}: {e}", tmp.display()));
    }
    drop(file);
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("overlay cache rename {}: {e}", path.display()));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    let rc = unsafe { kill(pid as i32, 0) };
    if rc == 0 {
        return true;
    }
    // EPERM (1) means the process exists under another UID.
    std::io::Error::last_os_error().raw_os_error() == Some(1)
}

#[cfg(target_os = "linux")]
pub fn prune_stale_cache_dirs(active_session_id: &str) {
    let root = overlay_cache_root();
    let active = sanitize_session_id(active_session_id);
    let Ok(entries) = std::fs::read_dir(&root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if path.file_name().and_then(|n| n.to_str()) == Some(active.as_str()) {
            continue;
        }
        let stale_by_mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age > STALE_CACHE_MAX_AGE);
        let meta_pid = std::fs::read_to_string(path.join("current_overlay.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.get("pid").and_then(Value::as_u64));
        // Never delete a cache directory whose owning PID is still alive.
        let should_prune = match meta_pid {
            Some(pid) => !pid_alive(pid as u32),
            None => stale_by_mtime,
        };
        if should_prune {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

#[cfg(target_os = "linux")]
fn write_cache_files(state: &OverlayState, session_id: &str, pixels: &[u8]) {
    let dir = session_cache_dir(session_id);
    if let Ok(json_bytes) = serde_json::to_vec_pretty(&state.snapshot_json(session_id)) {
        let _ = write_private_atomic(&dir.join("current_overlay.json"), &json_bytes);
    }
    if let Ok(png_bytes) = encode_argb_png(state.out_w, state.out_h, pixels) {
        let _ = write_private_atomic(&dir.join("current_overlay.png"), &png_bytes);
    }
}

// ------------------------------------------------------------------ Linux Wayland Runtime

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::fd::FromRawFd;
    use std::os::unix::io::AsRawFd;
    use std::os::unix::net::UnixStream;
    use std::sync::mpsc::{self, RecvTimeoutError, Sender};
    use std::thread::JoinHandle;
    use std::time::Instant;

    use crate::wayland_input::{
        MsgBuilder, PayloadReader, WL_CALLBACK_EVENT_DONE, WL_DISPLAY_EVENT_DELETE_ID, WL_DISPLAY_EVENT_ERROR,
        WL_DISPLAY_GET_REGISTRY, WL_DISPLAY_ID, WL_DISPLAY_SYNC, WL_REGISTRY_EVENT_GLOBAL, WireMsg, decode_msg,
        encode_registry_bind, socket_path,
    };

    const SOL_SOCKET: i32 = 1;
    const SCM_RIGHTS: i32 = 1;
    const MFD_CLOEXEC: u32 = 1;

    const WL_COMPOSITOR_CREATE_SURFACE: u16 = 0;
    const WL_COMPOSITOR_CREATE_REGION: u16 = 1;
    const WL_REGION_DESTROY: u16 = 0;
    const WL_SHM_CREATE_POOL: u16 = 0;
    const WL_SHM_FORMAT_ARGB8888: u32 = 0;
    const WL_SHM_POOL_CREATE_BUFFER: u16 = 0;
    const WL_SHM_POOL_DESTROY: u16 = 1;
    const WL_BUFFER_DESTROY: u16 = 0;
    const WL_BUFFER_EVENT_RELEASE: u16 = 0;
    const WL_SURFACE_DESTROY: u16 = 0;
    const WL_SURFACE_ATTACH: u16 = 1;
    const WL_SURFACE_DAMAGE: u16 = 2;
    const WL_SURFACE_SET_INPUT_REGION: u16 = 5;
    const WL_SURFACE_COMMIT: u16 = 6;

    const ZWLR_LAYER_SHELL_GET_LAYER_SURFACE: u16 = 0;
    const ZWLR_LAYER_SHELL_OVERLAY: u32 = 3;
    const ZWLR_LAYER_SURFACE_SET_SIZE: u16 = 0;
    const ZWLR_LAYER_SURFACE_SET_ANCHOR: u16 = 1;
    const ZWLR_LAYER_SURFACE_SET_EXCLUSIVE_ZONE: u16 = 2;
    const ZWLR_LAYER_SURFACE_SET_MARGIN: u16 = 3;
    const ZWLR_LAYER_SURFACE_SET_KEYBOARD_INTERACTIVITY: u16 = 4;
    const ZWLR_LAYER_SURFACE_ACK_CONFIGURE: u16 = 6;
    const ZWLR_LAYER_SURFACE_DESTROY: u16 = 7;
    const ZWLR_LAYER_SURFACE_EVENT_CONFIGURE: u16 = 0;
    const ANCHOR_ALL: u32 = 1 | 2 | 4 | 8; // TOP | BOTTOM | LEFT | RIGHT = 15

    #[repr(C)]
    struct IoVec {
        iov_base: *mut std::ffi::c_void,
        iov_len: usize,
    }

    #[repr(C)]
    struct MsgHdr {
        msg_name: *mut std::ffi::c_void,
        msg_namelen: u32,
        msg_iov: *mut IoVec,
        msg_iovlen: usize,
        msg_control: *mut std::ffi::c_void,
        msg_controllen: usize,
        msg_flags: i32,
    }

    #[cfg(target_pointer_width = "64")]
    #[repr(C, align(8))]
    struct CmsgFd {
        cmsg_len: usize,
        cmsg_level: i32,
        cmsg_type: i32,
        fd: i32,
        _pad: i32,
    }

    #[cfg(target_pointer_width = "32")]
    #[repr(C, align(4))]
    struct CmsgFd {
        cmsg_len: usize,
        cmsg_level: i32,
        cmsg_type: i32,
        fd: i32,
    }

    unsafe extern "C" {
        fn memfd_create(name: *const std::ffi::c_char, flags: u32) -> i32;
        fn sendmsg(sockfd: i32, msg: *const MsgHdr, flags: i32) -> isize;
    }

    fn send_with_fd(stream: &UnixStream, data: &[u8], fd: i32) -> Result<(), String> {
        let mut iov = IoVec {
            iov_base: data.as_ptr() as *mut std::ffi::c_void,
            iov_len: data.len(),
        };
        let header_len = std::mem::size_of::<usize>() + std::mem::size_of::<i32>() * 2;
        #[cfg(target_pointer_width = "64")]
        let mut cmsg = CmsgFd {
            cmsg_len: header_len + std::mem::size_of::<i32>(),
            cmsg_level: SOL_SOCKET,
            cmsg_type: SCM_RIGHTS,
            fd,
            _pad: 0,
        };
        #[cfg(target_pointer_width = "32")]
        let mut cmsg = CmsgFd {
            cmsg_len: header_len + std::mem::size_of::<i32>(),
            cmsg_level: SOL_SOCKET,
            cmsg_type: SCM_RIGHTS,
            fd,
        };
        let hdr = MsgHdr {
            msg_name: std::ptr::null_mut(),
            msg_namelen: 0,
            msg_iov: &mut iov,
            msg_iovlen: 1,
            msg_control: (&mut cmsg as *mut CmsgFd).cast(),
            msg_controllen: std::mem::size_of::<CmsgFd>(),
            msg_flags: 0,
        };
        let n = unsafe { sendmsg(stream.as_raw_fd(), &hdr, 0) };
        if n < 0 {
            return Err(format!("overlay: sendmsg failed: {}", std::io::Error::last_os_error()));
        }
        if n as usize != data.len() {
            return Err(format!("overlay: short sendmsg ({n}/{})", data.len()));
        }
        Ok(())
    }

    struct OverlayConn {
        stream: UnixStream,
        read_buf: Vec<u8>,
        next_id: u32,
        shm_file: std::fs::File,
        surface_id: u32,
        layer_id: u32,
        buffers: [u32; 2],
        busy: [bool; 2],
        width: u32,
        height: u32,
        slot_bytes: usize,
    }

    impl OverlayConn {
        fn connect(width: u32, height: u32) -> Result<Self, String> {
            let slot_bytes = (width as usize)
                .checked_mul(height as usize)
                .and_then(|n| n.checked_mul(4))
                .ok_or("overlay: buffer size overflow")?;
            let path = socket_path(
                std::env::var("WAYLAND_DISPLAY").ok().as_deref(),
                std::env::var("XDG_RUNTIME_DIR").ok().as_deref(),
            )?;
            let stream = UnixStream::connect(&path).map_err(|e| format!("overlay: connect {path}: {e}"))?;
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .map_err(|e| format!("overlay: set read timeout: {e}"))?;

            let fd = unsafe { memfd_create(c"freedive-overlay".as_ptr(), MFD_CLOEXEC) };
            if fd < 0 {
                return Err(format!("overlay: memfd_create: {}", std::io::Error::last_os_error()));
            }
            let shm_file = unsafe { std::fs::File::from_raw_fd(fd) };
            shm_file
                .set_len((slot_bytes * 2) as u64)
                .map_err(|e| format!("overlay: resize shm: {e}"))?;

            let mut conn = Self {
                stream,
                read_buf: Vec::new(),
                next_id: 2,
                shm_file,
                surface_id: 0,
                layer_id: 0,
                buffers: [0, 0],
                busy: [false, false],
                width,
                height,
                slot_bytes,
            };
            conn.init()?;
            Ok(conn)
        }

        fn alloc_id(&mut self) -> u32 {
            let id = self.next_id;
            self.next_id += 1;
            id
        }

        fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
            self.stream
                .write_all(bytes)
                .map_err(|e| format!("overlay: write failed: {e}"))
        }

        fn next_msg(&mut self) -> Result<WireMsg, String> {
            let mut chunk = [0u8; 4096];
            loop {
                if let Some(msg) = decode_msg(&mut self.read_buf)? {
                    return Ok(msg);
                }
                let n = self
                    .stream
                    .read(&mut chunk)
                    .map_err(|e| format!("overlay: read failed: {e}"))?;
                if n == 0 {
                    return Err("overlay: compositor closed connection".into());
                }
                self.read_buf.extend_from_slice(&chunk[..n]);
            }
        }

        fn dispatch_msg(&mut self, msg: &WireMsg) -> Result<bool, String> {
            if msg.object_id == WL_DISPLAY_ID && msg.opcode == WL_DISPLAY_EVENT_ERROR {
                let mut r = PayloadReader::new(&msg.payload);
                let obj = r.u32().unwrap_or(0);
                let code = r.u32().unwrap_or(0);
                let text = r.string().unwrap_or_default();
                return Err(format!("overlay: protocol error on {obj} (code {code}): {text}"));
            }
            if msg.object_id == WL_DISPLAY_ID && msg.opcode == WL_DISPLAY_EVENT_DELETE_ID {
                return Ok(true);
            }
            if msg.opcode == WL_BUFFER_EVENT_RELEASE {
                if msg.object_id == self.buffers[0] && self.buffers[0] != 0 {
                    self.busy[0] = false;
                    return Ok(true);
                }
                if msg.object_id == self.buffers[1] && self.buffers[1] != 0 {
                    self.busy[1] = false;
                    return Ok(true);
                }
            }
            if msg.object_id == self.layer_id && self.layer_id != 0 {
                if msg.opcode == 1 {
                    return Err("overlay layer closed".into());
                }
                if msg.opcode == ZWLR_LAYER_SURFACE_EVENT_CONFIGURE
                    && let Some(serial) = PayloadReader::new(&msg.payload).u32()
                {
                    self.send(
                        &MsgBuilder::new(self.layer_id, ZWLR_LAYER_SURFACE_ACK_CONFIGURE)
                            .u32(serial)
                            .encode(),
                    )?;
                }
                return Ok(true);
            }
            Ok(false)
        }

        fn roundtrip(&mut self, mut on_event: impl FnMut(&WireMsg)) -> Result<(), String> {
            let cb = self.alloc_id();
            self.send(&MsgBuilder::new(WL_DISPLAY_ID, WL_DISPLAY_SYNC).u32(cb).encode())?;
            loop {
                let msg = self.next_msg()?;
                if msg.object_id == cb && msg.opcode == WL_CALLBACK_EVENT_DONE {
                    return Ok(());
                }
                if self.dispatch_msg(&msg)? {
                    continue;
                }
                on_event(&msg);
            }
        }

        fn init(&mut self) -> Result<(), String> {
            let reg = self.alloc_id();
            self.send(
                &MsgBuilder::new(WL_DISPLAY_ID, WL_DISPLAY_GET_REGISTRY)
                    .u32(reg)
                    .encode(),
            )?;

            let mut compositor = None;
            let mut shm = None;
            let mut layer_shell = None;
            self.roundtrip(|msg| {
                if msg.object_id == reg && msg.opcode == WL_REGISTRY_EVENT_GLOBAL {
                    let mut r = PayloadReader::new(&msg.payload);
                    if let (Some(name), Some(iface), Some(ver)) = (r.u32(), r.string(), r.u32()) {
                        match iface.as_str() {
                            "wl_compositor" => compositor = Some((name, ver)),
                            "wl_shm" => shm = Some((name, ver)),
                            "zwlr_layer_shell_v1" => layer_shell = Some((name, ver)),
                            _ => {}
                        }
                    }
                }
            })?;

            let (comp_name, comp_ver) = compositor.ok_or("overlay: no wl_compositor")?;
            let (shm_name, _) = shm.ok_or("overlay: no wl_shm")?;
            let (ls_name, ls_ver) = layer_shell.ok_or("overlay: no zwlr_layer_shell_v1")?;

            let comp_id = self.alloc_id();
            self.send(&encode_registry_bind(
                reg,
                comp_name,
                "wl_compositor",
                comp_ver.min(4),
                comp_id,
            ))?;
            let shm_id = self.alloc_id();
            self.send(&encode_registry_bind(reg, shm_name, "wl_shm", 1, shm_id))?;
            let ls_id = self.alloc_id();
            self.send(&encode_registry_bind(
                reg,
                ls_name,
                "zwlr_layer_shell_v1",
                ls_ver.min(4),
                ls_id,
            ))?;

            let surface_id = self.alloc_id();
            self.send(
                &MsgBuilder::new(comp_id, WL_COMPOSITOR_CREATE_SURFACE)
                    .u32(surface_id)
                    .encode(),
            )?;
            self.surface_id = surface_id;

            // Empty wl_region = 100% click-through.
            let empty_region = self.alloc_id();
            self.send(
                &MsgBuilder::new(comp_id, WL_COMPOSITOR_CREATE_REGION)
                    .u32(empty_region)
                    .encode(),
            )?;
            self.send(
                &MsgBuilder::new(surface_id, WL_SURFACE_SET_INPUT_REGION)
                    .u32(empty_region)
                    .encode(),
            )?;
            self.send(&MsgBuilder::new(empty_region, WL_REGION_DESTROY).encode())?;

            let layer_id = self.alloc_id();
            self.send(
                &MsgBuilder::new(ls_id, ZWLR_LAYER_SHELL_GET_LAYER_SURFACE)
                    .u32(layer_id)
                    .u32(surface_id)
                    .u32(0) // focused/default output
                    .u32(ZWLR_LAYER_SHELL_OVERLAY)
                    .string(OVERLAY_NAMESPACE)
                    .encode(),
            )?;
            self.send(
                &MsgBuilder::new(layer_id, ZWLR_LAYER_SURFACE_SET_SIZE)
                    .u32(0)
                    .u32(0)
                    .encode(),
            )?;
            self.send(
                &MsgBuilder::new(layer_id, ZWLR_LAYER_SURFACE_SET_ANCHOR)
                    .u32(ANCHOR_ALL)
                    .encode(),
            )?;
            self.send(
                &MsgBuilder::new(layer_id, ZWLR_LAYER_SURFACE_SET_EXCLUSIVE_ZONE)
                    .i32(-1)
                    .encode(),
            )?;
            self.send(
                &MsgBuilder::new(layer_id, ZWLR_LAYER_SURFACE_SET_MARGIN)
                    .i32(0)
                    .i32(0)
                    .i32(0)
                    .i32(0)
                    .encode(),
            )?;
            self.send(
                &MsgBuilder::new(layer_id, ZWLR_LAYER_SURFACE_SET_KEYBOARD_INTERACTIVITY)
                    .u32(0)
                    .encode(),
            )?;
            self.send(&MsgBuilder::new(surface_id, WL_SURFACE_COMMIT).encode())?;

            let mut serial = None;
            let mut configured: Option<(u32, u32)> = None;
            self.roundtrip(|msg| {
                if msg.object_id == layer_id && msg.opcode == ZWLR_LAYER_SURFACE_EVENT_CONFIGURE {
                    let mut r = PayloadReader::new(&msg.payload);
                    serial = r.u32();
                    if let (Some(cw), Some(ch)) = (r.u32(), r.u32())
                        && cw > 0
                        && ch > 0
                    {
                        configured = Some((cw, ch));
                    }
                }
            })?;
            if let Some((cw, ch)) = configured
                && (cw != self.width || ch != self.height)
            {
                let slot_bytes = (cw as usize)
                    .checked_mul(ch as usize)
                    .and_then(|n| n.checked_mul(4))
                    .ok_or("overlay: configured buffer size overflow")?;
                self.shm_file
                    .set_len((slot_bytes * 2) as u64)
                    .map_err(|e| format!("overlay: resize shm to {cw}x{ch}: {e}"))?;
                self.width = cw;
                self.height = ch;
                self.slot_bytes = slot_bytes;
            }
            if let Some(ser) = serial {
                self.send(
                    &MsgBuilder::new(layer_id, ZWLR_LAYER_SURFACE_ACK_CONFIGURE)
                        .u32(ser)
                        .encode(),
                )?;
            }

            let pool_id = self.alloc_id();
            let create_pool = MsgBuilder::new(shm_id, WL_SHM_CREATE_POOL)
                .u32(pool_id)
                .i32((self.slot_bytes * 2) as i32)
                .encode();
            send_with_fd(&self.stream, &create_pool, self.shm_file.as_raw_fd())?;

            let buf0 = self.alloc_id();
            let buf1 = self.alloc_id();
            for (buf_id, offset) in [(buf0, 0i32), (buf1, self.slot_bytes as i32)] {
                self.send(
                    &MsgBuilder::new(pool_id, WL_SHM_POOL_CREATE_BUFFER)
                        .u32(buf_id)
                        .i32(offset)
                        .i32(self.width as i32)
                        .i32(self.height as i32)
                        .i32((self.width * 4) as i32)
                        .u32(WL_SHM_FORMAT_ARGB8888)
                        .encode(),
                )?;
            }
            self.send(&MsgBuilder::new(pool_id, WL_SHM_POOL_DESTROY).encode())?;

            self.layer_id = layer_id;
            self.buffers = [buf0, buf1];
            self.commit_buffer(0)?;
            Ok(())
        }

        fn dimensions(&self) -> (u32, u32) {
            (self.width, self.height)
        }

        fn commit_buffer(&mut self, slot: usize) -> Result<(), String> {
            self.busy[slot] = true;
            self.send(
                &MsgBuilder::new(self.surface_id, WL_SURFACE_ATTACH)
                    .u32(self.buffers[slot])
                    .i32(0)
                    .i32(0)
                    .encode(),
            )?;
            self.send(
                &MsgBuilder::new(self.surface_id, WL_SURFACE_DAMAGE)
                    .i32(0)
                    .i32(0)
                    .i32(self.width as i32)
                    .i32(self.height as i32)
                    .encode(),
            )?;
            self.send(&MsgBuilder::new(self.surface_id, WL_SURFACE_COMMIT).encode())?;
            self.roundtrip(|_| {})
        }

        fn present(&mut self, pixels: &[u8]) -> Result<(), String> {
            if pixels.len() != self.slot_bytes {
                return Err(format!(
                    "overlay: pixel buffer mismatch ({} != {})",
                    pixels.len(),
                    self.slot_bytes
                ));
            }
            let slot = match (self.busy[0], self.busy[1]) {
                (false, _) => 0,
                (true, false) => 1,
                (true, true) => {
                    self.roundtrip(|_| {})?;
                    if !self.busy[0] {
                        0
                    } else if !self.busy[1] {
                        1
                    } else {
                        return Ok(());
                    }
                }
            };
            self.shm_file
                .seek(SeekFrom::Start((slot * self.slot_bytes) as u64))
                .map_err(|e| format!("overlay: seek shm: {e}"))?;
            self.shm_file
                .write_all(pixels)
                .map_err(|e| format!("overlay: write shm: {e}"))?;
            self.commit_buffer(slot)
        }
    }

    impl Drop for OverlayConn {
        fn drop(&mut self) {
            for buf in self.buffers {
                if buf != 0 {
                    let _ = self.send(&MsgBuilder::new(buf, WL_BUFFER_DESTROY).encode());
                }
            }
            if self.layer_id != 0 {
                let _ = self.send(&MsgBuilder::new(self.layer_id, ZWLR_LAYER_SURFACE_DESTROY).encode());
            }
            if self.surface_id != 0 {
                let _ = self.send(&MsgBuilder::new(self.surface_id, WL_SURFACE_DESTROY).encode());
            }
            let _ = self.stream.flush();
        }
    }

    // ------------------------------------------------------------------ X11 / XWayland Fallback

    fn x11_find_argb32_visual(screen: &x11rb::protocol::xproto::Screen) -> Option<u32> {
        use x11rb::protocol::xproto::VisualClass;
        for depth in &screen.allowed_depths {
            if depth.depth == 32 {
                for vis in &depth.visuals {
                    if vis.class == VisualClass::TRUE_COLOR {
                        return Some(vis.visual_id);
                    }
                }
            }
        }
        None
    }

    fn x11_intern_atom(conn: &x11rb::rust_connection::RustConnection, name: &[u8]) -> Result<u32, String> {
        use x11rb::protocol::xproto::ConnectionExt as _;
        conn.intern_atom(false, name)
            .map_err(|e| format!("x11 intern_atom: {e}"))?
            .reply()
            .map(|r| r.atom)
            .map_err(|e| format!("x11 intern_atom reply: {e}"))
    }

    /// Set the XShape input region (`SO::SET`, `SK::INPUT = 2`) using raw X11
    /// extension wire encoding so click-through works without an extra Cargo feature.
    fn x11_set_shape_input_rects(
        conn: &x11rb::rust_connection::RustConnection,
        window: u32,
        rects: &[(i16, i16, u16, u16)],
    ) -> bool {
        use std::io::IoSlice;
        use x11rb::connection::RequestConnection as _;
        use x11rb::protocol::xproto::ConnectionExt as _;

        let Ok(cookie) = conn.query_extension(b"SHAPE") else {
            return false;
        };
        let Ok(reply) = cookie.reply() else {
            return false;
        };
        if !reply.present {
            return false;
        }
        let length_words = 4u16.saturating_add((rects.len() as u16).saturating_mul(2));
        let mut req = Vec::with_capacity((length_words as usize) * 4);
        req.push(reply.major_opcode);
        req.push(1); // ShapeRectangles minor opcode
        req.extend_from_slice(&length_words.to_ne_bytes());
        req.push(0); // SO::SET (ShapeSet)
        req.push(2); // SK::INPUT (ShapeInput)
        req.push(0); // ClipOrdering::UNSORTED
        req.push(0); // pad
        req.extend_from_slice(&window.to_ne_bytes());
        req.extend_from_slice(&0i16.to_ne_bytes()); // x_offset
        req.extend_from_slice(&0i16.to_ne_bytes()); // y_offset
        for &(x, y, w, h) in rects {
            req.extend_from_slice(&x.to_ne_bytes());
            req.extend_from_slice(&y.to_ne_bytes());
            req.extend_from_slice(&w.to_ne_bytes());
            req.extend_from_slice(&h.to_ne_bytes());
        }
        let slices = [IoSlice::new(&req)];
        conn.send_request_without_reply(&slices, Vec::new()).is_ok()
    }

    fn x11_put_image_strips(
        conn: &x11rb::rust_connection::RustConnection,
        drawable: u32,
        gc: u32,
        depth: u8,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<(), String> {
        use x11rb::connection::RequestConnection as _;
        use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat};

        let row_bytes = (width as usize).saturating_mul(4);
        if row_bytes == 0 || height == 0 {
            return Ok(());
        }
        let max_req = conn.maximum_request_bytes().saturating_sub(64).max(row_bytes);
        // Cap per-strip payload at 256 KiB (or max_req if smaller) for smooth flushing.
        let strip_budget = max_req.min(256 * 1024).max(row_bytes);
        let rows_per_strip = (strip_budget / row_bytes).max(1) as u32;

        let mut y = 0u32;
        while y < height {
            let strip_h = rows_per_strip.min(height - y);
            let start = (y as usize) * row_bytes;
            let end = start + (strip_h as usize) * row_bytes;
            conn.put_image(
                ImageFormat::Z_PIXMAP,
                drawable,
                gc,
                width as u16,
                strip_h as u16,
                0,
                y as i16,
                0,
                depth,
                &pixels[start..end],
            )
            .map_err(|e| format!("x11 overlay put_image: {e}"))?;
            y += strip_h;
        }
        Ok(())
    }

    struct X11OverlayConn {
        conn: x11rb::rust_connection::RustConnection,
        window: u32,
        gc: u32,
        colormap: Option<u32>,
        depth: u8,
        width: u32,
        height: u32,
        mapped: bool,
    }

    impl X11OverlayConn {
        fn connect() -> Result<Self, String> {
            use x11rb::connection::Connection as _;
            use x11rb::protocol::xproto::{
                AtomEnum, ColormapAlloc, ConnectionExt as _, CreateGCAux, CreateWindowAux, PropMode, WindowClass,
            };

            let (conn, screen_num) =
                x11rb::connect(None).map_err(|e| format!("x11 overlay connect: {e}"))?;
            let screen = conn
                .setup()
                .roots
                .get(screen_num)
                .ok_or("x11 overlay: missing default screen")?;
            let root = screen.root;
            let width = (screen.width_in_pixels as u32).max(1);
            let height = (screen.height_in_pixels as u32).max(1);

            let (depth, visual, colormap) = if let Some(vis32) = x11_find_argb32_visual(screen) {
                let cmap = conn.generate_id().map_err(|e| format!("x11 overlay cmap id: {e}"))?;
                conn.create_colormap(ColormapAlloc::NONE, cmap, root, vis32)
                    .map_err(|e| format!("x11 overlay create_colormap: {e}"))?;
                (32u8, vis32, Some(cmap))
            } else {
                (screen.root_depth, screen.root_visual, None)
            };

            let window = conn.generate_id().map_err(|e| format!("x11 overlay win id: {e}"))?;
            let mut aux = CreateWindowAux::new()
                .background_pixel(0)
                .border_pixel(0)
                .override_redirect(1);
            if let Some(cmap) = colormap {
                aux = aux.colormap(cmap);
            }
            conn.create_window(
                depth,
                window,
                root,
                0,
                0,
                width as u16,
                height as u16,
                0,
                WindowClass::INPUT_OUTPUT,
                visual,
                &aux,
            )
            .map_err(|e| format!("x11 overlay create_window: {e}"))?;

            // Set EWMH dock + always-on-top + skip taskbar/pager hints.
            if let (Ok(wm_type), Ok(dock)) = (
                x11_intern_atom(&conn, b"_NET_WM_WINDOW_TYPE"),
                x11_intern_atom(&conn, b"_NET_WM_WINDOW_TYPE_DOCK"),
            ) {
                let _ = conn.change_property(
                    PropMode::REPLACE,
                    window,
                    wm_type,
                    AtomEnum::ATOM,
                    32,
                    1,
                    &dock.to_ne_bytes(),
                );
            }
            if let (Ok(wm_state), Ok(above), Ok(skip_tb), Ok(skip_pg)) = (
                x11_intern_atom(&conn, b"_NET_WM_STATE"),
                x11_intern_atom(&conn, b"_NET_WM_STATE_ABOVE"),
                x11_intern_atom(&conn, b"_NET_WM_STATE_SKIP_TASKBAR"),
                x11_intern_atom(&conn, b"_NET_WM_STATE_SKIP_PAGER"),
            ) {
                let mut atoms = Vec::with_capacity(12);
                atoms.extend_from_slice(&above.to_ne_bytes());
                atoms.extend_from_slice(&skip_tb.to_ne_bytes());
                atoms.extend_from_slice(&skip_pg.to_ne_bytes());
                let _ = conn.change_property(
                    PropMode::REPLACE,
                    window,
                    wm_state,
                    AtomEnum::ATOM,
                    32,
                    3,
                    &atoms,
                );
            }
            let _ = conn.change_property(
                PropMode::REPLACE,
                window,
                AtomEnum::WM_NAME,
                AtomEnum::STRING,
                8,
                OVERLAY_NAMESPACE.len() as u32,
                OVERLAY_NAMESPACE.as_bytes(),
            );

            // Empty XShape input region => 100% click-through on X11 & XWayland.
            let _ = x11_set_shape_input_rects(&conn, window, &[]);

            let gc = conn.generate_id().map_err(|e| format!("x11 overlay gc id: {e}"))?;
            conn.create_gc(gc, window, &CreateGCAux::new())
                .map_err(|e| format!("x11 overlay create_gc: {e}"))?;
            conn.flush().map_err(|e| format!("x11 overlay flush: {e}"))?;

            Ok(Self {
                conn,
                window,
                gc,
                colormap,
                depth,
                width,
                height,
                mapped: false,
            })
        }

        fn dimensions(&self) -> (u32, u32) {
            (self.width, self.height)
        }

        fn present(&mut self, pixels: &[u8], has_items: bool) -> Result<(), String> {
            use x11rb::connection::Connection as _;
            use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt as _, StackMode};

            let expected = (self.width as usize)
                .checked_mul(self.height as usize)
                .and_then(|n| n.checked_mul(4))
                .ok_or("x11 overlay: buffer size overflow")?;
            if pixels.len() != expected {
                return Err(format!(
                    "x11 overlay: pixel buffer mismatch ({} != {expected})",
                    pixels.len()
                ));
            }

            if !has_items {
                if self.mapped {
                    self.conn
                        .unmap_window(self.window)
                        .map_err(|e| format!("x11 overlay unmap: {e}"))?;
                    self.conn.flush().map_err(|e| format!("x11 overlay flush: {e}"))?;
                    self.mapped = false;
                }
                return Ok(());
            }

            if !self.mapped {
                self.conn
                    .map_window(self.window)
                    .map_err(|e| format!("x11 overlay map: {e}"))?;
                let _ = self.conn.configure_window(
                    self.window,
                    &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                );
                self.mapped = true;
            }
            // Buffer is already premultiplied little-endian BGRA ([B, G, R, A]) matching 32-bit ZPixmap.
            x11_put_image_strips(&self.conn, self.window, self.gc, self.depth, self.width, self.height, pixels)?;
            self.conn.flush().map_err(|e| format!("x11 overlay flush: {e}"))
        }
    }

    impl Drop for X11OverlayConn {
        fn drop(&mut self) {
            use x11rb::connection::Connection as _;
            use x11rb::protocol::xproto::ConnectionExt as _;
            if self.mapped {
                let _ = self.conn.unmap_window(self.window);
            }
            let _ = self.conn.free_gc(self.gc);
            let _ = self.conn.destroy_window(self.window);
            if let Some(cmap) = self.colormap {
                let _ = self.conn.free_colormap(cmap);
            }
            let _ = self.conn.flush();
        }
    }

    enum OverlayBackend {
        Wayland(OverlayConn),
        X11(X11OverlayConn),
    }

    impl OverlayBackend {
        fn connect(out_w: u32, out_h: u32) -> Result<Self, String> {
            let has_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
            let has_x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());

            if has_wayland {
                match OverlayConn::connect(out_w, out_h) {
                    Ok(wl) => return Ok(Self::Wayland(wl)),
                    Err(wl_err) => {
                        if has_x11 {
                            match X11OverlayConn::connect() {
                                Ok(x11) => {
                                    eprintln!(
                                        "[overlay] Wayland layer-shell unavailable ({wl_err}); using X11/XWayland fallback"
                                    );
                                    return Ok(Self::X11(x11));
                                }
                                Err(x11_err) => {
                                    return Err(format!("wayland: {wl_err}; x11: {x11_err}"));
                                }
                            }
                        }
                        return Err(wl_err);
                    }
                }
            }

            if has_x11 {
                let x11 = X11OverlayConn::connect()?;
                eprintln!("[overlay] using X11 click-through overlay");
                return Ok(Self::X11(x11));
            }

            Err("neither WAYLAND_DISPLAY nor DISPLAY is set".into())
        }

        fn dimensions(&self) -> (u32, u32) {
            match self {
                Self::Wayland(c) => c.dimensions(),
                Self::X11(c) => c.dimensions(),
            }
        }

        fn present(&mut self, pixels: &[u8], has_items: bool) -> Result<(), String> {
            match self {
                Self::Wayland(c) => c.present(pixels),
                Self::X11(c) => c.present(pixels, has_items),
            }
        }
    }

    pub enum OverlayCmd {
        Draw(String),
        InkDraw {
            shape: String,
            params: Value,
            color: Option<String>,
        },
        Clear,
        Undo,
        SetFrameSize(u32, u32),
        SetSessionId(String),
        Shutdown,
    }

    /// Thread-safe handle to send `clear`/`undo` from `launcher.rs`.
    #[derive(Clone, Default)]
    pub struct OverlayController {
        tx: Option<std::sync::Arc<std::sync::Mutex<Sender<OverlayCmd>>>>,
    }

    impl OverlayController {
        pub fn clear(&self) {
            if let Some(tx) = &self.tx
                && let Ok(guard) = tx.lock()
            {
                let _ = guard.send(OverlayCmd::Clear);
            }
        }

        pub fn undo(&self) {
            if let Some(tx) = &self.tx
                && let Ok(guard) = tx.lock()
            {
                let _ = guard.send(OverlayCmd::Undo);
            }
        }
    }

    /// Handle to the fullscreen click-through Wayland overlay thread.
    pub struct ScreenOverlay {
        tx: Option<Sender<OverlayCmd>>,
        thread: Option<JoinHandle<()>>,
        session_id: String,
        preserve_cache_on_drop: bool,
        snapshot: SharedOverlaySnapshot,
        sync_cursor: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    impl ScreenOverlay {
        pub fn start(session_id: impl Into<String>) -> Self {
            Self::start_with_options(session_id, false)
        }

        pub fn start_with_options(session_id: impl Into<String>, preserve_cache_on_drop: bool) -> Self {
            use std::sync::atomic::{AtomicBool, Ordering};
            let sid = sanitize_session_id(&session_id.into());
            prune_stale_cache_dirs(&sid);
            let (out_w, out_h) = crate::niri_actions::focused_output_bounds()
                .map(|(_, _, w, h)| (w.max(1) as u32, h.max(1) as u32))
                .unwrap_or((DEFAULT_OUT_WIDTH, DEFAULT_OUT_HEIGHT));
            let (tx, rx) = mpsc::channel::<OverlayCmd>();
            let thread_sid = sid.clone();
            let snapshot: SharedOverlaySnapshot = std::sync::Arc::new(std::sync::RwLock::new(None));
            let thread_snapshot = snapshot.clone();
            let sync_cursor = std::sync::Arc::new(AtomicBool::new(false));
            let thread_sync_cursor = sync_cursor.clone();

            let thread = std::thread::Builder::new()
                .name("freedive-overlay".into())
                .spawn(move || {
                    let mut state = OverlayState::new(out_w, out_h);
                    let mut session_id = thread_sid;
                    let mut conn = match OverlayBackend::connect(out_w, out_h) {
                        Ok(c) => {
                            let (cw, ch) = c.dimensions();
                            if cw != state.out_w || ch != state.out_h {
                                if state.frame_w == state.out_w && state.frame_h == state.out_h {
                                    state.frame_w = cw;
                                    state.frame_h = ch;
                                }
                                state.out_w = cw;
                                state.out_h = ch;
                            }
                            Some(c)
                        }
                        Err(e) => {
                            eprintln!("[overlay] display overlay unavailable ({e}); running cache-only");
                            None
                        }
                    };
                    let mut anim_start: Option<Instant> = None;
                    let mut active_cursor_motion: Option<CursorMotion> = None;
                    let mut last_cursor_pos: Option<(i32, i32)> = None;
                    let mut dirty = false;

                    loop {
                        // 0% idle CPU: park indefinitely when neither animating nor waiting on an answer TTL.
                        let now = Instant::now();
                        let anim_wait = if let Some(started) = anim_start {
                            let elapsed = now.saturating_duration_since(started);
                            if elapsed >= ANIM_DURATION {
                                anim_start = None;
                                None
                            } else {
                                Some(ANIM_FRAME_INTERVAL.min(ANIM_DURATION.saturating_sub(elapsed)))
                            }
                        } else {
                            None
                        };
                        let expiry_wait = state
                            .next_expiry()
                            .map(|deadline| deadline.saturating_duration_since(now));
                        let wait = match (anim_wait, expiry_wait) {
                            (Some(a), Some(b)) => Some(a.min(b)),
                            (Some(a), None) => Some(a),
                            (None, Some(b)) => Some(b),
                            (None, None) => None,
                        };
                        let next_cmd = if let Some(dur) = wait {
                            match rx.recv_timeout(dur) {
                                Ok(cmd) => Some(cmd),
                                Err(RecvTimeoutError::Timeout) => None,
                                Err(RecvTimeoutError::Disconnected) => break,
                            }
                        } else {
                            match rx.recv() {
                                Ok(cmd) => Some(cmd),
                                Err(_) => break,
                            }
                        };

                        let mut cache_due = false;
                        if let Some(cmd) = next_cmd {
                            match cmd {
                                OverlayCmd::Draw(line) => {
                                    if let Some(directive) = parse_draw_line(&line) {
                                        let is_add = matches!(directive, DrawDirective::Add(_));
                                        let motion = match &directive {
                                            DrawDirective::Add(item) => item.shape.cursor_motion(),
                                            _ => None,
                                        };
                                        if state.apply_directive(directive) {
                                            dirty = true;
                                            cache_due = true;
                                            if is_add {
                                                anim_start = Some(Instant::now());
                                            } else if state.items.is_empty() {
                                                anim_start = None;
                                            }
                                            if thread_sync_cursor.load(Ordering::Relaxed) {
                                                active_cursor_motion = motion;
                                                last_cursor_pos = None;
                                                if let Some(ref m) = active_cursor_motion
                                                    && let Some((x, y)) = m.sample(0.0)
                                                {
                                                    let (ox, oy) = state.scale().pt(x, y);
                                                    let pos = (ox.round() as i32, oy.round() as i32);
                                                    last_cursor_pos = Some(pos);
                                                    crate::hud::move_cursor(pos.0, pos.1);
                                                }
                                            } else {
                                                active_cursor_motion = None;
                                                last_cursor_pos = None;
                                            }
                                        }
                                    }
                                }
                                OverlayCmd::InkDraw { shape, params, color } => {
                                    if let Some(directive) = parse_ink_draw(&shape, &params, color.as_deref()) {
                                        let is_add = matches!(directive, DrawDirective::Add(_));
                                        let motion = match &directive {
                                            DrawDirective::Add(item) => item.shape.cursor_motion(),
                                            _ => None,
                                        };
                                        if state.apply_directive(directive) {
                                            dirty = true;
                                            cache_due = true;
                                            if is_add {
                                                anim_start = Some(Instant::now());
                                            } else if state.items.is_empty() {
                                                anim_start = None;
                                            }
                                            if thread_sync_cursor.load(Ordering::Relaxed) {
                                                active_cursor_motion = motion;
                                                last_cursor_pos = None;
                                                if let Some(ref m) = active_cursor_motion
                                                    && let Some((x, y)) = m.sample(0.0)
                                                {
                                                    let (ox, oy) = state.scale().pt(x, y);
                                                    let pos = (ox.round() as i32, oy.round() as i32);
                                                    last_cursor_pos = Some(pos);
                                                    crate::hud::move_cursor(pos.0, pos.1);
                                                }
                                            } else {
                                                active_cursor_motion = None;
                                                last_cursor_pos = None;
                                            }
                                        }
                                    }
                                }
                                OverlayCmd::Clear => {
                                    if state.clear() {
                                        dirty = true;
                                        cache_due = true;
                                        anim_start = None;
                                        active_cursor_motion = None;
                                        last_cursor_pos = None;
                                    }
                                }
                                OverlayCmd::Undo => {
                                    if state.undo() {
                                        dirty = true;
                                        cache_due = true;
                                        anim_start = None;
                                        active_cursor_motion = None;
                                        last_cursor_pos = None;
                                    }
                                }
                                OverlayCmd::SetFrameSize(fw, fh) => {
                                    if state.set_frame_size(fw, fh) {
                                        dirty = true;
                                        cache_due = true;
                                    }
                                }
                                OverlayCmd::SetSessionId(next_id) => {
                                    let clean = sanitize_session_id(&next_id);
                                    if clean != session_id {
                                        let _ = std::fs::remove_dir_all(session_cache_dir(&session_id));
                                        session_id = clean;
                                        dirty = true;
                                        cache_due = true;
                                    }
                                }
                                OverlayCmd::Shutdown => break,
                            }
                        }

                        if state.prune_expired(Instant::now()) {
                            dirty = true;
                            cache_due = true;
                            if state.items.is_empty() {
                                anim_start = None;
                            }
                        }

                        let progress = match anim_start {
                            Some(started) => {
                                let p = (started.elapsed().as_secs_f32() / ANIM_DURATION.as_secs_f32()).min(1.0);
                                dirty = true;
                                if p >= 1.0 {
                                    anim_start = None;
                                    cache_due = true;
                                }
                                p
                            }
                            None => 1.0,
                        };

                        if let Some(ref motion) = active_cursor_motion {
                            if thread_sync_cursor.load(Ordering::Relaxed)
                                && let Some((x, y)) = motion.sample(ease_out_cubic(progress))
                            {
                                let (ox, oy) = state.scale().pt(x, y);
                                let pos = (ox.round() as i32, oy.round() as i32);
                                if last_cursor_pos != Some(pos) {
                                    last_cursor_pos = Some(pos);
                                    crate::hud::move_cursor(pos.0, pos.1);
                                }
                            }
                            if progress >= 1.0 {
                                active_cursor_motion = None;
                            }
                        }

                        if dirty || cache_due {
                            dirty = false;
                            let flush_now = cache_due || progress >= 1.0;
                            let pixels = render_overlay_frame(&state, progress);
                            if let Ok(mut guard) = thread_snapshot.write() {
                                if state.items.is_empty() {
                                    *guard = None;
                                } else {
                                    *guard = Some(std::sync::Arc::new(OverlaySnapshot {
                                        width: state.out_w,
                                        height: state.out_h,
                                        argb_premul: pixels.clone(),
                                    }));
                                }
                            }
                            if let Some(c) = conn.as_mut()
                                && let Err(e) = c.present(&pixels, !state.items.is_empty())
                            {
                                eprintln!("[overlay] present failed ({e}); switching to cache-only");
                                conn = None;
                            }
                            if flush_now {
                                write_cache_files(&state, &session_id, &pixels);
                            }
                        }
                    }
                    if let Ok(mut guard) = thread_snapshot.write() {
                        *guard = None;
                    }
                    drop(conn);
                });

            match thread {
                Ok(handle) => Self {
                    tx: Some(tx),
                    thread: Some(handle),
                    session_id: sid,
                    preserve_cache_on_drop,
                    snapshot,
                    sync_cursor,
                },
                Err(err) => {
                    eprintln!("[overlay] failed to spawn worker thread ({err})");
                    Self {
                        tx: None,
                        thread: None,
                        session_id: sid,
                        preserve_cache_on_drop,
                        snapshot,
                        sync_cursor,
                    }
                }
            }
        }

        /// Enable or disable smooth Drive-mode cursor sync on overlay drawings.
        /// Guide mode must keep this `false`.
        pub fn set_cursor_sync(&self, enabled: bool) {
            self.sync_cursor
                .store(enabled, std::sync::atomic::Ordering::Relaxed);
        }

        /// Cheap read-only snapshot of the active rendered premultiplied ARGB8888
        /// overlay buffer (`None` when no items are active or after shutdown).
        pub fn snapshot(&self) -> Option<std::sync::Arc<OverlaySnapshot>> {
            self.snapshot.read().ok().and_then(|g| g.clone())
        }

        /// Clone of the lock-free-read shared snapshot handle for screenshot compositing.
        pub fn snapshot_handle(&self) -> SharedOverlaySnapshot {
            self.snapshot.clone()
        }

        pub fn controller(&self) -> OverlayController {
            OverlayController {
                tx: self.tx.clone().map(|s| std::sync::Arc::new(std::sync::Mutex::new(s))),
            }
        }

        pub fn apply_line(&self, line: &str) {
            if let Some(tx) = &self.tx {
                let _ = tx.send(OverlayCmd::Draw(line.to_string()));
            }
        }

        pub fn apply_ink(&self, shape: &str, params: Value, color: Option<String>) {
            if let Some(tx) = &self.tx {
                let _ = tx.send(OverlayCmd::InkDraw {
                    shape: shape.to_string(),
                    params,
                    color,
                });
            }
        }

        pub fn clear(&self) {
            if let Some(tx) = &self.tx {
                let _ = tx.send(OverlayCmd::Clear);
            }
        }

        pub fn undo(&self) {
            if let Some(tx) = &self.tx {
                let _ = tx.send(OverlayCmd::Undo);
            }
        }

        pub fn set_frame_size(&self, w: u32, h: u32) {
            if let Some(tx) = &self.tx {
                let _ = tx.send(OverlayCmd::SetFrameSize(w, h));
            }
        }

        pub fn set_session_id(&mut self, session_id: &str) {
            let clean = sanitize_session_id(session_id);
            if clean == self.session_id {
                return;
            }
            self.session_id = clean.clone();
            if let Some(tx) = &self.tx {
                let _ = tx.send(OverlayCmd::SetSessionId(clean));
            }
        }

        pub fn cache_dir(&self) -> PathBuf {
            session_cache_dir(&self.session_id)
        }

        pub fn shutdown(&mut self) {
            if let Some(tx) = self.tx.take() {
                let _ = tx.send(OverlayCmd::Shutdown);
            }
            if let Some(handle) = self.thread.take() {
                let _ = handle.join();
            }
            if let Ok(mut guard) = self.snapshot.write() {
                *guard = None;
            }
            if !self.preserve_cache_on_drop {
                let _ = std::fs::remove_dir_all(self.cache_dir());
            }
        }
    }

    impl Drop for ScreenOverlay {
        fn drop(&mut self) {
            self.shutdown();
        }
    }

    /// Render a Twilight sample scene on Niri for ~3 s, verify the saved
    /// `current_overlay.json` & `current_overlay.png`, then clean up and exit.
    pub fn run_overlay_test() -> Result<(), String> {
        let sid = format!("overlay-test-{}", std::process::id());
        let mut overlay = ScreenOverlay::start_with_options(&sid, true);
        let dir = overlay.cache_dir();

        overlay.apply_line("box 120 140 340 160 \"Target region\" @demo_box color=#68C7F0 width=3");
        overlay.apply_line("circle 560 220 48 \"Focus\" @demo_circle color=#6FD6A8 width=3");
        overlay.apply_line("arrow 460 220 512 220 @demo_arrow color=#68C7F0 width=3");
        overlay.apply_line("step 1 120 112 \"Start here\" @demo_step color=#6FD6A8");
        overlay.apply_line(
            "card 120 340 \"FreeDive Overlay Test\\nClick-through Twilight glass card\\nZero idle CPU\" @demo_card color=#68C7F0",
        );

        std::thread::sleep(Duration::from_secs(3));
        overlay.shutdown();

        let json_path = dir.join("current_overlay.json");
        let png_path = dir.join("current_overlay.png");
        let json_text =
            std::fs::read_to_string(&json_path).map_err(|e| format!("missing {}: {e}", json_path.display()))?;
        let parsed: Value =
            serde_json::from_str(&json_text).map_err(|e| format!("invalid {}: {e}", json_path.display()))?;
        let count = parsed.get("count").and_then(Value::as_u64).unwrap_or(0);
        if count != 5 {
            return Err(format!("expected 5 overlay items in cache JSON, got {count}"));
        }
        let png_bytes = std::fs::read(&png_path).map_err(|e| format!("missing {}: {e}", png_path.display()))?;
        if png_bytes.len() < 32 || &png_bytes[0..8] != b"\x89PNG\r\n\x1a\n" {
            return Err(format!("invalid PNG signature in {}", png_path.display()));
        }
        println!(
            "overlay-test ok: {count} items, {} bytes PNG verified at {}",
            png_bytes.len(),
            dir.display()
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}

#[cfg(target_os = "linux")]
pub use linux::{OverlayController, ScreenOverlay, run_overlay_test};

#[cfg(not(target_os = "linux"))]
#[derive(Clone, Default)]
pub struct OverlayController;

#[cfg(not(target_os = "linux"))]
impl OverlayController {
    pub fn clear(&self) {}
    pub fn undo(&self) {}
}

#[cfg(not(target_os = "linux"))]
pub struct ScreenOverlay {
    session_id: String,
}

#[cfg(not(target_os = "linux"))]
impl ScreenOverlay {
    pub fn start(session_id: impl Into<String>) -> Self {
        Self {
            session_id: sanitize_session_id(&session_id.into()),
        }
    }
    pub fn controller(&self) -> OverlayController {
        OverlayController
    }
    pub fn apply_line(&self, _line: &str) {}
    pub fn apply_ink(&self, _shape: &str, _params: Value, _color: Option<String>) {}
    pub fn clear(&self) {}
    pub fn undo(&self) {}
    pub fn set_frame_size(&self, _w: u32, _h: u32) {}
    pub fn set_session_id(&mut self, session_id: &str) {
        self.session_id = sanitize_session_id(session_id);
    }
    pub fn cache_dir(&self) -> PathBuf {
        session_cache_dir(&self.session_id)
    }
    pub fn set_cursor_sync(&self, _enabled: bool) {}
    pub fn snapshot(&self) -> Option<std::sync::Arc<OverlaySnapshot>> {
        None
    }
    pub fn snapshot_handle(&self) -> SharedOverlaySnapshot {
        std::sync::Arc::new(std::sync::RwLock::new(None))
    }
    pub fn shutdown(&mut self) {}
}

#[cfg(not(target_os = "linux"))]
pub fn run_overlay_test() -> Result<(), String> {
    Err("overlay-test runs on Linux only".into())
}

// ------------------------------------------------------------------ Tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_draw_verbs_and_options() {
        let b = parse_draw_line("box 10 20 100 50 \"Click me\" @b1 color=#68C7F0 width=4").unwrap();
        match b {
            DrawDirective::Add(it) => {
                assert_eq!(it.id.as_deref(), Some("b1"));
                assert_eq!(it.verb, "box");
                assert_eq!(it.color, [0x68, 0xC7, 0xF0, 0xFF]);
                assert_eq!(it.width, 4.0);
                assert!(matches!(it.shape, OverlayShape::Box { label: Some(_), .. }));
            }
            other => panic!("{other:?}"),
        }

        assert!(matches!(
            parse_draw_line("highlight 10 20 30 40"),
            Some(DrawDirective::Add(OverlayItem {
                shape: OverlayShape::Box { .. },
                ..
            }))
        ));
        assert!(matches!(
            parse_draw_line("circle 100 100 25 \"Here\""),
            Some(DrawDirective::Add(OverlayItem {
                shape: OverlayShape::Circle { .. },
                ..
            }))
        ));
        assert!(matches!(
            parse_draw_line("ellipse 10 10 80 40"),
            Some(DrawDirective::Add(OverlayItem {
                shape: OverlayShape::Ellipse { .. },
                ..
            }))
        ));
        assert!(matches!(
            parse_draw_line("line 1 2 3 4 red width=2"),
            Some(DrawDirective::Add(OverlayItem {
                shape: OverlayShape::Line { .. },
                ..
            }))
        ));
        match parse_draw_line("arrow 1 2 100 100 straight @a1").unwrap() {
            DrawDirective::Add(it) => {
                assert!(matches!(it.shape, OverlayShape::Arrow { straight: true, .. }));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            parse_draw_line("stroke 0 0 10 10 20 5"),
            Some(DrawDirective::Add(OverlayItem {
                shape: OverlayShape::Stroke { .. },
                ..
            }))
        ));
        assert!(matches!(
            parse_draw_line("pen 50 50 10 5 10 -5"),
            Some(DrawDirective::Add(OverlayItem {
                shape: OverlayShape::Pen { .. },
                ..
            }))
        ));
        match parse_draw_line("marker 50 50 40 0").unwrap() {
            DrawDirective::Add(it) => {
                assert!(it.width >= 16.0);
                assert!(it.color[3] <= 0x99);
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            parse_draw_line("step 3 200 300 \"Save\""),
            Some(DrawDirective::Add(OverlayItem {
                shape: OverlayShape::Step { n: 3, .. },
                ..
            }))
        ));
        assert!(matches!(
            parse_draw_line("label 10 20 \"Badge\""),
            Some(DrawDirective::Add(OverlayItem {
                shape: OverlayShape::Label { .. },
                ..
            }))
        ));
        assert!(matches!(
            parse_draw_line("card 10 20 \"Line 1\\nLine 2\""),
            Some(DrawDirective::Add(OverlayItem {
                shape: OverlayShape::Card { .. },
                ..
            }))
        ));
        assert!(matches!(
            parse_draw_line("text 10 20 \"Plain\""),
            Some(DrawDirective::Add(OverlayItem {
                shape: OverlayShape::Text { .. },
                ..
            }))
        ));
        assert!(matches!(
            parse_draw_line("answer \"# Title\\n- item\""),
            Some(DrawDirective::Add(OverlayItem {
                shape: OverlayShape::Answer { .. },
                ..
            }))
        ));
        assert_eq!(parse_draw_line("erase @b1"), Some(DrawDirective::EraseId("b1".into())));
        assert_eq!(parse_draw_line("erase last"), Some(DrawDirective::EraseLast));
        assert_eq!(parse_draw_line("clear"), Some(DrawDirective::Clear));

        // Optional "draw " prefix + label="quoted string" syntax
        match parse_draw_line("draw circle 140 215 48 color=#68C7F0 label=\"Sign In\"").unwrap() {
            DrawDirective::Add(it) => {
                assert_eq!(it.verb, "circle");
                assert_eq!(it.color, [0x68, 0xC7, 0xF0, 0xFF]);
                assert!(matches!(
                    it.shape,
                    OverlayShape::Circle {
                        x,
                        y,
                        r,
                        label: Some(ref lbl)
                    } if (x - 140.0).abs() < 0.1
                        && (y - 215.0).abs() < 0.1
                        && (r - 48.0).abs() < 0.1
                        && lbl == "Sign In"
                ));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            parse_draw_line("Draw circle 140 215 48 label=\"Mixed\""),
            Some(DrawDirective::Add(OverlayItem {
                shape: OverlayShape::Circle { .. },
                ..
            }))
        ));
    }

    #[test]
    fn parses_ink_draw_shapes_and_bounding_box_circle() {
        match parse_ink_draw(
            "circle",
            &serde_json::json!({"x": 86.0, "y": 136.0, "w": 28.0, "h": 28.0}),
            Some("#4285ff"),
        )
        .unwrap()
        {
            DrawDirective::Add(it) => {
                assert_eq!(it.color, [0x42, 0x85, 0xFF, 0xFF]);
                assert!(matches!(
                    it.shape,
                    OverlayShape::Circle { x, y, r, .. }
                        if (x - 100.0).abs() < 0.1 && (y - 150.0).abs() < 0.1 && (r - 14.0).abs() < 0.1
                ));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            parse_ink_draw(
                "ellipse",
                &serde_json::json!({"x": 10.0, "y": 20.0, "w": 30.0, "h": 40.0}),
                None,
            ),
            Some(DrawDirective::Add(OverlayItem {
                shape: OverlayShape::Ellipse { .. },
                ..
            }))
        ));
        assert!(matches!(
            parse_ink_draw(
                "stroke",
                &serde_json::json!({"pts": [[0.0, 0.0], [10.0, 10.0], [20.0, 5.0]]}),
                None,
            ),
            Some(DrawDirective::Add(OverlayItem {
                shape: OverlayShape::Stroke { .. },
                ..
            }))
        ));
        assert!(matches!(
            parse_ink_draw(
                "highlighter",
                &serde_json::json!({"x": 5.0, "y": 5.0, "moves": [[10.0, 0.0], [5.0, 5.0]]}),
                None,
            ),
            Some(DrawDirective::Add(OverlayItem {
                shape: OverlayShape::Marker { .. },
                ..
            }))
        ));
        assert!(matches!(
            parse_ink_draw("clear", &serde_json::json!({}), None),
            Some(DrawDirective::Clear)
        ));
    }

    #[test]
    fn supports_multi_turn_layering_id_replacement_undo_and_clear() {
        let mut st = OverlayState::new(1680, 1050);
        assert!(st.apply_line("box 10 10 50 50 @a"));
        assert!(st.apply_line("circle 200 200 30 @b"));
        assert_eq!(st.items.len(), 2);

        // Replacing @a updates in place (count stays 2) and moves it to top.
        assert!(st.apply_line("box 20 20 60 60 @a color=mint"));
        assert_eq!(st.items.len(), 2);
        assert_eq!(st.items.last().unwrap().id.as_deref(), Some("a"));

        // Erase by id.
        assert!(st.apply_line("erase @b"));
        assert_eq!(st.items.len(), 1);

        // Undo removes the last item.
        assert!(st.undo());
        assert!(st.items.is_empty());

        // Clear after adding items.
        st.apply_line("line 0 0 100 100");
        st.apply_line("text 10 10 \"hi\"");
        assert!(st.clear());
        assert!(st.items.is_empty());
        assert!(!st.clear());
    }

    #[test]
    fn parses_colors_and_scales_coordinates() {
        assert_eq!(parse_color("#68C7F0"), Some(TWILIGHT_SKY));
        assert_eq!(parse_color("#6FD6A880"), Some([0x6F, 0xD6, 0xA8, 0x80]));
        assert_eq!(parse_color("#FFFFFF10"), Some([0xFF, 0xFF, 0xFF, 0x40])); // min alpha enforced
        assert_eq!(parse_color("mint"), Some(TWILIGHT_MINT));
        assert_eq!(parse_color("red"), Some(TWILIGHT_RED));
        assert_eq!(parse_color("not-a-color"), None);

        let scale = CoordScale::new(1680, 1050, 1280, 800);
        let (px, py) = scale.pt(640.0, 400.0);
        assert!((px - 840.0).abs() < 0.01);
        assert!((py - 525.0).abs() < 0.01);
    }

    #[test]
    fn png_writer_emits_valid_ihdr_idat_iend() {
        // 4x2 premultiplied ARGB8888 sample.
        let mut pixels = vec![0u8; 4 * 2 * 4];
        pixels[0..4].copy_from_slice(&[0xF0, 0xC7, 0x68, 0xFF]); // #68C7F0 opaque
        let png = encode_argb_png(4, 2, &pixels).unwrap();
        assert_eq!(&png[0..8], b"\x89PNG\r\n\x1a\n");

        // Parse chunks strictly to verify lengths, tags, and CRCs.
        let mut pos = 8usize;
        let mut tags = Vec::new();
        while pos < png.len() {
            let len = u32::from_be_bytes(png[pos..pos + 4].try_into().unwrap()) as usize;
            let tag: [u8; 4] = png[pos + 4..pos + 8].try_into().unwrap();
            let crc_got = u32::from_be_bytes(png[pos + 8 + len..pos + 12 + len].try_into().unwrap());
            let crc_exp = crc32_ieee(&png[pos + 4..pos + 8 + len]);
            assert_eq!(crc_got, crc_exp, "CRC mismatch on {tag:?}");
            tags.push(tag);
            pos += 12 + len;
        }
        assert_eq!(tags, vec![*b"IHDR", *b"IDAT", *b"IEND"]);
    }

    #[test]
    fn extracts_cursor_motion_for_all_overlay_verbs_and_ink_draw() {
        // box -> center
        assert_eq!(
            cursor_motion_for_line("box 100 200 80 40 \"Save\""),
            Some(CursorMotion::Point(140.0, 220.0))
        );
        // circle -> center
        assert_eq!(
            cursor_motion_for_line("circle 300 150 32 \"Here\""),
            Some(CursorMotion::Point(300.0, 150.0))
        );
        // step -> badge center
        assert_eq!(
            cursor_motion_for_line("step 2 410 520 \"Click\""),
            Some(CursorMotion::Point(410.0, 520.0))
        );
        // arrow -> start to end path
        let arrow = cursor_motion_for_line("arrow 10 20 110 20").unwrap();
        assert_eq!(arrow, CursorMotion::Path(vec![(10.0, 20.0), (110.0, 20.0)]));
        assert_eq!(arrow.sample(0.0), Some((10.0, 20.0)));
        assert_eq!(arrow.sample(0.5), Some((60.0, 20.0)));
        assert_eq!(arrow.sample(1.0), Some((110.0, 20.0)));
        // pen -> accumulated relative moves
        let pen = cursor_motion_for_line("pen 50 50 30 0 0 40").unwrap();
        assert_eq!(pen, CursorMotion::Path(vec![(50.0, 50.0), (80.0, 50.0), (80.0, 90.0)]));
        assert_eq!(pen.sample(0.0), Some((50.0, 50.0)));
        assert_eq!(pen.endpoint(), Some((80.0, 90.0)));
        // marker -> accumulated relative moves
        let marker = cursor_motion_for_line("marker 10 10 20 0 20 0").unwrap();
        assert_eq!(
            marker,
            CursorMotion::Path(vec![(10.0, 10.0), (30.0, 10.0), (50.0, 10.0)])
        );
        assert_eq!(marker.sample(0.5), Some((30.0, 10.0)));
        // clear/erase produce no cursor motion
        assert_eq!(cursor_motion_for_line("clear"), None);
        assert_eq!(cursor_motion_for_line("erase last"), None);

        // live ink.draw payloads
        assert_eq!(
            cursor_motion_for_ink(
                "rect",
                &serde_json::json!({"x": 10.0, "y": 20.0, "w": 60.0, "h": 40.0}),
                Some("#4285ff"),
            ),
            Some(CursorMotion::Point(40.0, 40.0))
        );
        assert_eq!(
            cursor_motion_for_ink(
                "circle",
                &serde_json::json!({"x": 86.0, "y": 136.0, "w": 28.0, "h": 28.0}),
                None,
            ),
            Some(CursorMotion::Point(100.0, 150.0))
        );
        assert_eq!(
            cursor_motion_for_ink(
                "arrow",
                &serde_json::json!({"x1": 0.0, "y1": 0.0, "x2": 100.0, "y2": 50.0}),
                None,
            ),
            Some(CursorMotion::Path(vec![(0.0, 0.0), (100.0, 50.0)]))
        );
        assert_eq!(
            cursor_motion_for_ink(
                "pen",
                &serde_json::json!({"x": 5.0, "y": 5.0, "moves": [[10.0, 0.0], [0.0, 10.0]]}),
                None,
            ),
            Some(CursorMotion::Path(vec![(5.0, 5.0), (15.0, 5.0), (15.0, 15.0)]))
        );
    }

    #[test]
    fn answer_card_auto_expires_and_replaces_previous() {
        let mut st = OverlayState::new(1280, 720);
        let t0 = Instant::now();
        let d1 = parse_draw_line("answer \"You have Chromium open.\"").unwrap();
        assert!(st.apply_directive_at(d1, t0));
        assert_eq!(st.items.len(), 1);
        let exp1 = st.next_expiry().expect("answer card should auto-expire");
        assert!(exp1 >= t0 + Duration::from_secs(8));

        // Second answer replaces the first instead of stacking.
        let d2 = parse_draw_line("answer \"Updated screen summary.\"").unwrap();
        assert!(st.apply_directive_at(d2, t0 + Duration::from_secs(1)));
        assert_eq!(st.items.len(), 1);

        // Not expired yet at +5s, expired at +20s.
        assert!(!st.prune_expired(t0 + Duration::from_secs(5)));
        assert_eq!(st.items.len(), 1);
        assert!(st.prune_expired(t0 + Duration::from_secs(20)));
        assert!(st.items.is_empty());
        assert!(st.next_expiry().is_none());

        // Explicit `keep` stays persistent.
        let d3 = parse_draw_line("answer \"Pinned note\" keep").unwrap();
        assert!(st.apply_directive_at(d3, t0));
        assert!(st.next_expiry().is_none());
        assert!(!st.prune_expired(t0 + Duration::from_secs(60)));
        assert_eq!(st.items.len(), 1);
    }
}
