//! Native tests for alerts drawn inside their window (`drawn_alert.rs`,
//! phase 5b-6 part 2): drawn by default for an alert with a window and
//! over its client area, the task dialog for `Native`, a dialog UI
//! Automation reads in order, a dialog's keys through the loop as a user
//! types them, the window's palette and size, the backdrop following the
//! app, and labels that read on their fills. Every rule an alert keeps
//! (order, Return and Escape, blocking, notices, "Don't ask again", held
//! alerts) is tested on both presentations by the alert tests
//! (`with_task_dialogs_too!`).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    AlertAnswer, AlertBehavior, AlertButton, AlertOptions, AlertPresentation, AlertStyle,
    AlertSuppression, ButtonRole, Rgba, WidgetKind, WindowAppearance, WindowId,
};
use aluminium_core::show_alert_with_answer;

use super::appearance::Palette;
use super::drawn_alert::{
    button_colors, colors, high_contrast_colors, parts_of, style_icon, SystemColors,
};
use super::driver::Win32TestDriver;
use super::tests::{nth, screen_rect, serial, start, SETTLE};
use super::tests_primitives::capture;
use crate::logic::contrast_ratio;

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, IsWindowEnabled, SetFocus, VK_ESCAPE, VK_RETURN, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetClientRect, GetWindow, IsWindow, PostMessageW, GW_OWNER, WM_KEYDOWN, WM_KEYUP,
};

pub(super) const W: WindowId = WindowId(1);

pub(super) type Answers = Rc<RefCell<Vec<AlertAnswer>>>;

thread_local! {
    /// The alert the window's Ask button shows next.
    pub(super) static NEXT: RefCell<Option<AlertOptions>> = const { RefCell::new(None) };
}

const RED: Rgba = Rgba::rgb(220, 30, 30);
const BLUE: Rgba = Rgba::rgb(30, 30, 220);

/// A window with an Ask button (the alert in `NEXT`), a label, a text field
/// and a block of colour, red until `blue`.
fn app(answers: Answers, appearance: WindowAppearance, blue: Signal<bool>) -> App {
    App::new().window(
        Window::new("Drawn", move || {
            let answers = answers.clone();
            Column::new()
                .padding(12.0)
                .child(Button::new("Ask").on_click(move || {
                    let answers = answers.clone();
                    let options = NEXT.with(|n| n.borrow_mut().take()).expect("an alert");
                    show_alert_with_answer(options, move |a| answers.borrow_mut().push(a));
                }))
                .child(Text::new("Your changes are kept until you leave."))
                .child(TextInput::new().a11y_label("Name"))
                .child(
                    Surface::new()
                        .width(200.0)
                        .height(60.0)
                        .dynamic_background(move || if blue.get() { BLUE } else { RED }),
                )
                .into()
        })
        .appearance(appearance)
        .size(480.0, 360.0),
    )
}

/// Save (Default), Discard (Destructive) and Cancel: shown in that order.
pub(super) fn save() -> AlertOptions {
    AlertOptions::new("Save changes?")
        .message("Your changes will be lost if you don't save them.")
        .button(AlertButton::new("Save").role(ButtonRole::Default))
        .button(AlertButton::new("Discard").role(ButtonRole::Destructive))
        .button(AlertButton::new("Cancel").role(ButtonRole::Cancel))
}

pub(super) fn launch(appearance: WindowAppearance) -> (Win32TestDriver, Answers, Signal<bool>) {
    let answers = Answers::default();
    let blue = signal(false);
    let driver = start(app(answers.clone(), appearance, blue));
    (driver, answers, blue)
}

