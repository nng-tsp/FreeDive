//! Niri compositor keybind parser (`~/.config/niri/config.kdl` + `include`s)
//! and IPC action executor (`niri msg action ...`).
//!
//! Because Niri ignores `zwp_virtual_keyboard_v1` for compositor keybindings
//! (`Mod+...` / `Super+...`), `WaylandVirtualInput` intercepts any `press`
//! chord containing `super`/`cmd`/`win`/`mod` and dispatches the matching
//! Niri action over IPC instead.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use freedive_client_core::plan::PlannedEvent;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NiriAction {
    /// `niri msg action <verb> [args...]`
    Action(Vec<String>),
    /// `niri msg action spawn -- <argv...>`
    Spawn(Vec<String>),
    /// `niri msg action spawn-sh -- <cmd>`
    SpawnSh(String),
}

/// Canonicalize a single key name for chord matching.
pub fn normalize_key(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "super" | "cmd" | "win" | "meta" | "mod" | "logo" | "super_l" | "super_r" | "rightcmd" => "mod".into(),
        "ctrl" | "control" | "control_l" | "control_r" | "rightcontrol" => "ctrl".into(),
        "alt" | "option" | "alt_l" | "alt_r" | "rightoption" => "alt".into(),
        "shift" | "shift_l" | "shift_r" | "rightshift" => "shift".into(),
        "enter" | "return" => "return".into(),
        "esc" | "escape" => "escape".into(),
        "backspace" => "backspace".into(),
        "delete" | "forwarddelete" => "delete".into(),
        "page_up" | "pageup" | "prior" => "pageup".into(),
        "page_down" | "pagedown" | "next" => "pagedown".into(),
        "bracketleft" | "[" => "bracketleft".into(),
        "bracketright" | "]" => "bracketright".into(),
        "comma" | "," => "comma".into(),
        "period" | "." => "period".into(),
        "minus" | "-" => "minus".into(),
        "equal" | "=" => "equal".into(),
        other => other.to_string(),
    }
}

/// Canonical chord string: sorted modifiers (`alt`, `ctrl`, `mod`, `shift`) + main key.
pub fn canonical_combo<S: AsRef<str>>(keys: &[S]) -> String {
    let mut mods: Vec<String> = Vec::new();
    let mut rest: Vec<String> = Vec::new();
    for k in keys {
        let n = normalize_key(k.as_ref());
        if matches!(n.as_str(), "alt" | "ctrl" | "mod" | "shift") {
            if !mods.contains(&n) {
                mods.push(n);
            }
        } else if !n.is_empty() {
            rest.push(n);
        }
    }
    mods.sort();
    mods.extend(rest);
    mods.join("+")
}

/// Canonicalize a KDL bind key string like `"Mod+CTRL+1"` -> `"ctrl+mod+1"`.
pub fn canonical_bind_str(bind: &str) -> String {
    let parts: Vec<&str> = bind.split('+').collect();
    canonical_combo(&parts)
}

/// Detect a `press` chord containing a Super/Mod key inside a `PlannedEvent` slice.
pub fn detect_super_combo(events: &[PlannedEvent]) -> Option<Vec<String>> {
    if events.is_empty() {
        return None;
    }
    let mut downs: Vec<String> = Vec::new();
    let mut ups: Vec<String> = Vec::new();
    let mut seen_up = false;
    for ev in events {
        match ev {
            PlannedEvent::KeyDown { key } if !seen_up => downs.push(key.clone()),
            PlannedEvent::KeyUp { key } => {
                seen_up = true;
                ups.push(key.clone());
            }
            _ => return None,
        }
    }
    if downs.is_empty() || downs.len() != ups.len() {
        return None;
    }
    let has_mod = downs.iter().any(|k| normalize_key(k) == "mod");
    if !has_mod {
        return None;
    }
    Some(downs)
}

/// Loaded Niri keybind table (from `~/.config/niri/config.kdl` + defaults).
#[derive(Debug, Clone, Default)]
pub struct NiriBinds {
    binds: HashMap<String, NiriAction>,
}

impl NiriBinds {
    /// Standard Niri defaults, overridden by `~/.config/niri/config.kdl` (and
    /// any `include "..."` files it references).
    pub fn load_default() -> Self {
        let mut table = Self::standard_defaults();
        if let Some(cfg_path) = default_config_path() {
            let mut visited = HashSet::new();
            table.load_file_recursive(&cfg_path, 0, &mut visited);
        }
        table
    }

