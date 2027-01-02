//! [`GtkTestDriver`]: the GTK backend under a test's control.

use super::cell_grid;
use super::check::{self, AllocationMismatch, FrameCheck};
use super::native::{self, Native};
use super::{
    a11y, dispatch, focus, props, stop_timers, sync_appearance, test_im, window_scale, xtest,
    Shared, WidgetEntry,
};
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::metrics::ControlMetrics;
use aluminium_core::protocol::{
    Appearance, ButtonStyle, Capabilities, ControlSize, Event, Key, Modifiers, Rect, Size,
    TextMeasurer, TextStyle, Truncation, WidgetId, WidgetKind, WindowId,
};
use aluminium_core::{AluError, App, UiCore};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How long the main context must stay idle before [`GtkTestDriver::pump`]
/// returns early: a few frame-clock intervals, so layout and paint settle.
const SETTLE: Duration = Duration::from_millis(50);

/// The GTK backend driven by a test instead of `GtkApplication::run`.
///
/// It boots an [`App`] exactly as [`GtkBackend`](crate::GtkBackend) does
/// (capabilities, measurer, `init`, the first batch, presenting windows),
/// then lets the test run the GLib main context, read native state back
/// and act like a user. Every event delivered to the core is recorded.
///
/// GTK is single-threaded: create and use drivers on one thread, one at a
/// time, and drop each before creating the next. Creating one needs a
/// display (an X11 server such as Xvfb, or Wayland).
pub struct GtkTestDriver {
    pub(super) shared: Rc<Shared>,
    /// Records AT-SPI children-changed events, once started.
    a11y_recorder: Option<a11y::atspi::Recorder>,
    /// The surface a driver hover moved the real pointer onto, and where
    /// the pointer was before; un-hovering (or dropping the driver) moves
    /// it back.
    hover_return: Option<(WidgetId, Option<(i32, i32)>)>,
    /// Overlay scroll bars are hidden while the timers are held.
    pub(super) bars_hidden: Option<super::driver_e::ScrollBarsHidden>,
    /// The fingers on the touch screen.
    pub(super) fingers_down: std::collections::HashSet<i32>,
    /// The key codes that [`hold_key`](Self::hold_key) has down.
    keys_down: Vec<u8>,
}

impl GtkTestDriver {
    /// Boot `app` with the Pango measurer, as a real run does.
    pub fn new(app: App) -> Result<Self, AluError> {
        Self::build(UiCore::new(app), None, true)
    }

    /// Boot a core that has what an ops client made before the start, as the
    /// bindings do.
    pub fn from_core(core: UiCore) -> Result<Self, AluError> {
        Self::build(core, None, true)
    }

    /// Boot `app` with the core measuring text through `measurer` instead
    /// of Pango. With [`HeuristicMeasurer`](aluminium_core::HeuristicMeasurer)
    /// the frames equal the headless backend's, so a test can compare whole
    /// snapshots, frames included.
    pub fn with_measurer(
        app: App,
        measurer: impl TextMeasurer + 'static,
    ) -> Result<Self, AluError> {
        Self::build(UiCore::new(app), Some(Rc::new(measurer)), false)
    }

    /// Like [`with_measurer`](Self::with_measurer), with the metrics that GTK
    /// gives an app: the sizes of its controls, its colours and the idioms of
    /// GNOME. Only the width of a text is `measurer`'s.
    pub fn with_platform_metrics(
        app: App,
        measurer: impl TextMeasurer + 'static,
    ) -> Result<Self, AluError> {
        Self::build(UiCore::new(app), Some(Rc::new(measurer)), true)
    }

    fn build(
        core: UiCore,
        measurer: Option<Rc<dyn TextMeasurer>>,
        platform_metrics: bool,
    ) -> Result<Self, AluError> {
        gtk4::init().map_err(|e| AluError::Backend(format!("GTK could not start: {e}")))?;
        super::adw::init().map_err(AluError::Backend)?;
        test_im::install();
        let shared = Shared::new(
            core,
            None,
            measurer,
            platform_metrics,
            Rc::new(FrameCheck::default()),
        );
        shared.event_log.replace(Some(Vec::new()));
        // Clipboard writes and opened URLs never leave the process.
        shared.services.borrow_mut().stub = Some(super::services::Stub::default());
        shared.services.borrow_mut().under_test = true;
        shared.boot();
        Ok(GtkTestDriver {
            shared,
            a11y_recorder: None,
            hover_return: None,
            bars_hidden: None,
            fingers_down: Default::default(),
            keys_down: Vec::new(),
        })
    }

    /// The core this driver feeds.
    pub fn core(&self) -> &UiCore {
        &self.shared.core
    }

    /// What the backend declared.
    pub fn capabilities(&self) -> Capabilities {
        self.shared.core.capabilities()
    }

    /// Every event delivered to the core so far, oldest first.
    pub fn events(&self) -> Vec<Event> {
        self.shared.event_log.borrow().clone().unwrap_or_default()
    }

    /// Forget the recorded events.
    pub fn clear_events(&mut self) {
        if let Some(log) = self.shared.event_log.borrow_mut().as_mut() {
            log.clear();
        }
    }

    /// Every live widget, by id.
    pub fn widgets(&self) -> Vec<(WidgetId, WidgetKind)> {
        let mut widgets: Vec<(WidgetId, WidgetKind)> = self
            .shared
            .state
            .borrow()
            .widgets
            .iter()
            .map(|(id, entry)| (*id, entry.kind))
            .collect();
        widgets.sort_by_key(|(id, _)| *id);
        widgets
    }

    /// The last frame the core sent for `id`.
    pub fn frame(&self, id: WidgetId) -> Option<Rect> {
        self.shared.state.borrow().widgets.get(&id)?.frame
    }

    /// The allocation GTK gave `id`, in its `SetFrame` coordinate space;
    /// `None` until it is mapped.
    pub fn allocation(&self, id: WidgetId) -> Option<Rect> {
        check::allocation(self.shared.state.borrow().widgets.get(&id)?)
    }

    /// Every mapped widget whose allocation differs from its last frame.
    pub fn allocation_mismatches(&self) -> Vec<AllocationMismatch> {
        check::mismatches(self.shared.state.borrow().widgets.iter(), |id| {
            check::animating_frame(&self.shared, id)
        })
    }

    /// The pixel size of the font a text widget's first run is drawn with,
    /// read from the Pango layout GTK renders. Labels, buttons, checkboxes,
    /// the first row of a radio group, and a select's displayed item.
    pub fn font_pixels(&self, id: WidgetId) -> Option<f64> {
        let label = match &self.shared.state.borrow().widgets.get(&id)?.native {
            Native::Label(label) => label.clone(),
            Native::Button { label, .. } | Native::Check { label, .. } => label.clone(),
            Native::Radio { rows, .. } => rows.first()?.1.clone(),
            Native::Select { drop_down, .. } => first_label(drop_down.upcast_ref())?,
            _ => return None,
        };
        let layout = label.layout();
        let run = layout.iter().run_readonly()?;
        let font = run.item().analysis().font();
        let description = font.describe_with_absolute_size();
        Some(f64::from(description.size()) / f64::from(pango::SCALE))
    }

    /// Measure `text` with the backend's Pango measurer, the one a real run
    /// lays out with (even when this driver gave the core another).
    pub fn measure_text(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        self.shared.measurer.measure(text, style, max_width)
    }

    /// The native root widget of `id`.
    pub fn native_widget(&self, id: WidgetId) -> Option<gtk4::Widget> {
        Some(self.shared.state.borrow().widgets.get(&id)?.native.root())
    }

    /// The widget a pointer at `(x, y)` in `window`'s content (the
    /// coordinate space of top-level `SetFrame`s) would reach, as GTK picks
    /// it: the innermost Aluminium widget containing the picked native
    /// widget, or `None` for the window background.
    pub fn pick(&self, window: WindowId, x: f64, y: f64) -> Option<WidgetId> {
        let state = self.shared.state.borrow();
        let root = state.windows.get(&window)?.root.clone();
        let roots: Vec<(gtk4::Widget, WidgetId)> = state
            .widgets
            .iter()
            .map(|(id, entry)| (entry.native.root(), *id))
            .collect();
        drop(state);
        let mut picked = root.pick(x, y, gtk4::PickFlags::DEFAULT);
        while let Some(widget) = picked {
            if let Some((_, id)) = roots.iter().find(|(root, _)| *root == widget) {
                return Some(*id);
            }
            picked = widget.parent();
        }
        None
    }

