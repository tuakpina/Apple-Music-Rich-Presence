use anyhow::{Context, Result};
use gif::{Encoder, Frame, Repeat};
use image::imageops::FilterType;
use std::f64::consts::PI;

/// Canvas size for Discord's circular `small_image` badge.
const CANVAS_SIZE: u16 = 96;
/// 20 FPS -> 50 ms per frame (5 centiseconds in GIF header).
const FRAME_DELAY_CS: u16 = 5;
/// 60 frames @ 20 FPS = 3.0s mathematically seamless loop.
const TOTAL_FRAMES: usize = 60;

/// Visual geometry matching the 23 x 15 pt Apple Music Dynamic Island visualizer spec.
const BAR_WIDTH_PT: f64 = 3.5;
const BAR_GAP_PT: f64 = 3.0; // (23 - 4 * 3.5) / 3 = 3.0 pt
const BAR_RADIUS_PT: f64 = 1.25;
const BAR_MIN_HEIGHT_PT: f64 = 4.0;
const BAR_MAX_HEIGHTS_PT: [f64; 4] = [12.0, 15.0, 11.0, 14.0];

/// Full up-and-down cycle counts across the 3.0s loop, corresponding to half-periods of
/// ~0.375s (0.4s), 0.30s, 0.50s, and ~0.375s (0.35s) with organic phase offsets.
const BAR_CYCLES: [f64; 4] = [4.0, 5.0, 3.0, 4.0];
const BAR_PHASES: [f64; 4] = [0.0, 1.35, 2.75, 4.20];

const BG_RGB: (u8, u8, u8) = (18, 18, 23);

/// Quantized dominant color + stable cache key (limits unique uploaded GIFs to ~37 colors lifetime).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DominantColor {
    pub rgb: (u8, u8, u8),
    pub cache_key: String,
}

impl Default for DominantColor {
    fn default() -> Self {
        // Apple Music signature crimson-pink fallback
        Self {
            rgb: (250, 45, 72),
            cache_key: "apple-default".to_string(),
        }
    }
}

/// Extract a vibrant, dark-UI-friendly dominant color from album cover image bytes.
pub fn extract_dominant_color(img_bytes: &[u8]) -> Option<DominantColor> {
    let img = image::load_from_memory(img_bytes).ok()?;
    let small = img.resize_exact(32, 32, FilterType::Triangle).to_rgb8();

    const HUE_BINS: usize = 18; // 20 degrees per bin
    let mut bin_weight = [0.0f64; HUE_BINS];
    let mut bin_r = [0.0f64; HUE_BINS];
    let mut bin_g = [0.0f64; HUE_BINS];
    let mut bin_b = [0.0f64; HUE_BINS];
    let mut total_sat_weight = 0.0f64;

    for px in small.pixels() {
        let [r, g, b] = px.0;
        let (h, s, v) = rgb_to_hsv(r, g, b);

        // Skip near-black shadows and washed-out near-white highlights.
        if v < 0.16 || (v > 0.96 && s < 0.12) {
            continue;
        }
        if s < 0.15 {
            continue;
        }

        // Prefer saturated, mid-to-bright accent tones so bars pop on dark Discord UI.
        let val_weight = 1.0 - (v - 0.65).abs() * 0.7;
        let weight = s.powf(1.5) * val_weight.max(0.2);

        let bin = ((h / 20.0).floor() as usize) % HUE_BINS;
        bin_weight[bin] += weight;
        bin_r[bin] += (r as f64) * weight;
        bin_g[bin] += (g as f64) * weight;
        bin_b[bin] += (b as f64) * weight;
        total_sat_weight += weight;
    }

    // Monochrome / B&W album cover -> crisp luminous silver-white
    if total_sat_weight < 12.0 {
        return Some(DominantColor {
            rgb: (234, 238, 246),
            cache_key: "mono".to_string(),
        });
    }

    let (best_bin, _) = bin_weight
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))?;

    let w = bin_weight[best_bin].max(1e-6);
    let avg_r = (bin_r[best_bin] / w).round().clamp(0.0, 255.0) as u8;
    let avg_g = (bin_g[best_bin] / w).round().clamp(0.0, 255.0) as u8;
    let avg_b = (bin_b[best_bin] / w).round().clamp(0.0, 255.0) as u8;

    let (h, s, v) = rgb_to_hsv(avg_r, avg_g, avg_b);

    // Quantize into 18 hue bins x 2 saturation tiers so similar album covers share cached GIFs.
    let q_hue = (best_bin as f64) * 20.0 + 10.0;
    let (tier, q_sat, q_val) = if s >= 0.45 {
        ("vivid", s.clamp(0.68, 0.90), v.clamp(0.88, 0.98))
    } else {
        ("soft", s.clamp(0.32, 0.45), v.clamp(0.86, 0.96))
    };

    let _ = h;
    let rgb = hsv_to_rgb(q_hue, q_sat, q_val);
    let cache_key = format!("h{best_bin:02}-{tier}");

    Some(DominantColor { rgb, cache_key })
}

