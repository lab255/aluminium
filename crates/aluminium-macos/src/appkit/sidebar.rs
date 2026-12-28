//! The native sidebar layout: a split view at the window's root with a
//! sidebar or inspector pane (`PaneRole`) is hosted in an
//! `NSSplitViewController`, as Finder, Mail and Notes are.
//!
//! What that gives over the plain `NSSplitView` path (`split.rs`): the
//! sidebar runs the window's full height under the title bar, in AppKit's
//! sidebar material (`allowsFullHeightLayout`); the toolbar's tracking
//! separator is AppKit's `NSToolbarSidebarTrackingSeparatorItemIdentifier`
//! and AppKit places the window title past it, so the title stays visible;
//! the toolbar's sidebar toggle sends `toggleSidebar:` to the controller,
//! which collapses the sidebar with AppKit's animation; and the divider is
//! AppKit's own, dragged by AppKit's tracking.
//!
//! When: after every batch (`refresh_sidebar_hosts`), a window whose root
//! holds a split view filling it, with a pane whose role is not `Content`,
//! hosts it; the split view leaving, losing its roles or no longer filling
//! the window puts it back. A split view anywhere else keeps the
//! `NSSplitView` path.
//!
//! The view hierarchy while hosted:
//!
//! ```text
//! NSWindow (FullSizeContentView added for the full-height sidebar)
//! └ WindowHost (content view, of a wrapper view controller)
//!   ├ the controller's NSSplitView (the whole window)
//!   │ └ per pane: PaneHost (the item's view) └ the pane's container
//!   └ the root FlippedView (where the core's window content area is)
//! ```
//!
//! The root stays where the core lays out (below the title bar unless the
//! window's style is `FullSizeContent`) and is transparent to hit tests
//! where it has no widget, so the split view under it gets the clicks. The
//! `AluSplitView` widget stays in the root, hidden; its pane containers
//! move into the items' views, placed at the root's top, so the core's
//! frames inside them hold. The core keeps owning the sizes: its
//! `SplitPanes` set the items' limits, collapsed states and divider
//! positions; a change the user makes through AppKit (a drag, the toggle)
//! is reported as `SplitChanged` once the split view has resized. A window
//! resize squeezes the panes for display only, as the contract's clamp
//! does: not reported, nor autosaved.

use std::cell::Cell;
use std::ptr::NonNull;
use std::rc::Rc;

use aluminium_core::protocol::{
    split_shown_sizes, PaneRole, SplitPane, WidgetId, WindowId, WindowStyle,
    SPLIT_DIVIDER_THICKNESS,
};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSResponder, NSSplitView, NSSplitViewController,
    NSSplitViewDidResizeSubviewsNotification, NSSplitViewItem, NSSplitViewItemBehavior,
    NSSplitViewItemUnspecifiedDimension, NSView, NSViewController, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSObjectProtocol, NSPoint, NSRect, NSSize,
};

use super::app::Shared;
use super::split::AluSplitView;
use super::widget::NativeWidget;
use super::window::FlippedView;

define_class!(
    // SAFETY: the controller uses AppKit's initializer and has no ivars.
    #[unsafe(super(NSSplitViewController, NSViewController, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumSplitViewController"]
    struct SplitController;

    impl SplitController {
        // SAFETY: both action signatures match NSSplitViewController.
        #[unsafe(method(toggleSidebar:))]
        fn toggle_sidebar(&self, sender: Option<&AnyObject>) {
            self.before_toggle(NSSplitViewItemBehavior::Sidebar);
            // SAFETY: pass the original sender to AppKit.
            let _: () = unsafe { msg_send![super(self), toggleSidebar: sender] };
        }

        // SAFETY: as above.
        #[unsafe(method(toggleInspector:))]
        fn toggle_inspector(&self, sender: Option<&AnyObject>) {
            self.before_toggle(NSSplitViewItemBehavior::Inspector);
            // SAFETY: pass the original sender to AppKit.
            let _: () = unsafe { msg_send![super(self), toggleInspector: sender] };
        }
    }
);

