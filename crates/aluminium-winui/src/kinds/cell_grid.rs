//! `CellGrid`: a view of ours. Its rows are drawn as the Win32 backend draws them
//! (`aluminium_windows::cell_rows`), and XAML shows each as a picture, of a pixel for
//! a pixel: after a patch only the rows that it changed are handed over again.
//!
//! **Where the view is** is a line, with the part of it that is above the edge. The
//! core's first line is obeyed, unless the view is on a part of that line, or the user
//! has scrolled and the core has not heard of it yet. Before the core answers with
//! the rows there, the place of those it has not sent is empty.

use std::cell::{Cell, OnceCell, RefCell};
use std::ops::Range;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use aluminium_core::cells::patch::{CellGridState, PatchError, Received};
use aluminium_core::cells::CellText;
use aluminium_core::inspect::CellsSnapshot;
use aluminium_core::protocol::{
    AccessibilityRole, CellMetrics, CellPatch, CursorKind, Event, FontFamily as Family,
    PointerButton, PointerPhase, Prop, Rgba, TextPoint, WidgetId,
};
use aluminium_windows::cell_places::{character_of, lines_between, places_of};
use aluminium_windows::cell_rows::{
    self, blink_period, char_cells, Before, CellRows, Colors, Frame,
};
use aluminium_windows::line::{Edit, Shell, View};
use aluminium_windows::text_ranges::TextLines;
use aluminium_windows::typed::{forget_dead_key, layout_text, take_layout_text, LayoutText};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::WinRT::IBufferByteAccess;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU};
use windows::Win32::UI::WindowsAndMessaging::MSG;
use windows_core::Interface;

use super::pointer::Pointer;
use super::roller::{Rolled, Roller};
use super::{Control, Keys, Made, Read, Tell};
use crate::bindings::*;
use crate::handler;
use crate::xaml::composing::{Document, Writes};
use crate::xaml::cursor;
use crate::xaml::panel::{self, Ends, Go, Parts, Reads, Text, Way};
use crate::xaml::usable::Usable;
use crate::xaml::Result;

/// What a grid asks of what it is in.
pub(crate) trait Around {
    fn shell(&self) -> &Shell;
    /// Its window, as it looks now.
    fn view(&self) -> Option<View>;
    /// The colour that it is on.
    fn behind(&self, view: &View) -> Rgba;
    /// Where it is on the screen, in pixels.
    fn on_screen(&self) -> Option<RECT>;
    /// All of its text, as the core has it.
    fn text(&self) -> Option<Arc<CellText>>;
}

pub struct CellGrid {
    id: WidgetId,
    tell: Tell,
    panel: Panel,
    look: Rc<Look>,
    around: OnceCell<Rc<dyn Around>>,
    scroll: Roller,
    pointer: Rc<Pointer>,
    /// The colour behind the cells, and in it what is drawn, which ends at its edge.
    ground: Canvas,
    cut: RectangleGeometry,
    /// The pictures of the rows.
    rows: Canvas,
    pictures: RefCell<Vec<Picture>>,
    /// An accent that waits for its letter, or what an input method composes.
    marked: Image,
    grounded: Cell<Option<Rgba>>,
    drawing: RefCell<CellRows>,
    state: RefCell<CellGridState>,
    metrics: Cell<Option<CellMetrics>>,
    family: Cell<Family>,
    takes_text: Cell<bool>,
    size: Cell<(f64, f64)>,
    /// The line at the upper edge.
    top: Cell<Option<f64>>,
    /// The user has scrolled, and the core hears of it when its turn comes.
    untold: Cell<bool>,
    has_keyboard: Cell<bool>,
    timer: DispatcherTimer,
    is_lit: Cell<bool>,
    accent: RefCell<Option<String>>,
    /// Where input methods write, from the first time on that it has the keyboard.
    /// `None`: Windows gives no such place.
    document: OnceCell<Option<Document>>,
    composed: RefCell<Option<String>>,
    /// The first half of a character that comes as two presses.
    half: Cell<Option<u16>>,
    /// The core is to be asked for all of it, and for this revision.
    asks: Cell<Option<Option<u64>>>,
    pastes: Cell<usize>,
    warned: Cell<bool>,
    is_new: Cell<bool>,
    /// The cursor or the selection is at another place.
    is_elsewhere: Cell<bool>,
}

/// A row, as it was drawn last.
struct Picture {
    image: Image,
    pixels: WriteableBitmap,
    /// In pixels.
    size: (i32, i32),
    /// The row whose place it has.
    at: Cell<Option<usize>>,
}

struct Look {
    usable: Usable,
    is_enabled: Cell<bool>,
    grid: OnceCell<Weak<CellGrid>>,
}

/// The cells in the window as it is now.
#[derive(Clone, Copy)]
struct Cells {
    /// In pixels: a cell, and where its text sits.
    width: i32,
    height: i32,
    base: i32,
    dpi: u32,
    /// A row, in points.
    row: f64,
}

