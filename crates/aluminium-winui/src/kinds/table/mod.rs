//! `Table`: a view of ours that draws only the rows that show, from the core's
//! own state of a table (`aluminium_core::rows::TableState`), by the rules that
//! every drawn table on Windows has (`aluminium_windows::table_rules`).
//!
//! From back to front there are:
//!
//! - the face: the background and the border, which cuts all that is in it to its
//!   round corners;
//! - in it, the rows and over them the header (`parts.rs`), placed from the top of
//!   the **view** as `plan.rs` works it out: nothing in them scrolls by itself;
//! - WinUI's `ScrollViewer` under the header (`kinds/roller.rs`), for the wheel, a
//!   finger, and the bars, which scrolls nothing;
//! - the controls that the app has in cells (`hosts.rs`);
//! - the focus ring, which stays whole over them.
//!
//! `input.rs` has what the user does with the rows, `finger.rs` how a finger scrolls
//! them, and `head.rs` what the user does with the header.
//! `assist.rs` has what assistive technology is told of all that, and does with it.
//!
//! **When it changes.** What the core tells only changes the state. The content
//! shows all tables in the turn in which there is nothing left to tell, after it
//! asked the core for the rows that came into view (`table_rules::row_step`). What
//! the user scrolls shows at once if all of its rows are there, and in such a turn,
//! which is asked for, if not: so they never see a row without what is in it.

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod columns;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) mod plan;

#[cfg(target_os = "windows")]
mod assist;
#[cfg(target_os = "windows")]
pub(crate) mod finger;
#[cfg(target_os = "windows")]
mod head;
#[cfg(target_os = "windows")]
mod hosts;
#[cfg(target_os = "windows")]
mod input;
#[cfg(target_os = "windows")]
mod parts;

#[cfg(target_os = "windows")]
pub use windows_only::*;

#[cfg(target_os = "windows")]
mod windows_only {
    use std::cell::{Cell, OnceCell, RefCell};
    use std::rc::{Rc, Weak};
    use std::time::Instant;

    use aluminium_core::protocol::{
        AccessibilityAction, AccessibilityActions, AccessibilityRole, ColumnId, CornerRadii,
        Mutation, PointerMask, Prop, TableModel, TableSemantics, WidgetId,
    };
    use aluminium_core::rows::{TablePolicy, TableState};
    use aluminium_windows::table_rules;
    use windows_core::Interface;

    use super::assist::{self, Peers};
    use super::finger::{Fingers, Touch};
    use super::head::Grab;
    use super::hosts::Hosts;
    use super::input::Press;
    use super::parts::{layers, Layer};
    use super::plan::{self, Dress, Face};
    use crate::bindings::*;
    use crate::handler;
    use crate::kinds::outline::drawn_radii;
    use crate::kinds::pointer::Pointer;
    use crate::kinds::ring::{Ring, Strokes};
    use crate::kinds::roller::{Rolled, Roller, CLEAR};
    use crate::kinds::surface::{all_round, brush, corners};
    use crate::kinds::{Control, Made, Read, Tell};
    use crate::xaml::others::for_others;
    use crate::xaml::panel::{self, Parts};
    use crate::xaml::text::Measurer;
    use crate::xaml::usable::Usable;
    use crate::xaml::Result;

    thread_local! {
        static BLANK: Cell<usize> = const { Cell::new(0) };
        static LATE: Cell<bool> = const { Cell::new(false) };
        static DRAWN: Cell<usize> = const { Cell::new(0) };
        static LAST: RefCell<Weak<Table>> = const { RefCell::new(Weak::new()) };
    }

    /// How many rows the table that was drawn last shows without what is in them:
    /// for what measures that.
    #[doc(hidden)]
    pub fn blank() -> usize {
        BLANK.get()
    }

    /// Whether the user has scrolled a table further than it shows, as the rows
    /// there are still to come.
    #[doc(hidden)]
    pub fn is_late() -> bool {
        LATE.get()
    }

    /// How often a table was drawn so far. For the probe.
    #[doc(hidden)]
    pub fn drawn() -> usize {
        DRAWN.get()
    }

