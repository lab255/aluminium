//! The native test cases.

use crate::apps;
use crate::harness::{self, Case};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::{
    AluError, App, Appearance, Event, HeuristicMeasurer, WidgetId, WidgetKind, WindowId,
};
use aluminium_gtk::{GtkBackend, GtkTestDriver, CHECK_FRAMES_ENV};
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const ALL: &[Case] = &[
    (
        "gallery_allocations_equal_frames",
        gallery_allocations_equal_frames,
    ),
    (
        "allocations_follow_a_window_resize",
        allocations_follow_a_window_resize,
    ),
    ("text_fits_the_measured_frame", text_fits_the_measured_frame),
    (
        "wrapped_text_is_never_narrower_than_its_longest_word",
        wrapped_text_is_never_narrower_than_its_longest_word,
    ),
    (
        "fonts_are_absolute_pixels_at_the_measured_size",
        fonts_are_absolute_pixels_at_the_measured_size,
    ),
    (
        "fonts_ignore_the_text_scaling_dpi",
        fonts_ignore_the_text_scaling_dpi,
    ),
    (
        "clickable_surface_produces_clicked",
        clickable_surface_produces_clicked,
    ),
    (
        "driver_click_goes_through_gtk_event_delivery",
        driver_click_goes_through_gtk_event_delivery,
    ),
    (
        "every_primary_click_on_a_surface_is_clicked",
        every_primary_click_on_a_surface_is_clicked,
    ),
    (
        "surface_border_does_not_shift_children",
        surface_border_does_not_shift_children,
    ),
    (
        "a_labels_text_starts_at_its_columns_edge",
        a_labels_text_starts_at_its_columns_edge,
    ),
    (
        "window_appearance_is_reported_at_startup",
        window_appearance_is_reported_at_startup,
    ),
    (
        "window_appearance_follows_the_system",
        window_appearance_follows_the_system,
    ),
    (
        "window_appearance_follows_a_dark_theme",
        window_appearance_follows_a_dark_theme,
    ),
    (
        "window_appearance_follows_the_gtk_color_scheme",
        window_appearance_follows_the_gtk_color_scheme,
    ),
    (
        "window_appearance_override_applies_app_wide",
        window_appearance_override_applies_app_wide,
    ),
    (
        "window_appearance_reports_stay_coherent_after_a_reactive_override",
        window_appearance_reports_stay_coherent_after_a_reactive_override,
    ),
    (
        "window_appearance_renders_the_last_request_when_reports_never_settle",
        window_appearance_renders_the_last_request_when_reports_never_settle,
    ),
    (
        "scripted_form_snapshots_equal_headless",
        scripted_form_snapshots_equal_headless,
    ),
    (
        "scripted_form_state_equals_headless_with_pango",
        scripted_form_state_equals_headless_with_pango,
    ),
    (
        "driver_does_not_operate_disabled_controls",
        driver_does_not_operate_disabled_controls,
    ),
    ("number_input_contract", number_input_contract),
    (
        "number_inputs_commit_and_step_like_the_reference_backend",
        number_inputs_commit_and_step_like_the_reference_backend,
    ),
    (
        "number_input_displays_exactly_what_it_commits",
        number_input_displays_exactly_what_it_commits,
    ),
    (
        "radio_rows_follow_the_contract_pitch",
        radio_rows_follow_the_contract_pitch,
    ),
    (
        "switch_is_centred_at_natural_size",
        switch_is_centred_at_natural_size,
    ),
    (
        "slider_is_centred_at_natural_height",
        slider_is_centred_at_natural_height,
    ),
    (
        "hit_testing_respects_the_frame_clip",
        hit_testing_respects_the_frame_clip,
    ),
    (
        "secure_input_is_a_password_entry",
        secure_input_is_a_password_entry,
    ),
    (
        "file_dialog_completes_exactly_once",
        file_dialog_completes_exactly_once,
    ),
    ("smoke_hook_quits", smoke_hook_quits),
    (
        "file_dialog_is_cancelled_when_its_window_closes",
        file_dialog_is_cancelled_when_its_window_closes,
    ),
    (
        "file_dialog_is_cancelled_when_the_driver_drops",
        file_dialog_is_cancelled_when_the_driver_drops,
    ),
    (
        "dropping_the_driver_closes_windows_through_the_core",
        dropping_the_driver_closes_windows_through_the_core,
    ),
    (
        "report_frames_below_gtk_minimums",
        report_frames_below_gtk_minimums,
    ),
    (
        "invalid_application_id_is_a_setup_error",
        invalid_application_id_is_a_setup_error,
    ),
    // Last: runs a real `GtkApplication` main loop in this process.
    (
        "backend_run_gallery_with_frame_check",
        backend_run_gallery_with_frame_check,
    ),
];

/// Upper bound for one settle; `pump` returns as soon as GTK is idle.
const SETTLE: Duration = Duration::from_millis(1500);

fn boot(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::new(app).expect("GTK test driver");
    driver.pump(SETTLE);
    driver
}

/// Pump in short slices until `done` holds or `max` passes; whether it
/// held. For notifications that arrive after an unknown number of main
/// loop turns (a resize goes through the display server), where one
/// fixed settle can return before they do.
fn pump_until(
    driver: &mut GtkTestDriver,
    max: Duration,
    mut done: impl FnMut(&GtkTestDriver) -> bool,
) -> bool {
    let start = Instant::now();
    while !done(driver) {
        if start.elapsed() >= max {
            return false;
        }
        driver.pump(Duration::from_millis(20));
    }
    true
}

fn find_text(driver: &GtkTestDriver, text: &str) -> WidgetId {
    driver
        .widgets()
        .into_iter()
        .find(|(id, _)| driver.snapshot(*id).and_then(|s| s.text).as_deref() == Some(text))
        .unwrap_or_else(|| panic!("no widget with text {text:?}"))
        .0
}

fn all_of(driver: &GtkTestDriver, kind: WidgetKind) -> Vec<WidgetId> {
    driver
        .widgets()
        .into_iter()
        .filter(|(_, k)| *k == kind)
        .map(|(id, _)| id)
        .collect()
}

fn only(driver: &GtkTestDriver, kind: WidgetKind) -> WidgetId {
    let ids = all_of(driver, kind);
    assert_eq!(ids.len(), 1, "expected exactly one {kind:?}");
    ids[0]
}

/// Every widget is mapped and allocated exactly its last frame.
/// Move the real X pointer to the centre of `id`. Without a window
/// manager, X11 toplevels sit at the screen origin, so window coordinates
/// (plus the surface's client-side shadow offset) are screen coordinates.
fn move_pointer_to(driver: &GtkTestDriver, id: WidgetId) {
    let widget = driver.native_widget(id).expect("widget");
    let native = widget.native().expect("native");
    let centre =
        gtk4::graphene::Point::new(widget.width() as f32 / 2.0, widget.height() as f32 / 2.0);
    let point = widget
        .compute_point(&native, &centre)
        .expect("point in the toplevel");
    let (dx, dy) = native.surface_transform();
    harness::warp_pointer(
        (f64::from(point.x()) + dx).round() as i32,
        (f64::from(point.y()) + dy).round() as i32,
    );
}

