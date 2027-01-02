//! GTK 4: [`GtkTestDriver`] as a scenario driver.

use super::hooks::{hooked_methods, refuse_unified, DriverHooks};
use crate::driver::{TestDriverExt, WindowReadback};
use crate::scenario::{AlertResponse, Input, WindowAction};
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::{
    App, Event, HeuristicMeasurer, Modifiers, NativeParent, PointerButton, WidgetId, WidgetKind,
    WindowId,
};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

/// The adapters from the test kit's inputs to the methods `GtkTestDriver`
/// has under other parameters (see [`super::hooks`]). The armed answers
/// (context menus, alerts) and the pointer, which need state or the
/// window's widgets, are in `NativeDriver::adapt_input`.
impl DriverHooks for GtkTestDriver {
    fn unified_input(&mut self, input: &Input) -> Result<(), String> {
        match input {
            Input::ChooseMenuItem { window, path } => {
                let path: Vec<&str> = path.iter().map(String::as_str).collect();
                self.choose_menu_item(*window, &path)
            }
            // WS-6D: the unified `BackendTestDriver` methods.
            Input::PointerCancel { window } => BackendTestDriver::pointer_cancel(self, *window),
            Input::SimulateEnvironment(environment) => {
                BackendTestDriver::simulate_environment(self, Some(*environment))
            }
            // WS-6D's search field, by the item the shadow resolved.
            Input::TypeInToolbarSearch {
                window, item, text, ..
            } => match item {
                Some(item) => self.type_in_toolbar_search(*window, *item, text),
                None => Err("no toolbar search item resolved for this step".into()),
            },
            // WS-6E: the page's own events, raised in the page through
            // WebKit, as on AppKit: a navigation goes through the backend's
            // policy handler (and the core's decision), a title through
            // WebKit's title notification, a message through the bridge's
            // `window.aluminium.postMessage`.
            Input::WebNavigate { id, url } => {
                // WebKit shows the new URL as the load starts: wait for the
                // load to end there, or to fail (a failed load's error page
                // keeps the address).
                // A navigation the app refused ends it too: nothing loads.
                let failures = self.web_view_failures_reported(*id);
                let refused = self.web_view_navigations_refused(*id);
                run_in_page(self, *id, &format!("location.href = {}", js_string(url)))?;
                let deadline = Instant::now() + WEB_LOAD_WAIT;
                let ended = |d: &GtkTestDriver| {
                    (d.web_view_url(*id).as_deref() == Some(url.as_str())
                        && d.web_view_loading(*id) == Some(false))
                        || d.web_view_failures_reported(*id) != failures
                        || d.web_view_navigations_refused(*id) != refused
                };
                while !ended(self) && Instant::now() < deadline {
                    self.pump(Duration::from_millis(20));
                }
                if !ended(self) {
                    return Err(format!(
                        "the page in {id} neither loaded {url:?}, failed nor was refused in {} s",
                        WEB_LOAD_WAIT.as_secs()
                    ));
                }
                self.pump(Duration::from_millis(50));
                Ok(())
            }
            Input::WebSetPageTitle { id, title } => {
                run_in_page(self, *id, &format!("document.title = {}", js_string(title)))?;
                self.pump(WEB_SETTLE);
                Ok(())
            }
            Input::WebPostFromPage { id, message } => {
                run_in_page(
                    self,
                    *id,
                    &format!("window.aluminium.postMessage({})", js_string(message)),
                )?;
                self.pump(WEB_SETTLE);
                Ok(())
            }
            // GTK's test driver records every OpenUrl and never opens it
            // (`GtkTestDriver::opened_urls`): interception is on from the
            // start.
            Input::InterceptOpenUrl => Ok(()),
            other => super::hooks::by_name!(self, other)
                .or_else(|| super::hooks::forward_phase_d(self, other))
                .unwrap_or_else(|| refuse_unified(other)),
        }
    }
}

/// How long a page event may take to reach the core.
/// How long a page navigation waits for its load to end or fail: a name
/// that never resolves can take the resolver's whole timeout.
const WEB_LOAD_WAIT: Duration = Duration::from_secs(20);

const WEB_SETTLE: Duration = Duration::from_millis(2000);

