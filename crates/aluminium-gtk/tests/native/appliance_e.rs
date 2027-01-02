//! WS-6 Phase E: the Appliance kinds on GTK. Web views on WebKitGTK 6
//! (local file pages and a loopback HTTP server, no network), log views,
//! status items driven over D-Bus as a tray host drives them, popovers,
//! quit requests, the clipboard and opened URLs. Input is real: XTEST
//! pointer and keys into the window, and D-Bus calls from a connection of
//! the test's own to the status item's name.
//!
//! WebKit runs its web processes in a bubblewrap sandbox, which cannot
//! create namespaces inside a container: there, run the suite with
//! `WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1` in the container's
//! environment. Neither the tests nor the backend ever set it.

use crate::harness::Case;
use crate::tray::{name_has_owner, Watcher};
use aluminium_core::inspect::{BackendTestDriver, NativeAction, PointerPress};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Event, Icon, Key, Modifiers, Mutation, PointerButton, Prop, StatusItemId, WidgetId, WidgetKind,
};
use aluminium_core::view::{Edge, LogHandle, LogView, Popover, StatusItem, WebView, WebViewHandle};
use aluminium_core::{ActivationPolicy, FocusHandle, Menu, MenuItem, WindowId};
use aluminium_gtk::{GtkBackend, GtkTestDriver};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const CASES: &[Case] = &[
    // Web views.
    (
        "web_without_the_webkit_feature_the_core_shows_its_fallback",
        web_without_the_webkit_feature_the_core_shows_its_fallback,
    ),
    (
        "web_a_web_view_loads_its_url_and_reports_the_navigation_and_title",
        web_a_web_view_loads_its_url_and_reports_the_navigation_and_title,
    ),
    (
        "web_a_new_url_loads_in_place_without_asking",
        web_a_new_url_loads_in_place_without_asking,
    ),
    (
        "web_a_clicked_link_is_asked_about_and_a_refusal_keeps_the_page",
        web_a_clicked_link_is_asked_about_and_a_refusal_keeps_the_page,
    ),
    (
        "web_an_allowed_link_navigates",
        web_an_allowed_link_navigates,
    ),
    (
        "web_new_windows_are_denied_by_default_and_an_allowed_one_loads_in_place",
        web_new_windows_are_denied_by_default_and_an_allowed_one_loads_in_place,
    ),
    (
        "web_a_page_reports_unicode_titles_and_messages",
        web_a_page_reports_unicode_titles_and_messages,
    ),
    (
        "web_a_script_title_change_is_reported",
        web_a_script_title_change_is_reported,
    ),
    #[cfg(feature = "webkit")]
    (
        "web_main_resource_precedes_the_redirect_commit",
        web_main_resource_precedes_the_redirect_commit,
    ),
    (
        "web_a_refused_declaration_keeps_messages_from_the_previous_page",
        web_a_refused_declaration_keeps_messages_from_the_previous_page,
    ),
    (
        "web_a_204_keeps_messages_from_the_previous_page",
        web_a_204_keeps_messages_from_the_previous_page,
    ),
    (
        "web_a_split_page_can_send_before_its_image_loads",
        web_a_split_page_can_send_before_its_image_loads,
    ),
    (
        "web_a_split_response_exchanges_messages",
        web_a_split_response_exchanges_messages,
    ),
    (
        "web_a_new_url_drops_what_waited_for_the_last",
        web_a_new_url_drops_what_waited_for_the_last,
    ),
    (
        "web_a_new_url_drops_what_waited_for_a_restart",
        web_a_new_url_drops_what_waited_for_a_restart,
    ),
    (
        "web_messages_wait_across_sign_in",
        web_messages_wait_across_sign_in,
    ),
    (
        "web_the_page_can_save_until_commit",
        web_the_page_can_save_until_commit,
    ),
    (
        "web_a_failed_page_navigation_remains_a_page_on_reload",
        web_a_failed_page_navigation_remains_a_page_on_reload,
    ),
    (
        "web_a_failed_declaration_can_be_reloaded",
        web_a_failed_declaration_can_be_reloaded,
    ),
    (
        "web_messages_stay_with_the_declared_document",
        web_messages_stay_with_the_declared_document,
    ),
    (
        "web_messages_travel_both_ways_in_order",
        web_messages_travel_both_ways_in_order,
    ),
    (
        "web_a_message_sent_with_a_new_url_waits_for_the_new_page",
        web_a_message_sent_with_a_new_url_waits_for_the_new_page,
    ),
    (
        "web_a_message_for_the_next_page_never_reaches_the_page_being_left",
        web_a_message_for_the_next_page_never_reaches_the_page_being_left,
    ),
    (
        "web_messages_waiting_for_a_failed_load_are_dropped",
        web_messages_waiting_for_a_failed_load_are_dropped,
    ),
    (
        "web_two_quick_url_changes_load_the_second_without_asking",
        web_two_quick_url_changes_load_the_second_without_asking,
    ),
    (
        "web_a_fragment_of_the_committed_page_after_a_pending_load_keeps_messages_flowing",
        web_a_fragment_of_the_committed_page_after_a_pending_load_keeps_messages_flowing,
    ),
    (
        "web_a_url_whose_host_webkit_lowercases_loads_without_asking",
        web_a_url_whose_host_webkit_lowercases_loads_without_asking,
    ),
    (
        "web_the_apps_url_is_recognized_in_every_form_webkit_normalizes",
        web_the_apps_url_is_recognized_in_every_form_webkit_normalizes,
    ),
    (
        "web_typing_behind_a_modal_dialog_does_not_reach_the_page",
        web_typing_behind_a_modal_dialog_does_not_reach_the_page,
    ),
    (
        "web_typing_reaches_a_field_in_the_page_and_the_view_keeps_focus",
        web_typing_reaches_a_field_in_the_page_and_the_view_keeps_focus,
    ),
    (
        "web_return_in_a_textarea_is_a_newline_not_the_default_button",
        web_return_in_a_textarea_is_a_newline_not_the_default_button,
    ),
    (
        "web_a_web_view_is_a_web_area_to_accessibility",
        web_a_web_view_is_a_web_area_to_accessibility,
    ),
    // Log views.
    (
        "log_appended_text_is_inserted_at_the_end_in_a_monospaced_read_only_view",
        log_appended_text_is_inserted_at_the_end_in_a_monospaced_read_only_view,
    ),
    (
        "log_the_line_cap_drops_the_oldest_lines",
        log_the_line_cap_drops_the_oldest_lines,
    ),
    (
        "log_a_bare_carriage_return_does_not_end_a_line_for_the_cap",
        log_a_bare_carriage_return_does_not_end_a_line_for_the_cap,
    ),
    (
        "log_a_partial_line_is_completed_by_the_next_append",
        log_a_partial_line_is_completed_by_the_next_append,
    ),
    (
        "log_following_stops_when_the_user_scrolls_up_and_resumes_at_the_bottom",
        log_following_stops_when_the_user_scrolls_up_and_resumes_at_the_bottom,
    ),
    (
        "log_without_follow_tail_the_view_stays_at_the_top",
        log_without_follow_tail_the_view_stays_at_the_top,
    ),
    (
        "log_trimming_keeps_the_line_the_user_is_reading_in_view",
        log_trimming_keeps_the_line_the_user_is_reading_in_view,
    ),
    (
        "log_trimming_the_line_being_read_shows_the_first_one_left_whole",
        log_trimming_the_line_being_read_shows_the_first_one_left_whole,
    ),
    (
        "log_ten_thousand_lines_cost_only_what_is_appended",
        log_ten_thousand_lines_cost_only_what_is_appended,
    ),
    (
        "log_a_log_opened_on_text_it_holds_starts_at_the_end_and_follows",
        log_a_log_opened_on_text_it_holds_starts_at_the_end_and_follows,
    ),
    (
        "log_a_clicked_log_keeps_focus_and_return_still_reaches_the_default_button",
        log_a_clicked_log_keeps_focus_and_return_still_reaches_the_default_button,
    ),
    (
        "log_a_log_view_is_a_log_to_accessibility",
        log_a_log_view_is_a_log_to_accessibility,
    ),
    (
        "log_without_wrap_a_long_line_is_wider_than_the_view_and_scrolls_sideways",
        log_without_wrap_a_long_line_is_wider_than_the_view_and_scrolls_sideways,
    ),
    (
        "log_by_default_a_long_line_wraps_at_the_views_width",
        log_by_default_a_long_line_wraps_at_the_views_width,
    ),
    (
        "log_a_backlog_lets_redraw_priority_work_run_before_it_ends",
        log_a_backlog_lets_redraw_priority_work_run_before_it_ends,
    ),
    (
        "wake_every_post_runs_behind_a_redraw_that_never_ends",
        wake_every_post_runs_behind_a_redraw_that_never_ends,
    ),
    (
        "log_a_steady_producer_lets_the_window_draw",
        log_a_steady_producer_lets_the_window_draw,
    ),
    (
        "log_following_and_trimming_keep_the_horizontal_offset_the_user_chose",
        log_following_and_trimming_keep_the_horizontal_offset_the_user_chose,
    ),
    (
        "log_a_log_mounted_in_an_open_window_follows_its_held_text",
        log_a_log_mounted_in_an_open_window_follows_its_held_text,
    ),
    // Status items.
    (
        "status_the_tray_cases_never_touch_the_desktops_bus",
        status_the_tray_cases_never_touch_the_desktops_bus,
    ),
    (
        "status_without_a_host_status_items_are_off_and_nothing_is_exported",
        status_without_a_host_status_items_are_off_and_nothing_is_exported,
    ),
    (
        "status_an_item_registers_with_the_watcher_and_shows_its_title_tooltip_and_icon",
        status_an_item_registers_with_the_watcher_and_shows_its_title_tooltip_and_icon,
    ),
    (
        "status_an_item_without_a_menu_reports_each_button",
        status_an_item_without_a_menu_reports_each_button,
    ),
    (
        "status_the_menu_is_exported_and_reports_its_choice",
        status_the_menu_is_exported_and_reports_its_choice,
    ),
    (
        "status_a_click_on_an_entry_of_a_replaced_menu_runs_the_one_the_user_saw",
        status_a_click_on_an_entry_of_a_replaced_menu_runs_the_one_the_user_saw,
    ),
    (
        "status_a_rebuild_that_reads_the_same_leaves_the_open_menu_alone",
        status_a_rebuild_that_reads_the_same_leaves_the_open_menu_alone,
    ),
    (
        "status_a_click_on_its_way_runs_the_entry_as_the_user_saw_it",
        status_a_click_on_its_way_runs_the_entry_as_the_user_saw_it,
    ),
    (
        "status_about_to_show_changes_nothing_in_an_open_menu",
        status_about_to_show_changes_nothing_in_an_open_menu,
    ),
    (
        "status_a_late_click_leaves_a_newer_opening_alone",
        status_a_late_click_leaves_a_newer_opening_alone,
    ),
    (
        "status_a_late_click_survives_any_number_of_changes",
        status_a_late_click_survives_any_number_of_changes,
    ),
    (
        "status_an_open_menu_keeps_its_items_states",
        status_an_open_menu_keeps_its_items_states,
    ),
    (
        "status_a_new_menu_waits_while_the_host_shows_the_old_one",
        status_a_new_menu_waits_while_the_host_shows_the_old_one,
    ),
    (
        "status_a_host_that_never_says_closed_still_gets_the_new_menu",
        status_a_host_that_never_says_closed_still_gets_the_new_menu,
    ),
    (
        "status_gnomes_host_keeps_the_menu_it_shows",
        status_gnomes_host_keeps_the_menu_it_shows,
    ),
    (
        "status_a_host_that_asks_before_it_opens_keeps_the_menu_it_shows",
        status_a_host_that_asks_before_it_opens_keeps_the_menu_it_shows,
    ),
    (
        "status_a_menu_held_open_through_many_rebuilds_runs_the_item_seen",
        status_a_menu_held_open_through_many_rebuilds_runs_the_item_seen,
    ),
    (
        "alert_escape_without_a_cancel_button_reports_no_button",
        alert_escape_without_a_cancel_button_reports_no_button,
    ),
    (
        "status_the_menu_works_while_an_alert_with_no_window_is_up",
        status_the_menu_works_while_an_alert_with_no_window_is_up,
    ),
    (
        "window_focus_presents_the_window",
        window_focus_presents_the_window,
    ),
    (
        "status_a_disabled_menu_item_cannot_be_chosen_until_enabled",
        status_a_disabled_menu_item_cannot_be_chosen_until_enabled,
    ),
    (
        "status_a_rebuilt_item_keeps_its_name_and_a_removed_one_leaves_the_bus",
        status_a_rebuilt_item_keeps_its_name_and_a_removed_one_leaves_the_bus,
    ),
    (
        "status_a_windowless_popover_from_a_status_item_opens_its_own_window",
        status_a_windowless_popover_from_a_status_item_opens_its_own_window,
    ),
    (
        "status_a_status_item_app_stays_running_and_quits_from_its_menu",
        status_a_status_item_app_stays_running_and_quits_from_its_menu,
    ),
    // Quit requests, clipboard, URLs.
    (
        "quit_a_quit_request_honours_a_window_veto",
        quit_a_quit_request_honours_a_window_veto,
    ),
    (
        "quit_a_quit_request_quits_an_app_that_runs_without_windows",
        quit_a_quit_request_quits_an_app_that_runs_without_windows,
    ),
    (
        "quit_the_status_menu_quit_item_quits_through_the_core",
        quit_the_status_menu_quit_item_quits_through_the_core,
    ),
    (
        "services_clipboard_text_goes_to_the_drivers_slot_and_the_production_path_writes_gdk",
        services_clipboard_text_goes_to_the_drivers_slot_and_the_production_path_writes_gdk,
    ),
    (
        "services_open_url_is_recorded_not_opened",
        services_open_url_is_recorded_not_opened,
    ),
    // Popovers (the core's overlay with GTK's surface roles).
    (
        "popover_shows_on_its_preferred_edge_and_a_click_outside_dismisses_it",
        popover_shows_on_its_preferred_edge_and_a_click_outside_dismisses_it,
    ),
    (
        "popover_a_press_in_it_beside_its_controls_leaves_it_open",
        popover_a_press_in_it_beside_its_controls_leaves_it_open,
    ),
    (
        "popover_has_its_shadow_on_every_side",
        popover_has_its_shadow_on_every_side,
    ),
    (
        "popover_stays_in_the_window_at_every_edge",
        popover_stays_in_the_window_at_every_edge,
    ),
    (
        "popover_larger_than_its_window_neither_grows_it_nor_sticks",
        popover_larger_than_its_window_neither_grows_it_nor_sticks,
    ),
    (
        "popover_takes_the_focus_in_and_gives_it_back_to_its_anchor",
        popover_takes_the_focus_in_and_gives_it_back_to_its_anchor,
    ),
    (
        "popover_a_drop_down_in_it_opens_and_closes_by_itself",
        popover_a_drop_down_in_it_opens_and_closes_by_itself,
    ),
    (
        "popover_without_room_below_flips_above_its_anchor",
        popover_without_room_below_flips_above_its_anchor,
    ),
    (
        "popover_escape_from_a_text_field_dismisses_it_once_and_nothing_else",
        popover_escape_from_a_text_field_dismisses_it_once_and_nothing_else,
    ),
    (
        "popover_return_clicks_an_enabled_default_role_surface_before_the_default_button",
        popover_return_clicks_an_enabled_default_role_surface_before_the_default_button,
    ),
    (
        "popover_a_focused_surface_disabled_while_focused_does_not_take_return",
        popover_a_focused_surface_disabled_while_focused_does_not_take_return,
    ),
    (
        "popover_an_open_popover_follows_its_anchor_when_the_window_resizes",
        popover_an_open_popover_follows_its_anchor_when_the_window_resizes,
    ),
];

const W: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(300);
/// How long a page may take to load or a script to run.
const WEB: Duration = Duration::from_secs(15);

// ---- helpers ------------------------------------------------------------

/// Run `f` on the UI thread (this one) as an app callback would, then
/// flush what it changed to the widgets.
fn ui_now(driver: &mut GtkTestDriver, f: impl FnOnce()) {
    f();
    driver.flush();
}

fn boot(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    driver
}

fn pump_until(
    driver: &mut GtkTestDriver,
    max: Duration,
    mut done: impl FnMut(&GtkTestDriver) -> bool,
) -> bool {
    let start = Instant::now();
    loop {
        if done(driver) {
            return true;
        }
        if start.elapsed() > max {
            return false;
        }
        driver.pump(Duration::from_millis(20));
    }
}

fn only(driver: &GtkTestDriver, kind: WidgetKind) -> WidgetId {
    let found: Vec<WidgetId> = driver
        .widgets()
        .into_iter()
        .filter(|(_, k)| *k == kind)
        .map(|(id, _)| id)
        .collect();
    assert_eq!(found.len(), 1, "one {kind:?}: {found:?}");
    found[0]
}

fn find_text(driver: &GtkTestDriver, text: &str) -> Option<WidgetId> {
    driver
        .widgets()
        .into_iter()
        .map(|(id, _)| id)
        .find(|&id| driver.snapshot(id).and_then(|s| s.text).as_deref() == Some(text))
}

fn text_of(driver: &GtkTestDriver, id: WidgetId) -> String {
    driver.snapshot(id).and_then(|s| s.text).unwrap_or_default()
}

