//! Reference behaviour for WS-1 Phase D: window styles and insets,
//! toolbars, split views, icons and surface roles, text weight and line
//! height, web views, log views, status items, the activation policy,
//! reopen, quitting, the clipboard and opening URLs.

use super::{expect_kind, unreferenced_variant, FakeWidget, HeadlessUi};
use crate::inspect::{
    AlertResponse, BackendTestDriver, DriverResult, PointerPress, SnapshotFields, WindowSnapshot,
};
use crate::protocol::*;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::time::Duration;

/// The insets headless reports for a `FullSizeContent` window until a test
/// sets others with [`HeadlessUi::set_window_insets`]: a macOS-style
/// 28-point title bar. Leading is 0: the window buttons sit in the title
/// bar, above the content area, so a Mac app's content is not pushed
/// right of them (insets cover the content area only).
pub const HEADLESS_TITLEBAR_INSETS: WindowInsets = WindowInsets::new(28.0, 0.0, 0.0);

/// Phase D state of a fake widget.
#[derive(Clone, Debug, Default)]
pub struct WidgetChrome {
    /// `Prop::FontWeight`; `None` until sent (then `Bold` decides).
    pub font_weight: Option<FontWeight>,
    pub line_height: Option<f32>,
    pub icon: Option<Icon>,
    pub surface_role: Option<SurfaceRole>,
    pub split_panes: Vec<SplitPane>,
    pub split_autosave: String,
    /// A web view's `Url` as last set by the app.
    pub url: String,
    /// The page a web view shows: the app's `Url`, or where an allowed
    /// navigation went.
    pub current_url: String,
    pub page_title: String,
    /// `Prop::ScrollBars` of a scroll view or text area (`Auto` until
    /// sent).
    pub scroll_bars: crate::protocol::ScrollBars,
    /// `Prop::TextTabKey` of a text area (`MovesFocus` until sent).
    pub tab_key: crate::protocol::TextTabKey,
    /// `Prop::MaxRestarts`; `None` until sent (then the default).
    pub max_restarts: Option<u32>,
    /// A web view shows no page: its process ended more often than it may
    /// start again.
    pub page_lost: bool,
    /// How often a web view loaded its page again (`ReloadWebView`).
    pub reloads: u32,
    /// The address whose load failed last, which a reload loads again;
    /// `None` once a page loads.
    pub failed_url: Option<String>,
    /// How many load failures a web view reported.
    pub failures: u32,
    /// Restarts in a row, and the clock at the last one.
    restarts: (u32, u64),
    /// Messages that reached a page, in order.
    pub posted_messages: Vec<String>,
    /// Those still waiting for one.
    pub(super) messages: WebMessages,
    /// A log view's line cap (0: none).
    pub max_lines: u32,
    pub follow_tail: bool,
    pub a11y_selected: bool,
    pub a11y_required: bool,
    /// A surface behind its overlapping later siblings (`Prop::Backdrop`).
    pub backdrop: bool,
    /// A modal surface (`Prop::Modal`).
    pub modal: bool,
    /// Whether the surface has a focus ring (`Prop::FocusRing`).
    pub focus_ring: crate::protocol::FocusRingVisibility,
    /// What the toolbar does behind it (`Prop::ModalToolbar`).
    pub modal_toolbar: crate::protocol::ModalToolbar,
    /// A themed text field's chrome (`Prop::FieldChrome`).
    pub field_chrome: bool,
    /// A plain editor with no field box (`Prop::Borderless`).
    pub borderless: bool,
}

/// The app's messages waiting for the page at a web view's `Url`, which
/// loads once the batch that set it has been applied.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WebMessages {
    url: String,
    loading: bool,
    waiting: Vec<String>,
}

impl WebMessages {
    /// The app sets `Url`: what waited for another page ends, except for one
    /// of the same HTTP(S) origin or with another fragment only.
    pub fn declare(&mut self, url: &str) {
        fn scope(url: &str) -> &str {
            let page = url.split('#').next().unwrap_or(url);
            match page.split_once("://") {
                Some(("http" | "https", rest)) => {
                    let host = rest.find(['/', '?']).unwrap_or(rest.len());
                    &page[..page.len() - rest.len() + host]
                }
                _ => page,
            }
        }
        if scope(&self.url) != scope(url) {
            self.waiting.clear();
        }
        self.url = url.to_owned();
        self.loading = true;
    }

    /// The app posts `message`: it, if the page shown gets it now.
    pub fn post(&mut self, message: String) -> Option<String> {
        if self.loading {
            self.waiting.push(message);
            return None;
        }
        Some(message)
    }

    /// The page has loaded: what it gets.
    pub fn loaded(&mut self) -> Vec<String> {
        self.loading = false;
        std::mem::take(&mut self.waiting)
    }
}

/// Phase D state of the fake app.
#[derive(Debug, Default)]
pub struct AppChrome {
    pub status_items: BTreeMap<StatusItemId, NativeStatusItem>,
    /// The status menu a click opened, as it was then.
    pub open_status_menu: Option<(StatusItemId, NativeMenu)>,
    pub activation_policy: ActivationPolicy,
    pub standard_menu_bar: StandardMenuBar,
    /// Time passed with [`HeadlessUi::advance_timers`].
    pub(super) clock_ms: u64,
    pub clipboard: Option<String>,
    /// URLs the core asked to open, in order.
    pub opened_urls: Vec<String>,
    /// Messages the core asked assistive technology to read out, in
    /// order, with their window.
    pub announcements: Vec<(Option<WindowId>, String)>,
    /// Those of `announcements` that were
    /// [`Assertive`](crate::protocol::AnnouncementPriority::Assertive).
    pub assertive_announcements: Vec<(Option<WindowId>, String)>,
    /// Decisions the core sent, by navigation id.
    pub navigation_decisions: BTreeMap<u64, bool>,
    next_navigation: u64,
    toolbar_ids_seen: HashSet<ToolbarItemId>,
    /// Widgets the core asked to scroll into view, in order.
    pub scrolled_into_view: Vec<WidgetId>,
    /// Those of them still to scroll to, once the batch is applied.
    pub(super) pending_scrolls: Vec<WidgetId>,
    /// Windows the core asked to bring to the front and focus
    /// (`FocusWindow`), in order.
    pub focus_requests: Vec<WindowId>,
    /// Insets to report after the batch.
    pub(super) inset_reports: Vec<(WindowId, WindowInsets)>,
    /// Failed addresses a `ReloadWebView` loads again, after the batch.
    pub(super) reload_retries: Vec<(WidgetId, String)>,
    /// Answers a [`BackendTestDriver`] armed for menus and dialogs not
    /// shown yet, used in order as they appear.
    armed: Armed,
}

