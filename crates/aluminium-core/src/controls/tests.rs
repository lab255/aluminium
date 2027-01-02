//! Headless tests for the themed tier (WS-2 Phase B acceptance).

use std::cell::Cell;
use std::rc::Rc;

use super::{resolve_tier, ControlKind, Segmented, Tier};
use crate::app::{App, Window};
use crate::headless::{headless_capabilities, HeadlessUi};
use crate::protocol::{
    AccessibilityRole, Capabilities, Key, Modifiers, NativeParent, PointerButton, WidgetId,
    WidgetKind,
};
use crate::reactive::signal;
use crate::theme::{ControlStyle, ThemeScope};
use crate::view::{
    Button, Checkbox, Column, ProgressBar, RadioGroup, Select, Slider, Switch, Text, TextInput,
    View,
};

pub(super) fn ui(view: impl Fn() -> View + 'static) -> HeadlessUi {
    HeadlessUi::new(App::new().window(Window::new("t", view)))
}

/// Headless metrics reporting `platform`'s idiom.
pub(super) struct PlatformAs(pub crate::theme::Platform);

impl crate::metrics::PlatformMetrics for PlatformAs {
    fn control_metrics(
        &self,
        kind: WidgetKind,
        size: crate::protocol::ControlSize,
    ) -> crate::metrics::ControlMetrics {
        crate::metrics::DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> crate::protocol::TextStyle {
        crate::metrics::DefaultMetrics.body_font()
    }
    fn system_color(
        &self,
        color: crate::protocol::SystemColor,
        appearance: crate::protocol::Appearance,
    ) -> crate::protocol::Rgba {
        crate::metrics::DefaultMetrics.system_color(color, appearance)
    }
    fn platform(&self) -> crate::theme::Platform {
        self.0
    }
}

pub(super) fn ui_on(
    platform: crate::theme::Platform,
    view: impl Fn() -> View + 'static,
) -> HeadlessUi {
    HeadlessUi::with_metrics(
        App::new().window(Window::new("t", view)),
        PlatformAs(platform),
    )
}

pub(super) fn ui_with(caps: Capabilities, view: impl Fn() -> View + 'static) -> HeadlessUi {
    HeadlessUi::with_capabilities(App::new().window(Window::new("t", view)), caps)
}

/// A form of every control with a native twin, all in `tier`.
pub(super) fn form(tier: ControlStyle) -> View {
    let on = signal(true);
    let off = signal(false);
    let level = signal(0.25);
    let pick = signal(1usize);
    let radio = signal(0usize);
    let name = signal(String::from("Ada"));
    Column::new()
        .child(Text::new("Settings"))
        .child(Button::new("Save").control_style(tier))
        .child(Checkbox::new("Notify").bind(on).control_style(tier))
        .child(
            Switch::new()
                .bind(off)
                .a11y_label("Sync")
                .control_style(tier),
        )
        .child(
            Slider::new(0.0, 1.0)
                .bind(level)
                .a11y_label("Volume")
                .control_style(tier),
        )
        .child(
            Select::new(["Small", "Medium", "Large"])
                .bind(pick)
                .a11y_label("Size")
                .control_style(tier),
        )
        .child(
            RadioGroup::new(["One", "Two"])
                .bind(radio)
                .a11y_label("Count")
                .control_style(tier),
        )
        .child(
            ProgressBar::new()
                .value(|| 0.5)
                .a11y_label("Upload")
                .control_style(tier),
        )
        .child(
            TextInput::new()
                .bind(name)
                .a11y_label("Name")
                .control_style(tier),
        )
        .into()
}

#[test]
fn a_themed_form_has_the_native_forms_accessibility_tree() {
    let native = ui(|| form(ControlStyle::Native)).a11y_tree();
    let themed = ui(|| form(ControlStyle::Themed)).a11y_tree();
    assert!(native.contains("checkbox \"Notify\" checked"), "{native}");
    assert_eq!(themed, native);
}

#[test]
fn a_themed_form_is_built_from_surfaces() {
    let ui = ui(|| form(ControlStyle::Themed));
    for kind in [
        WidgetKind::Button,
        WidgetKind::Checkbox,
        WidgetKind::Switch,
        WidgetKind::Slider,
        WidgetKind::Select,
        WidgetKind::RadioGroup,
        WidgetKind::ProgressBar,
    ] {
        assert!(
            !ui.widgets.values().any(|w| w.kind == kind),
            "a themed form mounts no native {kind:?}"
        );
    }
    // The text field keeps its native editor, inside themed chrome.
    ui.only(WidgetKind::TextInput);
}

#[test]
fn headless_defaults_keep_the_native_tier() {
    // Headless claims neither the native bar nor the themed requirements,
    // so `Auto` (the default) mounts native controls: goldens are unchanged.
    let ui = ui(|| form(ControlStyle::Auto));
    ui.only(WidgetKind::Button);
    ui.only(WidgetKind::Checkbox);
}

// ---- Button ----

struct Themed {
    ui: HeadlessUi,
    id: WidgetId,
    clicks: Rc<Cell<u32>>,
}

fn themed_button(enabled: bool) -> Themed {
    let clicks = Rc::new(Cell::new(0));
    let c = clicks.clone();
    let ui = ui(move || {
        let c = c.clone();
        Column::new()
            .child(Button::new("Other"))
            .child(
                Button::new("Save")
                    .on_click(move || c.set(c.get() + 1))
                    .enabled(enabled)
                    .test_id("save")
                    .control_style(ControlStyle::Themed),
            )
            .into()
    });
    let id = ui.find_by_test_id("save").expect("themed button");
    Themed { ui, id, clicks }
}

pub(super) fn click_at_centre(ui: &mut HeadlessUi, id: WidgetId) {
    let f = ui.absolute_frame(id);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    let window = ui.window_of(id);
    ui.pointer_down(window, x, y, PointerButton::Primary);
    ui.pointer_up(window, x, y, PointerButton::Primary);
}

#[test]
fn a_themed_button_is_a_surface_with_a_label_and_the_button_role() {
    let t = themed_button(true);
    let w = t.ui.widget(t.id);
    assert_eq!(w.kind, WidgetKind::Surface);
    assert_eq!(w.role(), AccessibilityRole::Button);
    assert_eq!(w.accessible_name(), Some("Save"));
    assert!(w.focusable && w.enabled);
    let labels: Vec<_> =
        t.ui.native_children(NativeParent::SurfaceContent(t.id))
            .into_iter()
            .filter(|c| t.ui.widget(*c).kind == WidgetKind::Label)
            .collect();
    assert_eq!(labels.len(), 1);
    assert_eq!(t.ui.widget(labels[0]).text, "Save");
}

#[test]
fn a_themed_button_fires_on_a_pointer_click() {
    let mut t = themed_button(true);
    click_at_centre(&mut t.ui, t.id);
    assert_eq!(t.clicks.get(), 1);
}

/// Space presses a focused themed button everywhere; Return presses it
/// where the platform's focused button takes Return (Windows, GTK), not on
/// macOS.
#[test]
fn a_themed_button_fires_on_space_everywhere_and_on_return_per_platform() {
    use crate::theme::Platform;
    for (platform, returns) in [
        (Platform::Windows, true),
        (Platform::Linux, true),
        (Platform::MacOS, false),
    ] {
        let clicks = Rc::new(Cell::new(0));
        let c = clicks.clone();
        let mut ui = ui_on(platform, move || {
            let c = c.clone();
            Button::new("Save")
                .on_click(move || c.set(c.get() + 1))
                .test_id("save")
                .control_style(ControlStyle::Themed)
                .into()
        });
        let id = ui.find_by_test_id("save").unwrap();
        focus(&mut ui, id);
        ui.key_down(id, Key::Space, Modifiers::NONE);
        assert_eq!(clicks.get(), 1, "{platform:?}: Space");
        ui.key_down(id, Key::Enter, Modifiers::NONE);
        assert_eq!(clicks.get(), 1 + u32::from(returns), "{platform:?}: Return");
    }
}

#[test]
fn a_disabled_themed_button_does_nothing() {
    let mut t = themed_button(false);
    let w = t.ui.widget(t.id);
    assert!(!w.enabled && !w.focusable, "disabled: not focusable");
    click_at_centre(&mut t.ui, t.id);
    let window = t.ui.window_of(t.id);
    t.ui.tab(window, true);
    t.ui.tab(window, true);
    assert_ne!(t.ui.focused(), Some(t.id));
    assert_eq!(t.clicks.get(), 0);
}

#[test]
fn enabling_a_themed_button_later_makes_it_work() {
    let enabled = signal(false);
    let clicks = Rc::new(Cell::new(0));
    let c = clicks.clone();
    let mut ui = ui(move || {
        let c = c.clone();
        Button::new("Go")
            .on_click(move || c.set(c.get() + 1))
            .enabled(move || enabled.get())
            .test_id("go")
            .control_style(ControlStyle::Themed)
            .into()
    });
    let id = ui.find_by_test_id("go").unwrap();
    click_at_centre(&mut ui, id);
    assert_eq!(clicks.get(), 0);
    enabled.set(true);
    ui.flush();
    assert!(ui.widget(id).focusable);
    click_at_centre(&mut ui, id);
    assert_eq!(clicks.get(), 1);
}

// ---- Tier resolution ----

pub(super) fn mac_like() -> Capabilities {
    Capabilities {
        button_styles: true,
        control_sizes: true,
        shapes: true,
        surface_corner_radii: true,
        ..headless_capabilities()
    }
}

pub(super) fn windows_like() -> Capabilities {
    Capabilities {
        shapes: true,
        surface_corner_radii: true,
        ..headless_capabilities()
    }
}

/// What the Win32 backend declares (`aluminium-windows`'s
/// `capabilities::declared(true, true, true)`), kept so by
/// [`the_win32_fixture_is_what_the_backend_declares`].
pub(super) fn win32() -> Capabilities {
    Capabilities {
        accessibility_range: true,
        accessibility_actions: true,
        web_view_keys: true,
        shape_gradients: true,
        symbol_images: true,
        overlay_scroll_bars: true,
        classic_scroll_bars: true,
        sibling_order: true,
        hidden: true,
        accessibility: true,
        focus: true,
        key_events: true,
        key_equivalents: true,
        button_roles: true,
        button_styles: true,
        tooltips: true,
        text_truncation: true,
        ime_composition: true,
        window_scale: true,
        surface_pointer: true,
        window_appearance_reports: true,
        window_appearance_override: true,
        system_colors: true,
        file_dialogs: true,
        timers: true,
        menu_bar: true,
        context_menus: true,
        drawn_menus: true,
        alerts: true,
        sheets: true,
        pointer_events: true,
        cursors: true,
        environment: true,
        file_dialog_multiple: true,
        file_dialog_directories: true,
        surface_corner_radii: true,
        surface_shadow: true,
        shapes: true,
        transactions: true,
        surface_opacity: true,
        window_styles: true,
        window_insets: true,
        font_weights: true,
        line_height: true,
        surface_button_roles: true,
        surface_key_equivalents: true,
        surface_accessibility_state: true,
        modal_surfaces: true,
        borderless_text: true,
        web_view: true,
        log_view: true,
        status_items: true,
        clipboard_write: true,
        open_url: true,
        activation_policy: true,
        quit_requests: true,
        window_focus: true,
        windowless_alerts: true,
        window_activation: true,
        window_controls: true,
        window_placement: true,
        alert_suppression: true,
        web_view_failures: true,
        web_downloads: false,
        web_navigation_downloads: false,
        web_download_export: false,
        native_controls_preferred: false,
        standard_menu_bar: true,
        slider_step: true,
        toolbars: true,
        toolbar_search_control: true,
        in_window_alerts: true,
        // W6-F: the drawn table.
        tables: true,
        // W6-J: the drawn cell grid, and announcements as UI Automation
        // notifications.
        cell_grid: true,
        announcements: true,
        ..Capabilities::default()
    }
}

/// A backend that draws surfaces well but reports neither a themed
/// control's state from one nor its shortcut, as Win32 was when themed
/// controls came.
pub(super) fn plain_surfaces() -> Capabilities {
    Capabilities {
        surface_key_equivalents: false,
        surface_accessibility_state: false,
        ..win32()
    }
}

/// The fixture follows the backend's own declaration, which this crate
/// cannot build against (it is Windows only): its assignments are read
/// from the source next door, where there is one (not in a published
/// crate).
#[test]
fn the_win32_fixture_is_what_the_backend_declares() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../aluminium-windows/src/capabilities.rs"
    );
    let Ok(source) = std::fs::read_to_string(path) else {
        return;
    };
    let mut declared: Vec<&str> = source
        .lines()
        .filter_map(|line| line.trim().strip_prefix("c.")?.strip_suffix(';'))
        .filter_map(|line| line.split_once(" = "))
        .filter(|(_, value)| *value != "false")
        .map(|(name, _)| name)
        .collect();
    let fixture = format!("{:?}", win32());
    let mut ours: Vec<&str> = fixture
        .trim_start_matches("Capabilities {")
        .trim_end_matches('}')
        .split(',')
        .filter_map(|field| field.trim().strip_suffix(": true"))
        .collect();
    declared.sort_unstable();
    ours.sort_unstable();
    assert!(!declared.is_empty());
    assert_eq!(ours, declared);
}

