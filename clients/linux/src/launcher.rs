//! Linux launcher for `open "target"`: handles URLs, files, folders (including
//! well-known XDG aliases like "Downloads", "Documents", "home"), focusing
//! already-open Niri windows, `.desktop` applications, and executables on `PATH`.
//!
//! Pure classification and parsing helpers are tested on any OS.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Optional global hook called for `freedive-hud-*` fast local actions.
pub type HudHook = Box<dyn Fn(&str) -> Result<&'static str, String> + Send + Sync>;
/// Optional global hook called for `freedive-overlay-*` fast local actions.
pub type OverlayHook = Box<dyn Fn(&str) -> Result<&'static str, String> + Send + Sync>;

static HUD_HOOK: OnceLock<Mutex<Option<HudHook>>> = OnceLock::new();
static OVERLAY_HOOK: OnceLock<Mutex<Option<OverlayHook>>> = OnceLock::new();

pub fn set_hud_hook(hook: Option<HudHook>) {
    let slot = HUD_HOOK.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = slot.lock() {
        *guard = hook;
    }
}

pub fn set_overlay_hook(hook: Option<OverlayHook>) {
    let slot = OVERLAY_HOOK.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = slot.lock() {
        *guard = hook;
    }
}

fn invoke_hud_hook(action: &str) -> Option<Result<&'static str, String>> {
    let slot = HUD_HOOK.get()?;
    let guard = slot.lock().ok()?;
    guard.as_ref().map(|hook| hook(action))
}

fn invoke_overlay_hook(action: &str) -> Option<Result<&'static str, String>> {
    let slot = OVERLAY_HOOK.get()?;
    let guard = slot.lock().ok()?;
    guard.as_ref().map(|hook| hook(action))
}

/// Strictly allowlisted safe TUI commands for `freedive-term-<cmd>`.
pub const ALLOWED_TERM_CMDS: &[&str] = &[
    "fastfetch",
    "htop",
    "btop",
    "nvtop",
    "cava",
    "yazi",
    "ncdu",
    "neofetch",
    "top",
    "fish",
];

/// Installed terminal emulators tried in order for `freedive-term-<cmd>`.
pub const TERMINAL_CANDIDATES: &[&str] = &["ghostty", "kitty", "alacritty", "foot", "wezterm", "konsole"];

/// Validate a `freedive-hud-<action>` suffix and return its structured marker.
pub fn parse_hud_action(action: &str) -> Option<&'static str> {
    match action.trim().to_ascii_lowercase().as_str() {
        "top-left" => Some("hud-top-left"),
        "top-center" => Some("hud-top-center"),
        "top-right" => Some("hud-top-right"),
        "bottom-left" => Some("hud-bottom-left"),
        "bottom-center" => Some("hud-bottom-center"),
        "bottom-right" => Some("hud-bottom-right"),
        "hide" => Some("hud-hide"),
        "show" => Some("hud-show"),
        _ => None,
    }
}

/// Validate a `freedive-overlay-<action>` suffix and return its structured marker.
pub fn parse_overlay_action(action: &str) -> Option<&'static str> {
    match action.trim().to_ascii_lowercase().as_str() {
        "clear" => Some("overlay-clear"),
        "undo" => Some("overlay-undo"),
        _ => None,
    }
}

/// Validate a `freedive-media-volume-up-<N>` or `volume-down-<N>` suffix, clamping `N` to `1..=50`.
pub fn parse_media_volume_delta(action: &str) -> Option<(bool, u8)> {
    if let Some(rest) = action.strip_prefix("volume-up-") {
        let n = rest.parse::<u8>().ok()?;
        Some((true, n.clamp(1, 50)))
    } else if let Some(rest) = action.strip_prefix("volume-down-") {
        let n = rest.parse::<u8>().ok()?;
        Some((false, n.clamp(1, 50)))
    } else {
        None
    }
}

