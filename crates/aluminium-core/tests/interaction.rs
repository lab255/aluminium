//! The interaction vocabulary: visibility, focus and keyboard,
//! accessibility, control variants, label text policies and IME
//! composition.

mod common;
use aluminium_core::{Prop, WidgetId};
use common::*;
use std::cell::RefCell;
use std::rc::Rc;

fn props_of(batch: &[Mutation], id: WidgetId) -> Vec<Prop> {
    batch
        .iter()
        .find_map(|m| match m {
            Mutation::Create {
                id: created, props, ..
            } if *created == id => Some(props.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no Create for {id}"))
}

fn set_props(batch: &[Mutation], id: WidgetId) -> Vec<Prop> {
    batch
        .iter()
        .filter_map(|m| match m {
            Mutation::SetProp { id: target, prop } if *target == id => Some(prop.clone()),
            _ => None,
        })
        .collect()
}

fn created_ids(batch: &[Mutation]) -> Vec<WidgetId> {
    batch
        .iter()
        .filter_map(|m| match m {
            Mutation::Create { id, .. } => Some(*id),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Visibility

#[test]
fn hidden_removes_a_widget_from_layout_and_restores_the_same_widget() {
    let hide = signal(false);
    let mut ui = app(move || {
        Column::new()
            .gap(10.0)
            .child(Text::new("top"))
            .child(Button::new("middle").hidden(hide))
            .child(Text::new("bottom"))
            .into()
    });
    let middle = ui.find_by_text("middle").unwrap();
    let bottom = ui.find_by_text("bottom").unwrap();
    let shown_bottom = ui.widget(bottom).frame;
    let shown_middle = ui.widget(middle).frame;
    let widgets = ui.widgets.len();

    hide.set(true);
    ui.flush();
    assert_eq!(ui.widgets.len(), widgets, "hiding destroys nothing");
    assert!(ui.widget(middle).hidden && ui.is_hidden(middle));
    assert_eq!(
        ui.widget(bottom).frame.y,
        ui.widget(ui.find_by_text("top").unwrap()).frame.y
            + ui.widget(ui.find_by_text("top").unwrap()).frame.height
            + 10.0,
        "the hidden button takes no space: bottom moves up under top"
    );
    assert_eq!(
        ui.widget(middle).frame,
        shown_middle,
        "a hidden widget keeps its frame"
    );

    hide.set(false);
    ui.flush();
    assert_eq!(ui.find_by_text("middle"), Some(middle), "same WidgetId");
    assert!(!ui.widget(middle).hidden);
    assert_eq!(ui.widget(bottom).frame, shown_bottom);
}

#[test]
fn hidden_toggles_emit_only_hidden_and_frames() {
    let hide = signal(false);
    let core = UiCore::new(App::new().window(Window::new("t", move || {
        Column::new()
            .child(Button::new("b").hidden(hide))
            .child(Text::new("after"))
            .into()
    })));
    let init = core.init();
    let b = find_button(&init, "b");
    assert!(
        !props_of(&init, b).contains(&Prop::Hidden(false)),
        "a visible widget is created without a Hidden prop"
    );
    hide.set(true);
    let batch = core.flush();
    assert_eq!(set_props(&batch, b), vec![Prop::Hidden(true)]);
    assert!(batch
        .iter()
        .all(|m| matches!(m, Mutation::SetProp { .. } | Mutation::SetFrame { .. })));
    assert!(
        !batch
            .iter()
            .any(|m| matches!(m, Mutation::SetFrame { id, .. } if *id == b)),
        "no frames for a hidden widget"
    );
    hide.set(false);
    let batch = core.flush();
    assert_eq!(set_props(&batch, b), vec![Prop::Hidden(false)]);
}

#[test]
fn a_widget_created_hidden_carries_hidden_in_its_create() {
    let core = UiCore::new(App::new().window(Window::new("t", || {
        Column::new().child(Button::new("b").hidden(true)).into()
    })));
    let init = core.init();
    let b = find_button(&init, "b");
    assert!(props_of(&init, b).contains(&Prop::Hidden(true)));
    assert!(
        init.iter()
            .any(|m| matches!(m, Mutation::SetFrame { id, .. } if *id == b)),
        "every Create still gets a SetFrame"
    );
}

#[test]
fn hiding_a_virtual_container_hides_its_native_widgets() {
    let hide = signal(false);
    let mut ui = app(move || {
        Column::new()
            .child(
                Row::new()
                    .hidden(hide)
                    .child(Text::new("a"))
                    .child(Surface::new().child(Text::new("in surface"))),
            )
            .child(Text::new("after"))
            .into()
    });
    let a = ui.find_by_text("a").unwrap();
    let inner = ui.find_by_text("in surface").unwrap();
    let surface = ui.only(WidgetKind::Surface);
    hide.set(true);
    ui.flush();
    assert!(ui.widget(a).hidden && ui.widget(surface).hidden);
    // The surface hides its own content natively; it gets no prop.
    assert!(!ui.widget(inner).hidden);
    assert!(ui.is_hidden(inner));
    assert_eq!(ui.widget(ui.find_by_text("after").unwrap()).frame.y, 0.0);
    hide.set(false);
    ui.flush();
    assert!(!ui.is_hidden(a) && !ui.is_hidden(inner));
}

#[test]
fn hidden_survives_reconciliation_and_resets_when_dropped() {
    let hide_in_build = signal(true);
    let mut ui = app(move || {
        Dyn::new(move || {
            let b = Button::new("b");
            if hide_in_build.get() {
                b.hidden(true).into()
            } else {
                b.into()
            }
        })
        .into()
    });
    let b = ui.find_by_text("b").unwrap();
    assert!(ui.widget(b).hidden);
    hide_in_build.set(false);
    ui.flush();
    assert_eq!(ui.find_by_text("b"), Some(b), "the button is reused");
    assert!(!ui.widget(b).hidden, "a rebuild without .hidden shows it");
}

// ---------------------------------------------------------------------------
// Focus and keyboard

#[test]
fn autofocus_emits_focus_and_focus_changed_drives_on_focus() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let core = UiCore::new(App::new().window(Window::new("t", {
        let log = log.clone();
        move || {
            let log = log.clone();
            Column::new()
                .child(Button::new("other"))
                .child(
                    TextInput::new()
                        .autofocus()
                        .on_focus(move |f| log.borrow_mut().push(f)),
                )
                .into()
        }
    })));
    let init = core.init();
    let input = created_ids(&init)[1];
    assert_eq!(
        init.last(),
        Some(&Mutation::Focus { id: input }),
        "focus is requested after the input's create and frame"
    );
    core.handle_event(Event::FocusChanged {
        id: input,
        focused: true,
    });
    core.handle_event(Event::FocusChanged {
        id: input,
        focused: false,
    });
    assert_eq!(*log.borrow(), vec![true, false]);
}

#[test]
fn headless_applies_focus_requests_and_reports_changes() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut ui = app({
        let log = log.clone();
        move || {
            let (a, b) = (log.clone(), log.clone());
            Column::new()
                .child(
                    TextInput::new()
                        .a11y_label("first")
                        .autofocus()
                        .on_focus(move |f| a.borrow_mut().push(("first", f))),
                )
                .child(
                    TextInput::new()
                        .a11y_label("second")
                        .on_focus(move |f| b.borrow_mut().push(("second", f))),
                )
                .into()
        }
    });
    let inputs: Vec<WidgetId> = ui.native_children(NativeParent::Window(WindowId(1)));
    assert_eq!(ui.focused(), Some(inputs[0]));
    ui.tab(WindowId(1), true);
    assert_eq!(ui.focused(), Some(inputs[1]));
    assert_eq!(
        *log.borrow(),
        vec![("first", true), ("first", false), ("second", true)]
    );
    assert!(ui.snapshot(inputs[1]).unwrap().focused);
}

#[test]
fn focus_handle_moves_focus_from_a_handler() {
    let field = FocusHandle::new();
    let mut ui = app({
        let field = field.clone();
        move || {
            let target = field.clone();
            Column::new()
                .child(TextInput::new().a11y_label("search").focus_handle(&field))
                .child(Button::new("go").on_click(move || target.focus()))
                .into()
        }
    });
    let input = ui.only(WidgetKind::TextInput);
    assert_eq!(field.widget(), Some(input));
    assert_eq!(ui.focused(), None);
    ui.click("go");
    assert_eq!(ui.focused(), Some(input));
    assert!(field.is_focused());
}

#[test]
fn focus_handle_unbinds_on_unmount_and_waits_while_unbound() {
    let field = FocusHandle::new();
    let mounted = signal(false);
    let mut ui = app({
        let field = field.clone();
        move || {
            let field = field.clone();
            show(
                move || mounted.get(),
                move || TextInput::new().focus_handle(&field).into(),
            )
        }
    });
    assert_eq!(field.widget(), None);
    field.focus(); // waits for the widget
    mounted.set(true);
    ui.flush();
    let input = ui.only(WidgetKind::TextInput);
    assert_eq!(
        ui.focused(),
        Some(input),
        "the pending request is issued on bind"
    );
    mounted.set(false);
    ui.flush();
    assert_eq!(field.widget(), None);
    assert_eq!(ui.focused(), None);
}

/// Every focus callback the app receives must agree with where focus ends
/// up. Astra: the old focus's blur handler disabled the target, and the
/// target still received `on_focus(true)`.
#[test]
fn a_blur_handler_that_disables_the_target_keeps_focus_off_it() {
    let enabled = signal(true);
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut ui = app({
        let log = log.clone();
        move || {
            let log = log.clone();
            Column::new()
                .child(TextInput::new().autofocus().on_focus(move |focused| {
                    if !focused {
                        enabled.set(false);
                    }
                }))
                .child(
                    Button::new("B")
                        .enabled(enabled)
                        .on_focus(move |focused| log.borrow_mut().push(focused)),
                )
                .into()
        }
    });
    let b = ui.find_by_text("B").unwrap();
    ui.focus(b);
    assert!(log.borrow().is_empty(), "B heard {:?}", log.borrow());
    assert_eq!(ui.focused(), None);
    assert!(!ui.widget(b).enabled);
}

/// Astra: the old focus's blur handler focused C, C heard `true`, then the
/// outer move overwrote focus with B and C never heard `false`. The newer
/// request wins and the callbacks are paired.
#[test]
fn a_blur_handler_that_redirects_focus_wins_and_callbacks_stay_paired() {
    let c = FocusHandle::new();
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut ui = app({
        let log = log.clone();
        let c = c.clone();
        move || {
            let (b_log, c_log) = (log.clone(), log.clone());
            let redirect = c.clone();
            Column::new()
                .child(TextInput::new().autofocus().on_focus(move |focused| {
                    if !focused {
                        redirect.focus();
                    }
                }))
                .child(
                    Button::new("B")
                        .on_focus(move |focused| b_log.borrow_mut().push(("B", focused))),
                )
                .child(
                    Button::new("C")
                        .focus_handle(&c)
                        .on_focus(move |focused| c_log.borrow_mut().push(("C", focused))),
                )
                .into()
        }
    });
    ui.focus(ui.find_by_text("B").unwrap());
    assert_eq!(ui.focused(), ui.find_by_text("C"));
    assert_eq!(*log.borrow(), vec![("C", true)]);
    assert!(c.is_focused());
}

#[test]
fn focus_requests_for_hidden_or_disabled_widgets_are_ignored() {
    let mut ui = app(|| {
        Column::new()
            .child(Button::new("hidden").hidden(true).autofocus())
            .child(Button::new("disabled").enabled(false).autofocus())
            .into()
    });
    assert_eq!(ui.focused(), None);
    ui.tab(WindowId(1), true);
    assert_eq!(ui.focused(), None, "nothing focusable");
}

#[test]
fn hiding_the_focused_widget_moves_focus_away() {
    let hide = signal(false);
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut ui = app({
        let log = log.clone();
        move || {
            let log = log.clone();
            Button::new("b")
                .hidden(hide)
                .autofocus()
                .on_focus(move |f| log.borrow_mut().push(f))
                .into()
        }
    });
    assert!(ui.focused().is_some());
    hide.set(true);
    ui.flush();
    assert_eq!(ui.focused(), None);
    assert_eq!(*log.borrow(), vec![true, false]);
}

#[test]
fn tab_follows_document_order_after_a_keyed_reorder() {
    let rows = signal(vec!["a", "b", "c"]);
    let mut ui = app(move || list_keyed(move || rows.get(), |s| *s, |_, s| Button::new(*s).into()));
    rows.set(vec!["c", "a", "b"]);
    ui.flush();
    let mut visited = Vec::new();
    for _ in 0..3 {
        ui.tab(WindowId(1), true);
        visited.push(ui.widget(ui.focused().unwrap()).text.clone());
    }
    assert_eq!(visited, vec!["c", "a", "b"]);
}

#[test]
fn key_down_reaches_a_focusable_surface() {
    let keys = Rc::new(RefCell::new(Vec::new()));
    let mut ui = app({
        let keys = keys.clone();
        move || {
            let keys = keys.clone();
            Surface::new()
                .a11y_role(AccessibilityRole::Button)
                .a11y_label("custom")
                .on_key_down(move |key, mods| keys.borrow_mut().push((key, mods)))
                .into()
        }
    });
    let surface = ui.only(WidgetKind::Surface);
    assert!(ui.widget(surface).focusable);
    ui.tab(WindowId(1), true);
    assert_eq!(ui.focused(), Some(surface));
    ui.key_down(surface, Key::Space, Modifiers::NONE);
    ui.key_down(
        surface,
        Key::Character('k'),
        Modifiers::SHIFT | Modifiers::ALT,
    );
    assert_eq!(
        *keys.borrow(),
        vec![
            (Key::Space, Modifiers::NONE),
            (Key::Character('k'), Modifiers::SHIFT | Modifiers::ALT)
        ]
    );
}

#[test]
fn return_and_escape_activate_default_and_cancel_buttons() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut ui = app({
        let log = log.clone();
        move || {
            let (ok, cancel, save) = (log.clone(), log.clone(), log.clone());
            Column::new()
                .child(TextArea::new().a11y_label("notes"))
                .child(
                    Button::new("OK")
                        .role(ButtonRole::Default)
                        .on_click(move || ok.borrow_mut().push("ok")),
                )
                .child(
                    Button::new("Cancel")
                        .role(ButtonRole::Cancel)
                        .on_click(move || cancel.borrow_mut().push("cancel")),
                )
                .child(
                    Button::new("Save")
                        .shortcut(Shortcut::primary('s'))
                        .on_click(move || save.borrow_mut().push("save")),
                )
                .into()
        }
    });
    let w = WindowId(1);
    ui.press_key(w, Key::Enter, Modifiers::NONE);
    ui.press_key(w, Key::Escape, Modifiers::NONE);
    ui.press_key(w, Key::Character('s'), Modifiers::PRIMARY);
    assert_eq!(ui.press_key(w, Key::Character('s'), Modifiers::NONE), None);
    // A focused text area consumes Return.
    let notes = ui.only(WidgetKind::TextArea);
    ui.focus(notes);
    assert_eq!(ui.press_key(w, Key::Enter, Modifiers::NONE), None);
    assert_eq!(*log.borrow(), vec!["ok", "cancel", "save"]);
}

/// Return with Control or Command in a focused text area is a shortcut
/// first, on a drawn button (a surface) too; with nothing to press it stays
/// the text area's, as Return, Shift-Return and Option-Return always do.
#[test]
fn a_text_area_leaves_control_return_to_an_enabled_visible_shortcut() {
    let (enabled, hidden, sent) = (signal(true), signal(false), signal(0));
    let mut ui = app(move || {
        Column::new()
            .child(TextArea::new())
            .child(
                Button::new("Send")
                    .control_style(ControlStyle::Themed)
                    .shortcut(Shortcut::new(Key::Enter, Modifiers::PRIMARY))
                    .enabled(enabled)
                    .hidden(hidden)
                    .test_id("send")
                    .on_click(move || sent.update(|n| *n += 1)),
            )
            .into()
    });
    let w = WindowId(1);
    let send = ui.find_by_test_id("send").unwrap();
    assert_eq!(ui.widget(send).kind, WidgetKind::Surface);
    ui.focus(ui.only(WidgetKind::TextArea));
    for own in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::ALT] {
        assert_eq!(ui.press_key(w, Key::Enter, own), None, "{own:?}");
    }
    let press = |ui: &mut HeadlessUi| ui.press_key(w, Key::Enter, Modifiers::PRIMARY);
    assert_eq!(press(&mut ui), Some(send));
    enabled.set(false);
    ui.flush();
    assert_eq!(press(&mut ui), None, "disabled");
    enabled.set(true);
    hidden.set(true);
    ui.flush();
    assert_eq!(press(&mut ui), None, "hidden");
    assert_eq!(sent.get(), 1);
}

/// Control-Shift-U starts GTK's Unicode entry: on Linux a focused text
/// control has it before a shortcut, elsewhere it is the shortcut's.
#[test]
fn control_shift_u_is_a_text_controls_on_linux() {
    for (platform, in_text) in [
        (Platform::Linux, false),
        (Platform::Windows, true),
        (Platform::MacOS, true),
    ] {
        let keys = Modifiers::PRIMARY | Modifiers::SHIFT;
        let core = UiCore::new(App::new().window(Window::new("t", move || {
            Column::new()
                .child(TextInput::new())
                .child(Button::new("Go").shortcut(Shortcut::new(Key::Character('u'), keys)))
                .into()
        })));
        core.set_keyboard_platform(platform);
        let mut ui = HeadlessUi::from_core(core, aluminium_core::headless::headless_capabilities());
        let batch = ui.core().init();
        ui.apply_mutations(batch);
        let go = ui.find_by_text("Go").unwrap();
        ui.focus(ui.only(WidgetKind::TextInput));
        let pressed = ui.press_key(WindowId(1), Key::Character('u'), keys);
        assert_eq!(pressed, in_text.then_some(go), "{platform:?}");
        ui.focus(go);
        let pressed = ui.press_key(WindowId(1), Key::Character('u'), keys);
        assert_eq!(pressed, Some(go), "{platform:?}, no text control");
    }
}

fn send_form(log: &Rc<RefCell<Vec<&'static str>>>) -> impl Fn() -> View + 'static {
    let log = log.clone();
    move || {
        let (submitted, sent, cancelled, saved) =
            (log.clone(), log.clone(), log.clone(), log.clone());
        Column::new()
            .child(
                TextInput::new()
                    .autofocus()
                    .on_submit(move || submitted.borrow_mut().push("submit")),
            )
            .child(
                Button::new("Send")
                    .role(ButtonRole::Default)
                    .on_click(move || sent.borrow_mut().push("send")),
            )
            .child(
                Button::new("Cancel")
                    .role(ButtonRole::Cancel)
                    .on_click(move || cancelled.borrow_mut().push("cancel")),
            )
            .child(
                Button::new("Save")
                    .shortcut(Shortcut::new(Key::Character('s'), Modifiers::NONE))
                    .on_click(move || saved.borrow_mut().push("save")),
            )
            .into()
    }
}

/// Astra: the contract promised `Submitted` *and* the default button for
/// Return in a text input, but the reference only clicked the button.
#[test]
fn return_in_a_text_input_submits_then_activates_the_default_button() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut ui = app(send_form(&log));
    let send = ui.find_by_text("Send");
    assert_eq!(ui.press_key(WindowId(1), Key::Enter, Modifiers::NONE), send);
    assert_eq!(*log.borrow(), vec!["submit", "send"]);
}

/// Astra: with marked text, Return activated the default button. The input
/// method consumes every key while composing (Return accepts a candidate,
/// Escape cancels the conversion).
#[test]
fn keys_belong_to_the_input_method_while_composing() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut ui = app(send_form(&log));
    let w = WindowId(1);
    let input = ui.only(WidgetKind::TextInput);
    ui.compose_text(input, "ni");
    for key in [Key::Enter, Key::Escape, Key::Character('s')] {
        assert_eq!(ui.press_key(w, key, Modifiers::NONE), None, "{key:?}");
    }
    assert!(log.borrow().is_empty(), "{:?}", log.borrow());
    ui.commit_text(input, "に");
    ui.press_key(w, Key::Enter, Modifiers::NONE);
    ui.press_key(w, Key::Escape, Modifiers::NONE);
    assert_eq!(*log.borrow(), vec!["submit", "send", "cancel"]);
}

#[test]
fn a_focused_text_field_consumes_typing_and_editing_shortcuts() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut ui = app(send_form(&log));
    let w = WindowId(1);
    // A plain-letter equivalent is typing while a text field has focus...
    assert_eq!(ui.press_key(w, Key::Character('s'), Modifiers::NONE), None);
    assert_eq!(ui.press_key(w, Key::Character('s'), Modifiers::SHIFT), None);
    assert_eq!(ui.press_key(w, Key::Space, Modifiers::NONE), None);
    assert_eq!(
        ui.press_key(w, Key::Character('c'), Modifiers::PRIMARY),
        None
    );
    assert!(log.borrow().is_empty());
    // ...and a shortcut once nothing that types has focus.
    ui.blur();
    assert_eq!(
        ui.press_key(w, Key::Character('s'), Modifiers::NONE),
        ui.find_by_text("Save")
    );
    assert_eq!(*log.borrow(), vec!["save"]);
}

