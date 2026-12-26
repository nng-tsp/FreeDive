//! Pixels: X11 ZPixmap (or PipeWire BGRx/RGBx) rows to RGB, a black canvas
//! that only the target's windows are pasted on (Private mode), downscaling
//! and JPEG. Pure, so it is tested on any OS.

/// How one pixel is laid out in the source image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelFormat {
    /// 24 or 32 (X11 depth 24 and 32 visuals use 32; some servers pack 24).
    pub bits_per_pixel: u8,
    pub red_mask: u32,
    pub green_mask: u32,
    pub blue_mask: u32,
    /// Image byte order: true for LSBFirst (little endian).
    pub lsb_first: bool,
}

impl PixelFormat {
    /// The common X11 TrueColor layout on little-endian machines (BGRX bytes).
    pub const BGRX: PixelFormat = PixelFormat {
        bits_per_pixel: 32,
        red_mask: 0x00ff_0000,
        green_mask: 0x0000_ff00,
        blue_mask: 0x0000_00ff,
        lsb_first: true,
    };
    /// PipeWire `RGBx` / `RGBA` (bytes R, G, B, X).
    pub const RGBX: PixelFormat = PixelFormat {
        bits_per_pixel: 32,
        red_mask: 0x0000_00ff,
        green_mask: 0x0000_ff00,
        blue_mask: 0x00ff_0000,
        lsb_first: true,
    };
}

fn channel(pixel: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let bits = (mask >> shift).count_ones();
    let v = (pixel & mask) >> shift;
    if bits >= 8 {
        (v >> (bits - 8)) as u8
    } else {
        ((v * 255) / ((1 << bits) - 1)) as u8
    }
}

/// Rows of `stride` bytes to tightly packed RGB.
pub fn to_rgb(data: &[u8], width: u32, height: u32, stride: usize, f: PixelFormat) -> Result<Vec<u8>, String> {
    let bytes = match f.bits_per_pixel {
        32 => 4,
        24 => 3,
        other => return Err(format!("unsupported pixel size: {other} bits")),
    };
    let (w, h) = (width as usize, height as usize);
    if stride < w * bytes || data.len() < stride * h.saturating_sub(1) + w * bytes {
        return Err("short image".into());
    }
    let mut out = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        let row = &data[y * stride..y * stride + w * bytes];
        // The common X11 and PipeWire layouts already have byte-sized channels.
        // Drop the fourth byte without assembling a word and decoding three masks per pixel.
        if f == PixelFormat::BGRX {
            out.extend(row.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]));
            continue;
        }
        if f == PixelFormat::RGBX {
            out.extend(row.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
            continue;
        }
        for px in row.chunks_exact(bytes) {
            let mut v = 0u32;
            for (i, b) in px.iter().enumerate() {
                let shift = if f.lsb_first { 8 * i } else { 8 * (bytes - 1 - i) };
                v |= (*b as u32) << shift;
            }
            out.extend_from_slice(&[
                channel(v, f.red_mask),
                channel(v, f.green_mask),
                channel(v, f.blue_mask),
            ]);
        }
    }
    Ok(out)
}

/// X11 scanline length in bytes for a ZPixmap row.
pub fn x11_stride(width: u32, bits_per_pixel: u8, scanline_pad: u8) -> usize {
    let bits = width as usize * bits_per_pixel as usize;
    let pad = scanline_pad.max(8) as usize;
    bits.div_ceil(pad) * pad / 8
}

