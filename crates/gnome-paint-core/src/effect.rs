//! Effects: changes in which pixels depend on those around them.
//!
//! After the effects of Paint.NET 3.36, MIT License; see
//! `LICENSES/Paint.NET.txt`. Results are rounded instead of cut off, fully
//! transparent pixels never lend their color to others, and the median is the
//! middle value itself, where Paint.NET takes the one after it.

use std::collections::BTreeMap;

use crate::color::Rgba;
use crate::image::Image;
use crate::raster::Point;

/// Makes an image by calling `band` for groups of rows, on all processors. It
/// gets the number of the first row and the pixels to fill in.
fn in_bands(width: u32, height: u32, band: impl Fn(i32, &mut [Rgba]) + Sync) -> Image {
    let mut image = Image::new(width, height, Rgba::TRANSPARENT);
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let rows = (height as usize).div_ceil(threads);
    std::thread::scope(|scope| {
        for (i, pixels) in image.pixels_mut().chunks_mut(rows * width as usize).enumerate() {
            let band = &band;
            scope.spawn(move || band((i * rows) as i32, pixels));
        }
    });
    image
}

/// Makes an image by calling `row` for every row, on all processors.
fn in_rows(width: u32, height: u32, row: impl Fn(i32, &mut [Rgba]) + Sync) -> Image {
    in_bands(width, height, |first, pixels| {
        (first..).zip(pixels.chunks_mut(width as usize)).for_each(|(y, pixels)| row(y, pixels));
    })
}

/// Sums of colors, for their mean: red, green and blue times the opacity, the
/// opacity, and the number of pixels.
#[derive(Clone, Copy, Default)]
struct Mix([i64; 5]);

impl Mix {
    fn of(c: Rgba) -> Mix {
        let a = i64::from(c.a);
        Mix([i64::from(c.r) * a, i64::from(c.g) * a, i64::from(c.b) * a, a, 1])
    }

    fn add(&mut self, c: Rgba, weight: u64) {
        let c = Mix::of(c);
        self.0.iter_mut().zip(c.0).for_each(|(sum, c)| *sum += c * weight as i64);
    }

    /// Adds `more` and takes off `less`.
    fn change(&mut self, more: &Mix, less: &Mix) {
        for (sum, (more, less)) in self.0.iter_mut().zip(more.0.iter().zip(less.0)) {
            *sum += more - less;
        }
    }

    fn color(&self) -> Rgba {
        let [r, g, b, a, count] = self.0;
        if a == 0 {
            return Rgba::TRANSPARENT;
        }
        let part = |sum: i64, of: i64| ((sum + of / 2) / of) as u8;
        Rgba::new(part(r, a), part(g, a), part(b, a), part(a, count))
    }
}

/// A sum in which the middle one counts `radius + 1` times and those beside it
/// ever less, which can move along without adding everything up again.
#[derive(Clone, Copy, Default)]
struct Triangle {
    sum: Mix,
    /// The plain sum of the middle one and `radius` before it.
    before: Mix,
    /// The plain sum of `radius + 1` after the middle one.
    after: Mix,
}

impl Triangle {
    /// Moves the middle from `at` to the next.
    fn step(&mut self, at: i32, radius: i32, value: impl Fn(i32) -> Mix) {
        let middle = value(at + 1);
        self.sum.change(&self.after, &self.before);
        self.after.change(&value(at + radius + 2), &middle);
        self.before.change(&middle, &value(at - radius));
    }
}