/// How far the view can go, in lines.
#[derive(Clone, Copy)]
struct Reach {
    first: u64,
    /// The last that can be at the upper edge.
    last: f64,
    /// The height of it all, in points.
    whole: f64,
}

pub fn make(id: WidgetId, tell: Tell) -> Result<Made<CellGrid>> {
    let look = Rc::new(Look {
        usable: tell.usable(),
        is_enabled: Cell::new(true),
        grid: OnceCell::new(),
    });
    let panel = panel::make(look.clone())?;
    let scroll = Roller::new(&tell)?;
    (scroll.view.cast::<IScrollViewer>()?)
        .SetHorizontalScrollBarVisibility(ScrollBarVisibility::Disabled)?;
    let (ground, rows, marked) = (Canvas::new()?, Canvas::new()?, Image::new()?);
    marked.SetStretch(Stretch::Fill)?;
    quiet(&marked.cast()?)?;
    let cut = RectangleGeometry::new()?;
    let ui = ground.cast::<IUIElement>()?;
    ui.SetIsHitTestVisible(false)?;
    ui.SetClip(&cut)?;
    quiet(&ground.cast()?)?;
    let parts = ground.cast::<IPanel>()?.Children()?;
    parts.Append(&rows.cast::<UIElement>()?)?;
    parts.Append(&marked.cast::<UIElement>()?)?;
    cursor::set(&scroll.empty.cast()?, CursorKind::Text)?;
    let parts = panel.cast::<IPanel>()?.Children()?;
    parts.Append(&ground.cast::<UIElement>()?)?;
    parts.Append(&scroll.view.cast::<UIElement>()?)?;
    panel.cast::<IUIElement>()?.SetIsTabStop(true)?;
    let place = look.clone();
    let told = tell.clone().through(move |event| match event {
        Event::Pointer(_) => place.grid()?.pointed(event),
        event => Some(event),
    });
    let pointer = Pointer::new(panel.cast()?, id, told, Box::new(|_, _| true));
    pointer.set_focusable(true)?;
    pointer.leave_fingers(Box::new(|_| true));
    let kind = Rc::new(CellGrid {
        id,
        tell,
        panel,
        look,
        around: OnceCell::new(),
        scroll,
        pointer,
        ground,
        cut,
        rows,
        pictures: RefCell::default(),
        marked,
        grounded: Cell::default(),
        drawing: RefCell::default(),
        state: RefCell::default(),
        metrics: Cell::default(),
        family: Cell::new(Family::Mono),
        takes_text: Cell::default(),
        size: Cell::default(),
        top: Cell::default(),
        untold: Cell::default(),
        has_keyboard: Cell::default(),
        timer: DispatcherTimer::new()?,
        is_lit: Cell::new(true),
        accent: RefCell::default(),
        document: OnceCell::new(),
        composed: RefCell::default(),
        half: Cell::default(),
        asks: Cell::default(),
        pastes: Cell::default(),
        warned: Cell::default(),
        is_new: Cell::default(),
        is_elsewhere: Cell::default(),
    });
    let _ = kind.look.grid.set(Rc::downgrade(&kind));
    let events = kind.listen()?;
    Ok(Made { events, kind })
}

