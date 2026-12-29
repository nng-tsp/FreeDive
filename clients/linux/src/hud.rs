//! Persistent top-center Wayland HUD (`zwlr_layer_shell_v1` + `wl_shm`) with
//! lyrics-style vertical slide and fade transitions for heard commands and live
//! actions, plus a compact clickable action menu (Stop, PTT, Save shot, Quit).
//!
//! Zero exclusive zone (`exclusive_zone = 0`) and non-focusable
//! (`keyboard_interactivity = 0`) so Niri never tiles it or steals focus.
//! `"freedive-cursor"` keeps an empty click-through `wl_region`, while
//! `"freedive-hud"` restricts its input region strictly to the visible pill
//! (`520×58` closed, `520×104` open) so everything outside stays click-through.
//!
//! Layer-shell namespace: `"freedive-hud"` (for Niri's
//! `layer-rule { match namespace="^freedive-hud$"; block-out-from "screen-capture"; }`).

use std::time::Duration;

pub const HUD_NAMESPACE: &str = "freedive-hud";
pub const CURSOR_NAMESPACE: &str = "freedive-cursor";

pub const HUD_WIDTH: u32 = 520;
pub const HUD_HEIGHT: u32 = 58;
pub const HUD_MENU_HEIGHT: u32 = 104;
pub const CURSOR_SIZE: u32 = 64;
pub const CURSOR_HOTSPOT_X: i32 = 18;
pub const CURSOR_HOTSPOT_Y: i32 = 15;

const MENU_STRIP_X: i32 = 43;
const MENU_STRIP_Y: i32 = 62;
const MENU_STRIP_W: i32 = 434;
const MENU_STRIP_H: i32 = 38;

const ANCHOR_TOP_BIT: u32 = 1;
const ANCHOR_BOTTOM_BIT: u32 = 2;
const ANCHOR_LEFT_BIT: u32 = 4;
const ANCHOR_RIGHT_BIT: u32 = 8;

/// Screen edge/corner anchor for the movable `freedive-hud` layer surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HudAnchor {
    #[default]
    TopCenter,
    TopLeft,
    TopRight,
    BottomCenter,
    BottomLeft,
    BottomRight,
}

impl HudAnchor {
    pub fn parse(raw: &str) -> Option<Self> {
        let norm = raw.trim().to_ascii_lowercase().replace(['_', ' '], "-");
        match norm.as_str() {
            "top-center" | "top" | "tc" => Some(Self::TopCenter),
            "top-left" | "tl" => Some(Self::TopLeft),
            "top-right" | "tr" => Some(Self::TopRight),
            "bottom-center" | "bottom" | "bc" => Some(Self::BottomCenter),
            "bottom-left" | "bl" => Some(Self::BottomLeft),
            "bottom-right" | "br" => Some(Self::BottomRight),
            _ => None,
        }
    }

    pub fn from_env() -> Self {
        std::env::var("FREEDIVE_HUD_POS")
            .ok()
            .and_then(|v| Self::parse(&v))
            .unwrap_or_default()
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopCenter => "top-center",
            Self::TopLeft => "top-left",
            Self::TopRight => "top-right",
            Self::BottomCenter => "bottom-center",
            Self::BottomLeft => "bottom-left",
            Self::BottomRight => "bottom-right",
        }
    }

    /// Returns `(layer_anchor_bits, margin_top, margin_right, margin_bottom, margin_left)`.
    pub fn layer_anchor_and_margin(self) -> (u32, i32, i32, i32, i32) {
        match self {
            Self::TopCenter => (ANCHOR_TOP_BIT, 10, 0, 0, 0),
            Self::TopLeft => (ANCHOR_TOP_BIT | ANCHOR_LEFT_BIT, 10, 0, 0, 12),
            Self::TopRight => (ANCHOR_TOP_BIT | ANCHOR_RIGHT_BIT, 10, 12, 0, 0),
            Self::BottomCenter => (ANCHOR_BOTTOM_BIT, 0, 0, 12, 0),
            Self::BottomLeft => (ANCHOR_BOTTOM_BIT | ANCHOR_LEFT_BIT, 0, 0, 12, 12),
            Self::BottomRight => (ANCHOR_BOTTOM_BIT | ANCHOR_RIGHT_BIT, 0, 12, 12, 0),
        }
    }

    /// Compute `(x, y)` screen origin for an X11/XWayland floating HUD window.
    pub fn x11_origin(self, screen_w: u32, screen_h: u32, win_w: u32, win_h: u32) -> (i16, i16) {
        let x = match self {
            Self::TopCenter | Self::BottomCenter => screen_w.saturating_sub(win_w) / 2,
            Self::TopLeft | Self::BottomLeft => 12,
            Self::TopRight | Self::BottomRight => screen_w.saturating_sub(win_w.saturating_add(12)),
        };
        let y = match self {
            Self::TopCenter | Self::TopLeft | Self::TopRight => 10,
            Self::BottomCenter | Self::BottomLeft | Self::BottomRight => {
                screen_h.saturating_sub(win_h.saturating_add(12))
            }
        };
        (x.min(i16::MAX as u32) as i16, y.min(i16::MAX as u32) as i16)
    }
}

/// Action emitted when the user clicks the HUD pill or its dropdown menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudAction {
    StopTask,
    TogglePtt,
    SaveScreenshot,
    Quit,
}

/// Geometry of the 4 clickable menu buttons `(x, y, w, h, action)`.
pub fn menu_buttons() -> [(i32, i32, i32, i32, HudAction); 4] {
    [
        (53, 66, 86, 30, HudAction::StopTask),
        (147, 66, 96, 30, HudAction::TogglePtt),
        (251, 66, 122, 30, HudAction::SaveScreenshot),
        (381, 66, 86, 30, HudAction::Quit),
    ]
}

/// Hit-test a surface-local pointer position against the open action menu buttons.
pub fn menu_button_at(x: f32, y: f32) -> Option<(usize, HudAction)> {
    for (idx, (bx, by, bw, bh, action)) in menu_buttons().into_iter().enumerate() {
        if x >= bx as f32 && x < (bx + bw) as f32 && y >= by as f32 && y < (by + bh) as f32 {
            return Some((idx, action));
        }
    }
    None
}

/// How long a finished action or error stays highlighted before transitioning back to `Listening`.
pub const HOLD_DURATION: Duration = Duration::from_millis(2500);

/// Duration of each lyrics-style slide + fade transition.
pub const TRANSITION_DURATION: Duration = Duration::from_millis(240);

/// Frame interval during active lyrics transitions (~30 fps).
pub const FRAME_INTERVAL: Duration = Duration::from_millis(33);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudState {
    Listening,
    Thinking,
    Working,
    Error,
}

impl HudState {
    /// `(r, g, b)` accent color for the status dot and subtle border (Twilight palette).
    pub fn accent(self) -> (u8, u8, u8) {
        match self {
            HudState::Listening => (0x6F, 0xD6, 0xA8), // #6FD6A8 mint
            HudState::Thinking => (0x4B, 0x9E, 0xC8),  // #4B9EC8 soft sky
            HudState::Working => (0x68, 0xC7, 0xF0),   // #68C7F0 primary sky
            HudState::Error => (0xE8, 0x8B, 0x8B),     // #E88B8B soft red
        }
    }

    pub fn default_action(self) -> &'static str {
        match self {
            HudState::Listening => "Listening",
            HudState::Thinking => "Thinking…",
            HudState::Working => "Working…",
            HudState::Error => "Something went wrong",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HudContent {
    pub state: HudState,
    /// Clean transcribed utterance shown on line 1.
    pub heard: Option<String>,
    /// Plain-English description of what FreeDive will do / is doing / said.
    pub action: Option<String>,
}

impl HudContent {
    pub fn listening() -> Self {
        Self {
            state: HudState::Listening,
            heard: None,
            action: None,
        }
    }

    pub fn expanded(state: HudState, heard: Option<String>, action: Option<String>) -> Self {
        Self { state, heard, action }
    }

    /// Resolve display lines `(line1_heard, line2_action)` for the persistent bar.
    pub fn resolved_lines(&self, fallback_heard: Option<&str>) -> (String, String) {
        let heard_src = self
            .heard
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| fallback_heard.filter(|s| !s.trim().is_empty()));
        let line1 = match heard_src {
            Some(t) => format!("\"{}\"", truncate_ellipsis(t, 42)),
            None => "FreeDive".into(),
        };
        let line2 = match self.action.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(a) => truncate_ellipsis(a, 44),
            None => self.state.default_action().into(),
        };
        (line1, line2)
    }
}

/// Truncate text to at most `max_chars` characters, appending `…` if cut.
pub fn truncate_ellipsis(text: &str, max_chars: usize) -> String {
    let cleaned: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if max_chars == 0 {
        return String::new();
    }
    let count = cleaned.chars().count();
    if count <= max_chars {
        return cleaned;
    }
    if max_chars <= 1 {
        return "…".into();
    }
    let mut out: String = cleaned.chars().take(max_chars - 1).collect();
    while out.ends_with(' ') {
        out.pop();
    }
    out.push('…');
    out
}

