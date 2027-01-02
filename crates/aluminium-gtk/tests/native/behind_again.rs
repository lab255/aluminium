//! A dialog that comes in the middle of something the user does: the rest of
//! it does not reach what is behind the dialog.

use crate::harness::Case;
use aluminium_core::components::content::{
    Activation, BuildRows, Cell as TableCell, List, ListRow, Table, TableColumn, TableColumnWidth,
    TableLayout,
};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Date, Event, Key, ModalToolbar, Modifiers, Mutation, PointerEvent, PointerMask, PointerPhase,
    Prop, SplitPane,
};
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
use aluminium_core::{WidgetId, WidgetKind, WindowId};
use aluminium_gtk::{GtkTestDriver, TouchStep};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

pub const CASES: &[Case] = &[
    (
        "behind_again_a_key_let_go_elsewhere_is_so_at_once",
        a_key_let_go_elsewhere_is_so_at_once,
    ),
    (
        "behind_again_another_key_clicks_meanwhile",
        another_key_clicks_meanwhile,
    ),
    (
        "behind_again_a_key_let_go_is_let_go_everywhere",
        a_key_let_go_is_let_go_everywhere,
    ),
    (
        "behind_again_a_step_after_the_number_it_took",
        a_step_after_the_number_it_took,
    ),
    (
        "behind_again_a_click_that_selects_does_not_activate_too",
        a_click_that_selects_does_not_activate_too,
    ),
    (
        "behind_again_a_click_that_takes_a_number_does_not_press_too",
        a_click_that_takes_a_number_does_not_press_too,
    ),
    (
        "behind_again_return_that_opens_a_dialog_presses_nothing",
        return_that_opens_a_dialog_presses_nothing,
    ),
    (
        "behind_again_a_press_ends_with_cancel",
        a_press_ends_with_cancel,
    ),
    (
        "behind_again_a_dialog_the_cancel_closes_ends_every_press",
        a_dialog_the_cancel_closes_ends_every_press,
    ),
    (
        "behind_again_each_finger_has_its_own_row",
        each_finger_has_its_own_row,
    ),
    (
        "behind_again_a_dialog_after_the_release_ends_it_too",
        a_dialog_after_the_release_ends_it_too,
    ),
    (
        "behind_again_a_dialog_while_a_switch_moves_ends_it_too",
        a_dialog_while_a_switch_moves_ends_it_too,
    ),
    (
        "behind_again_a_press_from_before_clicks_nothing_after",
        a_press_from_before_clicks_nothing_after,
    ),
    (
        "behind_again_a_drag_over_cells_ends",
        a_drag_over_cells_ends,
    ),
    ("behind_again_a_columns_edge_stays", a_columns_edge_stays),
    (
        "behind_again_a_dragged_column_stays",
        a_dragged_column_stays,
    ),
    (
        "behind_again_a_dropped_column_is_the_one_that_was_dragged",
        a_dropped_column_is_the_one_that_was_dragged,
    ),
    (
        "behind_again_a_press_on_cells_that_takes_a_number_is_none",
        a_press_on_cells_that_takes_a_number_is_none,
    ),
    (
        "behind_again_a_held_key_does_not_click_after",
        a_held_key_does_not_click_after,
    ),
    (
        "behind_again_a_press_on_a_live_toolbar_goes_on",
        a_press_on_a_live_toolbar_goes_on,
    ),
    (
        "behind_again_the_windows_own_buttons_go_on",
        the_windows_own_buttons_go_on,
    ),
    (
        "behind_again_a_divider_moved_elsewhere_stays",
        a_divider_moved_elsewhere_stays,
    ),
    (
        "behind_again_assistive_technology_is_not_the_users_finger",
        assistive_technology_is_not_the_users_finger,
    ),
    (
        "behind_again_a_held_step_leaves_what_the_app_sets",
        a_held_step_leaves_what_the_app_sets,
    ),
    (
        "behind_again_a_key_let_go_elsewhere_is_forgotten",
        a_key_let_go_elsewhere_is_forgotten,
    ),
    ("behind_again_a_slider_stays", a_slider_stays),
    ("behind_again_a_divider_stays", a_divider_stays),
    ("behind_again_a_scroll_thumb_stays", a_scroll_thumb_stays),
];

const MAIN: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(300);
const STEP: Duration = Duration::from_millis(40);

thread_local! {
    /// No dialog is to come.
    static QUIET: Cell<bool> = const { Cell::new(false) };
    /// A dialog came and went by itself.
    static FLASHED: Cell<bool> = const { Cell::new(false) };
    static NOTICE: RefCell<Option<OverlayHandle>> = const { RefCell::new(None) };
}

/// Open a dialog with nothing in it, once.
fn notice() {
    if !QUIET.get() && NOTICE.with(|n| n.borrow().is_none()) {
        let shown = show_modal_overlay(OverlayPlacement::Center, || Text::new("Notice").into());
        NOTICE.set(Some(shown));
    }
}

/// [`notice`] with a field that closes it as it gets the focus: come and gone
/// before the user's next step.
fn flash() {
    if QUIET.replace(true) {
        return;
    }
    let gone = |has: bool| {
        if let Some(shown) = NOTICE.take().filter(|_| has) {
            shown.close();
            FLASHED.set(true);
        }
    };
    let content = move || TextInput::new().on_focus(gone).into();
    let shown = show_modal_overlay(OverlayPlacement::Center, content);
    NOTICE.set(Some(shown));
}

/// Has a dialog come, for a moment or to stay.
fn come(flashes: bool) {
    if flashes {
        flash();
    } else {
        notice();
    }
}

/// The dialog has come, and is there still if it was not a flash. Nothing
/// more comes.
fn came(driver: &mut GtkTestDriver, flashes: bool) {
    assert_eq!((FLASHED.get(), shown()), (flashes, !flashes), "the dialog");
    if !flashes {
        close(driver);
    }
    QUIET.set(true);
}

fn close(driver: &mut GtkTestDriver) {
    NOTICE.take().expect("a dialog").close();
    driver.flush();
    driver.pump(SETTLE);
}

fn boot(content: impl Fn() -> View + 'static) -> GtkTestDriver {
    boot_app(App::new().window(Window::new("Behind", content).size(500.0, 400.0)))
}

fn boot_app(app: App) -> GtkTestDriver {
    NOTICE.take();
    QUIET.set(false);
    FLASHED.set(false);
    let mut driver = GtkTestDriver::new(app).expect("GTK test driver");
    driver.pump(SETTLE);
    driver
}

/// A point of a widget.
type At = (f32, f32);

type Heard<T> = Rc<RefCell<Vec<T>>>;

fn nth(driver: &GtkTestDriver, kind: WidgetKind, n: usize) -> WidgetId {
    let all = driver.widgets().into_iter();
    all.filter(|(_, k)| *k == kind)
        .nth(n)
        .expect("the widget")
        .0
}

/// The native widget of the only `kind`.
fn native(driver: &GtkTestDriver, kind: WidgetKind) -> gtk4::Widget {
    driver
        .native_widget(nth(driver, kind, 0))
        .expect("its widget")
}

fn middle(widget: &gtk4::Widget) -> At {
    (widget.width() as f32 / 2.0, widget.height() as f32 / 2.0)
}

fn shown() -> bool {
    NOTICE.with(|n| n.borrow().is_some())
}

/// Press the primary button at `from` of `widget`, move to each of `to`, and
/// release it there.
fn drag(driver: &mut GtkTestDriver, widget: &gtk4::Widget, from: At, to: &[At]) {
    begin(driver, widget, from);
    for at in to {
        go_on(driver, widget, *at);
    }
    release(driver);
}

fn begin(driver: &mut GtkTestDriver, widget: &gtk4::Widget, at: At) {
    go_on(driver, widget, at);
    driver.pointer_button(1, true).unwrap();
    driver.pump(STEP);
}

fn go_on(driver: &mut GtkTestDriver, widget: &gtk4::Widget, (x, y): At) {
    driver.pointer_move_over(widget, x, y).unwrap();
    driver.pump(STEP);
}

fn release(driver: &mut GtkTestDriver) {
    driver.pointer_button(1, false).unwrap();
    driver.pump(SETTLE);
}