/// What the AppKit backend declares, as far as tiers go: native controls
/// that meet the bar, and no `surface_button_roles` or
/// `surface_key_equivalents` yet.
pub(super) fn appkit_like() -> Capabilities {
    Capabilities {
        surface_button_roles: false,
        surface_key_equivalents: false,
        ..mac_like()
    }
}

pub(super) fn minimal() -> Capabilities {
    Capabilities::default()
}

/// Every kind with, by the backend, what `Auto` draws it as: the table of
/// before `native_controls_preferred`, which changes WinUI alone.
#[test]
fn only_winui_prefers_its_native_controls() {
    use ControlKind::*;
    const KINDS: [ControlKind; 15] = [
        Button,
        Checkbox,
        Switch,
        RadioGroup,
        Slider,
        ProgressBar,
        Select,
        TextInput,
        SecureInput,
        NumberInput,
        Divider,
        Segmented,
        SearchField,
        DatePicker,
        ColorPicker,
    ];
    let (auto, themed) = (ControlStyle::Auto, ControlStyle::Themed);
    let drawn = |theme, caps: &Capabilities| -> Vec<ControlKind> {
        let tier = |kind: &ControlKind| resolve_tier(*kind, None, theme, caps);
        KINDS
            .into_iter()
            .filter(|kind| tier(kind) == Tier::Themed)
            .collect()
    };
    let always = vec![Segmented, SearchField];
    let all_but_dividers: Vec<_> = KINDS.into_iter().filter(|k| *k != Divider).collect();
    for caps in [
        mac_like(),
        appkit_like(),
        minimal(),
        headless_capabilities(),
    ] {
        assert!(!caps.native_controls_preferred);
        assert_eq!(drawn(auto, &caps), always);
    }
    for caps in [win32(), windows_like()] {
        assert!(!caps.native_controls_preferred);
        assert_eq!(drawn(auto, &caps), all_but_dividers);
    }
    // WinUI: its own controls, and the drawn ones for who asks.
    let winui = Capabilities {
        native_controls_preferred: true,
        ..win32()
    };
    assert_eq!(drawn(auto, &winui), always);
    assert_eq!(drawn(themed, &winui), KINDS);
    for kind in KINDS {
        let tier = resolve_tier(kind, Some(themed), auto, &winui);
        assert_eq!(tier, Tier::Themed, "{kind:?}");
    }
}

