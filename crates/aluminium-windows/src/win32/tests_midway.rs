//! A dialog that comes in the middle of something the user does
//! (`set_aside::dialog_came`, `set_aside::too_late`): of one input that comes
//! to two events, of a drag, and of a message sent while the backend changes
//! its state.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::components::content::{
    Activation, Cell as TableCell, Table, TableColumn, TableColumnWidth, TableLayout,
};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    AlertButton, AlertOptions, AlertPresentation, ButtonRole, CellPointerAction, Event, Key,
    Modifiers, PointerPhase, WidgetKind,
};
use aluminium_core::show_alert;
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};

use super::content::Half;
use super::driver::Win32TestDriver;
use super::driver_front::bring_to_front;
use super::tests::{nth, serial, start, window, SETTLE};
use super::tests_command_bar::{search_id, W};
use super::tests_refused_changes::{changes, element, pattern, send, send_text, spin};
use super::tests_set_aside::covered;
use super::text::get_window_text;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Controls::{EM_LINESCROLL, EM_REPLACESEL, EM_SETSEL, EM_UNDO, TBM_SETPOS};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    GetParent, GetWindowRect, BM_CLICK, BM_GETCHECK, CBN_SELCHANGE, CB_GETCURSEL, CB_SETCURSEL,
    WM_CHAR, WM_CLEAR, WM_COMMAND, WM_HSCROLL, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_PASTE, WM_SETTEXT, WM_VSCROLL,
};

thread_local! {
    static NOTICE: RefCell<Option<OverlayHandle>> = const { RefCell::new(None) };
    static FLASHES: Cell<u32> = const { Cell::new(0) };
}

/// The app opens a dialog with a text and nothing that takes the focus.
pub(super) fn notice() {
    let content = || Text::new("Notice").into();
    let shown = show_modal_overlay(OverlayPlacement::Center, content);
    std::mem::forget(NOTICE.replace(Some(shown)));
}

/// The app closes its [`notice`], if there is one.
pub(super) fn close_notice() {
    if let Some(shown) = NOTICE.take() {
        shown.close();
    }
}

/// [`notice`] with a field that closes it as it gets the focus: come and gone
/// before the app's answer to one event is through.
fn flash() {
    let gone = |has: bool| {
        if let Some(shown) = NOTICE.take().filter(|_| has) {
            shown.close();
            FLASHES.set(FLASHES.get() + 1);
        }
    };
    let content = move || TextInput::new().on_focus(gone).into();
    let shown = show_modal_overlay(OverlayPlacement::Center, content);
    std::mem::forget(NOTICE.replace(Some(shown)));
}

/// What the app does as it hears of an input.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Answer {
    /// It opens a dialog.
    Opens,
    /// It opens one that is gone at once ([`flash`]).
    Flashes,
    Nothing,
}

impl Answer {
    pub(super) const ALL: [Answer; 3] = [Answer::Opens, Answer::Flashes, Answer::Nothing];

    pub(super) fn give(self) {
        match self {
            Answer::Opens => notice(),
            Answer::Flashes => flash(),
            Answer::Nothing => {}
        }
    }

    /// Whether a dialog came.
    pub(super) fn comes(self) -> bool {
        self != Answer::Nothing
    }

    /// The dialog is there, or was, as it should be.
    #[track_caller]
    pub(super) fn was_given(self, on: &Midway, what: &str) {
        assert_eq!(on.modals_are_gone(), self != Answer::Opens, "{what}");
        assert_eq!(FLASHES.take() > 0, self == Answer::Flashes, "{what}");
    }
}

/// A dialog that comes by itself.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Dialog {
    /// In the page: [`notice`].
    Surface,
    /// A window of its own, which blocks the app's until it is answered.
    Alert(AlertPresentation),
}

/// A window with `content`, over which the app opens the dialog that `come` has.
pub(super) struct Midway {
    pub(super) driver: Win32TestDriver,
    come: Rc<Cell<Option<Dialog>>>,
}

pub(super) fn midway(content: impl Fn() -> View + 'static) -> Midway {
    let come: Rc<Cell<Option<Dialog>>> = Rc::default();
    let comes = come.clone();
    let mut driver = start(window(move || {
        let comes = comes.clone();
        interval(10, move || match comes.take() {
            Some(Dialog::Surface) => notice(),
            Some(Dialog::Alert(presentation)) => {
                let ok = AlertButton::new("OK").role(ButtonRole::Default);
                let options = AlertOptions::new("Notice").button(ok);
                show_alert(options.presentation(presentation), |_| {});
            }
            None => {}
        })
        .detach();
        Column::new().child(content()).into()
    }));
    bring_to_front(driver.window_hwnd(W).unwrap());
    driver.pump(SETTLE);
    driver.take_events();
    Midway { driver, come }
}

impl Midway {
    pub(super) fn hwnd(&self, kind: WidgetKind, n: usize) -> HWND {
        self.driver.hwnd(nth(&self.driver, kind, n)).unwrap()
    }

    pub(super) fn open(&mut self) {
        self.come.set(Some(Dialog::Surface));
        self.shown();
    }

    fn open_by(&mut self, dialog: Dialog) {
        if dialog == Dialog::Surface {
            return self.open();
        }
        self.driver.hold_next_alert();
        self.come.set(Some(dialog));
        let is_up = |driver: &Win32TestDriver| driver.alert_titles(W) == ["Notice"];
        super::tests_drawn_menus::until(&mut self.driver, "an alert", is_up);
        self.driver.run_for(Duration::from_millis(50));
    }

    fn close_by(&mut self, dialog: Dialog) {
        if dialog == Dialog::Surface {
            return self.close();
        }
        self.driver.respond_to_next_alert(Some(0));
        let is_gone = |driver: &Win32TestDriver| driver.alert_titles(W).is_empty();
        super::tests_drawn_menus::until(&mut self.driver, "no alert", is_gone);
        self.driver.run_for(Duration::from_millis(50));
    }

    pub(super) fn close(&mut self) {
        NOTICE.take().expect("a dialog").close();
        self.driver.run_for(Duration::from_millis(50));
        assert!(self.modals_are_gone());
    }

    pub(super) fn modals_are_gone(&self) -> bool {
        let shared = &self.driver.session().shared;
        shared.state.borrow().modals.is_empty()
    }

    /// Until there is a dialog.
    fn shown(&mut self) {
        super::tests_drawn_menus::until(&mut self.driver, "a dialog", |driver| {
            !driver.session().shared.state.borrow().modals.is_empty()
        });
        self.driver.run_for(Duration::from_millis(50));
    }
}

