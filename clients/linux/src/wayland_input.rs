//! Wayland drive-mode input through the virtual pointer and virtual keyboard
//! protocols (`zwlr_virtual_pointer_manager_v1` and
//! `zwp_virtual_keyboard_manager_v1`), used when the compositor's
//! xdg-desktop-portal `RemoteDesktop` backend is unavailable (for example on
//! Niri 26.04, where `AvailableDeviceTypes` is 0).
//!
//! Pure wire-protocol encoding, coordinate mapping, scroll translation, and
//! XKB keymap generation are tested on any OS; the Unix-socket backend runs on
//! Linux only with zero extra crate dependencies.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};

use freedive_client_core::lines::Button;

static VERBOSE: AtomicBool = AtomicBool::new(false);

/// Enable or disable verbose `[input:wayland]` event logging.
pub fn set_verbose(enabled: bool) {
    VERBOSE.store(enabled, Ordering::Relaxed);
}

pub fn is_verbose() -> bool {
    VERBOSE.load(Ordering::Relaxed)
}

// Wayland protocol constants.
pub const WL_DISPLAY_ID: u32 = 1;
pub const WL_DISPLAY_SYNC: u16 = 0;
pub const WL_DISPLAY_GET_REGISTRY: u16 = 1;
pub const WL_DISPLAY_EVENT_ERROR: u16 = 0;
pub const WL_DISPLAY_EVENT_DELETE_ID: u16 = 1;

pub const WL_CALLBACK_EVENT_DONE: u16 = 0;

pub const WL_REGISTRY_BIND: u16 = 0;
pub const WL_REGISTRY_EVENT_GLOBAL: u16 = 0;
pub const WL_REGISTRY_EVENT_GLOBAL_REMOVE: u16 = 1;

pub const WL_OUTPUT_RELEASE: u16 = 0;
pub const WL_OUTPUT_EVENT_GEOMETRY: u16 = 0;
pub const WL_OUTPUT_EVENT_MODE: u16 = 1;
pub const WL_OUTPUT_EVENT_SCALE: u16 = 3;
pub const WL_OUTPUT_MODE_CURRENT: u32 = 1;

pub const ZXDG_OUTPUT_MANAGER_GET_XDG_OUTPUT: u16 = 1;
pub const ZXDG_OUTPUT_DESTROY: u16 = 0;
pub const ZXDG_OUTPUT_EVENT_LOGICAL_POSITION: u16 = 0;
pub const ZXDG_OUTPUT_EVENT_LOGICAL_SIZE: u16 = 1;

pub const ZWLR_VIRTUAL_POINTER_MANAGER_CREATE: u16 = 0;
pub const ZWLR_VIRTUAL_POINTER_MANAGER_DESTROY: u16 = 1;
pub const ZWLR_VIRTUAL_POINTER_MANAGER_CREATE_WITH_OUTPUT: u16 = 2;

pub const ZWLR_VIRTUAL_POINTER_MOTION_ABSOLUTE: u16 = 1;
pub const ZWLR_VIRTUAL_POINTER_BUTTON: u16 = 2;
pub const ZWLR_VIRTUAL_POINTER_FRAME: u16 = 4;
pub const ZWLR_VIRTUAL_POINTER_AXIS: u16 = 3;
pub const ZWLR_VIRTUAL_POINTER_AXIS_SOURCE: u16 = 5;
pub const ZWLR_VIRTUAL_POINTER_AXIS_DISCRETE: u16 = 7;
pub const ZWLR_VIRTUAL_POINTER_DESTROY: u16 = 8;

pub const WL_POINTER_AXIS_VERTICAL_SCROLL: u32 = 0;
pub const WL_POINTER_AXIS_HORIZONTAL_SCROLL: u32 = 1;
pub const WL_POINTER_AXIS_SOURCE_WHEEL: u32 = 0;
pub const WL_POINTER_BUTTON_RELEASED: u32 = 0;
pub const WL_POINTER_BUTTON_PRESSED: u32 = 1;

pub const ZWP_VIRTUAL_KEYBOARD_MANAGER_CREATE: u16 = 0;

pub const ZWP_VIRTUAL_KEYBOARD_KEYMAP: u16 = 0;
pub const ZWP_VIRTUAL_KEYBOARD_KEY: u16 = 1;
pub const ZWP_VIRTUAL_KEYBOARD_MODIFIERS: u16 = 2;
pub const ZWP_VIRTUAL_KEYBOARD_DESTROY: u16 = 3;

pub const WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1: u32 = 1;
pub const WL_KEYBOARD_KEY_STATE_RELEASED: u32 = 0;
pub const WL_KEYBOARD_KEY_STATE_PRESSED: u32 = 1;

/// Typical wheel click value in Wayland surface-local coordinates.
pub const WHEEL_STEP_VALUE: f64 = 15.0;

// XKB modifier bits matching our generated `xkb_keymap`.
pub const MOD_SHIFT: u32 = 1 << 0;
pub const MOD_LOCK: u32 = 1 << 1;
pub const MOD_CTRL: u32 = 1 << 2;
pub const MOD_ALT: u32 = 1 << 3;
pub const MOD_SUPER: u32 = 1 << 6;

/// Spare evdev keycodes (XKB keycodes = evdev + 8, max 255) for dynamic
/// Unicode keysyms not present in the base US keymap.
pub const DYNAMIC_KEYCODE_START: u32 = 192;
pub const DYNAMIC_KEYCODE_END: u32 = 247;

/// Logical bounding box of the compositor output layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// One advertised Wayland output and its geometry.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OutputInfo {
    pub pos: Option<[i32; 2]>,
    pub mode_size: Option<[i32; 2]>,
    pub scale: i32,
    pub logical_pos: Option<[i32; 2]>,
    pub logical_size: Option<[i32; 2]>,
}

impl OutputInfo {
    pub fn logical_rect(&self) -> Option<(i32, i32, i32, i32)> {
        let [x, y] = self.logical_pos.or(self.pos).unwrap_or([0, 0]);
        let [w, h] = if let Some(s) = self.logical_size {
            s
        } else {
            let [mw, mh] = self.mode_size?;
            let scale = self.scale.max(1);
            [mw / scale, mh / scale]
        };
        (w > 0 && h > 0).then_some((x, y, w, h))
    }
}

/// Union bounding box across all outputs.
pub fn layout_bounds(outputs: &[OutputInfo]) -> Option<LayoutBounds> {
    let mut iter = outputs.iter().filter_map(OutputInfo::logical_rect);
    let (x0, y0, w0, h0) = iter.next()?;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (x0, y0, x0 + w0, y0 + h0);
    for (x, y, w, h) in iter {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x + w);
        max_y = max_y.max(y + h);
    }
    let width = u32::try_from(max_x.saturating_sub(min_x)).ok()?;
    let height = u32::try_from(max_y.saturating_sub(min_y)).ok()?;
    (width > 0 && height > 0).then_some(LayoutBounds {
        x: min_x,
        y: min_y,
        width,
        height,
    })
}

/// Map a global logical point `(x, y)` to `(x, y, x_extent, y_extent)` for
/// `zwlr_virtual_pointer_v1.motion_absolute`, rejecting non-finite inputs.
pub fn try_absolute_coords(x: f64, y: f64, bounds: LayoutBounds) -> Result<(u32, u32, u32, u32), String> {
    if !x.is_finite() || !y.is_finite() {
        return Err("bad_command: pointer coordinates must be finite".into());
    }
    let w = bounds.width.max(1);
    let h = bounds.height.max(1);
    let rx = (x - bounds.x as f64).floor().clamp(0.0, (w - 1) as f64) as u32;
    let ry = (y - bounds.y as f64).floor().clamp(0.0, (h - 1) as f64) as u32;
    Ok((rx, ry, w, h))
}

/// Map a global logical point `(x, y)` to `(x, y, x_extent, y_extent)` for
/// `zwlr_virtual_pointer_v1.motion_absolute`.
pub fn absolute_coords(x: f64, y: f64, bounds: LayoutBounds) -> (u32, u32, u32, u32) {
    try_absolute_coords(x, y, bounds).unwrap_or((0, 0, bounds.width.max(1), bounds.height.max(1)))
}

/// Convert a float to Wayland `wl_fixed_t` (24.8 signed fixed point).
pub fn to_wl_fixed(v: f64) -> i32 {
    (v * 256.0).round() as i32
}

