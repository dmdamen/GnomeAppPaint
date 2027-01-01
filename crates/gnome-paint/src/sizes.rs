//! The dialogs that ask for a new picture or canvas size.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gnome_paint_core::{Anchor, Resampling, Side, image, is_size_allowed, proportional};
use gtk::glib;

fn resampling_name(method: Resampling) -> &'static str {
    match method {
        Resampling::Best => "Best Quality",
        Resampling::Bicubic => "Bicubic",
        Resampling::Bilinear => "Bilinear",
        Resampling::Nearest => "Nearest Neighbor",
    }
}

const ANCHOR_NAMES: [[&str; 3]; 3] =
    [["Top Left", "Top", "Top Right"], ["Left", "Middle", "Right"], ["Bottom Left", "Bottom", "Bottom Right"]];

/// Asks for a new size of the picture.
pub fn ask_resize(parent: &impl IsA<gtk::Widget>, size: (u32, u32), done: impl Fn(u32, u32, Resampling) + 'static) {
    let quality = adw::ComboRow::builder()
        .title("Quality")
        .model(&gtk::StringList::new(&Resampling::ALL.map(resampling_name)))
        .build();
    let extra = quality.clone();
    ask(parent, "Resize", size, true, &extra, move |width, height| {
        done(width, height, Resampling::ALL[quality.selected() as usize % Resampling::ALL.len()]);
    });
}

/// Asks for a new size of the canvas, and where the picture stays on it.
pub fn ask_canvas(parent: &impl IsA<gtk::Widget>, size: (u32, u32), done: impl Fn(u32, u32, Anchor) + 'static) {
    let grid = gtk::Grid::builder().margin_top(6).margin_bottom(6).build();
    let anchor = Rc::new(Cell::new(Anchor::default()));
    let mut first: Option<gtk::CheckButton> = None;
    for (row, (y, names)) in (0..).zip(Side::ALL.into_iter().zip(ANCHOR_NAMES)) {
        for (column, (x, name)) in (0..).zip(Side::ALL.into_iter().zip(names)) {
            let here = Anchor { x, y };
            let button = gtk::CheckButton::builder().tooltip_text(name).active(here == anchor.get()).build();
            button.set_group(first.as_ref());
            let anchor = anchor.clone();
            button.connect_toggled(move |b| {
                if b.is_active() {
                    anchor.set(here);
                }
            });
            grid.attach(&button, column, row, 1, 1);
            first.get_or_insert(button);
        }
    }
    let row = adw::ActionRow::builder().title("Anchor").subtitle("Where the picture stays").build();
    row.add_suffix(&grid);
    ask(parent, "Canvas Size", size, false, &row, move |width, height| done(width, height, anchor.get()));
}

fn number_row(title: &str, max: u32, value: u32) -> adw::SpinRow {
    let row = adw::SpinRow::with_range(1.0, max.into(), 1.0);
    row.set_title(title);
    row.set_value(value.into());
    row
}

fn number(row: &adw::SpinRow) -> u32 {
    row.value().round() as u32
}

/// Asks for a size, starting from `size`, with the `extra` setting below it.
fn ask(
    parent: &impl IsA<gtk::Widget>,
    heading: &str,
    size: (u32, u32),
    in_proportion: bool,
    extra: &impl IsA<gtk::Widget>,
    done: impl Fn(u32, u32) + 'static,
) {
    let width = number_row("Width", image::MAX_SIDE, size.0);
    let height = number_row("Height", image::MAX_SIDE, size.1);
    let percent = number_row("Percentage", 10_000, 100);
    let linked = adw::SwitchRow::builder().title("Keep Proportions").active(in_proportion).build();
    let group = adw::PreferencesGroup::builder().width_request(320).build();
    group.add(&width);
    group.add(&height);
    group.add(&linked);
    group.add(&percent);
    group.add(extra);

    let dialog = adw::AlertDialog::builder().heading(heading).extra_child(&group).build();
    dialog.add_responses(&[("cancel", "_Cancel"), ("apply", "_Apply")]);
    dialog.set_response_appearance("apply", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("apply"));
    dialog.set_close_response("cancel");

    // Set while one field changes the others, which must not answer.
    let updating = Rc::new(Cell::new(false));
    let follow = |row: &adw::SpinRow, change: fn(&[adw::SpinRow; 3], bool, (u32, u32))| {
        let updating = updating.clone();
        row.connect_value_notify(glib::clone!(
            #[weak]
            width,
            #[weak]
            height,
            #[weak]
            percent,
            #[weak]
            linked,
            #[weak]
            dialog,
            move |_| {
                if !updating.replace(true) {
                    let rows = [width, height, percent];
                    change(&rows, linked.is_active(), size);
                    updating.set(false);
                    dialog.set_response_enabled("apply", is_size_allowed(number(&rows[0]), number(&rows[1])));
                }
            }
        ));
    };
    follow(&width, |[width, height, percent], linked, size| {
        if linked {
            height.set_value(proportional(size.1, size.0, number(width)).into());
            percent.set_value(proportional(100, size.0, number(width)).into());
        }
    });
    follow(&height, |[width, height, percent], linked, size| {
        if linked {
            width.set_value(proportional(size.0, size.1, number(height)).into());
            percent.set_value(proportional(100, size.1, number(height)).into());
        }
    });
    follow(&percent, |[width, height, percent], _, size| {
        width.set_value(proportional(size.0, 100, number(percent)).into());
        height.set_value(proportional(size.1, 100, number(percent)).into());
    });

    dialog.connect_response(None, move |_, response| {
        // A number still being typed counts too.
        width.update();
        height.update();
        let (width, height) = (number(&width), number(&height));
        if response == "apply" && is_size_allowed(width, height) {
            done(width, height);
        }
    });
    dialog.present(Some(parent));
}