/// No other backend says so: read from the sources next door, where there are
/// any (not in a published crate).
#[test]
fn no_other_backend_prefers_its_native_controls() {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for path in [
        "aluminium-windows/src/capabilities.rs",
        "aluminium-macos/src/appkit/app.rs",
        "aluminium-gtk/src/linux/mod.rs",
    ] {
        if let Ok(source) = std::fs::read_to_string(crates.join(path)) {
            assert!(source.contains("accessibility_range = true"), "{path}");
            assert!(!source.contains("native_controls_preferred"), "{path}");
        }
    }
}

#[test]
fn auto_resolves_per_the_tier_table() {
    use super::{resolve_auto, AUTO_RESOLVES_THEMED};
    use ControlKind::*;
    let auto = ControlStyle::Auto;
    // The switch is on since wave 4: `Auto` follows the section 3.1 table.
    const { assert!(AUTO_RESOLVES_THEMED) };
    for kind in [
        Button,
        Checkbox,
        Switch,
        Slider,
        Select,
        TextInput,
        ProgressBar,
    ] {
        assert_eq!(resolve_tier(kind, None, auto, &mac_like()), Tier::Native);
        assert_eq!(
            resolve_tier(kind, None, auto, &windows_like()),
            Tier::Themed
        );
        assert_eq!(resolve_tier(kind, None, auto, &minimal()), Tier::Native);
        // With the switch off, native everywhere.
        for caps in [mac_like(), windows_like(), minimal()] {
            assert_eq!(resolve_auto(kind, &caps, false), Tier::Native);
        }
        // The section 3.1 table: themed only where the
        // native controls fall short and the themed primitives exist.
        assert_eq!(resolve_auto(kind, &mac_like(), true), Tier::Native);
        assert_eq!(resolve_auto(kind, &windows_like(), true), Tier::Themed);
        assert_eq!(resolve_auto(kind, &minimal(), true), Tier::Native);
    }
    // A divider is native under Auto everywhere; kinds with no native
    // widget are themed everywhere.
    assert_eq!(resolve_auto(Divider, &windows_like(), true), Tier::Native);
    for caps in [mac_like(), windows_like(), minimal()] {
        assert_eq!(resolve_tier(Segmented, None, auto, &caps), Tier::Themed);
        assert_eq!(
            resolve_tier(SearchField, Some(ControlStyle::Native), auto, &caps),
            Tier::Themed
        );
    }
    // An explicit choice wins over the theme, which wins over Auto.
    let caps = windows_like();
    assert_eq!(
        resolve_tier(
            Button,
            Some(ControlStyle::Native),
            ControlStyle::Themed,
            &caps
        ),
        Tier::Native
    );
    assert_eq!(
        resolve_tier(Button, None, ControlStyle::Native, &caps),
        Tier::Native
    );
    assert_eq!(
        resolve_tier(Button, None, ControlStyle::Themed, &mac_like()),
        Tier::Themed
    );
}

/// With the switch on, `Auto` mounts a themed button on a Windows-like
/// backend and a native one on the other two capability sets.
#[test]
fn auto_mounts_per_the_tier_table_for_three_capability_sets() {
    let view = || Button::new("Save").test_id("b").into();
    for (caps, expected) in [
        (mac_like(), WidgetKind::Button),
        (windows_like(), WidgetKind::Surface),
        (minimal(), WidgetKind::Button),
    ] {
        let ui = ui_with(caps, view);
        let kind = ui.widget(ui.find_by_test_id("b").unwrap()).kind;
        assert_eq!(kind, expected);
    }
}

#[test]
fn a_theme_scope_sets_the_tier_for_its_content() {
    let ui = ui(|| {
        ThemeScope::control_style(
            ControlStyle::Themed,
            Column::new().child(Button::new("A").test_id("a")).child(
                Button::new("B")
                    .test_id("b")
                    .control_style(ControlStyle::Native),
            ),
        )
        .into()
    });
    assert_eq!(
        ui.widget(ui.find_by_test_id("a").unwrap()).kind,
        WidgetKind::Surface
    );
    assert_eq!(
        ui.widget(ui.find_by_test_id("b").unwrap()).kind,
        WidgetKind::Button
    );
}

// ---- Other controls ----

pub(super) fn by_role(ui: &HeadlessUi, role: AccessibilityRole) -> WidgetId {
    let ids: Vec<_> = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::Surface && w.a11y_role == Some(role))
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(ids.len(), 1, "one surface with role {role:?}");
    ids[0]
}

pub(super) fn focus(ui: &mut HeadlessUi, id: WidgetId) {
    let window = ui.window_of(id);
    for _ in 0..8 {
        if ui.focused() == Some(id) {
            return;
        }
        ui.tab(window, true);
    }
    panic!("could not focus {id}");
}

#[test]
fn a_themed_checkbox_toggles_by_click_and_space() {
    let on = signal(false);
    let mut ui = ui(move || {
        Checkbox::new("Notify")
            .bind(on)
            .control_style(ControlStyle::Themed)
            .into()
    });
    let id = by_role(&ui, AccessibilityRole::Checkbox);
    click_at_centre(&mut ui, id);
    assert!(on.get());
    assert!(ui.widget(id).checked);
    focus(&mut ui, id);
    ui.key_down(id, Key::Space, Modifiers::NONE);
    assert!(!on.get());
    assert!(ui.a11y_tree().contains("checkbox \"Notify\" focused"));
}

#[test]
fn a_themed_switch_reports_its_state() {
    let on = signal(true);
    let mut ui = ui(move || {
        Switch::new()
            .bind(on)
            .a11y_label("Wi-Fi")
            .control_style(ControlStyle::Themed)
            .into()
    });
    let id = by_role(&ui, AccessibilityRole::Switch);
    assert!(ui.a11y_tree().contains("switch \"Wi-Fi\" checked"));
    click_at_centre(&mut ui, id);
    assert!(!on.get());
    assert!(ui.a11y_tree().contains("switch \"Wi-Fi\"\n"));
}

#[test]
fn a_themed_radio_group_moves_with_arrows() {
    let pick = signal(0usize);
    let mut ui = ui(move || {
        RadioGroup::new(["One", "Two", "Three"])
            .bind(pick)
            .a11y_label("Count")
            .control_style(ControlStyle::Themed)
            .into()
    });
    let id = by_role(&ui, AccessibilityRole::RadioGroup);
    focus(&mut ui, id);
    ui.key_down(id, Key::ArrowDown, Modifiers::NONE);
    assert_eq!(pick.get(), 1);
    ui.key_down(id, Key::End, Modifiers::NONE);
    assert_eq!(pick.get(), 2);
    ui.key_down(id, Key::Home, Modifiers::NONE);
    assert_eq!(pick.get(), 0);
    assert!(ui.a11y_tree().contains("selected=\"One\""));
}

#[test]
fn a_themed_slider_steps_with_arrows() {
    let level = signal(0.5);
    let mut ui = ui(move || {
        Slider::new(0.0, 1.0)
            .bind(level)
            .a11y_label("Volume")
            .control_style(ControlStyle::Themed)
            .into()
    });
    let id = by_role(&ui, AccessibilityRole::Slider);
    focus(&mut ui, id);
    ui.key_down(id, Key::ArrowRight, Modifiers::NONE);
    assert!((level.get() - 0.55).abs() < 1e-9, "{}", level.get());
    ui.key_down(id, Key::Home, Modifiers::NONE);
    assert_eq!(level.get(), 0.0);
    assert!(ui.a11y_tree().contains("slider \"Volume\" value=0"));
}

