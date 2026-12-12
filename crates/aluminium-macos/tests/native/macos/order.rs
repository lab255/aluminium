//! Sibling order, the key-view loop, `Hidden`, `Tooltip` and the
//! accessibility props.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{AccessibilityRole, Mutation, Prop};
use aluminium_core::{WidgetId, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSAccessibility, NSEvent, NSEventModifierFlags, NSEventType, NSView, NSWindow,
};
use objc2_foundation::{NSPoint, NSString};

use super::common::{driver, find_text, make_key, only, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "order::an_inserted_row_is_placed_natively_in_document_order",
        an_inserted_row_is_placed_natively_in_document_order,
    ),
    (
        "order::a_keyed_reorder_moves_views_and_keeps_an_edit_in_progress",
        a_keyed_reorder_moves_views_and_keeps_an_edit_in_progress,
    ),
    (
        "order::tab_visits_a_reordered_form_in_document_order",
        tab_visits_a_reordered_form_in_document_order,
    ),
    (
        "order::tab_and_shift_tab_wrap_all_the_way_round",
        tab_and_shift_tab_wrap_all_the_way_round,
    ),
    (
        "order::hidden_hides_the_native_view_and_tab_skips_it",
        hidden_hides_the_native_view_and_tab_skips_it,
    ),
    (
        "order::tooltip_and_accessibility_props_reach_the_native_element",
        tooltip_and_accessibility_props_reach_the_native_element,
    ),
    (
        "order::a_radio_groups_rebuilt_rows_keep_its_tooltip",
        a_radio_groups_rebuilt_rows_keep_its_tooltip,
    ),
    (
        "order::a11y_hidden_takes_a_surface_and_its_content_out",
        a11y_hidden_takes_a_surface_and_its_content_out,
    ),
    (
        "order::surfaces_are_groups_or_take_an_explicit_role",
        surfaces_are_groups_or_take_an_explicit_role,
    ),
];

/// A keyed column of text inputs, one per item (each showing its item),
/// with buttons that reverse the items and insert one at the front.
fn form() -> App {
    App::new().window(Window::new("Form", || {
        let items = signal(vec!["a".to_string(), "b".into(), "c".into()]);
        Column::new()
            .child(list_keyed(
                move || items.get(),
                |s| s.clone(),
                |_, s| {
                    let s = s.clone();
                    TextInput::new().text(move || s.clone()).into()
                },
            ))
            .child(Button::new("Reverse").on_click(move || {
                items.update(|v| v.reverse());
            }))
            .child(Button::new("Insert").on_click(move || {
                items.update(|v| v.insert(0, "z".into()));
            }))
            .into()
    }))
}

/// The ids of the window's text inputs in native subview order.
fn native_inputs(driver: &MacosTestDriver, window: &NSWindow) -> Vec<WidgetId> {
    let by_view: Vec<(usize, WidgetId)> = driver
        .widget_ids()
        .into_iter()
        .filter_map(|id| {
            let view = driver.view(id)?;
            Some((Retained::as_ptr(&view) as usize, id))
        })
        .collect();
    let root = window.contentView().expect("content view");
    root.subviews()
        .iter()
        .filter_map(|view| {
            let ptr = Retained::as_ptr(&view) as usize;
            by_view.iter().find(|(p, _)| *p == ptr).map(|(_, id)| *id)
        })
        .filter(|&id| driver.snapshot(id).unwrap().kind == WidgetKind::TextInput)
        .collect()
}

fn text_of(driver: &MacosTestDriver, id: WidgetId) -> String {
    driver.snapshot(id).and_then(|s| s.text).unwrap_or_default()
}

fn texts(driver: &MacosTestDriver, ids: &[WidgetId]) -> Vec<String> {
    ids.iter().map(|&id| text_of(driver, id)).collect()
}