#[derive(Debug, Default)]
struct Armed {
    context_menus: VecDeque<Option<Vec<String>>>,
    alerts: VecDeque<AlertResponse>,
    file_panels: VecDeque<Option<Vec<PathBuf>>>,
}

/// Apply a Phase D prop; panics for a prop sent to a kind it does not
/// apply to, or an invalid value.
pub(super) fn apply_prop(w: &mut FakeWidget, prop: Prop) {
    match prop {
        Prop::FontWeight(weight) => {
            expect_kind(w, "FontWeight", &[WidgetKind::Label]);
            assert!(weight.is_valid(), "invalid font weight {weight:?}");
            w.chrome.font_weight = Some(weight);
            w.bold = weight.is_bold();
        }
        Prop::LineHeight(height) => {
            expect_kind(w, "LineHeight", &[WidgetKind::Label]);
            if let Some(h) = height {
                assert!(h.is_finite() && h > 0.0, "invalid line height {h}");
            }
            w.chrome.line_height = height;
        }
        Prop::Icon(icon) => {
            expect_kind(w, "Icon", &[WidgetKind::Image]);
            w.chrome.icon = icon;
        }
        Prop::SurfaceRole(role) => {
            expect_kind(w, "SurfaceRole", &[WidgetKind::Surface]);
            w.chrome.surface_role = role;
        }
        Prop::SplitPanes(panes) => {
            expect_kind(w, "SplitPanes", &[WidgetKind::SplitView]);
            assert!(
                (2..=3).contains(&panes.len()),
                "a split view has 2 or 3 panes, got {}",
                panes.len()
            );
            for pane in &panes {
                assert!(pane.is_valid(), "invalid split pane {pane:?}");
                assert!(
                    !pane.collapsed || pane.collapsible,
                    "pane {pane:?} collapsed but not collapsible"
                );
            }
            if !w.chrome.split_panes.is_empty() {
                assert_eq!(
                    w.chrome.split_panes.len(),
                    panes.len(),
                    "a split view's pane count never changes"
                );
            }
            w.chrome.split_panes = panes;
        }
        Prop::SplitAutosave(name) => {
            expect_kind(w, "SplitAutosave", &[WidgetKind::SplitView]);
            w.chrome.split_autosave = name;
        }
        Prop::Url(url) => {
            expect_kind(w, "Url", &[WidgetKind::WebView]);
            w.chrome.messages.declare(&url);
            w.chrome.current_url = url.clone();
            w.chrome.url = url;
            w.chrome.page_lost = false;
            w.chrome.failed_url = None;
            w.chrome.restarts = (0, 0);
        }
        Prop::ScrollBars(bars) => {
            expect_kind(w, "ScrollBars", &[WidgetKind::Scroll, WidgetKind::TextArea]);
            // A presentation this build does not know is `Auto`, as a
            // real backend reads it.
            w.chrome.scroll_bars = bars.known();
        }
        Prop::TextTabKey(tab) => {
            expect_kind(w, "TextTabKey", &[WidgetKind::TextArea]);
            w.chrome.tab_key = tab.known();
        }
        Prop::MaxRestarts(max) => {
            expect_kind(w, "MaxRestarts", &[WidgetKind::WebView]);
            w.chrome.max_restarts = Some(max);
        }
        Prop::MaxLines(max) => {
            expect_kind(w, "MaxLines", &[WidgetKind::LogView]);
            w.chrome.max_lines = max;
            trim_lines(w);
        }
        Prop::AccessibilitySelected(selected) => w.chrome.a11y_selected = selected,
        Prop::AccessibilityRequired(required) => w.chrome.a11y_required = required,
        Prop::Backdrop(backdrop) => {
            expect_kind(w, "Backdrop", &[WidgetKind::Surface]);
            w.chrome.backdrop = backdrop;
        }
        Prop::Modal(modal) => {
            expect_kind(w, "Modal", &[WidgetKind::Surface]);
            w.chrome.modal = modal;
        }
        Prop::FocusRing(ring) => {
            expect_kind(w, "FocusRing", &[WidgetKind::Surface]);
            w.chrome.focus_ring = ring;
        }
        Prop::ModalToolbar(toolbar) => {
            expect_kind(w, "ModalToolbar", &[WidgetKind::Surface]);
            w.chrome.modal_toolbar = toolbar;
        }
        Prop::FieldChrome(chrome) => {
            expect_kind(w, "FieldChrome", &[WidgetKind::Surface]);
            w.chrome.field_chrome = chrome;
        }
        Prop::Borderless(borderless) => {
            expect_kind(
                w,
                "Borderless",
                &[
                    WidgetKind::TextInput,
                    WidgetKind::SecureInput,
                    WidgetKind::TextArea,
                ],
            );
            w.chrome.borderless = borderless;
        }
        Prop::FollowTail(follow) => {
            expect_kind(w, "FollowTail", &[WidgetKind::LogView]);
            w.chrome.follow_tail = follow;
        }
        #[allow(unreachable_patterns)]
        other => unreferenced_variant("Prop", &other),
    }
}

/// Drop a log view's oldest lines beyond its cap.
pub(super) fn trim_lines(w: &mut FakeWidget) {
    let max = w.chrome.max_lines as usize;
    if max == 0 {
        return;
    }
    let lines = w.text.split_inclusive('\n').count();
    if lines > max {
        let cut: usize = w
            .text
            .split_inclusive('\n')
            .take(lines - max)
            .map(str::len)
            .sum();
        w.text.drain(..cut);
    }
}

/// Whether `url`'s host is under `.invalid`, the top-level name reserved
/// for hosts that never exist (RFC 2606): the one load the headless
/// reference knows to fail in a web engine.
pub fn never_resolves(url: &str) -> bool {
    let Some((_, rest)) = url.split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#', ':']).next().unwrap_or_default();
    host.rsplit('.').next() == Some("invalid")
}