impl SplitController {
    /// Menu actions and toolbar toggles animate the first matching item
    /// directly, without a SplitPanes update until after the collapse.
    fn before_toggle(&self, behavior: NSSplitViewItemBehavior) {
        if let Some(item) = self
            .splitViewItems()
            .iter()
            .find(|item| item.behavior() == behavior)
        {
            before_collapse(&item, self.mtm());
        }
    }
}

fn before_collapse(item: &NSSplitViewItem, mtm: MainThreadMarker) {
    if !item.isCollapsed() {
        super::pickers::close_calendar_in(&item.viewController(mtm).view());
    }
}

pub(super) struct WindowHostIvars {
    /// The window's root, laid out where the core's content area is.
    root: Retained<FlippedView>,
    /// The controller's split view, filling the host.
    split: Retained<NSView>,
    /// The window's style is `FullSizeContent`: the root fills the host.
    full_size: bool,
}

define_class!(
    // SAFETY: NSView has no subclassing requirements beyond calling its
    // designated initializer (done in `new`); no `Drop` impl.
    #[unsafe(super(NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumWindowHost"]
    #[ivars = WindowHostIvars]
    /// The content view of a window hosting a sidebar layout.
    pub(super) struct WindowHost;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for WindowHost {}

    impl WindowHost {
        // SAFETY: `isFlipped` returns BOOL; overriding it is supported.
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        // SAFETY: overrides NSView's method with the same signature.
        #[unsafe(method(resizeSubviewsWithOldSize:))]
        fn resize_subviews_with_old_size(&self, _old: NSSize) {
            self.relayout();
        }

        /// Auto Layout (the split view controller's) sets the frame
        /// without `resizeSubviewsWithOldSize:`.
        // SAFETY: overrides NSView's method with the same signature.
        #[unsafe(method(layout))]
        fn layout(&self) {
            // SAFETY: the superclass implementation takes no arguments.
            let _: () = unsafe { msg_send![super(self), layout] };
            self.relayout();
        }
    }
);