/// Astra: Command-Left (caret to line start) in a focused text field
/// activated a window shortcut. Caret movement and deletion keys belong to
/// the text field with any modifiers.
#[test]
fn caret_navigation_keys_belong_to_a_focused_text_field() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut ui = app({
        let log = log.clone();
        move || {
            let mut column = Column::new().child(TextInput::new().autofocus());
            for (i, (key, modifiers)) in navigation_chords().into_iter().enumerate() {
                let log = log.clone();
                column = column.child(
                    Button::new(format!("action {i}"))
                        .shortcut(Shortcut::new(key, modifiers))
                        .on_click(move || log.borrow_mut().push(i)),
                );
            }
            column.into()
        }
    });
    let w = WindowId(1);
    for (key, modifiers) in navigation_chords() {
        assert_eq!(
            ui.press_key(w, key, modifiers),
            None,
            "{key:?} {modifiers:?}"
        );
    }
    assert!(log.borrow().is_empty(), "{:?}", log.borrow());
    // The same chords are shortcuts once no text field has focus.
    ui.blur();
    assert_eq!(
        ui.press_key(w, Key::ArrowLeft, Modifiers::PRIMARY),
        ui.find_by_text("action 0")
    );
}

fn navigation_chords() -> Vec<(Key, Modifiers)> {
    vec![
        (Key::ArrowLeft, Modifiers::PRIMARY),
        (Key::ArrowRight, Modifiers::PRIMARY | Modifiers::SHIFT),
        (Key::ArrowLeft, Modifiers::ALT),
        (Key::ArrowUp, Modifiers::PRIMARY),
        (Key::ArrowRight, Modifiers::CONTROL),
        (Key::Home, Modifiers::CONTROL),
        (Key::End, Modifiers::PRIMARY | Modifiers::SHIFT),
        (Key::Backspace, Modifiers::ALT),
        (Key::Backspace, Modifiers::PRIMARY),
        (Key::Delete, Modifiers::CONTROL),
    ]
}