fn click(driver: &mut GtkTestDriver, id: WidgetId) {
    driver.perform(id, NativeAction::Click);
    driver.pump(SETTLE);
}

fn click_at(driver: &mut GtkTestDriver, x: f32, y: f32) {
    let press = PointerPress::new(PointerButton::Primary);
    driver.pointer_down(W, x, y, press).expect("pointer down");
    driver.pointer_up(W, x, y, press).expect("pointer up");
    driver.pump(SETTLE);
}

fn key(driver: &mut GtkTestDriver, key: Key) {
    driver.key_press(W, key, Modifiers::NONE);
    driver.pump(SETTLE);
}

fn web_supported(driver: &GtkTestDriver) -> bool {
    let on = driver.capabilities().web_view;
    assert_eq!(
        on,
        cfg!(feature = "webkit"),
        "web_view follows the `webkit` feature"
    );
    on
}

// ---- web view pages -----------------------------------------------------

/// Where [`pages`] are: `main` removes it when the tests have run.
pub(super) fn pages_dir() -> PathBuf {
    std::env::temp_dir().join(format!("alu-gtk-web-{}", std::process::id()))
}

/// A directory of local pages for this process.
fn pages() -> PathBuf {
    let dir = pages_dir();
    if !dir.exists() {
        std::fs::create_dir_all(&dir).expect("page dir");
        for name in ["a", "b", "c"] {
            std::fs::write(dir.join(format!("{name}.html")), page(name)).expect("page");
        }
    }
    dir
}

/// A page titled `Page <name>` that records the messages it gets, with a
/// link to b, a `target=_blank` link to c, a textarea and a field.
fn page(name: &str) -> String {
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><title>Page {name}</title>
<style>body {{ margin: 0; font: 16px sans-serif; }} a, textarea, input {{ display: block; margin: 8px; }}</style>
</head><body>
<a id="link" href="b.html">to b</a>
<a id="blank" href="c.html" target="_blank">to c in a new window</a>
<textarea id="area" rows="3"></textarea>
<input id="field">
<script>
window.got = [];
window.aluminium.onmessage = function (m) {{ window.got.push(m); }};
</script>
</body></html>"#
    )
}

fn url(name: &str) -> String {
    format!("file://{}/{name}.html", pages().display())
}

/// What a web test app exposes.
struct Web {
    driver: GtkTestDriver,
    web: WidgetId,
    url: Signal<String>,
    handle: WebViewHandle,
    asked: Rc<RefCell<Vec<(String, bool)>>>,
    navigated: Rc<RefCell<Vec<String>>>,
    titles: Rc<RefCell<Vec<String>>>,
    messages: Rc<RefCell<Vec<String>>>,
    default_clicks: Rc<Cell<u32>>,
}

/// `policy`: the app's answer for page navigations (`None`: no policy,
/// so links navigate and new windows are denied).
fn open_web(
    start: &str,
    policy: Option<fn(&aluminium_core::protocol::NavigationRequest) -> bool>,
) -> Option<Web> {
    let url = Rc::new(RefCell::new(None::<Signal<String>>));
    let handle = WebViewHandle::new();
    let asked: Rc<RefCell<Vec<(String, bool)>>> = Rc::default();
    let navigated: Rc<RefCell<Vec<String>>> = Rc::default();
    let titles: Rc<RefCell<Vec<String>>> = Rc::default();
    let messages: Rc<RefCell<Vec<String>>> = Rc::default();
    let default_clicks = Rc::new(Cell::new(0));
    let (u, h, a, n, t, m, d) = (
        url.clone(),
        handle.clone(),
        asked.clone(),
        navigated.clone(),
        titles.clone(),
        messages.clone(),
        default_clicks.clone(),
    );
    let start = start.to_owned();
    let app = App::new().window(
        Window::new("Web", move || {
            let sig = signal(start.clone());
            *u.borrow_mut() = Some(sig);
            let (a, n, t, m, d) = (a.clone(), n.clone(), t.clone(), m.clone(), d.clone());
            let mut view = WebView::new(sig)
                .on_navigated(move |url| n.borrow_mut().push(url))
                .on_title_changed(move |title| t.borrow_mut().push(title))
                .on_message(move |message| {
                    // A page can ask for a modal dialog over the window.
                    if message == "dialog" {
                        aluminium_core::view::show_modal_overlay(
                            aluminium_core::view::OverlayPlacement::Center,
                            || Text::new("Confirm").into(),
                        );
                    }
                    m.borrow_mut().push(message)
                })
                .handle(&h);
            if let Some(policy) = policy {
                view = view.on_navigation(move |request| {
                    let allow = policy(request);
                    a.borrow_mut()
                        .push((request.url.clone(), request.new_window));
                    allow
                });
            }
            Column::new()
                .child(view.height(300.0))
                .child(
                    Button::new("Run")
                        .role(ButtonRole::Default)
                        .on_click(move || d.set(d.get() + 1)),
                )
                .into()
        })
        .size(520.0, 400.0),
    );
    let driver = boot(app);
    if !web_supported(&driver) {
        return None;
    }
    let web = only(&driver, WidgetKind::WebView);
    let url = url.borrow().expect("the url signal");
    let mut w = Web {
        driver,
        web,
        url,
        handle,
        asked,
        navigated,
        titles,
        messages,
        default_clicks,
    };
    w.wait_title("Page a");
    Some(w)
}

impl Web {
    fn js(&mut self, script: &str) -> String {
        self.driver
            .evaluate_js(self.web, script, WEB)
            .unwrap_or_else(|e| panic!("{script}: {e}"))
    }

    fn page_title(&mut self) -> String {
        self.js("document.title")
    }

    fn wait_title(&mut self, title: &str) {
        let start = Instant::now();
        loop {
            let busy = self.driver.web_view_url(self.web).is_none();
            if !busy && self.page_title() == title && self.js("document.readyState") == "complete" {
                break;
            }
            if start.elapsed() >= WEB {
                let shown = self.page_title();
                panic!(
                    "{title:?} did not load (shows {:?}, titled {shown:?})",
                    self.driver.web_view_url(self.web)
                );
            }
            self.driver.pump(Duration::from_millis(50));
        }
        self.driver.pump(Duration::from_millis(100));
    }

    fn got(&mut self) -> Vec<String> {
        let json = self.js("JSON.stringify(window.got)");
        parse_strings(&json)
    }

    /// Click element `id` of the page with the real pointer.
    fn click_element(&mut self, id: &str) {
        let rect = self.js(&format!(
            "(function () {{ var r = document.getElementById('{id}').getBoundingClientRect(); \
             return (r.left + r.width / 2) + ',' + (r.top + r.height / 2); }})()"
        ));
        let (x, y) = rect.split_once(',').expect("a point");
        let frame = self.driver.frame(self.web).expect("a frame");
        let x = frame.x + x.parse::<f32>().expect("x");
        let y = frame.y + y.parse::<f32>().expect("y");
        click_at(&mut self.driver, x, y);
    }

    fn set_url(&mut self, url: &str) {
        let sig = self.url;
        let url = url.to_owned();
        ui_now(&mut self.driver, move || sig.set(url));
        self.driver.pump(Duration::from_millis(50));
    }

    fn post(&mut self, message: &str) {
        let handle = self.handle.clone();
        let message = message.to_owned();
        ui_now(&mut self.driver, move || {
            handle.post_message(message);
        });
    }
}

/// The strings of a JSON array of strings (enough for the test pages).
fn parse_strings(json: &str) -> Vec<String> {
    let inner = json.trim().trim_start_matches('[').trim_end_matches(']');
    if inner.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut s = String::new();
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => match chars.next() {
                    Some('n') => s.push('\n'),
                    Some('t') => s.push('\t'),
                    Some('u') => {
                        let hex: String = chars.by_ref().take(4).collect();
                        s.push(
                            char::from_u32(u32::from_str_radix(&hex, 16).unwrap_or(0))
                                .unwrap_or('?'),
                        );
                    }
                    Some(other) => s.push(other),
                    None => {}
                },
                c => s.push(c),
            }
        }
        out.push(s);
    }
    out
}

// ---- web view tests -----------------------------------------------------

/// Built without `webkit` (`--no-default-features --features
/// libadwaita`), `web_view` is off and the core composes its fallback, the
/// URL as text. With the feature, a real web view and no fallback.
fn web_without_the_webkit_feature_the_core_shows_its_fallback() {
    let address = url("a");
    let shown = address.clone();
    let driver = boot(App::new().window(
        Window::new("Fallback", move || WebView::new(shown.clone()).into()).size(400.0, 300.0),
    ));
    let web_views = driver
        .widgets()
        .iter()
        .filter(|(_, k)| *k == WidgetKind::WebView)
        .count();
    if web_supported(&driver) {
        assert_eq!(web_views, 1);
        assert!(find_text(&driver, &address).is_none(), "no fallback text");
    } else {
        assert_eq!(web_views, 0, "no native web view");
        assert!(
            find_text(&driver, &address).is_some(),
            "the URL is shown as text"
        );
    }
}

fn web_a_web_view_loads_its_url_and_reports_the_navigation_and_title() {
    let Some(w) = open_web(&url("a"), Some(|_| false)) else {
        return;
    };
    assert_eq!(w.driver.web_view_url(w.web), Some(url("a")));
    assert_eq!(*w.navigated.borrow(), [url("a")], "the commit is reported");
    assert_eq!(*w.titles.borrow(), ["Page a"]);
    assert!(
        w.asked.borrow().is_empty(),
        "the app's own Url is not asked about"
    );
}

fn web_a_new_url_loads_in_place_without_asking() {
    let Some(mut w) = open_web(&url("a"), Some(|_| false)) else {
        return;
    };
    w.set_url(&url("b"));
    w.wait_title("Page b");
    assert!(w.asked.borrow().is_empty(), "{:?}", w.asked.borrow());
    assert_eq!(w.navigated.borrow().last(), Some(&url("b")));
}

fn web_a_clicked_link_is_asked_about_and_a_refusal_keeps_the_page() {
    let Some(mut w) = open_web(&url("a"), Some(|_| false)) else {
        return;
    };
    w.click_element("link");
    assert!(
        pump_until(&mut w.driver, WEB, |_| !w.asked.borrow().is_empty()),
        "the link was asked about"
    );
    w.driver.pump(Duration::from_millis(500));
    assert_eq!(*w.asked.borrow(), [(url("b"), false)]);
    assert_eq!(w.page_title(), "Page a", "refused: the page stays");
    let kinds: Vec<_> = w
        .driver
        .events()
        .into_iter()
        .filter_map(|e| match e {
            Event::NavigationRequested(r) => Some(r.kind),
            _ => None,
        })
        .collect();
    assert_eq!(
        kinds,
        [aluminium_core::protocol::NavigationKind::LinkActivated]
    );
}

fn web_an_allowed_link_navigates() {
    let Some(mut w) = open_web(&url("a"), Some(|_| true)) else {
        return;
    };
    w.click_element("link");
    w.wait_title("Page b");
    assert_eq!(*w.asked.borrow(), [(url("b"), false)]);
    assert_eq!(w.navigated.borrow().last(), Some(&url("b")));
}

fn web_new_windows_are_denied_by_default_and_an_allowed_one_loads_in_place() {
    // No policy: a link navigates, a new window is denied.
    let Some(mut w) = open_web(&url("a"), None) else {
        return;
    };
    let windows_before = gtk4::Window::list_toplevels().len();
    w.click_element("blank");
    w.driver.pump(Duration::from_millis(1500));
    assert_eq!(w.page_title(), "Page a", "denied");
    assert_eq!(
        gtk4::Window::list_toplevels().len(),
        windows_before,
        "no window opened"
    );
    let asked_new_window =
        w.driver.events().iter().any(
            |e| matches!(e, Event::NavigationRequested(r) if r.new_window && r.url == url("c")),
        );
    assert!(asked_new_window, "the core was asked, with new_window");
    drop(w);
    // Allowed: the page loads in the same web view.
    let Some(mut w) = open_web(&url("a"), Some(|_| true)) else {
        return;
    };
    w.click_element("blank");
    w.wait_title("Page c");
    assert_eq!(*w.asked.borrow(), [(url("c"), true)]);
    assert_eq!(gtk4::Window::list_toplevels().len(), windows_before);
}

fn web_a_script_title_change_is_reported() {
    let Some(mut w) = open_web(&url("a"), Some(|_| false)) else {
        return;
    };
    w.js("document.title = 'Changed'; ''");
    assert!(pump_until(&mut w.driver, WEB, |_| {
        w.titles.borrow().last().map(String::as_str) == Some("Changed")
    }));
    assert_eq!(*w.titles.borrow(), ["Page a", "Changed"]);
}

fn web_a_page_reports_unicode_titles_and_messages() {
    let Some(mut w) = open_web(&url("a"), Some(|_| false)) else {
        return;
    };
    w.js(r"document.title='title\ud800🌎'; aluminium.postMessage('post\udc00🌎'); ''");
    assert_eq!(w.page_title(), "title\u{fffd}🌎");
    // The engine can replace a UTF-16 unit before returning the bytes.
    // The surrounding text must pass through either way.
    assert!(pump_until(&mut w.driver, WEB, |_| {
        w.titles
            .borrow()
            .iter()
            .any(|t| t.starts_with("title") && t.ends_with('🌎'))
            && w.messages
                .borrow()
                .iter()
                .any(|m| m.starts_with("post") && m.ends_with('🌎'))
    }));
}

#[path = "../../../aluminium-web-bridge/tests/common/mod.rs"]
mod bridge_tests;

impl bridge_tests::Browser for Web {
    fn load(&mut self, address: String) {
        self.set_url(&address);
    }
    fn script(&mut self, js: &str) {
        self.js(js);
    }
    fn post(&mut self, text: &'static str) {
        Web::post(self, text);
    }
    fn reload(&mut self) {
        let handle = self.handle.clone();
        ui_now(&mut self.driver, move || {
            assert!(handle.reload());
        });
    }
    fn idle(&self) -> bool {
        self.driver.web_view_loading(self.web) == Some(false)
    }
    fn failed(&self) -> bool {
        self.driver.web_view_failures_reported(self.web) > 0
    }
    fn pump(&mut self) {
        self.driver.pump(Duration::from_millis(20));
    }
    fn loaded(&mut self, name: &str) {
        self.wait_title(name);
    }
    fn messages(&self) -> Vec<String> {
        self.messages.borrow().clone()
    }
    fn received(&self) -> Vec<String> {
        self.driver.page_messages(self.web).unwrap()
    }
}

#[cfg(feature = "webkit")]
fn web_main_resource_precedes_the_redirect_commit() {
    use webkit6::prelude::*;
    let Some(mut w) = open_web(&url("a"), Some(|_| true)) else {
        return;
    };
    let view = w
        .driver
        .web_view_widget(w.web)
        .unwrap()
        .downcast::<webkit6::WebView>()
        .unwrap();
    let events = Rc::new(RefCell::new(Vec::new()));
    let changes = events.clone();
    view.connect_load_changed(move |view, event| match event {
        webkit6::LoadEvent::Started => changes.borrow_mut().push("started".to_owned()),
        webkit6::LoadEvent::Committed => changes
            .borrow_mut()
            .push(format!("commit {}", view.uri().unwrap())),
        _ => {}
    });
    let resources = events.clone();
    view.connect_resource_load_started(move |view, resource, request| {
        if view.main_resource().as_ref() == Some(resource) {
            resources
                .borrow_mut()
                .push(format!("resource {}", request.uri().unwrap()));
        }
    });
    let site = bridge_tests::Site::new();
    let entry = site.url("entry");
    let landing = site.url("landing");
    w.set_url(&entry);
    bridge_tests::redirect(site.request(&mut w, "entry"), &landing);
    bridge_tests::respond(
        site.request(&mut w, "landing"),
        &bridge_tests::html("landing"),
    );
    w.wait_title("landing");
    assert_eq!(
        *events.borrow(),
        [
            "started".to_owned(),
            format!("resource {entry}"),
            format!("commit {landing}")
        ]
    );
}

fn web_a_refused_declaration_keeps_messages_from_the_previous_page() {
    if let Some(mut w) = open_web(&url("a"), Some(|_| true)) {
        bridge_tests::refused(&mut w);
    }
}

fn web_a_204_keeps_messages_from_the_previous_page() {
    if let Some(mut w) = open_web(&url("a"), Some(|_| true)) {
        bridge_tests::no_content(&mut w);
    }
}

fn web_a_split_page_can_send_before_its_image_loads() {
    if let Some(mut w) = open_web(&url("a"), Some(|_| true)) {
        bridge_tests::stalled_image(&mut w);
    }
}

fn web_a_split_response_exchanges_messages() {
    if let Some(mut w) = open_web(&url("a"), Some(|_| true)) {
        bridge_tests::split_response(&mut w);
    }
}

fn web_a_new_url_drops_what_waited_for_the_last() {
    if let Some(mut w) = open_web(&url("a"), Some(|_| true)) {
        bridge_tests::new_url(&mut w);
    }
}