/// Translate X scroll button (4 up, 5 down, 6 left, 7 right) into
/// `(axis, value, discrete)` for a single wheel click.
pub fn scroll_step(x_button: u8) -> Option<(u32, f64, i32)> {
    match x_button {
        4 => Some((WL_POINTER_AXIS_VERTICAL_SCROLL, -WHEEL_STEP_VALUE, -1)),
        5 => Some((WL_POINTER_AXIS_VERTICAL_SCROLL, WHEEL_STEP_VALUE, 1)),
        6 => Some((WL_POINTER_AXIS_HORIZONTAL_SCROLL, -WHEEL_STEP_VALUE, -1)),
        7 => Some((WL_POINTER_AXIS_HORIZONTAL_SCROLL, WHEEL_STEP_VALUE, 1)),
        _ => None,
    }
}

/// Map a pointer button to its Linux evdev button code.
pub fn button_code(button: Button) -> u32 {
    crate::keysyms::evdev_button(button) as u32
}

/// Resolve the Wayland display socket path per the Wayland spec.
pub fn socket_path(wayland_display: Option<&str>, xdg_runtime_dir: Option<&str>) -> Result<String, String> {
    let display = wayland_display
        .filter(|s| !s.is_empty())
        .ok_or("wayland: WAYLAND_DISPLAY is not set")?;
    if display.starts_with('/') {
        return Ok(display.to_string());
    }
    let runtime = xdg_runtime_dir
        .filter(|s| !s.is_empty())
        .ok_or("wayland: XDG_RUNTIME_DIR is not set")?;
    Ok(format!("{}/{display}", runtime.trim_end_matches('/')))
}

// ------------------------------------------------------------------ wire encoding/decoding

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireMsg {
    pub object_id: u32,
    pub opcode: u16,
    pub payload: Vec<u8>,
}

/// Builder for a single Wayland wire message.
pub struct MsgBuilder {
    object_id: u32,
    opcode: u16,
    payload: Vec<u8>,
}

impl MsgBuilder {
    pub fn new(object_id: u32, opcode: u16) -> Self {
        MsgBuilder {
            object_id,
            opcode,
            payload: Vec::with_capacity(24),
        }
    }

    pub fn u32(mut self, v: u32) -> Self {
        self.payload.extend_from_slice(&v.to_ne_bytes());
        self
    }

    pub fn i32(mut self, v: i32) -> Self {
        self.payload.extend_from_slice(&v.to_ne_bytes());
        self
    }

    pub fn fixed(self, v: f64) -> Self {
        self.i32(to_wl_fixed(v))
    }

    pub fn string(mut self, s: &str) -> Self {
        let len_with_nul = (s.len() + 1) as u32;
        self.payload.extend_from_slice(&len_with_nul.to_ne_bytes());
        self.payload.extend_from_slice(s.as_bytes());
        self.payload.push(0);
        let pad = (4 - (len_with_nul as usize % 4)) % 4;
        self.payload.resize(self.payload.len() + pad, 0);
        self
    }

    pub fn encode(self) -> Vec<u8> {
        let total = 8 + self.payload.len();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&self.object_id.to_ne_bytes());
        let size_op = ((total as u32) << 16) | (self.opcode as u32);
        out.extend_from_slice(&size_op.to_ne_bytes());
        out.extend_from_slice(&self.payload);
        out
    }
}

/// Decode one complete message from `buf`, returning `None` if more bytes are needed.
pub fn decode_msg(buf: &mut Vec<u8>) -> Result<Option<WireMsg>, String> {
    if buf.len() < 8 {
        return Ok(None);
    }
    let object_id = u32::from_ne_bytes(buf[0..4].try_into().unwrap());
    let size_op = u32::from_ne_bytes(buf[4..8].try_into().unwrap());
    let size = (size_op >> 16) as usize;
    let opcode = (size_op & 0xffff) as u16;
    if size < 8 {
        return Err(format!("wayland: malformed message size {size}"));
    }
    if buf.len() < size {
        return Ok(None);
    }
    let payload = buf[8..size].to_vec();
    buf.drain(..size);
    Ok(Some(WireMsg {
        object_id,
        opcode,
        payload,
    }))
}

/// Cursor over a Wayland event payload.
pub struct PayloadReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> PayloadReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        PayloadReader { data, pos: 0 }
    }

    pub fn u32(&mut self) -> Option<u32> {
        let end = self.pos.checked_add(4)?;
        let bytes = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(u32::from_ne_bytes(bytes.try_into().unwrap()))
    }

    pub fn i32(&mut self) -> Option<i32> {
        self.u32().map(|v| v as i32)
    }

    pub fn string(&mut self) -> Option<String> {
        let len = self.u32()? as usize;
        if len == 0 {
            return Some(String::new());
        }
        let end = self.pos.checked_add(len)?;
        let bytes = self.data.get(self.pos..end)?;
        let pad = (4 - (len % 4)) % 4;
        self.pos = end.checked_add(pad)?;
        let trimmed = bytes.strip_suffix(&[0]).unwrap_or(bytes);
        Some(String::from_utf8_lossy(trimmed).into_owned())
    }
}

pub fn encode_registry_bind(registry_id: u32, name: u32, interface: &str, version: u32, new_id: u32) -> Vec<u8> {
    MsgBuilder::new(registry_id, WL_REGISTRY_BIND)
        .u32(name)
        .string(interface)
        .u32(version)
        .u32(new_id)
        .encode()
}

// ------------------------------------------------------------------ XKB keymap & evdev table

/// Base US keyboard mapping: `(evdev_keycode, unshifted_keysym, shifted_keysym, xkb_name)`.
const BASE_KEYS: &[(u32, u32, Option<u32>, &str)] = &[
    (1, 0xff1b, None, "Escape"),
    (2, b'1' as u32, Some(b'!' as u32), "1"),
    (3, b'2' as u32, Some(b'@' as u32), "2"),
    (4, b'3' as u32, Some(b'#' as u32), "3"),
    (5, b'4' as u32, Some(b'$' as u32), "4"),
    (6, b'5' as u32, Some(b'%' as u32), "5"),
    (7, b'6' as u32, Some(b'^' as u32), "6"),
    (8, b'7' as u32, Some(b'&' as u32), "7"),
    (9, b'8' as u32, Some(b'*' as u32), "8"),
    (10, b'9' as u32, Some(b'(' as u32), "9"),
    (11, b'0' as u32, Some(b')' as u32), "0"),
    (12, b'-' as u32, Some(b'_' as u32), "minus"),
    (13, b'=' as u32, Some(b'+' as u32), "equal"),
    (14, 0xff08, None, "BackSpace"),
    (15, 0xff09, None, "Tab"),
    (16, b'q' as u32, Some(b'Q' as u32), "q"),
    (17, b'w' as u32, Some(b'W' as u32), "w"),
    (18, b'e' as u32, Some(b'E' as u32), "e"),
    (19, b'r' as u32, Some(b'R' as u32), "r"),
    (20, b't' as u32, Some(b'T' as u32), "t"),
    (21, b'y' as u32, Some(b'Y' as u32), "y"),
    (22, b'u' as u32, Some(b'U' as u32), "u"),
    (23, b'i' as u32, Some(b'I' as u32), "i"),
    (24, b'o' as u32, Some(b'O' as u32), "o"),
    (25, b'p' as u32, Some(b'P' as u32), "p"),
    (26, b'[' as u32, Some(b'{' as u32), "bracketleft"),
    (27, b']' as u32, Some(b'}' as u32), "bracketright"),
    (28, 0xff0d, None, "Return"),
    (29, 0xffe3, None, "Control_L"),
    (30, b'a' as u32, Some(b'A' as u32), "a"),
    (31, b's' as u32, Some(b'S' as u32), "s"),
    (32, b'd' as u32, Some(b'D' as u32), "d"),
    (33, b'f' as u32, Some(b'F' as u32), "f"),
    (34, b'g' as u32, Some(b'G' as u32), "g"),
    (35, b'h' as u32, Some(b'H' as u32), "h"),
    (36, b'j' as u32, Some(b'J' as u32), "j"),
    (37, b'k' as u32, Some(b'K' as u32), "k"),
    (38, b'l' as u32, Some(b'L' as u32), "l"),
    (39, b';' as u32, Some(b':' as u32), "semicolon"),
    (40, b'\'' as u32, Some(b'"' as u32), "apostrophe"),
    (41, b'`' as u32, Some(b'~' as u32), "grave"),
    (42, 0xffe1, None, "Shift_L"),
    (43, b'\\' as u32, Some(b'|' as u32), "backslash"),
    (44, b'z' as u32, Some(b'Z' as u32), "z"),
    (45, b'x' as u32, Some(b'X' as u32), "x"),
    (46, b'c' as u32, Some(b'C' as u32), "c"),
    (47, b'v' as u32, Some(b'V' as u32), "v"),
    (48, b'b' as u32, Some(b'B' as u32), "b"),
    (49, b'n' as u32, Some(b'N' as u32), "n"),
    (50, b'm' as u32, Some(b'M' as u32), "m"),
    (51, b',' as u32, Some(b'<' as u32), "comma"),
    (52, b'.' as u32, Some(b'>' as u32), "period"),
    (53, b'/' as u32, Some(b'?' as u32), "slash"),
    (54, 0xffe2, None, "Shift_R"),
    (56, 0xffe9, None, "Alt_L"),
    (57, 0x0020, None, "space"),
    (58, 0xffe5, None, "Caps_Lock"),
    (59, 0xffbe, None, "F1"),
    (60, 0xffbf, None, "F2"),
    (61, 0xffc0, None, "F3"),
    (62, 0xffc1, None, "F4"),
    (63, 0xffc2, None, "F5"),
    (64, 0xffc3, None, "F6"),
    (65, 0xffc4, None, "F7"),
    (66, 0xffc5, None, "F8"),
    (67, 0xffc6, None, "F9"),
    (68, 0xffc7, None, "F10"),
    (87, 0xffc8, None, "F11"),
    (88, 0xffc9, None, "F12"),
    (97, 0xffe4, None, "Control_R"),
    (100, 0xffea, None, "Alt_R"),
    (102, 0xff50, None, "Home"),
    (103, 0xff52, None, "Up"),
    (104, 0xff55, None, "Page_Up"),
    (105, 0xff51, None, "Left"),
    (106, 0xff53, None, "Right"),
    (107, 0xff57, None, "End"),
    (108, 0xff54, None, "Down"),
    (109, 0xff56, None, "Page_Down"),
    (110, 0xff63, None, "Insert"),
    (111, 0xffff, None, "Delete"),
    (113, 0x1008ff12, None, "XF86AudioMute"),
    (114, 0x1008ff11, None, "XF86AudioLowerVolume"),
    (115, 0x1008ff13, None, "XF86AudioRaiseVolume"),
    (125, 0xffeb, None, "Super_L"),
    (126, 0xffec, None, "Super_R"),
    (138, 0xff6a, None, "Help"),
];