/// Run `script` in web view `id`'s page, returning once WebKit has.
fn run_in_page(driver: &mut GtkTestDriver, id: WidgetId, script: &str) -> Result<(), String> {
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

/// How long a resize may take to round-trip through the X server.
const RESIZE_TIMEOUT: Duration = Duration::from_secs(5);

/// The GTK driver, with window actions through the `GtkWindow`.
pub struct NativeDriver {
    pub driver: GtkTestDriver,
    /// The environment [`steady_for_capture`] holds the app in, for the
    /// shadow.
    held: Option<aluminium_core::Environment>,
    /// Cancels armed through the emulation of
    /// `respond_to_next_file_dialog(None)` (see
    /// [`NativeDriver::emulate_file_dialog_response`]).
    armed_cancels: usize,
    /// Whether file panel responses are emulated (the driver has no
    /// `respond_to_next_file_dialog`).
    emulating: bool,
    /// Armed context menu answers (`Some(path)` chooses, `None`
    /// dismisses), used in order as menus open.
    context_answers: VecDeque<ContextAnswer>,
    /// Armed alert answers, used in order as alerts open.
    alert_answers: VecDeque<AlertAnswer>,
    /// The context menus (by opening) and alerts (by id) answered.
    answered_menus: HashSet<u64>,
    answered_alerts: HashSet<u64>,
    /// Alerts a key left up (Return with no default button): each waits
    /// for the next armed answer rather than being dismissed.
    kept_alerts: HashSet<u64>,
    /// The items of the last context menu that was answered, since
    /// [`TestDriverExt::watch_context_menus`].
    opened_menu: Option<Vec<String>>,
}

/// An armed context menu answer.
#[derive(Clone, PartialEq, Debug)]
enum ContextAnswer {
    /// `Some(path)` chooses that item; `None` dismisses (Escape).
    Respond(Option<Vec<String>>),
    /// Leave the menu up, unanswered, for `context_menu_items` and
    /// captures.
    Hold,
}

/// An armed alert answer.
#[derive(Clone, Copy, PartialEq, Debug)]
enum AlertAnswer {
    /// `Some(index)` clicks that button; `None` dismisses (Escape).
    Respond(Option<usize>),
    /// Presses this key.
    Key(aluminium_core::Key),
    /// Leave the alert up, unanswered, for `expect-alert` and captures.
    Hold,
}

/// Start `app` on GTK as an app runs there, with the platform's metrics, and
/// with the headless text measurer, so that a headless reference on the same
/// metrics has the same frames: what the conformance scenarios run on.
pub fn launch_with_metrics(app: App) -> Result<NativeDriver, String> {
    let measurer = HeuristicMeasurer::for_platform(aluminium_core::Platform::Linux);
    let driver = GtkTestDriver::with_platform_metrics(app, measurer).map_err(|e| e.to_string())?;
    Ok(started(driver))
}

/// Start `app` on GTK with the headless text measurer and the core's own
/// metrics, which are a Mac's. Needs a display.
pub fn launch(app: App) -> Result<NativeDriver, String> {
    let driver = GtkTestDriver::with_measurer(app, HeuristicMeasurer).map_err(|e| e.to_string())?;
    Ok(started(driver))
}

/// [`launch`] with production metrics: Pango measures text, as the app
/// runs for a user. Its frames differ from the headless reference's, so a
/// target over it does not compare against a shadow (visual snapshots).
pub fn launch_production(app: App) -> Result<NativeDriver, String> {
    start_production(app, false)
}

/// [`launch_production`], made steady for a visual capture
/// (`steady_for_capture`), with the lines recorded with each capture. The
/// core's timers are held from before the app first runs, so none has
/// ticked when the scene starts.
pub fn launch_for_capture(app: App) -> Result<(NativeDriver, String), String> {
    let mut native = start_production(app, true)?;
    let lines = steady_for_capture(&mut native);
    Ok((native, lines))
}

fn start_production(app: App, hold_timers: bool) -> Result<NativeDriver, String> {
    let mut driver = GtkTestDriver::new(app).map_err(|e| e.to_string())?;
    driver.hold_timers(hold_timers);
    Ok(started(driver))
}

fn started(mut driver: GtkTestDriver) -> NativeDriver {
    super::start_light!(driver);
    driver.pump(super::STARTUP);
    NativeDriver {
        driver,
        held: None,
        armed_cancels: 0,
        emulating: false,
        context_answers: VecDeque::new(),
        alert_answers: VecDeque::new(),
        answered_menus: HashSet::new(),
        answered_alerts: HashSet::new(),
        kept_alerts: HashSet::new(),
        opened_menu: None,
    }
}

/// Make a visual capture deterministic (DESIGN_SYSTEM.md §9.2): animations
/// off through `gtk-enable-animations`, which the backend reports as
/// reduced motion. GTK's driver cannot hold another environment, and the
/// accent (the desktop portal's) is not read. Returns the lines recorded
/// with each capture: the accent (not reported) and the font GTK draws
/// text with (`font_line`), so a runner without the expected font shows
/// up as a layout difference.
fn steady_for_capture(native: &mut NativeDriver) -> String {
    if let Some(settings) = gtk4::Settings::default() {
        settings.set_gtk_enable_animations(false);
    }
    native.held = Some(super::steady_environment());
    native.driver.pump(super::STARTUP);
    format!("{}\n{}", super::accent_line(None), font_line())
}

/// `platform font <family> <size>`: the face fontconfig actually resolves
/// for GTK's default font (`gtk-font-name`), not the name asked for, so a
/// missing font (Cantarell substituted by DejaVu Sans) is visible.
fn font_line() -> String {
    use gtk4::pango::prelude::FontExt as _;
    use gtk4::prelude::WidgetExt as _;
    let context = gtk4::Label::new(None).pango_context();
    let asked = context.font_description();
    let resolved = asked
        .as_ref()
        .and_then(|description| context.load_font(description))
        .map(|font| font.describe());
    match (resolved, asked) {
        (Some(font), _) => format!(
            "platform font {} {}",
            font.family().map(|f| f.to_string()).unwrap_or_default(),
            font.size() / gtk4::pango::SCALE
        ),
        (None, Some(asked)) => format!("platform font not resolved (asked for {})", asked.to_str()),
        (None, None) => "platform font not reported".to_string(),
    }
}

impl BackendTestDriver for NativeDriver {
    fn pump(&mut self, max: Duration) {
        self.driver.pump(max);
        self.cancel_opened_panels();
        self.answer_menus_and_alerts();
    }
    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        self.driver.snapshot(id)
    }
    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        self.driver.perform(id, action);
    }
    fn clipboard_text(&self) -> Result<Option<String>, String> {
        BackendTestDriver::clipboard_text(&self.driver)
    }
    // The cell grid's readbacks (W6-H).
    fn cells(
        &self,
        id: WidgetId,
    ) -> aluminium_core::inspect::DriverResult<aluminium_core::inspect::CellsSnapshot> {
        BackendTestDriver::cells(&self.driver, id)
    }
    fn cell_text(&self, id: WidgetId) -> aluminium_core::inspect::DriverResult<String> {
        BackendTestDriver::cell_text(&self.driver, id)
    }
    fn presented(
        &mut self,
        id: WidgetId,
    ) -> aluminium_core::inspect::DriverResult<Vec<aluminium_core::inspect::PresentedFrame>> {
        BackendTestDriver::presented(&mut self.driver, id)
    }
    fn frame_times(
        &mut self,
    ) -> aluminium_core::inspect::DriverResult<Vec<aluminium_core::inspect::FrameTime>> {
        BackendTestDriver::frame_times(&mut self.driver)
    }
    // The native table (W6-I).
    fn table_rows(
        &self,
        id: WidgetId,
    ) -> aluminium_core::inspect::DriverResult<Vec<aluminium_core::inspect::TableRowSnapshot>> {
        BackendTestDriver::table_rows(&self.driver, id)
    }
    fn table_selection(
        &self,
        id: WidgetId,
    ) -> aluminium_core::inspect::DriverResult<aluminium_core::inspect::TableSelectionSnapshot>
    {
        BackendTestDriver::table_selection(&self.driver, id)
    }
    fn press_table_row(&mut self, id: WidgetId, index: u32) -> Result<(), String> {
        BackendTestDriver::press_table_row(&mut self.driver, id, index)
    }

    fn scroll_table(&mut self, id: WidgetId, top: u32) -> aluminium_core::inspect::DriverResult {
        BackendTestDriver::scroll_table(&mut self.driver, id, top)
    }
    fn table_rows_in_view(&self, id: WidgetId) -> aluminium_core::inspect::DriverResult<Vec<u32>> {
        BackendTestDriver::table_rows_in_view(&self.driver, id)
    }
    fn click_table_row(
        &mut self,
        id: WidgetId,
        index: u32,
        modifiers: aluminium_core::Modifiers,
    ) -> aluminium_core::inspect::DriverResult {
        BackendTestDriver::click_table_row(&mut self.driver, id, index, modifiers)
    }
}