    pub fn standard_defaults() -> Self {
        let mut b = HashMap::new();
        let mut ins = |combo: &str, act: NiriAction| {
            b.insert(canonical_bind_str(combo), act);
        };
        for n in 1..=9 {
            let ns = n.to_string();
            ins(
                &format!("Mod+{n}"),
                NiriAction::Action(vec!["focus-workspace".into(), ns.clone()]),
            );
            ins(
                &format!("Mod+Ctrl+{n}"),
                NiriAction::Action(vec!["move-column-to-workspace".into(), ns.clone()]),
            );
            ins(
                &format!("Mod+Shift+{n}"),
                NiriAction::Action(vec!["move-window-to-workspace".into(), ns]),
            );
        }
        for (combo, verb) in [
            ("Mod+O", "toggle-overview"),
            ("Mod+Q", "close-window"),
            ("Mod+F", "maximize-column"),
            ("Mod+Shift+F", "fullscreen-window"),
            ("Mod+T", "toggle-window-floating"),
            ("Mod+C", "center-column"),
            ("Mod+R", "switch-preset-column-width"),
            ("Mod+W", "toggle-column-tabbed-display"),
            ("Mod+H", "focus-column-left"),
            ("Mod+Left", "focus-column-left"),
            ("Mod+L", "focus-column-right"),
            ("Mod+Right", "focus-column-right"),
            ("Mod+K", "focus-window-up"),
            ("Mod+Up", "focus-window-up"),
            ("Mod+J", "focus-window-down"),
            ("Mod+Down", "focus-window-down"),
            ("Mod+Ctrl+H", "move-column-left"),
            ("Mod+Ctrl+Left", "move-column-left"),
            ("Mod+Ctrl+L", "move-column-right"),
            ("Mod+Ctrl+Right", "move-column-right"),
            ("Mod+Ctrl+K", "move-window-up"),
            ("Mod+Ctrl+Up", "move-window-up"),
            ("Mod+Ctrl+J", "move-window-down"),
            ("Mod+Ctrl+Down", "move-window-down"),
            ("Mod+PageUp", "focus-workspace-up"),
            ("Mod+PageDown", "focus-workspace-down"),
            ("Mod+Tab", "focus-workspace-previous"),
            ("Mod+Comma", "consume-window-into-column"),
            ("Mod+Period", "expel-window-from-column"),
            ("Mod+Shift+Left", "focus-monitor-left"),
            ("Mod+Shift+Right", "focus-monitor-right"),
        ] {
            ins(combo, NiriAction::Action(vec![verb.into()]));
        }
        Self { binds: b }
    }

    pub fn lookup<S: AsRef<str>>(&self, keys: &[S]) -> Option<&NiriAction> {
        let key = canonical_combo(keys);
        self.binds.get(&key)
    }

    pub fn parse_kdl_str(&mut self, text: &str) {
        let cleaned = strip_kdl_comments(text);
        let mut pos = 0usize;
        let bytes = cleaned.as_bytes();
        while let Some(idx) = find_binds_block(&cleaned[pos..]) {
            let block_start = pos + idx;
            let Some((inner, next_pos)) = extract_braced(&cleaned, block_start) else {
                break;
            };
            self.parse_binds_inner(inner);
            pos = next_pos;
            if pos >= bytes.len() {
                break;
            }
        }
    }

    fn parse_binds_inner(&mut self, inner: &str) {
        let mut pos = 0usize;
        while pos < inner.len() {
            let rest = &inner[pos..];
            let Some(open_rel) = rest.find('{') else {
                break;
            };
            let header = rest[..open_rel].trim();
            let Some((body, next_rel)) = extract_braced(rest, open_rel) else {
                break;
            };
            pos += next_rel;
            let Some(bind_tok) = header.split_whitespace().next() else {
                continue;
            };
            // Skip wheel binds or non-key entries.
            if bind_tok.to_ascii_lowercase().contains("wheel") {
                continue;
            }
            if let Some(action) = parse_action_body(body) {
                self.binds.insert(canonical_bind_str(bind_tok), action);
            }
        }
    }

    fn load_file_recursive(&mut self, path: &Path, depth: u8, visited: &mut HashSet<PathBuf>) {
        if depth > 4 {
            return;
        }
        let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if !visited.insert(canon) {
            return;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        for inc in parse_kdl_includes(&text) {
            let inc_path = if Path::new(&inc).is_absolute() {
                PathBuf::from(inc)
            } else {
                parent.join(inc)
            };
            self.load_file_recursive(&inc_path, depth + 1, visited);
        }
        self.parse_kdl_str(&text);
    }
}

fn default_config_path() -> Option<PathBuf> {
    if let Some(cfg) = std::env::var_os("XDG_CONFIG_HOME").filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(cfg).join("niri").join("config.kdl"));
    }
    std::env::var_os("HOME")
        .filter(|s| !s.is_empty())
        .map(|h| PathBuf::from(h).join(".config").join("niri").join("config.kdl"))
}

