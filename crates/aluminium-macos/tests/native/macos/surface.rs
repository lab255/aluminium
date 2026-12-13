//! Surfaces: clipping, children inside the material, and clickable surfaces
//! as accessible, keyboard-operable buttons.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Mutation, Prop};
use aluminium_core::{WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, ClassType};
use objc2_app_kit::{
    NSAccessibility, NSControl, NSEvent, NSEventModifierFlags, NSEventType, NSTextView, NSView,
    NSVisualEffectView, NSWindow,
};
use objc2_foundation::{
    ns_string, NSClassFromString, NSObjectProtocol, NSPoint, NSRange, NSRect, NSString,
};

use super::common::{driver, find_text, make_key, only, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "surface::the_test_flag_draws_materials_and_glass_opaque",
        the_test_flag_draws_materials_and_glass_opaque,
    ),
    (
        "surface::a_themed_control_reports_its_state_as_the_native_control",
        a_themed_control_reports_its_state_as_the_native_control,
    ),
    (
        "surface::a_presentational_surface_is_skipped_for_its_content",
        a_presentational_surface_is_skipped_for_its_content,
    ),
    (
        "surface::a_surface_clips_from_creation",
        a_surface_clips_from_creation,
    ),
    (
        "surface::children_live_inside_the_material_view",
        children_live_inside_the_material_view,
    ),
    (
        "surface::a_clickable_surface_is_a_button_pressed_by_space_not_return",
        a_clickable_surface_is_a_button_pressed_by_space_not_return,
    ),
    (
        "surface::return_on_a_focused_surface_goes_to_the_default_button",
        return_on_a_focused_surface_goes_to_the_default_button,
    ),
    (
        "surface::a_mouse_click_reaches_the_surface_through_its_material",
        a_mouse_click_reaches_the_surface_through_its_material,
    ),
    (
        "surface::changing_the_material_keeps_an_edit_in_progress",
        changing_the_material_keeps_an_edit_in_progress,
    ),
    (
        "surface::a_material_change_waits_for_a_composition_in_a_text_input",
        a_material_change_waits_for_a_composition_in_a_text_input,
    ),
    (
        "surface::a_material_change_waits_for_a_composition_in_a_text_area",
        a_material_change_waits_for_a_composition_in_a_text_area,
    ),
    (
        "surface::removing_a_composing_child_applies_the_held_material",
        removing_a_composing_child_applies_the_held_material,
    ),
    (
        "surface::a_material_change_keeps_a_focused_child_surface_focused",
        a_material_change_keeps_a_focused_child_surface_focused,
    ),
    (
        "surface::a_plain_surface_is_not_a_button",
        a_plain_surface_is_not_a_button,
    ),
    (
        "surface::a_themed_button_answers_its_key_equivalent",
        a_themed_button_answers_its_key_equivalent,
    ),
    (
        "surface::selected_and_required_reach_a_themed_controls_accessibility",
        selected_and_required_reach_a_themed_controls_accessibility,
    ),
    (
        "surface::an_editor_draws_no_native_frame_only_inside_field_chrome",
        an_editor_draws_no_native_frame_only_inside_field_chrome,
    ),
];

fn plain() -> App {
    App::new().window(Window::new("Surface", || {
        Surface::new().child(Text::new("Inside")).into()
    }))
}

fn clickable() -> App {
    App::new().window(Window::new("Surface", || {
        let clicks = signal(0);
        Column::new()
            .child(
                Surface::new()
                    .on_click(move || clicks.set(clicks.get() + 1))
                    .child(Text::new("Press me")),
            )
            .child(Text::dynamic(move || format!("Clicks: {}", clicks.get())))
            .into()
    }))
}

/// Children never draw outside the surface, with or without a corner
/// radius.
fn a_surface_clips_from_creation() {
    let driver = driver(plain());
    let view = driver
        .view(only(&driver, WidgetKind::Surface))
        .expect("surface view");
    let layer: Retained<AnyObject> = unsafe { msg_send![&*view, layer] };
    let clips: bool = unsafe { msg_send![&*layer, masksToBounds] };
    assert!(clips, "a new surface does not clip its children");
}

/// The nearest effect view above `view`, below `surface`.
fn effect_ancestor(view: &NSView, surface: &NSView) -> Option<Retained<NSView>> {
    // SAFETY: `superview` is a weak property; the views are alive in the
    // driver's window for the whole walk.
    let mut current = unsafe { view.superview() };
    while let Some(ancestor) = current {
        if std::ptr::eq(&*ancestor, surface) {
            return None;
        }
        // NSGlassEffectView exists from macOS 26. Its instances can be of a
        // runtime subclass (key-value observing), so match by kind.
        let glass = NSClassFromString(ns_string!("NSGlassEffectView"));
        if ancestor.isKindOfClass(NSVisualEffectView::class())
            || glass.is_some_and(|glass| ancestor.isKindOfClass(glass))
        {
            return Some(ancestor);
        }
        // SAFETY: as above.
        current = unsafe { ancestor.superview() };
    }
    panic!("the child is not inside the surface");
}