/// "7" typed over a 1, then a step up, by the key or the button: the step
/// takes the 7 first, which has a dialog come.
fn a_step_after_the_number_it_took() {
    for (by_key, flashes) in [(true, false), (false, false), (true, true), (false, true)] {
        let heard: Heard<f64> = Rc::default();
        let hears = heard.clone();
        let mut driver = boot(move || {
            let hears = hears.clone();
            let field = NumberInput::new(0.0, 100.0).value(|| 1.0).step(1.0);
            let field = field.on_change(move |v| {
                hears.borrow_mut().push(v);
                come(flashes);
            });
            // (Something disabled has the backend look at every value again as
            // the dialog goes.)
            let off = Checkbox::new("Off").enabled(|| false);
            Column::new().child(field).child(off).into()
        });
        let id = nth(&driver, WidgetKind::NumberInput, 0);
        driver.perform(id, NativeAction::Focus);
        driver.pump(SETTLE);
        let spin = native(&driver, WidgetKind::NumberInput);
        let spin = spin.downcast::<gtk4::SpinButton>().expect("a spin button");
        spin.select_region(0, -1);
        driver.type_text(MAIN, "7");
        driver.pump(SETTLE);
        if by_key {
            driver.key_press(MAIN, Key::ArrowUp, Modifiers::NONE);
        } else {
            let more = spin.last_child().expect("its button");
            let at = middle(&more);
            begin(&mut driver, &more, at);
            // (Held, it steps again and again.)
            driver.run_for(Duration::from_secs(1));
            release(&mut driver);
        }
        driver.pump(SETTLE);
        let case = format!("by key: {by_key}, flashes: {flashes}");
        assert_eq!(*heard.borrow(), [7.0], "{case}");
        assert_eq!(spin.text(), "7", "{case}");
        came(&mut driver, flashes);
    }
}

/// One click selects a row and activates it: never with a dialog there, which
/// the selection has come. What activated is told whether it was.
fn a_click_that_selects_does_not_activate_too() {
    for (composed, flashes) in [(true, false), (false, false), (true, true), (false, true)] {
        let selected = signal(None::<u32>);
        let opened: Heard<bool> = Rc::default();
        let opens = opened.clone();
        let mut driver = boot(move || {
            effect(move || {
                if selected.get().is_some() {
                    come(flashes);
                }
            });
            let opens = opens.clone();
            let activated = move |_: Vec<u32>| {
                opens.borrow_mut().push(shown());
            };
            if composed {
                let row = |i: &u32| ListRow::new(format!("Row {i}"));
                let list = List::new(|| (0..5u32).collect(), |i: &u32| *i, row);
                let list = list
                    .build_rows(BuildRows::All)
                    .selection(selected)
                    .on_activate(activated);
                list.activation(Activation::SingleClick).into()
            } else {
                let cell = |i: &u32| TableCell::text(format!("Row {i}"));
                let table = Table::new(|| (0..5u32).collect(), |i: &u32| *i);
                let table = table
                    .label("Rows")
                    .column(TableColumn::new("name", "Name", cell));
                let table = table.selection(selected).on_activate(activated);
                table.activation(Activation::SingleClick).into()
            }
        });
        let all = driver.widgets();
        let table = all.iter().find(|(_, k)| *k == WidgetKind::Table);
        let click = |driver: &mut GtkTestDriver, row: u32| match table {
            Some((id, _)) => driver.click_table_row(*id, row, Modifiers::NONE).unwrap(),
            None => {
                let name = format!("Row {row}");
                let named = |id| driver.snapshot(id).and_then(|s| s.text) == Some(name.clone());
                let mut all = driver.widgets().into_iter().map(|(id, _)| id);
                let text = all.find(|id| named(*id)).expect("the row's text");
                let text = driver.native_widget(text).unwrap();
                let at = middle(&text);
                drag(driver, &text, at, &[]);
            }
        };
        click(&mut driver, 2);
        driver.pump(SETTLE);
        assert_eq!(selected.get_untracked(), Some(2));
        let case = format!("composed: {composed}, flashes: {flashes}");
        assert!(opened.borrow().is_empty(), "{case}");
        // Another click, once it has closed, does both.
        came(&mut driver, flashes);
        click(&mut driver, 3);
        driver.pump(SETTLE);
        assert_ne!(selected.get_untracked(), Some(2));
        assert_eq!(opened.borrow().len(), 1, "{case}");
    }
}

/// A number is typed, and another control clicked: the press takes the
/// number, which has a dialog come. A click after it has closed presses.
fn a_click_that_takes_a_number_does_not_press_too() {
    let kinds = [
        WidgetKind::Button,
        WidgetKind::Checkbox,
        WidgetKind::Table,
        WidgetKind::DatePicker,
    ];
    let cases = kinds.into_iter();
    for (kind, flashes) in cases.flat_map(|kind| [(kind, false), (kind, true)]) {
        let heard: Heard<String> = Rc::default();
        let hears = heard.clone();
        let mut driver = boot(move || {
            let (hears, presses) = (hears.clone(), hears.clone());
            let field = NumberInput::new(0.0, 100.0).value(|| 1.0);
            let field = field.on_change(move |v| {
                hears.borrow_mut().push(format!("{v}"));
                come(flashes);
            });
            let press = move || presses.borrow_mut().push("pressed".into());
            let pad: View = match kind {
                WidgetKind::Button => Button::new("Press").on_click(press).into(),
                WidgetKind::Table => {
                    let selected = signal(None::<u32>);
                    effect(move || {
                        if selected.get().is_some() {
                            press();
                        }
                    });
                    let cell = |i: &u32| TableCell::text(format!("Row {i}"));
                    let table = Table::new(|| (0..5u32).collect(), |i: &u32| *i);
                    let table = table.column(TableColumn::new("name", "Name", cell));
                    table.selection(selected).into()
                }
                WidgetKind::DatePicker => {
                    let day = Date::new(2026, 3, 10).unwrap();
                    let date = DatePicker::new(signal(day));
                    let date = date.style(DatePickerStyle::Calendar);
                    date.on_change(move |_| press()).into()
                }
                _ => Checkbox::new("Check").on_toggle(move |_| press()).into(),
            };
            Column::new().child(field).child(pad).into()
        });
        let field = nth(&driver, WidgetKind::NumberInput, 0);
        driver.perform(field, NativeAction::Focus);
        driver.pump(SETTLE);
        let spin = native(&driver, WidgetKind::NumberInput);
        let spin = spin.downcast::<gtk4::SpinButton>().expect("a spin button");
        spin.select_region(0, -1);
        driver.type_text(MAIN, "7");
        let mut pad = native(&driver, kind);
        if kind == WidgetKind::Table {
            pad = row(&pad, 2);
        }
        if kind == WidgetKind::DatePicker {
            let day = |w: &gtk4::Widget| {
                let label = w.downcast_ref::<gtk4::Label>();
                w.has_css_class("day-number") && label.is_some_and(|l| l.text() == "17")
            };
            pad = super::behind::find(&pad, &day).expect("the 17th");
        }
        let at = middle(&pad);
        drag(&mut driver, &pad, at, &[]);
        assert_eq!(*heard.borrow(), ["7"], "{kind:?}, flashes: {flashes}");
        came(&mut driver, flashes);
        drag(&mut driver, &pad, at, &[]);
        assert_eq!(*heard.borrow(), ["7", "pressed"], "{kind:?}");
    }
}

/// A surface that is pressed, or dragged, has a dialog come: that ends what
/// the user does to it, where it was last heard of.
fn a_press_ends_with_cancel() {
    use PointerPhase::{Cancel, Down, Move, Up};
    let steps = [Down, Move, Up].into_iter();
    let cases = steps.flat_map(|on| [(on, false), (on, true)]);
    // Beneath a text the window handles the press (a tooltip makes GTK pick
    // the text).
    for (beneath, (on, flashes)) in cases.flat_map(|case| [(false, case), (true, case)]) {
        let heard: Heard<(PointerPhase, f32)> = Rc::default();
        let clicks = Rc::new(Cell::new(0));
        let (hears, clicked) = (heard.clone(), clicks.clone());
        let mut driver = boot(move || {
            let (hears, clicked) = (hears.clone(), clicked.clone());
            let pad = Surface::new().width(200.0).height(40.0);
            let pad = pad.on_click(move || clicked.set(clicked.get() + 1));
            let mask = PointerMask::PRESS | PointerMask::DRAG;
            let pad = pad.on_pointer_events(mask, move |e: PointerEvent| {
                hears.borrow_mut().push((e.phase, e.x));
                if e.phase == on {
                    come(flashes);
                }
            });
            let up = Edges {
                top: -40.0,
                ..Edges::default()
            };
            let over = Surface::new().width(200.0).height(40.0).margin(up);
            let over = beneath.then(|| over.tooltip("Over"));
            let all = Column::new().child(pad);
            match over {
                Some(over) => all.child(over).into(),
                None => all.into(),
            }
        });
        let id = nth(&driver, WidgetKind::Surface, 0);
        let pad = driver.native_widget(id).unwrap();
        let (x, y) = middle(&pad);
        drag(&mut driver, &pad, (x, y), &[(x + 10.0, y), (x + 20.0, y)]);
        let case = format!("on {on:?}, flashes: {flashes}, beneath: {beneath}");
        let expected = match on {
            Down => vec![(Down, 100.0), (Cancel, 100.0)],
            Move => vec![(Down, 100.0), (Move, 110.0), (Cancel, 110.0)],
            _ => vec![(Down, 100.0), (Move, 110.0), (Move, 120.0), (Up, 120.0)],
        };
        assert_eq!(*heard.borrow(), expected, "{case}");
        assert_eq!(clicks.get(), 0, "clicked, {case}");
        came(&mut driver, flashes);
        // Assistive technology is no part of that press.
        driver.perform(id, NativeAction::Click);
        assert_eq!(clicks.get(), 1, "{case}");
        drag(&mut driver, &pad, (x, y), &[]);
        assert_eq!(clicks.get(), 2, "{case}");
    }
}

