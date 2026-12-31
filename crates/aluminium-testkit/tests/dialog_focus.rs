//! POL-2: where the keyboard focus is while a dialog is open. It is a
//! state the core keeps, not a choice made once as the dialog opens
//! (`docs/BACKEND_CONTRACT.md`, "Focus in a dialog").

use aluminium_core::components::shell::{ActionRole, Alert, AlertAction, Dialog};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Key, Modifiers, Mutation, WidgetKind};
use aluminium_core::view::{show_modal_overlay, show_overlay, OverlayPlacement};
use aluminium_core::{App, FocusHandle, UiCore, WidgetId, Window, WindowId};
use aluminium_testkit::polish::paint::focus_is_on_a_control;
use aluminium_testkit::polish::{Preset, PresetMetrics};
use std::cell::Cell;
use std::rc::Rc;

const W: WindowId = WindowId(1);
/// Where a dialog's focus shows, so that it is on a control.
const DRAWN: [Preset; 2] = [Preset::Windows, Preset::Gnome];

fn on(preset: Preset, view: impl Fn() -> View + 'static) -> HeadlessUi {
    let window = Window::new("t", view).size(500.0, 400.0);
    let core = UiCore::new(App::new().theme(preset.theme()).window(window));
    core.set_metrics(PresetMetrics::new(preset));
    let mut ui = HeadlessUi::from_core(core, aluminium_core::headless::headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    ui
}

/// A window with a button that opens `dialog`, focused and pressed.
fn opened(preset: Preset, dialog: impl Fn() -> Dialog + Clone + 'static) -> HeadlessUi {
    let mut ui = on(preset, move || {
        let dialog = dialog.clone();
        Row::new()
            .child(Button::new("Before").test_id("before"))
            .child(
                Button::new("Open")
                    .test_id("open")
                    .on_click(move || drop(dialog().show())),
            )
            .child(Button::new("After").test_id("after"))
            .into()
    });
    press(&mut ui, "open");
    ui
}

fn id(ui: &HeadlessUi, test_id: &str) -> WidgetId {
    ui.find_by_test_id(test_id)
        .unwrap_or_else(|| panic!("no {test_id}"))
}

/// Focus the button and press it with Space, as a keyboard user does.
fn press(ui: &mut HeadlessUi, test_id: &str) {
    let button = id(ui, test_id);
    ui.focus(button);
    ui.key_down(button, Key::Space, Modifiers::NONE);
}

fn key(ui: &mut HeadlessUi, key: Key) {
    ui.press_key(W, key, Modifiers::NONE);
}

/// What the focused widget is called: its test id, its text or its label.
fn focused(ui: &HeadlessUi) -> String {
    let Some(id) = ui.focused() else {
        return "nothing".into();
    };
    let w = ui.widget(id);
    let named = w.a11y_identifier.clone().filter(|id| !id.is_empty());
    named
        .or_else(|| Some(w.text.clone()).filter(|t| !t.is_empty()))
        .or_else(|| w.a11y_label.clone())
        .unwrap_or_else(|| format!("{:?}", w.kind))
}

#[track_caller]
fn on_a_control(ui: &HeadlessUi) {
    let found = focus_is_on_a_control(ui, W);
    assert!(found.is_empty(), "{found:#?}");
}

fn rename(content: impl Fn() -> View + 'static) -> Dialog {
    Dialog::new("Rename", content)
        .action(AlertAction::cancel())
        .action(AlertAction::default("Rename"))
}

// ---------------------------------------------------------------------------
// While it is open

/// `.autofocus()` on what cannot take the focus asks for nothing.
#[test]
fn an_autofocus_that_cannot_be_had_leaves_the_choice_to_the_dialog() {
    for preset in DRAWN {
        for hidden in [true, false] {
            let ui = opened(preset, move || {
                rename(move || {
                    let field = TextInput::new().autofocus();
                    let field = match hidden {
                        true => field.hidden(true),
                        false => field.enabled(false),
                    };
                    Column::new()
                        .child(field)
                        .child(TextInput::new().test_id("name"))
                        .into()
                })
            });
            assert_eq!(focused(&ui), "name", "{preset} hidden: {hidden}");
            on_a_control(&ui);
        }
    }
}

/// The three ways the focused field can go: removed, hidden, disabled.
#[test]
fn losing_the_focused_control_chooses_again() {
    for preset in DRAWN {
        for way in ["removed", "hidden", "disabled"] {
            let gone = signal(false);
            let mut ui = opened(preset, move || {
                rename(move || {
                    Column::new()
                        .child(Dyn::new(move || -> View {
                            match way == "removed" && gone.get() {
                                true => Text::new("Taken").into(),
                                false => TextInput::new()
                                    .test_id("first")
                                    .hidden(move || way == "hidden" && gone.get())
                                    .enabled(move || !(way == "disabled" && gone.get()))
                                    .into(),
                            }
                        }))
                        .child(TextInput::new().test_id("second"))
                        .into()
                })
            });
            assert_eq!(focused(&ui), "first", "{preset}");
            gone.set(true);
            ui.flush();
            assert_eq!(focused(&ui), "second", "{preset} {way}");
            on_a_control(&ui);
            // Coming back, it does not take the focus from the second.
            gone.set(false);
            ui.flush();
            assert_eq!(focused(&ui), "second", "{preset} {way}, back");
        }
    }
}

/// A dialog that starts with nothing to operate has the focus on its
/// panel, and gives it to the first control that comes; the panel is then
/// no Tab stop.
#[test]
fn content_that_arrives_later_gets_the_focus() {
    for preset in DRAWN {
        let ready = signal(false);
        let mut ui = opened(preset, move || {
            Dialog::new("Profile", move || {
                Column::new().child(Dyn::new(move || -> View {
                    match ready.get() {
                        true => TextInput::new().test_id("name").into(),
                        false => Text::new("Loading").into(),
                    }
                }))
            })
        });
        assert_eq!(focused(&ui), "Profile", "{preset}");
        on_a_control(&ui);
        ready.set(true);
        ui.flush();
        assert_eq!(focused(&ui), "name", "{preset}");
        on_a_control(&ui);
        ui.tab(W, true);
        assert_eq!(focused(&ui), "name", "{preset}: the only Tab stop");
        // And back to the panel, which can take it again.
        ready.set(false);
        ui.flush();
        assert_eq!(focused(&ui), "Profile", "{preset}");
    }
}

/// What the user or the app chose stays, whatever else changes.
#[test]
fn a_chosen_focus_stays() {
    for preset in DRAWN {
        let note = signal(String::new());
        let more = signal(false);
        let second = FocusHandle::new();
        let bound = second.clone();
        let mut ui = opened(preset, move || {
            let bound = bound.clone();
            rename(move || {
                Column::new()
                    .child(Dyn::new(move || -> View {
                        match more.get() {
                            true => TextInput::new().test_id("new first").into(),
                            false => Text::new("").into(),
                        }
                    }))
                    .child(TextInput::new().test_id("first"))
                    .child(TextInput::new().test_id("second").focus_handle(&bound))
                    .child(Text::dynamic(move || note.get()))
                    .into()
            })
        });
        ui.tab(W, true);
        assert_eq!(focused(&ui), "second", "{preset}");
        note.set("Checking".into());
        more.set(true);
        ui.flush();
        assert_eq!(focused(&ui), "second", "{preset}: the user's");
        let first = id(&ui, "first");
        ui.focus(first);
        second.focus();
        ui.flush();
        assert_eq!(focused(&ui), "second", "{preset}: the app's");
    }
}

/// Leaving the window is not losing the focus: the backend gives it back,
/// and a request now would bring the window to the front.
#[test]
fn a_window_the_user_left_is_not_called_back() {
    for preset in Preset::ALL {
        let note = signal(String::new());
        let mut ui = opened(preset, move || {
            rename(move || {
                Column::new()
                    .child(TextInput::new().test_id("name"))
                    .child(Text::dynamic(move || note.get()))
                    .into()
            })
        });
        ui.blur();
        assert_eq!(focused(&ui), "nothing", "{preset}");
        note.set("Saved elsewhere".into());
        let batch = ui.core().flush();
        assert!(
            !batch.iter().any(|m| matches!(m, Mutation::Focus { .. })),
            "{preset}: {batch:?}"
        );
        ui.apply_mutations(batch);
    }
}

/// Tab and Shift-Tab go round the dialog's controls, never to what is
/// behind it, and focus that lands there anyway (a backend's own Tab, the
/// app) comes back.
#[test]
fn tab_stays_in_the_dialog() {
    for preset in Preset::ALL {
        let mut ui = opened(preset, || {
            rename(|| TextInput::new().test_id("name").into())
        });
        let behind = ["before", "open", "after"].map(|b| id(&ui, b));
        let mut seen = Vec::new();
        for forward in [true, true, true, true, true, false, false, false, false] {
            ui.tab(W, forward);
            assert!(
                !behind.contains(&ui.focused().expect("a focus")),
                "{preset}"
            );
            seen.push(focused(&ui));
        }
        for control in ["name", "Cancel", "Rename"] {
            assert!(seen.iter().any(|s| s == control), "{preset}: {seen:?}");
        }
        ui.focus(behind[2]);
        assert!(
            !behind.contains(&ui.focused().expect("a focus")),
            "{preset}"
        );
        if preset != Preset::MacOS {
            on_a_control(&ui);
        }
    }
}

/// An overlay shown over the dialog (a menu, a picker's flyout) may have
/// the focus.
#[test]
fn an_overlay_over_the_dialog_may_have_the_focus() {
    for preset in Preset::ALL {
        let mut ui = opened(preset, || {
            rename(|| {
                Button::new("Pick")
                    .test_id("pick")
                    .on_click(|| {
                        drop(show_overlay(OverlayPlacement::Center, || {
                            TextInput::new().test_id("filter").autofocus().into()
                        }))
                    })
                    .into()
            })
        });
        press(&mut ui, "pick");
        assert_eq!(focused(&ui), "filter", "{preset}");
        ui.flush();
        assert_eq!(focused(&ui), "filter", "{preset}");
    }
}

/// A modal overlay of the app's own keeps the same state.
#[test]
fn a_modal_overlay_of_the_apps_keeps_the_focus_too() {
    for preset in DRAWN {
        let gone = signal(false);
        let mut ui = on(preset, move || {
            Button::new("Open")
                .test_id("open")
                .on_click(move || {
                    drop(show_modal_overlay(OverlayPlacement::Center, move || {
                        Column::new()
                            .child(TextInput::new().test_id("a").hidden(move || gone.get()))
                            .child(TextInput::new().test_id("b"))
                            .into()
                    }))
                })
                .into()
        });
        press(&mut ui, "open");
        assert_eq!(focused(&ui), "a", "{preset}");
        gone.set(true);
        ui.flush();
        assert_eq!(focused(&ui), "b", "{preset}");
        ui.tab(W, true);
        assert_eq!(focused(&ui), "b", "{preset}");
    }
}

/// macOS: the panel has it until something asks, and gets it back.
#[test]
fn a_macos_dialog_gives_a_lost_focus_to_its_panel() {
    let gone = signal(false);
    let mut ui = opened(Preset::MacOS, move || {
        rename(move || {
            Column::new()
                .child(
                    TextInput::new()
                        .test_id("a")
                        .autofocus()
                        .hidden(move || gone.get()),
                )
                .child(TextInput::new().test_id("b"))
                .into()
        })
    });
    assert_eq!(focused(&ui), "a");
    gone.set(true);
    ui.flush();
    assert_eq!(focused(&ui), "Rename");
    assert_eq!(
        ui.widget(ui.focused().unwrap()).a11y_label.as_deref(),
        Some("Rename"),
        "the panel, not the button"
    );
}

// ---------------------------------------------------------------------------
// Closing it

#[test]
fn closing_returns_the_focus_to_what_opened_it() {
    for preset in Preset::ALL {
        for way in [Key::Escape, Key::Enter] {
            let mut ui = opened(preset, || {
                rename(|| TextInput::new().test_id("name").into())
            });
            key(&mut ui, way);
            assert!(ui.find_by_test_id("name").is_none(), "{preset}: closed");
            assert_eq!(focused(&ui), "open", "{preset} {way:?}");
        }
    }
}

#[test]
fn closing_a_nested_dialog_returns_the_focus_to_the_outer_one() {
    for preset in Preset::ALL {
        let mut ui = opened(preset, || {
            Dialog::new("Outer", || {
                Column::new().child(TextInput::new().test_id("name")).child(
                    Button::new("Next").test_id("next").on_click(|| {
                        drop(
                            Dialog::new("Inner", || TextInput::new().test_id("code"))
                                .action(AlertAction::cancel())
                                .show(),
                        )
                    }),
                )
            })
            .action(AlertAction::cancel())
        });
        press(&mut ui, "next");
        assert!(ui.find_by_test_id("code").is_some(), "{preset}");
        key(&mut ui, Key::Escape);
        assert!(ui.find_by_test_id("code").is_none(), "{preset}");
        assert_eq!(focused(&ui), "next", "{preset}");
        key(&mut ui, Key::Escape);
        assert_eq!(focused(&ui), "open", "{preset}");
    }
}

/// The opener goes with what the dialog did (a deleted row's button): the
/// nearest that can take the focus has it, the following one first.
#[test]
fn closing_without_the_opener_goes_to_the_nearest_control() {
    for preset in Preset::ALL {
        for (left, expected) in [(vec![0, 1, 3], "3"), (vec![0, 1], "1"), (vec![], "Undo")] {
            let rows = signal(vec![0u32, 1, 2, 3]);
            let mut ui = on(preset, move || {
                let left = left.clone();
                Column::new()
                    .child(Text::new("Items"))
                    .child(list_keyed(
                        move || rows.get(),
                        |i| *i,
                        move |_, &i| {
                            let left = left.clone();
                            Button::new(format!("Delete {i}"))
                                .test_id(i.to_string())
                                .on_click(move || {
                                    let left = left.clone();
                                    drop(
                                        Dialog::new("Delete?", || Text::new("For good."))
                                            .action(AlertAction::cancel())
                                            .action(AlertAction::default("Delete"))
                                            .on_action(move |i| {
                                                if i == Some(1) {
                                                    rows.set(left.clone());
                                                }
                                            })
                                            .show(),
                                    )
                                })
                                .into()
                        },
                    ))
                    .child(Button::new("Undo").test_id("Undo"))
                    .into()
            });
            press(&mut ui, "2");
            key(&mut ui, Key::Enter);
            assert_eq!(focused(&ui), expected, "{preset}");
        }
    }
}

/// What the app focuses as it closes the dialog wins, and a dialog shown by
/// a dialog's action returns the focus to what opened the first.
#[test]
fn the_app_and_a_following_dialog_come_first() {
    for preset in Preset::ALL {
        let after = FocusHandle::new();
        let mut ui = on(preset, move || {
            let after = after.clone();
            let bound = after.clone();
            Column::new()
                .child(Button::new("Ask").test_id("ask").on_click(move || {
                    let after = after.clone();
                    drop(
                        rename(|| Text::new("").into())
                            .on_action(move |_| after.focus())
                            .show(),
                    )
                }))
                .child(Button::new("Two").test_id("two").on_click(|| {
                    drop(
                        rename(|| Text::new("").into())
                            .on_action(|_| {
                                drop(rename(|| TextInput::new().test_id("then").into()).show())
                            })
                            .show(),
                    )
                }))
                .child(TextInput::new().test_id("after").focus_handle(&bound))
                .into()
        });
        press(&mut ui, "ask");
        key(&mut ui, Key::Enter);
        assert_eq!(focused(&ui), "after", "{preset}");
        press(&mut ui, "two");
        key(&mut ui, Key::Enter);
        assert!(ui.find_by_test_id("then").is_some(), "{preset}");
        key(&mut ui, Key::Escape);
        assert_eq!(focused(&ui), "two", "{preset}");
    }
}

/// What the app asks for behind a dialog, as it shows it or later, has the
/// focus when the dialog closes: so too for a dialog shown in place of the
/// first.
#[test]
fn a_focus_asked_for_before_the_dialog_is_what_it_returns_to() {
    for preset in Preset::ALL {
        let field = FocusHandle::new();
        let second = FocusHandle::new();
        let mut ui = on(preset, move || {
            let (first, then) = (field.clone(), second.clone());
            let ask = move || {
                first.focus();
                let then = then.clone();
                let dialog = rename(|| TextInput::new().test_id("name").into());
                let dialog = dialog.on_action(move |action| {
                    if action != Some(1) {
                        return;
                    }
                    then.focus();
                    drop(rename(|| TextInput::new().test_id("then").into()).show());
                });
                drop(dialog.show());
            };
            Column::new()
                .child(Button::new("Ask").test_id("ask").on_click(ask))
                .child(TextInput::new().test_id("field").focus_handle(&field))
                .child(TextInput::new().test_id("second").focus_handle(&second))
                .into()
        });
        press(&mut ui, "ask");
        let inside = ui.focused().expect("a focus");
        let behind = ["ask", "field", "second"].map(|b| id(&ui, b));
        assert!(!behind.contains(&inside), "{preset}: in the dialog");
        key(&mut ui, Key::Escape);
        assert_eq!(focused(&ui), "field", "{preset}");
        // Its action focuses another field and shows a dialog.
        press(&mut ui, "ask");
        key(&mut ui, Key::Enter);
        assert!(ui.find_by_test_id("then").is_some(), "{preset}");
        key(&mut ui, Key::Escape);
        assert_eq!(focused(&ui), "second", "{preset}");
    }
}

/// So too with another dialog over it, with nothing focused before, and
/// while it is open; not for what can no longer take the focus.
#[test]
fn a_focus_asked_for_behind_open_dialogs_waits_for_them() {
    for preset in Preset::ALL {
        let field = FocusHandle::new();
        let ask = field.clone();
        let off = signal(false);
        let mut ui = on(preset, move || {
            Column::new()
                .child(Button::new("Open").test_id("open").on_click(|| {
                    let again = || {
                        Button::new("More").test_id("more").on_click(|| {
                            drop(rename(|| TextInput::new().test_id("inner").into()).show())
                        })
                    };
                    drop(rename(move || again().into()).show());
                }))
                .child(
                    TextInput::new()
                        .test_id("field")
                        .focus_handle(&field)
                        .enabled(move || !off.get()),
                )
                .into()
        });
        // Opened by the mouse, with nothing focused.
        assert_eq!(ui.focused(), None);
        ui.click("Open");
        press(&mut ui, "more");
        let inside = ui.focused();
        ask.focus();
        ui.flush();
        assert_eq!(ui.focused(), inside, "{preset}: it stays in the dialog");
        key(&mut ui, Key::Escape);
        assert_eq!(focused(&ui), "more", "{preset}");
        key(&mut ui, Key::Escape);
        assert_eq!(focused(&ui), "field", "{preset}");

        press(&mut ui, "open");
        ask.focus();
        ui.flush();
        off.set(true);
        ui.flush();
        key(&mut ui, Key::Escape);
        assert_eq!(focused(&ui), "open", "{preset}");
    }
}

/// Two fields and a toolbar's search field; their handles, and how to open
/// a dialog with a field of its own.
fn with_search(preset: Preset) -> (HeadlessUi, [FocusHandle; 3], Signal<bool>) {
    with_search_asked(preset, true, |_| [(); 3])
}

/// [`with_search`], its search field `enabled` or not; `ask` runs before the
/// window is there.
fn with_search_asked(
    preset: Preset,
    enabled: bool,
    ask: impl Fn(&[FocusHandle; 3]) -> [(); 3],
) -> (HeadlessUi, [FocusHandle; 3], Signal<bool>) {
    use aluminium_core::view::{Toolbar, ToolbarItem};
    let handles: [FocusHandle; 3] = std::array::from_fn(|_| FocusHandle::new());
    ask(&handles);
    let [a, b, search] = handles.clone();
    let enabled = signal(enabled);
    let body = move || {
        Column::new()
            .child(Button::new("Open").test_id("open").on_click(|| {
                drop(rename(|| TextInput::new().test_id("name").autofocus().into()).show())
            }))
            .child(TextInput::new().test_id("a").focus_handle(&a))
            .child(TextInput::new().test_id("b").focus_handle(&b))
            .into()
    };
    let window = Window::new("t", body).size(500.0, 400.0).toolbar(move || {
        let field = ToolbarItem::search("Search").focus_handle(&search);
        Toolbar::new().item(field.enabled(move || enabled.get()))
    });
    let core = UiCore::new(App::new().theme(preset.theme()).window(window));
    core.set_metrics(PresetMetrics::new(preset));
    let mut ui = HeadlessUi::from_core(core, aluminium_core::headless::headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    (ui, handles, enabled)
}

/// What has the keyboard in [`with_search`]'s window: "search", or a widget.
fn keyboard(ui: &HeadlessUi) -> String {
    match ui.windows[&W].focused_toolbar_item {
        Some(_) => "search".into(),
        None => focused(ui),
    }
}

/// A toolbar's search field is behind an open dialog like any other.
#[test]
fn a_toolbars_search_field_waits_for_the_dialog() {
    for preset in Preset::ALL {
        let (mut ui, [_, _, search], enabled) = with_search(preset);
        press(&mut ui, "open");
        assert_eq!(keyboard(&ui), "name", "{preset}");
        search.focus();
        ui.flush();
        assert_eq!(keyboard(&ui), "name", "{preset}: it stays in the dialog");
        key(&mut ui, Key::Escape);
        assert!(ui.find_by_test_id("name").is_none(), "{preset}: closed");
        assert_eq!(keyboard(&ui), "search", "{preset}");
        // One that is disabled by then is passed over, as a field is.
        press(&mut ui, "open");
        search.focus();
        ui.flush();
        enabled.set(false);
        ui.flush();
        key(&mut ui, Key::Escape);
        assert_eq!(keyboard(&ui), "open", "{preset}");
    }
}

/// The last request counts, also of a target asked for before, whether it
/// is a widget or a toolbar's field, with a dialog open or without, and
/// however the requests fall into batches.
#[test]
fn the_last_focus_request_wins_however_they_are_batched() {
    let names = ["a", "b", "search"];
    for preset in Preset::ALL {
        for order in [[1, 0, 1], [2, 0, 2], [0, 2, 0], [0, 1, 2], [2, 1, 0]] {
            for (dialog, each) in [(true, false), (true, true), (false, false), (false, true)] {
                let (mut ui, handles, _) = with_search(preset);
                if dialog {
                    press(&mut ui, "open");
                }
                for i in order {
                    handles[i].focus();
                    if each {
                        ui.flush();
                    }
                }
                ui.flush();
                if dialog {
                    assert_eq!(keyboard(&ui), "name", "{preset} {order:?}");
                    key(&mut ui, Key::Escape);
                }
                let last = names[order[2]];
                let what = format!("{preset} {order:?} dialog {dialog} each {each}");
                assert_eq!(keyboard(&ui), last, "{what}");
            }
        }
    }
}

/// So does the last one made before the window is there, though a toolbar is
/// put in before the content. A disabled search field is no request.
#[test]
fn the_last_request_made_before_the_window_opens_wins() {
    let names = ["a", "b", "search"];
    for preset in Preset::ALL {
        for order in [[1, 0, 1], [2, 0, 2], [0, 2, 0], [0, 1, 2], [2, 1, 0]] {
            for enabled in [true, false] {
                let ask = |handles: &[FocusHandle; 3]| order.map(|i| handles[i].focus());
                let (ui, _, _) = with_search_asked(preset, enabled, ask);
                let mut last = order.iter().rev().filter(|i| enabled || **i != 2);
                let last = names[*last.next().expect("a widget")];
                let what = format!("{preset} {order:?} enabled {enabled}");
                assert_eq!(keyboard(&ui), last, "{what}");
            }
        }
    }
}

/// Closing gives the focus back unless what was asked for before, in the same
/// batch, can take it as the batch ends: a search field or a widget that is
/// disabled, or disabled or removed after the request, cannot.
#[test]
fn closing_gives_the_focus_back_past_a_request_that_cannot_have_it() {
    use aluminium_core::view::{FocusOnClose, Popover, Toolbar, ToolbarItem};
    use std::cell::RefCell;
    type Close = Box<dyn Fn()>;
    for preset in Preset::ALL {
        for surface in ["dialog", "at an anchor", "without one", "to another"] {
            for target in ["search", "field"] {
                for way in ["enabled", "disabled", "disabled after", "removed after"] {
                    if (target, way) == ("search", "removed after") {
                        continue;
                    }
                    let (enabled, there) = (signal(true), signal(true));
                    let [open, field, search, other] = std::array::from_fn(|_| FocusHandle::new());
                    let ask = match target {
                        "search" => search.clone(),
                        _ => field.clone(),
                    };
                    let shown: Rc<RefCell<Option<Close>>> = Rc::default();
                    let slot = shown.clone();
                    let body = move || {
                        let (slot, anchor, to) = (slot.clone(), open.clone(), other.clone());
                        let field = field.clone();
                        let name = || TextInput::new().test_id("name").autofocus().into();
                        let show = move || {
                            let popover = Popover::new(name);
                            if surface == "dialog" {
                                let dialog = rename(name).show();
                                *slot.borrow_mut() = Some(Box::new(move || dialog.close()));
                                return;
                            }
                            let popover = match surface {
                                "at an anchor" => popover.anchor(&anchor),
                                "without one" => popover,
                                _ => popover
                                    .anchor(&anchor)
                                    .focus_on_close(FocusOnClose::To(to.clone())),
                            };
                            let shown = popover.show();
                            *slot.borrow_mut() = Some(Box::new(move || shown.close()));
                        };
                        Column::new()
                            .child(
                                Button::new("Open")
                                    .test_id("open")
                                    .focus_handle(&open)
                                    .on_click(show),
                            )
                            .child(TextInput::new().test_id("other").focus_handle(&other))
                            .child(Dyn::new(move || -> View {
                                match there.get() {
                                    true => TextInput::new()
                                        .test_id("field")
                                        .focus_handle(&field)
                                        .enabled(move || enabled.get())
                                        .into(),
                                    false => Text::new("Gone").into(),
                                }
                            }))
                            .into()
                    };
                    let window = Window::new("t", body).size(500.0, 400.0).toolbar(move || {
                        let item = ToolbarItem::search("Search").focus_handle(&search);
                        Toolbar::new().item(item.enabled(move || enabled.get()))
                    });
                    let core = UiCore::new(App::new().theme(preset.theme()).window(window));
                    core.set_metrics(PresetMetrics::new(preset));
                    let able = aluminium_core::headless::headless_capabilities();
                    let mut ui = HeadlessUi::from_core(core, able);
                    let batch = ui.core().init();
                    ui.apply_mutations(batch);

                    press(&mut ui, "open");
                    let what = format!("{preset} {surface}, {target} {way}");
                    assert_eq!(keyboard(&ui), "name", "{what}");
                    if way == "disabled" {
                        enabled.set(false);
                        ui.flush();
                    }
                    let close = shown.borrow_mut().take().expect("shown");
                    aluminium_core::reactive::batch(|| {
                        ask.focus();
                        match way {
                            "disabled after" => enabled.set(false),
                            "removed after" => there.set(false),
                            _ => {}
                        }
                        close();
                    });
                    ui.flush();
                    let expected = match (way, surface) {
                        ("enabled", _) => target,
                        (_, "to another") => "other",
                        _ => "open",
                    };
                    assert_eq!(keyboard(&ui), expected, "{what}");
                }
            }
        }
    }
}

/// A field in a cell of a table is in what the table is in: a click on it
/// in a dialog leaves the focus there, one hidden with the table loses it,
/// and closing gives the focus back.
#[test]
fn a_field_in_a_tables_cell_is_in_the_dialog() {
    use aluminium_core::components::content::{Cell as TableCell, Table, TableColumn};
    use aluminium_core::protocol::PointerButton;
    use aluminium_core::view::Popover;
    for preset in Preset::ALL {
        for modal in [true, false] {
            let hidden = signal(false);
            let content = move || -> View {
                let table = Table::new(|| vec![1u64, 2], |n| *n).column(TableColumn::new(
                    "name",
                    "Name",
                    |n: &u64| {
                        let name = format!("field {n}");
                        TableCell::view(move || TextInput::new().test_id(name.clone()))
                    },
                ));
                let table = Column::new().grow().child(table);
                let table = table.hidden(move || hidden.get());
                Column::new()
                    .width(200.0)
                    .height(160.0)
                    .child(TextInput::new().test_id("name"))
                    .child(table)
                    .into()
            };
            let mut ui = on(preset, move || {
                let open = FocusHandle::new();
                let anchor = open.clone();
                let button = Button::new("Open").test_id("open").focus_handle(&open);
                button
                    .on_click(move || match modal {
                        true => drop(rename(content).show()),
                        false => drop(Popover::new(content).anchor(&anchor).show()),
                    })
                    .into()
            });
            press(&mut ui, "open");
            let what = format!("{preset} modal {modal}");
            let first = focused(&ui);
            let at = ui.absolute_frame(id(&ui, "field 2"));
            let (x, y) = (at.x + at.width / 2.0, at.y + at.height / 2.0);
            ui.pointer_down(W, x, y, PointerButton::Primary);
            ui.pointer_up(W, x, y, PointerButton::Primary);
            ui.flush();
            assert_eq!(focused(&ui), "field 2", "{what}: clicked");
            if modal {
                hidden.set(true);
                ui.flush();
                assert_eq!(focused(&ui), first, "{what}: hidden with the table");
            }
            key(&mut ui, Key::Escape);
            assert!(ui.find_by_test_id("name").is_none(), "{what}: closed");
            assert_eq!(focused(&ui), "open", "{what}: given back");
        }
    }
}

/// A dialog opened from a control in a table's cell, whose row goes while the
/// dialog is open: the focus stays in that table, on the control of the row
/// that is nearest (the next one, or the one before the last), and does not go
/// to the window's first control.
#[test]
fn a_row_that_goes_under_its_dialog_leaves_the_focus_to_its_table() {
    use aluminium_core::components::content::{Cell as TableCell, Table, TableColumn};
    for preset in Preset::ALL {
        for (goes, stay, takes) in [(2, [1, 3], "edit 3"), (3, [1, 2], "edit 2")] {
            let rows = signal(vec![1u64, 2, 3]);
            let mut ui = on(preset, move || {
                let table = Table::new(move || rows.get(), |n| *n).column(TableColumn::new(
                    "edit",
                    "Edit",
                    |n: &u64| {
                        let name = format!("edit {n}");
                        TableCell::view(move || {
                            let button = Button::new("Edit").test_id(name.clone());
                            button.on_click(|| drop(rename(|| Text::new("Name").into()).show()))
                        })
                    },
                ));
                Column::new()
                    .child(Button::new("First").test_id("first"))
                    .child(Column::new().height(200.0).child(table))
                    .into()
            });
            press(&mut ui, &format!("edit {goes}"));
            rows.set(stay.to_vec());
            ui.flush();
            key(&mut ui, Key::Escape);
            assert_eq!(focused(&ui), takes, "{preset}: row {goes} went");
        }
    }
}

/// A dialog opened from a widget a component made outside the tree, in
/// something that is hidden while the dialog is open: closing does not give
/// the focus to what cannot be seen.
#[test]
fn a_made_widget_that_is_hidden_gets_no_focus_back() {
    use aluminium_core::protocol::{Event, NativeParent, Rect};
    use aluminium_core::runtime::{OwnerReply, WidgetOwner};
    struct Component;
    impl WidgetOwner for Component {
        fn event(&self, _: Event) -> OwnerReply {
            OwnerReply::default()
        }
    }
    for preset in Preset::ALL {
        for hide in [false, true] {
            let hidden = signal(false);
            let mut ui = on(preset, move || {
                let holder = Surface::new().test_id("holder").min_height(60.0);
                let holder = Column::new().child(holder).hidden(move || hidden.get());
                let shown = Button::new("Shown").test_id("shown");
                let shown = shown.on_click(|| drop(rename(|| Text::new("Name").into()).show()));
                Column::new().child(holder).child(shown).into()
            });
            let parent = NativeParent::SurfaceContent(id(&ui, "holder"));
            let made = ui.core().reserve_widget_id(parent);
            ui.core().set_widget_owner(made, Some(Rc::new(Component)));
            ui.apply_mutations(vec![
                Mutation::Create {
                    id: made,
                    kind: WidgetKind::TextInput,
                    parent,
                    props: Vec::new(),
                    before: None,
                },
                Mutation::SetFrame {
                    id: made,
                    frame: Rect::new(0.0, 0.0, 80.0, 24.0),
                },
            ]);
            ui.focus(made);
            let shown = id(&ui, "shown");
            ui.click_id(shown);
            assert_ne!(ui.focused(), Some(made), "{preset}: in the dialog");
            hidden.set(hide);
            ui.flush();
            key(&mut ui, Key::Escape);
            let expected = if hide { shown } else { made };
            assert_eq!(ui.focused(), Some(expected), "{preset} hidden {hide}");
        }
    }
}

// ---------------------------------------------------------------------------
// Return on a destructive action

/// Return never runs a destructive action the author did not make the
/// default, though Tab put the focus on it; Space does.
#[test]
fn return_never_runs_a_focused_destructive_action() {
    for preset in Preset::ALL {
        for themed in [true, false] {
            let ran = Rc::new(Cell::new(0));
            let count = ran.clone();
            let mut ui = on(preset, move || {
                let count = count.clone();
                Button::new("Open")
                    .test_id("open")
                    .on_click(move || {
                        let count = count.clone();
                        if themed {
                            drop(
                                Dialog::new("Delete?", || Text::new("For good."))
                                    .action(AlertAction::cancel())
                                    .action(AlertAction::destructive("Delete"))
                                    .on_action(move |i| {
                                        if i == Some(1) {
                                            count.set(count.get() + 1);
                                        }
                                    })
                                    .show(),
                            )
                        } else {
                            // The native button, in a modal surface.
                            drop(show_modal_overlay(OverlayPlacement::Center, move || {
                                let count = count.clone();
                                Button::new("Delete")
                                    .control_style(ControlStyle::Native)
                                    .role(aluminium_core::protocol::ButtonRole::Destructive)
                                    .on_click(move || count.set(count.get() + 1))
                                    .into()
                            }))
                        }
                    })
                    .into()
            });
            press(&mut ui, "open");
            for _ in 0..4 {
                if focused(&ui) == "Delete" {
                    break;
                }
                ui.tab(W, true);
            }
            assert_eq!(focused(&ui), "Delete", "{preset}");
            key(&mut ui, Key::Enter);
            assert_eq!(ran.get(), 0, "{preset} themed: {themed}: Return ran it");
            if themed && ui.find_by_text("For good.").is_none() {
                // macOS: Return is the default button's, or with none the
                // cancel action's, wherever the focus is.
                assert_eq!(preset, Preset::MacOS);
                continue;
            }
            assert_eq!(focused(&ui), "Delete", "{preset}: still open");
            key(&mut ui, Key::Space);
            assert_eq!(ran.get(), 1, "{preset} themed: {themed}: Space runs it");
        }
    }
}

/// The reviewer's: an alert the platform draws none of, with a checkbox
/// and one destructive action.
#[test]
fn return_in_a_destructive_alert_with_a_checkbox_does_nothing() {
    for preset in DRAWN {
        let ran = Rc::new(Cell::new(0));
        let count = ran.clone();
        let window = Window::new("t", move || {
            let count = count.clone();
            Button::new("Open")
                .test_id("open")
                .on_click(move || {
                    let count = count.clone();
                    Alert::new("Delete?")
                        .action(AlertAction::destructive("Delete"))
                        .suppression("Do not ask again", signal(false))
                        .on_choose(move |_| count.set(count.get() + 1))
                        .show()
                })
                .into()
        })
        .size(500.0, 400.0);
        let core = UiCore::new(App::new().theme(preset.theme()).window(window));
        core.set_metrics(PresetMetrics::new(preset));
        let mut capabilities = aluminium_core::headless::headless_capabilities();
        capabilities.alert_suppression = false;
        let mut ui = HeadlessUi::from_core(core, capabilities);
        let batch = ui.core().init();
        ui.apply_mutations(batch);
        press(&mut ui, "open");
        assert_ne!(focused(&ui), "Delete", "{preset}: a check comes first");
        for _ in 0..3 {
            if focused(&ui) == "Delete" {
                break;
            }
            ui.tab(W, true);
        }
        assert_eq!(focused(&ui), "Delete", "{preset}");
        key(&mut ui, Key::Enter);
        assert_eq!(ran.get(), 0, "{preset}");
        key(&mut ui, Key::Space);
        assert_eq!(ran.get(), 1, "{preset}");
    }
}

/// A destructive default is the author's word: Return runs it.
#[test]
fn return_runs_a_default_action() {
    for preset in Preset::ALL {
        let chosen = Rc::new(Cell::new(None));
        let told = chosen.clone();
        let mut ui = opened(preset, move || {
            let told = told.clone();
            Dialog::new("Empty the bin?", || Text::new(""))
                .action(AlertAction::cancel())
                .action(AlertAction::new("Empty", ActionRole::Default))
                .on_action(move |i| told.set(i))
        });
        key(&mut ui, Key::Enter);
        assert_eq!(chosen.get(), Some(1), "{preset}");
    }
}

/// Nothing but a destructive action to choose from: the panel has the
/// focus, not the action, whether it was so at opening or came to be.
#[test]
fn a_dialog_with_only_a_destructive_action_opens_on_its_panel() {
    for preset in Preset::ALL {
        let field = signal(false);
        let ran = Rc::new(Cell::new(0));
        let count = ran.clone();
        let mut ui = opened(preset, move || {
            let count = count.clone();
            Dialog::new("Delete?", move || {
                Column::new()
                    .child(Text::new("For good."))
                    .child(Dyn::new(move || -> View {
                        match field.get() {
                            true => TextInput::new().test_id("name").autofocus().into(),
                            false => Text::new("").into(),
                        }
                    }))
            })
            .action(AlertAction::destructive("Delete"))
            .on_action(move |i| count.set(count.get() + usize::from(i.is_some())))
        });
        let on_panel = |ui: &HeadlessUi, when: &str| {
            let w = ui.widget(ui.focused().expect("a focus"));
            assert_eq!(w.a11y_label.as_deref(), Some("Delete?"), "{preset}: {when}");
        };
        on_panel(&ui, "opening");
        if preset != Preset::MacOS {
            on_a_control(&ui);
        }
        for code in [Key::Enter, Key::Space] {
            key(&mut ui, code);
            assert_eq!(ran.get(), 0, "{preset}: {code:?}");
        }
        // Tab reaches the action, and there it stays the user's.
        ui.tab(W, true);
        assert_eq!(focused(&ui), "Delete", "{preset}");
        ui.flush();
        assert_eq!(focused(&ui), "Delete", "{preset}");
        // A field that comes with the focus and goes: the panel again.
        field.set(true);
        ui.flush();
        assert_eq!(focused(&ui), "name", "{preset}");
        field.set(false);
        ui.flush();
        on_panel(&ui, "after the field");
    }
}

/// An alert the platform cannot draw (no checkbox there), so that the core
/// draws it.
fn composed_alert(preset: Preset, alert: impl Fn() -> Alert + Clone + 'static) -> HeadlessUi {
    let window = Window::new("t", move || {
        let alert = alert.clone();
        Button::new("Open")
            .test_id("open")
            .on_click(move || {
                alert()
                    .suppression("Do not ask again", signal(false))
                    .show()
            })
            .into()
    })
    .size(500.0, 400.0);
    let core = UiCore::new(App::new().theme(preset.theme()).window(window));
    core.set_metrics(PresetMetrics::new(preset));
    let mut capabilities = aluminium_core::headless::headless_capabilities();
    capabilities.alert_suppression = false;
    let mut ui = HeadlessUi::from_core(core, capabilities);
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    press(&mut ui, "open");
    ui
}

/// Return on an alert without a default action. Nothing is chosen as it
/// opens, so Return does nothing; a button the user went to with the
/// keyboard has been chosen and takes it, as every button does there. One
/// that destroys never does.
#[test]
fn return_on_an_alert_without_a_default_needs_a_choice() {
    for preset in DRAWN {
        let chosen = Rc::new(Cell::new(None));
        let told = chosen.clone();
        let alert = move || {
            let told = told.clone();
            Alert::new("Two copies")
                .action(AlertAction::destructive("Replace"))
                .action(AlertAction::new("Review", ActionRole::Alternate))
                .on_choose(move |i| told.set(Some(i)))
        };
        let mut ui = composed_alert(preset, alert);
        key(&mut ui, Key::Enter);
        assert_eq!(chosen.get(), None, "{preset}: at opening");
        assert!(
            ui.find_by_text("Two copies").is_some(),
            "{preset}: still up"
        );
        for (button, runs) in [("Replace", false), ("Review", true)] {
            for _ in 0..4 {
                if focused(&ui) == button {
                    break;
                }
                ui.tab(W, true);
            }
            assert_eq!(focused(&ui), button, "{preset}");
            key(&mut ui, Key::Enter);
            assert_eq!(chosen.get().is_some(), runs, "{preset}: {button}");
        }
        assert!(ui.find_by_text("Two copies").is_none(), "{preset}: closed");
    }
}

/// The drawn button refuses it by itself, wherever it is in a modal.
#[test]
fn return_never_presses_a_themed_destructive_button() {
    for preset in DRAWN {
        let ran = Rc::new(Cell::new(0));
        let count = ran.clone();
        let mut ui = on(preset, move || {
            let count = count.clone();
            Button::new("Open")
                .test_id("open")
                .on_click(move || {
                    let count = count.clone();
                    drop(show_modal_overlay(OverlayPlacement::Center, move || {
                        let count = count.clone();
                        Button::new("Delete")
                            .control_style(ControlStyle::Themed)
                            .role(aluminium_core::protocol::ButtonRole::Destructive)
                            .on_click(move || count.set(count.get() + 1))
                            .test_id("delete")
                            .into()
                    }))
                })
                .into()
        });
        press(&mut ui, "open");
        assert_eq!(focused(&ui), "delete", "{preset}");
        key(&mut ui, Key::Enter);
        assert_eq!(ran.get(), 0, "{preset}: Return");
        key(&mut ui, Key::Space);
        assert_eq!(ran.get(), 1, "{preset}: Space");
    }
}

/// A popover opened from a dialog is above it: the first Escape closes the
/// popover, wherever the focus is, and the second the dialog.
#[test]
fn escape_closes_the_topmost_thing_first() {
    for preset in DRAWN {
        for in_the_field in [true, false] {
            let mut ui = opened(preset, || {
                Dialog::new("Edit", || {
                    let anchor = FocusHandle::new();
                    let a = anchor.clone();
                    let show = move || {
                        let field = || TextInput::new().test_id("field").into();
                        drop(aluminium_core::Popover::new(field).anchor(&a).show())
                    };
                    let more = Button::new("More").focus_handle(&anchor).test_id("more");
                    more.on_click(show)
                })
            });
            press(&mut ui, "more");
            let field = id(&ui, "field");
            let from = if in_the_field { field } else { id(&ui, "more") };
            ui.focus(from);
            key(&mut ui, Key::Escape);
            let case = format!("{preset:?}, in the field: {in_the_field}");
            assert_eq!(ui.find_by_test_id("field"), None, "{case}: the popover");
            assert!(
                ui.find_by_test_id("more").is_some(),
                "{case}: not the dialog"
            );
            key(&mut ui, Key::Escape);
            assert_eq!(ui.find_by_test_id("more"), None, "{case}: the dialog");
        }
    }
}

// ---------------------------------------------------------------------------
// A dialog with nothing in it that takes the focus: what had it keeps it for
// the core, and what the app asks for behind the dialog waits all the same.

/// Fields "a" (focused), "b" and "c", their handles, and notices over them:
/// [`Notices::show`] opens another. "c" is on while `on` is.
struct Notices {
    ui: HeadlessUi,
    handles: [FocusHandle; 3],
    on: Signal<bool>,
    shown: Shown,
}

type Shown = Rc<std::cell::RefCell<Vec<aluminium_core::view::OverlayHandle>>>;

/// A press on "Show" in the content, or on the text of a notice, shows a
/// notice; on "Replace" it does so in the place of the last.
fn show_notice(shown: &Shown, replace: bool) {
    if replace {
        let last = shown.borrow_mut().pop();
        last.expect("a notice").close();
    }
    let notice = || Text::new("Notice").into();
    let notice = show_modal_overlay(OverlayPlacement::Center, notice);
    shown.borrow_mut().push(notice);
}

impl Notices {
    fn new(preset: Preset) -> Self {
        let handles: [FocusHandle; 3] = std::array::from_fn(|_| FocusHandle::new());
        let (on, shown) = (signal(true), Shown::default());
        let (bound, shows) = (handles.clone(), shown.clone());
        let mut ui = self::on(preset, move || {
            let [a, b, c] = &bound;
            let (show, replace) = (shows.clone(), shows.clone());
            let field = |name: &str, handle| TextInput::new().test_id(name).focus_handle(handle);
            Column::new()
                .child(field("a", a))
                .child(field("b", b))
                .child(field("c", c).enabled(move || on.get()))
                .child(Button::new("Show").on_click(move || show_notice(&show, false)))
                .child(Button::new("Replace").on_click(move || show_notice(&replace, true)))
                .into()
        });
        let a = id(&ui, "a");
        ui.focus(a);
        Notices {
            ui,
            handles,
            on,
            shown,
        }
    }

    /// Sent by the driver, whatever is over the button.
    fn show(&mut self) {
        self.ui.click("Show");
        assert_eq!(focused(&self.ui), "a", "a notice takes no focus");
    }

    /// Close the notice at `at`, counted from the lowest.
    fn close(&mut self, at: usize) {
        let notice = self.shown.borrow_mut().remove(at);
        notice.close();
        self.ui.flush();
    }

    fn ask(&mut self, handle: usize) {
        self.handles[handle].focus();
        self.ui.flush();
        assert_eq!(focused(&self.ui), "a", "it waits");
    }
}

/// The last request counts; one for what had the focus is a request too.
#[test]
fn what_is_asked_for_behind_a_notice_has_the_focus_after() {
    for preset in Preset::ALL {
        for (asked, after) in [
            (&[][..], "a"),
            (&[1][..], "b"),
            (&[1, 2][..], "c"),
            (&[1, 0][..], "a"),
        ] {
            let mut on = Notices::new(preset);
            on.show();
            for handle in asked {
                on.ask(*handle);
            }
            on.close(0);
            assert_eq!(focused(&on.ui), after, "{preset} {asked:?}");
            // Once: it is no wish for the next one.
            let a = id(&on.ui, "a");
            on.ui.focus(a);
            on.show();
            on.close(0);
            assert_eq!(focused(&on.ui), "a", "{preset} {asked:?}, again");
        }
    }
}

/// Whichever dialog closes first, and with one shown in place of the first.
#[test]
fn it_waits_for_every_dialog_over_it() {
    for preset in Preset::ALL {
        for order in [[1, 0], [0, 0]] {
            for late in [false, true] {
                let mut on = Notices::new(preset);
                on.show();
                if !late {
                    on.ask(1);
                }
                on.show();
                if late {
                    on.ask(1);
                }
                on.close(order[0]);
                let what = format!("{preset} {order:?} late {late}");
                assert_eq!(focused(&on.ui), "a", "{what}");
                on.close(order[1]);
                assert_eq!(focused(&on.ui), "b", "{what}");
            }
        }
        // Both at once.
        let mut on = Notices::new(preset);
        on.show();
        on.ask(1);
        on.show();
        let all = on.shown.take();
        aluminium_core::batch(|| all.iter().for_each(|notice| notice.close()));
        on.ui.flush();
        assert_eq!(focused(&on.ui), "b", "{preset}: at once");
        // One for another.
        let mut on = Notices::new(preset);
        on.show();
        on.ask(1);
        on.ui.click("Replace");
        assert_eq!(focused(&on.ui), "a", "{preset}: replaced");
        on.close(0);
        assert_eq!(focused(&on.ui), "b", "{preset}: replaced");
    }
}

/// What can no longer take the focus leaves it to what had it.
#[test]
fn what_was_asked_for_and_is_disabled_since_leaves_the_focus() {
    for preset in Preset::ALL {
        let mut on = Notices::new(preset);
        on.show();
        on.ask(2);
        on.on.set(false);
        on.ui.flush();
        on.close(0);
        assert_eq!(focused(&on.ui), "a", "{preset}");
        // What the app focuses as it closes the dialog wins.
        let mut on = Notices::new(preset);
        on.show();
        on.ask(1);
        on.handles[2].focus();
        on.close(0);
        assert_eq!(focused(&on.ui), "c", "{preset}");
    }
}

/// In a window the user has left nothing is asked for: that would bring it
/// to the front.
#[test]
fn a_window_the_user_left_does_not_come_back_for_it() {
    for preset in Preset::ALL {
        let mut on = Notices::new(preset);
        on.show();
        on.ask(1);
        on.ui.blur();
        let notice = on.shown.borrow_mut().remove(0);
        notice.close();
        let batch = on.ui.core().flush();
        let focus = |m: &Mutation| matches!(m, Mutation::Focus { .. });
        assert!(!batch.iter().any(focus), "{preset}: {batch:?}");
        on.ui.apply_mutations(batch);
        assert_eq!(on.ui.focused(), None, "{preset}");
    }
}