#[test]
fn a_themed_slider_follows_a_pointer_drag() {
    let level = signal(0.0);
    let mut ui = ui(move || {
        Slider::new(0.0, 1.0)
            .bind(level)
            .a11y_label("Volume")
            .width(200.0)
            .control_style(ControlStyle::Themed)
            .into()
    });
    let id = by_role(&ui, AccessibilityRole::Slider);
    let f = ui.absolute_frame(id);
    let window = ui.window_of(id);
    let y = f.y + f.height / 2.0;
    ui.pointer_down(window, f.x + f.width * 0.75, y, PointerButton::Primary);
    ui.pointer_move(window, f.x + f.width, y);
    ui.pointer_up(window, f.x + f.width, y, PointerButton::Primary);
    assert!((level.get() - 1.0).abs() < 1e-6, "{}", level.get());
}

#[test]
fn a_themed_select_opens_a_native_menu_and_picks_from_it() {
    let pick = signal(0usize);
    let mut ui = ui(move || {
        Select::new(["Small", "Large"])
            .bind(pick)
            .a11y_label("Size")
            .control_style(ControlStyle::Themed)
            .into()
    });
    let id = by_role(&ui, AccessibilityRole::PopUpButton);
    click_at_centre(&mut ui, id);
    assert!(ui
        .context_menu_item(&["Small"])
        .is_some_and(|i| i.checked == Some(true)));
    ui.choose_context_menu_item(&["Large"]).unwrap();
    assert_eq!(pick.get(), 1);
    assert!(ui
        .a11y_tree()
        .contains("pop-up-button \"Size\" selected=\"Large\""));
}