impl HeadlessUi {
    /// Apply a Phase D mutation (the `apply` arms for the variants added
    /// by WS-1 Phase D).
    pub(super) fn apply_chrome(&mut self, mutation: Mutation) {
        match mutation {
            Mutation::SetWindowSubtitle { window, subtitle } => {
                self.windows
                    .get_mut(&window)
                    .unwrap_or_else(|| panic!("SetWindowSubtitle for unknown {window:?}"))
                    .subtitle = subtitle;
            }
            Mutation::SetToolbar { window, toolbar } => {
                assert!(
                    self.windows.get(&window).is_some_and(|w| w.open),
                    "SetToolbar for a window that is not open: {window:?}"
                );
                let old = self.windows.get_mut(&window).and_then(|w| w.toolbar.take());
                let old = old.map(|t| t.items).unwrap_or_default();
                let mut ids = HashSet::new();
                if let Some(toolbar) = &toolbar {
                    self.check_menu_presentation(toolbar.overflow, "toolbar overflow");
                    for item in &toolbar.items {
                        assert!(ids.insert(item.id), "toolbar item id {:?} twice", item.id);
                        // An item that stays is on the window's toolbar now.
                        match old.iter().find(|o| o.id == item.id) {
                            Some(old) => {
                                assert!(
                                    std::mem::discriminant(&old.kind)
                                        == std::mem::discriminant(&item.kind)
                                        && old.checked.is_some() == item.checked.is_some(),
                                    "toolbar item id {:?} reused for another kind",
                                    item.id
                                );
                                assert!(
                                    old.placement == item.placement,
                                    "toolbar item id {:?} reused in another placement",
                                    item.id
                                );
                            }
                            None => assert!(
                                self.chrome.toolbar_ids_seen.insert(item.id),
                                "toolbar item id {:?} reused",
                                item.id
                            ),
                        }
                    }
                }
                let w = self.windows.get_mut(&window).expect("open window");
                w.toolbar = toolbar;
                w.toolbar_search_text.retain(|id, _| ids.contains(id));
                w.focused_toolbar_item = w.focused_toolbar_item.filter(|id| ids.contains(id));
            }
            Mutation::SetToolbarSearchText { window, item, text } => {
                assert!(
                    self.core.capabilities().toolbar_search_control,
                    "SetToolbarSearchText without toolbar_search_control"
                );
                // Not reported back: the app wrote it.
                if self.is_toolbar_search(window, item) {
                    let w = self.windows.get_mut(&window).expect("open window");
                    w.toolbar_search_text.insert(item, text);
                    w.toolbar_search_writes += 1;
                }
            }
            Mutation::FocusToolbarItem { window, item } => {
                assert!(
                    self.core.capabilities().toolbar_search_control,
                    "FocusToolbarItem without toolbar_search_control"
                );
                // A disabled field takes no focus, and nothing else loses it.
                if self.is_toolbar_search(window, item) && self.toolbar_item_enabled(window, item) {
                    // One focus owner: the field takes keyboard focus from
                    // the window's widget, which is told it lost it.
                    if let Some(old) = self.focused.filter(|id| self.window_of(*id) == window) {
                        self.focused = None;
                        // (The batch may have shown a modal surface.)
                        self.end_inputs();
                        self.event(Event::FocusChanged {
                            id: old,
                            focused: false,
                        });
                    }
                    let w = self.windows.get_mut(&window).expect("open window");
                    w.focused_toolbar_item = Some(item);
                }
            }
            Mutation::SetToolbarItemState {
                window,
                item,
                enabled,
                checked,
            } => {
                // An id no longer on the toolbar belongs to one replaced
                // since: ignored.
                if let Some(found) = self
                    .windows
                    .get_mut(&window)
                    .and_then(|w| w.toolbar.as_mut())
                    .and_then(|t| t.items.iter_mut().find(|i| i.id == item))
                {
                    found.enabled = enabled;
                    found.checked = checked;
                }
            }
            Mutation::DecideNavigation {
                id,
                navigation,
                allow,
            } => {
                assert!(
                    self.widgets.contains_key(&id),
                    "DecideNavigation for unknown widget {id}"
                );
                assert!(
                    !self.chrome.navigation_decisions.contains_key(&navigation),
                    "navigation {navigation} decided twice"
                );
                self.chrome.navigation_decisions.insert(navigation, allow);
            }
            Mutation::PostWebMessage { id, message } => {
                let w = self
                    .widgets
                    .get_mut(&id)
                    .unwrap_or_else(|| panic!("PostWebMessage for unknown widget {id}"));
                expect_kind(w, "PostWebMessage", &[WidgetKind::WebView]);
                let now = w.chrome.messages.post(message);
                w.chrome.posted_messages.extend(now);
            }
            Mutation::AppendText { id, text } => {
                let w = self
                    .widgets
                    .get_mut(&id)
                    .unwrap_or_else(|| panic!("AppendText for unknown widget {id}"));
                expect_kind(w, "AppendText", &[WidgetKind::LogView]);
                w.text.push_str(&text);
                trim_lines(w);
            }
            Mutation::SetStatusItem { id, item } => match item {
                Some(item) => {
                    if let Some(menu) = &item.menu {
                        self.check_new_menu(menu);
                    }
                    self.chrome.status_items.insert(id, item);
                }
                None => {
                    self.chrome.status_items.remove(&id);
                    self.chrome
                        .open_status_menu
                        .take_if(|(open, _)| *open == id);
                }
            },
            Mutation::SetActivationPolicy { policy } => {
                self.chrome.activation_policy = policy;
            }
            Mutation::SetStandardMenuBar { bar } => {
                assert!(
                    self.core.capabilities().standard_menu_bar,
                    "SetStandardMenuBar sent to a backend without `standard_menu_bar`"
                );
                self.chrome.standard_menu_bar = bar;
            }
            Mutation::ReloadWebView { id } => {
                let w = self
                    .widgets
                    .get_mut(&id)
                    .expect("ReloadWebView for an unknown widget");
                assert_eq!(w.kind, WidgetKind::WebView, "{id} is not a web view");
                w.chrome.page_lost = false;
                w.chrome.restarts = (0, 0);
                w.chrome.reloads += 1;
                // A failed address is loaded again: it may fail again.
                if let Some(url) = w.chrome.failed_url.take() {
                    self.chrome.reload_retries.push((id, url));
                }
            }
            Mutation::SetClipboardText { text } => {
                self.chrome.clipboard = Some(text);
            }
            Mutation::Announce {
                window,
                message,
                priority,
            } => {
                assert!(!message.is_empty(), "Announce without a message");
                if let Some(window) = window {
                    assert!(
                        self.windows.get(&window).is_some_and(|w| w.open),
                        "Announce for a window that is not open: {window:?}"
                    );
                }
                if priority == AnnouncementPriority::Assertive {
                    let assertive = &mut self.chrome.assertive_announcements;
                    assertive.push((window, message.clone()));
                }
                self.chrome.announcements.push((window, message));
            }
            Mutation::ScrollToVisible { id } => {
                assert!(
                    self.widgets.contains_key(&id),
                    "ScrollToVisible for unknown widget {id}"
                );
                self.chrome.scrolled_into_view.push(id);
                self.chrome.pending_scrolls.push(id);
            }
            Mutation::OpenUrl { url } => {
                assert!(!url.is_empty(), "OpenUrl without a URL");
                self.chrome.opened_urls.push(url);
            }
            Mutation::FocusWindow { window } => {
                assert!(
                    self.core.capabilities().window_focus,
                    "FocusWindow sent to a backend without `window_focus`"
                );
                assert!(
                    self.windows.get(&window).is_some_and(|w| w.open),
                    "FocusWindow for a window that is not open: {window:?}"
                );
                self.chrome.focus_requests.push(window);
            }
            #[allow(unreachable_patterns)]
            other => unreferenced_variant("Mutation", &other),
        }
    }