/// The text inputs, top to bottom on screen.
fn inputs_by_position(driver: &MacosTestDriver) -> Vec<WidgetId> {
    let mut ids: Vec<WidgetId> = driver
        .widget_ids()
        .into_iter()
        .filter(|&id| driver.snapshot(id).unwrap().kind == WidgetKind::TextInput)
        .collect();
    ids.sort_by(|a, b| {
        let (a, b) = (driver.snapshot(*a).unwrap(), driver.snapshot(*b).unwrap());
        a.frame.y.total_cmp(&b.frame.y)
    });
    ids
}

fn focused(driver: &MacosTestDriver) -> Option<WidgetId> {
    driver
        .widget_ids()
        .into_iter()
        .find(|&id| driver.snapshot(id).is_some_and(|s| s.focused))
}

fn tab(window: &NSWindow, shift: bool) -> Retained<NSEvent> {
    let flags = if shift {
        NSEventModifierFlags::Shift
    } else {
        NSEventModifierFlags::empty()
    };
    let chars = if shift { "\u{19}" } else { "\t" };
    NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        NSPoint::new(0.0, 0.0),
        flags,
        0.0,
        window.windowNumber(),
        None,
        &NSString::from_str(chars),
        &NSString::from_str(chars),
        false,
        48,
    )
    .expect("tab event")
}

/// Send Tab through the window, as the event loop delivers a key press.
fn press_tab(driver: &mut MacosTestDriver, window: &NSWindow, shift: bool) {
    window.sendEvent(&tab(window, shift));
    driver.pump(SETTLE);
}

/// A row inserted in front of its siblings is created in front of them
/// natively (`Create { before }`), not appended.
fn an_inserted_row_is_placed_natively_in_document_order() {
    let mut driver = driver(form());
    let window = driver.window(WindowId(1)).expect("window");
    let inputs = native_inputs(&driver, &window);
    assert_eq!(texts(&driver, &inputs), ["a", "b", "c"]);

    driver.perform(find_text(&driver, "Insert"), NativeAction::Click);
    driver.pump(SETTLE);
    let inputs = native_inputs(&driver, &window);
    assert_eq!(texts(&driver, &inputs), ["z", "a", "b", "c"]);
    assert_eq!(inputs, inputs_by_position(&driver));
}

/// `Reorder` moves the native views without recreating them: the same
/// views, now in document order, and an edit in progress in a moved field
/// keeps its focus and text.
fn a_keyed_reorder_moves_views_and_keeps_an_edit_in_progress() {
    let mut driver = driver(form());
    let window = make_key(&mut driver, WindowId(1));
    let before = native_inputs(&driver, &window);
    let a = before[0];
    let a_view = driver.view(a).expect("a");
    assert!(window.makeFirstResponder(Some(&a_view)), "a takes focus");
    driver.pump(SETTLE);
    assert_eq!(focused(&driver), Some(a));

    driver.perform(find_text(&driver, "Reverse"), NativeAction::Click);
    // The click moved focus to the button only if Full Keyboard Access is
    // on; put it back on `a` the way the user would, then reorder again
    // with the edit live.
    if focused(&driver) != Some(a) {
        assert!(window.makeFirstResponder(Some(&a_view)));
        driver.pump(SETTLE);
    }
    let after = native_inputs(&driver, &window);
    assert_eq!(texts(&driver, &after), ["c", "b", "a"]);
    assert_eq!(after, before.iter().rev().copied().collect::<Vec<_>>());
    assert_eq!(after, inputs_by_position(&driver));
    assert!(
        same(&driver.view(a).unwrap(), &a_view),
        "the moved field is the same view"
    );

    // Reorder with the field editor live in `a`.
    driver.apply(vec![Mutation::Reorder {
        id: a,
        before: Some(after[0]),
    }]);
    driver.pump(SETTLE);
    let moved = native_inputs(&driver, &window);
    assert_eq!(texts(&driver, &moved), ["a", "c", "b"]);
    assert_eq!(focused(&driver), Some(a), "focus survives a reorder");
}