    /// The widget that has keyboard focus, as GTK reports it: the focus
    /// widget of the active window (or of the window whose focus was last
    /// reported), mapped to its core widget.
    pub fn focused(&self) -> Option<WidgetId> {
        focus::current(&self.shared)
    }

    /// Press `key` with `modifiers` in `window` as a user would: real X
    /// key events (XTEST), delivered by the server to the window and run
    /// through GTK's controllers. The pointer is moved into the window
    /// first, because without a window manager the focus follows it.
    ///
    /// # Panics
    /// If the display is not X11 with XTEST (Wayland takes no injected
    /// input), or the keymap has no key for `key`.
    pub fn key_press(&mut self, window: WindowId, key: Key, modifiers: Modifiers) {
        let root: gtk4::Widget = {
            let state = self.shared.state.borrow();
            let entry = state
                .windows
                .get(&window)
                .unwrap_or_else(|| panic!("key_press in unknown window {window:?}"));
            entry.root.clone().upcast()
        };
        key_press_on(&root, key, modifiers);
    }

    /// Press `key` and hold it, or let it go, in whichever window is active.
    /// Held, it repeats, as the display has it.
    pub fn hold_key(&mut self, key: Key, pressed: bool) -> Result<(), String> {
        let display = gtk4::gdk::Display::default().ok_or("no display")?;
        let input = xtest::Pointer::open(&display.name()).ok_or("no XTEST")?;
        let code = input.keycode(keysym::of(key)).ok_or("no such key")?;
        input.key(code, pressed);
        self.keys_down.retain(|down| *down != code);
        if pressed {
            self.keys_down.push(code);
        }
        deliver(&display);
        Ok(())
    }

    /// The focus ring shows in `window`, as after a key that moved the focus.
    pub fn show_focus_ring(&self, window: WindowId) {
        super::cues::used(&self.shared, window);
    }

    /// What the focus ring is drawn round: the widget with the focus, or
    /// the row of a focused list that has the ring. None for a surface that
    /// is to have none.
    pub fn focus_ring(&self) -> Option<WidgetId> {
        let ring = self.shared.ring.borrow().as_ref().map(|r| r.round());
        // GTK's own controls draw theirs.
        let own = |id: &WidgetId| {
            let state = self.shared.state.borrow();
            let widget = state.widgets.get(id);
            widget.is_some_and(|w| !matches!(w.native, Native::Surface { .. }))
        };
        ring.or_else(|| self.focused().filter(own))
    }

    /// The backend's stylesheet now, as text.
    pub fn stylesheet(&self) -> String {
        self.shared.css.sheet()
    }

    /// How often a focused list was searched for the row that has its ring.
    pub fn ring_searches(&self) -> usize {
        self.shared.ring_searches.get()
    }

    /// Press Tab (Shift-Tab when `forward` is false) in `window`, with real
    /// key events.
    pub fn tab(&mut self, window: WindowId, forward: bool) {
        let modifiers = if forward {
            Modifiers::NONE
        } else {
            Modifiers::SHIFT
        };
        self.key_press(window, Key::Tab, modifiers);
    }

    /// The core widgets of `window` in native sibling order, depth first
    /// (scroll and surface content after their container), skipping
    /// hidden ones.
    pub fn document_order(&self, window: WindowId) -> Vec<WidgetId> {
        focus::document_order(&self.shared, window, true)
    }

    /// The accessibility tree of every open window as assistive technology
    /// reads it, over AT-SPI, normalized to the form of
    /// [`HeadlessUi::a11y_tree`](aluminium_core::headless::HeadlessUi::a11y_tree)
    /// (GTK's role names mapped to the protocol's, and names GTK computes
    /// where the contract computes none left out).
    /// Needs a D-Bus session bus with the AT-SPI bus (`at-spi2-core`).
    pub fn a11y_tree(&self) -> Result<String, String> {
        a11y::atspi::dump(&self.shared)
    }

    /// The object path of `id`'s node on the accessibility bus.
    pub fn a11y_node_path(&self, id: WidgetId) -> Result<String, String> {
        a11y::atspi::node_path(&self.shared, id)
    }

    /// Start recording the objects GTK announces to assistive technology
    /// over AT-SPI as added to or removed from its tree (including for
    /// `AccessibilityHidden`). Replaces any earlier recording.
    pub fn a11y_record_tree_changes(&mut self) -> Result<(), String> {
        self.a11y_recorder = None;
        self.a11y_recorder = Some(a11y::atspi::Recorder::start()?);
        Ok(())
    }

    /// The tree changes recorded so far, as `("add" | "remove", object
    /// path)`, and the announcements (`Mutation::Announce`) as
    /// `("announcement", message)`, or `"assertive announcement"`. Pump
    /// first to receive them.
    pub fn a11y_tree_changes(&self) -> Vec<(String, String)> {
        self.a11y_recorder
            .as_ref()
            .map(|r| r.events())
            .unwrap_or_default()
    }

    /// The names of the actions AT-SPI offers on `id`.
    pub fn a11y_actions(&self, id: WidgetId) -> Result<Vec<String>, String> {
        a11y::atspi::actions(&self.shared, id)
    }

    /// Perform AT-SPI action `index` on `id` over the accessibility bus, as
    /// a screen reader does; whether AT-SPI says it was performed. Pump
    /// afterwards to see the events it caused.
    pub fn a11y_do_action(&mut self, id: WidgetId, index: i32) -> Result<bool, String> {
        a11y::atspi::do_action(&self.shared, id, index)
    }

    /// `id`'s value over AT-SPI, as a screen reader reads it: the current,
    /// least and greatest, and the text that stands for the number.
    pub fn a11y_value(&self, id: WidgetId) -> Result<(f64, f64, f64, Option<String>), String> {
        let client = a11y::atspi::client(&self.shared, id)?;
        let number = |name: &str| {
            let value = client.property("org.a11y.atspi.Value", name)?;
            value.get::<f64>().ok_or(format!("{name} is no number"))
        };
        let text = client.property("org.a11y.atspi.Value", "Text").ok();
        Ok((
            number("CurrentValue")?,
            number("MinimumValue")?,
            number("MaximumValue")?,
            text.and_then(|t| t.get::<String>())
                .filter(|t| !t.is_empty()),
        ))
    }

    /// Set `id`'s value over AT-SPI, as a screen reader does.
    pub fn a11y_set_value(&mut self, id: WidgetId, value: f64) -> Result<(), String> {
        self.a11y_set_values(id, &[value])
    }

    /// The same with each of `values`, all sent before one is answered.
    pub fn a11y_set_values(&mut self, id: WidgetId, values: &[f64]) -> Result<(), String> {
        a11y::atspi::set_values(&self.shared, id, values)
    }

    /// Replace `id`'s text over AT-SPI, as a screen reader does.
    pub fn a11y_set_text(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        a11y::atspi::set_text(&self.shared, id, text)
    }

    /// Perform over AT-SPI the first action of the object named `name`, in
    /// any window of the app, its dialogs included.
    pub fn a11y_press_named(&mut self, name: &str) -> Result<(), String> {
        a11y::atspi::press_named(name)
    }

    /// How this backend reports the system's locale writes dates, and the
    /// time now.
    pub fn calendar() -> (
        aluminium_core::metrics::CalendarLocale,
        Option<aluminium_core::protocol::DateTime>,
    ) {
        (super::locale::current(), super::locale::now())
    }

    /// The layout metrics this backend gives the core.
    pub fn layout_metrics(&self) -> aluminium_core::theme::LayoutMetrics {
        use aluminium_core::metrics::PlatformMetrics;
        self.shared.metrics.layout_metrics()
    }

    /// Each libadwaita layout metric's raw measurement, taken afresh from
    /// its source widget (see `layout`'s docs).
    #[cfg(feature = "libadwaita")]
    pub fn layout_metric_sources() -> super::LayoutSources {
        super::layout::adw::sources()
    }

    /// The control metrics this backend gave the core, per kind and
    /// control size: measured from prototype GTK widgets, or the core's
    /// defaults when the driver was built with a substitute measurer.
    pub fn control_metrics(&self) -> Vec<(WidgetKind, ControlSize, ControlMetrics)> {
        self.shared.metrics.table()
    }

    /// Whether a colour well was measured: only an app with one pays for it.
    pub fn has_measured_a_color_well(&self) -> bool {
        self.shared.metrics.has_measured_a_well()
    }

