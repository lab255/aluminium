//! Web views on WKWebView: the `Url` prop, the navigation policy decided
//! through the core, new windows denied unless allowed (and then loaded
//! in place), title changes, and messages both ways.
//!
//! Pages use local files, data URLs or loopback HTTP responses. Links
//! are clicked with real mouse events at the link's position on screen.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{NavigationKind, NavigationRequest};
use aluminium_core::{Key, Modifiers, WidgetId, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, MainThreadMarker};
use objc2_app_kit::{NSAlert, NSApplication, NSTextField, NSView};
use objc2_foundation::{NSPoint, NSRange, NSRect, NSSize, NSString};

use super::common::{driver, find_text, only};

mod downloads;

pub const TESTS: &[(&str, fn())] = &[
    ("web_view::resend_opened_dialog", resend_opened_dialog),
    ("web_view::resend_closed_dialog", resend_closed_dialog),
    ("web_view::resend_flashed_dialog", resend_flashed_dialog),
    (
        "web_view::resend_in_another_window",
        resend_in_another_window,
    ),
    ("web_view::button_on_web_resend", button_on_web_resend),
    ("web_view::roles_after_focus_moves", roles_after_focus_moves),
    ("web_view::edit_after_focus_moves", edit_after_focus_moves),
    (
        "web_view::command_after_focus_moves",
        command_after_focus_moves,
    ),
    ("web_view::web_shortcuts_editor", web_shortcuts_editor),
    (
        "web_view::web_shortcuts_native_history",
        web_shortcuts_native_history,
    ),
    ("web_view::web_shortcuts_fallback", web_shortcuts_fallback),
    ("web_view::web_keys_order", web_keys_order),
    ("web_view::web_keys_page_first", web_keys_page_first),
    ("web_view::web_keys_in_haste", web_keys_in_haste),
    ("web_view::web_f6_leaves_the_page", web_f6_leaves_the_page),
    (
        "web_view::web_f6_stays_in_the_dialog",
        web_f6_stays_in_the_dialog,
    ),
    ("web_view::web_f6_of_a_page_alone", web_f6_of_a_page_alone),
    (
        "web_view::web_shortcuts_composition",
        web_shortcuts_composition,
    ),
    ("web_view::download_starts", downloads::starts),
    ("web_view::download_destinations", downloads::destinations),
    ("web_view::download_panel_replace", downloads::panel_replace),
    ("web_view::download_full_disk", downloads::full_disk),
    ("web_view::download_panel_races", downloads::panel_races),
    ("web_view::download_panel", downloads::panel),
    ("web_view::download_withdraw", downloads::withdraw),
    ("web_view::download_teardown", downloads::teardown),
    ("web_view::download_pending_limit", downloads::pending_limit),
    ("web_view::download_pending_trust", downloads::pending_trust),
    ("web_view::download_pending_frame", downloads::pending_frame),
    (
        "web_view::download_survives_excess",
        downloads::survives_excess,
    ),
    (
        "web_view::download_survives_one_turn",
        downloads::survives_one_turn,
    ),
    (
        "web_view::download_survives_attachments",
        downloads::survives_attachments,
    ),
    (
        "web_view::download_survives_cancels",
        downloads::survives_cancels,
    ),
    (
        "web_view::download_removed_frames",
        downloads::removed_frames,
    ),
    (
        "web_view::download_frame_targets_top",
        downloads::frame_targets_top,
    ),
    (
        "web_view::download_cross_origin_link",
        downloads::cross_origin_link,
    ),
    ("web_view::download_burst", downloads::burst),
    ("web_view::download_missed", downloads::missed),
    (
        "web_view::download_cleanup_on_panic",
        downloads::panic_cleanup,
    ),
    ("web_view::download_page_changes", downloads::page_changes),
    ("web_view::download_cancel", downloads::cancel),
    (
        "web_view::web_hosts_are_shown_whole",
        web_hosts_are_shown_whole,
    ),
    (
        "web_view::web_marks_stay_off_who_asks",
        web_marks_stay_off_who_asks,
    ),
    (
        "web_view::web_app_load_does_not_wait_for_the_pages_dialogs",
        web_app_load_does_not_wait_for_the_pages_dialogs,
    ),
    (
        "web_view::web_restart_preserves_the_pending_reset",
        web_restart_preserves_the_pending_reset,
    ),
    (
        "web_view::web_emoji_layout_is_bounded",
        web_emoji_layout_is_bounded,
    ),
    ("web_view::web_tall_glyphs_scroll", web_tall_glyphs_scroll),
    (
        "web_view::web_failed_app_load_keeps_the_mute",
        web_failed_app_load_keeps_the_mute,
    ),
    (
        "web_view::web_three_quick_cancellations_mute_across_sites",
        web_three_quick_cancellations_mute_across_sites,
    ),
    (
        "web_view::web_page_text_uses_unicode_replacement_and_preserves_defaults",
        web_page_text_uses_unicode_replacement_and_preserves_defaults,
    ),
    (
        "web_view::web_untouched_prompt_returns_the_full_default",
        web_untouched_prompt_returns_the_full_default,
    ),
    (
        "web_view::web_many_lines_fit_the_screen",
        web_many_lines_fit_the_screen,
    ),
    (
        "web_view::web_long_lines_fit_the_screen",
        web_long_lines_fit_the_screen,
    ),
    (
        "web_view::web_reload_loop_keeps_the_dialog_count",
        web_reload_loop_keeps_the_dialog_count,
    ),
    (
        "web_view::web_file_input_chooses_a_directory",
        web_file_input_chooses_a_directory,
    ),
    (
        "web_view::web_sheet_ends_when_only_the_view_is_removed",
        web_sheet_ends_when_only_the_view_is_removed,
    ),
    (
        "web_view::web_inspector_follows_the_build_profile",
        web_inspector_follows_the_build_profile,
    ),
    (
        "web_view::web_script_sheets_answer_alert_confirm_and_prompt",
        web_script_sheets_answer_alert_confirm_and_prompt,
    ),
    (
        "web_view::web_script_sheets_can_be_silenced_until_the_app_changes_url",
        web_script_sheets_can_be_silenced_until_the_app_changes_url,
    ),
    (
        "web_view::web_script_sheet_names_the_requesting_frame_and_closes_with_the_view",
        web_script_sheet_names_the_requesting_frame_and_closes_with_the_view,
    ),
    (
        "web_view::web_file_input_chooses_files_and_cancels",
        web_file_input_chooses_files_and_cancels,
    ),
    (
        "web_view::a_web_view_loads_its_url_and_reports_the_navigation_and_title",
        a_web_view_loads_its_url_and_reports_the_navigation_and_title,
    ),
    (
        "web_view::a_new_url_loads_in_place_without_asking",
        a_new_url_loads_in_place_without_asking,
    ),
    (
        "web_view::a_clicked_link_is_asked_about_and_a_refusal_keeps_the_page",
        a_clicked_link_is_asked_about_and_a_refusal_keeps_the_page,
    ),
    (
        "web_view::an_allowed_link_navigates",
        an_allowed_link_navigates,
    ),
    (
        "web_view::without_a_policy_links_navigate_and_new_windows_are_denied",
        without_a_policy_links_navigate_and_new_windows_are_denied,
    ),
    (
        "web_view::an_allowed_new_window_loads_in_the_same_web_view",
        an_allowed_new_window_loads_in_the_same_web_view,
    ),
    (
        "web_view::a_page_reports_unicode_titles_and_messages",
        a_page_reports_unicode_titles_and_messages,
    ),
    (
        "web_view::a_script_title_change_is_reported",
        a_script_title_change_is_reported,
    ),
    (
        "web_view::a_refused_declaration_keeps_messages_from_the_previous_page",
        a_refused_declaration_keeps_messages_from_the_previous_page,
    ),
    (
        "web_view::a_204_keeps_messages_from_the_previous_page",
        a_204_keeps_messages_from_the_previous_page,
    ),
    (
        "web_view::a_split_page_can_send_before_its_image_loads",
        a_split_page_can_send_before_its_image_loads,
    ),
    (
        "web_view::a_split_response_exchanges_messages",
        a_split_response_exchanges_messages,
    ),
    (
        "web_view::a_new_url_drops_what_waited_for_the_last",
        a_new_url_drops_what_waited_for_the_last,
    ),
    (
        "web_view::messages_wait_across_sign_in",
        messages_wait_across_sign_in,
    ),
    (
        "web_view::the_page_can_save_until_commit",
        the_page_can_save_until_commit,
    ),
    (
        "web_view::a_fragment_change_keeps_the_bridge",
        a_fragment_change_keeps_the_bridge,
    ),
    (
        "web_view::a_failed_declaration_can_be_reloaded",
        a_failed_declaration_can_be_reloaded,
    ),
    (
        "web_view::a_failed_page_navigation_remains_a_page_on_reload",
        a_failed_page_navigation_remains_a_page_on_reload,
    ),
    (
        "web_view::an_interrupted_declaration_can_be_reloaded",
        an_interrupted_declaration_can_be_reloaded,
    ),
    (
        "web_view::a_data_url_with_characters_to_escape_reports_its_title",
        a_data_url_with_characters_to_escape_reports_its_title,
    ),
    (
        "web_view::the_app_can_exchange_messages_with_its_data_document",
        the_app_can_exchange_messages_with_its_data_document,
    ),
    (
        "web_view::messages_stay_with_the_declared_document",
        messages_stay_with_the_declared_document,
    ),
    (
        "web_view::messages_travel_both_ways_in_order",
        messages_travel_both_ways_in_order,
    ),
    (
        "web_view::the_driver_reads_what_the_page_received",
        the_driver_reads_what_the_page_received,
    ),
    (
        "web_view::a_message_sent_with_a_new_url_waits_for_the_new_page",
        a_message_sent_with_a_new_url_waits_for_the_new_page,
    ),
    (
        "web_view::typing_reaches_a_field_in_the_page",
        typing_reaches_a_field_in_the_page,
    ),
    (
        "web_view::a_new_file_declaration_stops_delivery_to_the_previous_file",
        a_new_file_declaration_stops_delivery_to_the_previous_file,
    ),
    (
        "web_view::two_quick_url_changes_load_the_second_without_asking",
        two_quick_url_changes_load_the_second_without_asking,
    ),
    (
        "web_view::a_message_for_the_next_page_never_reaches_the_page_being_left",
        a_message_for_the_next_page_never_reaches_the_page_being_left,
    ),
    (
        "web_view::a_url_whose_host_webkit_lowercases_loads_without_asking",
        a_url_whose_host_webkit_lowercases_loads_without_asking,
    ),
    (
        "web_view::return_in_a_textarea_is_a_newline_not_the_default_button",
        return_in_a_textarea_is_a_newline_not_the_default_button,
    ),
    (
        "web_view::return_the_page_leaves_unhandled_clicks_the_default_button",
        return_the_page_leaves_unhandled_clicks_the_default_button,
    ),
    (
        "web_view::a_web_view_is_a_web_area_to_accessibility",
        a_web_view_is_a_web_area_to_accessibility,
    ),
];

const WAIT: Duration = Duration::from_secs(15);

/// A page with a same-window link, a `target="_blank"` link, and a script
/// answering messages with `"<name>:<message>"`. Its field is not corrected:
/// AppKit's correction bubble keeps the main thread in a loop until the next
/// key or click, which does not come in a test.
fn page(name: &str) -> String {
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><title>{name}</title>
<style>body {{ margin: 0; font: 16px sans-serif; }} a {{ display: block; padding: 8px; }}</style>
</head><body>
<a id="same" href="b.html">to b</a>
<a id="blank" href="b.html" target="_blank">b in a new window</a>
<input id="field" autocorrect="off" spellcheck="false" style="margin: 8px">
<script>
  window.clicks = 0;
  document.addEventListener("click", function () {{ window.clicks += 1; }});
  window.aluminium.onmessage = function (m) {{ window.aluminium.postMessage("{name}:" + m); }};
</script>
</body></html>"#
    )
}

