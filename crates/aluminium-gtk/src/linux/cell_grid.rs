//! `WidgetKind::CellGrid` on GTK 4 (`WAVE6.md` §6.5 and §6.8, W6-H).
//!
//! The core owns the screen, the history, the selection, the copy text and
//! the key table from step 2 on. This module shows the viewport the core
//! sends, does step 1 of the key table (the input method), and reports what
//! the user does.
//!
//! # Widgets
//!
//! ```text
//! GtkOverlay               the widget's frame (the native root)
//! ├── GtkScrolledWindow    wheel and kinetic touchpad scrolling; its
//! │   │                    vertical policy is `External`, so it never
//! │   │                    shows a scroll bar that takes room
//! │   └── CellView         a GtkScrollable: draws the rows, takes the
//! │                        keys, is the accessible terminal
//! └── GtkScrollbar         an overlay indicator over the last column,
//!                          on the same adjustment
//! ```
//!
//! The vertical adjustment is the history's: as tall as every line the
//! core keeps (`CellHistory`) plus the padding under the screen's last
//! whole row. The view draws the viewport's rows at the position of their
//! line (row `r` shows line `top_line + r`, at `(line - first) × height`
//! less the adjustment's value), so before the core answers a scroll the
//! area its rows do not cover shows paint 0's background, never a wrong
//! line.
//!
//! **Every scroll reaches the core.** Whatever moves the adjustment (the
//! wheel, the touchpad and its kinetic deceleration, a drag of the scroll
//! bar, an assistive client setting the scroll bar's value, `Shift-Page
//! Up` through the core) emits `value-changed`, and the view reports
//! `CellScrolled` with the line at the top edge, unless the move was the
//! view's own (placing the core's top line).
//!
//! **No column is lost to a scroll bar.** GTK lays a scrolled window's
//! scroll bars beside the content when overlay scrolling is off (the
//! `gtk-overlay-scrolling` setting, or `GTK_OVERLAY_SCROLLING=0`), and the
//! core counts a grid's columns from the widget's frame. So the scrolled
//! window shows none, and the grid's own bar overlays the cells whatever
//! the setting says.
//!
//! # Drawing
//!
//! Each row is one cached render node, rebuilt only when a patch changes
//! the row (or the cursor blinks on it). Cells are placed on whole device
//! pixels: the core rounds the metrics up at the window's scale. Plain
//! characters of one font and colour go into one `GskTextNode`, each glyph
//! given its cell's width and centred in it, never the font's advances (so
//! there are no ligatures). A character the font lacks is drawn in Pango's
//! fallback font, scaled down if it is wider than its cells. Box drawing
//! and block characters (U+2500 to U+259F) are geometry from the core's
//! `box_glyph`, so lines join at every scale. A cluster of more than one
//! scalar (an emoji sequence, a letter with marks) is shaped as one run,
//! centred in the cells the patch gives it (which may be the width the
//! program chose, `GridFrame::put_cluster`), scaled down to fit and clipped
//! to them. Each glyph not in a batch is clipped to its cells. A render
//! node carries its own transform and clip, so nothing a cluster does
//! reaches the glyphs after it.
//!
//! The cursor is paint 1: a block, bar or underline while the grid has the
//! focus, an outline otherwise. It blinks when the core says so, at GTK's
//! `gtk-cursor-blink-time`, and is steady while the test driver holds the
//! timers (captures). Marked text is drawn at the cursor, underlined, over
//! the cells.
//!
//! # Keys
//!
//! The window's capture-phase key controller hands every press in a
//! focused grid to [`key_pressed`] before anything else. Step 1 gives the
//! press to the grid's `GtkIMMulticontext` (`filter_keypress`): a press it
//! consumed ends there, whether or not it produced text, and its `commit`
//! signal is the only source of text, plain typing included (`CellText`).
//! Skipped by step 1: Alt combinations under `.option_key(Meta)`, and every
//! press in a read-only grid. A commit of a control character during a
//! press is no text: the press goes on. A press it did not take goes to
//! the core as `KeyDown`; whether the core took it
//! (`key_consumed`) decides whether it goes on to the window's key
//! equivalents, menus and default and cancel buttons.
//!
//! # Accessibility
//!
//! The view is a `GtkAccessibleText` with the terminal role (GTK 4.14). Its
//! text is the whole text, history and screen, as on AppKit: the lines the
//! core publishes (`UiCore::cell_text`, read without the screen's lock),
//! each followed by `\n` unless the program wrapped it onto the next, as
//! Copy gives it. The contents, the character count, the caret, the
//! selection and the line at an offset all count in that one text, in
//! characters. GTK 4.14 cannot set a selection from a client (§6.8).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aluminium_core::cells::patch::{Cell as GridCell, CellGridState, PatchError, Received};
use aluminium_core::cells::{box_glyph, BoxCell, BoxPart, CellText, Quarter};
use aluminium_core::inspect::{CellsSnapshot, FrameTime, PresentedFrame, PresentedRow};
use aluminium_core::protocol::{
    CellMetrics, CellPaint, CellPatch, CursorShape, Event, FontFamily, Key, MenuRole, Modifiers,
    Mutation, PointerButton, PointerEvent, PointerPhase, Prop, Rgba, TextPoint, Underline,
    WidgetId, WindowId, PAINT_CURSOR, PAINT_DEFAULT, PAINT_SELECTION, PAINT_SELECTION_UNFOCUSED,
};

use gtk4::gdk;
use gtk4::glib;
use gtk4::graphene;
use gtk4::gsk;
use gtk4::pango;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;

use super::native::Native;
use super::pointer::{Input, Of};
use super::{dispatch, Shared, WidgetEntry};

/// How many presented frames a grid keeps for the test driver before the
/// oldest go (`BackendTestDriver::presented`).
const PRESENTED_KEPT: usize = 4096;

/// How many frame times are kept for `BackendTestDriver::frame_times`.
const FRAME_TIMES_KEPT: usize = 4096;

/// How long the overlay scroll bar stays after the last scroll or hover.
const BAR_SHOWN: Duration = Duration::from_millis(1200);

/// The bit Pango sets on a glyph for a character no font has
/// (`PANGO_GLYPH_UNKNOWN_FLAG`): drawn as a hex box.
const GLYPH_UNKNOWN: u32 = 0x1000_0000;

thread_local! {
    /// When the backend started, for `FrameTime::presented`.
    static EPOCH: Instant = Instant::now();
}

// ---------------------------------------------------------------------------
// The widget

/// A cell grid's native parts.
pub(crate) struct CellGrid {
    pub(crate) root: gtk4::Overlay,
    pub(crate) scrolled: gtk4::ScrolledWindow,
    pub(crate) view: CellView,
    pub(crate) bar: gtk4::Scrollbar,
}

/// Build the widgets of cell grid `id` (see the module docs).
pub(super) fn create(shared: &Rc<Shared>, id: WidgetId) -> CellGrid {
    let view: CellView = glib::Object::new();
    view.imp().shared.replace(Rc::downgrade(shared));
    view.imp().id.set(Some(id));
    let scrolled = gtk4::ScrolledWindow::new();
    // No scroll bar of the scrolled window's own: one beside the content
    // would take columns (see the module docs). `External` keeps its
    // scrolling (the wheel, the touchpad, kinetic deceleration).
    scrolled.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::External);
    scrolled.set_has_frame(false);
    // `External` would take each finger that goes up or down, also with
    // nothing to scroll: see `layout`.
    scrolled.set_kinetic_scrolling(false);
    scrolled.set_child(Some(&view));
    let bar = gtk4::Scrollbar::new(gtk4::Orientation::Vertical, Some(&scrolled.vadjustment()));
    bar.set_halign(gtk4::Align::End);
    bar.set_valign(gtk4::Align::Fill);
    // Adwaita draws an `overlay-indicator` bar thin until it is hovered.
    bar.add_css_class("overlay-indicator");
    bar.set_visible(false);
    bar.set_opacity(0.0);
    let root = gtk4::Overlay::new();
    root.set_child(Some(&scrolled));
    root.add_overlay(&bar);
    root.set_overflow(gtk4::Overflow::Hidden);
    view.imp().bar.replace(Some(bar.downgrade()));
    view.connect_input_method();
    view.connect_pointer();
    view.connect_focus();
    connect_bar_hover(&view, &bar);
    CellGrid {
        root,
        scrolled,
        view,
        bar,
    }
}

/// The bar shows while the pointer is over it, and gets Adwaita's wide
/// `hovering` look.
fn connect_bar_hover(view: &CellView, bar: &gtk4::Scrollbar) {
    let motion = gtk4::EventControllerMotion::new();
    let weak = view.downgrade();
    motion.connect_enter(move |controller, _, _| {
        if let Some(w) = controller.widget() {
            w.add_css_class("hovering");
        }
        if let Some(view) = weak.upgrade() {
            view.imp().bar_hovered.set(true);
            view.show_bar();
        }
    });
    let weak = view.downgrade();
    motion.connect_leave(move |controller| {
        if let Some(w) = controller.widget() {
            w.remove_css_class("hovering");
        }
        if let Some(view) = weak.upgrade() {
            view.imp().bar_hovered.set(false);
            view.show_bar();
        }
    });
    bar.add_controller(motion);
}

/// A cell grid prop; false if `prop` is not one.
pub(super) fn apply_prop(entry: &mut WidgetEntry, prop: &Prop) -> bool {
    let Native::CellGrid(grid) = &entry.native else {
        return false;
    };
    let view = &grid.view;
    match prop {
        Prop::CellMetrics(m) => {
            view.st().metrics = Some(*m);
            view.fonts_changed();
        }
        Prop::CellInput(on) => {
            let was = std::mem::replace(&mut view.st().input, *on);
            if was && !on {
                // Read-only: the input method is reset, and nothing
                // composed reaches a program the user can no longer type
                // to (§6.4).
                view.reset_input_method(true);
            }
        }
        Prop::OptionAsMeta(on) => view.st().option_as_meta = *on,
        Prop::FontFamily(family) => {
            view.st().family = *family;
            view.fonts_changed();
        }
        Prop::Enabled(on) => {
            view.st().enabled = *on;
            super::pointer::set_sensitive(view, *on);
            if !on {
                view.reset_input_method(true);
            }
            view.invalidate_all();
            // The rest (the frame's sensitivity) as for any widget.
            return false;
        }
        // Pointer events are always reported by the view itself, in the
        // viewport's coordinates (see `CellView::pointer`).
        Prop::PointerEvents(_) => {}
        _ => return false,
    }
    true
}

// ---------------------------------------------------------------------------
// The view's state

/// A glyph of a font, as Pango shaped it.
#[derive(Clone)]
struct Glyph {
    font: pango::Font,
    glyph: u32,
    /// The advance, in Pango units.
    width: i32,
}

/// The fonts a grid draws in: regular, bold, italic, bold italic.
struct Fonts {
    descriptions: [pango::FontDescription; 4],
    /// The first face's metrics-bearing font, for marked text.
    glyphs: HashMap<(usize, char), Option<Glyph>>,
}

impl Fonts {
    fn new(size: f32, family: FontFamily) -> Self {
        let mut base = pango::FontDescription::new();
        base.set_family(match family {
            FontFamily::Mono | FontFamily::MonoDigits => super::font::MONO_FAMILY,
            _ => super::font::MONO_FAMILY,
        });
        base.set_absolute_size(f64::from(size) * f64::from(pango::SCALE));
        let with = |bold: bool, italic: bool| {
            let mut d = base.clone();
            d.set_weight(if bold {
                pango::Weight::Bold
            } else {
                pango::Weight::Normal
            });
            d.set_style(if italic {
                pango::Style::Italic
            } else {
                pango::Style::Normal
            });
            d
        };
        Self {
            descriptions: [
                with(false, false),
                with(true, false),
                with(false, true),
                with(true, true),
            ],
            glyphs: HashMap::new(),
        }
    }

    fn index(paint: &CellPaint) -> usize {
        usize::from(paint.bold) + 2 * usize::from(paint.italic)
    }

    /// `c`'s glyph in face `face` (or Pango's fallback for it), if it is
    /// one glyph of one font.
    fn glyph(&mut self, context: &pango::Context, face: usize, c: char) -> Option<Glyph> {
        if let Some(found) = self.glyphs.get(&(face, c)) {
            return found.clone();
        }
        let found =
            shape(context, &self.descriptions[face], &c.to_string()).and_then(|mut items| {
                if items.len() != 1 {
                    return None;
                }
                let (font, glyphs) = items.pop()?;
                let info = glyphs.glyph_info();
                if info.len() != 1 {
                    return None;
                }
                Some(Glyph {
                    font,
                    glyph: info[0].glyph(),
                    width: info[0].geometry().width(),
                })
            });
        self.glyphs.insert((face, c), found.clone());
        found
    }
}