    /// The texts in the table that was drawn last, with where each begins, where it
    /// ends, its top and its bottom in the table. For the probe: nobody else can ask for
    /// them, as assistive technology has rows and cells.
    #[doc(hidden)]
    pub fn texts() -> Vec<(String, [f64; 4])> {
        fn walk(at: &DependencyObject, to: &UIElement, all: &mut Vec<(String, [f64; 4])>) {
            for i in 0..VisualTreeHelper::GetChildrenCount(at).unwrap_or_default() {
                let Ok(child) = VisualTreeHelper::GetChild(at, i) else {
                    continue;
                };
                let read = || {
                    let text = child.cast::<ITextBlock>()?.Text()?;
                    let size = child.cast::<IFrameworkElement>()?;
                    let way = child.cast::<IUIElement>()?.TransformToVisual(to)?;
                    let at = way.TransformPoint(Point::default())?;
                    let (x, y) = (f64::from(at.x), f64::from(at.y));
                    let ends = (x + size.ActualWidth()?, y + size.ActualHeight()?);
                    Result::Ok((text, [x, ends.0, y, ends.1]))
                };
                match read() {
                    Ok(read) => all.push(read),
                    Err(_) => walk(&child, to, all),
                }
            }
        }
        let (mut head, mut rows) = (Vec::new(), Vec::new());
        let last = LAST.with(|last| last.borrow().upgrade());
        let face = (last.as_ref())
            .and_then(|table| Some((table, table.element().ok()?, table.face.borrow().clone()?)));
        if let Some((table, element, face)) = face {
            for (layer, all) in [(&face.header, &mut head), (&face.rows, &mut rows)] {
                if let Ok(canvas) = layer.canvas.cast() {
                    walk(&canvas, &element, all);
                }
            }
            let (from, to) = (table.header(), table.size.get().1);
            rows.retain(|(_, [_, _, top, bottom])| *bottom > from && *top < to);
        }
        head.extend(rows);
        head.retain(|(text, _)| !text.is_empty());
        head
    }

    /// WinUI's own look of a table: a card.
    const CARD: &str = r#"<Border xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" Background="{ThemeResource CardBackgroundFillColorDefaultBrush}" BorderBrush="{ThemeResource CardStrokeColorDefaultBrush}" BorderThickness="1" CornerRadius="{ThemeResource ControlCornerRadius}"/>"#;
    /// Of a list, which has its rows in a box of the core's.
    const PLAIN: &str =
        r#"<Border xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"/>"#;

    /// Whose the face is that the table has.
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Kept {
        Card,
        Plain,
        App(Face),
    }

    pub struct Table {
        pub(super) id: WidgetId,
        pub(super) tell: Tell,
        pub(super) panel: Panel,
        pub(super) look: Rc<Look>,
        pub(super) scroll: Roller,
        pub(super) peers: Peers,
        pub(super) pointer: Rc<Pointer>,
        pub(super) state: RefCell<TableState>,
        pub(super) dress: RefCell<Option<Dress>>,
        face: RefCell<Option<Rc<Shown>>>,
        size: Cell<(f64, f64)>,
        pub(super) is_enabled: Cell<bool>,
        /// What assistive technology may ask of its rows.
        actions: Cell<AccessibilityActions>,
        /// It has the keyboard.
        pub(super) is_focused: Cell<bool>,
        /// Where the pointer is over it.
        pub(super) over: Cell<Option<(f64, f64)>>,
        pub(super) fingers: Fingers,
        /// The press that is not over.
        pub(super) press: Cell<Option<Press>>,
        /// The same of the header: what is under the pointer there, and whether the
        /// pointer says that it is an edge.
        pub(super) grab: Cell<Option<Grab>>,
        pub(super) head_over: Cell<Option<(usize, bool)>>,
        pub(super) edge_cursor: Cell<bool>,
        /// The keyboard is in the header, at this column.
        pub(super) on_head: Cell<Option<ColumnId>>,
        /// From when its keys count the time.
        pub(super) born: Instant,
        ring: Cell<Option<Ring>>,
        ring_shown: Cell<Option<Ring>>,
        /// What the ring is drawn on.
        over_rows: Panel,
        pub(super) hosts: Hosts,
        strokes: Strokes,
        /// Something of it is another than what it shows.
        pub(super) is_stale: Cell<bool>,
        pub(super) host: OnceCell<Host>,
    }