/// Validate a `freedive-term-<cmd>` suffix against the strict TUI allowlist.
pub fn allowlisted_term_cmd(cmd: &str) -> Option<&'static str> {
    let trimmed = cmd.trim();
    ALLOWED_TERM_CMDS
        .iter()
        .copied()
        .find(|&c| c.eq_ignore_ascii_case(trimmed))
}

/// Build argv to launch an allowlisted TUI command in `term`.
pub fn terminal_launch_args(term: &str, cmd: &str) -> Vec<String> {
    match term {
        "wezterm" => vec!["start".into(), "--".into(), cmd.into()],
        "kitty" | "foot" => vec![cmd.into()],
        _ => vec!["-e".into(), cmd.into()],
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenTarget {
    Url(String),
    Path(PathBuf),
    Workspace(u32),
    App(String),
}

/// Parse spoken workspace/desktop targets like "workspace 2", "desktop 3",
/// "second desktop", "first workspace".
pub fn parse_workspace(raw: &str) -> Option<u32> {
    let s = normalize_target(raw).to_ascii_lowercase();
    let words: Vec<&str> = s.split_whitespace().collect();
    if words.len() != 2 {
        return None;
    }
    let num = |w: &str| match w {
        "1" | "one" | "first" | "1st" => Some(1),
        "2" | "two" | "second" | "2nd" => Some(2),
        "3" | "three" | "third" | "3rd" => Some(3),
        "4" | "four" | "fourth" | "4th" => Some(4),
        "5" | "five" | "fifth" | "5th" => Some(5),
        "6" | "six" | "sixth" | "6th" => Some(6),
        "7" | "seven" | "seventh" | "7th" => Some(7),
        "8" | "eight" | "eighth" | "8th" => Some(8),
        "9" | "nine" | "ninth" | "9th" => Some(9),
        _ => w.parse::<u32>().ok().filter(|n| (1..=20).contains(n)),
    };
    let is_ws = |w: &str| matches!(w, "workspace" | "desktop" | "screen");
    if is_ws(words[0]) {
        num(words[1])
    } else if is_ws(words[1]) {
        num(words[0])
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NiriWindow {
    pub id: u64,
    pub app_id: String,
    pub title: String,
}

/// Normalize spoken/typed names: strip leading "the "/"my " and trailing
/// " folder"/" directory"/" app"/" application".
pub fn normalize_target(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    let lower = s.to_ascii_lowercase();
    for prefix in ["the ", "my "] {
        if lower.starts_with(prefix) {
            s = s[prefix.len()..].trim().to_string();
            break;
        }
    }
    let lower = s.to_ascii_lowercase();
    for suffix in [" folder", " directory", " app", " application"] {
        if lower.ends_with(suffix) && s.len() > suffix.len() {
            s = s[..s.len() - suffix.len()].trim().to_string();
            break;
        }
    }
    s
}

/// True if `s` looks like a URL that `xdg-open` handles directly.
pub fn is_url(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    l.starts_with("http://") || l.starts_with("https://") || l.starts_with("mailto:") || l.starts_with("file://")
}

/// Resolve an XDG/common folder alias or `~`/`/` path using `env`.
pub fn resolve_path(raw: &str, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let trimmed = raw.trim();
    let home = env("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
    if trimmed == "~" {
        return home;
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return home.map(|h| h.join(rest));
    }
    if trimmed.starts_with('/') {
        return Some(PathBuf::from(trimmed));
    }
    let norm = normalize_target(trimmed).to_ascii_lowercase();
    let xdg_or_home = |var: &str, sub: &str| -> Option<PathBuf> {
        env(var)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(sub)))
    };
    match norm.as_str() {
        "home" | "files" | "file manager" => home,
        "downloads" | "download" => xdg_or_home("XDG_DOWNLOAD_DIR", "Downloads"),
        "documents" | "document" | "docs" => xdg_or_home("XDG_DOCUMENTS_DIR", "Documents"),
        "desktop" => xdg_or_home("XDG_DESKTOP_DIR", "Desktop"),
        "pictures" | "picture" | "photos" | "images" => xdg_or_home("XDG_PICTURES_DIR", "Pictures"),
        "music" => xdg_or_home("XDG_MUSIC_DIR", "Music"),
        "videos" | "video" => xdg_or_home("XDG_VIDEOS_DIR", "Videos"),
        "templates" => xdg_or_home("XDG_TEMPLATES_DIR", "Templates"),
        "public" => xdg_or_home("XDG_PUBLICSHARE_DIR", "Public"),
        "config" | "dotconfig" => xdg_or_home("XDG_CONFIG_HOME", ".config"),
        _ => None,
    }
}

/// Classify an `open "..."` target without touching the filesystem unless
/// checking for a relative file/folder inside `$HOME`.
pub fn classify(raw: &str, env: &dyn Fn(&str) -> Option<String>, exists: &dyn Fn(&Path) -> bool) -> OpenTarget {
    let trimmed = raw.trim();
    if is_url(trimmed) {
        return OpenTarget::Url(trimmed.to_string());
    }
    if let Some(ws) = parse_workspace(trimmed) {
        return OpenTarget::Workspace(ws);
    }
    if let Some(p) = resolve_path(trimmed, env)
        && exists(&p)
    {
        return OpenTarget::Path(p);
    }
    if let Some(home) = env("HOME").filter(|h| !h.is_empty()) {
        let home_dir = PathBuf::from(home);
        let candidate = home_dir.join(trimmed);
        if exists(&candidate) {
            return OpenTarget::Path(candidate);
        }
        let norm = normalize_target(trimmed);
        let norm_candidate = home_dir.join(&norm);
        if !norm.is_empty() && exists(&norm_candidate) {
            return OpenTarget::Path(norm_candidate);
        }
    }
    OpenTarget::App(normalize_target(trimmed))
}

/// Parse plain-text output from `niri msg windows`.
pub fn parse_niri_windows(text: &str) -> Vec<NiriWindow> {
    let mut out = Vec::new();
    let mut current: Option<NiriWindow> = None;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if let Some(rest) = line.strip_prefix("Window ID ") {
            if let Some(w) = current.take() {
                out.push(w);
            }
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(id) = digits.parse::<u64>() {
                current = Some(NiriWindow {
                    id,
                    app_id: String::new(),
                    title: String::new(),
                });
            }
        } else if let Some(w) = current.as_mut() {
            if let Some(val) = line.strip_prefix("Title:") {
                w.title = val.trim().trim_matches('"').to_string();
            } else if let Some(val) = line.strip_prefix("App ID:") {
                w.app_id = val.trim().trim_matches('"').to_string();
            }
        }
    }
    if let Some(w) = current {
        out.push(w);
    }
    out
}

/// Parse JSON response from Niri IPC `"Windows"` request (`{"Ok":{"Windows":[...]}}`).
pub fn parse_niri_windows_json(text: &str) -> Vec<NiriWindow> {
    let Ok(reply) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let Some(windows) = reply["Ok"]["Windows"].as_array() else {
        return Vec::new();
    };
    windows
        .iter()
        .filter_map(|w| {
            Some(NiriWindow {
                id: w["id"].as_u64()?,
                app_id: w["app_id"].as_str().unwrap_or_default().into(),
                title: w["title"].as_str().unwrap_or_default().into(),
            })
        })
        .collect()
}

/// Match an app by identity. A browser tab or document mentioning the app
/// in its title must not redirect the next command into the wrong window.
pub fn find_niri_window<'a>(windows: &'a [NiriWindow], app_name: &str) -> Option<&'a NiriWindow> {
    let needle = app_name.trim().replace(' ', "-");
    if needle.is_empty() {
        return None;
    }
    windows
        .iter()
        .find(|w| w.app_id.eq_ignore_ascii_case(&needle))
        .or_else(|| {
            windows.iter().find(|w| {
                w.app_id
                    .rsplit('.')
                    .next()
                    .is_some_and(|part| part.eq_ignore_ascii_case(&needle))
            })
        })
}

