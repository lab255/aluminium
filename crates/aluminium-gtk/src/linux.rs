//! The real GTK 4 implementation. Linux-only: the `gtk4` dependency is
//! target-gated, so this module is compiled out everywhere else.
//!
//! Design notes (see `docs/BACKEND_CONTRACT.md` for the normative contract):
//!
//! * **Coordinate container** — each window's child is a `GtkOverlay` whose
//!   main child is an empty `GtkDrawingArea` and whose overlay child is a
//!   `GtkFixed`. Widgets are `put()` into the `GtkFixed` and positioned with
//!   `move_()` + `set_size_request()` using the frames the core computes.
//!
//! * **Resize detection** — GTK 4 has no `size-allocate` signal on plain
//!   widgets, and the window's `default-width`/`default-height` properties
//!   track the *window* size (which includes the client-side headerbar), not
//!   the content area. `GtkDrawingArea` *does* have a documented `resize`
//!   signal that reports its own allocation, and as the overlay's main child
//!   it is allocated exactly the window's content area. So the hidden
//!   drawing area doubles as our content-size probe: its `resize` signal is
//!   `Event::WindowResized`, and its `set_size_request` is the window's
//!   minimum content size. The first `resize` after `present()` also
//!   satisfies the contract's "report the actual content size after showing"
//!   requirement.
//!
//! * **Event echo suppression** — GTK emits `changed`/`toggled`/
//!   `value-changed` for *programmatic* state changes too, which the contract
//!   forbids forwarding. A `suppress` flag is set for the whole duration of
//!   mutation-batch application and every signal handler bails out first
//!   thing while it is set. This also guarantees `UiCore::handle_event` is
//!   never re-entered from inside batch application.
//!
//! * **Fonts** — `FontSize`/`Bold`/`TextColor` are applied as Pango
//!   attributes (`AttrSize`/`AttrInt` weight/`AttrColor`) so the platform's
//!   default font family and theme colors stay in charge otherwise. Sizes
//!   are interpreted as Pango points; the text measurer uses the same
//!   interpretation, so layout and rendering always agree (which is the only
//!   thing the contract actually requires of the units).

use aluminium_core::protocol::{
    Event, Mutation, NativeParent, Prop, Rgba, Size, TextAlign, TextMeasurer, TextStyle, WidgetId,
    WidgetKind, WindowId,
};
use aluminium_core::{AluError, UiCore};
use gtk4::gio;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// Everything the signal handlers need, shared behind one `Rc`. Handlers
/// hold `Weak` references so widgets never keep the state alive on their own.
struct Shared {
    core: UiCore,
    app: gtk4::Application,
    /// Keeps the GLib main loop alive independent of the window count.
    /// `GtkApplication` exits on its own when the last window is destroyed,
    /// but the contract reserves loop exit for `Mutation::Quit` (a
    /// `CloseWindow` of the last window must not quit by itself).
    hold: RefCell<Option<gio::ApplicationHoldGuard>>,
    /// True while a mutation batch is being applied: signal handlers must
    /// ignore everything (programmatic-set echoes, close requests).
    suppress: Cell<bool>,
    state: RefCell<State>,
}

/// The flat native-handle maps. No hierarchy, no layout — the core owns both.
#[derive(Default)]
struct State {
    windows: HashMap<WindowId, WindowEntry>,
    widgets: HashMap<WidgetId, WidgetEntry>,
}

struct WindowEntry {
    window: gtk4::ApplicationWindow,
    /// The coordinate container widgets are `put()` into.
    fixed: gtk4::Fixed,
}

struct WidgetEntry {
    native: Native,
    /// The `GtkFixed` this widget was placed in (window content or a scroll
    /// widget's content); needed for `move_()` and removal.
    container: gtk4::Fixed,
    font: FontState,
}

/// Accumulated font-affecting props, so the Pango attribute list can be
/// rebuilt from scratch whenever any of them changes.
#[derive(Clone, Copy, Default)]
struct FontState {
    size: Option<f32>,
    bold: bool,
    color: Option<Rgba>,
}

