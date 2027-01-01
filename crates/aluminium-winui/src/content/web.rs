//! The web views: where the rules of `aluminium-windows` ([`web_view`]) meet
//! WinUI's control for a page (`kinds/web_view.rs`).
//!
//! The rules listen to the page itself, whose calls come from the message loop
//! and not from inside XAML. So the core is asked about a navigation at once,
//! while the page waits.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::protocol::{WidgetId, WidgetKind};
use aluminium_windows::line::{Lent, Shell};
use aluminium_windows::web_view::{self, Answered, Controller, PageHost, WebViews};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
use webview2_com::{ContentLoadingEventHandler, NavigationCompletedEventHandler};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows_core::{EventRevoker, Interface};
use windows_future::AsyncOperationCompletedHandler;
use windows_time::TimeSpan;

use super::widgets::Widget;
use super::windows::Inside;
use super::WinUiContent;
use crate::bindings::{
    CoreWebView2, CoreWebView2Environment, CoreWebView2InitializedEventArgs, DispatcherTimer,
    IWebView22, WebView2,
};
use crate::handler;
use crate::xaml::local::on_thread;
use crate::xaml::Result;

/// Of WebView2's header for what has both kinds of objects: the page that the
/// rules are written for, of the page that WinUI's control has
/// (`ICoreWebView2Interop2::GetComICoreWebView2`).
#[windows_core::interface("b151ad7c-cfb0-4ecf-b9b2-afca868581a6")]
unsafe trait ICoreWebView2Interop2: windows_core::IUnknown {
    unsafe fn com_page(&self, object: *mut *mut c_void) -> windows_core::HRESULT;
}

/// Where a page is shown, and its timers.
pub(super) struct Host {
    widget: Rc<Widget>,
    alarms: RefCell<HashMap<usize, (DispatcherTimer, EventRevoker)>>,
    /// Tells when the control has its page.
    ready: RefCell<Option<EventRevoker>>,
}

impl Drop for Host {
    fn drop(&mut self) {
        // A clock goes on by itself, also with nobody to hear it.
        for (clock, _) in self.alarms.get_mut().values() {
            let _ = clock.Stop();
        }
    }
}

/// A control that has its page.
#[derive(Clone)]
pub(super) struct Page {
    widget: Rc<Widget>,
    control: WebView2,
    view: ICoreWebView2,
}

impl Controller for Page {
    fn webview(&self) -> ::windows::core::Result<ICoreWebView2> {
        Ok(self.view.clone())
    }

    fn show(&self, on: bool) {
        if let Some(place) = self.widget.control.as_web() {
            let _ = place.show(on);
        }
    }

    fn close(&self) {
        if let Some(place) = self.widget.control.as_web() {
            let _ = place.keep_focus();
        }
        // Its browser may be gone.
        let _ = self.control.Close();
    }
}

/// An error of the bindings', for WebView2's.
fn other(error: windows_core::Error) -> ::windows::core::Error {
    ::windows::core::HRESULT(error.code().0).into()
}

fn page_of(core: &CoreWebView2) -> Result<ICoreWebView2> {
    let core = core.cast::<ICoreWebView2Interop2>()?;
    let mut raw = std::ptr::null_mut();
    // SAFETY: `raw` is ours to write to, and then has a reference for us.
    unsafe {
        core.com_page(&mut raw).ok()?;
        Ok(<ICoreWebView2 as ::windows::core::Interface>::from_raw(raw))
    }
}

impl PageHost for WinUiContent {
    type Env = CoreWebView2Environment;
    type Controller = Page;
    type Host = Rc<Host>;

    fn web(&self) -> &RefCell<WebViews<Self>> {
        &self.web
    }

    fn shell(&self) -> &Shell {
        &self.shell
    }