pub(super) fn capture() -> HWND {
    // SAFETY: a plain query.
    unsafe { GetCapture() }
}

/// The message position of the client point `(x, y)`.
pub(super) fn at(x: i32, y: i32) -> isize {
    (y << 16 | x & 0xffff) as isize
}

fn phases(events: &[Event]) -> Vec<PointerPhase> {
    let phase = |e: &Event| match e {
        Event::Pointer(e) => Some(e.phase),
        _ => None,
    };
    events.iter().filter_map(phase).collect()
}

/// The arrow takes what was typed, and the app opens a dialog at that: the
/// step it was pressed for does not come.
#[test]
fn a_number_is_not_stepped_after_the_dialog() {
    let _serial = serial();
    for answer in Answer::ALL {
        let value = signal(1.0);
        let mut on = midway(move || {
            NumberInput::new(0.0, 10.0)
                .value(move || value.get())
                .on_change(move |to| {
                    value.set(to);
                    if to == 7.0 {
                        answer.give();
                    }
                })
                .into()
        });
        let field = nth(&on.driver, WidgetKind::NumberInput, 0);
        let hwnd = on.driver.hwnd(field).unwrap();
        on.driver.perform(field, NativeAction::Focus);
        on.driver.pump(SETTLE);
        send(hwnd, EM_SETSEL, 0, -1);
        on.driver
            .key_press(W, Key::Character('7'), Modifiers::NONE)
            .unwrap();
        on.driver.take_events();
        let up = {
            let st = on.driver.session().shared.state.borrow();
            st.widgets[&field.0].number.as_ref().unwrap().updown
        };
        spin(up);
        on.driver.run_for(Duration::from_millis(100));
        answer.was_given(&on, "a number");
        let opens = answer.comes();
        let expected = if opens { 7.0 } else { 8.0 };
        assert_eq!(value.get_untracked(), expected, "{answer:?}");
        assert_eq!(get_window_text(hwnd), expected.to_string(), "{answer:?}");
        let told = changes(&mut on.driver);
        let values = |e: &&Event| matches!(e, Event::ValueChanged { .. });
        let expected = if opens { 1 } else { 2 };
        assert_eq!(
            told.iter().filter(values).count(),
            expected,
            "{answer:?}: {told:?}"
        );
    }
}

/// One click selects a row and activates it: the app opens a dialog at the
/// selection, and hears of no activation.
#[test]
fn a_row_is_not_activated_after_the_dialog() {
    let _serial = serial();
    for answer in Answer::ALL {
        let selected = signal(None::<u32>);
        let activated: Rc<RefCell<Vec<Vec<u32>>>> = Rc::default();
        let activates = activated.clone();
        let mut on = midway(move || {
            let activates = activates.clone();
            effect(move || {
                if selected.get().is_some() {
                    untrack(|| answer.give());
                }
            });
            Table::new(|| (0..5u32).collect(), |i: &u32| *i)
                .label("Rows")
                .column(TableColumn::new("name", "Name", |i: &u32| {
                    TableCell::text(format!("Row {i}"))
                }))
                .selection(selected)
                .activation(Activation::SingleClick)
                .on_activate(move |rows| activates.borrow_mut().push(rows))
                .into()
        });
        let table = nth(&on.driver, WidgetKind::Table, 0);
        let (rows, _) = super::table::tests::rows_window(&on.driver, table);
        send(rows, WM_LBUTTONDOWN, 1, at(20, 5));
        send(rows, WM_LBUTTONUP, 0, at(20, 5));
        on.driver.run_for(Duration::from_millis(100));
        answer.was_given(&on, "a row");
        let opens = answer.comes();
        assert_eq!(selected.get_untracked(), Some(0), "{answer:?}");
        let expected: &[Vec<u32>] = if opens { &[] } else { &[vec![0]] };
        assert_eq!(*activated.borrow(), expected, "{answer:?}");
    }
}

/// A surface that reports presses and is clicked: the dialog comes at the
/// release, and there is no click. Assistive technology that sets a slider, whose
/// app opens one then, presses nothing at all.
#[test]
fn a_release_that_opens_a_dialog_is_no_click() {
    let _serial = serial();
    for answer in Answer::ALL {
        let clicks = Rc::new(Cell::new(0));
        let counts = clicks.clone();
        let mut on = midway(move || {
            let counts = counts.clone();
            Surface::new()
                .width(200.0)
                .height(100.0)
                .on_pointer(move |e| {
                    if e.phase == PointerPhase::Up {
                        answer.give();
                    }
                })
                .on_click(move || counts.set(counts.get() + 1))
                .into()
        });
        let hwnd = on.hwnd(WidgetKind::Surface, 0);
        send(hwnd, WM_LBUTTONDOWN, 1, at(20, 20));
        send(hwnd, WM_LBUTTONUP, 0, at(20, 20));
        on.driver.run_for(Duration::from_millis(50));
        answer.was_given(&on, "a surface");
        assert_eq!(clicks.get(), u32::from(!answer.comes()), "{answer:?}");
    }
    for answer in [Answer::Opens, Answer::Flashes] {
        let volume = signal(2.0);
        let mut on = midway(move || {
            let slider = Slider::new(0.0, 10.0)
                .value(move || volume.get())
                .on_change(move |to| {
                    volume.set(to);
                    answer.give();
                })
                .a11y_label("Volume");
            ThemeScope::control_style(ControlStyle::Themed, slider).into()
        });
        let root = on.driver.window_hwnd(W).unwrap();
        let range: IUIAutomationRangeValuePattern =
            pattern(&element(root, Some("Volume")), UIA_RangeValuePatternId);
        // SAFETY: a plain call on a live object.
        unsafe { range.SetValue(7.0) }.expect("set");
        on.driver.run_for(Duration::from_millis(50));
        answer.was_given(&on, "a slider");
        assert_eq!(volume.get_untracked(), 7.0);
        let told = on.driver.take_events();
        assert_eq!(phases(&told), [], "{answer:?}");
        let set = |e: &&Event| matches!(e, Event::AccessibilityAdjusted { .. });
        assert_eq!(told.iter().filter(set).count(), 1, "{answer:?}: {told:?}");
    }
}