/// Click Ask for `options`, the alert held up for the test to answer; the
/// drawn alert's dialog, once it is up.
pub(super) fn ask(driver: &mut Win32TestDriver, options: AlertOptions) -> Option<HWND> {
    NEXT.with(|n| *n.borrow_mut() = Some(options));
    driver.hold_next_alert();
    driver.perform(nth(driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.pump(SETTLE * 2);
    drawn(driver)
}

/// The newest drawn alert's dialog.
pub(super) fn drawn(driver: &Win32TestDriver) -> Option<HWND> {
    let alerts = driver.session().shared.alerts.borrow();
    alerts.drawn.last().map(|d| d.popup)
}

/// Pump until `answers` has `n`.
pub(super) fn wait(driver: &mut Win32TestDriver, answers: &Answers, n: usize) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while answers.borrow().len() < n {
        assert!(
            Instant::now() < deadline,
            "no answer: {:?}",
            answers.borrow()
        );
        driver.pump(Duration::from_millis(20));
    }
}

/// Press `vk` in the focused control, as the keyboard does: through the
/// app's loop.
pub(super) fn key(driver: &mut Win32TestDriver, vk: u16) {
    // SAFETY: a query, and posts to a live window of this thread.
    unsafe {
        let focus = GetFocus();
        assert!(!focus.0.is_null(), "something has the focus");
        let _ = PostMessageW(Some(focus), WM_KEYDOWN, WPARAM(vk.into()), LPARAM(1));
        let _ = PostMessageW(
            Some(focus),
            WM_KEYUP,
            WPARAM(vk.into()),
            LPARAM(0xC000_0001u32 as isize),
        );
    }
    driver.pump(SETTLE);
}

fn class_name(hwnd: HWND) -> String {
    let mut buffer = [0u16; 64];
    // SAFETY: plain query into a local buffer.
    let len = unsafe { GetClassNameW(hwnd, &mut buffer) } as usize;
    String::from_utf16_lossy(&buffer[..len])
}

/// `hwnd`'s client area on the screen.
pub(super) fn client_on_screen(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    let mut origin = POINT::default();
    // SAFETY: plain queries on a live window.
    unsafe {
        let _ = GetClientRect(hwnd, &mut rect);
        let _ = ClientToScreen(hwnd, &mut origin);
    }
    RECT {
        left: origin.x,
        top: origin.y,
        right: origin.x + rect.right,
        bottom: origin.y + rect.bottom,
    }
}

pub(super) fn enabled(hwnd: HWND) -> bool {
    // SAFETY: plain query.
    unsafe { IsWindowEnabled(hwnd) }.as_bool()
}

pub(super) fn alive(hwnd: HWND) -> bool {
    // SAFETY: plain query; any handle is accepted.
    unsafe { IsWindow(Some(hwnd)) }.as_bool()
}

pub(super) fn rgb(c: u32) -> Rgba {
    Rgba::rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// Whether `c` is within `by` per channel of `want`.
pub(super) fn near(c: Rgba, want: Rgba, by: u8) -> bool {
    [(c.r, want.r), (c.g, want.g), (c.b, want.b)]
        .iter()
        .all(|(a, b)| a.abs_diff(*b) <= by)
}

/// The pixel at `(x, y)` of `hwnd`'s client area, as it shows.
fn pixel_of(hwnd: HWND, x: i32, y: i32) -> Rgba {
    let (w, h, pixels) = capture(hwnd);
    assert!(x >= 0 && y >= 0 && x < w && y < h, "({x}, {y}) in {w}x{h}");
    rgb(pixels[(y * w + x) as usize])
}

/// D2: an alert with a window is drawn inside it, with no option set: a
/// dialog owned by the window and laid exactly over its client area, which
/// it disables, as the task dialog does, until it is answered.
#[test]
fn an_alert_with_a_window_is_drawn_inside_it_by_default() {
    let _serial = serial();
    assert!(crate::capabilities::declared(true, true, true).in_window_alerts);
    assert!(!crate::capabilities::declared(false, true, true).in_window_alerts);
    let (mut driver, answers, _) = launch(WindowAppearance::Light);
    let owner = driver.window_hwnd(W).unwrap();
    let popup = ask(&mut driver, save()).expect("drawn inside the window");
    assert_eq!(class_name(popup), "#32770", "a dialog");
    // SAFETY: plain query.
    assert_eq!(unsafe { GetWindow(popup, GW_OWNER) }.ok(), Some(owner));
    assert_eq!(screen_rect(popup), client_on_screen(owner));
    assert!(!enabled(owner), "the window is blocked");
    assert_eq!(driver.alert_titles(W), ["Save changes?"]);
    assert_eq!(driver.alert_dialogs(W), [popup]);
    driver.respond_to_next_alert(Some(1));
    wait(&mut driver, &answers, 1);
    assert_eq!(answers.borrow()[0].button, Some(1));
    assert!(enabled(owner), "the window works again");
    assert!(!alive(popup), "the dialog is gone");
    assert!(driver.take_error().is_none());
}

/// `Native` keeps the task dialog, which nothing draws here.
#[test]
fn native_presentation_keeps_the_task_dialog() {
    let _serial = serial();
    let (mut driver, answers, _) = launch(WindowAppearance::Light);
    let popup = ask(&mut driver, save().presentation(AlertPresentation::Native));
    assert!(popup.is_none(), "not drawn");
    assert!(driver.alert_dialog().is_some(), "a task dialog is up");
    assert_eq!(
        driver.alert_titles(W),
        ["Save changes?"],
        "its main instruction"
    );
    driver.respond_to_next_alert(Some(2));
    wait(&mut driver, &answers, 1);
    assert_eq!(answers.borrow()[0].button, Some(2));
}

/// Screen readers meet it as a dialog named by the alert's title, with
/// the title, the message, the check box and the buttons in Windows order
/// as its parts; UI Automation's Toggle and Invoke answer it.
#[test]
fn ui_automation_reads_a_dialog_with_its_parts_in_order() {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationInvokePattern, IUIAutomationTogglePattern,
        UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId, UIA_InvokePatternId,
        UIA_IsDialogPropertyId, UIA_TextControlTypeId, UIA_TogglePatternId,
        UIA_WindowControlTypeId,
    };
    let _serial = serial();
    let (mut driver, answers, _) = launch(WindowAppearance::Light);
    let popup = ask(
        &mut driver,
        AlertOptions::new("Delete the note?")
            .message("It cannot be undone.")
            .suppression(AlertSuppression::new("Don't ask again"))
            .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
            .button(AlertButton::new("Cancel").role(ButtonRole::Cancel))
            .button(AlertButton::new("Keep").role(ButtonRole::Default)),
    )
    .expect("drawn");
    // SAFETY: COM on this thread (the driver initialized it); calls on
    // live objects.
    let (kind, name, localized, dialog, parts) = unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let root = automation.ElementFromHandle(popup).unwrap();
        let walker = automation.ControlViewWalker().unwrap();
        let mut parts = Vec::new();
        let mut child = walker.GetFirstChildElement(&root).ok();
        while let Some(e) = child {
            parts.push((
                e.CurrentName().unwrap().to_string(),
                e.CurrentControlType().unwrap(),
            ));
            child = walker.GetNextSiblingElement(&e).ok();
        }
        (
            root.CurrentControlType().unwrap(),
            root.CurrentName().unwrap().to_string(),
            root.CurrentLocalizedControlType().unwrap().to_string(),
            bool::try_from(
                &root
                    .GetCurrentPropertyValue(UIA_IsDialogPropertyId)
                    .unwrap(),
            )
            .unwrap_or(false),
            parts,
        )
    };
    assert_eq!(kind, UIA_WindowControlTypeId);
    assert_eq!(name, "Delete the note?");
    assert_eq!(localized, "dialog");
    assert!(dialog, "IsDialog: a screen reader announces it");
    let expected = [
        ("Delete the note?", UIA_TextControlTypeId),
        ("It cannot be undone.", UIA_TextControlTypeId),
        ("Don't ask again", UIA_CheckBoxControlTypeId),
        ("Delete", UIA_ButtonControlTypeId),
        ("Keep", UIA_ButtonControlTypeId),
        ("Cancel", UIA_ButtonControlTypeId),
    ];
    let parts: Vec<(&str, _)> = parts.iter().map(|(n, k)| (n.as_str(), *k)).collect();
    assert_eq!(parts, expected);
    // SAFETY: as above.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let root = automation.ElementFromHandle(popup).unwrap();
        let walker = automation.ControlViewWalker().unwrap();
        let mut child = walker.GetFirstChildElement(&root).ok();
        while let Some(e) = child {
            let name = e.CurrentName().unwrap().to_string();
            if name == "Don't ask again" {
                let t: IUIAutomationTogglePattern =
                    e.GetCurrentPatternAs(UIA_TogglePatternId).unwrap();
                t.Toggle().unwrap();
            }
            child = walker.GetNextSiblingElement(&e).ok();
        }
    }
    driver.pump(SETTLE);
    // SAFETY: as above.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let root = automation.ElementFromHandle(popup).unwrap();
        let walker = automation.ControlViewWalker().unwrap();
        let mut child = walker.GetFirstChildElement(&root).ok();
        while let Some(e) = child {
            if e.CurrentName().unwrap() == "Keep" {
                let i: IUIAutomationInvokePattern =
                    e.GetCurrentPatternAs(UIA_InvokePatternId).unwrap();
                i.Invoke().unwrap();
                break;
            }
            child = walker.GetNextSiblingElement(&e).ok();
        }
    }
    wait(&mut driver, &answers, 1);
    let answer = answers.borrow()[0];
    assert_eq!(answer.button, Some(2), "Keep, as sent");
    assert!(answer.suppressed, "the box UI Automation checked");
}

