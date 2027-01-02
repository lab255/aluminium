//! Alerts, file dialogs, pointer events, animation transactions, the
//! presentation primitives (Shape, surface shadow, opacity and corner
//! radii) and the environment, through the headless reference backend.

mod common;
use aluminium_core::components::shell::{AlertAction, Dialog};
use aluminium_core::headless::AnimatedValue;
use aluminium_core::{
    AnimationCurve, ColorValue, CornerRadii, CursorKind, Environment, FileDialogKind,
    FileDialogOptions, PathCommand, PointerButton, PointerEvent, PointerMask, PointerPhase, Prop,
    Shadow, ShapePath, Size, Stroke, WidgetId,
};
use common::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

fn two_windows(second: impl Fn() -> View + 'static) -> HeadlessUi {
    HeadlessUi::new(
        App::new()
            .window(Window::new("One", || Text::new("1").into()).size(400.0, 300.0))
            .window(Window::new("Two", second).size(400.0, 300.0)),
    )
}

// ---- alerts ---------------------------------------------------------------

type Answers = Rc<RefCell<Vec<Option<usize>>>>;

fn alert_button(answers: &Answers, options: impl Fn() -> AlertOptions + 'static) -> View {
    let answers = answers.clone();
    Button::new("Ask")
        .on_click(move || {
            let answers = answers.clone();
            show_alert(options(), move |button| answers.borrow_mut().push(button));
        })
        .into()
}

#[test]
fn an_alerts_completion_reaches_its_callback_exactly_once() {
    let answers: Answers = Rc::default();
    let a = answers.clone();
    let mut ui = app(move || {
        alert_button(&a, || {
            AlertOptions::new("Delete the file?")
                .message("This cannot be undone.")
                .style(AlertStyle::Warning)
                .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                .button(AlertButton::new("Cancel").role(ButtonRole::Cancel))
        })
    });
    ui.click("Ask");
    let (id, alert) = ui.only_alert();
    assert_eq!(alert.window, Some(WindowId(1)));
    assert_eq!(alert.title, "Delete the file?");
    assert_eq!(alert.message, "This cannot be undone.");
    assert_eq!(alert.style, AlertStyle::Warning);
    // An alert with a window is modal to that window only by default
    // (wave 5 B2's modality rule).
    assert_eq!(alert.behavior, AlertBehavior::Block);
    let titles: Vec<&str> = alert.buttons.iter().map(|b| b.title.as_str()).collect();
    assert_eq!(titles, ["Delete", "Cancel"]);
    assert_eq!(alert.buttons[0].role, ButtonRole::Destructive);

    ui.complete_alert(id, Some(1));
    assert_eq!(*answers.borrow(), [Some(1)]);
    assert!(ui.alerts.is_empty());
    // A duplicate report from a misbehaving backend runs nothing.
    assert_eq!(
        ui.deliver(Event::AlertCompleted {
            id,
            button: Some(0),
            suppressed: false
        }),
        0
    );
    assert_eq!(*answers.borrow(), [Some(1)]);
}

/// WS-1D2 (coordinator ruling): Escape on an alert with a Cancel-role
/// button returns that button, on every backend and in the reference;
/// Return returns the Default-role button.
#[test]
fn escape_on_an_alert_returns_its_cancel_button_and_return_its_default() {
    use aluminium_core::inspect::{AlertResponse, BackendTestDriver};
    let answers: Answers = Rc::default();
    let a = answers.clone();
    let mut ui = app(move || {
        alert_button(&a, || {
            AlertOptions::new("Save changes?")
                .button(AlertButton::new("Cancel").role(ButtonRole::Cancel))
                .button(AlertButton::new("OK").role(ButtonRole::Default))
        })
    });
    ui.click("Ask");
    let (id, _) = ui.only_alert();
    assert_eq!(ui.alert_button_for_key(id, Key::Escape), Some(0));
    assert_eq!(ui.alert_button_for_key(id, Key::Enter), Some(1));
    assert!(ui.press_alert_key(id, Key::Escape));
    ui.click("Ask");
    let (id, _) = ui.only_alert();
    assert!(ui.press_alert_key(id, Key::Enter));
    ui.click("Ask");
    let (id, _) = ui.only_alert();
    ui.dismiss_alert(id);
    // Through the driver too: an armed Dismiss is Escape.
    ui.respond_to_next_alert(AlertResponse::Dismiss).unwrap();
    ui.click("Ask");
    assert!(ui.alerts.is_empty());
    assert_eq!(
        *answers.borrow(),
        [Some(0), Some(1), Some(0), Some(0)],
        "Escape and Dismiss choose Cancel; Return chooses OK"
    );
}

/// Without a Cancel-role button, Escape closes the alert with no button
/// (`None`), and Return without a Default-role button leaves it up.
#[test]
fn escape_on_an_alert_without_a_cancel_button_returns_none() {
    let answers: Answers = Rc::default();
    let a = answers.clone();
    let mut ui = app(move || {
        alert_button(&a, || {
            AlertOptions::new("Delete?")
                .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                .button(AlertButton::new("Keep"))
        })
    });
    ui.click("Ask");
    let (id, _) = ui.only_alert();
    assert!(!ui.press_alert_key(id, Key::Enter), "no default button");
    assert!(!ui.press_alert_key(id, Key::Tab), "not an alert key");
    assert_eq!(ui.alerts.len(), 1, "still up");
    assert!(ui.press_alert_key(id, Key::Escape));
    assert_eq!(*answers.borrow(), [None]);
}

/// An armed key takes the same path as a pressed one: Return on an alert
/// without a default button leaves it up whether it is pressed directly
/// or armed through the driver.
#[test]
fn an_armed_alert_key_agrees_with_a_pressed_one() {
    use aluminium_core::inspect::{AlertResponse, BackendTestDriver};
    let answers: Answers = Rc::default();
    let a = answers.clone();
    let mut ui = app(move || {
        alert_button(&a, || {
            AlertOptions::new("Delete?")
                .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                .button(AlertButton::new("Keep"))
        })
    });
    ui.respond_to_next_alert(AlertResponse::Key(Key::Enter))
        .unwrap();
    ui.click("Ask");
    assert_eq!(ui.alerts.len(), 1, "Return without a default leaves it up");
    assert!(answers.borrow().is_empty());
    ui.respond_to_next_alert(AlertResponse::Key(Key::Escape))
        .unwrap();
    assert_eq!(ui.alerts.len(), 0);
    assert_eq!(*answers.borrow(), [None]);
}

#[test]
fn an_alert_closed_without_a_button_reports_none() {
    let answers: Answers = Rc::default();
    let a = answers.clone();
    let mut ui = app(move || alert_button(&a, || AlertOptions::new("Hi")));
    ui.click("Ask");
    let (id, alert) = ui.only_alert();
    // No buttons given: the core adds a default OK.
    assert_eq!(alert.buttons.len(), 1);
    assert_eq!(alert.buttons[0].title, "OK");
    assert_eq!(alert.buttons[0].role, ButtonRole::Default);
    ui.complete_alert(id, None);
    assert_eq!(*answers.borrow(), [None]);
}

#[test]
fn an_out_of_range_button_from_the_backend_reads_as_none() {
    let answers: Answers = Rc::default();
    let a = answers.clone();
    let mut ui = app(move || alert_button(&a, || AlertOptions::new("Hi")));
    ui.click("Ask");
    let (id, _) = ui.only_alert();
    ui.alerts.clear();
    ui.deliver(Event::AlertCompleted {
        id,
        button: Some(7),
        suppressed: false,
    });
    assert_eq!(*answers.borrow(), [None]);
}

