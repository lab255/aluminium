//! Native tests for accessibility states (themed controls' surfaces,
//! `AccessibilitySelected`, `AccessibilityRequired`) and `ScrollToVisible`.

use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::WidgetKind;

use super::driver::Win32TestDriver;
use super::tests::{native, nth, screen_rect, serial, start, window, SETTLE};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus, VK_TAB};

/// Themed controls in every state the UI Automation tree must expose:
/// checked, value with range, selected item, disabled.
fn themed_controls() -> App {
    window(|| {
        ThemeScope::control_style(
            ControlStyle::Themed,
            Column::new()
                .padding(8.0)
                .gap(4.0)
                .child(Checkbox::new("Agree").checked(|| true))
                .child(Checkbox::new("Opt out"))
                .child(Switch::new().checked(|| true).a11y_label("Wi-Fi"))
                .child(Slider::new(0.0, 10.0).value(|| 2.5).a11y_label("Volume"))
                .child(ProgressBar::new().value(|| 0.4).a11y_label("Copying"))
                .child(
                    Select::new(["Small", "Medium", "Large"])
                        .selected(|| 1)
                        .a11y_label("Size"),
                )
                .child(Button::new("Disabled").enabled(|| false)),
        )
        .into()
    })
}

#[test]
fn themed_controls_expose_their_state_to_ui_automation_as_headless_does() {
    let _serial = serial();
    let headless = HeadlessUi::new(native(themed_controls())).a11y_tree();
    let driver = start(themed_controls());
    let tree = driver.a11y_tree().expect("UI Automation dump");
    println!("{tree}\n--- headless ---\n{headless}");
    for expected in [
        " checked",
        "value=2.5",
        "value=0.4",
        "selected=\"Medium\"",
        " disabled",
    ] {
        assert!(
            headless.contains(expected),
            "the reference lacks {expected}"
        );
        assert!(
            tree.contains(expected),
            "UI Automation lacks {expected}:\n{tree}"
        );
    }
    assert_eq!(tree, headless, "the themed controls' UIA tree differs");
}

#[test]
fn selected_and_required_reach_ui_automation() {
    let _serial = serial();
    let app = || {
        window(|| {
            Column::new()
                .child(
                    Surface::new()
                        .width(60.0)
                        .height(20.0)
                        .a11y_label("Row")
                        .a11y_selected(true),
                )
                .child(TextInput::new().a11y_label("Email").a11y_required(true))
                .child(Surface::new().width(60.0).height(20.0).a11y_label("Other"))
                .into()
        })
    };
    let driver = start(app());
    let tree = driver.a11y_tree().expect("UI Automation dump");
    println!("{tree}");
    let line = |name: &str| {
        tree.lines()
            .find(|l| l.contains(&format!("{name:?}")))
            .unwrap_or_else(|| panic!("no {name}:\n{tree}"))
            .to_string()
    };
    assert!(line("Row").ends_with(" selected") || line("Row").contains(" selected "));
    assert!(line("Email").contains(" required"));
    assert!(!line("Other").contains("selected"));
    assert_eq!(tree, HeadlessUi::new(native(app())).a11y_tree());
}

