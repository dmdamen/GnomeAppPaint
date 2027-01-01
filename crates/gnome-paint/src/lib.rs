//! The GTK 4 / libadwaita user interface. Painting, layers and history live
//! in `gnome-paint-core`; this crate only wires widgets to them.

pub mod adjustments;
pub mod application;
mod clipboard;
mod effects;
pub mod file;
mod lettering;
mod resources;
mod settings;
mod sizes;
pub mod window;

pub const APP_ID: &str = "io.github.dmdamen.GnomePaint";
