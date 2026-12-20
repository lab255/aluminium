//! Headless tests for the themed tier, round two (WS-2 Phase C): keyboard
//! roles on themed buttons, container styles, the tier swap on a theme
//! change, accessibility of themed state, and the Windows `Auto` table.

use super::tests::{counter, focus, ui, ui_on};
use crate::app::{App, Window};
use crate::headless::HeadlessUi;
use crate::protocol::{ButtonRole, Key, Modifiers};
use crate::reactive::signal;
use crate::theme::{Platform, Theme};
use crate::view::{Button, Column, TextInput, View};

/// A headless UI on `platform`'s idiom with the app's theme `theme`.
fn themed_app(platform: Platform, theme: Theme, view: impl Fn() -> View + 'static) -> HeadlessUi {
    HeadlessUi::with_metrics(
        App::new().theme(theme).window(Window::new("t", view)),
        super::tests::PlatformAs(platform),
    )
}

// ---- Task 1: keyboard roles on themed buttons ----

/// Under `Theme::aluminium` (every control themed) plain Return clicks the
/// themed default button and plain Escape the themed cancel button, on
/// every platform, while focus is on a control that does not take the key
/// (a text field).
#[test]
fn return_and_escape_reach_themed_default_and_cancel_buttons() {
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        let (ok, on_ok) = counter();
        let (cancel, on_cancel) = counter();
        let mut ui = themed_app(platform, Theme::aluminium(), move || {
            Column::new()
                .child(TextInput::new().a11y_label("Name").test_id("name"))
                .child(
                    Button::new("Cancel")
                        .role(ButtonRole::Cancel)
                        .on_click(on_cancel.clone())
                        .test_id("cancel"),
                )
                .child(
                    Button::new("OK")
                        .role(ButtonRole::Default)
                        .on_click(on_ok.clone())
                        .test_id("ok"),
                )
                .into()
        });
        let ok_id = ui.find_by_test_id("ok").unwrap();
        assert_eq!(
            ui.widget(ok_id).kind,
            crate::protocol::WidgetKind::Surface,
            "{platform:?}: themed under Theme::aluminium"
        );
        assert_eq!(ui.widget(ok_id).button_role, ButtonRole::Default);
        let name = ui.find_by_test_id("name").unwrap();
        let editor = ui
            .native_children(crate::protocol::NativeParent::SurfaceContent(name))
            .into_iter()
            .find(|c| ui.widget(*c).kind == crate::protocol::WidgetKind::TextInput)
            .unwrap_or(name);
        ui.focus(editor);
        let window = ui.window_of(ok_id);
        ui.press_key(window, Key::Enter, Modifiers::NONE);
        assert_eq!((ok.get(), cancel.get()), (1, 0), "{platform:?}: Return");
        ui.press_key(window, Key::Escape, Modifiers::NONE);
        assert_eq!((ok.get(), cancel.get()), (1, 1), "{platform:?}: Escape");
        // With nothing focused, too.
        ui.blur();
        ui.press_key(window, Key::Enter, Modifiers::NONE);
        ui.press_key(window, Key::Escape, Modifiers::NONE);
        assert_eq!((ok.get(), cancel.get()), (2, 2), "{platform:?}: unfocused");
        // A modified Return is not the default button's.
        ui.press_key(window, Key::Enter, Modifiers::SHIFT);
        assert_eq!(ok.get(), 2, "{platform:?}: Shift-Return");
    }
}

/// Return has one owner: a focused themed button that is not the default
/// takes it where the platform's focused buttons do (`ReturnKey::
/// FocusedControl`: Windows, GNOME), and the themed default button does
/// not also fire. On macOS (`ReturnKey::DefaultButton`) Return goes to the
/// default button.
#[test]
fn a_focused_themed_button_or_the_themed_default_button_owns_return() {
    for (platform, focused_takes_it) in [
        (Platform::Windows, true),
        (Platform::Linux, true),
        (Platform::MacOS, false),
    ] {
        let (preview, on_preview) = counter();
        let (ok, on_ok) = counter();
        let mut ui = themed_app(platform, Theme::aluminium(), move || {
            Column::new()
                .child(
                    Button::new("Preview")
                        .on_click(on_preview.clone())
                        .test_id("preview"),
                )
                .child(
                    Button::new("OK")
                        .role(ButtonRole::Default)
                        .on_click(on_ok.clone()),
                )
                .into()
        });
        let id = ui.find_by_test_id("preview").unwrap();
        focus(&mut ui, id);
        let window = ui.window_of(id);
        ui.press_key(window, Key::Enter, Modifiers::NONE);
        let expected = if focused_takes_it { (1, 0) } else { (0, 1) };
        assert_eq!((preview.get(), ok.get()), expected, "{platform:?}");
        // Space presses the focused button everywhere, never the default.
        ui.key_down(id, Key::Space, Modifiers::NONE);
        assert_eq!(
            (preview.get(), ok.get()),
            (expected.0 + 1, expected.1),
            "{platform:?}: Space"
        );
    }
}

/// A focused themed default button on macOS is pressed once by Return (as
/// the default button), not twice.
#[test]
fn a_focused_themed_default_button_fires_once_on_return() {
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        let (ok, on_ok) = counter();
        let mut ui = themed_app(platform, Theme::aluminium(), move || {
            Button::new("OK")
                .role(ButtonRole::Default)
                .on_click(on_ok.clone())
                .test_id("ok")
                .into()
        });
        let id = ui.find_by_test_id("ok").unwrap();
        focus(&mut ui, id);
        ui.press_key(ui.window_of(id), Key::Enter, Modifiers::NONE);
        assert_eq!(ok.get(), 1, "{platform:?}");
    }
}

/// A disabled themed default or cancel button holds no keyboard role: it
/// neither fires nor keeps Return and Escape from the window's enabled
/// default and cancel buttons. Enabling it gives the role back.
#[test]
fn a_disabled_themed_default_button_does_not_take_return() {
    let enabled = signal(false);
    let (themed_ok, on_themed_ok) = counter();
    let (themed_cancel, on_themed_cancel) = counter();
    let (native_ok, on_native_ok) = counter();
    let (native_cancel, on_native_cancel) = counter();
    let mut ui = ui(move || {
        Column::new()
            .child(
                Button::new("Apply")
                    .role(ButtonRole::Default)
                    .enabled(move || enabled.get())
                    .on_click(on_themed_ok.clone())
                    .test_id("themed")
                    .control_style(crate::theme::ControlStyle::Themed),
            )
            .child(
                Button::new("Close")
                    .role(ButtonRole::Cancel)
                    .enabled(move || enabled.get())
                    .on_click(on_themed_cancel.clone())
                    .control_style(crate::theme::ControlStyle::Themed),
            )
            .child(
                Button::new("OK")
                    .role(ButtonRole::Default)
                    .on_click(on_native_ok.clone()),
            )
            .child(
                Button::new("Cancel")
                    .role(ButtonRole::Cancel)
                    .on_click(on_native_cancel.clone()),
            )
            .into()
    });
    let id = ui.find_by_test_id("themed").unwrap();
    let window = ui.window_of(id);
    ui.press_key(window, Key::Enter, Modifiers::NONE);
    ui.press_key(window, Key::Escape, Modifiers::NONE);
    assert_eq!(
        (themed_ok.get(), themed_cancel.get()),
        (0, 0),
        "disabled: no click"
    );
    assert_eq!(
        (native_ok.get(), native_cancel.get()),
        (1, 1),
        "the enabled buttons get the keys"
    );
    enabled.set(true);
    ui.flush();
    ui.press_key(window, Key::Enter, Modifiers::NONE);
    ui.press_key(window, Key::Escape, Modifiers::NONE);
    // A role surface comes before the window's buttons.
    assert_eq!((themed_ok.get(), themed_cancel.get()), (1, 1), "enabled");
    assert_eq!((native_ok.get(), native_cancel.get()), (1, 1));
}

/// Only Default and Cancel are keyboard roles: a normal or destructive
/// themed button puts no role on its surface.
#[test]
fn only_default_and_cancel_put_a_keyboard_role_on_the_surface() {
    let mut ui = ui_on(Platform::MacOS, || {
        Column::new()
            .child(
                Button::new("Delete")
                    .role(ButtonRole::Destructive)
                    .test_id("d")
                    .control_style(crate::theme::ControlStyle::Themed),
            )
            .child(
                Button::new("Plain")
                    .test_id("p")
                    .control_style(crate::theme::ControlStyle::Themed),
            )
            .into()
    });
    ui.flush();
    for id in ["d", "p"] {
        let id = ui.find_by_test_id(id).unwrap();
        assert_eq!(ui.widget(id).button_role, ButtonRole::Normal);
    }
}

// ---- Task 2: container styles ----

/// The shell components' containers (WS-10B) have styles, and every
/// container paints with the tokens WS-9C added for it.
#[test]
fn the_shell_containers_have_styles_on_their_own_tokens() {
    use crate::theme::{Color, ColorToken as T, ComponentStyle, Components, MetricToken as M};
    let c = Components::standard();
    for (name, style) in [
        ("sidebar", c.sidebar),
        ("inspector", c.inspector),
        ("status_bar", c.status_bar),
        ("scrim", c.scrim),
        ("toast", c.toast),
        ("dialog", c.dialog),
    ] {
        assert_ne!(style, ComponentStyle::default(), "{name} has a style");
    }
    let token = |t| Some(Color::Token(t));
    assert_eq!(c.group.rest.background, token(T::GroupBackground));
    assert_eq!(c.sidebar.rest.background, token(T::SidebarBackground));
    assert_eq!(c.scrim.rest.background, token(T::Scrim));
    assert_eq!(c.banner.rest.background, token(T::InfoBackground));
    assert_eq!(c.list_row.selected.background, token(T::SelectedBackground));
    assert_eq!(c.list_row.selected.foreground, token(T::SelectedLabel));
    assert_eq!(c.button.link.rest.foreground, token(T::Link));
    // Strokes: the regular border around controls, the strong one around
    // an indicator that must stand out at 3:1, a hairline around
    // containers.
    assert_eq!(c.text_field.rest.border, token(T::Border));
    assert_eq!(c.button.bordered.rest.border, token(T::Border));
    assert_eq!(c.checkbox.rest.border, token(T::StrongBorder));
    assert_eq!(c.radio.rest.border, token(T::StrongBorder));
    // A group and a boxed list draw the group's own border and radius
    // (WS-9 Phase D), not the separator's or the radius scale's.
    assert_eq!(c.group.rest.border, token(T::GroupBorder));
    assert_eq!(c.list.rest.border, token(T::GroupBorder));
    assert_eq!(c.group.rest.radius, Some(M::RadiusGroup.into()));
    assert_eq!(c.list.rest.radius, Some(M::RadiusGroup.into()));
}

/// Stroke widths come from the theme's stroke scale.
#[test]
fn control_and_container_strokes_follow_the_stroke_scale() {
    let mut theme = Theme::aluminium();
    theme.metrics.stroke.hairline = 0.5;
    theme.metrics.stroke.regular = 1.5;
    let c = *theme.components;
    let width = |s: crate::theme::StateStyle| s.border_width.unwrap().resolve(&theme);
    assert_eq!(width(c.text_field.rest), 1.5);
    assert_eq!(width(c.checkbox.rest), 1.5);
    assert_eq!(width(c.group.rest), 0.5);
    assert_eq!(width(c.dialog.rest), 0.5);
    assert_eq!(c.divider.rest.height.unwrap().resolve(&theme), 0.5);
}

