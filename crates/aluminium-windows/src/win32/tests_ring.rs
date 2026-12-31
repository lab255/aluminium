//! The window of a focus ring round a checkbox, a switch or a radio button
//! (`ring_window.rs`): where it is, and that it is there only while the ring
//! shows.

use std::cell::Cell;
use std::rc::Rc;

use aluminium_core::components::shell::Dialog;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{AccessibilityRole, Appearance, WidgetId, WidgetKind, WindowId};
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateRectRgn, DeleteObject, GetWindowRgn, PtInRegion,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS, GR_USEROBJECTS,
};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, GetClientRect, IsWindowVisible, WindowFromPoint,
};

use super::driver::Win32TestDriver;
use super::palette::high_contrast;
use super::tests::{screen_rect, serial, SETTLE};
use super::tests_buttons::{on_screen, Shot};
use super::tests_primitives::focus_cues;

const W: WindowId = WindowId(1);

/// `view` in a window, light, in the app's own theme.
fn shown(view: impl Fn() -> View + Clone + 'static) -> Win32TestDriver {
    let app = App::new().window(Window::new("Ring", view).size(360.0, 260.0));
    let mut driver = Win32TestDriver::new(app).unwrap();
    driver.set_system_appearance(Some(Appearance::Light));
    driver.pump(SETTLE);
    driver
}

fn with_role(driver: &Win32TestDriver, role: AccessibilityRole) -> Vec<WidgetId> {
    let st = driver.session().shared.state.borrow();
    let ids = driver.widgets().into_iter();
    let mut found: Vec<WidgetId> = ids
        .filter(|id| st.content.widgets[&id.0].a11y.role == Some(role))
        .collect();
    found.sort_by_key(|id| screen_rect(st.content.widgets[&id.0].hwnd).top);
    found
}

/// Focus the first control with `role`, as the keyboard does.
fn focus(driver: &mut Win32TestDriver, role: AccessibilityRole) -> WidgetId {
    let id = with_role(driver, role)[0];
    driver.perform(id, NativeAction::Focus);
    focus_cues(driver, true);
    driver.pump(SETTLE);
    id
}

/// The rings' windows in window 1, shown or not.
fn rings(driver: &Win32TestDriver) -> Vec<HWND> {
    rings_in(driver, W)
}

fn rings_in(driver: &Win32TestDriver, window: WindowId) -> Vec<HWND> {
    unsafe extern "system" fn each(hwnd: HWND, found: LPARAM) -> BOOL {
        let mut name = [0u16; 64];
        // SAFETY: the buffer is valid for writes; `found` is the vector below,
        // which outlives the enumeration.
        unsafe {
            let n = GetClassNameW(hwnd, &mut name).max(0) as usize;
            if String::from_utf16_lossy(&name[..n]) == "AluminiumFocusRing" {
                (*(found.0 as *mut Vec<HWND>)).push(hwnd);
            }
        }
        true.into()
    }
    let mut found: Vec<HWND> = Vec::new();
    let window = driver.window_hwnd(window).unwrap();
    // SAFETY: as above.
    unsafe {
        let to = LPARAM(&mut found as *mut Vec<HWND> as isize);
        let _ = EnumChildWindows(Some(window), Some(each), to);
    }
    found
}

/// What is asked of a control with the ring.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Change {
    Remove,
    Disable,
    RemoveWhatItIsIn,
    HideWhatItIsIn,
    HideCues,
    Blur,
    Popover,
    Dialog,
}