/// Split a `.desktop` `Exec=` line into argv, stripping desktop field codes
/// (`%u`, `%U`, `%f`, `%F`, etc.) and respecting single/double quotes.
pub fn parse_desktop_exec(exec: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for ch in exec.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if !in_single => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            c if c.is_whitespace() && !in_single && !in_double => {
                if !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    args.retain(|a| {
        !matches!(
            a.as_str(),
            "%f" | "%F" | "%u" | "%U" | "%d" | "%D" | "%n" | "%N" | "%i" | "%c" | "%k" | "%v" | "%m"
        )
    });
    args
}

/// Extract `(name, generic_name, exec)` from a `.desktop` file's `[Desktop Entry]` section.
pub fn parse_desktop_entry(text: &str) -> Option<(String, String, Vec<String>)> {
    let mut in_entry = false;
    let mut name = String::new();
    let mut generic = String::new();
    let mut exec = String::new();
    let mut no_display = false;
    let mut hidden = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some(v) = line.strip_prefix("Name=") {
            if name.is_empty() {
                name = v.trim().to_string();
            }
        } else if let Some(v) = line.strip_prefix("GenericName=") {
            if generic.is_empty() {
                generic = v.trim().to_string();
            }
        } else if let Some(v) = line.strip_prefix("Exec=") {
            if exec.is_empty() {
                exec = v.trim().to_string();
            }
        } else if let Some(v) = line.strip_prefix("NoDisplay=") {
            no_display = v.trim().eq_ignore_ascii_case("true");
        } else if let Some(v) = line.strip_prefix("Hidden=") {
            hidden = v.trim().eq_ignore_ascii_case("true");
        }
    }
    if no_display || hidden || exec.is_empty() {
        return None;
    }
    let argv = parse_desktop_exec(&exec);
    (!argv.is_empty()).then_some((name, generic, argv))
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::process::{Command, Stdio};

    fn spawn_detached(program: &str, args: &[String]) -> Result<(), String> {
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|mut child| {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            })
            .map_err(|e| format!("failed to start {program}: {e}"))
    }

    fn xdg_open(arg: &str) -> Result<&'static str, String> {
        eprintln!("[open] xdg-open");
        spawn_detached("xdg-open", &[arg.to_string()])?;
        Ok("open")
    }

    fn list_niri_windows() -> Vec<NiriWindow> {
        if let Ok(resp) = crate::niri_actions::ipc_request("\"Windows\"") {
            let wins = parse_niri_windows_json(&resp);
            if !wins.is_empty() || resp.contains("\"Windows\"") {
                return wins;
            }
        }
        let Ok(out) = Command::new("niri").args(["msg", "windows"]).output() else {
            return Vec::new();
        };
        if !out.status.success() {
            return Vec::new();
        }
        let text = String::from_utf8_lossy(&out.stdout);
        parse_niri_windows(&text)
    }

    fn focus_niri_window(windows: &[NiriWindow], app_name: &str) -> Result<bool, String> {
        let Some(win) = find_niri_window(windows, app_name) else {
            return Ok(false);
        };
        eprintln!("[open] focusing Niri window {}", win.id);
        crate::niri_actions::execute(&crate::niri_actions::NiriAction::Action(vec![
            "focus-window".into(),
            "--id".into(),
            win.id.to_string(),
        ]))
        .map(|_| true)
    }

    fn find_desktop_exec(app_name: &str) -> Option<Vec<String>> {
        let needle = app_name.trim().to_ascii_lowercase();
        let slug = needle.replace(' ', "-");
        let mut dirs = Vec::new();
        if let Some(data_home) = std::env::var_os("XDG_DATA_HOME").filter(|s| !s.is_empty()) {
            dirs.push(PathBuf::from(data_home).join("applications"));
        } else if let Some(home) = std::env::var_os("HOME").filter(|s| !s.is_empty()) {
            dirs.push(PathBuf::from(home).join(".local/share/applications"));
        }
        if let Some(data_dirs) = std::env::var_os("XDG_DATA_DIRS").filter(|s| !s.is_empty()) {
            for dir in std::env::split_paths(&data_dirs) {
                dirs.push(dir.join("applications"));
            }
        } else {
            dirs.push(PathBuf::from("/usr/local/share/applications"));
            dirs.push(PathBuf::from("/usr/share/applications"));
        }

        // Cache only paths and names. Re-read the selected Exec before launch,
        // and invalidate on install/uninstall periodically for in-place edits.
        let index = INDEX.get_or_init(Default::default);
        let mut index = index.lock().unwrap_or_else(|e| e.into_inner());
        let stamp: Vec<_> = dirs.iter().map(|p| (p.clone(), modified(p))).collect();
        if stamp != index.stamp || index.built.is_none_or(|t| t.elapsed().as_secs() >= 30) {
            *index = DesktopIndex::scan(stamp);
        }
        let path = index.lookup(&needle, &slug)?.to_owned();
        drop(index);
        let content = std::fs::read_to_string(path).ok()?;
        parse_desktop_entry(&content).map(|(_, _, argv)| argv)
    }

    type Stamp = Vec<(PathBuf, Option<std::time::SystemTime>)>;
    fn modified(p: &Path) -> Option<std::time::SystemTime> {
        p.metadata().ok()?.modified().ok()
    }
    static INDEX: std::sync::OnceLock<std::sync::Mutex<DesktopIndex>> = std::sync::OnceLock::new();

    #[derive(Default)]
    struct DesktopIndex {
        stamp: Stamp,
        built: Option<std::time::Instant>,
        entries: Vec<(String, String, String, PathBuf)>,
    }

    impl DesktopIndex {
        fn scan(stamp: Stamp) -> Self {
            let mut entries = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for (dir, _) in &stamp {
                let Ok(files) = std::fs::read_dir(dir) else { continue };
                let mut paths: Vec<_> = files.flatten().map(|entry| entry.path()).collect();
                paths.sort();
                for path in paths {
                    if path.extension().is_none_or(|e| e != "desktop") {
                        continue;
                    }
                    let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    // A Hidden user entry also suppresses the system entry.
                    if !seen.insert(id.to_owned()) {
                        continue;
                    }
                    let Ok(content) = std::fs::read_to_string(&path) else {
                        continue;
                    };
                    if let Some((name, generic, _)) = parse_desktop_entry(&content) {
                        entries.push((
                            name.to_ascii_lowercase(),
                            generic.to_ascii_lowercase(),
                            id.to_ascii_lowercase(),
                            path,
                        ));
                    }
                }
            }
            Self {
                stamp,
                built: Some(std::time::Instant::now()),
                entries,
            }
        }

        fn lookup(&self, needle: &str, slug: &str) -> Option<&PathBuf> {
            if needle.is_empty() {
                return None;
            }
            let mut partial = None;
            let mut ambiguous = false;
            for (name, generic, id, path) in &self.entries {
                if name == needle || id == needle || id == slug {
                    return Some(path);
                }
                if needle.len() >= 3 && (name.contains(needle) || generic.contains(needle) || id.contains(slug)) {
                    ambiguous |= partial.is_some();
                    partial = Some(path);
                }
            }
            if ambiguous { None } else { partial }
        }
    }

    fn path_has(bin: &str) -> bool {
        use std::os::unix::fs::PermissionsExt;
        let Some(paths) = std::env::var_os("PATH") else {
            return false;
        };
        std::env::split_paths(&paths).any(|dir| {
            let p = dir.join(bin);
            p.metadata()
                .ok()
                .is_some_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
    }

    fn alias_bins(app_name: &str) -> &'static [&'static str] {
        match app_name.trim().to_ascii_lowercase().as_str() {
            "chrome" | "google-chrome" | "google chrome" => &["google-chrome-stable", "google-chrome", "chromium"],
            "brave" => &["brave-browser", "brave"],
            "browser" | "web browser" => &["chromium", "google-chrome", "firefox", "brave"],
            "terminal" | "console" => &["alacritty", "kitty", "foot", "wezterm", "konsole"],
            "files" | "file manager" | "explorer" => &["dolphin", "nautilus", "thunar", "pcmanfm"],
            "editor" | "code editor" => &["code", "codium", "kate", "zed"],
            _ => &[],
        }
    }

    fn focus_niri_workspace(ws: u32) -> Result<&'static str, String> {
        eprintln!("[open] focusing Niri workspace {ws}");
        crate::niri_actions::execute(&crate::niri_actions::NiriAction::Action(vec![
            "focus-workspace".into(),
            ws.to_string(),
        ]))
        .map(|_| "focus-workspace")
        .map_err(|_| format!("bad_command: could not switch to workspace {ws}"))
    }

    pub fn open(raw: &str) -> Result<&'static str, String> {
        let trimmed = raw.trim();
        if let Some(action) = trimmed.strip_prefix("freedive-hud-") {
            let marker =
                parse_hud_action(action).ok_or_else(|| format!("bad_command: unsupported HUD action {action:?}"))?;
            if let Some(res) = invoke_hud_hook(&action.to_ascii_lowercase()) {
                res?;
            }
            return Ok(marker);
        }
        if let Some(action) = trimmed.strip_prefix("freedive-overlay-") {
            let marker = parse_overlay_action(action)
                .ok_or_else(|| format!("bad_command: unsupported overlay action {action:?}"))?;
            if let Some(res) = invoke_overlay_hook(&action.to_ascii_lowercase()) {
                res?;
            }
            return Ok(marker);
        }
        if let Some(app) = trimmed.strip_prefix("freedive-focus-") {
            let app = app.trim();
            if app.is_empty() {
                return Err("bad_command: freedive-focus- needs an app name".into());
            }
            return crate::niri_actions::focus_app(app);
        }
        if let Some(app) = trimmed.strip_prefix("freedive-hide-") {
            let app = app.trim();
            if app.is_empty() {
                return Err("bad_command: freedive-hide- needs an app name".into());
            }
            return crate::niri_actions::hide_app(app);
        }
        if let Some(cmd) = trimmed.strip_prefix("freedive-term-") {
            let safe_cmd = allowlisted_term_cmd(cmd)
                .ok_or_else(|| format!("bad_command: terminal command {cmd:?} is not allowlisted"))?;
            let term = TERMINAL_CANDIDATES
                .iter()
                .copied()
                .find(|t| path_has(t))
                .ok_or_else(|| "bad_command: no supported terminal emulator found on PATH".to_string())?;
            let args = terminal_launch_args(term, safe_cmd);
            spawn_detached(term, &args)?;
            return Ok("term");
        }
        if let Some(action) = trimmed.strip_prefix("freedive-media-") {
            let level;
            let (program, args): (&str, &[&str]) = match action {
                "volume-up" => ("wpctl", &["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%+"]),
                "volume-down" => ("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", "5%-"]),
                "mute" => ("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "1"]),
                "unmute" => ("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "0"]),
                "mic-mute" | "mute-mic" => ("wpctl", &["set-mute", "@DEFAULT_AUDIO_SOURCE@", "1"]),
                "mic-unmute" | "unmute-mic" => ("wpctl", &["set-mute", "@DEFAULT_AUDIO_SOURCE@", "0"]),
                "brighter" => ("brightnessctl", &["set", "+5%"]),
                "dimmer" => ("brightnessctl", &["set", "5%-"]),
                "play" | "pause" | "play-pause" | "next" | "previous" => ("playerctl", &[action]),
                _ => {
                    if let Some((is_up, delta)) = parse_media_volume_delta(action) {
                        if is_up {
                            level = format!("{delta}%+");
                            ("wpctl", &["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", &level])
                        } else {
                            level = format!("{delta}%-");
                            ("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &level])
                        }
                    } else {
                        let (device, percent) = action
                            .split_once('-')
                            .and_then(|(name, value)| Some((name, value.parse::<u8>().ok()?)))
                            .ok_or("unsupported media action")?;
                        level = format!("{percent}%");
                        match device {
                            "volume" if percent <= 100 => ("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &level]),
                            "brightness" if (5..=100).contains(&percent) => ("brightnessctl", &["set", &level]),
                            _ => return Err("invalid device or percentage".into()),
                        }
                    }
                }
            };
            let result = Command::new(program)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map_err(|e| format!("{program}: {e}"))?;
            return if result.success() {
                Ok("media")
            } else {
                Err(format!("{program} failed: {result}"))
            };
        }
        if raw.trim().eq_ignore_ascii_case("screenshot") {
            return crate::niri_actions::execute(&crate::niri_actions::NiriAction::Action(vec!["screenshot".into()]));
        }
        let env = |k: &str| std::env::var(k).ok();
        let exists = |p: &Path| p.exists();
        match classify(raw, &env, &exists) {
            OpenTarget::Url(url) => xdg_open(&url),
            OpenTarget::Path(path) => xdg_open(&path.to_string_lossy()),
            OpenTarget::Workspace(ws) => focus_niri_workspace(ws),
            OpenTarget::App(name) => {
                let windows = list_niri_windows();
                if focus_niri_window(&windows, &name)? {
                    return Ok("focus-window");
                }
                for &alias in alias_bins(&name) {
                    if focus_niri_window(&windows, alias)? {
                        return Ok("focus-window");
                    }
                }
                if let Some(argv) = find_desktop_exec(&name) {
                    eprintln!("[open] launching desktop entry");
                    spawn_detached(&argv[0], &argv[1..])?;
                    return Ok("launch");
                }
                for &bin in alias_bins(&name) {
                    if path_has(bin) {
                        eprintln!("[open] launching alias: {bin}");
                        spawn_detached(bin, &[])?;
                        return Ok("launch");
                    }
                }
                let bin = name.to_ascii_lowercase().replace(' ', "-");
                if !bin.is_empty() && path_has(&bin) {
                    eprintln!("[open] launching command: {bin}");
                    spawn_detached(&bin, &[])?;
                    return Ok("launch");
                }
                Err(format!("bad_command: could not find app, file, or folder {raw:?}"))
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux::open;

#[cfg(not(target_os = "linux"))]
pub fn open(_raw: &str) -> Result<&'static str, String> {
    Err("bad_command: Linux launcher runs on Linux only".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |k| m.get(k).cloned()
    }

    #[test]
    fn classifies_urls_folders_paths_and_apps() {
        let env = env_of(&[("HOME", "/home/alice")]);
        let exists = |p: &Path| {
            matches!(
                p.to_str(),
                Some("/home/alice/Downloads" | "/home/alice/notes.txt" | "/home/alice/.config")
            )
        };
        assert_eq!(
            classify("https://cachyos.org", &env, &exists),
            OpenTarget::Url("https://cachyos.org".into())
        );
        assert_eq!(
            classify("the Downloads folder", &env, &exists),
            OpenTarget::Path(PathBuf::from("/home/alice/Downloads"))
        );
        assert_eq!(
            classify("~/.config", &env, &exists),
            OpenTarget::Path(PathBuf::from("/home/alice/.config"))
        );
        assert_eq!(
            classify("notes.txt", &env, &exists),
            OpenTarget::Path(PathBuf::from("/home/alice/notes.txt"))
        );
        assert_eq!(classify("Chromium", &env, &exists), OpenTarget::App("Chromium".into()));
        assert_eq!(classify("second desktop", &env, &exists), OpenTarget::Workspace(2));
        assert_eq!(classify("workspace 3", &env, &exists), OpenTarget::Workspace(3));
    }

    #[test]
    fn parses_and_matches_niri_windows() {
        let sample = "\
Window ID 2: (focused)
  Title: \"New tab - Chromium\"
  App ID: \"chromium\"
  Workspace ID: 1
Window ID 51:
  Title: \"linux — Dolphin\"
  App ID: \"org.kde.dolphin\"
";
        let wins = parse_niri_windows(sample);
        assert_eq!(wins.len(), 2);
        assert_eq!(find_niri_window(&wins, "Chromium").unwrap().id, 2);
        assert_eq!(find_niri_window(&wins, "dolphin").unwrap().id, 51);
        assert!(find_niri_window(&wins, "blender").is_none());
    }

    #[test]
    fn parses_desktop_entries_and_strips_field_codes() {
        let entry = "\
[Desktop Entry]
Name=Chromium
GenericName=Web Browser
Exec=/usr/bin/chromium --new-window %U
";
        let (name, generic, argv) = parse_desktop_entry(entry).unwrap();
        assert_eq!(name, "Chromium");
        assert_eq!(generic, "Web Browser");
        assert_eq!(argv, vec!["/usr/bin/chromium", "--new-window"]);
        assert!(parse_desktop_entry("[Desktop Entry]\nNoDisplay=true\nExec=foo").is_none());
        assert!(parse_desktop_entry("[Desktop Entry]\nHidden=true\nExec=foo").is_none());
    }

    #[test]
    fn parses_niri_windows_json_response() {
        let sample = r#"{"Ok":{"Windows":[{"id":5,"title":"Gemini","app_id":"com.google.Gemini","layout":{"window_size":[100,200]}},{"id":39,"title":"Search \"hi\"","app_id":"chromium"}]}}"#;
        let wins = parse_niri_windows_json(sample);
        assert_eq!(wins.len(), 2);
        assert_eq!(wins[0].id, 5);
        assert_eq!(wins[0].app_id, "com.google.Gemini");
        assert_eq!(wins[1].title, "Search \"hi\"");
        assert!(find_niri_window(&wins, "search").is_none());
        assert!(find_niri_window(&wins, "chrom").is_none());
        assert!(parse_niri_windows_json(r#"{"Err":"Windows"}"#).is_empty());
    }

    #[test]
    fn parses_fast_local_action_prefixes() {
        assert_eq!(parse_hud_action("top-left"), Some("hud-top-left"));
        assert_eq!(parse_hud_action("bottom-right"), Some("hud-bottom-right"));
        assert_eq!(parse_hud_action("hide"), Some("hud-hide"));
        assert_eq!(parse_hud_action("show"), Some("hud-show"));
        assert_eq!(parse_hud_action("center-middle"), None);

        assert_eq!(parse_overlay_action("clear"), Some("overlay-clear"));
        assert_eq!(parse_overlay_action("undo"), Some("overlay-undo"));
        assert_eq!(parse_overlay_action("explode"), None);

        assert_eq!(parse_media_volume_delta("volume-up-10"), Some((true, 10)));
        assert_eq!(parse_media_volume_delta("volume-up-99"), Some((true, 50)));
        assert_eq!(parse_media_volume_delta("volume-down-0"), Some((false, 1)));
        assert_eq!(parse_media_volume_delta("volume-down-15"), Some((false, 15)));
        assert_eq!(parse_media_volume_delta("volume-set-15"), None);

        for ok in [
            "fastfetch",
            "htop",
            "btop",
            "nvtop",
            "cava",
            "yazi",
            "ncdu",
            "neofetch",
            "top",
            "fish",
        ] {
            assert_eq!(allowlisted_term_cmd(ok), Some(ok));
        }
        for bad in ["sh", "bash -c id", "rm -rf /", "python3", ""] {
            assert_eq!(allowlisted_term_cmd(bad), None, "{bad}");
        }
        assert_eq!(terminal_launch_args("ghostty", "btop"), vec!["-e", "btop"]);
        assert_eq!(terminal_launch_args("wezterm", "htop"), vec!["start", "--", "htop"]);
        assert_eq!(terminal_launch_args("kitty", "yazi"), vec!["yazi"]);
    }
}