/// The native control(s) behind one `WidgetId`.
enum Native {
    Label(gtk4::Label),
    /// The button keeps an explicit `GtkLabel` child so font attributes can
    /// be applied to it directly.
    Button {
        button: gtk4::Button,
        label: gtk4::Label,
    },
    Entry(gtk4::Entry),
    Check(gtk4::CheckButton),
    Scale(gtk4::Scale),
    Scroll {
        scrolled: gtk4::ScrolledWindow,
        /// The scrollable content container children are `put()` into.
        content: gtk4::Fixed,
    },
}

impl Native {
    /// The widget that gets positioned, sized, and removed.
    fn root(&self) -> gtk4::Widget {
        match self {
            Native::Label(w) => w.clone().upcast(),
            Native::Button { button, .. } => button.clone().upcast(),
            Native::Entry(w) => w.clone().upcast(),
            Native::Check(w) => w.clone().upcast(),
            Native::Scale(w) => w.clone().upcast(),
            Native::Scroll { scrolled, .. } => scrolled.clone().upcast(),
        }
    }
}

/// Entry point called by `GtkBackend::run`.
pub(crate) fn run(core: UiCore) -> Result<(), AluError> {
    // No application id, and explicitly non-unique: a fixed id would make
    // every Aluminium-built app one shared single-instance GApplication — a
    // second process would forward `activate` to the first and return
    // without ever showing a window. Every process must be its own primary
    // instance. (Desktop integration wanting a real reverse-DNS id per app
    // would need the id exposed as configuration.)
    let app = gtk4::Application::builder()
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    // `activate` is a `Fn` closure and GLib may emit it more than once; the
    // core is consumed on the first shot.
    let boot: Rc<RefCell<Option<UiCore>>> = Rc::new(RefCell::new(Some(core)));
    // Keeps `Shared` alive while the application runs (handlers only hold
    // weak references).
    let holder: Rc<RefCell<Option<Rc<Shared>>>> = Rc::new(RefCell::new(None));

    // `Shared` holds the `Application` while the Application's signal
    // closures hold `holder` — that loop must be broken explicitly on
    // shutdown (emitted inside `run_with_args`, after the main loop exits)
    // or `Shared` and the whole `UiCore` would outlive `run`.
    let holder_shutdown = holder.clone();
    app.connect_shutdown(move |_| {
        holder_shutdown.borrow_mut().take();
    });

    app.connect_activate(move |app| {
        let Some(core) = boot.borrow_mut().take() else {
            return;
        };
        let shared = Rc::new(Shared {
            core,
            app: app.clone(),
            hold: RefCell::new(Some(app.hold())),
            suppress: Cell::new(false),
            state: RefCell::new(State::default()),
        });
        // Contract order: measurer first, then init, then apply (which
        // presents the windows only after the whole batch is in place).
        shared.core.set_measurer(GtkMeasurer::new());
        let batch = shared.core.init();
        apply(&shared, batch);
        holder.borrow_mut().replace(shared);
    });

    // Empty argv: GTK must not interpret the host process's CLI arguments.
    let _ = app.run_with_args::<&str>(&[]);
    Ok(())
}

/// Translate one backend event into a core round-trip. Every GTK signal
/// handler funnels through here; the `suppress` check drops programmatic
/// echoes emitted while a batch is being applied.
fn dispatch(shared: &Rc<Shared>, event: Event) {
    if shared.suppress.get() {
        return;
    }
    let batch = shared.core.handle_event(event);
    if !batch.is_empty() {
        apply(shared, batch);
    }
}

