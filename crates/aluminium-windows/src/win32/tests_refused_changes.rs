//! Behind a dialog the user changes nothing without the focus either: not by
//! assistive technology, nor by another program's messages
//! (`set_aside::may_change`). The app does, and once the dialog is gone all of
//! it works again.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::components::content::{Cell as TableCell, Table, TableColumn};
use aluminium_core::controls::Segmented;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, Key, Modifiers, Mutation, WidgetId, WidgetKind};
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
use aluminium_core::AccessibilityAction as Action;

use super::asked::What;
use super::driver::Win32TestDriver;
use super::tests::{nth, serial, start, window, SETTLE};
use super::tests_command_bar::{search_id, W};
use super::tests_set_aside::{covered, Order, OPEN};
use super::text::get_window_text;

use windows::core::{Interface, BSTR, HSTRING};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Controls::{EM_REPLACESEL, TBM_SETPOS};
use windows::Win32::UI::WindowsAndMessaging::{
    GetParent, GetWindowRect, SendMessageW, BM_CLICK, BM_GETCHECK, BM_SETCHECK, CBN_SELCHANGE,
    CB_ERR, CB_GETCURSEL, CB_GETDROPPEDSTATE, CB_SELECTSTRING, CB_SETCURSEL, CB_SHOWDROPDOWN,
    OBJID_CLIENT, WM_CHAR, WM_COMMAND, WM_DEADCHAR, WM_HSCROLL, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEWHEEL, WM_PASTE, WM_SETTEXT, WM_VSCROLL,
};

pub(super) fn send(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    // SAFETY: a message to a live window of this thread; what it points at
    // outlives the call.
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wparam)), Some(LPARAM(lparam))) }.0
}

/// The message that `hwnd` is asked for `what` comes to it. It was accepted
/// just now, as if nothing had been in the way.
pub(super) fn asked(driver: &Win32TestDriver, hwnd: HWND, what: What) {
    let shared = &driver.session().shared;
    let id = super::asked::widget_at(shared, hwnd).expect("a widget");
    let number = super::asked::accept(shared, id, what);
    send(hwnd, super::window::asked_message(), number, 0);
}

pub(super) fn send_text(hwnd: HWND, msg: u32, wparam: usize, text: &str) -> isize {
    let text = HSTRING::from(text);
    send(hwnd, msg, wparam, text.as_ptr() as isize)
}

/// The UI Automation element of `hwnd`, or the first in it named `name`.
pub(super) fn element(hwnd: HWND, name: Option<&str>) -> IUIAutomationElement {
    // SAFETY: COM on this thread, which the driver initialized; plain calls on
    // live objects.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).expect("UIA");
        let root = automation.ElementFromHandle(hwnd).expect("its element");
        let Some(name) = name else { return root };
        let name = VARIANT::from(BSTR::from(name));
        let named = automation.CreatePropertyCondition(UIA_NamePropertyId, &name);
        root.FindFirst(TreeScope_Descendants, &named.unwrap())
            .expect("an element of that name")
    }
}

pub(super) fn pattern<T: Interface>(element: &IUIAutomationElement, id: UIA_PATTERN_ID) -> T {
    // SAFETY: a plain call on a live object.
    unsafe { element.GetCurrentPatternAs(id) }.expect("the pattern")
}

/// What `driver` has told the app since it was last asked, but for the focus,
/// the pointer and the time.
pub(super) fn changes(driver: &mut Win32TestDriver) -> Vec<Event> {
    driver.run_for(Duration::from_millis(100));
    let mut events = driver.take_events();
    events.retain(|e| {
        let what = format!("{e:?}");
        let other = [
            "Focus",
            "Tick",
            "Hover",
            "Pointer",
            "Window",
            "Environment",
            "Wake",
        ];
        !other.iter().any(|w| what.starts_with(w))
    });
    events
}

/// A window with `content` and a button that opens a dialog over it, with a
/// text and nothing that takes the focus.
struct Under {
    driver: Win32TestDriver,
    open: WidgetId,
    shown: Rc<RefCell<Option<OverlayHandle>>>,
    /// The app closes it next.
    close: Rc<Cell<bool>>,
}

fn under(content: impl Fn() -> View + 'static) -> Under {
    let shown: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let close: Rc<Cell<bool>> = Rc::default();
    let (shows, closes) = (shown.clone(), close.clone());
    let driver = start(window(move || {
        let (shows, closes, open) = (shows.clone(), closes.clone(), shows.clone());
        interval(10, move || {
            if closes.take() {
                open.take().expect("a dialog").close();
            }
        })
        .detach();
        let open = Button::new("Open").on_click(move || {
            let notice = || Text::new("Notice").into();
            let notice = show_modal_overlay(OverlayPlacement::Center, notice);
            shows.replace(Some(notice));
        });
        Column::new().child(open).child(content()).into()
    }));
    let open = nth(&driver, WidgetKind::Button, 0);
    Under {
        driver,
        open,
        shown,
        close,
    }
}