impl WindowHost {
    fn new(
        mtm: MainThreadMarker,
        frame: NSRect,
        root: Retained<FlippedView>,
        split: Retained<NSView>,
        full_size: bool,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(WindowHostIvars {
            root,
            split,
            full_size,
        });
        // SAFETY: NSView's designated initializer.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    /// How far down the root starts: the title bar and toolbar's height,
    /// from AppKit's `contentLayoutRect`, unless the window's style runs
    /// the content under them.
    pub(super) fn top_inset(&self) -> f64 {
        if self.ivars().full_size {
            return 0.0;
        }
        let Some(window) = self.window() else {
            return 0.0;
        };
        let bounds = self.frame();
        let layout = window.contentLayoutRect();
        (bounds.size.height - (layout.origin.y + layout.size.height)).max(0.0)
    }

    /// Place the split view over the whole host and the root below the
    /// title bar, then the panes' containers to match.
    pub(super) fn relayout(&self) {
        let bounds = self.bounds();
        let top = self.top_inset();
        set_frame(&self.ivars().split, bounds);
        set_frame(
            &self.ivars().root,
            NSRect::new(
                NSPoint::new(0.0, top),
                NSSize::new(bounds.size.width, (bounds.size.height - top).max(0.0)),
            ),
        );
        for view in self.ivars().split.subviews().iter() {
            if let Ok(pane) = view.downcast::<PaneHost>() {
                pane.relayout();
            }
        }
    }

    /// The root's size: what the core lays out in.
    pub(super) fn root_size(&self) -> NSSize {
        self.ivars().root.frame().size
    }
}

pub(super) struct PaneHostIvars {
    /// The window's style is `FullSizeContent`: the container fills the
    /// item's view.
    full_size: bool,
}

define_class!(
    // SAFETY: as `WindowHost`.
    #[unsafe(super(NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumPaneHost"]
    #[ivars = PaneHostIvars]
    /// A split view item's view: holds one pane's container where the
    /// root's content area is.
    pub(super) struct PaneHost;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for PaneHost {}

    impl PaneHost {
        // SAFETY: `isFlipped` returns BOOL; overriding it is supported.
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        // SAFETY: overrides NSView's method with the same signature.
        #[unsafe(method(resizeSubviewsWithOldSize:))]
        fn resize_subviews_with_old_size(&self, _old: NSSize) {
            self.relayout();
        }

        /// Auto Layout (the split view controller's) sets the frame
        /// without `resizeSubviewsWithOldSize:`.
        // SAFETY: overrides NSView's method with the same signature.
        #[unsafe(method(layout))]
        fn layout(&self) {
            // SAFETY: the superclass implementation takes no arguments.
            let _: () = unsafe { msg_send![super(self), layout] };
            self.relayout();
        }
    }
);

impl PaneHost {
    fn new(mtm: MainThreadMarker, width: f64, full_size: bool) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(PaneHostIvars { full_size });
        let frame = NSRect::new(NSPoint::ZERO, NSSize::new(width.max(1.0), 100.0));
        // SAFETY: NSView's designated initializer.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    /// The item's slot, the arranged view the controller's split view
    /// sizes, in this view's coordinates, and the slot's leading edge in
    /// the split view. The slot is this view, or the view AppKit wraps it
    /// in: macOS 26 floats a sidebar's view inset in its slot. The core's
    /// pane is the slot, so the container fills it, wherever AppKit puts
    /// this view inside.
    fn slot(&self) -> (NSRect, f64) {
        let mut view: Retained<NSView> = self.retain().into_super();
        // SAFETY: plain property reads on the main thread.
        while let Some(parent) = unsafe { view.superview() } {
            if let Ok(split) = parent.clone().downcast::<NSSplitView>() {
                let views = split.arrangedSubviews();
                let leading = (0..views.count())
                    .find(|&i| std::ptr::eq(&*views.objectAtIndex(i), &*view))
                    .map_or(0.0, |i| leading_divider(&split, i));
                return (
                    self.convertRect_fromView(view.bounds(), Some(&view)),
                    leading,
                );
            }
            view = parent;
        }
        (self.bounds(), 0.0)
    }

    /// Place the container over the slot (see `slot`): below the window's
    /// content layout area's top unless the window runs its content under
    /// the title bar (an item laid out full height starts under it), and
    /// past the divider the controller's split view draws over the start
    /// of each item after the first (its arranged views abut; the core
    /// leaves the divider its own point).
    fn relayout(&self) {
        let (slot, leading) = self.slot();
        let mut top = slot.origin.y;
        if !self.ivars().full_size {
            if let Some(window) = self.window() {
                let layout = self.convertRect_fromView(window.contentLayoutRect(), None);
                top = top.max(layout.origin.y);
            }
        }
        let x = slot.origin.x + leading;
        let frame = NSRect::new(
            NSPoint::new(x, top),
            NSSize::new(
                (slot.origin.x + slot.size.width - x).max(0.0),
                (slot.origin.y + slot.size.height - top).max(0.0),
            ),
        );
        for view in self.subviews().iter() {
            set_frame(&view, frame);
        }
    }
}

/// `setFrame:` only when the frame changes: a frame set again mid-way
/// through AppKit's collapse animation would cut it short.
fn set_frame(view: &NSView, frame: NSRect) {
    if view.frame() != frame {
        view.setFrame(frame);
    }
}

/// A window's hosted sidebar layout (see the module docs).
pub(super) struct SidebarHost {
    pub(super) split: Retained<AluSplitView>,
    pub(super) controller: Retained<NSSplitViewController>,
    wrapper: Retained<NSViewController>,
    host: Retained<WindowHost>,
    items: Vec<Retained<NSSplitViewItem>>,
    /// The panes' roles the items were made for (`refresh_sidebar_hosts`
    /// rebuilds them when the roles change).
    roles: Vec<PaneRole>,
    /// The observer of the controller's split view resizing.
    observer: Retained<ProtocolObject<dyn NSObjectProtocol>>,
    /// The style mask lacked `FullSizeContentView` before hosting.
    added_full_size: bool,
    /// Set while this backend moves the items, so the resize is not
    /// reported.
    applying: Rc<Cell<bool>>,
    /// The core sent panes while AppKit's change was being reported: its
    /// collapsed states are applied once the report is done.
    deferred: Rc<Cell<bool>>,
    /// The controller's split view's width at its last resize: a resize
    /// that changes it is the window's, not the user's (`sidebar_resized`).
    width: Rc<Cell<f64>>,
}

/// Disposal, however the layout goes (unhosted, or with its window): the
/// notification centre holds the observer until it is removed.
impl Drop for SidebarHost {
    fn drop(&mut self) {
        // SAFETY: the token `addObserverForName:…` returned.
        unsafe { NSNotificationCenter::defaultCenter().removeObserver(self.observer.as_ref()) };
    }
}

impl SidebarHost {
    /// The observer of the controller's split view resizing (tests).
    pub(super) fn observer(&self) -> Retained<ProtocolObject<dyn NSObjectProtocol>> {
        self.observer.clone()
    }

