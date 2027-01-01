//! The main window: tools on the left, the canvas, layers on the right.

use std::cell::{Cell, Ref, RefCell};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gnome_paint_core::raster::{Point, to_spot};
use gnome_paint_core::{
    BlendMode, CombineMode, Document, Editor, GradientKind, Image, Keys, Piece, Rgba, Selection, ShapeStyle, Step,
    TextBuffer, Tool, View, adjust,
};
use gtk::{cairo, gdk, gio, glib, pango};

use crate::adjustments::ADJUSTMENTS;
use crate::effects::{EFFECTS, Effect};
use crate::resources;
use crate::{clipboard, file, lettering, sizes};

/// Size of a new picture.
pub const NEW_SIZE: (u32, u32) = (800, 600);

const SHAPE_STYLES: [(ShapeStyle, &str); 3] = [
    (ShapeStyle::Outline, "Outline"),
    (ShapeStyle::Filled, "Filled"),
    (ShapeStyle::OutlineAndFill, "Outline and Fill"),
];

const ALIGNMENTS: [(pango::Alignment, &str); 3] =
    [(pango::Alignment::Left, "Left"), (pango::Alignment::Center, "Center"), (pango::Alignment::Right, "Right")];

fn gradient_name(kind: GradientKind) -> &'static str {
    match kind {
        GradientKind::Linear => "Linear",
        GradientKind::Reflected => "Reflected",
        GradientKind::Diamond => "Diamond",
        GradientKind::Radial => "Radial",
        GradientKind::Conical => "Conical",
    }
}

/// The radius of a handle as it is drawn, and as it can be pressed.
const HANDLE_RADIUS: f64 = 4.5;
const HANDLE_REACH: f64 = 8.0;

fn combine_name(mode: CombineMode) -> &'static str {
    match mode {
        CombineMode::Replace => "Replace",
        CombineMode::Union => "Add",
        CombineMode::Exclude => "Subtract",
        CombineMode::Intersect => "Intersect",
        CombineMode::Xor => "Invert",
    }
}

/// Keys that a focused text field must be able to use first; as application
/// shortcuts they would never reach it.
const EDITING_SHORTCUTS: [(&str, &str); 6] = [
    ("<Control>a", "win.select-all"),
    ("<Control>x", "win.cut"),
    ("<Control>c", "win.copy"),
    ("<Control>v", "win.paste"),
    ("Delete", "win.erase-selection"),
    ("BackSpace", "win.fill-selection"),
];

/// Where a paste goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PasteInto {
    Layer,
    NewLayer,
}

/// Largest size of a layer thumbnail.
const THUMBNAIL: (u32, u32) = (48, 36);

fn tool_icon(tool: Tool) -> &'static str {
    match tool {
        Tool::RectangleSelect => "gnome-paint-rectangle-select-symbolic",
        Tool::EllipseSelect => "gnome-paint-ellipse-select-symbolic",
        Tool::Lasso => "gnome-paint-lasso-symbolic",
        Tool::MagicWand => "gnome-paint-magic-wand-symbolic",
        Tool::MovePixels => "gnome-paint-move-pixels-symbolic",
        Tool::MoveSelection => "gnome-paint-move-selection-symbolic",
        Tool::Pencil => "gnome-paint-pencil-symbolic",
        Tool::Brush => "gnome-paint-brush-symbolic",
        Tool::Eraser => "gnome-paint-eraser-symbolic",
        Tool::CloneStamp => "gnome-paint-clone-stamp-symbolic",
        Tool::Recolor => "gnome-paint-recolor-symbolic",
        Tool::Text => "gnome-paint-text-symbolic",
        Tool::Line => "gnome-paint-line-symbolic",
        Tool::Rectangle => "gnome-paint-rectangle-symbolic",
        Tool::RoundedRectangle => "gnome-paint-rounded-rectangle-symbolic",
        Tool::Ellipse => "gnome-paint-ellipse-symbolic",
        Tool::Fill => "gnome-paint-fill-symbolic",
        Tool::Gradient => "gnome-paint-gradient-symbolic",
        Tool::Picker => "color-select-symbolic",
    }
}

fn eye_icon(visible: bool) -> &'static str {
    if visible { "view-reveal-symbolic" } else { "view-conceal-symbolic" }
}

fn icon_button(icon: &str, action: &str, tip: &str) -> gtk::Button {
    gtk::Button::builder().icon_name(icon).action_name(action).tooltip_text(tip).css_classes(["flat"]).build()
}

fn blend_name(mode: BlendMode) -> &'static str {
    match mode {
        BlendMode::Normal => "Normal",
        BlendMode::Multiply => "Multiply",
        BlendMode::Additive => "Additive",
        BlendMode::ColorBurn => "Color Burn",
        BlendMode::ColorDodge => "Color Dodge",
        BlendMode::Reflect => "Reflect",
        BlendMode::Glow => "Glow",
        BlendMode::Overlay => "Overlay",
        BlendMode::Difference => "Difference",
        BlendMode::Negation => "Negation",
        BlendMode::Lighten => "Lighten",
        BlendMode::Darken => "Darken",
        BlendMode::Screen => "Screen",
        BlendMode::Xor => "Xor",
    }
}