/// Generate a smooth 20 FPS animated GIF of 4 center-anchored vertical bars in `color`.
pub fn generate_playing_equalizer_gif(color: (u8, u8, u8)) -> Result<Vec<u8>> {
    let palette = build_gradient_palette(BG_RGB, color);
    let mut out = Vec::with_capacity(24 * 1024);

    {
        let mut encoder = Encoder::new(&mut out, CANVAS_SIZE, CANVAS_SIZE, &palette)
            .context("Failed to initialize GIF encoder")?;
        encoder
            .set_repeat(Repeat::Infinite)
            .context("Failed to set GIF loop")?;

        for frame_idx in 0..TOTAL_FRAMES {
            let t = (frame_idx as f64) / (TOTAL_FRAMES as f64);
            let mut heights = [BAR_MIN_HEIGHT_PT; 4];
            for i in 0..4 {
                // Smooth ease-in-out autoreversing oscillation between 4pt and max_h
                let wave = 0.5 - 0.5 * (2.0 * PI * BAR_CYCLES[i] * t + BAR_PHASES[i]).cos();
                heights[i] = BAR_MIN_HEIGHT_PT + (BAR_MAX_HEIGHTS_PT[i] - BAR_MIN_HEIGHT_PT) * wave;
            }

            let pixels = render_bars_frame(heights, true);
            let mut frame = Frame::from_indexed_pixels(CANVAS_SIZE, CANVAS_SIZE, pixels, None);
            frame.delay = FRAME_DELAY_CS;
            encoder
                .write_frame(&frame)
                .context("Failed to write GIF frame")?;
        }
    }

    Ok(out)
}

/// Generate a crisp static 1-frame GIF where all 4 bars rest at 4 pt height in `color`.
pub fn generate_paused_equalizer_gif(color: (u8, u8, u8)) -> Result<Vec<u8>> {
    let palette = build_gradient_palette(BG_RGB, color);
    let mut out = Vec::with_capacity(4 * 1024);

    {
        let mut encoder = Encoder::new(&mut out, CANVAS_SIZE, CANVAS_SIZE, &palette)
            .context("Failed to initialize paused GIF encoder")?;
        let pixels = render_bars_frame([BAR_MIN_HEIGHT_PT; 4], false);
        let frame = Frame::from_indexed_pixels(CANVAS_SIZE, CANVAS_SIZE, pixels, None);
        encoder
            .write_frame(&frame)
            .context("Failed to write paused GIF frame")?;
    }

    Ok(out)
}

/// Build a 32-color palette from dark background -> soft glow -> bar color -> luminous highlight.
fn build_gradient_palette(bg: (u8, u8, u8), fg: (u8, u8, u8)) -> Vec<u8> {
    let highlight = (
        (fg.0 as u16 + (255 - fg.0 as u16) / 4) as u8,
        (fg.1 as u16 + (255 - fg.1 as u16) / 4) as u8,
        (fg.2 as u16 + (255 - fg.2 as u16) / 4) as u8,
    );

    let mut pal = Vec::with_capacity(32 * 3);
    for i in 0..32 {
        let t = (i as f64) / 31.0;
        let (r, g, b) = if t <= 0.85 {
            let k = t / 0.85;
            (
                lerp_u8(bg.0, fg.0, k),
                lerp_u8(bg.1, fg.1, k),
                lerp_u8(bg.2, fg.2, k),
            )
        } else {
            let k = (t - 0.85) / 0.15;
            (
                lerp_u8(fg.0, highlight.0, k),
                lerp_u8(fg.1, highlight.1, k),
                lerp_u8(fg.2, highlight.2, k),
            )
        };
        pal.push(r);
        pal.push(g);
        pal.push(b);
    }
    pal
}

