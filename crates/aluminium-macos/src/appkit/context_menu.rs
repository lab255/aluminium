//! Context menus: asking for one, and showing the app's.
//!
//! **Asking.** A secondary click or Control-click in a window
//! ([`Shared::context_click`], called from `AluWindow`'s `sendEvent:`)
//! looks for the widget it should ask for: from the view under the
//! pointer up through its ancestors, the first widget with
//! `Prop::ContextMenu(true)`, as AppKit passes an unhandled
//! `rightMouseDown:` up the responder chain to a view with a menu. A text
//! input, secure input, text area or number input on the way keeps its own
//! editing menu (the event goes to AppKit). Shift-F10 asks for the focused
//! widget, and a surface's VoiceOver "show menu" action for the surface,
//! both at the widget's centre. The core answers with `ShowContextMenu`, or
//! with nothing.
//!
//! **Showing.** `ShowContextMenu` builds the `NSMenu` at once, so a
//! `SetMenuItemState` later in the batch applies to it, and leaves it
//! pending; after the batch it pops up at the given point with
//! `popUpMenuPositioningItem:atLocation:inView:`, which tracks the menu in a
//! nested run loop (timers and posted work keep running) and returns once
//! it closes. The opening then ends with exactly one report: `MenuAction`
//! for an app item chosen (its action, `aluMenuItem:`, ran while the menu
//! closed and recorded it), else `ContextMenuClosed`, including for a role
//! item the platform performed (Copy). A replaced or core-closed opening,
//! or one whose widget was destroyed, ends silently; one whose widget was
//! hidden is reported closed.

use std::collections::VecDeque;
use std::ptr::NonNull;
use std::rc::Rc;

use aluminium_core::protocol::{Event, MenuItemId, NativeMenu, WidgetId, WidgetKind};
use block2::StackBlock;
use objc2::rc::Retained;
use objc2::Message;
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSMenu, NSView, NSWindow};
use objc2_foundation::{NSPoint, NSRunLoop, NSRunLoopCommonModes, NSTimer};

use super::app::Shared;
use super::menu::MenuBuilder;

/// A context menu built and waiting for its batch to finish.
pub(super) struct PendingMenu {
    id: WidgetId,
    pub(super) opening: u64,
    menu: Retained<NSMenu>,
    x: f32,
    y: f32,
}

/// How a context menu on screen ends.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Ending {
    /// Still open, or closed by the user: report what was chosen.
    Open,
    /// Replaced, closed by the core, or its widget destroyed: report
    /// nothing.
    Silent,
    /// Its widget was hidden: report it closed.
    Hidden,
}

/// The context menu on screen.
pub(super) struct ShownMenu {
    id: WidgetId,
    opening: u64,
    menu: Retained<NSMenu>,
    /// The app item chosen, recorded by its action.
    pub(super) chosen: Option<MenuItemId>,
    ending: Ending,
}

/// The test driver's armed answers to the next context menus.
pub(super) type MenuResponses = VecDeque<MenuAnswer>;

/// One armed answer to a context menu.
pub(super) enum MenuAnswer {
    /// A path of titles to choose, or `None` to dismiss.
    Path(Option<Vec<String>>),
    /// Hold it: AppKit tracks a menu in a loop of its own, which a test
    /// cannot step through, so the driver keeps what the menu shows (its
    /// items and an image of its window) once it is on screen, then
    /// dismisses it ([`HeldMenu`]).
    Hold,
    /// The test answers the menu itself: run this in its tracking loop,
    /// every 50 ms, until it returns `true` or the menu closes.
    Act(Box<dyn FnMut(&NSMenu) -> bool>),
}

/// A held context menu as it was on screen (see [`MenuAnswer::Hold`]),
/// until the next context menu opens.
pub(super) struct HeldMenu {
    pub(super) window: Option<aluminium_core::protocol::WindowId>,
    /// Its top-level items: titles, a submenu's as `Title ▸`.
    pub(super) items: Vec<String>,
    /// Its window's pixels and frame on screen, if AppKit drew it.
    pub(super) image: Option<(
        aluminium_core::inspect::WindowCapture,
        objc2_foundation::NSRect,
    )>,
}

