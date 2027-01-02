//! An app gives a field its focus back once a button was clicked (a toolbar with
//! Bold in it): the field has its selection still, and the next letter goes there.

use std::cell::RefCell;
use std::rc::Rc;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{WidgetId, WidgetKind};

use super::driver_front::bring_to_front;
use super::tests::{nth, screen_rect, serial, start, SETTLE};
use super::tests_buttons::click;
use super::tests_command_bar::W;
use super::text::get_window_text;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::{EM_GETSEL, EM_SETSEL};
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

const TEXT: &str = "a kept text";

fn send(hwnd: HWND, msg: u32, from: usize, to: isize) -> usize {
    // SAFETY: a message to a live window of this thread.
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(from)), Some(LPARAM(to))) }.0 as usize
}

fn given_back(kind: WidgetKind, style: ControlStyle, (from, to): (usize, usize)) {
    let what = format!("{kind:?}, {style:?}, {from}..{to}");
    let heard: Rc<RefCell<Vec<bool>>> = Rc::default();
    let hears = heard.clone();
    let app = App::new().window(
        Window::new("Given back", move || {
            let (hears, handle) = (hears.clone(), FocusHandle::new());
            let focus = move |has| hears.borrow_mut().push(has);
            let text = signal(TEXT.to_string());
            let field: View = match kind {
                WidgetKind::TextInput => TextInput::new()
                    .bind(text)
                    .focus_handle(&handle)
                    .on_focus(focus)
                    .into(),
                WidgetKind::SecureInput => SecureInput::new()
                    .bind(text)
                    .focus_handle(&handle)
                    .on_focus(focus)
                    .into(),
                _ => TextArea::new()
                    .bind(text)
                    .focus_handle(&handle)
                    .on_focus(focus)
                    .into(),
            };
            let bold = Button::new("Bold").on_click(move || handle.focus());
            let column = Column::new().gap(8.0).child(field).child(bold);
            ThemeScope::control_style(style, column).into()
        })
        .size(360.0, 240.0),
    );
    let mut driver = start(app);
    let field = nth(&driver, kind, 0);
    let editor = driver.hwnd(field).unwrap();
    // The lowest: a drawn field is in a surface too, its frame.
    let pressed = |id: &WidgetId| {
        let kind = driver.snapshot(*id).map(|seen| seen.kind);
        matches!(kind, Some(WidgetKind::Surface | WidgetKind::Button))
    };
    let all = driver.widgets().into_iter().filter(pressed);
    let button = all.max_by_key(|id| screen_rect(driver.hwnd(*id).unwrap()).top);
    let button = button.expect("the button");
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    send(editor, EM_SETSEL, from, to as isize);
    heard.borrow_mut().clear();
    let at = screen_rect(driver.hwnd(button).unwrap());
    click(&mut driver, at);
    // It went to the button, and came back.
    assert_eq!(*heard.borrow(), [false, true], "{what}");
    assert_eq!(driver.focused(), Some(field), "{what}");
    let both = send(editor, EM_GETSEL, 0, 0);
    assert_eq!((both & 0xffff, both >> 16), (from, to), "{what}");
    bring_to_front(driver.window_hwnd(W).unwrap());
    driver.type_text("y").expect("type");
    driver.pump(SETTLE);
    let wanted = format!("{}y{}", &TEXT[..from], &TEXT[to..]);
    assert_eq!(get_window_text(editor), wanted, "{what}");
}

#[test]
fn a_field_that_is_given_the_focus_back_keeps_its_selection() {
    let _serial = serial();
    let kinds = [
        WidgetKind::TextInput,
        WidgetKind::SecureInput,
        WidgetKind::TextArea,
    ];
    for kind in kinds {
        for style in [ControlStyle::Themed, ControlStyle::Native] {
            for part in [(2, 6), (4, 4)] {
                given_back(kind, style, part);
            }
        }
    }
}
