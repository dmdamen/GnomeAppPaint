//! The selected part of a picture, as a mask of whole pixels.
//!
//! The ways to combine selections, and the keys for them, follow Paint.NET
//! 3.36 (`SelectionTool`), MIT License; see `LICENSES/Paint.NET.txt`.

use crate::raster::Point;

/// What a new selection does to the one already there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CombineMode {
    Replace,
    Union,
    Exclude,
    Intersect,
    /// Selects what was not selected, and the other way round.
    Xor,
}

impl CombineMode {
    pub const ALL: [CombineMode; 5] =
        [CombineMode::Replace, CombineMode::Union, CombineMode::Exclude, CombineMode::Intersect, CombineMode::Xor];

    /// The mode that Ctrl or Alt ask for, with the secondary (right) button
    /// or the primary one.
    pub fn from_keys(ctrl: bool, alt: bool, secondary: bool) -> Option<CombineMode> {
        match (ctrl, alt, secondary) {
            (true, _, false) => Some(CombineMode::Union),
            (true, _, true) => Some(CombineMode::Xor),
            (false, true, false) => Some(CombineMode::Exclude),
            (false, true, true) => Some(CombineMode::Intersect),
            (false, false, _) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    width: u32,
    height: u32,
    mask: Vec<bool>,
}

impl Selection {
    /// Everything in a `width` × `height` picture.
    pub fn full(width: u32, height: u32) -> Selection {
        Selection { width, height, mask: vec![true; width as usize * height as usize] }
    }

    /// The given pixels; those outside the picture are left out.
    pub fn from_points(width: u32, height: u32, points: impl IntoIterator<Item = Point>) -> Selection {
        let mut s = Selection { width, height, mask: vec![false; width as usize * height as usize] };
        for p in points {
            if let Some(i) = s.index(p) {
                s.mask[i] = true;
            }
        }
        s
    }

    fn index(&self, (x, y): Point) -> Option<usize> {
        let (x, y) = (u32::try_from(x).ok()?, u32::try_from(y).ok()?);
        (x < self.width && y < self.height).then(|| y as usize * self.width as usize + x as usize)
    }

    pub fn contains(&self, p: Point) -> bool {
        self.index(p).is_some_and(|i| self.mask[i])
    }

    /// For every pixel, in the order of [`crate::Image::pixels`], whether it
    /// is selected.
    pub fn mask(&self) -> &[bool] {
        &self.mask
    }

    pub fn is_empty(&self) -> bool {
        !self.mask.contains(&true)
    }

    pub(crate) fn unless_empty(self) -> Option<Selection> {
        (!self.is_empty()).then_some(self)
    }

    /// This new selection put together with the `old` one. `None` is no
    /// selection, in and out.
    pub fn combine(&self, old: Option<&Selection>, mode: CombineMode) -> Option<Selection> {
        let mut result = self.clone();
        for (i, new) in result.mask.iter_mut().enumerate() {
            let old = old.is_some_and(|s| s.mask[i]);
            *new = match mode {
                CombineMode::Replace => *new,
                CombineMode::Union => old || *new,
                CombineMode::Exclude => old && !*new,
                CombineMode::Intersect => old && *new,
                CombineMode::Xor => old != *new,
            };
        }
        result.unless_empty()
    }

    pub fn inverted(&self) -> Option<Selection> {
        let mask = self.mask.iter().map(|m| !m).collect();
        Selection { mask, ..*self }.unless_empty()
    }

    pub(crate) fn points(&self) -> impl Iterator<Item = (u32, u32)> {
        let width = self.width as usize;
        self.mask.iter().enumerate().filter(|(_, m)| **m).map(move |(i, _)| ((i % width) as u32, (i / width) as u32))
    }

    /// The same shape elsewhere, as far as it stays in the picture.
    pub fn shifted(&self, dx: i32, dy: i32) -> Option<Selection> {
        let points = self.points().map(|(x, y)| (x as i32 + dx, y as i32 + dy));
        Selection::from_points(self.width, self.height, points).unless_empty()
    }

    /// The smallest box around it: left, top, width and height.
    pub fn bounds(&self) -> Option<(u32, u32, u32, u32)> {
        let first = self.points().next()?;
        let (x0, y0, x1, y1) = self
            .points()
            .fold((first.0, first.1, first.0, first.1), |b, (x, y)| (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y)));
        Some((x0, y0, x1 - x0 + 1, y1 - y0 + 1))
    }

    /// The lines around it, between pixel corners: each from its left or top
    /// end to the other.
    pub fn outline(&self) -> Vec<(Point, Point)> {
        let (w, h) = (self.width as i32, self.height as i32);
        let mut lines = Vec::new();
        for y in 0..=h {
            let edge = |x| self.contains((x, y - 1)) != self.contains((x, y));
            lines.extend(runs(w, edge).into_iter().map(|(a, b)| ((a, y), (b, y))));
        }
        for x in 0..=w {
            let edge = |y| self.contains((x - 1, y)) != self.contains((x, y));
            lines.extend(runs(h, edge).into_iter().map(|(a, b)| ((x, a), (x, b))));
        }
        lines
    }
}

/// The stretches of `0..n` where `on` holds, as start and end (excluded).
fn runs(n: i32, on: impl Fn(i32) -> bool) -> Vec<(i32, i32)> {
    let mut runs: Vec<(i32, i32)> = Vec::new();
    for i in (0..n).filter(|i| on(*i)) {
        match runs.last_mut() {
            Some((_, end)) if *end == i => *end = i + 1,
            _ => runs.push((i, i + 1)),
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sel(points: &[Point]) -> Selection {
        Selection::from_points(4, 3, points.iter().copied())
    }

    fn points(s: &Selection) -> Vec<Point> {
        (0..3).flat_map(|y| (0..4).map(move |x| (x, y))).filter(|p| s.contains(*p)).collect()
    }

    #[test]
    fn keeps_only_points_inside_the_picture() {
        let s = sel(&[(1, 1), (3, 2), (-1, 0), (4, 0), (0, 3)]);
        assert_eq!(points(&s), [(1, 1), (3, 2)]);
        assert!(!s.contains((4, 0)) && !s.contains((-1, 1)) && !s.contains((0, 3)));
        assert!(!s.is_empty() && sel(&[(9, 9)]).is_empty());
        assert_eq!(points(&Selection::full(4, 3)).len(), 12);
    }

    #[test]
    fn combines_like_paint_net() {
        let old = sel(&[(0, 0), (1, 0)]);
        let new = sel(&[(1, 0), (2, 0)]);
        for (mode, expected) in [
            (CombineMode::Replace, vec![(1, 0), (2, 0)]),
            (CombineMode::Union, vec![(0, 0), (1, 0), (2, 0)]),
            (CombineMode::Exclude, vec![(0, 0)]),
            (CombineMode::Intersect, vec![(1, 0)]),
            (CombineMode::Xor, vec![(0, 0), (2, 0)]),
        ] {
            assert_eq!(points(&new.combine(Some(&old), mode).unwrap()), expected, "{mode:?}");
        }
    }

    #[test]
    fn combining_with_no_selection_starts_from_nothing() {
        let new = sel(&[(1, 0)]);
        for mode in [CombineMode::Replace, CombineMode::Union, CombineMode::Xor] {
            assert_eq!(new.combine(None, mode), Some(new.clone()), "{mode:?}");
        }
        assert_eq!(new.combine(None, CombineMode::Exclude), None);
        assert_eq!(new.combine(None, CombineMode::Intersect), None);
        assert_eq!(new.combine(Some(&new), CombineMode::Xor), None);
    }

    #[test]
    fn keys_choose_the_mode() {
        let mode = |ctrl, alt, secondary| CombineMode::from_keys(ctrl, alt, secondary);
        assert_eq!(mode(false, false, false), None);
        assert_eq!(mode(false, false, true), None);
        assert_eq!(mode(true, false, false), Some(CombineMode::Union));
        assert_eq!(mode(false, true, false), Some(CombineMode::Exclude));
        assert_eq!(mode(true, false, true), Some(CombineMode::Xor));
        assert_eq!(mode(false, true, true), Some(CombineMode::Intersect));
    }

    #[test]
    fn inverts() {
        let s = Selection::from_points(2, 1, [(0, 0)]);
        assert_eq!(s.inverted(), Some(Selection::from_points(2, 1, [(1, 0)])));
        assert_eq!(Selection::full(2, 1).inverted(), None);
    }

    #[test]
    fn bounds_enclose_the_selection() {
        assert_eq!(sel(&[(1, 2), (3, 1)]).bounds(), Some((1, 1, 3, 2)));
        assert_eq!(sel(&[(2, 1)]).bounds(), Some((2, 1, 1, 1)));
        assert_eq!(sel(&[]).bounds(), None);
    }

    #[test]
    fn outline_follows_the_edges_in_whole_runs() {
        let mut lines = sel(&[(1, 1), (2, 1)]).outline();
        lines.sort();
        assert_eq!(lines, [((1, 1), (1, 2)), ((1, 1), (3, 1)), ((1, 2), (3, 2)), ((3, 1), (3, 2))]);
        let mut lines = Selection::full(4, 3).outline();
        lines.sort();
        assert_eq!(lines, [((0, 0), (0, 3)), ((0, 0), (4, 0)), ((0, 3), (4, 3)), ((4, 0), (4, 3))]);
        // Two pixels apart in one row: separate runs.
        assert_eq!(sel(&[(0, 0), (2, 0)]).outline().len(), 8);
    }

    #[test]
    fn shifts_and_loses_what_leaves_the_picture() {
        let s = sel(&[(1, 1), (3, 2)]);
        assert_eq!(points(&s.shifted(0, -1).unwrap()), [(1, 0), (3, 1)]);
        assert_eq!(points(&s.shifted(1, 0).unwrap()), [(2, 1)]);
        assert_eq!(s.shifted(9, 0), None);
    }
}
