//! The test driver's table hooks on AppKit: readbacks of what a table
//! holds and draws, and where the driver's real input goes (`driver.rs`
//! delivers it through `-[NSApplication sendEvent:]`).

use aluminium_core::inspect::{PresentedFrame, TableRowSnapshot, TableSelectionSnapshot};
use aluminium_core::protocol::{WidgetId, WindowId};

use objc2::rc::Retained;
use objc2::DefinedClass;
use objc2_app_kit::{NSAccessibility, NSView};
use objc2_foundation::{NSInteger, NSPoint};

use super::super::app::Shared;
use super::view::{AluCellText, AluCellView, AluTableView};
use super::Inner;

fn missing(id: WidgetId) -> String {
    format!("widget {} is not a table", id.0)
}

fn view_of(shared: &Shared, id: WidgetId) -> Result<Retained<AluTableView>, String> {
    shared.table_view(id).ok_or_else(|| missing(id))
}

fn read<T>(shared: &Shared, id: WidgetId, f: impl FnOnce(&Inner) -> T) -> Result<T, String> {
    let view = view_of(shared, id)?;
    let inner = view
        .ivars()
        .inner
        .try_borrow()
        .map_err(|_| format!("table {} is busy", id.0))?;
    Ok(f(&inner))
}

pub(in super::super) fn rows(
    shared: &Shared,
    id: WidgetId,
) -> Result<Vec<TableRowSnapshot>, String> {
    read(shared, id, |t| t.state.snapshot_rows())
}

pub(in super::super) fn selection(
    shared: &Shared,
    id: WidgetId,
) -> Result<TableSelectionSnapshot, String> {
    read(shared, id, |t| {
        TableSelectionSnapshot::new(t.state.revision, t.state.selection.clone(), t.state.lead)
    })
}

pub(in super::super) fn rows_in_view(shared: &Shared, id: WidgetId) -> Result<Vec<u32>, String> {
    read(shared, id, |t| t.state.rows_in_view())
}

/// The texts of row `index` of table `id` that show and offer the press of the
/// row, in the columns' order.
pub(in super::super) fn pressed_texts(
    shared: &Shared,
    id: WidgetId,
    index: u32,
) -> Result<Vec<Retained<AluCellText>>, String> {
    let view = view_of(shared, id)?;
    let cells = (0..view.numberOfColumns()).filter_map(|column| {
        let cell = view.viewAtColumn_row_makeIfNecessary(column, index as NSInteger, false)?;
        cell.downcast::<AluCellView>().ok()
    });
    let texts = cells.flat_map(|cell| {
        let ivars = cell.ivars();
        [ivars.title.clone(), ivars.detail.clone()]
    });
    let press = objc2::sel!(accessibilityPerformPress);
    let offers = |text: &Retained<AluCellText>| {
        // SAFETY: any selector may be asked about.
        !text.isHidden() && unsafe { text.isAccessibilitySelectorAllowed(press) }
    };
    Ok(texts.filter(offers).collect())
}

pub(in super::super) fn presented(
    shared: &Shared,
    id: WidgetId,
) -> Result<Vec<PresentedFrame>, String> {
    let view = view_of(shared, id)?;
    let mut inner = view
        .ivars()
        .inner
        .try_borrow_mut()
        .map_err(|_| format!("table {} is busy", id.0))?;
    Ok(inner.state.take_frames())
}

/// The placeholders shown in the viewport since the table was made, as
/// read back from AppKit's cell views when each frame was presented.
pub(in super::super) fn misses(shared: &Shared, id: WidgetId) -> Result<u64, String> {
    read(shared, id, |t| t.state.misses)
}

/// The placeholders AppKit built since the table was made, in view or not
/// (it prepares rows around the viewport, which the row step has not asked
/// for yet).
pub(in super::super) fn prepared_misses(shared: &Shared, id: WidgetId) -> Result<u64, String> {
    let view = view_of(shared, id)?;
    Ok(view.ivars().misses.get())
}