/// `text` itemized (with Pango's font fallback) and shaped in `font`: each
/// item's font and glyphs, in order.
fn shape(
    context: &pango::Context,
    font: &pango::FontDescription,
    text: &str,
) -> Option<Vec<(pango::Font, pango::GlyphString)>> {
    if text.is_empty() {
        return None;
    }
    let attrs = pango::AttrList::new();
    attrs.insert(pango::AttrFontDesc::new(font));
    // Ligatures off: each character is its own glyph where it can be.
    attrs.insert(pango::AttrFontFeatures::new("liga 0, clig 0, calt 0"));
    let items = pango::itemize(context, text, 0, text.len() as i32, &attrs, None);
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let start = item.offset() as usize;
        let end = start + item.length() as usize;
        let mut glyphs = pango::GlyphString::new();
        pango::shape(&text[start..end], item.analysis(), &mut glyphs);
        out.push((item.analysis().font(), glyphs));
    }
    Some(out)
}

/// What a grid's view holds.
pub(crate) struct GridState {
    grid: CellGridState,
    metrics: Option<CellMetrics>,
    family: FontFamily,
    fonts: Option<Fonts>,
    /// `CellInput`: takes text and keys.
    input: bool,
    option_as_meta: bool,
    enabled: bool,
    /// The input method's marked text, and the caret in it (characters).
    marked: Option<(String, usize)>,
    /// The marked text went empty: the end of the composition is reported
    /// from an idle, after a commit that may follow (see
    /// `CellView::preedit_changed`).
    ending: bool,
    /// Set while the input method filters a key press: a commit of a
    /// control character means the press was not text.
    in_key: bool,
    key_not_text: bool,
    /// A `CellSnapshotRequested` owed to the core (`have`).
    snapshot_owed: Option<Option<u64>>,
    /// `PasteCells` requests not yet answered.
    pastes_owed: usize,
    /// A patch that broke the contract was logged.
    warned: bool,
    /// The history's first line the adjustment was laid out with.
    laid_first: Option<u64>,
    /// The adjustment is being moved by the view, not by the user.
    scrolling_by_code: bool,
    /// The cursor's blink phase: shown.
    blink_on: bool,
    blink_timer: Option<glib::SourceId>,
    /// Each viewport row's render node, while it is current.
    rows: Vec<Option<gsk::RenderNode>>,
    /// Whether the cached rows were drawn with the keyboard focus (the
    /// selection's paint and the cursor's look depend on it).
    rows_focused: bool,
    /// Frames drawn, kept while the test driver reads them.
    presented: Vec<PresentedFrame>,
    frame_times: Vec<FrameTime>,
    /// The UI-thread time spent taking the patches not yet drawn.
    pending_work: Option<Duration>,
    /// Events the grid sent, kept while the test driver records them.
    recorded: Option<Vec<Event>>,
    /// The cached accessibility text.
    a11y: Option<Rc<A11yText>>,
    /// Click counting: the last primary press's time, place and count.
    last_press: Option<(u32, f64, f64, u32, u32)>,
    /// The button a press is held with, and its click count.
    pressed: Option<(u32, u32)>,
    /// The press that is.
    press: Option<Rc<Input>>,
    /// Whether that press was reported.
    reported: bool,
    /// Where the pointer was last reported.
    pointer_at: (f64, f64),
    /// The bar's hide timer.
    bar_timer: Option<glib::SourceId>,
}

impl Default for GridState {
    fn default() -> Self {
        Self {
            grid: CellGridState::new(),
            metrics: None,
            family: FontFamily::Mono,
            fonts: None,
            input: false,
            option_as_meta: false,
            enabled: true,
            marked: None,
            ending: false,
            in_key: false,
            key_not_text: false,
            snapshot_owed: None,
            pastes_owed: 0,
            warned: false,
            laid_first: None,
            scrolling_by_code: false,
            blink_on: true,
            blink_timer: None,
            rows: Vec::new(),
            rows_focused: false,
            presented: Vec::new(),
            frame_times: Vec::new(),
            pending_work: None,
            recorded: None,
            a11y: None,
            last_press: None,
            pressed: None,
            press: None,
            reported: false,
            pointer_at: (0.0, 0.0),
            bar_timer: None,
        }
    }
}

// ---------------------------------------------------------------------------
// The view

mod imp {
    use super::*;
    use std::sync::OnceLock;

    #[derive(Default)]
    pub struct CellView {
        pub(super) shared: RefCell<Weak<Shared>>,
        pub(super) id: Cell<Option<WidgetId>>,
        pub(super) st: RefCell<GridState>,
        pub(super) im: RefCell<Option<gtk4::IMMulticontext>>,
        pub(super) hadjustment: RefCell<Option<gtk4::Adjustment>>,
        pub(super) vadjustment: RefCell<Option<gtk4::Adjustment>>,
        pub(super) vhandler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) bar: RefCell<Option<glib::WeakRef<gtk4::Scrollbar>>>,
        pub(super) bar_hovered: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CellView {
        const NAME: &'static str = "AluminiumCellView";
        type Type = super::CellView;
        type ParentType = gtk4::Widget;
        type Interfaces = (gtk4::Scrollable, gtk4::AccessibleText);

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("alu-cell-grid");
            klass.set_accessible_role(gtk4::AccessibleRole::Terminal);
        }
    }

    impl ObjectImpl for CellView {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecOverride::for_interface::<gtk4::Scrollable>("hadjustment"),
                    glib::ParamSpecOverride::for_interface::<gtk4::Scrollable>("vadjustment"),
                    glib::ParamSpecOverride::for_interface::<gtk4::Scrollable>("hscroll-policy"),
                    glib::ParamSpecOverride::for_interface::<gtk4::Scrollable>("vscroll-policy"),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "hadjustment" => {
                    self.hadjustment
                        .replace(value.get::<Option<gtk4::Adjustment>>().ok().flatten());
                }
                "vadjustment" => {
                    let adjustment = value.get::<Option<gtk4::Adjustment>>().ok().flatten();
                    self.obj().set_vadjustment(adjustment);
                }
                _ => {}
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "hadjustment" => self.hadjustment.borrow().to_value(),
                "vadjustment" => self.vadjustment.borrow().to_value(),
                _ => gtk4::ScrollablePolicy::Minimum.to_value(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_focusable(true);
            obj.set_focus_on_click(true);
            obj.set_overflow(gtk4::Overflow::Hidden);
            // Columns run left to right whatever the locale (§6.6).
            obj.set_direction(gtk4::TextDirection::Ltr);
            obj.update_property(&[gtk4::accessible::Property::MultiLine(true)]);
        }

        fn dispose(&self) {
            let mut st = self.st.borrow_mut();
            if let Some(timer) = st.blink_timer.take() {
                timer.remove();
            }
            if let Some(timer) = st.bar_timer.take() {
                timer.remove();
            }
            drop(st);
            if let Some(im) = self.im.take() {
                im.set_client_widget(None::<&gtk4::Widget>);
            }
        }
    }

    impl WidgetImpl for CellView {
        fn measure(&self, _orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            (0, 0, -1, -1)
        }

        fn size_allocate(&self, _width: i32, _height: i32, _baseline: i32) {
            self.obj().layout();
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            self.obj().draw(snapshot);
        }

        fn unrealize(&self) {
            self.obj().reset_input_method(true);
            self.parent_unrealize();
        }
    }

    impl ScrollableImpl for CellView {}

    impl AccessibleTextImpl for CellView {
        fn attributes(
            &self,
            _offset: u32,
        ) -> Vec<(gtk4::AccessibleTextRange, glib::GString, glib::GString)> {
            Vec::new()
        }

        fn default_attributes(&self) -> Vec<(glib::GString, glib::GString)> {
            Vec::new()
        }

        fn caret_position(&self) -> u32 {
            self.obj()
                .a11y()
                .map_or(0, |t| t.caret_offset().min(u32::MAX as usize) as u32)
        }

        fn contents(&self, start: u32, end: u32) -> Option<glib::Bytes> {
            let text = self.obj().a11y()?;
            Some(text.bytes(start as usize, end as usize))
        }

        fn contents_at(
            &self,
            offset: u32,
            granularity: gtk4::AccessibleTextGranularity,
        ) -> Option<(u32, u32, glib::Bytes)> {
            let text = self.obj().a11y()?;
            let (start, end) = text.unit_at(offset as usize, granularity);
            let bytes = glib::Bytes::from_owned(text.string(start, end).into_bytes());
            Some((start as u32, end as u32, bytes))
        }

        fn selection(&self) -> Vec<gtk4::AccessibleTextRange> {
            self.obj()
                .a11y()
                .and_then(|t| t.selected_range())
                .map(|(start, len)| vec![gtk4::AccessibleTextRange::new(start, len)])
                .unwrap_or_default()
        }
    }
}