impl Control for CellGrid {
    fn element(&self) -> Result<UIElement> {
        self.panel.cast()
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        match prop {
            Prop::CellMetrics(metrics) => {
                self.metrics.set(Some(metrics));
                self.drawing.borrow_mut().fonts_changed();
            }
            Prop::FontFamily(family) => {
                self.family.set(family);
                self.drawing.borrow_mut().fonts_changed();
            }
            Prop::CellInput(on) => {
                self.takes_text.set(on);
                if !on {
                    self.drop_marked();
                }
            }
            // Of Apple's keyboards.
            Prop::OptionAsMeta(_) => {}
            Prop::PointerEvents(mask) => self.pointer.set_mask(mask)?,
            Prop::Enabled(on) => {
                self.look.is_enabled.set(on);
                self.pointer.set_enabled(on);
                if !on {
                    self.pointer.cancel(false);
                    self.drop_marked();
                }
                self.panel.cast::<IUIElement>()?.SetIsTabStop(on)?;
                self.scroll.view.cast::<IControl>()?.SetIsEnabled(on)?;
            }
            other => return Ok(Some(other)),
        }
        Ok(None)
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

    fn cancel(&self, hidden: bool) {
        self.pointer.cancel(hidden);
        self.drop_marked();
    }

    fn pointer(&self) -> Option<&Pointer> {
        Some(&self.pointer)
    }

    fn keys(&self) -> Option<Keys> {
        Some(Keys {
            takes: self.look.is_enabled.get(),
            click: false,
        })
    }

    fn edit(&self, command: Edit) -> Result<()> {
        if let Some((key, modifiers)) = command.in_cells() {
            let id = self.id;
            (self.tell)(Event::KeyDown { id, key, modifiers });
        }
        Ok(())
    }

    fn is_composing(&self) -> bool {
        self.document().is_some_and(Document::is_composing)
    }

    fn as_cells(&self) -> Option<&CellGrid> {
        Some(self)
    }

    fn read(&self) -> Result<Read> {
        let rows = self.state.borrow().viewport.rows_text();
        Ok(Read {
            text: Some(rows.join("\n")),
            ..Read::default()
        })
    }
}

impl CellGrid {
    fn listen(self: &Rc<Self>) -> Result<Vec<windows_core::EventRevoker>> {
        let scroll = self.scroll.view.cast::<IScrollViewer>()?;
        let me = Rc::downgrade(self);
        let scrolled =
            scroll.ViewChanged(handler!(move |args: ScrollViewerViewChangedEventArgs| {
                if let Some(me) = me.upgrade() {
                    me.scroll.saw(args);
                }
                on(&me, Self::settle);
            }))?;
        // Heard here first: the `ScrollViewer` takes it.
        let me = Rc::downgrade(self);
        let empty = self.scroll.empty.cast::<IUIElement>()?;
        let wheel = empty.PointerWheelChanged(handler!(move || {
            if let Some(me) = me.upgrade() {
                me.scroll.wheel();
            }
        }))?;
        // Before it is there and has a size, nobody can scroll it.
        let me = Rc::downgrade(self);
        let frame = self.scroll.view.cast::<IFrameworkElement>()?;
        let sized = frame.SizeChanged(handler!(move || on(&me, Self::show)))?;
        let me = Rc::downgrade(self);
        let blinks = self.timer.Tick(handler!(move || on(&me, Self::blink)))?;
        Ok(vec![scrolled, wheel, sized, blinks])
    }

    /// For a test driver.
    pub(crate) fn snapshot(&self) -> CellsSnapshot {
        cell_rows::snapshot(&self.state.borrow().viewport)
    }

    pub(crate) fn put_in(&self, around: Rc<dyn Around>) {
        let _ = self.around.set(around);
    }

    // --- what the core says ----------------------------------------------------

    pub(crate) fn receive(&self, patch: &CellPatch) {
        let mut state = self.state.borrow_mut();
        let before = Before::of(&state.viewport);
        match state.receive(patch) {
            Ok(Received::Applied) => {
                let now = &state.viewport;
                self.asks.set(None);
                // What a shift moves keeps its picture.
                let stays = !patch.is_snapshot() && now.size == before.size;
                if let Some(shift) = patch.shift.filter(|_| stays) {
                    let mut pictures = self.pictures.borrow_mut();
                    let rows = usize::from(shift.top)..usize::from(shift.bottom);
                    if let Some(rows) = pictures.get_mut(rows) {
                        let by = usize::from(shift.by.unsigned_abs()).min(rows.len());
                        match shift.by > 0 {
                            true => rows.rotate_left(by),
                            false => rows.rotate_right(by),
                        }
                    }
                }
                (self.drawing.borrow_mut()).invalidate_patch(now, patch, &before);
                let after = Before::of(now);
                let moved = after.caret != before.caret
                    || after.selection != before.selection
                    || after.spans != before.spans;
                self.is_new.set(true);
                self.is_elsewhere.set(self.is_elsewhere.get() || moved);
            }
            Ok(Received::RequestSnapshot { have }) | Err(PatchError::MissingBase { have }) => {
                self.asks.set(Some(have));
            }
            Ok(Received::Ignored) => {}
            Err(PatchError::Invalid(why)) => {
                if !self.warned.replace(true) {
                    let id = self.id;
                    eprintln!(
                        "aluminium-winui: ignoring an invalid cell patch for {id} (a core bug): \
                         {why}"
                    );
                }
            }
        }
    }

    /// The core asks for what the clipboard has.
    pub(crate) fn paste(&self) {
        self.pastes.set(self.pastes.get() + 1);
    }

    /// What it asks of the core, and what it owes it.
    pub(crate) fn owed(&self) -> Vec<Event> {
        let id = self.id;
        let mut owed = Vec::new();
        if let Some(have) = self.asks.take() {
            self.state.borrow_mut().awaiting_snapshot = true;
            owed.push(Event::CellSnapshotRequested { id, have });
        }
        for _ in 0..self.pastes.take() {
            // Behind a dialog there is nothing to paste.
            let around = self.around.get().filter(|_| self.look.is_enabled());
            let text = around.and_then(|around| {
                let owner = around.view()?.hwnd;
                Some(around.shell().clipboard_text(owner))
            });
            let text = text.unwrap_or_default();
            owed.push(Event::CellPaste { id, text });
        }
        owed
    }

    /// The colours, or what is behind it, are others.
    pub(crate) fn restyle(&self) -> Result<()> {
        self.drawing.borrow_mut().dirty_all();
        self.show()
    }