    /// Report the insets queued while applying a batch, then answer any
    /// menu or dialog on screen that a driver armed an answer for.
    pub(super) fn report_insets(&mut self) {
        for id in std::mem::take(&mut self.chrome.pending_scrolls) {
            self.scroll_now(id);
        }
        for (window, insets) in std::mem::take(&mut self.chrome.inset_reports) {
            self.event(Event::WindowInsetsChanged { window, insets });
        }
        self.answer_armed();
    }

    /// Use armed answers on the menus and dialogs on screen, oldest first.
    /// Each answer is an event whose batch may show more (answered by the
    /// nested call), so this loops until nothing armed has a target.
    fn answer_armed(&mut self) {
        loop {
            if self.context_menu.is_some() {
                if let Some(path) = self.chrome.armed.context_menus.pop_front() {
                    match path {
                        Some(path) => {
                            let path: Vec<&str> = path.iter().map(String::as_str).collect();
                            // A missing or disabled item leaves the menu up;
                            // dismiss it, as a user giving up would.
                            if self.choose_context_menu_item(&path).is_err() {
                                self.dismiss_context_menu();
                            }
                        }
                        None => self.dismiss_context_menu(),
                    }
                    continue;
                }
            }
            if !self.chrome.armed.alerts.is_empty() {
                if let Some(id) = self.oldest_front_alert() {
                    // Armed answers take the same paths as direct input,
                    // so both agree: a key that does not end the alert
                    // (Return with no default button) leaves it up.
                    match self.chrome.armed.alerts.pop_front().expect("armed") {
                        AlertResponse::Button(i) => self.complete_alert(id, Some(i)),
                        AlertResponse::Key(key) => {
                            self.press_alert_key(id, key);
                        }
                        AlertResponse::Dismiss => self.dismiss_alert(id),
                    }
                    continue;
                }
            }
            if !self.chrome.armed.file_panels.is_empty() {
                if let Some(&id) = self.file_dialogs.keys().min() {
                    let paths = self.chrome.armed.file_panels.pop_front().expect("armed");
                    self.finish_file_dialog(id, paths.unwrap_or_default());
                    continue;
                }
            }
            break;
        }
    }

    /// The earliest alert that is in front in its window and takes input.
    fn oldest_front_alert(&self) -> Option<u64> {
        let mut ids: Vec<u64> = self.alerts.keys().copied().collect();
        ids.sort();
        ids.into_iter()
            .filter(|&id| self.alert_takes_input(id))
            .find(|&id| self.front_alert_in(self.alerts[&id].window) == Some(id))
    }

    /// The insets a window shows for its style.
    pub(super) fn insets_for(style: WindowStyle) -> WindowInsets {
        match style {
            WindowStyle::FullSizeContent => HEADLESS_TITLEBAR_INSETS,
            _ => WindowInsets::ZERO,
        }
    }

    /// The native parents a widget's content lives in: a scroll view's or
    /// surface's content, each pane of a split view, or each cell of a
    /// table that hosts widgets, in reading order.
    pub(super) fn content_parents(&self, id: WidgetId) -> Vec<NativeParent> {
        let w = &self.widgets[&id];
        match w.kind {
            WidgetKind::Scroll => vec![NativeParent::ScrollContent(id)],
            WidgetKind::Surface => vec![NativeParent::SurfaceContent(id)],
            WidgetKind::SplitView => (0..w.chrome.split_panes.len().max(2) as u32)
                .map(|pane| NativeParent::SplitPane { split: id, pane })
                .collect(),
            WidgetKind::Table => self.hosted_cells(id),
            _ => Vec::new(),
        }
    }

    /// Where `parent`'s coordinate space starts relative to its container's
    /// frame origin.
    pub(super) fn content_origin(&self, parent: NativeParent) -> (f32, f32) {
        match parent {
            NativeParent::SplitPane { split, pane } => {
                let w = &self.widgets[&split];
                let offsets = split_pane_offsets_in(&w.chrome.split_panes, w.frame.width);
                (offsets.get(pane as usize).copied().unwrap_or(0.0), 0.0)
            }
            NativeParent::ScrollContent(scroll) => {
                let (x, y) = self.scroll_offset(scroll);
                (-x, -y)
            }
            NativeParent::TableCell(key) => self.cell_origin(key),
            _ => (0.0, 0.0),
        }
    }