/// A directory of pages, which goes with this: also when the test fails, before
/// or after the page has loaded.
struct Pages(PathBuf);

impl std::ops::Deref for Pages {
    type Target = std::path::Path;
    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for Pages {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A fresh directory holding `a.html`, `b.html` and `c.html`.
fn pages() -> Pages {
    let dir = std::env::temp_dir().join(format!(
        "aluminium-web-view-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    let dir = Pages(dir);
    std::fs::create_dir_all(&*dir).expect("temp dir");
    std::fs::write(dir.join("a.html"), page("a")).expect("a.html");
    std::fs::write(dir.join("b.html"), page("b")).expect("b.html");
    std::fs::write(dir.join("c.html"), page("c")).expect("c.html");
    dir
}

fn file_url(dir: &std::path::Path, name: &str) -> String {
    format!("file://{}/{name}", dir.display())
}

type Action = Rc<RefCell<Option<Box<dyn FnMut()>>>>;
type Policy = Rc<dyn Fn(&NavigationRequest) -> bool>;

#[derive(Default)]
struct Seen {
    requests: RefCell<Vec<(String, NavigationKind, bool)>>,
    navigated: RefCell<Vec<String>>,
    titles: RefCell<Vec<String>>,
    messages: RefCell<Vec<String>>,
    on_message: RefCell<Option<Box<dyn FnOnce()>>>,
    /// Run once when the web view reports navigating to `b.html`.
    on_b: RefCell<Option<Box<dyn FnOnce()>>>,
}

struct Page {
    driver: MacosTestDriver,
    action: Action,
    seen: Rc<Seen>,
    url: Signal<String>,
    handle: WebViewHandle,
    id: WidgetId,
    window: WindowId,
    dir: Pages,
}

/// A window with a "Run" button and a web view showing `a.html`, with
/// `policy` as its navigation handler (none: the default policy).
fn open(policy: Option<Policy>) -> Page {
    open_with_role(policy, ButtonRole::Normal)
}

/// [`open`] with "Run" in `role`.
fn open_with_role(policy: Option<Policy>, role: ButtonRole) -> Page {
    open_with_app(policy, role, App::new(), false)
}

fn open_with_app(policy: Option<Policy>, role: ButtonRole, app: App, with_input: bool) -> Page {
    open_with_keys(policy, role, app, with_input, WebKeys::AppFirst)
}

fn open_with_keys(
    policy: Option<Policy>,
    role: ButtonRole,
    app: App,
    with_input: bool,
    keys: WebKeys,
) -> Page {
    let dir = pages();
    let url = signal(file_url(&dir, "a.html"));
    let action: Action = Rc::default();
    let seen = Rc::new(Seen::default());
    let handle = WebViewHandle::new();
    let (a, s, h) = (action.clone(), seen.clone(), handle.clone());
    let app = app.window(
        Window::new("Web", move || {
            let a = a.clone();
            let (s1, s2, s3, s4) = (s.clone(), s.clone(), s.clone(), s.clone());
            let mut web = WebView::new(move || url.get())
                .handle(&h)
                .keys(keys)
                .on_navigated(move |u| {
                    if u.ends_with("b.html") {
                        let next = s2.on_b.borrow_mut().take();
                        if let Some(next) = next {
                            next();
                        }
                    }
                    s2.navigated.borrow_mut().push(u)
                })
                .on_title_changed(move |t| s3.titles.borrow_mut().push(t))
                .on_message(move |m| {
                    s4.messages.borrow_mut().push(m);
                    if let Some(run) = s4.on_message.borrow_mut().take() {
                        run();
                    }
                });
            let policy = policy.clone();
            web = web.on_navigation(move |r| {
                s1.requests
                    .borrow_mut()
                    .push((r.url.clone(), r.kind, r.new_window));
                match &policy {
                    Some(p) => p(r),
                    // The default: in place yes, new windows no.
                    None => !r.new_window,
                }
            });
            let mut run = Button::new("Run").role(role);
            if with_input {
                run = run.shortcut(aluminium_core::Shortcut::primary('x'));
            }
            let mut column = Column::new().child(run.on_click(move || {
                if let Some(f) = a.borrow_mut().as_mut() {
                    f();
                }
            }));
            if with_input {
                column = column.child(TextInput::new());
            }
            column.child(web).into()
        })
        .size(480.0, 360.0),
    );
    let driver = driver(app);
    let id = only(&driver, WidgetKind::WebView);
    let window = WindowId(1);
    let mut page = Page {
        driver,
        action,
        seen,
        url,
        handle,
        id,
        window,
        dir,
    };
    page.wait_loaded("a.html");
    page
}

/// [`open`] for the default policy, with no `on_navigation` at all.
fn open_default() -> Page {
    let dir = pages();
    let url = signal(file_url(&dir, "a.html"));
    let seen = Rc::new(Seen::default());
    let s = seen.clone();
    let app = App::new().window(
        Window::new("Web", move || {
            let s = s.clone();
            WebView::new(move || url.get())
                .on_navigated(move |u| s.navigated.borrow_mut().push(u))
                .into()
        })
        .size(480.0, 360.0),
    );
    let driver = driver(app);
    let id = only(&driver, WidgetKind::WebView);
    let window = WindowId(1);
    let mut page = Page {
        driver,
        action: Rc::default(),
        seen,
        url,
        handle: WebViewHandle::new(),
        id,
        window,
        dir,
    };
    page.wait_loaded("a.html");
    page
}

impl Page {
    fn js(&mut self, script: &str) -> String {
        self.driver
            .evaluate_js(self.id, script, WAIT)
            .unwrap_or_else(|e| panic!("{script}: {e}"))
    }

    /// Wait until the page at `name` has loaded and its script has run.
    fn wait_loaded(&mut self, name: &str) {
        let id = self.id;
        let loaded = self.driver.pump_until(WAIT, |d| {
            d.web_view_url(id).is_some_and(|u| u.ends_with(name))
        });
        assert!(
            loaded,
            "{name} did not load: {:?}",
            self.driver.web_view_url(id)
        );
        let ready = self.js("document.readyState");
        let mut tries = 0;
        let mut ready = ready;
        while ready != "complete" && tries < 100 {
            self.driver.pump(Duration::from_millis(50));
            ready = self.js("document.readyState");
            tries += 1;
        }
        assert_eq!(ready, "complete");
        let seen = self.seen.clone();
        let navigated = self.driver.pump_until(WAIT, |_| {
            seen.navigated.borrow().iter().any(|u| u.ends_with(name))
        });
        assert!(navigated, "no WebViewNavigated for {name}");
    }

    fn run(&mut self, f: impl FnMut() + 'static) {
        *self.action.borrow_mut() = Some(Box::new(f));
        let button = find_text(&self.driver, "Run");
        self.driver.perform(button, NativeAction::Click);
        self.driver.pump(Duration::from_millis(50));
    }

    /// Click element `#element` with real mouse events at its centre,
    /// again (as a user would) until `done` holds; panics if it never does.
    fn click_until(&mut self, element: &str, mut done: impl FnMut(&mut Self) -> bool) {
        for _ in 0..4 {
            self.click(element);
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while std::time::Instant::now() < deadline {
                if done(self) {
                    return;
                }
                self.driver.pump(Duration::from_millis(20));
            }
        }
        panic!("clicking #{element} had no effect");
    }

    /// The web view's top-left corner in its window. A snapshot's frame will
    /// not do: it is relative to the native parent, such as a dialog's panel.
    fn origin(&self) -> (f32, f32) {
        let view = self.driver.view(self.id).expect("view");
        let content = view.window().expect("window").contentView();
        let content = content.expect("content view");
        let rect = view.convertRect_toView(view.bounds(), Some(&content));
        let top = match content.isFlipped() {
            true => rect.origin.y,
            false => content.bounds().size.height - rect.origin.y - rect.size.height,
        };
        (rect.origin.x as f32, top as f32)
    }

    /// Click element `#element` with real mouse events at its centre.
    fn click(&mut self, element: &str) {
        bring_to_front(&mut self.driver, self.window);
        let rect = self.js(&format!(
            "(function () {{ var r = document.getElementById('{element}').getBoundingClientRect(); \
             return (r.left + r.width / 2) + ',' + (r.top + r.height / 2); }})()"
        ));
        let (x, y) = rect.split_once(',').expect("x,y");
        let (left, top) = self.origin();
        let x = left + x.parse::<f32>().expect("x");
        let y = top + y.parse::<f32>().expect("y");
        let (driver, window) = (&mut self.driver, self.window);
        driver.pointer_move(window, x, y).expect("hover");
        driver.run_for(Duration::from_millis(50));
        driver
            .pointer_down(window, x, y, PointerButton::Primary)
            .expect("press");
        driver
            .pointer_up(window, x, y, PointerButton::Primary)
            .expect("release");
    }

    fn url(&self) -> String {
        self.driver.web_view_url(self.id).unwrap_or_default()
    }

    /// Pump for `time`, for "nothing else happens" checks.
    fn settle(&mut self, time: Duration) {
        self.driver.run_for(time);
    }
}

/// Order `window` front in the active app. Unlike `make_key` it does not
/// insist on key status, which other GUI processes can steal locally;
/// WebKit takes clicks in a front window that is not key.
fn bring_to_front(driver: &mut MacosTestDriver, window: WindowId) {
    let mtm = MainThreadMarker::new().expect("main thread");
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    driver
        .window(window)
        .expect("window")
        .makeKeyAndOrderFront(None);
    driver.run_for(Duration::from_millis(50));
}

fn a_web_view_loads_its_url_and_reports_the_navigation_and_title() {
    let p = open(None);
    assert!(p.url().starts_with("file://") && p.url().ends_with("/a.html"));
    assert!(p
        .seen
        .navigated
        .borrow()
        .iter()
        .any(|u| u.ends_with("/a.html")));
    let mut p = p;
    let seen = p.seen.clone();
    assert!(p.driver.pump_until(WAIT, |_| seen
        .titles
        .borrow()
        .last()
        .is_some_and(|t| t == "a")));
    assert_eq!(p.js("typeof window.aluminium.postMessage"), "function");
}

fn a_new_url_loads_in_place_without_asking() {
    let mut p = open(Some(Rc::new(|_| false)));
    let windows = NSApplication::sharedApplication(MainThreadMarker::new().unwrap())
        .windows()
        .count();
    let (url, b) = (p.url, file_url(&p.dir, "b.html"));
    p.run(move || url.set(b.clone()));
    p.wait_loaded("b.html");
    assert!(
        p.seen.requests.borrow().is_empty(),
        "the app's own Url is not asked about: {:?}",
        p.seen.requests.borrow()
    );
    let after = NSApplication::sharedApplication(MainThreadMarker::new().unwrap())
        .windows()
        .count();
    assert_eq!(windows, after);
}

fn a_clicked_link_is_asked_about_and_a_refusal_keeps_the_page() {
    let mut p = open(Some(Rc::new(|r| !r.url.ends_with("b.html"))));
    p.click_until("same", |p| !p.seen.requests.borrow().is_empty());
    let (url, kind, new_window) = p.seen.requests.borrow()[0].clone();
    assert!(url.ends_with("/b.html"), "{url}");
    assert_eq!(kind, NavigationKind::LinkActivated);
    assert!(!new_window);
    p.settle(Duration::from_millis(500));
    assert!(
        p.url().ends_with("/a.html"),
        "refused, so still on a: {}",
        p.url()
    );
    assert_eq!(p.js("document.title"), "a");
}

fn an_allowed_link_navigates() {
    let mut p = open(Some(Rc::new(|_| true)));
    p.click_until("same", |p| p.url().ends_with("/b.html"));
    p.wait_loaded("b.html");
    assert_eq!(p.js("document.title"), "b");
    assert_eq!(p.seen.requests.borrow().len(), 1);
}

fn without_a_policy_links_navigate_and_new_windows_are_denied() {
    let mut p = open_default();
    let mtm = MainThreadMarker::new().unwrap();
    let windows = NSApplication::sharedApplication(mtm).windows().count();
    p.click_until("blank", |p| p.js("window.clicks") != "0");
    p.js("window.open('b.html'), 'opened'");
    p.settle(Duration::from_millis(800));
    assert!(p.url().ends_with("/a.html"), "denied: {}", p.url());
    assert_eq!(
        NSApplication::sharedApplication(mtm).windows().count(),
        windows
    );
    p.click_until("same", |p| p.url().ends_with("/b.html"));
    p.wait_loaded("b.html");
}

fn an_allowed_new_window_loads_in_the_same_web_view() {
    let mut p = open(Some(Rc::new(|_| true)));
    let mtm = MainThreadMarker::new().unwrap();
    let windows = NSApplication::sharedApplication(mtm).windows().count();
    p.click_until("blank", |p| p.url().ends_with("/b.html"));
    p.wait_loaded("b.html");
    assert_eq!(
        NSApplication::sharedApplication(mtm).windows().count(),
        windows
    );
    let requests = p.seen.requests.borrow().clone();
    assert!(
        requests
            .iter()
            .any(|(u, _, new_window)| u.ends_with("/b.html") && *new_window),
        "asked as a new window: {requests:?}"
    );

    // `window.open` from script, back to a.
    p.js("window.open('a.html'), 'opened'");
    p.wait_loaded("a.html");
    assert_eq!(
        NSApplication::sharedApplication(mtm).windows().count(),
        windows
    );
}

fn a_script_title_change_is_reported() {
    let mut p = open(None);
    p.js("document.title = 'Changed', 'ok'");
    let seen = p.seen.clone();
    assert!(
        p.driver.pump_until(WAIT, |_| seen
            .titles
            .borrow()
            .last()
            .is_some_and(|t| t == "Changed")),
        "titles: {:?}",
        p.seen.titles.borrow()
    );
}

fn a_page_reports_unicode_titles_and_messages() {
    let mut p = open(None);
    p.js(r"document.title='title\ud800🌎', aluminium.postMessage('post\udc00🌎'), 'ok'");
    let seen = p.seen.clone();
    assert!(p.driver.pump_until(WAIT, |_| {
        seen.titles.borrow().iter().any(|t| t == "title�🌎")
            && seen.messages.borrow().iter().any(|m| m == "post�🌎")
    }));
}

#[path = "../../../../aluminium-web-bridge/tests/common/mod.rs"]
mod bridge_tests;

impl bridge_tests::Browser for Page {
    fn load(&mut self, address: String) {
        let url = self.url;
        self.run(move || url.set(address.clone()));
    }
    fn script(&mut self, js: &str) {
        self.js(js);
    }
    fn post(&mut self, text: &'static str) {
        let handle = self.handle.clone();
        self.run(move || assert!(handle.post_message(text)));
    }
    fn reload(&mut self) {
        let handle = self.handle.clone();
        self.run(move || assert!(handle.reload()));
    }
    fn idle(&self) -> bool {
        self.driver.web_view_loading(self.id) == Some(false)
    }
    fn failed(&self) -> bool {
        self.driver.web_view_failures_reported(self.id) == Some(1)
    }
    fn pump(&mut self) {
        self.driver.pump(Duration::from_millis(20));
    }
    fn loaded(&mut self, name: &str) {
        self.wait_loaded(&format!("/{name}"));
    }
    fn messages(&self) -> Vec<String> {
        self.seen.messages.borrow().clone()
    }
    fn received(&self) -> Vec<String> {
        self.driver.page_messages(self.id).unwrap()
    }
}

fn a_refused_declaration_keeps_messages_from_the_previous_page() {
    bridge_tests::refused(&mut open(None));
}
fn a_204_keeps_messages_from_the_previous_page() {
    bridge_tests::no_content(&mut open(None));
}
fn a_split_page_can_send_before_its_image_loads() {
    bridge_tests::stalled_image(&mut open(None));
}
fn a_split_response_exchanges_messages() {
    bridge_tests::split_response(&mut open(None));
}
fn a_new_url_drops_what_waited_for_the_last() {
    bridge_tests::new_url(&mut open(None));
}
fn messages_wait_across_sign_in() {
    bridge_tests::sign_in(&mut open(None));
}
fn the_page_can_save_until_commit() {
    bridge_tests::leaving(&mut open(None));
}

fn a_fragment_change_keeps_the_bridge() {
    let mut p = open(None);
    let (url, address) = (p.url, format!("{}#settings", p.url()));
    p.run(move || url.set(address.clone()));
    p.settle(Duration::from_millis(300));
    assert_eq!(p.js("location.hash"), "#settings");
    p.js("aluminium.postMessage('settings'), 'ok'");
    let handle = p.handle.clone();
    p.run(move || assert!(handle.post_message("from app")));
    let seen = p.seen.clone();
    p.driver
        .pump_until(WAIT, |_| seen.messages.borrow().len() == 2);
    assert_eq!(*seen.messages.borrow(), ["settings", "a:from app"]);
}

fn a_failed_declaration_can_be_reloaded() {
    let mut p = open(None);
    let (url, missing) = (p.url, file_url(&p.dir, "missing.html"));
    p.run(move || url.set(missing.clone()));
    let id = p.id;
    let failed = p
        .driver
        .pump_until(WAIT, |d| d.web_view_failures_reported(id).unwrap_or(0) > 0);
    assert!(
        failed,
        "requests {:?}, navigated {:?}",
        p.seen.requests, p.seen.navigated
    );
    std::fs::write(p.dir.join("missing.html"), page("retry")).unwrap();
    let handle = p.handle.clone();
    p.run(move || assert!(handle.reload()));
    p.wait_loaded("missing.html");
    p.js("aluminium.postMessage('retried'), 'ok'");
    p.settle(Duration::from_millis(300));
    assert_eq!(*p.seen.messages.borrow(), ["retried"]);
}

fn a_failed_page_navigation_remains_a_page_on_reload() {
    bridge_tests::failed_page(&mut open(None));
}

fn an_interrupted_declaration_can_be_reloaded() {
    use aluminium_core::protocol::{Mutation, Prop};
    let mut p = open(None);
    let id = p.id;
    let address = file_url(&p.dir, "b.html");
    p.driver.apply(vec![
        Mutation::SetProp {
            id,
            prop: Prop::Url(address),
        },
        Mutation::ReloadWebView { id },
    ]);
    p.wait_loaded("b.html");
    p.js("aluminium.postMessage('reloaded'), 'ok'");
    p.settle(Duration::from_millis(300));
    assert_eq!(*p.seen.messages.borrow(), ["reloaded"]);
}

fn a_data_url_with_characters_to_escape_reports_its_title() {
    let mut p = open(None);
    bridge_tests::Browser::load(&mut p, r#"data:text/html,<title>a b</title>"x""#.to_owned());
    let seen = p.seen.clone();
    assert!(p.driver.pump_until(WAIT, |_| {
        seen.titles.borrow().iter().any(|title| title == "a b")
    }));
}

fn the_app_can_exchange_messages_with_its_data_document() {
    let mut p = open(None);
    let url = p.url;
    p.run(move || url.set("data:text/html,hello".to_owned()));
    p.wait_loaded("data:text/html,hello");
    p.js("window.aluminium.postMessage('from data'), 'ok'");
    let handle = p.handle.clone();
    p.run(move || assert!(handle.post_message("from app")));
    let id = p.id;
    assert!(p
        .driver
        .pump_until(WAIT, |d| d.page_messages(id).is_some_and(|m| !m.is_empty())));
    assert_eq!(p.driver.page_messages(id).unwrap(), ["from app"]);
    assert_eq!(*p.seen.messages.borrow(), ["from data"]);
}

fn messages_stay_with_the_declared_document() {
    let mut p = open(None);
    p.js("location.href = 'about:blank', 'ok'");
    p.wait_loaded("about:blank");
    p.js("window.aluminium.postMessage('from blank'), 'ok'");
    let handle = p.handle.clone();
    p.run(move || assert!(handle.post_message("from app")));
    p.settle(Duration::from_millis(300));
    assert_eq!(p.driver.page_messages(p.id), Some(Vec::new()));
    assert!(p.seen.messages.borrow().is_empty());
}

fn messages_travel_both_ways_in_order() {
    let mut p = open(None);
    // Page to host.
    p.js("window.aluminium.postMessage('from page'), 'ok'");
    // Host to page, which echoes each back.
    let handle = p.handle.clone();
    p.run(move || {
        for m in ["one", "two \"quoted\"", "three\nlines"] {
            assert!(handle.post_message(m));
        }
    });
    let seen = p.seen.clone();
    assert!(
        p.driver
            .pump_until(WAIT, |_| seen.messages.borrow().len() >= 4),
        "messages: {:?}",
        p.seen.messages.borrow()
    );
    assert_eq!(
        *p.seen.messages.borrow(),
        ["from page", "a:one", "a:two \"quoted\"", "a:three\nlines"]
    );
}

/// `MacosTestDriver::page_messages`: what the page's bridge received from
/// the app, in order, whether or not the page handles it; `None` for a
/// widget that is not a web view.
fn the_driver_reads_what_the_page_received() {
    let mut p = open(None);
    assert_eq!(p.driver.page_messages(p.id), Some(Vec::new()));
    let handle = p.handle.clone();
    p.run(move || {
        for m in ["one", "two \"quoted\""] {
            assert!(handle.post_message(m));
        }
    });
    let id = p.id;
    assert!(
        p.driver
            .pump_until(WAIT, |d| d.page_messages(id).is_some_and(|m| m.len() >= 2)),
        "received: {:?}",
        p.driver.page_messages(id)
    );
    // A page that drops its handler still receives (and logs) the message.
    p.js("window.aluminium.onmessage = null, 'ok'");
    let handle = p.handle.clone();
    p.run(move || assert!(handle.post_message("unhandled")));
    assert!(p
        .driver
        .pump_until(WAIT, |d| d.page_messages(id).is_some_and(|m| m.len() >= 3)));
    assert_eq!(
        p.driver.page_messages(id).unwrap(),
        ["one", "two \"quoted\"", "unhandled"]
    );
    let button = find_text(&p.driver, "Run");
    assert_eq!(p.driver.page_messages(button), None);
}

fn a_message_sent_with_a_new_url_waits_for_the_new_page() {
    let mut p = open(None);
    let (url, b, handle) = (p.url, file_url(&p.dir, "b.html"), p.handle.clone());
    // An effect made now is newer than the web view's `Url` effect, so in
    // the batch that changes the URL it runs second: its message follows
    // `SetProp(Url)` in one batch, before WebKit has heard of the load.
    p.run(move || {
        let handle = handle.clone();
        effect(move || {
            if url.get().ends_with("/b.html") {
                assert!(handle.post_message("hello"));
            }
        });
    });
    *p.action.borrow_mut() = Some(Box::new(move || url.set(b.clone())));
    let button = find_text(&p.driver, "Run");
    p.driver.perform(button, NativeAction::Click);
    p.wait_loaded("b.html");
    let seen = p.seen.clone();
    assert!(
        p.driver
            .pump_until(WAIT, |_| !seen.messages.borrow().is_empty()),
        "the message was lost"
    );
    assert_eq!(
        *p.seen.messages.borrow(),
        ["b:hello"],
        "the message waited for b instead of going to the page on its way out"
    );
}

fn a_web_view_is_a_web_area_to_accessibility() {
    let p = open(None);
    let tree = p.driver.a11y_tree();
    assert!(
        tree.lines().any(|l| l.trim_start().starts_with("web-area")),
        "no web-area role in\n{tree}"
    );
}

/// The web view keeps first responder once its page's field is clicked,
/// so typed keys reach the field (the backend used to take first
/// responder back, as the core does not focus web views).
fn typing_reaches_a_field_in_the_page() {
    let mut p = open(None);
    p.click_until("field", |p| p.js("document.activeElement.id") == "field");
    p.driver.run_for(Duration::from_millis(200));
    for c in ['h', 'i'] {
        p.driver
            .key_press(
                p.window,
                aluminium_core::Key::Character(c),
                aluminium_core::Modifiers::NONE,
            )
            .expect("key");
    }
    let mut value = String::new();
    for _ in 0..50 {
        value = p.js("document.getElementById('field').value");
        if value == "hi" {
            break;
        }
        p.driver.pump(Duration::from_millis(50));
    }
    assert_eq!(value, "hi", "the keys reached the page's field");
}

fn a_new_file_declaration_stops_delivery_to_the_previous_file() {
    let mut p = open(None);
    let (url, missing) = (p.url, file_url(&p.dir, "missing.html"));
    p.run(move || url.set(missing.clone()));
    p.settle(Duration::from_millis(800));
    assert_eq!(p.js("document.title"), "a", "a is still shown");
    let handle = p.handle.clone();
    p.run(move || assert!(handle.post_message("while a is shown")));
    p.js("aluminium.postMessage('still shown'), 'ok'");
    let seen = p.seen.clone();
    assert!(p
        .driver
        .pump_until(WAIT, |_| !seen.messages.borrow().is_empty()));
    p.settle(Duration::from_millis(300));
    assert_eq!(*seen.messages.borrow(), ["still shown"]);
    assert!(p.driver.page_messages(p.id).unwrap().is_empty());
}

/// Two `Url`s set in quick succession (before WebKit asks about the
/// first) both count as the app's own: the second loads, and the policy
/// that refuses every navigation is never asked.
fn two_quick_url_changes_load_the_second_without_asking() {
    let mut p = open(Some(Rc::new(|_| false)));
    let (b, c) = (file_url(&p.dir, "b.html"), file_url(&p.dir, "c.html"));
    let id = p.id;
    p.driver
        .apply(vec![aluminium_core::protocol::Mutation::SetProp {
            id,
            prop: aluminium_core::protocol::Prop::Url(b),
        }]);
    p.driver
        .apply(vec![aluminium_core::protocol::Mutation::SetProp {
            id,
            prop: aluminium_core::protocol::Prop::Url(c),
        }]);
    p.wait_loaded("c.html");
    assert_eq!(p.js("document.title"), "c");
    assert!(
        p.seen.requests.borrow().is_empty(),
        "the app's own loads were asked about: {:?}",
        p.seen.requests.borrow()
    );
}

/// A message posted for page C, while page B (being left) has not yet
/// finished loading, waits for C: WebKit finishing B before C's load
/// starts must not hand B the message.
fn a_message_for_the_next_page_never_reaches_the_page_being_left() {
    let mut p = open(None);
    let (url, b, c, handle) = (
        p.url,
        file_url(&p.dir, "b.html"),
        file_url(&p.dir, "c.html"),
        p.handle.clone(),
    );
    p.run(move || {
        let handle = handle.clone();
        effect(move || {
            if url.get().ends_with("/c.html") {
                assert!(handle.post_message("for c"));
            }
        });
    });
    // B commits (`on_navigated`), then C is requested at once: B's
    // `didFinishNavigation` comes before C's `didStartProvisional…`.
    *p.seen.on_b.borrow_mut() = Some(Box::new(move || url.set(c)));
    p.run(move || url.set(b.clone()));
    p.wait_loaded("c.html");
    let seen = p.seen.clone();
    p.driver
        .pump_until(WAIT, |_| !seen.messages.borrow().is_empty());
    p.settle(Duration::from_millis(300));
    assert_eq!(*p.seen.messages.borrow(), ["c:for c"]);
}

/// The app's `Url` with an upper-case host (WebKit loads it lower-cased)
/// is still the app's own load: the policy that refuses everything is not
/// asked, and the page loads.
fn a_url_whose_host_webkit_lowercases_loads_without_asking() {
    use std::io::{Read, Write};
    let server = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = server.local_addr().expect("port").port();
    std::thread::spawn(move || {
        for mut conn in server.incoming().take(8).flatten() {
            let mut request = [0u8; 2048];
            let _ = conn.read(&mut request);
            let body = "<title>served</title><p>here</p>";
            let _ = write!(
                conn,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let mut p = open(Some(Rc::new(|_| false)));
    let url = p.url;
    let target = format!("http://LOCALHOST:{port}/dashboard");
    p.run(move || url.set(target.clone()));
    let id = p.id;
    let loaded = p.driver.pump_until(WAIT, |d| {
        d.web_view_url(id)
            .is_some_and(|u| u.ends_with("/dashboard"))
    });
    assert!(loaded, "the page did not load: {:?}", p.url());
    let mut title = String::new();
    for _ in 0..100 {
        title = p.js("document.title");
        if title == "served" {
            break;
        }
        p.driver.pump(Duration::from_millis(50));
    }
    assert_eq!(title, "served");
    assert!(
        p.seen.requests.borrow().is_empty(),
        "the app's own load was asked about: {:?}",
        p.seen.requests.borrow()
    );
}

/// [`open_with_role`] with a Default-role "Run" counting its clicks, and
/// `#field` replaced with a textarea.
fn open_with_default_button() -> (Page, Rc<std::cell::Cell<u32>>) {
    let mut p = open_with_role(None, ButtonRole::Default);
    p.js("document.getElementById('field').outerHTML = '<textarea id=\"field\" spellcheck=\"false\"></textarea>'");
    let pressed = Rc::new(std::cell::Cell::new(0));
    let count = pressed.clone();
    *p.action.borrow_mut() = Some(Box::new(move || count.set(count.get() + 1)));
    (p, pressed)
}

fn press(p: &mut Page, key: aluminium_core::Key) {
    p.driver
        .key_press(p.window, key, aluminium_core::Modifiers::NONE)
        .expect("key");
}

/// Return in a page's textarea is the page's: a newline, and the window's
/// Default button is not clicked.
fn return_in_a_textarea_is_a_newline_not_the_default_button() {
    let (mut p, pressed) = open_with_default_button();
    p.click_until("field", |p| p.js("document.activeElement.id") == "field");
    press(&mut p, aluminium_core::Key::Character('x'));
    press(&mut p, aluminium_core::Key::Enter);
    let mut value = String::new();
    for _ in 0..40 {
        value = p.js("document.getElementById('field').value");
        if value == "x\n" {
            break;
        }
        p.driver.pump(Duration::from_millis(50));
    }
    p.settle(Duration::from_millis(300));
    assert_eq!((value.as_str(), pressed.get()), ("x\n", 0));
}

/// Return the page does not handle (no field focused in it) comes back
/// from WebKit and clicks the window's Default button, once.
fn return_the_page_leaves_unhandled_clicks_the_default_button() {
    let (mut p, pressed) = open_with_default_button();
    p.click_until("field", |p| p.js("document.activeElement.id") == "field");
    assert_eq!(
        p.js("(function () { document.activeElement.blur(); return document.activeElement.tagName; })()"),
        "BODY"
    );
    press(&mut p, aluminium_core::Key::Enter);
    let count = pressed.clone();
    p.driver.pump_until(WAIT, |_| count.get() > 0);
    p.settle(Duration::from_millis(300));
    assert_eq!(pressed.get(), 1, "the Default button, once");
    assert_eq!(p.js("document.getElementById('field').value"), "");
}

fn web_inspector_follows_the_build_profile() {
    use objc2_foundation::NSObjectProtocol;
    let page = open(None);
    let view = page
        .driver
        .view(page.id)
        .unwrap()
        .downcast::<objc2_web_kit::WKWebView>()
        .unwrap();
    if view.respondsToSelector(objc2::sel!(isInspectable)) {
        // SAFETY: the getter is available and this is the main thread.
        assert_eq!(
            unsafe { view.isInspectable() },
            cfg!(all(debug_assertions, feature = "web-inspector"))
        );
    }
}

fn web_script_sheets_answer_alert_confirm_and_prompt() {
    let mut p = open(None);
    for answer in [Some(0), Some(0), Some(1), Some(0), Some(1)] {
        p.driver.respond_to_next_alert(answer);
    }
    let result = p.js(
        "alert('Notice'), JSON.stringify([confirm('OK?'), confirm('Cancel?'), \
         prompt('Name','Ada'), prompt('Cancel','text')])",
    );
    assert_eq!(result, r#"[true,false,"Ada",null]"#);
    let shown = p.driver.presented_dialogs();
    assert_eq!(shown.len(), 5);
    assert!(shown.iter().all(|(_, over)| !over));
}

fn web_script_sheets_can_be_silenced_until_the_app_changes_url() {
    let mut p = open(None);
    for i in 1..=2 {
        p.driver.respond_to_next_alert(Some(0));
        assert_eq!(p.js(&format!("alert('message {i}'), 'ok'")), "ok");
        assert!(!p.driver.last_alert().unwrap().showsSuppressionButton());
    }
    p.driver.hold_next_alert();
    p.js(r"setTimeout(() => aluminium.postMessage(prompt('Edit','before\nline')), 0), 'ok'");
    assert!(p.driver.pump_until(WAIT, |d| d
        .last_alert()
        .is_some_and(|a| a.informativeText().to_string() == "Edit")));
    let alert = p.driver.last_alert().unwrap();
    let field = alert
        .accessoryView()
        .unwrap()
        .downcast::<objc2_app_kit::NSTextField>()
        .unwrap();
    assert_eq!(field.stringValue().to_string(), "before⏎line");
    field.setStringValue(&objc2_foundation::NSString::from_str("before⏎line edited"));
    alert
        .suppressionButton()
        .unwrap()
        .setState(objc2_app_kit::NSControlStateValueOn);
    // SAFETY: this is the live alert's own button on the main thread.
    unsafe { alert.buttons().objectAtIndex(0).performClick(None) };
    let seen = p.seen.clone();
    assert!(p
        .driver
        .pump_until(WAIT, |_| !seen.messages.borrow().is_empty()));
    assert_eq!(*p.seen.messages.borrow(), ["before⏎line edited"]);
    assert_eq!(
        p.js("JSON.stringify([confirm('again'),prompt('again')])"),
        "[false,null]"
    );
    assert_eq!(p.driver.presented_dialogs().len(), 3);
    p.js("setTimeout(() => location.assign('b.html'), 0), 'ok'");
    p.wait_loaded("b.html");
    assert_eq!(p.js("String(confirm('Still muted'))"), "false");
    assert_eq!(p.driver.presented_dialogs().len(), 3);
    let (url, next) = (p.url, file_url(&p.dir, "c.html"));
    p.run(move || url.set(next.clone()));
    p.wait_loaded("c.html");
    p.driver.respond_to_next_alert(Some(0));
    assert_eq!(p.js("String(confirm('New document'))"), "true");
}

fn web_script_sheet_names_the_requesting_frame_and_closes_with_the_view() {
    let mut p = open(None);
    let site = bridge_tests::Site::new();
    p.driver.hold_next_alert();
    p.js(&format!("document.body.appendChild(Object.assign(document.createElement('iframe'), {{src:'{}'}})), 'ok'", site.url("child")));
    bridge_tests::respond(
        site.request(&mut p, "child"),
        "<script>confirm('From frame')</script>",
    );
    assert!(p.driver.pump_until(WAIT, |d| d.last_alert().is_some()));
    let alert = p.driver.last_alert().unwrap();
    assert_eq!(
        alert.messageText().to_string(),
        site.url("").trim_end_matches('/')
    );
    assert_eq!(alert.informativeText().to_string(), "From frame");
    assert!(p.driver.window(p.window).unwrap().attachedSheet().is_some());
    drop(p);
}

fn web_file_input_chooses_files_and_cancels() {
    let mut p = open(None);
    p.js(r#"(() => {
        const input = document.createElement('input');
        input.type = 'file';
        input.id = 'upload';
        input.multiple = true;
        input.onchange = () => aluminium.postMessage(Array.from(input.files, f => f.name).join(','));
        input.oncancel = () => aluminium.postMessage('cancel');
        document.body.prepend(input);
        return 'ok';
    })()"#);
    p.driver
        .respond_to_next_file_dialog(Some(vec![p.dir.join("b.html"), p.dir.join("c.html")]))
        .unwrap();
    p.click_until("upload", |p| !p.driver.presented_dialogs().is_empty());
    let seen = p.seen.clone();
    assert!(p
        .driver
        .pump_until(WAIT, |_| !seen.messages.borrow().is_empty()));
    assert_eq!(*p.seen.messages.borrow(), ["b.html,c.html"]);
    let panel = p
        .driver
        .last_file_panel()
        .unwrap()
        .downcast::<objc2_app_kit::NSOpenPanel>()
        .unwrap();
    assert!(
        panel.allowsMultipleSelection() && panel.canChooseFiles() && !panel.canChooseDirectories()
    );
    p.js("document.getElementById('upload').value='', document.getElementById('upload').multiple=false, 'ok'");
    p.driver.respond_to_next_file_dialog(None).unwrap();
    p.click_until("upload", |p| p.driver.presented_dialogs().len() == 2);
    assert!(p
        .driver
        .pump_until(WAIT, |_| seen.messages.borrow().len() == 2));
    assert_eq!(*p.seen.messages.borrow(), ["b.html,c.html", "cancel"]);
    assert_eq!(
        p.js("String(document.getElementById('upload').files.length)"),
        "0"
    );
}

fn web_file_input_chooses_a_directory() {
    let mut p = open(None);
    p.js(r#"(() => {
        const input = document.createElement('input');
        input.type = 'file';
        input.id = 'folder';
        input.webkitdirectory = true;
        input.onchange = () => aluminium.postMessage(Array.from(input.files, f => f.name).sort().join(','));
        document.body.prepend(input);
        return 'ok';
    })()"#);
    p.driver
        .respond_to_next_file_dialog(Some(vec![p.dir.to_path_buf()]))
        .unwrap();
    p.click_until("folder", |p| !p.driver.presented_dialogs().is_empty());
    let seen = p.seen.clone();
    assert!(
        p.driver
            .pump_until(WAIT, |_| !seen.messages.borrow().is_empty()),
        "shown {:?}",
        p.driver.presented_dialogs()
    );
    assert_eq!(*p.seen.messages.borrow(), ["a.html,b.html,c.html"]);
    let panel = p
        .driver
        .last_file_panel()
        .unwrap()
        .downcast::<objc2_app_kit::NSOpenPanel>()
        .unwrap();
    assert!(panel.canChooseDirectories() && !panel.canChooseFiles());
}

fn web_sheet_ends_when_only_the_view_is_removed() {
    let visible = signal(true);
    let mut driver = driver(App::new().window(Window::new("Page", move || {
        Column::new()
            .child(Text::new("Stays"))
            .child(show(
                move || visible.get(),
                || WebView::new("about:blank").into(),
            ))
            .into()
    })));
    let id = only(&driver, WidgetKind::WebView);
    let window = driver.window(WindowId(1)).unwrap();
    assert!(driver.pump_until(WAIT, |d| d.web_view_url(id).as_deref()
        == Some("about:blank")
        && d.web_view_loading(id) == Some(false)));
    driver.hold_next_alert();
    driver
        .evaluate_js(id, "setTimeout(() => alert('Notice'), 0), 'ok'", WAIT)
        .unwrap();
    assert!(driver.pump_until(WAIT, |_| window.attachedSheet().is_some()));
    visible.set(false);
    let batch = driver.core().flush();
    driver.apply(batch);
    assert!(driver.pump_until(WAIT, |d| d.view(id).is_none()
        && window.attachedSheet().is_none()));
    assert!(window.isVisible());
}

fn web_reload_loop_keeps_the_dialog_count() {
    let mut p = open(None);
    for count in 1..=4 {
        p.driver.respond_to_next_alert(Some(0));
        p.js("alert('Again'), 'ok'");
        assert_eq!(
            p.driver.last_alert().unwrap().showsSuppressionButton(),
            count >= 3
        );
        p.seen.navigated.borrow_mut().clear();
        p.js("setTimeout(() => location.reload(), 0), 'ok'");
        p.wait_loaded("a.html");
    }
    p.seen.navigated.borrow_mut().clear();
    bridge_tests::Browser::reload(&mut p);
    p.wait_loaded("a.html");
    p.driver.respond_to_next_alert(Some(0));
    p.js("alert('Fresh'), 'ok'");
    assert!(!p.driver.last_alert().unwrap().showsSuppressionButton());
}

fn web_long_lines_fit_the_screen() {
    check_web_sheet("'W'.repeat(100000)");
}

fn web_many_lines_fit_the_screen() {
    check_web_sheet(r"'x\n'.repeat(400)");
}

fn check_web_sheet(body: &str) {
    let mut p = open(None);
    for _ in 0..2 {
        p.driver.respond_to_next_alert(Some(0));
        p.js("alert('One'), 'ok'");
    }
    p.driver.hold_next_alert();
    p.js(&format!(
        r"setTimeout(() => prompt('a\u202eb' + {body} + 'end', 'x\u2066y' + 'z'.repeat(100000)), 0), 'ok'"
    ));
    assert!(p.driver.pump_until(WAIT, |d| d
        .last_alert()
        .is_some_and(|a| a.accessoryView().is_some())));
    p.driver.run_for(Duration::from_millis(500));
    let alert = p.driver.last_alert().unwrap();
    let window = alert.window();
    let screen = window.screen().unwrap().visibleFrame();
    let buttons = alert.buttons();
    assert_eq!(buttons.count(), 2);
    for button in buttons.iter().chain(alert.suppressionButton()) {
        let rect = window.convertRectToScreen(button.convertRect_toView(button.bounds(), None));
        assert!(
            objc2_foundation::NSContainsRect(screen, rect),
            "button {rect:?} outside {screen:?}"
        );
    }
    assert!(alert.showsSuppressionButton());
    let accessory = alert.accessoryView().unwrap();
    let children = accessory.subviews();
    let scroll = children
        .iter()
        .find_map(|v| v.downcast::<objc2_app_kit::NSScrollView>().ok())
        .unwrap();
    let body = scroll
        .documentView()
        .unwrap()
        .downcast::<objc2_app_kit::NSTextView>()
        .unwrap();
    let message = body.string().to_string();
    assert!(message.starts_with("ab"));
    if message.chars().count() > 2048 {
        assert!(message.ends_with("\n… 97957 more characters not shown"));
    } else {
        assert!(message.ends_with("end"));
    }
    body.scrollRangeToVisible(objc2_foundation::NSRange::new(
        message.encode_utf16().count() - 1,
        1,
    ));
    assert!(scroll.contentView().bounds().origin.y > 0.0);
    let field = children
        .iter()
        .find_map(|v| v.downcast::<objc2_app_kit::NSTextField>().ok())
        .unwrap();
    let text = field.stringValue().to_string();
    assert!(text.starts_with("xy") && text.len() == 2048);
    assert!(!field.isEditable());
    assert!(alert.informativeText().to_string().contains("read-only"));
    // SAFETY: the button belongs to the visible sheet on this thread.
    unsafe { buttons.objectAtIndex(1).performClick(None) };
}

fn web_untouched_prompt_returns_the_full_default() {
    let mut p = open(None);
    p.driver.respond_to_next_alert(Some(0));
    assert_eq!(
        p.js(r"(() => {
        const value = 'x'.repeat(100000) + '\r\n\u2066last';
        return String(prompt('Keep?', value) === value);
    })()"),
        "true"
    );
}

fn web_page_text_uses_unicode_replacement_and_preserves_defaults() {
    let mut p = open(None);
    for (script, result) in [
        (r"alert('text\ud800🌎'), 'ok'", "ok"),
        (r"confirm('text\ud800🌎')", "true"),
        (r"prompt('text\ud800🌎','a\udc00b') === 'a\udc00b'", "true"),
    ] {
        p.driver.respond_to_next_alert(Some(0));
        assert_eq!(p.js(script), result);
        assert_eq!(
            p.driver.last_alert().unwrap().informativeText().to_string(),
            "text�🌎"
        );
    }
}

fn web_tall_glyphs_scroll() {
    check_web_sheet(r"'\u{1242b}'.repeat(250)");
}

fn muted_page() -> Page {
    let mut p = open(None);
    for _ in 0..2 {
        p.driver.respond_to_next_alert(Some(0));
        p.js("alert('Notice'), 'ok'");
    }
    p.driver.hold_next_alert();
    p.js("setTimeout(() => alert('Third'), 0), 'ok'");
    assert!(p.driver.pump_until(WAIT, |d| d
        .last_alert()
        .is_some_and(|a| a.showsSuppressionButton())));
    let alert = p.driver.last_alert().unwrap();
    alert
        .suppressionButton()
        .unwrap()
        .setState(objc2_app_kit::NSControlStateValueOn);
    // SAFETY: this is the live sheet's button on the main thread.
    unsafe { alert.buttons().objectAtIndex(0).performClick(None) };
    p.js("alert('Muted'), 'ok'");
    p
}

fn web_failed_app_load_keeps_the_mute() {
    let mut p = muted_page();
    let (url, missing) = (p.url, file_url(&p.dir, "missing.html"));
    p.run(move || url.set(missing.clone()));
    let id = p.id;
    assert!(p
        .driver
        .pump_until(WAIT, |d| d.web_view_failures_reported(id) == Some(1)));
    p.js("alert('Still muted'), 'ok'");
    assert_eq!(p.driver.presented_dialogs().len(), 3);
}

fn web_three_quick_cancellations_mute_across_sites() {
    let mut p = open(None);
    // A sheet left up for the user does not count toward automatic mute.
    for i in 0..4 {
        let site = bridge_tests::Site::new();
        let path = format!("next{i}");
        // Alternate sites so the next document can commit while the
        // previous site's JavaScript is waiting on the sheet.
        let mut url = site.url(&path);
        if i % 2 == 1 {
            url = url.replace("127.0.0.1", "localhost");
        }
        p.js(&format!(
            "setTimeout(() => location.assign('{url}'), 0), 'ok'"
        ));
        let request = site.request(&mut p, &path);
        p.driver.hold_next_alert();
        let message = format!("Notice {i}");
        p.js(&format!("setTimeout(() => alert('{message}'), 0), 'ok'"));
        assert!(p.driver.pump_until(WAIT, |d| d
            .last_alert()
            .is_some_and(|a| a.informativeText().to_string() == message)));
        match i {
            0 => p.driver.run_for(Duration::from_millis(3250)),
            1 => p.driver.run_for(Duration::from_millis(1500)),
            _ => {}
        }
        bridge_tests::respond(request, "<title>Next</title>");
        let seen = p.seen.clone();
        assert!(
            p.driver.pump_until(WAIT, |_| seen
                .navigated
                .borrow()
                .iter()
                .any(|u| u.ends_with(&path))),
            "no commit for {url}"
        );
        p.wait_loaded(&path);
    }
    p.js("alert('Muted'), 'ok'");
    assert_eq!(p.driver.presented_dialogs().len(), 4);
}

fn web_app_load_does_not_wait_for_the_pages_dialogs() {
    let mut p = open(None);
    let window = p.driver.window(p.window).unwrap();
    // Ask again and again, with the page's own way out already pending.
    let held = |p: &mut Page, message: &str| {
        let site = bridge_tests::Site::new();
        let url = site.url("own");
        p.js(&format!(
            "setTimeout(() => location.assign('{url}'), 0), 'ok'"
        ));
        let request = site.request(p, "own");
        p.driver.hold_next_alert();
        p.js(&format!(
            "setTimeout(() => {{ for (let i = 0; i < 20; i++) confirm('{message}'); }}, 0), 'ok'"
        ));
        assert!(p.driver.pump_until(WAIT, |d| d
            .last_alert()
            .is_some_and(|a| a.informativeText().to_string() == message)));
        (site, request)
    };
    let pending = held(&mut p, "First");
    p.driver.run_for(Duration::from_millis(300));
    assert!(window.attachedSheet().is_some(), "not for the page's own");
    // Not through the button, which the sheet blocks.
    p.url.set(file_url(&p.dir, "c.html"));
    let batch = p.driver.core().flush();
    p.driver.apply(batch);
    p.wait_loaded("c.html");
    assert!(p
        .driver
        .pump_until(WAIT, |_| window.attachedSheet().is_none()));
    assert_eq!(p.driver.presented_dialogs().len(), 1);
    drop(pending);

    let pending = held(&mut p, "Second");
    p.seen.navigated.borrow_mut().clear();
    assert!(p.handle.reload());
    let batch = p.driver.core().flush();
    p.driver.apply(batch);
    let seen = p.seen.clone();
    assert!(p
        .driver
        .pump_until(WAIT, |_| !seen.navigated.borrow().is_empty()));
    p.wait_loaded("c.html");
    assert!(p
        .driver
        .pump_until(WAIT, |_| window.attachedSheet().is_none()));
    assert_eq!(p.driver.presented_dialogs().len(), 2);
    drop(pending);
    // The new page can ask.
    p.driver.respond_to_next_alert(Some(0));
    assert_eq!(p.js("String(confirm('New'))"), "true");
}

/// Have the web view show a page of `address`, which needs no server.
fn become_page_of(p: &mut Page, address: &str) {
    use objc2_foundation::{NSString, NSURL};
    let view = p.driver.view(p.id).unwrap();
    let page = NSString::from_str("<p>A page</p>");
    let base = NSURL::URLWithString(&NSString::from_str(address)).unwrap();
    // SAFETY: WKWebView's method; it returns an object or nil.
    let _: Option<Retained<AnyObject>> =
        unsafe { msg_send![&view, loadHTMLString: &*page, baseURL: &*base] };
    let host = address.split("//").nth(1).unwrap();
    let seen = p.seen.clone();
    assert!(p.driver.pump_until(WAIT, |_| seen
        .navigated
        .borrow()
        .iter()
        .any(|url| url.contains(host))));
}

/// The sheet of `script`, which stays up, and its title.
fn held_sheet(p: &mut Page, script: &str) -> (Retained<NSAlert>, Retained<NSTextField>) {
    let before = p.driver.presented_dialogs().len();
    p.driver.hold_next_alert();
    p.js(&format!("setTimeout(() => {script}, 0), 'ok'"));
    assert!(p
        .driver
        .pump_until(WAIT, |d| d.presented_dialogs().len() > before));
    p.driver.run_for(Duration::from_millis(500));
    let alert = p.driver.last_alert().unwrap();
    fn find(view: &NSView, text: &str) -> Option<Retained<NSTextField>> {
        if let Some(field) = view.downcast_ref::<NSTextField>() {
            if field.stringValue().to_string() == text {
                return Some(Retained::from(field));
            }
        }
        view.subviews().iter().find_map(|v| find(&v, text))
    }
    let content = alert.window().contentView().unwrap();
    let title = find(&content, &alert.messageText().to_string()).expect("the title");
    (alert, title)
}

/// The sheet and the open panel show the whole host that asks, on several lines, and whole labels of its end if even that is not enough.
fn web_hosts_are_shown_whole() {
    let mut p = open(None);
    let [a, b, c, d] = [("a", 63), ("b", 63), ("c", 63), ("d", 61)].map(|(x, n)| x.repeat(n));
    let long = format!("https://{a}.{b}.{c}.{d}");
    let many = format!("https://{}evil.test", "bank.example.".repeat(18));
    for address in [
        "https://evilabank.example",
        "https://login-mybank.example",
        "https://evil-firstbank.example",
        "https://xn--mybnk-xqa.example",
        "https://[2001:db8:1234:5678:9abc:def0:1111:2222]:8443",
        &long,
        &many,
    ] {
        become_page_of(&mut p, address);
        let shown = |text: &str| match text.replace('\n', "").split_once('…') {
            None => assert_eq!(text.replace('\n', ""), address),
            Some((scheme, end)) => {
                assert!(address.len() > 200, "{text}");
                assert_eq!(scheme, "https://");
                assert!(
                    end.starts_with('.') && end.matches('.').count() >= 3,
                    "{text}"
                );
                assert!(address.ends_with(end), "{text}");
            }
        };
        let (alert, title) = held_sheet(&mut p, r"confirm('line\n'.repeat(60))");
        shown(&alert.messageText().to_string());
        // All of it is drawn, and the buttons are on the screen.
        let has = title.bounds().size;
        let needs = title.cell().unwrap().cellSizeForBounds(NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(has.width, 10_000.0),
        ));
        assert!(needs.height <= has.height + 0.5, "{needs:?} in {has:?}");
        let sheet = alert.window();
        let screen = sheet.screen().unwrap().visibleFrame();
        for button in alert.buttons().iter() {
            let place = button.convertRect_toView(button.bounds(), None);
            let place = sheet.convertRectToScreen(place);
            assert!(
                place.origin.y >= screen.origin.y
                    && place.origin.y + place.size.height <= screen.origin.y + screen.size.height,
                "{place:?} in {screen:?}"
            );
        }
        // SAFETY: the button belongs to the visible sheet on this thread.
        unsafe { alert.buttons().objectAtIndex(1).performClick(None) };
        p.driver
            .pump_until(WAIT, |d| d.attached_sheet(WindowId(1)).is_none());

        p.driver.respond_to_next_file_dialog(None).unwrap();
        p.js(
            "(() => { const file = document.createElement('input'); file.type = 'file'; \
             document.body.append(file); file.click(); return 'ok'; })()",
        );
        assert!(p.driver.pump_until(WAIT, |d| {
            d.last_file_panel().is_some_and(|panel| {
                panel
                    .message()
                    .to_string()
                    .ends_with(&address[address.len() - 9..])
            })
        }));
        let message = p.driver.last_file_panel().unwrap().message();
        shown(&message.to_string());
    }
}

/// However many marks a page stacks on a character, the title looks the same.
fn web_marks_stay_off_who_asks() {
    let picture = |marks: &str| {
        let mut p = open(None);
        become_page_of(&mut p, "https://page.test");
        let (alert, title) =
            held_sheet(&mut p, &format!("confirm(('x' + {marks} + ' ').repeat(3))"));
        let content = alert.window().contentView().unwrap();
        let place = title.convertRect_toView(title.bounds(), Some(&content));
        let rep = content
            .bitmapImageRepForCachingDisplayInRect(place)
            .unwrap();
        content.cacheDisplayInRect_toBitmapImageRep(place, &rep);
        let size = (rep.pixelsWide(), rep.pixelsHigh());
        let pixels: Vec<[f64; 4]> = (0..size.0 * size.1)
            .map(|i| {
                let color = rep.colorAtX_y(i % size.0, i / size.0).unwrap();
                [
                    color.redComponent(),
                    color.greenComponent(),
                    color.blueComponent(),
                    color.alphaComponent(),
                ]
            })
            .collect();
        // SAFETY: the button belongs to the visible sheet on this thread.
        unsafe { alert.buttons().objectAtIndex(0).performClick(None) };
        (size, pixels)
    };
    let clean = picture("''");
    assert!(clean.1.iter().any(|p| p != &clean.1[0]), "nothing drawn");
    let marks = [
        r"'\u0300'.repeat(200)",
        r"'\u0300\u200d'.repeat(200)",
        r"'\u20dd'.repeat(200)",
        r"'\u0489'.repeat(200)",
        // On a letter that has two already.
        r"'\u01fa' + '\u0301'.repeat(200)",
        r"'X' + '\u0301'.repeat(200)",
    ];
    for marks in marks {
        let marked = picture(marks);
        assert_eq!(clean.0, marked.0);
        let pairs = clean.1.iter().flatten().zip(marked.1.iter().flatten());
        let other = pairs.filter(|(a, b)| (*a - *b).abs() > 0.1).count();
        assert_eq!(other, 0, "{marks} drawn over who asks");
    }
}

fn web_restart_preserves_the_pending_reset() {
    let mut p = muted_page();
    let site = bridge_tests::Site::new();
    bridge_tests::Browser::load(&mut p, site.url("pending"));
    let first = site.request(&mut p, "pending");
    let view = p.driver.view(p.id).unwrap();
    super::typed_overrides::end_web_process(&view);
    let retry = site.request(&mut p, "pending");
    drop(first);
    bridge_tests::respond(retry, "<title>Restarted</title>");
    p.wait_loaded("pending");
    p.driver.respond_to_next_alert(Some(0));
    assert_eq!(p.js("String(confirm('New site'))"), "true");
    assert!(!p.driver.last_alert().unwrap().showsSuppressionButton());
}

fn web_emoji_layout_is_bounded() {
    let mut p = open(None);
    p.driver.respond_to_next_alert(Some(0));
    let start = std::time::Instant::now();
    assert_eq!(
        p.js(r"(() => {
        const text = '🌎'.repeat(100000);
        return String(prompt(text, text) === text);
    })()"),
        "true"
    );
    let elapsed = start.elapsed();
    // About a second on a free Mac; without the limit on the text, over 30.
    assert!(elapsed < WAIT, "prompt took {elapsed:?}");
    let alert = p.driver.last_alert().unwrap();
    assert!(alert
        .informativeText()
        .to_string()
        .contains("97952 more characters not shown"));
}

fn shortcut_page(app: App) -> Page {
    let mut p = open_with_app(None, ButtonRole::Normal, app, true);
    p.click_until("field", |p| p.js("document.activeElement.id") == "field");
    p.js(r#"(() => {
        window.keys = [];
        document.addEventListener('keydown', e => {
            if (e.metaKey) {
                keys.push(e.isComposing ? "marked:" + e.key : e.key);
                if (window.veto) e.preventDefault();
            }
        });
        field.oninput = e => keys.push(e.inputType);
        return 'ready';
    })()"#);
    p
}

fn send(p: &mut Page, c: char, modifiers: Modifiers) {
    p.driver
        .key_press(p.window, Key::Character(c), modifiers)
        .unwrap();
}

fn expect_keys(p: &mut Page, expected: &str) {
    let start = std::time::Instant::now();
    while p.js("keys.join(',')") != expected && start.elapsed() < WAIT {
        p.settle(Duration::from_millis(30));
    }
    p.settle(Duration::from_millis(120));
    assert_eq!(p.js("keys.splice(0).join(',')"), expected);
}

fn web_shortcuts_editor() {
    use aluminium_core::Shortcut;
    let calls = Rc::new(std::cell::Cell::new(0));
    let count = calls.clone();
    let mut p = shortcut_page(App::new().menu_bar(move || {
        let count = count.clone();
        MenuBar::new().menu(Menu::standard_edit()).menu(
            Menu::new("File").item(
                MenuItem::new("Save", move || count.set(count.get() + 1))
                    .shortcut(Shortcut::primary('s')),
            ),
        )
    }));
    // An editor with its own history has no native undo entries.
    p.js("window.veto = true");
    send(&mut p, 'z', Modifiers::PRIMARY);
    send(&mut p, 'z', Modifiers::PRIMARY | Modifiers::SHIFT);
    send(&mut p, 'a', Modifiers::PRIMARY);
    send(&mut p, 'b', Modifiers::PRIMARY);
    send(&mut p, 's', Modifiers::PRIMARY);
    expect_keys(&mut p, "z,Z,a,b");
    assert_eq!(calls.get(), 1);
    p.driver.choose_menu_item(&["Edit", "Undo"]).unwrap();
    p.driver.choose_menu_item(&["Edit", "Redo"]).unwrap();
    expect_keys(&mut p, "z,Z");
}

// Like a native text field, the web editor gets its editing shortcuts
// even if the app uses the same key. Unlike a native text field it can
// hand one back.
fn web_shortcuts_fallback() {
    let (mut p, calls) = archive_page();
    p.js("window.veto = true");
    send(&mut p, 'a', Modifiers::PRIMARY);
    expect_keys(&mut p, "a");
    assert_eq!(calls.get(), 0);
    p.js("window.veto = false");
    send(&mut p, 'a', Modifiers::PRIMARY);
    expect_keys(&mut p, "a");
    assert_eq!(calls.get(), 1);
}

/// Command shortcuts of the app come before the page. Its others, and Escape
/// for the Cancel button, come after it, if the page has no use for them.
fn web_keys_order() {
    use aluminium_core::Shortcut;
    let (saved, other) = (
        Rc::new(std::cell::Cell::new(0)),
        Rc::new(std::cell::Cell::new(0)),
    );
    let (s, o) = (saved.clone(), other.clone());
    let app = App::new().menu_bar(move || {
        let item = |of: &Rc<std::cell::Cell<i32>>, shortcut| {
            let of = of.clone();
            MenuItem::new("Item", move || of.set(of.get() + 1)).shortcut(shortcut)
        };
        let control = Shortcut::new(Key::Character('j'), Modifiers::CONTROL);
        let file = Menu::new("File").item(item(&s, Shortcut::primary('s')));
        let plain = item(&o, Shortcut::new(Key::F(8), Modifiers::NONE));
        MenuBar::new().menu(file.item(item(&o, control)).item(plain))
    });
    let mut p = open_with_app(None, ButtonRole::Cancel, app, false);
    let cancelled = Rc::new(std::cell::Cell::new(0));
    let n = cancelled.clone();
    *p.action.borrow_mut() = Some(Box::new(move || n.set(n.get() + 1)));
    p.click_until("field", |p| p.js("document.activeElement.id") == "field");
    p.js(
        "(() => { window.keys = []; document.addEventListener('keydown', e => {
            keys.push(e.key); if (window.veto) e.preventDefault(); }); return 'ok'; })()",
    );
    for (page_uses, apps) in [("true", 0), ("false", 1)] {
        p.js(&format!("window.veto = {page_uses}"));
        for (key, modifiers, name) in [
            (Key::Escape, Modifiers::NONE, "Escape"),
            (Key::Character('j'), Modifiers::CONTROL, "j"),
            (Key::F(8), Modifiers::NONE, "F8"),
        ] {
            cancelled.set(0);
            other.set(0);
            p.driver.key_press(p.window, key, modifiers).unwrap();
            expect_keys(&mut p, name);
            let did = cancelled.get() + other.get();
            assert_eq!(did, apps, "{name}, which the page uses: {page_uses}");
        }
        saved.set(0);
        send(&mut p, 's', Modifiers::PRIMARY);
        p.settle(Duration::from_millis(300));
        expect_keys(&mut p, "");
        assert_eq!(saved.get(), 1, "Command+S");
    }
}

