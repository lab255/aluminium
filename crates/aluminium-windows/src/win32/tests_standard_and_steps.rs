//! Native tests for phase 5b-5's standard menu bar opt-out
//! (`SetStandardMenuBar`: Ctrl-Q and Ctrl-W become the app's) and
//! `Slider::step` on the trackbar, through the keys, the wheel and a drag
//! the user has.

use std::cell::RefCell;
use std::rc::Rc;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, Key, Modifiers, Shortcut, WidgetId, WidgetKind, WindowId};

use super::driver::Win32TestDriver;
use super::tests::{nth, serial, start, SETTLE};

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, VK_END, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RIGHT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMenu, SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
};

#[test]
fn with_the_standard_bar_off_ctrl_q_and_ctrl_w_do_nothing_of_their_own() {
    let _serial = serial();
    let app = App::new()
        .standard_menu_bar(StandardMenuBar::None)
        .window(Window::new("One", || Text::new("one").into()).size(200.0, 100.0))
        .window(Window::new("Two", || Text::new("two").into()).size(200.0, 100.0));
    let mut driver = start(app);
    let hwnd = driver.window_hwnd(WindowId(2)).unwrap();
    // SAFETY: plain query.
    assert!(unsafe { GetMenu(hwnd) }.0.is_null(), "still no bar");
    driver
        .key_press(WindowId(2), Key::Character('w'), Modifiers::CONTROL)
        .unwrap();
    driver
        .key_press(WindowId(1), Key::Character('q'), Modifiers::CONTROL)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(driver.windows(), vec![WindowId(1), WindowId(2)]);
    assert!(!driver.is_stopped(), "Ctrl-Q is not the standard Quit");
    let events = driver.take_events();
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::WindowCloseRequested { .. } | Event::QuitRequested)),
        "nothing asked to close or quit: {events:?}"
    );
    // The system's own way to close stays.
    driver.request_window_close(WindowId(2)).unwrap();
    driver.pump(SETTLE);
    assert_eq!(driver.windows(), vec![WindowId(1)]);
}

#[test]
fn with_the_standard_bar_off_the_apps_own_ctrl_q_is_its_item() {
    let _serial = serial();
    let log: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let chosen = log.clone();
    let app = App::new()
        .standard_menu_bar(StandardMenuBar::None)
        .window(Window::new("One", || Text::new("one").into()).size(200.0, 100.0))
        .menu_bar(move || {
            let chosen = chosen.clone();
            MenuBar::new().menu(
                Menu::new("File").item(
                    MenuItem::new("Export", move || chosen.borrow_mut().push("export"))
                        .shortcut(Shortcut::new(Key::Character('q'), Modifiers::CONTROL)),
                ),
            )
        });
    let mut driver = start(app);
    driver
        .key_press(WindowId(1), Key::Character('q'), Modifiers::CONTROL)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["export"]);
    assert!(!driver.is_stopped());
}

/// A window with a slider from 0 to 100 in steps of 30, a button that sets
/// it to 45 (between two steps) and every value it reported.
struct Steps {
    driver: Win32TestDriver,
    slider: WidgetId,
    hwnd: HWND,
    reported: Rc<RefCell<Vec<f64>>>,
}

impl Steps {
    fn start() -> Self {
        let reported: Rc<RefCell<Vec<f64>>> = Rc::default();
        let log = reported.clone();
        let app = App::new().window(
            Window::new("Steps", move || {
                let level = signal(0.0);
                let log = log.clone();
                Column::new()
                    .padding(16.0)
                    .gap(8.0)
                    .child(
                        Slider::new(0.0, 100.0)
                            .step(30.0)
                            .value(move || level.get())
                            .on_change(move |v| {
                                log.borrow_mut().push(v);
                                level.set(v);
                            }),
                    )
                    .child(Button::new("Between").on_click(move || level.set(45.0)))
                    .into()
            })
            .size(320.0, 160.0),
        );
        let driver = start(app);
        let slider = nth(&driver, WidgetKind::Slider, 0);
        let hwnd = driver.hwnd(slider).unwrap();
        // SAFETY: a live control of this thread.
        unsafe {
            let _ = SetFocus(Some(hwnd));
        }
        Steps {
            driver,
            slider,
            hwnd,
            reported,
        }
    }

    fn value(&self) -> f64 {
        self.driver.snapshot(self.slider).unwrap().value.unwrap()
    }

    fn key(&mut self, vk: u16) -> f64 {
        self.driver.press_key(self.slider, vk);
        self.driver.pump(SETTLE);
        self.value()
    }

    fn reported(&self) -> Vec<f64> {
        std::mem::take(&mut *self.reported.borrow_mut())
    }

    fn rect(&self, message: u32) -> RECT {
        let mut rect = RECT::default();
        // SAFETY: a live trackbar; fills the RECT it is given.
        unsafe {
            SendMessageW(
                self.hwnd,
                message,
                None,
                Some(LPARAM(&mut rect as *mut RECT as isize)),
            );
        }
        rect
    }