glib::wrapper! {
    /// The view of a cell grid (see the module docs).
    pub struct CellView(ObjectSubclass<imp::CellView>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget,
            gtk4::Scrollable, gtk4::AccessibleText;
}

impl CellView {
    fn st(&self) -> std::cell::RefMut<'_, GridState> {
        self.imp().st.borrow_mut()
    }

    pub(crate) fn id(&self) -> WidgetId {
        self.imp().id.get().unwrap_or(WidgetId(0))
    }

    fn shared(&self) -> Option<Rc<Shared>> {
        self.imp().shared.borrow().upgrade()
    }

    fn send(&self, event: Event) {
        self.record(&event);
        if let Some(shared) = self.shared() {
            dispatch(&shared, event);
        }
    }

    /// Keep `event` for the test driver, if it records.
    pub(crate) fn record(&self, event: &Event) {
        if let Some(recorded) = self.st().recorded.as_mut() {
            recorded.push(event.clone());
        }
    }

    fn im(&self) -> Option<gtk4::IMMulticontext> {
        self.imp().im.borrow().clone()
    }

    fn fonts_changed(&self) {
        let mut st = self.st();
        st.fonts = st.metrics.map(|m| Fonts::new(m.font_size, st.family));
        drop(st);
        self.invalidate_all();
        self.layout();
    }

    /// Drop every row's cached node and redraw.
    fn invalidate_all(&self) {
        self.st().rows.iter_mut().for_each(|r| *r = None);
        self.queue_draw();
    }

    fn invalidate_row(&self, row: u16) {
        if let Some(r) = self.st().rows.get_mut(usize::from(row)) {
            *r = None;
        }
        self.queue_draw();
    }

    fn invalidate_cursor(&self) {
        let (cursor, marked) = {
            let st = self.st();
            (st.grid.viewport.cursor, st.marked.is_some())
        };
        match cursor {
            Some(c) => self.invalidate_row(c.row),
            None if marked => self.queue_draw(),
            None => {}
        }
    }

    // ---- scrolling ----

    fn set_vadjustment(&self, adjustment: Option<gtk4::Adjustment>) {
        let imp = self.imp();
        if let (Some(old), Some(handler)) = (imp.vadjustment.take(), imp.vhandler.take()) {
            old.disconnect(handler);
        }
        if let Some(adjustment) = &adjustment {
            let weak = self.downgrade();
            let handler = adjustment.connect_value_changed(move |adjustment| {
                if let Some(view) = weak.upgrade() {
                    view.scrolled(adjustment.value());
                }
            });
            imp.vhandler.replace(Some(handler));
        }
        imp.vadjustment.replace(adjustment);
        self.layout();
    }

    fn vadjustment(&self) -> Option<gtk4::Adjustment> {
        self.imp().vadjustment.borrow().clone()
    }

    /// Size the adjustment to the history and keep where the user scrolled
    /// when it still shows the core's top line; otherwise go to the core's
    /// top line (see the module docs).
    fn layout(&self) {
        let Some(adjustment) = self.vadjustment() else {
            return;
        };
        let page = f64::from(self.height().max(0));
        let (h, rows, first, end, top, size_ok, old_first) = {
            let st = self.st();
            let Some(m) = st.metrics else { return };
            let v = &st.grid.viewport;
            (
                f64::from(m.height),
                v.size.1,
                v.history.first_line,
                v.history.end_line,
                v.top_line,
                v.size.1 > 0,
                st.laid_first,
            )
        };
        if h <= 0.0 || !size_ok {
            return;
        }
        // The screen is the viewport less its extra row; what is left of
        // the page under it is padding.
        let screen_rows = f64::from(rows.saturating_sub(1));
        let padding = (page - screen_rows * h).max(0.0);
        let lines = end.saturating_sub(first) as f64;
        let upper = (lines * h + padding).max(page);
        // The line at the top edge now, by the numbering the adjustment
        // was laid out in.
        let current = old_first.map(|f| f as f64 + adjustment.value() / h);
        let keep = current.filter(|c| c.is_finite() && c.floor() as u64 == top);
        let target_line = keep.unwrap_or(top as f64);
        let value = ((target_line - first as f64) * h).clamp(0.0, (upper - page).max(0.0));
        self.st().laid_first = Some(first);
        self.st().scrolling_by_code = true;
        adjustment.configure(value, 0.0, upper, h, (page - h).max(h), page);
        self.st().scrolling_by_code = false;
        // A finger drags the lines if there are any out of sight, and selects
        // if not. (The wheel does not ask this.)
        let scrolled = self.parent().and_downcast::<gtk4::ScrolledWindow>();
        if let Some(scrolled) = scrolled {
            scrolled.set_kinetic_scrolling(upper > page);
        }
        self.update_bar();
        self.queue_draw();
    }

    /// The adjustment moved.
    fn scrolled(&self, value: f64) {
        self.queue_draw();
        let (by_code, h, first) = {
            let st = self.st();
            (
                st.scrolling_by_code,
                st.metrics.map(|m| f64::from(m.height)),
                st.laid_first,
            )
        };
        if by_code {
            return;
        }
        self.show_bar();
        let (Some(h), Some(first)) = (h, first) else {
            return;
        };
        if h <= 0.0 {
            return;
        }
        let line = first as f64 + value / h;
        // `dispatch` drops events while a batch is applied: a move GTK
        // makes then (a resize clamping the value) is the layout's.
        self.send(Event::CellScrolled {
            id: self.id(),
            line,
        });
    }

    /// The scroll bar is in the tree while there is history to scroll (so
    /// assistive technology can scroll with it), drawn only for a while
    /// after a scroll or while hovered (see [`show_bar`](Self::show_bar)).
    fn update_bar(&self) {
        let Some(bar) = self.bar() else { return };
        let scrollable = self
            .vadjustment()
            .is_some_and(|a| a.upper() - a.page_size() > 0.5);
        if scrollable != bar.is_visible() {
            bar.set_opacity(0.0);
            bar.set_visible(scrollable);
        }
    }

    fn bar(&self) -> Option<gtk4::Scrollbar> {
        self.imp().bar.borrow().as_ref().and_then(|w| w.upgrade())
    }

    /// Draw the overlay bar for a while (scrolled or hovered), as GTK's
    /// overlay indicators do. Never while the test driver holds the timers
    /// (captures stay steady).
    fn show_bar(&self) {
        let Some(bar) = self.bar() else { return };
        self.update_bar();
        let held = self.shared().is_some_and(|s| s.timers_held.get());
        if held || !bar.is_visible() {
            bar.set_opacity(0.0);
            return;
        }
        bar.set_opacity(1.0);
        if let Some(timer) = self.st().bar_timer.take() {
            timer.remove();
        }
        if self.imp().bar_hovered.get() {
            return;
        }
        let weak = self.downgrade();
        let timer = glib::timeout_add_local_once(BAR_SHOWN, move || {
            if let Some(view) = weak.upgrade() {
                view.st().bar_timer = None;
                if !view.imp().bar_hovered.get() {
                    if let Some(bar) = view.bar() {
                        bar.set_opacity(0.0);
                    }
                }
            }
        });
        self.st().bar_timer = Some(timer);
    }

    /// The y of viewport row `row`'s top edge in the view.
    fn row_y(&self, row: u16) -> Option<f64> {
        let st = self.st();
        let m = st.metrics?;
        let first = st.laid_first?;
        let v = &st.grid.viewport;
        let value = self.vadjustment().map_or(0.0, |a| a.value());
        let line = v.top_line + u64::from(row);
        Some((line.saturating_sub(first)) as f64 * f64::from(m.height) - value)
    }

    /// The line at the view's top edge.
    pub(crate) fn scrolled_line(&self) -> Option<f64> {
        let st = self.st();
        let h = f64::from(st.metrics?.height);
        let first = st.laid_first?;
        drop(st);
        Some(first as f64 + self.vadjustment()?.value() / h)
    }

    // ---- patches ----

    /// Take a patch from the core. Returns whether it was applied.
    pub(crate) fn receive(&self, patch: &CellPatch) -> bool {
        let started = Instant::now();
        let before = Before::of(&self.st().grid.viewport);
        let received = self.st().grid.receive(patch);
        match received {
            Ok(Received::Applied) => {
                {
                    let mut st = self.st();
                    st.snapshot_owed = None;
                    *st.pending_work.get_or_insert(Duration::ZERO) += started.elapsed();
                    st.a11y = None;
                    let rows = usize::from(st.grid.viewport.size.1);
                    st.rows.resize(rows, None);
                }
                self.invalidate_patch(patch, &before);
                self.layout();
                self.update_blink();
                self.update_cursor_location();
                self.accessible_changed(&before);
                true
            }
            Ok(Received::RequestSnapshot { have }) | Err(PatchError::MissingBase { have }) => {
                self.st().snapshot_owed = Some(have);
                false
            }
            Ok(Received::Ignored) => false,
            Err(PatchError::Invalid(why)) => {
                let mut st = self.st();
                if !std::mem::replace(&mut st.warned, true) {
                    eprintln!(
                        "aluminium-gtk: ignoring an invalid cell patch for {} (a core bug): {why}",
                        self.id()
                    );
                }
                false
            }
        }
    }

    /// Mark the rows a patch changed for drawing.
    fn invalidate_patch(&self, patch: &CellPatch, before: &Before) {
        let (size, cursor, selection_rows) = {
            let st = self.st();
            let v = &st.grid.viewport;
            (
                v.size,
                v.cursor.map(|c| c.row),
                v.selection.iter().map(|s| s.row).collect::<Vec<_>>(),
            )
        };
        if patch.is_snapshot() || !patch.paints.is_empty() || size != before.size {
            self.invalidate_all();
            return;
        }
        let mut rows: Vec<u16> = Vec::new();
        if let Some(shift) = patch.shift {
            // The shifted rows' nodes move with them.
            let mut st = self.st();
            let (top, bottom) = (usize::from(shift.top), usize::from(shift.bottom));
            if bottom <= st.rows.len() && top < bottom {
                let by = shift.by;
                let span = &mut st.rows[top..bottom];
                let n = usize::from(by.unsigned_abs()).min(span.len());
                if by > 0 {
                    span.rotate_left(n);
                    let len = span.len();
                    span[len - n..].iter_mut().for_each(|r| *r = None);
                } else {
                    span.rotate_right(n);
                    span[..n].iter_mut().for_each(|r| *r = None);
                }
            } else {
                rows.extend(shift.top..shift.bottom);
            }
        }
        rows.extend(patch.runs.iter().map(|r| r.row));
        rows.extend(before.cursor);
        rows.extend(cursor);
        if patch.selection.is_some() {
            rows.extend(before.selection.iter().copied());
            rows.extend(selection_rows);
        }
        rows.sort_unstable();
        rows.dedup();
        for row in rows {
            self.invalidate_row(row);
        }
        self.queue_draw();
    }

    /// What the grid owes the core, taken: a snapshot request, then pastes.
    fn take_request(&self) -> Option<Request> {
        let id = self.id();
        let mut st = self.st();
        if let Some(have) = st.snapshot_owed.take() {
            // Asked once until a snapshot comes (§2.4).
            st.grid.awaiting_snapshot = true;
            return Some(Request::Event(Event::CellSnapshotRequested { id, have }));
        }
        if st.pastes_owed > 0 {
            st.pastes_owed -= 1;
            return Some(Request::Paste);
        }
        None
    }

    fn paste_requested(&self) {
        self.st().pastes_owed += 1;
    }

    // ---- focus ----

    fn connect_focus(&self) {
        let focus = gtk4::EventControllerFocus::new();
        let weak = self.downgrade();
        focus.connect_enter(move |_| {
            if let Some(view) = weak.upgrade() {
                if let Some(im) = view.im() {
                    im.focus_in();
                }
                view.focus_changed();
            }
        });
        let weak = self.downgrade();
        focus.connect_leave(move |_| {
            if let Some(view) = weak.upgrade() {
                // The input method is reset and marked text dropped
                // (§6.4): nothing reaches a program the user has left.
                view.reset_input_method(true);
                if let Some(im) = view.im() {
                    im.focus_out();
                }
                view.focus_changed();
                // Once GTK has moved the focus: where it went.
                let weak = view.downgrade();
                glib::idle_add_local_once(move || {
                    if let Some(view) = weak.upgrade() {
                        view.return_after_popover();
                    }
                });
            }
        });
        self.add_controller(focus);
        // `has-focus` also follows the window's activation and a popover
        // taking the keyboard and giving it back, which the focus
        // controller does not always report.
        self.connect_has_focus_notify(|view| view.focus_changed());
    }

    /// The grid lost the keyboard to a popover (its context menu). When
    /// the popover hides, GTK moves the focus out of it to whatever it
    /// finds first in the window (a text field elsewhere, or nothing), and
    /// only then emits `closed`: so in `closed` the grid takes the focus
    /// back, as a text view does after its context menu. The chosen item's
    /// action runs after that (the menu reports from an idle), so an item
    /// that moves the focus still does.
    fn return_after_popover(&self) {
        let Some(window) = self.root().and_then(|r| r.downcast::<gtk4::Window>().ok()) else {
            return;
        };
        let Some(popover) = gtk4::prelude::RootExt::focus(&window)
            .and_then(|f| f.ancestor(gtk4::Popover::static_type()))
            .and_then(|p| p.downcast::<gtk4::Popover>().ok())
        else {
            return;
        };
        let weak = self.downgrade();
        let handler: Rc<Cell<Option<glib::SignalHandlerId>>> = Rc::default();
        let slot = handler.clone();
        let id = popover.connect_closed(move |popover| {
            if let Some(id) = slot.take() {
                popover.disconnect(id);
            }
            if let Some(view) = weak.upgrade() {
                if view.is_mapped() && view.is_sensitive() && !view.has_focus() {
                    view.grab_focus();
                }
            }
        });
        handler.set(Some(id));
    }

    /// Whether the grid has the keyboard: GTK's focus, in an active
    /// window.
    pub(crate) fn has_keyboard(&self) -> bool {
        self.has_focus()
    }

    fn focus_changed(&self) {
        // The selection's paint and the cursor's look follow the focus.
        self.invalidate_all();
        self.update_blink();
    }

    // ---- pointer ----

    fn connect_pointer(&self) {
        let legacy = gtk4::EventControllerLegacy::new();
        let weak = self.downgrade();
        legacy.connect_event(move |_, event| {
            let Some(view) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            view.pointer(event)
        });
        self.add_controller(legacy);
    }

    /// The event's position in the viewport's coordinates: x from the
    /// left edge, y from the top of viewport row 0 (the line `top_line`),
    /// which the core turns into a cell.
    pub(super) fn viewport_point(&self, event: &gdk::Event) -> Option<(f64, f64)> {
        let (x, y) = super::pointer::PointerState::position(self.upcast_ref(), event)?;
        let row0 = self.row_y(0).unwrap_or(0.0);
        Some((x, y - row0))
    }

    fn pointer(&self, event: &gdk::Event) -> glib::Propagation {
        if !self.st().enabled {
            return glib::Propagation::Proceed;
        }
        let mods = modifiers_of(event.modifier_state());
        match event.event_type() {
            gdk::EventType::ButtonPress => {
                let Some(button) = event.downcast_ref::<gdk::ButtonEvent>().map(|e| e.button())
                else {
                    return glib::Propagation::Proceed;
                };
                // The secondary button is the context menu's.
                if protocol_button(button).is_none() {
                    return glib::Propagation::Proceed;
                }
                if self.st().pressed.is_some() {
                    return glib::Propagation::Stop;
                }
                let Some(at) = self.viewport_point(event) else {
                    return glib::Propagation::Proceed;
                };
                let shared = self.shared();
                let input = shared.map(|s| s.held.input_of(self.upcast_ref(), event));
                let Some(input) = input else {
                    return glib::Propagation::Proceed;
                };
                self.press(at, button, event.time(), mods, input);
                glib::Propagation::Stop
            }
            gdk::EventType::MotionNotify => {
                let Some(input) = self.mouse() else {
                    return glib::Propagation::Proceed;
                };
                let Some(at) = self.viewport_point(event) else {
                    return glib::Propagation::Proceed;
                };
                self.moved(&input, at, mods);
                glib::Propagation::Stop
            }
            gdk::EventType::ButtonRelease => {
                let Some(input) = self.mouse() else {
                    return glib::Propagation::Proceed;
                };
                // (Another button's changes nothing.)
                if input.is_of(event) {
                    let at = self.viewport_point(event).unwrap_or((0.0, 0.0));
                    self.release(&input, at, mods);
                }
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        }
    }

    /// What the mouse pressed it with, unless a finger did.
    fn mouse(&self) -> Option<Rc<Input>> {
        let input = self.st().press.clone();
        input.filter(|input| !input.is_a_finger())
    }

    /// What was pressed, if `input` did that.
    fn pressed_by(&self, input: &Rc<Input>) -> Option<(u32, u32)> {
        let st = self.st();
        let its = st.press.as_ref().is_some_and(|p| Rc::ptr_eq(p, input));
        st.pressed.filter(|_| its)
    }

    /// A press by `button`, or by a finger as the primary one (`touch.rs`),
    /// at `at` of the viewport. `false`: it is none, as there is another in
    /// the window or this one is over.
    pub(super) fn press(
        &self,
        (x, y): (f64, f64),
        button: u32,
        time: u32,
        mods: Modifiers,
        input: Rc<Input>,
    ) -> bool {
        let of = Of::Cells(self.clone());
        let free = |shared| super::pointer::take(&shared, &input, self.id(), self.upcast_ref(), of);
        if !self.shared().is_some_and(free) {
            return false;
        }
        let clicks = self.count_click(time, x, y, button);
        {
            let mut st = self.st();
            st.pressed = Some((button, clicks));
            st.press = Some(input.clone());
            st.reported = false;
        }
        // What loses the focus may tell the app something, and that may show
        // a dialog, which ends the press.
        self.grab_focus();
        if self.pressed_by(&input).is_none() {
            return false;
        }
        self.st().reported = true;
        let button = protocol_button(button);
        self.send_pointer(PointerPhase::Down, (x, y), button, mods, clicks);
        true
    }

    /// What `input` pressed moved to `at`.
    pub(super) fn moved(&self, input: &Rc<Input>, at: (f64, f64), mods: Modifiers) {
        if let Some((button, clicks)) = self.pressed_by(input) {
            let button = protocol_button(button);
            self.send_pointer(PointerPhase::Move, at, button, mods, clicks);
        }
    }

    /// What `input` pressed was let go, at `at`.
    pub(super) fn release(&self, input: &Rc<Input>, at: (f64, f64), mods: Modifiers) {
        if let Some((button, clicks)) = self.let_go(input) {
            let button = protocol_button(button);
            self.send_pointer(PointerPhase::Up, at, button, mods, clicks);
        }
    }

    /// The drag of `input` is over, and no release comes.
    pub(super) fn cancel_press(&self, input: &Rc<Input>) {
        let (reported, at) = {
            let st = self.st();
            (st.reported, st.pointer_at)
        };
        if let Some((button, _)) = self.let_go(input).filter(|_| reported) {
            let button = protocol_button(button);
            self.send_pointer(PointerPhase::Cancel, at, button, Modifiers::NONE, 1);
        }
    }

    /// `input` presses nothing here any more: what it had pressed.
    pub(super) fn let_go(&self, input: &Rc<Input>) -> Option<(u32, u32)> {
        let pressed = self.pressed_by(input)?;
        {
            let mut st = self.st();
            st.pressed = None;
            st.press = None;
        }
        if let Some(shared) = self.shared() {
            shared.held.give(input, self.id());
        }
        Some(pressed)
    }

    /// Whether it takes presses.
    pub(super) fn takes_presses(&self) -> bool {
        self.st().enabled
    }

    /// The click count of a press, from GTK's double-click time and
    /// distance, as `GtkGestureClick` counts.
    fn count_click(&self, time: u32, x: f64, y: f64, button: u32) -> u32 {
        let settings = gtk4::Settings::default();
        let interval = settings
            .as_ref()
            .map_or(400, |s| s.gtk_double_click_time().max(0) as u32);
        let distance = f64::from(
            settings
                .as_ref()
                .map_or(5, |s| s.gtk_double_click_distance()),
        );
        let mut st = self.st();
        let count = match st.last_press {
            Some((t, px, py, b, n))
                if b == button
                    && time.wrapping_sub(t) <= interval
                    && (x - px).abs() <= distance
                    && (y - py).abs() <= distance =>
            {
                n + 1
            }
            _ => 1,
        };
        st.last_press = Some((time, x, y, button, count));
        count
    }

    fn send_pointer(
        &self,
        phase: PointerPhase,
        (x, y): (f64, f64),
        button: Option<PointerButton>,
        modifiers: Modifiers,
        clicks: u32,
    ) {
        self.st().pointer_at = (x, y);
        let event = PointerEvent::new(self.id(), phase, x as f32, y as f32)
            .button(button)
            .modifiers(modifiers)
            .click_count(clicks.max(1));
        self.send(Event::Pointer(event));
    }

    // ---- text input (step 1) ----

    fn connect_input_method(&self) {
        let im = gtk4::IMMulticontext::new();
        im.set_client_widget(Some(self));
        im.set_use_preedit(true);
        let weak = self.downgrade();
        im.connect_commit(move |_, text| {
            if let Some(view) = weak.upgrade() {
                view.committed(text);
            }
        });
        let weak = self.downgrade();
        im.connect_preedit_changed(move |im| {
            if let Some(view) = weak.upgrade() {
                let (text, _, caret) = im.preedit_string();
                view.preedit_changed(text.to_string(), caret.max(0) as usize);
            }
        });
        // The text around the caret: a terminal offers none.
        im.connect_retrieve_surrounding(|_| false);
        im.connect_delete_surrounding(|_, _, _| false);
        self.imp().im.replace(Some(im));
    }

    /// Whether step 1, the input method, sees a press with `state`: every
    /// press of a grid that takes input (§6.4), Control combinations too,
    /// since the input method alone knows which the layout gives text for
    /// (`GtkIMContextSimple` takes Ctrl-Shift-U, a Control press with no
    /// text it leaves alone), except Alt combinations under
    /// `.option_key(Meta)`.
    fn input_method_takes(&self, state: gdk::ModifierType) -> bool {
        let st = self.st();
        if !st.input || !st.enabled {
            return false;
        }
        if st.marked.is_some() {
            return true;
        }
        !(st.option_as_meta && state.contains(gdk::ModifierType::ALT_MASK))
    }

    /// Run the controller's current event through the input method.
    /// Returns whether it consumed the press.
    fn filter(&self, controller: &gtk4::EventControllerKey) -> bool {
        let Some(event) = controller.current_event() else {
            return false;
        };
        let Some(im) = self.im() else { return false };
        {
            let mut st = self.st();
            st.in_key = true;
            st.key_not_text = false;
        }
        let consumed = im.filter_keypress(&event);
        let mut st = self.st();
        st.in_key = false;
        consumed && !std::mem::take(&mut st.key_not_text)
    }

    fn committed(&self, text: &str) {
        let (in_key, was_marked) = {
            let st = self.st();
            (st.in_key, st.marked.is_some() || st.ending)
        };
        // A key's own "text" that is no text (a control character) is a
        // key: the press goes on to the core.
        if in_key && !was_marked && text.chars().any(char::is_control) {
            self.st().key_not_text = true;
            return;
        }
        if !self.st().input {
            return;
        }
        if !text.is_empty() {
            self.send(Event::CellText {
                id: self.id(),
                text: text.to_string(),
            });
        }
    }

    /// The marked text changed. An empty one ends the composition; the end
    /// is reported from a high-priority idle, after the commit an input
    /// method may send right after (`GtkIMContextSimple` clears its marked
    /// text first, IBus commits first), so a commit is always one
    /// `CellText` and then one empty `CellComposition`.
    fn preedit_changed(&self, text: String, caret: usize) {
        let id = self.id();
        if !self.st().input {
            return;
        }
        if text.is_empty() {
            if self.st().marked.take().is_some() {
                self.st().ending = true;
                let weak = self.downgrade();
                glib::idle_add_local_full(glib::Priority::HIGH, move || {
                    if let Some(view) = weak.upgrade() {
                        view.end_composition();
                    }
                    glib::ControlFlow::Break
                });
            }
        } else {
            {
                let mut st = self.st();
                st.ending = false;
                st.marked = Some((text.clone(), caret));
            }
            self.send(Event::CellComposition {
                id,
                text,
                caret: caret as u32,
            });
        }
        self.update_cursor_location();
        self.invalidate_cursor();
        self.queue_draw();
    }

    fn end_composition(&self) {
        if !std::mem::take(&mut self.st().ending) {
            return;
        }
        if self.st().marked.is_some() {
            return;
        }
        self.send(Event::CellComposition {
            id: self.id(),
            text: String::new(),
            caret: 0,
        });
    }

    /// Reset the input method and drop marked text; with `report`, tell the
    /// core the composition ended.
    pub(crate) fn reset_input_method(&self, report: bool) {
        let had = {
            let mut st = self.st();
            st.marked.take().is_some() || std::mem::take(&mut st.ending)
        };
        if let Some(im) = self.im() {
            im.reset();
        }
        // A reset may have emptied the marked text again, queuing an end:
        // it is this one.
        self.st().ending = false;
        if had {
            if report {
                self.send(Event::CellComposition {
                    id: self.id(),
                    text: String::new(),
                    caret: 0,
                });
            }
            self.queue_draw();
        }
    }

    /// Where the candidate window goes: below the cell the caret is in
    /// (§6.4), in the view's coordinates, held inside the grid.
    fn update_cursor_location(&self) {
        let Some(im) = self.im() else { return };
        let rect = {
            let st = self.st();
            let Some(m) = st.metrics else { return };
            let v = &st.grid.viewport;
            let (row, column) = v.cursor.map_or((0, 0), |c| (c.row, c.column));
            let before: u16 = st.marked.as_ref().map_or(0, |(text, caret)| {
                text.chars().take(*caret).map(char_cells).sum::<u16>()
            });
            let columns = v.size.0.max(1);
            let column = (column + before).min(columns - 1);
            (row, column, m)
        };
        let (row, column, m) = rect;
        let y = self.row_y(row).unwrap_or(0.0);
        im.set_cursor_location(&gdk::Rectangle::new(
            (f32::from(column) * m.width) as i32,
            y as i32,
            m.width.ceil() as i32,
            m.height.ceil() as i32,
        ));
    }

    // ---- blinking ----

    /// Start or stop the blink timer as the cursor asks for it.
    pub(crate) fn update_blink(&self) {
        let wants = self.st().grid.viewport.cursor.is_some_and(|c| c.blink) && self.has_keyboard();
        let running = self.st().blink_timer.is_some();
        if wants == running {
            return;
        }
        if !wants {
            if let Some(timer) = self.st().blink_timer.take() {
                timer.remove();
            }
            self.st().blink_on = true;
            self.invalidate_cursor();
            return;
        }
        let weak = self.downgrade();
        let timer = glib::timeout_add_local(blink_period(), move || {
            let Some(view) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            view.blink();
            glib::ControlFlow::Continue
        });
        self.st().blink_timer = Some(timer);
    }

    fn blink(&self) {
        let still = self.st().grid.viewport.cursor.is_some_and(|c| c.blink) && self.has_keyboard();
        let held = self.shared().is_some_and(|s| s.timers_held.get());
        if !still || held {
            self.st().blink_on = true;
            self.invalidate_cursor();
            if !still {
                if let Some(timer) = self.st().blink_timer.take() {
                    timer.remove();
                }
            }
            return;
        }
        {
            let mut st = self.st();
            st.blink_on = !st.blink_on;
        }
        self.invalidate_cursor();
    }

    // ---- drawing ----

    fn draw(&self, snapshot: &gtk4::Snapshot) {
        let started = Instant::now();
        let width = f64::from(self.width());
        let height = f64::from(self.height());
        let focused = self.has_keyboard();
        let held = self.shared().is_some_and(|s| s.timers_held.get());
        // A focus change GTK did not report to the view's focus controller
        // (a popover closing) still redraws every row.
        {
            let mut st = self.st();
            if st.rows_focused != focused {
                st.rows_focused = focused;
                st.rows.iter_mut().for_each(|r| *r = None);
            }
        }
        let (m, rows, default_bg) = {
            let st = self.st();
            let Some(m) = st.metrics else { return };
            let bg = st
                .grid
                .viewport
                .paints
                .get(&PAINT_DEFAULT)
                .and_then(|p| p.background)
                .map(|c| rgba(super::props::resolve_color(c)));
            (m, st.grid.viewport.size.1, bg)
        };
        let full = graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
        if let Some(bg) = default_bg {
            snapshot.append_color(&bg, &full);
        }
        let h = f64::from(m.height);
        let mut presented_rows = Vec::new();
        let context = self.pango_context();
        let scale = self.scale_factor().max(1) as f32;
        let scale = self
            .native()
            .and_then(|n| n.surface())
            .map_or(scale, |s| s.scale() as f32);
        for row in 0..rows {
            let Some(y) = self.row_y(row) else { break };
            if y + h <= 0.0 || y >= height {
                continue;
            }
            let node = {
                let cached = self.st().rows.get(usize::from(row)).cloned().flatten();
                match cached {
                    Some(node) => Some(node),
                    None => {
                        let node = self.draw_row(row, focused, held, &context, scale);
                        if let Some(slot) = self.st().rows.get_mut(usize::from(row)) {
                            *slot = node.clone();
                        }
                        node
                    }
                }
            };
            if let Some(node) = node {
                snapshot.save();
                snapshot.translate(&graphene::Point::new(0.0, y as f32));
                snapshot.append_node(&node);
                snapshot.restore();
            }
            let st = self.st();
            let v = &st.grid.viewport;
            // A grid's row stands for a line: its index is the line
            // number (saturating), its title the line's text. A row past
            // the history's end (the viewport's extra row before its line
            // is written) stands for nothing and is not presented.
            let line = v.top_line + u64::from(row);
            if line < v.history.end_line {
                let index = u32::try_from(line).unwrap_or(u32::MAX);
                presented_rows.push(PresentedRow::new(index, None, y, h as f32, v.row_text(row)));
            }
        }
        self.draw_marked(snapshot, &m);
        let mut st = self.st();
        let mut frame = PresentedFrame::default();
        frame.revision = st.grid.viewport.revision;
        frame.rows = presented_rows;
        if st.presented.len() == PRESENTED_KEPT {
            st.presented.remove(0);
        }
        st.presented.push(frame);
        let now = Instant::now();
        if let Some(work) = st.pending_work.take() {
            if st.frame_times.len() == FRAME_TIMES_KEPT {
                st.frame_times.remove(0);
            }
            let epoch = EPOCH.with(|e| *e);
            st.frame_times.push(FrameTime::new(
                work + (now - started),
                now.duration_since(epoch),
            ));
        }
    }

    /// Marked text, at the cursor, underlined, over the cells.
    fn draw_marked(&self, snapshot: &gtk4::Snapshot, m: &CellMetrics) {
        let (text, cursor, fg, bg, desc) = {
            let st = self.st();
            let (Some((text, _)), Some(cursor)) = (&st.marked, st.grid.viewport.cursor) else {
                return;
            };
            let paint = st.grid.viewport.paints.get(&PAINT_DEFAULT).copied();
            let fg = paint.map(|p| rgba(super::props::resolve_color(p.foreground)));
            let bg = paint
                .and_then(|p| p.background)
                .map(|c| rgba(super::props::resolve_color(c)));
            let desc = st.fonts.as_ref().map(|f| f.descriptions[0].clone());
            (text.clone(), cursor, fg, bg, desc)
        };
        let Some(y) = self.row_y(cursor.row) else {
            return;
        };
        let cells: u16 = text.chars().map(char_cells).sum();
        let rect = graphene::Rect::new(
            f32::from(cursor.column) * m.width,
            y as f32,
            m.width * f32::from(cells.max(1)),
            m.height,
        );
        if let Some(bg) = bg {
            snapshot.append_color(&bg, &rect);
        }
        let layout = pango::Layout::new(&self.pango_context());
        layout.set_text(&text);
        if let Some(desc) = desc {
            layout.set_font_description(Some(&desc));
        }
        let attrs = pango::AttrList::new();
        attrs.insert(pango::AttrInt::new_underline(pango::Underline::Single));
        layout.set_attributes(Some(&attrs));
        let baseline = f64::from(layout.baseline()) / f64::from(pango::SCALE);
        snapshot.push_clip(&rect);
        snapshot.save();
        snapshot.translate(&graphene::Point::new(
            rect.x(),
            (y + f64::from(m.baseline) - baseline) as f32,
        ));
        snapshot.append_layout(&layout, &fg.unwrap_or(gdk::RGBA::BLACK));
        snapshot.restore();
        snapshot.pop();
    }

    /// One row's render node, drawn at y 0.
    fn draw_row(
        &self,
        row: u16,
        focused: bool,
        held: bool,
        context: &pango::Context,
        scale: f32,
    ) -> Option<gsk::RenderNode> {
        let snapshot = gtk4::Snapshot::new();
        let mut st = self.st();
        let st = &mut *st;
        let m = st.metrics?;
        let fonts = st.fonts.as_mut()?;
        let v = &st.grid.viewport;
        let (w, h) = (m.width, m.height);
        if v.size.0 == 0 || w <= 0.0 || h <= 0.0 {
            return None;
        }
        let colors: BTreeMap<u32, (gdk::RGBA, Option<gdk::RGBA>)> = v
            .paints
            .iter()
            .map(|(id, p)| {
                (
                    *id,
                    (
                        rgba(super::props::resolve_color(p.foreground)),
                        p.background.map(|c| rgba(super::props::resolve_color(c))),
                    ),
                )
            })
            .collect();
        let selection = if focused {
            PAINT_SELECTION
        } else {
            PAINT_SELECTION_UNFOCUSED
        };
        let cells = v.row(row);
        let width = w * f32::from(v.size.0);
        // The row's background in paint 0, so a row never shows through.
        if let Some(bg) = colors.get(&PAINT_DEFAULT).and_then(|(_, bg)| *bg) {
            snapshot.append_color(&bg, &graphene::Rect::new(0.0, 0.0, width, h));
        }
        let selected: Vec<(u16, u16)> = v
            .selection
            .iter()
            .filter(|s| s.row == row)
            .map(|s| (s.first, s.first + s.count))
            .collect();
        let is_selected = |col: u16| selected.iter().any(|(a, b)| col >= *a && col < *b);
        // The paint each cell is drawn in: the selection's replaces the
        // cell's colours; its own keeps the style.
        let look = |col: u16, paint: u32| -> (u32, u32) {
            if is_selected(col) {
                (selection, paint)
            } else {
                (paint, paint)
            }
        };
        // Backgrounds: one fill for each run of cells with the same
        // background other than the default.
        let mut col = 0usize;
        while col < cells.len() {
            let (paint, _) = look(col as u16, cells[col].paint());
            let mut end = col + 1;
            while end < cells.len() && look(end as u16, cells[end].paint()).0 == paint {
                end += 1;
            }
            if paint != PAINT_DEFAULT {
                if let Some(bg) = colors.get(&paint).and_then(|(_, bg)| *bg) {
                    snapshot.append_color(
                        &bg,
                        &graphene::Rect::new(col as f32 * w, 0.0, (end - col) as f32 * w, h),
                    );
                }
            }
            col = end;
        }
        // Text: runs of plain glyphs of one font and colour go into one
        // text node, each glyph on its cell; anything else (box drawing,
        // clusters, a glyph wider than its cells) is drawn on its own.
        let mut batch = GlyphBatch::default();
        for (col, cell) in cells.iter().enumerate() {
            let col = col as u16;
            let (text, span) = match cell {
                GridCell::Text { text, .. } => (text.as_str(), 1u16),
                GridCell::Wide { text, .. } => (text.as_str(), 2u16),
                _ => continue,
            };
            let (colour_paint, style_paint) = look(col, cell.paint());
            let Some(paint) = v.paints.get(&style_paint) else {
                continue;
            };
            let fg = colors
                .get(&colour_paint)
                .map_or(gdk::RGBA::BLACK, |(fg, _)| *fg);
            let face = Fonts::index(paint);
            let cell_rect = graphene::Rect::new(f32::from(col) * w, 0.0, w * f32::from(span), h);
            let plain = single_char(text)
                .filter(|c| !is_box(*c))
                .and_then(|c| fonts.glyph(context, face, c))
                .filter(|g| {
                    g.glyph & GLYPH_UNKNOWN == 0
                        && f64::from(g.width) / f64::from(pango::SCALE)
                            <= f64::from(cell_rect.width()) + 0.01
                });
            if let Some(glyph) = plain {
                batch.push(&snapshot, glyph, fg, cell_rect, m.baseline);
            } else {
                batch.flush(&snapshot);
                draw_text(
                    &snapshot, context, fonts, face, fg, text, cell_rect, &m, scale,
                );
            }
            if paint.underline != Underline::None || paint.strikethrough {
                batch.flush(&snapshot);
                draw_lines(&snapshot, fg, paint, cell_rect, &m, scale);
            }
        }
        batch.flush(&snapshot);
        // The cursor, over the selection.
        if let Some(c) = v.cursor.filter(|c| c.row == row) {
            let span = if c.wide { 2.0 } else { 1.0 };
            let r = graphene::Rect::new(f32::from(c.column) * w, 0.0, w * span, h);
            let (cfg, cbg) = colors
                .get(&PAINT_CURSOR)
                .map(|(fg, bg)| (*fg, bg.unwrap_or(*fg)))
                .unwrap_or((gdk::RGBA::WHITE, gdk::RGBA::BLACK));
            let px = 1.0 / scale.max(1.0);
            let blink_on = st.blink_on || held;
            if !focused {
                // An outline while unfocused.
                outline(&snapshot, cbg, r, px);
            } else if blink_on && st.marked.is_none() {
                match c.shape {
                    CursorShape::Block => {
                        snapshot.append_color(&cbg, &r);
                        if let GridCell::Text { text, paint } | GridCell::Wide { text, paint } =
                            &cells[usize::from(c.column).min(cells.len().saturating_sub(1))]
                        {
                            let face = v.paints.get(paint).map_or(0, Fonts::index);
                            draw_text(&snapshot, context, fonts, face, cfg, text, r, &m, scale);
                        }
                    }
                    CursorShape::Bar => {
                        let bar = (2.0 * px).max(1.0_f32.min(w / 4.0));
                        snapshot.append_color(&cbg, &graphene::Rect::new(r.x(), 0.0, bar, h));
                    }
                    _ => {
                        let line = (2.0 * px).max(1.0_f32.min(h / 8.0));
                        snapshot.append_color(
                            &cbg,
                            &graphene::Rect::new(r.x(), h - line, r.width(), line),
                        );
                    }
                }
            }
        }
        snapshot.to_node()
    }

    // ---- accessibility text ----

    /// The published text, read from the core without the screen's lock
    /// (§6.8), and cached until it changes.
    fn a11y(&self) -> Option<Rc<A11yText>> {
        let shared = self.shared()?;
        let text = shared.core.cell_text(self.id())?;
        let mut st = self.st();
        let fresh = st
            .a11y
            .as_ref()
            .is_none_or(|cached| !Arc::ptr_eq(&cached.text, &text));
        if fresh {
            st.a11y = Some(Rc::new(A11yText::new(text)));
        }
        st.a11y.clone()
    }

    /// Tell assistive technology the caret or the selection moved. New
    /// output is spoken through the core's announcements (§6.8), not as
    /// inserted text, which a screen reader would read a second time.
    fn accessible_changed(&self, before: &Before) {
        let st = self.st();
        let v = &st.grid.viewport;
        let caret = v.cursor.map(|c| (c.row, c.column));
        let selection: Vec<u16> = v.selection.iter().map(|s| s.row).collect();
        let caret_moved = caret != before.caret;
        let selection_changed = selection != before.selection || v.selection.len() != before.spans;
        drop(st);
        if caret_moved {
            self.update_caret_position();
        }
        if selection_changed {
            self.update_selection_bound();
        }
    }

    // ---- readbacks for the test driver ----

    pub(crate) fn snapshot_cells(&self) -> CellsSnapshot {
        let st = self.st();
        let v = &st.grid.viewport;
        let mut snapshot = CellsSnapshot::default();
        snapshot.revision = v.revision;
        snapshot.size = v.size;
        snapshot.top_line = v.top_line;
        snapshot.rows = v.rows_text();
        snapshot.paints = v.rows_paints();
        snapshot.paint_table = v.paints_in_use();
        snapshot.cursor = v.cursor;
        snapshot.selection = v.selection.clone();
        snapshot
    }

    /// The visible text, as the driver's `cell_text` reads it: without the
    /// blank lines at the end.
    pub(crate) fn visible_text(&self) -> Option<String> {
        let text = self.a11y()?.text.visible_text();
        Some(text.trim_end_matches('\n').to_string())
    }

    pub(crate) fn take_presented(&self) -> Vec<PresentedFrame> {
        std::mem::take(&mut self.st().presented)
    }

    pub(crate) fn take_frame_times(&self) -> Vec<FrameTime> {
        std::mem::take(&mut self.st().frame_times)
    }

    pub(crate) fn marked_text(&self) -> Option<String> {
        self.st().marked.as_ref().map(|(t, _)| t.clone())
    }

    pub(crate) fn input(&self) -> bool {
        self.st().input
    }

    pub(crate) fn metrics(&self) -> Option<CellMetrics> {
        self.st().metrics
    }
}

/// The viewport's state before a patch, for invalidation and the
/// accessibility notifications.
struct Before {
    size: (u16, u16),
    cursor: Option<u16>,
    caret: Option<(u16, u16)>,
    selection: Vec<u16>,
    spans: usize,
}

impl Before {
    fn of(v: &aluminium_core::cells::patch::CellViewport) -> Self {
        Self {
            size: v.size,
            cursor: v.cursor.map(|c| c.row),
            caret: v.cursor.map(|c| (c.row, c.column)),
            selection: v.selection.iter().map(|s| s.row).collect(),
            spans: v.selection.len(),
        }
    }
}

/// What a grid asks the outer dispatcher for.
enum Request {
    Event(Event),
    /// Read the clipboard and answer with `CellPaste`.
    Paste,
}

// ---------------------------------------------------------------------------
// Drawing helpers

fn rgba(c: Rgba) -> gdk::RGBA {
    super::props::gdk_rgba(c)
}

fn is_box(c: char) -> bool {
    (0x2500..=0x259F).contains(&(c as u32))
}

/// The one character of `text`, if it has one.
fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let c = chars.next()?;
    chars.next().is_none().then_some(c)
}

