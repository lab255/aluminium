//! What assistive technology or another program sets in a control reaches the
//! app, as one change (`outside.rs`).

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, Mutation, Prop, WidgetId, WidgetKind};

use super::driver::Win32TestDriver;
use super::tests::{native, nth, serial, start, window};
use super::tests_command_bar::{search_id, W};
use super::tests_composition::with_input_method;
use super::tests_refused_changes::{changes, element, pattern, send, send_text};
use super::tests_set_aside::{covered, covered_app, Order};
use super::text::get_window_text;

use windows::core::BSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Controls::{EM_REPLACESEL, EM_SETSEL, EM_UNDO, TBM_SETPOS};
use windows::Win32::UI::WindowsAndMessaging::{
    GetParent, BM_CLICK, BM_GETCHECK, BM_SETCHECK, CBN_SELCHANGE, CB_GETCURSEL, CB_SELECTSTRING,
    CB_SETCURSEL, WM_COMMAND, WM_HSCROLL, WM_SETTEXT,
};

const KINDS: [WidgetKind; 3] = [
    WidgetKind::TextInput,
    WidgetKind::SecureInput,
    WidgetKind::TextArea,
];

/// UI Automation's `SetValue`, as dictation and voice access write.
fn speak(hwnd: HWND, text: &str) {
    let value: IUIAutomationValuePattern = pattern(&element(hwnd, None), UIA_ValuePatternId);
    // SAFETY: a plain call on a live object.
    unsafe { value.SetValue(&BSTR::from(text)) }.expect("SetValue");
}

/// The texts `driver`'s app has heard of since, in any field.
fn texts(driver: &mut Win32TestDriver) -> Vec<String> {
    let all = changes(driver).into_iter().map(|e| match e {
        Event::TextChanged { text, .. } | Event::ToolbarSearchChanged { text, .. } => text,
        Event::TextEdited(edit) => format!("{} ({})", edit.text, edit.composing),
        other => format!("{other:?}"),
    });
    all.collect()
}

/// A text is one edit, which can be undone; the app's own is none.
#[test]
fn a_text_from_outside_is_an_edit() {
    let _serial = serial();
    for kind in KINDS {
        let mut on = covered(kind);
        let hwnd = on.hwnd();
        changes(&mut on.driver);
        // Windows keeps no password to go back to.
        let undone = match kind {
            WidgetKind::SecureInput => "",
            _ => "a kept text",
        };
        // What the app hears of undoing the same change made by hand: from a
        // field with several lines first of none, then of the old text.
        send(hwnd, EM_SETSEL, 0, -1);
        send_text(hwnd, EM_REPLACESEL, 1, "typed");
        assert_eq!(texts(&mut on.driver).last().unwrap(), "typed", "{kind:?}");
        send(hwnd, EM_UNDO, 0, 0);
        let by_hand = texts(&mut on.driver);
        assert_eq!(by_hand.last().unwrap(), undone, "{kind:?}: by hand");
        on.order(Order::Write("a kept text"));
        changes(&mut on.driver);
        for by_message in [false, true] {
            let what = format!("{kind:?}, by a message: {by_message}");
            match by_message {
                true => assert_eq!(send_text(hwnd, WM_SETTEXT, 0, "spoken"), 1, "{what}"),
                false => speak(hwnd, "spoken"),
            }
            assert_eq!(texts(&mut on.driver), ["spoken"], "{what}");
            assert_eq!(on.value.get_untracked(), "spoken", "{what}");
            assert_eq!(on.text(), "spoken", "{what}");
            send(hwnd, EM_UNDO, 0, 0);
            assert_eq!(texts(&mut on.driver), by_hand, "{what}: undone");
            assert_eq!(on.value.get_untracked(), undone, "{what}");
        }
        // The same text is no edit, an empty one is.
        on.order(Order::Write("a kept text"));
        changes(&mut on.driver);
        send_text(hwnd, WM_SETTEXT, 0, "a kept text");
        assert!(texts(&mut on.driver).is_empty(), "{kind:?}: the same");
        send_text(hwnd, WM_SETTEXT, 0, "");
        assert_eq!(texts(&mut on.driver), [""], "{kind:?}: none");
        on.order(Order::Write("from the app"));
        assert_eq!(on.text(), "from the app", "{kind:?}");
        assert!(texts(&mut on.driver).is_empty(), "{kind:?}: the app's own");
    }
}

