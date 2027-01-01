//! `LogView`: a view of ours that draws only the rows that show. None of
//! WinUI's text controls adds a line to ten thousand in the time of a frame.
//!
//! From back to front there are:
//!
//! - the face, with the looks of a text field;
//! - the rows, in a canvas that does not scroll: each is placed from the top of the
//!   **view**. From the top of the text, a place in a log of a million lines would
//!   be a number in which XAML has no single pixels any more;
//! - WinUI's `ScrollViewer`, for the wheel, a finger, and the bars. What it scrolls
//!   is empty, and has the size of the text.
//!
//! **Where the view is** is what the lines know (`log_lines.rs`), and the
//! `ScrollViewer` follows: after each change it is put to the place that the text has
//! by then. What the user scrolls comes the other way, as the distance from where it
//! was last: so it counts from the text that they see, also when lines are added
//! or cut while they scroll.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{
    AccessibilityRole, CornerRadii, CursorKind, FontFamily as Family, PointerButton, Prop,
    TextPoint,
};
use aluminium_windows::line::Edit;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows_core::Interface;

use super::drawn_text::{Blocks, Font, Marks, Piece};
use super::label::{give, item};
use super::log_lines::selecting::{Hit, Step, Unit};
use super::log_lines::Lines;
use super::outline::Clicks;
use super::pointer::limits;
use super::ring::{Ring, Strokes};
use super::{Control, Made, Read, Tell};
use crate::bindings::*;
use crate::handler;
use crate::xaml::cursor;
use crate::xaml::panel::{self, Ends, Go, Parts, Reads, Text, Way};
use crate::xaml::text::BODY;
use crate::xaml::usable::Usable;
use crate::xaml::Result;

/// A text field's, at rest.
const FACE: &str = r#"<Border xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" Background="{ThemeResource TextControlBackground}" BorderBrush="{ThemeResource TextControlBorderBrush}" BorderThickness="1" CornerRadius="{ThemeResource ControlCornerRadius}"/>"#;

/// What the pointer finds though nothing is there to see.
const CLEAR: Color = Color {
    a: 0,
    r: 0,
    g: 0,
    b: 0,
};

/// Between the edge and the text: a text field's, and more where a bar may come over
/// it.
const LEFT: f64 = 11.0;
const TOP: f64 = 6.0;
const BAR: f64 = 14.0;
/// From one step to the next while a drag scrolls.
const AGAIN: windows_time::TimeSpan = windows_time::TimeSpan { duration: 500_000 };
/// `ControlCornerRadius`, as its face has.
const CORNER: f32 = 4.0;

/// A row is drawn from a multiple of this many columns on, so that its text is not
/// another one for each column that is scrolled sideways.
const PART: f32 = 64.0;

/// The places of the `ScrollViewer` are no more exact than this, in points.
const NEAR: f64 = 1.0;

pub struct LogView {
    panel: Panel,
    look: Rc<Look>,
    scroll: ScrollViewer,
    /// What is scrolled.
    empty: Canvas,
    /// The rows in view: what marks the selected text, the text, and the part of it
    /// that is selected.
    rows: Canvas,
    marks: Marks,
    blocks: Blocks,
    chosen: Blocks,
    ring: Strokes,
    /// Cuts the rows that are in view in part.
    cut: RectangleGeometry,
    font: RefCell<Option<Rc<Font>>>,
    font_size: Cell<f64>,
    lines: RefCell<Lines>,
    wrap: Cell<bool>,
    size: Cell<(f64, f64)>,
    /// The size of what is scrolled.
    whole: Cell<(f64, f64)>,
    /// Where the `ScrollViewer` was when it was last looked at.
    at: Cell<f64>,
    /// Where it was sent, and did not go at once.
    sent: Cell<Option<f64>>,
    /// The end of its way, as it was when the user began to scroll.
    end: Cell<f64>,
    /// The user is scrolling.
    is_moving: Cell<bool>,
    clicks: Cell<Clicks>,
    /// The pointer that selects, with a button down, and where it is.
    held: Cell<Option<(u32, Point)>>,
    /// Scrolls while it is held past an edge.
    timer: DispatcherTimer,
    /// Its own, which it offers as long as it is enabled.
    menu: OnceCell<FlyoutBase>,
    /// The app has a menu for it, which the content shows: its own does not come.
    has_menu: Cell<bool>,
    /// We change the view now: what XAML says of it is nothing the user did.
    is_busy: Cell<bool>,
    /// The text is another than assistive technology was told of.
    is_new: Cell<bool>,
    /// What is selected, as far as it was told.
    told: Cell<Option<Ends>>,
}