/// The text of row `n` of `table`.
fn row(table: &gtk4::Widget, n: u32) -> gtk4::Widget {
    let text = |w: &gtk4::Widget| {
        let label = w.downcast_ref::<gtk4::Label>();
        label.is_some_and(|label| label.text() == format!("Row {n}"))
    };
    super::behind::find(table, &text).expect("the row's text")
}

/// A surface's press has a dialog come, and the end of that press has it go.
/// It ends what is under a finger all the same, which nobody has told yet:
/// neither the button there nor the row is clicked.
fn a_dialog_the_cancel_closes_ends_every_press() {
    for under in ["nothing", "button", "row"] {
        let clicks = Rc::new(Cell::new(0));
        let heard: Heard<PointerPhase> = Rc::default();
        let (hears, clicked) = (heard.clone(), clicks.clone());
        let mut driver = boot(move || {
            let (hears, clicked) = (hears.clone(), clicked.clone());
            let click = move || clicked.set(clicked.get() + 1);
            let pad = Surface::new().width(200.0).height(40.0);
            let mask = PointerMask::PRESS | PointerMask::DRAG;
            let pad = pad.on_click(click.clone());
            let pad = pad.on_pointer_events(mask, move |e: PointerEvent| {
                hears.borrow_mut().push(e.phase);
                match e.phase {
                    PointerPhase::Down => notice(),
                    PointerPhase::Cancel => {
                        NOTICE.take().expect("a dialog").close();
                        QUIET.set(true);
                    }
                    _ => {}
                }
            });
            let button = Button::new("Press").on_click(click.clone());
            let cell = |i: &u32| TableCell::text(format!("Row {i}"));
            let table = Table::new(|| (0..5u32).collect(), |i: &u32| *i);
            let table = table.column(TableColumn::new("name", "Name", cell));
            let table = table.selection(signal(None)).on_activate(move |_| click());
            let table = table.activation(Activation::SingleClick);
            Column::new().child(pad).child(button).child(table).into()
        });
        let under_it = match under {
            "nothing" => None,
            "button" => Some(native(&driver, WidgetKind::Button)),
            _ => Some(row(&native(&driver, WidgetKind::Table), 2)),
        };
        let touch = |driver: &mut GtkTestDriver, step| {
            let Some(on) = &under_it else { return };
            driver.touch_widget(on, 1, step, middle(on)).unwrap();
            driver.pump(STEP);
        };
        touch(&mut driver, TouchStep::Begin);
        let pad = native(&driver, WidgetKind::Surface);
        let at = middle(&pad);
        begin(&mut driver, &pad, at);
        touch(&mut driver, TouchStep::End);
        release(&mut driver);
        assert_eq!(*heard.borrow(), [PointerPhase::Down, PointerPhase::Cancel]);
        assert_eq!(clicks.get(), 0, "{under}");
        touch(&mut driver, TouchStep::Begin);
        touch(&mut driver, TouchStep::End);
        drag(&mut driver, &pad, at, &[]);
        let both = 1 + i32::from(under != "nothing");
        assert_eq!(clicks.get(), both, "{under}");
    }
}

/// A finger holds a row, and another comes and goes in the same table: the
/// row is clicked as the first one is let go, once.
fn each_finger_has_its_own_row() {
    for other in [4, 2] {
        let opened: Heard<Vec<u32>> = Rc::default();
        let opens = opened.clone();
        let mut driver = boot(move || {
            let opens = opens.clone();
            let cell = |i: &u32| TableCell::text(format!("Row {i}"));
            let table = Table::new(|| (0..6u32).collect(), |i: &u32| *i);
            let table = table.column(TableColumn::new("name", "Name", cell));
            let table = table.selection(signal(None));
            let table = table.on_activate(move |rows| opens.borrow_mut().push(rows));
            table.activation(Activation::SingleClick).into()
        });
        let table = native(&driver, WidgetKind::Table);
        let (one, two) = (row(&table, 2), row(&table, other));
        let touch = |driver: &mut GtkTestDriver, finger, step| {
            let on = if finger == 1 { &one } else { &two };
            driver.touch_widget(on, finger, step, middle(on)).unwrap();
            driver.pump(STEP);
        };
        touch(&mut driver, 1, TouchStep::Begin);
        touch(&mut driver, 2, TouchStep::Begin);
        touch(&mut driver, 2, TouchStep::End);
        driver.pump(SETTLE);
        assert!(opened.borrow().is_empty(), "{:?}", opened.borrow());
        touch(&mut driver, 1, TouchStep::End);
        driver.pump(SETTLE);
        assert_eq!(*opened.borrow(), [[2]], "the other on {other}");
    }
}

/// A row's click is told once GTK is done with the release, and a column's
/// drop once it has moved it: not if a dialog came by then, gone or not.
fn a_dialog_after_the_release_ends_it_too() {
    for flashes in [false, true] {
        let opened: Heard<Vec<u32>> = Rc::default();
        let opens = opened.clone();
        let layout = signal(TableLayout::default());
        let mut driver = boot(move || {
            let opens = opens.clone();
            let open = Button::new("Open").on_click(move || come(flashes));
            let cell = |i: &u32| TableCell::text(format!("Row {i}"));
            let table = Table::new(|| (0..5u32).collect(), |i: &u32| *i);
            let table = table.column(TableColumn::new("name", "Name", cell));
            let table = table.column(TableColumn::new("other", "Other", |_: &u32| {
                TableCell::text("-")
            }));
            let table = table.layout(layout).reorderable_columns(true);
            let table = table.selection(signal(None));
            let table = table.on_activate(move |rows| opens.borrow_mut().push(rows));
            let table = table.activation(Activation::SingleClick);
            Column::new().child(open).child(table).into()
        });
        let open = native(&driver, WidgetKind::Button);
        let open = open.downcast::<gtk4::Button>().expect("a button");
        let table = native(&driver, WidgetKind::Table);
        // The window hears of the release last.
        let window = table.root().expect("its window");
        let last = gtk4::EventControllerLegacy::new();
        let opens = open.clone();
        last.connect_event(move |_, event| {
            if event.event_type() == gtk4::gdk::EventType::ButtonRelease {
                opens.emit_clicked();
            }
            gtk4::glib::Propagation::Proceed
        });
        window.add_controller(last.clone());
        let on = row(&table, 2);
        let at = middle(&on);
        drag(&mut driver, &on, at, &[]);
        assert!(opened.borrow().is_empty(), "flashes: {flashes}");
        came(&mut driver, flashes);
        // (On the same row it might be a double click.)
        drag(&mut driver, &row(&table, 3), at, &[]);
        assert_eq!(*opened.borrow(), [[3]], "flashes: {flashes}");
        window.remove_controller(&last);

        let view = driver
            .table_view(nth(&driver, WidgetKind::Table, 0))
            .unwrap();
        let view = view.downcast::<gtk4::ColumnView>().unwrap();
        let drop = || {
            let column = view.columns().item(1);
            view.insert_column(0, &column.and_downcast().unwrap());
        };
        let order = || layout.with_untracked(|l| l.order.clone());
        QUIET.set(false);
        FLASHED.set(false);
        drop();
        open.emit_clicked();
        driver.pump(SETTLE);
        assert!(order().is_empty(), "flashes: {flashes}, {:?}", order());
        came(&mut driver, flashes);
        drop();
        driver.pump(SETTLE);
        assert_eq!(order(), ["other", "name"]);
    }
}

