//! Pixels taken from a picture: on the clipboard, or lifted to be moved.
//!
//! Moving and pasting behave as in Paint.NET 3.36 (`MoveTool`,
//! `PasteAction`), MIT License; see `LICENSES/Paint.NET.txt`.

use crate::image::Image;
use crate::raster::Point;
use crate::selection::Selection;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    image: Image,
    /// Which pixels of `image` belong to it.
    mask: Selection,
    /// Where its left top corner lies in the picture.
    pub(crate) at: Point,
}

impl Piece {
    /// A whole image, for the left top corner.
    pub fn from_image(image: Image) -> Piece {
        let mask = Selection::full(image.width(), image.height());
        Piece { image, mask, at: (0, 0) }
    }

    /// The selected part of `image`; `None` if nothing is selected.
    pub(crate) fn cut_out(image: &Image, selection: &Selection) -> Option<Piece> {
        let (x, y, width, height) = selection.bounds()?;
        let at = (x as i32, y as i32);
        let mask = Selection::from_points(
            width,
            height,
            selection.points().map(|(px, py)| (px as i32 - at.0, py as i32 - at.1)),
        );
        let mut image = image.crop(x, y, width, height);
        image.clear(&mask, false);
        Some(Piece { image, mask, at })
    }

    /// The box around it; pixels that do not belong to it are transparent.
    pub fn image(&self) -> &Image {
        &self.image
    }

    fn points(&self) -> impl Iterator<Item = (Point, Point)> {
        self.mask.points().map(|(x, y)| {
            let p = (x as i32, y as i32);
            (p, (p.0 + self.at.0, p.1 + self.at.1))
        })
    }

    /// Replaces the pixels of `onto` where it lies, transparent ones too.
    pub(crate) fn draw(&self, onto: &mut Image) {
        for (from, to) in self.points() {
            if let Some(color) = self.image.get(from.0, from.1) {
                onto.set(to.0, to.1, color);
            }
        }
    }

    /// The part of a `width` × `height` picture it covers.
    pub(crate) fn selection(&self, width: u32, height: u32) -> Option<Selection> {
        Selection::from_points(width, height, self.points().map(|(_, to)| to)).unless_empty()
    }

    /// Moves it to the middle of a `width` × `height` picture, unless it lies
    /// inside already.
    pub(crate) fn bring_inside(&mut self, width: u32, height: u32) {
        let (w, h) = (self.image.width() as i32, self.image.height() as i32);
        let (width, height) = (width as i32, height as i32);
        if self.at.0 + w > width || self.at.1 + h > height {
            self.at = (width / 2 - w / 2, height / 2 - h / 2);
        }
    }
}