/// Blurs with weights that go down in a straight line, as Paint.NET's does.
pub fn gaussian_blur(src: &Image, radius: u32) -> Image {
    let r = radius as i32;
    in_bands(src.width(), src.height(), |first, pixels| {
        // For each column, the sum around the current row.
        let mut columns = vec![Triangle::default(); src.width() as usize];
        let next_row = |columns: &mut Vec<Triangle>, y: i32| {
            for (x, column) in (0..).zip(columns) {
                let near = |y: i32| src.get(x, y).filter(|_| y >= first - r).map_or(Mix::default(), Mix::of);
                column.step(y, r, near);
            }
        };
        // Starts where nothing is near yet.
        (first - 2 * r - 2..first - 1).for_each(|y| next_row(&mut columns, y));
        for (y, row) in (first - 1..).zip(pixels.chunks_mut(src.width() as usize)) {
            next_row(&mut columns, y);
            let value = |x: i32| usize::try_from(x).ok().and_then(|x| columns.get(x)).map_or(Mix::default(), |c| c.sum);
            let mut across = Triangle::default();
            (-r - 2..-1).for_each(|x| across.step(x, r, value));
            for (x, pixel) in (-1..).zip(row) {
                across.step(x, r, value);
                *pixel = across.sum.color();
            }
        }
    })
}

/// Blurs along a line of `distance` pixels: from each pixel back against the
/// direction of `angle`, in degrees, or half to each side if `centered`.
pub fn motion_blur(src: &Image, angle: f64, distance: u32, centered: bool) -> Image {
    let length = f64::from(distance);
    let (sin, cos) = angle.to_radians().sin_cos();
    let start = if centered { length / 2.0 } else { 0.0 };
    let last = (1 + distance) * 3 / 2 - 1;
    // Each point on the line is made of the four pixels around it. That is
    // the same for every pixel, so points that share one are put together.
    let mut line: BTreeMap<Point, u64> = BTreeMap::new();
    for i in 0..=last {
        let along = start - length * f64::from(i) / f64::from(last);
        let (x, y) = (cos * along, -sin * along);
        for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let (px, py) = (x.floor() + dx, y.floor() + dy);
            let weight = (256.0 * (1.0 - (px - x).abs()) * (1.0 - (py - y).abs())).round();
            *line.entry((px as i32, py as i32)).or_default() += weight as u64;
        }
    }
    in_rows(src.width(), src.height(), |y, row| {
        for (x, pixel) in (0..).zip(row) {
            let mut mix = Mix::default();
            for ((dx, dy), weight) in &line {
                if let Some(c) = src.get(x + dx, y + dy) {
                    mix.add(c, *weight);
                }
            }
            *pixel = mix.color();
        }
    })
}

/// Makes each pixel the mean of those found by turning and scaling its place
/// around a center. That is `offset` from the middle, 1 being the right or
/// bottom edge. A turn and scale is a complex number.
fn swirl(src: &Image, offset: (f64, f64), turns: &[(f64, f64)]) -> Image {
    let center = |size: u32, offset: f64| f64::from(size - 1) / 2.0 * (1.0 + offset);
    let (cx, cy) = (center(src.width(), offset.0), center(src.height(), offset.1));
    in_rows(src.width(), src.height(), |y, row| {
        for (x, pixel) in (0..).zip(row) {
            let (dx, dy) = (f64::from(x) - cx, f64::from(y) - cy);
            let mut mix = Mix::default();
            for (re, im) in turns {
                let place = (cx + dx * re - dy * im, cy + dx * im + dy * re);
                if let Some(c) = src.get(place.0.round() as i32, place.1.round() as i32) {
                    mix.add(c, 1);
                }
            }
            *pixel = mix.color();
        }
    })
}

/// Blurs away from a center; `amount` is from 0 to 100.
pub fn zoom_blur(src: &Image, amount: u32, offset: (f64, f64)) -> Image {
    let step = 1.0 - f64::from(amount) / 16384.0;
    let turns: Vec<_> = (0..=64).map(|i| (step.powi(i), 0.0)).collect();
    swirl(src, offset, &turns)
}

/// Blurs around a center, `angle` degrees to both sides; `quality` is from 1
/// to 5.
pub fn radial_blur(src: &Image, angle: f64, quality: u32, offset: (f64, f64)) -> Image {
    let squared = (quality * quality) as i32;
    let steps = squared * (30 + squared);
    let turn = |i: i32| (angle.to_radians() * f64::from(i) / f64::from(steps)).sin_cos();
    let turns: Vec<_> = (-steps..=steps).map(turn).map(|(sin, cos)| (cos, sin)).collect();
    swirl(src, offset, &turns)
}