    /// What a table needs of the content.
    pub(crate) struct Host {
        /// The core's own: what it measured is as high here.
        pub measure: Measurer,
        /// Asks for a turn in which the content shows the tables.
        pub later: Box<dyn Fn()>,
        /// Asks the core at once for the rows that are wanted, if that can be now.
        pub ask_now: Box<dyn Fn()>,
        /// Whether a press at this place of the table is for the rows, and for no
        /// control in a cell.
        pub is_own: Box<dyn Fn((f32, f32)) -> bool>,
        /// Ends the presses that surfaces in its cells have: a finger scrolls.
        pub end_presses: Box<dyn Fn()>,
        /// What Tab comes to after the table.
        pub after: Box<dyn Fn() -> Option<UIElement>>,
    }

    /// The face, and what is in it. Another look gets another one: see `parts.rs`.
    struct Shown {
        kept: Cell<Kept>,
        border: Border,
        rows: Layer,
        header: Layer,
        /// Cuts the rows that are under the header, or below the view.
        cut: RectangleGeometry,
    }

    pub(super) struct Look {
        usable: Usable,
        is_enabled: Cell<bool>,
        is_table: Cell<bool>,
        pub(super) table: OnceCell<Weak<Table>>,
    }

    impl Look {
        /// Whether no dialog is over it.
        pub(super) fn is_reachable(&self) -> bool {
            (self.usable)()
        }
    }

    pub fn make(id: WidgetId, tell: Tell) -> Result<Made<Table>> {
        let look = Rc::new(Look {
            usable: tell.usable(),
            is_enabled: Cell::new(true),
            is_table: Cell::new(false),
            table: OnceCell::new(),
        });
        let panel = panel::make(look.clone())?;
        let scroll = Roller::new(&tell)?;
        scroll.go_across()?;
        let over_rows: Panel = Canvas::new()?.cast()?;
        over_rows.cast::<IUIElement>()?.SetIsHitTestVisible(false)?;
        let parts = panel.cast::<IPanel>()?.Children()?;
        let hosts = Hosts::new()?;
        parts.Append(&scroll.view.cast::<UIElement>()?)?;
        parts.Append(&hosts.layer.cast::<UIElement>()?)?;
        parts.Append(&over_rows.cast::<UIElement>()?)?;
        panel.cast::<IUIElement>()?.SetIsTabStop(true)?;
        // Found at every place of it, by the pointer and by assistive technology: what
        // draws it takes no part in that, and nothing else is over the header.
        let clear = SolidColorBrush::CreateInstanceWithColor(CLEAR)?;
        panel
            .cast::<IPanel>()?
            .SetBackground(&clear.cast::<Brush>()?)?;
        let me: Rc<OnceCell<Weak<Table>>> = Rc::default();
        let of = me.clone();
        let told = tell.clone().through(move |event| {
            if let Some(table) = of.get().and_then(Weak::upgrade) {
                table.pointed(event);
            }
            None
        });
        let pointer = Pointer::new(panel.cast()?, id, told, Box::new(|_, _| true));
        pointer.set_mask(PointerMask::PRESS | PointerMask::DRAG | PointerMask::HOVER)?;
        pointer.set_hoverable(true)?;
        pointer.set_focusable(true)?;
        // They scroll the rows.
        let of = me.clone();
        pointer.leave_fingers(Box::new(move |at| {
            let table = of.get().and_then(Weak::upgrade);
            table.is_some_and(|table| !table.is_in_head((at.0.into(), at.1.into())))
        }));
        let kind = Rc::new(Table {
            id,
            tell,
            panel,
            look,
            scroll,
            peers: Peers::default(),
            pointer,
            state: RefCell::new(TableState::new(TablePolicy {
                backend: "aluminium-winui",
                ..TablePolicy::WIN32
            })),
            dress: RefCell::default(),
            face: RefCell::default(),
            size: Cell::default(),
            is_enabled: Cell::new(true),
            actions: Cell::default(),
            is_focused: Cell::default(),
            over: Cell::default(),
            fingers: Fingers::default(),
            press: Cell::default(),
            grab: Cell::default(),
            head_over: Cell::default(),
            edge_cursor: Cell::default(),
            on_head: Cell::default(),
            born: Instant::now(),
            ring: Cell::default(),
            ring_shown: Cell::default(),
            over_rows,
            hosts,
            strokes: Strokes::default(),
            is_stale: Cell::new(true),
            host: OnceCell::new(),
        });
        let _ = me.set(Rc::downgrade(&kind));
        let _ = kind.look.table.set(Rc::downgrade(&kind));
        let me = Rc::downgrade(&kind);
        let scroll = kind.scroll.view.cast::<IScrollViewer>()?;
        let scrolled =
            scroll.ViewChanged(handler!(move |args: ScrollViewerViewChangedEventArgs| {
                if let Some(me) = me.upgrade() {
                    me.scroll.saw(args);
                }
                on(&me, Table::scrolled);
            }))?;
        // Heard here first: the `ScrollViewer` takes it.
        let me = Rc::downgrade(&kind);
        let empty = kind.scroll.empty.cast::<IUIElement>()?;
        let wheel = empty.PointerWheelChanged(handler!(move || {
            if let Some(me) = me.upgrade() {
                me.scroll.wheel();
            }
        }))?;
        // Before it is there and has a size, nobody can scroll it.
        let me = Rc::downgrade(&kind);
        let frame = kind.scroll.view.cast::<IFrameworkElement>()?;
        let sized = frame.SizeChanged(handler!(move || on(&me, Table::follow)))?;
        empty.SetManipulationMode(ManipulationModes::None)?;
        let layer = kind.hosts.layer.cast::<IUIElement>()?;
        let moves = |on: &IUIElement| {
            let me = Rc::downgrade(&kind);
            on.PointerMoved(handler!(move |args: PointerRoutedEventArgs| {
                if let Some(me) = me.upgrade() {
                    let _ = me.finger_goes(args);
                }
            }))
        };
        let fingers = [moves(&empty)?, moves(&layer)?];
        let me = Rc::downgrade(&kind);
        let over = layer.PointerWheelChanged(handler!(move |args: PointerRoutedEventArgs| {
            if let Some(me) = me.upgrade() {
                let _ = me.wheel_over_cell(args);
            }
        }))?;
        let me = Rc::downgrade(&kind);
        let going = layer.GettingFocus(handler!(move |args: GettingFocusEventArgs| {
            if let Some(me) = me.upgrade() {
                let _ = me.going(args);
            }
        }))?;
        let mut events = vec![scrolled, wheel, sized, over, going];
        events.extend(fingers);
        Ok(Made { events, kind })
    }

