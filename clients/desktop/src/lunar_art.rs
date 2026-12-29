//! Offline Bloodshot output. One lazily uploaded texture; no renderer or decoder at runtime.
use eframe::egui::{self, Color32, Rect, TextureHandle};
use std::time::Duration;

const WIDTH: usize = 240;
const HEIGHT: usize = 120;
const FRAMES: usize = 48;
const FPS: f64 = 12.0;
const FRAME_BYTES: usize = WIDTH * HEIGHT * 4;
const PIXELS: &[u8] = include_bytes!("../../../assets/bloodshot/lunar-orbit.rgba");

#[derive(Default)]
pub(super) struct LunarArt {
    texture: Option<TextureHandle>,
    frame: usize,
}

fn frame_at(time: f64, reduced_motion: bool) -> usize {
    if reduced_motion || !time.is_finite() || time < 0.0 {
        0
    } else {
        ((time % 4.0) * FPS) as usize % FRAMES
    }
}

impl LunarArt {
    pub fn paint(&mut self, painter: &egui::Painter, rect: Rect, reduced_motion: bool) -> bool {
        if PIXELS.len() != FRAME_BYTES * FRAMES {
            return false;
        }
        if !painter.clip_rect().intersects(rect) {
            return true;
        }
        let ctx = painter.ctx();
        let frame = frame_at(ctx.input(|i| i.time), reduced_motion);
        if self.texture.is_none() || frame != self.frame {
            let start = frame * FRAME_BYTES;
            let pixels = egui::ColorImage::from_rgba_unmultiplied([WIDTH, HEIGHT], &PIXELS[start..start + FRAME_BYTES]);
            if let Some(texture) = &mut self.texture {
                texture.set(pixels, egui::TextureOptions::LINEAR);
            } else {
                self.texture = Some(ctx.load_texture("lunar-bloodshot", pixels, egui::TextureOptions::LINEAR));
            }
            self.frame = frame;
        }
        if let Some(texture) = &self.texture {
            painter.with_clip_rect(rect.intersect(painter.clip_rect())).image(
                texture.id(),
                rect,
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        if !reduced_motion {
            ctx.request_repaint_after(Duration::from_millis(84));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exported_loop_has_exact_size_and_safe_frame_selection() {
        assert_eq!(PIXELS.len(), FRAME_BYTES * FRAMES);
        assert_eq!(frame_at(0.0, false), 0);
        assert_eq!(frame_at(3.999, false), 47);
        assert_eq!(frame_at(4.0, false), 0);
        assert_eq!(frame_at(2.0, true), 0);
        assert_eq!(frame_at(f64::NAN, false), 0);
        assert_eq!(frame_at(-1.0, false), 0);
        assert!(PIXELS.chunks_exact(4).any(|p| p[3] == 0));
        assert!(PIXELS.chunks_exact(4).any(|p| p[3] == 255));
    }
}
