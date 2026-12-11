//! Surfaces: clipping, children inside the material, and clickable surfaces
//! as accessible, keyboard-operable buttons.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Mutation, Prop};
use aluminium_core::{WidgetKind, WindowId};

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
        "surface::a_surface_clips_from_creation",
        a_surface_clips_from_creation,
    ),
    (
        "surface::children_live_inside_the_material_view",
        children_live_inside_the_material_view,
    ),
    (
        "surface::a_clickable_surface_is_a_button_pressed_by_space_and_return",
        a_clickable_surface_is_a_button_pressed_by_space_and_return,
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
/// text, press action) and to the keyboard: focused, Space and Return press
/// it, other keys do not.
fn a_clickable_surface_is_a_button_pressed_by_space_and_return() {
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
    for (characters, key_code, clicks) in [(" ", 49, 2), ("\r", 36, 3), ("a", 0, 3)] {
        window.sendEvent(&key(&window, characters, key_code));
        driver.pump(SETTLE);
        find_text(&driver, &format!("Clicks: {clicks}"));
    }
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
