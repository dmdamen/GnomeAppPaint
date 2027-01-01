//! Which pixels a line, brush tip, shape or flood fill covers.

use std::collections::VecDeque;

use crate::image::Image;
use crate::selection::Selection;

pub type Point = (i32, i32);
/// A place between pixels; whole numbers are the middle of one.
pub type Spot = (f64, f64);

pub fn to_spot(p: Point) -> Spot {
    (f64::from(p.0), f64::from(p.1))
}

/// The pixels from `from` to `to`, both included (Bresenham).
pub fn line(from: Point, to: Point) -> Vec<Point> {
    let (dx, dy) = ((to.0 - from.0).abs(), -(to.1 - from.1).abs());
    let (sx, sy) = ((to.0 - from.0).signum(), (to.1 - from.1).signum());
    let (mut x, mut y, mut err) = (from.0, from.1, dx + dy);
    // A line has exactly one pixel per step along its longer axis; counting
    // them (rather than looping until `to`) means a slip can never run away.
    let steps = dx.max(-dy);
    let mut points = Vec::with_capacity(steps as usize + 1);
    points.push((x, y));
    for _ in 0..steps {
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
        points.push((x, y));
    }
    points
}

/// Offsets of a round brush tip `width` pixels across.
pub fn tip(width: u32) -> Vec<Point> {
    let w = width.max(1) as i32;
    let centre = f64::from(w - 1) / 2.0;
    let radius2 = (f64::from(w) / 2.0).powi(2);
    let mut points = Vec::new();
    for j in 0..w {
        for i in 0..w {
            let (fx, fy) = (f64::from(i) - centre, f64::from(j) - centre);
            if fx * fx + fy * fy <= radius2 {
                points.push((i - (w - 1) / 2, j - (w - 1) / 2));
            }
        }
    }
    points
}

/// A share of a pixel, 0 to 1, as 0 to 255.
fn share(part: f64) -> u8 {
    (part.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// How many pixels a line `width` pixels thick reaches beyond its ends.
fn reach(width: i32) -> i32 {
    width / 2
}

/// The pixels of a picture of size `within` that a line with round ends
/// covers, `width` pixels thick, and how much of each (255 is all of it).
pub fn smooth_segment(from: Spot, to: Spot, width: u32, within: (u32, u32)) -> Vec<(Point, u8)> {
    let w = width.max(1) as i32;
    // An even width fits whole pixels when it lies between two of them.
    let shift = if w % 2 == 0 { 0.5 } else { 0.0 };
    let start = (from.0 + shift, from.1 + shift);
    let along = (to.0 - from.0, to.1 - from.1);
    let length2 = along.0 * along.0 + along.1 * along.1;
    let reach = reach(w);
    let span = |a: f64, b: f64, size: u32| {
        (a.min(b).floor() as i32 - reach).max(0)..=(a.max(b).ceil() as i32 + reach).min(size as i32 - 1)
    };
    let mut points = Vec::new();
    for y in span(from.1, to.1, within.1) {
        for x in span(from.0, to.0, within.0) {
            let (px, py) = (f64::from(x) - start.0, f64::from(y) - start.1);
            // How far along the line its nearest point is; 0 for a dot.
            let t = if length2 == 0.0 { 0.0 } else { ((px * along.0 + py * along.1) / length2).clamp(0.0, 1.0) };
            let distance = (px - t * along.0).hypot(py - t * along.1);
            let covered = share((f64::from(w) + 1.0) / 2.0 - distance);
            if covered > 0 {
                points.push(((x, y), covered));
            }
        }
    }
    points
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Rectangle,
    RoundedRectangle,
    Ellipse,
}

/// The radius of rounded corners, as in Paint.NET.
const CORNER: f64 = 10.0;

/// The pixels of `shape` in the box spanned by corners `a` and `b`, and how
/// much of each its outline (`width` thick) and its inside cover.
pub fn smooth_shape(shape: Shape, a: Point, b: Point, width: u32) -> Vec<(Point, u8, u8)> {
    let (x0, x1, y0, y1) = (a.0.min(b.0), a.0.max(b.0), a.1.min(b.1), a.1.max(b.1));
    let (rx, ry) = (f64::from(x1 - x0 + 1) / 2.0, f64::from(y1 - y0 + 1) / 2.0);
    let mut points = Vec::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            let p = (f64::from(x - x0) + 0.5 - rx, f64::from(y - y0) + 0.5 - ry);
            let covered = |inset: f64| {
                let radii = (rx - inset, ry - inset);
                match shape {
                    _ if radii.0 <= 0.0 || radii.1 <= 0.0 => 0,
                    Shape::Ellipse => ellipse_share(p, radii),
                    Shape::Rectangle => share(0.5 - box_distance(p, radii, 0.0)),
                    Shape::RoundedRectangle => share(0.5 - box_distance(p, radii, CORNER - inset)),
                }
            };
            let (all, inside) = (covered(0.0), covered(f64::from(width.max(1))));
            if all > 0 {
                points.push(((x, y), all - inside, inside));
            }
        }
    }
    points
}