/// A text area's lines, whatever ends them, and a text longer than what an
/// `EDIT` lets the user type.
#[test]
fn a_text_from_outside_is_whole() {
    let _serial = serial();
    let mut on = covered(WidgetKind::TextArea);
    let hwnd = on.hwnd();
    changes(&mut on.driver);
    for text in ["one\ntwo", "one\r\nthree"] {
        send_text(hwnd, WM_SETTEXT, 0, text);
        let plain = text.replace("\r\n", "\n");
        // An `EDIT` breaks a line only at both.
        assert_eq!(on.text(), plain.replace('\n', "\r\n"));
        assert_eq!(texts(&mut on.driver), [plain]);
    }
    let long = "word ".repeat(20_000);
    send_text(hwnd, WM_SETTEXT, 0, &long);
    changes(&mut on.driver);
    assert!(on.value.get_untracked() == long, "{}", on.text().len());
}

/// An open composition is over with a text from outside, which is the whole
/// text, also when the app's write waits for the end.
#[test]
fn a_text_from_outside_ends_a_composition() {
    let _serial = serial();
    for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
        for app_writes in [false, true] {
            let what = format!("{kind:?}, the app writes: {app_writes}");
            let (app, finish) = covered_app(kind);
            let Some((service, driver)) = with_input_method(native(app)) else {
                return;
            };
            let mut on = finish(driver);
            on.select(11, 11);
            service.begin("か").expect("compose");
            on.composes();
            if app_writes {
                on.order(Order::Write("from the app"));
            }
            changes(&mut on.driver);
            send_text(on.hwnd(), WM_SETTEXT, 0, "spoken");
            assert_eq!(texts(&mut on.driver), ["spoken (false)"], "{what}");
            assert!(service.ended(), "{what}: it goes on");
            assert_eq!(on.text(), "spoken", "{what}");
            assert_eq!(on.value.get_untracked(), "spoken", "{what}");
            // The app's texts need not wait any more.
            on.order(Order::Write("from the app after"));
            assert_eq!(on.text(), "from the app after", "{what}");
            assert!(on.driver.take_error().is_none(), "{what}");
        }
    }
}

/// A number is committed at once, focused or not; what is none goes back.
#[test]
fn a_number_from_outside_is_committed() {
    let _serial = serial();
    let value = signal(1.0);
    let mut driver = start(window(move || {
        let field = NumberInput::new(0.0, 10.0).bind(value);
        Column::new().child(TextInput::new()).child(field).into()
    }));
    let field = nth(&driver, WidgetKind::NumberInput, 0);
    let hwnd = driver.hwnd(field).unwrap();
    changes(&mut driver);
    for focused in [false, true] {
        if focused {
            driver.perform(field, NativeAction::Focus);
            changes(&mut driver);
        }
        speak(hwnd, "7");
        let told = changes(&mut driver);
        assert_eq!(told.len(), 1, "focused {focused}: {told:?}");
        assert_eq!(value.get_untracked(), 7.0, "focused {focused}");
        send_text(hwnd, WM_SETTEXT, 0, "seven");
        let told = changes(&mut driver);
        assert!(told.is_empty(), "focused {focused}: {told:?}");
        assert_eq!(get_window_text(hwnd), "7", "focused {focused}");
        send_text(hwnd, WM_SETTEXT, 0, "3");
        assert_eq!(changes(&mut driver).len(), 1, "focused {focused}");
        assert_eq!(value.get_untracked(), 3.0, "focused {focused}");
    }
}