/// The release comes while the app still answers the press, or something before
/// it, and that answer opens a dialog. A press the app has heard of ends with
/// `Cancel`, and one it has not is not told at all.
#[test]
fn a_release_that_waits_as_the_dialog_comes_is_a_cancel() {
    let _serial = serial();
    use PointerPhase::{Cancel, Down, Move, Up};
    for kind in [WidgetKind::Surface, WidgetKind::CellGrid] {
        for heard in [true, false] {
            for answer in Answer::ALL {
                let pad = Rc::new(Cell::new(HWND::default()));
                let clicks = Rc::new(Cell::new(0));
                let (its, counts) = (pad.clone(), clicks.clone());
                let mut on = midway(move || {
                    let (of_press, of_go) = (its.clone(), its.clone());
                    let counts = counts.clone();
                    let pressed = move |phase| {
                        if heard && phase == PointerPhase::Down {
                            send(of_press.get(), WM_MOUSEMOVE, 1, at(60, 9));
                            send(of_press.get(), WM_LBUTTONUP, 0, at(90, 9));
                            answer.give();
                        }
                    };
                    let below: View = match kind {
                        WidgetKind::Surface => Surface::new()
                            .width(200.0)
                            .height(40.0)
                            .on_pointer(move |e| pressed(e.phase))
                            .on_click(move || counts.set(counts.get() + 1))
                            .into(),
                        _ => CellGrid::new(&CellGridHandle::new())
                            .size(GridSize::Fixed {
                                columns: 20,
                                rows: 4,
                            })
                            .mouse(CellMouse::Report)
                            .on_input(move |input| {
                                if let CellInput::Pointer(e) = input {
                                    if matches!(e.action, CellPointerAction::Press(_)) {
                                        pressed(PointerPhase::Down);
                                    }
                                }
                            })
                            .into(),
                    };
                    let go = Button::new("Go").on_click(move || {
                        send(of_go.get(), WM_LBUTTONDOWN, 1, at(20, 8));
                        send(of_go.get(), WM_MOUSEMOVE, 1, at(60, 9));
                        send(of_go.get(), WM_LBUTTONUP, 0, at(90, 9));
                        answer.give();
                    });
                    Column::new().child(go).child(below).into()
                });
                pad.set(on.hwnd(kind, 0));
                on.driver.take_events();
                match heard {
                    true => send(pad.get(), WM_LBUTTONDOWN, 1, at(20, 8)),
                    false => send(on.hwnd(WidgetKind::Button, 0), BM_CLICK, 0, 0),
                };
                on.driver.run_for(Duration::from_millis(50));
                let what = format!("{kind:?}, heard: {heard}, {answer:?}");
                answer.was_given(&on, &what);
                let events = on.driver.take_events();
                let expected: &[PointerPhase] = match (answer.comes(), heard) {
                    (false, _) => &[Down, Move, Up],
                    (true, true) => &[Down, Cancel],
                    (true, false) => &[],
                };
                assert_eq!(phases(&events), expected, "{what}");
                let click = kind == WidgetKind::Surface && !answer.comes();
                assert_eq!(clicks.get(), u32::from(click), "{what}");
                // Where the pointer was before the release.
                if kind == WidgetKind::Surface && heard && answer.comes() {
                    let told = events.iter().find_map(|e| match e {
                        Event::Pointer(e) if e.phase == Cancel => Some((e.x, e.y, e.button)),
                        _ => None,
                    });
                    let scale = on.driver.window_scale(W);
                    let place = (60.0 / scale, 9.0 / scale, Some(PointerButton::Primary));
                    assert_eq!(told, Some(place), "{what}");
                }
            }
        }
    }
}

/// A press held on `hwnd` as the dialog comes ends there. What the pointer
/// does after goes to nobody, and what `shown` says stays.
#[track_caller]
fn ends(on: &mut Midway, hwnd: HWND, what: &str, shown: impl Fn(&Midway) -> String) -> Vec<Event> {
    assert_eq!(capture(), hwnd, "{what}: the press holds the pointer");
    settle(on);
    on.open();
    assert_eq!(capture(), HWND::default(), "{what}: it holds it still");
    let told = on.driver.take_events();
    // The pointer itself may have moved it until then.
    let before = shown(on);
    for x in [30, 60, 90] {
        send(hwnd, WM_MOUSEMOVE, 1, at(x, 12));
    }
    send(hwnd, WM_LBUTTONUP, 0, at(90, 12));
    let after = {
        on.driver.run_for(Duration::from_millis(50));
        let mut events = on.driver.take_events();
        events.retain(|e| !matches!(e, Event::Tick { .. } | Event::HoverChanged { .. }));
        events
    };
    assert!(after.is_empty(), "{what}: {after:?}");
    assert_eq!(shown(on), before, "{what}");
    assert!(on.driver.take_error().is_none(), "{what}");
    told
}

/// Windows tells what takes the pointer where that is, on the runner anywhere:
/// a move of its own, before the dialog.
fn settle(on: &mut Midway) {
    on.driver.run_for(Duration::from_millis(50));
    on.driver.take_events();
}

/// [`ends`] for a control that drags by itself: it tells nothing of that.
#[track_caller]
fn ends_silently(on: &mut Midway, hwnd: HWND, what: &str, shown: impl Fn(&Midway) -> String) {
    settle(on);
    let before = shown(on);
    let told = ends(on, hwnd, what, &shown);
    let of_the_drag = |e: &&Event| {
        matches!(
            e,
            Event::ValueChanged { .. } | Event::ColumnResized { .. } | Event::Clicked { .. }
        )
    };
    assert_eq!(told.iter().find(of_the_drag), None, "{what}");
    assert_eq!(shown(on), before, "{what}: as the app last heard");
}

/// How the press ended: the runner's own pointer may have moved before.
pub(super) fn ending(events: &[Event]) -> Vec<PointerPhase> {
    let mut all = phases(events);
    all.retain(|phase| *phase != PointerPhase::Move);
    all
}

