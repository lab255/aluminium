//! Native tests: they create real windows and controls and drive them
//! through [`Win32TestDriver`]. Windows-only (this module is), and run by
//! `cargo test` on the Windows CI runner.
//!
//! Every test holds [`serial`]'s lock: they share the process's focus and
//! foreground state, and assertions on keyboard focus would race otherwise.

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::layout::RADIO_ROW_GAP;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, HeuristicMeasurer, WidgetId, WidgetKind, WindowId};

use super::comctl::VisualStyles;
use super::driver::Win32TestDriver;
use super::text::{create_font, text_metrics, ui_font_face};
use super::widgets::get_font;
use crate::logic::{to_pt, to_px};

use windows::Win32::Foundation::{COLORREF, HANDLE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateRectRgn, DeleteDC, DeleteObject, GetDC, GetObjectW, GetTextColor,
    GetUpdateRgn, MapWindowPoints, PtInRegion, ReleaseDC, HBRUSH, HGDIOBJ, LOGFONTW,
};
use windows::Win32::System::ApplicationInstallationAndServicing::{
    ActivateActCtx, CreateActCtxW, DeactivateActCtx, GetCurrentActCtx, ReleaseActCtx, ACTCTXW,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS};
use windows::Win32::UI::Controls::{EM_GETCUEBANNER, EM_GETSEL, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, FindWindowW, GetClientRect, GetParent,
    GetWindowRect, PeekMessageW, PostMessageW, PostQuitMessage, SendMessageW, HWND_MESSAGE, MSG,
    PM_REMOVE, WA_ACTIVE, WA_INACTIVE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_ACTIVATE, WM_APP,
    WM_CLOSE, WM_CTLCOLORSTATIC, WM_DPICHANGED, WM_QUIT,
};

/// Long enough for any posted message chain to settle; [`pump`] returns as
/// soon as the queue is idle.
pub(super) const SETTLE: Duration = Duration::from_millis(500);

pub(super) fn serial() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    // A failed test poisons the lock; the next one can still run.
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn window(view: impl Fn() -> View + 'static) -> App {
    App::new().window(Window::new("Aluminium native test", view).size(420.0, 360.0))
}

/// `app` with the native control tier pinned. These tests test the native
/// widgets (push buttons, trackbars, combo boxes), and `ControlStyle::Auto`
/// resolves to the themed tier on Win32 once the core switches it on
/// (`controls::AUTO_RESOLVES_THEMED`, WS-2C), so every driver the tests
/// start goes through here. The app's theme is otherwise the one it would
/// have had: the computed theme reads the default around it.
pub(super) fn native(app: App) -> App {
    let app = if NATIVE_MENUS.get() {
        app.menu_presentation(MenuPresentation::Native)
    } else {
        app
    };
    app.theme(ThemeSource::computed(|| {
        use_theme().with(|t| t.clone().with_control_style(ControlStyle::Native))
    }))
}

thread_local! {
    /// The apps started ask for native menus ([`with_native_menus_too`]).
    static NATIVE_MENUS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Until dropped, the apps [`start`] starts have native menus
/// (`App::menu_presentation`).
pub(super) struct NativeMenus;

impl NativeMenus {
    pub(super) fn on() -> NativeMenus {
        NATIVE_MENUS.set(true);
        NativeMenus
    }
}

impl Drop for NativeMenus {
    fn drop(&mut self) {
        NATIVE_MENUS.set(false);
    }
}

/// Run each of these tests again with native menus
/// (`MenuPresentation::Native`): by default (`Auto`) the backend draws them
/// (`drawn_menu.rs`), and both keep the same rules.
macro_rules! with_native_menus_too {
    ($($name:ident),* $(,)?) => {
        /// The same tests with native menus (`MenuPresentation::Native`).
        mod native_menus {
            $(
                #[test]
                fn $name() {
                    let _native = super::super::tests::NativeMenus::on();
                    super::$name();
                }
            )*
        }
    };
}
pub(super) use with_native_menus_too;

pub(super) fn start(app: App) -> Win32TestDriver {
    let mut driver = Win32TestDriver::new(native(app)).expect("start the Win32 backend");
    driver.pump(SETTLE);
    driver.take_events();
    driver
}

/// The `n`th (0-based, id order) widget of `kind`.
pub(super) fn nth(driver: &Win32TestDriver, kind: WidgetKind, n: usize) -> WidgetId {
    driver
        .widgets()
        .into_iter()
        .filter(|id| driver.snapshot(*id).is_some_and(|s| s.kind == kind))
        .nth(n)
        .unwrap_or_else(|| panic!("no {kind:?} #{n}"))
}

pub(super) fn screen_rect(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    // SAFETY: rect is valid for writes.
    unsafe { GetWindowRect(hwnd, &mut rect) }.expect("GetWindowRect");
    rect
}

/// `hwnd`'s rectangle in its parent's client coordinates.
fn rect_in_parent(hwnd: HWND) -> RECT {
    let rect = screen_rect(hwnd);
    // SAFETY: plain window-manager queries on live windows.
    let parent = unsafe { GetParent(hwnd) }.expect("GetParent");
    let mut corners = [
        windows::Win32::Foundation::POINT {
            x: rect.left,
            y: rect.top,
        },
        windows::Win32::Foundation::POINT {
            x: rect.right,
            y: rect.bottom,
        },
    ];
    // SAFETY: corners is valid for reads and writes.
    unsafe { MapWindowPoints(None, Some(parent), &mut corners) };
    RECT {
        left: corners[0].x,
        top: corners[0].y,
        right: corners[1].x,
        bottom: corners[1].y,
    }
}

// ---- acceptance: visual styles -------------------------------------------

#[test]
fn comctl32_v6_is_loaded_and_the_cue_banner_reads_back() {
    let _serial = serial();
    let driver = start(window(|| {
        Column::new()
            .padding(12.0)
            .child(TextInput::new().placeholder("Search mail"))
            .into()
    }));
    let (major, minor) = driver.comctl32_version().expect("DllGetVersion");
    println!("comctl32 version {major}.{minor}");
    assert!(major >= 6, "comctl32 {major}.{minor} is not v6");

    // EM_SETCUEBANNER/EM_GETCUEBANNER only exist in comctl32 v6's EDIT.
    let input = driver.hwnd(nth(&driver, WidgetKind::TextInput, 0)).unwrap();
    let mut buf = [0u16; 64];
    // SAFETY: the buffer outlives the call; its length is passed.
    let ok = unsafe {
        SendMessageW(
            input,
            EM_GETCUEBANNER,
            Some(WPARAM(buf.as_mut_ptr() as usize)),
            Some(LPARAM(buf.len() as isize)),
        )
    };
    assert_ne!(ok.0, 0, "EM_GETCUEBANNER failed");
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    assert_eq!(String::from_utf16_lossy(&buf[..len]), "Search mail");
}

// ---- acceptance: surface routing (C2) --------------------------------------

#[test]
fn a_button_inside_a_surface_reports_clicked() {
    let _serial = serial();
    let clicks = signal(0u32);
    let mut driver = start(window(move || {
        Column::new()
            .padding(12.0)
            .child(
                Surface::new()
                    .background(Rgba::rgb(230, 236, 245))
                    .padding(8.0)
                    .child(Button::new("Inside").on_click(move || clicks.update(|n| *n += 1))),
            )
            .child(Text::dynamic(move || format!("clicks {}", clicks.get())))
            .into()
    }));
    let button = nth(&driver, WidgetKind::Button, 0);
    let surface = nth(&driver, WidgetKind::Surface, 0);
    // The button's native parent is the surface's window, so its
    // WM_COMMAND goes to surface_proc.
    // SAFETY: plain window-manager query.
    let parent = unsafe { GetParent(driver.hwnd(button).unwrap()) }.unwrap();
    assert_eq!(parent, driver.hwnd(surface).unwrap());

    driver.perform(button, NativeAction::Click); // BM_CLICK
    driver.pump(SETTLE);
    let events = driver.take_events();
    assert!(
        events.contains(&Event::Clicked { id: button }),
        "no Clicked in {events:?}"
    );
    assert_eq!(clicks.get(), 1);
    let label = nth(&driver, WidgetKind::Label, 0);
    assert_eq!(
        driver.snapshot(label).unwrap().text.as_deref(),
        Some("clicks 1")
    );
    assert!(driver.take_error().is_none());
}

#[test]
fn a_label_inside_a_surface_gets_its_colour_and_the_surface_brush() {
    let _serial = serial();
    let driver = start(window(|| {
        Column::new()
            .padding(12.0)
            .child(
                Surface::new()
                    .background(Rgba::rgb(20, 40, 60))
                    .padding(8.0)
                    .child(Text::new("On dark").color(Rgba::rgb(250, 200, 100))),
            )
            .into()
    }));
    let label = driver.hwnd(nth(&driver, WidgetKind::Label, 0)).unwrap();
    let surface_id = nth(&driver, WidgetKind::Surface, 0);
    let surface = driver.hwnd(surface_id).unwrap();
    let brush = driver.session().shared.state.borrow().widgets[&surface_id.0].surface_brush;
    assert!(!brush.0.is_null(), "an opaque surface owns a brush");
    // SAFETY: the DC is released below; the label and surface are live.
    unsafe {
        let hdc = GetDC(Some(label));
        let result = SendMessageW(
            surface,
            WM_CTLCOLORSTATIC,
            Some(WPARAM(hdc.0 as usize)),
            Some(LPARAM(label.0 as isize)),
        );
        let color = GetTextColor(hdc);
        ReleaseDC(Some(label), hdc);
        assert_eq!(HBRUSH(result.0 as *mut _), brush);
        assert_eq!(color, COLORREF(250 | 200 << 8 | 100 << 16));
    }
}

#[test]
fn a_surface_inside_a_scroll_inherits_the_enclosing_surface_fill() {
    let _serial = serial();
    let dark = signal(false);
    let mut driver = start(window(move || {
        Column::new()
            .padding(12.0)
            .gap(8.0)
            .child(Button::new("Darken").on_click(move || dark.set(true)))
            .child(
                // Renamed `dynamic_background` on newer main; the old name
                // compiles against both.
                #[allow(deprecated)]
                Surface::new()
                    .background_dynamic(move || {
                        if dark.get() {
                            Rgba::rgb(40, 60, 80)
                        } else {
                            Rgba::rgb(200, 220, 240)
                        }
                    })
                    .padding(8.0)
                    .child(
                        Scroll::new(
                            Surface::new()
                                .padding(4.0)
                                .child(Text::new("Inside a scroll")),
                        )
                        .height(120.0),
                    ),
            )
            .into()
    }));
    let outer = nth(&driver, WidgetKind::Surface, 0);
    let inner = nth(&driver, WidgetKind::Surface, 1);
    let label = driver.hwnd(nth(&driver, WidgetKind::Label, 0)).unwrap();
    let fills = |driver: &Win32TestDriver| {
        let st = driver.session().shared.state.borrow();
        (
            st.widgets[&outer.0].surface_fill,
            st.widgets[&inner.0].surface_fill,
            st.widgets[&inner.0].surface_brush,
        )
    };
    let check = |driver: &Win32TestDriver, expected: Rgba| {
        let (outer_fill, inner_fill, inner_brush) = fills(driver);
        assert_eq!(outer_fill, Some(expected));
        assert_eq!(
            inner_fill, outer_fill,
            "the inner surface paints another colour"
        );
        // The label inside gets the inner surface's brush.
        // SAFETY: the DC is released below; the label and surface are live.
        unsafe {
            let hdc = GetDC(Some(label));
            let brush = SendMessageW(
                driver.hwnd(inner).unwrap(),
                WM_CTLCOLORSTATIC,
                Some(WPARAM(hdc.0 as usize)),
                Some(LPARAM(label.0 as isize)),
            );
            ReleaseDC(Some(label), hdc);
            assert_eq!(HBRUSH(brush.0 as *mut _), inner_brush);
        }
    };
    check(&driver, Rgba::rgb(200, 220, 240));
    // Changing the outer background reaches the surface inside the scroll.
    let button = nth(&driver, WidgetKind::Button, 0);
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    check(&driver, Rgba::rgb(40, 60, 80));
}

#[test]
fn growing_a_bordered_surface_repaints_its_old_border() {
    let _serial = serial();
    let long = signal(true);
    let mut driver = start(window(move || {
        Column::new()
            .padding(12.0)
            .gap(8.0)
            .child(Button::new("Shorten").on_click(move || long.set(false)))
            .child(
                Row::new()
                    .gap(8.0)
                    .child(
                        Surface::new()
                            .background(Rgba::rgb(230, 236, 245))
                            .border_width(2.0)
                            .height(60.0)
                            .grow(),
                    )
                    // When this label shrinks, the surface beside it grows.
                    .child(Text::dynamic(move || {
                        if long.get() {
                            "A rather long label".into()
                        } else {
                            "Short".into()
                        }
                    })),
            )
            .into()
    }));
    let surface = driver.hwnd(nth(&driver, WidgetKind::Surface, 0)).unwrap();
    let client = |hwnd: HWND| {
        let mut rect = RECT::default();
        // SAFETY: rect is valid for writes.
        unsafe { GetClientRect(hwnd, &mut rect) }.expect("GetClientRect");
        rect
    };
    let before = client(surface);
    // Painted and validated: nothing pending.
    driver.pump(SETTLE);

    // The click applies the new layout synchronously (no paint yet).
    let button = nth(&driver, WidgetKind::Button, 0);
    driver.perform(button, NativeAction::Click);
    let after = client(surface);
    assert!(
        after.right > before.right,
        "the surface did not grow: {before:?} -> {after:?}"
    );
    // SAFETY: the region is created and deleted here; surface is live.
    let (old_edge, new_edge) = unsafe {
        let region = CreateRectRgn(0, 0, 0, 0);
        GetUpdateRgn(surface, region, false);
        let mid = after.bottom / 2;
        let probe = |x: i32| PtInRegion(region, x, mid).as_bool();
        let result = (probe(before.right - 1), probe(after.right - 1));
        let _ = DeleteObject(HGDIOBJ(region.0));
        result
    };
    assert!(old_edge, "the old right border is not repainted");
    assert!(new_edge, "the new right border is not painted");
    driver.pump(SETTLE);
}

// ---- acceptance: SecureInput (C3) ------------------------------------------

#[test]
fn secure_input_reports_text_changed_and_submitted() {
    let _serial = serial();
    let password = signal(String::new());
    let submits = signal(0u32);
    let mut driver = start(window(move || {
        Column::new()
            .padding(12.0)
            .child(
                SecureInput::new()
                    .placeholder("Password")
                    .bind(password)
                    .on_submit(move || submits.update(|n| *n += 1)),
            )
            .into()
    }));
    let input = nth(&driver, WidgetKind::SecureInput, 0);

    driver.perform(input, NativeAction::SetText("hunter2".into()));
    driver.pump(SETTLE);
    let events = driver.take_events();
    assert!(
        events.contains(&Event::TextChanged {
            id: input,
            text: "hunter2".into()
        }),
        "no TextChanged in {events:?}"
    );
    assert_eq!(password.get(), "hunter2");

    driver.perform(input, NativeAction::Focus);
    driver.perform(input, NativeAction::Submit); // Return to the input
    driver.pump(SETTLE);
    let events = driver.take_events();
    assert!(
        events.contains(&Event::Submitted { id: input }),
        "no Submitted in {events:?}"
    );
    assert_eq!(submits.get(), 1);
    // Enter is consumed by the field: no newline, no beep character.
    assert_eq!(password.get(), "hunter2");
}

// ---- acceptance: keyboard --------------------------------------------------

#[test]
fn tab_moves_focus_to_the_next_control() {
    let _serial = serial();
    let mut driver = start(window(|| {
        Column::new()
            .padding(12.0)
            .gap(8.0)
            .child(TextInput::new().placeholder("First"))
            .child(
                Surface::new()
                    .padding(4.0)
                    .child(TextInput::new().placeholder("Second (in a surface)")),
            )
            .child(Button::new("Third"))
            .into()
    }));
    let first = nth(&driver, WidgetKind::TextInput, 0);
    let second = nth(&driver, WidgetKind::TextInput, 1);
    let third = nth(&driver, WidgetKind::Button, 0);

    driver.perform(first, NativeAction::Focus);
    assert_eq!(driver.focused(), Some(first));
    // Tab into a WS_EX_CONTROLPARENT surface reaches the control inside.
    driver.press_key(first, VK_TAB.0);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(second));
    driver.press_key(second, VK_TAB.0);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(third));
    assert!(driver.take_error().is_none());
}

