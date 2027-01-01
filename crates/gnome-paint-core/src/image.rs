//! A rectangle of pixels.

use crate::color::Rgba;
use crate::selection::Selection;

/// Cairo cannot draw anything wider or higher.
pub const MAX_SIDE: u32 = 32767;
/// Every layer and undo step takes four bytes for each.
const MAX_PIXELS: u64 = 100_000_000;

/// Whether someone may ask for a picture of this size.
pub fn is_size_allowed(width: u32, height: u32) -> bool {
    let sides = 1..=MAX_SIDE;
    sides.contains(&width) && sides.contains(&height) && u64::from(width) * u64::from(height) <= MAX_PIXELS
}

/// `side`, when a side of `from` pixels beside it becomes `to`.
pub fn proportional(side: u32, from: u32, to: u32) -> u32 {
    ((f64::from(side) * f64::from(to) / f64::from(from)).round() as u32).max(1)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    width: u32,
    height: u32,
    pixels: Vec<Rgba>,
}

impl Image {
    /// An image filled with one colour. Sizes are at least 1×1.
    pub fn new(width: u32, height: u32, fill: Rgba) -> Image {
        let (width, height) = (width.max(1), height.max(1));
        Image { width, height, pixels: vec![fill; width as usize * height as usize] }
    }

    /// From `width` × `height` pixels, row by row.
    pub(crate) fn from_pixels(width: u32, height: u32, pixels: Vec<Rgba>) -> Image {
        debug_assert_eq!(pixels.len(), width as usize * height as usize);
        Image { width, height, pixels }
    }

    /// From tightly packed RGBA bytes; `None` if the length does not match.
    pub fn from_rgba8(width: u32, height: u32, bytes: &[u8]) -> Option<Image> {
        if width == 0 || height == 0 || bytes.len() != width as usize * height as usize * 4 {
            return None;
        }
        let pixels = bytes.as_chunks::<4>().0.iter().map(|&[r, g, b, a]| Rgba::new(r, g, b, a)).collect();
        Some(Image { width, height, pixels })
    }

    pub fn to_rgba8(&self) -> Vec<u8> {
        self.pixels.iter().flat_map(|p| [p.r, p.g, p.b, p.a]).collect()
    }