/// A list row's subtitle reaches UI Automation in the row's name, which
/// Narrator reads at once, not as its help text (phase 5b-7); the app can
/// make it the help instead.
#[test]
fn a_list_rows_subtitle_is_in_its_ui_automation_name() {
    let _serial = serial();
    let app = || {
        window(|| {
            List::new(
                || vec![1u32, 2, 3],
                |id| *id,
                |id| match id {
                    1 => ListRow::new("vm 1").subtitle("Running"),
                    2 => ListRow::new("vm 2")
                        .subtitle("Stopped")
                        .subtitle_accessibility(SubtitleAccessibility::Description),
                    _ => ListRow::new("vm 3"),
                },
            )
            .label("Machines")
            .into()
        })
    };
    let driver = start(app());
    let tree = driver.a11y_tree().expect("UI Automation dump");
    let has = |line: &str| tree.lines().any(|l| l.trim() == line);
    assert!(has(r#"list-item "vm 1, Running""#), "{tree}");
    assert!(has(r#"list-item "vm 2" help="Stopped""#), "{tree}");
    assert!(has(r#"list-item "vm 3""#), "{tree}");
    assert_eq!(tree, HeadlessUi::new(native(app())).a11y_tree());
}

#[test]
fn scroll_to_visible_scrolls_the_least_distance_after_the_batch() {
    let _serial = serial();
    let handle = FocusHandle::new();
    let target = handle.clone();
    let driver_app = window(move || {
        let handle = target.clone();
        let mut rows = Column::new();
        for i in 0..30 {
            let row = Button::new(format!("Row {i}")).height(28.0);
            rows = rows.child(if i == 24 {
                row.focus_handle(&handle)
            } else {
                row
            });
        }
        let reveal = handle.clone();
        Column::new()
            .child(Button::new("Reveal").on_click(move || reveal.scroll_to_visible()))
            .child(Scroll::new(rows).height(200.0))
            .into()
    });
    let mut driver = start(driver_app);
    let scroll = nth(&driver, WidgetKind::Scroll, 0);
    let row = (0..40)
        .map(|n| nth(&driver, WidgetKind::Button, n))
        .find(|id| driver.snapshot(*id).and_then(|s| s.text).as_deref() == Some("Row 24"))
        .expect("row 24");
    let view = screen_rect(driver.hwnd(scroll).unwrap());
    let before = screen_rect(driver.hwnd(row).unwrap());
    assert!(before.top >= view.bottom, "row 24 starts out of view");
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.pump(SETTLE);
    let after = screen_rect(driver.hwnd(row).unwrap());
    // In view, and by the least distance: its bottom meets the viewport's.
    assert!(
        after.top >= view.top && after.bottom <= view.bottom,
        "{after:?} in {view:?}"
    );
    assert!(
        (after.bottom - view.bottom).abs() <= 1,
        "scrolled further than needed: {after:?} in {view:?}"
    );
    let _ = handle;
}

/// R5-W1: a window with a native button above a scroll view whose text
/// field lies below the fold, in a theme whose field has 10 points of
/// chrome above and below its editor (so revealing only the editor leaves
/// the field's bottom 10 points under the fold). The button focuses the
/// field when pressed, if `focus_on_click`.
fn field_below_the_fold(focus_on_click: bool) -> Win32TestDriver {
    let handle = FocusHandle::new();
    let target = handle.clone();
    let app = window(move || {
        let handle = target.clone();
        let rows = Column::new().child(Surface::new().height(600.0)).child(
            TextInput::new()
                .a11y_label("Below")
                .width(200.0)
                .focus_handle(&handle),
        );
        let focus = handle.clone();
        Column::new()
            // Native, so the test can focus and press it (a themed button
            // is drawn).
            .child(
                Button::new("Before")
                    .control_style(ControlStyle::Native)
                    .on_click(move || {
                        if focus_on_click {
                            focus.focus();
                        }
                    }),
            )
            .child(Scroll::new(rows).height(200.0))
            .into()
    })
    .theme(ThemeSource::computed(|| {
        use_theme().with(|t| {
            let mut t = t.clone().with_control_style(ControlStyle::Themed);
            let padding = t
                .components
                .text_field
                .rest
                .padding
                .get_or_insert(Insets::all(0.0));
            padding.top = aluminium_core::theme::Length::Points(10.0);
            padding.bottom = aluminium_core::theme::Length::Points(10.0);
            t
        })
    }));
    let mut driver = Win32TestDriver::new(app).expect("start the Win32 backend");
    driver.pump(SETTLE);
    driver
}

/// The field around the editor, out of view to begin with.
fn field_out_of_view(driver: &Win32TestDriver) -> (HWND, HWND, RECT) {
    use windows::Win32::UI::WindowsAndMessaging::GetParent;
    let scroll = nth(driver, WidgetKind::Scroll, 0);
    let editor = driver.hwnd(nth(driver, WidgetKind::TextInput, 0)).unwrap();
    // SAFETY: a plain query on a live window.
    let field = unsafe { GetParent(editor) }.unwrap();
    assert!(
        driver
            .session()
            .shared
            .state
            .borrow()
            .content
            .widgets
            .values()
            .any(|w| w.hwnd == field && w.field_chrome),
        "the editor is not in a field's chrome"
    );
    let view = screen_rect(driver.hwnd(scroll).unwrap());
    assert!(
        screen_rect(field).top >= view.bottom,
        "the field starts out of view"
    );
    (editor, field, view)
}

/// The whole field, chrome and all, is in view, its bottom on the view's.
fn assert_whole_field_shown(editor: HWND, field: HWND, view: RECT, how: &str) {
    let after = screen_rect(field);
    let inner = screen_rect(editor);
    // SAFETY: a plain query.
    let scale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(field) } as f32 / 96.0;
    assert!(
        after.bottom - inner.bottom >= (8.0 * scale) as i32,
        "{how}: the editor {inner:?} is not well inside its field {after:?}"
    );
    assert!(
        after.top >= view.top && after.bottom <= view.bottom,
        "{how}: the field {after:?} is not in {view:?}"
    );
    assert!(
        (after.bottom - view.bottom).abs() <= 1,
        "{how}: {after:?} in {view:?}"
    );
}

/// R5-W1: Tab onto a text field below the fold brings the whole field
/// into view (border and bottom stroke), not only the editor inside its
/// chrome, with no app code asking for it.
#[test]
fn tab_onto_a_field_below_the_fold_reveals_its_whole_chrome() {
    let _serial = serial();
    let mut driver = field_below_the_fold(false);
    let (editor, field, view) = field_out_of_view(&driver);
    let before = nth(&driver, WidgetKind::Button, 0);
    // SAFETY: a live window of this thread; focused directly, so nothing
    // is revealed on the way.
    unsafe {
        let _ = SetFocus(Some(driver.hwnd(before).unwrap()));
    }
    driver.pump(SETTLE);
    driver.press_key(before, VK_TAB.0);
    driver.pump(SETTLE);
    // SAFETY: a plain query.
    assert_eq!(unsafe { GetFocus() }, editor, "Tab did not reach the field");
    assert_whole_field_shown(editor, field, view, "Tab");
}

/// R5-W1: focus the app moves (`FocusHandle::focus`) reveals the whole
/// field as keyboard focus does.
#[test]
fn focusing_a_field_below_the_fold_reveals_its_whole_chrome() {
    let _serial = serial();
    let mut driver = field_below_the_fold(true);
    let (editor, field, view) = field_out_of_view(&driver);
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.pump(SETTLE);
    // SAFETY: a plain query.
    assert_eq!(unsafe { GetFocus() }, editor, "the field was not focused");
    assert_whole_field_shown(editor, field, view, "FocusHandle::focus");
}

/// R5-W1: focus that moves with no key, no pointer and no app code
/// reveals the whole field too. An assistive technology's focus comes so:
/// UI Automation's `SetFocus` on a standard control, through the system's
/// accessible object (`accSelect` with `SELFLAG_TAKEFOCUS`), ends in a
/// plain `SetFocus` on the control, as the driver's `Focus` does.
#[test]
fn focus_from_outside_the_app_on_a_field_below_the_fold_reveals_its_whole_chrome() {
    let _serial = serial();
    let mut driver = field_below_the_fold(false);
    let (editor, field, view) = field_out_of_view(&driver);
    driver.perform(nth(&driver, WidgetKind::TextInput, 0), NativeAction::Focus);
    driver.pump(SETTLE);
    // SAFETY: a plain query.
    assert_eq!(unsafe { GetFocus() }, editor, "the field was not focused");
    assert_whole_field_shown(editor, field, view, "Focus");
}

/// R5-W1: a pointer press focuses what is under the pointer and does not
/// scroll: a field half under the fold, pressed where it shows, stays put.
#[test]
fn pressing_a_field_half_under_the_fold_does_not_scroll_it() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP};
    let _serial = serial();
    let mut driver = field_below_the_fold(false);
    let shared = driver.session().shared.clone();
    let scroll = nth(&driver, WidgetKind::Scroll, 0);
    let editor = driver.hwnd(nth(&driver, WidgetKind::TextInput, 0)).unwrap();
    let view = screen_rect(driver.hwnd(scroll).unwrap());
    // Scrolled until the editor's middle is on the fold: its top half in
    // view, its bottom half and the field's bottom chrome under it.
    let shown = screen_rect(editor);
    let at = super::frames::snapshot_scroll(&shared, scroll).unwrap().0;
    super::frames::scroll_to(
        &shared,
        scroll,
        at + (shown.top + shown.bottom) / 2 - view.bottom,
    );
    driver.pump(SETTLE);
    let shown = screen_rect(editor);
    assert!(
        shown.top < view.bottom && shown.bottom > view.bottom,
        "the editor {shown:?} is not half under the fold of {view:?}"
    );
    let offset = || super::frames::snapshot_scroll(&shared, scroll).unwrap().0;
    let before = offset();
    // Pressed two pixels into its visible part, through the message loop
    // as a user's click is delivered.
    let at = LPARAM((2 | (2 << 16)) as isize);
    // SAFETY: posting to a live window of this thread.
    unsafe {
        let _ = PostMessageW(
            Some(editor),
            WM_LBUTTONDOWN,
            WPARAM(1), /* MK_LBUTTON */
            at,
        );
        let _ = PostMessageW(Some(editor), WM_LBUTTONUP, WPARAM(0), at);
    }
    driver.pump(SETTLE);
    // SAFETY: a plain query.
    assert_eq!(
        unsafe { GetFocus() },
        editor,
        "the press did not focus the field"
    );
    assert_eq!(offset(), before, "the press scrolled the field into view");
}

/// What a drag focuses stays under the pointer for as long as it is held,
/// not only while the press is delivered, and is revealed again after a
/// release, a cancellation and a lost capture.
#[test]
fn focus_during_a_drag_does_not_scroll_until_the_pointer_is_let_go() {
    use aluminium_core::protocol::{Modifiers, PointerButton, PointerMask, PointerPhase};
    let _serial = serial();
    for end in ["release", "cancel", "lost capture"] {
        let inner = FocusHandle::new();
        let target = inner.clone();
        let app = window(move || {
            let (handle, focus) = (target.clone(), target.clone());
            // The scroll view fills the window, whatever its own height: the
            // inner surface starts below the window's 360 points.
            let tall = Surface::new()
                .height(700.0)
                .on_pointer_events(PointerMask::PRESS | PointerMask::DRAG, move |event| {
                    if event.phase == PointerPhase::Move {
                        focus.focus();
                    }
                })
                .child(Surface::new().height(600.0))
                .child(
                    Surface::new()
                        .height(40.0)
                        .a11y_label("Inner")
                        .focusable(true)
                        .focus_handle(&handle),
                );
            Scroll::new(tall).into()
        });
        let mut driver = Win32TestDriver::new(app).expect("start the Win32 backend");
        driver.pump(SETTLE);
        let shared = driver.session().shared.clone();
        let scroll = nth(&driver, WidgetKind::Scroll, 0);
        let offset = || super::frames::snapshot_scroll(&shared, scroll).unwrap().0;
        let page = aluminium_core::protocol::WindowId(1);
        let (from, to, left) = ((50.0, 50.0), (60.0, 60.0), PointerButton::Primary);
        let none = Modifiers::NONE;
        driver.pointer_down(page, from, left, none).unwrap();
        driver.pointer_move(page, to, none).unwrap();
        driver.pump(SETTLE);
        assert!(inner.is_focused(), "{end}: the drag focused nothing");
        assert_eq!(offset(), 0, "{end}: scrolled under a held pointer");
        match end {
            "release" => driver.pointer_up(page, to, left, none).unwrap(),
            "cancel" => driver.cancel_pointer(),
            // SAFETY: a plain call on this thread.
            _ => unsafe {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
            },
        }
        driver.pump(SETTLE);
        assert_eq!(offset(), 0, "{end}: scrolled as it ended");
        let id = inner.widget().expect("the inner surface");
        super::focus::request_focus(&shared, id);
        super::focus::apply_focus_request(&shared.shell.shared);
        driver.pump(SETTLE);
        assert!(offset() > 0, "{end}: not revealed afterwards");
    }
}

/// An overlay scroll view (the Fluent default, no `WS_VSCROLL`) keeps UI
/// Automation's Scroll pattern: percentages and view size from its state,
/// and `SetScrollPercent` and `Scroll` move it.
#[test]
fn an_overlay_scroll_view_has_the_ui_automation_scroll_pattern() {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationScrollPattern, ScrollAmount_LargeIncrement,
        ScrollAmount_NoAmount, UIA_ScrollPatternId, UIA_ScrollPatternNoScroll,
    };
    use windows::Win32::UI::WindowsAndMessaging::WS_VSCROLL;
    let _serial = serial();
    let driver = start(window(|| {
        Scroll::new((0..40).fold(Column::new(), |c, i| {
            c.child(Text::new(format!("Row {i}")).height(20.0))
        }))
        .into()
    }));
    let shared = driver.session().shared.clone();
    let id = nth(&driver, WidgetKind::Scroll, 0);
    let hwnd = driver.hwnd(id).unwrap();
    // SAFETY: a plain query on a live window.
    let style = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowLongW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::GWL_STYLE,
        )
    } as u32;
    assert_eq!(style & WS_VSCROLL.0, 0, "not an overlay scroll view");
    let offset = || super::frames::snapshot_scroll(&shared, id).unwrap();
    let _com = super::util::ComGuard::init();
    // SAFETY: COM on this thread; standard in-process activation and
    // calls on live objects.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).expect("UIA");
        let element = automation.ElementFromHandle(hwnd).expect("the view");
        let scroll: IUIAutomationScrollPattern = element
            .GetCurrentPatternAs(UIA_ScrollPatternId)
            .expect("the Scroll pattern");
        assert!(scroll.CurrentVerticallyScrollable().unwrap().as_bool());
        assert!(!scroll.CurrentHorizontallyScrollable().unwrap().as_bool());
        assert_eq!(scroll.CurrentVerticalScrollPercent().unwrap(), 0.0);
        assert_eq!(
            scroll.CurrentHorizontalScrollPercent().unwrap(),
            UIA_ScrollPatternNoScroll
        );
        let (_, _, page, max) = offset();
        let size = scroll.CurrentVerticalViewSize().unwrap();
        let want = 100.0 * page as f64 / (page + max) as f64;
        assert!((size - want).abs() < 0.01, "view size {size}, not {want}");
        scroll
            .SetScrollPercent(UIA_ScrollPatternNoScroll, 50.0)
            .expect("SetScrollPercent");
        let (at, _, _, max) = offset();
        assert!((at - max / 2).abs() <= 1, "50% is {at} of {max}");
        assert!((scroll.CurrentVerticalScrollPercent().unwrap() - 50.0).abs() < 1.0);
        scroll
            .Scroll(ScrollAmount_NoAmount, ScrollAmount_LargeIncrement)
            .expect("Scroll");
        let (after, _, page, _) = offset();
        assert_eq!(after, (at + page).min(max), "a page down");
        assert!(
            scroll
                .SetScrollPercent(10.0, UIA_ScrollPatternNoScroll)
                .is_err(),
            "a horizontal request is not refused"
        );
    }
}

