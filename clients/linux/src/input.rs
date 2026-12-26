//! Planned events to Linux input operations, and the background-mode rule.
//!
//! Background mode never touches the pointer or the keyboard: on Linux it
//! acts only through AT-SPI on the bound target's elements (`press #N`,
//! `type #N`, `focus #N`), so coordinate input is refused there. Drive mode
//! posts system input through XTest (X11) or the RemoteDesktop portal
//! (Wayland); both use the operations below.

use freedive_client_core::backend::Input;
use freedive_client_core::lines::Button;
use freedive_client_core::plan::PlannedEvent;
use freedive_client_core::privacy::TargetBinding;
use freedive_client_core::protocol::Mode;

use crate::keysyms;

#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// Absolute pointer position in global points (X11 root pixels).
    Motion {
        x: f64,
        y: f64,
    },
    Button {
        button: Button,
        press: bool,
    },
    /// X button 4 to 7, `count` clicks.
    Scroll {
        x_button: u8,
        count: u32,
    },
    Key {
        keysym: u32,
        press: bool,
    },
    Sleep {
        ms: u64,
    },
}

pub fn ops(events: &[PlannedEvent]) -> Result<Vec<Op>, String> {
    let mut out = Vec::new();
    for e in events {
        match e {
            PlannedEvent::MouseMove { x, y } => out.push(Op::Motion { x: *x, y: *y }),
            PlannedEvent::MouseDown { button } => out.push(Op::Button {
                button: *button,
                press: true,
            }),
            PlannedEvent::MouseUp { button } => out.push(Op::Button {
                button: *button,
                press: false,
            }),
            PlannedEvent::Scroll { dx, dy } => {
                for (b, n) in keysyms::scroll_buttons(*dx, *dy) {
                    out.push(Op::Scroll { x_button: b, count: n });
                }
            }
            PlannedEvent::KeyDown { key } => out.push(Op::Key {
                keysym: keysyms::keysym(key)?,
                press: true,
            }),
            PlannedEvent::KeyUp { key } => out.push(Op::Key {
                keysym: keysyms::keysym(key)?,
                press: false,
            }),
            PlannedEvent::Unicode { text } => {
                for c in text.chars() {
                    let keysym = keysyms::char_keysym(c).ok_or("bad_command: control character in text")?;
                    out.push(Op::Key { keysym, press: true });
                    out.push(Op::Key { keysym, press: false });
                }
            }
            PlannedEvent::Sleep { ms } => out.push(Op::Sleep { ms: *ms }),
        }
    }
    Ok(out)
}

pub const BACKGROUND_REFUSAL: &str = "bad_command: background mode on Linux acts on elements only (press #N, type #N, focus #N); pointer and keys need drive mode";

/// Background and dry-run input: posts nothing. Drive mode gets a real backend.
pub struct ElementsOnly;

impl Input for ElementsOnly {
    fn name(&self) -> &'static str {
        "at-spi"
    }
    fn post(
        &mut self,
        _events: &[PlannedEvent],
        mode: Mode,
        _target: Option<TargetBinding>,
    ) -> Result<&'static str, String> {
        match mode {
            Mode::Background => Err(BACKGROUND_REFUSAL.into()),
            Mode::Drive => Err("bad_command: drive mode was not set up for this session".into()),
            Mode::DryRun | Mode::Guide => Err("bad_command: this mode posts nothing".into()),
        }
    }
}

/// Optional runtime subprocess fallback using `ydotool` for non-Niri Wayland
/// compositors where virtual-keyboard / RemoteDesktop portals are unavailable.
/// Invoked purely as an external binary (zero compile-time linking).
pub struct YdotoolFallback;

impl YdotoolFallback {
    /// Returns true if `ydotool` is found on `PATH`.
    pub fn is_available() -> bool {
        std::env::var_os("PATH").is_some_and(|paths| {
            std::env::split_paths(&paths).any(|dir| {
                let p = dir.join("ydotool");
                p.is_file()
            })
        })
    }

    /// Translate a planned input `Op` into `ydotool` CLI arguments.
    pub fn args_for_op(op: &Op) -> Option<Vec<String>> {
        match op {
            Op::Motion { x, y } => Some(vec![
                "mousemove".into(),
                "--absolute".into(),
                "-x".into(),
                (x.round() as i64).to_string(),
                "-y".into(),
                (y.round() as i64).to_string(),
            ]),
            Op::Button { button, press } => {
                let code = match (button, *press) {
                    (Button::Left, true) => "0x40",
                    (Button::Left, false) => "0x80",
                    (Button::Right, true) => "0x41",
                    (Button::Right, false) => "0x81",
                    (Button::Middle, true) => "0x42",
                    (Button::Middle, false) => "0x82",
                };
                Some(vec!["click".into(), code.into()])
            }
            Op::Scroll { x_button, count } => {
                let n = (*count).max(1) as i32;
                let (axis, delta) = match x_button {
                    4 => ("-y", n),
                    5 => ("-y", -n),
                    6 => ("-x", -n),
                    7 => ("-x", n),
                    _ => return None,
                };
                Some(vec!["mousemove".into(), "-w".into(), axis.into(), delta.to_string()])
            }
            Op::Key { .. } | Op::Sleep { .. } => None,
        }
    }