/// A style that names an elevation draws the theme's shadow for it, and
/// its fill where it has none; an explicit shadow or fill wins.
#[test]
fn an_elevation_resolves_through_the_theme() {
    use crate::theme::{Color, Elevation, ElevationLevel, Shadow, StateStyle};
    let mut theme = Theme::aluminium();
    let shadow = Shadow::new(
        Color::Rgba(crate::protocol::Rgba::rgb(1, 2, 3)),
        0.0,
        5.0,
        9.0,
    );
    let fill = Color::Rgba(crate::protocol::Rgba::rgb(9, 9, 9));
    theme.elevation.dialog = ElevationLevel::new(Some(shadow), Some(fill));
    let dialog = theme.components.dialog.rest;
    assert_eq!(dialog.elevation, Some(Elevation::Dialog));
    assert_eq!(dialog.resolved_shadow(&theme), Some(shadow));
    assert_eq!(dialog.resolved_background(&theme), Some(fill));
    let own = Shadow::new(
        Color::Rgba(crate::protocol::Rgba::rgb(4, 4, 4)),
        1.0,
        1.0,
        1.0,
    );
    let style = StateStyle::default()
        .elevation(Elevation::Dialog)
        .shadow(own)
        .background(crate::theme::ColorToken::Accent);
    assert_eq!(style.resolved_shadow(&theme), Some(own));
    assert_eq!(
        style.resolved_background(&theme),
        Some(Color::Token(crate::theme::ColorToken::Accent))
    );
    assert_eq!(StateStyle::default().resolved_shadow(&theme), None);
}

/// A themed bordered button casts the theme's raised shadow: changing the
/// theme's `Elevations` restyles it with no rebuild.
#[test]
fn a_themed_button_casts_the_themes_raised_shadow() {
    use crate::theme::{Color, ElevationLevel, Shadow};
    let theme = signal(Theme::aluminium());
    let mut ui =
        ui(move || crate::theme::ThemeScope::new(theme, Button::new("Save").test_id("b")).into());
    let id = ui.find_by_test_id("b").unwrap();
    let expected = |t: &Theme| {
        let s = t.elevation.raised.shadow.unwrap();
        (
            t.resolve(s.color, crate::protocol::Appearance::Light),
            s.offset_y,
            s.blur,
        )
    };
    let got = |ui: &HeadlessUi| {
        let s = ui.widget(id).shadow.expect("a shadow");
        (s.color, s.offset_y, s.blur)
    };
    assert_eq!(got(&ui), expected(&Theme::aluminium()));
    let mut kit = Theme::aluminium();
    let red = crate::protocol::Rgba::rgb(200, 0, 0);
    kit.elevation.raised =
        ElevationLevel::new(Some(Shadow::new(Color::Rgba(red), 0.0, 3.0, 7.0)), None);
    theme.set(kit);
    ui.flush();
    assert_eq!(got(&ui), (red.into(), 3.0, 7.0));
}

/// Windows draws a settings card (a group) with the control radius, 4pt,
/// not the overlay radius; elsewhere a group keeps the large radius.
#[test]
fn a_fluent_group_has_the_card_radius() {
    let radius = |t: &Theme| t.components.group.rest.radius.unwrap().resolve(t);
    assert_eq!(radius(&Theme::fluent()), 4.0);
    assert_eq!(radius(&Theme::macos()), Theme::macos().metrics.radius.large);
    assert_eq!(
        radius(&Theme::adwaita()),
        Theme::adwaita().metrics.radius.large
    );
}

/// A pill design kit sets `RadiusMedium` to "fully rounded" (999). No
/// themed surface is sent a corner radius past half its laid-out shorter
/// side: a backend that clips content to the shape draws nothing for one
/// (the themed selects vanished on macOS under a pill kit, WAVE4B X7).
/// Each named control's outer surface is checked, under the pill kit and
/// the sharp one, including a control the app makes smaller than the
/// theme's control height and one laid out at zero size; controls taller
/// than their content (a 40pt control height, as a hit-target floor gives
/// on Linux) too. The pill controls are still capsules.
#[test]
fn a_kit_never_sends_a_radius_past_half_the_laid_out_box() {
    use crate::protocol::{NativeParent, WidgetKind};
    use crate::theme::kit::{DesignKit, RadiusScale};
    use crate::view::{Checkbox, ProgressBar, RadioGroup, Select, Slider, Switch};
    const NAMED: [&str; 11] = [
        "select",
        "tiny-select",
        "button",
        "field",
        "segmented",
        "checkbox",
        "collapsed",
        "switch",
        "slider",
        "radio",
        "progress",
    ];
    for (scale, pill) in [
        (RadiusScale::pill(12.0), true),
        (RadiusScale::sharp(), false),
    ] {
        let theme = DesignKit::aluminium()
            .radius(scale)
            .control_height(40.0)
            .build();
        if pill {
            assert_eq!(theme.metrics.radius.medium, 999.0, "the kit under test");
        }
        let ui = themed_app(Platform::MacOS, theme, || {
            Column::new()
                .child(
                    Select::new(["One", "Two"])
                        .a11y_label("Size")
                        .test_id("select"),
                )
                // Smaller than the theme's control height.
                .child(
                    Select::new(["One", "Two"])
                        .a11y_label("Tiny")
                        .width(80.0)
                        .height(12.0)
                        .test_id("tiny-select"),
                )
                .child(Button::new("Save").test_id("button"))
                .child(TextInput::new().a11y_label("Name").test_id("field"))
                .child(
                    crate::controls::Segmented::new(["A", "B"])
                        .a11y_label("Seg")
                        .test_id("segmented"),
                )
                .child(Checkbox::new("Check").test_id("checkbox"))
                // Laid out at zero size.
                .child(
                    Checkbox::new("Gone")
                        .width(0.0)
                        .height(0.0)
                        .test_id("collapsed"),
                )
                .child(Switch::new().a11y_label("Sw").test_id("switch"))
                .child(Slider::new(0.0, 1.0).a11y_label("Sl").test_id("slider"))
                .child(RadioGroup::new(["X", "Y"]).a11y_label("R").test_id("radio"))
                .child(
                    ProgressBar::new()
                        .value(|| 0.0)
                        .a11y_label("P")
                        .test_id("progress"),
                )
                .into()
        });
        let check = |id: crate::protocol::WidgetId, what: &str| {
            let w = ui.widget(id);
            let f = ui.absolute_frame(id);
            let half = f.width.min(f.height) / 2.0;
            // Frames snap to pixels; a sub-point excess is that, not the bug.
            assert!(
                w.corner_radius <= half + 0.5,
                "pill={pill} {what}: radius {} on a {}x{} surface",
                w.corner_radius,
                f.width,
                f.height
            );
        };
        for name in NAMED {
            let id = ui.find_by_test_id(name).expect(name);
            // A themed field's identifier is on its native editor; the
            // chrome around it is the surface that draws the shape.
            let outer = if ui.widget(id).kind == WidgetKind::Surface {
                id
            } else {
                *ui.widgets
                    .keys()
                    .find(|s| {
                        ui.native_children(NativeParent::SurfaceContent(**s))
                            .contains(&id)
                    })
                    .unwrap_or_else(|| panic!("{name}: no themed chrome"))
            };
            assert_eq!(
                ui.widget(outer).kind,
                WidgetKind::Surface,
                "{name} is themed"
            );
            check(outer, name);
            // Only the control laid out at zero size has no box.
            let f = ui.absolute_frame(outer);
            assert_eq!(
                f.width == 0.0 || f.height == 0.0,
                name == "collapsed",
                "{name}: {}x{}",
                f.width,
                f.height
            );
        }
        let collapsed = ui.absolute_frame(ui.find_by_test_id("collapsed").unwrap());
        assert_eq!(
            (collapsed.width, collapsed.height),
            (0.0, 0.0),
            "laid out at zero size"
        );
        // Every other surface, parts included. An empty part (a progress
        // fill at zero) has no shape to clip, whatever its radius.
        let mut parts = 0;
        for (id, w) in &ui.widgets {
            let f = ui.absolute_frame(*id);
            if w.kind != WidgetKind::Surface || f.width == 0.0 || f.height == 0.0 {
                continue;
            }
            check(*id, "a part");
            parts += 1;
        }
        assert!(parts >= 20, "{parts} surfaces");
        if pill {
            // Still capsules: half the laid-out height, the tiny one too.
            for name in ["select", "tiny-select"] {
                let id = ui.find_by_test_id(name).unwrap();
                let f = ui.absolute_frame(id);
                assert_eq!(ui.widget(id).corner_radius, f.height / 2.0, "{name}");
            }
        }
    }
}

// ---- Task 4: the tier swap on a theme change ----

/// The kind of the widget `test_id` names, or of the native editor inside
/// it (a themed text field is chrome around one).
fn tier_of(ui: &HeadlessUi, test_id: &str) -> crate::protocol::WidgetKind {
    ui.widget(ui.find_by_test_id(test_id).expect(test_id)).kind
}

/// Whether the widget `test_id` names sits inside a surface (themed
/// chrome around a native editor).
fn in_chrome(ui: &HeadlessUi, test_id: &str) -> bool {
    let id = ui.find_by_test_id(test_id).expect(test_id);
    ui.widgets.keys().any(|s| {
        ui.native_children(crate::protocol::NativeParent::SurfaceContent(*s))
            .contains(&id)
    })
}

/// A switch between a theme that resolves `Auto` native (`Theme::macos`)
/// and one that resolves it themed (`Theme::aluminium`) remounts a text
/// field, a checkbox and a slider at the new tier, keeping their values,
/// bound or not, and keyboard focus; switching back restores the native
/// widgets.
#[test]
fn a_theme_switch_swaps_the_tier_and_keeps_values_and_focus() {
    use crate::inspect::NativeAction;
    use crate::protocol::WidgetKind;
    use crate::view::{Checkbox, Slider};
    let theme = signal(Theme::macos());
    let name = signal(String::from("Ada"));
    let level = signal(0.25);
    let mut ui = ui(move || {
        crate::theme::ThemeScope::new(
            theme,
            Column::new()
                .child(
                    TextInput::new()
                        .bind(name)
                        .a11y_label("Name")
                        .test_id("name"),
                )
                // Unbound: only the widget knows the user's value.
                .child(Checkbox::new("Notify").test_id("notify"))
                .child(
                    Slider::new(0.0, 1.0)
                        .bind(level)
                        .a11y_label("Level")
                        .test_id("level"),
                ),
        )
        .into()
    });
    assert_eq!(tier_of(&ui, "notify"), WidgetKind::Checkbox, "native first");
    assert_eq!(tier_of(&ui, "name"), WidgetKind::TextInput);
    assert_eq!(tier_of(&ui, "level"), WidgetKind::Slider);
    // The user checks the unbound checkbox and focuses the slider. (A
    // focused text editor keeps its tier until it loses focus:
    // `a_focused_text_editor_keeps_its_tier_until_it_loses_focus`.)
    let notify = ui.find_by_test_id("notify").unwrap();
    ui.perform(notify, &NativeAction::Toggle).unwrap();
    ui.focus(ui.find_by_test_id("level").unwrap());
    level.set(0.75);
    ui.flush();
    let native_tree = ui.a11y_tree();

    theme.set(Theme::aluminium());
    ui.flush();
    assert_eq!(tier_of(&ui, "notify"), WidgetKind::Surface, "themed now");
    assert_eq!(tier_of(&ui, "level"), WidgetKind::Surface);
    assert!(in_chrome(&ui, "name"), "the editor sits in themed chrome");
    let tree = ui.a11y_tree();
    assert!(
        tree.contains("checkbox \"Notify\" id=\"notify\" checked"),
        "{tree}"
    );
    assert!(
        tree.contains("slider \"Level\" id=\"level\" value=0.75 focused"),
        "{tree}"
    );
    assert!(
        tree.contains("text-field \"Name\" id=\"name\" value=\"Ada\""),
        "{tree}"
    );
    let focused = ui.focused().expect("focus kept");
    assert_eq!(focused, ui.find_by_test_id("level").unwrap(), "{tree}");
    assert_eq!(
        ui.widget(focused).kind,
        WidgetKind::Surface,
        "the themed slider"
    );

    // Back: native widgets, the same values and focus, the same tree.
    theme.set(Theme::macos());
    ui.flush();
    assert_eq!(tier_of(&ui, "notify"), WidgetKind::Checkbox);
    assert_eq!(tier_of(&ui, "level"), WidgetKind::Slider);
    assert!(!in_chrome(&ui, "name"), "a bare native editor again");
    assert!(ui.widget(ui.find_by_test_id("notify").unwrap()).checked);
    assert_eq!(ui.a11y_tree(), native_tree);

    // A value the user gives the themed control carries back too.
    theme.set(Theme::aluminium());
    ui.flush();
    let themed = ui.find_by_test_id("notify").unwrap();
    ui.click_id(themed);
    theme.set(Theme::macos());
    ui.flush();
    assert!(
        !ui.widget(ui.find_by_test_id("notify").unwrap()).checked,
        "unchecked while themed"
    );
}