/// Drags that the app hears of: `Cancel`, once.
#[test]
fn a_drag_is_cancelled_as_the_dialog_comes() {
    let _serial = serial();
    let mut on = midway(|| {
        Surface::new()
            .width(200.0)
            .height(100.0)
            .on_pointer(|_| {})
            .into()
    });
    let hwnd = on.hwnd(WidgetKind::Surface, 0);
    send(hwnd, WM_LBUTTONDOWN, 1, at(20, 10));
    send(hwnd, WM_MOUSEMOVE, 1, at(25, 10));
    let told = ends(&mut on, hwnd, "a surface", |_| String::new());
    assert_eq!(ending(&told), [PointerPhase::Cancel]);

    let heard: Rc<RefCell<Vec<CellInput>>> = Rc::default();
    let hears = heard.clone();
    let mut on = midway(move || {
        let hears = hears.clone();
        let size = GridSize::Fixed {
            columns: 20,
            rows: 4,
        };
        CellGrid::new(&CellGridHandle::new())
            .size(size)
            .mouse(CellMouse::Report)
            .on_input(move |input| hears.borrow_mut().push(input))
            .into()
    });
    let hwnd = on.hwnd(WidgetKind::CellGrid, 0);
    send(hwnd, WM_LBUTTONDOWN, 1, at(20, 10));
    // (Of the moves only that they are no part of this: the runner's own
    // pointer may have moved.)
    let pointer = |heard: &RefCell<Vec<CellInput>>| -> Vec<_> {
        let heard = heard.borrow();
        let pointer = |input: &CellInput| match input {
            CellInput::Pointer(e) if !matches!(e.action, CellPointerAction::Move { .. }) => {
                Some(e.action)
            }
            _ => None,
        };
        heard.iter().filter_map(pointer).collect()
    };
    let press = CellPointerAction::Press(PointerButton::Primary);
    assert_eq!(pointer(&heard), [press], "{heard:?}");
    let told = ends(&mut on, hwnd, "a grid", |_| String::new());
    assert_eq!(ending(&told), [PointerPhase::Cancel]);
    // The program in the grid hears that as a release, once: it would stay in
    // its drag.
    let release = CellPointerAction::Release(PointerButton::Primary);
    assert_eq!(pointer(&heard), [press, release], "{heard:?}");
}

/// The middle of a native slider's thumb.
fn thumb(slider: HWND) -> (i32, i32) {
    let mut thumb = RECT::default();
    const TBM_GETTHUMBRECT: u32 = 0x0400 + 25;
    send(slider, TBM_GETTHUMBRECT, 0, &raw mut thumb as isize);
    let middle = |a, b| (a + b) / 2;
    (
        middle(thumb.left, thumb.right),
        middle(thumb.top, thumb.bottom),
    )
}

/// Drags of the controls themselves, which stay where they were.
#[test]
fn a_controls_own_drag_ends_as_the_dialog_comes() {
    let _serial = serial();
    // A column's edge.
    let mut on = midway(|| {
        Table::new(|| (0..5u32).collect(), |i: &u32| *i)
            .label("Rows")
            .column(
                TableColumn::new("name", "Name", |i: &u32| {
                    TableCell::text(format!("Row {i}"))
                })
                .width(TableColumnWidth::Flexible {
                    min: Some(40.0.into()),
                    ideal: Some(100.0.into()),
                    max: Some(300.0.into()),
                })
                .resizable(true),
            )
            .column(TableColumn::new("more", "More", |_: &u32| {
                TableCell::text("x")
            }))
            .into()
    });
    let id = nth(&on.driver, WidgetKind::Table, 0);
    let table = on.driver.hwnd(id).unwrap();
    let width = |on: &Midway| super::table::tests::width_of(&on.driver, id, 0);
    let dpi = super::table::table_dpi(&on.driver.session().shared, id);
    let edge = crate::logic::to_px(width(&on), dpi);
    send(table, WM_LBUTTONDOWN, 1, at(edge, 8));
    send(table, WM_MOUSEMOVE, 1, at(edge - 20, 8));
    let resized = |e: &Event| matches!(e, Event::ColumnResized { .. });
    assert!(on.driver.take_events().iter().any(resized));
    ends_silently(&mut on, table, "a column", |on| width(on).to_string());

    // A native slider's thumb.
    let volume = signal(2.0);
    let mut on = midway(move || Slider::new(0.0, 10.0).bind(volume).width(300.0).into());
    let slider = on.hwnd(WidgetKind::Slider, 0);
    let (x, y) = thumb(slider);
    send(slider, WM_LBUTTONDOWN, 1, at(x, y));
    send(slider, WM_MOUSEMOVE, 1, at(x + 40, y));
    on.driver.pump(SETTLE);
    let before = volume.get_untracked();
    assert!(before > 2.0, "it is dragged: {before}");
    ends_silently(&mut on, slider, "a slider", |_| {
        let at = send(slider, super::TBM_GETPOS, 0, 0);
        format!("{} {at}", volume.get_untracked())
    });

    // The thumb of a scroll view at the window's root.
    let mut on = midway(|| {
        let rows = (0..40).fold(Column::new(), |c, i| c.child(Text::new(format!("Row {i}"))));
        Scroll::new(rows).height(120.0).into()
    });
    let scroll = nth(&on.driver, WidgetKind::Scroll, 0);
    let bar = on.driver.session().shared.state.borrow().widgets[&scroll.0].indicator;
    send(bar, WM_LBUTTONDOWN, 1, at(2, 2));
    ends(&mut on, bar, "a scroll bar", |on| {
        let shared = &on.driver.session().shared;
        format!("{:?}", super::frames::snapshot_scroll(shared, scroll))
    });

    // A scroll bar of a text area, whose move would be the pointer's own.
    let mut on = covered(WidgetKind::TextArea);
    let lines = "a line\r\n".repeat(60);
    on.driver.session().shared.kit.set_text(on.hwnd(), &lines);
    super::overlay_scroll::update_all(&on.driver.session().shared.clone());
    let bar = on.driver.session().shared.state.borrow().widgets[&on.field.0].indicator;
    send(bar, WM_LBUTTONDOWN, 1, at(2, 2));
    assert_eq!(capture(), bar);
    on.order(super::tests_set_aside::OPEN);
    assert_eq!(capture(), HWND::default());
}

