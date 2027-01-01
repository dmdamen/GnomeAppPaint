//! Colour adjustments.
//!
//! Translated from Paint.NET 3.36 (`UnaryPixelOps`, `HistogramRgb` and the
//! adjustment effects), MIT License; see `LICENSES/Paint.NET.txt`.

use crate::color::Rgba;
use crate::image::Image;

/// The pixel's brightness as Paint.NET rounds it (down).
fn intensity(c: Rgba) -> i32 {
    ((19595 * u32::from(c.r) + 38470 * u32::from(c.g) + 7471 * u32::from(c.b)) >> 16) as i32
}

/// The same alpha with every colour channel changed by `f`.
fn channels(c: Rgba, f: impl Fn(i32) -> i32) -> Rgba {
    let g = |v: u8| f(i32::from(v)).clamp(0, 255) as u8;
    Rgba::new(g(c.r), g(c.g), g(c.b), c.a)
}

/// Brightness and contrast, both from -100 to 100 (0 = unchanged).
pub fn brightness_contrast(brightness: i32, contrast: i32) -> impl Fn(Rgba) -> Rgba {
    move |c| {
        let i = intensity(c);
        let from_middle = i - 127;
        let target = match contrast {
            100 => return channels(c, |_| if i + brightness < 128 { 0 } else { 255 }),
            ..0 => from_middle * (contrast + 100) / 100 + brightness,
            _ => (from_middle + brightness) * 100 / (100 - contrast),
        };
        channels(c, |v| v + target - from_middle)
    }
}

/// Hue in degrees (-180 to 180), saturation in percent (0 to 200, 100 =
/// unchanged) and lightness from -100 to 100.
pub fn hue_saturation(hue: i32, saturation: i32, lightness: i32) -> impl Fn(Rgba) -> Rgba {
    // The upper half of the slider reaches four times the saturation.
    let percent = saturation.max(saturation * 3 - 200);
    let factor = percent * 1024 / 100;
    let white = lightness.max(0) * 255 / 100;
    let amount = lightness.abs() * 255 / 100;
    move |c| {
        let i = intensity(c);
        let c = channels(c, |v| (i * 1024 + (v - i) * factor) >> 10);
        let c = turn_hue(c, f64::from(hue));
        if amount == 0 { c } else { channels(c, |v| (v * (255 - amount) + 255 * white) / 256) }
    }
}

/// Paint.NET goes through whole-number HSV here, which leaves only 100
/// brightness steps; this keeps the fractions.
fn turn_hue(c: Rgba, degrees: f64) -> Rgba {
    let [r, g, b] = [c.r, c.g, c.b].map(f64::from);
    let max = r.max(g).max(b);
    let delta = max - r.min(g).min(b);
    if delta == 0.0 {
        return c;
    }
    let sector = if r == max {
        (g - b) / delta
    } else if g == max {
        2.0 + (b - r) / delta
    } else {
        4.0 + (r - g) / delta
    };
    let hue = sector + degrees / 60.0;
    // How far each channel sits below the maximum, by its distance on the wheel.
    let channel = |offset: f64| {
        let k = (offset + hue).rem_euclid(6.0);
        (max - delta * k.min(4.0 - k).clamp(0.0, 1.0)).round() as u8
    };
    Rgba::new(channel(5.0), channel(3.0), channel(1.0), c.a)
}

/// Limits every channel to `levels` values (2 to 64).
pub fn posterize(levels: u8) -> impl Fn(Rgba) -> Rgba {
    let levels = i32::from(levels);
    move |c| channels(c, |v| 255 * ((v * levels - 1).max(0) / 255) / (levels - 1))
}

/// Maps `low..=high` to the full range along a gamma curve.
fn level(v: i32, low: i32, high: i32, gamma: f64) -> i32 {
    let position = f64::from(v - low) / f64::from(high - low);
    (255.0 * position.clamp(0.0, 1.0).powf(gamma)).round() as i32
}

/// Brown tones, like an old photograph.
pub fn sepia() -> impl Fn(Rgba) -> Rgba {
    |c| {
        let tone = |gamma| level(intensity(c), 0, 255, gamma) as u8;
        Rgba::new(tone(0.8), tone(1.0), tone(1.2), c.a)
    }
}