/// How far a disc reaches to both sides, `v` rows from its middle.
fn disc_reach(radius: u32, v: i32) -> i32 {
    let radius = radius as i32;
    (radius * (radius + 1) - v * v).isqrt()
}

/// Something that keeps track of the pixels in a disc.
trait Tally: Default {
    fn add(&mut self, c: Rgba);
    fn remove(&mut self, c: Rgba);
}

/// Makes each pixel from itself and what is in the disc around it.
fn in_discs<T: Tally>(src: &Image, radius: u32, color: impl Fn(Rgba, &T) -> Rgba + Sync) -> Image {
    let r = radius as i32;
    let reaches: Vec<_> = (-r..=r).map(|v| disc_reach(radius, v)).collect();
    in_rows(src.width(), src.height(), |y, row| {
        let mut tally = T::default();
        let pixels =
            |x: i32, side: i32| (y - r..).zip(&reaches).filter_map(move |(y, reach)| src.get(x + side * reach, y));
        // The disc comes in from the left.
        for x in -r..0 {
            pixels(x, 1).for_each(|c| tally.add(c));
        }
        for (x, pixel) in (0..).zip(row) {
            pixels(x, 1).for_each(|c| tally.add(c));
            if let Some(c) = src.get(x, y) {
                *pixel = color(c, &tally);
            }
            pixels(x, -1).for_each(|c| tally.remove(c));
        }
    })
}

impl Tally for Mix {
    fn add(&mut self, c: Rgba) {
        self.change(&Mix::of(c), &Mix::default());
    }

    fn remove(&mut self, c: Rgba) {
        self.change(&Mix::default(), &Mix::of(c));
    }
}

/// Blurs as a lens that is out of focus does.
pub fn unfocus(src: &Image, radius: u32) -> Image {
    in_discs(src, radius, |_, mix: &Mix| mix.color())
}

/// How often each value occurs.
struct Histogram {
    counts: [u32; 256],
    total: u32,
}

impl Default for Histogram {
    fn default() -> Histogram {
        Histogram { counts: [0; 256], total: 0 }
    }
}

impl Histogram {
    fn add(&mut self, v: u8) {
        self.counts[usize::from(v)] += 1;
        self.total += 1;
    }

    fn remove(&mut self, v: u8) {
        self.counts[usize::from(v)] -= 1;
        self.total -= 1;
    }

    /// The lowest value that `percent` of all do not go above.
    fn percentile(&self, percent: u32) -> u8 {
        let wanted = (self.total * percent / 100).max(1);
        let mut seen = 0;
        let enough = |n: &u32| {
            seen += n;
            seen >= wanted
        };
        self.counts.iter().position(enough).unwrap_or(0) as u8
    }
}

/// Histograms of red, green, blue and opacity. The first three leave out what
/// is fully transparent.
#[derive(Default)]
struct Histograms([Histogram; 4]);

impl Histograms {
    fn percentile(&self, percent: u32) -> Rgba {
        let [r, g, b, a] = self.0.each_ref().map(|h| h.percentile(percent));
        Rgba::new(r, g, b, a)
    }
}

impl Tally for Histograms {
    fn add(&mut self, c: Rgba) {
        let [r, g, b, a] = &mut self.0;
        a.add(c.a);
        if c.a > 0 {
            r.add(c.r);
            g.add(c.g);
            b.add(c.b);
        }
    }

    fn remove(&mut self, c: Rgba) {
        let [r, g, b, a] = &mut self.0;
        a.remove(c.a);
        if c.a > 0 {
            r.remove(c.r);
            g.remove(c.g);
            b.remove(c.b);
        }
    }
}