/// A theme change that does not change the tier rebuilds nothing: no
/// control is built again and no widget is created or destroyed, whatever
/// else changes.
#[test]
fn a_theme_change_that_keeps_the_tier_rebuilds_nothing() {
    use super::dispatch::swapping_builds;
    use crate::view::{Checkbox, Slider};
    let theme = signal(Theme::aluminium());
    let mut ui = ui(move || {
        crate::theme::ThemeScope::new(
            theme,
            Column::new()
                .child(TextInput::new().a11y_label("Name"))
                .child(Checkbox::new("Notify"))
                .child(Slider::new(0.0, 1.0).a11y_label("Level")),
        )
        .into()
    });
    let mut before: Vec<_> = ui.widgets.keys().copied().collect();
    let builds = swapping_builds();
    let mut kit = Theme::aluminium();
    kit.metrics.control_height_regular = 40.0;
    kit.colors.set(
        crate::theme::ColorToken::Accent,
        crate::protocol::Rgba::rgb(200, 0, 0),
    );
    theme.set(kit);
    ui.flush();
    // Themed to themed: every widget kept.
    let mut kept: Vec<_> = ui.widgets.keys().copied().collect();
    before.sort_unstable();
    kept.sort_unstable();
    assert_eq!(before, kept, "themed to themed kept every widget");
    assert_eq!(swapping_builds(), builds, "themed to themed built nothing");
    // And a native-resolving theme to another one.
    theme.set(Theme::macos());
    ui.flush();
    assert_eq!(
        swapping_builds(),
        builds + 3,
        "themed to native built all three"
    );
    let mut mid: Vec<_> = ui.widgets.keys().copied().collect();
    theme.set(Theme::fluent());
    ui.flush();
    assert_eq!(
        swapping_builds(),
        builds + 3,
        "native to native built nothing"
    );
    let mut after: Vec<_> = ui.widgets.keys().copied().collect();
    mid.sort_unstable();
    after.sort_unstable();
    assert_ne!(before, mid, "themed to native swapped");
    assert_eq!(
        mid, after,
        "native to native (headless: Auto is native) kept every widget"
    );
}

/// A control that swaps its tier lays out exactly as one whose tier is
/// fixed: its rebuild boundary is layout-transparent, in a row, a stack
/// that stretches it, a form and a grid.
#[test]
fn a_swapping_control_lays_out_as_a_fixed_one() {
    use crate::components::content::{Field, Form};
    use crate::theme::ControlStyle;
    use crate::view::{Checkbox, Row, Select, Slider};
    fn scene(fixed: Option<ControlStyle>) -> View {
        let pin = move |v: View| -> View { v };
        let style = move |b: Button| match fixed {
            Some(s) => b.control_style(s),
            None => b,
        };
        let _ = pin;
        let sel = |s: Select| match fixed {
            Some(f) => s.control_style(f),
            None => s,
        };
        let input = move || match fixed {
            Some(f) => TextInput::new().control_style(f),
            None => TextInput::new(),
        };
        Column::new()
            .child(
                Row::new()
                    .child(style(Button::new("One")))
                    .child(sel(Select::new(["A", "B"]).a11y_label("S")).grow())
                    .child(match fixed {
                        Some(f) => Slider::new(0.0, 1.0).a11y_label("L").control_style(f),
                        None => Slider::new(0.0, 1.0).a11y_label("L"),
                    }),
            )
            .child(match fixed {
                Some(f) => Checkbox::new("C").control_style(f),
                None => Checkbox::new("C"),
            })
            .child(Form::new().field(Field::new("Name", input)))
            .into()
    }
    let frames = |fixed| {
        let ui = themed_app(Platform::MacOS, Theme::aluminium(), move || scene(fixed));
        let mut out: Vec<_> = ui
            .widgets
            .iter()
            .map(|(id, w)| {
                (
                    format!("{:?} {:?}", w.kind, w.accessible_name()),
                    ui.absolute_frame(*id),
                )
            })
            .map(|(k, f)| format!("{k} {:.1},{:.1} {:.1}x{:.1}", f.x, f.y, f.width, f.height))
            .collect();
        out.sort();
        out
    };
    assert_eq!(frames(None), frames(Some(ControlStyle::Themed)));
}

/// The headless tier table is native for `Auto`, so under `Theme::macos`
/// a swapping control is native and lays out as a pinned native one.
#[test]
fn a_swapping_native_control_lays_out_as_a_pinned_native_one() {
    use crate::theme::ControlStyle;
    use crate::view::Checkbox;
    let frames = |fixed: Option<ControlStyle>| {
        let ui = themed_app(Platform::MacOS, Theme::macos(), move || {
            let c = Checkbox::new("C").test_id("c");
            let t = TextInput::new().test_id("t");
            match fixed {
                Some(f) => Column::new()
                    .child(c.control_style(f))
                    .child(t.control_style(f)),
                None => Column::new().child(c).child(t),
            }
            .into()
        });
        ["c", "t"].map(|id| ui.absolute_frame(ui.find_by_test_id(id).unwrap()))
    };
    assert_eq!(frames(None), frames(Some(ControlStyle::Native)));
}

// ---- Task 5: accessibility of themed state ----

/// Every control in a state other than its default: on, a value and range
/// away from the minimum, a later selection, typed text, indeterminate,
/// and (with `enabled` false) disabled.
fn stateful_form(tier: crate::theme::ControlStyle, enabled: bool) -> View {
    use crate::view::{
        Checkbox, NumberInput, ProgressBar, RadioGroup, SecureInput, Select, Slider, Switch,
    };
    Column::new()
        .child(Button::new("Save").enabled(enabled).control_style(tier))
        .child(
            Checkbox::new("Notify")
                .checked(|| true)
                .enabled(enabled)
                .control_style(tier),
        )
        .child(
            Switch::new()
                .checked(|| true)
                .a11y_label("Sync")
                .enabled(enabled)
                .control_style(tier),
        )
        .child(
            Slider::new(10.0, 50.0)
                .value(|| 35.0)
                .a11y_label("Volume")
                .enabled(enabled)
                .control_style(tier),
        )
        .child(
            Select::new(["Small", "Medium", "Large"])
                .selected(|| 2)
                .a11y_label("Size")
                .enabled(enabled)
                .control_style(tier),
        )
        .child(
            RadioGroup::new(["One", "Two", "Three"])
                .selected(|| 1)
                .a11y_label("Count")
                .enabled(enabled)
                .control_style(tier),
        )
        .child(
            ProgressBar::new()
                .indeterminate(|| true)
                .a11y_label("Sync")
                .control_style(tier),
        )
        .child(
            ProgressBar::new()
                .value(|| 0.3)
                .a11y_label("Upload")
                .control_style(tier),
        )
        .child(
            TextInput::new()
                .text(|| "Ada".to_string())
                .a11y_label("Name")
                .enabled(enabled)
                .control_style(tier),
        )
        .child(
            SecureInput::new()
                .text(|| "pw".to_string())
                .a11y_label("Password")
                .enabled(enabled)
                .control_style(tier),
        )
        .child(
            NumberInput::new(0.0, 10.0)
                .value(|| 4.0)
                .a11y_label("Copies")
                .enabled(enabled)
                .control_style(tier),
        )
        .into()
}

/// A themed control exposes its state (checked, value, selected,
/// indeterminate, disabled) with the role its native twin has: the
/// headless accessibility tree of the themed form equals the native one,
/// enabled and disabled.
#[test]
fn themed_state_reaches_the_accessibility_tree_as_native_state() {
    use crate::theme::ControlStyle;
    for enabled in [true, false] {
        let native = ui(move || stateful_form(ControlStyle::Native, enabled)).a11y_tree();
        let themed = ui(move || stateful_form(ControlStyle::Themed, enabled)).a11y_tree();
        for expected in [
            "checkbox \"Notify\" checked",
            "switch \"Sync\" checked",
            "slider \"Volume\" value=35",
            "pop-up-button \"Size\" selected=\"Large\"",
            "radio-group \"Count\" selected=\"Two\"",
            "progress \"Sync\" value=indeterminate",
            "text-field \"Name\" value=\"Ada\"",
            "spin-button \"Copies\" value=4",
        ] {
            assert!(native.contains(expected), "{expected} in\n{native}");
        }
        if !enabled {
            assert!(themed.contains("button \"Save\" disabled"), "{themed}");
        }
        assert_eq!(themed, native, "enabled: {enabled}");
    }
}

/// A themed slider, number input and progress bar carry their range as
/// the native ones do.
#[test]
fn a_themed_value_carries_its_range() {
    use crate::protocol::AccessibilityRole as R;
    use crate::theme::ControlStyle;
    let ui = ui(|| stateful_form(ControlStyle::Themed, true));
    let slider = ui.widget(super::tests::by_role(&ui, R::Slider));
    assert_eq!((slider.min, slider.max, slider.value), (10.0, 50.0, 35.0));
    let spin = ui
        .widgets
        .values()
        .find(|w| {
            w.a11y_role == Some(R::SpinButton) || w.kind == crate::protocol::WidgetKind::NumberInput
        })
        .expect("number input");
    assert_eq!((spin.min, spin.max, spin.value), (0.0, 10.0, 4.0));
}

/// What the Windows conformance driver does: pin `ControlStyle::Auto` to
/// `Native` through [`App::map_theme`], over whatever theme the app chose.
/// A theme that names a style (a kit's `Themed`) keeps it, and a switch of
/// the app's own theme still reaches the controls. (Replacing the app's
/// theme instead drew theme-rs in the system preset natively.)
#[test]
fn map_theme_adjusts_the_apps_own_theme_and_tracks_it() {
    use crate::protocol::WidgetKind;
    use crate::theme::ControlStyle;
    fn pin_auto(t: Theme) -> Theme {
        if t.control_style == ControlStyle::Auto {
            t.with_control_style(ControlStyle::Native)
        } else {
            t
        }
    }
    let save = || -> View { Button::new("Save").test_id("save").into() };
    // Where Auto resolves themed (Win32's capabilities).
    let caps = super::tests::windows_like;
    let unpinned = HeadlessUi::with_capabilities(App::new().window(Window::new("t", save)), caps());
    assert_eq!(
        tier_of(&unpinned, "save"),
        WidgetKind::Surface,
        "Auto is themed here"
    );

    // No app theme: the default, pinned.
    let ui = HeadlessUi::with_capabilities(
        App::new()
            .window(Window::new("t", save))
            .map_theme(pin_auto),
        caps(),
    );
    assert_eq!(tier_of(&ui, "save"), WidgetKind::Button);

    // The app's own theme, switched from Auto to an explicit Themed.
    let theme = signal(Theme::for_platform(Platform::Windows));
    let mut ui = HeadlessUi::with_capabilities(
        App::new()
            .theme(theme)
            .window(Window::new("t", save))
            .map_theme(pin_auto),
        caps(),
    );
    assert_eq!(tier_of(&ui, "save"), WidgetKind::Button, "Auto, pinned");
    theme.set(Theme::aluminium().with_control_style(ControlStyle::Themed));
    ui.flush();
    assert_eq!(
        tier_of(&ui, "save"),
        WidgetKind::Surface,
        "the app's switch reaches the controls, and its Themed is kept"
    );
}