    /// Do `act` for a handler, unless the view is being changed just now. Refused,
    /// the next change shows it.
    fn on(me: &Weak<Table>, act: impl FnOnce(&Table) -> Result<()>) {
        if let Some(me) = me.upgrade().filter(|me| !me.scroll.is_busy()) {
            let _ = act(&me);
        }
    }

    impl Control for Table {
        fn element(&self) -> Result<UIElement> {
            self.panel.cast()
        }

        fn set(&self, prop: Prop) -> Result<Option<Prop>> {
            match prop {
                Prop::TableModel(model) => {
                    let is_table = model.semantics == TableSemantics::Table;
                    self.look.is_table.set(is_table);
                    self.state.borrow_mut().set_model(self.id, *model);
                }
                Prop::TableActivates(on) => self.state.borrow_mut().activates = on,
                Prop::TableLook(look) => {
                    let look = look.as_deref().cloned();
                    self.state.borrow_mut().set_look(look);
                }
                Prop::Enabled(on) => {
                    self.is_enabled.set(on);
                    self.look.is_enabled.set(on);
                    self.pointer.set_enabled(on);
                    if !on {
                        self.end_press(false);
                    }
                    self.panel.cast::<IUIElement>()?.SetIsTabStop(on)?;
                    self.scroll.view.cast::<IControl>()?.SetIsEnabled(on)?;
                }
                // For the rows' peers, which ask each time. Nothing shows it.
                Prop::AccessibilityActions(actions) => {
                    self.actions.set(actions);
                    return Ok(None);
                }
                other => return Ok(Some(other)),
            }
            self.is_stale.set(true);
            Ok(None)
        }

