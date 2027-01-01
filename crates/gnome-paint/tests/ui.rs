//! UI tests, run against a headless Wayland compositor (see `./dev.sh`).
//! GTK must run on one thread, so this uses its own harness
//! (`harness = false`) and runs every test in turn on the main thread.

use std::path::Path;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gnome_paint::file;
use gnome_paint::window::{NEW_SIZE, PaintWindow, from_gdk, to_gdk};
use gnome_paint_core::{BlendMode, CombineMode, Image, Rgba, ShapeStyle, Tool, effect};
use gtk::{cairo, gdk};

const RED: Rgba = Rgba::new(255, 0, 0, 255);

fn window() -> PaintWindow {
    let w = PaintWindow::new();
    w.window.set_default_size(1000, 700);
    w.window.present();
    wait_until("the canvas is laid out", || w.canvas.width() > 0);
    settle();
    w
}

/// Runs the main loop until `done` holds (or fails after 10 s).
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let ctx = gtk::glib::MainContext::default();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn settle() {
    let ctx = gtk::glib::MainContext::default();
    while ctx.iteration(false) {}
}

fn act(w: &PaintWindow, name: &str) {
    WidgetExt::activate_action(&w.window, name, None).unwrap_or_else(|_| panic!("no action {name}"));
    settle();
}

/// The widget point over the centre of image pixel (x, y).
fn at(w: &PaintWindow, x: i32, y: i32) -> (f64, f64) {
    let view = w.view();
    let e = w.editor();
    let (ox, oy) = view.origin((w.canvas.width(), w.canvas.height()), (e.doc.width(), e.doc.height()));
    (ox + (f64::from(x) + 0.5) * view.zoom, oy + (f64::from(y) + 0.5) * view.zoom)
}

fn stroke(w: &PaintWindow, from: (i32, i32), to: (i32, i32), secondary: bool) {
    let (a, b) = (at(w, from.0, from.1), at(w, to.0, to.1));
    let button = if secondary { gdk::BUTTON_SECONDARY } else { gdk::BUTTON_PRIMARY };
    w.canvas_press(a.0, a.1, button);
    w.canvas_drag(a, (b.0 - a.0, b.1 - a.1));
    w.canvas_release();
}

fn pixel(w: &PaintWindow, x: i32, y: i32) -> Rgba {
    w.editor().doc.composite().get(x, y).unwrap()
}

fn select_tool(w: &PaintWindow, tool: Tool) {
    let (_, button) = w.tools.iter().find(|(t, _)| *t == tool).unwrap();
    button.set_active(true);
    assert_eq!(w.editor().tool, tool);
}

fn layer_names(w: &PaintWindow) -> Vec<String> {
    let mut names = Vec::new();
    let mut i = 0;
    while let Some(row) = w.layers.row_at_index(i) {
        names.push(in_row::<gtk::Label>(&row).label().to_string());
        i += 1;
    }
    names
}

/// The first `T` inside a layer row.
fn in_row<T: IsA<gtk::Widget>>(row: &gtk::ListBoxRow) -> T {
    descendants(row.upcast_ref()).into_iter().find_map(|c| c.downcast::<T>().ok()).expect("in the layer row")
}

fn visible_check(w: &PaintWindow, row: i32) -> gtk::ToggleButton {
    in_row(&w.layers.row_at_index(row).unwrap())
}

/// Pixel (x, y) of the thumbnail in layer row `row`, as RGBA bytes.
fn thumbnail_pixel(w: &PaintWindow, row: i32, x: usize, y: usize) -> [u8; 4] {
    let picture: gtk::Picture = in_row(&w.layers.row_at_index(row).unwrap());
    let texture = picture.paintable().and_downcast::<gdk::Texture>().unwrap();
    let mut downloader = gdk::TextureDownloader::new(&texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = downloader.download_bytes();
    bytes[y * stride + x * 4..][..4].try_into().unwrap()
}

/// The open "Save Changes?" dialog, if any.
fn alert(w: &PaintWindow) -> Option<adw::AlertDialog> {
    w.window.visible_dialog().and_downcast::<adw::AlertDialog>()
}

fn respond(w: &PaintWindow, response: &str) {
    let dialog = alert(w).expect("a dialog");
    dialog.emit_by_name::<()>("response", &[&response]);
    dialog.force_close();
    settle();
}

/// `widget` and everything inside it.
fn descendants(widget: &gtk::Widget) -> Vec<gtk::Widget> {
    let mut all = vec![widget.clone()];
    let mut child = widget.first_child();
    while let Some(c) = child {
        all.extend(descendants(&c));
        child = c.next_sibling();
    }
    all
}

/// Whether a toast saying `message` is showing.
fn toasted(w: &PaintWindow, message: &str) -> bool {
    descendants(w.window.upcast_ref())
        .iter()
        .filter_map(|c| c.downcast_ref::<gtk::Label>().map(|l| l.label()))
        .any(|l| l == message)
}

/// The open top-level window titled `title`, if any.
fn toplevel(title: &str) -> Option<gtk::Window> {
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Window>().ok())
        .find(|w| w.is_visible() && w.title().as_deref() == Some(title))
}

fn write_png(path: &Path, image: &Image) {
    file::save_png(path, image).unwrap();
}

// Start ---------------------------------------------------------------------

fn opens_with_a_blank_picture() {
    let w = window();
    let e = w.editor();
    assert_eq!((e.doc.width(), e.doc.height()), NEW_SIZE);
    assert_eq!(e.tool, Tool::Brush);
    assert_eq!(w.title.title(), "Untitled");
    assert_eq!(w.window.title().unwrap(), "Untitled – Gnome Paint");
    assert_eq!(w.status.label(), "800 × 600 · 100%");
    assert_eq!(layer_names(&w), ["Background"]);
    for action in ["undo", "redo", "layer-delete", "layer-merge-down", "layer-down", "layer-up", "flatten"] {
        assert!(!w.is_action_enabled(action), "{action} should start disabled");
    }
    assert_eq!(w.shape_style.selected(), 0);
    assert!(w.tools.iter().any(|(t, b)| *t == Tool::Brush && b.is_active()));
    assert_eq!(w.opacity.value(), 100.0);
    assert_eq!(w.width.value(), 2.0);
    assert_eq!(from_gdk(&w.primary.rgba()), Rgba::BLACK);
}

/// The application keeps only the GTK window; the actions must still work.
fn window_works_without_a_handle() {
    let gtk_window = window().window.clone();
    WidgetExt::activate_action(&gtk_window, "win.layer-add", None).unwrap();
    settle();
    assert_eq!(gtk_window.title().unwrap(), "Untitled * – Gnome Paint");
    gtk_window.destroy();
    settle();
}

fn application_registers_shortcuts() {
    let app = gnome_paint::application::build();
    for (action, keys) in gnome_paint::application::SHORTCUTS {
        // GTK stores accelerators in its own spelling ("<Shift><Control>s").
        let canonical = |k: &str| {
            let (key, mods) = gtk::accelerator_parse(k).unwrap();
            gtk::accelerator_name(key, mods).to_string()
        };
        let set: Vec<_> = app.accels_for_action(action).iter().map(|s| canonical(s)).collect();
        assert_eq!(set, keys.iter().map(|k| canonical(k)).collect::<Vec<_>>());
    }
    assert_eq!(app.application_id().unwrap(), gnome_paint::APP_ID);
}

// Painting ------------------------------------------------------------------

fn brush_stroke_paints_and_marks_unsaved() {
    let w = window();
    w.primary.set_rgba(&to_gdk(RED));
    w.width.set_value(1.0);
    stroke(&w, (10, 10), (20, 10), false);
    assert_eq!(pixel(&w, 15, 10), RED);
    assert_eq!(pixel(&w, 15, 11), Rgba::WHITE);
    assert_eq!(w.title.title(), "Untitled *");
    assert!(w.is_action_enabled("undo"));
    act(&w, "win.undo");
    assert_eq!(pixel(&w, 15, 10), Rgba::WHITE);
    assert!(w.is_action_enabled("redo"));
    act(&w, "win.redo");
    assert_eq!(pixel(&w, 15, 10), RED);
}

fn right_button_paints_with_the_secondary_color() {
    let w = window();
    w.width.set_value(1.0);
    w.secondary.set_rgba(&to_gdk(RED));
    stroke(&w, (5, 5), (5, 5), true);
    assert_eq!(pixel(&w, 5, 5), RED);
}

fn tool_options_reach_the_editor() {
    let w = window();
    w.width.set_value(7.0);
    w.tolerance.set_value(12.0);
    w.shape_style.set_selected(2);
    let e = w.editor();
    assert_eq!((e.width, e.tolerance, e.shape_style), (7, 12, ShapeStyle::OutlineAndFill));
}

/// Paints image pixel (3, 3) red with the pencil.
fn red_dot(w: &PaintWindow) {
    let old = w.primary.rgba();
    w.primary.set_rgba(&to_gdk(RED));
    select_tool(w, Tool::Pencil);
    stroke(w, (3, 3), (3, 3), false);
    w.primary.set_rgba(&old);
}

fn picker_updates_the_color_buttons() {
    let w = window();
    red_dot(&w);
    select_tool(&w, Tool::Picker);
    let p = at(&w, 3, 3);
    w.canvas_press(p.0, p.1, gdk::BUTTON_PRIMARY);
    w.canvas_release();
    assert_eq!(from_gdk(&w.primary.rgba()), RED);
    assert_eq!(w.editor().primary, RED);
    let p = at(&w, 0, 0);
    w.canvas_press(p.0, p.1, gdk::BUTTON_SECONDARY);
    assert_eq!(from_gdk(&w.secondary.rgba()), Rgba::WHITE);
}

fn swap_colors_swaps_the_buttons() {
    let w = window();
    act(&w, "win.swap-colors");
    assert_eq!(from_gdk(&w.primary.rgba()), Rgba::WHITE);
    assert_eq!(from_gdk(&w.secondary.rgba()), Rgba::BLACK);
    assert_eq!(w.editor().primary, Rgba::WHITE);
}

fn every_tool_can_be_chosen() {
    let w = window();
    for tool in Tool::ALL {
        select_tool(&w, tool);
    }
}

fn shapes_and_fill_through_the_canvas() {
    let w = window();
    w.primary.set_rgba(&to_gdk(RED));
    w.width.set_value(1.0);
    select_tool(&w, Tool::Rectangle);
    stroke(&w, (0, 0), (9, 9), false);
    assert_eq!(pixel(&w, 9, 5), RED);
    select_tool(&w, Tool::Fill);
    stroke(&w, (5, 5), (5, 5), false);
    assert_eq!(pixel(&w, 5, 5), RED);
    assert_eq!(pixel(&w, 20, 20), Rgba::WHITE);
}

fn tool_buttons_have_icons_and_names() {
    let w = window();
    let theme = gtk::IconTheme::for_display(&WidgetExt::display(&w.window));
    for (tool, button) in &w.tools {
        let icon = button.icon_name().expect("an icon");
        assert!(theme.has_icon(&icon), "{icon} is missing");
        assert_eq!(button.tooltip_text().unwrap(), tool.name());
    }
}

