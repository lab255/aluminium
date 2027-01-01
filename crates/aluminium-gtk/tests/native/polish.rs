//! What is drawn on and round a control (`docs/design/POLISH_CONTRACT.md`,
//! "GTK"): focus rings, card shadows, the one frame of a themed field, a
//! number input's buttons, straight separators.
//!
//! The expectations are read off GTK's own rendering (a plain GTK widget of
//! the same class, pixels in a capture) or written out by hand: none calls
//! the function the backend took its number from.

use crate::harness::Case;
use aluminium_core::components::content::{Cell, Table, TableColumn};
use aluminium_core::components::shell::{AlertAction, Dialog, Tab, Tabs};
use aluminium_core::controls::Segmented;
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Mutation, Prop, SurfaceRole};
use aluminium_core::theme::{DesignKit, Theme};
use aluminium_core::{
    show_alert, AlertButton, AlertOptions, Appearance, ButtonRole, ControlSize, Key, Modifiers,
    PointerMask, Popover, Rect, Rgba, SecureInput, TextInput, WidgetId, WidgetKind, WindowId,
};
use aluminium_gtk::{Capture, GtkTestDriver};
use gtk4::prelude::*;
use std::time::Duration;

const MAIN: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(300);

pub const CASES: &[Case] = &[
    (
        "polish_a_cards_whole_shadow_shows_and_takes_no_click",
        a_cards_whole_shadow_shows_and_takes_no_click,
    ),
    (
        "polish_a_card_clips_its_content_to_its_corners",
        a_card_clips_its_content_to_its_corners,
    ),
    (
        "polish_a_themed_field_shows_one_frame",
        a_themed_field_shows_one_frame,
    ),
    (
        "polish_a_number_input_keeps_both_its_buttons",
        a_number_input_keeps_both_its_buttons,
    ),
    (
        "polish_a_ring_is_as_wide_as_the_theme_says_and_follows_the_corners",
        a_ring_is_as_wide_as_the_theme_says_and_follows_the_corners,
    ),
    (
        "polish_a_popovers_ring_follows_its_corners",
        a_popovers_ring_follows_its_corners,
    ),
    (
        "polish_a_lists_ring_is_round_its_one_selected_row",
        a_lists_ring_is_round_its_one_selected_row,
    ),
    (
        "polish_a_cut_row_gives_the_ring_back_to_its_list",
        a_cut_row_gives_the_ring_back_to_its_list,
    ),
    (
        "polish_small_controls_are_24_points_tall",
        small_controls_are_24_points_tall,
    ),
    (
        "polish_a_kit_tables_separators_are_straight",
        a_kit_tables_separators_are_straight,
    ),
    (
        "polish_a_table_reads_the_themes_row_inset",
        a_table_reads_the_themes_row_inset,
    ),
    (
        "polish_a_focused_table_shows_its_lead_row",
        a_focused_table_shows_its_lead_row,
    ),
    (
        "polish_a_dialog_keeps_the_keyboard",
        a_dialog_keeps_the_keyboard,
    ),
    (
        "polish_a_dialogs_panel_hands_the_focus_to_a_new_field",
        a_dialogs_panel_hands_the_focus_to_a_new_field,
    ),
    (
        "polish_return_destroys_nothing_in_an_alert",
        return_destroys_nothing_in_an_alert,
    ),
    (
        "polish_without_a_default_return_waits_for_the_keyboard",
        without_a_default_return_waits_for_the_keyboard,
    ),
    (
        "polish_a_context_menu_says_delete_once",
        a_context_menu_says_delete_once,
    ),
    (
        "polish_a_kit_control_has_one_ring_round_what_it_paints",
        a_kit_control_has_one_ring_round_what_it_paints,
    ),
    (
        "polish_a_ring_outside_its_control_goes_in_only_where_there_is_no_room",
        a_ring_outside_its_control_goes_in_only_where_there_is_no_room,
    ),
    (
        "polish_a_tabs_a_segments_and_a_swatchs_ring_stay_in_their_frames",
        a_tabs_a_segments_and_a_swatchs_ring_stay_in_their_frames,
    ),
    (
        "polish_a_ring_is_cut_with_a_control_scrolled_half_away",
        a_ring_is_cut_with_a_control_scrolled_half_away,
    ),
    (
        "polish_a_ring_in_a_tables_first_row_ends_at_the_header",
        a_ring_in_a_tables_first_row_ends_at_the_header,
    ),
    (
        "polish_a_popover_in_a_scrolled_table_opens_under_its_cell",
        a_popover_in_a_scrolled_table_opens_under_its_cell,
    ),
    (
        "polish_a_field_in_a_modals_table_has_the_keys",
        a_field_in_a_modals_table_has_the_keys,
    ),
    (
        "polish_a_field_in_a_dialogs_table_has_the_keys",
        a_field_in_a_dialogs_table_has_the_keys,
    ),
    (
        "polish_a_cells_button_has_its_shortcut_and_return",
        a_cells_button_has_its_shortcut_and_return,
    ),
    (
        "polish_a_ring_in_a_native_card_stays_in_the_card",
        a_ring_in_a_native_card_stays_in_the_card,
    ),
    (
        "polish_a_ring_in_a_scrolled_table_has_its_cells_room",
        a_ring_in_a_scrolled_table_has_its_cells_room,
    ),
    (
        "polish_round_parts_are_whole_at_every_scale",
        round_parts_are_whole_at_every_scale,
    ),
    (
        "polish_a_ring_costs_no_stylesheet_and_no_search_on_scroll",
        a_ring_costs_no_stylesheet_and_no_search_on_scroll,
    ),
    (
        "polish_a_mounted_number_input_is_measured_again",
        a_mounted_number_input_is_measured_again,
    ),
    (
        "polish_a_popover_over_a_dialog_has_escape_first",
        a_popover_over_a_dialog_has_escape_first,
    ),
    (
        "polish_an_items_key_chooses_it_in_an_open_menu",
        an_items_key_chooses_it_in_an_open_menu,
    ),
    (
        "polish_an_alert_knows_its_buttons_by_id",
        an_alert_knows_its_buttons_by_id,
    ),
    (
        "polish_only_a_key_that_moved_the_focus_frees_return",
        only_a_key_that_moved_the_focus_frees_return,
    ),
];

// ---------------------------------------------------------------------------
// Helpers

fn boot(build: impl Fn() -> View + 'static, appearance: Appearance) -> GtkTestDriver {
    boot_with(Theme::system(), build, appearance)
}

/// With `theme` as the app's.
fn boot_with(
    theme: Theme,
    build: impl Fn() -> View + 'static,
    appearance: Appearance,
) -> GtkTestDriver {
    let app = App::new()
        .theme(theme)
        .window(Window::new("Polish", build).size(420.0, 320.0));
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.simulate_system_appearance(Some(appearance));
    driver.pump(SETTLE);
    driver
}

/// The `n`th widget of `kind`, in document order.
fn nth(driver: &GtkTestDriver, kind: WidgetKind, n: usize) -> WidgetId {
    let kinds: std::collections::HashMap<_, _> = driver.widgets().into_iter().collect();
    let order = driver.document_order(MAIN);
    let mut of_kind = order.into_iter().filter(|id| kinds.get(id) == Some(&kind));
    of_kind.nth(n).unwrap_or_else(|| panic!("no {kind:?} #{n}"))
}

/// `id`'s frame in its window's content.
fn frame(driver: &GtkTestDriver, id: WidgetId) -> Rect {
    let widget = driver.native_widget(id).expect("a widget");
    let root = driver.content_root(MAIN).expect("a content root");
    let b = widget.compute_bounds(&root).expect("bounds");
    Rect::new(b.x(), b.y(), b.width(), b.height())
}

/// A capture, read in points.
struct Shot {
    capture: Capture,
    scale: f32,
}

impl Shot {
    fn of(driver: &GtkTestDriver) -> Self {
        Shot {
            capture: driver.capture(MAIN).expect("a capture"),
            scale: driver.scale(MAIN).expect("a scale"),
        }
    }

    /// The pixel that holds the point `(x, y)`.
    fn at(&self, x: f32, y: f32) -> Rgba {
        self.capture
            .pixel((x * self.scale) as usize, (y * self.scale) as usize)
            .unwrap_or_else(|| panic!("({x}, {y}) is in the capture"))
    }
}

/// How different two colours are: the largest channel's difference.
fn apart(a: Rgba, b: Rgba) -> u8 {
    [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)]
        .into_iter()
        .map(|(a, b)| a.abs_diff(b))
        .max()
        .unwrap_or(0)
}

/// Premultiplied, so clear pixels of any colour are the same.
fn apart_as_painted(a: Rgba, b: Rgba) -> u8 {
    let painted = |c: Rgba| {
        let by = |v: u8| (u16::from(v) * u16::from(c.a) / 255) as u8;
        Rgba::new(by(c.r), by(c.g), by(c.b), c.a)
    };
    apart(painted(a), painted(b))
}

/// A box with `class` at `at` in a `gtk4::Fixed`, rendered by GTK alone:
/// nothing of ours clips it. `size` is the picture's, in pixels, `scale` of
/// them to a point.
fn plain_gtk(class: &str, at: Rect, size: (usize, usize), scale: f32) -> Capture {
    let window = gtk4::Window::new();
    let fixed = gtk4::Fixed::new();
    let child = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    child.add_css_class(class);
    child.set_size_request(at.width as i32, at.height as i32);
    fixed.put(&child, f64::from(at.x), f64::from(at.y));
    window.set_child(Some(&fixed));
    window.set_default_size(
        (size.0 as f32 / scale) as i32,
        (size.1 as f32 / scale) as i32,
    );
    window.present();
    let context = gtk4::glib::MainContext::default();
    let start = std::time::Instant::now();
    while start.elapsed() < SETTLE {
        context.iteration(false);
    }
    let snapshot = gtk4::Snapshot::new();
    snapshot.scale(scale, scale);
    fixed.snapshot_child(&child, &snapshot);
    let node = snapshot.to_node().expect("the card paints");
    let bounds = gtk4::graphene::Rect::new(0.0, 0.0, size.0 as f32, size.1 as f32);
    let renderer = window.renderer().expect("a renderer");
    let texture = renderer.render_texture(&node, Some(&bounds));
    let mut downloader = gtk4::gdk::TextureDownloader::new(&texture);
    downloader.set_format(gtk4::gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = downloader.download_bytes();
    let (width, height) = (texture.width() as usize, texture.height() as usize);
    let mut pixels = Vec::new();
    for row in 0..height {
        pixels.extend_from_slice(&bytes[row * stride..row * stride + width * 4]);
    }
    window.destroy();
    Capture {
        width,
        height,
        pixels,
    }
}

// ---------------------------------------------------------------------------
// G5: a card's shadow

/// A card's shadow is libadwaita's own, all of it (it used to be cut at the
/// card's frame, which left two ticks in the corners), and it is only paint:
/// a press on it is a press beside the card. `native_hidpi` runs this at 2x.
fn a_cards_whole_shadow_shows_and_takes_no_click() {
    if !GtkTestDriver::uses_libadwaita() {
        return;
    }
    for role in [SurfaceRole::Card, SurfaceRole::Group] {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let driver = boot(
                move || {
                    VStack::new()
                        .padding(40.0)
                        .align(Align::Start)
                        .child(
                            // One that takes the pointer: another is no
                            // target anywhere.
                            Surface::new()
                                .role(role)
                                .width(200.0)
                                .height(80.0)
                                .on_pointer_events(PointerMask::PRESS, |_| {}),
                        )
                        .into()
                },
                appearance,
            );
            let id = nth(&driver, WidgetKind::Surface, 0);
            let card = frame(&driver, id);
            assert_eq!(card, Rect::new(40.0, 40.0, 200.0, 80.0));
            let ours = driver.capture(MAIN).expect("a capture");
            let scale = driver.scale(MAIN).expect("a scale");
            let theirs = plain_gtk("card", card, (ours.width, ours.height), scale);
            let px = |points: usize| points * scale as usize;
            let (mut worst, mut outside) = (0, 0);
            for y in 0..px(160) {
                for x in 0..px(280) {
                    let (a, b) = (ours.pixel(x, y).unwrap(), theirs.pixel(x, y).unwrap());
                    worst = worst.max(apart_as_painted(a, b));
                    let inside = (px(40)..px(240)).contains(&x) && (px(40)..px(120)).contains(&y);
                    outside += usize::from(!inside && a.a > 0);
                }
            }
            assert!(
                worst <= 1,
                "{role:?} {appearance:?}: {worst} from GTK's own card"
            );
            // libadwaita's hairline alone is a point all round.
            assert!(
                outside >= px(px(560)),
                "{role:?} {appearance:?}: {outside} outside"
            );
            // Not a pixel more takes the pointer.
            assert_eq!(driver.pick(MAIN, 140.0, 119.5), Some(id));
            for (x, y) in [
                (140.0, 120.5),
                (140.0, 39.5),
                (39.5, 80.0),
                (240.5, 80.0),
                (140.0, 124.0),
            ] {
                assert_ne!(driver.pick(MAIN, x, y), Some(id), "({x}, {y})");
            }
        }
    }
}