/// An RGB image. Private-mode frames start black: only the target's pixels
/// are pasted in, so nothing else can show.
#[derive(Debug, Clone, PartialEq)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl Canvas {
    pub fn black(width: u32, height: u32) -> Canvas {
        Canvas {
            width,
            height,
            rgb: vec![0; width as usize * height as usize * 3],
        }
    }

    /// Paste `src` (RGB, `sw` x `sh`) with its top-left at (`dx`, `dy`) in
    /// canvas pixels, writing only inside `clip` (`[x, y, w, h]`, canvas
    /// pixels). Returns the number of pixels written.
    pub fn paste(&mut self, src: &[u8], sw: u32, sh: u32, dx: i64, dy: i64, clip: [i64; 4]) -> usize {
        let x1 = dx.max(clip[0]).max(0);
        let y1 = dy.max(clip[1]).max(0);
        let x2 = (dx + sw as i64).min(clip[0] + clip[2]).min(self.width as i64);
        let y2 = (dy + sh as i64).min(clip[1] + clip[3]).min(self.height as i64);
        if x2 <= x1 || y2 <= y1 || src.len() < sw as usize * sh as usize * 3 {
            return 0;
        }
        let n = (x2 - x1) as usize;
        for y in y1..y2 {
            let s = (((y - dy) as usize) * sw as usize + (x1 - dx) as usize) * 3;
            let d = ((y as usize) * self.width as usize + x1 as usize) * 3;
            self.rgb[d..d + n * 3].copy_from_slice(&src[s..s + n * 3]);
        }
        n * (y2 - y1) as usize
    }

    /// Box-average down by an integer factor so the width is at most `max_w`.
    pub fn fit_width(self, max_w: u32) -> Canvas {
        if self.width <= max_w || max_w == 0 {
            return self;
        }
        let k = self.width.div_ceil(max_w) as usize;
        let (w, h) = (self.width as usize / k, self.height as usize / k);
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0u32; 3];
                for yy in 0..k {
                    let row = (y * k + yy) * self.width as usize;
                    for xx in 0..k {
                        let p = (row + x * k + xx) * 3;
                        for (s, v) in sum.iter_mut().zip(&self.rgb[p..p + 3]) {
                            *s += *v as u32;
                        }
                    }
                }
                let d = (y * w + x) * 3;
                for (out, s) in rgb[d..d + 3].iter_mut().zip(sum) {
                    *out = (s / (k * k) as u32) as u8;
                }
            }
        }
        Canvas {
            width: w as u32,
            height: h as u32,
            rgb,
        }
    }

    /// Alpha-composite a premultiplied ARGB8888 (`[B, G, R, A]` byte layout, matching
    /// `overlay::render_overlay_frame`) buffer onto `self.rgb` (RGB24).
    ///
    /// Scales cleanly with bilinear sampling in premultiplied space when
    /// `(overlay_w, overlay_h) != (self.width, self.height)`, and returns immediately
    /// if either buffer is empty or has mismatched dimensions.
    pub fn composite_overlay_argb(&mut self, overlay_w: u32, overlay_h: u32, argb_premul: &[u8]) {
        if self.width == 0 || self.height == 0 || overlay_w == 0 || overlay_h == 0 {
            return;
        }
        let Some(expected_overlay) = (overlay_w as usize)
            .checked_mul(overlay_h as usize)
            .and_then(|n| n.checked_mul(4))
        else {
            return;
        };
        let Some(expected_rgb) = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|n| n.checked_mul(3))
        else {
            return;
        };
        if argb_premul.len() != expected_overlay || self.rgb.len() < expected_rgb {
            return;
        }

        #[inline]
        fn blend_rgb(dst: &mut [u8], pb: u8, pg: u8, pr: u8, a: u8) {
            if a == 0 {
                return;
            }
            if a == 255 {
                dst[0] = pr;
                dst[1] = pg;
                dst[2] = pb;
                return;
            }
            let inv = 255 - a as u16;
            dst[0] = (pr as u16 + ((dst[0] as u16 * inv + 127) / 255)).min(255) as u8;
            dst[1] = (pg as u16 + ((dst[1] as u16 * inv + 127) / 255)).min(255) as u8;
            dst[2] = (pb as u16 + ((dst[2] as u16 * inv + 127) / 255)).min(255) as u8;
        }

        if overlay_w == self.width && overlay_h == self.height {
            for (dst, src) in self.rgb[..expected_rgb]
                .chunks_exact_mut(3)
                .zip(argb_premul.chunks_exact(4))
            {
                blend_rgb(dst, src[0], src[1], src[2], src[3]);
            }
            return;
        }

        let ow = overlay_w as usize;
        let oh = overlay_h as usize;
        let dw = self.width as usize;
        let dh = self.height as usize;
        let sx = overlay_w as f32 / self.width as f32;
        let sy = overlay_h as f32 / self.height as f32;
        let max_ox = (ow - 1) as f32;
        let max_oy = (oh - 1) as f32;

        for dy in 0..dh {
            let fy = ((dy as f32 + 0.5) * sy - 0.5).clamp(0.0, max_oy);
            let y0 = fy.floor() as usize;
            let y1 = (y0 + 1).min(oh - 1);
            let wy = fy - y0 as f32;
            let wy0 = 1.0 - wy;
            let row0 = y0 * ow * 4;
            let row1 = y1 * ow * 4;
            let dst_row = dy * dw * 3;

            for dx in 0..dw {
                let fx = ((dx as f32 + 0.5) * sx - 0.5).clamp(0.0, max_ox);
                let x0 = fx.floor() as usize;
                let x1 = (x0 + 1).min(ow - 1);
                let wx = fx - x0 as f32;
                let wx0 = 1.0 - wx;

                let p00 = &argb_premul[row0 + x0 * 4..row0 + x0 * 4 + 4];
                let p10 = &argb_premul[row0 + x1 * 4..row0 + x1 * 4 + 4];
                let p01 = &argb_premul[row1 + x0 * 4..row1 + x0 * 4 + 4];
                let p11 = &argb_premul[row1 + x1 * 4..row1 + x1 * 4 + 4];

                // Fast skip: most overlay pixels are fully transparent.
                if (p00[3] | p10[3] | p01[3] | p11[3]) == 0 {
                    continue;
                }

                let w00 = wx0 * wy0;
                let w10 = wx * wy0;
                let w01 = wx0 * wy;
                let w11 = wx * wy;

                let mix = |ch: usize| -> u8 {
                    (p00[ch] as f32 * w00 + p10[ch] as f32 * w10 + p01[ch] as f32 * w01 + p11[ch] as f32 * w11)
                        .round()
                        .clamp(0.0, 255.0) as u8
                };

                let dst = &mut self.rgb[dst_row + dx * 3..dst_row + dx * 3 + 3];
                blend_rgb(dst, mix(0), mix(1), mix(2), mix(3));
            }
        }
    }

    fn jpeg_raw(&self, quality: u8) -> Result<Vec<u8>, String> {
        let (w, h) = (u16::try_from(self.width), u16::try_from(self.height));
        let (Ok(w), Ok(h)) = (w, h) else {
            return Err("frame too large for JPEG".into());
        };
        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, quality)
            .encode(&self.rgb, w, h, jpeg_encoder::ColorType::Rgb)
            .map_err(|e| format!("jpeg: {e}"))?;
        Ok(out)
    }

    pub fn jpeg(&self, quality: u8) -> Result<Vec<u8>, String> {
        if let Some(snap) = active_overlay_snapshot() {
            let mut composited = self.clone();
            composited.composite_overlay_argb(snap.width, snap.height, &snap.argb_premul);
            return composited.jpeg_raw(quality);
        }
        self.jpeg_raw(quality)
    }
}

