//! Lays out and draws text, with Pango.

use gnome_paint_core::raster::Point;
use gnome_paint_core::{TextBuffer, TextLook};
use gtk::prelude::*;
use gtk::{cairo, gdk, pango};

pub struct Style {
    pub font: pango::FontDescription,
    pub underline: bool,
    pub strikethrough: bool,
    /// Which part of each line is at the place that was clicked.
    pub alignment: pango::Alignment,
    pub antialias: bool,
}

fn layout(text: &str, style: &Style) -> pango::Layout {
    let context = pangocairo::FontMap::default().create_context();
    // Font sizes are in points; this makes 72 of them 96 pixels everywhere.
    pangocairo::functions::context_set_resolution(&context, 96.0);
    let antialias = if style.antialias { cairo::Antialias::Gray } else { cairo::Antialias::None };
    if let Ok(mut options) = cairo::FontOptions::new() {
        options.set_antialias(antialias);
        pangocairo::functions::context_set_font_options(&context, Some(&options));
    }
    let layout = pango::Layout::new(&context);
    layout.set_font_description(Some(&style.font));
    layout.set_alignment(style.alignment);
    let attributes = pango::AttrList::new();
    if style.underline {
        attributes.insert(pango::AttrInt::new_underline(pango::Underline::Single));
    }
    if style.strikethrough {
        attributes.insert(pango::AttrInt::new_strikethrough(true));
    }
    layout.set_attributes(Some(&attributes));
    layout.set_text(text);
    layout
}

/// Where the layout's left top corner comes in the picture. The middle of the
/// first line is at the height that was clicked.
fn origin(layout: &pango::Layout, style: &Style, at: Point) -> Point {
    let width = layout.pixel_size().0;
    let left = match style.alignment {
        pango::Alignment::Center => width / 2,
        pango::Alignment::Right => width,
        _ => 0,
    };
    let first_line = layout.cursor_pos(0).0.height() / pango::SCALE;
    (at.0 - left, at.1 - first_line / 2)
}

/// What `buffer` looks like at `at`, in a picture of this size.
pub fn look(buffer: &TextBuffer, style: &Style, at: Point, size: (u32, u32)) -> TextLook {
    let layout = layout(buffer.text(), style);
    let origin = origin(&layout, style, at);
    let (width, height) = layout.pixel_size();
    let caret = layout.cursor_pos(buffer.cursor() as i32).0;
    TextLook {
        pixels: pixels(&layout, origin, size).unwrap_or_default(),
        bounds: (origin, (origin.0 + width, origin.1 + height)),
        caret: (
            (origin.0 + caret.x() / pango::SCALE, origin.1 + caret.y() / pango::SCALE),
            caret.height() / pango::SCALE,
        ),
    }
}

/// How much of each pixel of the picture the letters cover, where they do.
fn pixels(layout: &pango::Layout, origin: Point, size: (u32, u32)) -> Option<Vec<(Point, u8)>> {
    // Letters may stick out of the box that counts for the layout. Only what
    // is in the picture is drawn: text can be far larger.
    let (ink, _) = layout.pixel_extents();
    let letters = gdk::Rectangle::new(origin.0 + ink.x(), origin.1 + ink.y(), ink.width(), ink.height());
    let area = letters.intersect(&gdk::Rectangle::new(0, 0, size.0 as i32, size.1 as i32))?;
    let mut surface = cairo::ImageSurface::create(cairo::Format::A8, area.width(), area.height()).ok()?;
    {
        let cr = cairo::Context::new(&surface).ok()?;
        cr.translate(f64::from(-area.x()), f64::from(-area.y()));
        cr.move_to(f64::from(origin.0), f64::from(origin.1));
        pangocairo::functions::show_layout(&cr, layout);
    }
    let stride = surface.stride() as usize;
    let data = surface.data().ok()?;
    let rows = (area.y()..).zip(data.chunks(stride));
    let columns = area.x()..area.x() + area.width();
    let covered = rows.flat_map(|(y, row)| columns.clone().zip(row).map(move |(x, c)| ((x, y), *c)));
    Some(covered.filter(|(_, c)| *c != 0).collect())
}