/// A switch turns once it has moved there: not if a dialog came meanwhile,
/// whatever else is pressed by then.
fn a_dialog_while_a_switch_moves_ends_it_too() {
    let settings = gtk4::Settings::default().expect("GTK settings");
    let was = settings.is_gtk_enable_animations();
    settings.set_gtk_enable_animations(true);
    let flashing =
        ["nothing", "a while", "a key", "a key elsewhere", "by a key"].map(|by| (by, true));
    for (meanwhile, flashes) in [("nothing", false)].into_iter().chain(flashing) {
        let on = signal(false);
        let content = move || {
            let open = Button::new("Open").on_click(move || come(flashes));
            let open = open.shortcut(Shortcut::new(Key::F(5), Modifiers::NONE));
            Column::new()
                .child(open)
                .child(Switch::new().bind(on))
                .child(Checkbox::new("Off").enabled(|| false))
                .into()
        };
        let other = Window::new("Other", || TextInput::new().into()).size(200.0, 100.0);
        let app = App::new().window(Window::new("Behind", content).size(300.0, 200.0));
        let app = match meanwhile {
            "a key elsewhere" => app.window(other),
            _ => app,
        };
        let mut driver = boot_app(app);
        let open = native(&driver, WidgetKind::Button);
        let open = open.downcast::<gtk4::Button>().expect("a button");
        let pad = native(&driver, WidgetKind::Switch);
        let pad = super::behind::find(&pad, &|w| w.is::<gtk4::Switch>()).expect("a switch");
        let pad = pad.downcast::<gtk4::Switch>().unwrap();
        let at = middle(pad.upcast_ref());
        let case = format!("{meanwhile}, flashes: {flashes}");
        begin(&mut driver, pad.upcast_ref(), at);
        driver.pointer_button(1, false).unwrap();
        match meanwhile {
            // (The handle is on its way.)
            "a while" => driver.run_for(Duration::from_millis(50)),
            "a key" => driver.key_press(MAIN, Key::F(7), Modifiers::NONE),
            "a key elsewhere" => driver.key_press(WindowId(2), Key::F(7), Modifiers::NONE),
            _ => {}
        }
        assert!(!pad.is_active(), "it turned at once, {case}");
        match meanwhile {
            "a while" | "a key" | "a key elsewhere" | "nothing" => open.emit_clicked(),
            _ => driver.key_press(MAIN, Key::F(5), Modifiers::NONE),
        }
        driver.run_for(SETTLE);
        assert!(!on.get_untracked(), "{case}");
        came(&mut driver, flashes);
        assert!(!pad.is_active(), "{case}");
        let handle = super::behind::find(pad.upcast_ref(), &|w| w.css_name() == "slider");
        let handle = handle
            .and_then(|h| h.compute_bounds(&pad))
            .expect("a handle");
        assert!(handle.x() < 2.0, "its handle is at {}, {case}", handle.x());
        drag(&mut driver, pad.upcast_ref(), at, &[]);
        driver.run_for(SETTLE);
        assert!(on.get_untracked(), "{case}");
    }
    settings.set_gtk_enable_animations(was);
}

/// Return in a control, whose answer has a dialog come, stays its own: it
/// presses no default button, not the window's once the dialog has gone either.
fn return_that_opens_a_dialog_presses_nothing() {
    for (kind, flashes) in [
        WidgetKind::TextInput,
        WidgetKind::NumberInput,
        WidgetKind::DatePicker,
        WidgetKind::Surface,
    ]
    .into_iter()
    .flat_map(|kind| [(kind, false), (kind, true)])
    {
        let presses = Rc::new(Cell::new(0));
        let pressed = presses.clone();
        let mut driver = boot(move || {
            let pressed = pressed.clone();
            let answer = move || come(flashes);
            let control: View = match kind {
                WidgetKind::TextInput => TextInput::new().on_submit(answer).into(),
                WidgetKind::NumberInput => NumberInput::new(0.0, 100.0)
                    .value(|| 1.0)
                    .on_change(move |_| answer())
                    .into(),
                WidgetKind::DatePicker => {
                    let date = signal(Date::new(2026, 3, 10).unwrap());
                    DatePicker::new(date)
                        .style(DatePickerStyle::Calendar)
                        .commit(DateCommit::OnEnd)
                        .on_change(move |_| answer())
                        .into()
                }
                _ => Surface::new()
                    .width(60.0)
                    .height(30.0)
                    .focusable(true)
                    .on_key_down(move |_, _| answer())
                    .into(),
            };
            let ok = Button::new("OK").role(ButtonRole::Default);
            let ok = ok.on_click(move || pressed.set(pressed.get() + 1));
            Column::new().child(control).child(ok).into()
        });
        let case = format!("{kind:?}, flashes: {flashes}");
        let id = nth(&driver, kind, 0);
        driver.perform(id, NativeAction::Focus);
        driver.pump(SETTLE);
        match kind {
            WidgetKind::NumberInput => {
                let spin = native(&driver, kind).downcast::<gtk4::SpinButton>();
                spin.expect("a spin button").select_region(0, -1);
                driver.type_text(MAIN, "7");
            }
            WidgetKind::DatePicker => {
                driver.key_press(MAIN, Key::ArrowRight, Modifiers::NONE);
                driver.key_press(MAIN, Key::Space, Modifiers::NONE);
            }
            _ => {}
        }
        driver.pump(SETTLE);
        driver.key_press(MAIN, Key::Enter, Modifiers::NONE);
        driver.pump(SETTLE);
        came(&mut driver, flashes);
        assert_eq!(presses.get(), 0, "{case}");
        // The next one is the window's too.
        driver.perform(id, NativeAction::Focus);
        driver.pump(SETTLE);
        driver.key_press(MAIN, Key::Enter, Modifiers::NONE);
        driver.pump(SETTLE);
        assert_eq!(presses.get(), 1, "{case}");
    }
}

/// Space holds a button that has the focus, which clicks as it is let go or a
/// while later. A dialog comes and goes by itself before that: no click, not
/// of the key's repeats either.
fn a_held_key_does_not_click_after() {
    for (what, let_go) in [
        ("button", true),
        ("button", false),
        ("list", false),
        ("toolbar", true),
        ("toolbar", false),
    ] {
        let heard: Heard<&str> = Rc::default();
        let hears = heard.clone();
        let click = move || {
            let hears = hears.clone();
            move || hears.borrow_mut().push("clicked")
        };
        let (in_content, in_toolbar) = (click.clone(), click);
        let content = move || {
            Column::new()
                .child(Button::new("Open").on_click(flash))
                .child(Button::new("Press").on_click(in_content()))
                .child(Select::new(["One", "Two"]))
                .into()
        };
        let window = Window::new("Behind", content).size(400.0, 300.0);
        let window = window.toolbar(move || {
            let pin = ToolbarItem::button("Pin").checked(|| false);
            Toolbar::new().item(pin.on_action(in_toolbar()))
        });
        let mut driver = boot_app(App::new().window(window));
        let open = native(&driver, WidgetKind::Button);
        let open = open.downcast::<gtk4::Button>().expect("a button");
        let on = match what {
            "button" => nth(&driver, WidgetKind::Button, 1),
            _ => nth(&driver, WidgetKind::Select, 0),
        };
        let mut on = driver.native_widget(on).expect("its widget");
        let list = on.last_child().and_downcast::<gtk4::Popover>();
        if what == "toolbar" {
            let items = driver.toolbar_widgets(MAIN).into_iter();
            on = items.filter_map(|(_, w)| w).next().expect("the toolbar's");
        }
        let listed = || list.as_ref().is_some_and(|list| list.is_mapped());
        let case = format!("{what}, let go: {let_go}");
        on.child_focus(gtk4::DirectionType::TabForward);
        driver.pump(STEP);
        driver.hold_key(Key::Space, true).unwrap();
        assert!(heard.borrow().is_empty() && !listed(), "at once: {case}");
        open.emit_clicked();
        driver.pump(STEP);
        assert!(FLASHED.get(), "no dialog, {case}");
        if !let_go {
            // Long enough for the key to repeat.
            driver.run_for(Duration::from_millis(1500));
        }
        driver.hold_key(Key::Space, false).unwrap();
        driver.run_for(SETTLE);
        assert!(heard.borrow().is_empty(), "{case}: {:?}", heard.borrow());
        assert!(!listed(), "{case}: its list is open");
        if let Some(pin) = on.downcast_ref::<gtk4::ToggleButton>() {
            assert!(!pin.is_active(), "{case}: it shows as pressed");
        }
        on.child_focus(gtk4::DirectionType::TabForward);
        driver.key_press(MAIN, Key::Space, Modifiers::NONE);
        driver.run_for(SETTLE);
        assert!(heard.borrow().len() == 1 || listed(), "the next, {case}");
    }
}

