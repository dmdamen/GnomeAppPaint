//! Everything in Gnome Paint that does not need GTK: pixels, layers, the
//! painting tools, undo history and the canvas view arithmetic.

pub mod adjust;
pub mod blend;
pub mod color;
pub mod document;
pub mod editor;
pub mod image;
pub mod piece;
pub mod raster;
pub mod selection;
pub mod view;

pub use blend::BlendMode;
pub use color::Rgba;
pub use document::{Document, Layer};
pub use editor::{Editor, Keys, ShapeStyle, Tool};
pub use image::Image;
pub use piece::Piece;
pub use selection::{CombineMode, Selection};
pub use view::View;