/// The `RangeValue` pattern (minimum, maximum, value) of the element named
/// `name` in `window`, and its window handle.
fn uia_range(window: windows::Win32::Foundation::HWND, name: &str) -> (f64, f64, f64, isize) {
    use windows::core::BSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationRangeValuePattern, TreeScope_Descendants,
        UIA_ControlTypePropertyId, UIA_NamePropertyId, UIA_RangeValuePatternId,
        UIA_SliderControlTypeId,
    };
    let _com = super::util::ComGuard::init();
    // SAFETY: COM on this thread; standard in-process activation and
    // calls on live objects.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).expect("UIA");
        let root = automation
            .ElementFromHandle(window)
            .expect("window element");
        let condition = automation
            .CreateAndCondition(
                &automation
                    .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(BSTR::from(name)))
                    .expect("name condition"),
                &automation
                    .CreatePropertyCondition(
                        UIA_ControlTypePropertyId,
                        &VARIANT::from(UIA_SliderControlTypeId.0),
                    )
                    .expect("type condition"),
            )
            .expect("and condition");
        let element = root
            .FindFirst(TreeScope_Descendants, &condition)
            .expect("a slider element with that name");
        let range: IUIAutomationRangeValuePattern = element
            .GetCurrentPatternAs(UIA_RangeValuePatternId)
            .expect("the RangeValue pattern");
        (
            range.CurrentMinimum().expect("Minimum"),
            range.CurrentMaximum().expect("Maximum"),
            range.CurrentValue().expect("Value"),
            element.CurrentNativeWindowHandle().expect("handle").0 as isize,
        )
    }
}

