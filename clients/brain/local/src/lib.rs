//! Whole-utterance matches only. No subprocess, shell, network or input injection.
//! The brain submits the returned intent to its usual policy and acknowledgement path.
use std::ffi::{CStr, c_char};

fn number(word: &str) -> Option<u8> {
    match word {
        "one" | "won" | "first" => Some(1),
        "two" | "too" | "to" | "second" => Some(2),
        "three" | "tree" | "third" => Some(3),
        "four" | "fore" | "for" | "fourth" => Some(4),
        "five" | "fifth" => Some(5),
        "six" | "sixth" => Some(6),
        "seven" | "seventh" => Some(7),
        "eight" | "ate" | "eighth" => Some(8),
        "nine" | "ninth" => Some(9),
        _ => word.parse().ok(),
    }
}

fn route(text: &str, browser: bool) -> Option<String> {
    if text.len() > 120 || text.contains(['\n', '\r']) {
        return None;
    }
    let words: Vec<_> = text.split_whitespace().collect();
    let w = words.as_slice();
    match w {
        ["set", rest @ ..] | ["turn", rest @ ..] | rest
            if matches!(rest.first(), Some(&"volume" | &"brightness" | &"the")) =>
        {
            let rest = rest.strip_prefix(&["the"]).unwrap_or(rest);
            if let [device @ ("volume" | "brightness"), args @ ..] = rest {
                let args = args.strip_prefix(&["to"]).unwrap_or(args);
                let value = match args {
                    [v, "percent"] => *v,
                    [v] => v.strip_suffix('%')?,
                    _ => return None,
                };
                let value = number(value)?;
                if value <= 100 && (*device != "brightness" || value >= 5) {
                    return Some(format!("open freedive-media-{device}-{value}"));
                }
            }
        }
        _ => {}
    }
    // Only named targets, never arbitrary command text or arguments.
    if let ["start" | "launch", name @ ..] | ["switch", "to", name @ ..] = w {
        let name = name.strip_prefix(&["the"]).unwrap_or(name);
        let target = match name {
            [
                app @ ("firefox" | "chrome" | "chromium" | "brave" | "terminal" | "browser" | "files" | "dolphin"
                | "kitty" | "alacritty" | "konsole" | "thunar" | "spotify" | "discord" | "telegram" | "obsidian"
                | "blender" | "gimp" | "vlc" | "zed"),
            ] => *app,
            ["google", "chrome"] => "chrome",
            ["file", "manager"] => "file manager",
            ["vs", "code"] | ["visual", "studio", "code"] => "visual studio code",
            _ => "",
        };
        if !target.is_empty() {
            return Some(format!("open {target}"));
        }
    }
    let fixed = match w {
        // Overlay & HUD controls
        ["clear" | "hide", "overlay"]
        | ["clear" | "hide", "the", "overlay"]
        | ["clear", "drawings"]
        | ["clear", "all", "drawings"] => return Some("open freedive-overlay-clear".into()),
        ["undo", "overlay"]
        | ["undo", "the", "overlay"]
        | ["undo", "drawing"]
        | ["undo", "last", "drawing"]
        | ["erase", "last"]
        | ["erase", "last", "drawing"] => return Some("open freedive-overlay-undo".into()),
        ["hide", "bar"] | ["hide", "the", "bar"] | ["hide", "freedive", "bar"] | ["hide", "free", "dive", "bar"] => {
            return Some("open freedive-hud-hide".into());
        }
        ["show", "bar"] | ["show", "the", "bar"] | ["show", "freedive", "bar"] | ["show", "free", "dive", "bar"] => {
            return Some("open freedive-hud-show".into());
        }
        ["move", "window", "to", "workspace", "number", n] => {
            let n = number(n)?;
            if !(1..=9).contains(&n) {
                return None;
            }
            return Some(format!("press cmd+shift+{n}"));
        }
        ["move", rest @ ..] => {
            let rest = rest.strip_prefix(&["the"]).unwrap_or(rest);
            let rest = rest
                .strip_prefix(&["freedive"])
                .or_else(|| rest.strip_prefix(&["free", "dive"]))
                .unwrap_or(rest);
            match rest {
                [
                    "bar",
                    "to",
                    v @ ("top" | "bottom"),
                    h @ ("left" | "center" | "middle" | "right"),
                ] => {
                    let h = if *h == "middle" { "center" } else { *h };
                    return Some(format!("open freedive-hud-{v}-{h}"));
                }
                _ => return None,
            }
        }
        ["switch" | "go" | "jump", "to", "next", "workspace"] => "cmd+pagedown",
        ["switch" | "go" | "jump", "to", "previous", "workspace"] => "cmd+pageup",
        ["switch" | "go" | "jump", "to", "workspace", "number", n]
        | ["workspace", "number", n]
        | ["work", "space", n]
        | ["switch", "to", "work", "space", n] => {
            let n = number(n)?;
            if !(1..=9).contains(&n) {
                return None;
            }
            return Some(format!("press cmd+{n}"));
        }
        ["last" | "recent", "workspace"] | ["switch", "back", "to", "previous", "workspace"] => "cmd+tab",
        ["focus" | "switch", "to", "the", "left", "monitor"]
        | ["focus" | "switch", "to", "left", "monitor"]
        | ["focus", "monitor", "left"] => "cmd+shift+left",
        ["focus" | "switch", "to", "the", "right", "monitor"]
        | ["focus" | "switch", "to", "right", "monitor"]
        | ["focus", "monitor", "right"] => "cmd+shift+right",
        ["cycle", "column", "width"] | ["resize", "column"] | ["cycle" | "switch", "layout"] => "cmd+r",
        ["toggle", "tabbed", "display"] => "cmd+w",
        ["float"] | ["unfloat"] | ["toggle", "float" | "floating"] | ["float" | "unfloat", "window"] => "cmd+t",
        ["center", "column" | "window"] => "cmd+c",
        [
            "focus" | "switch",
            "to",
            dir @ ("left" | "right" | "up" | "down"),
            "window",
        ]
        | ["focus", "window", dir @ ("left" | "right" | "up" | "down")] => return Some(format!("press cmd+{dir}")),
        ["show", "desktop", "overview"]
        | ["over", "view"]
        | ["flash", "overview"]
        | ["show", "workspaces" | "overview"] => "cmd+o",
        ["louder"] | ["turn", "it", "up"] | ["increase", "volume"] => {
            return Some("open freedive-media-volume-up".into());
        }
        ["quieter"] | ["turn", "it", "down"] | ["decrease", "volume"] => {
            return Some("open freedive-media-volume-down".into());
        }
        ["mute", "mic" | "microphone"] | ["mute", "the", "mic" | "microphone"] => {
            return Some("open freedive-media-mute-mic".into());
        }
        ["unmute", "mic" | "microphone"] | ["unmute", "the", "mic" | "microphone"] => {
            return Some("open freedive-media-unmute-mic".into());
        }
        ["play", "pause"] | ["toggle", "playback" | "music"] => {
            return Some("open freedive-media-play-pause".into());
        }
        ["resume", "music" | "playback"] => return Some("open freedive-media-play".into()),
        ["skip", "track" | "song"] | ["next", "song"] => return Some("open freedive-media-next".into()),
        ["previous", "song"] => return Some("open freedive-media-previous".into()),
        ["switch" | "go" | "jump", "to", rest @ ..] | rest if browser => {
            let rest = rest.strip_prefix(&["the"]).unwrap_or(rest);
            match rest {
                ["show", "downloads"] | ["open", "browser", "downloads"] => "control+j",
                ["show" | "open", "browser", "history"] => "control+h",
                ["bookmark", "page"] => "control+d",
                ["restore", "tab"] | ["bring", "back", "closed", "tab"] => "control+shift+t",
                ["hard", "refresh" | "reload"] => "control+shift+r",
                ["focus", "location", "bar"] | ["select", "address", "bar"] => "control+l",
                ["next", "tab"] => "control+tab",
                ["previous", "tab"] => "control+shift+tab",
                ["last", "tab"] => "control+9",
                ["tab", n] | ["tab", "number", n] | [n, "tab"] => {
                    let n = number(n)?;
                    // Ctrl+9 means last, even with ten or more tabs.
                    if !(1..=8).contains(&n) {
                        return None;
                    }
                    return Some(format!("press control+{n}"));
                }
                _ => return None,
            }
        }
        _ => return None,
    };
    Some(format!("press {fixed}"))
}

