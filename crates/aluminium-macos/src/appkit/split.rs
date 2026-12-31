//! `SplitView` on `NSSplitView`: side-by-side panes with native dividers,
//! collapse, and divider positions persisted under an autosave name.
//!
//! The core owns the pane sizes (contract, "Split views"). AppKit's own
//! subview management is replaced: [`AluSplitView`] places its pane
//! containers from `Prop::SplitPanes` with the same arithmetic the core
//! lays their content out with (`split_shown_sizes`,
//! `split_pane_offsets_in`), and a drag on a divider runs this backend's
//! tracking loop, which clamps and collapses exactly as the headless
//! reference does and reports `SplitChanged` without moving anything: the
//! core answers with `SplitPanes`. AppKit still draws the thin dividers,
//! shows the resize cursor over them, exposes the split group and its
//! splitters to accessibility, and lets an `NSTrackingSeparatorToolbarItem`
//! follow a divider (`toolbar.rs`).
//!
//! Persistence: with `SplitAutosave(name)` the panes' sizes and collapsed
//! states are written to the user defaults under
//! `aluminium-split-<name>` whenever the user changes them, and read back
//! once when the name is set; a stored state that differs from the core's
//! is reported as `SplitChanged` after the batch, which is how positions
//! return to the core (it does not read the name).

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{
    split_pane_offsets_in, split_shown_sizes, Event, SplitChange, SplitPane, WidgetId, WindowId,
    SPLIT_DIVIDER_THICKNESS,
};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSEvent, NSEventMask, NSEventType, NSResponder, NSSplitView,
    NSSplitViewDidResizeSubviewsNotification, NSSplitViewDividerStyle, NSView,
};
use objc2_foundation::{
    ns_string, NSArray, NSDate, NSDefaultRunLoopMode, NSNotificationCenter, NSNumber,
    NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSUserDefaults,
};

use super::app::Shared;
use super::widget::NativeWidget;
use super::window::FlippedView;

pub(super) struct SplitIvars {
    shared: Weak<Shared>,
    id: WidgetId,
    /// The pane containers, in order: `NativeParent::SplitPane` children
    /// go into them.
    panes: RefCell<Vec<Retained<FlippedView>>>,
    /// The panes as the core last sent them.
    model: RefCell<Vec<SplitPane>>,
    /// `SplitAutosave`; empty for none.
    autosave: RefCell<String>,
    /// A stored state read for the autosave name, to report once the
    /// batch is applied.
    restore: RefCell<Option<Vec<(f32, bool)>>>,
    /// The window whose `NSSplitViewController` hosts the panes
    /// (`sidebar.rs`): this view then stays in the root, empty, drawing
    /// nothing and transparent to the pointer and to accessibility.
    hosted: Cell<Option<WindowId>>,
}