#[test]
fn focus_is_restored_when_the_window_is_reactivated() {
    let _serial = serial();
    let driver = start(window(|| {
        Column::new()
            .padding(12.0)
            .gap(8.0)
            .child(TextInput::new())
            .child(TextInput::new())
            .into()
    }));
    let second = nth(&driver, WidgetKind::TextInput, 1);
    let top = {
        let st = driver.session().shared.shell_state();
        st.windows.values().next().expect("a top-level window").hwnd
    };
    // SAFETY: messages to this thread's own live windows.
    unsafe {
        let _ = SetFocus(Some(driver.hwnd(second).unwrap()));
        SendMessageW(top, WM_ACTIVATE, Some(WPARAM(WA_INACTIVE as usize)), None);
        // Deactivation leaves no focus in the window.
        let _ = SetFocus(None);
        assert!(GetFocus().0.is_null());
        SendMessageW(top, WM_ACTIVATE, Some(WPARAM(WA_ACTIVE as usize)), None);
    }
    assert_eq!(driver.focused(), Some(second));
}

// ---- acceptance: font units (C6) -------------------------------------------

#[test]
fn a_13pt_font_at_144_dpi_is_20_pixels_high() {
    let _serial = serial();
    let face = ui_font_face();
    let font = create_font(&face, 13.0, 400, 144);
    assert!(!font.0.is_null());
    let mut logfont = LOGFONTW::default();
    // SAFETY: logfont is valid for writes of its size; the font and DC are
    // deleted below.
    unsafe {
        let n = GetObjectW(
            HGDIOBJ(font.0),
            std::mem::size_of::<LOGFONTW>() as i32,
            Some(&mut logfont as *mut LOGFONTW as *mut _),
        );
        assert!(n > 0, "GetObjectW failed");
        // Negative = character (em) height in pixels.
        assert_eq!(logfont.lfHeight, -20);
        let hdc = CreateCompatibleDC(None);
        let metrics = text_metrics(hdc, font).expect("GetTextMetricsW");
        let em = metrics.tmHeight - metrics.tmInternalLeading;
        let _ = DeleteDC(hdc);
        let _ = DeleteObject(HGDIOBJ(font.0));
        println!(
            "13pt @ 144 dpi: lfHeight {} em {em} tmHeight {}",
            logfont.lfHeight, metrics.tmHeight
        );
        assert!((19..=21).contains(&em), "em height {em} is not 20 ± 1");
    }
}

// ---- contract fixes --------------------------------------------------------