fn only_the_options_of_the_tool_show() {
    let w = window();
    let shown = || (w.width.is_mapped(), w.shape_style.is_mapped(), w.tolerance.is_mapped(), w.combine.is_mapped());
    for (tool, expected) in [
        (Tool::Pencil, (false, false, false, false)),
        (Tool::Brush, (true, false, false, false)),
        (Tool::Ellipse, (true, true, false, false)),
        (Tool::Fill, (false, false, true, false)),
        (Tool::Lasso, (false, false, false, true)),
        (Tool::MagicWand, (false, false, true, true)),
    ] {
        select_tool(&w, tool);
        settle();
        assert_eq!(shown(), expected, "{}", tool.name());
        assert_eq!(w.tool_name.label(), tool.name());
    }
}

fn layer_thumbnails_follow_the_picture() {
    let w = window();
    act(&w, "win.layer-add");
    assert_eq!(thumbnail_pixel(&w, 0, 0, 0)[3], 0, "the new layer is empty");
    assert_eq!(thumbnail_pixel(&w, 1, 0, 0), [255; 4]);
    w.primary.set_rgba(&to_gdk(RED));
    select_tool(&w, Tool::Fill);
    stroke(&w, (5, 5), (5, 5), false);
    assert_eq!(thumbnail_pixel(&w, 0, 0, 0), [RED.r, RED.g, RED.b, RED.a]);
    assert_eq!(thumbnail_pixel(&w, 1, 0, 0), [255; 4]);
    act(&w, "win.undo");
    assert_eq!(thumbnail_pixel(&w, 0, 0, 0)[3], 0);
}

fn visibility_button_shows_an_eye() {
    let w = window();
    assert_eq!(visible_check(&w, 0).icon_name().unwrap(), "view-reveal-symbolic");
    visible_check(&w, 0).set_active(false);
    assert_eq!(visible_check(&w, 0).icon_name().unwrap(), "view-conceal-symbolic");
}

fn selected_bounds(w: &PaintWindow) -> Option<(u32, u32, u32, u32)> {
    w.editor().doc.selection().and_then(|s| s.bounds())
}

fn selecting_on_the_canvas() {
    let w = window();
    let actions = ["deselect", "invert-selection", "erase-selection", "fill-selection", "crop-to-selection"];
    assert!(actions.iter().all(|a| !w.is_action_enabled(a)));
    select_tool(&w, Tool::RectangleSelect);
    stroke(&w, (10, 20), (19, 24), false);
    assert_eq!(selected_bounds(&w), Some((10, 20, 10, 5)));
    assert!(actions.iter().all(|a| w.is_action_enabled(a)));
    // Ctrl adds to it.
    let (a, b) = (at(&w, 20, 20), at(&w, 29, 24));
    w.canvas_press_with(a.0, a.1, gdk::BUTTON_PRIMARY, gdk::ModifierType::CONTROL_MASK);
    w.canvas_drag(a, (b.0 - a.0, b.1 - a.1));
    w.canvas_release();
    assert_eq!(selected_bounds(&w), Some((10, 20, 20, 5)));
    // Alt takes away.
    w.canvas_press_with(a.0, a.1, gdk::BUTTON_PRIMARY, gdk::ModifierType::ALT_MASK);
    w.canvas_drag(a, (b.0 - a.0, b.1 - a.1));
    w.canvas_release();
    assert_eq!(selected_bounds(&w), Some((10, 20, 10, 5)));
    // And so does the option.
    w.combine.set_selected(CombineMode::ALL.iter().position(|m| *m == CombineMode::Exclude).unwrap() as u32);
    stroke(&w, (10, 20), (14, 24), false);
    assert_eq!(selected_bounds(&w), Some((15, 20, 5, 5)));
}

fn edit_menu_works_on_the_selection() {
    let w = window();
    w.primary.set_rgba(&to_gdk(RED));
    act(&w, "win.select-all");
    assert_eq!(selected_bounds(&w), Some((0, 0, 800, 600)));
    act(&w, "win.deselect");
    assert_eq!(selected_bounds(&w), None);
    select_tool(&w, Tool::RectangleSelect);
    stroke(&w, (0, 0), (799, 99), false);
    act(&w, "win.invert-selection");
    assert_eq!(selected_bounds(&w), Some((0, 100, 800, 500)));
    act(&w, "win.fill-selection");
    assert_eq!((pixel(&w, 5, 99), pixel(&w, 5, 100)), (Rgba::WHITE, RED));
    act(&w, "win.erase-selection");
    assert_eq!((pixel(&w, 5, 99), pixel(&w, 5, 100)), (Rgba::WHITE, Rgba::TRANSPARENT));
    stroke(&w, (0, 0), (9, 4), false);
    act(&w, "win.crop-to-selection");
    assert_eq!(w.status.label(), "10 × 5 · 100%");
}

fn editing_keys_leave_text_fields_alone() {
    let w = window();
    let controllers = w.window.observe_controllers();
    let keys: Vec<String> = (0..controllers.n_items())
        .filter_map(|i| controllers.item(i).and_downcast::<gtk::ShortcutController>())
        // In the bubble phase a focused text field gets the key first.
        .filter(|c| c.propagation_phase() == gtk::PropagationPhase::Bubble)
        .flat_map(|c| (0..c.n_items()).filter_map(move |i| c.item(i).and_downcast::<gtk::Shortcut>()))
        .map(|s| format!("{} {}", s.trigger().unwrap().to_str(), s.action().unwrap().to_str()))
        .collect();
    for expected in [
        "Delete action(win.erase-selection)",
        "BackSpace action(win.fill-selection)",
        "<Control>a action(win.select-all)",
        "<Control>x action(win.cut)",
        "<Control>c action(win.copy)",
        "<Control>v action(win.paste)",
    ] {
        assert!(keys.iter().any(|k| k == expected), "{expected} not in {keys:?}");
    }
}

fn selection_outline_is_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("red.png");
    write_png(&path, &Image::new(10, 10, RED));
    let w = window();
    w.open(&path);
    settle();
    const RED_ARGB: u32 = 0xFFFF_0000;
    // The picture starts at (5, 5).
    let mut s = render(&w, 20);
    assert_eq!(surface_pixel(&mut s, 5, 5), RED_ARGB);
    act(&w, "win.select-all");
    let mut s = render(&w, 20);
    for (x, y) in [(5, 9), (14, 9), (9, 5), (9, 14)] {
        let p = surface_pixel(&mut s, x, y);
        assert!(p == 0xFFFF_FFFF || p == 0xFF00_0000, "({x}, {y}) is {p:x}");
    }
    assert_eq!(surface_pixel(&mut s, 9, 9), RED_ARGB);
    let edge: Vec<u32> = (5..15).map(|x| surface_pixel(&mut s, x, 5)).collect();
    let stripes: Vec<u32> = (0..10).map(|i| if i % 8 < 4 { 0xFFFF_FFFF } else { 0xFF00_0000 }).collect();
    assert_eq!(edge, stripes);
    let side: Vec<u32> = (5..15).map(|y| surface_pixel(&mut s, 5, y)).collect();
    assert_eq!(side, stripes);
    // Also along a curve, which is made of very short lines.
    select_tool(&w, Tool::EllipseSelect);
    stroke(&w, (0, 0), (9, 9), false);
    let mut s = render(&w, 20);
    let all: Vec<u32> = (0..400).map(|i| surface_pixel(&mut s, i % 20, i / 20)).collect();
    let count = |color| all.iter().filter(|p| **p == color).count();
    assert!(count(0xFFFF_FFFF) > 5 && count(0xFF00_0000) > 5, "stripes along the curve");
}

fn selection_outline_follows_the_zoom() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("red.png");
    write_png(&path, &Image::new(10, 10, RED));
    let w = window();
    w.open(&path);
    settle();
    select_tool(&w, Tool::RectangleSelect);
    stroke(&w, (2, 2), (4, 4), false);
    for _ in 0..10 {
        if w.status.label().ends_with(" 200%") {
            break;
        }
        act(&w, "win.zoom-in");
    }
    assert!(w.status.label().ends_with(" 200%"), "{}", w.status.label());
    // The picture covers (10, 10) to (30, 30), the selection (14, 14) to (20, 20).
    let mut s = render(&w, 40);
    let mut is_red = |x, y| surface_pixel(&mut s, x, y) == 0xFFFF_0000;
    assert!(!is_red(16, 14) && !is_red(14, 16) && !is_red(16, 20) && !is_red(20, 16), "on the edge");
    assert!(is_red(12, 12) && is_red(11, 16) && is_red(17, 17) && is_red(22, 22), "off the edge");
}

/// Every (action, accel) in `menu` and the menus inside it.
fn menu_accels(menu: &gtk::gio::MenuModel) -> Vec<(String, Option<String>)> {
    let text = |i, name| menu.item_attribute_value(i, name, None).and_then(|v| v.get::<String>());
    let mut found = Vec::new();
    for i in 0..menu.n_items() {
        if let Some(action) = text(i, "action") {
            found.push((action, text(i, "accel")));
        }
        for link in ["section", "submenu"] {
            found.extend(menu.item_link(i, link).iter().flat_map(menu_accels));
        }
    }
    found
}

fn menu_shows_the_editing_keys() {
    let w = window();
    let button = descendants(w.window.upcast_ref())
        .into_iter()
        .filter_map(|c| c.downcast::<gtk::MenuButton>().ok())
        .find(|b| b.is_primary())
        .unwrap();
    let accels = menu_accels(&button.menu_model().unwrap());
    for (action, key) in [
        ("win.cut", Some("<Control>x")),
        ("win.paste", Some("<Control>v")),
        ("win.erase-selection", Some("Delete")),
        ("win.deselect", None),
    ] {
        assert!(accels.contains(&(action.into(), key.map(String::from))), "{action} in {accels:?}");
    }
}

/// The number field with this title in the open dialog.
fn spin_row(w: &PaintWindow, title: &str) -> adw::SpinRow {
    descendants(alert(w).unwrap().upcast_ref())
        .into_iter()
        .filter_map(|c| c.downcast::<adw::SpinRow>().ok())
        .find(|r| r.title() == title)
        .expect(title)
}

fn in_dialog<T: IsA<gtk::Widget>>(w: &PaintWindow) -> Vec<T> {
    descendants(alert(w).unwrap().upcast_ref()).into_iter().filter_map(|c| c.downcast::<T>().ok()).collect()
}

fn open_dialog(w: &PaintWindow, action: &str) {
    act(w, action);
    wait_until("the dialog", || alert(w).is_some());
}

fn resizing_keeps_the_proportions() {
    let w = window();
    open_dialog(&w, "win.resize");
    let (width, height, percent) = (spin_row(&w, "Width"), spin_row(&w, "Height"), spin_row(&w, "Percentage"));
    assert_eq!((width.value(), height.value(), percent.value()), (800.0, 600.0, 100.0));
    width.set_value(400.0);
    assert_eq!((height.value(), percent.value()), (300.0, 50.0));
    height.set_value(1200.0);
    assert_eq!((width.value(), percent.value()), (1600.0, 200.0));
    percent.set_value(25.0);
    assert_eq!((width.value(), height.value()), (200.0, 150.0));
    respond(&w, "apply");
    assert_eq!(w.status.label(), "200 × 150 · 100%");

    open_dialog(&w, "win.resize");
    in_dialog::<adw::SwitchRow>(&w)[0].set_active(false);
    spin_row(&w, "Width").set_value(50.0);
    assert_eq!(spin_row(&w, "Height").value(), 150.0);
    spin_row(&w, "Height").set_value(20.0);
    assert_eq!(spin_row(&w, "Width").value(), 50.0);
    respond(&w, "apply");
    assert_eq!(w.status.label(), "50 × 20 · 100%");
    act(&w, "win.undo");
    assert_eq!(w.status.label(), "200 × 150 · 100%");

    open_dialog(&w, "win.resize");
    spin_row(&w, "Width").set_value(50.0);
    respond(&w, "cancel");
    assert_eq!(w.status.label(), "200 × 150 · 100%");
}

