//! [`GtkTestDriver`]: the GTK backend under a test's control.

use super::check::{self, AllocationMismatch, FrameCheck};
use super::native::{self, Native};
use super::{dispatch, props, stop_timers, sync_appearance, xtest, Shared, WidgetEntry};
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::protocol::{
    Appearance, Capabilities, Event, Rect, Size, TextMeasurer, TextStyle, WidgetId, WidgetKind,
    WindowId,
};
use aluminium_core::{AluError, App, UiCore};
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
    shared: Rc<Shared>,
}

impl GtkTestDriver {
    /// Boot `app` with the Pango measurer, as a real run does.
    pub fn new(app: App) -> Result<Self, AluError> {
        Self::build(app, None)
    }

    /// Boot `app` with the core measuring text through `measurer` instead
    /// of Pango. With [`HeuristicMeasurer`](aluminium_core::HeuristicMeasurer)
    /// the frames equal the headless backend's, so a test can compare whole
    /// snapshots, frames included.
    pub fn with_measurer(
        app: App,
        measurer: impl TextMeasurer + 'static,
    ) -> Result<Self, AluError> {
        Self::build(app, Some(Rc::new(measurer)))
    }

    fn build(app: App, measurer: Option<Rc<dyn TextMeasurer>>) -> Result<Self, AluError> {
        gtk4::init().map_err(|e| AluError::Backend(format!("GTK could not start: {e}")))?;
        let shared = Shared::new(
            UiCore::new(app),
            None,
            measurer,
            Rc::new(FrameCheck::default()),
        );
        shared.event_log.replace(Some(Vec::new()));
        shared.boot();
        Ok(GtkTestDriver { shared })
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
        check::mismatches(self.shared.state.borrow().widgets.iter())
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

    /// The native window for `id`.
    pub fn window(&self, id: WindowId) -> Option<gtk4::ApplicationWindow> {
        Some(self.shared.state.borrow().windows.get(&id)?.window.clone())
    }

    /// Whether a `Quit` has been applied.
    pub fn is_quit(&self) -> bool {
        self.shared.quit.get()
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

    /// Whether GTK is currently asked to render its dark variant.
    pub fn renders_dark(&self) -> bool {
        gtk4::Settings::default().is_some_and(|s| s.is_gtk_application_prefer_dark_theme())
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
        let frame = check::allocation(entry)
            .or_else(|| entry.container.frame_of(&root))
            .unwrap_or_default();
        let mut snapshot = WidgetSnapshot::new(entry.kind, frame);
        snapshot.enabled = root.is_sensitive();
        snapshot.hidden = !root.is_visible();
        snapshot.focused = root.state_flags().contains(gtk4::StateFlags::FOCUS_WITHIN);
        snapshot.a11y_role = Some(format!("{:?}", root.accessible_role()));
        match &entry.native {
            Native::Label(label) => snapshot.text = Some(label.text().into()),
            Native::Button { label, .. } => snapshot.text = Some(label.text().into()),
            Native::Check { check, label } => {
                snapshot.text = Some(label.text().into());
                snapshot.checked = Some(check.is_active());
            }
            Native::Entry(input) => snapshot.text = Some(input.text().into()),
            Native::Password(input) => snapshot.text = Some(input.text().into()),
            Native::TextArea { view, .. } => {
                let buffer = view.buffer();
                let (start, end) = buffer.bounds();
                snapshot.text = Some(buffer.text(&start, &end, true).into());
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
            _ => {}
        }
        Some(snapshot)
    }

    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        // A user cannot operate a disabled control, so neither can the
        // driver: every action on one is a no-op. `enabled` is what
        // `snapshot` reports (insensitive, or a read-only text area).
        let enabled = self.snapshot(id).map(|snapshot| snapshot.enabled);
        if enabled == Some(false) {
            return;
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
            panic!("perform {action:?} on unknown widget {id}");
        };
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
                // input.
                if !click_with_real_input(&root) {
                    click_by_signals(&click, &root);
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
            (NativeAction::SetValue(value), NativeHandles::Scale(scale)) => scale.set_value(value),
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
                if hovered {
                    motion.emit_by_name::<()>("enter", &[&1.0f64, &1.0f64]);
                } else {
                    motion.emit_by_name::<()>("leave", &[]);
                }
            }
            (NativeAction::Focus, _) => {
                root.grab_focus();
            }
            (action, _) => panic!("{action:?} is not supported on widget {id}"),
        }
    }
}

/// Click the primary button at the centre of `widget` with real X input
/// (XTEST), so GTK picks the target and runs every controller in its
/// propagation phases as for a user's click; `false` when the display is
/// not X11 or has no XTEST.
fn click_with_real_input(widget: &gtk4::Widget) -> bool {
    let display = widget.display();
    if display.type_().name() != "GdkX11Display" {
        return false;
    }
    let Some(pointer) = xtest::Pointer::open(&display.name()) else {
        return false;
    };
    let Some(device) = display.default_seat().and_then(|seat| seat.pointer()) else {
        return false;
    };
    let native = widget.native().expect("a clicked widget is in a window");
    let surface = native.surface().expect("a clicked widget is realized");
    let centre =
        gtk4::graphene::Point::new(widget.width() as f32 / 2.0, widget.height() as f32 / 2.0);
    let point = widget
        .compute_point(&native, &centre)
        .expect("the widget is inside its window");
    let (dx, dy) = native.surface_transform();
    let target = (f64::from(point.x()) + dx, f64::from(point.y()) + dy);
    let scale = f64::from(surface.scale_factor());
    let device_px = |logical: f64| (logical * scale).round() as i32;
    // Without a window manager a toplevel sits at the root origin; any
    // other placement is corrected by asking GDK where the pointer is.
    pointer.move_to(device_px(target.0), device_px(target.1));
    let mut on_target = false;
    for _ in 0..4 {
        let Some((x, y, _)) = surface.device_position(&device) else {
            break;
        };
        let (ex, ey) = (target.0 - x, target.1 - y);
        if ex.abs() < 1.0 && ey.abs() < 1.0 {
            on_target = true;
            break;
        }
        pointer.move_by(device_px(ex), device_px(ey));
    }
    assert!(
        on_target,
        "cannot move the pointer to {target:?} in the clicked widget's window"
    );
    pointer.button(1, true);
    pointer.button(1, false);
    // A round trip on GDK's own connection: the server sent every event
    // the click generated before this reply, so after it they are all
    // queued, and dispatching what is pending delivers them.
    display.sync();
    let context = glib::MainContext::default();
    while context.pending() {
        context.iteration(false);
    }
    true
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
        // Let GTK finish the teardown it queued.
        let context = glib::MainContext::default();
        while context.pending() {
            context.iteration(false);
        }
    }
}