/// The window of table `id` and the point of row `index`'s middle, a
/// little in from its leading edge (clear of a hosted view), in the root
/// view's coordinates from its top-left corner, as the driver's pointer
/// takes them; `Err` when the row is not in view.
pub(in super::super) fn row_point(
    shared: &Shared,
    id: WidgetId,
    index: u32,
) -> Result<(WindowId, f32, f32), String> {
    let view = view_of(shared, id)?;
    let count = view.ivars().count.get();
    if index >= count {
        return Err(format!("table {} has {count} rows, not row {index}", id.0));
    }
    let in_view = rows_in_view(shared, id)?;
    if !in_view.contains(&index) {
        return Err(format!("row {index} of table {} is not in view", id.0));
    }
    let rect = view.rectOfRow(index as NSInteger);
    let visible = view.visibleRect();
    let header = view.headerView().map_or(0.0, |h| h.frame().size.height);
    let top = rect.origin.y.max(visible.origin.y + header);
    let bottom = (rect.origin.y + rect.size.height).min(visible.origin.y + visible.size.height);
    let point = NSPoint::new(rect.origin.x + 12.0, (top + bottom) / 2.0);
    let native = view
        .window()
        .ok_or_else(|| format!("table {} is in no window", id.0))?;
    let st = shared.state.borrow();
    let (window, root) = st
        .windows
        .iter()
        .find(|(_, e)| std::ptr::eq::<objc2_app_kit::NSWindow>(&*e.window, &*native))
        .map(|(w, e)| (*w, e.root.clone()))
        .ok_or_else(|| format!("table {}'s window is not the app's", id.0))?;
    drop(st);
    let root: Retained<NSView> = root.into_super();
    let at = root.convertPoint_fromView(point, Some(&view));
    let (x, y) = super::super::context_menu::top_left_point(&root, at);
    Ok((window, x, y))
}

/// Table `id`'s window and the middle of its rows' viewport, as
/// [`row_point`] gives a point.
pub(in super::super) fn middle(
    shared: &Shared,
    id: WidgetId,
) -> Result<(WindowId, f32, f32), String> {
    let view = view_of(shared, id)?;
    let visible = view.visibleRect();
    let header = view.headerView().map_or(0.0, |h| h.frame().size.height);
    let point = NSPoint::new(
        visible.origin.x + visible.size.width / 2.0,
        visible.origin.y + header + (visible.size.height - header) / 2.0,
    );
    let native = view
        .window()
        .ok_or_else(|| format!("table {} is in no window", id.0))?;
    let st = shared.state.borrow();
    let (window, root) = st
        .windows
        .iter()
        .find(|(_, e)| std::ptr::eq::<objc2_app_kit::NSWindow>(&*e.window, &*native))
        .map(|(w, e)| (*w, e.root.clone()))
        .ok_or_else(|| format!("table {}'s window is not the app's", id.0))?;
    drop(st);
    let root: Retained<NSView> = root.into_super();
    let at = root.convertPoint_fromView(point, Some(&view));
    let (x, y) = super::super::context_menu::top_left_point(&root, at);
    Ok((window, x, y))
}

/// Whether row `top` is at table `id`'s top edge (or the table is as far
/// as it goes toward it), and how far the model's offset still is from
/// it: positive is down.
pub(in super::super) fn distance_to(
    shared: &Shared,
    id: WidgetId,
    top: u32,
) -> Result<(bool, f64), String> {
    read(shared, id, |t| {
        let offset = t.state.offset();
        let target = t.state.top_of(top).min(t.state.max_offset());
        let there = t.state.rows_in_view().first() == Some(&top) && (offset - target).abs() < 0.5
            || (offset - target).abs() < 0.01;
        (there, target - offset)
    })
}

