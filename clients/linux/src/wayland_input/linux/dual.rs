//! Absolute AI motion lives entirely on the overlay. Niri's single seat is
//! borrowed only for actions which actually need an app to receive events.
use super::*;

type Position = (f64, f64);
type Sample = fn() -> Option<(Position, Instant)>;

pub(super) struct DualCursor {
    // Global logical coordinates, distinct from the compositor seat.
    pub(super) aim: Option<Position>,
    pub(super) restore: Option<Position>,
    sample: Sample,
    protect: bool,
}

impl DualCursor {
    pub(super) fn new() -> Self {
        Self {
            aim: None,
            restore: None,
            #[cfg(feature = "pipewire")]
            sample: crate::pw::cursor_sample,
            #[cfg(not(feature = "pipewire"))]
            sample: || None,
            protect: std::env::var("FREEDIVE_RESTORE_POINTER").as_deref() != Ok("0"),
        }
    }
}

pub(super) fn pointer_event(event: &PlannedEvent) -> bool {
    matches!(
        event,
        PlannedEvent::MouseMove { .. }
            | PlannedEvent::MouseDown { .. }
            | PlannedEvent::MouseUp { .. }
            | PlannedEvent::Scroll { .. }
    )
}

fn contains(bounds: LayoutBounds, (x, y): Position) -> bool {
    (0.0..bounds.width as f64).contains(&(x - bounds.x as f64))
        && (0.0..bounds.height as f64).contains(&(y - bounds.y as f64))
}

impl WaylandVirtualInput {
    pub(super) fn park(&mut self, b: LayoutBounds) {
        let (x, y) = crate::park_cursor_pos(Some((b.x, b.y, b.width as i32, b.height as i32)));
        let p = (
            b.x as f64 + x as f64,
            b.y as f64 + (y as u32).min(b.height.saturating_sub(1)) as f64,
        );
        if let Some(cursor) = self.dual.as_mut() {
            cursor.aim = Some(p);
        }
        self.paint(p, false);
    }

    fn paint(&self, p: Position, click: bool) {
        let output = self.output_name_to_id.iter().find_map(|(&name, id)| {
            let (x, y, w, h) = self.output_infos.get(id)?.logical_rect()?;
            let rect = LayoutBounds {
                x,
                y,
                width: w as u32,
                height: h as u32,
            };
            contains(rect, p).then_some((Some(name), rect))
        });
        let (name, bounds) = output.unwrap_or((None, self.bounds));
        if let Ok((x, y, _, _)) = try_absolute_coords(p.0, p.1, bounds) {
            crate::hud::point_cursor(x as i32, y as i32, name, click);
        }
    }

    fn take_seat(&mut self) -> Result<Option<Position>, String> {
        let start = Instant::now();
        loop {
            // Always consume pending resume and output events before deciding.
            self.roundtrip(|_| {})?;
            if self.bound_output.is_some_and(|id| !self.output_infos.contains_key(&id)) {
                return Err("cursor: capture output disconnected; restart sharing".into());
            }
            let Some(cursor) = &self.dual else { return Ok(None) };
            let sample = (cursor.sample)();
            let quiet = if self.idle_id.is_some() {
                self.seat_idle
            } else {
                sample.is_none_or(|(_, t)| t.elapsed() >= Duration::from_millis(90))
            };
            if quiet {
                if !cursor.protect {
                    return Ok(None);
                }
                if let Some((p, _)) = sample
                    && contains(self.bounds, p)
                {
                    return Ok(Some(p));
                }
                if start.elapsed() >= Duration::from_millis(55) {
                    return Err("cursor: cannot restore your pointer. Move it onto the shared screen and retry, or turn off Virtual Cursor.".into());
                }
            }
            if start.elapsed() >= Duration::from_millis(280) {
                return Err("user_active: pointer action yielded to local input".into());
            }
            std::thread::sleep(Duration::from_millis(12));
        }
    }

