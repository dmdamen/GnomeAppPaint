//! The icons and style sheet built into the program.

use gtk::{gdk, gio};

const PREFIX: &str = "/io/github/dmdamen/GnomePaint";

/// Makes the icons and styles available on `display`.
pub fn load(display: &gdk::Display) {
    gio::resources_register_include!("gnome-paint.gresource").expect("the built-in resources are valid");
    gtk::IconTheme::for_display(display).add_resource_path(&format!("{PREFIX}/icons"));
    let css = gtk::CssProvider::new();
    css.load_from_resource(&format!("{PREFIX}/style.css"));
    gtk::style_context_add_provider_for_display(display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
}