/// Whether a widget of `kind` keeps the platform's own editing menu (the
/// protocol's exception: text inputs, secure inputs and text areas; a
/// number input's own `ContextMenu` applies).
fn keeps_editing_menu(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::TextArea
    )
}

/// `(x, y)` from `view`'s top-left corner as a point in its own
/// coordinates, flipped or not.
pub(super) fn view_point(view: &NSView, x: f32, y: f32) -> NSPoint {
    let x = f64::from(x) + super::pickers::field_outsets(view).left;
    let y = f64::from(y);
    if view.isFlipped() {
        NSPoint::new(x, y)
    } else {
        NSPoint::new(x, view.bounds().size.height - y)
    }
}

/// A point in `view`'s own coordinates, from its top-left corner.
pub(super) fn top_left_point(view: &NSView, point: NSPoint) -> (f32, f32) {
    let y = if view.isFlipped() {
        point.y
    } else {
        view.bounds().size.height - point.y
    };
    let x = point.x - super::pickers::field_outsets(view).left;
    (x as f32, y as f32)
}

impl Shared {
    /// A mouse-down in `window`: if it asks for a context menu on a widget
    /// that has one, report the request and consume the event.
    pub(super) fn context_click(self: &Rc<Self>, window: &NSWindow, event: &NSEvent) -> bool {
        let asks = match event.r#type() {
            NSEventType::RightMouseDown => true,
            NSEventType::LeftMouseDown => event
                .modifierFlags()
                .contains(NSEventModifierFlags::Control),
            _ => false,
        };
        if !asks || self.state.borrow().applying {
            return false;
        }
        let Some(root) = window.contentView() else {
            return false;
        };
        // `hitTest:` takes a point in the receiver's superview.
        // SAFETY: `superview` is a plain property read on the main thread.
        let Some(frame_view) = (unsafe { root.superview() }) else {
            return false;
        };
        let location = event.locationInWindow();
        self.hit_all.set(true);
        let hit = root.hitTest(frame_view.convertPoint_fromView(location, None));
        self.hit_all.set(false);
        let Some(hit) = hit else {
            return false;
        };
        let Some((id, view)) = self.context_target(&hit) else {
            return false;
        };
        // A table asks for its row's menu (`table/`, W6-G): the core picks
        // what the menu acts on.
        let is_table = self
            .state
            .borrow()
            .widgets
            .get(&id)
            .is_some_and(|e| e.kind == aluminium_core::WidgetKind::Table);
        if is_table {
            if let Some(event) = self.table_menu_event(id, location) {
                self.dispatch(event);
            }
            return true;
        }
        let (x, y) = top_left_point(&view, view.convertPoint_fromView(location, None));
        self.dispatch(Event::ContextMenuRequested { id, x, y });
        true
    }

    /// The widget a context click on `hit` asks for, and its view.
    fn context_target(&self, hit: &NSView) -> Option<(WidgetId, Retained<NSView>)> {
        let mut view = Some(hit.retain());
        while let Some(current) = view {
            let st = self.state.borrow();
            if let Some(entry) = st
                .widget_by_view
                .get(&(Retained::as_ptr(&current) as usize))
                .and_then(|id| st.widgets.get(id).map(|e| (*id, e)))
            {
                let (id, entry) = entry;
                if keeps_editing_menu(entry.kind) {
                    return None;
                }
                if entry.context_menu {
                    return Some((id, current));
                }
            }
            drop(st);
            // SAFETY: `superview` is a plain property read on the main thread.
            view = unsafe { current.superview() };
        }
        None
    }

    /// Ask for a context menu on `id` from the keyboard or an assistive
    /// app: at the widget's centre, if it has a context menu and is shown.
    pub(super) fn request_context_menu_at_centre(self: &Rc<Self>, id: WidgetId) -> bool {
        let view = {
            let st = self.state.borrow();
            match st.widgets.get(&id) {
                Some(entry) if entry.context_menu && !keeps_editing_menu(entry.kind) => {
                    entry.view().retain()
                }
                _ => return false,
            }
        };
        if view.isHiddenOrHasHiddenAncestor() {
            return false;
        }
        let size = super::pickers::field_outsets(&view).slot(view.frame()).size;
        self.dispatch(Event::ContextMenuRequested {
            id,
            x: (size.width / 2.0) as f32,
            y: (size.height / 2.0) as f32,
        });
        true
    }

    /// `ShowContextMenu`: build the menu now and show it after the batch,
    /// replacing any menu pending or on screen.
    pub(super) fn show_context_menu(
        self: &Rc<Self>,
        id: WidgetId,
        model: &NativeMenu,
        x: f32,
        y: f32,
        opening: u64,
    ) {
        let (mtm, delegate) = {
            let st = self.state.borrow();
            if !st.widgets.contains_key(&id) {
                return; // an unknown widget: ignored
            }
            (st.mtm, st.delegate.clone())
        };
        let Some(delegate) = delegate else { return };
        let mut builder = MenuBuilder {
            mtm,
            delegate: &delegate,
            opening: Some(opening),
            built: Vec::new(),
        };
        let menu = builder.menu(model);
        let built = std::mem::take(&mut builder.built);
        drop(builder);
        self.drop_pending_menu();
        self.end_shown_menu(Ending::Silent, |_| true);
        self.register_menu_items(built);
        self.state.borrow_mut().context_pending = Some(PendingMenu {
            id,
            opening,
            menu,
            x,
            y,
        });
    }

    /// `CloseContextMenu`: take down that opening, reporting nothing.
    pub(super) fn close_context_menu(&self, id: WidgetId, opening: u64) {
        let pending = self
            .state
            .borrow()
            .context_pending
            .as_ref()
            .is_some_and(|p| p.id == id && p.opening == opening);
        if pending {
            self.drop_pending_menu();
        }
        self.end_shown_menu(Ending::Silent, |shown| {
            shown.id == id && shown.opening == opening
        });
    }

    /// A widget was destroyed: its menu, pending or shown, goes silently.
    pub(super) fn context_menu_widget_destroyed(&self, id: WidgetId) {
        let pending = self
            .state
            .borrow()
            .context_pending
            .as_ref()
            .is_some_and(|p| p.id == id);
        if pending {
            self.drop_pending_menu();
        }
        self.end_shown_menu(Ending::Silent, |shown| shown.id == id);
    }

    fn drop_pending_menu(&self) {
        let pending = self.state.borrow_mut().context_pending.take();
        if let Some(pending) = pending {
            self.unregister_menu_items(|entry| entry.opening == Some(pending.opening));
        }
    }

    /// End the menu on screen, if `which` selects it and it is still open,
    /// as `ending`.
    fn end_shown_menu(&self, ending: Ending, which: impl Fn(&ShownMenu) -> bool) {
        let menu = {
            let mut st = self.state.borrow_mut();
            match st.context_shown.as_mut() {
                Some(shown) if shown.ending == Ending::Open && which(shown) => {
                    shown.ending = ending;
                    Some(shown.menu.clone())
                }
                _ => None,
            }
        };
        // Takes effect when control returns to the menu's tracking loop.
        if let Some(menu) = menu {
            menu.cancelTracking();
        }
    }

    /// The action of a context menu's app item ran: record the choice; it
    /// is reported once the menu has closed.
    pub(super) fn context_item_chosen(&self, id: MenuItemId, opening: u64) {
        let mut st = self.state.borrow_mut();
        if let Some(shown) = st.context_shown.as_mut() {
            if shown.opening == opening && shown.ending == Ending::Open {
                shown.chosen = Some(id);
            }
        }
    }

    /// After a batch: close the menu on screen if its widget is now hidden,
    /// then show the pending menu, unless one is already being tracked
    /// (this batch came from inside its loop; the loop shows the next one
    /// when it returns).
    pub(super) fn present_context_menus(self: &Rc<Self>) {
        let shown_hidden = {
            let st = self.state.borrow();
            st.context_shown.as_ref().and_then(|shown| {
                let view = st.widgets.get(&shown.id).map(|e| e.view().retain())?;
                view.isHiddenOrHasHiddenAncestor().then_some(shown.id)
            })
        };
        if let Some(id) = shown_hidden {
            self.end_shown_menu(Ending::Hidden, |shown| shown.id == id);
        }
        if self.state.borrow().context_tracking {
            return;
        }
        loop {
            let pending = {
                let mut st = self.state.borrow_mut();
                if st.quit {
                    None
                } else {
                    st.context_pending.take()
                }
            };
            let Some(pending) = pending else {
                // Quitting: a menu left pending is never shown.
                self.drop_pending_menu();
                return;
            };
            self.track_context_menu(pending);
        }
    }

    /// Show one context menu and report how it ended.
    fn track_context_menu(self: &Rc<Self>, pending: PendingMenu) {
        let PendingMenu {
            id,
            opening,
            menu,
            x,
            y,
        } = pending;
        let view = self
            .state
            .borrow()
            .widgets
            .get(&id)
            .map(|entry| entry.view().retain());
        let Some(view) = view else {
            self.unregister_menu_items(|entry| entry.opening == Some(opening));
            return;
        };
        if view.isHiddenOrHasHiddenAncestor() || view.window().is_none() {
            self.unregister_menu_items(|entry| entry.opening == Some(opening));
            self.dispatch(Event::ContextMenuClosed { id, opening });
            return;
        }
        let window = view.window().and_then(|w| {
            self.state
                .borrow()
                .window_by_ptr
                .get(&(Retained::as_ptr(&w) as usize))
                .copied()
        });
        let answer = {
            let mut st = self.state.borrow_mut();
            st.held_context_menu = None;
            st.context_shown = Some(ShownMenu {
                id,
                opening,
                menu: menu.clone(),
                chosen: None,
                ending: Ending::Open,
            });
            st.context_tracking = true;
            if st.test_driver {
                st.last_context_menu = Some(menu.clone());
            }
            st.context_menu_responses.as_mut().map(|responses| {
                responses.pop_front().unwrap_or_else(|| {
                    if cfg!(debug_assertions) {
                        eprintln!(
                            "aluminium-macos test driver: a context menu opened with no \
                             response armed (respond_to_next_context_menu); dismissing it"
                        );
                    }
                    MenuAnswer::Path(None)
                })
            })
        };
        let timer = answer.map(|answer| match answer {
            MenuAnswer::Path(path) => answer_context_menu(menu.clone(), path),
            MenuAnswer::Hold => hold_context_menu(Rc::downgrade(self), menu.clone(), window),
            MenuAnswer::Act(act) => act_on_context_menu(menu.clone(), act),
        });
        super::cues::opened(self, window);
        menu.popUpMenuPositioningItem_atLocation_inView(None, view_point(&view, x, y), Some(&view));
        if let Some(timer) = timer {
            timer.invalidate();
        }
        let shown = {
            let mut st = self.state.borrow_mut();
            st.context_tracking = false;
            st.context_shown.take()
        };
        match shown {
            None
            | Some(ShownMenu {
                ending: Ending::Silent,
                ..
            }) => {}
            Some(ShownMenu {
                ending: Ending::Open,
                chosen: Some(item),
                ..
            }) => self.dispatch(Event::MenuAction { item, window }),
            Some(_) => self.dispatch(Event::ContextMenuClosed { id, opening }),
        }
        // The choice is delivered: what waited is in before the next menu
        // opens.
        self.release_menu_updates();
        self.unregister_menu_items(|entry| entry.opening == Some(opening));
    }
}