impl Under {
    fn show(&mut self) {
        self.driver.perform(self.open, NativeAction::Click);
        self.driver.pump(SETTLE);
        assert!(self.shown.borrow().is_some(), "no dialog");
        changes(&mut self.driver);
    }

    fn close(&mut self) {
        self.close.set(true);
        let shown = self.shown.clone();
        super::tests_drawn_menus::until(&mut self.driver, "it closes", |_| {
            shown.borrow().is_none()
        });
        changes(&mut self.driver);
    }

    fn hwnd(&self, kind: WidgetKind, n: usize) -> HWND {
        self.driver.hwnd(nth(&self.driver, kind, n)).unwrap()
    }

    /// `act` changes nothing behind the dialog, what `shown` says included,
    /// and the app hears nothing; with the dialog gone it does.
    #[track_caller]
    fn refused(
        &mut self,
        what: &str,
        act: impl Fn(&mut Win32TestDriver),
        shown: impl Fn(&mut Win32TestDriver) -> String,
    ) {
        self.show();
        let before = shown(&mut self.driver);
        act(&mut self.driver);
        let told = changes(&mut self.driver);
        assert!(told.is_empty(), "{what}: {told:?}");
        assert_eq!(shown(&mut self.driver), before, "{what}");
        self.close();
        act(&mut self.driver);
        let told = changes(&mut self.driver);
        let changed = !told.is_empty() || shown(&mut self.driver) != before;
        assert!(changed, "{what}: nothing with the dialog gone");
        let error = self.driver.take_error();
        assert!(error.is_none(), "{what}: {error:?}");
    }
}

/// Texts: messages, UI Automation's Value, MSAA's. The app's own goes in.
#[test]
fn a_field_takes_no_text() {
    let _serial = serial();
    for kind in [
        WidgetKind::TextInput,
        WidgetKind::SecureInput,
        WidgetKind::TextArea,
    ] {
        let mut on = covered(kind);
        on.driver.use_system_clipboard();
        let hwnd = on.hwnd();
        super::services::write_system_clipboard(on.root(), "pasted").expect("the clipboard");
        let write = || {
            send_text(hwnd, WM_SETTEXT, 0, "set");
            send_text(hwnd, EM_REPLACESEL, 1, "replaced");
            send(hwnd, WM_PASTE, 0, 0);
            send(hwnd, WM_CHAR, 'x' as usize, 1);
            let value: IUIAutomationValuePattern =
                pattern(&element(hwnd, None), UIA_ValuePatternId);
            // Refused, or told that it is done: nothing changes.
            // SAFETY: plain calls on live objects.
            unsafe {
                let _ = value.SetValue(&BSTR::from("spoken"));
                let acc = accessible(hwnd);
                let _ = acc.put_accValue(&VARIANT::from(0i32), &BSTR::from("spoken"));
            }
        };
        on.order(OPEN);
        changes(&mut on.driver);
        write();
        let told = changes(&mut on.driver);
        assert!(told.is_empty(), "{kind:?}: {told:?}");
        assert_eq!(on.text(), "a kept text", "{kind:?}");
        on.order(Order::Write("from the app"));
        assert_eq!(on.text(), "from the app", "{kind:?}");
        on.order(Order::Close);
        write();
        changes(&mut on.driver);
        assert!(!on.text().contains("app"), "{kind:?}: {}", on.text());
        assert_eq!(on.value.get_untracked(), on.text(), "{kind:?}");
    }
}

/// `hwnd`'s accessible object, as Windows gives it out.
fn accessible(hwnd: HWND) -> IAccessible {
    let mut object = std::ptr::null_mut();
    // SAFETY: a live window; `object` is valid for writes and becomes ours.
    unsafe {
        AccessibleObjectFromWindow(hwnd, OBJID_CLIENT.0 as u32, &IAccessible::IID, &mut object)
            .expect("an accessible object");
        IAccessible::from_raw(object)
    }
}

/// The command bar's search field.
#[test]
fn the_search_field_takes_no_text() {
    let _serial = serial();
    let mut on = covered(WidgetKind::TextInput);
    let search = search_id(&on.driver);
    let edit = {
        let st = on.driver.session().shared.state.borrow();
        let bar = st.shell.windows[&W.0].bar.as_ref().unwrap();
        bar.field(search).unwrap().edit
    };
    on.order(OPEN);
    changes(&mut on.driver);
    for (msg, text) in [(WM_SETTEXT, "set"), (EM_REPLACESEL, "replaced")] {
        send_text(edit, msg, 0, text);
        let told = changes(&mut on.driver);
        assert!(told.is_empty(), "{text}: {told:?}");
        assert_eq!(get_window_text(edit), "", "{text}");
    }
    on.order(Order::Close);
    changes(&mut on.driver);
    send_text(edit, WM_SETTEXT, 0, "set");
    assert!(!changes(&mut on.driver).is_empty());
    assert_eq!(get_window_text(edit), "set");
}

