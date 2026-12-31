//! A page and the keyboard: it loses it to a dialog (`set_aside.rs`), and
//! takes it only while its web view has the focus.
//!
//! In a file of their own, so that they run late: once a web view has run in
//! the process, UI Automation reads the drawn controls there no more.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{WidgetKind, WindowId};
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};

use super::driver::Win32TestDriver;
use super::driver_front::bring_to_front;
use super::tests::{native, nth, serial, start};
use super::tests_web_view::{file_url, pages, runtime, WAIT};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};

/// Windows' focus.
fn focus() -> HWND {
    // SAFETY: a plain query.
    unsafe { GetFocus() }
}

/// The page has the keyboard in a window of the browser's. It loses it to the
/// dialog, and has it again after, in the field where it was.
#[test]
fn a_page_loses_the_keyboard_and_has_it_again() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let dir = pages();
    let url = file_url(&dir, "a.html");
    let orders: Rc<Cell<Option<bool>>> = Rc::default();
    let told = orders.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Web", move || {
                let told = told.clone();
                let shown: RefCell<Option<OverlayHandle>> = RefCell::default();
                interval(10, move || match told.take() {
                    Some(true) => {
                        let notice = || Text::new("Notice").into();
                        let notice = show_modal_overlay(OverlayPlacement::Center, notice);
                        shown.replace(Some(notice));
                    }
                    Some(false) => shown.take().expect("a dialog").close(),
                    None => {}
                })
                .detach();
                let url = url.clone();
                Column::new()
                    .child(WebView::new(move || url.clone()))
                    .into()
            })
            .size(480.0, 360.0),
        ),
    );
    let page = nth(&driver, WidgetKind::WebView, 0);
    driver.wait_for_web_page(page, WAIT).expect("the page");
    let root = driver.window_hwnd(WindowId(1)).unwrap();
    bring_to_front(root);
    let value = |driver: &mut Win32TestDriver| {
        let script = "document.getElementById('field').value";
        driver.evaluate_js(page, script, WAIT).unwrap()
    };
    let typed = |driver: &mut Win32TestDriver, text: &str, expected: &str| {
        bring_to_front(root);
        driver.type_text(text).unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while value(driver) != expected && Instant::now() < end {
            driver.run_for(Duration::from_millis(20));
        }
        assert_eq!(value(driver), expected);
    };
    driver.perform(page, NativeAction::Focus);
    let script = "document.getElementById('field').focus(), window.times = 0, \
                  window.addEventListener('focus', () => window.times += 1), 'ok'";
    driver.evaluate_js(page, script, WAIT).unwrap();
    typed(&mut driver, "a", "\"a\"");
    assert_eq!(driver.focused(), Some(page));
    orders.set(Some(true));
    super::tests_drawn_menus::until(&mut driver, "the page is set aside", |_| focus() == root);
    // UI Automation focuses the host: the page is not given it.
    let times = |driver: &mut Win32TestDriver| driver.evaluate_js(page, "window.times", WAIT);
    let before = times(&mut driver);
    driver.perform(page, NativeAction::Focus);
    driver.run_for(Duration::from_millis(300));
    assert_eq!(focus(), root);
    assert_eq!(driver.focused(), Some(page));
    assert_eq!(times(&mut driver), before, "the page had it for a moment");
    driver.type_text("b").unwrap();
    driver.run_for(Duration::from_millis(300));
    assert_eq!(value(&mut driver), "\"a\"", "behind the dialog");
    orders.set(Some(false));
    super::tests_drawn_menus::until(&mut driver, "the page has it", |_| focus() != root);
    typed(&mut driver, "c", "\"ac\"");
}

/// The focus leaves a web view whose browser still starts: the page does not
/// take it back as it comes up.
#[test]
fn a_page_that_comes_up_late_takes_no_focus() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let dir = pages();
    let url = file_url(&dir, "a.html");
    let app = App::new().window(
        Window::new("Web", move || {
            let url = url.clone();
            let web = WebView::new(move || url.clone());
            Column::new().child(TextInput::new()).child(web).into()
        })
        .size(480.0, 360.0),
    );
    let mut driver = Win32TestDriver::new(native(app)).expect("start");
    let page = nth(&driver, WidgetKind::WebView, 0);
    let field = nth(&driver, WidgetKind::TextInput, 0);
    bring_to_front(driver.window_hwnd(WindowId(1)).unwrap());
    let started = super::web_view::webview(&driver.session().shared, page).is_some();
    assert!(!started, "nothing to test: the browser is there already");
    for id in [page, field] {
        let hwnd = driver.hwnd(id).unwrap();
        // SAFETY: a focus change on a live window of this thread.
        let _ = unsafe { SetFocus(Some(hwnd)) };
        assert_eq!(focus(), hwnd);
    }
    driver.wait_for_web_page(page, WAIT).expect("the page");
    driver.run_for(Duration::from_millis(300));
    assert_eq!(driver.focused(), Some(field));
}