/// # Safety
/// `text` must be a valid NUL-terminated C string. `out` must be writable for
/// `capacity` bytes. Neither pointer is retained. False leaves output unused.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn freedive_route_v1(text: *const c_char, browser: bool, out: *mut u8, capacity: usize) -> bool {
    if text.is_null() || out.is_null() {
        return false;
    }
    let Ok(text) = (unsafe { CStr::from_ptr(text) }).to_str() else {
        return false;
    };
    let Some(line) = route(text, browser) else {
        return false;
    };
    if line.len() >= capacity {
        return false;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(line.as_ptr(), out, line.len());
        out.add(line.len()).write(0);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoped() {
        for s in ["tab too", "switch to the second tab", "go to tab 2"] {
            assert_eq!(route(s, true).as_deref(), Some("press control+2"));
            assert_eq!(route(s, false), None);
        }
        for s in [
            "tab 9",
            "tab 0",
            "tab 2 and close",
            "type tab 2",
            "volume 101%",
            "brightness 0%",
            "volume 25%;",
            "tab\n2",
        ] {
            assert_eq!(route(s, true), None, "{s}");
        }
        assert_eq!(
            route("set the volume to 30 percent", false).as_deref(),
            Some("open freedive-media-volume-30")
        );
    }

    #[test]
    fn overlay_hud_media_and_niri() {
        assert_eq!(
            route("clear overlay", false).as_deref(),
            Some("open freedive-overlay-clear")
        );
        assert_eq!(
            route("undo overlay", false).as_deref(),
            Some("open freedive-overlay-undo")
        );
        assert_eq!(
            route("erase last", false).as_deref(),
            Some("open freedive-overlay-undo")
        );
        assert_eq!(
            route("move freedive bar to bottom right", false).as_deref(),
            Some("open freedive-hud-bottom-right")
        );
        assert_eq!(
            route("move bar to top center", false).as_deref(),
            Some("open freedive-hud-top-center")
        );
        assert_eq!(route("hide bar", false).as_deref(), Some("open freedive-hud-hide"));
        assert_eq!(
            route("show freedive bar", false).as_deref(),
            Some("open freedive-hud-show")
        );
        assert_eq!(
            route("mute mic", false).as_deref(),
            Some("open freedive-media-mute-mic")
        );
        assert_eq!(
            route("unmute mic", false).as_deref(),
            Some("open freedive-media-unmute-mic")
        );
        assert_eq!(
            route("play pause", false).as_deref(),
            Some("open freedive-media-play-pause")
        );
        assert_eq!(route("float", false).as_deref(), Some("press cmd+t"));
        assert_eq!(route("unfloat", false).as_deref(), Some("press cmd+t"));
        assert_eq!(route("toggle float", false).as_deref(), Some("press cmd+t"));
        assert_eq!(route("center column", false).as_deref(), Some("press cmd+c"));
        assert_eq!(route("cycle layout", false).as_deref(), Some("press cmd+r"));
        assert_eq!(route("flash overview", false).as_deref(), Some("press cmd+o"));
        assert_eq!(route("show workspaces", false).as_deref(), Some("press cmd+o"));
        assert_eq!(route("move bar to nowhere left", false), None);
    }
}