    /// The client point of `value` for a thumb pressed at 0: the thumb's
    /// centre, moved along the channel less a thumb's width (the travel of
    /// its centre). Close enough to a value for a test that stays well
    /// inside a step.
    fn point(&self, value: f64) -> (i32, i32) {
        const TBM_GETTHUMBRECT: u32 = 0x0400 + 25;
        const TBM_GETCHANNELRECT: u32 = 0x0400 + 26;
        let thumb = self.rect(TBM_GETTHUMBRECT);
        let channel = self.rect(TBM_GETCHANNELRECT);
        let travel = (channel.right - channel.left - (thumb.right - thumb.left)) as f64;
        let x = (thumb.left + thumb.right) / 2 + (travel * value / 100.0) as i32;
        (x, (thumb.top + thumb.bottom) / 2)
    }

    fn mouse(&mut self, message: u32, (x, y): (i32, i32), buttons: usize) {
        let lparam = ((y as u16 as isize) << 16) | (x as u16 as isize);
        // SAFETY: a synchronous mouse message to a live trackbar.
        unsafe {
            SendMessageW(
                self.hwnd,
                message,
                Some(WPARAM(buttons)),
                Some(LPARAM(lparam)),
            );
        }
    }
}

#[test]
fn a_stepped_slider_takes_keys_one_step_at_a_time() {
    let _serial = serial();
    let mut s = Steps::start();
    assert_eq!(s.key(VK_RIGHT.0), 30.0);
    assert_eq!(s.key(VK_RIGHT.0), 60.0);
    assert_eq!(s.key(VK_RIGHT.0), 90.0);
    assert_eq!(s.key(VK_RIGHT.0), 100.0, "the last step is shorter");
    assert_eq!(s.key(VK_RIGHT.0), 100.0, "and the end stays");
    assert_eq!(s.key(VK_LEFT.0), 90.0);
    assert_eq!(s.key(VK_PRIOR.0), 60.0, "Page Up is one step down");
    assert_eq!(s.key(VK_NEXT.0), 90.0, "Page Down one step up");
    assert_eq!(s.key(VK_HOME.0), 0.0);
    assert_eq!(s.key(VK_END.0), 100.0);
    assert_eq!(
        s.reported(),
        [30.0, 60.0, 90.0, 100.0, 90.0, 60.0, 90.0, 0.0, 100.0],
        "one report per change, none for a key at the end"
    );
}

#[test]
fn a_stepped_slider_set_between_steps_shows_it_and_moves_to_the_next() {
    let _serial = serial();
    let mut s = Steps::start();
    let button = nth(&s.driver, WidgetKind::Button, 0);
    s.driver.perform(button, NativeAction::Click);
    s.driver.pump(SETTLE);
    assert_eq!(s.value(), 45.0, "an applied value is shown as it is");
    s.reported();
    // SAFETY: a live control of this thread.
    unsafe {
        let _ = SetFocus(Some(s.hwnd));
    }
    assert_eq!(s.key(VK_RIGHT.0), 60.0);
    s.driver.perform(button, NativeAction::Click);
    s.driver.pump(SETTLE);
    // SAFETY: as above.
    unsafe {
        let _ = SetFocus(Some(s.hwnd));
    }
    assert_eq!(s.key(VK_LEFT.0), 30.0);
    assert_eq!(s.reported(), [60.0, 30.0]);
}

#[test]
fn a_stepped_slider_takes_the_wheel_one_step_a_notch() {
    let _serial = serial();
    let mut s = Steps::start();
    s.key(VK_RIGHT.0);
    assert_eq!(s.key(VK_RIGHT.0), 60.0);
    s.reported();
    let (x, y) = s.point(0.0);
    let mut screen = windows::Win32::Foundation::POINT { x, y };
    // SAFETY: coordinate conversion for a live window.
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(s.hwnd, &mut screen);
    }
    let at = ((screen.y as u16 as isize) << 16) | (screen.x as u16 as isize);
    let mut seen = Vec::new();
    for notch in [-120i16, 120, 120] {
        // SAFETY: a synchronous wheel message to a live trackbar.
        unsafe {
            SendMessageW(
                s.hwnd,
                WM_MOUSEWHEEL,
                Some(WPARAM((notch as u16 as usize) << 16)),
                Some(LPARAM(at)),
            );
        }
        s.driver.pump(SETTLE);
        seen.push(s.value());
    }
    // A notch is one step, whichever way the trackbar takes it (its own
    // line size is a tenth of a unit): 60, then 30 or 90, back, and on.
    assert!(
        seen == [30.0, 60.0, 90.0] || seen == [90.0, 60.0, 30.0],
        "one step a notch: {seen:?}"
    );
    assert_eq!(s.reported(), seen);
}

#[test]
fn a_stepped_slider_drag_goes_to_the_nearest_step() {
    let _serial = serial();
    let mut s = Steps::start();
    const MK_LBUTTON: usize = 1;
    // On the thumb, at 0.
    let start = s.point(0.0);
    s.mouse(WM_LBUTTONDOWN, start, MK_LBUTTON);
    s.driver.pump(SETTLE);
    for (to, expected) in [(8.0, 0.0), (25.0, 30.0), (36.0, 30.0), (55.0, 60.0)] {
        s.mouse(WM_MOUSEMOVE, s.point(to), MK_LBUTTON);
        s.driver.pump(SETTLE);
        assert_eq!(s.value(), expected, "dragged to {to}");
    }
    s.mouse(WM_LBUTTONUP, s.point(55.0), 0);
    s.driver.pump(SETTLE);
    assert_eq!(s.value(), 60.0);
    assert_eq!(s.reported(), [30.0, 60.0], "one report per step reached");
}
