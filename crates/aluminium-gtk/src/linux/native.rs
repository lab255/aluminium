//! The native control(s) behind each `WidgetId`: creation, signal wiring,
//! frame application and teardown.

use super::canvas::Canvas;
use super::font::FontState;
use super::number::{Change, NumberField};
use super::{dispatch, props, refuse, Shared, WidgetEntry, WidgetState};
use aluminium_core::layout::RADIO_ROW_GAP;
use aluminium_core::protocol::{CellKey, Event, NativeParent, Prop, Rect, WidgetId, WidgetKind};
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use std::rc::Rc;

/// The native control(s) behind one `WidgetId`.
pub(crate) enum Native {
    Label(gtk4::Label),
    /// The button carries its own `GtkLabel` so the font can be applied to
    /// it as Pango attributes.
    Button {
        button: gtk4::Button,
        label: gtk4::Label,
    },
    Entry(gtk4::Entry),
    Password(gtk4::PasswordEntry),
    /// Like `Button`, the check button's label is our own child widget, so
    /// fonts apply without reaching into GTK's private children.
    Check {
        check: gtk4::CheckButton,
        label: gtk4::Label,
    },
    /// The scale sits at its natural height, centred vertically in a
    /// frame-sized wrapper: below its theme minimum (Adwaita's is 34px, the
    /// core's slider is 24pt) a `GtkScale`'s padding swallows the trough.
    Scale {
        wrapper: Canvas,
        scale: gtk4::Scale,
        /// `Prop::Step` and what it needs ([`ScaleSteps`]).
        steps: Rc<ScaleSteps>,
    },
    Scroll {
        scrolled: gtk4::ScrolledWindow,
        /// The scrollable content children are placed in.
        content: Canvas,
    },
    TextArea {
        /// The frame-mapped root; the text view scrolls inside it.
        scrolled: gtk4::ScrolledWindow,
        view: gtk4::TextView,
        /// The CSS font class currently on the view (`GtkTextView` has no
        /// Pango attribute API).
        font_class: Option<String>,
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
        /// (also on `Destroy`): dropping a `SourceId` does not stop it.
        pulse: Option<glib::SourceId>,
    },
    Select {
        drop_down: gtk4::DropDown,
        /// The string model backing the drop-down; spliced in place when
        /// `Items` changes.
        model: gtk4::StringList,
        /// The CSS font class currently on the drop-down.
        font_class: Option<String>,
    },
    /// The switch sits at its natural size, centred in a frame-sized
    /// wrapper: a stretched `GtkSwitch` draws distorted.
    Switch {
        wrapper: Canvas,
        switch: gtk4::Switch,
    },
    Radio {
        /// The frame-sized container the rows are placed in.
        canvas: Canvas,
        /// Hidden group anchor: never shown, never active. Every row joins
        /// its group, which keeps GTK's radio rendering and exclusivity
        /// intact across `Items` rebuilds, single-row groups included.
        anchor: gtk4::CheckButton,
        /// One grouped check button (with its own label) per item.
        rows: Vec<(gtk4::CheckButton, gtk4::Label)>,
    },
    Spin(NumberField),
    Separator(gtk4::Separator),
    Surface {
        canvas: Canvas,
        style: super::canvas::SurfaceStyle,
        click: Option<gtk4::GestureClick>,
        motion: Option<gtk4::EventControllerMotion>,
    },
    /// A vector shape; `paint` is the target fill and stroke (what is on
    /// screen differs while a transaction animates it).
    Shape {
        shape: super::shape::Shape,
        paint: super::shape::ShapePaint,
    },
    /// A split view: pane containers and draggable dividers (see `split`).
    Split(super::split::Split),
    /// A web page on WebKitGTK (see `web_view`).
    #[cfg(feature = "webkit")]
    Web(super::web_view::WebView),
    /// A read-only, append-only log (see `log_view`).
    Log(super::log_view::LogView),
    /// A cell grid (see `cell_grid`).
    CellGrid(super::cell_grid::CellGrid),
    /// A list or table of data rows (see `table`).
    Table(Rc<super::table::Table>),
    /// A calendar in the page (see `pickers`).
    Calendar(super::pickers::Calendar),
    /// A colour well and its dialog (see `pickers`).
    ColorWell(super::pickers::Well),
    /// Stand-in for a widget kind this backend does not implement.
    Placeholder(Canvas),
}