    /// Push the core's panes into the items.
    fn apply(&self, panes: &[SplitPane]) {
        apply_items(&self.items, &self.controller, &self.applying, panes);
    }

    /// The panes as AppKit shows them: `model` with each item's width and
    /// collapsed state, less the divider drawn over an item's start (see
    /// `PaneHost::relayout`). A collapsed pane, or one mid-animation,
    /// keeps the model's size.
    fn shown(&self, model: &[SplitPane]) -> Vec<SplitPane> {
        let split = self.controller.splitView();
        let views = split.arrangedSubviews();
        let mut panes = model.to_vec();
        for (i, (pane, item)) in panes.iter_mut().zip(&self.items).enumerate() {
            pane.collapsed = item.isCollapsed();
            if !pane.collapsed && i < views.count() {
                let frame = views.objectAtIndex(i).frame();
                let divider = leading_divider(&split, i);
                let width = (frame.size.width - divider).round() as f32;
                // Narrower than its minimum is a frame of AppKit's expand
                // animation, never where AppKit settles: the pane is
                // expanding to the size it kept.
                if width + 0.5 >= pane.min {
                    pane.size = width;
                }
            }
        }
        panes
    }
}

/// Whether `panes` ask for the native layout.
fn wants_host(panes: &[SplitPane]) -> bool {
    panes.iter().any(|p| p.role != PaneRole::Content)
}

impl Shared {
    /// After a batch: host each window's root split view that asks for
    /// the sidebar layout, and put back the ones that no longer do.
    pub(super) fn refresh_sidebar_hosts(self: &Rc<Self>) {
        let windows: Vec<_> = self
            .state
            .borrow()
            .windows
            .iter()
            .map(|(&id, e)| {
                (
                    id,
                    e.window.clone(),
                    e.root.clone(),
                    e.style,
                    e.content_size,
                )
            })
            .collect();
        for (id, window, root, style, core_size) in windows {
            let current = self.state.borrow().windows.get(&id).and_then(|e| {
                e.sidebar
                    .as_ref()
                    .map(|h| (h.split.clone(), h.roles.clone()))
            });
            let wanted = self.root_split(&root, current.as_ref().map(|c| &*c.0), core_size);
            // The same split view with the same roles: its items stand.
            let same = match (&wanted, &current) {
                (Some(a), Some((b, roles))) => {
                    std::ptr::eq(&**a, &**b)
                        && a.model().iter().map(|p| p.role).eq(roles.iter().copied())
                }
                (None, None) => true,
                _ => false,
            };
            if same {
                if let Some(host) = self.sidebar_host_of(id) {
                    host.host.relayout();
                }
                continue;
            }
            // AppKit resizes the window as its content view controller
            // changes: none of that is the user's, and a dispatch from it
            // would apply a batch (and come back here) mid-way. The size
            // that results is reported after the batch (`report_chrome`).
            let was = std::mem::replace(&mut self.state.borrow_mut().applying, true);
            if current.is_some() {
                self.unhost_sidebar(id, &window, &root);
            }
            if let Some(split) = wanted {
                self.host_sidebar(id, &window, &root, split, style);
            }
            self.state.borrow_mut().applying = was;
        }
    }