/// With a material, the children are inside the effect view, where
/// vibrancy and glass apply to them, and without one they are not. Their
/// place within the surface does not move.
fn children_live_inside_the_material_view() {
    let mut driver = driver(plain());
    let surface = only(&driver, WidgetKind::Surface);
    let surface_view = driver.view(surface).expect("surface view");
    let label = driver
        .view(only(&driver, WidgetKind::Label))
        .expect("label view");
    let place = |label: &NSView| label.convertRect_toView(label.bounds(), Some(&surface_view));
    let expected: NSRect = place(&label);
    for material in [
        Some(Material::Sidebar),
        Some(Material::Popover),
        Some(Material::Glass),
        None,
        Some(Material::Popover),
    ] {
        driver.apply(vec![Mutation::SetProp {
            id: surface,
            prop: Prop::Material(material),
        }]);
        driver.pump(SETTLE);
        let effect = effect_ancestor(&label, &surface_view);
        assert_eq!(
            effect.is_some(),
            material.is_some(),
            "{material:?}: the child is {} an effect view",
            if effect.is_some() {
                "inside"
            } else {
                "not inside"
            },
        );
        let actual = place(&label);
        assert!(
            (actual.origin.x - expected.origin.x).abs() <= 0.5
                && (actual.origin.y - expected.origin.y).abs() <= 0.5
                && (actual.size.width - expected.size.width).abs() <= 0.5
                && (actual.size.height - expected.size.height).abs() <= 0.5,
            "{material:?}: the child moved from {expected:?} to {actual:?}"
        );
    }
}

/// `ALUMINIUM_TEST_OPAQUE_MATERIALS=1` (the visual snapshot harness's
/// flag) draws a glass window opaque and a surface's material as its
/// background, with no effect view; without it they are translucent.
fn the_test_flag_draws_materials_and_glass_opaque() {
    let app = || {
        App::new().window(
            Window::new("Glass", || {
                Surface::new()
                    .material(Some(Material::Glass))
                    .child(Text::new("Inside"))
                    .into()
            })
            .background(WindowBackground::Glass),
        )
    };
    for opaque in [false, true] {
        if opaque {
            std::env::set_var("ALUMINIUM_TEST_OPAQUE_MATERIALS", "1");
        }
        let driver = driver(app());
        std::env::remove_var("ALUMINIUM_TEST_OPAQUE_MATERIALS");
        let window = driver.window(WindowId(1)).expect("window");
        assert_eq!(
            window.isOpaque(),
            opaque,
            "opaque materials {opaque}: window"
        );
        let surface = driver
            .view(only(&driver, WidgetKind::Surface))
            .expect("surface view");
        let label = driver
            .view(only(&driver, WidgetKind::Label))
            .expect("label view");
        assert_eq!(
            effect_ancestor(&label, &surface).is_none(),
            opaque,
            "opaque materials {opaque}: effect view"
        );
    }
}

fn key(window: &NSWindow, characters: &str, key_code: u16) -> Retained<NSEvent> {
    NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        NSPoint::new(0.0, 0.0),
        NSEventModifierFlags::empty(),
        0.0,
        window.windowNumber(),
        None,
        &NSString::from_str(characters),
        &NSString::from_str(characters),
        false,
        key_code,
    )
    .expect("key event")
}

/// A clickable surface is a button to assistive apps (role, name from its
/// text, press action) and to the keyboard: focused, Space presses it;
/// Return, with no default button, and other keys do nothing.
fn a_clickable_surface_is_a_button_pressed_by_space_not_return() {
    let mut driver = driver(clickable());
    let window = make_key(&mut driver, WindowId(1));
    let view = driver
        .view(only(&driver, WidgetKind::Surface))
        .expect("surface view");

    assert!(view.isAccessibilityElement());
    assert_eq!(
        view.accessibilityRole().map(|r| r.to_string()).as_deref(),
        Some("AXButton")
    );
    assert_eq!(
        view.accessibilityLabel().map(|l| l.to_string()).as_deref(),
        Some("Press me")
    );
    assert!(view.accessibilityPerformPress());
    driver.pump(SETTLE);
    find_text(&driver, "Clicks: 1");

    assert!(
        window.makeFirstResponder(Some(&view)),
        "the surface takes focus"
    );
    for (characters, key_code, clicks) in [(" ", 49, 2), ("\r", 36, 2), ("a", 0, 2)] {
        window.sendEvent(&key(&window, characters, key_code));
        driver.pump(SETTLE);
        find_text(&driver, &format!("Clicks: {clicks}"));
    }
}