define_class!(
    // SAFETY: NSSplitView has no subclassing requirements beyond calling
    // its designated initializer (done in `new`); no `Drop` impl.
    #[unsafe(super(NSSplitView, NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumSplitView"]
    #[ivars = SplitIvars]
    /// A split view whose panes the core places (see the module docs).
    pub(super) struct AluSplitView;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for AluSplitView {}

    impl AluSplitView {
        /// AppKit resizes the subviews when the split view's size changes:
        /// place them from the model instead.
        // SAFETY: overrides NSView's method with the same signature.
        #[unsafe(method(resizeSubviewsWithOldSize:))]
        fn resize_subviews_with_old_size(&self, _old: NSSize) {
            self.layout_panes();
        }

        // SAFETY: overrides NSSplitView's method with the same signature.
        #[unsafe(method(adjustSubviews))]
        fn adjust_subviews(&self) {
            self.layout_panes();
        }

        /// Draw only the dividers between visible panes: a collapsed pane
        /// takes no space and has no divider.
        // SAFETY: overrides NSSplitView's method with the same signature.
        #[unsafe(method(drawDividerInRect:))]
        fn draw_divider_in_rect(&self, rect: NSRect) {
            if self.ivars().hosted.get().is_some() {
                return;
            }
            let x = rect.origin.x as f32;
            if self.divider_positions().iter().any(|(_, at)| (at - x).abs() < 0.5) {
                // SAFETY: the superclass implementation, same argument.
                let _: () = unsafe { msg_send![super(self), drawDividerInRect: rect] };
            }
        }

        /// While hosted, the controller's split view under the root takes
        /// the pointer.
        // SAFETY: overrides NSView's method with the same signature.
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            if self.ivars().hosted.get().is_some() {
                None
            } else {
                // SAFETY: the superclass implementation, same argument.
                unsafe { msg_send![super(self), hitTest: point] }
            }
        }

        /// While hosted, the controller's split group is the one
        /// assistive technology sees.
        // SAFETY: overrides the NSAccessibility method with the same
        // signature.
        #[unsafe(method(isAccessibilityElement))]
        fn is_accessibility_element(&self) -> bool {
            // SAFETY: the superclass implementation takes no arguments.
            self.ivars().hosted.get().is_none()
                && unsafe { msg_send![super(self), isAccessibilityElement] }
        }

        /// A split group is enabled: NSSplitView answers no, which reads
        /// as a disabled group (the headless tree has none).
        // SAFETY: overrides the NSAccessibility method with the same
        // signature.
        #[unsafe(method(isAccessibilityEnabled))]
        fn is_accessibility_enabled(&self) -> bool {
            true
        }

        /// A press on a divider drags it (see `track_divider`); anywhere
        /// else is AppKit's.
        // SAFETY: overrides NSView's method with the same signature.
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            match self.divider_at(point.x as f32) {
                Some(divider) => self.track_divider(divider, point.x as f32),
                // SAFETY: the superclass implementation, same argument.
                None => unsafe { msg_send![super(self), mouseDown: event] },
            }
        }
    }
);

impl AluSplitView {
    fn new(mtm: MainThreadMarker, shared: Weak<Shared>, id: WidgetId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(SplitIvars {
            shared,
            id,
            panes: RefCell::new(Vec::new()),
            model: RefCell::new(Vec::new()),
            autosave: RefCell::new(String::new()),
            restore: RefCell::new(None),
            hosted: Cell::new(None),
        });
        // SAFETY: NSSplitView's designated initializer.
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        // Side by side, with AppKit's 1 pt divider: the thickness the core
        // leaves between panes (`SPLIT_DIVIDER_THICKNESS`).
        view.setVertical(true);
        view.setDividerStyle(NSSplitViewDividerStyle::Thin);
        view
    }

    /// The pane containers, in order.
    pub(super) fn panes(&self) -> Vec<Retained<FlippedView>> {
        self.ivars().panes.borrow().clone()
    }

    /// The model as last sent.
    pub(super) fn model(&self) -> Vec<SplitPane> {
        self.ivars().model.borrow().clone()
    }

    /// `SplitPanes`: keep the model, make sure there is a container per
    /// pane (the count is fixed for the widget), and place them.
    pub(super) fn set_panes(&self, panes: Vec<SplitPane>) {
        if !panes.iter().all(SplitPane::is_valid) {
            super::violation(format_args!("SplitPanes with an invalid pane: {panes:?}"));
            return;
        }
        let have = self.ivars().panes.borrow().len();
        if have == 0 {
            let mtm = self.mtm();
            let containers: Vec<Retained<FlippedView>> =
                panes.iter().map(|_| FlippedView::new(mtm)).collect();
            for pane in &containers {
                self.addSubview(pane);
            }
            *self.ivars().panes.borrow_mut() = containers;
        } else if have != panes.len() {
            super::violation(format_args!(
                "SplitPanes with {} panes for a split view of {have}",
                panes.len()
            ));
            return;
        }
        *self.ivars().model.borrow_mut() = panes.clone();
        match (self.ivars().hosted.get(), self.ivars().shared.upgrade()) {
            (Some(window), Some(shared)) => shared.apply_hosted_panes(window, &panes),
            _ => self.layout_panes(),
        }
    }

    /// Hosted in `window`'s `NSSplitViewController`, or back on this view.
    pub(super) fn set_hosted(&self, window: Option<WindowId>) {
        self.ivars().hosted.set(window);
        self.setNeedsDisplay(true);
    }

