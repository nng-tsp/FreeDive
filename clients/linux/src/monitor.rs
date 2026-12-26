//! The user's input, watched without consuming it, for the core runner's
//! `RunHooks.user_events`.
//!
//! X11: XInput2 raw events on the root window (every key, button and motion,
//! whatever window has focus). Events from an XTest device are the agent's
//! own (drive mode posts through XTest), so they carry `EVENT_TAG` and the
//! arbiter ignores them.
//!
//! Wayland: a client can not see global keys. The GlobalShortcuts portal
//! binds a stop shortcut the user confirms in the compositor; any activation
//! stops everything at once.
//!
//! The OS side runs on its own thread and sends here through a channel.

use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Instant;

use freedive_client_core::safety::{EVENT_TAG, UserEvent, UserEventKind};

/// XInput2 raw event types (XI2.h).
pub const XI_RAW_KEY_PRESS: u16 = 13;
pub const XI_RAW_KEY_RELEASE: u16 = 14;
pub const XI_RAW_BUTTON_PRESS: u16 = 15;
pub const XI_RAW_BUTTON_RELEASE: u16 = 16;
pub const XI_RAW_MOTION: u16 = 17;

/// One raw XI2 event to a user event. `escape` are the keycodes that carry
/// the Escape keysym; `xtest` the XTest slave device ids.
pub fn from_raw(evtype: u16, detail: u32, sourceid: u16, escape: &[u32], xtest: &[u16], t: f64) -> Option<UserEvent> {
    let kind = match evtype {
        XI_RAW_KEY_PRESS => UserEventKind::KeyDown {
            escape: escape.contains(&detail),
        },
        XI_RAW_KEY_RELEASE => UserEventKind::KeyUp,
        XI_RAW_BUTTON_PRESS if (4..=7).contains(&detail) => UserEventKind::Scroll,
        XI_RAW_BUTTON_PRESS => UserEventKind::MouseDown,
        XI_RAW_BUTTON_RELEASE if (4..=7).contains(&detail) => return None,
        XI_RAW_BUTTON_RELEASE => UserEventKind::MouseUp,
        XI_RAW_MOTION => UserEventKind::MouseMove,
        _ => return None,
    };
    let tag = if xtest.contains(&sourceid) { EVENT_TAG } else { 0 };
    Some(UserEvent { kind, tag, t })
}

/// XTest devices are named "Virtual core XTEST pointer" / "... keyboard".
pub fn is_xtest_device(name: &str) -> bool {
    name.contains("XTEST")
}

/// Shortcut id bound through the GlobalShortcuts portal.
pub const STOP_SHORTCUT_ID: &str = "freefall-stop";
pub const STOP_SHORTCUT_TRIGGER: &str = "LOGO+Escape";

/// What the OS side sends to the session.
#[derive(Debug, Clone, PartialEq)]
pub enum Signal {
    /// A key, button or pointer event: Esc twice and user takeover are the
    /// core arbiter's call.
    User(UserEvent),
    /// The stop shortcut: stop everything at once.
    Stop,
}

pub fn shortcut_activated(id: &str) -> Option<Signal> {
    (id == STOP_SHORTCUT_ID).then_some(Signal::Stop)
}

/// The stop shortcut only counts when the compositor says which keys trigger
/// it (`trigger_description` from BindShortcuts): a binding the user never
/// confirmed, or one with no keys, is no way to stop the agent.
pub fn bound_trigger(shortcuts: &[(String, String)]) -> Result<String, String> {
    shortcuts
        .iter()
        .find(|(id, trigger)| id == STOP_SHORTCUT_ID && !trigger.trim().is_empty())
        .map(|(_, trigger)| trigger.trim().to_string())
        .ok_or_else(|| "the compositor bound no keys to the stop shortcut".into())
}

/// The app id Freefall registers with the portal before binding the stop
/// shortcut (public #906): GNOME refuses BindShortcuts from an unregistered
/// host app with "An app id is required". The portal accepts an id only when
/// a `.desktop` file of that basename is installed, so FREEDIVE_APP_ID names
/// another one (for example the id a package manager gave the AppImage).
pub const DEFAULT_APP_ID: &str = "ai.freefall.app";

pub fn app_id(env: Option<String>) -> String {
    env.map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_APP_ID.into())
}

