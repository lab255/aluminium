//! What a test driver does with the pages of web views, for both contents: the
//! rules ([`web_view`](super::web_view)) are the same, and so are the questions.
//!
//! Page events are run as script in the page, so WebView2 raises them as it
//! would for the page's own code.

/// Gives `$driver`, a `BackendTestDriver`, its methods for pages. `$pages` is
/// its method for what has them (`PageHost`). Methods of its own, and no
/// trait's: the test kit calls them by name, where a trait of its own comes
/// before another.
#[doc(hidden)]
#[macro_export]
macro_rules! drives_pages {
    ($driver:ty, $pages:ident) => {
        const _: () = {
            use aluminium_core::inspect::BackendTestDriver as _;
            use aluminium_core::protocol::WidgetId;
            use std::cell::RefCell;
            use std::rc::Rc;
            use std::time::{Duration, Instant};
            use $crate::web_view::{self, js_string};

            impl $driver {
                /// Pump until `done` holds or `timeout` passes; returns whether it
                /// held.
                pub fn pump_until(
                    &mut self,
                    timeout: Duration,
                    mut done: impl FnMut(&Self) -> bool,
                ) -> bool {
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

                /// The messages web view `id`'s page received (`PostWebMessage`), in
                /// order, as its page API took them, before `onmessage` (one queued
                /// while a page loads counts once that page has it). `None` for a
                /// widget that is not a web view.
                pub fn page_messages(&self, id: WidgetId) -> Option<Vec<String>> {
                    web_view::page_messages(self.$pages(), id)
                }

                /// Whether the session's WebView2 environment failed to start.
                pub fn web_view_unavailable(&self) -> bool {
                    web_view::unavailable(self.$pages())
                }

                /// Whether web view `id` has loaded its page with no navigation
                /// pending.
                pub fn web_view_idle(&self, id: WidgetId) -> bool {
                    web_view::is_idle(self.$pages(), id)
                }

                /// The longest a web view takes to show its first page, giving up
                /// included: every start WebView2 may need, each missing its
                /// deadlines, then the page's load. A wait this long ends because the
                /// page loaded or the view gave up and said why.
                pub const WEB_PAGE_WAIT: Duration = web_view::PAGE_WITHIN;

                /// Wait until web view `id` has loaded its page; an error says how far
                /// it had come, and what WebView2 refused, which ends the wait early.
                pub fn wait_for_web_page(
                    &mut self,
                    id: WidgetId,
                    timeout: Duration,
                ) -> Result<(), String> {
                    let start = Instant::now();
                    self.pump_until(timeout, |driver| {
                        driver.web_view_idle(id) || web_view::refusal(driver.$pages(), id).is_some()
                    });
                    if self.web_view_idle(id) {
                        return Ok(());
                    }
                    let refused = web_view::refusal(self.$pages(), id)
                        .map(|what| format!(" ({what})"))
                        .unwrap_or_default();
                    Err(format!(
                        "the web view has no page after {:.1} s of at most {} s: {}{refused}",
                        start.elapsed().as_secs_f32(),
                        timeout.as_secs(),
                        web_view::stage(self.$pages(), id),
                    ))
                }

                /// How many navigations of web view `id`'s page the core refused.
                pub fn web_view_navigations_refused(&self, id: WidgetId) -> u32 {
                    web_view::navigations_refused(self.$pages(), id)
                }

                /// How many load failures web view `id` has reported.
                pub fn web_view_failures_reported(&self, id: WidgetId) -> u32 {
                    web_view::failures_reported(self.$pages(), id)
                }

                /// The URL web view `id` shows, as WebView2 reports it.
                pub fn web_view_url(&self, id: WidgetId) -> Option<String> {
                    web_view::url(self.$pages(), id)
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
                    web_view::execute(self.$pages(), id, script, move |result| {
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
                pub fn web_set_page_title(
                    &mut self,
                    id: WidgetId,
                    title: &str,
                ) -> Result<(), String> {
                    let script = format!("document.title = {}; null", js_string(title));
                    self.run_in_page(id, &script)
                }

                /// The page in web view `id` posts `message` to the host through
                /// `window.aluminium`.
                pub fn web_post_from_page(
                    &mut self,
                    id: WidgetId,
                    message: &str,
                ) -> Result<(), String> {
                    let script =
                        format!("window.aluminium.postMessage({}); null", js_string(message));
                    self.run_in_page(id, &script)
                }
            }
        };
    };
}