/// A backend never sees a corner radius past half its widget's box: not
/// in the `Create` (the frame is not known yet when a pill kit's 999 is
/// set; the first frame clamps it inside the `Create`), and not in a
/// `SetProp` (a switch to a pill kit is clamped to the frame). Read from
/// the raw mutation stream, which is what a backend gets.
#[test]
fn no_mutation_carries_a_radius_past_half_the_box() {
    use crate::protocol::{Mutation, Prop, WidgetId};
    use crate::theme::kit::{DesignKit, RadiusScale};
    use crate::view::{Checkbox, Select};
    use std::collections::HashMap;
    let pill = || {
        DesignKit::aluminium()
            .radius(RadiusScale::pill(12.0))
            .build()
    };
    let sharp = || DesignKit::aluminium().radius(RadiusScale::sharp()).build();
    let check = |batch: &[Mutation], frames: &mut HashMap<WidgetId, crate::protocol::Rect>| {
        for m in batch {
            if let Mutation::SetFrame { id, frame } = m {
                frames.insert(*id, *frame);
            }
        }
        let mut seen = 0;
        for m in batch {
            let (id, props): (WidgetId, Vec<&Prop>) = match m {
                Mutation::Create { id, props, .. } => (*id, props.iter().collect()),
                Mutation::SetProp { id, prop } => (*id, vec![prop]),
                _ => continue,
            };
            for prop in props {
                let Prop::CornerRadius(r) = prop else {
                    continue;
                };
                let f = frames[&id];
                assert!(
                    *r <= f.width.min(f.height) / 2.0 + 0.5,
                    "radius {r} sent for a {}x{} widget",
                    f.width,
                    f.height
                );
                seen += 1;
            }
        }
        seen
    };
    for (first, then) in [(pill(), sharp()), (sharp(), pill())] {
        let theme = signal(first);
        let core = crate::UiCore::new(App::new().theme(theme).window(Window::new("t", || {
            Column::new()
                .child(Select::new(["One", "Two"]).a11y_label("Size"))
                .child(
                    Select::new(["One", "Two"])
                        .a11y_label("Tiny")
                        .width(80.0)
                        .height(12.0),
                )
                .child(Button::new("Save"))
                .child(Checkbox::new("Check"))
                .into()
        })));
        core.set_capabilities(crate::headless::headless_capabilities());
        core.set_measurer(crate::HeuristicMeasurer);
        let mut frames = HashMap::new();
        assert!(check(&core.init(), &mut frames) > 0, "radii at mount");
        theme.set(then);
        assert!(
            check(&core.flush(), &mut frames) > 0,
            "radii after the switch"
        );
    }
}

/// Review finding 6 (#47): an identity `App::map_theme` changes nothing,
/// even for a computed theme that reads the window's appearance. The
/// wrapped source is read with the window's environment, captured when
/// the window's theme is put in place, so a theme handle kept by the view
/// follows a switch to dark exactly as the unwrapped app's does.
#[test]
fn an_identity_map_theme_keeps_a_computed_themes_appearance() {
    use crate::protocol::Appearance;
    use crate::theme::{use_theme, ThemeHandle, ThemeSource};
    use std::cell::RefCell;
    use std::rc::Rc;
    let height = |mapped: bool| -> (f32, f32) {
        let kept: Rc<RefCell<Option<ThemeHandle>>> = Rc::default();
        let k = kept.clone();
        let mut app = App::new()
            .theme(ThemeSource::computed(|| {
                let mut t = Theme::for_platform(Platform::MacOS);
                t.metrics.control_height_regular = if use_theme().appearance() == Appearance::Dark {
                    51.0
                } else {
                    31.0
                };
                t
            }))
            .window(Window::new("t", move || {
                *k.borrow_mut() = Some(use_theme());
                Column::new().into()
            }));
        if mapped {
            app = app.map_theme(|t| t);
        }
        let mut ui = HeadlessUi::new(app);
        let read = || {
            kept.borrow()
                .as_ref()
                .expect("the view kept a handle")
                .with(|t| t.metrics.control_height_regular)
        };
        let light = read();
        ui.set_appearance(Appearance::Dark);
        ui.flush();
        (light, read())
    };
    assert_eq!(height(false), (31.0, 51.0), "the computed theme itself");
    assert_eq!(
        height(true),
        height(false),
        "an identity map changes nothing"
    );
}

/// Review finding 4 (#47): the accessibility state an app puts on a
/// control (selected, required) reaches the themed tier's element as it
/// reaches the native widget, static or reactive, for each control kind
/// with a themed composite.
#[test]
fn a11y_selected_and_required_reach_the_themed_element() {
    use crate::theme::ControlStyle;
    use crate::view::{Checkbox, RadioGroup, Select, Slider, Switch};
    let required = signal(true);
    let form = move |tier: ControlStyle| -> View {
        Column::new()
            .child(
                Checkbox::new("Agree")
                    .a11y_selected(true)
                    .a11y_required(true)
                    .control_style(tier)
                    .test_id("agree"),
            )
            .child(
                Switch::new()
                    .a11y_label("Sw")
                    .a11y_required(move || required.get())
                    .control_style(tier)
                    .test_id("switch"),
            )
            .child(
                Select::new(["A", "B"])
                    .a11y_label("Pick")
                    .a11y_required(true)
                    .control_style(tier)
                    .test_id("pick"),
            )
            .child(
                Slider::new(0.0, 1.0)
                    .a11y_label("Level")
                    .a11y_selected(true)
                    .control_style(tier)
                    .test_id("level"),
            )
            .child(
                RadioGroup::new(["X", "Y"])
                    .a11y_label("R")
                    .a11y_required(true)
                    .control_style(tier)
                    .test_id("radio"),
            )
            .child(
                Button::new("Go")
                    .a11y_selected(true)
                    .control_style(tier)
                    .test_id("go"),
            )
            .into()
    };
    let native = ui(move || form(ControlStyle::Native)).a11y_tree();
    let themed = ui(move || form(ControlStyle::Themed)).a11y_tree();
    for line in [
        "checkbox \"Agree\" id=\"agree\"",
        "switch \"Sw\" id=\"switch\"",
        "pop-up-button \"Pick\" id=\"pick\"",
        "slider \"Level\" id=\"level\"",
        "radio-group \"R\" id=\"radio\"",
        "button \"Go\" id=\"go\"",
    ] {
        let state = |tree: &str| -> Vec<&'static str> {
            let l = tree
                .lines()
                .find(|l| l.contains(line))
                .unwrap_or_else(|| panic!("{line} in {tree}"));
            ["selected", "required"]
                .into_iter()
                .filter(|s| l.split_whitespace().any(|w| w == *s))
                .collect()
        };
        assert!(
            !state(&native).is_empty(),
            "{line}: the native widget has state\n{native}"
        );
        assert_eq!(
            state(&themed),
            state(&native),
            "{line}\nnative:\n{native}\nthemed:\n{themed}"
        );
    }
}

/// Review finding 2 (#47): under a one-way source (`.text(..)`,
/// `.checked(..)`, `.value(..)` with no binding), what the user typed,
/// ticked or dragged survives a tier change, though the source never
/// changed; the remounted control still follows its source afterwards.
#[test]
fn a_tier_change_keeps_a_user_edit_under_a_one_way_source() {
    use crate::inspect::NativeAction;
    use crate::protocol::WidgetKind;
    use crate::view::{Checkbox, Slider};
    let theme = signal(Theme::macos());
    let text = signal(String::from("initial"));
    let ticked = signal(false);
    let level = signal(0.25);
    let mut ui = ui(move || {
        crate::theme::ThemeScope::new(
            theme,
            Column::new()
                .child(
                    TextInput::new()
                        .text(move || text.get())
                        .a11y_label("Name")
                        .test_id("name"),
                )
                .child(
                    Checkbox::new("Notify")
                        .checked(move || ticked.get())
                        .test_id("notify"),
                )
                .child(
                    Slider::new(0.0, 1.0)
                        .value(move || level.get())
                        .a11y_label("Level")
                        .test_id("level"),
                ),
        )
        .into()
    });
    assert_eq!(tier_of(&ui, "notify"), WidgetKind::Checkbox, "native first");
    let id = |ui: &HeadlessUi, t: &str| ui.find_by_test_id(t).unwrap();
    ui.type_text(id(&ui, "name"), "user edit");
    ui.perform(id(&ui, "notify"), &NativeAction::Toggle)
        .unwrap();
    ui.perform(id(&ui, "level"), &NativeAction::SetValue(0.75))
        .unwrap();
    ui.flush();

    theme.set(Theme::aluminium());
    ui.flush();
    assert_eq!(tier_of(&ui, "notify"), WidgetKind::Surface, "themed now");
    let tree = ui.a11y_tree();
    assert_eq!(ui.widget(id(&ui, "name")).text, "user edit", "{tree}");
    assert!(
        tree.contains("checkbox \"Notify\" id=\"notify\" checked"),
        "{tree}"
    );
    assert!(
        tree.contains("slider \"Level\" id=\"level\" value=0.75"),
        "{tree}"
    );

    // The source still drives the remounted controls.
    // (Setting `ticked` to the `false` it already holds is no change.)
    text.set("from the app".into());
    ticked.set(true);
    level.set(0.5);
    ui.flush();
    ticked.set(false);
    ui.flush();
    let tree = ui.a11y_tree();
    assert_eq!(ui.widget(id(&ui, "name")).text, "from the app", "{tree}");
    assert!(!tree.contains("id=\"notify\" checked"), "{tree}");
    assert!(
        tree.contains("slider \"Level\" id=\"level\" value=0.5"),
        "{tree}"
    );
}

/// Review round 2, finding 2 (#47): a tier change does not bring back an
/// edit the app has since reset. Bound to "A", the user types "B", the app
/// resets the binding to "A" (and unticks the box the user ticked), and a
/// theme change then shows "A" and an unticked box.
#[test]
fn a_tier_change_does_not_bring_back_an_edit_the_app_reset() {
    use crate::inspect::NativeAction;
    use crate::protocol::WidgetKind;
    use crate::view::Checkbox;
    let theme = signal(Theme::macos());
    let name = signal(String::from("A"));
    let ticked = signal(false);
    let mut ui = ui(move || {
        crate::theme::ThemeScope::new(
            theme,
            Column::new()
                .child(
                    TextInput::new()
                        .bind(name)
                        .a11y_label("Name")
                        .test_id("name"),
                )
                .child(Checkbox::new("Notify").bind(ticked).test_id("notify")),
        )
        .into()
    });
    let id = |ui: &HeadlessUi, t: &str| ui.find_by_test_id(t).unwrap();
    ui.type_text(id(&ui, "name"), "B");
    ui.perform(id(&ui, "notify"), &NativeAction::Toggle)
        .unwrap();
    ui.flush();
    assert_eq!(name.get(), "B");
    assert!(ticked.get());

    // Reset.
    name.set("A".into());
    ticked.set(false);
    ui.flush();
    assert_eq!(ui.widget(id(&ui, "name")).text, "A");

    theme.set(Theme::aluminium());
    ui.flush();
    assert_eq!(tier_of(&ui, "notify"), WidgetKind::Surface, "themed now");
    let tree = ui.a11y_tree();
    assert_eq!(ui.widget(id(&ui, "name")).text, "A", "{tree}");
    assert!(!tree.contains("id=\"notify\" checked"), "{tree}");
}

