//! Scaling images.
//!
//! The methods give the same results as those of Paint.NET 3.36 (`Surface`),
//! MIT License; see `LICENSES/Paint.NET.txt`.

use crate::color::Rgba;
use crate::image::Image;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resampling {
    /// Averages when shrinking, bicubic otherwise ("super sampling").
    Best,
    Bicubic,
    Bilinear,
    Nearest,
}

impl Resampling {
    pub const ALL: [Resampling; 4] = [Resampling::Best, Resampling::Bicubic, Resampling::Bilinear, Resampling::Nearest];

    /// The method to really use, where `Best` stands for averaging: not every
    /// method can handle one pixel wide or high images.
    fn suited(self, from: (u32, u32), to: (u32, u32)) -> Resampling {
        let thin = |size: (u32, u32)| size.0 < 2 || size.1 < 2;
        match self {
            Resampling::Nearest => Resampling::Nearest,
            Resampling::Bilinear if !thin(to) => Resampling::Bilinear,
            Resampling::Bicubic if !thin(from) && !thin(to) => Resampling::Bicubic,
            _ if from.0 > to.0 && from.1 > to.1 => Resampling::Best,
            _ if thin(from) || thin(to) => Resampling::Nearest,
            _ => Resampling::Bicubic,
        }
    }

    /// For each of `to` pixels in a row, which of the `from` pixels it is made
    /// of and how much of each. The weights of a pixel add up to 1.
    fn weights(self, from: u32, to: u32) -> Vec<Vec<(usize, f64)>> {
        let last = i64::from(from) - 1;
        let pixel = |i: u32| {
            let scaled = |i: u32| f64::from(i) * f64::from(from) / f64::from(to);
            // For interpolation, the first and last pixels stay in place.
            let center = || f64::from(i) * last as f64 / (f64::from(to) - 1.0);
            let near = |at: f64, reach: i64, weight: fn(f64) -> f64| {
                let first = at.floor() as i64;
                (first + 1 - reach..=first + reach)
                    .filter(|s| (0..=last).contains(s))
                    .map(|s| (s as usize, weight((s as f64 - at).abs())))
                    .collect()
            };
            let mut weights: Vec<(usize, f64)> = match self {
                Resampling::Nearest => vec![((u64::from(i) * u64::from(from) / u64::from(to)) as usize, 1.0)],
                Resampling::Best => {
                    let (start, end) = (scaled(i), scaled(i + 1));
                    (start.floor() as u32..(end.ceil() as u32).min(from))
                        .map(|s| (s as usize, end.min(f64::from(s) + 1.0) - start.max(f64::from(s))))
                        .collect()
                }
                Resampling::Bilinear => near(center(), 1, |d| 1.0 - d),
                Resampling::Bicubic => near(center(), 2, b_spline),
            };
            let total: f64 = weights.iter().map(|(_, w)| w).sum();
            weights.iter_mut().for_each(|(_, w)| *w /= total);
            weights
        };
        (0..to).map(pixel).collect()
    }
}

/// Six times the cubic B-spline at distance `d`, 0 to 2, from its middle.
fn b_spline(d: f64) -> f64 {
    let cube = |x: f64| x.max(0.0).powi(3);
    cube(2.0 - d) - 4.0 * cube(1.0 - d)
}