impl NativeDriver {
    /// The inputs GTK's driver takes in another form: armed context menu
    /// and alert answers (kept here, used as each opens, see
    /// [`answer_menus_and_alerts`](Self::answer_menus_and_alerts)), a
    /// secondary click (GTK's `secondary_click` clicks the widget's
    /// centre: it takes no point), and pointer input in window
    /// coordinates (GTK's takes a widget's). Then the file dialog
    /// emulation. Everything else goes to the hooks.
    fn adapt_input(&mut self, input: &Input) -> Option<Result<(), String>> {
        Some(match input {
            Input::RespondToNextContextMenu(response) => {
                self.context_answers
                    .push_back(ContextAnswer::Respond(response.clone()));
                Ok(())
            }
            Input::HoldNextContextMenu => {
                self.context_answers.push_back(ContextAnswer::Hold);
                Ok(())
            }
            Input::RespondToNextAlert(response) => {
                self.alert_answers.push_back(match response {
                    AlertResponse::Button(index) => AlertAnswer::Respond(Some(*index)),
                    // The driver answers `None` by pressing Escape, with
                    // real input.
                    AlertResponse::Key(aluminium_core::Key::Escape) | AlertResponse::Dismiss => {
                        AlertAnswer::Respond(None)
                    }
                    AlertResponse::Key(key) => AlertAnswer::Key(*key),
                    AlertResponse::Hold => AlertAnswer::Hold,
                });
                Ok(())
            }
            Input::SecondaryClick { id, .. } => self.driver.secondary_click(*id),
            Input::PointerMove {
                window,
                x,
                y,
                modifiers,
            } => {
                if *modifiers != Modifiers::NONE {
                    return Some(Err(
                        "GtkTestDriver::pointer_move moves with no modifiers held".into(),
                    ));
                }
                self.pointer_to(*window, *x, *y)
            }
            Input::PointerDown {
                window,
                x,
                y,
                press,
            }
            | Input::PointerUp {
                window,
                x,
                y,
                press,
            } => {
                if press.modifiers != Modifiers::NONE {
                    return Some(Err(
                        "GtkTestDriver::pointer_button presses with no modifiers held".into(),
                    ));
                }
                let button = match press.button {
                    PointerButton::Primary => 1,
                    PointerButton::Middle => 2,
                    PointerButton::Secondary => 3,
                    other => return Some(Err(format!("cannot synthesize {other:?} presses"))),
                };
                let down = matches!(input, Input::PointerDown { .. });
                self.pointer_to(*window, *x, *y)
                    .and_then(|()| self.driver.pointer_button(button, down))
            }
            other => return self.emulate_file_dialog_response(other),
        })
    }

    /// Move the pointer to `(x, y)` in `window`'s content: GTK's
    /// `pointer_move` takes a widget's coordinates, so through the first
    /// mapped widget of the window, offset by where it sits in the
    /// window's root canvas.
    fn pointer_to(&mut self, window: WindowId, x: f32, y: f32) -> Result<(), String> {
        use gtk4::graphene::Point;
        let native = self
            .driver
            .window(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        let canvas = native
            .child()
            .and_then(|child| find_by_type(&child, CANVAS_TYPE))
            .ok_or("the window has no canvas")?;
        let window_widget: gtk4::Widget = native.upcast();
        let (id, origin) = self
            .driver
            .widgets()
            .into_iter()
            .find_map(|(id, _)| {
                let widget = self.driver.native_widget(id)?;
                let root: gtk4::Widget = widget.root()?.upcast();
                if root != window_widget || !widget.is_mapped() {
                    return None;
                }
                Some((id, widget.compute_point(&canvas, &Point::zero())?))
            })
            .ok_or("the window has no mapped widget")?;
        self.driver.pointer_move(id, x - origin.x(), y - origin.y())
    }

    /// Answer each context menu and alert that has opened with the next
    /// armed answer, or dismiss it when none is armed (the hooks'
    /// contract). An answer is used once it succeeds: one whose menu or
    /// dialog is not ready yet is tried again on the next pump.
    fn answer_menus_and_alerts(&mut self) {
        if let Some((_, opening)) = self.driver.context_menu() {
            if !self.answered_menus.contains(&opening) {
                let answer = self
                    .context_answers
                    .front()
                    .cloned()
                    .unwrap_or(ContextAnswer::Respond(None));
                // Read while it is open: answering closes it.
                let items = menu_items(&self.driver.context_menu_lines());
                let done = match &answer {
                    // Held: counted as answered, and left up.
                    ContextAnswer::Hold => Ok(()),
                    ContextAnswer::Respond(Some(path)) => {
                        let path: Vec<&str> = path.iter().map(String::as_str).collect();
                        self.driver.choose_context_menu_item(&path)
                    }
                    ContextAnswer::Respond(None) => self.driver.dismiss_context_menu(),
                };
                if done.is_ok() {
                    self.context_answers.pop_front();
                    self.answered_menus.insert(opening);
                    self.opened_menu = Some(items);
                    self.driver.pump(Duration::from_millis(50));
                }
            }
        }
        for (id, _, _) in self.driver.alerts() {
            if self.answered_alerts.contains(&id)
                || (self.kept_alerts.contains(&id) && self.alert_answers.is_empty())
            {
                continue;
            }
            let answer = self
                .alert_answers
                .front()
                .copied()
                .unwrap_or(AlertAnswer::Respond(None));
            let answered = match answer {
                // Held: counted as answered, and left up.
                AlertAnswer::Hold => true,
                AlertAnswer::Respond(button) => self.driver.respond_to_alert(id, button).is_ok(),
                AlertAnswer::Key(key) => {
                    if self.driver.press_alert_key(id, key).is_ok() {
                        self.alert_answers.pop_front();
                        self.driver.pump(Duration::from_millis(50));
                        if self.driver.alert_title(id).is_some() {
                            self.kept_alerts.insert(id);
                        } else {
                            self.answered_alerts.insert(id);
                        }
                    }
                    continue;
                }
            };
            if answered {
                self.alert_answers.pop_front();
                self.answered_alerts.insert(id);
                self.driver.pump(Duration::from_millis(50));
            }
        }
    }

    /// Until `GtkTestDriver` has `respond_to_next_file_dialog` itself, arm
    /// a cancel with the hook it has: the next action's panel is cancelled
    /// through `cancel_file_dialogs` once it opens. Choosing paths needs
    /// the real hook, so `Some(paths)` falls through to it (and fails as a
    /// missing hook until it exists).
    fn emulate_file_dialog_response(&mut self, input: &Input) -> Option<Result<(), String>> {
        use super::hooks::{missing_hook_name, HookOutput as _};
        let Input::RespondToNextFileDialog(None) = input else {
            return None;
        };
        let real = self.driver.respond_to_next_file_dialog(None).into_hook();
        match real {
            Err(e) if missing_hook_name(&e).is_some() => {
                self.emulating = true;
                self.armed_cancels += 1;
                Some(Ok(()))
            }
            other => Some(other),
        }
    }

    /// While emulating: press Cancel on each panel that has opened, using
    /// up one armed response per panel. GTK's panel is not modal to the
    /// test, so it is answered once it is open, never by an action that
    /// opened none. A panel opened with nothing armed is cancelled too, as
    /// the hook's contract says.
    fn cancel_opened_panels(&mut self) {
        if !self.emulating {
            return;
        }
        let open = self.driver.open_file_dialogs();
        if open > 0 {
            self.armed_cancels = self.armed_cancels.saturating_sub(open);
            self.driver.cancel_file_dialogs();
            // The completions arrive on the next pump.
            self.driver.pump(Duration::from_millis(50));
        }
    }

    /// The content area of a window: the backend's root canvas. The
    /// window's child may wrap it (with a menu bar above it since WS-6C),
    /// so the canvas is found by type, breadth first; a window with no
    /// canvas falls back to its child, then to itself.
    fn content_size(window: &gtk4::ApplicationWindow) -> (f32, f32) {
        let size = |w: &gtk4::Widget| (w.width() as f32, w.height() as f32);
        match window.child() {
            Some(child) => find_by_type(&child, CANVAS_TYPE)
                .map(|canvas| size(&canvas))
                .unwrap_or_else(|| size(&child)),
            None => (window.width() as f32, window.height() as f32),
        }
    }
}

impl TestDriverExt for NativeDriver {
    fn try_perform(&mut self, id: WidgetId, action: NativeAction) -> Result<(), String> {
        self.driver.try_perform(id, action)
    }