/// Render 4 center-anchored rounded bars with antialiased SDF edges and subtle glow.
fn render_bars_frame(heights_pt: [f64; 4], active_glow: bool) -> Vec<u8> {
    let size = CANVAS_SIZE as usize;
    let mut buf = vec![0u8; size * size];

    let half_canvas = (size as f64) / 2.0;
    // Fit 23 pt width into ~64 px inside the 96x96 circular badge
    let scale = 2.8;
    let total_w = (4.0 * BAR_WIDTH_PT + 3.0 * BAR_GAP_PT) * scale;
    let start_x = half_canvas - total_w / 2.0;
    let bar_w = BAR_WIDTH_PT * scale;
    let bar_r = BAR_RADIUS_PT * scale;
    let step_x = (BAR_WIDTH_PT + BAR_GAP_PT) * scale;

    // Precompute bar center coordinates and half-extents
    let mut centers = [(0.0f64, 0.0f64, 0.0f64); 4]; // (cx, half_w, half_h)
    for i in 0..4 {
        let cx = start_x + (i as f64) * step_x + bar_w / 2.0;
        let half_h = (heights_pt[i] * scale) / 2.0;
        centers[i] = (cx, bar_w / 2.0, half_h);
    }

    let ring_outer = half_canvas - 2.0;
    let ring_inner = ring_outer - 2.6;

    for y in 0..size {
        let py = (y as f64) + 0.5;
        let dy_center = py - half_canvas;

        for x in 0..size {
            let px = (x as f64) + 0.5;
            let dx_center = px - half_canvas;
            let dist_center = (dx_center * dx_center + dy_center * dy_center).sqrt();

            // Subtle colored accent ring around the circular badge edge
            let mut intensity = if dist_center >= ring_inner && dist_center <= ring_outer {
                if active_glow {
                    0.26
                } else {
                    0.16
                }
            } else {
                0.0
            };

            // Minimum signed distance to any of the 4 center-anchored rounded rectangles
            let mut min_sdf = f64::MAX;
            for &(cx, hw, hh) in &centers {
                let sdf = sd_rounded_box(px - cx, py - half_canvas, hw, hh, bar_r);
                if sdf < min_sdf {
                    min_sdf = sdf;
                }
            }

            if min_sdf <= 0.5 {
                // Inside bar with 1px smooth antialiasing + slight bright center sheen
                let cov = (0.5 - min_sdf).clamp(0.0, 1.0);
                let vertical_highlight = (1.0 - (dy_center.abs() / 24.0).clamp(0.0, 1.0)) * 0.15;
                let bar_val = cov * (0.85 + vertical_highlight);
                if bar_val > intensity {
                    intensity = bar_val;
                }
            } else if active_glow && min_sdf < 7.5 {
                // Soft ambient glow around moving bars
                let glow = ((1.0 - min_sdf / 7.5).powi(2)) * 0.28;
                if glow > intensity {
                    intensity = glow;
                }
            }

            let idx = (intensity.clamp(0.0, 1.0) * 31.0).round() as u8;
            buf[y * size + x] = idx;
        }
    }

    buf
}

/// Signed distance function for a centered rounded box of half-extents `(bx, by)` and radius `r`.
fn sd_rounded_box(px: f64, py: f64, bx: f64, by: f64, r: f64) -> f64 {
    let r = r.min(bx).min(by);
    let qx = px.abs() - bx + r;
    let qy = py.abs() - by + r;
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    outside + inside - r
}

fn lerp_u8(a: u8, b: u8, t: f64) -> u8 {
    let v = (a as f64) + ((b as f64) - (a as f64)) * t.clamp(0.0, 1.0);
    v.round().clamp(0.0, 255.0) as u8
}

fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (f64, f64, f64) {
    let rf = (r as f64) / 255.0;
    let gf = (g as f64) / 255.0;
    let bf = (b as f64) / 255.0;

    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;

    let h = if delta < 1e-6 {
        0.0
    } else if (max - rf).abs() < 1e-6 {
        60.0 * (((gf - bf) / delta) % 6.0)
    } else if (max - gf).abs() < 1e-6 {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };
    let h = if h < 0.0 { h + 360.0 } else { h };
    let s = if max < 1e-6 { 0.0 } else { delta / max };
    (h, s, max)
}

fn hsv_to_rgb(h: f64, s: f64, v: f64) -> (u8, u8, u8) {
    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = match (h as i32) % 360 {
        0..=59 => (c, x, 0.0),
        60..=119 => (x, c, 0.0),
        120..=179 => (0.0, c, x),
        180..=239 => (0.0, x, c),
        240..=299 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb};
    use std::io::Cursor;

    fn make_solid_png(r: u8, g: u8, b: u8) -> Vec<u8> {
        let img = ImageBuffer::from_pixel(16, 16, Rgb([r, g, b]));
        let mut bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    #[test]
    fn extracts_dominant_color_from_vivid_cover() {
        let blue_png = make_solid_png(30, 120, 240);
        let dom = extract_dominant_color(&blue_png).expect("should extract color");
        // Blue channel should dominate
        assert!(dom.rgb.2 > dom.rgb.0 && dom.rgb.2 > dom.rgb.1);
        assert!(dom.cache_key.starts_with('h'));
    }

    #[test]
    fn detects_monochrome_album_cover() {
        let gray_png = make_solid_png(120, 120, 120);
        let dom = extract_dominant_color(&gray_png).expect("should extract mono");
        assert_eq!(dom.cache_key, "mono");
    }

    #[test]
    fn generates_compact_valid_playing_and_paused_gifs() {
        let playing = generate_playing_equalizer_gif((56, 189, 248)).unwrap();
        assert!(playing.starts_with(b"GIF89a"));
        assert!(
            playing.len() < 80_000,
            "GIF should stay lightweight, got {} bytes",
            playing.len()
        );

        let paused = generate_paused_equalizer_gif((56, 189, 248)).unwrap();
        assert!(paused.starts_with(b"GIF89a"));
        assert!(paused.len() < 10_000);
    }
}