#[test]
fn a_themed_slider_exposes_its_range_to_ui_automation() {
    use aluminium_core::protocol::{Mutation, Prop};
    let _serial = serial();
    let driver = start(themed_controls());
    let window = driver.window_hwnd(driver.windows()[0]).expect("window");
    let (min, max, value, handle) = uia_range(window, "Volume");
    assert_eq!((min, max, value), (0.0, 10.0, 2.5));
    // A range and value change reaches the pattern.
    let id = driver
        .widgets()
        .into_iter()
        .find(|&id| driver.hwnd(id).is_some_and(|h| h.0 as isize == handle))
        .expect("the slider's widget");
    super::batch::apply_batch(
        &driver.session().shared.shell.shared,
        vec![
            Mutation::SetProp {
                id,
                prop: Prop::Range {
                    min: 5.0,
                    max: 50.0,
                },
            },
            Mutation::SetProp {
                id,
                prop: Prop::Value(20.0),
            },
        ],
    )
    .expect("apply");
    let (min, max, value, _) = uia_range(window, "Volume");
    assert_eq!((min, max, value), (5.0, 50.0, 20.0));
}

/// Review round 2, minor: an enabled themed slider's `RangeValue` is
/// writable (`SetValue` sets it through the core, once), and an
/// indeterminate themed progress bar reports no value.
#[test]
fn a_themed_sliders_range_value_is_writable_and_indeterminate_progress_has_none() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use windows::core::BSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationRangeValuePattern, TreeScope_Descendants,
        UIA_NamePropertyId, UIA_RangeValuePatternId,
    };
    let _serial = serial();
    let changes = Rc::new(RefCell::new(Vec::<f64>::new()));
    let c = changes.clone();
    let mut driver = start(window(move || {
        let c = c.clone();
        ThemeScope::control_style(
            ControlStyle::Themed,
            Column::new()
                .padding(8.0)
                .gap(4.0)
                .child(
                    Slider::new(0.0, 10.0)
                        .value(|| 2.5)
                        .on_change(move |v| c.borrow_mut().push(v))
                        .a11y_label("Volume")
                        .width(200.0),
                )
                .child(ProgressBar::new().indeterminate(|| true).a11y_label("Busy")),
        )
        .into()
    }));
    let window = driver.window_hwnd(driver.windows()[0]).expect("window");
    let _com = super::util::ComGuard::init();
    // SAFETY: COM on this thread; standard in-process activation and
    // calls on live objects.
    let (automation, root) = unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).expect("UIA");
        let root = automation
            .ElementFromHandle(window)
            .expect("window element");
        (automation, root)
    };
    let find = |name: &str| unsafe {
        let condition = automation
            .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(BSTR::from(name)))
            .expect("condition");
        root.FindFirst(TreeScope_Descendants, &condition)
            .expect("the element")
    };
    // SAFETY: COM calls on live objects.
    unsafe {
        let range: IUIAutomationRangeValuePattern = find("Volume")
            .GetCurrentPatternAs(UIA_RangeValuePatternId)
            .expect("RangeValue");
        assert!(!range.CurrentIsReadOnly().expect("IsReadOnly").as_bool());
        range.SetValue(7.5).expect("SetValue");
        driver.pump(SETTLE);
        let got = changes.borrow().clone();
        assert_eq!(got.len(), 1, "one change: {got:?}");
        assert!((got[0] - 7.5).abs() < 0.05, "set to {got:?}");
        let busy = find("Busy")
            .GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId);
        assert!(busy.is_err(), "an indeterminate progress bar has a value");
    }
}

/// The window handle of the element named `name` in `window`.
fn uia_handle(
    window: windows::Win32::Foundation::HWND,
    name: &str,
) -> windows::Win32::Foundation::HWND {
    use windows::core::BSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_NamePropertyId,
    };
    let _com = super::util::ComGuard::init();
    // SAFETY: COM on this thread; calls on live objects.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).expect("UIA");
        let root = automation
            .ElementFromHandle(window)
            .expect("window element");
        let condition = automation
            .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(BSTR::from(name)))
            .expect("condition");
        root.FindFirst(TreeScope_Descendants, &condition)
            .expect("the element")
            .CurrentNativeWindowHandle()
            .expect("handle")
    }
}

/// The window's own accessible object (what `WM_GETOBJECT` returns,
/// before any annotation layer). Call with COM initialised.
pub(super) fn own_acc(
    hwnd: windows::Win32::Foundation::HWND,
) -> windows::Win32::UI::Accessibility::IAccessible {
    use windows::core::Interface;
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Accessibility::{IAccessible, ObjectFromLresult};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, OBJID_CLIENT, WM_GETOBJECT};
    // SAFETY: a synchronous WM_GETOBJECT to a live window of this thread,
    // and the documented way to take its object.
    unsafe {
        let result: LRESULT = SendMessageW(
            hwnd,
            WM_GETOBJECT,
            Some(WPARAM(0)),
            Some(LPARAM(OBJID_CLIENT.0 as isize)),
        );
        assert_ne!(result.0, 0, "the window answers WM_GETOBJECT itself");
        let mut raw = std::ptr::null_mut();
        ObjectFromLresult(result, &IAccessible::IID, WPARAM(0), &mut raw).expect("object");
        IAccessible::from_raw(raw)
    }
}