/// How many cells a character of marked text takes: two for the wide
/// ranges of East Asian scripts, one otherwise. Only for placing marked
/// text and the candidate window; the grid's own cells come from the core.
fn char_cells(c: char) -> u16 {
    let code = c as u32;
    let wide = matches!(code,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6 | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD);
    if wide {
        2
    } else {
        1
    }
}

/// Plain glyphs of one font and colour in a row, in one text node. Each
/// glyph is as wide as its cells and centred in them; a gap between two
/// cells of the batch widens the glyph before it, so positions stay on the grid.
#[derive(Default)]
struct GlyphBatch {
    font: Option<pango::Font>,
    color: Option<gdk::RGBA>,
    /// Where the batch starts (x) and where its next cell starts.
    start: f32,
    next: f32,
    baseline: f32,
    glyphs: Vec<(u32, i32, i32)>,
}

impl GlyphBatch {
    fn push(
        &mut self,
        snapshot: &gtk4::Snapshot,
        glyph: Glyph,
        color: gdk::RGBA,
        cell: graphene::Rect,
        baseline: f32,
    ) {
        let same = self.font.as_ref() == Some(&glyph.font)
            && self.color == Some(color)
            && cell.x() >= self.next - 0.01;
        if !same {
            self.flush(snapshot);
            self.font = Some(glyph.font.clone());
            self.color = Some(color);
            self.start = cell.x();
            self.next = cell.x();
            self.baseline = baseline;
        }
        let scale = pango::SCALE as f32;
        if cell.x() > self.next + 0.01 {
            // The cells between: nothing drawn, their width kept by the
            // glyph before them (GSK drops empty glyphs from a text node,
            // and their advance with them).
            let gap = ((cell.x() - self.next) * scale).round() as i32;
            match self.glyphs.last_mut() {
                Some(last) => last.1 += gap,
                None => self.start = cell.x(),
            }
        }
        let cell_width = (cell.width() * scale).round() as i32;
        let offset = ((cell_width - glyph.width) / 2).max(0);
        self.glyphs.push((glyph.glyph, cell_width, offset));
        self.next = cell.x() + cell.width();
    }