/// Apply one mutation batch, in order, then present any windows it created
/// and honor `Quit`.
fn apply(shared: &Rc<Shared>, batch: Vec<Mutation>) {
    let mut to_show: Vec<gtk4::ApplicationWindow> = Vec::new();
    let mut quit = false;
    shared.suppress.set(true);
    for mutation in batch {
        match mutation {
            Mutation::CreateWindow {
                window,
                title,
                width,
                height,
                min_width,
                min_height,
            } => {
                create_window(
                    shared,
                    window,
                    &title,
                    width,
                    height,
                    min_width,
                    min_height,
                    &mut to_show,
                );
            }
            Mutation::SetWindowTitle { window, title } => {
                match shared.state.borrow().windows.get(&window) {
                    Some(entry) => entry.window.set_title(Some(&title)),
                    None => debug_assert!(false, "SetWindowTitle for unknown {window:?}"),
                }
            }
            Mutation::Create {
                id,
                kind,
                parent,
                props,
            } => create_widget(shared, id, kind, parent, props),
            Mutation::SetProp { id, prop } => {
                let mut state = shared.state.borrow_mut();
                match state.widgets.get_mut(&id) {
                    Some(entry) => apply_prop(entry, prop),
                    None => debug_assert!(false, "SetProp for unknown widget {id}"),
                }
            }
            Mutation::SetFrame { id, frame } => {
                let state = shared.state.borrow();
                match state.widgets.get(&id) {
                    Some(entry) => {
                        let widget = entry.native.root();
                        entry
                            .container
                            .move_(&widget, f64::from(frame.x), f64::from(frame.y));
                        // Frames are pre-rounded to whole points by the core.
                        widget.set_size_request(
                            frame.width.round() as i32,
                            frame.height.round() as i32,
                        );
                    }
                    None => debug_assert!(false, "SetFrame for unknown widget {id}"),
                }
            }
            Mutation::SetScrollContentSize { id, width, height } => {
                let state = shared.state.borrow();
                match state.widgets.get(&id) {
                    Some(WidgetEntry {
                        native: Native::Scroll { content, .. },
                        ..
                    }) => {
                        // The content Fixed's minimum size is the scrollable
                        // extent; the scrolled window shows a vertical bar
                        // whenever it exceeds the viewport.
                        content.set_size_request(width.round() as i32, height.round() as i32);
                    }
                    _ => debug_assert!(false, "SetScrollContentSize for unknown scroll {id}"),
                }
            }
            Mutation::Destroy { id } => {
                let removed = shared.state.borrow_mut().widgets.remove(&id);
                match removed {
                    // Dropping the entry afterwards releases the GTK refs.
                    Some(entry) => entry.container.remove(&entry.native.root()),
                    None => debug_assert!(false, "Destroy for unknown widget {id}"),
                }
            }
            Mutation::CloseWindow { window } => {
                let removed = shared.state.borrow_mut().windows.remove(&window);
                match removed {
                    // `destroy()` (not `close()`): `close()` would re-emit
                    // `close-request`, which the contract reserves for the
                    // user. All child widgets were already destroyed by the
                    // preceding leaf-first `Destroy` mutations.
                    Some(entry) => entry.window.destroy(),
                    None => debug_assert!(false, "CloseWindow for unknown {window:?}"),
                }
            }
            Mutation::Quit => quit = true,
        }
    }
    shared.suppress.set(false);
    // Show windows only after the whole batch (first paint is laid out).
    for window in to_show {
        window.present();
    }
    if quit {
        // Release the loop hold (only `Quit` may end the loop; `quit()` is
        // authoritative either way, dropping the guard keeps the use count
        // balanced).
        shared.hold.borrow_mut().take();
        shared.app.quit();
    }
}

/// Build a window: `ApplicationWindow` → `Overlay` → (`DrawingArea` probe,
/// `Fixed` coordinate container). See the module docs for why.
#[allow(clippy::too_many_arguments)]
fn create_window(
    shared: &Rc<Shared>,
    id: WindowId,
    title: &str,
    width: f32,
    height: f32,
    min_width: f32,
    min_height: f32,
    to_show: &mut Vec<gtk4::ApplicationWindow>,
) {
    debug_assert!(
        !shared.state.borrow().windows.contains_key(&id),
        "window {id:?} created twice"
    );
    let window = gtk4::ApplicationWindow::new(&shared.app);
    window.set_title(Some(title));
    // GTK's default size is for the whole window (headerbar included), so
    // the content area may come out slightly smaller than requested. That is
    // fine per contract: the probe's first `resize` after presenting reports
    // the actual content size and the core relayouts to it.
    window.set_default_size(width.round() as i32, height.round() as i32);

    // Content-size probe + minimum content size (see module docs).
    let area = gtk4::DrawingArea::new();
    area.set_size_request(min_width.round() as i32, min_height.round() as i32);
    let fixed = gtk4::Fixed::new();
    let overlay = gtk4::Overlay::new();
    overlay.set_child(Some(&area));
    // Overlay children default to halign/valign Fill: the Fixed always
    // covers exactly the content area, so frames are content-relative.
    overlay.add_overlay(&fixed);
    window.set_child(Some(&overlay));

    let weak = Rc::downgrade(shared);
    area.connect_resize(move |_, w, h| {
        if let Some(shared) = weak.upgrade() {
            dispatch(
                &shared,
                Event::WindowResized {
                    window: id,
                    width: w as f32,
                    height: h as f32,
                },
            );
        }
    });

    let weak = Rc::downgrade(shared);
    window.connect_close_request(move |_| {
        let Some(shared) = weak.upgrade() else {
            return glib::signal::Propagation::Proceed;
        };
        if shared.suppress.get() {
            // Programmatic close during batch application: let it happen.
            return glib::signal::Propagation::Proceed;
        }
        // The user asked to close: the core decides (it answers with
        // `CloseWindow`, and `Quit` when this was the last window).
        dispatch(&shared, Event::WindowCloseRequested { window: id });
        glib::signal::Propagation::Stop
    });

    shared.state.borrow_mut().windows.insert(
        id,
        WindowEntry {
            window: window.clone(),
            fixed,
        },
    );
    to_show.push(window);
}