/// The MSAA state the window's own accessible object reports.
fn own_acc_state(hwnd: windows::Win32::Foundation::HWND) -> i32 {
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::WindowsAndMessaging::CHILDID_SELF;
    let _com = super::util::ComGuard::init();
    // SAFETY: a COM call on a live object.
    let state =
        unsafe { own_acc(hwnd).get_accState(&VARIANT::from(CHILDID_SELF as i32)) }.expect("state");
    i32::try_from(&state).expect("an integer state")
}

/// The widget whose window is `hwnd`.
fn widget_of(
    driver: &super::driver::Win32TestDriver,
    hwnd: windows::Win32::Foundation::HWND,
) -> aluminium_core::protocol::WidgetId {
    driver
        .widgets()
        .into_iter()
        .find(|&id| driver.hwnd(id) == Some(hwnd))
        .expect("a widget for the window")
}

/// The custom accessibility objects read the UI thread's state (`Rc`,
/// `RefCell`), so they are apartment-bound: no `IAgileObject` and no
/// free-threaded marshaler, and COM marshals other apartments' calls to
/// the UI thread.
#[test]
fn the_custom_accessibility_objects_are_not_agile() {
    use windows::core::{IUnknown, Interface, GUID};
    use windows::Win32::System::Com::IAgileObject;
    // IMarshal (the free-threaded marshaler answers it).
    const IID_IMARSHAL: GUID = GUID::from_u128(0x00000003_0000_0000_c000_000000000046);
    let _serial = serial();
    let driver = start(themed_controls());
    let window = driver.window_hwnd(driver.windows()[0]).expect("window");
    let shared = &driver.session().shared;
    let _com = super::util::ComGuard::init();
    let check = |what: &str, object: IUnknown| {
        assert!(object.cast::<IAgileObject>().is_err(), "{what} is agile");
        let mut raw = std::ptr::null_mut();
        // SAFETY: a plain QueryInterface; a returned reference is released.
        let marshal = unsafe { object.query(&IID_IMARSHAL, &mut raw) };
        if marshal.is_ok() {
            // SAFETY: QueryInterface returned an owned IMarshal reference.
            drop(unsafe { IUnknown::from_raw(raw) });
        }
        assert!(marshal.is_err(), "{what} marshals itself");
    };
    // A clickable surface's IAccessible (the themed checkbox).
    check(
        "the surface's IAccessible",
        own_acc(uia_handle(window, "Agree")).cast().unwrap(),
    );
    // The range provider (the themed slider) and the heading provider.
    let volume = uia_handle(window, "Volume");
    assert!(super::uia_provider::is_range(shared, volume));
    check(
        "the range provider",
        super::uia_provider::provider(shared, volume, super::uia_provider::Role::Heading)
            .unwrap()
            .cast()
            .unwrap(),
    );
    let agree = uia_handle(window, "Agree");
    check(
        "the heading provider",
        super::uia_provider::provider(shared, agree, super::uia_provider::Role::Heading)
            .unwrap()
            .cast()
            .unwrap(),
    );
    check(
        "the web area provider",
        super::uia_provider::provider(shared, agree, super::uia_provider::Role::WebArea)
            .unwrap()
            .cast()
            .unwrap(),
    );
}

/// `AccessibilityRequired` on themed controls reaches UI Automation's
/// IsRequiredForForm, both ways: on a clickable surface (the MSAA
/// annotations) and on a themed slider (its own range provider).
#[test]
fn required_on_a_themed_control_reaches_ui_automation() {
    use aluminium_core::protocol::{Mutation, Prop};
    use windows::core::BSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_NamePropertyId,
    };
    let _serial = serial();
    let driver = start(themed_controls());
    let window = driver.window_hwnd(driver.windows()[0]).expect("window");
    let _com = super::util::ComGuard::init();
    // SAFETY: COM on this thread; standard in-process activation.
    let automation: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.expect("UIA");
    let required = |name: &str| -> bool {
        // SAFETY: COM calls on live objects.
        unsafe {
            let root = automation
                .ElementFromHandle(window)
                .expect("window element");
            let condition = automation
                .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(BSTR::from(name)))
                .expect("condition");
            root.FindFirst(TreeScope_Descendants, &condition)
                .expect("the element")
                .CurrentIsRequiredForForm()
                .expect("IsRequiredForForm")
                .as_bool()
        }
    };
    for name in ["Agree", "Volume"] {
        let id = widget_of(&driver, uia_handle(window, name));
        assert!(!required(name), "{name} starts optional");
        for on in [true, false] {
            super::batch::apply_batch(
                &driver.session().shared.shell.shared,
                vec![Mutation::SetProp {
                    id,
                    prop: Prop::AccessibilityRequired(on),
                }],
            )
            .expect("apply");
            assert_eq!(
                required(name),
                on,
                "{name} after AccessibilityRequired({on})"
            );
        }
    }
}

/// WS-2C item 2: a themed control's surface reports its state from its own
/// props on its own accessible object (not only through the window's
/// annotations): checked, and unavailable once disabled.
#[test]
fn a_themed_checkboxs_own_accessible_object_reports_its_state() {
    use aluminium_core::protocol::{Mutation, Prop};
    const UNAVAILABLE: i32 = 0x1;
    const CHECKED: i32 = 0x10;
    let _serial = serial();
    let driver = start(themed_controls());
    let window = driver.window_hwnd(driver.windows()[0]).expect("window");
    let agree = uia_handle(window, "Agree");
    let state = own_acc_state(agree);
    assert_ne!(state & CHECKED, 0, "checked: {state:#x}");
    assert_eq!(state & UNAVAILABLE, 0, "enabled: {state:#x}");
    let id = driver
        .widgets()
        .into_iter()
        .find(|&id| driver.hwnd(id) == Some(agree))
        .expect("the checkbox's surface");
    super::batch::apply_batch(
        &driver.session().shared.shell.shared,
        vec![Mutation::SetProp {
            id,
            prop: Prop::Enabled(false),
        }],
    )
    .expect("apply");
    let state = own_acc_state(agree);
    assert_ne!(state & UNAVAILABLE, 0, "disabled: {state:#x}");
}