struct Look {
    usable: Usable,
    is_enabled: Cell<bool>,
    view: OnceCell<Weak<LogView>>,
}

/// It tells nothing.
pub fn make(tell: Tell) -> Result<Made<LogView>> {
    let look = Rc::new(Look {
        usable: tell.usable(),
        is_enabled: Cell::new(true),
        view: OnceCell::new(),
    });
    let panel = panel::make(look.clone())?;
    let scroll = tell.control::<ScrollViewer>()?;
    let empty = Canvas::new()?;
    let rows = Canvas::new()?;
    let marks = Marks::new("TextControlSelectionHighlightColor")?;
    let blocks = Blocks::new(None)?;
    let chosen = Blocks::new(Some("TextOnAccentFillColorSelectedTextBrush"))?;
    let parts = rows.cast::<IPanel>()?.Children()?;
    for canvas in [&marks.canvas, &blocks.canvas, &chosen.canvas] {
        parts.Append(&canvas.cast::<UIElement>()?)?;
    }
    let cut = RectangleGeometry::new()?;
    let clear: Brush = SolidColorBrush::CreateInstanceWithColor(CLEAR)?.cast()?;
    empty.cast::<IPanel>()?.SetBackground(&clear)?;
    let place = empty.cast::<IFrameworkElement>()?;
    place.SetHorizontalAlignment(HorizontalAlignment::Left)?;
    place.SetVerticalAlignment(VerticalAlignment::Top)?;
    // The panel has the focus and the name; this is a part of it.
    let ui = scroll.cast::<IUIElement>()?;
    ui.SetIsTabStop(false)?;
    let object = scroll.cast::<DependencyObject>()?;
    AutomationProperties::SetAccessibilityView(&object, AccessibilityView::Raw)?;
    scroll
        .cast::<IScrollViewer>()?
        .SetVerticalScrollBarVisibility(ScrollBarVisibility::Auto)?;
    scroll.cast::<IContentControl>()?.SetContent(&empty)?;
    let ui = rows.cast::<IUIElement>()?;
    ui.SetIsHitTestVisible(false)?;
    ui.SetClip(&cut)?;
    cursor::set(&empty.cast()?, CursorKind::Text)?;
    let timer = DispatcherTimer::new()?;
    timer.SetInterval(AGAIN)?;
    let parts = panel.cast::<IPanel>()?.Children()?;
    parts.Append(&XamlReader::Load(FACE)?.cast::<UIElement>()?)?;
    parts.Append(&rows.cast::<UIElement>()?)?;
    parts.Append(&scroll.cast::<UIElement>()?)?;
    let kind = Rc::new(LogView {
        panel,
        look,
        scroll,
        empty,
        rows,
        marks,
        blocks,
        chosen,
        ring: Strokes::default(),
        cut,
        font: RefCell::default(),
        font_size: Cell::new(BODY.into()),
        lines: RefCell::default(),
        wrap: Cell::new(true),
        size: Cell::default(),
        whole: Cell::default(),
        at: Cell::default(),
        sent: Cell::default(),
        end: Cell::default(),
        is_moving: Cell::default(),
        clicks: Cell::default(),
        held: Cell::default(),
        timer,
        menu: OnceCell::new(),
        has_menu: Cell::new(false),
        is_busy: Cell::default(),
        is_new: Cell::default(),
        told: Cell::default(),
    });
    let _ = kind.look.view.set(Rc::downgrade(&kind));
    kind.show_bars()?;
    let ui = kind.panel.cast::<IUIElement>()?;
    ui.SetIsTabStop(true)?;
    let mut events = kind.listen()?;
    events.extend(kind.offer_menu()?);
    Ok(Made { events, kind })
}

impl Control for LogView {
    fn element(&self) -> Result<UIElement> {
        self.panel.cast()
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        match prop {
            Prop::Text(text) => {
                self.lines.borrow_mut().replace(&text);
                self.is_new.set(true);
            }
            Prop::MaxLines(max) => {
                self.lines.borrow_mut().set_max(max);
                self.is_new.set(true);
            }
            Prop::FollowTail(on) => self.lines.borrow_mut().set_follow_tail(on),
            Prop::Wrap(wrap) => {
                self.wrap.set(wrap);
                self.show_bars()?;
            }
            Prop::FontSize(size) => {
                self.font_size.set(size.into());
                self.font.take();
            }
            Prop::Enabled(on) => {
                self.look.is_enabled.set(on);
                if !on {
                    self.leave_off()?;
                }
                self.show_menu()?;
                self.panel.cast::<IUIElement>()?.SetIsTabStop(on)?;
                self.scroll.cast::<IControl>()?.SetIsEnabled(on)?;
                // As XAML's own text is when nothing can be done with it.
                let canvas = self.rows.cast::<IUIElement>()?;
                canvas.SetOpacity(if on { 1.0 } else { 0.4 })?;
            }
            // To show it is the content's.
            Prop::ContextMenu(on) => {
                self.has_menu.set(on);
                self.show_menu()?;
                return Ok(Some(prop));
            }
            // It has no other.
            Prop::FontFamily(Family::Mono | Family::System) => {}
            other => return Ok(Some(other)),
        }
        Ok(None)
    }