fn resizing_uses_the_chosen_quality() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("two.png");
    let mut two = Image::new(2, 2, Rgba::BLACK);
    two.set(1, 0, Rgba::WHITE);
    two.set(1, 1, Rgba::WHITE);
    write_png(&path, &two);
    let w = window();
    w.open(&path);
    for (choice, smooth) in [("Best Quality", true), ("Nearest Neighbor", false)] {
        open_dialog(&w, "win.resize");
        let quality = in_dialog::<adw::ComboRow>(&w).remove(0);
        let names = quality.model().and_downcast::<gtk::StringList>().unwrap();
        quality.set_selected((0..names.n_items()).find(|i| names.string(*i).unwrap() == choice).unwrap());
        spin_row(&w, "Percentage").set_value(400.0);
        respond(&w, "apply");
        let p = pixel(&w, 3, 0);
        assert_eq!(p != Rgba::BLACK && p != Rgba::WHITE, smooth, "{choice}: {p:?}");
        act(&w, "win.undo");
    }
}

fn impossible_sizes_cannot_be_applied() {
    let w = window();
    for action in ["win.resize", "win.canvas-size"] {
        open_dialog(&w, action);
        let dialog = alert(&w).unwrap();
        assert!(dialog.is_response_enabled("apply"));
        in_dialog::<adw::SwitchRow>(&w)[0].set_active(false);
        spin_row(&w, "Width").set_value(30000.0);
        spin_row(&w, "Height").set_value(30000.0);
        assert!(!dialog.is_response_enabled("apply"));
        spin_row(&w, "Height").set_value(30.0);
        assert!(dialog.is_response_enabled("apply"));
        respond(&w, "cancel");
        settle();
    }
}

fn canvas_size_adds_room_around_the_picture() {
    let w = window();
    w.secondary.set_rgba(&to_gdk(RED));
    open_dialog(&w, "win.canvas-size");
    spin_row(&w, "Width").set_value(900.0);
    assert_eq!(spin_row(&w, "Height").value(), 600.0, "not in proportion");
    let anchors = in_dialog::<gtk::CheckButton>(&w);
    let anchor = |tip: &str| anchors.iter().find(|a| a.tooltip_text().as_deref() == Some(tip)).expect(tip);
    assert!(anchor("Top Left").is_active());
    assert_eq!(anchors.len(), 9);
    anchor("Bottom Right").set_active(true);
    spin_row(&w, "Height").set_value(610.0);
    respond(&w, "apply");
    assert_eq!(w.status.label(), "900 × 610 · 100%");
    assert_eq!((pixel(&w, 99, 300), pixel(&w, 300, 9)), (RED, RED));
    assert_eq!((pixel(&w, 100, 10), pixel(&w, 899, 609)), (Rgba::WHITE, Rgba::WHITE));
}

fn antialiasing_can_be_turned_off() {
    let w = window();
    w.primary.set_rgba(&to_gdk(RED));
    w.width.set_value(3.0);
    assert!(w.antialias.is_active());
    for (tool, shown) in [(Tool::Brush, true), (Tool::Rectangle, false), (Tool::Pencil, false), (Tool::Line, true)] {
        select_tool(&w, tool);
        settle();
        assert_eq!(w.antialias.is_mapped(), shown, "{}", tool.name());
    }
    stroke(&w, (10, 10), (20, 15), false);
    let colors = |w: &PaintWindow| {
        let mut colors = w.editor().doc.active_image().pixels().to_vec();
        colors.sort_by_key(|c| (c.r, c.g, c.b, c.a));
        colors.dedup();
        colors.len()
    };
    assert!(colors(&w) > 2, "soft edges");
    act(&w, "win.undo");
    w.antialias.set_active(false);
    stroke(&w, (10, 10), (20, 15), false);
    assert_eq!(colors(&w), 2, "hard edges");
}

fn an_action_during_a_drag_ends_it() {
    let w = window();
    for tool in [Tool::Brush, Tool::RectangleSelect, Tool::MovePixels] {
        select_tool(&w, tool);
        let (a, b) = (at(&w, 10, 10), at(&w, 30, 30));
        w.canvas_press(a.0, a.1, gdk::BUTTON_PRIMARY);
        w.canvas_drag(a, (b.0 - a.0, b.1 - a.1));
        act(&w, "win.rotate-clockwise");
        let turned = w.editor().doc.active_image().clone();
        w.canvas_drag(a, (0.0, 0.0));
        w.canvas_release();
        assert!(*w.editor().doc.active_image() == turned, "{}", tool.name());
        act(&w, "win.undo");
    }
}

fn combine_modes_have_names() {
    let w = window();
    let names = w.combine.model().and_downcast::<gtk::StringList>().unwrap();
    let names: Vec<String> = (0..names.n_items()).map(|i| names.string(i).unwrap().to_string()).collect();
    assert_eq!(names, ["Replace", "Add", "Subtract", "Intersect", "Invert"]);
}

fn icon_buttons_have_an_icon_action_and_tooltip() {
    let w = window();
    let buttons: Vec<gtk::Button> =
        descendants(w.window.upcast_ref()).into_iter().filter_map(|c| c.downcast().ok()).collect();
    for (action, icon, tip) in [
        ("win.undo", "edit-undo-symbolic", "Undo"),
        ("win.layer-add", "list-add-symbolic", "Add New Layer"),
        ("win.zoom-in", "zoom-in-symbolic", "Zoom In"),
    ] {
        let button = buttons.iter().find(|b| b.action_name().is_some_and(|a| a == action)).expect(action);
        assert_eq!(button.icon_name().unwrap(), icon);
        assert_eq!(button.tooltip_text().unwrap(), tip);
    }
}

fn stage_points_map_to_the_canvas() {
    let w = window();
    let canvas = w.canvas.compute_bounds(&w.stage).unwrap();
    let (left, top) = (f64::from(canvas.x()), f64::from(canvas.y()));
    assert!(left > 0.0 && top > 0.0, "there is room around the picture");
    assert_eq!(w.stage_to_canvas(left + 30.0, top + 40.0), (30.0, 40.0));
    assert_eq!(w.stage_to_canvas(0.0, 0.0), (-left, -top));
}

/// Puts `image` on the clipboard the way another program would.
fn foreign_copy(w: &PaintWindow, image: &Image) {
    w.window.clipboard().set_texture(&gnome_paint::file::to_texture(image));
}

fn copy_cut_and_paste() {
    let w = window();
    for action in ["copy", "cut"] {
        assert!(!w.is_action_enabled(action), "{action}");
    }
    w.primary.set_rgba(&to_gdk(RED));
    select_tool(&w, Tool::RectangleSelect);
    stroke(&w, (10, 20), (19, 24), false);
    act(&w, "win.fill-selection");
    act(&w, "win.copy");
    assert_eq!(pixel(&w, 10, 20), RED);
    act(&w, "win.cut");
    assert_eq!(pixel(&w, 10, 20), Rgba::TRANSPARENT);
    assert_eq!(selected_bounds(&w), None);
    act(&w, "win.paste");
    wait_until("it is pasted", || selected_bounds(&w).is_some());
    assert_eq!(selected_bounds(&w), Some((10, 20, 10, 5)), "where it came from");
    assert_eq!(pixel(&w, 10, 20), RED);
    assert_eq!(w.editor().tool, Tool::MovePixels);
    assert_eq!(w.tool_name.label(), Tool::MovePixels.name());
    // It can be moved right away.
    stroke(&w, (12, 22), (112, 22), false);
    assert_eq!((pixel(&w, 10, 20), pixel(&w, 110, 20)), (Rgba::TRANSPARENT, RED));
}

fn pastes_pictures_from_other_programs() {
    let w = window();
    foreign_copy(&w, &Image::new(3, 2, RED));
    act(&w, "win.paste");
    wait_until("it is pasted", || selected_bounds(&w).is_some());
    assert_eq!(selected_bounds(&w), Some((0, 0, 3, 2)));
    assert_eq!((pixel(&w, 2, 1), pixel(&w, 3, 1)), (RED, Rgba::WHITE));
}

fn other_programs_get_the_copied_picture() {
    let w = window();
    select_tool(&w, Tool::RectangleSelect);
    stroke(&w, (0, 0), (3, 1), false);
    act(&w, "win.copy");
    let content = w.window.clipboard().content().unwrap();
    let texture = content.value(gdk::Texture::static_type()).unwrap().get::<gdk::Texture>().unwrap();
    assert_eq!((texture.width(), texture.height()), (4, 2));
    assert!(content.formats().union_serialize_mime_types().contain_mime_type("image/png"));
}

fn pasting_without_a_picture_says_so() {
    let w = window();
    w.window.clipboard().set_text("words");
    act(&w, "win.paste");
    wait_until("a message", || toasted(&w, "The clipboard holds no picture"));
    assert!(!w.editor().doc.can_undo());
}

fn pasting_something_large_asks_first() {
    let w = window();
    w.secondary.set_rgba(&to_gdk(RED));
    foreign_copy(&w, &Image::new(900, 10, Rgba::BLACK));
    act(&w, "win.paste");
    wait_until("the question", || alert(&w).is_some());
    respond(&w, "cancel");
    assert!(!w.editor().doc.can_undo());
    act(&w, "win.paste");
    wait_until("the question", || alert(&w).is_some());
    respond(&w, "keep");
    assert_eq!(w.status.label(), "800 × 600 · 100%");
    assert_eq!(selected_bounds(&w), Some((0, 295, 800, 10)));
    act(&w, "win.undo");
    act(&w, "win.paste");
    wait_until("the question", || alert(&w).is_some());
    respond(&w, "expand");
    assert_eq!(w.status.label(), "900 × 600 · 100%");
    assert_eq!(selected_bounds(&w), Some((0, 0, 900, 10)));
    assert_eq!((pixel(&w, 850, 5), pixel(&w, 850, 50)), (Rgba::BLACK, RED));
    // One that is only too high asks as well; one of the same size does not.
    foreign_copy(&w, &Image::new(10, 601, Rgba::BLACK));
    act(&w, "win.paste");
    wait_until("the question", || alert(&w).is_some());
    respond(&w, "cancel");
    foreign_copy(&w, &Image::new(900, 600, Rgba::BLACK));
    act(&w, "win.paste");
    wait_until("it is pasted", || selected_bounds(&w) == Some((0, 0, 900, 600)));
}

fn pastes_into_a_new_layer_or_picture() {
    let w = window();
    foreign_copy(&w, &Image::new(3, 2, RED));
    act(&w, "win.paste-new-layer");
    wait_until("it is pasted", || selected_bounds(&w).is_some());
    assert_eq!(layer_names(&w), ["Layer 2", "Background"]);
    assert_eq!(w.editor().doc.layers()[0].image.get(0, 0), Some(Rgba::WHITE));
    assert_eq!(w.editor().doc.active_image().get(0, 0), Some(RED));
    act(&w, "win.paste-new-image");
    wait_until("the question about unsaved changes", || alert(&w).is_some());
    respond(&w, "discard");
    assert_eq!(w.status.label(), "3 × 2 · 100%");
    assert_eq!(pixel(&w, 2, 1), RED);
}

