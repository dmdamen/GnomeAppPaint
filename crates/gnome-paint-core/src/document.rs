//! A picture: a stack of layers with undo history.

use crate::blend::BlendMode;
use crate::color::Rgba;
use crate::image::Image;
use crate::piece::Piece;
use crate::raster::Point;
use crate::resample::{Resampling, resized};
use crate::selection::Selection;

/// How many steps can be undone.
pub const HISTORY_LIMIT: usize = 30;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    /// Stays the same when the layer moves or changes.
    id: u64,
    pub name: String,
    pub image: Image,
    pub visible: bool,
    pub opacity: u8,
    pub blend: BlendMode,
}

impl Layer {
    fn new(id: u64, name: String, image: Image) -> Layer {
        Layer { id, name, image, visible: true, opacity: 255, blend: BlendMode::Normal }
    }
}

/// A place along one side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    /// Left or top.
    #[default]
    Start,
    Middle,
    End,
}

impl Side {
    pub const ALL: [Side; 3] = [Side::Start, Side::Middle, Side::End];

    /// Where a side of `old` pixels starts in one of `new`.
    fn offset(self, old: u32, new: u32) -> i32 {
        let room = new as i32 - old as i32;
        match self {
            Side::Start => 0,
            Side::Middle => room / 2,
            Side::End => room,
        }
    }
}

/// Where the picture stays when its canvas changes size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Anchor {
    pub x: Side,
    pub y: Side,
}

/// Pixels lifted off the active layer, which can still be moved. The layer's
/// image always shows them in place.
#[derive(Clone, Debug)]
struct Lifted {
    /// The layer without them.
    below: Image,
    piece: Piece,
}

/// The document's state as an undo step saw it.
#[derive(Clone, Debug)]
struct Snapshot {
    layers: Vec<Layer>,
    active: usize,
    selection: Option<Selection>,
    lifted: Option<Lifted>,
    revision: u64,
}

/// Layers are kept bottom first. There is always at least one.
#[derive(Debug)]
pub struct Document {
    layers: Vec<Layer>,
    last_layer_id: u64,
    active: usize,
    /// Never an empty one.
    selection: Option<Selection>,
    /// Any change but moving them puts them down for good.
    lifted: Option<Lifted>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Identifies the current state; every change gets a new one.
    revision: u64,
    last_revision: u64,
    /// Goes up with everything that a figure with handles must not survive.
    changes: u64,
    saved_revision: u64,
    /// The layer whose opacity was the last change, so dragging a slider is
    /// one undo step.
    adjusting_opacity: Option<usize>,
    /// The active layer's real image while it shows a preview.
    previewed: Option<Image>,
}

impl Document {
    /// A blank white picture.
    pub fn new(width: u32, height: u32) -> Document {
        Document::from_image(Image::new(width, height, Rgba::WHITE))
    }

    /// A picture opened from a file, with the image as its only layer.
    pub fn from_image(image: Image) -> Document {
        Document {
            layers: vec![Layer::new(0, "Background".into(), image)],
            last_layer_id: 0,
            active: 0,
            selection: None,
            lifted: None,
            undo: Vec::new(),
            redo: Vec::new(),
            revision: 0,
            last_revision: 0,
            changes: 0,
            saved_revision: 0,
            adjusting_opacity: None,
            previewed: None,
        }
    }

    pub fn width(&self) -> u32 {
        self.layers[0].image.width()
    }

    pub fn height(&self) -> u32 {
        self.layers[0].image.height()
    }

    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    pub fn active(&self) -> usize {
        self.active
    }

    /// Chooses the layer the tools paint on (not an undo step).
    pub fn set_active(&mut self, index: usize) {
        if index < self.layers.len() {
            self.cancel_preview();
            if index != self.active {
                self.lifted = None;
                self.changes += 1;
            }
            self.active = index;
        }
    }

    pub fn active_image(&self) -> &Image {
        &self.layers[self.active].image
    }

    /// For the tools: call [`Document::checkpoint`] before changing it.
    pub(crate) fn active_image_mut(&mut self) -> &mut Image {
        &mut self.layers[self.active].image
    }

    /// The active layer's image, and the selection to stay inside.
    pub(crate) fn paintable(&mut self) -> (&mut Image, Option<&Selection>) {
        (&mut self.layers[self.active].image, self.selection.as_ref())
    }

    /// What the picture looks like: the visible layers on top of each other.
    pub fn composite(&self) -> Image {
        let mut out = Image::new(self.width(), self.height(), Rgba::TRANSPARENT);
        for layer in self.layers.iter().filter(|l| l.visible) {
            blend_onto(&mut out, layer);
        }
        out
    }

    // History ---------------------------------------------------------------