    fn append(&self, text: &str) {
        self.lines.borrow_mut().append(text);
        self.is_new.set(true);
    }

    fn framed(&self) -> Result<()> {
        let element = self.panel.cast::<IFrameworkElement>()?;
        self.size.set((element.Width()?, element.Height()?));
        Ok(())
    }

    fn settle(&self) -> Result<()> {
        self.hear()?;
        self.show()
    }

    fn ring(&self, ring: Option<Ring>) -> Result<()> {
        // The core knows no corners of its.
        let ring = ring.map(|ring| Ring {
            radii: CornerRadii::all(CORNER),
            ..ring
        });
        self.ring.show(&self.panel, ring)
    }

    fn edit(&self, command: Edit) -> Result<()> {
        match command {
            Edit::Copy => self.copy(),
            Edit::SelectAll => return self.select_all(),
            _ => {}
        }
        Ok(())
    }

    fn read(&self) -> Result<Read> {
        Ok(Read {
            text: Some(self.lines.borrow().text()),
            ..Read::default()
        })
    }
}

impl LogView {
    fn listen(self: &Rc<Self>) -> Result<Vec<windows_core::EventRevoker>> {
        let scroll = self.scroll.cast::<IScrollViewer>()?;
        let me = Rc::downgrade(self);
        let scrolled =
            scroll.ViewChanged(handler!(move |args: ScrollViewerViewChangedEventArgs| {
                let moving = args.IsIntermediate().unwrap_or(false);
                if let Some(me) = me.upgrade() {
                    me.is_moving.set(moving);
                }
                on(&me, |me| {
                    me.hear()?;
                    me.show()
                });
            }))?;
        // Before it is there and has a size, nobody can scroll it.
        let me = Rc::downgrade(self);
        let frame = self.scroll.cast::<IFrameworkElement>()?;
        let sized = frame.SizeChanged(handler!(move || on(&me, Self::show)))?;
        let ui = self.panel.cast::<IUIElement>()?;
        let me = Rc::downgrade(self);
        let keys = ui.KeyDown(handler!(move |args: KeyRoutedEventArgs| {
            on(&me, |me| match me.key(args.Key()?)? {
                true => args.SetHandled(true),
                false => Ok(()),
            });
        }))?;
        let ui = self.empty.cast::<IUIElement>()?;
        macro_rules! pointer {
            ($event:ident, $method:ident) => {{
                let me = Rc::downgrade(self);
                ui.$event(handler!(move |args: PointerRoutedEventArgs| {
                    on(&me, |me| me.$method(args));
                }))?
            }};
        }
        let me = Rc::downgrade(self);
        let again = self.timer.Tick(handler!(move || on(&me, Self::pull)))?;
        Ok(vec![
            scrolled,
            sized,
            keys,
            pointer!(PointerPressed, pressed),
            pointer!(PointerMoved, moved),
            pointer!(PointerReleased, released),
            pointer!(PointerCanceled, released),
            pointer!(PointerCaptureLost, released),
            again,
        ])
    }

    /// The bar for the end of long lines, if they are not wrapped.
    fn show_bars(&self) -> Result<()> {
        let scroll = self.scroll.cast::<IScrollViewer>()?;
        let (bar, mode) = match self.wrap.get() {
            true => (ScrollBarVisibility::Disabled, ScrollMode::Disabled),
            false => (ScrollBarVisibility::Auto, ScrollMode::Auto),
        };
        scroll.SetHorizontalScrollBarVisibility(bar)?;
        scroll.SetHorizontalScrollMode(mode)
    }

    fn font(&self) -> Result<Rc<Font>> {
        if let Some(font) = &*self.font.borrow() {
            return Ok(font.clone());
        }
        let font = Rc::new(Font::new(self.font_size.get())?);
        self.blocks.dress(&font)?;
        self.chosen.dress(&font)?;
        self.lines.borrow_mut().forget_widths();
        *self.font.borrow_mut() = Some(font.clone());
        Ok(font)
    }