/// Tab moves through the form in document order after its rows were
/// reordered, forwards and backwards, through the real key-event path.
fn tab_visits_a_reordered_form_in_document_order() {
    let mut driver = driver(form());
    let window = make_key(&mut driver, WindowId(1));
    driver.perform(find_text(&driver, "Reverse"), NativeAction::Click);
    driver.pump(SETTLE);
    driver.perform(find_text(&driver, "Insert"), NativeAction::Click);
    driver.pump(SETTLE);
    let order = inputs_by_position(&driver);
    assert_eq!(texts(&driver, &order), ["z", "c", "b", "a"]);

    let first = driver.view(order[0]).expect("first");
    assert!(window.makeFirstResponder(Some(&first)));
    driver.pump(SETTLE);
    let mut visited = vec![text_of(&driver, focused(&driver).expect("focus"))];
    for _ in 0..3 {
        press_tab(&mut driver, &window, false);
        visited.push(text_of(&driver, focused(&driver).expect("focus")));
    }
    assert_eq!(visited, ["z", "c", "b", "a"], "Tab follows document order");

    let mut back = Vec::new();
    for _ in 0..3 {
        press_tab(&mut driver, &window, true);
        back.push(text_of(&driver, focused(&driver).expect("focus")));
    }
    assert_eq!(back, ["b", "c", "z"], "Shift-Tab goes back the same way");
}

