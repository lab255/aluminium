//! The recorder mirrors what it advertises: toolbar search text and focus
//! (`toolbar_search_control`), with the headless reference's rules.

use aluminium_core::prelude::*;
use aluminium_core::runtime::FocusHandle;
use aluminium_core::view::{Toolbar, ToolbarItem};
use aluminium_core::WindowId;
use aluminium_testkit::{HeadlessTarget, Input, RecordingTarget, ScenarioTarget};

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

/// Neither target types in a toolbar search field behind a modal surface.
#[test]
fn a_toolbar_search_behind_a_dialog_takes_no_text() {
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    let window = WindowId(1);
    let typed = Input::TypeInToolbarSearch {
        window,
        title: "Search".into(),
        text: "abc".into(),
        item: None,
    };
    for modal in [false, true] {
        let app = || {
            let content = move || {
                if modal {
                    show_modal_overlay(OverlayPlacement::Center, || Text::new("Notice").into());
                }
                Text::new("Content").into()
            };
            let toolbar = || Toolbar::new().item(ToolbarItem::search("Search"));
            App::new().window(Window::new("Notes", content).toolbar(toolbar))
        };
        let recorded = RecordingTarget::new(app()).input(&typed);
        assert_eq!(recorded.is_err(), modal, "{recorded:?}");
        let headless = HeadlessTarget::new(app()).input(&typed);
        assert_eq!(headless.is_err(), modal, "{headless:?}");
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

/// A key goes to the window it is pressed in, and to its topmost modal
/// surface: an editor that types tabs elsewhere gets none.
#[test]
fn the_recorder_types_a_tab_only_where_the_key_goes() {
    use aluminium_core::inspect::NativeAction;
    use aluminium_core::protocol::TextTabKey;
    use aluminium_core::{Key, Modifiers, WidgetId, WidgetKind};
    use aluminium_testkit::{Input, ScenarioTarget};
    let press = |recorder: &mut RecordingTarget, window| {
        let (key, modifiers) = (Key::Tab, Modifiers::NONE);
        recorder
            .input(&Input::Key {
                window: WindowId(window),
                key,
                modifiers,
            })
            .unwrap();
    };
    let editor = |handle: &FocusHandle| {
        TextArea::new()
            .tab_key(TextTabKey::InsertsTab)
            .focus_handle(handle)
    };
    let kinds = |recorder: &RecordingTarget, kind| -> Vec<WidgetId> {
        let all = recorder.mirror.widgets.iter();
        let mut ids: Vec<_> = all.filter(|(_, w)| w.kind == kind).collect();
        ids.sort_by_key(|(id, _)| id.0);
        ids.into_iter().map(|(id, _)| *id).collect()
    };

    let handle = FocusHandle::new();
    handle.focus();
    let app = App::new()
        .window(Window::new("A", move || editor(&handle).into()))
        .window(Window::new("B", || TextInput::new().into()));
    let mut recorder = RecordingTarget::new(app);
    let area = kinds(&recorder, WidgetKind::TextArea)[0];
    press(&mut recorder, 1);
    assert_eq!(recorder.mirror.widgets[&area].text, "\t", "its own window");
    press(&mut recorder, 2);
    assert_eq!(recorder.mirror.widgets[&area].text, "\t", "another window");
    let field = kinds(&recorder, WidgetKind::TextInput)[0];
    assert_eq!(recorder.mirror.focused, Some(field));

    // Behind a modal surface of the same window: into that one.
    let app = App::new().window(Window::new("A", move || {
        aluminium_core::show_modal_overlay(aluminium_core::OverlayPlacement::Center, || {
            TextInput::new().into()
        });
        editor(&FocusHandle::new()).into()
    }));
    let mut recorder = RecordingTarget::new(app);
    let area = kinds(&recorder, WidgetKind::TextArea)[0];
    recorder.perform(area, &NativeAction::Focus).unwrap();
    assert_eq!(recorder.mirror.focused, Some(area));
    press(&mut recorder, 1);
    assert_eq!(recorder.mirror.widgets[&area].text, "", "behind a modal");
    let inside = kinds(&recorder, WidgetKind::TextInput)[0];
    assert_eq!(recorder.mirror.focused, Some(inside));
}