/// How much of the pixel with its middle at `p` lies in the ellipse around
/// (0, 0) with these radii.
fn ellipse_share(p: (f64, f64), (rx, ry): (f64, f64)) -> u8 {
    // 1 on the edge; divided by its slope, this is nearly the distance.
    let at = (p.0 / rx).hypot(p.1 / ry);
    let slope = (p.0 / (rx * rx)).hypot(p.1 / (ry * ry));
    if slope == 0.0 { 255 } else { share(0.5 - at * (at - 1.0) / slope) }
}

/// How far `p` lies outside (or, below 0, inside) the box around (0, 0) that
/// reaches `rx` and `ry` to each side, with corners of radius `corner`.
fn box_distance(p: (f64, f64), (rx, ry): (f64, f64), corner: f64) -> f64 {
    let corner = corner.min(rx).min(ry).max(0.0);
    let (x, y) = (p.0.abs() - rx + corner, p.1.abs() - ry + corner);
    x.max(0.0).hypot(y.max(0.0)) + x.max(y).min(0.0) - corner
}

/// The pixels of `shape` drawn in the box spanned by corners `a` and `b`,
/// split into the outline (`width` thick) and what lies inside it.
pub fn shape(shape: Shape, a: Point, b: Point, width: u32) -> (Vec<Point>, Vec<Point>) {
    let (x0, x1, y0, y1) = (a.0.min(b.0), a.0.max(b.0), a.1.min(b.1), a.1.max(b.1));
    let inset = width.max(1) as i32;
    let (mut outline, mut inside) = (Vec::new(), Vec::new());
    for y in y0..=y1 {
        for x in x0..=x1 {
            if contains(shape, (x0, y0, x1, y1), inset, x, y) {
                inside.push((x, y));
            } else if contains(shape, (x0, y0, x1, y1), 0, x, y) {
                outline.push((x, y));
            }
        }
    }
    (outline, inside)
}

/// Whether pixel (x, y) lies in the shape filling the box, shrunk by `inset`.
fn contains(shape: Shape, (x0, y0, x1, y1): (i32, i32, i32, i32), inset: i32, x: i32, y: i32) -> bool {
    let rx = f64::from(x1 - x0 + 1) / 2.0 - f64::from(inset);
    let ry = f64::from(y1 - y0 + 1) / 2.0 - f64::from(inset);
    if rx <= 0.0 || ry <= 0.0 {
        return false;
    }
    let dx = f64::from(x) + 0.5 - (f64::from(x0) + f64::from(x1 + 1)) / 2.0;
    let dy = f64::from(y) + 0.5 - (f64::from(y0) + f64::from(y1 + 1)) / 2.0;
    match shape {
        // Whole pixels: at least `inset` away from every edge of the box.
        Shape::Rectangle => x - x0 >= inset && x1 - x >= inset && y - y0 >= inset && y1 - y >= inset,
        Shape::RoundedRectangle => box_distance((dx, dy), (rx, ry), CORNER - f64::from(inset)) <= 0.0,
        Shape::Ellipse => (dx / rx).powi(2) + (dy / ry).powi(2) <= 1.0,
    }
}

/// The pixels of a `width` × `height` picture inside the closed polygon with
/// these corners. Where it overlaps itself, every other layer is a hole.
pub fn polygon(corners: &[Point], width: u32, height: u32) -> Vec<Point> {
    let mut points = Vec::new();
    for y in 0..height as i32 {
        let mut crossings: Vec<i32> = Vec::new();
        for (i, a) in corners.iter().enumerate() {
            let b = corners[(i + 1) % corners.len()];
            if (a.1 <= y) != (b.1 <= y) {
                let along = f64::from(y - a.1) / f64::from(b.1 - a.1);
                crossings.push((f64::from(a.0) + along * f64::from(b.0 - a.0)).ceil() as i32);
            }
        }
        crossings.sort_unstable();
        for [from, to] in crossings.as_chunks::<2>().0 {
            points.extend(((*from).max(0)..(*to).min(width as i32)).map(|x| (x, y)));
        }
    }
    points
}