/// Create a native widget, wire its user-interaction signals, apply the
/// initial props, and attach it to its parent container at (0, 0) — the
/// `SetFrame` guaranteed later in the same batch positions it.
fn create_widget(
    shared: &Rc<Shared>,
    id: WidgetId,
    kind: WidgetKind,
    parent: NativeParent,
    props: Vec<Prop>,
) {
    debug_assert!(
        !shared.state.borrow().widgets.contains_key(&id),
        "widget {id} created twice"
    );
    let container: gtk4::Fixed = {
        let state = shared.state.borrow();
        match parent {
            NativeParent::Window(window) => match state.windows.get(&window) {
                Some(entry) => entry.fixed.clone(),
                None => {
                    debug_assert!(false, "widget {id} created in unknown window {window:?}");
                    return;
                }
            },
            NativeParent::ScrollContent(scroll) => match state.widgets.get(&scroll) {
                Some(WidgetEntry {
                    native: Native::Scroll { content, .. },
                    ..
                }) => content.clone(),
                _ => {
                    debug_assert!(false, "widget {id} created in unknown scroll {scroll}");
                    return;
                }
            },
        }
    };

    let native = match kind {
        WidgetKind::Label => {
            let label = gtk4::Label::new(None);
            // Word-with-char-fallback wrapping; only takes effect once the
            // `Wrap` prop turns wrapping on.
            label.set_wrap_mode(pango::WrapMode::WordChar);
            // TextAlign::Start is the protocol default.
            label.set_xalign(0.0);
            Native::Label(label)
        }
        WidgetKind::Button => {
            let label = gtk4::Label::new(None);
            let button = gtk4::Button::new();
            button.set_child(Some(&label));
            let weak = Rc::downgrade(shared);
            button.connect_clicked(move |_| {
                if let Some(shared) = weak.upgrade() {
                    dispatch(&shared, Event::Clicked { id });
                }
            });
            Native::Button { button, label }
        }
        WidgetKind::TextInput => {
            let entry = gtk4::Entry::new();
            let weak = Rc::downgrade(shared);
            entry.connect_changed(move |entry| {
                if let Some(shared) = weak.upgrade() {
                    dispatch(
                        &shared,
                        Event::TextChanged {
                            id,
                            text: entry.text().to_string(),
                        },
                    );
                }
            });
            let weak = Rc::downgrade(shared);
            entry.connect_activate(move |_| {
                if let Some(shared) = weak.upgrade() {
                    dispatch(&shared, Event::Submitted { id });
                }
            });
            Native::Entry(entry)
        }
        WidgetKind::Checkbox => {
            let check = gtk4::CheckButton::new();
            let weak = Rc::downgrade(shared);
            check.connect_toggled(move |check| {
                if let Some(shared) = weak.upgrade() {
                    dispatch(
                        &shared,
                        Event::Toggled {
                            id,
                            value: check.is_active(),
                        },
                    );
                }
            });
            Native::Check(check)
        }
        WidgetKind::Slider => {
            // Placeholder range; the contract sends `Range` at create time.
            let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 1.0, 0.01);
            scale.set_draw_value(false);
            let weak = Rc::downgrade(shared);
            scale.connect_value_changed(move |scale| {
                if let Some(shared) = weak.upgrade() {
                    dispatch(
                        &shared,
                        Event::ValueChanged {
                            id,
                            value: scale.value(),
                        },
                    );
                }
            });
            Native::Scale(scale)
        }
        WidgetKind::Scroll => {
            let scrolled = gtk4::ScrolledWindow::new();
            // Vertical scrolling only, exactly per contract.
            scrolled.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
            let content = gtk4::Fixed::new();
            scrolled.set_child(Some(&content));
            Native::Scroll { scrolled, content }
        }
    };

    container.put(&native.root(), 0.0, 0.0);
    let mut entry = WidgetEntry {
        native,
        container,
        font: FontState::default(),
    };
    // Apply `Value` last: `set_range` clamps the current value, so a value
    // applied before its range would be clipped to the placeholder 0..=1.
    let (values, others): (Vec<Prop>, Vec<Prop>) =
        props.into_iter().partition(|p| matches!(p, Prop::Value(_)));
    for prop in others.into_iter().chain(values) {
        apply_prop(&mut entry, prop);
    }
    shared.state.borrow_mut().widgets.insert(id, entry);
}