    /// Records the current state as an undo step, before a change.
    pub(crate) fn checkpoint(&mut self) {
        self.cancel_preview();
        self.undo.push(self.snapshot());
        if self.undo.len() > HISTORY_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.lifted = None;
        self.adjusting_opacity = None;
        self.last_revision += 1;
        self.changes += 1;
        self.revision = self.last_revision;
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            layers: self.layers.clone(),
            active: self.active,
            selection: self.selection.clone(),
            lifted: self.lifted.clone(),
            revision: self.revision,
        }
    }

    fn restore(&mut self, s: Snapshot) {
        self.layers = s.layers;
        self.active = s.active;
        self.selection = s.selection;
        self.lifted = s.lifted;
        self.revision = s.revision;
        self.changes += 1;
        self.adjusting_opacity = None;
    }

    #[cfg(test)]
    pub(crate) fn undo_steps(&self) -> usize {
        self.undo.len()
    }

    /// A number that differs after every change, undo, save or other layer.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) {
        self.cancel_preview();
        if let Some(s) = self.undo.pop() {
            self.redo.push(self.snapshot());
            self.restore(s);
        }
    }

    pub fn redo(&mut self) {
        self.cancel_preview();
        if let Some(s) = self.redo.pop() {
            self.undo.push(self.snapshot());
            self.restore(s);
        }
    }

    /// Whether there are changes since the last save (or since opening).
    pub fn is_dirty(&self) -> bool {
        self.revision != self.saved_revision
    }

    pub fn mark_saved(&mut self) {
        self.saved_revision = self.revision;
        // Or the saved picture could still change without it showing.
        self.changes += 1;
    }

    // Layers -----------------------------------------------------------------

    fn new_layer_id(&mut self) -> u64 {
        self.last_layer_id += 1;
        self.last_layer_id
    }

    pub(crate) fn active_layer_id(&self) -> u64 {
        self.layers[self.active].id
    }

    pub(crate) fn layer_by_id(&self, id: u64) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }

    /// Adds a transparent layer above the active one and makes it active.
    pub fn add_layer(&mut self) {
        self.checkpoint();
        let name = format!("Layer {}", self.layers.len() + 1);
        let image = Image::new(self.width(), self.height(), Rgba::TRANSPARENT);
        self.active += 1;
        let id = self.new_layer_id();
        self.layers.insert(self.active, Layer::new(id, name, image));
    }

    /// Deletes the active layer, unless it is the only one.
    pub fn delete_layer(&mut self) {
        if self.layers.len() > 1 {
            self.checkpoint();
            self.layers.remove(self.active);
            self.active = self.active.saturating_sub(1);
        }
    }

    pub fn duplicate_layer(&mut self) {
        self.checkpoint();
        let mut copy = self.layers[self.active].clone();
        copy.name = format!("{} copy", copy.name);
        copy.id = self.new_layer_id();
        self.active += 1;
        self.layers.insert(self.active, copy);
    }

    pub fn move_layer_up(&mut self) {
        if self.active + 1 < self.layers.len() {
            self.checkpoint();
            self.layers.swap(self.active, self.active + 1);
            self.active += 1;
        }
    }

    pub fn move_layer_down(&mut self) {
        if self.active > 0 {
            self.checkpoint();
            self.layers.swap(self.active, self.active - 1);
            self.active -= 1;
        }
    }

    /// Paints the active layer onto the one below it and removes it.
    pub fn merge_layer_down(&mut self) {
        if self.active > 0 {
            self.checkpoint();
            let top = self.layers.remove(self.active);
            self.active -= 1;
            if top.visible {
                blend_onto(&mut self.layers[self.active].image, &top);
            }
        }
    }

    /// Merges every visible layer into one; hidden layers are dropped.
    pub fn flatten(&mut self) {
        if self.layers.len() > 1 {
            self.checkpoint();
            let image = self.composite();
            self.layers = vec![Layer::new(self.new_layer_id(), "Background".into(), image)];
            self.active = 0;
        }
    }

    pub fn set_layer_visible(&mut self, index: usize, visible: bool) {
        if self.layers.get(index).is_some_and(|l| l.visible != visible) {
            self.checkpoint();
            self.layers[index].visible = visible;
        }
    }

    /// Repeated calls for the same layer make one undo step.
    pub fn set_layer_opacity(&mut self, index: usize, opacity: u8) {
        if self.layers.get(index).is_none_or(|l| l.opacity == opacity) {
            return;
        }
        if self.adjusting_opacity != Some(index) {
            self.checkpoint();
            self.adjusting_opacity = Some(index);
        }
        self.layers[index].opacity = opacity;
    }

    pub fn set_layer_blend(&mut self, index: usize, blend: BlendMode) {
        if self.layers.get(index).is_some_and(|l| l.blend != blend) {
            self.checkpoint();
            self.layers[index].blend = blend;
        }
    }

    // Selection ---------------------------------------------------------------

    /// What is selected; without a selection, tools reach the whole picture.
    pub fn selection(&self) -> Option<&Selection> {
        self.selection.as_ref()
    }

    /// Changes the selection as an undo step. The picture stays the same, so
    /// this is no unsaved change.
    pub fn select(&mut self, selection: Option<Selection>) {
        if selection != self.selection {
            let revision = self.revision;
            self.checkpoint();
            self.revision = revision;
            self.selection = selection;
        }
    }

    /// For a selection still being drawn: no undo step.
    pub(crate) fn show_selection(&mut self, selection: Option<Selection>) {
        self.selection = selection;
    }

    pub fn select_all(&mut self) {
        self.select(Some(Selection::full(self.width(), self.height())));
    }

    pub fn deselect(&mut self) {
        self.select(None);
    }

    pub fn invert_selection(&mut self) {
        if let Some(s) = &self.selection {
            self.select(s.inverted());
        }
    }

    /// Makes the selected pixels of the active layer transparent, and
    /// deselects them.
    pub fn erase_selection(&mut self) {
        if self.selection.is_some() {
            self.adjust(|_| Rgba::TRANSPARENT);
            self.selection = None;
        }
    }

    pub fn fill_selection(&mut self, color: Rgba) {
        if self.selection.is_some() {
            self.adjust(|_| color);
        }
    }

    /// Cuts the picture down to the box around the selection. What is in the
    /// box but not selected becomes transparent.
    pub fn crop_to_selection(&mut self) {
        let Some((s, (x, y, width, height))) = self.selection.clone().and_then(|s| s.bounds().map(|b| (s, b))) else {
            return;
        };
        self.checkpoint();
        for layer in &mut self.layers {
            layer.image.clear(&s, false);
            layer.image = layer.image.crop(x, y, width, height);
        }
        self.selection = None;
    }

    /// The pixels of the active layer that an adjustment would change.
    pub fn selected_colors(&self) -> Vec<Rgba> {
        let pixels = self.active_image().pixels();
        match &self.selection {
            Some(s) => pixels.iter().zip(s.mask()).filter(|(_, selected)| **selected).map(|(p, _)| *p).collect(),
            None => pixels.to_vec(),
        }
    }

    fn map_selected(&mut self, f: impl Fn(Rgba) -> Rgba) {
        let image = &mut self.layers[self.active].image;
        match &self.selection {
            Some(s) => {
                for (pixel, _) in image.pixels_mut().iter_mut().zip(s.mask()).filter(|(_, selected)| **selected) {
                    *pixel = f(*pixel);
                }
            }
            None => image.map(f),
        }
    }

    // Copying and moving ------------------------------------------------------

    /// The selected pixels of the active layer.
    pub fn copy_selection(&self) -> Option<Piece> {
        Piece::cut_out(self.active_image(), self.selection.as_ref()?)
    }

    /// Puts `piece` on the active layer, selected and ready to be moved.
    pub fn paste(&mut self, mut piece: Piece) {
        self.checkpoint();
        piece.bring_inside(self.width(), self.height());
        self.lifted = Some(Lifted { below: self.active_image().clone(), piece });
        self.show_lifted();
    }

    /// Takes the selected pixels (or else all) off the active layer to move
    /// them, as an undo step. Pixels lifted before, and not put down, are
    /// taken up again.
    pub fn lift(&mut self, leave_copy: bool) {
        if let Some(lifted) = self.lifted.clone() {
            self.checkpoint();
            self.lifted = Some(lifted);
            return;
        }
        if self.selection.is_none() {
            self.select_all();
        }
        self.checkpoint();
        let mut below = self.active_image().clone();
        if let Some(s) = &self.selection {
            let piece = Piece::cut_out(&below, s);
            if !leave_copy {
                below.clear(s, true);
            }
            self.lifted = piece.map(|piece| Lifted { below, piece });
        }
    }

    /// Where the lifted pixels are: the left top corner of the box around them.
    pub fn lifted_at(&self) -> Option<Point> {
        self.lifted.as_ref().map(|l| l.piece.at)
    }

    /// Moves the lifted pixels there; not an undo step of its own.
    pub fn move_lifted(&mut self, at: Point) {
        if let Some(lifted) = &mut self.lifted {
            lifted.piece.at = at;
            self.show_lifted();
        }
    }

    fn show_lifted(&mut self) {
        let (width, height) = (self.width(), self.height());
        if let Some(lifted) = &self.lifted {
            let mut image = lifted.below.clone();
            lifted.piece.draw(&mut image);
            self.selection = lifted.piece.selection(width, height);
            self.layers[self.active].image = image;
        }
    }

    /// Makes the picture at least `width` × `height`, adding room at the right
    /// and the bottom.
    pub fn expand_canvas(&mut self, width: u32, height: u32, background: Rgba) {
        self.resize_canvas(width.max(self.width()), height.max(self.height()), Anchor::default(), background);
    }

    // Image and adjustments ----------------------------------------------------

    /// Scales the picture.
    pub fn resize(&mut self, width: u32, height: u32, method: Resampling) {
        self.change_size(width, height, |_, image| resized(image, width, height, method));
    }

    /// Adds or cuts room around the picture. New room is `background` in the
    /// lowest layer and transparent in the others.
    pub fn resize_canvas(&mut self, width: u32, height: u32, anchor: Anchor, background: Rgba) {
        let at = (anchor.x.offset(self.width(), width), anchor.y.offset(self.height(), height));
        self.change_size(width, height, |layer, old| {
            let mut image = Image::new(width, height, if layer == 0 { background } else { Rgba::TRANSPARENT });
            let mut piece = Piece::from_image(old.clone());
            piece.at = at;
            piece.draw(&mut image);
            image
        });
    }

    fn change_size(&mut self, width: u32, height: u32, f: impl Fn(usize, &Image) -> Image) {
        if (width, height) != (self.width(), self.height()) {
            self.checkpoint();
            for (i, layer) in self.layers.iter_mut().enumerate() {
                layer.image = f(i, &layer.image);
            }
            self.selection = None;
        }
    }

    /// Applies `f` to every layer as one undo step (flips and rotations). The
    /// selection goes, as in Paint.NET.
    pub fn transform(&mut self, f: fn(&mut Image)) {
        self.checkpoint();
        for layer in &mut self.layers {
            f(&mut layer.image);
        }
        self.selection = None;
    }

    /// Applies `f` to every selected pixel of the active layer as one undo step.
    pub fn adjust(&mut self, f: impl Fn(Rgba) -> Rgba) {
        self.checkpoint();
        self.map_selected(f);
    }

    /// Shows what [`Document::adjust`] would do, without an undo step. Any
    /// other change to the document ends the preview.
    pub fn preview(&mut self, f: impl Fn(Rgba) -> Rgba) {
        self.cancel_preview();
        self.changes += 1;
        self.previewed = Some(self.active_image().clone());
        self.map_selected(f);
    }

    /// Shows an image of the same size in place of the active layer, as far as
    /// selected, like [`Document::preview`].
    pub fn preview_image(&mut self, image: &Image) {
        if (image.width(), image.height()) != (self.width(), self.height()) {
            return;
        }
        self.cancel_preview();
        self.changes += 1;
        self.previewed = Some(self.active_image().clone());
        let (shown, selection) = self.paintable();
        for (i, (shown, pixel)) in shown.pixels_mut().iter_mut().zip(image.pixels()).enumerate() {
            if selection.is_none_or(|s| s.mask()[i]) {
                *shown = *pixel;
            }
        }
    }

    /// Makes what the preview shows real, as one undo step.
    pub fn keep_preview(&mut self) {
        if self.previewed.is_some() {
            let shown = self.active_image().clone();
            self.checkpoint();
            *self.active_image_mut() = shown;
        }
    }

    pub fn cancel_preview(&mut self) {
        if let Some(image) = self.previewed.take() {
            *self.active_image_mut() = image;
        }
    }
}