    /// The split view at `root` that asks for the sidebar layout: a
    /// visible direct child filling it, with a pane role. The first by
    /// widget id. The one already hosted (`current`) may instead fill the
    /// content size the core last heard of (`core_size`): mid-way through
    /// a live resize the root and the core's frame for the split view are
    /// a step apart. Either way it starts at the root's origin.
    fn root_split(
        &self,
        root: &FlippedView,
        current: Option<&AluSplitView>,
        core_size: (f32, f32),
    ) -> Option<Retained<AluSplitView>> {
        let st = self.state.borrow();
        let bounds = root.bounds().size;
        let mut found: Vec<(WidgetId, Retained<AluSplitView>)> = st
            .widgets
            .iter()
            .filter_map(|(&id, entry)| match &entry.widget {
                NativeWidget::SplitView(split) => Some((id, split.clone())),
                _ => None,
            })
            .filter(|(_, split)| {
                // SAFETY: `superview` is a plain property read.
                let parent = unsafe { split.superview() };
                let frame = split.frame();
                let sized = |w: f64, h: f64| {
                    (frame.size.width - w).abs() < 0.5 && (frame.size.height - h).abs() < 0.5
                };
                let hosted = current.is_some_and(|c| std::ptr::eq(c, &**split));
                let fills = frame.origin.x.abs() < 0.5
                    && frame.origin.y.abs() < 0.5
                    && (sized(bounds.width, bounds.height)
                        || (hosted && sized(f64::from(core_size.0), f64::from(core_size.1))));
                parent.is_some_and(|p| std::ptr::eq(&*p, root as &NSView))
                    && wants_host(&split.model())
                    && !split.isHidden()
                    && fills
            })
            .collect();
        found.sort_by_key(|(id, _)| id.0);
        found.into_iter().next().map(|(_, s)| s)
    }

    /// The hosted layout of `window`.
    pub(super) fn sidebar_host_of(&self, window: WindowId) -> Option<Rc<SidebarHostRef>> {
        let st = self.state.borrow();
        let host = st.windows.get(&window)?.sidebar.as_ref()?;
        Some(Rc::new(SidebarHostRef {
            host: host.host.clone(),
            controller: host.controller.clone(),
        }))
    }