/// Space holds a button as a dialog comes and goes, and Return presses the
/// button before Space would have: that is one click, and Space's none, also
/// where GTK gives Space its click because a third key is let go.
fn another_key_clicks_meanwhile() {
    // (Space clicks after a quarter of a second, which a slow machine needs.)
    let came = (0..10).any(|_| return_clicks_before_space());
    assert!(came, "Space's click was always due first");
}

/// Whether Return, and the third key, came in time.
fn return_clicks_before_space() -> bool {
    let clicks = Rc::new(Cell::new(0));
    let clicked = clicks.clone();
    let mut driver = boot(move || {
        let clicked = clicked.clone();
        let press = Button::new("Press").on_click(move || clicked.set(clicked.get() + 1));
        let open = Button::new("Open").on_click(flash);
        Column::new().child(open).child(press).into()
    });
    let open = native(&driver, WidgetKind::Button);
    let open = open.downcast::<gtk4::Button>().expect("a button");
    let press = driver.native_widget(nth(&driver, WidgetKind::Button, 1));
    let press = press.expect("its widget");
    press.child_focus(gtk4::DirectionType::TabForward);
    driver.pump(STEP);
    driver.hold_key(Key::Space, true).unwrap();
    open.emit_clicked();
    press.child_focus(gtk4::DirectionType::TabForward);
    assert!(FLASHED.get(), "no dialog");
    let waits = || press.has_css_class("keyboard-activating");
    let let_go = |driver: &mut GtkTestDriver| {
        driver.hold_key(Key::Space, false).unwrap();
        false
    };
    driver.hold_key(Key::Enter, true).unwrap();
    if !waits() {
        driver.hold_key(Key::Enter, false).unwrap();
        return let_go(&mut driver);
    }
    assert_eq!(clicks.get(), 1, "Return's");
    driver.hold_key(Key::Enter, false).unwrap();
    driver.hold_key(Key::F(7), true).unwrap();
    let in_time = waits();
    driver.hold_key(Key::F(7), false).unwrap();
    if !in_time {
        return let_go(&mut driver);
    }
    assert!(!waits(), "GTK's click is still to come");
    assert_eq!(clicks.get(), 1, "as another key is let go");
    // Long enough for Space to repeat.
    driver.run_for(Duration::from_millis(1500));
    driver.hold_key(Key::Space, false).unwrap();
    driver.run_for(SETTLE);
    assert_eq!(clicks.get(), 1, "Space's");
    true
}

/// A key that steps a number is held as the focus goes to another field, and
/// a repeat has a dialog come and go there. Let go, it is let go for both.
fn a_key_let_go_is_let_go_everywhere() {
    let heard: Heard<f64> = Rc::default();
    let hears = heard.clone();
    let mut driver = boot(move || {
        let (hears, number) = (hears.clone(), signal(1.0f64));
        let first = NumberInput::new(0.0, 100.0).step(1.0);
        let field = NumberInput::new(0.0, 100.0).step(1.0);
        let field = field.value(move || number.get()).on_change(move |v| {
            hears.borrow_mut().push(v);
            number.set(v);
            flash();
        });
        Column::new().child(first).child(field).into()
    });
    let fields = [0, 1].map(|n| nth(&driver, WidgetKind::NumberInput, n));
    driver.perform(fields[0], NativeAction::Focus);
    driver.pump(SETTLE);
    driver.hold_key(Key::ArrowUp, true).unwrap();
    driver.pump(STEP);
    driver.perform(fields[1], NativeAction::Focus);
    assert!(heard.borrow().is_empty());
    // Long enough for the key to repeat.
    driver.run_for(Duration::from_millis(1500));
    assert_eq!(*heard.borrow(), [2.0]);
    came(&mut driver, true);
    driver.hold_key(Key::ArrowUp, false).unwrap();
    driver.pump(SETTLE);
    driver.key_press(MAIN, Key::ArrowUp, Modifiers::NONE);
    driver.pump(SETTLE);
    assert_eq!(*heard.borrow(), [2.0, 3.0]);
}

/// The key that steps a number is held, and its first step has a dialog come
/// and go. The app sets another number then: the key's repeats leave that.
fn a_held_step_leaves_what_the_app_sets() {
    let heard: Heard<f64> = Rc::default();
    let hears = heard.clone();
    let number = signal(1.0f64);
    let mut driver = boot(move || {
        let hears = hears.clone();
        let field = NumberInput::new(0.0, 100.0).step(1.0);
        let field = field.value(move || number.get()).on_change(move |v| {
            hears.borrow_mut().push(v);
            number.set(v);
            flash();
        });
        field.into()
    });
    let id = nth(&driver, WidgetKind::NumberInput, 0);
    driver.perform(id, NativeAction::Focus);
    driver.pump(SETTLE);
    let spin = native(&driver, WidgetKind::NumberInput);
    let spin = spin.downcast::<gtk4::SpinButton>().expect("a spin button");
    driver.hold_key(Key::ArrowUp, true).unwrap();
    driver.pump(STEP);
    assert_eq!(*heard.borrow(), [2.0]);
    came(&mut driver, true);
    number.set(50.0);
    driver.flush();
    // Long enough for the key to repeat.
    driver.run_for(Duration::from_millis(1500));
    driver.hold_key(Key::ArrowUp, false).unwrap();
    driver.pump(SETTLE);
    assert_eq!(*heard.borrow(), [2.0]);
    assert_eq!(spin.text(), "50");
    driver.key_press(MAIN, Key::ArrowUp, Modifiers::NONE);
    driver.pump(SETTLE);
    assert_eq!(*heard.borrow(), [2.0, 51.0]);
}

/// A key is let go in another window, also one the backend knows nothing of,
/// where the first hears nothing of it. Pressed there again, it is another
/// press.
fn a_key_let_go_elsewhere_is_forgotten() {
    for of_the_app in [true, false] {
        let_go_elsewhere(of_the_app);
    }
}

fn let_go_elsewhere(of_the_app: bool) {
    let clicks = Rc::new(Cell::new(0));
    let clicked = clicks.clone();
    let content = move || {
        let clicked = clicked.clone();
        let press = Button::new("Press").on_click(move || clicked.set(clicked.get() + 1));
        let open = Button::new("Open").on_click(flash);
        Column::new().child(open).child(press).into()
    };
    let app = App::new().window(Window::new("Behind", content).size(300.0, 200.0));
    let other = Window::new("Other", || Text::new("Other").into()).size(200.0, 100.0);
    let mut driver = boot_app(app.window(other));
    let open = native(&driver, WidgetKind::Button);
    let open = open.downcast::<gtk4::Button>().expect("a button");
    let press = driver.native_widget(nth(&driver, WidgetKind::Button, 1));
    let press = press.expect("its widget");
    let go_to = |driver: &mut GtkTestDriver, window| {
        driver.apply_mutations(vec![Mutation::FocusWindow { window }]);
        driver.run_for(SETTLE);
    };
    let window = press.root().and_downcast::<gtk4::Window>().unwrap();
    go_to(&mut driver, MAIN);
    press.child_focus(gtk4::DirectionType::TabForward);
    driver.hold_key(Key::Space, true).unwrap();
    open.emit_clicked();
    driver.pump(STEP);
    assert!(FLASHED.get(), "no dialog");
    let stranger = gtk4::Window::new();
    stranger.set_default_size(200, 100);
    match of_the_app {
        true => go_to(&mut driver, WindowId(2)),
        false => {
            stranger.present();
            driver.run_for(SETTLE);
        }
    }
    assert!(!window.is_active(), "it is active still");
    driver.hold_key(Key::Space, false).unwrap();
    stranger.destroy();
    go_to(&mut driver, MAIN);
    assert!(window.is_active(), "it is not active");
    assert_eq!(clicks.get(), 0);
    press.child_focus(gtk4::DirectionType::TabForward);
    driver.key_press(MAIN, Key::Space, Modifiers::NONE);
    driver.run_for(SETTLE);
    assert_eq!(clicks.get(), 1);
}