/// Convert a wire command line (e.g., `press cmd+2`, `type "google.com"`) into
/// a short plain-English description for line 2 of the HUD bar.
pub fn human_action_label(line: &str) -> String {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return "Working…".into();
    }
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let verb = parts.next().unwrap_or_default().to_ascii_lowercase();
    let rest = parts.next().unwrap_or_default().trim();

    match verb.as_str() {
        "press" => {
            let norm = rest.to_ascii_lowercase();
            let tokens: Vec<&str> = norm.split('+').map(str::trim).filter(|s| !s.is_empty()).collect();
            let has_mod = tokens
                .iter()
                .any(|t| matches!(*t, "cmd" | "super" | "mod" | "win" | "meta"));
            let has_ctrl = tokens.iter().any(|t| matches!(*t, "ctrl" | "control"));
            let has_shift = tokens.contains(&"shift");
            let has_alt = tokens.iter().any(|t| matches!(*t, "alt" | "option"));
            let main = tokens
                .iter()
                .copied()
                .find(|t| {
                    !matches!(
                        *t,
                        "cmd" | "super" | "mod" | "win" | "meta" | "ctrl" | "control" | "shift" | "alt" | "option"
                    )
                })
                .unwrap_or("");

            if has_mod && !has_ctrl && !has_shift && !has_alt {
                if let Ok(n) = main.parse::<u8>()
                    && (1..=9).contains(&n)
                {
                    return format!("Switching to workspace {n}");
                }
                return match main {
                    "o" => "Toggling overview".into(),
                    "q" => "Closing window".into(),
                    "f" => "Maximizing column".into(),
                    "t" => "Toggling floating".into(),
                    "c" => "Centering column".into(),
                    "pagedown" => "Next workspace".into(),
                    "pageup" => "Previous workspace".into(),
                    "left" => "Focusing left".into(),
                    "right" => "Focusing right".into(),
                    "up" => "Focusing up".into(),
                    "down" => "Focusing down".into(),
                    _ => format!("Pressing {}", format_chord(rest)),
                };
            }
            if has_mod
                && has_ctrl
                && !has_shift
                && !has_alt
                && let Ok(n) = main.parse::<u8>()
                && (1..=9).contains(&n)
            {
                return format!("Moving column to workspace {n}");
            }
            if has_mod
                && has_shift
                && !has_ctrl
                && !has_alt
                && let Ok(n) = main.parse::<u8>()
                && (1..=9).contains(&n)
            {
                return format!("Moving window to workspace {n}");
            }
            if has_mod && has_shift && main == "f" {
                return "Toggling fullscreen".into();
            }
            if has_ctrl && !has_mod && !has_alt {
                return match (has_shift, main) {
                    (false, "w") => "Closing tab".into(),
                    (false, "t") => "Opening new tab".into(),
                    (true, "t") => "Reopening closed tab".into(),
                    (false, "tab") => "Next tab".into(),
                    (true, "tab") => "Previous tab".into(),
                    (false, "r") => "Reloading page".into(),
                    (false, "l") => "Focusing address bar".into(),
                    (false, "f") => "Opening find bar".into(),
                    (false, "c") => "Copying".into(),
                    (false, "v") => "Pasting".into(),
                    (false, "z") => "Undoing".into(),
                    _ => format!("Pressing {}", format_chord(rest)),
                };
            }
            if has_alt && !has_mod && !has_ctrl {
                return match main {
                    "left" => "Going back".into(),
                    "right" => "Going forward".into(),
                    _ => format!("Pressing {}", format_chord(rest)),
                };
            }
            format!("Pressing {}", format_chord(rest))
        }
        "type" => {
            let unquoted = unquote(rest);
            format!("Typing \"{}\"", truncate_ellipsis(&unquoted, 26))
        }
        "open" => {
            let unquoted = unquote(rest);
            if unquoted.eq_ignore_ascii_case("screenshot") {
                "Taking screenshot".into()
            } else if unquoted.starts_with("http://") || unquoted.starts_with("https://") {
                let host = unquoted
                    .split("://")
                    .nth(1)
                    .unwrap_or(&unquoted)
                    .split('/')
                    .next()
                    .unwrap_or(&unquoted);
                format!("Opening {}", truncate_ellipsis(host, 28))
            } else {
                format!("Opening {}", title_case_first(&unquoted))
            }
        }
        "click" => {
            if rest.contains("right") {
                "Right-clicking on screen".into()
            } else {
                "Clicking on screen".into()
            }
        }
        "double" => "Double-clicking on screen".into(),
        "scroll" => {
            let last = rest.split_whitespace().last().unwrap_or("0");
            if let Ok(dy) = last.parse::<i32>() {
                if dy < 0 {
                    "Scrolling up".into()
                } else {
                    "Scrolling down".into()
                }
            } else {
                "Scrolling".into()
            }
        }
        _ => truncate_ellipsis(trimmed, 38),
    }
}