/// What is typed in a number field is its value as the focus goes to the
/// dialog. No other is set after that.
#[test]
fn a_typed_number_is_taken_and_no_other() {
    let _serial = serial();
    for focusable in [false, true] {
        let what = format!("focusable {focusable}");
        let value = signal(1.0);
        let come = Rc::new(Cell::new(false));
        let comes = come.clone();
        let mut driver = start(window(move || {
            let comes = comes.clone();
            interval(10, move || {
                if comes.take() {
                    let content = move || match focusable {
                        true => Button::new("In it").into(),
                        false => Text::new("Notice").into(),
                    };
                    std::mem::forget(show_modal_overlay(OverlayPlacement::Center, content));
                }
            })
            .detach();
            let field = NumberInput::new(0.0, 10.0).bind(value);
            Column::new().child(field).into()
        }));
        let field = nth(&driver, WidgetKind::NumberInput, 0);
        let hwnd = driver.hwnd(field).unwrap();
        driver.perform(field, NativeAction::Focus);
        driver.pump(SETTLE);
        use windows::Win32::UI::Controls::EM_SETSEL;
        send(hwnd, EM_SETSEL, 0, -1);
        driver
            .key_press(W, Key::Character('7'), Modifiers::NONE)
            .unwrap();
        assert_eq!(get_window_text(hwnd), "7");
        assert_eq!(value.get_untracked(), 1.0, "{what}: not typed to the end");
        come.set(true);
        super::tests_drawn_menus::until(&mut driver, "it is taken", |_| {
            value.get_untracked() == 7.0
        });
        driver.run_for(Duration::from_millis(100));
        changes(&mut driver);
        send_text(hwnd, WM_SETTEXT, 0, "3");
        driver.perform(field, NativeAction::Step(true));
        let up = {
            let st = driver.session().shared.state.borrow();
            st.content.widgets[&field.0].number.as_ref().unwrap().updown
        };
        spin(up);
        let told = changes(&mut driver);
        assert!(told.is_empty(), "{what}: {told:?}");
        assert_eq!(value.get_untracked(), 7.0, "{what}");
        assert_eq!(get_window_text(hwnd), "7", "{what}");
    }
}

/// The up-down `up` asks its parent for one step.
pub(super) fn spin(up: HWND) {
    use windows::Win32::UI::Controls::{NMHDR, NMUPDOWN, UDN_DELTAPOS};
    use windows::Win32::UI::WindowsAndMessaging::WM_NOTIFY;
    let asked = NMUPDOWN {
        hdr: NMHDR {
            hwndFrom: up,
            idFrom: 0,
            code: UDN_DELTAPOS,
        },
        iPos: 0,
        iDelta: 1,
    };
    // SAFETY: a plain query of a live window.
    let parent = unsafe { GetParent(up) }.unwrap();
    send(parent, WM_NOTIFY, 0, &raw const asked as isize);
}