static OVERLAY_SNAPSHOT_SOURCE: std::sync::RwLock<Option<crate::overlay::SharedOverlaySnapshot>> =
    std::sync::RwLock::new(None);

/// Register (or clear) the live overlay snapshot source composited into frames
/// before JPEG encoding.
pub fn set_overlay_snapshot_source(source: Option<crate::overlay::SharedOverlaySnapshot>) {
    if let Ok(mut slot) = OVERLAY_SNAPSHOT_SOURCE.write() {
        *slot = source;
    }
}

fn active_overlay_snapshot() -> Option<std::sync::Arc<crate::overlay::OverlaySnapshot>> {
    OVERLAY_SNAPSHOT_SOURCE
        .read()
        .ok()
        .and_then(|slot| slot.as_ref().cloned())
        .and_then(|shared| shared.read().ok().and_then(|snap| snap.clone()))
}

/// Global points `[x, y, w, h]` to canvas pixels for a canvas showing `region`.
pub fn to_canvas(rect: [f64; 4], region: [f64; 4], size: [u32; 2]) -> [i64; 4] {
    let sx = size[0] as f64 / region[2];
    let sy = size[1] as f64 / region[3];
    let x = ((rect[0] - region[0]) * sx).round() as i64;
    let y = ((rect[1] - region[1]) * sy).round() as i64;
    [x, y, (rect[2] * sx).round() as i64, (rect[3] * sy).round() as i64]
}