    /// The context menu on screen in `window`: its top-level items, a
    /// submenu's title followed by ` ▸` (`GtkTestDriver::context_menu_lines`,
    /// without shortcuts).
    fn context_menu_items(&self, window: WindowId) -> Option<Option<Vec<String>>> {
        use gtk4::prelude::{Cast as _, WidgetExt as _};
        let in_window = self.driver.context_menu_popover().is_some_and(|popover| {
            let root = popover.parent().and_then(|p| p.root());
            let native = self.driver.window(window);
            match (root, native) {
                (Some(root), Some(native)) => {
                    root.upcast::<gtk4::Widget>() == native.upcast::<gtk4::Widget>()
                }
                _ => false,
            }
        });
        if !in_window {
            return Some(None);
        }
        Some(Some(menu_items(&self.driver.context_menu_lines())))
    }

    /// The alerts on screen for `window`, oldest first
    /// (`GtkTestDriver::alerts` and `alert_title`).
    fn alert_titles(&self, window: WindowId) -> Option<Vec<String>> {
        let mut shown: Vec<(u64, String)> = self
            .driver
            .alerts()
            .into_iter()
            .filter(|(_, w, _)| *w == Some(window))
            .filter_map(|(id, _, _)| Some((id, self.driver.alert_title(id)?)))
            .collect();
        shown.sort();
        Some(shown.into_iter().map(|(_, title)| title).collect())
    }

    /// Timers run during it, also in a capture (`steady_for_capture`).
    fn advance(&mut self, ms: u64) {
        let held = self.driver.timers_held();
        self.driver.hold_timers(false);
        let deadline = std::time::Instant::now() + Duration::from_millis(ms);
        while std::time::Instant::now() < deadline {
            self.pump(deadline.saturating_duration_since(std::time::Instant::now()));
        }
        self.driver.hold_timers(held);
    }

    fn wheel(&mut self, window: WindowId, at: (f32, f32), notches: i32) -> Result<(), String> {
        self.driver
            .wheel(window, at, notches > 0, notches.unsigned_abs())
    }

    /// Whether any of the widget shows through every scroll view around
    /// it (`shown_through_scroll_views`).
    fn scrolled_into_view(&self, id: WidgetId) -> Option<bool> {
        shown_through_scroll_views(&self.driver.native_widget(id)?)
    }

    fn watch_context_menus(&mut self) -> Result<(), String> {
        self.opened_menu = None;
        Ok(())
    }

    fn opened_context_menu(&mut self) -> Result<Option<Vec<String>>, String> {
        Ok(self.opened_menu.clone())
    }

    /// The metrics the backend's core lays out with (`UiCore::metrics`).
    fn installed_metrics(&self) -> Option<std::rc::Rc<dyn aluminium_core::PlatformMetrics>> {
        Some(self.driver.core().metrics())
    }