/// Astra: a focusable clickable surface is announced as a button but the
/// keyboard could not activate it.
#[test]
fn space_activates_a_focused_clickable_surface_button_or_checkbox() {
    let clicks = signal(0);
    let keys = Rc::new(RefCell::new(Vec::new()));
    let mut ui = app({
        let keys = keys.clone();
        move || {
            let keys = keys.clone();
            Column::new()
                .child(
                    Surface::new()
                        .focusable(true)
                        .autofocus()
                        .on_key_down(move |key, _| keys.borrow_mut().push(key))
                        .on_click(move || clicks.update(|n| *n += 1)),
                )
                .child(Button::new("B").on_click(move || clicks.update(|n| *n += 10)))
                .child(Checkbox::new("C"))
                .into()
        }
    });
    let w = WindowId(1);
    let surface = ui.only(WidgetKind::Surface);
    assert_eq!(ui.focused(), Some(surface));
    assert_eq!(ui.widget(surface).role(), AccessibilityRole::Button);
    assert_eq!(ui.press_key(w, Key::Space, Modifiers::NONE), Some(surface));
    assert_eq!(clicks.get(), 1);
    assert_eq!(
        *keys.borrow(),
        vec![Key::Space],
        "the surface hears the key too"
    );
    // Other keys only reach the surface's key handler.
    assert_eq!(ui.press_key(w, Key::Enter, Modifiers::NONE), None);
    assert_eq!(clicks.get(), 1);

    let b = ui.find_by_text("B").unwrap();
    ui.focus(b);
    assert_eq!(ui.key_down(b, Key::Space, Modifiers::NONE), Some(b));
    assert_eq!(clicks.get(), 11);

    let c = ui.find_by_text("C").unwrap();
    ui.focus(c);
    assert_eq!(ui.press_key(w, Key::Space, Modifiers::NONE), Some(c));
    assert!(ui.widget(c).checked);
}

/// A clickable surface is announced as a button, so Tab must reach it by
/// default (Astra: a plain `.on_click` surface could not be focused). The
/// app can opt out with `.focusable(false)`, wherever it sits in the chain.
#[test]
fn a_clickable_surface_is_focusable_by_default_unless_opted_out() {
    let clicks = signal(0);
    let mut ui = app(move || {
        Column::new()
            .child(
                Surface::new()
                    .a11y_label("Edit")
                    .on_click(move || clicks.update(|n| *n += 1)),
            )
            .child(
                Surface::new()
                    .focusable(false)
                    .on_click(|| {})
                    .a11y_label("Before"),
            )
            .child(
                Surface::new()
                    .on_click(|| {})
                    .focusable(false)
                    .a11y_label("After"),
            )
            .into()
    });
    let w = WindowId(1);
    let surfaces = ui.native_children(NativeParent::Window(w));
    assert_eq!(surfaces.len(), 3);
    assert!(ui.widget(surfaces[0]).focusable);
    assert!(!ui.widget(surfaces[1]).focusable);
    assert!(!ui.widget(surfaces[2]).focusable);
    ui.tab(w, true);
    assert_eq!(ui.focused(), Some(surfaces[0]));
    assert_eq!(
        ui.press_key(w, Key::Space, Modifiers::NONE),
        Some(surfaces[0])
    );
    assert_eq!(clicks.get(), 1);
    // The opted-out surfaces are skipped: Tab wraps back to the first.
    ui.tab(w, true);
    assert_eq!(ui.focused(), Some(surfaces[0]));
}

/// Astra: a surface whose Space handler hides it still received `Clicked`.
/// Activation re-checks that the surface still has focus and can take it.
#[test]
fn a_surface_that_hides_itself_on_space_is_not_clicked() {
    let hidden = signal(false);
    let clicks = signal(0);
    let mut ui = app(move || {
        Surface::new()
            .hidden(hidden)
            .autofocus()
            .on_key_down(move |key, _| {
                if key == Key::Space {
                    hidden.set(true);
                }
            })
            .on_click(move || clicks.update(|n| *n += 1))
            .into()
    });
    let id = ui.only(WidgetKind::Surface);
    assert_eq!(ui.key_down(id, Key::Space, Modifiers::NONE), None);
    assert!(ui.is_hidden(id));
    assert_eq!(ui.focused(), None);
    assert_eq!(clicks.get(), 0);
}

/// Astra: focus in window A suppressed Return for window B's default button.
#[test]
fn focus_in_another_window_does_not_affect_key_dispatch() {
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("A", || TextArea::new().autofocus().into()))
            .window(Window::new("B", || {
                Button::new("OK").role(ButtonRole::Default).into()
            })),
    );
    assert_eq!(ui.focused(), Some(ui.only(WidgetKind::TextArea)));
    assert_eq!(
        ui.press_key(WindowId(2), Key::Enter, Modifiers::NONE),
        ui.find_by_text("OK")
    );
    assert_eq!(ui.press_key(WindowId(1), Key::Enter, Modifiers::NONE), None);
}

#[test]
fn button_variants_reach_the_backend() {
    let core = UiCore::new(App::new().window(Window::new("t", || {
        Button::new("b")
            .role(ButtonRole::Destructive)
            .button_style(ButtonStyle::Prominent)
            .control_size(ControlSize::Large)
            .shortcut(Shortcut::new(Key::Delete, Modifiers::PRIMARY))
            .tooltip("Deletes everything")
            .into()
    })));
    // A backend with macOS' keyboard (as the headless ones): the host's
    // primary arrives as ⌘ on every host. A bare core keeps the host's.
    core.set_keyboard_platform(Platform::MacOS);
    let init = core.init();
    let props = props_of(&init, find_button(&init, "b"));
    for expected in [
        Prop::ButtonRole(ButtonRole::Destructive),
        Prop::ButtonStyle(ButtonStyle::Prominent),
        Prop::ControlSize(ControlSize::Large),
        Prop::KeyEquivalent(Shortcut::new(
            Key::Delete,
            Modifiers::primary_for(Platform::MacOS),
        )),
        Prop::Tooltip("Deletes everything".into()),
    ] {
        assert!(
            props.contains(&expected),
            "{expected:?} missing from {props:?}"
        );
    }
}