/// Return on a focused clickable surface clicks the window's default
/// button, never the surface.
fn return_on_a_focused_surface_goes_to_the_default_button() {
    let app = App::new().window(Window::new("Surface", || {
        let clicks = signal(0);
        let submits = signal(0);
        Column::new()
            .child(
                Surface::new()
                    .on_click(move || clicks.set(clicks.get() + 1))
                    .child(Text::new("Press me")),
            )
            .child(
                Button::new("OK")
                    .role(ButtonRole::Default)
                    .on_click(move || submits.set(submits.get() + 1)),
            )
            .child(Text::dynamic(move || {
                format!("Clicks: {} Submits: {}", clicks.get(), submits.get())
            }))
            .into()
    }));
    let mut driver = driver(app);
    let window = make_key(&mut driver, WindowId(1));
    let view = driver
        .view(only(&driver, WidgetKind::Surface))
        .expect("surface view");
    assert!(
        window.makeFirstResponder(Some(&view)),
        "the surface takes focus"
    );
    window.sendEvent(&key(&window, "\r", 36));
    driver.pump(SETTLE);
    find_text(&driver, "Clicks: 0 Submits: 1");
    window.sendEvent(&key(&window, " ", 49));
    driver.pump(SETTLE);
    find_text(&driver, "Clicks: 1 Submits: 1");
}

fn mouse(window: &NSWindow, kind: NSEventType, at: NSPoint) -> Retained<NSEvent> {
    NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        at,
        NSEventModifierFlags::empty(),
        0.0,
        window.windowNumber(),
        None,
        0,
        1,
        1.0,
    )
    .expect("mouse event")
}

/// A click inside the surface, on its background or on its text, presses
/// it, with or without a material between the children and the surface.
fn a_mouse_click_reaches_the_surface_through_its_material() {
    let mut driver = driver(clickable());
    let window = make_key(&mut driver, WindowId(1));
    let surface = only(&driver, WidgetKind::Surface);
    let view = driver.view(surface).expect("surface view");
    let label = driver
        .view(find_text(&driver, "Press me"))
        .expect("label view");
    let mut clicks = 0;
    for material in [None, Some(Material::Popover), Some(Material::Glass)] {
        driver.apply(vec![Mutation::SetProp {
            id: surface,
            prop: Prop::Material(material),
        }]);
        driver.pump(SETTLE);
        let bounds = view.bounds();
        // Clear of the window's resize edges.
        let background = view.convertPoint_toView(
            NSPoint::new(bounds.size.width * 0.8, bounds.size.height - 3.0),
            None,
        );
        let text = label.convertPoint_toView(
            NSPoint::new(
                label.bounds().size.width / 2.0,
                label.bounds().size.height / 2.0,
            ),
            None,
        );
        for at in [background, text] {
            window.sendEvent(&mouse(&window, NSEventType::LeftMouseDown, at));
            window.sendEvent(&mouse(&window, NSEventType::LeftMouseUp, at));
            driver.pump(SETTLE);
            clicks += 1;
            find_text(&driver, &format!("Clicks: {clicks}"));
        }
    }
}

/// The user is typing in a number input inside a surface when the
/// surface's material changes, which moves its children into a new effect
/// view. The edit stays in progress: the field keeps focus and the typed
/// text, and committing it afterwards reaches the model, so the stepper
/// then counts from the typed value.
fn changing_the_material_keeps_an_edit_in_progress() {
    let mut driver = driver(App::new().window(Window::new("Material", || {
        let value = signal(3.0);
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(
                Surface::new()
                    .padding(8.0)
                    .child(NumberInput::new(0.0, 20.0).bind(value)),
            )
            .child(Text::dynamic(move || format!("Value: {}", value.get())))
            .into()
    })));
    make_key(&mut driver, WindowId(1));
    let surface = only(&driver, WidgetKind::Surface);
    let number = only(&driver, WidgetKind::NumberInput);
    driver.perform(number, NativeAction::Focus);
    driver.pump(SETTLE);
    let field = driver
        .input_view(number)
        .expect("number field")
        .downcast::<NSControl>()
        .expect("a control");
    let editor = field.currentEditor().expect("the field is editing");
    let typed = NSString::from_str("8");
    // SAFETY: the field editor is an NSTextView; both are standard
    // editing actions.
    unsafe {
        let _: () = msg_send![&*editor, selectAll: Option::<&AnyObject>::None];
        let _: () = msg_send![&*editor, insertText: &*typed];
    }
    driver.pump(SETTLE);

    driver.apply(vec![Mutation::SetProp {
        id: surface,
        prop: Prop::Material(Some(Material::Popover)),
    }]);
    driver.pump(SETTLE);
    let editor = field
        .currentEditor()
        .expect("the field is still editing after the material change");
    assert_eq!(editor.string().to_string(), "8", "the typed text survived");
    find_text(&driver, "Value: 3");

    // Return commits the typed value.
    // SAFETY: the field editor is an NSTextView.
    unsafe {
        let _: () = msg_send![&*editor, insertNewline: Option::<&AnyObject>::None];
    }
    driver.pump(SETTLE);
    find_text(&driver, "Value: 8");
    driver.perform(number, NativeAction::Step(true));
    driver.pump(SETTLE);
    find_text(&driver, "Value: 9");
}