    /// GTK maps the widget's allocation origin (`compute_point`, which
    /// counts each viewport's scroll offset and where a paned placed its
    /// children) into the coordinate space of the top-level frames: that of
    /// the parent of the outermost widget above it, the space the driver's
    /// frames are read in. The size is the driver's frame's.
    fn window_frame(&self, id: WidgetId) -> Option<Result<aluminium_core::Rect, String>> {
        let widget = self.driver.native_widget(id)?;
        let size = self.driver.snapshot(id)?.frame;
        let natives: Vec<gtk4::Widget> = self
            .driver
            .widgets()
            .into_iter()
            .filter_map(|(w, _)| self.driver.native_widget(w))
            .collect();
        let mut outermost = widget.clone();
        let mut up = widget.parent();
        while let Some(ancestor) = up {
            if natives.contains(&ancestor) {
                outermost = ancestor.clone();
            }
            up = ancestor.parent();
        }
        let Some(base) = outermost.parent() else {
            return Some(Err(format!("{id}'s widget is not in a window")));
        };
        // A widget's own coordinates start inside its CSS margin, border
        // and padding; step back out to its allocation's origin, as the
        // driver's frames do. (`GtkStyleContext` is deprecated, but it is
        // the only way to read the computed boxes.)
        #[allow(deprecated)]
        let (dx, dy) = {
            let style = widget.style_context();
            let (m, b, p) = (style.margin(), style.border(), style.padding());
            (
                f32::from(m.left() + b.left() + p.left()),
                f32::from(m.top() + b.top() + p.top()),
            )
        };
        let Some(origin) = widget.compute_point(&base, &gtk4::graphene::Point::new(-dx, -dy))
        else {
            return Some(Err(format!("GTK cannot map {id} into its window")));
        };
        Some(Ok(aluminium_core::Rect::new(
            origin.x(),
            origin.y(),
            size.width,
            size.height,
        )))
    }

    /// The insets GTK reported to its core (a full-size window's header
    /// bar band), from the driver's `reported_window_insets` by name.
    fn window_insets(&self, window: WindowId) -> Option<aluminium_core::WindowInsets> {
        #[allow(unused_imports)]
        use super::hooks::DriverHooks as _;
        self.driver.reported_window_insets(window)
    }

    /// The messages the page received, from the driver's
    /// `page_messages(&self, WidgetId) -> Option<Vec<String>>` by name: not
    /// read back until the backend's bridge logs them.
    fn web_messages(&self, id: WidgetId) -> Option<Vec<String>> {
        #[allow(unused_imports)]
        use super::hooks::DriverHooks as _;
        self.driver.page_messages(id)
    }

    /// The failures the backend reported, waiting for a load to give up.
    fn web_failures(
        &mut self,
        id: WidgetId,
        at_least: u32,
        timeout: std::time::Duration,
    ) -> Option<u32> {
        let driver = &mut self.driver;
        let deadline = std::time::Instant::now() + timeout;
        while driver.web_view_failures_reported(id) < at_least
            && std::time::Instant::now() < deadline
        {
            driver.pump(std::time::Duration::from_millis(20));
        }
        // A failure more than asked for arrives too.
        driver.pump(std::time::Duration::from_millis(200));
        Some(driver.web_view_failures_reported(id))
    }

    /// The URLs `OpenUrl` asked to open, from the driver's `opened_urls`
    /// by name (a missing hook until it has one).
    fn opened_urls(&self) -> Result<Vec<String>, String> {
        super::hooks::opened_urls_by_name!(self.driver)
    }

    /// What the backend declared to its core, for the shadow.
    fn capabilities(&self) -> Option<aluminium_core::Capabilities> {
        Some(self.driver.core().capabilities())
    }

    fn held_environment(&self) -> Option<aluminium_core::Environment> {
        self.held
    }

    /// The widgets the driver's core holds, in its own numbering.
    fn core_order(&self) -> Option<crate::driver::CoreOrder> {
        Some(self.driver.core().document_order())
    }

    /// Every widget whose GTK widget is in one of `windows`, parented to
    /// the nearest ancestor that is another widget's (a scroll's content
    /// when that widget is a scroll), or to the window when there is none.
    fn native_tree(&self, windows: &[WindowId]) -> Option<Vec<(WidgetId, Option<NativeParent>)>> {
        let widgets: Vec<(WidgetId, WidgetKind, gtk4::Widget)> = self
            .driver
            .widgets()
            .into_iter()
            .filter_map(|(id, kind)| Some((id, kind, self.driver.native_widget(id)?)))
            .collect();
        let natives: Vec<(WindowId, gtk4::Widget)> = windows
            .iter()
            .filter_map(|&w| Some((w, self.driver.window(w)?.upcast())))
            .collect();
        let mut out = Vec::new();
        for (id, _, widget) in &widgets {
            let mut parent = None;
            let mut up = widget.parent();
            let mut top = widget.clone();
            while let Some(ancestor) = up {
                if parent.is_none() {
                    parent = widgets
                        .iter()
                        .find(|(_, _, w)| *w == ancestor)
                        .map(|(p, kind, _)| match kind {
                            WidgetKind::Scroll => NativeParent::ScrollContent(*p),
                            _ => NativeParent::SurfaceContent(*p),
                        });
                }
                up = ancestor.parent();
                top = ancestor;
            }
            let Some((window, _)) = natives.iter().find(|(_, w)| *w == top) else {
                continue;
            };
            out.push((*id, Some(parent.unwrap_or(NativeParent::Window(*window)))));
        }
        Some(out)
    }

    /// Resize with `set_default_size` and wait for the window manager's
    /// answer to reach the core as `WindowResized`; close through
    /// `close-request`, as the window manager does.
    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        if self.driver.window(window).is_none() {
            return;
        }
        match action {
            WindowAction::Resize { width, height } => {
                self.driver.clear_events();
                // The driver resizes by the content's difference: the
                // default size also counts the header bar, the menu bar
                // and the client-side frame (WS-6D).
                if BackendTestDriver::resize_window(&mut self.driver, window, *width, *height)
                    .is_err()
                {
                    return;
                }
                let want = (*width, *height);
                let deadline = Instant::now() + RESIZE_TIMEOUT;
                while Instant::now() < deadline {
                    self.driver.pump(Duration::from_millis(20));
                    let resized = self.driver.events().iter().any(|e| {
                        matches!(e, Event::WindowResized { window: w, width, height }
                            if *w == window && (*width, *height) == want)
                    });
                    if resized {
                        break;
                    }
                }
            }
            WindowAction::RequestClose => self.driver.request_close(window),
        }
    }

    fn window_content_limit(&self, window: WindowId) -> Option<(f32, f32)> {
        let native = self.driver.window(window)?;
        let area = self.driver.window_work_area(window)?;
        let (width, height) = Self::content_size(&native);
        Some((
            width + (area.width() - native.width()) as f32,
            height + (area.height() - native.height()) as f32,
        ))
    }

