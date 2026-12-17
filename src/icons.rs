use ksni::Icon;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconState {
    Warp,
    Proton,
    Off,
    Switching,
    Both,
}

const SIZE: usize = 32;

static ICON_WARP: LazyLock<Icon> = LazyLock::new(|| render_icon(IconState::Warp));
static ICON_PROTON: LazyLock<Icon> = LazyLock::new(|| render_icon(IconState::Proton));
static ICON_OFF: LazyLock<Icon> = LazyLock::new(|| render_icon(IconState::Off));
static ICON_SWITCHING: LazyLock<Icon> = LazyLock::new(|| render_icon(IconState::Switching));
static ICON_BOTH: LazyLock<Icon> = LazyLock::new(|| render_icon(IconState::Both));

pub fn icon_for(state: IconState) -> Icon {
    match state {
        IconState::Warp => ICON_WARP.clone(),
        IconState::Proton => ICON_PROTON.clone(),
        IconState::Off => ICON_OFF.clone(),
        IconState::Switching => ICON_SWITCHING.clone(),
        IconState::Both => ICON_BOTH.clone(),
    }
}

pub fn render_icon(state: IconState) -> Icon {
    let mut data = vec![0_u8; SIZE * SIZE * 4];

    let (fill_left, fill_right, border) = match state {
        IconState::Warp => (
            [0x1F, 0x24, 0x30, 0xFF],
            [0x1F, 0x24, 0x30, 0xFF],
            [0xF3, 0x80, 0x20, 0xFF],
        ),
        IconState::Proton => (
            [0x6D, 0x4A, 0xFF, 0xFF],
            [0x6D, 0x4A, 0xFF, 0xFF],
            [0xB7, 0xA6, 0xFF, 0xFF],
        ),
        IconState::Off => (
            [0x23, 0x27, 0x30, 0xCC],
            [0x23, 0x27, 0x30, 0xCC],
            [0x9A, 0xA0, 0xA6, 0xFF],
        ),
        IconState::Switching => (
            [0x1E, 0x29, 0x3B, 0xFF],
            [0x1E, 0x29, 0x3B, 0xFF],
            [0x3B, 0x82, 0xF6, 0xFF],
        ),
        IconState::Both => (
            [0xF3, 0x80, 0x20, 0xFF],
            [0x6D, 0x4A, 0xFF, 0xFF],
            [0xE5, 0xE7, 0xEB, 0xFF],
        ),
    };

    for y in 0..SIZE {
        for x in 0..SIZE {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let d = shield_sdf(px, py);

            // Outer anti-aliased shield fill and 2px border
            if d < 0.8 {
                let alpha_fill = clamp01(0.5 - d);
                let border_alpha = if d > -2.3 {
                    clamp01((d + 2.3).min(0.8 - d))
                } else {
                    0.0
                };
                let base = if px < 16.0 { fill_left } else { fill_right };
                let mut col = [
                    base[0],
                    base[1],
                    base[2],
                    ((base[3] as f32) * alpha_fill) as u8,
                ];
                if border_alpha > 0.0 {
                    col = blend_rgba(
                        col,
                        [
                            border[0],
                            border[1],
                            border[2],
                            (255.0 * border_alpha) as u8,
                        ],
                    );
                }
                set_pixel(&mut data, x, y, col);
            }

            // Center emblem per state
            match state {
                IconState::Warp => {
                    // Stylized orange cloud inside shield
                    let c1 = circle_alpha(px, py, 12.2, 16.2, 3.6);
                    let c2 = circle_alpha(px, py, 16.2, 14.0, 4.4);
                    let c3 = circle_alpha(px, py, 20.0, 16.6, 3.1);
                    let bar = rect_alpha(px, py, 12.0, 15.6, 20.2, 19.7);
                    let a = c1.max(c2).max(c3).max(bar);
                    if a > 0.0 {
                        blend_pixel(&mut data, x, y, [0xF3, 0x80, 0x20, (255.0 * a) as u8]);
                    }
                }
                IconState::Proton => {
                    // White "P" glyph
                    let stem = rect_alpha(px, py, 11.8, 10.0, 14.4, 21.5);
                    let top = rect_alpha(px, py, 11.8, 10.0, 18.6, 12.4);
                    let mid = rect_alpha(px, py, 11.8, 14.5, 18.6, 16.9);
                    let right = rect_alpha(px, py, 17.0, 10.5, 19.6, 16.4);
                    let a = stem.max(top).max(mid).max(right);
                    if a > 0.0 {
                        blend_pixel(&mut data, x, y, [0xFF, 0xFF, 0xFF, (255.0 * a) as u8]);
                    }
                }
                IconState::Off => {
                    // Cross mark
                    let d1 = segment_alpha(px, py, 11.5, 11.5, 20.5, 20.5, 1.3);
                    let d2 = segment_alpha(px, py, 20.5, 11.5, 11.5, 20.5, 1.3);
                    let a = d1.max(d2);
                    if a > 0.0 {
                        blend_pixel(&mut data, x, y, [0x9A, 0xA0, 0xA6, (255.0 * a) as u8]);
                    }
                }
                IconState::Switching => {
                    // Dual opposing arrows
                    let a1 = segment_alpha(px, py, 10.0, 13.0, 22.0, 13.0, 1.2)
                        .max(segment_alpha(px, py, 18.5, 10.2, 22.0, 13.0, 1.2))
                        .max(segment_alpha(px, py, 18.5, 15.8, 22.0, 13.0, 1.2));
                    let a2 = segment_alpha(px, py, 22.0, 19.0, 10.0, 19.0, 1.2)
                        .max(segment_alpha(px, py, 13.5, 16.2, 10.0, 19.0, 1.2))
                        .max(segment_alpha(px, py, 13.5, 21.8, 10.0, 19.0, 1.2));
                    let a = a1.max(a2);
                    if a > 0.0 {
                        blend_pixel(&mut data, x, y, [0xF5, 0x9E, 0x0B, (255.0 * a) as u8]);
                    }
                }
                IconState::Both => {
                    // Vertical center divider highlight
                    let div = rect_alpha(px, py, 15.2, 7.5, 16.8, 24.5);
                    if div > 0.0 {
                        blend_pixel(&mut data, x, y, [0xFF, 0xFF, 0xFF, (190.0 * div) as u8]);
                    }
                }
            }

            // Bottom-right status dot for Proton (green) and Both (amber)
            if matches!(state, IconState::Proton | IconState::Both) {
                let ring = circle_alpha(px, py, 24.2, 24.2, 5.2);
                let dot = circle_alpha(px, py, 24.2, 24.2, 3.8);
                if ring > 0.0 {
                    blend_pixel(&mut data, x, y, [0x11, 0x18, 0x27, (255.0 * ring) as u8]);
                }
                if dot > 0.0 {
                    let dot_rgb = if state == IconState::Proton {
                        [0x2E, 0xCC, 0x71]
                    } else {
                        [0xF5, 0x9E, 0x0B]
                    };
                    blend_pixel(
                        &mut data,
                        x,
                        y,
                        [dot_rgb[0], dot_rgb[1], dot_rgb[2], (255.0 * dot) as u8],
                    );
                }
            }
        }
    }

    Icon {
        width: SIZE as i32,
        height: SIZE as i32,
        data,
    }
}