fn has_marked_text(editor: &NSTextView) -> bool {
    // SAFETY: `hasMarkedText` is an NSTextInputClient getter.
    unsafe { msg_send![editor, hasMarkedText] }
}

/// The user is composing `ni` (to become 日) in a text widget inside a
/// surface when the surface's material changes. Moving the children into
/// the effect view then would end the composition but keep its provisional
/// characters, so the commit would read `ni日`. The swap waits: the
/// composition survives, the commit replaces it, and the children then
/// move into the material with the field still focused.
fn material_change_waits_for_a_composition(kind: WidgetKind) {
    let mut driver = driver(
        App::new().window(
            Window::new("Material", move || {
                let value = signal(String::new());
                let input: View = if kind == WidgetKind::TextArea {
                    TextArea::new().bind(value).into()
                } else {
                    TextInput::new().bind(value).into()
                };
                Column::new()
                    .padding(16.0)
                    .gap(8.0)
                    .child(Surface::new().padding(8.0).child(input))
                    .child(Text::dynamic(move || format!("Value: {}", value.get())))
                    .into()
            })
            .size(320.0, 240.0),
        ),
    );
    let window = make_key(&mut driver, WindowId(1));
    let surface = only(&driver, WidgetKind::Surface);
    let surface_view = driver.view(surface).expect("surface view");
    let input = only(&driver, kind);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    let view = driver.input_view(input).expect("input view");
    let editor = match view.downcast_ref::<NSControl>() {
        Some(field) => field
            .currentEditor()
            .expect("editing")
            .downcast::<NSTextView>()
            .expect("field editor"),
        None => view.clone().downcast::<NSTextView>().expect("a text view"),
    };
    let marked = NSString::from_str("ni");
    // SAFETY: the editor is an NSTextView, which implements
    // NSTextInputClient; this is the call an input method makes.
    unsafe {
        let _: () = msg_send![
            &*editor,
            setMarkedText: &*marked,
            selectedRange: NSRange::new(2, 0),
            replacementRange: NSRange::new(isize::MAX as usize, 0)
        ];
    }
    driver.pump(SETTLE);
    assert!(has_marked_text(&editor), "the input method is composing");

    driver.apply(vec![Mutation::SetProp {
        id: surface,
        prop: Prop::Material(Some(Material::Popover)),
    }]);
    driver.pump(SETTLE);
    assert!(
        has_marked_text(&editor),
        "{kind:?}: the composition survived the material change"
    );
    assert_eq!(editor.string().to_string(), "ni");

    let committed = NSString::from_str("日");
    // SAFETY: as above.
    unsafe {
        let _: () = msg_send![
            &*editor,
            insertText: &*committed,
            replacementRange: NSRange::new(isize::MAX as usize, 0)
        ];
    }
    driver.pump(SETTLE);
    find_text(&driver, "Value: 日");
    let text = match view.downcast_ref::<NSControl>() {
        Some(field) => field.stringValue().to_string(),
        None => editor.string().to_string(),
    };
    assert_eq!(text, "日", "{kind:?}: the commit replaced the composition");
    assert!(
        effect_ancestor(&view, &surface_view).is_some(),
        "{kind:?}: the material applied once the composition ended"
    );
    // The editor (the text area, or the field's editor) is still focused.
    let focused = window
        .firstResponder()
        .and_then(|responder| responder.downcast::<NSTextView>().ok());
    assert!(
        focused.is_some_and(|focused| std::ptr::eq(&*focused, &*editor)),
        "{kind:?}: the widget kept focus"
    );
}

fn a_material_change_waits_for_a_composition_in_a_text_input() {
    material_change_waits_for_a_composition(WidgetKind::TextInput);
}

fn a_material_change_waits_for_a_composition_in_a_text_area() {
    material_change_waits_for_a_composition(WidgetKind::TextArea);
}