    /// GTK's minimum size for `id`'s native root, as its parent measures
    /// it (width, then height for that width).
    pub fn minimum_size(&self, id: WidgetId) -> Option<Size> {
        let root = self.native_widget(id)?;
        let (min_w, ..) = root.measure(gtk4::Orientation::Horizontal, -1);
        let (min_h, ..) = root.measure(gtk4::Orientation::Vertical, min_w);
        Some(Size::new(min_w as f32, min_h as f32))
    }

    /// Report `window`'s backing scale as `scale`, as a monitor change
    /// would, and lay out again. GTK on X11 fixes a surface's scale when
    /// the display opens (`GDK_SCALE`), so this replaces the surface's
    /// scale in what the backend reports; the real path is tested with
    /// `GDK_SCALE=2` (`tests/native_hidpi.rs`).
    pub fn simulate_scale(&mut self, window: WindowId, scale: f32) {
        if let Some(entry) = self.shared.state.borrow_mut().windows.get_mut(&window) {
            entry.simulated_scale = Some(scale);
        }
        super::sync_scales(&self.shared);
    }

    /// The scale the window's surface renders at (2 under `GDK_SCALE=2`;
    /// fractional where the compositor supports it).
    pub fn scale(&self, window: WindowId) -> Option<f32> {
        let state = self.shared.state.borrow();
        let entry = state.windows.get(&window)?;
        Some(
            entry
                .simulated_scale
                .unwrap_or_else(|| window_scale(&entry.window)),
        )
    }

    /// The backing scale the backend last reported to the core for
    /// `window` (`WindowScaleChanged`); 1 before any report, and for an
    /// unknown window.
    pub fn window_scale(&self, window: WindowId) -> f32 {
        self.shared
            .state
            .borrow()
            .windows
            .get(&window)
            .map_or(1.0, |entry| entry.scale)
    }

    /// Whether progress bar `id` is indeterminate: its native bar is
    /// pulsing. `None` for anything else.
    pub fn indeterminate(&self, id: WidgetId) -> Option<bool> {
        let state = self.shared.state.borrow();
        match &state.widgets.get(&id)?.native {
            Native::Progress { pulse, .. } => Some(pulse.is_some()),
            _ => None,
        }
    }

    /// Activate `window` as a window manager does when the user switches
    /// to it: the X server moves its input focus there (X11 only) and GTK
    /// sees FocusOut and FocusIn. Pump afterwards.
    pub fn activate_window(&mut self, window: WindowId) {
        let gtk_window = self.window(window).expect("an open window");
        let display = WidgetExt::display(&gtk_window);
        let pointer = xtest::Pointer::open(&display.name()).expect("an X display");
        let surface = gtk_window.surface().expect("a mapped window");
        let xid = xtest::xid(&surface).expect("an X11 surface");
        pointer.activate(xid);
    }

    /// Script the next file panel: it completes with the first of `paths`
    /// (the protocol reports one), or is cancelled for `None`. Each call
    /// arms one response, used in order. Once a response has been armed,
    /// a panel opened with none left is cancelled; before the first call,
    /// panels are real GTK panels.
    pub fn respond_to_next_file_dialog(
        &mut self,
        paths: Option<Vec<std::path::PathBuf>>,
    ) -> Result<(), String> {
        self.shared
            .dialog_script
            .borrow_mut()
            .get_or_insert_with(Default::default)
            .push_back(paths);
        Ok(())
    }

    /// Set the input method's marked (preedit) text in text input `id` so
    /// that the input reads `text`: the input's text with the preedit at
    /// the caret. Starts a composition if none is open; the caret is first
    /// placed where `text` fits the input's text. If it fits nowhere and
    /// text is selected, the preedit replaces the selection, which GTK
    /// deletes when the composition starts. Goes through the
    /// driver's input method (see `test_im`), which GTK delivers to the
    /// widget as any input method's preedit. The input must have had
    /// focus, which is when GTK attaches its input method.
    pub fn compose_text(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        // W6-H: a cell grid composes in its own view (`cell_grid`).
        if cell_grid::view(&self.shared, id).is_some() {
            return self.compose_cells(id, text);
        }
        let (widget, im) = self.input_method(id)?;
        let composing = !im.preedit().is_empty();
        let preedit = preedit_for(&widget, text, !composing)
            .ok_or_else(|| format!("{text:?} does not extend the text of {id}"))?;
        if preedit.is_empty() {
            return Err(format!("{text:?} adds no marked text to {id}"));
        }
        im.set_preedit(&preedit);
        self.pump(SETTLE * 2);
        Ok(())
    }

    /// Start a composition in `id` that never shows marked text, as an input
    /// method that is given up at once: GTK has then only deleted the
    /// selection.
    pub fn start_empty_composition(&mut self, id: WidgetId) -> Result<(), String> {
        let (_, im) = self.input_method(id)?;
        im.start_empty();
        self.pump(SETTLE * 2);
        Ok(())
    }

    /// W6-I: the input method's marked (preedit) text in text input `id`,
    /// while a composition is open.
    pub fn marked_text(&self, id: WidgetId) -> Option<String> {
        let (_, im) = self.input_method(id).ok()?;
        let preedit = im.preedit();
        (!preedit.is_empty()).then_some(preedit)
    }

    /// Commit the open composition in `id` so that the input reads `text`,
    /// as `GtkIMContextSimple` does: the preedit is cleared, then the
    /// commit is inserted at the caret.
    pub fn commit_composition(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        self.commit(id, text, false)
    }

    /// [`GtkTestDriver::commit_composition`] in IBus's order: the commit
    /// is inserted before the preedit is cleared.
    pub fn commit_composition_before_clearing(
        &mut self,
        id: WidgetId,
        text: &str,
    ) -> Result<(), String> {
        self.commit(id, text, true)
    }

    fn commit(&mut self, id: WidgetId, text: &str, commit_first: bool) -> Result<(), String> {
        if cell_grid::view(&self.shared, id).is_some() {
            return self.commit_cells(id, text, commit_first);
        }
        let (widget, im) = self.input_method(id)?;
        if im.preedit().is_empty() {
            return Err(format!("no composition is open in {id}"));
        }
        let commit = preedit_for(&widget, text, false)
            .ok_or_else(|| format!("{text:?} does not extend the text of {id}"))?;
        im.commit(&commit, commit_first);
        self.pump(SETTLE * 2);
        Ok(())
    }

    /// Cancel the open composition in `id`, as Escape does in most input
    /// methods: the marked text goes and nothing is committed.
    pub fn cancel_composition(&mut self, id: WidgetId) -> Result<(), String> {
        if cell_grid::view(&self.shared, id).is_some() {
            return self.cancel_cells(id);
        }
        let (_, im) = self.input_method(id)?;
        if im.preedit().is_empty() {
            return Err(format!("no composition is open in {id}"));
        }
        im.cancel();
        self.pump(SETTLE * 2);
        Ok(())
    }

    /// The text widget GTK's input method types into for input `id`, and
    /// the driver's input method attached to it.
    fn input_method(&self, id: WidgetId) -> Result<(gtk4::Widget, test_im::TestIm), String> {
        let widget: gtk4::Widget = {
            let state = self.shared.state.borrow();
            let entry = state
                .widgets
                .get(&id)
                .ok_or_else(|| format!("no widget {id}"))?;
            match &entry.native {
                Native::Entry(e) => e.delegate().map(|d| d.upcast()),
                Native::Password(e) => e.delegate().map(|d| d.upcast()),
                Native::TextArea { view, .. } => Some(view.clone().upcast()),
                _ => None,
            }
            .ok_or_else(|| format!("{id} is not a text input"))?
        };
        let im = test_im::TestIm::for_widget(&widget).ok_or_else(|| {
            format!(
                "{id} has no input method: it never had focus, or GTK_IM_MODULE \
                 overrides the driver's"
            )
        })?;
        Ok((widget, im))
    }

    /// The tooltip GTK shows for `id`, read from the widget.
    pub fn tooltip(&self, id: WidgetId) -> Option<String> {
        self.native_widget(id)?
            .tooltip_text()
            .map(|t| t.to_string())
    }

    /// Whether `id`'s text can be selected, read from the label; `None` for
    /// other kinds.
    pub fn selectable(&self, id: WidgetId) -> Option<bool> {
        Some(self.label(id)?.is_selectable())
    }