/// The first change a drag makes has the app open a dialog: the drag makes no
/// other, and what it moves shows what the app heard. (Win32 has no divider to
/// drag, and no column changes its place.)
#[test]
fn a_drag_whose_change_opens_a_dialog_changes_no_more() {
    let _serial = serial();
    // Press at `x`, go on by `steps`, release.
    let drag = |on: &mut Midway, hwnd: HWND, x: i32, y: i32, steps: [i32; 3]| {
        send(hwnd, WM_LBUTTONDOWN, 1, at(x, y));
        assert_eq!(capture(), hwnd);
        for by in steps {
            send(hwnd, WM_MOUSEMOVE, 1, at(x + by, y));
        }
        on.shown();
        assert_eq!(capture(), HWND::default());
        send(hwnd, WM_LBUTTONUP, 0, at(x + steps[2], y));
        on.driver.run_for(Duration::from_millis(50));
    };

    // A column's edge.
    let layout = signal(TableLayout::default());
    let widths: Rc<RefCell<Vec<f32>>> = Rc::default();
    let hears = widths.clone();
    let mut on = midway(move || {
        let hears = hears.clone();
        effect(move || {
            if let Some(width) = layout.with(|l| l.widths.first().map(|w| w.1)) {
                hears.borrow_mut().push(width);
                untrack(notice);
            }
        });
        let cell = |i: &u32| TableCell::text(format!("Row {i}"));
        let name = TableColumn::new("name", "Name", cell);
        Table::new(|| (0..5u32).collect(), |i: &u32| *i)
            .label("Rows")
            .column(
                name.width(TableColumnWidth::Fixed(100.0.into()))
                    .resizable(true),
            )
            .column(TableColumn::new("more", "More", cell))
            .layout(layout)
            .into()
    });
    let id = nth(&on.driver, WidgetKind::Table, 0);
    let table = on.driver.hwnd(id).unwrap();
    let dpi = super::table::table_dpi(&on.driver.session().shared, id);
    let edge = crate::logic::to_px(super::table::tests::width_of(&on.driver, id, 0), dpi);
    drag(&mut on, table, edge, 8, [20, 40, 60]);
    let shown = super::table::tests::width_of(&on.driver, id, 0);
    assert_eq!(*widths.borrow(), [shown], "a column");

    // A slider's thumb, with a step and without.
    for step in [None, Some(1.0)] {
        let volume = signal(2.0);
        let heard: Rc<RefCell<Vec<f64>>> = Rc::default();
        let hears = heard.clone();
        let mut on = midway(move || {
            let hears = hears.clone();
            let slider = Slider::new(0.0, 10.0)
                .value(move || volume.get())
                .on_change(move |to| {
                    volume.set(to);
                    hears.borrow_mut().push(to);
                    notice();
                })
                .width(300.0);
            match step {
                Some(step) => slider.step(step).into(),
                None => slider.into(),
            }
        });
        let slider = on.hwnd(WidgetKind::Slider, 0);
        let (x, y) = thumb(slider);
        drag(&mut on, slider, x, y, [60, 90, 120]);
        let heard = heard.borrow();
        assert_eq!(heard.len(), 1, "a slider: {heard:?}");
        let id = nth(&on.driver, WidgetKind::Slider, 0);
        let shared = &on.driver.session().shared;
        let tick = super::widgets::slider_tick(heard[0], 0.0, 10.0) as isize;
        assert_eq!(send(slider, super::TBM_GETPOS, 0, 0), tick);
        assert_eq!(shared.state.borrow().widgets[&id.0].value, heard[0]);
    }
}

/// A dialog comes by itself and goes while a button is held on something the
/// user can press: the release after that is no click.
#[test]
fn a_press_from_before_clicks_nothing_after() {
    let _serial = serial();
    for kind in [
        WidgetKind::Surface,
        WidgetKind::Button,
        WidgetKind::Checkbox,
    ] {
        let clicks = Rc::new(Cell::new(0));
        let counts = clicks.clone();
        let mut on = midway(move || {
            let counts = counts.clone();
            let click = move || counts.set(counts.get() + 1);
            match kind {
                WidgetKind::Surface => Surface::new()
                    .width(200.0)
                    .height(40.0)
                    .on_click(click)
                    .into(),
                WidgetKind::Button => Button::new("Pad").on_click(click).into(),
                _ => Checkbox::new("Pad").on_toggle(move |_| click()).into(),
            }
        });
        let hwnd = on.hwnd(kind, 0);
        send(hwnd, WM_LBUTTONDOWN, 1, at(8, 8));
        assert_eq!(capture(), hwnd, "{kind:?}");
        on.open();
        assert_eq!(capture(), HWND::default(), "{kind:?}");
        on.close();
        send(hwnd, WM_MOUSEMOVE, 1, at(9, 8));
        send(hwnd, WM_LBUTTONUP, 0, at(9, 8));
        on.driver.run_for(Duration::from_millis(50));
        assert_eq!(clicks.get(), 0, "{kind:?}");
        send(hwnd, WM_LBUTTONDOWN, 1, at(8, 8));
        send(hwnd, WM_LBUTTONUP, 0, at(8, 8));
        on.driver.run_for(Duration::from_millis(50));
        assert_eq!(clicks.get(), 1, "{kind:?}: a press of its own");
    }
}