/// A disabled themed control (here a segmented control, a surface) is a
/// disabled window: the driver and UI Automation report it disabled, and
/// enabling it again restores both.
#[test]
fn a_disabled_themed_surface_is_disabled_natively() {
    use aluminium_core::protocol::{Mutation, Prop};
    use windows::core::BSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_NamePropertyId,
    };
    let _serial = serial();
    let driver = start(window(|| {
        ThemeScope::control_style(
            ControlStyle::Themed,
            aluminium_core::controls::Segmented::new(["Day", "Week"])
                .enabled(false)
                .a11y_label("Range"),
        )
        .into()
    }));
    let window = driver.window_hwnd(driver.windows()[0]).expect("window");
    let surface = widget_of(&driver, uia_handle(window, "Range"));
    let _com = super::util::ComGuard::init();
    // SAFETY: COM on this thread; standard in-process activation.
    let automation: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.expect("UIA");
    let uia_enabled = || -> bool {
        // SAFETY: COM calls on live objects.
        unsafe {
            let condition = automation
                .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(BSTR::from("Range")))
                .expect("condition");
            automation
                .ElementFromHandle(window)
                .expect("window element")
                .FindFirst(TreeScope_Descendants, &condition)
                .expect("the element")
                .CurrentIsEnabled()
                .expect("IsEnabled")
                .as_bool()
        }
    };
    assert!(
        !driver.snapshot(surface).unwrap().enabled,
        "disabled window"
    );
    assert!(!uia_enabled(), "UIA reports it disabled");
    super::batch::apply_batch(
        &driver.session().shared.shell.shared,
        vec![Mutation::SetProp {
            id: surface,
            prop: Prop::Enabled(true),
        }],
    )
    .expect("apply");
    assert!(driver.snapshot(surface).unwrap().enabled, "enabled again");
    assert!(uia_enabled(), "UIA reports it enabled");
}

/// A themed segmented control and a themed radio group are groups with the
/// Selection pattern, and their options radio buttons with SelectionItem:
/// an assistive technology reads which one is selected and chooses another,
/// through the app, unless the control is disabled.
#[test]
fn a_themed_choice_exposes_its_options_to_ui_automation() {
    use aluminium_core::controls::Segmented;
    use std::cell::RefCell;
    use std::rc::Rc;
    use windows::core::BSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationSelectionItemPattern,
        IUIAutomationSelectionPattern, TreeScope_Children, TreeScope_Descendants,
        UIA_NamePropertyId, UIA_RadioButtonControlTypeId, UIA_SelectionItemPatternId,
        UIA_SelectionPatternId,
    };
    let _serial = serial();
    let chosen = Rc::new(RefCell::new(Vec::<(&str, usize)>::new()));
    let c = chosen.clone();
    let mut driver = start(window(move || {
        let view = signal(0usize);
        let size = signal(1usize);
        let (c1, c2, c3) = (c.clone(), c.clone(), c.clone());
        ThemeScope::control_style(
            ControlStyle::Themed,
            Column::new()
                .padding(8.0)
                .gap(8.0)
                .child(
                    Segmented::new(["Day", "Week", "Month"])
                        .selected(move || view.get())
                        .on_select(move |i| {
                            c1.borrow_mut().push(("View", i));
                            view.set(i);
                        })
                        .a11y_label("View"),
                )
                .child(
                    RadioGroup::new(["Small", "Large"])
                        .selected(move || size.get())
                        .on_select(move |i| {
                            c2.borrow_mut().push(("Size", i));
                            size.set(i);
                        })
                        .a11y_label("Size"),
                )
                .child(
                    Segmented::new(["On", "Off"])
                        .selected(|| 0)
                        .on_select(move |i| c3.borrow_mut().push(("Locked", i)))
                        .enabled(|| false)
                        .a11y_label("Locked"),
                ),
        )
        .into()
    }));
    let window = driver.window_hwnd(driver.windows()[0]).expect("window");
    let _com = super::util::ComGuard::init();
    // SAFETY: COM on this thread; standard in-process activation and
    // calls on live objects, here and below.
    let automation: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.expect("UIA");
    let group = |name: &str| unsafe {
        let condition = automation
            .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(BSTR::from(name)))
            .expect("condition");
        automation
            .ElementFromHandle(window)
            .expect("window element")
            .FindFirst(TreeScope_Descendants, &condition)
            .unwrap_or_else(|e| panic!("no element named {name}: {e}"))
    };
    let options = |name: &str| -> Vec<IUIAutomationElement> {
        unsafe {
            let all = automation.CreateTrueCondition().expect("condition");
            let found = group(name)
                .FindAll(TreeScope_Children, &all)
                .expect("children");
            (0..found.Length().expect("length"))
                .map(|i| found.GetElement(i).expect("element"))
                .collect()
        }
    };
    let item = |e: &IUIAutomationElement| -> IUIAutomationSelectionItemPattern {
        unsafe { e.GetCurrentPatternAs(UIA_SelectionItemPatternId) }.expect("SelectionItem")
    };
    // The options' names, the selected one by its own word, and by the group's.
    let read = |name: &str| unsafe {
        let names: Vec<String> = options(name)
            .iter()
            .map(|e| {
                assert_eq!(
                    e.CurrentControlType().unwrap(),
                    UIA_RadioButtonControlTypeId
                );
                let r = e.CurrentBoundingRectangle().unwrap();
                assert!(r.right > r.left && r.bottom > r.top, "{name}: {r:?}");
                e.CurrentName().unwrap().to_string()
            })
            .collect();
        let selected: Vec<String> = options(name)
            .iter()
            .filter(|e| item(e).CurrentIsSelected().unwrap().as_bool())
            .map(|e| e.CurrentName().unwrap().to_string())
            .collect();
        let pattern: IUIAutomationSelectionPattern = group(name)
            .GetCurrentPatternAs(UIA_SelectionPatternId)
            .expect("Selection");
        assert!(!pattern.CurrentCanSelectMultiple().unwrap().as_bool());
        let by_group = pattern.GetCurrentSelection().expect("selection");
        assert_eq!(by_group.Length().unwrap(), 1, "{name}");
        let by_group = by_group.GetElement(0).unwrap().CurrentName().unwrap();
        assert_eq!(selected, [by_group.to_string()], "{name}");
        (names.join(" "), selected.concat())
    };
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(read("View"), pair("Day Week Month", "Day"));
    assert_eq!(read("Size"), pair("Small Large", "Large"));
    assert_eq!(read("Locked"), pair("On Off", "On"));
    // SAFETY: as above.
    unsafe { item(&options("View")[2]).Select() }.expect("Select");
    driver.run_for(SETTLE);
    assert_eq!(read("View"), pair("Day Week Month", "Month"));
    unsafe { item(&options("Size")[0]).Select() }.expect("Select");
    driver.run_for(SETTLE);
    assert_eq!(read("Size"), pair("Small Large", "Small"));
    let refused = unsafe { item(&options("Locked")[1]).Select() };
    assert!(refused.is_err(), "a disabled control was changed");
    driver.run_for(SETTLE);
    assert_eq!(read("Locked"), pair("On Off", "On"));
    assert_eq!(*chosen.borrow(), [("View", 2), ("Size", 0)]);
}