    fn flush(&mut self, snapshot: &gtk4::Snapshot) {
        let (Some(font), Some(color)) = (self.font.take(), self.color.take()) else {
            self.glyphs.clear();
            return;
        };
        if self.glyphs.is_empty() {
            return;
        }
        let mut string = pango::GlyphString::new();
        string.set_size(self.glyphs.len() as i32);
        for (info, (glyph, width, offset)) in string.glyph_info_mut().iter_mut().zip(&self.glyphs) {
            info.set_glyph(*glyph);
            let geometry = info.geometry_mut();
            geometry.set_width(*width);
            geometry.set_x_offset(*offset);
            geometry.set_y_offset(0);
        }
        if let Some(node) = gsk::TextNode::new(
            &font,
            &string,
            &color,
            &graphene::Point::new(self.start, self.baseline),
        ) {
            snapshot.append_node(&node);
        }
        self.glyphs.clear();
    }
}

/// Draw one cell's `text` in `cell` (one or two cells wide): a box glyph
/// as geometry, anything else as shaped text (with Pango's fallback),
/// centred in its cells, scaled down to fit them and clipped to them.
#[allow(clippy::too_many_arguments)]
fn draw_text(
    snapshot: &gtk4::Snapshot,
    context: &pango::Context,
    fonts: &Fonts,
    face: usize,
    color: gdk::RGBA,
    text: &str,
    cell: graphene::Rect,
    m: &CellMetrics,
    scale: f32,
) {
    if let Some(c) = single_char(text).filter(|c| is_box(*c)) {
        draw_box(snapshot, color, c, cell, m, scale);
        return;
    }
    let Some(items) = shape(context, &fonts.descriptions[face], text) else {
        return;
    };
    let units = pango::SCALE as f32;
    let advance: f32 = items
        .iter()
        .map(|(_, g)| g.width() as f32 / units)
        .sum::<f32>();
    let width = cell.width();
    let factor = if advance > width && advance > 0.0 {
        width / advance
    } else {
        1.0
    };
    let x = cell.x() + ((width - advance * factor) / 2.0).max(0.0);
    // Its own clip and transform: nothing here reaches the next glyphs.
    snapshot.push_clip(&cell);
    snapshot.save();
    snapshot.translate(&graphene::Point::new(x, cell.y() + m.baseline));
    snapshot.scale(factor, factor);
    let mut pen = 0.0f32;
    for (font, glyphs) in &items {
        if let Some(node) =
            gsk::TextNode::new(font, glyphs, &color, &graphene::Point::new(pen, 0.0))
        {
            snapshot.append_node(&node);
        }
        pen += glyphs.width() as f32 / units;
    }
    snapshot.restore();
    snapshot.pop();
}