#[test]
fn primary_modifier_is_command_on_apple_and_control_elsewhere() {
    let expected = if cfg!(any(target_os = "macos", target_os = "ios")) {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    };
    assert_eq!(Modifiers::PRIMARY, expected);
    assert_eq!(Shortcut::primary('c').modifiers, expected);
    let both = Modifiers::SHIFT | Modifiers::CONTROL;
    assert!(both.contains(Modifiers::SHIFT) && !both.contains(Modifiers::ALT));
    assert_eq!(Modifiers::from_bits(both.bits()), both);
}

// ---------------------------------------------------------------------------
// Accessibility

#[test]
fn accessibility_props_reach_the_backend_and_the_tree_dump() {
    let label = signal("Volume".to_string());
    let mut ui = app(move || {
        Column::new()
            .child(
                Slider::new(0.0, 10.0)
                    .a11y_label(move || label.get())
                    .a11y_help("Adjusts the volume")
                    .test_id("volume"),
            )
            .child(
                Image::symbol("star")
                    .a11y_role(AccessibilityRole::Button)
                    .a11y_label("Favorite"),
            )
            .child(Text::new("decoration").a11y_hidden(true))
            .child(
                Surface::new()
                    .on_click(|| {})
                    .a11y_label("Card")
                    .child(Text::new("inside")),
            )
            .into()
    });
    let slider = ui.find_by_test_id("volume").unwrap();
    assert_eq!(ui.widget(slider).a11y_label.as_deref(), Some("Volume"));
    assert_eq!(
        ui.a11y_tree(),
        "window \"Test\"\n\
         \x20 slider \"Volume\" id=\"volume\" value=0 help=\"Adjusts the volume\"\n\
         \x20 button \"Favorite\"\n\
         \x20 button \"Card\" focusable\n\
         \x20   text \"inside\"\n"
    );
    label.set("Loudness".into());
    ui.flush();
    assert!(ui.a11y_tree().contains("slider \"Loudness\""));
    assert_eq!(ui.unlabeled_interactive(), Vec::new());
    let snap = ui.snapshot(slider).unwrap();
    assert_eq!(snap.a11y_role.as_deref(), Some("slider"));
    assert_eq!(snap.a11y_label.as_deref(), Some("Loudness"));
}

#[test]
fn unlabeled_interactive_widgets_are_reported() {
    let ui = app(|| {
        Column::new()
            .child(Button::new("named"))
            .child(TextInput::new().placeholder("placeholder is not a name"))
            .child(Switch::new().hidden(true))
            .child(Surface::new().on_click(|| {}))
            .into()
    });
    let input = ui.only(WidgetKind::TextInput);
    let surface = ui.only(WidgetKind::Surface);
    // The hidden switch is not in the accessibility tree.
    assert_eq!(ui.unlabeled_interactive(), vec![input, surface]);
}

#[test]
fn implicit_roles_cover_every_widget_kind() {
    use aluminium_core::AccessibilityRole as R;
    let cases = [
        (WidgetKind::Label, R::Text),
        (WidgetKind::Button, R::Button),
        (WidgetKind::TextInput, R::TextField),
        (WidgetKind::SecureInput, R::SecureTextField),
        (WidgetKind::TextArea, R::TextArea),
        (WidgetKind::Checkbox, R::Checkbox),
        (WidgetKind::Switch, R::Switch),
        (WidgetKind::Slider, R::Slider),
        (WidgetKind::Select, R::PopUpButton),
        (WidgetKind::RadioGroup, R::RadioGroup),
        (WidgetKind::NumberInput, R::SpinButton),
        (WidgetKind::ProgressBar, R::ProgressIndicator),
        (WidgetKind::Image, R::Image),
        (WidgetKind::Scroll, R::ScrollArea),
        (WidgetKind::Divider, R::Separator),
        (WidgetKind::Surface, R::Group),
    ];
    for (kind, role) in cases {
        assert_eq!(kind.accessibility_role(), role, "{kind:?}");
    }
}

// ---------------------------------------------------------------------------
// Label text policies

#[test]
fn line_limit_caps_the_measured_height_of_a_wrapping_label() {
    const LONG: &str = "one two three four five six seven eight nine ten eleven twelve";
    let ui = app(|| {
        Column::new()
            .width(80.0)
            .child(Text::new(LONG).wrap())
            .child(Text::new(LONG).wrap().line_limit(2).selectable(true))
            .into()
    });
    let ids = ui.native_children(NativeParent::Window(WindowId(1)));
    let line = (13.0f32 * 1.4).ceil();
    assert!(ui.widget(ids[0]).frame.height > 2.0 * line);
    assert_eq!(ui.widget(ids[1]).frame.height, 2.0 * line);
    assert_eq!(ui.widget(ids[1]).line_limit, 2);
    assert!(ui.widget(ids[1]).selectable);
}

#[test]
fn a_truncating_label_can_shrink_below_its_text_width() {
    const TITLE: &str = "A rather long document title that cannot fit";
    let make = |truncation: Truncation| {
        move || {
            Row::new()
                .width(200.0)
                .child(Text::new(TITLE).truncation(truncation))
                .child(Button::new("Share"))
                .into()
        }
    };
    let clipped = app(make(Truncation::None));
    let truncated = app(make(Truncation::Middle));
    let natural = clipped
        .widget(clipped.find_by_text(TITLE).unwrap())
        .frame
        .width;
    let label = truncated.find_by_text(TITLE).unwrap();
    let button = truncated.find_by_text("Share").unwrap();
    assert!(natural > 200.0, "the untruncated label overflows its row");
    let frame = truncated.widget(label).frame;
    assert!(frame.width < natural);
    assert_eq!(
        frame.x + frame.width,
        truncated.widget(button).frame.x,
        "the label gives up exactly the button's space"
    );
    assert_eq!(truncated.widget(label).truncation, Truncation::Middle);
}

// ---------------------------------------------------------------------------
// IME composition

/// A controlled input that upper-cases what the user types, plus a log of
/// what its handler saw.
/// Events race disposal: a backend may deliver focus, text or key events
/// for a widget whose `Destroy` it has not processed yet. Each must be
/// ignored without panicking (Astra: `FocusChanged` and `TextEdited` for a
/// destroyed id hit `RefCell already mutably borrowed`).
#[test]
fn events_for_a_destroyed_widget_are_ignored() {
    let present = signal(true);
    let core = UiCore::new(App::new().window(Window::new("t", move || {
        show(
            move || present.get(),
            || TextInput::new().autofocus().into(),
        )
    })));
    let id = created_ids(&core.init())[0];
    present.set(false);
    assert!(core
        .flush()
        .iter()
        .any(|m| matches!(m, Mutation::Destroy { id: gone } if *gone == id)));
    let stale = [
        Event::FocusChanged { id, focused: false },
        Event::FocusChanged { id, focused: true },
        Event::TextEdited(aluminium_core::TextEdit::new(id, "committed")),
        Event::TextEdited(aluminium_core::TextEdit::new(id, "k").composing(true)),
        Event::TextChanged {
            id,
            text: "late".into(),
        },
        Event::KeyDown {
            id,
            key: Key::Enter,
            modifiers: Modifiers::NONE,
        },
        Event::Submitted { id },
        Event::Clicked { id },
        Event::HoverChanged { id, hovered: true },
        Event::Toggled { id, value: true },
        Event::ValueChanged { id, value: 1.0 },
        Event::SelectionChanged { id, index: 0 },
    ];
    for event in stale {
        let label = format!("{event:?}");
        assert_eq!(core.handle_event(event), Vec::new(), "{label}");
    }
}

fn upper_casing_input() -> (HeadlessUi, WidgetId, Rc<RefCell<Vec<String>>>) {
    let value = signal(String::new());
    let seen = Rc::new(RefCell::new(Vec::new()));
    let ui = app({
        let seen = seen.clone();
        move || {
            let seen = seen.clone();
            TextInput::new()
                .text(move || value.get())
                .on_input(move |text| {
                    seen.borrow_mut().push(text.clone());
                    value.set(text.to_uppercase());
                })
                .into()
        }
    });
    let input = ui.only(WidgetKind::TextInput);
    (ui, input, seen)
}

#[test]
fn programmatic_text_waits_for_composition_to_end() {
    let (mut ui, input, seen) = upper_casing_input();
    ui.compose_text(input, "ni");
    assert_eq!(*seen.borrow(), vec!["ni"], "handlers see provisional text");
    assert_eq!(ui.widget(input).text, "ni", "the marked text is untouched");
    ui.compose_text(input, "nih");
    assert_eq!(ui.widget(input).text, "nih");
    // The commit's handler wants "NIH" again: the signal did not change,
    // so only the held write can deliver it.
    ui.commit_text(input, "nih");
    assert_eq!(*seen.borrow(), vec!["ni", "nih", "nih"]);
    assert_eq!(ui.widget(input).text, "NIH");
}

#[test]
fn a_write_during_the_commit_supersedes_the_held_one() {
    let (mut ui, input, seen) = upper_casing_input();
    ui.compose_text(input, "ni");
    ui.compose_text(input, "nih");
    ui.commit_text(input, "日");
    assert_eq!(*seen.borrow(), vec!["ni", "nih", "日"]);
    assert_eq!(
        ui.widget(input).text,
        "日",
        "the stale held \"NIH\" is dropped"
    );
    // An ordinary edit afterwards is controlled again at once.
    ui.type_text(input, "abc");
    assert_eq!(ui.widget(input).text, "ABC");
}