/// Review round 2, finding 2 (#47): under a one-way source, an edit the
/// app has overridden stays gone however many tier changes follow, even
/// if the source comes back to the value it had at the edit.
#[test]
fn a_one_way_edit_the_app_overrode_stays_gone_across_two_tier_changes() {
    let theme = signal(Theme::macos());
    let text = signal(String::from("initial"));
    let mut ui = ui(move || {
        crate::theme::ThemeScope::new(
            theme,
            Column::new().child(
                TextInput::new()
                    .text(move || text.get())
                    .a11y_label("Name")
                    .test_id("name"),
            ),
        )
        .into()
    });
    let name = |ui: &HeadlessUi| ui.widget(ui.find_by_test_id("name").unwrap()).text.clone();
    ui.type_text(ui.find_by_test_id("name").unwrap(), "user edit");
    ui.flush();

    theme.set(Theme::aluminium());
    ui.flush();
    assert_eq!(name(&ui), "user edit", "the first change keeps the edit");
    theme.set(Theme::macos());
    ui.flush();
    assert_eq!(name(&ui), "user edit", "so does the second");

    text.set("from the app".into());
    ui.flush();
    assert_eq!(name(&ui), "from the app");
    text.set("initial".into());
    ui.flush();
    assert_eq!(name(&ui), "initial");

    theme.set(Theme::aluminium());
    ui.flush();
    assert_eq!(name(&ui), "initial", "the overridden edit stays gone");
    theme.set(Theme::macos());
    ui.flush();
    assert_eq!(name(&ui), "initial", "after a second change too");
}

/// Review finding 1 (#47): a theme change that changes a focused text
/// editor's tier does not replace the editor mid-session (its selection,
/// an input method's composition and its undo live in the native widget,
/// and the core has no way to move them to a new one). It keeps its tier,
/// the same widget, focus and composition, until it loses focus; then it
/// changes, keeping its text. Other controls change at once.
#[test]
fn a_focused_text_editor_keeps_its_tier_until_it_loses_focus() {
    use crate::protocol::WidgetKind;
    use crate::view::Checkbox;
    let theme = signal(Theme::macos());
    let name = signal(String::from("Ada"));
    let mut ui = ui(move || {
        crate::theme::ThemeScope::new(
            theme,
            Column::new()
                .child(
                    TextInput::new()
                        .bind(name)
                        .a11y_label("Name")
                        .test_id("name"),
                )
                .child(Checkbox::new("Notify").test_id("notify")),
        )
        .into()
    });
    let field = ui.find_by_test_id("name").unwrap();
    ui.focus(field);
    ui.compose_text(field, "Ada か");
    ui.flush();

    theme.set(Theme::aluminium());
    ui.flush();
    assert_eq!(
        tier_of(&ui, "notify"),
        WidgetKind::Surface,
        "others change at once"
    );
    assert_eq!(ui.find_by_test_id("name"), Some(field), "the same editor");
    assert!(!in_chrome(&ui, "name"), "still native while focused");
    assert_eq!(ui.focused(), Some(field));
    assert!(ui.widget(field).composing, "the composition goes on");

    ui.commit_text(field, "Ada 火");
    ui.focus(ui.find_by_test_id("notify").unwrap());
    ui.flush();
    assert!(in_chrome(&ui, "name"), "changed once focus left");
    let editor = ui.find_by_test_id("name").unwrap();
    assert_ne!(editor, field, "a new editor, in chrome");
    assert_eq!(ui.widget(editor).text, "Ada 火");
    assert_eq!(name.get_untracked(), "Ada 火");
}

/// Review finding 3 (#47): with the Windows flip, `Auto` must not cost a
/// button its part in the keyboard model. On a backend that cannot give a
/// themed surface a default or cancel role (`surface_button_roles`) or a
/// shortcut (`surface_key_equivalents`), as AppKit and Win32 today, such a button
/// stays native under `Auto` (a plain button is themed); where the backend
/// can, it is themed and keeps them. Either way, with focus in a text
/// field, Return, Escape and the shortcut fire.
#[test]
fn auto_keeps_return_escape_and_shortcuts_working_on_every_backend() {
    use crate::protocol::{Shortcut, WidgetKind};
    let save_key = Shortcut::primary('s');
    for surface_keys in [false, true] {
        let mut caps = super::tests::windows_like();
        caps.surface_button_roles = surface_keys;
        caps.surface_key_equivalents = surface_keys;
        let (ok, on_ok) = counter();
        let (cancel, on_cancel) = counter();
        let (saved, on_save) = counter();
        let mut ui = HeadlessUi::with_capabilities(
            App::new().window(Window::new("t", move || {
                Column::new()
                    .child(TextInput::new().a11y_label("Name").test_id("name"))
                    .child(Button::new("Plain").test_id("plain"))
                    .child(
                        Button::new("Save")
                            .shortcut(save_key)
                            .on_click(on_save.clone())
                            .test_id("save"),
                    )
                    .child(
                        Button::new("Cancel")
                            .role(ButtonRole::Cancel)
                            .on_click(on_cancel.clone())
                            .test_id("cancel"),
                    )
                    .child(
                        Button::new("OK")
                            .role(ButtonRole::Default)
                            .on_click(on_ok.clone())
                            .test_id("ok"),
                    )
                    .into()
            })),
            caps,
        );
        let kind = |t: &str| ui.widget(ui.find_by_test_id(t).unwrap()).kind;
        assert_eq!(
            kind("plain"),
            WidgetKind::Surface,
            "Auto is themed on this backend"
        );
        let keyed = if surface_keys {
            WidgetKind::Surface
        } else {
            WidgetKind::Button
        };
        for t in ["save", "cancel", "ok"] {
            assert_eq!(kind(t), keyed, "surface keys {surface_keys}: {t}");
        }
        let name = ui.find_by_test_id("name").unwrap();
        let editor = ui
            .native_children(crate::protocol::NativeParent::SurfaceContent(name))
            .into_iter()
            .find(|c| ui.widget(*c).kind == WidgetKind::TextInput)
            .unwrap_or(name);
        ui.focus(editor);
        let window = ui.window_of(editor);
        ui.press_key(window, Key::Enter, Modifiers::NONE);
        ui.press_key(window, Key::Escape, Modifiers::NONE);
        ui.press_key(window, save_key.key, save_key.modifiers);
        assert_eq!(
            (ok.get(), cancel.get(), saved.get()),
            (1, 1, 1),
            "surface keys {surface_keys}: Return, Escape, the shortcut"
        );
    }
}

/// Review round 2, finding 3 (#47): keyboard beats appearance. On a
/// backend whose themed surfaces cannot take Return, Escape or a shortcut
/// (AppKit today; Win32 takes roles but not shortcuts), a default, cancel
/// or shortcut button stays native even
/// under a theme that names the themed tier (`Theme::aluminium`) or its
/// own explicit `Themed`; a plain button is themed. Return and Escape from
/// a text field click OK and Cancel once each, the shortcut Save.
#[test]
fn an_explicit_themed_theme_keeps_keyboard_buttons_native_where_surfaces_lack_keys() {
    use crate::protocol::{Shortcut, WidgetKind};
    use crate::theme::ControlStyle;
    use WidgetKind::{Button as Native, Surface as Themed};
    let save_key = Shortcut::primary('s');
    // AppKit: no surface roles or shortcuts. Win32: roles, no shortcuts.
    for (backend, caps, roles) in [
        ("appkit", super::tests::appkit_like(), Native),
        ("no keys or state", super::tests::plain_surfaces(), Themed),
    ] {
        let (ok, on_ok) = counter();
        let (cancel, on_cancel) = counter();
        let (saved, on_save) = counter();
        let mut ui = HeadlessUi::with_capabilities(
            App::new().window(Window::new("t", move || {
                crate::theme::ThemeScope::new(
                    signal(Theme::aluminium()),
                    Column::new()
                        .child(TextInput::new().a11y_label("Name").test_id("name"))
                        .child(Button::new("Plain").test_id("plain"))
                        .child(
                            Button::new("Save")
                                .shortcut(save_key)
                                .on_click(on_save.clone())
                                .test_id("save"),
                        )
                        .child(
                            Button::new("Cancel")
                                .role(ButtonRole::Cancel)
                                .on_click(on_cancel.clone())
                                .test_id("cancel"),
                        )
                        .child(
                            Button::new("OK")
                                .role(ButtonRole::Default)
                                .control_style(ControlStyle::Themed)
                                .on_click(on_ok.clone())
                                .test_id("ok"),
                        ),
                )
                .into()
            })),
            caps,
        );
        assert_eq!(tier_of(&ui, "plain"), Themed, "{backend}: plain");
        assert_eq!(tier_of(&ui, "save"), Native, "{backend}: shortcut");
        assert_eq!(tier_of(&ui, "cancel"), roles, "{backend}: cancel");
        assert_eq!(tier_of(&ui, "ok"), roles, "{backend}: default");
        let name = ui.find_by_test_id("name").unwrap();
        let editor = ui
            .native_children(crate::protocol::NativeParent::SurfaceContent(name))
            .into_iter()
            .find(|c| ui.widget(*c).kind == WidgetKind::TextInput)
            .unwrap_or(name);
        ui.focus(editor);
        let window = ui.window_of(editor);
        ui.press_key(window, Key::Enter, Modifiers::NONE);
        ui.press_key(window, Key::Escape, Modifiers::NONE);
        ui.press_key(window, save_key.key, save_key.modifiers);
        assert_eq!(
            (ok.get(), cancel.get(), saved.get()),
            (1, 1, 1),
            "{backend}: Return, Escape, the shortcut"
        );
    }
}

/// Review round 2, finding 4 (#47): accessibility beats appearance. On a
/// backend whose themed surfaces cannot report a control's state to
/// assistive technology (Win32, until it could), `Auto` keeps the checkbox, switch, radio group,
/// slider, progress bar and select native (a button and a text field are
/// themed); a theme that names the themed tier still themes them all.
/// `resolve_tier` says the same.
#[test]
fn auto_keeps_stateful_controls_native_where_surfaces_cannot_report_state() {
    use super::{resolve_tier, ControlKind, Tier};
    use crate::protocol::WidgetKind;
    use crate::theme::{ControlStyle, ThemeScope};
    use crate::view::{Checkbox, ProgressBar, RadioGroup, Select, Slider, Switch};
    let caps = super::tests::plain_surfaces();
    let stateful = [
        ("checkbox", WidgetKind::Checkbox, ControlKind::Checkbox),
        ("switch", WidgetKind::Switch, ControlKind::Switch),
        ("radio", WidgetKind::RadioGroup, ControlKind::RadioGroup),
        ("slider", WidgetKind::Slider, ControlKind::Slider),
        (
            "progress",
            WidgetKind::ProgressBar,
            ControlKind::ProgressBar,
        ),
        ("select", WidgetKind::Select, ControlKind::Select),
    ];
    let controls = || {
        Column::new()
            .child(Button::new("Plain").test_id("plain"))
            .child(TextInput::new().a11y_label("Name").test_id("name"))
            .child(Checkbox::new("Cb").test_id("checkbox"))
            .child(Switch::new().a11y_label("Sw").test_id("switch"))
            .child(RadioGroup::new(["X", "Y"]).a11y_label("R").test_id("radio"))
            .child(Slider::new(0.0, 1.0).a11y_label("Sl").test_id("slider"))
            .child(ProgressBar::new().a11y_label("P").test_id("progress"))
            .child(
                Select::new(["One", "Two"])
                    .a11y_label("S")
                    .test_id("select"),
            )
    };
    let auto = super::tests::ui_with(caps, move || {
        ThemeScope::control_style(ControlStyle::Auto, controls()).into()
    });
    assert_eq!(tier_of(&auto, "plain"), WidgetKind::Surface);
    assert!(in_chrome(&auto, "name"), "the text field is themed");
    for (t, native, kind) in stateful {
        assert_eq!(tier_of(&auto, t), native, "{t} stays native under Auto");
        assert_eq!(
            resolve_tier(kind, None, ControlStyle::Auto, &caps),
            Tier::Native,
            "{t}"
        );
    }
    let themed = super::tests::ui_with(caps, move || {
        ThemeScope::new(signal(Theme::aluminium()), controls()).into()
    });
    for (t, _, kind) in stateful {
        assert_eq!(tier_of(&themed, t), WidgetKind::Surface, "{t} is themed");
        assert_eq!(
            resolve_tier(kind, None, ControlStyle::Themed, &caps),
            Tier::Themed,
            "{t}"
        );
    }
}

