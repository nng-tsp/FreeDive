//! Freefall client for Linux.
//!
//! The session, protocol, safety and privacy rules come from
//! `freedive-client-core`. This crate adds the Linux backends:
//!
//! - X11 ([`x11`]): full screen from the root window (the default); Private
//!   mode pastes only the bound process's own window pixmaps (Composite,
//!   `_NET_WM_PID` plus the /proc start time) onto a black frame, and fails
//!   closed: a window shows only after the Damage extension reports the app
//!   drew into it. Drive-mode input with XTest. Esc twice from XInput2 raw events.
//! - Wayland ([`portal_dbus`]): the ScreenCast portal (monitor source for full
//!   screen, window source for Private mode) with frames from PipeWire
//!   (`pipewire` feature); drive-mode input through the RemoteDesktop portal;
//!   the GlobalShortcuts portal binds a stop shortcut that stops everything.
//! - Accessibility on both ([`atspi`], [`ax`], [`atspi_dbus`]): AT-SPI over
//!   D-Bus, only the target's own connections (pid plus start time), checked
//!   again for every bus name met while walking. Background mode acts through
//!   Action, EditableText and Component.GrabFocus, never the pointer. Password
//!   text is never read. Full-screen sessions do not touch AT-SPI at all.
//!
//! `platform: "linux"` in session.create comes from the client name (core
//! `platform_of`). User input reaches the session through the core runner's
//! `RunHooks.user_events`; acting modes are refused without a working stop
//! monitor.
//!
//! Everything OS-specific is behind `cfg(target_os = "linux")`; the rules
//! (pixels, ownership, paint tracking, the AT-SPI walk, key maps, event
//! mapping, portal parsing) are pure and tested on any OS.

pub mod atspi;
pub mod ax;
pub mod display;
pub mod hud;
pub mod input;
pub mod keysyms;
pub mod launcher;
pub mod monitor;
pub mod niri_actions;
pub mod overlay;
pub mod pixels;
pub mod portal;
pub mod proc;
pub mod target;
pub mod voice;
pub mod wayland_input;
pub mod windows;

#[cfg(target_os = "linux")]
pub mod atspi_dbus;
#[cfg(target_os = "linux")]
pub mod portal_dbus;
#[cfg(all(target_os = "linux", feature = "pipewire"))]
pub mod pw;
#[cfg(target_os = "linux")]
pub mod x11;

use freedive_client_core::backend::Backends;
use freedive_client_core::consent::Gate;
use freedive_client_core::fakes;
use freedive_client_core::privacy::TargetBinding;
use freedive_client_core::protocol::Mode;
use freedive_client_core::runner::{self, Args, FAKE_TARGET, RunHooks};
use freedive_client_core::safety::ConfirmPolicy;
use freedive_client_core::session::UserMonitor;

use crate::display::DisplayServer;
use crate::monitor::ChannelMonitor;

/// FreeDive client identifier.
pub const CLIENT_NAME: &str = concat!(
    "freedive-linux/",
    env!("CARGO_PKG_VERSION_MAJOR"),
    ".",
    env!("CARGO_PKG_VERSION_MINOR")
);

/// Default to `--mode drive` when the user omits `--mode`.
pub fn with_default_mode(args: Vec<String>) -> Vec<String> {
    if args.iter().any(|a| a == "--mode" || a == "--help" || a == "-h") {
        return args;
    }
    let mut out = Vec::with_capacity(args.len() + 2);
    out.push("--mode".into());
    out.push("drive".into());
    out.extend(args);
    out
}

/// Async-signal-safe stop flag triggered by SIGINT (Ctrl+C) or SIGTERM.
#[cfg(target_os = "linux")]
static STOP_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Async-signal-safe push-to-talk toggle flag triggered by SIGUSR1.
#[cfg(target_os = "linux")]
static PTT_TOGGLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "linux")]
extern "C" fn on_ptt_signal(_sig: i32) {
    PTT_TOGGLED.store(true, std::sync::atomic::Ordering::Release);
}

#[cfg(target_os = "linux")]
extern "C" fn on_stop_signal(sig: i32) {
    use std::sync::atomic::Ordering;
    unsafe extern "C" {
        fn signal(signum: i32, handler: usize) -> usize;
        fn raise(sig: i32) -> i32;
    }
    // First Ctrl+C/SIGTERM asks the session loop to release all held keys and
    // exit cleanly. A second signal forces immediate termination.
    if STOP_REQUESTED.swap(true, Ordering::AcqRel) {
        unsafe {
            let _ = signal(sig, 0); // SIG_DFL
            let _ = raise(sig);
        }
    }
}

#[cfg(target_os = "linux")]
pub fn install_signal_handlers() {
    use std::sync::atomic::Ordering;
    unsafe extern "C" {
        fn signal(signum: i32, handler: usize) -> usize;
    }
    STOP_REQUESTED.store(false, Ordering::Release);
    PTT_TOGGLED.store(false, Ordering::Release);
    const SIGINT: i32 = 2;
    const SIGUSR1: i32 = 10;
    const SIGTERM: i32 = 15;
    unsafe {
        let _ = signal(SIGINT, on_stop_signal as *const () as usize);
        let _ = signal(SIGTERM, on_stop_signal as *const () as usize);
        let _ = signal(SIGUSR1, on_ptt_signal as *const () as usize);
    }
}

#[cfg(target_os = "linux")]
pub fn take_ptt_toggle() -> bool {
    PTT_TOGGLED.swap(false, std::sync::atomic::Ordering::AcqRel)
}

#[cfg(target_os = "linux")]
pub fn stop_requested() -> bool {
    STOP_REQUESTED.load(std::sync::atomic::Ordering::Acquire)
}

#[cfg(not(target_os = "linux"))]
pub fn install_signal_handlers() {}

#[cfg(not(target_os = "linux"))]
pub fn stop_requested() -> bool {
    false
}

/// Shown before the first frame: what is shared, with whom, and how to stop.
pub fn disclosure(a: &Args) -> String {
    let what = match &a.private {
        Some(name) => format!("only the windows of {name} (Private mode)"),
        None => "your full screen (display 1)".into(),
    };
    format!(
        "Freefall is sharing {what} with the brain at {} until this run ends. \
         Press Esc twice to stop everything (on Wayland: the stop shortcut you confirm).",
        a.brain
    )
}

