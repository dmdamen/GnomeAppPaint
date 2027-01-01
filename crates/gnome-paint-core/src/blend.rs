//! Layer blend modes.
//!
//! Translated from Paint.NET 3.36 (`UserBlendOps`), MIT License; see
//! `LICENSES/Paint.NET.txt`.

use crate::color::{Rgba, scale};

/// How a layer's colours combine with what is below it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Additive,
    ColorBurn,
    ColorDodge,
    Reflect,
    Glow,
    Overlay,
    Difference,
    Negation,
    Lighten,
    Darken,
    Screen,
    Xor,
}

impl BlendMode {
    pub const ALL: [BlendMode; 14] = [
        BlendMode::Normal,
        BlendMode::Multiply,
        BlendMode::Additive,
        BlendMode::ColorBurn,
        BlendMode::ColorDodge,
        BlendMode::Reflect,
        BlendMode::Glow,
        BlendMode::Overlay,
        BlendMode::Difference,
        BlendMode::Negation,
        BlendMode::Lighten,
        BlendMode::Darken,
        BlendMode::Screen,
        BlendMode::Xor,
    ];

    /// What `top` looks like over `bottom` in this mode.
    pub fn blend(self, bottom: Rgba, top: Rgba) -> Rgba {
        if self == BlendMode::Normal {
            return top.over(bottom);
        }
        // Coverage of the bottom alone, of both, and of the top alone.
        let both = scale(bottom.a, top.a);
        let below = scale(bottom.a, 255 - top.a);
        let above = top.a - both;
        let total = u32::from(below) + u32::from(top.a);
        if total == 0 {
            return Rgba::TRANSPARENT;
        }
        let mix = |b: u8, t: u8| {
            let sum = u32::from(b) * u32::from(below)
                + u32::from(t) * u32::from(above)
                + u32::from(self.channel(b, t)) * u32::from(both);
            (sum / total) as u8
        };
        Rgba::new(mix(bottom.r, top.r), mix(bottom.g, top.g), mix(bottom.b, top.b), total as u8)
    }

    /// One channel of an opaque `t` on an opaque `b`.
    fn channel(self, b: u8, t: u8) -> u8 {
        let (wide_b, wide_t) = (u32::from(b), u32::from(t));
        let clamp = |v: u32| v.min(255) as u8;
        match self {
            BlendMode::Normal => t,
            BlendMode::Multiply => scale(b, t),
            BlendMode::Additive => b.saturating_add(t),
            BlendMode::ColorBurn => (255 * (255 - wide_b)).checked_div(wide_t).map_or(0, |v| 255 - clamp(v)),
            BlendMode::ColorDodge => (255 * wide_b).checked_div(255 - wide_t).map_or(255, clamp),
            BlendMode::Reflect => (wide_b * wide_b).checked_div(255 - wide_t).map_or(255, clamp),
            BlendMode::Glow => BlendMode::Reflect.channel(t, b),
            BlendMode::Overlay if b < 128 => scale(2 * b, t),
            BlendMode::Overlay => 255 - scale(2 * (255 - b), 255 - t),
            BlendMode::Difference => b.abs_diff(t),
            BlendMode::Negation => 255 - 255u32.abs_diff(wide_b + wide_t) as u8,
            BlendMode::Lighten => b.max(t),
            BlendMode::Darken => b.min(t),
            BlendMode::Screen => 255 - scale(255 - b, 255 - t),
            BlendMode::Xor => b ^ t,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gray(v: u8, a: u8) -> Rgba {
        Rgba::new(v, v, v, a)
    }

    fn opaque(mode: BlendMode, bottom: u8, top: u8) -> u8 {
        let c = mode.blend(gray(bottom, 255), gray(top, 255));
        assert_eq!(c, gray(c.r, 255));
        c.r
    }

    /// Worked out by hand from the formulas in Paint.NET's UserBlendOps.
    #[test]
    fn opaque_colours_follow_the_formula() {
        for (mode, expected) in [
            (BlendMode::Normal, [100, 200, 90]),
            (BlendMode::Multiply, [78, 78, 21]),
            (BlendMode::Additive, [255, 255, 150]),
            (BlendMode::ColorBurn, [115, 58, 0]),
            (BlendMode::ColorDodge, [255, 255, 92]),
            (BlendMode::Reflect, [255, 181, 21]),
            (BlendMode::Glow, [181, 255, 41]),
            (BlendMode::Overlay, [188, 157, 42]),
            (BlendMode::Difference, [100, 100, 30]),
            (BlendMode::Negation, [210, 210, 150]),
            (BlendMode::Lighten, [200, 200, 90]),
            (BlendMode::Darken, [100, 100, 60]),
            (BlendMode::Screen, [222, 222, 129]),
            (BlendMode::Xor, [172, 172, 102]),
        ] {
            let got = [(200, 100), (100, 200), (60, 90)].map(|(b, t)| opaque(mode, b, t));
            assert_eq!(got, expected, "{mode:?}");
        }
    }

    #[test]
    fn divisions_by_zero_have_a_fixed_answer() {
        assert_eq!(opaque(BlendMode::ColorBurn, 255, 0), 0);
        assert_eq!(opaque(BlendMode::ColorDodge, 0, 255), 255);
        assert_eq!(opaque(BlendMode::Reflect, 0, 255), 255);
        assert_eq!(opaque(BlendMode::Glow, 255, 0), 255);
    }

    #[test]
    fn overlay_switches_formula_at_half() {
        assert_eq!(opaque(BlendMode::Overlay, 127, 100), 100);
        assert_eq!(opaque(BlendMode::Overlay, 128, 100), 101);
    }

    #[test]
    fn channels_are_independent() {
        let c = BlendMode::Multiply.blend(Rgba::new(255, 100, 0, 255), Rgba::new(7, 200, 9, 255));
        assert_eq!(c, Rgba::new(7, 78, 0, 255));
    }

    #[test]
    fn translucent_layers_mix_by_coverage() {
        assert_eq!(BlendMode::Multiply.blend(gray(200, 128), gray(100, 128)), gray(126, 192));
    }

    #[test]
    fn transparency_leaves_the_other_colour_in_every_mode() {
        for mode in BlendMode::ALL {
            assert_eq!(mode.blend(gray(9, 0), gray(77, 130)), gray(77, 130), "{mode:?}");
            assert_eq!(mode.blend(gray(77, 130), gray(9, 0)), gray(77, 130), "{mode:?}");
            assert_eq!(mode.blend(gray(9, 0), gray(8, 0)).a, 0, "{mode:?}");
        }
    }
}