    /// `ScrollToVisible`, as the native backends do it: every scroll view
    /// containing `id`, innermost first, scrolls the least distance
    /// (vertically: scroll views scroll only that way) that shows the
    /// widget's frame; one taller than the view shows its top.
    fn scroll_now(&mut self, id: WidgetId) {
        let Some(w) = self.widgets.get(&id) else {
            return;
        };
        let mut rect = w.frame;
        let mut parent = w.parent;
        while let Some(container) = parent.container() {
            let Some(cw) = self.widgets.get(&container) else {
                return;
            };
            let (cframe, cparent) = (cw.frame, cw.parent);
            let (ox, oy) = if let NativeParent::ScrollContent(scroll) = parent {
                let (x, value) = self.scroll_offset(scroll);
                let page = cframe.height;
                let content = cw.scroll_content.map_or(page, |(_, h)| h);
                let to = crate::protocol::least_scroll(value, page, rect.y, rect.height, content);
                if to != value {
                    self.scroll_offsets.borrow_mut().insert(scroll, (x, to));
                }
                (-x, -to)
            } else {
                self.content_origin(parent)
            };
            rect.x += cframe.x + ox;
            rect.y += cframe.y + oy;
            parent = cparent;
        }
    }

    /// Whether `parent` hides its content: a collapsed split pane does.
    pub(super) fn parent_hides(&self, parent: NativeParent) -> bool {
        match parent {
            NativeParent::SplitPane { split, pane } => self.widgets[&split]
                .chrome
                .split_panes
                .get(pane as usize)
                .is_some_and(|p| p.collapsed),
            _ => false,
        }
    }

    // ---- driver hooks for Phase D ---------------------------------------

    /// Change the insets a window reports (the title bar grew, or the
    /// window entered full screen), as a native backend would. Does
    /// nothing when the declared capabilities lack `window_insets`.
    pub fn set_window_insets(&mut self, window: WindowId, insets: WindowInsets) {
        if !self.core.capabilities().window_insets {
            return;
        }
        let w = self.windows.get_mut(&window).expect("unknown window");
        if w.insets == insets {
            return;
        }
        w.insets = insets;
        self.event(Event::WindowInsetsChanged { window, insets });
    }

    /// The toolbar item titled `title` on `window`'s toolbar.
    pub fn toolbar_item(&self, window: WindowId, title: &str) -> Option<&NativeToolbarItem> {
        self.windows
            .get(&window)?
            .toolbar
            .as_ref()?
            .items
            .iter()
            .find(|i| i.title == title)
    }

    /// Click a toolbar button as the user would: nothing happens for a
    /// disabled or unknown item (the platform greys it out), or behind a
    /// modal surface, where every item is unless that says otherwise
    /// ([`Prop::ModalToolbar`]).
    pub fn click_toolbar(&mut self, window: WindowId, item: ToolbarItemId) -> DriverResult {
        let found = self
            .windows
            .get(&window)
            .and_then(|w| w.toolbar.as_ref())
            .and_then(|t| t.items.iter().find(|i| i.id == item))
            .ok_or_else(|| format!("no toolbar item {item:?} in {window:?}"))?;
        let search = matches!(found.kind, ToolbarItemKind::Search { .. });
        if !found.enabled || !ModalToolbar::lets_through(self.over_toolbar(window), search) {
            return Err(format!("toolbar item {item:?} is disabled"));
        }
        if found.kind != ToolbarItemKind::Button {
            return Err(format!("toolbar item {item:?} is not a button"));
        }
        self.event(Event::ToolbarAction { window, item });
        Ok(())
    }

    /// Whether `item` is a search field of `window`'s current toolbar.
    fn is_toolbar_search(&self, window: WindowId, item: ToolbarItemId) -> bool {
        self.windows
            .get(&window)
            .and_then(|w| w.toolbar.as_ref())
            .is_some_and(|t| {
                t.items
                    .iter()
                    .any(|i| i.id == item && matches!(i.kind, ToolbarItemKind::Search { .. }))
            })
    }

    fn toolbar_item_enabled(&self, window: WindowId, item: ToolbarItemId) -> bool {
        let toolbar = self.windows.get(&window).and_then(|w| w.toolbar.as_ref());
        toolbar.is_some_and(|t| t.items.iter().any(|i| i.id == item && i.enabled))
    }

    /// The text of the search field titled or placeholdered `placeholder`
    /// on `window`'s toolbar: what the user typed or the app wrote.
    pub fn toolbar_search_text(&self, window: WindowId, placeholder: &str) -> Option<&str> {
        let w = self.windows.get(&window)?;
        let item = w.toolbar.as_ref()?.items.iter().find(
            |i| matches!(&i.kind, ToolbarItemKind::Search { placeholder: p } if p == placeholder),
        )?;
        Some(
            w.toolbar_search_text
                .get(&item.id)
                .map_or("", String::as_str),
        )
    }

    /// Type into a toolbar search field.
    pub fn search_toolbar(&mut self, window: WindowId, item: ToolbarItemId, text: &str) {
        let found = self
            .windows
            .get(&window)
            .and_then(|w| w.toolbar.as_ref())
            .and_then(|t| t.items.iter().find(|i| i.id == item))
            .expect("unknown toolbar item");
        assert!(
            matches!(found.kind, ToolbarItemKind::Search { .. })
                && found.enabled
                && self.topmost_modal(window).is_none(),
            "toolbar item {item:?} is not an enabled search field"
        );
        self.windows
            .get_mut(&window)
            .expect("open window")
            .toolbar_search_text
            .insert(item, text.to_string());
        self.event(Event::ToolbarSearchChanged {
            window,
            item,
            text: text.to_string(),
        });
    }