/// The command bar's search field, composing or not.
#[test]
fn a_search_from_outside_is_an_edit() {
    let _serial = serial();
    let (app, finish) = covered_app(WidgetKind::TextInput);
    let composes = with_input_method(native(app));
    let (service, mut on) = match composes {
        Some((service, driver)) => (Some(service), finish(driver)),
        None => (None, covered(WidgetKind::TextInput)),
    };
    let search = search_id(&on.driver);
    let edit = {
        let st = on.driver.session().shared.state.borrow();
        let bar = st.shell.windows[&W.0].bar.as_ref().unwrap();
        bar.field(search).unwrap().edit
    };
    changes(&mut on.driver);
    speak(edit, "spoken");
    assert_eq!(texts(&mut on.driver), ["spoken"]);
    send(edit, EM_UNDO, 0, 0);
    assert_eq!(texts(&mut on.driver), [""]);
    let Some(service) = service else { return };
    // SAFETY: a focus change on a live window of this thread.
    let _ = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(edit)) };
    changes(&mut on.driver);
    service.begin("か").expect("compose");
    let composing =
        |d: &Win32TestDriver| super::command_bar::composing_field(&d.session().shared, edit);
    super::tests_drawn_menus::until(&mut on.driver, "a composition", composing);
    changes(&mut on.driver);
    send_text(edit, WM_SETTEXT, 0, "spoken");
    assert_eq!(texts(&mut on.driver), ["spoken"], "composing");
    assert!(service.ended());
    assert_eq!(get_window_text(edit), "spoken");
}

/// The notification a control sends its parent.
fn notify(hwnd: HWND, msg: u32, wparam: usize) {
    // SAFETY: a plain query of a live window.
    let parent = unsafe { GetParent(hwnd) }.unwrap();
    send(parent, msg, wparam, hwnd.0 as isize);
}

