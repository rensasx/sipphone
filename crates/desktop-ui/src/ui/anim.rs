//! Lightweight 60fps easing & pulse animation helpers for `iced`.

use std::f32::consts::TAU;
use std::time::{Duration, Instant};

use iced::Color;

/// Smoothly decays from `1.0` -> `0.0` over `duration` using cubic ease-out.
pub fn decay_ease_out(at: Instant, duration: Duration) -> f32 {
    let elapsed = at.elapsed().as_secs_f32();
    let total = duration.as_secs_f32().max(0.001);
    let t = (elapsed / total).clamp(0.0, 1.0);
    let inv = 1.0 - t;
    inv * inv * inv
}

/// Smooth sinusoidal pulse in `[0.0, 1.0]` for incoming/dialing call rings.
pub fn pulse_wave(epoch: Instant, period_secs: f32) -> f32 {
    let phase = (epoch.elapsed().as_secs_f32() / period_secs.max(0.1)) * TAU;
    (phase.sin() + 1.0) * 0.5
}

/// Linearly interpolates between two `Color` values.
pub fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let k = t.clamp(0.0, 1.0);
    Color {
        r: a.r + (b.r - a.r) * k,
        g: a.g + (b.g - a.g) * k,
        b: a.b + (b.b - a.b) * k,
        a: a.a + (b.a - a.a) * k,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lerp_color_interpolates_endpoints() {
        let black = Color::BLACK;
        let white = Color::WHITE;
        assert_eq!(lerp_color(black, white, 0.0), black);
        assert_eq!(lerp_color(black, white, 1.0), white);
    }
}