    /// What the user has scrolled since the last look.
    fn hear(&self) -> Result<()> {
        let scroll = self.scroll.cast::<IScrollViewer>()?;
        let (now, was) = (scroll.VerticalOffset()?, self.at.get());
        if self.sent.get().is_some_and(|to| (to - now).abs() <= NEAR) {
            self.sent.set(None);
            self.at.set(now);
            return Ok(());
        }
        if (now - was).abs() < 0.1 {
            return Ok(());
        }
        self.at.set(now);
        let end = scroll.ScrollableHeight()?;
        // Lines that came while they were on the way down do not keep them from the
        // end, as long as it is near.
        let was_end = self.end.get() - NEAR;
        let at_end =
            now >= end - NEAR || (now >= was_end && end - now <= scroll.ViewportHeight()?);
        if !self.is_moving.get() {
            self.end.set(end);
        }
        let font = self.font()?;
        let mut lines = self.lines.borrow_mut();
        // Its ends are those of the text, also if it is not where the text is.
        if now <= NEAR && now < was {
            lines.scroll_to(0.0);
        } else if at_end && now > was {
            lines.scroll_to(f64::MAX);
        } else {
            lines.scroll_by((now - was) / font.height, |cluster| {
                columns_of(&font, cluster)
            });
        }
        Ok(())
    }

    /// Show the lines as they are, in the size that the view has.
    fn show(&self) -> Result<()> {
        let (width, height) = self.size.get();
        if !(width > 0.0 && height > 0.0) {
            return Ok(());
        }
        let font = self.font()?;
        let (wrap, room) = (self.wrap.get(), (width - LEFT - BAR).max(font.width));
        let (whole, top, under) = {
            let mut lines = self.lines.borrow_mut();
            let columns = wrap.then_some((room / font.width) as u32);
            let mut under = TOP;
            let mut wide = 0.0;
            // With a bar at the bottom there is less room, in which there may be
            // other lines.
            for _ in 0..2 {
                let page = (height - TOP - under).max(0.0) / font.height;
                lines.resize(columns, page);
                lines.settle(|cluster| columns_of(&font, cluster));
                if !wrap {
                    wide = f64::from(lines.columns()) * font.width;
                }
                if wide <= room {
                    break;
                }
                under = BAR;
            }
            let high = lines.rows() as f64 * font.height + TOP + under;
            let whole = ((wide + LEFT + BAR).max(width), high.max(height));
            // The user has it in hand: what is heard next is how far they go from
            // here, and the last of it brings the two together.
            let stays = self.is_moving.get() && !lines.follows();
            let top = (!stays).then(|| lines.top() * font.height);
            (whole, top, under)
        };
        self.scroll_to(whole, top)?;
        self.cut.cast::<IRectangleGeometry>()?.SetRect(Rect {
            x: 1.0,
            y: TOP as f32,
            width: (width - 2.0).max(0.0) as f32,
            height: (height - TOP - under).max(0.0) as f32,
        })?;
        self.draw(&font, width)?;
        // Once for all lines that came at once.
        let now = self.lines.borrow().selection();
        let selected = self.told.replace(now) != now;
        panel::tell_text(&self.panel.cast()?, self.is_new.take(), selected)
    }

    /// Put the `ScrollViewer` where the text is.
    fn scroll_to(&self, whole: (f64, f64), top: Option<f64>) -> Result<()> {
        let resized = self.whole.replace(whole) != whole;
        if !resized && top.is_none_or(|top| (top - self.at.get()).abs() <= NEAR) {
            return Ok(());
        }
        if self.is_busy.replace(true) {
            return Ok(());
        }
        let done = self.scroll_now(whole, top, resized);
        self.is_busy.set(false);
        done
    }

    fn scroll_now(&self, whole: (f64, f64), top: Option<f64>, resized: bool) -> Result<()> {
        let scroll = self.scroll.cast::<IScrollViewer>()?;
        let ui = self.scroll.cast::<IUIElement>()?;
        if resized {
            let empty = self.empty.cast::<IFrameworkElement>()?;
            empty.SetWidth(whole.0)?;
            empty.SetHeight(whole.1)?;
            ui.UpdateLayout()?;
        }
        let now = scroll.VerticalOffset()?;
        if let Some(top) = top.filter(|top| (now - top).abs() > NEAR) {
            scroll.ChangeViewWithOptionalAnimation(None, Some(top), None, true)?;
            ui.UpdateLayout()?;
        }
        let now = scroll.VerticalOffset()?;
        self.at.set(now);
        if !self.is_moving.get() {
            self.end.set(scroll.ScrollableHeight()?);
        }
        self.sent.set(top.filter(|top| (now - top).abs() > NEAR));
        Ok(())
    }