#[test]
fn a_segmented_control_selects_by_click_and_keys() {
    let pick = signal(0usize);
    let mut ui = ui(move || {
        Segmented::new(["Day", "Week", "Month"])
            .bind(pick)
            .a11y_label("Range")
            .into()
    });
    let id = by_role(&ui, AccessibilityRole::RadioGroup);
    assert!(ui
        .a11y_tree()
        .contains("radio-group \"Range\" selected=\"Day\""));
    let week = ui.find_by_text("Week").unwrap();
    // The label's parent segment is the click target.
    click_at_centre(&mut ui, week);
    assert_eq!(pick.get(), 1);
    focus(&mut ui, id);
    ui.key_down(id, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(pick.get(), 2);
}

#[test]
fn a_search_field_is_a_native_editor_in_presentational_chrome() {
    let text = signal(String::from("cats"));
    let mut ui = ui(move || {
        super::SearchField::new()
            .bind(text)
            .a11y_label("Search")
            .into()
    });
    let tree = ui.a11y_tree();
    assert!(
        tree.contains("text-field \"Search\" value=\"cats\""),
        "{tree}"
    );
    assert!(
        !tree.contains("group"),
        "the chrome is presentational: {tree}"
    );
    let clear = *ui
        .widgets
        .iter()
        .find(|(_, w)| w.accessible_name() == Some("Clear"))
        .expect("a clear button while there is text")
        .0;
    click_at_centre(&mut ui, clear);
    assert_eq!(text.get(), "");
    ui.flush();
    assert!(ui.is_hidden(clear), "no clear button with nothing to clear");
}

/// A live kit change restyles and resizes a mounted themed control in
/// place: its paint follows the active component style (not a preset's),
/// its height the active metrics, and no widget is replaced.
#[test]
fn a_live_kit_change_restyles_and_resizes_a_mounted_themed_control() {
    use crate::protocol::Rgba;
    use crate::theme::{Color, Theme};
    let theme = signal(Theme::aluminium());
    let mut ui = ui(move || {
        ThemeScope::new(
            theme,
            Column::new()
                .child(
                    Button::new("Save")
                        .test_id("b")
                        .control_style(ControlStyle::Themed),
                )
                .child(
                    Switch::new()
                        .a11y_label("S")
                        .test_id("s")
                        .control_style(ControlStyle::Themed),
                ),
        )
        .into()
    });
    let id = ui.find_by_test_id("b").unwrap();
    let mut before: Vec<_> = ui.widgets.keys().copied().collect();
    let red = Rgba::rgb(200, 0, 0);
    let mut kit = Theme::aluminium();
    kit.metrics.control_height_regular = 76.0;
    kit.components.button.bordered.rest.background = Some(Color::Rgba(red));
    kit.components.switch.rest.width = Some(crate::theme::Length::Points(80.0));
    theme.set(kit);
    ui.flush();
    assert_eq!(ui.widget(id).background, Some(red), "paint follows the kit");
    assert_eq!(ui.absolute_frame(id).height, 76.0, "height follows the kit");
    let track = ui
        .native_children(crate::protocol::NativeParent::SurfaceContent(
            ui.find_by_test_id("s").unwrap(),
        ))
        .into_iter()
        .find(|c| ui.widget(*c).kind == WidgetKind::Surface)
        .expect("the switch track");
    assert_eq!(ui.absolute_frame(track).width, 80.0, "parts follow the kit");
    let mut after: Vec<_> = ui.widgets.keys().copied().collect();
    before.sort_unstable();
    after.sort_unstable();
    assert_eq!(before, after, "no widget created or destroyed");
}

// ---- State machine ----

#[test]
fn flags_name_the_strongest_state() {
    use super::state::Flags;
    use crate::theme::ControlState;
    let on = Flags {
        enabled: true,
        ..Flags::default()
    };
    assert_eq!(on.state(), ControlState::Rest);
    let f = |g: fn(&mut Flags)| {
        let mut x = on;
        g(&mut x);
        x.state()
    };
    assert_eq!(f(|x| x.selected = true), ControlState::Selected);
    assert_eq!(f(|x| x.focused = true), ControlState::Focused);
    assert_eq!(f(|x| x.hovered = true), ControlState::Hover);
    assert_eq!(
        f(|x| {
            x.hovered = true;
            x.pressed = true
        }),
        ControlState::Pressed
    );
    assert_eq!(f(|x| x.enabled = false), ControlState::Disabled);
}

#[test]
fn a_themed_button_repaints_through_rest_hover_and_pressed() {
    let mut ui = ui(|| {
        ThemeScope::new(
            crate::theme::Theme::aluminium(),
            Button::new("Save")
                .test_id("b")
                .control_style(ControlStyle::Themed),
        )
        .into()
    });
    let id = ui.find_by_test_id("b").unwrap();
    let rest = ui.widget(id).background;
    ui.hover(id, true);
    let hover = ui.widget(id).background;
    assert_ne!(hover, rest, "hover repaints");
    let f = ui.absolute_frame(id);
    let window = ui.window_of(id);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    ui.pointer_down(window, x, y, PointerButton::Primary);
    let pressed = ui.widget(id).background;
    assert_ne!(pressed, hover, "a press repaints");
    ui.pointer_up(window, x, y, PointerButton::Primary);
    assert_eq!(ui.widget(id).background, hover, "release returns to hover");
    ui.hover(id, false);
    assert_eq!(ui.widget(id).background, rest);
}

#[test]
fn the_shared_container_styles_are_filled_in() {
    let c = crate::theme::Components::standard();
    for (name, style) in [
        ("group", c.group),
        ("list", c.list),
        ("list_row", c.list_row),
        ("banner", c.banner),
        ("toolbar", c.toolbar),
        ("dialog", c.dialog),
        ("segmented", c.segmented),
        ("search_field", c.search_field),
    ] {
        assert_ne!(
            style,
            crate::theme::ComponentStyle::default(),
            "{name} has a style"
        );
    }
}

// ---- Review fixes (Astra, #29) ----

pub(super) fn counter() -> (Rc<Cell<u32>>, impl Fn() + Clone + 'static) {
    let n = Rc::new(Cell::new(0));
    let c = n.clone();
    (n, move || c.set(c.get() + 1))
}

/// Return has one owner per press. Where the focused button takes Return
/// (Windows, GTK) the focused themed button does, and the window's native
/// default button does not also fire; on macOS Return is the default
/// button's alone.
#[test]
fn return_has_one_owner_a_focused_themed_button_or_the_default_button() {
    use crate::protocol::ButtonRole;
    use crate::theme::Platform;
    for (platform, focused_takes_it) in [
        (Platform::Windows, true),
        (Platform::Linux, true),
        (Platform::MacOS, false),
    ] {
        let (preview, on_preview) = counter();
        let (submit, on_submit) = counter();
        let mut ui = ui_on(platform, move || {
            Column::new()
                .child(
                    Button::new("Preview")
                        .on_click(on_preview.clone())
                        .test_id("preview")
                        .control_style(ControlStyle::Themed),
                )
                .child(
                    Button::new("Submit")
                        .role(ButtonRole::Default)
                        .on_click(on_submit.clone()),
                )
                .into()
        });
        let id = ui.find_by_test_id("preview").unwrap();
        focus(&mut ui, id);
        let window = ui.window_of(id);
        ui.press_key(window, Key::Enter, Modifiers::NONE);
        let expected = if focused_takes_it { (1, 0) } else { (0, 1) };
        assert_eq!((preview.get(), submit.get()), expected, "{platform:?}");
        // An independent accessibility press right after still works (no
        // flag swallows it).
        ui.click_id(id);
        assert_eq!(preview.get(), expected.0 + 1, "{platform:?}");
        // With focus elsewhere, Return reaches the default button.
        ui.blur();
        ui.press_key(window, Key::Enter, Modifiers::NONE);
        assert_eq!(submit.get(), expected.1 + 1, "{platform:?}");
    }
}

/// A surface's `on_key_press` claims a key by returning `true`;
/// `on_key_down` never does.
#[test]
fn a_key_a_surface_consumes_goes_no_further() {
    use crate::protocol::ButtonRole;
    use crate::view::Surface;
    let (submit, on_submit) = counter();
    let mut ui = ui(move || {
        Column::new()
            .child(
                Surface::new()
                    .test_id("claims")
                    .on_key_press(|key, _| key == Key::Enter)
                    .child(Text::new("a")),
            )
            .child(
                Surface::new()
                    .test_id("listens")
                    .on_key_down(|_, _| {})
                    .child(Text::new("b")),
            )
            .child(
                Button::new("Submit")
                    .role(ButtonRole::Default)
                    .on_click(on_submit.clone()),
            )
            .into()
    });
    let window = ui.window_of(ui.find_by_test_id("claims").unwrap());
    let claims = ui.find_by_test_id("claims").unwrap();
    ui.focus(claims);
    ui.press_key(window, Key::Enter, Modifiers::NONE);
    assert_eq!(submit.get(), 0, "consumed");
    ui.press_key(window, Key::Escape, Modifiers::NONE);
    let listens = ui.find_by_test_id("listens").unwrap();
    ui.focus(listens);
    ui.press_key(window, Key::Enter, Modifiers::NONE);
    assert_eq!(submit.get(), 1, "on_key_down does not consume");
}

/// A rebuild that reuses the focused widget keeps its focus ring.
#[test]
fn a_rebuild_that_keeps_the_focused_widget_keeps_its_focus_ring() {
    use crate::view::Dyn;
    let tick = signal(0u32);
    let mut ui = ui(move || {
        Dyn::new(move || {
            let _ = tick.get();
            ThemeScope::new(
                crate::theme::Theme::aluminium(),
                Button::new("Save")
                    .test_id("b")
                    .control_style(ControlStyle::Themed),
            )
            .into()
        })
        .into()
    });
    let id = ui.find_by_test_id("b").unwrap();
    let rest = ui.widget(id).border_color;
    focus(&mut ui, id);
    let ring = ui.widget(id).border_color;
    assert_ne!(ring, rest, "focus draws the ring");
    tick.set(1);
    ui.flush();
    assert_eq!(ui.find_by_test_id("b"), Some(id), "the widget is reused");
    assert_eq!(ui.focused(), Some(id));
    assert_eq!(ui.widget(id).border_color, ring, "the ring stays");
}

/// A secondary-button press does not move a slider.
#[test]
fn a_secondary_press_does_not_move_a_themed_slider() {
    let level = signal(0.0);
    let mut ui = ui(move || {
        Slider::new(0.0, 1.0)
            .bind(level)
            .a11y_label("Volume")
            .width(200.0)
            .control_style(ControlStyle::Themed)
            .into()
    });
    let id = by_role(&ui, AccessibilityRole::Slider);
    let f = ui.absolute_frame(id);
    let window = ui.window_of(id);
    let (x, y) = (f.x + f.width * 0.75, f.y + f.height / 2.0);
    ui.pointer_down(window, x, y, PointerButton::Secondary);
    ui.pointer_up(window, x, y, PointerButton::Secondary);
    assert_eq!(level.get(), 0.0);
}

/// A Select's open menu goes on with the build that takes over its widget:
/// with the same items it stays open, and choosing from it never reads the
/// disposed build.
#[test]
fn a_rebuild_takes_over_an_open_themed_select_menu() {
    use crate::view::Dyn;
    let tick = signal(0u32);
    let pick = signal(0usize);
    let mut ui = ui(move || {
        Dyn::new(move || {
            let _ = tick.get();
            Select::new(["Small", "Large"])
                .bind(pick)
                .a11y_label("Size")
                .control_style(ControlStyle::Themed)
                .into()
        })
        .into()
    });
    let id = by_role(&ui, AccessibilityRole::PopUpButton);
    click_at_centre(&mut ui, id);
    assert!(ui.context_menu_item(&["Large"]).is_some());
    tick.set(1);
    ui.flush();
    assert_eq!(by_role(&ui, AccessibilityRole::PopUpButton), id, "reused");
    ui.choose_context_menu_item(&["Large"]).unwrap();
    assert_eq!(pick.get(), 1, "by the build that is there now");
    // The rebuilt control opens a working menu.
    click_at_centre(&mut ui, id);
    ui.choose_context_menu_item(&["Small"]).unwrap();
    assert_eq!(pick.get(), 0);
}

/// Themed slider and progress bar measure like their native twins: in a
/// row with no widths, each gets the platform's default width.
#[test]
fn themed_slider_and_progress_measure_like_native_ones() {
    use crate::view::Row;
    fn row(tier: ControlStyle) -> View {
        Row::new()
            .child(
                Slider::new(0.0, 1.0)
                    .test_id("s")
                    .a11y_label("S")
                    .control_style(tier),
            )
            .child(
                ProgressBar::new()
                    .value(|| 0.5)
                    .test_id("p")
                    .a11y_label("P")
                    .control_style(tier),
            )
            .into()
    }
    let native = ui(|| row(ControlStyle::Native));
    let themed = ui(|| row(ControlStyle::Themed));
    for id in ["s", "p"] {
        let n = native.absolute_frame(native.find_by_test_id(id).unwrap());
        let t = themed.absolute_frame(themed.find_by_test_id(id).unwrap());
        assert!(n.width >= 100.0, "{id}: native {n:?}");
        assert_eq!(t.width, n.width, "{id}: themed {t:?} vs native {n:?}");
    }
}

/// A themed button alone at a window's root keeps its control size, as the
/// native one does, instead of filling the window.
#[test]
fn a_themed_root_button_keeps_its_control_size() {
    let mk = |tier: ControlStyle| {
        HeadlessUi::new(
            App::new().window(
                Window::new("t", move || {
                    Button::new("Go").test_id("b").control_style(tier).into()
                })
                .size(480.0, 360.0),
            ),
        )
    };
    let native = mk(ControlStyle::Native);
    let themed = mk(ControlStyle::Themed);
    let n = native.absolute_frame(native.find_by_test_id("b").unwrap());
    let t = themed.absolute_frame(themed.find_by_test_id("b").unwrap());
    assert!(t.height < 60.0, "not window-sized: {t:?} (native {n:?})");
    assert_eq!(t.width, n.width);
}

fn clear_button(ui: &HeadlessUi) -> WidgetId {
    *ui.widgets
        .iter()
        .find(|(_, w)| w.accessible_name() == Some("Clear"))
        .expect("a clear button")
        .0
}

/// A disabled search field cannot be cleared.
#[test]
fn a_disabled_search_field_cannot_be_cleared() {
    let text = signal(String::from("cats"));
    let mut ui = ui(move || {
        super::SearchField::new()
            .bind(text)
            .enabled(false)
            .a11y_label("Search")
            .into()
    });
    let clear = clear_button(&ui);
    assert!(ui.is_hidden(clear), "no clear button while disabled");
    ui.click_id(clear);
    assert_eq!(text.get(), "cats");
}

/// An unbound search field tracks what is typed, so Clear appears and
/// empties it.
#[test]
fn an_unbound_search_field_shows_clear_after_typing() {
    let seen = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let s = seen.clone();
    let mut ui = ui(move || {
        let s = s.clone();
        super::SearchField::new()
            .a11y_label("Search")
            .on_input(move |q| s.borrow_mut().push(q))
            .into()
    });
    let clear = clear_button(&ui);
    assert!(ui.is_hidden(clear));
    let editor = ui.only(WidgetKind::TextInput);
    ui.type_text(editor, "dogs");
    assert!(!ui.is_hidden(clear), "typing reveals Clear");
    click_at_centre(&mut ui, clear);
    assert_eq!(ui.widget(editor).text, "");
    assert!(ui.is_hidden(clear));
    assert_eq!(seen.borrow().last().map(String::as_str), Some(""));
}

// ---- Review minors ----

/// The app's font on a themed button reaches its label.
#[test]
fn a_themed_button_label_takes_the_apps_font_size() {
    let ui = ui(|| {
        Button::new("Big")
            .font_size(32.0)
            .control_style(ControlStyle::Themed)
            .into()
    });
    let label = ui.find_by_text("Big").unwrap();
    assert_eq!(ui.widget(label).font_size, Some(32.0));
}

/// What the app sets of a themed control's font takes the place of that part
/// of the theme's, and of no other.
#[test]
fn a_themed_controls_font_is_the_themes_but_for_what_the_app_sets() {
    use crate::protocol::{Figures, FontFamily, FontWeight, Prop};
    use crate::style::Style;
    use crate::{HeuristicMeasurer, UiCore};
    let mut theme = crate::theme::Theme::aluminium();
    theme.type_scale.body.weight = FontWeight::SEMIBOLD;
    theme.type_scale.fonts.text = FontFamily::named("Kit Sans");
    theme.type_scale.fonts.mono = FontFamily::named("Kit Mono");
    let size = theme.type_scale.body.size;
    // What the label is created with: size, weight, family and figures.
    let with = |style: Style| {
        let theme = theme.clone();
        let core = UiCore::new(App::new().window(Window::new("t", move || {
            let button = Button::new("Go").style(style.clone());
            ThemeScope::new(theme.clone(), button.control_style(ControlStyle::Themed)).into()
        })));
        core.set_measurer(HeuristicMeasurer);
        core.set_capabilities(headless_capabilities());
        let label = core.init().into_iter().find_map(|m| match m {
            crate::Mutation::Create { props, .. } => {
                props.contains(&Prop::Text("Go".into())).then_some(props)
            }
            _ => None,
        });
        let mut font = (
            0.0,
            FontWeight::REGULAR,
            FontFamily::System,
            Figures::Proportional,
        );
        for prop in label.expect("a label") {
            match prop {
                Prop::FontSize(size) => font.0 = size,
                Prop::FontWeight(weight) => font.1 = weight,
                Prop::FontFamily(family) => font.2 = family,
                Prop::Figures(figures) => font.3 = figures,
                _ => {}
            }
        }
        font
    };
    let own = Style::default;
    let (semibold, figures) = (FontWeight::SEMIBOLD, Figures::Proportional);
    let (sans, mono) = (FontFamily::named("Kit Sans"), FontFamily::named("Kit Mono"));
    assert_eq!(with(own()), (size, semibold, sans, figures));
    let big = Style {
        font_size: Some(32.0),
        ..own()
    };
    assert_eq!(with(big), (32.0, semibold, sans, figures));
    let code = Style {
        font_family: FontFamily::Mono,
        ..own()
    };
    assert_eq!(with(code), (size, semibold, mono, figures));
    let digits = Style {
        font_family: FontFamily::MonoDigits,
        ..own()
    };
    assert_eq!(with(digits), (size, semibold, sans, Figures::Tabular));
    let named = Style {
        font_family: FontFamily::named("Own"),
        ..own()
    };
    assert_eq!(
        with(named),
        (size, semibold, FontFamily::named("Own"), figures)
    );
    let light = Style {
        font_weight: Some(FontWeight(300)),
        ..own()
    };
    assert_eq!(with(light), (size, FontWeight(300), sans, figures));
}

/// A destructive themed button is drawn in the danger colour.
#[test]
fn a_destructive_themed_button_is_drawn_in_the_danger_colour() {
    use crate::protocol::ButtonRole;
    let ui = ui(|| {
        ThemeScope::new(
            crate::theme::Theme::aluminium(),
            Column::new()
                .child(Button::new("Keep").control_style(ControlStyle::Themed))
                .child(
                    Button::new("Delete")
                        .role(ButtonRole::Destructive)
                        .control_style(ControlStyle::Themed),
                ),
        )
        .into()
    });
    let keep = ui.widget(ui.find_by_text("Keep").unwrap()).text_color;
    let delete = ui.widget(ui.find_by_text("Delete").unwrap()).text_color;
    assert_ne!(keep, delete);
}

/// A prominent destructive button in every kit: its text reads on its fill
/// and the fill stands out, in both appearances and at both contrasts. The
/// fill is the kit's red, not `Danger`, which is solved as text and so pale
/// in dark appearance. A platform preset fills with its own `Danger`.
#[test]
fn a_prominent_destructive_button_keeps_a_red_fill_its_text_reads_on() {
    use crate::protocol::{Appearance, ButtonRole, ButtonStyle, ColorValue, Environment, Rgba};
    use crate::theme::kit::color_space::contrast_ratio;
    use crate::theme::kit::DesignKit;
    use crate::theme::{ColorToken, Theme};
    const WHITE: Rgba = Rgba::rgb(255, 255, 255);
    let text_and_fill = |theme: &Theme, appearance, increase_contrast| {
        let theme = theme.clone();
        let mut ui = ui(move || {
            ThemeScope::new(
                theme.clone(),
                Button::new("Delete")
                    .button_style(ButtonStyle::Prominent)
                    .role(ButtonRole::Destructive)
                    .test_id("delete")
                    .control_style(ControlStyle::Themed),
            )
            .into()
        });
        ui.set_appearance(appearance);
        ui.set_environment(Environment {
            increase_contrast,
            ..Environment::default()
        });
        ui.flush();
        let text = ui.widget(ui.find_by_text("Delete").unwrap()).text_color;
        let fill = ui.widget(ui.find_by_test_id("delete").unwrap()).background;
        (text.expect("a colour"), fill.expect("a fill"))
    };
    let color = |theme: &Theme, token, appearance, high| match theme
        .resolve_with(token, appearance, high)
    {
        ColorValue::Rgba(c) => c,
        other => panic!("{other:?}"),
    };
    for kit in [
        DesignKit::aluminium(),
        DesignKit::fluent(),
        DesignKit::graphite(),
        DesignKit::sorbet(),
        DesignKit::paper(),
    ] {
        let theme = kit.build();
        for appearance in [Appearance::Light, Appearance::Dark] {
            for (high, min) in [(false, 4.5), (true, 7.0)] {
                let place = format!("{} {appearance:?} high {high}", kit.name);
                let (text, fill) = text_and_fill(&theme, appearance, high);
                let ratio = contrast_ratio(text, fill);
                assert!(ratio >= min, "{place}: {ratio:.2}:1");
                for surface in [
                    ColorToken::WindowBackground,
                    ColorToken::ControlBackground,
                    ColorToken::ElevatedBackground,
                    ColorToken::SidebarBackground,
                ] {
                    let edge = contrast_ratio(fill, color(&theme, surface, appearance, high));
                    assert!(edge >= 3.0, "{place} on {surface:?}: {edge:.2}:1");
                }
                // Red: well clear of the other channels. The text colour at
                // high contrast is a pale pink in dark appearance.
                assert!(
                    fill.r > fill.g.saturating_add(90) && fill.r > fill.b.saturating_add(90),
                    "{place}: {fill:?}"
                );
            }
        }
        // An app's own danger colour is the fill too.
        let theme = theme.with_color(ColorToken::Danger, Rgba::rgb(160, 0, 0));
        let (_, fill) = text_and_fill(&theme, Appearance::Light, false);
        assert_eq!(fill, Rgba::rgb(160, 0, 0));
    }
    // The house kit's fill is its red as it was before `Danger` became text.
    let house = DesignKit::aluminium().build();
    for (appearance, want) in [
        (Appearance::Light, Rgba::rgb(0xD6, 0x33, 0x31)),
        (Appearance::Dark, Rgba::rgb(0xFF, 0x72, 0x66)),
    ] {
        assert_eq!(text_and_fill(&house, appearance, false).1, want);
    }
    for preset in [Theme::macos(), Theme::fluent(), Theme::adwaita()] {
        assert_eq!(preset.components.button.destructive, Default::default());
    }
    for preset in [Theme::fluent(), Theme::adwaita()] {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let (text, fill) = text_and_fill(&preset, appearance, false);
            let danger = color(&preset, ColorToken::Danger, appearance, false);
            assert_eq!((text, fill), (WHITE, danger), "{}", preset.name);
        }
    }
}