#[test]
fn the_core_holds_text_while_composing() {
    let value = signal(String::new());
    let core = UiCore::new(App::new().window(Window::new("t", move || {
        TextInput::new().text(move || value.get()).into()
    })));
    let init = core.init();
    let input = created_ids(&init)[0];
    core.handle_event(Event::TextEdited(
        aluminium_core::TextEdit::new(input, "k").composing(true),
    ));
    value.set("from a timer".into());
    assert!(
        core.flush().is_empty(),
        "no Text is sent while the input is composing"
    );
    // The user's commit beats the held write, which is dropped.
    let batch = core.handle_event(Event::TextEdited(aluminium_core::TextEdit::new(
        input, "か",
    )));
    assert_eq!(set_props(&batch, input), vec![]);
}

/// A one-way input whose text a timer sets.
fn timer_driven_input() -> (HeadlessUi, WidgetId, Signal<String>) {
    let value = signal("original".to_string());
    let ui = app(move || TextInput::new().text(move || value.get()).into());
    let input = ui.only(WidgetKind::TextInput);
    (ui, input, value)
}

/// Astra's reproduction: the timer's write reaches the backend before the
/// core learns that the input method already has marked text. Only the
/// backend can hold it; when the composition commits, the backend discards
/// it and says so, and the user's commit beats it. This also pins the
/// headless marked-text guard: without it the write lands on the marked
/// text mid-composition.
#[test]
fn a_write_only_the_backend_held_loses_to_the_commit() {
    let (mut ui, input, value) = timer_driven_input();
    value.set("from a timer".into());
    // The input method was already composing when the write arrived.
    ui.compose_text(input, "k");
    assert_eq!(ui.widget(input).text, "k", "marked text is never replaced");
    assert_eq!(
        ui.widget(input).deferred_text.as_deref(),
        Some("from a timer")
    );
    ui.commit_text(input, "か");
    assert_eq!(ui.widget(input).deferred_text, None);
    assert_eq!(ui.widget(input).text, "か");
}

#[test]
fn a_write_held_by_either_side_is_resent_when_the_composition_is_cancelled() {
    // Held by the core: it knew about the composition.
    let (mut ui, input, value) = timer_driven_input();
    ui.compose_text(input, "k");
    value.set("from a timer".into());
    ui.flush();
    assert_eq!(ui.widget(input).text, "k");
    ui.cancel_composition(input);
    assert_eq!(ui.widget(input).text, "from a timer");

    // Held only by the backend.
    let (mut ui, input, value) = timer_driven_input();
    value.set("from a timer".into());
    ui.compose_text(input, "k");
    ui.cancel_composition(input);
    assert_eq!(ui.widget(input).text, "from a timer");
}

#[test]
fn the_core_lets_a_commit_that_discarded_text_stand() {
    let wanted = signal("initial".to_owned());
    let core = UiCore::new(App::new().window(Window::new("t", move || {
        TextInput::new().text(move || wanted.get()).into()
    })));
    let input = created_ids(&core.init())[0];
    wanted.set("from a timer".into());
    assert_eq!(
        set_props(&core.flush(), input),
        vec![Prop::Text("from a timer".into())]
    );
    // The backend had marked text, so it holds that write.
    core.handle_event(Event::TextEdited(
        aluminium_core::TextEdit::new(input, "k").composing(true),
    ));
    let reply = core.handle_event(Event::TextEdited(
        aluminium_core::TextEdit::new(input, "か").discarded_text(true),
    ));
    // The user's commit beats the discarded write.
    assert_eq!(set_props(&reply, input), vec![]);
}

/// The other reading of the same core-side sequence: the backend applied
/// the write, and the user then composed on top of it. Nothing was
/// discarded, so the committed text stands, exactly as after typing.
#[test]
fn composing_on_top_of_an_applied_write_keeps_the_committed_text() {
    let (mut ui, input, value) = timer_driven_input();
    value.set("from a timer".into());
    ui.flush();
    assert_eq!(ui.widget(input).text, "from a timer");
    ui.compose_text(input, "from a timerk");
    ui.commit_text(input, "from a timerか");
    assert_eq!(ui.widget(input).text, "from a timerか");
}

/// A two-way binding takes the commit into the model, so a write the
/// backend discarded is stale and must not come back.
#[test]
fn a_bound_input_keeps_the_commit_over_a_discarded_write() {
    let value = signal("original".to_string());
    let mut ui = app(move || TextInput::new().bind(value).into());
    let input = ui.only(WidgetKind::TextInput);
    value.set("from a timer".into());
    ui.compose_text(input, "k");
    ui.commit_text(input, "か");
    assert_eq!(value.get_untracked(), "か");
    assert_eq!(ui.widget(input).text, "か");
}

#[test]
fn legacy_text_changed_is_a_committed_edit() {
    let value = signal(String::new());
    let core = UiCore::new(App::new().window(Window::new("t", move || {
        TextInput::new().bind(value).into()
    })));
    let init = core.init();
    let input = created_ids(&init)[0];
    core.handle_event(Event::TextChanged {
        id: input,
        text: "abc".into(),
    });
    assert_eq!(value.get_untracked(), "abc");
    core.handle_event(Event::TextEdited(
        aluminium_core::TextEdit::new(input, "abcd").composing(true),
    ));
    assert_eq!(value.get_untracked(), "abcd");
}

// ---------------------------------------------------------------------------
// API consistency

#[test]
fn enabled_takes_a_static_value_a_closure_or_a_signal() {
    let on = signal(true);
    let core = UiCore::new(App::new().window(Window::new("t", move || {
        Column::new()
            .child(Button::new("static").enabled(false))
            .child(Button::new("closure").enabled(move || !on.get()))
            .child(Button::new("signal").enabled(on))
            .into()
    })));
    let init = core.init();
    assert!(props_of(&init, find_button(&init, "static")).contains(&Prop::Enabled(false)));
    assert!(props_of(&init, find_button(&init, "closure")).contains(&Prop::Enabled(false)));
    let signal_button = find_button(&init, "signal");
    assert!(props_of(&init, signal_button).contains(&Prop::Enabled(true)));
    on.set(false);
    let batch = core.flush();
    assert_eq!(set_props(&batch, signal_button), vec![Prop::Enabled(false)]);
}

/// The builder override rule: the last call for a prop wins, whether each
/// call is static or reactive (Astra: `.enabled(permitted).enabled(false)`
/// mounted enabled).
#[test]
fn the_last_builder_call_wins_whether_static_or_reactive() {
    let permitted = signal(true);
    let other = signal(false);
    let mut ui = app(move || {
        Column::new()
            // reactive, then static
            .child(Button::new("rs").enabled(permitted).enabled(false))
            // static, then reactive
            .child(Button::new("sr").enabled(false).enabled(permitted))
            // reactive, then reactive
            .child(Button::new("rr").enabled(other).enabled(permitted))
            // static, then static
            .child(Button::new("ss").enabled(false).enabled(true))
            .into()
    });
    let enabled = |ui: &HeadlessUi, label| ui.widget(ui.find_by_text(label).unwrap()).enabled;
    assert!(!enabled(&ui, "rs"));
    assert!(enabled(&ui, "sr"));
    assert!(enabled(&ui, "rr"));
    assert!(enabled(&ui, "ss"));
    // The overridden bindings stay overridden when their signals change.
    permitted.set(false);
    other.set(true);
    ui.flush();
    assert!(!enabled(&ui, "rs"));
    assert!(!enabled(&ui, "sr"));
    assert!(!enabled(&ui, "rr"));
    permitted.set(true);
    ui.flush();
    assert!(!enabled(&ui, "rs"), "the static override is final");
}

/// Astra: a rebuild of an unchanged `.enabled(true).enabled(false)` sent
/// both values again. An element holds one source per prop, so an
/// unchanged rebuild patches nothing.
#[test]
fn an_unchanged_rebuild_after_overridden_setters_emits_nothing() {
    let tick = signal(0);
    let core = UiCore::new(App::new().window(Window::new("t", move || {
        Dyn::new(move || {
            tick.get();
            Button::new("Save")
                .enabled(true)
                .enabled(false)
                .font_size(12.0)
                .font_size(14.0)
                .into()
        })
        .into()
    })));
    let init = core.init();
    let save = find_button(&init, "Save");
    let props = props_of(&init, save);
    assert_eq!(
        props
            .iter()
            .filter(|p| matches!(p, Prop::Enabled(_)))
            .count(),
        1,
        "{props:?}"
    );
    assert!(props.contains(&Prop::Enabled(false)) && props.contains(&Prop::FontSize(14.0)));
    tick.set(1);
    assert_eq!(core.flush(), Vec::new());
}

/// An overridden reactive prop is dropped before mount: its closure never
/// runs, so it cannot track signals or flash its value.
#[test]
fn an_overridden_reactive_prop_never_runs() {
    let runs = Rc::new(std::cell::Cell::new(0));
    let ui = app({
        let runs = runs.clone();
        move || {
            let runs = runs.clone();
            Text::dynamic(move || {
                runs.set(runs.get() + 1);
                "first".to_string()
            })
            .dynamic_font_size(|| 20.0)
            .font_size(12.0)
            .a11y_label("old")
            .a11y_label(|| "new".to_string())
            .into()
        }
    });
    let label = ui.only(WidgetKind::Label);
    assert_eq!(runs.get(), 1, "the text closure is not overridden");
    assert_eq!(ui.widget(label).font_size, Some(12.0));
    assert_eq!(ui.widget(label).a11y_label.as_deref(), Some("new"));

    let runs = Rc::new(std::cell::Cell::new(0));
    let ui = app({
        let runs = runs.clone();
        move || {
            let runs = runs.clone();
            TextInput::new()
                .text(move || {
                    runs.set(runs.get() + 1);
                    "overridden".to_string()
                })
                .text(|| "shown".to_string())
                .into()
        }
    });
    assert_eq!(runs.get(), 0);
    assert_eq!(ui.widget(ui.only(WidgetKind::TextInput)).text, "shown");
}