/// Move the real X pointer away from every test window.
fn park_pointer() {
    harness::warp_pointer(1279, 799);
}

fn assert_allocations_exact(driver: &GtkTestDriver) -> usize {
    let widgets = driver.widgets();
    for (id, kind) in &widgets {
        let frame = driver
            .frame(*id)
            .unwrap_or_else(|| panic!("{id} {kind:?} has no frame"));
        let allocation = driver
            .allocation(*id)
            .unwrap_or_else(|| panic!("{id} {kind:?} is not mapped"));
        assert_eq!(
            allocation, frame,
            "{id} {kind:?}: allocation differs from frame"
        );
    }
    assert_eq!(driver.allocation_mismatches(), Vec::new());
    widgets.len()
}

const ALL_KINDS: [WidgetKind; 16] = [
    WidgetKind::Label,
    WidgetKind::Button,
    WidgetKind::TextInput,
    WidgetKind::Checkbox,
    WidgetKind::Slider,
    WidgetKind::Scroll,
    WidgetKind::TextArea,
    WidgetKind::Image,
    WidgetKind::ProgressBar,
    WidgetKind::Select,
    WidgetKind::Switch,
    WidgetKind::RadioGroup,
    WidgetKind::NumberInput,
    WidgetKind::Divider,
    WidgetKind::Surface,
    WidgetKind::SecureInput,
];

fn gallery_allocations_equal_frames() {
    let driver = boot(apps::gallery());
    for kind in ALL_KINDS {
        assert!(!all_of(&driver, kind).is_empty(), "gallery has no {kind:?}");
    }
    let checked = assert_allocations_exact(&driver);
    println!("    {checked} widgets, every allocation equals its frame");
}

fn allocations_follow_a_window_resize() {
    let mut driver = boot(apps::gallery());
    let window = driver.window(WindowId(1)).expect("window");
    let before = driver
        .frame(only(&driver, WidgetKind::Scroll))
        .expect("frame");
    driver.clear_events();
    window.set_default_size(600, 700);
    let last_resize = |driver: &GtkTestDriver| {
        driver.events().into_iter().rev().find_map(|e| match e {
            Event::WindowResized { width, height, .. } => Some((width, height)),
            _ => None,
        })
    };
    // The resize round-trips through the X server: wait for its
    // notification, and for the relayout it causes, then let GTK settle.
    let relaid = pump_until(&mut driver, Duration::from_secs(10), |driver| {
        last_resize(driver).is_some()
            && driver.frame(only(driver, WidgetKind::Scroll)) != Some(before)
    });
    let resized = last_resize(&driver).expect("WindowResized after a resize");
    assert!(relaid, "the core relaid out for {resized:?}");
    driver.pump(SETTLE);
    assert_allocations_exact(&driver);
}

/// Measurement matches rendering: no single-line label or button is
/// ellipsized in the frame the core sized for it, and wrapped labels fit
/// their frame's height.
fn text_fits_the_measured_frame() {
    let driver = boot(apps::gallery());
    let mut checked = 0;
    for (id, kind) in driver.widgets() {
        let widget = driver.native_widget(id).expect("widget");
        let label = match kind {
            WidgetKind::Label => widget.downcast::<gtk4::Label>().expect("GtkLabel"),
            WidgetKind::Button => widget
                .downcast::<gtk4::Button>()
                .expect("GtkButton")
                .child()
                .and_then(|c| c.downcast::<gtk4::Label>().ok())
                .expect("button label"),
            _ => continue,
        };
        let layout = label.layout();
        assert!(
            !layout.is_ellipsized(),
            "{id} {kind:?} {:?} is ellipsized in frame {:?}",
            label.text(),
            driver.frame(id)
        );
        if label.wraps() {
            let (_, height) = layout.pixel_size();
            let frame = driver.frame(id).expect("frame");
            assert!(
                height as f32 <= frame.height,
                "{id} wrapped text is {height}px tall in a {}px frame",
                frame.height
            );
        }
        checked += 1;
    }
    assert!(checked > 10);
    println!("    {checked} labels and buttons fit their frames");
}

/// The measurer's longest-word floor (H5): wrapping never breaks inside a
/// word, so at any wrap width, however narrow, the text is at least as
/// wide as its longest word unwrapped.
fn wrapped_text_is_never_narrower_than_its_longest_word() {
    let driver = boot(apps::plain());
    let style = aluminium_core::protocol::TextStyle::default();
    let text = "a Incomprehensibilities b";
    let word = driver.measure_text("Incomprehensibilities", &style, None);
    for max_width in [1.0, 20.0, word.width / 2.0] {
        let wrapped = driver.measure_text(text, &style, Some(max_width));
        assert!(
            wrapped.width >= word.width,
            "at wrap width {max_width}: {} < the word's {}",
            wrapped.width,
            word.width
        );
        assert!(wrapped.height > word.height, "it wrapped onto more lines");
    }
}

fn fonts_are_absolute_pixels_at_the_measured_size() {
    let driver = boot(apps::fonts());
    for (text, pixels) in [
        ("Default size", 13.0),
        ("Explicit 13", 13.0),
        ("Title 22", 22.0),
        ("Bold 13", 13.0),
        ("Mono 13", 13.0),
        ("Button default", 13.0),
        ("Checkbox 15", 15.0),
    ] {
        let id = find_text(&driver, text);
        assert_eq!(driver.font_pixels(id), Some(pixels), "{text:?}");
    }
    let radio = only(&driver, WidgetKind::RadioGroup);
    assert_eq!(driver.font_pixels(radio), Some(13.0), "radio rows");
    // A select's font is CSS (`GtkDropDown` has no attribute API), in the
    // same absolute pixels.
    let select = only(&driver, WidgetKind::Select);
    assert_eq!(driver.font_pixels(select), Some(13.0), "select");
    // The family follows the prop: the monospace label is drawn in a
    // different face from the system one.
    let face = |text: &str| {
        let label = driver
            .native_widget(find_text(&driver, text))
            .and_then(|w| w.downcast::<gtk4::Label>().ok())
            .expect("label");
        let run = label.layout().iter().run_readonly().expect("run");
        run.item()
            .analysis()
            .font()
            .describe()
            .family()
            .map(|f| f.to_string())
    };
    assert_ne!(face("Mono 13"), face("Explicit 13"), "monospace family");
}