    /// The label's line limit as GTK applies it (0: no limit): GTK's
    /// `lines`, which it enforces while ellipsizing and the canvas
    /// enforces otherwise; `None` for other kinds.
    pub fn line_limit(&self, id: WidgetId) -> Option<u32> {
        // GTK keeps `lines` while ellipsizing; otherwise the canvas clips a
        // wrapping label after that many lines (`canvas::paint_height`),
        // and an unwrapped one is a single line anyway.
        Some(self.label(id)?.lines().max(0) as u32)
    }

    /// The label's truncation, read from its ellipsizing mode; `None` for
    /// other kinds.
    pub fn truncation(&self, id: WidgetId) -> Option<Truncation> {
        Some(match self.label(id)?.ellipsize() {
            pango::EllipsizeMode::Middle => Truncation::Middle,
            pango::EllipsizeMode::None => Truncation::None,
            _ => Truncation::End,
        })
    }

    /// The control size, read from the size class on the native control;
    /// `None` for kinds without control sizes.
    pub fn control_size(&self, id: WidgetId) -> Option<ControlSize> {
        let kind = self.shared.state.borrow().widgets.get(&id)?.kind;
        if matches!(
            kind,
            WidgetKind::Label
                | WidgetKind::Image
                | WidgetKind::Scroll
                | WidgetKind::Surface
                | WidgetKind::Divider
        ) {
            return None;
        }
        let root = self.native_widget(id)?;
        Some(if root.has_css_class(props::SMALL_CLASS) {
            ControlSize::Small
        } else if root.has_css_class(props::LARGE_CLASS) {
            ControlSize::Large
        } else {
            ControlSize::Regular
        })
    }

    /// The button style, read from the button's style classes; `None` for
    /// other kinds.
    pub fn button_style(&self, id: WidgetId) -> Option<ButtonStyle> {
        let button = self.native_widget(id)?.downcast::<gtk4::Button>().ok()?;
        Some(if button.has_css_class("link") {
            ButtonStyle::Link
        } else if button.has_css_class("flat") {
            ButtonStyle::Plain
        } else if button.has_css_class("alu-prominent") {
            ButtonStyle::Prominent
        } else {
            ButtonStyle::Bordered
        })
    }

    fn label(&self, id: WidgetId) -> Option<gtk4::Label> {
        match &self.shared.state.borrow().widgets.get(&id)?.native {
            Native::Label(label) => Some(label.clone()),
            _ => None,
        }
    }

    /// The monitor's usable area in logical pixels. Wayland does not
    /// expose it, so leave it unknown there.
    pub fn window_work_area(&self, id: WindowId) -> Option<gdk::Rectangle> {
        let surface = self.window(id)?.surface()?;
        let monitor = surface.display().monitor_at_surface(&surface)?;
        xtest::monitor_workarea(&monitor)
    }

    /// The native window for `id`.
    pub fn window(&self, id: WindowId) -> Option<gtk4::ApplicationWindow> {
        Some(self.shared.state.borrow().windows.get(&id)?.window.clone())
    }

    /// [`BackendTestDriver::perform`], refusing an action the widget
    /// does not take (a click on a static label) or a widget the backend
    /// does not have with an error rather than a panic, for a driver
    /// that reports the refusal (the test kit's scenarios).
    pub fn try_perform(&mut self, id: WidgetId, action: NativeAction) -> Result<(), String> {
        // A user cannot operate a disabled control, so neither can the
        // driver: every action on one is a no-op. `enabled` is what
        // `snapshot` reports (insensitive, or a read-only text area), and
        // a control inside an insensitive ancestor (a disabled themed
        // surface, a window under a sheet) is out of reach too.
        let enabled = self.snapshot(id).map(|snapshot| snapshot.enabled);
        let reachable = self
            .native_widget(id)
            .is_none_or(|widget| widget.is_sensitive());
        if enabled == Some(false) || !reachable {
            return Ok(());
        }
        // Clone the handles out first: the action dispatches synchronously
        // and the resulting batch needs the state.
        let Some((native, root)) = self
            .shared
            .state
            .borrow()
            .widgets
            .get(&id)
            .map(|entry| (NativeHandles::of(&entry.native), entry.native.root()))
        else {
            return Err(format!("perform {action:?} on unknown widget {id}"));
        };
        // W6-H: a grid types through its input method (`cell_grid`).
        if cell_grid::view(&self.shared, id).is_some() {
            return match action {
                NativeAction::SetText(text) => self.type_cells(id, &text),
                NativeAction::Focus => self.focus_cells(id).map(|_| ()),
                action => Err(format!("{action:?} is not supported on cell grid {id}")),
            };
        }
        if let (NativeAction::Click, Some(window)) =
            (&action, super::cues::window_of(&self.shared, &root))
        {
            super::cues::clicked(&self.shared, window);
        }
        match (action, native) {
            (NativeAction::Click, NativeHandles::Button(button)) => button.emit_clicked(),
            (
                NativeAction::Click,
                NativeHandles::Surface {
                    click: Some(click), ..
                },
            ) => {
                // A real primary-button click at the centre, delivered by
                // GTK; emulated only where the display takes no injected
                // input. The pointer goes back where it was, unless a
                // driver hover put it on this surface: then it stays, and
                // the surface stays hovered.
                let hovered = self.hover_return.is_some_and(|(on, _)| on == id);
                if !click_with_real_input(&root, !hovered) {
                    click_by_signals(&click, &root);
                }
            }
            // A clickable surface whose clicks the pointer controller
            // reports (pointer events on, as themed controls have) has no
            // click gesture: a real click at the centre, as a user gives;
            // where the display takes no injected input, its accessible
            // press action, which reports the click.
            (NativeAction::Click, NativeHandles::Surface { click: None, .. })
                if surface_press_handler(&root).is_some() =>
            {
                let hovered = self.hover_return.is_some_and(|(on, _)| on == id);
                if !click_with_real_input(&root, !hovered) {
                    if let Some(press) = surface_press_handler(&root) {
                        press();
                    }
                }
            }
            (NativeAction::SetText(text), NativeHandles::Entry(input)) => input.set_text(&text),
            (NativeAction::SetText(text), NativeHandles::Password(input)) => input.set_text(&text),
            (NativeAction::SetText(text), NativeHandles::TextView(view)) => {
                view.buffer().set_text(&text)
            }
            (NativeAction::Submit, NativeHandles::Entry(input)) => input.emit_activate(),
            (NativeAction::Submit, NativeHandles::Password(input)) => input.emit_activate(),
            (NativeAction::Toggle, NativeHandles::Check(check)) => {
                check.set_active(!check.is_active())
            }
            (NativeAction::Toggle, NativeHandles::Switch(switch)) => {
                switch.set_active(!switch.is_active())
            }
            (NativeAction::SetValue(value), NativeHandles::Scale(scale)) => {
                // As a drag ends: GTK's `change-value` with a jump, which
                // a `Step` puts on the nearest step.
                let _ =
                    scale.emit_by_name::<bool>("change-value", &[&gtk4::ScrollType::Jump, &value]);
            }
            (NativeAction::Step(up), NativeHandles::Scale(scale)) => {
                // The arrow keys' own keybinding signal.
                let kind = if up {
                    gtk4::ScrollType::StepRight
                } else {
                    gtk4::ScrollType::StepLeft
                };
                scale.emit_by_name::<()>("move-slider", &[&kind]);
            }
            (NativeAction::SetValue(value), NativeHandles::Spin(spin)) => {
                // Typed and committed, as Enter would.
                spin.set_text(&props::format_number(value));
                spin.update();
            }
            (NativeAction::Step(up), NativeHandles::Spin(spin)) => spin.spin(
                if up {
                    gtk4::SpinType::StepForward
                } else {
                    gtk4::SpinType::StepBackward
                },
                0.0,
            ),
            (NativeAction::Select(index), NativeHandles::Select(drop_down)) => {
                drop_down.set_selected(index as u32)
            }
            (NativeAction::Select(index), NativeHandles::Radio(rows)) => {
                if let Some(row) = rows.get(index) {
                    row.set_active(true);
                }
            }
            (
                NativeAction::Hover(hovered),
                NativeHandles::Surface {
                    motion: Some(motion),
                    ..
                },
            ) => {
                // The real pointer moves onto the surface and back, so GTK
                // delivers the crossings; emulated only where the display
                // takes no injected input.
                if !self.hover_with_real_input(id, &root, hovered) {
                    if hovered {
                        motion.emit_by_name::<()>("enter", &[&1.0f64, &1.0f64]);
                    } else {
                        motion.emit_by_name::<()>("leave", &[]);
                    }
                }
            }
            (NativeAction::SetDate(value), NativeHandles::Calendar(calendar)) => {
                calendar.choose(&self.shared, value)
            }
            // The dialog says nothing before its Select.
            (NativeAction::SetColor { color, committed }, NativeHandles::ColorWell(well)) => {
                if committed {
                    well.choose(color);
                }
            }
            (NativeAction::Click, NativeHandles::ColorWell(well)) => {
                if let Ok(button) = well.button().downcast::<gtk4::Button>() {
                    button.emit_clicked();
                }
            }
            (NativeAction::Focus, _) => {
                // The control inside the wrapper takes focus, as a click
                // or Tab would give it.
                focus::request(&self.shared, id);
                focus::sync(&self.shared);
                let _ = root;
            }
            (action, _) => return Err(format!("{action:?} is not supported on widget {id}")),
        }
        Ok(())
    }