#[test]
fn the_ring_goes_with_its_control_and_its_focus() {
    let _serial = serial();
    let roles = [
        AccessibilityRole::Checkbox,
        AccessibilityRole::Switch,
        AccessibilityRole::RadioGroup,
    ];
    for role in roles {
        for change in [
            Change::Remove,
            Change::Disable,
            Change::RemoveWhatItIsIn,
            Change::HideWhatItIsIn,
            Change::HideCues,
            Change::Blur,
            Change::Popover,
            Change::Dialog,
        ] {
            let at = format!("{role:?}, {change:?}");
            let (there, on, around) = (signal(true), signal(true), signal(true));
            let (hidden, over) = (signal(false), signal(None::<Change>));
            let mut driver = shown(move || {
                let control = move || -> View {
                    match role {
                        AccessibilityRole::Checkbox => Checkbox::new("Task").enabled(on).into(),
                        AccessibilityRole::Switch => Switch::new().enabled(on).into(),
                        _ => RadioGroup::new(["Small", "Large"]).enabled(on).into(),
                    }
                };
                let control = move || match there.get() {
                    true => control(),
                    false => Text::new("Gone").into(),
                };
                let around = move || match around.get() {
                    true => Scroll::new(Column::new().padding(12.0).child(Dyn::new(control)))
                        .height(120.0)
                        .into(),
                    false => Text::new("All gone").into(),
                };
                let over = move || -> View {
                    match over.get() {
                        Some(Change::Popover) => {
                            drop(Popover::new(|| TextInput::new().into()).show())
                        }
                        Some(_) => drop(Dialog::new("Sure?", || Text::new("Yes")).show()),
                        None => {}
                    }
                    Text::new("Under it").into()
                };
                Column::new()
                    .padding(12.0)
                    .child(Surface::new().hidden(hidden).child(Dyn::new(around)))
                    .child(Dyn::new(over))
                    .into()
            });
            assert_eq!(rings(&driver).len(), 0, "{at}: before");
            let id = focus(&mut driver, role);
            let ring = rings(&driver);
            assert_eq!(ring.len(), 1, "{at}: focused");
            // SAFETY: a plain query on a live window.
            assert!(unsafe { IsWindowVisible(ring[0]) }.as_bool(), "{at}");
            let ui = driver.core().handle();
            match change {
                Change::Remove => ui.setter(&there).set(false),
                Change::Disable => ui.setter(&on).set(false),
                Change::RemoveWhatItIsIn => ui.setter(&around).set(false),
                Change::HideWhatItIsIn => ui.setter(&hidden).set(true),
                Change::HideCues => focus_cues(&mut driver, false),
                // As when another app's window is activated.
                // SAFETY: a plain call on the window's own thread.
                Change::Blur => drop(unsafe { SetFocus(None) }),
                Change::Popover | Change::Dialog => ui.setter(&over).set(Some(change)),
            }
            driver.pump(SETTLE);
            let there = driver.widgets().contains(&id);
            let gone = matches!(change, Change::Remove | Change::RemoveWhatItIsIn);
            assert_eq!(there, !gone, "{at}: the control");
            assert_eq!(rings(&driver).len(), 0, "{at}: after");
            assert!(driver.take_error().is_none(), "{at}");
        }
    }
}

#[test]
fn moving_the_focus_leaves_no_ring_behind() {
    let _serial = serial();
    let mut driver = shown(|| {
        let boxes = (0..4).map(|i| Checkbox::new(format!("Task {i}")).into());
        Column::new()
            .padding(12.0)
            .gap(8.0)
            .children(boxes.collect::<Vec<View>>())
            .into()
    });
    let boxes = with_role(&driver, AccessibilityRole::Checkbox);
    let used = || {
        // SAFETY: plain queries.
        [GR_GDIOBJECTS, GR_USEROBJECTS]
            .map(|kind| i64::from(unsafe { GetGuiResources(GetCurrentProcess(), kind) }))
    };
    let mut round = |times: usize| {
        for n in 0..times {
            driver.perform(boxes[n % 4], NativeAction::Focus);
            focus_cues(&mut driver, n % 5 != 0);
            driver.pump(std::time::Duration::ZERO);
            assert_eq!(rings(&driver).len(), usize::from(n % 5 != 0), "step {n}");
        }
        focus_cues(&mut driver, true);
        driver.pump(SETTLE);
        used()
    };
    let before = round(21);
    let after = round(201);
    for (kind, (before, after)) in before.into_iter().zip(after).enumerate() {
        assert!(after - before <= 2, "kind {kind}: {before} to {after}");
    }
}