#[test]
fn closing_an_alerts_window_first_drops_the_callback_without_a_panic() {
    // The callback owns a token; a weak handle tells whether it was dropped.
    let held: Rc<RefCell<std::rc::Weak<()>>> = Rc::default();
    let ran = Rc::new(Cell::new(false));
    let (h, r) = (held.clone(), ran.clone());
    let mut ui = two_windows(move || {
        let (h, r) = (h.clone(), r.clone());
        Button::new("Ask")
            .on_click(move || {
                let token = Rc::new(());
                *h.borrow_mut() = Rc::downgrade(&token);
                let r = r.clone();
                show_alert(
                    AlertOptions::new("Sheet").behavior(AlertBehavior::Block),
                    move |_| {
                        let _keep = &token;
                        r.set(true);
                    },
                );
            })
            .into()
    });
    ui.click("Ask");
    let (id, alert) = ui.only_alert();
    assert_eq!(alert.window, Some(WindowId(2)));
    assert_eq!(alert.behavior, AlertBehavior::Block);
    assert!(
        held.borrow().upgrade().is_some(),
        "the core holds the callback"
    );

    ui.request_close(WindowId(2));
    assert!(!ui.windows[&WindowId(2)].open);
    assert!(ui.alerts.is_empty(), "the alert closed with its window");
    assert!(
        held.borrow().upgrade().is_none(),
        "the callback was dropped when its window closed"
    );
    // The backend's late completion is ignored.
    assert_eq!(
        ui.deliver(Event::AlertCompleted {
            id,
            button: Some(0),
            suppressed: false
        }),
        0
    );
    assert!(!ran.get());
}

#[test]
fn alerts_get_distinct_ids_and_complete_independently() {
    let answers: Answers = Rc::default();
    let a = answers.clone();
    let mut ui = app(move || alert_button(&a, || AlertOptions::new("Hi")));
    ui.click("Ask");
    ui.click("Ask");
    let mut ids: Vec<u64> = ui.alerts.keys().copied().collect();
    ids.sort();
    assert_eq!(ids.len(), 2);
    // The callbacks are routed by id, whatever order a backend reports in
    // (raw events: the user can only answer the front alert).
    ui.alerts.clear();
    ui.deliver(Event::AlertCompleted {
        id: ids[1],
        button: Some(0),
        suppressed: false,
    });
    ui.deliver(Event::AlertCompleted {
        id: ids[0],
        button: None,
        suppressed: false,
    });
    assert_eq!(*answers.borrow(), [Some(0), None]);
}

#[test]
fn alerts_in_a_window_are_answered_front_first() {
    let answers: Answers = Rc::default();
    let a = answers.clone();
    let mut ui = app(move || alert_button(&a, || AlertOptions::new("Hi")));
    ui.click("Ask");
    ui.click("Ask");
    let first = ui.front_alert(WindowId(1)).unwrap();
    ui.complete_alert(first, Some(0));
    let second = ui.front_alert(WindowId(1)).unwrap();
    assert!(second > first);
    ui.complete_alert(second, None);
    assert_eq!(*answers.borrow(), [Some(0), None]);
}

#[test]
#[should_panic(expected = "only the front alert can be answered")]
fn answering_a_queued_alert_before_the_front_one_is_refused() {
    let answers: Answers = Rc::default();
    let a = answers.clone();
    let mut ui = app(move || alert_button(&a, || AlertOptions::new("Hi")));
    ui.click("Ask");
    ui.click("Ask");
    let front = ui.front_alert(WindowId(1)).unwrap();
    let queued = *ui.alerts.keys().find(|id| **id != front).unwrap();
    ui.complete_alert(queued, Some(0));
}

#[test]
#[should_panic(expected = "show_alert() must be called")]
fn show_alert_outside_a_window_panics() {
    show_alert(AlertOptions::new("x"), |_| {});
}

// ---- file dialogs ---------------------------------------------------------

type Paths = Rc<RefCell<Option<Vec<PathBuf>>>>;

fn chooser(paths: &Paths, options: impl Fn() -> FileDialogOptions + 'static) -> View {
    let paths = paths.clone();
    Button::new("Choose")
        .on_click(move || {
            let paths = paths.clone();
            choose_files(options(), move |chosen| *paths.borrow_mut() = Some(chosen));
        })
        .into()
}

fn only_dialog(ui: &HeadlessUi) -> u64 {
    assert_eq!(ui.file_dialogs.len(), 1);
    *ui.file_dialogs.keys().next().unwrap()
}

#[test]
fn a_multiple_selection_returns_every_chosen_path() {
    let paths: Paths = Rc::default();
    let p = paths.clone();
    let mut ui = app(move || {
        chooser(&p, || {
            FileDialogOptions::new("Add photos")
                .allowed_extensions(["jpg", "png"])
                .multiple(true)
        })
    });
    ui.click("Choose");
    let id = only_dialog(&ui);
    let dialog = &ui.file_dialogs[&id];
    assert_eq!(dialog.kind, FileDialogKind::Open);
    assert!(dialog.options.multiple && !dialog.options.directories);
    ui.finish_file_dialog(id, vec!["/a.jpg".into(), "/b.png".into()]);
    assert_eq!(
        *paths.borrow(),
        Some(vec![PathBuf::from("/a.jpg"), PathBuf::from("/b.png")])
    );
}

#[test]
fn a_directory_chooser_presented_as_a_sheet() {
    let paths: Paths = Rc::default();
    let p = paths.clone();
    let mut ui = app(move || {
        chooser(&p, || {
            FileDialogOptions::new("Pick a folder")
                .directories(true)
                .presentation(DialogPresentation::Sheet)
        })
    });
    ui.click("Choose");
    let id = only_dialog(&ui);
    let options = &ui.file_dialogs[&id].options;
    assert!(options.directories);
    assert_eq!(options.presentation, DialogPresentation::Sheet);
    ui.finish_file_dialog(id, vec!["/projects".into()]);
    assert_eq!(*paths.borrow(), Some(vec![PathBuf::from("/projects")]));
}

#[test]
fn a_cancelled_chooser_reports_no_paths() {
    let paths: Paths = Rc::default();
    let p = paths.clone();
    let mut ui = app(move || chooser(&p, || FileDialogOptions::new("x").multiple(true)));
    ui.click("Choose");
    let id = only_dialog(&ui);
    ui.finish_file_dialog(id, vec![]);
    assert_eq!(*paths.borrow(), Some(vec![]));
}

#[test]
fn open_and_save_reach_the_host_in_one_turn() {
    let mut ui = app(|| {
        Button::new("Choose")
            .on_click(|| {
                open_file_dialog(FileDialogOptions::new("Open"), |_| {});
                save_file_dialog(FileDialogOptions::new("Save"), |_| {});
            })
            .into()
    });
    ui.click("Choose");
    let mut requests: Vec<_> = ui.file_dialogs.iter().collect();
    requests.sort_by_key(|(&id, _)| id);
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].1.kind, FileDialogKind::Open);
    assert_eq!(requests[1].1.kind, FileDialogKind::Save);
}

#[test]
fn the_single_path_api_still_works_and_takes_the_first_path() {
    let got = Rc::new(RefCell::new(None));
    let g = got.clone();
    let mut ui = app(move || {
        let g = g.clone();
        Button::new("Open")
            .on_click(move || {
                let g = g.clone();
                open_file_dialog(FileDialogOptions::new("Open"), move |p| {
                    *g.borrow_mut() = Some(p)
                });
            })
            .into()
    });
    ui.click("Open");
    let id = only_dialog(&ui);
    ui.complete_file_dialog(id, Some("/x.txt".into()));
    assert_eq!(*got.borrow(), Some(Some(PathBuf::from("/x.txt"))));
}

#[test]
#[should_panic(expected = "allows one path, got 2")]
fn several_paths_for_a_single_selection_dialog_violate_the_contract() {
    let paths: Paths = Rc::default();
    let p = paths.clone();
    let mut ui = app(move || chooser(&p, || FileDialogOptions::new("x")));
    ui.click("Choose");
    let id = only_dialog(&ui);
    ui.finish_file_dialog(id, vec!["/a".into(), "/b".into()]);
}

#[test]
fn closing_a_dialogs_window_drops_its_callback() {
    let paths: Paths = Rc::default();
    let p = paths.clone();
    let mut ui = two_windows(move || chooser(&p, || FileDialogOptions::new("x")));
    ui.click("Choose");
    let id = only_dialog(&ui);
    ui.request_close(WindowId(2));
    assert!(ui.file_dialogs.is_empty());
    ui.deliver(Event::FileDialogFinished(
        aluminium_core::FileDialogResult::new(id, vec!["/late".into()]),
    ));
    assert_eq!(*paths.borrow(), None);
}

// ---- pointer --------------------------------------------------------------

type Pointer = Rc<RefCell<Vec<PointerEvent>>>;