fn strip_kdl_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut in_quote = false;
    let mut escaped = false;
    let mut block_depth = 0usize;

    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();

        if block_depth > 0 {
            if c == '/' && next == Some('*') {
                block_depth += 1;
                i += 2;
            } else if c == '*' && next == Some('/') {
                block_depth -= 1;
                i += 2;
            } else {
                if c == '\n' {
                    out.push('\n');
                }
                i += 1;
            }
            continue;
        }

        if escaped {
            out.push(c);
            escaped = false;
            i += 1;
            continue;
        }
        if c == '\\' && in_quote {
            out.push(c);
            escaped = true;
            i += 1;
            continue;
        }
        if c == '"' {
            in_quote = !in_quote;
            out.push(c);
            i += 1;
            continue;
        }
        if !in_quote && c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if !in_quote && c == '/' && next == Some('*') {
            block_depth = 1;
            i += 2;
            continue;
        }
        if !in_quote && c == '/' && next == Some('-') {
            i = skip_slashdash_node(&chars, i + 2, &mut out);
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Skip the single KDL node following a `/-` slashdash comment, preserving newlines.
fn skip_slashdash_node(chars: &[char], mut i: usize, out: &mut String) -> usize {
    let mut in_quote = false;
    let mut escaped = false;
    let mut brace_depth = 0usize;
    let mut block_depth = 0usize;
    let mut seen_token = false;

    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();

        if block_depth > 0 {
            if c == '/' && next == Some('*') {
                block_depth += 1;
                i += 2;
            } else if c == '*' && next == Some('/') {
                block_depth -= 1;
                i += 2;
            } else {
                if c == '\n' {
                    out.push('\n');
                }
                i += 1;
            }
            continue;
        }
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if c == '\\' && in_quote {
            escaped = true;
            i += 1;
            continue;
        }
        if c == '"' {
            seen_token = true;
            in_quote = !in_quote;
            i += 1;
            continue;
        }
        if !in_quote {
            if c == '/' && next == Some('*') {
                block_depth = 1;
                i += 2;
                continue;
            }
            if c == '/' && next == Some('/') {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                if brace_depth == 0 && seen_token {
                    return i;
                }
                continue;
            }
            if c == '{' {
                seen_token = true;
                brace_depth += 1;
                i += 1;
                continue;
            }
            if c == '}' {
                if brace_depth == 0 {
                    return i;
                }
                brace_depth -= 1;
                i += 1;
                if brace_depth == 0 {
                    return i;
                }
                continue;
            }
            if c == '\n' {
                out.push('\n');
                i += 1;
                if brace_depth == 0 && seen_token {
                    return i;
                }
                continue;
            }
            if c == ';' && brace_depth == 0 {
                return i + 1;
            }
            if !c.is_whitespace() {
                seen_token = true;
            }
        }
        i += 1;
    }
    i
}

fn parse_kdl_includes(text: &str) -> Vec<String> {
    let cleaned = strip_kdl_comments(text);
    let mut out = Vec::new();
    for line in cleaned.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("include")
            && rest.starts_with(char::is_whitespace)
        {
            let rest = rest.trim();
            if let Some(quoted) = rest.strip_prefix('"')
                && let Some(end) = quoted.find('"')
            {
                out.push(quoted[..end].to_string());
            }
        }
    }
    out
}

fn find_binds_block(s: &str) -> Option<usize> {
    let mut offset = 0usize;
    while let Some(rel) = s[offset..].find("binds") {
        let idx = offset + rel;
        let before_ok = idx == 0 || !s[..idx].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        let after = &s[idx + 5..];
        let trimmed = after.trim_start();
        if before_ok && trimmed.starts_with('{') {
            let brace_offset = after.len() - trimmed.len();
            return Some(idx + 5 + brace_offset);
        }
        offset = idx + 5;
    }
    None
}

fn extract_braced(s: &str, open_idx: usize) -> Option<(&str, usize)> {
    let bytes = s.as_bytes();
    if bytes.get(open_idx) != Some(&b'{') {
        return None;
    }
    let mut depth = 0usize;
    let mut in_quote = false;
    let mut escaped = false;
    for (i, ch) in s[open_idx..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && in_quote {
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_quote = !in_quote;
            continue;
        }
        if !in_quote {
            if ch == '{' {
                depth += 1;
            } else if ch == '}' {
                depth -= 1;
                if depth == 0 {
                    let close_idx = open_idx + i;
                    return Some((&s[open_idx + 1..close_idx], close_idx + 1));
                }
            }
        }
    }
    None
}