/// Shown in the drive-mode consent prompt before backends are initialized.
pub fn drive_stop_hint(server: DisplayServer) -> &'static str {
    match server {
        DisplayServer::X11 => "press Esc twice anywhere (or Ctrl+C in this terminal)",
        DisplayServer::Wayland => {
            "press the GlobalShortcuts stop shortcut (Super+Escape) if bound, or focus this terminal and press Esc twice, q, or Ctrl+C"
        }
        DisplayServer::None => "press Esc twice or Ctrl+C",
    }
}

/// The real backends for one run, with the app instance `--private` resolved
/// to and the user-input monitor (None when none could start).
pub struct Real {
    pub backends: Backends,
    pub target: Option<TargetBinding>,
    pub monitor: Option<ChannelMonitor>,
    /// Why no monitor started; folded into the "needs a way to stop" refusal
    /// so a portal error (for example "An app id is required") is visible.
    pub monitor_error: Option<String>,
    /// When set, GlobalShortcuts was unavailable on Wayland so the terminal
    /// stop monitor will be started right after the consent prompt completes.
    pub terminal_stop: Option<std::sync::mpsc::Sender<monitor::Signal>>,
}

/// Acting modes need a way for the user to stop the agent.
pub fn require_monitor(mode: Mode, monitor: Option<ChannelMonitor>) -> Result<ChannelMonitor, String> {
    match monitor {
        Some(m) => Ok(m),
        None if mode.posts_nothing() => Ok(ChannelMonitor::idle()),
        None if std::env::var("FREEDIVE_GUI").as_deref() == Ok("1") => {
            eprintln!(
                "[monitor] GlobalShortcuts/system stop monitor unavailable for {} mode; \
                 continuing in GUI mode with dashboard stop channel",
                mode.as_str()
            );
            Ok(ChannelMonitor::idle())
        }
        None => Err(format!(
            "{} mode needs a way to stop the agent (Esc twice on X11, a bound stop shortcut on Wayland), and none is available",
            mode.as_str()
        )),
    }
}

/// The refusal with why the stop monitor did not start (public #906): the
/// portal's own words, such as "An app id is required", instead of only
/// "none is available".
pub fn with_cause(why: String, cause: Option<String>) -> String {
    match cause {
        Some(c) => format!("{why}: {c}"),
        None => why,
    }
}

/// The Linux client's own flag, after the shared ones in `--help`.
pub const MAX_WIDTH_USAGE: &str = "       [--max-width N]  scale screenshots down to at most N px wide (default 1280; \
     smaller widths cut vision latency, public #1225)";

/// Smallest and largest `--max-width`.
pub const MAX_WIDTH_RANGE: std::ops::RangeInclusive<u32> = 320..=7680;

/// Take `--max-width N` out of the arguments (the shared parser does not know
/// it): the rest, and the width when given.
pub fn take_max_width(args: Vec<String>) -> Result<(Vec<String>, Option<u32>), String> {
    let mut rest = Vec::with_capacity(args.len());
    let mut width = None;
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        if arg != "--max-width" {
            rest.push(arg);
            continue;
        }
        let value = it.next().ok_or("--max-width needs a value")?;
        let w: u32 = value
            .parse()
            .ok()
            .filter(|w| MAX_WIDTH_RANGE.contains(w))
            .ok_or_else(|| {
                format!(
                    "--max-width must be a number from {} to {}",
                    MAX_WIDTH_RANGE.start(),
                    MAX_WIDTH_RANGE.end()
                )
            })?;
        width = Some(w);
    }
    Ok((rest, width))
}

struct CursorShutdownGuard;

impl Drop for CursorShutdownGuard {
    fn drop(&mut self) {
        hud::shutdown_cursor();
    }
}

struct LauncherHooksGuard;

impl Drop for LauncherHooksGuard {
    fn drop(&mut self) {
        launcher::set_hud_hook(None);
        launcher::set_overlay_hook(None);
    }
}

struct OverlayScreenshotGuard;

impl Drop for OverlayScreenshotGuard {
    fn drop(&mut self) {
        pixels::set_overlay_snapshot_source(None);
    }
}

/// Whether live overlays are composited into captured screenshots before JPEG
/// encoding (`FREEDIVE_OVERLAY_IN_SCREENSHOTS`, enabled by default).
pub fn parse_overlay_in_screenshots(raw: Option<&str>) -> bool {
    match raw {
        Some(v) => !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "no" | "off"),
        None => true,
    }
}

pub fn overlay_in_screenshots_enabled() -> bool {
    parse_overlay_in_screenshots(std::env::var("FREEDIVE_OVERLAY_IN_SCREENSHOTS").ok().as_deref())
}

fn install_launcher_hooks(hud_ctrl: hud::HudController, overlay_ctrl: overlay::OverlayController) {
    launcher::set_hud_hook(Some(Box::new(move |action| match action {
        "hide" => {
            hud_ctrl.set_visible(false);
            Ok("hud-hide")
        }
        "show" => {
            hud_ctrl.set_visible(true);
            Ok("hud-show")
        }
        other => {
            let anchor =
                hud::HudAnchor::parse(other).ok_or_else(|| format!("bad_command: unsupported HUD anchor {other:?}"))?;
            hud_ctrl.set_anchor(anchor);
            Ok(launcher::parse_hud_action(other).unwrap_or("hud-top-center"))
        }
    })));
    launcher::set_overlay_hook(Some(Box::new(move |action| match action {
        "clear" => {
            overlay_ctrl.clear();
            Ok("overlay-clear")
        }
        "undo" => {
            overlay_ctrl.undo();
            Ok("overlay-undo")
        }
        other => Err(format!("bad_command: unsupported overlay action {other:?}")),
    })));
}

fn dispatch_overlay_event(overlay: &mut overlay::ScreenOverlay, event: &freedive_client_core::protocol::BrainEvent) {
    use freedive_client_core::protocol::BrainEvent;
    match event {
        BrainEvent::SessionCreated(c) => overlay.set_session_id(&c.session),
        BrainEvent::InkDraw(ink) => overlay.apply_ink(&ink.shape, ink.params.clone(), ink.color.clone()),
        BrainEvent::Commands(batch) => {
            for cmd in &batch.cmds {
                if freedive_client_core::session::is_draw_line(&cmd.line) {
                    overlay.apply_line(&cmd.line);
                }
            }
        }
        _ => {}
    }
}

/// Default parking position near the center-top of the focused output (below the HUD pill).
pub fn park_cursor_pos(out: Option<(i32, i32, i32, i32)>) -> (i32, i32) {
    match out {
        Some((_, _, w, h)) if w > 0 && h > 0 => (w / 2, (h / 5).clamp(110, 260)),
        _ => (640, 140),
    }
}