    fn start_environment(
        self: &Rc<Self>,
        done: Answered<Self::Env>,
    ) -> ::windows::core::Result<()> {
        let folder = web_view::user_data_folder();
        let folder = String::from_utf16_lossy(&folder);
        let start = || {
            let folder = folder.trim_end_matches('\0');
            let starting = CoreWebView2Environment::CreateWithOptionsAsync("", folder, None)?;
            let (answer, done) = (starting.clone(), RefCell::new(Some(done)));
            let started = on_thread(move || {
                if let Some(done) = done.take() {
                    done(answer.GetResults().map_err(other));
                }
            });
            starting.SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| {
                started.run();
                Ok(())
            }))
        };
        start().map_err(other)
    }

    fn make_controller(
        self: &Rc<Self>,
        env: &Self::Env,
        _id: WidgetId,
        host: &Self::Host,
        done: Answered<Self::Controller>,
    ) -> ::windows::core::Result<()> {
        let start = || {
            let Some(place) = host.widget.control.as_web() else {
                return Ok(());
            };
            let control = place.to_start()?;
            let (widget, of) = (host.widget.clone(), control.clone());
            let done = RefCell::new(Some(done));
            let ready = control.CoreWebView2Initialized(handler!(
                move |args: CoreWebView2InitializedEventArgs| {
                    let page = || {
                        args.Exception()?.ok()?;
                        Ok(Page {
                            widget: widget.clone(),
                            control: of.clone(),
                            view: page_of(&of.CoreWebView2()?)?,
                        })
                    };
                    if let Some(done) = done.take() {
                        done(page().map_err(other));
                    }
                }
            ))?;
            host.ready.replace(Some(ready));
            (control.cast::<IWebView22>()?).EnsureCoreWebView2WithEnvironmentAsync(env)?;
            Ok(())
        };
        start().map_err(other)
    }

    /// The control gives the page its place, and moves the focus in and out.
    fn adopt(self: &Rc<Self>, _id: WidgetId, host: &Self::Host, page: &Page) {
        // The page's window comes with its first document, before XAML's.
        let (me, of) = (Rc::downgrade(self), host.widget.window);
        let order = move || {
            if let Some(window) = me.upgrade().and_then(|me| me.window(of)) {
                window.input_first();
            }
            Ok(())
        };
        let again = order.clone();
        let (began, done) = (
            ContentLoadingEventHandler::create(Box::new(move |_, _| order())),
            NavigationCompletedEventHandler::create(Box::new(move |_, _| again())),
        );
        let mut token = 0;
        // SAFETY: a page of this thread. Refused, a reader has more to walk.
        unsafe {
            let _ = page.view.add_ContentLoading(&began, &mut token);
            let _ = page.view.add_NavigationCompleted(&done, &mut token);
        }
    }

    fn attached(self: &Rc<Self>, _id: WidgetId, host: &Self::Host, _page: &Page) {
        if let Some(place) = host.widget.control.as_web() {
            self.report(place.come());
        }
    }

    fn alarm(
        self: &Rc<Self>,
        id: WidgetId,
        host: &Self::Host,
        timer: usize,
        after: Option<Duration>,
    ) -> bool {
        let set = || -> Result<()> {
            if let Some((timer, _)) = host.alarms.borrow().get(&timer) {
                timer.Stop()?;
            }
            let Some(after) = after else { return Ok(()) };
            let known = host.alarms.borrow().get(&timer).map(|(t, _)| t.clone());
            let clock = match known {
                Some(clock) => clock,
                None => {
                    let clock = DispatcherTimer::new()?;
                    let (me, own) = (Rc::downgrade(self), clock.clone());
                    let rings = clock.Tick(handler!(move || {
                        let _ = own.Stop();
                        if let Some(me) = me.upgrade() {
                            web_view::rang(&me, id, timer);
                        }
                    }))?;
                    (host.alarms.borrow_mut()).insert(timer, (clock.clone(), rings));
                    clock
                }
            };
            // In units of 100 ns.
            let duration = (after.as_nanos() / 100) as i64;
            clock.SetInterval(TimeSpan { duration })?;
            clock.Start()
        };
        set().is_ok()
    }
}

/// `widget`, a web view, is in its place.
pub(super) fn created(content: &Rc<WinUiContent>, widget: &Rc<Widget>) {
    let host = Host {
        widget: widget.clone(),
        alarms: RefCell::default(),
        ready: RefCell::default(),
    };
    web_view::created(content, widget.id, Rc::new(host));
}

/// The web view with the keyboard gives it to a menu: the page is another
/// program's, whose keys do not come by here.
pub(super) fn lend(content: &WinUiContent) -> Option<Lent> {
    let windows = content
        .windows
        .borrow()
        .values()
        .cloned()
        .collect::<Vec<_>>();
    windows.into_iter().find_map(|window| {
        let Inside::Widget(id) = content.focus_in(window.id) else {
            return None;
        };
        let widget = content.widget(id)?;
        (widget.kind == WidgetKind::WebView).then(|| Lent {
            widget: id,
            // SAFETY: a plain query.
            hwnd: unsafe { GetFocus() },
        })
    })
}

pub(super) fn still_lent(content: &WinUiContent, page: &Lent) -> bool {
    content.widget(page.widget).is_some_and(|widget| {
        let window = content.window(widget.window);
        widget.kind == WidgetKind::WebView && window.is_some_and(|window| window.has(page.hwnd))
    })
}
