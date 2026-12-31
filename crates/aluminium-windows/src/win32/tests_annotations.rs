//! Annotations (`a11y.rs`) in a process with a web view, as another process
//! reads them, which is what a screen reader is.
//!
//! What is tried is the order of the process's first annotation and its first
//! WebView2, so the app of each test runs in a process of its own: one
//! annotation or web view of another test would decide it.

use std::time::{Duration, Instant};

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::WidgetKind;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2Controller, ICoreWebView2Environment,
};
use webview2_com::{
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
};

use windows::core::{w, BSTR, HSTRING, PCWSTR};
use windows::Win32::Foundation::{E_POINTER, HWND};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, OBJID_CLIENT, WINDOW_EX_STYLE, WS_POPUP,
};

use super::driver::Win32TestDriver;
use super::tests::{nth, start, window};
use super::tests_announcements::{copy, in_a_child, PART};
use super::tests_web_view::{file_url, pages, runtime, Pages, WAIT};

/// What another process prints before what it reads.
const READ: &str = "@read ";

/// The other process: what it reads of the window that `PART` has.
#[test]
fn reader() {
    let Some(hwnd) = std::env::var(PART)
        .ok()
        .and_then(|p| p.parse::<isize>().ok())
    else {
        return;
    };
    // The test's own line has begun, and has no end yet.
    println!();
    let _com = super::util::ComGuard::init();
    // SAFETY: COM on this thread; calls on live objects.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).expect("UIA");
        let root = automation
            .ElementFromHandle(HWND(hwnd as *mut _))
            .expect("the window");
        let all = automation.CreateTrueCondition().unwrap();
        for name in ["Agree", "Volume"] {
            let named = VARIANT::from(BSTR::from(name));
            let named = automation.CreatePropertyCondition(UIA_NamePropertyId, &named);
            let Ok(e) = root.FindFirst(TreeScope_Descendants, &named.unwrap()) else {
                println!("{READ}{name}: not found");
                continue;
            };
            println!(
                "{READ}{name}: type {}, required {}, {} inside",
                e.CurrentControlType().unwrap().0,
                e.CurrentIsRequiredForForm().unwrap().as_bool(),
                e.FindAll(TreeScope_Children, &all)
                    .unwrap()
                    .Length()
                    .unwrap()
            );
        }
    }
}

/// The controls of [`controls`] are read as they are: a check box and not the
/// text in it, required, and a slider without the windows that only draw it.
fn assert_read(driver: &mut Win32TestDriver) {
    let hwnd = driver.window_hwnd(driver.windows()[0]).expect("window").0 as isize;
    let mut reader = copy("win32::tests_annotations::reader", &hwnd.to_string())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("the reader runs");
    // It asks this thread.
    let until = Instant::now() + Duration::from_secs(30);
    while reader.try_wait().expect("wait").is_none() {
        if Instant::now() > until {
            let _ = reader.kill();
            panic!("the reader still runs after 30 s");
        }
        driver.run_for(Duration::from_millis(5));
    }
    let said = reader.wait_with_output().expect("its output").stdout;
    let said = String::from_utf8_lossy(&said).into_owned();
    let read: Vec<&str> = said.lines().filter_map(|l| l.strip_prefix(READ)).collect();
    assert_eq!(
        read,
        [
            format!(
                "Agree: type {}, required true, 0 inside",
                UIA_CheckBoxControlTypeId.0
            ),
            format!(
                "Volume: type {}, required false, 0 inside",
                UIA_SliderControlTypeId.0
            ),
        ],
        "{said}"
    );
}

fn controls() -> View {
    ThemeScope::control_style(
        ControlStyle::Themed,
        Column::new()
            .child(Checkbox::new("Agree").checked(|| true).a11y_required(true))
            .child(Slider::new(0.0, 10.0).value(|| 2.5).a11y_label("Volume")),
    )
    .into()
}