/// A timer that answers the context menu on screen for the test driver,
/// from inside its tracking loop: it closes the menu and, for a path,
/// performs the item the path names, as choosing it does; a path naming
/// no enabled item only closes the menu.
fn answer_context_menu(menu: Retained<NSMenu>, path: Option<Vec<String>>) -> Retained<NSTimer> {
    let answer = StackBlock::new(move |timer: NonNull<NSTimer>| {
        // SAFETY: the timer is alive while its block runs.
        unsafe { timer.as_ref() }.invalidate();
        let target = path.as_deref().and_then(|path| find_item(&menu, path));
        menu.cancelTrackingWithoutAnimation();
        if let Some((owner, index)) = target {
            owner.performActionForItemAtIndex(index);
        }
    })
    .copy();
    // SAFETY: the block takes the timer, as the API requires.
    let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(0.05, false, &answer) };
    // SAFETY: the mode is an immutable NSString constant exported by
    // Foundation; the common modes include menu tracking.
    unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
    timer
}

/// A timer that runs `act` in the menu's tracking loop for the test driver
/// ([`MenuAnswer::Act`]).
fn act_on_context_menu(
    menu: Retained<NSMenu>,
    act: Box<dyn FnMut(&NSMenu) -> bool>,
) -> Retained<NSTimer> {
    let act = std::cell::RefCell::new(act);
    let step = block2::RcBlock::new(move |timer: NonNull<NSTimer>| {
        if act.borrow_mut()(&menu) {
            // SAFETY: the timer is alive while its block runs.
            unsafe { timer.as_ref() }.invalidate();
        }
    });
    // SAFETY: the block takes the timer, as the API requires.
    let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(0.05, true, &step) };
    // SAFETY: the mode is an immutable NSString constant exported by
    // Foundation; the common modes include menu tracking.
    unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
    timer
}