/// A dialog's keys, typed into the focused control and delivered by the
/// app's loop: the focus starts on the Default button; Tab moves it;
/// Return presses the focused button (Windows' idiom), but never a
/// destructive one; Space presses any; with the check box focused Return is the Default button's; with no
/// Default button Return presses nothing; Escape is the Cancel button, or
/// no button without one.
#[test]
fn the_keys_of_a_drawn_alert_through_the_loop() {
    let _serial = serial();
    let (mut driver, answers, _) = launch(WindowAppearance::Light);
    let button_of = |driver: &Win32TestDriver, popup: HWND, n: usize| {
        let (_, parts) = parts_of(&driver.session().shared, popup).unwrap();
        parts[3 + n]
    };

    let popup = ask(&mut driver, save()).expect("drawn");
    // SAFETY: plain query.
    assert_eq!(
        unsafe { GetFocus() },
        button_of(&driver, popup, 0),
        "on Save"
    );
    key(&mut driver, VK_TAB.0);
    // SAFETY: plain query.
    assert_eq!(
        unsafe { GetFocus() },
        button_of(&driver, popup, 1),
        "on Discard"
    );
    // It destroys something and is not the default: Space only.
    key(&mut driver, VK_RETURN.0);
    driver.pump(SETTLE * 2);
    assert!(alive(popup), "Return on Discard pressed nothing");
    assert!(answers.borrow().is_empty());
    key(&mut driver, VK_SPACE.0);
    wait(&mut driver, &answers, 1);
    assert_eq!(answers.borrow()[0].button, Some(1), "Space on Discard");

    let popup = ask(&mut driver, save()).expect("drawn");
    key(&mut driver, VK_TAB.0);
    key(&mut driver, VK_TAB.0);
    // SAFETY: plain query.
    assert_eq!(
        unsafe { GetFocus() },
        button_of(&driver, popup, 2),
        "on Cancel"
    );
    key(&mut driver, VK_RETURN.0);
    wait(&mut driver, &answers, 2);
    assert_eq!(answers.borrow()[1].button, Some(2), "Return on Cancel");

    let popup = ask(
        &mut driver,
        save().suppression(AlertSuppression::new("Don't ask again")),
    )
    .expect("drawn");
    let (_, parts) = parts_of(&driver.session().shared, popup).unwrap();
    // SAFETY: a control of the live dialog.
    unsafe {
        let _ = SetFocus(Some(parts[2]));
    }
    key(&mut driver, VK_SPACE.0);
    key(&mut driver, VK_RETURN.0);
    wait(&mut driver, &answers, 3);
    assert_eq!(
        answers.borrow()[2].button,
        Some(0),
        "Return from the box: Save"
    );
    assert!(answers.borrow()[2].suppressed, "Space checked the box");

    let no_default = || {
        AlertOptions::new("Delete everything?")
            .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
            .button(AlertButton::new("Keep"))
    };
    let popup = ask(&mut driver, no_default()).expect("drawn");
    key(&mut driver, VK_RETURN.0);
    driver.pump(SETTLE * 2);
    assert!(alive(popup), "Return pressed nothing");
    assert_eq!(answers.borrow().len(), 3);
    // Nor on the destructive button when Tab has come back to it; but once
    // it has moved the focus to another, that one takes Return.
    key(&mut driver, VK_TAB.0);
    key(&mut driver, VK_TAB.0);
    // SAFETY: plain query.
    assert_eq!(
        unsafe { GetFocus() },
        button_of(&driver, popup, 0),
        "round to Delete"
    );
    key(&mut driver, VK_RETURN.0);
    driver.pump(SETTLE * 2);
    assert!(alive(popup), "Return on Delete pressed nothing");
    assert_eq!(answers.borrow().len(), 3);
    key(&mut driver, VK_TAB.0);
    // SAFETY: plain query.
    assert_eq!(
        unsafe { GetFocus() },
        button_of(&driver, popup, 1),
        "on Keep"
    );
    key(&mut driver, VK_RETURN.0);
    wait(&mut driver, &answers, 4);
    assert_eq!(answers.borrow()[3].button, Some(1), "Return on Keep");

    let _ = ask(&mut driver, no_default()).expect("drawn");
    key(&mut driver, VK_ESCAPE.0);
    wait(&mut driver, &answers, 5);
    assert_eq!(answers.borrow()[4].button, None, "Escape with no Cancel");

    let _ = ask(&mut driver, save()).expect("drawn");
    key(&mut driver, VK_ESCAPE.0);
    wait(&mut driver, &answers, 6);
    assert_eq!(answers.borrow()[5].button, Some(2), "Escape is Cancel");
    assert!(driver.take_error().is_none());
}