impl Native {
    /// The widget that is placed at the frame and removed on `Destroy`.
    pub(crate) fn root(&self) -> gtk4::Widget {
        match self {
            Native::Label(w) => w.clone().upcast(),
            Native::Button { button, .. } => button.clone().upcast(),
            Native::Entry(w) => w.clone().upcast(),
            Native::Password(w) => w.clone().upcast(),
            Native::Check { check, .. } => check.clone().upcast(),
            Native::Scale { wrapper, .. } => wrapper.clone().upcast(),
            Native::Scroll { scrolled, .. } => scrolled.clone().upcast(),
            Native::TextArea { scrolled, .. } => scrolled.clone().upcast(),
            Native::Picture(w) => w.clone().upcast(),
            Native::Progress { bar, .. } => bar.clone().upcast(),
            Native::Select { drop_down, .. } => drop_down.clone().upcast(),
            Native::Switch { wrapper, .. } => wrapper.clone().upcast(),
            Native::Radio { canvas, .. } => canvas.clone().upcast(),
            Native::Spin(field) => field.widget().clone().upcast(),
            Native::Separator(w) => w.clone().upcast(),
            Native::Surface { canvas, .. } => canvas.clone().upcast(),
            Native::Shape { shape, .. } => shape.clone().upcast(),
            Native::Split(split) => split.canvas.clone().upcast(),
            #[cfg(feature = "webkit")]
            Native::Web(web) => web.view.clone().upcast(),
            Native::Log(log) => log.scrolled.clone().upcast(),
            Native::CellGrid(grid) => grid.root.clone().upcast(),
            Native::Table(table) => table.root.clone().upcast(),
            Native::Calendar(calendar) => calendar.view().clone().upcast(),
            Native::ColorWell(well) => well.root().clone().upcast(),
            Native::Placeholder(canvas) => canvas.clone().upcast(),
        }
    }

    /// The canvas children of this widget are placed in, if it is a native
    /// parent.
    pub(crate) fn child_canvas(&self, parent: NativeParent) -> Option<Canvas> {
        match (self, parent) {
            (Native::Scroll { content, .. }, NativeParent::ScrollContent(_)) => {
                Some(content.clone())
            }
            (Native::Surface { canvas, .. }, NativeParent::SurfaceContent(_)) => {
                Some(canvas.clone())
            }
            (Native::Split(split), NativeParent::SplitPane { pane, .. }) => {
                split.pane(pane as usize)
            }
            (Native::Table(table), NativeParent::TableCell(key)) => Some(table.host(key)),
            _ => None,
        }
    }
}

/// Create a native widget, wire its user-interaction signals, apply the
/// initial props, and place it in its parent's canvas. The `SetFrame` that
/// the contract guarantees later in the same batch gives it its frame.
pub(super) fn create(
    shared: &Rc<Shared>,
    id: WidgetId,
    kind: WidgetKind,
    parent: NativeParent,
    props: Vec<Prop>,
    before: Option<WidgetId>,
) {
    debug_assert!(
        !shared.state.borrow().widgets.contains_key(&id),
        "widget {id} created twice"
    );
    let container: Canvas = {
        let state = shared.state.borrow();
        let found = match parent {
            NativeParent::Window(window) => state.windows.get(&window).map(|w| w.root.clone()),
            NativeParent::ScrollContent(owner)
            | NativeParent::SurfaceContent(owner)
            | NativeParent::SplitPane { split: owner, .. }
            | NativeParent::TableCell(CellKey { table: owner, .. }) => state
                .widgets
                .get(&owner)
                .and_then(|entry| entry.native.child_canvas(parent)),
            other => {
                // A detached canvas keeps the id valid without showing it.
                aluminium_core::unhandled!("gtk", "NativeParent", &other);
                Some(Canvas::new())
            }
        };
        match found {
            Some(canvas) => canvas,
            None => {
                debug_assert!(false, "widget {id} created under unknown parent {parent:?}");
                return;
            }
        }
    };

    // GTK fixes a widget's accessible role when it is constructed, so the
    // role a surface or image is created with comes from its props.
    let role = super::a11y::initial_role(kind, &props);
    // A table's view (a list or a column view) follows its model.
    let native = if kind == WidgetKind::Table {
        Native::Table(super::table::create(shared, id, &props))
    } else {
        build(shared, id, kind, role)
    };
    super::ime::track(shared, id, &native);
    let before_widget = before.and_then(|b| {
        let state = shared.state.borrow();
        let found = state.widgets.get(&b).map(|e| e.native.root());
        debug_assert!(found.is_some(), "widget {id} created before unknown {b}");
        found
    });
    let root = native.root();
    container.put_before(&root, Rect::default(), before_widget.as_ref());
    shared.state.borrow_mut().roots.insert(root, id);
    let mut entry = WidgetEntry {
        kind,
        native,
        container,
        font: FontState::default(),
        font_applied: None,
        frame: None,
        state: WidgetState::default(),
        pointer: None,
        context_gesture: None,
    };
    // Apply `Value` last: `set_range` clamps the current value, so a value
    // applied before its range would be clipped to the placeholder range.
    let (values, others): (Vec<Prop>, Vec<Prop>) =
        props.into_iter().partition(|p| matches!(p, Prop::Value(_)));
    for prop in others.into_iter().chain(values) {
        props::apply(shared, id, &mut entry, prop);
    }
    // Every text-bearing widget gets its font, even one created with no
    // font props: the core measured it at the default font.
    props::refresh_font(shared, &mut entry);
    // A shape without a label is decoration, hidden from assistive
    // technology until it gets one.
    if kind == WidgetKind::Shape {
        super::a11y::sync_hidden(&mut entry);
    }
    // Created inside a disabled surface.
    let root = entry.native.root();
    if !root.is_sensitive() {
        super::a11y::sync_disabled(&root);
    }
    shared.state.borrow_mut().widgets.insert(id, entry);
}