/// A one device pixel outline inside `r`.
fn outline(snapshot: &gtk4::Snapshot, color: gdk::RGBA, r: graphene::Rect, px: f32) {
    let (x, y, w, h) = (r.x(), r.y(), r.width(), r.height());
    for rect in [
        graphene::Rect::new(x, y, w, px),
        graphene::Rect::new(x, y + h - px, w, px),
        graphene::Rect::new(x, y, px, h),
        graphene::Rect::new(x + w - px, y, px, h),
    ] {
        snapshot.append_color(&color, &rect);
    }
}

/// Underline and strikethrough across `cell`.
fn draw_lines(
    snapshot: &gtk4::Snapshot,
    color: gdk::RGBA,
    paint: &CellPaint,
    cell: graphene::Rect,
    m: &CellMetrics,
    scale: f32,
) {
    let px = 1.0 / scale.max(1.0);
    let thick = (m.font_size / 14.0).max(px);
    let thick = (thick / px).round().max(1.0) * px;
    let baseline = cell.y() + m.baseline;
    let under = ((baseline + 2.0 * px) / px).round() * px;
    match paint.underline {
        Underline::None => {}
        Underline::Double => {
            snapshot.append_color(
                &color,
                &graphene::Rect::new(cell.x(), under, cell.width(), thick),
            );
            snapshot.append_color(
                &color,
                &graphene::Rect::new(cell.x(), under + 2.0 * thick, cell.width(), thick),
            );
        }
        Underline::Curly => {
            let cr = snapshot.append_cairo(&cell);
            cr.set_source_rgba(
                f64::from(color.red()),
                f64::from(color.green()),
                f64::from(color.blue()),
                f64::from(color.alpha()),
            );
            cr.set_line_width(f64::from(thick));
            let amp = f64::from(thick) * 1.5;
            let step = (f64::from(cell.width()) / 4.0).max(1.0);
            let mut x = f64::from(cell.x());
            let under = f64::from(under);
            cr.move_to(x, under + amp);
            let mut up = true;
            while x < f64::from(cell.x() + cell.width()) {
                x += step;
                cr.line_to(x, if up { under } else { under + 2.0 * amp });
                up = !up;
            }
            let _ = cr.stroke();
        }
        _ => snapshot.append_color(
            &color,
            &graphene::Rect::new(cell.x(), under, cell.width(), thick),
        ),
    }
    if paint.strikethrough {
        let middle = ((cell.y() + m.baseline - m.font_size * 0.3) / px).round() * px;
        snapshot.append_color(
            &color,
            &graphene::Rect::new(cell.x(), middle, cell.width(), thick),
        );
    }
}

/// A box drawing or block character, from the core's geometry.
fn draw_box(
    snapshot: &gtk4::Snapshot,
    color: gdk::RGBA,
    c: char,
    cell: graphene::Rect,
    m: &CellMetrics,
    scale: f32,
) {
    let parts = box_glyph(c, BoxCell::new(m.width, m.height, scale));
    let (ox, oy) = (cell.x(), cell.y());
    let clip = graphene::Rect::new(ox, oy, m.width, m.height);
    snapshot.push_clip(&clip);
    for part in parts {
        match part {
            BoxPart::Rect {
                x,
                y,
                width,
                height,
                alpha,
            } => {
                let mut c = color;
                c.set_alpha(color.alpha() * alpha);
                snapshot.append_color(&c, &graphene::Rect::new(ox + x, oy + y, width, height));
            }
            BoxPart::Arc {
                cx,
                cy,
                radius,
                quarter,
                width,
            } => {
                let cr = snapshot.append_cairo(&clip);
                set_source(&cr, color);
                cr.set_line_width(f64::from(width));
                cr.set_line_cap(gtk4::cairo::LineCap::Butt);
                // Angles in the y-down space.
                use std::f64::consts::{FRAC_PI_2, PI};
                let (start, end) = match quarter {
                    Quarter::TopLeft => (PI, PI + FRAC_PI_2),
                    Quarter::TopRight => (PI + FRAC_PI_2, 2.0 * PI),
                    Quarter::BottomRight => (0.0, FRAC_PI_2),
                    Quarter::BottomLeft => (FRAC_PI_2, PI),
                };
                cr.arc(
                    f64::from(ox + cx),
                    f64::from(oy + cy),
                    f64::from(radius),
                    start,
                    end,
                );
                let _ = cr.stroke();
            }
            BoxPart::Diagonal {
                x0,
                y0,
                x1,
                y1,
                width,
            } => {
                let cr = snapshot.append_cairo(&clip);
                set_source(&cr, color);
                cr.set_line_width(f64::from(width));
                cr.set_line_cap(gtk4::cairo::LineCap::Butt);
                cr.move_to(f64::from(ox + x0), f64::from(oy + y0));
                cr.line_to(f64::from(ox + x1), f64::from(oy + y1));
                let _ = cr.stroke();
            }
        }
    }
    snapshot.pop();
}

fn set_source(cr: &gtk4::cairo::Context, color: gdk::RGBA) {
    cr.set_source_rgba(
        f64::from(color.red()),
        f64::from(color.green()),
        f64::from(color.blue()),
        f64::from(color.alpha()),
    );
}

/// The platform's cursor blink phase: half of `gtk-cursor-blink-time`.
fn blink_period() -> Duration {
    let ms = gtk4::Settings::default().map_or(1200, |s| s.gtk_cursor_blink_time());
    Duration::from_millis((ms.max(200) / 2) as u64)
}

fn protocol_button(button: u32) -> Option<PointerButton> {
    match button {
        gdk::BUTTON_PRIMARY => Some(PointerButton::Primary),
        gdk::BUTTON_MIDDLE => Some(PointerButton::Middle),
        _ => None,
    }
}

fn modifiers_of(state: gdk::ModifierType) -> Modifiers {
    let mut out = Modifiers::NONE;
    if state.contains(gdk::ModifierType::SHIFT_MASK) {
        out |= Modifiers::SHIFT;
    }
    if state.contains(gdk::ModifierType::CONTROL_MASK) {
        out |= Modifiers::CONTROL;
    }
    if state.contains(gdk::ModifierType::ALT_MASK) {
        out |= Modifiers::ALT;
    }
    if state.intersects(gdk::ModifierType::SUPER_MASK | gdk::ModifierType::META_MASK) {
        out |= Modifiers::META;
    }
    out
}

// ---------------------------------------------------------------------------
// The accessibility text (§6.8)

/// The published text with its offsets in characters, as
/// `GtkAccessibleText` counts them. The text is every line the core keeps,
/// history included, each followed by `\n` unless the program wrapped it
/// onto the next (a soft wrap joins, as Copy does). Contents, the count,
/// the caret, the selection and line lookup all count in this one text. A
/// line, to an assistive client, is a row.
pub(crate) struct A11yText {
    text: Arc<CellText>,
    /// The line number of each line, and where it starts, in characters.
    starts: Vec<(u64, usize)>,
    /// Whether a `\n` follows each line: not after a wrapped one, nor
    /// after the last.
    breaks: Vec<bool>,
    len: usize,
    /// The whole text, made at the first request for it. GTK counts the
    /// characters (AT-SPI `CharacterCount`) by asking for the whole text,
    /// so with a full history every count would otherwise copy megabytes.
    whole: std::cell::OnceCell<glib::Bytes>,
}

impl A11yText {
    fn new(text: Arc<CellText>) -> Self {
        let mut starts = Vec::new();
        let mut breaks = Vec::new();
        let mut at = 0;
        {
            let mut lines = text.lines().peekable();
            while let Some((n, line)) = lines.next() {
                starts.push((n, at));
                at += char_len(&line.text);
                let newline = !line.wrapped && lines.peek().is_some();
                at += usize::from(newline);
                breaks.push(newline);
            }
        }
        Self {
            text,
            starts,
            breaks,
            len: at,
            whole: std::cell::OnceCell::new(),
        }
    }

    /// The text from offset `start` up to `end` (clamped), as GTK takes
    /// it; the whole text is made once.
    pub(crate) fn bytes(&self, start: usize, end: usize) -> glib::Bytes {
        if start == 0 && end >= self.len {
            return self
                .whole
                .get_or_init(|| glib::Bytes::from_owned(self.string(0, self.len).into_bytes()))
                .clone();
        }
        glib::Bytes::from_owned(self.string(start, end).into_bytes())
    }