    fn draw(&self, font: &Font, width: f64) -> Result<()> {
        let left = match self.wrap.get() {
            true => 0.0,
            false => self.scroll.cast::<IScrollViewer>()?.HorizontalOffset()?,
        };
        let from = (((left - LEFT) / font.width) as f32 / PART)
            .floor()
            .max(0.0)
            * PART;
        let to = from + ((width / font.width) as f32 / PART).ceil() * PART + PART;
        let (pieces, chosen, marks) = {
            let lines = self.lines.borrow();
            let (top, (first, rows)) = (lines.top(), lines.view());
            let (mut pieces, mut chosen, mut marks) = (Vec::new(), Vec::new(), Vec::new());
            for (n, row) in rows.iter().enumerate() {
                let y = TOP + ((first + n as u64) as f64 - top) * font.height;
                let x = |column: f32| LEFT - left + f64::from(column) * font.width;
                for (i, part) in lines.drawn(row, from..to).into_iter().enumerate() {
                    let list = if part.chosen {
                        &mut chosen
                    } else {
                        &mut pieces
                    };
                    list.push(Piece {
                        key: (row.line, row.bytes.start, i),
                        at: (x(part.column), y),
                        text: part.text,
                    });
                }
                if let Some(marked) = lines.marked(row) {
                    let (from, to) = (marked.start.max(from), marked.end.min(to));
                    if from < to {
                        marks.push((x(from), y, x(to) - x(from), font.height));
                    }
                }
            }
            (pieces, chosen, marks)
        };
        self.marks.show(marks)?;
        self.blocks.show(font, pieces)?;
        self.chosen.show(font, chosen)
    }

    /// Whether the key is one of its own.
    fn key(&self, key: VirtualKey) -> Result<bool> {
        if !self.look.is_enabled() {
            return Ok(false);
        }
        // SAFETY: a plain query of this thread's keyboard.
        let down = |key: u16| unsafe { GetKeyState(i32::from(key)) } < 0;
        if down(VK_MENU.0) {
            return Ok(false);
        }
        let control = down(VK_CONTROL.0);
        if down(VK_SHIFT.0) {
            return match step(key, control) {
                Some(step) => self.extend(step).map(|()| true),
                None => Ok(false),
            };
        }
        match key {
            VirtualKey::A if control => return self.select_all().map(|()| true),
            VirtualKey::C | VirtualKey::Insert if control => {
                self.copy();
                return Ok(true);
            }
            _ => {}
        }
        let scroll = self.scroll.cast::<IScrollViewer>()?;
        let font = self.font()?;
        let page = self.rows_of_page();
        let rows = match key {
            VirtualKey::Up if !control => -1.0,
            VirtualKey::Down if !control => 1.0,
            VirtualKey::PageUp if !control => -page,
            VirtualKey::PageDown if !control => page,
            VirtualKey::Home => f64::NEG_INFINITY,
            VirtualKey::End => f64::INFINITY,
            VirtualKey::Left | VirtualKey::Right if !control && !self.wrap.get() => {
                let by = font.width * if key == VirtualKey::Left { -8.0 } else { 8.0 };
                self.go_sideways(scroll.HorizontalOffset()? + by)?;
                self.show()?;
                return Ok(true);
            }
            _ => return Ok(false),
        };
        // Nothing to scroll: it may be in a view that has.
        if scroll.ScrollableHeight()? <= 0.0 {
            return Ok(false);
        }
        self.go_down(rows)?;
        Ok(true)
    }

    /// Scroll by `rows`, or to an end.
    fn go_down(&self, rows: f64) -> Result<()> {
        let font = self.font()?;
        self.hear()?;
        // It ends what the wheel began.
        self.is_moving.set(false);
        {
            let mut lines = self.lines.borrow_mut();
            match rows.is_finite() {
                true => lines.scroll_by(rows, |cluster| columns_of(&font, cluster)),
                false => lines.scroll_to(rows),
            }
        }
        self.show()
    }

    /// The rows of a page: one that was whole stays in view.
    fn rows_of_page(&self) -> f64 {
        (self.lines.borrow().page() - 1.0).floor().max(1.0)
    }

    fn go_sideways(&self, to: f64) -> Result<()> {
        let scroll = self.scroll.cast::<IScrollViewer>()?;
        let to = to.clamp(0.0, scroll.ScrollableWidth()?);
        scroll.ChangeViewWithOptionalAnimation(Some(to), None, None, true)?;
        // Else the next step goes on from where this one did.
        self.scroll.cast::<IUIElement>()?.UpdateLayout()
    }

    // --- the selection --------------------------------------------------------