/// A child as large as its card does not paint over the card's corners.
fn a_card_clips_its_content_to_its_corners() {
    if !GtkTestDriver::uses_libadwaita() {
        return;
    }
    let red = Rgba::rgb(255, 0, 0);
    let driver = boot(
        move || {
            VStack::new()
                .padding(40.0)
                .align(Align::Start)
                .child(
                    Surface::new()
                        .role(SurfaceRole::Card)
                        .width(200.0)
                        .height(80.0)
                        .align(Align::Stretch)
                        .child(Surface::new().background(red).grow()),
                )
                .into()
        },
        Appearance::Light,
    );
    let shot = Shot::of(&driver);
    let middle = shot.at(140.5, 80.5);
    assert_eq!(middle, red, "the child fills the card");
    for (x, y) in [(41.0, 41.0), (238.5, 41.0), (238.5, 118.5), (41.0, 118.5)] {
        let c = shot.at(x, y);
        assert!(apart(c, red) > 100, "({x}, {y}) is {c:?}, over the corner");
    }
}

// ---------------------------------------------------------------------------
// G4: a themed field

/// The kit draws a themed field's frame and fill, so the entry inside draws
/// neither, focused or not: along the field, between its border and its
/// text, there is the field's own fill.
fn a_themed_field_shows_one_frame() {
    type Build = fn() -> View;
    let fields: [(&str, Build); 3] = [
        ("text", || TextInput::new().width(200.0).into()),
        ("secure", || SecureInput::new().width(200.0).into()),
        ("number", || {
            NumberInput::new(0.0, 100.0).width(200.0).into()
        }),
    ];
    for (name, field) in fields {
        for (kit, theme) in [
            ("paper", DesignKit::paper().build()),
            ("sorbet", DesignKit::sorbet().build()),
        ] {
            for appearance in [Appearance::Light, Appearance::Dark] {
                let theme = theme.clone();
                let mut driver = boot(
                    move || {
                        ThemeScope::new(
                            theme.clone(),
                            VStack::new()
                                .padding(40.0)
                                .align(Align::Start)
                                .child(field()),
                        )
                        .into()
                    },
                    appearance,
                );
                for focused in [false, true] {
                    if focused {
                        driver.tab(MAIN, true);
                        driver.pump(SETTLE);
                        assert!(driver.focused().is_some(), "{name}: focused by Tab");
                    }
                    let id = nth(&driver, WidgetKind::Surface, 0);
                    let at = frame(&driver, id);
                    let shot = Shot::of(&driver);
                    // The columns inside a border of 3 and before the text,
                    // on every row but those of the corners.
                    let radius = driver.surface_paint(id).expect("a surface").radii[0]
                        .min(at.height / 2.0)
                        .max(4.0);
                    let fill = driver.surface_paint(id).and_then(|p| p.background);
                    let fill = fill.expect("the field's fill");
                    // The field's own empty part: nothing but its fill, from
                    // its border to where the text and any buttons start.
                    let (x0, x1) = (at.x + radius.min(8.0), at.x + 12.0);
                    let mut y = at.y + 4.0;
                    while y < at.y + at.height - 4.0 {
                        // Inside the corner's curve.
                        let dy = (y - at.y).min(at.y + at.height - y);
                        let clear = dy >= radius || x0 - at.x >= radius;
                        let mut x = x0;
                        while clear && x < x1 {
                            let c = shot.at(x, y);
                            assert!(
                                apart(c, fill) <= 2,
                                "{name} {kit} {appearance:?} focused {focused}: \
                                 ({x}, {y}) in {at:?} is {c:?}, the field {fill:?}"
                            );
                            x += 1.0;
                        }
                        y += 1.0;
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// G3: a number input's buttons

/// However narrow the app asks for it, a number input keeps its value and
/// both its buttons, which are inside its frame.
fn a_number_input_keeps_both_its_buttons() {
    let sizes = [ControlSize::Small, ControlSize::Regular, ControlSize::Large];
    for (size, max) in sizes
        .into_iter()
        .flat_map(|size| [(size, 23.0), (size, 1_000_000.0)])
    {
        let driver = boot(
            move || {
                VStack::new()
                    .padding(20.0)
                    .align(Align::Start)
                    .control_size(size)
                    .child(NumberInput::new(0.0, max).width(72.0))
                    .into()
            },
            Appearance::Light,
        );
        let id = nth(&driver, WidgetKind::NumberInput, 0);
        let spin = driver.native_widget(id).expect("a spin button");
        let width = driver.frame(id).expect("a frame").width;
        // GTK's own answer, on the mounted button.
        let (least, _, _, _) = spin.measure(gtk4::Orientation::Horizontal, -1);
        println!("polish {size:?} number input to {max}: {width} wide, GTK needs {least}");
        assert!(
            width >= least as f32,
            "{size:?}: {width} wide, GTK needs {least}"
        );
        let mut buttons = 0;
        let mut child = spin.first_child();
        while let Some(part) = child {
            child = part.next_sibling();
            if part.is::<gtk4::Button>() {
                let b = part.compute_bounds(&spin).expect("bounds");
                assert!(b.width() >= 16.0, "{size:?}: a button {} wide", b.width());
                assert!(
                    b.x() + b.width() <= width + 0.5,
                    "{size:?}: a button to {} in {width}",
                    b.x() + b.width()
                );
                buttons += 1;
            }
        }
        assert_eq!(buttons, 2, "{size:?}");
    }
}

// ---------------------------------------------------------------------------
// G1, G2: focus rings

/// How deep the ring goes in from the middle of `at`'s top edge, in points:
/// the rows whose colour is not the one well inside.
fn ring_depth(shot: &Shot, at: Rect) -> f32 {
    let x = at.x + at.width / 2.0;
    let inside = shot.at(x, at.y + at.height / 2.0);
    let step = 1.0 / shot.scale;
    let mut depth = 0.0;
    while apart(shot.at(x, at.y + depth + step / 2.0), inside) > 12 {
        depth += step;
        assert!(depth < at.height / 2.0, "the ring fills {at:?}");
    }
    depth
}

/// A surface focused by Tab has the theme's ring, inside its edge, with its
/// own corners: not a square over a rounded surface.
fn a_ring_is_as_wide_as_the_theme_says_and_follows_the_corners() {
    let grey = Rgba::rgb(200, 200, 200);
    for (what, width, radius) in [
        ("the preset", 2.0, 0.0),
        ("the preset", 2.0, 16.0),
        ("the preset, a capsule", 2.0, 999.0),
        ("a ring of 5", 5.0, 16.0),
    ] {
        let mut theme = Theme::system();
        theme.metrics.focus_ring_width = width;
        let mut driver = boot_with(
            theme,
            move || {
                VStack::new()
                    .padding(40.0)
                    .align(Align::Start)
                    .child(
                        Surface::new()
                            .background(grey)
                            .corner_radius(radius)
                            .width(120.0)
                            .height(40.0)
                            .on_click(|| {})
                            .focusable(true),
                    )
                    .into()
            },
            Appearance::Light,
        );
        let id = nth(&driver, WidgetKind::Surface, 0);
        let at = frame(&driver, id);
        let before = Shot::of(&driver);
        assert_eq!(ring_depth(&before, at), 0.0, "{what}: unfocused");
        driver.tab(MAIN, true);
        driver.pump(SETTLE);
        assert_eq!(driver.focused(), Some(id), "{what}: focused by Tab");
        let shot = Shot::of(&driver);
        let depth = ring_depth(&shot, at);
        assert_eq!(depth, width, "{what}: the ring's width");
        // The corner: nothing of the ring outside the surface's curve, and
        // the ring on the curve's own middle, all of its width.
        let r = f32::min(radius, 20.0);
        if r > 0.0 {
            let corner = shot.at(at.x + 0.5, at.y + 0.5);
            assert_eq!(corner.a, 0, "{what}: {corner:?} in the corner");
            let on_arc = |d: f32| {
                let k = r - (r - d) * std::f32::consts::FRAC_1_SQRT_2;
                shot.at(at.x + k, at.y + k)
            };
            let ring = on_arc(width / 2.0);
            assert!(
                apart(ring, grey) > 12,
                "{what}: no ring on the curve, {ring:?}"
            );
            let within = on_arc(width + 1.5);
            assert!(
                apart(within, grey) <= 12,
                "{what}: {within:?} inside the ring's curve"
            );
        }
    }
}

/// The corners of a popover-role surface are the stylesheet's, and differ
/// between libadwaita's versions: nothing of it shows outside its ring.
fn a_popovers_ring_follows_its_corners() {
    if !GtkTestDriver::uses_libadwaita() {
        return;
    }
    let mut driver = boot_with(
        Theme::system(),
        || {
            let popover = Surface::new()
                .role(SurfaceRole::Popover)
                .width(120.0)
                .height(60.0)
                .on_click(|| {})
                .focusable(true);
            VStack::new()
                .padding(40.0)
                .align(Align::Start)
                .child(popover)
                .into()
        },
        Appearance::Light,
    );
    let id = nth(&driver, WidgetKind::Surface, 0);
    let at = frame(&driver, id);
    driver.tab(MAIN, true);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(id), "focused by Tab");
    let shot = Shot::of(&driver);
    let inside = shot.at(at.x + at.width / 2.0, at.y + at.height / 2.0);
    let corner: Vec<_> = (0..10)
        .map(|i| shot.at(at.x + i as f32 + 0.5, at.y + i as f32 + 0.5))
        .collect();
    let first = corner.iter().find(|pixel| pixel.a > 200);
    let first = first.expect("the popover's corner");
    // Not by how much of the pixel it covers.
    let first = Rgba::rgb(first.r, first.g, first.b);
    assert!(
        apart(first, inside) > 12,
        "the popover shows outside its ring: {corner:?}"
    );
}

/// A list takes the focus as one control. Its ring is round the selected
/// row while that is the only one and all of it shows, else round the list.
fn a_lists_ring_is_round_its_one_selected_row() {
    let mut driver = boot(
        || {
            VStack::new()
                .padding(20.0)
                .align(Align::Stretch)
                .child(
                    List::new(
                        || (0..3u32).collect::<Vec<_>>(),
                        |i: &u32| *i,
                        |i: &u32| ListRow::new(format!("Row {i}")),
                    )
                    .label("Rows")
                    .selection(signal(None::<u32>)),
                )
                .into()
        },
        Appearance::Light,
    );
    driver.tab(MAIN, true);
    driver.pump(SETTLE);
    let list = driver.focused().expect("the list has the focus");
    let role = |d: &GtkTestDriver, id| d.snapshot(id).and_then(|s| s.a11y_role);
    assert_eq!(role(&driver, list), Some("List".to_string()));
    let rows: Vec<WidgetId> = driver
        .document_order(MAIN)
        .into_iter()
        .filter(|id| role(&driver, *id) == Some("ListItem".to_string()))
        .collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        driver.focus_ring(),
        Some(list),
        "nothing selected: the ring is the list's"
    );
    let bare = Shot::of(&driver);
    driver.key_press(MAIN, Key::ArrowDown, Modifiers::NONE);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(list), "the list keeps the focus");
    assert_eq!(driver.focus_ring(), Some(rows[0]), "round the selected row");
    // On screen: gone from the list's edge, on the row's.
    let shot = Shot::of(&driver);
    let edge = frame(&driver, list);
    let (x, y) = (edge.x + 0.5, edge.y + edge.height / 2.0);
    assert!(
        apart(bare.at(x, y), shot.at(x, y)) > 12,
        "the list's ring is gone"
    );
    let row = frame(&driver, rows[0]);
    let (edge, middle) = (
        shot.at(row.x + row.width - 0.5, row.y + row.height / 2.0),
        shot.at(row.x + row.width - 6.0, row.y + row.height / 2.0),
    );
    assert!(apart(edge, middle) > 12, "a ring on the row: {edge:?}");
    driver.key_press(MAIN, Key::ArrowDown, Modifiers::NONE);
    driver.pump(SETTLE);
    assert_eq!(driver.focus_ring(), Some(rows[1]), "it follows the lead");
}

/// A row that a scroll view cuts would show half a ring: the list's own
/// then says where the keyboard is, until the row is back.
fn a_cut_row_gives_the_ring_back_to_its_list() {
    let mut driver = boot(
        || {
            VStack::new()
                .padding(20.0)
                .align(Align::Stretch)
                .child(
                    Scroll::new(
                        List::new(
                            || (0..20u32).collect::<Vec<_>>(),
                            |i: &u32| *i,
                            |i: &u32| ListRow::new(format!("Row {i}")),
                        )
                        .label("Rows")
                        .selection(signal(None::<u32>)),
                    )
                    .height(100.0),
                )
                .into()
        },
        Appearance::Light,
    );
    driver.tab(MAIN, true);
    driver.pump(SETTLE);
    let list = driver.focused().expect("the list has the focus");
    driver.key_press(MAIN, Key::ArrowDown, Modifiers::NONE);
    driver.pump(SETTLE);
    let row = driver.focus_ring().expect("a ring");
    assert_ne!(row, list, "round the selected row");
    let at = frame(&driver, row);
    let over = (at.x + 30.0, at.y + 40.0);
    driver.wheel(MAIN, over, false, 3).expect("wheel");
    driver.pump(SETTLE);
    assert!(frame(&driver, row).y < at.y, "the row went up");
    assert_eq!(driver.focus_ring(), Some(list), "the row is cut");
    driver.wheel(MAIN, over, true, 10).expect("wheel");
    driver.pump(SETTLE);
    assert_eq!(driver.focus_ring(), Some(row), "the row is back");
}

// ---------------------------------------------------------------------------
// G12: small controls

/// GNOME's small controls are 24 points tall, buttons and drop-downs as
/// fields are, and the text has room above and below.
fn small_controls_are_24_points_tall() {
    let driver = boot(
        || {
            VStack::new()
                .padding(20.0)
                .gap(8.0)
                .align(Align::Start)
                .control_size(ControlSize::Small)
                .child(Button::new("Small"))
                .child(Select::new(vec!["Small".to_string()]))
                .child(
                    ColorPicker::new(signal(Rgba::rgb(10, 90, 200)))
                        .control_size(ControlSize::Small),
                )
                .child(TextInput::new())
                .child(NumberInput::new(0.0, 23.0))
                .into()
        },
        Appearance::Light,
    );
    for kind in [
        WidgetKind::Button,
        WidgetKind::Select,
        WidgetKind::ColorWell,
        WidgetKind::TextInput,
        WidgetKind::NumberInput,
    ] {
        let id = nth(&driver, kind, 0);
        assert_eq!(driver.frame(id).expect("a frame").height, 24.0, "{kind:?}");
        let least = driver.minimum_size(id).expect("a minimum").height;
        assert!(least <= 24.0, "{kind:?}: GTK needs {least}");
    }
}

// ---------------------------------------------------------------------------
// Tables

fn people() -> View {
    VStack::new()
        .padding(20.0)
        .align(Align::Stretch)
        .grow()
        .child(
            Table::new(|| (0..6u32).collect::<Vec<_>>(), |i: &u32| *i)
                .label("People")
                .column(TableColumn::new("name", "Name", |i: &u32| {
                    Cell::text(format!("Person {i}"))
                }))
                .multi_selection(signal(Vec::<u32>::new())),
        )
        .into()
}

fn table_row(driver: &GtkTestDriver, index: usize) -> (gtk4::Widget, Rect) {
    let id = nth(driver, WidgetKind::Table, 0);
    let view = driver.table_view(id).expect("a view");
    let list = std::iter::successors(view.first_child(), |w| w.next_sibling())
        .find(|w| w.css_name() == "listview")
        .unwrap_or(view);
    let row = std::iter::successors(list.first_child(), |w| w.next_sibling())
        .filter(|w| w.css_name() == "row" && w.is_mapped())
        .nth(index)
        .expect("a row");
    let root = driver.content_root(MAIN).expect("a content root");
    let b = row.compute_bounds(&root).expect("bounds");
    (row, Rect::new(b.x(), b.y(), b.width(), b.height()))
}

/// G7. A kit's rows are rounded, but the line between two is straight: it
/// starts and ends clear of the corners, and only on the row's last pixels.
fn a_kit_tables_separators_are_straight() {
    let mut lined = 0;
    for kit in [
        DesignKit::aluminium(),
        DesignKit::graphite(),
        DesignKit::sorbet(),
        DesignKit::paper(),
    ] {
        let theme = kit.build();
        let name = theme.name.clone();
        let driver = boot_with(theme, people, Appearance::Light);
        let shot = Shot::of(&driver);
        let (_, at) = table_row(&driver, 1);
        let bottom = at.y + at.height - 0.5;
        let x = at.x + at.width / 2.0;
        let fill = shot.at(x, at.y + 6.0);
        if apart(shot.at(x, bottom), fill) <= 2 {
            println!("polish {name}: no line");
            continue;
        }
        lined += 1;
        // Above the last pixel, the row's lower corners are its upper ones:
        // no line follows them up.
        for up in 1..10 {
            for end in 0..12 {
                for x in [at.x + end as f32 + 0.5, at.x + at.width - end as f32 - 0.5] {
                    let (low, high) = (
                        shot.at(x, bottom - up as f32),
                        shot.at(x, at.y + up as f32 + 0.5),
                    );
                    assert!(
                        apart(low, high) <= 2,
                        "{name}: the line curls up to {up} above the edge at {x} in {at:?}: \
                         {low:?}, not {high:?}"
                    );
                }
            }
        }
    }
    assert!(lined > 0, "a kit draws lines");
}

/// A theme that pads its list rows pads its tables' cells and header alike.
fn a_table_reads_the_themes_row_inset() {
    for (inset, theme) in [(None, Theme::system()), (Some(20.0), Theme::system())] {
        let mut theme = theme;
        if let Some(inset) = inset {
            let rest = theme.components.list_row.rest;
            theme.components.list_row.rest = rest.padding((inset, 4.0));
        }
        let want = inset.unwrap_or(6.0);
        let driver = boot_with(theme, people, Appearance::Light);
        let id = nth(&driver, WidgetKind::Table, 0);
        let (_, row) = table_row(&driver, 0);
        let columns = driver.table_text_columns(id).expect("columns");
        let table = frame(&driver, id);
        let (title, _) = columns[0].header.expect("a header title");
        let (_, cell, _) = columns[0].cells[0];
        for (what, x) in [("the header's title", title), ("a cell's text", cell)] {
            let inside = x - (row.x - table.x);
            assert!(
                (inside - want).abs() <= 1.0,
                "{what} is {inside} in, wanted {want}"
            );
        }
    }
}

/// G6. After a real Home and arrows, the row the keyboard is on shows a ring,
/// apart from the selection: in a table with several rows selected the two
/// are not the same row.
fn a_focused_table_shows_its_lead_row() {
    for (name, theme) in [
        ("the preset", Theme::system()),
        ("sorbet", DesignKit::sorbet().build()),
    ] {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let mut driver = boot_with(theme.clone(), people, appearance);
            driver.tab(MAIN, true);
            driver.pump(SETTLE);
            driver.key_press(MAIN, Key::Home, Modifiers::NONE);
            driver.pump(SETTLE);
            driver.key_press(MAIN, Key::ArrowDown, Modifiers::SHIFT);
            driver.pump(SETTLE);
            let shot = Shot::of(&driver);
            let edge = |index: usize| {
                let (_, at) = table_row(&driver, index);
                let x = at.x + at.width / 2.0;
                (0..4)
                    .map(|d| shot.at(x, at.y + d as f32 + 0.5))
                    .map(|c| apart(c, shot.at(x, at.y + 6.5)))
                    .max()
                    .unwrap_or(0)
            };
            // Rows 0 and 1 are selected, 1 is the lead.
            let (selected, lead) = (edge(0), edge(1));
            println!("polish {name} {appearance:?}: selected {selected}, lead {lead}");
            assert!(
                lead > 12,
                "{name} {appearance:?}: no ring on the lead row ({lead})"
            );
            assert!(
                lead > selected,
                "{name} {appearance:?}: the ring is on the lead only"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// G19: context menus

/// "Delete" on the Delete key is written once, not as "Delete Delete".
/// Other shortcuts are shown, and the key still works.
fn a_context_menu_says_delete_once() {
    let deleted = signal(0);
    let mut driver = boot(
        move || {
            VStack::new()
                .padding(40.0)
                .child(
                    Surface::new()
                        .width(100.0)
                        .height(60.0)
                        .focusable(true)
                        .context_menu(move || {
                            Menu::new("")
                                .item(
                                    MenuItem::new("Rename", || {})
                                        .shortcut(Shortcut::new(Key::F(2), Modifiers::NONE)),
                                )
                                .item(
                                    MenuItem::new("Delete", move || deleted.update(|n| *n += 1))
                                        .shortcut(Shortcut::new(Key::Delete, Modifiers::NONE)),
                                )
                        }),
                )
                .into()
        },
        Appearance::Light,
    );
    let id = nth(&driver, WidgetKind::Surface, 0);
    driver.secondary_click(id).unwrap();
    driver.pump(SETTLE);
    let popover: gtk4::Widget = driver.context_menu_popover().expect("a menu").upcast();
    let mut texts = Vec::new();
    let mut stack = vec![popover];
    while let Some(widget) = stack.pop() {
        if let Some(label) = widget
            .downcast_ref::<gtk4::Label>()
            .filter(|l| l.is_mapped())
        {
            texts.push(label.text().to_string());
        }
        stack.extend(std::iter::successors(widget.first_child(), |w| {
            w.next_sibling()
        }));
    }
    texts.sort();
    assert_eq!(texts, ["Delete", "F2", "Rename"]);
    driver.choose_context_menu_item(&["Delete"]).unwrap();
    driver.pump(SETTLE);
    assert_eq!(deleted.get(), 1);
}

// ---------------------------------------------------------------------------
// Dialogs, with real keys

/// A window with a button on each side of one that opens `dialog`, pressed.
fn with_dialog(dialog: impl Fn() -> Dialog + Clone + 'static) -> GtkTestDriver {
    let mut driver = boot(
        move || {
            let dialog = dialog.clone();
            VStack::new()
                .child(Button::new("Before"))
                .child(Button::new("Open").on_click(move || drop(dialog().show())))
                .child(Button::new("After"))
                .into()
        },
        Appearance::Light,
    );
    driver.tab(MAIN, true);
    driver.tab(MAIN, true);
    driver.pump(SETTLE);
    assert_eq!(on(&driver), "Open");
    driver.key_press(MAIN, Key::Space, Modifiers::NONE);
    driver.pump(SETTLE);
    driver
}

/// What the focus is on: a button's title, or the widget's kind.
fn on(driver: &GtkTestDriver) -> String {
    let Some(id) = driver.focused() else {
        return "nothing".into();
    };
    let kinds: std::collections::HashMap<_, _> = driver.widgets().into_iter().collect();
    let kind = kinds[&id];
    match driver.snapshot(id).and_then(|s| s.text) {
        Some(text) if kind == WidgetKind::Button => text,
        _ => format!("{kind:?}"),
    }
}

/// Tab goes round the dialog's own controls and never to the window's
/// behind it. Return on a destructive button does nothing, Space presses
/// it, and the focus goes back to what opened the dialog.
fn a_dialog_keeps_the_keyboard() {
    let chosen = signal(Vec::<Option<usize>>::new());
    let mut driver = with_dialog(move || {
        Dialog::new("Clear", TextInput::new)
            .action(AlertAction::cancel())
            .action(AlertAction::destructive("Clear"))
            .on_action(move |i| chosen.update(|c| c.push(i)))
    });
    assert_eq!(on(&driver), "TextInput", "the first control of the content");
    for forward in [true, false] {
        let mut round = Vec::new();
        for _ in 0..6 {
            driver.tab(MAIN, forward);
            driver.pump(SETTLE);
            round.push(on(&driver));
        }
        let mut stops = round[..3].to_vec();
        stops.sort();
        assert_eq!(stops, ["Cancel", "Clear", "TextInput"], "{round:?}");
        assert_eq!(round[..3], round[3..], "round and round");
    }
    while on(&driver) != "Clear" {
        driver.tab(MAIN, true);
        driver.pump(SETTLE);
    }
    driver.key_press(MAIN, Key::Enter, Modifiers::NONE);
    driver.pump(SETTLE);
    assert_eq!(chosen.get(), [], "Return destroys nothing");
    assert_eq!(on(&driver), "Clear", "the dialog is still there");
    driver.key_press(MAIN, Key::Space, Modifiers::NONE);
    driver.pump(SETTLE);
    assert_eq!(chosen.get(), [Some(1)], "Space presses it");
    assert_eq!(on(&driver), "Open", "back to what opened it");
}

/// With nothing to operate the panel itself has the focus, and gives it up,
/// no longer focusable, in the batch that brings a field.
fn a_dialogs_panel_hands_the_focus_to_a_new_field() {
    let ready = signal(false);
    let mut driver = with_dialog(move || {
        Dialog::new("Wait", move || {
            Dyn::new(move || -> View {
                match ready.get() {
                    true => TextInput::new().into(),
                    false => Text::new("Loading").into(),
                }
            })
        })
    });
    assert_eq!(on(&driver), "Surface", "the panel");
    let panel = driver.focused().expect("the panel");
    ready.set(true);
    driver.flush();
    driver.pump(SETTLE);
    assert_eq!(on(&driver), "TextInput");
    let native = driver
        .native_widget(panel)
        .expect("the panel is still there");
    assert!(!native.is_focusable(), "the panel is no longer a stop");
    driver.tab(MAIN, true);
    driver.pump(SETTLE);
    assert_eq!(on(&driver), "TextInput", "the only stop");
}

/// The platform's own alert, in its window and, too big for that, in one of
/// its own: Return on a focused destructive button does nothing, and does
/// not choose the default either; Space presses the button.
fn return_destroys_nothing_in_an_alert() {
    for size in [(500.0, 420.0), (200.0, 80.0)] {
        let answers = signal(Vec::<Option<usize>>::new());
        let app = App::new().window(
            Window::new("Alerts", move || {
                Button::new("Ask")
                    .on_click(move || {
                        let options = AlertOptions::new("Delete?")
                            .button(AlertButton::new("Keep").role(ButtonRole::Default))
                            .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                            .button(AlertButton::new("Cancel").role(ButtonRole::Cancel));
                        show_alert(options, move |i| answers.update(|a| a.push(i)));
                    })
                    .into()
            })
            .size(size.0, size.1),
        );
        let mut driver = GtkTestDriver::new(app).expect("GTK driver");
        driver.pump(SETTLE);
        let ask = nth(&driver, WidgetKind::Button, 0);
        driver.perform(ask, NativeAction::Click);
        driver.pump(SETTLE);
        let id = driver.alerts()[0].0;
        let dialog = driver.alert_widget(id).expect("the alert");
        let on_delete = || {
            let focus = dialog.root().and_then(|root| root.focus());
            let button = focus.and_then(|w| w.downcast::<gtk4::Button>().ok());
            button.and_then(|b| b.label()).as_deref() == Some("Delete")
        };
        for _ in 0..4 {
            if !on_delete() {
                driver.press_alert_key(id, Key::Tab).expect("Tab");
                driver.pump(SETTLE);
            }
        }
        assert!(on_delete(), "{size:?}: Tab reaches Delete");
        driver.press_alert_key(id, Key::Enter).expect("Return");
        driver.pump(SETTLE);
        assert_eq!(answers.get(), [], "{size:?}: Return destroys nothing");
        assert_eq!(driver.alerts().len(), 1, "{size:?}: still there");
        driver.press_alert_key(id, Key::Space).expect("Space");
        driver.pump(SETTLE);
        assert_eq!(answers.get(), [Some(1)], "{size:?}: Space presses it");
    }
}

/// An alert with no Default button opens with nothing chosen: Return does
/// nothing. Once Tab has moved the focus to a button, that button takes it,
/// unless it is destructive.
fn without_a_default_return_waits_for_the_keyboard() {
    for size in [(500.0, 420.0), (200.0, 80.0)] {
        for (target, answer) in [("Keep", Some(0)), ("Delete", None), ("Cancel", Some(2))] {
            let case = format!("{size:?} {target}");
            let answers = signal(Vec::<Option<usize>>::new());
            let app = App::new().window(
                Window::new("Alerts", move || {
                    Button::new("Ask")
                        .on_click(move || {
                            let options = AlertOptions::new("Delete?")
                                .button(AlertButton::new("Keep"))
                                .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                                .button(AlertButton::new("Cancel").role(ButtonRole::Cancel));
                            show_alert(options, move |i| answers.update(|a| a.push(i)));
                        })
                        .into()
                })
                .size(size.0, size.1),
            );
            let mut driver = GtkTestDriver::new(app).expect("GTK driver");
            driver.pump(SETTLE);
            let ask = nth(&driver, WidgetKind::Button, 0);
            driver.perform(ask, NativeAction::Click);
            driver.pump(SETTLE);
            let id = driver.alerts()[0].0;
            let dialog = driver.alert_widget(id).expect("the alert");
            let focused = || {
                let focus = dialog.root().and_then(|root| root.focus());
                let button = focus.and_then(|w| w.downcast::<gtk4::Button>().ok());
                button.and_then(|b| b.label()).map(String::from)
            };
            driver.press_alert_key(id, Key::Enter).expect("Return");
            driver.pump(SETTLE);
            assert_eq!(answers.get(), [], "{case}: nothing is chosen at opening");
            // At least one Tab, so a target that has the focus already is
            // reached by going round.
            for _ in 0..6 {
                driver.press_alert_key(id, Key::Tab).expect("Tab");
                driver.pump(SETTLE);
                if focused().as_deref() == Some(target) {
                    break;
                }
            }
            assert_eq!(focused().as_deref(), Some(target), "{case}: Tab");
            driver.press_alert_key(id, Key::Enter).expect("Return");
            driver.pump(SETTLE);
            let expected: Vec<_> = answer.map(Some).into_iter().collect();
            assert_eq!(answers.get(), expected, "{case}: Return");
        }
    }
}

// ---------------------------------------------------------------------------
// Review round 1: on real kit controls, with real keys

/// The runs of pixels along `line` that differ between two shots, each its
/// start and end in points from the line's start.
fn changed_runs(
    before: &Shot,
    after: &Shot,
    line: impl Fn(f32) -> (f32, f32),
    to: f32,
) -> Vec<(f32, f32)> {
    let step = 1.0 / after.scale;
    let mut runs: Vec<(f32, f32)> = Vec::new();
    let mut at = 0.0;
    while at < to {
        let (x, y) = line(at + step / 2.0);
        if apart(before.at(x, y), after.at(x, y)) > 12 {
            match runs.last_mut().filter(|run| run.1 == at) {
                Some(run) => run.1 = at + step,
                None => runs.push((at, at + step)),
            }
        }
        at += step;
    }
    runs
}

/// The core draws a kit's control no ring of its own beside GTK's: one ring,
/// as wide as the theme says, its keyline included, and round what the
/// control paints, not a stretched check box's empty width.
fn a_kit_control_has_one_ring_round_what_it_paints() {
    for (name, kit, width, depth) in [
        ("paper", DesignKit::paper(), 2.0, 2.0),
        ("sorbet", DesignKit::sorbet(), 3.0, 3.0),
        ("fluent", DesignKit::fluent(), 2.0, 3.0),
    ] {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let case = format!("{name} {appearance:?}");
            let mut driver = boot_with(
                kit.clone().build(),
                || {
                    VStack::new()
                        .padding(30.0)
                        .align(Align::Stretch)
                        .child(Checkbox::new("Task").width(360.0))
                        .child(Button::new("A button"))
                        .into()
                },
                appearance,
            );
            let role = |d: &GtkTestDriver, id| d.snapshot(id).and_then(|s| s.a11y_role);
            // Of a check box: across its middle, two sides and nothing else.
            let before = Shot::of(&driver);
            driver.tab(MAIN, true);
            driver.pump(SETTLE);
            let check = driver.focused().expect("the check box");
            assert_eq!(role(&driver, check), Some("Checkbox".to_string()));
            let at = frame(&driver, check);
            assert_eq!(at.width, 360.0, "{case}: stretched");
            let shot = Shot::of(&driver);
            let middle = at.y + at.height / 2.0;
            let runs = changed_runs(&before, &shot, |d| (at.x - 10.0 + d, middle), at.width);
            assert_eq!(runs.len(), 2, "{case}: one ring, {runs:?}");
            // Two points of air, then the ring.
            let start = runs[0].0 - 10.0;
            assert!((start + 2.0 + width).abs() < 0.5, "{case}: {start}");
            for run in &runs {
                let wide = run.1 - run.0;
                assert!(
                    (width..=depth).contains(&wide),
                    "{case}: {wide} wide, {runs:?}"
                );
            }
            assert!(runs[1].1 < 130.0, "{case}: ends after its label, {runs:?}");
            // Of a button: down from its top edge, the ring and its keyline.
            driver.tab(MAIN, true);
            driver.pump(SETTLE);
            let button = driver.focused().expect("the button");
            assert_eq!(role(&driver, button), Some("Button".to_string()));
            let at = frame(&driver, button);
            let shot = Shot::of(&driver);
            let x = at.x + 20.0;
            let runs = changed_runs(&before, &shot, |d| (x, at.y + d), at.height / 2.0);
            assert_eq!(runs.len(), 1, "{case}: one ring, {runs:?}");
            assert_eq!(runs[0].0, 0.0, "{case}: from the edge");
            assert!(
                (width..=depth).contains(&runs[0].1),
                "{case}: {runs:?} deep"
            );
            let fill = shot.at(x, at.y + depth + 1.5);
            let ring = shot.at(x, at.y + width / 2.0);
            assert!(apart(ring, fill) > 40, "{case}: {ring:?} on {fill:?}");
            if depth > width {
                let keyline = shot.at(x, at.y + width + 0.5);
                assert!(
                    apart(keyline, ring) > 40,
                    "{case}: the keyline {keyline:?} beside {ring:?}"
                );
            }
        }
    }
}

/// Where the ring of the check box at `at` starts, out from each side of its
/// frame (inwards is negative): its left, its top and its bottom; `None` for
/// a side that shows none.
fn ring_sides(before: &Shot, after: &Shot, at: Rect) -> [Option<f32>; 3] {
    // Down through the box, clear of the ring's own sides, and across it.
    let (x, y) = (at.x + 12.0, at.y + at.height / 2.0);
    let half = at.height / 2.0;
    let far = |line: &dyn Fn(f32) -> (f32, f32), from: f32| {
        // From `far` outside to the middle: the first pixel is the edge.
        let runs = changed_runs(before, after, line, from);
        runs.first().map(|run| from - run.0)
    };
    let out = 8.0;
    [
        far(&|d| (at.x - out + d, y), out + 6.0).map(|d| d - 6.0),
        far(&|d| (x, at.y - out + d), out + half).map(|d| d - half),
        far(&|d| (x, at.y + at.height + out - d), out + half).map(|d| d - half),
    ]
}

/// The ring of a check box is outside it, over what is beside it, and a side
/// for which a clip leaves no room is on the box's edge instead. A surface
/// that shows nothing is no such clip.
fn a_ring_outside_its_control_goes_in_only_where_there_is_no_room() {
    for (name, kit, out) in [
        ("paper", DesignKit::paper(), 4.0),
        ("sorbet", DesignKit::sorbet(), 5.0),
        ("fluent", DesignKit::fluent(), 4.0),
    ] {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let check = |label: &str| Checkbox::new(label.to_string());
            let mut driver = boot_with(
                kit.clone().build(),
                move || {
                    let line = Rgba::rgb(150, 150, 150);
                    VStack::new()
                        .padding(16.0)
                        .gap(12.0)
                        .align(Align::Stretch)
                        .child(check("In the open"))
                        .child(
                            Scroll::new(check("In a scroll view"))
                                .height(40.0)
                                .min_height(40.0),
                        )
                        .child(
                            Surface::new()
                                .border_width(1.0)
                                .border_color(line)
                                .child(check("In a card")),
                        )
                        .child(Surface::new().child(check("In a plain surface")))
                        .child(
                            Column::new()
                                .child(check("With a neighbour"))
                                .child(Surface::new().background(line).height(20.0)),
                        )
                        .into()
                },
                appearance,
            );
            let before = Shot::of(&driver);
            let all = [Some(out); 3];
            for (place, sides) in [
                ("in the open", all),
                ("in a scroll view", [Some(0.0), Some(0.0), Some(out)]),
                // (On its edge, of which the card's border hides a point.)
                ("in a card", [Some(-1.0); 3]),
                ("in a surface that shows nothing", all),
                ("over a neighbour", all),
            ] {
                driver.tab(MAIN, true);
                driver.pump(SETTLE);
                let check = driver.focused().expect("a check box");
                let shot = Shot::of(&driver);
                let got = ring_sides(&before, &shot, frame(&driver, check));
                let near = |(a, b): (&Option<f32>, &Option<f32>)| match (a, b) {
                    (Some(a), Some(b)) => (a - b).abs() < 0.75,
                    (a, b) => a == b,
                };
                assert!(
                    got.iter().zip(&sides).all(near),
                    "{name} {appearance:?} {place}: {got:?}, not {sides:?}"
                );
            }
            // It is no part of the control, nor of what paints it.
            let last = driver.focused().expect("a check box");
            let at = frame(&driver, last);
            let root = driver.content_root(MAIN).expect("a content root");
            let hit = root.pick(
                f64::from(at.x + 12.0),
                f64::from(at.y + at.height + 3.0),
                gtk4::PickFlags::DEFAULT,
            );
            let control = driver.native_widget(last).expect("its widget");
            assert!(
                hit.is_none_or(|w| w != control && !w.is_ancestor(&control)),
                "{name}: the ring takes the pointer"
            );
        }
    }
}

/// Tabs, segments and swatches are one of several, as radio buttons are, but
/// paint a track or a colour of their own: their ring is inside that.
fn a_tabs_a_segments_and_a_swatchs_ring_stay_in_their_frames() {
    let mut driver = boot_with(
        DesignKit::paper().build(),
        || {
            VStack::new()
                .padding(20.0)
                .gap(20.0)
                .child(
                    Tabs::new(signal(0u8))
                        .tab(Tab::new(0, "General", || Text::new("general")))
                        .tab(Tab::new(1, "Advanced", || Text::new("advanced"))),
                )
                .child(Segmented::new(["Day", "Week"]))
                .child(
                    ColorPicker::new(signal(Rgba::rgb(40, 120, 60)))
                        .style(ColorPickerStyle::Swatches),
                )
                .into()
        },
        Appearance::Light,
    );
    let before = Shot::of(&driver);
    for part in ["a tab", "the segments", "a swatch"] {
        driver.tab(MAIN, true);
        driver.pump(SETTLE);
        let shot = Shot::of(&driver);
        let at = frame(&driver, driver.focused().expect("a focus"));
        let across = |y: f32| {
            let line = |d: f32| (at.x - 8.0 + d, y);
            changed_runs(&before, &shot, line, at.width + 16.0)
        };
        let runs = across(at.y + at.height / 2.0);
        let (first, last) = (runs.first(), runs.last());
        let (first, last) = (first.expect("a ring").0, last.expect("a ring").1);
        assert!(
            first >= 8.0 && last <= at.width + 8.0,
            "{part} {at:?}: {runs:?}"
        );
        for y in [at.y - 1.0, at.y - 3.0, at.y + at.height + 1.0] {
            assert_eq!(across(y), [], "{part}: outside its frame, at {y}");
        }
    }
}

/// A scroll view that moves over a focused check box: its ring stays round
/// all of it, and what shows is cut with it.
fn a_ring_is_cut_with_a_control_scrolled_half_away() {
    let page = |focus: bool| {
        let mut driver = boot_with(
            DesignKit::paper().build(),
            || {
                Scroll::new(
                    VStack::new()
                        .padding(20.0)
                        .child(Checkbox::new("Half away"))
                        .child(Surface::new().height(900.0)),
                )
                .grow()
                .into()
            },
            Appearance::Light,
        );
        if focus {
            driver.tab(MAIN, true);
        }
        driver.pump(SETTLE);
        driver
    };
    let (mut plain, mut ringed) = (page(false), page(true));
    let check = ringed.focused().expect("the check box");
    let scroll = nth(&ringed, WidgetKind::Scroll, 0);
    // Scrolled by: the sides that show.
    for (by, top) in [(0.0, Some(4.0)), (18.0, Some(2.0)), (30.0, None)] {
        for driver in [&mut plain, &mut ringed] {
            let widget = driver.native_widget(scroll).expect("the scroll view");
            let mut inside = vec![widget];
            let view = loop {
                let widget = inside.pop().expect("a scrolled window");
                if let Some(view) = widget.downcast_ref::<gtk4::ScrolledWindow>() {
                    break view.clone();
                }
                inside.extend(widget.first_child());
            };
            view.vadjustment().set_value(by);
            driver.pump(SETTLE);
        }
        let (before, after) = (Shot::of(&plain), Shot::of(&ringed));
        let at = frame(&ringed, check);
        assert_eq!(at.y, 20.0 - by as f32, "scrolled by {by}");
        let x = at.x + 12.0;
        let runs = changed_runs(&before, &after, |d| (x, d), at.y + at.height + 10.0);
        let bottom = runs.last().expect("the ring's bottom").1 - at.y - at.height;
        assert!((bottom - 4.0).abs() < 0.75, "by {by}: {runs:?}");
        match top {
            Some(top) => {
                assert_eq!(runs.len(), 2, "by {by}: {runs:?}");
                assert!((at.y - runs[0].0 - top).abs() < 0.75, "by {by}: {runs:?}");
            }
            None => assert_eq!(runs.len(), 1, "by {by}: the ring shrank, {runs:?}"),
        }
    }
}

/// A check box in a table's cell has the room its cell leaves, however far
/// the table is scrolled.
fn a_ring_in_a_scrolled_table_has_its_cells_room() {
    let page = |focus: bool| {
        let mut driver = boot_with(
            DesignKit::paper().build(),
            || {
                Table::new(|| (0..200).collect(), |i: &u32| *i)
                    .label("Tasks")
                    .column(TableColumn::new("done", "Done", |_: &u32| {
                        Cell::view(|| VStack::new().padding(6.0).child(Checkbox::new("Done")))
                    }))
                    .into()
            },
            Appearance::Light,
        );
        let table = nth(&driver, WidgetKind::Table, 0);
        driver.scroll_table(table, 100).expect("a scroll");
        driver.pump(SETTLE);
        let window = driver.window(MAIN).expect("the window");
        if focus {
            let mut shown: Vec<_> = driver
                .widgets()
                .into_iter()
                .filter(|(id, _)| {
                    let role = driver.snapshot(*id).and_then(|s| s.a11y_role);
                    role.as_deref() == Some("Checkbox")
                })
                .map(|(id, _)| (frame(&driver, id), id))
                .filter(|(at, _)| at.y > 80.0)
                .collect();
            shown.sort_by(|(a, _), (b, _)| a.y.total_cmp(&b.y));
            driver.perform(shown[1].1, NativeAction::Focus);
            gtk4::prelude::GtkWindowExt::set_focus_visible(&window, true);
        }
        driver.pump(SETTLE);
        driver
    };
    let (plain, ringed) = (page(false), page(true));
    let check = ringed.focused().expect("a check box");
    let at = frame(&ringed, check);
    let got = ring_sides(&Shot::of(&plain), &Shot::of(&ringed), at);
    for side in got {
        assert!(
            side.is_some_and(|side| (side - 4.0).abs() < 0.75),
            "{got:?} round {at:?}"
        );
    }
}

/// The header of a table covers what is above its rows: the ring of a check
/// box in the first row ends at the header, and shows on every side.
fn a_ring_in_a_tables_first_row_ends_at_the_header() {
    let page = |focus: bool, room: f32| {
        let mut driver = boot_with(
            DesignKit::paper().build(),
            move || {
                Table::new(|| (0..200).collect(), |i: &u32| *i)
                    .label("Tasks")
                    .column(TableColumn::new("done", "Done", move |_: &u32| {
                        Cell::view(move || VStack::new().padding(room).child(Checkbox::new("Done")))
                    }))
                    .into()
            },
            Appearance::Light,
        );
        driver.pump(SETTLE);
        if focus {
            let window = driver.window(MAIN).expect("the window");
            let first = nth(&driver, WidgetKind::Table, 0);
            let mut checks: Vec<_> = driver
                .widgets()
                .into_iter()
                .filter(|(id, _)| {
                    let role = driver.snapshot(*id).and_then(|s| s.a11y_role);
                    *id != first && role.as_deref() == Some("Checkbox")
                })
                .map(|(id, _)| (frame(&driver, id), id))
                // (Spare rows are parked far above the window.)
                .filter(|(at, _)| at.y > 0.0)
                .collect();
            checks.sort_by(|(a, _), (b, _)| a.y.total_cmp(&b.y));
            driver.perform(checks[0].1, NativeAction::Focus);
            gtk4::prelude::GtkWindowExt::set_focus_visible(&window, true);
        }
        driver.pump(SETTLE);
        driver
    };
    // Flush with the header and the table's edge, and two points off both.
    for room in [0.0, 2.0] {
        let (plain, ringed) = (page(false, room), page(true, room));
        let table = nth(&ringed, WidgetKind::Table, 0);
        let rows = ringed.table_scrolled(table).expect("its scrolled window");
        let header = rows.child().and_then(|view| view.first_child());
        let root = ringed.content_root(MAIN).expect("a content root");
        let header = header.and_then(|header| header.compute_bounds(&root));
        let header = header.expect("a header");
        let at = frame(&ringed, ringed.focused().expect("a check box"));
        let gap = at.y - header.y() - header.height();
        assert!(
            (0.0..4.0).contains(&gap),
            "no test: {at:?} under {header:?}"
        );
        let got = ring_sides(&Shot::of(&plain), &Shot::of(&ringed), at);
        for (side, wanted) in got.into_iter().zip([room, room, 4.0]) {
            assert!(
                side.is_some_and(|side| (side - wanted).abs() < 0.75),
                "{got:?} round {at:?}, {room} under the header"
            );
        }
    }
}

/// A popover anchored in a table's cell opens right under the cell, however
/// far the rows are scrolled: the core places it from the table's answer.
fn a_popover_in_a_scrolled_table_opens_under_its_cell() {
    for scrolled_to in [0, 100] {
        let mut driver = boot_with(
            DesignKit::paper().build(),
            || {
                let more = |_: &u32| {
                    Cell::view(|| {
                        let anchor = FocusHandle::new();
                        let a = anchor.clone();
                        Button::new("More").focus_handle(&anchor).on_click(move || {
                            drop(
                                Popover::new(|| Text::new("Details").into())
                                    .anchor(&a)
                                    .show(),
                            )
                        })
                    })
                };
                Table::new(|| (0..200).collect(), |i: &u32| *i)
                    .label("Tasks")
                    .column(TableColumn::new("more", "More", more))
                    .into()
            },
            Appearance::Light,
        );
        let table = nth(&driver, WidgetKind::Table, 0);
        driver.scroll_table(table, scrolled_to).expect("a scroll");
        driver.pump(SETTLE);
        let shown = |driver: &GtkTestDriver, which: &dyn Fn(&WidgetSnapshot) -> bool| {
            let mut found: Vec<_> = driver
                .widgets()
                .into_iter()
                .filter(|(id, _)| driver.snapshot(*id).is_some_and(|s| which(&s)))
                .map(|(id, _)| (frame(driver, id), id))
                .filter(|(at, _)| at.y > 40.0)
                .collect();
            found.sort_by(|(a, _), (b, _)| a.y.total_cmp(&b.y));
            found
        };
        let (at, more) = shown(&driver, &|s| s.a11y_role.as_deref() == Some("Button"))[2];
        driver.perform(more, NativeAction::Click);
        driver.pump(SETTLE);
        let panel = shown(&driver, &|s| s.text.as_deref() == Some("Details"));
        let (details, _) = panel.first().expect("the popover");
        // (The panel's own gap and padding are between the two.)
        let below = details.y - at.y - at.height;
        assert!(
            (0.0..32.0).contains(&below),
            "scrolled to {scrolled_to}: {details:?} under {at:?}"
        );
    }
}

/// However many shapes of ring there have been, the surfaces carry no class
/// for them and GTK no rule; and a scroll view that moves under a focused
/// list does not have the list searched for its row again.
fn a_ring_costs_no_stylesheet_and_no_search_on_scroll() {
    let mut driver = boot(
        || {
            VStack::new()
                .padding(20.0)
                .align(Align::Stretch)
                .child(
                    Surface::new()
                        .background(Rgba::rgb(200, 200, 200))
                        .height(40.0)
                        .on_click(|| {})
                        .focusable(true),
                )
                .child(
                    Scroll::new(
                        List::new(
                            || (0..60u32).collect::<Vec<_>>(),
                            |i: &u32| *i,
                            |i: &u32| ListRow::new(format!("Row {i}")),
                        )
                        .label("Rows")
                        .selection(signal(None::<u32>)),
                    )
                    .height(100.0),
                )
                .into()
        },
        Appearance::Light,
    );
    driver.tab(MAIN, true);
    driver.pump(SETTLE);
    let surface = driver.focused().expect("the surface");
    let classes = driver.native_widget(surface).unwrap().css_classes().len();
    for step in 0..250 {
        driver.apply_mutations(vec![Mutation::SetProp {
            id: surface,
            prop: Prop::CornerRadius(step as f32 * 0.05),
        }]);
    }
    driver.pump(SETTLE);
    let widget = driver.native_widget(surface).unwrap();
    assert_eq!(widget.css_classes().len(), classes);
    let sheet = driver.stylesheet();
    assert!(!sheet.contains("alu-ring"), "a rule for a ring");

    driver.tab(MAIN, true);
    driver.key_press(MAIN, Key::ArrowDown, Modifiers::NONE);
    driver.pump(SETTLE);
    let list = driver.focused().expect("the list");
    let row = driver.focus_ring().expect("a ring");
    assert_ne!(row, list);
    let searches = driver.ring_searches();
    let at = frame(&driver, row);
    let over = (at.x + 30.0, at.y + 40.0);
    driver.wheel(MAIN, over, false, 3).expect("wheel");
    driver.pump(SETTLE);
    assert_eq!(driver.focus_ring(), Some(list), "the row is cut");
    driver.wheel(MAIN, over, true, 10).expect("wheel");
    driver.pump(SETTLE);
    assert_eq!(driver.focus_ring(), Some(row), "the row is back");
    assert_eq!(driver.ring_searches(), searches, "no search on a scroll");
}

/// A stylesheet of the app's, for as long as it lives.
struct AppRules(gtk4::gdk::Display, gtk4::CssProvider);

impl AppRules {
    fn new(css: &str) -> Self {
        let display = gtk4::gdk::Display::default().expect("a display");
        let provider = gtk4::CssProvider::new();
        provider.load_from_string(css);
        let priority = gtk4::STYLE_PROVIDER_PRIORITY_USER + 1;
        gtk4::style_context_add_provider_for_display(&display, &provider, priority);
        AppRules(display, provider)
    }
}

impl Drop for AppRules {
    fn drop(&mut self) {
        gtk4::style_context_remove_provider_for_display(&self.0, &self.1);
    }
}

/// The width a number input needs is its own: with its range and digits, its
/// font, and whatever the stylesheet says of it now, native or in a kit's
/// field.
fn a_mounted_number_input_is_measured_again() {
    for themed in [false, true] {
        let max = signal(9.0);
        let size = signal(14.0f32);
        let mut driver = boot(
            move || {
                ThemeScope::modify_with(
                    move |t| {
                        if themed {
                            t.control_style = ControlStyle::Themed;
                        }
                    },
                    move || {
                        HStack::new()
                            .padding(20.0)
                            .align(Align::Start)
                            .child(Dyn::new(move || -> View {
                                let max = max.get();
                                NumberInput::new(0.0, max)
                                    .step(if max > 1000.0 { 0.01 } else { 1.0 })
                                    .font_size(size.get())
                                    .width(72.0)
                                    .into()
                            }))
                            .child(NumberInput::new(0.0, 9.0).width(72.0))
                    },
                )
                .into()
            },
            Appearance::Light,
        );
        let check = |driver: &GtkTestDriver, what: &str| -> [f32; 2] {
            [0, 1].map(|n| {
                let id = nth(driver, WidgetKind::NumberInput, n);
                let spin = driver.native_widget(id).expect("a spin button");
                let (least, ..) = spin.measure(gtk4::Orientation::Horizontal, -1);
                let width = driver.frame(id).expect("a frame").width;
                assert!(
                    width >= least as f32,
                    "themed {themed}, {what}, #{n}: {width} wide, GTK needs {least}"
                );
                width
            })
        };
        let first = check(&driver, "at first");
        max.set(1_000_000.0);
        driver.flush();
        driver.pump(SETTLE);
        let digits = check(&driver, "more digits");
        assert!(digits[0] > first[0] + 20.0, "{digits:?} after {first:?}");
        assert_eq!(digits[1], first[1], "the other one is as it was");
        size.set(28.0);
        driver.flush();
        driver.pump(SETTLE);
        let font = check(&driver, "a larger font");
        assert!(font[0] > digits[0] + 20.0, "{font:?} after {digits:?}");
        let rules = AppRules::new("spinbutton > button { min-width: 60px; }");
        driver.pump(SETTLE);
        let wide = check(&driver, "wide buttons");
        assert!(wide[1] > first[1] + 40.0, "{wide:?} after {first:?}");
        drop(rules);
        driver.pump(SETTLE);
        assert_eq!(check(&driver, "without them"), font, "and back");
    }
}

/// A table with a field in the cells of its second column.
fn field_table() -> Table<u32, u32> {
    Table::new(|| (0..3).collect(), |i: &u32| *i)
        .label("Machines")
        .column(TableColumn::new("name", "Name", |i: &u32| {
            Cell::text(format!("Machine {i}"))
        }))
        .column(TableColumn::new("note", "Note", |_: &u32| {
            Cell::view(TextInput::new)
        }))
}

/// The fields inside `within` from the top down, and what is in the first
/// field that is not.
fn fields_in(driver: &GtkTestDriver, within: WidgetId) -> (Vec<WidgetId>, String) {
    let outer = driver.native_widget(within).expect("the surface");
    let kinds = driver.widgets().into_iter();
    let fields = kinds.filter(|(_, kind)| *kind == WidgetKind::TextInput);
    let (mut inside, outside): (Vec<_>, Vec<_>) = fields.map(|(id, _)| id).partition(|id| {
        let field = driver.native_widget(*id).expect("a field");
        field.is_ancestor(&outer)
    });
    inside.sort_by(|a, b| frame(driver, *a).y.total_cmp(&frame(driver, *b).y));
    let behind = outside.first().and_then(|id| driver.snapshot(*id)?.text);
    (inside, behind.unwrap_or_default())
}

/// A real click in the middle of `id`.
fn click(driver: &mut GtkTestDriver, id: WidgetId) {
    let at = frame(driver, id);
    let (x, y) = (at.width / 2.0, at.height / 2.0);
    driver.pointer_move(id, x, y).expect("the pointer");
    driver.pointer_button(1, true).expect("a press");
    driver.pointer_button(1, false).expect("a release");
    driver.pump(SETTLE);
}

/// The second field in `modal`'s table takes a click and what is typed; Tab
/// goes out of its cell and back; and nothing is typed into what is behind.
fn a_cells_field_has_the_keys(driver: &mut GtkTestDriver, modal: WidgetId) {
    let text = |driver: &GtkTestDriver, id| driver.snapshot(id).and_then(|s| s.text);
    let field = fields_in(driver, modal).0[1];
    click(driver, field);
    assert_eq!(driver.focused(), Some(field), "the click");
    driver.type_text(MAIN, "ab");
    driver.pump(SETTLE);
    assert_eq!(text(driver, field).as_deref(), Some("ab"), "typed");
    for there in [true, false] {
        driver.tab(MAIN, there);
        driver.pump(SETTLE);
        let now = driver.focused().expect("a focus");
        assert_ne!(now, field, "Tab, forwards: {there}");
        let outer = driver.native_widget(modal).expect("the surface");
        let at = driver.native_widget(now).expect("its widget");
        assert!(at.is_ancestor(&outer), "Tab left the modal: {there}");
        driver.tab(MAIN, !there);
        driver.pump(SETTLE);
        assert_eq!(driver.focused(), Some(field), "and back: {there}");
    }
    driver.key_press(MAIN, Key::End, Modifiers::NONE);
    driver.type_text(MAIN, "c");
    driver.pump(SETTLE);
    assert_eq!(text(driver, field).as_deref(), Some("abc"));
    assert_eq!(fields_in(driver, modal).1, "", "behind the modal");
}

/// In a modal surface.
fn a_field_in_a_modals_table_has_the_keys() {
    let mut driver = boot(
        || {
            VStack::new()
                .child(TextInput::new())
                .child(
                    Surface::new()
                        .background(Rgba::rgb(230, 230, 230))
                        .width(360.0)
                        .height(260.0)
                        .child(
                            VStack::new()
                                .align(Align::Stretch)
                                .grow()
                                .child(field_table()),
                        ),
                )
                .into()
        },
        Appearance::Light,
    );
    let modal = nth(&driver, WidgetKind::Surface, 0);
    driver.apply_mutations(vec![Mutation::SetProp {
        id: modal,
        prop: Prop::Modal(true),
    }]);
    driver.pump(SETTLE);
    a_cells_field_has_the_keys(&mut driver, modal);
    // The field behind keeps the focus GTK gave it, and gets no key.
    let kinds = driver.widgets().into_iter();
    let mut fields = kinds.filter(|(_, kind)| *kind == WidgetKind::TextInput);
    let outer = driver.native_widget(modal).expect("the surface");
    let behind = fields.find(|(id, _)| {
        let field = driver.native_widget(*id).expect("a field");
        !field.is_ancestor(&outer)
    });
    let behind = behind.expect("the field behind").0;
    driver.native_widget(behind).expect("it").grab_focus();
    driver.pump(SETTLE);
    driver.type_text(MAIN, "x");
    driver.pump(SETTLE);
    assert_eq!(fields_in(&driver, modal).1, "", "behind the modal");
}

/// And in a dialog, whose focus the core looks after.
fn a_field_in_a_dialogs_table_has_the_keys() {
    let mut driver = with_dialog(|| {
        let table = || {
            let rows = VStack::new().align(Align::Stretch).grow();
            let sized = Surface::new().width(320.0).height(160.0);
            sized.child(rows.child(field_table()))
        };
        Dialog::new("Machines", table).action(AlertAction::cancel())
    });
    // The dialog's own surface is what the table's canvases are in.
    let table = nth(&driver, WidgetKind::Table, 0);
    let table = driver.native_widget(table).expect("the table");
    let surfaces = driver.widgets().into_iter();
    let surfaces = surfaces.filter(|(_, kind)| *kind == WidgetKind::Surface);
    let around = surfaces.map(|(id, _)| id).filter(|id| {
        let surface = driver.native_widget(*id).expect("a surface");
        table.is_ancestor(&surface)
    });
    let area = |id: &WidgetId| {
        let at = frame(&driver, *id);
        at.width * at.height
    };
    let modal = around.max_by(|a, b| area(a).total_cmp(&area(b)));
    let modal = modal.expect("the dialog");
    a_cells_field_has_the_keys(&mut driver, modal);
    // Escape in the cell is the dialog's.
    driver.key_press(MAIN, Key::Escape, Modifiers::NONE);
    driver.pump(SETTLE);
    let mut left = driver.widgets().into_iter();
    assert!(!left.any(|(_, kind)| kind == WidgetKind::Table), "Escape");
    assert_eq!(on(&driver), "Open", "the focus goes back");
}

/// A button in a cell has its own shortcut, and Return as the default
/// button, as anywhere in the window; the first row's before the others'.
fn a_cells_button_has_its_shortcut_and_return() {
    let pressed = signal(Vec::<(u32, &str)>::new());
    let mut driver = boot(
        move || {
            let button = move |i: u32, what: &'static str| {
                let push = move || pressed.update(|p| p.push((i, what)));
                Button::new(what).on_click(push)
            };
            Table::new(|| (0..3).collect(), |i: &u32| *i)
                .label("Machines")
                .column(TableColumn::new("go", "Go", move |i: &u32| {
                    let i = *i;
                    let shortcut = Shortcut::new(Key::Character('g'), Modifiers::CONTROL);
                    Cell::view(move || button(i, "Go").shortcut(shortcut))
                }))
                .column(TableColumn::new("ok", "OK", move |i: &u32| {
                    let i = *i;
                    Cell::view(move || button(i, "OK").role(ButtonRole::Default))
                }))
                .into()
        },
        Appearance::Light,
    );
    driver.key_press(MAIN, Key::Character('g'), Modifiers::CONTROL);
    driver.pump(SETTLE);
    assert_eq!(pressed.get(), [(0, "Go")]);
    driver.key_press(MAIN, Key::Enter, Modifiers::NONE);
    driver.pump(SETTLE);
    assert_eq!(pressed.get(), [(0, "Go"), (0, "OK")]);
}

/// The ring of a check box flush with a native card stays inside the card,
/// whose outline is the platform's and not the app's.
fn a_ring_in_a_native_card_stays_in_the_card() {
    let page = |focus: bool| {
        let mut driver = boot_with(
            DesignKit::paper().build(),
            || {
                VStack::new()
                    .padding(32.0)
                    .align(Align::Start)
                    .child(
                        Surface::new()
                            .role(SurfaceRole::Card)
                            .child(Checkbox::new("In a card")),
                    )
                    .into()
            },
            Appearance::Light,
        );
        if focus {
            driver.tab(MAIN, true);
        }
        driver.pump(SETTLE);
        driver
    };
    let (plain, ringed) = (page(false), page(true));
    let card = frame(&ringed, nth(&ringed, WidgetKind::Surface, 0));
    let at = frame(&ringed, ringed.focused().expect("the check box"));
    assert_eq!((card.x, card.y), (at.x, at.y), "flush: {card:?} {at:?}");
    for side in ring_sides(&Shot::of(&plain), &Shot::of(&ringed), at) {
        // (On its edge, of which the card's outline hides a point.)
        let side = side.expect("a side");
        assert!((-1.1..0.1).contains(&side), "{side} out of {card:?}");
    }
}

/// A popover opened from a dialog is above it: Escape in its field closes
/// it, and the next one the dialog. Tab leaves it for the dialog.
fn a_popover_over_a_dialog_has_escape_first() {
    let answers = signal(0);
    let mut driver = with_dialog(move || {
        Dialog::new("Edit", || {
            let anchor = FocusHandle::new();
            let a = anchor.clone();
            Button::new("More")
                .focus_handle(&anchor)
                .on_click(move || drop(Popover::new(|| TextInput::new().into()).anchor(&a).show()))
        })
        .action(AlertAction::cancel())
        .on_action(move |_| answers.update(|n| *n += 1))
    });
    let fields = |d: &GtkTestDriver| {
        let kinds = d.widgets().into_iter();
        kinds.filter(|(_, k)| *k == WidgetKind::TextInput).count()
    };
    let open = |driver: &mut GtkTestDriver| {
        while on(driver) != "More" {
            driver.tab(MAIN, true);
            driver.pump(SETTLE);
        }
        driver.key_press(MAIN, Key::Space, Modifiers::NONE);
        driver.pump(SETTLE);
        assert_eq!(fields(driver), 1, "the popover is up");
        let field = nth(driver, WidgetKind::TextInput, 0);
        driver.perform(field, NativeAction::Focus);
        driver.pump(SETTLE);
        assert_eq!(on(driver), "TextInput");
    };
    open(&mut driver);
    driver.key_press(MAIN, Key::Escape, Modifiers::NONE);
    driver.pump(SETTLE);
    assert_eq!(fields(&driver), 0, "Escape closed the popover");
    assert_eq!(answers.get(), 0, "and not the dialog");
    for forward in [true, false] {
        open(&mut driver);
        // Round the popover's own stops, then the dialog's: never the
        // window's behind them.
        let mut round = Vec::new();
        for _ in 0..5 {
            driver.tab(MAIN, forward);
            driver.pump(SETTLE);
            round.push(on(&driver));
        }
        let of = |names: [&str; 2]| round.iter().any(|t| names.contains(&t.as_str()));
        assert!(of(["More", "Cancel"]), "{forward}: {round:?}");
        assert!(!of(["Before", "Open"]), "{forward}: {round:?}");
        assert!(!of(["After", "nothing"]), "{forward}: {round:?}");
        if fields(&driver) > 0 {
            driver.key_press(MAIN, Key::Escape, Modifiers::NONE);
            driver.pump(SETTLE);
        }
        assert_eq!((fields(&driver), answers.get()), (0, 0));
    }
    driver.key_press(MAIN, Key::Escape, Modifiers::NONE);
    driver.pump(SETTLE);
    assert_eq!(answers.get(), 1, "then the dialog");
}

/// The key of an item chooses it while its menu is open, in a submenu too;
/// a disabled item's does nothing; and the window behind gets neither.
fn an_items_key_chooses_it_in_an_open_menu() {
    let chosen = signal(Vec::<&str>::new());
    let push = move |what| move || chosen.update(|c| c.push(what));
    let plain = |key| Shortcut::new(key, Modifiers::NONE);
    let mut driver = boot(
        move || {
            VStack::new()
                .padding(40.0)
                .child(
                    Surface::new()
                        .width(100.0)
                        .height(60.0)
                        .focusable(true)
                        .context_menu(move || {
                            Menu::new("")
                                .item(MenuItem::new("Open", push("open")))
                                .item(
                                    MenuItem::new("Delete", push("delete"))
                                        .shortcut(plain(Key::Delete)),
                                )
                                .item(
                                    MenuItem::new("Paste", push("paste"))
                                        .shortcut(plain(Key::F(6)))
                                        .enabled(false),
                                )
                                .submenu(
                                    Menu::new("More").item(
                                        MenuItem::new("Rename", push("rename"))
                                            .shortcut(plain(Key::F(2))),
                                    ),
                                )
                        }),
                )
                .child(
                    Button::new("Behind")
                        .shortcut(plain(Key::F(6)))
                        .on_click(push("behind")),
                )
                .into()
        },
        Appearance::Light,
    );
    let id = nth(&driver, WidgetKind::Surface, 0);
    for (key, expected, open) in [
        (Key::Delete, vec!["delete"], false),
        (Key::F(2), vec!["rename"], false),
        (Key::F(6), vec![], true),
        (Key::F(9), vec![], true),
    ] {
        chosen.set(Vec::new());
        driver.secondary_click(id).unwrap();
        driver.pump(SETTLE);
        assert!(driver.context_menu_popover().is_some(), "{key:?}: a menu");
        driver.key_press(MAIN, key, Modifiers::NONE);
        driver.pump(SETTLE);
        assert_eq!(chosen.get(), expected, "{key:?}");
        let up = driver.context_menu_popover().is_some();
        assert_eq!(up, open, "{key:?}: whether the menu is still open");
        if up {
            driver.key_press(MAIN, Key::Escape, Modifiers::NONE);
            driver.pump(SETTLE);
            assert!(driver.context_menu_popover().is_none(), "{key:?}: Escape");
        }
    }
}

/// A window whose button asks with `buttons`, asked; the answers so far.
fn asked(
    size: (f32, f32),
    buttons: fn() -> Vec<AlertButton>,
) -> (GtkTestDriver, Signal<Vec<Option<usize>>>, u64) {
    let answers = signal(Vec::<Option<usize>>::new());
    let app = App::new().window(
        Window::new("Alerts", move || {
            Button::new("Ask")
                .on_click(move || {
                    let options = AlertOptions::new("Delete?");
                    let options = buttons().into_iter().fold(options, |o, b| o.button(b));
                    show_alert(options, move |i| answers.update(|a| a.push(i)));
                })
                .into()
        })
        .size(size.0, size.1),
    );
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    let ask = nth(&driver, WidgetKind::Button, 0);
    driver.perform(ask, NativeAction::Click);
    driver.pump(SETTLE);
    let id = driver.alerts()[0].0;
    (driver, answers, id)
}

/// The focused button of alert `id`.
fn alert_focus(driver: &GtkTestDriver, id: u64) -> Option<gtk4::Button> {
    let dialog = driver.alert_widget(id).expect("the alert");
    let focus = dialog.root().and_then(|root| root.focus());
    focus.and_then(|w| w.downcast::<gtk4::Button>().ok())
}

/// Two buttons with one title: Return presses the default one and not the
/// destructive one, wherever the focus is.
fn an_alert_knows_its_buttons_by_id() {
    for size in [(500.0, 420.0), (200.0, 80.0)] {
        let buttons = || {
            vec![
                AlertButton::new("Clear").role(ButtonRole::Destructive),
                AlertButton::new("Clear").role(ButtonRole::Default),
                AlertButton::new("Cancel").role(ButtonRole::Cancel),
            ]
        };
        // From each stop: the answer there is Return's. (libadwaita's text
        // may be one of them.)
        let mut seen = Vec::new();
        for tabs in 0..4 {
            let (mut driver, answers, id) = asked(size, buttons);
            for _ in 0..tabs {
                driver.press_alert_key(id, Key::Tab).expect("Tab");
                driver.pump(SETTLE);
            }
            let title = alert_focus(&driver, id).and_then(|b| b.label());
            driver.press_alert_key(id, Key::Enter).expect("Return");
            driver.pump(SETTLE);
            seen.push((title.map(String::from), answers.get()));
        }
        let of = |title: &str| {
            let mut of: Vec<_> = seen
                .iter()
                .filter(|(t, _)| t.as_deref() == Some(title))
                .map(|(_, a)| a.clone())
                .collect();
            of.sort();
            of.dedup();
            of
        };
        assert_eq!(of("Clear"), [vec![], vec![Some(1)]], "{size:?}: {seen:?}");
        assert_eq!(of("Cancel"), [vec![Some(2)]], "{size:?}: {seen:?}");
    }
}

/// With no default, Return waits for a key that moved the focus. One that
/// moved nothing does not count, whatever moves the focus afterwards.
fn only_a_key_that_moved_the_focus_frees_return() {
    for size in [(500.0, 420.0), (200.0, 80.0)] {
        let (mut driver, answers, id) = asked(size, || {
            vec![AlertButton::new("Keep"), AlertButton::new("Leave")]
        });
        let focus = |driver: &GtkTestDriver| {
            let dialog = driver.alert_widget(id).expect("the alert");
            dialog.root().and_then(|root| root.focus())
        };
        let first = alert_focus(&driver, id);
        let before = focus(&driver);
        // On a button at the bottom, or (libadwaita 1.5) on the text at the
        // top: one of the arrows has nowhere to go.
        let arrow = match &first {
            Some(_) => Key::ArrowDown,
            None => Key::ArrowUp,
        };
        driver.press_alert_key(id, arrow).expect("an arrow");
        driver.pump(SETTLE);
        assert_eq!(focus(&driver), before, "{size:?}: nothing is there");
        // The app, or the toolkit, moves it.
        let dialog = driver.alert_widget(id).expect("the alert");
        let mut stack = vec![dialog];
        let mut other = None;
        while let Some(widget) = stack.pop() {
            if let Some(b) = widget.downcast_ref::<gtk4::Button>() {
                if b.is_mapped() && b.label().is_some() && Some(b) != first.as_ref() {
                    other = Some(b.clone());
                }
            }
            stack.extend(std::iter::successors(widget.first_child(), |w| {
                w.next_sibling()
            }));
        }
        assert!(other.expect("another button").grab_focus());
        driver.pump(SETTLE);
        driver.press_alert_key(id, Key::Enter).expect("Return");
        driver.pump(SETTLE);
        assert_eq!(answers.get(), [], "{size:?}: no key has moved the focus");
        // (libadwaita's text is a stop too, where Return has nothing.)
        for _ in 0..3 {
            driver.press_alert_key(id, Key::Tab).expect("Tab");
            driver.pump(SETTLE);
            if alert_focus(&driver, id).is_some() {
                break;
            }
        }
        driver.press_alert_key(id, Key::Enter).expect("Return");
        driver.pump(SETTLE);
        assert_eq!(answers.get().len(), 1, "{size:?}: now one has");
    }
}

/// How far in from each end the paint starts in the outermost lines of
/// pixels of a part: its top, bottom, left and right one. `None` for a part
/// that shows nothing on one of them.
fn outer_gaps(shot: &Shot, at: Rect) -> Option<[(i32, i32); 4]> {
    let px = |v: f32| (v * shot.scale).round() as i32;
    let (x, y) = (px(at.x), px(at.y));
    let (w, h) = (px(at.x + at.width) - x, px(at.y + at.height) - y);
    let at = |x: i32, y: i32| shot.capture.pixel(x as usize, y as usize);
    let around = at(x - 1, y - 1)?;
    let corners = [at(x + w, y - 1)?, at(x - 1, y + h)?, at(x + w, y + h)?];
    // A switch's knob has its track at some corners and the page at others:
    // there the paint is what looks like the middle of the line.
    let plain = corners.iter().all(|c| apart(*c, around) <= 24);
    let gaps = |len: i32, pixel: &dyn Fn(i32) -> Option<Rgba>| {
        let middle = pixel(len / 2)?;
        let painted = |i: &i32| {
            pixel(*i).is_some_and(|c| match plain {
                true => apart(c, around) > 24,
                false => apart(c, middle) <= 24,
            })
        };
        let first = (0..len).find(|i| painted(i))?;
        let last = (0..len).rev().find(|i| painted(i))?;
        Some((first, len - 1 - last))
    };
    Some([
        gaps(w, &|i| at(x + i, y))?,
        gaps(w, &|i| at(x + i, y + h - 1))?,
        gaps(h, &|i| at(x, y + i))?,
        gaps(h, &|i| at(x + w - 1, y + i))?,
    ])
}

/// A frame that ends between two whole points (the core gives a radio
/// button's circle 20.33 at 3x) is painted to its own edge: its curves are
/// the same at the top and the bottom, and at the left and the right, to a
/// device pixel. Run at 1x here and at 2x and 3x by `native_hidpi`.
fn round_parts_are_whole_at_every_scale() {
    let ink = Rgba::rgb(20, 60, 160);
    // (A kit without shadows: one under a knob looks like more of the knob.)
    let mut driver = boot_with(
        DesignKit::paper().build(),
        move || {
            let circle = |size: f32| {
                let line = Rgba::rgb(200, 40, 40);
                Surface::new()
                    .corner_radius(size / 2.0)
                    .background(ink)
                    .border_width(1.0)
                    .border_color(line)
                    .width(size)
                    .height(size)
            };
            let dot = PathBuilder::ellipse(10.0, 10.0);
            let shape = Shape::new(dot).fill(ink).width(20.4).height(20.4);
            VStack::new()
                .padding(16.0)
                .gap(5.3)
                .child(RadioGroup::new(["Daily", "Weekly"]))
                .child(
                    HStack::new()
                        .gap(5.3)
                        .child(Checkbox::new("Box").checked(|| true))
                        .child(Switch::new().checked(|| true))
                        .child(Switch::new()),
                )
                .child(Slider::new(0.0, 1.0).value(|| 0.4).width(180.0))
                .child(
                    ColorPicker::new(signal(Rgba::rgb(40, 120, 60)))
                        .style(ColorPickerStyle::Swatches),
                )
                .child(
                    HStack::new()
                        .gap(5.3)
                        .child(circle(20.33))
                        .child(circle(11.4).width(33.6))
                        .child(shape),
                )
                .into()
        },
        Appearance::Light,
    );
    driver.pump(SETTLE);
    let shot = Shot::of(&driver);
    let mut checked = 0;
    for (id, kind) in driver.widgets() {
        let Some(size) = driver.frame(id) else {
            continue;
        };
        let small = |v: f32| (6.0..40.0).contains(&v);
        let part = matches!(kind, WidgetKind::Surface | WidgetKind::Shape);
        let square = (size.width - size.height).abs() < 1.5 || size.width == 33.6;
        if !part || !small(size.width) || !small(size.height) || !square {
            continue;
        }
        let at = frame(&driver, id);
        let at = Rect::new(at.x, at.y, size.width, size.height);
        let Some(gaps) = outer_gaps(&shot, at) else {
            continue;
        };
        let same = |a: i32, b: i32| (a - b).abs() <= 1;
        let [top, bottom, left, right] = gaps;
        assert!(
            [(top, bottom), (left, right)].iter().all(|(a, b)| {
                same(a.0, b.0) && same(a.1, b.1) && same(a.0, a.1) && same(b.0, b.1)
            }),
            "{}x: {kind:?} {at:?} is cut: {gaps:?}",
            shot.scale
        );
        checked += 1;
    }
    println!("    {checked} parts at {}x", shot.scale);
    assert!(checked >= 12, "only {checked} parts found");
}