fn blend_onto(below: &mut Image, layer: &Layer) {
    for (d, s) in below.pixels_mut().iter_mut().zip(layer.image.pixels()) {
        *d = layer.blend.blend(*d, s.with_opacity(layer.opacity));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::piece::Piece;
    use crate::resample::Resampling;

    const RED: Rgba = Rgba::new(255, 0, 0, 255);

    fn names(doc: &Document) -> Vec<&str> {
        doc.layers().iter().map(|l| l.name.as_str()).collect()
    }

    #[test]
    fn new_document_is_one_white_clean_layer() {
        let doc = Document::new(4, 3);
        assert_eq!((doc.width(), doc.height()), (4, 3));
        assert_eq!(names(&doc), ["Background"]);
        assert_eq!(doc.composite(), Image::new(4, 3, Rgba::WHITE));
        assert!(!doc.is_dirty() && !doc.can_undo() && !doc.can_redo());
        assert_eq!(doc.active(), 0);
    }

    #[test]
    fn composite_stacks_visible_layers_with_opacity() {
        let mut doc = Document::new(1, 1);
        doc.add_layer();
        doc.layers[1].image.set(0, 0, RED);
        assert_eq!(doc.composite().get(0, 0), Some(RED));
        doc.set_layer_opacity(1, 128);
        assert_eq!(doc.composite().get(0, 0), Some(Rgba::new(255, 127, 127, 255)));
        doc.set_layer_visible(1, false);
        assert_eq!(doc.composite().get(0, 0), Some(Rgba::WHITE));
        doc.set_layer_visible(0, false);
        assert_eq!(doc.composite().get(0, 0), Some(Rgba::TRANSPARENT));
    }

    #[test]
    fn add_inserts_above_the_active_layer() {
        let mut doc = Document::new(2, 2);
        doc.add_layer();
        doc.add_layer();
        assert_eq!(names(&doc), ["Background", "Layer 2", "Layer 3"]);
        doc.set_active(1);
        doc.add_layer();
        assert_eq!(names(&doc), ["Background", "Layer 2", "Layer 4", "Layer 3"]);
        assert_eq!(doc.active(), 2);
        assert_eq!(doc.active_image(), &Image::new(2, 2, Rgba::TRANSPARENT));
        assert!(doc.is_dirty());
    }

    #[test]
    fn set_active_ignores_missing_layers() {
        let mut doc = Document::new(1, 1);
        doc.add_layer();
        doc.set_active(0);
        doc.set_active(2);
        assert_eq!(doc.active(), 0);
        doc.set_active(1);
        assert_eq!(doc.active(), 1);
    }

    #[test]
    fn delete_keeps_the_last_layer() {
        let mut doc = Document::new(1, 1);
        doc.delete_layer();
        assert_eq!(doc.layers().len(), 1);
        assert!(!doc.can_undo());
        doc.add_layer();
        doc.add_layer();
        doc.set_active(1);
        doc.delete_layer();
        assert_eq!(names(&doc), ["Background", "Layer 3"]);
        assert_eq!(doc.active(), 0);
        doc.delete_layer();
        assert_eq!(names(&doc), ["Layer 3"]);
        assert_eq!(doc.active(), 0);
    }

    #[test]
    fn duplicate_copies_the_active_layer() {
        let mut doc = Document::new(1, 1);
        doc.add_layer();
        doc.add_layer();
        doc.set_active(0);
        doc.duplicate_layer();
        assert_eq!(names(&doc), ["Background", "Background copy", "Layer 2", "Layer 3"]);
        assert_eq!(doc.active(), 1);
        assert_eq!(doc.active_image(), &Image::new(1, 1, Rgba::WHITE));
    }

    #[test]
    fn move_up_and_down_stop_at_the_ends() {
        let mut doc = Document::new(1, 1);
        doc.add_layer();
        doc.move_layer_up();
        assert!(!doc.can_redo());
        let steps = doc.undo.len();
        doc.move_layer_up();
        assert_eq!(doc.undo.len(), steps);
        doc.move_layer_down();
        assert_eq!(names(&doc), ["Layer 2", "Background"]);
        assert_eq!(doc.active(), 0);
        doc.move_layer_down();
        assert_eq!(doc.undo.len(), steps + 1);
        doc.move_layer_up();
        assert_eq!(names(&doc), ["Background", "Layer 2"]);
        assert_eq!(doc.active(), 1);
    }

    #[test]
    fn merge_down_blends_into_the_layer_below() {
        let mut doc = Document::new(1, 1);
        doc.merge_layer_down();
        assert!(!doc.can_undo());
        doc.add_layer();
        doc.active_image_mut().set(0, 0, RED);
        doc.set_layer_opacity(1, 128);
        doc.merge_layer_down();
        assert_eq!(names(&doc), ["Background"]);
        assert_eq!(doc.active(), 0);
        assert_eq!(doc.active_image().get(0, 0), Some(Rgba::new(255, 127, 127, 255)));
    }

    #[test]
    fn merging_a_hidden_layer_drops_it() {
        let mut doc = Document::new(1, 1);
        doc.add_layer();
        doc.active_image_mut().set(0, 0, RED);
        doc.set_layer_visible(1, false);
        doc.merge_layer_down();
        assert_eq!(doc.layers().len(), 1);
        assert_eq!(doc.active_image().get(0, 0), Some(Rgba::WHITE));
    }

    #[test]
    fn flatten_merges_what_is_visible() {
        let mut doc = Document::new(1, 1);
        doc.flatten();
        assert!(!doc.can_undo());
        doc.add_layer();
        doc.active_image_mut().set(0, 0, RED);
        doc.add_layer();
        doc.flatten();
        assert_eq!(names(&doc), ["Background"]);
        assert_eq!(doc.active(), 0);
        assert_eq!(doc.composite().get(0, 0), Some(RED));
    }

    #[test]
    fn visibility_change_is_an_undo_step_only_when_it_changes() {
        let mut doc = Document::new(1, 1);
        doc.set_layer_visible(0, true);
        doc.set_layer_visible(5, false);
        assert!(!doc.can_undo());
        doc.set_layer_visible(0, false);
        assert!(!doc.layers()[0].visible && doc.can_undo());
        doc.undo();
        assert!(doc.layers()[0].visible);
    }

    #[test]
    fn dragging_opacity_is_one_undo_step() {
        let mut doc = Document::new(1, 1);
        doc.set_layer_opacity(0, 255);
        doc.set_layer_opacity(3, 10);
        assert!(!doc.can_undo());
        doc.add_layer();
        doc.set_layer_opacity(0, 200);
        doc.set_layer_opacity(0, 100);
        doc.set_layer_opacity(1, 50);
        doc.set_layer_opacity(1, 40);
        assert_eq!(doc.undo.len(), 3);
        doc.undo();
        assert_eq!((doc.layers()[0].opacity, doc.layers()[1].opacity), (100, 255));
        doc.set_layer_opacity(0, 90);
        doc.undo();
        assert_eq!(doc.layers()[0].opacity, 100);
        doc.set_layer_opacity(0, 80);
        doc.add_layer();
        doc.set_layer_opacity(0, 70);
        doc.undo();
        assert_eq!(doc.layers()[0].opacity, 80);
    }

    #[test]
    fn undo_and_redo_walk_the_history() {
        let mut doc = Document::new(2, 1);
        doc.undo();
        doc.redo();
        doc.add_layer();
        doc.add_layer();
        doc.undo();
        assert_eq!(doc.layers().len(), 2);
        assert_eq!(doc.active(), 1);
        assert!(doc.can_redo());
        doc.undo();
        assert_eq!(doc.layers().len(), 1);
        assert_eq!(doc.active(), 0);
        assert!(!doc.can_undo() && !doc.is_dirty());
        doc.redo();
        doc.redo();
        assert_eq!(doc.layers().len(), 3);
        assert!(!doc.can_redo());
        doc.undo();
        doc.add_layer();
        assert!(!doc.can_redo());
    }

    #[test]
    fn history_is_limited() {
        let mut doc = Document::new(1, 1);
        for _ in 0..HISTORY_LIMIT + 5 {
            doc.add_layer();
        }
        for _ in 0..HISTORY_LIMIT + 5 {
            doc.undo();
        }
        assert_eq!(doc.layers().len(), 6);
    }

    #[test]
    fn dirty_follows_the_saved_state() {
        let mut doc = Document::new(1, 1);
        doc.add_layer();
        doc.mark_saved();
        assert!(!doc.is_dirty());
        doc.undo();
        assert!(doc.is_dirty());
        doc.redo();
        assert!(!doc.is_dirty());
        doc.undo();
        doc.add_layer();
        assert!(doc.is_dirty(), "a different change is not the saved state");
    }

    #[test]
    fn transform_applies_to_every_layer() {
        let mut doc = Document::new(3, 2);
        doc.add_layer();
        doc.transform(Image::rotate_clockwise);
        assert!(doc.layers().iter().all(|l| (l.image.width(), l.image.height()) == (2, 3)));
        assert_eq!((doc.width(), doc.height()), (2, 3));
        doc.undo();
        assert_eq!((doc.width(), doc.height()), (3, 2));
    }

    #[test]
    fn adjust_changes_only_the_active_layer() {
        let mut doc = Document::new(1, 1);
        doc.add_layer();
        doc.set_active(0);
        doc.adjust(Rgba::inverted);
        assert_eq!(doc.layers()[0].image.get(0, 0), Some(Rgba::BLACK));
        assert_eq!(doc.layers()[1].image.get(0, 0), Some(Rgba::TRANSPARENT));
        doc.undo();
        assert_eq!(doc.layers()[0].image.get(0, 0), Some(Rgba::WHITE));
    }

    fn first_pixel(doc: &Document) -> Rgba {
        doc.composite().get(0, 0).unwrap()
    }

    fn gray(v: u8) -> Rgba {
        Rgba::new(v, v, v, 255)
    }

    /// Grey 200 with a layer of grey 100 on top.
    fn two_grays() -> Document {
        let mut doc = Document::from_image(Image::new(2, 1, gray(200)));
        doc.add_layer();
        doc.active_image_mut().map(|_| gray(100));
        doc
    }

    #[test]
    fn layers_combine_in_their_blend_mode() {
        let mut doc = two_grays();
        doc.set_layer_blend(1, BlendMode::Multiply);
        assert_eq!(first_pixel(&doc), gray(78));
        doc.undo();
        assert_eq!(first_pixel(&doc), gray(100));
        doc.redo();
        doc.merge_layer_down();
        assert_eq!(first_pixel(&doc), gray(78));
    }

    #[test]
    fn blend_mode_respects_layer_opacity() {
        let mut doc = two_grays();
        doc.set_layer_blend(1, BlendMode::Multiply);
        doc.set_layer_opacity(1, 0);
        assert_eq!(first_pixel(&doc), gray(200));
    }

    #[test]
    fn unchanged_or_missing_layer_blend_is_not_a_step() {
        let mut doc = two_grays();
        let steps = doc.undo_steps();
        doc.set_layer_blend(1, BlendMode::Normal);
        doc.set_layer_blend(2, BlendMode::Xor);
        assert_eq!(doc.undo_steps(), steps);
    }

    #[test]
    fn previews_start_from_the_original_and_are_no_step() {
        let mut doc = Document::from_image(Image::new(2, 1, gray(200)));
        let halve = |c: Rgba| gray(c.r / 2);
        doc.preview(halve);
        doc.preview(halve);
        assert_eq!(first_pixel(&doc), gray(100));
        assert!(!doc.can_undo() && !doc.is_dirty());
        doc.cancel_preview();
        assert_eq!(first_pixel(&doc), gray(200));
    }

    #[test]
    fn adjusting_replaces_the_preview() {
        let mut doc = Document::from_image(Image::new(2, 1, gray(200)));
        doc.preview(Rgba::inverted);
        doc.adjust(|c| gray(c.r / 2));
        assert_eq!(first_pixel(&doc), gray(100));
        doc.cancel_preview();
        assert_eq!(first_pixel(&doc), gray(100));
        doc.undo();
        assert_eq!(first_pixel(&doc), gray(200));
    }

    #[test]
    fn previews_of_a_whole_image_can_be_kept() {
        let mut doc = two_grays();
        let before = doc.active_image().clone();
        let steps = doc.undo_steps();
        doc.keep_preview();
        assert_eq!(doc.undo_steps(), steps, "there is none");
        let (width, height) = (doc.width(), doc.height());
        doc.select(Some(Selection::from_points(width, height, [(0, 0)])));
        let (steps, changes) = (doc.undo_steps(), doc.changes());
        doc.preview_image(&Image::new(width, height, RED));
        doc.preview_image(&Image::new(width, height, gray(7)));
        assert!(doc.changes() > changes);
        assert_eq!((first_pixel(&doc), doc.undo_steps()), (gray(7), steps));
        assert_eq!(doc.active_image().pixels()[1..], before.pixels()[1..], "only what is selected");
        doc.keep_preview();
        assert_eq!((first_pixel(&doc), doc.undo_steps()), (gray(7), steps + 1));
        doc.undo();
        assert_eq!(doc.active_image(), &before);
    }

    #[test]
    fn previews_have_the_size_of_the_picture() {
        let mut doc = two_grays();
        let before = doc.active_image().clone();
        doc.preview_image(&Image::new(doc.width() + 1, doc.height(), RED));
        doc.preview_image(&Image::new(doc.width(), doc.height() + 1, RED));
        assert_eq!(doc.active_image(), &before);
    }

    #[test]
    fn other_changes_end_the_preview() {
        let mut doc = two_grays();
        doc.preview(Rgba::inverted);
        doc.set_active(0);
        assert_eq!(first_pixel(&doc), gray(100));

        doc.set_active(1);
        doc.adjust(|_| gray(50));
        doc.preview(Rgba::inverted);
        doc.undo();
        assert_eq!(first_pixel(&doc), gray(100));
        doc.preview(Rgba::inverted);
        doc.redo();
        assert_eq!(first_pixel(&doc), gray(50));
        doc.undo();
        assert_eq!(first_pixel(&doc), gray(100));
    }

    fn select(doc: &mut Document, points: &[(i32, i32)]) {
        let s = crate::Selection::from_points(doc.width(), doc.height(), points.iter().copied());
        doc.select(Some(s));
    }

    fn is_red(doc: &Document) -> Vec<bool> {
        doc.active_image().pixels().iter().map(|p| *p == RED).collect()
    }

    #[test]
    fn selecting_can_be_undone_but_is_no_unsaved_change() {
        let mut doc = Document::new(3, 1);
        select(&mut doc, &[(1, 0)]);
        assert!(doc.selection().is_some() && !doc.is_dirty());
        select(&mut doc, &[(1, 0)]);
        assert_eq!(doc.undo_steps(), 1, "the same selection is no step");
        doc.undo();
        assert!(doc.selection().is_none());
        doc.redo();
        assert!(doc.selection().unwrap().contains((1, 0)));
        doc.deselect();
        assert!(doc.selection().is_none());
        doc.deselect();
        assert_eq!(doc.undo_steps(), 2);
    }

    #[test]
    fn select_all_and_invert() {
        let mut doc = Document::new(2, 1);
        doc.invert_selection();
        assert!(doc.selection().is_none() && !doc.can_undo());
        doc.select_all();
        assert_eq!(doc.selection(), Some(&crate::Selection::full(2, 1)));
        select(&mut doc, &[(0, 0)]);
        doc.invert_selection();
        assert!(!doc.selection().unwrap().contains((0, 0)) && doc.selection().unwrap().contains((1, 0)));
    }

    #[test]
    fn adjustments_stay_inside_the_selection() {
        let mut doc = Document::new(3, 1);
        select(&mut doc, &[(1, 0)]);
        doc.preview(|_| RED);
        assert_eq!(is_red(&doc), [false, true, false]);
        doc.adjust(|_| RED);
        assert_eq!(is_red(&doc), [false, true, false]);
        assert_eq!(doc.selected_colors(), [RED]);
        doc.deselect();
        assert_eq!(doc.selected_colors(), [Rgba::WHITE, RED, Rgba::WHITE]);
    }

    #[test]
    fn erasing_deselects_and_filling_does_not() {
        let mut doc = Document::new(3, 1);
        doc.erase_selection();
        doc.fill_selection(RED);
        assert!(!doc.can_undo(), "nothing is selected");
        select(&mut doc, &[(1, 0)]);
        doc.fill_selection(RED);
        assert_eq!(is_red(&doc), [false, true, false]);
        assert!(doc.selection().is_some() && doc.is_dirty());
        doc.erase_selection();
        assert_eq!(doc.active_image().get(1, 0), Some(Rgba::TRANSPARENT));
        assert_eq!(doc.active_image().get(0, 0), Some(Rgba::WHITE));
        assert!(doc.selection().is_none());
        doc.undo();
        assert_eq!(is_red(&doc), [false, true, false]);
        assert!(doc.selection().is_some());
    }

    #[test]
    fn crop_keeps_the_selected_pixels_of_every_layer() {
        let mut doc = Document::new(4, 3);
        doc.crop_to_selection();
        assert!(!doc.can_undo());
        doc.add_layer();
        select(&mut doc, &[(1, 1), (2, 2)]);
        doc.crop_to_selection();
        assert_eq!((doc.width(), doc.height(), doc.layers().len()), (2, 2, 2));
        assert_eq!(doc.layers()[0].image.pixels(), [Rgba::WHITE, Rgba::TRANSPARENT, Rgba::TRANSPARENT, Rgba::WHITE]);
        assert!(doc.selection().is_none());
        doc.undo();
        assert_eq!((doc.width(), doc.height()), (4, 3));
        assert!(doc.selection().is_some());
    }

    #[test]
    fn turning_the_picture_deselects() {
        let mut doc = Document::new(3, 1);
        select(&mut doc, &[(1, 0)]);
        doc.transform(Image::rotate_clockwise);
        assert!(doc.selection().is_none());
        doc.undo();
        assert!(doc.selection().is_some());
    }

    /// A row of pixels with these red values.
    fn row(values: &[u8]) -> Document {
        let mut image = Image::new(values.len() as u32, 1, Rgba::WHITE);
        for (x, v) in (0..).zip(values) {
            image.set(x, 0, Rgba::new(*v, 0, 0, 255));
        }
        Document::from_image(image)
    }

    /// The red values of the active layer, 0 where it is transparent.
    fn values(doc: &Document) -> Vec<u8> {
        doc.active_image().pixels().iter().map(|p| if p.a == 0 { 0 } else { p.r }).collect()
    }

    fn selected_x(doc: &Document) -> Vec<i32> {
        (0..doc.width() as i32).filter(|x| doc.selection().is_some_and(|s| s.contains((*x, 0)))).collect()
    }

    #[test]
    fn copies_the_selected_pixels() {
        let mut doc = row(&[1, 2, 3, 4, 5]);
        assert!(doc.copy_selection().is_none());
        select(&mut doc, &[(1, 0), (3, 0)]);
        let piece = doc.copy_selection().unwrap();
        assert_eq!((piece.image().width(), piece.image().height()), (3, 1));
        assert_eq!(piece.image().get(0, 0), Some(Rgba::new(2, 0, 0, 255)));
        assert_eq!(piece.image().get(1, 0), Some(Rgba::TRANSPARENT), "not selected");
        assert_eq!(doc.undo_steps(), 1);
    }

    #[test]
    fn pastes_where_it_was_copied_and_selects_it() {
        let mut doc = row(&[1, 2, 3, 4, 5]);
        select(&mut doc, &[(1, 0), (3, 0)]);
        let piece = doc.copy_selection().unwrap();
        doc.erase_selection();
        assert_eq!(values(&doc), [1, 0, 3, 0, 5]);
        doc.paste(piece);
        assert_eq!(values(&doc), [1, 2, 3, 4, 5]);
        assert_eq!(selected_x(&doc), [1, 3]);
        doc.undo();
        assert_eq!((values(&doc), selected_x(&doc)), (vec![1, 0, 3, 0, 5], vec![]));
    }

    #[test]
    fn pastes_in_the_middle_when_it_would_stick_out() {
        let mut from = row(&[1, 2, 3, 4, 5]);
        select(&mut from, &[(3, 0), (4, 0)]);
        let piece = from.copy_selection().unwrap();
        let mut doc = row(&[9, 9, 9, 9]);
        doc.paste(piece.clone());
        assert_eq!(values(&doc), [9, 4, 5, 9]);
        let mut tall = Document::new(5, 5);
        tall.paste(Piece::from_image(Image::new(1, 7, RED)));
        assert_eq!(tall.selection().unwrap().bounds(), Some((2, 0, 1, 5)));
        assert_eq!(tall.lifted_at(), Some((2, -1)));
        // One that just fits stays.
        let mut doc = row(&[9, 9, 9, 9, 9]);
        doc.paste(piece);
        assert_eq!(values(&doc), [9, 9, 9, 4, 5]);
    }

    #[test]
    fn a_pasted_transparent_pixel_replaces_too() {
        let mut doc = row(&[1, 2]);
        doc.paste(Piece::from_image(Image::new(1, 1, Rgba::TRANSPARENT)));
        assert_eq!(values(&doc), [0, 2]);
    }

    #[test]
    fn moving_keeps_what_is_passed_over_and_what_leaves_the_picture() {
        let mut doc = row(&[1, 2, 3, 4]);
        select(&mut doc, &[(0, 0), (1, 0)]);
        doc.lift(false);
        doc.move_lifted((1, 0));
        assert_eq!((values(&doc), selected_x(&doc)), (vec![0, 1, 2, 4], vec![1, 2]));
        doc.move_lifted((3, 0));
        assert_eq!((values(&doc), selected_x(&doc)), (vec![0, 0, 3, 1], vec![3]));
        doc.move_lifted((9, 0));
        assert_eq!((values(&doc), selected_x(&doc)), (vec![0, 0, 3, 4], vec![]));
        // A second move takes the same pixels along, as its own undo step.
        doc.lift(false);
        doc.move_lifted((2, 0));
        assert_eq!((values(&doc), selected_x(&doc)), (vec![0, 0, 1, 2], vec![2, 3]));
        doc.undo();
        assert_eq!(values(&doc), [0, 0, 3, 4]);
        doc.undo();
        assert_eq!((values(&doc), selected_x(&doc)), (vec![1, 2, 3, 4], vec![0, 1]));
        doc.redo();
        doc.redo();
        assert_eq!(values(&doc), [0, 0, 1, 2]);
        assert_eq!(doc.lifted_at(), Some((2, 0)));
    }

    #[test]
    fn lifting_can_leave_a_copy() {
        let mut doc = row(&[1, 2, 3]);
        select(&mut doc, &[(0, 0)]);
        doc.lift(true);
        doc.move_lifted((2, 0));
        assert_eq!(values(&doc), [1, 2, 1]);
    }

    #[test]
    fn lifting_without_a_selection_takes_everything() {
        let mut doc = row(&[1, 2, 3]);
        doc.lift(false);
        doc.move_lifted((1, 0));
        assert_eq!(values(&doc), [0, 1, 2]);
    }

    #[test]
    fn any_other_change_puts_lifted_pixels_down() {
        let changes: [fn(&mut Document); 4] =
            [|d| d.adjust(|c| c), |d| d.deselect(), Document::add_layer, |d| d.set_active(0)];
        for (i, change) in changes.into_iter().enumerate() {
            let mut doc = row(&[1, 2, 3]);
            doc.add_layer();
            select(&mut doc, &[(0, 0)]);
            doc.lift(false);
            assert!(doc.lifted_at().is_some());
            doc.set_active(1);
            assert!(doc.lifted_at().is_some(), "the same layer");
            change(&mut doc);
            assert_eq!(doc.lifted_at(), None, "change {i}");
        }
        let mut doc = row(&[1]);
        doc.move_lifted((1, 0));
        assert_eq!(values(&doc), [1], "nothing is lifted");
    }

    #[test]
    fn expanding_the_canvas_fills_only_the_background_layer() {
        let mut doc = row(&[1, 2]);
        doc.add_layer();
        doc.expand_canvas(3, 2, RED);
        assert_eq!((doc.width(), doc.height()), (3, 2));
        let below = &doc.layers()[0].image;
        assert_eq!(
            (below.get(1, 0), below.get(2, 0), below.get(0, 1)),
            (Some(Rgba::new(2, 0, 0, 255)), Some(RED), Some(RED))
        );
        assert!(doc.layers()[1].image.pixels().iter().all(|p| *p == Rgba::TRANSPARENT));
        doc.expand_canvas(1, 5, RED);
        assert_eq!((doc.width(), doc.height()), (3, 5), "it never shrinks");
        assert_eq!(doc.undo_steps(), 3);
        doc.expand_canvas(3, 5, RED);
        assert_eq!(doc.undo_steps(), 3, "large enough already");
    }

    #[test]
    fn resizes_every_layer() {
        let mut doc = row(&[10, 20]);
        doc.add_layer();
        doc.select_all();
        doc.resize(4, 1, Resampling::Nearest);
        assert_eq!((doc.width(), doc.height()), (4, 1));
        assert!(doc.selection().is_none());
        assert_eq!(doc.active_image().pixels(), [Rgba::TRANSPARENT; 4]);
        doc.set_active(0);
        assert_eq!(values(&doc), [10, 10, 20, 20]);
        let steps = doc.undo_steps();
        doc.resize(4, 1, Resampling::Best);
        assert_eq!(doc.undo_steps(), steps, "nothing to do");
        doc.undo();
        assert_eq!((doc.width(), doc.selection().is_some()), (2, true));
    }

    #[test]
    fn canvas_size_keeps_the_picture_at_its_anchor() {
        let at = |x, y| Anchor { x, y };
        for (x, grown, shrunk) in [
            (Side::Start, [1, 2, 3, 9, 9, 9], [1, 2]),
            (Side::Middle, [9, 1, 2, 3, 9, 9], [1, 2]),
            (Side::End, [9, 9, 9, 1, 2, 3], [2, 3]),
        ] {
            let nine = Rgba::new(9, 0, 0, 255);
            let mut doc = row(&[1, 2, 3]);
            doc.resize_canvas(6, 1, at(x, Side::Start), nine);
            assert_eq!(values(&doc), grown, "{x:?}");
            let mut doc = row(&[1, 2, 3]);
            doc.resize_canvas(2, 1, at(x, Side::Start), nine);
            assert_eq!(values(&doc), shrunk, "{x:?}");
            let mut doc = row(&[1]);
            doc.resize_canvas(1, 3, at(Side::Start, x), nine);
            let expected = match x {
                Side::Start => [1, 9, 9],
                Side::Middle => [9, 1, 9],
                Side::End => [9, 9, 1],
            };
            assert_eq!(values(&doc), expected, "{x:?} down");
        }
    }
}