    pub(super) fn post_dual(&mut self, events: &[PlannedEvent]) -> Result<&'static str, String> {
        if !events.iter().all(pointer_event) {
            return Err("bad_command: mixed keyboard and pointer transaction".into());
        }
        let mut target = self.dual.as_ref().and_then(|d| d.aim);
        let mut physical = self.held.has_buttons();
        let mut next = self.held.clone();
        let mut prefix = None;
        let mut moved = false;
        let mut pulse = false;
        for e in events {
            match *e {
                PlannedEvent::MouseMove { x, y } => {
                    if !contains(self.bounds, (x, y)) {
                        return Err("bad_command: cursor outside shared layout".into());
                    }
                    target = Some((x, y));
                    moved = true;
                }
                PlannedEvent::MouseDown { .. } | PlannedEvent::Scroll { .. } => {
                    if !moved && !physical {
                        let (x, y) = target.ok_or("cursor: move to a target first")?;
                        let at = PlannedEvent::MouseMove { x, y };
                        next.apply(&at);
                        prefix = Some(at);
                    }
                    physical = true;
                    pulse = true;
                }
                PlannedEvent::MouseUp { .. } => {
                    // Never send an unpaired release into a user's own drag.
                    if !next.has_buttons() {
                        return Ok("virtual-cursor");
                    }
                    physical = true;
                    pulse = true;
                }
                _ => unreachable!(),
            }
            next.apply(e);
        }
        let p = target.ok_or("cursor: no target")?;
        if !physical {
            if let Some(cursor) = &mut self.dual {
                cursor.aim = Some(p);
            }
            self.held = next;
            self.paint(p, false);
            return Ok("virtual-cursor");
        }

        let original = if self.held.has_buttons() {
            self.dual.as_ref().and_then(|d| d.restore)
        } else {
            self.take_seat()?
        };
        // Recheck after the roundtrip, which may have changed the layout.
        if !contains(self.bounds, p) {
            return Err("cursor: output layout changed".into());
        }
        let mut ops = if let Some(first) = prefix {
            input::ops(&[first])?
        } else {
            Vec::new()
        };
        ops.extend(input::ops(events)?);
        if !next.has_buttons()
            && let Some((x, y)) = original
        {
            ops.push(Op::Motion { x, y });
        }
        // Encode the complete gesture and return trip before a single write.
        // No animation sleeps or compositor sync between move, click and restore.
        self.pointer_packet = Some(Vec::with_capacity(ops.len() * 48));
        let result = ops.into_iter().try_for_each(|op| self.run_op(op));
        let packet = self.pointer_packet.take().unwrap_or_default();
        result?;
        self.send(&packet)?;
        self.held = next;
        if let Some(cursor) = &mut self.dual {
            cursor.aim = Some(p);
            cursor.restore = original.filter(|_| self.held.has_buttons());
        }
        self.roundtrip(|_| {})?;
        self.paint(p, pulse);
        Ok("hid-events")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freedive_client_core::lines::parse;
    use freedive_client_core::plan::{Mapping, plan};
    use std::os::unix::net::UnixStream;
    use std::thread;
    const MAP: Mapping = Mapping {
        region: [0., 0., 1280., 720.],
        frame: [1280, 720],
    };