/// Run against the brain with the real Linux backends.
pub fn run_real(a: &Args, mut output: impl FnMut(String)) -> Result<(), String> {
    install_signal_handlers();
    let is_drive = a.mode == Mode::Drive;
    let drive_consent = if is_drive {
        output("consent: drive mode auto-approved (Ctrl+C to stop)".into());
        output(disclosure(a));
        true
    } else {
        false
    };
    let real = real_backends(a.mode, a.private.as_deref())?;
    eprintln!("[input] backend={}", real.backends.input.name());
    let mut hud = hud::StatusHud::start(hud::HudState::Working);
    let _cursor_guard = CursorShutdownGuard;
    let overlay = std::sync::Arc::new(std::sync::Mutex::new(overlay::ScreenOverlay::start(format!(
        "run-{}",
        std::process::id()
    ))));
    let (overlay_ctrl, overlay_snap) = overlay
        .lock()
        .map(|o| {
            o.set_cursor_sync(is_drive);
            (o.controller(), Some(o.snapshot_handle()))
        })
        .unwrap_or((overlay::OverlayController::default(), None));
    if overlay_in_screenshots_enabled() {
        pixels::set_overlay_snapshot_source(overlay_snap);
    }
    let _overlay_shot_guard = OverlayScreenshotGuard;
    install_launcher_hooks(hud.controller(), overlay_ctrl);
    let _launcher_hooks_guard = LauncherHooksGuard;
    let monitor = require_monitor(a.mode, real.monitor).map_err(|why| with_cause(why, real.monitor_error.clone()))?;
    #[cfg(target_os = "linux")]
    let term_guard = std::sync::Arc::new(std::sync::Mutex::new(None::<monitor::terminal::TermGuard>));
    #[cfg(target_os = "linux")]
    let after_consent: Option<runner::AfterConsent> = real.terminal_stop.map(|tx| {
        let slot = term_guard.clone();
        let cause = real.monitor_error.clone();
        Box::new(move || {
            let guard = monitor::terminal::start(tx)?;
            if let Ok(mut g) = slot.lock() {
                *g = Some(guard);
            }
            if let Some(why) = cause {
                eprintln!(
                    "note: GlobalShortcuts unavailable ({why}); emergency stop is active in this terminal \
                     (focus this terminal and press Esc twice, q, or Ctrl+C to stop everything)"
                );
            }
            Ok(())
        }) as runner::AfterConsent
    });
    #[cfg(not(target_os = "linux"))]
    let after_consent: Option<runner::AfterConsent> = None;
    let hud_rx = hud.take_action_rx();
    let start_t = std::time::Instant::now();
    let mut base_monitor = user_monitor(monitor);
    let user_events: UserMonitor = Box::new(move || {
        let mut events = base_monitor();
        if let Some(rx) = &hud_rx {
            while let Ok(action) = rx.try_recv() {
                if matches!(action, hud::HudAction::StopTask | hud::HudAction::Quit) {
                    events.extend(monitor::stop_events(start_t.elapsed().as_secs_f64()).iter().cloned());
                }
            }
        }
        events
    });
    let overlay_ev = overlay.clone();
    let overlay_fs = overlay.clone();
    let hooks = RunHooks {
        // Unused without --private (full screen binds nothing).
        target: real.target.unwrap_or(FAKE_TARGET),
        user_events,
        // Skip interactive consent prompts in drive mode; other modes use the terminal gate.
        consent: (!is_drive).then(|| Gate::terminal(a.yes).sharing(disclosure(a))),
        drive_consent,
        confirm: if is_drive {
            ConfirmPolicy::Approve
        } else {
            ConfirmPolicy::Deny
        },
        after_consent,
        owner_token: None,
        extra_capabilities: vec!["draw".into()],
        on_event: Some(Box::new(move |ev| {
            if let Ok(mut o) = overlay_ev.lock() {
                dispatch_overlay_event(&mut o, ev);
            }
        })),
        on_frame_size: Some(Box::new(move |fw, fh| {
            if let Ok(o) = overlay_fs.lock() {
                o.set_frame_size(fw, fh);
            }
        })),
    };
    let result = runner::run_with_output(CLIENT_NAME, a, real.backends, hooks, output);
    if let Ok(mut o) = overlay.lock() {
        o.shutdown();
    }
    #[cfg(target_os = "linux")]
    if let Ok(mut g) = term_guard.lock() {
        g.take();
    }
    result
}

