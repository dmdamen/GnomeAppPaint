//! The painting tools: what a press, drag and release on the canvas does.

use crate::color::Rgba;
use crate::curve::Curve;
use crate::document::Document;
use crate::gradient::{self, GradientKind};
use crate::image::Image;
use crate::raster::{self, Point, Shape, Spot, to_spot};
use crate::selection::{CombineMode, Selection};
use crate::text::{TextBuffer, TextLook};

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
    CloneStamp,
    Recolor,
    Text,
    Line,
    Rectangle,
    RoundedRectangle,
    Ellipse,
    Fill,
    Gradient,
    Picker,
}

impl Tool {
    pub const ALL: [Tool; 19] = [
        Tool::RectangleSelect,
        Tool::EllipseSelect,
        Tool::Lasso,
        Tool::MagicWand,
        Tool::MovePixels,
        Tool::MoveSelection,
        Tool::Pencil,
        Tool::Brush,
        Tool::Eraser,
        Tool::CloneStamp,
        Tool::Recolor,
        Tool::Text,
        Tool::Line,
        Tool::Rectangle,
        Tool::RoundedRectangle,
        Tool::Ellipse,
        Tool::Fill,
        Tool::Gradient,
        Tool::Picker,
    ];

    /// Whether the line width matters to this tool.
    pub fn uses_width(self) -> bool {
        matches!(self, Tool::Brush | Tool::Eraser | Tool::CloneStamp | Tool::Recolor | Tool::Line)
            || self.uses_shape_style()
    }

    /// Whether this tool can draw soft edges. Rectangles lie on whole pixels.
    pub fn uses_antialias(self) -> bool {
        self == Tool::Text || self.uses_width() && self != Tool::Rectangle
    }

    pub fn uses_shape_style(self) -> bool {
        matches!(self, Tool::Rectangle | Tool::RoundedRectangle | Tool::Ellipse)
    }