/// Sizes are absolute: a 125% text-scaling setting (Xft DPI 120) does not
/// change them, whether applied as attributes or as CSS. The core scales
/// text itself when it wants to (a later environment event).
fn fonts_ignore_the_text_scaling_dpi() {
    let settings = gtk4::Settings::default().expect("settings");
    let original = settings.gtk_xft_dpi();
    settings.set_gtk_xft_dpi(120 * 1024);
    let driver = boot(apps::fonts());
    let label = driver.font_pixels(find_text(&driver, "Default size"));
    let select = driver.font_pixels(only(&driver, WidgetKind::Select));
    drop(driver);
    settings.set_gtk_xft_dpi(original);
    assert_eq!(label, Some(13.0), "label");
    assert_eq!(select, Some(13.0), "select");
}

fn clickable_surface_produces_clicked() {
    park_pointer();
    let mut driver = boot(apps::surface());
    assert!(driver.capabilities().surface_pointer);
    let surface = only(&driver, WidgetKind::Surface);
    driver.clear_events();
    driver.perform(surface, NativeAction::Click);
    driver.pump(SETTLE);
    // The driver clicks with the real pointer, which enters the surface
    // on its way, and puts it back afterwards (a click leaves no hover, as
    // in the headless reference).
    let (hovers, others) = split_hovers(driver.events());
    assert_eq!(others, vec![Event::Clicked { id: surface }]);
    assert_eq!(
        hovers,
        vec![
            Event::HoverChanged {
                id: surface,
                hovered: true
            },
            Event::HoverChanged {
                id: surface,
                hovered: false
            }
        ],
        "the click moved the real pointer over the surface and back"
    );
    find_text(&driver, "clicks 1");

    park_pointer();
    driver.pump(SETTLE);
    driver.clear_events();
    driver.perform(surface, NativeAction::Hover(true));
    driver.pump(SETTLE);
    assert_eq!(
        driver.events(),
        vec![Event::HoverChanged {
            id: surface,
            hovered: true
        }]
    );
    find_text(&driver, "hovered true");
    driver.perform(surface, NativeAction::Hover(false));
    driver.pump(SETTLE);
    find_text(&driver, "hovered false");
}

