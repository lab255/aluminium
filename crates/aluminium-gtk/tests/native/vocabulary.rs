//! WS-6 Phase B: the interaction vocabulary on real GTK widgets. Keys are
//! real X key events (XTEST), so every keyboard case runs through GTK's
//! own event delivery.

use crate::apps;
use crate::harness::Case;
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::theme::ControlStyle;
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
use aluminium_core::{Event, HeuristicMeasurer, WidgetId, WidgetKind, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(400);
const MAIN: WindowId = WindowId(1);

pub const CASES: &[Case] = &[
    (
        "the_capabilities_known_before_the_start_are_those_declared",
        the_capabilities_known_before_the_start_are_those_declared,
    ),
    (
        "a_toolbar_button_that_opens_a_modal_overlay_hands_return_to_it",
        a_toolbar_button_that_opens_a_modal_overlay_hands_return_to_it,
    ),
    (
        "tab_from_the_header_bar_goes_into_the_dialog",
        tab_from_the_header_bar_goes_into_the_dialog,
    ),
    (
        "readbacks_come_from_the_native_controls",
        readbacks_come_from_the_native_controls,
    ),
    (
        "scripted_file_dialogs_respond_in_order",
        scripted_file_dialogs_respond_in_order,
    ),
    (
        "a_driver_click_leaves_the_pointer_where_it_was",
        a_driver_click_leaves_the_pointer_where_it_was,
    ),
    (
        "a_simulated_scale_is_reported_once",
        a_simulated_scale_is_reported_once,
    ),
    (
        "sibling_order_follows_a_keyed_reorder",
        sibling_order_follows_a_keyed_reorder,
    ),
    (
        "tab_follows_document_order_after_a_reorder",
        tab_follows_document_order_after_a_reorder,
    ),
    (
        "no_widget_has_focus_at_startup",
        no_widget_has_focus_at_startup,
    ),
    (
        "focus_requests_report_focus_changed",
        focus_requests_report_focus_changed,
    ),
    (
        "hiding_or_disabling_the_focused_widget_reports_a_loss",
        hiding_or_disabling_the_focused_widget_reports_a_loss,
    ),
    (
        "hidden_widgets_are_not_shown_and_keep_their_state",
        hidden_widgets_are_not_shown_and_keep_their_state,
    ),
    (
        "return_and_escape_click_the_default_and_cancel_buttons",
        return_and_escape_click_the_default_and_cancel_buttons,
    ),
    (
        "a_focused_button_takes_space_and_return",
        a_focused_button_takes_space_and_return,
    ),
    (
        "a_modal_overlay_owns_return_escape_and_key_equivalents",
        a_modal_overlay_owns_return_escape_and_key_equivalents,
    ),
    (
        "a_focused_control_behind_a_modal_overlay_gets_no_key",
        a_focused_control_behind_a_modal_overlay_gets_no_key,
    ),
    (
        "return_in_a_field_inside_a_modal_overlay_fires_its_default_only",
        return_in_a_field_inside_a_modal_overlay_fires_its_default_only,
    ),
    (
        "a_number_commit_that_opens_a_modal_overlay_owns_its_return",
        a_number_commit_that_opens_a_modal_overlay_owns_its_return,
    ),
    (
        "shift_f10_asks_for_no_context_menu_behind_a_modal_overlay",
        shift_f10_asks_for_no_context_menu_behind_a_modal_overlay,
    ),
    (
        "a_submit_that_opens_a_modal_overlay_owns_its_return",
        a_submit_that_opens_a_modal_overlay_owns_its_return,
    ),
    (
        "key_equivalents_click_their_buttons",
        key_equivalents_click_their_buttons,
    ),
    (
        "a_surface_shortcut_is_pressed_from_a_focused_text_area",
        a_surface_shortcut_is_pressed_from_a_focused_text_area,
    ),
    (
        "a_surface_shortcut_is_its_own_windows",
        a_surface_shortcut_is_its_own_windows,
    ),
    (
        "a_text_input_keeps_its_editing_keys",
        a_text_input_keeps_its_editing_keys,
    ),
    (
        "focusable_surface_reports_keys_and_space_clicks",
        focusable_surface_reports_keys_and_space_clicks,
    ),
    (
        "the_default_button_is_the_window_default_widget",
        the_default_button_is_the_window_default_widget,
    ),
    (
        "tooltips_styles_and_sizes_reach_the_widgets",
        tooltips_styles_and_sizes_reach_the_widgets,
    ),
    (
        "borderless_text_editors_draw_no_frame",
        borderless_text_editors_draw_no_frame,
    ),
    (
        "labels_truncate_limit_lines_and_select",
        labels_truncate_limit_lines_and_select,
    ),
    (
        "accessible_names_and_roles_reach_gtk",
        accessible_names_and_roles_reach_gtk,
    ),
    (
        "metrics_are_measured_from_gtk_widgets",
        metrics_are_measured_from_gtk_widgets,
    ),
    (
        "every_control_is_allocated_at_least_its_gtk_minimum",
        every_control_is_allocated_at_least_its_gtk_minimum,
    ),
];

fn boot(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::new(app).expect("GTK test driver");
    driver.pump(SETTLE);
    driver
}

fn boot_heuristic(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::with_measurer(app, HeuristicMeasurer).expect("GTK driver");
    driver.pump(SETTLE);
    driver
}

fn text_of(driver: &GtkTestDriver, id: WidgetId) -> String {
    driver.snapshot(id).and_then(|s| s.text).unwrap_or_default()
}

fn find_text(driver: &GtkTestDriver, text: &str) -> WidgetId {
    driver
        .widgets()
        .into_iter()
        .find(|(id, _)| text_of(driver, *id) == text)
        .unwrap_or_else(|| panic!("no widget with text {text:?}"))
        .0
}

fn all_of(driver: &GtkTestDriver, kind: WidgetKind) -> Vec<WidgetId> {
    driver
        .widgets()
        .into_iter()
        .filter(|(_, k)| *k == kind)
        .map(|(id, _)| id)
        .collect()
}

fn clicks(driver: &GtkTestDriver) -> Vec<WidgetId> {
    driver
        .events()
        .into_iter()
        .filter_map(|e| match e {
            Event::Clicked { id } => Some(id),
            _ => None,
        })
        .collect()
}

fn focus_reports(driver: &GtkTestDriver) -> Vec<(WidgetId, bool)> {
    driver
        .events()
        .into_iter()
        .filter_map(|e| match e {
            Event::FocusChanged { id, focused } => Some((id, focused)),
            _ => None,
        })
        .collect()
}

fn press(driver: &mut GtkTestDriver, key: Key, modifiers: Modifiers) {
    driver.key_press(MAIN, key, modifiers);
    driver.pump(SETTLE);
}

/// Three keyed rows (a button and an input each) and a button that
/// reverses them.
fn rows() -> App {
    App::new().window(
        Window::new("Rows", || {
            let items = signal(vec!["a", "b", "c"]);
            Column::new()
                .padding(12.0)
                .gap(6.0)
                .child(Button::new("Reverse").on_click(move || {
                    items.update(|v| v.reverse());
                }))
                .child(list_keyed(
                    move || items.get(),
                    |item| *item,
                    |_, item| {
                        let item = *item;
                        Row::new()
                            .gap(6.0)
                            .child(Button::new(format!("Row {item}")))
                            .child(TextInput::new().placeholder(format!("input {item}")))
                            .into()
                    },
                ))
                .into()
        })
        .size(360.0, 240.0),
    )
}

/// The buttons' texts in document order.
fn button_order(driver: &GtkTestDriver) -> Vec<String> {
    driver
        .document_order(MAIN)
        .into_iter()
        .filter(|id| {
            driver
                .widgets()
                .iter()
                .any(|(w, k)| w == id && *k == WidgetKind::Button)
        })
        .map(|id| text_of(driver, id))
        .collect()
}

/// A keyed reorder moves the native widgets (no re-creation), so GTK's
/// child order, which drives Tab and the accessibility tree, is the list
/// order.
fn sibling_order_follows_a_keyed_reorder() {
    let mut driver = boot(rows());
    assert_eq!(
        button_order(&driver),
        ["Reverse", "Row a", "Row b", "Row c"]
    );
    let row_b = find_text(&driver, "Row b");
    let native_b = driver.native_widget(row_b).unwrap();
    driver.perform(find_text(&driver, "Reverse"), NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(
        button_order(&driver),
        ["Reverse", "Row c", "Row b", "Row a"]
    );
    assert_eq!(driver.native_widget(row_b).unwrap(), native_b, "row b kept");
    assert!(driver.allocation_mismatches().is_empty());
}

/// Tab and Shift-Tab (real keys) visit the controls in document order,
/// also after a reorder, exactly as the headless reference does.
fn tab_follows_document_order_after_a_reorder() {
    let mut driver = boot_heuristic(rows());
    let mut headless = HeadlessUi::new(rows());
    let check = |driver: &mut GtkTestDriver, headless: &mut HeadlessUi, forward: bool| {
        for step in 0..9 {
            driver.tab(MAIN, forward);
            driver.pump(SETTLE);
            headless.tab(MAIN, forward);
            assert_eq!(
                driver.focused(),
                headless.focused(),
                "tab {step} forward={forward}"
            );
        }
    };
    check(&mut driver, &mut headless, true);
    check(&mut driver, &mut headless, false);
    driver.perform(find_text(&driver, "Reverse"), NativeAction::Click);
    driver.pump(SETTLE);
    headless.click("Reverse");
    check(&mut driver, &mut headless, true);
    check(&mut driver, &mut headless, false);
}

fn no_widget_has_focus_at_startup() {
    let driver = boot(apps::form());
    assert_eq!(driver.focused(), None);
    assert!(focus_reports(&driver).is_empty(), "{:?}", driver.events());
}

fn focus_app() -> App {
    App::new().window(
        Window::new("Focus", || {
            let field = FocusHandle::new();
            let gone = signal(false);
            Column::new()
                .padding(12.0)
                .gap(6.0)
                .child(TextInput::new().placeholder("first").autofocus())
                .child(TextInput::new().placeholder("second").focus_handle(&field))
                .child(Button::new("Focus second").on_click({
                    let field = field.clone();
                    move || field.focus()
                }))
                .child(Button::new("Remove").on_click(move || gone.set(true)))
                .child(show(
                    move || !gone.get(),
                    || TextInput::new().placeholder("third").into(),
                ))
                .into()
        })
        .size(320.0, 240.0),
    )
}

fn placeholder_input(driver: &GtkTestDriver, placeholder: &str) -> WidgetId {
    all_of(driver, WidgetKind::TextInput)
        .into_iter()
        .find(|id| {
            driver
                .native_widget(*id)
                .and_then(|w| w.downcast::<gtk4::Entry>().ok())
                .and_then(|e| e.placeholder_text())
                .as_deref()
                == Some(placeholder)
        })
        .unwrap_or_else(|| panic!("no input {placeholder:?}"))
}

/// `autofocus` and a `FocusHandle` move GTK's focus; each change is
/// reported once, the loss before the gain.
fn focus_requests_report_focus_changed() {
    let mut driver = boot(focus_app());
    let first = placeholder_input(&driver, "first");
    let second = placeholder_input(&driver, "second");
    assert_eq!(driver.focused(), Some(first));
    assert_eq!(focus_reports(&driver), [(first, true)]);
    driver.clear_events();
    // A real click on the button moves focus to it (GTK buttons take focus
    // on click); its handler then requests the second input.
    driver.perform(find_text(&driver, "Focus second"), NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(second));
    let reports = focus_reports(&driver);
    assert_eq!(reports.last(), Some(&(second, true)), "{reports:?}");
    assert!(reports.contains(&(first, false)), "{reports:?}");
    assert_eq!(
        reports.iter().filter(|(_, f)| *f).count(),
        reports.iter().filter(|(_, f)| !*f).count(),
        "every gain but the last is followed by its loss: {reports:?}"
    );
}

/// Hiding or disabling the focused widget takes focus away and reports
/// it; destroying it does not report (the widget is gone).
fn hiding_or_disabling_the_focused_widget_reports_a_loss() {
    let app = || {
        App::new().window(
            Window::new("Loss", || {
                let hide = signal(false);
                let disable = signal(false);
                Column::new()
                    .padding(12.0)
                    .gap(6.0)
                    .child(Button::new("Hide").on_click(move || hide.set(true)))
                    .child(Button::new("Disable").on_click(move || disable.set(true)))
                    .child(
                        TextInput::new()
                            .placeholder("hidden later")
                            .autofocus()
                            .hidden(move || hide.get()),
                    )
                    .into()
            })
            .size(320.0, 200.0),
        )
    };
    let mut driver = boot(app());
    let input = placeholder_input(&driver, "hidden later");
    assert_eq!(driver.focused(), Some(input));
    driver.clear_events();
    driver.perform(find_text(&driver, "Hide"), NativeAction::Click);
    driver.pump(SETTLE);
    assert!(focus_reports(&driver).contains(&(input, false)));
    assert_ne!(driver.focused(), Some(input));
    assert!(driver.snapshot(input).unwrap().hidden);

    // Disabling: a focused button that disables itself.
    let app = || {
        App::new().window(
            Window::new("Disable", || {
                let off = signal(false);
                Column::new()
                    .padding(12.0)
                    .child(
                        Button::new("Off")
                            .autofocus()
                            .enabled(move || !off.get())
                            .on_click(move || off.set(true)),
                    )
                    .into()
            })
            .size(200.0, 120.0),
        )
    };
    let mut driver = boot(app());
    let button = find_text(&driver, "Off");
    assert_eq!(driver.focused(), Some(button));
    driver.clear_events();
    press(&mut driver, Key::Space, Modifiers::NONE);
    assert_eq!(clicks(&driver), [button]);
    assert_eq!(focus_reports(&driver), [(button, false)]);
    assert_eq!(driver.focused(), None);

    // Destroying: the removed input's loss is not reported.
    let mut driver = boot(focus_app());
    let third = placeholder_input(&driver, "third");
    driver.perform(third, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(third));
    driver.clear_events();
    driver.perform(find_text(&driver, "Remove"), NativeAction::Click);
    driver.pump(SETTLE);
    assert!(
        !focus_reports(&driver).contains(&(third, false)),
        "{:?}",
        focus_reports(&driver)
    );
}

fn hidden_widgets_are_not_shown_and_keep_their_state() {
    let app = || {
        App::new().window(
            Window::new("Hidden", || {
                let hide = signal(false);
                Column::new()
                    .padding(12.0)
                    .gap(6.0)
                    .child(Button::new("Toggle").on_click(move || hide.update(|h| *h = !*h)))
                    .child(
                        Column::new()
                            .hidden(move || hide.get())
                            .child(TextInput::new().placeholder("kept"))
                            .child(Text::new("below")),
                    )
                    .into()
            })
            .size(320.0, 200.0),
        )
    };
    let mut driver = boot(app());
    let input = placeholder_input(&driver, "kept");
    driver.perform(input, NativeAction::SetText("typed".into()));
    driver.pump(SETTLE);
    let native = driver.native_widget(input).unwrap();
    driver.perform(find_text(&driver, "Toggle"), NativeAction::Click);
    driver.pump(SETTLE);
    assert!(!native.is_visible());
    assert!(driver.snapshot(input).unwrap().hidden);
    assert!(driver.snapshot(find_text(&driver, "below")).unwrap().hidden);
    driver.perform(find_text(&driver, "Toggle"), NativeAction::Click);
    driver.pump(SETTLE);
    assert!(native.is_visible());
    assert_eq!(driver.native_widget(input).unwrap(), native);
    assert_eq!(text_of(&driver, input), "typed");
}

fn dialog() -> App {
    App::new().window(
        Window::new("Dialog", || {
            Column::new()
                .padding(12.0)
                .gap(6.0)
                .child(TextInput::new().placeholder("name"))
                .child(TextArea::new())
                .child(Button::new("Plain"))
                .child(Button::new("Cancel").role(ButtonRole::Cancel))
                .child(Button::new("OK").role(ButtonRole::Default))
                .child(Button::new("Save").shortcut(Shortcut::primary('s')))
                .into()
        })
        .size(320.0, 320.0),
    )
}

/// Plain Return clicks the default button and Escape the cancel button,
/// from anywhere in the window except a text area (which takes Return).
fn return_and_escape_click_the_default_and_cancel_buttons() {
    let mut driver = boot(dialog());
    let ok = find_text(&driver, "OK");
    let cancel = find_text(&driver, "Cancel");
    press(&mut driver, Key::Enter, Modifiers::NONE);
    press(&mut driver, Key::Escape, Modifiers::NONE);
    assert_eq!(clicks(&driver), [ok, cancel]);

    // From a text input: `Submitted`, then the default button.
    let input = placeholder_input(&driver, "name");
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.clear_events();
    press(&mut driver, Key::Enter, Modifiers::NONE);
    let events = driver.events();
    let submitted = events
        .iter()
        .position(|e| matches!(e, Event::Submitted { id } if *id == input));
    let clicked = events
        .iter()
        .position(|e| matches!(e, Event::Clicked { id } if *id == ok));
    assert!(submitted.is_some() && submitted < clicked, "{events:?}");

    // A text area keeps Return.
    let area = all_of(&driver, WidgetKind::TextArea)[0];
    driver.perform(area, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.clear_events();
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert!(clicks(&driver).is_empty(), "{:?}", driver.events());
    assert_eq!(text_of(&driver, area), "\n");
}

/// Space clicks a focused button, and so does Return: GNOME's idiom is
/// `ReturnKey::FocusedControl` (BACKEND_CONTRACT "Who owns Return"), so a
/// focused push button owns Return before the default button. (Under the
/// macOS idiom Return goes to the default button: see `phase_d`.)
fn a_focused_button_takes_space_and_return() {
    let mut driver = boot(dialog());
    let plain = find_text(&driver, "Plain");
    let ok = find_text(&driver, "OK");
    driver.perform(plain, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(plain));
    driver.clear_events();
    press(&mut driver, Key::Space, Modifiers::NONE);
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(clicks(&driver), [plain, plain]);
    // Away from a push button, Return is the default button's again.
    driver.perform(ok, NativeAction::Focus);
    driver.pump(SETTLE);
    let input = placeholder_input(&driver, "name");
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.clear_events();
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(clicks(&driver), [ok]);
}

type Hits = Rc<RefCell<Vec<&'static str>>>;

/// The window's own native default and cancel buttons and a key
/// equivalent, and a button that opens a modal overlay whose default is a
/// themed button (a role surface, `Capabilities::surface_button_roles`)
/// and whose cancel is native.
fn window_with_dialog(hits: &Hits) -> App {
    let h = hits.clone();
    App::new().window(
        Window::new("Dialog", move || {
            let h = h.clone();
            let (h1, h2, h3) = (h.clone(), h.clone(), h.clone());
            Column::new()
                .padding(12.0)
                .gap(6.0)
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
                        .shortcut(Shortcut::primary('f'))
                        .on_click(move || h3.borrow_mut().push("find")),
                )
                .child(Button::new("Open dialog").on_click(move || {
                    h.borrow_mut().push("open");
                    open_dialog(&h);
                }))
                .into()
        })
        .size(360.0, 320.0),
    )
}

fn open_dialog(hits: &Hits) {
    let h = hits.clone();
    let handle: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let slot = handle.clone();
    *handle.borrow_mut() = Some(show_modal_overlay(OverlayPlacement::Center, move || {
        let (h1, h2) = (h.clone(), h.clone());
        let (s1, s2) = (slot.clone(), slot.clone());
        Column::new()
            .gap(6.0)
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
}

/// `Capabilities::modal_surfaces` and `surface_button_roles`, with real
/// keys: while the overlay is up, Return presses its themed default (a
/// surface, not the window's native default button), Escape its cancel,
/// and the window's key equivalent is inert; once it closes, the window's
/// buttons have the keys again.
fn a_modal_overlay_owns_return_escape_and_key_equivalents() {
    let hits = Hits::default();
    let mut driver = boot(window_with_dialog(&hits));
    let open = find_text(&driver, "Open dialog");
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    press(&mut driver, Key::Enter, Modifiers::NONE);
    press(&mut driver, Key::Enter, Modifiers::NONE);
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    press(&mut driver, Key::Character('f'), Modifiers::PRIMARY);
    press(&mut driver, Key::Escape, Modifiers::NONE);
    press(&mut driver, Key::Escape, Modifiers::NONE);
    press(&mut driver, Key::Character('f'), Modifiers::PRIMARY);
    assert_eq!(
        *hits.borrow(),
        [
            "open",
            "dialog ok",
            "window ok",
            "open",
            "dialog cancel",
            "window cancel",
            "find"
        ]
    );
}

/// The button that opened the overlay is behind it and gets no more keys:
/// the focus went into the dialog (`docs/BACKEND_CONTRACT.md`, "Focus in a
/// dialog"), so Return or Space chooses there instead of opening a second
/// one.
fn a_focused_control_behind_a_modal_overlay_gets_no_key() {
    for key in [Key::Enter, Key::Space] {
        let hits = Hits::default();
        let mut driver = boot(window_with_dialog(&hits));
        let open = find_text(&driver, "Open dialog");
        driver.perform(open, NativeAction::Focus);
        driver.pump(SETTLE);
        press(&mut driver, Key::Enter, Modifiers::NONE);
        assert_eq!(*hits.borrow(), ["open"], "Return on the focused button");
        assert_ne!(driver.focused(), Some(open), "the dialog has the focus");
        assert!(driver.focused().is_some(), "the dialog has the focus");
        press(&mut driver, key, Modifiers::NONE);
        assert_eq!(
            *hits.borrow(),
            ["open", "dialog ok"],
            "nothing behind the dialog took {key:?}"
        );
        assert_eq!(driver.focused(), Some(open), "closing it gives it back");
    }
}

/// A focused field inside a modal overlay sends Return (after
/// `Submitted`) to the dialog's own native default button, not the
/// window's, which sits earlier in document order.
fn return_in_a_field_inside_a_modal_overlay_fires_its_default_only() {
    let hits = Hits::default();
    let h = hits.clone();
    let app = App::new().window(
        Window::new("Field", move || {
            let (h, hw) = (h.clone(), h.clone());
            Column::new()
                .padding(12.0)
                .gap(6.0)
                .child(
                    Button::new("Window OK")
                        .role(ButtonRole::Default)
                        .on_click(move || hw.borrow_mut().push("window ok")),
                )
                .child(Button::new("Rename").on_click(move || {
                    let h = h.clone();
                    let _ = show_modal_overlay(OverlayPlacement::Center, move || {
                        let (hs, hd) = (h.clone(), h.clone());
                        Column::new()
                            .gap(6.0)
                            .child(
                                TextInput::new()
                                    .placeholder("new name")
                                    .on_submit(move || hs.borrow_mut().push("submitted")),
                            )
                            .child(
                                Button::new("Dialog OK")
                                    .role(ButtonRole::Default)
                                    .on_click(move || hd.borrow_mut().push("dialog ok")),
                            )
                            .into()
                    });
                }))
                .into()
        })
        .size(360.0, 320.0),
    );
    let mut driver = boot(app);
    driver.perform(find_text(&driver, "Rename"), NativeAction::Click);
    driver.pump(SETTLE);
    let field = placeholder_input(&driver, "new name");
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(field));
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(*hits.borrow(), ["submitted", "dialog ok"]);
}

/// One key, one owner: Return in a field whose submit handler opens a
/// confirmation overlay submits, and neither the overlay's default nor
/// the window's fires on the same press.
fn a_submit_that_opens_a_modal_overlay_owns_its_return() {
    let hits = Hits::default();
    let h = hits.clone();
    let app = App::new().window(
        Window::new("Submit", move || {
            let (h, hw) = (h.clone(), h.clone());
            Column::new()
                .padding(12.0)
                .gap(6.0)
                .child(TextInput::new().placeholder("name").on_submit(move || {
                    h.borrow_mut().push("submitted");
                    open_dialog(&h);
                }))
                .child(
                    Button::new("Window OK")
                        .role(ButtonRole::Default)
                        .on_click(move || hw.borrow_mut().push("window ok")),
                )
                .into()
        })
        .size(360.0, 320.0),
    );
    let mut driver = boot(app);
    let input = placeholder_input(&driver, "name");
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(*hits.borrow(), ["submitted"]);
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(*hits.borrow(), ["submitted", "dialog ok"]);
}

/// One key, one owner, for a number input too: Return commits the typed
/// value, and a `ValueChanged` handler that opens a confirmation overlay
/// takes the key with it, so the window's default button behind the new
/// overlay does not fire (the modal scope is read again after the
/// commit).
fn a_number_commit_that_opens_a_modal_overlay_owns_its_return() {
    let hits = Hits::default();
    let h = hits.clone();
    let app = App::new().window(
        Window::new("Number", move || {
            let (h, ha) = (h.clone(), h.clone());
            let opened = Rc::new(std::cell::Cell::new(false));
            Column::new()
                .padding(12.0)
                .gap(6.0)
                .child(NumberInput::new(0.0, 100.0).step(0.5).on_change(move |_| {
                    h.borrow_mut().push("changed");
                    if !opened.replace(true) {
                        open_dialog(&h);
                    }
                }))
                .child(
                    Button::new("Apply")
                        .role(ButtonRole::Default)
                        .on_click(move || ha.borrow_mut().push("apply")),
                )
                .into()
        })
        .size(360.0, 320.0),
    );
    let mut driver = boot(app);
    let number = all_of(&driver, WidgetKind::NumberInput)[0];
    driver.perform(number, NativeAction::Focus);
    driver.pump(SETTLE);
    press(&mut driver, Key::Character('a'), Modifiers::CONTROL);
    for c in "42.5".chars() {
        press(&mut driver, Key::Character(c), Modifiers::NONE);
    }
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(*hits.borrow(), ["changed"], "only the commit ran");
}

/// Shift-F10 asks for the focused widget's own context menu, but not for
/// one behind a modal overlay: the button that opened the dialog asks for
/// nothing while it is up.
fn shift_f10_asks_for_no_context_menu_behind_a_modal_overlay() {
    let hits = Hits::default();
    let h = hits.clone();
    let app = App::new().window(
        Window::new("Menu", move || {
            let h = h.clone();
            Button::new("Open")
                .context_menu(|| Menu::new("").item(MenuItem::new("Rename", || {})))
                .on_click(move || {
                    h.borrow_mut().push("open");
                    open_dialog(&h);
                })
                .into()
        })
        .size(360.0, 320.0),
    );
    let mut driver = boot(app);
    let open = find_text(&driver, "Open");
    driver.perform(open, NativeAction::Focus);
    driver.pump(SETTLE);
    // GNOME: Return clicks the focused button, which opens the dialog.
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(*hits.borrow(), ["open"]);
    assert_ne!(driver.focused(), Some(open), "the dialog has the focus");
    driver.clear_events();
    press(&mut driver, Key::F(10), Modifiers::SHIFT);
    let asked: Vec<_> = driver
        .events()
        .into_iter()
        .filter(|e| matches!(e, Event::ContextMenuRequested { .. }))
        .collect();
    assert!(asked.is_empty(), "{asked:?}");
}

fn key_equivalents_click_their_buttons() {
    let mut driver = boot(dialog());
    let save = find_text(&driver, "Save");
    press(&mut driver, Key::Character('s'), Modifiers::CONTROL);
    assert_eq!(clicks(&driver), [save]);
    // Not without the modifier, and not with another one.
    press(&mut driver, Key::Character('s'), Modifiers::NONE);
    press(
        &mut driver,
        Key::Character('s'),
        Modifiers::CONTROL | Modifiers::SHIFT,
    );
    assert_eq!(clicks(&driver), [save]);
}

/// A drawn button (a surface) with Ctrl-Return.
fn send_button(hits: &Hits, hit: &'static str) -> Button {
    let hits = hits.clone();
    Button::new("Send")
        .control_style(ControlStyle::Themed)
        .shortcut(Shortcut::new(Key::Enter, Modifiers::CONTROL))
        .on_click(move || hits.borrow_mut().push(hit))
}

/// `Capabilities::surface_key_equivalents`, with real keys: Ctrl-Return in
/// a focused text area clicks the drawn button once and types nothing.
/// Return and Shift-Return stay the text area's newline, and so does
/// Ctrl-Return while the button is disabled or hidden.
fn a_surface_shortcut_is_pressed_from_a_focused_text_area() {
    let hits = Hits::default();
    let h = hits.clone();
    let mut driver = boot(
        App::new().window(
            Window::new("Note", move || {
                let stage = signal(0);
                Column::new()
                    .padding(12.0)
                    .gap(6.0)
                    .child(TextArea::new().height(120.0))
                    .child(
                        send_button(&h, "send")
                            .enabled(move || stage.get() != 1)
                            .hidden(move || stage.get() == 2),
                    )
                    .child(Button::new("Next").on_click(move || stage.update(|s| *s += 1)))
                    .into()
            })
            .size(360.0, 300.0),
        ),
    );
    let area = all_of(&driver, WidgetKind::TextArea)[0];
    assert_eq!(all_of(&driver, WidgetKind::Surface).len(), 1, "drawn");
    let focus = |driver: &mut GtkTestDriver| {
        driver.perform(area, NativeAction::Focus);
        driver.pump(SETTLE);
        assert_eq!(driver.focused(), Some(area));
    };
    focus(&mut driver);
    press(&mut driver, Key::Character('h'), Modifiers::NONE);
    press(&mut driver, Key::Character('i'), Modifiers::NONE);
    press(&mut driver, Key::Enter, Modifiers::CONTROL);
    assert_eq!(*hits.borrow(), ["send"]);
    assert_eq!(text_of(&driver, area), "hi", "the shortcut is not typed");
    press(&mut driver, Key::Enter, Modifiers::NONE);
    press(&mut driver, Key::Enter, Modifiers::SHIFT);
    assert_eq!(text_of(&driver, area), "hi\n\n");
    let next = find_text(&driver, "Next");
    for (state, text) in [("disabled", "hi\n\n\n"), ("hidden", "hi\n\n\n\n")] {
        driver.perform(next, NativeAction::Click);
        focus(&mut driver);
        press(&mut driver, Key::Enter, Modifiers::CONTROL);
        assert_eq!(text_of(&driver, area), text, "{state}: the text area's");
    }
    assert_eq!(*hits.borrow(), ["send"], "clicked once in all");
}

/// Two windows with the same shortcut: a press clicks only the button of
/// the window it is pressed in.
fn a_surface_shortcut_is_its_own_windows() {
    let hits = Hits::default();
    let (one, two) = (hits.clone(), hits.clone());
    let window = |title, hits: Hits, hit| {
        Window::new(title, move || {
            Column::new()
                .padding(12.0)
                .child(send_button(&hits, hit))
                .into()
        })
    };
    let mut driver = boot(
        App::new()
            .window(window("One", one, "one").size(640.0, 480.0))
            .window(window("Two", two, "two").size(200.0, 120.0)),
    );
    assert_eq!(all_of(&driver, WidgetKind::Surface).len(), 2, "drawn");
    for (id, all) in [(WindowId(2), &["two"][..]), (MAIN, &["two", "one"][..])] {
        // The keys go to the active window: switch as a window manager does.
        driver.activate_window(id);
        let native = driver.window(id).unwrap();
        for _ in 0..40 {
            driver.pump(Duration::from_millis(50));
            if native.is_active() {
                break;
            }
        }
        assert!(native.is_active(), "{id:?} never became active");
        driver.key_press(id, Key::Enter, Modifiers::CONTROL);
        driver.pump(SETTLE);
        assert_eq!(*hits.borrow(), all);
    }
}

/// A focused text input consumes typing and editing shortcuts, so a key
/// equivalent on the same keys does not fire.
fn a_text_input_keeps_its_editing_keys() {
    let app = || {
        App::new().window(
            Window::new("Edit", || {
                Column::new()
                    .padding(12.0)
                    .gap(6.0)
                    .child(TextInput::new().placeholder("field"))
                    .child(
                        Button::new("A")
                            .shortcut(Shortcut::new(Key::Character('a'), Modifiers::NONE)),
                    )
                    .child(Button::new("Select all").shortcut(Shortcut::primary('a')))
                    .into()
            })
            .size(320.0, 200.0),
        )
    };
    let mut driver = boot(app());
    let input = placeholder_input(&driver, "field");
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    press(&mut driver, Key::Character('a'), Modifiers::NONE);
    press(&mut driver, Key::Character('a'), Modifiers::CONTROL);
    assert!(clicks(&driver).is_empty(), "{:?}", driver.events());
    assert_eq!(text_of(&driver, input), "a");
}

fn focusable_surface_reports_keys_and_space_clicks() {
    let app = || {
        App::new().window(
            Window::new("Surface", || {
                Column::new()
                    .padding(12.0)
                    .child(
                        Surface::new()
                            .width(80.0)
                            .height(40.0)
                            .a11y_label("Tile")
                            .on_click(|| {})
                            .on_key_down(|_, _| {}),
                    )
                    .into()
            })
            .size(200.0, 120.0),
        )
    };
    let mut driver = boot(app());
    let surface = all_of(&driver, WidgetKind::Surface)[0];
    driver.tab(MAIN, true);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(surface));
    driver.clear_events();
    press(&mut driver, Key::ArrowLeft, Modifiers::NONE);
    press(&mut driver, Key::Character('x'), Modifiers::SHIFT);
    press(&mut driver, Key::Space, Modifiers::NONE);
    let keys: Vec<(Key, Modifiers)> = driver
        .events()
        .into_iter()
        .filter_map(|e| match e {
            Event::KeyDown { id, key, modifiers } if id == surface => Some((key, modifiers)),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        [
            (Key::ArrowLeft, Modifiers::NONE),
            (Key::Character('x'), Modifiers::SHIFT),
            (Key::Space, Modifiers::NONE),
        ]
    );
    assert_eq!(clicks(&driver), [surface]);
}

/// GTK's own default widget follows the default-role button, so the theme
/// draws it as the default.
fn the_default_button_is_the_window_default_widget() {
    let driver = boot(dialog());
    let ok = driver.native_widget(find_text(&driver, "OK")).unwrap();
    let window = driver.window(MAIN).unwrap();
    assert_eq!(window.default_widget(), Some(ok.clone()));
    assert!(ok.has_css_class("suggested-action"));
}

fn tooltips_styles_and_sizes_reach_the_widgets() {
    let app = || {
        App::new().window(
            Window::new("Styles", || {
                Column::new()
                    .padding(12.0)
                    .gap(6.0)
                    .child(Button::new("Tip").tooltip("More about tips"))
                    .child(Button::new("Go").button_style(ButtonStyle::Prominent))
                    .child(Button::new("Bare").button_style(ButtonStyle::Plain))
                    .child(Button::new("Web").button_style(ButtonStyle::Link))
                    .child(Button::new("Small").control_size(ControlSize::Small))
                    .child(Button::new("Large").control_size(ControlSize::Large))
                    .into()
            })
            .size(320.0, 320.0),
        )
    };
    let driver = boot(app());
    let native = |text: &str| driver.native_widget(find_text(&driver, text)).unwrap();
    assert_eq!(
        native("Tip").tooltip_text().as_deref(),
        Some("More about tips")
    );
    assert!(native("Go").has_css_class("suggested-action"));
    assert!(native("Bare").has_css_class("flat"));
    assert!(native("Web").has_css_class("link"));
    assert!(native("Small").has_css_class("alu-size-small"));
    assert!(native("Large").has_css_class("alu-size-large"));
    // The size classes change GTK's own minimum height.
    let height = |text: &str| {
        driver
            .minimum_size(find_text(&driver, text))
            .unwrap()
            .height
    };
    assert!(height("Small") < height("Tip"), "small is smaller");
    assert!(height("Large") > height("Tip"), "large is larger");
    assert!(driver.allocation_mismatches().is_empty());
}

fn labels_truncate_limit_lines_and_select() {
    let long = "A long line of text that cannot fit in the narrow window at all";
    let app = move || {
        App::new().window(
            Window::new("Labels", move || {
                Column::new()
                    .padding(12.0)
                    .gap(6.0)
                    .child(Text::new(long).truncation(Truncation::Middle))
                    .child(
                        Text::new(long)
                            .wrap()
                            .line_limit(2)
                            .truncation(Truncation::End),
                    )
                    .child(Text::new("copy me").selectable(true))
                    .into()
            })
            .size(160.0, 200.0),
        )
    };
    let driver = boot(app());
    let labels: Vec<gtk4::Label> = all_of(&driver, WidgetKind::Label)
        .into_iter()
        .map(|id| driver.native_widget(id).unwrap().downcast().unwrap())
        .collect();
    assert_eq!(labels[0].ellipsize(), gtk4::pango::EllipsizeMode::Middle);
    assert!(labels[0].layout().is_ellipsized());
    assert!(labels[1].wraps());
    assert_eq!(labels[1].lines(), 2);
    assert_eq!(labels[1].ellipsize(), gtk4::pango::EllipsizeMode::End);
    assert!(labels[1].layout().line_count() <= 2);
    assert!(labels[2].is_selectable());
    assert!(!labels[0].is_selectable());
}

fn accessible_names_and_roles_reach_gtk() {
    let app = || {
        App::new().window(
            Window::new("A11y", || {
                Column::new()
                    .padding(12.0)
                    .gap(6.0)
                    .child(Button::new("×").a11y_label("Close").a11y_help("Closes it"))
                    .child(
                        Surface::new()
                            .width(40.0)
                            .height(40.0)
                            .on_click(|| {})
                            .a11y_label("Tile"),
                    )
                    .child(
                        Surface::new()
                            .width(40.0)
                            .height(40.0)
                            .a11y_role(AccessibilityRole::Checkbox)
                            .a11y_label("Custom"),
                    )
                    .child(TextInput::new().test_id("name-field").a11y_label("Name"))
                    .into()
            })
            .size(240.0, 260.0),
        )
    };
    let driver = boot(app());
    let close = find_text(&driver, "×");
    let snapshot = driver.snapshot(close).unwrap();
    assert_eq!(snapshot.a11y_label.as_deref(), Some("Close"));
    let surfaces = all_of(&driver, WidgetKind::Surface);
    let role = |id| driver.native_widget(id).unwrap().accessible_role();
    assert_eq!(role(surfaces[0]), gtk4::AccessibleRole::Button);
    assert_eq!(role(surfaces[1]), gtk4::AccessibleRole::Checkbox);
    let input = all_of(&driver, WidgetKind::TextInput)[0];
    assert_eq!(
        driver.native_widget(input).unwrap().widget_name(),
        "name-field"
    );
}

/// The metrics come from real GTK widgets: every control's default height
/// is at least GTK's minimum, and the size classes order them.
fn metrics_are_measured_from_gtk_widgets() {
    let driver = boot(apps::plain());
    let table = driver.control_metrics();
    assert!(!table.is_empty());
    let lookup = |kind: WidgetKind, size: ControlSize| {
        table
            .iter()
            .find(|(k, s, _)| *k == kind && *s == size)
            .map(|(.., m)| *m)
            .unwrap_or_else(|| panic!("no metrics for {kind:?} {size:?}"))
    };
    for kind in [
        WidgetKind::Button,
        WidgetKind::TextInput,
        WidgetKind::SecureInput,
        WidgetKind::NumberInput,
        WidgetKind::Select,
    ] {
        let regular = lookup(kind, ControlSize::Regular);
        let small = lookup(kind, ControlSize::Small);
        let large = lookup(kind, ControlSize::Large);
        let h = |m: aluminium_core::metrics::ControlMetrics| m.default_height.unwrap_or(0.0);
        assert!(h(small) < h(regular) && h(regular) < h(large), "{kind:?}");
    }
}

/// The follow-up to wave 1: no control is allocated less than GTK's own
/// minimum for it (which would make GTK clip it, or warn).
fn every_control_is_allocated_at_least_its_gtk_minimum() {
    for (name, app) in [
        ("gallery", apps::gallery as fn() -> App),
        ("form", apps::form),
        ("dialog", dialog),
        ("rows", rows),
    ] {
        let driver = boot(app());
        let mut below = Vec::new();
        for (id, kind) in driver.widgets() {
            if matches!(
                kind,
                WidgetKind::Label | WidgetKind::Surface | WidgetKind::Image | WidgetKind::Scroll
            ) {
                continue;
            }
            let (Some(alloc), Some(min)) = (driver.allocation(id), driver.minimum_size(id)) else {
                continue;
            };
            if alloc.width < min.width || alloc.height < min.height {
                below.push(format!(
                    "{id} {kind:?}: {}x{} < {}x{}",
                    alloc.width, alloc.height, min.width, min.height
                ));
            }
        }
        assert!(below.is_empty(), "{name}: {below:#?}");
    }
}

/// The driver's scale hook reports through the backend's scale path: one
/// `WindowScaleChanged` per change, none for a repeat.
fn a_simulated_scale_is_reported_once() {
    let mut driver = boot(apps::form());
    driver.clear_events();
    driver.simulate_scale(MAIN, 1.5);
    driver.simulate_scale(MAIN, 1.5);
    driver.pump(SETTLE);
    let reports: Vec<f32> = driver
        .events()
        .into_iter()
        .filter_map(|e| match e {
            Event::WindowScaleChanged { window, scale } if window == MAIN => Some(scale),
            _ => None,
        })
        .collect();
    assert_eq!(reports, [1.5]);
    assert_eq!(driver.scale(MAIN), Some(1.5));
    assert!(driver.allocation_mismatches().is_empty());
}

/// The readback hooks read GTK's widgets, not the props the core sent.
fn readbacks_come_from_the_native_controls() {
    let app = || {
        App::new().window(
            Window::new("Readback", || {
                Column::new()
                    .padding(12.0)
                    .gap(6.0)
                    .child(Text::new("plain"))
                    .child(
                        Text::new("cut")
                            .truncation(Truncation::Middle)
                            .selectable(true),
                    )
                    .child(Text::new("two lines").wrap().line_limit(2))
                    .child(
                        Button::new("OK")
                            .role(ButtonRole::Default)
                            .button_style(ButtonStyle::Prominent)
                            .tooltip("Confirm")
                            .control_size(ControlSize::Large),
                    )
                    .child(Button::new("Default only").role(ButtonRole::Default))
                    .child(Button::new("Bare").button_style(ButtonStyle::Plain))
                    .child(TextInput::new().control_size(ControlSize::Small))
                    .into()
            })
            .size(320.0, 320.0),
        )
    };
    let driver = boot(app());
    let plain = find_text(&driver, "plain");
    let cut = find_text(&driver, "cut");
    let two = find_text(&driver, "two lines");
    let ok = find_text(&driver, "OK");
    assert_eq!(driver.truncation(plain), Some(Truncation::None));
    assert_eq!(driver.truncation(cut), Some(Truncation::Middle));
    assert_eq!(driver.selectable(cut), Some(true));
    assert_eq!(driver.selectable(plain), Some(false));
    assert_eq!(driver.line_limit(plain), Some(0));
    assert_eq!(driver.line_limit(two), Some(2));
    assert_eq!(driver.truncation(ok), None, "not a label");
    assert_eq!(driver.tooltip(ok).as_deref(), Some("Confirm"));
    assert_eq!(driver.tooltip(plain), None);
    assert_eq!(driver.button_style(ok), Some(ButtonStyle::Prominent));
    assert_eq!(
        driver.button_style(find_text(&driver, "Default only")),
        Some(ButtonStyle::Bordered),
        "the default button is drawn suggested, but its style is bordered"
    );
    assert_eq!(
        driver.button_style(find_text(&driver, "Bare")),
        Some(ButtonStyle::Plain)
    );
    assert_eq!(driver.button_style(plain), None);
    assert_eq!(driver.control_size(ok), Some(ControlSize::Large));
    let input = all_of(&driver, WidgetKind::TextInput)[0];
    assert_eq!(driver.control_size(input), Some(ControlSize::Small));
    assert_eq!(driver.control_size(plain), None);
}

/// Scripted panels complete in order, from the main loop, exactly once;
/// with nothing armed a panel is cancelled.
fn scripted_file_dialogs_respond_in_order() {
    let mut driver = boot(apps::file_dialog());
    driver
        .respond_to_next_file_dialog(Some(vec!["/tmp/a.png".into(), "/tmp/b.png".into()]))
        .unwrap();
    driver.respond_to_next_file_dialog(None).unwrap();
    let open = find_text(&driver, "Open…");
    let mut results = Vec::new();
    for _ in 0..3 {
        driver.perform(open, NativeAction::Click);
        driver.pump(SETTLE);
        let label = all_of(&driver, WidgetKind::Label)[0];
        results.push(text_of(&driver, label));
    }
    assert_eq!(
        results,
        ["result /tmp/a.png", "result cancelled", "result cancelled"]
    );
    let completions = driver
        .events()
        .into_iter()
        .filter(|e| matches!(e, Event::FileDialogFinished(_)))
        .count();
    assert_eq!(completions, 3);
    assert_eq!(driver.open_file_dialogs(), 0);
}

/// A driver click is a real click at the widget's centre, but it puts the
/// pointer back afterwards, so it does not leave the widget hovered.
fn a_driver_click_leaves_the_pointer_where_it_was() {
    let app = || {
        App::new().window(
            Window::new("Hover", || {
                let hovered = signal(false);
                let clicks = signal(0u32);
                Column::new()
                    .padding(12.0)
                    .gap(6.0)
                    .child(
                        Surface::new()
                            .width(80.0)
                            .height(40.0)
                            .a11y_label("Card")
                            .on_hover(move |h| hovered.set(h))
                            .on_click(move || clicks.update(|c| *c += 1)),
                    )
                    .child(Text::dynamic(move || {
                        format!("clicks {} hovered {}", clicks.get(), hovered.get())
                    }))
                    .into()
            })
            .size(240.0, 160.0),
        )
    };
    let mut driver = boot(app());
    let surface = all_of(&driver, WidgetKind::Surface)[0];
    let label = all_of(&driver, WidgetKind::Label)[0];
    assert_eq!(text_of(&driver, label), "clicks 0 hovered false");
    driver.perform(surface, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(text_of(&driver, label), "clicks 1 hovered false");
}

/// `Borderless`: a plain entry takes the theme's `.flat` class (no frame
/// or background, the focus outline kept); a plain text area has no frame
/// and its view paints no background. An entry without it is not flat.
fn borderless_text_editors_draw_no_frame() {
    let app = App::new().window(Window::new("Plain", || {
        Column::new()
            .padding(12.0)
            .gap(6.0)
            .child(
                TextInput::new()
                    .borderless()
                    .placeholder("Title")
                    .control_style(ControlStyle::Native),
            )
            .child(
                SecureInput::new()
                    .placeholder("Secret")
                    .control_style(ControlStyle::Native),
            )
            .child(TextArea::new().borderless())
            .into()
    }));
    let driver = boot(app);
    let title = placeholder_input(&driver, "Title");
    let secret = all_of(&driver, WidgetKind::SecureInput)[0];
    let area = all_of(&driver, WidgetKind::TextArea)[0];
    let check = |driver: &GtkTestDriver, plain: bool, step: &str| {
        let entry = driver.native_widget(title).unwrap();
        assert_eq!(entry.has_css_class("flat"), plain, "{step}: flat entry");
        let scrolled = driver
            .native_widget(area)
            .unwrap()
            .downcast::<gtk4::ScrolledWindow>()
            .expect("a scrolled window");
        assert_eq!(scrolled.has_frame(), !plain, "{step}: text area frame");
        let view = scrolled.child().expect("the text view");
        assert_eq!(
            view.has_css_class("alu-plain"),
            plain,
            "{step}: view background"
        );
    };
    check(&driver, true, "built borderless");
    assert!(
        !driver.native_widget(secret).unwrap().has_css_class("flat"),
        "an entry without the prop keeps its frame"
    );
}

/// Return on a focused header-bar toolbar button activates it; once its
/// action has opened a modal overlay, the next Return is the overlay's
/// (its default), not the toolbar button's again: the focus is in the
/// dialog, and modal scope comes before native chrome (Astra round 2).
fn a_toolbar_button_that_opens_a_modal_overlay_hands_return_to_it() {
    use aluminium_core::view::{Toolbar, ToolbarItem};
    let hits = Hits::default();
    let h = hits.clone();
    let app = App::new().window(
        Window::new("Review", || Text::new("content").into())
            .size(700.0, 380.0)
            .toolbar(move || {
                let h = h.clone();
                Toolbar::new().item(ToolbarItem::button("Open").on_action(move || {
                    h.borrow_mut().push("toolbar");
                    if h.borrow().len() == 1 {
                        open_dialog(&h);
                    }
                }))
            }),
    );
    let mut driver = boot(app);
    let (_, button) = driver
        .toolbar_widgets(MAIN)
        .into_iter()
        .next()
        .expect("the toolbar item");
    let button = button.expect("a native toolbar button");
    assert!(button.grab_focus());
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(*hits.borrow(), ["toolbar"]);
    assert!(!button.has_focus(), "the dialog has the focus");
    let _dialog = find_text(&driver, "Dialog Cancel");
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(*hits.borrow(), ["toolbar", "dialog ok"]);
}

/// The header bar is behind a dialog too: its buttons take no focus, and Tab
/// and Shift-Tab, from nowhere too, go to the dialog's own stops.
fn tab_from_the_header_bar_goes_into_the_dialog() {
    use aluminium_core::view::{Toolbar, ToolbarItem};
    let hits = Hits::default();
    let h = hits.clone();
    let app = App::new().window(
        Window::new("Review", || Button::new("Content").into())
            .size(700.0, 380.0)
            .toolbar(move || {
                let h = h.clone();
                Toolbar::new()
                    .item(ToolbarItem::button("Open").on_action(move || open_dialog(&h)))
                    .item(ToolbarItem::button("Other").on_action(|| {}))
            }),
    );
    let mut driver = boot(app);
    let widgets = driver.toolbar_widgets(MAIN).into_iter();
    let buttons: Vec<_> = widgets.filter_map(|(_, button)| button).collect();
    assert_eq!(buttons.len(), 2);
    assert!(buttons[0].grab_focus());
    press(&mut driver, Key::Enter, Modifiers::NONE);
    let text = |driver: &GtkTestDriver| {
        let focus = buttons[0].root().and_then(|root| root.focus());
        let dialog = ["Dialog OK", "Dialog Cancel"].into_iter();
        let mut dialog = dialog.filter(|t| {
            // The themed one's text is a label in the surface with the focus.
            let mut up = driver.native_widget(find_text(driver, t));
            while let Some(widget) = up {
                if Some(&widget) == focus.as_ref() {
                    return true;
                }
                up = widget.parent().filter(|w| !w.is::<gtk4::Window>());
            }
            false
        });
        dialog
            .next()
            .map(str::to_owned)
            .unwrap_or(format!("{focus:?}"))
    };
    for from in [None, Some(0), Some(1)] {
        for (forward, expected) in [(true, "Dialog OK"), (false, "Dialog Cancel")] {
            match from {
                Some(i) => assert!(!buttons[i].grab_focus(), "button {i}"),
                None => gtk4::prelude::RootExt::set_focus(
                    &buttons[0].root().unwrap(),
                    None::<&gtk4::Widget>,
                ),
            }
            driver.pump(std::time::Duration::from_millis(50));
            driver.tab(MAIN, forward);
            driver.pump(std::time::Duration::from_millis(100));
            assert_eq!(text(&driver), expected, "from {from:?}, forward {forward}");
        }
    }
    assert!(hits.borrow().is_empty());
}

/// `GtkBackend::capabilities` is what the backend declares. Whether the
/// desktop has status items is found out at the start.
fn the_capabilities_known_before_the_start_are_those_declared() {
    let app = App::new().window(Window::new("Caps", || Text::new("x").into()));
    let driver = GtkTestDriver::new(app).expect("GTK starts");
    let declared = driver.core().capabilities();
    let known = aluminium_gtk::GtkBackend::capabilities();
    assert!(!known.status_items, "not known before the start");
    assert_eq!(declared.status_items, driver.status_items_supported());
    // Everything else was right all along.
    let mut rest = declared;
    rest.status_items = false;
    assert_eq!(rest, known);
}