/// The pointer goes through the ring to what is under it, and assistive
/// technology never meets it.
#[test]
fn the_ring_takes_no_input_and_is_no_element() {
    let _serial = serial();
    let pressed = Rc::new(Cell::new(0));
    let count = pressed.clone();
    let mut driver = shown(move || {
        let count = count.clone();
        Column::new()
            .padding(12.0)
            .child(Checkbox::new("Task"))
            // Right below: the ring goes over its upper edge.
            .child(Button::new("Below").on_click(move || count.set(count.get() + 1)))
            .into()
    });
    focus(&mut driver, AccessibilityRole::Checkbox);
    let ring = rings(&driver)[0];
    let r: RECT = screen_rect(ring);
    let under = |x: i32, y: i32| {
        // SAFETY: a plain query.
        unsafe { WindowFromPoint(POINT { x, y }) }
    };
    for x in r.left..r.right {
        for y in [r.top, r.top + 1, r.bottom - 2, r.bottom - 1] {
            assert_ne!(under(x, y), ring, "at ({x}, {y})");
        }
    }
    // SAFETY: COM on this thread (the driver initialized it); live elements.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let element = automation.ElementFromHandle(ring).unwrap();
        assert!(!element.CurrentIsControlElement().unwrap().as_bool());
        assert!(!element.CurrentIsContentElement().unwrap().as_bool());
    }
    // A click on the ring, where the button is under it, is the button's.
    let button = driver.hwnd(with_role(&driver, AccessibilityRole::Button)[0]);
    let on = screen_rect(button.unwrap());
    // SAFETY: a region of our own, filled from a live window and deleted.
    let in_ring = |x: i32, y: i32| unsafe {
        let region = CreateRectRgn(0, 0, 0, 0);
        GetWindowRgn(ring, region);
        let inside = PtInRegion(region, x - r.left, y - r.top).as_bool();
        let _ = DeleteObject(region.into());
        inside
    };
    let x = (r.left.max(on.left) + r.right.min(on.right)) / 2;
    let y = (on.top..r.bottom).find(|y| in_ring(x, *y));
    let y = y.expect("the ring is over the button");
    assert_eq!(Some(under(x, y)), button, "the button is under the ring");
    let (right, bottom) = (x + 1, y + 1);
    let (left, top) = (x, y);
    super::tests_buttons::click(
        &mut driver,
        RECT {
            left,
            top,
            right,
            bottom,
        },
    );
    assert_eq!(pressed.get(), 1, "the button took the click");
}

/// Review round 2, finding 3: what a translucent surface covers is painted
/// from a snapshot, which every step of an animation under it replaces. The
/// ring in that surface shows the last one, as a ring made then does.
#[test]
fn the_ring_shows_the_last_step_of_what_is_animated_under_its_surface() {
    use aluminium_core::prelude::{show_overlay, with_animation, Animation, OverlayPlacement};
    use aluminium_core::IntervalHandle;
    const RED: Rgba = Rgba::rgb(220, 30, 30);
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let blue = signal(false);
    let turn = Rc::new(Cell::new(false));
    let asked = turn.clone();
    let mut driver = shown(move || {
        // Not a button: the focus stays where it is. The timer ends with that,
        // as what an event changes brings the ring up to date too.
        let asked = asked.clone();
        let timer = Rc::new(std::cell::RefCell::new(None::<IntervalHandle>));
        let own = timer.clone();
        let started = interval(20, move || {
            if asked.replace(false) {
                own.borrow().iter().for_each(IntervalHandle::cancel);
                with_animation(Animation::linear(600), || blue.set(true));
            }
        });
        timer.replace(Some(started));
        let under = Surface::new()
            .width(240.0)
            .height(140.0)
            .dynamic_background(move || if blue.get() { BLUE } else { RED });
        let veil = Button::new("Veil").on_click(|| {
            show_overlay(OverlayPlacement::Fill, || {
                Surface::new()
                    .background(Rgba::new(255, 255, 255, 80))
                    .child(
                        Column::new()
                            .padding(60.0)
                            .align(Align::Start)
                            .child(Checkbox::new("Task")),
                    )
                    .into()
            });
        });
        Column::new().padding(20.0).child(under).child(veil).into()
    });
    driver.simulate_environment(Some(aluminium_core::protocol::Environment::default()));
    let veil = with_role(&driver, AccessibilityRole::Button)[0];
    driver.perform(veil, NativeAction::Click);
    driver.pump(SETTLE);
    focus(&mut driver, AccessibilityRole::Checkbox);
    let at = screen_rect(rings(&driver)[0]);
    let pixels = |driver: &Win32TestDriver| {
        let shot = Shot::at_screen(driver, at);
        let all = (0..shot.h).flat_map(|y| (0..shot.w).map(move |x| (x, y)));
        all.map(|(x, y)| shot.at(x, y)).collect::<Vec<u32>>()
    };
    let before = pixels(&driver);
    turn.set(true);
    driver.run_for(std::time::Duration::from_millis(1500));
    assert_eq!(rings(&driver).len(), 1, "the ring is still there");
    let after = pixels(&driver);
    assert_ne!(before, after, "the colour under the surface changed");
    // One that is made now.
    focus_cues(&mut driver, false);
    assert!(rings(&driver).is_empty(), "the ring went");
    focus_cues(&mut driver, true);
    driver.pump(SETTLE);
    let fresh = pixels(&driver);
    let far = |(a, b): (&u32, &u32)| {
        let by = |s: u32| ((a >> s) & 0xFF).abs_diff((b >> s) & 0xFF);
        by(16).max(by(8)).max(by(0)) > 6
    };
    let stale = after.iter().zip(&fresh).filter(|p| far(*p)).count();
    assert_eq!(stale, 0, "pixels of an earlier step, or of none");
    assert!(driver.take_error().is_none());
}

