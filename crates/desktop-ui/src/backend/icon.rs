//! The product's icon, for the window, the Dock, the taskbar, the tray and the packages: a handset
//! with two signal arcs. It is drawn from its outline, so it is sharp at every size.

/// The side of the square the outline is given in.
const DESIGN: f32 = 1024.0;
const BLUE: [f32; 3] = [11.0, 57.0, 144.0];
const WHITE: [f32; 3] = [255.0, 255.0, 255.0];
const BLACK: [f32; 3] = [0.0, 0.0, 0.0];
/// Straight pieces that stand for one curve.
const CURVE_STEPS: u16 = 24;
/// The inner and outer radius of the two arcs, around the middle of the square.
const ARCS: [(f32, f32); 2] = [(164.0, 220.0), (302.0, 358.0)];

/// A piece of an outline, from where the one before it ended.
enum Edge {
    Line(f32, f32),
    Curve((f32, f32), (f32, f32), (f32, f32)),
}
use Edge::{Curve, Line};

/// The handset and the two caps that a gap parts from it: where each outline starts, and its edges.
const HANDSET: [((f32, f32), &[Edge]); 3] = [
    (
        (228.0, 243.0),
        &[
            Line(358.0, 427.0),
            Line(348.0, 437.0),
            Curve((335.0, 450.0), (329.0, 475.0), (340.0, 497.0)),
            Curve((384.0, 579.0), (457.0, 646.0), (525.0, 685.0)),
            Curve((547.0, 694.0), (570.0, 692.0), (586.0, 677.0)),
            Line(597.0, 665.0),
            Line(779.0, 800.0),
            Curve((738.0, 848.0), (690.0, 870.0), (638.0, 870.0)),
            Curve((530.0, 870.0), (397.0, 789.0), (300.0, 688.0)),
            Curve((213.0, 596.0), (153.0, 475.0), (153.0, 383.0)),
            Curve((153.0, 323.0), (180.0, 282.0), (228.0, 243.0)),
        ],
    ),
    (
        (250.0, 226.0),
        &[
            Line(272.0, 212.0),
            Curve((290.0, 202.0), (310.0, 204.0), (322.0, 221.0)),
            Line(404.0, 336.0),
            Curve((414.0, 352.0), (413.0, 372.0), (400.0, 385.0)),
            Line(379.0, 407.0),
        ],
    ),
    (
        (616.0, 646.0),
        &[
            Line(637.0, 624.0),
            Curve((652.0, 610.0), (672.0, 609.0), (688.0, 621.0)),
            Line(803.0, 707.0),
            Curve((820.0, 720.0), (822.0, 742.0), (810.0, 760.0)),
            Line(796.0, 779.0),
        ],
    ),
];

/// Renders the full-color app icon (RGBA8): the blue handset on a white rounded square.
pub fn render_app_icon_rgba(size: u32) -> Vec<u8> {
    render_badge(size, 0.06, 0.22, 0.9)
}

/// Renders the tray/menu bar icon: the handset alone in black on macOS, which recolours it, and on
/// its white square on Windows and Linux, where the bar may be dark.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn render_tray_icon_rgba(size: u32, monochrome: bool) -> Vec<u8> {
    if !monochrome {
        return render_badge(size, 0.0, 0.22, 1.12);
    }
    let glyph = Glyph::new();
    let scale = 1.34;
    paint(size, |x, y| {
        let coverage = glyph.coverage(size, scale, x, y);
        (BLACK, coverage)
    })
}

/// The handset on a white square with round corners; `scale` is how much of the design's size it
/// takes.
fn render_badge(size: u32, margin_ratio: f32, radius_ratio: f32, scale: f32) -> Vec<u8> {
    let glyph = Glyph::new();
    let s = size as f32;
    let box_half = s * (0.5 - margin_ratio);
    let corner = s * radius_ratio;
    paint(size, |x, y| {
        let edge = sd_rounded_box(x - s * 0.5, y - s * 0.5, box_half, box_half, corner);
        let ink = glyph.coverage(size, scale, x, y);
        let color = std::array::from_fn(|i| lerp(WHITE[i], BLUE[i], ink));
        (color, coverage(edge, 1.0))
    })
}

/// Asks `pixel` for the colour and opacity at the middle of every pixel.
fn paint(size: u32, pixel: impl Fn(f32, f32) -> ([f32; 3], f32)) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (color, alpha) = pixel(x as f32 + 0.5, y as f32 + 0.5);
            rgba.extend(color.map(|c| c.round().clamp(0.0, 255.0) as u8));
            rgba.push((alpha * 255.0).round().clamp(0.0, 255.0) as u8);
        }
    }
    rgba
}