/// The surface holds a material change while its child composes; the
/// child is then removed mid-composition. Nothing composes in the surface
/// any more, so the material applies.
fn removing_a_composing_child_applies_the_held_material() {
    let mut driver = driver(App::new().window(Window::new("Material", || {
        let editing = signal(true);
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(
                Surface::new()
                    .padding(8.0)
                    .child(show(move || editing.get(), || TextInput::new().into()))
                    .child(Text::new("Stays")),
            )
            .child(Button::new("Remove").on_click(move || editing.set(false)))
            .into()
    })));
    make_key(&mut driver, WindowId(1));
    let surface = only(&driver, WidgetKind::Surface);
    let surface_view = driver.view(surface).expect("surface view");
    let input = only(&driver, WidgetKind::TextInput);
    let label = driver
        .view(find_text(&driver, "Stays"))
        .expect("label view");
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    let field = driver
        .input_view(input)
        .expect("input view")
        .downcast::<NSControl>()
        .expect("a control");
    let editor = field
        .currentEditor()
        .expect("editing")
        .downcast::<NSTextView>()
        .expect("field editor");
    let marked = NSString::from_str("ni");
    // SAFETY: as in `material_change_waits_for_a_composition`.
    unsafe {
        let _: () = msg_send![
            &*editor,
            setMarkedText: &*marked,
            selectedRange: NSRange::new(2, 0),
            replacementRange: NSRange::new(isize::MAX as usize, 0)
        ];
    }
    driver.pump(SETTLE);
    driver.apply(vec![Mutation::SetProp {
        id: surface,
        prop: Prop::Material(Some(Material::Popover)),
    }]);
    driver.pump(SETTLE);
    assert!(
        effect_ancestor(&label, &surface_view).is_none(),
        "the material waits for the composition"
    );

    // The app removes the field while the user composes in it.
    driver.perform(only(&driver, WidgetKind::Button), NativeAction::Click);
    driver.pump(SETTLE);
    assert!(driver.snapshot(input).is_none(), "the field is gone");
    assert!(
        effect_ancestor(&label, &surface_view).is_some(),
        "removing the composing child applied the material"
    );
}

/// A clickable surface inside another has keyboard focus when the outer
/// surface's material changes, moving it into the effect view. It keeps
/// focus, so Space still presses it.
fn a_material_change_keeps_a_focused_child_surface_focused() {
    let mut driver = driver(App::new().window(Window::new("Material", || {
        let clicks = signal(0);
        Column::new()
            .padding(16.0)
            .child(
                Surface::new().padding(8.0).child(
                    Surface::new()
                        .on_click(move || clicks.set(clicks.get() + 1))
                        .child(Text::new("Press me")),
                ),
            )
            .child(Text::dynamic(move || format!("Clicks: {}", clicks.get())))
            .into()
    })));
    let window = make_key(&mut driver, WindowId(1));
    let surfaces: Vec<_> = driver
        .widget_ids()
        .into_iter()
        .filter(|&id| {
            driver
                .snapshot(id)
                .is_some_and(|s| s.kind == WidgetKind::Surface)
        })
        .collect();
    let (inner, outer): (Vec<_>, Vec<_>) = surfaces
        .into_iter()
        .partition(|&id| driver.view(id).is_some_and(|v| v.acceptsFirstResponder()));
    let (inner, outer) = (inner[0], outer[0]);
    let inner_view = driver.view(inner).expect("inner surface view");
    assert!(
        window.makeFirstResponder(Some(&inner_view)),
        "the surface takes focus"
    );

    driver.apply(vec![Mutation::SetProp {
        id: outer,
        prop: Prop::Material(Some(Material::Popover)),
    }]);
    driver.pump(SETTLE);
    let focused = window.firstResponder().expect("a first responder");
    assert!(
        std::ptr::eq(
            Retained::as_ptr(&focused).cast::<u8>(),
            Retained::as_ptr(&inner_view).cast::<u8>()
        ),
        "the inner surface kept focus"
    );
    window.sendEvent(&key(&window, " ", 49));
    driver.pump(SETTLE);
    find_text(&driver, "Clicks: 1");
}

/// Without a click handler a surface is a plain container: no button role,
/// no keyboard focus.
fn a_plain_surface_is_not_a_button() {
    let driver = driver(plain());
    let view = driver
        .view(only(&driver, WidgetKind::Surface))
        .expect("surface view");
    assert_ne!(
        view.accessibilityRole().map(|r| r.to_string()).as_deref(),
        Some("AXButton")
    );
    assert!(!view.acceptsFirstResponder());
    assert!(!view.accessibilityPerformPress());
}

/// The surfaces' ids, in creation order.
fn surfaces(driver: &MacosTestDriver) -> Vec<aluminium_core::WidgetId> {
    let mut ids: Vec<_> = driver
        .widget_ids()
        .into_iter()
        .filter(|id| {
            driver
                .snapshot(*id)
                .is_some_and(|s| s.kind == WidgetKind::Surface)
        })
        .collect();
    ids.sort();
    ids
}