#[test]
fn radio_rows_sit_on_a_fixed_pitch_top_aligned() {
    let _serial = serial();
    let driver = start(window(|| {
        Column::new()
            .padding(12.0)
            // Much taller than three rows: the rows must not spread out.
            .child(RadioGroup::new(["One", "Two", "Three"]).height(200.0))
            .into()
    }));
    let group = nth(&driver, WidgetKind::RadioGroup, 0);
    let shared = driver.session().shared.clone();
    let (rows, dpi, size) = {
        let shell = shared.shell_state();
        let st = shared.state.borrow();
        let w = &st.widgets[&group.0];
        (
            w.radio.as_ref().unwrap().buttons.clone(),
            shell.windows[&w.window.0].dpi,
            w.font_size,
        )
    };
    let (_, line_px) = get_font(&shared, size, 400, dpi).expect("font");
    let row_h_pt = to_pt(line_px, dpi);
    assert_eq!(rows.len(), 3);
    let rects: Vec<RECT> = rows.iter().map(|r| rect_in_parent(*r)).collect();
    for (i, rect) in rects.iter().enumerate() {
        let slot_top = to_px(i as f32 * (row_h_pt + RADIO_ROW_GAP), dpi);
        let h = rect.bottom - rect.top;
        assert!(
            h <= to_px(row_h_pt, dpi) + 1,
            "row {i} is {h}px, taller than a line"
        );
        let offset = rect.top - slot_top;
        assert!(
            (0..=1 + (to_px(row_h_pt, dpi) - h).max(0) / 2).contains(&offset),
            "row {i} top {} is not at its slot {slot_top} (rects {rects:?})",
            rect.top
        );
    }
    let frame = driver.snapshot(group).unwrap().frame;
    assert!(frame.height >= 199.0);
    let last = rects.last().unwrap();
    assert!(
        to_pt(last.bottom, dpi) < frame.height / 2.0,
        "rows are spread over the frame: {rects:?}"
    );
}

#[test]
fn programmatic_text_keeps_the_caret() {
    let _serial = serial();
    let text = signal(String::new());
    let mut driver = start(window(move || {
        Column::new()
            .padding(12.0)
            .gap(8.0)
            .child(TextInput::new().bind(text))
            .child(Button::new("Upper").on_click(move || text.set(text.get().to_uppercase())))
            .into()
    }));
    let input = nth(&driver, WidgetKind::TextInput, 0);
    let button = nth(&driver, WidgetKind::Button, 0);
    driver.perform(input, NativeAction::SetText("hello world".into()));
    driver.pump(SETTLE);
    let edit = driver.hwnd(input).unwrap();
    // SAFETY: plain messages to a live EDIT.
    unsafe {
        SendMessageW(edit, EM_SETSEL, Some(WPARAM(2)), Some(LPARAM(5)));
    }
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(
        driver.snapshot(input).unwrap().text.as_deref(),
        Some("HELLO WORLD")
    );
    let (mut start, mut end) = (0u32, 0u32);
    // SAFETY: EM_GETSEL writes two DWORDs through the pointers.
    unsafe {
        SendMessageW(
            edit,
            EM_GETSEL,
            Some(WPARAM(&mut start as *mut u32 as usize)),
            Some(LPARAM(&mut end as *mut u32 as isize)),
        );
    }
    assert_eq!((start, end), (2, 5));
}

/// The ValueChanged values a driver delivered for `id`, oldest first.
fn values_for(events: &[Event], id: WidgetId) -> Vec<f64> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::ValueChanged { id: from, value } if *from == id => Some(*value),
            _ => None,
        })
        .collect()
}

#[test]
fn a_number_input_commits_exactly_what_it_displays() {
    let _serial = serial();
    let quantity = signal(0.0f64);
    let mut driver = start(window(move || {
        Column::new()
            .padding(12.0)
            .child(NumberInput::new(0.0, 10.0).step(0.1).bind(quantity))
            .into()
    }));
    let number = nth(&driver, WidgetKind::NumberInput, 0);
    driver.perform(number, NativeAction::Focus);
    // 0.1 + 0.1 + 0.1 is 0.30000000000000004 in f64; the field shows 0.3,
    // so 0.3 is what must be emitted.
    for _ in 0..3 {
        driver.perform(number, NativeAction::Step(true));
        driver.pump(SETTLE);
    }
    let shown = driver.snapshot(number).unwrap().text.unwrap();
    assert_eq!(shown, "0.3");
    let values = values_for(&driver.take_events(), number);
    assert_eq!(values.len(), 3, "{values:?}");
    assert_eq!(*values.last().unwrap(), 0.3);
    assert_eq!(quantity.get(), 0.3);

    // A typed value finer than the step is kept exactly, as the reference
    // backend keeps it.
    driver.perform(number, NativeAction::SetText("2.25".into()));
    driver.perform(number, NativeAction::Submit);
    driver.pump(SETTLE);
    assert_eq!(
        driver.snapshot(number).unwrap().text.as_deref(),
        Some("2.25")
    );
    assert_eq!(values_for(&driver.take_events(), number), vec![2.25]);
}

/// Every case of `NUMBER_CASES` typed into a real NumberInput and stepped
/// with the arrow keys, against `HeadlessUi` doing the same: commits are
/// identical (bounds and typed values are never moved onto the step grid),
/// steps differ at most by the floating-point noise the reference keeps,
/// and the field always shows exactly the stored value.
#[test]
fn number_inputs_commit_and_step_like_the_reference_backend() {
    let _serial = serial();
    use crate::logic::{format_number, step_number, NUMBER_CASES};
    let app =
        || {
            window(|| {
                Column::new()
                    .gap(4.0)
                    .children(NUMBER_CASES.iter().map(|&(_, min, max, step)| {
                        View::from(NumberInput::new(min, max).step(step))
                    }))
                    .into()
            })
        };
    let mut headless = HeadlessUi::new(app());
    let mut driver = start(app());
    let close = |ours: f64, reference: f64| {
        ours == reference || (ours - reference).abs() <= 1e-12 * reference.abs().max(1.0)
    };
    for (n, &(typed, min, max, step)) in NUMBER_CASES.iter().enumerate() {
        let id = nth(&driver, WidgetKind::NumberInput, n);
        let shown = |driver: &Win32TestDriver| driver.snapshot(id).unwrap().text.unwrap();
        driver.perform(id, NativeAction::Focus);
        driver.perform(id, NativeAction::SetValue(typed)); // types, then Enter
        driver.pump(SETTLE);
        headless.commit_number(id, typed);
        let reference = headless.widget(id).value;
        assert_eq!(
            shown(&driver),
            format_number(reference),
            "typed {typed} into [{min}, {max}] step {step}"
        );
        assert_eq!(
            values_for(&driver.take_events(), id),
            vec![reference],
            "typed {typed} into [{min}, {max}] step {step}"
        );
        for up in [true, true, false, false, false] {
            let before: f64 = shown(&driver).parse().unwrap();
            driver.perform(id, NativeAction::Step(up));
            driver.pump(SETTLE);
            let now: f64 = shown(&driver).parse().unwrap();
            assert_eq!(
                now,
                step_number(before, step, if up { 1 } else { -1 }, min, max)
            );
            headless.spin(id, up);
            let reference = headless.widget(id).value;
            assert!(
                close(now, reference),
                "step {} from {before} ([{min}, {max}] step {step}): {now} vs {reference}",
                if up { "up" } else { "down" }
            );
            if now != reference {
                headless.commit_number(id, now); // continue from the denoised value
            }
        }
        driver.take_events();
    }
}

// ---- DPI changes -------------------------------------------------------------

/// A measurer that records the session's measurement DPI at every call
/// and otherwise measures like the headless heuristic.
struct DpiSpy {
    session_dpi: std::rc::Rc<std::cell::RefCell<Option<std::rc::Rc<std::cell::Cell<u32>>>>>,
    seen: std::rc::Rc<std::cell::RefCell<Vec<u32>>>,
}

impl aluminium_core::protocol::TextMeasurer for DpiSpy {
    fn measure(
        &self,
        text: &str,
        style: &aluminium_core::protocol::TextStyle,
        max_width: Option<f32>,
    ) -> aluminium_core::protocol::Size {
        let dpi = self.session_dpi.borrow().as_ref().map_or(0, |d| d.get());
        self.seen.borrow_mut().push(dpi);
        HeuristicMeasurer.measure(text, style, max_width)
    }
}

#[test]
fn a_dpi_change_publishes_the_new_dpi_before_the_nested_relayout() {
    let _serial = serial();
    let session_dpi = std::rc::Rc::new(std::cell::RefCell::new(None));
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let spy = DpiSpy {
        session_dpi: session_dpi.clone(),
        seen: seen.clone(),
    };
    let app = window(|| {
        Column::new()
            .padding(12.0)
            .gap(8.0)
            .child(Text::new("A label that wraps when the window is narrow enough").wrap())
            .child(Text::new("Another line"))
            .child(Button::new("A button"))
            .into()
    });
    let mut driver = Win32TestDriver::with_measurer(native(app), spy).expect("start the backend");
    driver.pump(SETTLE);
    *session_dpi.borrow_mut() = Some(driver.session().shared.kit.measure_dpi.clone());
    let top = {
        let st = driver.session().shared.shell_state();
        st.windows.values().next().expect("a top-level window").hwnd
    };
    let old_dpi = driver.session().shared.kit.measure_dpi.get();
    let new_dpi = old_dpi * 3 / 2;
    // The suggested rectangle doubles the pixel size, so the logical size
    // changes too (x2 pixels at x1.5 scale) and the nested WM_SIZE lays out.
    let mut rect = screen_rect(top);
    rect.right = rect.left + 2 * (rect.right - rect.left);
    rect.bottom = rect.top + 2 * (rect.bottom - rect.top);
    seen.borrow_mut().clear();
    // SAFETY: WM_DPICHANGED's lParam points at the suggested rectangle,
    // which outlives the synchronous send.
    unsafe {
        let dpis = (new_dpi as usize) << 16 | new_dpi as usize;
        SendMessageW(
            top,
            WM_DPICHANGED,
            Some(WPARAM(dpis)),
            Some(LPARAM(&rect as *const RECT as isize)),
        );
    }
    let seen = seen.borrow().clone();
    println!("DPI {old_dpi} -> {new_dpi}: measured at {seen:?}");
    assert!(!seen.is_empty(), "the resize did not re-measure anything");
    assert!(
        seen.iter().all(|dpi| *dpi == new_dpi),
        "measured at a stale DPI during the DPI change: {seen:?}"
    );
    drop(driver);
}