    /// Whether a `Quit` has been applied.
    pub fn is_quit(&self) -> bool {
        self.shared.quit.get()
    }

    /// Close `window` as the app does it (`WindowHandle::close`), which works
    /// while an alert or a panel blocks it: [`request_close`] does not.
    ///
    /// [`request_close`]: Self::request_close
    pub fn close_as_the_app(&mut self, window: WindowId) {
        let close = Event::WindowCloseRequested { window };
        let batch = self.shared.core.handle_event(close);
        super::apply(&self.shared, batch);
    }

    /// Ask to close a window the way the window manager does: through
    /// `close-request`.
    pub fn request_close(&mut self, window: WindowId) {
        if let Some(window) = self.window(window) {
            window.close();
        }
    }

    /// File panels currently on screen.
    pub fn open_file_dialogs(&self) -> usize {
        self.shared.state.borrow().dialogs.len()
    }

    /// Dismiss every open file panel, as the user pressing Cancel would.
    /// Their completions arrive on a later [`pump`](Self::pump).
    pub fn cancel_file_dialogs(&mut self) {
        let dialogs: Vec<_> = self
            .shared
            .state
            .borrow()
            .dialogs
            .values()
            .map(|dialog| dialog.cancellable.clone())
            .collect();
        for cancellable in dialogs {
            cancellable.cancel();
        }
    }

    /// Change the system appearance as the settings portal would report it
    /// (`None`: no preference).
    pub fn simulate_system_appearance(&mut self, appearance: Option<Appearance>) {
        let scheme = match appearance {
            Some(Appearance::Dark) => Some(1),
            Some(_) => Some(2),
            None => Some(0),
        };
        self.shared.system_appearance.simulate_portal_scheme(scheme);
        sync_appearance(&self.shared);
    }

    /// Whether GTK is currently asked to render its dark variant (with
    /// libadwaita, whether its style manager renders dark).
    pub fn renders_dark(&self) -> bool {
        super::adw::is_dark().unwrap_or_else(|| {
            gtk4::Settings::default().is_some_and(|s| s.is_gtk_application_prefer_dark_theme())
        })
    }
}