fn pad(
    events: &Pointer,
    mask: PointerMask,
    present: Signal<bool>,
    hidden: Signal<bool>,
) -> HeadlessUi {
    let e = events.clone();
    app(move || {
        let e = e.clone();
        Column::new()
            .child(show(
                move || present.get(),
                move || {
                    let e = e.clone();
                    Surface::new()
                        .width(100.0)
                        .height(100.0)
                        .test_id("pad")
                        .hidden(hidden)
                        .cursor(CursorKind::Crosshair)
                        .on_pointer_events(mask, move |ev| e.borrow_mut().push(ev))
                        .into()
                },
            ))
            .child(Button::new("Below"))
            .into()
    })
}

fn phases(events: &Pointer) -> Vec<PointerPhase> {
    events.borrow().iter().map(|e| e.phase).collect()
}

#[test]
fn a_move_outside_after_a_down_is_still_delivered_until_up() {
    let events: Pointer = Rc::default();
    let mut ui = pad(
        &events,
        PointerMask::PRESS | PointerMask::DRAG,
        signal(true),
        signal(false),
    );
    let pad = ui.find_by_test_id("pad").unwrap();
    let f = ui.absolute_frame(pad);
    assert_eq!(
        ui.widget(pad).pointer_events,
        PointerMask::PRESS | PointerMask::DRAG
    );
    assert_eq!(ui.widget(pad).cursor, CursorKind::Crosshair);

    let w = WindowId(1);
    ui.pointer_down(w, f.x + 10.0, f.y + 20.0, PointerButton::Primary);
    assert_eq!(ui.pointer_capture(), Some(pad));
    // Far outside the surface, even outside the window.
    ui.pointer_move(w, f.x + 300.0, f.y + 250.0);
    ui.pointer_move(w, -50.0, -40.0);
    ui.pointer_up(w, f.x + 500.0, f.y + 20.0, PointerButton::Primary);
    assert_eq!(ui.pointer_capture(), None);

    let evs = events.borrow().clone();
    assert_eq!(
        phases(&events),
        [
            PointerPhase::Down,
            PointerPhase::Move,
            PointerPhase::Move,
            PointerPhase::Up
        ]
    );
    assert!(evs.iter().all(|e| e.id == pad));
    // Positions are relative to the surface, outside it included.
    assert_eq!((evs[0].x, evs[0].y), (10.0, 20.0));
    assert_eq!((evs[1].x, evs[1].y), (300.0, 250.0));
    assert_eq!((evs[2].x, evs[2].y), (-50.0 - f.x, -40.0 - f.y));
    assert_eq!(evs[3].x, 500.0);
    assert_eq!(evs[0].button, Some(PointerButton::Primary));
    assert_eq!(evs[0].click_count, 1);
    assert_eq!(evs[3].click_count, 1);

    // The capture ended: without HOVER, a later move reaches nothing.
    ui.pointer_move(w, f.x + 5.0, f.y + 5.0);
    assert_eq!(events.borrow().len(), 4);
}

#[test]
fn hover_moves_need_the_hover_mask() {
    let events: Pointer = Rc::default();
    let mut ui = pad(&events, PointerMask::HOVER, signal(true), signal(false));
    let f = ui.absolute_frame(ui.find_by_test_id("pad").unwrap());
    ui.pointer_move(WindowId(1), f.x + 1.0, f.y + 2.0);
    ui.pointer_move(WindowId(1), f.x + 1.0, f.y + 200.0); // outside: nothing
    assert_eq!(phases(&events), [PointerPhase::Move]);
    assert_eq!(events.borrow()[0].button, None);
    // Without PRESS, a press neither reports nor captures.
    ui.pointer_down(WindowId(1), f.x + 1.0, f.y + 1.0, PointerButton::Primary);
    assert_eq!(ui.pointer_capture(), None);
    assert_eq!(events.borrow().len(), 1);
}

#[test]
fn hiding_the_capturing_widget_cancels_the_capture() {
    let events: Pointer = Rc::default();
    let hidden = signal(false);
    let mut ui = pad(&events, PointerMask::ALL, signal(true), hidden);
    let f = ui.absolute_frame(ui.find_by_test_id("pad").unwrap());
    ui.pointer_down(WindowId(1), f.x + 1.0, f.y + 1.0, PointerButton::Primary);
    hidden.set(true);
    ui.flush();
    assert_eq!(phases(&events), [PointerPhase::Down, PointerPhase::Cancel]);
    assert_eq!(ui.pointer_capture(), None);
    ui.pointer_up(WindowId(1), 0.0, 0.0, PointerButton::Primary);
    assert_eq!(events.borrow().len(), 2, "no Up after Cancel");
}

/// A dialog comes over what is pressed: that is over, and no click.
#[test]
fn a_dialog_over_the_capturing_widget_cancels_the_capture() {
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    let events: Pointer = Rc::default();
    let clicks = signal(0);
    let e = events.clone();
    let mut ui = app(move || {
        let e = e.clone();
        Surface::new()
            .width(100.0)
            .height(100.0)
            .test_id("pad")
            .on_click(move || clicks.update(|n| *n += 1))
            .on_pointer_events(PointerMask::PRESS | PointerMask::DRAG, move |ev| {
                e.borrow_mut().push(ev);
                if ev.phase == PointerPhase::Move {
                    show_modal_overlay(OverlayPlacement::Center, || Text::new("Notice").into());
                }
            })
            .into()
    });
    let f = ui.absolute_frame(ui.find_by_test_id("pad").unwrap());
    let w = WindowId(1);
    ui.pointer_down(w, f.x + 1.0, f.y + 1.0, PointerButton::Primary);
    ui.pointer_move(w, f.x + 5.0, f.y + 5.0);
    assert_eq!(ui.pointer_capture(), None);
    ui.pointer_move(w, f.x + 9.0, f.y + 9.0);
    ui.pointer_up(w, f.x + 9.0, f.y + 9.0, PointerButton::Primary);
    assert_eq!(
        phases(&events),
        [PointerPhase::Down, PointerPhase::Move, PointerPhase::Cancel]
    );
    assert_eq!(clicks.get_untracked(), 0);
}

/// A single click selects a table's row, which shows a dialog: it does not
/// activate the row behind that. Clicked, or pressed and let go.
#[test]
fn a_dialog_from_a_rows_selection_keeps_it_from_activating() {
    use aluminium_core::components::content::{Activation, Cell as TableCell, Table, TableColumn};
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    for by_pointer in [false, true] {
        for quiet in [false, true] {
            let selected = signal(None::<u32>);
            let activated = signal(0);
            let mut ui = app(move || {
                effect(move || {
                    if selected.get().is_some() && !quiet {
                        show_modal_overlay(OverlayPlacement::Center, || Text::new("Notice").into());
                    }
                });
                let cell = |i: &u32| TableCell::text(format!("Row {i}"));
                Table::new(|| vec![1, 2], |i: &u32| *i)
                    .column(TableColumn::new("name", "Name", cell))
                    .selection(selected)
                    .activation(Activation::SingleClick)
                    .on_activate(move |_| activated.update(|n| *n += 1))
                    .into()
            });
            let table = ui.only(WidgetKind::Table);
            if by_pointer {
                let f = ui.absolute_frame(table);
                let at = |ui: &HeadlessUi, y| ui.hit_test(WindowId(1), f.x + 9.0, f.y + y);
                assert_eq!(at(&ui, 40.0), Some(table));
                let (w, primary) = (WindowId(1), PointerButton::Primary);
                ui.pointer_down(w, f.x + 9.0, f.y + 40.0, primary);
                ui.pointer_up(w, f.x + 9.0, f.y + 40.0, primary);
            } else {
                ui.click_row(table, 1);
            }
            assert!(selected.get_untracked().is_some(), "{by_pointer}");
            let expected = if quiet { 1 } else { 0 };
            assert_eq!(activated.get_untracked(), expected, "{by_pointer}, {quiet}");
        }
    }
}

thread_local! {
    static FLASHED: std::cell::RefCell<Option<aluminium_core::view::OverlayHandle>> =
        const { std::cell::RefCell::new(None) };
}

/// Show a dialog whose field closes it as it gets the focus: come and gone
/// before the event that is being told is over.
fn flash() {
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    let gone = |has: bool| {
        if let Some(shown) = FLASHED.take().filter(|_| has) {
            shown.close();
        }
    };
    let content = move || TextInput::new().autofocus().on_focus(gone).into();
    let shown = show_modal_overlay(OverlayPlacement::Center, content);
    FLASHED.set(Some(shown));
}

