//! WS-6E's [`GtkTestDriver`] hooks: web views, log views, status items,
//! quit requests, the clipboard and opened URLs.
//!
//! Status items are driven as a tray host drives them: D-Bus calls from a
//! connection of the test's own to the item's name on the session bus,
//! answered by the backend's handlers on the main loop the driver pumps.

use super::driver::GtkTestDriver;
use super::native::Native;
use super::status_item;
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::protocol::{PointerButton, StatusItemId, WidgetId};
use gtk4::gio;
use gtk4::glib;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How long a D-Bus round trip or a page script may take.
const ROUND_TRIP: Duration = Duration::from_secs(5);

/// A style on the display that hides overlay scroll bars, until dropped.
pub(super) struct ScrollBarsHidden(gtk4::gdk::Display, gtk4::CssProvider);

impl ScrollBarsHidden {
    fn new() -> Option<Self> {
        let display = gtk4::gdk::Display::default()?;
        let css = gtk4::CssProvider::new();
        css.load_from_string("scrollbar.overlay-indicator { opacity: 0; transition: none; }");
        let priority = gtk4::STYLE_PROVIDER_PRIORITY_USER + 1;
        gtk4::style_context_add_provider_for_display(&display, &css, priority);
        Some(Self(display, css))
    }
}

impl Drop for ScrollBarsHidden {
    fn drop(&mut self) {
        gtk4::style_context_remove_provider_for_display(&self.0, &self.1);
    }
}

/// What a log view did, for tests that check only appended text is ever
/// inserted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LogCounters {
    /// Characters GTK inserted into the buffer (`insert-text`), by any
    /// means.
    pub inserted: usize,
    /// Characters GTK deleted from the buffer (`delete-range`), by any
    /// means.
    pub deleted: usize,
    /// `Text` props that replaced text the log held.
    pub replacements: usize,
    /// Lines the cap deleted.
    pub trimmed: usize,
    /// Scrolls to the end the log asked for.
    pub follow_scrolls: usize,
    /// Lines shown, as the contract counts them.
    pub lines: usize,
    /// Whether the view shows its last line.
    pub at_end: bool,
}