/// A window with a red line from (10, 10) to (40, 10) that still has handles.
fn with_line() -> PaintWindow {
    let w = window();
    w.primary.set_rgba(&to_gdk(RED));
    w.width.set_value(1.0);
    select_tool(&w, Tool::Line);
    stroke(&w, (10, 10), (40, 10), false);
    assert_eq!(pixel(&w, 25, 10), RED);
    w
}

fn a_line_is_bent_on_the_canvas() {
    let w = with_line();
    stroke(&w, (20, 10), (20, 40), false);
    assert_eq!((pixel(&w, 20, 40), pixel(&w, 20, 10)), (RED, Rgba::WHITE));
    // Escape takes it back, once.
    let none = gdk::ModifierType::empty();
    assert!(w.canvas_key(gdk::Key::Escape, none));
    assert_eq!(pixel(&w, 20, 40), Rgba::WHITE);
    assert!(!w.is_action_enabled("undo"));
    assert!(!w.canvas_key(gdk::Key::Escape, none));
}

fn enter_finishes_a_line() {
    let none = gdk::ModifierType::empty();
    for key in [gdk::Key::Return, gdk::Key::KP_Enter] {
        let w = with_line();
        assert!(w.canvas_key(key, none));
        assert!(w.editor().handles().is_empty());
        assert_eq!(pixel(&w, 25, 10), RED);
        assert!(!w.canvas_key(key, none));
    }
}

fn handles_are_as_large_at_every_zoom() {
    let w = with_line();
    let over = |w: &PaintWindow, x, y| {
        let p = at(w, x, y);
        w.canvas_motion(p.0, p.1);
        w.canvas.cursor().and_then(|c| c.name()).unwrap().to_string()
    };
    assert_eq!((over(&w, 10, 16), over(&w, 10, 30)), ("grab".into(), "crosshair".into()));
    for _ in 0..3 {
        act(&w, "win.zoom-in");
    }
    assert!(w.editor().handles().len() == 4, "zooming keeps the handles");
    assert_eq!((over(&w, 10, 11), over(&w, 10, 16)), ("grab".into(), "crosshair".into()));
}

fn new_settings_change_the_line_with_handles() {
    let w = with_line();
    w.width.set_value(5.0);
    assert_eq!(pixel(&w, 25, 12), RED);
    act(&w, "win.swap-colors");
    assert_eq!(pixel(&w, 25, 12), Rgba::WHITE);
    assert_eq!(w.editor().doc.active_image().get(25, 12), Some(from_gdk(&w.primary.rgba())));
}

fn handles_are_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("red.png");
    write_png(&path, &Image::new(30, 30, RED));
    let w = window();
    w.open(&path);
    settle();
    w.primary.set_rgba(&to_gdk(RED));
    select_tool(&w, Tool::Line);
    stroke(&w, (5, 15), (25, 15), false);
    // The picture starts at (5, 5).
    let mut s = render(&w, 40);
    let mut row: Vec<u32> = (0..40).map(|x| surface_pixel(&mut s, x, 20)).collect();
    assert_eq!((row[10], row[30]), (0xFFFF_FFFF, 0xFFFF_FFFF), "white inside");
    assert!(row[5..10].iter().any(|p| p & 0xFF_FFFF < 0x80_0000), "a dark edge: {row:x?}");
    act(&w, "win.undo");
    let mut s = render(&w, 40);
    row = (0..40).map(|x| surface_pixel(&mut s, x, 20)).collect();
    assert!(row[5..35].iter().all(|p| *p == 0xFFFF_0000));
}

fn handles_are_drawn_in_their_place_at_every_zoom() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("red.png");
    write_png(&path, &Image::new(30, 30, RED));
    let w = window();
    w.open(&path);
    settle();
    w.primary.set_rgba(&to_gdk(RED));
    w.width.set_value(1.0);
    select_tool(&w, Tool::Line);
    stroke(&w, (5, 8), (25, 20), false);
    for _ in 0..10 {
        if w.status.label().ends_with(" 200%") {
            break;
        }
        act(&w, "win.zoom-in");
    }
    assert!(w.status.label().ends_with(" 200%"));
    // The picture covers (10, 10) to (70, 70).
    let mut s = render(&w, 80);
    let mut seen = Vec::new();
    for y in 10..70 {
        for x in 10..70 {
            if surface_pixel(&mut s, x, y) != 0xFFFF_0000 {
                seen.push((x, y));
            }
        }
    }
    let middle =
        |of: fn(&(usize, usize)) -> usize| seen.iter().map(of).min().unwrap() + seen.iter().map(of).max().unwrap() + 1;
    // Twice the middle between the two ends, (5.5, 8.5) and (25.5, 20.5).
    assert_eq!((middle(|p| p.0), middle(|p| p.1)), (2 * (10 + 31), 2 * (10 + 29)));
}

fn shift_makes_squares_even_halfway() {
    let w = window();
    let (none, shift) = (gdk::ModifierType::empty(), gdk::ModifierType::SHIFT_MASK);
    select_tool(&w, Tool::RectangleSelect);
    let (a, b) = (at(&w, 10, 10), at(&w, 29, 19));
    let offset = (b.0 - a.0, b.1 - a.1);
    w.canvas_press(a.0, a.1, gdk::BUTTON_PRIMARY);
    w.canvas_drag_with(a, offset, shift);
    assert_eq!(selected_bounds(&w), Some((10, 10, 10, 10)));
    // Letting go of the key, or pressing it, counts at once.
    w.canvas_modifiers(none);
    assert_eq!(selected_bounds(&w), Some((10, 10, 20, 10)));
    w.canvas_modifiers(shift);
    assert_eq!(selected_bounds(&w), Some((10, 10, 10, 10)));
    w.canvas_release();
    w.canvas_modifiers(none);
    assert_eq!(selected_bounds(&w), Some((10, 10, 10, 10)), "the drag is over");
    // A new press does not remember the last drag.
    w.canvas_press(b.0, b.1, gdk::BUTTON_PRIMARY);
    w.canvas_modifiers(shift);
    w.canvas_release();
    assert_eq!(selected_bounds(&w), None);
}

fn clone_stamp_on_the_canvas() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("red.png");
    write_png(&path, &Image::new(30, 30, RED));
    let w = window();
    w.open(&path);
    settle();
    select_tool(&w, Tool::CloneStamp);
    stroke(&w, (20, 20), (20, 20), false);
    assert!(toasted(&w, "Ctrl+click first to choose where to copy from"));
    assert!(!w.editor().doc.can_undo());
    let p = at(&w, 8, 12);
    w.canvas_press_with(p.0, p.1, gdk::BUTTON_PRIMARY, gdk::ModifierType::CONTROL_MASK);
    w.canvas_release();
    assert_eq!(w.editor().clone_source(), Some((8, 12)));
    // The picture starts at (5, 5); a mark shows the source.
    let mut s = render(&w, 40);
    assert_eq!(surface_pixel(&mut s, 13, 17), 0xFFFF_FFFF);
    assert_eq!(surface_pixel(&mut s, 25, 25), 0xFFFF_0000);
    select_tool(&w, Tool::Brush);
    let mut s = render(&w, 40);
    assert_eq!(surface_pixel(&mut s, 13, 17), 0xFFFF_0000, "only with its own tool");
    select_tool(&w, Tool::CloneStamp);
    stroke(&w, (20, 20), (20, 20), false);
    assert!(w.editor().doc.can_undo());
}

fn clone_stamp_with_a_source_says_nothing() {
    let w = window();
    select_tool(&w, Tool::CloneStamp);
    let p = at(&w, 8, 12);
    w.canvas_press_with(p.0, p.1, gdk::BUTTON_PRIMARY, gdk::ModifierType::CONTROL_MASK);
    w.canvas_release();
    stroke(&w, (20, 20), (20, 20), false);
    settle();
    assert!(!toasted(&w, "Ctrl+click first to choose where to copy from"));
}

/// Types as the input method does.
fn type_text(w: &PaintWindow, text: &str) {
    w.im.emit_by_name::<()>("commit", &[&text]);
}

fn press_key(w: &PaintWindow, key: gdk::Key, held: gdk::ModifierType) {
    assert!(w.canvas_key(key, held), "{key:?} is used");
}

/// A window with an empty red text at (200, 200).
fn writing() -> PaintWindow {
    let w = window();
    w.primary.set_rgba(&to_gdk(RED));
    w.font.set_font_desc(&gtk::pango::FontDescription::from_string("Noto Sans 24"));
    select_tool(&w, Tool::Text);
    stroke(&w, (200, 200), (200, 200), false);
    w
}

fn typed(w: &PaintWindow) -> String {
    let e = w.editor();
    let text = e.text().expect("a text");
    format!("{}|{}", &text.text()[..text.cursor()], &text.text()[text.cursor()..])
}

/// The box around everything that is not white: left, top, right, bottom.
fn inked(w: &PaintWindow) -> Option<(i32, i32, i32, i32)> {
    let e = w.editor();
    let image = e.doc.active_image();
    let width = image.width() as usize;
    let ink = image.pixels().iter().enumerate().filter(|(_, p)| **p != Rgba::WHITE);
    let points: Vec<_> = ink.map(|(i, _)| ((i % width) as i32, (i / width) as i32)).collect();
    let (xs, ys) = (points.iter().map(|p| p.0), points.iter().map(|p| p.1));
    Some((xs.clone().min()?, ys.clone().min()?, xs.max()?, ys.max()?))
}

fn typing_text() {
    let w = writing();
    assert!(!w.is_action_enabled("undo"));
    type_text(&w, "H");
    type_text(&w, "é");
    assert_eq!(typed(&w), "Hé|");
    let (left, top, right, bottom) = inked(&w).unwrap();
    assert!((200..206).contains(&left) && (220..260).contains(&right), "{left} to {right}");
    assert!(top < 200 && bottom > 200 && bottom - top < 40, "{top} to {bottom}");
    assert!(w.editor().doc.active_image().pixels().contains(&RED));
    assert!(w.is_action_enabled("undo"));
    let before = w.editor().doc.active_image().clone();
    press_key(&w, gdk::Key::Escape, gdk::ModifierType::empty());
    assert!(w.editor().text().is_none());
    assert!(*w.editor().doc.active_image() == before, "the text stays");
    type_text(&w, "more");
    assert!(*w.editor().doc.active_image() == before);
    act(&w, "win.undo");
    assert_eq!(inked(&w), None);
}

