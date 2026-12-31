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
        oleacc("after the page");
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

/// What oleacc has in this process, and whether an annotation arrives.
fn oleacc(what: &str) {
    use windows::core::{w, Interface, PCWSTR};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;
    // SAFETY: plain queries; a window of this thread's own.
    unsafe {
        let oleacc = GetModuleHandleW(w!("oleacc.dll")).map(|m| m.0 as usize);
        let core = GetModuleHandleW(w!("uiautomationcore.dll")).map(|m| m.0 as usize);
        println!("## {what}: oleacc {oleacc:x?} core {core:x?}");
        let mut at = None;
        while let Ok(next) = FindWindowExW(Some(HWND_MESSAGE), at, None, None) {
            let mut pid = 0;
            let thread = GetWindowThreadProcessId(next, Some(&mut pid));
            if pid == std::process::id() {
                let (mut class, mut title) = ([0u16; 200], [0u16; 200]);
                let n = GetClassNameW(next, &mut class) as usize;
                let m = GetWindowTextW(next, &mut title) as usize;
                println!(
                    "   {:?} thread {thread} class {} title {}",
                    next.0,
                    String::from_utf16_lossy(&class[..n]),
                    String::from_utf16_lossy(&title[..m])
                );
            }
            at = Some(next);
        }
        println!(
            "   this thread {}",
            windows::Win32::System::Threading::GetCurrentThreadId()
        );
        let _com = super::util::ComGuard::init();
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("its text"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let services: IAccPropServices =
            CoCreateInstance(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER).unwrap();
        let set = services.SetHwndPropStr(
            hwnd,
            OBJID_CLIENT.0 as u32,
            0,
            PROPID_ACC_NAME,
            w!("annotated"),
        );
        let mut object: Option<IAccessible> = None;
        let got = AccessibleObjectFromWindow(
            hwnd,
            OBJID_CLIENT.0 as u32,
            &IAccessible::IID,
            &mut object as *mut _ as *mut _,
        );
        let name = object.map(|o| o.get_accName(&VARIANT::from(0i32)));
        println!("   set {set:?} object {got:?} name {name:?}");
        let own = SetPropW(
            hwnd,
            w!("MSAA_*OWN"),
            Some(windows::Win32::Foundation::HANDLE(std::ptr::dangling_mut())),
        );
        println!(
            "   own prop {own:?} {:?}",
            GetPropW(hwnd, w!("MSAA_*OWN")).0
        );
        extern "system" fn each(
            _: HWND,
            name: PCWSTR,
            _: windows::Win32::Foundation::HANDLE,
        ) -> windows::core::BOOL {
            // SAFETY: an atom or a string of the system's.
            unsafe {
                if name.0 as usize > 0xffff {
                    println!("   prop {:?}", name.to_string());
                } else {
                    println!("   atom {:x}", name.0 as usize);
                }
            }
            true.into()
        }
        EnumPropsW(hwnd, Some(each));
        let _ = DestroyWindow(hwnd);
    }
}

/// One session: a page comes, goes, and new controls come after.
#[test]
fn e_page_gone_in_one_session() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let dir = pages();
    let url = file_url(&dir, "a.html");
    let step = signal(0u32);
    let mut driver = start(
        App::new().window(
            Window::new("Read", move || {
                let url = url.clone();
                Dyn::new(move || {
                    let on = step.get();
                    let drawn = Column::new()
                        .child(Checkbox::new("Agree").checked(|| true).a11y_required(true))
                        .child(Slider::new(0.0, 10.0).value(|| 2.5).a11y_label("Volume"))
                        .child(
                            Segmented::new(["Day", "Week", "Month"])
                                .selected(|| 0)
                                .on_select(|_| {})
                                .a11y_label("View"),
                        );
                    let all =
                        Column::new().child(ThemeScope::control_style(ControlStyle::Themed, drawn));
                    let url = url.clone();
                    match on {
                        1 => all.child(WebView::new(move || url.clone())).into(),
                        _ => all.into(),
                    }
                })
                .into()
            })
            .size(480.0, 420.0),
        ),
    );
    let window = driver.window_hwnd(WindowId(1)).unwrap();
    oleacc("first");
    report(window, "first");
    driver.core().handle().setter(&step).set(1);
    driver.pump(super::tests::SETTLE);
    let page = nth(&driver, WidgetKind::WebView, 0);
    driver.wait_for_web_page(page, WAIT).expect("the page");
    oleacc("page");
    report(window, "page");
    driver.core().handle().setter(&step).set(2);
    driver.run_for(Duration::from_millis(3000));
    oleacc("gone");
    report(window, "gone");
    outside(&mut driver);
}

