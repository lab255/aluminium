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
//!   `value-changed`/`notify::selected` for *programmatic* state changes
//!   too, which the contract forbids forwarding. A `suppress` flag is set
//!   for the whole duration of mutation-batch application and every signal
//!   handler bails out first thing while it is set. This also guarantees
//!   `UiCore::handle_event` is never re-entered from inside batch
//!   application.
//!
//! * **Fonts** — `FontSize`/`Bold`/`TextColor` are applied as Pango
//!   attributes (`AttrSize`/`AttrInt` weight/`AttrColor`) so the platform's
//!   default font family and theme colors stay in charge otherwise. Sizes
//!   are interpreted as Pango points; the text measurer uses the same
//!   interpretation, so layout and rendering always agree (which is the only
//!   thing the contract actually requires of the units). The exceptions
//!   are `TextArea` and `NumberInput`: `GtkTextView` and `GtkSpinButton`
//!   have no attribute API, so their `FontSize` is a CSS rule (`pt`, the
//!   same unit) in a display-wide provider scoped to the one widget by a
//!   unique class.

use aluminium_core::protocol::{
    ColorValue, Event, ImageFit, Mutation, NativeParent, Prop, Rgba, Size, TextAlign, TextMeasurer,
    TextStyle, WidgetId, WidgetKind, WindowId,
};
use aluminium_core::{AluError, UiCore};
use gtk4::gio;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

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
    timers: HashMap<u64, glib::SourceId>,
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
    TextArea {
        /// The frame-mapped root; the text view scrolls inside it.
        scrolled: gtk4::ScrolledWindow,
        view: gtk4::TextView,
        /// Carries the `FontSize` rule (`GtkTextView` has no Pango
        /// attribute API). Registered display-wide — gtk4 0.11 dropped the
        /// per-widget `StyleContext::add_provider` — so it is scoped by
        /// `class` and unregistered again on `Destroy`.
        css: gtk4::CssProvider,
        /// The unique CSS class the font rule is scoped by.
        class: String,
    },
    Picture(gtk4::Picture),
    Progress {
        bar: gtk4::ProgressBar,
        /// Last-applied determinate state, kept because GTK forgets the
        /// fraction while pulsing: it is restored when `Indeterminate`
        /// flips back off.
        value: f64,
        min: f64,
        max: f64,
        /// The pulse timer while indeterminate. Must be removed explicitly
        /// (also on `Destroy`) — dropping a `SourceId` does not stop its
        /// source.
        pulse: Option<glib::SourceId>,
    },
    Select {
        drop_down: gtk4::DropDown,
        /// The string model backing the drop-down; spliced in place when
        /// `Items` changes.
        model: gtk4::StringList,
    },
    Switch(gtk4::Switch),
    Radio {
        /// The frame-sized plain container the rows are `put()` into.
        fixed: gtk4::Fixed,
        /// Hidden group anchor: never shown, never active. Every row joins
        /// its group, which is what keeps GTK's radio-style rendering and
        /// exclusivity intact across `Items` rebuilds (and for single-row
        /// groups, which sibling-to-sibling links could not cover).
        anchor: gtk4::CheckButton,
        /// One grouped check button per item, top to bottom.
        rows: Vec<gtk4::CheckButton>,
        /// Last applied frame height; row placement is re-derived from it
        /// when `Items` changes the row count.
        height: f64,
    },
    Spin {
        spin: gtk4::SpinButton,
        /// Carries the `FontSize` rule, exactly like `TextArea`'s provider
        /// (`GtkSpinButton` has no Pango attribute API either).
        css: gtk4::CssProvider,
        /// The unique CSS class the font rule is scoped by.
        class: String,
    },
    Separator(gtk4::Separator),
    Surface {
        fixed: gtk4::Fixed,
        css: gtk4::CssProvider,
        class: String,
        background: Option<Rgba>,
        border: Option<Rgba>,
        border_width: f32,
        radius: f32,
    },
    /// Stand-in for a widget kind this backend does not implement.
    Placeholder(gtk4::Fixed),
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
            Native::TextArea { scrolled, .. } => scrolled.clone().upcast(),
            Native::Picture(w) => w.clone().upcast(),
            Native::Progress { bar, .. } => bar.clone().upcast(),
            Native::Select { drop_down, .. } => drop_down.clone().upcast(),
            Native::Switch(w) => w.clone().upcast(),
            Native::Radio { fixed, .. } => fixed.clone().upcast(),
            Native::Spin { spin, .. } => spin.clone().upcast(),
            Native::Separator(w) => w.clone().upcast(),
            Native::Surface { fixed, .. } => fixed.clone().upcast(),
            Native::Placeholder(fixed) => fixed.clone().upcast(),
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
    let mut cancelled_dialogs = Vec::new();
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
                ..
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
                ..
            } => create_widget(shared, id, kind, parent, props),
            Mutation::SetProp { id, prop } => {
                let mut state = shared.state.borrow_mut();
                match state.widgets.get_mut(&id) {
                    Some(entry) => apply_prop(shared, id, entry, prop),
                    None => debug_assert!(false, "SetProp for unknown widget {id}"),
                }
            }
            Mutation::SetFrame { id, frame } => {
                let mut state = shared.state.borrow_mut();
                match state.widgets.get_mut(&id) {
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
                        match &mut entry.native {
                            // Row placement is derived from the frame
                            // height; re-place on every frame change.
                            Native::Radio {
                                fixed,
                                rows,
                                height,
                                ..
                            } => {
                                *height = f64::from(frame.height);
                                place_radio_rows(fixed, rows, *height);
                            }
                            // Contract: a divider's orientation is inferred
                            // from its frame — width >= height means
                            // horizontal, else vertical.
                            Native::Separator(separator) => {
                                separator.set_orientation(if frame.width >= frame.height {
                                    gtk4::Orientation::Horizontal
                                } else {
                                    gtk4::Orientation::Vertical
                                });
                            }
                            _ => {}
                        }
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
                    Some(mut entry) => {
                        match &mut entry.native {
                            // A live pulse timer holds the bar and would
                            // keep ticking forever; stop it first.
                            Native::Progress { pulse, .. } => {
                                if let Some(source) = pulse.take() {
                                    source.remove();
                                }
                            }
                            // The font provider was registered display-wide
                            // (see `Native::TextArea`); take it back out.
                            Native::TextArea { view, css, .. } => {
                                gtk4::style_context_remove_provider_for_display(
                                    &view.display(),
                                    css,
                                );
                            }
                            // Same display-wide font provider as `TextArea`.
                            Native::Spin { spin, css, .. } => {
                                gtk4::style_context_remove_provider_for_display(
                                    &spin.display(),
                                    css,
                                );
                            }
                            Native::Surface { fixed, css, .. } => {
                                gtk4::style_context_remove_provider_for_display(
                                    &fixed.display(),
                                    css,
                                );
                            }
                            _ => {}
                        }
                        entry.container.remove(&entry.native.root());
                    }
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
                if shared.state.borrow().windows.is_empty() {
                    let timers = shared
                        .state
                        .borrow_mut()
                        .timers
                        .drain()
                        .map(|(_, source)| source)
                        .collect::<Vec<_>>();
                    for source in timers {
                        source.remove();
                    }
                }
            }
            Mutation::Quit => {
                let timers = shared
                    .state
                    .borrow_mut()
                    .timers
                    .drain()
                    .map(|(_, source)| source)
                    .collect::<Vec<_>>();
                for source in timers {
                    source.remove();
                }
                quit = true;
            }
            Mutation::SetWindowAppearance { .. } => {
                // GTK has no per-window appearance override contract yet.
            }
            Mutation::StartTimer { id, ms } => {
                if let Some(old) = shared.state.borrow_mut().timers.remove(&id) {
                    old.remove();
                }
                let weak = Rc::downgrade(shared);
                let source = glib::timeout_add_local(Duration::from_millis(ms), move || {
                    let Some(shared) = weak.upgrade() else {
                        return glib::ControlFlow::Break;
                    };
                    dispatch(&shared, Event::Tick { id });
                    glib::ControlFlow::Continue
                });
                shared.state.borrow_mut().timers.insert(id, source);
            }
            Mutation::StopTimer { id } => {
                if let Some(source) = shared.state.borrow_mut().timers.remove(&id) {
                    source.remove();
                }
            }
            Mutation::ShowFileDialog { id, .. } => {
                // TODO: implement GtkFileDialog and dispatch a
                // FileDialogCompleted event on its main-context callback.
                cancelled_dialogs.push(id);
            }
            other => aluminium_core::unhandled!("gtk", "Mutation", &other),
        }
    }
    shared.suppress.set(false);
    // Show windows only after the whole batch (first paint is laid out).
    for window in to_show {
        window.present();
    }
    for id in cancelled_dialogs {
        dispatch(shared, Event::FileDialogCompleted { id, path: None });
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
            NativeParent::SurfaceContent(surface) => match state.widgets.get(&surface) {
                Some(WidgetEntry {
                    native: Native::Surface { fixed, .. },
                    ..
                }) => fixed.clone(),
                _ => {
                    debug_assert!(false, "widget {id} created in unknown surface {surface}");
                    return;
                }
            },
            other => {
                // A detached container keeps the id valid without showing it.
                aluminium_core::unhandled!("gtk", "NativeParent", &other);
                gtk4::Fixed::new()
            }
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
        WidgetKind::TextInput | WidgetKind::SecureInput => {
            let entry = gtk4::Entry::new();
            entry.set_visibility(kind != WidgetKind::SecureInput);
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
        WidgetKind::TextArea => {
            let view = gtk4::TextView::new();
            // Word-with-char-fallback wrapping, so lines never overflow the
            // frame horizontally and only the vertical bar can appear.
            view.set_wrap_mode(gtk4::WrapMode::WordChar);
            let scrolled = gtk4::ScrolledWindow::new();
            scrolled.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
            // Text areas are input fields; the frame makes them read as one.
            scrolled.set_has_frame(true);
            scrolled.set_child(Some(&view));
            // The `FontSize` provider, empty until the prop arrives (see
            // `Native::TextArea` for why it is display-wide + class-scoped).
            let class = format!("aluminium-textarea-{}", id.0);
            view.add_css_class(&class);
            let css = gtk4::CssProvider::new();
            gtk4::style_context_add_provider_for_display(
                &view.display(),
                &css,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            let weak = Rc::downgrade(shared);
            view.buffer().connect_changed(move |buffer| {
                if let Some(shared) = weak.upgrade() {
                    let (start, end) = buffer.bounds();
                    dispatch(
                        &shared,
                        Event::TextChanged {
                            id,
                            text: buffer.text(&start, &end, true).to_string(),
                        },
                    );
                }
            });
            Native::TextArea {
                scrolled,
                view,
                css,
                class,
            }
        }
        WidgetKind::Image => {
            let picture = gtk4::Picture::new();
            // GtkPicture's default content-fit is already `Contain`, the
            // protocol default. `Overflow::Hidden` is what keeps `Cover`'s
            // aspect-preserving overshoot clipped to the frame.
            picture.set_overflow(gtk4::Overflow::Hidden);
            Native::Picture(picture)
        }
        WidgetKind::ProgressBar => {
            // Placeholder range; the contract sends `Range` at create time.
            Native::Progress {
                bar: gtk4::ProgressBar::new(),
                value: 0.0,
                min: 0.0,
                max: 1.0,
                pulse: None,
            }
        }
        WidgetKind::Select => {
            let model = gtk4::StringList::new(&[]);
            // No expression: `GtkDropDown` renders `GtkStringList` items
            // directly.
            let drop_down = gtk4::DropDown::new(Some(model.clone()), gtk4::Expression::NONE);
            let weak = Rc::downgrade(shared);
            // `notify::selected` also fires for programmatic `set_selected`
            // and model splices, but those all happen under `suppress`, so
            // only real user picks make it past `dispatch`.
            drop_down.connect_selected_notify(move |drop_down| {
                if let Some(shared) = weak.upgrade() {
                    let index = drop_down.selected();
                    // An empty drop-down has no selection to report.
                    if index == gtk4::INVALID_LIST_POSITION {
                        return;
                    }
                    dispatch(
                        &shared,
                        Event::SelectionChanged {
                            id,
                            index: index as usize,
                        },
                    );
                }
            });
            Native::Select { drop_down, model }
        }
        WidgetKind::Switch => {
            let switch = gtk4::Switch::new();
            let weak = Rc::downgrade(shared);
            // `notify::active` also fires for programmatic `set_active`
            // (the `Checked` prop), but that only ever happens under
            // `suppress`, so only real user flips make it past `dispatch`.
            switch.connect_active_notify(move |switch| {
                if let Some(shared) = weak.upgrade() {
                    dispatch(
                        &shared,
                        Event::Toggled {
                            id,
                            value: switch.is_active(),
                        },
                    );
                }
            });
            Native::Switch(switch)
        }
        WidgetKind::RadioGroup => {
            // The rows themselves are (re)built by `Items`, which the
            // contract guarantees among the create props (before
            // `Selected`); see `rebuild_radio_rows`.
            Native::Radio {
                fixed: gtk4::Fixed::new(),
                anchor: gtk4::CheckButton::new(),
                rows: Vec::new(),
                height: 0.0,
            }
        }
        WidgetKind::NumberInput => {
            // Placeholder range/step; the contract sends `Range` (and the
            // builder always sends `Step`) at create time. GTK implements
            // the editing contract natively: arrow clicks and arrow keys
            // step-and-clamp with a `value-changed` per change, and typed
            // edits commit on Enter or focus loss — unparseable text is
            // reverted to the last committed value without emitting
            // (`numeric` additionally filters non-numeric input as typed).
            let spin = gtk4::SpinButton::with_range(0.0, 1.0, 1.0);
            spin.set_numeric(true);
            // The `FontSize` provider, empty until the prop arrives — the
            // same display-wide + class-scoped route as `TextArea`
            // (`GtkSpinButton` has no Pango attribute API either).
            let class = format!("aluminium-numberinput-{}", id.0);
            spin.add_css_class(&class);
            let css = gtk4::CssProvider::new();
            gtk4::style_context_add_provider_for_display(
                &spin.display(),
                &css,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            let weak = Rc::downgrade(shared);
            spin.connect_value_changed(move |spin| {
                if let Some(shared) = weak.upgrade() {
                    dispatch(
                        &shared,
                        Event::ValueChanged {
                            id,
                            value: spin.value(),
                        },
                    );
                }
            });
            Native::Spin { spin, css, class }
        }
        WidgetKind::Divider => {
            // The orientation is provisional: every `SetFrame` re-infers
            // the real one from the frame's aspect, per contract.
            Native::Separator(gtk4::Separator::new(gtk4::Orientation::Horizontal))
        }
        WidgetKind::Surface => {
            let fixed = gtk4::Fixed::new();
            let class = format!("aluminium-surface-{}", id.0);
            fixed.add_css_class(&class);
            fixed.set_overflow(gtk4::Overflow::Hidden);
            let css = gtk4::CssProvider::new();
            gtk4::style_context_add_provider_for_display(
                &fixed.display(),
                &css,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            Native::Surface {
                fixed,
                css,
                class,
                background: None,
                border: None,
                border_width: 0.0,
                radius: 0.0,
            }
        }
        other => {
            // An empty container keeps the id valid for the frames, props
            // and destroy the core will still send for it.
            aluminium_core::unhandled!("gtk", "WidgetKind", &other);
            Native::Placeholder(gtk4::Fixed::new())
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
        apply_prop(shared, id, &mut entry, prop);
    }
    shared.state.borrow_mut().widgets.insert(id, entry);
}

/// Resolve a protocol colour to sRGB.
///
/// PLACEHOLDER (WS-6): `ColorValue::System` goes through the core's static
/// light-appearance table. Replace it with the theme's named colours so
/// system colours follow the GTK theme and dark mode.
fn resolve_color(color: ColorValue) -> Rgba {
    match color {
        ColorValue::Rgba(rgba) => rgba,
        ColorValue::System(system) => system.placeholder_rgba(),
        other => {
            aluminium_core::unhandled!("gtk", "ColorValue", &other);
            other.placeholder_rgba()
        }
    }
}

/// Apply one prop to one widget. Props that don't apply to the widget's kind
/// are ignored, as the contract requires. Called only while `suppress` is
/// set, so GTK's programmatic-change signals never reach the core.
/// (`shared`/`id` exist solely so a radio group's `Items` rebuild can wire
/// signal handlers on the fresh rows; nothing here borrows `shared.state`.)
fn apply_prop(shared: &Rc<Shared>, id: WidgetId, entry: &mut WidgetEntry, prop: Prop) {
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
                Native::TextArea { view, .. } => {
                    let buffer = view.buffer();
                    let (start, end) = buffer.bounds();
                    // Controlled-input rule, exactly as for `Entry`: writing
                    // the value the buffer already holds would reset caret
                    // and selection — do nothing.
                    if buffer.text(&start, &end, true).as_str() != text {
                        buffer.set_text(&text);
                    }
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
        Prop::Checked(checked) => match &entry.native {
            Native::Check(check) => check.set_active(checked),
            // `set_active` keeps the underlying `state` in sync by default.
            Native::Switch(switch) => switch.set_active(checked),
            _ => {}
        },
        Prop::Value(value) => match &mut entry.native {
            Native::Scale(scale) => scale.set_value(value),
            // GTK clamps to the adjustment's range, matching the headless
            // reference (and, like every programmatic set, silently).
            Native::Spin { spin, .. } => spin.set_value(value),
            Native::Progress {
                bar,
                value: last,
                min,
                max,
                pulse,
            } => {
                *last = value;
                // While indeterminate the value is only remembered, for the
                // flip back to determinate.
                if pulse.is_none() {
                    bar.set_fraction(fraction(*min, *max, value));
                }
            }
            _ => {}
        },
        Prop::Range { min, max } => match &mut entry.native {
            Native::Scale(scale) => {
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
            Native::Progress {
                bar,
                value,
                min: lo,
                max: hi,
                pulse,
            } => {
                *lo = min;
                *hi = max;
                if pulse.is_none() {
                    bar.set_fraction(fraction(min, max, *value));
                }
            }
            // Re-clamps the current value into the new range, matching the
            // headless reference — silently, as we are under `suppress`.
            Native::Spin { spin, .. } => spin.set_range(min, max),
            _ => {}
        },
        Prop::Enabled(enabled) => match &entry.native {
            // For `Radio`, the container's insensitivity propagates to
            // every row — including rows rebuilt by a later `Items`.
            Native::Button { .. }
            | Native::Entry(_)
            | Native::Check(_)
            | Native::Scale(_)
            | Native::Select { .. }
            | Native::Switch(_)
            | Native::Radio { .. }
            | Native::Spin { .. } => {
                entry.native.root().set_sensitive(enabled);
            }
            Native::TextArea { view, .. } => {
                // Not `set_sensitive` on the scrolled window — that would
                // freeze scrolling too. A disabled area is read-only and
                // skipped by focus traversal; its content stays visible
                // and scrollable.
                view.set_editable(enabled);
                view.set_can_focus(enabled);
                view.set_cursor_visible(enabled);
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
                entry.font.color = color.map(resolve_color);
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
        Prop::Source(source) => {
            if let Native::Picture(picture) = &entry.native {
                // Contract: a source that fails to load renders empty and
                // never panics. The existence check catches the common case
                // with a clear message; a file that exists but fails to
                // decode gets the same result from GTK itself (empty
                // picture plus a warning log).
                if std::path::Path::new(&source).exists() {
                    picture.set_filename(Some(&source));
                } else {
                    eprintln!("aluminium-gtk: image source not found: {source}");
                    picture.set_filename(None::<&std::path::Path>);
                }
            }
        }
        Prop::Symbol(_) => {
            // TODO: render a cross-platform symbolic-image source on GTK.
            if let Native::Picture(picture) = &entry.native {
                // SF Symbols are Apple-only; preserve the layout but render
                // an empty image on GTK.
                picture.set_filename(None::<&std::path::Path>);
            }
        }
        Prop::ImageTint(_) => {
            // TODO: apply when a cross-platform symbolic-image source exists.
        }
        Prop::Fit(fit) => {
            if let Native::Picture(picture) = &entry.native {
                // `Cover` overshoots the frame by design; the
                // `Overflow::Hidden` set at creation clips it. An unknown
                // fit keeps the current one.
                let content_fit = match fit {
                    ImageFit::Contain => gtk4::ContentFit::Contain,
                    ImageFit::Cover => gtk4::ContentFit::Cover,
                    ImageFit::Stretch => gtk4::ContentFit::Fill,
                    other => {
                        aluminium_core::unhandled!("gtk", "ImageFit", &other);
                        return;
                    }
                };
                picture.set_content_fit(content_fit);
            }
        }
        Prop::Indeterminate(on) => {
            if let Native::Progress {
                bar,
                value,
                min,
                max,
                pulse,
            } = &mut entry.native
            {
                if on {
                    if pulse.is_none() {
                        // Pulse once so the marquee shows this frame, then
                        // keep it moving from a timer.
                        bar.pulse();
                        let bar = bar.clone();
                        *pulse = Some(glib::timeout_add_local(
                            Duration::from_millis(100),
                            move || {
                                bar.pulse();
                                glib::ControlFlow::Continue
                            },
                        ));
                    }
                } else if let Some(source) = pulse.take() {
                    source.remove();
                    // Pulsing made GTK forget the fraction; restore the
                    // most recent determinate state.
                    bar.set_fraction(fraction(*min, *max, *value));
                }
            }
        }
        Prop::Items(items) => {
            if matches!(entry.native, Native::Radio { .. }) {
                rebuild_radio_rows(shared, id, entry, &items);
            } else if let Native::Select { drop_down, model } = &entry.native {
                // Applied under `suppress`, so neither the splice's model
                // notifications nor the `set_selected` below reach the
                // core — the clamping is silent, per contract.
                let previous = match drop_down.selected() {
                    // Previously empty: fall back to the first item, like
                    // the headless reference implementation.
                    gtk4::INVALID_LIST_POSITION => 0,
                    position => position,
                };
                let strings: Vec<&str> = items.iter().map(String::as_str).collect();
                model.splice(0, model.n_items(), &strings);
                match strings.len() as u32 {
                    0 => drop_down.set_selected(gtk4::INVALID_LIST_POSITION),
                    // Keep the selection while in range, clamp otherwise.
                    count => drop_down.set_selected(previous.min(count - 1)),
                }
            }
        }
        Prop::Selected(index) => match &entry.native {
            Native::Select { drop_down, model } => {
                // Clamped silently (still under `suppress`); an empty list
                // has nothing to select.
                let count = model.n_items();
                if count > 0 {
                    drop_down.set_selected(index.min(count as usize - 1) as u32);
                }
            }
            Native::Radio { rows, .. } => {
                // Same silent clamping; the group turns the previously
                // active row off by itself.
                if let Some(row) = rows.get(index.min(rows.len().saturating_sub(1))) {
                    row.set_active(true);
                }
            }
            _ => {}
        },
        Prop::Step(step) => {
            if let Native::Spin { spin, .. } = &entry.native {
                // Arrow clicks and arrow keys move one step; Page keys ten.
                spin.set_increments(step, step * 10.0);
                // Contract mapping for GTK: climb rate = step, digits 0 for
                // an integral step and 2 otherwise (the fixed two-decimal
                // display is the documented GTK approximation of "plain
                // decimals without trailing zeros").
                spin.set_climb_rate(step);
                spin.set_digits(if step.fract() == 0.0 { 0 } else { 2 });
            }
        }
        Prop::Background(value) => {
            if let Native::Surface { background, .. } = &mut entry.native {
                *background = Some(resolve_color(value));
                refresh_surface(&entry.native);
            }
        }
        Prop::BorderColor(value) => {
            if let Native::Surface { border, .. } = &mut entry.native {
                *border = Some(resolve_color(value));
                refresh_surface(&entry.native);
            }
        }
        Prop::BorderWidth(value) => {
            if let Native::Surface { border_width, .. } = &mut entry.native {
                *border_width = value;
                refresh_surface(&entry.native);
            }
        }
        Prop::CornerRadius(value) => {
            if let Native::Surface { radius, .. } = &mut entry.native {
                *radius = value;
                refresh_surface(&entry.native);
            }
        }
        Prop::Material(_) => {
            // GTK has no native blur material; the current solid background
            // remains as the documented honest fallback.
        }
        Prop::FontFamily(_) => {
            // TODO: select tabular figures for MonoDigits. Font families
            // currently fall back to the System/theme font on GTK.
        }
        Prop::Clickable(_) | Prop::Hoverable(_) => {
            // Surface interaction is implemented by the priority AppKit
            // backend; these capability hints are safe no-ops on GTK.
        }
        other => aluminium_core::unhandled!("gtk", "Prop", &other),
    }
}

fn refresh_surface(native: &Native) {
    let Native::Surface {
        css,
        class,
        background,
        border,
        border_width,
        radius,
        ..
    } = native
    else {
        return;
    };
    let rgba = |c: Rgba| format!("rgba({}, {}, {}, {:.3})", c.r, c.g, c.b, c.a as f32 / 255.0);
    let background = background.map(rgba).unwrap_or_else(|| "transparent".into());
    let border = border.map(rgba).unwrap_or_else(|| "transparent".into());
    css.load_from_data(&format!(
        ".{class} {{ background-color: {background}; border: {border_width}px solid {border}; border-radius: {radius}px; }}"
    ));
}

/// (Re)build a radio group's rows for a new item list. Runs only under
/// `suppress`, so the grouping side effects and the clamped re-selection
/// stay silent — the contract's `Items` rules: keep the current selection
/// while its index is still in range, otherwise clamp to the last item
/// (first when the group was empty), and never emit `SelectionChanged`.
fn rebuild_radio_rows(
    shared: &Rc<Shared>,
    id: WidgetId,
    entry: &mut WidgetEntry,
    items: &[String],
) {
    let Native::Radio {
        fixed,
        anchor,
        rows,
        height,
    } = &mut entry.native
    else {
        return;
    };
    let previous = rows.iter().position(|row| row.is_active()).unwrap_or(0);
    for row in rows.drain(..) {
        fixed.remove(&row);
    }
    for (index, item) in items.iter().enumerate() {
        let row = gtk4::CheckButton::with_label(item);
        // Membership in the hidden anchor's group is what renders (and
        // toggles) the row radio-style; see `Native::Radio`.
        row.set_group(Some(anchor));
        let weak = Rc::downgrade(shared);
        row.connect_toggled(move |row| {
            // The row being turned *off* emits `toggled` too; only the
            // newly active one reports the user's pick.
            if !row.is_active() {
                return;
            }
            if let Some(shared) = weak.upgrade() {
                dispatch(&shared, Event::SelectionChanged { id, index });
            }
        });
        fixed.put(&row, 0.0, 0.0);
        rows.push(row);
    }
    if let Some(row) = rows.get(previous.min(items.len().saturating_sub(1))) {
        row.set_active(true);
    }
    place_radio_rows(fixed, rows, *height);
    // The fresh rows' labels need the current font attributes re-applied.
    refresh_font(entry);
}

/// Mechanically place a radio group's rows inside its frame, per contract:
/// the row pitch is `height / row_count`, each row is vertically centered
/// in its slice and left-aligned. This is not layout — the core never sees
/// the rows; it sized the frame for exactly this many of them.
fn place_radio_rows(fixed: &gtk4::Fixed, rows: &[gtk4::CheckButton], height: f64) {
    if rows.is_empty() {
        return;
    }
    let pitch = height / rows.len() as f64;
    for (index, row) in rows.iter().enumerate() {
        // Rounding at the slice boundaries keeps the total drift-free.
        let top = (index as f64 * pitch).round();
        let bottom = ((index + 1) as f64 * pitch).round();
        // Natural width (rows are left-aligned in the frame) and the full
        // slice as height: the check button centers its content in it.
        row.set_size_request(-1, (bottom - top) as i32);
        fixed.move_(row, 0.0, top);
    }
}

/// Normalized, clamped progress fraction. An empty or inverted range has no
/// meaningful position; show an empty bar rather than divide by zero.
fn fraction(min: f64, max: f64, value: f64) -> f64 {
    let span = max - min;
    if span <= 0.0 {
        return 0.0;
    }
    ((value - min) / span).clamp(0.0, 1.0)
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
        Native::Radio { rows, .. } => {
            // Each row's label takes the attributes exactly like a lone
            // check button's would.
            for row in rows {
                if let Some(label) = check_button_label(row) {
                    label.set_attributes(attrs.as_ref());
                }
            }
        }
        Native::TextArea { css, class, .. } => {
            // No attribute API on text views — the size rides the widget's
            // CSS provider instead. Only `FontSize` applies to text areas,
            // so bold/color are never mapped here; CSS `pt` and Pango
            // points are the same unit, so measurement still agrees.
            match entry.font.size {
                Some(size) => {
                    css.load_from_data(&format!("textview.{class} {{ font-size: {size}pt; }}"));
                }
                None => css.load_from_data(""),
            }
        }
        Native::Spin { css, class, .. } => {
            // Same CSS route as `TextArea`: no attribute API on spin
            // buttons, and only `FontSize` applies to number inputs. The
            // rule inherits from the `spinbutton` node to its inner text.
            match entry.font.size {
                Some(size) => {
                    css.load_from_data(&format!("spinbutton.{class} {{ font-size: {size}pt; }}"));
                }
                None => css.load_from_data(""),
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

/// Find a `GtkCheckButton`'s internal label child (GTK has no public
/// accessor for it, and the v4_8 `CheckButton::set_child` would *replace*
/// the label `set_label` manages rather than expose it). Returns `None`
/// when the check button has no text label — then font props are simply
/// skipped.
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
        // TODO: select tabular figures for MonoDigits; the theme's System
        // family is the measurement fallback for every family for now.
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
