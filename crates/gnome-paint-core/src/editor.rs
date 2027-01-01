//! The painting tools: what a press, drag and release on the canvas does.

use crate::color::Rgba;
use crate::document::Document;
use crate::image::Image;
use crate::raster::{self, Point, Shape};
use crate::selection::{CombineMode, Selection};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    RectangleSelect,
    EllipseSelect,
    Lasso,
    MagicWand,
    MovePixels,
    MoveSelection,
    Pencil,
    Brush,
    Eraser,
    Line,
    Rectangle,
    Ellipse,
    Fill,
    Picker,
}

impl Tool {
    pub const ALL: [Tool; 14] = [
        Tool::RectangleSelect,
        Tool::EllipseSelect,
        Tool::Lasso,
        Tool::MagicWand,
        Tool::MovePixels,
        Tool::MoveSelection,
        Tool::Pencil,
        Tool::Brush,
        Tool::Eraser,
        Tool::Line,
        Tool::Rectangle,
        Tool::Ellipse,
        Tool::Fill,
        Tool::Picker,
    ];

    /// Whether the line width matters to this tool.
    pub fn uses_width(self) -> bool {
        matches!(self, Tool::Brush | Tool::Eraser | Tool::Line | Tool::Rectangle | Tool::Ellipse)
    }

    /// Whether this tool can draw soft edges. Rectangles lie on whole pixels.
    pub fn uses_antialias(self) -> bool {
        matches!(self, Tool::Brush | Tool::Eraser | Tool::Line | Tool::Ellipse)
    }

    pub fn uses_shape_style(self) -> bool {
        matches!(self, Tool::Rectangle | Tool::Ellipse)
    }

    pub fn uses_tolerance(self) -> bool {
        matches!(self, Tool::MagicWand | Tool::Fill)
    }

    /// Whether this tool moves what is selected.
    pub fn moves(self) -> bool {
        matches!(self, Tool::MovePixels | Tool::MoveSelection)
    }

    /// Whether this tool draws a new selection.
    pub fn selects(self) -> bool {
        matches!(self, Tool::RectangleSelect | Tool::EllipseSelect | Tool::Lasso | Tool::MagicWand)
    }

    pub fn name(self) -> &'static str {
        match self {
            Tool::RectangleSelect => "Rectangle Select",
            Tool::EllipseSelect => "Ellipse Select",
            Tool::Lasso => "Lasso Select",
            Tool::MagicWand => "Magic Wand",
            Tool::MovePixels => "Move Selected Pixels",
            Tool::MoveSelection => "Move Selection",
            Tool::Pencil => "Pencil",
            Tool::Brush => "Paintbrush",
            Tool::Eraser => "Eraser",
            Tool::Line => "Line",
            Tool::Rectangle => "Rectangle",
            Tool::Ellipse => "Ellipse",
            Tool::Fill => "Paint Bucket",
            Tool::Picker => "Color Picker",
        }
    }
}

/// How rectangles and ellipses are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeStyle {
    /// The outline in the drawing colour.
    Outline,
    /// Filled with the drawing colour.
    Filled,
    /// The outline in the drawing colour, filled with the other one.
    OutlineAndFill,
}

/// How a tool changes the pixels it touches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ink {
    /// Paint over what was there.
    Blend(Rgba),
    /// Replace what was there.
    Replace(Rgba),
    Erase,
}

/// The keys held during a press.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    pub ctrl: bool,
    pub alt: bool,
}

/// A selection being drawn.
struct Selecting {
    before: Option<Selection>,
    trace: Vec<Point>,
    mode: CombineMode,
}

/// Selected pixels being moved.
struct Moving {
    start: Point,
    leave_copy: bool,
    /// Where the pixels were; `None` until the pointer moves, so that a click
    /// does nothing.
    from: Option<Point>,
}

/// A drag in progress.
struct Stroke {
    /// The active layer as it was when the drag began.
    base: Image,
    /// How much of each pixel the stroke covers so far, 255 being all of it.
    painted: Vec<u8>,
    start: Point,
    last: Point,
    color: Rgba,
    other: Rgba,
}

pub struct Editor {
    pub doc: Document,
    pub tool: Tool,
    pub primary: Rgba,
    pub secondary: Rgba,
    /// Brush and outline width in pixels.
    pub width: u32,
    pub shape_style: ShapeStyle,
    /// Whether edges are soft.
    pub antialias: bool,
    /// Paint bucket tolerance, in percent.
    pub tolerance: u8,
    /// What the selection tools do, unless a key says otherwise.
    pub combine: CombineMode,
    stroke: Option<Stroke>,
    selecting: Option<Selecting>,
    moving: Option<Moving>,
}