/// A page that has its keys first has Command shortcuts too; the app gets those
/// that the page does not use, once, and F6 in any case.
fn web_keys_page_first() {
    use aluminium_core::Shortcut;
    let called = Rc::new(std::cell::Cell::new(0));
    let n = called.clone();
    let app = App::new().menu_bar(move || {
        let item = |name, shortcut| {
            let n = n.clone();
            MenuItem::new(name, move || n.set(n.get() + 1)).shortcut(shortcut)
        };
        let f6 = item("F6", Shortcut::new(Key::F(6), Modifiers::NONE));
        MenuBar::new().menu(
            Menu::new("File")
                .item(item("Save", Shortcut::primary('s')))
                .item(f6),
        )
    });
    // Command+X is the button's, and what one edits with.
    let mut p = open_with_keys(None, ButtonRole::Normal, app, true, WebKeys::PageFirst);
    p.click_until("field", |p| p.js("document.activeElement.id") == "field");
    p.js(
        "(() => { window.keys = []; document.addEventListener('keydown', e => {
            keys.push(e.key); if (window.veto) e.preventDefault(); }); return 'ok'; })()",
    );
    for (page_uses, apps) in [("true", 0), ("false", 1)] {
        p.js(&format!("window.veto = {page_uses}"));
        called.set(0);
        send(&mut p, 's', Modifiers::PRIMARY);
        expect_keys(&mut p, "s");
        p.settle(Duration::from_millis(300));
        assert_eq!(
            called.get(),
            apps,
            "Command+S, the page uses it: {page_uses}"
        );
        called.set(0);
        p.driver
            .key_press(p.window, Key::F(6), Modifiers::NONE)
            .unwrap();
        p.settle(Duration::from_millis(300));
        assert_eq!(called.get(), 1, "F6");
        expect_keys(&mut p, "");
    }
    send(&mut p, 'x', Modifiers::NONE);
    expect_keys(&mut p, "x");
}