/// A dialog that has gone again by the end of the event it came in ends what
/// the user is doing all the same: a row's click, from the focus it takes to
/// the activation, and a press, up to its click.
#[test]
fn a_dialog_that_comes_and_goes_ends_the_input() {
    use aluminium_core::components::content::{Activation, Cell as TableCell, Table, TableColumn};
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum At {
        Blur,
        Selection,
        Never,
    }
    for at in [At::Blur, At::Selection, At::Never] {
        for by_pointer in [false, true] {
            let selected = signal(None::<u32>);
            let activated = signal(0);
            let flashes = signal(0);
            let mut ui = app(move || {
                let come = move || {
                    flashes.update(|n| *n += 1);
                    flash();
                };
                effect(move || {
                    if selected.get().is_some() && at == At::Selection {
                        come();
                    }
                });
                let field = TextInput::new().test_id("field").on_focus(move |has| {
                    if !has && at == At::Blur && flashes.get_untracked() == 0 {
                        come();
                    }
                });
                let cell = |i: &u32| TableCell::text(format!("Row {i}"));
                let table = Table::new(|| vec![1, 2], |i: &u32| *i)
                    .column(TableColumn::new("name", "Name", cell))
                    .selection(selected)
                    .activation(Activation::SingleClick)
                    .on_activate(move |_| activated.update(|n| *n += 1));
                Column::new().child(field).child(table).into()
            });
            let field = ui.find_by_test_id("field").unwrap();
            let table = ui.only(WidgetKind::Table);
            ui.focus(field);
            if by_pointer {
                let f = ui.absolute_frame(table);
                let (w, primary) = (WindowId(1), PointerButton::Primary);
                ui.pointer_down(w, f.x + 9.0, f.y + 40.0, primary);
                ui.pointer_up(w, f.x + 9.0, f.y + 40.0, primary);
            } else {
                ui.click_row(table, 1);
            }
            let what = format!("{at:?}, by pointer: {by_pointer}");
            assert_eq!(ui.topmost_modal(WindowId(1)), None, "{what}");
            assert_eq!(
                flashes.get_untracked(),
                i32::from(at != At::Never),
                "{what}"
            );
            let selects = selected.get_untracked().is_some();
            assert_eq!(selects, at != At::Blur, "{what}");
            assert_eq!(
                activated.get_untracked(),
                i32::from(at == At::Never),
                "{what}"
            );
        }
    }
    // A clickable surface: as it hears of the press, or of the release.
    for phase in [PointerPhase::Down, PointerPhase::Up] {
        let events: Pointer = Rc::default();
        let clicks = signal(0);
        let e = events.clone();
        let mut ui = app(move || {
            let e = e.clone();
            Surface::new()
                .width(100.0)
                .height(100.0)
                .test_id("pad")
                .on_click(move || clicks.update(|n| *n += 1))
                .on_pointer(move |ev| {
                    e.borrow_mut().push(ev);
                    if ev.phase == phase {
                        flash();
                    }
                })
                .into()
        });
        let f = ui.absolute_frame(ui.find_by_test_id("pad").unwrap());
        let (w, primary) = (WindowId(1), PointerButton::Primary);
        ui.pointer_down(w, f.x + 1.0, f.y + 1.0, primary);
        ui.pointer_up(w, f.x + 1.0, f.y + 1.0, primary);
        assert_eq!(ui.topmost_modal(w), None);
        let last = match phase {
            PointerPhase::Down => PointerPhase::Cancel,
            _ => PointerPhase::Up,
        };
        assert_eq!(phases(&events), [PointerPhase::Down, last]);
        assert_eq!(clicks.get_untracked(), 0, "{phase:?}");
    }
}

#[test]
fn destroying_the_capturing_widget_ends_the_capture_silently() {
    let events: Pointer = Rc::default();
    let present = signal(true);
    let mut ui = pad(&events, PointerMask::ALL, present, signal(false));
    let pad = ui.find_by_test_id("pad").unwrap();
    let f = ui.absolute_frame(pad);
    ui.pointer_down(WindowId(1), f.x + 1.0, f.y + 1.0, PointerButton::Primary);
    present.set(false);
    ui.flush();
    assert_eq!(ui.pointer_capture(), None);
    ui.pointer_move(WindowId(1), 5.0, 5.0);
    ui.pointer_up(WindowId(1), 5.0, 5.0, PointerButton::Primary);
    assert_eq!(phases(&events), [PointerPhase::Down]);
    // A backend's late event for the destroyed widget is dropped.
    ui.deliver(Event::Pointer(PointerEvent::new(
        pad,
        PointerPhase::Up,
        0.0,
        0.0,
    )));
    assert_eq!(events.borrow().len(), 1);
}

#[test]
fn the_system_can_cancel_a_capture() {
    let events: Pointer = Rc::default();
    let mut ui = pad(&events, PointerMask::PRESS, signal(true), signal(false));
    let f = ui.absolute_frame(ui.find_by_test_id("pad").unwrap());
    ui.pointer_down(WindowId(1), f.x + 4.0, f.y + 6.0, PointerButton::Secondary);
    // Moves are not reported without DRAG, but the capture holds.
    ui.pointer_move(WindowId(1), f.x + 9.0, f.y + 9.0);
    ui.pointer_cancel();
    let evs = events.borrow().clone();
    assert_eq!(phases(&events), [PointerPhase::Down, PointerPhase::Cancel]);
    assert_eq!(evs[1].button, Some(PointerButton::Secondary));
    assert_eq!(
        (evs[1].x, evs[1].y),
        (9.0, 9.0),
        "Cancel at the last position"
    );
}

#[test]
fn a_press_with_another_button_held_does_not_steal_the_capture() {
    let events: Pointer = Rc::default();
    let mut ui = pad(&events, PointerMask::PRESS, signal(true), signal(false));
    let f = ui.absolute_frame(ui.find_by_test_id("pad").unwrap());
    let w = WindowId(1);
    ui.pointer_down_with(
        w,
        f.x + 1.0,
        f.y + 1.0,
        PointerButton::Primary,
        Modifiers::SHIFT,
        2,
    );
    ui.pointer_down(w, f.x + 1.0, f.y + 1.0, PointerButton::Secondary);
    ui.pointer_up(w, f.x + 1.0, f.y + 1.0, PointerButton::Secondary); // not the capturing button
    ui.pointer_up(w, f.x + 1.0, f.y + 1.0, PointerButton::Primary);
    let evs = events.borrow().clone();
    assert_eq!(phases(&events), [PointerPhase::Down, PointerPhase::Up]);
    assert_eq!(evs[0].modifiers, Modifiers::SHIFT);
    assert_eq!((evs[0].click_count, evs[1].click_count), (2, 2));
}

#[test]
fn pointer_handlers_run_in_a_batch_and_may_change_the_ui() {
    let pos = signal((0.0f32, 0.0f32));
    let mut ui = app(move || {
        Column::new()
            .child(
                Surface::new()
                    .height(100.0)
                    .test_id("pad")
                    .on_pointer(move |e| pos.set((e.x, e.y))),
            )
            .child(Text::dynamic(move || format!("{:?}", pos.get())))
            .into()
    });
    let f = ui.absolute_frame(ui.find_by_test_id("pad").unwrap());
    ui.pointer_down(WindowId(1), f.x + 3.0, f.y + 4.0, PointerButton::Primary);
    ui.pointer_move(WindowId(1), f.x + 30.0, f.y + 40.0);
    assert!(ui.has_text("(30.0, 40.0)"));
}

#[test]
fn labels_let_the_pointer_through_to_the_surface_beneath() {
    let events: Pointer = Rc::default();
    let e = events.clone();
    let mut ui = app(move || {
        let e = e.clone();
        Surface::new()
            .height(100.0)
            .test_id("card")
            .on_pointer(move |ev| e.borrow_mut().push(ev))
            .child(Text::new("Title"))
            .into()
    });
    let card = ui.find_by_test_id("card").unwrap();
    let label = ui.find_by_text("Title").unwrap();
    let f = ui.absolute_frame(label);
    assert_eq!(ui.hit_test(WindowId(1), f.x + 1.0, f.y + 1.0), Some(card));
    ui.pointer_down(WindowId(1), f.x + 1.0, f.y + 1.0, PointerButton::Primary);
    assert_eq!(events.borrow()[0].id, card);
}

