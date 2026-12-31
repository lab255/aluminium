//! UI Automation as a client of its own reads it, in this process and in
//! another, with a web view and without.

use std::process::{Command, Stdio};
use std::time::Duration;

use aluminium_core::controls::Segmented;
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{WidgetKind, WindowId};

use super::driver::Win32TestDriver;
use super::tests::{nth, serial, start};
use super::tests_web_view::{file_url, pages, runtime, the_page_can_save_until_commit, WAIT};

use windows::core::BSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;

fn report(window: HWND, who: &str) {
    let _com = super::util::ComGuard::init();
    // SAFETY: COM on this thread; calls on live objects.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).expect("UIA");
        let root = automation.ElementFromHandle(window).expect("the window");
        let all = automation.CreateTrueCondition().unwrap();
        let tell = |e: &IUIAutomationElement, what: &str| {
            let toggle: Result<IUIAutomationTogglePattern, _> =
                e.GetCurrentPatternAs(UIA_TogglePatternId);
            let item: Result<IUIAutomationSelectionItemPattern, _> =
                e.GetCurrentPatternAs(UIA_SelectionItemPatternId);
            println!(
                "{who} {what}: {:?} type {:?} required {:?} toggle {} item {} aid {:?}\n      {}",
                e.CurrentName(),
                e.CurrentControlType().map(|t| t.0),
                e.CurrentIsRequiredForForm().map(|b| b.as_bool()),
                toggle.is_ok(),
                item.is_ok(),
                e.CurrentAutomationId(),
                e.CurrentProviderDescription().unwrap_or_default(),
            );
        };
        for name in ["Agree", "Volume", "View"] {
            let named = VARIANT::from(BSTR::from(name));
            let named = automation.CreatePropertyCondition(UIA_NamePropertyId, &named);
            match root.FindFirst(TreeScope_Descendants, &named.unwrap()) {
                Err(e) => println!("{who} {name}: not found {e}"),
                Ok(e) => {
                    tell(&e, name);
                    let children = e.FindAll(TreeScope_Children, &all).unwrap();
                    for i in 0..children.Length().unwrap() {
                        tell(&children.GetElement(i).unwrap(), "  child");
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "the other process"]
fn client() {
    let hwnd: isize = std::env::var("ALUMINIUM_UIA_WINDOW")
        .unwrap()
        .parse()
        .unwrap();
    report(HWND(hwnd as *mut _), "other process");
}

fn outside(driver: &mut Win32TestDriver) {
    let window = driver.window_hwnd(WindowId(1)).unwrap().0 as isize;
    let mut client = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "win32::tests_uia_client::client",
            "--ignored",
            "--nocapture",
        ])
        .env("ALUMINIUM_UIA_WINDOW", window.to_string())
        .stdout(Stdio::inherit())
        .spawn()
        .unwrap();
    while client.try_wait().unwrap().is_none() {
        driver.run_for(Duration::from_millis(5));
    }
}

fn read(web: bool, before: bool) {
    let dir = pages();
    let url = file_url(&dir, "a.html");
    let mut driver = start(
        App::new().window(
            Window::new("Read", move || {
                let url = url.clone();
                let view = signal(0usize);
                let drawn = Column::new()
                    .child(Checkbox::new("Agree").checked(|| true).a11y_required(true))
                    .child(Slider::new(0.0, 10.0).value(|| 2.5).a11y_label("Volume"))
                    .child(
                        Segmented::new(["Day", "Week", "Month"])
                            .selected(move || view.get())
                            .on_select(move |i| view.set(i))
                            .a11y_label("View"),
                    );
                let all =
                    Column::new().child(ThemeScope::control_style(ControlStyle::Themed, drawn));
                match web {
                    true => all.child(WebView::new(move || url.clone())).into(),
                    false => all.into(),
                }
            })
            .size(480.0, 420.0),
        ),
    );
    let window = driver.window_hwnd(WindowId(1)).unwrap();
    if before {
        report(window, "this process, before the page");
    }
    if web {
        let page = nth(&driver, WidgetKind::WebView, 0);
        driver.wait_for_web_page(page, WAIT).expect("the page");
    }
    outside(&mut driver);
    report(window, "this process");
}

#[test]
fn a_no_web_view() {
    let _serial = serial();
    read(false, false);
}

#[test]
fn b_web_view_gone() {
    if runtime() {
        the_page_can_save_until_commit();
        let _serial = serial();
        read(false, false);
    }
}

#[test]
fn c_web_view_there() {
    let _serial = serial();
    if runtime() {
        read(true, false);
    }
}

#[test]
fn d_client_first() {
    let _serial = serial();
    if runtime() {
        read(true, true);
    }
}