/// Counts the measurements of `text`, delegating to the headless measurer.
struct CountingMeasurer {
    text: &'static str,
    calls: std::rc::Rc<std::cell::Cell<u32>>,
}

impl aluminium_core::protocol::TextMeasurer for CountingMeasurer {
    fn measure(
        &self,
        text: &str,
        style: &aluminium_core::protocol::TextStyle,
        max_width: Option<f32>,
    ) -> aluminium_core::protocol::Size {
        if text == self.text {
            self.calls.set(self.calls.get() + 1);
        }
        aluminium_core::HeuristicMeasurer.measure(text, style, max_width)
    }
}

#[test]
fn a_dpi_change_while_the_core_is_busy_is_invalidated_afterwards() {
    let _serial = serial();
    let title = "dpi change mid-dispatch";
    let app = App::new().window(
        Window::new(title, move || {
            // The handler runs inside `handle_event`; the DPI change it
            // raises arrives while the core is busy.
            Column::new()
                .child(Text::new("measured at the old DPI"))
                .child(Button::new("Rescale").on_click(move || {
                    let title = super::util::wide(title);
                    // SAFETY: plain window-manager calls on this thread's
                    // window; the rectangle outlives the synchronous send.
                    unsafe {
                        let top = FindWindowW(
                            super::ALU_WINDOW_CLASS,
                            windows::core::PCWSTR(title.as_ptr()),
                        )
                        .expect("the window");
                        // Grow the window with the DPI, as Windows suggests,
                        // so its logical size stays the same: only the scale
                        // change can make the core measure again.
                        let mut rect = screen_rect(top);
                        rect.right = rect.left + (rect.right - rect.left) * 3 / 2;
                        rect.bottom = rect.top + (rect.bottom - rect.top) * 3 / 2;
                        let dpis = 144usize << 16 | 144;
                        SendMessageW(
                            top,
                            WM_DPICHANGED,
                            Some(WPARAM(dpis)),
                            Some(LPARAM(&rect as *const RECT as isize)),
                        );
                    }
                }))
                .into()
        })
        .size(300.0, 200.0),
    );
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let measurer = CountingMeasurer {
        text: "measured at the old DPI",
        calls: calls.clone(),
    };
    let mut driver = Win32TestDriver::with_measurer(native(app), measurer).expect("start");
    driver.pump(SETTLE);
    driver.take_events();
    let window = {
        let st = driver.session().shared.shell_state();
        WindowId(*st.windows.keys().next().expect("a top-level window"))
    };
    calls.set(0);
    let button = nth(&driver, WidgetKind::Button, 0);
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    let events = driver.take_events();
    assert!(
        events.contains(&Event::WindowScaleChanged { window, scale: 1.5 }),
        "the DPI change raised mid-dispatch never reached the core: {events:?}"
    );
    assert!(
        calls.get() > 0,
        "the core did not measure the text again at the new DPI"
    );
    assert!(driver.take_error().is_none());
}

// ---- session disposal ------------------------------------------------------

#[test]
fn dropping_a_driver_closes_its_windows_through_the_core() {
    let _serial = serial();
    use std::cell::Cell;
    use std::rc::Rc;
    let cleanups = Rc::new(Cell::new(0u32));
    let runs = Rc::new(Cell::new(0u32));
    // Lives outside the app, so only the window's scope ties the effect to
    // the window.
    let external = signal(0u32);
    let app = {
        let (cleanups, runs) = (cleanups.clone(), runs.clone());
        window(move || {
            let cleanups = cleanups.clone();
            on_cleanup(move || cleanups.set(cleanups.get() + 1));
            let runs = runs.clone();
            effect(move || {
                external.get();
                runs.set(runs.get() + 1);
            });
            Column::new().child(Text::new("Scoped")).into()
        })
    };
    let driver = start(app);
    assert_eq!(cleanups.get(), 0);
    let runs_before = runs.get();
    assert!(runs_before >= 1);
    drop(driver);
    assert_eq!(cleanups.get(), 1, "the window's cleanups did not run");
    external.set(1);
    assert_eq!(runs.get(), runs_before, "the window's effect outlived it");
}

#[test]
fn a_panicking_cleanup_in_one_window_does_not_keep_another_alive() {
    let _serial = serial();
    use std::cell::Cell;
    use std::rc::Rc;
    let cleanups = Rc::new(Cell::new(0u32));
    let runs = Rc::new(Cell::new(0u32));
    let external = signal(0u32);
    let app = {
        let (cleanups, runs) = (cleanups.clone(), runs.clone());
        App::new()
            .window(
                Window::new("First", || {
                    on_cleanup(|| panic!("cleanup exploded"));
                    Column::new().child(Text::new("First")).into()
                })
                .size(200.0, 100.0),
            )
            .window(
                Window::new("Second", move || {
                    let cleanups = cleanups.clone();
                    on_cleanup(move || cleanups.set(cleanups.get() + 1));
                    let runs = runs.clone();
                    effect(move || {
                        external.get();
                        runs.set(runs.get() + 1);
                    });
                    Column::new().child(Text::new("Second")).into()
                })
                .size(200.0, 100.0),
            )
    };
    let driver = start(app);
    let runs_before = runs.get();
    drop(driver); // window 1 closes first, and its cleanup panics
    assert_eq!(cleanups.get(), 1, "window 2 was not closed");
    external.set(1);
    assert_eq!(runs.get(), runs_before, "window 2's effect outlived it");
}

#[test]
fn a_panicking_handler_does_not_stop_drop_from_closing_windows() {
    let _serial = serial();
    use std::cell::Cell;
    use std::rc::Rc;
    let cleanups = Rc::new(Cell::new(0u32));
    let app = {
        let cleanups = cleanups.clone();
        window(move || {
            let cleanups = cleanups.clone();
            on_cleanup(move || cleanups.set(cleanups.get() + 1));
            Column::new()
                .child(Button::new("Boom").on_click(|| panic!("handler exploded")))
                .into()
        })
    };
    let mut driver = start(app);
    let button = nth(&driver, WidgetKind::Button, 0);
    driver.perform(button, NativeAction::Click); // panics inside dispatch
    driver.pump(SETTLE);
    assert!(driver.take_error().is_some());
    assert!(
        !driver.session().shared.dispatching.get(),
        "the panic left the core marked as mid-dispatch"
    );
    drop(driver);
    assert_eq!(cleanups.get(), 1, "drop skipped the core's close path");
}

#[test]
fn repeated_driver_sessions_do_not_leak_gdi_objects() {
    let _serial = serial();
    fn app() -> App {
        window(|| {
            Column::new()
                .padding(8.0)
                .gap(8.0)
                .children((0..4u8).map(|i| {
                    View::from(
                        Surface::new()
                            .background(Rgba::rgb(200, 210 + i * 10, 230))
                            .border_width(1.0)
                            .padding(4.0)
                            .child(Text::new(format!("Surface {i}"))),
                    )
                }))
                .into()
        })
    }
    let gdi_objects = || {
        // SAFETY: plain queries on this process.
        unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) }
    };
    // Warm up process-wide caches (theme data, stock fonts, ...).
    for _ in 0..2 {
        drop(start(app()));
    }
    let before = gdi_objects();
    for _ in 0..3 {
        drop(start(app()));
    }
    let after = gdi_objects();
    println!("GDI objects: {before} before, {after} after three sessions");
    assert!(after <= before, "GDI objects grew from {before} to {after}");
}

// ---- the activation context --------------------------------------------------

/// This thread's active activation context (null when none is active).
fn current_actctx() -> HANDLE {
    let mut handle = HANDLE::default();
    // SAFETY: handle is valid for writes; the reference GetCurrentActCtx
    // adds is released straight away (only the value is compared).
    unsafe {
        GetCurrentActCtx(&mut handle).expect("GetCurrentActCtx");
        if !handle.is_invalid() && !handle.0.is_null() {
            ReleaseActCtx(handle);
        }
    }
    handle
}

/// The cue banner a native EDIT reports.
fn cue_banner(edit: HWND) -> Option<String> {
    let mut buf = [0u16; 64];
    // SAFETY: the buffer outlives the call; its length is passed.
    let ok = unsafe {
        SendMessageW(
            edit,
            EM_GETCUEBANNER,
            Some(WPARAM(buf.as_mut_ptr() as usize)),
            Some(LPARAM(buf.len() as isize)),
        )
    };
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    (ok.0 != 0).then(|| String::from_utf16_lossy(&buf[..len]))
}

#[test]
fn overlapping_sessions_can_end_in_creation_order() {
    let _serial = serial();
    let base = current_actctx();
    let first = start(window(|| Column::new().child(Text::new("First")).into()));
    let reveal = signal(false);
    let mut second = start(window(move || {
        Column::new()
            .padding(12.0)
            .child(Button::new("Reveal").on_click(move || reveal.set(true)))
            .child(show(
                move || reveal.get(),
                || TextInput::new().placeholder("Late").into(),
            ))
            .into()
    }));
    let ours = VisualStyles::thread_context().expect("an activation context");
    assert_eq!(current_actctx(), ours);

    // Not reverse creation order: the first session ends while the second
    // is still running.
    drop(first);
    assert_eq!(
        current_actctx(),
        ours,
        "the second session lost visual styles"
    );
    // The second session still works, and controls it creates now are
    // comctl32 v6 controls (EM_GETCUEBANNER only exists there).
    let button = nth(&second, WidgetKind::Button, 0);
    second.perform(button, NativeAction::Click);
    second.pump(SETTLE);
    assert!(second
        .take_events()
        .contains(&Event::Clicked { id: button }));
    let late = second.hwnd(nth(&second, WidgetKind::TextInput, 0)).unwrap();
    assert_eq!(cue_banner(late).as_deref(), Some("Late"));

    drop(second);
    assert_eq!(current_actctx(), base, "the activation was not undone");
    assert!(VisualStyles::thread_context().is_none());
}