fn keys_in_text() {
    let w = writing();
    let (none, ctrl) = (gdk::ModifierType::empty(), gdk::ModifierType::CONTROL_MASK);
    type_text(&w, "one two");
    press_key(&w, gdk::Key::Return, none);
    type_text(&w, "six");
    press_key(&w, gdk::Key::KP_Enter, none);
    assert_eq!(typed(&w), "one two\nsix\n|");
    for (key, held, expected) in [
        (gdk::Key::BackSpace, none, "one two\nsix|"),
        (gdk::Key::Left, none, "one two\nsi|x"),
        (gdk::Key::Right, none, "one two\nsix|"),
        (gdk::Key::Left, ctrl, "one two\n|six"),
        (gdk::Key::Right, ctrl, "one two\nsix|"),
        (gdk::Key::Home, none, "one two\n|six"),
        (gdk::Key::Up, none, "|one two\nsix"),
        (gdk::Key::Up, none, "|one two\nsix"),
        (gdk::Key::End, none, "one two|\nsix"),
        (gdk::Key::Down, none, "one two\nsix|"),
        (gdk::Key::Down, none, "one two\nsix|"),
        (gdk::Key::Home, ctrl, "|one two\nsix"),
        (gdk::Key::Delete, none, "|ne two\nsix"),
        (gdk::Key::Delete, ctrl, "| two\nsix"),
        (gdk::Key::End, ctrl, " two\nsix|"),
        (gdk::Key::BackSpace, ctrl, " two\n|"),
    ] {
        press_key(&w, key, held);
        assert_eq!(typed(&w), expected, "after {key:?}");
    }
    assert!(!w.canvas_key(gdk::Key::Left, gdk::ModifierType::ALT_MASK));
    assert!(!w.canvas_key(gdk::Key::F5, none));
    assert_eq!(typed(&w), " two\n|");
}

fn text_options() {
    let w = writing();
    for (tool, shown) in [(Tool::Brush, false), (Tool::Text, true)] {
        select_tool(&w, tool);
        settle();
        assert_eq!((w.font.is_mapped(), w.alignment.is_mapped()), (shown, shown), "{}", tool.name());
    }
    type_text(&w, "HHHH");
    let normal = inked(&w).unwrap();
    let width = normal.2 - normal.0;
    w.alignment.set_selected(1);
    let centered = inked(&w).unwrap();
    assert!((centered.0 + centered.2 - 400).abs() <= 4, "{centered:?}");
    w.alignment.set_selected(2);
    let right = inked(&w).unwrap();
    assert!((190..=200).contains(&right.2), "{right:?}");
    w.alignment.set_selected(0);
    assert_eq!(inked(&w), Some(normal));
    w.underline.set_active(true);
    assert!(inked(&w).unwrap().3 > normal.3);
    w.underline.set_active(false);
    let middle = |w: &PaintWindow| {
        let e = w.editor();
        e.doc.active_image().pixels().iter().filter(|p| **p == RED).count()
    };
    let before = middle(&w);
    w.strikethrough.set_active(true);
    assert!(middle(&w) > before);
    assert_eq!(inked(&w).unwrap().3, normal.3, "through it, not under it");
    w.strikethrough.set_active(false);
    w.font.set_font_desc(&gtk::pango::FontDescription::from_string("Noto Sans 48"));
    let large = inked(&w).unwrap();
    assert!((large.2 - large.0 - 2 * width).abs() < 8, "{large:?}");
    // Curves, unlike the strokes of an H, need soft edges.
    type_text(&w, "O");
    let soft = |w: &PaintWindow| {
        let e = w.editor();
        e.doc.active_image().pixels().iter().any(|p| *p != RED && *p != Rgba::WHITE)
    };
    assert!(soft(&w));
    w.antialias.set_active(false);
    assert!(!soft(&w) && inked(&w).is_some());
    w.primary.set_rgba(&to_gdk(Rgba::BLACK));
    assert!(!w.editor().doc.active_image().pixels().contains(&RED));
}

fn clicking_in_text_moves_the_cursor() {
    let w = writing();
    type_text(&w, "HHHH\nHHHH");
    let (left, top, right, bottom) = inked(&w).unwrap();
    for (p, expected) in [
        ((left + 1, top + 5), "|HHHH\nHHHH"),
        ((right, top + 5), "HHHH|\nHHHH"),
        (((left + right) / 2, bottom - 5), "HHHH\nHH|HH"),
        // A little beside it still counts.
        ((right + 10, bottom), "HHHH\nHHHH|"),
    ] {
        stroke(&w, p, p, false);
        assert_eq!(typed(&w), expected, "at {p:?}");
    }
    stroke(&w, (500, 400), (500, 400), false);
    assert_eq!(typed(&w), "|");
    type_text(&w, "x");
    assert_eq!(inked(&w).unwrap().0, left, "the first text stays");
}

fn clicking_near_text_counts_up_to_half_a_line() {
    let w = writing();
    type_text(&w, "HHHH\nHHHH");
    let (from, to, near) = {
        let e = w.editor();
        let look = e.text_look().unwrap();
        (look.bounds.0, look.bounds.1, look.caret.1 / 2)
    };
    assert!(near > 10);
    let (x, y) = ((from.0 + to.0) / 2, (from.1 + to.1) / 2);
    let edges = [
        ((from.0 - near, y), (-1, 0)),
        ((to.0 + near - 1, y), (1, 0)),
        ((x, from.1 - near), (0, -1)),
        ((x, to.1 + near - 1), (0, 1)),
    ];
    for (p, out) in edges {
        stroke(&w, p, p, false);
        assert_ne!(typed(&w), "|", "at {p:?}");
        let p = (p.0 + out.0, p.1 + out.1);
        stroke(&w, p, p, false);
        assert_eq!(typed(&w), "|", "at {p:?}");
        act(&w, "win.undo");
        stroke(&w, (200, 200), (200, 200), false);
        type_text(&w, "HHHH\nHHHH");
    }
}

fn text_moves_on_the_canvas() {
    let w = writing();
    type_text(&w, "HH");
    let (left, top, right, bottom) = inked(&w).unwrap();
    stroke(&w, (600, 500), (650, 400), true);
    assert_eq!(inked(&w), Some((left + 50, top - 100, right + 50, bottom - 100)));
    let handle = w.editor().handles()[0];
    let handle = (handle.0 as i32, handle.1 as i32);
    stroke(&w, handle, (handle.0 - 50, handle.1 + 100), false);
    assert_eq!(inked(&w), Some((left, top, right, bottom)));
    type_text(&w, "H");
    assert_eq!(typed(&w), "HHH|");
    // What is pushed out of the picture comes back.
    stroke(&w, (600, 500), (600, -500), true);
    assert_eq!(inked(&w), None);
    stroke(&w, (600, 100), (600, 1100), true);
    assert_eq!(inked(&w).unwrap().1, top);
}

fn pasting_into_text() {
    let w = writing();
    w.window.clipboard().set_text("two\nlines");
    act(&w, "win.paste");
    wait_until("the text is pasted", || typed(&w) == "two\nlines|");
    // A picture is still pasted as a picture.
    foreign_copy(&w, &Image::new(3, 2, RED));
    act(&w, "win.paste");
    wait_until("the picture is pasted", || selected_bounds(&w).is_some());
    assert!(w.editor().text().is_none());
}

fn text_cursor_is_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("red.png");
    write_png(&path, &Image::new(60, 60, RED));
    let w = window();
    w.open(&path);
    settle();
    w.font.set_font_desc(&gtk::pango::FontDescription::from_string("Noto Sans 12"));
    select_tool(&w, Tool::Text);
    let p = at(&w, 20, 30);
    w.canvas_motion(p.0, p.1);
    assert_eq!(w.canvas.cursor().and_then(|c| c.name()).unwrap(), "text");
    stroke(&w, (20, 30), (20, 30), false);
    // The picture starts at (5, 5); the first line is around where was clicked.
    let mut s = render(&w, 70);
    let mut row = |y| (23..28).map(|x| surface_pixel(&mut s, x, y)).collect::<Vec<_>>();
    let (red, black, white) = (0xFFFF_0000, 0xFF00_0000, 0xFFFF_FFFF);
    assert_eq!(row(35), [red, white, black, white, red]);
    assert_eq!((row(18), row(52)), (vec![red; 5], vec![red; 5]), "no higher than a line");
    press_key(&w, gdk::Key::Escape, gdk::ModifierType::empty());
    let mut s = render(&w, 70);
    assert_eq!(surface_pixel(&mut s, 25, 35), red);
}

fn text_cursor_follows_the_zoom() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("red.png");
    write_png(&path, &Image::new(60, 60, RED));
    let w = window();
    w.open(&path);
    settle();
    w.font.set_font_desc(&gtk::pango::FontDescription::from_string("Noto Sans 12"));
    select_tool(&w, Tool::Text);
    stroke(&w, (20, 30), (20, 30), false);
    act(&w, "win.zoom-in");
    act(&w, "win.zoom-in");
    assert_eq!(w.view().zoom, 2.0);
    let ((x, y), height) = w.editor().text_look().unwrap().caret;
    let (x, y, height) = (x as usize, y as usize, height as usize);
    // The picture is 120 pixels now and starts at (20, 20).
    let mut s = render(&w, 160);
    let black: Vec<_> = (0..160).filter(|y| surface_pixel(&mut s, 20 + 2 * x, *y) == 0xFF00_0000).collect();
    assert_eq!(black, (20 + 2 * y..20 + 2 * (y + height)).collect::<Vec<_>>());
}

fn keys_type_only_while_there_is_text() {
    let w = writing();
    let context = |w: &PaintWindow| w.canvas_keys.im_context().is_some();
    assert!(context(&w));
    select_tool(&w, Tool::Brush);
    assert!(!context(&w));
    select_tool(&w, Tool::Text);
    assert!(context(&w));
    press_key(&w, gdk::Key::Escape, gdk::ModifierType::empty());
    assert!(!context(&w));
}

fn recolor_picks_colors_with_ctrl() {
    let w = window();
    w.primary.set_rgba(&to_gdk(RED));
    select_tool(&w, Tool::Recolor);
    let p = at(&w, 8, 12);
    w.canvas_press_with(p.0, p.1, gdk::BUTTON_PRIMARY, gdk::ModifierType::CONTROL_MASK);
    w.canvas_release();
    assert_eq!(from_gdk(&w.primary.rgba()), Rgba::WHITE);
}

fn gradient_options() {
    let w = window();
    let names = w.gradient.model().and_downcast::<gtk::StringList>().unwrap();
    let names: Vec<String> = (0..names.n_items()).map(|i| names.string(i).unwrap().to_string()).collect();
    assert_eq!(names, ["Linear", "Reflected", "Diamond", "Radial", "Conical"]);
    w.primary.set_rgba(&to_gdk(RED));
    w.secondary.set_rgba(&to_gdk(Rgba::BLACK));
    for (tool, shown) in [(Tool::Brush, false), (Tool::Gradient, true)] {
        select_tool(&w, tool);
        settle();
        assert_eq!((w.gradient.is_mapped(), w.gradient_alpha.is_mapped()), (shown, shown));
    }
    stroke(&w, (100, 100), (200, 100), false);
    assert_eq!((pixel(&w, 0, 0), pixel(&w, 300, 300)), (RED, Rgba::BLACK));
    w.gradient.set_selected(3);
    assert_eq!((pixel(&w, 0, 0), pixel(&w, 100, 100)), (Rgba::BLACK, RED));
    w.gradient_alpha.set_active(true);
    assert_eq!((pixel(&w, 0, 0).a, pixel(&w, 100, 100)), (0, Rgba::WHITE));
}

fn opening_another_picture_drops_the_handles() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("red.png");
    write_png(&path, &Image::new(50, 50, RED));
    let w = window();
    select_tool(&w, Tool::Line);
    stroke(&w, (10, 10), (40, 10), false);
    w.open(&path);
    select_tool(&w, Tool::Brush);
    stroke(&w, (1, 1), (1, 1), false);
    select_tool(&w, Tool::Line);
    assert!(w.editor().handles().is_empty());
}