/// A themed button keeps its shortcut (`Theme::aluminium` names the
/// themed tier): it fires from anywhere in the window, as a native one.
#[test]
fn a_themed_button_keeps_its_shortcut() {
    use crate::protocol::{Shortcut, WidgetKind};
    let (saved, on_save) = counter();
    let mut ui = themed_app(Platform::Windows, Theme::aluminium(), move || {
        Column::new()
            .child(TextInput::new().a11y_label("Name"))
            .child(
                Button::new("Save")
                    .shortcut(Shortcut::primary('s'))
                    .on_click(on_save.clone())
                    .test_id("save"),
            )
            .into()
    });
    let save = ui.find_by_test_id("save").unwrap();
    assert_eq!(ui.widget(save).kind, WidgetKind::Surface, "themed");
    // The headless backend is macOS: the host's primary arrives as ⌘
    // (WS-10B2's keyboard platform), on every host.
    assert_eq!(
        ui.widget(save).key_equivalent,
        Some(Shortcut::primary_for('s', Platform::MacOS))
    );
    let window = ui.window_of(save);
    ui.press_key(window, Key::Character('s'), Modifiers::PRIMARY);
    assert_eq!(saved.get(), 1);
}

/// Review round 2, finding 1 (#47): the focused-editor rule holds when a
/// rebuild around the editor reused it (the reconciler keeps the widget,
/// its focus and its composition, but the new build saw no focus report):
/// a theme switch afterwards still leaves the editor alone until it loses
/// focus.
#[test]
fn a_reused_focused_editor_keeps_its_tier_after_a_rebuild_around_it() {
    use crate::protocol::WidgetKind;
    use crate::view::{Checkbox, Dyn};
    let theme = signal(Theme::macos());
    let name = signal(String::from("Ada"));
    let around = signal(0u32);
    let mut ui = ui(move || {
        crate::theme::ThemeScope::new(
            theme,
            Dyn::new(move || {
                let _ = around.get();
                Column::new()
                    .child(
                        TextInput::new()
                            .bind(name)
                            .a11y_label("Name")
                            .test_id("name"),
                    )
                    .child(Checkbox::new("Notify").test_id("notify"))
                    .into()
            }),
        )
        .into()
    });
    let field = ui.find_by_test_id("name").unwrap();
    ui.focus(field);
    ui.compose_text(field, "Ada か");
    ui.flush();
    around.set(1);
    ui.flush();
    assert_eq!(
        ui.find_by_test_id("name"),
        Some(field),
        "the rebuild reused the editor"
    );
    assert_eq!(ui.focused(), Some(field));

    theme.set(Theme::aluminium());
    ui.flush();
    assert_eq!(
        tier_of(&ui, "notify"),
        WidgetKind::Surface,
        "others change at once"
    );
    assert_eq!(ui.find_by_test_id("name"), Some(field), "the same editor");
    assert!(ui.widget(field).composing, "the composition goes on");
    assert_eq!(ui.focused(), Some(field));

    ui.commit_text(field, "Ada 火");
    ui.focus(ui.find_by_test_id("notify").unwrap());
    ui.flush();
    assert!(in_chrome(&ui, "name"), "changed once focus left");
    assert_eq!(
        ui.widget(ui.find_by_test_id("name").unwrap()).text,
        "Ada 火"
    );
}

/// Sorbet capture (#53): on a light accent, whose text-on-accent colour is
/// near-black for contrast, an on switch's knob and a selected radio
/// button's dot still draw white (the knob with its own border), as the
/// platforms draw them.
#[test]
fn a_switch_knob_and_radio_dot_stay_white_on_a_light_accent() {
    use crate::protocol::Appearance;
    use crate::protocol::{Rgba, WidgetKind};
    use crate::theme::kit::DesignKit;
    use crate::theme::{ColorToken, ThemeScope};
    use crate::view::{RadioGroup, Switch};
    let white = Rgba::rgb(255, 255, 255);
    let kit = DesignKit::aluminium()
        .accent(Rgba::rgb(255, 176, 64))
        .build();
    let on_accent = kit.resolve(ColorToken::OnAccent, Appearance::Light);
    assert_ne!(
        on_accent,
        crate::protocol::ColorValue::Rgba(white),
        "the precondition: text on this accent is dark"
    );
    let ui = ui(move || {
        ThemeScope::new(
            signal(kit.clone()),
            Column::new()
                .child(Switch::new().checked(|| true).a11y_label("On"))
                .child(RadioGroup::new(["X", "Y"]).selected(|| 0).a11y_label("R")),
        )
        .into()
    });
    let dots: Vec<_> = ui
        .widgets
        .values()
        .filter(|w| w.kind == WidgetKind::Shape && w.fill.is_some() && !w.hidden)
        .map(|w| w.fill)
        .collect();
    assert_eq!(dots, vec![Some(white)], "one visible dot, white");
    let knobs: Vec<_> = ui
        .widgets
        .values()
        .filter(|w| w.kind == WidgetKind::Surface && w.background == Some(white))
        .collect();
    assert!(
        knobs
            .iter()
            .any(|w| w.border_width > 0.0 && w.border_color.is_some()),
        "a white knob with its own border"
    );
}

/// An on switch's knob and a selected radio button's dot as drawn under
/// `theme`, themed, in `appearance`, with the platform asking for more
/// contrast or not.
fn drawn_marks(
    theme: Theme,
    appearance: crate::protocol::Appearance,
    increase_contrast: bool,
) -> (crate::protocol::Rgba, crate::protocol::Rgba) {
    use crate::protocol::{Environment, WidgetKind};
    use crate::theme::{ControlStyle, ThemeScope};
    use crate::view::{RadioGroup, Switch};
    let mut ui = ui(move || {
        ThemeScope::new(
            signal(theme.clone()),
            Column::new()
                .child(
                    Switch::new()
                        .checked(|| true)
                        .a11y_label("On")
                        .control_style(ControlStyle::Themed),
                )
                .child(
                    RadioGroup::new(["X", "Y"])
                        .selected(|| 0)
                        .a11y_label("R")
                        .control_style(ControlStyle::Themed),
                ),
        )
        .into()
    });
    ui.set_appearance(appearance);
    ui.set_environment(Environment {
        increase_contrast,
        ..Environment::default()
    });
    ui.flush();
    let dot = ui
        .widgets
        .values()
        .find(|w| w.kind == WidgetKind::Shape && w.fill.is_some() && !w.hidden)
        .and_then(|w| w.fill)
        .expect("the dot");
    // The thumb is the shown surface with nothing in it (a Fluent knob
    // has no border).
    let knob = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::Surface && !w.hidden)
        .filter(|(id, _)| {
            ui.native_children(crate::protocol::NativeParent::SurfaceContent(**id))
                .is_empty()
        })
        .filter_map(|(_, w)| w.background)
        .collect::<Vec<_>>();
    assert_eq!(knob.len(), 1, "one thumb");
    (knob[0], dot)
}

/// The knob and dot are measured against the fill they sit on, the
/// switch's and radio button's own selected background, not the theme's
/// accent: with both overridden to near-black in a dark kit, white reads
/// at 19:1 and stays white at high contrast (the accent's dark label
/// would vanish into the fill).
#[test]
fn a_knob_and_dot_are_measured_on_their_controls_own_fill() {
    use crate::protocol::{Appearance, Rgba};
    use crate::theme::kit::{color_space::contrast_ratio, DesignKit};
    use crate::theme::Color;
    const WHITE: Rgba = Rgba::rgb(255, 255, 255);
    let fill = Rgba::rgb(0x0D, 0x0D, 0x0D);
    let mut theme = DesignKit::aluminium().build();
    for c in [&mut theme.components.switch, &mut theme.components.radio] {
        c.selected = c.selected.background(Color::Rgba(fill));
    }
    for high in [false, true] {
        let (knob, dot) = drawn_marks(theme.clone(), Appearance::Dark, high);
        assert_eq!((knob, dot), (WHITE, WHITE), "high {high}");
        assert!(contrast_ratio(knob, fill) >= 3.0);
    }
}

/// Round 2 (#112): a translucent fill is measured as it shows, over the
/// window. Both selected backgrounds at #FFFFFF1A in the dark Aluminium
/// kit show as a dark grey (#282929), white reads on it, and the marks stay
/// white at high contrast rather than taking the accent's dark label
/// (#0D0D0D, 1.33:1), which opaque white would call for.
#[test]
fn a_knob_and_dot_on_a_translucent_fill_are_measured_as_it_shows() {
    use crate::protocol::{Appearance, Rgba};
    use crate::theme::kit::DesignKit;
    use crate::theme::Color;
    const WHITE: Rgba = Rgba::rgb(255, 255, 255);
    let mut theme = DesignKit::aluminium().build();
    for c in [&mut theme.components.switch, &mut theme.components.radio] {
        c.selected = c
            .selected
            .background(Color::Rgba(Rgba::new(255, 255, 255, 0x1A)));
    }
    for high in [false, true] {
        let marks = drawn_marks(theme.clone(), Appearance::Dark, high);
        assert_eq!(marks, (WHITE, WHITE), "high {high}");
    }
}

/// A mounted switch and radio group with every colour the core emitted
/// for them, as sent: system colours stay system colours, so a test can
/// give them the values of a live palette the core does not know.
struct Painted {
    ui: HeadlessUi,
    appearance: crate::protocol::Appearance,
    window: Option<crate::protocol::ColorValue>,
    background: std::collections::HashMap<crate::protocol::WidgetId, crate::protocol::ColorValue>,
    fill: std::collections::HashMap<crate::protocol::WidgetId, crate::protocol::ColorValue>,
}

/// A system palette the platform might report: the guarantees the OS makes
/// (its text on its accent, on a selection, on a window or control) hold,
/// the values are its own.
type Palette = fn(crate::protocol::SystemColor) -> crate::protocol::Rgba;

impl Painted {
    /// `view` under `theme` (the app's theme, so the window paints the
    /// theme's background), its window in `appearance`.
    fn mount(theme: Theme, appearance: crate::protocol::Appearance, view: fn() -> View) -> Self {
        use crate::protocol::{Event, WindowId};
        let app = App::new().theme(theme).window(Window::new("t", view));
        let core = crate::runtime::UiCore::new(app);
        core.set_measurer(crate::protocol::HeuristicMeasurer);
        let ui = HeadlessUi::from_core(core, crate::headless::headless_capabilities());
        let mut painted = Painted {
            ui,
            appearance,
            window: None,
            background: Default::default(),
            fill: Default::default(),
        };
        let batch = painted.ui.core().init();
        painted.apply(batch);
        // Reported here rather than by the headless window, so the batch
        // it causes is recorded too.
        let batch = painted
            .ui
            .core()
            .handle_event(Event::WindowAppearanceChanged {
                window: WindowId(1),
                appearance,
            });
        painted.apply(batch);
        let batch = painted.ui.core().flush();
        painted.apply(batch);
        painted
    }