/// An accessibility attribute of `view`, as an object.
fn ax(view: &NSView, attribute: objc2::runtime::Sel) -> Option<Retained<AnyObject>> {
    // SAFETY: the NSAccessibility getters used here take no arguments and
    // return an object or nil.
    unsafe { objc2::msg_send![view, performSelector: attribute] }
}

fn ax_number(view: &NSView, attribute: objc2::runtime::Sel) -> Option<f64> {
    let value = ax(view, attribute)?;
    value
        .downcast_ref::<objc2_foundation::NSNumber>()
        .map(|n| n.doubleValue())
}

/// A surface given a control's role (a themed control) reports the
/// control's state from the same props as its native twin: `Enabled`,
/// `Checked` / `Indeterminate`, `Value` and `Range`, `Items` and
/// `Selected`. A focusable one is focusable as the control is, so the dump
/// does not call it a focusable surface.
fn a_themed_control_reports_its_state_as_the_native_control() {
    let mut driver = driver(App::new().window(Window::new("Themed", || {
        // Focusable as the interactive controls are (a progress
        // indicator is not).
        let control = |role: AccessibilityRole, label: &str| {
            Surface::new()
                .a11y_role(role)
                .a11y_label(label)
                .focusable(role.is_interactive())
                .width(80.0)
                .height(20.0)
        };
        Column::new()
            .child(control(AccessibilityRole::Checkbox, "Agree"))
            .child(control(AccessibilityRole::Switch, "Wi-Fi"))
            .child(control(AccessibilityRole::Slider, "Volume"))
            .child(control(AccessibilityRole::ProgressIndicator, "Loading"))
            .child(control(AccessibilityRole::PopUpButton, "Size"))
            .child(control(AccessibilityRole::RadioGroup, "Speed"))
            .into()
    })));
    let ids = surfaces(&driver);
    let [checkbox, switch, slider, progress, popup, radio] = ids[..] else {
        panic!("six surfaces: {ids:?}");
    };
    let set = |driver: &mut MacosTestDriver, id, prop| {
        driver.apply(vec![Mutation::SetProp { id, prop }]);
    };
    set(&mut driver, checkbox, Prop::Checked(true));
    set(&mut driver, checkbox, Prop::Enabled(false));
    set(&mut driver, switch, Prop::Indeterminate(true));
    set(
        &mut driver,
        slider,
        Prop::Range {
            min: 0.0,
            max: 10.0,
        },
    );
    set(&mut driver, slider, Prop::Value(3.0));
    set(&mut driver, progress, Prop::Indeterminate(true));
    let items = || vec!["Small".to_string(), "Large".to_string()];
    set(&mut driver, popup, Prop::Items(items()));
    set(&mut driver, popup, Prop::Selected(1));
    set(&mut driver, radio, Prop::Items(items()));
    set(&mut driver, radio, Prop::Selected(0));

    let view = |id| driver.view(id).expect("surface view");
    let checkbox_view = view(checkbox);
    assert!(
        !checkbox_view.isAccessibilityEnabled(),
        "Enabled(false) reads as enabled"
    );
    assert!(!driver.snapshot(checkbox).expect("snapshot").enabled);
    assert!(view(slider).isAccessibilityEnabled());
    assert_eq!(
        ax_number(&checkbox_view, objc2::sel!(accessibilityValue)),
        Some(1.0)
    );
    assert_eq!(
        ax_number(&view(switch), objc2::sel!(accessibilityValue)),
        Some(2.0)
    );
    let slider_view = view(slider);
    assert_eq!(
        ax_number(&slider_view, objc2::sel!(accessibilityValue)),
        Some(3.0)
    );
    assert_eq!(
        ax_number(&slider_view, objc2::sel!(accessibilityMinValue)),
        Some(0.0)
    );
    assert_eq!(
        ax_number(&slider_view, objc2::sel!(accessibilityMaxValue)),
        Some(10.0)
    );
    assert!(ax(&view(progress), objc2::sel!(accessibilityValue)).is_none());

    let tree = driver.a11y_tree();
    for line in [
        "checkbox \"Agree\" checked disabled\n",
        "switch \"Wi-Fi\"\n",
        "slider \"Volume\" value=3\n",
        "progress \"Loading\" value=indeterminate\n",
        "pop-up-button \"Size\" selected=\"Large\"\n",
        "radio-group \"Speed\" selected=\"Small\"\n",
    ] {
        assert!(tree.contains(line), "no {line:?} in\n{tree}");
    }
    assert!(!tree.contains("focusable"), "{tree}");
    // Enabled again: no longer reported disabled.
    set(&mut driver, checkbox, Prop::Enabled(true));
    assert!(checkbox_view.isAccessibilityEnabled());
}