/// Apply one prop to one widget. Props that don't apply to the widget's kind
/// are ignored, as the contract requires. Called only while `suppress` is
/// set, so GTK's programmatic-change signals never reach the core.
fn apply_prop(entry: &mut WidgetEntry, prop: Prop) {
    match prop {
        Prop::Text(text) => {
            let mut refresh = false;
            match &entry.native {
                Native::Label(label) => label.set_text(&text),
                Native::Button { label, .. } => label.set_text(&text),
                Native::Entry(input) => {
                    // Controlled-input rule: writing the value the widget
                    // already holds would reset the caret — do nothing.
                    if input.text().as_str() != text {
                        input.set_text(&text);
                    }
                }
                Native::Check(check) => {
                    check.set_label(Some(&text));
                    // set_label can (re)create the internal label widget, so
                    // any font attributes must be re-applied to it.
                    refresh = true;
                }
                _ => {}
            }
            if refresh {
                refresh_font(entry);
            }
        }
        Prop::Placeholder(placeholder) => {
            if let Native::Entry(input) = &entry.native {
                input.set_placeholder_text(Some(&placeholder));
            }
        }
        Prop::Checked(checked) => {
            if let Native::Check(check) = &entry.native {
                check.set_active(checked);
            }
        }
        Prop::Value(value) => {
            if let Native::Scale(scale) = &entry.native {
                scale.set_value(value);
            }
        }
        Prop::Range { min, max } => {
            if let Native::Scale(scale) = &entry.native {
                scale.set_range(min, max);
                // `set_range` leaves the adjustment's increments at the
                // creation-time placeholder (0.01/0.1, right only for
                // 0..=1): rescale so arrow keys move 1% and Page keys 10%
                // of the actual range.
                let span = max - min;
                if span > 0.0 {
                    scale.set_increments(span / 100.0, span / 10.0);
                }
            }
        }
        Prop::Enabled(enabled) => match &entry.native {
            Native::Button { .. } | Native::Entry(_) | Native::Check(_) | Native::Scale(_) => {
                entry.native.root().set_sensitive(enabled);
            }
            _ => {}
        },
        Prop::FontSize(size) => {
            entry.font.size = Some(size);
            refresh_font(entry);
        }
        Prop::Bold(bold) => {
            entry.font.bold = bold;
            refresh_font(entry);
        }
        Prop::TextColor(color) => {
            // Contract: TextColor applies to labels only; `None` restores
            // the theme default (font_attrs simply omits the attribute).
            if matches!(entry.native, Native::Label(_)) {
                entry.font.color = color;
                refresh_font(entry);
            }
        }
        Prop::Wrap(wrap) => {
            if let Native::Label(label) = &entry.native {
                label.set_wrap(wrap);
            }
        }
        Prop::Align(align) => {
            if let Native::Label(label) = &entry.native {
                // Both properties are needed: `xalign` places the layout
                // block inside the allocation (all a single-line label
                // needs, but invisible once a wrapped layout spans the full
                // frame width), while `justify` aligns the lines within the
                // block (all a wrapped label needs, but a no-op on
                // single-line labels).
                let (xalign, justify) = match align {
                    TextAlign::Start => (0.0, gtk4::Justification::Left),
                    TextAlign::Center => (0.5, gtk4::Justification::Center),
                    TextAlign::End => (1.0, gtk4::Justification::Right),
                };
                label.set_xalign(xalign);
                label.set_justify(justify);
            }
        }
    }
}