/// The window's palette, light or dark: the card's two parts in Fluent's
/// colours, the title in the palette's text colour, the Default button
/// filled with the accent, and the window dimmed by the smoke around it.
#[test]
fn a_drawn_alert_follows_the_windows_palette() {
    let _serial = serial();
    for (appearance, palette) in [
        (WindowAppearance::Light, Palette::Light),
        (WindowAppearance::Dark, Palette::Dark),
    ] {
        let (mut driver, answers, _) = launch(appearance);
        let owner = driver.window_hwnd(W).unwrap();
        let popup = ask(&mut driver, save()).expect("drawn");
        driver.pump(SETTLE);
        let (layout, _) = parts_of(&driver.session().shared, popup).unwrap();
        let c = colors(palette);
        let (w, _, pixels) = capture(popup);
        let at = |x: i32, y: i32| rgb(pixels[(y * w + x) as usize]);
        let (card, command) = (layout.card, layout.command);
        let top = at(card.x + 8, layout.title.y - 8);
        assert!(near(top, c.top, 6), "{palette:?}: upper part {top:?}");
        let base = at(card.x + 8, command.bottom() - 6);
        assert!(near(base, c.base, 6), "{palette:?}: command area {base:?}");
        let save = layout.buttons[0];
        let fill = at(save.x + 6, save.y + 6);
        assert!(near(fill, c.accent, 10), "{palette:?}: Save {fill:?}");
        // The title: its most contrasting pixel reads on the card.
        let t = layout.title;
        let ink = (t.y..t.bottom())
            .flat_map(|y| (t.x..t.right()).map(move |x| (x, y)))
            .map(|(x, y)| at(x, y))
            .max_by(|a, b| {
                contrast_ratio(*a, c.top)
                    .partial_cmp(&contrast_ratio(*b, c.top))
                    .unwrap()
            })
            .unwrap();
        assert!(
            contrast_ratio(ink, c.top) >= 4.5,
            "{palette:?}: title {ink:?}"
        );
        // Outside the card: the window, dimmed.
        let under = pixel_of(owner, 2, 2);
        let dimmed = at(2, 2);
        let expected = super::widgets::composite(c.smoke, under);
        assert!(
            near(dimmed, expected, 6),
            "{palette:?}: {under:?} dimmed to {dimmed:?}, not {expected:?}"
        );
        driver.respond_to_next_alert(Some(2));
        wait(&mut driver, &answers, 1);
    }
}