/// A radio row shows hover under the pointer.
#[test]
fn a_themed_radio_row_shows_hover() {
    let mut ui = ui(|| {
        ThemeScope::new(
            crate::theme::Theme::aluminium(),
            RadioGroup::new(["One", "Two"])
                .a11y_label("Count")
                .control_style(ControlStyle::Themed),
        )
        .into()
    });
    let two = ui.find_by_text("Two").unwrap();
    // The row is the label's surface ancestor; the circle its first
    // surface descendant.
    let row = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::Surface && w.clickable && !w.focusable)
        .map(|(id, _)| *id)
        .find(|id| {
            ui.native_children(crate::protocol::NativeParent::SurfaceContent(*id))
                .contains(&two)
        })
        .expect("the second row");
    let circle = ui
        .native_children(crate::protocol::NativeParent::SurfaceContent(row))
        .into_iter()
        .find(|c| ui.widget(*c).kind == WidgetKind::Surface)
        .expect("its circle");
    let rest = (ui.widget(circle).background, ui.widget(circle).border_color);
    ui.hover(row, true);
    let hovered = (ui.widget(circle).background, ui.widget(circle).border_color);
    assert_ne!(hovered, rest);
}

/// An indeterminate themed bar sweeps, and rests when motion is reduced.
#[test]
fn an_indeterminate_themed_bar_sweeps_unless_motion_is_reduced() {
    let bar_x = |ui: &HeadlessUi| {
        // The rail's parts, left to right: where each starts.
        let mut parts: Vec<f32> = ui
            .widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::Surface && w.a11y_hidden)
            .map(|(id, _)| ui.absolute_frame(*id).x)
            .collect();
        parts.sort_by(f32::total_cmp);
        parts
    };
    let mk = || {
        ui(|| {
            ProgressBar::new()
                .indeterminate(|| true)
                .a11y_label("Busy")
                .width(300.0)
                .control_style(ControlStyle::Themed)
                .into()
        })
    };
    let mut moving = mk();
    let start = bar_x(&moving);
    moving.advance_timers(300);
    assert_ne!(bar_x(&moving), start, "the bar sweeps");

    let mut still = mk();
    still.set_environment(crate::protocol::Environment {
        reduce_motion: true,
        ..Default::default()
    });
    let start = bar_x(&still);
    still.advance_timers(300);
    assert_eq!(bar_x(&still), start, "reduced motion: the bar rests");
}

