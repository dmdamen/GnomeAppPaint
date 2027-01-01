//! The adjustments that ask for settings, with a live preview.

use adw::prelude::*;
use gnome_paint_core::{Rgba, adjust};

use crate::settings::{self, Setting};

/// Changes one pixel.
pub type PixelFn = Box<dyn Fn(Rgba) -> Rgba>;

pub struct Adjustment {
    pub action: &'static str,
    title: &'static str,
    settings: &'static [Setting],
    /// Gets the values of the settings, in order.
    pixel_fn: fn(&[i32]) -> PixelFn,
}

pub const ADJUSTMENTS: &[Adjustment] = &[
    Adjustment {
        action: "brightness-contrast",
        title: "Brightness and Contrast",
        settings: &[
            Setting::Slider { label: "Brightness", min: -100, max: 100, default: 0 },
            Setting::Slider { label: "Contrast", min: -100, max: 100, default: 0 },
        ],
        pixel_fn: |v| Box::new(adjust::brightness_contrast(v[0], v[1])),
    },
    Adjustment {
        action: "hue-saturation",
        title: "Hue and Saturation",
        settings: &[
            Setting::Slider { label: "Hue", min: -180, max: 180, default: 0 },
            Setting::Slider { label: "Saturation", min: 0, max: 200, default: 100 },
            Setting::Slider { label: "Lightness", min: -100, max: 100, default: 0 },
        ],
        pixel_fn: |v| Box::new(adjust::hue_saturation(v[0], v[1], v[2])),
    },
    Adjustment {
        action: "posterize",
        title: "Posterize",
        settings: &[Setting::Slider { label: "Levels", min: 2, max: 64, default: 16 }],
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
        settings::ask(
            parent,
            self.title,
            self.settings,
            move |_, values| preview((self.pixel_fn)(&values)),
            move |values| done(values.map(|v| (self.pixel_fn)(&v))),
        );
    }
}