/// The native controls, by the messages their notifications come from.
#[test]
fn native_controls_take_no_message() {
    let _serial = serial();
    let (on, off) = (signal(false), signal(false));
    let (size, side, volume) = (signal(0usize), signal(0usize), signal(2.0));
    let mut under = under(move || {
        Column::new()
            .child(Button::new("Erase").on_click(|| {}))
            .child(Checkbox::new("Check").bind(on))
            .child(Switch::new().bind(off))
            .child(Select::new(["Small", "Medium", "Large"]).bind(size))
            .child(RadioGroup::new(["Left", "Right"]).bind(side))
            .child(Slider::new(0.0, 10.0).bind(volume))
            .into()
    });
    let erase = under.hwnd(WidgetKind::Button, 1);
    let click = |hwnd| {
        move |_: &mut Win32TestDriver| {
            send(hwnd, BM_CLICK, 0, 0);
        }
    };
    under.refused("BM_CLICK", click(erase), |_| String::new());
    let invoke = move |_: &mut Win32TestDriver| {
        let invoke: IUIAutomationInvokePattern =
            pattern(&element(erase, None), UIA_InvokePatternId);
        // SAFETY: a plain call on a live object.
        let _ = unsafe { invoke.Invoke() };
    };
    under.refused("Invoke", invoke, |_| String::new());
    for kind in [WidgetKind::Checkbox, WidgetKind::Switch] {
        let hwnd = under.hwnd(kind, 0);
        let shown = move |_: &mut Win32TestDriver| send(hwnd, BM_GETCHECK, 0, 0).to_string();
        under.refused(&format!("{kind:?}: BM_CLICK"), click(hwnd), shown);
        let toggle = move |_: &mut Win32TestDriver| {
            // SAFETY: a plain call on a live object.
            let _ = unsafe { accessible(hwnd).accDoDefaultAction(&VARIANT::from(0i32)) };
        };
        under.refused(&format!("{kind:?}: MSAA"), toggle, shown);
        let check = move |_: &mut Win32TestDriver| {
            let other = 1 - send(hwnd, BM_GETCHECK, 0, 0);
            send(hwnd, BM_SETCHECK, other as usize, 0);
        };
        under.refused(&format!("{kind:?}: BM_SETCHECK"), check, shown);
    }
    let group = nth(&under.driver, WidgetKind::RadioGroup, 0);
    let rows = {
        let st = under.driver.session().shared.state.borrow();
        st.content.widgets[&group.0]
            .radio
            .as_ref()
            .unwrap()
            .buttons
            .clone()
    };
    let (left, right) = (rows[0], rows[1]);
    under.refused("a radio button", click(right), move |_| {
        send(left, BM_GETCHECK, 0, 0).to_string()
    });
    let check = move |_: &mut Win32TestDriver| {
        send(left, BM_SETCHECK, 1, 0);
    };
    under.refused("a radio button: BM_SETCHECK", check, move |_| {
        send(left, BM_GETCHECK, 0, 0).to_string()
    });
    let combo = under.hwnd(WidgetKind::Select, 0);
    let chosen = move |_: &mut Win32TestDriver| {
        let (at, open) = (CB_GETCURSEL, CB_GETDROPPEDSTATE);
        format!("{} {}", send(combo, at, 0, 0), send(combo, open, 0, 0))
    };
    let choose = move |_: &mut Win32TestDriver| {
        send(combo, CB_SETCURSEL, 2, 0);
        // SAFETY: a plain query of a live window.
        let parent = unsafe { GetParent(combo) }.unwrap();
        let (code, from) = ((CBN_SELCHANGE as usize) << 16, combo.0 as isize);
        send(parent, WM_COMMAND, code, from);
    };
    under.refused("CB_SETCURSEL", choose, chosen);
    under.show();
    // These tell nobody.
    let before = chosen(&mut under.driver);
    assert_eq!(send(combo, CB_SETCURSEL, 0, 0), CB_ERR as isize);
    assert_eq!(
        send_text(combo, CB_SELECTSTRING, usize::MAX, "Medium"),
        CB_ERR as isize
    );
    send(combo, CB_SHOWDROPDOWN, 1, 0);
    let expand: IUIAutomationExpandCollapsePattern =
        pattern(&element(combo, None), UIA_ExpandCollapsePatternId);
    // SAFETY: a plain call on a live object.
    let _ = unsafe { expand.Expand() };
    under.driver.run_for(Duration::from_millis(100));
    assert_eq!(chosen(&mut under.driver), before);
    // The app chooses.
    under.driver.core().handle().setter(&size).set(1);
    under.driver.pump(SETTLE);
    assert_eq!(chosen(&mut under.driver), "1 0");
    under.close();
    let slider = under.hwnd(WidgetKind::Slider, 0);
    let at = move |_: &mut Win32TestDriver| send(slider, super::TBM_GETPOS, 0, 0).to_string();
    let slide = move |_: &mut Win32TestDriver| {
        send(slider, TBM_SETPOS, 1, super::SLIDER_TICKS as isize);
        // SAFETY: a plain query of a live window.
        let parent = unsafe { GetParent(slider) }.unwrap();
        send(parent, WM_HSCROLL, 4, slider.0 as isize);
    };
    under.refused("a slider", slide, at);
    // With nobody told.
    let slide = move |_: &mut Win32TestDriver| {
        send(slider, TBM_SETPOS, 1, 0);
    };
    under.refused("TBM_SETPOS", slide, at);
}