    /// Execute a sequence of `Op`s via `ydotool` when available.
    pub fn execute_ops(ops: &[Op]) -> Result<&'static str, String> {
        if !Self::is_available() {
            return Err("ydotool not installed on PATH".into());
        }
        for op in ops {
            if let Op::Sleep { ms } = op {
                std::thread::sleep(std::time::Duration::from_millis(*ms));
                continue;
            }
            if let Some(args) = Self::args_for_op(op) {
                let status = std::process::Command::new("ydotool")
                    .args(&args)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .map_err(|e| format!("ydotool spawn failed: {e}"))?;
                if !status.success() {
                    return Err(format!("ydotool exited with status {status}"));
                }
            }
        }
        Ok("ydotool")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_commands_keep_the_page_direction() {
        // Public #322: `scroll X Y DX DY` is in screenshot pixels, DY > 0
        // down. 120 px (the brain's NOTCH_PX) are one click.
        use freedive_client_core::lines::parse;
        use freedive_client_core::plan::{Mapping, plan};

        let map = Mapping {
            region: [0.0, 0.0, 128.0, 96.0],
            frame: [128, 96],
        };
        let scroll = |s: &str| ops(&plan(&parse(s).unwrap(), &map).unwrap()).unwrap();
        assert_eq!(
            scroll("scroll 64 48 0 360")[1..],
            [Op::Scroll { x_button: 5, count: 3 }]
        );
        assert_eq!(
            scroll("scroll 64 48 80 -120")[1..],
            [
                Op::Scroll { x_button: 4, count: 1 },
                Op::Scroll { x_button: 7, count: 1 },
            ]
        );
        assert_eq!(scroll("scroll 64 48 0 3")[1..], [Op::Scroll { x_button: 5, count: 1 }]);
        assert_eq!(
            scroll("scroll 64 48 -80000 0")[1..],
            [Op::Scroll {
                x_button: 6,
                count: 100
            }]
        );
    }

    #[test]
    fn events_to_ops() {
        let ev = vec![
            PlannedEvent::MouseMove { x: 10.5, y: 20.5 },
            PlannedEvent::MouseDown { button: Button::Left },
            PlannedEvent::MouseUp { button: Button::Left },
            PlannedEvent::Scroll { dx: 0, dy: -6 },
            PlannedEvent::KeyDown { key: "ctrl".into() },
            PlannedEvent::KeyUp { key: "ctrl".into() },
            PlannedEvent::Unicode { text: "é\n".into() },
            PlannedEvent::Sleep { ms: 5 },
        ];
        let o = ops(&ev).unwrap();
        assert_eq!(o[0], Op::Motion { x: 10.5, y: 20.5 });
        assert_eq!(o[3], Op::Scroll { x_button: 5, count: 2 });
        assert_eq!(
            o[4],
            Op::Key {
                keysym: 0xffe3,
                press: true
            }
        );
        assert_eq!(
            &o[6..10],
            &[
                Op::Key {
                    keysym: 0xe9,
                    press: true
                },
                Op::Key {
                    keysym: 0xe9,
                    press: false
                },
                Op::Key {
                    keysym: 0xff0d,
                    press: true
                },
                Op::Key {
                    keysym: 0xff0d,
                    press: false
                },
            ]
        );
        assert!(ops(&[PlannedEvent::KeyDown { key: "hyper".into() }]).is_err());
        assert!(ops(&[PlannedEvent::Unicode { text: "\u{7}".into() }]).is_err());
    }

    #[test]
    fn background_never_posts_coordinates() {
        let mut i = ElementsOnly;
        let r = i.post(&[PlannedEvent::MouseMove { x: 1.0, y: 1.0 }], Mode::Background, None);
        assert_eq!(r, Err(BACKGROUND_REFUSAL.into()));
        assert!(i.post(&[], Mode::Guide, None).is_err());
    }

    #[test]
    fn ydotool_formats_pointer_and_scroll_ops() {
        assert_eq!(
            YdotoolFallback::args_for_op(&Op::Motion { x: 100.4, y: 200.6 }),
            Some(vec![
                "mousemove".into(),
                "--absolute".into(),
                "-x".into(),
                "100".into(),
                "-y".into(),
                "201".into(),
            ])
        );
        assert_eq!(
            YdotoolFallback::args_for_op(&Op::Button {
                button: Button::Left,
                press: true,
            }),
            Some(vec!["click".into(), "0x40".into()])
        );
        assert_eq!(
            YdotoolFallback::args_for_op(&Op::Scroll { x_button: 5, count: 3 }),
            Some(vec!["mousemove".into(), "-w".into(), "-y".into(), "-3".into()])
        );
    }
}