/// A surface with an explicit group role, no name and nothing to do with
/// it (themed chrome around a native editor) is not an element: its
/// content is listed in its place, as in the headless tree. Named, it is a
/// group again.
fn a_presentational_surface_is_skipped_for_its_content() {
    let mut driver = driver(App::new().window(Window::new("Chrome", || {
        Column::new()
            .child(
                Surface::new()
                    .a11y_role(AccessibilityRole::Group)
                    .child(TextInput::new().placeholder("Name")),
            )
            .into()
    })));
    let surface = only(&driver, WidgetKind::Surface);
    let view = driver.view(surface).expect("surface view");
    assert!(!view.isAccessibilityElement());
    let tree = driver.a11y_tree();
    assert!(!tree.contains("group"), "{tree}");
    let field = tree
        .lines()
        .find(|l| l.contains("text-field"))
        .unwrap_or_else(|| panic!("no text field in\n{tree}"));
    let window = tree.lines().next().expect("a window line");
    let indent = |l: &str| l.len() - l.trim_start().len();
    assert_eq!(indent(field), indent(window) + 2, "{tree}");
    driver.apply(vec![Mutation::SetProp {
        id: surface,
        prop: Prop::AccessibilityLabel("Name field".into()),
    }]);
    assert!(view.isAccessibilityElement());
    assert!(driver.a11y_tree().contains("group \"Name field\""));
    // Unnamed again, a help or a test identifier still keeps it an
    // element.
    for prop in [
        Prop::AccessibilityHelp("Your full name".into()),
        Prop::AccessibilityIdentifier("name-chrome".into()),
    ] {
        driver.apply(vec![
            Mutation::SetProp {
                id: surface,
                prop: Prop::AccessibilityLabel(String::new()),
            },
            Mutation::SetProp { id: surface, prop },
        ]);
        assert!(
            view.isAccessibilityElement(),
            "{tree}",
            tree = driver.a11y_tree()
        );
        assert!(driver.a11y_tree().contains("group"));
        driver.apply(vec![
            Mutation::SetProp {
                id: surface,
                prop: Prop::AccessibilityHelp(String::new()),
            },
            Mutation::SetProp {
                id: surface,
                prop: Prop::AccessibilityIdentifier(String::new()),
            },
        ]);
        assert!(!view.isAccessibilityElement(), "presentational again");
    }
}

// ---- WS-2C follow-up: themed buttons, state and chrome -------------------------

/// A clickable surface with a `KeyEquivalent` (a themed button,
/// `surface_key_equivalents`) is clicked by its exact shortcut, from a
/// focused text field too, in document order with native buttons; a
/// disabled one is passed over.
fn a_themed_button_answers_its_key_equivalent() {
    let app = App::new().window(Window::new("Themed", || {
        let saves = signal(0);
        let natives = signal(0);
        Column::new()
            .child(TextInput::new().test_id("field"))
            .child(
                Surface::new()
                    .on_click(move || saves.set(saves.get() + 1))
                    .child(Text::new("Save")),
            )
            .child(
                Button::new("Native save")
                    .shortcut(Shortcut::primary('s'))
                    .on_click(move || natives.set(natives.get() + 1)),
            )
            .child(Text::dynamic(move || {
                format!("Saves: {} Natives: {}", saves.get(), natives.get())
            }))
            .into()
    }));
    let mut driver = driver(app);
    let window = make_key(&mut driver, WindowId(1));
    let surface = only(&driver, WidgetKind::Surface);
    driver.apply(vec![Mutation::SetProp {
        id: surface,
        prop: Prop::KeyEquivalent(Shortcut::primary('s')),
    }]);
    let field = driver
        .view(only(&driver, WidgetKind::TextInput))
        .expect("field view");
    assert!(window.makeFirstResponder(Some(&field)));
    driver.pump(SETTLE);

    // The surface comes first in document order: it takes Command-S.
    driver
        .key_press(WindowId(1), Key::Character('s'), Modifiers::META)
        .unwrap();
    driver.pump(SETTLE);
    find_text(&driver, "Saves: 1 Natives: 0");
    // Not an exact match: nothing.
    driver
        .key_press(
            WindowId(1),
            Key::Character('s'),
            Modifiers::META | Modifiers::SHIFT,
        )
        .unwrap();
    driver.pump(SETTLE);
    find_text(&driver, "Saves: 1 Natives: 0");
    // Disabled, the themed button is passed over for the native one.
    driver.apply(vec![Mutation::SetProp {
        id: surface,
        prop: Prop::Enabled(false),
    }]);
    driver
        .key_press(WindowId(1), Key::Character('s'), Modifiers::META)
        .unwrap();
    driver.pump(SETTLE);
    find_text(&driver, "Saves: 1 Natives: 1");
}