fn tokenize_kdl_stmt(stmt: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    let mut escaped = false;
    for ch in stmt.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quote => escaped = true,
            '"' => in_quote = !in_quote,
            ';' if !in_quote => break,
            c if c.is_whitespace() && !in_quote => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn parse_action_body(body: &str) -> Option<NiriAction> {
    let tokens = tokenize_kdl_stmt(body.trim());
    let first = tokens.first()?.as_str();
    match first {
        "spawn" if tokens.len() >= 2 => Some(NiriAction::Spawn(tokens[1..].to_vec())),
        "spawn-sh" if tokens.len() >= 2 => Some(NiriAction::SpawnSh(tokens[1..].join(" "))),
        _ => Some(NiriAction::Action(tokens)),
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn workspace_ref_json(arg: &str) -> String {
    if let Ok(idx) = arg.parse::<u8>() {
        format!("{{\"Index\":{idx}}}")
    } else {
        format!("{{\"Name\":{}}}", json_escape(arg))
    }
}

/// Build the inner Niri IPC JSON payload for `MoveWindowToWorkspace`.
pub fn move_window_to_workspace_ipc(window_id: u64, workspace: &str, focus: bool) -> String {
    format!(
        "{{\"MoveWindowToWorkspace\":{{\"window_id\":{window_id},\"reference\":{},\"focus\":{focus}}}}}",
        workspace_ref_json(workspace)
    )
}

/// Convert a [`NiriAction`] to its direct `$NIRI_SOCKET` JSON request line.
pub fn action_to_niri_ipc(action: &NiriAction) -> Option<String> {
    let inner = match action {
        NiriAction::Spawn(argv) => {
            if argv.is_empty() {
                return None;
            }
            let items: Vec<String> = argv.iter().map(|a| json_escape(a)).collect();
            format!("{{\"Spawn\":{{\"command\":[{}]}}}}", items.join(","))
        }
        NiriAction::SpawnSh(cmd) => format!("{{\"SpawnSh\":{{\"command\":{}}}}}", json_escape(cmd)),
        NiriAction::Action(parts) => {
            let verb = parts.first()?.as_str();
            match verb {
                "focus-workspace" if parts.len() == 2 => {
                    format!(
                        "{{\"FocusWorkspace\":{{\"reference\":{}}}}}",
                        workspace_ref_json(&parts[1])
                    )
                }
                "move-column-to-workspace" if parts.len() == 2 => {
                    format!(
                        "{{\"MoveColumnToWorkspace\":{{\"reference\":{},\"focus\":true}}}}",
                        workspace_ref_json(&parts[1])
                    )
                }
                "move-window-to-workspace" if parts.len() == 2 => {
                    format!(
                        "{{\"MoveWindowToWorkspace\":{{\"window_id\":null,\"reference\":{},\"focus\":true}}}}",
                        workspace_ref_json(&parts[1])
                    )
                }
                "move-window-to-workspace" if parts.len() == 4 && parts[1] == "--window-id" => {
                    let id: u64 = parts[2].parse().ok()?;
                    move_window_to_workspace_ipc(id, &parts[3], true)
                }
                "move-window-to-workspace"
                    if parts.len() == 6
                        && parts[1] == "--window-id"
                        && parts[4] == "--focus"
                        && matches!(parts[5].as_str(), "true" | "false") =>
                {
                    let id: u64 = parts[2].parse().ok()?;
                    move_window_to_workspace_ipc(id, &parts[3], parts[5] == "true")
                }
                "focus-window" if parts.len() == 3 && parts[1] == "--id" => {
                    let id: u64 = parts[2].parse().ok()?;
                    format!("{{\"FocusWindow\":{{\"id\":{id}}}}}")
                }
                "close-window" if parts.len() == 1 => "{\"CloseWindow\":{\"id\":null}}".into(),
                "fullscreen-window" if parts.len() == 1 => "{\"FullscreenWindow\":{\"id\":null}}".into(),
                "toggle-window-floating" if parts.len() == 1 => "{\"ToggleWindowFloating\":{\"id\":null}}".into(),
                "screenshot" if parts.len() == 1 => "{\"Screenshot\":{\"show_pointer\":true}}".into(),
                other if parts.len() == 1 => {
                    let variant = match other {
                        "toggle-overview" => "ToggleOverview",
                        "maximize-column" => "MaximizeColumn",
                        "center-column" => "CenterColumn",
                        "switch-preset-column-width" => "SwitchPresetColumnWidth",
                        "toggle-column-tabbed-display" => "ToggleColumnTabbedDisplay",
                        "focus-column-left" => "FocusColumnLeft",
                        "focus-column-right" => "FocusColumnRight",
                        "focus-window-up" => "FocusWindowUp",
                        "focus-window-down" => "FocusWindowDown",
                        "move-column-left" => "MoveColumnLeft",
                        "move-column-right" => "MoveColumnRight",
                        "move-window-up" => "MoveWindowUp",
                        "move-window-down" => "MoveWindowDown",
                        "focus-workspace-up" => "FocusWorkspaceUp",
                        "focus-workspace-down" => "FocusWorkspaceDown",
                        "focus-workspace-previous" => "FocusWorkspacePrevious",
                        "consume-window-into-column" => "ConsumeWindowIntoColumn",
                        "expel-window-from-column" => "ExpelWindowFromColumn",
                        "focus-monitor-left" => "FocusMonitorLeft",
                        "focus-monitor-right" => "FocusMonitorRight",
                        _ => return None,
                    };
                    format!("{{\"{variant}\":{{}}}}")
                }
                _ => return None,
            }
        }
    };
    Some(format!("{{\"Action\":{inner}}}"))
}

#[cfg(target_os = "linux")]
pub(crate) fn ipc_request(json_line: &str) -> Result<String, String> {
    use std::io::{BufRead, BufReader, Write};
    use std::net::Shutdown;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let socket = std::env::var_os("NIRI_SOCKET")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "NIRI_SOCKET is not set".to_string())?;
    let mut stream = UnixStream::connect(&socket).map_err(|e| format!("niri ipc connect: {e}"))?;
    let timeout = Some(Duration::from_millis(500));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);
    stream
        .write_all(json_line.as_bytes())
        .and_then(|_| stream.write_all(b"\n"))
        .and_then(|_| stream.flush())
        .map_err(|e| format!("niri ipc write: {e}"))?;
    let _ = stream.shutdown(Shutdown::Write);
    let mut line = String::new();
    let mut reader = BufReader::new(stream);
    reader.read_line(&mut line).map_err(|e| format!("niri ipc read: {e}"))?;
    Ok(line)
}

fn find_json_field_value<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    let mut offset = 0usize;
    while let Some(rel) = json[offset..].find(&needle) {
        let after_key = offset + rel + needle.len();
        let rest = json[after_key..].trim_start();
        if let Some(after_colon) = rest.strip_prefix(':') {
            return Some(after_colon.trim_start());
        }
        offset = after_key;
    }
    None
}

fn parse_json_number_prefix(s: &str) -> Option<(f64, &str)> {
    let trimmed = s.trim_start();
    let end = trimmed
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E')))
        .unwrap_or(trimmed.len());
    if end == 0 {
        return None;
    }
    let val: f64 = trimmed[..end].parse().ok()?;
    val.is_finite().then_some((val, &trimmed[end..]))
}