        fn framed(&self) -> Result<()> {
            let element = self.panel.cast::<IFrameworkElement>()?;
            self.size.set((element.Width()?, element.Height()?));
            self.fit();
            Ok(())
        }

        fn read(&self) -> Result<Read> {
            Ok(Read::default())
        }

        fn offers(&self, action: AccessibilityAction) -> bool {
            self.actions.get().offers(action)
        }

        fn cancel(&self, hidden: bool) {
            self.end_press(hidden);
        }

        fn pointer(&self) -> Option<&Pointer> {
            Some(&self.pointer)
        }

        fn ring(&self, ring: Option<Ring>) -> Result<()> {
            self.ring.set(ring);
            self.draw_ring()
        }

        /// The header and the edges cut what is in the cells.
        fn shows_inside(&self, (_, y): (f32, f32), _size: (f32, f32)) -> bool {
            f64::from(y) >= self.header()
        }

        fn as_table(&self) -> Option<&Table> {
            Some(self)
        }
    }

    impl Table {
        /// Before it shows anything.
        pub(crate) fn in_content(&self, host: Host) {
            let _ = self.host.set(host);
        }

        /// What the core tells of its rows.
        pub(crate) fn apply(&self, mutation: &Mutation) {
            table_rules::apply(&mut self.state.borrow_mut(), mutation);
            self.is_stale.set(true);
        }

        /// The state, for the row step. `None`: it is in use.
        pub(crate) fn with<R>(&self, act: impl FnOnce(&mut TableState) -> R) -> Option<R> {
            self.state
                .try_borrow_mut()
                .ok()
                .map(|mut state| act(&mut state))
        }

        pub(crate) fn model(&self) -> Option<TableModel> {
            self.state.borrow().model.clone()
        }

        /// Its fonts, sizes and colours, as its theme has them now.
        pub(crate) fn dress(&self, dress: Dress) {
            if self.dress.borrow().as_ref() != Some(&dress) {
                *self.dress.borrow_mut() = Some(dress);
                self.fit();
            }
        }

        /// The rows have what the header leaves of the frame.
        fn fit(&self) {
            self.is_stale.set(true);
            let (width, height) = self.size.get();
            let header = self.header();
            let mut state = self.state.borrow_mut();
            state.set_viewport(width.max(0.0), (height - header).max(0.0));
        }

        /// Something of it is another: it shows in a turn.
        pub(super) fn changed(&self) {
            self.is_stale.set(true);
            if let Some(host) = self.host.get() {
                (host.later)();
            }
        }

        pub(crate) fn header(&self) -> f64 {
            let dress = self.dress.borrow();
            dress.as_ref().map_or(0.0, |d| d.sizes.header.into())
        }

        /// From `ViewChanged`.
        fn scrolled(&self) -> Result<()> {
            self.hear()?;
            let (waits, whole) = {
                let state = self.state.borrow();
                let rows = state.rows_in_view();
                let whole = rows.iter().all(|row| state.row(*row).is_some());
                (state.has_pending(), whole)
            };
            // What is asked for shows it.
            match whole || !waits {
                true => self.show()?,
                false => LATE.set(true),
            }
            if let Some(host) = self.host.get().filter(|_| waits) {
                (host.later)();
            }
            Ok(())
        }

        /// XAML tells of a finger over the rows or over a control in a cell.
        fn finger_goes(&self, args: &PointerRoutedEventArgs) -> Result<()> {
            let args = args.cast::<IPointerRoutedEventArgs>()?;
            let point = args.GetCurrentPoint(&self.panel.cast::<UIElement>()?)?;
            let point = point.cast::<IPointerPoint>()?;
            if point.PointerDeviceType()? != PointerDeviceType::Touch {
                return Ok(());
            }
            let at = point.Position()?;
            let touch = Touch {
                id: point.PointerId()?,
                at: (at.x, at.y),
                time: point.Timestamp()?,
            };
            self.finger_moved(touch, Some(&args.Pointer()?))
        }