/// A host thread in the multithreaded apartment: COM may call the choice's
/// provider on any thread of it, here a UI Automation client's own. The
/// provider does its work on the UI thread all the same: it sees the
/// group's keyboard focus (which belongs to the UI thread) and its Select
/// reaches the app.
#[test]
fn a_themed_choice_answers_a_client_thread_of_a_multithreaded_host_from_the_ui_thread() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use windows::core::BSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationSelectionItemPattern, TreeScope_Children,
        TreeScope_Descendants, UIA_NamePropertyId, UIA_SelectionItemPatternId,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
    let _serial = serial();
    std::thread::spawn(|| {
        // SAFETY: initialization of this fresh thread's apartment,
        // balanced below.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        assert!(hr.is_ok(), "joining the MTA: {hr:?}");
        {
            let chosen = Rc::new(RefCell::new(Vec::<usize>::new()));
            let c = chosen.clone();
            let mut driver = start(window(move || {
                let view = signal(0usize);
                let c = c.clone();
                ThemeScope::control_style(
                    ControlStyle::Themed,
                    Column::new().padding(8.0).child(
                        RadioGroup::new(["Day", "Week", "Month"])
                            .selected(move || view.get())
                            .on_select(move |i| {
                                c.borrow_mut().push(i);
                                view.set(i);
                            })
                            .a11y_label("View"),
                    ),
                )
                .into()
            }));
            let window = driver.window_hwnd(driver.windows()[0]).expect("window");
            let group = uia_handle(window, "View");
            // SAFETY: a live window of this thread.
            unsafe { SetFocus(Some(group)) }.expect("focus the group");
            driver.run_for(SETTLE);
            // SAFETY: plain query.
            assert_eq!(unsafe { GetFocus() }, group, "the group has the focus");
            let window = window.0 as isize;
            let client = std::thread::spawn(move || {
                // SAFETY: this thread's own apartment, balanced below.
                let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                assert!(hr.is_ok(), "client joining the MTA: {hr:?}");
                // SAFETY: standard in-process activation and plain calls
                // on live objects.
                let seen = unsafe {
                    let automation: IUIAutomation =
                        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).expect("UIA");
                    let condition = automation
                        .CreatePropertyCondition(
                            UIA_NamePropertyId,
                            &VARIANT::from(BSTR::from("View")),
                        )
                        .expect("condition");
                    let group = automation
                        .ElementFromHandle(HWND(window as *mut _))
                        .expect("window element")
                        .FindFirst(TreeScope_Descendants, &condition)
                        .expect("the group");
                    let all = automation.CreateTrueCondition().expect("condition");
                    let found = group.FindAll(TreeScope_Children, &all).expect("options");
                    let options: Vec<_> = (0..found.Length().unwrap())
                        .map(|i| found.GetElement(i).unwrap())
                        .collect();
                    let names: Vec<String> = options
                        .iter()
                        .map(|e| e.CurrentName().unwrap().to_string())
                        .collect();
                    let focused: Vec<bool> = options
                        .iter()
                        .map(|e| e.CurrentHasKeyboardFocus().unwrap().as_bool())
                        .collect();
                    let item: IUIAutomationSelectionItemPattern = options[1]
                        .GetCurrentPatternAs(UIA_SelectionItemPatternId)
                        .expect("item");
                    let selected = item.Select().map_err(|e| e.code());
                    (names, focused, selected)
                };
                // SAFETY: balances the call above; every interface is gone.
                unsafe { CoUninitialize() };
                seen
            });
            let (names, focused, selected) = super::tests::pump_until_joined(&mut driver, client);
            driver.run_for(SETTLE);
            assert_eq!(names, ["Day", "Week", "Month"]);
            assert_eq!(
                focused,
                [true, false, false],
                "the selected option has the group's keyboard focus"
            );
            assert_eq!(selected, Ok(()));
            assert_eq!(*chosen.borrow(), [1]);
        }
        // SAFETY: balances the successful call above.
        unsafe { CoUninitialize() };
    })
    .join()
    .expect("the host thread");
}