fn parse_json_i32_field(json: &str, key: &str) -> Option<i32> {
    let val = find_json_field_value(json, key)?;
    let (n, _) = parse_json_number_prefix(val)?;
    Some(n.round() as i32)
}

fn parse_json_f64_pair(json: &str, key: &str) -> Option<(f64, f64)> {
    let val = find_json_field_value(json, key)?;
    let after_open = val.strip_prefix('[')?;
    let (a, rest) = parse_json_number_prefix(after_open)?;
    let after_comma = rest.trim_start().strip_prefix(',')?;
    let (b, _) = parse_json_number_prefix(after_comma)?;
    Some((a, b))
}

/// Extract `(x, y, width, height)` in logical pixels from a Niri `FocusedOutput` IPC reply.
pub fn parse_focused_output_bounds(json: &str) -> Option<(i32, i32, i32, i32)> {
    let logical = find_json_field_value(json, "logical")?;
    let obj_start = logical.find('{')?;
    let (inner, _) = extract_braced(logical, obj_start)?;
    let x = parse_json_i32_field(inner, "x")?;
    let y = parse_json_i32_field(inner, "y")?;
    let w = parse_json_i32_field(inner, "width")?;
    let h = parse_json_i32_field(inner, "height")?;
    (w > 0 && h > 0).then_some((x, y, w, h))
}

/// Extract `(x, y, width, height)` in output-local logical pixels from a Niri `FocusedWindow` IPC reply.
pub fn parse_focused_window_rect(json: &str) -> Option<(i32, i32, i32, i32)> {
    let layout = find_json_field_value(json, "layout")?;
    let obj_start = layout.find('{')?;
    let (inner, _) = extract_braced(layout, obj_start)?;
    let (w, h) = parse_json_f64_pair(inner, "window_size").or_else(|| parse_json_f64_pair(inner, "tile_size"))?;
    let (tx, ty) = parse_json_f64_pair(inner, "tile_pos_in_workspace_view")?;
    let (ox, oy) = parse_json_f64_pair(inner, "window_offset_in_tile").unwrap_or((0.0, 0.0));
    let iw = w.round() as i32;
    let ih = h.round() as i32;
    (iw > 0 && ih > 0).then_some(((tx + ox).round() as i32, (ty + oy).round() as i32, iw, ih))
}