/// The key that steps a number, and is over since, is let go in the app's
/// other window, and the first is active again at once: the key is not down.
fn a_key_let_go_elsewhere_is_so_at_once() {
    let heard: Heard<f64> = Rc::default();
    let hears = heard.clone();
    let content = move || {
        let (hears, number) = (hears.clone(), signal(1.0f64));
        let field = NumberInput::new(0.0, 100.0).step(1.0);
        let field = field.value(move || number.get()).on_change(move |v| {
            hears.borrow_mut().push(v);
            number.set(v);
            flash();
        });
        field.into()
    };
    let app = App::new().window(Window::new("Behind", content).size(300.0, 200.0));
    let other = Window::new("Other", || Text::new("Other").into()).size(200.0, 100.0);
    let mut driver = boot_app(app.window(other));
    let field = native(&driver, WidgetKind::NumberInput);
    let window = field.root().and_downcast::<gtk4::Window>().unwrap();
    let go_to = |driver: &mut GtkTestDriver, to: WindowId| {
        driver.apply_mutations(vec![Mutation::FocusWindow { window: to }]);
        let since = std::time::Instant::now();
        while window.is_active() != (to == MAIN) {
            assert!(since.elapsed() < Duration::from_secs(5), "{to:?}");
            driver.run_for(Duration::from_millis(2));
        }
    };
    go_to(&mut driver, MAIN);
    let id = nth(&driver, WidgetKind::NumberInput, 0);
    driver.perform(id, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.hold_key(Key::ArrowUp, true).unwrap();
    driver.pump(STEP);
    assert_eq!(*heard.borrow(), [2.0]);
    came(&mut driver, true);
    go_to(&mut driver, WindowId(2));
    driver.hold_key(Key::ArrowUp, false).unwrap();
    go_to(&mut driver, MAIN);
    driver.hold_key(Key::ArrowUp, true).unwrap();
    driver.hold_key(Key::ArrowUp, false).unwrap();
    driver.pump(SETTLE);
    assert_eq!(*heard.borrow(), [2.0, 3.0]);
}

/// A dialog that comes while a toolbar's button is held ends that, but not if
/// it leaves the toolbar alive. Its search field takes nothing either way.
fn a_press_on_a_live_toolbar_goes_on() {
    for (toolbar, on) in [
        (ModalToolbar::Active, "button"),
        (ModalToolbar::Blocked, "button"),
        (ModalToolbar::Active, "field"),
        (ModalToolbar::Blocked, "field"),
    ] {
        let heard: Heard<()> = Rc::default();
        let hears = heard.clone();
        let content = move || {
            let open = move || {
                let notice = || Text::new("Notice").into();
                let notice = ModalOverlay::new(OverlayPlacement::Center, notice);
                NOTICE.set(Some(notice.toolbar(toolbar).show()));
            };
            Button::new("Open").on_click(open).into()
        };
        let window = Window::new("Behind", content).size(500.0, 300.0);
        let window = window.toolbar(move || {
            let hears = hears.clone();
            let act = move || hears.borrow_mut().push(());
            Toolbar::new()
                .item(ToolbarItem::button("Delete").on_action(act))
                .item(ToolbarItem::search("Find").on_change(|_| ()))
        });
        let mut driver = boot_app(App::new().window(window));
        let open = native(&driver, WidgetKind::Button);
        let open = open.downcast::<gtk4::Button>().expect("a button");
        let items = driver.toolbar_widgets(MAIN).into_iter();
        let items: Vec<_> = items.filter_map(|(_, w)| w).collect();
        let field = items
            .iter()
            .find_map(|w| w.downcast_ref::<gtk4::SearchEntry>());
        let field = field.expect("a search field").clone();
        let button = items.iter().find(|w| w.is::<gtk4::Button>()).unwrap();
        let case = format!("{toolbar:?}, {on}");
        if on == "field" {
            field.set_text("a few words");
            driver.pump(SETTLE);
            let text = field.delegate().and_dynamic_cast::<gtk4::Widget>().unwrap();
            let y = text.height() as f32 / 2.0;
            begin(&mut driver, &text, (1.0, y));
            open.emit_clicked();
            driver.pump(SETTLE);
            assert!(shown(), "no dialog, {case}");
            go_on(&mut driver, &text, (20.0, y));
            go_on(&mut driver, &text, (40.0, y));
            release(&mut driver);
            assert_eq!(field.selection_bounds(), None, "{case}");
        } else {
            begin(&mut driver, button, middle(button));
            open.emit_clicked();
            driver.pump(SETTLE);
            assert!(shown(), "no dialog, {case}");
            release(&mut driver);
            let acts = usize::from(toolbar == ModalToolbar::Active);
            assert_eq!(heard.borrow().len(), acts, "{case}");
        }
    }
}

/// The window's own buttons work behind a dialog, also when it comes while one
/// is held.
fn the_windows_own_buttons_go_on() {
    let mut driver = boot(|| Button::new("Open").on_click(notice).into());
    let open = native(&driver, WidgetKind::Button);
    let window = open.root().expect("a window").upcast::<gtk4::Widget>();
    let close = |w: &gtk4::Widget| w.is::<gtk4::Button>() && w.has_css_class("close");
    let Some(close) = super::behind::find(&window, &close) else {
        // (Without libadwaita the window manager has them.)
        return;
    };
    begin(&mut driver, &close, middle(&close));
    open.downcast::<gtk4::Button>().unwrap().emit_clicked();
    driver.pump(SETTLE);
    assert!(shown(), "no dialog");
    driver.clear_events();
    release(&mut driver);
    let asked = |e: &Event| matches!(e, Event::WindowCloseRequested { .. });
    assert!(driver.events().iter().any(asked), "{:?}", driver.events());
}

/// A divider's drag is answered with another place for it, and a dialog. What
/// is left of the drag does not move it from there.
fn a_divider_moved_elsewhere_stays() {
    type Answer = Rc<RefCell<Option<Box<dyn Fn()>>>>;
    for flashes in [false, true] {
        let heard: Heard<f32> = Rc::default();
        let answer: Answer = Rc::default();
        let (hears, answers) = (heard.clone(), answer.clone());
        let mut driver = boot(move || {
            let (hears, answers) = (hears.clone(), answers.clone());
            let pane = |name| Pane::new(Text::new(name)).limits(50.0, 450.0);
            let split = SplitView::new()
                .pane(pane("One").size(200.0))
                .pane(pane("Two"));
            let split = split.on_change(move |change| {
                hears.borrow_mut().push(change.sizes[0]);
                if let Some(answer) = answers.take() {
                    // After the core's own answer, before the drag's end.
                    gtk4::glib::idle_add_local_full(gtk4::glib::Priority::HIGH, move || {
                        answer();
                        gtk4::glib::ControlFlow::Break
                    });
                }
                come(flashes);
            });
            split.into()
        });
        let id = nth(&driver, WidgetKind::SplitView, 0);
        let mutate = driver.mutator();
        answer.replace(Some(Box::new(move || {
            let panes = [250.0, 0.0].map(|size| SplitPane::new(size).limits(50.0, 450.0));
            let prop = Prop::SplitPanes(panes.to_vec());
            mutate(vec![Mutation::SetProp { id, prop }]);
        })));
        let view = native(&driver, WidgetKind::SplitView);
        let (_, dividers) = driver.split_frames(id).expect("a split view");
        let at = dividers[0].expect("a divider").x + 0.5;
        drag(&mut driver, &view, (at, 100.0), &[(230.0, 100.0)]);
        came(&mut driver, flashes);
        assert!(answer.borrow().is_none(), "no answer");
        assert_eq!(heard.borrow().len(), 1, "{:?}", heard.borrow());
    }
}

/// A click that a dialog ended is over once it was let go: what assistive
/// technology does to the same surface then is another.
fn assistive_technology_is_not_the_users_finger() {
    let clicks = Rc::new(Cell::new(0));
    let clicked = clicks.clone();
    let mut driver = boot(move || {
        let clicked = clicked.clone();
        let pad = Surface::new().width(200.0).height(40.0);
        let pad = pad.on_click(move || clicked.set(clicked.get() + 1));
        let pad = pad.on_pointer_events(PointerMask::PRESS, |e: PointerEvent| {
            if e.phase == PointerPhase::Up {
                flash();
            }
        });
        pad.into()
    });
    let id = nth(&driver, WidgetKind::Surface, 0);
    let pad = native(&driver, WidgetKind::Surface);
    drag(&mut driver, &pad, middle(&pad), &[]);
    came(&mut driver, true);
    assert_eq!(clicks.get(), 0);
    assert_eq!(driver.a11y_do_action(id, 0), Ok(true));
    driver.pump(SETTLE);
    assert_eq!(clicks.get(), 1);
}

/// A dialog comes by itself and goes while a button is held on something
/// clickable: the release is not a click.
fn a_press_from_before_clicks_nothing_after() {
    let all = ["surface", "beneath a text", "button", "two buttons", "row"];
    for under in all {
        let clicks = Rc::new(Cell::new(0));
        let clicked = clicks.clone();
        let mut driver = boot(move || {
            let clicked = clicked.clone();
            let click = move || clicked.set(clicked.get() + 1);
            let open = Button::new("Open").on_click(notice);
            let pad = || Surface::new().width(200.0).height(40.0);
            let up = Edges {
                top: -40.0,
                ..Edges::default()
            };
            let all = Column::new().child(open);
            let all = match under {
                "button" | "two buttons" => all.child(Button::new("Pad").on_click(click)),
                "row" => {
                    let cell = |i: &u32| TableCell::text(format!("Row {i}"));
                    let table = Table::new(|| (0..5u32).collect(), |i: &u32| *i);
                    let table = table.column(TableColumn::new("name", "Name", cell));
                    let table = table.selection(signal(None)).on_activate(move |_| click());
                    all.child(table.activation(Activation::SingleClick))
                }
                "surface" => all.child(pad().on_click(click)),
                // (A tooltip makes GTK pick it.)
                _ => all
                    .child(pad().on_click(click))
                    .child(pad().margin(up).tooltip("Over")),
            };
            all.into()
        });
        let open = nth(&driver, WidgetKind::Button, 0);
        let pad = match under {
            "button" | "two buttons" => nth(&driver, WidgetKind::Button, 1),
            "row" => nth(&driver, WidgetKind::Table, 0),
            _ => nth(&driver, WidgetKind::Surface, 0),
        };
        let mut pad = driver.native_widget(pad).unwrap();
        if under == "row" {
            pad = row(&pad, 2);
        }
        let at = middle(&pad);
        if under == "two buttons" {
            // The one that was down first is let go first.
            go_on(&mut driver, &pad, at);
            driver.pointer_button(3, true).unwrap();
            begin(&mut driver, &pad, at);
            driver.pointer_button(3, false).unwrap();
            driver.pump(STEP);
        } else {
            begin(&mut driver, &pad, at);
        }
        driver.perform(open, NativeAction::Click);
        driver.pump(SETTLE);
        assert!(shown(), "no dialog");
        close(&mut driver);
        release(&mut driver);
        assert_eq!(clicks.get(), 0, "{under}");
        drag(&mut driver, &pad, at, &[]);
        assert_eq!(clicks.get(), 1, "{under}");
    }
}

/// Any end the system or the app puts to a press on a cell grid is a `Cancel`,
/// and its program hears a release, once: it would stay in its drag. Another
/// button that comes and goes meanwhile is no part of it.
fn a_drag_over_cells_ends() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum By {
        Dialog,
        Flash,
        GrabLost,
        Disabled,
        Hidden,
        OtherButton,
    }
    use By::*;
    use PointerPhase::{Cancel, Down, Move, Up};
    for by in [Dialog, Flash, GrabLost, Disabled, Hidden, OtherButton] {
        let heard: Heard<String> = Rc::default();
        let hears = heard.clone();
        let mut driver = boot(move || {
            let hears = hears.clone();
            let hidden = signal(false);
            let size = GridSize::Fixed {
                columns: 20,
                rows: 4,
            };
            let grid = CellGrid::new(&CellGridHandle::new()).size(size);
            let grid = grid.mouse(CellMouse::Report).on_input(move |input| {
                if let CellInput::Pointer(p) = input {
                    hears.borrow_mut().push(format!("{:?}", p.action));
                    match by {
                        Dialog | Flash => come(by == Flash),
                        Hidden => hidden.set(!QUIET.replace(true)),
                        _ => {}
                    }
                }
            });
            Column::new()
                .child(grid)
                .hidden(move || hidden.get())
                .into()
        });
        let id = nth(&driver, WidgetKind::CellGrid, 0);
        let enable = |driver: &mut GtkTestDriver, on: bool| {
            let prop = Prop::Enabled(on);
            driver.apply_mutations(vec![Mutation::SetProp { id, prop }]);
        };
        let grid = native(&driver, WidgetKind::CellGrid);
        let (x, y) = middle(&grid);
        driver.clear_events();
        begin(&mut driver, &grid, (x, y));
        match by {
            Dialog | Flash | Hidden => {}
            GrabLost => driver.pointer_cancel(MAIN).unwrap(),
            Disabled => enable(&mut driver, false),
            OtherButton => {
                driver.pointer_button(2, true).unwrap();
                driver.pointer_button(2, false).unwrap();
            }
        }
        driver.pump(SETTLE);
        go_on(&mut driver, &grid, (x + 60.0, y));
        release(&mut driver);
        let phases = |driver: &GtkTestDriver| -> Vec<_> {
            let of = |e| match e {
                Event::Pointer(p) => Some((p.phase, p.button, p.click_count)),
                _ => None,
            };
            driver.events().into_iter().filter_map(of).collect()
        };
        let first = Some(PointerButton::Primary);
        let (told, told_app) = match by {
            OtherButton => (
                vec![(Down, first, 1), (Move, first, 0), (Up, first, 1)],
                vec![
                    "Press(Primary)",
                    "Move { held: Some(Primary) }",
                    "Release(Primary)",
                ],
            ),
            _ => (
                vec![(Down, first, 1), (Cancel, first, 0)],
                vec!["Press(Primary)", "Release(Primary)"],
            ),
        };
        assert_eq!(phases(&driver), told, "{by:?}");
        assert_eq!(*heard.borrow(), told_app, "{by:?}");
        // The next press is one of its own.
        if matches!(by, Dialog | Flash) {
            came(&mut driver, by == Flash);
        }
        enable(&mut driver, true);
        driver.pump(SETTLE);
        driver.clear_events();
        drag(&mut driver, &grid, (x, y), &[]);
        let next = phases(&driver).into_iter().map(|told| (told.0, told.1));
        let next: Vec<_> = next.collect();
        assert_eq!(next, [(Down, first), (Up, first)], "{by:?}");
    }
}