/// The drawn controls, whose accessible objects are the backend's: a press, a
/// value, an option. They say that they are not enabled.
#[test]
fn drawn_controls_refuse_assistive_technology() {
    let _serial = serial();
    let (volume, view) = (signal(2.0), signal(0usize));
    let mut under = under(move || {
        let controls = Column::new()
            .child(
                Surface::new()
                    .padding(8.0)
                    .a11y_label("Pad")
                    .on_click(|| {})
                    .child(Text::new("Press")),
            )
            .child(Slider::new(0.0, 10.0).bind(volume).a11y_label("Volume"))
            .child(
                Segmented::new(["Day", "Week", "Month"])
                    .selected(move || view.get())
                    .on_select(move |i| view.set(i))
                    .a11y_label("View"),
            );
        ThemeScope::control_style(ControlStyle::Themed, controls).into()
    });
    let root = under.driver.window_hwnd(W).unwrap();
    let press = move |_: &mut Win32TestDriver| {
        let invoke: IUIAutomationInvokePattern =
            pattern(&element(root, Some("Pad")), UIA_InvokePatternId);
        // SAFETY: a plain call on a live object.
        let _ = unsafe { invoke.Invoke() };
    };
    under.refused("a clickable surface", press, |_| String::new());
    let answers: Rc<RefCell<Vec<bool>>> = Rc::default();
    let answered = answers.clone();
    let value = move |_: &mut Win32TestDriver| {
        let range: IUIAutomationRangeValuePattern =
            pattern(&element(root, Some("Volume")), UIA_RangeValuePatternId);
        // SAFETY: a plain call on a live object.
        let set = unsafe { range.SetValue(7.0) };
        answered.borrow_mut().push(set.is_ok());
    };
    let set = move |_: &mut Win32TestDriver| volume.get_untracked().to_string();
    under.refused("a range", value, set);
    // By the message alone: asked for in time, or never.
    // SAFETY: a plain property of a live object.
    let rail = unsafe { element(root, Some("Volume")).CurrentNativeWindowHandle() }.unwrap();
    let message = move |driver: &mut Win32TestDriver| asked(driver, rail, What::Value(3.0));
    under.refused("a range by its message", message, set);
    let answered = answers.clone();
    let select = move |_: &mut Win32TestDriver| {
        let item: IUIAutomationSelectionItemPattern =
            pattern(&element(root, Some("Month")), UIA_SelectionItemPatternId);
        // SAFETY: a plain call on a live object.
        answered.borrow_mut().push(unsafe { item.Select() }.is_ok());
    };
    under.refused("an option", select, move |_| {
        view.get_untracked().to_string()
    });
    assert_eq!(*answers.borrow(), [false, true, false, true]);
}

/// The row of a composed list is neither selected nor pressed.
#[test]
fn a_composed_list_keeps_its_selection() {
    use aluminium_core::components::content::{BuildRows, List, ListRow};
    let _serial = serial();
    let (selected, opened) = (signal(None), signal(0u32));
    let mut under = under(move || {
        let row = |n: &u32| ListRow::new(format!("Row {n}"));
        List::new(|| vec![1u32, 2, 3], |n| *n, row)
            .build_rows(BuildRows::All)
            .selection(selected)
            .on_activate(move |_| opened.update(|n| *n += 1))
            .into()
    });
    let root = under.driver.window_hwnd(W).unwrap();
    let answers: Rc<RefCell<Vec<Option<u32>>>> = Rc::default();
    let shown =
        move |_: &mut Win32TestDriver| format!("{:?}", (selected.get_untracked(), opened.get()));
    for (row, press) in [("Row 2", false), ("Row 3", true)] {
        let answered = answers.clone();
        let act = move |_: &mut Win32TestDriver| {
            let row = element(root, Some(row));
            // SAFETY: plain calls on live objects.
            let done = unsafe {
                if press {
                    pattern::<IUIAutomationInvokePattern>(&row, UIA_InvokePatternId).Invoke()
                } else {
                    let id = UIA_SelectionItemPatternId;
                    pattern::<IUIAutomationSelectionItemPattern>(&row, id).Select()
                }
            };
            let refused = done.err().map(|e| e.code().0 as u32);
            answered.borrow_mut().push(refused);
        };
        under.refused(row, act, shown);
    }
    let disabled = Some(UIA_E_ELEMENTNOTENABLED);
    assert_eq!(*answers.borrow(), [disabled, None, disabled, None]);
    // By the message alone.
    let two = element(root, Some("Row 2"));
    // SAFETY: a plain property of a live object.
    let two = unsafe { two.CurrentNativeWindowHandle() }.unwrap();
    for action in [Action::Select, Action::Press] {
        let act = move |driver: &mut Win32TestDriver| asked(driver, two, What::Action(action));
        under.refused("its message", act, shown);
    }
}

/// A table keeps its rows' selection and their order.
#[test]
fn a_table_keeps_its_selection() {
    let _serial = serial();
    let selected = signal(Some(1u32));
    let sort = signal(None);
    let mut under = under(move || {
        Table::new(|| (0..5u32).collect(), |i: &u32| *i)
            .label("Rows")
            .column(
                TableColumn::new("name", "Name", |i: &u32| {
                    TableCell::text(format!("Row {i}"))
                })
                .sort_by(|a, b| a.cmp(b)),
            )
            .sort(sort)
            .selection(selected)
            .into()
    });
    let root = under.driver.window_hwnd(W).unwrap();
    let select = move |_: &mut Win32TestDriver| {
        let item: IUIAutomationSelectionItemPattern =
            pattern(&element(root, Some("Row 3")), UIA_SelectionItemPatternId);
        // SAFETY: plain calls on live objects.
        unsafe {
            let _ = item.Select();
            let _ = element(root, Some("Row 3")).SetFocus();
        }
    };
    let shown = move |_: &mut Win32TestDriver| format!("{:?}", selected.get_untracked());
    under.refused("a row", select, shown);
    assert_eq!(selected.get_untracked(), Some(3));
    let table = under.hwnd(WidgetKind::Table, 0);
    // The scrim is over the rows, but a press of a header is one wherever.
    let press = move |_: &mut Win32TestDriver| {
        let at = 10 << 16 | 20;
        send(table, WM_LBUTTONDOWN, 1, at);
        send(table, WM_LBUTTONUP, 0, at);
    };
    let sorted = move |_: &mut Win32TestDriver| format!("{:?}", sort.get_untracked());
    under.refused("a press on the header", press, sorted);
}