/// Query Niri's focused output logical bounds `(x, y, width, height)` over `$NIRI_SOCKET`.
#[cfg(target_os = "linux")]
pub(crate) fn focused_output_bounds() -> Option<(i32, i32, i32, i32)> {
    let resp = ipc_request("\"FocusedOutput\"").ok()?;
    parse_focused_output_bounds(&resp)
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn focused_output_bounds() -> Option<(i32, i32, i32, i32)> {
    None
}

/// Workspace index used by `hide_app` to stash a window out of view.
pub const BACKGROUND_WORKSPACE: u8 = 9;

/// Focus the first Niri window matching `name` over `$NIRI_SOCKET`.
#[cfg(target_os = "linux")]
pub(crate) fn focus_app(name: &str) -> Result<&'static str, String> {
    let resp = ipc_request("\"Windows\"")?;
    let windows = crate::launcher::parse_niri_windows_json(&resp);
    let win = crate::launcher::find_niri_window(&windows, name)
        .ok_or_else(|| format!("bad_command: no open window matching {name:?}"))?;
    let payload = action_to_niri_ipc(&NiriAction::Action(vec![
        "focus-window".into(),
        "--id".into(),
        win.id.to_string(),
    ]))
    .ok_or_else(|| "failed to build focus-window IPC payload".to_string())?;
    let ack = ipc_request(&payload)?;
    if action_ack(&ack)? {
        Ok("focus-window")
    } else {
        Err(format!("niri refused focus-window for {name:?}"))
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn focus_app(_name: &str) -> Result<&'static str, String> {
    Err("niri focus runs on Linux only".into())
}

/// Move the first Niri window matching `name` to workspace 9 without focusing it.
#[cfg(target_os = "linux")]
pub(crate) fn hide_app(name: &str) -> Result<&'static str, String> {
    let resp = ipc_request("\"Windows\"")?;
    let windows = crate::launcher::parse_niri_windows_json(&resp);
    let win = crate::launcher::find_niri_window(&windows, name)
        .ok_or_else(|| format!("bad_command: no open window matching {name:?}"))?;
    let ws = BACKGROUND_WORKSPACE.to_string();
    let payload = format!("{{\"Action\":{}}}", move_window_to_workspace_ipc(win.id, &ws, false));
    let ack = ipc_request(&payload)?;
    if action_ack(&ack)? {
        Ok("hide-window")
    } else {
        Err(format!("niri refused move-window-to-workspace for {name:?}"))
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn hide_app(_name: &str) -> Result<&'static str, String> {
    Err("niri hide runs on Linux only".into())
}

#[cfg(target_os = "linux")]
fn action_ack(response: &str) -> Result<bool, String> {
    let parsed = serde_json::from_str::<serde_json::Value>(response).ok();
    match parsed.as_ref().and_then(|v| v.as_object()) {
        Some(obj) if obj.len() == 1 && obj.contains_key("Ok") => Ok(true),
        Some(obj) if obj.len() == 1 && obj.get("Err").is_some_and(|v| v.is_string()) => Ok(false),
        _ => Err("Niri did not acknowledge the action; not replaying it".into()),
    }
}

/// Translate a canonical `NiriAction` into `hyprctl dispatch <args...>` for Hyprland.
pub fn action_to_hyprctl_args(action: &NiriAction) -> Option<Vec<String>> {
    match action {
        NiriAction::Action(parts) => {
            let verb = parts.first()?.as_str();
            let arg = parts.get(1).map(String::as_str);
            let out: Vec<&str> = match verb {
                "focus-workspace" => vec!["dispatch", "workspace", arg?],
                "move-window-to-workspace" | "move-column-to-workspace" => {
                    vec!["dispatch", "movetoworkspace", arg?]
                }
                "focus-workspace-down" => vec!["dispatch", "workspace", "e+1"],
                "focus-workspace-up" => vec!["dispatch", "workspace", "e-1"],
                "close-window" => vec!["dispatch", "killactive"],
                "fullscreen-window" => vec!["dispatch", "fullscreen", "0"],
                "maximize-column" => vec!["dispatch", "fullscreen", "1"],
                "toggle-window-floating" => vec!["dispatch", "togglefloating"],
                "focus-column-left" => vec!["dispatch", "movefocus", "l"],
                "focus-column-right" => vec!["dispatch", "movefocus", "r"],
                "focus-window-up" => vec!["dispatch", "movefocus", "u"],
                "focus-window-down" => vec!["dispatch", "movefocus", "d"],
                "move-column-left" => vec!["dispatch", "movewindow", "l"],
                "move-column-right" => vec!["dispatch", "movewindow", "r"],
                "move-window-up" => vec!["dispatch", "movewindow", "u"],
                "move-window-down" => vec!["dispatch", "movewindow", "d"],
                _ => return None,
            };
            Some(out.into_iter().map(String::from).collect())
        }
        NiriAction::Spawn(argv) if !argv.is_empty() => {
            Some(vec!["dispatch".into(), "exec".into(), argv.join(" ")])
        }
        NiriAction::SpawnSh(cmd) if !cmd.is_empty() => {
            Some(vec!["dispatch".into(), "exec".into(), cmd.clone()])
        }
        _ => None,
    }
}

/// Translate a canonical `NiriAction` into a `swaymsg` / `i3-msg` command string.
pub fn action_to_swaymsg_cmd(action: &NiriAction) -> Option<String> {
    match action {
        NiriAction::Action(parts) => {
            let verb = parts.first()?.as_str();
            let arg = parts.get(1).map(String::as_str);
            let cmd = match verb {
                "focus-workspace" => format!("workspace number {}", arg?),
                "move-window-to-workspace" | "move-column-to-workspace" => {
                    format!("move container to workspace number {}", arg?)
                }
                "focus-workspace-down" => "workspace next".into(),
                "focus-workspace-up" => "workspace prev".into(),
                "close-window" => "kill".into(),
                "fullscreen-window" | "maximize-column" => "fullscreen toggle".into(),
                "toggle-window-floating" => "floating toggle".into(),
                "focus-column-left" => "focus left".into(),
                "focus-column-right" => "focus right".into(),
                "focus-window-up" => "focus up".into(),
                "focus-window-down" => "focus down".into(),
                "move-column-left" => "move left".into(),
                "move-column-right" => "move right".into(),
                "move-window-up" => "move up".into(),
                "move-window-down" => "move down".into(),
                _ => return None,
            };
            Some(cmd)
        }
        NiriAction::Spawn(argv) if !argv.is_empty() => Some(format!("exec {}", argv.join(" "))),
        NiriAction::SpawnSh(cmd) if !cmd.is_empty() => Some(format!("exec {cmd}")),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
pub fn execute(action: &NiriAction) -> Result<&'static str, String> {
    use std::process::{Command, Stdio};

    let has_niri = std::env::var_os("NIRI_SOCKET").is_some_and(|s| !s.is_empty());

    // Hyprland IPC dispatch when running on Hyprland (not Niri).
    if !has_niri
        && std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|s| !s.is_empty())
        && let Some(args) = action_to_hyprctl_args(action)
    {
        let status = Command::new("hyprctl")
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("hyprctl dispatch failed: {e}"))?;
        if status.success() {
            return Ok("hyprland-action");
        }
        return Err(format!("hyprctl dispatch exited with {status}"));
    }

    // Sway / i3 IPC dispatch when running on Sway or i3.
    if !has_niri {
        let sway_or_i3 = if std::env::var_os("SWAYSOCK").is_some_and(|s| !s.is_empty()) {
            Some(("swaymsg", "sway-action"))
        } else if std::env::var_os("I3SOCK").is_some_and(|s| !s.is_empty()) {
            Some(("i3-msg", "i3-action"))
        } else {
            None
        };
        if let Some((bin, tag)) = sway_or_i3
            && let Some(cmd_str) = action_to_swaymsg_cmd(action)
        {
            let status = Command::new(bin)
                .arg(&cmd_str)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map_err(|e| format!("{bin} failed: {e}"))?;
            if status.success() {
                return Ok(tag);
            }
            return Err(format!("{bin} exited with {status}"));
        }
    }

    // Do not replay a click-equivalent action after an ambiguous timeout or
    // disconnect. The compositor may already have closed a window or spawned an app.
    if let Some(payload) = action_to_niri_ipc(action) && has_niri {
        let response = ipc_request(&payload)?;
        if action_ack(&response)? {
            return Ok("niri-action");
        }
        // Only an explicit protocol rejection permits a CLI compatibility retry.
    }

    let mut cmd = Command::new("niri");
    cmd.args(["msg", "action"]);
    match action {
        NiriAction::Action(parts) => {
            cmd.args(parts);
        }
        NiriAction::Spawn(argv) => {
            cmd.arg("spawn").arg("--").args(argv);
        }
        NiriAction::SpawnSh(shell_cmd) => {
            cmd.arg("spawn-sh").arg("--").arg(shell_cmd);
        }
    }
    let status = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("niri msg action failed: {e}"))?;
    if status.success() {
        Ok("niri-action")
    } else {
        Err(format!("niri msg action exited with {status}"))
    }
}