/// An option element a client keeps names one option: once the options
/// change it is no longer available (its Select clicks nothing), and the
/// group tells listeners its children changed.
#[test]
fn a_kept_option_is_gone_once_the_options_change() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use windows::core::{implement, BSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER, SAFEARRAY};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationSelectionItemPattern,
        IUIAutomationStructureChangedEventHandler, IUIAutomationStructureChangedEventHandler_Impl,
        StructureChangeType, StructureChangeType_ChildrenInvalidated, TreeScope_Children,
        TreeScope_Descendants, TreeScope_Subtree, UIA_NamePropertyId, UIA_SelectionItemPatternId,
        UIA_E_ELEMENTNOTAVAILABLE,
    };

    #[implement(IUIAutomationStructureChangedEventHandler)]
    struct Changes(Arc<Mutex<Vec<StructureChangeType>>>);
    impl IUIAutomationStructureChangedEventHandler_Impl for Changes_Impl {
        fn HandleStructureChangedEvent(
            &self,
            _sender: windows::core::Ref<IUIAutomationElement>,
            change: StructureChangeType,
            _runtime_id: *const SAFEARRAY,
        ) -> windows::core::Result<()> {
            self.0.lock().unwrap().push(change);
            Ok(())
        }
    }

    let _serial = serial();
    let chosen = Rc::new(RefCell::new(Vec::<usize>::new()));
    let items = signal(vec![
        "Day".to_string(),
        "Week".to_string(),
        "Month".to_string(),
    ]);
    let c = chosen.clone();
    let mut driver = start(window(move || {
        let c = c.clone();
        ThemeScope::control_style(
            ControlStyle::Themed,
            Column::new().padding(8.0).child(
                RadioGroup::dynamic(move || items.get())
                    .selected(|| 0)
                    .on_select(move |i| c.borrow_mut().push(i))
                    .a11y_label("View"),
            ),
        )
        .into()
    }));
    let window = driver.window_hwnd(driver.windows()[0]).expect("window");
    let _com = super::util::ComGuard::init();
    let changes = Arc::new(Mutex::new(Vec::new()));
    // SAFETY: COM on this thread; in-process activation and plain calls on
    // live objects, here and below.
    let (automation, group, kept) = unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).expect("UIA");
        let condition = automation
            .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(BSTR::from("View")))
            .expect("condition");
        let group = automation
            .ElementFromHandle(window)
            .expect("window element")
            .FindFirst(TreeScope_Descendants, &condition)
            .expect("the group");
        let all = automation.CreateTrueCondition().expect("condition");
        let kept = group
            .FindAll(TreeScope_Children, &all)
            .expect("options")
            .GetElement(1)
            .expect("Week");
        assert_eq!(kept.CurrentName().unwrap().to_string(), "Week");
        let handler: IUIAutomationStructureChangedEventHandler = Changes(changes.clone()).into();
        automation
            .AddStructureChangedEventHandler(&group, TreeScope_Subtree, None, &handler)
            .expect("listen");
        (automation, group, kept)
    };
    let item: IUIAutomationSelectionItemPattern =
        // SAFETY: as above.
        unsafe { kept.GetCurrentPatternAs(UIA_SelectionItemPatternId) }.expect("item");
    // The same place now holds another option.
    driver
        .core()
        .handle()
        .setter(&items)
        .set(vec!["Year".to_string(), "Day".to_string()]);
    driver.run_for(SETTLE);
    let now = driver
        .widgets()
        .into_iter()
        .filter_map(|id| driver.snapshot(id))
        .filter_map(|s| s.text)
        .collect::<Vec<_>>();
    assert!(
        now.iter().any(|t| t == "Year"),
        "the options changed: {now:?}"
    );
    let gone = windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32);
    // SAFETY: as above.
    assert_eq!(unsafe { item.Select() }.map_err(|e| e.code()), Err(gone));
    // SAFETY: as above.
    assert_eq!(
        unsafe { kept.CurrentName() }
            .map(|n| n.to_string())
            .map_err(|e| e.code()),
        Err(gone)
    );
    driver.run_for(SETTLE);
    assert_eq!(
        *chosen.borrow(),
        [] as [usize; 0],
        "a kept option clicked another"
    );
    // The new options are there to find.
    // SAFETY: as above.
    let names: Vec<String> = unsafe {
        let all = automation.CreateTrueCondition().expect("condition");
        let found = group.FindAll(TreeScope_Children, &all).expect("options");
        (0..found.Length().unwrap())
            .map(|i| {
                found
                    .GetElement(i)
                    .unwrap()
                    .CurrentName()
                    .unwrap()
                    .to_string()
            })
            .collect()
    };
    assert_eq!(names, ["Year", "Day"]);
    let invalidated = driver.pump_until(std::time::Duration::from_secs(5), |_| {
        changes
            .lock()
            .unwrap()
            .contains(&StructureChangeType_ChildrenInvalidated)
    });
    // SAFETY: as above.
    unsafe { automation.RemoveAllEventHandlers() }.expect("stop listening");
    assert!(
        invalidated,
        "no structure change: {:?}",
        changes.lock().unwrap()
    );
}

/// #96's review: Win32 told the core nothing of its scroll offset, so a
/// popover anchored to a button revealed in a scrolled view opened at the
/// button's unscrolled layout position, below the window. With the
/// geometry installed (`frames::Win32Geometry`) it opens beside the button
/// where Win32 shows it; and the driver reads back whether a widget shows
/// through its scroll view (`Win32TestDriver::scrolled_into_view`).
#[test]
fn a_popover_anchored_in_a_scrolled_view_opens_at_the_anchor_on_screen() {
    let _serial = serial();
    let driver_app = App::new().window(
        Window::new("Scrolled", || {
            let anchor = FocusHandle::new();
            let (a, reveal) = (anchor.clone(), anchor.clone());
            Column::new()
                .child(Button::new("Reveal").on_click(move || reveal.scroll_to_visible()))
                .child(
                    Scroll::new(
                        Column::new()
                            .child(Spacer::fixed(600.0))
                            .child(Button::new("Deep").focus_handle(&anchor).on_click(move || {
                                Popover::new(|| Text::new("Details").into())
                                    .anchor(&a)
                                    .show();
                            }))
                            .child(Spacer::fixed(600.0)),
                    )
                    .height(240.0),
                )
                .into()
        })
        .size(400.0, 300.0),
    );
    let mut driver = start(driver_app);
    let button = |driver: &super::driver::Win32TestDriver, text: &str| {
        (0..3)
            .map(|n| nth(driver, WidgetKind::Button, n))
            .find(|id| driver.snapshot(*id).and_then(|s| s.text).as_deref() == Some(text))
            .unwrap_or_else(|| panic!("no {text:?} button"))
    };
    let deep = button(&driver, "Deep");
    assert_eq!(driver.scrolled_into_view(deep), Some(false), "starts below");
    driver.perform(button(&driver, "Reveal"), NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(driver.scrolled_into_view(deep), Some(true), "revealed");
    let a = driver.window_frame(deep).expect("the anchor's frame");
    assert!(a.y + a.height <= 300.0, "{a:?} is on screen");
    driver.perform(deep, NativeAction::Click);
    driver.pump(SETTLE);
    let details = (0..4)
        .map(|n| nth(&driver, WidgetKind::Label, n))
        .find(|id| driver.snapshot(*id).and_then(|s| s.text).as_deref() == Some("Details"))
        .expect("the popover opened");
    let d = driver.window_frame(details).expect("the popover's frame");
    let gap = aluminium_core::view::POPOVER_GAP;
    let below = d.y >= a.y + a.height + gap - 1.0;
    let above = d.y + d.height <= a.y - gap + 1.0;
    assert!(
        (below || above) && d.y >= 0.0 && d.y + d.height <= 300.0,
        "{d:?} beside the anchor on screen {a:?}, inside the window"
    );
    assert!(
        (d.y - (a.y + a.height)).abs() < 120.0 || (a.y - (d.y + d.height)).abs() < 120.0,
        "{d:?} near the anchor {a:?}, not at its unscrolled place"
    );
}