fn format_chord(raw: &str) -> String {
    raw.split('+')
        .map(|tok| match tok.trim().to_ascii_lowercase().as_str() {
            "control" | "ctrl" => "Ctrl".into(),
            "cmd" | "super" | "mod" | "win" | "meta" => "Super".into(),
            "shift" => "Shift".into(),
            "alt" | "option" => "Alt".into(),
            "return" | "enter" => "Enter".into(),
            "escape" | "esc" => "Esc".into(),
            "backspace" => "Backspace".into(),
            "pageup" => "PageUp".into(),
            "pagedown" => "PageDown".into(),
            "tab" => "Tab".into(),
            "space" => "Space".into(),
            other if other.len() == 1 => other.to_ascii_uppercase(),
            other => title_case_first(other),
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn unquote(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\''))) {
        t[1..t.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\")
    } else {
        t.to_string()
    }
}

fn title_case_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

/// One animated lyrics line (`prev` slides up & fades out while `curr` slides up & fades in).
#[derive(Debug, Clone, PartialEq)]
pub struct LyricLine {
    pub prev: Option<String>,
    pub curr: String,
    /// `0.0..=1.0` transition progress (`1.0` = settled).
    pub progress: f32,
}

impl LyricLine {
    pub fn settled(text: String) -> Self {
        Self {
            prev: None,
            curr: text,
            progress: 1.0,
        }
    }

    pub fn transition_to(&mut self, next: String) -> bool {
        if self.curr == next {
            return false;
        }
        self.prev = Some(std::mem::replace(&mut self.curr, next));
        self.progress = 0.0;
        true
    }
}

/// Cubic ease-out for smooth lyrics-style motion.
fn ease_out_cubic(t: f32) -> f32 {
    let c = t.clamp(0.0, 1.0);
    1.0 - (1.0 - c).powi(3)
}

/// Premultiplied ARGB8888 pixel (little-endian: `[B, G, R, A]`).
fn argb_premul(r: u8, g: u8, b: u8, a: u8) -> [u8; 4] {
    let af = a as u16;
    let pr = ((r as u16 * af + 127) / 255) as u8;
    let pg = ((g as u16 * af + 127) / 255) as u8;
    let pb = ((b as u16 * af + 127) / 255) as u8;
    [pb, pg, pr, a]
}

/// Source-over blend of premultiplied ARGB8888 pixel `src` onto `dst`.
fn blend_over(dst: &mut [u8], src: [u8; 4]) {
    let sa = src[3] as u16;
    if sa == 0 {
        return;
    }
    if sa == 255 {
        dst.copy_from_slice(&src);
        return;
    }
    let inv = 255 - sa;
    for c in 0..4 {
        let out = src[c] as u16 + ((dst[c] as u16 * inv + 127) / 255);
        dst[c] = out.min(255) as u8;
    }
}

fn draw_rounded_rect_at(
    buf: &mut [u8],
    buf_size: (i32, i32),
    rect: (i32, i32, i32, i32),
    radius: f64,
    bg: [u8; 4],
    border: [u8; 4],
) {
    let (bw, bh) = buf_size;
    let (ox, oy, w, h) = rect;
    let rx0 = radius;
    let rx1 = w as f64 - radius;
    let ry0 = radius;
    let ry1 = h as f64 - radius;
    let y0 = oy.max(0);
    let y1 = (oy + h).min(bh);
    let x0 = ox.max(0);
    let x1 = (ox + w).min(bw);
    for y in y0..y1 {
        let fy = (y - oy) as f64 + 0.5;
        let dy = if fy < ry0 {
            ry0 - fy
        } else if fy > ry1 {
            fy - ry1
        } else {
            0.0
        };
        for x in x0..x1 {
            let fx = (x - ox) as f64 + 0.5;
            let dx = if fx < rx0 {
                rx0 - fx
            } else if fx > rx1 {
                fx - rx1
            } else {
                0.0
            };
            let dist = (dx * dx + dy * dy).sqrt();
            let i = ((y * bw + x) * 4) as usize;
            if dist <= radius - 1.5 {
                blend_over(&mut buf[i..i + 4], bg);
            } else if dist <= radius {
                blend_over(&mut buf[i..i + 4], border);
            }
        }
    }
}

fn draw_rounded_rect(buf: &mut [u8], size: (i32, i32), radius: f64, bg: [u8; 4], border: [u8; 4]) {
    draw_rounded_rect_at(buf, size, (0, 0, size.0, size.1), radius, bg, border);
}

fn draw_text_centered(
    buf: &mut [u8],
    size: (i32, i32),
    rect: (i32, i32, i32, i32),
    font_px: f32,
    text: &str,
    px: [u8; 4],
) {
    if px[3] == 0 {
        return;
    }
    let (w, h) = size;
    let (rx, ry, rw, rh) = rect;
    use ab_glyph::{Font, FontRef, ScaleFont, point};
    static FONT: std::sync::OnceLock<Option<FontRef<'static>>> = std::sync::OnceLock::new();
    let Some(font) = FONT.get_or_init(|| FontRef::try_from_slice(epaint_default_fonts::UBUNTU_LIGHT).ok()) else {
        return;
    };
    let scaled = font.as_scaled(font_px);
    let total_w: f32 = text
        .chars()
        .map(|ch| scaled.h_advance(scaled.scaled_glyph(ch).id))
        .sum();
    let mut x = rx as f32 + ((rw as f32 - total_w) * 0.5).max(4.0);
    let baseline = ry as f32 + (rh as f32 + scaled.ascent() + scaled.descent()) * 0.5;
    for ch in text.chars() {
        let mut glyph = scaled.scaled_glyph(ch);
        glyph.position = point(x, baseline);
        x += scaled.h_advance(glyph.id);
        if x > (rx + rw - 2) as f32 {
            break;
        }
        if let Some(outline) = font.outline_glyph(glyph) {
            let origin = outline.px_bounds().min;
            outline.draw(|column, row, coverage| {
                let gx = origin.x as i32 + column as i32;
                let gy = origin.y as i32 + row as i32;
                if (0..w).contains(&gx) && (0..h).contains(&gy) {
                    let i = ((gy * w + gx) * 4) as usize;
                    blend_over(&mut buf[i..i + 4], px.map(|v| (v as f32 * coverage).round() as u8));
                }
            });
        }
    }
}

fn draw_dot(buf: &mut [u8], size: (i32, i32), center: (f64, f64), rgb: (u8, u8, u8)) {
    let (w, h) = size;
    let (cx, cy) = center;
    let (ar, ag, ab) = rgb;
    let dot_px = argb_premul(ar, ag, ab, 255);
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let pulse = START.get_or_init(std::time::Instant::now).elapsed().as_secs_f32();
    let halo_px = argb_premul(ar, ag, ab, (58.0 + 30.0 * (pulse * 3.0).sin()) as u8);
    let y0 = (cy - 9.0).max(0.0) as i32;
    let y1 = (cy + 9.0).min(h as f64) as i32;
    let x0 = (cx - 9.0).max(0.0) as i32;
    let x1 = (cx + 9.0).min(w as f64) as i32;
    for y in y0..y1 {
        for x in x0..x1 {
            let d = ((x as f64 + 0.5 - cx).powi(2) + (y as f64 + 0.5 - cy).powi(2)).sqrt();
            let i = ((y * w + x) * 4) as usize;
            if d <= 5.0 {
                blend_over(&mut buf[i..i + 4], dot_px);
            } else if d <= 8.0 {
                blend_over(&mut buf[i..i + 4], halo_px);
            }
        }
    }
}

fn draw_text_clipped(
    buf: &mut [u8],
    size: (i32, i32),
    origin: (i32, i32),
    clip_y: (i32, i32),
    text: &str,
    px: [u8; 4],
) {
    if px[3] == 0 {
        return;
    }
    let (w, h) = size;
    let (start_x, start_y) = origin;
    let (min_y, max_y) = (clip_y.0.max(0), clip_y.1.min(h));
    use ab_glyph::{Font, FontRef, ScaleFont, point};
    static FONT: std::sync::OnceLock<Option<FontRef<'static>>> = std::sync::OnceLock::new();
    let Some(font) = FONT.get_or_init(|| FontRef::try_from_slice(epaint_default_fonts::UBUNTU_LIGHT).ok()) else {
        return;
    };
    let scaled = font.as_scaled(18.0);
    let mut x = start_x as f32;
    for ch in text.chars() {
        let mut glyph = scaled.scaled_glyph(ch);
        glyph.position = point(x, start_y as f32 + scaled.ascent());
        x += scaled.h_advance(glyph.id);
        if x > (w - 14) as f32 {
            break;
        }
        if let Some(outline) = font.outline_glyph(glyph) {
            let origin = outline.px_bounds().min;
            outline.draw(|column, row, coverage| {
                let x = origin.x as i32 + column as i32;
                let y = origin.y as i32 + row as i32;
                if (0..w).contains(&x) && (min_y..max_y).contains(&y) {
                    let i = ((y * w + x) * 4) as usize;
                    blend_over(&mut buf[i..i + 4], px.map(|v| (v as f32 * coverage).round() as u8));
                }
            });
        }
    }
}

fn draw_lyric_line(
    buf: &mut [u8],
    size: (i32, i32),
    base_y: i32,
    clip_y: (i32, i32),
    line: &LyricLine,
    rgb: (u8, u8, u8),
) {
    let e = ease_out_cubic(line.progress);
    let travel = 12.0f32;
    if let Some(prev) = &line.prev
        && e < 0.999
    {
        let out_alpha = ((1.0 - e) * 255.0).round() as u8;
        let out_y = base_y - (e * travel).round() as i32;
        draw_text_clipped(
            buf,
            size,
            (42, out_y),
            clip_y,
            prev,
            argb_premul(rgb.0, rgb.1, rgb.2, out_alpha),
        );
    }
    let in_alpha = (e * 255.0).round() as u8;
    let in_y = base_y + ((1.0 - e) * travel).round() as i32;
    draw_text_clipped(
        buf,
        size,
        (42, in_y),
        clip_y,
        &line.curr,
        argb_premul(rgb.0, rgb.1, rgb.2, in_alpha),
    );
}

/// Render one frame of the persistent `520x58` lyrics-style HUD bar.
pub fn render_lyrics_frame(state: HudState, line1: &LyricLine, line2: &LyricLine) -> Vec<u8> {
    let w = HUD_WIDTH as i32;
    let h = HUD_HEIGHT as i32;
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let (ar, ag, ab) = state.accent();
    // Twilight charcoal glass pill (#16202EE6 fill, #233348 border)
    let bg = argb_premul(0x16, 0x20, 0x2E, 0xE6);
    let border = match state {
        HudState::Error => argb_premul(ar, ag, ab, 215),
        _ => argb_premul(0x23, 0x33, 0x48, 230),
    };

    draw_rounded_rect(&mut buf, (w, h), 15.0, bg, border);
    // Subtle primary-sky corner accent dots on the right end of the bar
    for (dx, dy) in [(w - 16, 16), (w - 24, 24), (w - 16, 32), (w - 16, 40)] {
        if dx >= 0 && dx < w && dy >= 0 && dy < h {
            let i = ((dy * w + dx) * 4) as usize;
            blend_over(&mut buf[i..i + 4], argb_premul(0x68, 0xC7, 0xF0, 110));
        }
    }
    draw_dot(&mut buf, (w, h), (22.0, (h / 2) as f64), (ar, ag, ab));

    // Line 1: heard utterance (bright sky-white when active, soft slate when idle).
    let line1_rgb = match state {
        HudState::Listening => (182, 198, 216),
        _ => (234, 244, 252),
    };
    // Line 2: live action / status in Twilight semantic accents.
    let line2_rgb = match state {
        HudState::Listening => (0x6F, 0xD6, 0xA8),
        HudState::Thinking => (0x4B, 0x9E, 0xC8),
        HudState::Working => (0x68, 0xC7, 0xF0),
        HudState::Error => (0xE8, 0x8B, 0x8B),
    };

    draw_lyric_line(&mut buf, (w, h), 9, (4, 30), line1, line1_rgb);
    draw_lyric_line(&mut buf, (w, h), 31, (28, 54), line2, line2_rgb);
    buf
}

/// Render one `520×104` HUD frame containing the persistent top pill and, when
/// `menu_open` is true, the sleek 4-button action strip underneath.
/// Bottom rows stay fully transparent when `menu_open` is false.
pub fn render_hud_frame(
    state: HudState,
    line1: &LyricLine,
    line2: &LyricLine,
    menu_open: bool,
    hover_btn: Option<usize>,
    is_recording: bool,
) -> Vec<u8> {
    let w = HUD_WIDTH as i32;
    let h = HUD_MENU_HEIGHT as i32;
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let pill = render_lyrics_frame(state, line1, line2);
    buf[..pill.len()].copy_from_slice(&pill);

    if !menu_open {
        return buf;
    }

    draw_rounded_rect_at(
        &mut buf,
        (w, h),
        (MENU_STRIP_X, MENU_STRIP_Y, MENU_STRIP_W, MENU_STRIP_H),
        12.0,
        argb_premul(0x10, 0x17, 0x22, 0xE6),
        argb_premul(0x23, 0x33, 0x48, 220),
    );

    let ptt_label = if is_recording { "Finish" } else { "PTT" };
    let labels = ["Stop", ptt_label, "Save shot", "Quit"];
    let accents: [(u8, u8, u8); 4] = [
        (0xE8, 0x8B, 0x8B), // Stop — soft red
        (0x68, 0xC7, 0xF0), // PTT / Finish — primary sky
        (0x6F, 0xD6, 0xA8), // Save shot — mint
        (0xE8, 0x8B, 0x8B), // Quit — soft red
    ];
    for (idx, (bx, by, bw, bh, _)) in menu_buttons().into_iter().enumerate() {
        let hovered = hover_btn == Some(idx);
        let (ar, ag, ab) = accents[idx];
        let bg = if hovered {
            argb_premul(ar, ag, ab, 92)
        } else {
            argb_premul(ar / 3, ag / 3, ab / 3, 150)
        };
        let border = if hovered {
            argb_premul(ar, ag, ab, 235)
        } else {
            argb_premul(ar, ag, ab, 130)
        };
        let text_px = if hovered {
            argb_premul(255, 255, 255, 255)
        } else {
            argb_premul(226, 232, 240, 245)
        };
        draw_rounded_rect_at(&mut buf, (w, h), (bx, by, bw, bh), 8.0, bg, border);
        draw_text_centered(&mut buf, (w, h), (bx, by, bw, bh), 15.0, labels[idx], text_px);
    }

    buf
}

/// Default embedded 64x64 RGBA artwork for the Lunar Moon dual cursor.
const CURSOR_TEX_64: &[u8] = include_bytes!("../../../assets/theme/raw/cursor_64.rgba");

fn active_cursor_bytes() -> Vec<u8> {
    let expected = (CURSOR_SIZE * CURSOR_SIZE * 4) as usize;
    let path = std::env::var_os("FREEDIVE_CURSOR_PATH")
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(std::path::PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
                .map(|p| p.join("freedive/active_cursor_64.rgba"))
        });
    if let Some(p) = path
        && let Ok(bytes) = std::fs::read(p)
        && bytes.len() == expected
    {
        return bytes;
    }
    CURSOR_TEX_64.to_vec()
}

/// Render the persistent 64x64 dual-cursor sprite (tip hotspot at
/// `(CURSOR_HOTSPOT_X, CURSOR_HOTSPOT_Y)`) into `pixels`, optionally with an
/// expanding sky-cyan click ring underneath.
pub fn render_cursor_frame_into(pixels: &mut [u8], click_frame: Option<u8>) {
    let sprite = active_cursor_bytes();
    let size = CURSOR_SIZE as i32;
    let expected = (size * size * 4) as usize;
    if pixels.len() != expected || sprite.len() != expected {
        return;
    }
    pixels.fill(0);

    // Optional click ripple drawn beneath the arrow so the tip stays crisp.
    if let Some(frame) = click_frame {
        let ring_r = 4.0 + frame as f32 * 1.0;
        let alpha = 240u8.saturating_sub(frame.saturating_mul(20));
        let hx = CURSOR_HOTSPOT_X as f32 + 0.5;
        let hy = CURSOR_HOTSPOT_Y as f32 + 0.5;
        for row in 0..size {
            let dy = row as f32 + 0.5 - hy;
            for col in 0..size {
                let dx = col as f32 + 0.5 - hx;
                let r = (dx * dx + dy * dy).sqrt();
                let ring_dist = (r - ring_r).abs();
                if ring_dist >= 2.6 {
                    continue;
                }
                let i = ((row * size + col) * 4) as usize;
                let shadow_cov = (1.0 - (ring_dist - 1.1).max(0.0) / 1.5).clamp(0.0, 1.0);
                let sa = ((alpha as f32 * 0.45) * shadow_cov).round() as u8;
                if sa > 0 {
                    blend_over(&mut pixels[i..i + 4], argb_premul(8, 16, 26, sa));
                }
                if ring_dist < 1.8 {
                    let cov = (1.0 - (ring_dist - 0.6).max(0.0) / 1.2).clamp(0.0, 1.0);
                    let ra = (alpha as f32 * cov).round() as u8;
                    if ra > 0 {
                        blend_over(&mut pixels[i..i + 4], argb_premul(90, 226, 255, ra));
                    }
                }
            }
        }
    }

    for (src, dst) in sprite.chunks_exact(4).zip(pixels.chunks_exact_mut(4)) {
        let px = argb_premul(src[0], src[1], src[2], src[3]);
        blend_over(dst, px);
    }
}