    /// The number of characters.
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// The index of the line holding offset `offset`.
    fn line_for(&self, offset: usize) -> usize {
        match self
            .starts
            .binary_search_by(|(_, start)| start.cmp(&offset))
        {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    }

    fn line_text(&self, index: usize) -> &str {
        self.starts
            .get(index)
            .and_then(|(n, _)| self.text.line(*n))
            .unwrap_or("")
    }

    /// The text from offset `start` up to `end` (clamped).
    pub(crate) fn string(&self, start: usize, end: usize) -> String {
        let end = end.min(self.len);
        let start = start.min(end);
        let mut out = String::new();
        if start == end {
            return out;
        }
        out.reserve(end - start);
        let first = self.line_for(start);
        for i in first..self.starts.len() {
            let line_start = self.starts[i].1;
            if line_start >= end {
                break;
            }
            let text = self.line_text(i);
            // The line's length in characters, from where the next starts.
            let next = self.starts.get(i + 1).map_or(self.len, |(_, at)| *at);
            let len = next - line_start - usize::from(self.breaks[i]);
            let from = start.saturating_sub(line_start).min(len);
            let to = (end - line_start).min(len);
            if from == 0 && to == len {
                out.push_str(text);
            } else if from < to {
                out.push_str(char_slice(text, from, to));
            }
            // Its `\n`, if it has one and it is in range.
            if self.breaks[i] {
                let at = line_start + len;
                if at >= start && at < end {
                    out.push('\n');
                }
            }
        }
        out
    }

    /// The offset of `point`.
    pub(crate) fn offset_of(&self, point: TextPoint) -> usize {
        let index = match self.starts.binary_search_by(|(n, _)| n.cmp(&point.line)) {
            Ok(i) => i,
            Err(0) => return 0,
            Err(_) => return self.len,
        };
        let start = self.starts[index].1;
        start + (point.character as usize).min(char_len(self.line_text(index)))
    }

    /// The point at offset `offset`.
    pub(crate) fn point_at(&self, offset: usize) -> TextPoint {
        let index = self.line_for(offset.min(self.len));
        let Some(&(n, start)) = self.starts.get(index) else {
            return TextPoint::new(self.text.first_line(), 0);
        };
        let len = char_len(self.line_text(index));
        TextPoint::new(n, offset.saturating_sub(start).min(len) as u32)
    }

    fn caret_offset(&self) -> usize {
        self.text.caret.map_or(0, |c| self.offset_of(c))
    }

    /// The selection's start and length.
    fn selected_range(&self) -> Option<(usize, usize)> {
        let (start, end) = self.text.selection?;
        let (a, b) = (self.offset_of(start), self.offset_of(end));
        Some((a.min(b), a.abs_diff(b)))
    }

    /// The unit of `granularity` around `offset`: its character, word,
    /// line (a row, with its `\n`), or sentence and paragraph (a line the
    /// program wrapped is one, with the rows it continues on).
    fn unit_at(
        &self,
        offset: usize,
        granularity: gtk4::AccessibleTextGranularity,
    ) -> (usize, usize) {
        use gtk4::AccessibleTextGranularity as G;
        let offset = offset.min(self.len);
        match granularity {
            G::Character => (offset, (offset + 1).min(self.len)),
            G::Line => {
                let i = self.line_for(offset);
                self.line_range(i, i)
            }
            G::Sentence | G::Paragraph => {
                let i = self.line_for(offset);
                let mut first = i;
                while first > 0 && !self.breaks[first - 1] {
                    first -= 1;
                }
                let mut last = i;
                while last + 1 < self.starts.len() && !self.breaks[last] {
                    last += 1;
                }
                self.line_range(first, last)
            }
            _ => {
                // A word: the run of non-blank characters around the
                // offset, within its row.
                let i = self.line_for(offset);
                let Some(&(_, start)) = self.starts.get(i) else {
                    return (offset, offset);
                };
                let chars: Vec<char> = self.line_text(i).chars().collect();
                let at = (offset - start).min(chars.len());
                let blank = |c: char| c.is_whitespace();
                let mut a = at;
                while a > 0 && !blank(chars[a - 1]) {
                    a -= 1;
                }
                let mut b = at;
                while b < chars.len() && !blank(chars[b]) {
                    b += 1;
                }
                (start + a, start + b)
            }
        }
    }

    /// From the start of line `first` to past the end of line `last`, its
    /// `\n` included.
    fn line_range(&self, first: usize, last: usize) -> (usize, usize) {
        let Some(&(_, start)) = self.starts.get(first) else {
            return (self.len, self.len);
        };
        let end = self.starts.get(last).map_or(self.len, |&(_, s)| {
            s + char_len(self.line_text(last)) + usize::from(self.breaks[last])
        });
        (start, end.min(self.len))
    }

    /// The text of line `line` (by line number) as it is in the whole
    /// text, for tests.
    pub(crate) fn line_index_of(&self, offset: usize) -> u64 {
        self.starts
            .get(self.line_for(offset))
            .map_or(0, |&(n, _)| n)
    }
}

/// The characters in `text`, counting ASCII bytes without decoding.
fn char_len(text: &str) -> usize {
    if text.is_ascii() {
        text.len()
    } else {
        text.chars().count()
    }
}

/// Characters `from` up to `to` of `text`.
fn char_slice(text: &str, from: usize, to: usize) -> &str {
    if text.is_ascii() {
        return &text[from..to];
    }
    let mut indices = text.char_indices().map(|(i, _)| i).chain([text.len()]);
    let start = indices.nth(from).unwrap_or(text.len());
    let end = if to > from {
        indices.nth(to - from - 1).unwrap_or(text.len())
    } else {
        start
    };
    &text[start..end]
}

// ---------------------------------------------------------------------------
// The backend's side

/// The grid view of widget `id`, if it is a cell grid.
pub(super) fn view(shared: &Shared, id: WidgetId) -> Option<CellView> {
    match shared.state.borrow().widgets.get(&id).map(|e| &e.native) {
        Some(Native::CellGrid(grid)) => Some(grid.view.clone()),
        _ => None,
    }
}

/// `UpdateCells` and `PasteCells`; false for any other mutation.
pub(super) fn apply_mutation(shared: &Rc<Shared>, mutation: &Mutation) -> bool {
    match mutation {
        Mutation::UpdateCells { id, patch } => {
            match view(shared, *id) {
                Some(view) => {
                    view.receive(patch);
                    if view.st().snapshot_owed.is_some() {
                        ask_after_batch(shared, &view);
                    }
                }
                None => {
                    debug_assert!(false, "UpdateCells for {id}, which is not a cell grid");
                }
            }
            true
        }
        Mutation::PasteCells { id } => {
            match view(shared, *id) {
                Some(view) => {
                    view.paste_requested();
                    ask_after_batch(shared, &view);
                }
                None => debug_assert!(false, "PasteCells for {id}, which is not a cell grid"),
            }
            true
        }
        _ => false,
    }
}

/// The grid's requests go out from the outer dispatcher, once the batch is
/// applied (§2.4).
fn ask_after_batch(shared: &Shared, view: &CellView) {
    let view = view.downgrade();
    shared
        .after_batch
        .borrow_mut()
        .push(Box::new(move |shared| {
            let Some(view) = view.upgrade() else { return };
            while let Some(request) = view.take_request() {
                match request {
                    Request::Event(event) => view.send(event),
                    Request::Paste => paste(shared, &view),
                }
            }
        }));
}

/// Answer a `PasteCells` with the clipboard's text: the driver's stub, or
/// GDK's clipboard (read asynchronously, answered when it arrives).
fn paste(shared: &Rc<Shared>, view: &CellView) {
    let id = view.id();
    let stubbed = shared
        .services
        .borrow()
        .stub
        .as_ref()
        .map(|stub| stub.clipboard.clone().unwrap_or_default());
    if let Some(text) = stubbed {
        view.send(Event::CellPaste { id, text });
        return;
    }
    let clipboard = view.clipboard();
    let weak = view.downgrade();
    // Asked for behind a dialog it is the app's own: the user has no way to.
    let ours = super::refuse::widget_refused(shared, id);
    clipboard.read_text_async(gtk4::gio::Cancellable::NONE, move |result| {
        let text = result
            .ok()
            .flatten()
            .map(|t| t.to_string())
            .unwrap_or_default();
        if let Some(view) = weak.upgrade() {
            // It is owed an answer, also when a dialog came first.
            let late = |s: Rc<Shared>| super::refuse::widget_refused(&s, id);
            let refused = !ours && view.shared().is_some_and(late);
            let text = if refused { String::new() } else { text };
            view.send(Event::CellPaste { id, text });
        }
    });
}

/// The focused cell grid of `window`, if GTK's focus is on one that can
/// take keys.
pub(super) fn focused_view(shared: &Shared, window: WindowId) -> Option<CellView> {
    let gtk_window = shared.state.borrow().windows.get(&window)?.window.clone();
    let focus = gtk4::prelude::RootExt::focus(&gtk_window)?;
    let view = focus.downcast::<CellView>().ok()?;
    let entry_ok = {
        let state = shared.state.borrow();
        state
            .widgets
            .get(&view.id())
            .is_some_and(super::focus::can_take_focus)
    };
    entry_ok.then_some(view)
}

/// A key press while cell grid `view` of `window` has the focus (see the
/// module docs). Returns whether the press was handled.
pub(super) fn key_pressed(
    shared: &Rc<Shared>,
    window: WindowId,
    view: &CellView,
    controller: &gtk4::EventControllerKey,
    keyval: gdk::Key,
    keycode: u32,
    state: gdk::ModifierType,
) -> bool {
    // Step 1, the input method.
    if view.input_method_takes(state) && view.filter(controller) {
        return true;
    }
    // Steps 2 to 7, in the core.
    let Some((key, modifiers)) = super::keys::translate(controller, keyval, keycode, state) else {
        return false;
    };
    let id = view.id();
    let press = Event::KeyDown { id, key, modifiers };
    view.record(&press);
    dispatch(shared, press);
    if shared.core.key_consumed() {
        return true;
    }
    // The window's steps: key equivalents, menus, default and cancel.
    super::keys::on_key(shared, window, key, modifiers)
}

/// An editing `role` of a menu in `view`: as the press that does the same in a
/// grid, so the core says what is copied and whether it takes a paste. Ctrl+C
/// could be the program's. What has no such key does nothing.
pub(super) fn edit(shared: &Rc<Shared>, view: &CellView, role: MenuRole) {
    let letter = match role {
        MenuRole::Copy => 'c',
        MenuRole::Paste => 'v',
        MenuRole::SelectAll => 'a',
        _ => return,
    };
    let press = Event::KeyDown {
        id: view.id(),
        key: Key::Character(letter),
        modifiers: Modifiers::CONTROL | Modifiers::SHIFT,
    };
    dispatch(shared, press);
}

/// A key release while cell grid `view` has the focus: the input method
/// sees it too (IBus engines need releases).
pub(super) fn key_released(view: &CellView, controller: &gtk4::EventControllerKey) {
    if view.st().input && view.st().enabled {
        if let (Some(event), Some(im)) = (controller.current_event(), view.im()) {
            im.filter_keypress(&event);
        }
    }
}

/// Destroying a grid resets its input method (§6.4).
pub(super) fn destroyed(grid: &CellGrid) {
    grid.view.reset_input_method(false);
    let mut st = grid.view.st();
    if let Some(timer) = st.blink_timer.take() {
        timer.remove();
    }
    if let Some(timer) = st.bar_timer.take() {
        timer.remove();
    }
}

// ---------------------------------------------------------------------------
// The test driver's hooks

/// A scripted input method's handler (`script_cells_input_method`): the
/// input method, the key and its modifiers; `true` takes the press.
pub type CellsImScript = Box<dyn Fn(&ScriptedIm, gdk::Key, gdk::ModifierType) -> bool>;

/// `cells_accessible_text`'s answer: the text, its length in characters,
/// the caret offset and the selection (start, length).
pub type AccessibleTextReadback = (String, usize, usize, Option<(usize, usize)>);

/// An assistive client of a cell grid's terminal
/// ([`GtkTestDriver::cells_atspi_client`](super::GtkTestDriver::cells_atspi_client)).
pub struct CellsAtspiClient(super::a11y::atspi::Client);

impl CellsAtspiClient {
    /// Method `method` of `org.a11y.atspi.Text`.
    pub fn text(
        &self,
        method: &str,
        args: Option<&glib::Variant>,
    ) -> Result<glib::Variant, String> {
        self.0.call("org.a11y.atspi.Text", method, args)
    }

    /// Property `name` of `org.a11y.atspi.Text`.
    pub fn text_property(&self, name: &str) -> Result<glib::Variant, String> {
        self.0.property("org.a11y.atspi.Text", name)
    }
}

/// The driver's input method as a key test's script drives it (see
/// [`GtkTestDriver::script_cells_input_method`](super::GtkTestDriver::script_cells_input_method)).
pub struct ScriptedIm(super::test_im::TestIm);

impl ScriptedIm {
    /// Mark `text` (an empty one ends the composition without a commit).
    pub fn mark(&self, text: &str) {
        if text.is_empty() {
            self.0.cancel();
        } else {
            self.0.set_preedit(text);
        }
    }

    /// Commit `text`, ending any composition as `GtkIMContextSimple` does
    /// (the marked text cleared first).
    pub fn commit(&self, text: &str) {
        if self.marked() {
            self.0.commit(text, false);
        } else {
            self.0.emit_by_name::<()>("commit", &[&text]);
        }
    }

    /// Whether text is marked.
    pub fn marked(&self) -> bool {
        !self.0.preedit().is_empty()
    }
}

impl super::GtkTestDriver {
    /// The grid view of cell grid `id`.
    pub(crate) fn cell_view_of(&self, id: WidgetId) -> Result<CellView, String> {
        view(&self.shared, id).ok_or_else(|| format!("{id} is not a native cell grid"))
    }

    /// Focus cell grid `id` as a click does.
    pub(super) fn focus_cells(&mut self, id: WidgetId) -> Result<CellView, String> {
        let view = self.cell_view_of(id)?;
        if !view.has_focus() {
            super::focus::request(&self.shared, id);
            super::focus::sync(&self.shared);
            aluminium_core::inspect::BackendTestDriver::pump(self, Duration::from_millis(50));
        }
        if !view.has_focus() {
            return Err(format!("cell grid {id} cannot take focus"));
        }
        Ok(view)
    }