/// A number is typed, and a cell grid pressed: the grid takes the focus, and
/// so the field its number, which has a dialog come before the press counts.
fn a_press_on_cells_that_takes_a_number_is_none() {
    for flashes in [false, true] {
        let heard: Heard<f64> = Rc::default();
        let hears = heard.clone();
        let mut driver = boot(move || {
            let hears = hears.clone();
            let field = NumberInput::new(0.0, 100.0).value(|| 1.0);
            let field = field.on_change(move |v| {
                hears.borrow_mut().push(v);
                come(flashes);
            });
            let size = GridSize::Fixed {
                columns: 20,
                rows: 4,
            };
            let grid = CellGrid::new(&CellGridHandle::new()).size(size);
            let grid = grid.mouse(CellMouse::Report).on_input(|_| {});
            Column::new().child(field).child(grid).into()
        });
        driver.perform(
            nth(&driver, WidgetKind::NumberInput, 0),
            NativeAction::Focus,
        );
        driver.pump(SETTLE);
        let spin = native(&driver, WidgetKind::NumberInput);
        let spin = spin.downcast::<gtk4::SpinButton>().expect("a spin button");
        spin.select_region(0, -1);
        driver.type_text(MAIN, "7");
        driver.pump(SETTLE);
        let grid = native(&driver, WidgetKind::CellGrid);
        let at = middle(&grid);
        let presses = |driver: &GtkTestDriver| {
            let events = driver.events().into_iter();
            events.filter(|e| matches!(e, Event::Pointer(_))).count()
        };
        driver.clear_events();
        drag(&mut driver, &grid, at, &[(at.0 + 30.0, at.1)]);
        assert_eq!(*heard.borrow(), [7.0]);
        assert_eq!(presses(&driver), 0);
        came(&mut driver, flashes);
        drag(&mut driver, &grid, at, &[]);
        assert_eq!(presses(&driver), 2);
    }
}

/// The first change of a column's width has a dialog come.
fn a_columns_edge_stays() {
    let layout = signal(TableLayout::default());
    let widths: Heard<f32> = Rc::default();
    let hears = widths.clone();
    let mut driver = boot(move || {
        let hears = hears.clone();
        effect(move || {
            if let Some(width) = layout.with(|l| l.widths.first().map(|w| w.1)) {
                hears.borrow_mut().push(width);
                notice();
            }
        });
        let cell = |i: &u32| TableCell::text(format!("Row {i}"));
        let table = Table::new(|| (0..5u32).collect(), |i: &u32| *i).label("Rows");
        let table = table.column(
            TableColumn::new("name", "Name", cell).width(TableColumnWidth::Fixed(100.0.into())),
        );
        let table = table.column(TableColumn::new("other", "Other", cell));
        table.layout(layout).into()
    });
    let id = nth(&driver, WidgetKind::Table, 0);
    let view = driver.table_view(id).unwrap();
    let view = view.downcast::<gtk4::ColumnView>().expect("a column view");
    let column = view
        .columns()
        .item(0)
        .and_downcast::<gtk4::ColumnViewColumn>();
    let column = column.expect("a column");
    let edge = column.fixed_width() as f32;
    let to = [30.0, 60.0, 90.0].map(|by| (edge + by, 10.0));
    drag(&mut driver, view.upcast_ref(), (edge, 10.0), &to);
    let shown = column.fixed_width();
    assert_eq!(widths.borrow().len(), 1, "{:?}", widths.borrow());
    assert_eq!(shown as f32, widths.borrow()[0]);
}