/// A context that the program around us activated, with a class of its own.
struct CallersContext {
    handle: HANDLE,
    cookie: usize,
    folder: std::path::PathBuf,
}

impl CallersContext {
    /// `more` is put into the manifest beside the class.
    fn activate(name: &str, more: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("alu-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("caller.dll"), "").unwrap();
        let manifest = folder.join("caller.manifest");
        std::fs::write(
            &manifest,
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <file name="caller.dll">
    <activatableClass xmlns="urn:schemas-microsoft-com:winrt.v1" name="Caller.Class" threadingModel="both"/>
  </file>{more}
</assembly>"#
            ),
        )
        .unwrap();
        let source = super::util::wide(manifest.to_str().unwrap());
        let context = ACTCTXW {
            cbSize: size_of::<ACTCTXW>() as u32,
            lpSource: windows::core::PCWSTR(source.as_ptr()),
            ..Default::default()
        };
        let mut cookie = 0;
        // SAFETY: the string outlives the call; undone in `drop`.
        let handle = unsafe {
            let handle = CreateActCtxW(&context).expect("CreateActCtxW");
            ActivateActCtx(Some(handle), &mut cookie).expect("ActivateActCtx");
            handle
        };
        Self {
            handle,
            cookie,
            folder,
        }
    }

    /// Whether Windows finds the class where this is asked.
    fn is_found() -> bool {
        // ACTIVATION_CONTEXT_SECTION_WINRT_ACTIVATABLE_CLASSES
        super::comctl::context_with(12, windows::core::w!("Caller.Class")).is_some()
    }
}