    /// Type `text` into cell grid `id` as `NativeAction::SetText` types
    /// into a field: the grid takes the focus, and its input method commits
    /// the whole text at once (the `commit` signal, as an input method
    /// emits it), so the program hears one `CellInput::Text`, as in the
    /// reference. [`type_cells_by_keys`](Self::type_cells_by_keys) presses
    /// keys.
    pub fn type_cells(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        let view = self.focus_cells(id)?;
        if !view.input() {
            return Ok(());
        }
        let im = super::test_im::TestIm::for_widget(view.upcast_ref())
            .ok_or("the grid has no input method (GTK_IM_MODULE overrides the driver's?)")?;
        im.emit_by_name::<()>("commit", &[&text]);
        aluminium_core::inspect::BackendTestDriver::pump(self, Duration::from_millis(50));
        Ok(())
    }

    /// Type `text` into cell grid `id` as the user does: one real key press
    /// per character (XTEST), through the window's key controller and the
    /// grid's input method. Focuses the grid first.
    pub fn type_cells_by_keys(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        let view = self.focus_cells(id)?;
        for c in text.chars() {
            let (key, modifiers) = if c == ' ' {
                (Key::Space, Modifiers::NONE)
            } else if c.is_uppercase() {
                (
                    Key::Character(c.to_lowercase().next().unwrap_or(c)),
                    Modifiers::SHIFT,
                )
            } else {
                (Key::Character(c), Modifiers::NONE)
            };
            super::driver::key_press_on(view.upcast_ref(), key, modifiers);
        }
        aluminium_core::inspect::BackendTestDriver::pump(self, Duration::from_millis(50));
        Ok(())
    }

    /// The input method marks `text` in cell grid `id` (the driver's input
    /// method's `preedit-changed`, as any input method emits it), the caret
    /// at its end.
    pub fn compose_cells(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        let view = self.focus_cells(id)?;
        if !view.input() {
            return Err(format!(
                "cell grid {id} is read-only: it takes no composition"
            ));
        }
        let im = super::test_im::TestIm::for_widget(view.upcast_ref())
            .ok_or("the grid has no input method")?;
        im.set_preedit(text);
        aluminium_core::inspect::BackendTestDriver::pump(self, Duration::from_millis(50));
        Ok(())
    }

    /// The input method commits `text` in cell grid `id`, ending the
    /// composition.
    pub fn commit_cells(
        &mut self,
        id: WidgetId,
        text: &str,
        commit_first: bool,
    ) -> Result<(), String> {
        let view = self.cell_view_of(id)?;
        if view.marked_text().is_none() {
            return Err(format!("no composition in progress in {id}"));
        }
        let im = super::test_im::TestIm::for_widget(view.upcast_ref())
            .ok_or("the grid has no input method")?;
        im.commit(text, commit_first);
        aluminium_core::inspect::BackendTestDriver::pump(self, Duration::from_millis(50));
        Ok(())
    }

    /// The input method cancels the composition in cell grid `id`.
    pub fn cancel_cells(&mut self, id: WidgetId) -> Result<(), String> {
        let view = self.cell_view_of(id)?;
        if view.marked_text().is_none() {
            return Err(format!("no composition in progress in {id}"));
        }
        let im = super::test_im::TestIm::for_widget(view.upcast_ref())
            .ok_or("the grid has no input method")?;
        im.cancel();
        aluminium_core::inspect::BackendTestDriver::pump(self, Duration::from_millis(50));
        Ok(())
    }

    /// The driver's input method attached to cell grid `id` (GTK attaches
    /// it when the grid first takes the focus), for scripted key tests.
    pub fn cells_input_method_preedit(&self, id: WidgetId) -> Result<String, String> {
        let view = self.cell_view_of(id)?;
        let im = super::test_im::TestIm::for_widget(view.upcast_ref())
            .ok_or("the grid has no input method")?;
        Ok(im.preedit())
    }

    /// Script the input method of cell grid `id` for a key test, as an
    /// input method the display does not have (a dead-key or AltGr
    /// layout, a Japanese input method) would act: `script` sees each key
    /// press the grid gives its input method, may mark or commit text
    /// through the [`ScriptedIm`], and returns whether the input method
    /// took the press. Everything around it (the window's key controller,
    /// the grid's `GtkIMMulticontext`, its signals) is GTK's. `None` goes
    /// back to the driver's plain input method.
    pub fn script_cells_input_method(
        &mut self,
        id: WidgetId,
        script: Option<CellsImScript>,
    ) -> Result<(), String> {
        let view = self.focus_cells(id)?;
        let im = super::test_im::TestIm::for_widget(view.upcast_ref())
            .ok_or("the grid has no input method")?;
        im.set_script(script.map(|script| {
            let script: super::test_im::Script =
                Rc::new(move |im, key, state| script(&ScriptedIm(im.clone()), key, state));
            script
        }));
        Ok(())
    }

    /// How many times cell grid `id`'s input method has been reset.
    pub fn cells_input_method_resets(&self, id: WidgetId) -> Result<u32, String> {
        let view = self.cell_view_of(id)?;
        let im = super::test_im::TestIm::for_widget(view.upcast_ref())
            .ok_or("the grid has no input method")?;
        Ok(im.resets())
    }

    /// The text marked in cell grid `id`, while an input method composes.
    pub fn cells_marked_text(&self, id: WidgetId) -> Result<Option<String>, String> {
        Ok(self.cell_view_of(id)?.marked_text())
    }

    /// Whether cell grid `id` has GTK's focus.
    pub fn cells_focused(&self, id: WidgetId) -> Result<bool, String> {
        Ok(self.cell_view_of(id)?.has_focus())
    }

    /// The size of cell grid `id`'s cells in logical pixels (width,
    /// height), as the core's `CellMetrics` gave them.
    pub fn cells_cell_size(&self, id: WidgetId) -> Result<(f64, f64), String> {
        let m = self
            .cell_view_of(id)?
            .metrics()
            .ok_or("the grid has no metrics yet")?;
        Ok((f64::from(m.width), f64::from(m.height)))
    }

    /// The line at the top edge of cell grid `id`'s view.
    pub fn cells_scrolled_line(&self, id: WidgetId) -> Result<f64, String> {
        self.cell_view_of(id)?
            .scrolled_line()
            .ok_or_else(|| "the grid has no layout".into())
    }

    /// The vertical adjustment cell grid `id` scrolls by (its view's,
    /// which its scrolled window and its overlay bar share).
    pub fn cells_adjustment(&self, id: WidgetId) -> Result<gtk4::Adjustment, String> {
        self.cell_view_of(id)?
            .vadjustment()
            .ok_or_else(|| "the grid has no adjustment".into())
    }

    /// Cell grid `id`'s widgets: its view, its scrolled window and its
    /// overlay scroll bar.
    pub fn cells_widgets(
        &self,
        id: WidgetId,
    ) -> Result<(gtk4::Widget, gtk4::ScrolledWindow, gtk4::Scrollbar), String> {
        let state = self.shared.state.borrow();
        match state.widgets.get(&id).map(|e| &e.native) {
            Some(Native::CellGrid(grid)) => Ok((
                grid.view.clone().upcast(),
                grid.scrolled.clone(),
                grid.bar.clone(),
            )),
            _ => Err(format!("{id} is not a native cell grid")),
        }
    }

    /// Start keeping the events cell grid `id` sends to the core (text,
    /// compositions, key presses, scrolls, pointer), dropping any kept.
    pub fn record_cells_events(&mut self, id: WidgetId) -> Result<(), String> {
        self.cell_view_of(id)?.st().recorded = Some(Vec::new());
        Ok(())
    }

    /// The events cell grid `id` sent since the last call (or since
    /// [`record_cells_events`](Self::record_cells_events)).
    pub fn take_cells_events(&mut self, id: WidgetId) -> Result<Vec<Event>, String> {
        let view = self.cell_view_of(id)?;
        let mut st = view.st();
        let recorded = st.recorded.as_mut().ok_or("not recording")?;
        Ok(std::mem::take(recorded))
    }

    /// The accessible text of cell grid `id` as the view gives it
    /// (`GtkAccessibleText`): the whole text, its length in characters, the
    /// caret offset and the selection (start, length).
    pub fn cells_accessible_text(&self, id: WidgetId) -> Result<AccessibleTextReadback, String> {
        let view = self.cell_view_of(id)?;
        let text = view.a11y().ok_or("no published text")?;
        // Through `contents`' path, as an assistive client's query goes.
        let whole = String::from_utf8(text.bytes(0, usize::MAX).to_vec())
            .map_err(|e| format!("the accessible text is not UTF-8: {e}"))?;
        Ok((
            whole,
            text.len(),
            text.caret_offset(),
            text.selected_range(),
        ))
    }

    /// The line number holding offset `offset` of cell grid `id`'s
    /// accessible text, and the offset of `point`.
    pub fn cells_accessible_lookup(
        &self,
        id: WidgetId,
        offset: usize,
        point: TextPoint,
    ) -> Result<(u64, usize, TextPoint), String> {
        let view = self.cell_view_of(id)?;
        let text = view.a11y().ok_or("no published text")?;
        Ok((
            text.line_index_of(offset),
            text.offset_of(point),
            text.point_at(offset),
        ))
    }

    /// Call `method` of the AT-SPI Text interface on cell grid `id`'s
    /// terminal, over the accessibility bus as a screen reader does; the
    /// reply's arguments.
    pub fn cells_atspi_text(
        &self,
        id: WidgetId,
        method: &str,
        args: Option<&glib::Variant>,
    ) -> Result<glib::Variant, String> {
        super::a11y::atspi::call(&self.shared, id, "org.a11y.atspi.Text", method, args)
    }

    /// Property `name` of AT-SPI interface `iface` on cell grid `id`'s
    /// terminal.
    pub fn cells_atspi_property(
        &self,
        id: WidgetId,
        iface: &str,
        name: &str,
    ) -> Result<glib::Variant, String> {
        super::a11y::atspi::property(&self.shared, id, iface, name)
    }

    /// An assistive client of cell grid `id`'s terminal, connected once,
    /// as a screen reader keeps its connection and the object: each query
    /// through it is one AT-SPI round trip.
    pub fn cells_atspi_client(&self, id: WidgetId) -> Result<CellsAtspiClient, String> {
        super::a11y::atspi::client(&self.shared, id).map(CellsAtspiClient)
    }

    /// The role name AT-SPI gives cell grid `id`'s terminal.
    pub fn cells_atspi_role(&self, id: WidgetId) -> Result<String, String> {
        let reply = super::a11y::atspi::call(
            &self.shared,
            id,
            "org.a11y.atspi.Accessible",
            "GetRoleName",
            None,
        )?;
        Ok(reply.child_value(0).get::<String>().unwrap_or_default())
    }

    /// Set the value of cell grid `id`'s scroll bar over AT-SPI, as an
    /// assistive client scrolls.
    pub fn cells_atspi_scroll(&mut self, id: WidgetId, value: f64) -> Result<(), String> {
        super::a11y::atspi::set_scroll_bar_value(&self.shared, id, value)?;
        aluminium_core::inspect::BackendTestDriver::pump(self, Duration::from_millis(50));
        Ok(())
    }

    /// The core's published text for cell grid `id`.
    pub fn cells_published(&self, id: WidgetId) -> Result<Arc<CellText>, String> {
        self.shared
            .core
            .cell_text(id)
            .ok_or_else(|| format!("{id} has no published text"))
    }

    /// Paint cell grid `id`'s view, with only the grid's own drawing (no
    /// window around it), into a texture at its surface's scale.
    pub fn cells_paint(&mut self, id: WidgetId) -> Result<(u32, u32, Vec<u8>, f32), String> {
        let view = self.cell_view_of(id)?;
        let (w, h) = (view.width(), view.height());
        if w <= 0 || h <= 0 {
            return Err(format!("cell grid {id} has no size ({w} × {h})"));
        }
        let scale = view
            .native()
            .and_then(|n| n.surface())
            .map_or(1.0, |s| s.scale()) as f32;
        let snapshot = gtk4::Snapshot::new();
        view.draw(&snapshot);
        let node = snapshot.to_node().ok_or("the grid drew nothing")?;
        let renderer = view
            .native()
            .map(|n| n.renderer())
            .ok_or("the grid has no renderer")?
            .ok_or("the grid has no renderer")?;
        let viewport = graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
        let scaled =
            gsk::TransformNode::new(&node, Some(&gsk::Transform::new().scale(scale, scale)));
        let texture = renderer.render_texture(
            &scaled,
            Some(&graphene::Rect::new(
                0.0,
                0.0,
                viewport.width() * scale,
                viewport.height() * scale,
            )),
        );
        let (tw, th) = (texture.width() as u32, texture.height() as u32);
        let mut data = vec![0u8; (tw * th * 4) as usize];
        texture.download(&mut data, (tw * 4) as usize);
        // GDK's default memory format is premultiplied B8G8R8A8; flip to
        // RGBA.
        for px in data.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        Ok((tw, th, data, scale))
    }
}