/// The outlines of the handset as points.
struct Glyph {
    handset: [Vec<(f32, f32)>; 3],
}

impl Glyph {
    fn new() -> Self {
        Self {
            handset: HANDSET.map(|(start, edges)| flatten(start, edges)),
        }
    }

    /// How much of the pixel at `x`, `y` of an icon of `size` the drawing covers.
    fn coverage(&self, size: u32, scale: f32, x: f32, y: f32) -> f32 {
        let unit = DESIGN / (size as f32 * scale);
        let middle = size as f32 * 0.5;
        let px = DESIGN * 0.5 + (x - middle) * unit;
        let py = DESIGN * 0.5 + (y - middle) * unit;

        let handset = self
            .handset
            .iter()
            .map(|outline| sd_polygon(outline, px, py))
            .fold(f32::MAX, f32::min);
        let (dx, dy) = (px - DESIGN * 0.5, py - DESIGN * 0.5);
        let radius = dx.hypot(dy);
        // Quarter rings above and right of the middle.
        let arcs = ARCS
            .iter()
            .map(|(inner, outer)| (inner - radius).max(radius - outer).max(-dx).max(dy))
            .fold(f32::MAX, f32::min);
        coverage(handset.min(arcs), unit)
    }
}

fn flatten(start: (f32, f32), edges: &[Edge]) -> Vec<(f32, f32)> {
    let mut points = vec![start];
    let mut from = start;
    for edge in edges {
        match *edge {
            Line(x, y) => {
                from = (x, y);
                points.push(from);
            }
            Curve(a, b, to) => {
                for step in 1..=CURVE_STEPS {
                    let t = f32::from(step) / f32::from(CURVE_STEPS);
                    let u = 1.0 - t;
                    let weights = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                    let mix = |p: [f32; 4]| (0..4).map(|i| weights[i] * p[i]).sum();
                    points.push((mix([from.0, a.0, b.0, to.0]), mix([from.1, a.1, b.1, to.1])));
                }
                from = to;
            }
        }
    }
    points
}

/// The distance to the outline of a closed shape, negative inside it.
fn sd_polygon(points: &[(f32, f32)], px: f32, py: f32) -> f32 {
    let mut nearest = f32::MAX;
    let mut inside = false;
    let mut last = points[points.len() - 1];
    for &point in points {
        let (ex, ey) = (point.0 - last.0, point.1 - last.1);
        let (wx, wy) = (px - last.0, py - last.1);
        let h = ((wx * ex + wy * ey) / (ex * ex + ey * ey).max(1e-6)).clamp(0.0, 1.0);
        nearest = nearest.min((wx - ex * h).powi(2) + (wy - ey * h).powi(2));
        if (last.1 > py) != (point.1 > py) && px < last.0 + ex * (py - last.1) / ey {
            inside = !inside;
        }
        last = point;
    }
    if inside {
        -nearest.sqrt()
    } else {
        nearest.sqrt()
    }
}

fn sd_rounded_box(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let qx = px.abs() - bx + r;
    let qy = py.abs() - by + r;
    let out = qx.max(0.0).hypot(qy.max(0.0));
    out + qx.max(qy).min(0.0) - r
}

/// How much of a pixel `width` wide is inside a shape whose edge is `distance` away.
fn coverage(distance: f32, width: f32) -> f32 {
    (0.5 - distance / width).clamp(0.0, 1.0)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: u32 = 256;

    fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
        let at = ((y * SIZE + x) * 4) as usize;
        [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
    }

    #[test]
    fn the_icon_is_a_blue_handset_and_arcs_on_white() {
        let icon = render_app_icon_rgba(SIZE);
        let blue = [11, 57, 144, 255];
        assert_eq!(pixel(&icon, 0, 0)[3], 0, "the corner");
        assert_eq!(pixel(&icon, 128, 128), [255; 4], "the middle");
        assert_eq!(pixel(&icon, 70, 128), blue, "the handset");
        assert_eq!(pixel(&icon, 177, 79), blue, "the outer arc");
    }

    #[test]
    fn the_monochrome_tray_icon_has_no_square() {
        let icon = render_tray_icon_rgba(SIZE, true);
        assert_eq!(pixel(&icon, 128, 128)[3], 0, "the middle");
        assert!(icon.as_chunks::<4>().0.iter().all(|p| p[..3] == [0, 0, 0]));
    }
}