/// A cell grid takes no character, no paste and no selection.
#[test]
fn a_cell_grid_takes_nothing() {
    let _serial = serial();
    let heard: Rc<RefCell<Vec<String>>> = Rc::default();
    let hears = heard.clone();
    let mut under = under(move || {
        let hears = hears.clone();
        let size = GridSize::Fixed {
            columns: 20,
            rows: 4,
        };
        CellGrid::new(&CellGridHandle::new())
            .size(size)
            .on_input(move |input| match input {
                CellInput::Paste(text) => hears.borrow_mut().push(text),
                CellInput::Text(text) => hears.borrow_mut().push(text),
                _ => {}
            })
            .into()
    });
    let grid = nth(&under.driver, WidgetKind::CellGrid, 0);
    let hwnd = under.driver.hwnd(grid).unwrap();
    {
        let shared = under.driver.session().shared.clone();
        let mut services = shared.appliance.services.borrow_mut();
        services.stub.as_mut().unwrap().clipboard = Some("pasted".into());
    }
    let type_ = move |_: &mut Win32TestDriver| {
        send(hwnd, WM_CHAR, 'x' as usize, 1);
    };
    let said = heard.clone();
    under.refused("a character", type_, move |_| {
        format!("{:?}", said.borrow())
    });
    assert_eq!(heard.take(), ["x"]);
    let select = move |driver: &mut Win32TestDriver| {
        let covered = !driver
            .session()
            .shared
            .state
            .borrow()
            .content
            .modals
            .is_empty();
        let text: IUIAutomationTextPattern = pattern(&element(hwnd, None), UIA_TextPatternId);
        // SAFETY: plain calls on live objects.
        let done = unsafe { text.DocumentRange().unwrap().Select() };
        assert_eq!(done.is_err(), covered, "the client is told: {done:?}");
    };
    under.refused("a selection", select, move |driver| {
        format!("{:?}", driver.cells(grid).unwrap().selection)
    });
    heard.take();
    for covered in [true, false] {
        if covered {
            under.show();
        }
        let paste = vec![Mutation::PasteCells { id: grid }];
        under.driver.apply_mutations(paste).unwrap();
        under.driver.run_for(Duration::from_millis(100));
        let pasted: String = heard.take().concat();
        assert_eq!(pasted, if covered { "" } else { "pasted" });
        if covered {
            under.close();
        }
    }
    let accent = move |_: &mut Win32TestDriver| {
        send(hwnd, WM_DEADCHAR, '^' as usize, 1);
    };
    under.refused("a dead key", accent, move |driver| {
        format!("{:?}", driver.cells_marked_text(grid).unwrap())
    });
}

