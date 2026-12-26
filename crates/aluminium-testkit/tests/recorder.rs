//! The recorder mirrors what it advertises: toolbar search text and focus
//! (`toolbar_search_control`), with the headless reference's rules.

use aluminium_core::prelude::*;
use aluminium_core::runtime::FocusHandle;
use aluminium_core::view::{Toolbar, ToolbarItem};
use aluminium_core::WindowId;
use aluminium_testkit::RecordingTarget;

/// Review of #57 batch 2: an app whose search field starts with text (and
/// is focused) used to panic the recorder ("no model for
/// SetToolbarSearchText"). The field takes focus from the document's
/// editor, focused first.
#[test]
fn the_recorder_mirrors_toolbar_search_text_and_focus() {
    let query = signal("initial".to_string());
    let (body, find) = (FocusHandle::new(), FocusHandle::new());
    body.focus();
    find.focus();
    let (b, f) = (body.clone(), find.clone());
    let app = App::new().window(
        Window::new("Notes", move || {
            TextInput::new().test_id("body").focus_handle(&b).into()
        })
        .toolbar(move || {
            Toolbar::new().item(
                ToolbarItem::search("Search")
                    .text(move || query.get())
                    .focus_handle(&f)
                    .on_change(move |t| query.set(t)),
            )
        }),
    );
    let recorder = RecordingTarget::new(app);
    let w = WindowId(1);
    let item = recorder.mirror.toolbars[&w].items[0].id;
    assert_eq!(
        recorder
            .mirror
            .toolbar_search_text
            .get(&(w, item))
            .map(String::as_str),
        Some("initial")
    );
    assert_eq!(recorder.mirror.focused_toolbar_item.get(&w), Some(&item));
    assert_eq!(recorder.mirror.focused, None, "one focus owner");
}

/// A disabled search field takes no focus, and what has it keeps it.
#[test]
fn the_recorder_gives_a_disabled_toolbar_search_no_focus() {
    for enabled in [false, true] {
        let (body, find) = (FocusHandle::new(), FocusHandle::new());
        body.focus();
        find.focus();
        let app = App::new().window(
            Window::new("Notes", move || TextInput::new().focus_handle(&body).into()).toolbar(
                move || {
                    let search = ToolbarItem::search("Search").focus_handle(&find);
                    Toolbar::new().item(search.enabled(enabled))
                },
            ),
        );
        let mirror = RecordingTarget::new(app).mirror;
        let search = mirror.focused_toolbar_item.contains_key(&WindowId(1));
        assert_eq!(search, enabled);
        assert_eq!(mirror.focused.is_none(), enabled);
    }
}

/// A number input's range as a client may send it, empty or NaN (the
/// core's own `NumberInput::new` never does), does not panic the
/// recorder: a value is held between `max` then `min`, as the headless
/// reference does.
#[test]
fn the_recorder_takes_an_empty_or_nan_number_range_without_panicking() {
    use aluminium_core::protocol::{Mutation, Prop, WidgetKind};
    let app = App::new().window(Window::new("Numbers", || {
        NumberInput::new(0.0, 10.0).bind(signal(3.0)).into()
    }));
    let mut recorder = RecordingTarget::new(app);
    let id = *recorder
        .mirror
        .widgets
        .iter()
        .find(|(_, w)| w.kind == WidgetKind::NumberInput)
        .expect("a number input")
        .0;
    for (min, max) in [(5.0, -3.0), (f64::NAN, 2.0), (1.0, f64::NAN)] {
        recorder.mirror.apply(&[
            Mutation::SetProp {
                id,
                prop: Prop::Range { min, max },
            },
            Mutation::SetProp {
                id,
                prop: Prop::Value(7.0),
            },
        ]);
    }
    assert!(!recorder.mirror.widgets[&id].value.is_nan());
}