/// A clickable surface takes the primary button only, and every primary
/// click is a `Clicked`: GTK counts a rapid second press as press 2 of a
/// sequence, and that is a click too.
fn every_primary_click_on_a_surface_is_clicked() {
    let mut driver = boot(apps::surface());
    let surface = only(&driver, WidgetKind::Surface);
    let widget = driver.native_widget(surface).expect("surface");
    let gesture = widget
        .observe_controllers()
        .into_iter()
        .filter_map(|c| c.ok()?.downcast::<gtk4::GestureClick>().ok())
        .next()
        .expect("a GestureClick on the surface");
    assert_eq!(
        gesture.button(),
        gtk4::gdk::BUTTON_PRIMARY,
        "the primary button, and only it"
    );
    let presses = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = presses.clone();
    gesture.connect_pressed(move |_, n, _, _| seen.borrow_mut().push(n));
    park_pointer();
    driver.pump(SETTLE);
    driver.clear_events();
    // Two driver clicks in quick succession: GTK delivers them as a double
    // click, presses 1 and 2 of one sequence.
    driver.perform(surface, NativeAction::Click);
    driver.perform(surface, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(
        *presses.borrow(),
        vec![1, 2],
        "a double click, as GTK counts"
    );
    let (_, others) = split_hovers(driver.events());
    assert_eq!(
        others,
        vec![
            Event::Clicked { id: surface },
            Event::Clicked { id: surface }
        ]
    );
    find_text(&driver, "clicks 2");
    park_pointer();
}

/// A driver click is delivered by GTK, not by emitting the gesture's
/// signals: a gesture GTK would not run (propagation phase `None`) gets
/// nothing, and one in the capture phase runs as in the bubble phase.
fn driver_click_goes_through_gtk_event_delivery() {
    park_pointer();
    let mut driver = boot(apps::surface());
    let surface = only(&driver, WidgetKind::Surface);
    let gesture = driver
        .native_widget(surface)
        .expect("surface")
        .observe_controllers()
        .into_iter()
        .filter_map(|c| c.ok()?.downcast::<gtk4::GestureClick>().ok())
        .next()
        .expect("a GestureClick on the surface");
    let clicks = |driver: &GtkTestDriver| {
        driver
            .events()
            .into_iter()
            .filter(|e| matches!(e, Event::Clicked { .. }))
            .count()
    };
    for (phase, expected) in [
        (gtk4::PropagationPhase::None, 0),
        (gtk4::PropagationPhase::Capture, 1),
        (gtk4::PropagationPhase::Bubble, 1),
    ] {
        gesture.set_propagation_phase(phase);
        driver.clear_events();
        driver.perform(surface, NativeAction::Click);
        driver.pump(SETTLE);
        assert_eq!(clicks(&driver), expected, "{phase:?}");
        // Past the double-click time, so each click starts a sequence.
        park_pointer();
        driver.pump(Duration::from_millis(600));
    }
    find_text(&driver, "clicks 2");
}

/// Hover changes, and the other events in order.
fn split_hovers(events: Vec<Event>) -> (Vec<Event>, Vec<Event>) {
    events
        .into_iter()
        .partition(|e| matches!(e, Event::HoverChanged { .. }))
}

fn surface_border_does_not_shift_children() {
    let driver = boot(apps::surface());
    let surface = only(&driver, WidgetKind::Surface);
    let label = find_text(&driver, "clicks 0");
    let root = driver
        .window(WindowId(1))
        .and_then(|w| w.child())
        .expect("root canvas");
    let bounds = |id| {
        driver
            .native_widget(id)
            .and_then(|w| w.compute_bounds(&root))
            .expect("bounds")
    };
    let (outer, inner) = (bounds(surface), bounds(label));
    let frame = driver.frame(label).expect("label frame");
    // The 4px border is painted inside the surface's bounds; the child
    // sits at its frame (the 10px padding), not 14px in.
    assert_eq!(inner.x() - outer.x(), frame.x);
    assert_eq!(inner.y() - outer.y(), frame.y);
    assert_eq!(frame.x, 10.0);
    assert_allocations_exact(&driver);
}

/// The stylesheet pads a label, and the core is told by how much: the text,
/// not the padding, stands at the edge of the control under it.
fn a_labels_text_starts_at_its_columns_edge() {
    let driver = boot(apps::label_over_button());
    let root = driver
        .window(WindowId(1))
        .and_then(|w| w.child())
        .expect("root canvas");
    let label = driver
        .native_widget(find_text(&driver, "Name"))
        .and_downcast::<gtk4::Label>()
        .expect("a label");
    // A widget's coordinates start inside its padding, and the layout's
    // offset is from there.
    let text = label
        .compute_point(&root, &gtk4::graphene::Point::zero())
        .expect("in the window")
        .x()
        + label.layout_offsets().0 as f32;
    let button = driver.frame(only(&driver, WidgetKind::Button));
    let edge = button.expect("button frame").x;
    assert!((text - edge).abs() <= 0.5, "text at {text}, edge at {edge}");
    assert_allocations_exact(&driver);
}

fn appearance_reports(driver: &GtkTestDriver) -> Vec<(WindowId, Appearance)> {
    driver
        .events()
        .into_iter()
        .filter_map(|e| match e {
            Event::WindowAppearanceChanged { window, appearance } => Some((window, appearance)),
            _ => None,
        })
        .collect()
}

fn window_appearance_is_reported_at_startup() {
    let driver = boot(apps::plain());
    let caps = driver.capabilities();
    assert!(caps.window_appearance_reports);
    // One appearance for the whole process: no per-window override.
    assert!(!caps.window_appearance_override);
    let reports = appearance_reports(&driver);
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(reports[0].0, WindowId(1));
}

fn window_appearance_follows_the_system() {
    let mut driver = boot(apps::plain());
    driver.clear_events();
    driver.simulate_system_appearance(Some(Appearance::Dark));
    driver.pump(SETTLE);
    assert_eq!(
        appearance_reports(&driver),
        vec![(WindowId(1), Appearance::Dark)]
    );
    assert!(driver.renders_dark());
    driver.clear_events();
    driver.simulate_system_appearance(Some(Appearance::Dark));
    assert_eq!(appearance_reports(&driver), vec![], "no repeat report");
    driver.simulate_system_appearance(Some(Appearance::Light));
    assert_eq!(
        appearance_reports(&driver),
        vec![(WindowId(1), Appearance::Light)]
    );
    assert!(!driver.renders_dark());
}

fn window_appearance_follows_a_dark_theme() {
    let settings = gtk4::Settings::default().expect("settings");
    let mut driver = boot(apps::plain());
    // Read after booting: libadwaita sets its own theme name when it
    // starts, and putting back the one from before breaks its stylesheet
    // for the tests that follow.
    let original = settings.gtk_theme_name();
    // No portal preference, so the theme decides.
    driver.simulate_system_appearance(None);
    driver.clear_events();
    settings.set_gtk_theme_name(Some("Adwaita-dark"));
    driver.pump(SETTLE);
    let reports = appearance_reports(&driver);
    let rendered_dark = driver.renders_dark();
    settings.set_gtk_theme_name(original.as_deref());
    driver.pump(SETTLE);
    if GtkTestDriver::uses_libadwaita() {
        // libadwaita loads its own stylesheet whatever the theme name: the
        // window stays light, and says so.
        assert_eq!(reports, vec![], "libadwaita ignores the theme name");
        assert!(!rendered_dark);
        return;
    }
    assert_eq!(reports, vec![(WindowId(1), Appearance::Dark)]);
    assert_eq!(
        appearance_reports(&driver).last(),
        Some(&(WindowId(1), Appearance::Light)),
        "back to light with the light theme"
    );
}

/// GTK 4.20's own colour-scheme setting.
const COLOR_SCHEME: &str = "gtk-interface-color-scheme";

fn set_color_scheme(settings: &gtk4::Settings, nick: &str) {
    let current = settings.property_value(COLOR_SCHEME);
    let class = gtk4::glib::EnumClass::with_type(current.type_()).expect("enum");
    let value = class.to_value_by_nick(nick).expect(nick);
    settings.set_property_from_value(COLOR_SCHEME, &value);
}

/// Without a portal, GTK 4.20+ carries the desktop's colour scheme in
/// `gtk-interface-color-scheme`; a change there is a system change
/// (without libadwaita, whose style manager owns the setting).
fn window_appearance_follows_the_gtk_color_scheme() {
    let settings = gtk4::Settings::default().expect("settings");
    if settings.find_property(COLOR_SCHEME).is_none() {
        println!(
            "    GTK {}.{} has no {COLOR_SCHEME} (GTK 4.20+): nothing to check",
            gtk4::major_version(),
            gtk4::minor_version()
        );
        return;
    }
    let original = settings.property_value(COLOR_SCHEME);
    let mut driver = boot(apps::plain());
    // No portal preference.
    driver.simulate_system_appearance(None);
    driver.clear_events();
    set_color_scheme(&settings, "dark");
    driver.pump(SETTLE);
    let dark = appearance_reports(&driver);
    let rendered_dark = driver.renders_dark();
    set_color_scheme(&settings, "light");
    driver.pump(SETTLE);
    let light = appearance_reports(&driver);
    drop(driver);
    settings.set_property_from_value(COLOR_SCHEME, &original);
    if GtkTestDriver::uses_libadwaita() {
        // libadwaita's style manager owns the setting: it writes the scheme
        // it renders there, overwriting any other write on its next style
        // change, so a write there is no system change (the manager reads
        // the system's preference from the portal itself; `native_adw_env`
        // checks that its preference stands).
        assert_eq!(
            dark,
            vec![],
            "the style manager's setting, not the system's"
        );
        assert!(!rendered_dark, "the style manager's light stands");
        assert_eq!(light, vec![]);
        return;
    }
    assert_eq!(dark, vec![(WindowId(1), Appearance::Dark)]);
    assert!(rendered_dark, "renders dark");
    assert_eq!(light.last(), Some(&(WindowId(1), Appearance::Light)));
}

fn window_appearance_override_applies_app_wide() {
    let mut driver = boot(apps::dark_window());
    assert_eq!(
        appearance_reports(&driver),
        vec![(WindowId(1), Appearance::Dark)]
    );
    assert!(driver.renders_dark());
    // The override wins over the system preference.
    driver.clear_events();
    driver.simulate_system_appearance(Some(Appearance::Light));
    assert_eq!(appearance_reports(&driver), vec![]);
    assert!(driver.renders_dark());
}

/// A report handler that changes the effective appearance (an override set
/// in response to a report) must not leave any window with a stale report.
fn window_appearance_reports_stay_coherent_after_a_reactive_override() {
    let mut driver = boot(apps::reactive_override());
    find_text(&driver, "window 2 Light");
    driver.simulate_system_appearance(Some(Appearance::Dark));
    driver.pump(SETTLE);
    // Every report since startup: a window's last one is what it shows.
    let reports = appearance_reports(&driver);
    let last = |window| {
        reports
            .iter()
            .filter(|(w, _)| *w == window)
            .map(|(_, a)| *a)
            .next_back()
    };
    // Window 1's override wins app-wide; every window ends on it.
    assert!(!driver.renders_dark(), "GTK renders light");
    assert_eq!(last(WindowId(1)), Some(Appearance::Light), "{reports:?}");
    assert_eq!(last(WindowId(2)), Some(Appearance::Light), "{reports:?}");
    find_text(&driver, "window 2 Light");
}

/// A report handler that keeps flipping the override is cut off after a
/// bounded number of reports, but GTK still renders the last appearance
/// requested, never an older one.
fn window_appearance_renders_the_last_request_when_reports_never_settle() {
    // 8 flips: exactly the per-window bound, so the last flip lands as the
    // bound is reached.
    for flips in [8, 9, 3] {
        let armed = Rc::new(Cell::new(false));
        let last = Rc::new(Cell::new(None));
        let mut driver = boot(apps::flipping_override(flips, armed.clone(), last.clone()));
        driver.simulate_system_appearance(Some(Appearance::Light));
        driver.pump(SETTLE);
        armed.set(true);
        driver.simulate_system_appearance(Some(Appearance::Dark));
        driver.pump(SETTLE);
        let last = last.get().expect("the handler requested an override");
        assert_eq!(
            driver.renders_dark(),
            last == aluminium_core::WindowAppearance::Dark,
            "{flips} flips: GTK must render the last request, {last:?}"
        );
    }
}

/// One step of the scripted form, for both backends.
struct Step {
    kind: WidgetKind,
    /// For kinds with more than one instance (the form has one button).
    text: Option<&'static str>,
    action: NativeAction,
}

fn script() -> Vec<Step> {
    let step = |kind, action| Step {
        kind,
        text: None,
        action,
    };
    vec![
        step(WidgetKind::TextInput, NativeAction::SetText("Ada".into())),
        step(WidgetKind::TextInput, NativeAction::Submit),
        step(
            WidgetKind::SecureInput,
            NativeAction::SetText("hunter2".into()),
        ),
        step(WidgetKind::Checkbox, NativeAction::Toggle),
        Step {
            kind: WidgetKind::Button,
            text: Some("Submit"),
            action: NativeAction::Click,
        },
        step(WidgetKind::Slider, NativeAction::SetValue(70.0)),
        step(WidgetKind::Select, NativeAction::Select(2)),
        step(WidgetKind::RadioGroup, NativeAction::Select(0)),
        step(WidgetKind::Switch, NativeAction::Toggle),
        step(WidgetKind::NumberInput, NativeAction::Step(true)),
        step(WidgetKind::NumberInput, NativeAction::SetValue(7.25)),
        step(WidgetKind::NumberInput, NativeAction::SetValue(42.0)),
        step(WidgetKind::TextArea, NativeAction::SetText("a note".into())),
    ]
}

fn headless_target(headless: &HeadlessUi, step: &Step) -> WidgetId {
    match step.text {
        Some(text) => headless.find_by_text(text).expect("headless widget"),
        None => headless.only(step.kind),
    }
}

fn perform_headless(headless: &mut HeadlessUi, id: WidgetId, action: &NativeAction) {
    match action {
        NativeAction::SetText(text) => headless.type_text(id, text),
        NativeAction::Submit => headless.submit(id),
        NativeAction::Click => headless.click_id(id),
        NativeAction::Toggle => match headless.widget(id).kind {
            WidgetKind::Switch => headless.flip(id),
            _ => {
                let label = headless.widget(id).text.clone();
                headless.toggle(&label)
            }
        },
        NativeAction::SetValue(value) => match headless.widget(id).kind {
            WidgetKind::NumberInput => headless.commit_number(id, *value),
            _ => headless.set_slider(id, *value),
        },
        NativeAction::Step(up) => headless.spin(id, *up),
        NativeAction::Select(index) => headless.select(id, *index),
        other => panic!("no headless equivalent for {other:?}"),
    }
}

/// Compare every widget's native snapshot with the headless widget.
fn assert_matches_headless(
    driver: &GtkTestDriver,
    headless: &HeadlessUi,
    frames: bool,
    when: &str,
) {
    let ids: Vec<WidgetId> = driver.widgets().into_iter().map(|(id, _)| id).collect();
    let mut headless_ids: Vec<WidgetId> = headless.widgets.keys().copied().collect();
    headless_ids.sort();
    assert_eq!(ids, headless_ids, "{when}: same widgets");
    for id in ids {
        let native: WidgetSnapshot = driver.snapshot(id).expect("snapshot");
        let fake = headless.widget(id);
        let context = format!("{when}: {id} {:?}", fake.kind);
        assert_eq!(native.kind, fake.kind, "{context}");
        if frames {
            assert_eq!(native.frame, fake.frame, "{context}: frame");
        }
        assert_eq!(native.enabled, fake.enabled, "{context}: enabled");
        match fake.kind {
            WidgetKind::Label
            | WidgetKind::Button
            | WidgetKind::Checkbox
            | WidgetKind::TextInput
            | WidgetKind::SecureInput
            | WidgetKind::TextArea => {
                assert_eq!(
                    native.text.as_deref(),
                    Some(fake.text.as_str()),
                    "{context}: text"
                )
            }
            _ => {}
        }
        match fake.kind {
            WidgetKind::Checkbox | WidgetKind::Switch => {
                assert_eq!(native.checked, Some(fake.checked), "{context}: checked")
            }
            WidgetKind::Slider | WidgetKind::NumberInput | WidgetKind::ProgressBar => {
                let value = native.value.expect("value");
                assert!(
                    (value - fake.value).abs() < 1e-9,
                    "{context}: value {value} != {}",
                    fake.value
                );
            }
            WidgetKind::Select | WidgetKind::RadioGroup => {
                assert_eq!(native.selected, Some(fake.selected), "{context}: selected")
            }
            _ => {}
        }
    }
}

fn run_script(mut driver: GtkTestDriver, frames: bool) {
    driver.pump(SETTLE);
    let mut headless = HeadlessUi::new(apps::form());
    assert_matches_headless(&driver, &headless, frames, "initial");
    for (index, step) in script().into_iter().enumerate() {
        let id = headless_target(&headless, &step);
        let when = format!("step {index} {:?} {:?}", step.kind, step.action);
        driver.perform(id, step.action.clone());
        driver.pump(SETTLE);
        perform_headless(&mut headless, id, &step.action);
        assert_matches_headless(&driver, &headless, frames, &when);
        assert_allocations_exact(&driver);
    }
    // The script reached every echo label.
    find_text(&driver, "Hello, Ada");
    find_text(&driver, "Submitted 2 times");
    find_text(&driver, "fruit 2 size 0 qty 10 notify true notes 6");
}

/// With the headless heuristic measurer, the GTK backend must produce the
/// same native tree as headless, frames included.
fn scripted_form_snapshots_equal_headless() {
    let driver = GtkTestDriver::with_measurer(apps::form(), HeuristicMeasurer).expect("driver");
    run_script(driver, true);
}

/// With Pango measuring, frames differ from the heuristic, but every piece
/// of widget state still matches.
fn scripted_form_state_equals_headless_with_pango() {
    let driver = GtkTestDriver::new(apps::form()).expect("driver");
    run_script(driver, false);
}

fn number_input_contract() {
    let mut driver = boot(apps::form());
    let id = only(&driver, WidgetKind::NumberInput);
    let spin = driver
        .native_widget(id)
        .and_then(|w| w.downcast::<gtk4::SpinButton>().ok())
        .expect("GtkSpinButton");
    assert_eq!(spin.text(), "2");
    assert_eq!(spin.digits(), 1, "digits follow the 0.5 step");
    assert_eq!(spin.update_policy(), gtk4::SpinButtonUpdatePolicy::Always);

    driver.clear_events();
    driver.perform(id, NativeAction::Step(true));
    driver.pump(SETTLE);
    assert_eq!(
        driver.events(),
        vec![Event::ValueChanged { id, value: 2.5 }]
    );
    assert_eq!(spin.text(), "2.5");

    // Unparseable text reverts silently.
    driver.clear_events();
    spin.set_text("abc");
    spin.update();
    driver.pump(SETTLE);
    assert_eq!(driver.events(), vec![]);
    assert_eq!(spin.text(), "2.5");

    // Out of range clamps and commits.
    spin.set_text("42");
    spin.update();
    driver.pump(SETTLE);
    assert_eq!(
        driver.events(),
        vec![Event::ValueChanged { id, value: 10.0 }]
    );
    assert_eq!(spin.text(), "10");

    // A decimal comma parses.
    driver.clear_events();
    spin.set_text("3,5");
    spin.update();
    driver.pump(SETTLE);
    assert_eq!(
        driver.events(),
        vec![Event::ValueChanged { id, value: 3.5 }]
    );
    assert_eq!(spin.text(), "3.5");
}

/// Every action on a disabled control is a no-op: no event, no change.
fn driver_does_not_operate_disabled_controls() {
    let mut driver = boot(apps::disabled_controls());
    for (id, kind) in driver.widgets() {
        let actions: Vec<NativeAction> = match kind {
            WidgetKind::Button => vec![NativeAction::Click],
            WidgetKind::Checkbox | WidgetKind::Switch => vec![NativeAction::Toggle],
            WidgetKind::TextInput | WidgetKind::SecureInput => {
                vec![NativeAction::SetText("typed".into()), NativeAction::Submit]
            }
            WidgetKind::TextArea => vec![NativeAction::SetText("typed".into())],
            WidgetKind::Slider => vec![NativeAction::SetValue(5.0)],
            WidgetKind::NumberInput => {
                vec![NativeAction::SetValue(5.0), NativeAction::Step(true)]
            }
            WidgetKind::Select | WidgetKind::RadioGroup => vec![NativeAction::Select(1)],
            _ => continue,
        };
        let before = driver.snapshot(id).expect("snapshot");
        assert!(!before.enabled, "{id} {kind:?} is disabled");
        for action in actions.into_iter().chain([NativeAction::Focus]) {
            driver.clear_events();
            driver.perform(id, action.clone());
            driver.pump(SETTLE);
            assert_eq!(driver.events(), vec![], "{id} {kind:?} {action:?}");
            assert_eq!(
                driver.snapshot(id).as_ref(),
                Some(&before),
                "{id} {kind:?} {action:?} changed it"
            );
        }
    }

    // The form's Submit button, before "I agree" is checked.
    let mut driver = boot(apps::form());
    let submit = find_text(&driver, "Submit");
    assert!(!driver.snapshot(submit).expect("snapshot").enabled);
    driver.clear_events();
    driver.perform(submit, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(driver.events(), vec![]);
    find_text(&driver, "Submitted 0 times");
}

fn spin_button(driver: &GtkTestDriver, id: WidgetId) -> gtk4::SpinButton {
    driver
        .native_widget(id)
        .and_then(|w| w.downcast::<gtk4::SpinButton>().ok())
        .expect("GtkSpinButton")
}

/// A number input commits a typed value exactly (never moved onto the
/// step grid), shows exactly the value it holds, and a commit with no edit
/// changes nothing.
fn number_input_displays_exactly_what_it_commits() {
    let mut driver = boot(apps::precise_numbers());
    let inputs = all_of(&driver, WidgetKind::NumberInput);
    let (fine, coarse) = (inputs[0], inputs[1]);
    let spin = spin_button(&driver, fine);

    // Typed and committed (Enter or focus-out).
    driver.clear_events();
    spin.set_text("0.1234567");
    spin.update();
    driver.pump(SETTLE);
    assert_eq!(
        driver.events(),
        vec![Event::ValueChanged {
            id: fine,
            value: 0.1234567
        }]
    );
    assert_eq!(spin.text(), "0.1234567", "shows what it committed");

    // Committed again with no edit: the value stays.
    driver.clear_events();
    spin.update();
    driver.pump(SETTLE);
    assert_eq!(driver.events(), vec![], "a re-commit is not a change");
    assert_eq!(driver.snapshot(fine).and_then(|s| s.value), Some(0.1234567));

    // More decimals than the step: kept exactly, and shown.
    spin.set_text("0.123456789");
    spin.update();
    driver.pump(SETTLE);
    assert_eq!(
        driver.events(),
        vec![Event::ValueChanged {
            id: fine,
            value: 0.123456789
        }]
    );
    assert_eq!(spin.text(), "0.123456789");

    // The driver types the same way.
    driver.clear_events();
    driver.perform(fine, NativeAction::SetValue(0.7654321));
    driver.pump(SETTLE);
    assert_eq!(
        driver.events(),
        vec![Event::ValueChanged {
            id: fine,
            value: 0.7654321
        }]
    );
    assert_eq!(spin.text(), "0.7654321");

    // A value the app set with more decimals than the step is shown in
    // full and survives a commit with no edit.
    let coarse_spin = spin_button(&driver, coarse);
    assert_eq!(coarse_spin.text(), "0.123456789");
    driver.clear_events();
    coarse_spin.update();
    driver.pump(SETTLE);
    assert_eq!(driver.events(), vec![]);
    assert_eq!(
        driver.snapshot(coarse).and_then(|s| s.value),
        Some(0.123456789)
    );
}

fn number_values(driver: &GtkTestDriver, id: WidgetId) -> Vec<f64> {
    driver
        .events()
        .into_iter()
        .filter_map(|e| match e {
            Event::ValueChanged { id: changed, value } if changed == id => Some(value),
            _ => None,
        })
        .collect()
}

/// Every [`apps::NUMBER_CASES`] row typed into a real number input and
/// stepped with the arrows, against `HeadlessUi` doing the same. Commits
/// are identical: clamped, never moved onto the step grid. Steps move by
/// the step and differ from the reference at most by the binary noise it
/// keeps. The field always shows exactly the stored value.
fn number_inputs_commit_and_step_like_the_reference_backend() {
    let mut driver = boot(apps::number_cases());
    let mut headless = HeadlessUi::new(apps::number_cases());
    let ids = all_of(&driver, WidgetKind::NumberInput);
    let close = |ours: f64, reference: f64| {
        ours == reference || (ours - reference).abs() <= 1e-12 * reference.abs().max(1.0)
    };
    for (n, &(typed, min, max, step)) in apps::NUMBER_CASES.iter().enumerate() {
        let id = ids[n];
        let case = format!("typed {typed} into [{min}, {max}] step {step}");
        let shown = |driver: &GtkTestDriver| spin_button(driver, id).text().to_string();
        let held =
            |driver: &GtkTestDriver| driver.snapshot(id).and_then(|s| s.value).expect("value");
        let before = held(&driver);
        driver.clear_events();
        driver.perform(id, NativeAction::SetValue(typed));
        driver.pump(SETTLE);
        headless.commit_number(id, typed);
        let reference = headless.widget(id).value;
        assert_eq!(held(&driver), reference, "{case}");
        assert_eq!(
            shown(&driver).parse::<f64>(),
            Ok(reference),
            "{case}: shown {:?}",
            shown(&driver)
        );
        let expected = if reference == before {
            vec![]
        } else {
            vec![reference]
        };
        assert_eq!(number_values(&driver, id), expected, "{case}");

        for up in [true, true, false, false, false] {
            let before = held(&driver);
            driver.clear_events();
            driver.perform(id, NativeAction::Step(up));
            driver.pump(SETTLE);
            headless.spin(id, up);
            let reference = headless.widget(id).value;
            let now = held(&driver);
            let direction = if up { "up" } else { "down" };
            assert!(
                close(now, reference),
                "{case}: step {direction} from {before}: {now} vs reference {reference}"
            );
            assert_eq!(
                shown(&driver).parse::<f64>(),
                Ok(now),
                "{case}: shows its value"
            );
            let expected = if now == before { vec![] } else { vec![now] };
            assert_eq!(
                number_values(&driver, id),
                expected,
                "{case}: step {direction}"
            );
            if now != reference {
                // Continue from the de-noised value.
                headless.commit_number(id, now);
            }
        }
    }
}

fn radio_rows_follow_the_contract_pitch() {
    let driver = boot(apps::form());
    let id = only(&driver, WidgetKind::RadioGroup);
    let frame = driver.frame(id).expect("frame");
    let canvas = driver.native_widget(id).expect("canvas");
    let rows: Vec<gtk4::Widget> =
        std::iter::successors(canvas.first_child(), |w| w.next_sibling()).collect();
    assert_eq!(rows.len(), 3);
    // The core sized the frame as 3 lines and 2 gaps.
    let gap = aluminium_core::layout::RADIO_ROW_GAP;
    let line = (frame.height - 2.0 * gap) / 3.0;
    for (index, row) in rows.iter().enumerate() {
        #[allow(deprecated)]
        let allocation = row.allocation();
        let (_, natural_h, _, _) = row.measure(gtk4::Orientation::Vertical, -1);
        let (_, natural_w, _, _) = row.measure(gtk4::Orientation::Horizontal, -1);
        let top = index as f32 * (line + gap) + ((line - natural_h as f32) / 2.0).round();
        assert_eq!(allocation.x(), 0, "row {index} is left-aligned");
        assert_eq!(allocation.y() as f32, top, "row {index} pitch");
        assert_eq!(allocation.height(), natural_h, "row {index} natural height");
        assert_eq!(allocation.width(), natural_w, "row {index} natural width");
    }
}

fn switch_is_centred_at_natural_size() {
    let driver = boot(apps::form());
    let id = only(&driver, WidgetKind::Switch);
    let frame = driver.frame(id).expect("frame");
    let wrapper = driver.native_widget(id).expect("wrapper");
    let switch = wrapper.first_child().expect("switch");
    assert!(switch.is::<gtk4::Switch>());
    let (_, w, _, _) = switch.measure(gtk4::Orientation::Horizontal, -1);
    let (_, h, _, _) = switch.measure(gtk4::Orientation::Vertical, -1);
    #[allow(deprecated)]
    let allocation = switch.allocation();
    assert_eq!((allocation.width(), allocation.height()), (w, h));
    assert_eq!(
        allocation.x() as f32,
        ((frame.width - w as f32) / 2.0).round()
    );
    assert_eq!(
        allocation.y() as f32,
        ((frame.height - h as f32) / 2.0).round()
    );
}

/// A slider keeps the frame's width and its own natural height, centred,
/// so the theme's padding never collapses the trough.
fn slider_is_centred_at_natural_height() {
    let driver = boot(apps::form());
    let id = only(&driver, WidgetKind::Slider);
    let frame = driver.frame(id).expect("frame");
    let wrapper = driver.native_widget(id).expect("wrapper");
    let scale = wrapper.first_child().expect("scale");
    assert!(scale.is::<gtk4::Scale>());
    let (_, h, _, _) = scale.measure(gtk4::Orientation::Vertical, frame.width as i32);
    #[allow(deprecated)]
    let allocation = scale.allocation();
    assert_eq!(allocation.x(), 0);
    assert_eq!(allocation.width() as f32, frame.width);
    assert_eq!(allocation.height(), h);
    assert_eq!(
        allocation.y() as f32,
        ((frame.height - h as f32) / 2.0).round()
    );
}

/// The pointer reaches a widget only inside its frame, as painting does:
/// the slider's GtkScale is taller than its frame, and the overflow above
/// and below must not take clicks.
fn hit_testing_respects_the_frame_clip() {
    let driver = boot(apps::form());
    let slider = only(&driver, WidgetKind::Slider);
    let frame = driver.frame(slider).expect("frame");
    let x = f64::from(frame.x + frame.width / 2.0);
    let (top, bottom) = (f64::from(frame.y), f64::from(frame.y + frame.height));
    let pick = |y| driver.pick(WindowId(1), x, y);
    assert_eq!(pick((top + bottom) / 2.0), Some(slider), "inside the frame");
    assert_ne!(pick(top - 2.0), Some(slider), "2px above the frame");
    assert_ne!(pick(bottom + 2.0), Some(slider), "2px below the frame");
    // Every widget is reachable at its frame's centre unless a later
    // sibling or a child covers it.
    let label = find_text(&driver, "Sign up");
    let frame = driver.frame(label).expect("frame");
    assert_eq!(
        driver.pick(
            WindowId(1),
            f64::from(frame.x + frame.width / 2.0),
            f64::from(frame.y + frame.height / 2.0)
        ),
        Some(label)
    );
}

fn secure_input_is_a_password_entry() {
    let driver = boot(apps::form());
    let id = only(&driver, WidgetKind::SecureInput);
    let widget = driver.native_widget(id).expect("widget");
    let entry = widget
        .downcast::<gtk4::PasswordEntry>()
        .expect("GtkPasswordEntry");
    assert_eq!(entry.placeholder_text().as_deref(), Some("Password"));
}

fn file_dialog_completes_exactly_once() {
    let mut driver = boot(apps::file_dialog());
    assert!(driver.capabilities().file_dialogs);
    let button = find_text(&driver, "Open…");
    driver.clear_events();
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(driver.open_file_dialogs(), 1, "a native panel is open");
    driver.cancel_file_dialogs();
    driver.pump(SETTLE);
    let completions: Vec<Event> = driver
        .events()
        .into_iter()
        .filter(|e| matches!(e, Event::FileDialogFinished(_)))
        .collect();
    assert_eq!(
        completions,
        vec![Event::FileDialogFinished(
            aluminium_core::protocol::FileDialogResult::cancelled(1)
        )]
    );
    assert_eq!(driver.open_file_dialogs(), 0);
    find_text(&driver, "result cancelled");
}

/// Dropping the driver closes its windows through the core while the
/// native widgets still exist, so window cleanups run, and no native
/// callback from the teardown (here the `leave` GTK emits when the hovered
/// surface is unparented) reaches the core.
fn dropping_the_driver_closes_windows_through_the_core() {
    let cleanups = Rc::new(Cell::new(0));
    let driver = boot(apps::hover_cleanup(cleanups.clone()));
    let mut driver = driver;
    let surface = only(&driver, WidgetKind::Surface);
    move_pointer_to(&driver, surface);
    driver.pump(SETTLE);
    // Precondition: the real pointer is over the surface.
    assert!(
        driver.events().contains(&Event::HoverChanged {
            id: surface,
            hovered: true
        }),
        "the X pointer should start over the surface: {:?}",
        driver.events()
    );
    find_text(&driver, "hovered true");
    drop(driver);
    park_pointer();
    assert_eq!(cleanups.get(), 1, "the window's on_cleanup ran once");
}

/// The title [`apps::file_dialog`] gives its panel.
const PANEL_TITLE: &str = "Pick a picture";

/// File panels GTK is showing (its own chooser: there is no portal here).
fn visible_panels() -> usize {
    gtk4::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk4::Window>().ok())
        .filter(|w| w.is_visible() && w.title().as_deref() == Some(PANEL_TITLE))
        .count()
}

fn file_dialog_completions(driver: &GtkTestDriver) -> Vec<Event> {
    driver
        .events()
        .into_iter()
        .filter(|e| matches!(e, Event::FileDialogFinished(_)))
        .collect()
}

/// Closing a window cancels its pending panel: the panel leaves the
/// screen and its request completes exactly once, with no path.
fn file_dialog_is_cancelled_when_its_window_closes() {
    let mut driver = boot(apps::file_dialog_two_windows());
    let button = find_text(&driver, "Open…");
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(driver.open_file_dialogs(), 1);
    assert_eq!(visible_panels(), 1, "the panel is on screen");
    driver.clear_events();
    driver.close_as_the_app(WindowId(1));
    driver.pump(SETTLE);
    assert!(driver.window(WindowId(1)).is_none(), "window 1 closed");
    assert!(driver.window(WindowId(2)).is_some(), "window 2 stays");
    assert_eq!(visible_panels(), 0, "the panel left with its window");
    assert_eq!(driver.open_file_dialogs(), 0);
    assert_eq!(
        file_dialog_completions(&driver),
        vec![Event::FileDialogFinished(
            aluminium_core::protocol::FileDialogResult::cancelled(1)
        )]
    );
}

/// Dropping the driver takes an open panel down with its window.
fn file_dialog_is_cancelled_when_the_driver_drops() {
    let mut driver = boot(apps::file_dialog());
    let button = find_text(&driver, "Open…");
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(visible_panels(), 1, "the panel is on screen");
    drop(driver);
    let context = gtk4::glib::MainContext::default();
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_millis(500) {
        context.iteration(false);
    }
    assert_eq!(visible_panels(), 0, "no panel outlives the driver");
}

fn smoke_hook_quits() {
    std::env::set_var("ALUMINIUM_SMOKE_MS", "200");
    let mut driver = GtkTestDriver::new(apps::plain()).expect("driver");
    std::env::remove_var("ALUMINIUM_SMOKE_MS");
    assert!(driver.capabilities().timers);
    for _ in 0..20 {
        driver.pump(Duration::from_millis(100));
        if driver.is_quit() {
            break;
        }
    }
    assert!(
        driver.is_quit(),
        "the smoke tick closed the window and quit"
    );
    assert!(driver
        .events()
        .iter()
        .any(|e| matches!(e, Event::Tick { .. })));
}

fn invalid_application_id_is_a_setup_error() {
    let result = apps::plain().run_with(GtkBackend::new().application_id("not a valid id"));
    assert!(matches!(result, Err(AluError::Setup(_))), "{result:?}");
}

/// The real backend path: `GtkApplication`, the smoke hook, and the
/// per-frame allocation check, which fails the run on any mismatch.
fn backend_run_gallery_with_frame_check() {
    std::env::set_var("ALUMINIUM_SMOKE_MS", "1500");
    std::env::set_var(CHECK_FRAMES_ENV, "1");
    let result =
        apps::gallery().run_with(GtkBackend::new().application_id("dev.aluminium.NativeTests"));
    std::env::remove_var("ALUMINIUM_SMOKE_MS");
    std::env::remove_var(CHECK_FRAMES_ENV);
    assert!(result.is_ok(), "{result:?}");
}

/// Not an assertion: lists the gallery widgets whose core frame is smaller
/// than GTK's minimum for the control, which the canvas clips. The core's
/// intrinsic sizes are AppKit constants until `PlatformMetrics` (WS-2
/// Phase A, implemented for GTK in WS-6 Phase B) replaces them.
fn report_frames_below_gtk_minimums() {
    let driver = boot(apps::gallery());
    let mut below = 0;
    for (id, kind) in driver.widgets() {
        let widget = driver.native_widget(id).expect("widget");
        let frame = driver.frame(id).expect("frame");
        let (min_w, nat_w, _, _) = widget.measure(gtk4::Orientation::Horizontal, -1);
        let (min_h, nat_h, _, _) = widget.measure(gtk4::Orientation::Vertical, frame.width as i32);
        if (min_w as f32) > frame.width || (min_h as f32) > frame.height {
            below += 1;
            println!(
                "    {id} {kind:?}: frame {}x{}, GTK minimum {min_w}x{min_h}, natural {nat_w}x{nat_h}",
                frame.width, frame.height
            );
        }
    }
    println!("    {below} widgets have frames below their GTK minimum");
}