/// Two sessions, neither with a page.
#[test]
fn f_two_sessions() {
    let _serial = serial();
    read(false, false);
    oleacc("between");
    read(false, false);
    oleacc("after");
}

/// The first has a page.
#[test]
fn g_a_session_after_a_page() {
    let _serial = serial();
    if runtime() {
        oleacc("before");
        read(true, false);
        oleacc("between");
        read(false, false);
        oleacc("after");
    }
}

/// COM stays between them.
#[test]
fn h_com_stays() {
    let _serial = serial();
    let _com = super::util::ComGuard::init();
    if runtime() {
        read(true, false);
        oleacc("between");
        read(false, false);
        oleacc("after");
    }
}

/// A page first, on a thread of its own that has ended.
#[test]
fn i_thread_ended() {
    let _serial = serial();
    if runtime() {
        std::thread::spawn(|| read(true, false)).join().unwrap();
        oleacc("between");
        read(false, false);
        oleacc("after");
    }
}

/// The page is there first, and nothing was annotated before; `prepare` runs
/// before the app, `leave` whether the page goes before the controls come.
fn page_first(prepare: impl FnOnce(), leave: bool) {
    let _serial = serial();
    if !runtime() {
        return;
    }
    prepare();
    let dir = pages();
    let url = file_url(&dir, "a.html");
    let step = signal(0u32);
    let mut driver = start(
        App::new().window(
            Window::new("Read", move || {
                let url = url.clone();
                Dyn::new(move || {
                    let url = url.clone();
                    let page = move || WebView::new(move || url.clone());
                    let controls = || {
                        Column::new()
                            .child(Checkbox::new("Agree").checked(|| true).a11y_required(true))
                            .child(Slider::new(0.0, 10.0).value(|| 2.5).a11y_label("Volume"))
                    };
                    let themed =
                        move || ThemeScope::control_style(ControlStyle::Themed, controls());
                    match step.get() {
                        0 => Column::new().child(page()).into(),
                        1 => Column::new().child(themed()).child(page()).into(),
                        _ => Column::new().child(themed()).into(),
                    }
                })
                .into()
            })
            .size(480.0, 420.0),
        ),
    );
    let window = driver.window_hwnd(WindowId(1)).unwrap();
    let page = nth(&driver, WidgetKind::WebView, 0);
    driver.wait_for_web_page(page, WAIT).expect("the page");
    driver
        .core()
        .handle()
        .setter(&step)
        .set(if leave { 2 } else { 1 });
    driver.run_for(Duration::from_millis(1500));
    report(window, "controls after the page");
    oleacc("controls");
    outside(&mut driver);
}

#[test]
fn j_controls_beside_a_page() {
    page_first(|| {}, false);
}

#[test]
fn k_controls_after_a_page() {
    page_first(|| {}, true);
}

#[test]
fn l_the_service_before() {
    let _com = super::util::ComGuard::init();
    let mut kept = None;
    page_first(
        || {
            // SAFETY: standard activation.
            let made: windows::core::Result<IAccPropServices> =
                unsafe { CoCreateInstance(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER) };
            kept = made.ok();
        },
        false,
    );
}

#[test]
fn m_an_annotation_before() {
    page_first(|| oleacc("before"), false);
}

#[test]
fn n_oleacc_first_after() {
    let _serial = serial();
    if runtime() {
        the_page_alone();
        oleacc("after a page alone");
    }
}

fn the_page_alone() {
    let dir = pages();
    let url = file_url(&dir, "a.html");
    let mut driver = start(App::new().window(Window::new("Read", move || {
        let url = url.clone();
        WebView::new(move || url.clone()).into()
    })));
    oleacc("before the page is up");
    let page = nth(&driver, WidgetKind::WebView, 0);
    driver.wait_for_web_page(page, WAIT).expect("the page");
    oleacc("the page is up");
}