/// Stretches every channel of `image` over the full range.
pub fn auto_level(image: &Image) -> impl Fn(Rgba) -> Rgba + use<> {
    let curves =
        [|c: &Rgba| c.r, |c: &Rgba| c.g, |c: &Rgba| c.b].map(|channel| auto_curve(image.pixels().iter().map(channel)));
    // Like Paint.NET: a channel without any range leaves the image alone.
    let valid = curves.iter().all(|(low, high, _)| low < high);
    move |c| {
        if !valid {
            return c;
        }
        let apply = |v: u8, (low, high, gamma): (i32, i32, f64)| level(i32::from(v), low, high, gamma) as u8;
        Rgba::new(apply(c.r, curves[0]), apply(c.g, curves[1]), apply(c.b, curves[2]), c.a)
    }
}

/// The values to map to black and white (skipping 0.5% outliers), and the
/// gamma that brings the mean to the middle.
fn auto_curve(values: impl Iterator<Item = u8>) -> (i32, i32, f64) {
    let mut histogram = [0u64; 256];
    values.for_each(|v| histogram[usize::from(v)] += 1);
    let count = histogram.iter().sum::<u64>() as f64;
    let percentile = |fraction: f64| {
        let mut seen = 0;
        let above = |n: &u64| {
            seen += n;
            seen as f64 > count * fraction
        };
        histogram.iter().position(above).unwrap_or(0) as i32
    };
    let (low, high) = (percentile(0.005), percentile(0.995));
    let sum: u64 = (0..).zip(histogram).map(|(v, n): (u64, u64)| v * n).sum();
    let mean = (sum as f64 / count).round();
    let position = (mean - f64::from(low)) / f64::from(high - low);
    let inside = position > 0.0 && position < 1.0;
    let gamma = if inside { (0.5f64.ln() / position.ln()).clamp(0.1, 10.0) } else { 1.0 };
    (low, high, gamma)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gray(v: u8) -> Rgba {
        Rgba::new(v, v, v, 9)
    }

    const MIXED: Rgba = Rgba::new(100, 150, 200, 9);

    #[test]
    fn brightness_shifts_and_clamps() {
        let f = brightness_contrast(20, 0);
        assert_eq!(f(Rgba::new(10, 100, 250, 9)), Rgba::new(30, 120, 255, 9));
        assert_eq!(brightness_contrast(-20, 0)(Rgba::new(10, 100, 250, 9)), Rgba::new(0, 80, 230, 9));
        assert_eq!(brightness_contrast(0, 0)(MIXED), MIXED);
    }

    #[test]
    fn less_contrast_pulls_brightness_to_the_middle() {
        assert_eq!(brightness_contrast(0, -50)(gray(227)), gray(177));
        assert_eq!(brightness_contrast(0, -50)(gray(27)), gray(77));
        assert_eq!(brightness_contrast(10, -50)(gray(227)), gray(187));
    }

    #[test]
    fn more_contrast_pushes_brightness_from_the_middle() {
        assert_eq!(brightness_contrast(0, 50)(gray(147)), gray(167));
        assert_eq!(brightness_contrast(10, 50)(gray(147)), gray(187));
        // Every channel moves by what the pixel's brightness (140) asks for.
        assert_eq!(brightness_contrast(0, 50)(MIXED), Rgba::new(113, 163, 213, 9));
    }

    #[test]
    fn full_contrast_is_black_or_white() {
        assert_eq!(brightness_contrast(0, 100)(gray(127)), gray(0));
        assert_eq!(brightness_contrast(0, 100)(gray(128)), gray(255));
        assert_eq!(brightness_contrast(1, 100)(gray(127)), gray(255));
    }

    #[test]
    fn hue_turns_the_colour_wheel() {
        let red = Rgba::new(255, 0, 0, 9);
        let turned = [60, 120, 180, -120, -60, 0].map(|h| hue_saturation(h, 100, 0)(red));
        let expected = [(255, 255, 0), (0, 255, 0), (0, 255, 255), (0, 0, 255), (255, 0, 255), (255, 0, 0)];
        assert_eq!(turned, expected.map(|(r, g, b)| Rgba::new(r, g, b, 9)));
        assert_eq!(hue_saturation(120, 100, 0)(MIXED), Rgba::new(200, 100, 150, 9));
    }

    #[test]
    fn neutral_hue_and_saturation_change_nothing() {
        for c in [MIXED, gray(0), gray(77), Rgba::new(13, 1, 2, 3), Rgba::new(3, 250, 9, 255)] {
            assert_eq!(hue_saturation(0, 100, 0)(c), c);
        }
    }

    #[test]
    fn saturation_spreads_channels_around_the_brightness() {
        assert_eq!(hue_saturation(0, 0, 0)(Rgba::new(255, 0, 0, 9)), gray(76));
        assert_eq!(hue_saturation(0, 200, 0)(Rgba::new(110, 100, 100, 9)), Rgba::new(134, 94, 94, 9));
    }

    #[test]
    fn lightness_mixes_in_white_or_black() {
        assert_eq!(hue_saturation(0, 100, 50)(gray(100)), gray(176));
        assert_eq!(hue_saturation(0, 100, -50)(gray(100)), gray(50));
        assert_eq!(hue_saturation(0, 100, -100)(gray(100)), gray(0));
    }

    #[test]
    fn posterize_keeps_evenly_spread_levels() {
        let two = posterize(2);
        assert_eq!([0, 127, 128, 255].map(|v| two(gray(v)).r), [0, 0, 255, 255]);
        let four = posterize(4);
        assert_eq!([63, 64, 127, 128, 191, 192, 255].map(|v| four(gray(v)).r), [0, 85, 85, 170, 170, 255, 255]);
        assert_eq!(four(Rgba::new(0, 64, 255, 9)), Rgba::new(0, 85, 255, 9));
        assert_eq!(posterize(64)(gray(255)), gray(255));
        // A value right on a boundary (255 / 3) belongs to the level below.
        assert_eq!([85, 86].map(|v| posterize(3)(gray(v)).r), [0, 127]);
    }

    #[test]
    fn sepia_warms_the_grey() {
        assert_eq!(sepia()(gray(128)), Rgba::new(147, 128, 112, 9));
        assert_eq!(sepia()(Rgba::new(255, 0, 0, 9)), sepia()(gray(76)));
        assert_eq!((sepia()(gray(0)), sepia()(gray(255))), (gray(0), gray(255)));
    }

    fn image(colors: &[Rgba]) -> Image {
        let bytes: Vec<u8> = colors.iter().flat_map(|c| [c.r, c.g, c.b, c.a]).collect();
        Image::from_rgba8(colors.len() as u32, 1, &bytes).unwrap()
    }

    #[test]
    fn auto_level_uses_the_full_range() {
        let f = auto_level(&image(&[gray(50), gray(100), gray(150)]));
        assert_eq!([20, 50, 100, 150, 200].map(|v| f(gray(v)).r), [0, 0, 128, 255, 255]);
    }

    #[test]
    fn auto_level_moves_the_mean_to_the_middle() {
        // Mean 75 of 50..=150 is a quarter in, so gamma is a half.
        let f = auto_level(&image(&[gray(50), gray(50), gray(50), gray(150)]));
        assert_eq!(f(gray(75)), gray(128));
    }

    #[test]
    fn auto_level_treats_channels_apart() {
        let f = auto_level(&image(&[Rgba::new(0, 50, 100, 9), Rgba::new(255, 150, 200, 9)]));
        assert_eq!(f(Rgba::new(0, 150, 100, 9)), Rgba::new(0, 255, 0, 9));
    }

    #[test]
    fn auto_level_leaves_an_image_without_range_alone() {
        assert_eq!(auto_level(&image(&[MIXED, MIXED]))(MIXED), MIXED);
    }

    #[test]
    fn auto_level_is_linear_when_the_mean_is_at_an_end() {
        for (common, rare) in [(100, 102), (102, 100)] {
            let mut colors = vec![gray(common); 99];
            colors.push(gray(rare));
            assert_eq!(auto_level(&image(&colors))(gray(101)), gray(128));
        }
    }

    #[test]
    fn auto_level_skips_exactly_half_a_percent() {
        let mut colors = vec![gray(0)];
        colors.extend(vec![gray(100); 99]);
        colors.extend(vec![gray(200); 100]);
        assert_eq!(auto_level(&image(&colors))(gray(100)), gray(0));
    }

    #[test]
    fn auto_level_ignores_a_few_outliers() {
        let mut colors = vec![gray(100); 500];
        colors.extend(vec![gray(200); 500]);
        colors.extend([gray(0), gray(255)]);
        let f = auto_level(&image(&colors));
        assert_eq!((f(gray(100)), f(gray(200))), (gray(0), gray(255)));
    }
}