impl Drop for CallersContext {
    fn drop(&mut self) {
        // SAFETY: activated by `activate` on this thread.
        unsafe {
            let _ = DeactivateActCtx(0, self.cookie);
            ReleaseActCtx(self.handle);
        }
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn cue_banner_of_a_session() -> (Win32TestDriver, Option<String>) {
    let app = window(|| TextInput::new().placeholder("Cue").into());
    let driver = start(app);
    let field = driver.hwnd(nth(&driver, WidgetKind::TextInput, 0)).unwrap();
    (driver, cue_banner(field))
}

/// Windows looks into the topmost context alone. Ours over the caller's would
/// hide the caller's classes, WinUI's for one.
#[test]
fn a_callers_context_with_comctl32_v6_stays_in_force() {
    let _serial = serial();
    let base = current_actctx();
    let caller = CallersContext::activate(
        "context-v6",
        r#"<dependency><dependentAssembly><assemblyIdentity type="win32"
  name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*"
  publicKeyToken="6595b64144ccf1df" language="*"/></dependentAssembly></dependency>"#,
    );
    assert!(CallersContext::is_found(), "the test's own manifest");
    // Twice: the first session's end leaves the caller's context whole.
    for _ in 0..2 {
        let (driver, cue) = cue_banner_of_a_session();
        assert_eq!(current_actctx(), caller.handle);
        assert!(CallersContext::is_found(), "the session hides the class");
        assert_eq!(cue.as_deref(), Some("Cue"), "not a control of v6");
        drop(driver);
        assert_eq!(current_actctx(), caller.handle);
        assert!(CallersContext::is_found());
    }
    drop(caller);
    assert_eq!(current_actctx(), base);
    assert!(!CallersContext::is_found());
}

/// Without comctl32 6.0 in the caller's, the controls need ours.
#[test]
fn a_callers_context_without_comctl32_v6_gets_ours_over_it() {
    let _serial = serial();
    let caller = CallersContext::activate("context-plain", "");
    let (driver, cue) = cue_banner_of_a_session();
    assert_ne!(current_actctx(), caller.handle);
    assert_eq!(cue.as_deref(), Some("Cue"), "not a control of v6");
    drop(driver);
    assert_eq!(current_actctx(), caller.handle);
    assert!(CallersContext::is_found());
}

// ---- the host's message queue ---------------------------------------------

/// A message-only window standing in for a host's own UI on this thread.
struct HostWindow(HWND);

impl HostWindow {
    fn new() -> Self {
        // SAFETY: STATIC is a system class; the window is destroyed in Drop.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                windows::core::w!("STATIC"),
                windows::core::PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .expect("host window");
        HostWindow(hwnd)
    }

    fn post(&self, tag: usize) {
        // SAFETY: posting to a live window of this thread.
        unsafe { PostMessageW(Some(self.0), WM_APP + 7, WPARAM(tag), LPARAM(0)) }.expect("post");
    }

    /// Remove and return the tags of this window's pending `WM_APP + 7`s.
    fn take_posted(&self) -> Vec<usize> {
        let mut tags = Vec::new();
        let mut msg = MSG::default();
        // SAFETY: msg is valid for writes; filtered to this window and
        // message.
        while unsafe { PeekMessageW(&mut msg, Some(self.0), WM_APP + 7, WM_APP + 7, PM_REMOVE) }
            .as_bool()
        {
            tags.push(msg.wParam.0);
        }
        tags
    }
}

impl Drop for HostWindow {
    fn drop(&mut self) {
        // SAFETY: our own live window.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

#[test]
fn dropping_a_driver_leaves_the_hosts_queued_messages_alone() {
    let _serial = serial();
    let host = HostWindow::new();
    let driver = start(window(|| Column::new().child(Text::new("Guest")).into()));
    host.post(1);
    drop(driver);
    assert_eq!(
        host.take_posted(),
        vec![1],
        "the host's message was drained"
    );
}

#[test]
fn an_app_quitting_under_the_driver_posts_no_quit_into_the_host_queue() {
    let _serial = serial();
    let host = HostWindow::new();
    let mut driver = start(window(|| Column::new().child(Text::new("Guest")).into()));
    let top = {
        let st = driver.session().shared.shell_state();
        st.windows.values().next().expect("a top-level window").hwnd
    };
    // The user closes the last window: the core quits.
    // SAFETY: a message to this thread's own live window.
    unsafe {
        SendMessageW(top, WM_CLOSE, None, None);
    }
    driver.pump(SETTLE);
    assert!(driver.is_stopped());
    host.post(2);
    drop(driver);
    assert_eq!(host.take_posted(), vec![2]);
    assert_eq!(take_quit(), None, "a stale WM_QUIT was left behind");
}

#[test]
fn run_removes_only_its_own_quit_message() {
    let _serial = serial();
    let host = HostWindow::new();
    let host_raw = host.0 .0 as isize;
    let title = "run-mode quit test";
    let app = App::new().window(
        Window::new(title, move || {
            // Once running: close the window (the core quits; the backend
            // posts no WM_QUIT) and queue a host message behind the close.
            interval(50, move || {
                let title = super::util::wide(title);
                // SAFETY: plain window-manager calls on this thread's
                // windows.
                unsafe {
                    if let Ok(top) = FindWindowW(
                        super::ALU_WINDOW_CLASS,
                        windows::core::PCWSTR(title.as_ptr()),
                    ) {
                        let _ = PostMessageW(Some(top), WM_CLOSE, WPARAM(0), LPARAM(0));
                        let _ = PostMessageW(
                            Some(HWND(host_raw as *mut _)),
                            WM_APP + 7,
                            WPARAM(3),
                            LPARAM(0),
                        );
                    }
                }
            })
            .detach();
            Column::new().child(Text::new("Quitting")).into()
        })
        .size(200.0, 100.0),
    );
    super::run(aluminium_core::UiCore::new(app)).expect("run");
    // The host's message first: looking for a WM_QUIT takes what is before it.
    let posted = host.take_posted();
    assert_eq!(take_quit(), None, "run() left its WM_QUIT behind");
    assert!(
        posted.contains(&3),
        "the host's message was drained: {posted:?}"
    );
}

/// Post `WM_CLOSE` to the Aluminium window titled `title`, if it exists.
fn close_window_titled(title: &str) {
    let title = super::util::wide(title);
    // SAFETY: plain window-manager calls on this thread's windows.
    unsafe {
        if let Ok(top) = FindWindowW(
            super::ALU_WINDOW_CLASS,
            windows::core::PCWSTR(title.as_ptr()),
        ) {
            let _ = PostMessageW(Some(top), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

#[test]
fn another_session_closing_its_last_window_does_not_end_run() {
    let _serial = serial();
    use std::cell::Cell;
    use std::rc::Rc;
    // Session A: a driver whose only window the running app closes.
    let mut a = start(window(|| Column::new().child(Text::new("A")).into()));
    let a_top = {
        let st = a.session().shared.shell_state();
        st.windows.values().next().expect("A's window").hwnd.0 as isize
    };
    // Session B: run() on the same thread. Tick 1 closes A's last window
    // (A's core quits); B closes its own window on tick 10.
    const TICKS: u32 = 10;
    let title = "session isolation: run";
    let ticks = Rc::new(Cell::new(0u32));
    let app = {
        let ticks = ticks.clone();
        App::new().window(
            Window::new(title, move || {
                let ticks = ticks.clone();
                interval(30, move || {
                    ticks.set(ticks.get() + 1);
                    if ticks.get() == 1 {
                        // SAFETY: a message to this thread's own window.
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(a_top as *mut _)),
                                WM_CLOSE,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                    if ticks.get() == TICKS {
                        close_window_titled(title);
                    }
                })
                .detach();
                Column::new().child(Text::new("B")).into()
            })
            .size(200.0, 100.0),
        )
    };
    super::run(aluminium_core::UiCore::new(app)).expect("run");
    assert!(a.is_stopped(), "A's window was not closed");
    assert!(
        ticks.get() >= TICKS,
        "A quitting ended B's run() after {} of {TICKS} ticks",
        ticks.get()
    );
    assert_eq!(take_quit(), None, "a stale WM_QUIT was left behind");
    assert!(a.take_error().is_none());
}

/// Drivers A (a button whose handler panics) and B (a text input bound to
/// a signal, and a label showing it), with A's handler already panicked.
fn panicked_a_and_live_b() -> (Win32TestDriver, Win32TestDriver) {
    let mut a = start(window(|| {
        Column::new()
            .child(Button::new("Boom").on_click(|| panic!("handler exploded in A")))
            .into()
    }));
    let typed = signal(String::new());
    let b = start(window(move || {
        Column::new()
            .child(TextInput::new().bind(typed))
            .child(Text::dynamic(move || format!("typed {}", typed.get())))
            .into()
    }));
    let boom = nth(&a, WidgetKind::Button, 0);
    a.perform(boom, NativeAction::Click); // panics in A's window procedure
    (a, b)
}

/// What the backend guarantees about another session on the thread after
/// a caught panic. Whether B's UI still updates is not guaranteed yet (see
/// the ignored test below).
#[test]
fn a_panic_in_one_driver_does_not_stop_another() {
    let _serial = serial();
    let (mut a, mut b) = panicked_a_and_live_b();
    // B looks first: A's panic is neither B's to report nor B's to stop for.
    assert!(!b.is_stopped(), "B stopped for A's panic");
    assert!(b.take_error().is_none(), "B reported A's panic");
    assert!(a.is_stopped(), "A did not stop");
    let error = a.take_error().expect("A's panic was lost").to_string();
    assert!(error.contains("handler exploded in A"), "{error}");
    // B's procedures still deliver its events to its core.
    let input = nth(&b, WidgetKind::TextInput, 0);
    b.take_events();
    b.perform(input, NativeAction::SetText("still alive".into()));
    b.pump(SETTLE);
    assert!(!b.is_stopped(), "B stopped for A's panic");
    assert!(b.take_error().is_none());
    let events = b.take_events();
    assert!(
        events.contains(&Event::TextChanged {
            id: input,
            text: "still alive".into()
        }),
        "B's events stopped reaching its core: {events:?}"
    );
}

/// After A's panic, B's UI still updates: the core restores its
/// thread-local reactive batch depth when A's handler unwinds, so B's
/// effects run.
#[test]
fn another_drivers_ui_still_updates_after_a_panic() {
    let _serial = serial();
    let (a, mut b) = panicked_a_and_live_b();
    assert!(a.is_stopped());
    let input = nth(&b, WidgetKind::TextInput, 0);
    let label = nth(&b, WidgetKind::Label, 0);
    b.perform(input, NativeAction::SetText("still alive".into()));
    b.pump(SETTLE);
    assert_eq!(
        b.snapshot(label).and_then(|s| s.text).as_deref(),
        Some("typed still alive"),
        "B's label stopped updating after A's panic"
    );
}

#[test]
fn the_driver_hands_a_hosts_quit_back_with_its_exit_code() {
    let _serial = serial();
    let mut driver = start(window(|| Column::new().child(Text::new("Guest")).into()));
    // SAFETY: posts WM_QUIT to this thread's queue; removed below.
    unsafe { PostQuitMessage(42) };
    driver.pump(SETTLE);
    let mut msg = MSG::default();
    // SAFETY: msg is valid for writes; the range admits WM_QUIT only.
    let found = unsafe { PeekMessageW(&mut msg, None, WM_QUIT, WM_QUIT, PM_REMOVE) }.as_bool();
    assert!(found, "the host's WM_QUIT was swallowed");
    assert_eq!(msg.wParam.0, 42, "the host's exit code changed");
    assert!(!driver.is_stopped(), "the host's quit stopped the driver");
}

#[test]
fn run_ends_on_a_hosts_quit_and_hands_it_back_with_its_exit_code() {
    let _serial = serial();
    let app = App::new().window(
        Window::new("host quit test", || {
            interval(30, || {
                // SAFETY: posts WM_QUIT to this thread's queue.
                unsafe { PostQuitMessage(42) };
            })
            .detach();
            Column::new().child(Text::new("Running")).into()
        })
        .size(200.0, 100.0),
    );
    super::run(aluminium_core::UiCore::new(app)).expect("run");
    assert_eq!(take_quit(), Some(42), "the host's WM_QUIT was lost");
}

/// The exit code of the thread's pending `WM_QUIT`, reached as a host's own
/// loop reaches it: by taking what is before it. `WM_QUIT` is not in the
/// queue; Windows makes it once the thread has no posted message left, even
/// for a peek that asks for nothing else. A window that was in front leaves
/// some.
fn take_quit() -> Option<usize> {
    let mut msg = MSG::default();
    // SAFETY: msg is valid for writes, and dispatched as received.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                return Some(msg.wParam.0);
            }
            DispatchMessageW(&msg);
        }
    }
    None
}

/// Abort the test binary if the returned sender is not dropped within
/// `secs`: a regression that keeps `run()` alive must fail in bounded time.
fn watchdog(secs: u64) -> std::sync::mpsc::Sender<()> {
    let (done, finished) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if finished
            .recv_timeout(Duration::from_secs(secs))
            .is_err_and(|e| e == std::sync::mpsc::RecvTimeoutError::Timeout)
        {
            eprintln!("run() did not return within {secs} s");
            std::process::abort();
        }
    });
    done
}

/// `SendMessageW(WM_CLOSE)` to the Aluminium window titled `title`.
fn close_window_titled_now(title: &str) {
    let title = super::util::wide(title);
    // SAFETY: plain window-manager calls on this thread's windows.
    unsafe {
        if let Ok(top) = FindWindowW(
            super::ALU_WINDOW_CLASS,
            windows::core::PCWSTR(title.as_ptr()),
        ) {
            SendMessageW(top, WM_CLOSE, None, None);
        }
    }
}

#[test]
fn a_hosts_quit_survives_the_last_window_closing_right_after_it() {
    let _serial = serial();
    let _watchdog = watchdog(60);
    let title = "host quit, then close";
    let app = App::new().window(
        Window::new(title, move || {
            // A host callback: quit, then synchronously close Aluminium's
            // last window (its core quits too).
            interval(30, move || {
                // SAFETY: posts WM_QUIT to this thread's queue.
                unsafe { PostQuitMessage(42) };
                close_window_titled_now(title);
            })
            .detach();
            Column::new().child(Text::new("Running")).into()
        })
        .size(200.0, 100.0),
    );
    super::run(aluminium_core::UiCore::new(app)).expect("run");
    assert_eq!(take_quit(), Some(42), "the host's WM_QUIT was lost");
}

#[test]
fn a_hosts_quit_with_any_exit_code_is_handed_back_untouched() {
    let _serial = serial();
    let _watchdog = watchdog(60);
    // 0x41000001 was the backend's own quit tag for session 1.
    for code in [0x4100_0001_i32, 0, -1] {
        let app = App::new().window(
            Window::new("host quit code", move || {
                interval(30, move || {
                    // SAFETY: posts WM_QUIT to this thread's queue.
                    unsafe { PostQuitMessage(code) };
                })
                .detach();
                Column::new().child(Text::new("Running")).into()
            })
            .size(200.0, 100.0),
        );
        super::run(aluminium_core::UiCore::new(app)).expect("run");
        assert_eq!(
            take_quit().map(|wparam| wparam as u32 as i32),
            Some(code),
            "the host's WM_QUIT with code {code:#x} was not handed back"
        );
    }
}

/// An app whose window ticks every 30 ms. On each tick, `on_tick` gets the
/// tick number.
fn ticking_app(title: &'static str, on_tick: impl Fn(u32) + 'static) -> App {
    use std::cell::Cell;
    use std::rc::Rc;
    let on_tick = Rc::new(on_tick);
    App::new().window(
        Window::new(title, move || {
            let on_tick = on_tick.clone();
            let ticks = Rc::new(Cell::new(0u32));
            interval(30, move || {
                ticks.set(ticks.get() + 1);
                on_tick(ticks.get());
            })
            .detach();
            Column::new().child(Text::new(title)).into()
        })
        .size(200.0, 100.0),
    )
}

#[test]
fn a_nested_run_ending_does_not_end_the_outer_run() {
    let _serial = serial();
    use std::cell::Cell;
    use std::rc::Rc;
    let _watchdog = watchdog(60);
    let outer_ticks = Rc::new(Cell::new(0u32));
    let inner_ticks = Rc::new(Cell::new(0u32));
    let app = {
        let (outer_ticks, inner_ticks) = (outer_ticks.clone(), inner_ticks.clone());
        ticking_app("outer run", move |tick| {
            outer_ticks.set(tick);
            if tick == 1 {
                // A modal app run from an event handler; it closes its own
                // window on its third tick.
                let inner_ticks = inner_ticks.clone();
                let inner = ticking_app("inner run", move |tick| {
                    inner_ticks.set(tick);
                    if tick == 3 {
                        close_window_titled("inner run");
                    }
                });
                super::run(aluminium_core::UiCore::new(inner)).expect("inner run");
            }
            if tick == 5 {
                close_window_titled("outer run");
            }
        })
    };
    super::run(aluminium_core::UiCore::new(app)).expect("outer run");
    assert_eq!(inner_ticks.get(), 3, "the inner run ended early");
    assert!(
        outer_ticks.get() >= 5,
        "the inner run's end stopped the outer run after {} ticks",
        outer_ticks.get()
    );
    assert_eq!(take_quit(), None, "a WM_QUIT was left behind");
}

#[test]
fn a_hosts_quit_ends_nested_runs_and_reaches_the_host() {
    let _serial = serial();
    use std::cell::Cell;
    use std::rc::Rc;
    let _watchdog = watchdog(60);
    let inner_returned = Rc::new(Cell::new(false));
    let app = {
        let inner_returned = inner_returned.clone();
        ticking_app("outer run, host quit", move |tick| {
            if tick == 1 {
                let inner = ticking_app("inner run, host quit", |tick| {
                    if tick == 2 {
                        // SAFETY: posts WM_QUIT to this thread's queue.
                        unsafe { PostQuitMessage(42) };
                    }
                });
                super::run(aluminium_core::UiCore::new(inner)).expect("inner run");
                inner_returned.set(true);
            }
        })
    };
    super::run(aluminium_core::UiCore::new(app)).expect("outer run");
    assert!(inner_returned.get(), "the inner run did not return");
    assert_eq!(
        take_quit(),
        Some(42),
        "the host's WM_QUIT did not come out of both runs"
    );
}

#[test]
fn a_hosts_quit_reaches_the_host_with_two_sessions_on_the_thread() {
    let _serial = serial();
    use std::cell::Cell;
    use std::rc::Rc;
    let _watchdog = watchdog(60);
    // Session A: a driver whose only window the running app closes.
    let mut a = start(window(|| Column::new().child(Text::new("A")).into()));
    let a_top = {
        let st = a.session().shared.shell_state();
        st.windows.values().next().expect("A's window").hwnd.0 as isize
    };
    // Session B: run(). Tick 1 closes A's last window, tick 3 is the
    // host's quit.
    let ticks = Rc::new(Cell::new(0u32));
    let app = {
        let ticks = ticks.clone();
        ticking_app("two sessions, host quit", move |tick| {
            ticks.set(tick);
            match tick {
                // SAFETY: a message to this thread's own window.
                1 => unsafe {
                    SendMessageW(HWND(a_top as *mut _), WM_CLOSE, None, None);
                },
                // SAFETY: posts WM_QUIT to this thread's queue.
                3 => unsafe { PostQuitMessage(42) },
                _ => {}
            }
        })
    };
    super::run(aluminium_core::UiCore::new(app)).expect("run");
    assert!(a.is_stopped(), "A's window was not closed");
    assert!(ticks.get() >= 3, "A's quit ended B's run()");
    assert_eq!(take_quit(), Some(42), "the host's WM_QUIT was lost");
    assert!(a.take_error().is_none());
}

#[test]
fn pump_returns_by_its_deadline_while_a_slow_timer_keeps_the_queue_busy() {
    let _serial = serial();
    // Without the fix this test hangs forever; fail it in bounded time.
    let (done, finished) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if finished
            .recv_timeout(Duration::from_secs(60))
            .is_err_and(|e| e == std::sync::mpsc::RecvTimeoutError::Timeout)
        {
            eprintln!("pump ran past its deadline for 60 s");
            std::process::abort();
        }
    });
    let mut driver = start(window(|| {
        // Every tick takes longer than the interval, so another WM_TIMER is
        // always ready when the handler returns.
        interval(10, || std::thread::sleep(Duration::from_millis(25))).detach();
        Column::new().child(Text::new("Busy")).into()
    }));
    let started = std::time::Instant::now();
    driver.pump(Duration::from_millis(200));
    let took = started.elapsed();
    let _ = done.send(());
    assert!(took < Duration::from_secs(2), "pump(200 ms) took {took:?}");
}

/// `Win32TestDriver::hold_timers`: no tick reaches the app while they are
/// held, and they tick again after.
#[test]
fn the_driver_holds_the_cores_timers() {
    let _serial = serial();
    let ticks = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = ticks.clone();
    let mut driver = start(window(move || {
        let counted = counted.clone();
        interval(20, move || counted.set(counted.get() + 1)).detach();
        Column::new().child(Text::new("Ticks")).into()
    }));
    let pump_for = |driver: &mut Win32TestDriver, ms, done: &dyn Fn() -> bool| {
        let until = std::time::Instant::now() + Duration::from_millis(ms);
        while !done() && std::time::Instant::now() < until {
            driver.pump(Duration::from_millis(10));
        }
        done()
    };
    assert!(pump_for(&mut driver, 10_000, &|| ticks.get() > 0), "a tick");
    driver.hold_timers(true);
    let held = ticks.get();
    pump_for(&mut driver, 300, &|| false);
    assert_eq!(ticks.get(), held, "a held timer ticked");
    driver.hold_timers(false);
    assert!(
        pump_for(&mut driver, 10_000, &|| ticks.get() > held),
        "a tick after the hold"
    );
}

// ---- panics ----------------------------------------------------------------

#[test]
fn a_panic_in_an_event_handler_stops_the_loop_with_an_error() {
    let _serial = serial();
    let mut driver = start(window(|| {
        Column::new()
            .padding(12.0)
            .child(Button::new("Boom").on_click(|| panic!("handler exploded")))
            .into()
    }));
    let button = nth(&driver, WidgetKind::Button, 0);
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    assert!(driver.is_stopped());
    let error = driver.take_error().expect("an error");
    let text = error.to_string();
    assert!(text.contains("handler exploded"), "{text}");
}

// ---- acceptance: driver snapshots equal headless ---------------------------

fn form() -> App {
    App::new().window(
        Window::new("Form", || {
            let email = signal(String::new());
            let password = signal(String::new());
            let submitted = signal(0u32);
            let remember = signal(false);
            let clicks = signal(0u32);
            let plan = signal(0usize);
            let size = signal(1usize);
            let volume = signal(0.25f64);
            let quantity = signal(0.0f64);
            let notify = signal(true);
            let notes = signal(String::new());
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::new("Sign in").bold())
                .child(TextInput::new().placeholder("Email").bind(email))
                .child(
                    SecureInput::new()
                        .placeholder("Password")
                        .bind(password)
                        .on_submit(move || submitted.update(|n| *n += 1)),
                )
                .child(Text::dynamic(move || {
                    format!("submitted {}", submitted.get())
                }))
                .child(Checkbox::new("Remember me").bind(remember))
                .child(
                    Surface::new()
                        .background(Rgba::rgb(230, 236, 245))
                        .border_width(1.0)
                        .padding(8.0)
                        .child(
                            Row::new()
                                .gap(8.0)
                                .child(
                                    Button::new("Continue")
                                        .on_click(move || clicks.update(|n| *n += 1)),
                                )
                                .child(Text::dynamic(move || format!("clicks {}", clicks.get())))
                                .child(Switch::new().bind(notify)),
                        ),
                )
                .child(Select::new(["Free", "Pro", "Team"]).bind(plan))
                .child(RadioGroup::new(["Small", "Medium", "Large"]).bind(size))
                .child(Slider::new(0.0, 1.0).bind(volume))
                .child(NumberInput::new(0.0, 10.0).step(0.1).bind(quantity))
                .child(ProgressBar::new().value(move || volume.get()))
                .child(Divider::new())
                .child(TextArea::new().bind(notes).height(60.0))
                .into()
        })
        .size(480.0, 720.0),
    )
}