    /// With the left button or a pen it selects. A finger scrolls.
    fn pressed(&self, args: &PointerRoutedEventArgs) -> Result<()> {
        if !self.look.is_enabled() {
            return Ok(());
        }
        // Refused, the focus stays where it is.
        let _ = self.panel.cast::<IUIElement>()?.Focus(FocusState::Pointer);
        let events = args.cast::<IPointerRoutedEventArgs>()?;
        let point = events.GetCurrentPoint(&self.panel)?;
        let point = point.cast::<IPointerPoint>()?;
        let kind = (point.Properties()?)
            .cast::<IPointerPointProperties>()?
            .PointerUpdateKind()?;
        if point.PointerDeviceType()? == PointerDeviceType::Touch
            || kind != PointerUpdateKind::LeftButtonPressed
            || self.held.get().is_some()
        {
            return Ok(());
        }
        let ui = self.empty.cast::<IUIElement>()?;
        // Nothing would tell of its end without the capture.
        if !ui.CapturePointer(&events.Pointer()?)? {
            return Ok(());
        }
        let at = point.Position()?;
        self.held.set(Some((point.PointerId()?, at)));
        let mut clicks = self.clicks.get();
        let (time, place) = (point.Timestamp()?, (at.x, at.y));
        let count = clicks.press(time, place, PointerButton::Primary, limits());
        self.clicks.set(clicks);
        let unit = match count {
            1 => Unit::Character,
            2 => Unit::Word,
            _ => Unit::Line,
        };
        let shift = events.KeyModifiers()?.0 & VirtualKeyModifiers::Shift.0 != 0;
        self.hear()?;
        let hit = self.hit(at)?;
        (self.lines.borrow_mut()).press(hit, unit, shift && count == 1);
        self.show()
    }

    fn moved(&self, args: &PointerRoutedEventArgs) -> Result<()> {
        let events = args.cast::<IPointerRoutedEventArgs>()?;
        let point = events.GetCurrentPoint(&self.panel)?;
        let point = point.cast::<IPointerPoint>()?;
        let id = point.PointerId()?;
        if self.held.get().is_none_or(|(held, _)| held != id) {
            return Ok(());
        }
        // A dialog came over the window.
        if !self.look.is_enabled() {
            return self.let_go();
        }
        let down = point.Properties()?.cast::<IPointerPointProperties>()?;
        // While another button is down, its release comes as a move.
        if !down.IsLeftButtonPressed()? {
            return self.let_go();
        }
        let at = point.Position()?;
        self.held.set(Some((id, at)));
        match self.past_edge(at) {
            (0.0, 0.0) => self.timer.Stop()?,
            _ if !self.timer.IsEnabled()? => self.timer.Start()?,
            _ => {}
        }
        self.drag(at)
    }

    fn released(&self, args: &PointerRoutedEventArgs) -> Result<()> {
        let id = args
            .cast::<IPointerRoutedEventArgs>()?
            .Pointer()?
            .PointerId()?;
        match self.held.get().is_some_and(|(held, _)| held == id) {
            true => self.let_go(),
            false => Ok(()),
        }
    }

    /// Nobody can use it any more: what the user is in the middle of ends.
    fn leave_off(&self) -> Result<()> {
        if let Some(menu) = self.menu.get() {
            menu.cast::<IFlyoutBase>()?.Hide()?;
        }
        match self.held.get() {
            Some(_) => self.let_go(),
            None => Ok(()),
        }
    }

    /// The press is over, and a log that followed goes on with it.
    fn let_go(&self) -> Result<()> {
        self.held.set(None);
        let stopped = self.timer.Stop();
        let released = (self.empty.cast::<IUIElement>()?).ReleasePointerCaptures();
        self.lines.borrow_mut().release();
        self.show()?;
        stopped.and(released)
    }

    fn drag(&self, at: Point) -> Result<()> {
        let hit = self.hit(at)?;
        self.lines.borrow_mut().drag(hit);
        self.show()
    }

    /// The pointer is held past an edge: the farther, the faster.
    fn pull(&self) -> Result<()> {
        let Some((_, at)) = self.held.get() else {
            return self.timer.Stop();
        };
        // A dialog came over the window.
        if !self.look.is_enabled() {
            return self.let_go();
        }
        let font = self.font()?;
        let (x, y) = self.past_edge(at);
        let speed = |past: f64, one: f64| past.signum() * (past.abs() / one).ceil();
        self.hear()?;
        if y != 0.0 {
            let rows = speed(y, font.height);
            (self.lines.borrow_mut()).scroll_by(rows, |cluster| columns_of(&font, cluster));
        }
        if x != 0.0 && !self.wrap.get() {
            let now = self.scroll.cast::<IScrollViewer>()?.HorizontalOffset()?;
            self.go_sideways(now + speed(x, font.width) * font.width)?;
        }
        self.show()?;
        self.drag(at)
    }