fn arrow_keys_move_with_the_move_tools() {
    let w = window();
    select_tool(&w, Tool::RectangleSelect);
    stroke(&w, (50, 50), (59, 59), false);
    let none = gdk::ModifierType::empty();
    assert!(!w.canvas_key(gdk::Key::Left, none), "not with this tool");
    select_tool(&w, Tool::MoveSelection);
    for (key, held, expected) in [
        (gdk::Key::Left, none, (49, 50)),
        (gdk::Key::Up, none, (49, 49)),
        (gdk::Key::Right, gdk::ModifierType::CONTROL_MASK, (59, 49)),
        (gdk::Key::Down, gdk::ModifierType::CONTROL_MASK, (59, 59)),
    ] {
        assert!(w.canvas_key(key, held));
        assert_eq!(selected_bounds(&w), Some((expected.0, expected.1, 10, 10)));
    }
    assert!(!w.canvas_key(gdk::Key::a, none));
}

fn pressing_the_canvas_takes_the_keyboard_from_text_fields() {
    let w = window();
    select_tool(&w, Tool::Brush);
    settle();
    w.width.grab_focus();
    assert!(!w.canvas.has_focus());
    stroke(&w, (5, 5), (6, 6), false);
    assert!(gtk::prelude::GtkWindowExt::focus(&w.window).is_some_and(|f| f == *w.canvas.upcast_ref::<gtk::Widget>()));
    assert!(w.tools.iter().all(|(_, b)| !b.gets_focus_on_click()));
}

fn pointer_position_shows_over_the_picture() {
    let w = window();
    let p = at(&w, 12, 34);
    w.canvas_motion(p.0, p.1);
    assert_eq!(w.position.label(), "12, 34");
    for (x, y) in [(-1, 5), (5, -1), (800, 5), (5, 600)] {
        let p = at(&w, x, y);
        w.canvas_motion(p.0, p.1);
        assert_eq!(w.position.label(), "", "({x}, {y}) is outside");
    }
}

fn layer_panel_collapses_in_a_narrow_window() {
    let w = window();
    assert!(!w.split.is_collapsed() && w.split.shows_sidebar());
    w.window.set_default_size(500, 500);
    wait_until("the panel collapses", || w.split.is_collapsed());
    w.layers_toggle.set_active(true);
    assert!(w.split.shows_sidebar());
    w.layers_toggle.set_active(false);
    assert!(!w.split.shows_sidebar());
}

// View ------------------------------------------------------------------------

fn zoom_changes_the_canvas_size() {
    let w = window();
    act(&w, "win.zoom-in");
    assert_eq!(w.view().zoom, 1.5);
    assert_eq!((w.canvas.content_width(), w.canvas.content_height()), (1200, 900));
    assert_eq!(w.status.label(), "800 × 600 · 150%");
    act(&w, "win.zoom-out");
    act(&w, "win.zoom-out");
    assert_eq!(w.view().zoom, 0.75);
    act(&w, "win.zoom-reset");
    assert_eq!(w.view().zoom, 1.0);
}

fn canvas_draws_at_any_zoom() {
    let w = window();
    for _ in 0..3 {
        act(&w, "win.zoom-out");
        w.canvas.queue_draw();
        settle();
    }
}

// Image and layers ------------------------------------------------------------

fn image_menu_rotates_and_flips() {
    let w = window();
    act(&w, "win.rotate-clockwise");
    assert_eq!(w.status.label(), "600 × 800 · 100%");
    act(&w, "win.rotate-counter-clockwise");
    act(&w, "win.flip-horizontal");
    act(&w, "win.flip-vertical");
    assert_eq!(w.status.label(), "800 × 600 · 100%");
    act(&w, "win.invert");
    assert_eq!(pixel(&w, 0, 0), Rgba::BLACK);
    red_dot(&w);
    act(&w, "win.black-and-white");
    assert_eq!(pixel(&w, 3, 3), Rgba::new(76, 76, 76, 255));
}

fn layer_panel_follows_the_document() {
    let w = window();
    act(&w, "win.layer-add");
    act(&w, "win.layer-duplicate");
    assert_eq!(layer_names(&w), ["Layer 2 copy", "Layer 2", "Background"]);
    assert_eq!(w.layers.selected_row().unwrap().index(), 0);
    assert!(w.is_action_enabled("layer-delete") && !w.is_action_enabled("layer-up"));
    act(&w, "win.layer-down");
    assert_eq!(layer_names(&w), ["Layer 2", "Layer 2 copy", "Background"]);
    assert_eq!(w.layers.selected_row().unwrap().index(), 1);
    act(&w, "win.layer-up");
    act(&w, "win.layer-merge-down");
    assert_eq!(layer_names(&w), ["Layer 2", "Background"]);
    act(&w, "win.layer-delete");
    assert_eq!(layer_names(&w), ["Background"]);
    act(&w, "win.layer-add");
    act(&w, "win.flatten");
    assert_eq!(layer_names(&w), ["Background"]);
}

fn choosing_a_layer_row_makes_it_active() {
    let w = window();
    act(&w, "win.layer-add");
    w.layers.select_row(w.layers.row_at_index(1).as_ref());
    assert_eq!(w.editor().doc.active(), 0);
    assert!(w.is_action_enabled("layer-up") && !w.is_action_enabled("layer-down"));
}

fn visibility_check_belongs_to_its_row() {
    let w = window();
    act(&w, "win.layer-add");
    act(&w, "win.layer-add");
    // Rows run top layer first: row 2 is the background, layer 0.
    visible_check(&w, 2).set_active(false);
    let visible: Vec<bool> = w.editor().doc.layers().iter().map(|l| l.visible).collect();
    assert_eq!(visible, [false, true, true]);
}

fn visibility_and_opacity_controls() {
    let w = window();
    visible_check(&w, 0).set_active(false);
    assert!(!w.editor().doc.layers()[0].visible);
    assert_eq!(pixel(&w, 0, 0), Rgba::TRANSPARENT);
    act(&w, "win.undo");
    assert!(visible_check(&w, 0).is_active());
    w.opacity.set_value(50.0);
    w.opacity.set_value(40.0);
    assert_eq!(w.editor().doc.layers()[0].opacity, 102);
    act(&w, "win.undo");
    assert_eq!(w.opacity.value(), 100.0);
}

fn blend_mode_follows_the_active_layer() {
    let w = window();
    act(&w, "win.layer-add");
    let multiply = BlendMode::ALL.iter().position(|m| *m == BlendMode::Multiply).unwrap() as u32;
    w.blend.set_selected(multiply);
    let shown = w.blend.selected_item().and_downcast::<gtk::StringObject>().unwrap();
    assert_eq!(shown.string(), "Multiply");
    assert_eq!(w.editor().doc.layers()[1].blend, BlendMode::Multiply);
    w.layers.select_row(w.layers.row_at_index(1).as_ref());
    assert_eq!(w.blend.selected(), 0);
    w.layers.select_row(w.layers.row_at_index(0).as_ref());
    assert_eq!(w.blend.selected(), multiply);
    act(&w, "win.undo");
    assert_eq!(w.blend.selected(), 0);
}

/// A window with a small picture in one grey.
fn gray_window(v: u8) -> PaintWindow {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gray.png");
    write_png(&path, &Image::new(4, 3, Rgba::new(v, v, v, 255)));
    let w = window();
    assert!(w.open(&path));
    w
}

fn instant_adjustments_change_the_layer() {
    let w = gray_window(128);
    act(&w, "win.sepia");
    assert_eq!(pixel(&w, 0, 0), Rgba::new(147, 128, 112, 255));
    // A single colour has no range to stretch.
    act(&w, "win.auto-level");
    assert_eq!(pixel(&w, 0, 0), Rgba::new(147, 128, 112, 255));
}

fn sliders(w: &PaintWindow) -> Vec<gtk::Scale> {
    let dialog = alert(w).expect("a dialog");
    descendants(dialog.upcast_ref()).into_iter().filter_map(|c| c.downcast::<gtk::Scale>().ok()).collect()
}

fn adjustment_dialog_previews_then_applies() {
    let w = window();
    act(&w, "win.brightness-contrast");
    assert_eq!(alert(&w).unwrap().heading().unwrap(), "Brightness and Contrast");
    let s = sliders(&w);
    assert_eq!(s.iter().map(|s| s.value()).collect::<Vec<_>>(), [0.0, 0.0]);
    s[0].set_value(-55.0);
    assert_eq!(pixel(&w, 0, 0), Rgba::new(200, 200, 200, 255));
    assert!(!w.is_action_enabled("undo"));
    s[0].set_value(-5.0);
    respond(&w, "apply");
    assert_eq!(pixel(&w, 0, 0), Rgba::new(250, 250, 250, 255));
    act(&w, "win.undo");
    assert_eq!(pixel(&w, 0, 0), Rgba::WHITE);
}

fn cancelled_adjustment_leaves_the_picture() {
    let w = window();
    act(&w, "win.hue-saturation");
    let s = sliders(&w);
    assert_eq!(s.iter().map(|s| s.value()).collect::<Vec<_>>(), [0.0, 100.0, 0.0]);
    s[2].set_value(-100.0);
    assert_eq!(pixel(&w, 0, 0), Rgba::BLACK);
    respond(&w, "cancel");
    assert_eq!(pixel(&w, 0, 0), Rgba::WHITE);
    assert!(!w.is_action_enabled("undo"));
}

/// A picture of 20 × 20 pixels of which the left half has `color`.
fn halves(color: Rgba) -> Image {
    let mut image = Image::new(20, 20, Rgba::WHITE);
    (0..200).for_each(|i| image.set(i % 10, i / 10, color));
    image
}

fn picture_window(image: &Image) -> PaintWindow {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("picture.png");
    write_png(&path, image);
    let w = window();
    assert!(w.open(&path));
    settle();
    w
}

fn halves_window() -> PaintWindow {
    picture_window(&halves(Rgba::BLACK))
}

/// Waits until the effect is shown with the current settings.
fn rendered(w: &PaintWindow) {
    wait_until("the effect", || alert(w).unwrap().is_response_enabled("apply"));
}

fn effect_dialog_previews_then_applies() {
    let w = halves_window();
    let before = w.editor().doc.active_image().clone();
    act(&w, "win.gaussian-blur");
    assert!(!alert(&w).unwrap().is_response_enabled("apply"), "not before it is shown");
    rendered(&w);
    assert_eq!(alert(&w).unwrap().heading().unwrap(), "Gaussian Blur");
    assert!(pixel(&w, 9, 5).r > 0 && pixel(&w, 7, 5) == Rgba::BLACK);
    assert!(!w.is_action_enabled("undo"));
    // Only the last one counts, and each starts from the original.
    for radius in [200.0, 9.0, 0.0, 5.0] {
        sliders(&w)[0].set_value(radius);
        assert!(!alert(&w).unwrap().is_response_enabled("apply"));
    }
    rendered(&w);
    assert!(pixel(&w, 5, 5).r > 0 && pixel(&w, 4, 5) == Rgba::BLACK);
    respond(&w, "apply");
    assert!(pixel(&w, 5, 5).r > 0);
    act(&w, "win.undo");
    assert!(*w.editor().doc.active_image() == before);
    assert!(!w.is_action_enabled("undo"));
}

