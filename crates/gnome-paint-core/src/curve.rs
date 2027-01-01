//! Curves through or along four points, as many short lines.

use crate::raster::Spot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    /// Goes through all four points.
    Spline,
    /// Goes from the first to the last, pulled towards the others.
    Bezier,
}

impl Curve {
    pub fn line(self, points: &[Spot; 4]) -> Vec<Spot> {
        let [a, b, c, d] = *points;
        let mut line = vec![a];
        match self {
            Curve::Bezier => add_bezier(&mut line, [a, b, c, d]),
            Curve::Spline => {
                // At every point it runs parallel to the line between its
                // neighbors, as with the tension of 0.5 that Paint.NET has.
                let beside = |p: Spot, from: Spot, to: Spot| (p.0 + (to.0 - from.0) / 6.0, p.1 + (to.1 - from.1) / 6.0);
                add_bezier(&mut line, [a, beside(a, a, b), beside(b, c, a), b]);
                add_bezier(&mut line, [b, beside(b, a, c), beside(c, d, b), c]);
                add_bezier(&mut line, [c, beside(c, b, d), beside(d, d, c), d]);
            }
        }
        line
    }
}

/// Continues `line` along the Bezier curve with these control points, of
/// which the first is where it is now.
fn add_bezier(line: &mut Vec<Spot>, [a, b, c, d]: [Spot; 4]) {
    let distance = |p: Spot, q: Spot| (p.0 - q.0).hypot(p.1 - q.1);
    let length = distance(a, b) + distance(b, c) + distance(c, d);
    // About one line for each pixel; an even number, to include the middle.
    let steps = 2 * (length / 2.0).ceil().max(1.0) as u32;
    line.extend((1..=steps).map(|i| {
        let t = f64::from(i) / f64::from(steps);
        let u = 1.0 - t;
        let (wa, wb, wc, wd) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
        (wa * a.0 + wb * b.0 + wc * c.0 + wd * d.0, wa * a.1 + wb * b.1 + wc * c.1 + wd * d.1)
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(line: &[Spot], p: Spot) -> bool {
        line.iter().any(|q| (q.0 - p.0).hypot(q.1 - p.1) < 1e-9)
    }

    #[test]
    fn a_spline_goes_through_its_points() {
        let points = [(0.0, 0.0), (4.0, 4.0), (8.0, 4.0), (12.0, 0.0)];
        let line = Curve::Spline.line(&points);
        assert!(points.iter().all(|p| has(&line, *p)), "{line:?}");
        assert!(has(&line, (6.0, 4.5)) && has(&line, (1.75, 2.0)) && has(&line, (10.25, 2.0)), "{line:?}");
        assert_eq!((line[0], line[line.len() - 1]), (points[0], points[3]));
    }

    #[test]
    fn a_bezier_only_touches_its_ends() {
        let points = [(0.0, 0.0), (0.0, 8.0), (8.0, 8.0), (8.0, 0.0)];
        let line = Curve::Bezier.line(&points);
        assert_eq!((line[0], line[line.len() - 1]), (points[0], points[3]));
        assert!(has(&line, (4.0, 6.0)) && !has(&line, points[1]), "{line:?}");
    }

    #[test]
    fn the_lines_are_short_but_not_too_many() {
        for curve in [Curve::Spline, Curve::Bezier] {
            let line = curve.line(&[(0.0, 0.0), (0.0, 90.0), (90.0, 90.0), (90.0, 0.0)]);
            assert!(line.windows(2).all(|w| (w[0].0 - w[1].0).hypot(w[0].1 - w[1].1) <= 3.0), "{curve:?}");
            assert!(line.len() < 400, "{curve:?}: {}", line.len());
        }
        assert_eq!(Curve::Bezier.line(&[(1.0, 1.0); 4]), [(1.0, 1.0); 3]);
    }

    #[test]
    fn every_part_of_the_way_counts_for_the_length() {
        let (a, b) = ((0.0, 0.0), (90.0, 0.0));
        for points in [[a, b, b, b], [a, a, b, b], [a, a, a, b]] {
            let line = Curve::Bezier.line(&points);
            assert!(line.windows(2).all(|w| w[1].0 - w[0].0 <= 3.0 + 1e-9), "{points:?}");
        }
    }
}