#[cfg(not(target_os = "linux"))]
pub fn execute(_action: &NiriAction) -> Result<&'static str, String> {
    Err("niri actions run on Linux only".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonicalizes_combos_across_aliases() {
        assert_eq!(canonical_bind_str("Mod+CTRL+1"), "ctrl+mod+1");
        assert_eq!(canonical_combo(&["cmd", "control", "1"]), "ctrl+mod+1");
        assert_eq!(canonical_bind_str("Mod+Shift+F"), "mod+shift+f");
        assert_eq!(canonical_combo(&["super", "o"]), "mod+o");
    }

    #[test]
    fn detects_super_chords_and_ignores_regular_keys() {
        let super_two = vec![
            PlannedEvent::KeyDown { key: "cmd".into() },
            PlannedEvent::KeyDown { key: "2".into() },
            PlannedEvent::KeyUp { key: "2".into() },
            PlannedEvent::KeyUp { key: "cmd".into() },
        ];
        assert_eq!(detect_super_combo(&super_two), Some(vec!["cmd".into(), "2".into()]));

        let ctrl_t = vec![
            PlannedEvent::KeyDown { key: "ctrl".into() },
            PlannedEvent::KeyDown { key: "t".into() },
            PlannedEvent::KeyUp { key: "t".into() },
            PlannedEvent::KeyUp { key: "ctrl".into() },
        ];
        assert_eq!(detect_super_combo(&ctrl_t), None);
    }

    #[test]
    fn parses_kdl_binds_with_properties_multiline_and_comments() {
        let sample = r#"
binds {
    // comment
    Mod+Return hotkey-overlay-title="Open Terminal" { spawn "alacritty"; }
    Mod+Q { close-window; }
    Mod+CTRL+2 { move-column-to-workspace 2; }
    Mod+O repeat=false { toggle-overview; }
    Mod+Alt+V hotkey-overlay-title="Clipboard" {
        spawn-sh "noctalia msg panel-toggle clipboard"
    }
}
"#;
        let mut table = NiriBinds::default();
        table.parse_kdl_str(sample);
        assert_eq!(
            table.lookup(&["super", "return"]),
            Some(&NiriAction::Spawn(vec!["alacritty".into()]))
        );
        assert_eq!(
            table.lookup(&["cmd", "q"]),
            Some(&NiriAction::Action(vec!["close-window".into()]))
        );
        assert_eq!(
            table.lookup(&["ctrl", "super", "2"]),
            Some(&NiriAction::Action(vec!["move-column-to-workspace".into(), "2".into()]))
        );
        assert_eq!(
            table.lookup(&["super", "o"]),
            Some(&NiriAction::Action(vec!["toggle-overview".into()]))
        );
        assert_eq!(
            table.lookup(&["super", "alt", "v"]),
            Some(&NiriAction::SpawnSh("noctalia msg panel-toggle clipboard".into()))
        );
    }

    #[test]
    fn extracts_kdl_includes() {
        let sample = "include \"./cfg/keybinds.kdl\"\n// include \"ignored.kdl\"\ninclude \"noctalia.kdl\"\ninclude_other \"nope.kdl\"\n";
        assert_eq!(parse_kdl_includes(sample), vec!["./cfg/keybinds.kdl", "noctalia.kdl"]);
    }

    #[test]
    fn strips_block_and_slashdash_comments_without_touching_strings() {
        let sample = r#"
binds {
    /* nested /* comment */ still ignored */
    /- Mod+X { close-window; }
    Mod+Y hotkey-overlay-title="/* not a comment */" { spawn "foo" "/*bar*/"; }
}
"#;
        let mut table = NiriBinds::default();
        table.parse_kdl_str(sample);
        assert_eq!(table.lookup(&["super", "x"]), None);
        assert_eq!(
            table.lookup(&["super", "y"]),
            Some(&NiriAction::Spawn(vec!["foo".into(), "/*bar*/".into()]))
        );
    }

    #[test]
    fn normalizes_delete_separately_from_backspace() {
        assert_eq!(normalize_key("backspace"), "backspace");
        assert_eq!(normalize_key("delete"), "delete");
        assert_eq!(normalize_key("forwarddelete"), "delete");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn never_replay_ambiguous_actions() {
        assert_eq!(action_ack(r#"{"Ok":"Handled"}"#), Ok(true));
        assert_eq!(action_ack(r#"{"Err":"unknown variant"}"#), Ok(false));
        for reply in ["", "{}", r#"{"Ok":"#, r#"{"Err":"#, r#"{"Ok":1,"Err":"failure"}"#] {
            assert!(action_ack(reply).is_err());
        }
    }

    #[test]
    fn encodes_niri_ipc_json_actions() {
        assert_eq!(
            action_to_niri_ipc(&NiriAction::Action(vec!["focus-workspace".into(), "2".into()])).as_deref(),
            Some("{\"Action\":{\"FocusWorkspace\":{\"reference\":{\"Index\":2}}}}")
        );
        assert_eq!(
            action_to_niri_ipc(&NiriAction::Action(vec!["move-column-to-workspace".into(), "3".into()])).as_deref(),
            Some("{\"Action\":{\"MoveColumnToWorkspace\":{\"reference\":{\"Index\":3},\"focus\":true}}}")
        );
        assert_eq!(
            action_to_niri_ipc(&NiriAction::SpawnSh("echo \"hi\"".into())).as_deref(),
            Some("{\"Action\":{\"SpawnSh\":{\"command\":\"echo \\\"hi\\\"\"}}}")
        );
        assert_eq!(
            action_to_niri_ipc(&NiriAction::Action(vec![
                "focus-window".into(),
                "--id".into(),
                "42".into()
            ]))
            .as_deref(),
            Some("{\"Action\":{\"FocusWindow\":{\"id\":42}}}")
        );
        assert_eq!(
            action_to_niri_ipc(&NiriAction::Action(vec!["toggle-window-floating".into()])).as_deref(),
            Some("{\"Action\":{\"ToggleWindowFloating\":{\"id\":null}}}")
        );
        assert_eq!(
            action_to_niri_ipc(&NiriAction::Action(vec!["center-column".into()])).as_deref(),
            Some("{\"Action\":{\"CenterColumn\":{}}}")
        );
        assert_eq!(
            action_to_niri_ipc(&NiriAction::Action(vec!["switch-preset-column-width".into()])).as_deref(),
            Some("{\"Action\":{\"SwitchPresetColumnWidth\":{}}}")
        );
        assert_eq!(
            action_to_niri_ipc(&NiriAction::Action(vec!["toggle-overview".into()])).as_deref(),
            Some("{\"Action\":{\"ToggleOverview\":{}}}")
        );
        assert_eq!(
            action_to_niri_ipc(&NiriAction::Action(vec![
                "move-window-to-workspace".into(),
                "--window-id".into(),
                "7".into(),
                "9".into(),
                "--focus".into(),
                "false".into(),
            ]))
            .as_deref(),
            Some(
                "{\"Action\":{\"MoveWindowToWorkspace\":{\"window_id\":7,\"reference\":{\"Index\":9},\"focus\":false}}}"
            )
        );
    }

    #[test]
    fn parses_focused_output_and_window_geometry() {
        let out_json = r#"{"Ok":{"FocusedOutput":{"name":"DP-1","logical":{"x":0,"y":0,"width":2560,"height":1440,"scale":1.0,"transform":"Normal"}}}}"#;
        assert_eq!(parse_focused_output_bounds(out_json), Some((0, 0, 2560, 1440)));
        assert_eq!(parse_focused_output_bounds(r#"{"Ok":{"FocusedOutput":null}}"#), None);

        let win_json = r#"{"Ok":{"FocusedWindow":{"id":7,"title":"Browser","app_id":"chromium","layout":{"pos_in_scrolling_layout":[1,1],"tile_size":[1280.0,1400.0],"window_size":[1272,1392],"tile_pos_in_workspace_view":[16.0,42.0],"window_offset_in_tile":[4.0,4.0]}}}}"#;
        assert_eq!(parse_focused_window_rect(win_json), Some((20, 46, 1272, 1392)));

        let offscreen = r#"{"Ok":{"FocusedWindow":{"id":7,"layout":{"window_size":[1280,1400],"tile_pos_in_workspace_view":null}}}}"#;
        assert_eq!(parse_focused_window_rect(offscreen), None);
    }

    #[test]
    fn translates_actions_for_hyprland_and_sway_i3() {
        let ws2 = NiriAction::Action(vec!["focus-workspace".into(), "2".into()]);
        assert_eq!(
            action_to_hyprctl_args(&ws2),
            Some(vec!["dispatch".into(), "workspace".into(), "2".into()])
        );
        assert_eq!(action_to_swaymsg_cmd(&ws2).as_deref(), Some("workspace number 2"));

        let close = NiriAction::Action(vec!["close-window".into()]);
        assert_eq!(
            action_to_hyprctl_args(&close),
            Some(vec!["dispatch".into(), "killactive".into()])
        );
        assert_eq!(action_to_swaymsg_cmd(&close).as_deref(), Some("kill"));

        let left = NiriAction::Action(vec!["focus-column-left".into()]);
        assert_eq!(
            action_to_hyprctl_args(&left),
            Some(vec!["dispatch".into(), "movefocus".into(), "l".into()])
        );
        assert_eq!(action_to_swaymsg_cmd(&left).as_deref(), Some("focus left"));
    }
}