fn cancelled_effect_leaves_the_picture() {
    let w = halves_window();
    let before = w.editor().doc.active_image().clone();
    act(&w, "win.sharpen");
    // Once after it was shown, and once before.
    rendered(&w);
    respond(&w, "cancel");
    act(&w, "win.gaussian-blur");
    respond(&w, "cancel");
    let until = Instant::now() + Duration::from_millis(300);
    wait_until("any late result", || Instant::now() > until);
    assert!(*w.editor().doc.active_image() == before);
    assert!(!w.is_action_enabled("undo"));
}

fn effects_give_way_to_other_changes() {
    let w = halves_window();
    act(&w, "win.gaussian-blur");
    rendered(&w);
    act(&w, "win.invert");
    sliders(&w)[0].set_value(9.0);
    rendered(&w);
    let inverted = |w: &PaintWindow| (pixel(w, 0, 0), pixel(w, 9, 5), pixel(w, 10, 5));
    assert_eq!(inverted(&w), (Rgba::WHITE, Rgba::WHITE, Rgba::BLACK));
    respond(&w, "apply");
    assert_eq!(inverted(&w), (Rgba::WHITE, Rgba::WHITE, Rgba::BLACK));
    act(&w, "win.undo");
    assert_eq!(pixel(&w, 0, 0), Rgba::BLACK);
    assert!(!w.is_action_enabled("undo"));
}

fn motion_blur_has_a_check_box() {
    let w = halves_window();
    act(&w, "win.motion-blur");
    rendered(&w);
    let s = sliders(&w);
    assert_eq!(s.iter().map(|s| s.value()).collect::<Vec<_>>(), [25.0, 10.0]);
    s[0].set_value(0.0);
    s[1].set_value(4.0);
    rendered(&w);
    assert!(pixel(&w, 8, 5).r > 0 && pixel(&w, 11, 5).r < 255, "to both sides");
    let all = descendants(alert(&w).unwrap().upcast_ref());
    let check = all.into_iter().find_map(|c| c.downcast::<gtk::CheckButton>().ok()).unwrap();
    assert_eq!((check.label().unwrap().as_str(), check.is_active()), ("Centered", true));
    check.set_active(false);
    rendered(&w);
    assert!(pixel(&w, 9, 5) == Rgba::BLACK && pixel(&w, 13, 5).r < 255, "only forward");
    respond(&w, "cancel");
}

fn every_effect_works() {
    // What it is called, its first settings, and ones that show in the picture.
    for (action, title, defaults, changed) in [
        ("radial-blur", "Radial Blur", vec![2.0, 0.0, 0.0, 2.0], vec![90.0, 100.0, -100.0, 1.0]),
        ("unfocus", "Unfocus", vec![4.0], vec![2.0]),
        ("zoom-blur", "Zoom Blur", vec![10.0, 0.0, 0.0], vec![100.0, 100.0, -100.0]),
        ("median", "Median", vec![10.0, 50.0], vec![2.0, 10.0]),
        ("sharpen", "Sharpen", vec![2.0], vec![3.0]),
    ] {
        // Sharpening needs something between black and white.
        let mut before = halves(Rgba::new(90, 90, 90, 255));
        before.set(5, 5, Rgba::new(120, 120, 120, 255));
        let w = picture_window(&before);
        act(&w, &format!("win.{action}"));
        rendered(&w);
        assert_eq!(alert(&w).unwrap().heading().unwrap(), title);
        let s = sliders(&w);
        assert_eq!(s.iter().map(|s| s.value()).collect::<Vec<_>>(), defaults, "{action}");
        s.iter().zip(changed).for_each(|(s, v)| s.set_value(v));
        rendered(&w);
        respond(&w, "apply");
        let (e, center) = (w.editor(), (1.0, -1.0));
        let expected = match action {
            "radial-blur" => effect::radial_blur(&before, 90.0, 1, center),
            "unfocus" => effect::unfocus(&before, 2),
            "zoom-blur" => effect::zoom_blur(&before, 100, center),
            "median" => effect::median(&before, 2, 10),
            _ => effect::sharpen(&before, 3),
        };
        assert!(expected != before, "{action} does something");
        assert!(*e.doc.active_image() == expected, "{action}");
    }
}

fn menu_has_the_effects() {
    let w = window();
    let button = descendants(w.window.upcast_ref())
        .into_iter()
        .filter_map(|c| c.downcast::<gtk::MenuButton>().ok())
        .find(|b| b.menu_model().is_some())
        .unwrap();
    let actions: Vec<_> = menu_accels(&button.menu_model().unwrap()).into_iter().map(|(a, _)| a).collect();
    for name in ["gaussian-blur", "motion-blur", "radial-blur", "unfocus", "zoom-blur", "median", "sharpen"] {
        assert!(actions.contains(&format!("win.{name}")), "{name}");
    }
}

fn posterize_dialog_applies_its_default() {
    let w = gray_window(20);
    act(&w, "win.posterize");
    assert_eq!(sliders(&w)[0].value(), 16.0);
    // What the dialog shows is what Apply does, without touching a slider.
    assert_eq!(pixel(&w, 0, 0), Rgba::new(17, 17, 17, 255));
    respond(&w, "apply");
    assert_eq!(pixel(&w, 0, 0), Rgba::new(17, 17, 17, 255));
}

// Files -----------------------------------------------------------------------

fn save_and_open_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let w = window();
    w.width.set_value(1.0);
    w.primary.set_rgba(&to_gdk(RED));
    stroke(&w, (1, 1), (1, 1), false);
    let path = dir.path().join("picture");
    assert!(w.save_to(&path));
    let saved = dir.path().join("picture.png");
    assert_eq!(w.path(), Some(saved.clone()));
    assert_eq!(w.title.title(), "picture.png");
    assert!(!dir.path().join(".picture.png.part").exists());

    let w2 = window();
    assert!(w2.open(&saved));
    assert_eq!(pixel(&w2, 1, 1), RED);
    assert_eq!(w2.status.label(), "800 × 600 · 100%");
    assert_eq!(w2.path(), Some(saved));
    assert!(!w2.is_action_enabled("undo"));
}

fn save_action_writes_to_the_open_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.png");
    write_png(&path, &Image::new(4, 3, Rgba::WHITE));
    let w = window();
    w.open(&path);
    act(&w, "win.invert");
    act(&w, "win.save");
    assert_eq!(w.title.title(), "a.png");
    assert_eq!(file::load(&path).unwrap(), Image::new(4, 3, Rgba::BLACK));
}

const MERGED: &str = "Saved as PNG: the layers were merged in the file";

fn saving_layers_warns_that_they_are_merged() {
    let dir = tempfile::tempdir().unwrap();
    let w = window();
    assert!(w.save_to(&dir.path().join("one.png")));
    settle();
    assert!(!toasted(&w, MERGED));
    for layers in [2, 3] {
        let w = window();
        while w.editor().doc.layers().len() < layers {
            act(&w, "win.layer-add");
        }
        assert!(w.save_to(&dir.path().join("x.png")));
        settle();
        assert!(toasted(&w, MERGED), "no warning with {layers} layers");
        assert_eq!(w.editor().doc.layers().len(), layers);
    }
}

fn failed_save_says_why() {
    let w = window();
    assert!(!w.save_to(Path::new("/no/such/dir/x.png")));
    settle();
    let shown = descendants(w.window.upcast_ref())
        .iter()
        .filter_map(|c| c.downcast_ref::<gtk::Label>().map(|l| l.label().to_string()))
        .any(|l| l.starts_with("Could not save /no/such/dir/x.png"));
    assert!(shown);
}

fn open_and_save_as_show_file_dialogs() {
    let w = window();
    for (action, title) in [("win.open", "Open Picture"), ("win.save-as", "Save Picture")] {
        act(&w, action);
        wait_until(title, || toplevel(title).is_some());
        toplevel(title).unwrap().close();
        wait_until("dialog closed", || toplevel(title).is_none());
    }
    assert_eq!(w.path(), None);
}

fn main_menu_has_the_file_actions() {
    let w = window();
    let button = descendants(w.window.upcast_ref())
        .into_iter()
        .find_map(|c| c.downcast::<gtk::MenuButton>().ok())
        .expect("a menu button");
    assert!(button.menu_model().is_some_and(|m| m.n_items() > 0));
}

/// Pixel (x, y) of `surface`, as Cairo's premultiplied ARGB.
fn surface_pixel(surface: &mut cairo::ImageSurface, x: usize, y: usize) -> u32 {
    let stride = surface.stride() as usize;
    let data = surface.data().unwrap();
    let at = y * stride + x * 4;
    u32::from_ne_bytes(data[at..at + 4].try_into().unwrap())
}

/// Draws the canvas into a `size` × `size` surface.
fn render(w: &PaintWindow, size: i32) -> cairo::ImageSurface {
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, size, size).unwrap();
    {
        let cr = cairo::Context::new(&surface).unwrap();
        w.draw(&cr, size, size);
    }
    surface.flush();
    surface
}

fn canvas_shows_the_picture_over_a_checkerboard() {
    const GREY: u32 = 0xFFCC_CCCC;
    const RED_ARGB: u32 = 0xFFFF_0000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("small.png");
    let mut image = Image::new(4, 3, Rgba::WHITE);
    image.set(0, 0, Rgba::TRANSPARENT);
    image.set(1, 1, RED);
    write_png(&path, &image);
    let w = window();
    assert!(w.open(&path));

    // 100%: a 4 × 3 picture in a 20 × 20 canvas starts at (8, 8).
    let mut s = render(&w, 20);
    assert_eq!(surface_pixel(&mut s, 7, 8), 0, "outside the picture");
    assert_eq!(surface_pixel(&mut s, 8, 8), GREY, "checkerboard under transparency");
    assert_eq!(surface_pixel(&mut s, 9, 9), RED_ARGB);
    assert_eq!(surface_pixel(&mut s, 10, 9), 0xFFFF_FFFF);
    assert_eq!(surface_pixel(&mut s, 12, 9), 0, "right of the picture");

    // 200%: 8 × 6, starting at (6, 7); pixel (1, 1) covers (8..10, 9..11).
    act(&w, "win.zoom-in");
    act(&w, "win.zoom-in");
    let mut s = render(&w, 20);
    for (x, y) in [(8, 9), (9, 10)] {
        assert_eq!(surface_pixel(&mut s, x, y), RED_ARGB, "({x}, {y})");
    }
    assert_eq!(surface_pixel(&mut s, 10, 9), 0xFFFF_FFFF);
    assert_eq!(surface_pixel(&mut s, 7, 8), GREY);
}

fn failures_are_reported_not_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let w = window();
    assert!(!w.open(&dir.path().join("missing.png")));
    assert!(!w.save_to(&dir.path().join("no/such/dir/x.png")));
    assert!(!w.save_to(Path::new("/")));
    assert_eq!(w.path(), None);
}

fn other_formats_open_without_a_file_to_save_to() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("a.png");
    write_png(&png, &Image::new(2, 2, RED));
    let tiff = dir.path().join("a.tiff");
    std::fs::copy(&png, &tiff).unwrap();
    let w = window();
    assert!(w.open(&tiff));
    assert_eq!(w.path(), None);
    assert_eq!(pixel(&w, 1, 1), RED);
}

