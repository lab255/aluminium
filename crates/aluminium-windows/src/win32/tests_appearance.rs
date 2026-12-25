//! Native tests for appearance: reports, overrides, dark painting and
//! system colours. The system's app mode is stood in for by the driver
//! (`set_system_appearance`), which delivers the `WM_SETTINGCHANGE`
//! Windows broadcasts through the thread's message queue.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, WidgetKind, WindowId};

use super::appearance::{high_contrast, system_rgba, Palette, DARK_CONTROL, DARK_FACE, DARK_TEXT};
use super::driver::Win32TestDriver;
use super::tests::{native, nth, serial, start, SETTLE};
use super::widgets::composite;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetDC, GetObjectW, GetSysColor, GetTextColor, ReleaseDC, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
    HBRUSH, HDC, LOGBRUSH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetParent, SendMessageW, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC,
};

fn cref(c: Rgba) -> COLORREF {
    COLORREF(u32::from(c.r) | u32::from(c.g) << 8 | u32::from(c.b) << 16)
}

fn appearance_events(events: &[Event]) -> Vec<Appearance> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::WindowAppearanceChanged {
                window: WindowId(1),
                appearance,
            } => Some(*appearance),
            _ => None,
        })
        .collect()
}

/// What a control's parent answers to its `WM_CTLCOLOR*` paint question:
/// the background brush's colour and the text colour it sets.
fn ctl_colors(control: HWND, message: u32) -> (COLORREF, COLORREF) {
    // SAFETY: the DC is released below; the control and its parent are
    // live windows of this thread; the brush is read, not kept.
    unsafe {
        let parent = GetParent(control).expect("a parent");
        let hdc: HDC = GetDC(Some(control));
        let result = SendMessageW(
            parent,
            message,
            Some(WPARAM(hdc.0 as usize)),
            Some(LPARAM(control.0 as isize)),
        );
        let text = GetTextColor(hdc);
        ReleaseDC(Some(control), hdc);
        let mut logbrush = LOGBRUSH::default();
        let got = GetObjectW(
            HBRUSH(result.0 as *mut _).into(),
            std::mem::size_of::<LOGBRUSH>() as i32,
            Some(&mut logbrush as *mut _ as *mut _),
        );
        assert_ne!(got, 0, "the parent returned no brush");
        (logbrush.lbColor, text)
    }
}

/// Pinned to the native tier ([`native`]): these tests check native
/// controls' colours.
fn appearance_app(window: Window) -> App {
    native(App::new().window(window.size(360.0, 240.0)))
}

fn appearance_view() -> View {
    let appearance = use_appearance();
    Column::new()
        .padding(12.0)
        .child(Text::dynamic(move || format!("{:?}", appearance())))
        .child(Text::new("system label").color(SystemColor::Label))
        .child(TextInput::new())
        .child(Button::new("Dark").on_click(|| set_window_appearance(WindowAppearance::Dark)))
        .child(Button::new("System").on_click(|| set_window_appearance(WindowAppearance::System)))
        .into()
}