/// `image` scaled to `width` × `height`.
pub fn resized(image: &Image, width: u32, height: u32, method: Resampling) -> Image {
    let (from, to) = ((image.width(), image.height()), (width, height));
    if from == to {
        return image.clone();
    }
    let method = method.suited(from, to);
    let (columns, rows) = (method.weights(from.0, to.0), method.weights(from.1, to.1));
    // Sums of red, green and blue times alpha, and of alpha: transparent
    // pixels must not add their color.
    let add = |sum: &mut [f64; 4], part: [f64; 4], weight: f64| {
        sum.iter_mut().zip(part).for_each(|(s, p)| *s = p.mul_add(weight, *s));
    };
    let mut pixels = Vec::with_capacity(width as usize * height as usize);
    for row in &rows {
        let mut line = vec![[0.0; 4]; from.0 as usize];
        for (y, weight) in row {
            let source = &image.pixels()[y * from.0 as usize..][..from.0 as usize];
            for (sum, p) in line.iter_mut().zip(source) {
                let a = f64::from(p.a);
                add(sum, [f64::from(p.r) * a, f64::from(p.g) * a, f64::from(p.b) * a, a], *weight);
            }
        }
        for column in &columns {
            let mut sum = [0.0; 4];
            column.iter().for_each(|(x, weight)| add(&mut sum, line[*x], *weight));
            let [r, g, b, a] = sum;
            let color = |c: f64| (c / a).round() as u8;
            pixels.push(if a == 0.0 {
                Rgba::TRANSPARENT
            } else {
                Rgba::new(color(r), color(g), color(b), a.round() as u8)
            });
        }
    }
    Image::from_pixels(width, height, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gray rows, every row the same.
    fn rows(values: &[u8], height: u32) -> Image {
        let mut image = Image::new(values.len() as u32, height, Rgba::WHITE);
        for y in 0..height as i32 {
            for (x, v) in (0..).zip(values) {
                image.set(x, y, Rgba::new(*v, *v, *v, 255));
            }
        }
        image
    }

    /// The first row, after checking that all rows are the same.
    fn first_row(image: &Image) -> Vec<u8> {
        let all: Vec<u8> = image.pixels().iter().map(|p| p.r).collect();
        let row = all[..image.width() as usize].to_vec();
        assert_eq!(all, row.repeat(image.height() as usize));
        assert!(image.pixels().iter().all(|p| p.a == 255 && p.r == p.g && p.g == p.b));
        row
    }

    fn turned(image: &Image) -> Image {
        let mut image = image.clone();
        image.rotate_clockwise();
        image
    }

    #[test]
    fn nearest_repeats_or_drops_pixels() {
        let big = resized(&rows(&[10, 20], 1), 5, 3, Resampling::Nearest);
        assert_eq!((big.width(), big.height()), (5, 3));
        assert_eq!(first_row(&big), [10, 10, 10, 20, 20]);
        assert_eq!(first_row(&resized(&rows(&[1, 2, 3, 4], 4), 2, 2, Resampling::Nearest)), [1, 3]);
    }

    #[test]
    fn best_averages_the_covered_area_when_shrinking() {
        let small = resized(&rows(&[0, 90, 180], 2), 2, 1, Resampling::Best);
        assert_eq!(first_row(&small), [30, 150]);
        // The other way up gives the same.
        let small = resized(&turned(&rows(&[0, 90, 180], 2)), 1, 2, Resampling::Best);
        assert_eq!(first_row(&turned(&turned(&turned(&small)))), [30, 150]);
    }

    #[test]
    fn transparent_pixels_give_no_color() {
        let mut image = Image::new(4, 2, Rgba::TRANSPARENT);
        image.set(0, 0, Rgba::new(200, 100, 50, 255));
        image.set(0, 1, Rgba::new(200, 100, 50, 255));
        let small = resized(&image, 2, 1, Resampling::Best);
        assert_eq!(small.pixels(), [Rgba::new(200, 100, 50, 128), Rgba::TRANSPARENT]);
    }

    #[test]
    fn bilinear_goes_straight_between_pixels() {
        let big = resized(&rows(&[0, 100, 200], 2), 5, 3, Resampling::Bilinear);
        assert_eq!(first_row(&big), [0, 50, 100, 150, 200]);
        assert_eq!(first_row(&resized(&rows(&[7], 1), 3, 2, Resampling::Bilinear)), [7, 7, 7]);
    }

    #[test]
    fn bicubic_is_smooth_up_to_the_edges() {
        let big = resized(&rows(&[0, 40, 80, 120, 160], 4), 9, 7, Resampling::Bicubic);
        assert_eq!(first_row(&big), [8, 21, 40, 60, 80, 100, 120, 139, 152]);
    }

    #[test]
    fn best_falls_back_like_paint_net() {
        let image = rows(&[0, 90, 180, 30], 4);
        let same = |image: &Image, size: (u32, u32), a, b| {
            assert_eq!(resized(image, size.0, size.1, a), resized(image, size.0, size.1, b), "{a:?} {size:?}");
        };
        // Not smaller in both directions: bicubic.
        for size in [(8, 8), (2, 8), (8, 2), (2, 4), (4, 2)] {
            same(&image, size, Resampling::Best, Resampling::Bicubic);
        }
        // One pixel wide or high: nothing to interpolate.
        let nearest = Resampling::Nearest;
        let (flat, thin) = (rows(&[0, 90, 180, 30], 1), turned(&rows(&[0, 90, 180, 30], 1)));
        for method in [Resampling::Best, Resampling::Bicubic] {
            same(&flat, (2, 3), method, nearest);
            same(&thin, (3, 2), method, nearest);
            same(&image, (1, 8), method, nearest);
            same(&image, (8, 1), method, nearest);
        }
        // Or still an average, when it gets smaller.
        for method in [Resampling::Bicubic, Resampling::Bilinear] {
            same(&image, (1, 1), method, Resampling::Best);
            same(&image, (1, 2), method, Resampling::Best);
            same(&image, (2, 1), method, Resampling::Best);
        }
        assert_eq!(first_row(&resized(&image, 1, 1, Resampling::Best)), [75]);
    }

    #[test]
    fn bicubic_handles_two_pixels_and_shrinking() {
        let image = rows(&[0, 90, 180, 30], 4);
        for size in [(2, 8), (8, 2), (2, 2)] {
            for other in [Resampling::Nearest, Resampling::Best] {
                let bicubic = resized(&image, size.0, size.1, Resampling::Bicubic);
                // Best is bicubic too, unless both sides shrink.
                let same = other == Resampling::Best && size != (2, 2);
                assert_eq!(bicubic == resized(&image, size.0, size.1, other), same, "{other:?} {size:?}");
            }
        }
        assert_eq!(first_row(&resized(&rows(&[0, 240], 2), 3, 3, Resampling::Bicubic)), [48, 120, 192]);
    }

    #[test]
    fn the_same_size_is_a_copy() {
        let image = rows(&[0, 255, 0], 3);
        for method in Resampling::ALL {
            assert_eq!(resized(&image, 3, 3, method), image, "{method:?}");
        }
    }
}