fn file_helpers() {
    assert!(file::is_png(Path::new("a.PNG")));
    assert!(!file::is_png(Path::new("a.jpg")) && !file::is_png(Path::new("png")));
    assert_eq!(file::with_png_extension(Path::new("/t/a.jpg")), Path::new("/t/a.png"));
    assert_eq!(file::with_png_extension(Path::new("/t/a.png")), Path::new("/t/a.png"));
    assert_eq!(file::title(None, false), "Untitled");
    assert_eq!(file::title(Some(Path::new("/t/b.png")), true), "b.png *");
    let png = file::png_filter();
    assert_eq!(png.name().as_deref(), Some("PNG"));
    assert_eq!(png.to_gvariant().to_string(), "('PNG', [(uint32 1, 'image/png'), (0, '*.[pP][nN][gG]')])");
    let pictures = file::picture_filter();
    assert_eq!(pictures.name().as_deref(), Some("Pictures"));
    assert_eq!(pictures.to_gvariant().to_string(), "('Pictures', [(uint32 1, 'image/*')])");
}

fn color_conversion_round_trips() {
    let c = Rgba::new(1, 128, 254, 200);
    assert_eq!(from_gdk(&to_gdk(c)), c);
    assert_eq!(from_gdk(&gtk::gdk::RGBA::new(2.0, -1.0, 0.5, 1.0)), Rgba::new(255, 0, 128, 255));
}

// Unsaved changes ---------------------------------------------------------------

fn new_without_changes_replaces_at_once() {
    let w = window();
    let dir = tempfile::tempdir().unwrap();
    act(&w, "win.rotate-clockwise");
    assert!(w.save_to(&dir.path().join("a.png")));
    act(&w, "win.new");
    assert!(alert(&w).is_none());
    assert_eq!(w.status.label(), "800 × 600 · 100%");
}

fn new_with_changes_asks_first() {
    let w = window();
    act(&w, "win.rotate-clockwise");
    act(&w, "win.new");
    respond(&w, "cancel");
    assert_eq!(w.status.label(), "600 × 800 · 100%");
    act(&w, "win.new");
    respond(&w, "discard");
    assert_eq!(w.status.label(), "800 × 600 · 100%");
    assert!(!w.editor().doc.is_dirty());
}

fn save_from_the_dialog_saves_then_continues() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keep.png");
    let w = window();
    act(&w, "win.invert");
    assert!(w.save_to(&path));
    act(&w, "win.rotate-clockwise");
    act(&w, "win.new");
    respond(&w, "save");
    assert_eq!(file::load(&path).unwrap().width(), 600);
    assert_eq!(w.path(), None);
    assert_eq!(w.status.label(), "800 × 600 · 100%");
}

fn closing_with_changes_asks_first() {
    let w = window();
    act(&w, "win.invert");
    w.window.close();
    settle();
    assert!(w.window.is_visible());
    respond(&w, "cancel");
    assert!(w.window.is_visible());
    w.window.close();
    settle();
    respond(&w, "discard");
    assert!(!w.window.is_visible());
}

fn closing_without_changes_just_closes() {
    let w = window();
    w.window.close();
    settle();
    assert!(!w.window.is_visible());
}

fn main() {
    adw::init().expect("GTK needs a display (run through ./dev.sh)");
    let tests: &[(&str, fn())] = &[
        ("opens_with_a_blank_picture", opens_with_a_blank_picture),
        ("window_works_without_a_handle", window_works_without_a_handle),
        ("application_registers_shortcuts", application_registers_shortcuts),
        ("brush_stroke_paints_and_marks_unsaved", brush_stroke_paints_and_marks_unsaved),
        ("right_button_paints_with_the_secondary_color", right_button_paints_with_the_secondary_color),
        ("tool_options_reach_the_editor", tool_options_reach_the_editor),
        ("picker_updates_the_color_buttons", picker_updates_the_color_buttons),
        ("swap_colors_swaps_the_buttons", swap_colors_swaps_the_buttons),
        ("every_tool_can_be_chosen", every_tool_can_be_chosen),
        ("shapes_and_fill_through_the_canvas", shapes_and_fill_through_the_canvas),
        ("tool_buttons_have_icons_and_names", tool_buttons_have_icons_and_names),
        ("only_the_options_of_the_tool_show", only_the_options_of_the_tool_show),
        ("layer_thumbnails_follow_the_picture", layer_thumbnails_follow_the_picture),
        ("visibility_button_shows_an_eye", visibility_button_shows_an_eye),
        ("pointer_position_shows_over_the_picture", pointer_position_shows_over_the_picture),
        ("layer_panel_collapses_in_a_narrow_window", layer_panel_collapses_in_a_narrow_window),
        ("selecting_on_the_canvas", selecting_on_the_canvas),
        ("edit_menu_works_on_the_selection", edit_menu_works_on_the_selection),
        ("editing_keys_leave_text_fields_alone", editing_keys_leave_text_fields_alone),
        ("selection_outline_is_drawn", selection_outline_is_drawn),
        ("selection_outline_follows_the_zoom", selection_outline_follows_the_zoom),
        ("menu_shows_the_editing_keys", menu_shows_the_editing_keys),
        ("resizing_keeps_the_proportions", resizing_keeps_the_proportions),
        ("resizing_uses_the_chosen_quality", resizing_uses_the_chosen_quality),
        ("impossible_sizes_cannot_be_applied", impossible_sizes_cannot_be_applied),
        ("canvas_size_adds_room_around_the_picture", canvas_size_adds_room_around_the_picture),
        ("antialiasing_can_be_turned_off", antialiasing_can_be_turned_off),
        ("an_action_during_a_drag_ends_it", an_action_during_a_drag_ends_it),
        ("a_line_is_bent_on_the_canvas", a_line_is_bent_on_the_canvas),
        ("enter_finishes_a_line", enter_finishes_a_line),
        ("handles_are_as_large_at_every_zoom", handles_are_as_large_at_every_zoom),
        ("new_settings_change_the_line_with_handles", new_settings_change_the_line_with_handles),
        ("handles_are_drawn", handles_are_drawn),
        ("gradient_options", gradient_options),
        ("opening_another_picture_drops_the_handles", opening_another_picture_drops_the_handles),
        ("handles_are_drawn_in_their_place_at_every_zoom", handles_are_drawn_in_their_place_at_every_zoom),
        ("shift_makes_squares_even_halfway", shift_makes_squares_even_halfway),
        ("clone_stamp_on_the_canvas", clone_stamp_on_the_canvas),
        ("clone_stamp_with_a_source_says_nothing", clone_stamp_with_a_source_says_nothing),
        ("typing_text", typing_text),
        ("keys_in_text", keys_in_text),
        ("text_options", text_options),
        ("clicking_in_text_moves_the_cursor", clicking_in_text_moves_the_cursor),
        ("text_moves_on_the_canvas", text_moves_on_the_canvas),
        ("pasting_into_text", pasting_into_text),
        ("clicking_near_text_counts_up_to_half_a_line", clicking_near_text_counts_up_to_half_a_line),
        ("text_cursor_follows_the_zoom", text_cursor_follows_the_zoom),
        ("text_cursor_is_drawn", text_cursor_is_drawn),
        ("keys_type_only_while_there_is_text", keys_type_only_while_there_is_text),
        ("recolor_picks_colors_with_ctrl", recolor_picks_colors_with_ctrl),
        ("combine_modes_have_names", combine_modes_have_names),
        ("icon_buttons_have_an_icon_action_and_tooltip", icon_buttons_have_an_icon_action_and_tooltip),
        ("stage_points_map_to_the_canvas", stage_points_map_to_the_canvas),
        ("copy_cut_and_paste", copy_cut_and_paste),
        ("pastes_pictures_from_other_programs", pastes_pictures_from_other_programs),
        ("other_programs_get_the_copied_picture", other_programs_get_the_copied_picture),
        ("pasting_without_a_picture_says_so", pasting_without_a_picture_says_so),
        ("pasting_something_large_asks_first", pasting_something_large_asks_first),
        ("pastes_into_a_new_layer_or_picture", pastes_into_a_new_layer_or_picture),
        ("arrow_keys_move_with_the_move_tools", arrow_keys_move_with_the_move_tools),
        (
            "pressing_the_canvas_takes_the_keyboard_from_text_fields",
            pressing_the_canvas_takes_the_keyboard_from_text_fields,
        ),
        ("zoom_changes_the_canvas_size", zoom_changes_the_canvas_size),
        ("canvas_draws_at_any_zoom", canvas_draws_at_any_zoom),
        ("image_menu_rotates_and_flips", image_menu_rotates_and_flips),
        ("layer_panel_follows_the_document", layer_panel_follows_the_document),
        ("choosing_a_layer_row_makes_it_active", choosing_a_layer_row_makes_it_active),
        ("visibility_check_belongs_to_its_row", visibility_check_belongs_to_its_row),
        ("visibility_and_opacity_controls", visibility_and_opacity_controls),
        ("canvas_shows_the_picture_over_a_checkerboard", canvas_shows_the_picture_over_a_checkerboard),
        ("blend_mode_follows_the_active_layer", blend_mode_follows_the_active_layer),
        ("instant_adjustments_change_the_layer", instant_adjustments_change_the_layer),
        ("adjustment_dialog_previews_then_applies", adjustment_dialog_previews_then_applies),
        ("cancelled_adjustment_leaves_the_picture", cancelled_adjustment_leaves_the_picture),
        ("effect_dialog_previews_then_applies", effect_dialog_previews_then_applies),
        ("cancelled_effect_leaves_the_picture", cancelled_effect_leaves_the_picture),
        ("effects_give_way_to_other_changes", effects_give_way_to_other_changes),
        ("motion_blur_has_a_check_box", motion_blur_has_a_check_box),
        ("every_effect_works", every_effect_works),
        ("menu_has_the_effects", menu_has_the_effects),
        ("posterize_dialog_applies_its_default", posterize_dialog_applies_its_default),
        ("failed_save_says_why", failed_save_says_why),
        ("open_and_save_as_show_file_dialogs", open_and_save_as_show_file_dialogs),
        ("main_menu_has_the_file_actions", main_menu_has_the_file_actions),
        ("save_and_open_round_trip", save_and_open_round_trip),
        ("save_action_writes_to_the_open_file", save_action_writes_to_the_open_file),
        ("saving_layers_warns_that_they_are_merged", saving_layers_warns_that_they_are_merged),
        ("failures_are_reported_not_fatal", failures_are_reported_not_fatal),
        ("other_formats_open_without_a_file_to_save_to", other_formats_open_without_a_file_to_save_to),
        ("file_helpers", file_helpers),
        ("color_conversion_round_trips", color_conversion_round_trips),
        ("new_without_changes_replaces_at_once", new_without_changes_replaces_at_once),
        ("new_with_changes_asks_first", new_with_changes_asks_first),
        ("save_from_the_dialog_saves_then_continues", save_from_the_dialog_saves_then_continues),
        ("closing_with_changes_asks_first", closing_with_changes_asks_first),
        ("closing_without_changes_just_closes", closing_without_changes_just_closes),
    ];
    for (name, test) in tests {
        print!("test {name} ... ");
        test();
        settle();
        println!("ok");
    }
    println!("{} UI tests passed", tests.len());
}