    pub fn uses_tolerance(self) -> bool {
        matches!(self, Tool::MagicWand | Tool::Recolor | Tool::Fill)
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
            Tool::CloneStamp => "Clone Stamp",
            Tool::Recolor => "Recolor",
            Tool::Text => "Text",
            Tool::Line => "Line / Curve",
            Tool::Rectangle => "Rectangle",
            Tool::RoundedRectangle => "Rounded Rectangle",
            Tool::Ellipse => "Ellipse",
            Tool::Fill => "Paint Bucket",
            Tool::Gradient => "Gradient",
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
    /// Copy what the stroke has as its source.
    Clone,
    /// Turn shades of one color into those of another.
    Recolor {
        from: Rgba,
        to: Rgba,
        tolerance: u32,
    },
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

/// Where the clone stamp copies from.
#[derive(Clone, Copy)]
struct CloneSource {
    /// The id of the layer.
    layer: u64,
    at: Point,
    /// From what is painted to what it copies; `None` until the first stroke.
    offset: Option<Point>,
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
    /// For the clone stamp: an image, and how far off it copies from that.
    source: Option<(Image, Point)>,
}

/// The corner nearest to `p` that makes a square with `from`.
fn square(from: Point, p: Point) -> Point {
    let (dx, dy) = (p.0 - from.0, p.1 - from.1);
    let side = dx.abs().min(dy.abs());
    (from.0 + side * dx.signum(), from.1 + side * dy.signum())
}

/// `p` turned around `center` to a whole number of steps of 15 degrees.
fn snapped(center: Spot, p: Spot) -> Spot {
    let (dx, dy) = (p.0 - center.0, p.1 - center.1);
    let step = std::f64::consts::PI / 12.0;
    let (sin, cos) = ((dy.atan2(dx) / step).round() * step).sin_cos();
    let length = dx.hypot(dy);
    (center.0 + length * cos, center.1 + length * sin)
}

/// What the pointer does to a figure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hold {
    Nothing,
    /// Draws it: the end follows the pointer.
    End,
    Handle(usize),
}

/// A line or gradient. It can be changed by its handles until something else
/// happens to the picture, which already shows it.
struct Figure {
    tool: Tool,
    /// The active layer without it.
    base: Image,
    /// The ends, and for a line two places between them.
    points: Vec<Spot>,
    /// How a line bends, once it does.
    curve: Option<Curve>,
    /// How it will, if the handle being held is the first one to move.
    bends: Curve,
    /// Whether the secondary color comes first.
    swapped: bool,
    hold: Hold,
    /// [`Document::changes`] when it was drawn.
    changes: u64,
}

/// Text being typed. Like a [`Figure`], it ends when something else happens
/// to the picture.
struct Writing {
    /// The active layer without it.
    base: Image,
    /// Where it was clicked: text starts there, or ends, or has its middle.
    at: Point,
    buffer: TextBuffer,
    look: TextLook,
    /// By which it can be moved.
    handle: [Spot; 1],
    /// While it is moved: where the pointer and the text started.
    held: Option<(Point, Point)>,
    /// Whether it has its undo step, which comes with the first letter.
    recorded: bool,
    /// [`Document::changes`] when it was drawn.
    changes: u64,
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
    pub gradient: GradientKind,
    /// Whether gradients change the transparency instead of the colors.
    pub gradient_alpha: bool,
    /// From how far a press still takes a handle, in image pixels.
    pub handle_reach: f64,
    figure: Option<Figure>,
    writing: Option<Writing>,
    clone_source: Option<CloneSource>,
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
            gradient: GradientKind::Linear,
            gradient_alpha: false,
            handle_reach: 8.0,
            figure: None,
            writing: None,
            clone_source: None,
            stroke: None,
            selecting: None,
            moving: None,
        }
    }

    pub fn swap_colors(&mut self) {
        std::mem::swap(&mut self.primary, &mut self.secondary);
        self.update_figure();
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
            Tool::Line | Tool::Gradient => self.press_figure(p, secondary),
            Tool::Text => self.press_text(p, secondary),
            Tool::Picker => {
                if let Some(c) = self.doc.active_image().get(p.0, p.1) {
                    *(if secondary { &mut self.secondary } else { &mut self.primary }) = c;
                }
            }
            Tool::Recolor if keys.ctrl => {
                if let Some(c) = self.doc.active_image().get(p.0, p.1) {
                    let picked = if secondary { &mut self.secondary } else { &mut self.primary };
                    *picked = Rgba { a: picked.a, ..c };
                }
            }
            Tool::CloneStamp if keys.ctrl => {
                self.clone_source = Some(CloneSource { layer: self.doc.active_layer_id(), at: p, offset: None });
            }
            Tool::CloneStamp if self.clone_source().is_none() => {}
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
                let source = self.take_clone_source(p);
                self.stroke = Some(Stroke { base, painted, start: p, last: p, color, other, source });
                self.draw(p);
            }
        }
    }

    /// The pointer moved to `p` with the button held.
    pub fn drag(&mut self, p: Point) {
        self.drag_with(p, false);
    }

    /// The same; `constrained` makes boxes square and turns lines and
    /// gradients in steps of 15 degrees.
    pub fn drag_with(&mut self, p: Point, constrained: bool) {
        if let Some(mut selecting) = self.selecting.take() {
            let boxed = matches!(self.tool, Tool::RectangleSelect | Tool::EllipseSelect);
            selecting.trace.push(if constrained && boxed { square(selecting.trace[0], p) } else { p });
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
        } else if let Some(stroke) = &self.stroke {
            let to = if constrained && self.tool.uses_shape_style() { square(stroke.start, p) } else { p };
            self.draw(to);
        } else {
            self.drag_figure(to_spot(p), constrained);
            if let Some(Writing { at, held: Some((pointer, start)), .. }) = &mut self.writing {
                *at = (start.0 + p.0 - pointer.0, start.1 + p.1 - pointer.1);
            }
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
        if let Some(writing) = &mut self.writing {
            writing.held = None;
        }
        if let Some(figure) = &mut self.figure {
            figure.hold = Hold::Nothing;
            // Nobody could tell the handles of a dot apart.
            if figure.tool == Tool::Line && figure.points.iter().all(|p| *p == figure.points[0]) {
                self.figure = None;
            }
        }
    }

    /// Another picture, to start with afresh.
    pub fn set_document(&mut self, doc: Document) {
        self.release();
        self.finish_figure();
        self.clone_source = None;
        self.doc = doc;
    }

    /// Where the clone stamp copies from, if that layer still exists.
    pub fn clone_source(&self) -> Option<Point> {
        self.clone_source.filter(|s| self.doc.layer_by_id(s.layer).is_some()).map(|s| s.at)
    }

    /// What a clone stamp stroke that starts at `p` copies, and how far off.
    fn take_clone_source(&mut self, p: Point) -> Option<(Image, Point)> {
        let source = self.clone_source.as_mut().filter(|_| self.tool == Tool::CloneStamp)?;
        let offset = *source.offset.get_or_insert((source.at.0 - p.0, source.at.1 - p.1));
        Some((self.doc.layer_by_id(source.layer)?.image.clone(), offset))
    }

    // Figures with handles ----------------------------------------------------

    /// The figure, if it can still be changed.
    fn current_figure(&self) -> Option<&Figure> {
        self.figure.as_ref().filter(|f| f.tool == self.tool && f.changes == self.doc.changes())
    }

    /// Where the handles are that can be dragged now.
    pub fn handles(&self) -> &[Spot] {
        if let Some(writing) = self.current_writing() {
            return if writing.held.is_none() { &writing.handle } else { &[] };
        }
        self.current_figure().filter(|f| f.hold == Hold::Nothing).map_or(&[], |f| &f.points)
    }

    /// The handle that a press at `p` would take.
    pub fn handle_at(&self, p: Point) -> Option<usize> {
        let p = to_spot(p);
        let distances = self.handles().iter().map(|h| (h.0 - p.0).hypot(h.1 - p.1)).enumerate();
        let near = distances.filter(|(_, d)| *d <= self.handle_reach);
        // Of two in the same place, the last.
        near.rev().min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
    }

    fn press_figure(&mut self, p: Point, secondary: bool) {
        if let (Some(i), Some(figure)) = (self.handle_at(p), &mut self.figure) {
            figure.hold = Hold::Handle(i);
            figure.bends = if secondary { Curve::Bezier } else { Curve::Spline };
            if figure.tool == Tool::Gradient && secondary {
                figure.swapped = !figure.swapped;
                self.update_figure();
            }
            return;
        }
        self.doc.checkpoint();
        self.figure = Some(Figure {
            tool: self.tool,
            base: self.doc.active_image().clone(),
            points: vec![to_spot(p); if self.tool == Tool::Line { 4 } else { 2 }],
            curve: None,
            bends: Curve::Spline,
            swapped: secondary,
            hold: Hold::End,
            changes: self.doc.changes(),
        });
        self.update_figure();
    }

    fn drag_figure(&mut self, p: Spot, constrained: bool) {
        let Some(figure) = &mut self.figure else { return };
        // The point around which it turns.
        let center = match figure.hold {
            Hold::End => Some(figure.points[0]),
            Hold::Handle(i) if figure.tool == Tool::Gradient => Some(figure.points[1 - i]),
            _ => None,
        };
        let p = center.filter(|_| constrained).map_or(p, |center| snapped(center, p));
        match figure.hold {
            Hold::Nothing => return,
            Hold::Handle(i) => {
                figure.points[i] = p;
                if figure.tool == Tool::Line {
                    figure.curve.get_or_insert(figure.bends);
                }
            }
            Hold::End => {
                let (start, end) = (figure.points[0], p);
                let last = figure.points.len() - 1;
                for (i, point) in figure.points.iter_mut().enumerate() {
                    let t = i as f64 / last as f64;
                    *point = (start.0 + (end.0 - start.0) * t, start.1 + (end.1 - start.1) * t);
                }
            }
        }
        self.update_figure();
    }

    /// Draws the figure again, with the settings as they are now. Returns
    /// whether there is one.
    pub fn update_figure(&mut self) -> bool {
        if self.current_writing().is_some() {
            self.paint_text();
            return true;
        }
        if self.current_figure().is_none() {
            return false;
        }
        let Some(figure) = self.figure.take() else { return false };
        *self.doc.active_image_mut() = figure.base.clone();
        let (color, other) =
            if figure.swapped { (self.secondary, self.primary) } else { (self.primary, self.secondary) };
        match figure.tool {
            Tool::Gradient => self.paint_gradient(&figure, color, other),
            _ => self.paint_path(&figure, color),
        }
        self.figure = Some(figure);
        true
    }

    /// Leaves the figure or text as it is, without its handles.
    pub fn finish_figure(&mut self) {
        self.figure = None;
        self.writing = None;
    }

    /// Takes the figure back. Returns whether there was one.
    pub fn cancel_figure(&mut self) -> bool {
        let found = self.current_figure().is_some();
        if found {
            self.doc.undo();
            self.figure = None;
        }
        found
    }

    // Text ----------------------------------------------------------------------

    /// The text, if it can still be changed.
    fn current_writing(&self) -> Option<&Writing> {
        self.writing.as_ref().filter(|w| self.tool == Tool::Text && w.changes == self.doc.changes())
    }

    /// The text being typed.
    pub fn text(&self) -> Option<&TextBuffer> {
        self.current_writing().map(|w| &w.buffer)
    }

    /// The place the text being typed is aligned to.
    pub fn text_at(&self) -> Option<Point> {
        self.current_writing().map(|w| w.at)
    }

    /// What [`Editor::show_text`] got last.
    pub fn text_look(&self) -> Option<&TextLook> {
        self.current_writing().map(|w| &w.look)
    }

    fn press_text(&mut self, p: Point, secondary: bool) {
        let on_handle = self.handle_at(p).is_some();
        if (secondary || on_handle)
            && self.current_writing().is_some()
            && let Some(writing) = &mut self.writing
        {
            writing.held = Some((p, writing.at));
        } else if !secondary {
            self.writing = Some(Writing {
                base: self.doc.active_image().clone(),
                at: p,
                buffer: TextBuffer::default(),
                look: TextLook::default(),
                handle: [to_spot(p)],
                held: None,
                recorded: false,
                changes: self.doc.changes(),
            });
        }
    }

    /// Changes the text being typed with `f`; returns whether there is one.
    /// What it looks like now is for [`Editor::show_text`] to tell.
    pub fn edit_text(&mut self, f: impl FnOnce(&mut TextBuffer)) -> bool {
        if self.current_writing().is_none() {
            return false;
        }
        let Some(writing) = &mut self.writing else { return false };
        f(&mut writing.buffer);
        if !writing.recorded && !writing.buffer.text().is_empty() {
            self.doc.checkpoint();
            writing.recorded = true;
            writing.changes = self.doc.changes();
        }
        true
    }

    /// Draws the text being typed, which looks like this.
    pub fn show_text(&mut self, look: TextLook) {
        if self.current_writing().is_none() {
            return;
        }
        let inside = |v: i32, size: u32| (f64::from(v) + self.handle_reach).clamp(0.0, f64::from(size - 1));
        let corner = look.bounds.1;
        let handle = [(inside(corner.0, self.doc.width()), inside(corner.1, self.doc.height()))];
        if let Some(writing) = &mut self.writing {
            writing.handle = handle;
            writing.look = look;
        }
        self.paint_text();
    }

    fn paint_text(&mut self) {
        let Some(writing) = &self.writing else { return };
        let (image, selection) = self.doc.paintable();
        *image = writing.base.clone();
        for ((x, y), covered) in &writing.look.pixels {
            let Some(i) = image.index(*x, *y) else { continue };
            if selection.is_none_or(|s| s.mask()[i]) {
                let pixel = &mut image.pixels_mut()[i];
                *pixel = self.primary.with_opacity(*covered).over(*pixel);
            }
        }
    }

    fn paint_path(&mut self, figure: &Figure, color: Rgba) {
        let [a, b, c, d] = figure.points[..] else { return };
        let path = figure.curve.map_or_else(|| vec![a, d], |curve| curve.line(&[a, b, c, d]));
        let painted = vec![0; figure.base.pixels().len()];
        let mut stroke = Stroke {
            base: figure.base.clone(),
            painted,
            start: (0, 0),
            last: (0, 0),
            color,
            other: color,
            source: None,
        };
        for (from, to) in path.iter().zip(&path[1..]) {
            self.paint_line(&mut stroke, *from, *to, self.width, Ink::Blend(color));
        }
    }

    fn paint_gradient(&mut self, figure: &Figure, color: Rgba, other: Rgba) {
        let position = gradient::position(self.gradient, figure.points[0], figure.points[1]);
        // For a change of transparency: how much stays at either end. The
        // secondary color counts the other way round.
        let (mut first, mut last) = (self.primary.a, 255 - self.secondary.a);
        if figure.swapped {
            std::mem::swap(&mut first, &mut last);
        }
        let (width, alpha_only) = (self.doc.width() as usize, self.gradient_alpha);
        let (image, selection) = self.doc.paintable();
        for (i, pixel) in image.pixels_mut().iter_mut().enumerate() {
            if selection.is_some_and(|s| !s.mask()[i]) {
                continue;
            }
            let t = position(((i % width) as i32, (i / width) as i32));
            *pixel = if alpha_only {
                let steps = (t * 255.0) as i32;
                let stays = i32::from(first) + (i32::from(last) - i32::from(first)) * steps / 255;
                pixel.with_opacity(stays as u8)
            } else {
                gradient::mix(color, other, t).over(*pixel)
            };
        }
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
        let (last, to) = (to_spot(stroke.last), to_spot(p));
        match self.tool {
            Tool::Pencil => {
                let color = stroke.color;
                self.paint_line(&mut stroke, last, to, 1, Ink::Replace(color));
            }
            Tool::Brush => self.paint_line(&mut stroke, last, to, self.width, ink),
            Tool::Eraser => self.paint_line(&mut stroke, last, to, self.width, Ink::Erase),
            Tool::CloneStamp => {
                self.paint_line(&mut stroke, last, to, self.width, Ink::Clone);
                if let (Some(source), Some((_, offset))) = (&mut self.clone_source, &stroke.source) {
                    source.at = (p.0 + offset.0, p.1 + offset.1);
                }
            }
            Tool::Recolor => {
                let (from, to_color) = (stroke.other, stroke.color);
                // More would also change what has the new color already.
                let tolerance = (u32::from(self.tolerance) * 256 / 100).min(from.difference(to_color));
                let ink = Ink::Recolor { from, to: to_color, tolerance };
                self.paint_line(&mut stroke, last, to, self.width, ink);
            }
            _ => {
                // Shapes are drawn afresh from the start point on every move.
                *self.doc.active_image_mut() = stroke.base.clone();
                match self.tool {
                    Tool::RoundedRectangle => self.paint_shape(&stroke, Shape::RoundedRectangle, p),
                    Tool::Rectangle => self.paint_shape(&stroke, Shape::Rectangle, p),
                    _ => self.paint_shape(&stroke, Shape::Ellipse, p),
                }
            }
        }
        stroke.last = p;
        self.stroke = Some(stroke);
    }

    fn paint_line(&mut self, stroke: &mut Stroke, from: Spot, to: Spot, width: u32, ink: Ink) {
        if self.antialias && self.tool.uses_antialias() {
            let size = (self.doc.width(), self.doc.height());
            self.plot(stroke, raster::smooth_segment(from, to, width, size), ink);
            return;
        }
        let tip = raster::tip(width);
        let pixel = |p: Spot| (p.0.round() as i32, p.1.round() as i32);
        for (x, y) in raster::line(pixel(from), pixel(to)) {
            self.plot(stroke, tip.iter().map(|(dx, dy)| ((x + dx, y + dy), 255)), ink);
        }
    }

    fn paint_shape(&mut self, stroke: &Stroke, shape: Shape, to: Point) {
        // Every pixel, with how much outline and how much inside is in it.
        let points = if self.antialias && self.tool.uses_antialias() {
            raster::smooth_shape(shape, stroke.start, to, self.width)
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
                Ink::Clone => {
                    let copied = stroke.source.as_ref().and_then(|(image, by)| image.get(x + by.0, y + by.1));
                    copied.unwrap_or(Rgba::TRANSPARENT).with_opacity(covered).over(below)
                }
                Ink::Recolor { from, to, tolerance } if below.difference(from) <= tolerance => {
                    below.towards(below.recolored(from, to), covered)
                }
                Ink::Recolor { .. } => below,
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
                "Clone Stamp",
                "Recolor",
                "Text",
                "Line / Curve",
                "Rectangle",
                "Rounded Rectangle",
                "Ellipse",
                "Paint Bucket",
                "Gradient",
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
        assert_eq!(
            using(Tool::uses_width),
            [
                Tool::Brush,
                Tool::Eraser,
                Tool::CloneStamp,
                Tool::Recolor,
                Tool::Line,
                Tool::Rectangle,
                Tool::RoundedRectangle,
                Tool::Ellipse
            ]
        );
        assert_eq!(
            using(Tool::uses_antialias),
            [
                Tool::Brush,
                Tool::Eraser,
                Tool::CloneStamp,
                Tool::Recolor,
                Tool::Text,
                Tool::Line,
                Tool::RoundedRectangle,
                Tool::Ellipse
            ]
        );
        assert_eq!(using(Tool::uses_shape_style), [Tool::Rectangle, Tool::RoundedRectangle, Tool::Ellipse]);
        assert_eq!(using(Tool::uses_tolerance), [Tool::MagicWand, Tool::Recolor, Tool::Fill]);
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

    fn spots(points: &[Point]) -> Vec<Spot> {
        points.iter().map(|p| (f64::from(p.0), f64::from(p.1))).collect()
    }

    /// An editor in which a line from (0, 0) to (6, 0) was just drawn.
    fn with_line() -> Editor {
        let mut e = editor(Tool::Line);
        e.handle_reach = 1.0;
        drag(&mut e, &[(0, 0), (6, 6), (6, 0)], false, PLAIN);
        e
    }

    #[test]
    fn a_line_can_be_bent_by_its_handles() {
        let mut e = with_line();
        assert_eq!(e.handles(), spots(&[(0, 0), (2, 0), (4, 0), (6, 0)]));
        assert_eq!(count(&e, RED), 7);
        drag(&mut e, &[(2, 0), (2, 4)], false, PLAIN);
        assert_eq!(e.handles(), spots(&[(0, 0), (2, 4), (4, 0), (6, 0)]));
        for p in [(0, 0), (2, 4), (4, 0), (6, 0)] {
            assert_eq!(at(&e, p.0, p.1), RED, "{p:?}");
        }
        assert_eq!(at(&e, 2, 0), Rgba::WHITE);
        assert_eq!(e.doc.undo_steps(), 1);
        e.doc.undo();
        assert_eq!(count(&e, Rgba::WHITE), 64);
        assert!(e.handles().is_empty());
    }

    #[test]
    fn the_right_button_makes_a_bezier_curve() {
        let mut e = with_line();
        drag(&mut e, &[(2, 0), (2, 4)], true, PLAIN);
        assert_eq!((at(&e, 0, 0), at(&e, 2, 4), at(&e, 6, 0)), (RED, Rgba::WHITE, RED));
        // It stays one, whatever button comes next.
        drag(&mut e, &[(4, 0), (4, 4)], false, PLAIN);
        assert_eq!((at(&e, 3, 3), at(&e, 2, 4)), (RED, Rgba::WHITE));
    }

    #[test]
    fn a_handle_has_to_be_near() {
        let mut e = with_line();
        assert_eq!(e.handle_at((2, 1)), Some(1));
        assert_eq!(e.handle_at((2, 2)), None);
        e.handle_reach = 9.0;
        assert_eq!(e.handle_at((3, 1)), Some(2), "the last of the nearest");
        assert_eq!(e.handle_at((1, 0)), Some(1));
        e.handle_reach = 1.0;
        // Only clicking a handle changes nothing.
        let before = e.doc.active_image().clone();
        drag(&mut e, &[(2, 1)], false, PLAIN);
        assert_eq!((e.doc.active_image(), e.doc.undo_steps()), (&before, 1));
        drag(&mut e, &[(0, 5), (6, 5)], false, PLAIN);
        assert_eq!((e.doc.undo_steps(), count(&e, RED)), (2, 14), "a second line");
        assert_eq!(e.handles()[0], (0.0, 5.0));
    }

    #[test]
    fn a_dot_has_no_handles() {
        let mut e = editor(Tool::Line);
        drag(&mut e, &[(3, 3)], false, PLAIN);
        assert!(e.handles().is_empty());
        assert_eq!(count(&e, RED), 1);
    }

    #[test]
    fn no_handles_while_drawing() {
        let mut e = editor(Tool::Line);
        e.press((0, 0), false);
        e.drag((6, 0));
        assert!(e.handles().is_empty());
        e.release();
        assert_eq!(e.handles().len(), 4);
        e.press((0, 0), false);
        assert!(e.handles().is_empty());
    }

    #[test]
    fn new_settings_change_the_line_that_has_handles() {
        let mut e = with_line();
        e.width = 3;
        e.primary = BLUE;
        e.update_figure();
        assert_eq!((count(&e, RED), at(&e, 3, 1)), (0, BLUE));
        e.swap_colors();
        assert_eq!(at(&e, 3, 1), e.primary);
        e.finish_figure();
        assert!(e.handles().is_empty());
        e.width = 1;
        e.update_figure();
        assert_eq!(at(&e, 3, 1), e.primary, "it is done");
    }

    #[test]
    fn escape_takes_the_line_back() {
        let mut e = with_line();
        assert!(e.cancel_figure());
        assert_eq!(count(&e, RED), 0);
        assert!(!e.doc.can_undo() && !e.cancel_figure());
    }

    #[test]
    fn other_changes_end_the_line() {
        let changes: [fn(&mut Editor); 6] = [
            |e| e.doc.select_all(),
            |e| e.doc.adjust(|c| c),
            |e| e.doc.preview(|c| c),
            |e| e.doc.set_active(0),
            |e| e.doc.mark_saved(),
            |e| e.tool = Tool::Brush,
        ];
        for (i, change) in changes.into_iter().enumerate() {
            let mut e = editor(Tool::Line);
            e.doc.add_layer();
            drag(&mut e, &[(0, 0), (6, 0)], false, PLAIN);
            e.doc.set_active(1);
            assert_eq!(e.handles().len(), 4, "the same layer");
            change(&mut e);
            assert!(e.handles().is_empty() && e.handle_at((0, 0)).is_none(), "change {i}");
            let before = e.doc.active_image().clone();
            e.width = 5;
            e.update_figure();
            assert_eq!(e.doc.active_image(), &before, "change {i}");
            // Nor does it come back later.
            e.doc.adjust(|c| c);
            assert!(e.handles().is_empty(), "change {i}");
        }
    }

    fn with_gradient(secondary: bool) -> Editor {
        let mut e = editor(Tool::Gradient);
        e.handle_reach = 1.0;
        e.secondary = BLUE;
        drag(&mut e, &[(0, 0), (3, 3), (7, 0)], secondary, PLAIN);
        e
    }

    #[test]
    fn gradient_goes_from_one_color_to_the_other() {
        let e = with_gradient(false);
        for y in 0..8 {
            assert_eq!((at(&e, 0, y), at(&e, 7, y)), (RED, BLUE));
        }
        assert_eq!(at(&e, 3, 0), crate::gradient::mix(RED, BLUE, 3.0 / 7.0));
        assert_eq!(e.handles(), spots(&[(0, 0), (7, 0)]));
        let e = with_gradient(true);
        assert_eq!((at(&e, 0, 0), at(&e, 7, 0)), (BLUE, RED));
    }

    #[test]
    fn gradient_handles_move_and_swap() {
        let mut e = with_gradient(false);
        drag(&mut e, &[(7, 0), (0, 7)], false, PLAIN);
        assert_eq!((at(&e, 7, 0), at(&e, 7, 7)), (RED, BLUE));
        drag(&mut e, &[(0, 0)], true, PLAIN);
        assert_eq!((at(&e, 7, 0), at(&e, 7, 7)), (BLUE, RED), "the right button swaps the colors");
        assert_eq!(e.doc.undo_steps(), 1);
    }

    #[test]
    fn gradient_kinds_and_selection() {
        let mut e = with_gradient(false);
        e.gradient = GradientKind::Radial;
        e.update_figure();
        assert_eq!(at(&e, 0, 7), BLUE);
        let mut e = editor(Tool::Gradient);
        e.doc.select(Some(Selection::from_points(8, 8, [(0, 0), (7, 7)])));
        drag(&mut e, &[(0, 0), (7, 0)], false, PLAIN);
        assert_eq!(count(&e, Rgba::WHITE), 62);
    }

    #[test]
    fn gradient_blends_see_through_colors() {
        let mut e = editor(Tool::Gradient);
        (e.primary, e.secondary) = (HALF_RED, HALF_RED);
        drag(&mut e, &[(0, 0), (7, 0)], false, PLAIN);
        assert_eq!(count(&e, HALF_RED.over(Rgba::WHITE)), 64);
    }

    #[test]
    fn gradient_of_transparency_keeps_the_colors() {
        let mut e = editor(Tool::Gradient);
        e.gradient_alpha = true;
        drag(&mut e, &[(0, 0), (7, 0)], false, PLAIN);
        assert_eq!((at(&e, 0, 0), at(&e, 7, 0).a), (Rgba::WHITE, 0));
        // 3/7 of 255, rounded down, is 109.
        assert_eq!(at(&e, 3, 0), Rgba::WHITE.with_opacity(255 - 109));
        e.doc.undo();
        drag(&mut e, &[(0, 0), (7, 0)], true, PLAIN);
        assert_eq!((at(&e, 0, 0).a, at(&e, 7, 0)), (0, Rgba::WHITE));
    }

    #[test]
    fn gradient_of_transparency_starts_as_opaque_as_the_color() {
        let mut e = editor(Tool::Gradient);
        (e.gradient_alpha, e.primary) = (true, HALF_RED);
        drag(&mut e, &[(0, 0), (7, 0)], false, PLAIN);
        // 109/255 of the way from 128 to 0.
        assert_eq!((at(&e, 0, 0).a, at(&e, 3, 0).a, at(&e, 7, 0).a), (128, 74, 0));
    }

    #[test]
    fn rounded_rectangle_tool() {
        for antialias in [false, true] {
            let mut e = editor(Tool::RoundedRectangle);
            e.antialias = antialias;
            drag(&mut e, &[(0, 0), (7, 7)], false, PLAIN);
            assert_eq!((at(&e, 0, 0), at(&e, 3, 3)), (Rgba::WHITE, Rgba::WHITE));
            assert!(at(&e, 3, 0).g < 20, "nearly or wholly red");
            assert_eq!(count(&e, RED) + count(&e, Rgba::WHITE) == 64, !antialias);
        }
    }

    #[test]
    fn handles_divide_the_line_evenly() {
        let mut e = editor(Tool::Line);
        drag(&mut e, &[(1, 2), (7, 5)], false, PLAIN);
        assert_eq!(e.handles(), spots(&[(1, 2), (3, 3), (5, 4), (7, 5)]));
        e.handle_reach = 1.0;
        for (i, p) in [(1, 2), (3, 3), (5, 4), (7, 5)].into_iter().enumerate() {
            assert_eq!(e.handle_at(p), Some(i));
        }
    }

    #[test]
    fn gradient_down_the_picture() {
        let mut e = editor(Tool::Gradient);
        e.secondary = BLUE;
        drag(&mut e, &[(0, 0), (0, 7)], false, PLAIN);
        for y in 0..8 {
            assert_eq!(at(&e, 3, y), crate::gradient::mix(RED, BLUE, f64::from(y) / 7.0));
        }
    }

    #[test]
    fn rounded_rectangle_is_no_ellipse() {
        let mut e = editor(Tool::RoundedRectangle);
        e.doc = Document::new(30, 30);
        drag(&mut e, &[(0, 0), (29, 29)], false, PLAIN);
        assert_eq!((at(&e, 10, 0), at(&e, 0, 10), at(&e, 0, 0)), (RED, RED, Rgba::WHITE));
    }

    fn drag_constrained(e: &mut Editor, from: Point, to: Point) {
        e.press(from, false);
        e.drag_with(to, true);
        e.release();
    }

    #[test]
    fn constrained_boxes_are_square() {
        for (from, to, left_top) in [((1, 1), (6, 3), (1, 1)), ((6, 6), (1, 4), (4, 4)), ((1, 6), (3, 0), (1, 4))] {
            for tool in [Tool::RectangleSelect, Tool::EllipseSelect] {
                let mut e = editor(tool);
                drag_constrained(&mut e, from, to);
                let bounds = e.doc.selection().unwrap().bounds();
                assert_eq!(bounds, Some((left_top.0, left_top.1, 3, 3)), "{tool:?}");
            }
            for tool in [Tool::Rectangle, Tool::RoundedRectangle, Tool::Ellipse] {
                let mut e = editor(tool);
                e.shape_style = ShapeStyle::Filled;
                drag_constrained(&mut e, from, to);
                let red = reds(&e);
                let (xs, ys) = (red.iter().map(|p| p.0), red.iter().map(|p| p.1));
                let found = (xs.clone().min(), xs.max(), ys.clone().min(), ys.max());
                let (x, y) = (left_top.0 as i32, left_top.1 as i32);
                assert_eq!(found, (Some(x), Some(x + 2), Some(y), Some(y + 2)), "{tool:?}");
            }
        }
    }

    #[test]
    fn a_constrained_box_without_width_is_one_pixel() {
        for to in [(3, 6), (0, 3)] {
            let mut e = editor(Tool::RectangleSelect);
            drag_constrained(&mut e, (3, 3), to);
            assert_eq!(selected(&e), [(3, 3)]);
        }
    }

    fn assert_near(p: Spot, q: Spot) {
        assert!((p.0 - q.0).hypot(p.1 - q.1) < 1e-9, "{p:?} is not {q:?}");
    }

    #[test]
    fn constrained_lines_turn_in_steps_of_15_degrees() {
        for tool in [Tool::Line, Tool::Gradient] {
            let mut e = editor(tool);
            drag_constrained(&mut e, (1, 1), (4, 5));
            // 53° becomes 60°; the length stays 5.
            assert_near(*e.handles().last().unwrap(), (3.5, 1.0 + 5.0 * 0.75_f64.sqrt()));
            assert_eq!(e.handles()[0], (1.0, 1.0));
            let mut e = editor(tool);
            drag_constrained(&mut e, (0, 1), (8, 0));
            assert_near(*e.handles().last().unwrap(), (65_f64.sqrt(), 1.0));
        }
    }

    #[test]
    fn constrained_gradient_handles_turn_around_the_other() {
        let mut e = with_gradient(false);
        drag_constrained(&mut e, (7, 0), (1, 8));
        // 83° becomes 90°.
        assert_near(e.handles()[1], (0.0, 65_f64.sqrt()));
        let mut e = with_gradient(false);
        drag_constrained(&mut e, (0, 0), (6, 8));
        assert_near(e.handles()[0], (7.0, 65_f64.sqrt()));
        assert_eq!(e.handles()[1], (7.0, 0.0));
    }

    #[test]
    fn other_drags_are_not_constrained() {
        let mut e = with_line();
        drag_constrained(&mut e, (2, 0), (3, 5));
        assert_eq!(e.handles()[1], (3.0, 5.0));
        let mut e = editor(Tool::Pencil);
        drag_constrained(&mut e, (0, 0), (7, 3));
        assert_eq!(at(&e, 7, 3), RED);
        let mut e = with_red_dot_selected(Tool::MovePixels);
        drag_constrained(&mut e, (0, 0), (4, 1));
        assert_eq!(reds(&e), [(5, 2)]);
    }

    /// A white picture with a red dot at (1, 1), which the clone stamp copies.
    fn cloning() -> Editor {
        let mut e = editor(Tool::CloneStamp);
        e.doc.active_image_mut().set(1, 1, RED);
        drag(&mut e, &[(1, 1), (4, 4)], false, CTRL);
        assert_eq!((e.clone_source(), count(&e, RED), e.doc.undo_steps()), (Some((1, 1)), 1, 0));
        e
    }

    #[test]
    fn clone_stamp_copies_from_its_source() {
        let mut e = cloning();
        e.press((5, 5), false);
        assert_eq!((reds(&e), e.clone_source()), (vec![(1, 1), (5, 5)], Some((1, 1))));
        e.drag((6, 7));
        assert_eq!((count(&e, RED), e.clone_source()), (2, Some((2, 3))));
        e.release();
        // The next stroke goes on beside the last, wherever it starts.
        e.doc.active_image_mut().set(0, 2, RED);
        drag(&mut e, &[(4, 6)], false, PLAIN);
        assert_eq!((at(&e, 4, 6), e.clone_source()), (RED, Some((0, 2))));
        // A new source starts afresh.
        drag(&mut e, &[(1, 1)], false, CTRL);
        drag(&mut e, &[(7, 0)], false, PLAIN);
        assert_eq!(at(&e, 7, 0), RED);
    }

    #[test]
    fn clone_stamp_does_not_copy_its_own_stroke() {
        let mut e = cloning();
        drag(&mut e, &[(2, 1), (3, 1), (6, 1)], false, PLAIN);
        assert_eq!(reds(&e), [(1, 1), (2, 1)]);
    }

    #[test]
    fn clone_stamp_needs_a_source() {
        let mut e = editor(Tool::CloneStamp);
        drag(&mut e, &[(2, 1), (3, 1)], false, PLAIN);
        assert_eq!((e.clone_source(), e.doc.undo_steps()), (None, 0));
    }

    #[test]
    fn clone_stamp_copies_from_its_own_layer() {
        let mut e = cloning();
        e.doc.add_layer();
        drag(&mut e, &[(5, 5), (6, 5)], false, PLAIN);
        assert_eq!((at(&e, 5, 5), at(&e, 6, 5), at(&e, 1, 1)), (RED, Rgba::WHITE, Rgba::TRANSPARENT));
        // It knows the layer in another place, and its copies apart.
        e.doc.move_layer_down();
        assert!(e.clone_source().is_some());
        e.doc.set_active(1);
        e.doc.duplicate_layer();
        assert!(e.clone_source().is_some());
        e.doc.set_active(1);
        e.doc.delete_layer();
        assert_eq!(e.clone_source(), None);
        e.doc.undo();
        assert!(e.clone_source().is_some());
    }

    #[test]
    fn clone_stamp_tells_all_layers_apart() {
        let mut e = editor(Tool::CloneStamp);
        e.doc.add_layer();
        e.doc.active_image_mut().set(1, 1, RED);
        drag(&mut e, &[(1, 1)], false, CTRL);
        e.doc.add_layer();
        drag(&mut e, &[(5, 5)], false, PLAIN);
        assert_eq!(at(&e, 5, 5), RED);
        e.doc.set_active(1);
        e.doc.delete_layer();
        assert_eq!(e.clone_source(), None);
    }

    #[test]
    fn clone_stamp_leaves_out_what_is_not_there() {
        let mut e = cloning();
        e.doc.add_layer();
        drag(&mut e, &[(0, 0)], false, CTRL);
        e.doc.set_active(0);
        let before = e.doc.active_image().clone();
        // First transparent pixels, then ones outside the picture.
        drag(&mut e, &[(4, 4), (0, 0)], false, PLAIN);
        assert_eq!(e.doc.active_image(), &before);
    }

    #[test]
    fn another_document_has_no_clone_source() {
        let mut e = cloning();
        e.set_document(Document::new(8, 8));
        assert_eq!(e.clone_source(), None);
        let mut e = with_line();
        e.set_document(Document::new(8, 8));
        assert!(e.handles().is_empty());
        assert_eq!(count(&e, Rgba::WHITE), 64);
    }

    fn recoloring(pixels: &[(Point, Rgba)]) -> Editor {
        let mut e = editor(Tool::Recolor);
        e.secondary = Rgba::WHITE;
        for (p, c) in pixels {
            e.doc.active_image_mut().set(p.0, p.1, *c);
        }
        e
    }

    #[test]
    fn recolor_replaces_the_secondary_color_with_the_primary() {
        let gray = |v| Rgba::new(v, v, v, 255);
        let see_through = Rgba::new(255, 255, 255, 100);
        let mut e = recoloring(&[((1, 0), Rgba::BLACK), ((2, 0), gray(250)), ((3, 0), see_through)]);
        drag(&mut e, &[(0, 0), (4, 0)], false, PLAIN);
        let row: Vec<_> = (0..6).map(|x| at(&e, x, 0)).collect();
        let expected = [RED, Rgba::BLACK, Rgba::new(250, 0, 0, 255), Rgba::new(255, 0, 0, 100), RED, Rgba::WHITE];
        assert_eq!(row, expected);
        // Over the same place again in one stroke changes nothing.
        let before = e.doc.active_image().clone();
        drag(&mut e, &[(0, 0), (4, 0), (0, 0)], false, PLAIN);
        assert_eq!(e.doc.active_image(), &before);
        drag(&mut e, &[(0, 0)], true, PLAIN);
        assert_eq!(at(&e, 0, 0), Rgba::WHITE, "the right button does the opposite");
    }

    #[test]
    fn recolor_tolerance() {
        let gray = |v| Rgba::new(v, v, v, 255);
        // 10% is 25 of 256.
        let mut e = recoloring(&[((0, 0), gray(230)), ((1, 0), gray(229))]);
        e.tolerance = 10;
        drag(&mut e, &[(0, 0), (1, 0)], false, PLAIN);
        assert_eq!((at(&e, 0, 0), at(&e, 1, 0)), (Rgba::new(230, 0, 0, 255), gray(229)));
        // Never more than between the two colors: here 10.
        let mut e = recoloring(&[((0, 0), gray(245)), ((1, 0), gray(244))]);
        (e.tolerance, e.primary) = (100, gray(245));
        drag(&mut e, &[(0, 0), (1, 0)], false, PLAIN);
        assert_eq!((at(&e, 0, 0), at(&e, 1, 0)), (gray(235), gray(244)));
    }

    #[test]
    fn recolor_has_soft_edges() {
        let mut e = recoloring(&[]);
        (e.antialias, e.width) = (true, 3);
        drag(&mut e, &[(3, 3)], false, PLAIN);
        assert_eq!((at(&e, 3, 3), at(&e, 2, 2)), (RED, Rgba::new(255, 106, 106, 255)));
    }

    #[test]
    fn recolor_with_ctrl_picks_the_colors() {
        let green = Rgba::new(0, 200, 0, 50);
        let mut e = recoloring(&[((2, 2), green)]);
        e.primary = HALF_RED;
        drag(&mut e, &[(2, 2), (5, 5)], false, CTRL);
        drag(&mut e, &[(2, 2)], true, CTRL);
        drag(&mut e, &[(20, 2)], true, CTRL);
        assert_eq!((e.primary, e.secondary), (Rgba { a: 128, ..green }, Rgba { a: 255, ..green }));
        assert_eq!(e.doc.undo_steps(), 0);
    }

    /// Draws the text as one pixel for each character, in a row from its place.
    fn lay_out(e: &mut Editor) {
        let (at, n) = (e.text_at().unwrap(), e.text().unwrap().text().len() as i32);
        let pixels = (0..n).map(|i| ((at.0 + i, at.1), 255)).collect();
        e.show_text(TextLook { pixels, bounds: (at, (at.0 + n, at.1 + 1)), caret: (at, 1) });
    }

    fn type_in(e: &mut Editor, text: &str) {
        assert!(e.edit_text(|t| t.insert(text)));
        lay_out(e);
    }

    /// An editor in which "abc" was typed at (1, 2), its handle at (5, 4).
    fn writing() -> Editor {
        let mut e = editor(Tool::Text);
        e.handle_reach = 1.0;
        drag(&mut e, &[(1, 2)], false, PLAIN);
        type_in(&mut e, "abc");
        e
    }

    #[test]
    fn text_is_one_undo_step_from_its_first_letter() {
        let mut e = editor(Tool::Text);
        assert!(e.text().is_none() && !e.edit_text(|t| t.insert("a")));
        drag(&mut e, &[(1, 2)], false, PLAIN);
        lay_out(&mut e);
        assert!(e.edit_text(|t| t.left(crate::text::Step::Char)));
        assert_eq!((e.text().unwrap().text(), e.text_at(), e.doc.undo_steps()), ("", Some((1, 2)), 0));
        type_in(&mut e, "a");
        type_in(&mut e, "bc");
        assert_eq!((reds(&e), e.doc.undo_steps()), (vec![(1, 2), (2, 2), (3, 2)], 1));
        assert_eq!(e.text_look().unwrap().bounds, ((1, 2), (4, 3)));
        e.edit_text(|t| t.backspace(crate::text::Step::Word));
        lay_out(&mut e);
        assert_eq!((count(&e, RED), e.doc.undo_steps()), (0, 1));
        type_in(&mut e, "d");
        e.doc.undo();
        assert!(e.text().is_none() && e.text_look().is_none() && e.handles().is_empty());
        assert_eq!(count(&e, Rgba::WHITE), 64);
    }

    #[test]
    fn text_moves_by_its_handle_or_the_right_button() {
        let mut e = writing();
        assert_eq!(e.handles(), [(5.0, 4.0)]);
        e.press((5, 4), false);
        assert!(e.handles().is_empty());
        e.drag((6, 5));
        e.drag((5, 7));
        assert_eq!(e.text_at(), Some((1, 5)));
        e.release();
        lay_out(&mut e);
        assert_eq!(reds(&e), [(1, 5), (2, 5), (3, 5)]);
        drag(&mut e, &[(0, 0), (-3, 1)], true, PLAIN);
        assert_eq!(e.text_at(), Some((-2, 6)));
        lay_out(&mut e);
        assert_eq!(reds(&e), [(0, 6)]);
        e.drag((7, 7));
        assert_eq!((e.text_at(), e.doc.undo_steps()), (Some((-2, 6)), 1), "let go");
    }

    #[test]
    fn the_handle_of_text_stays_in_the_picture() {
        let mut e = editor(Tool::Text);
        for (at, handle) in [((7, 7), (7.0, 7.0)), ((-9, -9), (0.0, 0.0))] {
            drag(&mut e, &[at], false, PLAIN);
            lay_out(&mut e);
            assert_eq!(e.handles(), [handle]);
            e.finish_figure();
        }
    }

    #[test]
    fn a_press_elsewhere_starts_another_text() {
        let mut e = writing();
        drag(&mut e, &[(0, 7)], false, PLAIN);
        assert_eq!((e.text().unwrap().text(), e.text_at()), ("", Some((0, 7))));
        type_in(&mut e, "de");
        assert_eq!((count(&e, RED), e.doc.undo_steps()), (5, 2));
        // The right button starts none.
        e.finish_figure();
        assert!(e.text().is_none());
        drag(&mut e, &[(3, 3)], true, PLAIN);
        assert!(e.text().is_none());
    }

    #[test]
    fn text_has_the_primary_color_and_soft_edges() {
        let mut e = writing();
        e.primary = BLUE;
        assert!(e.update_figure());
        assert_eq!((count(&e, RED), count(&e, BLUE)), (0, 3));
        e.show_text(TextLook { pixels: vec![((0, 0), 100), ((-1, 0), 255)], ..TextLook::default() });
        assert_eq!((at(&e, 0, 0), count(&e, Rgba::WHITE)), (faint(BLUE, 100, Rgba::WHITE), 63));
    }

    #[test]
    fn text_stays_inside_the_selection() {
        let mut e = editor(Tool::Text);
        e.doc.select(Some(Selection::from_points(8, 8, [(2, 2)])));
        drag(&mut e, &[(1, 2)], false, PLAIN);
        type_in(&mut e, "abc");
        assert_eq!(reds(&e), [(2, 2)]);
    }

    #[test]
    fn other_changes_end_the_text() {
        let changes: [fn(&mut Editor); 4] = [
            |e| e.doc.select_all(),
            |e| e.doc.mark_saved(),
            |e| e.tool = Tool::Brush,
            |e| e.set_document(Document::new(8, 8)),
        ];
        for (i, change) in changes.into_iter().enumerate() {
            let mut e = writing();
            change(&mut e);
            let before = e.doc.active_image().clone();
            assert!(e.text().is_none() && e.text_at().is_none(), "change {i}");
            assert!(!e.edit_text(|t| t.insert("x")) && !e.update_figure(), "change {i}");
            e.show_text(TextLook::default());
            assert_eq!(e.doc.active_image(), &before, "change {i}");
        }
    }
}