/// The focus goes to a control in another top-level window and back: the ring
/// goes with it, and there is one at a time.
#[test]
fn the_ring_goes_with_the_focus_to_another_window() {
    use windows::Win32::Foundation::WPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CHANGEUISTATE};
    const TWO: WindowId = WindowId(2);
    let _serial = serial();
    let window = |name: &'static str| {
        let view = || {
            let task = Checkbox::new("Task");
            Column::new().padding(20.0).child(task).into()
        };
        Window::new(name, view).size(260.0, 160.0)
    };
    let app = App::new().window(window("One")).window(window("Two"));
    let mut driver = Win32TestDriver::new(app).unwrap();
    driver.pump(SETTLE);
    for w in [W, TWO] {
        // UIS_CLEAR, UISF_HIDEFOCUS: as the keyboard does.
        // SAFETY: a plain notification to a live window of this thread.
        unsafe {
            let cues = Some(WPARAM(2 | (1 << 16)));
            SendMessageW(driver.window_hwnd(w).unwrap(), WM_CHANGEUISTATE, cues, None);
        }
    }
    let boxes = with_role(&driver, AccessibilityRole::Checkbox);
    let of = |driver: &Win32TestDriver, w: WindowId| {
        let st = driver.session().shared.state.borrow();
        *boxes
            .iter()
            .find(|id| st.content.widgets[&id.0].window == w)
            .unwrap()
    };
    for (step, (on, off)) in [(W, TWO), (TWO, W), (W, TWO), (TWO, W)]
        .into_iter()
        .enumerate()
    {
        let id = of(&driver, on);
        driver.perform(id, NativeAction::Focus);
        driver.pump(SETTLE);
        let here = rings_in(&driver, on);
        assert_eq!(here.len(), 1, "step {step}: in the window with the focus");
        assert!(rings_in(&driver, off).is_empty(), "step {step}: the other");
        let (ring, control) = (screen_rect(here[0]), screen_rect(driver.hwnd(id).unwrap()));
        // SAFETY: a plain query.
        assert!(unsafe { IsWindowVisible(here[0]) }.as_bool(), "step {step}");
        assert!(
            ring.left < control.left && ring.top < control.top,
            "step {step}: round the control, {ring:?} {control:?}"
        );
    }
}

/// The kinds of places a ring is asked for in.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    Open,
    Stretched,
    ScrollEdge,
    CardEdge,
    Neighbour,
    HalfScrolled,
}

const VIEW: f32 = 80.0;

