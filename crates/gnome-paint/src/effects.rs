//! The effects, with a live preview that is made in the background.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;
use gnome_paint_core::{Image, effect};
use gtk::{gio, glib};

use crate::settings::{self, Setting};

pub struct Effect {
    pub action: &'static str,
    pub title: &'static str,
    settings: &'static [Setting],
    /// Gets the values of the settings, in order.
    render: fn(&Image, &[i32]) -> Image,
}

const RADIUS_MAX: i32 = 200;
const ACROSS: Setting = Setting::Slider { label: "Center, left to right", min: -100, max: 100, default: 0 };
const DOWN: Setting = Setting::Slider { label: "Center, top to bottom", min: -100, max: 100, default: 0 };

fn center(across: i32, down: i32) -> (f64, f64) {
    (f64::from(across) / 100.0, f64::from(down) / 100.0)
}

/// By category, as in the menu.
pub const EFFECTS: &[(&str, &[Effect])] = &[
    (
        "Blurs",
        &[
            Effect {
                action: "gaussian-blur",
                title: "Gaussian Blur",
                settings: &[Setting::Slider { label: "Radius", min: 0, max: RADIUS_MAX, default: 2 }],
                render: |image, v| effect::gaussian_blur(image, v[0] as u32),
            },
            Effect {
                action: "motion-blur",
                title: "Motion Blur",
                settings: &[
                    Setting::Slider { label: "Angle", min: -180, max: 180, default: 25 },
                    Setting::Check { label: "Centered", default: true },
                    Setting::Slider { label: "Distance", min: 1, max: 200, default: 10 },
                ],
                render: |image, v| effect::motion_blur(image, v[0].into(), v[2] as u32, v[1] == 1),
            },
            Effect {
                action: "radial-blur",
                title: "Radial Blur",
                settings: &[
                    Setting::Slider { label: "Angle", min: 0, max: 360, default: 2 },
                    ACROSS,
                    DOWN,
                    Setting::Slider { label: "Quality", min: 1, max: 5, default: 2 },
                ],
                render: |image, v| effect::radial_blur(image, v[0].into(), v[3] as u32, center(v[1], v[2])),
            },
            Effect {
                action: "unfocus",
                title: "Unfocus",
                settings: &[Setting::Slider { label: "Radius", min: 1, max: RADIUS_MAX, default: 4 }],
                render: |image, v| effect::unfocus(image, v[0] as u32),
            },
            Effect {
                action: "zoom-blur",
                title: "Zoom Blur",
                settings: &[Setting::Slider { label: "Amount", min: 0, max: 100, default: 10 }, ACROSS, DOWN],
                render: |image, v| effect::zoom_blur(image, v[0] as u32, center(v[1], v[2])),
            },
        ],
    ),
    (
        "Noise",
        &[Effect {
            action: "median",
            title: "Median",
            settings: &[
                Setting::Slider { label: "Radius", min: 1, max: RADIUS_MAX, default: 10 },
                Setting::Slider { label: "Percentile", min: 0, max: 100, default: 50 },
            ],
            render: |image, v| effect::median(image, v[0] as u32, v[1] as u32),
        }],
    ),
    (
        "Photo",
        &[Effect {
            action: "sharpen",
            title: "Sharpen",
            settings: &[Setting::Slider { label: "Amount", min: 1, max: 20, default: 2 }],
            render: |image, v| effect::sharpen(image, v[0] as u32),
        }],
    ),
];

/// Renders what was asked for last, one at a time.
struct Renderer {
    effect: &'static Effect,
    source: Arc<Image>,
    wanted: RefCell<Option<Vec<i32>>>,
    busy: Cell<bool>,
    closed: Cell<bool>,
}

impl Renderer {
    /// Shows the effect with these settings as soon as it is ready. Until then
    /// the dialog cannot be applied.
    fn want(self: &Rc<Self>, dialog: &adw::AlertDialog, values: Vec<i32>, show: Rc<dyn Fn(&Image)>) {
        self.wanted.replace(Some(values));
        dialog.set_response_enabled("apply", false);
        if self.busy.replace(true) {
            return;
        }
        let (this, dialog) = (self.clone(), dialog.clone());
        glib::spawn_future_local(async move {
            while let Some(values) = this.wanted.take() {
                let (source, render) = (this.source.clone(), this.effect.render);
                let image = gio::spawn_blocking(move || render(&source, &values)).await;
                if this.closed.get() {
                    return;
                }
                if let Ok(image) = image {
                    show(&image);
                }
            }
            this.busy.set(false);
            dialog.set_response_enabled("apply", true);
        });
    }
}

impl Effect {
    /// Asks for the settings. `show` gets `source` with the effect, for every
    /// change; `done` whether to keep what it got last.
    pub fn ask(
        &'static self,
        parent: &impl IsA<gtk::Widget>,
        source: Image,
        show: impl Fn(&Image) + 'static,
        done: impl Fn(bool) + 'static,
    ) {
        let renderer = Rc::new(Renderer {
            effect: self,
            source: Arc::new(source),
            wanted: RefCell::default(),
            busy: Cell::default(),
            closed: Cell::default(),
        });
        let show: Rc<dyn Fn(&Image)> = Rc::new(show);
        let closing = renderer.clone();
        settings::ask(
            parent,
            self.title,
            self.settings,
            move |dialog, values| renderer.want(dialog, values, show.clone()),
            move |values| {
                closing.closed.set(true);
                done(values.is_some());
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centers_are_in_percent() {
        assert_eq!(center(50, -25), (0.5, -0.25));
    }
}