impl Editor {
    pub fn new(doc: Document) -> Editor {
        Editor {
            doc,
            tool: Tool::Brush,
            primary: Rgba::BLACK,
            secondary: Rgba::WHITE,
            width: 2,
            shape_style: ShapeStyle::Outline,
            antialias: true,
            tolerance: 50,
            combine: CombineMode::Replace,
            stroke: None,
            selecting: None,
            moving: None,
        }
    }

    pub fn swap_colors(&mut self) {
        std::mem::swap(&mut self.primary, &mut self.secondary);
    }

    /// A button press at image pixel `p`. The secondary (right) button
    /// paints with the secondary colour.
    pub fn press(&mut self, p: Point, secondary: bool) {
        self.press_with(p, secondary, Keys::default());
    }

    /// The same, with keys held: they change how selections combine, and Ctrl
    /// leaves a copy of moved pixels.
    pub fn press_with(&mut self, p: Point, secondary: bool, keys: Keys) {
        let (color, other) = if secondary { (self.secondary, self.primary) } else { (self.primary, self.secondary) };
        match self.tool {
            Tool::Picker => {
                if let Some(c) = self.doc.active_image().get(p.0, p.1) {
                    *(if secondary { &mut self.secondary } else { &mut self.primary }) = c;
                }
            }
            Tool::Fill => {
                let points = raster::flood(self.doc.active_image(), p, self.tolerance, self.doc.selection());
                if !points.is_empty() {
                    self.doc.checkpoint();
                    let image = self.doc.active_image_mut();
                    for (x, y) in points {
                        let i = image.index(x, y).expect("flood stays inside");
                        image.pixels_mut()[i] = color.over(image.pixels()[i]);
                    }
                }
            }
            Tool::MovePixels => self.moving = Some(Moving { start: p, leave_copy: keys.ctrl, from: None }),
            tool if tool.selects() || tool.moves() => {
                let mode = CombineMode::from_keys(keys.ctrl, keys.alt, secondary).unwrap_or(self.combine);
                let selecting = Selecting { before: self.doc.selection().cloned(), trace: vec![p], mode };
                if tool == Tool::MagicWand {
                    let points = raster::flood(self.doc.active_image(), p, self.tolerance, None);
                    self.doc.select(self.combined(&selecting, points));
                } else {
                    self.selecting = Some(selecting);
                }
            }
            _ => {
                self.doc.checkpoint();
                let base = self.doc.active_image().clone();
                let painted = vec![0; base.pixels().len()];
                self.stroke = Some(Stroke { base, painted, start: p, last: p, color, other });
                self.draw(p);
            }
        }
    }

    /// The pointer moved to `p` with the button held.
    pub fn drag(&mut self, p: Point) {
        if let Some(mut selecting) = self.selecting.take() {
            selecting.trace.push(p);
            self.doc.show_selection(self.drawn_selection(&selecting));
            self.selecting = Some(selecting);
        } else if let Some(mut moving) = self.moving.take() {
            let (dx, dy) = (p.0 - moving.start.0, p.1 - moving.start.1);
            if moving.from.is_none() && (dx, dy) != (0, 0) {
                self.doc.lift(moving.leave_copy);
                moving.from = self.doc.lifted_at();
            }
            if let Some(from) = moving.from {
                self.doc.move_lifted((from.0 + dx, from.1 + dy));
            }
            self.moving = Some(moving);
        } else if self.stroke.is_some() {
            self.draw(p);
        }
    }

    pub fn release(&mut self) {
        if let Some(selecting) = self.selecting.take() {
            let drawn = self.drawn_selection(&selecting);
            self.doc.show_selection(selecting.before);
            self.doc.select(drawn);
        }
        self.moving = None;
        self.stroke = None;
    }

    /// Moves what is selected by (dx, dy), as the arrow keys do. Returns
    /// whether the chosen tool moves anything.
    pub fn nudge(&mut self, dx: i32, dy: i32) -> bool {
        if self.tool.moves() {
            self.press((0, 0), false);
            self.drag((dx, dy));
            self.release();
        }
        self.tool.moves()
    }