#[test]
fn the_system_theme_override_reports_window_appearance_changed() {
    let _serial = serial();
    if high_contrast() {
        eprintln!("high contrast is on: appearance follows the contrast theme");
        return;
    }
    let mut driver =
        Win32TestDriver::new(appearance_app(Window::new("appearance", appearance_view)))
            .expect("start the backend");
    driver.pump(SETTLE);
    let first = appearance_events(&driver.take_events());
    assert_eq!(first.len(), 1, "one report at creation: {first:?}");

    driver.set_system_appearance(Some(Appearance::Dark));
    driver.pump(SETTLE);
    let mut events = appearance_events(&driver.take_events());
    if first[0] == Appearance::Dark {
        // Already dark: no change to report.
        assert_eq!(events, vec![], "already dark: no report");
        driver.set_system_appearance(Some(Appearance::Light));
        driver.pump(SETTLE);
        events = appearance_events(&driver.take_events());
        assert_eq!(events, vec![Appearance::Light], "dark system to light");
        driver.set_system_appearance(Some(Appearance::Dark));
        driver.pump(SETTLE);
        events = appearance_events(&driver.take_events());
    }
    assert_eq!(events, vec![Appearance::Dark], "system to dark");
    let label = nth(&driver, WidgetKind::Label, 0);
    assert_eq!(
        driver.snapshot(label).unwrap().text.as_deref(),
        Some("Dark"),
        "use_appearance() followed the report"
    );

    // Dark painting: the window colour behind labels, light text, and the
    // dark control colour in edits.
    let label_hwnd = driver.hwnd(label).unwrap();
    assert_eq!(
        ctl_colors(label_hwnd, WM_CTLCOLORSTATIC),
        (cref(DARK_FACE), cref(DARK_TEXT)),
        "dark label colours (brush, text)"
    );
    let edit = driver.hwnd(nth(&driver, WidgetKind::TextInput, 0)).unwrap();
    assert_eq!(
        ctl_colors(edit, WM_CTLCOLOREDIT),
        (cref(DARK_CONTROL), cref(DARK_TEXT)),
        "dark edit colours (brush, text)"
    );
    // The system label colour followed the appearance.
    let system_label = driver.hwnd(nth(&driver, WidgetKind::Label, 1)).unwrap();
    assert_eq!(
        ctl_colors(system_label, WM_CTLCOLORSTATIC).1,
        cref(system_rgba(SystemColor::Label, Palette::Dark)),
        "dark SystemColor::Label text"
    );

    // Back to light: reported once, painted light.
    driver.set_system_appearance(Some(Appearance::Light));
    driver.pump(SETTLE);
    assert_eq!(
        appearance_events(&driver.take_events()),
        vec![Appearance::Light],
        "dark to light"
    );
    let light_face = Palette::Light.face();
    assert_eq!(
        ctl_colors(label_hwnd, WM_CTLCOLORSTATIC).0,
        cref(light_face),
        "light label brush"
    );
    assert_eq!(
        ctl_colors(system_label, WM_CTLCOLORSTATIC).1,
        cref(composite(
            system_rgba(SystemColor::Label, Palette::Light),
            light_face
        )),
        "light SystemColor::Label text"
    );
    // A repeated notification with no change reports nothing.
    driver.set_system_appearance(Some(Appearance::Light));
    driver.pump(SETTLE);
    assert_eq!(
        appearance_events(&driver.take_events()),
        vec![],
        "a repeated notification reports nothing"
    );
    assert!(driver.take_error().is_none());
}