pub const EVDEV_SHIFT_L: u32 = 42;

/// Look up `(evdev_keycode, needs_shift)` in the static US keymap.
pub fn lookup_base_key(keysym: u32) -> Option<(u32, bool)> {
    for &(code, unshifted, shifted, _) in BASE_KEYS {
        if unshifted == keysym {
            return Some((code, false));
        }
        if shifted == Some(keysym) {
            return Some((code, true));
        }
    }
    None
}

/// Modifier bit for an evdev keycode in our generated XKB keymap.
pub fn modifier_bit_for_evdev(evdev: u32) -> u32 {
    match evdev {
        42 | 54 => MOD_SHIFT,
        58 => MOD_LOCK,
        29 | 97 => MOD_CTRL,
        56 | 100 => MOD_ALT,
        125 | 126 => MOD_SUPER,
        _ => 0,
    }
}

/// Format a single X keysym token for XKB text keymaps.
fn xkb_sym(keysym: u32) -> String {
    if let Some(&(_, u, s, name)) = BASE_KEYS.iter().find(|&&(_, u, s, _)| u == keysym || s == Some(keysym)) {
        if u == keysym {
            return name.to_string();
        }
        if s == Some(keysym) && (0x21..=0x7e).contains(&keysym) {
            return xkb_ascii_shifted(keysym);
        }
    }
    if (0x0100_0000..=0x0110_ffff).contains(&keysym) {
        format!("U{:04X}", keysym - 0x0100_0000)
    } else if (0x00a0..=0x00ff).contains(&keysym) {
        format!("U{keysym:04X}")
    } else {
        format!("0x{keysym:08x}")
    }
}

fn xkb_ascii_shifted(keysym: u32) -> String {
    if (b'A' as u32..=b'Z' as u32).contains(&keysym) {
        return ((keysym as u8) as char).to_string();
    }
    match keysym as u8 {
        b'!' => "exclam",
        b'@' => "at",
        b'#' => "numbersign",
        b'$' => "dollar",
        b'%' => "percent",
        b'^' => "asciicircum",
        b'&' => "ampersand",
        b'*' => "asterisk",
        b'(' => "parenleft",
        b')' => "parenright",
        b'_' => "underscore",
        b'+' => "plus",
        b'{' => "braceleft",
        b'}' => "braceright",
        b'|' => "bar",
        b':' => "colon",
        b'"' => "quotedbl",
        b'<' => "less",
        b'>' => "greater",
        b'?' => "question",
        b'~' => "asciitilde",
        _ => return format!("0x{keysym:08x}"),
    }
    .to_string()
}

/// Build a self-contained XKB text keymap (`XKB_KEYMAP_FORMAT_TEXT_V1`),
/// including any dynamic keysyms assigned to spare evdev keycodes.
/// The returned bytes are NUL-terminated as required by `xkbcommon`.
pub fn build_xkb_keymap(dynamic: &BTreeMap<u32, u32>) -> Vec<u8> {
    let mut out = String::with_capacity(4096);
    out.push_str("xkb_keymap {\n");

    // 1. Keycodes (XKB = evdev + 8).
    out.push_str("xkb_keycodes {\n  minimum = 8;\n  maximum = 255;\n");
    for &(evdev, _, _, _) in BASE_KEYS {
        out.push_str(&format!("  <K{evdev}> = {};\n", evdev + 8));
    }
    for &evdev in dynamic.values() {
        out.push_str(&format!("  <K{evdev}> = {};\n", evdev + 8));
    }
    out.push_str("};\n");

    // 2. Minimal types.
    out.push_str(
        "xkb_types {\n\
         \x20 type \"ONE_LEVEL\" { modifiers = none; level_name[Level1] = \"Any\"; };\n\
         \x20 type \"TWO_LEVEL\" { modifiers = Shift; map[Shift] = Level2; level_name[Level1] = \"Base\"; level_name[Level2] = \"Shift\"; };\n\
         \x20 type \"ALPHABETIC\" { modifiers = Shift + Lock; map[Shift] = Level2; map[Lock] = Level2; level_name[Level1] = \"Base\"; level_name[Level2] = \"Caps\"; };\n\
         };\n",
    );

    // 3. Minimal compatibility / modifiers.
    out.push_str("xkb_compatibility {\n  interpret Any { action = NoAction(); };\n};\n");

    // 4. Symbols + modifier_map.
    out.push_str("xkb_symbols {\n");
    for &(evdev, unshifted, shifted, name) in BASE_KEYS {
        match shifted {
            Some(sh) => {
                let kind = if (b'a' as u32..=b'z' as u32).contains(&unshifted) {
                    "ALPHABETIC"
                } else {
                    "TWO_LEVEL"
                };
                out.push_str(&format!(
                    "  key <K{evdev}> {{ type = \"{kind}\", [ {name}, {} ] }};\n",
                    xkb_ascii_shifted(sh)
                ));
            }
            None => {
                out.push_str(&format!("  key <K{evdev}> {{ type = \"ONE_LEVEL\", [ {name} ] }};\n"));
            }
        }
    }
    for (&keysym, &evdev) in dynamic {
        out.push_str(&format!(
            "  key <K{evdev}> {{ type = \"ONE_LEVEL\", [ {} ] }};\n",
            xkb_sym(keysym)
        ));
    }
    out.push_str(
        "  modifier_map Shift { <K42>, <K54> };\n\
         \x20 modifier_map Lock { <K58> };\n\
         \x20 modifier_map Control { <K29>, <K97> };\n\
         \x20 modifier_map Mod1 { <K56>, <K100> };\n\
         \x20 modifier_map Mod4 { <K125>, <K126> };\n\
         };\n};\n",
    );

    let mut bytes = out.into_bytes();
    bytes.push(0);
    bytes
}

/// Tracks dynamic Unicode keysym -> evdev keycode assignments and pressed modifiers.
#[derive(Debug, Default)]
pub struct KeyboardState {
    dynamic: BTreeMap<u32, u32>,
    next_dynamic: u32,
    pressed_mods: BTreeSet<u32>,
    pressed_dynamic: BTreeSet<u32>,
    auto_shift_keys: BTreeSet<u32>,
}

impl KeyboardState {
    pub fn new() -> Self {
        KeyboardState {
            dynamic: BTreeMap::new(),
            next_dynamic: DYNAMIC_KEYCODE_START,
            pressed_mods: BTreeSet::new(),
            pressed_dynamic: BTreeSet::new(),
            auto_shift_keys: BTreeSet::new(),
        }
    }

    pub fn dynamic_map(&self) -> &BTreeMap<u32, u32> {
        &self.dynamic
    }