/// How far the first row's top is below the viewport's top edge while the
/// table is scrolled to the top (AppKit's style's padding), else 0.
fn top_slack(shared: &Shared, id: WidgetId) -> Result<f64, String> {
    let view = view_of(shared, id)?;
    if view.ivars().count.get() == 0 {
        return Ok(0.0);
    }
    let header = view.headerView().map_or(0.0, |h| h.frame().size.height);
    let top = view.visibleRect().origin.y + header;
    Ok((view.rectOfRow(0).origin.y - top).max(0.0))
}

/// How long the driver lets a click or a scroll settle.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(250);

/// The most a single wheel event scrolls, points: within the event's
/// 32-bit delta, so a jump across a million rows (28 million points) is one
/// event, as Win32's driver sends one (a cap of a million points made it 14
/// events and 14 frames, which the timing counted as the table's).
const MOST_PER_EVENT: f64 = 1_000_000_000.0;

impl super::super::driver::MacosTestDriver {
    /// How many placeholders table `id` showed in its viewport since it
    /// was made, read back from AppKit's views as each frame was presented.
    pub fn table_misses(&self, id: WidgetId) -> Result<u64, String> {
        misses(&self.shared, id)
    }

    /// How many placeholders AppKit built for table `id`, in view or in
    /// the rows it prepares around the viewport.
    pub fn table_prepared_misses(&self, id: WidgetId) -> Result<u64, String> {
        prepared_misses(&self.shared, id)
    }

    /// Wheel events with pixel deltas (a trackpad's, which AppKit never
    /// animates), at the middle of table `id`'s rows, until row `top` is at
    /// its top edge: as many as the distance needs, since AppKit's
    /// estimate of rows it has not measured moves the target as it scrolls.
    pub(in super::super) fn scroll_table_by_wheel(
        &mut self,
        id: WidgetId,
        top: u32,
    ) -> Result<(), String> {
        use aluminium_core::inspect::BackendTestDriver;
        // A window just shown can drop the first event or two.
        let mut stuck = 0;
        for _ in 0..64 {
            let (there, distance) = distance_to(&self.shared, id, top)?;
            if there {
                return Ok(());
            }
            let (window, x, y) = middle(&self.shared, id)?;
            // At the top, AppKit's style may put the rows a little below
            // the header (`.inset`: 5 points), which the model counts as
            // offset 0: scrolling down, that slack is scrolled first.
            let slack = if distance > 0.0 {
                top_slack(&self.shared, id)?
            } else {
                0.0
            };
            // A positive delta scrolls toward the start.
            let before = distance;
            let pixels = -(distance + slack).clamp(-MOST_PER_EVENT, MOST_PER_EVENT);
            self.wheel_pixels(window, (x, y), pixels)?;
            self.pump(SETTLE);
            let (_, after) = distance_to(&self.shared, id, top)?;
            if (after - before).abs() < 0.01 {
                stuck += 1;
                if stuck == 3 {
                    break;
                }
            }
        }
        if distance_to(&self.shared, id, top)?.0 {
            return Ok(());
        }
        let shown = rows_in_view(&self.shared, id)?;
        Err(format!(
            "table {} did not scroll to row {top}: it shows {shown:?}",
            id.0
        ))
    }