/// Every difference between a native and a headless snapshot of `id`.
fn differences(id: WidgetId, native: &WidgetSnapshot, headless: &WidgetSnapshot) -> Vec<String> {
    const FRAME_TOLERANCE: f32 = 0.5 + 1e-3;
    let kind = headless.kind;
    let mut out = Vec::new();
    if native.kind != headless.kind {
        out.push(format!(
            "{id:?} kind: native {:?} vs headless {kind:?}",
            native.kind
        ));
    }
    let (n, h) = (native.frame, headless.frame);
    for (what, a, b) in [
        ("x", n.x, h.x),
        ("y", n.y, h.y),
        ("width", n.width, h.width),
        ("height", n.height, h.height),
    ] {
        if (a - b).abs() > FRAME_TOLERANCE {
            out.push(format!(
                "{id:?} {kind:?} frame {what}: native {a} vs headless {b} ({n:?} vs {h:?})"
            ));
        }
    }
    if native.text != headless.text {
        out.push(format!(
            "{id:?} {kind:?} text: native {:?} vs headless {:?}",
            native.text, headless.text
        ));
    }
    if native.checked != headless.checked {
        out.push(format!(
            "{id:?} {kind:?} checked: native {:?} vs headless {:?}",
            native.checked, headless.checked
        ));
    }
    if native.selected != headless.selected {
        out.push(format!(
            "{id:?} {kind:?} selected: native {:?} vs headless {:?}",
            native.selected, headless.selected
        ));
    }
    if native.focused != headless.focused {
        out.push(format!(
            "{id:?} {kind:?} focused: native {} vs expected {}",
            native.focused, headless.focused
        ));
    }
    if native.enabled != headless.enabled {
        out.push(format!(
            "{id:?} {kind:?} enabled: native {} vs headless {}",
            native.enabled, headless.enabled
        ));
    }
    // Trackbars and progress bars hold integer ticks.
    let tolerance = match kind {
        WidgetKind::Slider => 1.0 / super::SLIDER_TICKS,
        WidgetKind::ProgressBar => 1.0 / super::PROGRESS_TICKS,
        _ => 1e-9,
    };
    let values_match = match (native.value, headless.value) {
        (Some(a), Some(b)) => (a - b).abs() <= tolerance,
        (a, b) => a == b,
    };
    if !values_match {
        out.push(format!(
            "{id:?} {kind:?} value: native {:?} vs headless {:?}",
            native.value, headless.value
        ));
    }
    out
}

