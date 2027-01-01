//! Color gradients.
//!
//! Translated from Paint.NET 3.36 (`GradientRenderers`), MIT License; see
//! `LICENSES/Paint.NET.txt`.

use std::f64::consts::PI;

use crate::color::Rgba;
use crate::raster::{Point, Spot};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GradientKind {
    Linear,
    /// Linear, and the same again the other way.
    Reflected,
    Diamond,
    Radial,
    Conical,
}

impl GradientKind {
    pub const ALL: [GradientKind; 5] = [
        GradientKind::Linear,
        GradientKind::Reflected,
        GradientKind::Diamond,
        GradientKind::Radial,
        GradientKind::Conical,
    ];
}

/// How far each pixel is along the gradient: 0 is its first color, 1 its last.
pub fn position(kind: GradientKind, start: Spot, end: Spot) -> impl Fn(Point) -> f64 {
    let (vx, vy) = (end.0 - start.0, end.1 - start.1);
    let length = vx.hypot(vy);
    move |(x, y)| {
        if length == 0.0 {
            return 1.0;
        }
        let (dx, dy) = (f64::from(x) - start.0, f64::from(y) - start.1);
        // Along the gradient and across it, in lengths of the gradient.
        let along = (dx * vx + dy * vy) / (length * length);
        let across = (dx * vy - dy * vx) / (length * length);
        let t = match kind {
            GradientKind::Linear => along,
            GradientKind::Reflected => along.abs(),
            GradientKind::Diamond => along.abs() + across.abs(),
            GradientKind::Radial => dx.hypot(dy) / length,
            // The angle with the gradient, half a turn being 1.
            GradientKind::Conical => across.atan2(along).abs() / PI,
        };
        t.clamp(0.0, 1.0)
    }
}

/// The color at `t`, 0 to 1, between two others.
pub fn mix(from: Rgba, to: Rgba, t: f64) -> Rgba {
    let part = (t * 255.0) as u32;
    // A color counts as far as it is opaque.
    let (a, b) = ((255 - part) * u32::from(from.a), part * u32::from(to.a));
    let total = f64::from(a + b);
    if total == 0.0 {
        return Rgba::TRANSPARENT;
    }
    let channel = |c: u8, d: u8| ((f64::from(c) * f64::from(a) + f64::from(d) * f64::from(b)) / total).round() as u8;
    Rgba::new(channel(from.r, to.r), channel(from.g, to.g), channel(from.b, to.b), (total / 255.0).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(kind: GradientKind, to: Spot, expected: &[(Point, f64)]) {
        let at = position(kind, (0.0, 0.0), to);
        for (p, t) in expected {
            assert!((at(*p) - t).abs() < 1e-9, "{kind:?} to {to:?} at {p:?}: {} instead of {t}", at(*p));
        }
    }

    #[test]
    fn straight_gradients() {
        let right = (10.0, 0.0);
        close(GradientKind::Linear, right, &[((-5, 3), 0.0), ((5, 9), 0.5), ((20, 0), 1.0)]);
        close(GradientKind::Linear, (4.0, 4.0), &[((4, 0), 0.5), ((0, 2), 0.25), ((4, 4), 1.0)]);
        close(GradientKind::Reflected, right, &[((-5, 3), 0.5), ((5, 9), 0.5), ((-20, 0), 1.0)]);
        close(GradientKind::Diamond, right, &[((5, 0), 0.5), ((0, 5), 0.5), ((-3, -2), 0.5), ((9, 9), 1.0)]);
        close(GradientKind::Diamond, (4.0, 4.0), &[((4, 0), 1.0), ((1, 1), 0.25), ((1, -1), 0.25), ((2, 0), 0.5)]);
    }

    #[test]
    fn round_gradients() {
        close(GradientKind::Radial, (10.0, 0.0), &[((0, 0), 0.0), ((3, 4), 0.5), ((-10, 5), 1.0)]);
        close(GradientKind::Conical, (10.0, 0.0), &[((5, 0), 0.0), ((0, 5), 0.5), ((0, -5), 0.5), ((-5, 0), 1.0)]);
        close(GradientKind::Conical, (0.0, 10.0), &[((0, 5), 0.0), ((5, 0), 0.5), ((-5, 0), 0.5), ((-5, -5), 0.75)]);
        close(GradientKind::Conical, (0.0, -10.0), &[((0, -5), 0.0), ((-5, 5), 0.75)]);
    }

    #[test]
    fn starts_where_it_starts() {
        for kind in GradientKind::ALL {
            let at = position(kind, (3.0, 2.0), (7.0, 5.0));
            assert!((at((7, 5)) - if kind == GradientKind::Conical { 0.0 } else { 1.0 }).abs() < 1e-9, "{kind:?}");
            if kind != GradientKind::Conical {
                assert_eq!(at((3, 2)), 0.0, "{kind:?}");
            }
            assert_eq!(position(kind, (3.0, 2.0), (3.0, 2.0))((9, 9)), 1.0, "{kind:?} without a length");
        }
    }

    #[test]
    fn mixes_colors_by_their_alpha() {
        let blue = Rgba::new(0, 0, 255, 255);
        assert_eq!(mix(Rgba::BLACK, blue, 0.0), Rgba::BLACK);
        assert_eq!(mix(Rgba::BLACK, blue, 1.0), blue);
        assert_eq!(mix(Rgba::BLACK, blue, 0.5), Rgba::new(0, 0, 127, 255));
        assert_eq!(mix(Rgba::new(255, 0, 0, 0), blue, 0.5), Rgba::new(0, 0, 255, 127));
        assert_eq!(mix(Rgba::new(200, 100, 40, 100), Rgba::new(0, 0, 0, 100), 0.2), Rgba::new(160, 80, 32, 100));
        assert_eq!(mix(Rgba::TRANSPARENT, Rgba::TRANSPARENT, 0.5), Rgba::TRANSPARENT);
    }
}