#[test]
fn children_accepts_anything_that_converts_into_a_view() {
    let ui = app(|| {
        Column::new()
            .children(["a", "b"])
            .children((0..2).map(|i| Text::new(format!("t{i}"))))
            .into()
    });
    assert_eq!(ui.texts(), vec!["a", "b", "t0", "t1"]);
}

#[test]
fn height_percent_sizes_against_the_parent() {
    let ui = app(|| {
        Column::new()
            .height(200.0)
            .child(Surface::new().height_percent(25.0))
            .into()
    });
    assert_eq!(ui.widget(ui.only(WidgetKind::Surface)).frame.height, 50.0);
}

#[test]
#[allow(deprecated)]
fn deprecated_background_dynamic_still_works() {
    let ui = app(|| {
        Surface::new()
            .background_dynamic(|| Rgba::rgb(1, 2, 3))
            .into()
    });
    assert_eq!(
        ui.widget(ui.only(WidgetKind::Surface)).background,
        Some(Rgba::rgb(1, 2, 3))
    );
}

/// Astra: `.focusable(false).on_key_down(..)` ended up focusable, because
/// the key handler re-enabled focus after the opt-out. An explicit
/// `focusable(false)` wins in either order, at mount and on rebuild; a key
/// handler alone still makes the surface focusable.
#[test]
fn an_explicit_opt_out_beats_a_key_handler_in_either_order() {
    let generation = signal(0);
    let mut ui = app(move || {
        Dyn::new(move || {
            let _ = generation.get();
            Column::new()
                .child(Surface::new().on_key_down(|_, _| {}).a11y_label("Keys"))
                .child(
                    Surface::new()
                        .on_click(|| {})
                        .focusable(false)
                        .on_key_down(|_, _| {})
                        .a11y_label("Before"),
                )
                .child(
                    Surface::new()
                        .on_key_down(|_, _| {})
                        .focusable(false)
                        .a11y_label("After"),
                )
                .into()
        })
        .into()
    });
    let w = WindowId(1);
    for pass in ["mount", "rebuild"] {
        let surfaces = ui.native_children(NativeParent::Window(w));
        assert_eq!(surfaces.len(), 3, "{pass}");
        assert!(
            ui.widget(surfaces[0]).focusable,
            "{pass}: key handler alone"
        );
        assert!(!ui.widget(surfaces[1]).focusable, "{pass}: opt-out first");
        assert!(!ui.widget(surfaces[2]).focusable, "{pass}: opt-out last");
        generation.set(1);
        ui.flush();
    }
}

// ---- WS-1D2: default and cancel roles on themed buttons -------------------

use aluminium_core::Platform;

/// Metrics that report `platform`, so headless follows its keyboard
/// conventions (`ReturnKey`).
struct On(Platform);
impl aluminium_core::PlatformMetrics for On {
    fn control_metrics(
        &self,
        kind: WidgetKind,
        size: aluminium_core::ControlSize,
    ) -> aluminium_core::ControlMetrics {
        aluminium_core::DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> aluminium_core::TextStyle {
        aluminium_core::DefaultMetrics.body_font()
    }
    fn system_color(
        &self,
        color: aluminium_core::SystemColor,
        appearance: aluminium_core::Appearance,
    ) -> aluminium_core::Rgba {
        aluminium_core::DefaultMetrics.system_color(color, appearance)
    }
    fn platform(&self) -> Platform {
        self.0
    }
}

struct Counts {
    preview: Rc<std::cell::Cell<u32>>,
    save: Rc<std::cell::Cell<u32>>,
    cancel: Rc<std::cell::Cell<u32>>,
    submitted: Rc<std::cell::Cell<u32>>,
}

/// A themed dialog under `Theme::aluminium`: a field, a plain button, a
/// default button (enabled while `can_save`) and a cancel button.
fn themed_dialog(platform: Platform, can_save: Signal<bool>) -> (HeadlessUi, Counts) {
    let counts = Counts {
        preview: Rc::default(),
        save: Rc::default(),
        cancel: Rc::default(),
        submitted: Rc::default(),
    };
    let (p, s, c, sub) = (
        counts.preview.clone(),
        counts.save.clone(),
        counts.cancel.clone(),
        counts.submitted.clone(),
    );
    let app = App::new()
        .theme(Theme::aluminium())
        .window(Window::new("Dialog", move || {
            let (p, s, c, sub) = (p.clone(), s.clone(), c.clone(), sub.clone());
            Column::new()
                .child(
                    TextInput::new()
                        .test_id("name")
                        .on_submit(move || sub.set(sub.get() + 1)),
                )
                .child(
                    Button::new("Preview")
                        .test_id("preview")
                        .on_click(move || p.set(p.get() + 1)),
                )
                .child(
                    Button::new("Cancel")
                        .role(ButtonRole::Cancel)
                        .test_id("cancel")
                        .on_click(move || c.set(c.get() + 1)),
                )
                .child(
                    Button::new("Save")
                        .role(ButtonRole::Default)
                        .test_id("save")
                        .enabled(move || can_save.get())
                        .on_click(move || s.set(s.get() + 1)),
                )
                .into()
        }));
    (HeadlessUi::with_metrics(app, On(platform)), counts)
}

fn press(ui: &mut HeadlessUi, key: Key) -> Option<WidgetId> {
    let window = *ui.windows.keys().next().unwrap();
    ui.press_key(window, key, Modifiers::NONE)
}

#[test]
fn themed_default_and_cancel_buttons_are_surfaces_carrying_their_roles() {
    let (ui, _) = themed_dialog(Platform::MacOS, signal(true));
    for (id, role) in [
        ("save", ButtonRole::Default),
        ("cancel", ButtonRole::Cancel),
    ] {
        let w = ui.widget(ui.find_by_test_id(id).unwrap());
        assert_eq!(w.kind, WidgetKind::Surface, "{id} is themed");
        assert_eq!(w.button_role, role, "{id}");
    }
    let preview = ui.widget(ui.find_by_test_id("preview").unwrap());
    assert_eq!(preview.button_role, ButtonRole::Normal);
}

/// macOS (`ReturnKey::DefaultButton`): Return goes to the themed default
/// button when nothing focused claims it, even from a focused themed
/// button; Space presses the focused one.
#[test]
fn return_presses_the_themed_default_button_on_macos() {
    let (mut ui, n) = themed_dialog(Platform::MacOS, signal(true));
    let save = ui.find_by_test_id("save").unwrap();
    assert_eq!(press(&mut ui, Key::Enter), Some(save), "nothing focused");
    let preview = ui.find_by_test_id("preview").unwrap();
    ui.focus(preview);
    assert_eq!(press(&mut ui, Key::Enter), Some(save), "focused button");
    assert_eq!(press(&mut ui, Key::Space), Some(preview));
    // Return in a text field submits it, then reaches the default button.
    let name = ui.find_by_test_id("name").unwrap();
    ui.focus(name);
    assert_eq!(press(&mut ui, Key::Enter), Some(save));
    assert_eq!(
        (n.save.get(), n.preview.get(), n.submitted.get()),
        (3, 1, 1)
    );
}

/// Windows and GNOME (`ReturnKey::FocusedControl`): a focused themed
/// button takes Return itself and the default button does not fire; the
/// default fires only when the focused control does not handle Return.
#[test]
fn return_goes_to_the_focused_themed_button_first_where_the_platform_says_so() {
    for platform in [Platform::Windows, Platform::Linux] {
        let (mut ui, n) = themed_dialog(platform, signal(true));
        let save = ui.find_by_test_id("save").unwrap();
        let preview = ui.find_by_test_id("preview").unwrap();
        ui.focus(preview);
        assert_eq!(press(&mut ui, Key::Enter), None, "{platform:?}: consumed");
        assert_eq!((n.preview.get(), n.save.get()), (1, 0), "{platform:?}");
        // A text input does not handle Return (it submits, and the key
        // continues), so the default button has it.
        let name = ui.find_by_test_id("name").unwrap();
        ui.focus(name);
        assert_eq!(press(&mut ui, Key::Enter), Some(save), "{platform:?}");
        ui.blur();
        assert_eq!(press(&mut ui, Key::Enter), Some(save), "{platform:?}");
        assert_eq!((n.save.get(), n.submitted.get()), (2, 1), "{platform:?}");
    }
}

#[test]
fn escape_presses_the_themed_cancel_button_on_every_platform() {
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        let (mut ui, n) = themed_dialog(platform, signal(true));
        let cancel = ui.find_by_test_id("cancel").unwrap();
        assert_eq!(press(&mut ui, Key::Escape), Some(cancel), "{platform:?}");
        let name = ui.find_by_test_id("name").unwrap();
        ui.focus(name);
        assert_eq!(press(&mut ui, Key::Escape), Some(cancel), "{platform:?}");
        assert_eq!(n.cancel.get(), 2, "{platform:?}");
        // A modified Escape is not the cancel key.
        assert_eq!(
            ui.press_key(ui.window_of(cancel), Key::Escape, Modifiers::SHIFT),
            None
        );
    }
}