/// A dialog that comes in the middle of a drag ends it, and GTK puts a column
/// down where it is then: the columns stay as they were.
fn a_dragged_column_stays() {
    let layout = signal(TableLayout::default());
    let mut driver = boot(move || {
        let cell = |i: &u32| TableCell::text(format!("Row {i}"));
        let open = Button::new("Open").on_click(notice);
        let table = Table::new(|| (0..5u32).collect(), |i: &u32| *i).label("Rows");
        let width = || TableColumnWidth::Fixed(100.0.into());
        let table = table.column(TableColumn::new("name", "Name", cell).width(width()));
        let table = table.column(TableColumn::new("other", "Other", cell).width(width()));
        Column::new()
            .child(open)
            .child(table.layout(layout).reorderable_columns(true))
            .into()
    });
    let open = nth(&driver, WidgetKind::Button, 0);
    let view = driver
        .table_view(nth(&driver, WidgetKind::Table, 0))
        .unwrap();
    let view = view.downcast::<gtk4::ColumnView>().unwrap();
    let columns = view.columns();
    let first = || {
        let column = columns.item(0).and_downcast::<gtk4::ColumnViewColumn>();
        column
            .and_then(|c| c.title())
            .unwrap_or_default()
            .to_string()
    };
    let order = || layout.with_untracked(|l| l.order.clone());
    for covered in [true, false] {
        if covered {
            driver.perform(open, NativeAction::Click);
            driver.pump(SETTLE);
        }
        // What GTK does as the drag ends.
        let column = columns.item(0).and_downcast::<gtk4::ColumnViewColumn>();
        view.insert_column(1, &column.unwrap());
        driver.pump(SETTLE);
        assert_eq!(order().is_empty(), covered);
        assert_eq!(first() == "Name", covered);
        if covered {
            close(&mut driver);
        }
    }
}

/// The user puts the last of three columns first: that one moved, and not the
/// two that made room. The app's own order wins if it comes meanwhile, and a
/// drag that a dialog ended counts for nothing, also when the dialog has gone
/// before GTK's own work is done.
fn a_dropped_column_is_the_one_that_was_dragged() {
    let layout = signal(TableLayout::default());
    let mut driver = boot(move || {
        let cell = |i: &u32| TableCell::text(format!("Row {i}"));
        let open = Button::new("Open").on_click(notice);
        let mut table = Table::new(|| (0..5u32).collect(), |i: &u32| *i).label("Rows");
        for name in ["a", "b", "c"] {
            let column = TableColumn::new(name, name, cell);
            table = table.column(column.width(TableColumnWidth::Fixed(80.0.into())));
        }
        Column::new()
            .child(open)
            .child(table.layout(layout).reorderable_columns(true))
            .into()
    });
    let open = nth(&driver, WidgetKind::Button, 0);
    let table = nth(&driver, WidgetKind::Table, 0);
    let view = driver.table_view(table).unwrap();
    let view = view.downcast::<gtk4::ColumnView>().unwrap();
    let column = |at| {
        let column = view.columns().item(at);
        column.and_downcast::<gtk4::ColumnViewColumn>().unwrap()
    };
    let titles = || [0, 1, 2].map(|at| column(at).title().unwrap_or_default().to_string());
    let order = || layout.with_untracked(|l| l.order.clone());
    // Ended by a dialog, which goes at once.
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    view.insert_column(0, &column(2));
    close(&mut driver);
    assert!(order().is_empty(), "{:?}", order());
    assert_eq!(titles(), ["a", "b", "c"]);
    // The app changes the columns before it hears of the drop.
    view.insert_column(0, &column(2));
    let own = ["b", "c", "a"].map(String::from);
    layout.update(|l| l.order = own.to_vec());
    driver.flush();
    driver.pump(SETTLE);
    assert_eq!(order(), own);
    assert_eq!(titles(), own);
    layout.update(|l| l.order.clear());
    driver.flush();
    driver.pump(SETTLE);
    view.insert_column(0, &column(2));
    driver.pump(SETTLE);
    assert_eq!(order(), ["c", "a", "b"]);
    assert_eq!(titles(), ["c", "a", "b"]);
}

fn a_slider_stays() {
    for flashes in [false, true] {
        let value = signal(0.0);
        let mut driver = boot(move || {
            effect(move || {
                if value.get() > 0.0 {
                    if flashes {
                        flash()
                    } else {
                        notice()
                    }
                }
            });
            Column::new()
                .child(Slider::new(0.0, 100.0).bind(value))
                .into()
        });
        let view = native(&driver, WidgetKind::Slider);
        let scale = super::behind::find(&view, &|w| w.is::<gtk4::Scale>()).expect("a scale");
        let scale = scale.downcast::<gtk4::Scale>().unwrap();
        let (w, y) = (view.width() as f32, view.height() as f32 / 2.0);
        let to = [0.4, 0.6, 0.8].map(|part| (w * part, y));
        drag(&mut driver, &view, (w * 0.2, y), &to);
        let (has, shows) = (value.get_untracked(), scale.value());
        assert_eq!((shown(), FLASHED.get()), (!flashes, flashes), "no dialog");
        assert!(has < 40.0, "{has}");
        assert_eq!(shows, has);
    }
}

fn a_divider_stays() {
    for flashes in [false, true] {
        let heard: Heard<f32> = Rc::default();
        let hears = heard.clone();
        let mut driver = boot(move || {
            let hears = hears.clone();
            let pane = |name| Pane::new(Text::new(name)).limits(50.0, 450.0);
            let split = SplitView::new()
                .pane(pane("One").size(200.0))
                .pane(pane("Two"));
            let split = split.on_change(move |change| {
                hears.borrow_mut().push(change.sizes[0]);
                if flashes {
                    flash()
                } else {
                    notice()
                }
            });
            split.into()
        });
        let id = nth(&driver, WidgetKind::SplitView, 0);
        let view = native(&driver, WidgetKind::SplitView);
        let divider = |driver: &GtkTestDriver| {
            let (_, dividers) = driver.split_frames(id).expect("a split view");
            let frame = dividers[0].expect("a divider");
            frame.x + frame.width / 2.0
        };
        let to = [230.0, 260.0, 290.0].map(|x| (x, 100.0));
        let at = divider(&driver);
        drag(&mut driver, &view, (at, 100.0), &to);
        assert_eq!((shown(), FLASHED.get()), (!flashes, flashes), "no dialog");
        let shown = divider(&driver);
        assert_eq!(heard.borrow().len(), 1, "{:?}", heard.borrow());
        assert_eq!(shown, heard.borrow()[0] + 0.5);
    }
}

/// A dialog that comes by itself in the middle of a drag of a scroll bar.
fn a_scroll_thumb_stays() {
    let mut driver = boot(move || {
        let rows = (0..200).map(|i| Text::new(format!("Line {i}")).into());
        let rows = rows.fold(Column::new(), |all: Column, row: View| all.child(row));
        let open = Button::new("Open").on_click(notice);
        let scroll = Scroll::new(rows).height(200.0);
        Column::new().child(open).child(scroll).into()
    });
    let open = nth(&driver, WidgetKind::Button, 0);
    let scroll = native(&driver, WidgetKind::Scroll);
    let scrolled = scroll
        .downcast::<gtk4::ScrolledWindow>()
        .expect("a scrolled window");
    let bar = scrolled.vscrollbar();
    let adjustment = scrolled.vadjustment();
    let x = bar.width() as f32 / 2.0;
    begin(&mut driver, &bar, (x, 8.0));
    go_on(&mut driver, &bar, (x, 30.0));
    let began = adjustment.value();
    assert!(began > 0.0, "not dragged");
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    assert!(shown(), "no dialog");
    go_on(&mut driver, &bar, (x, 90.0));
    release(&mut driver);
    assert_eq!(adjustment.value(), began);
}