/// Nothing scrolls behind the dialog, by the wheel over it or by UI Automation.
#[test]
fn nothing_scrolls_behind_a_dialog() {
    let _serial = serial();
    let kinds = [
        WidgetKind::Table,
        WidgetKind::Scroll,
        WidgetKind::TextArea,
        WidgetKind::CellGrid,
    ];
    for kind in kinds {
        let handle = CellGridHandle::new();
        let grid = handle.clone();
        let mut under = under(move || match kind {
            WidgetKind::Table => Table::new(|| (0..200u32).collect(), |i: &u32| *i)
                .label("Rows")
                .column(TableColumn::new("name", "Name", |i: &u32| {
                    TableCell::text(format!("Row {i}"))
                }))
                .into(),
            WidgetKind::Scroll => {
                let row = |c: Column, i| c.child(Text::new(format!("Row {i}")));
                Scroll::new((0..60).fold(Column::new(), row))
                    .height(200.0)
                    .into()
            }
            WidgetKind::TextArea => TextArea::new()
                .bind(signal("a line\n".repeat(80)))
                .height(200.0)
                .into(),
            _ => {
                let size = GridSize::Fixed {
                    columns: 20,
                    rows: 10,
                };
                CellGrid::new(&grid).size(size).into()
            }
        });
        super::driver_front::bring_to_front(under.driver.window_hwnd(W).unwrap());
        if kind == WidgetKind::CellGrid {
            let mut line = 0;
            handle.update(|f| super::cell_grid::tests::write_lines(f, &mut line, 300));
        }
        under.driver.pump(SETTLE);
        let id = nth(&under.driver, kind, 0);
        let hwnd = under.driver.hwnd(id).unwrap();
        let root = under.driver.window_hwnd(W).unwrap();
        // A text area has no scroll bar of Windows', and so no Scroll pattern.
        let text = kind == WidgetKind::TextArea;
        let percent = move |_: &mut Win32TestDriver| {
            if text {
                let first = windows::Win32::UI::Controls::EM_GETFIRSTVISIBLELINE;
                return send(hwnd, first, 0, 0).to_string();
            }
            let scroll: IUIAutomationScrollPattern =
                pattern(&element(hwnd, None), UIA_ScrollPatternId);
            // SAFETY: a plain property of a live object.
            let at = unsafe { scroll.CurrentVerticalScrollPercent() }.unwrap();
            format!("{at:.2}")
        };
        let client = move |_: &mut Win32TestDriver| {
            if text {
                send(hwnd, windows::Win32::UI::Controls::EM_LINESCROLL, 0, 9);
                return;
            }
            let scroll: IUIAutomationScrollPattern =
                pattern(&element(hwnd, None), UIA_ScrollPatternId);
            // SAFETY: plain calls on a live object.
            unsafe {
                let _ = scroll.SetScrollPercent(UIA_ScrollPatternNoScroll, 50.0);
                let _ = scroll.Scroll(ScrollAmount_NoAmount, ScrollAmount_SmallDecrement);
            }
        };
        under.refused(&format!("{kind:?}: UI Automation"), client, percent);
        let wheel = move |_: &mut Win32TestDriver| {
            let mut r = windows::Win32::Foundation::RECT::default();
            // SAFETY: a plain query of a live window.
            unsafe { GetWindowRect(hwnd, &mut r) }.unwrap();
            let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            // By the window, and focused, or under the pointer, itself.
            for to in [root, hwnd] {
                let lparam = (y << 16 | x & 0xffff) as isize;
                send(to, WM_MOUSEWHEEL, 240 << 16, lparam);
            }
        };
        under.refused(&format!("{kind:?}: the wheel"), wheel, percent);
        if matches!(kind, WidgetKind::Scroll | WidgetKind::TextArea) {
            let page = move |_: &mut Win32TestDriver| {
                send(hwnd, WM_VSCROLL, 2, 0); // SB_PAGEUP
            };
            client(&mut under.driver);
            under.refused(&format!("{kind:?}: WM_VSCROLL"), page, percent);
        }
    }
}

/// The wheel over a dialog scrolls what is in the dialog, not what it is over.
#[test]
fn the_wheel_scrolls_in_the_dialog() {
    let _serial = serial();
    let rows = |n: u32| {
        let row = |c: Column, i| c.child(Text::new(format!("A row {i}")));
        (0..n).fold(Column::new(), row)
    };
    for kind in [WidgetKind::Table, WidgetKind::CellGrid, WidgetKind::Scroll] {
        let handle = CellGridHandle::new();
        let grid = handle.clone();
        let mut driver = start(window(move || {
            let shown = Cell::new(false);
            interval(10, move || {
                if !shown.replace(true) {
                    let content = move || Scroll::new(rows(60)).height(200.0).width(200.0).into();
                    std::mem::forget(show_modal_overlay(OverlayPlacement::Center, content));
                }
            })
            .detach();
            match kind {
                WidgetKind::Table => Table::new(|| (0..200u32).collect(), |i: &u32| *i)
                    .label("Rows")
                    .column(TableColumn::new("name", "Name", |i: &u32| {
                        TableCell::text(format!("Row {i}"))
                    }))
                    .into(),
                WidgetKind::Scroll => Scroll::new(rows(60)).into(),
                _ => {
                    let size = GridSize::Fixed {
                        columns: 40,
                        rows: 20,
                    };
                    CellGrid::new(&grid).size(size).into()
                }
            }
        }));
        let root = driver.window_hwnd(W).unwrap();
        super::driver_front::bring_to_front(root);
        super::tests_drawn_menus::until(&mut driver, "a dialog", |driver| {
            !driver
                .session()
                .shared
                .state
                .borrow()
                .content
                .modals
                .is_empty()
        });
        if kind == WidgetKind::CellGrid {
            let mut line = 0;
            handle.update(|f| super::cell_grid::tests::write_lines(f, &mut line, 300));
        }
        driver.run_for(Duration::from_millis(100));
        let shared = driver.session().shared.clone();
        let inner = {
            let st = shared.state.borrow();
            let scrolls = (st.content.widgets.iter()).filter(|(_, w)| w.kind == WidgetKind::Scroll);
            let mut inner = scrolls
                .map(|(id, _)| WidgetId(*id))
                .filter(|id| !super::widget_keys::behind_modal(&st, *id));
            inner.next().expect("the dialog's")
        };
        let hwnd = driver.hwnd(inner).unwrap();
        let mut r = windows::Win32::Foundation::RECT::default();
        // SAFETY: a plain query of a live window.
        unsafe { GetWindowRect(hwnd, &mut r) }.unwrap();
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let down = (-240i16 as u16 as usize) << 16;
        send(root, WM_MOUSEWHEEL, down, (y << 16 | x & 0xffff) as isize);
        let (offset, ..) = super::frames::snapshot_scroll(&shared, inner).unwrap();
        assert!(offset > 0, "over {kind:?}");
    }
}