    fn window(&self, window: WindowId) -> WindowReadback {
        match self.driver.window(window) {
            Some(native) => {
                let (width, height) = Self::content_size(&native);
                WindowReadback::Native {
                    title: native.title().map(|t| t.to_string()).unwrap_or_default(),
                    width,
                    height,
                    open: native.is_visible(),
                }
            }
            None => WindowReadback::Native {
                title: String::new(),
                width: 0.0,
                height: 0.0,
                open: false,
            },
        }
    }

    /// The window rendered through a `GtkWidgetPaintable` with its own GSK
    /// renderer (in process, nothing read back from the screen), at the
    /// surface's scale, cropped to the part of the root canvas the window
    /// shows (`visible_content`). Not the backend
    /// driver's capture, which is only what the app drew: transparent where
    /// the window's background shows (white text on white in a dark
    /// window), and without an alert libadwaita draws inside the window,
    /// over that content. A held popover or dialog has a surface of its
    /// own and is drawn over, at the same scale. The
    /// capture changes no state: focus stays where it is, and the caret,
    /// which blinks, is made transparent by a style provider installed for
    /// the capture only.
    fn capture(&mut self, window: WindowId) -> Result<crate::visual::Image, String> {
        let native = self
            .driver
            .window(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        let display = gtk4::prelude::WidgetExt::display(&native);
        let caret = gtk4::CssProvider::new();
        caret.load_from_string("* { caret-color: transparent; }");
        gtk4::style_context_add_provider_for_display(
            &display,
            &caret,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 1,
        );
        let painted = self.wait_until_painted(native.upcast_ref());
        // Once it has painted: a layout still pending would move the content.
        let visible = visible_content(&native);
        let scale = native
            .surface()
            .map_or(1.0, |surface| surface.scale() as f32);
        let image = visible
            .as_ref()
            .map_err(String::clone)
            .and_then(|visible| paint(native.upcast_ref(), visible, scale));
        gtk4::style_context_remove_provider_for_display(&display, &caret);
        painted?;
        let mut image = image?;
        image.source = Some(crate::visual::capture::in_process("GtkWidgetPaintable"));
        let visible = visible?;
        // Without libadwaita a held alert is a window of its own: draw it
        // centred over this one, where a compositing window manager attaches
        // a modal dialog (under Xvfb with none, GTK leaves it at the screen's
        // origin).
        let held: Vec<gtk4::Window> = self
            .driver
            .alerts()
            .into_iter()
            .filter(|(_, w, _)| *w == Some(window))
            .filter_map(|(id, _, _)| self.driver.alert_window(id))
            .collect();
        // A held context menu is a popover: draw it where GTK put it, below
        // its point or, near an edge of the screen, elsewhere.
        if let (Some(Some(_)), Some(popover)) = (
            self.context_menu_items(window),
            self.driver.context_menu_popover(),
        ) {
            self.wait_until_painted(popover.upcast_ref())?;
            let own = own_bounds(popover.upcast_ref())?;
            let top = paint(popover.upcast_ref(), &own, scale)?;
            let at = popup_origin(&popover, &native)?;
            let (x, y) = placed(
                (at.0 + f64::from(own.x()), at.1 + f64::from(own.y())),
                (f64::from(visible.x()), f64::from(visible.y())),
                f64::from(scale),
            );
            image.draw_over(&top, x, y);
        }
        for dialog in held {
            self.wait_until_painted(dialog.upcast_ref())?;
            let own = own_bounds(dialog.upcast_ref())?;
            let top = paint(dialog.upcast_ref(), &own, scale)?;
            let x = (i64::from(image.width) - i64::from(top.width)) / 2;
            let y = (i64::from(image.height) - i64::from(top.height)) / 2;
            image.draw_over(&top, x, y);
        }
        Ok(image)
    }

    hooked_methods!(driver, before_input = adapt_input);
}

/// How long a window may take to paint a frame: far more than a loaded
/// machine needs, so running out means it never will.
const PAINT_TIMEOUT: Duration = Duration::from_secs(10);

impl NativeDriver {
    /// Pump until `widget`'s window has painted a frame that began after now
    /// (with whatever was changed just before, styles included) and nothing
    /// in it waits to be laid out again.
    ///
    /// GTK draws nothing of a widget whose allocation is pending
    /// (`gtk_widget_snapshot` returns early), and any queued resize marks
    /// the window's own. A capture after a fixed time therefore came out
    /// empty ("the window painted nothing") whenever a slow frame left a
    /// resize queued (#80's first run, `gallery.feedback-toast.dark`).
    fn wait_until_painted(&mut self, widget: &gtk4::Widget) -> Result<(), String> {
        use std::{cell::Cell, rc::Rc};
        let clock = widget
            .frame_clock()
            .ok_or("the window has no frame clock: it is not realized")?;
        let frame = Rc::new(Cell::new(false));
        let seen = frame.clone();
        let handler = clock.connect_after_paint(move |_| seen.set(true));
        widget.queue_draw();
        let deadline = Instant::now() + PAINT_TIMEOUT;
        let painted = loop {
            if frame.get() && paints(widget) {
                break true;
            }
            if Instant::now() >= deadline {
                break false;
            }
            self.driver.pump(Duration::from_millis(5));
        };
        clock.disconnect(handler);
        if painted {
            return Ok(());
        }
        Err(format!(
            "the window painted nothing for {} s ({}, mapped: {})",
            PAINT_TIMEOUT.as_secs(),
            if frame.get() {
                "its layout stayed pending"
            } else {
                "no frame was drawn"
            },
            widget.is_mapped()
        ))
    }
}

/// Whether `widget` draws anything now: not while its layout is pending.
fn paints(widget: &gtk4::Widget) -> bool {
    let snapshot = gtk4::Snapshot::new();
    gtk4::WidgetPaintable::new(Some(widget)).snapshot(
        &snapshot,
        f64::from(widget.width()),
        f64::from(widget.height()),
    );
    snapshot.to_node().is_some()
}

/// What `widget` paints, in its own coordinates: a window's or a popover's
/// frame included (GTK draws a window's where the display does not
/// composite), which its width and height leave out.
fn own_bounds(widget: &gtk4::Widget) -> Result<gtk4::graphene::Rect, String> {
    widget
        .compute_bounds(widget)
        .ok_or_else(|| "the widget has no bounds".into())
}

/// The part of the window's root canvas that the window shows, in the
/// window's coordinates. A window smaller than its content (a tiling window
/// manager minds no minimum) still gives the canvas the size it needs, over
/// the window's edges, and nothing is painted there.
fn visible_content(native: &gtk4::ApplicationWindow) -> Result<gtk4::graphene::Rect, String> {
    use gtk4::graphene;
    let canvas = native
        .child()
        .and_then(|child| find_by_type(&child, CANVAS_TYPE).or(Some(child)))
        .ok_or("the window has no content")?;
    let mut visible = canvas
        .compute_bounds(native)
        .ok_or("the canvas is not inside its window")?;
    let mut clips = vec![graphene::Rect::new(
        0.0,
        0.0,
        native.width() as f32,
        native.height() as f32,
    )];
    let mut above = canvas.parent();
    while let Some(widget) = above.filter(|w| w != native) {
        if widget.overflow() == gtk4::Overflow::Hidden {
            clips.extend(widget.compute_bounds(native));
        }
        above = widget.parent();
    }
    for clip in clips {
        visible = visible
            .intersection(&clip)
            .ok_or("the window shows none of its content")?;
    }
    Ok(visible)
}

/// Where `popover`'s own coordinates start in `window`'s, as GTK placed it.
fn popup_origin(
    popover: &gtk4::PopoverMenu,
    window: &gtk4::ApplicationWindow,
) -> Result<(f64, f64), String> {
    let popup = popover
        .surface()
        .and_downcast::<gtk4::gdk::Popup>()
        .ok_or("the popover has no popup surface")?;
    // Each widget's place in its own surface: its shadow comes before it.
    let (inner, outer) = (popover.surface_transform(), window.surface_transform());
    Ok((
        f64::from(popup.position_x()) + inner.0 - outer.0,
        f64::from(popup.position_y()) + inner.1 - outer.1,
    ))
}

/// The device pixel at which something at `at` goes in a picture that
/// starts at `origin` (both in points) and has `scale` pixels per point.
fn placed(at: (f64, f64), origin: (f64, f64), scale: f64) -> (i64, i64) {
    (
        ((at.0 - origin.0) * scale).round() as i64,
        ((at.1 - origin.1) * scale).round() as i64,
    )
}

/// The pixels `points` take at `scale`.
fn device_size(points: (f32, f32), scale: f32) -> (f32, f32) {
    (
        (points.0 * scale).round().max(1.0),
        (points.1 * scale).round().max(1.0),
    )
}

/// The part `area` of a window, dialog or popover (in its own coordinates),
/// rendered in process by its own renderer at `scale` pixels per point. For
/// one drawn over another that is the other's scale, not its own: a widget
/// knows only a whole number, 2 on a display at 1.25.
fn paint(
    widget: &gtk4::Widget,
    area: &gtk4::graphene::Rect,
    scale: f32,
) -> Result<crate::visual::Image, String> {
    use gtk4::{gdk, graphene};
    let own = own_bounds(widget)?;
    let paintable = gtk4::WidgetPaintable::new(Some(widget));
    let snapshot = gtk4::Snapshot::new();
    snapshot.scale(scale, scale);
    paintable.snapshot(&snapshot, f64::from(own.width()), f64::from(own.height()));
    let node = snapshot.to_node().ok_or("the window painted nothing")?;
    let renderer = widget
        .native()
        .and_then(|n| n.renderer())
        .ok_or("the window has no renderer")?;
    let (width, height) = device_size((area.width(), area.height()), scale);
    let viewport = graphene::Rect::new(
        ((area.x() - own.x()) * scale).round(),
        ((area.y() - own.y()) * scale).round(),
        width,
        height,
    );
    let texture: gdk::Texture = renderer.render_texture(&node, Some(&viewport));
    image_of_texture(&texture, scale)
}

/// The top-level items of a context menu from its lines
/// (`GtkTestDriver::context_menu_lines`): the unindented lines without
/// separators and shortcuts (` [<Primary>c]`), a submenu's title (one
/// followed by indented lines) with ` ▸`, as the reference lists them.
fn menu_items(lines: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if line.starts_with(' ') || line == "---" {
            continue;
        }
        let title = match line.rfind(" [") {
            Some(at) if line.ends_with(']') => &line[..at],
            _ => line.as_str(),
        };
        let submenu = lines.get(i + 1).is_some_and(|next| next.starts_with("  "));
        out.push(if submenu {
            format!("{title} ▸")
        } else {
            title.to_string()
        });
    }
    out
}