impl GtkTestDriver {
    /// Run the main context until `done` is true or `max` passes.
    pub(super) fn pump_until_flag(&mut self, max: Duration, done: impl Fn() -> bool) -> bool {
        let context = glib::MainContext::default();
        let start = Instant::now();
        while !done() {
            if start.elapsed() > max {
                return false;
            }
            if !context.iteration(false) {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        true
    }

    // ---- web views --------------------------------------------------------

    /// The URL web view `id` shows (`None`: not a web view, or the
    /// `webkit` feature is off).
    pub fn web_view_url(&self, id: WidgetId) -> Option<String> {
        #[cfg(feature = "webkit")]
        if let Some(Native::Web(web)) = self
            .shared
            .state
            .borrow()
            .widgets
            .get(&id)
            .map(|e| &e.native)
        {
            return web.uri();
        }
        let _ = id;
        None
    }

    /// `WebViewLoadFailed`s web view `id` has sent (0 for another widget,
    /// or without the `webkit` feature).
    pub fn web_view_failures_reported(&self, id: WidgetId) -> u32 {
        #[cfg(feature = "webkit")]
        if let Some(Native::Web(web)) = self
            .shared
            .state
            .borrow()
            .widgets
            .get(&id)
            .map(|e| &e.native)
        {
            return web.failures_reported();
        }
        let _ = id;
        0
    }

    /// Navigations of web view `id`'s page the core refused (0 for another
    /// widget, or without the `webkit` feature).
    pub fn web_view_navigations_refused(&self, id: WidgetId) -> u32 {
        #[cfg(feature = "webkit")]
        if let Some(Native::Web(web)) = self
            .shared
            .state
            .borrow()
            .widgets
            .get(&id)
            .map(|e| &e.native)
        {
            return web.navigations_refused();
        }
        let _ = id;
        0
    }

    /// Stand in `calm` for the minute a loaded page must stay up before its
    /// web process's next end counts as the first again (`None`: the real
    /// minute), so a test need not wait it out. Nothing without `webkit`.
    pub fn set_web_view_calm(&mut self, calm: Option<std::time::Duration>) {
        #[cfg(feature = "webkit")]
        super::web_view::set_calm(calm);
        #[cfg(not(feature = "webkit"))]
        let _ = calm;
    }

    /// End web view `id`'s web process, as a crash would (WebKit reports
    /// it `TerminatedByApi`). `false` for another widget, or without the
    /// `webkit` feature.
    pub fn end_web_process(&mut self, id: WidgetId) -> bool {
        #[cfg(feature = "webkit")]
        {
            let view = match self
                .shared
                .state
                .borrow()
                .widgets
                .get(&id)
                .map(|e| &e.native)
            {
                Some(Native::Web(web)) => Some(web.view.clone()),
                _ => None,
            };
            if let Some(view) = view {
                webkit6::prelude::WebViewExt::terminate_web_process(&view);
                return true;
            }
        }
        let _ = id;
        false
    }

    /// Whether web view `id` is loading a page (`None` for another widget,
    /// or without the `webkit` feature).
    pub fn web_view_loading(&self, id: WidgetId) -> Option<bool> {
        #[cfg(feature = "webkit")]
        if let Some(Native::Web(web)) = self
            .shared
            .state
            .borrow()
            .widgets
            .get(&id)
            .map(|e| &e.native)
        {
            return Some(webkit6::prelude::WebViewExt::is_loading(&web.view));
        }
        let _ = id;
        None
    }

    /// The `GtkWidget` of web view `id` (a `WebKitWebView`).
    pub fn web_view_widget(&self, id: WidgetId) -> Option<gtk4::Widget> {
        #[cfg(feature = "webkit")]
        if let Some(Native::Web(web)) = self
            .shared
            .state
            .borrow()
            .widgets
            .get(&id)
            .map(|e| &e.native)
        {
            use gtk4::prelude::Cast;
            return Some(web.view.clone().upcast());
        }
        let _ = id;
        None
    }

    /// Messages web view `id` dropped because the load they waited for
    /// failed.
    pub fn web_view_dropped_messages(&self, id: WidgetId) -> usize {
        #[cfg(feature = "webkit")]
        if let Some(Native::Web(web)) = self
            .shared
            .state
            .borrow()
            .widgets
            .get(&id)
            .map(|e| &e.native)
        {
            return web.dropped();
        }
        let _ = id;
        0
    }

    /// The messages web view `id`'s page received from the app
    /// (`PostWebMessage`), in order, as the page's bridge logged them
    /// (the test kit reads them by this name). `None` for another widget,
    /// or without the `webkit` feature.
    pub fn page_messages(&self, id: WidgetId) -> Option<Vec<String>> {
        #[cfg(feature = "webkit")]
        if let Some(Native::Web(web)) = self
            .shared
            .state
            .borrow()
            .widgets
            .get(&id)
            .map(|e| &e.native)
        {
            return Some(web.received());
        }
        let _ = id;
        None
    }

    /// Messages web view `id` has handed to its pages (any page,
    /// WebKit's error pages included).
    pub fn web_view_delivered_messages(&self, id: WidgetId) -> usize {
        #[cfg(feature = "webkit")]
        if let Some(Native::Web(web)) = self
            .shared
            .state
            .borrow()
            .widgets
            .get(&id)
            .map(|e| &e.native)
        {
            return web.delivered();
        }
        let _ = id;
        0
    }

    /// Evaluate `script` in web view `id`'s page and return its result as
    /// a string, waiting up to `timeout`. The page's own events this
    /// raises (a navigation, a title, a posted message) reach the backend
    /// as WebKit delivers them.
    pub fn evaluate_js(
        &mut self,
        id: WidgetId,
        script: &str,
        timeout: Duration,
    ) -> Result<String, String> {
        #[cfg(feature = "webkit")]
        {
            let result: Rc<RefCell<Option<Result<String, String>>>> = Rc::default();
            {
                let state = self.shared.state.borrow();
                let Some(Native::Web(web)) = state.widgets.get(&id).map(|e| &e.native) else {
                    return Err(format!("{id} is not a web view"));
                };
                let slot = result.clone();
                web.evaluate(script, move |r| {
                    slot.replace(Some(r));
                });
            }
            let slot = result.clone();
            if !self.pump_until_flag(timeout, move || slot.borrow().is_some()) {
                return Err(format!("{script:?} did not finish within {timeout:?}"));
            }
            let taken = result.borrow_mut().take();
            taken.unwrap_or_else(|| Err("no result".into()))
        }
        #[cfg(not(feature = "webkit"))]
        {
            let _ = (id, script, timeout);
            Err("aluminium-gtk was built without the `webkit` feature".into())
        }
    }

    // ---- log views --------------------------------------------------------

    /// The text log view `id` shows.
    pub fn log_text(&self, id: WidgetId) -> Option<String> {
        match &self.shared.state.borrow().widgets.get(&id)?.native {
            Native::Log(log) => Some(log.text()),
            _ => None,
        }
    }

    /// What log view `id` did so far.
    pub fn log_counters(&self, id: WidgetId) -> Option<LogCounters> {
        match &self.shared.state.borrow().widgets.get(&id)?.native {
            Native::Log(log) => Some(LogCounters {
                inserted: log.state.inserted.get(),
                deleted: log.state.deleted.get(),
                replacements: log.state.replacements.get(),
                trimmed: log.state.trimmed.get(),
                follow_scrolls: log.state.follow_scrolls.get(),
                lines: log.line_count(),
                at_end: log.at_end(),
            }),
            _ => None,
        }
    }

    /// The horizontal adjustment of log view `id`'s scrolled window, its
    /// horizontal scrollbar policy, and its text view's wrap mode.
    pub fn log_horizontal(
        &self,
        id: WidgetId,
    ) -> Option<(gtk4::Adjustment, gtk4::PolicyType, gtk4::WrapMode)> {
        match &self.shared.state.borrow().widgets.get(&id)?.native {
            Native::Log(log) => Some((
                log.scrolled.hadjustment(),
                log.scrolled.policy().0,
                gtk4::prelude::TextViewExt::wrap_mode(&log.view),
            )),
            _ => None,
        }
    }

    /// The vertical adjustment of log view `id`'s scrolled window.
    pub fn log_adjustment(&self, id: WidgetId) -> Option<gtk4::Adjustment> {
        match &self.shared.state.borrow().widgets.get(&id)?.native {
            Native::Log(log) => Some(log.scrolled.vadjustment()),
            _ => None,
        }
    }

    /// Hold the core's timers (`true`), or let them run again: while they
    /// are held no `Event::Tick` reaches the core, so a toast stays up and
    /// an app's clock stands still however long a slow machine takes. Ticks
    /// that fall due meanwhile are dropped, not saved up. An indeterminate
    /// progress bar's marquee stands still too, and overlay scroll bars
    /// are hidden, as they are at rest: GTK shows one for a second after
    /// its content changes and fades it out. (Shown from the next frame:
    /// pump before a capture.) The test kit holds them for
    /// a visual capture.
    pub fn hold_timers(&mut self, held: bool) {
        if held && !self.shared.timers_held.get() {
            super::props::hold_marquees(&self.shared);
        }
        self.shared.timers_held.set(held);
        if !held {
            self.bars_hidden = None;
        } else if self.bars_hidden.is_none() {
            self.bars_hidden = ScrollBarsHidden::new();
        }
    }

    /// Whether [`hold_timers`](Self::hold_timers) holds them.
    pub fn timers_held(&self) -> bool {
        self.shared.timers_held.get()
    }

    /// Turn the real mouse wheel `clicks` notches (`up`, or down) with the
    /// pointer at `(x, y)` in `window`'s content: XTEST buttons 4 and 5,
    /// which GTK delivers as scroll events to the widget under it.
    pub fn wheel(
        &mut self,
        window: aluminium_core::protocol::WindowId,
        (x, y): (f32, f32),
        up: bool,
        clicks: u32,
    ) -> aluminium_core::inspect::DriverResult {
        let (root, pointer) = self.content_pointer(window)?;
        super::driver::move_pointer_to_point(&pointer, &root, (x, y));
        let button = if up { 4 } else { 5 };
        for _ in 0..clicks {
            pointer.button(button, true);
            pointer.button(button, false);
            super::driver::deliver(&gtk4::prelude::WidgetExt::display(&root));
            self.pump(Duration::from_millis(15));
        }
        Ok(())
    }

    /// Type `text` into `window` as a user would, one real key press per
    /// character (see [`key_press`](Self::key_press)).
    pub fn type_text(&mut self, window: aluminium_core::protocol::WindowId, text: &str) {
        for c in text.chars() {
            let (key, modifiers) = match c {
                ' ' => (
                    aluminium_core::protocol::Key::Space,
                    aluminium_core::protocol::Modifiers::NONE,
                ),
                c if c.is_ascii_uppercase() => (
                    aluminium_core::protocol::Key::Character(c.to_ascii_lowercase()),
                    aluminium_core::protocol::Modifiers::SHIFT,
                ),
                c => (
                    aluminium_core::protocol::Key::Character(c),
                    aluminium_core::protocol::Modifiers::NONE,
                ),
            };
            self.key_press(window, key, modifiers);
        }
    }

    /// Flush the core (as the backend does after an event) and apply what
    /// it sends: for state a test changed outside any callback, such as a
    /// signal it set or a log handle it appended to.
    pub fn flush(&mut self) {
        let batch = self.shared.core.flush();
        super::apply(&self.shared, batch);
    }

    /// Apply `batch` as if the core had sent it (for a state the view
    /// layer has no setter for, such as a disabled clickable surface).
    pub fn apply_mutations(&mut self, batch: Vec<aluminium_core::protocol::Mutation>) {
        super::apply(&self.shared, batch);
    }

    /// [`apply_mutations`](Self::apply_mutations), from inside the app's own
    /// handlers.
    pub fn mutator(&self) -> impl Fn(Vec<aluminium_core::protocol::Mutation>) + 'static {
        let shared = self.shared.clone();
        move |batch| super::apply(&shared, batch)
    }

    // ---- services ---------------------------------------------------------

    /// Stop stubbing the clipboard and URL opening: from now on they reach
    /// GDK and GtkUriLauncher as in production. Only for a private display.
    pub fn use_real_services(&mut self) {
        self.shared.services.borrow_mut().stub = None;
    }

    /// Every URL `OpenUrl` asked to open, in order (recorded, never
    /// opened).
    pub fn opened_urls(&self) -> Vec<String> {
        self.shared
            .services
            .borrow()
            .stub
            .as_ref()
            .map(|stub| stub.opened.clone())
            .unwrap_or_default()
    }

    // ---- status items -----------------------------------------------------

    /// Whether this instance found a StatusNotifierItem host at startup.
    pub fn status_items_supported(&self) -> bool {
        self.shared.status_supported.get()
    }

    /// The bus name status item `id` owns, once it owns it.
    pub fn status_item_bus_name(&mut self, id: StatusItemId) -> Option<String> {
        let shared = self.shared.clone();
        self.pump_until_flag(ROUND_TRIP, move || {
            status_item::bus_name(&shared, id).is_some()
        });
        status_item::bus_name(&self.shared, id)
    }

    /// Call `method` of `interface` on status item `id`'s object at
    /// `path`, as a tray host does, from a connection of its own; pump
    /// until the reply arrives.
    pub fn call_status_item(
        &mut self,
        id: StatusItemId,
        path: &str,
        interface: &str,
        method: &str,
        params: Option<glib::Variant>,
    ) -> Result<glib::Variant, String> {
        let name = self
            .status_item_bus_name(id)
            .ok_or_else(|| format!("status item {id:?} is not on the bus"))?;
        let host = host_connection()?;
        let reply: Rc<RefCell<Option<Result<glib::Variant, String>>>> = Rc::default();
        let slot = reply.clone();
        host.call(
            Some(&name),
            path,
            interface,
            method,
            params.as_ref(),
            None,
            gio::DBusCallFlags::NONE,
            ROUND_TRIP.as_millis() as i32,
            None::<&gio::Cancellable>,
            move |result| {
                slot.replace(Some(result.map_err(|e| e.to_string())));
            },
        );
        let slot = reply.clone();
        if !self.pump_until_flag(ROUND_TRIP, move || slot.borrow().is_some()) {
            return Err(format!("{interface}.{method} got no reply"));
        }
        let result = reply.borrow_mut().take();
        // Let what the call started (a batch, a window) settle.
        self.pump(Duration::from_millis(30));
        result.unwrap_or_else(|| Err("no reply".into()))
    }

    /// Choose the status menu item titled `title` of item `id` as a tray
    /// host does: dbusmenu's `clicked` event for its id in `GetLayout`.
    pub fn choose_status_menu_item(&mut self, id: StatusItemId, title: &str) -> Result<(), String> {
        let layout = self.call_status_item(
            id,
            status_item::MENU_PATH,
            status_item::MENU_IFACE,
            "GetLayout",
            Some((0i32, -1i32, Vec::<String>::new()).to_variant()),
        )?;
        let node = find_label(&layout.child_value(1), title)
            .ok_or_else(|| format!("no status menu item {title:?}"))?;
        self.call_status_item(
            id,
            status_item::MENU_PATH,
            status_item::MENU_IFACE,
            "Event",
            Some(glib::Variant::tuple_from_iter([
                node.to_variant(),
                "clicked".to_variant(),
                glib::Variant::from_variant(&"".to_variant()),
                0u32.to_variant(),
            ])),
        )
        .map(drop)
    }

    // ---- the BackendTestDriver hooks (called from `driver.rs`) -------------

    pub(super) fn click_status_item_e(
        &mut self,
        id: StatusItemId,
        button: PointerButton,
    ) -> aluminium_core::inspect::DriverResult {
        if !self.shared.status_supported.get() {
            return Err(aluminium_core::inspect::missing_hook("click_status_item"));
        }
        let method = match button {
            PointerButton::Primary => "Activate",
            PointerButton::Secondary => "ContextMenu",
            _ => "SecondaryActivate",
        };
        self.call_status_item(
            id,
            status_item::ITEM_PATH,
            status_item::ITEM_IFACE,
            method,
            Some((0i32, 0i32).to_variant()),
        )
        .map(drop)
    }

    /// Click status item `id` as a tray host does, saying the click was at
    /// `(x, y)` on the root window (device pixels).
    pub fn click_status_item_at(
        &mut self,
        id: StatusItemId,
        (x, y): (i32, i32),
    ) -> aluminium_core::inspect::DriverResult {
        if !self.shared.status_supported.get() {
            return Err(aluminium_core::inspect::missing_hook("click_status_item"));
        }
        self.call_status_item(
            id,
            status_item::ITEM_PATH,
            status_item::ITEM_IFACE,
            "Activate",
            Some((x, y).to_variant()),
        )
        .map(drop)
    }

    /// Where a status item's popover window `window` went as it mapped;
    /// `None` for another window, or one not mapped yet.
    pub fn status_popover_placement(
        &self,
        window: aluminium_core::protocol::WindowId,
    ) -> Option<super::status_popover::StatusPopoverPlacement> {
        self.shared.status_popovers.borrow().get(&window).copied()
    }

    /// Where `window`'s top-left corner is on the X root window, in device
    /// pixels; `None` off X11.
    pub fn window_origin(&self, window: aluminium_core::protocol::WindowId) -> Option<(i32, i32)> {
        let surface = gtk4::prelude::NativeExt::surface(&self.window(window)?)?;
        super::xtest::window_origin(&surface)
    }

    pub(super) fn simulate_quit_request_e(
        &mut self,
    ) -> aluminium_core::inspect::DriverResult<bool> {
        // What the application's `quit` action, Ctrl-Q and the Quit role do.
        super::terminate(&self.shared);
        self.pump(Duration::from_millis(30));
        Ok(self.shared.quit.get())
    }

    pub(super) fn clipboard_text_e(&self) -> aluminium_core::inspect::DriverResult<Option<String>> {
        Ok(self
            .shared
            .services
            .borrow()
            .stub
            .as_ref()
            .and_then(|stub| stub.clipboard.clone()))
    }
}

use gtk4::glib::prelude::ToVariant;

/// A new connection to the session bus: the tray host's side.
fn host_connection() -> Result<gio::DBusConnection, String> {
    let address =
        gio::dbus_address_get_for_bus_sync(gio::BusType::Session, None::<&gio::Cancellable>)
            .map_err(|e| e.to_string())?;
    gio::DBusConnection::for_address_sync(
        &address,
        gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
            | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
        None,
        None::<&gio::Cancellable>,
    )
    .map_err(|e| e.to_string())
}

/// The dbusmenu id of the node labelled `title` in a `(ia{sv}av)` layout.
pub(crate) fn find_label(node: &glib::Variant, title: &str) -> Option<i32> {
    let id = node.child_value(0).get::<i32>()?;
    let props = node.child_value(1);
    let label = glib::VariantDict::new(Some(&props))
        .lookup_value("label", None)
        .and_then(|v| v.get::<String>())
        .map(|l| l.replace("__", "_"));
    if label.as_deref() == Some(title) {
        return Some(id);
    }
    let children = node.child_value(2);
    (0..children.n_children()).find_map(|i| {
        let child = children.child_value(i).as_variant()?;
        find_label(&child, title)
    })
}