#[test]
fn a_clickable_surface_clicks_only_when_released_over_it() {
    let clicks = Rc::new(Cell::new(0));
    let c = clicks.clone();
    let mut ui = app(move || {
        let c = c.clone();
        Surface::new()
            .width(100.0)
            .height(100.0)
            .test_id("card")
            .on_click(move || c.set(c.get() + 1))
            .into()
    });
    let f = ui.absolute_frame(ui.find_by_test_id("card").unwrap());
    let w = WindowId(1);
    ui.pointer_down(w, f.x + 5.0, f.y + 5.0, PointerButton::Primary);
    ui.pointer_up(w, f.x + 6.0, f.y + 6.0, PointerButton::Primary);
    assert_eq!(clicks.get(), 1);
    ui.pointer_down(w, f.x + 5.0, f.y + 5.0, PointerButton::Primary);
    ui.pointer_up(w, f.x + 250.0, f.y + 5.0, PointerButton::Primary);
    assert_eq!(clicks.get(), 1, "released outside: no click");
}

// ---- transactions ---------------------------------------------------------

fn growing(expanded: Signal<bool>, animation: Animation) -> impl Fn() -> View + 'static {
    move || {
        Column::new()
            .child(show(move || expanded.get(), || Text::new("Details").into()))
            .child(Surface::new().height(40.0).test_id("card"))
            .child(Button::new("Grow").on_click(move || {
                with_animation(animation, || expanded.set(!expanded.get()));
            }))
            .into()
    }
}

#[test]
fn a_transaction_then_a_set_frame_is_recorded_as_an_animated_frame_change() {
    let expanded = signal(false);
    let mut ui = app(growing(expanded, Animation::ease_out(300)));
    let card = ui.find_by_test_id("card").unwrap();
    let before = ui.widget(card).frame;
    assert!(ui.animations().is_empty(), "nothing animates at first");
    ui.click("Grow");
    let after = ui.widget(card).frame;
    assert!(after.y > before.y, "the card moved down");
    let changes = ui.take_animations();
    let card_change = changes
        .iter()
        .find(|c| c.id == card)
        .expect("the card's frame change is animated");
    assert_eq!(
        card_change.value,
        AnimatedValue::Frame {
            from: before,
            to: after
        }
    );
    assert_eq!(card_change.duration_ms, 300);
    assert_eq!(card_change.curve, AnimationCurve::EaseOut);
    // The new label is created, not animated in.
    let details = ui.find_by_text("Details").unwrap();
    assert!(changes.iter().all(|c| c.id != details));

    // Outside with_animation, the same change is immediate.
    expanded.set(false);
    ui.flush();
    assert!(ui.take_animations().is_empty());
}

fn has_transaction(batch: &[Mutation]) -> bool {
    batch
        .iter()
        .any(|m| matches!(m, Mutation::Transaction { .. }))
}

#[test]
fn the_transaction_precedes_the_changes_it_animates() {
    let expanded = signal(false);
    let core = UiCore::new(
        App::new()
            .window(Window::new("t", growing(expanded, Animation::default())).size(400.0, 300.0)),
    );
    let init = core.init();
    assert!(!has_transaction(&init));
    let grow = find_button(&init, "Grow");
    let batch = core.handle_event(Event::Clicked { id: grow });
    let at = batch
        .iter()
        .position(|m| matches!(m, Mutation::Transaction { .. }))
        .expect("a Transaction");
    assert_eq!(
        batch[at],
        Mutation::Transaction {
            duration_ms: 250,
            curve: AnimationCurve::EaseInOut
        }
    );
    let first_frame = batch
        .iter()
        .position(|m| matches!(m, Mutation::SetFrame { .. }))
        .expect("a relayout");
    assert!(at < first_frame);
}

#[test]
fn with_reduce_motion_the_core_emits_no_transaction() {
    let expanded = signal(false);
    let core = UiCore::new(
        App::new()
            .window(Window::new("t", growing(expanded, Animation::default())).size(400.0, 300.0)),
    );
    let grow = find_button(&core.init(), "Grow");
    let mut env = Environment::default();
    env.reduce_motion = true;
    core.handle_event(Event::EnvironmentChanged(env));
    let batch = core.handle_event(Event::Clicked { id: grow });
    assert!(!has_transaction(&batch));
    assert!(
        batch.iter().any(|m| matches!(m, Mutation::SetFrame { .. })),
        "the change still happens, immediately"
    );

    // Motion back on: animated again.
    core.handle_event(Event::EnvironmentChanged(Environment::default()));
    assert!(has_transaction(
        &core.handle_event(Event::Clicked { id: grow })
    ));
}

#[test]
fn reduce_motion_in_headless_records_no_animation() {
    let expanded = signal(false);
    let mut ui = app(growing(expanded, Animation::default()));
    let mut env = Environment::default();
    env.reduce_motion = true;
    ui.set_environment(env);
    ui.click("Grow");
    assert!(ui.animations().is_empty());
}

#[test]
fn a_zero_duration_animation_is_no_transaction() {
    let expanded = signal(false);
    let core = UiCore::new(
        App::new()
            .window(Window::new("t", growing(expanded, Animation::linear(0))).size(400.0, 300.0)),
    );
    let grow = find_button(&core.init(), "Grow");
    assert!(!has_transaction(
        &core.handle_event(Event::Clicked { id: grow })
    ));
}

#[test]
fn animatable_props_are_recorded_too() {
    let faded = signal(false);
    let mut ui = app(move || {
        Column::new()
            .child(
                Surface::new()
                    .height(40.0)
                    .test_id("card")
                    .opacity(move || if faded.get() { 0.25 } else { 1.0 }),
            )
            .child(Button::new("Fade").on_click(move || {
                with_animation(Animation::linear(120), || faded.set(true));
            }))
            .into()
    });
    let card = ui.find_by_test_id("card").unwrap();
    ui.click("Fade");
    assert_eq!(ui.widget(card).opacity, 0.25);
    let changes = ui.take_animations();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].id, card);
    assert_eq!(changes[0].value, AnimatedValue::Prop(Prop::Opacity(0.25)));
    assert_eq!(changes[0].curve, AnimationCurve::Linear);
}

// ---- presentation primitives ----------------------------------------------

#[test]
fn a_shape_reaches_the_backend_with_its_path_fill_and_stroke() {
    let path = PathBuilder::new(20.0, 10.0)
        .move_to(0.0, 10.0)
        .line_to(10.0, 0.0)
        .quad_to(15.0, 0.0, 20.0, 10.0)
        .close()
        .build();
    let p = path.clone();
    let ui = app(move || {
        Row::new()
            .child(
                Shape::new(p.clone())
                    .fill(Rgba::rgb(255, 0, 0))
                    .stroke(Stroke::new(Rgba::rgb(0, 0, 0), 2.0))
                    .test_id("tri"),
            )
            .child(Shape::new(PathBuilder::ellipse(8.0, 8.0)).a11y_label("Status: online"))
            .into()
    });
    let tri = ui.find_by_test_id("tri").unwrap();
    let w = ui.widget(tri);
    assert_eq!(w.kind, WidgetKind::Shape);
    assert_eq!(w.path.as_ref(), Some(&path));
    assert_eq!(w.fill, Some(Rgba::rgb(255, 0, 0)));
    let stroke = w.stroke.unwrap();
    assert_eq!(stroke.width, 2.0);
    assert_eq!(stroke.color, ColorValue::Rgba(Rgba::rgb(0, 0, 0)));
    // Sized from the view box by default.
    assert_eq!((w.frame.width, w.frame.height), (20.0, 10.0));
    // An unlabelled shape is decoration; a labelled one is an image.
    let tree = ui.a11y_tree();
    assert!(tree.contains("Status: online"), "{tree}");
    assert_eq!(tree.matches("image ").count(), 1, "{tree}");
}

#[test]
fn a_dynamic_shape_updates_its_path_and_fill() {
    let full = signal(false);
    let mut ui = app(move || {
        Shape::dynamic(move || {
            let h = if full.get() { 10.0 } else { 5.0 };
            PathBuilder::new(10.0, 10.0)
                .move_to(0.0, 0.0)
                .line_to(10.0, h)
                .build()
        })
        .dynamic_fill(move || {
            if full.get() {
                Rgba::rgb(0, 255, 0)
            } else {
                Rgba::rgb(9, 9, 9)
            }
        })
        .width(10.0)
        .height(10.0)
        .test_id("s")
        .into()
    });
    let s = ui.find_by_test_id("s").unwrap();
    full.set(true);
    ui.flush();
    let w = ui.widget(s);
    assert_eq!(
        w.path.as_ref().unwrap().commands[1],
        PathCommand::LineTo { x: 10.0, y: 10.0 }
    );
    assert_eq!(w.fill, Some(Rgba::rgb(0, 255, 0)));
}