/// A texture's pixels, un-premultiplied (GDK_MEMORY_DEFAULT: B, G, R, A).
fn image_of_texture(
    texture: &gtk4::gdk::Texture,
    scale: f32,
) -> Result<crate::visual::Image, String> {
    use gtk4::prelude::TextureExt as _;
    let (w, h) = (texture.width() as usize, texture.height() as usize);
    let stride = w * 4;
    let mut data = vec![0u8; stride * h];
    texture.download(&mut data, stride);
    let mut pixels = Vec::with_capacity(w * h * 4);
    for px in data.as_chunks::<4>().0 {
        let [b, g, r, a] = *px;
        let un = |c: u8| match a {
            0 => 0,
            a => ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8,
        };
        pixels.extend_from_slice(&[un(r), un(g), un(b), a]);
    }
    Ok(crate::visual::Image {
        width: w as u32,
        height: h as u32,
        scale,
        pixels,
        source: None,
    })
}

/// Whether some of `widget` shows through every scrolled window around it:
/// what is left of it inside the innermost one's rectangle (the part its
/// current offset shows), then inside the next one's, and so on outwards.
/// Each is clipped by the one inside, so overlapping each on its own is not
/// enough. In the window's coordinates.
fn shown_through_scroll_views(widget: &gtk4::Widget) -> Option<bool> {
    let window: gtk4::Widget = widget.root()?.upcast();
    let mut shown = widget.compute_bounds(&window)?;
    let scroll_type = gtk4::ScrolledWindow::static_type();
    let mut above = widget.parent();
    while let Some(scroll) = above.and_then(|w| w.ancestor(scroll_type)) {
        let Some(rest) = shown.intersection(&scroll.compute_bounds(&window)?) else {
            return Some(false);
        };
        if rest.width() <= 0.0 || rest.height() <= 0.0 {
            return Some(false);
        }
        shown = rest;
        above = scroll.parent();
    }
    Some(true)
}