/// The place in the text nearest to pixel `p` of the picture.
pub fn index_at(buffer: &TextBuffer, style: &Style, at: Point, p: Point) -> usize {
    let layout = layout(buffer.text(), style);
    let origin = origin(&layout, style, at);
    nearest(&layout, (p.0 - origin.0) * pango::SCALE, (p.1 - origin.1) * pango::SCALE)
}

/// The place one line above the cursor, or below it.
pub fn index_beside(buffer: &TextBuffer, style: &Style, below: bool) -> usize {
    let layout = layout(buffer.text(), style);
    let caret = layout.cursor_pos(buffer.cursor() as i32).0;
    let y = if below { caret.y() + caret.height() } else { caret.y() - 1 };
    if (0..layout.size().1).contains(&y) { nearest(&layout, caret.x(), y) } else { buffer.cursor() }
}

fn nearest(layout: &pango::Layout, x: i32, y: i32) -> usize {
    let (_, index, trailing) = layout.xy_to_index(x, y);
    let index = index as usize;
    // In the right half of a character, the place after it.
    let passed = layout.text()[index..].chars().take(trailing as usize).map(char::len_utf8).sum::<usize>();
    index + passed
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (400, 300);

    fn style() -> Style {
        Style {
            font: pango::FontDescription::from_string("Noto Sans 24"),
            underline: false,
            strikethrough: false,
            alignment: pango::Alignment::Left,
            antialias: true,
        }
    }

    fn typed(text: &str) -> TextBuffer {
        let mut buffer = TextBuffer::default();
        buffer.insert(text);
        buffer
    }

    fn moved(p: Point, by: Point) -> Point {
        (p.0 + by.0, p.1 + by.1)
    }

    fn assert_near(a: Point, b: Point) {
        assert!((a.0 - b.0).abs() <= 1 && (a.1 - b.1).abs() <= 1, "{a:?} is not near {b:?}");
    }

    #[test]
    fn the_first_line_is_around_the_place() {
        let l = look(&typed("Hg"), &style(), (100, 90), SIZE);
        let height = l.caret.1;
        assert!((30..60).contains(&height), "{height}");
        assert_eq!(l.bounds.0, (100, 90 - height / 2));
        assert_near(l.bounds.1, (l.caret.0.0, l.bounds.0.1 + height));
        assert!(l.bounds.1.0 > 120);
    }

    #[test]
    fn the_caret_is_at_the_end_of_its_line() {
        let l = look(&typed("HHHH\nHH"), &style(), (100, 90), SIZE);
        let half = (l.bounds.0.0 + l.bounds.1.0) / 2;
        assert_near(l.caret.0, (half, l.bounds.0.1 + l.caret.1));
    }

    #[test]
    fn all_of_the_letters_is_drawn() {
        let (style, text) = (style(), typed("Hjg\nH"));
        let l = look(&text, &style, (100, 90), SIZE);
        let ink = layout(text.text(), &style).pixel_extents().0;
        let corner = moved(l.bounds.0, (ink.x(), ink.y()));
        let (xs, ys) = (l.pixels.iter().map(|p| p.0.0), l.pixels.iter().map(|p| p.0.1));
        assert_near((xs.clone().min().unwrap(), ys.clone().min().unwrap()), corner);
        let end = (xs.max().unwrap() + 1, ys.max().unwrap() + 1);
        assert_near(end, moved(corner, (ink.width(), ink.height())));
        assert!(l.pixels.iter().any(|p| p.1 == 255) && l.pixels.iter().all(|p| p.1 > 0));
    }

    #[test]
    fn looks_the_same_everywhere() {
        let (style, text) = (style(), typed("Hj\ng"));
        let here = look(&text, &style, (100, 90), SIZE);
        // Also where only a part is in the picture, or nothing.
        for by in [(37, -21), (-115, -70), (280, 180), (-300, 0), (0, 900)] {
            let there = look(&text, &style, moved((100, 90), by), SIZE);
            assert_eq!(there.bounds, (moved(here.bounds.0, by), moved(here.bounds.1, by)));
            assert_eq!(there.caret, (moved(here.caret.0, by), here.caret.1));
            let pixels = here.pixels.iter().map(|(p, c)| (moved(*p, by), *c));
            let inside = |p: Point| (0..400).contains(&p.0) && (0..300).contains(&p.1);
            assert_eq!(there.pixels, pixels.filter(|p| inside(p.0)).collect::<Vec<_>>(), "{by:?}");
        }
    }
}