impl BackendTestDriver for GtkTestDriver {
    fn pump(&mut self, max: Duration) {
        let context = glib::MainContext::default();
        let start = Instant::now();
        let mut idle_since = Instant::now();
        while start.elapsed() < max {
            if context.pending() {
                context.iteration(false);
                idle_since = Instant::now();
            } else if idle_since.elapsed() >= SETTLE {
                return;
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        let state = self.shared.state.borrow();
        let entry = state.widgets.get(&id)?;
        let root = entry.native.root();
        // GTK allocates whole pixels at an exact (possibly fractional)
        // origin. When the allocation is exactly what the last frame
        // produces, report that frame, so snapshots compare with the
        // headless backend's; otherwise the allocation as GTK has it.
        let frame = match (check::allocation(entry), entry.frame) {
            (Some(allocation), Some(frame))
                if check::allocation_matches(
                    frame,
                    allocation,
                    root.root()
                        .and_then(|r| r.downcast::<gtk4::Window>().ok())
                        .map_or(1.0, |w| check::window_surface_scale(&w)),
                ) =>
            {
                frame
            }
            (Some(allocation), _) => allocation,
            (None, _) => entry.container.frame_of(&root).unwrap_or_default(),
        };
        let mut snapshot = WidgetSnapshot::new(entry.kind, frame);
        // The widget's own state, as the app set it (the reference's):
        // a control inside a disabled themed surface is not itself
        // disabled, though it takes no input (see `try_perform`).
        snapshot.enabled = root.get_sensitive();
        snapshot.hidden = hidden_in_window(&root);
        // With the core's default metrics (`with_measurer`) nothing
        // is laid out by GTK's edges, so they say nothing about the layout.
        if self.shared.metrics.are_measured() {
            snapshot.alignment_rect = super::edges::visible_rect(&entry.native, frame);
        }
        snapshot.focused = focus::current(&self.shared) == Some(id);
        snapshot.a11y_role = Some(format!("{:?}", a11y::node(&entry.native).accessible_role()));
        snapshot.a11y_label = entry.state.a11y_label.clone().or_else(|| {
            let text = match &entry.native {
                Native::Label(label) => label.text(),
                Native::Button { label, .. } | Native::Check { label, .. } => label.text(),
                _ => return None,
            };
            (!text.is_empty()).then(|| text.to_string())
        });
        match &entry.native {
            Native::Label(label) => snapshot.text = Some(label.text().into()),
            Native::Button { label, .. } => snapshot.text = Some(label.text().into()),
            Native::Check { check, label } => {
                snapshot.text = Some(label.text().into());
                snapshot.checked = Some(check.is_active());
            }
            // A text input's text includes the input method's marked text,
            // which GTK keeps out of the buffer.
            Native::Entry(input) => {
                snapshot.text = Some(with_preedit(
                    input.delegate().map(|d| d.upcast()),
                    input.text().into(),
                    input.position(),
                ))
            }
            Native::Password(input) => {
                snapshot.text = Some(with_preedit(
                    input.delegate().map(|d| d.upcast()),
                    input.text().into(),
                    input.position(),
                ))
            }
            Native::TextArea { view, .. } => {
                let buffer = view.buffer();
                let (start, end) = buffer.bounds();
                snapshot.text = Some(with_preedit(
                    Some(view.clone().upcast()),
                    buffer.text(&start, &end, true).into(),
                    buffer.cursor_position(),
                ));
                snapshot.enabled = view.is_editable();
            }
            Native::Scale { scale, .. } => snapshot.value = Some(scale.value()),
            Native::Spin(field) => {
                snapshot.value = Some(field.value());
                snapshot.text = Some(field.widget().text().into());
            }
            Native::Progress { bar, min, max, .. } => {
                snapshot.value = Some(min + bar.fraction() * (max - min));
            }
            Native::Switch { switch, .. } => snapshot.checked = Some(switch.is_active()),
            Native::Select { drop_down, .. } => {
                let selected = drop_down.selected();
                snapshot.selected =
                    (selected != gtk4::INVALID_LIST_POSITION).then_some(selected as usize);
            }
            Native::Radio { rows, .. } => {
                snapshot.selected = rows.iter().position(|(row, _)| row.is_active());
            }
            Native::Log(log) => snapshot.text = Some(log.text()),
            _ => {}
        }
        Some(snapshot)
    }

    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        if let Err(refused) = self.try_perform(id, action) {
            panic!("{refused}");
        }
    }

    // WS-1D's unified inputs, in window coordinates (see `driver_d`).

    fn pointer_down(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        press: aluminium_core::inspect::PointerPress,
    ) -> aluminium_core::inspect::DriverResult {
        self.button_in_window(window, x, y, press, true)
    }

    fn pointer_move(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        modifiers: Modifiers,
    ) -> aluminium_core::inspect::DriverResult {
        self.move_with(window, x, y, modifiers)
    }

    fn pointer_up(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        press: aluminium_core::inspect::PointerPress,
    ) -> aluminium_core::inspect::DriverResult {
        self.button_in_window(window, x, y, press, false)
    }

    fn pointer_cancel(&mut self, window: WindowId) -> aluminium_core::inspect::DriverResult {
        self.take_pointer(window)
    }

    fn secondary_click(
        &mut self,
        id: WidgetId,
        x: f32,
        y: f32,
    ) -> aluminium_core::inspect::DriverResult {
        self.secondary_click_at(id, x, y)
    }

    fn simulate_environment(
        &mut self,
        environment: Option<aluminium_core::protocol::Environment>,
    ) -> aluminium_core::inspect::DriverResult {
        self.hold_environment(environment)
    }

    fn capture(&self, window: WindowId) -> Option<aluminium_core::inspect::WindowCapture> {
        self.window_capture(window)
    }

    fn resize_window(
        &mut self,
        window: WindowId,
        width: f32,
        height: f32,
    ) -> aluminium_core::inspect::DriverResult {
        self.resize_content(window, width, height)
    }

    fn drag_split_divider(
        &mut self,
        id: WidgetId,
        divider: usize,
        position: f32,
    ) -> aluminium_core::inspect::DriverResult {
        self.drag_divider(id, divider, position)
    }

    // WS-6E (`driver_e`).
    fn click_status_item(
        &mut self,
        id: aluminium_core::protocol::StatusItemId,
        button: aluminium_core::protocol::PointerButton,
    ) -> aluminium_core::inspect::DriverResult {
        self.click_status_item_e(id, button)
    }

    fn simulate_quit_request(&mut self) -> aluminium_core::inspect::DriverResult<bool> {
        self.simulate_quit_request_e()
    }

    fn clipboard_text(&self) -> aluminium_core::inspect::DriverResult<Option<String>> {
        self.clipboard_text_e()
    }

    // W6-H: the cell grid's readbacks (`cell_grid`).
    fn cells(
        &self,
        id: WidgetId,
    ) -> aluminium_core::inspect::DriverResult<aluminium_core::inspect::CellsSnapshot> {
        Ok(self.cell_view_of(id)?.snapshot_cells())
    }

    fn cell_text(&self, id: WidgetId) -> aluminium_core::inspect::DriverResult<String> {
        self.cell_view_of(id)?
            .visible_text()
            .ok_or_else(|| format!("cell grid {id} has published no text"))
    }

    fn presented(
        &mut self,
        id: WidgetId,
    ) -> aluminium_core::inspect::DriverResult<Vec<aluminium_core::inspect::PresentedFrame>> {
        // W6-I: a table's frames (`table`).
        if super::table::get(&self.shared, id).is_some() {
            return self.table_presented_of(id);
        }
        Ok(self.cell_view_of(id)?.take_presented())
    }

    // W6-I: the table's readbacks and input (`table`).
    fn table_rows(
        &self,
        id: WidgetId,
    ) -> aluminium_core::inspect::DriverResult<Vec<aluminium_core::inspect::TableRowSnapshot>> {
        self.table_rows_of(id)
    }

    fn table_selection(
        &self,
        id: WidgetId,
    ) -> aluminium_core::inspect::DriverResult<aluminium_core::inspect::TableSelectionSnapshot>
    {
        self.table_selection_of(id)
    }

    fn scroll_table(&mut self, id: WidgetId, top: u32) -> aluminium_core::inspect::DriverResult {
        self.scroll_table_to(id, top)
    }

    /// `CurrentValue` set over AT-SPI, which has no refusal: what was not
    /// taken is what sent no event.
    fn adjust_accessibility(
        &mut self,
        id: WidgetId,
        value: f64,
    ) -> aluminium_core::inspect::DriverResult {
        let heard = |driver: &Self| {
            let adjusted =
                |e: &&Event| matches!(e, Event::AccessibilityAdjusted { id: at, .. } if *at == id);
            let log = driver.shared.event_log.borrow();
            log.iter().flatten().filter(adjusted).count()
        };
        let before = heard(self);
        self.a11y_set_value(id, value)?;
        if heard(self) > before {
            Ok(())
        } else {
            Err(format!("{id} did not take an accessible value"))
        }
    }

    /// The Action interface's `DoAction` over AT-SPI. What is refused is what
    /// is not among its actions, or sent no event.
    fn perform_accessibility(
        &mut self,
        id: WidgetId,
        action: aluminium_core::AccessibilityAction,
    ) -> aluminium_core::inspect::DriverResult {
        let name = super::canvas::action_name(action);
        let all = self.a11y_actions(id)?;
        let at = all.iter().position(|a| Some(a.as_str()) == name);
        let at = at.ok_or_else(|| format!("{id} does not offer {action:?}: {all:?}"))?;
        let heard = |driver: &Self| {
            let of_it = |e: &&Event| match e {
                Event::AccessibilityAction { id: on, .. } | Event::Clicked { id: on } => *on == id,
                _ => false,
            };
            let log = driver.shared.event_log.borrow();
            log.iter().flatten().filter(of_it).count()
        };
        let before = heard(self);
        self.a11y_do_action(id, at as i32)?;
        if heard(self) > before {
            Ok(())
        } else {
            Err(format!("{id} refused {action:?}"))
        }
    }

    fn press_table_row(
        &mut self,
        id: WidgetId,
        index: u32,
    ) -> aluminium_core::inspect::DriverResult {
        self.press_table_row_of(id, index)
    }

    fn table_rows_in_view(&self, id: WidgetId) -> aluminium_core::inspect::DriverResult<Vec<u32>> {
        self.table_rows_in_view_of(id)
    }

    fn click_table_row(
        &mut self,
        id: WidgetId,
        index: u32,
        modifiers: aluminium_core::protocol::Modifiers,
    ) -> aluminium_core::inspect::DriverResult {
        self.click_table_row_with(id, index, modifiers, 1, 1)
    }

    fn frame_times(
        &mut self,
    ) -> aluminium_core::inspect::DriverResult<Vec<aluminium_core::inspect::FrameTime>> {
        let ids: Vec<WidgetId> = self.shared.state.borrow().widgets.keys().copied().collect();
        let mut times: Vec<_> = ids
            .into_iter()
            .filter_map(|id| cell_grid::view(&self.shared, id))
            .flat_map(|view| view.take_frame_times())
            .collect();
        times.extend(super::table::take_frame_times(&self.shared));
        times.sort_by_key(|t| t.presented);
        Ok(times)
    }

    fn click_toolbar_item(
        &mut self,
        window: WindowId,
        item: aluminium_core::protocol::ToolbarItemId,
    ) -> aluminium_core::inspect::DriverResult {
        self.click_toolbar(window, item)
    }
}

/// The XTEST pointer of `widget`'s display; `None` when the display is not
/// X11, has no XTEST or no pointer.
pub(super) fn real_pointer(widget: &gtk4::Widget) -> Option<xtest::Pointer> {
    let display = widget.display();
    if display.type_().name() != "GdkX11Display" {
        return None;
    }
    let pointer = xtest::Pointer::open(&display.name())?;
    display.default_seat().and_then(|seat| seat.pointer())?;
    Some(pointer)
}

/// Click the primary button at the centre of `widget` with real X input
/// (XTEST), so GTK picks the target and runs every controller in its
/// propagation phases as for a user's click; `false` when the display is
/// not X11 or has no XTEST. With `restore`, the pointer then goes back
/// where it was: a driver click is a click, not a hover.
fn click_with_real_input(widget: &gtk4::Widget, restore: bool) -> bool {
    let Some(pointer) = real_pointer(widget) else {
        return false;
    };
    let display = widget.display();
    let before = pointer.position();
    move_pointer_to(&pointer, widget);
    pointer.button(1, true);
    pointer.button(1, false);
    deliver(&display);
    if let (true, Some((x, y))) = (restore, before) {
        pointer.move_to(x, y);
        deliver(&display);
    }
    true
}

impl GtkTestDriver {
    /// Hover (or un-hover) surface `id` with the real pointer; `false` when
    /// the display takes no injected input.
    fn hover_with_real_input(&mut self, id: WidgetId, widget: &gtk4::Widget, on: bool) -> bool {
        let Some(pointer) = real_pointer(widget) else {
            return false;
        };
        if on {
            let before = match self.hover_return.take() {
                Some((_, before)) => before,
                None => pointer.position(),
            };
            move_pointer_to(&pointer, widget);
            self.hover_return = Some((id, before));
        } else {
            match self.hover_return {
                Some((on, before)) if on == id => {
                    self.hover_return = None;
                    if let Some((x, y)) = before {
                        pointer.move_to(x, y);
                    }
                    // It may have started over the widget: then leave it
                    // for a point outside every window.
                    if before.is_none() || pointer_over(widget) {
                        move_off_windows(&pointer, widget);
                    }
                }
                // Not hovered by the driver: nothing to leave.
                _ => return true,
            }
        }
        deliver(&widget.display());
        true
    }