    /// The user drags divider `divider` (0: between panes 0 and 1) of a
    /// split view to `position` along its axis, relative to the split
    /// view's frame. Panes keep their limits, and no pane is pushed out of
    /// the split view: the dragged pane grows at most into the room the
    /// later panes leave (fixed panes at their laid-out size, the last at
    /// its minimum). Dragging a collapsible pane below half its minimum
    /// collapses it, as AppKit does. Reports
    /// `SplitChanged` when anything changed.
    pub fn drag_divider(&mut self, id: WidgetId, divider: usize, position: f32) -> DriverResult {
        let w = self
            .widgets
            .get(&id)
            .ok_or_else(|| format!("no widget {id}"))?;
        if w.kind != WidgetKind::SplitView {
            return Err(format!("{id} is a {:?}, not a split view", w.kind));
        }
        let mut panes = w.chrome.split_panes.clone();
        if divider + 1 >= panes.len() {
            return Err(format!("{id} has no divider {divider}"));
        }
        let total = w.frame.width;
        let offsets = split_pane_offsets_in(&panes, total);
        let shown = split_shown_sizes(&panes, total);
        let start = offsets[divider];
        let wanted = (position - start).max(0.0);
        let pane = &mut panes[divider];
        if pane.collapsible && wanted < pane.min / 2.0 {
            pane.collapsed = true;
        } else {
            pane.collapsed = false;
            // The panes after it stay in the window: a fixed (not last)
            // pane keeps the size it is laid out at, and the last pane,
            // which takes the rest, keeps at least its minimum.
            let last = panes.len() - 1;
            let after: f32 = panes[divider + 1..]
                .iter()
                .enumerate()
                .map(|(k, p)| {
                    if p.collapsed {
                        0.0
                    } else if divider + 1 + k == last {
                        p.min + SPLIT_DIVIDER_THICKNESS
                    } else {
                        shown[divider + 1 + k] + SPLIT_DIVIDER_THICKNESS
                    }
                })
                .sum();
            let pane = &mut panes[divider];
            let room = (total - start - after).max(pane.min);
            pane.size = wanted.clamp(pane.min, pane.max.min(room)).round();
        }
        let before = &self.widgets[&id].chrome.split_panes;
        if *before == panes {
            return Ok(());
        }
        let change = SplitChange::new(
            id,
            panes.iter().map(|p| p.size).collect(),
            panes.iter().map(|p| p.collapsed).collect(),
        );
        self.widgets
            .get_mut(&id)
            .expect("live widget")
            .chrome
            .split_panes = panes;
        self.event(Event::SplitChanged(change));
        Ok(())
    }

    /// The page in a web view navigates to `url` (a link, a form, a
    /// redirect, or a page asking for a new window): headless asks the core
    /// and follows its decision. Returns whether navigation was allowed. An
    /// allowed navigation in place loads and reports `WebViewNavigated`;
    /// one to a name that [`never_resolves`] fails, as in every engine.
    pub fn navigate(
        &mut self,
        id: WidgetId,
        url: &str,
        kind: NavigationKind,
        new_window: bool,
    ) -> bool {
        let w = &self.widgets[&id];
        assert_eq!(w.kind, WidgetKind::WebView, "{id} is not a web view");
        self.chrome.next_navigation += 1;
        let navigation = self.chrome.next_navigation;
        self.event(Event::NavigationRequested(
            NavigationRequest::new(id, navigation, url)
                .kind(kind)
                .new_window(new_window),
        ));
        if !self.widgets.contains_key(&id) {
            // The policy removed the web view: nothing to answer or load.
            assert!(
                !self.chrome.navigation_decisions.contains_key(&navigation),
                "the core answered navigation {navigation} for a destroyed web view"
            );
            return false;
        }
        let allow = *self
            .chrome
            .navigation_decisions
            .get(&navigation)
            .unwrap_or_else(|| panic!("the core did not decide navigation {navigation}"));
        // An allowed request for a new window loads in the same view: a web
        // view never opens windows itself.
        if self.downloads.navigation.remove(&navigation) {
            self.start_download(id, super::DownloadStart::new(url));
        } else if allow && never_resolves(url) {
            self.fail_load(id, url, WebViewFailureReason::HostNotFound);
        } else if allow {
            let w = self.widgets.get_mut(&id).expect("live");
            w.chrome.current_url = url.to_string();
            w.chrome.failed_url = None;
            self.event(Event::WebViewNavigated {
                id,
                url: url.to_string(),
            });
        }
        allow
    }

    /// The web view fails to load `url`: the page shown before stays.
    pub fn fail_load(&mut self, id: WidgetId, url: &str, reason: WebViewFailureReason) {
        let w = self.widgets.get_mut(&id).expect("unknown widget");
        assert_eq!(w.kind, WidgetKind::WebView);
        w.chrome.failed_url = Some(url.to_string());
        w.chrome.failures += 1;
        self.event(Event::WebViewLoadFailed(WebViewFailure::new(
            id, url, reason,
        )));
    }

    /// Load again the failed addresses that `ReloadWebView`s asked for in
    /// the batch just applied: one under `.invalid` fails again, any other
    /// loads.
    pub(super) fn retry_reloads(&mut self) {
        for (id, url) in std::mem::take(&mut self.chrome.reload_retries) {
            let Some(w) = self.widgets.get_mut(&id) else {
                continue; // destroyed in the same batch
            };
            if never_resolves(&url) {
                self.fail_load(id, &url, WebViewFailureReason::HostNotFound);
            } else {
                w.chrome.current_url = url.clone();
                self.event(Event::WebViewNavigated { id, url });
            }
        }
    }

    /// The process showing a web view's page ends. The view starts it
    /// again, as often in a row as `Prop::MaxRestarts` says (a minute of
    /// [`advance_timers`](Self::advance_timers) without such an end begins
    /// a new row), and is then left blank and says so. Returns whether the
    /// page is shown again.
    pub fn end_page_process(&mut self, id: WidgetId) -> bool {
        let now = self.chrome.clock_ms;
        let w = self.widgets.get_mut(&id).expect("unknown widget");
        assert_eq!(w.kind, WidgetKind::WebView, "{id} is not a web view");
        assert!(!w.chrome.page_lost, "{id} has no page to lose");
        let (mut count, last) = w.chrome.restarts;
        if now - last > 60_000 {
            count = 0;
        }
        if count < w.chrome.max_restarts.unwrap_or(DEFAULT_WEB_VIEW_RESTARTS) {
            w.chrome.restarts = (count + 1, now);
            return true;
        }
        w.chrome.page_lost = true;
        let url = w.chrome.current_url.clone();
        self.fail_load(id, &url, WebViewFailureReason::ProcessEnded);
        false
    }

    /// The page in a web view changes its title.
    pub fn set_page_title(&mut self, id: WidgetId, title: &str) {
        let w = self.widgets.get_mut(&id).expect("unknown widget");
        assert_eq!(w.kind, WidgetKind::WebView, "{id} is not a web view");
        if w.chrome.page_title == title {
            return;
        }
        w.chrome.page_title = title.to_string();
        self.event(Event::WebViewTitleChanged {
            id,
            title: title.to_string(),
        });
    }

    /// The page's script posts `message` to the host.
    pub fn post_from_page(&mut self, id: WidgetId, message: &str) {
        assert_eq!(self.widgets[&id].kind, WidgetKind::WebView);
        self.event(Event::WebViewMessage {
            id,
            message: message.to_string(),
        });
    }