#[test]
fn a_disabled_themed_default_button_ignores_return() {
    let can_save = signal(false);
    let (mut ui, n) = themed_dialog(Platform::MacOS, can_save);
    assert_eq!(press(&mut ui, Key::Enter), None);
    assert_eq!(n.save.get(), 0, "disabled");
    can_save.set(true);
    ui.flush();
    assert!(press(&mut ui, Key::Enter).is_some());
    assert_eq!(n.save.get(), 1, "enabled again");
}

/// Return presses the first `Default` button in document order, drawn on a
/// surface or native alike. A hidden one is skipped.
#[test]
fn of_several_default_buttons_the_first_has_return() {
    let hits = Rc::new(RefCell::new(Vec::<&str>::new()));
    for (first_drawn, second_drawn) in [(true, true), (true, false), (false, true), (false, false)]
    {
        let shown = signal(true);
        let log = hits.clone();
        let mut ui = app(move || {
            let button = |name: &'static str, drawn: bool, hidden: bool| -> View {
                let log = log.clone();
                let press = move || log.borrow_mut().push(name);
                let hidden = move || hidden && !shown.get();
                if drawn {
                    let surface = Surface::new().button_role(ButtonRole::Default);
                    let surface = surface.hidden(hidden).on_click(press);
                    surface.child(Text::new(name)).into()
                } else {
                    let button = Button::new(name).role(ButtonRole::Default);
                    button.hidden(hidden).on_click(press).into()
                }
            };
            Column::new()
                .child(button("first", first_drawn, true))
                .child(button("second", second_drawn, false))
                .into()
        });
        press(&mut ui, Key::Enter);
        shown.set(false);
        ui.flush();
        press(&mut ui, Key::Enter);
        let have = std::mem::take(&mut *hits.borrow_mut());
        let drawn = (first_drawn, second_drawn);
        assert_eq!(have, ["first", "second"], "drawn: {drawn:?}");
    }
}

/// A surface with a role that is hidden from assistive technology, as a
/// popover's scrim is, comes before every button, the last of them first.
#[test]
fn a_surface_that_is_no_button_has_its_key_before_all_buttons() {
    let hits = Rc::new(RefCell::new(Vec::<&str>::new()));
    let shown = signal(true);
    let log = hits.clone();
    let mut ui = app(move || {
        let surface = |name: &'static str| {
            let log = log.clone();
            let surface = Surface::new().button_role(ButtonRole::Cancel);
            surface.on_click(move || log.borrow_mut().push(name))
        };
        let scrim = |name| surface(name).a11y_hidden(true);
        Column::new()
            .child(surface("button").child(Text::new("Cancel")))
            .child(scrim("lower"))
            .child(scrim("upper").hidden(move || !shown.get()))
            .into()
    });
    press(&mut ui, Key::Escape);
    shown.set(false);
    ui.flush();
    press(&mut ui, Key::Escape);
    assert_eq!(*hits.borrow(), ["upper", "lower"]);
}

/// Without `surface_button_roles` a surface's role is not sent (and the
/// native button keeps Return).
#[test]
fn without_the_capability_a_surface_role_is_not_sent() {
    let mut caps = aluminium_core::headless::headless_capabilities();
    caps.surface_button_roles = false;
    let ui = HeadlessUi::with_capabilities(
        App::new().window(Window::new("t", || {
            Surface::new()
                .button_role(ButtonRole::Default)
                .test_id("s")
                .on_click(|| {})
                .child(Text::new("x"))
                .into()
        })),
        caps,
    );
    let s = ui.find_by_test_id("s").unwrap();
    assert_eq!(ui.widget(s).button_role, ButtonRole::Normal);
}

/// A surface built before the app started (no core current, where
/// construction cannot know the backend) is still checked at mount.
#[test]
fn a_prebuilt_role_surface_is_checked_against_the_backend_at_mount() {
    let mut caps = aluminium_core::headless::headless_capabilities();
    caps.surface_button_roles = false;
    let prebuilt: View = Surface::new()
        .button_role(ButtonRole::Default)
        .test_id("s")
        .on_click(|| {})
        .child(Text::new("x"))
        .into();
    let slot = RefCell::new(Some(prebuilt));
    let ui = HeadlessUi::with_capabilities(
        App::new().window(Window::new("t", move || {
            slot.borrow_mut().take().expect("built once")
        })),
        caps,
    );
    let s = ui.find_by_test_id("s").unwrap();
    assert_eq!(ui.widget(s).button_role, ButtonRole::Normal);
}

/// The last `button_role` call wins: `Normal` (or `Destructive`) after
/// `Default` leaves a surface with no keyboard role.
#[test]
fn a_later_button_role_replaces_an_earlier_one() {
    for last in [ButtonRole::Normal, ButtonRole::Destructive] {
        let mut ui = app(move || {
            Surface::new()
                .button_role(ButtonRole::Default)
                .button_role(last)
                .test_id("s")
                .on_click(|| {})
                .child(Text::new("x"))
                .into()
        });
        let s = ui.find_by_test_id("s").unwrap();
        assert_eq!(ui.widget(s).button_role, ButtonRole::Normal, "{last:?}");
        assert_eq!(press(&mut ui, Key::Enter), None, "{last:?}");
    }
}

/// A disabled Default or Cancel role surface does not swallow Return or
/// Escape: the next one (here a native button) still gets it.
#[test]
fn a_disabled_role_surface_lets_the_key_through_to_the_enabled_default() {
    let enabled = signal(false);
    let hits = Rc::new(RefCell::new(Vec::<&str>::new()));
    let (h1, h2, h3, h4) = (hits.clone(), hits.clone(), hits.clone(), hits.clone());
    let mut ui = app(move || {
        let (h1, h2, h3, h4) = (h1.clone(), h2.clone(), h3.clone(), h4.clone());
        Column::new()
            .child(
                Button::new("Themed OK")
                    .role(ButtonRole::Default)
                    .control_style(ControlStyle::Themed)
                    .enabled(move || enabled.get())
                    .on_click(move || h3.borrow_mut().push("surface ok")),
            )
            .child(
                Button::new("Themed Cancel")
                    .role(ButtonRole::Cancel)
                    .control_style(ControlStyle::Themed)
                    .enabled(move || enabled.get())
                    .on_click(move || h4.borrow_mut().push("surface cancel")),
            )
            .child(
                Button::new("Native OK")
                    .role(ButtonRole::Default)
                    .on_click(move || h1.borrow_mut().push("native ok")),
            )
            .child(
                Button::new("Native Cancel")
                    .role(ButtonRole::Cancel)
                    .on_click(move || h2.borrow_mut().push("native cancel")),
            )
            .into()
    });
    press(&mut ui, Key::Enter);
    press(&mut ui, Key::Escape);
    enabled.set(true);
    ui.flush();
    press(&mut ui, Key::Enter);
    press(&mut ui, Key::Escape);
    assert_eq!(
        *hits.borrow(),
        ["native ok", "native cancel", "surface ok", "surface cancel"]
    );
}

/// `AccessibilityRole::RadioButton` (for themed radio options, WS-2C) is
/// an interactive role with a stable dump name, and a surface carrying it
/// is dumped as one.
#[test]
fn radio_button_is_an_interactive_role_a_surface_can_carry() {
    assert_eq!(AccessibilityRole::RadioButton.name(), "radio-button");
    assert!(AccessibilityRole::RadioButton.is_interactive());
    let ui = app(|| {
        Surface::new()
            .a11y_role(AccessibilityRole::RadioButton)
            .a11y_label("Large")
            .on_click(|| {})
            .child(Text::new("Large").a11y_hidden(true))
            .into()
    });
    assert!(
        ui.a11y_tree().contains("  radio-button \"Large\"\n"),
        "{}",
        ui.a11y_tree()
    );
}

// ---- WS-1D2: modal overlays (for WS-10B dialogs) --------------------------

/// A window with its own default and cancel buttons and a Shortcut, and a
/// button that opens a modal dialog with its own default and cancel.
fn window_with_dialog(
    caps: Option<aluminium_core::Capabilities>,
) -> (HeadlessUi, Rc<RefCell<Vec<&'static str>>>) {
    use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
    let hits = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let h = hits.clone();
    let view = move || {
        let h = h.clone();
        let (h1, h2, h3) = (h.clone(), h.clone(), h.clone());
        Column::new()
            .child(
                Button::new("Window OK")
                    .role(ButtonRole::Default)
                    .on_click(move || h1.borrow_mut().push("window ok")),
            )
            .child(
                Button::new("Window Cancel")
                    .role(ButtonRole::Cancel)
                    .on_click(move || h2.borrow_mut().push("window cancel")),
            )
            .child(
                Button::new("Find")
                    .shortcut(aluminium_core::Shortcut::primary('f'))
                    .on_click(move || h3.borrow_mut().push("find")),
            )
            .child(Button::new("Open dialog").on_click(move || {
                let h = h.clone();
                let handle: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
                let slot = handle.clone();
                *handle.borrow_mut() =
                    Some(show_modal_overlay(OverlayPlacement::Center, move || {
                        let (h1, h2) = (h.clone(), h.clone());
                        let (s1, s2) = (slot.clone(), slot.clone());
                        Column::new()
                            .child(
                                Button::new("Dialog OK")
                                    .role(ButtonRole::Default)
                                    .control_style(ControlStyle::Themed)
                                    .on_click(move || {
                                        h1.borrow_mut().push("dialog ok");
                                        if let Some(d) = s1.borrow().as_ref() {
                                            d.close();
                                        }
                                    }),
                            )
                            .child(
                                Button::new("Dialog Cancel")
                                    .role(ButtonRole::Cancel)
                                    .on_click(move || {
                                        h2.borrow_mut().push("dialog cancel");
                                        if let Some(d) = s2.borrow().as_ref() {
                                            d.close();
                                        }
                                    }),
                            )
                            .into()
                    }));
            }))
            .into()
    };
    let app = App::new().window(Window::new("Main", view).size(400.0, 300.0));
    let ui = match caps {
        Some(caps) => HeadlessUi::with_capabilities(app, caps),
        None => HeadlessUi::new(app),
    };
    (ui, hits)
}