/// Takes away specks: each channel becomes the value that `percent` of those
/// nearby do not go above, 50 being the median.
pub fn median(src: &Image, radius: u32, percent: u32) -> Image {
    in_discs(src, radius, |_, h: &Histograms| h.percentile(percent))
}

/// Moves each pixel away from the median of those nearby.
pub fn sharpen(src: &Image, amount: u32) -> Image {
    in_discs(src, amount, |c, h: &Histograms| {
        let median = h.percentile(50);
        let away = |c: u8, m: u8| (f64::from(c) + (f64::from(c) - f64::from(m)) / 2.0).round() as u8;
        Rgba::new(away(c.r, median.r), away(c.g, median.g), away(c.b, median.b), away(c.a, median.a))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image full of noise, a quarter of it transparent.
    fn noise(width: u32, height: u32) -> Image {
        let mut seed = 1u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) as u8
        };
        let pixels = (0..width * height).map(|_| {
            let a = next();
            if a < 64 { Rgba::TRANSPARENT } else { Rgba::new(next(), next(), next(), a) }
        });
        Image::from_pixels(width, height, pixels.collect())
    }

    /// A white pixel on black.
    fn spark(width: u32, height: u32, at: (i32, i32)) -> Image {
        let mut image = Image::new(width, height, Rgba::BLACK);
        image.set(at.0, at.1, Rgba::WHITE);
        image
    }

    fn reds(image: &Image) -> Vec<u8> {
        image.pixels().iter().map(|c| c.r).collect()
    }

    /// The color at each pixel worked out from everything near it, slowly.
    fn slowly(src: &Image, reach: i32, f: impl Fn(Rgba, &[(Rgba, i32, i32)]) -> Rgba) -> Image {
        let (w, h) = (src.width() as i32, src.height() as i32);
        let pixels = (0..w * h).map(|i| {
            let (x, y) = (i % w, i / w);
            let near: Vec<_> = (-reach..=reach)
                .flat_map(|v| (-reach..=reach).map(move |u| (u, v)))
                .filter_map(|(u, v)| Some((src.get(x + u, y + v)?, u, v)))
                .collect();
            f(src.get(x, y).unwrap(), &near)
        });
        Image::from_pixels(src.width(), src.height(), pixels.collect())
    }

    fn mean(colors: impl Iterator<Item = (Rgba, u64)>) -> Rgba {
        let mut mix = Mix::default();
        colors.for_each(|(c, weight)| mix.add(c, weight));
        mix.color()
    }

    #[test]
    fn mixing_weighs_colors_by_their_opacity() {
        let (red, blue) = (Rgba::new(255, 0, 0, 200), Rgba::new(0, 0, 255, 100));
        assert_eq!(mean([(red, 1), (blue, 1)].into_iter()), Rgba::new(170, 0, 85, 150));
        assert_eq!(mean([(red, 1), (blue, 2)].into_iter()), Rgba::new(128, 0, 128, 133));
        assert_eq!(mean([(red, 1), (Rgba::TRANSPARENT, 1)].into_iter()), Rgba::new(255, 0, 0, 100));
        assert_eq!(mean([(Rgba::new(9, 9, 9, 0), 3)].into_iter()), Rgba::TRANSPARENT);
        assert_eq!(mean([].into_iter()), Rgba::TRANSPARENT);
    }

    #[test]
    fn mixes_are_sums() {
        let mut mix = Mix::default();
        mix.add(Rgba::new(1, 2, 3, 10), 2);
        assert_eq!(mix.0, [20, 40, 60, 20, 2]);
        mix.change(&Mix([5, 5, 5, 5, 5]), &Mix([1, 2, 3, 4, 6]));
        assert_eq!(mix.0, [24, 43, 62, 21, 1]);
    }

    #[test]
    fn an_even_picture_stays_as_it_is() {
        let image = Image::new(9, 50, Rgba::new(200, 100, 3, 90));
        let all = [
            gaussian_blur(&image, 3),
            motion_blur(&image, 25.0, 10, true),
            zoom_blur(&image, 10, (0.5, 0.0)),
            radial_blur(&image, 20.0, 1, (0.0, 0.0)),
            unfocus(&image, 4),
            median(&image, 3, 50),
            sharpen(&image, 2),
        ];
        for (i, result) in all.iter().enumerate() {
            assert!(*result == image, "effect {i}");
        }
    }

    #[test]
    fn gaussian_blur_spreads_a_pixel() {
        let blurred = gaussian_blur(&spark(5, 5, (2, 2)), 1);
        assert_eq!(reds(&blurred)[5..20], [0, 16, 32, 16, 0, 0, 32, 64, 32, 0, 0, 16, 32, 16, 0]);
        let image = noise(5, 5);
        assert!(gaussian_blur(&image, 0) == image);
    }

    #[test]
    fn gaussian_blur_everywhere() {
        // Also with a reach beyond the picture, and with more rows than threads.
        for (w, h, radius) in [(31, 300, 2), (20, 90, 7), (4, 5, 9), (1, 40, 3), (40, 1, 3)] {
            let src = noise(w, h);
            let weight = |d: i32| (radius + 1 - d.abs()) as u64;
            let expected =
                slowly(&src, radius, |_, near| mean(near.iter().map(|(c, u, v)| (*c, weight(*u) * weight(*v)))));
            assert!(gaussian_blur(&src, radius as u32) == expected, "{w}x{h}, {radius}");
        }
    }

    #[test]
    fn discs_are_round() {
        let reach = |r| (0..=r as i32).map(|v| disc_reach(r, v)).collect::<Vec<_>>();
        assert_eq!(reach(1), [1, 1]);
        assert_eq!(reach(2), [2, 2, 1]);
        assert_eq!(reach(4), [4, 4, 4, 3, 2]);
        assert_eq!(disc_reach(4, -4), 2);
    }

    /// What is in the disc.
    fn disc(near: &[(Rgba, i32, i32)], r: u32) -> Vec<Rgba> {
        near.iter().filter(|(_, u, v)| u.abs() <= disc_reach(r, *v)).map(|(c, ..)| *c).collect()
    }

    #[test]
    fn unfocus_everywhere() {
        for (w, h, r) in [(31, 200, 1), (20, 70, 5), (4, 5, 9)] {
            let src = noise(w, h);
            let expected = slowly(&src, r as i32, |_, near| mean(disc(near, r).into_iter().map(|c| (c, 1))));
            assert!(unfocus(&src, r) == expected, "{w}x{h}, {r}");
        }
    }

    /// The value with `percent` of the others below it.
    fn ranked(mut values: Vec<u8>, percent: usize) -> u8 {
        values.sort_unstable();
        values.get((values.len() * percent / 100).max(1) - 1).copied().unwrap_or(0)
    }

    fn slow_median(colors: &[Rgba], percent: usize) -> Rgba {
        let channel = |f: fn(&Rgba) -> u8| ranked(colors.iter().filter(|c| c.a > 0).map(f).collect(), percent);
        let a = ranked(colors.iter().map(|c| c.a).collect(), percent);
        Rgba::new(channel(|c| c.r), channel(|c| c.g), channel(|c| c.b), a)
    }

    #[test]
    fn median_everywhere() {
        for (w, h, r, percent) in [(31, 200, 1, 50), (20, 70, 5, 0), (20, 70, 5, 100), (4, 5, 9, 20)] {
            let src = noise(w, h);
            let expected = slowly(&src, r as i32, |_, near| slow_median(&disc(near, r), percent));
            assert!(median(&src, r, percent as u32) == expected, "{w}x{h}, {r}, {percent}");
        }
    }

    #[test]
    fn median_removes_specks() {
        assert_eq!(reds(&median(&spark(5, 5, (2, 2)), 1, 50)), [0; 25]);
    }

    #[test]
    fn sharpen_moves_away_from_the_median() {
        let src = noise(20, 70);
        let expected = slowly(&src, 2, |c, near| {
            let m = slow_median(&disc(near, 2), 50);
            let away = |c: u8, m: u8| (f64::from(c) * 1.5 - f64::from(m) * 0.5).clamp(0.0, 255.0).round() as u8;
            Rgba::new(away(c.r, m.r), away(c.g, m.g), away(c.b, m.b), away(c.a, m.a))
        });
        assert!(sharpen(&src, 2) == expected);
    }

    #[test]
    fn motion_blur_smears_along_its_angle() {
        let row = |angle, centered| reds(&motion_blur(&spark(7, 1, (3, 0)), angle, 2, centered));
        assert_eq!(row(0.0, false), [0, 0, 0, 85, 85, 85, 0]);
        assert_eq!(row(180.0, false), [0, 85, 85, 85, 0, 0, 0]);
        assert_eq!(row(0.0, true), [0, 0, 85, 85, 85, 0, 0]);
        // Seven points on four pixels, of which the middle gets the most.
        let long = motion_blur(&spark(13, 1, (6, 0)), 0.0, 4, false);
        assert_eq!(reds(&long), [0, 0, 0, 0, 0, 0, 49, 49, 61, 49, 49, 0, 0]);
        let up = motion_blur(&spark(1, 7, (0, 3)), 90.0, 2, false);
        assert_eq!(reds(&up), [0, 85, 85, 85, 0, 0, 0]);
    }

    #[test]
    fn motion_blur_between_pixels() {
        // Its three points are 0, 0.35 and 0.71 pixels away, both ways.
        let blurred = motion_blur(&spark(3, 3, (1, 1)), 45.0, 1, false);
        let at = |x, y| blurred.get(x, y).unwrap().r;
        assert!((125..=130).contains(&at(1, 1)) && (51..=55).contains(&at(2, 0)));
        assert_eq!((at(0, 2), at(0, 1), at(1, 2)), (0, 0, 0), "it goes up and to the right");
    }

    #[test]
    fn zoom_blur_goes_outward() {
        let src = spark(41, 1, (30, 0));
        let row = reds(&zoom_blur(&src, 100, (0.0, 0.0)));
        // 9 of its 65 samples are at most half a pixel away.
        assert_eq!(row[30], 35);
        assert!(row[31..=34].iter().all(|r| *r > 0));
        assert!(row[..30].iter().chain(&row[36..]).all(|r| *r == 0), "{row:?}");
        // From the right end it goes the other way.
        let row = reds(&zoom_blur(&src, 100, (1.0, 0.0)));
        assert_eq!((row[30], row[29] > 0, row[31]), (35, true, 0));
        assert!(zoom_blur(&noise(5, 9), 0, (0.0, 0.0)) == noise(5, 9));
        // And the same downwards.
        let column = reds(&zoom_blur(&spark(1, 41, (0, 30)), 100, (0.0, 1.0)));
        assert_eq!(column, row);
    }

    #[test]
    fn radial_blur_turns_around_the_middle() {
        let src = spark(9, 9, (8, 4));
        let blurred = radial_blur(&src, 90.0, 1, (0.0, 0.0));
        let at = |x, y| blurred.get(x, y).unwrap().r;
        // 5 of its 63 samples are in the same pixel.
        assert_eq!(at(8, 4), 20);
        assert!(at(4, 0) > 0 && at(4, 0) == at(4, 8));
        assert_eq!((at(0, 4), at(4, 4), at(6, 4)), (0, 0, 0));
        assert!(at(7, 1) > 0 && at(7, 1) == at(7, 7) && at(1, 1) == 0);
        assert!(radial_blur(&noise(5, 9), 0.0, 2, (0.0, 0.0)) == noise(5, 9));
        // Better quality takes more samples: 9 × 39 both ways, 57 in the pixel.
        let fine = radial_blur(&src, 90.0, 3, (0.0, 0.0)).get(8, 4).unwrap().r;
        assert_eq!(fine, 21);
    }
}