/// The page's process ends, and the app posts while the page loads again.
fn web_a_new_url_drops_what_waited_for_a_restart() {
    use bridge_tests::{html, respond, Site};
    let Some(mut w) = open_web(&url("a"), Some(|_| true)) else {
        return;
    };
    let first = bridge_tests::show_first(&mut w);
    let web = w.web;
    assert!(w.driver.end_web_process(web));
    let held = first.request(&mut w, "first");
    w.post("for first");
    let next = Site::new();
    w.set_url(&next.url("next"));
    w.post("for next");
    respond(next.request(&mut w, "next"), &html("next"));
    w.wait_title("next");
    assert!(pump_until(&mut w.driver, WEB, |d| d
        .page_messages(web)
        .is_some_and(|m| !m.is_empty())));
    w.driver.pump(Duration::from_millis(300));
    assert_eq!(w.driver.page_messages(web).unwrap(), ["for next"]);
    drop(held);
}

fn web_messages_wait_across_sign_in() {
    if let Some(mut w) = open_web(&url("a"), Some(|_| true)) {
        bridge_tests::sign_in(&mut w);
    }
}

fn web_the_page_can_save_until_commit() {
    if let Some(mut w) = open_web(&url("a"), Some(|_| true)) {
        bridge_tests::leaving(&mut w);
    }
}

fn web_a_failed_page_navigation_remains_a_page_on_reload() {
    if let Some(mut w) = open_web(&url("a"), Some(|_| true)) {
        bridge_tests::failed_page(&mut w);
    }
}

fn web_a_failed_declaration_can_be_reloaded() {
    let Some(mut w) = open_web(&url("a"), Some(|_| true)) else {
        return;
    };
    let file = pages().join("retry.html");
    let _ = std::fs::remove_file(&file);
    w.set_url(&url("retry"));
    let web = w.web;
    assert!(pump_until(&mut w.driver, WEB, |d| d
        .web_view_failures_reported(web)
        == 1));
    w.driver.pump(Duration::from_millis(500));
    std::fs::write(&file, page("retry")).unwrap();
    bridge_tests::Browser::reload(&mut w);
    w.wait_title("Page retry");
    w.js("aluminium.postMessage('retried'), 'ok'");
    assert!(pump_until(&mut w.driver, WEB, |_| !w
        .messages
        .borrow()
        .is_empty()));
    assert_eq!(*w.messages.borrow(), ["retried"]);
}

fn web_messages_stay_with_the_declared_document() {
    let Some(mut w) = open_web(&url("a"), Some(|_| true)) else {
        return;
    };
    w.set_url("data:text/html,hello");
    let web = w.web;
    assert!(pump_until(&mut w.driver, WEB, |d| d
        .web_view_url(web)
        .as_deref()
        == Some("data:text/html,hello")));
    w.wait_title("");
    w.js("aluminium.postMessage('from data'), 'ok'");
    w.post("from app");
    assert!(pump_until(&mut w.driver, WEB, |d| d
        .page_messages(web)
        .is_some_and(|m| !m.is_empty())));
    w.js("location.href = 'about:blank', 'ok'");
    assert!(pump_until(&mut w.driver, WEB, |_| w
        .navigated
        .borrow()
        .iter()
        .any(|u| u == "about:blank")));
    w.wait_title("");
    w.js("aluminium.postMessage('from blank'), 'ok'");
    w.post("to blank");
    w.driver.pump(Duration::from_millis(300));
    assert_eq!(w.driver.page_messages(web).unwrap(), ["from app"]);
    assert_eq!(*w.messages.borrow(), ["from data"]);
}

fn web_messages_travel_both_ways_in_order() {
    let Some(mut w) = open_web(&url("a"), Some(|_| false)) else {
        return;
    };
    w.js("window.aluminium.postMessage('one'); window.aluminium.postMessage('two \"quoted\"\\nline'); ''");
    assert!(pump_until(&mut w.driver, WEB, |_| w
        .messages
        .borrow()
        .len()
        == 2));
    assert_eq!(*w.messages.borrow(), ["one", "two \"quoted\"\nline"]);
    for m in [
        "first",
        "second 'single' \"double\"\nnext",
        "third \u{2028}",
    ] {
        w.post(m);
    }
    w.driver.pump(Duration::from_millis(300));
    let sent = [
        "first",
        "second 'single' \"double\"\nnext",
        "third \u{2028}",
    ];
    assert_eq!(w.got(), sent);
    // The driver's log of what the page's bridge took (the test kit's
    // `web_messages` readback) matches what the page's script saw.
    assert_eq!(
        w.driver.page_messages(w.web),
        Some(sent.iter().map(|m| m.to_string()).collect())
    );
}

fn web_a_message_sent_with_a_new_url_waits_for_the_new_page() {
    let Some(mut w) = open_web(&url("a"), Some(|_| false)) else {
        return;
    };
    let (sig, handle, b) = (w.url, w.handle.clone(), url("b"));
    ui_now(&mut w.driver, move || {
        sig.set(b);
        handle.post_message("for b");
    });
    w.wait_title("Page b");
    w.driver.pump(Duration::from_millis(300));
    assert_eq!(w.got(), ["for b"], "delivered to the new page");
}

/// The WS-4E review's case: while page B is still loading, the app sets
/// C and posts for it; B, superseded, must not take the message. B is
/// served slowly (committed, never finished until C is under way), so B's
/// load ends while C is outstanding, every run.
fn web_a_message_for_the_next_page_never_reaches_the_page_being_left() {
    let Some(mut w) = open_web(&url("a"), Some(|_| false)) else {
        return;
    };
    let (port, release) = serve_slowly();
    let slow = format!("http://127.0.0.1:{port}/slow");
    w.set_url(&slow);
    // B is committed and still loading.
    let n = w.navigated.clone();
    assert!(
        pump_until(&mut w.driver, WEB, |_| n.borrow().last() == Some(&slow)),
        "b committed: {:?}",
        w.navigated.borrow()
    );
    let (sig, handle, c) = (w.url, w.handle.clone(), url("c"));
    ui_now(&mut w.driver, move || {
        sig.set(c);
        handle.post_message("for c");
    });
    let _ = release.send(());
    w.wait_title("Page c");
    w.driver.pump(Duration::from_millis(300));
    assert_eq!(w.got(), ["for c"], "c got its message, b never did");
}

/// A loopback server for one page, `slow b`, whose body it holds back
/// after the first part until the sender is used (or dropped).
fn serve_slowly() -> (u16, std::sync::mpsc::Sender<()>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("addr").port();
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let Some(Ok(mut stream)) = listener.incoming().next() else {
            return;
        };
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf);
        let head = "<!doctype html><title>slow b</title><script>window.got=[];\
                    window.aluminium.onmessage=function(m){window.got.push(m)};</script>";
        let head = format!("{head}{}", " ".repeat(4096));
        let tail = "<p>the rest</p>";
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{head}",
            head.len() + tail.len()
        );
        let _ = stream.flush();
        let _ = rx.recv_timeout(Duration::from_secs(20));
        let _ = stream.write_all(tail.as_bytes());
    });
    (port, tx)
}

fn web_messages_waiting_for_a_failed_load_are_dropped() {
    let Some(mut w) = open_web(&url("a"), Some(|_| false)) else {
        return;
    };
    let missing = format!("file://{}/missing.html", pages().display());
    let missing_url = missing.clone();
    let (sig, handle) = (w.url, w.handle.clone());
    ui_now(&mut w.driver, move || {
        sig.set(missing);
        handle.post_message("lost");
    });
    assert!(
        pump_until(&mut w.driver, WEB, |d| d
            .web_view_dropped_messages(only(d, WidgetKind::WebView))
            == 1),
        "the message waiting for the failed load was dropped"
    );
    // WebKit's error page loads next: it gets nothing either.
    let web = w.web;
    assert!(
        pump_until(&mut w.driver, WEB, |d| d.web_view_url(web).as_deref()
            == Some(missing_url.as_str())),
        "the error page is shown"
    );
    w.driver.pump(Duration::from_millis(500));
    assert_eq!(
        w.driver.web_view_delivered_messages(w.web),
        0,
        "the dropped message reached no page"
    );
    let (sig, handle, b) = (w.url, w.handle.clone(), url("b"));
    ui_now(&mut w.driver, move || {
        sig.set(b);
        handle.post_message("kept");
    });
    w.wait_title("Page b");
    w.driver.pump(Duration::from_millis(300));
    assert_eq!(w.got(), ["kept"], "never handed to a later page");
}

/// B then C in successive flushes: WebKit may supersede B before it
/// starts. C loads without asking, and a message posted once C is in
/// reaches it (none is left waiting for B).
fn web_two_quick_url_changes_load_the_second_without_asking() {
    let Some(mut w) = open_web(&url("a"), Some(|_| false)) else {
        return;
    };
    let (sig, b, c) = (w.url, url("b"), url("c"));
    ui_now(&mut w.driver, move || sig.set(b));
    ui_now(&mut w.driver, move || sig.set(c));
    w.wait_title("Page c");
    assert!(w.asked.borrow().is_empty(), "{:?}", w.asked.borrow());
    w.post("after c finished");
    w.driver.pump(Duration::from_millis(500));
    assert_eq!(w.got(), ["after c finished"], "delivered to c");
}

/// The round-2 review's case: A, then B, then `A#anchor` in successive
/// flushes. When the anchor is set the view's URI already shows B (still
/// provisional) while A is the committed document, so the anchor is a
/// same-document navigation WebKit starts no load for. Messages posted
/// once A shows its anchor still reach A.
fn web_a_fragment_of_the_committed_page_after_a_pending_load_keeps_messages_flowing() {
    let Some(mut w) = open_web(&url("a"), Some(|_| false)) else {
        return;
    };
    w.post("before changes");
    w.driver.pump(Duration::from_millis(300));
    assert_eq!(w.got(), ["before changes"]);
    let (sig, b, anchor) = (w.url, url("b"), format!("{}#anchor", url("a")));
    let target = anchor.clone();
    ui_now(&mut w.driver, move || sig.set(b));
    ui_now(&mut w.driver, move || sig.set(target));
    let deadline = Instant::now() + WEB;
    while w.js("location.href") != anchor || w.js("document.readyState") != "complete" {
        assert!(Instant::now() < deadline, "page A did not reach its anchor");
        w.driver.pump(Duration::from_millis(20));
    }
    assert_eq!(w.page_title(), "Page a");
    assert!(w.asked.borrow().is_empty(), "{:?}", w.asked.borrow());
    w.post("after anchor");
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until && w.got().len() < 2 {
        w.driver.pump(Duration::from_millis(20));
    }
    assert_eq!(w.got(), ["before changes", "after anchor"]);
}

/// A loopback HTTP server answering every request with a page titled
/// after its path, for `max` requests.
fn serve(max: usize) -> u16 {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        for stream in listener.incoming().take(max) {
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]);
            let path = request.split_whitespace().nth(1).unwrap_or("/").to_owned();
            let body = format!(
                "<!doctype html><title>served {path}</title><script>window.got=[];\
                 window.aluminium.onmessage=function(m){{window.got.push(m)}};</script>"
            );
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    port
}

fn web_a_url_whose_host_webkit_lowercases_loads_without_asking() {
    let Some(mut w) = open_web(&url("a"), Some(|_| false)) else {
        return;
    };
    let port = serve(8);
    w.set_url(&format!("HTTP://LOCALHOST:{port}/Dashboard"));
    w.wait_title("served /Dashboard");
    assert!(w.asked.borrow().is_empty(), "{:?}", w.asked.borrow());
}

/// The app's URL in any form WebKit's parser rewrites (dot segments, no
/// path, a trailing slash, escapes kept as given, non-ASCII encoded) is
/// still the app's own load, never asked about. (A default port needs a
/// privileged port: the unit tests cover it.)
fn web_the_apps_url_is_recognized_in_every_form_webkit_normalizes() {
    let Some(mut w) = open_web(&url("a"), Some(|_| false)) else {
        return;
    };
    let port = serve(16);
    for (path, shown) in [
        ("/a/../Dashboard", "/Dashboard"),
        ("/x/./y/../z", "/x/z"),
        ("", "/"),
        ("/dir/", "/dir/"),
        ("/%7e%41", "/%7e%41"),
        ("/caf\u{e9} x", "/caf%C3%A9%20x"),
    ] {
        w.set_url(&format!("http://LocalHost:{port}{path}"));
        let want = format!("http://localhost:{port}{shown}");
        let start = Instant::now();
        while !(w.driver.web_view_url(w.web).as_deref() == Some(want.as_str())
            && w.page_title().starts_with("served /")
            && w.js("document.readyState") == "complete")
        {
            assert!(
                start.elapsed() < WEB,
                "{want} did not load (shows {:?})",
                w.driver.web_view_url(w.web)
            );
            w.driver.pump(Duration::from_millis(50));
        }
        assert!(
            w.asked.borrow().is_empty(),
            "{path:?} was asked about: {:?}",
            w.asked.borrow()
        );
    }
}

/// A modal dialog shown over a focused web view: typing does not reach
/// the page behind it.
fn web_typing_behind_a_modal_dialog_does_not_reach_the_page() {
    let Some(mut w) = open_web(&url("a"), Some(|_| false)) else {
        return;
    };
    w.click_element("field");
    w.driver.type_text(W, "a");
    w.driver.pump(Duration::from_millis(200));
    assert_eq!(w.js("document.getElementById('field').value"), "a");
    w.js("window.aluminium.postMessage('dialog'); ''");
    assert!(pump_until(&mut w.driver, WEB, |d| find_text(d, "Confirm").is_some()));
    w.driver.type_text(W, "hello");
    w.driver.pump(Duration::from_millis(300));
    assert_eq!(
        w.js("document.getElementById('field').value"),
        "a",
        "the modal dialog owns the keyboard"
    );
}

fn web_typing_reaches_a_field_in_the_page_and_the_view_keeps_focus() {
    let Some(mut w) = open_web(&url("a"), Some(|_| false)) else {
        return;
    };
    w.click_element("field");
    w.driver.type_text(W, "Hello web");
    w.driver.pump(Duration::from_millis(300));
    assert_eq!(w.js("document.getElementById('field').value"), "Hello web");
    let widget = w.driver.web_view_widget(w.web).expect("the view");
    assert!(
        gtk4::prelude::WidgetExt::has_focus(&widget)
            || gtk4::prelude::WidgetExt::focus_child(&widget).is_some(),
        "the web view kept GTK's focus"
    );
    assert_eq!(w.driver.focused(), None, "and is not reported focused");
}

fn web_return_in_a_textarea_is_a_newline_not_the_default_button() {
    let Some(mut w) = open_web(&url("a"), Some(|_| false)) else {
        return;
    };
    w.click_element("area");
    w.driver.type_text(W, "x");
    key(&mut w.driver, Key::Enter);
    w.driver.type_text(W, "y");
    w.driver.pump(Duration::from_millis(300));
    assert_eq!(w.js("document.getElementById('area').value"), "x\ny");
    assert_eq!(w.default_clicks.get(), 0, "the default button did not fire");
    // Escape is not the page's: it goes on to dispatch.
    key(&mut w.driver, Key::Escape);
}

fn web_a_web_view_is_a_web_area_to_accessibility() {
    let Some(w) = open_web(&url("a"), Some(|_| false)) else {
        return;
    };
    if let Ok(tree) = w.driver.a11y_tree() {
        assert!(tree.contains("web-area"), "{tree}");
    }
    let widget = w.driver.web_view_widget(w.web).expect("the view");
    assert_eq!(
        gtk4::prelude::AccessibleExt::accessible_role(&widget),
        gtk4::AccessibleRole::Document
    );
}

// ---- log views ----------------------------------------------------------

struct Log {
    driver: GtkTestDriver,
    id: WidgetId,
    handle: LogHandle,
    default_clicks: Rc<Cell<u32>>,
}

fn open_log(build: impl Fn(&LogHandle) -> LogView + 'static, prefill: &str) -> Log {
    let handle = LogHandle::new();
    if !prefill.is_empty() {
        handle.append(prefill.to_owned());
    }
    let h = handle.clone();
    let default_clicks = Rc::new(Cell::new(0));
    let d = default_clicks.clone();
    let app = App::new().window(
        Window::new("Log", move || {
            let d = d.clone();
            Column::new()
                .child(build(&h).height(200.0))
                .child(
                    Button::new("Run")
                        .role(ButtonRole::Default)
                        .on_click(move || d.set(d.get() + 1)),
                )
                .into()
        })
        .size(400.0, 300.0),
    );
    let driver = boot(app);
    assert!(driver.capabilities().log_view);
    let id = only(&driver, WidgetKind::LogView);
    Log {
        driver,
        id,
        handle,
        default_clicks,
    }
}

impl Log {
    fn append(&mut self, text: &str) {
        let handle = self.handle.clone();
        let text = text.to_owned();
        ui_now(&mut self.driver, move || handle.append(text));
        self.driver.pump(Duration::from_millis(60));
    }
    fn text(&self) -> String {
        self.driver.log_text(self.id).expect("a log")
    }
    fn counters(&self) -> aluminium_gtk::LogCounters {
        self.driver.log_counters(self.id).expect("a log")
    }
    fn middle(&self) -> (f32, f32) {
        let f = self.driver.frame(self.id).expect("frame");
        (f.x + f.width / 2.0, f.y + f.height / 2.0)
    }
}

fn numbered(from: usize, to: usize) -> String {
    (from..to).map(|i| format!("line {i}\n")).collect()
}