fn shield_sdf(px: f32, py: f32) -> f32 {
    // Signed distance-like approximation to a crisp shield in [5..27] x [3..29]
    let dx = (px - 16.0).abs();
    let top_dist = 3.5 - py;
    let width_at_y = if py <= 15.5 {
        10.5
    } else {
        let t = ((py - 15.5) / 13.5).clamp(0.0, 1.2);
        (10.5 * (1.0 - t * t * 0.92)).max(0.0)
    };
    let side_dist = dx - width_at_y;
    let bottom_dist = py - 28.5;
    top_dist.max(side_dist).max(bottom_dist)
}

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

fn circle_alpha(px: f32, py: f32, cx: f32, cy: f32, r: f32) -> f32 {
    let dist = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - r;
    clamp01(0.6 - dist)
}

fn rect_alpha(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let dx = (x0 - px).max(px - x1);
    let dy = (y0 - py).max(py - y1);
    clamp01(0.5 - dx.max(dy))
}

fn segment_alpha(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, half_w: f32) -> f32 {
    let vx = x1 - x0;
    let vy = y1 - y0;
    let len_sq = vx * vx + vy * vy;
    let t = if len_sq > 0.0 {
        (((px - x0) * vx + (py - y0) * vy) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let proj_x = x0 + t * vx;
    let proj_y = y0 + t * vy;
    let dist = ((px - proj_x).powi(2) + (py - proj_y).powi(2)).sqrt() - half_w;
    clamp01(0.6 - dist)
}

fn set_pixel(buf: &mut [u8], x: usize, y: usize, rgba: [u8; 4]) {
    let idx = (y * SIZE + x) * 4;
    // ksni::Icon expects ARGB32 big-endian
    buf[idx] = rgba[3];
    buf[idx + 1] = rgba[0];
    buf[idx + 2] = rgba[1];
    buf[idx + 3] = rgba[2];
}

fn blend_pixel(buf: &mut [u8], x: usize, y: usize, fg_rgba: [u8; 4]) {
    let idx = (y * SIZE + x) * 4;
    let bg_rgba = [buf[idx + 1], buf[idx + 2], buf[idx + 3], buf[idx]];
    let out = blend_rgba(bg_rgba, fg_rgba);
    set_pixel(buf, x, y, out);
}

fn blend_rgba(bg: [u8; 4], fg: [u8; 4]) -> [u8; 4] {
    let fa = fg[3] as f32 / 255.0;
    let ba = bg[3] as f32 / 255.0;
    let out_a = fa + ba * (1.0 - fa);
    if out_a <= 0.0001 {
        return [0, 0, 0, 0];
    }
    let blend_c = |b: u8, f: u8| -> u8 {
        (((f as f32 * fa) + (b as f32 * ba * (1.0 - fa))) / out_a)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [
        blend_c(bg[0], fg[0]),
        blend_c(bg[1], fg[1]),
        blend_c(bg[2], fg[2]),
        (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}