/// Seamless continuous voice + drive loop: keeps the brain session, ScreenCast
/// PipeWire stream, virtual input devices, and mic recorder alive across
/// utterances until `Ctrl+C` (SIGINT) / `SIGTERM` / `Esc` twice.
#[cfg(target_os = "linux")]
pub fn run_voice_real(a: &Args, mut output: impl FnMut(String)) -> Result<(), String> {
    use freedive_client_core::owner;
    use freedive_client_core::protocol::BrainEvent;
    use freedive_client_core::session::{Client, ClientConfig};
    use freedive_client_core::transport::WsTransport;
    use std::time::{Duration, Instant};

    install_signal_handlers();
    // Connect to the brain first so a missing brain fails cleanly without
    // opening the ScreenCast portal or microphone.
    let transport = WsTransport::connect(&a.brain, Duration::from_secs(5))?;
    let real = real_backends(a.mode, a.private.as_deref())?;
    let input_name = real.backends.input.name();
    eprintln!("[input] backend={input_name}");
    output(format!(
        "[freedive] mode={} input={input_name} (no prompts; Ctrl+C to stop and release all keys)",
        a.mode.as_str()
    ));

    let mut cfg = ClientConfig::new(CLIENT_NAME);
    cfg.mode = a.mode;
    cfg.drive_consent = a.mode == Mode::Drive;
    cfg.confirm = if a.mode == Mode::Drive {
        ConfirmPolicy::Approve
    } else {
        ConfirmPolicy::Deny
    };
    cfg.owner_token = owner::from_env(&a.brain);
    cfg.extra_capabilities.push("draw".into());

    let mut c = Client::new(cfg, transport, real.backends);
    let mut stop_sent = false;
    let start_t = Instant::now();
    c.set_user_monitor(Box::new(move || {
        if stop_requested() && !stop_sent {
            stop_sent = true;
            monitor::stop_events(start_t.elapsed().as_secs_f64()).to_vec()
        } else {
            Vec::new()
        }
    }));

    let created = c.start(Duration::from_secs(5))?;
    let use_brain_mic = created.stt.as_deref() == Some("parakeet:v2");
    let mic = if use_brain_mic {
        c.send_custom_event("voice.mic.start")?;
        None
    } else {
        Some(voice::MicStream::start(voice::VadConfig::default())?)
    };
    let mic_label = match &mic {
        Some(m) => m.backend,
        None => "sherpa-silero-parakeet",
    };
    output(format!(
        "[freedive] session {} connected (mic={mic_label}, brain={})",
        created.session, created.brain
    ));
    let mut hud = hud::StatusHud::start(hud::HudState::Listening);
    let _cursor_guard = CursorShutdownGuard;
    let mut overlay = overlay::ScreenOverlay::start(&created.session);
    overlay.set_cursor_sync(a.mode == Mode::Drive);
    if overlay_in_screenshots_enabled() {
        pixels::set_overlay_snapshot_source(Some(overlay.snapshot_handle()));
    }
    let _overlay_shot_guard = OverlayScreenshotGuard;
    install_launcher_hooks(hud.controller(), overlay.controller());
    let _launcher_hooks_guard = LauncherHooksGuard;
    let mut has_frame = c.capture_once()?;
    if has_frame && let Some([fw, fh]) = c.last_frame_size() {
        overlay.set_frame_size(fw, fh);
    }
    output("[freedive] ready — speak a command (Ctrl+C to stop; SIGUSR1 toggles PTT)".into());

    let mut printed_results = 0usize;
    let mut printed_said = 0usize;
    let mut task_active = false;
    let mut transcribing = false;
    let mut last_frame = Instant::now();
    let mut speaking = false;
    let mut local_ptt_muted = false;
    let mut current_utterance: Vec<u8> = Vec::new();
    let mut queued: Option<Vec<u8>> = None;
    let mut heard_text: Option<String> = None;
    let mut last_action: Option<String> = None;

    let toggle_ptt = |c: &mut Client<WsTransport>,
                      local_ptt_muted: &mut bool,
                      speaking: &mut bool,
                      current_utterance: &mut Vec<u8>,
                      hud: &mut hud::StatusHud| {
        if use_brain_mic {
            if let Err(err) = c.send_custom_event("voice.ptt.toggle") {
                eprintln!("[voice] ptt toggle error: {err}");
            }
        } else {
            *local_ptt_muted = !*local_ptt_muted;
            if *local_ptt_muted {
                *speaking = false;
                current_utterance.clear();
                eprintln!("[voice] local mic muted (PTT)");
                hud.show(hud::HudContent::expanded(
                    hud::HudState::Thinking,
                    None,
                    Some("Mic muted (PTT)".into()),
                ));
            } else {
                eprintln!("[voice] local mic live (PTT)");
                hud.hold_then_listen(hud::HudContent::expanded(
                    hud::HudState::Listening,
                    None,
                    Some("Mic live".into()),
                ));
            }
        }
    };

    let send_utterance =
        |c: &mut Client<WsTransport>, pcm: &[u8], transcribing: &mut bool, hud: &mut hud::StatusHud| {
            hud.set(hud::HudState::Thinking);
            for chunk in pcm.chunks(voice::CHUNK_BYTES) {
                if let Err(err) = c.send_audio_chunk(chunk) {
                    eprintln!("[voice] audio send error: {err}");
                    *transcribing = false;
                    hud.hold_then_listen(hud::HudContent::expanded(
                        hud::HudState::Error,
                        None,
                        Some("Audio send failed".into()),
                    ));
                    return;
                }
            }
            if let Err(err) = c.send_audio_end() {
                eprintln!("[voice] audio end error: {err}");
                *transcribing = false;
                hud.hold_then_listen(hud::HudContent::expanded(
                    hud::HudState::Error,
                    None,
                    Some("Audio send failed".into()),
                ));
            } else {
                *transcribing = true;
            }
        };

    let mut quit_requested = false;
    while !stop_requested() && !c.stopped() && !quit_requested {
        c.poll_user()?;
        if stop_requested() || c.stopped() {
            break;
        }
        if take_ptt_toggle() {
            toggle_ptt(
                &mut c,
                &mut local_ptt_muted,
                &mut speaking,
                &mut current_utterance,
                &mut hud,
            );
        }
        while let Some(action) = hud.poll_action() {
            match action {
                hud::HudAction::StopTask => {
                    if let Err(err) = c.send_text("stop") {
                        eprintln!("[hud] stop task send error: {err}");
                    }
                    task_active = false;
                    last_action = None;
                    hud.hold_then_listen(hud::HudContent::expanded(
                        hud::HudState::Working,
                        heard_text.take(),
                        Some("Stopped task".into()),
                    ));
                }
                hud::HudAction::TogglePtt => {
                    toggle_ptt(
                        &mut c,
                        &mut local_ptt_muted,
                        &mut speaking,
                        &mut current_utterance,
                        &mut hud,
                    );
                }
                hud::HudAction::SaveScreenshot => {
                    if let Err(err) = c.send_text("save this screenshot") {
                        eprintln!("[hud] save screenshot send error: {err}");
                        hud.hold_then_listen(hud::HudContent::expanded(
                            hud::HudState::Error,
                            heard_text.clone(),
                            Some("Screenshot request failed".into()),
                        ));
                    } else {
                        hud.show(hud::HudContent::expanded(
                            hud::HudState::Working,
                            heard_text.clone(),
                            Some("Saving screenshot…".into()),
                        ));
                    }
                }
                hud::HudAction::Quit => {
                    quit_requested = true;
                    break;
                }
            }
        }
        if quit_requested {
            break;
        }
        if let Some(m) = &mic {
            let mut disconnected = false;
            loop {
                let ev = match m.rx.try_recv() {
                    Ok(ev) => ev,
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                };
                if local_ptt_muted {
                    continue;
                }
                match ev {
                    voice::VoiceEvent::SpeechStart => {
                        speaking = true;
                        current_utterance.clear();
                        if !task_active && !transcribing {
                            hud.set(hud::HudState::Listening);
                        }
                        eprintln!("[voice] listening...");
                    }
                    voice::VoiceEvent::Audio(pcm) => {
                        current_utterance.extend_from_slice(&pcm);
                    }
                    voice::VoiceEvent::UtteranceEnd => {
                        speaking = false;
                        let pcm = std::mem::take(&mut current_utterance);
                        if pcm.is_empty() {
                            continue;
                        }
                        if transcribing {
                            // Drop short noise blips while STT is in flight; keep only the latest utterance.
                            if pcm.len() < voice::CHUNK_BYTES * 3 {
                                continue;
                            }
                            queued = Some(pcm);
                            eprintln!("[voice] queued (waiting for current transcription)...");
                        } else if task_active {
                            // Send immediately so the brain can preempt/override the running task.
                            if pcm.len() < voice::CHUNK_BYTES * 3 {
                                continue;
                            }
                            eprintln!("[voice] interrupting active task...");
                            send_utterance(&mut c, &pcm, &mut transcribing, &mut hud);
                        } else {
                            eprintln!("[voice] transcribing...");
                            send_utterance(&mut c, &pcm, &mut transcribing, &mut hud);
                        }
                    }
                }
            }
            if disconnected {
                eprintln!("[voice] microphone capture stream disconnected");
                hud.show(hud::HudContent::expanded(
                    hud::HudState::Error,
                    heard_text.clone(),
                    Some("Microphone disconnected".into()),
                ));
                break;
            }
        }
        match c.pump(Duration::from_millis(20))? {
            Some(BrainEvent::Label(l)) => match l.label.as_str() {
                "Listening" => {
                    if !task_active && last_action.is_none() {
                        hud.set(hud::HudState::Listening);
                    }
                }
                "Recording" => hud.show(hud::HudContent::expanded(
                    hud::HudState::Thinking,
                    heard_text.clone(),
                    Some("Recording - click HUD to finish".into()),
                )),
                "Thinking" => {
                    if let Some(d) = l.detail.filter(|s| !s.trim().is_empty()) {
                        heard_text = Some(d);
                        last_action = None;
                        hud.show(hud::HudContent::expanded(
                            hud::HudState::Thinking,
                            heard_text.clone(),
                            Some("Thinking…".into()),
                        ));
                    } else {
                        hud.show(hud::HudContent::expanded(
                            hud::HudState::Thinking,
                            heard_text.clone(),
                            Some("Thinking…".into()),
                        ));
                    }
                }
                "Working" => {
                    hud.show(hud::HudContent::expanded(
                        hud::HudState::Working,
                        heard_text.clone(),
                        last_action.clone().or_else(|| Some("Working…".into())),
                    ));
                }
                other => {
                    let trimmed = other.trim();
                    if !trimmed.is_empty() {
                        let text = match l.detail.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                            Some(d) => format!("{trimmed} · {d}"),
                            None => trimmed.to_string(),
                        };
                        last_action = Some(text.clone());
                        hud.show(hud::HudContent::expanded(
                            hud::HudState::Working,
                            heard_text.clone(),
                            Some(text),
                        ));
                    }
                }
            },
            Some(BrainEvent::InkDraw(ink)) => {
                overlay.apply_ink(&ink.shape, ink.params, ink.color);
            }
            Some(BrainEvent::Commands(batch)) => {
                let mut draw_count = 0usize;
                for cmd in &batch.cmds {
                    if freedive_client_core::session::is_draw_line(&cmd.line) {
                        overlay.apply_line(&cmd.line);
                        draw_count += 1;
                    }
                }
                if let Some(first) = batch
                    .cmds
                    .iter()
                    .find(|c| !freedive_client_core::session::is_draw_line(&c.line))
                {
                    let desc = hud::human_action_label(&first.line);
                    if std::env::var_os("FREEDIVE_GUI").is_some() {
                        eprintln!("[action] {desc}");
                    }
                    last_action = Some(desc.clone());
                    hud.show(hud::HudContent::expanded(
                        hud::HudState::Working,
                        heard_text.clone(),
                        Some(desc),
                    ));
                } else if draw_count > 0 {
                    let desc = if draw_count == 1 {
                        "Drawing on screen".to_string()
                    } else {
                        format!("Drawing {draw_count} annotations")
                    };
                    last_action = Some(desc.clone());
                    hud.show(hud::HudContent::expanded(
                        hud::HudState::Working,
                        heard_text.clone(),
                        Some(desc),
                    ));
                } else {
                    hud.show(hud::HudContent::expanded(
                        hud::HudState::Working,
                        heard_text.clone(),
                        last_action.clone().or_else(|| Some("Working…".into())),
                    ));
                }
            }
            Some(BrainEvent::Say(s)) => {
                let trimmed = s.text.trim();
                if !trimmed.is_empty() {
                    last_action = Some(trimmed.to_string());
                    hud.show(hud::HudContent::expanded(
                        hud::HudState::Working,
                        heard_text.clone(),
                        Some(trimmed.to_string()),
                    ));
                }
            }
            Some(BrainEvent::TaskUpdated(t)) => match t.state.as_str() {
                "active" => {
                    transcribing = false;
                    task_active = true;
                    if !t.title.trim().is_empty() {
                        heard_text = Some(t.title.clone());
                    }
                    hud.show(hud::HudContent::expanded(
                        hud::HudState::Thinking,
                        heard_text.clone(),
                        last_action.clone().or_else(|| Some("Thinking…".into())),
                    ));
                    // Shortcuts can dispatch against the current mapping. Defer the
                    // expensive capture until the command has had a chance to run,
                    // provided at least one initial frame has already been sent.
                    if t.instant && has_frame {
                        last_frame = Instant::now();
                    } else if !has_frame || last_frame.elapsed() >= Duration::from_millis(500) {
                        if c.capture_once()? {
                            has_frame = true;
                            if let Some([fw, fh]) = c.last_frame_size() {
                                overlay.set_frame_size(fw, fh);
                            }
                        }
                        last_frame = Instant::now();
                    }
                }
                "done" | "stopped" => {
                    transcribing = false;
                    task_active = false;
                    for r in &c.results[printed_results..] {
                        output(format!(
                            "{} ok={} {}",
                            r.cmd_id,
                            r.ok,
                            r.error.as_deref().unwrap_or_default()
                        ));
                    }
                    printed_results = c.results.len();
                    for s in &c.said[printed_said..] {
                        output(format!("say: {s}"));
                        last_action = Some(s.clone());
                    }
                    printed_said = c.said.len();
                    for line in c.log.drain(..) {
                        if !line.contains("audio_ignored") {
                            eprintln!("[freedive] {line}");
                        }
                    }
                    if let Some(next_pcm) = queued.take() {
                        eprintln!("[voice] transcribing queued command...");
                        send_utterance(&mut c, &next_pcm, &mut transcribing, &mut hud);
                    } else if !speaking && !stop_requested() && !c.stopped() {
                        if heard_text.is_some() || last_action.is_some() {
                            hud.hold_then_listen(hud::HudContent::expanded(
                                hud::HudState::Working,
                                heard_text.take(),
                                last_action.take().or_else(|| Some("Done".into())),
                            ));
                        } else {
                            hud.set(hud::HudState::Listening);
                        }
                        output("[freedive] ready — listening for next command...".into());
                    }
                }
                _ => {}
            },
            Some(BrainEvent::Error(e)) => {
                transcribing = false;
                if e.code == "client_exit" {
                    output("[freedive] closing on voice command".into());
                    break;
                } else if e.code == "audio_ignored" {
                    // Junk/silence transcript dropped silently.
                    if let Some(next_pcm) = queued.take() {
                        eprintln!("[voice] transcribing queued command...");
                        send_utterance(&mut c, &next_pcm, &mut transcribing, &mut hud);
                    } else if !task_active {
                        hud.set(hud::HudState::Listening);
                    }
                } else {
                    if matches!(e.code.as_str(), "audio" | "audio_empty" | "audio_busy") {
                        eprintln!("[voice] {}", e.message);
                    } else {
                        eprintln!("[brain] {}: {}", e.code, e.message);
                    }
                    task_active = false;
                    if let Some(next_pcm) = queued.take() {
                        eprintln!("[voice] transcribing queued command...");
                        send_utterance(&mut c, &next_pcm, &mut transcribing, &mut hud);
                    } else {
                        let msg = if e.message.trim().is_empty() {
                            e.code.clone()
                        } else {
                            e.message.clone()
                        };
                        hud.hold_then_listen(hud::HudContent::expanded(
                            hud::HudState::Error,
                            heard_text.take(),
                            Some(msg),
                        ));
                        last_action = None;
                    }
                }
            }
            _ => {}
        }
        if task_active && c.results.len() > printed_results {
            hud.show(hud::HudContent::expanded(
                hud::HudState::Working,
                heard_text.clone(),
                last_action.clone().or_else(|| Some("Working…".into())),
            ));
        }
        if task_active && last_frame.elapsed() >= Duration::from_secs(1) {
            if c.capture_once()? {
                has_frame = true;
                if let Some([fw, fh]) = c.last_frame_size() {
                    overlay.set_frame_size(fw, fh);
                }
            }
            last_frame = Instant::now();
        }
    }

    overlay.shutdown();
    let released = c.release_input();
    if !released.is_empty() {
        output(format!("[freedive] released: {}", released.join(", ")));
    }
    output("[freedive] stopped cleanly".into());
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn run_voice_real(_a: &Args, _output: impl FnMut(String)) -> Result<(), String> {
    Err("continuous voice mode runs on Linux only; use --fake --text \"...\" here".into())
}