/// Render one `64x64` frame of the persistent sky-lotus dual-cursor arrow.
pub fn render_cursor_frame(click_frame: Option<u8>) -> Vec<u8> {
    let mut pixels = vec![0u8; (CURSOR_SIZE * CURSOR_SIZE * 4) as usize];
    render_cursor_frame_into(&mut pixels, click_frame);
    pixels
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::fd::FromRawFd;
    use std::os::unix::io::AsRawFd;
    use std::os::unix::net::UnixStream;
    use std::sync::mpsc::{self, RecvTimeoutError, Sender};
    use std::time::{Duration, Instant};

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
    const WL_REGION_ADD: u16 = 1;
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

    const WL_SEAT_GET_POINTER: u16 = 0;
    const WL_SEAT_EVENT_CAPABILITIES: u16 = 0;
    const WL_SEAT_CAPABILITY_POINTER: u32 = 1;
    const WL_POINTER_RELEASE: u16 = 3;
    const WL_POINTER_EVENT_ENTER: u16 = 0;
    const WL_POINTER_EVENT_LEAVE: u16 = 1;
    const WL_POINTER_EVENT_MOTION: u16 = 2;
    const WL_POINTER_EVENT_BUTTON: u16 = 3;
    const BTN_LEFT: u32 = 272;
    const WL_POINTER_BUTTON_STATE_PRESSED: u32 = 1;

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
    const ANCHOR_TOP: u32 = 1;

    const IDLE_TICK_INTERVAL: Duration = Duration::from_millis(500);
    const POINTER_POLL_INTERVAL: Duration = Duration::from_millis(25);
    const MAX_RECONNECT_ATTEMPTS: u32 = 5;

    fn fixed_to_f32(v: i32) -> f32 {
        v as f32 / 256.0
    }

    #[derive(Debug, Clone, Copy)]
    enum HudPointerEvent {
        Motion(f32, f32),
        Leave,
        LeftClick(f32, f32),
    }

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
            return Err(format!("hud: sendmsg failed: {}", std::io::Error::last_os_error()));
        }
        if n as usize != data.len() {
            return Err(format!("hud: short sendmsg ({n}/{})", data.len()));
        }
        Ok(())
    }

    struct HudConn {
        stream: UnixStream,
        read_buf: Vec<u8>,
        next_id: u32,
        shm_file: std::fs::File,
        comp_id: u32,
        surface_id: u32,
        layer_id: u32,
        seat_id: u32,
        seat_ver: u32,
        pointer_id: u32,
        pointer_pos: (f32, f32),
        pending_pointer: Vec<HudPointerEvent>,
        buffers: [u32; 2],
        busy: [bool; 2],
        width: u32,
        height: u32,
        input_height: u32,
        slot_bytes: usize,
        namespace: &'static str,
        anchor: HudAnchor,
        target: Option<cursor::Target>,
    }

    impl HudConn {
        fn connect(
            initial_pixels: &[u8],
            width: u32,
            height: u32,
            namespace: &'static str,
            target: Option<cursor::Target>,
        ) -> Result<Self, String> {
            let slot_bytes = (width as usize)
                .checked_mul(height as usize)
                .and_then(|n| n.checked_mul(4))
                .ok_or("hud: buffer size overflow")?;
            if initial_pixels.len() != slot_bytes {
                return Err("hud: initial buffer size mismatch".into());
            }
            let path = socket_path(
                std::env::var("WAYLAND_DISPLAY").ok().as_deref(),
                std::env::var("XDG_RUNTIME_DIR").ok().as_deref(),
            )?;
            let stream = UnixStream::connect(&path).map_err(|e| format!("hud: connect {path}: {e}"))?;
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .map_err(|e| format!("hud: set read timeout: {e}"))?;

            let fd = unsafe { memfd_create(c"freedive-hud".as_ptr(), MFD_CLOEXEC) };
            if fd < 0 {
                return Err(format!("hud: memfd_create: {}", std::io::Error::last_os_error()));
            }
            let mut shm_file = unsafe { std::fs::File::from_raw_fd(fd) };
            shm_file
                .set_len((slot_bytes * 2) as u64)
                .map_err(|e| format!("hud: resize shm: {e}"))?;
            shm_file
                .write_all(initial_pixels)
                .map_err(|e| format!("hud: write shm: {e}"))?;
            shm_file
                .seek(SeekFrom::Start(0))
                .map_err(|e| format!("hud: rewind shm: {e}"))?;

            let input_height = if target.is_some() { 0 } else { HUD_HEIGHT };
            let mut conn = Self {
                stream,
                read_buf: Vec::new(),
                next_id: 2,
                shm_file,
                comp_id: 0,
                surface_id: 0,
                layer_id: 0,
                seat_id: 0,
                seat_ver: 0,
                pointer_id: 0,
                pointer_pos: (0.0, 0.0),
                pending_pointer: Vec::new(),
                buffers: [0, 0],
                busy: [false, false],
                width,
                height,
                input_height,
                slot_bytes,
                namespace,
                anchor: HudAnchor::from_env(),
                target,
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
                .map_err(|e| format!("hud: write failed: {e}"))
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
                    .map_err(|e| format!("hud: read failed: {e}"))?;
                if n == 0 {
                    return Err("hud: compositor closed connection".into());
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
                return Err(format!("hud: protocol error on {obj} (code {code}): {text}"));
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
                    return Err("layer closed".into());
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
                return Ok(false);
            }
            if msg.object_id == self.seat_id && self.seat_id != 0 && msg.opcode == WL_SEAT_EVENT_CAPABILITIES {
                if let Some(caps) = PayloadReader::new(&msg.payload).u32() {
                    let has_ptr = (caps & WL_SEAT_CAPABILITY_POINTER) != 0;
                    if has_ptr && self.pointer_id == 0 {
                        let ptr_id = self.alloc_id();
                        self.send(&MsgBuilder::new(self.seat_id, WL_SEAT_GET_POINTER).u32(ptr_id).encode())?;
                        self.pointer_id = ptr_id;
                    } else if !has_ptr && self.pointer_id != 0 {
                        if self.seat_ver >= 3 {
                            let _ = self.send(&MsgBuilder::new(self.pointer_id, WL_POINTER_RELEASE).encode());
                        }
                        self.pointer_id = 0;
                        self.pending_pointer.push(HudPointerEvent::Leave);
                    }
                }
                return Ok(true);
            }
            if msg.object_id == self.pointer_id && self.pointer_id != 0 {
                let mut r = PayloadReader::new(&msg.payload);
                match msg.opcode {
                    WL_POINTER_EVENT_ENTER => {
                        let _serial = r.u32();
                        let _surface = r.u32();
                        if let (Some(fx), Some(fy)) = (r.i32(), r.i32()) {
                            let pos = (fixed_to_f32(fx), fixed_to_f32(fy));
                            self.pointer_pos = pos;
                            self.pending_pointer.push(HudPointerEvent::Motion(pos.0, pos.1));
                        }
                    }
                    WL_POINTER_EVENT_LEAVE => {
                        self.pending_pointer.push(HudPointerEvent::Leave);
                    }
                    WL_POINTER_EVENT_MOTION => {
                        let _time = r.u32();
                        if let (Some(fx), Some(fy)) = (r.i32(), r.i32()) {
                            let pos = (fixed_to_f32(fx), fixed_to_f32(fy));
                            self.pointer_pos = pos;
                            self.pending_pointer.push(HudPointerEvent::Motion(pos.0, pos.1));
                        }
                    }
                    WL_POINTER_EVENT_BUTTON => {
                        let _serial = r.u32();
                        let _time = r.u32();
                        if let (Some(button), Some(state)) = (r.u32(), r.u32())
                            && button == BTN_LEFT
                            && state == WL_POINTER_BUTTON_STATE_PRESSED
                        {
                            self.pending_pointer
                                .push(HudPointerEvent::LeftClick(self.pointer_pos.0, self.pointer_pos.1));
                        }
                    }
                    _ => {}
                }
                return Ok(true);
            }
            Ok(false)
        }

        fn drain_pointer_events(&mut self) -> Result<Vec<HudPointerEvent>, String> {
            let mut chunk = [0u8; 4096];
            self.stream
                .set_nonblocking(true)
                .map_err(|e| format!("hud: set_nonblocking(true): {e}"))?;
            let read_res = loop {
                match self.stream.read(&mut chunk) {
                    Ok(0) => break Err("hud: compositor closed connection".into()),
                    Ok(n) => self.read_buf.extend_from_slice(&chunk[..n]),
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break Ok(()),
                    Err(e) => break Err(format!("hud: read failed: {e}")),
                }
            };
            let _ = self.stream.set_nonblocking(false);
            read_res?;
            while let Some(msg) = decode_msg(&mut self.read_buf)? {
                let _ = self.dispatch_msg(&msg)?;
            }
            Ok(std::mem::take(&mut self.pending_pointer))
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
            let mut seat = None;
            let mut output = None;
            let wanted_output = self.target.and_then(|point| point.output);
            self.roundtrip(|msg| {
                if msg.object_id == reg && msg.opcode == WL_REGISTRY_EVENT_GLOBAL {
                    let mut r = PayloadReader::new(&msg.payload);
                    if let (Some(name), Some(iface), Some(ver)) = (r.u32(), r.string(), r.u32()) {
                        match iface.as_str() {
                            "wl_compositor" => compositor = Some((name, ver)),
                            "wl_shm" => shm = Some((name, ver)),
                            "zwlr_layer_shell_v1" => layer_shell = Some((name, ver)),
                            "wl_output" if Some(name) == wanted_output => output = Some(name),
                            "wl_seat" if seat.is_none() => seat = Some((name, ver)),
                            _ => {}
                        }
                    }
                }
            })?;

            let (comp_name, comp_ver) = compositor.ok_or("hud: no wl_compositor")?;
            let (shm_name, _) = shm.ok_or("hud: no wl_shm")?;
            let (ls_name, ls_ver) = layer_shell.ok_or("hud: no zwlr_layer_shell_v1")?;

            let comp_id = self.alloc_id();
            self.send(&encode_registry_bind(
                reg,
                comp_name,
                "wl_compositor",
                comp_ver.min(4),
                comp_id,
            ))?;
            self.comp_id = comp_id;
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
            // Only the top-center HUD binds pointer input; the AI cursor stays 100% click-through.
            if self.target.is_none()
                && let Some((seat_name, seat_ver)) = seat
            {
                let bound_ver = seat_ver.min(5);
                let seat_id = self.alloc_id();
                self.send(&encode_registry_bind(reg, seat_name, "wl_seat", bound_ver, seat_id))?;
                self.seat_id = seat_id;
                self.seat_ver = bound_ver;
            }

            // Global names come from the input connection to the same
            // compositor. Bind the captured monitor, even when focus moves.
            let output_id = if let Some(name) = output {
                let id = self.alloc_id();
                self.send(&encode_registry_bind(reg, name, "wl_output", 1, id))?;
                id
            } else if wanted_output.is_some() {
                return Err("cursor output disconnected".into());
            } else {
                0
            };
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

            let surface_id = self.alloc_id();
            self.send(
                &MsgBuilder::new(comp_id, WL_COMPOSITOR_CREATE_SURFACE)
                    .u32(surface_id)
                    .encode(),
            )?;
            self.surface_id = surface_id;
            // Keep an empty click-through region on `freedive-cursor` ONLY.
            // On `freedive-hud`, restrict input strictly to the active pill / open menu area.
            self.apply_input_region(self.input_height)?;
            let layer_id = self.alloc_id();
            self.send(
                &MsgBuilder::new(ls_id, ZWLR_LAYER_SHELL_GET_LAYER_SURFACE)
                    .u32(layer_id)
                    .u32(surface_id)
                    .u32(output_id)
                    .u32(ZWLR_LAYER_SHELL_OVERLAY)
                    .string(self.namespace)
                    .encode(),
            )?;
            self.send(
                &MsgBuilder::new(layer_id, ZWLR_LAYER_SURFACE_SET_SIZE)
                    .u32(self.width)
                    .u32(self.height)
                    .encode(),
            )?;
            let (hud_anchor_bits, m_top, m_right, m_bottom, m_left) = self.anchor.layer_anchor_and_margin();
            self.send(
                &MsgBuilder::new(layer_id, ZWLR_LAYER_SURFACE_SET_ANCHOR)
                    .u32(if self.target.is_some() {
                        ANCHOR_TOP | 4
                    } else {
                        hud_anchor_bits
                    })
                    .encode(),
            )?;
            self.send(
                &MsgBuilder::new(layer_id, ZWLR_LAYER_SURFACE_SET_EXCLUSIVE_ZONE)
                    .i32(if self.target.is_some() { -1 } else { 0 })
                    .encode(),
            )?;
            self.send(
                &MsgBuilder::new(layer_id, ZWLR_LAYER_SURFACE_SET_MARGIN)
                    .i32(self.target.map_or(m_top, |p| p.y.saturating_sub(CURSOR_HOTSPOT_Y)))
                    .i32(if self.target.is_some() { 0 } else { m_right })
                    .i32(if self.target.is_some() { 0 } else { m_bottom })
                    .i32(self.target.map_or(m_left, |p| p.x.saturating_sub(CURSOR_HOTSPOT_X)))
                    .encode(),
            )?;
            self.send(
                &MsgBuilder::new(layer_id, ZWLR_LAYER_SURFACE_SET_KEYBOARD_INTERACTIVITY)
                    .u32(0)
                    .encode(),
            )?;
            self.send(&MsgBuilder::new(surface_id, WL_SURFACE_COMMIT).encode())?;

            let mut serial = None;
            self.roundtrip(|msg| {
                if msg.object_id == layer_id && msg.opcode == ZWLR_LAYER_SURFACE_EVENT_CONFIGURE {
                    let mut r = PayloadReader::new(&msg.payload);
                    serial = r.u32();
                }
            })?;
            if let Some(ser) = serial {
                self.send(
                    &MsgBuilder::new(layer_id, ZWLR_LAYER_SURFACE_ACK_CONFIGURE)
                        .u32(ser)
                        .encode(),
                )?;
            }

            self.layer_id = layer_id;
            self.buffers = [buf0, buf1];
            self.commit_buffer(0)?;
            Ok(())
        }

        fn apply_input_region(&mut self, height: u32) -> Result<(), String> {
            let region = self.alloc_id();
            self.send(
                &MsgBuilder::new(self.comp_id, WL_COMPOSITOR_CREATE_REGION)
                    .u32(region)
                    .encode(),
            )?;
            if height > 0 {
                // Cover only the visible top pill; when the menu strip is open, add only its exact rect
                // so transparent side margins pass pointer clicks through to underlying windows.
                let pill_h = height.min(HUD_HEIGHT) as i32;
                self.send(
                    &MsgBuilder::new(region, WL_REGION_ADD)
                        .i32(0)
                        .i32(0)
                        .i32(self.width as i32)
                        .i32(pill_h)
                        .encode(),
                )?;
                if height > HUD_HEIGHT {
                    self.send(
                        &MsgBuilder::new(region, WL_REGION_ADD)
                            .i32(MENU_STRIP_X)
                            .i32(MENU_STRIP_Y)
                            .i32(MENU_STRIP_W)
                            .i32(MENU_STRIP_H)
                            .encode(),
                    )?;
                }
            }
            self.send(
                &MsgBuilder::new(self.surface_id, WL_SURFACE_SET_INPUT_REGION)
                    .u32(region)
                    .encode(),
            )?;
            self.send(&MsgBuilder::new(region, WL_REGION_DESTROY).encode())?;
            self.input_height = height;
            Ok(())
        }

        fn set_input_height(&mut self, height: u32) -> Result<(), String> {
            if self.input_height == height {
                return Ok(());
            }
            self.apply_input_region(height)?;
            self.send(&MsgBuilder::new(self.surface_id, WL_SURFACE_COMMIT).encode())
        }

        fn set_anchor(&mut self, anchor: HudAnchor) -> Result<(), String> {
            if self.target.is_some() || self.anchor == anchor {
                return Ok(());
            }
            let (bits, top, right, bottom, left) = anchor.layer_anchor_and_margin();
            self.send(
                &MsgBuilder::new(self.layer_id, ZWLR_LAYER_SURFACE_SET_ANCHOR)
                    .u32(bits)
                    .encode(),
            )?;
            self.send(
                &MsgBuilder::new(self.layer_id, ZWLR_LAYER_SURFACE_SET_MARGIN)
                    .i32(top)
                    .i32(right)
                    .i32(bottom)
                    .i32(left)
                    .encode(),
            )?;
            self.send(&MsgBuilder::new(self.surface_id, WL_SURFACE_COMMIT).encode())?;
            self.anchor = anchor;
            Ok(())
        }

        // Moving a layer does not change its image. Keep the previous buffer
        // attached, with no redraw, damage, shm write or display sync per step.
        fn reposition(&mut self, point: cursor::Target) -> Result<(), String> {
            if self.target == Some(point) {
                return Ok(());
            }
            let mut batch = MsgBuilder::new(self.layer_id, ZWLR_LAYER_SURFACE_SET_MARGIN)
                .i32(point.y.saturating_sub(CURSOR_HOTSPOT_Y))
                .i32(0)
                .i32(0)
                .i32(point.x.saturating_sub(CURSOR_HOTSPOT_X))
                .encode();
            batch.extend(MsgBuilder::new(self.surface_id, WL_SURFACE_COMMIT).encode());
            self.send(&batch)?;
            self.target = Some(point);
            Ok(())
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
                        // Still commit so pending margin/input-region updates apply promptly.
                        self.send(&MsgBuilder::new(self.surface_id, WL_SURFACE_COMMIT).encode())?;
                        return Ok(());
                    }
                }
            };
            self.shm_file
                .seek(SeekFrom::Start((slot * self.slot_bytes) as u64))
                .map_err(|e| format!("hud: seek shm: {e}"))?;
            self.shm_file
                .write_all(pixels)
                .map_err(|e| format!("hud: write shm: {e}"))?;
            self.commit_buffer(slot)
        }
    }

    impl Drop for HudConn {
        fn drop(&mut self) {
            if self.pointer_id != 0 && self.seat_ver >= 3 {
                let _ = self.send(&MsgBuilder::new(self.pointer_id, WL_POINTER_RELEASE).encode());
            }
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

    // ------------------------------------------------------------------ X11 / XWayland HUD Fallback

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
            .map_err(|e| format!("x11 hud intern_atom: {e}"))?
            .reply()
            .map(|r| r.atom)
            .map_err(|e| format!("x11 hud intern_atom reply: {e}"))
    }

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
        req.extend_from_slice(&0i16.to_ne_bytes());
        req.extend_from_slice(&0i16.to_ne_bytes());
        for &(x, y, w, h) in rects {
            req.extend_from_slice(&x.to_ne_bytes());
            req.extend_from_slice(&y.to_ne_bytes());
            req.extend_from_slice(&w.to_ne_bytes());
            req.extend_from_slice(&h.to_ne_bytes());
        }
        let slices = [IoSlice::new(&req)];
        conn.send_request_without_reply(&slices, Vec::new()).is_ok()
    }

    struct X11HudConn {
        conn: x11rb::rust_connection::RustConnection,
        window: u32,
        gc: u32,
        colormap: Option<u32>,
        depth: u8,
        screen_w: u32,
        screen_h: u32,
        width: u32,
        height: u32,
        input_height: u32,
        anchor: HudAnchor,
        mapped: bool,
        last_pixels: Vec<u8>,
    }

    impl X11HudConn {
        fn connect(initial_pixels: &[u8], width: u32, height: u32) -> Result<Self, String> {
            use x11rb::connection::Connection as _;
            use x11rb::protocol::xproto::{
                AtomEnum, ColormapAlloc, ConnectionExt as _, CreateGCAux, CreateWindowAux, EventMask, PropMode,
                WindowClass,
            };

            let expected = (width as usize)
                .checked_mul(height as usize)
                .and_then(|n| n.checked_mul(4))
                .ok_or("x11 hud: buffer size overflow")?;
            if initial_pixels.len() != expected {
                return Err("x11 hud: initial buffer size mismatch".into());
            }

            let (conn, screen_num) = x11rb::connect(None).map_err(|e| format!("x11 hud connect: {e}"))?;
            let screen = conn
                .setup()
                .roots
                .get(screen_num)
                .ok_or("x11 hud: missing default screen")?;
            let root = screen.root;
            let screen_w = (screen.width_in_pixels as u32).max(1);
            let screen_h = (screen.height_in_pixels as u32).max(1);

            let (depth, visual, colormap) = if let Some(vis32) = x11_find_argb32_visual(screen) {
                let cmap = conn.generate_id().map_err(|e| format!("x11 hud cmap id: {e}"))?;
                conn.create_colormap(ColormapAlloc::NONE, cmap, root, vis32)
                    .map_err(|e| format!("x11 hud create_colormap: {e}"))?;
                (32u8, vis32, Some(cmap))
            } else {
                (screen.root_depth, screen.root_visual, None)
            };

            let anchor = HudAnchor::from_env();
            let initial_win_h = if depth == 32 { height } else { HUD_HEIGHT };
            let (wx, wy) = anchor.x11_origin(screen_w, screen_h, width, height);

            let window = conn.generate_id().map_err(|e| format!("x11 hud win id: {e}"))?;
            let event_mask = EventMask::BUTTON_PRESS
                | EventMask::POINTER_MOTION
                | EventMask::LEAVE_WINDOW
                | EventMask::EXPOSURE;
            let mut aux = CreateWindowAux::new()
                .background_pixel(0)
                .border_pixel(0)
                .override_redirect(1)
                .event_mask(event_mask);
            if let Some(cmap) = colormap {
                aux = aux.colormap(cmap);
            }
            conn.create_window(
                depth,
                window,
                root,
                wx,
                wy,
                width as u16,
                initial_win_h as u16,
                0,
                WindowClass::INPUT_OUTPUT,
                visual,
                &aux,
            )
            .map_err(|e| format!("x11 hud create_window: {e}"))?;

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
                HUD_NAMESPACE.len() as u32,
                HUD_NAMESPACE.as_bytes(),
            );

            let gc = conn.generate_id().map_err(|e| format!("x11 hud gc id: {e}"))?;
            conn.create_gc(gc, window, &CreateGCAux::new())
                .map_err(|e| format!("x11 hud create_gc: {e}"))?;

            let mut hud = Self {
                conn,
                window,
                gc,
                colormap,
                depth,
                screen_w,
                screen_h,
                width,
                height,
                input_height: HUD_HEIGHT,
                anchor,
                mapped: false,
                last_pixels: initial_pixels.to_vec(),
            };
            hud.apply_input_region(HUD_HEIGHT)?;
            hud.conn
                .map_window(hud.window)
                .map_err(|e| format!("x11 hud map: {e}"))?;
            hud.mapped = true;
            hud.blit(initial_pixels)?;
            hud.conn.flush().map_err(|e| format!("x11 hud flush: {e}"))?;
            Ok(hud)
        }

        fn apply_input_region(&mut self, height: u32) -> Result<(), String> {
            use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt as _};
            if height == 0 {
                let _ = x11_set_shape_input_rects(&self.conn, self.window, &[]);
                if self.mapped {
                    self.conn
                        .unmap_window(self.window)
                        .map_err(|e| format!("x11 hud unmap: {e}"))?;
                    self.mapped = false;
                }
            } else {
                let pill_h = height.min(HUD_HEIGHT) as u16;
                let mut rects = vec![(0i16, 0i16, self.width as u16, pill_h)];
                if height > HUD_HEIGHT {
                    rects.push((
                        MENU_STRIP_X as i16,
                        MENU_STRIP_Y as i16,
                        MENU_STRIP_W as u16,
                        MENU_STRIP_H as u16,
                    ));
                }
                let _ = x11_set_shape_input_rects(&self.conn, self.window, &rects);
                if self.depth != 32 {
                    let target_h = if height > HUD_HEIGHT { self.height } else { HUD_HEIGHT };
                    let _ = self.conn.configure_window(
                        self.window,
                        &ConfigureWindowAux::new().height(target_h),
                    );
                }
                if !self.mapped {
                    self.conn
                        .map_window(self.window)
                        .map_err(|e| format!("x11 hud map: {e}"))?;
                    self.mapped = true;
                }
            }
            self.input_height = height;
            Ok(())
        }

        fn blit(&self, pixels: &[u8]) -> Result<(), String> {
            use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat};
            if !self.mapped {
                return Ok(());
            }
            let visible_h = if self.depth == 32 || self.input_height > HUD_HEIGHT {
                self.height
            } else {
                HUD_HEIGHT.min(self.height)
            };
            let byte_len = (self.width as usize) * (visible_h as usize) * 4;
            if pixels.len() < byte_len {
                return Err("x11 hud: pixel buffer too short".into());
            }
            self.conn
                .put_image(
                    ImageFormat::Z_PIXMAP,
                    self.window,
                    self.gc,
                    self.width as u16,
                    visible_h as u16,
                    0,
                    0,
                    0,
                    self.depth,
                    &pixels[..byte_len],
                )
                .map_err(|e| format!("x11 hud put_image: {e}"))?;
            Ok(())
        }

        fn set_input_height(&mut self, height: u32) -> Result<(), String> {
            use x11rb::connection::Connection as _;
            if self.input_height == height {
                return Ok(());
            }
            self.apply_input_region(height)?;
            self.conn.flush().map_err(|e| format!("x11 hud flush: {e}"))
        }

        fn set_anchor(&mut self, anchor: HudAnchor) -> Result<(), String> {
            use x11rb::connection::Connection as _;
            use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt as _};
            if self.anchor == anchor {
                return Ok(());
            }
            let (wx, wy) = anchor.x11_origin(self.screen_w, self.screen_h, self.width, self.height);
            self.conn
                .configure_window(
                    self.window,
                    &ConfigureWindowAux::new().x(wx as i32).y(wy as i32),
                )
                .map_err(|e| format!("x11 hud move: {e}"))?;
            self.conn.flush().map_err(|e| format!("x11 hud flush: {e}"))?;
            self.anchor = anchor;
            Ok(())
        }

        fn present(&mut self, pixels: &[u8]) -> Result<(), String> {
            use x11rb::connection::Connection as _;
            self.last_pixels.clear();
            self.last_pixels.extend_from_slice(pixels);
            self.blit(pixels)?;
            self.conn.flush().map_err(|e| format!("x11 hud flush: {e}"))
        }

        fn drain_pointer_events(&mut self) -> Result<Vec<HudPointerEvent>, String> {
            use x11rb::connection::Connection as _;
            use x11rb::protocol::Event;
            let mut out = Vec::new();
            let mut need_redraw = false;
            loop {
                match self.conn.poll_for_event() {
                    Ok(Some(Event::MotionNotify(m))) => {
                        out.push(HudPointerEvent::Motion(m.event_x as f32, m.event_y as f32));
                    }
                    Ok(Some(Event::LeaveNotify(_))) => {
                        out.push(HudPointerEvent::Leave);
                    }
                    Ok(Some(Event::ButtonPress(b))) if b.detail == 1 => {
                        out.push(HudPointerEvent::LeftClick(b.event_x as f32, b.event_y as f32));
                    }
                    Ok(Some(Event::Expose(e))) if e.count == 0 => {
                        need_redraw = true;
                    }
                    Ok(Some(_)) => {}
                    Ok(None) => break,
                    Err(e) => return Err(format!("x11 hud poll_for_event: {e}")),
                }
            }
            if need_redraw && self.mapped {
                let _ = self.blit(&self.last_pixels);
                let _ = self.conn.flush();
            }
            Ok(out)
        }
    }

    impl Drop for X11HudConn {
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

    enum HudBackend {
        Wayland(HudConn),
        X11(X11HudConn),
    }

    impl HudBackend {
        fn connect(initial_pixels: &[u8]) -> Result<Self, String> {
            let has_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
            let has_x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());

            if has_wayland {
                match HudConn::connect(initial_pixels, HUD_WIDTH, HUD_MENU_HEIGHT, HUD_NAMESPACE, None) {
                    Ok(wl) => return Ok(Self::Wayland(wl)),
                    Err(wl_err) => {
                        if has_x11 {
                            match X11HudConn::connect(initial_pixels, HUD_WIDTH, HUD_MENU_HEIGHT) {
                                Ok(x11) => {
                                    eprintln!(
                                        "[hud] Wayland layer-shell unavailable ({wl_err}); using X11/XWayland floating pill fallback"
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
                let x11 = X11HudConn::connect(initial_pixels, HUD_WIDTH, HUD_MENU_HEIGHT)?;
                eprintln!("[hud] using X11 floating HUD pill");
                return Ok(Self::X11(x11));
            }

            Err("neither WAYLAND_DISPLAY nor DISPLAY is set".into())
        }

        fn set_anchor(&mut self, anchor: HudAnchor) -> Result<(), String> {
            match self {
                Self::Wayland(c) => c.set_anchor(anchor),
                Self::X11(c) => c.set_anchor(anchor),
            }
        }

        fn set_input_height(&mut self, height: u32) -> Result<(), String> {
            match self {
                Self::Wayland(c) => c.set_input_height(height),
                Self::X11(c) => c.set_input_height(height),
            }
        }

        fn drain_pointer_events(&mut self) -> Result<Vec<HudPointerEvent>, String> {
            match self {
                Self::Wayland(c) => c.drain_pointer_events(),
                Self::X11(c) => c.drain_pointer_events(),
            }
        }

        fn present(&mut self, pixels: &[u8]) -> Result<(), String> {
            match self {
                Self::Wayland(c) => c.present(pixels),
                Self::X11(c) => c.present(pixels),
            }
        }
    }

    mod cursor;
    pub(crate) use cursor::point_cursor;
    pub use cursor::{click_cursor, move_cursor, show_cursor, shutdown_cursor};

    enum HudMsg {
        Show(HudContent),
        HoldAndListen(HudContent, Duration),
        SetAnchor(HudAnchor),
        SetVisible(bool),
    }

    /// Thread-safe handle for repositioning or hiding/showing the live HUD bar.
    #[derive(Clone, Default)]
    pub struct HudController {
        tx: Option<std::sync::Arc<std::sync::Mutex<Sender<HudMsg>>>>,
    }

    impl HudController {
        pub fn set_anchor(&self, anchor: HudAnchor) {
            if let Some(tx) = &self.tx
                && let Ok(guard) = tx.lock()
            {
                let _ = guard.send(HudMsg::SetAnchor(anchor));
            }
        }

        pub fn set_visible(&self, visible: bool) {
            if let Some(tx) = &self.tx
                && let Ok(guard) = tx.lock()
            {
                let _ = guard.send(HudMsg::SetVisible(visible));
            }
        }
    }

    /// Background handle to the persistent movable Wayland HUD.
    /// Dropping it closes the overlay cleanly.
    pub struct StatusHud {
        tx: Option<Sender<HudMsg>>,
        action_rx: Option<mpsc::Receiver<HudAction>>,
        last: HudContent,
    }

    impl StatusHud {
        /// Best-effort startup: returns a no-op handle if Wayland layer-shell
        /// is unavailable so the session still runs normally.
        pub fn start(initial: HudState) -> Self {
            let content = HudContent {
                state: initial,
                heard: None,
                action: None,
            };
            let (l1, l2) = content.resolved_lines(None);
            let mut line1 = LyricLine::settled(l1);
            let mut line2 = LyricLine::settled(l2);
            let initial_pixels = render_hud_frame(initial, &line1, &line2, false, None, false);

            let (tx, rx) = mpsc::channel::<HudMsg>();
            let (action_tx, action_rx) = mpsc::channel::<HudAction>();
            match HudBackend::connect(&initial_pixels) {
                Ok(mut conn) => {
                    let spawned = std::thread::Builder::new().name("freedive-hud".into()).spawn(move || {
                        let mut cur_state = initial;
                        let mut last_heard: Option<String> = None;
                        let mut anim_start: Option<Instant> = None;
                        let mut settle_at: Option<Instant> = None;
                        let mut last_draw = Instant::now();
                        let mut reconnect_attempts = 0u32;
                        let mut menu_open = false;
                        let mut hover_btn: Option<usize> = None;
                        let mut is_recording = false;
                        let mut visible = true;
                        let mut cur_anchor = HudAnchor::from_env();

                        let apply_content = |next: HudContent,
                                             cur_state: &mut HudState,
                                             last_heard: &mut Option<String>,
                                             line1: &mut LyricLine,
                                             line2: &mut LyricLine,
                                             anim_start: &mut Option<Instant>,
                                             is_recording: &mut bool| {
                            *is_recording = next.action.as_deref().is_some_and(|a| a.starts_with("Recording"));
                            if let Some(h) = next.heard.as_deref().filter(|s| !s.trim().is_empty()) {
                                *last_heard = Some(h.to_string());
                            }
                            let (n1, n2) = next.resolved_lines(last_heard.as_deref());
                            *cur_state = next.state;
                            let c1 = line1.transition_to(n1);
                            let c2 = line2.transition_to(n2);
                            if c1 || c2 {
                                *anim_start = Some(Instant::now());
                            }
                        };

                        loop {
                            let now = Instant::now();
                            let interval = if anim_start.is_some() {
                                FRAME_INTERVAL.min(POINTER_POLL_INTERVAL)
                            } else {
                                POINTER_POLL_INTERVAL
                            };
                            let timeout =
                                settle_at.map_or(interval, |t| t.saturating_duration_since(now).min(interval));
                            let msg = match rx.recv_timeout(timeout) {
                                Ok(m) => Some(m),
                                Err(RecvTimeoutError::Timeout) => None,
                                Err(RecvTimeoutError::Disconnected) => return,
                            };
                            let mut dirty = false;
                            if let Some(m) = msg {
                                dirty = true;
                                match m {
                                    HudMsg::Show(next) => {
                                        settle_at = None;
                                        apply_content(
                                            next,
                                            &mut cur_state,
                                            &mut last_heard,
                                            &mut line1,
                                            &mut line2,
                                            &mut anim_start,
                                            &mut is_recording,
                                        );
                                    }
                                    HudMsg::HoldAndListen(next, hold) => {
                                        settle_at = Some(Instant::now() + hold);
                                        apply_content(
                                            next,
                                            &mut cur_state,
                                            &mut last_heard,
                                            &mut line1,
                                            &mut line2,
                                            &mut anim_start,
                                            &mut is_recording,
                                        );
                                    }
                                    HudMsg::SetAnchor(anchor) => {
                                        cur_anchor = anchor;
                                        if conn.set_anchor(anchor).is_err() {
                                            dirty = true;
                                        }
                                    }
                                    HudMsg::SetVisible(next_visible) => {
                                        if visible != next_visible {
                                            visible = next_visible;
                                            let target_h = if !visible {
                                                menu_open = false;
                                                hover_btn = None;
                                                0
                                            } else {
                                                HUD_HEIGHT
                                            };
                                            let _ = conn.set_input_height(target_h);
                                            dirty = true;
                                        }
                                    }
                                }
                            } else if let Some(t) = settle_at
                                && Instant::now() >= t
                            {
                                dirty = true;
                                settle_at = None;
                                // Transition calmly back to Listening while keeping the last heard line visible.
                                apply_content(
                                    HudContent::listening(),
                                    &mut cur_state,
                                    &mut last_heard,
                                    &mut line1,
                                    &mut line2,
                                    &mut anim_start,
                                    &mut is_recording,
                                );
                            }

                            let mut conn_failed = false;
                            match conn.drain_pointer_events() {
                                Ok(events) => {
                                    for ev in events {
                                        match ev {
                                            HudPointerEvent::Motion(x, y) => {
                                                let next_hover = if menu_open {
                                                    menu_button_at(x, y).map(|(i, _)| i)
                                                } else {
                                                    None
                                                };
                                                if next_hover != hover_btn {
                                                    hover_btn = next_hover;
                                                    dirty = true;
                                                }
                                            }
                                            HudPointerEvent::Leave => {
                                                if hover_btn.take().is_some() {
                                                    dirty = true;
                                                }
                                            }
                                            HudPointerEvent::LeftClick(x, y) => {
                                                if y < HUD_HEIGHT as f32 {
                                                    if is_recording {
                                                        let _ = action_tx.send(HudAction::TogglePtt);
                                                    } else {
                                                        menu_open = !menu_open;
                                                        hover_btn = None;
                                                        let target_h =
                                                            if menu_open { HUD_MENU_HEIGHT } else { HUD_HEIGHT };
                                                        if conn.set_input_height(target_h).is_err() {
                                                            conn_failed = true;
                                                        }
                                                        dirty = true;
                                                    }
                                                } else if menu_open {
                                                    if let Some((_, action)) = menu_button_at(x, y) {
                                                        let _ = action_tx.send(action);
                                                    }
                                                    menu_open = false;
                                                    hover_btn = None;
                                                    if conn.set_input_height(HUD_HEIGHT).is_err() {
                                                        conn_failed = true;
                                                    }
                                                    dirty = true;
                                                }
                                            }
                                        }
                                    }
                                }
                                Err(_) => conn_failed = true,
                            }

                            if let Some(start) = anim_start {
                                dirty = true;
                                let p = (start.elapsed().as_secs_f32() / TRANSITION_DURATION.as_secs_f32()).min(1.0);
                                if line1.prev.is_some() {
                                    line1.progress = p;
                                }
                                if line2.prev.is_some() {
                                    line2.progress = p;
                                }
                                if p >= 1.0 {
                                    line1.prev = None;
                                    line1.progress = 1.0;
                                    line2.prev = None;
                                    line2.progress = 1.0;
                                    anim_start = None;
                                }
                            }

                            if !conn_failed && !dirty && last_draw.elapsed() < IDLE_TICK_INTERVAL {
                                continue;
                            }
                            if !visible && !dirty && !conn_failed {
                                last_draw = Instant::now();
                                continue;
                            }
                            last_draw = Instant::now();
                            let pixels = if visible {
                                render_hud_frame(cur_state, &line1, &line2, menu_open, hover_btn, is_recording)
                            } else {
                                vec![0u8; (HUD_WIDTH * HUD_MENU_HEIGHT * 4) as usize]
                            };
                            if !conn_failed && conn.present(&pixels).is_ok() {
                                reconnect_attempts = 0;
                                continue;
                            }
                            loop {
                                if reconnect_attempts >= MAX_RECONNECT_ATTEMPTS {
                                    eprintln!("[hud] overlay unavailable after {MAX_RECONNECT_ATTEMPTS} retries");
                                    return;
                                }
                                let delay = Duration::from_millis(250u64 << reconnect_attempts.min(4));
                                reconnect_attempts += 1;
                                std::thread::sleep(delay);
                                let fresh = if visible {
                                    render_hud_frame(cur_state, &line1, &line2, false, None, is_recording)
                                } else {
                                    vec![0u8; (HUD_WIDTH * HUD_MENU_HEIGHT * 4) as usize]
                                };
                                match HudBackend::connect(&fresh) {
                                    Ok(mut next) => {
                                        let _ = next.set_anchor(cur_anchor);
                                        let _ = next.set_input_height(if visible { HUD_HEIGHT } else { 0 });
                                        conn = next;
                                        menu_open = false;
                                        hover_btn = None;
                                        reconnect_attempts = 0;
                                        break;
                                    }
                                    Err(e) => {
                                        eprintln!("[hud] reconnect attempt {reconnect_attempts} failed: {e}");
                                    }
                                }
                            }
                        }
                    });
                    match spawned {
                        Ok(_) => Self {
                            tx: Some(tx),
                            action_rx: Some(action_rx),
                            last: content,
                        },
                        Err(err) => {
                            eprintln!("[hud] failed to spawn worker thread ({err}); continuing without popup");
                            Self {
                                tx: None,
                                action_rx: None,
                                last: content,
                            }
                        }
                    }
                }
                Err(err) => {
                    eprintln!("[hud] overlay unavailable ({err}); continuing without popup");
                    Self {
                        tx: None,
                        action_rx: None,
                        last: content,
                    }
                }
            }
        }

        pub fn poll_action(&self) -> Option<HudAction> {
            self.action_rx.as_ref()?.try_recv().ok()
        }

        pub fn take_action_rx(&mut self) -> Option<mpsc::Receiver<HudAction>> {
            self.action_rx.take()
        }

        pub fn set(&mut self, state: HudState) {
            self.show(HudContent {
                state,
                heard: None,
                action: None,
            });
        }

        pub fn show(&mut self, content: HudContent) {
            if content == self.last {
                return;
            }
            self.last = content.clone();
            if let Some(tx) = &self.tx {
                let _ = tx.send(HudMsg::Show(content));
            }
        }

        /// Display a finished action/error for `HOLD_DURATION`, then smoothly
        /// lyrics-transition line 2 back to `Listening` while keeping the bar persistent.
        pub fn hold_then_listen(&mut self, content: HudContent) {
            self.last = content.clone();
            if let Some(tx) = &self.tx {
                let _ = tx.send(HudMsg::HoldAndListen(content, HOLD_DURATION));
            }
        }

        pub fn set_anchor(&self, anchor: HudAnchor) {
            if let Some(tx) = &self.tx {
                let _ = tx.send(HudMsg::SetAnchor(anchor));
            }
        }

        pub fn set_visible(&self, visible: bool) {
            if let Some(tx) = &self.tx {
                let _ = tx.send(HudMsg::SetVisible(visible));
            }
        }

        pub fn controller(&self) -> HudController {
            HudController {
                tx: self.tx.clone().map(|s| std::sync::Arc::new(std::sync::Mutex::new(s))),
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) use linux::point_cursor;
#[cfg(target_os = "linux")]
pub use linux::{HudController, StatusHud, click_cursor, move_cursor, show_cursor, shutdown_cursor};

#[cfg(not(target_os = "linux"))]
#[derive(Clone, Default)]
pub struct HudController;

#[cfg(not(target_os = "linux"))]
impl HudController {
    pub fn set_anchor(&self, _anchor: HudAnchor) {}
    pub fn set_visible(&self, _visible: bool) {}
}

#[cfg(not(target_os = "linux"))]
pub struct StatusHud;

#[cfg(not(target_os = "linux"))]
impl StatusHud {
    pub fn start(_initial: HudState) -> Self {
        Self
    }
    pub fn set(&mut self, _state: HudState) {}
    pub fn show(&mut self, _content: HudContent) {}
    pub fn hold_then_listen(&mut self, _content: HudContent) {}
    pub fn set_anchor(&self, _anchor: HudAnchor) {}
    pub fn set_visible(&self, _visible: bool) {}
    pub fn controller(&self) -> HudController {
        HudController
    }
    pub fn poll_action(&self) -> Option<HudAction> {
        None
    }
    pub fn take_action_rx(&mut self) -> Option<std::sync::mpsc::Receiver<HudAction>> {
        None
    }
}

#[cfg(not(target_os = "linux"))]
pub fn show_cursor() {}
#[cfg(not(target_os = "linux"))]
pub fn move_cursor(_x: i32, _y: i32) {}
#[cfg(not(target_os = "linux"))]
pub fn click_cursor(_x: i32, _y: i32) {}
#[cfg(not(target_os = "linux"))]
pub fn shutdown_cursor() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_persistent_bar_and_lyrics_transitions() {
        let mut l1 = LyricLine::settled("FreeDive".into());
        let mut l2 = LyricLine::settled("Listening".into());
        let idle = render_lyrics_frame(HudState::Listening, &l1, &l2);
        assert_eq!(idle.len(), (HUD_WIDTH * HUD_HEIGHT * 4) as usize);
        assert_eq!(&idle[0..4], &[0, 0, 0, 0]);

        assert!(l1.transition_to("\"Open workspace 2\"".into()));
        assert!(l2.transition_to("Switching to workspace 2".into()));
        l1.progress = 0.5;
        l2.progress = 0.5;
        let mid = render_lyrics_frame(HudState::Working, &l1, &l2);
        assert_ne!(idle, mid);

        l1.progress = 1.0;
        l1.prev = None;
        l2.progress = 1.0;
        l2.prev = None;
        let done = render_lyrics_frame(HudState::Working, &l1, &l2);
        assert_ne!(mid, done);
    }

    #[test]
    fn resolved_lines_keep_last_heard_when_returning_to_listening() {
        let (l1, l2) = HudContent::listening().resolved_lines(Some("Open workspace 2"));
        assert_eq!(l1, "\"Open workspace 2\"");
        assert_eq!(l2, "Listening");
    }

    #[test]
    fn formats_human_readable_actions() {
        assert_eq!(human_action_label("press cmd+2"), "Switching to workspace 2");
        assert_eq!(human_action_label("press cmd+o"), "Toggling overview");
        assert_eq!(human_action_label("press control+w"), "Closing tab");
        assert_eq!(human_action_label("press control+t"), "Opening new tab");
        assert_eq!(human_action_label("press control+r"), "Reloading page");
        assert_eq!(human_action_label("type \"google.com\""), "Typing \"google.com\"");
        assert_eq!(human_action_label("open \"chromium\""), "Opening Chromium");
        assert_eq!(human_action_label("click 400 300"), "Clicking on screen");
        assert_eq!(human_action_label("scroll 500 500 0 360"), "Scrolling down");
    }

    #[test]
    fn truncates_with_ellipsis() {
        assert_eq!(truncate_ellipsis("short", 10), "short");
        assert_eq!(truncate_ellipsis("this is a very long sentence", 12), "this is a v…");
    }

    #[test]
    fn renders_dual_cursor_arrow_and_click_ring() {
        let solid = render_cursor_frame(None);
        let size = CURSOR_SIZE as usize;
        assert_eq!(size, 64);
        assert_eq!(solid.len(), size * size * 4);
        // Corners remain fully transparent.
        assert_eq!(&solid[0..4], &[0, 0, 0, 0]);
        // Hotspot tip (18, 15) is visible and arrow interior is opaque.
        let tip = (CURSOR_HOTSPOT_Y as usize * size + CURSOR_HOTSPOT_X as usize) * 4;
        assert!(solid[tip + 3] >= 100, "tip alpha was {}", solid[tip + 3]);
        let body = (30 * size + 30) * 4;
        assert!(solid[body + 3] >= 200, "body alpha was {}", solid[body + 3]);
        // Click ring adds visible pixels around the tip.
        let clicked = render_cursor_frame(Some(3));
        assert_ne!(solid, clicked);
    }

    #[test]
    fn resolved_lines_keep_diving_status_untruncated() {
        let content = HudContent::expanded(HudState::Working, None, Some("FreeDive is Diving".into()));
        let (_, l2) = content.resolved_lines(None);
        assert_eq!(l2, "FreeDive is Diving");
    }

    #[test]
    fn hud_menu_frame_and_hit_testing() {
        let l1 = LyricLine::settled("FreeDive".into());
        let l2 = LyricLine::settled("Listening".into());
        let closed = render_hud_frame(HudState::Listening, &l1, &l2, false, None, false);
        assert_eq!(closed.len(), (HUD_WIDTH * HUD_MENU_HEIGHT * 4) as usize);
        let menu_row = (MENU_STRIP_Y as usize + 10) * HUD_WIDTH as usize * 4;
        assert!(
            closed[menu_row..menu_row + HUD_WIDTH as usize * 4]
                .iter()
                .all(|&b| b == 0)
        );

        let open = render_hud_frame(HudState::Working, &l1, &l2, true, Some(1), true);
        assert_ne!(closed, open);
        assert_eq!(menu_button_at(90.0, 80.0), Some((0, HudAction::StopTask)));
        assert_eq!(menu_button_at(190.0, 80.0), Some((1, HudAction::TogglePtt)));
        assert_eq!(menu_button_at(300.0, 80.0), Some((2, HudAction::SaveScreenshot)));
        assert_eq!(menu_button_at(420.0, 80.0), Some((3, HudAction::Quit)));
        assert_eq!(menu_button_at(20.0, 80.0), None);
        assert_eq!(menu_button_at(90.0, 20.0), None);
    }

    #[test]
    fn hud_anchor_parse_and_layer_geometry() {
        assert_eq!(HudAnchor::parse("top-center"), Some(HudAnchor::TopCenter));
        assert_eq!(HudAnchor::parse("top left"), Some(HudAnchor::TopLeft));
        assert_eq!(HudAnchor::parse("TOP_RIGHT"), Some(HudAnchor::TopRight));
        assert_eq!(HudAnchor::parse("bottom-center"), Some(HudAnchor::BottomCenter));
        assert_eq!(HudAnchor::parse("bottom-left"), Some(HudAnchor::BottomLeft));
        assert_eq!(HudAnchor::parse("bottom-right"), Some(HudAnchor::BottomRight));
        assert_eq!(HudAnchor::parse("nowhere"), None);

        assert_eq!(HudAnchor::TopCenter.layer_anchor_and_margin(), (1, 10, 0, 0, 0));
        assert_eq!(HudAnchor::TopLeft.layer_anchor_and_margin(), (5, 10, 0, 0, 12));
        assert_eq!(HudAnchor::TopRight.layer_anchor_and_margin(), (9, 10, 12, 0, 0));
        assert_eq!(HudAnchor::BottomCenter.layer_anchor_and_margin(), (2, 0, 0, 12, 0));
        assert_eq!(HudAnchor::BottomLeft.layer_anchor_and_margin(), (6, 0, 0, 12, 12));
        assert_eq!(HudAnchor::BottomRight.layer_anchor_and_margin(), (10, 0, 12, 12, 0));

        assert_eq!(HudAnchor::TopCenter.x11_origin(1920, 1080, 520, 104), (700, 10));
        assert_eq!(HudAnchor::TopLeft.x11_origin(1920, 1080, 520, 104), (12, 10));
        assert_eq!(HudAnchor::TopRight.x11_origin(1920, 1080, 520, 104), (1388, 10));
        assert_eq!(HudAnchor::BottomCenter.x11_origin(1920, 1080, 520, 104), (700, 964));
        assert_eq!(HudAnchor::BottomLeft.x11_origin(1920, 1080, 520, 104), (12, 964));
        assert_eq!(HudAnchor::BottomRight.x11_origin(1920, 1080, 520, 104), (1388, 964));
    }
}