/// An app that has a page and nothing else, until its signal is 1 (controls
/// beside the page) or 2 (controls and no page).
fn page_first() -> (Win32TestDriver, Signal<u32>, Pages) {
    let dir = pages();
    let url = file_url(&dir, "a.html");
    let step = signal(0u32);
    let mut driver = start(window(move || {
        let url = url.clone();
        Dyn::new(move || {
            let url = url.clone();
            let page = move || WebView::new(move || url.clone());
            match step.get() {
                0 => Column::new().child(page()).into(),
                1 => Column::new().child(controls()).child(page()).into(),
                _ => Column::new().child(controls()).into(),
            }
        })
        .into()
    }));
    let page = nth(&driver, WidgetKind::WebView, 0);
    driver.wait_for_web_page(page, WAIT).expect("the page");
    (driver, step, dir)
}

fn go(driver: &mut Win32TestDriver, step: &Signal<u32>, to: u32) {
    driver.core().handle().setter(step).set(to);
    driver.pump(super::tests::SETTLE);
}

#[test]
fn controls_that_come_beside_a_page_are_read_as_they_are() {
    in_a_child(
        "win32::tests_annotations::controls_that_come_beside_a_page_are_read_as_they_are",
        || {
            if runtime() {
                let (mut driver, step, _dir) = page_first();
                go(&mut driver, &step, 1);
                assert_read(&mut driver);
            }
        },
    );
}

#[test]
fn controls_that_come_after_a_page_are_read_as_they_are() {
    in_a_child(
        "win32::tests_annotations::controls_that_come_after_a_page_are_read_as_they_are",
        || {
            if runtime() {
                let (mut driver, step, _dir) = page_first();
                go(&mut driver, &step, 2);
                assert_read(&mut driver);
            }
        },
    );
}

/// The next app of the process has annotations too.
#[test]
fn an_app_after_one_with_a_page_is_read_as_it_is() {
    in_a_child(
        "win32::tests_annotations::an_app_after_one_with_a_page_is_read_as_it_is",
        || {
            if runtime() {
                drop(page_first());
                assert_read(&mut start(window(controls)));
            }
        },
    );
}

/// What the crate's documentation tells a program that has a WebView2 of its
/// own before Aluminium starts: one annotation first, on any window.
#[test]
fn a_host_with_a_web_view_annotates_a_window_before_it() {
    in_a_child(
        "win32::tests_annotations::a_host_with_a_web_view_annotates_a_window_before_it",
        || {
            if runtime() {
                let _com = super::util::ComGuard::init();
                annotate_a_window();
                let dir = pages();
                let _view = web_view_of_a_host(plain_window(), &dir);
                assert_read(&mut start(window(controls)));
            }
        },
    );
}

fn annotate_a_window() {
    let hwnd = plain_window();
    // SAFETY: standard activation, and a live window.
    unsafe {
        let services: IAccPropServices =
            CoCreateInstance(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER)
                .expect("the service");
        services
            .SetHwndPropStr(hwnd, OBJID_CLIENT.0 as u32, 0, PROPID_ACC_NAME, w!("mine"))
            .expect("the annotation");
        DestroyWindow(hwnd).expect("destroyed");
    }
}

fn plain_window() -> HWND {
    // SAFETY: a system class; the window ends with the process at the latest.
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            100,
            100,
            None,
            None,
            None,
            None,
        )
    }
    .expect("a window")
}

/// A WebView2 in `parent` that is not Aluminium's, with its data in `data`.
fn web_view_of_a_host(parent: HWND, data: &std::path::Path) -> ICoreWebView2Controller {
    let (tell, made) = std::sync::mpsc::channel::<ICoreWebView2Environment>();
    let folder = HSTRING::from(data.join("host").as_os_str());
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| {
            // SAFETY: the string outlives the call.
            unsafe {
                CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &folder, None, &handler)
            }
            .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |result, environment| {
            result?;
            let _ = tell.send(environment.ok_or(E_POINTER)?);
            Ok(())
        }),
    )
    .expect("the environment");
    let environment = made.recv().expect("the environment");
    let (tell, made) = std::sync::mpsc::channel();
    CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| {
            // SAFETY: a live window of this thread.
            unsafe { environment.CreateCoreWebView2Controller(parent, &handler) }
                .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |result, controller| {
            result?;
            let _ = tell.send(controller.ok_or(E_POINTER)?);
            Ok(())
        }),
    )
    .expect("the controller");
    made.recv().expect("the controller")
}