#[test]
fn a_modal_dialogs_default_and_cancel_beat_the_windows_and_its_shortcuts_go_quiet() {
    let (mut ui, hits) = window_with_dialog(None);
    ui.click("Open dialog");
    let window = *ui.windows.keys().next().unwrap();
    let modal: Vec<_> = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.chrome.modal)
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(modal.len(), 1, "one modal surface");
    // Inside the dialog: Return presses its default and closes it.
    press(&mut ui, Key::Enter);
    // Closed: the window's own default is back.
    press(&mut ui, Key::Enter);
    ui.click("Open dialog");
    // The window's key equivalent is inert under the dialog.
    assert_eq!(
        ui.press_key(window, Key::Character('f'), Modifiers::PRIMARY),
        None
    );
    press(&mut ui, Key::Escape);
    press(&mut ui, Key::Escape);
    assert_eq!(
        *hits.borrow(),
        ["dialog ok", "window ok", "dialog cancel", "window cancel"]
    );
}

#[test]
fn without_modal_surfaces_a_dialog_leaves_return_to_the_window() {
    let mut caps = aluminium_core::headless::headless_capabilities();
    caps.modal_surfaces = false;
    let (mut ui, hits) = window_with_dialog(Some(caps));
    ui.click("Open dialog");
    assert!(ui.widgets.values().all(|w| !w.chrome.modal), "not sent");
    press(&mut ui, Key::Enter);
    // The window's own buttons are the first in document order.
    press(&mut ui, Key::Escape);
    assert_eq!(*hits.borrow(), ["window ok", "window cancel"]);
    assert_eq!(ui.alerts.len(), 0);
}

/// Windows conventions (`ReturnKey::FocusedControl`): Return on a focused
/// "Open" button opens a modal dialog. With the dialog up, the focused
/// button and a focused text field behind it are inert: Return goes to
/// the dialog's default instead of opening a second dialog or submitting
/// the field.
#[test]
fn a_focused_control_behind_a_modal_gets_no_key() {
    use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
    let hits = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let h = hits.clone();
    let app = App::new().window(Window::new("Main", move || {
        let (h, hs) = (h.clone(), h.clone());
        Column::new()
            .child(
                TextInput::new()
                    .test_id("field")
                    .on_submit(move || hs.borrow_mut().push("submitted")),
            )
            .child(Button::new("Open").test_id("open").on_click(move || {
                h.borrow_mut().push("open");
                let h = h.clone();
                let handle: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
                let slot = handle.clone();
                *handle.borrow_mut() =
                    Some(show_modal_overlay(OverlayPlacement::Center, move || {
                        let (h, slot) = (h.clone(), slot.clone());
                        Button::new("Dialog OK")
                            .role(ButtonRole::Default)
                            .on_click(move || {
                                h.borrow_mut().push("dialog ok");
                                if let Some(d) = slot.borrow().as_ref() {
                                    d.close();
                                }
                            })
                            .into()
                    }));
            }))
            .into()
    }));
    let mut ui = HeadlessUi::with_metrics(app, On(Platform::Windows));
    let modals = |ui: &HeadlessUi| ui.widgets.values().filter(|w| w.chrome.modal).count();
    let open = ui.find_by_test_id("open").unwrap();
    ui.focus(open);
    assert_eq!(press(&mut ui, Key::Enter), Some(open), "opens the dialog");
    assert_eq!(modals(&ui), 1);
    // The dialog takes the focus from "Open", and takes it back when it
    // lands behind it all the same: Return is the dialog's.
    let ok = ui.find_by_text("Dialog OK").unwrap();
    assert_eq!(ui.focused(), Some(ok));
    let field = ui.find_by_test_id("field").unwrap();
    for behind in [open, field] {
        ui.focus(behind);
        assert_eq!(ui.focused(), Some(ok));
    }
    press(&mut ui, Key::Enter);
    assert_eq!(modals(&ui), 0, "the dialog closed; no second one opened");
    assert_eq!(ui.focused(), Some(open), "back on what opened it");
    // A field that had the focus behind the dialog does not submit.
    ui.focus(field);
    ui.click("Open");
    press(&mut ui, Key::Enter);
    assert_eq!(
        *hits.borrow(),
        ["open", "dialog ok", "open", "dialog ok"],
        "nothing behind the dialog took Return"
    );
}

/// Opens a modal with a default "Confirm" and records what ran.
fn open_confirm(hits: &Rc<RefCell<Vec<&'static str>>>) {
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    let h = hits.clone();
    let _ = show_modal_overlay(OverlayPlacement::Center, move || {
        let h = h.clone();
        Button::new("Confirm")
            .role(ButtonRole::Default)
            .on_click(move || h.borrow_mut().push("confirm"))
            .into()
    });
}

/// One key, one owner: Return in a field whose submit handler opens a
/// confirmation dialog submits, and the dialog's default does not also
/// fire on the same press, under either Return convention.
#[test]
fn a_submit_that_opens_a_modal_owns_the_return_that_did_it() {
    for platform in [Platform::MacOS, Platform::Windows] {
        let hits = Rc::new(RefCell::new(Vec::<&'static str>::new()));
        let h = hits.clone();
        let app = App::new().window(Window::new("Main", move || {
            let h = h.clone();
            TextInput::new()
                .test_id("field")
                .on_submit(move || {
                    h.borrow_mut().push("submit");
                    open_confirm(&h);
                })
                .into()
        }));
        let mut ui = HeadlessUi::with_metrics(app, On(platform));
        let field = ui.find_by_test_id("field").unwrap();
        ui.focus(field);
        assert_eq!(press(&mut ui, Key::Enter), None, "{platform:?}");
        assert_eq!(*hits.borrow(), ["submit"], "{platform:?}");
        // The next Return is the dialog's.
        press(&mut ui, Key::Enter);
        assert_eq!(*hits.borrow(), ["submit", "confirm"], "{platform:?}");
    }
}

/// A focused clickable surface whose key handler opens a dialog is not
/// then clicked by the same key behind that dialog (Space everywhere,
/// Return where the focused control owns it), and the dialog's default
/// does not fire either.
#[test]
fn a_key_handler_that_opens_a_modal_owns_the_key_that_did_it() {
    for (platform, key) in [
        (Platform::Windows, Key::Enter),
        (Platform::Windows, Key::Space),
        (Platform::MacOS, Key::Space),
        (Platform::MacOS, Key::Enter),
    ] {
        let hits = Rc::new(RefCell::new(Vec::<&'static str>::new()));
        let h = hits.clone();
        let app = App::new().window(Window::new("Main", move || {
            let (h, hc) = (h.clone(), h.clone());
            Surface::new()
                .test_id("s")
                .focusable(true)
                .on_click(move || hc.borrow_mut().push("click"))
                .on_key_down(move |_, _| {
                    h.borrow_mut().push("key");
                    open_confirm(&h);
                })
                .child(Text::new("x"))
                .into()
        }));
        let mut ui = HeadlessUi::with_metrics(app, On(platform));
        let s = ui.find_by_test_id("s").unwrap();
        ui.focus(s);
        assert_eq!(press(&mut ui, key), None, "{platform:?} {key:?}");
        assert_eq!(*hits.borrow(), ["key"], "{platform:?} {key:?}");
    }
}

/// "A disabled widget takes its press like any other, and nothing comes of
/// it" (BACKEND_CONTRACT.md, "Hit testing"): neither for it nor for what it
/// is in.
#[test]
fn a_press_on_a_disabled_widget_does_nothing() {
    use aluminium_core::protocol::{PointerButton, PointerMask};
    let log = Rc::new(RefCell::new(Vec::new()));
    let l = log.clone();
    let mut ui = app(move || {
        let note = |what: &'static str| {
            let l = l.clone();
            move || l.borrow_mut().push(what)
        };
        let (pointer, click, around) = (note("pointer"), note("click"), note("around"));
        let pad = Surface::new()
            .width(100.0)
            .height(40.0)
            .on_pointer_events(PointerMask::PRESS, move |_| pointer())
            .on_click(click)
            .test_id("pad");
        Surface::new()
            .on_pointer_events(PointerMask::PRESS, move |_| around())
            .child(pad)
            .into()
    });
    let pad = ui.find_by_test_id("pad").unwrap();
    let window = ui.window_of(pad);
    // As the themed controls do it: a surface has no such setting for apps.
    let enable = |ui: &mut HeadlessUi, on: bool| {
        let prop = Prop::Enabled(on);
        ui.apply_mutations(vec![Mutation::SetProp { id: pad, prop }]);
    };
    let press = |ui: &mut HeadlessUi| {
        let hit = ui.pointer_down(window, 10.0, 10.0, PointerButton::Primary);
        assert_eq!(hit, Some(pad));
    };
    let release = |ui: &mut HeadlessUi| {
        ui.pointer_up(window, 10.0, 10.0, PointerButton::Primary);
        log.take()
    };
    press(&mut ui);
    assert_eq!(release(&mut ui), ["pointer", "pointer", "click"]);
    enable(&mut ui, false);
    press(&mut ui);
    assert_eq!(ui.pointer_capture(), None);
    assert_eq!(release(&mut ui), [""; 0]);
    // Disabled while it is held: no click.
    enable(&mut ui, true);
    press(&mut ui);
    enable(&mut ui, false);
    assert!(!release(&mut ui).contains(&"click"));
}