/// A state set by a message that tells nobody: the app hears of it once, also
/// when the client then sends the notification itself; the app's own and one
/// that changes nothing are not told; a disabled control keeps its state,
/// unless the app changes it.
#[test]
fn a_state_from_outside_is_told_once() {
    let _serial = serial();
    let (on, off) = (signal(false), signal(false));
    let (size, side, volume) = (signal(0usize), signal(0usize), signal(2.0));
    let steps = signal(2.0);
    let mut driver = start(window(move || {
        Column::new()
            .child(Checkbox::new("Check").bind(on))
            .child(Switch::new().bind(off))
            .child(Select::new(["Small", "Medium", "Large"]).bind(size))
            .child(RadioGroup::new(["Left", "Right"]).bind(side))
            .child(Slider::new(0.0, 10.0).bind(volume))
            .child(Slider::new(0.0, 10.0).step(1.0).bind(steps))
            .into()
    }));
    let id = |d: &Win32TestDriver, kind, n| nth(d, kind, n);
    let hwnd = |d: &Win32TestDriver, kind, n| d.hwnd(nth(d, kind, n)).unwrap();
    changes(&mut driver);
    let once = |d: &mut Win32TestDriver, what: &str| {
        let told = changes(d);
        assert_eq!(told.len(), 1, "{what}: {told:?}");
    };
    let never = |d: &mut Win32TestDriver, what: &str| {
        let told = changes(d);
        assert!(told.is_empty(), "{what}: {told:?}");
    };
    for (kind, value) in [(WidgetKind::Checkbox, on), (WidgetKind::Switch, off)] {
        let what = format!("{kind:?}");
        let check = hwnd(&driver, kind, 0);
        send(check, BM_SETCHECK, 2, 0);
        never(&mut driver, &format!("{what}: neither on nor off"));
        assert_eq!(send(check, BM_GETCHECK, 0, 0), 0, "{what}: a third state");
        send(check, BM_SETCHECK, 1, 0);
        once(&mut driver, &what);
        assert!(value.get_untracked(), "{what}");
        send(check, BM_SETCHECK, 1, 0);
        never(&mut driver, &format!("{what}: no change"));
        assert_eq!(send(check, BM_GETCHECK, 0, 0), 1, "{what}");
        // The user's own press sets it by the same message.
        super::driver_front::bring_to_front(driver.window_hwnd(W).unwrap());
        send(check, BM_CLICK, 0, 0);
        once(&mut driver, &format!("{what}: pressed"));
        assert!(!value.get_untracked(), "{what}: pressed");
        driver.core().handle().setter(&value).set(true);
        never(&mut driver, &format!("{what}: the app's"));
        assert_eq!(send(check, BM_GETCHECK, 0, 0), 1, "{what}: the app's");
        let widget = id(&driver, kind, 0);
        enable(&mut driver, widget, false);
        send(check, BM_SETCHECK, 0, 0);
        never(&mut driver, &format!("{what}: disabled"));
        assert_eq!(send(check, BM_GETCHECK, 0, 0), 1, "{what}: disabled");
        driver.core().handle().setter(&value).set(false);
        never(&mut driver, &format!("{what}: disabled, the app's"));
        let state = send(check, BM_GETCHECK, 0, 0);
        assert_eq!(state, 0, "{what}: disabled, the app's");
    }
    let combo = hwnd(&driver, WidgetKind::Select, 0);
    send(combo, CB_SETCURSEL, 2, 0);
    once(&mut driver, "a choice");
    assert_eq!(size.get_untracked(), 2);
    send(combo, CB_SETCURSEL, 1, 0);
    notify(combo, WM_COMMAND, (CBN_SELCHANGE as usize) << 16);
    once(&mut driver, "a choice, told of");
    assert_eq!(size.get_untracked(), 1);
    send_text(combo, CB_SELECTSTRING, usize::MAX, "Small");
    once(&mut driver, "a choice by its name");
    assert_eq!(size.get_untracked(), 0);
    driver.core().handle().setter(&size).set(2);
    never(&mut driver, "a choice: the app's");
    assert_eq!(send(combo, CB_GETCURSEL, 0, 0), 2);

    let group = id(&driver, WidgetKind::RadioGroup, 0);
    let rows = {
        let st = driver.session().shared.state.borrow();
        st.content.widgets[&group.0]
            .radio
            .as_ref()
            .unwrap()
            .buttons
            .clone()
    };
    let checked = || [0, 1].map(|i| send(rows[i], BM_GETCHECK, 0, 0));
    send(rows[1], BM_SETCHECK, 1, 0);
    once(&mut driver, "a radio button");
    assert_eq!((side.get_untracked(), checked()), (1, [0, 1]));
    send(rows[1], BM_SETCHECK, 0, 0);
    never(&mut driver, "one is always checked");
    assert_eq!(checked(), [0, 1]);

    const POSITION: usize = 4;
    for (n, value) in [(0, volume), (1, steps)] {
        let slider = hwnd(&driver, WidgetKind::Slider, n);
        let tick = (super::SLIDER_TICKS * 0.7) as isize;
        send(slider, TBM_SETPOS, 1, tick);
        once(&mut driver, "a slider");
        assert!((value.get_untracked() - 7.0).abs() < 0.01, "slider {n}");
        send(slider, TBM_SETPOS, 1, 0);
        notify(slider, WM_HSCROLL, POSITION);
        once(&mut driver, "a slider, told of");
        assert_eq!(value.get_untracked(), 0.0, "slider {n}");
        driver.core().handle().setter(&value).set(5.0);
        never(&mut driver, "a slider: the app's");
        let widget = id(&driver, WidgetKind::Slider, n);
        enable(&mut driver, widget, false);
        send(slider, TBM_SETPOS, 1, 0);
        never(&mut driver, "a slider: disabled");
        let at = send(slider, super::TBM_GETPOS, 0, 0);
        assert_eq!(at, (super::SLIDER_TICKS / 2.0) as isize, "slider {n}");
        driver.core().handle().setter(&value).set(2.0);
        never(&mut driver, "a slider: disabled, the app's");
        let at = send(slider, super::TBM_GETPOS, 0, 0);
        let there = (super::SLIDER_TICKS * 0.2) as isize;
        assert_eq!(at, there, "slider {n}: disabled, the app's");
    }
    assert!(driver.take_error().is_none());
}

fn enable(driver: &mut Win32TestDriver, id: WidgetId, on: bool) {
    let prop = Prop::Enabled(on);
    driver
        .apply_mutations(vec![Mutation::SetProp { id, prop }])
        .unwrap();
}