/// Every label reads on its fill (4.5:1) and the check box's outline on
/// the card (3:1), light and dark, whatever the user's accent (the Default
/// button's label is black or white, whichever reads), and in each of
/// Windows 11's high-contrast themes (each fill with its system
/// foreground).
#[test]
fn every_label_reads_on_its_fill_whatever_the_accent() {
    let hex = |v: u32| Rgba::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
    // Aquatic, Desert, Dusk and Night sky: window, text, highlight,
    // highlight text, button face, button text.
    let themes = [
        (
            "Aquatic",
            [0x202020, 0xFFFFFF, 0x8EE3F0, 0x263B50, 0x202020, 0xFFFFFF],
        ),
        (
            "Desert",
            [0xFFFAEF, 0x3D3D3D, 0x903909, 0xFFF5E3, 0xFFFAEF, 0x3D3D3D],
        ),
        (
            "Dusk",
            [0x2D3236, 0xB6F6F0, 0xA1BFDE, 0x212D3B, 0x2D3236, 0xB6F6F0],
        ),
        (
            "Night sky",
            [0x000000, 0xFFFFFF, 0xD6B4FD, 0x2B2B2B, 0x000000, 0xFFEE32],
        ),
    ];
    for (name, [window, window_text, highlight, highlight_text, face, text]) in themes {
        let c = high_contrast_colors(SystemColors {
            window: hex(window),
            window_text: hex(window_text),
            highlight: hex(highlight),
            highlight_text: hex(highlight_text),
            button_face: hex(face),
            button_text: hex(text),
        });
        check_contrast(&c, name);
    }

    let accents = [
        Rgba::rgb(0, 120, 212),
        Rgba::rgb(255, 215, 0),
        Rgba::rgb(0, 0, 0),
        Rgba::rgb(255, 255, 255),
        Rgba::rgb(136, 23, 152),
        Rgba::rgb(0, 204, 106),
        Rgba::rgb(128, 128, 128),
    ];
    for accent in accents {
        super::appearance::ACCENT_OVERRIDE.with(|a| a.set(Some(accent)));
        for palette in [Palette::Light, Palette::Dark] {
            check_contrast(&colors(palette), &format!("{accent:?} {palette:?}"));
        }
    }
    super::appearance::ACCENT_OVERRIDE.with(|a| a.set(None));
}