/// A checkbox in `place`, 40 points into a window.
fn placed(place: Place) -> View {
    let check = || Checkbox::new("Task");
    let inside: View = match place {
        Place::Open => check().into(),
        Place::Stretched => check().width(260.0).into(),
        Place::ScrollEdge | Place::HalfScrolled => {
            // Scrolled, its ring's top goes from open space to the edge.
            let above = if place == Place::HalfScrolled {
                6.0
            } else {
                0.0
            };
            let tall = Column::new()
                .child(Surface::new().height(above))
                .child(check())
                .child(Surface::new().height(300.0));
            Scroll::new(tall).height(VIEW).into()
        }
        Place::CardEdge => Surface::new()
            .corner_radius(8.0)
            .background(Rgba::rgb(250, 240, 230))
            // At the straight part of its edge: its corners may cut the ring.
            .child(
                Column::new()
                    .child(Surface::new().height(12.0))
                    .child(check())
                    .child(Surface::new().height(12.0)),
            )
            .into(),
        Place::Neighbour => Column::new()
            .child(Surface::new().height(20.0).background(BLUE))
            .child(check())
            .child(Surface::new().height(20.0).background(BLUE))
            .into(),
    };
    Column::new().padding(40.0).child(inside).into()
}

const BLUE: Rgba = Rgba::rgb(20, 40, 220);
/// Fluent's ring on a light window, over white: its outer stroke.
const RING: i32 = 0x1A;

fn is_ring(pixel: u32) -> bool {
    [16, 8, 0]
        .iter()
        .all(|s| (((pixel >> s) & 0xFF) as i32 - RING).abs() <= 14)
}

/// The box round the ring's outer stroke in what window 1 shows of the 20
/// points round `at` (screen pixels), in `at`'s pixels: left, top, right and
/// bottom.
fn seen(driver: &Win32TestDriver, at: RECT, scale: f32) -> [i32; 4] {
    let out = (20.0 * scale) as i32;
    let area = RECT {
        left: at.left - out,
        top: at.top - out,
        right: at.right + out,
        bottom: at.bottom + out,
    };
    let shot = Shot::at_screen(driver, area);
    let long = |n: usize| n as f32 > 12.0 * scale;
    let column = |x: &i32| long((0..shot.h).filter(|y| is_ring(shot.at(*x, *y))).count());
    let row = |y: &i32| long((0..shot.w).filter(|x| is_ring(shot.at(*x, *y))).count());
    let columns: Vec<i32> = (0..shot.w).filter(column).collect();
    let rows: Vec<i32> = (0..shot.h).filter(row).collect();
    let ends = |v: &[i32]| match (v.first(), v.last()) {
        (Some(a), Some(b)) => (a - out, b + 1 - out),
        _ => (0, 0),
    };
    let ((left, right), (top, bottom)) = (ends(&columns), ends(&rows));
    [left, top, right, bottom]
}

/// The ring is where the core has it, painted whole, over the neighbours, and
/// cut only where the control is.
#[test]
fn the_ring_is_outside_as_far_as_there_is_room() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    for place in [
        Place::Open,
        Place::Stretched,
        Place::ScrollEdge,
        Place::CardEdge,
        Place::Neighbour,
    ] {
        for scale in [1.0, 1.5, 2.0] {
            let at = format!("{place:?} at {scale}");
            let mut driver = shown(move || placed(place));
            driver.simulate_scale(W, scale).unwrap();
            driver.pump(SETTLE);
            let id = focus(&mut driver, AccessibilityRole::Checkbox);
            let control = screen_rect(driver.hwnd(id).unwrap());
            let metrics = Theme::fluent().metrics;
            let core = driver.core().focus_ring(id, &metrics).unwrap().frame;
            let px = |v: f32| (v * scale).round() as i32;
            let wanted = [
                px(core.x),
                px(core.y),
                px(core.x + core.width),
                px(core.y + core.height),
            ];
            assert_eq!(seen(&driver, control, scale), wanted, "{at}");
            // What that means here, in points from the control's corner: 4
            // outside, or at the edge that cuts it.
            let left = match place {
                Place::Open | Place::Stretched | Place::Neighbour => -4.0,
                _ => 0.0,
            };
            assert_eq!(
                wanted[0],
                px(left),
                "{at}: the box is at the control's edge"
            );
        }
    }
}