    /// The window whose sidebar layout hosts the panes, if one does.
    pub(super) fn hosted_in(&self) -> Option<WindowId> {
        self.ivars().hosted.get()
    }

    /// Place the panes again (back from being hosted).
    pub(super) fn relayout(&self) {
        self.layout_panes();
    }

    /// The hosted layout's report of what AppKit shows. The last pane
    /// takes the rest whatever its size, so its width is not news (a
    /// window resize would report it every time).
    pub(super) fn report_from_host(&self, mut panes: Vec<SplitPane>) {
        if let (Some(last), Some(model)) = (panes.last_mut(), self.model().last()) {
            last.size = model.size;
        }
        self.report(panes);
    }

    /// `SplitAutosave`: remember the name and read what is stored for it.
    pub(super) fn set_autosave(&self, name: String) {
        let stored = (!name.is_empty()).then(|| read_state(&name)).flatten();
        *self.ivars().autosave.borrow_mut() = name;
        *self.ivars().restore.borrow_mut() = stored;
    }

    /// Where each pane goes and how big it shows, from the model, for the
    /// split view's current width: `(offset, shown size)` per pane.
    fn placement(&self) -> Vec<(f32, f32)> {
        let model = self.ivars().model.borrow();
        let extent = self.bounds().size.width as f32;
        let shown = split_shown_sizes(&model, extent);
        let offsets = split_pane_offsets_in(&model, extent);
        offsets.into_iter().zip(shown).collect()
    }

    /// Each visible divider: the pane before it, and its x.
    fn divider_positions(&self) -> Vec<(usize, f32)> {
        let model = self.ivars().model.borrow().clone();
        let placement = self.placement();
        let visible: Vec<usize> = (0..model.len()).filter(|&i| !model[i].collapsed).collect();
        let mut dividers = Vec::new();
        // Every visible pane but the last is followed by a divider.
        if let Some((_, before_last)) = visible.split_last() {
            for &i in before_last {
                let (at, size) = placement[i];
                dividers.push((i, at + size));
            }
        }
        dividers
    }

    /// The divider a press at `x` (split view coordinates) grabs: the one
    /// within 3 pt of it (the 1 pt divider is hard to hit), as AppKit's
    /// thin dividers do. Returned as the index of the pane before it.
    fn divider_at(&self, x: f32) -> Option<usize> {
        self.divider_positions()
            .into_iter()
            .find(|(_, at)| x >= at - 3.0 && x <= at + SPLIT_DIVIDER_THICKNESS + 3.0)
            .map(|(pane, _)| pane)
    }

    /// The x of divider `divider` (counting every pane but the last), or
    /// `None` while the pane before it is collapsed.
    pub(super) fn divider_x(&self, divider: usize) -> Option<f32> {
        self.divider_positions()
            .into_iter()
            .find(|(pane, _)| *pane == divider)
            .map(|(_, at)| at)
    }

    /// Place every pane container from the model. A collapsed pane's
    /// container is hidden with its widgets, keeping them.
    fn layout_panes(&self) {
        if self.ivars().hosted.get().is_some() {
            return;
        }
        let panes = self.ivars().panes.borrow().clone();
        let model = self.ivars().model.borrow().clone();
        if panes.len() != model.len() {
            return;
        }
        let height = self.bounds().size.height;
        for ((container, pane), (at, size)) in panes.iter().zip(&model).zip(self.placement()) {
            if pane.collapsed && !container.isHidden() {
                super::pickers::close_calendar_in(container);
            }
            container.setHidden(pane.collapsed);
            container.setFrame(NSRect::new(
                NSPoint::new(f64::from(at), 0.0),
                NSSize::new(f64::from(size.max(0.0)), height),
            ));
        }
        self.setNeedsDisplay(true);
        // AppKit's own divider tracking posts this for each divider, with
        // the divider's index; a tracking separator in the toolbar follows
        // its divider by it (without the index it stays where it was
        // bound).
        let key = ns_string!("NSSplitViewDividerIndex");
        for divider in 0..model.len().saturating_sub(1).max(1) {
            let index = NSNumber::new_usize(divider);
            let info: Retained<objc2_foundation::NSDictionary<NSString, AnyObject>> =
                objc2_foundation::NSDictionary::from_slices(&[key], &[&*index as &AnyObject]);
            // SAFETY: an AppKit notification name constant, posted on the
            // main thread with this view as its object and AppKit's own
            // userInfo shape; the dictionary is only erased to its untyped
            // form.
            unsafe {
                NSNotificationCenter::defaultCenter().postNotificationName_object_userInfo(
                    NSSplitViewDidResizeSubviewsNotification,
                    Some(self),
                    Some(&*(Retained::as_ptr(&info) as *const objc2_foundation::NSDictionary)),
                )
            };
        }
        if let Some(window) = self.window() {
            window.invalidateCursorRectsForView(self);
        }
    }