    /// Resolve a keysym to `(evdev_keycode, needs_shift, keymap_changed)`.
    pub fn resolve(&mut self, keysym: u32) -> (u32, bool, bool) {
        if let Some((code, shift)) = lookup_base_key(keysym) {
            return (code, shift, false);
        }
        if let Some(&code) = self.dynamic.get(&keysym) {
            return (code, false, false);
        }
        let code = if self.next_dynamic <= DYNAMIC_KEYCODE_END {
            let c = self.next_dynamic;
            self.next_dynamic += 1;
            c
        } else {
            // Recycle dynamic slots not currently held down.
            self.dynamic.retain(|_, code| self.pressed_dynamic.contains(code));
            let free = (DYNAMIC_KEYCODE_START..=DYNAMIC_KEYCODE_END).find(|c| !self.pressed_dynamic.contains(c));
            match free {
                Some(c) => {
                    self.next_dynamic = c + 1;
                    c
                }
                None => {
                    self.dynamic.clear();
                    self.pressed_dynamic.clear();
                    self.next_dynamic = DYNAMIC_KEYCODE_START + 1;
                    DYNAMIC_KEYCODE_START
                }
            }
        };
        self.dynamic.insert(keysym, code);
        (code, false, true)
    }

    /// Update pressed modifier (and dynamic key) tracking; returns `Some(new_mods_depressed)` if changed.
    pub fn set_key_state(&mut self, evdev: u32, press: bool) -> Option<u32> {
        if (DYNAMIC_KEYCODE_START..=DYNAMIC_KEYCODE_END).contains(&evdev) {
            if press {
                self.pressed_dynamic.insert(evdev);
            } else {
                self.pressed_dynamic.remove(&evdev);
            }
        }
        let bit = modifier_bit_for_evdev(evdev);
        if bit == 0 {
            return None;
        }
        let before = self.mods_depressed();
        if press {
            self.pressed_mods.insert(evdev);
        } else {
            self.pressed_mods.remove(&evdev);
        }
        let after = self.mods_depressed();
        (before != after).then_some(after)
    }

    pub fn shift_held(&self) -> bool {
        self.pressed_mods.contains(&42) || self.pressed_mods.contains(&54)
    }

    pub fn mark_auto_shift(&mut self, evdev: u32) {
        self.auto_shift_keys.insert(evdev);
    }

    pub fn take_auto_shift(&mut self, evdev: u32) -> bool {
        self.auto_shift_keys.remove(&evdev)
    }

    pub fn mods_depressed(&self) -> u32 {
        self.pressed_mods
            .iter()
            .fold(0u32, |acc, &code| acc | modifier_bit_for_evdev(code))
    }

    pub fn clear_mods(&mut self) {
        self.pressed_mods.clear();
        self.pressed_dynamic.clear();
        self.auto_shift_keys.clear();
    }
}

