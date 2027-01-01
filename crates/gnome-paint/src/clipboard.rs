//! Pictures on the clipboard.

use gnome_paint_core::Piece;
use gtk::prelude::*;
use gtk::{gdk, glib};

use crate::file;

/// Offers `piece` as a picture to other programs, and as it is to Gnome Paint,
/// which then knows where it came from.
pub fn copy(clipboard: &gdk::Clipboard, piece: &Piece) -> Result<(), glib::BoolError> {
    let content = gdk::ContentProvider::new_union(&[
        gdk::ContentProvider::for_value(&file::to_texture(piece.image()).to_value()),
        gdk::ContentProvider::for_value(&glib::BoxedAnyObject::new(piece.clone()).to_value()),
    ]);
    clipboard.set_content(Some(&content))
}

/// What Gnome Paint itself put there last, if it is still there.
fn own_piece(clipboard: &gdk::Clipboard) -> Option<Piece> {
    let value = clipboard.content()?.value(glib::BoxedAnyObject::static_type()).ok()?;
    let object = value.get::<glib::BoxedAnyObject>().ok()?;
    let piece = object.try_borrow::<Piece>().ok()?;
    Some(piece.clone())
}

/// Calls `then` with the picture on the clipboard, or `None` without one.
pub fn read(clipboard: &gdk::Clipboard, then: impl FnOnce(Option<Piece>) + 'static) {
    if let Some(piece) = own_piece(clipboard) {
        then(Some(piece));
        return;
    }
    clipboard.read_texture_async(gtk::gio::Cancellable::NONE, move |result| {
        let image = result.ok().flatten().and_then(|t| file::from_texture(&t).ok());
        then(image.map(Piece::from_image));
    });
}
