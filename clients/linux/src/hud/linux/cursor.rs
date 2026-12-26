//! One click-through surface per session. The input path only changes a
//! single destination, so even long strokes cannot build an animation queue.
use super::*;
use std::sync::{Arc, Condvar, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Target {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) output: Option<u32>,
}

#[derive(Clone, Copy)]
struct Goal {
    at: Target,
    click: bool,
}

struct Motion {
    start: Target,
    goal: Goal,
    began: Instant,
    duration: Duration,
}

const TICK: Duration = Duration::from_nanos(16_666_667);
const RING_FRAMES: u8 = 14;

impl Motion {
    fn new(goal: Goal, now: Instant) -> Self {
        Self {
            start: goal.at,
            goal,
            began: now,
            duration: Duration::ZERO,
        }
    }

    fn retarget(&mut self, goal: Goal, now: Instant) {
        let (start, _, _) = self.sample(now);
        if start.output != goal.at.output {
            *self = Self::new(goal, now);
            return;
        }
        // A click confirming a move must not restart the glide.
        if goal.at == self.goal.at {
            if goal.click {
                if now.saturating_duration_since(self.began) >= self.duration {
                    *self = Self::new(goal, now);
                } else {
                    self.goal.click = true;
                }
            }
            return;
        }
        let distance = (start.x.abs_diff(goal.at.x) as f64).hypot(start.y.abs_diff(goal.at.y) as f64);
        let ms = if distance <= 2.0 {
            0.0
        } else {
            (30.0 + 3.6 * distance.sqrt()).min(155.0)
        };
        *self = Self {
            start,
            goal,
            began: now,
            duration: Duration::from_secs_f64(ms / 1000.),
        };
    }

    /// Measure elapsed time, never the number of submitted frames. A slow
    /// compositor skips ahead instead of replaying stale intermediate points.
    fn sample(&self, now: Instant) -> (Target, Option<u8>, bool) {
        let elapsed = now.saturating_duration_since(self.began);
        let end = self.goal.at;
        if elapsed < self.duration {
            let t = elapsed.as_secs_f64() / self.duration.as_secs_f64();
            // Cubic ease-out: snappy immediate start, smooth zero-overshoot settle.
            let inv = 1.0 - t;
            let progress = 1.0 - inv * inv * inv;
            let mix = |a: i32, b: i32| (a as f64 + (b as f64 - a as f64) * progress).round() as i32;
            return (
                Target {
                    x: mix(self.start.x, end.x),
                    y: mix(self.start.y, end.y),
                    ..end
                },
                None,
                true,
            );
        }
        let ring = (elapsed - self.duration).as_millis() / 16;
        if self.goal.click && ring < RING_FRAMES as u128 {
            (end, Some(ring as u8), true)
        } else {
            (end, None, false)
        }
    }
}

#[derive(Default)]
struct Mailbox {
    goal: Option<Goal>,
    shutdown: bool,
}

type Shared = Arc<(Mutex<Mailbox>, Condvar)>;
struct Handle {
    shared: Shared,
    thread: std::thread::JoinHandle<()>,
}
static WORKER: Mutex<Option<Handle>> = Mutex::new(None);