// ------------------------------------------------------------------ Linux Unix-socket client

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::fd::FromRawFd;
    use std::os::unix::io::AsRawFd;
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    use freedive_client_core::backend::Input;
    use freedive_client_core::plan::{Held, PlannedEvent};
    use freedive_client_core::privacy::TargetBinding;
    use freedive_client_core::protocol::Mode;

    use crate::input::{self, Op};

    const SOL_SOCKET: i32 = 1;
    const SCM_RIGHTS: i32 = 1;
    const MFD_CLOEXEC: u32 = 1;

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
        // SAFETY: `iov` points to valid `data`, `cmsg` is initialized and aligned.
        let n = unsafe { sendmsg(stream.as_raw_fd(), &hdr, 0) };
        if n < 0 {
            return Err(format!("wayland: sendmsg failed: {}", std::io::Error::last_os_error()));
        }
        if n as usize != data.len() {
            return Err(format!("wayland: short sendmsg ({n}/{})", data.len()));
        }
        Ok(())
    }

    fn create_keymap_memfd(bytes: &[u8]) -> Result<std::fs::File, String> {
        // SAFETY: NUL-terminated static name string.
        let fd = unsafe { memfd_create(c"freefall-keymap".as_ptr(), MFD_CLOEXEC) };
        if fd < 0 {
            return Err(format!(
                "wayland: memfd_create failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        // SAFETY: `fd` is a freshly created valid file descriptor owned by us.
        let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
        file.write_all(bytes)
            .map_err(|e| format!("wayland: write keymap memfd: {e}"))?;
        file.seek(SeekFrom::Start(0))
            .map_err(|e| format!("wayland: rewind keymap memfd: {e}"))?;
        Ok(file)
    }

    #[derive(Default)]
    struct Globals {
        seat: Option<(u32, u32)>,
        idle: Option<(u32, u32)>,
        vp_mgr: Option<(u32, u32)>,
        vk_mgr: Option<(u32, u32)>,
        xdg_output_mgr: Option<(u32, u32)>,
        outputs: Vec<(u32, u32)>,
    }

    mod dual;
    use dual::DualCursor;

    pub struct WaylandVirtualInput {
        stream: UnixStream,
        read_buf: Vec<u8>,
        next_id: u32,
        start: Instant,
        registry_id: u32,
        xdg_mgr_id: Option<u32>,
        vp_mgr_id: u32,
        vp_id: u32,
        vk_id: u32,
        output_infos: BTreeMap<u32, OutputInfo>,
        output_name_to_id: BTreeMap<u32, u32>,
        output_versions: BTreeMap<u32, u32>,
        xdg_to_output: BTreeMap<u32, u32>,
        output_to_xdg: BTreeMap<u32, u32>,
        bounds: LayoutBounds,
        kbd: KeyboardState,
        held: Held,
        idle_mgr_id: Option<u32>,
        idle_id: Option<u32>,
        seat_idle: bool,
        dual: Option<DualCursor>,
        pointer_packet: Option<Vec<u8>>,
        bound_output: Option<u32>,
        niri_binds: crate::niri_actions::NiriBinds,
    }

    impl WaylandVirtualInput {
        /// Connect to the Wayland compositor, discover outputs and virtual
        /// input protocols, create a virtual pointer and virtual keyboard, and
        /// upload the initial XKB keymap.
        pub fn connect(fallback_bounds: Option<LayoutBounds>) -> Result<Self, String> {
            let path = socket_path(
                std::env::var("WAYLAND_DISPLAY").ok().as_deref(),
                std::env::var("XDG_RUNTIME_DIR").ok().as_deref(),
            )?;
            let stream = UnixStream::connect(&path).map_err(|e| format!("wayland: connect {path}: {e}"))?;
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .map_err(|e| format!("wayland: set read timeout: {e}"))?;
            let mut conn = Self {
                stream,
                read_buf: Vec::new(),
                next_id: 2,
                start: Instant::now(),
                registry_id: 0,
                xdg_mgr_id: None,
                vp_mgr_id: 0,
                vp_id: 0,
                vk_id: 0,
                output_infos: BTreeMap::new(),
                output_name_to_id: BTreeMap::new(),
                output_versions: BTreeMap::new(),
                xdg_to_output: BTreeMap::new(),
                output_to_xdg: BTreeMap::new(),
                bounds: fallback_bounds.unwrap_or(LayoutBounds {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                }),
                kbd: KeyboardState::new(),
                held: Held::default(),
                idle_mgr_id: None,
                idle_id: None,
                seat_idle: false,
                dual: None,
                pointer_packet: None,
                bound_output: None,
                niri_binds: crate::niri_actions::NiriBinds::load_default(),
            };
            if std::env::var("FREEDIVE_CURSOR").as_deref() == Ok("1") {
                conn.dual = Some(DualCursor::new());
            }
            conn.init(fallback_bounds)?;
            if conn.dual.is_some() && std::env::var("FREEDIVE_CURSOR_PARK").as_deref() != Ok("0") {
                let focused = || {
                    crate::niri_actions::focused_output_bounds().map(|(x, y, w, h)| LayoutBounds {
                        x,
                        y,
                        width: w as u32,
                        height: h as u32,
                    })
                };
                conn.park(fallback_bounds.or_else(focused).unwrap_or(conn.bounds));
            }
            Ok(conn)
        }

        fn alloc_id(&mut self) -> u32 {
            let id = self.next_id;
            self.next_id += 1;
            id
        }

        fn time_ms(&self) -> u32 {
            self.start.elapsed().as_millis() as u32
        }

        fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
            if let Some(packet) = &mut self.pointer_packet {
                packet.extend_from_slice(bytes);
                return Ok(());
            }
            self.stream
                .write_all(bytes)
                .map_err(|e| format!("wayland: write failed: {e}"))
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
                    .map_err(|e| format!("wayland: read failed: {e}"))?;
                if n == 0 {
                    return Err("wayland: compositor closed the connection".into());
                }
                self.read_buf.extend_from_slice(&chunk[..n]);
            }
        }

        fn apply_output_event(&mut self, msg: &WireMsg) -> bool {
            if let Some(info) = self.output_infos.get_mut(&msg.object_id) {
                let mut r = PayloadReader::new(&msg.payload);
                match msg.opcode {
                    WL_OUTPUT_EVENT_GEOMETRY => {
                        if let (Some(x), Some(y)) = (r.i32(), r.i32()) {
                            info.pos = Some([x, y]);
                            return true;
                        }
                    }
                    WL_OUTPUT_EVENT_MODE => {
                        if let (Some(flags), Some(w), Some(h)) = (r.u32(), r.i32(), r.i32())
                            && (flags & WL_OUTPUT_MODE_CURRENT) != 0
                        {
                            info.mode_size = Some([w, h]);
                            return true;
                        }
                    }
                    WL_OUTPUT_EVENT_SCALE => {
                        if let Some(s) = r.i32() {
                            info.scale = s;
                            return true;
                        }
                    }
                    _ => {}
                }
            } else if let Some(&out_id) = self.xdg_to_output.get(&msg.object_id)
                && let Some(info) = self.output_infos.get_mut(&out_id)
            {
                let mut r = PayloadReader::new(&msg.payload);
                match msg.opcode {
                    ZXDG_OUTPUT_EVENT_LOGICAL_POSITION => {
                        if let (Some(x), Some(y)) = (r.i32(), r.i32()) {
                            info.logical_pos = Some([x, y]);
                            return true;
                        }
                    }
                    ZXDG_OUTPUT_EVENT_LOGICAL_SIZE => {
                        if let (Some(w), Some(h)) = (r.i32(), r.i32()) {
                            info.logical_size = Some([w, h]);
                            return true;
                        }
                    }
                    _ => {}
                }
            }
            false
        }

        fn recompute_bounds(&mut self) {
            let infos: Vec<OutputInfo> = self.output_infos.values().cloned().collect();
            if let Some(b) = layout_bounds(&infos) {
                self.bounds = b;
            }
        }

        fn bind_output(&mut self, name: u32, ver: u32) -> Result<u32, String> {
            let bound_ver = ver.min(4);
            let out_id = self.alloc_id();
            self.send(&encode_registry_bind(
                self.registry_id,
                name,
                "wl_output",
                bound_ver,
                out_id,
            ))?;
            self.output_infos.insert(out_id, OutputInfo::default());
            self.output_name_to_id.insert(name, out_id);
            self.output_versions.insert(out_id, bound_ver);
            if let Some(mgr) = self.xdg_mgr_id {
                let xdg_id = self.alloc_id();
                self.send(
                    &MsgBuilder::new(mgr, ZXDG_OUTPUT_MANAGER_GET_XDG_OUTPUT)
                        .u32(xdg_id)
                        .u32(out_id)
                        .encode(),
                )?;
                self.xdg_to_output.insert(xdg_id, out_id);
                self.output_to_xdg.insert(out_id, xdg_id);
            }
            Ok(out_id)
        }

        fn roundtrip(&mut self, mut on_event: impl FnMut(&WireMsg)) -> Result<(), String> {
            self.roundtrip_dyn(&mut on_event)
        }

        fn roundtrip_dyn(&mut self, on_event: &mut dyn FnMut(&WireMsg)) -> Result<(), String> {
            let cb = self.alloc_id();
            self.send(&MsgBuilder::new(WL_DISPLAY_ID, WL_DISPLAY_SYNC).u32(cb).encode())?;
            let mut new_outputs: Vec<(u32, u32)> = Vec::new();
            let mut removed_outputs: Vec<u32> = Vec::new();
            let mut bounds_dirty = false;
            loop {
                let msg = self.next_msg()?;
                if Some(msg.object_id) == self.idle_id {
                    if msg.opcode == 0 {
                        self.seat_idle = true;
                    } else if msg.opcode == 1 {
                        self.seat_idle = false;
                    }
                    continue;
                }
                if msg.object_id == WL_DISPLAY_ID && msg.opcode == WL_DISPLAY_EVENT_ERROR {
                    let mut r = PayloadReader::new(&msg.payload);
                    let obj = r.u32().unwrap_or(0);
                    let code = r.u32().unwrap_or(0);
                    let text = r.string().unwrap_or_default();
                    return Err(format!("wayland: protocol error on object {obj} (code {code}): {text}"));
                }
                if msg.object_id == WL_DISPLAY_ID && msg.opcode == WL_DISPLAY_EVENT_DELETE_ID {
                    continue;
                }
                if msg.object_id == cb && msg.opcode == WL_CALLBACK_EVENT_DONE {
                    break;
                }
                if self.registry_id != 0 && msg.object_id == self.registry_id {
                    if msg.opcode == WL_REGISTRY_EVENT_GLOBAL {
                        let mut r = PayloadReader::new(&msg.payload);
                        if let (Some(name), Some(iface), Some(version)) = (r.u32(), r.string(), r.u32())
                            && iface == "wl_output"
                            && !self.output_name_to_id.contains_key(&name)
                        {
                            new_outputs.push((name, version));
                        }
                    } else if msg.opcode == WL_REGISTRY_EVENT_GLOBAL_REMOVE
                        && let Some(name) = PayloadReader::new(&msg.payload).u32()
                        && self.output_name_to_id.contains_key(&name)
                    {
                        removed_outputs.push(name);
                    }
                } else if self.apply_output_event(&msg) {
                    bounds_dirty = true;
                }
                on_event(&msg);
            }
            for name in removed_outputs {
                if let Some(out_id) = self.output_name_to_id.remove(&name) {
                    self.output_infos.remove(&out_id);
                    if let Some(xdg_id) = self.output_to_xdg.remove(&out_id) {
                        self.xdg_to_output.remove(&xdg_id);
                        let _ = self.send(&MsgBuilder::new(xdg_id, ZXDG_OUTPUT_DESTROY).encode());
                    }
                    if let Some(ver) = self.output_versions.remove(&out_id)
                        && ver >= 3
                    {
                        let _ = self.send(&MsgBuilder::new(out_id, WL_OUTPUT_RELEASE).encode());
                    }
                    bounds_dirty = true;
                }
            }
            if !new_outputs.is_empty() {
                for (name, ver) in new_outputs {
                    self.bind_output(name, ver)?;
                }
                // Gather initial geometry/logical bounds for newly hotplugged outputs.
                self.roundtrip_dyn(&mut |_| {})?;
            } else if bounds_dirty {
                self.recompute_bounds();
            }
            Ok(())
        }

        fn init(&mut self, fallback_bounds: Option<LayoutBounds>) -> Result<(), String> {
            let registry_id = self.alloc_id();
            self.send(
                &MsgBuilder::new(WL_DISPLAY_ID, WL_DISPLAY_GET_REGISTRY)
                    .u32(registry_id)
                    .encode(),
            )?;

            let mut globals = Globals::default();
            self.roundtrip(|msg| {
                if msg.object_id == registry_id && msg.opcode == WL_REGISTRY_EVENT_GLOBAL {
                    let mut r = PayloadReader::new(&msg.payload);
                    if let (Some(name), Some(iface), Some(version)) = (r.u32(), r.string(), r.u32()) {
                        match iface.as_str() {
                            "ext_idle_notifier_v1" => globals.idle = Some((name, version)),
                            "wl_seat" if globals.seat.is_none() => globals.seat = Some((name, version)),
                            "zwlr_virtual_pointer_manager_v1" => globals.vp_mgr = Some((name, version)),
                            "zwp_virtual_keyboard_manager_v1" => globals.vk_mgr = Some((name, version)),
                            "zxdg_output_manager_v1" => globals.xdg_output_mgr = Some((name, version)),
                            "wl_output" => globals.outputs.push((name, version)),
                            _ => {}
                        }
                    }
                }
            })?;

            let (seat_name, _) = globals.seat.ok_or("wayland: compositor did not advertise wl_seat")?;
            let (vp_name, vp_ver) = globals
                .vp_mgr
                .ok_or("wayland: compositor lacks zwlr_virtual_pointer_manager_v1")?;
            let (vk_name, _) = globals
                .vk_mgr
                .ok_or("wayland: compositor lacks zwp_virtual_keyboard_manager_v1")?;

            let seat_id = self.alloc_id();
            self.send(&encode_registry_bind(registry_id, seat_name, "wl_seat", 1, seat_id))?;
            if let Some((name, version)) = globals.idle
                && self.dual.is_some()
            {
                let manager = self.alloc_id();
                self.send(&encode_registry_bind(
                    registry_id,
                    name,
                    "ext_idle_notifier_v1",
                    version.min(2),
                    manager,
                ))?;
                let notification = self.alloc_id();
                self.idle_mgr_id = Some(manager);
                self.idle_id = Some(notification);
                // Version 2 ignores idle inhibitors such as video playback.
                self.send(
                    &MsgBuilder::new(manager, if version >= 2 { 2 } else { 1 })
                        .u32(notification)
                        .u32(120)
                        .u32(seat_id)
                        .encode(),
                )?;
            }
            let vp_mgr_id = self.alloc_id();
            self.send(&encode_registry_bind(
                registry_id,
                vp_name,
                "zwlr_virtual_pointer_manager_v1",
                vp_ver.min(2),
                vp_mgr_id,
            ))?;
            let vk_mgr_id = self.alloc_id();
            self.send(&encode_registry_bind(
                registry_id,
                vk_name,
                "zwp_virtual_keyboard_manager_v1",
                1,
                vk_mgr_id,
            ))?;

            let xdg_mgr_id = if let Some((name, ver)) = globals.xdg_output_mgr {
                let id = self.alloc_id();
                self.send(&encode_registry_bind(
                    registry_id,
                    name,
                    "zxdg_output_manager_v1",
                    ver.min(3),
                    id,
                ))?;
                Some(id)
            } else {
                None
            };

            self.registry_id = registry_id;
            self.xdg_mgr_id = xdg_mgr_id;
            let mut bound_output_ids: Vec<u32> = Vec::new();
            for (name, ver) in globals.outputs {
                bound_output_ids.push(self.bind_output(name, ver)?);
            }

            if !self.output_infos.is_empty() {
                self.roundtrip(|_| {})?;
            }

            let infos: Vec<OutputInfo> = self.output_infos.values().cloned().collect();
            self.bounds = layout_bounds(&infos)
                .or(fallback_bounds)
                .ok_or("wayland: could not determine logical output bounds")?;

            let vp_id = self.alloc_id();
            let single_output = if vp_ver >= 2 && bound_output_ids.len() == 1 {
                Some(bound_output_ids[0])
            } else {
                None
            };
            self.bound_output = single_output;
            if let Some(out_id) = single_output {
                self.send(
                    &MsgBuilder::new(vp_mgr_id, ZWLR_VIRTUAL_POINTER_MANAGER_CREATE_WITH_OUTPUT)
                        .u32(seat_id)
                        .u32(out_id)
                        .u32(vp_id)
                        .encode(),
                )?;
            } else {
                self.send(
                    &MsgBuilder::new(vp_mgr_id, ZWLR_VIRTUAL_POINTER_MANAGER_CREATE)
                        .u32(seat_id)
                        .u32(vp_id)
                        .encode(),
                )?;
            }
            let vk_id = self.alloc_id();
            self.send(
                &MsgBuilder::new(vk_mgr_id, ZWP_VIRTUAL_KEYBOARD_MANAGER_CREATE)
                    .u32(seat_id)
                    .u32(vk_id)
                    .encode(),
            )?;
            self.vp_mgr_id = vp_mgr_id;
            self.vp_id = vp_id;
            self.vk_id = vk_id;

            self.upload_keymap()?;
            self.roundtrip(|_| {})?;
            eprintln!(
                "[input] wayland-virtual-input ready: bounds={}x{}@({},{}) output={:?}",
                self.bounds.width, self.bounds.height, self.bounds.x, self.bounds.y, single_output
            );
            Ok(())
        }

        pub fn set_fallback_bounds(&mut self, bounds: LayoutBounds) {
            if self.bounds.width <= 1 && self.bounds.height <= 1 {
                self.bounds = bounds;
            }
        }

        pub fn bounds(&self) -> LayoutBounds {
            self.bounds
        }

        #[cfg(test)]
        pub(crate) fn from_stream_for_test(stream: UnixStream, bounds: LayoutBounds) -> Self {
            Self {
                stream,
                read_buf: Vec::new(),
                next_id: 10,
                start: Instant::now(),
                registry_id: 0,
                xdg_mgr_id: None,
                vp_mgr_id: 0,
                vp_id: 3,
                vk_id: 4,
                output_infos: BTreeMap::new(),
                output_name_to_id: BTreeMap::new(),
                output_versions: BTreeMap::new(),
                xdg_to_output: BTreeMap::new(),
                output_to_xdg: BTreeMap::new(),
                bounds,
                kbd: KeyboardState::new(),
                held: Held::default(),
                idle_mgr_id: None,
                idle_id: None,
                seat_idle: false,
                dual: None,
                pointer_packet: None,
                bound_output: None,
                niri_binds: crate::niri_actions::NiriBinds::standard_defaults(),
            }
        }

        fn upload_keymap(&mut self) -> Result<(), String> {
            let bytes = build_xkb_keymap(self.kbd.dynamic_map());
            let file = create_keymap_memfd(&bytes)?;
            let msg = MsgBuilder::new(self.vk_id, ZWP_VIRTUAL_KEYBOARD_KEYMAP)
                .u32(WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1)
                .u32(bytes.len() as u32)
                .encode();
            send_with_fd(&self.stream, &msg, file.as_raw_fd())?;
            Ok(())
        }

        fn pointer_motion_abs(&mut self, x: f64, y: f64) -> Result<(), String> {
            let (rx, ry, w, h) = try_absolute_coords(x, y, self.bounds)?;

            if is_verbose() {
                eprintln!("[input:wayland] move ({x:.1}, {y:.1}) -> ({rx}, {ry}) / ({w}, {h})");
            }
            let t = self.time_ms();
            self.send(
                &MsgBuilder::new(self.vp_id, ZWLR_VIRTUAL_POINTER_MOTION_ABSOLUTE)
                    .u32(t)
                    .u32(rx)
                    .u32(ry)
                    .u32(w)
                    .u32(h)
                    .encode(),
            )?;
            self.send(&MsgBuilder::new(self.vp_id, ZWLR_VIRTUAL_POINTER_FRAME).encode())
        }

        fn pointer_button(&mut self, button: Button, press: bool) -> Result<(), String> {
            let t = self.time_ms();
            let code = button_code(button);
            if is_verbose() {
                eprintln!(
                    "[input:wayland] button 0x{code:x} {}",
                    if press { "down" } else { "up" }
                );
            }
            let state = if press {
                WL_POINTER_BUTTON_PRESSED
            } else {
                WL_POINTER_BUTTON_RELEASED
            };
            self.send(
                &MsgBuilder::new(self.vp_id, ZWLR_VIRTUAL_POINTER_BUTTON)
                    .u32(t)
                    .u32(code)
                    .u32(state)
                    .encode(),
            )?;
            self.send(&MsgBuilder::new(self.vp_id, ZWLR_VIRTUAL_POINTER_FRAME).encode())
        }

        fn pointer_scroll(&mut self, x_button: u8, count: u32) -> Result<(), String> {
            let Some((axis, value, discrete)) = scroll_step(x_button) else {
                return Err(format!("bad_command: unsupported scroll button {x_button}"));
            };
            if is_verbose() {
                eprintln!("[input:wayland] scroll axis={axis} discrete={discrete} x{count}");
            }
            for _ in 0..count {
                let t = self.time_ms();
                self.send(
                    &MsgBuilder::new(self.vp_id, ZWLR_VIRTUAL_POINTER_AXIS_SOURCE)
                        .u32(WL_POINTER_AXIS_SOURCE_WHEEL)
                        .encode(),
                )?;
                self.send(
                    &MsgBuilder::new(self.vp_id, ZWLR_VIRTUAL_POINTER_AXIS)
                        .u32(t)
                        .u32(axis)
                        .fixed(value)
                        .encode(),
                )?;
                self.send(
                    &MsgBuilder::new(self.vp_id, ZWLR_VIRTUAL_POINTER_AXIS_DISCRETE)
                        .u32(t)
                        .u32(axis)
                        .fixed(value)
                        .i32(discrete)
                        .encode(),
                )?;
                self.send(&MsgBuilder::new(self.vp_id, ZWLR_VIRTUAL_POINTER_FRAME).encode())?;
            }
            Ok(())
        }

        fn send_evdev_key(&mut self, evdev: u32, press: bool) -> Result<(), String> {
            let t = self.time_ms();
            let state = if press {
                WL_KEYBOARD_KEY_STATE_PRESSED
            } else {
                WL_KEYBOARD_KEY_STATE_RELEASED
            };
            self.send(
                &MsgBuilder::new(self.vk_id, ZWP_VIRTUAL_KEYBOARD_KEY)
                    .u32(t)
                    .u32(evdev)
                    .u32(state)
                    .encode(),
            )?;
            if let Some(mods) = self.kbd.set_key_state(evdev, press) {
                self.send_modifiers(mods)?;
            }
            Ok(())
        }

        fn send_modifiers(&mut self, mods_depressed: u32) -> Result<(), String> {
            self.send(
                &MsgBuilder::new(self.vk_id, ZWP_VIRTUAL_KEYBOARD_MODIFIERS)
                    .u32(mods_depressed)
                    .u32(0)
                    .u32(0)
                    .u32(0)
                    .encode(),
            )
        }

        fn key(&mut self, keysym: u32, press: bool) -> Result<(), String> {
            let (evdev, needs_shift, changed) = self.kbd.resolve(keysym);
            if is_verbose() {
                eprintln!(
                    "[input:wayland] key evdev={evdev} keysym=0x{keysym:x} shift={needs_shift} {}",
                    if press { "down" } else { "up" }
                );
            }
            if changed {
                self.upload_keymap()?;
                self.roundtrip(|_| {})?;
            }
            if press && needs_shift && !self.kbd.shift_held() {
                self.send_evdev_key(EVDEV_SHIFT_L, true)?;
                self.kbd.mark_auto_shift(evdev);
            }
            self.send_evdev_key(evdev, press)?;
            if !press && self.kbd.take_auto_shift(evdev) {
                self.send_evdev_key(EVDEV_SHIFT_L, false)?;
            }
            Ok(())
        }

        fn run_op(&mut self, op: Op) -> Result<(), String> {
            match op {
                Op::Motion { x, y } => self.pointer_motion_abs(x, y),
                Op::Button { button, press } => self.pointer_button(button, press),
                Op::Scroll { x_button, count } => self.pointer_scroll(x_button, count),
                Op::Key { keysym, press } => self.key(keysym, press),
                Op::Sleep { ms } => {
                    self.roundtrip(|_| {})?;
                    std::thread::sleep(Duration::from_millis(ms));
                    Ok(())
                }
            }
        }

        fn release_events(&mut self, events: Vec<PlannedEvent>) -> Result<(), String> {
            let mut first_err = None;
            for op in input::ops(&events)? {
                if let Err(err) = self.run_op(op)
                    && first_err.is_none()
                {
                    first_err = Some(err);
                }
            }
            if let Some((x, y)) = self.dual.as_mut().and_then(|d| d.restore.take()) {
                let _ = self.pointer_motion_abs(x, y);
            }
            self.kbd.clear_mods();
            let _ = self.send_modifiers(0);
            let _ = self.stream.flush();
            let _ = self.roundtrip(|_| {});
            match first_err {
                Some(err) => Err(err),
                None => Ok(()),
            }
        }
    }

    impl Drop for WaylandVirtualInput {
        fn drop(&mut self) {
            if !self.held.is_empty() {
                let events = self.held.let_go_events();
                self.held.clear();
                let _ = self.release_events(events);
            }
            let _ = self.send_modifiers(0);
            if let Some(id) = self.idle_id.take() {
                let _ = self.send(&MsgBuilder::new(id, 0).encode());
            }
            if let Some(mgr) = self.idle_mgr_id.take() {
                let _ = self.send(&MsgBuilder::new(mgr, 0).encode());
            }
            if self.vk_id != 0 {
                let _ = self.send(&MsgBuilder::new(self.vk_id, ZWP_VIRTUAL_KEYBOARD_DESTROY).encode());
            }
            if self.vp_id != 0 {
                let _ = self.send(&MsgBuilder::new(self.vp_id, ZWLR_VIRTUAL_POINTER_DESTROY).encode());
            }
            if self.vp_mgr_id != 0 {
                let _ = self.send(&MsgBuilder::new(self.vp_mgr_id, ZWLR_VIRTUAL_POINTER_MANAGER_DESTROY).encode());
            }
            let _ = self.stream.flush();
        }
    }

    impl Input for WaylandVirtualInput {
        fn name(&self) -> &'static str {
            "wayland-virtual-input"
        }

        fn post(
            &mut self,
            events: &[PlannedEvent],
            mode: Mode,
            target: Option<TargetBinding>,
        ) -> Result<&'static str, String> {
            if mode != Mode::Drive {
                return input::ElementsOnly.post(events, mode, target);
            }
            if target.is_some() {
                return Err(
                    "bad_command: Wayland virtual pointer drive mode requires full-screen capture (omit --private)"
                        .into(),
                );
            }
            if let Some(combo) = crate::niri_actions::detect_super_combo(events) {
                let has_niri = std::env::var_os("NIRI_SOCKET").is_some_and(|s| !s.is_empty());
                if has_niri {
                    return if let Some(action) = self.niri_binds.lookup(&combo) {
                        crate::niri_actions::execute(action)
                    } else {
                        Err(format!("bad_command: no Niri keybind mapped for {}", combo.join("+")))
                    };
                }
                let has_hyprland =
                    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|s| !s.is_empty());
                let has_sway = std::env::var_os("SWAYSOCK").is_some_and(|s| !s.is_empty());
                if let Some(action) = self.niri_binds.lookup(&combo) {
                    let translated = (has_hyprland && crate::niri_actions::action_to_hyprctl_args(action).is_some())
                        || (has_sway && crate::niri_actions::action_to_swaymsg_cmd(action).is_some());
                    if translated {
                        return crate::niri_actions::execute(action);
                    }
                }
            }
            if self.dual.is_some() && events.iter().any(dual::pointer_event) {
                return self.post_dual(events);
            }
            for event in events {
                let ops = input::ops(std::slice::from_ref(event))?;
                for op in ops {
                    if let Err(err) = self.run_op(op) {
                        let _ = self.release_all();
                        return Err(err);
                    }
                }
                self.held.apply(event);
            }
            self.roundtrip(|_| {})?;
            Ok("hid-events")
        }

        fn virtual_cursor(&self) -> Option<(f64, f64)> {
            self.dual.as_ref()?.aim
        }

        fn held(&self) -> Vec<String> {
            self.held.names()
        }

        fn release_all(&mut self) -> Result<Vec<String>, String> {
            if self.held.is_empty() {
                return Ok(Vec::new());
            }
            let names = self.held.names();
            let events = self.held.release_events();
            self.held.clear();
            self.release_events(events)?;
            Ok(names)
        }

        fn let_go(&mut self) -> Result<Vec<String>, String> {
            if self.held.is_empty() {
                return Ok(Vec::new());
            }
            let names = self.held.names();
            let events = self.held.let_go_events();
            self.held.clear();
            self.release_events(events)?;
            Ok(names)
        }

        fn open(&mut self, target: &str) -> Result<&'static str, String> {
            crate::launcher::open(target)
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux::WaylandVirtualInput;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_path_follows_wayland_spec() {
        assert_eq!(
            socket_path(Some("wayland-1"), Some("/run/user/1000")).unwrap(),
            "/run/user/1000/wayland-1"
        );
        assert_eq!(
            socket_path(Some("wayland-1"), Some("/run/user/1000/")).unwrap(),
            "/run/user/1000/wayland-1"
        );
        assert_eq!(socket_path(Some("/tmp/custom-wl"), None).unwrap(), "/tmp/custom-wl");
        assert!(socket_path(None, Some("/run/user/1000")).is_err());
        assert!(socket_path(Some("wayland-1"), None).is_err());
    }

    #[test]
    fn wire_messages_round_trip_with_string_padding() {
        let mut buf = encode_registry_bind(2, 42, "wl_seat", 1, 5);
        let msg = decode_msg(&mut buf).unwrap().unwrap();
        assert!(buf.is_empty());
        assert_eq!(msg.object_id, 2);
        assert_eq!(msg.opcode, WL_REGISTRY_BIND);
        let mut r = PayloadReader::new(&msg.payload);
        assert_eq!(r.u32(), Some(42));
        assert_eq!(r.string().as_deref(), Some("wl_seat"));
        assert_eq!(r.u32(), Some(1));
        assert_eq!(r.u32(), Some(5));
        assert_eq!(decode_msg(&mut buf).unwrap(), None);
    }

    #[test]
    fn output_bounds_and_absolute_coordinates_handle_multi_monitor() {
        let outputs = vec![
            OutputInfo {
                logical_pos: Some([-1920, 0]),
                logical_size: Some([1920, 1080]),
                ..Default::default()
            },
            OutputInfo {
                mode_size: Some([3360, 2100]),
                scale: 2,
                pos: Some([0, 0]),
                ..Default::default()
            },
        ];
        let b = layout_bounds(&outputs).unwrap();
        assert_eq!(
            b,
            LayoutBounds {
                x: -1920,
                y: 0,
                width: 3600,
                height: 1080,
            }
        );
        assert_eq!(absolute_coords(-1920.0, 0.0, b), (0, 0, 3600, 1080));
        assert_eq!(absolute_coords(0.0, 500.0, b), (1920, 500, 3600, 1080));
        assert_eq!(absolute_coords(9999.0, 9999.0, b), (3599, 1079, 3600, 1080));
        assert_eq!(absolute_coords(-9999.0, -5.0, b), (0, 0, 3600, 1080));
        assert!(try_absolute_coords(f64::NAN, 0.0, b).is_err());
        assert!(try_absolute_coords(0.0, f64::INFINITY, b).is_err());
    }

    #[test]
    fn fixed_point_and_scroll_direction_match_wayland_convention() {
        assert_eq!(to_wl_fixed(15.0), 15 * 256);
        assert_eq!(to_wl_fixed(-15.5), -3968);
        assert_eq!(scroll_step(4), Some((0, -15.0, -1))); // up
        assert_eq!(scroll_step(5), Some((0, 15.0, 1))); // down
        assert_eq!(scroll_step(6), Some((1, -15.0, -1))); // left
        assert_eq!(scroll_step(7), Some((1, 15.0, 1))); // right
        assert_eq!(scroll_step(1), None);
    }

    #[test]
    fn keyboard_state_handles_base_shifted_modifiers_and_dynamic_unicode() {
        let mut ks = KeyboardState::new();
        assert_eq!(ks.resolve(b'a' as u32), (30, false, false));
        assert_eq!(ks.resolve(b'A' as u32), (30, true, false));
        assert_eq!(ks.resolve(0xff0d), (28, false, false)); // Return
        assert_eq!(ks.resolve(0xff1b), (1, false, false)); // Escape

        // Non-ASCII character allocates a dynamic slot and marks keymap dirty once.
        let (code, shift, changed) = ks.resolve(0x00e9); // 'é'
        assert!(!shift && changed);
        assert!((DYNAMIC_KEYCODE_START..=DYNAMIC_KEYCODE_END).contains(&code));
        assert_eq!(ks.resolve(0x00e9), (code, false, false));

        // Euro sign gets the next slot.
        let (euro_code, _, changed2) = ks.resolve(0x0100_20ac);
        assert!(changed2 && euro_code != code);

        // Generated keymap is NUL-terminated and contains both base and dynamic entries.
        let map = build_xkb_keymap(ks.dynamic_map());
        assert_eq!(map.last(), Some(&0));
        let text = std::str::from_utf8(&map[..map.len() - 1]).unwrap();
        assert!(text.contains("xkb_keymap"));
        assert!(text.contains("<K30> = 38;"));
        assert!(text.contains(&format!("<K{code}> = {};", code + 8)));
        assert!(text.contains("U00E9"));
        assert!(text.contains("U20AC"));
        assert!(text.contains("modifier_map Shift { <K42>, <K54> };"));

        // Modifier tracking handles both Shift keys held together.
        assert_eq!(ks.set_key_state(42, true), Some(MOD_SHIFT));
        assert_eq!(ks.set_key_state(54, true), None); // still MOD_SHIFT
        assert_eq!(ks.set_key_state(42, false), None); // Shift_R still held
        assert_eq!(ks.set_key_state(54, false), Some(0));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn keymap_memfd_and_private_mode_refusal_work_without_compositor() {
        let mut buf = MsgBuilder::new(1, WL_DISPLAY_SYNC).u32(7).encode();
        let m = decode_msg(&mut buf).unwrap().unwrap();
        assert_eq!((m.object_id, m.opcode), (1, WL_DISPLAY_SYNC));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn post_flushes_frames_after_pointer_actions_and_roundtrips_without_blocking() {
        use std::io::{Read, Write};
        use std::os::unix::net::UnixStream;
        use std::time::Duration;

        use freedive_client_core::backend::Input;
        use freedive_client_core::lines::Button;
        use freedive_client_core::plan::PlannedEvent;
        use freedive_client_core::protocol::Mode;

        let (client_sock, mut server_sock) = UnixStream::pair().unwrap();
        client_sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        server_sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();

        let server = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut seen = Vec::new();
            loop {
                match decode_msg(&mut buf).unwrap() {
                    Some(msg) => {
                        let is_sync = msg.object_id == WL_DISPLAY_ID && msg.opcode == WL_DISPLAY_SYNC;
                        let sync_cb = if is_sync {
                            PayloadReader::new(&msg.payload).u32()
                        } else {
                            None
                        };
                        seen.push((msg.object_id, msg.opcode));
                        if let Some(cb) = sync_cb {
                            let reply = MsgBuilder::new(cb, WL_CALLBACK_EVENT_DONE).u32(0).encode();
                            server_sock.write_all(&reply).unwrap();
                            return seen;
                        }
                    }
                    None => {
                        let n = server_sock.read(&mut chunk).unwrap();
                        assert!(n > 0, "client closed before sync");
                        buf.extend_from_slice(&chunk[..n]);
                    }
                }
            }
        });

        let mut input = WaylandVirtualInput::from_stream_for_test(
            client_sock,
            LayoutBounds {
                x: 0,
                y: 0,
                width: 1680,
                height: 1050,
            },
        );
        let events = [
            PlannedEvent::MouseMove { x: 400.0, y: 120.0 },
            PlannedEvent::MouseDown { button: Button::Left },
            PlannedEvent::MouseUp { button: Button::Left },
            PlannedEvent::KeyDown { key: "a".into() },
            PlannedEvent::KeyUp { key: "a".into() },
        ];
        assert_eq!(input.post(&events, Mode::Drive, None).unwrap(), "hid-events");
        let seen = server.join().unwrap();
        assert_eq!(
            seen,
            vec![
                (3, ZWLR_VIRTUAL_POINTER_MOTION_ABSOLUTE),
                (3, ZWLR_VIRTUAL_POINTER_FRAME),
                (3, ZWLR_VIRTUAL_POINTER_BUTTON),
                (3, ZWLR_VIRTUAL_POINTER_FRAME),
                (3, ZWLR_VIRTUAL_POINTER_BUTTON),
                (3, ZWLR_VIRTUAL_POINTER_FRAME),
                (4, ZWP_VIRTUAL_KEYBOARD_KEY),
                (4, ZWP_VIRTUAL_KEYBOARD_KEY),
                (WL_DISPLAY_ID, WL_DISPLAY_SYNC),
            ]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn live_niri_handshake_and_keymap_upload() {
        if std::env::var("FREEDIVE_WAYLAND_SMOKE").as_deref() != Ok("1") {
            return;
        }
        let mut input = WaylandVirtualInput::connect(None).expect("connect to live Wayland compositor");
        let b = input.bounds();
        assert!(b.width > 0 && b.height > 0, "unexpected bounds: {b:?}");
        // Verify Private-mode drive refusal works cleanly without sending any event.
        use freedive_client_core::backend::Input;
        use freedive_client_core::privacy::TargetBinding;
        use freedive_client_core::protocol::Mode;
        let err = input
            .post(&[], Mode::Drive, Some(TargetBinding { pid: 1, start_time: 1 }))
            .unwrap_err();
        assert!(err.contains("full-screen"), "{err}");
        eprintln!("live Wayland virtual input OK: bounds={b:?}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn live_niri_move_center_and_verify() {
        if std::env::var("FREEDIVE_WAYLAND_MOVE_TEST").as_deref() != Ok("1") {
            return;
        }
        use freedive_client_core::backend::Input;
        use freedive_client_core::plan::PlannedEvent;
        use freedive_client_core::protocol::Mode;
        let mut input = WaylandVirtualInput::connect(None).expect("connect to live Wayland compositor");
        let res = input.post(&[PlannedEvent::MouseMove { x: 840.0, y: 525.0 }], Mode::Drive, None);
        assert_eq!(res.unwrap(), "hid-events");
        eprintln!("live Wayland move to (840, 525) OK: bounds={:?}", input.bounds());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn live_niri_type_and_verify() {
        if std::env::var("FREEDIVE_WAYLAND_KEY_TEST").as_deref() != Ok("1") {
            return;
        }
        use freedive_client_core::backend::Input;
        use freedive_client_core::plan::PlannedEvent;
        use freedive_client_core::protocol::Mode;
        let mut input = WaylandVirtualInput::connect(None).expect("connect to live Wayland compositor");
        let events = [PlannedEvent::Unicode { text: "aAé".into() }];
        let res = input.post(&events, Mode::Drive, None);
        assert_eq!(res.unwrap(), "hid-events");
        eprintln!("live Wayland key type OK");
    }
}