/// A dialog comes by itself and goes while the pointer rests in the middle of a
/// drag: the drag goes on neither behind it nor after it.
#[test]
fn a_drag_from_before_does_not_go_on_after() {
    let _serial = serial();
    let alerts = [AlertPresentation::InWindow, AlertPresentation::Native];
    let dialogs = [Dialog::Surface]
        .into_iter()
        .chain(alerts.map(Dialog::Alert));
    let held = [
        "a column",
        "a row",
        "a slider",
        "a grid",
        "a scroll bar",
        "a surface",
    ];
    let mut wrong = Vec::new();
    for (dialog, what) in dialogs.flat_map(|dialog| held.map(|what| (dialog, what))) {
        let volume = signal(2.0);
        let selected = signal(None::<u32>);
        let mut on = midway(move || match what {
            "a slider" => Slider::new(0.0, 10.0).bind(volume).width(300.0).into(),
            "a scroll bar" => {
                let row = |c: Column, i| c.child(Text::new(format!("Row {i}")));
                Scroll::new((0..40).fold(Column::new(), row))
                    .height(120.0)
                    .into()
            }
            "a grid" => {
                let size = GridSize::Fixed {
                    columns: 20,
                    rows: 4,
                };
                CellGrid::new(&CellGridHandle::new())
                    .size(size)
                    .mouse(CellMouse::Report)
                    .on_input(|_| {})
                    .into()
            }
            "a surface" => Surface::new()
                .width(200.0)
                .height(40.0)
                .on_pointer(|_| {})
                .into(),
            _ => {
                let cell = |i: &u32| TableCell::text(format!("Row {i}"));
                let name = TableColumn::new("name", "Name", cell)
                    .width(TableColumnWidth::Fixed(100.0.into()))
                    .resizable(true);
                Table::new(|| (0..5u32).collect(), |i: &u32| *i)
                    .label("Rows")
                    .column(name)
                    .column(TableColumn::new("more", "More", cell))
                    .selection(selected)
                    .into()
            }
        });
        let (hwnd, x, y) = match what {
            "a slider" => {
                let slider = on.hwnd(WidgetKind::Slider, 0);
                let (x, y) = thumb(slider);
                (slider, x, y)
            }
            "a grid" => (on.hwnd(WidgetKind::CellGrid, 0), 20, 10),
            "a surface" => (on.hwnd(WidgetKind::Surface, 0), 20, 10),
            "a scroll bar" => {
                let scroll = nth(&on.driver, WidgetKind::Scroll, 0);
                let st = on.driver.session().shared.state.borrow();
                (st.widgets[&scroll.0].indicator, 2, 2)
            }
            _ => {
                let id = nth(&on.driver, WidgetKind::Table, 0);
                if what == "a row" {
                    (super::table::tests::rows_window(&on.driver, id).0, 20, 5)
                } else {
                    let dpi = super::table::table_dpi(&on.driver.session().shared, id);
                    let width = super::table::tests::width_of(&on.driver, id, 0);
                    (
                        on.driver.hwnd(id).unwrap(),
                        crate::logic::to_px(width, dpi),
                        8,
                    )
                }
            }
        };
        send(hwnd, WM_LBUTTONDOWN, 1, at(x, y));
        assert_eq!(capture(), hwnd, "{what}");
        let place = |on: &Midway| match what {
            "a scroll bar" => {
                let scroll = nth(&on.driver, WidgetKind::Scroll, 0);
                let shared = &on.driver.session().shared;
                format!("{:?}", super::frames::snapshot_scroll(shared, scroll))
            }
            "a slider" => send(hwnd, super::TBM_GETPOS, 0, 0).to_string(),
            _ => String::new(),
        };
        on.driver.run_for(Duration::from_millis(50));
        let before = place(&on);
        on.driver.take_events();
        on.open_by(dialog);
        let mut is_held = capture() == hwnd;
        // The app hears of the end, if it heard of the press.
        let ends = ending(&on.driver.take_events());
        let ended = match what {
            "a grid" | "a surface" => ends == [PointerPhase::Cancel],
            _ => ends.is_empty(),
        };
        let move_on = |on: &mut Midway| {
            for by in [10, 20, 30] {
                let (dx, dy) = match what {
                    "a scroll bar" => (0, by),
                    _ => (by, 0),
                };
                send(hwnd, WM_MOUSEMOVE, 1, at(x + dx, y + dy));
            }
            on.driver.run_for(Duration::from_millis(50));
        };
        move_on(&mut on);
        on.close_by(dialog);
        is_held |= capture() == hwnd;
        move_on(&mut on);
        send(hwnd, WM_LBUTTONUP, 0, at(x, y));
        on.driver.run_for(Duration::from_millis(50));
        let mut told = on.driver.take_events();
        told.retain(|e| {
            matches!(
                e,
                Event::ValueChanged { .. }
                    | Event::ColumnResized { .. }
                    | Event::RowSelectionChanged { .. }
                    | Event::RowSelectIntent { .. }
            ) || !phases(std::slice::from_ref(e)).is_empty()
        });
        let stays = place(&on) == before && selected.get_untracked().is_none();
        if is_held || !ended || !told.is_empty() || !stays {
            wrong.push(format!(
                "{what}, {dialog:?}: held {is_held}, ended {ends:?}, told {told:?}, stays {stays}"
            ));
        }
        assert!(on.driver.take_error().is_none(), "{what}, {dialog:?}");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A press that another program sends to what a dialog is over holds nothing
/// and tells nothing.
#[test]
fn a_press_behind_the_dialog_holds_nothing() {
    let _serial = serial();
    let mut on = midway(|| {
        let size = GridSize::Fixed {
            columns: 20,
            rows: 4,
        };
        Column::new()
            .child(
                Surface::new()
                    .width(200.0)
                    .height(40.0)
                    .on_click(|| {})
                    .on_pointer(|_| {}),
            )
            .child(
                CellGrid::new(&CellGridHandle::new())
                    .size(size)
                    .mouse(CellMouse::Report)
                    .on_input(|_| {}),
            )
            .child(
                Table::new(|| (0..5u32).collect(), |i: &u32| *i)
                    .label("Rows")
                    .column(TableColumn::new("name", "Name", |i: &u32| {
                        TableCell::text(format!("Row {i}"))
                    })),
            )
            .into()
    });
    let table = nth(&on.driver, WidgetKind::Table, 0);
    let (rows, _) = super::table::tests::rows_window(&on.driver, table);
    let all = [
        ("a surface", on.hwnd(WidgetKind::Surface, 0)),
        ("a grid", on.hwnd(WidgetKind::CellGrid, 0)),
        ("a header", on.hwnd(WidgetKind::Table, 0)),
        ("rows", rows),
    ];
    for covered in [false, true] {
        if covered {
            on.open();
        }
        for (what, hwnd) in all {
            on.driver.take_events();
            send(hwnd, WM_LBUTTONDOWN, 1, at(20, 8));
            let held = if covered { HWND::default() } else { hwnd };
            assert_eq!(capture(), held, "{what}, covered {covered}");
            send(hwnd, WM_LBUTTONUP, 0, at(20, 8));
            on.driver.run_for(Duration::from_millis(50));
            let told = phases(&on.driver.take_events());
            assert!(!covered || told.is_empty(), "{what}: {told:?}");
        }
    }
}

/// A press takes the focus from a number field, which takes what was typed, and
/// the app opens a dialog at that: the press is none, whatever it is on. So it
/// is as assistive technology puts the focus on a row.
#[test]
fn a_press_that_opens_a_dialog_by_the_focus_is_none() {
    let _serial = serial();
    let kinds = [
        ("a surface", WidgetKind::Surface),
        ("a grid", WidgetKind::CellGrid),
        ("a header", WidgetKind::Table),
        ("rows", WidgetKind::Table),
        ("a row's focus", WidgetKind::Table),
        ("a check box", WidgetKind::Checkbox),
    ];
    for (what, kind) in kinds {
        for answer in Answer::ALL {
            let opens = answer.comes();
            let heard = Rc::new(Cell::new(0));
            let hears = heard.clone();
            let mut on = midway(move || {
                let tell = {
                    let hears = hears.clone();
                    move || hears.set(hears.get() + 1)
                };
                let (value, on_, selected) = (signal(1.0), signal(false), signal(None::<u32>));
                let number = NumberInput::new(0.0, 10.0)
                    .value(move || value.get())
                    .on_change(move |to| {
                        value.set(to);
                        answer.give();
                    });
                let size = GridSize::Fixed {
                    columns: 20,
                    rows: 4,
                };
                let below: View = match kind {
                    WidgetKind::Surface => Surface::new()
                        .width(200.0)
                        .height(40.0)
                        .focusable(true)
                        .on_pointer(move |_| tell())
                        .into(),
                    WidgetKind::CellGrid => CellGrid::new(&CellGridHandle::new())
                        .size(size)
                        .mouse(CellMouse::Report)
                        .on_input(move |input| {
                            if matches!(input, CellInput::Pointer(_)) {
                                tell();
                            }
                        })
                        .into(),
                    WidgetKind::Checkbox => Checkbox::new("Check")
                        .checked(move || on_.get())
                        .on_toggle(move |to| {
                            on_.set(to);
                            tell();
                        })
                        .into(),
                    _ => {
                        let sort = signal(None);
                        effect(move || {
                            if selected.get().is_some() || sort.get().is_some() {
                                tell();
                            }
                        });
                        let name = TableColumn::new("name", "Name", |i: &u32| {
                            TableCell::text(format!("Row {i}"))
                        });
                        Table::new(|| (0..5u32).collect(), |i: &u32| *i)
                            .label("Rows")
                            .column(name.sort_by(|a, b| a.cmp(b)))
                            .sort(sort)
                            .selection(selected)
                            .into()
                    }
                };
                Column::new().child(number).child(below).into()
            });
            let field = nth(&on.driver, WidgetKind::NumberInput, 0);
            on.driver.perform(field, NativeAction::Focus);
            on.driver.pump(SETTLE);
            send(on.driver.hwnd(field).unwrap(), EM_SETSEL, 0, -1);
            on.driver
                .key_press(W, Key::Character('7'), Modifiers::NONE)
                .unwrap();
            let root = on.driver.window_hwnd(W).unwrap();
            let id = nth(&on.driver, kind, 0);
            let hwnd = match what {
                "rows" => super::table::tests::rows_window(&on.driver, id).0,
                _ => on.driver.hwnd(id).unwrap(),
            };
            heard.set(0);
            if what == "a row's focus" {
                // SAFETY: a plain call on a live object.
                let _ = unsafe { element(root, Some("Row 0")).SetFocus() };
            } else {
                send(hwnd, WM_LBUTTONDOWN, 1, at(8, 8));
                if opens && kind == WidgetKind::Table {
                    // The next batch would let go of it too.
                    assert_eq!(capture(), HWND::default(), "{what}: at once");
                }
                on.driver.pump(SETTLE);
                if opens {
                    assert_eq!(capture(), HWND::default(), "{what} holds the pointer");
                }
                send(hwnd, WM_LBUTTONUP, 0, at(8, 8));
            }
            on.driver.run_for(Duration::from_millis(50));
            answer.was_given(&on, what);
            assert_eq!(heard.get() == 0, opens, "{what}, {answer:?}");
            assert!(on.driver.take_error().is_none(), "{what}");
        }
    }
}

/// Texts, sent while the state is borrowed for a change: refused, whatever the
/// message, and no panic ends the session.
#[test]
fn a_text_sent_while_the_state_is_borrowed_is_refused() {
    let _serial = serial();
    for kind in [
        WidgetKind::TextInput,
        WidgetKind::SecureInput,
        WidgetKind::TextArea,
    ] {
        let mut on = covered(kind);
        let shared = on.driver.session().shared.clone();
        let search = search_id(&on.driver);
        let edit = {
            let st = shared.shell_state();
            let bar = st.windows[&W.0].bar.as_ref().unwrap();
            bar.field(search).unwrap().edit
        };
        on.driver.use_system_clipboard();
        super::services::write_system_clipboard(on.root(), "pasted").expect("the clipboard");
        shared.kit.set_text(edit, "find");
        changes(&mut on.driver);
        let field = on.hwnd();
        let write = || {
            for hwnd in [field, edit] {
                send_text(hwnd, WM_SETTEXT, 0, "set");
                send_text(hwnd, EM_REPLACESEL, 1, "replaced");
                send(hwnd, WM_PASTE, 0, 0);
                send(hwnd, WM_CLEAR, 0, 0);
                send(hwnd, WM_CHAR, 'x' as usize, 1);
                send(hwnd, WM_KEYDOWN, 0x2E, 1); // Delete
                send(hwnd, EM_UNDO, 0, 0);
                send(hwnd, EM_SETSEL, 1, 2);
                send(hwnd, WM_MOUSEWHEEL, 120 << 16, 0);
                send(hwnd, EM_LINESCROLL, 0, 1);
            }
        };
        for half in Half::BOTH {
            half.changing(&shared, write);
        }
        assert_eq!(on.text(), "a kept text", "{kind:?}");
        assert_eq!(get_window_text(edit), "find", "{kind:?}");
        let told = changes(&mut on.driver);
        assert!(told.is_empty(), "{kind:?}: {told:?}");
        let error = on.driver.take_error();
        assert!(error.is_none(), "{kind:?}: {error:?}");
        send_text(field, EM_REPLACESEL, 1, "replaced");
        send_text(edit, EM_REPLACESEL, 1, "replaced");
        assert!(!changes(&mut on.driver).is_empty(), "{kind:?}");
    }
}

/// The other controls: each shows after what it showed before.
#[test]
fn a_change_sent_while_the_state_is_borrowed_is_refused() {
    let _serial = serial();
    let (on_, size, side) = (signal(false), signal(0usize), signal(0usize));
    let (volume, number) = (signal(2.0), signal(3.0));
    let mut on = midway(move || {
        let rows = (0..40).fold(Column::new(), |c, i| c.child(Text::new(format!("Row {i}"))));
        Column::new()
            .child(Button::new("Erase").on_click(|| {}))
            .child(Checkbox::new("Check").bind(on_))
            .child(Select::new(["Small", "Medium", "Large"]).bind(size))
            .child(RadioGroup::new(["Left", "Right"]).bind(side))
            .child(Slider::new(0.0, 10.0).bind(volume))
            .child(NumberInput::new(0.0, 10.0).bind(number))
            .child(
                Surface::new()
                    .width(60.0)
                    .height(20.0)
                    .on_click(|| {})
                    .on_pointer(|_| {}),
            )
            .child(Scroll::new(rows).height(60.0))
            .into()
    });
    let shared = on.driver.session().shared.clone();
    let root = on.driver.window_hwnd(W).unwrap();
    let [erase, check, combo, slider, pad] = [
        WidgetKind::Button,
        WidgetKind::Checkbox,
        WidgetKind::Select,
        WidgetKind::Slider,
        WidgetKind::Surface,
    ]
    .map(|kind| on.hwnd(kind, 0));
    let scroll_id = nth(&on.driver, WidgetKind::Scroll, 0);
    let (rows, up, scroll, bar) = {
        let st = shared.state.borrow();
        let one = |kind| &st.widgets[&nth(&on.driver, kind, 0).0];
        let scroll = one(WidgetKind::Scroll);
        (
            one(WidgetKind::RadioGroup)
                .radio
                .as_ref()
                .unwrap()
                .buttons
                .clone(),
            one(WidgetKind::NumberInput).number.as_ref().unwrap().updown,
            scroll.hwnd,
            scroll.indicator,
        )
    };
    let shown = || {
        let get = |hwnd, msg| send(hwnd, msg, 0, 0);
        [
            get(check, BM_GETCHECK),
            get(combo, CB_GETCURSEL),
            get(rows[0], BM_GETCHECK),
            get(rows[1], BM_GETCHECK),
            get(slider, super::TBM_GETPOS),
            get(up, windows::Win32::UI::Controls::UDM_GETPOS32),
            super::frames::snapshot_scroll(&shared, scroll_id).map_or(-1, |s| s.0) as isize,
        ]
    };
    let mut middle = RECT::default();
    // SAFETY: a plain query of a live window.
    unsafe { GetWindowRect(scroll, &mut middle) }.unwrap();
    let over = at(
        (middle.left + middle.right) / 2,
        (middle.top + middle.bottom) / 2,
    );
    let pad_id = super::asked::widget_at(&shared, pad).unwrap();
    let act = |asked: [usize; 2]| {
        // SAFETY: a plain query of a live window.
        let parent = |hwnd| unsafe { GetParent(hwnd) }.unwrap();
        // The combo box has its choice made before it reports it.
        shared.kit.suppress.set(shared.kit.suppress.get() + 1);
        send(combo, CB_SETCURSEL, 2, 0);
        shared.kit.suppress.set(shared.kit.suppress.get() - 1);
        send(
            parent(combo),
            WM_COMMAND,
            (CBN_SELCHANGE as usize) << 16,
            combo.0 as isize,
        );
        send(slider, TBM_SETPOS, 1, super::SLIDER_TICKS as isize);
        send(parent(slider), WM_HSCROLL, 4, slider.0 as isize);
        spin(up);
        send(root, WM_MOUSEWHEEL, (-120i16 as u16 as usize) << 16, over);
        send(scroll, WM_VSCROLL, 1, 0);
        send(bar, WM_NCHITTEST, 0, over);
        send(bar, WM_LBUTTONDOWN, 1, at(2, 2));
        send(bar, WM_MOUSEMOVE, 1, at(2, 9));
        send(bar, WM_LBUTTONUP, 0, at(2, 9));
        send(pad, WM_NCHITTEST, 0, over);
        send(pad, WM_LBUTTONDOWN, 1, at(5, 5));
        send(pad, WM_LBUTTONUP, 0, at(5, 5));
        for number in asked {
            send(pad, super::window::asked_message(), number, 0);
        }
    };
    // What a client asked of the pad, whose message is on its way.
    let asked = || {
        use super::asked::What;
        [What::Value(0.0), What::Click].map(|what| super::asked::accept(&shared, pad_id, what))
    };
    // A press gives a button the focus first, which is no change of this kind.
    for first in [erase, check, rows[1]] {
        // SAFETY: a focus change on a live window of this thread.
        let _ = unsafe { SetFocus(Some(first)) };
        on.driver.pump(SETTLE);
        changes(&mut on.driver);
        let before = shown();
        for half in Half::BOTH {
            half.changing(&shared, || send(first, BM_CLICK, 0, 0));
        }
        let told = changes(&mut on.driver);
        assert!(told.is_empty(), "{told:?}");
        assert_eq!(shown(), before);
    }
    let before = shown();
    for half in Half::BOTH {
        let asked = asked();
        half.changing(&shared, || act(asked));
    }
    assert_eq!(capture(), HWND::default());
    let told = changes(&mut on.driver);
    assert!(told.is_empty(), "{told:?}");
    let error = on.driver.take_error();
    assert!(error.is_none(), "{error:?}");
    assert_eq!(shown(), before);
    act(asked());
    assert!(!changes(&mut on.driver).is_empty());
    assert_ne!(shown(), before);
}

/// What had the focus in a window as a dialog came over it, and was disabled or
/// hidden while another window was in use, has lost it for good: the window
/// comes back, and the app hears of no focus.
#[test]
fn a_field_of_a_window_that_was_left_loses_the_focus_too() {
    use aluminium_core::protocol::{Mutation, Prop, WindowId};
    use windows::Win32::UI::Input::KeyboardAndMouse::SetActiveWindow;
    let _serial = serial();
    for way in ["nothing", "disabled", "hidden"] {
        let enabled = signal(true);
        let heard: Rc<RefCell<Vec<bool>>> = Rc::default();
        let come: Rc<Cell<Option<Dialog>>> = Rc::default();
        let (hears, comes) = (heard.clone(), come.clone());
        let first = move || {
            let (hears, comes) = (hears.clone(), comes.clone());
            interval(10, move || {
                if comes.take().is_some() {
                    notice();
                }
            })
            .detach();
            TextInput::new()
                .enabled(enabled)
                .on_focus(move |has| hears.borrow_mut().push(has))
                .into()
        };
        let app = App::new()
            .window(Window::new("First", first).size(300.0, 200.0))
            .window(Window::new("Second", || TextInput::new().into()).size(300.0, 200.0));
        let mut on = Midway {
            driver: start(app),
            come,
        };
        let [here, there] = [0, 1].map(|n| nth(&on.driver, WidgetKind::TextInput, n));
        let to = |on: &mut Midway, window: u32| {
            let window = on.driver.window_hwnd(WindowId(window)).unwrap();
            // SAFETY: a plain activation of a live window of this thread.
            let _ = unsafe { SetActiveWindow(window) };
            on.driver.run_for(Duration::from_millis(50));
        };
        bring_to_front(on.driver.window_hwnd(W).unwrap());
        on.driver.perform(here, NativeAction::Focus);
        on.driver.pump(SETTLE);
        assert_eq!(on.driver.focused(), Some(here), "{way}");
        on.open();
        to(&mut on, 2);
        on.driver.perform(there, NativeAction::Focus);
        on.driver.run_for(Duration::from_millis(50));
        assert_eq!(on.driver.focused(), Some(there), "{way}");
        for off in [true, false] {
            match way {
                "disabled" => {
                    on.driver.core().handle().setter(&enabled).set(!off);
                }
                "hidden" => {
                    let prop = Prop::Hidden(off);
                    let hide = Mutation::SetProp { id: here, prop };
                    on.driver.apply_mutations(vec![hide]).unwrap();
                }
                _ => {}
            }
            on.driver.run_for(Duration::from_millis(50));
        }
        assert_eq!(on.driver.focused(), Some(there), "{way}");
        heard.take();
        to(&mut on, 1);
        let keeps = way == "nothing";
        assert_eq!(on.driver.focused(), keeps.then_some(here), "{way}");
        assert_eq!(*heard.borrow(), if keeps { vec![true] } else { vec![] });
    }
}
