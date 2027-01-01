//! [`Win32TestDriver`] inputs and readbacks for the Appliance kinds that are
//! widgets (WS-5 Phase E): web views and log views. Status items, the
//! clipboard and URLs are the shell's (`driver_session.rs`).
//!
//! Inputs take the platform's own paths where a test can reach them:
//! page events are run as script in the page, so WebView2 raises them as
//! it would for the page's own code; text typed into a page goes through
//! `SendInput`; scrolling a log is a wheel message to its control.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::protocol::WidgetId;

use super::driver::Win32TestDriver;
use super::log_view::LogStats;
use super::Win32Content;

use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetCursorPos, SendMessageW, SetCursorPos, SetForegroundWindow, GA_ROOT,
    WM_MOUSEWHEEL,
};

impl Win32TestDriver {
    fn shared(&self) -> &Rc<Win32Content> {
        &self.session().shared
    }

    /// Pump until `done` holds or `timeout` passes; returns whether it
    /// held.
    pub fn pump_until(&mut self, timeout: Duration, mut done: impl FnMut(&Self) -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if done(self) {
                return true;
            }
            if Instant::now() >= deadline || self.is_stopped() {
                return done(self);
            }
            self.pump(Duration::from_millis(20));
        }
    }

    // ---- web views ---------------------------------------------------------

    /// How many times web view `id`'s controller was told its window
    /// moved (`NotifyParentWindowPositionChanged`).
    pub fn web_view_position_notices(&self, id: WidgetId) -> Option<usize> {
        super::web_view::position_notices(self.shared(), id)
    }

    /// The messages web view `id`'s page received (`PostWebMessage`), in
    /// order, as its page API took them, before `onmessage` (one queued
    /// while a page loads counts once that page has it). `None` for a
    /// widget that is not a web view.
    pub fn page_messages(&self, id: WidgetId) -> Option<Vec<String>> {
        super::web_view::page_messages(self.shared(), id)
    }

    /// Whether the session's WebView2 environment failed to start.
    pub fn web_view_unavailable(&self) -> bool {
        super::web_view::unavailable(self.shared())
    }

    /// Whether web view `id` has loaded its page with no navigation
    /// pending.
    pub fn web_view_idle(&self, id: WidgetId) -> bool {
        super::web_view::is_idle(self.shared(), id)
    }

    /// The longest a web view takes to show its first page, giving up
    /// included: every start WebView2 may need, each missing its
    /// deadlines, then the page's load. A wait this long ends because the
    /// page loaded or the view gave up and said why.
    pub const WEB_PAGE_WAIT: Duration = super::web_view::PAGE_WITHIN;

    /// Wait until web view `id` has loaded its page; an error says how far
    /// it had come, and what WebView2 refused, which ends the wait early.
    pub fn wait_for_web_page(&mut self, id: WidgetId, timeout: Duration) -> Result<(), String> {
        let start = Instant::now();
        self.pump_until(timeout, |driver| {
            driver.web_view_idle(id) || super::web_view::refusal(driver.shared(), id).is_some()
        });
        if self.web_view_idle(id) {
            return Ok(());
        }
        let refused = super::web_view::refusal(self.shared(), id)
            .map(|what| format!(" ({what})"))
            .unwrap_or_default();
        Err(format!(
            "the web view has no page after {:.1} s of at most {} s: {}{refused}",
            start.elapsed().as_secs_f32(),
            timeout.as_secs(),
            super::web_view::stage(self.shared(), id),
        ))
    }

    /// How many navigations of web view `id`'s page the core refused.
    pub fn web_view_navigations_refused(&self, id: WidgetId) -> u32 {
        super::web_view::navigations_refused(self.shared(), id)
    }

    /// How many load failures web view `id` has reported.
    pub fn web_view_failures_reported(&self, id: WidgetId) -> u32 {
        super::web_view::failures_reported(self.shared(), id)
    }

    /// The URL web view `id` shows, as WebView2 reports it.
    pub fn web_view_url(&self, id: WidgetId) -> Option<String> {
        super::web_view::url(self.shared(), id)
    }

    /// Run `script` in web view `id`'s page and return its result as
    /// WebView2's JSON, pumping until it answers or `timeout` passes.
    pub fn evaluate_js(
        &mut self,
        id: WidgetId,
        script: &str,
        timeout: Duration,
    ) -> Result<String, String> {
        let slot: Rc<RefCell<Option<Result<String, String>>>> = Rc::default();
        let fill = slot.clone();
        super::web_view::execute(self.shared(), id, script, move |result| {
            *fill.borrow_mut() = Some(result);
        })?;
        self.pump_until(timeout, |_| slot.borrow().is_some());
        let result = slot.borrow_mut().take();
        result.unwrap_or_else(|| Err(format!("no answer to {script:?} in {timeout:?}")))
    }

    fn run_in_page(&mut self, id: WidgetId, script: &str) -> Result<(), String> {
        self.evaluate_js(id, script, Duration::from_secs(10))
            .map(drop)
    }

    /// The page in web view `id` navigates to `url` itself (a script
    /// setting `location`), so the core is asked.
    pub fn web_navigate(&mut self, id: WidgetId, url: &str) -> Result<(), String> {
        let script = format!("location.href = {}; null", js_string(url));
        self.run_in_page(id, &script)
    }

    /// The page in web view `id` sets its title.
    pub fn web_set_page_title(&mut self, id: WidgetId, title: &str) -> Result<(), String> {
        let script = format!("document.title = {}; null", js_string(title));
        self.run_in_page(id, &script)
    }

    /// The page in web view `id` posts `message` to the host through
    /// `window.aluminium`.
    pub fn web_post_from_page(&mut self, id: WidgetId, message: &str) -> Result<(), String> {
        let script = format!("window.aluminium.postMessage({}); null", js_string(message));
        self.run_in_page(id, &script)
    }

    /// Type `text` as keyboard input with `SendInput` (Unicode key
    /// events), delivered to whatever has keyboard focus, as a user's
    /// typing is. The session's window must be in the foreground.
    pub fn type_text(&mut self, text: &str) -> Result<(), String> {
        let key = |unit: u16, up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: if up {
                        KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
                    } else {
                        KEYEVENTF_UNICODE
                    },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let inputs: Vec<INPUT> = text
            .encode_utf16()
            .flat_map(|u| [key(u, false), key(u, true)])
            .collect();
        // SAFETY: a slice of fully initialized inputs.
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize != inputs.len() {
            return Err(format!(
                "SendInput sent {sent} of {} events: {}",
                inputs.len(),
                windows::core::Error::from_thread()
            ));
        }
        self.pump(Duration::from_millis(100));
        Ok(())
    }

    /// Click the element with id `element` in web view `id`'s page with
    /// real mouse input (`SendInput` at its centre), as a user would: the
    /// page sees a user-initiated click. The window is brought to the
    /// foreground first; the session must have an interactive desktop.
    pub fn web_click(&mut self, id: WidgetId, element: &str) -> Result<(), String> {
        let script = format!(
            "(function () {{ var r = document.getElementById({}).getBoundingClientRect(); \
             return [r.left + r.width / 2, r.top + r.height / 2, window.devicePixelRatio]; }})()",
            js_string(element)
        );
        let json = self.evaluate_js(id, &script, Duration::from_secs(10))?;
        let numbers: Vec<f64> = json
            .trim_matches(|c| c == '[' || c == ']')
            .split(',')
            .filter_map(|n| n.trim().parse().ok())
            .collect();
        let [x, y, scale] = numbers[..] else {
            return Err(format!("no position for #{element}: {json}"));
        };
        let hwnd = self
            .hwnd(id)
            .ok_or_else(|| format!("no web view {}", id.0))?;
        let mut point = POINT {
            x: (x * scale).round() as i32,
            y: (y * scale).round() as i32,
        };
        let button = |flags| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        };
        let mut parked = POINT::default();
        // SAFETY: plain window-manager and cursor calls; the points are
        // valid for writes.
        unsafe {
            // The cursor goes back afterwards, so a later test does not
            // start with it over its window. Unknown, it is left alone.
            GetCursorPos(&mut parked).map_err(|e| format!("GetCursorPos: {e}"))?;
            let _ = ClientToScreen(hwnd, &mut point);
            let _ = SetForegroundWindow(GetAncestor(hwnd, GA_ROOT));
            SetCursorPos(point.x, point.y).map_err(|e| format!("SetCursorPos: {e}"))?;
        }
        // From here the cursor has moved: every exit puts it back.
        let inputs = [button(MOUSEEVENTF_LEFTDOWN), button(MOUSEEVENTF_LEFTUP)];
        // SAFETY: the inputs are fully initialized.
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        let result = if sent == 2 {
            self.pump(Duration::from_millis(100));
            Ok(())
        } else {
            Err(format!(
                "SendInput sent {sent} of 2 events: {}",
                windows::core::Error::from_thread()
            ))
        };
        // SAFETY: a plain cursor call.
        let _ = unsafe { SetCursorPos(parked.x, parked.y) };
        result
    }

    // ---- log views ---------------------------------------------------------

    /// Log view `id`'s text, read from its control.
    pub fn log_text(&self, id: WidgetId) -> Option<String> {
        super::log_view::text(self.shared(), id)
    }

    /// What appending has cost log view `id`.
    pub fn log_stats(&self, id: WidgetId) -> Option<LogStats> {
        super::log_view::stats(self.shared(), id)
    }

    /// Whether log view `id` shows its last line.
    pub fn log_at_end(&self, id: WidgetId) -> Option<bool> {
        super::log_view::shows_end(self.shared(), id)
    }

    /// The line at the top of log view `id`.
    pub fn log_top_line(&self, id: WidgetId) -> Option<String> {
        super::log_view::top_line(self.shared(), id)
    }

    /// Turn the mouse wheel over log view `id` by `notches` (positive:
    /// up, towards the start), a wheel message to its control as Windows
    /// delivers one.
    pub fn log_scroll_wheel(&mut self, id: WidgetId, notches: i32) -> Result<(), String> {
        let hwnd = super::log_view::hwnd(self.shared(), id)
            .ok_or_else(|| format!("no log view {}", id.0))?;
        // A wheel delta is a 16-bit count of 120ths: send large turns in
        // steps a message can carry.
        let mut left = notches;
        while left != 0 {
            let step = left.clamp(-200, 200);
            left -= step;
            let delta = (step * 120) as i16 as u16 as usize;
            // SAFETY: a live control of this thread; the pointer position
            // is unused by the EDIT's wheel handling.
            unsafe {
                SendMessageW(
                    hwnd,
                    WM_MOUSEWHEEL,
                    Some(WPARAM(delta << 16)),
                    Some(LPARAM(0)),
                )
            };
        }
        self.pump(Duration::from_millis(50));
        Ok(())
    }
}

/// `text` as a JavaScript string literal.
fn js_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '<' => out.push_str("\\u003c"),
            c if (c as u32) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::js_string;

    #[test]
    fn strings_are_quoted_for_javascript() {
        assert_eq!(js_string("a\"b\\c\n"), "\"a\\\"b\\\\c\\n\"");
        assert_eq!(js_string("</script>"), "\"\\u003c/script>\"");
    }
}