    /// Put the pointer back where it was before a driver hover.
    fn end_hover(&mut self) {
        let Some((id, before)) = self.hover_return.take() else {
            return;
        };
        let Some((x, y)) = before else {
            return;
        };
        let root = self
            .shared
            .state
            .borrow()
            .widgets
            .get(&id)
            .map(|entry| entry.native.root());
        if let Some(pointer) = root.as_ref().and_then(real_pointer) {
            pointer.move_to(x, y);
            if let Some(root) = root {
                deliver(&root.display());
            }
        }
    }
}

/// Whether the pointer is over `widget`'s bounds (as GDK reads it).
fn pointer_over(widget: &gtk4::Widget) -> bool {
    let display = widget.display();
    display.sync();
    let (Some(device), Some(native)) = (
        display.default_seat().and_then(|seat| seat.pointer()),
        widget.native(),
    ) else {
        return false;
    };
    let Some((x, y, _)) = native.surface().and_then(|s| s.device_position(&device)) else {
        return false;
    };
    let (dx, dy) = native.surface_transform();
    let point = gtk4::graphene::Point::new((x - dx) as f32, (y - dy) as f32);
    widget
        .compute_point(&native, &gtk4::graphene::Point::zero())
        .is_some_and(|origin| {
            let (px, py) = (point.x() - origin.x(), point.y() - origin.y());
            px >= 0.0 && py >= 0.0 && px < widget.width() as f32 && py < widget.height() as f32
        })
}

/// Move the pointer to the far corner of the first monitor: outside every
/// window, which (without a window manager) sit at the origin and are
/// smaller than the screen.
fn move_off_windows(pointer: &xtest::Pointer, widget: &gtk4::Widget) {
    let monitor = widget
        .display()
        .monitors()
        .item(0)
        .and_then(|m| m.downcast::<gdk::Monitor>().ok());
    if let Some(monitor) = monitor {
        let area = monitor.geometry();
        let scale = monitor.scale_factor();
        pointer.move_to(
            (area.x() + area.width() - 1) * scale,
            (area.y() + area.height() - 1) * scale,
        );
    }
}

/// Dispatch every event the server generated for input sent so far: a
/// round trip on GDK's own connection means the server sent them before
/// its reply, so after it they are all queued.
pub(super) fn deliver(display: &gtk4::gdk::Display) {
    display.sync();
    let context = glib::MainContext::default();
    while context.pending() {
        context.iteration(false);
    }
}

/// Move the X pointer to the centre of `widget`, checking where GDK sees
/// it: a toplevel is where its X window is (without a window manager, the
/// root origin unless the backend moved it), and any other placement is
/// corrected from GDK's reading.
pub(super) fn move_pointer_to(pointer: &xtest::Pointer, widget: &gtk4::Widget) {
    let centre = (widget.width() as f32 / 2.0, widget.height() as f32 / 2.0);
    move_pointer_to_point(pointer, widget, centre);
}

/// Move the X pointer to `(x, y)` in `widget`'s coordinates (possibly
/// outside it, but inside its window's surface).
pub(super) fn move_pointer_to_point(
    pointer: &xtest::Pointer,
    widget: &gtk4::Widget,
    (x, y): (f32, f32),
) {
    let display = widget.display();
    let device = display
        .default_seat()
        .and_then(|seat| seat.pointer())
        .expect("the display has a pointer");
    let native = widget.native().expect("the widget is in a window");
    let surface = native.surface().expect("the widget is realized");
    let centre = gtk4::graphene::Point::new(x, y);
    let point = widget
        .compute_point(&native, &centre)
        .expect("the widget is inside its window");
    let (dx, dy) = native.surface_transform();
    let target = (f64::from(point.x()) + dx, f64::from(point.y()) + dy);
    // A popover's surface sits at an offset from its parent's: walk up to
    // the toplevel, which (without a window manager) is at the origin.
    let mut toplevel = surface.clone();
    let mut absolute = target;
    while let Some(popup) = toplevel.downcast_ref::<gdk::Popup>() {
        absolute.0 += f64::from(popup.position_x());
        absolute.1 += f64::from(popup.position_y());
        match popup.parent() {
            Some(parent) => toplevel = parent,
            None => break,
        }
    }
    let scale = f64::from(surface.scale_factor());
    // A toplevel moved off the origin (a status item's popover window,
    // which goes where the tray was clicked).
    if let Some((x, y)) = xtest::window_origin(&toplevel) {
        absolute.0 += f64::from(x) / scale;
        absolute.1 += f64::from(y) / scale;
    }
    let device_px = |logical: f64| (logical * scale).round() as i32;
    pointer.move_to(device_px(absolute.0), device_px(absolute.1));
    let mut on_target = false;
    let mut seen = None;
    for _ in 0..4 {
        // GDK reads the pointer relative to a surface only while it is over
        // it; a popup's own reading is exact, the toplevel's a fallback.
        let reading = surface
            .device_position(&device)
            .map(|(x, y, _)| (target.0 - x, target.1 - y))
            .or_else(|| {
                toplevel
                    .device_position(&device)
                    .map(|(x, y, _)| (absolute.0 - x, absolute.1 - y))
            });
        let Some((ex, ey)) = reading else {
            break;
        };
        seen = Some((ex, ey));
        if ex.abs() < 1.0 && ey.abs() < 1.0 {
            on_target = true;
            break;
        }
        pointer.move_by(device_px(ex), device_px(ey));
    }
    assert!(
        on_target,
        "cannot move the pointer to {target:?} in the widget's window (last error {seen:?})"
    );
}

/// Whether `widget` or a native ancestor below its window is hidden.
fn hidden_in_window(widget: &gtk4::Widget) -> bool {
    let mut current = Some(widget.clone());
    while let Some(w) = current {
        if w.is::<gtk4::Window>() {
            return false;
        }
        if !w.is_visible() {
            return true;
        }
        current = w.parent();
    }
    false
}

/// Press `key` with `modifiers` with real X key events, the pointer first
/// moved onto `widget` (without a window manager the focus follows it).
pub(super) fn key_press_on(widget: &gtk4::Widget, key: Key, modifiers: Modifiers) {
    let display = widget.display();
    assert_eq!(
        display.type_().name(),
        "GdkX11Display",
        "key_press needs an X11 display with XTEST"
    );
    let input = xtest::Pointer::open(&display.name()).expect("the X display has XTEST");
    move_pointer_to(&input, widget);
    let mut held = Vec::new();
    for (flag, keysym) in [
        (Modifiers::SHIFT, keysym::SHIFT_L),
        (Modifiers::CONTROL, keysym::CONTROL_L),
        (Modifiers::ALT, keysym::ALT_L),
        (Modifiers::META, keysym::SUPER_L),
    ] {
        if modifiers.contains(flag) {
            let code = input
                .keycode(keysym)
                .unwrap_or_else(|| panic!("no keycode for modifier {flag:?}"));
            input.key(code, true);
            held.push(code);
        }
    }
    let code = input
        .keycode(keysym::of(key))
        .unwrap_or_else(|| panic!("no keycode for {key:?}"));
    input.key(code, true);
    input.key(code, false);
    for code in held.into_iter().rev() {
        input.key(code, false);
    }
    deliver(&display);
}

/// X keysyms (`X11/keysymdef.h`).
mod keysym {
    use aluminium_core::protocol::Key;

    pub(super) const SHIFT_L: u32 = 0xffe1;
    pub(super) const CONTROL_L: u32 = 0xffe3;
    pub(super) const ALT_L: u32 = 0xffe9;
    pub(super) const SUPER_L: u32 = 0xffeb;