/// Registering is best-effort: portals before xdg-desktop-portal 1.19 have
/// no Registry, and KDE and wlroots bind shortcuts without one. Only when
/// binding then fails does the registration error matter, so it is added
/// to the bind error instead of stopping the monitor on its own.
pub fn bind_error(err: String, app_id: &str, registered: &Result<(), String>) -> String {
    match registered {
        Ok(()) => err,
        Err(why) => format!(
            "{err}; registering the portal app id {app_id:?} failed ({why}): install {app_id}.desktop \
             or set FREEDIVE_APP_ID to the id of an installed .desktop file"
        ),
    }
}

/// Two Escape presses at the same instant: the core arbiter's "Esc twice",
/// which stops everything. How a stop reaches the session through
/// `RunHooks.user_events`.
pub fn stop_events(t: f64) -> [UserEvent; 2] {
    let esc = UserEvent {
        kind: UserEventKind::KeyDown { escape: true },
        tag: 0,
        t,
    };
    [esc, esc]
}

/// The session's end of the monitor thread. A thread that dies (lost X
/// connection, portal closed) is reported as a stop: the user would
/// otherwise have no way to stop the agent.
#[derive(Debug)]
pub struct ChannelMonitor {
    rx: Receiver<Signal>,
    start: Instant,
    dead: bool,
    /// `idle()` keeps its own sender, so the channel never disconnects.
    _keep: Option<Sender<Signal>>,
}

impl ChannelMonitor {
    pub fn new() -> (ChannelMonitor, Sender<Signal>) {
        let (tx, rx) = channel();
        (
            ChannelMonitor {
                rx,
                start: Instant::now(),
                dead: false,
                _keep: None,
            },
            tx,
        )
    }

    /// A monitor with no OS side, for modes that post nothing (dry-run,
    /// Guide) when no real monitor could start: it never reports anything,
    /// in particular never a disconnect (which would read as a stop).
    pub fn idle() -> ChannelMonitor {
        let (tx, rx) = channel();
        ChannelMonitor {
            rx,
            start: Instant::now(),
            dead: false,
            _keep: Some(tx),
        }
    }

    /// Events since the last call, for `RunHooks.user_events`. Never blocks.
    pub fn drain(&mut self) -> Vec<UserEvent> {
        let mut out = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(Signal::User(e)) => out.push(e),
                Ok(Signal::Stop) => out.extend(stop_events(self.start.elapsed().as_secs_f64())),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if !self.dead {
                        self.dead = true;
                        out.extend(stop_events(self.start.elapsed().as_secs_f64()));
                    }
                    break;
                }
            }
        }
        out
    }
}

/// Parse bytes read from a terminal (in non-canonical mode) into stop/user
/// signals. `has_follow_up` indicates whether additional bytes arrived within
/// a short timeout after a leading `0x1b` byte (distinguishing an arrow/CSI
/// escape sequence from a standalone Esc press).
pub fn parse_terminal_bytes(bytes: &[u8], has_follow_up: bool, t: f64) -> Vec<Signal> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            // Ctrl+C or 'q'/'Q': immediate stop.
            0x03 | b'q' | b'Q' => {
                out.push(Signal::Stop);
                i += 1;
            }
            0x1b => {
                // CSI (`ESC [`) or SS3 (`ESC O`): arrow/function key sequence, not Escape.
                if i + 1 < bytes.len() && matches!(bytes[i + 1], b'[' | b'O') {
                    out.push(Signal::User(UserEvent {
                        kind: UserEventKind::KeyDown { escape: false },
                        tag: 0,
                        t,
                    }));
                    // Consume the rest of this escape sequence.
                    i += 2;
                    while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                        i += 1;
                    }
                    if i < bytes.len() {
                        i += 1;
                    }
                } else if i + 1 < bytes.len() && bytes[i + 1] == 0x1b {
                    // Two raw Escape bytes back-to-back: count both immediately.
                    out.push(Signal::User(UserEvent {
                        kind: UserEventKind::KeyDown { escape: true },
                        tag: 0,
                        t,
                    }));
                    i += 1;
                } else if has_follow_up && i + 1 == bytes.len() {
                    // Leading ESC byte whose sequence bytes are waiting to be read.
                    out.push(Signal::User(UserEvent {
                        kind: UserEventKind::KeyDown { escape: false },
                        tag: 0,
                        t,
                    }));
                    i += 1;
                } else {
                    out.push(Signal::User(UserEvent {
                        kind: UserEventKind::KeyDown { escape: true },
                        tag: 0,
                        t,
                    }));
                    i += 1;
                }
            }
            _ => {
                out.push(Signal::User(UserEvent {
                    kind: UserEventKind::KeyDown { escape: false },
                    tag: 0,
                    t,
                }));
                i += 1;
            }
        }
    }
    out
}

