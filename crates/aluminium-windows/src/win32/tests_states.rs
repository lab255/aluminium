//! Native tests for accessibility states (themed controls' surfaces,
//! `AccessibilitySelected`, `AccessibilityRequired`) and `ScrollToVisible`.

use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::WidgetKind;

use super::tests::{native, nth, screen_rect, serial, start, window, SETTLE};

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
    super::dispatch::apply_batch(
        &driver.session().shared,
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

/// The MSAA state the window's own accessible object reports (what
/// `WM_GETOBJECT` returns, before any annotation layer).
fn own_acc_state(hwnd: windows::Win32::Foundation::HWND) -> i32 {
    use windows::core::Interface;
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{IAccessible, ObjectFromLresult};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, CHILDID_SELF, OBJID_CLIENT, WM_GETOBJECT,
    };
    let _com = super::util::ComGuard::init();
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
        let acc = IAccessible::from_raw(raw);
        let state = acc
            .get_accState(&VARIANT::from(CHILDID_SELF as i32))
            .expect("state");
        i32::try_from(&state).expect("an integer state")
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
    super::dispatch::apply_batch(
        &driver.session().shared,
        vec![Mutation::SetProp {
            id,
            prop: Prop::Enabled(false),
        }],
    )
    .expect("apply");
    let state = own_acc_state(agree);
    assert_ne!(state & UNAVAILABLE, 0, "disabled: {state:#x}");
}