/// Keys that come faster than the page answers, and that it does not use: it
/// hears each once, and so does the app, if the key is one of its own.
fn web_keys_in_haste() {
    use aluminium_core::Shortcut;
    let called = Rc::new(RefCell::new(Vec::new()));
    let c = called.clone();
    let app = App::new().menu_bar(move || {
        let item = |name: &'static str, shortcut| {
            let c = c.clone();
            MenuItem::new(name, move || c.borrow_mut().push(name)).shortcut(shortcut)
        };
        MenuBar::new().menu(
            Menu::new("File")
                .item(item("s", Shortcut::primary('s')))
                .item(item("F8", Shortcut::new(Key::F(8), Modifiers::NONE))),
        )
    });
    let mut p = open_with_keys(None, ButtonRole::Normal, app, true, WebKeys::PageFirst);
    hear_keys(&mut p);
    p.click_until("field", |p| p.js("document.activeElement.id") == "field");
    let (none, command) = (Modifiers::NONE, Modifiers::PRIMARY);
    let letter = Key::Character;
    for (keys, heard, apps) in [
        (
            [(Key::F(8), none), (Key::F(9), none), (Key::F(8), none)],
            "F8,F9,F8",
            vec!["F8", "F8"],
        ),
        (
            [
                (letter('j'), command),
                (letter('s'), command),
                (letter('l'), command),
            ],
            "j,s,l",
            vec!["s"],
        ),
    ] {
        for (key, modifiers) in keys {
            p.driver.key_press(p.window, key, modifiers).unwrap();
        }
        expect_keys(&mut p, heard);
        p.settle(Duration::from_millis(500));
        expect_keys(&mut p, "");
        assert_eq!(std::mem::take(&mut *called.borrow_mut()), apps);
    }
}