    /// The pixels in Cairo's ARGB32 format, rows of `4 * width` bytes.
    pub fn to_cairo_argb(&self) -> Vec<u8> {
        self.pixels.iter().flat_map(|p| p.premultiplied_argb().to_ne_bytes()).collect()
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixels(&self) -> &[Rgba] {
        &self.pixels
    }

    pub(crate) fn pixels_mut(&mut self) -> &mut [Rgba] {
        &mut self.pixels
    }

    /// The position of (x, y) in `pixels`, if it lies inside the image.
    pub fn index(&self, x: i32, y: i32) -> Option<usize> {
        let (x, y) = (u32::try_from(x).ok()?, u32::try_from(y).ok()?);
        (x < self.width && y < self.height).then(|| (y * self.width + x) as usize)
    }

    pub fn get(&self, x: i32, y: i32) -> Option<Rgba> {
        self.index(x, y).map(|i| self.pixels[i])
    }

    /// Sets a pixel; points outside the image are ignored.
    pub fn set(&mut self, x: i32, y: i32, color: Rgba) {
        if let Some(i) = self.index(x, y) {
            self.pixels[i] = color;
        }
    }

    pub fn map(&mut self, f: impl Fn(Rgba) -> Rgba) {
        for p in &mut self.pixels {
            *p = f(*p);
        }
    }

    /// Makes the pixels transparent for which the mask, of the same size, says
    /// `selected`.
    pub(crate) fn clear(&mut self, mask: &Selection, selected: bool) {
        for (pixel, m) in self.pixels.iter_mut().zip(mask.mask()) {
            if *m == selected {
                *pixel = Rgba::TRANSPARENT;
            }
        }
    }

    /// A copy of the box with its left top corner at (x, y), which must lie
    /// inside the image.
    pub fn crop(&self, x: u32, y: u32, width: u32, height: u32) -> Image {
        let row = |y: u32| &self.pixels[(y * self.width + x) as usize..][..width as usize];
        Image { width, height, pixels: (y..y + height).flat_map(row).copied().collect() }
    }

    /// A copy that fits in `max_width` × `max_height`, never enlarged.
    pub fn thumbnail(&self, max_width: u32, max_height: u32) -> Image {
        let scale =
            (f64::from(max_width) / f64::from(self.width)).min(f64::from(max_height) / f64::from(self.height)).min(1.0);
        let size = |n: u32| ((f64::from(n) * scale).round() as u32).max(1);
        let mut small = Image::new(size(self.width), size(self.height), Rgba::TRANSPARENT);
        for y in 0..small.height {
            for x in 0..small.width {
                let from = (x * self.width / small.width, y * self.height / small.height);
                if let Some(color) = self.get(from.0 as i32, from.1 as i32) {
                    small.set(x as i32, y as i32, color);
                }
            }
        }
        small
    }

    pub fn flip_horizontal(&mut self) {
        for row in self.pixels.chunks_exact_mut(self.width as usize) {
            row.reverse();
        }
    }

    pub fn flip_vertical(&mut self) {
        let rows: Vec<&[Rgba]> = self.pixels.chunks_exact(self.width as usize).rev().collect();
        self.pixels = rows.concat();
    }

    /// Rotates a quarter turn clockwise.
    pub fn rotate_clockwise(&mut self) {
        self.transpose();
        self.flip_horizontal();
    }

    /// Rotates a quarter turn counter-clockwise.
    pub fn rotate_counter_clockwise(&mut self) {
        self.transpose();
        self.flip_vertical();
    }

    pub fn rotate_180(&mut self) {
        self.pixels.reverse();
    }

    fn transpose(&mut self) {
        let (w, h) = (self.width as usize, self.height as usize);
        self.pixels = (0..w * h).map(|i| self.pixels[(i % h) * w + i / h]).collect();
        (self.width, self.height) = (self.height, self.width);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(n: u8) -> Rgba {
        Rgba::new(n, 0, 0, 255)
    }

    /// 3×2: 1 2 3 / 4 5 6
    fn sample() -> Image {
        let mut img = Image::new(3, 2, Rgba::TRANSPARENT);
        for (i, n) in (1..=6).enumerate() {
            img.set(i as i32 % 3, i as i32 / 3, px(n));
        }
        img
    }

    fn reds(img: &Image) -> Vec<u8> {
        img.pixels().iter().map(|p| p.r).collect()
    }

    #[test]
    fn new_fills_and_has_at_least_one_pixel() {
        let img = Image::new(2, 3, Rgba::WHITE);
        assert_eq!((img.width(), img.height()), (2, 3));
        assert!(img.pixels().iter().all(|p| *p == Rgba::WHITE));
        assert_eq!(img.pixels().len(), 6);
        let tiny = Image::new(0, 0, Rgba::WHITE);
        assert_eq!((tiny.width(), tiny.height()), (1, 1));
    }

    #[test]
    fn get_and_set_ignore_points_outside() {
        let mut img = sample();
        assert_eq!(img.get(2, 1), Some(px(6)));
        assert_eq!(img.get(3, 0), None);
        assert_eq!(img.get(0, 2), None);
        assert_eq!(img.get(-1, 0), None);
        assert_eq!(img.get(0, -1), None);
        let before = img.clone();
        img.set(3, 0, Rgba::WHITE);
        img.set(-1, -1, Rgba::WHITE);
        assert_eq!(img, before);
        assert_eq!(img.index(1, 1), Some(4));
    }

    #[test]
    fn rgba8_round_trip() {
        let img = sample();
        let bytes = img.to_rgba8();
        assert_eq!(&bytes[..8], &[1, 0, 0, 255, 2, 0, 0, 255]);
        assert_eq!(Image::from_rgba8(3, 2, &bytes), Some(img));
        assert_eq!(Image::from_rgba8(3, 1, &bytes), None);
        assert_eq!(Image::from_rgba8(0, 2, &[]), None);
        assert_eq!(Image::from_rgba8(2, 0, &[]), None);
    }

    #[test]
    fn cairo_argb_is_native_endian_premultiplied() {
        let img = Image::new(1, 1, Rgba::new(255, 0, 0, 128));
        assert_eq!(img.to_cairo_argb(), 0x80_80_00_00u32.to_ne_bytes().to_vec());
    }

    #[test]
    fn map_changes_every_pixel() {
        let mut img = sample();
        img.map(Rgba::inverted);
        assert_eq!(reds(&img), vec![254, 253, 252, 251, 250, 249]);
    }

    #[test]
    fn flips() {
        let mut img = sample();
        img.flip_horizontal();
        assert_eq!(reds(&img), vec![3, 2, 1, 6, 5, 4]);
        let mut img = sample();
        img.flip_vertical();
        assert_eq!(reds(&img), vec![4, 5, 6, 1, 2, 3]);
    }

    #[test]
    fn rotations_swap_the_size() {
        let mut img = sample();
        img.rotate_clockwise();
        assert_eq!((img.width(), img.height()), (2, 3));
        assert_eq!(reds(&img), vec![4, 1, 5, 2, 6, 3]);
        let mut img = sample();
        img.rotate_counter_clockwise();
        assert_eq!((img.width(), img.height()), (2, 3));
        assert_eq!(reds(&img), vec![3, 6, 2, 5, 1, 4]);
    }

    #[test]
    fn thumbnails_fit_the_box_and_keep_the_shape() {
        let mut image = Image::new(80, 40, Rgba::WHITE);
        for y in 0..40 {
            for x in 40..80 {
                image.set(x, y, Rgba::BLACK);
            }
        }
        let t = image.thumbnail(20, 20);
        assert_eq!((t.width(), t.height()), (20, 10));
        assert_eq!((t.get(9, 9), t.get(10, 0)), (Some(Rgba::WHITE), Some(Rgba::BLACK)));
        let tall = Image::new(40, 80, Rgba::WHITE).thumbnail(20, 20);
        assert_eq!((tall.width(), tall.height()), (10, 20));
    }

    #[test]
    fn thumbnails_sample_every_row() {
        let mut image = Image::new(40, 80, Rgba::WHITE);
        for y in 40..80 {
            for x in 0..40 {
                image.set(x, y, Rgba::BLACK);
            }
        }
        let t = image.thumbnail(20, 20);
        let column: Vec<_> = (0..20).map(|y| t.get(5, y).unwrap()).collect();
        assert_eq!(column, [[Rgba::WHITE; 10], [Rgba::BLACK; 10]].concat());
    }

    #[test]
    fn thumbnails_never_enlarge_or_vanish() {
        let small = Image::new(3, 2, Rgba::WHITE).thumbnail(20, 20);
        assert_eq!((small.width(), small.height()), (3, 2));
        let wide = Image::new(1000, 1, Rgba::WHITE).thumbnail(20, 20);
        assert_eq!((wide.width(), wide.height()), (20, 1));
        let tall = Image::new(1, 1000, Rgba::WHITE).thumbnail(20, 20);
        assert_eq!((tall.width(), tall.height()), (1, 20));
    }

    #[test]
    fn crops_to_a_box() {
        let c = sample().crop(1, 0, 2, 2);
        assert_eq!((c.width(), c.height(), reds(&c)), (2, 2, vec![2, 3, 5, 6]));
        assert_eq!(reds(&sample().crop(0, 1, 1, 1)), [4]);
    }

    #[test]
    fn rotates_half_a_turn() {
        let mut i = sample();
        i.rotate_180();
        assert_eq!((i.width(), i.height(), reds(&i)), (3, 2, vec![6, 5, 4, 3, 2, 1]));
    }

    #[test]
    fn sizes_have_limits() {
        for (w, h) in [(1, 1), (32767, 1), (1, 32767), (10000, 10000)] {
            assert!(is_size_allowed(w, h), "{w} × {h}");
        }
        for (w, h) in [(0, 1), (1, 0), (32768, 1), (1, 32768), (10000, 10001)] {
            assert!(!is_size_allowed(w, h), "{w} × {h}");
        }
    }

    #[test]
    fn proportions_round_to_at_least_one() {
        assert_eq!(proportional(300, 200, 100), 150);
        assert_eq!(proportional(5, 2, 3), 8, "7.5 rounds up");
        assert_eq!(proportional(1, 800, 10), 1);
    }
}