fn log_appended_text_is_inserted_at_the_end_in_a_monospaced_read_only_view() {
    let mut log = open_log(LogView::new, "");
    log.append("one\n");
    log.append("two\n");
    assert_eq!(log.text(), "one\ntwo\n");
    assert_eq!(log.counters().inserted, 8);
    assert_eq!(log.counters().replacements, 0);
    let view = log
        .driver
        .native_widget(log.id)
        .and_then(|w| gtk4::prelude::WidgetExt::first_child(&w))
        .and_then(|w| w.downcast::<gtk4::TextView>().ok())
        .expect("a text view");
    assert!(!view.is_editable(), "read-only");
    assert!(view.is_monospace(), "monospaced");
    // The snapshot carries the text, as headless does.
    assert_eq!(text_of(&log.driver, log.id), "one\ntwo\n");
}

fn log_the_line_cap_drops_the_oldest_lines() {
    let mut log = open_log(|h| LogView::new(h).max_lines(3), "");
    log.append(&numbered(0, 5));
    assert_eq!(log.text(), numbered(2, 5));
    assert_eq!(log.counters().trimmed, 2);
    log.append("line 5\n");
    assert_eq!(log.text(), numbered(3, 6));
}

/// Lines count by LF, as the headless reference counts them: a bare CR
/// (a redrawn progress line) does not end one, so the cap keeps it.
fn log_a_bare_carriage_return_does_not_end_a_line_for_the_cap() {
    let mut log = open_log(|h| LogView::new(h).max_lines(2), "");
    log.append("working\rfinished\nnext\n");
    assert_eq!(log.text(), "working\rfinished\nnext\n");
    assert_eq!(log.counters().lines, 2);
    log.append("last\r\n");
    assert_eq!(log.text(), "next\nlast\r\n");
    assert_eq!(log.counters().trimmed, 1);
}

fn log_a_partial_line_is_completed_by_the_next_append() {
    let mut log = open_log(|h| LogView::new(h).max_lines(2), "");
    log.append("a\nb");
    log.append("c\nd\n");
    assert_eq!(log.text(), "bc\nd\n");
}

fn log_following_stops_when_the_user_scrolls_up_and_resumes_at_the_bottom() {
    let mut log = open_log(LogView::new, "");
    log.append(&numbered(0, 200));
    log.driver.pump(SETTLE);
    assert!(log.counters().at_end, "following the tail");
    // The user scrolls up with the wheel.
    let at = log.middle();
    log.driver.wheel(W, at, true, 8).expect("wheel");
    log.driver.pump(SETTLE);
    assert!(!log.counters().at_end, "scrolled away");
    let value = log.driver.log_adjustment(log.id).expect("adj").value();
    log.append(&numbered(200, 210));
    log.driver.pump(SETTLE);
    let adj = log.driver.log_adjustment(log.id).expect("adj");
    assert!(!log.counters().at_end, "no longer following");
    assert!(
        (adj.value() - value).abs() < 1.0,
        "stayed put: {} vs {value}",
        adj.value()
    );
    // Back to the end: following again.
    log.driver.wheel(W, at, false, 400).expect("wheel");
    log.driver.pump(SETTLE);
    assert!(log.counters().at_end, "back at the end");
    log.append(&numbered(210, 230));
    log.driver.pump(SETTLE);
    assert!(log.counters().at_end, "following again");
}

fn log_without_follow_tail_the_view_stays_at_the_top() {
    let mut log = open_log(|h| LogView::new(h).follow_tail(false), "");
    log.append(&numbered(0, 200));
    log.driver.pump(SETTLE);
    let adj = log.driver.log_adjustment(log.id).expect("adj");
    assert_eq!(adj.value(), 0.0);
    assert_eq!(log.counters().follow_scrolls, 0);
}

fn log_trimming_keeps_the_line_the_user_is_reading_in_view() {
    let mut log = open_log(|h| LogView::new(h).max_lines(300), "");
    log.append(&numbered(0, 300));
    log.driver.pump(SETTLE);
    let at = log.middle();
    log.driver.wheel(W, at, true, 6).expect("wheel");
    log.driver.pump(SETTLE);
    let top_line = |log: &Log| {
        let view = log
            .driver
            .native_widget(log.id)
            .and_then(|w| gtk4::prelude::WidgetExt::first_child(&w))
            .and_then(|w| w.downcast::<gtk4::TextView>().ok())
            .expect("a text view");
        let y = log.driver.log_adjustment(log.id).expect("adj").value();
        let (iter, top) = view.line_at_y(y as i32 + 1);
        let mut end = iter;
        end.forward_to_line_end();
        (iter.text(&end).to_string(), y - f64::from(top))
    };
    let (reading, above) = top_line(&log);
    assert!(reading.starts_with("line "), "{reading:?}");
    log.append(&numbered(300, 320));
    log.driver.pump(SETTLE);
    assert_eq!(log.counters().trimmed, 20);
    let (now, now_above) = top_line(&log);
    assert_eq!(now, reading, "the line being read stayed at the top");
    assert!(
        (now_above - above).abs() < 1.0,
        "and did not move: {above} above the edge, now {now_above}"
    );
}

fn log_trimming_the_line_being_read_shows_the_first_one_left_whole() {
    let mut log = open_log(|h| LogView::new(h).max_lines(300), "");
    log.append(&numbered(0, 300));
    log.driver.pump(SETTLE);
    let at = log.middle();
    log.driver.wheel(W, at, true, 6).expect("wheel");
    log.driver.pump(SETTLE);
    // Within the third line, which the next append drops.
    log.driver
        .log_adjustment(log.id)
        .expect("adj")
        .set_value(37.0);
    log.driver.pump(SETTLE);
    log.append(&numbered(300, 320));
    log.driver.pump(SETTLE);
    assert_eq!(log.counters().trimmed, 20);
    assert_eq!(log.driver.log_adjustment(log.id).expect("adj").value(), 0.0);
}

fn log_ten_thousand_lines_cost_only_what_is_appended() {
    let mut log = open_log(|h| LogView::new(h).max_lines(10_000), "");
    let mut appended = 0;
    let start = Instant::now();
    for batch in 0..120 {
        let text = numbered(batch * 100, batch * 100 + 100);
        appended += text.chars().count();
        log.append(&text);
    }
    let elapsed = start.elapsed();
    let c = log.counters();
    assert_eq!(c.lines, 10_000, "capped at 10,000 of 12,000 lines");
    // GTK's own buffer signals: each line went into the buffer once, and
    // only the trimmed lines came out (a rewrite of the buffer per append
    // would insert and delete it all again).
    assert_eq!(
        c.inserted, appended,
        "each line inserted into the buffer once"
    );
    assert_eq!(
        c.deleted,
        numbered(0, 2_000).chars().count(),
        "only the trimmed lines deleted"
    );
    assert_eq!(c.replacements, 0, "never re-sent");
    assert_eq!(c.trimmed, 2_000);
    assert!(log.text().starts_with("line 2000\n"));
    // The last batch costs about what the first did (no full re-layout of
    // the text per append): time one more at the cap.
    let t = Instant::now();
    log.append(&numbered(12_000, 12_100));
    let at_cap = t.elapsed();
    println!("    120 appends: {elapsed:?}; one more at the cap: {at_cap:?}");
    assert!(at_cap < Duration::from_secs(2), "{at_cap:?}");
    let c = log.counters();
    assert_eq!(
        c.inserted,
        appended + numbered(12_000, 12_100).chars().count()
    );
    assert_eq!(c.deleted, numbered(0, 2_100).chars().count());
}

fn log_a_log_opened_on_text_it_holds_starts_at_the_end_and_follows() {
    let mut log = open_log(LogView::new, &numbered(0, 200));
    log.driver.pump(SETTLE);
    assert_eq!(
        log.counters().replacements,
        0,
        "the initial text is no replacement"
    );
    assert!(log.counters().at_end, "opened at the end");
    log.append("more\n");
    log.driver.pump(SETTLE);
    assert!(log.counters().at_end, "and follows");
}

fn log_a_clicked_log_keeps_focus_and_return_still_reaches_the_default_button() {
    let mut log = open_log(LogView::new, "selectable\n");
    let (x, y) = log.middle();
    click_at(&mut log.driver, x, y);
    let view = log
        .driver
        .native_widget(log.id)
        .and_then(|w| gtk4::prelude::WidgetExt::first_child(&w))
        .expect("the view");
    assert!(
        gtk4::prelude::WidgetExt::has_focus(&view),
        "the log kept focus"
    );
    // Ctrl-A is the log's (select all), not dispatch's.
    log.driver
        .key_press(W, Key::Character('a'), Modifiers::CONTROL);
    log.driver.pump(SETTLE);
    let buffer = view.downcast_ref::<gtk4::TextView>().expect("tv").buffer();
    assert!(buffer.has_selection(), "selected for copying");
    // A log does not use Return: the default button gets it.
    key(&mut log.driver, Key::Enter);
    assert_eq!(log.default_clicks.get(), 1);
}

fn log_a_log_view_is_a_log_to_accessibility() {
    let log = open_log(LogView::new, "x\n");
    let view = log
        .driver
        .native_widget(log.id)
        .and_then(|w| gtk4::prelude::WidgetExt::first_child(&w))
        .expect("the view");
    assert_eq!(
        gtk4::prelude::AccessibleExt::accessible_role(&view),
        gtk4::AccessibleRole::Log
    );
    if let Ok(tree) = log.driver.a11y_tree() {
        assert!(tree.lines().any(|l| l.trim() == "log"), "{tree}");
    }
}

// ---- status items -------------------------------------------------------

fn status_app(item: impl Fn() -> StatusItem + 'static) -> App {
    App::new()
        .window(Window::new("Status", || Text::new("status").into()).size(240.0, 120.0))
        .status_item(item)
}

const ITEM: StatusItemId = StatusItemId(1);

fn item_name(driver: &mut GtkTestDriver) -> String {
    driver
        .status_item_bus_name(ITEM)
        .expect("the item is on the bus")
}

fn property(driver: &mut GtkTestDriver, name: &str) -> glib::Variant {
    driver
        .call_status_item(
            ITEM,
            "/StatusNotifierItem",
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(("org.kde.StatusNotifierItem", name).to_variant()),
        )
        .expect("Get")
        .child_value(0)
        .as_variant()
        .expect("a value")
}