    /// How far `at` is beside the text, and above or below it.
    fn past_edge(&self, at: Point) -> (f64, f64) {
        let (width, height) = self.size.get();
        let past = |at: f64, from: f64, to: f64| (at - from).min(0.0) + (at - to).max(0.0);
        (
            past(at.x.into(), 0.0, width),
            past(at.y.into(), TOP, height - TOP),
        )
    }

    fn hit(&self, at: Point) -> Result<Hit> {
        let font = self.font()?;
        let left = self.scroll.cast::<IScrollViewer>()?.HorizontalOffset()?;
        let column = (f64::from(at.x) - LEFT + left) / font.width;
        let down = (f64::from(at.y) - TOP) / font.height;
        let lines = self.lines.borrow();
        // Past an edge, what is at the edge.
        let down = down.min(lines.page() - 0.5).max(0.0);
        Ok(lines.hit(down, column as f32))
    }

    fn extend(&self, step: Step) -> Result<()> {
        self.hear()?;
        self.is_moving.set(false);
        self.lines.borrow_mut().extend(step);
        self.show()?;
        let column = self.lines.borrow().head_column();
        column.map_or(Ok(()), |column| self.bring_column(column))
    }

    /// Scroll sideways, no further than to have `column` in view.
    fn bring_column(&self, column: f32) -> Result<()> {
        if self.wrap.get() {
            return Ok(());
        }
        let font = self.font()?;
        let (now, x) = (
            self.scroll.cast::<IScrollViewer>()?.HorizontalOffset()?,
            f64::from(column) * font.width,
        );
        let room = self.size.get().0 - LEFT - BAR;
        let to = now.clamp((x - room).min(x), x);
        if to != now {
            self.go_sideways(to)?;
            self.show()?;
        }
        Ok(())
    }

    fn select_all(&self) -> Result<()> {
        if !self.look.is_enabled() {
            return Ok(());
        }
        self.lines.borrow_mut().select_all();
        self.show()
    }

    /// Without a selection the clipboard keeps what it has.
    fn copy(&self) {
        if !self.look.is_enabled() {
            return;
        }
        let text = self.lines.borrow().selected_text();
        if let Some(text) = text {
            give(&text);
        }
    }

    /// Its own menu, or none: the app has one for it, or nobody can use the log.
    fn show_menu(&self) -> Result<()> {
        let comes = self.look.is_enabled.get() && !self.has_menu.get();
        let menu = self.menu.get().filter(|_| comes);
        self.panel.cast::<IUIElement>()?.SetContextFlyout(menu)
    }

    /// Copy and Select All, as a text has them.
    fn offer_menu(self: &Rc<Self>) -> Result<[windows_core::EventRevoker; 3]> {
        let menu = MenuFlyout::new()?;
        let me = Rc::downgrade(self);
        let (copy, copying) = item(StandardUICommandKind::Copy, move || {
            if let Some(me) = me.upgrade() {
                me.copy();
            }
        })?;
        let me = Rc::downgrade(self);
        let (all, choosing) = item(StandardUICommandKind::SelectAll, move || {
            on(&me, Self::select_all);
        })?;
        for item in [&copy, &all] {
            menu.Items()?.Append(&item.cast::<MenuFlyoutItemBase>()?)?;
        }
        let me = Rc::downgrade(self);
        let copy = copy.cast::<IUIElement>()?;
        let opening = menu.cast::<FlyoutBase>()?.Opening(handler!(move || {
            let some = (me.upgrade()).is_some_and(|me| me.lines.borrow().selection().is_some());
            let _ = copy.SetVisibility(match some {
                true => Visibility::Visible,
                false => Visibility::Collapsed,
            });
        }))?;
        let menu = menu.cast::<FlyoutBase>()?;
        let _ = self.menu.set(menu);
        self.show_menu()?;
        Ok([copying, choosing, opening])
    }
}