/// The page hears `keys` of what is pressed from now on.
fn hear_keys(p: &mut Page) {
    p.js(
        "(() => { window.keys = []; document.addEventListener('keydown',
            e => keys.push(e.key)); return 'ok'; })()",
    );
}

/// F6 goes where Tab would go from the page, and with Shift back; a command of
/// the app's has it first.
fn web_f6_leaves_the_page() {
    use aluminium_core::Shortcut;
    let (enabled, called) = (signal(false), Rc::new(std::cell::Cell::new(0)));
    let n = called.clone();
    let app = App::new().menu_bar(move || {
        let n = n.clone();
        let item = MenuItem::new("Item", move || n.set(n.get() + 1));
        let item = item.shortcut(Shortcut::new(Key::F(6), Modifiers::NONE));
        MenuBar::new().menu(Menu::new("File").item(item.enabled(enabled.get())))
    });
    let mut p = open_with_app(None, ButtonRole::Normal, app, true);
    *p.action.borrow_mut() = Some(Box::new(move || enabled.set(true)));
    let run = only(&p.driver, WidgetKind::Button);
    let ours = only(&p.driver, WidgetKind::TextInput);
    let has = |p: &Page| [run, ours].map(|id| p.driver.snapshot(id).unwrap().focused);
    hear_keys(&mut p);
    // Tab stops at buttons only if the system is set so.
    let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
    let buttons = app.isFullKeyboardAccessEnabled();
    for (modifiers, to) in [
        (Modifiers::NONE, [buttons, !buttons]),
        (Modifiers::SHIFT, [false, true]),
    ] {
        p.click_until("field", |p| p.js("document.activeElement.id") == "field");
        p.settle(Duration::from_millis(200));
        assert_eq!(has(&p), [false, false]);
        p.driver.key_press(p.window, Key::F(6), modifiers).unwrap();
        p.settle(Duration::from_millis(300));
        let responder = p.driver.window(p.window).unwrap().firstResponder();
        let what = responder.map(|r| r.class().name().to_owned());
        assert_eq!(has(&p), to, "{modifiers:?}, {what:?}, buttons: {buttons}");
        expect_keys(&mut p, "");
    }
    p.driver.perform(run, NativeAction::Click);
    p.click_until("field", |p| p.js("document.activeElement.id") == "field");
    p.driver
        .key_press(p.window, Key::F(6), Modifiers::NONE)
        .unwrap();
    p.settle(Duration::from_millis(300));
    assert_eq!(called.get(), 1);
    send(&mut p, 'x', Modifiers::NONE);
    expect_keys(&mut p, "x");
}