    /// Every live widget with this polish tag, in document order.
    pub fn find_by_polish_tag(&self, tag: &str) -> Vec<WidgetId> {
        self.core.widgets_with_polish_tag(tag)
    }

    /// The status item with this title.
    pub fn status_item(&self, title: &str) -> Option<(StatusItemId, &NativeStatusItem)> {
        self.chrome
            .status_items
            .iter()
            .find(|(_, item)| item.title == title)
            .map(|(id, item)| (*id, item))
    }

    /// Choose an item of a status item's menu, by titles: of the menu a
    /// click opened, which stays as it opened, or of the newest.
    pub fn choose_status_menu_item(&mut self, id: StatusItemId, path: &[&str]) -> DriverResult {
        let open = self
            .chrome
            .open_status_menu
            .take_if(|(open, _)| *open == id);
        let newest = || self.chrome.status_items.get(&id)?.menu.clone();
        let item = open
            .map(|(_, menu)| menu)
            .or_else(newest)
            .and_then(|menu| super::find_in_menu(&menu, path).cloned())
            .ok_or_else(|| format!("no item {path:?} in status item {id:?}'s menu"))?;
        if !item.enabled {
            return Err(format!("menu item {path:?} is disabled"));
        }
        self.activate_menu_item(&item, None);
        Ok(())
    }

    /// The user reopens the app (clicks its Dock icon).
    pub fn reopen(&mut self) {
        let has_visible_windows = self.windows.values().any(|w| w.open);
        self.event(Event::Reopen {
            has_visible_windows,
        });
    }

    /// The platform asks the app to quit (the Dock's Quit, logout). Returns
    /// whether it quit.
    pub fn request_quit(&mut self) -> bool {
        self.event(Event::QuitRequested);
        self.quit
    }
}

/// The reference [`BackendTestDriver`]: every method acts on the fake
/// toolkit, so conformance scenarios run against headless first.
impl BackendTestDriver for HeadlessUi {
    fn pump(&mut self, _max: Duration) {
        self.flush();
    }

    fn snapshot(&self, id: WidgetId) -> Option<crate::inspect::WidgetSnapshot> {
        HeadlessUi::snapshot(self, id)
    }

    fn perform(&mut self, id: WidgetId, action: crate::inspect::NativeAction) {
        // A refused action (a disabled control) does nothing.
        let _ = HeadlessUi::perform(self, id, &action);
    }

    fn snapshot_fields(&self) -> SnapshotFields {
        // Headless does no text layout, so it has no baseline or alignment
        // rect to report.
        SnapshotFields::TOOLTIP
            | SnapshotFields::SELECTABLE
            | SnapshotFields::LINE_LIMIT
            | SnapshotFields::TRUNCATION
            | SnapshotFields::CONTROL_SIZE
            | SnapshotFields::BUTTON_STYLE
            | SnapshotFields::INDETERMINATE
    }

    fn run_for(&mut self, duration: Duration) {
        self.advance_timers(duration.as_millis() as u64);
    }

    fn window_snapshot(&self, window: WindowId) -> Option<WindowSnapshot> {
        let w = self.windows.get(&window)?;
        let mut snap = WindowSnapshot::new(w.title.clone(), w.width, w.height);
        snap.open = w.open;
        snap.scale = w.scale;
        snap.insets = w.insets;
        Some(snap)
    }

    fn resize_window(&mut self, window: WindowId, width: f32, height: f32) -> DriverResult {
        if !self.windows.get(&window).is_some_and(|w| w.open) {
            return Err(format!("{window:?} is not open"));
        }
        self.resize(window, width, height);
        Ok(())
    }

    fn request_window_close(&mut self, window: WindowId) -> DriverResult {
        if !self.windows.get(&window).is_some_and(|w| w.open) {
            return Err(format!("{window:?} is not open"));
        }
        HeadlessUi::request_close(self, window);
        Ok(())
    }

    fn send_key(&mut self, window: WindowId, key: Key, modifiers: Modifiers) -> DriverResult {
        let target = self
            .focused
            .filter(|id| self.window_of(*id) == window)
            .ok_or_else(|| format!("nothing in {window:?} has keyboard focus"))?;
        self.key_down(target, key, modifiers);
        Ok(())
    }

    fn ime_compose(&mut self, id: WidgetId, text: &str) -> DriverResult {
        self.compose_text(id, text);
        Ok(())
    }

    fn ime_commit(&mut self, id: WidgetId, text: &str) -> DriverResult {
        self.commit_text(id, text);
        Ok(())
    }

    fn ime_cancel(&mut self, id: WidgetId) -> DriverResult {
        self.cancel_composition(id);
        Ok(())
    }

    fn pointer_down(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        press: PointerPress,
    ) -> DriverResult {
        self.pointer_down_with(
            window,
            x,
            y,
            press.button,
            press.modifiers,
            press.click_count,
        );
        Ok(())
    }

    fn pointer_move(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        _modifiers: Modifiers,
    ) -> DriverResult {
        HeadlessUi::pointer_move(self, window, x, y);
        Ok(())
    }

    fn pointer_up(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        press: PointerPress,
    ) -> DriverResult {
        HeadlessUi::pointer_up(self, window, x, y, press.button);
        Ok(())
    }

    fn pointer_cancel(&mut self, _window: WindowId) -> DriverResult {
        HeadlessUi::pointer_cancel(self);
        Ok(())
    }

    fn secondary_click(&mut self, id: WidgetId, x: f32, y: f32) -> DriverResult {
        if self.request_context_menu(id, x, y) {
            Ok(())
        } else {
            Err(format!("{id} has no context menu"))
        }
    }

    fn cursor(&self, id: WidgetId) -> DriverResult<Option<CursorKind>> {
        Ok(self.widgets.get(&id).map(|w| w.cursor))
    }

    fn choose_menu_item(&mut self, _window: WindowId, path: &[&str]) -> DriverResult {
        HeadlessUi::choose_menu_item(self, path)
    }

    // Each answer is armed, then used at once if its menu or dialog is on
    // screen, or when the next one appears. (Headless leaves one shown
    // with nothing armed on screen, for a test to answer later.)

    fn respond_to_next_context_menu(&mut self, path: Option<Vec<String>>) -> DriverResult {
        self.chrome.armed.context_menus.push_back(path);
        self.answer_armed();
        Ok(())
    }