    /// Every recorded colour is the one the headless tree holds (system
    /// colours as its stand-ins): no batch went unrecorded.
    fn check_recorded(&self) {
        for (id, c) in &self.background {
            assert_eq!(
                self.ui.widgets[id].background,
                Some(c.placeholder_rgba()),
                "{id:?}"
            );
        }
        for (id, c) in &self.fill {
            assert_eq!(
                self.ui.widgets[id].fill,
                Some(c.placeholder_rgba()),
                "{id:?}"
            );
        }
    }

    /// An on switch and a radio group with its first button selected,
    /// themed.
    fn toggles() -> View {
        use crate::theme::ControlStyle;
        use crate::view::{RadioGroup, Switch};
        Column::new()
            .child(
                Switch::new()
                    .checked(|| true)
                    .a11y_label("On")
                    .control_style(ControlStyle::Themed),
            )
            .child(
                RadioGroup::new(["X", "Y"])
                    .selected(|| 0)
                    .a11y_label("R")
                    .control_style(ControlStyle::Themed),
            )
            .into()
    }

    fn apply(&mut self, batch: Vec<crate::protocol::Mutation>) {
        use crate::protocol::{Mutation, Prop, WindowBackground};
        for m in &batch {
            let mut prop = |id, prop: &Prop| match prop {
                Prop::Background(v) => {
                    self.background.insert(id, *v);
                }
                Prop::Fill(Some(v)) => {
                    self.fill.insert(id, *v);
                }
                Prop::Fill(None) => {
                    self.fill.remove(&id);
                }
                _ => {}
            };
            match m {
                Mutation::Create { id, props, .. } => props.iter().for_each(|p| prop(*id, p)),
                Mutation::SetProp { id, prop: p } => prop(*id, p),
                Mutation::CreateWindow { background, .. }
                | Mutation::SetWindowBackground { background, .. } => {
                    self.window = match background {
                        WindowBackground::Solid(c) => Some(*c),
                        _ => None,
                    };
                }
                _ => {}
            }
        }
        self.ui.apply_mutations(batch);
    }

    /// The knob (the shown surface with nothing in it) and the dot (the
    /// shown shape), and the colours emitted for them.
    fn marks(&self) -> [(crate::protocol::WidgetId, crate::protocol::ColorValue); 2] {
        use crate::protocol::{NativeParent, WidgetKind};
        self.check_recorded();
        let shown = |id: &crate::protocol::WidgetId| !self.ui.widgets[id].hidden;
        let knobs: Vec<_> = self
            .background
            .iter()
            .filter(|(id, _)| shown(id) && self.ui.widgets[id].kind == WidgetKind::Surface)
            .filter(|(id, _)| {
                self.ui
                    .native_children(NativeParent::SurfaceContent(**id))
                    .is_empty()
            })
            .map(|(id, c)| (*id, *c))
            .collect();
        assert_eq!(knobs.len(), 1, "one knob");
        let dots: Vec<_> = self
            .fill
            .iter()
            .filter(|(id, _)| shown(id) && self.ui.widgets[id].kind == WidgetKind::Shape)
            .map(|(id, c)| (*id, *c))
            .collect();
        assert_eq!(dots.len(), 1, "one dot");
        [knobs[0], dots[0]]
    }

    /// The contrast of the colour emitted for `id` against what shows under
    /// it: the window, then each enclosing native widget's background, each
    /// composited over the last, system colours at `palette`'s values.
    fn contrast(
        &self,
        id: crate::protocol::WidgetId,
        mark: crate::protocol::ColorValue,
        palette: Palette,
    ) -> f64 {
        use crate::protocol::{Appearance, ColorValue, NativeParent, Rgba};
        use crate::theme::kit::color_space::{composite, contrast_ratio};
        let rgba = |c: ColorValue| match c {
            ColorValue::Rgba(c) => c,
            ColorValue::System(s) => palette(s),
        };
        let mut chain = Vec::new();
        let mut parent = self.ui.widgets[&id].parent;
        loop {
            let up = match parent {
                NativeParent::Window(_) => break,
                NativeParent::SurfaceContent(p) | NativeParent::ScrollContent(p) => p,
                NativeParent::SplitPane { split, .. } => split,
                NativeParent::TableCell(cell) => cell.table,
            };
            chain.push(up);
            parent = self.ui.widgets[&up].parent;
        }
        let base = match self.appearance {
            Appearance::Dark => Rgba::rgb(0, 0, 0),
            _ => Rgba::rgb(255, 255, 255),
        };
        let mut under = self.window.map_or(base, |w| composite(rgba(w), base));
        for ancestor in chain.into_iter().rev() {
            if let Some(&bg) = self.background.get(&ancestor) {
                under = composite(rgba(bg), under);
            }
        }
        contrast_ratio(composite(rgba(mark), under), under)
    }
}

/// Live palettes the core cannot know: Windows light with a user's yellow
/// accent, Windows dark, the Aquatic contrast theme, macOS light and dark.
const PALETTES: [(&str, Palette); 5] = [
    ("windows light, yellow accent", |s| {
        live(s, LIGHT, (0xFF, 0xB9, 0x00), (0, 0, 0))
    }),
    ("windows dark", |s| {
        live(s, DARK, (0x60, 0xCD, 0xFF), (0, 0, 0))
    }),
    ("aquatic", |s| {
        live(s, DARK, (0x8E, 0xE3, 0xF0), (0x26, 0x3B, 0x50))
    }),
    ("macos light", |s| {
        live(s, LIGHT, (0x00, 0x7A, 0xFF), (255, 255, 255))
    }),
    ("macos dark", |s| {
        live(s, DARK, (0x0A, 0x84, 0xFF), (255, 255, 255))
    }),
];

/// (window, control, label) of a light and a dark palette.
const LIGHT: [(u8, u8, u8); 3] = [(0xF3, 0xF3, 0xF3), (0xFF, 0xFF, 0xFF), (0x1B, 0x1B, 0x1B)];
const DARK: [(u8, u8, u8); 3] = [(0x20, 0x20, 0x20), (0x2D, 0x2D, 0x2D), (0xFF, 0xFF, 0xFF)];

fn live(
    s: crate::protocol::SystemColor,
    [window, control, label]: [(u8, u8, u8); 3],
    accent: (u8, u8, u8),
    on_accent: (u8, u8, u8),
) -> crate::protocol::Rgba {
    use crate::protocol::{Rgba, SystemColor as S};
    let rgb = |(r, g, b): (u8, u8, u8)| Rgba::rgb(r, g, b);
    match s {
        S::Accent | S::SelectedContentBackground | S::Link => rgb(accent),
        S::TextOnAccent | S::SelectedContentText => rgb(on_accent),
        S::WindowBackground => rgb(window),
        S::ControlBackground => rgb(control),
        S::Separator => Rgba::new(label.0, label.1, label.2, 40),
        S::Label | S::SecondaryLabel | S::TertiaryLabel | S::PlaceholderText => rgb(label),
    }
}

/// How a test overrides the selected fill of the switch and radio button.
#[derive(Clone, Copy, Debug)]
enum FillOverride {
    /// The theme's own (the accent).
    Own,
    /// `selected.background` set to this colour.
    Selected(crate::theme::Color),
    /// `selected.background` cleared and `rest.background` set to this
    /// colour, which the selected state then inherits.
    Inherited(crate::theme::Color),
}

fn with_fill(mut theme: Theme, fill: FillOverride) -> Theme {
    for c in [&mut theme.components.switch, &mut theme.components.radio] {
        match fill {
            FillOverride::Own => {}
            FillOverride::Selected(color) => c.selected.background = Some(color),
            FillOverride::Inherited(color) => {
                c.selected.background = None;
                c.rest.background = Some(color);
            }
        }
    }
    theme
}

/// Round 3 (#112), case 1: a selected state that sets no fill inherits the
/// resting one, and the marks are chosen against what is painted. With the
/// switch's and radio button's resting fill white and no selected fill,
/// the painted fill is white, and the marks are not white on it (1.00:1
/// when chosen against the accent).
#[test]
fn a_knob_and_dot_on_an_inherited_fill_read_on_it() {
    use crate::protocol::{Appearance, Rgba};
    use crate::theme::kit::DesignKit;
    use crate::theme::Color;
    let white = Color::Rgba(Rgba::rgb(255, 255, 255));
    for appearance in [Appearance::Light, Appearance::Dark] {
        let theme = with_fill(
            DesignKit::aluminium().build(),
            FillOverride::Inherited(white),
        );
        let painted = Painted::mount(theme, appearance, Painted::toggles);
        for (id, mark) in painted.marks() {
            let ratio = painted.contrast(id, mark, PALETTES[0].1);
            assert!(ratio >= 3.0, "{appearance:?}: {mark:?} at {ratio:.2}:1");
        }
    }
}

/// Round 3 (#112), case 3: a system fill takes the platform's own text
/// colour for it, which reads in whatever palette is live. An app asking
/// for `Contrast::High` while Windows is in ordinary light mode, with the
/// fills at the system control background, gets `Label` marks: they read
/// on Windows' light control background, where the contrast theme's
/// values (a black control) would have kept white ones (1.00:1).
#[test]
fn a_knob_and_dot_on_a_system_control_fill_take_its_text_colour() {
    use crate::protocol::{Appearance, ColorValue, SystemColor};
    use crate::theme::kit::DesignKit;
    use crate::theme::{Color, Contrast};
    let theme = with_fill(
        DesignKit::fluent()
            .contrast(Contrast::High)
            .build_for(Platform::Windows),
        FillOverride::Selected(Color::System(SystemColor::ControlBackground)),
    );
    let painted = Painted::mount(theme, Appearance::Light, Painted::toggles);
    for (id, mark) in painted.marks() {
        assert_eq!(mark, ColorValue::System(SystemColor::Label));
        for (name, palette) in PALETTES {
            let ratio = painted.contrast(id, mark, palette);
            assert!(ratio >= 3.0, "{name}: {ratio:.2}:1");
        }
    }
}

/// Round 3 (#112), case 3: on a system accent the marks are the platform's
/// text on its accent, whatever accent the user picked. With the Windows
/// system-accent kit and a user's yellow accent (#FFB900), white, which
/// the reference blue would have kept, reads at 1.6:1; `TextOnAccent`
/// (black there) reads.
#[test]
fn a_knob_and_dot_on_a_system_accent_take_the_platforms_on_accent() {
    use crate::protocol::{Appearance, ColorValue, SystemColor};
    use crate::theme::kit::{Accent, DesignKit};
    use crate::theme::Contrast;
    for contrast in [Contrast::Standard, Contrast::High] {
        let theme = DesignKit::aluminium()
            .accent(Accent::System)
            .contrast(contrast)
            .build_for(Platform::Windows);
        for appearance in [Appearance::Light, Appearance::Dark] {
            let painted = Painted::mount(theme.clone(), appearance, Painted::toggles);
            for (id, mark) in painted.marks() {
                let place = format!("{contrast:?} {appearance:?}");
                assert_eq!(
                    mark,
                    ColorValue::System(SystemColor::TextOnAccent),
                    "{place}"
                );
                for (name, palette) in PALETTES {
                    let ratio = painted.contrast(id, mark, palette);
                    assert!(ratio >= 3.0, "{place} {name}: {ratio:.2}:1");
                }
            }
        }
    }
}

/// Round 2 (#112): the on-accent rule is for an accent fill only. With
/// both selected fills at the system control background in the Windows
/// system-accent kit, the marks are the platform's text on that
/// background (`Label`), not its text on the accent (black on #202020 in
/// dark, 1.29:1).
#[test]
fn a_knob_and_dot_on_a_non_accent_system_fill_are_not_on_accent() {
    use crate::protocol::{Appearance, ColorValue, SystemColor};
    use crate::theme::kit::{Accent, DesignKit};
    use crate::theme::Color;
    let theme = with_fill(
        DesignKit::aluminium()
            .accent(Accent::System)
            .build_for(Platform::Windows),
        FillOverride::Selected(Color::System(SystemColor::ControlBackground)),
    );
    for appearance in [Appearance::Light, Appearance::Dark] {
        let painted = Painted::mount(theme.clone(), appearance, Painted::toggles);
        for (id, mark) in painted.marks() {
            assert_eq!(
                mark,
                ColorValue::System(SystemColor::Label),
                "{appearance:?}"
            );
            for (name, palette) in PALETTES {
                let ratio = painted.contrast(id, mark, palette);
                assert!(ratio >= 3.0, "{appearance:?} {name}: {ratio:.2}:1");
            }
        }
    }
}