/// The pixels connected to `start` (up, down, left, right) whose colour
/// differs from the start pixel's by at most `tolerance` percent, without
/// leaving the selection `within`.
pub fn flood(image: &Image, start: Point, tolerance: u8, within: Option<&Selection>) -> Vec<Point> {
    let Some(target) = image.get(start.0, start.1) else {
        return Vec::new();
    };
    let limit = u32::from(tolerance.min(100)) * 255;
    let mut seen = vec![false; image.pixels().len()];
    let mut queue = VecDeque::from([start]);
    let mut points = Vec::new();
    while let Some((x, y)) = queue.pop_front() {
        let Some(i) = image.index(x, y) else { continue };
        if seen[i]
            || within.is_some_and(|s| !s.mask()[i])
            || u32::from(image.pixels()[i].distance(target)) * 100 > limit
        {
            continue;
        }
        seen[i] = true;
        points.push((x, y));
        queue.extend([(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)]);
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Rgba;

    fn smooth_line(from: Point, to: Point, width: u32, within: (u32, u32)) -> Vec<(Point, u8)> {
        smooth_segment(to_spot(from), to_spot(to), width, within)
    }

    #[test]
    fn line_includes_both_ends() {
        assert_eq!(line((0, 0), (0, 0)), vec![(0, 0)]);
        assert_eq!(line((0, 0), (3, 0)), vec![(0, 0), (1, 0), (2, 0), (3, 0)]);
        assert_eq!(line((0, 2), (0, 0)), vec![(0, 2), (0, 1), (0, 0)]);
        assert_eq!(line((0, 0), (2, 2)), vec![(0, 0), (1, 1), (2, 2)]);
        assert_eq!(line((4, 0), (0, 2)), vec![(4, 0), (3, 1), (2, 1), (1, 2), (0, 2)]);
        assert_eq!(line((0, 0), (1, 3)), vec![(0, 0), (0, 1), (1, 2), (1, 3)]);
        assert_eq!(line((2, 3), (5, 4)), vec![(2, 3), (3, 3), (4, 4), (5, 4)]);
        assert_eq!(line((3, 5), (4, 2)), vec![(3, 5), (3, 4), (4, 3), (4, 2)]);
    }

    #[test]
    fn tips_are_round() {
        assert_eq!(tip(0), vec![(0, 0)]);
        assert_eq!(tip(1), vec![(0, 0)]);
        assert_eq!(tip(2), vec![(0, 0), (1, 0), (0, 1), (1, 1)]);
        assert_eq!(tip(3).len(), 9);
        let four = tip(4);
        assert_eq!(four.len(), 12);
        assert!(!four.contains(&(-1, -1)));
        assert!(four.contains(&(0, -1)) && four.contains(&(2, 1)) && !four.contains(&(2, 2)));
        // Only the four corners fall outside the circle, not the pixels next to them.
        assert_eq!(tip(6).len(), 32);
    }

    fn sorted(mut v: Vec<Point>) -> Vec<Point> {
        v.sort();
        v
    }

    #[test]
    fn rectangle_outline_and_inside() {
        let (outline, inside) = shape(Shape::Rectangle, (3, 3), (0, 0), 1);
        assert_eq!(outline.len(), 12);
        assert_eq!(sorted(inside), vec![(1, 1), (1, 2), (2, 1), (2, 2)]);
        let (outline, inside) = shape(Shape::Rectangle, (0, 0), (4, 2), 1);
        assert_eq!(outline.len(), 12);
        assert_eq!(inside, vec![(1, 1), (2, 1), (3, 1)]);
    }

    #[test]
    fn thick_outline_eats_the_inside() {
        let (outline, inside) = shape(Shape::Rectangle, (0, 0), (3, 3), 2);
        assert_eq!((outline.len(), inside.len()), (16, 0));
        let (outline, inside) = shape(Shape::Rectangle, (0, 0), (5, 5), 2);
        assert_eq!((outline.len(), inside.len()), (32, 4));
    }

    #[test]
    fn shape_thinner_than_its_outline_is_all_outline() {
        let column = vec![(0, 0), (0, 1), (0, 2), (0, 3), (0, 4)];
        assert_eq!(shape(Shape::Ellipse, (0, 0), (0, 4), 1), (column, vec![]));
        let row = vec![(0, 0), (1, 0), (2, 0), (3, 0), (4, 0)];
        assert_eq!(shape(Shape::Ellipse, (0, 0), (4, 0), 1), (row, vec![]));
    }

    #[test]
    fn shapes_are_the_same_wherever_they_are_drawn() {
        for kind in [Shape::Ellipse, Shape::Rectangle] {
            let moved = |v: Vec<Point>| sorted(v.into_iter().map(|(x, y)| (x - 10, y - 20)).collect());
            let (outline, inside) = shape(kind, (10, 20), (16, 25), 1);
            let (o, i) = shape(kind, (0, 0), (6, 5), 1);
            assert_eq!((moved(outline), moved(inside)), (sorted(o), sorted(i)));
        }
    }

    #[test]
    fn single_pixel_shape_is_outline() {
        assert_eq!(shape(Shape::Ellipse, (2, 2), (2, 2), 1), (vec![(2, 2)], vec![]));
        assert_eq!(shape(Shape::Rectangle, (2, 2), (2, 2), 0), (vec![(2, 2)], vec![]));
    }

    #[test]
    fn ellipse_leaves_the_corners_out() {
        let (outline, inside) = shape(Shape::Ellipse, (0, 0), (6, 6), 1);
        let all: Vec<_> = outline.iter().chain(&inside).collect();
        assert!(!all.contains(&&(0, 0)) && !all.contains(&&(6, 6)) && !all.contains(&&(0, 6)));
        assert!(outline.contains(&(3, 0)) && outline.contains(&(0, 3)) && outline.contains(&(6, 3)));
        assert!(inside.contains(&(3, 3)) && !outline.contains(&(3, 3)));
        assert_eq!(all.len(), 37);
        assert_eq!(inside.len(), 21);
    }

    #[test]
    fn ellipse_in_a_wide_box() {
        let (outline, inside) = shape(Shape::Ellipse, (0, 0), (8, 2), 1);
        assert!(outline.contains(&(0, 1)) && outline.contains(&(8, 1)) && outline.contains(&(4, 0)));
        assert!(!outline.contains(&(0, 0)));
        assert_eq!(inside, (1..=7).map(|x| (x, 1)).collect::<Vec<_>>());
    }

    fn board() -> Image {
        // . . X .
        // . . X .
        // X X X .
        let mut img = Image::new(4, 3, Rgba::WHITE);
        for (x, y) in [(2, 0), (2, 1), (0, 2), (1, 2), (2, 2)] {
            img.set(x, y, Rgba::new(0, 0, 0, 255));
        }
        img
    }

    #[test]
    fn flood_stops_at_other_colours() {
        let img = board();
        assert_eq!(sorted(flood(&img, (0, 0), 0, None)), vec![(0, 0), (0, 1), (1, 0), (1, 1)]);
        assert_eq!(flood(&img, (3, 0), 0, None).len(), 3);
        assert_eq!(flood(&img, (9, 9), 0, None), vec![]);
    }

    #[test]
    fn flood_tolerance_is_a_percentage() {
        let mut img = Image::new(3, 1, Rgba::WHITE);
        img.set(1, 0, Rgba::new(255, 255, 204, 255)); // 51 off = 20%
        img.set(2, 0, Rgba::new(255, 255, 203, 255)); // 52 off
        assert_eq!(flood(&img, (0, 0), 19, None).len(), 1);
        assert_eq!(flood(&img, (0, 0), 20, None).len(), 2);
        assert_eq!(flood(&img, (0, 0), 100, None).len(), 3);
        assert_eq!(flood(&img, (0, 0), 200, None).len(), 3);
    }

    #[test]
    fn polygon_fills_between_its_edges() {
        assert_eq!(polygon(&[(1, 0), (3, 0), (3, 2), (1, 2)], 9, 9), [(1, 0), (2, 0), (1, 1), (2, 1)]);
        assert_eq!(polygon(&[(0, 0), (4, 0), (0, 4)], 9, 9).len(), 4 + 3 + 2 + 1);
        assert_eq!(polygon(&[(0, 0), (4, 4)], 9, 9), []);
        assert_eq!(polygon(&[], 9, 9), []);
    }

    #[test]
    fn polygon_stays_inside_the_picture() {
        let p = polygon(&[(-5, -5), (50, -5), (50, 50), (-5, 50)], 3, 2);
        assert_eq!(p, [(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1)]);
    }

    #[test]
    fn polygon_has_holes_where_it_crosses_itself() {
        // Around the outer square, then the inner one: even-odd.
        let p = [(0, 0), (6, 0), (6, 6), (0, 6), (0, 0), (2, 2), (4, 2), (4, 4), (2, 4), (2, 2)];
        let filled = polygon(&p, 9, 9);
        assert!(filled.contains(&(1, 1)) && filled.contains(&(5, 3)) && !filled.contains(&(3, 3)));
    }

    fn coverage(points: &[(Point, u8)], p: Point) -> u8 {
        points.iter().find(|(q, _)| *q == p).map_or(0, |(_, c)| *c)
    }

    #[test]
    fn straight_smooth_lines_are_crisp() {
        let line = smooth_line((2, 2), (5, 2), 1, (8, 8));
        assert_eq!(line, [((2, 2), 255), ((3, 2), 255), ((4, 2), 255), ((5, 2), 255)]);
        // An even width lies right and below, as with the hard tip.
        let line = smooth_line((1, 1), (4, 1), 2, (8, 8));
        let row = |y| (1..=5).zip([202, 255, 255, 255, 202]).map(move |(x, c)| ((x, y), c));
        assert_eq!(line, row(1).chain(row(2)).collect::<Vec<_>>());
    }

    #[test]
    fn slanted_smooth_lines_have_soft_edges() {
        let line = smooth_line((3, 3), (0, 0), 1, (8, 8));
        assert_eq!(coverage(&line, (1, 1)), 255);
        assert_eq!((coverage(&line, (1, 0)), coverage(&line, (1, 2))), (75, 75));
        assert_eq!(coverage(&line, (2, 0)), 0);
        assert_eq!(line.len(), 4 + 6);
    }

    #[test]
    fn a_smooth_dot_is_round() {
        let dot = smooth_line((3, 3), (3, 3), 3, (8, 8));
        assert_eq!(dot.len(), 9);
        assert_eq!((coverage(&dot, (4, 3)), coverage(&dot, (4, 4)), coverage(&dot, (2, 2))), (255, 149, 149));
        assert_eq!(smooth_line((3, 3), (3, 3), 0, (8, 8)), [((3, 3), 255)]);
        // Large enough to need the whole box around it.
        let dot = smooth_line((10, 10), (10, 10), 9, (30, 30));
        assert_eq!((coverage(&dot, (6, 10)), coverage(&dot, (14, 10)), coverage(&dot, (10, 14))), (255, 255, 255));
    }

    #[test]
    fn smooth_lines_look_no_further_than_they_reach() {
        assert_eq!([1, 2, 3, 9, 10].map(reach), [0, 1, 1, 4, 5]);
    }

    #[test]
    fn smooth_lines_stay_inside_the_picture() {
        let line = smooth_line((-5, 1), (20, 1), 1, (4, 3));
        assert_eq!(line, [((0, 1), 255), ((1, 1), 255), ((2, 1), 255), ((3, 1), 255)]);
        assert_eq!(smooth_line((-5, -5), (-5, -5), 3, (4, 3)), []);
        assert_eq!(smooth_line((9, 9), (9, 9), 3, (4, 3)), []);
    }

    #[test]
    fn smooth_circle() {
        let circle = smooth_shape(Shape::Ellipse, (6, 6), (0, 0), 1);
        let at = |x, y| circle.iter().find(|(p, ..)| *p == (x, y)).map(|(_, o, i)| (*o, *i));
        assert_eq!(at(3, 3), Some((0, 255)));
        assert_eq!(
            (at(3, 0), at(0, 3), at(6, 3), at(3, 6)),
            (Some((255, 0)), Some((255, 0)), Some((255, 0)), Some((255, 0)))
        );
        assert_eq!(at(0, 0), None);
        assert_eq!((at(1, 0), at(6, 5)), (Some((101, 0)), Some((101, 0))));
        assert_eq!((at(1, 1), at(5, 5)), (Some((211, 44)), Some((211, 44))));
        // The same one elsewhere.
        let moved = smooth_shape(Shape::Ellipse, (10, 20), (16, 26), 1);
        assert_eq!(moved, circle.iter().map(|((x, y), o, i)| ((x + 10, y + 20), *o, *i)).collect::<Vec<_>>());
    }

    #[test]
    fn smooth_ellipse_in_a_wide_box() {
        let ellipse = smooth_shape(Shape::Ellipse, (0, 0), (8, 2), 1);
        let at = |x, y| ellipse.iter().find(|(p, ..)| *p == (x, y)).map(|(_, o, i)| (*o, *i));
        assert_eq!((at(4, 1), at(0, 1), at(4, 0)), (Some((0, 255)), Some((255, 0)), Some((255, 0))));
        assert_eq!(at(0, 0), Some((63, 0)));
    }

    #[test]
    fn smooth_ellipse_thinner_than_its_outline_is_all_outline() {
        assert_eq!(smooth_shape(Shape::Ellipse, (2, 2), (2, 2), 1), [((2, 2), 255, 0)]);
        for (to, width) in [((4, 4), 9), ((8, 1), 1), ((1, 8), 1), ((8, 1), 3), ((1, 8), 3)] {
            let ellipse = smooth_shape(Shape::Ellipse, (0, 0), to, width);
            assert!(!ellipse.is_empty() && ellipse.iter().all(|(_, _, inside)| *inside == 0), "{to:?}");
        }
    }

    #[test]
    fn smooth_segments_may_be_shorter_than_a_pixel() {
        let line = smooth_segment((1.25, 1.0), (1.75, 1.0), 1, (4, 3));
        assert_eq!(line, [((1, 1), 191), ((2, 1), 191)]);
    }

    #[test]
    fn rounded_rectangle_has_round_corners_of_ten_pixels() {
        let (outline, inside) = shape(Shape::RoundedRectangle, (29, 39), (0, 0), 1);
        for p in [(10, 0), (19, 0), (0, 10), (29, 29), (3, 3), (26, 36)] {
            assert!(outline.contains(&p), "{p:?}");
        }
        for p in [(2, 2), (27, 2), (2, 37), (27, 37), (0, 0)] {
            assert!(!outline.contains(&p) && !inside.contains(&p), "{p:?}");
        }
        assert!(inside.contains(&(1, 15)) && inside.contains(&(15, 1)) && inside.contains(&(15, 20)));
    }

    #[test]
    fn smooth_rounded_rectangle() {
        let all = smooth_shape(Shape::RoundedRectangle, (0, 0), (29, 39), 1);
        let at = |x, y| all.iter().find(|(p, ..)| *p == (x, y)).map(|(_, o, i)| (*o, *i));
        assert_eq!((at(15, 0), at(15, 1), at(0, 20)), (Some((255, 0)), Some((0, 255)), Some((255, 0))));
        assert_eq!((at(3, 3), at(26, 36), at(2, 2)), (Some((177, 78)), Some((177, 78)), None));
    }

    #[test]
    fn a_low_rounded_rectangle_ends_in_half_circles() {
        for (to, side, corner) in [((40, 8), (0, 4), (0, 0)), ((8, 40), (4, 0), (0, 0))] {
            let all = smooth_shape(Shape::RoundedRectangle, (0, 0), to, 1);
            assert!(all.contains(&(side, 255, 0)), "{to:?}");
            assert!(!all.iter().any(|(p, ..)| *p == corner), "{to:?}");
        }
    }

    #[test]
    fn a_smooth_rectangle_is_the_hard_one() {
        for width in [1, 3, 20] {
            let (outline, inside) = shape(Shape::Rectangle, (2, 3), (14, 12), width);
            let smooth = smooth_shape(Shape::Rectangle, (2, 3), (14, 12), width);
            let split = |o, i| smooth.iter().filter(|s| (s.1, s.2) == (o, i)).map(|s| s.0).collect::<Vec<_>>();
            assert_eq!((split(255, 0), split(0, 255)), (outline, inside));
        }
    }

    #[test]
    fn a_thick_rounded_outline_has_tighter_corners_inside() {
        let (outline, inside) = shape(Shape::RoundedRectangle, (0, 0), (29, 39), 5);
        assert!(inside.contains(&(7, 7)) && outline.contains(&(5, 5)));
    }
}
