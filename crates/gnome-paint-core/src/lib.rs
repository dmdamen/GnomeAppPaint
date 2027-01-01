//! Everything in Gnome Paint that does not need GTK: pixels, layers, the
//! painting tools, undo history and the canvas view arithmetic.

pub mod adjust;
pub mod blend;
pub mod color;
pub mod curve;
pub mod document;
pub mod editor;
pub mod effect;
pub mod gradient;
pub mod image;
pub mod piece;
pub mod raster;
pub mod resample;
pub mod selection;
pub mod text;
pub mod view;

pub use blend::BlendMode;
pub use color::Rgba;
pub use document::{Anchor, Document, Layer, Side};
pub use editor::{Editor, Keys, ShapeStyle, Tool};
pub use gradient::GradientKind;
pub use image::{Image, is_size_allowed, proportional};
pub use piece::Piece;
pub use resample::Resampling;
pub use selection::{CombineMode, Selection};
pub use text::{Step, TextBuffer, TextLook};
pub use view::View;