/// From a page in a dialog F6 goes to what is in the dialog, both ways.
fn web_f6_stays_in_the_dialog() {
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    let dir = pages();
    let url = signal(file_url(&dir, "a.html"));
    let seen = Rc::new(Seen::default());
    let s = seen.clone();
    let window = Window::new("Web", move || {
        let s = s.clone();
        let _ = show_modal_overlay(OverlayPlacement::Center, move || {
            let s = s.clone();
            let page = WebView::new(move || url.get())
                .on_navigated(move |u| s.navigated.borrow_mut().push(u))
                .width(300.0)
                .height(200.0);
            let inside = TextInput::new().text(|| "inside".into());
            Column::new().child(inside).child(page).into()
        });
        let behind = || TextInput::new().text(|| "behind".into());
        Column::new().child(behind()).child(behind()).into()
    });
    let driver = driver(App::new().window(window.size(480.0, 360.0)));
    let id = only(&driver, WidgetKind::WebView);
    let mut p = Page {
        driver,
        action: Rc::default(),
        seen,
        url,
        handle: WebViewHandle::new(),
        id,
        window: WindowId(1),
        dir,
    };
    p.wait_loaded("a.html");
    hear_keys(&mut p);
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
        p.click_until("field", |p| p.js("document.activeElement.id") == "field");
        p.settle(Duration::from_millis(200));
        p.driver.key_press(p.window, Key::F(6), modifiers).unwrap();
        p.settle(Duration::from_millis(300));
        let all = p.driver.widget_ids().into_iter();
        let focused = all.filter_map(|id| p.driver.snapshot(id).filter(|s| s.focused));
        let focused: Vec<_> = focused.map(|s| s.text.unwrap_or_default()).collect();
        assert_eq!(focused, ["inside"], "{modifiers:?}");
        expect_keys(&mut p, "");
    }
}