/// Only an inert group with no accessibility metadata is presentational:
/// a group with help or a test identifier stays in the tree.
#[test]
fn a_group_with_accessibility_metadata_is_not_presentational() {
    use crate::view::Surface;
    let ui = ui(|| {
        Column::new()
            .child(
                Surface::new()
                    .a11y_role(AccessibilityRole::Group)
                    .a11y_help("Group help")
                    .test_id("g")
                    .child(Text::new("inside")),
            )
            .child(
                Surface::new()
                    .a11y_role(AccessibilityRole::Group)
                    .child(Text::new("chrome")),
            )
            .into()
    });
    let tree = ui.a11y_tree();
    assert!(
        tree.contains("group id=\"g\" help=\"Group help\""),
        "{tree}"
    );
    assert!(tree.contains("    text \"inside\""), "{tree}");
    assert!(tree.contains("\n  text \"chrome\""), "{tree}");
}

/// Nor is a group that assistive technology may do something with: it could
/// not be found there to do it.
#[test]
fn a_group_with_accessible_actions_is_not_presentational() {
    use crate::view::Surface;
    use crate::AccessibilityActions as Actions;
    for (actions, there) in [(Actions::PRESS, true), (Actions::NONE, false)] {
        let ui = ui(move || {
            Surface::new()
                .a11y_role(AccessibilityRole::Group)
                .a11y_actions(move || actions, |_| {})
                .child(Text::new("inside"))
                .into()
        });
        let tree = ui.a11y_tree();
        assert_eq!(tree.contains("  group"), there, "{actions:?}: {tree}");
    }
}

// ---- Review round 2 ----

/// An unbound search field's query lives as long as its editor: a rebuild
/// of an enclosing view that reuses the editor keeps what was typed, and
/// Clear still sees it.
#[test]
fn an_unbound_search_field_keeps_its_query_across_a_parent_rebuild() {
    use crate::view::Dyn;
    let tick = signal(0u32);
    let mut ui = ui(move || {
        Dyn::new(move || {
            let _ = tick.get();
            super::SearchField::new().a11y_label("Search").into()
        })
        .into()
    });
    let editor = ui.only(WidgetKind::TextInput);
    ui.type_text(editor, "cats");
    tick.set(1);
    ui.flush();
    assert_eq!(
        ui.only(WidgetKind::TextInput),
        editor,
        "the editor is reused"
    );
    assert_eq!(ui.widget(editor).text, "cats", "the query survives");
    let clear = clear_button(&ui);
    assert!(!ui.is_hidden(clear), "Clear still sees the query");
    click_at_centre(&mut ui, clear);
    assert_eq!(ui.widget(editor).text, "");
}

/// A Select's open menu shows the items as they were when it opened: if
/// they change, or the control is disabled, while it is open, choosing a
/// stale item does nothing.
#[test]
fn a_stale_select_menu_choice_is_checked_against_the_current_items() {
    let items = signal(vec![String::from("A"), String::from("B")]);
    let enabled = signal(true);
    let pick = signal(0usize);
    let mut ui = ui(move || {
        Select::dynamic(move || items.get())
            .bind(pick)
            .enabled(enabled)
            .a11y_label("Letter")
            .control_style(ControlStyle::Themed)
            .into()
    });
    let id = by_role(&ui, AccessibilityRole::PopUpButton);

    // [A, B] becomes [A, C] while the menu is open; then B is chosen.
    click_at_centre(&mut ui, id);
    items.set(vec![String::from("A"), String::from("C")]);
    ui.flush();
    let _ = ui.choose_context_menu_item(&["B"]);
    assert_eq!(pick.get(), 0, "B is gone: nothing is chosen");

    // Disabled while open; then B is chosen.
    items.set(vec![String::from("A"), String::from("B")]);
    ui.flush();
    click_at_centre(&mut ui, id);
    enabled.set(false);
    ui.flush();
    let _ = ui.choose_context_menu_item(&["B"]);
    assert_eq!(pick.get(), 0, "disabled: nothing is chosen");

    // Unchanged, the menu works.
    enabled.set(true);
    ui.flush();
    click_at_centre(&mut ui, id);
    ui.choose_context_menu_item(&["B"]).unwrap();
    assert_eq!(pick.get(), 1);
}