    // --- what shows ------------------------------------------------------------

    fn cells(&self, dpi: u32) -> Option<Cells> {
        let metrics = self.metrics.get()?;
        let scale = dpi as f32 / 96.0;
        let pixels = |points: f32| (points * scale).round() as i32;
        let (width, height) = (pixels(metrics.width), pixels(metrics.height));
        (width > 0 && height > 0).then_some(Cells {
            width,
            height,
            base: pixels(metrics.baseline),
            dpi,
            row: f64::from(height) * 96.0 / f64::from(dpi),
        })
    }

    fn cells_now(&self) -> Option<Cells> {
        self.cells(self.around.get()?.view()?.dpi)
    }

    fn reach(&self, cells: &Cells) -> Option<Reach> {
        let state = self.state.borrow();
        let (v, page) = (&state.viewport, self.size.get().1);
        // One row more than the screen has.
        let screen = f64::from(v.size.1.checked_sub(1)?) * cells.row;
        let (first, end) = (v.history.first_line, v.history.end_line);
        let under = (page - screen).max(0.0);
        let whole = (end.saturating_sub(first) as f64 * cells.row + under).max(page);
        Some(Reach {
            first,
            last: first as f64 + (whole - page) / cells.row,
            whole,
        })
    }

    /// What the user has scrolled since the last look.
    fn hear(&self) -> Result<()> {
        let (Some(rolled), Some(cells)) = (self.scroll.hear()?, self.cells_now()) else {
            return Ok(());
        };
        if let (Some(reach), Some(top)) = (self.reach(&cells), self.top.get()) {
            self.go_to(
                reach,
                match rolled {
                    Rolled::Start => reach.first as f64,
                    Rolled::End => reach.last,
                    Rolled::By(points) => top + points / cells.row,
                },
            );
        }
        Ok(())
    }

    /// Line `to` at the upper edge, or the nearest that can be.
    fn go_to(&self, reach: Reach, to: f64) {
        let to = to.clamp(reach.first as f64, reach.last);
        if self.top.get().is_some_and(|top| (to - top).abs() < 1e-3) {
            return;
        }
        self.top.set(Some(to));
        if !self.untold.replace(true) {
            (self.tell)(Event::CellScrolled {
                id: self.id,
                line: to,
            });
        }
    }

    /// The core hears that it scrolled: where it is by now.
    pub(crate) fn scrolled(&self) -> Option<Event> {
        self.untold.set(false);
        let (id, line) = (self.id, self.top.get()?);
        Some(Event::CellScrolled { id, line })
    }

    /// Scroll for assistive technology, by what `to` makes of the line that is at the
    /// upper edge.
    fn scroll(&self, to: impl FnOnce(f64, Reach) -> f64) -> Result<()> {
        self.hear()?;
        // It ends what the wheel began.
        self.scroll.stop();
        let reach = self.cells_now().and_then(|cells| self.reach(&cells));
        if let (Some(reach), Some(top)) = (reach, self.top.get()) {
            self.go_to(reach, to(top, reach));
        }
        self.show()
    }

    /// Show the grid as it is, in the size that the view has.
    fn show(&self) -> Result<()> {
        let Some(around) = self.around.get() else {
            return Ok(());
        };
        let (Some(view), (width, height)) = (around.view(), self.size.get()) else {
            return Ok(());
        };
        if !(width > 0.0 && height > 0.0) {
            return Ok(());
        }
        let colors = Colors::of(&self.state.borrow().viewport, &view, around.behind(&view));
        if self.grounded.replace(Some(colors.base)) != Some(colors.base) {
            let Rgba { r, g, b, a } = colors.base;
            let brush = SolidColorBrush::CreateInstanceWithColor(Color { a, r, g, b })?;
            let ground = self.ground.cast::<IPanel>()?;
            ground.SetBackground(&brush.cast::<Brush>()?)?;
            // It is under what lets it through.
            self.drawing.borrow_mut().dirty_all();
        }
        self.cut.cast::<IRectangleGeometry>()?.SetRect(Rect {
            x: 0.0,
            y: 0.0,
            width: width as f32,
            height: height as f32,
        })?;
        let Some(cells) = self.cells(view.dpi) else {
            return Ok(());
        };
        let Some(reach) = self.reach(&cells) else {
            return Ok(());
        };
        let asked = self.state.borrow().viewport.top_line;
        // Counted in points and back, a line may be a hair less than itself.
        let on_it = |top: f64| (top + 1e-6).floor() as u64 == asked;
        let stays = (self.top.get()).filter(|top| self.untold.get() || on_it(*top));
        let top = stays.unwrap_or(asked as f64);
        let top = top.clamp(reach.first as f64, reach.last);
        self.top.set(Some(top));
        let in_hand = self.scroll.is_moving() && stays.is_some();
        let down = (top - reach.first as f64) * cells.row;
        (self.scroll).put((width, reach.whole), (!in_hand).then_some(down))?;
        self.blink_or_not()?;
        self.draw(around.shell(), &cells, &colors, top)?;
        if let Some(document) = self.document() {
            document.moved();
        }
        let (text, moved) = (self.is_new.take(), self.is_elsewhere.take());
        panel::tell_text(&self.panel.cast()?, text, moved);
        Ok(())
    }

