//! The dialog in which adjustments and effects ask for their settings.

use std::cell::OnceCell;
use std::rc::Rc;

use adw::prelude::*;

/// Tells the value a setting has now.
type Value = Box<dyn Fn() -> i32>;

pub enum Setting {
    Slider {
        label: &'static str,
        min: i32,
        max: i32,
        default: i32,
    },
    /// Its value is 0 or 1.
    Check {
        label: &'static str,
        default: bool,
    },
}

impl Setting {
    /// Adds the widgets for it to `content`. Returns what tells its value, and
    /// calls `changed` whenever that changes.
    fn add_to(&self, content: &gtk::Box, changed: Rc<dyn Fn()>) -> Value {
        match *self {
            Setting::Slider { label, min, max, default } => {
                let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, min.into(), max.into(), 1.0);
                scale.set_digits(0);
                scale.set_draw_value(true);
                scale.set_value_pos(gtk::PositionType::Right);
                scale.set_width_request(260);
                scale.set_value(default.into());
                let label = gtk::Label::builder().label(label).xalign(0.0).mnemonic_widget(&scale).build();
                content.append(&label);
                content.append(&scale);
                scale.connect_value_changed(move |_| changed());
                Box::new(move || scale.value().round() as i32)
            }
            Setting::Check { label, default } => {
                let check = gtk::CheckButton::builder().label(label).active(default).build();
                content.append(&check);
                check.connect_toggled(move |_| changed());
                Box::new(move || check.is_active().into())
            }
        }
    }
}

/// Asks for the settings. `changed` runs at once and on every change; `done`
/// gets the final choice, or `None` when cancelled. Both get the values in
/// order.
pub fn ask(
    parent: &impl IsA<gtk::Widget>,
    title: &str,
    settings: &[Setting],
    changed: impl Fn(&adw::AlertDialog, Vec<i32>) + 'static,
    done: impl Fn(Option<Vec<i32>>) + 'static,
) {
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
    let dialog = adw::AlertDialog::builder().heading(title).extra_child(&content).build();
    dialog.add_responses(&[("cancel", "_Cancel"), ("apply", "_Apply")]);
    dialog.set_response_appearance("apply", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("apply"));
    dialog.set_close_response("cancel");

    // Filled in once all widgets are there; each of them needs all values.
    let current: Rc<OnceCell<Vec<Value>>> = Rc::default();
    let values = {
        let current = current.clone();
        move || current.get().map(|all| all.iter().map(|value| value()).collect::<Vec<_>>())
    };
    let show: Rc<dyn Fn()> = {
        let (values, dialog) = (values.clone(), dialog.downgrade());
        Rc::new(move || {
            if let (Some(values), Some(dialog)) = (values(), dialog.upgrade()) {
                changed(&dialog, values);
            }
        })
    };
    let _ = current.set(settings.iter().map(|s| s.add_to(&content, show.clone())).collect());
    show();
    dialog.connect_response(None, move |_, response| done(values().filter(|_| response == "apply")));
    dialog.present(Some(parent));
}