/// The tray cases run on the suite's private bus, not the desktop's: run
/// them again in a child process whose session bus is a stand-in desktop
/// bus with a tray (a watcher with a host). They pass there, and the
/// desktop's watcher keeps its name and is never asked to show an item.
fn status_the_tray_cases_never_touch_the_desktops_bus() {
    use std::io::BufRead;
    let mut daemon = std::process::Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("dbus-daemon for the stand-in desktop bus");
    let mut address = String::new();
    std::io::BufReader::new(daemon.stdout.take().expect("stdout"))
        .read_line(&mut address)
        .expect("its address");
    let address = address.trim().to_owned();
    let desktop = Watcher::start_on(Some(address.clone()));
    let runtime = std::env::temp_dir().join(format!("aluminium-tray-{}", std::process::id()));
    std::fs::create_dir_all(&runtime).expect("a runtime directory");
    let output = std::process::Command::new(std::env::current_exe().expect("this binary"))
        .args([
            "status_without_a_host_status_items_are_off_and_nothing_is_exported",
            "status_an_item_registers_with_the_watcher_and_shows_its_title_tooltip_and_icon",
        ])
        .env("DBUS_SESSION_BUS_ADDRESS", &address)
        // The accessibility bus its bus starts keeps its socket here: in
        // this run's directory it would replace this run's, and remove it.
        .env("XDG_RUNTIME_DIR", &runtime)
        .output()
        .expect("the child run");
    let _ = std::fs::remove_dir_all(&runtime);
    let owner_alive = {
        let bus = gio::DBusConnection::for_address_sync(
            &address,
            gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
            None,
            None::<&gio::Cancellable>,
        )
        .expect("a desktop bus connection");
        let owned = bus
            .call_sync(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "NameHasOwner",
                Some(&("org.kde.StatusNotifierWatcher",).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                1000,
                None::<&gio::Cancellable>,
            )
            .ok()
            .and_then(|v| v.get::<(bool,)>())
            .is_some_and(|(o,)| o);
        let _ = bus.close_sync(None::<&gio::Cancellable>);
        owned
    };
    let registered = desktop.registered();
    drop(desktop);
    let _ = daemon.kill();
    let _ = daemon.wait();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("2 passed"),
        "the tray cases failed on a desktop with a tray:\n{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(owner_alive, "the desktop's watcher kept its name");
    assert!(
        registered.is_empty(),
        "the desktop's tray was asked to show {registered:?}"
    );
}

/// GTK's side of "no tray": with no watcher, `status_items` is off, no
/// item is exported and there is nothing to click. This covers only the
/// backend; it does not exercise a companion app's fallback (its
/// popover's content shown as a small window when there is no host),
/// which is the app's presentation decision and needs an app-visible
/// capability (see the PR's popover ruling).
fn status_without_a_host_status_items_are_off_and_nothing_is_exported() {
    assert!(
        !name_has_owner("org.kde.StatusNotifierWatcher"),
        "no watcher here"
    );
    let mut driver = boot(status_app(|| StatusItem::new("Nobody")));
    assert!(!driver.capabilities().status_items, "off without a host");
    assert!(!driver.status_items_supported());
    assert!(
        driver.status_item_bus_name(ITEM).is_none(),
        "nothing exported"
    );
    let err = driver
        .click_status_item(ITEM, PointerButton::Primary)
        .expect_err("no item to click");
    assert!(err.contains("click_status_item"), "{err}");
}

fn status_an_item_registers_with_the_watcher_and_shows_its_title_tooltip_and_icon() {
    let watcher = Watcher::start();
    let mut driver = boot(status_app(|| {
        StatusItem::new("Appliance")
            .icon(Icon::Bolt)
            .tooltip("Two jobs running")
    }));
    assert!(driver.capabilities().status_items);
    let name = item_name(&mut driver);
    assert!(
        pump_until(&mut driver, Duration::from_secs(3), |_| watcher
            .registered()
            .contains(&name)),
        "registered with the watcher: {:?}",
        watcher.registered()
    );
    assert_eq!(
        property(&mut driver, "Title").get::<String>().as_deref(),
        Some("Appliance")
    );
    let icon = property(&mut driver, "IconName")
        .get::<String>()
        .unwrap_or_default();
    assert!(
        icon.ends_with("-symbolic"),
        "a symbolic icon name: {icon:?}"
    );
    let tooltip = property(&mut driver, "ToolTip");
    assert_eq!(
        tooltip.child_value(2).get::<String>().as_deref(),
        Some("Appliance")
    );
    assert_eq!(
        tooltip.child_value(3).get::<String>().as_deref(),
        Some("Two jobs running")
    );
    assert_eq!(
        property(&mut driver, "ItemIsMenu").get::<bool>(),
        Some(false)
    );
    assert_eq!(
        property(&mut driver, "Status").get::<String>().as_deref(),
        Some("Active")
    );
}

fn status_an_item_without_a_menu_reports_each_button() {
    let _watcher = Watcher::start();
    let clicks: Rc<RefCell<Vec<PointerButton>>> = Rc::default();
    let c = clicks.clone();
    let mut driver = boot(status_app(move || {
        let c = c.clone();
        StatusItem::new("Clicks").on_click(move |b| c.borrow_mut().push(b))
    }));
    for button in [
        PointerButton::Primary,
        PointerButton::Secondary,
        PointerButton::Middle,
    ] {
        driver.click_status_item(ITEM, button).expect("click");
    }
    assert_eq!(
        *clicks.borrow(),
        [
            PointerButton::Primary,
            PointerButton::Secondary,
            PointerButton::Middle
        ]
    );
}

fn status_menu(pinged: Rc<Cell<u32>>, enabled: Signal<bool>) -> Menu {
    Menu::new("Status")
        .item(MenuItem::new("Ping", move || pinged.set(pinged.get() + 1)))
        .separator()
        .item(MenuItem::new("Later", || {}).enabled(enabled))
        .item(MenuItem::new("Under_score", || {}).checked(true))
}

fn status_the_menu_is_exported_and_reports_its_choice() {
    let _watcher = Watcher::start();
    let pinged = Rc::new(Cell::new(0));
    let p = pinged.clone();
    let mut driver = boot(status_app(move || {
        StatusItem::new("Menu").menu(status_menu(p.clone(), signal(false)))
    }));
    assert_eq!(
        property(&mut driver, "ItemIsMenu").get::<bool>(),
        Some(true)
    );
    let layout = driver
        .call_status_item(
            ITEM,
            "/MenuBar",
            "com.canonical.dbusmenu",
            "GetLayout",
            Some((0i32, -1i32, Vec::<String>::new()).to_variant()),
        )
        .expect("GetLayout");
    let root = layout.child_value(1);
    let children = root.child_value(2);
    assert_eq!(children.n_children(), 4, "{layout}");
    let child = |i: usize| children.child_value(i).as_variant().expect("child");
    let props = |i: usize| glib::VariantDict::new(Some(&child(i).child_value(1)));
    assert_eq!(
        props(0).lookup::<String>("label").ok().flatten().as_deref(),
        Some("Ping")
    );
    assert_eq!(
        props(1).lookup::<String>("type").ok().flatten().as_deref(),
        Some("separator")
    );
    assert_eq!(
        props(2).lookup::<bool>("enabled").ok().flatten(),
        Some(false)
    );
    assert_eq!(
        props(3).lookup::<String>("label").ok().flatten().as_deref(),
        Some("Under__score")
    );
    assert_eq!(
        props(3).lookup::<i32>("toggle-state").ok().flatten(),
        Some(1)
    );
    // A click on an item with a menu opens the host's menu: no event.
    driver
        .click_status_item(ITEM, PointerButton::Primary)
        .expect("click");
    assert!(!driver
        .events()
        .iter()
        .any(|e| matches!(e, Event::StatusItemClicked { .. })));
    driver
        .choose_status_menu_item(ITEM, "Ping")
        .expect("choose");
    assert_eq!(pinged.get(), 1);
    assert!(driver
        .events()
        .iter()
        .any(|e| matches!(e, Event::MenuAction { window: None, .. })));
}

/// A host's click in flight when the menu was rebuilt, or made in a menu
/// the host still shows, names an entry of the old layout: it runs the
/// entry the user saw (never the new entry that took its place), and the
/// new entry has an id of its own that runs it.
fn status_a_click_on_an_entry_of_a_replaced_menu_runs_the_one_the_user_saw() {
    let _watcher = Watcher::start();
    let swap = signal(false);
    let (first, second) = (Rc::new(Cell::new(0u32)), Rc::new(Cell::new(0u32)));
    let (f, sc) = (first.clone(), second.clone());
    let mut driver = boot(status_app(move || {
        let (f, sc) = (f.clone(), sc.clone());
        let menu = if swap.get() {
            Menu::new("Tray").item(MenuItem::new("Second", move || sc.set(sc.get() + 1)))
        } else {
            Menu::new("Tray").item(MenuItem::new("First", move || f.set(f.get() + 1)))
        };
        StatusItem::new("Tray").menu(menu)
    }));
    let layout = |driver: &mut GtkTestDriver| {
        driver
            .call_status_item(
                ITEM,
                "/MenuBar",
                "com.canonical.dbusmenu",
                "GetLayout",
                Some((0i32, -1i32, Vec::<String>::new()).to_variant()),
            )
            .expect("GetLayout")
    };
    let click = |driver: &mut GtkTestDriver, id: i32| {
        driver
            .call_status_item(
                ITEM,
                "/MenuBar",
                "com.canonical.dbusmenu",
                "Event",
                Some((id, "clicked", 0i32.to_variant(), 0u32).to_variant()),
            )
            .expect("Event");
        driver.pump(SETTLE);
    };
    let old = find_label(&layout(&mut driver).child_value(1), "First").expect("First");
    ui_now(&mut driver, move || swap.set(true));
    driver.pump(SETTLE);
    let new = find_label(&layout(&mut driver).child_value(1), "Second").expect("Second");
    assert_ne!(new, old, "the new entry has an id of its own");
    click(&mut driver, old);
    assert_eq!(
        (first.get(), second.get()),
        (1, 0),
        "the old id runs the old entry"
    );
    click(&mut driver, new);
    assert_eq!(
        (first.get(), second.get()),
        (1, 1),
        "the new id runs the new entry"
    );
}

/// A click names an entry by its id, and reaches the app some time after
/// the user made it. The app has rebuilt the menu meanwhile, to one that
/// reads the same, or disabled the entry: the click runs what the entry
/// stood for when the user saw it.
fn status_a_click_on_its_way_runs_the_entry_as_the_user_saw_it() {
    let _watcher = Watcher::start();
    let (poll, on) = (signal(0u32), signal(true));
    let ran: Rc<RefCell<Vec<u32>>> = Rc::default();
    let r = ran.clone();
    let mut driver = boot(status_app(move || {
        let (n, r) = (poll.get(), r.clone());
        let stop = MenuItem::new("Stop", move || r.borrow_mut().push(n));
        let never = MenuItem::new("Never", || panic!("a disabled entry ran")).enabled(false);
        StatusItem::new("Tray").menu(Menu::new("Tray").item(stop.enabled(on)).item(never))
    }));
    let seen = entry(&mut driver, "Stop").expect("Stop");
    ui_now(&mut driver, move || poll.set(1));
    menu_event(&mut driver, seen, "clicked");
    assert_eq!(*ran.borrow(), [0], "the entry the user saw");
    let new = entry(&mut driver, "Stop").expect("Stop");
    assert_ne!(new, seen, "the new entry has an id of its own");
    // However long a click takes, it is of the layout its id came from.
    ui_now(&mut driver, move || on.set(false));
    std::thread::sleep(std::time::Duration::from_millis(2200));
    menu_event(&mut driver, new, "clicked");
    assert_eq!(*ran.borrow(), [0, 1], "the host showed it enabled");
    ui_now(&mut driver, move || on.set(true));
    ui_now(&mut driver, move || on.set(false));
    let off = entry(&mut driver, "Stop").expect("Stop");
    menu_event(&mut driver, off, "clicked");
    assert_eq!(*ran.borrow(), [0, 1], "the host showed it disabled");
    let never = entry(&mut driver, "Never").expect("Never");
    menu_event(&mut driver, never, "clicked");
}

/// The state of an item changes while the host shows the menu: it shows
/// when the menu closes, or, with a host that never says so, the next time
/// it opens. The choice goes by what was on screen.
fn status_an_open_menu_keeps_its_items_states() {
    let _watcher = Watcher::start();
    let on = signal(true);
    let ran = Rc::new(Cell::new(0));
    let r = ran.clone();
    let mut driver = boot(status_app(move || {
        let r = r.clone();
        StatusItem::new("Tray").menu(
            Menu::new("Tray").item(MenuItem::new("Stop", move || r.set(r.get() + 1)).enabled(on)),
        )
    }));
    for (closes, runs) in [("clicked", 1), ("closed", 1), ("opened", 1)] {
        ui_now(&mut driver, move || on.set(true));
        let shown = entry(&mut driver, "Stop").expect("Stop");
        menu_event(&mut driver, 0, "opened");
        ui_now(&mut driver, move || on.set(false));
        assert_eq!(
            entry(&mut driver, "Stop"),
            Some(shown),
            "the layout changed"
        );
        menu_event(
            &mut driver,
            if closes == "clicked" { shown } else { 0 },
            closes,
        );
        assert_eq!(ran.get(), runs);
        let next = entry(&mut driver, "Stop").expect("Stop");
        assert_ne!(next, shown, "{closes}: the update was lost");
        menu_event(&mut driver, next, "clicked");
        assert_eq!(ran.get(), runs, "{closes}: disabled, and it ran");
    }
}

/// A rebuild that only changes the items' states (a poll that refreshes
/// them) keeps the entries' ids and the layout's revision while the host
/// shows the menu, so it does not build it again; once the menu closes,
/// the states change and a click runs the newest handler.
fn status_a_rebuild_that_reads_the_same_leaves_the_open_menu_alone() {
    let _watcher = Watcher::start();
    let poll = signal(0u32);
    let ran = Rc::new(Cell::new(None::<u32>));
    let r = ran.clone();
    let mut driver = boot(status_app(move || {
        let (n, r) = (poll.get(), r.clone());
        StatusItem::new("Tray").menu(
            Menu::new("Tray")
                .item(MenuItem::new("Stop", move || r.set(Some(n))).enabled(n > 0))
                .item(MenuItem::new("Start at login", || {}).checked(n > 0)),
        )
    }));
    let layout = |driver: &mut GtkTestDriver| {
        driver
            .call_status_item(
                ITEM,
                "/MenuBar",
                "com.canonical.dbusmenu",
                "GetLayout",
                Some((0i32, -1i32, Vec::<String>::new()).to_variant()),
            )
            .expect("GetLayout")
    };
    let before = layout(&mut driver);
    let stop = find_label(&before.child_value(1), "Stop").expect("Stop");
    menu_event(&mut driver, 0, "opened");
    ui_now(&mut driver, move || poll.set(1));
    driver.pump(SETTLE);
    let after = layout(&mut driver);
    assert_eq!(
        after.child_value(0).get::<u32>(),
        before.child_value(0).get::<u32>(),
        "the layout was replaced"
    );
    assert_eq!(find_label(&after.child_value(1), "Stop"), Some(stop));
    menu_event(&mut driver, 0, "closed");
    driver
        .choose_status_menu_item(ITEM, "Stop")
        .expect("choose");
    assert_eq!(ran.get(), Some(1), "enabled, with the newest handler");
}

/// Call a method of the item's exported menu.
fn call_menu(driver: &mut GtkTestDriver, method: &str, args: glib::Variant) -> glib::Variant {
    let reply = driver
        .call_status_item(
            ITEM,
            "/MenuBar",
            "com.canonical.dbusmenu",
            method,
            Some(args),
        )
        .expect(method);
    driver.pump(SETTLE);
    reply
}

/// What a host does with the menu: `opened` and `closed` on the root, or
/// `clicked` on an entry.
fn menu_event(driver: &mut GtkTestDriver, id: i32, event: &str) {
    call_menu(
        driver,
        "Event",
        (id, event, 0i32.to_variant(), 0u32).to_variant(),
    );
}

fn menu_layout(driver: &mut GtkTestDriver) -> glib::Variant {
    call_menu(
        driver,
        "GetLayout",
        (0i32, -1i32, Vec::<String>::new()).to_variant(),
    )
}

/// The id of the entry labelled `label` in the exported menu.
fn entry(driver: &mut GtkTestDriver, label: &str) -> Option<i32> {
    find_label(&menu_layout(driver).child_value(1), label)
}

/// A tray whose menu has "Stage <n>", and whose later stages have a "Stop"
/// enabled by `ready`.
fn staged(stage: Signal<u32>, ready: Signal<bool>, ran: Rc<RefCell<Vec<String>>>) -> GtkTestDriver {
    boot(status_app(move || {
        let n = stage.get();
        let (a, b) = (ran.clone(), ran.clone());
        let mut menu = Menu::new("Tray").item(MenuItem::new(format!("Stage {n}"), move || {
            a.borrow_mut().push(format!("stage {n}"))
        }));
        if n > 0 {
            menu = menu.item(
                MenuItem::new("Stop", move || b.borrow_mut().push("stop".into()))
                    .enabled(move || ready.get()),
            );
        }
        StatusItem::new("Tray").menu(menu)
    }))
}

/// Between the host's `opened` and `closed` the exported layout does not
/// change, so the host has no cause to rebuild the menu under the pointer.
/// The new one, with the state changes that arrived meanwhile, is published
/// on `closed`.
fn status_a_new_menu_waits_while_the_host_shows_the_old_one() {
    let _watcher = Watcher::start();
    let (stage, ready) = (signal(0u32), signal(false));
    let ran: Rc<RefCell<Vec<String>>> = Rc::default();
    let mut driver = staged(stage, ready, ran.clone());
    let before = menu_layout(&mut driver);
    menu_event(&mut driver, 0, "opened");
    ui_now(&mut driver, move || stage.set(1));
    ui_now(&mut driver, move || ready.set(true));
    driver.pump(SETTLE);
    assert_eq!(
        menu_layout(&mut driver).child_value(0).get::<u32>(),
        before.child_value(0).get::<u32>(),
        "the layout changed while the host showed it"
    );
    assert_eq!(entry(&mut driver, "Stop"), None);
    menu_event(&mut driver, 0, "closed");
    let after = menu_layout(&mut driver);
    assert!(
        after.child_value(0).get::<u32>() > before.child_value(0).get::<u32>(),
        "a new revision"
    );
    let stop = entry(&mut driver, "Stop").expect("the new menu");
    menu_event(&mut driver, stop, "clicked");
    assert_eq!(*ran.borrow(), ["stop"], "it took the state change too");
}

/// Not every host sends `closed`. The new menu is published all the same
/// once an item is chosen, and when the menu opens again; not when it is
/// about to show, which GNOME's host says of a menu that is open.
fn status_a_host_that_never_says_closed_still_gets_the_new_menu() {
    let _watcher = Watcher::start();
    let (stage, ready) = (signal(0u32), signal(true));
    let ran: Rc<RefCell<Vec<String>>> = Rc::default();
    let mut driver = staged(stage, ready, ran.clone());
    let open_and_change = |driver: &mut GtkTestDriver, n: u32| {
        menu_event(driver, 0, "opened");
        ui_now(driver, move || stage.set(n));
        driver.pump(SETTLE);
        assert_eq!(entry(driver, &format!("Stage {n}")), None, "held");
    };
    open_and_change(&mut driver, 1);
    let seen = entry(&mut driver, "Stage 0").expect("the menu on screen");
    menu_event(&mut driver, seen, "clicked");
    assert_eq!(*ran.borrow(), ["stage 0"], "the item on screen ran");
    assert!(entry(&mut driver, "Stage 1").is_some(), "after a choice");

    open_and_change(&mut driver, 2);
    let reply = call_menu(&mut driver, "AboutToShow", (0i32,).to_variant());
    assert_eq!(reply.child_value(0).get::<bool>(), Some(false));
    assert_eq!(entry(&mut driver, "Stage 2"), None, "it may be open still");
    menu_event(&mut driver, 0, "opened");
    assert!(entry(&mut driver, "Stage 2").is_some(), "opened again");

    open_and_change(&mut driver, 3);
    menu_event(&mut driver, 0, "opened");
    assert!(entry(&mut driver, "Stage 3").is_some(), "opened again");
}

/// GNOME's host asks `AboutToShow` just after `opened`: an item enabled in
/// between stays disabled in this opening.
fn status_about_to_show_changes_nothing_in_an_open_menu() {
    let _watcher = Watcher::start();
    let (stage, ready) = (signal(1u32), signal(false));
    let ran: Rc<RefCell<Vec<String>>> = Rc::default();
    let mut driver = staged(stage, ready, ran.clone());
    let seen = entry(&mut driver, "Stop").expect("Stop");
    menu_event(&mut driver, 0, "opened");
    ui_now(&mut driver, move || ready.set(true));
    call_menu(&mut driver, "AboutToShow", (0i32,).to_variant());
    call_menu(&mut driver, "AboutToShowGroup", (vec![0i32],).to_variant());
    assert_eq!(entry(&mut driver, "Stop"), Some(seen), "the layout changed");
    menu_event(&mut driver, seen, "clicked");
    assert!(ran.borrow().is_empty(), "it was disabled at opening");
    menu_event(&mut driver, 0, "closed");
    let stop = entry(&mut driver, "Stop").expect("Stop");
    menu_event(&mut driver, stop, "clicked");
    assert_eq!(*ran.borrow(), ["stop"]);
}

/// A click that arrives after the menu was opened again is of the earlier
/// opening: it runs its item, and the menu open now stays as it is.
fn status_a_late_click_leaves_a_newer_opening_alone() {
    let _watcher = Watcher::start();
    let (stage, ready) = (signal(0u32), signal(true));
    let ran: Rc<RefCell<Vec<String>>> = Rc::default();
    let mut driver = staged(stage, ready, ran.clone());
    let late = entry(&mut driver, "Stage 0").expect("Stage 0");
    menu_event(&mut driver, 0, "opened");
    menu_event(&mut driver, 0, "closed");
    ui_now(&mut driver, move || stage.set(1));
    menu_event(&mut driver, 0, "opened");
    ui_now(&mut driver, move || stage.set(2));
    let shown = entry(&mut driver, "Stage 1").expect("the menu on screen");
    menu_event(&mut driver, late, "clicked");
    assert_eq!(*ran.borrow(), ["stage 0"]);
    assert_eq!(entry(&mut driver, "Stage 1"), Some(shown), "still open");
    menu_event(&mut driver, shown, "clicked");
    assert_eq!(*ran.borrow(), ["stage 0", "stage 1"]);
    assert!(entry(&mut driver, "Stage 2").is_some(), "closed now");
}

/// The click on the menu opened last is run however often the menu changed
/// since, in its items' state or as a whole.
fn status_a_late_click_survives_any_number_of_changes() {
    let _watcher = Watcher::start();
    let (stage, ready) = (signal(1u32), signal(true));
    let ran: Rc<RefCell<Vec<String>>> = Rc::default();
    let mut driver = staged(stage, ready, ran.clone());
    let seen = entry(&mut driver, "Stop").expect("Stop");
    menu_event(&mut driver, 0, "opened");
    menu_event(&mut driver, 0, "closed");
    for i in 0..41 {
        ui_now(&mut driver, move || ready.set(i % 2 == 1));
    }
    for n in 2..=41 {
        ui_now(&mut driver, move || stage.set(n));
    }
    menu_event(&mut driver, seen, "clicked");
    assert_eq!(*ran.borrow(), ["stop"]);
}

/// The calls GNOME's AppIndicator extension makes, in its order
/// (`dbusMenu.js` `attachToMenu` and `_onMenuOpenStateChanged`): one
/// `AboutToShow` when it attaches to the menu, long before it opens, then
/// `opened` and `AboutToShow` for each opening.
fn status_gnomes_host_keeps_the_menu_it_shows() {
    opening_sequence(&["opened", "AboutToShow"], true);
}

/// A host that asks before it opens the menu.
fn status_a_host_that_asks_before_it_opens_keeps_the_menu_it_shows() {
    opening_sequence(&["AboutToShow", "opened"], false);
}

/// Open the menu with the calls `opening`; while it shows, rebuilds change
/// nothing the host sees and the click runs the entry on screen. The next
/// opening, with no `closed` in between, shows the newest menu, which is
/// kept just the same.
fn opening_sequence(opening: &[&str], attaches: bool) {
    let _watcher = Watcher::start();
    let (stage, ready) = (signal(0u32), signal(true));
    let ran: Rc<RefCell<Vec<String>>> = Rc::default();
    let mut driver = staged(stage, ready, ran.clone());
    let about_to_show = |driver: &mut GtkTestDriver| {
        call_menu(driver, "AboutToShow", (0i32,).to_variant());
    };
    let open = |driver: &mut GtkTestDriver| {
        for call in opening {
            match *call {
                "AboutToShow" => about_to_show(driver),
                event => menu_event(driver, 0, event),
            }
        }
    };
    let revision = |driver: &mut GtkTestDriver| menu_layout(driver).child_value(0).get::<u32>();
    if attaches {
        about_to_show(&mut driver);
    }
    // Opened, changed more often than anything is kept for, chosen from.
    // Then opened and dismissed without a word, and opened again.
    let mut expected = Vec::new();
    let mut last = 0;
    for chosen in [true, false, true, false, false, true] {
        open(&mut driver);
        let label = format!("Stage {last}");
        let seen = entry(&mut driver, &label).expect("this opening shows the newest menu");
        let before = revision(&mut driver);
        for _ in 0..40 {
            last += 1;
            let n = last;
            ui_now(&mut driver, move || stage.set(n));
        }
        driver.pump(SETTLE);
        assert_eq!(
            revision(&mut driver),
            before,
            "the layout changed under the pointer ({opening:?}, {label})"
        );
        if chosen {
            menu_event(&mut driver, seen, "clicked");
            expected.push(label.to_lowercase());
        }
        assert_eq!(*ran.borrow(), expected, "{opening:?}");
    }
}

/// The displayed command never expires, however many menus the app makes
/// while the host shows it.
fn status_a_menu_held_open_through_many_rebuilds_runs_the_item_seen() {
    let _watcher = Watcher::start();
    let (stage, ready) = (signal(0u32), signal(true));
    let ran: Rc<RefCell<Vec<String>>> = Rc::default();
    let mut driver = staged(stage, ready, ran.clone());
    let seen = entry(&mut driver, "Stage 0").expect("the menu");
    menu_event(&mut driver, 0, "opened");
    for n in 1..=50 {
        ui_now(&mut driver, move || stage.set(n));
    }
    menu_event(&mut driver, seen, "clicked");
    assert_eq!(*ran.borrow(), ["stage 0"]);
}

/// Escape closes an alert that has no Cancel-role button and reports no
/// button: in its window, over the app, and with no window.
fn alert_escape_without_a_cancel_button_reports_no_button() {
    use aluminium_core::{AlertBehavior, AlertButton, AlertOptions, ButtonRole};
    let answers: Rc<RefCell<Vec<Option<usize>>>> = Rc::default();
    let (a, b) = (answers.clone(), answers.clone());
    let ask = |answers: &Rc<RefCell<Vec<Option<usize>>>>, behavior| {
        let answers = answers.clone();
        aluminium_core::show_alert(
            AlertOptions::new("Erase?")
                .behavior(behavior)
                .button(AlertButton::new("Erase").role(ButtonRole::Destructive)),
            move |button| answers.borrow_mut().push(button),
        );
    };
    let mut driver = boot(
        App::new()
            .window(
                Window::new("Main", move || {
                    let (sheet, modal) = (a.clone(), a.clone());
                    Column::new()
                        .child(
                            Button::new("Sheet")
                                .on_click(move || ask(&sheet, AlertBehavior::Block)),
                        )
                        .child(
                            Button::new("Modal")
                                .on_click(move || ask(&modal, AlertBehavior::BlockApp)),
                        )
                        .into()
                })
                .size(640.0, 480.0),
            )
            .on_start(move |_| ask(&b, AlertBehavior::Block)),
    );
    let escape = |driver: &mut GtkTestDriver, n: usize| {
        driver.pump(SETTLE);
        let alerts = driver.alerts();
        let [(id, ..)] = &alerts[..] else {
            panic!("one alert: {alerts:?}");
        };
        driver
            .press_alert_key(*id, aluminium_core::Key::Escape)
            .expect("Escape");
        driver.pump(SETTLE);
        assert!(driver.alerts().is_empty(), "Escape left the alert up");
        assert_eq!(*answers.borrow(), vec![None; n]);
    };
    escape(&mut driver, 1);
    for (n, title) in [(2, "Sheet"), (3, "Modal")] {
        let button = driver
            .widgets()
            .into_iter()
            .map(|(id, _)| id)
            .find(|id| {
                driver
                    .snapshot(*id)
                    .is_some_and(|s| s.text.as_deref() == Some(title))
            })
            .expect("the button");
        driver.perform(button, NativeAction::Click);
        escape(&mut driver, n);
    }
}

/// An alert with no window, asked for from the status menu, blocks the
/// app's window but not the status menu: its clicks arrive and run with
/// the alert up. The answer reaches the app.
fn status_the_menu_works_while_an_alert_with_no_window_is_up() {
    let _watcher = Watcher::start();
    let copied = Rc::new(Cell::new(0));
    let answers: Rc<RefCell<Vec<Option<usize>>>> = Rc::default();
    let (c, a) = (copied.clone(), answers.clone());
    let mut driver = boot(status_app(move || {
        let (c, a) = (c.clone(), a.clone());
        StatusItem::new("Appliance").menu(
            Menu::new("Tray")
                .item(MenuItem::new("Stop…", move || {
                    let a = a.clone();
                    aluminium_core::show_alert(
                        aluminium_core::AlertOptions::new("Stop the appliance?")
                            .button(
                                aluminium_core::AlertButton::new("Stop")
                                    .role(aluminium_core::ButtonRole::Destructive),
                            )
                            .button(
                                aluminium_core::AlertButton::new("Cancel")
                                    .role(aluminium_core::ButtonRole::Cancel),
                            ),
                        move |button| a.borrow_mut().push(button),
                    );
                }))
                .item(MenuItem::new("Copy URL", move || c.set(c.get() + 1))),
        )
    }));
    driver
        .choose_status_menu_item(ITEM, "Stop…")
        .expect("choose");
    driver.pump(SETTLE);
    let alerts = driver.alerts();
    assert_eq!(alerts.len(), 1, "the alert is up");
    let (id, window, _) = &alerts[0];
    assert_eq!(*window, None);
    let dialog = driver.alert_window(*id).expect("a window of its own");
    assert!(dialog.is_visible() && dialog.is_modal());
    assert!(dialog.transient_for().is_none());

    driver
        .choose_status_menu_item(ITEM, "Copy URL")
        .expect("choose");
    assert_eq!(copied.get(), 1, "the status menu's choice ran");
    assert_eq!(driver.alerts().len(), 1, "the alert is still up");

    // Return presses nothing (there is no default button); a click does.
    driver
        .press_alert_key(*id, aluminium_core::Key::Enter)
        .expect("Return");
    driver.pump(SETTLE);
    assert_eq!(driver.alerts().len(), 1, "Return answered the alert");
    driver.respond_to_alert(*id, Some(0)).expect("the button");
    driver.pump(SETTLE);
    assert!(driver.alerts().is_empty());
    assert_eq!(*answers.borrow(), [Some(0)]);
}

/// `WindowHandle::focus` presents the window: it becomes the active one,
/// over another window of the app.
fn window_focus_presents_the_window() {
    let handles: Rc<RefCell<Vec<aluminium_core::runtime::WindowHandle>>> = Rc::default();
    let (h, opened) = (handles.clone(), handles.clone());
    let mut driver = boot(
        App::new()
            .window(
                Window::new("Main", move || {
                    let h = h.clone();
                    Button::new("Show first")
                        .on_click(move || h.borrow()[0].focus())
                        .into()
                })
                .size(240.0, 120.0),
            )
            .on_start(move |start| {
                for title in ["First", "Second"] {
                    opened.borrow_mut().push(start.open_window(
                        Window::new(title, || Text::new("hi").into()).size(240.0, 120.0),
                    ));
                }
            }),
    );
    driver.pump(SETTLE);
    let titled = |driver: &GtkTestDriver, title: &str| {
        (1..=3)
            .map(WindowId)
            .filter_map(|id| Some((id, driver.window(id)?)))
            .find(|(_, w)| w.title().as_deref() == Some(title))
            .expect("the window")
    };
    let (_, first) = titled(&driver, "First");
    let (second_id, second) = titled(&driver, "Second");
    let button = driver
        .widgets()
        .into_iter()
        .map(|(id, _)| id)
        .find(|id| {
            driver
                .snapshot(*id)
                .is_some_and(|s| s.text.as_deref() == Some("Show first"))
        })
        .expect("the button");
    assert!(!first.is_active(), "another window is in front");
    // A real click, which GTK remembers as the user's last input.
    driver.activate_window(WindowId(1));
    driver.pointer_move(button, 8.0, 8.0).expect("the pointer");
    for pressed in [true, false] {
        driver.pointer_button(1, pressed).expect("the button");
    }
    driver.pump(SETTLE);
    assert!(first.is_active(), "focus() presented the window");

    // With no input behind it, as from the status menu, and after the user
    // went to another window: the click above is then older than the last
    // focus change, and a request dated with it would be ignored.
    driver.activate_window(second_id);
    driver.pump(SETTLE);
    assert!(second.is_active() && !first.is_active());
    handles.borrow()[0].focus();
    driver.flush();
    driver.pump(SETTLE);
    assert!(first.is_active(), "focus() without input did");
}

fn status_a_disabled_menu_item_cannot_be_chosen_until_enabled() {
    let _watcher = Watcher::start();
    let later = Rc::new(Cell::new(0));
    // Owned by no scope: it outlives the item's effect runs.
    let enabled = signal(false);
    let l = later.clone();
    let mut driver = boot(status_app(move || {
        let l = l.clone();
        StatusItem::new("Menu").menu(
            Menu::new("Status")
                .item(MenuItem::new("Later", move || l.set(l.get() + 1)).enabled(enabled)),
        )
    }));
    driver
        .choose_status_menu_item(ITEM, "Later")
        .expect("choose");
    assert_eq!(later.get(), 0, "disabled");
    ui_now(&mut driver, move || enabled.set(true));
    driver.pump(SETTLE);
    driver
        .choose_status_menu_item(ITEM, "Later")
        .expect("choose");
    assert_eq!(later.get(), 1, "enabled by SetMenuItemState");
}

fn status_a_rebuilt_item_keeps_its_name_and_a_removed_one_leaves_the_bus() {
    let _watcher = Watcher::start();
    let title = signal(String::from("One"));
    let mut driver = boot(status_app(move || StatusItem::new(title.get())));
    let name = item_name(&mut driver);
    ui_now(&mut driver, move || title.set("Two".into()));
    driver.pump(SETTLE);
    assert_eq!(
        item_name(&mut driver),
        name,
        "the same item, updated in place"
    );
    assert_eq!(
        property(&mut driver, "Title").get::<String>().as_deref(),
        Some("Two")
    );
    drop(driver);
    let start = Instant::now();
    while name_has_owner(&name) && start.elapsed() < Duration::from_secs(3) {
        glib::MainContext::default().iteration(false);
    }
    assert!(!name_has_owner(&name), "the item left the bus with the app");
}

/// A popover shown from a status item's click, which has no window, is
/// the item's own small window (phase 5b-7; `status_popover.rs` tests its
/// placement and dismissal): the handle is open, the window shows the
/// content, and the app runs on.
fn status_a_windowless_popover_from_a_status_item_opens_its_own_window() {
    let _watcher = Watcher::start();
    let shown = Rc::new(Cell::new(None::<bool>));
    let s = shown.clone();
    let app = App::new()
        .activation_policy(ActivationPolicy::Accessory)
        .quit_on_last_window_closed(false)
        .status_item(move || {
            let s = s.clone();
            StatusItem::new("Appliance").on_click(move |_| {
                let handle = Popover::new(|| Text::new("Details").into()).show();
                s.set(Some(handle.is_open()));
            })
        });
    let mut driver = boot(app);
    driver
        .click_status_item(ITEM, PointerButton::Primary)
        .expect("click");
    driver.pump(SETTLE);
    assert_eq!(shown.get(), Some(true), "an open handle");
    let window = driver.window(WindowId(1)).expect("the popover's window");
    assert_eq!(window.title().as_deref(), Some("Appliance"));
    assert!(find_text(&driver, "Details").is_some(), "its content");
    assert!(!driver.is_quit());
}

/// The production loop: an app with no window and only a status item
/// runs until its menu's Quit asks to quit (`request_quit`), driven by a
/// host over D-Bus from inside the loop.
fn status_a_status_item_app_stays_running_and_quits_from_its_menu() {
    let watcher = Watcher::start();
    std::env::set_var("ALUMINIUM_SMOKE_MS", "15000");
    let steps: Rc<RefCell<Vec<String>>> = Rc::default();
    let s = steps.clone();
    let app = App::new()
        .quit_on_last_window_closed(false)
        .activation_policy(ActivationPolicy::Accessory)
        .status_item(move || {
            StatusItem::new("Tray only").menu(Menu::new("Tray").item(MenuItem::new(
                "Quit Tray",
                || {
                    aluminium_core::runtime::request_quit();
                },
            )))
        })
        .on_start(move |_| {
            // The host, from inside the loop: wait for the item, check
            // the app is still running after a while, then choose Quit.
            let s = s.clone();
            let started = Instant::now();
            glib::timeout_add_local(Duration::from_millis(100), move || {
                let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
                if !name_has_owner(&name) || started.elapsed() < Duration::from_millis(800) {
                    return glib::ControlFlow::Continue;
                }
                s.borrow_mut().push("running".into());
                let s = s.clone();
                let host = gtk4::gio::bus_get_sync(
                    gtk4::gio::BusType::Session,
                    None::<&gtk4::gio::Cancellable>,
                )
                .expect("bus");
                let host2 = host.clone();
                let name2 = name.clone();
                host.call(
                    Some(&name),
                    "/MenuBar",
                    "com.canonical.dbusmenu",
                    "GetLayout",
                    Some(&(0i32, -1i32, Vec::<String>::new()).to_variant()),
                    None,
                    gtk4::gio::DBusCallFlags::NONE,
                    5000,
                    None::<&gtk4::gio::Cancellable>,
                    move |layout| {
                        // No panics in a GIO callback (they abort): record
                        // what went wrong for the asserts after the loop.
                        let layout = match layout {
                            Ok(layout) => layout,
                            Err(e) => return s.borrow_mut().push(format!("GetLayout failed: {e}")),
                        };
                        let Some(id) = find_label(&layout.child_value(1), "Quit Tray") else {
                            return s.borrow_mut().push(format!("no Quit item in {layout}"));
                        };
                        s.borrow_mut().push(format!("quit item {id}"));
                        host2.call(
                            Some(&name2),
                            "/MenuBar",
                            "com.canonical.dbusmenu",
                            "Event",
                            Some(&glib::Variant::tuple_from_iter([
                                id.to_variant(),
                                "clicked".to_variant(),
                                glib::Variant::from_variant(&"".to_variant()),
                                0u32.to_variant(),
                            ])),
                            None,
                            gtk4::gio::DBusCallFlags::NONE,
                            5000,
                            None::<&gtk4::gio::Cancellable>,
                            |_| {},
                        );
                    },
                );
                glib::ControlFlow::Break
            });
        });
    let started = Instant::now();
    let result = app.run_with(GtkBackend::new().application_id("dev.aluminium.NativeTests"));
    std::env::remove_var("ALUMINIUM_SMOKE_MS");
    assert!(result.is_ok(), "{result:?}");
    assert!(
        started.elapsed() < Duration::from_secs(14),
        "quit from the menu, not the smoke timer"
    );
    let steps = steps.borrow();
    assert_eq!(
        steps.first().map(String::as_str),
        Some("running"),
        "{steps:?}"
    );
    assert!(
        steps.iter().any(|s| s.starts_with("quit item")),
        "{steps:?}"
    );
    assert!(
        watcher
            .registered()
            .iter()
            .any(|r| r.starts_with("org.kde.StatusNotifierItem-")),
        "{:?}",
        watcher.registered()
    );
}

fn find_label(node: &glib::Variant, title: &str) -> Option<i32> {
    let id = node.child_value(0).get::<i32>()?;
    let label = glib::VariantDict::new(Some(&node.child_value(1)))
        .lookup::<String>("label")
        .ok()
        .flatten();
    if label.as_deref() == Some(title) {
        return Some(id);
    }
    let children = node.child_value(2);
    (0..children.n_children())
        .find_map(|i| find_label(&children.child_value(i).as_variant()?, title))
}

// ---- quit requests, clipboard, URLs ---------------------------------------

fn quit_a_quit_request_honours_a_window_veto() {
    let asked = Rc::new(Cell::new(0));
    let a = asked.clone();
    let app = App::new().window(Window::new("Unsaved", move || {
        let a = a.clone();
        on_close_requested(move || {
            a.set(a.get() + 1);
            CloseDecision::Cancel
        });
        Text::new("unsaved").into()
    }));
    let mut driver = boot(app);
    assert!(driver.capabilities().quit_requests);
    assert_eq!(driver.simulate_quit_request(), Ok(false), "refused");
    assert_eq!(asked.get(), 1);
    assert!(driver.window(W).is_some(), "the window stays");
    assert!(driver
        .events()
        .iter()
        .any(|e| matches!(e, Event::QuitRequested)));
    assert!(
        !driver
            .events()
            .iter()
            .any(|e| matches!(e, Event::WindowCloseRequested { .. })),
        "QuitRequested, not the per-window sequence"
    );
}

fn quit_a_quit_request_quits_an_app_that_runs_without_windows() {
    let app = App::new()
        .quit_on_last_window_closed(false)
        .window(Window::new("Closable", || Text::new("x").into()));
    let mut driver = boot(app);
    driver.request_close(W);
    driver.pump(SETTLE);
    assert!(
        driver.window(W).is_none() && !driver.is_quit(),
        "running with no windows"
    );
    assert_eq!(driver.simulate_quit_request(), Ok(true));
}

fn quit_the_status_menu_quit_item_quits_through_the_core() {
    let _watcher = Watcher::start();
    let asked = Rc::new(Cell::new(0));
    let a = asked.clone();
    let app = App::new()
        .window(Window::new("Doc", move || {
            let a = a.clone();
            on_close_requested(move || {
                a.set(a.get() + 1);
                CloseDecision::Close
            });
            Text::new("doc").into()
        }))
        .status_item(|| {
            StatusItem::new("Tray").menu(Menu::new("Tray").item(MenuItem::role(MenuRole::Quit)))
        });
    let mut driver = boot(app);
    driver
        .choose_status_menu_item(ITEM, "Quit")
        .expect("choose Quit");
    driver.pump(SETTLE);
    assert_eq!(asked.get(), 1, "the window was asked");
    assert!(driver.is_quit(), "and the app quit");
}

fn services_clipboard_text_goes_to_the_drivers_slot_and_the_production_path_writes_gdk() {
    let app = App::new().window(Window::new("Copy", || {
        Button::new("Copy")
            .on_click(|| {
                set_clipboard_text("aluminium gtk");
            })
            .into()
    }));
    let mut driver = boot(app);
    assert!(driver.capabilities().clipboard_write);
    let copy = find_text(&driver, "Copy").expect("button");
    // The display's clipboard is touched only on the harness's own Xvfb,
    // where it is nobody's.
    let private = crate::harness::private_display();
    let display = gtk4::gdk::Display::default().expect("display");
    let read_display = |driver: &mut GtkTestDriver| {
        let read = Rc::new(RefCell::new(None::<String>));
        let r = read.clone();
        display
            .clipboard()
            .read_text_async(None::<&gtk4::gio::Cancellable>, move |t| {
                r.replace(Some(
                    t.ok().flatten().map(|s| s.to_string()).unwrap_or_default(),
                ));
            });
        pump_until(driver, Duration::from_secs(2), |_| read.borrow().is_some());
        read.take()
    };
    if private {
        display.clipboard().set_text("before");
    }
    click(&mut driver, copy);
    assert_eq!(driver.clipboard_text(), Ok(Some("aluminium gtk".into())));
    if !private {
        println!("    (not the harness's own display: the GDK clipboard write is not exercised)");
        return;
    }
    assert_eq!(
        read_display(&mut driver).as_deref(),
        Some("before"),
        "the stub kept it off the display"
    );
    // What production does at the boundary: GDK's clipboard.
    driver.use_real_services();
    click(&mut driver, copy);
    assert_eq!(read_display(&mut driver).as_deref(), Some("aluminium gtk"));
}

fn services_open_url_is_recorded_not_opened() {
    let app = App::new().window(Window::new("Open", || {
        Button::new("Open")
            .on_click(|| {
                open_url("https://example.invalid/aluminium");
            })
            .into()
    }));
    let mut driver = boot(app);
    assert!(driver.capabilities().open_url);
    let open = find_text(&driver, "Open").expect("button");
    click(&mut driver, open);
    assert_eq!(driver.opened_urls(), ["https://example.invalid/aluminium"]);
}

// ---- popovers -------------------------------------------------------------

fn popover_app(edge: Edge, dismissed: Rc<Cell<u32>>, at_bottom: bool) -> App {
    App::new().window(
        Window::new("Popover", move || {
            let anchor = FocusHandle::new();
            let a = anchor.clone();
            let dismissed = dismissed.clone();
            let button = Button::new("Info").focus_handle(&anchor).on_click(move || {
                let dismissed = dismissed.clone();
                Popover::new(|| Text::new("Details").into())
                    .anchor(&a)
                    .edge(edge)
                    .on_dismiss(move || dismissed.set(dismissed.get() + 1))
                    .show();
            });
            let column = Column::new().padding(20.0);
            if at_bottom {
                column.child(Spacer::new()).child(button).into()
            } else {
                column.child(button).child(Spacer::new()).into()
            }
        })
        .size(400.0, 300.0),
    )
}

/// Where `id` is in the window's content, in points: frames inside an
/// overlay or surface are relative to it, so this measures the native
/// widget against the root canvas (the first widget) instead.
fn window_frame(driver: &GtkTestDriver, id: WidgetId) -> aluminium_core::protocol::Rect {
    let window = driver.window(W).expect("window").upcast::<gtk4::Widget>();
    let bounds = |id: WidgetId| {
        let widget = driver.native_widget(id).expect("widget");
        widget.compute_bounds(&window).expect("bounds")
    };
    let root = driver.widgets().first().map(|(w, _)| *w).expect("a root");
    let (rb, rf) = (bounds(root), driver.frame(root).expect("root frame"));
    let b = bounds(id);
    aluminium_core::protocol::Rect::new(
        b.x() - (rb.x() - rf.x),
        b.y() - (rb.y() - rf.y),
        b.width(),
        b.height(),
    )
}

fn details(driver: &GtkTestDriver) -> Option<WidgetId> {
    find_text(driver, "Details")
}

fn popover_shows_on_its_preferred_edge_and_a_click_outside_dismisses_it() {
    let dismissed = Rc::new(Cell::new(0));
    let mut driver = boot(popover_app(Edge::Bottom, dismissed.clone(), false));
    let info = find_text(&driver, "Info").expect("Info");
    click(&mut driver, info);
    let a = window_frame(&driver, info);
    let d = window_frame(&driver, details(&driver).expect("popover shown"));
    assert!(d.y >= a.y + a.height, "{d:?} below the anchor {a:?}");
    // The panel's surface has libadwaita's popover look where it is on.
    if driver.capabilities().surface_roles {
        let panel = driver.widgets().into_iter().map(|(id, _)| id).find(|&id| {
            driver
                .native_widget(id)
                .is_some_and(|w| gtk4::prelude::WidgetExt::has_css_class(&w, "alu-role-popover"))
        });
        assert!(panel.is_some(), "a popover-role surface");
    }
    click_at(&mut driver, 300.0, 240.0);
    assert!(details(&driver).is_none(), "dismissed by the click outside");
    assert_eq!(dismissed.get(), 1);
    // The scrim went with it: the anchor takes clicks again.
    click_at(&mut driver, a.x + 4.0, a.y + 4.0);
    assert!(details(&driver).is_some(), "the anchor opened it again");
    key(&mut driver, Key::Escape);
    assert!(details(&driver).is_none());
    assert_eq!(dismissed.get(), 2, "Escape dismissed it once");
}

/// The label lets the press through, and the panel takes it: it is not one
/// on the scrim beneath.
fn popover_a_press_in_it_beside_its_controls_leaves_it_open() {
    let dismissed = Rc::new(Cell::new(0));
    let mut driver = boot(popover_app(Edge::Bottom, dismissed.clone(), false));
    let info = find_text(&driver, "Info").expect("Info");
    click(&mut driver, info);
    let d = window_frame(&driver, details(&driver).expect("popover shown"));
    // On the label, and on the panel's padding.
    for (x, y) in [(d.x + 5.0, d.y + 5.0), (d.x - 4.0, d.y - 4.0)] {
        click_at(&mut driver, x, y);
        assert!(details(&driver).is_some(), "pressed at {x},{y}");
    }
    assert_eq!(dismissed.get(), 0);
    click_at(&mut driver, 300.0, 240.0);
    assert_eq!(dismissed.get(), 1);
}

/// The shadow shows on every side of a shown popover, the anchor's side
/// included: none of the overlay's layers cuts it off.
fn popover_has_its_shadow_on_every_side() {
    let mut driver = boot(popover_app(Edge::Bottom, Rc::default(), false));
    if !driver.capabilities().surface_roles {
        return;
    }
    let before = driver.capture(W).expect("a capture");
    let info = find_text(&driver, "Info").expect("Info");
    click(&mut driver, info);
    // The content is 12 points in from the panel's edges.
    let text = window_frame(&driver, details(&driver).expect("popover shown"));
    let after = driver.capture(W).expect("a capture");
    let changed = |x: f32, y: f32| {
        let at = (x.round() as usize, y.round() as usize);
        before.pixel(at.0, at.1) != after.pixel(at.0, at.1)
    };
    let (left, top) = (text.x - 12.0, text.y - 12.0);
    let (right, bottom) = (text.x + text.width + 12.0, text.y + text.height + 12.0);
    // Clear of the anchor, which covers part of the near side.
    let (x, y) = (right - 16.0, (top + bottom) / 2.0);
    let sides = [
        ("near", changed(x, top - 3.0)),
        ("far", changed(x, bottom + 3.0)),
        ("leading", changed(left - 3.0, y)),
        ("trailing", changed(right + 3.0, y)),
    ];
    assert!(sides.iter().all(|(_, shadow)| *shadow), "{sides:?}");
}

/// The window's content, in points (a test display has scale 1).
fn content_size(driver: &GtkTestDriver) -> (f32, f32) {
    let c = driver.capture(W).expect("a capture");
    (c.width as f32, c.height as f32)
}

/// The popover-role surface in the window's content, hairline and shadow
/// left out.
fn panel_frame(driver: &GtkTestDriver) -> aluminium_core::protocol::Rect {
    // 12 points of padding round the content.
    let content = window_frame(driver, details(driver).expect("popover shown"));
    aluminium_core::protocol::Rect::new(
        content.x - 12.0,
        content.y - 12.0,
        content.width + 24.0,
        content.height + 24.0,
    )
}

/// An anchor against each edge of the window, its popover asked for on that
/// side: it flips to the other, and stays inside the window, with its
/// margin, through a resize both ways.
fn popover_stays_in_the_window_at_every_edge() {
    const MARGIN: f32 = 8.0;
    for edge in [Edge::Top, Edge::Bottom, Edge::Leading, Edge::Trailing] {
        let mut driver = boot(
            App::new().window(
                Window::new("Popover", move || {
                    let anchor = FocusHandle::new();
                    let a = anchor.clone();
                    let open = move || {
                        Popover::new(|| Text::new("Details").into())
                            .anchor(&a)
                            .edge(edge)
                            .show();
                    };
                    let button = Button::new("Info").focus_handle(&anchor).on_click(open);
                    // In the middle of its edge.
                    let across = |v: View| Row::new().child(Spacer::new()).child(v);
                    let column = Column::new().grow();
                    match edge {
                        Edge::Top => column.child(across(button.into()).child(Spacer::new())),
                        Edge::Bottom => column
                            .child(Spacer::new())
                            .child(across(button.into()).child(Spacer::new())),
                        Edge::Leading => column
                            .child(Spacer::new())
                            .child(Row::new().child(button).child(Spacer::new()))
                            .child(Spacer::new()),
                        Edge::Trailing => column
                            .child(Spacer::new())
                            .child(across(button.into()))
                            .child(Spacer::new()),
                        other => panic!("{other:?}"),
                    }
                    .into()
                })
                .size(400.0, 300.0),
            ),
        );
        let info = find_text(&driver, "Info").expect("Info");
        click(&mut driver, info);
        for (width, height) in [(400.0, 300.0), (640.0, 480.0), (300.0, 220.0)] {
            driver.resize_window(W, width, height).expect("resize");
            driver.pump(Duration::from_millis(600));
            assert_eq!(content_size(&driver), (width, height), "{edge:?}");
            let (a, p) = (window_frame(&driver, info), panel_frame(&driver));
            let at = format!("{edge:?} at {width}x{height}: {p:?}, its anchor {a:?}");
            assert!(
                match edge {
                    Edge::Top => p.y >= a.y + a.height,
                    Edge::Bottom => p.y + p.height <= a.y,
                    Edge::Leading => p.x >= a.x + a.width,
                    Edge::Trailing => p.x + p.width <= a.x,
                    _ => false,
                },
                "flipped, {at}"
            );
            assert!(
                p.x >= MARGIN
                    && p.y >= MARGIN
                    && p.x + p.width <= width - MARGIN
                    && p.y + p.height <= height - MARGIN,
                "inside, {at}"
            );
        }
    }
}

/// A popover that has no room in its window (an overlay cannot reach past
/// the edge, as a `GtkPopover` can): the window keeps its size, the popover
/// keeps its near corner in view, and a click outside and Escape both still
/// dismiss it.
fn popover_larger_than_its_window_neither_grows_it_nor_sticks() {
    let dismissed = Rc::new(Cell::new(0));
    let count = dismissed.clone();
    let mut driver = boot(
        App::new().window(
            Window::new("Small", move || {
                let anchor = FocusHandle::new();
                let (a, count) = (anchor.clone(), count.clone());
                let open = move || {
                    let count = count.clone();
                    let big = || {
                        Surface::new()
                            .width(500.0)
                            .height(400.0)
                            .child(Text::new("Details"))
                            .into()
                    };
                    Popover::new(big)
                        .anchor(&a)
                        .on_dismiss(move || count.set(count.get() + 1))
                        .show();
                };
                Column::new()
                    .padding(20.0)
                    .child(
                        Row::new()
                            .child(Button::new("Info").focus_handle(&anchor).on_click(open))
                            .child(Spacer::new()),
                    )
                    .into()
            })
            .size(260.0, 200.0),
        ),
    );
    let info = find_text(&driver, "Info").expect("Info");
    let size = content_size(&driver);
    for (n, by_key) in [(1, false), (2, true)] {
        click(&mut driver, info);
        let p = panel_frame(&driver);
        assert_eq!(content_size(&driver), size, "the window keeps its size");
        let a = window_frame(&driver, info);
        assert!(
            (0.0..=a.x).contains(&p.x) && p.y >= a.y + a.height && p.y < size.1,
            "{p:?} below {a:?}"
        );
        if by_key {
            key(&mut driver, Key::Escape);
        } else {
            click_at(&mut driver, a.x + a.width + 20.0, a.y + 4.0);
        }
        assert!(details(&driver).is_none(), "dismissed ({n})");
        assert_eq!(dismissed.get(), n);
    }
}

/// Tab goes into the popover's controls. Once it goes, the focus goes back
/// to its anchor, as GTK's own popover gives it back to what had it before
/// (the core does it, for every backend, since phase 5b-7), and Tab goes on
/// from there.
fn popover_takes_the_focus_in_and_gives_it_back_to_its_anchor() {
    let mut driver = boot(
        App::new().window(
            Window::new("Focus", || {
                let anchor = FocusHandle::new();
                let a = anchor.clone();
                let open = move || {
                    Popover::new(|| TextInput::new().width(120.0).into())
                        .anchor(&a)
                        .show();
                };
                Column::new()
                    .padding(20.0)
                    .child(Button::new("Other"))
                    .child(Button::new("Edit").focus_handle(&anchor).on_click(open))
                    .into()
            })
            .size(400.0, 300.0),
        ),
    );
    let edit = find_text(&driver, "Edit").expect("Edit");
    driver.perform(edit, NativeAction::Focus);
    driver.pump(SETTLE);
    key(&mut driver, Key::Space);
    let field = only(&driver, WidgetKind::TextInput);
    key(&mut driver, Key::Tab);
    assert_eq!(driver.focused(), Some(field), "Tab goes to its field");
    driver.type_text(W, "hi");
    driver.pump(SETTLE);
    let typed = driver.snapshot(field).and_then(|s| s.text);
    assert_eq!(typed.as_deref(), Some("hi"));
    key(&mut driver, Key::Escape);
    assert_eq!(driver.focused(), Some(edit), "back to its anchor");
    let other = find_text(&driver, "Other").expect("Other");
    key(&mut driver, Key::Tab);
    assert_eq!(driver.focused(), Some(other), "Tab goes on from it");
}

/// A drop-down in a popover opens its list (a popup of GTK's own) above it.
/// Escape closes the list alone, and choosing an item leaves the popover.
fn popover_a_drop_down_in_it_opens_and_closes_by_itself() {
    let dismissed = Rc::new(Cell::new(0));
    let chosen = Rc::new(RefCell::new(Vec::new()));
    let (count, choose) = (dismissed.clone(), chosen.clone());
    let mut driver = boot(
        App::new().window(
            Window::new("Choice", move || {
                let (count, choose) = (count.clone(), choose.clone());
                let open = move || {
                    let (count, choose) = (count.clone(), choose.clone());
                    let choice = move || {
                        let choose = choose.clone();
                        Select::new(["One", "Two", "Three"])
                            .selected(|| 0)
                            .on_select(move |i| choose.borrow_mut().push(i))
                            .width(120.0)
                            .into()
                    };
                    Popover::new(choice)
                        .on_dismiss(move || count.set(count.get() + 1))
                        .show();
                };
                Column::new()
                    .child(Button::new("Open").on_click(open))
                    .into()
            })
            .size(400.0, 300.0),
        ),
    );
    let open = find_text(&driver, "Open").expect("Open");
    click(&mut driver, open);
    let select = only(&driver, WidgetKind::Select);
    let native = driver.native_widget(select).expect("the drop-down");
    fn list(widget: &gtk4::Widget) -> Option<gtk4::Widget> {
        if widget.is::<gtk4::Popover>() {
            return Some(widget.clone());
        }
        std::iter::successors(widget.first_child(), |w| w.next_sibling()).find_map(|w| list(&w))
    }
    let list = list(&native).expect("its list");
    let at = window_frame(&driver, select);
    let (x, y) = (at.x + at.width / 2.0, at.y + at.height / 2.0);
    click_at(&mut driver, x, y);
    assert!(pump_until(&mut driver, Duration::from_secs(2), |_| list.is_mapped()));
    key(&mut driver, Key::Escape);
    assert!(pump_until(&mut driver, Duration::from_secs(2), |_| !list.is_mapped()));
    assert_eq!(dismissed.get(), 0, "Escape closed the list alone");
    click_at(&mut driver, x, y);
    assert!(pump_until(&mut driver, Duration::from_secs(2), |_| list.is_mapped()));
    key(&mut driver, Key::ArrowDown);
    key(&mut driver, Key::Enter);
    assert!(pump_until(&mut driver, Duration::from_secs(2), |_| !list.is_mapped()));
    assert_eq!(*chosen.borrow(), [1]);
    assert_eq!(dismissed.get(), 0, "the popover is still open");
    key(&mut driver, Key::Escape);
    assert_eq!(dismissed.get(), 1, "now Escape is the popover's");
}

fn popover_without_room_below_flips_above_its_anchor() {
    let mut driver = boot(popover_app(Edge::Bottom, Rc::default(), true));
    let info = find_text(&driver, "Info").expect("Info");
    click(&mut driver, info);
    let a = window_frame(&driver, info);
    let d = window_frame(&driver, details(&driver).expect("popover shown"));
    assert!(d.y + d.height <= a.y, "{d:?} above the anchor {a:?}");
}

fn popover_escape_from_a_text_field_dismisses_it_once_and_nothing_else() {
    let (dismissed, cancelled) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (d, c) = (dismissed.clone(), cancelled.clone());
    let app = App::new().window(
        Window::new("Popover", move || {
            let anchor = FocusHandle::new();
            let a = anchor.clone();
            let (dismissed, cancelled) = (d.clone(), c.clone());
            Column::new()
                .padding(20.0)
                .child(Button::new("Edit").focus_handle(&anchor).on_click(move || {
                    let dismissed = dismissed.clone();
                    Popover::new(|| TextInput::new().into())
                        .anchor(&a)
                        .on_dismiss(move || dismissed.set(dismissed.get() + 1))
                        .show();
                }))
                .child(
                    Button::new("Cancel")
                        .role(ButtonRole::Cancel)
                        .on_click(move || cancelled.set(cancelled.get() + 1)),
                )
                .into()
        })
        .size(400.0, 300.0),
    );
    let mut driver = boot(app);
    let edit = find_text(&driver, "Edit").expect("Edit");
    click(&mut driver, edit);
    let field = only(&driver, WidgetKind::TextInput);
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    key(&mut driver, Key::Escape);
    assert!(
        driver
            .widgets()
            .iter()
            .all(|(_, k)| *k != WidgetKind::TextInput),
        "dismissed"
    );
    assert_eq!((dismissed.get(), cancelled.get()), (1, 0));
    key(&mut driver, Key::Escape);
    assert_eq!(
        (dismissed.get(), cancelled.get()),
        (1, 1),
        "then the window's"
    );
}

fn popover_return_clicks_an_enabled_default_role_surface_before_the_default_button() {
    let (surface, button) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (s, b) = (surface.clone(), button.clone());
    // The last of them: it never has Return.
    let later = Rc::new(Cell::new(0));
    let l = later.clone();
    let show = Rc::new(RefCell::new(None::<Signal<bool>>));
    let sh = show.clone();
    let app = App::new().window(
        Window::new("Roles", move || {
            let (s, b, l) = (s.clone(), b.clone(), l.clone());
            let shown = signal(true);
            *sh.borrow_mut() = Some(shown);
            Column::new()
                .padding(20.0)
                .child(
                    Surface::new()
                        .width(80.0)
                        .height(30.0)
                        .hidden(move || !shown.get())
                        .on_click(move || s.set(s.get() + 1))
                        .button_role(ButtonRole::Default),
                )
                .child(
                    Button::new("OK")
                        .role(ButtonRole::Default)
                        .on_click(move || b.set(b.get() + 1)),
                )
                .child(
                    Surface::new()
                        .width(70.0)
                        .height(30.0)
                        .on_click(move || l.set(l.get() + 1))
                        .button_role(ButtonRole::Default),
                )
                .into()
        })
        .size(300.0, 200.0),
    );
    let mut driver = boot(app);
    let target = driver
        .widgets()
        .into_iter()
        .map(|(id, _)| id)
        .find(|&id| {
            driver.snapshot(id).is_some_and(|s| {
                s.kind == WidgetKind::Surface && s.frame.width == 80.0 && s.frame.height == 30.0
            })
        })
        .expect("the clickable surface");
    key(&mut driver, Key::Enter);
    assert_eq!((surface.get(), button.get()), (1, 0), "the surface first");
    let sig = show.borrow().expect("signal");
    ui_now(&mut driver, move || sig.set(false));
    driver.pump(SETTLE);
    key(&mut driver, Key::Enter);
    assert_eq!(
        (surface.get(), button.get()),
        (1, 1),
        "a hidden surface is skipped"
    );
    // Shown again but disabled: skipped too.
    driver.apply_mutations(vec![
        Mutation::SetProp {
            id: target,
            prop: Prop::Hidden(false),
        },
        Mutation::SetProp {
            id: target,
            prop: Prop::Enabled(false),
        },
    ]);
    driver.pump(SETTLE);
    key(&mut driver, Key::Enter);
    assert_eq!(
        (surface.get(), button.get()),
        (1, 2),
        "a disabled surface is skipped"
    );
    assert_eq!(later.get(), 0, "the last one");
}

/// GNOME gives Return to a focused clickable surface; once disabled (with
/// GTK's focus still on it, as the surface stays sensitive) it is not
/// pressed, and the default button gets the key.
fn popover_a_focused_surface_disabled_while_focused_does_not_take_return() {
    let (surface, button) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (s, b) = (surface.clone(), button.clone());
    let app = App::new().window(
        Window::new("Focused", move || {
            let (s, b) = (s.clone(), b.clone());
            Column::new()
                .padding(20.0)
                .child(
                    Button::new("OK")
                        .role(ButtonRole::Default)
                        .on_click(move || b.set(b.get() + 1)),
                )
                .child(
                    Surface::new()
                        .width(80.0)
                        .height(30.0)
                        .focusable(true)
                        .on_click(move || s.set(s.get() + 1)),
                )
                .into()
        })
        .size(300.0, 200.0),
    );
    let mut driver = boot(app);
    let target = driver
        .widgets()
        .into_iter()
        .map(|(id, _)| id)
        .find(|&id| {
            driver.snapshot(id).is_some_and(|s| {
                s.kind == WidgetKind::Surface && s.frame.width == 80.0 && s.frame.height == 30.0
            })
        })
        .expect("the surface");
    driver.perform(target, NativeAction::Focus);
    driver.pump(SETTLE);
    key(&mut driver, Key::Enter);
    assert_eq!(
        (surface.get(), button.get()),
        (1, 0),
        "the focused surface took Return"
    );
    driver.apply_mutations(vec![Mutation::SetProp {
        id: target,
        prop: Prop::Enabled(false),
    }]);
    driver.pump(SETTLE);
    key(&mut driver, Key::Enter);
    assert_eq!(
        (surface.get(), button.get()),
        (1, 1),
        "disabled: the default button's"
    );
}

fn popover_an_open_popover_follows_its_anchor_when_the_window_resizes() {
    let app = App::new().window(
        Window::new("Resize", || {
            let anchor = FocusHandle::new();
            let a = anchor.clone();
            Row::new()
                .padding(20.0)
                .child(Spacer::new())
                .child(
                    Button::new("Right")
                        .focus_handle(&anchor)
                        .on_click(move || {
                            Popover::new(|| Text::new("Details").into())
                                .anchor(&a)
                                .edge(Edge::Bottom)
                                .show();
                        }),
                )
                .into()
        })
        .size(400.0, 300.0),
    );
    let mut driver = boot(app);
    let right = find_text(&driver, "Right").expect("Right");
    click(&mut driver, right);
    let before = window_frame(&driver, details(&driver).expect("shown"));
    driver.resize_window(W, 600.0, 300.0).expect("resize");
    driver.pump(Duration::from_millis(600));
    let anchor = window_frame(&driver, right);
    let after = window_frame(&driver, details(&driver).expect("still shown"));
    assert!(
        after.x > before.x + 100.0,
        "moved right with its anchor: {before:?} -> {after:?}"
    );
    assert!(after.y >= anchor.y + anchor.height, "still below it");
}

fn long_line() -> String {
    let mut line: String = (0..60).map(|n| format!("word{n:02} ")).collect();
    line.push('\n');
    line
}

fn log_without_wrap_a_long_line_is_wider_than_the_view_and_scrolls_sideways() {
    let mut log = open_log(|h| LogView::new(h).wrap(false), "");
    log.append(&long_line());
    let id = log.id;
    let wide = pump_until(&mut log.driver, Duration::from_secs(2), |d| {
        let (h, _, _) = d.log_horizontal(id).expect("a log");
        h.upper() > h.page_size() * 2.0
    });
    let (h, policy, mode) = log.driver.log_horizontal(id).expect("a log");
    assert_eq!(mode, gtk4::WrapMode::None);
    assert_eq!(policy, gtk4::PolicyType::Automatic, "scrolls sideways");
    assert!(
        wide,
        "the line is laid out on one line: {} wide in a {} viewport",
        h.upper(),
        h.page_size()
    );
    assert_eq!(log.counters().lines, 1);
}

fn log_by_default_a_long_line_wraps_at_the_views_width() {
    let mut log = open_log(LogView::new, "");
    log.append(&long_line());
    log.driver.pump(SETTLE);
    let (h, policy, mode) = log.driver.log_horizontal(log.id).expect("a log");
    assert_eq!(mode, gtk4::WrapMode::WordChar);
    assert_eq!(policy, gtk4::PolicyType::Never);
    assert!(
        h.upper() <= h.page_size() + 1.0,
        "{} wide in a {} viewport",
        h.upper(),
        h.page_size()
    );
}

/// GDK redraws at a lower priority than the core's wakes and timers, so a
/// backlog applied back to back would freeze the window until its end.
fn log_a_backlog_lets_redraw_priority_work_run_before_it_ends() {
    const TOTAL: usize = 4 * 1024 * 1024;
    let mut log = open_log(LogView::new, "");
    let view = log
        .driver
        .native_widget(log.id)
        .and_then(|w| gtk4::prelude::WidgetExt::first_child(&w))
        .and_then(|w| w.downcast::<gtk4::TextView>().ok())
        .expect("a text view");
    let sender = log.handle.sender();
    std::thread::spawn(move || sender.append("0123456789abcde\n".repeat(TOTAL / 16)))
        .join()
        .unwrap();
    // What the log showed the first time this ran after a batch.
    let seen = Rc::new(Cell::new(0));
    let s = seen.clone();
    let redraw = gtk4::glib::Priority::from(gtk4::gdk::PRIORITY_REDRAW as i32);
    gtk4::glib::idle_add_local_full(redraw, move || {
        s.set(view.buffer().char_count() as usize);
        if s.get() > 0 {
            gtk4::glib::ControlFlow::Break
        } else {
            gtk4::glib::ControlFlow::Continue
        }
    });
    let id = log.id;
    let done = pump_until(&mut log.driver, Duration::from_secs(20), |d| {
        d.log_counters(id).expect("a log").inserted == TOTAL
    });
    assert!(done, "{} of {TOTAL} arrived", log.counters().inserted);
    assert!(
        (1..TOTAL).contains(&seen.get()),
        "redraw-priority work first ran with {} of {TOTAL} shown",
        seen.get()
    );
}

/// A producer that always has a little more to say (each post appends a
/// line, well under the log's batch, and posts the next) keeps a wake
/// pending for good. The window is still drawn, every few wakes.
fn log_a_steady_producer_lets_the_window_draw() {
    let mut log = open_log(LogView::new, "");
    log.driver.pump(SETTLE);
    let widget = log.driver.native_widget(log.id).expect("a log");
    let frames = Rc::new(Cell::new(0u32));
    let f = frames.clone();
    widget
        .frame_clock()
        .expect("a realized window")
        .connect_after_paint(move |_| f.set(f.get() + 1));
    let (wakes, stop) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    struct Producer {
        handle: aluminium_core::UiHandle,
        sender: aluminium_core::view::LogSender,
        wakes: Arc<AtomicUsize>,
        stop: Arc<AtomicBool>,
    }
    fn produce(p: Producer) {
        if p.stop.load(Ordering::SeqCst) {
            return;
        }
        p.wakes.fetch_add(1, Ordering::SeqCst);
        p.sender.append("a line of output\n");
        let handle = p.handle.clone();
        let _ = handle.run_on_ui(move || produce(p));
    }
    let producer = Producer {
        handle: log.driver.core().handle(),
        sender: log.handle.sender(),
        wakes: wakes.clone(),
        stop: stop.clone(),
    };
    std::thread::spawn(move || produce(producer))
        .join()
        .unwrap();
    log.driver.pump(Duration::from_secs(1));
    let (drawn, posts) = (frames.get(), wakes.load(Ordering::SeqCst));
    stop.store(true, Ordering::SeqCst);
    log.driver.pump(SETTLE);
    println!("{drawn} frames in {posts} posts");
    assert!(posts > 100, "the producer kept producing: {posts}");
    assert!(drawn >= 10, "{drawn} frames drawn in 1 s of {posts} posts");
}

/// A source that is always ready at GDK's redraw priority (a window that
/// redraws without end) holds no posted work back for good: ten callbacks
/// posted from another thread all run, in order.
fn wake_every_post_runs_behind_a_redraw_that_never_ends() {
    let mut driver = boot(App::new().window(Window::new("Busy", || Text::new("busy").into())));
    let busy = glib::idle_add_local_full(glib::Priority::from(120), || glib::ControlFlow::Continue);
    // One post at a time, each from another thread, each its own wake.
    let ran = Arc::new(std::sync::Mutex::new(Vec::new()));
    let handle = driver.core().handle();
    for n in 0..10 {
        let (r, handle) = (ran.clone(), handle.clone());
        std::thread::spawn(move || handle.run_on_ui(move || r.lock().unwrap().push(n)))
            .join()
            .unwrap()
            .expect("posted");
        let deadline = Instant::now() + Duration::from_secs(2);
        while ran.lock().unwrap().len() <= n && Instant::now() < deadline {
            glib::MainContext::default().iteration(false);
        }
    }
    busy.remove();
    let ran = ran.lock().unwrap().clone();
    assert_eq!(ran, (0..10).collect::<Vec<_>>(), "every post ran, in order");
    driver.pump(SETTLE);
}

/// Following the tail moves the view down only, and a trim while the user
/// reads further up keeps their column too.
fn log_following_and_trimming_keep_the_horizontal_offset_the_user_chose() {
    let mut log = open_log(|h| LogView::new(h).wrap(false).max_lines(100), "");
    log.append(&long_line().repeat(100));
    log.driver.pump(SETTLE);
    let (h, _, _) = log.driver.log_horizontal(log.id).expect("a log");
    h.set_value(150.0);
    log.driver.pump(SETTLE);
    for n in 0..3 {
        log.append(&long_line());
        log.driver.pump(SETTLE);
        assert_eq!(h.value(), 150.0, "append {n} kept the column");
        assert!(log.counters().at_end, "append {n} followed");
    }
    let at = log.middle();
    log.driver.wheel(W, at, true, 8).expect("wheel");
    log.driver.pump(SETTLE);
    assert!(!log.counters().at_end, "scrolled up");
    log.append(&long_line());
    log.driver.pump(SETTLE);
    assert!(!log.counters().at_end, "not pulled back down");
    assert_eq!(h.value(), 150.0, "the trim kept the column");
}

/// Text sent before the view is mounted, then the view mounted in a
/// window that is already open: it opens at the end and follows.
fn log_a_log_mounted_in_an_open_window_follows_its_held_text() {
    for wrap in [true, false] {
        let handle = LogHandle::new();
        let sender = handle.sender();
        let show: Rc<Cell<Option<Signal<bool>>>> = Rc::default();
        let s = show.clone();
        let app = App::new().window(
            Window::new("Log", move || {
                let visible = signal(false);
                s.set(Some(visible));
                let h = handle.clone();
                Column::new()
                    .child(Dyn::new(move || {
                        if visible.get() {
                            LogView::new(&h).wrap(wrap).height(200.0).into()
                        } else {
                            Text::new("hidden").into()
                        }
                    }))
                    .into()
            })
            .size(400.0, 300.0),
        );
        let mut driver = boot(app);
        sender.append(numbered(0, 100));
        let visible = show.get().expect("built");
        ui_now(&mut driver, move || visible.set(true));
        driver.pump(SETTLE);
        let id = only(&driver, WidgetKind::LogView);
        let counters = driver.log_counters(id).expect("a log");
        assert_eq!(counters.lines, 100);
        assert!(counters.at_end, "opened at the end (wrap {wrap})");
        sender.append(numbered(100, 120));
        driver.pump(SETTLE);
        let counters = driver.log_counters(id).expect("a log");
        assert_eq!(counters.lines, 120);
        assert!(counters.at_end, "and follows (wrap {wrap})");
    }
}