    fn draw(&self, shell: &Shell, cells: &Cells, colors: &Colors, top: f64) -> Result<()> {
        let Some(metrics) = self.metrics.get() else {
            return Ok(());
        };
        let composed = self.composed.borrow().clone();
        let marked = composed.or_else(|| self.accent.borrow().clone());
        let frame = |focused, blink_on| Frame {
            cw: cells.width,
            ch: cells.height,
            base: cells.base,
            dpi: cells.dpi,
            focused,
            blink_on,
        };
        let now = frame(self.has_keyboard.get(), self.is_lit.get());
        let font = (metrics.font_size, self.family.get());
        // Nothing of XAML's is called with any of it borrowed.
        let (drawn, mark, size, cursor, first) = {
            let (state, mut drawing) = (self.state.borrow(), self.drawing.borrow_mut());
            let v = &state.viewport;
            if v.size.0 == 0 {
                return Ok(());
            }
            let drawn = drawing.draw(shell, v, font, &now, colors, marked.is_some());
            let drawn: Vec<_> = (drawn.into_iter())
                .filter_map(|row| Some((usize::from(row), drawing.pixels(row)?.1)))
                .collect();
            let mark =
                (marked.as_ref()).and_then(|text| drawing.marked(text, &frame(true, true), colors));
            let size = (i32::from(v.size.0) * cells.width, usize::from(v.size.1));
            (drawn, mark, size, v.cursor, v.top_line)
        };
        let points = |pixels: f64| pixels * 96.0 / f64::from(cells.dpi);
        let scale = points(1.0);
        self.have_pictures(size, cells)?;
        for (row, pixels) in drawn {
            if let Some(picture) = self.pictures.borrow().get(row) {
                fill(&picture.pixels, picture.size, &pixels)?;
            }
        }
        for (row, picture) in self.pictures.borrow().iter().enumerate() {
            if picture.at.replace(Some(row)) != Some(row) {
                Canvas::SetTop(&picture.image.cast::<UIElement>()?, row as f64 * cells.row)?;
            }
        }
        // On a pixel, or the text would be blurred.
        let y = ((first as f64 - top) * cells.row / scale).round() * scale;
        Canvas::SetTop(&self.rows.cast::<UIElement>()?, y)?;
        let Some(((wide, pixels), cursor)) = mark.zip(cursor) else {
            return self.marked.SetSource(None);
        };
        let picture = bitmap(wide, cells.height)?;
        fill(&picture, (wide, cells.height), &pixels)?;
        self.marked.SetSource(&picture.cast::<ImageSource>()?)?;
        let element = self.marked.cast::<UIElement>()?;
        let sized = self.marked.cast::<IFrameworkElement>()?;
        sized.SetWidth(points(wide.into()))?;
        sized.SetHeight(cells.row)?;
        Canvas::SetLeft(
            &element,
            points(f64::from(i32::from(cursor.column) * cells.width)),
        )?;
        Canvas::SetTop(&element, y + f64::from(cursor.row) * cells.row)
    }

    /// A picture for each of the rows, of their size.
    fn have_pictures(&self, (width, rows): (i32, usize), cells: &Cells) -> Result<()> {
        let size = (width, cells.height);
        {
            let pictures = self.pictures.borrow();
            if pictures.len() == rows && pictures.iter().all(|picture| picture.size == size) {
                return Ok(());
            }
        }
        // They are drawn again too, all of them: the cells or their number changed.
        let list = self.rows.cast::<IPanel>()?.Children()?;
        list.Clear()?;
        let mut pictures = Vec::with_capacity(rows);
        for _ in 0..rows {
            let (image, pixels) = (Image::new()?, bitmap(size.0, size.1)?);
            image.SetStretch(Stretch::Fill)?;
            // The text is the grid's.
            quiet(&image.cast()?)?;
            image.SetSource(&pixels.cast::<ImageSource>()?)?;
            let sized = image.cast::<IFrameworkElement>()?;
            sized.SetWidth(f64::from(width) * 96.0 / f64::from(cells.dpi))?;
            sized.SetHeight(cells.row)?;
            list.Append(&image.cast::<UIElement>()?)?;
            pictures.push(Picture {
                image,
                pixels,
                size,
                at: Cell::new(None),
            });
        }
        self.pictures.replace(pictures);
        Ok(())
    }

    // --- the keyboard ----------------------------------------------------------