/// Linux terminal fallback stop monitor (used on Wayland compositors without
/// `org.freedesktop.portal.GlobalShortcuts`, such as Niri 26.04).
#[cfg(target_os = "linux")]
pub mod terminal {
    use super::*;
    use std::io::Read;
    use std::sync::atomic::{AtomicBool, Ordering};

    const STDIN_FD: i32 = 0;
    const TCSANOW: i32 = 0;
    const ISIG: u32 = 0x0001;
    const ICANON: u32 = 0x0002;
    const ECHO: u32 = 0x0008;
    const VTIME: usize = 5;
    const VMIN: usize = 6;
    const POLLIN: i16 = 1;
    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;
    const SIG_DFL: usize = 0;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Termios {
        c_iflag: u32,
        c_oflag: u32,
        c_cflag: u32,
        c_lflag: u32,
        c_line: u8,
        c_cc: [u8; 32],
        c_ispeed: u32,
        c_ospeed: u32,
    }

    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }

    unsafe extern "C" {
        fn tcgetattr(fd: i32, termios_p: *mut Termios) -> i32;
        fn tcsetattr(fd: i32, optional_actions: i32, termios_p: *const Termios) -> i32;
        fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
        fn signal(signum: i32, handler: usize) -> usize;
        fn raise(sig: i32) -> i32;
    }

    // Stored once so an async-signal-safe SIGINT/SIGTERM handler can restore
    // the terminal before letting the default handler terminate the process.
    static SAVED_ACTIVE: AtomicBool = AtomicBool::new(false);
    static mut SAVED_TERMIOS: Termios = Termios {
        c_iflag: 0,
        c_oflag: 0,
        c_cflag: 0,
        c_lflag: 0,
        c_line: 0,
        c_cc: [0; 32],
        c_ispeed: 0,
        c_ospeed: 0,
    };

    extern "C" fn restore_on_signal(sig: i32) {
        // SAFETY: `tcsetattr`, `signal`, and `raise` are async-signal-safe.
        // `SAVED_TERMIOS` is written only before `SAVED_ACTIVE` is set to true.
        unsafe {
            if SAVED_ACTIVE.load(Ordering::Acquire) {
                let _ = tcsetattr(STDIN_FD, TCSANOW, &raw const SAVED_TERMIOS);
            }
            let _ = signal(sig, SIG_DFL);
            let _ = raise(sig);
        }
    }

    /// Restores the original terminal attributes when dropped.
    pub struct TermGuard {
        orig: Termios,
    }

    impl Drop for TermGuard {
        fn drop(&mut self) {
            SAVED_ACTIVE.store(false, Ordering::Release);
            // SAFETY: restores the saved termios attributes on stdin.
            unsafe {
                let _ = tcsetattr(STDIN_FD, TCSANOW, &self.orig);
                let _ = signal(SIGINT, SIG_DFL);
                let _ = signal(SIGTERM, SIG_DFL);
            }
        }
    }

    /// Switch stdin to non-canonical, no-echo mode (keeping `ISIG` enabled so
    /// Ctrl+C terminates immediately) and spawn a reader thread that sends
    /// standalone Esc presses and `q`/`Q`/`Ctrl+C` to `tx`.
    pub fn start(tx: Sender<Signal>) -> Result<TermGuard, String> {
        let mut orig = Termios {
            c_iflag: 0,
            c_oflag: 0,
            c_cflag: 0,
            c_lflag: 0,
            c_line: 0,
            c_cc: [0; 32],
            c_ispeed: 0,
            c_ospeed: 0,
        };
        // SAFETY: valid pointer to `Termios` and stdin fd.
        if unsafe { tcgetattr(STDIN_FD, &mut orig) } != 0 {
            return Err(format!(
                "terminal stop monitor: tcgetattr failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        let mut raw = orig;
        raw.c_lflag &= !(ICANON | ECHO);
        raw.c_lflag |= ISIG;
        raw.c_cc[VMIN] = 1;
        raw.c_cc[VTIME] = 0;

        // SAFETY: install signal handler after saving `orig` before switching modes.
        unsafe {
            SAVED_TERMIOS = orig;
            SAVED_ACTIVE.store(true, Ordering::Release);
            let _ = signal(SIGINT, restore_on_signal as *const () as usize);
            let _ = signal(SIGTERM, restore_on_signal as *const () as usize);
            if tcsetattr(STDIN_FD, TCSANOW, &raw) != 0 {
                SAVED_ACTIVE.store(false, Ordering::Release);
                let _ = signal(SIGINT, SIG_DFL);
                let _ = signal(SIGTERM, SIG_DFL);
                return Err(format!(
                    "terminal stop monitor: tcsetattr failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }

        let guard = TermGuard { orig };
        std::thread::Builder::new()
            .name("freefall-term-stop".into())
            .spawn(move || {
                let start = Instant::now();
                let mut stdin = std::io::stdin();
                let mut buf = [0u8; 32];
                loop {
                    let Ok(n) = stdin.read(&mut buf) else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    let slice = &buf[..n];
                    let has_follow_up = if slice.last() == Some(&0x1b) {
                        let mut pfd = PollFd {
                            fd: STDIN_FD,
                            events: POLLIN,
                            revents: 0,
                        };
                        // SAFETY: single valid `PollFd` with a 25 ms timeout.
                        unsafe { poll(&mut pfd, 1, 25) > 0 && (pfd.revents & POLLIN) != 0 }
                    } else {
                        false
                    };
                    let t = start.elapsed().as_secs_f64();
                    for sig in parse_terminal_bytes(slice, has_follow_up, t) {
                        if tx.send(sig).is_err() {
                            return;
                        }
                    }
                }
            })
            .map_err(|err| format!("terminal stop thread: {err}"))?;
        Ok(guard)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_portal_app_id_defaults_and_can_be_overridden() {
        assert_eq!(app_id(None), DEFAULT_APP_ID);
        assert_eq!(app_id(Some("  ".into())), DEFAULT_APP_ID);
        assert_eq!(app_id(Some("io.example.Freefall".into())), "io.example.Freefall");
    }

    #[test]
    fn a_failed_registration_is_named_only_when_binding_fails() {
        // public #906: GNOME refuses BindShortcuts with "An app id is required".
        let bind = "An app id is required".to_string();
        assert_eq!(bind_error(bind.clone(), DEFAULT_APP_ID, &Ok(())), bind);
        let e = bind_error(bind, "ai.freefall.app", &Err("App info not found".into()));
        assert!(e.starts_with("An app id is required; registering"), "{e}");
        assert!(
            e.contains("ai.freefall.app.desktop") && e.contains("FREEDIVE_APP_ID"),
            "{e}"
        );
    }
    use freedive_client_core::safety::{Decision, InputArbiter};

    #[test]
    fn raw_events_map_and_xtest_is_tagged() {
        let esc = [9];
        let key = from_raw(XI_RAW_KEY_PRESS, 9, 3, &esc, &[4, 5], 1.0).unwrap();
        assert_eq!((key.kind, key.tag), (UserEventKind::KeyDown { escape: true }, 0));
        let ours = from_raw(XI_RAW_KEY_PRESS, 9, 5, &esc, &[4, 5], 1.0).unwrap();
        assert_eq!(ours.tag, EVENT_TAG);
        assert_eq!(
            from_raw(XI_RAW_KEY_PRESS, 38, 3, &esc, &[], 1.0).unwrap().kind,
            UserEventKind::KeyDown { escape: false }
        );
        assert_eq!(
            from_raw(XI_RAW_BUTTON_PRESS, 4, 3, &esc, &[], 1.0).unwrap().kind,
            UserEventKind::Scroll
        );
        assert_eq!(from_raw(XI_RAW_BUTTON_RELEASE, 5, 3, &esc, &[], 1.0), None);
        assert_eq!(
            from_raw(XI_RAW_BUTTON_PRESS, 1, 3, &esc, &[], 1.0).unwrap().kind,
            UserEventKind::MouseDown
        );
        assert_eq!(
            from_raw(XI_RAW_MOTION, 0, 3, &esc, &[], 1.0).unwrap().kind,
            UserEventKind::MouseMove
        );
        assert_eq!(from_raw(2, 0, 3, &esc, &[], 1.0), None);
        assert!(is_xtest_device("Virtual core XTEST keyboard"));
        assert!(!is_xtest_device("AT Translated Set 2 keyboard"));
    }

    fn kills(events: &[UserEvent], arbiter: &mut InputArbiter) -> bool {
        events.iter().any(|e| arbiter.observe(*e, true) == Decision::KillAll)
    }

    #[test]
    fn a_stop_or_a_dead_thread_is_esc_twice_to_the_core() {
        let (mut m, tx) = ChannelMonitor::new();
        assert!(m.drain().is_empty());
        let user = from_raw(XI_RAW_KEY_PRESS, 38, 3, &[9], &[], 0.1).unwrap();
        tx.send(Signal::User(user)).unwrap();
        assert_eq!(m.drain(), vec![user]);
        // A single real Esc earlier does not change the outcome.
        let mut a = InputArbiter::new();
        assert!(!kills(
            &[UserEvent {
                kind: UserEventKind::KeyDown { escape: true },
                tag: 0,
                t: 99.0
            }],
            &mut a
        ));
        tx.send(shortcut_activated(STOP_SHORTCUT_ID).unwrap()).unwrap();
        assert!(kills(&m.drain(), &mut a), "the stop shortcut stops everything");
        assert_eq!(shortcut_activated("other"), None);
        drop(tx);
        assert!(
            kills(&m.drain(), &mut InputArbiter::new()),
            "a dead monitor stops everything"
        );
        assert!(m.drain().is_empty(), "reported once");
    }

    #[test]
    fn an_idle_monitor_never_reports_a_stop() {
        let mut m = ChannelMonitor::idle();
        for _ in 0..5 {
            assert!(m.drain().is_empty(), "no disconnect, no Esc twice");
        }
    }

    #[test]
    fn the_stop_shortcut_needs_keys_the_compositor_bound() {
        let s = |id: &str, t: &str| (id.to_string(), t.to_string());
        assert_eq!(
            bound_trigger(&[s(STOP_SHORTCUT_ID, "Super+Escape")]),
            Ok("Super+Escape".into())
        );
        assert!(bound_trigger(&[s(STOP_SHORTCUT_ID, "  ")]).is_err());
        assert!(bound_trigger(&[s("other", "Ctrl+Q")]).is_err());
        assert!(bound_trigger(&[]).is_err());
    }

    #[test]
    fn terminal_bytes_distinguish_escape_from_csi_and_stop_keys() {
        // Standalone Escape triggers escape: true.
        assert_eq!(
            parse_terminal_bytes(&[0x1b], false, 1.0),
            vec![Signal::User(UserEvent {
                kind: UserEventKind::KeyDown { escape: true },
                tag: 0,
                t: 1.0,
            })]
        );
        // Escape with pending follow-up bytes is treated as a sequence prefix, not Escape.
        assert_eq!(
            parse_terminal_bytes(&[0x1b], true, 1.0),
            vec![Signal::User(UserEvent {
                kind: UserEventKind::KeyDown { escape: false },
                tag: 0,
                t: 1.0,
            })]
        );
        // Arrow key CSI sequence (ESC [ A) is consumed as a single non-Escape press.
        assert_eq!(
            parse_terminal_bytes(b"\x1b[A", false, 1.0),
            vec![Signal::User(UserEvent {
                kind: UserEventKind::KeyDown { escape: false },
                tag: 0,
                t: 1.0,
            })]
        );
        // Double Escape back-to-back produces two escape: true events (kills immediately).
        let dbl = parse_terminal_bytes(&[0x1b, 0x1b], false, 2.0);
        assert_eq!(dbl.len(), 2);
        let mut a = InputArbiter::new();
        let killed = dbl.iter().any(|s| match s {
            Signal::User(e) => a.observe(*e, false) == Decision::KillAll,
            Signal::Stop => true,
        });
        assert!(killed);
        // q, Q, and Ctrl+C stop immediately.
        assert_eq!(parse_terminal_bytes(b"q", false, 0.0), vec![Signal::Stop]);
        assert_eq!(parse_terminal_bytes(b"Q", false, 0.0), vec![Signal::Stop]);
        assert_eq!(parse_terminal_bytes(&[0x03], false, 0.0), vec![Signal::Stop]);
    }
}
