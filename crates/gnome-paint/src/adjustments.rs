//! The adjustments that ask for settings, with a live preview.

use std::rc::Rc;

use adw::prelude::*;
use gnome_paint_core::{Rgba, adjust};

/// Changes one pixel.
pub type PixelFn = Box<dyn Fn(Rgba) -> Rgba>;

pub struct Slider {
    label: &'static str,
    min: i32,
    max: i32,
    default: i32,
}

pub struct Adjustment {
    pub action: &'static str,
    title: &'static str,
    sliders: &'static [Slider],
    /// Gets the slider values, in order.
    pixel_fn: fn(&[i32]) -> PixelFn,
}

pub const ADJUSTMENTS: &[Adjustment] = &[
    Adjustment {
        action: "brightness-contrast",
        title: "Brightness and Contrast",
        sliders: &[
            Slider { label: "Brightness", min: -100, max: 100, default: 0 },
            Slider { label: "Contrast", min: -100, max: 100, default: 0 },
        ],
        pixel_fn: |v| Box::new(adjust::brightness_contrast(v[0], v[1])),
    },
    Adjustment {
        action: "hue-saturation",
        title: "Hue and Saturation",
        sliders: &[
            Slider { label: "Hue", min: -180, max: 180, default: 0 },
            Slider { label: "Saturation", min: 0, max: 200, default: 100 },
            Slider { label: "Lightness", min: -100, max: 100, default: 0 },
        ],
        pixel_fn: |v| Box::new(adjust::hue_saturation(v[0], v[1], v[2])),
    },
    Adjustment {
        action: "posterize",
        title: "Posterize",
        sliders: &[Slider { label: "Levels", min: 2, max: 64, default: 16 }],
        pixel_fn: |v| Box::new(adjust::posterize(v[0] as u8)),
    },
];

impl Adjustment {
    /// Asks for the settings. `preview` runs at once and on every change;
    /// `done` gets the final choice, or `None` when cancelled.
    pub fn ask(
        &'static self,
        parent: &impl IsA<gtk::Widget>,
        preview: impl Fn(PixelFn) + 'static,
        done: impl Fn(Option<PixelFn>) + 'static,
    ) {
        let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
        let mut scales = Vec::new();
        for slider in self.sliders {
            let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, slider.min.into(), slider.max.into(), 1.0);
            scale.set_digits(0);
            scale.set_draw_value(true);
            scale.set_value_pos(gtk::PositionType::Right);
            scale.set_width_request(260);
            scale.set_value(slider.default.into());
            let label = gtk::Label::builder().label(slider.label).xalign(0.0).mnemonic_widget(&scale).build();
            content.append(&label);
            content.append(&scale);
            scales.push(scale);
        }

        let current = {
            let scales = scales.clone();
            Rc::new(move || {
                let values: Vec<i32> = scales.iter().map(|s| s.value().round() as i32).collect();
                (self.pixel_fn)(&values)
            })
        };
        let show = {
            let current = current.clone();
            Rc::new(move || preview(current()))
        };
        for scale in &scales {
            let show = show.clone();
            scale.connect_value_changed(move |_| show());
        }
        show();

        let dialog = adw::AlertDialog::builder().heading(self.title).extra_child(&content).build();
        dialog.add_responses(&[("cancel", "_Cancel"), ("apply", "_Apply")]);
        dialog.set_response_appearance("apply", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("apply"));
        dialog.set_close_response("cancel");
        dialog.connect_response(None, move |_, response| done((response == "apply").then(|| current())));
        dialog.present(Some(parent));
    }
}