/// A colour swatch, a tab and a segmented control stand close to others, and
/// paint a border of their own when they have the focus: their one ring stays
/// in their frame.
#[test]
fn a_swatch_a_tab_and_a_segmented_control_keep_the_ring_in_their_frame() {
    use aluminium_core::components::shell::{Tab, Tabs, TabsStyle};
    use aluminium_core::{controls::Segmented, ColorPicker, ColorPickerStyle};
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let view = || {
        let picker = ColorPicker::new(signal(BLUE)).style(ColorPickerStyle::Swatches);
        Column::new()
            .padding(20.0)
            .gap(20.0)
            .align(Align::Start)
            .child(picker.palette(vec![BLUE, Rgba::rgb(128, 128, 128)]))
            .child(Segmented::new(["A", "B"]))
            .child(
                Tabs::new(signal(0))
                    .style(TabsStyle::Bar)
                    .tab(Tab::new(0, "One", || Text::new("1")))
                    .tab(Tab::new(1, "Two", || Text::new("2"))),
            )
            .into()
    };
    for scale in [1.0, 2.0] {
        let mut driver = shown(view);
        driver.simulate_scale(W, scale).unwrap();
        driver.pump(SETTLE);
        let mut seen = 0;
        for role in [
            AccessibilityRole::RadioButton,
            AccessibilityRole::RadioGroup,
        ] {
            for id in with_role(&driver, role) {
                driver.perform(id, NativeAction::Focus);
                focus_cues(&mut driver, true);
                driver.pump(SETTLE);
                if driver.focused() != Some(id) {
                    continue;
                }
                let own = screen_rect(driver.hwnd(id).unwrap());
                let [ring] = rings(&driver)[..] else {
                    panic!("{role:?} at {scale}: not one ring");
                };
                let ring = screen_rect(ring);
                assert!(
                    ring.left >= own.left
                        && ring.top >= own.top
                        && ring.right <= own.right
                        && ring.bottom <= own.bottom,
                    "{role:?} at {scale}: {ring:?} of {own:?}"
                );
                seen += 1;
            }
        }
        assert!(seen >= 4, "at {scale}: only {seen} had the focus");
    }
}

/// Each step of a scroll view moves the side of the ring that its edge clamps,
/// leaves the others where they are in the content and nothing of the ring
/// behind.
#[test]
fn a_clamped_side_follows_each_scroll_step() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    for scale in [1.0, 2.0] {
        let mut driver = shown(|| placed(Place::HalfScrolled));
        driver.simulate_scale(W, scale).unwrap();
        driver.pump(SETTLE);
        let id = focus(&mut driver, AccessibilityRole::Checkbox);
        let scroll = super::tests::nth(&driver, WidgetKind::Scroll, 0);
        let hwnd = driver.hwnd(id).unwrap();
        let shared = driver.session().shared.clone();
        let metrics = Theme::fluent().metrics;
        let window = driver.window_hwnd(W).unwrap();
        let mut tops = Vec::new();
        for to in [0, 1, 2, 3, 5, 9, 14, 9, 4, 2, 1, 0] {
            let to = (to as f32 * scale) as i32;
            super::frames::scroll_to(&shared, scroll, to);
            // Until it is painted.
            driver.pump(std::time::Duration::from_millis(40));
            let core = driver.core().focus_ring(id, &metrics).unwrap();
            let control = screen_rect(hwnd);
            let ring = screen_rect(rings(&driver)[0]);
            let px = |v: f32| (v * scale).round() as i32;
            let top = ring.top - control.top;
            assert_eq!(top, px(core.frame.y), "at {to}, scale {scale}");
            assert_eq!(ring.left - control.left, px(core.frame.x), "at {to}");
            tops.push(top);
            // The bottom is where it was in the content.
            let bottom = px(core.frame.y + core.frame.height);
            assert_eq!(ring.bottom - control.top, bottom, "at {to}, scale {scale}");
            let was = on_screen(window);
            super::tests_buttons::repaint_all(window);
            let now = on_screen(window);
            let wide = (360.0 * scale) as usize;
            let differ = (0..was.len()).filter(|i| was[*i] != now[*i]);
            let stale: Vec<_> = differ
                .map(|i| (i % wide, i / wide, was[i], now[i]))
                .collect();
            assert!(stale.is_empty(), "at {to}, scale {scale}: {stale:x?}");
        }
        tops.dedup();
        assert!(tops.len() > 2, "it never moved: {tops:?}");
    }
}