    /// Whether it has the keyboard now.
    pub(crate) fn has_focus(&self, has: bool) -> Result<()> {
        self.have_document(has && self.takes_text.get() && self.look.is_enabled());
        if self.has_keyboard.replace(has) == has {
            return Ok(());
        }
        if !has {
            self.drop_marked();
        }
        self.is_lit.set(true);
        self.show()
    }

    fn document(&self) -> Option<&Document> {
        self.document.get()?.as_ref()
    }

    /// Whether input methods write into it now. XAML and Windows move the text focus
    /// too, so each turn sees to it.
    fn have_document(&self, has: bool) {
        if !has {
            if let Some(document) = self.document() {
                document.leave();
            }
            return;
        }
        let document = self.document.get_or_init(|| {
            let grid: Weak<dyn Writes> = self.look.grid.get()?.clone();
            let document = Document::new(grid);
            if let Err(why) = &document {
                let id = self.id;
                eprintln!("aluminium-winui: no input method in cell grid {id}: {why}");
            }
            document.ok()
        });
        if let Some(document) = document {
            // Refused, the next turn asks again.
            let _ = document.take_focus();
        }
    }

    /// Nobody gets what waits at the cursor.
    fn drop_marked(&self) {
        if let Some(document) = self.document() {
            document.cancel();
        }
        self.drop_accent(true);
    }

    fn blink_or_not(&self) -> Result<()> {
        let blinks = self.state.borrow().viewport.cursor.is_some_and(|c| c.blink);
        let blinks = blinks && self.has_keyboard.get();
        if blinks == self.timer.IsEnabled()? {
            return Ok(());
        }
        if blinks {
            // In units of 100 ns.
            let duration = i64::from(blink_period()) * 10_000;
            self.timer
                .SetInterval(windows_time::TimeSpan { duration })?;
            return self.timer.Start();
        }
        self.light(true);
        self.timer.Stop()
    }

    fn light(&self, lit: bool) {
        if self.is_lit.replace(lit) != lit {
            (self.drawing.borrow_mut()).dirty_cursor(&self.state.borrow().viewport);
        }
    }

    fn blink(&self) -> Result<()> {
        let held = (self.around.get()).is_some_and(|around| around.shell().timers_held());
        self.light(held || !self.is_lit.get());
        self.show()
    }

    /// A key goes down while it has the keyboard. Whether that is text, which it
    /// takes: the key is used then. `is_named`: the core has a name for the key.
    pub(crate) fn types(&self, msg: &MSG, is_named: bool) -> bool {
        let takes = self.takes_text.get() && self.look.is_enabled();
        if !takes || self.is_composing() {
            return false;
        }
        // SAFETY: a plain query of this thread's keyboard.
        let down = |key: u16| unsafe { GetKeyState(i32::from(key)) } < 0;
        // One alone is for a shortcut; the two together are AltGr.
        let found = match down(VK_CONTROL.0) == down(VK_MENU.0) {
            true => layout_text(msg),
            false => LayoutText::None,
        };
        // What no one types and the core has no name for does nothing to the view.
        if is_named || !matches!(found, LayoutText::None) {
            self.stop_wheel();
        }
        let id = self.id;
        match found {
            LayoutText::Dead(_) => {
                if let LayoutText::Dead(text) = take_layout_text(msg) {
                    let caret = text.chars().count() as u32;
                    self.accent.replace(Some(text.clone()));
                    (self.tell)(Event::CellComposition { id, text, caret });
                    self.see_marked();
                }
                true
            }
            LayoutText::Half(unit) => {
                take_layout_text(msg);
                let Some(first) = self.half.take() else {
                    self.half.set(Some(unit));
                    return true;
                };
                if let Ok(text) = String::from_utf16(&[first, unit]) {
                    (self.tell)(Event::CellText { id, text });
                }
                true
            }
            LayoutText::Text(text) if !text.chars().any(char::is_control) => {
                if let LayoutText::Text(text) = take_layout_text(msg) {
                    (self.tell)(Event::CellText { id, text });
                }
                self.end_accent(true);
                true
            }
            _ => {
                // Shift alone may be for the letter.
                if is_named {
                    self.drop_accent(true);
                }
                false
            }
        }
    }

    /// The core brings the view back when the user types: the rest of what the wheel
    /// began would take it away again.
    fn stop_wheel(&self) {
        // Refused, it is heard at the next look.
        let _ = self.hear();
        self.scroll.stop();
    }

    /// The accent goes, and no letter gets it.
    fn drop_accent(&self, tells: bool) {
        if self.accent.borrow().is_some() {
            forget_dead_key();
            self.end_accent(tells);
        }
    }

    fn end_accent(&self, tells: bool) {
        if self.accent.take().is_none() {
            return;
        }
        if tells {
            (self.tell)(Event::CellComposition {
                id: self.id,
                text: String::new(),
                caret: 0,
            });
        }
        self.see_marked();
    }