/// Rebuild and install the Pango attribute list for a widget's current
/// [`FontState`].
fn refresh_font(entry: &WidgetEntry) {
    let attrs = font_attrs(&entry.font);
    match &entry.native {
        Native::Label(label) => label.set_attributes(attrs.as_ref()),
        Native::Button { label, .. } => label.set_attributes(attrs.as_ref()),
        // `Entry::set_attributes` takes a plain reference; an empty list
        // clears previous attributes.
        Native::Entry(input) => input.set_attributes(&attrs.unwrap_or_else(pango::AttrList::new)),
        Native::Check(check) => {
            if let Some(label) = check_button_label(check) {
                label.set_attributes(attrs.as_ref());
            }
        }
        _ => {}
    }
}

/// Build the attribute list for a font state; `None` when everything is at
/// the platform default (so defaults — and dark mode — stay untouched).
fn font_attrs(font: &FontState) -> Option<pango::AttrList> {
    if font.size.is_none() && !font.bold && font.color.is_none() {
        return None;
    }
    let list = pango::AttrList::new();
    if let Some(size) = font.size {
        // Pango points scaled by PANGO_SCALE; matches GtkMeasurer.
        list.insert(pango::AttrSize::new(
            (size * pango::SCALE as f32).round() as i32
        ));
    }
    if font.bold {
        list.insert(pango::AttrInt::new_weight(pango::Weight::Bold));
    }
    if let Some(color) = font.color {
        // Pango wants 16-bit channels; 257 = 0xffff / 0xff.
        list.insert(pango::AttrColor::new_foreground(
            u16::from(color.r) * 257,
            u16::from(color.g) * 257,
            u16::from(color.b) * 257,
        ));
        if color.a != 255 {
            list.insert(pango::AttrInt::new_foreground_alpha(
                u16::from(color.a) * 257,
            ));
        }
    }
    Some(list)
}

/// Find a `GtkCheckButton`'s internal label child (GTK 4.0 has no public
/// accessor for it; `CheckButton::set_child` needs the v4_8 API we don't
/// require). Returns `None` when the check button has no text label — then
/// font props are simply skipped.
fn check_button_label(check: &gtk4::CheckButton) -> Option<gtk4::Label> {
    let mut child = check.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        if let Ok(label) = widget.downcast::<gtk4::Label>() {
            return Some(label);
        }
    }
    None
}

/// Pango-backed [`TextMeasurer`]: measures with the same font family, sizes,
/// and wrap mode the widgets render with, so layout matches rendering.
struct GtkMeasurer {
    /// Keeps the Pango context's owner widget alive.
    _probe: gtk4::Label,
    layout: pango::Layout,
    /// The theme's default font description; size/weight are overridden per
    /// measurement.
    base: pango::FontDescription,
}

impl GtkMeasurer {
    /// Must run after GTK is initialized (i.e. inside `activate`).
    fn new() -> Self {
        // A free-standing hidden label: `pango_context()` works unrooted and
        // carries the theme's default font settings.
        let probe = gtk4::Label::new(None);
        let context = probe.pango_context();
        let base = context
            .font_description()
            .unwrap_or_else(pango::FontDescription::new);
        let layout = pango::Layout::new(&context);
        layout.set_wrap(pango::WrapMode::WordChar);
        GtkMeasurer {
            _probe: probe,
            layout,
            base,
        }
    }
}

impl TextMeasurer for GtkMeasurer {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        let mut desc = self.base.clone();
        desc.set_size((style.size * pango::SCALE as f32).round() as i32);
        desc.set_weight(if style.bold {
            pango::Weight::Bold
        } else {
            pango::Weight::Normal
        });
        self.layout.set_font_description(Some(&desc));
        match max_width {
            // Wrapping measurement: width in Pango units.
            Some(width) => self
                .layout
                .set_width((width.max(1.0) * pango::SCALE as f32).round() as i32),
            None => self.layout.set_width(-1),
        }
        self.layout.set_text(text);
        let (width, height) = self.layout.pixel_size();
        if text.is_empty() {
            // Contract: empty text measures (0, line-height).
            Size::new(0.0, height as f32)
        } else {
            Size::new(width as f32, height as f32)
        }
    }
}