    fn host_sidebar(
        self: &Rc<Self>,
        id: WindowId,
        window: &NSWindow,
        root: &Retained<FlippedView>,
        split: Retained<AluSplitView>,
        style: WindowStyle,
    ) {
        let mtm = self.state.borrow().mtm;
        let model = split.model();
        let full_size = style == WindowStyle::FullSizeContent;
        // SAFETY: use the same initializer as NSSplitViewController::new.
        let controller: Retained<SplitController> =
            unsafe { msg_send![SplitController::alloc(mtm), init] };
        let controller = controller.into_super();
        let containers = split.panes();
        let mut items = Vec::new();
        for (pane, container) in model.iter().zip(&containers) {
            let host = PaneHost::new(mtm, f64::from(pane.size), full_size);
            container.removeFromSuperview();
            host.addSubview(container);
            let vc = NSViewController::new(mtm);
            vc.setView(&host);
            let item = match pane.role {
                PaneRole::Sidebar => NSSplitViewItem::sidebarWithViewController(&vc),
                PaneRole::Inspector => NSSplitViewItem::inspectorWithViewController(&vc),
                _ => NSSplitViewItem::splitViewItemWithViewController(&vc),
            };
            // The core collapses for a narrow window (`collapse_below`);
            // AppKit's own collapse on resize would fight it.
            item.setCanCollapseFromWindowResize(false);
            controller.addSplitViewItem(&item);
            items.push(item);
        }

        // The full-height sidebar needs the content view under the title
        // bar. The window keeps its frame.
        let frame = window.frame();
        let mask = window.styleMask();
        let added_full_size = !mask.contains(NSWindowStyleMask::FullSizeContentView);
        if added_full_size {
            window.setStyleMask(mask | NSWindowStyleMask::FullSizeContentView);
        }
        let bounds = window.contentRectForFrameRect(window.frame());
        let host = WindowHost::new(
            mtm,
            NSRect::new(NSPoint::ZERO, bounds.size),
            root.clone(),
            controller.view(),
            full_size,
        );
        let wrapper = NSViewController::new(mtm);
        wrapper.setView(&host);
        wrapper.addChildViewController(&controller);
        let controller_view = controller.view();
        controller_view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        host.addSubview(&controller_view);
        root.removeFromSuperview();
        root.set_pass_through(true);
        window.setContentViewController(Some(&wrapper));
        host.addSubview(root);
        if window.frame() != frame {
            window.setFrame_display(frame, false);
        }
        host.setFrame(NSRect::new(
            NSPoint::ZERO,
            window.contentRectForFrameRect(window.frame()).size,
        ));
        host.relayout();

        let applying = Rc::new(Cell::new(false));
        let observer = {
            let weak = Rc::downgrade(self);
            let applying = applying.clone();
            let block = RcBlock::new(move |_note: NonNull<NSNotification>| {
                if applying.get() {
                    return;
                }
                let Some(shared) = weak.upgrade() else { return };
                shared.sidebar_resized(id);
            });
            // SAFETY: an AppKit notification name, observed on the
            // controller's split view with the main queue's default (the
            // posting thread, the main thread); the block only upgrades a
            // weak reference and calls back into the backend. The token is
            // removed as the `SidebarHost` drops.
            unsafe {
                NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                    Some(NSSplitViewDidResizeSubviewsNotification),
                    Some(&*controller.splitView() as &AnyObject),
                    None,
                    &block,
                )
            }
        };
        let hosted = SidebarHost {
            split: split.clone(),
            controller,
            wrapper,
            host,
            items,
            roles: model.iter().map(|p| p.role).collect(),
            observer,
            added_full_size,
            applying,
            deferred: Rc::new(Cell::new(false)),
            width: Rc::new(Cell::new(0.0)),
        };
        hosted.apply(&model);
        hosted
            .width
            .set(hosted.controller.splitView().bounds().size.width);
        if let Some(entry) = self.state.borrow_mut().windows.get_mut(&id) {
            entry.sidebar = Some(hosted);
        }
        split.set_hosted(Some(id));
        // The plain split view hides a collapsed pane's container (and
        // may have, laying out as the window changed above); hosted, the
        // item collapses instead, and the container shows when it expands.
        for container in &containers {
            container.setHidden(false);
        }
    }

    fn unhost_sidebar(
        self: &Rc<Self>,
        id: WindowId,
        window: &NSWindow,
        root: &Retained<FlippedView>,
    ) {
        let Some(hosted) = self
            .state
            .borrow_mut()
            .windows
            .get_mut(&id)
            .and_then(|e| e.sidebar.take())
        else {
            return;
        };
        hosted.split.set_hosted(None);
        let frame = window.frame();
        root.removeFromSuperview();
        root.set_pass_through(false);
        window.setContentViewController(None);
        hosted.wrapper.removeFromParentViewController();
        if hosted.added_full_size {
            window.setStyleMask(window.styleMask() & !NSWindowStyleMask::FullSizeContentView);
        }
        window.setContentView(Some(root));
        if window.frame() != frame {
            window.setFrame_display(frame, false);
        }
        for container in hosted.split.panes() {
            container.removeFromSuperview();
            hosted.split.addSubview(&container);
        }
        hosted.split.relayout();
    }