fn check_contrast(c: &super::drawn_alert::Colors, name: &str) {
    for default in [false, true] {
        for (hot, pressed) in [(false, false), (true, false), (true, true)] {
            let (fill, label) = button_colors(c, default, hot, pressed);
            let ratio = contrast_ratio(label, fill);
            assert!(
                ratio >= 4.5,
                "{name} default {default} hot {hot} pressed {pressed}: \
                 {label:?} on {fill:?} is {ratio:.2}"
            );
        }
    }
    assert!(contrast_ratio(c.text, c.top) >= 4.5, "{name}: text");
    assert!(contrast_ratio(c.check_stroke, c.top) >= 3.0, "{name}: box");
    for style in [
        AlertStyle::Informational,
        AlertStyle::Warning,
        AlertStyle::Critical,
    ] {
        let (_, color) = style_icon(c, style);
        let ratio = contrast_ratio(color, c.top);
        assert!(
            ratio >= 3.0,
            "{name} {style:?}: icon {color:?} is {ratio:.2}"
        );
    }
}

/// Each style shows its icon before the title, as the task dialog shows
/// its main icon: an "i" in a circle in the accent, a triangle in the
/// caution colour, a cross in a circle in the critical colour; light and
/// dark.
#[test]
fn each_style_shows_its_icon_before_the_title() {
    let _serial = serial();
    for (appearance, palette) in [
        (WindowAppearance::Light, Palette::Light),
        (WindowAppearance::Dark, Palette::Dark),
    ] {
        let (mut driver, answers, _) = launch(appearance);
        let c = colors(palette);
        for (n, style) in [
            AlertStyle::Informational,
            AlertStyle::Warning,
            AlertStyle::Critical,
        ]
        .into_iter()
        .enumerate()
        {
            let popup = ask(&mut driver, save().style(style)).expect("drawn");
            driver.pump(SETTLE);
            let (layout, _) = parts_of(&driver.session().shared, popup).unwrap();
            let (icon, title) = (layout.icon, layout.title);
            assert!(icon.right() < title.x, "{style:?}: before the title");
            assert!(
                icon.y < title.bottom() && title.y < icon.bottom(),
                "{style:?}: beside it"
            );
            let (w, _, pixels) = capture(popup);
            let at = |x: i32, y: i32| rgb(pixels[(y * w + x) as usize]);
            let (_, color) = style_icon(&c, style);
            // Its colour, in a stroke's worth of the square.
            let inked = (icon.y..icon.bottom())
                .flat_map(|y| (icon.x..icon.right()).map(move |x| (x, y)))
                .filter(|&(x, y)| near(at(x, y), color, 40))
                .count();
            let area = (icon.w * icon.h) as usize;
            assert!(
                inked * 12 > area,
                "{palette:?} {style:?}: {inked} of {area} pixels in {color:?}"
            );
            // Its shape: a circle reaches the square's left edge halfway
            // down; the triangle does not.
            let (left, mid) = (icon.x + icon.w * 2 / 24, icon.y + icon.h / 2);
            let edge = (left - 1..=left + 1).any(|x| near(at(x, mid), color, 60));
            assert_eq!(
                edge,
                style != AlertStyle::Warning,
                "{palette:?} {style:?}: the left of the drawing"
            );
            driver.respond_to_next_alert(Some(2));
            wait(&mut driver, &answers, n + 1);
        }
    }
}

/// A blocking alert covers its window as the window changes size, the card
/// centred in it.
#[test]
fn a_drawn_alert_covers_its_window_as_it_is_resized() {
    let _serial = serial();
    let (mut driver, answers, _) = launch(WindowAppearance::Light);
    let owner = driver.window_hwnd(W).unwrap();
    let popup = ask(&mut driver, save()).expect("drawn");
    driver.resize_window(W, 640.0, 440.0).unwrap();
    driver.pump(SETTLE);
    let client = client_on_screen(owner);
    assert_eq!(screen_rect(popup), client);
    let (layout, _) = parts_of(&driver.session().shared, popup).unwrap();
    let width = client.right - client.left;
    assert!(
        (layout.card.x - (width - layout.card.w) / 2).abs() <= 1,
        "centred: {:?} in {width}",
        layout.card
    );
    driver.respond_to_next_alert(Some(2));
    wait(&mut driver, &answers, 1);
}