    /// The selection that the drag so far makes.
    fn drawn_selection(&self, selecting: &Selecting) -> Option<Selection> {
        let (from, to) = (selecting.trace[0], selecting.trace[selecting.trace.len() - 1]);
        if self.tool == Tool::MoveSelection {
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            if (dx, dy) == (0, 0) {
                return selecting.before.clone();
            }
            let everything = || Selection::full(self.doc.width(), self.doc.height());
            return selecting.before.clone().unwrap_or_else(everything).shifted(dx, dy);
        }
        let boxed = |shape| {
            let (outline, inside) = raster::shape(shape, from, to, 1);
            outline.into_iter().chain(inside).collect()
        };
        let points = match self.tool {
            // A click selects nothing.
            _ if selecting.trace.len() == 1 => Vec::new(),
            Tool::RectangleSelect => boxed(Shape::Rectangle),
            Tool::EllipseSelect => boxed(Shape::Ellipse),
            _ => raster::polygon(&selecting.trace, self.doc.width(), self.doc.height()),
        };
        self.combined(selecting, points)
    }

    fn combined(&self, selecting: &Selecting, points: Vec<Point>) -> Option<Selection> {
        let new = Selection::from_points(self.doc.width(), self.doc.height(), points);
        let before = selecting.before.as_ref();
        // Combining with nothing leaves the selection as it was.
        if new.is_empty() && selecting.mode != CombineMode::Replace {
            return before.cloned();
        }
        new.combine(before, selecting.mode)
    }

    fn draw(&mut self, p: Point) {
        let Some(mut stroke) = self.stroke.take() else { return };
        let ink = Ink::Blend(stroke.color);
        match self.tool {
            Tool::Pencil => {
                let color = stroke.color;
                self.paint_line(&mut stroke, p, 1, Ink::Replace(color));
            }
            Tool::Brush => self.paint_line(&mut stroke, p, self.width, ink),
            Tool::Eraser => self.paint_line(&mut stroke, p, self.width, Ink::Erase),
            _ => {
                // Shapes are drawn afresh from the start point on every move.
                *self.doc.active_image_mut() = stroke.base.clone();
                stroke.painted.fill(0);
                match self.tool {
                    Tool::Line => {
                        stroke.last = stroke.start;
                        self.paint_line(&mut stroke, p, self.width, ink);
                    }
                    Tool::Rectangle => self.paint_shape(&stroke, Shape::Rectangle, p),
                    _ => self.paint_shape(&stroke, Shape::Ellipse, p),
                }
            }
        }
        stroke.last = p;
        self.stroke = Some(stroke);
    }

    fn paint_line(&mut self, stroke: &mut Stroke, to: Point, width: u32, ink: Ink) {
        if self.antialias && self.tool.uses_antialias() {
            let size = (self.doc.width(), self.doc.height());
            self.plot(stroke, raster::smooth_line(stroke.last, to, width, size), ink);
            return;
        }
        let tip = raster::tip(width);
        for (x, y) in raster::line(stroke.last, to) {
            self.plot(stroke, tip.iter().map(|(dx, dy)| ((x + dx, y + dy), 255)), ink);
        }
    }

    fn paint_shape(&mut self, stroke: &Stroke, shape: Shape, to: Point) {
        // Every pixel, with how much outline and how much inside is in it.
        let points = if self.antialias && shape == Shape::Ellipse {
            raster::smooth_ellipse(stroke.start, to, self.width)
        } else {
            let (outline, inside) = raster::shape(shape, stroke.start, to, self.width);
            let outline = outline.into_iter().map(|p| (p, 255, 0));
            outline.chain(inside.into_iter().map(|p| (p, 0, 255))).collect()
        };
        let (style, color, other) = (self.shape_style, stroke.color, stroke.other);
        let (image, selection) = self.doc.paintable();
        for ((x, y), line, inside) in points {
            let Some(i) = image.index(x, y) else { continue };
            if selection.is_some_and(|s| !s.mask()[i]) {
                continue;
            }
            let below = stroke.base.pixels()[i];
            image.pixels_mut()[i] = match style {
                ShapeStyle::Outline => color.with_opacity(line).over(below),
                ShapeStyle::Filled => color.with_opacity(line + inside).over(below),
                ShapeStyle::OutlineAndFill => {
                    // The fill takes its share of what the outline leaves free.
                    let free = 255 - u32::from(line);
                    let fill = (u32::from(inside) * 255).checked_div(free).unwrap_or(0) as u8;
                    color.with_opacity(line).over(other.with_opacity(fill).over(below))
                }
            };
        }
    }