    fn respond_to_next_alert(&mut self, response: AlertResponse) -> DriverResult {
        if let AlertResponse::Key(key) = response {
            if !matches!(key, Key::Enter | Key::Escape) {
                return Err(format!("alerts do not answer {key:?}"));
            }
        }
        self.chrome.armed.alerts.push_back(response);
        self.answer_armed();
        Ok(())
    }

    fn respond_to_next_file_panel(&mut self, paths: Option<Vec<PathBuf>>) -> DriverResult {
        self.chrome.armed.file_panels.push_back(paths);
        self.answer_armed();
        Ok(())
    }

    fn simulate_backing_scale(&mut self, window: WindowId, scale: f32) -> DriverResult {
        self.set_scale(window, scale);
        Ok(())
    }

    fn simulate_appearance(&mut self, appearance: Option<Appearance>) -> DriverResult {
        self.set_appearance(appearance.unwrap_or(Appearance::Light));
        Ok(())
    }

    fn simulate_environment(&mut self, environment: Option<Environment>) -> DriverResult {
        self.set_environment(environment.unwrap_or_default());
        Ok(())
    }

    fn simulate_reopen(&mut self) -> DriverResult {
        self.reopen();
        Ok(())
    }

    fn simulate_quit_request(&mut self) -> DriverResult<bool> {
        Ok(self.request_quit())
    }

    fn click_toolbar_item(&mut self, window: WindowId, item: ToolbarItemId) -> DriverResult {
        // A disabled item is greyed out: clicking it does nothing.
        match self.click_toolbar(window, item) {
            Err(e) if e.ends_with("is disabled") => Ok(()),
            other => other,
        }
    }

    fn click_status_item(&mut self, id: StatusItemId, button: PointerButton) -> DriverResult {
        let Some(item) = self.chrome.status_items.get(&id) else {
            return Err(format!("no status item {id:?}"));
        };
        // An item with a menu opens it instead; choices come back as
        // `MenuAction` (`choose_status_menu_item`), never as a click.
        match &item.menu {
            None => self.event(Event::StatusItemClicked { id, button }),
            Some(menu) => {
                let first = menu.items().first().map(|item| item.id);
                self.chrome.open_status_menu = Some((id, menu.clone()));
                if let Some(item) = first {
                    self.event(Event::StatusMenuShown { id, item });
                }
            }
        }
        Ok(())
    }

    fn drag_split_divider(&mut self, id: WidgetId, divider: usize, position: f32) -> DriverResult {
        self.drag_divider(id, divider, position)
    }

    fn accessibility_tree(&self) -> DriverResult<String> {
        Ok(self.a11y_tree())
    }

    fn clipboard_text(&self) -> DriverResult<Option<String>> {
        Ok(self.chrome.clipboard.clone())
    }

    // ---- tables, grids and frames (wave 6, `headless/table.rs`) ----------

    fn table_rows(&self, id: WidgetId) -> DriverResult<Vec<crate::inspect::TableRowSnapshot>> {
        self.tables
            .get(&id)
            .map(|t| t.snapshot_rows())
            .ok_or_else(|| format!("{id} is not a table"))
    }

    fn table_selection(
        &self,
        id: WidgetId,
    ) -> DriverResult<crate::inspect::TableSelectionSnapshot> {
        self.tables
            .get(&id)
            .map(|t| t.snapshot_selection())
            .ok_or_else(|| format!("{id} is not a table"))
    }

    fn adjust_accessibility(&mut self, id: WidgetId, value: f64) -> DriverResult {
        match self.widgets.get(&id) {
            Some(w) if w.wave6.range.is_none() => Err(format!("{id} has no AccessibilityRange")),
            Some(w) if !w.enabled => Err(format!("{id} is disabled")),
            None => Err(format!("{id} is gone")),
            Some(_) => {
                HeadlessUi::adjust_accessibility(self, id, value);
                Ok(())
            }
        }
    }

    fn perform_accessibility(
        &mut self,
        id: WidgetId,
        action: crate::protocol::AccessibilityAction,
    ) -> DriverResult {
        HeadlessUi::perform_accessibility(self, id, action)
    }

    fn press_table_row(&mut self, id: WidgetId, index: u32) -> DriverResult {
        HeadlessUi::press_table_row(self, id, index)
    }

    fn scroll_table(&mut self, id: WidgetId, top: u32) -> DriverResult {
        let count = self
            .tables
            .get(&id)
            .ok_or_else(|| format!("{id} is not a table"))?
            .count;
        if top >= count {
            return Err(format!("row {top} of {count}"));
        }
        self.scroll_table_to(id, top);
        Ok(())
    }

    fn table_rows_in_view(&self, id: WidgetId) -> DriverResult<Vec<u32>> {
        let table = self
            .tables
            .get(&id)
            .ok_or_else(|| format!("{id} is not a table"))?;
        Ok(table
            .visible()
            .map(|r| (r.first..r.first + r.count).collect())
            .unwrap_or_default())
    }

    fn click_table_row(
        &mut self,
        id: WidgetId,
        index: u32,
        modifiers: crate::protocol::Modifiers,
    ) -> DriverResult {
        let count = self
            .tables
            .get(&id)
            .ok_or_else(|| format!("{id} is not a table"))?
            .count;
        if index >= count {
            return Err(format!("row {index} of {count}"));
        }
        self.click_row_with(id, index, modifiers);
        Ok(())
    }

    fn cells(&self, id: WidgetId) -> DriverResult<crate::inspect::CellsSnapshot> {
        self.grids
            .get(&id)
            .map(|g| g.snapshot())
            .ok_or_else(|| format!("{id} is not a cell grid"))
    }

    fn cell_text(&self, id: WidgetId) -> DriverResult<String> {
        self.grids
            .get(&id)
            .map(|g| g.text())
            .ok_or_else(|| format!("{id} is not a cell grid"))
    }

    fn presented(&mut self, id: WidgetId) -> DriverResult<Vec<crate::inspect::PresentedFrame>> {
        if !self.tables.contains_key(&id) && !self.grids.contains_key(&id) {
            return Err(format!("{id} is not a table or a cell grid"));
        }
        Ok(self.take_presented(id))
    }

    fn frame_times(&mut self) -> DriverResult<Vec<crate::inspect::FrameTime>> {
        Ok(std::mem::take(&mut self.frame_times))
    }
}