/// A log view behind a dialog stays where the reader left it.
#[test]
fn a_log_view_behind_a_dialog_stays() {
    let _serial = serial();
    let handle = LogHandle::new();
    let log = handle.clone();
    let mut under = under(move || LogView::new(&log).height(200.0).into());
    let lines: String = (0..200).map(|i| format!("line {i}\n")).collect();
    handle.append(lines);
    under.driver.run_for(Duration::from_millis(300));
    let id = nth(&under.driver, WidgetKind::LogView, 0);
    let shared = under.driver.session().shared.clone();
    let hwnd = super::log_view::hwnd(&shared, id).unwrap();
    let line = windows::Win32::UI::Controls::EM_LINESCROLL;
    for (msg, how, by) in [
        (WM_VSCROLL, 2, 0),
        (WM_MOUSEWHEEL, 240 << 16, 0),
        (line, 0, -5),
    ] {
        let shared = shared.clone();
        let top =
            move |_: &mut Win32TestDriver| format!("{:?}", super::log_view::top_line(&shared, id));
        let scroll = move |_: &mut Win32TestDriver| {
            send(hwnd, msg, how, by);
        };
        under.refused(&format!("{msg:#x}"), scroll, top);
    }
    // What the backend scrolls itself it does.
    send(hwnd, WM_VSCROLL, 7, 0); // SB_BOTTOM
    under.driver.run_for(Duration::from_millis(50));
    assert_eq!(super::log_view::shows_end(&shared, id), Some(true));
    under.show();
    handle.append("more\n".repeat(20));
    under.driver.run_for(Duration::from_millis(300));
    assert_eq!(super::log_view::shows_end(&shared, id), Some(true));
}

/// A combo box that is disabled takes no choice from outside, with no dialog;
/// the app's it does.
#[test]
fn a_disabled_select_takes_no_message() {
    let _serial = serial();
    let (size, enabled) = (signal(0usize), signal(false));
    let mut under = under(move || {
        Select::new(["Small", "Medium", "Large"])
            .bind(size)
            .enabled(enabled)
            .into()
    });
    let combo = under.hwnd(WidgetKind::Select, 0);
    assert_eq!(send(combo, CB_SETCURSEL, 2, 0), CB_ERR as isize);
    assert_eq!(send(combo, CB_GETCURSEL, 0, 0), 0);
    under.driver.core().handle().setter(&size).set(1);
    under.driver.pump(SETTLE);
    assert_eq!(send(combo, CB_GETCURSEL, 0, 0), 1);
    under.driver.core().handle().setter(&enabled).set(true);
    under.driver.pump(SETTLE);
    assert_eq!(send(combo, CB_SETCURSEL, 2, 0), 2);
}

/// With the state borrowed it cannot be told what a dialog is over: then
/// nothing is reached, a scroll bar's thumb included.
#[test]
fn what_cannot_be_told_is_refused() {
    let _serial = serial();
    let mut under = under(|| {
        let rows = (0..40).fold(Column::new(), |c, i| c.child(Text::new(format!("Row {i}"))));
        Column::new()
            .child(TextInput::new())
            .child(Checkbox::new("Check"))
            .child(Select::new(["Small", "Medium"]))
            .child(Scroll::new(rows).height(120.0))
            .into()
    });
    let shared = under.driver.session().shared.clone();
    let scroll = nth(&under.driver, WidgetKind::Scroll, 0);
    let field = under.hwnd(WidgetKind::TextInput, 0);
    let check = under.hwnd(WidgetKind::Checkbox, 0);
    let combo = under.hwnd(WidgetKind::Select, 0);
    let all = || {
        let thumb = !super::overlay_scroll::covered(&shared, scroll);
        let change = super::set_aside::may_change(&shared, field);
        let text = !super::subclass::refuses_edit(&shared, field);
        [thumb, change, text]
    };
    assert_eq!(all(), [true; 3]);
    {
        let _held = shared.state.borrow_mut();
        assert_eq!(all(), [false; 3]);
        send(check, BM_SETCHECK, 1, 0);
        assert_eq!(send(check, BM_GETCHECK, 0, 0), 0);
        assert_eq!(send(combo, CB_SETCURSEL, 1, 0), CB_ERR as isize);
        assert_eq!(send(combo, CB_GETCURSEL, 0, 0), 0);
    }
    under.show();
    assert_eq!(all(), [false; 3]);
    under.close();
    assert_eq!(all(), [true; 3]);
}