    /// AppKit resized the hosted split view: report the panes it shows
    /// after a drag or the toggle. A window resize squeezes the panes for
    /// display only (the contract's clamp, as the plain split view's): not
    /// reported, nor stored, and the core's sizes come back as the window
    /// grows.
    fn sidebar_resized(self: &Rc<Self>, window: WindowId) {
        let found = self
            .state
            .borrow()
            .windows
            .get(&window)
            .and_then(|e| e.sidebar.as_ref())
            .map(|h| {
                (
                    h.split.clone(),
                    h.shown(&h.split.model()),
                    h.applying.clone(),
                    h.deferred.clone(),
                    h.items.clone(),
                    h.controller.clone(),
                    h.width.clone(),
                )
            });
        let Some((split, panes, applying, deferred, items, controller, width)) = found else {
            return;
        };
        let now = controller.splitView().bounds().size.width;
        let model = split.model();
        if (width.replace(now) - now).abs() > 0.5 {
            // The window's resize: the core's sizes, as far as they fit.
            apply_items(&items, &controller, &applying, &model);
            return;
        }
        if shows_model(&panes, &model, now as f32) {
            return;
        }
        // The core's sizes are not pushed back into AppKit mid-change (an
        // animation, a drag): AppKit holds the items to their limits
        // itself. But the batch answering the report can carry more (a
        // window resize, so `collapse_below`): a collapse or expansion the
        // core decided is applied after, in full.
        applying.set(true);
        split.report_from_host(panes);
        applying.set(false);
        if deferred.take() {
            let model = split.model();
            let decided = items
                .iter()
                .zip(&model)
                .any(|(item, pane)| item.isCollapsed() != pane.collapsed);
            if decided {
                apply_items(&items, &controller, &applying, &model);
            }
        }
    }

    /// Push `panes` into the hosted layout of `window` (from `SplitPanes`).
    pub(super) fn apply_hosted_panes(&self, window: WindowId, panes: &[SplitPane]) {
        let st = self.state.borrow();
        let Some(hosted) = st.windows.get(&window).and_then(|e| e.sidebar.as_ref()) else {
            return;
        };
        let items = hosted.items.clone();
        let controller = hosted.controller.clone();
        let applying = hosted.applying.clone();
        let deferred = hosted.deferred.clone();
        let host = hosted.host.clone();
        drop(st);
        if applying.get() {
            // AppKit's own change, being reported (`sidebar_resized`).
            deferred.set(true);
            return;
        }
        // Not under the borrow: AppKit lays out synchronously, and a
        // resize it reports would re-enter.
        apply_items(&items, &controller, &applying, panes);
        host.relayout();
    }
}

/// A cloned handle on a window's hosted layout (tests, the toolbar).
pub(super) struct SidebarHostRef {
    pub(super) host: Retained<WindowHost>,
    pub(super) controller: Retained<NSSplitViewController>,
}