/// The core's `UserMonitor`: the session polls it between brain messages and
/// before every command.
pub fn user_monitor(mut monitor: ChannelMonitor) -> UserMonitor {
    Box::new(move || monitor.drain())
}

/// Take `--verbose` and `--debug-save-audio` out of the arguments before shared parsing.
pub fn take_extra_flags(args: Vec<String>) -> (Vec<String>, bool, bool) {
    let mut rest = Vec::with_capacity(args.len());
    let mut verbose = false;
    let mut debug_save_audio = false;
    for arg in args {
        match arg.as_str() {
            "--verbose" => verbose = true,
            "--debug-save-audio" => debug_save_audio = true,
            _ => rest.push(arg),
        }
    }
    (rest, verbose, debug_save_audio)
}

/// The binary: `--fake` runs the fake backends on any OS; otherwise the real
/// Linux backends (Linux only).
pub fn main() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--overlay-test") {
        return runner::exit_code(overlay::run_overlay_test());
    }
    let (args, max_width) = match take_max_width(args) {
        Ok(split) => split,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let (args, verbose, debug_save_audio) = take_extra_flags(args);
    wayland_input::set_verbose(verbose);
    if debug_save_audio {
        // Inherited by the spawned Python brain process when starting from source.
        unsafe {
            std::env::set_var("FREEDIVE_DEBUG_SAVE_AUDIO", "1");
        }
    }
    if let Some(width) = max_width {
        pixels::set_frame_width(width);
    }
    let args = with_default_mode(args);
    let a = match runner::parse_args_with_drive(&args, true) {
        Ok(a) => a,
        Err(e) => {
            if e.starts_with("usage:") || e.contains("\nusage:") {
                let updated = e.replace("dry-run|background|guide", "dry-run|background|guide|drive");
                eprintln!("{updated}");
                eprintln!("{MAX_WIDTH_USAGE}");
                eprintln!("       [--verbose]      log low-level Wayland input events (evdev, coords)");
                eprintln!("       [--debug-save-audio] save last utterance WAV to /tmp/freedive_last_utt.wav");
                eprintln!(
                    "       [--overlay-test] show sample click-through overlay for 3 s, verify cache PNG/JSON, and exit"
                );
            } else {
                eprintln!("{e}");
            }
            return 2;
        }
    };
    let print = |line: String| println!("{line}");
    let result = if a.fake {
        let mut hooks = RunHooks::fake();
        if a.mode == Mode::Drive && a.text.is_some() {
            println!("consent: drive mode auto-approved (Ctrl+C to stop)");
            hooks.drive_consent = true;
            hooks.confirm = ConfirmPolicy::Approve;
        }
        let backends = fakes::backends(a.private.as_ref().map(|_| FAKE_TARGET)).0;
        runner::run_with_output(CLIENT_NAME, &a, backends, hooks, print)
    } else if a.text.is_none() {
        run_voice_real(&a, print)
    } else {
        run_real(&a, print)
    };
    runner::exit_code(result)
}