/// `AccessibilitySelected` and `AccessibilityRequired` on a themed
/// control are reported by the surface's own accessibility element.
fn selected_and_required_reach_a_themed_controls_accessibility() {
    let mut driver = driver(App::new().window(Window::new("Themed", || {
        Surface::new()
            .a11y_role(AccessibilityRole::Checkbox)
            .a11y_label("Agree")
            .focusable(true)
            .width(80.0)
            .height(20.0)
            .into()
    })));
    let id = only(&driver, WidgetKind::Surface);
    let view = driver.view(id).expect("surface view");
    assert!(!view.isAccessibilitySelected());
    assert!(!view.isAccessibilityRequired());
    driver.apply(vec![
        Mutation::SetProp {
            id,
            prop: Prop::AccessibilitySelected(true),
        },
        Mutation::SetProp {
            id,
            prop: Prop::AccessibilityRequired(true),
        },
        Mutation::SetProp {
            id,
            prop: Prop::Checked(true),
        },
    ]);
    assert!(view.isAccessibilitySelected());
    assert!(view.isAccessibilityRequired());
    assert_eq!(ax_number(&view, objc2::sel!(accessibilityValue)), Some(1.0));
    driver.apply(vec![Mutation::SetProp {
        id,
        prop: Prop::AccessibilitySelected(false),
    }]);
    assert!(!view.isAccessibilitySelected());
}

/// An editor inside field chrome, a Group-role surface that paints a
/// fill or border (how `controls::field` builds it), draws no bezel or
/// background of its own; a text area there loses its scroll view's
/// border likewise. An editor in a plain surface (a panel, a card, a
/// popover) or outside any keeps its native frame, until the surface
/// becomes field chrome, and gets it back when the surface stops being so.
fn an_editor_draws_no_native_frame_only_inside_field_chrome() {
    let mut driver = driver(App::new().window(Window::new("Chrome", || {
        Column::new()
            .child(
                Surface::new()
                    .a11y_role(AccessibilityRole::Group)
                    .background(SystemColor::ControlBackground)
                    .border_color(SystemColor::Separator)
                    .border_width(1.0)
                    .child(TextInput::new().test_id("chrome"))
                    .child(TextArea::new().test_id("area")),
            )
            .child(
                Surface::new()
                    .test_id("panel")
                    .child(TextInput::new().test_id("panel-field")),
            )
            .child(TextInput::new().test_id("outside"))
            .into()
    })));
    let by_id = |driver: &MacosTestDriver, test_id: &str| {
        driver
            .widget_ids()
            .into_iter()
            .find(|&id| {
                driver
                    .view(id)
                    .and_then(|v| v.accessibilityIdentifier())
                    .is_some_and(|i| i.to_string() == test_id)
            })
            .unwrap_or_else(|| panic!("no {test_id}"))
    };
    let field = |driver: &MacosTestDriver, test_id: &str| {
        driver
            .view(by_id(driver, test_id))
            .unwrap()
            .downcast::<objc2_app_kit::NSTextField>()
            .expect("a text field")
    };
    let framed = |f: &objc2_app_kit::NSTextField| f.isBezeled() && f.drawsBackground();
    let chrome = field(&driver, "chrome");
    assert!(!chrome.isBezeled() && !chrome.isBordered() && !chrome.drawsBackground());
    let area = driver
        .view(only(&driver, WidgetKind::TextArea))
        .unwrap()
        .downcast::<objc2_app_kit::NSScrollView>()
        .expect("a text area's scroll view");
    assert_eq!(area.borderType(), objc2_app_kit::NSBorderType::NoBorder);
    assert!(!area.drawsBackground());
    assert!(
        framed(&field(&driver, "panel-field")),
        "a plain panel keeps it"
    );
    assert!(framed(&field(&driver, "outside")));

    // The panel becomes field chrome, and stops being so.
    let panel = by_id(&driver, "panel");
    driver.apply(vec![
        Mutation::SetProp {
            id: panel,
            prop: Prop::AccessibilityRole(AccessibilityRole::Group),
        },
        Mutation::SetProp {
            id: panel,
            prop: Prop::Background(SystemColor::ControlBackground.into()),
        },
    ]);
    assert!(!framed(&field(&driver, "panel-field")), "now field chrome");
    driver.apply(vec![Mutation::SetProp {
        id: panel,
        prop: Prop::AccessibilityRole(AccessibilityRole::Button),
    }]);
    assert!(
        framed(&field(&driver, "panel-field")),
        "not field chrome again"
    );
}