        /// What the user has scrolled since the last look.
        pub(super) fn hear(&self) -> Result<()> {
            if let Some(heard) = self.scroll.hear()? {
                let mut state = self.state.borrow_mut();
                let to = match heard {
                    Rolled::Start => 0.0,
                    Rolled::End => f64::MAX,
                    Rolled::By(way) => state.offset() + way,
                };
                if state.scroll_to_offset(to) {
                    self.is_stale.set(true);
                }
            }
            if let Some(to) = self.scroll.hear_across()? {
                if self.state.borrow_mut().scroll_sideways_to(to) {
                    self.is_stale.set(true);
                }
            }
            Ok(())
        }

        /// Put the `ScrollViewer` where the rows are. The user may have it in hand:
        /// what is heard next is how far they go from here, and the last of it brings
        /// the two together.
        fn follow(&self) -> Result<()> {
            let (whole, left, top) = {
                let state = self.state.borrow();
                let (width, height) = state.viewport();
                // Columns that only add up to more than that are as wide as the view.
                let wide = match state.max_sideways() > 0.5 {
                    true => state.columns_width(),
                    false => width,
                };
                let whole = (wide, state.content_height().max(height));
                (whole, state.sideways(), state.offset())
            };
            let is_free = !self.scroll.is_moving();
            let (left, top) = (is_free.then_some(left), is_free.then_some(top));
            self.scroll.put_both(whole, left, top)
        }

        /// Show it as it is now, if that is another than before.
        pub(crate) fn show(&self) -> Result<()> {
            // What the user scrolled and nobody has looked at yet counts from what
            // they saw.
            self.hear()?;
            if !self.is_stale.get() {
                return Ok(());
            }
            self.draw()?;
            self.follow()?;
            for_others(self.tell_assistive());
            Ok(())
        }

        fn draw(&self) -> Result<()> {
            let (width, height) = self.size.get();
            let dress = self.dress.borrow().clone();
            let (Some(dress), Some(host)) = (dress, self.host.get()) else {
                return Ok(());
            };
            let measure = &host.measure;
            if !(width > 0.0 && height > 0.0) {
                return Ok(());
            }
            let (hovered, pressed, head) = (self.hovered(), self.pressed(), self.head());
            let (kept, header, rows) = {
                let mut state = self.state.borrow_mut();
                if state.model.is_none() {
                    return Ok(());
                }
                state.hovered = hovered;
                let kept = match &state.look {
                    Some(look) => Kept::App(Face::of(look)),
                    None if self.look.is_table.get() => Kept::Card,
                    None => Kept::Plain,
                };
                let header = plan::header(&state, &dress, head, measure);
                let (is_enabled, is_focused) = (self.is_enabled.get(), self.is_focused.get());
                let rows = plan::rows(&state, &dress, is_enabled, is_focused, pressed, measure);
                state.presented();
                state.dirty = false;
                (kept, header, rows)
            };
            self.is_stale.set(false);
            BLANK.set(rows.blank);
            LATE.set(false);
            DRAWN.set(DRAWN.get() + 1);
            if let Some(me) = self.look.table.get() {
                LAST.set(me.clone());
            }
            let shown = self.face(kept)?;
            let under = f64::from(dress.sizes.header);
            shown.cut.cast::<IRectangleGeometry>()?.SetRect(Rect {
                x: 0.0,
                y: under as f32,
                width: width as f32,
                height: (height - under).max(0.0) as f32,
            })?;
            self.scroll
                .view
                .cast::<IFrameworkElement>()?
                .SetMargin(Thickness {
                    left: 0.0,
                    top: under,
                    right: 0.0,
                    bottom: 0.0,
                })?;
            shown.header.show(header)?;
            shown.rows.show(rows)?;
            self.place_cells(&dress, (width, height))?;
            self.draw_ring()
        }

        /// The ring that the content gave, round the row that has it as the rows are
        /// now: they move between two turns too.
        pub(super) fn draw_ring(&self) -> Result<()> {
            let title = self.head_focus();
            let ring = self.ring.get().and_then(|mut ring| {
                let dress = self.dress.borrow();
                let state = self.state.borrow();
                (ring.frame, ring.radii) = plan::ring(&state, dress.as_ref()?, title, ring.radii);
                Some(ring)
            });
            if self.ring_shown.replace(ring) == ring {
                return Ok(());
            }
            self.strokes.show(&self.over_rows, ring)
        }