fn worker(shared: Shared) {
    let solid = render_cursor_frame(None);
    let mut ring = vec![0; solid.len()];
    let mut motion: Option<Motion> = None;
    let mut conn: Option<HudConn> = None;
    let mut last_ring = None;
    let mut next_tick: Option<Instant> = None;
    let mut warned = false;
    let (lock, wake) = &*shared;
    loop {
        let Ok(mut slot) = lock.lock() else { return };
        // Sleep indefinitely when parked. During a glide, consume only the
        // latest destination per tick, including when a drag posts many moves.
        if let Some(deadline) = next_tick {
            let wait = deadline.saturating_duration_since(Instant::now());
            let Ok((s, _)) = wake.wait_timeout_while(slot, wait, |s| !s.shutdown) else {
                return;
            };
            slot = s;
        } else {
            let Ok(s) = wake.wait_while(slot, |s| !s.shutdown && s.goal.is_none()) else {
                return;
            };
            slot = s;
        }
        if slot.shutdown {
            return;
        }
        let goal = slot.goal.take();
        drop(slot);
        let now = Instant::now();
        if let Some(goal) = goal {
            if let Some(motion) = motion.as_mut() {
                motion.retarget(goal, now);
            } else {
                motion = Some(Motion::new(goal, now));
            }
        }
        let Some(ref path) = motion else { continue };
        let (point, pulse, moving) = path.sample(now);
        next_tick = moving.then_some(now + TICK);
        let result = (|| -> Result<(), String> {
            if conn
                .as_ref()
                .and_then(|c| c.target)
                .is_some_and(|p| p.output != point.output)
            {
                conn = None;
            }
            if conn.is_none() {
                conn = Some(HudConn::connect(
                    &solid,
                    CURSOR_SIZE,
                    CURSOR_SIZE,
                    CURSOR_NAMESPACE,
                    Some(point),
                )?);
                last_ring = None;
            }
            if let Some(c) = conn.as_mut() {
                c.drain_pointer_events()?;
                c.reposition(point)?;
                if pulse != last_ring {
                    if pulse.is_some() {
                        render_cursor_frame_into(&mut ring, pulse);
                        c.present(&ring)?;
                    } else {
                        c.present(&solid)?;
                    }
                    last_ring = pulse;
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            conn = None;
            if !warned {
                eprintln!("[cursor] overlay unavailable: {e}");
                warned = true;
            }
            next_tick = Some(now + Duration::from_millis(500));
        } else {
            warned = false;
        }
    }
}

pub(crate) fn point_cursor(x: i32, y: i32, output: Option<u32>, click: bool) {
    if std::env::var("FREEDIVE_CURSOR").as_deref() != Ok("1") {
        return;
    }
    let Ok(mut slot) = WORKER.lock() else { return };
    if slot.as_ref().is_none_or(|w| w.thread.is_finished()) {
        let shared: Shared = Arc::default();
        let rx = shared.clone();
        let Ok(thread) = std::thread::Builder::new()
            .name("freedive-pointer".into())
            .spawn(move || worker(rx))
        else {
            return;
        };
        *slot = Some(Handle { shared, thread });
    }
    if let Some(w) = slot.as_ref() {
        let (lock, wake) = &*w.shared;
        if let Ok(mut msg) = lock.lock() {
            let at = Target {
                x: x.max(0),
                y: y.max(0),
                output,
            };
            let click = click || msg.goal.is_some_and(|g| g.at == at && g.click);
            msg.goal = Some(Goal { at, click });
            wake.notify_one();
        }
    }
}

pub fn show_cursor() {
    move_cursor(120, 120);
}
pub fn move_cursor(x: i32, y: i32) {
    point_cursor(x, y, None, false);
}
pub fn click_cursor(x: i32, y: i32) {
    point_cursor(x, y, None, true);
}

pub fn shutdown_cursor() {
    if let Some(w) = WORKER.lock().ok().and_then(|mut slot| slot.take()) {
        let (lock, wake) = &*w.shared;
        if let Ok(mut msg) = lock.lock() {
            msg.shutdown = true;
            wake.notify_one();
        }
        let _ = w.thread.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn goal(x: i32, click: bool) -> Goal {
        Goal {
            at: Target {
                x,
                y: 100,
                output: Some(1),
            },
            click,
        }
    }

    #[test]
    fn glides_are_monotonic_and_do_not_block_on_missed_ticks() {
        let t = Instant::now();
        let mut path = Motion::new(goal(0, false), t);
        path.retarget(goal(1250, true), t);
        let mut previous = 0;
        for i in 0..10 {
            let (p, ring, active) = path.sample(t + TICK * i);
            assert!(active && (previous..=1250).contains(&p.x));
            assert!(ring.is_none());
            previous = p.x;
        }
        let (end, ring, active) = path.sample(t + Duration::from_millis(160));
        assert_eq!(end.x, 1250);
        assert!(ring.is_some() && active);
        assert_eq!(path.sample(t + Duration::from_secs(1)), (end, None, false));
    }

    #[test]
    fn retarget_does_not_jump_or_restart_on_click() {
        let t = Instant::now();
        let mut path = Motion::new(goal(100, false), t);
        path.retarget(goal(900, false), t);
        let mid = t + TICK * 4;
        let before = path.sample(mid).0;
        assert!(before.x > 100 && before.x < 900);
        path.retarget(goal(900, true), mid);
        assert_eq!(path.began, t);
        path.retarget(goal(20, false), mid);
        assert_eq!(path.sample(mid).0, before);
        assert_eq!(
            path.sample(mid + Duration::from_secs(1)),
            (goal(20, false).at, None, false)
        );
    }
}