#[test]
fn surface_shadow_opacity_and_corner_radii_are_recorded() {
    let ui = app(|| {
        Surface::new()
            .height(40.0)
            .test_id("card")
            .shadow(Shadow::new(Rgba::new(0, 0, 0, 80), 0.0, 2.0, 6.0))
            .opacity(0.5)
            .corner_radii(CornerRadii::new(12.0, 12.0, 0.0, 0.0))
            .into()
    });
    let w = ui.widget(ui.find_by_test_id("card").unwrap());
    let shadow = w.shadow.unwrap();
    assert_eq!(
        (shadow.offset_x, shadow.offset_y, shadow.blur),
        (0.0, 2.0, 6.0)
    );
    assert_eq!(shadow.color, ColorValue::Rgba(Rgba::new(0, 0, 0, 80)));
    assert_eq!(w.opacity, 0.5);
    assert_eq!(w.corner_radii, CornerRadii::new(12.0, 12.0, 0.0, 0.0));
}

#[test]
fn corner_radius_and_corner_radii_replace_each_other() {
    let ui = app(|| {
        Column::new()
            .child(
                // Sized: a radius is sent clamped to half the laid-out box.
                Surface::new()
                    .width(40.0)
                    .height(40.0)
                    .test_id("a")
                    .corner_radii(CornerRadii::new(1.0, 2.0, 3.0, 4.0))
                    .corner_radius(8.0),
            )
            .child(
                Surface::new()
                    .width(40.0)
                    .height(40.0)
                    .test_id("b")
                    .corner_radius(8.0)
                    .corner_radii(CornerRadii::new(1.0, 2.0, 3.0, 4.0)),
            )
            .into()
    });
    assert_eq!(
        ui.widget(ui.find_by_test_id("a").unwrap()).corner_radii,
        CornerRadii::all(8.0)
    );
    assert_eq!(
        ui.widget(ui.find_by_test_id("b").unwrap()).corner_radii,
        CornerRadii::new(1.0, 2.0, 3.0, 4.0)
    );
}

#[test]
fn the_opacity_builder_clamps() {
    let ui = app(|| {
        Column::new()
            .child(Surface::new().test_id("hi").opacity(3.0))
            .child(Surface::new().test_id("lo").opacity(-1.0))
            .into()
    });
    assert_eq!(ui.widget(ui.find_by_test_id("hi").unwrap()).opacity, 1.0);
    assert_eq!(ui.widget(ui.find_by_test_id("lo").unwrap()).opacity, 0.0);
}

fn surface_and_shape() -> (HeadlessUi, WidgetId, WidgetId) {
    let ui = app(|| {
        Column::new()
            .child(Surface::new().height(10.0).test_id("surface"))
            .child(Shape::new(PathBuilder::ellipse(4.0, 4.0)).test_id("shape"))
            .into()
    });
    let surface = ui.find_by_test_id("surface").unwrap();
    let shape = ui.find_by_test_id("shape").unwrap();
    (ui, surface, shape)
}

fn set(ui: &mut HeadlessUi, id: WidgetId, prop: Prop) {
    ui.apply_mutations(vec![Mutation::SetProp { id, prop }]);
}

#[test]
fn valid_raw_values_are_accepted() {
    let (mut ui, surface, shape) = surface_and_shape();
    set(&mut ui, surface, Prop::Opacity(0.0));
    set(&mut ui, surface, Prop::Shadow(None));
    set(&mut ui, surface, Prop::CornerRadii(CornerRadii::all(0.0)));
    set(&mut ui, shape, Prop::Opacity(1.0));
    set(&mut ui, shape, Prop::Fill(None));
    set(&mut ui, shape, Prop::Stroke(None));
    set(&mut ui, shape, Prop::PointerEvents(PointerMask::ALL));
    set(&mut ui, shape, Prop::Cursor(CursorKind::PointingHand));
    assert_eq!(ui.widget(shape).fill, None);
    assert_eq!(ui.widget(shape).cursor, CursorKind::PointingHand);
}

#[test]
#[should_panic(expected = "opacity 1.5 outside 0..=1")]
fn an_out_of_range_opacity_is_rejected() {
    let (mut ui, surface, _) = surface_and_shape();
    set(&mut ui, surface, Prop::Opacity(1.5));
}

#[test]
#[should_panic(expected = "invalid shadow")]
fn a_negative_shadow_blur_is_rejected() {
    let (mut ui, surface, _) = surface_and_shape();
    set(
        &mut ui,
        surface,
        Prop::Shadow(Some(Shadow::new(Rgba::rgb(0, 0, 0), 0.0, 0.0, -1.0))),
    );
}

#[test]
#[should_panic(expected = "invalid corner radii")]
fn a_negative_corner_radius_is_rejected() {
    let (mut ui, surface, _) = surface_and_shape();
    set(
        &mut ui,
        surface,
        Prop::CornerRadii(CornerRadii::new(1.0, -2.0, 0.0, 0.0)),
    );
}

#[test]
#[should_panic(expected = "invalid stroke")]
fn a_negative_stroke_width_is_rejected() {
    let (mut ui, _, shape) = surface_and_shape();
    set(
        &mut ui,
        shape,
        Prop::Stroke(Some(Stroke::new(Rgba::rgb(0, 0, 0), -1.0))),
    );
}

#[test]
#[should_panic(expected = "invalid shape path")]
fn a_path_that_does_not_start_with_move_to_is_rejected() {
    let (mut ui, _, shape) = surface_and_shape();
    let path = ShapePath::new(
        Size {
            width: 10.0,
            height: 10.0,
        },
        vec![PathCommand::LineTo { x: 1.0, y: 1.0 }],
    );
    set(&mut ui, shape, Prop::Path(path));
}

#[test]
#[should_panic(expected = "invalid shape path")]
fn a_path_with_an_empty_view_box_is_rejected() {
    let (mut ui, _, shape) = surface_and_shape();
    let path = ShapePath::new(
        Size {
            width: 0.0,
            height: 10.0,
        },
        vec![PathCommand::MoveTo { x: 0.0, y: 0.0 }],
    );
    set(&mut ui, shape, Prop::Path(path));
}

#[test]
#[should_panic(expected = "invalid shape path")]
fn a_non_finite_path_coordinate_is_rejected() {
    let (mut ui, _, shape) = surface_and_shape();
    let path = ShapePath::new(
        Size {
            width: 10.0,
            height: 10.0,
        },
        vec![PathCommand::MoveTo {
            x: f32::NAN,
            y: 0.0,
        }],
    );
    set(&mut ui, shape, Prop::Path(path));
}

#[test]
#[should_panic(expected = "Path")]
fn a_path_on_a_surface_is_rejected() {
    let (mut ui, surface, _) = surface_and_shape();
    set(&mut ui, surface, Prop::Path(PathBuilder::ellipse(4.0, 4.0)));
}

#[test]
#[should_panic(expected = "Shadow")]
fn a_shadow_on_a_shape_is_rejected() {
    let (mut ui, _, shape) = surface_and_shape();
    set(&mut ui, shape, Prop::Shadow(None));
}

#[test]
#[should_panic(expected = "PointerEvents")]
fn pointer_events_on_a_button_are_rejected() {
    let mut ui = app(|| Button::new("b").into());
    let b = ui.only(WidgetKind::Button);
    set(&mut ui, b, Prop::PointerEvents(PointerMask::PRESS));
}

#[test]
fn the_new_capabilities_are_declared() {
    let caps = aluminium_core::headless::headless_capabilities();
    assert!(caps.menu_bar && caps.context_menus && caps.alerts);
    assert!(caps.file_dialog_multiple && caps.file_dialog_directories);
    assert!(caps.pointer_events && caps.transactions && caps.environment);
    // Nothing is drawn, so the visual primitives are validated, not claimed.
    assert!(!caps.shapes && !caps.surface_shadow && !caps.surface_opacity);
    assert!(!caps.surface_corner_radii && !caps.cursors && !caps.sheets);
}

// ---- environment ----------------------------------------------------------