/// Round 3 (#112), case 2, a KNOWN LIMIT (listed in the PR): a
/// translucent fill on a surface other than the window. The core does not
/// know the surface a control sits on, so it composites the fill over the
/// window: #FFFFFF1A in the dark Aluminium kit on a white surface shows
/// near-white, while the marks are chosen for #282929 (white, 1.00:1).
/// Ignored until the core can tell a control its backdrop.
#[test]
#[ignore = "known limit (#112 round 3, case 2): the core does not know a control's backdrop"]
fn a_knob_and_dot_on_a_translucent_fill_over_a_white_surface_read_on_it() {
    use crate::protocol::{Appearance, Rgba};
    use crate::theme::kit::DesignKit;
    use crate::theme::{Color, Contrast};
    use crate::view::Surface;
    fn on_white() -> View {
        Surface::new()
            .background(Color::Rgba(Rgba::rgb(255, 255, 255)))
            .child(Painted::toggles())
            .into()
    }
    let theme = with_fill(
        DesignKit::aluminium().contrast(Contrast::High).build(),
        FillOverride::Selected(Color::Rgba(Rgba::new(255, 255, 255, 0x1A))),
    );
    let painted = Painted::mount(theme, Appearance::Dark, on_white);
    for (id, mark) in painted.marks() {
        let ratio = painted.contrast(id, mark, PALETTES[0].1);
        assert!(ratio >= 3.0, "{mark:?} at {ratio:.2}:1");
    }
}

/// Whatever the fill under them, the knob and dot a kit draws read at 3:1
/// against what the mounted tree shows under them, under every live
/// palette: measured on the emitted colours and the window and enclosing
/// backgrounds, not with the core's own model. Kits with their own accent
/// and the system's, on every platform, light and dark, standard and high
/// contrast; fills: the theme's own, opaque dark, light and mid grey,
/// translucent white and black, the system accent, selection, control and
/// window backgrounds, and a white resting fill the selected state
/// inherits.
#[test]
fn a_knob_and_dot_read_at_3_to_1_on_any_fill() {
    use crate::protocol::{Appearance, Rgba, SystemColor as S};
    use crate::theme::kit::{Accent, DesignKit};
    use crate::theme::{Color, Contrast};
    let rgba = |r, g, b, a| Color::Rgba(Rgba::new(r, g, b, a));
    let fills = [
        FillOverride::Own,
        FillOverride::Selected(rgba(0x0D, 0x0D, 0x0D, 255)),
        FillOverride::Selected(rgba(0xF4, 0xF4, 0xF4, 255)),
        FillOverride::Selected(rgba(0x80, 0x80, 0x80, 255)),
        FillOverride::Selected(rgba(255, 255, 255, 0x1A)),
        FillOverride::Selected(rgba(0, 0, 0, 0x1A)),
        FillOverride::Selected(Color::System(S::Accent)),
        FillOverride::Selected(Color::System(S::SelectedContentBackground)),
        FillOverride::Selected(Color::System(S::ControlBackground)),
        FillOverride::Selected(Color::System(S::WindowBackground)),
        FillOverride::Inherited(rgba(255, 255, 255, 255)),
    ];
    let mut failures = Vec::new();
    for kit in [
        DesignKit::aluminium(),
        DesignKit::sorbet(),
        DesignKit::fluent(),
    ] {
        for accent in [None, Some(Accent::System)] {
            for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
                for contrast in [Contrast::Standard, Contrast::High] {
                    let mut k = kit.clone().contrast(contrast);
                    if let Some(a) = accent {
                        k = k.accent(a);
                    }
                    let theme = k.build_for(platform);
                    for appearance in [Appearance::Light, Appearance::Dark] {
                        for fill in fills {
                            let painted = Painted::mount(
                                with_fill(theme.clone(), fill),
                                appearance,
                                Painted::toggles,
                            );
                            for (id, mark) in painted.marks() {
                                for (name, palette) in PALETTES {
                                    let ratio = painted.contrast(id, mark, palette);
                                    if ratio < 3.0 {
                                        failures.push(format!(
                                            "{} {accent:?} {platform:?} {contrast:?} \
                                             {appearance:?} {fill:?} under {name}: \
                                             {mark:?} at {ratio:.2}:1",
                                            kit.name
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// At high contrast a kit's accent lightens under a dark label, so a white
/// knob or dot could fall to 2.7:1 on it. There they take the label's
/// colour; wherever white reads at 3:1, and at standard contrast, they stay
/// white. Follows the platform's contrast setting without a rebuild.
#[test]
fn a_switch_knob_and_radio_dot_stand_out_on_a_high_contrast_accent() {
    use crate::protocol::{Appearance, ColorValue, Rgba};
    use crate::theme::kit::{color_space::contrast_ratio, DesignKit};
    use crate::theme::{ColorToken, Theme};
    const WHITE: Rgba = Rgba::rgb(255, 255, 255);
    let marks = drawn_marks;
    for kit in [
        DesignKit::aluminium(),
        DesignKit::fluent(),
        DesignKit::graphite(),
        DesignKit::sorbet(),
        DesignKit::paper(),
    ] {
        let theme = kit.build();
        for appearance in [Appearance::Light, Appearance::Dark] {
            for high in [false, true] {
                let color = |token| match theme.resolve_with(token, appearance, high) {
                    ColorValue::Rgba(c) => c,
                    other => panic!("{other:?}"),
                };
                let accent = color(ColorToken::Accent);
                let (knob, dot) = marks(theme.clone(), appearance, high);
                let place = format!("{} {appearance:?} high {high}", kit.name);
                assert_eq!(knob, dot, "{place}");
                let ratio = contrast_ratio(knob, accent);
                assert!(ratio >= 3.0, "{place}: {ratio:.2}:1");
                let white_reads = contrast_ratio(WHITE, accent) >= 3.0;
                let want = if white_reads {
                    WHITE
                } else {
                    color(ColorToken::OnAccent)
                };
                assert_eq!(knob, want, "{place}");
                assert_eq!(white_reads, !(high && appearance == Appearance::Dark));
            }
        }
    }
    // A preset's marks are its platform's, at either contrast: white on
    // macOS and GNOME, WinUI's text-on-accent knob on Fluent (#102).
    for (preset, white) in [
        (Theme::macos(), true),
        (Theme::fluent(), false),
        (Theme::adwaita(), true),
    ] {
        let high = marks(preset.clone(), Appearance::Dark, true);
        assert_eq!(high, marks(preset, Appearance::Dark, false));
        if white {
            assert_eq!(high, (WHITE, WHITE), "a preset's marks stay white");
        }
    }
}

/// The Fluent switch is WinUI's ToggleSwitch: a 40 by 20 track (whatever
/// the small control height, 24 in Fluent) with a 12-point knob, 4 points
/// of track around it, without a border or a shadow, in the text-on-accent
/// colour when on and the secondary text colour when off. The standard
/// knob keeps its own border and white fill (#53).
#[test]
fn a_fluent_switch_knob_is_the_winui_knob() {
    use crate::protocol::{Appearance, WidgetKind};
    use crate::theme::ColorToken;
    use crate::view::Switch;
    let theme = Theme::fluent().with_control_style(crate::theme::ControlStyle::Themed);
    assert_eq!(
        theme.components.switch.rest.resolved_size(&theme),
        (Some(40.0), Some(20.0)),
        "WinUI's track"
    );
    let ui = themed_app(Platform::Windows, theme.clone(), || {
        Column::new()
            .child(
                Switch::new()
                    .checked(|| true)
                    .a11y_label("On")
                    .test_id("on"),
            )
            .child(Switch::new().a11y_label("Off").test_id("off"))
            .into()
    });
    let resolve = |t: ColorToken| match theme.resolve(t, Appearance::Light) {
        crate::protocol::ColorValue::Rgba(c) => c,
        // The headless backend's stand-in for a system colour.
        crate::protocol::ColorValue::System(c) => c.placeholder_rgba(),
    };
    for (id, fill) in [
        ("on", ColorToken::OnAccent),
        ("off", ColorToken::SecondaryLabel),
    ] {
        let switch = ui.absolute_frame(ui.find_by_test_id(id).unwrap());
        let knobs: Vec<_> = ui
            .widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::Surface && !w.hidden)
            .filter(|(_, w)| w.background == Some(resolve(fill)))
            .map(|(&wid, w)| (ui.absolute_frame(wid), w))
            .filter(|(f, _)| {
                f.width < switch.width / 2.0
                    && f.y >= switch.y
                    && f.y + f.height <= switch.y + switch.height
            })
            .collect();
        assert_eq!(
            knobs.len(),
            1,
            "{id}: one knob in the text colour on its track"
        );
        let (f, knob) = knobs[0];
        assert_eq!((f.width, f.height), (12.0, 12.0), "{id}: WinUI's knob");
        let track = ui
            .widgets
            .keys()
            .map(|&wid| ui.absolute_frame(wid))
            .find(|t| {
                (t.width, t.height) == (40.0, 20.0)
                    && t.x <= f.x
                    && f.x + f.width <= t.x + t.width
                    && t.y <= f.y
                    && f.y + f.height <= t.y + t.height
            })
            .unwrap_or_else(|| panic!("{id}: a 40 by 20 track around the knob"));
        assert_eq!(
            f.y - track.y,
            4.0,
            "{id}: 4 points of track around the knob"
        );
        let end = if id == "on" {
            track.x + track.width - (f.x + f.width)
        } else {
            f.x - track.x
        };
        assert_eq!(end, 4.0, "{id}: the knob 4 points from its end");
        assert_eq!(knob.border_width, 0.0, "{id}: no border");
        assert!(knob.shadow.is_none(), "{id}: no shadow");
    }
}

/// A themed switch is as wide as its own track, whatever the native
/// switch's width on the platform and the kit's control height, and is not
/// squeezed below it; the app's own width wins.
#[test]
fn a_themed_switch_is_as_wide_as_its_track() {
    use crate::theme::kit::DesignKit;
    use crate::view::{Row, Switch};
    for height in [24.0, 32.0, 40.0, 56.0] {
        let theme = DesignKit::aluminium().control_height(height).build();
        let track = theme.components.switch.rest.resolved_size(&theme);
        let (track, tall) = (track.0.unwrap(), track.1.unwrap());
        for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
            let ui = themed_app(platform, theme.clone(), || {
                Column::new()
                    .child(Switch::new().a11y_label("Free").test_id("free"))
                    .child(
                        Row::new()
                            .width(30.0)
                            .child(Switch::new().a11y_label("Tight").test_id("tight"))
                            .child(Button::new("A button that is wide")),
                    )
                    .child(Switch::new().a11y_label("App").width(200.0).test_id("app"))
                    .into()
            });
            let frame = |t: &str| ui.absolute_frame(ui.find_by_test_id(t).unwrap());
            let name = format!("{platform:?}, control height {height}");
            for t in ["free", "tight"] {
                let f = frame(t);
                assert!(
                    (f.width - track).abs() < 0.51,
                    "{name}, {t}: {f:?}, {track}"
                );
                assert!(f.height + 0.51 >= tall, "{name}, {t}: {f:?}, {tall}");
            }
            assert_eq!(frame("app").width, 200.0, "{name}");
        }
    }
}