/// Tab and Shift-Tab go all the way round the loop and wrap, in a window
/// of fields only and through a reordered form.
fn tab_and_shift_tab_wrap_all_the_way_round() {
    let fields = App::new().window(Window::new("Fields", || {
        Column::new()
            .child(TextInput::new().text(|| "a".into()))
            .child(TextInput::new().text(|| "b".into()))
            .child(TextInput::new().text(|| "c".into()))
            .into()
    }));
    let mut first = driver(fields);
    let driver = &mut first;
    let window = make_key(driver, WindowId(1));
    let order = inputs_by_position(driver);
    assert!(window.makeFirstResponder(Some(&driver.view(order[0]).expect("a"))));
    driver.pump(SETTLE);
    let walk = |driver: &mut MacosTestDriver, shift: bool, presses: usize| {
        (0..presses)
            .map(|_| {
                press_tab(driver, &window, shift);
                text_of(driver, focused(driver).expect("focus"))
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        walk(driver, true, 4),
        ["c", "b", "a", "c"],
        "Shift-Tab wraps"
    );
    assert_eq!(walk(driver, false, 4), ["a", "b", "c", "a"], "Tab wraps");
    drop(first);

    let mut driver = super::common::driver(form());
    let window = make_key(&mut driver, WindowId(1));
    driver.perform(find_text(&driver, "Reverse"), NativeAction::Click);
    driver.pump(SETTLE);
    let order = inputs_by_position(&driver);
    assert_eq!(texts(&driver, &order), ["c", "b", "a"]);
    assert!(window.makeFirstResponder(Some(&driver.view(order[0]).expect("c"))));
    driver.pump(SETTLE);
    let walk = |driver: &mut MacosTestDriver, shift: bool, presses: usize| {
        (0..presses)
            .map(|_| {
                press_tab(driver, &window, shift);
                text_of(driver, focused(driver).expect("focus"))
            })
            .collect::<Vec<_>>()
    };
    // The buttons are not key views without full keyboard access.
    assert_eq!(walk(&mut driver, false, 3), ["b", "a", "c"], "Tab wraps");
    assert_eq!(
        walk(&mut driver, true, 3),
        ["a", "b", "c"],
        "Shift-Tab wraps"
    );
}

/// `Hidden` hides the native view, keeping it (and its text); Tab passes
/// over it, and it comes back as it was.
fn hidden_hides_the_native_view_and_tab_skips_it() {
    let app = App::new().window(Window::new("Hidden", || {
        let hide = signal(false);
        Column::new()
            .child(TextInput::new().text(|| "one".into()))
            .child(TextInput::new().text(|| "two".into()).hidden(hide))
            .child(TextInput::new().text(|| "three".into()))
            .child(Button::new("Toggle").on_click(move || hide.set(!hide.get())))
            .into()
    }));
    let mut driver = driver(app);
    let window = make_key(&mut driver, WindowId(1));
    let two = find_text(&driver, "two");
    let two_view = driver.view(two).expect("two");
    assert!(!two_view.isHidden());

    driver.perform(find_text(&driver, "Toggle"), NativeAction::Click);
    driver.pump(SETTLE);
    assert!(two_view.isHidden(), "Hidden hides the view");
    assert!(
        same(&driver.view(two).unwrap(), &two_view),
        "the hidden widget keeps its view"
    );

    let one = driver.view(find_text(&driver, "one")).expect("one");
    assert!(window.makeFirstResponder(Some(&one)));
    driver.pump(SETTLE);
    press_tab(&mut driver, &window, false);
    assert_eq!(
        focused(&driver).map(|id| text_of(&driver, id)).as_deref(),
        Some("three"),
        "Tab skips the hidden field"
    );

    driver.perform(find_text(&driver, "Toggle"), NativeAction::Click);
    driver.pump(SETTLE);
    assert!(!two_view.isHidden());
    assert_eq!(text_of(&driver, two), "two");
}

fn same(a: &NSView, b: &NSView) -> bool {
    std::ptr::eq(a, b)
}

fn string(value: Option<Retained<NSString>>) -> Option<String> {
    value.map(|s| s.to_string())
}

/// The accessibility props and `Tooltip` land on the view that is the
/// widget's accessibility element: the button itself, and a text area's
/// text view rather than its scroll view.
fn tooltip_and_accessibility_props_reach_the_native_element() {
    let app = App::new().window(Window::new("A11y", || {
        Column::new()
            .child(
                Button::new("Go")
                    .a11y_label("Start")
                    .a11y_help("Starts the run")
                    .test_id("go")
                    .tooltip("Starts it"),
            )
            .child(
                TextArea::new()
                    .a11y_label("Notes")
                    .test_id("notes")
                    .tooltip("Your notes"),
            )
            .into()
    }));
    let mut driver = driver(app);
    let button = driver.view(only(&driver, WidgetKind::Button)).unwrap();
    assert_eq!(
        string(button.accessibilityLabel()).as_deref(),
        Some("Start")
    );
    assert_eq!(
        string(button.accessibilityHelp()).as_deref(),
        Some("Starts the run")
    );
    assert_eq!(
        string(button.accessibilityIdentifier()).as_deref(),
        Some("go")
    );
    assert_eq!(string(button.toolTip()).as_deref(), Some("Starts it"));

    let area = only(&driver, WidgetKind::TextArea);
    let text = driver.input_view(area).unwrap();
    let scroll = driver.view(area).unwrap();
    assert_eq!(string(text.accessibilityLabel()).as_deref(), Some("Notes"));
    assert_eq!(
        string(text.accessibilityIdentifier()).as_deref(),
        Some("notes")
    );
    assert!(text.isAccessibilityElement());
    assert!(!scroll.isAccessibilityElement(), "one element, not two");
    assert_eq!(string(text.toolTip()).as_deref(), Some("Your notes"));
    assert_eq!(string(scroll.toolTip()).as_deref(), Some("Your notes"));

    // Clearing a prop clears it natively.
    let id = only(&driver, WidgetKind::Button);
    driver.apply(vec![
        Mutation::SetProp {
            id,
            prop: Prop::AccessibilityLabel(String::new()),
        },
        Mutation::SetProp {
            id,
            prop: Prop::Tooltip(String::new()),
        },
    ]);
    driver.pump(SETTLE);
    assert_eq!(string(button.toolTip()), None);
    assert_ne!(
        string(button.accessibilityLabel()).as_deref(),
        Some("Start")
    );
}

/// A radio group's rows are rebuilt on `Items`; the new rows show the
/// group's tooltip too.
fn a_radio_groups_rebuilt_rows_keep_its_tooltip() {
    let app = App::new().window(Window::new("Radio", || {
        RadioGroup::new(["One", "Two"]).tooltip("Pick one").into()
    }));
    let mut driver = driver(app);
    let id = only(&driver, WidgetKind::RadioGroup);
    driver.apply(vec![Mutation::SetProp {
        id,
        prop: Prop::Items(vec!["A".into(), "B".into(), "C".into()]),
    }]);
    driver.pump(SETTLE);
    let container = driver.view(id).unwrap();
    let rows = container.subviews();
    assert_eq!(rows.len(), 3);
    for row in rows.iter() {
        assert_eq!(string(row.toolTip()).as_deref(), Some("Pick one"));
    }
    assert_eq!(string(container.toolTip()).as_deref(), Some("Pick one"));
}

/// The accessibility children of a view: views, or the cells some
/// controls expose in their place.
fn ax_children(view: &NSView) -> Vec<Retained<AnyObject>> {
    view.accessibilityChildren()
        .map(|children| children.to_vec())
        .unwrap_or_default()
}

/// `AccessibilityHidden` on a surface takes it and everything in it out of
/// the accessibility tree; it stays on screen.
fn a11y_hidden_takes_a_surface_and_its_content_out() {
    let app = App::new().window(Window::new("Hidden", || {
        let hidden = signal(true);
        Column::new()
            .child(
                Surface::new()
                    .a11y_hidden(hidden)
                    .child(Text::new("Decoration")),
            )
            .child(Button::new("Show").on_click(move || hidden.set(false)))
            .into()
    }));
    let mut driver = driver(app);
    let window = driver.window(WindowId(1)).unwrap();
    let root = window.contentView().unwrap();
    let surface = driver.view(only(&driver, WidgetKind::Surface)).unwrap();
    let in_tree = |root: &NSView| {
        ax_children(root)
            .iter()
            .any(|v| std::ptr::eq(Retained::as_ptr(v).cast::<NSView>(), &*surface))
    };
    assert!(!in_tree(&root), "a hidden surface is not an element");
    assert!(!surface.isAccessibilityElement());
    assert!(ax_children(&surface).is_empty(), "nor is its content");
    assert!(!surface.isHidden(), "it stays visible");

    driver.perform(find_text(&driver, "Show"), NativeAction::Click);
    driver.pump(SETTLE);
    assert!(in_tree(&root));
    assert_eq!(ax_children(&surface).len(), 1, "its label is back");
}

/// Every surface is an element, so the widget tree's nesting survives in
/// the accessibility tree: a group by default, or the role it names.
fn surfaces_are_groups_or_take_an_explicit_role() {
    let app = App::new().window(Window::new("Roles", || {
        Column::new()
            .child(Surface::new().child(Text::new("Plain")))
            .child(
                Surface::new()
                    .a11y_role(AccessibilityRole::ListItem)
                    .child(Text::new("Item")),
            )
            .child(
                Surface::new()
                    .a11y_role(AccessibilityRole::Heading)
                    .child(Text::new("Title")),
            )
            .into()
    }));
    let driver = driver(app);
    let role_of = |text: &str| {
        let label = driver.view(find_text(&driver, text)).unwrap();
        // The label's surface: its view's superview is the surface's
        // content view, inside the surface.
        let surface = driver
            .widget_ids()
            .into_iter()
            .filter(|&id| driver.snapshot(id).unwrap().kind == WidgetKind::Surface)
            .map(|id| driver.view(id).unwrap())
            .find(|s| label.isDescendantOf(s))
            .expect("surface");
        assert!(surface.isAccessibilityElement());
        (
            string(surface.accessibilityRole()),
            string(surface.accessibilitySubrole()),
        )
    };
    assert_eq!(role_of("Plain"), (Some("AXGroup".into()), None));
    assert_eq!(
        role_of("Item"),
        (Some("AXGroup".into()), Some("AXListItem".into()))
    );
    assert_eq!(role_of("Title"), (Some("AXHeading".into()), None));
}