/// The headless backend's view of a widget, in [`WidgetSnapshot`] terms
/// (the fields the Win32 driver reports for that kind), with focus from
/// the headless focus model.
fn headless_snapshot(ui: &HeadlessUi, id: WidgetId) -> WidgetSnapshot {
    let w = ui.widget(id);
    let mut s = WidgetSnapshot::new(w.kind, w.frame);
    s.enabled = w.enabled;
    s.focused = ui.focused() == Some(id);
    s.a11y_label = w.a11y_label.clone().filter(|label| !label.is_empty());
    use WidgetKind as K;
    match w.kind {
        K::Label | K::Button | K::TextInput | K::SecureInput | K::TextArea => {
            s.text = Some(w.text.clone());
        }
        K::Checkbox => {
            s.text = Some(w.text.clone());
            s.checked = Some(w.checked);
        }
        K::Switch => s.checked = Some(w.checked),
        K::Slider | K::ProgressBar => s.value = Some(w.value),
        K::NumberInput => {
            s.value = Some(w.value);
            s.text = Some(crate::logic::format_number(w.value));
        }
        K::Select | K::RadioGroup => s.selected = Some(w.selected),
        _ => {}
    }
    s
}

#[test]
fn frames_at_a_fractional_scale_equal_headless_exactly() {
    let _serial = serial();
    // As the conformance scenario lays out: at 1.5, a 28 px tall label at
    // 23 px is 15.333333 + 18.666668 pt in the core's f32 edges, where 28
    // px converted on its own is 18.666666.
    let app = || {
        window(|| {
            Column::new()
                .padding(15.0)
                .gap(7.0)
                .child(Text::new("Scaled"))
                .child(Button::new("Snap"))
                .into()
        })
    };
    let mut headless = HeadlessUi::new(app());
    let mut driver = Win32TestDriver::with_measurer(native(app()), HeuristicMeasurer)
        .expect("start the backend");
    driver.pump(SETTLE);
    headless.set_scale(WindowId(1), 1.5);
    driver.simulate_scale(WindowId(1), 1.5).unwrap();
    driver.pump(SETTLE);
    for kind in [WidgetKind::Label, WidgetKind::Button] {
        let id = nth(&driver, kind, 0);
        assert_eq!(
            driver.snapshot(id).unwrap().frame,
            headless.snapshot(id).unwrap().frame,
            "{kind:?}"
        );
    }
}

#[test]
fn driver_snapshots_for_the_scripted_form_equal_headless() {
    let _serial = serial();
    let mut headless = HeadlessUi::new(form());
    let mut driver = Win32TestDriver::with_measurer(native(form()), HeuristicMeasurer)
        .expect("start the backend");
    driver.pump(SETTLE);

    let find = |kind: WidgetKind, n: usize| -> WidgetId {
        let mut ids: Vec<WidgetId> = headless
            .widgets
            .iter()
            .filter(|(_, w)| w.kind == kind)
            .map(|(id, _)| *id)
            .collect();
        ids.sort();
        ids[n]
    };
    let email = find(WidgetKind::TextInput, 0);
    let password = find(WidgetKind::SecureInput, 0);
    let remember = find(WidgetKind::Checkbox, 0);
    let button = find(WidgetKind::Button, 0);
    let switch = find(WidgetKind::Switch, 0);
    let select = find(WidgetKind::Select, 0);
    let radio = find(WidgetKind::RadioGroup, 0);
    let slider = find(WidgetKind::Slider, 0);
    let number = find(WidgetKind::NumberInput, 0);
    let notes = find(WidgetKind::TextArea, 0);

    // The same script on both backends.
    headless.type_text(email, "ada@example.com");
    driver.perform(email, NativeAction::SetText("ada@example.com".into()));
    headless.type_text(password, "hunter2");
    driver.perform(password, NativeAction::SetText("hunter2".into()));
    headless.focus(password);
    headless.submit(password);
    driver.perform(password, NativeAction::Focus);
    driver.perform(password, NativeAction::Submit);
    driver.pump(SETTLE);
    headless.toggle("Remember me");
    driver.perform(remember, NativeAction::Toggle);
    headless.click_id(button);
    driver.perform(button, NativeAction::Click);
    headless.flip(switch);
    driver.perform(switch, NativeAction::Toggle);
    headless.select(select, 2);
    driver.perform(select, NativeAction::Select(2));
    headless.select(radio, 0);
    driver.perform(radio, NativeAction::Select(0));
    headless.set_slider(slider, 0.5);
    driver.perform(slider, NativeAction::SetValue(0.5));
    headless.commit_number(number, 2.5);
    driver.perform(number, NativeAction::SetValue(2.5));
    driver.pump(SETTLE);
    headless.focus(number);
    headless.spin(number, true);
    driver.perform(number, NativeAction::Focus);
    driver.perform(number, NativeAction::Step(true));
    driver.pump(SETTLE);
    headless.type_text(notes, "first line\nsecond line");
    driver.perform(
        notes,
        NativeAction::SetText("first line\nsecond line".into()),
    );
    driver.pump(SETTLE);
    assert!(driver.take_error().is_none());
    // Typing into the text area (EM_REPLACESEL) does not move focus, on
    // either backend.
    assert_eq!(headless.focused(), Some(number), "headless focus");

    let mut headless_ids: Vec<WidgetId> = headless.widgets.keys().copied().collect();
    headless_ids.sort();
    assert_eq!(driver.widgets(), headless_ids, "the same widget tree");
    let mut mismatches = Vec::new();
    for id in headless_ids {
        let native = driver.snapshot(id).expect("native snapshot");
        let expected = headless_snapshot(&headless, id);
        println!(
            "{id:?} {:?} native {:?} headless {:?}",
            native.kind, native.frame, expected.frame
        );
        mismatches.extend(differences(id, &native, &expected));
    }
    assert!(
        mismatches.is_empty(),
        "native and headless snapshots differ:\n{}",
        mismatches.join("\n")
    );
    // Spot-check that the script ran (not just that both sides are idle).
    assert!(headless.has_text("submitted 1"));
    assert!(headless.has_text("clicks 1"));
    // UI Automation sees the same tree, states and focus.
    let native_tree = driver.a11y_tree().expect("UI Automation dump");
    assert_eq!(
        native_tree,
        headless.a11y_tree(),
        "the UI Automation tree differs from the headless accessibility tree"
    );
}

/// For an app-modal dialog owned by `owner` that a test leaves unanswered:
/// a helper thread waits for it, records whether `other` is enabled while
/// it shows, and cancels it (`IDCANCEL`). `None` when no dialog appeared.
/// Pump the driver until the handle finishes: the dialog's modal loop runs
/// inside the pump.
pub(super) fn watch_modal_dialog(
    owner: HWND,
    other: HWND,
) -> std::thread::JoinHandle<Option<bool>> {
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, IDCANCEL, WM_COMMAND};
    // A handle is not Send; the helper only queries and posts.
    let (owner, other) = (owner.0 as isize, other.0 as isize);
    std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while std::time::Instant::now() < deadline {
            if let Some(dialog) = super::dialogs::find_dialog(owner, "") {
                // Let the dialog finish opening before observing.
                std::thread::sleep(std::time::Duration::from_millis(300));
                // SAFETY: a plain query and a post; both accept any handle.
                unsafe {
                    let enabled = IsWindowEnabled(HWND(other as *mut _)).as_bool();
                    let _ = PostMessageW(
                        Some(dialog),
                        WM_COMMAND,
                        WPARAM(IDCANCEL.0 as usize),
                        LPARAM(0),
                    );
                    return Some(enabled);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        None
    })
}

/// Pump `driver` until `handle` finishes; its result.
pub(super) fn pump_until_joined<T>(
    driver: &mut Win32TestDriver,
    handle: std::thread::JoinHandle<T>,
) -> T {
    while !handle.is_finished() {
        driver.pump(SETTLE);
    }
    driver.pump(SETTLE);
    handle.join().unwrap()
}

thread_local! {
    /// The session a [`UiProbe`] looks at, for its work on the UI thread.
    static PROBED: std::cell::RefCell<std::rc::Weak<super::content::Win32Content>> =
        const { std::cell::RefCell::new(std::rc::Weak::new()) };
}

/// Looks at a session from a helper thread while a native modal loop (a
/// menu, an alert) runs on the UI thread: the loop delivers the question
/// as it does any posted work.
#[derive(Clone)]
pub(super) struct UiProbe(aluminium_core::UiHandle);

impl UiProbe {
    /// A probe of `driver`'s session, the one probed on this thread from
    /// now on.
    pub(super) fn new(driver: &Win32TestDriver) -> UiProbe {
        let shared = &driver.session().shared;
        PROBED.with(|p| *p.borrow_mut() = std::rc::Rc::downgrade(shared));
        UiProbe(shared.core.handle())
    }

    /// Run `f` on the UI thread; its answer, or `None` if the loop does
    /// not deliver it.
    pub(super) fn ask<T: Send + 'static>(
        &self,
        f: impl FnOnce(&std::rc::Rc<super::content::Win32Content>) -> T + Send + 'static,
    ) -> Option<T> {
        let (answer, answered) = std::sync::mpsc::channel();
        self.0
            .run_on_ui(move || {
                if let Some(shared) = PROBED.with(|p| p.borrow().upgrade()) {
                    let _ = answer.send(f(&shared));
                }
            })
            .ok()?;
        answered.recv_timeout(Duration::from_secs(5)).ok()
    }

    /// Ask until the answer is yes; whether it was within ten seconds.
    pub(super) fn wait(
        &self,
        f: impl Fn(&std::rc::Rc<super::content::Win32Content>) -> bool + Clone + Send + 'static,
    ) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            if self.ask(f.clone()) == Some(true) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }
}

/// Run each of these alert tests again with the task dialog, as when the
/// core sends `AlertPresentation::Native`: by default (`Auto`) an alert
/// with a window is drawn inside it (`drawn_alert.rs`), and both must keep
/// the same rules.
macro_rules! with_task_dialogs_too {
    ($($name:ident),* $(,)?) => {
        /// The same tests with the task dialog (`AlertPresentation::Native`).
        mod task_dialog {
            $(
                #[test]
                fn $name() {
                    let _native = super::super::drawn_alert::TaskDialogs::on();
                    super::$name();
                }
            )*
        }
    };
}
pub(super) use with_task_dialogs_too;