    fn post(input: &mut WaylandVirtualInput, line: &str) -> Result<&'static str, String> {
        input.post(&plan(&parse(line).unwrap(), &MAP).unwrap(), Mode::Drive, None)
    }

    type EventLog = Vec<(u16, u32, u32)>;

    fn fixture(sample: Sample) -> (WaylandVirtualInput, thread::JoinHandle<EventLog>) {
        let (client, mut server) = UnixStream::pair().unwrap();
        server.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let reader = thread::spawn(move || {
            let mut buf = Vec::new();
            let mut chunk = [0; 1024];
            let mut events = vec![];
            loop {
                let Some(msg) = decode_msg(&mut buf).unwrap() else {
                    let n = server.read(&mut chunk).unwrap();
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    continue;
                };
                let mut r = PayloadReader::new(&msg.payload);
                if msg.object_id == WL_DISPLAY_ID && msg.opcode == WL_DISPLAY_SYNC {
                    server
                        .write_all(
                            &MsgBuilder::new(r.u32().unwrap(), WL_CALLBACK_EVENT_DONE)
                                .u32(0)
                                .encode(),
                        )
                        .unwrap();
                } else if msg.object_id == 3
                    && matches!(
                        msg.opcode,
                        ZWLR_VIRTUAL_POINTER_MOTION_ABSOLUTE
                            | ZWLR_VIRTUAL_POINTER_BUTTON
                            | ZWLR_VIRTUAL_POINTER_AXIS_DISCRETE
                    )
                {
                    r.u32();
                    events.push((msg.opcode, r.u32().unwrap(), r.u32().unwrap()));
                }
            }
            events
        });
        let mut input = WaylandVirtualInput::from_stream_for_test(
            client,
            LayoutBounds {
                x: 0,
                y: 0,
                width: 1280,
                height: 720,
            },
        );
        input.dual = Some(DualCursor {
            aim: None,
            restore: None,
            sample,
            protect: true,
        });
        (input, reader)
    }

    fn human() -> Option<(Position, Instant)> {
        Some(((17., 23.), Instant::now() - Duration::from_secs(3)))
    }

    #[test]
    fn independent_moves_and_restored_clicks() {
        let (mut input, reader) = fixture(human);
        assert_eq!(post(&mut input, "move 200 120").unwrap(), "virtual-cursor");
        assert_eq!(input.virtual_cursor(), Some((200.5, 120.5)));
        post(&mut input, "click 310 420").unwrap();
        assert_eq!(input.virtual_cursor(), Some((310.5, 420.5)));
        drop(input);
        assert_eq!(
            reader.join().unwrap(),
            [(1, 310, 420), (2, 272, 1), (2, 272, 0), (1, 17, 23)]
        );
    }

    #[test]
    fn hold_drag_release_then_scroll_restore_after_each_gesture() {
        let (mut input, reader) = fixture(human);
        for line in [
            "move 200 120",
            "hold mouse",
            "move 344 122",
            "release mouse",
            "scroll 60 36 0 120",
        ] {
            post(&mut input, line).unwrap();
        }
        drop(input);
        let seen = reader.join().unwrap();
        assert_eq!(
            &seen[..6],
            [
                (1, 200, 120),
                (2, 272, 1),
                (1, 344, 122),
                (2, 272, 0),
                (1, 17, 23),
                (1, 60, 36)
            ]
        );
        assert_eq!(seen[6].0, ZWLR_VIRTUAL_POINTER_AXIS_DISCRETE);
        assert_eq!(seen[7], (1, 17, 23));
    }

    #[test]
    fn stop_drag_releases_at_press_and_gives_seat_back() {
        let (mut input, reader) = fixture(human);
        for line in ["move 42 48", "hold mouse", "move 160 186"] {
            post(&mut input, line).unwrap();
        }
        input.let_go().unwrap();
        drop(input);
        assert_eq!(
            reader.join().unwrap(),
            [
                (1, 42, 48),
                (2, 272, 1),
                (1, 160, 186),
                (1, 42, 48),
                (2, 272, 0),
                (1, 17, 23)
            ]
        );
    }

    #[test]
    fn no_seat_writes_on_missing_metadata_or_active_input() {
        for sample in [(|| None) as Sample, || Some(((17., 23.), Instant::now()))] {
            let (mut input, reader) = fixture(sample);
            post(&mut input, "move 100 100").unwrap();
            assert!(post(&mut input, "click 50 20").is_err());
            drop(input);
            assert!(reader.join().unwrap().is_empty());
        }
    }

    #[test]
    #[ignore = "needs the private Free Dive headless Niri fixture"]
    fn headless_niri_dual_cursor() {
        let run = std::env::var("XDG_RUNTIME_DIR").unwrap();
        assert!(run.starts_with("/tmp/fd-nested."));
        assert_eq!(std::env::var("WAYLAND_DISPLAY").unwrap(), "wayland-1");
        assert!(
            std::env::var("NIRI_SOCKET")
                .unwrap()
                .starts_with(&format!("{run}/niri.wayland-1."))
        );
        assert_eq!(std::env::var("FREEDIVE_CURSOR").unwrap(), "1");
        let mut input = WaylandVirtualInput::connect(None).unwrap();
        // Use the virtual lab's known pointer coordinate as the metadata
        // source. The lab runs with software EGL and has no DMA-BUF portal.
        input.dual.as_mut().unwrap().sample = || Some(((96., 120.), Instant::now() - Duration::from_secs(1)));
        input.pointer_motion_abs(96., 120.).unwrap();
        input.roundtrip(|_| {}).unwrap();
        let wait = || thread::sleep(Duration::from_millis(320));
        wait();
        post(&mut input, "move 700 440").unwrap();
        wait();
        let layers = crate::niri_actions::ipc_request("\"Layers\"").unwrap();
        assert!(layers.contains("freedive-cursor"), "{layers}");
        let shot = format!("{run}/test.png");
        assert!(
            std::process::Command::new("niri")
                .args(["msg", "action", "screenshot-screen", "--path", &shot])
                .status()
                .unwrap()
                .success()
        );
        wait();
        post(&mut input, "click 700 440").unwrap();
        wait();
        post(&mut input, "scroll 721 480 0 120").unwrap();
        wait();
        crate::hud::shutdown_cursor();
        wait();
        assert!(
            !crate::niri_actions::ipc_request("\"Layers\"")
                .unwrap()
                .contains("freedive-cursor")
        );
    }
}