/// Move an existing widget within its native parent (`Mutation::Reorder`).
pub(super) fn reorder(shared: &Shared, id: WidgetId, before: Option<WidgetId>) {
    let state = shared.state.borrow();
    let Some(entry) = state.widgets.get(&id) else {
        debug_assert!(false, "Reorder for unknown widget {id}");
        return;
    };
    let before = before.and_then(|b| {
        let found = state.widgets.get(&b).map(|e| e.native.root());
        debug_assert!(found.is_some(), "Reorder of {id} before unknown {b}");
        found
    });
    entry
        .container
        .reorder(&entry.native.root(), before.as_ref());
    // The first `Default` button in document order may have changed.
    shared.defaults_dirty.set(true);
}

fn build(
    shared: &Rc<Shared>,
    id: WidgetId,
    kind: WidgetKind,
    role: Option<gtk4::AccessibleRole>,
) -> Native {
    match kind {
        WidgetKind::Label => {
            let label = gtk4::Label::new(None);
            label.add_css_class("alu-label");
            // Word wrapping that never breaks inside a word, exactly as the
            // measurer lays text out; it only takes effect once `Wrap`
            // turns wrapping on.
            label.set_wrap_mode(pango::WrapMode::Word);
            // `Truncation::None`, the protocol default: text that does not
            // fit is clipped at the frame (`props::update_label_layout`).
            // TextAlign::Start is the protocol default.
            label.set_xalign(0.0);
            Native::Label(label)
        }
        WidgetKind::Button => {
            let label = gtk4::Label::new(None);
            label.set_ellipsize(pango::EllipsizeMode::End);
            let button = gtk4::Button::new();
            // Padding fitted to the core's chrome (`css::button_chrome_rule`).
            button.add_css_class("alu-button");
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
            connect_editable(shared, id, &entry);
            refuse::guard_text(shared, id, &entry);
            let weak = Rc::downgrade(shared);
            entry.connect_activate(move |_| {
                if let Some(shared) = weak.upgrade() {
                    dispatch(&shared, Event::Submitted { id });
                }
            });
            Native::Entry(entry)
        }
        WidgetKind::SecureInput => {
            let entry = gtk4::PasswordEntry::new();
            entry.set_show_peek_icon(true);
            connect_editable(shared, id, &entry);
            refuse::guard_text(shared, id, &entry);
            let weak = Rc::downgrade(shared);
            entry.connect_activate(move |_| {
                if let Some(shared) = weak.upgrade() {
                    dispatch(&shared, Event::Submitted { id });
                }
            });
            Native::Password(entry)
        }
        WidgetKind::Checkbox => {
            let label = gtk4::Label::new(None);
            label.set_xalign(0.0);
            label.set_ellipsize(pango::EllipsizeMode::End);
            let check = gtk4::CheckButton::new();
            check.set_child(Some(&label));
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
            Native::Check { check, label }
        }
        WidgetKind::Slider => {
            // Placeholder range; the contract sends `Range` at create time.
            let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 1.0, 0.01);
            scale.set_draw_value(false);
            let steps = Rc::new(ScaleSteps::default());
            steps.connect(&scale);
            let weak = Rc::downgrade(shared);
            let st = steps.clone();
            scale.connect_value_changed(move |scale| {
                if st.settle(scale) {
                    return; // put on a step: reported as that change
                }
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
            let wrapper = Canvas::new();
            wrapper.put(&scale, Rect::default());
            Native::Scale {
                wrapper,
                scale,
                steps,
            }
        }
        WidgetKind::Scroll => {
            let scrolled = gtk4::ScrolledWindow::new();
            // Vertical scrolling only, per contract.
            scrolled.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
            let content = Canvas::new();
            scrolled.set_child(Some(&content));
            let weak = Rc::downgrade(shared);
            scrolled.vadjustment().connect_value_changed(move |_| {
                if let Some(shared) = weak.upgrade() {
                    super::ring::scrolled(&shared);
                }
            });
            Native::Scroll { scrolled, content }
        }
        WidgetKind::TextArea => {
            let view = gtk4::TextView::new();
            // Word-with-char-fallback wrapping, so lines never overflow the
            // frame horizontally and only the vertical bar can appear.
            view.set_wrap_mode(gtk4::WrapMode::WordChar);
            // Tab leaves, as from any field (`Prop::TextTabKey`).
            view.set_accepts_tab(false);
            let scrolled = gtk4::ScrolledWindow::new();
            scrolled.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
            // Text areas are input fields; the frame makes them read as one.
            scrolled.set_has_frame(true);
            scrolled.set_child(Some(&view));
            refuse::guard_buffer(shared, id, &view);
            let weak = Rc::downgrade(shared);
            view.buffer().connect_changed(move |buffer| {
                if let Some(shared) = weak.upgrade() {
                    if super::ime::absorb_edit(&shared, id) {
                        return;
                    }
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
                font_class: None,
            }
        }
        WidgetKind::Image => {
            let picture: gtk4::Picture = match role {
                Some(role) => glib::Object::builder()
                    .property("accessible-role", role)
                    .build(),
                None => gtk4::Picture::new(),
            };
            // GtkPicture's default content-fit is already `Contain`, the
            // protocol default. `Overflow::Hidden` keeps `Cover`'s
            // aspect-preserving overshoot clipped to the frame.
            picture.set_overflow(gtk4::Overflow::Hidden);
            Native::Picture(picture)
        }
        WidgetKind::ProgressBar => Native::Progress {
            // Placeholder range; the contract sends `Range` at create time.
            bar: gtk4::ProgressBar::new(),
            value: 0.0,
            min: 0.0,
            max: 1.0,
            pulse: None,
        },
        WidgetKind::Select => {
            let model = gtk4::StringList::new(&[]);
            // No expression: `GtkDropDown` renders `GtkStringList` items
            // directly.
            let drop_down = gtk4::DropDown::new(Some(model.clone()), gtk4::Expression::NONE);
            drop_down.add_css_class("alu-select");
            // Its button, then its list.
            let list = drop_down.last_child().and_downcast::<gtk4::Popover>();
            if let Some(list) = list {
                let weak = Rc::downgrade(shared);
                list.connect_map(move |list| {
                    if let Some(shared) = weak.upgrade() {
                        refuse::keep_closed(&shared, list);
                    }
                });
            }
            let weak = Rc::downgrade(shared);
            // `notify::selected` also fires for programmatic `set_selected`
            // and model splices, but those happen under `suppress`, so only
            // real user picks get past `dispatch`.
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
            Native::Select {
                drop_down,
                model,
                font_class: None,
            }
        }
        WidgetKind::Switch => {
            let switch = gtk4::Switch::new();
            let wrapper = Canvas::new();
            wrapper.put(&switch, Rect::default());
            let weak = Rc::downgrade(shared);
            // `notify::active` also fires for programmatic `set_active`
            // (the `Checked` prop), but only ever under `suppress`.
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
            Native::Switch { wrapper, switch }
        }
        // The rows themselves are (re)built by `Items`, which the contract
        // guarantees among the create props, before `Selected`.
        WidgetKind::RadioGroup => Native::Radio {
            canvas: Canvas::with_role(gtk4::AccessibleRole::RadioGroup),
            anchor: gtk4::CheckButton::new(),
            rows: Vec::new(),
        },
        WidgetKind::NumberInput => {
            let weak = Rc::downgrade(shared);
            let field = NumberField::new(move |value, change| {
                let Some(shared) = weak.upgrade() else { return };
                let event = Event::ValueChanged { id, value };
                match change {
                    Change::Typed => super::dispatch_typed(&shared, id, event),
                    Change::Other => dispatch(&shared, event),
                }
            });
            refuse::guard_text(shared, id, field.widget());
            field.watch_width(shared, id);
            super::number::changed(shared, id);
            Native::Spin(field)
        }
        // The orientation is provisional: every `SetFrame` re-infers it
        // from the frame's aspect, per contract.
        WidgetKind::Divider => {
            Native::Separator(gtk4::Separator::new(gtk4::Orientation::Horizontal))
        }
        WidgetKind::Surface => {
            use gtk4::AccessibleRole as R;
            let canvas = match role.unwrap_or(R::Group) {
                role @ (R::Slider | R::SpinButton | R::ProgressBar) => {
                    let weak = Rc::downgrade(shared);
                    let adjust = move |value| {
                        if let Some(shared) = weak.upgrade() {
                            super::a11y::adjust(&shared, id, value);
                        }
                    };
                    Canvas::range_with_role(role, Box::new(adjust))
                }
                role => Canvas::with_role(role),
            };
            let style = super::canvas::SurfaceStyle::default();
            canvas.set_surface_style(style);
            // Until a prop gives it a use for the pointer.
            canvas.set_pass_through(true);
            Native::Surface {
                canvas,
                style,
                click: None,
                motion: None,
            }
        }
        WidgetKind::SplitView => Native::Split(super::split::Split::new()),
        #[cfg(feature = "webkit")]
        WidgetKind::WebView => Native::Web(super::web_view::WebView::new(shared, id)),
        WidgetKind::LogView => Native::Log(super::log_view::LogView::new()),
        WidgetKind::CellGrid => Native::CellGrid(super::cell_grid::create(shared, id)),
        // The core asks for a calendar only: `date_picker` is off.
        WidgetKind::DatePicker => Native::Calendar(super::pickers::Calendar::new(shared, id)),
        WidgetKind::ColorWell => Native::ColorWell(super::pickers::Well::new(shared, id)),
        WidgetKind::Shape => Native::Shape {
            shape: super::shape::Shape::new(),
            paint: super::shape::ShapePaint::default(),
        },
        other => {
            // An empty canvas keeps the id valid for the frames, props and
            // destroy the core will still send for it.
            aluminium_core::unhandled!("gtk", "WidgetKind", &other);
            Native::Placeholder(Canvas::new())
        }
    }
}

/// `TextChanged` after every user edit of an entry or password entry,
/// except a composition's commit, which `ime` reports.
fn connect_editable(shared: &Rc<Shared>, id: WidgetId, editable: &impl IsA<gtk4::Editable>) {
    let weak = Rc::downgrade(shared);
    editable.connect_changed(move |editable| {
        if let Some(shared) = weak.upgrade() {
            if super::ime::absorb_edit(&shared, id) {
                return;
            }
            dispatch(
                &shared,
                Event::TextChanged {
                    id,
                    text: editable.text().to_string(),
                },
            );
        }
    });
}

/// Apply a new frame to an entry's native internals. The root itself has
/// already been moved by its canvas.
pub(super) fn frame_changed(shared: &Shared, entry: &WidgetEntry, frame: Rect) {
    match &entry.native {
        Native::Table(table) => super::table::frame_changed(table, frame),
        Native::Split(split) => split.resized(frame.width, frame.height),
        // Contract: a divider's orientation is inferred from its frame.
        Native::Separator(separator) => {
            separator.set_orientation(if frame.width >= frame.height {
                gtk4::Orientation::Horizontal
            } else {
                gtk4::Orientation::Vertical
            });
        }
        Native::Switch { wrapper, switch } => {
            let (_, width, _, _) = switch.measure(gtk4::Orientation::Horizontal, -1);
            let (_, height, _, _) = switch.measure(gtk4::Orientation::Vertical, -1);
            wrapper.set_frame(
                switch,
                Rect::new(
                    ((frame.width - width as f32) / 2.0).round(),
                    ((frame.height - height as f32) / 2.0).round(),
                    width as f32,
                    height as f32,
                ),
            );
        }
        Native::Scale { wrapper, scale, .. } => {
            let width = frame.width.round() as i32;
            let (_, height, _, _) = scale.measure(gtk4::Orientation::Vertical, width);
            wrapper.set_frame(
                scale,
                Rect::new(
                    0.0,
                    ((frame.height - height as f32) / 2.0).round(),
                    frame.width,
                    height as f32,
                ),
            );
        }
        Native::Radio { .. } => place_radio_rows(shared, entry),
        _ => {}
    }
}

/// Place a radio group's rows per contract (finding M2): row `i` starts at
/// `i × (row_h + RADIO_ROW_GAP)`, where `row_h` is the row height the core
/// measured the group with (the text line plus the per-row chrome from the
/// platform metrics). Each check button sits at its natural height, centred
/// in its row on an integer offset, and left-aligned. It is at least as wide
/// as the core measured it (its text plus the row chrome): a size class
/// changes how wide the radio is only once GTK next updates styles, and a
/// row measured before then would be too narrow for its text (right to
/// left, the text would run out past its leading edge). Rows are top-aligned:
/// slack in a taller frame stays at the bottom.
pub(super) fn place_radio_rows(shared: &Shared, entry: &WidgetEntry) {
    use aluminium_core::metrics::PlatformMetrics;
    let Native::Radio { canvas, rows, .. } = &entry.native else {
        return;
    };
    let line_h = shared
        .layout_measurer
        .measure("", &entry.font.text_style(), None)
        .height;
    let chrome = shared
        .metrics
        .control_metrics(WidgetKind::RadioGroup, entry.state.control_size)
        .chrome;
    let row_h = line_h + chrome.height;
    let style = entry.font.text_style();
    for (index, (row, label)) in rows.iter().enumerate() {
        let (_, natural, _, _) = row.measure(gtk4::Orientation::Horizontal, -1);
        let text = shared
            .layout_measurer
            .measure(&label.text(), &style, None)
            .width;
        let width = (natural as f32).max((text + chrome.width).ceil());
        let (_, height, _, _) = row.measure(gtk4::Orientation::Vertical, -1);
        let top = index as f32 * (row_h + RADIO_ROW_GAP);
        let offset = ((row_h - height as f32) / 2.0).round();
        canvas.set_frame(row, Rect::new(0.0, top + offset, width, height as f32));
    }
}

/// Release what a widget holds beyond its GTK references, then remove it
/// from its canvas.
pub(super) fn destroy(entry: &mut WidgetEntry) {
    // A capture in progress ends silently.
    if let Some(pointer) = entry.pointer.take() {
        pointer.remove();
    }
    if let Native::Progress { pulse, .. } = &mut entry.native {
        // A live pulse timer holds the bar and would tick forever.
        if let Some(source) = pulse.take() {
            source.remove();
        }
    }
    // Held navigations are refused, so WebKit is not left waiting.
    #[cfg(feature = "webkit")]
    if let Native::Web(web) = &entry.native {
        web.destroy();
    }
    if let Native::CellGrid(grid) = &entry.native {
        super::cell_grid::destroyed(grid);
    }
    if let Native::Table(table) = &entry.native {
        super::table::destroyed(table);
    }
    entry.container.remove(&entry.native.root());
}

/// `Mutation::DecideNavigation` for web view `id`.
pub(super) fn decide_navigation(shared: &Shared, id: WidgetId, navigation: u64, allow: bool) {
    let state = shared.state.borrow();
    match state.widgets.get(&id).map(|e| &e.native) {
        #[cfg(feature = "webkit")]
        Some(Native::Web(web)) => web.decide(navigation, allow),
        _ => {
            let _ = (navigation, allow);
            debug_assert!(false, "DecideNavigation for {id}, not a web view");
        }
    }
}

/// `Mutation::ReloadWebView` for web view `id`.
pub(super) fn reload_web_view(shared: &Shared, id: WidgetId) {
    let state = shared.state.borrow();
    match state.widgets.get(&id).map(|e| &e.native) {
        #[cfg(feature = "webkit")]
        Some(Native::Web(web)) => web.reload(),
        _ => debug_assert!(false, "ReloadWebView for {id}, not a web view"),
    }
}

/// `Mutation::PostWebMessage` for web view `id`.
pub(super) fn post_web_message(shared: &Shared, id: WidgetId, message: String) {
    let state = shared.state.borrow();
    match state.widgets.get(&id).map(|e| &e.native) {
        #[cfg(feature = "webkit")]
        Some(Native::Web(web)) => web.post(message),
        _ => {
            let _ = message;
            debug_assert!(false, "PostWebMessage for {id}, not a web view");
        }
    }
}

/// `Mutation::AppendText` for log view `id`.
pub(super) fn append_text(shared: &Shared, id: WidgetId, text: &str) {
    let state = shared.state.borrow();
    match state.widgets.get(&id).map(|e| &e.native) {
        Some(Native::Log(log)) => log.append(text),
        _ => debug_assert!(false, "AppendText for {id}, not a log view"),
    }
}

/// A slider's `Prop::Step` on its `GtkScale` (the contract's slider
/// rules). The user's own changes come as `change-value`: a key, a Page
/// key or the wheel goes one step from the value shown (also from one the
/// app set between two), a drag or a click in the trough to the nearest
/// step, Home and End to the ends. Any other change that is not the app's
/// own `Value` (assistive technology's, through AT-SPI) is put on a step
/// as it arrives.
#[derive(Default)]
pub(crate) struct ScaleSteps {
    /// `Prop::Step`; 0: every value.
    pub step: std::cell::Cell<f64>,
    /// The app's `Value` is being applied: shown as it is.
    pub applying: std::cell::Cell<bool>,
    /// The value shown after the last change.
    last: std::cell::Cell<f64>,
    /// A pointer button is down on the scale (a drag, not the wheel).
    pressed: std::cell::Cell<bool>,
}

impl ScaleSteps {
    fn range(scale: &gtk4::Scale) -> (f64, f64) {
        let adjustment = scale.adjustment();
        (adjustment.lower(), adjustment.upper())
    }

    fn connect(self: &Rc<Self>, scale: &gtk4::Scale) {
        use aluminium_core::protocol::{next_step, snap_to_step};
        use gtk4::ScrollType as S;
        let raw = gtk4::EventControllerLegacy::new();
        raw.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let st = Rc::downgrade(self);
        raw.connect_event(move |_, event| {
            if let Some(st) = st.upgrade() {
                match event.event_type() {
                    gtk4::gdk::EventType::ButtonPress => st.pressed.set(true),
                    gtk4::gdk::EventType::ButtonRelease => st.pressed.set(false),
                    _ => {}
                }
            }
            gtk4::glib::Propagation::Proceed
        });
        scale.add_controller(raw);
        let st = Rc::downgrade(self);
        scale.connect_change_value(move |scale, kind, value| {
            let Some(st) = st.upgrade() else {
                return gtk4::glib::Propagation::Proceed;
            };
            let step = st.step.get();
            if step <= 0.0 {
                return gtk4::glib::Propagation::Proceed;
            }
            let (min, max) = Self::range(scale);
            let was = scale.value();
            let target = match kind {
                S::StepBackward
                | S::StepLeft
                | S::StepDown
                | S::PageBackward
                | S::PageLeft
                | S::PageDown => next_step(was, min, max, step, false),
                S::StepForward
                | S::StepRight
                | S::StepUp
                | S::PageForward
                | S::PageRight
                | S::PageUp => next_step(was, min, max, step, true),
                S::Start => min,
                S::End => max,
                _ => {
                    let snapped = snap_to_step(value, min, max, step);
                    if snapped == was && value != was && !st.pressed.get() {
                        // The wheel, less than half a step: one step.
                        next_step(was, min, max, step, value > was)
                    } else {
                        snapped
                    }
                }
            };
            if target != was {
                scale.set_value(target);
            }
            gtk4::glib::Propagation::Stop
        });
    }

    /// A change arrived: whether it was off a step and has been put on one
    /// (a second change, which reports itself). The app's own `Value` is
    /// shown as it is.
    fn settle(&self, scale: &gtk4::Scale) -> bool {
        use aluminium_core::protocol::snap_to_step;
        let now = scale.value();
        let step = self.step.get();
        let was = self.last.replace(now);
        if step <= 0.0 || self.applying.get() {
            return false;
        }
        let (min, max) = Self::range(scale);
        let snapped = snap_to_step(now, min, max, step);
        if (snapped - now).abs() < 1e-9 {
            return false;
        }
        // An absolute value (assistive technology's) goes to the nearest
        // step, however near the value before it was: a write is never
        // read as an increment.
        self.last.set(was);
        scale.set_value(snapped);
        true
    }
}