#[test]
fn use_environment_is_reactive() {
    let mut ui = app(|| {
        let env = use_environment();
        Text::dynamic(move || {
            let e = env();
            format!(
                "motion:{} contrast:{}",
                !e.reduce_motion, e.increase_contrast
            )
        })
        .into()
    });
    assert!(ui.has_text("motion:true contrast:false"));
    let mut env = Environment::default();
    env.reduce_motion = true;
    env.increase_contrast = true;
    ui.set_environment(env);
    assert!(ui.has_text("motion:false contrast:true"));
}

#[test]
fn an_unchanged_environment_reruns_nothing() {
    let runs = Rc::new(Cell::new(0));
    let r = runs.clone();
    let core = UiCore::new(App::new().window(Window::new("t", move || {
        let env = use_environment();
        let r = r.clone();
        Text::dynamic(move || {
            r.set(r.get() + 1);
            format!("{}", env().text_scale)
        })
        .into()
    })));
    core.init();
    let before = runs.get();
    let batch = core.handle_event(Event::EnvironmentChanged(Environment::default()));
    assert!(batch.is_empty());
    assert_eq!(runs.get(), before);
}

// ---- review of ef4a406 -----------------------------------------------------

#[test]
fn hiding_a_pressed_surface_ends_the_press_without_a_click() {
    let clicks = Rc::new(Cell::new(0));
    let events: Pointer = Rc::default();
    let hidden = signal(false);
    let (c, e) = (clicks.clone(), events.clone());
    let mut ui = app(move || {
        let (c, e) = (c.clone(), e.clone());
        Surface::new()
            .width(100.0)
            .height(100.0)
            .test_id("card")
            .hidden(hidden)
            .on_pointer(move |ev| e.borrow_mut().push(ev))
            .on_click(move || c.set(c.get() + 1))
            .into()
    });
    let f = ui.absolute_frame(ui.find_by_test_id("card").unwrap());
    let w = WindowId(1);
    ui.pointer_down(w, f.x + 5.0, f.y + 5.0, PointerButton::Primary);
    hidden.set(true);
    ui.flush();
    hidden.set(false);
    ui.flush();
    ui.pointer_up(w, f.x + 5.0, f.y + 5.0, PointerButton::Primary);
    assert_eq!(phases(&events), [PointerPhase::Down, PointerPhase::Cancel]);
    assert_eq!(clicks.get(), 0, "no Clicked after Cancel");
}

#[test]
fn hover_moves_are_not_reported_while_a_button_is_down() {
    let events: Pointer = Rc::default();
    let e = events.clone();
    let mut ui = app(move || {
        let e = e.clone();
        Column::new()
            .child(Surface::new().height(50.0).test_id("blank"))
            .child(
                Surface::new()
                    .height(50.0)
                    .test_id("hover")
                    .on_pointer_events(PointerMask::HOVER, move |ev| e.borrow_mut().push(ev)),
            )
            .into()
    });
    let blank = ui.absolute_frame(ui.find_by_test_id("blank").unwrap());
    let hover = ui.absolute_frame(ui.find_by_test_id("hover").unwrap());
    let w = WindowId(1);
    // Press over something that does not take it, then drag over the
    // hover surface.
    ui.pointer_down(w, blank.x + 1.0, blank.y + 1.0, PointerButton::Primary);
    ui.pointer_move(w, hover.x + 1.0, hover.y + 1.0);
    assert!(
        events.borrow().is_empty(),
        "no hover while the button is held"
    );
    ui.pointer_up(w, hover.x + 1.0, hover.y + 1.0, PointerButton::Primary);
    ui.pointer_move(w, hover.x + 2.0, hover.y + 2.0);
    assert_eq!(phases(&events), [PointerPhase::Move]);
}

/// Three surfaces whose opacity follows a signal each, and their ids.
fn faders(
    go: impl Fn([Signal<bool>; 3]) + 'static,
) -> (HeadlessUi, [WidgetId; 3], [Signal<bool>; 3]) {
    let sigs = [signal(false), signal(false), signal(false)];
    let go = Rc::new(go);
    let ui = app(move || {
        let mut col = Column::new();
        for (i, s) in sigs.into_iter().enumerate() {
            col = col.child(
                Surface::new()
                    .height(10.0)
                    .test_id(format!("f{i}"))
                    .opacity(move || if s.get() { 0.5 } else { 1.0 }),
            );
        }
        let go = go.clone();
        col.child(Button::new("Go").on_click(move || go(sigs)))
            .into()
    });
    let ids = [0, 1, 2].map(|i| ui.find_by_test_id(&format!("f{i}")).unwrap());
    (ui, ids, sigs)
}

fn durations(ui: &mut HeadlessUi, ids: [WidgetId; 3]) -> [Option<u32>; 3] {
    let changes = ui.take_animations();
    ids.map(|id| changes.iter().find(|c| c.id == id).map(|c| c.duration_ms))
}

#[test]
fn every_change_in_an_animated_batch_shares_its_animation() {
    let (mut ui, ids, sigs) = faders(|[a, b, c]| {
        a.set(true);
        with_animation(Animation::linear(100), || b.set(true));
        c.set(true);
    });
    ui.click("Go");
    assert_eq!(durations(&mut ui, ids), [Some(100); 3]);

    // A plain write in a later batch is immediate.
    sigs[0].set(false);
    ui.flush();
    assert_eq!(durations(&mut ui, ids), [None; 3]);
    assert_eq!(ui.widget(ids[0]).opacity, 1.0);
}

#[test]
fn a_later_event_batch_is_not_animated() {
    let round = Rc::new(Cell::new(0));
    let r = round.clone();
    let (mut ui, ids, _) = faders(move |[a, b, _]| {
        r.set(r.get() + 1);
        if r.get() == 1 {
            with_animation(Animation::linear(100), || a.set(true));
        } else {
            b.set(true);
        }
    });
    ui.click("Go");
    assert_eq!(durations(&mut ui, ids), [Some(100), None, None]);
    ui.click("Go");
    assert_eq!(durations(&mut ui, ids), [None; 3]);
    assert_eq!(ui.widget(ids[1]).opacity, 0.5);
}

#[test]
fn nested_calls_with_the_same_animation_are_one_animation() {
    let (mut ui, ids, _) = faders(|[a, b, c]| {
        with_animation(Animation::linear(300), || {
            a.set(true);
            with_animation(Animation::linear(300), || b.set(true));
            c.set(true);
        });
    });
    ui.click("Go");
    assert_eq!(durations(&mut ui, ids), [Some(300); 3]);
}

#[test]
#[cfg_attr(debug_assertions, should_panic(expected = "one animation per batch"))]
fn a_second_animation_in_a_batch_is_a_bug_and_the_first_is_kept() {
    let (mut ui, ids, _) = faders(|[a, b, _]| {
        with_animation(Animation::linear(100), || a.set(true));
        with_animation(Animation::linear(900), || b.set(true));
    });
    ui.click("Go");
    // Release builds keep the first animation for the whole batch.
    assert_eq!(durations(&mut ui, ids), [Some(100), Some(100), None]);
}

#[test]
fn with_animation_inside_an_effect_animates_that_effects_batch() {
    let go = signal(false);
    let alpha = signal(1.0f32);
    let mut ui = app(move || {
        effect(move || {
            if go.get() {
                with_animation(Animation::linear(350), || alpha.set(0.5));
            }
        });
        Column::new()
            .child(Surface::new().height(10.0).test_id("s").opacity(alpha))
            .child(Button::new("Go").on_click(move || go.set(true)))
            .into()
    });
    let s = ui.find_by_test_id("s").unwrap();
    ui.click("Go");
    assert_eq!(ui.widget(s).opacity, 0.5);
    let changes = ui.take_animations();
    assert_eq!(
        changes.iter().find(|c| c.id == s).map(|c| c.duration_ms),
        Some(350)
    );
    // The effect's batch ended with it: the next write is immediate.
    alpha.set(0.75);
    ui.flush();
    assert!(ui.take_animations().is_empty());
}

#[test]
fn with_animation_keeps_an_outer_batch_atomic() {
    let left = signal(false);
    let right = signal(false);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let o = seen.clone();
    let mut ui = app(move || {
        let o = o.clone();
        effect(move || o.borrow_mut().push((left.get(), right.get())));
        Button::new("Update")
            .on_click(move || {
                batch(|| {
                    left.set(true);
                    with_animation(Animation::linear(100), || {});
                    right.set(true);
                })
            })
            .into()
    });
    ui.click("Update");
    assert_eq!(*seen.borrow(), [(false, false), (true, true)]);
}