impl Reads for LogView {
    fn with(&self, what: &mut dyn FnMut(&Text<'_>)) {
        what(&Text::new(&*self.lines.borrow()));
    }

    fn in_view(&self) -> Ends {
        self.lines.borrow().seen()
    }

    fn at(&self, point: Point) -> Result<TextPoint> {
        Ok(self.hit(point)?.on)
    }

    fn places(&self, ends: Ends) -> Result<Vec<Rect>> {
        let (font, (width, height)) = (self.font()?, self.size.get());
        let left = self.scroll.cast::<IScrollViewer>()?.HorizontalOffset()?;
        let lines = self.lines.borrow();
        let bottom = (TOP + lines.page() * font.height).min(height);
        let place = |(row, columns): (f64, std::ops::Range<f32>)| {
            let x = |column: f32| LEFT - left + f64::from(column) * font.width;
            let y = TOP + row * font.height;
            let (from, to) = (x(columns.start).max(0.0), x(columns.end).min(width));
            let (top, under) = (y.max(TOP), (y + font.height).min(bottom));
            (from < to && top < under).then_some(Rect {
                x: from as f32,
                y: top as f32,
                width: (to - from) as f32,
                height: (under - top) as f32,
            })
        };
        Ok(lines.places(ends).into_iter().filter_map(place).collect())
    }

    fn select(&self, (from, to): Ends) -> Result<()> {
        self.lines.borrow_mut().select(from, to);
        self.show()
    }

    fn bring(&self, (from, to): Ends, to_top: bool) -> Result<()> {
        self.hear()?;
        self.is_moving.set(false);
        let point = if to_top { from } else { to };
        let column = self.lines.borrow_mut().show(point, to_top);
        self.show()?;
        self.bring_column(column)
    }

    fn ways(&self) -> Result<[Way; 2]> {
        let scroll = self.scroll.cast::<IScrollViewer>()?;
        let across = Way {
            at: scroll.HorizontalOffset()?,
            end: match self.wrap.get() {
                true => 0.0,
                false => scroll.ScrollableWidth()?,
            },
            page: scroll.ViewportWidth()?,
        };
        let lines = self.lines.borrow();
        let down = Way {
            at: lines.top(),
            end: lines.most(),
            page: lines.page(),
        };
        Ok([across, down])
    }

    fn go(&self, across: Go, down: Go) -> Result<()> {
        let [side, _] = self.ways()?;
        let by = |back: bool, by: f64| if back { -by } else { by };
        match down {
            Go::Stay => {}
            Go::By { page, back } => {
                let rows = if page { self.rows_of_page() } else { 1.0 };
                self.go_down(by(back, rows))?;
            }
            Go::To(part) => {
                self.hear()?;
                self.is_moving.set(false);
                {
                    let mut lines = self.lines.borrow_mut();
                    let top = lines.most() * part;
                    lines.scroll_to(top);
                }
                self.show()?;
            }
        }
        let to = match across {
            Go::Stay => return Ok(()),
            Go::By { page: true, back } => side.at + by(back, side.page),
            Go::By { page: false, back } => side.at + by(back, self.font()?.width * 8.0),
            Go::To(part) => side.end * part,
        };
        self.go_sideways(to)?;
        self.show()
    }

    fn is_enabled(&self) -> bool {
        self.look.is_enabled()
    }

    fn element(&self) -> Result<UIElement> {
        self.panel.cast()
    }
}

impl Drop for LogView {
    fn drop(&mut self) {
        let _ = self.timer.Stop();
    }
}

/// Where Shift with `key` moves the end of the selection.
fn step(key: VirtualKey, control: bool) -> Option<Step> {
    Some(match (key, control) {
        (VirtualKey::Left, false) => Step::Left,
        (VirtualKey::Right, false) => Step::Right,
        (VirtualKey::Left, true) => Step::WordLeft,
        (VirtualKey::Right, true) => Step::WordRight,
        (VirtualKey::Up, false) => Step::Up,
        (VirtualKey::Down, false) => Step::Down,
        (VirtualKey::PageUp, false) => Step::PageUp,
        (VirtualKey::PageDown, false) => Step::PageDown,
        (VirtualKey::Home, false) => Step::RowStart,
        (VirtualKey::End, false) => Step::RowEnd,
        (VirtualKey::Home, true) => Step::Start,
        (VirtualKey::End, true) => Step::End,
        _ => return None,
    })
}

/// For the lines, which ask with themselves borrowed: the ruler tells nobody.
/// Refused, a character has one column.
fn columns_of(font: &Font, cluster: &str) -> f32 {
    font.columns(cluster).unwrap_or(1.0)
}

/// Do `act` for a handler, unless the view is being changed just now. Refused, the
/// next change shows it.
fn on(me: &Weak<LogView>, act: impl FnOnce(&LogView) -> Result<()>) {
    if let Some(me) = me.upgrade().filter(|me| !me.is_busy.get()) {
        let _ = act(&me);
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
        AccessibilityRole::Log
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

    fn reads(&self) -> Option<Rc<dyn Reads>> {
        let view = self.view.get()?.upgrade()?;
        Some(view)
    }
}