    /// The panes after dragging divider `divider` (after pane `divider`)
    /// to `position` (split view coordinates): the headless reference's
    /// rule (`HeadlessUi::drag_divider`). The dragged pane keeps its limits
    /// and grows at most into the room the later panes leave (fixed panes
    /// at their shown size, the last at its minimum); dragged below half
    /// its minimum, a collapsible pane collapses, keeping its size.
    pub(super) fn dragged(&self, divider: usize, position: f32) -> Option<Vec<SplitPane>> {
        let mut panes = self.model();
        if divider + 1 >= panes.len() {
            return None;
        }
        let total = self.bounds().size.width as f32;
        let offsets = split_pane_offsets_in(&panes, total);
        let shown = split_shown_sizes(&panes, total);
        let start = offsets[divider];
        let wanted = (position - start).max(0.0);
        let last = panes.len() - 1;
        let pane = &mut panes[divider];
        if pane.collapsible && wanted < pane.min / 2.0 {
            pane.collapsed = true;
        } else {
            pane.collapsed = false;
            let after: f32 = (divider + 1..=last)
                .map(|k| {
                    let p = &self.ivars().model.borrow()[k];
                    if p.collapsed {
                        0.0
                    } else if k == last {
                        p.min + SPLIT_DIVIDER_THICKNESS
                    } else {
                        shown[k] + SPLIT_DIVIDER_THICKNESS
                    }
                })
                .sum();
            let pane = &mut panes[divider];
            let room = (total - start - after).max(pane.min);
            pane.size = wanted.clamp(pane.min, pane.max.min(room)).round();
        }
        Some(panes)
    }

    /// Report the panes the user made, store them under the autosave
    /// name, and apply the core's answer. Nothing when they are unchanged.
    fn report(&self, panes: Vec<SplitPane>) {
        if panes == self.model() {
            return;
        }
        let Some(shared) = self.ivars().shared.upgrade() else {
            return;
        };
        let name = self.ivars().autosave.borrow().clone();
        if !name.is_empty() {
            write_state(&name, &panes);
        }
        shared.dispatch(Event::SplitChanged(SplitChange::new(
            self.ivars().id,
            panes.iter().map(|p| p.size).collect(),
            panes.iter().map(|p| p.collapsed).collect(),
        )));
    }