/// Actions that only change the document.
/// A menu action: its name and what it does.
type Action<T> = (&'static str, fn(&mut T));

const DOCUMENT_ACTIONS: &[Action<Document>] = &[
    ("undo", Document::undo),
    ("redo", Document::redo),
    ("flip-horizontal", |d| d.transform(Image::flip_horizontal)),
    ("flip-vertical", |d| d.transform(Image::flip_vertical)),
    ("rotate-clockwise", |d| d.transform(Image::rotate_clockwise)),
    ("rotate-180", |d| d.transform(Image::rotate_180)),
    ("rotate-counter-clockwise", |d| d.transform(Image::rotate_counter_clockwise)),
    ("invert", |d| d.adjust(Rgba::inverted)),
    ("black-and-white", |d| d.adjust(Rgba::gray)),
    ("sepia", |d| d.adjust(adjust::sepia())),
    ("auto-level", |d| d.adjust(adjust::auto_level(&d.selected_colors()))),
    ("select-all", Document::select_all),
    ("deselect", Document::deselect),
    ("invert-selection", Document::invert_selection),
    ("erase-selection", Document::erase_selection),
    ("crop-to-selection", Document::crop_to_selection),
    ("layer-add", Document::add_layer),
    ("layer-delete", Document::delete_layer),
    ("layer-duplicate", Document::duplicate_layer),
    ("layer-up", Document::move_layer_up),
    ("layer-down", Document::move_layer_down),
    ("layer-merge-down", Document::merge_layer_down),
    ("flatten", Document::flatten),
];

/// Actions that only change the view.
const VIEW_ACTIONS: &[Action<View>] =
    &[("zoom-in", View::zoom_in), ("zoom-out", View::zoom_out), ("zoom-reset", |v| *v = View::default())];

/// A point on the canvas, or the way between two, in screen pixels.
type CanvasPoint = (f64, f64);

struct State {
    editor: Editor,
    view: View,
    /// Where Save writes; only ever a PNG.
    path: Option<PathBuf>,
}

pub struct Inner {
    pub window: adw::ApplicationWindow,
    pub title: adw::WindowTitle,
    pub toasts: adw::ToastOverlay,
    pub canvas: gtk::DrawingArea,
    pub tools: Vec<(Tool, gtk::ToggleButton)>,
    pub primary: gtk::ColorDialogButton,
    pub secondary: gtk::ColorDialogButton,
    pub width: gtk::SpinButton,
    pub shape_style: gtk::DropDown,
    /// Name of the chosen tool, before its options.
    pub tool_name: gtk::Label,
    tool_image: gtk::Image,
    /// What a new selection does to the old one.
    pub combine: gtk::DropDown,
    combine_option: gtk::Box,
    /// Soft edges or hard ones.
    pub antialias: gtk::CheckButton,
    width_option: gtk::Box,
    shape_option: gtk::Box,
    pub gradient: gtk::DropDown,
    /// Whether gradients change the transparency instead of the colors.
    pub gradient_alpha: gtk::CheckButton,
    gradient_option: gtk::Box,
    pub font: gtk::FontDialogButton,
    pub underline: gtk::ToggleButton,
    pub strikethrough: gtk::ToggleButton,
    pub alignment: gtk::DropDown,
    text_option: gtk::Box,
    /// Turns key presses into text, accents and the like included.
    pub im: gtk::IMMulticontext,
    pub canvas_keys: gtk::EventControllerKey,
    tolerance_option: gtk::Box,
    pub tolerance: gtk::SpinButton,
    pub layers: gtk::ListBox,
    pub opacity: gtk::Scale,
    pub blend: gtk::DropDown,
    thumbnails: RefCell<Vec<gtk::Picture>>,
    /// The canvas, with the layer panel beside or over it.
    pub split: adw::OverlaySplitView,
    pub layers_toggle: gtk::ToggleButton,
    /// Where the pointer is on the picture.
    pub position: gtk::Label,
    pub status: gtk::Label,
    /// The area around the canvas; strokes may start here.
    pub stage: adw::Bin,
    state: RefCell<State>,
    /// Start and offset of the drag in progress, on the canvas.
    last_drag: Cell<Option<(CanvasPoint, CanvasPoint)>>,
    /// Set while widgets are being updated from the document, so their
    /// change handlers do not write back.
    updating: Cell<bool>,
}

/// The window; cheap to clone.
#[derive(Clone)]
pub struct PaintWindow(Rc<Inner>);

impl Deref for PaintWindow {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl PaintWindow {
    pub fn new() -> PaintWindow {
        if let Some(display) = gdk::Display::default() {
            resources::load(&display);
        }
        let title = adw::WindowTitle::new("", "");
        let header = adw::HeaderBar::builder().title_widget(&title).build();
        for (icon, action, tip) in [
            ("document-open-symbolic", "win.open", "Open"),
            ("document-save-symbolic", "win.save", "Save"),
            ("edit-undo-symbolic", "win.undo", "Undo"),
            ("edit-redo-symbolic", "win.redo", "Redo"),
        ] {
            header.pack_start(&icon_button(icon, action, tip));
        }
        let menu = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .menu_model(&main_menu())
            .tooltip_text("Main Menu")
            .primary(true)
            .build();
        header.pack_end(&menu);
        let layers_toggle =
            gtk::ToggleButton::builder().icon_name("sidebar-show-right-symbolic").tooltip_text("Layers").build();
        header.pack_end(&layers_toggle);

        // The chosen tool and its options, like Paint.NET's toolbar.
        let width = gtk::SpinButton::with_range(1.0, 200.0, 1.0);
        let shape_style = gtk::DropDown::from_strings(&SHAPE_STYLES.map(|(_, n)| n));
        let tolerance = gtk::SpinButton::with_range(0.0, 100.0, 1.0);
        let tool_image = gtk::Image::new();
        let tool_name = gtk::Label::builder().css_classes(["heading"]).margin_end(12).build();
        // As high as its tallest option, so the canvas stays put.
        let options =
            gtk::Box::builder().spacing(6).margin_start(14).margin_end(6).margin_bottom(6).height_request(34).build();
        options.append(&tool_image);
        options.append(&tool_name);
        let option = |label: &str, widget: &gtk::Widget| {
            let option = gtk::Box::builder().spacing(6).margin_end(12).build();
            option.append(&gtk::Label::builder().label(label).css_classes(["dim-label"]).build());
            option.append(widget);
            options.append(&option);
            option
        };
        let combine = gtk::DropDown::from_strings(&CombineMode::ALL.map(combine_name));
        combine.set_tooltip_text(Some("Ctrl adds to the selection, Alt takes away"));
        let combine_option = option("Selection", combine.upcast_ref());
        let width_option = option("Width", width.upcast_ref());
        let antialias = gtk::CheckButton::builder().label("Antialiasing").margin_end(12).build();
        options.append(&antialias);
        let shape_option = option("Style", shape_style.upcast_ref());
        let gradient = gtk::DropDown::from_strings(&GradientKind::ALL.map(gradient_name));
        let gradient_option = option("Type", gradient.upcast_ref());
        let gradient_alpha = gtk::CheckButton::builder().label("Transparency").margin_end(12).build();
        gradient_alpha.set_tooltip_text(Some("Fade the picture out instead of painting colors"));
        options.append(&gradient_alpha);
        let font = gtk::FontDialogButton::new(Some(gtk::FontDialog::new()));
        font.set_font_desc(&pango::FontDescription::from_string("Sans 24"));
        font.set_tooltip_text(Some("Font"));
        let style_button = |icon: &str, tip: &str| {
            gtk::ToggleButton::builder().icon_name(icon).tooltip_text(tip).css_classes(["flat"]).build()
        };
        let underline = style_button("format-text-underline-symbolic", "Underline");
        let strikethrough = style_button("format-text-strikethrough-symbolic", "Strikethrough");
        let alignment = gtk::DropDown::from_strings(&ALIGNMENTS.map(|(_, name)| name));
        alignment.set_tooltip_text(Some("Alignment"));
        let text_option = gtk::Box::builder().spacing(6).margin_end(12).build();
        text_option.append(&font);
        text_option.append(&underline);
        text_option.append(&strikethrough);
        text_option.append(&alignment);
        options.append(&text_option);
        let tolerance_option = option("Tolerance %", tolerance.upcast_ref());
        let options_bar = gtk::ScrolledWindow::builder()
            .child(&options)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hscrollbar_policy(gtk::PolicyType::External)
            .build();

        // Tools, with the colors under them.
        let tool_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .margin_start(6)
            .margin_end(6)
            .margin_bottom(6)
            .build();
        let mut tools: Vec<(Tool, gtk::ToggleButton)> = Vec::new();
        let tool_grid = gtk::Grid::builder().row_spacing(2).column_spacing(2).build();
        tool_box.append(&tool_grid);
        for (i, tool) in (0..).zip(Tool::ALL) {
            let button = gtk::ToggleButton::builder()
                .icon_name(tool_icon(tool))
                .tooltip_text(tool.name())
                // So that the arrow keys keep going to the canvas.
                .focus_on_click(false)
                .css_classes(["flat", "tool-button"])
                .halign(gtk::Align::Center)
                .build();
            if let Some((_, first)) = tools.first() {
                button.set_group(Some(first));
            }
            tool_grid.attach(&button, i % 2, i / 2, 1, 1);
            tools.push((tool, button));
        }
        let color_well = |tip: &str| {
            let well = gtk::ColorDialogButton::new(Some(gtk::ColorDialog::new()));
            well.set_tooltip_text(Some(tip));
            well.add_css_class("color-well");
            well
        };
        let primary = color_well("Primary color (left button)");
        let secondary = color_well("Secondary color (right button)");
        let wells = gtk::Fixed::builder().margin_top(12).halign(gtk::Align::Center).build();
        wells.put(&secondary, 16.0, 16.0);
        wells.put(&primary, 0.0, 0.0);
        tool_box.append(&wells);
        tool_box.append(&icon_button("object-flip-horizontal-symbolic", "win.swap-colors", "Swap Colors"));
        let tool_bar = gtk::ScrolledWindow::builder()
            .child(&tool_box)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .build();

        // Canvas.
        let canvas = gtk::DrawingArea::builder()
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .margin_start(24)
            .margin_end(24)
            .margin_top(24)
            .margin_bottom(24)
            .css_classes(["picture"])
            .focusable(true)
            .build();
        canvas.set_cursor_from_name(Some("crosshair"));
        let stage = adw::Bin::builder().child(&canvas).build();
        let scroller = gtk::ScrolledWindow::builder()
            .child(&stage)
            .hexpand(true)
            .vexpand(true)
            .css_classes(["canvas-area"])
            .build();
        // A press on the canvas focuses it; that must not scroll.
        if let Some(viewport) = scroller.child().and_downcast::<gtk::Viewport>() {
            viewport.set_scroll_to_focus(false);
        }

        // Layers.
        let layers = gtk::ListBox::builder().css_classes(["navigation-sidebar"]).build();
        let opacity = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
        opacity.set_digits(0);
        opacity.set_draw_value(true);
        opacity.set_value_pos(gtk::PositionType::Right);
        opacity.set_hexpand(true);
        opacity.set_tooltip_text(Some("Layer opacity"));
        let blend = gtk::DropDown::from_strings(&BlendMode::ALL.map(blend_name));
        blend.set_tooltip_text(Some("Layer blend mode"));
        blend.set_hexpand(true);
        let layer_buttons = gtk::Box::builder().spacing(2).halign(gtk::Align::Center).build();
        for (icon, action, tip) in [
            ("list-add-symbolic", "win.layer-add", "Add New Layer"),
            ("list-remove-symbolic", "win.layer-delete", "Delete Layer"),
            ("edit-copy-symbolic", "win.layer-duplicate", "Duplicate Layer"),
            ("go-up-symbolic", "win.layer-up", "Move Layer Up"),
            ("go-down-symbolic", "win.layer-down", "Move Layer Down"),
        ] {
            layer_buttons.append(&icon_button(icon, action, tip));
        }
        let properties = gtk::Grid::builder()
            .row_spacing(6)
            .column_spacing(12)
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        for (row, (label, widget)) in
            [("Blend", blend.upcast_ref::<gtk::Widget>()), ("Opacity", opacity.upcast_ref())].into_iter().enumerate()
        {
            let label = gtk::Label::builder().label(label).xalign(0.0).css_classes(["dim-label"]).build();
            properties.attach(&label, 0, row as i32, 1, 1);
            properties.attach(widget, 1, row as i32, 1, 1);
        }
        let layer_panel =
            gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).margin_bottom(6).build();
        let heading = gtk::Label::builder().label("Layers").css_classes(["heading"]).xalign(0.0);
        layer_panel.append(&heading.margin_start(14).margin_top(12).build());
        layer_panel.append(&gtk::ScrolledWindow::builder().child(&layers).vexpand(true).build());
        layer_panel.append(&properties);
        layer_panel.append(&layer_buttons);

        let split = adw::OverlaySplitView::builder()
            .content(&scroller)
            .sidebar(&layer_panel)
            .sidebar_position(gtk::PackType::End)
            .min_sidebar_width(240.0)
            .max_sidebar_width(280.0)
            .hexpand(true)
            .build();
        split.bind_property("show-sidebar", &layers_toggle, "active").bidirectional().sync_create().build();
        let body = gtk::Box::builder().build();
        body.append(&tool_bar);
        body.append(&split);

        let position = gtk::Label::builder().xalign(0.0).hexpand(true).css_classes(["dim-label", "numeric"]).build();
        let status = gtk::Label::builder().css_classes(["numeric"]).margin_end(6).build();
        let status_bar = gtk::Box::builder().spacing(2).margin_start(14).margin_end(6).build();
        status_bar.append(&position);
        status_bar.append(&status);
        for (icon, action, tip) in [
            ("zoom-out-symbolic", "win.zoom-out", "Zoom Out"),
            ("zoom-original-symbolic", "win.zoom-reset", "Actual Size"),
            ("zoom-in-symbolic", "win.zoom-in", "Zoom In"),
        ] {
            status_bar.append(&icon_button(icon, action, tip));
        }

        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&body));
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.add_top_bar(&options_bar);
        view.set_content(Some(&toasts));
        view.add_bottom_bar(&status_bar);
        let window = adw::ApplicationWindow::builder()
            .default_width(1200)
            .default_height(800)
            .width_request(360)
            .height_request(300)
            .content(&view)
            .build();
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            700.0,
            adw::LengthUnit::Sp,
        ));
        narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(narrow);

        let editor = Editor::new(Document::new(NEW_SIZE.0, NEW_SIZE.1));
        let this = PaintWindow(Rc::new(Inner {
            window,
            title,
            toasts,
            canvas,
            tools,
            primary,
            secondary,
            width,
            shape_style,
            tool_name,
            tool_image,
            combine,
            combine_option,
            antialias,
            width_option,
            shape_option,
            gradient,
            gradient_alpha,
            gradient_option,
            font,
            underline,
            strikethrough,
            alignment,
            text_option,
            im: gtk::IMMulticontext::new(),
            canvas_keys: gtk::EventControllerKey::new(),
            tolerance_option,
            tolerance,
            layers,
            opacity,
            blend,
            thumbnails: RefCell::default(),
            split,
            layers_toggle,
            position,
            status,
            stage,
            last_drag: Cell::new(None),
            state: RefCell::new(State { editor, view: View::default(), path: None }),
            updating: Cell::new(false),
        }));
        this.connect();
        // Handlers hold only weak references, so the GTK window owns the
        // state until it is destroyed; callers may drop their handle.
        let owner = RefCell::new(Some(this.clone()));
        this.window.connect_destroy(move |_| drop(owner.take()));
        this.show_settings();
        this.refresh();
        this
    }

    fn weak(&self) -> std::rc::Weak<Inner> {
        Rc::downgrade(&self.0)
    }

    fn connect(&self) {
        let w = self.weak();
        let with = move |f: &dyn Fn(&PaintWindow)| {
            if let Some(inner) = w.upgrade() {
                f(&PaintWindow(inner));
            }
        };

        for (name, f) in DOCUMENT_ACTIONS {
            self.add_action(name, with.clone(), move |this| {
                f(&mut this.editor_mut().doc);
                this.refresh();
            });
        }
        for (name, f) in VIEW_ACTIONS {
            self.add_action(name, with.clone(), move |this| {
                f(&mut this.state.borrow_mut().view);
                this.refresh_view();
            });
        }
        for adjustment in ADJUSTMENTS {
            self.add_action(adjustment.action, with.clone(), move |this| {
                let (shown, chosen) = (this.weak(), this.weak());
                adjustment.ask(
                    &this.window,
                    move |f| {
                        if let Some(inner) = shown.upgrade() {
                            let this = PaintWindow(inner);
                            this.editor_mut().doc.preview(f);
                            this.refresh_view();
                        }
                    },
                    move |f| {
                        if let Some(inner) = chosen.upgrade() {
                            let this = PaintWindow(inner);
                            match f {
                                Some(f) => this.editor_mut().doc.adjust(f),
                                None => this.editor_mut().doc.cancel_preview(),
                            }
                            this.refresh_view();
                        }
                    },
                );
            });
        }
        for effect in EFFECTS.iter().flat_map(|(_, effects)| *effects) {
            self.add_action(effect.action, with.clone(), move |this| this.ask_effect(effect));
        }
        self.add_action("resize", with.clone(), |this| {
            let w = this.weak();
            sizes::ask_resize(&this.window, this.size(), move |width, height, method| {
                if let Some(this) = w.upgrade().map(PaintWindow) {
                    this.editor_mut().doc.resize(width, height, method);
                    this.refresh();
                }
            });
        });
        self.add_action("canvas-size", with.clone(), |this| {
            let w = this.weak();
            sizes::ask_canvas(&this.window, this.size(), move |width, height, anchor| {
                if let Some(this) = w.upgrade().map(PaintWindow) {
                    {
                        let mut e = this.editor_mut();
                        let background = e.secondary;
                        e.doc.resize_canvas(width, height, anchor, background);
                    }
                    this.refresh();
                }
            });
        });
        self.add_action("copy", with.clone(), |this| {
            this.copy();
        });
        self.add_action("cut", with.clone(), |this| {
            if this.copy() {
                this.editor_mut().doc.erase_selection();
                this.refresh();
            }
        });
        self.add_action("paste", with.clone(), |this| {
            let clipboard = this.window.clipboard();
            let has_text = clipboard.formats().union_deserialize_types().contains_type(glib::Type::STRING);
            if has_text && this.editor().text().is_some() {
                let w = this.weak();
                clipboard.read_text_async(gio::Cancellable::NONE, move |text| {
                    if let (Some(inner), Ok(Some(text))) = (w.upgrade(), text) {
                        PaintWindow(inner).canvas_type(&text);
                    }
                });
                return;
            }
            this.read_clipboard(|this, piece| this.paste(piece, PasteInto::Layer));
        });
        self.add_action("paste-new-layer", with.clone(), |this| {
            this.read_clipboard(|this, piece| this.paste(piece, PasteInto::NewLayer));
        });
        self.add_action("paste-new-image", with.clone(), |this| {
            this.read_clipboard(|this, piece| {
                this.confirm_discard(move |this| this.replace(Document::from_image(piece.image().clone()), None));
            });
        });
        self.add_action("fill-selection", with.clone(), |this| {
            {
                let mut e = this.editor_mut();
                let color = e.primary;
                e.doc.fill_selection(color);
            }
            this.refresh();
        });
        let keys = gtk::ShortcutController::new();
        for (key, action) in EDITING_SHORTCUTS {
            keys.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(key),
                Some(gtk::NamedAction::new(action)),
            ));
        }
        self.window.add_controller(keys);
        self.add_action("swap-colors", with.clone(), |this| {
            this.editor_mut().swap_colors();
            this.show_settings();
            this.refresh_view();
        });
        self.add_action("new", with.clone(), |this| {
            this.confirm_discard(|this| this.replace(Document::new(NEW_SIZE.0, NEW_SIZE.1), None));
        });
        self.add_action("open", with.clone(), |this| this.confirm_discard(PaintWindow::choose_file_to_open));
        self.add_action("save", with.clone(), |this| this.save(|_| {}));
        self.add_action("save-as", with.clone(), |this| this.choose_file_to_save(|_| {}));

        for (tool, button) in &self.tools {
            let (tool, with) = (*tool, with.clone());
            button.connect_toggled(move |b| {
                if b.is_active() {
                    with(&|this| {
                        this.editor_mut().tool = tool;
                        this.show_tool(tool);
                    });
                }
            });
        }
        for button in [&self.primary, &self.secondary] {
            let with = with.clone();
            button.connect_rgba_notify(move |_| with(&|this| this.read_settings()));
        }
        let read = with.clone();
        self.width.connect_value_changed(move |_| read(&|this| this.read_settings()));
        let read = with.clone();
        self.font.connect_font_desc_notify(move |_| read(&|this| this.read_settings()));
        for button in [&self.underline, &self.strikethrough] {
            let read = with.clone();
            button.connect_toggled(move |_| read(&|this| this.read_settings()));
        }
        let read = with.clone();
        self.alignment.connect_selected_notify(move |_| read(&|this| this.read_settings()));
        let read = with.clone();
        self.gradient.connect_selected_notify(move |_| read(&|this| this.read_settings()));
        let read = with.clone();
        self.gradient_alpha.connect_toggled(move |_| read(&|this| this.read_settings()));
        let read = with.clone();
        self.antialias.connect_toggled(move |_| read(&|this| this.read_settings()));
        let read = with.clone();
        self.tolerance.connect_value_changed(move |_| read(&|this| this.read_settings()));
        let read = with.clone();
        self.shape_style.connect_selected_notify(move |_| read(&|this| this.read_settings()));

        let read = with.clone();
        self.combine.connect_selected_notify(move |_| read(&|this| this.read_settings()));

        let select = with.clone();
        self.layers.connect_row_selected(move |_, row| {
            if let Some(row) = row {
                let index = row.index();
                select(&|this| this.select_layer_row(index));
            }
        });
        let set = with.clone();
        self.opacity.connect_value_changed(move |scale| {
            let value = scale.value();
            set(&|this| this.set_opacity(value));
        });

        let set = with.clone();
        self.blend.connect_selected_notify(move |blend| {
            let selected = blend.selected();
            set(&|this| this.set_blend(selected));
        });

        let draw = with.clone();
        self.canvas.set_draw_func(move |_, cr, w, h| draw(&|this| this.draw(cr, w, h)));
        // On the stage, so that a stroke can start beside the picture.
        let drag = gtk::GestureDrag::builder().button(0).build();
        let press = with.clone();
        drag.connect_drag_begin(move |g, x, y| {
            press(&|this| {
                let (x, y) = this.stage_to_canvas(x, y);
                this.canvas_press_with(x, y, g.current_button(), g.current_event_state());
            });
        });
        let motion = with.clone();
        drag.connect_drag_update(move |g, dx, dy| {
            if let Some((x, y)) = g.start_point() {
                motion(&|this| this.canvas_drag_with(this.stage_to_canvas(x, y), (dx, dy), g.current_event_state()));
            }
        });
        let release = with.clone();
        drag.connect_drag_end(move |_, _, _| release(&|this| this.canvas_release()));
        self.stage.add_controller(drag);
        let pointer = gtk::EventControllerMotion::new();
        let motion = with.clone();
        pointer.connect_motion(move |_, x, y| motion(&|this| this.canvas_motion(x, y)));
        let leave = with.clone();
        pointer.connect_leave(move |_| leave(&|this| this.position.set_label("")));
        self.canvas.add_controller(pointer);
        let typed = with.clone();
        self.im.connect_commit(move |_, text| typed(&|this| this.canvas_type(text)));
        self.im.set_client_widget(Some(&self.canvas));
        let focus = gtk::EventControllerFocus::new();
        let im = self.im.clone();
        focus.connect_enter(move |_| im.focus_in());
        let im = self.im.clone();
        focus.connect_leave(move |_| im.focus_out());
        self.canvas.add_controller(focus);
        let keys = self.canvas_keys.clone();
        let w = self.weak();
        keys.connect_key_pressed(move |_, key, _, held| {
            let moved = w.upgrade().is_some_and(|inner| PaintWindow(inner).canvas_key(key, held));
            if moved { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
        let modifiers = with.clone();
        keys.connect_modifiers(move |_, held| {
            modifiers(&|this| this.canvas_modifiers(held));
            glib::Propagation::Proceed
        });
        self.canvas.add_controller(keys);

        let close = with;
        self.window.connect_close_request(move |_| {
            let stop = Cell::new(false);
            close(&|this| stop.set(this.on_close_request()));
            if stop.get() { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
    }

    fn add_action(
        &self,
        name: &str,
        with: impl Fn(&dyn Fn(&PaintWindow)) + 'static,
        f: impl Fn(&PaintWindow) + 'static,
    ) {
        let action = gio::SimpleAction::new(name, None);
        action.connect_activate(move |_, _| {
            with(&|this| {
                // A key may come while the pointer still draws: that ends the
                // stroke, which would not fit the changed picture.
                this.canvas_release();
                f(this);
            });
        });
        self.window.add_action(&action);
    }

    // State -------------------------------------------------------------------

    pub fn editor(&self) -> Ref<'_, Editor> {
        Ref::map(self.state.borrow(), |s| &s.editor)
    }

    fn editor_mut(&self) -> std::cell::RefMut<'_, Editor> {
        std::cell::RefMut::map(self.state.borrow_mut(), |s| &mut s.editor)
    }

    pub fn view(&self) -> View {
        self.state.borrow().view
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.state.borrow().path.clone()
    }

    pub fn is_action_enabled(&self, name: &str) -> bool {
        self.window.lookup_action(name).is_some_and(|a| a.is_enabled())
    }

    fn set_action_enabled(&self, name: &str, enabled: bool) {
        if let Some(action) = self.window.lookup_action(name).and_downcast::<gio::SimpleAction>() {
            action.set_enabled(enabled);
        }
    }

    // Widgets <-> editor ------------------------------------------------------

    /// Runs `f` with change handlers muted.
    fn updating(&self, f: impl FnOnce()) {
        self.updating.set(true);
        f();
        self.updating.set(false);
    }

    /// Copies the tool settings from the editor to the widgets.
    fn show_settings(&self) {
        let (tool, primary, secondary, width, antialias, style, tolerance) = {
            let e = self.editor();
            (e.tool, e.primary, e.secondary, e.width, e.antialias, e.shape_style, e.tolerance)
        };
        self.updating(|| {
            for (t, button) in &self.tools {
                button.set_active(*t == tool);
            }
            self.show_tool(tool);
            self.primary.set_rgba(&to_gdk(primary));
            self.secondary.set_rgba(&to_gdk(secondary));
            self.width.set_value(f64::from(width));
            self.antialias.set_active(antialias);
            let style = SHAPE_STYLES.iter().position(|(s, _)| *s == style).unwrap_or(0);
            self.shape_style.set_selected(style as u32);
            self.tolerance.set_value(f64::from(tolerance));
        });
    }

    /// Shows the name of `tool` and only the options it uses.
    fn show_tool(&self, tool: Tool) {
        self.tool_image.set_icon_name(Some(tool_icon(tool)));
        self.tool_name.set_label(tool.name());
        self.combine_option.set_visible(tool.selects());
        self.width_option.set_visible(tool.uses_width());
        self.antialias.set_visible(tool.uses_antialias());
        self.shape_option.set_visible(tool.uses_shape_style());
        self.gradient_option.set_visible(tool == Tool::Gradient);
        self.gradient_alpha.set_visible(tool == Tool::Gradient);
        self.text_option.set_visible(tool == Tool::Text);
        self.tolerance_option.set_visible(tool.uses_tolerance());
        self.update_typing();
        self.canvas.queue_draw();
    }

    /// Copies the tool settings from the widgets to the editor.
    fn read_settings(&self) {
        if self.updating.get() {
            return;
        }
        let mut e = self.editor_mut();
        e.primary = from_gdk(&self.primary.rgba());
        e.secondary = from_gdk(&self.secondary.rgba());
        e.width = self.width.value_as_int() as u32;
        e.antialias = self.antialias.is_active();
        e.shape_style = SHAPE_STYLES[self.shape_style.selected() as usize % SHAPE_STYLES.len()].0;
        e.combine = CombineMode::ALL[self.combine.selected() as usize % CombineMode::ALL.len()];
        e.tolerance = self.tolerance.value_as_int() as u8;
        e.gradient = GradientKind::ALL[self.gradient.selected() as usize % GradientKind::ALL.len()];
        e.gradient_alpha = self.gradient_alpha.is_active();
        let changed = e.update_figure();
        drop(e);
        if changed {
            self.show_text();
            self.refresh_view();
        }
    }

    /// Updates everything after the document changed.
    pub fn refresh(&self) {
        self.refresh_layers();
        self.refresh_view();
    }

    fn refresh_layers(&self) {
        let (rows, active) = {
            let e = self.editor();
            let rows: Vec<(String, bool)> = e.doc.layers().iter().rev().map(|l| (l.name.clone(), l.visible)).collect();
            (rows, e.doc.layers().len() - 1 - e.doc.active())
        };
        self.updating(|| {
            self.layers.remove_all();
            let mut thumbnails = Vec::new();
            let count = rows.len();
            for (row_index, (name, visible)) in rows.into_iter().enumerate() {
                let eye = gtk::ToggleButton::builder()
                    .active(visible)
                    .icon_name(eye_icon(visible))
                    .tooltip_text("Visible")
                    .valign(gtk::Align::Center)
                    .css_classes(["flat", "circular", "layer-eye"])
                    .build();
                let w = self.weak();
                let index = count - 1 - row_index;
                eye.connect_toggled(move |eye| {
                    eye.set_icon_name(eye_icon(eye.is_active()));
                    if let Some(inner) = w.upgrade() {
                        PaintWindow(inner).set_layer_visible(index, eye.is_active());
                    }
                });
                let thumbnail = gtk::Picture::builder()
                    .can_shrink(false)
                    .halign(gtk::Align::Center)
                    .valign(gtk::Align::Center)
                    .css_classes(["layer-thumbnail"])
                    .overflow(gtk::Overflow::Hidden)
                    .build();
                let frame = adw::Bin::builder()
                    .child(&thumbnail)
                    .width_request(THUMBNAIL.0 as i32)
                    .height_request(THUMBNAIL.1 as i32)
                    .build();
                thumbnails.push(thumbnail);
                let label = gtk::Label::builder()
                    .label(name)
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .build();
                let row_box = gtk::Box::builder().spacing(12).margin_top(6).margin_bottom(6).build();
                row_box.append(&frame);
                row_box.append(&label);
                row_box.append(&eye);
                let row = gtk::ListBoxRow::builder().child(&row_box).build();
                self.layers.append(&row);
            }
            self.thumbnails.replace(thumbnails);
            self.layers.select_row(self.layers.row_at_index(active as i32).as_ref());
        });
    }

    fn refresh_thumbnails(&self) {
        let e = self.editor();
        for (picture, layer) in self.thumbnails.borrow().iter().zip(e.doc.layers().iter().rev()) {
            let small = layer.image.thumbnail(THUMBNAIL.0, THUMBNAIL.1);
            picture.set_paintable(Some(&file::to_texture(&small)));
        }
    }

    fn refresh_view(&self) {
        self.update_typing();
        self.refresh_thumbnails();
        let (size, title, status, opacity, blend, can) = {
            let s = self.state.borrow();
            let doc = &s.editor.doc;
            let size = (doc.width(), doc.height());
            let layers = doc.layers().len();
            let selected = doc.selection().is_some();
            let can = [
                ("undo", doc.can_undo()),
                ("redo", doc.can_redo()),
                ("copy", selected),
                ("cut", selected),
                ("deselect", selected),
                ("invert-selection", selected),
                ("erase-selection", selected),
                ("fill-selection", selected),
                ("crop-to-selection", selected),
                ("layer-delete", layers > 1),
                ("layer-merge-down", doc.active() > 0),
                ("layer-down", doc.active() > 0),
                ("layer-up", doc.active() + 1 < layers),
                ("flatten", layers > 1),
            ];
            let layer = &doc.layers()[doc.active()];
            let opacity = f64::from(layer.opacity) * 100.0 / 255.0;
            let blend = BlendMode::ALL.iter().position(|m| *m == layer.blend).unwrap_or(0);
            let title = file::title(s.path.as_deref(), doc.is_dirty());
            (s.view.content_size(size), title, s.view.status(size), opacity.round(), blend, can)
        };
        for (name, enabled) in can {
            self.set_action_enabled(name, enabled);
        }
        self.title.set_title(&title);
        self.window.set_title(Some(&format!("{title} – Gnome Paint")));
        self.status.set_label(&status);
        self.canvas.set_content_width(size.0);
        self.canvas.set_content_height(size.1);
        self.updating(|| {
            self.opacity.set_value(opacity);
            self.blend.set_selected(blend as u32);
        });
        self.canvas.queue_draw();
    }

    fn select_layer_row(&self, row: i32) {
        if self.updating.get() {
            return;
        }
        {
            let mut e = self.editor_mut();
            let index = e.doc.layers().len() as i32 - 1 - row;
            e.doc.set_active(index as usize);
        }
        self.refresh_view();
    }

    fn set_layer_visible(&self, index: usize, visible: bool) {
        if self.updating.get() {
            return;
        }
        self.editor_mut().doc.set_layer_visible(index, visible);
        self.refresh_view();
    }

    fn set_opacity(&self, percent: f64) {
        if self.updating.get() {
            return;
        }
        {
            let mut e = self.editor_mut();
            let active = e.doc.active();
            e.doc.set_layer_opacity(active, (percent * 255.0 / 100.0).round() as u8);
        }
        self.refresh_view();
    }

    fn set_blend(&self, selected: u32) {
        if self.updating.get() {
            return;
        }
        {
            let mut e = self.editor_mut();
            let active = e.doc.active();
            e.doc.set_layer_blend(active, BlendMode::ALL[selected as usize % BlendMode::ALL.len()]);
        }
        self.refresh_view();
    }

    // Canvas -------------------------------------------------------------------

    fn to_image(&self, x: f64, y: f64) -> (i32, i32) {
        let s = self.state.borrow();
        let size = (s.editor.doc.width(), s.editor.doc.height());
        s.view.to_image((self.canvas.width(), self.canvas.height()), size, (x, y))
    }

    /// Stage point (x, y) as a canvas point.
    pub fn stage_to_canvas(&self, x: f64, y: f64) -> (f64, f64) {
        let p = self.stage.compute_point(&self.canvas, &gtk::graphene::Point::new(x as f32, y as f32));
        p.map_or((x, y), |p| (f64::from(p.x()), f64::from(p.y())))
    }

    /// Handles are as large on the screen at every zoom.
    fn update_handle_reach(&self) {
        let mut s = self.state.borrow_mut();
        s.editor.handle_reach = HANDLE_REACH / s.view.zoom;
    }

    /// The pointer moved to canvas point (x, y).
    pub fn canvas_motion(&self, x: f64, y: f64) {
        let (x, y) = self.to_image(x, y);
        self.update_handle_reach();
        let idle = if self.editor().tool == Tool::Text { "text" } else { "crosshair" };
        let cursor = if self.editor().handle_at((x, y)).is_some() { "grab" } else { idle };
        self.canvas.set_cursor_from_name(Some(cursor));
        let inside = self.editor().doc.active_image().get(x, y).is_some();
        self.position.set_label(&if inside { format!("{x}, {y}") } else { String::new() });
    }

    /// A press of mouse `button` (`gdk::BUTTON_PRIMARY`, …) on the canvas at
    /// widget point (x, y).
    pub fn canvas_press(&self, x: f64, y: f64, button: u32) {
        self.canvas_press_with(x, y, button, gdk::ModifierType::empty());
    }

    /// The same, with `held` modifier keys.
    pub fn canvas_press_with(&self, x: f64, y: f64, button: u32, held: gdk::ModifierType) {
        let keys = Keys {
            ctrl: held.contains(gdk::ModifierType::CONTROL_MASK),
            alt: held.contains(gdk::ModifierType::ALT_MASK),
        };
        self.canvas.grab_focus();
        self.update_handle_reach();
        let p = self.to_image(x, y);
        if button == gdk::BUTTON_PRIMARY
            && let Some(index) = self.text_index_at(p)
        {
            self.edit_text(|t| t.set_cursor(index));
            return;
        }
        let (tool, no_source) = {
            let mut e = self.editor_mut();
            e.press_with(p, button == gdk::BUTTON_SECONDARY, keys);
            (e.tool, e.clone_source().is_none())
        };
        match tool {
            // These pick colors.
            Tool::Picker | Tool::Recolor => self.show_settings(),
            Tool::CloneStamp if no_source => self.toast("Ctrl+click first to choose where to copy from"),
            _ => {}
        }
        self.show_text();
        self.update_typing();
        self.canvas.queue_draw();
    }

    /// The pointer moved `offset` away from where the drag started.
    pub fn canvas_drag(&self, start: (f64, f64), offset: (f64, f64)) {
        self.canvas_drag_with(start, offset, gdk::ModifierType::empty());
    }

    /// The same, with `held` modifier keys: Shift makes squares and straight
    /// angles.
    pub fn canvas_drag_with(&self, start: (f64, f64), offset: (f64, f64), held: gdk::ModifierType) {
        self.last_drag.set(Some((start, offset)));
        let p = self.to_image(start.0 + offset.0, start.1 + offset.1);
        self.editor_mut().drag_with(p, held.contains(gdk::ModifierType::SHIFT_MASK));
        self.show_text();
        self.canvas.queue_draw();
    }

    /// Other modifier keys are `held` from now on, maybe during a drag.
    pub fn canvas_modifiers(&self, held: gdk::ModifierType) {
        if let Some((start, offset)) = self.last_drag.get() {
            self.canvas_drag_with(start, offset, held);
        }
    }

    pub fn canvas_release(&self) {
        self.last_drag.set(None);
        self.editor_mut().release();
        self.refresh_view();
    }

    fn ask_effect(&self, effect: &'static Effect) {
        let (shown, chosen) = (self.weak(), self.weak());
        let (source, changes) = {
            let e = self.editor();
            (e.doc.active_image().clone(), Cell::new(e.doc.changes()))
        };
        effect.ask(
            &self.window,
            source,
            move |image| {
                // Not if something else changed the picture meanwhile.
                if let Some(this) = shown.upgrade().map(PaintWindow)
                    && this.editor().doc.changes() == changes.get()
                {
                    this.editor_mut().doc.preview_image(image);
                    changes.set(this.editor().doc.changes());
                    this.refresh_view();
                }
            },
            move |keep| {
                if let Some(this) = chosen.upgrade().map(PaintWindow) {
                    if keep {
                        this.editor_mut().doc.keep_preview();
                    } else {
                        this.editor_mut().doc.cancel_preview();
                    }
                    this.refresh_view();
                }
            },
        );
    }

    // Text ----------------------------------------------------------------------

    fn text_style(&self) -> lettering::Style {
        lettering::Style {
            font: self.font.font_desc().unwrap_or_default(),
            underline: self.underline.is_active(),
            strikethrough: self.strikethrough.is_active(),
            alignment: ALIGNMENTS[self.alignment.selected() as usize % ALIGNMENTS.len()].0,
            antialias: self.antialias.is_active(),
        }
    }

    /// Lays out the text being typed, if any, and shows it in the picture.
    fn show_text(&self) {
        let look = {
            let e = self.editor();
            let (Some(text), Some(at)) = (e.text(), e.text_at()) else { return };
            lettering::look(text, &self.text_style(), at, (e.doc.width(), e.doc.height()))
        };
        self.update_handle_reach();
        self.editor_mut().show_text(look);
    }

    /// Key presses go to the input method only while text is being typed.
    fn update_typing(&self) {
        let context = self.editor().text().map(|_| self.im.clone().upcast::<gtk::IMContext>());
        if self.canvas_keys.im_context() != context {
            self.im.reset();
            self.canvas_keys.set_im_context(context.as_ref());
        }
    }

    /// Changes the text being typed; returns whether there is one.
    fn edit_text(&self, f: impl FnOnce(&mut TextBuffer)) -> bool {
        let found = self.editor_mut().edit_text(f);
        if found {
            self.show_text();
            self.refresh_view();
        }
        found
    }

    /// Adds `text` to the text being typed, if any.
    pub fn canvas_type(&self, text: &str) {
        self.edit_text(|t| t.insert(text));
    }

    /// The place in the text that a click at pixel `p` means: one on the text
    /// or close to it, but not on its handle.
    fn text_index_at(&self, p: Point) -> Option<usize> {
        let e = self.editor();
        let look = e.text_look()?;
        let near = look.caret.1 / 2;
        let (from, to) = look.bounds;
        let inside = (from.0 - near..to.0 + near).contains(&p.0) && (from.1 - near..to.1 + near).contains(&p.1);
        if !inside || e.handle_at(p).is_some() {
            return None;
        }
        Some(lettering::index_at(e.text()?, &self.text_style(), e.text_at()?, p))
    }

    /// A key pressed while typing; returns whether it was used. Letters come
    /// through the input method instead.
    fn text_key(&self, key: gdk::Key, held: gdk::ModifierType) -> bool {
        if held.contains(gdk::ModifierType::ALT_MASK) {
            return false;
        }
        let ctrl = held.contains(gdk::ModifierType::CONTROL_MASK);
        let step = if ctrl { Step::Word } else { Step::Char };
        match key {
            gdk::Key::Left => self.edit_text(|t| t.left(step)),
            gdk::Key::Right => self.edit_text(|t| t.right(step)),
            gdk::Key::Home => self.edit_text(|t| t.home(ctrl)),
            gdk::Key::End => self.edit_text(|t| t.end(ctrl)),
            gdk::Key::Up | gdk::Key::Down => {
                let style = self.text_style();
                self.edit_text(|t| t.set_cursor(lettering::index_beside(t, &style, key == gdk::Key::Down)))
            }
            gdk::Key::BackSpace => self.edit_text(|t| t.backspace(step)),
            gdk::Key::Delete => self.edit_text(|t| t.delete(step)),
            gdk::Key::Return | gdk::Key::KP_Enter => self.edit_text(|t| t.insert("\n")),
            gdk::Key::Escape => {
                self.editor_mut().finish_figure();
                self.refresh_view();
                true
            }
            _ => false,
        }
    }

    /// A key pressed on the canvas. The arrows move what is selected with the
    /// move tools: one pixel, or ten with Ctrl. Enter finishes a line or
    /// gradient that has handles and Escape takes it back. While typing text,
    /// keys edit that. Returns whether the key was used.
    pub fn canvas_key(&self, key: gdk::Key, held: gdk::ModifierType) -> bool {
        if self.editor().text().is_some() {
            return self.text_key(key, held);
        }
        let (dx, dy) = match key {
            gdk::Key::Left => (-1, 0),
            gdk::Key::Right => (1, 0),
            gdk::Key::Up => (0, -1),
            gdk::Key::Down => (0, 1),
            gdk::Key::Escape => {
                let used = self.editor_mut().cancel_figure();
                self.refresh();
                return used;
            }
            gdk::Key::Return | gdk::Key::KP_Enter => {
                let used = !self.editor().handles().is_empty();
                self.editor_mut().finish_figure();
                self.canvas.queue_draw();
                return used;
            }
            _ => return false,
        };
        let step = if held.contains(gdk::ModifierType::CONTROL_MASK) { 10 } else { 1 };
        let moved = self.editor_mut().nudge(dx * step, dy * step);
        if moved {
            self.refresh();
        }
        moved
    }

    // Clipboard -----------------------------------------------------------------

    fn size(&self) -> (u32, u32) {
        let e = self.editor();
        (e.doc.width(), e.doc.height())
    }

    /// Copies the selected pixels; returns whether that worked.
    fn copy(&self) -> bool {
        let Some(piece) = self.editor().doc.copy_selection() else { return false };
        let result = clipboard::copy(&self.window.clipboard(), &piece);
        if let Err(e) = &result {
            self.toast(&format!("Could not copy: {e}"));
        }
        result.is_ok()
    }

    /// Calls `then` with the picture on the clipboard, if there is one.
    fn read_clipboard(&self, then: impl FnOnce(&PaintWindow, Piece) + 'static) {
        let w = self.weak();
        clipboard::read(&self.window.clipboard(), move |piece| {
            let Some(this) = w.upgrade().map(PaintWindow) else { return };
            match piece {
                Some(piece) => then(&this, piece),
                None => this.toast("The clipboard holds no picture"),
            }
        });
    }

    /// Pastes `piece`. If it is larger than the picture, asks what to do.
    fn paste(&self, piece: Piece, into: PasteInto) {
        let (width, height) = (piece.image().width(), piece.image().height());
        let size = self.size();
        let fits = width <= size.0 && height <= size.1;
        if fits {
            self.paste_now(piece, into);
            return;
        }
        let dialog = adw::AlertDialog::new(
            Some("Expand Canvas?"),
            Some(
                "The pasted picture is larger than the canvas. If you keep the canvas size, you can move it to choose the part that shows.",
            ),
        );
        dialog.add_responses(&[("cancel", "_Cancel"), ("keep", "_Keep Size"), ("expand", "_Expand")]);
        dialog.set_response_appearance("expand", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("expand"));
        dialog.set_close_response("cancel");
        let w = self.weak();
        dialog.connect_response(None, move |_, response| {
            let Some(this) = w.upgrade().map(PaintWindow) else { return };
            if response == "expand" {
                let mut e = this.editor_mut();
                let background = e.secondary;
                e.doc.expand_canvas(width, height, background);
            }
            if response != "cancel" {
                this.paste_now(piece.clone(), into);
            }
        });
        dialog.present(Some(&self.window));
    }

    fn paste_now(&self, piece: Piece, into: PasteInto) {
        {
            let mut e = self.editor_mut();
            if into == PasteInto::NewLayer {
                e.doc.add_layer();
            }
            e.doc.paste(piece);
            e.tool = Tool::MovePixels;
        }
        self.show_settings();
        self.refresh();
    }

    /// Paints the canvas, `width` × `height` widget pixels, onto `cr`.
    pub fn draw(&self, cr: &cairo::Context, width: i32, height: i32) {
        let s = self.state.borrow();
        let picture = s.editor.doc.composite();
        let size = (picture.width(), picture.height());
        let (ox, oy) = s.view.origin((width, height), size);
        let (cw, ch) = s.view.content_size(size);
        let _ = paint_picture(cr, &picture, (ox, oy), (cw, ch), s.view.zoom);
        if let Some(selection) = s.editor.doc.selection() {
            let _ = paint_outline(cr, selection, (ox, oy), (cw, ch), s.view.zoom);
        }
        if let Some(((x, y), height)) = s.editor.text_look().map(|look| look.caret) {
            let on_screen = |origin: f64, v: i32| (origin + f64::from(v) * s.view.zoom).round();
            let _ = paint_caret(cr, (on_screen(ox, x), on_screen(oy, y)), f64::from(height) * s.view.zoom);
        }
        let source = s.editor.clone_source().filter(|_| s.editor.tool == Tool::CloneStamp).map(to_spot);
        for (x, y) in s.editor.handles().iter().copied().chain(source) {
            let _ = paint_handle(cr, (ox + (x + 0.5) * s.view.zoom, oy + (y + 0.5) * s.view.zoom));
        }
    }

    // Files ---------------------------------------------------------------------

    fn replace(&self, doc: Document, path: Option<PathBuf>) {
        {
            let mut s = self.state.borrow_mut();
            s.editor.set_document(doc);
            s.path = path;
        }
        self.refresh();
    }

    /// Opens a picture; reports failure in a toast.
    pub fn open(&self, path: &Path) -> bool {
        match file::load(path) {
            Ok(image) => {
                // Save only ever writes PNG, so other formats start without a file.
                let target = file::is_png(path).then(|| path.to_owned());
                self.replace(Document::from_image(image), target);
                true
            }
            Err(e) => {
                self.toast(&format!("Could not open {}: {e}", path.display()));
                false
            }
        }
    }

    /// Saves the picture, flattened, as a PNG at `path`.
    pub fn save_to(&self, path: &Path) -> bool {
        let path = file::with_png_extension(path);
        let (picture, layers) = {
            let e = self.editor();
            (e.doc.composite(), e.doc.layers().len())
        };
        if let Err(e) = file::save_png(&path, &picture) {
            self.toast(&format!("Could not save {}: {e}", path.display()));
            return false;
        }
        {
            let mut s = self.state.borrow_mut();
            s.editor.doc.mark_saved();
            s.path = Some(path);
        }
        if layers > 1 {
            self.toast("Saved as PNG: the layers were merged in the file");
        }
        self.refresh_view();
        true
    }

    /// Saves to the current file, or asks for one; then runs `then`.
    fn save(&self, then: impl Fn(&PaintWindow) + 'static) {
        match self.path() {
            Some(path) => {
                if self.save_to(&path) {
                    then(self);
                }
            }
            None => self.choose_file_to_save(then),
        }
    }

    fn choose_file_to_save(&self, then: impl Fn(&PaintWindow) + 'static) {
        let dialog = gtk::FileDialog::builder().title("Save Picture").default_filter(&file::png_filter()).build();
        let name = self.path().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        dialog.set_initial_name(Some(&name.unwrap_or_else(|| "Untitled.png".into())));
        let w = self.weak();
        dialog.save(Some(&self.window), gio::Cancellable::NONE, move |result| {
            if let (Some(inner), Some(path)) = (w.upgrade(), result.ok().and_then(|f| f.path())) {
                let this = PaintWindow(inner);
                if this.save_to(&path) {
                    then(&this);
                }
            }
        });
    }

    fn choose_file_to_open(&self) {
        let dialog = gtk::FileDialog::builder().title("Open Picture").default_filter(&file::picture_filter()).build();
        let w = self.weak();
        dialog.open(Some(&self.window), gio::Cancellable::NONE, move |result| {
            if let (Some(inner), Some(path)) = (w.upgrade(), result.ok().and_then(|f| f.path())) {
                PaintWindow(inner).open(&path);
            }
        });
    }

    fn toast(&self, message: &str) {
        self.toasts.add_toast(adw::Toast::new(message));
    }

    // Unsaved changes -----------------------------------------------------------

    /// Runs `then` once unsaved changes are saved or the user lets them go.
    fn confirm_discard(&self, then: impl Fn(&PaintWindow) + 'static) {
        if !self.editor().doc.is_dirty() {
            then(self);
            return;
        }
        let dialog = adw::AlertDialog::new(
            Some("Save Changes?"),
            Some("The picture has unsaved changes. Changes which are not saved will be lost."),
        );
        dialog.add_responses(&[("cancel", "_Cancel"), ("discard", "_Discard"), ("save", "_Save")]);
        dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");
        let then = Rc::new(then);
        let w = self.weak();
        dialog.connect_response(None, move |_, response| {
            let Some(inner) = w.upgrade() else { return };
            let this = PaintWindow(inner);
            match response {
                "discard" => then(&this),
                "save" => {
                    let then = then.clone();
                    this.save(move |this| (*then)(this));
                }
                _ => {}
            }
        });
        dialog.present(Some(&self.window));
    }

    /// Returns whether to keep the window open.
    fn on_close_request(&self) -> bool {
        if !self.editor().doc.is_dirty() {
            return false;
        }
        // The answer arrives while the dialog is still open, and a window
        // with an open dialog ignores close(); the user has decided, so
        // destroy it.
        self.confirm_discard(|this| this.window.destroy());
        true
    }
}

impl Default for PaintWindow {
    fn default() -> Self {
        PaintWindow::new()
    }
}

fn main_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let section = |items: &[(&str, &str)]| {
        let s = gio::Menu::new();
        for (label, action) in items {
            let item = gio::MenuItem::new(Some(label), Some(action));
            // GTK shows the application's shortcuts by itself, but not these.
            if let Some((key, _)) = EDITING_SHORTCUTS.iter().find(|(_, a)| a == action) {
                item.set_attribute_value("accel", Some(&key.to_variant()));
            }
            s.append_item(&item);
        }
        s
    };
    menu.append_section(
        None,
        &section(&[("_New", "win.new"), ("_Open…", "win.open"), ("_Save", "win.save"), ("Save _As…", "win.save-as")]),
    );
    menu.append_submenu(
        Some("_Edit"),
        &section(&[
            ("Cu_t", "win.cut"),
            ("_Copy", "win.copy"),
            ("_Paste", "win.paste"),
            ("Paste into New _Layer", "win.paste-new-layer"),
            ("Paste into _New Picture", "win.paste-new-image"),
            ("Select _All", "win.select-all"),
            ("_Deselect", "win.deselect"),
            ("_Invert Selection", "win.invert-selection"),
            ("_Erase Selection", "win.erase-selection"),
            ("_Fill Selection", "win.fill-selection"),
        ]),
    );
    menu.append_submenu(
        Some("_Image"),
        &section(&[
            ("Cro_p to Selection", "win.crop-to-selection"),
            ("_Resize…", "win.resize"),
            ("Canvas _Size…", "win.canvas-size"),
            ("Flip _Horizontal", "win.flip-horizontal"),
            ("Flip _Vertical", "win.flip-vertical"),
            ("Rotate 90° _Clockwise", "win.rotate-clockwise"),
            ("Rotate 90° C_ounter-Clockwise", "win.rotate-counter-clockwise"),
            ("Rotate _180°", "win.rotate-180"),
            ("_Flatten", "win.flatten"),
        ]),
    );
    menu.append_submenu(
        Some("_Layers"),
        &section(&[
            ("_Add New Layer", "win.layer-add"),
            ("_Delete Layer", "win.layer-delete"),
            ("D_uplicate Layer", "win.layer-duplicate"),
            ("_Merge Layer Down", "win.layer-merge-down"),
            ("Move Layer _Up", "win.layer-up"),
            ("Move Layer D_own", "win.layer-down"),
        ]),
    );
    menu.append_submenu(
        Some("_Adjustments"),
        &section(&[
            ("_Auto-Level", "win.auto-level"),
            ("_Black and White", "win.black-and-white"),
            ("Brightness and _Contrast…", "win.brightness-contrast"),
            ("_Hue and Saturation…", "win.hue-saturation"),
            ("_Invert Colors", "win.invert"),
            ("_Posterize…", "win.posterize"),
            ("_Sepia", "win.sepia"),
        ]),
    );
    let effects = gio::Menu::new();
    for (category, of_it) in EFFECTS {
        let items = gio::Menu::new();
        for effect in *of_it {
            items.append(Some(&format!("{}…", effect.title)), Some(&format!("win.{}", effect.action)));
        }
        effects.append_section(Some(category), &items);
    }
    menu.append_submenu(Some("_Effects"), &effects);
    menu.append_section(None, &section(&[("Actual _Size", "win.zoom-reset")]));
    menu
}

/// Draws the text cursor: black between white, to show on any picture.
fn paint_caret(cr: &cairo::Context, (x, y): (f64, f64), height: f64) -> Result<(), cairo::Error> {
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.rectangle(x - 1.0, y, 3.0, height);
    cr.fill()?;
    cr.set_source_rgb(0.0, 0.0, 0.0);
    cr.rectangle(x, y, 1.0, height);
    cr.fill()
}

/// Draws a handle: white with a dark edge, to show on any picture.
fn paint_handle(cr: &cairo::Context, (x, y): (f64, f64)) -> Result<(), cairo::Error> {
    cr.new_path();
    cr.arc(x, y, HANDLE_RADIUS, 0.0, std::f64::consts::TAU);
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.fill_preserve()?;
    cr.set_source_rgb(0.0, 0.0, 0.0);
    cr.set_line_width(1.5);
    cr.stroke()
}

/// Draws the edge of the selection in black and white stripes, which show on
/// any picture.
fn paint_outline(
    cr: &cairo::Context,
    selection: &Selection,
    origin: (f64, f64),
    content: (i32, i32),
    zoom: f64,
) -> Result<(), cairo::Error> {
    cr.save()?;
    cr.translate(origin.0, origin.1);
    // Through the middle of screen pixels, and never outside the picture.
    let on_screen = |at: i32, size: i32| (f64::from(at) * zoom).floor().min(f64::from(size - 1)) + 0.5;
    for (a, b) in selection.outline() {
        cr.move_to(on_screen(a.0, content.0), on_screen(a.1, content.1));
        cr.line_to(on_screen(b.0, content.0), on_screen(b.1, content.1));
    }
    cr.set_antialias(cairo::Antialias::None);
    cr.set_line_width(1.0);
    // Stripes fixed to the screen: dashes would start anew on every line, and
    // a curve is made of very short ones.
    let stripes = cairo::ImageSurface::create(cairo::Format::Rgb24, 8, 8)?;
    {
        let c = cairo::Context::new(&stripes)?;
        c.set_antialias(cairo::Antialias::None);
        c.set_source_rgb(1.0, 1.0, 1.0);
        for y in 0..8 {
            // Four white pixels in each row, one further left every time.
            for x in (0..8).filter(|x| (x + y) % 8 < 4) {
                c.rectangle(f64::from(x), f64::from(y), 1.0, 1.0);
            }
        }
        c.fill()?;
    }
    let pattern = cairo::SurfacePattern::create(&stripes);
    pattern.set_extend(cairo::Extend::Repeat);
    pattern.set_filter(cairo::Filter::Nearest);
    cr.set_source(&pattern)?;
    cr.stroke()?;
    cr.restore()
}

/// Draws the picture over a checkerboard (which shows transparency).
fn paint_picture(
    cr: &cairo::Context,
    picture: &Image,
    origin: (f64, f64),
    content: (i32, i32),
    zoom: f64,
) -> Result<(), cairo::Error> {
    let (w, h) = (picture.width() as i32, picture.height() as i32);
    cr.save()?;
    cr.translate(origin.0, origin.1);
    cr.rectangle(0.0, 0.0, f64::from(content.0), f64::from(content.1));
    cr.clip();
    let checker = cairo::ImageSurface::create(cairo::Format::Rgb24, 16, 16)?;
    {
        let c = cairo::Context::new(&checker)?;
        c.set_source_rgb(1.0, 1.0, 1.0);
        c.paint()?;
        c.set_source_rgb(0.8, 0.8, 0.8);
        c.rectangle(0.0, 0.0, 8.0, 8.0);
        c.rectangle(8.0, 8.0, 8.0, 8.0);
        c.fill()?;
    }
    let pattern = cairo::SurfacePattern::create(&checker);
    pattern.set_extend(cairo::Extend::Repeat);
    cr.set_source(&pattern)?;
    cr.paint()?;
    let surface = cairo::ImageSurface::create_for_data(picture.to_cairo_argb(), cairo::Format::ARgb32, w, h, w * 4)?;
    cr.scale(zoom, zoom);
    cr.set_source_surface(&surface, 0.0, 0.0)?;
    cr.source().set_filter(cairo::Filter::Nearest);
    cr.paint()?;
    cr.restore()
}

pub fn to_gdk(c: Rgba) -> gdk::RGBA {
    let f = |v: u8| f32::from(v) / 255.0;
    gdk::RGBA::new(f(c.r), f(c.g), f(c.b), f(c.a))
}

pub fn from_gdk(c: &gdk::RGBA) -> Rgba {
    let u = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgba::new(u(c.red()), u(c.green()), u(c.blue()), u(c.alpha()))
}