/// With nothing beside it the page has the key, and the keyboard still.
fn web_f6_of_a_page_alone() {
    let mut p = open_default();
    p.click_until("field", |p| p.js("document.activeElement.id") == "field");
    hear_keys(&mut p);
    p.driver
        .key_press(p.window, Key::F(6), Modifiers::NONE)
        .unwrap();
    expect_keys(&mut p, "F6");
    send(&mut p, 'x', Modifiers::NONE);
    expect_keys(&mut p, "x");
    assert!(p.js("field.value").ends_with('x'));
}

fn web_shortcuts_native_history() {
    // Naming the app installs a shell Edit menu with explicit shortcuts.
    let mut p = shortcut_page(App::new().name("Editor"));
    send(&mut p, 'w', Modifiers::NONE);
    expect_keys(&mut p, "insertText");
    send(&mut p, 'z', Modifiers::PRIMARY);
    expect_keys(&mut p, "z,historyUndo");
    assert_eq!(p.js("field.value"), "");
    send(&mut p, 'z', Modifiers::PRIMARY | Modifiers::SHIFT);
    expect_keys(&mut p, "Z,historyRedo");
    assert_eq!(p.js("field.value"), "w");
    // AppKit may have changed the title to "Undo Typing".
    let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
    let edit = app
        .mainMenu()
        .unwrap()
        .itemWithTitle(&NSString::from_str("Edit"))
        .unwrap()
        .submenu()
        .unwrap();
    edit.update();
    let undo = edit
        .itemArray()
        .iter()
        .find(|i| i.action() == Some(objc2::sel!(undo:)))
        .unwrap();
    assert!(undo.isEnabled());
    edit.performActionForItemAtIndex(edit.indexOfItem(&undo));
    expect_keys(&mut p, "z,historyUndo");
    assert_eq!(p.js("field.value"), "");

    let id = only(&p.driver, WidgetKind::TextInput);
    p.driver.perform(id, NativeAction::Focus);
    let input = p
        .driver
        .input_view(id)
        .unwrap()
        .downcast::<NSTextField>()
        .unwrap();
    send(&mut p, 'x', Modifiers::NONE);
    p.settle(Duration::from_millis(100));
    assert_eq!(input.stringValue().to_string(), "x");
    send(&mut p, 'z', Modifiers::PRIMARY);
    p.settle(Duration::from_millis(100));
    assert_eq!(input.stringValue().to_string(), "");
    expect_keys(&mut p, "");
}