    fn see_marked(&self) {
        // It is over the cursor.
        (self.drawing.borrow_mut()).dirty_cursor(&self.state.borrow().viewport);
        // Refused, the next change shows it.
        let _ = self.show();
    }

    // --- the pointer -----------------------------------------------------------

    /// What the core is told of the pointer: from the upper edge of its first line.
    /// The right button only brings the focus, and a menu if there is one.
    fn pointed(&self, event: Event) -> Option<Event> {
        let Event::Pointer(mut event) = event else {
            return Some(event);
        };
        if event.phase == PointerPhase::Down && event.button != Some(PointerButton::Primary) {
            // Refused, the focus stays where it is.
            let ui = self.panel.cast::<IUIElement>();
            let _ = ui.and_then(|ui| ui.Focus(FocusState::Pointer));
        }
        if event.button == Some(PointerButton::Secondary) {
            return None;
        }
        if let (Some(cells), Some(top)) = (self.cells_now(), self.top.get()) {
            let first = self.state.borrow().viewport.top_line;
            event.y += ((top - first as f64) * cells.row) as f32;
        }
        Some(Event::Pointer(event))
    }

    /// The lines of a page: one that was whole stays in view.
    fn page(&self, cells: &Cells) -> f64 {
        (self.size.get().1 / cells.row - 1.0).floor().max(1.0)
    }
}

impl Writes for CellGrid {
    fn compose(&self, text: &str, caret: usize) {
        // It takes the place of an accent.
        self.accent.take();
        let now = (!text.is_empty()).then(|| text.to_owned());
        self.composed.replace(now);
        (self.tell)(Event::CellComposition {
            id: self.id,
            text: text.into(),
            caret: caret as u32,
        });
        self.see_marked();
    }

    fn commit(&self, text: &str) {
        self.stop_wheel();
        let (id, text) = (self.id, text.into());
        (self.tell)(Event::CellText { id, text });
    }

    fn place(&self, characters: Range<usize>) -> Option<RECT> {
        let (whole, cells, top) = (self.whole()?, self.cells_now()?, self.top.get()?);
        let (cursor, first, columns) = {
            let state = self.state.borrow();
            let v = &state.viewport;
            (v.cursor, v.top_line, i32::from(v.size.0))
        };
        let (row, column) = cursor.map_or((0, 0), |cursor| (cursor.row, cursor.column));
        let composed = self.composed.borrow();
        let after = |characters: usize| {
            let text = composed.as_deref().unwrap_or_default().chars();
            let cells = text.take(characters).map(|c| i32::from(char_cells(c)));
            i32::from(column) + cells.sum::<i32>()
        };
        // One cell at least, and in the grid.
        let from = after(characters.start).min(columns - 1).max(0);
        let to = after(characters.end).min(columns).max(from + 1);
        let down = (first as f64 + f64::from(row) - top) * f64::from(cells.height);
        let lowest = (whole.bottom - cells.height).max(whole.top);
        let y = (whole.top + down.round() as i32).clamp(whole.top, lowest);
        Some(RECT {
            left: whole.left + from * cells.width,
            top: y,
            right: whole.left + to * cells.width,
            bottom: y + cells.height,
        })
    }

    fn whole(&self) -> Option<RECT> {
        self.around.get()?.on_screen()
    }