#[test]
fn a_panic_inside_with_animation_takes_its_mark_back() {
    let (mut ui, ids, _) = faders(|[a, _, _]| {
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_animation(Animation::linear(400), || panic!("caught"))
        }));
        assert!(caught.is_err());
        a.set(true);
    });
    ui.click("Go");
    assert_eq!(durations(&mut ui, ids), [None; 3]);
    assert_eq!(ui.widget(ids[0]).opacity, 0.5);
}

#[test]
fn a_panic_inside_with_animation_lets_a_later_one_in_the_batch_mark_it() {
    let (mut ui, ids, _) = faders(|[a, b, _]| {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_animation(Animation::linear(400), || panic!("caught"))
        }));
        // Not a second animation: the first was taken back.
        with_animation(Animation::linear(200), || a.set(true));
        b.set(true);
    });
    ui.click("Go");
    assert_eq!(durations(&mut ui, ids), [Some(200), Some(200), None]);
}

#[test]
fn an_animated_batch_moves_its_relayout_with_it() {
    let first = signal(false);
    let mut ui = app(move || {
        Column::new()
            .child(show(move || first.get(), || Text::new("one").into()))
            .child(Surface::new().height(10.0).test_id("a"))
            .child(Button::new("Go").on_click(move || {
                with_animation(Animation::linear(100), || first.set(true));
            }))
            .into()
    });
    let a = ui.find_by_test_id("a").unwrap();
    ui.click("Go");
    let moved: Vec<u32> = ui
        .take_animations()
        .iter()
        .filter(|c| c.id == a)
        .map(|c| c.duration_ms)
        .collect();
    assert_eq!(moved, [100]);
}

#[test]
fn a_dynamic_shape_resizes_with_its_view_box() {
    let big = signal(false);
    let mut ui = app(move || {
        Row::new()
            .child(
                Shape::dynamic(move || {
                    let side = if big.get() { 30.0 } else { 10.0 };
                    PathBuilder::new(side, side)
                        .move_to(0.0, 0.0)
                        .line_to(side, side)
                        .build()
                })
                .test_id("s"),
            )
            .into()
    });
    let s = ui.find_by_test_id("s").unwrap();
    assert_eq!(
        (ui.widget(s).frame.width, ui.widget(s).frame.height),
        (10.0, 10.0)
    );
    big.set(true);
    ui.flush();
    assert_eq!(
        (ui.widget(s).frame.width, ui.widget(s).frame.height),
        (30.0, 30.0)
    );
}

#[test]
fn an_explicit_size_overrides_the_shapes_view_box() {
    let ui = app(|| {
        Row::new()
            .child(
                Shape::new(PathBuilder::ellipse(10.0, 10.0))
                    .width(40.0)
                    .height(20.0)
                    .test_id("s"),
            )
            .into()
    });
    let w = ui.widget(ui.find_by_test_id("s").unwrap());
    assert_eq!((w.frame.width, w.frame.height), (40.0, 20.0));
}

type Hovered = Rc<RefCell<Vec<(&'static str, bool)>>>;

/// Two cards, one in the other, and a surface beside them that covers neither:
/// what the app is told of their hovers.
fn hovered_cards() -> (HeadlessUi, [WidgetId; 3], Hovered) {
    let told = Hovered::default();
    let app = {
        let told = told.clone();
        App::new().window(Window::new("Hover", move || {
            let card = |name: &'static str| {
                let told = told.clone();
                let hover = move |on| told.borrow_mut().push((name, on));
                Surface::new().padding(24.0).on_hover(hover).test_id(name)
            };
            let inner = card("inner").child(Text::new("Inside"));
            let other = Surface::new().width(60.0).height(30.0);
            Column::new()
                .child(card("outer").child(inner))
                .child(other.test_id("elsewhere"))
                .into()
        }))
    };
    let ui = HeadlessUi::new(app);
    let ids = ["outer", "inner", "elsewhere"].map(|id| ui.find_by_test_id(id).unwrap());
    (ui, ids, told)
}

/// The shared native case `behind_a_modal_surface_elsewhere`
/// (`tests/native/hover.rs`).
#[test]
fn nothing_behind_a_modal_surface_is_hovered() {
    let (mut ui, [outer, inner, elsewhere], told) = hovered_cards();
    let both = [("outer", true), ("inner", true)];
    let neither = [("inner", false), ("outer", false)];
    let modal = |ui: &mut HeadlessUi, on| {
        let prop = Prop::Modal(on);
        ui.apply_mutations(vec![Mutation::SetProp {
            id: elsewhere,
            prop,
        }]);
        told.take()
    };
    let point = |ui: &mut HeadlessUi, on| {
        let order = if on { [outer, inner] } else { [inner, outer] };
        order.into_iter().for_each(|id| ui.hover(id, on));
        told.take()
    };
    assert_eq!(point(&mut ui, true), both);
    for _ in 0..2 {
        assert_eq!(modal(&mut ui, true), neither, "it comes");
        assert_eq!(modal(&mut ui, false), both, "it goes");
    }
    assert_eq!(point(&mut ui, false), neither);
    assert_eq!(modal(&mut ui, true), []);
    assert_eq!(point(&mut ui, true), [], "onto them behind it");
    assert_eq!(modal(&mut ui, false), both, "it goes");
    assert_eq!(modal(&mut ui, true), neither, "again");
    assert_eq!(point(&mut ui, false), [], "away behind it");
    assert_eq!(modal(&mut ui, false), [], "the pointer is elsewhere");
    // What is in the modal surface, or after it, is in reach.
    modal(&mut ui, true);
    ui.hover(elsewhere, true);
    assert_eq!(modal(&mut ui, false), []);
}

/// A dialog that a hover shows, and that the end of the hover closes: the
/// reference tells each once, and does not go round for ever.
#[test]
fn a_dialog_while_hovered_is_told_once() {
    let told: Rc<RefCell<Vec<bool>>> = Rc::default();
    let app = {
        let told = told.clone();
        App::new().window(Window::new("Hover", move || {
            let told = told.clone();
            let shown: Rc<RefCell<Option<_>>> = Rc::default();
            let hover = move |on| {
                told.borrow_mut().push(on);
                let before = shown.take();
                if on {
                    let dialog = Dialog::new("Sure", || Text::new("Really?"));
                    *shown.borrow_mut() = Some(dialog.action(AlertAction::cancel()).show());
                } else if let Some(shown) = before {
                    shown.close();
                }
            };
            Surface::new().on_hover(hover).test_id("card").into()
        }))
    };
    let mut ui = HeadlessUi::new(app);
    let card = ui.find_by_test_id("card").unwrap();
    ui.hover(card, true);
    assert_eq!(told.take(), [true, false]);
    assert_eq!(ui.topmost_modal(WindowId(1)), None, "it is closed");
}

/// A backend asks the counts for the focus ring: a dialog and a popover count
/// as they open, and as they close with the focus; a plain overlay does not.
#[test]
fn dialogs_and_popovers_are_counted_as_they_open_and_close() {
    use aluminium_core::view::{show_overlay, OverlayPlacement};
    thread_local! {
        static CLOSE: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
    }
    let mut ui = app(|| {
        let inner = || Button::new("Inner").into();
        Column::new()
            .child(Button::new("Dialog").on_click(move || {
                let shown = Dialog::new("Sure?", inner).show();
                CLOSE.set(Some(Box::new(move || shown.close())));
            }))
            .child(Button::new("Popover").on_click(move || {
                let shown = Popover::new(inner).show();
                CLOSE.set(Some(Box::new(move || shown.close())));
            }))
            .child(Button::new("Plain").on_click(move || {
                let shown = show_overlay(OverlayPlacement::Center, inner);
                CLOSE.set(Some(Box::new(move || shown.close())));
            }))
            .child(Button::new("Close").on_click(|| CLOSE.take().unwrap()()))
            .into()
    });
    let counts = |ui: &HeadlessUi| {
        let counts = ui.core().surface_counts();
        (counts.opened, counts.closed)
    };
    assert_eq!(counts(&ui), (0, 0));
    for (opens, open, closed) in [
        ("Dialog", (1, 0), (1, 1)),
        ("Popover", (2, 1), (2, 2)),
        ("Plain", (2, 2), (2, 2)),
    ] {
        ui.click(opens);
        assert_eq!(counts(&ui), open, "{opens} opened");
        ui.click("Close");
        assert_eq!(counts(&ui), closed, "{opens} closed");
    }
}