    /// Paints each point as far as it is covered: 255 is completely.
    fn plot(&mut self, stroke: &mut Stroke, points: impl IntoIterator<Item = (Point, u8)>, ink: Ink) {
        let (image, selection) = self.doc.paintable();
        for ((x, y), covered) in points {
            let Some(i) = image.index(x, y) else { continue };
            // The most that any part of the stroke covers counts, so that
            // parts that overlap do not show.
            if stroke.painted[i] >= covered || selection.is_some_and(|s| !s.mask()[i]) {
                continue;
            }
            stroke.painted[i] = covered;
            let below = stroke.base.pixels()[i];
            image.pixels_mut()[i] = match ink {
                Ink::Blend(c) => c.with_opacity(covered).over(below),
                Ink::Replace(c) => c,
                Ink::Erase if covered == 255 => Rgba::TRANSPARENT,
                Ink::Erase => below.with_opacity(255 - covered),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgba = Rgba::new(255, 0, 0, 255);
    const HALF_RED: Rgba = Rgba::new(255, 0, 0, 128);
    const BLUE: Rgba = Rgba::new(0, 0, 255, 255);

    fn editor(tool: Tool) -> Editor {
        let mut e = Editor::new(Document::new(8, 8));
        e.tool = tool;
        e.primary = RED;
        e.secondary = BLUE;
        e.width = 1;
        e.antialias = false;
        e
    }

    fn at(e: &Editor, x: i32, y: i32) -> Rgba {
        e.doc.active_image().get(x, y).unwrap()
    }

    fn count(e: &Editor, c: Rgba) -> usize {
        e.doc.active_image().pixels().iter().filter(|p| **p == c).count()
    }

    #[test]
    fn defaults() {
        let e = Editor::new(Document::new(1, 1));
        assert_eq!((e.tool, e.primary, e.secondary), (Tool::Brush, Rgba::BLACK, Rgba::WHITE));
        assert_eq!((e.width, e.shape_style, e.tolerance), (2, ShapeStyle::Outline, 50));
        assert!(e.antialias);
    }

    #[test]
    fn tool_names() {
        let names: Vec<_> = Tool::ALL.iter().map(|t| t.name()).collect();
        assert_eq!(
            names,
            [
                "Rectangle Select",
                "Ellipse Select",
                "Lasso Select",
                "Magic Wand",
                "Move Selected Pixels",
                "Move Selection",
                "Pencil",
                "Paintbrush",
                "Eraser",
                "Line",
                "Rectangle",
                "Ellipse",
                "Paint Bucket",
                "Color Picker"
            ]
        );
    }

    #[test]
    fn swap_colors() {
        let mut e = editor(Tool::Brush);
        e.swap_colors();
        assert_eq!((e.primary, e.secondary), (BLUE, RED));
    }

    #[test]
    fn brush_draws_a_connected_stroke_as_one_undo_step() {
        let mut e = editor(Tool::Brush);
        e.press((1, 1), false);
        e.drag((5, 1));
        e.drag((5, 4));
        e.release();
        assert_eq!(count(&e, RED), 8);
        assert_eq!(at(&e, 3, 1), RED);
        assert_eq!(at(&e, 5, 3), RED);
        e.doc.undo();
        assert_eq!(count(&e, RED), 0);
        assert!(!e.doc.can_undo());
    }

    #[test]
    fn brush_width_and_secondary_button() {
        let mut e = editor(Tool::Brush);
        e.width = 3;
        e.press((4, 4), true);
        assert_eq!(count(&e, BLUE), 9);
    }

    #[test]
    fn translucent_brush_does_not_build_up_within_a_stroke() {
        let mut e = editor(Tool::Brush);
        e.primary = HALF_RED;
        e.width = 3;
        e.press((3, 3), false);
        e.drag((4, 3));
        e.drag((3, 3));
        let mixed = HALF_RED.over(Rgba::WHITE);
        assert_eq!(at(&e, 3, 3), mixed);
        assert_eq!(count(&e, mixed), 12);
        e.release();
        e.press((3, 3), false);
        assert_eq!(at(&e, 3, 3), HALF_RED.over(mixed));
    }

    #[test]
    fn pencil_is_one_pixel_and_replaces() {
        let mut e = editor(Tool::Pencil);
        e.primary = HALF_RED;
        e.width = 5;
        e.press((2, 2), false);
        e.drag((2, 3));
        assert_eq!(count(&e, HALF_RED), 2);
    }

    #[test]
    fn eraser_makes_pixels_transparent() {
        let mut e = editor(Tool::Eraser);
        e.width = 2;
        e.press((0, 0), false);
        assert_eq!(count(&e, Rgba::TRANSPARENT), 4);
    }

    #[test]
    fn drag_without_press_does_nothing() {
        let mut e = editor(Tool::Brush);
        e.drag((1, 1));
        e.release();
        e.drag((2, 2));
        assert_eq!(count(&e, RED), 0);
        assert!(!e.doc.can_undo());
    }

    #[test]
    fn painting_off_the_canvas_is_clipped() {
        let mut e = editor(Tool::Brush);
        e.press((-3, 2), false);
        e.drag((2, 2));
        assert_eq!(count(&e, RED), 3);
    }

    #[test]
    fn line_follows_the_pointer_from_the_start() {
        let mut e = editor(Tool::Line);
        e.press((0, 0), false);
        e.drag((7, 0));
        e.drag((7, 7));
        e.release();
        assert_eq!(count(&e, RED), 8);
        assert_eq!((at(&e, 4, 4), at(&e, 7, 7)), (RED, RED));
        assert_eq!((at(&e, 4, 0), at(&e, 0, 7)), (Rgba::WHITE, Rgba::WHITE));
        assert_eq!(e.doc.undo_steps(), 1);
    }

    #[test]
    fn rectangle_outline_is_redrawn_while_dragging() {
        let mut e = editor(Tool::Rectangle);
        e.press((1, 1), false);
        e.drag((6, 6));
        e.drag((3, 3));
        assert_eq!(count(&e, RED), 8);
        assert_eq!(at(&e, 2, 2), Rgba::WHITE);
    }

    #[test]
    fn rectangle_keeps_its_corners() {
        let mut e = editor(Tool::Rectangle);
        e.press((1, 1), false);
        e.drag((6, 6));
        assert_eq!(count(&e, RED), 20);
        assert_eq!((at(&e, 1, 1), at(&e, 6, 6)), (RED, RED));
    }

    #[test]
    fn dragging_after_release_paints_nothing() {
        let mut e = editor(Tool::Brush);
        e.press((0, 0), false);
        e.release();
        e.drag((5, 0));
        assert_eq!(count(&e, RED), 1);
    }

    #[test]
    fn filled_shapes() {
        let mut e = editor(Tool::Rectangle);
        e.shape_style = ShapeStyle::Filled;
        e.press((1, 1), false);
        e.drag((3, 3));
        assert_eq!(count(&e, RED), 9);
        let mut e = editor(Tool::Rectangle);
        e.shape_style = ShapeStyle::OutlineAndFill;
        e.press((1, 1), true);
        e.drag((3, 3));
        assert_eq!((count(&e, BLUE), count(&e, RED)), (8, 1));
    }

    #[test]
    fn ellipse_leaves_corners() {
        let mut e = editor(Tool::Ellipse);
        e.shape_style = ShapeStyle::Filled;
        e.press((0, 0), false);
        e.drag((6, 6));
        assert_eq!(count(&e, RED), 37);
        assert_eq!(at(&e, 0, 0), Rgba::WHITE);
    }

    #[test]
    fn fill_paints_the_connected_area() {
        let mut e = editor(Tool::Pencil);
        e.press((0, 3), false);
        e.drag((7, 3));
        e.release();
        e.tool = Tool::Fill;
        e.primary = BLUE;
        e.press((0, 0), false);
        e.release();
        assert_eq!(count(&e, BLUE), 24);
        assert_eq!(e.doc.undo_steps(), 2);
        e.press((9, 9), false);
        assert_eq!(e.doc.undo_steps(), 2);
    }

    #[test]
    fn fill_blends_and_respects_tolerance() {
        let mut e = editor(Tool::Fill);
        e.doc.active_image_mut().set(0, 0, Rgba::new(250, 250, 250, 255));
        e.tolerance = 0;
        e.primary = HALF_RED;
        e.press((1, 1), false);
        assert_eq!(count(&e, HALF_RED.over(Rgba::WHITE)), 63);
    }

    #[test]
    fn picker_takes_the_colour_without_an_undo_step() {
        let mut e = editor(Tool::Pencil);
        e.press((2, 2), false);
        e.release();
        e.tool = Tool::Picker;
        e.primary = BLUE;
        e.press((2, 2), false);
        assert_eq!(e.primary, RED);
        e.press((0, 0), true);
        assert_eq!(e.secondary, Rgba::WHITE);
        e.press((20, 0), true);
        assert_eq!(e.secondary, Rgba::WHITE);
        e.drag((0, 0));
        assert_eq!(e.doc.undo_steps(), 1);
    }

    #[test]
    fn tools_paint_on_the_active_layer() {
        let mut e = editor(Tool::Brush);
        e.doc.add_layer();
        e.press((0, 0), false);
        assert_eq!(e.doc.layers()[1].image.get(0, 0), Some(RED));
        assert_eq!(e.doc.layers()[0].image.get(0, 0), Some(Rgba::WHITE));
    }

    #[test]
    fn tools_know_which_options_they_use() {
        let using = |f: fn(Tool) -> bool| Tool::ALL.into_iter().filter(|t| f(*t)).collect::<Vec<_>>();
        assert_eq!(using(Tool::uses_width), [Tool::Brush, Tool::Eraser, Tool::Line, Tool::Rectangle, Tool::Ellipse]);
        assert_eq!(using(Tool::uses_antialias), [Tool::Brush, Tool::Eraser, Tool::Line, Tool::Ellipse]);
        assert_eq!(using(Tool::uses_shape_style), [Tool::Rectangle, Tool::Ellipse]);
        assert_eq!(using(Tool::uses_tolerance), [Tool::MagicWand, Tool::Fill]);
        assert_eq!(using(Tool::selects), [Tool::RectangleSelect, Tool::EllipseSelect, Tool::Lasso, Tool::MagicWand]);
    }

    fn selected(e: &Editor) -> Vec<Point> {
        let Some(s) = e.doc.selection() else { return Vec::new() };
        (0..8).flat_map(|y| (0..8).map(move |x| (x, y))).filter(|p| s.contains(*p)).collect()
    }

    fn drag(e: &mut Editor, trace: &[Point], secondary: bool, keys: Keys) {
        e.press_with(trace[0], secondary, keys);
        trace[1..].iter().for_each(|p| e.drag(*p));
        e.release();
    }

    const PLAIN: Keys = Keys { ctrl: false, alt: false };
    const CTRL: Keys = Keys { ctrl: true, alt: false };
    const ALT: Keys = Keys { ctrl: false, alt: true };

    #[test]
    fn rectangle_select_includes_both_corners() {
        let mut e = editor(Tool::RectangleSelect);
        drag(&mut e, &[(3, 2), (7, 7), (1, 1)], false, PLAIN);
        assert_eq!(selected(&e), [(1, 1), (2, 1), (3, 1), (1, 2), (2, 2), (3, 2)]);
        assert_eq!(e.doc.undo_steps(), 1);
        assert_eq!(count(&e, Rgba::WHITE), 64, "selecting paints nothing");
    }

    #[test]
    fn selection_shows_while_dragging() {
        let mut e = editor(Tool::RectangleSelect);
        e.press((0, 0), false);
        e.drag((1, 0));
        assert_eq!(selected(&e), [(0, 0), (1, 0)]);
        e.drag((0, 0));
        e.drag((2, 0));
        assert_eq!(selected(&e), [(0, 0), (1, 0), (2, 0)]);
        assert_eq!(e.doc.undo_steps(), 0);
        e.release();
        assert_eq!(e.doc.undo_steps(), 1);
        e.doc.undo();
        assert_eq!(selected(&e), []);
    }

    #[test]
    fn ellipse_select_leaves_the_corners_out() {
        let mut e = editor(Tool::EllipseSelect);
        drag(&mut e, &[(0, 0), (7, 7)], false, PLAIN);
        let s = selected(&e);
        assert!(s.contains(&(4, 4)) && s.contains(&(0, 4)) && !s.contains(&(0, 0)) && !s.contains(&(7, 7)));
    }

    #[test]
    fn lasso_follows_the_whole_trace() {
        let mut e = editor(Tool::Lasso);
        drag(&mut e, &[(0, 0), (2, 0), (2, 2), (0, 2)], false, PLAIN);
        assert_eq!(selected(&e), [(0, 0), (1, 0), (0, 1), (1, 1)]);
    }

    #[test]
    fn magic_wand_selects_similar_pixels_at_once() {
        let mut e = editor(Tool::MagicWand);
        e.tolerance = 0;
        for y in 0..8 {
            e.doc.active_image_mut().set(2, y, RED);
        }
        e.press((0, 0), false);
        assert_eq!(selected(&e).len(), 16);
        e.release();
        assert_eq!(e.doc.undo_steps(), 1);
        // It looks past the selection it already has.
        e.press_with((5, 5), false, CTRL);
        assert_eq!(selected(&e).len(), 56);
    }

    #[test]
    fn a_click_deselects() {
        let mut e = editor(Tool::RectangleSelect);
        drag(&mut e, &[(0, 0), (1, 1)], false, PLAIN);
        drag(&mut e, &[(5, 5)], false, PLAIN);
        assert_eq!(selected(&e), []);
        assert_eq!(e.doc.undo_steps(), 2);
        drag(&mut e, &[(5, 5)], false, PLAIN);
        assert_eq!(e.doc.undo_steps(), 2);
    }

    #[test]
    fn a_click_or_miss_while_combining_changes_nothing() {
        let mut e = editor(Tool::RectangleSelect);
        drag(&mut e, &[(0, 0), (1, 0)], false, PLAIN);
        drag(&mut e, &[(5, 5)], false, CTRL);
        drag(&mut e, &[(20, 20), (25, 25)], true, ALT);
        assert_eq!(selected(&e), [(0, 0), (1, 0)]);
        assert_eq!(e.doc.undo_steps(), 1);
    }

    #[test]
    fn keys_win_from_the_chosen_combine_mode() {
        let mut e = editor(Tool::RectangleSelect);
        drag(&mut e, &[(0, 0), (1, 0)], false, PLAIN);
        drag(&mut e, &[(1, 0), (2, 0)], false, ALT);
        assert_eq!(selected(&e), [(0, 0)]);
        e.combine = CombineMode::Union;
        drag(&mut e, &[(2, 0), (3, 0)], false, PLAIN);
        assert_eq!(selected(&e), [(0, 0), (2, 0), (3, 0)]);
    }

    #[test]
    fn painting_stays_inside_the_selection() {
        for (tool, painted) in [(Tool::Pencil, 2), (Tool::Brush, 2), (Tool::Line, 2), (Tool::Fill, 4)] {
            let mut e = editor(Tool::RectangleSelect);
            drag(&mut e, &[(2, 2), (3, 3)], false, PLAIN);
            e.tool = tool;
            drag(&mut e, &[(2, 2), (7, 2)], false, PLAIN);
            assert_eq!(count(&e, RED), painted, "{tool:?}");
        }
        let mut e = editor(Tool::RectangleSelect);
        drag(&mut e, &[(2, 2), (3, 3)], false, PLAIN);
        e.tool = Tool::Fill;
        e.press((0, 0), false);
        assert_eq!(count(&e, RED), 0, "a fill outside the selection");
    }

    fn reds(e: &Editor) -> Vec<Point> {
        (0..8)
            .flat_map(|y| (0..8).map(move |x| (x, y)))
            .filter(|p| e.doc.active_image().get(p.0, p.1) == Some(RED))
            .collect()
    }

    fn with_red_dot_selected(tool: Tool) -> Editor {
        let mut e = editor(Tool::RectangleSelect);
        e.doc.active_image_mut().set(1, 1, RED);
        drag(&mut e, &[(1, 1), (2, 1)], false, PLAIN);
        e.tool = tool;
        e
    }

    #[test]
    fn move_pixels_takes_the_selection_along() {
        let mut e = with_red_dot_selected(Tool::MovePixels);
        drag(&mut e, &[(5, 5), (6, 6), (7, 7)], false, PLAIN);
        assert_eq!((reds(&e), selected(&e)), (vec![(3, 3)], vec![(3, 3), (4, 3)]));
        assert_eq!(e.doc.undo_steps(), 2, "one for the whole drag");
        drag(&mut e, &[(0, 0), (-1, 0)], false, PLAIN);
        assert_eq!((reds(&e), selected(&e)), (vec![(2, 3)], vec![(2, 3), (3, 3)]));
        assert_eq!(e.doc.undo_steps(), 3);
    }

    #[test]
    fn move_pixels_with_ctrl_leaves_a_copy() {
        let mut e = with_red_dot_selected(Tool::MovePixels);
        drag(&mut e, &[(5, 5), (5, 6)], false, CTRL);
        assert_eq!(reds(&e), [(1, 1), (1, 2)]);
    }

    #[test]
    fn a_click_moves_nothing() {
        for tool in [Tool::MovePixels, Tool::MoveSelection] {
            let mut e = editor(tool);
            drag(&mut e, &[(5, 5)], false, PLAIN);
            drag(&mut e, &[(5, 5), (5, 5)], false, PLAIN);
            assert_eq!((e.doc.undo_steps(), selected(&e).len()), (0, 0), "{tool:?}");
        }
    }

    #[test]
    fn move_selection_leaves_the_pixels() {
        let mut e = with_red_dot_selected(Tool::MoveSelection);
        drag(&mut e, &[(5, 5), (0, 0), (6, 7)], false, PLAIN);
        assert_eq!((reds(&e), selected(&e)), (vec![(1, 1)], vec![(2, 3), (3, 3)]));
        assert_eq!(e.doc.undo_steps(), 2);
        let mut e = editor(Tool::MoveSelection);
        drag(&mut e, &[(0, 0), (6, 7)], false, PLAIN);
        assert_eq!(selected(&e), [(6, 7), (7, 7)], "without a selection it moves all of it");
    }

    #[test]
    fn nudging_works_with_the_move_tools_only() {
        let mut e = with_red_dot_selected(Tool::MovePixels);
        assert!(e.nudge(2, 1));
        assert_eq!(reds(&e), [(3, 2)]);
        e.tool = Tool::MoveSelection;
        assert!(e.nudge(-1, 0));
        assert_eq!((reds(&e), selected(&e)), (vec![(3, 2)], vec![(2, 2), (3, 2)]));
        e.tool = Tool::Brush;
        assert!(!e.nudge(1, 0));
        assert_eq!(e.doc.undo_steps(), 3);
    }

    fn smooth(tool: Tool, width: u32) -> Editor {
        let mut e = editor(tool);
        e.antialias = true;
        e.width = width;
        e
    }

    fn faint(c: Rgba, coverage: u8, below: Rgba) -> Rgba {
        c.with_opacity(coverage).over(below)
    }

    #[test]
    fn smooth_strokes_have_soft_edges() {
        for tool in [Tool::Brush, Tool::Line] {
            let mut e = smooth(tool, 3);
            drag(&mut e, &[(3, 3), (4, 3)], false, PLAIN);
            assert_eq!((at(&e, 3, 3), at(&e, 3, 2)), (RED, RED), "{tool:?}");
            assert_eq!(at(&e, 2, 2), faint(RED, 149, Rgba::WHITE), "{tool:?}");
        }
        let mut e = smooth(Tool::Eraser, 3);
        e.press((3, 3), false);
        assert_eq!((at(&e, 3, 3).a, at(&e, 2, 2).a), (0, 255 - 149));
    }

    #[test]
    fn smooth_strokes_do_not_build_up() {
        let mut once = smooth(Tool::Brush, 2);
        once.primary = HALF_RED;
        drag(&mut once, &[(1, 1), (5, 4)], false, PLAIN);
        let mut twice = smooth(Tool::Brush, 2);
        twice.primary = HALF_RED;
        drag(&mut twice, &[(1, 1), (5, 4), (1, 1), (5, 4)], false, PLAIN);
        assert_eq!(once.doc.active_image(), twice.doc.active_image());
    }

    #[test]
    fn smooth_strokes_and_ellipses_stay_inside_the_selection() {
        for tool in [Tool::Brush, Tool::Ellipse] {
            let mut e = smooth(tool, 3);
            e.doc.select(Some(Selection::from_points(8, 8, [(3, 3)])));
            drag(&mut e, &[(3, 3), (6, 6)], false, PLAIN);
            assert_eq!(count(&e, Rgba::WHITE), 63, "{tool:?}");
        }
    }

    #[test]
    fn smooth_ellipse_styles() {
        for (style, edge, middle) in [
            (ShapeStyle::Outline, faint(RED, 211, Rgba::WHITE), Rgba::WHITE),
            (ShapeStyle::Filled, RED, RED),
            // Where outline and fill meet, nothing of the picture shows.
            (ShapeStyle::OutlineAndFill, faint(RED, 211, BLUE), BLUE),
        ] {
            let mut e = smooth(Tool::Ellipse, 1);
            e.shape_style = style;
            drag(&mut e, &[(0, 0), (7, 7), (6, 6)], false, PLAIN);
            assert_eq!((at(&e, 1, 1), at(&e, 3, 3)), (edge, middle), "{style:?}");
            assert_eq!(at(&e, 1, 0), faint(RED, 101, Rgba::WHITE), "{style:?}");
            assert_eq!(at(&e, 0, 0), Rgba::WHITE, "{style:?}");
        }
    }
}