/// What the app changes under a blocking alert shows through it.
#[test]
fn the_window_under_a_drawn_alert_shows_what_the_app_changes() {
    let _serial = serial();
    let (mut driver, answers, blue) = launch(WindowAppearance::Light);
    let owner = driver.window_hwnd(W).unwrap();
    let popup = ask(&mut driver, save()).expect("drawn");
    let surface = nth(&driver, WidgetKind::Surface, 0);
    let block = screen_rect(driver.hwnd(surface).unwrap());
    let origin = client_on_screen(owner);
    let (x, y) = (block.left - origin.left + 4, block.top - origin.top + 4);
    let smoke = colors(Palette::Light).smoke;
    let before = pixel_of(popup, x, y);
    assert!(
        near(before, super::widgets::composite(smoke, RED), 8),
        "red, dimmed: {before:?}"
    );
    driver.core().handle().setter(&blue).set(true);
    driver.pump(SETTLE);
    let after = pixel_of(popup, x, y);
    assert!(
        near(after, super::widgets::composite(smoke, BLUE), 8),
        "blue, dimmed: {after:?}"
    );
    driver.respond_to_next_alert(Some(2));
    wait(&mut driver, &answers, 1);
}

/// A window moved to a display of another scale under a blocking alert
/// shows through it as it is drawn there: its new frames with its new
/// fonts. (The backdrop was once printed from the resize inside the DPI
/// change, before the widgets had their new fonts: 2x frames, 1x text.)
#[test]
fn the_window_under_a_drawn_alert_shows_at_its_new_scale() {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    };
    let _serial = serial();
    let (mut driver, answers, _) = launch(WindowAppearance::Light);
    let owner = driver.window_hwnd(W).unwrap();
    // Small enough at 2x for the hosted runner's 1024 x 768 screen: what
    // is off the screen does not paint.
    driver.resize_window(W, 360.0, 260.0).unwrap();
    // SAFETY: a move of a live window of this thread.
    unsafe {
        let _ = SetWindowPos(
            owner,
            None,
            0,
            0,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    driver.pump(SETTLE);
    let popup = ask(&mut driver, save()).expect("drawn");
    let (at_1x, parts) = parts_of(&driver.session().shared, popup).unwrap();
    let button_height = |hwnd: HWND| {
        let r = screen_rect(hwnd);
        r.bottom - r.top
    };
    let b1 = button_height(parts[3]);
    driver.simulate_scale(W, 2.0).unwrap();
    driver.pump(SETTLE);
    // The card at the window's new scale: twice the icon, the buttons and
    // the card (review round 1: the card kept the old scale's size).
    let (at_2x, _) = parts_of(&driver.session().shared, popup).unwrap();
    let doubled = |a: i32, b: i32, slack: i32| (b - 2 * a).abs() <= slack;
    assert!(
        doubled(at_1x.icon.w, at_2x.icon.w, 1) && doubled(at_1x.icon.h, at_2x.icon.h, 1),
        "icon {:?} then {:?}",
        at_1x.icon,
        at_2x.icon
    );
    let b2 = button_height(parts[3]);
    assert!(doubled(b1, b2, 2), "Save is {b1} then {b2} tall");
    assert!(
        doubled(at_1x.buttons[0].h, at_2x.buttons[0].h, 2),
        "{:?} then {:?}",
        at_1x.buttons[0],
        at_2x.buttons[0]
    );
    let near_double = |a: i32, b: i32| (b as f32 / a as f32 - 2.0).abs() < 0.15;
    assert!(
        near_double(at_1x.card.w, at_2x.card.w) && near_double(at_1x.card.h, at_2x.card.h),
        "card {:?} then {:?}",
        at_1x.card,
        at_2x.card
    );
    let smoke = colors(Palette::Light).smoke;
    let (w, h, shown) = capture(popup);
    let (ow, oh, window) = capture(owner);
    assert_eq!((w, h), (ow, oh), "the dialog covers the window");
    // The label, the Ask button and the field, above the card and its
    // shadow, as drawn now. (The label is what went stale: a static
    // control keeps the font it was given, which was the old DPI's when
    // the resize inside the DPI change printed the backdrop.)
    let (layout, _) = parts_of(&driver.session().shared, popup).unwrap();
    let above = (layout.card.y - 12).min(h);
    let origin = client_on_screen(owner);
    let mut total = 0;
    let mut wrong = 0;
    for kind in [WidgetKind::Label, WidgetKind::Button, WidgetKind::TextInput] {
        let r = screen_rect(driver.hwnd(nth(&driver, kind, 0)).unwrap());
        for y in (r.top - origin.top).max(0)..(r.bottom - origin.top).min(above) {
            for x in (r.left - origin.left).max(0)..(r.right - origin.left).min(w) {
                let i = (y * w + x) as usize;
                let expected = super::widgets::composite(smoke, rgb(window[i]));
                total += 1;
                if !near(rgb(shown[i]), expected, 8) {
                    wrong += 1;
                }
            }
        }
    }
    assert!(
        total > 2000,
        "the button and the field are in view: {total}"
    );
    assert!(
        wrong * 100 < total,
        "{wrong} of {total} pixels are not the window as it is now, dimmed"
    );
    driver.respond_to_next_alert(Some(2));
    wait(&mut driver, &answers, 1);
}

/// `NonBlocking`: the card alone, centred over its window, which stays
/// usable.
#[test]
fn a_non_blocking_drawn_alert_is_the_card_alone() {
    let _serial = serial();
    let (mut driver, answers, _) = launch(WindowAppearance::Light);
    let owner = driver.window_hwnd(W).unwrap();
    let popup = ask(&mut driver, save().behavior(AlertBehavior::NonBlocking)).expect("drawn");
    assert!(enabled(owner), "the window works");
    let (layout, _) = parts_of(&driver.session().shared, popup).unwrap();
    assert_eq!(
        (layout.card.x, layout.card.y),
        (0, 0),
        "the dialog is the card"
    );
    let (frame, client) = (screen_rect(popup), client_on_screen(owner));
    assert_eq!(
        (frame.right - frame.left, frame.bottom - frame.top),
        (layout.card.w, layout.card.h)
    );
    let centre = |r: RECT| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let (a, b) = (centre(frame), centre(client));
    assert!(
        (a.0 - b.0).abs() <= 1 && (a.1 - b.1).abs() <= 1,
        "{frame:?} over {client:?}"
    );
    driver.respond_to_next_alert(Some(0));
    wait(&mut driver, &answers, 1);
    assert_eq!(answers.borrow()[0].button, Some(0));
}

/// W7: the focused button is ringed while the keyboard is used and not after
/// a press of the pointer, both through the app's loop and each as often as it
/// changes.
#[test]
fn the_ring_in_a_drawn_alert_follows_the_input() {
    use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONDOWN, WM_LBUTTONUP};
    let _serial = serial();
    if super::appearance::high_contrast() {
        return;
    }
    let (mut driver, _answers, _) = launch(WindowAppearance::Light);
    let popup = ask(&mut driver, save()).expect("drawn");
    // Along the focused button's top edge: the ring's outer stroke, which is
    // nearly black, where a border or a fill is not.
    let ringed = |driver: &Win32TestDriver| {
        let (layout, parts) = parts_of(&driver.session().shared, popup).unwrap();
        // SAFETY: a plain query.
        let focus = unsafe { GetFocus() };
        let n = parts[3..].iter().position(|b| *b == focus);
        let r = layout.buttons[n.expect("a button has the focus")];
        let image = driver.drawn_alert_image(popup).unwrap();
        let dark = |x: i32| {
            let at = ((r.y * image.width as i32 + x) * 4) as usize;
            image.rgba[at..at + 3].iter().all(|c| *c < 0x30)
        };
        let across = r.x + 10..r.right() - 10;
        let count = across.clone().filter(|x| dark(*x)).count();
        assert!(count == 0 || count == across.len(), "part of a ring");
        count > 0
    };
    let press = |driver: &mut Win32TestDriver| {
        let (layout, _) = parts_of(&driver.session().shared, popup).unwrap();
        let at = LPARAM(((layout.title.y as isize) << 16) | layout.title.x as isize);
        for (message, held) in [(WM_LBUTTONDOWN, 1), (WM_LBUTTONUP, 0)] {
            // SAFETY: a post to a live window of this thread.
            unsafe { PostMessageW(Some(popup), message, WPARAM(held), at) }.unwrap();
        }
        driver.pump(SETTLE);
    };
    for round in 0..2 {
        press(&mut driver);
        assert!(!ringed(&driver), "after a press, round {round}");
        key(&mut driver, VK_TAB.0);
        assert!(ringed(&driver), "after Tab, round {round}");
    }
    driver.respond_to_next_alert(None);
    driver.pump(SETTLE * 2);
}