    /// The tracking loop of a divider drag: each drag event reports the
    /// panes the reference rule gives for the pointer's position, until
    /// the button is released. The core's replies move the panes.
    /// `start` is where the press landed, in this view's coordinates (the
    /// press itself, not `-[NSApplication currentEvent]`, which a press
    /// delivered with `sendEvent:` does not set).
    fn track_divider(&self, divider: usize, start: f32) {
        let mtm = self.mtm();
        let app = NSApplication::sharedApplication(mtm);
        // Where the divider was grabbed, so it does not jump to the
        // pointer.
        let Some(at) = self.divider_x(divider) else {
            return;
        };
        let grab = start - at;
        let mask = NSEventMask::LeftMouseDragged | NSEventMask::LeftMouseUp;
        loop {
            // SAFETY: the run-loop mode is a Foundation constant; the
            // distant future never times out, and AppKit's own tracking
            // loops wait the same way.
            let next = unsafe {
                app.nextEventMatchingMask_untilDate_inMode_dequeue(
                    mask,
                    Some(&NSDate::distantFuture()),
                    NSDefaultRunLoopMode,
                    true,
                )
            };
            let Some(event) = next else { break };
            // Over, if a modal surface has come over it since the press.
            let shared = self.ivars().shared.upgrade();
            if shared.is_none_or(|shared| shared.refuse_change(self)) {
                break;
            }
            let x = self.convertPoint_fromView(event.locationInWindow(), None).x as f32 - grab;
            if let Some(panes) = self.dragged(divider, x) {
                self.report(panes);
            }
            if event.r#type() == NSEventType::LeftMouseUp {
                break;
            }
        }
    }

    /// After a batch: report a stored state read for the autosave name,
    /// once, if it differs from the core's.
    pub(super) fn report_restored(&self) {
        let Some(stored) = self.ivars().restore.borrow_mut().take() else {
            return;
        };
        let mut panes = self.model();
        if stored.len() != panes.len() {
            return;
        }
        for (pane, (size, collapsed)) in panes.iter_mut().zip(stored) {
            pane.size = size.clamp(pane.min, pane.max);
            pane.collapsed = collapsed && pane.collapsible;
        }
        self.report(panes);
    }
}

/// The user-defaults key a split view's state is stored under.
fn state_key(name: &str) -> Retained<NSString> {
    NSString::from_str(&format!("aluminium-split-{name}"))
}

/// The stored sizes and collapsed states for `name`: an array of
/// `[size, collapsed]` pairs.
fn read_state(name: &str) -> Option<Vec<(f32, bool)>> {
    let stored = NSUserDefaults::standardUserDefaults().arrayForKey(&state_key(name))?;
    let mut out = Vec::new();
    for item in stored.iter() {
        let pair = item.downcast::<NSArray>().ok()?;
        if pair.count() != 2 {
            return None;
        }
        let size = pair
            .objectAtIndex(0)
            .downcast::<NSNumber>()
            .ok()?
            .floatValue();
        let collapsed = pair
            .objectAtIndex(1)
            .downcast::<NSNumber>()
            .ok()?
            .boolValue();
        if !size.is_finite() || size < 0.0 {
            return None;
        }
        out.push((size, collapsed));
    }
    Some(out)
}

fn write_state(name: &str, panes: &[SplitPane]) {
    let pairs: Vec<Retained<NSArray<AnyObject>>> = panes
        .iter()
        .map(|p| {
            let size = NSNumber::new_f32(p.size);
            let collapsed = NSNumber::new_bool(p.collapsed);
            let items: [&AnyObject; 2] = [&size, &collapsed];
            NSArray::from_slice(&items)
        })
        .collect();
    let refs: Vec<&NSArray<AnyObject>> = pairs.iter().map(|p| &**p).collect();
    let array = NSArray::from_slice(&refs);
    // SAFETY: a property-list array of arrays of numbers, under a string
    // key.
    unsafe {
        NSUserDefaults::standardUserDefaults().setObject_forKey(Some(&array), &state_key(name))
    };
}

/// Forget the state stored for `name` (tests).
pub(crate) fn forget_state(name: &str) {
    NSUserDefaults::standardUserDefaults().removeObjectForKey(&state_key(name));
}

pub(super) fn create_split(
    mtm: MainThreadMarker,
    shared: Weak<Shared>,
    id: WidgetId,
) -> NativeWidget {
    NativeWidget::SplitView(AluSplitView::new(mtm, shared, id))
}

impl Shared {
    /// After a batch: report the stored states of split views whose
    /// autosave name was just set.
    pub(super) fn report_restored_splits(self: &Rc<Self>) {
        let splits: Vec<Retained<AluSplitView>> = self
            .state
            .borrow()
            .widgets
            .values()
            .filter_map(|entry| match &entry.widget {
                NativeWidget::SplitView(split) if split.ivars().restore.borrow().is_some() => {
                    Some(split.clone())
                }
                _ => None,
            })
            .collect();
        for split in splits {
            split.report_restored();
        }
    }
}