/// Frames wider than this are scaled down before encoding, unless
/// `--max-width` says otherwise (`set_frame_width`).
pub const MAX_FRAME_WIDTH: u32 = 1280;

/// The width cap this run uses: MAX_FRAME_WIDTH, or `--max-width N`. A slow
/// model on this computer answers much sooner with smaller screenshots
/// (public #1225). `Canvas::fit_width` scales by a whole factor, so 1280 on a
/// 1920-wide screen sends 960 px.
static FRAME_WIDTH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(MAX_FRAME_WIDTH);

pub fn frame_width() -> u32 {
    FRAME_WIDTH.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_frame_width(width: u32) {
    FRAME_WIDTH.store(width, std::sync::atomic::Ordering::Relaxed);
}
pub const JPEG_QUALITY: u8 = 70;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_layouts_ignore_alpha_and_padding_between_rows() {
        let data = [
            1, 2, 3, 91, 4, 5, 6, 92, 81, 82, 83, // two pixels and three padding bytes
            7, 8, 9, 93, 10, 11, 12, 94, // no padding after the last row
        ];
        for (format, expected) in [
            (PixelFormat::BGRX, [3, 2, 1, 6, 5, 4, 9, 8, 7, 12, 11, 10]),
            (PixelFormat::RGBX, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]),
        ] {
            assert_eq!(to_rgb(&data, 2, 2, 11, format).unwrap(), expected);
            assert!(to_rgb(&data[..18], 2, 2, 11, format).is_err());
            assert!(to_rgb(&data, 2, 2, 7, format).is_err());
        }
    }

    #[test]
    fn packed_bgr_keeps_its_three_byte_pixels() {
        let bgr = PixelFormat {
            bits_per_pixel: 24,
            ..PixelFormat::BGRX
        };
        assert_eq!(to_rgb(&[1, 2, 3, 4, 5, 6], 2, 1, 6, bgr).unwrap(), [3, 2, 1, 6, 5, 4]);
    }

    #[test]
    fn converts_x11_and_pipewire_layouts() {
        // Two BGRX pixels: red, then blue; 4 bytes of row padding.
        let data = [0, 0, 255, 0, 255, 0, 0, 0, 9, 9, 9, 9];
        assert_eq!(
            to_rgb(&data, 2, 1, 12, PixelFormat::BGRX).unwrap(),
            vec![255, 0, 0, 0, 0, 255]
        );
        let rgbx = [10, 20, 30, 0];
        assert_eq!(to_rgb(&rgbx, 1, 1, 4, PixelFormat::RGBX).unwrap(), vec![10, 20, 30]);
        let msb = PixelFormat {
            lsb_first: false,
            ..PixelFormat::BGRX
        };
        assert_eq!(to_rgb(&[0, 1, 2, 3], 1, 1, 4, msb).unwrap(), vec![1, 2, 3]);
        let rgb565 = PixelFormat {
            bits_per_pixel: 32,
            red_mask: 0xf800,
            green_mask: 0x07e0,
            blue_mask: 0x1f,
            lsb_first: true,
        };
        assert_eq!(
            to_rgb(&[0xff, 0xff, 0, 0], 1, 1, 4, rgb565).unwrap(),
            vec![255, 255, 255]
        );
        assert!(
            to_rgb(&data, 4, 1, 12, PixelFormat::BGRX).is_err(),
            "row longer than the stride"
        );
        assert!(to_rgb(&data, 3, 2, 12, PixelFormat::BGRX).is_err(), "short image");
        assert!(
            to_rgb(
                &data,
                1,
                1,
                4,
                PixelFormat {
                    bits_per_pixel: 16,
                    ..PixelFormat::BGRX
                }
            )
            .is_err()
        );
        assert_eq!(x11_stride(3, 32, 32), 12);
        assert_eq!(x11_stride(3, 24, 32), 12);
    }

    #[test]
    fn paste_writes_only_inside_the_clip() {
        let mut c = Canvas::black(4, 4);
        let white = vec![255u8; 3 * 3 * 3];
        // A 3x3 window at (1,1), but only its top-left 2x2 is the target's.
        assert_eq!(c.paste(&white, 3, 3, 1, 1, [1, 1, 2, 2]), 4);
        let lit: Vec<usize> = (0..16).filter(|i| c.rgb[i * 3] == 255).collect();
        assert_eq!(lit, vec![5, 6, 9, 10]);
        assert_eq!(c.paste(&white, 3, 3, 10, 10, [0, 0, 4, 4]), 0, "outside the canvas");
        assert_eq!(c.paste(&white[..5], 3, 3, 0, 0, [0, 0, 4, 4]), 0, "short source");
    }

    #[test]
    fn downscales_and_encodes_jpeg() {
        let mut c = Canvas::black(8, 4);
        c.rgb.iter_mut().step_by(3).for_each(|r| *r = 200);
        let small = c.fit_width(4);
        assert_eq!((small.width, small.height, small.rgb[0]), (4, 2, 200));
        let jpeg = small.jpeg(JPEG_QUALITY).unwrap();
        assert_eq!(&jpeg[..2], &[0xff, 0xd8]);
        assert_eq!(
            to_canvas([110.0, 120.0, 50.0, 40.0], [100.0, 100.0, 200.0, 100.0], [400, 200]),
            [20, 40, 100, 80]
        );
    }

    #[test]
    fn composite_overlay_argb_exact_opaque_and_semitransparent() {
        // 3x1 canvas filled with base color RGB(20, 40, 80).
        let mut c = Canvas {
            width: 3,
            height: 1,
            rgb: vec![20, 40, 80, 20, 40, 80, 20, 40, 80],
        };
        // Premultiplied ARGB8888 in [B, G, R, A] byte order:
        // px 0: fully transparent -> unchanged
        // px 1: opaque green (R=0, G=255, B=0, A=255) -> [0, 255, 0, 255]
        // px 2: 50% red (R=255, G=0, B=0, A=128 -> premul pr=128) -> [0, 0, 128, 128]
        let overlay = [0u8, 0, 0, 0, 0, 255, 0, 255, 0, 0, 128, 128];
        c.composite_overlay_argb(3, 1, &overlay);

        assert_eq!(&c.rgb[0..3], &[20, 40, 80], "transparent preserves base");
        assert_eq!(&c.rgb[3..6], &[0, 255, 0], "opaque overwrites base");
        // inv = 127; R = 128 + (20*127+127)/255 = 138; G = (40*127+127)/255 = 20; B = (80*127+127)/255 = 40
        assert_eq!(&c.rgb[6..9], &[138, 20, 40], "semi-transparent premultiplied blend");
    }

    #[test]
    fn composite_overlay_argb_scales_to_different_dimensions() {
        // 4x4 overlay: top-left 2x2 is opaque sky (#68C7F0 -> [0xF0, 0xC7, 0x68, 0xFF]), rest transparent.
        let mut overlay = vec![0u8; 4 * 4 * 4];
        for y in 0..2 {
            for x in 0..2 {
                let i = (y * 4 + x) * 4;
                overlay[i..i + 4].copy_from_slice(&[0xF0, 0xC7, 0x68, 0xFF]);
            }
        }
        // Downscale onto a 2x2 canvas filled with RGB(10, 20, 30).
        let mut small = Canvas {
            width: 2,
            height: 2,
            rgb: vec![10, 20, 30, 10, 20, 30, 10, 20, 30, 10, 20, 30],
        };
        small.composite_overlay_argb(4, 4, &overlay);
        assert_eq!(&small.rgb[0..3], &[0x68, 0xC7, 0xF0], "top-left quadrant maps cleanly");
        assert_eq!(&small.rgb[9..12], &[10, 20, 30], "bottom-right remains untouched");
    }

    #[test]
    fn composite_overlay_argb_empty_and_mismatched_fast_path() {
        let mut c = Canvas {
            width: 2,
            height: 2,
            rgb: vec![11, 22, 33, 44, 55, 66, 77, 88, 99, 10, 20, 30],
        };
        let before = c.rgb.clone();
        c.composite_overlay_argb(0, 0, &[]);
        c.composite_overlay_argb(2, 2, &[]);
        c.composite_overlay_argb(2, 2, &[1, 2, 3]);
        assert_eq!(c.rgb, before, "empty/mismatched overlay must be a no-op");
    }
}