fn web_shortcuts_composition() {
    let mut p = shortcut_page(App::new().name("Editor"));
    let responder = p.driver.window(p.window).unwrap().firstResponder().unwrap();
    let current = NSRange::new(isize::MAX as usize, 0);
    p.js("window.veto = true");
    // SAFETY: send NSTextInputClient's composition and commit to the
    // first responder just as an input method does.
    unsafe {
        let _: () = msg_send![&*responder, setMarkedText: &*NSString::from_str("ni"),
            selectedRange: NSRange::new(2,0), replacementRange: current];
    }
    expect_keys(&mut p, "insertCompositionText");
    send(&mut p, 'z', Modifiers::PRIMARY);
    expect_keys(&mut p, "marked:z");
    assert_eq!(p.js("field.value"), "ni");
    // SAFETY: as above.
    unsafe {
        let _: () = msg_send![&*responder, insertText: &*NSString::from_str("你"), replacementRange: current];
    }
    let start = std::time::Instant::now();
    while p.js("field.value") != "你" && start.elapsed() < WAIT {
        p.settle(Duration::from_millis(30));
    }
    assert_eq!(p.js("field.value"), "你");
}

fn archive_page() -> (Page, Rc<std::cell::Cell<i32>>) {
    let calls = Rc::new(std::cell::Cell::new(0));
    let count = calls.clone();
    let p = shortcut_page(App::new().menu_bar(move || {
        let count = count.clone();
        MenuBar::new().menu(
            Menu::new("View").item(
                MenuItem::new("Archive", move || count.set(count.get() + 1))
                    .shortcut(aluminium_core::Shortcut::primary('a')),
            ),
        )
    }));
    (p, calls)
}

fn move_to_input(p: &mut Page) -> Retained<objc2_app_kit::NSTextView> {
    let id = only(&p.driver, WidgetKind::TextInput);
    p.driver.perform(id, NativeAction::Focus);
    let field = p
        .driver
        .input_view(id)
        .unwrap()
        .downcast::<NSTextField>()
        .unwrap();
    let editor = field
        .currentEditor()
        .unwrap()
        .downcast::<objc2_app_kit::NSTextView>()
        .unwrap();
    editor.setString(&NSString::from_str("untouched"));
    editor.setSelectedRange(NSRange::new(2, 0));
    editor
}

fn command_after_focus_moves() {
    let (mut p, calls) = archive_page();
    send(&mut p, 'a', Modifiers::PRIMARY);
    let editor = move_to_input(&mut p);
    expect_keys(&mut p, "a");
    assert_eq!(calls.get(), 1);
    assert_eq!(editor.selectedRange(), NSRange::new(2, 0));
    assert_eq!(editor.string().to_string(), "untouched");
}

fn edit_after_focus_moves() {
    let mut p = shortcut_page(App::new().name("Editor"));
    send(&mut p, 'a', Modifiers::PRIMARY);
    let editor = move_to_input(&mut p);
    expect_keys(&mut p, "a");
    assert_eq!(editor.selectedRange(), NSRange::new(2, 0));
}

fn roles_after_focus_moves() {
    let mut clicks = Vec::new();
    for (role, key) in [
        (ButtonRole::Default, Key::Enter),
        (ButtonRole::Cancel, Key::Escape),
    ] {
        let mut p = open_with_app(None, role, App::new(), true);
        let count = Rc::new(std::cell::Cell::new(0));
        let n = count.clone();
        *p.action.borrow_mut() = Some(Box::new(move || n.set(n.get() + 1)));
        p.click_until("field", |p| p.js("document.activeElement.id") == "field");
        p.js("(() => {field.blur();window.pressed='';document.onkeydown=e=>window.pressed=e.key;return 'ok'})()");
        press(&mut p, key);
        let editor = move_to_input(&mut p);
        p.driver.pump_until(WAIT, |_| count.get() > 0);
        p.settle(Duration::from_millis(120));
        assert!(!p.js("pressed").is_empty(), "{key:?}");
        clicks.push(count.get());
        assert_eq!(editor.string().to_string(), "untouched");
    }
    assert_eq!(clicks, [1, 1], "Default and Cancel");
}

// Aluminium buttons do not handle performKeyEquivalent: themselves. Only
// the second pass through the window's key routing can invoke this one.
fn button_on_web_resend() {
    let mut p = shortcut_page(App::new());
    let count = Rc::new(std::cell::Cell::new(0));
    let n = count.clone();
    *p.action.borrow_mut() = Some(Box::new(move || n.set(n.get() + 1)));
    send(&mut p, 'x', Modifiers::PRIMARY);
    expect_keys(&mut p, "x");
    assert_eq!(count.get(), 1);
}

fn resend_in_another_window() {
    let (mut p, calls) = archive_page();
    p.run(|| {
        open_window(Window::new("Other", || Text::new("Other").into()));
    });
    let other = p.driver.window(WindowId(2)).unwrap();
    super::common::make_key(&mut p.driver, p.window);
    p.click_until("field", |p| p.js("document.activeElement.id") == "field");
    send(&mut p, 'a', Modifiers::PRIMARY);
    other.makeKeyAndOrderFront(None);
    expect_keys(&mut p, "a");
    assert!(other.isKeyWindow());
    assert_eq!(calls.get(), 0);
}

fn message_on_key(p: &mut Page) {
    p.click_until("field", |p| p.js("document.activeElement.id") == "field");
    assert_eq!(p.js("(() => {field.blur();document.onkeydown=e=>window.aluminium.postMessage(e.key);return document.activeElement.tagName})()"), "BODY");
}

fn resend_opened_dialog() {
    use aluminium_core::components::shell::{AlertAction, Dialog};
    let mut results = Vec::new();
    for key in [Key::Enter, Key::Escape] {
        let mut p = open(None);
        message_on_key(&mut p);
        let dialog = Rc::new(RefCell::new(None));
        let opened = dialog.clone();
        *p.seen.on_message.borrow_mut() = Some(Box::new(move || {
            *opened.borrow_mut() = Some(
                Dialog::new("Confirm", || Text::new("Delete this?"))
                    .action(AlertAction::default("Delete"))
                    .action(AlertAction::cancel())
                    .show(),
            );
        }));
        press(&mut p, key);
        assert!(p.driver.pump_until(WAIT, |_| dialog.borrow().is_some()));
        p.settle(Duration::from_millis(500));
        let handle = dialog.borrow_mut().take().unwrap();
        results.push(handle.is_open());
        handle.close();
    }
    assert_eq!(
        results,
        [true, true],
        "neither Return nor Escape answers the dialog it opened"
    );
}

/// A dialog that is gone again by the time WebKit sends the key back has taken
/// it all the same.
fn resend_flashed_dialog() {
    use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
    let (mut p, pressed) = open_with_default_button();
    message_on_key(&mut p);
    let (flashes, dialog) = (
        Rc::new(std::cell::Cell::new(0)),
        Rc::new(RefCell::new(None)),
    );
    let (gone, opened) = (flashes.clone(), dialog.clone());
    *p.seen.on_message.borrow_mut() = Some(Box::new(move || {
        if gone.get() > 0 {
            return;
        }
        let (gone, slot) = (gone.clone(), opened.clone());
        let shown = show_modal_overlay(OverlayPlacement::Center, move || {
            let (gone, slot) = (gone.clone(), slot.clone());
            let on_focus = move |has: bool| {
                let shown: Option<OverlayHandle> = slot.borrow_mut().take_if(|_| has);
                if let Some(shown) = shown {
                    shown.close();
                    gone.set(gone.get() + 1);
                }
            };
            TextInput::new().autofocus().on_focus(on_focus).into()
        });
        *opened.borrow_mut() = Some(shown);
    }));
    press(&mut p, Key::Enter);
    assert!(p.driver.pump_until(WAIT, |_| flashes.get() == 1));
    p.settle(Duration::from_millis(500));
    assert_eq!(pressed.get(), 0, "the key the page's dialog took");
    p.click_until("field", |p| p.js("document.activeElement.id") == "field");
    p.js("field.blur()");
    press(&mut p, Key::Enter);
    let count = pressed.clone();
    p.driver.pump_until(WAIT, |_| count.get() > 0);
    assert_eq!(pressed.get(), 1, "the next one");
}

fn resend_closed_dialog() {
    use aluminium_core::components::shell::{AlertAction, Dialog, DialogHandle};
    let (mut p, pressed) = open_with_default_button();
    let url = file_url(&p.dir, "b.html");
    let dialog: Rc<RefCell<Option<DialogHandle>>> = Rc::default();
    let opened = dialog.clone();
    let seen = p.seen.clone();
    p.run(move || {
        let d = opened.clone();
        let seen = seen.clone();
        let url = url.clone();
        *opened.borrow_mut() = Some(
            Dialog::new("Page", move || {
                let d = d.clone();
                let seen = seen.clone();
                WebView::new(url.clone())
                    .height(140.0)
                    .on_navigated(move |url| seen.navigated.borrow_mut().push(url))
                    .on_message(move |_| d.borrow_mut().take().unwrap().close())
            })
            .action(AlertAction::cancel())
            .show(),
        );
    });
    let n = pressed.clone();
    *p.action.borrow_mut() = Some(Box::new(move || n.set(n.get() + 1)));
    p.id = p
        .driver
        .widget_ids()
        .into_iter()
        .find(|&id| {
            id != p.id
                && p.driver
                    .snapshot(id)
                    .is_some_and(|s| s.kind == WidgetKind::WebView)
        })
        .unwrap();
    p.wait_loaded("b.html");
    message_on_key(&mut p);
    press(&mut p, Key::Enter);
    assert!(p.driver.pump_until(WAIT, |_| dialog.borrow().is_none()));
    p.settle(Duration::from_millis(500));
    assert_eq!(
        pressed.get(),
        0,
        "Return reached the button beneath the closed dialog"
    );
}