/// The Linux backends for this session.
pub fn real_backends(mode: Mode, private: Option<&str>) -> Result<Real, String> {
    #[cfg(target_os = "linux")]
    {
        linux::build(mode, private)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (mode, private);
        Err("the real Linux backends run on Linux only; use --fake here".into())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use freedive_client_core::backend::{Accessibility, AxAction, Input};
    use freedive_client_core::privacy::{AxNode, ProcessProbe};
    use freedive_client_core::protocol::AxElement;
    use std::io::IsTerminal;

    use crate::display::{self, DisplayServer};
    use crate::proc::ProcProbe;
    use crate::target::{self, Candidate};

    /// How long `--private NAME` waits for the app to register on the AT-SPI
    /// bus after `DbusSource::connect` turned accessibility on, and how often
    /// it looks (see [`target::resolve_waiting`]).
    const REGISTER_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
    const REGISTER_POLL: std::time::Duration = std::time::Duration::from_millis(250);

    fn atspi_candidates(src: &mut atspi_dbus::DbusSource, probe: &ProcProbe) -> Vec<Candidate> {
        src.app_names()
            .into_iter()
            .filter_map(|(pid, name)| {
                let start_time = probe.start_time(pid)?;
                let mut names = crate::proc::names(pid);
                names.push(name);
                Some(Candidate {
                    binding: TargetBinding { pid, start_time },
                    names,
                })
            })
            .collect()
    }

    pub fn build(mode: Mode, private: Option<&str>) -> Result<Real, String> {
        let server = display::detect(&|k| std::env::var(k).ok());
        let probe = ProcProbe;
        let (monitor, tx) = ChannelMonitor::new();
        // AT-SPI only in Private mode: full screen reads no app's tree, so it
        // neither connects to the accessibility bus nor turns it on.
        let mut atspi = match private {
            Some(_) => Some(
                atspi_dbus::DbusSource::connect()
                    .map_err(|err| format!("Private mode needs the AT-SPI bus (at-spi2-core): {err}"))?,
            ),
            None => None,
        };
        match server {
            DisplayServer::None => Err("no graphical session (DISPLAY or WAYLAND_DISPLAY is not set)".into()),
            DisplayServer::X11 => {
                let x = x11::X11::connect()?;
                let target = match (private, atspi.as_mut()) {
                    (Some(name), Some(a)) => Some(target::resolve_waiting(name, REGISTER_WAIT, REGISTER_POLL, || {
                        let mut candidates = x.candidates(&probe);
                        candidates.extend(atspi_candidates(a, &probe));
                        candidates
                    })?),
                    _ => None,
                };
                let capture = x11::X11Capture::new(x, target)?;
                let input: Box<dyn Input> = if mode == Mode::Drive {
                    Box::new(x11::XTestInput::new(x11::X11::connect()?)?)
                } else {
                    Box::new(input::ElementsOnly)
                };
                let (monitor, monitor_error) = match x11::start_monitor(tx) {
                    Ok(()) => (Some(monitor), None),
                    Err(err) => (None, Some(err)),
                };
                Ok(Real {
                    backends: Backends {
                        capture: Box::new(capture),
                        ax: ax_backend(atspi),
                        input,
                        probe: Box::new(ProcProbe),
                    },
                    target,
                    monitor,
                    monitor_error,
                    terminal_stop: None,
                })
            }
            DisplayServer::Wayland => {
                let target = match (private, atspi.as_mut()) {
                    (Some(name), Some(a)) => Some(target::resolve_waiting(name, REGISTER_WAIT, REGISTER_POLL, || {
                        atspi_candidates(a, &probe)
                    })?),
                    _ => None,
                };
                let portal = portal_dbus::Portal::connect()?;
                let use_portal_remote =
                    mode == Mode::Drive && portal::supports_remote_input(portal.remote_desktop_available());
                if mode == Mode::Drive && !use_portal_remote && target.is_some() {
                    return Err(
                        "drive mode with Wayland virtual input requires full-screen capture (omit --private); \
                         this compositor's RemoteDesktop portal is unavailable"
                            .into(),
                    );
                }
                let mut session = portal.start(target.is_some(), use_portal_remote)?;
                let frames = frame_source(session.fd.take().ok_or("no PipeWire remote")?, &session.stream)?;
                let session = std::rc::Rc::new(session);
                let capture = portal_dbus::PortalCapture::new(session.clone(), frames, target);
                let input: Box<dyn Input> = if mode == Mode::Drive {
                    if use_portal_remote {
                        Box::new(portal_dbus::RemoteInput::new(session))
                    } else {
                        let fallback_bounds = session.stream.bounds(None).map(|b| wayland_input::LayoutBounds {
                            x: b[0].round() as i32,
                            y: b[1].round() as i32,
                            width: b[2].round().max(1.0) as u32,
                            height: b[3].round().max(1.0) as u32,
                        });
                        Box::new(wayland_input::WaylandVirtualInput::connect(fallback_bounds)?)
                    }
                } else {
                    Box::new(input::ElementsOnly)
                };
                // Prefer GlobalShortcuts; fall back to a terminal stop monitor
                // when stdin is a TTY (started after consent prompts finish).
                let (monitor, monitor_error, terminal_stop) = match portal_dbus::start_shortcut_monitor(tx.clone()) {
                    Ok(()) => (Some(monitor), None, None),
                    Err(err) => {
                        if !mode.posts_nothing() && std::io::stdin().is_terminal() {
                            (Some(monitor), Some(err), Some(tx))
                        } else if !mode.posts_nothing() && std::env::var("FREEDIVE_GUI").as_deref() == Ok("1") {
                            eprintln!(
                                "[monitor] GlobalShortcuts portal unavailable ({err}); \
                                 continuing in GUI Drive mode using dashboard stop channel"
                            );
                            (Some(monitor), Some(err), None)
                        } else {
                            (None, Some(err), None)
                        }
                    }
                };
                Ok(Real {
                    backends: Backends {
                        capture: Box::new(capture),
                        ax: ax_backend(atspi),
                        input,
                        probe: Box::new(ProcProbe),
                    },
                    target,
                    monitor,
                    monitor_error,
                    terminal_stop,
                })
            }
        }
    }

    fn ax_backend(atspi: Option<atspi_dbus::DbusSource>) -> Box<dyn Accessibility> {
        match atspi {
            Some(src) => Box::new(ax::AtspiAx::new(src, Box::new(ProcProbe))),
            None => Box::new(NoAccessibility),
        }
    }

    /// Full screen: no target, so no app's tree is ever read.
    struct NoAccessibility;

    impl Accessibility for NoAccessibility {
        fn tree(&mut self, _t: TargetBinding, _r: [f64; 4], _f: [u32; 2]) -> Result<Vec<AxNode>, String> {
            Ok(Vec::new())
        }
        fn act(&mut self, _t: TargetBinding, _e: &AxElement, _a: &AxAction) -> Result<&'static str, String> {
            Err("no_target_app".into())
        }
    }

    #[cfg(feature = "pipewire")]
    fn frame_source(
        fd: zbus::zvariant::OwnedFd,
        stream: &crate::portal::Stream,
    ) -> Result<Box<dyn portal_dbus::FrameSource>, String> {
        Ok(Box::new(pw::PipeWireFrames::start(fd, stream)?))
    }

    #[cfg(not(feature = "pipewire"))]
    fn frame_source(
        _fd: zbus::zvariant::OwnedFd,
        _stream: &crate::portal::Stream,
    ) -> Result<Box<dyn portal_dbus::FrameSource>, String> {
        Err("this build has no PipeWire support (Wayland capture); rebuild with --features pipewire".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freedive_client_core::protocol::platform_of;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn default_mode_is_drive_when_omitted() {
        assert_eq!(with_default_mode(s(&[])), s(&["--mode", "drive"]));
        assert_eq!(
            with_default_mode(s(&["--text", "hi"])),
            s(&["--mode", "drive", "--text", "hi"])
        );
        assert_eq!(
            with_default_mode(s(&["--mode", "dry-run", "--text", "hi"])),
            s(&["--mode", "dry-run", "--text", "hi"])
        );
        assert_eq!(with_default_mode(s(&["--help"])), s(&["--help"]));
    }

    #[test]
    fn max_width_is_taken_out_before_the_shared_parser() {
        // public #1225: a slow local model answers with smaller screenshots.
        let (rest, width) = take_max_width(s(&["--mode", "guide", "--max-width", "1280", "--text", "hi"])).unwrap();
        assert_eq!(rest, s(&["--mode", "guide", "--text", "hi"]));
        assert_eq!(width, Some(1280));
        assert!(runner::parse_args(&rest).is_ok(), "the shared parser never sees it");
        let (rest, width) = take_max_width(s(&["--fake"])).unwrap();
        assert_eq!((rest, width), (s(&["--fake"]), None));
        // The last one wins, as for the shared flags.
        assert_eq!(
            take_max_width(s(&["--max-width", "800", "--max-width", "960"]))
                .unwrap()
                .1,
            Some(960)
        );
        for bad in [
            &["--max-width"][..],
            &["--max-width", "0"],
            &["--max-width", "100"],
            &["--max-width", "wide"],
        ] {
            assert!(take_max_width(s(bad)).is_err(), "{bad:?}");
        }
        assert!(MAX_WIDTH_USAGE.contains("--max-width"));
    }

    #[test]
    fn the_frame_width_defaults_to_1280_and_follows_the_flag() {
        assert_eq!(pixels::MAX_FRAME_WIDTH, 1280);
        let before = pixels::frame_width();
        pixels::set_frame_width(1280);
        let canvas = pixels::Canvas::black(1920, 1080);
        let fitted = canvas.fit_width(pixels::frame_width());
        assert_eq!((fitted.width, fitted.height), (960, 540), "a whole factor: 1920 / 2");
        pixels::set_frame_width(before);
    }

    #[test]
    fn client_name_reports_the_package_release() {
        let release = CLIENT_NAME.strip_prefix("freedive-linux/").unwrap();
        assert!(release.split('.').eq(env!("CARGO_PKG_VERSION").split('.').take(2)));
    }

    #[test]
    fn disclosure_platform_and_the_stop_monitor_rule() {
        let full = runner::parse_args(&["--fake".to_string()]).unwrap();
        assert!(disclosure(&full).contains("full screen") && disclosure(&full).contains("Esc twice"));
        let private = runner::parse_args(&["--private".to_string(), "gedit".to_string()]).unwrap();
        assert!(disclosure(&private).contains("only the windows of gedit"));
        assert_eq!(platform_of(CLIENT_NAME), Some("linux"));
        assert!(require_monitor(Mode::DryRun, None).is_ok());
        assert!(require_monitor(Mode::Guide, None).is_ok());
        assert!(
            require_monitor(Mode::Background, None)
                .unwrap_err()
                .contains("stop the agent")
        );
        assert!(require_monitor(Mode::Background, Some(ChannelMonitor::new().0)).is_ok());
        // public #906: the portal's reason reaches the refusal.
        let why = require_monitor(Mode::Background, None).unwrap_err();
        let full = with_cause(why.clone(), Some("An app id is required".into()));
        assert!(
            full.starts_with(&why) && full.ends_with(": An app id is required"),
            "{full}"
        );
        assert_eq!(with_cause(why.clone(), None), why);
        let (m, tx) = ChannelMonitor::new();
        let mut poll = user_monitor(m);
        tx.send(monitor::Signal::Stop).unwrap();
        let events = poll();
        assert_eq!(events.len(), 2, "a stop reaches the session as Esc twice");
        assert!(poll().is_empty());
        #[cfg(not(target_os = "linux"))]
        assert!(real_backends(Mode::DryRun, None).err().unwrap().contains("Linux only"));
    }

    #[test]
    fn a_dry_run_without_a_stop_monitor_keeps_running() {
        use freedive_client_core::safety::Decision;
        use freedive_client_core::transport::{Transport, mem_pair};
        use freedive_client_core::{Client, ClientConfig};
        use std::time::Duration;

        // Wayland without GlobalShortcuts, or a cancelled bind dialog: no monitor.
        for mode in [Mode::DryRun, Mode::Guide] {
            let (client_end, mut brain) = mem_pair();
            let created = r#"{"type":"session.created","id":"e","session":"s_1","ts":1.0,"data":{"session":"s_1","brain":"freefall/0.2"}}"#;
            brain.send_text(created.into()).unwrap();
            let mut cfg = ClientConfig::new(CLIENT_NAME);
            cfg.mode = mode;
            let mut c = Client::new(cfg, client_end, fakes::backends(None).0);
            c.set_user_monitor(user_monitor(require_monitor(mode, None).unwrap()));
            c.start(Duration::from_secs(1)).unwrap();
            for frame in 1..=3 {
                assert_eq!(
                    c.poll_user().unwrap(),
                    Decision::Ignore,
                    "{} poll {frame}",
                    mode.as_str()
                );
                assert!(c.capture_once().unwrap(), "{} frame {frame} sent", mode.as_str());
            }
            assert!(!c.stopped());
        }
    }

    #[test]
    fn overlay_in_screenshots_flag_defaults_enabled() {
        assert!(parse_overlay_in_screenshots(None));
        assert!(parse_overlay_in_screenshots(Some("1")));
        assert!(parse_overlay_in_screenshots(Some("true")));
        assert!(parse_overlay_in_screenshots(Some("")));
        assert!(!parse_overlay_in_screenshots(Some("0")));
        assert!(!parse_overlay_in_screenshots(Some("false")));
        assert!(!parse_overlay_in_screenshots(Some("NO")));
        assert!(!parse_overlay_in_screenshots(Some(" off ")));
    }
}