        fn face(&self, kept: Kept) -> Result<Rc<Shown>> {
            let now = self.face.borrow().clone();
            let now = match now {
                Some(now) if now.takes(kept) => now,
                before => {
                    let new = Rc::new(Shown::new(kept)?);
                    let parts = self.panel.cast::<IPanel>()?.Children()?;
                    if before.is_some() {
                        parts.RemoveAt(0)?;
                        *self.face.borrow_mut() = None;
                    }
                    parts.InsertAt(0, &new.border.cast::<UIElement>()?)?;
                    *self.face.borrow_mut() = Some(new.clone());
                    new
                }
            };
            now.wear(kept)?;
            Ok(now)
        }
    }

    impl Shown {
        fn new(kept: Kept) -> Result<Self> {
            let text = match kept {
                Kept::Card => CARD,
                _ => PLAIN,
            };
            let border: Border = XamlReader::Load(text)?.cast()?;
            let ui = border.cast::<IUIElement>()?;
            ui.SetIsHitTestVisible(false)?;
            // As in WinUI's own rows: XAML would put a plate behind each text.
            ui.SetHighContrastAdjustment(ElementHighContrastAdjustment::None)?;
            let [rows, header] = layers()?;
            let inside = Canvas::new()?;
            let all = inside.cast::<IPanel>()?.Children()?;
            all.Append(&rows.canvas.cast::<UIElement>()?)?;
            all.Append(&header.canvas.cast::<UIElement>()?)?;
            let cut = RectangleGeometry::new()?;
            rows.canvas.cast::<IUIElement>()?.SetClip(&cut)?;
            border
                .cast::<IBorder>()?
                .SetChild(&inside.cast::<UIElement>()?)?;
            let shown = Self {
                kept: Cell::new(Kept::Plain),
                border,
                rows,
                header,
                cut,
            };
            // The rows are placed from the edge of the table, not of its border.
            if kept == Kept::Card {
                shown.start_at(-1.0)?;
                shown.kept.set(kept);
            }
            Ok(shown)
        }

        /// Whether it can have the look `kept` too.
        fn takes(&self, kept: Kept) -> bool {
            match (self.kept.get(), kept) {
                (Kept::App(_), Kept::App(_)) => true,
                (is, kept) => is == kept,
            }
        }

        fn start_at(&self, at: f32) -> Result<()> {
            let inside = self.border.cast::<IBorder>()?.Child()?;
            inside.cast::<IFrameworkElement>()?.SetMargin(all_round(at))
        }

        fn wear(&self, kept: Kept) -> Result<()> {
            let Kept::App(face) = kept else {
                return Ok(());
            };
            if self.kept.replace(kept) == kept {
                return Ok(());
            }
            let look = self.border.cast::<IBorder>()?;
            look.SetBackground(&brush(face.background)?)?;
            look.SetBorderBrush(&brush(face.border)?)?;
            look.SetBorderThickness(all_round(face.width))?;
            let radii = drawn_radii(CornerRadii::all(face.radius), face.width);
            look.SetCornerRadius(corners(radii))?;
            self.start_at(-face.width)
        }
    }

    impl Parts for Look {
        fn arrange(&self, panel: &UIElementCollection, size: Size) -> Result<()> {
            for part in &**panel {
                part.cast::<IUIElement>()?.Arrange(Rect {
                    x: 0.0,
                    y: 0.0,
                    width: size.width,
                    height: size.height,
                })?;
            }
            Ok(())
        }

        fn role(&self) -> AccessibilityRole {
            match self.is_table.get() {
                true => AccessibilityRole::Table,
                false => AccessibilityRole::List,
            }
        }

        fn is_exposed(&self, _name: &str) -> bool {
            true
        }

        fn is_pressable(&self) -> bool {
            false
        }

        fn is_enabled(&self) -> bool {
            self.is_enabled.get() && (self.usable)()
        }

        fn press(&self) {}

        fn peer(&self, owner: &FrameworkElement) -> Option<Result<AutomationPeer>> {
            Some(assist::of_table(self.table.get()?, owner))
        }
    }
}