/// The GType name of the backend's canvas (`aluminium-gtk`'s
/// `linux/canvas.rs`), which every window's content and every surface's
/// content is laid out in.
const CANVAS_TYPE: &str = "AluminiumCanvas";

/// The first widget whose type is named `type_name`, at or under `widget`,
/// breadth first.
fn find_by_type(widget: &gtk4::Widget, type_name: &str) -> Option<gtk4::Widget> {
    let mut queue = std::collections::VecDeque::from([widget.clone()]);
    while let Some(w) = queue.pop_front() {
        if w.type_().name() == type_name {
            return Some(w);
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            queue.push_back(c);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a display at 1.25 a popover is drawn over the capture at 1.25, not
    /// at the 2 its widget reports, and where GTK put it: CI's displays are
    /// all at 1.
    #[test]
    fn an_overlay_takes_the_captures_scale_and_its_own_place() {
        assert_eq!(device_size((172.0, 92.0), 1.25), (215.0, 115.0));
        assert_eq!(device_size((172.0, 92.0), 1.0), (172.0, 92.0));
        // At (100, 60) in the window, whose content starts at (12, 48).
        assert_eq!(placed((100.0, 60.0), (12.0, 48.0), 1.25), (110, 15));
        // Content that runs over the window's edge starts at the edge.
        assert_eq!(placed((100.0, 60.0), (0.0, 0.0), 1.25), (125, 75));
        // Moved up and left of the content by a screen edge.
        assert_eq!(placed((4.0, 40.0), (12.0, 48.0), 2.0), (-16, -16));
    }

    /// Shortcuts and separators dropped, submenus marked, nested items
    /// left out: the reference's list.
    #[test]
    fn a_menus_lines_give_its_top_level_items() {
        let lines: Vec<String> = [
            "Copy [<Primary>c]",
            "---",
            "Share",
            "  Mail",
            "  Messages",
            "Rename",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(menu_items(&lines), ["Copy", "Share ▸", "Rename"]);
    }

    /// Run `test` on the one thread that owns GTK in this process, and
    /// return once it is done, with its panic if it had one. GTK belongs to
    /// the thread that initialises it first, and the test harness gives
    /// each test a thread of its own: a second `gtk4::init()` elsewhere
    /// panics or, at the same moment as the first, aborts the process. Asked
    /// once, too: without a display a second attempt crashes inside GTK.
    /// Skipped, with a note, without a display.
    fn on_gtk_thread(test: impl FnOnce() + Send + 'static) {
        type Job = Box<dyn FnOnce(bool) + Send>;
        static JOBS: std::sync::OnceLock<std::sync::mpsc::Sender<Job>> = std::sync::OnceLock::new();
        let jobs = JOBS.get_or_init(|| {
            let (jobs, queue) = std::sync::mpsc::channel::<Job>();
            std::thread::spawn(move || {
                let display = gtk4::init().is_ok();
                queue.into_iter().for_each(|job| job(display));
            });
            jobs
        });
        let (done, finished) = std::sync::mpsc::channel();
        let job = move |display: bool| {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if !display {
                    eprintln!("no display: skipped");
                    return;
                }
                test();
            }));
            let _ = done.send(outcome);
        };
        jobs.send(Box::new(job)).expect("the GTK thread runs");
        if let Err(panic) = finished.recv().expect("the test ran") {
            std::panic::resume_unwind(panic);
        }
    }

    /// A tall child of a scroll view inside another: shown only when what
    /// the inner one shows of it is also inside what the outer one shows,
    /// not when it overlaps each on its own. Needs a display; skipped
    /// without one.
    #[test]
    fn a_widget_in_nested_scroll_views_shows_only_through_both() {
        on_gtk_thread(nested_scroll_views);
    }

    fn nested_scroll_views() {
        // The outer view shows 0..200; the inner one is 100 high, `gap`
        // below the outer content's top; the child is 1200 high, scrolled
        // 500 into the inner view.
        let case = |gap: i32| {
            let child = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            child.set_size_request(100, 1200);
            let inner = gtk4::ScrolledWindow::new();
            inner.set_size_request(150, 100);
            inner.set_child(Some(&child));
            let spacer = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            spacer.set_size_request(150, gap);
            let column = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            column.append(&spacer);
            column.append(&inner);
            let spare = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            spare.set_size_request(150, 600);
            column.append(&spare);
            let outer = gtk4::ScrolledWindow::new();
            outer.set_child(Some(&column));
            let window = gtk4::Window::builder()
                .default_width(200)
                .default_height(200)
                .child(&outer)
                .build();
            window.present();
            let settle = |ms: u64| {
                let until = Instant::now() + Duration::from_millis(ms);
                while Instant::now() < until {
                    gtk4::glib::MainContext::default().iteration(false);
                }
            };
            settle(300);
            inner.vadjustment().set_value(500.0);
            settle(200);
            let shown = shown_through_scroll_views(child.upcast_ref());
            window.destroy();
            shown
        };
        // Inner view at 400..500: the child overlaps it and the outer view
        // (-100..1100), but none of it shows.
        assert_eq!(case(400), Some(false));
        assert_eq!(case(50), Some(true), "inner view at 50..150");
    }

    /// With a menu bar (WS-6C), the window's child is a vertical box: the
    /// menu bar, then the canvas. The search must find the widget of the
    /// canvas's type under the box, not stop at the box. A drawing area
    /// stands in for the canvas. Needs a display; skipped without one.
    #[test]
    fn the_root_canvas_is_found_under_a_menu_bar_box() {
        on_gtk_thread(root_canvas_under_a_menu_bar_box);
    }

    fn root_canvas_under_a_menu_bar_box() {
        let canvas = gtk4::DrawingArea::new();
        let menu_bar = gtk4::Label::new(Some("menu"));
        let layout = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        layout.append(&menu_bar);
        layout.append(&canvas);
        let found = find_by_type(layout.upcast_ref(), "GtkDrawingArea").expect("the canvas");
        assert_eq!(found, canvas.upcast::<gtk4::Widget>());
        assert!(find_by_type(menu_bar.upcast_ref(), "GtkDrawingArea").is_none());
    }
}
