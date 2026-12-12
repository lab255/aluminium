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

fn ui(view: impl Fn() -> View + 'static) -> HeadlessUi {
    HeadlessUi::new(App::new().window(Window::new("t", view)))
}

fn ui_with(caps: Capabilities, view: impl Fn() -> View + 'static) -> HeadlessUi {
    HeadlessUi::with_capabilities(App::new().window(Window::new("t", view)), caps)
}

/// A form of every control with a native twin, all in `tier`.
fn form(tier: ControlStyle) -> View {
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

fn click_at_centre(ui: &mut HeadlessUi, id: WidgetId) {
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

#[test]
fn a_themed_button_fires_on_space_and_enter() {
    let mut t = themed_button(true);
    let window = t.ui.window_of(t.id);
    t.ui.tab(window, true);
    t.ui.tab(window, true);
    assert_eq!(t.ui.focused(), Some(t.id), "the themed button takes focus");
    t.ui.key_down(t.id, Key::Space, Modifiers::NONE);
    assert_eq!(t.clicks.get(), 1);
    t.ui.key_down(t.id, Key::Enter, Modifiers::NONE);
    assert_eq!(t.clicks.get(), 2);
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

fn mac_like() -> Capabilities {
    Capabilities {
        button_styles: true,
        control_sizes: true,
        shapes: true,
        surface_corner_radii: true,
        ..headless_capabilities()
    }
}

fn windows_like() -> Capabilities {
    Capabilities {
        shapes: true,
        surface_corner_radii: true,
        ..headless_capabilities()
    }
}

fn minimal() -> Capabilities {
    Capabilities::default()
}

#[test]
fn auto_resolves_per_the_tier_table() {
    use ControlKind::*;
    let auto = ControlStyle::Auto;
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
    }
    // A divider is native under Auto everywhere; kinds with no native
    // widget are themed everywhere.
    assert_eq!(
        resolve_tier(Divider, None, auto, &windows_like()),
        Tier::Native
    );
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
        resolve_tier(Button, Some(ControlStyle::Native), auto, &caps),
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

#[test]
fn auto_mounts_the_resolved_tier_for_three_capability_sets() {
    let view = || Button::new("Save").test_id("b").into();
    for (caps, native) in [
        (mac_like(), true),
        (windows_like(), false),
        (minimal(), true),
    ] {
        let ui = ui_with(caps, view);
        let kind = ui.widget(ui.find_by_test_id("b").unwrap()).kind;
        let expected = if native {
            WidgetKind::Button
        } else {
            WidgetKind::Surface
        };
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

fn by_role(ui: &HeadlessUi, role: AccessibilityRole) -> WidgetId {
    let ids: Vec<_> = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::Surface && w.a11y_role == Some(role))
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(ids.len(), 1, "one surface with role {role:?}");
    ids[0]
}

fn focus(ui: &mut HeadlessUi, id: WidgetId) {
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

#[test]
fn a_theme_switch_only_restyles_a_mounted_themed_control() {
    let theme = signal(crate::theme::Theme::system());
    let mut ui = ui(move || {
        ThemeScope::new(
            theme,
            Button::new("Save").control_style(ControlStyle::Themed),
        )
        .into()
    });
    let before: Vec<_> = ui.widgets.keys().copied().collect();
    theme.set(crate::theme::Theme::aluminium());
    ui.flush();
    let mut after: Vec<_> = ui.widgets.keys().copied().collect();
    let mut before = before;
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