/// A timer that keeps what the context menu on screen shows for the test
/// driver ([`MenuAnswer::Hold`]): once AppKit has drawn its window, its
/// items and pixels, then it closes the menu.
fn hold_context_menu(
    shared: std::rc::Weak<Shared>,
    menu: Retained<NSMenu>,
    window: Option<aluminium_core::protocol::WindowId>,
) -> Retained<NSTimer> {
    let ticks = std::cell::Cell::new(0u32);
    let hold = StackBlock::new(move |timer: NonNull<NSTimer>| {
        // A few ticks, so the menu's window is on screen and drawn.
        ticks.set(ticks.get() + 1);
        if ticks.get() < 4 {
            return;
        }
        // SAFETY: the timer is alive while its block runs.
        unsafe { timer.as_ref() }.invalidate();
        let items = menu
            .itemArray()
            .iter()
            .filter(|item| !item.isSeparatorItem())
            .map(|item| match item.submenu() {
                Some(_) => format!("{} ▸", item.title()),
                None => item.title().to_string(),
            })
            .collect();
        let image = menu_window().and_then(|w| {
            super::driver::render_window(&w)
                .ok()
                .map(|capture| (capture, w.frame()))
        });
        if let Some(shared) = shared.upgrade() {
            shared.state.borrow_mut().held_context_menu = Some(HeldMenu {
                window,
                items,
                image,
            });
        }
        menu.cancelTrackingWithoutAnimation();
    })
    .copy();
    // SAFETY: the block takes the timer, as the API requires.
    let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(0.05, true, &hold) };
    // SAFETY: the mode is an immutable NSString constant exported by
    // Foundation; the common modes include menu tracking.
    unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
    timer
}

/// The window AppKit shows a popped-up menu in (`NSPopupMenuWindow`), while
/// it is on screen.
fn menu_window() -> Option<Retained<NSWindow>> {
    let mtm = objc2::MainThreadMarker::new()?;
    objc2_app_kit::NSApplication::sharedApplication(mtm)
        .windows()
        .iter()
        .find(|w| {
            w.isVisible()
                && w.class()
                    .name()
                    .to_string_lossy()
                    .contains("PopupMenuWindow")
        })
}

/// The menu holding the enabled item `path` names (submenu titles, then
/// the item's title), and its index there.
pub(super) fn find_item(menu: &NSMenu, path: &[String]) -> Option<(Retained<NSMenu>, isize)> {
    let (title, rest) = path.split_first()?;
    // Validate first, so `isEnabled` is what the user sees.
    menu.update();
    let items = menu.itemArray();
    let (index, item) = items
        .iter()
        .enumerate()
        .find(|(_, item)| item.title().to_string() == *title)?;
    if rest.is_empty() {
        let enabled = item.isEnabled() && item.action().is_some();
        return enabled.then(|| (menu.retain(), index as isize));
    }
    let submenu = item.submenu()?;
    find_item(&submenu, rest)
}