    fn window(&self) -> Option<HWND> {
        Some(self.around.get()?.view()?.hwnd)
    }
}

impl Reads for CellGrid {
    fn with(&self, what: &mut dyn FnMut(&Text<'_>)) {
        let text = self.around.get().and_then(|around| around.text());
        let text = text.unwrap_or_default();
        let lines: &dyn TextLines = &text;
        what(&Text::new(lines));
    }

    fn in_view(&self) -> Ends {
        let rows = self
            .cells_now()
            .map_or(1.0, |cells| (self.size.get().1 / cells.row).ceil().max(1.0));
        let first = self.top.get().unwrap_or_default().floor() as u64;
        let mut ends = (TextPoint::new(first, 0), TextPoint::new(first, 0));
        self.with(&mut |text| ends = lines_between(text, first, first + rows as u64 - 1));
        ends
    }

    fn at(&self, point: Point) -> Result<TextPoint> {
        let (Some(cells), Some(top)) = (self.cells_now(), self.top.get()) else {
            return Ok(TextPoint::new(0, 0));
        };
        let line = (top + f64::from(point.y) / cells.row).floor().max(0.0) as u64;
        let column = f64::from(cells.width) * 96.0 / f64::from(cells.dpi);
        let column = (f64::from(point.x) / column).max(0.0) as u16;
        let state = self.state.borrow();
        let v = &state.viewport;
        let row = line.checked_sub(v.top_line);
        let character = row
            .filter(|row| *row < u64::from(v.size.1))
            .map_or(column.into(), |row| character_of(v, row as u16, column));
        Ok(TextPoint::new(line, character))
    }

    fn places(&self, ends: Ends) -> Result<Vec<Rect>> {
        let (Some(cells), Some(top)) = (self.cells_now(), self.top.get()) else {
            return Ok(Vec::new());
        };
        let (width, height) = self.size.get();
        let mut found = Vec::new();
        self.with(&mut |text| {
            let v = &self.state.borrow().viewport;
            let column = f64::from(cells.width) * 96.0 / f64::from(cells.dpi);
            for place in places_of(v, text, text.ordered(ends)) {
                let y = (v.top_line as f64 + f64::from(place.row) - top) * cells.row;
                let (from, to) = (y.max(0.0), (y + cells.row).min(height));
                let x = |at: u16| (f64::from(at) * column).min(width);
                if from < to {
                    found.push(Rect {
                        x: x(place.columns.start) as f32,
                        y: from as f32,
                        width: (x(place.columns.end) - x(place.columns.start)) as f32,
                        height: (to - from) as f32,
                    });
                }
            }
        });
        Ok(found)
    }

    /// The core selects, and shows it.
    fn select(&self, ends: Ends) -> Result<()> {
        let id = self.id;
        let mut ordered = ends;
        self.with(&mut |text| {
            let (from, to) = text.ordered(ends);
            ordered = (text.point_at(from), text.point_at(to));
        });
        let (start, end) = ordered;
        (self.tell)(Event::CellSelectRequested { id, start, end });
        Ok(())
    }

    fn bring(&self, (from, to): Ends, to_top: bool) -> Result<()> {
        let rows = self.cells_now().map_or(1.0, |c| self.size.get().1 / c.row);
        self.scroll(|_, _| match to_top {
            true => from.line as f64,
            false => to.line as f64 + 1.0 - rows,
        })
    }

    fn ways(&self) -> Result<[Way; 2]> {
        let (width, height) = self.size.get();
        let across = Way {
            at: 0.0,
            end: 0.0,
            page: width,
        };
        let down = self.cells_now().and_then(|cells| {
            let (reach, top) = (self.reach(&cells)?, self.top.get()?);
            Some(Way {
                at: top - reach.first as f64,
                end: reach.last - reach.first as f64,
                page: height / cells.row,
            })
        });
        Ok([across, down.unwrap_or(across)])
    }

    fn go(&self, _across: Go, down: Go) -> Result<()> {
        let page = self.cells_now().map_or(1.0, |cells| self.page(&cells));
        match down {
            Go::Stay => Ok(()),
            Go::By { page: whole, back } => {
                let by = if whole { page } else { 1.0 };
                self.scroll(|top, _| if back { top - by } else { top + by })
            }
            Go::To(part) => self.scroll(|_, reach| {
                let first = reach.first as f64;
                first + (reach.last - first) * part
            }),
        }
    }

    fn is_enabled(&self) -> bool {
        self.look.is_enabled()
    }

    fn element(&self) -> Result<UIElement> {
        self.panel.cast()
    }
}

impl Drop for CellGrid {
    fn drop(&mut self) {
        let _ = self.timer.Stop();
    }
}

/// Assistive technology passes `part` over.
fn quiet(part: &DependencyObject) -> Result<()> {
    AutomationProperties::SetAccessibilityView(part, AccessibilityView::Raw)
}

fn bitmap(width: i32, height: i32) -> Result<WriteableBitmap> {
    WriteableBitmap::CreateInstanceWithDimensions(width, height)
}

/// Hand `pixels` over, four bytes for each of them, to a picture of this size.
fn fill(bitmap: &WriteableBitmap, (width, height): (i32, i32), pixels: &[u8]) -> Result<()> {
    let buffer = bitmap.PixelBuffer()?;
    let room = width as usize * height as usize * 4;
    let raw = buffer.as_raw();
    // SAFETY: a COM object that lives until the end of this function; of its bytes no
    // more are written than it has.
    let filled = unsafe {
        use windows::core::Interface;
        windows::core::IUnknown::from_raw_borrowed(&raw)
            .ok_or_else(windows::core::Error::empty)
            .and_then(|buffer| buffer.cast::<IBufferByteAccess>()?.Buffer())
            .map(|to| std::ptr::copy_nonoverlapping(pixels.as_ptr(), to, pixels.len().min(room)))
    };
    filled.map_err(|error| windows_core::HRESULT(error.code().0))?;
    bitmap.Invalidate()
}

/// Do `act` for a handler, unless the view is being changed just now. Refused, the
/// next change shows it.
fn on(me: &Weak<CellGrid>, act: impl FnOnce(&CellGrid) -> Result<()>) {
    if let Some(me) = me.upgrade().filter(|me| !me.scroll.is_busy()) {
        let _ = act(&me);
    }
}

impl Look {
    fn grid(&self) -> Option<Rc<CellGrid>> {
        self.grid.get()?.upgrade()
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
        AccessibilityRole::Terminal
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
        let grid = self.grid()?;
        Some(grid)
    }
}
