//! Procedural anti-aliased sipPhone product icons for Dock, Taskbar, and Tray.

/// Renders the full-color sipPhone rounded-squircle app icon (RGBA8).
pub fn render_app_icon_rgba(size: u32) -> Vec<u8> {
    render_badge_rgba(size, 0.06, 0.22)
}

/// Renders the tray/menu bar icon (monochrome circle-cutout on macOS, color circle badge on Windows/Linux).
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn render_tray_icon_rgba(size: u32, monochrome: bool) -> Vec<u8> {
    if monochrome {
        render_monochrome_circle_handset_rgba(size)
    } else {
        render_color_circle_handset_rgba(size)
    }
}

fn render_badge_rgba(size: u32, margin_ratio: f32, radius_ratio: f32) -> Vec<u8> {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let half = s * 0.5;
    let box_half = s * (0.5 - margin_ratio);
    let corner = s * radius_ratio;
    let aa = (s / 64.0).max(0.8);

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let nx = (px - half) / box_half;
            let ny = (py - half) / box_half;

            let d_box = sd_rounded_box(px - half, py - half, box_half, box_half, corner);
            let bg_alpha = smooth_coverage(d_box, aa);
            if bg_alpha <= 0.0 {
                continue;
            }

            // Diagonal Azure (#0A84FF) -> Indigo (#5E5CE6) gradient.
            let t = ((px + py) / (2.0 * s)).clamp(0.0, 1.0);
            let mut r = lerp(10.0, 94.0, t);
            let mut g = lerp(132.0, 92.0, t);
            let mut b = lerp(255.0, 230.0, t);

            // Subtle top specular rim inside the squircle.
            if d_box > -aa * 2.2 {
                let rim = ((1.0 - ny) * 0.5).clamp(0.0, 1.0) * 0.22;
                r = lerp(r, 255.0, rim);
                g = lerp(g, 255.0, rim);
                b = lerp(b, 255.0, rim);
            }

            let glyph_alpha = glyph_coverage(nx, ny, aa / box_half);
            let final_r = lerp(r, 255.0, glyph_alpha).round().clamp(0.0, 255.0) as u8;
            let final_g = lerp(g, 255.0, glyph_alpha).round().clamp(0.0, 255.0) as u8;
            let final_b = lerp(b, 255.0, glyph_alpha).round().clamp(0.0, 255.0) as u8;
            let final_a = (bg_alpha * 255.0).round().clamp(0.0, 255.0) as u8;

            let idx = ((y * size + x) * 4) as usize;
            rgba[idx] = final_r;
            rgba[idx + 1] = final_g;
            rgba[idx + 2] = final_b;
            rgba[idx + 3] = final_a;
        }
    }

    rgba
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn render_monochrome_circle_handset_rgba(size: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let half = s * 0.5;
    let scale = s * 0.48;
    let aa = 1.15 / scale;

    for y in 0..size {
        for x in 0..size {
            let nx = (x as f32 + 0.5 - half) / scale;
            let ny = (y as f32 + 0.5 - half) / scale;
            let d_circle = (nx * nx + ny * ny).sqrt() - 0.88;
            let circle_cov = smooth_coverage(d_circle, aa);
            if circle_cov <= 0.0 {
                continue;
            }
            let handset_cov = handset_coverage(nx * 1.18 + 0.03, ny * 1.18 - 0.03, aa * 1.18);
            let alpha = (circle_cov * (1.0 - handset_cov)).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }
            let idx = ((y * size + x) * 4) as usize;
            rgba[idx] = 0;
            rgba[idx + 1] = 0;
            rgba[idx + 2] = 0;
            rgba[idx + 3] = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    rgba
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn render_color_circle_handset_rgba(size: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let half = s * 0.5;
    let scale = s * 0.48;
    let aa = 1.15 / scale;

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let nx = (px - half) / scale;
            let ny = (py - half) / scale;
            let d_circle = (nx * nx + ny * ny).sqrt() - 0.90;
            let bg_alpha = smooth_coverage(d_circle, aa);
            if bg_alpha <= 0.0 {
                continue;
            }

            let t = ((px + py) / (2.0 * s)).clamp(0.0, 1.0);
            let mut r = lerp(10.0, 94.0, t);
            let mut g = lerp(132.0, 92.0, t);
            let mut b = lerp(255.0, 230.0, t);
            if d_circle > -aa * 2.2 {
                let rim = ((1.0 - ny) * 0.5).clamp(0.0, 1.0) * 0.24;
                r = lerp(r, 255.0, rim);
                g = lerp(g, 255.0, rim);
                b = lerp(b, 255.0, rim);
            }

            let glyph_alpha = handset_coverage(nx * 1.18 + 0.03, ny * 1.18 - 0.03, aa * 1.18);
            let idx = ((y * size + x) * 4) as usize;
            rgba[idx] = lerp(r, 255.0, glyph_alpha).round().clamp(0.0, 255.0) as u8;
            rgba[idx + 1] = lerp(g, 255.0, glyph_alpha).round().clamp(0.0, 255.0) as u8;
            rgba[idx + 2] = lerp(b, 255.0, glyph_alpha).round().clamp(0.0, 255.0) as u8;
            rgba[idx + 3] = (bg_alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    rgba
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn handset_coverage(nx: f32, ny: f32, aa: f32) -> f32 {
    let d_spine = sd_arc_segment(nx + 0.24, ny - 0.24, 0.58, -0.95, 0.02, 0.115);
    let d_ear = sd_rounded_capsule(nx, ny, -0.33, -0.39, -0.21, -0.27, 0.125);
    let d_mouth = sd_rounded_capsule(nx, ny, 0.27, 0.21, 0.39, 0.33, 0.125);
    smooth_coverage(d_spine.min(d_ear).min(d_mouth), aa)
}

/// Evaluates normalized (-1..1) sipPhone handset + signal pulse arcs SDF coverage.
fn glyph_coverage(nx: f32, ny: f32, aa: f32) -> f32 {
    // Handset: curved diagonal spine from (-0.40, -0.34) to (0.34, 0.40) + ear/mouth caps.
    let d_spine = sd_arc_segment(nx + 0.24, ny - 0.24, 0.58, -0.95, 0.02, 0.105);
    let d_ear = sd_rounded_capsule(nx, ny, -0.33, -0.39, -0.21, -0.27, 0.115);
    let d_mouth = sd_rounded_capsule(nx, ny, 0.27, 0.21, 0.39, 0.33, 0.115);
    let d_handset = d_spine.min(d_ear).min(d_mouth);

    // Two pulse/signal arcs in the upper-right quadrant centered at (-0.06, 0.06).
    let ax = nx + 0.06;
    let ay = ny - 0.06;
    let d_wave1 = sd_arc_segment(ax, ay, 0.34, -1.35, -0.22, 0.055);
    let d_wave2 = sd_arc_segment(ax, ay, 0.54, -1.35, -0.22, 0.055);

    let d = d_handset.min(d_wave1).min(d_wave2);
    smooth_coverage(d, aa)
}

fn sd_rounded_box(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let qx = px.abs() - bx + r;
    let qy = py.abs() - by + r;
    let out = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    out + inside - r
}

fn sd_rounded_capsule(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, r: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = (bax * bax + bay * bay).max(1e-6);
    let h = ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0);
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt() - r
}

fn sd_arc_segment(
    px: f32,
    py: f32,
    radius: f32,
    angle_min: f32,
    angle_max: f32,
    thickness: f32,
) -> f32 {
    let angle = py.atan2(px);
    if angle >= angle_min && angle <= angle_max {
        (px * px + py * py).sqrt().sub_abs(radius) - thickness
    } else {
        let (s1, c1) = angle_min.sin_cos();
        let (s2, c2) = angle_max.sin_cos();
        let d1 = ((px - radius * c1).powi(2) + (py - radius * s1).powi(2)).sqrt();
        let d2 = ((px - radius * c2).powi(2) + (py - radius * s2).powi(2)).sqrt();
        d1.min(d2) - thickness
    }
}

trait SubAbs {
    fn sub_abs(self, other: Self) -> Self;
}

impl SubAbs for f32 {
    fn sub_abs(self, other: Self) -> Self {
        (self - other).abs()
    }
}

fn smooth_coverage(dist: f32, aa: f32) -> f32 {
    ((-dist / aa) + 0.5).clamp(0.0, 1.0)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