/// Push the core's panes into the items: limits, collapse, and the
/// divider positions that differ from the model. AppKit's resizes while
/// this runs are not reported.
fn apply_items(
    items: &[Retained<NSSplitViewItem>],
    controller: &NSSplitViewController,
    applying: &Cell<bool>,
    panes: &[SplitPane],
) {
    if panes.len() != items.len() || panes.is_empty() {
        return;
    }
    applying.set(true);
    let split = controller.splitView();
    // The limits are on the item's view; the pane is its slot (see
    // `PaneHost::slot`): an item whose slot starts under the divider before
    // it (`leading_divider`) adds that point, and one whose view floats
    // inset in its slot (a sidebar on macOS 26) takes the inset off.
    let limits = |item: &NSSplitViewItem, pane: &SplitPane, i: usize| {
        let extra = leading_divider(&split, i) - float_inset(&split, item, i);
        item.setMinimumThickness((f64::from(pane.min) + extra).max(0.0));
        item.setMaximumThickness(if pane.max.is_finite() {
            (f64::from(pane.max) + extra).max(0.0)
        } else {
            // SAFETY: a plain AppKit constant.
            unsafe { NSSplitViewItemUnspecifiedDimension }
        });
    };
    for (i, (item, pane)) in items.iter().zip(panes).enumerate() {
        limits(item, pane, i);
        item.setCanCollapse(pane.collapsible);
        if item.isCollapsed() != pane.collapsed {
            before_collapse(item, controller.mtm());
            item.setCollapsed(pane.collapsed);
        }
    }
    split.layoutSubtreeIfNeeded();
    // An inset is only known once AppKit has laid the item out (it is
    // new, or was collapsed): its limits again with it.
    for (i, (item, pane)) in items.iter().zip(panes).enumerate() {
        limits(item, pane, i);
    }
    split.layoutSubtreeIfNeeded();
    // Each visible pane but the last at the size it shows at this width
    // (the contract's clamp, `split_shown_sizes`: the core's size while
    // every pane fits), left to right, each from where its slot starts
    // once the ones before it are placed (a divider has its own point or
    // overlays the next slot, `leading_divider`).
    let last = panes.len() - 1;
    let shown = split_shown_sizes(panes, split.bounds().size.width as f32);
    let views = split.arrangedSubviews();
    for (i, pane) in panes.iter().enumerate() {
        if pane.collapsed {
            continue;
        }
        if i == last {
            break;
        }
        let frame = views.objectAtIndex(i).frame();
        let want = f64::from(shown[i].round()) + leading_divider(&split, i);
        // The first visible slot starts at the edge (an expanding sidebar
        // slides in from before it).
        let start = if panes[..i].iter().all(|p| p.collapsed) {
            0.0
        } else {
            frame.origin.x
        };
        if (frame.size.width - want).abs() > 0.5 {
            split.setPosition_ofDividerAtIndex(start + want, i as isize);
            split.layoutSubtreeIfNeeded();
        }
    }
    split.layoutSubtreeIfNeeded();
    applying.set(false);
}

/// The divider's point at the start of arranged view `i`, the pane's
/// container inset past it (`PaneHost::relayout`): the controller's split
/// view draws the divider after a sidebar over the next item's first
/// point (the two abut), where between plain items it has its own point.
/// The core gives every divider its own point.
fn leading_divider(split: &NSSplitView, i: usize) -> f64 {
    let views = split.arrangedSubviews();
    if i >= views.count() {
        return 0.0;
    }
    let start = views.objectAtIndex(i).frame().origin.x;
    let before = (0..i)
        .rev()
        .map(|j| views.objectAtIndex(j))
        .find(|v| !v.isHidden() && v.frame().size.width > 0.5);
    match before {
        Some(v) if (v.frame().origin.x + v.frame().size.width - start).abs() < 0.5 => {
            f64::from(SPLIT_DIVIDER_THICKNESS)
        }
        _ => 0.0,
    }
}

/// Whether `shown` is just `model` at `extent`: each pane but the last at
/// the size the contract's clamp shows it (`split_shown_sizes`), with the
/// model's collapsed states. A window resize leaves it so; a drag or the
/// toggle does not.
fn shows_model(shown: &[SplitPane], model: &[SplitPane], extent: f32) -> bool {
    if shown.len() != model.len() {
        return false;
    }
    let clamped = split_shown_sizes(model, extent);
    let last = shown.len().saturating_sub(1);
    shown
        .iter()
        .zip(model)
        .zip(&clamped)
        .enumerate()
        .all(|(i, ((s, m), c))| {
            s.collapsed == m.collapsed && (i == last || s.collapsed || (s.size - c).abs() < 0.5)
        })
}

/// How much narrower item `i`'s view is than its slot: macOS 26 floats a
/// sidebar's view inset in its slot; zero where the view fills it, or
/// while it is collapsed.
fn float_inset(split: &NSSplitView, item: &NSSplitViewItem, i: usize) -> f64 {
    let views = split.arrangedSubviews();
    if i >= views.count() || item.isCollapsed() {
        return 0.0;
    }
    let slot = views.objectAtIndex(i);
    let view = item.viewController(MainThreadMarker::from(split)).view();
    if slot.isHidden() || std::ptr::eq(&*slot, &*view) {
        return 0.0;
    }
    (slot.frame().size.width - view.frame().size.width).max(0.0)
}
