//! The web page inputs on the two drivers over WebKit's `WKWebView`, AppKit's
//! and UIKit's.
//!
//! The page's own events are raised in the page through WebKit: a navigation
//! goes through the backend's navigation delegate (and the core's decision), a
//! title through WebKit's title observation, a message through the bridge's
//! `window.aluminium.postMessage`.

use crate::scenario::Input;
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::WidgetId;
use std::time::Duration;

/// How long a page event may take to reach the core.
const WEB_SETTLE: Duration = Duration::from_millis(2000);

/// How long a navigation may take to arrive or fail.
const WEB_LOAD_WAIT: Duration = Duration::from_secs(20);

/// What the inputs need of a driver: its inherent methods of these names.
pub(super) trait WebDriver: BackendTestDriver + Sized {
    fn evaluate_js(&mut self, id: WidgetId, script: &str, max: Duration) -> Result<String, String>;
    fn pump_until(&mut self, max: Duration, done: impl FnMut(&Self) -> bool) -> bool;
    fn url(&self, id: WidgetId) -> Option<String>;
    fn loading(&self, id: WidgetId) -> Option<bool>;
    fn failures_reported(&self, id: WidgetId) -> Option<u32>;
    fn navigations_refused(&self, id: WidgetId) -> Option<u32>;
    fn downloads_ended(&self, _id: WidgetId) -> Option<u64> {
        None
    }
    fn missed_downloads_reported(&self, _id: WidgetId) -> Option<u64> {
        None
    }
}

/// Implements [`WebDriver`] with the driver's own methods.
macro_rules! web_driver {
    ($driver:ty) => {
        impl $crate::native::apple_web::WebDriver for $driver {
            fn evaluate_js(
                &mut self,
                id: WidgetId,
                script: &str,
                max: Duration,
            ) -> Result<String, String> {
                <$driver>::evaluate_js(self, id, script, max)
            }
            fn pump_until(&mut self, max: Duration, done: impl FnMut(&Self) -> bool) -> bool {
                <$driver>::pump_until(self, max, done)
            }
            fn url(&self, id: WidgetId) -> Option<String> {
                self.web_view_url(id)
            }
            fn loading(&self, id: WidgetId) -> Option<bool> {
                self.web_view_loading(id)
            }
            fn failures_reported(&self, id: WidgetId) -> Option<u32> {
                self.web_view_failures_reported(id)
            }
            #[cfg(target_os = "macos")]
            fn downloads_ended(&self, id: WidgetId) -> Option<u64> {
                self.web_view_downloads_ended(id)
            }
            #[cfg(target_os = "macos")]
            fn missed_downloads_reported(&self, id: WidgetId) -> Option<u64> {
                self.web_view_missed_downloads_reported(id)
            }
            fn navigations_refused(&self, id: WidgetId) -> Option<u32> {
                self.web_view_navigations_refused(id)
            }
        }
    };
}
pub(super) use web_driver;

/// Perform a web page input; `None` for any other.
pub(super) fn input(driver: &mut impl WebDriver, input: &Input) -> Option<Result<(), String>> {
    Some(match input {
        Input::WebNavigate { id, url } => navigate(driver, *id, url),
        Input::WebSetPageTitle { id, title } => {
            let script = format!("document.title = {}", js_string(title));
            settle(driver, *id, &script)
        }
        Input::WebPostFromPage { id, message } => {
            let script = format!("window.aluminium.postMessage({})", js_string(message));
            settle(driver, *id, &script)
        }
        _ => return None,
    })
}

fn navigate(driver: &mut impl WebDriver, id: WidgetId, url: &str) -> Result<(), String> {
    // Counted before the script, whose answer is pumped for.
    let failed = driver.failures_reported(id);
    let refused = driver.navigations_refused(id);
    let downloads = driver.downloads_ended(id);
    let missed = driver.missed_downloads_reported(id);
    run_in_page(driver, id, &format!("location.href = {}", js_string(url)))?;
    // Until the page has loaded, or its load has failed: WebKit shows the new
    // URL as soon as the load starts, and a host that never resolves can take
    // the resolver seconds to give up on (CI's does). A navigation the app
    // refused ends it too: nothing loads.
    let ended = driver.pump_until(WEB_LOAD_WAIT, |d| {
        (d.url(id).as_deref() == Some(url) && d.loading(id) == Some(false))
            || d.failures_reported(id) != failed
            || d.navigations_refused(id) != refused
            || d.downloads_ended(id) != downloads
            || d.missed_downloads_reported(id) != missed
    });
    if ended {
        return Ok(());
    }
    Err(format!(
        "the page in {id} did not load {url:?}, fail, finish or miss a download, or refuse the navigation in {} s",
        WEB_LOAD_WAIT.as_secs()
    ))
}

/// The failures the backend reported, waiting for a load to give up.
pub(super) fn failures(
    driver: &mut impl WebDriver,
    id: WidgetId,
    at_least: u32,
    timeout: Duration,
) -> Option<u32> {
    driver.pump_until(timeout, |d| {
        d.failures_reported(id).unwrap_or(0) >= at_least
    });
    // A failure more than asked for arrives too.
    driver.pump(Duration::from_millis(200));
    driver.failures_reported(id)
}

fn settle(driver: &mut impl WebDriver, id: WidgetId, script: &str) -> Result<(), String> {
    run_in_page(driver, id, script)?;
    driver.pump(WEB_SETTLE);
    Ok(())
}

/// Run `script` in web view `id`'s page, returning once WebKit has.
fn run_in_page(driver: &mut impl WebDriver, id: WidgetId, script: &str) -> Result<(), String> {
    // The first page's process can take seconds to start.
    driver
        .evaluate_js(id, &format!("({script}, \"\")"), WEB_LOAD_WAIT)
        .map(drop)
}

/// `text` as a JavaScript string literal (JSON's escaping is valid
/// JavaScript).
fn js_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