    /// One wheel event of `pixels` points (positive: toward the start) at
    /// `(x, y)` in `window`'s root view, top-left origin, delivered through
    /// the window's `sendEvent:` to the view its hit test finds there.
    pub(in super::super) fn wheel_pixels(
        &mut self,
        window: WindowId,
        (x, y): (f32, f32),
        pixels: f64,
    ) -> Result<(), String> {
        use objc2_core_graphics::{CGEvent, CGEventField, CGScrollEventUnit};
        let native = self
            .window(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        let root: Retained<NSView> = match self.shared.state.borrow().windows.get(&window) {
            Some(entry) => entry.root.clone().into_super(),
            None => native.contentView().ok_or("no content view")?,
        };
        let at =
            root.convertPoint_toView(super::super::context_menu::view_point(&root, x, y), None);
        // CoreGraphics counts from the top of the screen with the menu bar.
        let screen = objc2_app_kit::NSScreen::screens(self.mtm)
            .firstObject()
            .ok_or("no screen")?
            .frame()
            .size
            .height;
        let delta = pixels
            .round()
            .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
        let event =
            CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 1, delta, 0, 0)
                .ok_or("no scroll event")?;
        // A trackpad's: continuous, its points as they are (a wheel's
        // pixels are accelerated, so a scroll to a row would overshoot).
        CGEvent::set_integer_value_field(
            Some(&event),
            CGEventField::ScrollWheelEventIsContinuous,
            1,
        );
        CGEvent::set_integer_value_field(
            Some(&event),
            CGEventField::ScrollWheelEventPointDeltaAxis1,
            i64::from(delta),
        );
        // As `MacosTestDriver::wheel` does: an `NSEvent` made from a
        // `CGEvent` has no window, so its location is the one on the
        // screen, and the window's hit test takes that for its own.
        CGEvent::set_location(Some(&event), NSPoint::new(at.x, screen - at.y));
        let event =
            objc2_app_kit::NSEvent::eventWithCGEvent(&event).ok_or("no NSEvent for the scroll")?;
        native.sendEvent(&event);
        Ok(())
    }

    /// Activate the app and make `window` key, as the user's click on it
    /// would: a click in a window that is not key only activates it (a
    /// table does not take the first mouse), and on a busy machine another
    /// app may take the focus just then, so it tries again.
    fn make_key_for_click(&mut self, window: WindowId) -> Result<(), String> {
        use aluminium_core::inspect::BackendTestDriver;
        let native = self
            .window(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        let app = objc2_app_kit::NSApplication::sharedApplication(self.mtm);
        for _ in 0..5 {
            if native.isKeyWindow() && app.isActive() {
                return Ok(());
            }
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
            native.makeKeyAndOrderFront(None);
            self.pump(SETTLE);
        }
        if native.isKeyWindow() {
            Ok(())
        } else {
            Err(format!("window {} could not become key", window.0))
        }
    }

    /// The texts of row `index` of table `id` that assistive technology can
    /// press the row by.
    pub fn table_presses(&self, id: WidgetId, index: u32) -> Result<Vec<String>, String> {
        let texts = pressed_texts(&self.shared, id, index)?;
        Ok(texts.iter().map(|t| t.stringValue().to_string()).collect())
    }

    /// Press row `index` of table `id` by the first text of it that offers
    /// that, as assistive technology does.
    pub(in super::super) fn press_row(&mut self, id: WidgetId, index: u32) -> Result<(), String> {
        use aluminium_core::inspect::BackendTestDriver;
        let texts = pressed_texts(&self.shared, id, index)?;
        let text = texts.first();
        let text = text.ok_or_else(|| format!("row {index} of table {id} offers no press"))?;
        let taken = text.accessibilityPerformPress();
        self.pump(SETTLE);
        match taken {
            true => Ok(()),
            false => Err(format!("table {id} refused the press of row {index}")),
        }
    }

    /// A press and a release on row `index` of table `id`, with
    /// `modifiers`, through `-[NSApplication sendEvent:]`.
    pub(in super::super) fn click_row(
        &mut self,
        id: WidgetId,
        index: u32,
        modifiers: aluminium_core::protocol::Modifiers,
    ) -> Result<(), String> {
        use aluminium_core::inspect::BackendTestDriver;
        use aluminium_core::protocol::PointerButton;
        let (window, x, y) = row_point(&self.shared, id, index)?;
        self.make_key_for_click(window)?;
        self.pointer_down_with(window, x, y, PointerButton::Primary, modifiers, 1)?;
        self.pointer_up(window, x, y, PointerButton::Primary)?;
        self.pump(SETTLE);
        Ok(())
    }
}