#[test]
fn set_window_appearance_overrides_the_system_until_reset() {
    let _serial = serial();
    if high_contrast() {
        eprintln!("high contrast is on: overrides do not apply");
        return;
    }
    let mut driver = start(appearance_app(Window::new("override", appearance_view)));
    driver.set_system_appearance(Some(Appearance::Light));
    driver.pump(SETTLE);
    driver.take_events();

    let dark = nth(&driver, WidgetKind::Button, 0);
    driver.perform(dark, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(
        appearance_events(&driver.take_events()),
        vec![Appearance::Dark]
    );
    // The override wins over a system change.
    driver.set_system_appearance(Some(Appearance::Light));
    driver.pump(SETTLE);
    assert_eq!(appearance_events(&driver.take_events()), vec![]);

    // Reset to System: back to the (light) system appearance.
    let system = nth(&driver, WidgetKind::Button, 1);
    driver.perform(system, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(
        appearance_events(&driver.take_events()),
        vec![Appearance::Light]
    );
    assert!(driver.take_error().is_none());
}

#[test]
fn a_window_created_dark_reports_and_paints_dark() {
    let _serial = serial();
    if high_contrast() {
        eprintln!("high contrast is on: overrides do not apply");
        return;
    }
    let mut driver = Win32TestDriver::new(appearance_app(
        Window::new("dark", appearance_view).appearance(WindowAppearance::Dark),
    ))
    .expect("start the backend");
    driver.pump(SETTLE);
    assert_eq!(
        appearance_events(&driver.take_events()),
        vec![Appearance::Dark]
    );
    let label = driver.hwnd(nth(&driver, WidgetKind::Label, 0)).unwrap();
    assert_eq!(
        ctl_colors(label, WM_CTLCOLORSTATIC),
        (cref(DARK_FACE), cref(DARK_TEXT))
    );
    assert!(driver.take_error().is_none());
}

/// Windows sends `WM_SETTINGCHANGE` with short area names too ("intl" for
/// a locale change). Placed against an inaccessible page, such a string
/// must be read no further than its terminator.
#[test]
fn a_short_setting_name_is_read_no_further_than_its_terminator() {
    use super::appearance::{is_immersive_color_set, matches_wide};
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::System::Memory::{
        VirtualAlloc, VirtualFree, VirtualProtect, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE,
        PAGE_NOACCESS, PAGE_PROTECTION_FLAGS, PAGE_READWRITE,
    };
    const PAGE: usize = 4096;
    // SAFETY: two fresh pages, the second made inaccessible; each string is
    // written to end exactly at the boundary and read only through the
    // functions under test; the pages are freed at the end.
    unsafe {
        let base =
            VirtualAlloc(None, 2 * PAGE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) as *mut u8;
        assert!(!base.is_null(), "VirtualAlloc");
        let mut old = PAGE_PROTECTION_FLAGS(0);
        VirtualProtect(base.add(PAGE) as *const _, PAGE, PAGE_NOACCESS, &mut old)
            .expect("VirtualProtect");
        let at_boundary = |text: &str| -> *const u16 {
            let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let start = base.add(PAGE - units.len() * 2) as *mut u16;
            std::ptr::copy_nonoverlapping(units.as_ptr(), start, units.len());
            start
        };
        assert!(!is_immersive_color_set(
            LPARAM(at_boundary("intl") as isize)
        ));
        assert!(!is_immersive_color_set(LPARAM(at_boundary("") as isize)));
        // A prefix of the name, then its terminator.
        assert!(!matches_wide(at_boundary("Immersive"), "ImmersiveColorSet"));
        assert!(is_immersive_color_set(LPARAM(
            at_boundary("ImmersiveColorSet") as isize
        )));
        assert!(!matches_wide(
            at_boundary("ImmersiveColorSetX"),
            "ImmersiveColorSet"
        ));
        let _ = VirtualFree(base as *mut _, 0, MEM_RELEASE);
    }
}

#[test]
fn a_new_accent_colour_restyles_while_the_palette_stays() {
    use super::appearance::ACCENT_OVERRIDE;
    use super::util::wide;
    use windows::Win32::UI::WindowsAndMessaging::WM_SETTINGCHANGE;
    let _serial = serial();
    if high_contrast() {
        eprintln!("high contrast is on: the accent is the highlight colour");
        return;
    }
    let mut driver = Win32TestDriver::new(appearance_app(Window::new("accent", || {
        Column::new()
            .child(Text::new("accented").color(SystemColor::Accent))
            .into()
    })))
    .expect("start the backend");
    driver.pump(SETTLE);
    let label = driver.hwnd(nth(&driver, WidgetKind::Label, 0)).unwrap();
    let window = driver.window_hwnd(WindowId(1)).unwrap();
    let before = ctl_colors(label, WM_CTLCOLORSTATIC).1;
    // An accent no user picks, so it differs from the real one.
    let accent = Rgba::rgb(1, 2, 3);
    ACCENT_OVERRIDE.with(|a| a.set(Some(accent)));
    // What Windows sends when the accent colour changes; the app mode and
    // so the palette stay the same.
    let area = wide("ImmersiveColorSet");
    // SAFETY: a live window of this thread; the string outlives the call.
    unsafe {
        SendMessageW(
            window,
            WM_SETTINGCHANGE,
            Some(WPARAM(0)),
            Some(LPARAM(area.as_ptr() as isize)),
        );
    }
    driver.pump(SETTLE);
    let after = ctl_colors(label, WM_CTLCOLORSTATIC).1;
    ACCENT_OVERRIDE.with(|a| a.set(None));
    assert_ne!(before, cref(accent));
    assert_eq!(after, cref(accent), "the label kept the old accent");
    assert!(appearance_events(&driver.take_events()).len() <= 1);
}

#[test]
fn a_select_keeps_its_frame_height_through_a_restyle() {
    use super::util::wide;
    use aluminium_core::protocol::HeuristicMeasurer;
    use windows::Win32::UI::WindowsAndMessaging::WM_SETTINGCHANGE;
    let _serial = serial();
    // The headless measurer gives a Select a taller frame than the closed
    // field the font gives it, so the field is stretched to the frame.
    let mut driver = Win32TestDriver::with_measurer(
        appearance_app(Window::new("select", || {
            Column::new().child(Select::new(["Small", "Medium"])).into()
        })),
        HeuristicMeasurer,
    )
    .expect("start the backend");
    driver.pump(SETTLE);
    let select = nth(&driver, WidgetKind::Select, 0);
    let frame = |d: &Win32TestDriver| d.snapshot(select).unwrap().frame.height;
    let core = driver.session().shared.state.borrow().widgets[&select.0]
        .frame
        .height;
    assert_eq!(
        frame(&driver),
        core,
        "the field was not fitted to the frame"
    );
    // A colour setting change restyles the window, re-theming its controls.
    let window = driver.window_hwnd(WindowId(1)).unwrap();
    let area = wide("ImmersiveColorSet");
    // SAFETY: a live window of this thread; the string outlives the call.
    unsafe {
        SendMessageW(
            window,
            WM_SETTINGCHANGE,
            Some(WPARAM(0)),
            Some(LPARAM(area.as_ptr() as isize)),
        );
    }
    driver.pump(SETTLE);
    assert_eq!(
        frame(&driver),
        core,
        "the restyle shrank the field to its font"
    );
}

/// W3 (wave 4b design pass): in a dark window a slider sits on the window
/// colour (not a white rectangle), a progress bar is the accent on a dark
/// track, and a text area's scroll bar is dark.
#[test]
fn sliders_progress_bars_and_text_area_scroll_bars_are_dark_in_a_dark_window() {
    use aluminium_core::protocol::SystemColor;
    let _serial = serial();
    let notes = signal((1..60).map(|n| format!("line {n}\n")).collect::<String>());
    let mut driver = start(super::tests::window(move || {
        Column::new()
            .padding(12.0)
            .gap(12.0)
            .child(Slider::new(0.0, 1.0).value(|| 0.5).width(200.0))
            .child(ProgressBar::new().value(|| 0.5).width(200.0))
            .child(TextArea::new().bind(notes).width(200.0).height(80.0))
            // As the gallery has it: a slider inside a scroll view.
            .child(
                Scroll::new(Column::new().child(Slider::new(0.0, 1.0).value(|| 0.5).width(200.0)))
                    .height(60.0),
            )
            .into()
    }));
    driver.set_system_appearance(Some(Appearance::Dark));
    driver.pump(SETTLE);
    if high_contrast() {
        return; // high contrast paints system colours instead
    }
    let window = driver.window_hwnd(WindowId(1)).unwrap();
    let capture = driver.capture(WindowId(1)).expect("PrintWindow capture");
    let mut origin = windows::Win32::Foundation::POINT::default();
    // SAFETY: plain coordinate query on a live window.
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(window, &mut origin);
    }
    let pixel = |x: i32, y: i32| {
        let (x, y) = ((x - origin.x) as u32, (y - origin.y) as u32);
        let i = ((y * capture.width + x) * 4) as usize;
        [capture.rgba[i], capture.rgba[i + 1], capture.rgba[i + 2]]
    };
    let near = |got: [u8; 3], want: Rgba| {
        got.iter()
            .zip([want.r, want.g, want.b])
            .all(|(&g, w)| g.abs_diff(w) <= 4)
    };
    let rect = |kind| super::tests::screen_rect(driver.hwnd(nth(&driver, kind, 0)).unwrap());

    for n in 0..2 {
        let slider =
            super::tests::screen_rect(driver.hwnd(nth(&driver, WidgetKind::Slider, n)).unwrap());
        let corner = pixel(slider.left + 1, slider.top + 1);
        assert!(near(corner, DARK_FACE), "slider {n} background {corner:?}");
    }

    let bar = rect(WidgetKind::ProgressBar);
    let mid_y = (bar.top + bar.bottom) / 2;
    let width = bar.right - bar.left;
    let filled = pixel(bar.left + width / 4, mid_y);
    let track = pixel(bar.left + width * 3 / 4, mid_y);
    let accent = system_rgba(SystemColor::Accent, Palette::Dark);
    let want_track = composite(
        system_rgba(SystemColor::Separator, Palette::Dark),
        DARK_FACE,
    );
    assert!(
        near(filled, accent),
        "progress fill {filled:?}, accent {accent:?}"
    );
    assert!(
        near(track, want_track),
        "progress track {track:?}, want {want_track:?}"
    );

    let area = rect(WidgetKind::TextArea);
    let scroll = pixel(area.right - 6, (area.top + area.bottom) / 2);
    let luma = scroll.iter().map(|&c| u32::from(c)).sum::<u32>() / 3;
    assert!(luma < 110, "text area scroll bar {scroll:?} is light");
}

/// Under a contrast theme a progress bar keeps the theme's colours
/// (CLR_DEFAULT), not the accent and separator the other palettes set.
#[test]
fn a_progress_bar_keeps_the_contrast_themes_colours() {
    use windows::Win32::UI::Controls::CLR_DEFAULT;
    // PBM_GETBARCOLOR and PBM_GETBKCOLOR (comctl32 6).
    const PBM_GETBKCOLOR: u32 = 0x040E;
    const PBM_GETBARCOLOR: u32 = 0x040F;
    let _serial = serial();
    let mut driver = start(super::tests::window(|| {
        Column::new()
            .child(ProgressBar::new().value(|| 0.5).width(200.0))
            .into()
    }));
    driver.set_system_appearance(Some(Appearance::Dark));
    driver.pump(SETTLE);
    let bar = driver
        .hwnd(nth(&driver, WidgetKind::ProgressBar, 0))
        .expect("progress bar");
    // SAFETY: plain messages to a live progress bar of this thread.
    let colors = || unsafe {
        (
            SendMessageW(bar, PBM_GETBARCOLOR, None, None).0 as u32,
            SendMessageW(bar, PBM_GETBKCOLOR, None, None).0 as u32,
        )
    };
    if !high_contrast() {
        assert_ne!(
            colors(),
            (CLR_DEFAULT as u32, CLR_DEFAULT as u32),
            "dark sets its own"
        );
    }
    super::appearance::style_progress_bar(bar, Palette::HighContrast);
    assert_eq!(colors(), (CLR_DEFAULT as u32, CLR_DEFAULT as u32));
}

/// WS-1D2's text colours resolve natively. A pair Windows gives both colours
/// of is the user's own: it is handed on as it is, both together, whatever
/// its contrast (Windows' own default is 4.499:1). A pair with a colour of
/// our choosing reads at 4.5:1.
#[test]
fn text_on_accent_and_selected_content_text_read_on_their_fills() {
    use crate::logic::contrast_ratio;
    let palettes: &[Palette] = if high_contrast() {
        &[Palette::HighContrast]
    } else {
        &[Palette::Light, Palette::Dark]
    };
    for &palette in palettes {
        for (text, fill) in [
            (SystemColor::TextOnAccent, SystemColor::Accent),
            (
                SystemColor::SelectedContentText,
                SystemColor::SelectedContentBackground,
            ),
        ] {
            let (t, f) = (system_rgba(text, palette), system_rgba(fill, palette));
            // Named here, not found by comparing colours: a colour of ours
            // that happens to be the system's is still held to 4.5:1.
            let systems = match palette {
                Palette::HighContrast => true,
                Palette::Light => text == SystemColor::SelectedContentText,
                Palette::Dark => false,
            };
            if systems {
                // SAFETY: plain queries.
                let (st, sf) = unsafe {
                    (
                        GetSysColor(COLOR_HIGHLIGHTTEXT),
                        GetSysColor(COLOR_HIGHLIGHT),
                    )
                };
                assert_eq!(
                    (cref(t), cref(f)),
                    (COLORREF(st), COLORREF(sf)),
                    "{palette:?} {text:?} on {fill:?} is not the system's pair"
                );
                // Not blended into another colour either.
                assert_eq!((t.a, f.a), (255, 255), "{palette:?} {text:?} on {fill:?}");
                continue;
            }
            let ratio = contrast_ratio(t, f);
            assert!(
                ratio >= 4.5,
                "{palette:?} {text:?} {t:?} on {f:?}: {ratio:.2}"
            );
        }
    }
}