    /// The keysym of the key that produces `key` without Shift.
    pub(super) fn of(key: Key) -> u32 {
        match key {
            // Latin-1 keysyms equal their code points.
            Key::Character(c) => c.to_ascii_lowercase() as u32,
            Key::Enter => 0xff0d,
            Key::Tab => 0xff09,
            Key::Space => 0x20,
            Key::Escape => 0xff1b,
            Key::Backspace => 0xff08,
            Key::Delete => 0xffff,
            Key::Home => 0xff50,
            Key::ArrowLeft => 0xff51,
            Key::ArrowUp => 0xff52,
            Key::ArrowRight => 0xff53,
            Key::ArrowDown => 0xff54,
            Key::PageUp => 0xff55,
            Key::PageDown => 0xff56,
            Key::End => 0xff57,
            Key::F(n) => 0xffbe + u32::from(n.clamp(1, 35)) - 1,
            other => panic!("no X keysym for {other:?}"),
        }
    }
}

/// The accessible press handler of a surface's canvas, set while the
/// surface is clickable.
fn surface_press_handler(root: &gtk4::Widget) -> Option<Rc<dyn Fn()>> {
    root.downcast_ref::<super::canvas::Canvas>()?
        .press_handler()
}

/// Where input cannot be injected (Wayland), emulate GTK's delivery of a
/// primary click as far as signals can: a gesture GTK would not run (its
/// propagation phase is `None`, it takes another button, or its widget is
/// insensitive or unmapped) gets nothing.
fn click_by_signals(click: &gtk4::GestureClick, widget: &gtk4::Widget) {
    let button = click.button();
    let delivered = click.propagation_phase() != gtk4::PropagationPhase::None
        && (button == 0 || button == gtk4::gdk::BUTTON_PRIMARY)
        && widget.is_sensitive()
        && widget.is_mapped();
    if delivered {
        let (x, y) = (
            f64::from(widget.width()) / 2.0,
            f64::from(widget.height()) / 2.0,
        );
        click.emit_by_name::<()>("pressed", &[&1i32, &x, &y]);
        click.emit_by_name::<()>("released", &[&1i32, &x, &y]);
    }
}

/// The first `GtkLabel` below `widget`, depth first.
fn first_label(widget: &gtk4::Widget) -> Option<gtk4::Label> {
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Ok(label) = current.clone().downcast::<gtk4::Label>() {
            return Some(label);
        }
        if let Some(label) = first_label(&current) {
            return Some(label);
        }
        child = current.next_sibling();
    }
    None
}

/// Owned handles for [`BackendTestDriver::perform`].
enum NativeHandles {
    Button(gtk4::Button),
    Entry(gtk4::Entry),
    Password(gtk4::PasswordEntry),
    TextView(gtk4::TextView),
    Check(gtk4::CheckButton),
    Switch(gtk4::Switch),
    Scale(gtk4::Scale),
    Spin(gtk4::SpinButton),
    Select(gtk4::DropDown),
    Radio(Vec<gtk4::CheckButton>),
    Calendar(super::pickers::Calendar),
    ColorWell(super::pickers::Well),
    Surface {
        click: Option<gtk4::GestureClick>,
        motion: Option<gtk4::EventControllerMotion>,
    },
    Other,
}

impl NativeHandles {
    fn of(native: &Native) -> Self {
        match native {
            Native::Button { button, .. } => Self::Button(button.clone()),
            Native::Entry(input) => Self::Entry(input.clone()),
            Native::Password(input) => Self::Password(input.clone()),
            Native::TextArea { view, .. } => Self::TextView(view.clone()),
            Native::Check { check, .. } => Self::Check(check.clone()),
            Native::Switch { switch, .. } => Self::Switch(switch.clone()),
            Native::Scale { scale, .. } => Self::Scale(scale.clone()),
            Native::Spin(field) => Self::Spin(field.widget().clone()),
            Native::Select { drop_down, .. } => Self::Select(drop_down.clone()),
            Native::Radio { rows, .. } => {
                Self::Radio(rows.iter().map(|(row, _)| row.clone()).collect())
            }
            Native::Calendar(calendar) => Self::Calendar(calendar.clone()),
            Native::ColorWell(well) => Self::ColorWell(well.clone()),
            Native::Surface { click, motion, .. } => Self::Surface {
                click: click.clone(),
                motion: motion.clone(),
            },
            _ => Self::Other,
        }
    }
}

impl Drop for GtkTestDriver {
    fn drop(&mut self) {
        self.end_hover();
        let shared = &self.shared;
        stop_timers(shared);
        // Close every open window through the core while its native widgets
        // still exist, as the user closing it would: the core runs the
        // window's cleanups and answers with leaf-first `Destroy`s and
        // `CloseWindow`, which `apply` performs with native callbacks
        // suppressed (unparenting a hovered surface emits `leave`, for
        // one), and its file panels are cancelled.
        let mut open: Vec<WindowId> = shared.state.borrow().windows.keys().copied().collect();
        open.sort();
        for window in open {
            dispatch(shared, Event::WindowCloseRequested { window });
        }
        // From here on nothing reaches the core: what is left is torn down
        // natively, and GTK may still deliver queued events.
        shared.suppress.set(true);
        let (widgets, windows, dialogs) = {
            let mut state = shared.state.borrow_mut();
            let widgets: Vec<WidgetEntry> = state.widgets.drain().map(|(_, e)| e).collect();
            let windows: Vec<gtk4::ApplicationWindow> =
                state.windows.drain().map(|(_, w)| w.window).collect();
            let dialogs: Vec<gio::Cancellable> = state
                .dialogs
                .drain()
                .map(|(_, dialog)| dialog.cancellable)
                .collect();
            (widgets, windows, dialogs)
        };
        for cancellable in dialogs {
            cancellable.cancel();
        }
        for mut entry in widgets {
            native::destroy(&mut entry);
        }
        for window in windows {
            window.destroy();
        }
        shared.system_appearance.restore();
        // What is still held would be down for whatever comes next on this
        // display.
        let display = gtk4::gdk::Display::default();
        if let Some(pointer) = display.and_then(|d| xtest::Pointer::open(&d.name())) {
            for button in 1..=3 {
                pointer.button(button, false);
            }
            for code in std::mem::take(&mut self.keys_down) {
                pointer.key(code, false);
            }
        }
        // Let GTK finish the teardown it queued.
        let context = glib::MainContext::default();
        while context.pending() {
            context.iteration(false);
        }
    }
}

/// The text to insert at the caret of `widget` (a `GtkText` or
/// `GtkTextView`) so that it reads `text`. With `place_caret` (a preedit is
/// about to start), the caret is first moved where that is possible (and
/// any selection dropped); where it is not, the text is what goes in place
/// of the selection. The selection is then left alone: GTK deletes it on
/// `preedit-start`.
fn preedit_for(widget: &gtk4::Widget, text: &str, place_caret: bool) -> Option<String> {
    let (current, caret, selection) =
        if let Some(editable) = widget.dynamic_cast_ref::<gtk4::Editable>() {
            (
                editable.text().to_string(),
                editable.position(),
                editable.selection_bounds(),
            )
        } else {
            let view = widget.downcast_ref::<gtk4::TextView>()?;
            let buffer = view.buffer();
            let (start, end) = buffer.bounds();
            (
                buffer.text(&start, &end, true).to_string(),
                buffer.cursor_position(),
                buffer
                    .selection_bounds()
                    .map(|(start, end)| (start.offset(), end.offset())),
            )
        };
    let chars: Vec<char> = current.chars().collect();
    // What `text` has in place of the characters from `from` to `to`.
    let between = |from: usize, to: usize| {
        let before: String = chars[..from].iter().collect();
        let after: String = chars[to..].iter().collect();
        (text.len() >= before.len() + after.len()
            && text.starts_with(&before)
            && text.ends_with(&after))
        .then(|| text[before.len()..text.len() - after.len()].to_string())
    };
    let fits = |at: usize| between(at, at);
    let caret = (caret.max(0) as usize).min(chars.len());
    if let Some(insert) = fits(caret) {
        if place_caret {
            set_caret(widget, caret as i32);
        }
        return Some(insert);
    }
    if !place_caret {
        return None;
    }
    if let Some(at) = (0..=chars.len()).rev().find(|&at| fits(at).is_some()) {
        set_caret(widget, at as i32);
        return fits(at);
    }
    let (from, to) = selection?;
    between(from.max(0) as usize, (to.max(0) as usize).min(chars.len()))
}

fn set_caret(widget: &gtk4::Widget, at: i32) {
    if let Some(editable) = widget.dynamic_cast_ref::<gtk4::Editable>() {
        editable.select_region(at, at);
    } else if let Some(view) = widget.downcast_ref::<gtk4::TextView>() {
        let buffer = view.buffer();
        let iter = buffer.iter_at_offset(at);
        buffer.place_cursor(&iter);
    }
}

/// `text` (a text widget's buffer) with the marked text of the input method
/// attached to `widget` at `caret`, as the widget shows it.
fn with_preedit(widget: Option<gtk4::Widget>, text: String, caret: i32) -> String {
    let preedit = widget
        .and_then(|w| test_im::TestIm::for_widget(&w))
        .map(|im| im.preedit_string().0.to_string())
        .unwrap_or_default();
    if preedit.is_empty() {
        text
    } else {
        super::ime::splice(&text, caret, &preedit)
    }
}