/// The ring of a checkbox in a table's first row goes with each scroll step.
/// The header's lower edge clamps its top, and never cuts it while the box is
/// whole.
#[test]
fn the_ring_in_a_tables_first_row_stays_below_the_header() {
    use aluminium_core::components::content::{Cell, Table, TableColumn};
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let view = || {
        Table::new(|| (0..40u32).collect(), |i: &u32| *i)
            .label("Tasks")
            .column(TableColumn::new("done", "Done", |_: &u32| {
                // Room above, which the header takes step by step.
                Cell::view(|| Column::new().padding(12.0).child(Checkbox::new("Task")))
            }))
            .into()
    };
    for scale in [1.0, 2.0] {
        let mut driver = shown(view);
        driver.simulate_scale(W, scale).unwrap();
        driver.pump(SETTLE);
        let table = super::tests::nth(&driver, WidgetKind::Table, 0);
        let body = screen_rect(super::table::tests::rows_window(&driver, table).0);
        // Views whose rows are out of view are kept outside the body.
        let top = |id: &WidgetId| screen_rect(driver.hwnd(*id).unwrap()).top;
        let boxes = with_role(&driver, AccessibilityRole::Checkbox);
        let first = *boxes.iter().find(|id| top(id) >= body.top).unwrap();
        driver.perform(first, NativeAction::Focus);
        focus_cues(&mut driver, true);
        driver.pump(SETTLE);
        let hwnd = driver.hwnd(first).unwrap();
        let shared = driver.session().shared.clone();
        let metrics = Theme::fluent().metrics;
        let mut whole = 0;
        for to in [0, 1, 2, 4, 6, 8, 10, 12, 14, 9, 5, 3, 0] {
            super::table::tests::scroll_to(&shared, table, f64::from(to));
            driver.pump(std::time::Duration::from_millis(40));
            let what = format!("at {to}, scale {scale}");
            let control = screen_rect(hwnd);
            let ring = screen_rect(rings(&driver)[0]);
            let core = driver.core().focus_ring(first, &metrics).unwrap().frame;
            let px = |v: f32| (v * scale).round() as i32;
            assert_eq!(ring.top - control.top, px(core.y), "{what}");
            assert_eq!(ring.left - control.left, px(core.x), "{what}");
            let bottom = px(core.y + core.height);
            assert_eq!(ring.bottom - control.top, bottom, "{what}");
            if control.top >= body.top {
                whole += 1;
                assert!(
                    ring.top >= body.top,
                    "{what}: the header cuts {} px of the ring",
                    body.top - ring.top
                );
            }
        }
        assert!(whole > 4, "scale {scale}: the box was whole {whole} times");
    }
}

/// A classic scroll bar's gutter is no room for a ring: the side beside it
/// moves in.
#[test]
fn the_ring_beside_a_classic_scroll_bar_stays_clear_of_it() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let view = || {
        let tall = Column::new()
            .align(Align::End)
            .child(Surface::new().height(20.0))
            .child(Checkbox::new("Task"))
            .child(Surface::new().height(400.0));
        Scroll::new(tall)
            .scroll_bars(ScrollBars::Classic)
            .height(120.0)
            .into()
    };
    // At the screen's own scale: a simulated one does not widen Windows' bar.
    let mut driver = shown(view);
    let id = focus(&mut driver, AccessibilityRole::Checkbox);
    let scroll = super::tests::nth(&driver, WidgetKind::Scroll, 0);
    let mut inside = RECT::default();
    let mut corner = POINT::default();
    // SAFETY: plain queries on a live window.
    unsafe {
        let hwnd = driver.hwnd(scroll).unwrap();
        let _ = GetClientRect(hwnd, &mut inside);
        let _ = ClientToScreen(hwnd, &mut corner);
    }
    let edge = corner.x + inside.right;
    let control = screen_rect(driver.hwnd(id).unwrap());
    assert!(
        edge - control.right < 4,
        "the box ends {} px before the bar, which is {} px wide",
        edge - control.right,
        screen_rect(driver.hwnd(scroll).unwrap()).right - edge
    );
    let ring = screen_rect(rings(&driver)[0]);
    assert!(
        ring.right <= edge,
        "{} px of the ring are under the bar",
        ring.right - edge
    );
}