/// Field chrome keeps its focus ring through a rebuild that reuses the
/// focused editor, as the shared control shell does.
#[test]
fn a_rebuild_that_keeps_a_focused_editor_keeps_the_chrome_ring() {
    use crate::view::{Dyn, TextInput};
    let tick = signal(0u32);
    let mut ui = ui(move || {
        Dyn::new(move || {
            let _ = tick.get();
            ThemeScope::new(
                crate::theme::Theme::aluminium(),
                TextInput::new()
                    .a11y_label("Name")
                    .control_style(ControlStyle::Themed),
            )
            .into()
        })
        .into()
    });
    let editor = ui.only(WidgetKind::TextInput);
    let chrome = ui.only(WidgetKind::Surface);
    let rest = ui.widget(chrome).border_color;
    focus(&mut ui, editor);
    let ring = ui.widget(chrome).border_color;
    assert_ne!(ring, rest, "focus draws the ring");
    tick.set(1);
    ui.flush();
    assert_eq!(
        ui.only(WidgetKind::TextInput),
        editor,
        "the editor is reused"
    );
    assert_eq!(ui.focused(), Some(editor));
    assert_eq!(ui.widget(chrome).border_color, ring, "the ring stays");
}

/// A determinate bar made indeterminate between events (no core current)
/// starts sweeping.
#[test]
fn a_bar_made_indeterminate_between_events_starts_sweeping() {
    let busy = signal(false);
    let mut ui = ui(move || {
        ProgressBar::new()
            .value(|| 0.5)
            .indeterminate(move || busy.get())
            .a11y_label("Busy")
            .width(300.0)
            .control_style(ControlStyle::Themed)
            .into()
    });
    let parts = |ui: &HeadlessUi| {
        let mut xs: Vec<(f32, f32)> = ui
            .widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::Surface && w.a11y_hidden)
            .map(|(id, _)| {
                let f = ui.absolute_frame(*id);
                (f.x, f.width)
            })
            .collect();
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        xs
    };
    busy.set(true);
    ui.flush();
    let start = parts(&ui);
    ui.advance_timers(300);
    assert_ne!(parts(&ui), start, "the bar sweeps");
}

/// A live change to the divider's thickness reaches a mounted divider.
#[test]
fn a_live_divider_thickness_reaches_a_mounted_divider() {
    use crate::theme::{Length, Theme};
    use crate::view::Divider;
    let theme = signal(Theme::aluminium());
    let mut ui = ui(move || {
        ThemeScope::new(
            theme,
            Column::new().width(200.0).child(
                Divider::new()
                    .test_id("d")
                    .control_style(ControlStyle::Themed),
            ),
        )
        .into()
    });
    let id = ui.find_by_test_id("d").unwrap();
    let mut kit = Theme::aluminium();
    kit.components.divider.rest.height = Some(Length::Points(1.0));
    theme.set(kit.clone());
    ui.flush();
    assert_eq!(ui.absolute_frame(id).height, 1.0);
    kit.components.divider.rest.height = Some(Length::Points(10.0));
    theme.set(kit);
    ui.flush();
    assert_eq!(ui.find_by_test_id("d"), Some(id), "the same widget");
    assert_eq!(
        ui.absolute_frame(id).height,
        10.0,
        "thickness follows the kit"
    );
}

/// The app's font size on a themed radio group reaches its rows' text.
#[test]
fn a_themed_radio_group_takes_the_apps_font_size() {
    let ui = ui(|| {
        RadioGroup::new(["One", "Two"])
            .a11y_label("Count")
            .font_size(32.0)
            .control_style(ControlStyle::Themed)
            .into()
    });
    for text in ["One", "Two"] {
        let label = ui.find_by_text(text).unwrap();
        assert_eq!(ui.widget(label).font_size, Some(32.0), "{text}");
    }
}

/// The timer mutations in a batch.
fn timer_mutations(batch: &[crate::Mutation]) -> Vec<&crate::Mutation> {
    batch
        .iter()
        .filter(|m| {
            matches!(
                m,
                crate::Mutation::StartTimer { .. } | crate::Mutation::StopTimer { .. }
            )
        })
        .collect()
}

/// A kit change leaves an indeterminate themed bar's sweep timer running
/// when the bar sits in a `Dyn` beside a group: building the group must
/// not subscribe the `Dyn` to the whole theme, which rebuilt the bar (a
/// `StopTimer` and a `StartTimer`) on every switch. #72's strict tier-swap
/// check on the gallery saw this on its Controls page.
#[test]
fn a_kit_change_leaves_an_indeterminate_bars_sweep_timer_alone() {
    use crate::components::content::Group;
    use crate::theme::kit::DesignKit;
    use crate::view::Dyn;
    use crate::{HeuristicMeasurer, Rgba, UiCore};
    let theme = signal(DesignKit::aluminium().build());
    let core = UiCore::new(
        App::new()
            .window(Window::new("t", || {
                Dyn::new(|| {
                    Column::new()
                        .child(Group::new("Sync").child(Text::new("Inbox")))
                        .child(ProgressBar::new().indeterminate(|| true).a11y_label("Busy"))
                        .into()
                })
                .into()
            }))
            .theme(theme),
    );
    core.set_measurer(HeuristicMeasurer);
    let init = core.init();
    assert!(!timer_mutations(&init).is_empty(), "the bar sweeps");
    let rose = || {
        DesignKit::aluminium()
            .accent(Rgba::rgb(225, 29, 72))
            .build()
    };
    for (name, next) in [
        ("rose", rose as fn() -> crate::theme::Theme),
        ("aluminium", || DesignKit::aluminium().build()),
        ("fluent kit", || DesignKit::fluent().build()),
        ("rose", rose),
    ] {
        theme.set(next());
        let batch = core.flush();
        assert!(!batch.is_empty(), "{name} changed nothing");
        assert!(
            timer_mutations(&batch).is_empty(),
            "{name}: {:?}",
            timer_mutations(&batch)
        );
    }
}

/// An environment change that leaves motion alone (higher contrast, an
/// accent from the system) leaves an indeterminate themed bar's sweep
/// timer running; reduced motion still stops it.
#[test]
fn an_environment_change_restarts_the_sweep_only_when_motion_changes() {
    use crate::protocol::{Environment, Event};
    use crate::{HeuristicMeasurer, UiCore};
    let core = UiCore::new(App::new().window(Window::new("t", || {
        ProgressBar::new()
            .indeterminate(|| true)
            .a11y_label("Busy")
            .control_style(ControlStyle::Themed)
            .into()
    })));
    core.set_measurer(HeuristicMeasurer);
    let init = core.init();
    assert!(!timer_mutations(&init).is_empty(), "the bar sweeps");
    let batch = core.handle_event(Event::EnvironmentChanged(Environment {
        increase_contrast: true,
        ..Default::default()
    }));
    assert!(
        timer_mutations(&batch).is_empty(),
        "{:?}",
        timer_mutations(&batch)
    );
    let batch = core.handle_event(Event::EnvironmentChanged(Environment {
        increase_contrast: true,
        reduce_motion: true,
        ..Default::default()
    }));
    assert!(
        batch
            .iter()
            .any(|m| matches!(m, crate::Mutation::StopTimer { .. })),
        "reduced motion stops the sweep: {batch:?}"
    );
}
