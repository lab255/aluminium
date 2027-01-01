//! The table's Objective-C classes: the scroll view and its clip view, the
//! `NSTableView` subclass that is its own data source and delegate, the row
//! and cell views, and the layer the hosted cells live in.
//!
//! Every callback here reads the table's cache and nothing else (`WAVE6.md`
//! §2.1, "Row requests", stage 1): no event, no model change. A callback
//! that finds the state borrowed (AppKit calling back from inside a native
//! call the table made) answers from what it can read without it. The one
//! exception is an accessibility client asking for a row out of view
//! (`super::row_for_client`), which starts the dispatcher itself when none
//! is running.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{CellKey, Event, RowRange, TableLook, WidgetId};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{
    define_class, msg_send, sel, AnyThread, ClassType, DefinedClass, MainThreadMarker,
    MainThreadOnly,
};
use objc2_app_kit::{
    NSAccessibility, NSBackgroundStyle, NSBezierPath, NSClipView, NSColor,
    NSControlTextEditingDelegate, NSEvent, NSResponder, NSScrollView, NSTableCellView,
    NSTableColumn, NSTableRowView, NSTableView, NSTableViewDataSource, NSTableViewDelegate,
    NSTextField, NSTrackingArea, NSTrackingAreaOptions, NSView,
};
use objc2_foundation::{
    NSIndexSet, NSInteger, NSNotification, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};

use super::super::app::Shared;
use super::super::window::FlippedView;
use super::Inner;

// ---------------------------------------------------------------------------
// The scroll view

pub(in super::super) struct ScrollIvars {
    /// Under opaque materials (tests): the band drawn behind the header,
    /// and its colour (`paint_header`).
    band: RefCell<Option<Retained<HeaderBand>>>,
}

define_class!(
    // SAFETY: NSScrollView has no subclassing requirements; the ivar is a
    // retained view and there is no `Drop` impl.
    #[unsafe(super(NSScrollView, NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumTableScroll"]
    #[ivars = ScrollIvars]
    pub(in super::super) struct TableScroll;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for TableScroll {}

    impl TableScroll {
        // The scroll bars overlay the rows whatever the system's "Show
        // scroll bars" setting, as on the cell grid (`cell_grid.rs`): a
        // legacy scroll bar would take its width from the rows, and the
        // core lays out the columns (and a list's trailing views) in the
        // widget's frame, so the last column would be cut under it. CI's
        // macOS runner shows legacy scroll bars (no trackpad). AppKit sets
        // the style again when the setting changes; this keeps it overlay.
        // SAFETY: overrides NSScrollView's setter with the same signature.
        #[unsafe(method(setScrollerStyle:))]
        fn set_scroller_style(&self, _style: objc2_app_kit::NSScrollerStyle) {
            // SAFETY: the superclass's setter, with a valid style.
            let _: () = unsafe {
                msg_send![super(self), setScrollerStyle: objc2_app_kit::NSScrollerStyle::Overlay]
            };
        }

        #[unsafe(method(tile))]
        fn tile(&self) {
            // SAFETY: the superclass implementation.
            let _: () = unsafe { msg_send![super(self), tile] };
            self.place_band();
        }
    }
);

impl TableScroll {
    pub(super) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ScrollIvars {
            band: RefCell::new(None),
        });
        // SAFETY: NSView's designated initializer on an allocated instance
        // with initialized ivars.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    /// Draw `color` behind the header, over the rows scrolled under it
    /// (tests, opaque materials: AppKit's header and the scroll edge
    /// effect behind it are materials a capture does not draw).
    pub(super) fn set_header_band(&self, color: Retained<NSColor>) {
        let band = self
            .ivars()
            .band
            .borrow_mut()
            .get_or_insert_with(|| HeaderBand::new(self.mtm()))
            .clone();
        band.ivars().color.replace(Some(color));
        band.setNeedsDisplay(true);
        self.place_band();
    }

    /// The band over the header's clip view's frame, just below it.
    fn place_band(&self) {
        let Some(band) = self.ivars().band.borrow().clone() else {
            return;
        };
        let header = self
            .documentView()
            .and_then(|v| v.downcast::<NSTableView>().ok())
            .and_then(|t| t.headerView());
        // The header's clip view: a subview of this scroll view, once it
        // has tiled.
        let this: &NSView = self;
        // SAFETY: `superview` is a plain property read on the main thread.
        let clip = header.and_then(|h| unsafe { h.superview() }).filter(|c| {
            unsafe { c.superview() }.is_some_and(|s| std::ptr::eq::<NSView>(&*s, this))
        });
        let Some(clip) = clip else {
            band.removeFromSuperview();
            return;
        };
        let subviews = self.subviews();
        let at = |v: &NSView| subviews.iter().position(|s| std::ptr::eq::<NSView>(&*s, v));
        let below = matches!((at(&band), at(&clip)), (Some(b), Some(c)) if b + 1 == c);
        if !below {
            band.removeFromSuperview();
            self.addSubview_positioned_relativeTo(
                &band,
                objc2_app_kit::NSWindowOrderingMode::Below,
                Some(&clip),
            );
        }
        if band.frame() != clip.frame() {
            band.setFrame(clip.frame());
        }
    }
}

pub(in super::super) struct BandIvars {
    color: RefCell<Option<Retained<NSColor>>>,
}

define_class!(
    // SAFETY: NSView has no subclassing requirements; the ivar is a
    // retained colour and there is no `Drop` impl.
    #[unsafe(super(NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumTableHeaderBand"]
    #[ivars = BandIvars]
    /// An opaque fill behind a table's header, for captures.
    pub(in super::super) struct HeaderBand;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for HeaderBand {}

    impl HeaderBand {
        // The band's own bounds: a dirty rect can reach past them (views
        // do not clip to their bounds), over the page around the table.
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            if let Some(color) = self.ivars().color.borrow().as_ref() {
                color.setFill();
                NSBezierPath::fillRect(self.bounds());
            }
        }

        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> Option<Retained<NSView>> {
            None
        }

        #[unsafe(method(isAccessibilityElement))]
        fn is_accessibility_element(&self) -> bool {
            false
        }
    }
);

impl HeaderBand {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(BandIvars {
            color: RefCell::new(None),
        });
        // SAFETY: NSView's designated initializer on an allocated instance
        // with initialized ivars.
        let band: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        band.setClipsToBounds(true);
        band
    }
}

// ---------------------------------------------------------------------------
// The clip view

pub(in super::super) struct TableClipIvars {
    pub(super) table: RefCell<Option<objc2::rc::Weak<AluTableView>>>,
}

define_class!(
    // SAFETY: NSClipView has no subclassing requirements; the ivar is a
    // weak reference and there is no `Drop` impl.
    #[unsafe(super(NSClipView, NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumTableClip"]
    #[ivars = TableClipIvars]
    pub(in super::super) struct TableClip;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for TableClip {}

    impl TableClip {
        // Every way the clip view moves (the wheel, the scroller, an
        // accessibility scroll, `scrollToPoint:`) posts that its bounds
        // changed, before AppKit lays out and draws the rows: the row step
        // runs then (`WAVE6.md` §2.1's AppKit row).
        #[unsafe(method(aluTableClipMoved:))]
        fn clip_moved(&self, _notification: &NSNotification) {
            let table = self.ivars().table.borrow().as_ref().and_then(|t| t.load());
            if let Some(table) = table {
                super::native_scrolled(&table);
            }
        }
    }
);

impl TableClip {
    pub(super) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TableClipIvars {
            table: RefCell::new(None),
        });
        // SAFETY: NSView's designated initializer on an allocated instance
        // with initialized ivars.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }
}

// ---------------------------------------------------------------------------
// The table view

pub(in super::super) struct TableIvars {
    pub(super) shared: Weak<Shared>,
    pub(super) id: WidgetId,
    pub(super) inner: RefCell<Inner>,
    /// The row count, read without the borrow (`numberOfRowsInTableView:`
    /// may come while a mutation holds it).
    pub(super) count: Cell<u32>,
    /// The estimate, for the same reason.
    pub(super) estimate: Cell<f64>,
    /// Set while the table changes its own selection or scroll position:
    /// the delegate's report of it is no user's.
    pub(super) syncing: Cell<bool>,
    /// Whether rows can be selected at all (`TableSelection::None` takes
    /// clicks without selecting).
    pub(super) selects: Cell<bool>,
    /// The press of a row is offered (`AccessibilityActions`).
    pub(super) pressed: Cell<bool>,
    /// Placeholders a callback built: a row it did not hold.
    pub(super) misses: Cell<u64>,
    /// The hosts of hosted cells, one per `CellKey` (`WAVE6.md` §2.1,
    /// "Hosted cells"), in `layer`.
    pub(super) hosts: RefCell<HashMap<CellKey, Retained<FlippedView>>>,
    pub(super) layer: RefCell<Option<Retained<HostLayer>>>,
    /// Hosted labels drawn in another colour than the core's.
    pub(super) recolored: RefCell<Vec<super::hosted_text::Recolored>>,
    /// The look rows are drawn with, when the core sent one.
    pub(super) look: RefCell<Option<Rc<TableLook>>>,
    /// The row under the pointer.
    pub(super) hovered: Cell<Option<u32>>,
    /// The tracking area for hover.
    pub(super) tracking: RefCell<Option<Retained<NSTrackingArea>>>,
}

define_class!(
    // SAFETY: NSTableView has no subclassing requirements; the ivars are
    // plain data and weak references, and there is no `Drop` impl.
    #[unsafe(super(NSTableView, objc2_app_kit::NSControl, NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumTableView"]
    #[ivars = TableIvars]
    pub(in super::super) struct AluTableView;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for AluTableView {}

    // SAFETY: no methods; a table delegate is also a text-editing one.
    unsafe impl NSControlTextEditingDelegate for AluTableView {}

    // SAFETY: the methods match the protocol's signatures.
    unsafe impl NSTableViewDataSource for AluTableView {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _table: &NSTableView) -> NSInteger {
            self.ivars().count.get() as NSInteger
        }
    }

    // SAFETY: the methods match the protocol's signatures.
    unsafe impl NSTableViewDelegate for AluTableView {
        #[unsafe(method(tableView:heightOfRow:))]
        fn height_of_row(&self, _table: &NSTableView, row: NSInteger) -> f64 {
            let Ok(row) = u32::try_from(row) else {
                return self.ivars().estimate.get().max(1.0);
            };
            match self.ivars().inner.try_borrow() {
                Ok(inner) => f64::from(inner.state.height_of(row)).max(1.0),
                Err(_) => self.ivars().estimate.get().max(1.0),
            }
        }

        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view_for(
            &self,
            _table: &NSTableView,
            column: Option<&NSTableColumn>,
            row: NSInteger,
        ) -> Option<Retained<NSView>> {
            match column {
                Some(column) => super::cell_view_for(self, column, row),
                None => None,
            }
        }

        #[unsafe(method_id(tableView:rowViewForRow:))]
        fn row_view_for(&self, _table: &NSTableView, row: NSInteger) -> Option<Retained<NSTableRowView>> {
            Some(super::row_view_for(self, row))
        }

        #[unsafe(method(tableView:shouldSelectRow:))]
        fn should_select_row(&self, _table: &NSTableView, _row: NSInteger) -> bool {
            self.ivars().selects.get()
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_did_change(&self, _notification: &NSNotification) {
            if !self.ivars().syncing.get() {
                super::native_selection_changed(self);
            }
        }

        #[unsafe(method(tableView:didClickTableColumn:))]
        fn did_click_column(&self, _table: &NSTableView, column: &NSTableColumn) {
            super::header_clicked(self, column);
        }

        #[unsafe(method(tableViewColumnDidResize:))]
        fn column_did_resize(&self, notification: &NSNotification) {
            if !self.ivars().syncing.get() {
                super::column_resized(self, notification);
            }
        }
    }

    impl AluTableView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        // A press: the row it is on is remembered before anything is
        // dispatched (the focus first, any handler may edit the rows),
        // then `NSTableView` tracks it natively, selecting as it goes.
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            super::pressed(self, event);
            // SAFETY: the superclass implementation.
            let _: () = unsafe { msg_send![super(self), mouseDown: event] };
            super::released(self, event);
        }

        // A context click is the window's (`context_menu.rs`, which sends
        // `RowMenuRequested`): the table shows no menu of its own.
        #[unsafe(method_id(menuForEvent:))]
        fn menu_for_event(&self, _event: &NSEvent) -> Option<Retained<objc2_app_kit::NSMenu>> {
            None
        }

        // Select All (Command-A, Edit ▸ Select All) is the core's: it knows
        // which rows nobody has built are disabled (`WAVE6.md` §2.1).
        #[unsafe(method(selectAll:))]
        fn select_all(&self, _sender: Option<&AnyObject>) {
            super::select_all(self);
        }

        // Keys reach the table only when the window's dispatch passed them
        // on (`keyboard.rs`, `Shared::table_key`): the ones the table
        // takes never get here, and those left are AppKit's (Tab).
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            if super::native_key_is_ours(event) {
                return;
            }
            // SAFETY: the superclass implementation.
            let _: () = unsafe { msg_send![super(self), keyDown: event] };
        }

        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            // SAFETY: the superclass implementation.
            let ok: bool = unsafe { msg_send![super(self), becomeFirstResponder] };
            if ok {
                super::focus_changed(self);
            }
            ok
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> bool {
            // SAFETY: the superclass implementation.
            let ok: bool = unsafe { msg_send![super(self), resignFirstResponder] };
            if ok {
                super::focus_changed(self);
            }
            ok
        }

        // The hosts lie over the rows: a press on one is the host's,
        // whatever order AppKit keeps the row views in.
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            // `point` is in the superview's coordinates.
            let local = self.convertPoint_fromView(point, unsafe { self.superview() }.as_deref());
            match self.host_at(local) {
                Some(hit) => Some(hit),
                // SAFETY: the superclass implementation.
                None => unsafe { msg_send![super(self), hitTest: point] },
            }
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            // SAFETY: the superclass implementation.
            let _: () = unsafe { msg_send![super(self), updateTrackingAreas] };
            if self.ivars().tracking.borrow().is_none() {
                let options = NSTrackingAreaOptions::MouseMoved
                    | NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveInKeyWindow
                    | NSTrackingAreaOptions::InVisibleRect;
                // SAFETY: a tracking area owned by this view, which is its
                // owner; `InVisibleRect` makes the rect ignored.
                let area = unsafe {
                    NSTrackingArea::initWithRect_options_owner_userInfo(
                        NSTrackingArea::alloc(),
                        NSRect::ZERO,
                        options,
                        Some(self),
                        None,
                    )
                };
                self.addTrackingArea(&area);
                self.ivars().tracking.replace(Some(area));
            }
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            let row = self.rowAtPoint(point);
            super::hover(self, u32::try_from(row).ok());
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            super::hover(self, None);
        }

        // A list is a list to assistive technology, as the composed list
        // is (`WAVE6.md` §3.6, `TableModel::semantics`): `NSTableView`
        // answers a client's `AXRole` itself, whatever role was set, so
        // both the property and the attribute say so.
        #[unsafe(method_id(accessibilityRole))]
        fn accessibility_role(&self) -> Option<Retained<NSString>> {
            match super::list_role(self) {
                Some(role) => Some(role),
                // SAFETY: the superclass implementation.
                None => unsafe { msg_send![super(self), accessibilityRole] },
            }
        }

        #[unsafe(method_id(accessibilityAttributeValue:))]
        fn accessibility_attribute_value(&self, attribute: &NSString) -> Option<Retained<AnyObject>> {
            let role = (attribute.to_string() == "AXRole")
                .then(|| super::list_role(self))
                .flatten();
            match role {
                Some(role) => Some(role.into()),
                // SAFETY: the superclass implementation, same argument.
                None => unsafe { msg_send![super(self), accessibilityAttributeValue: attribute] },
            }
        }

        #[unsafe(method(aluRowClicked:))]
        fn row_clicked(&self, _sender: Option<&AnyObject>) {
            super::clicked(self, 1);
        }

        #[unsafe(method(aluRowDoubleClicked:))]
        fn row_double_clicked(&self, _sender: Option<&AnyObject>) {
            super::clicked(self, 2);
        }
    }
);

impl AluTableView {
    /// The hosted view at `point`, in this view's coordinates.
    pub(super) fn host_at(&self, point: NSPoint) -> Option<Retained<NSView>> {
        let layer = self.ivars().layer.borrow().clone()?;
        let layer_view: &NSView = &layer;
        layer
            .hitTest(point)
            .filter(|hit| !std::ptr::eq::<NSView>(&**hit, layer_view))
    }

    pub(super) fn new(mtm: MainThreadMarker, shared: Weak<Shared>, id: WidgetId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TableIvars {
            shared,
            id,
            inner: RefCell::new(Inner::new()),
            count: Cell::new(0),
            estimate: Cell::new(24.0),
            syncing: Cell::new(false),
            selects: Cell::new(false),
            pressed: Cell::new(false),
            misses: Cell::new(0),
            hosts: RefCell::new(HashMap::new()),
            layer: RefCell::new(None),
            recolored: RefCell::new(Vec::new()),
            look: RefCell::new(None),
            hovered: Cell::new(None),
            tracking: RefCell::new(None),
        });
        // SAFETY: NSView's designated initializer on an allocated instance
        // with initialized ivars.
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        // SAFETY: the table is its own data source and delegate; both
        // properties are weak, and the view outlives neither role.
        unsafe {
            view.setDataSource(Some(ProtocolObject::from_ref(&*view)));
            view.setDelegate(Some(ProtocolObject::from_ref(&*view)));
            view.setTarget(Some(&view));
            view.setAction(Some(sel!(aluRowClicked:)));
            view.setDoubleAction(Some(sel!(aluRowDoubleClicked:)));
        }
        view
    }

    /// The table's state, borrowed mutably. Never held across a call into
    /// AppKit (see `Shared::apply_mutation`).
    pub(super) fn inner(&self) -> std::cell::RefMut<'_, Inner> {
        self.ivars().inner.borrow_mut()
    }

    pub(super) fn id(&self) -> WidgetId {
        self.ivars().id
    }

    pub(super) fn shared(&self) -> Option<Rc<Shared>> {
        self.ivars().shared.upgrade()
    }

    /// Change the native selection without reporting it.
    pub(super) fn set_native_selection(&self, ranges: &[RowRange]) {
        let set = objc2_foundation::NSMutableIndexSet::new();
        for r in ranges {
            set.addIndexesInRange(objc2_foundation::NSRange::new(
                r.first as usize,
                r.count as usize,
            ));
        }
        let was = self.ivars().syncing.replace(true);
        self.selectRowIndexes_byExtendingSelection(&set, false);
        self.ivars().syncing.set(was);
    }

    /// The native selection, as ranges.
    pub(super) fn native_ranges(&self) -> Vec<RowRange> {
        index_set_ranges(&self.selectedRowIndexes())
    }
}

/// The ranges of `set`, in order.
pub(super) fn index_set_ranges(set: &NSIndexSet) -> Vec<RowRange> {
    let mut out: Vec<RowRange> = Vec::new();
    let mut i = set.firstIndex();
    while i != objc2_foundation::NSNotFound as usize {
        let index = i as u32;
        match out.last_mut() {
            Some(last) if last.first + last.count == index => last.count += 1,
            _ => out.extend(RowRange::new(index, 1)),
        }
        i = set.indexGreaterThanIndex(i);
    }
    out
}

// ---------------------------------------------------------------------------
// The host layer

define_class!(
    // SAFETY: NSView has no subclassing requirements; no ivars and no
    // `Drop` impl.
    #[unsafe(super(NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumTableHostLayer"]
    /// One view over the rows, the size of the table view, holding every
    /// host: it scrolls with the rows and the clip view clips it to them.
    /// It takes no pointer input itself.
    pub(in super::super) struct HostLayer;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for HostLayer {}

    impl HostLayer {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            // SAFETY: the superclass implementation.
            let hit: Option<Retained<NSView>> = unsafe { msg_send![super(self), hitTest: point] };
            let this: &NSView = self;
            hit.filter(|v| !std::ptr::eq::<NSView>(&**v, this))
        }

        #[unsafe(method(isAccessibilityElement))]
        fn is_accessibility_element(&self) -> bool {
            false
        }
    }
);

impl HostLayer {
    pub(super) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSView's designated initializer on an allocated instance.
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        view.setWantsLayer(true);
        view
    }
}

// ---------------------------------------------------------------------------
// The row view

/// What a row view draws, beyond what `NSTableRowView` knows.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(super) struct RowPaint {
    pub(super) index: u32,
    pub(super) enabled: bool,
    pub(super) alternate: bool,
    pub(super) hovered: bool,
    pub(super) separator: bool,
}

pub(in super::super) struct RowViewIvars {
    pub(super) paint: Cell<RowPaint>,
    pub(super) look: RefCell<Option<Rc<TableLook>>>,
}

define_class!(
    // SAFETY: NSTableRowView has no subclassing requirements; the ivars
    // are plain data and there is no `Drop` impl.
    #[unsafe(super(NSTableRowView, NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumTableRowView"]
    #[ivars = RowViewIvars]
    pub(in super::super) struct AluRowView;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for AluRowView {}

    impl AluRowView {
        // With a look the row draws its own background: the row's, the
        // alternate row's, the hovered or the disabled one.
        #[unsafe(method(drawBackgroundInRect:))]
        fn draw_background(&self, rect: NSRect) {
            let look = self.ivars().look.borrow().clone();
            let Some(look) = look else {
                // SAFETY: the superclass implementation.
                let _: () = unsafe { msg_send![super(self), drawBackgroundInRect: rect] };
                return;
            };
            let paint = self.ivars().paint.get();
            let row = if !paint.enabled {
                look.disabled
            } else if paint.hovered && !self.isSelected() {
                look.hovered
            } else if paint.alternate {
                look.alternate
            } else {
                look.row
            };
            let bounds = self.bounds();
            fill(bounds, look.row_radius, &super::super::color::ns_color(row.background));
            if paint.separator && look.separator_width > 0.0 {
                let w = f64::from(look.separator_width);
                let line = NSRect::new(
                    NSPoint::new(bounds.origin.x, bounds.origin.y + bounds.size.height - w),
                    NSSize::new(bounds.size.width, w),
                );
                fill(line, 0.0, &super::super::color::ns_color(look.separator));
            }
        }

        #[unsafe(method(drawSelectionInRect:))]
        fn draw_selection(&self, rect: NSRect) {
            let look = self.ivars().look.borrow().clone();
            let Some(look) = look else {
                // SAFETY: the superclass implementation.
                let _: () = unsafe { msg_send![super(self), drawSelectionInRect: rect] };
                return;
            };
            let row = if self.isEmphasized() {
                look.selected
            } else {
                look.selected_unfocused
            };
            fill(
                self.bounds(),
                look.row_radius,
                &super::super::color::ns_color(row.background),
            );
        }

        // With a look the cells' colours come from it, never from AppKit's
        // inverted ("emphasized") text.
        #[unsafe(method(interiorBackgroundStyle))]
        fn interior_background_style(&self) -> NSBackgroundStyle {
            if self.ivars().look.borrow().is_some() {
                return NSBackgroundStyle::Normal;
            }
            // SAFETY: the superclass implementation.
            unsafe { msg_send![super(self), interiorBackgroundStyle] }
        }

        #[unsafe(method(setSelected:))]
        fn set_selected(&self, selected: bool) {
            // SAFETY: the superclass implementation.
            let _: () = unsafe { msg_send![super(self), setSelected: selected] };
            self.recolor();
        }

        #[unsafe(method(setEmphasized:))]
        fn set_emphasized(&self, emphasized: bool) {
            // SAFETY: the superclass implementation.
            let _: () = unsafe { msg_send![super(self), setEmphasized: emphasized] };
            self.recolor();
        }

        #[unsafe(method(didAddSubview:))]
        fn did_add_subview(&self, view: &NSView) {
            // SAFETY: the superclass implementation.
            let _: () = unsafe { msg_send![super(self), didAddSubview: view] };
            if let Some(cell) = view.downcast_ref::<AluCellView>() {
                cell.recolor(self);
            }
        }
    }
);

/// Fill `rect` in the current context, its corners rounded by `radius`.
fn fill(rect: NSRect, radius: f32, color: &NSColor) {
    color.setFill();
    if radius > 0.0 {
        let r = f64::from(radius);
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, r, r).fill();
    } else {
        NSBezierPath::fillRect(rect);
    }
}

impl AluRowView {
    pub(super) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RowViewIvars {
            paint: Cell::new(RowPaint::default()),
            look: RefCell::new(None),
        });
        // SAFETY: NSView's designated initializer on an allocated instance
        // with initialized ivars.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    pub(super) fn configure(&self, paint: RowPaint, look: Option<Rc<TableLook>>) {
        let changed = self.ivars().paint.replace(paint) != paint;
        let look_changed = {
            let mut slot = self.ivars().look.borrow_mut();
            let same = match (&*slot, &look) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
            *slot = look;
            !same
        };
        if changed || look_changed {
            self.setNeedsDisplay(true);
            self.recolor();
        }
    }

    /// Give every cell of this row its colours for the row's state.
    fn recolor(&self) {
        super::hosted_text::follow_row(self);
        for view in self.subviews().iter() {
            if let Some(cell) = view.downcast_ref::<AluCellView>() {
                cell.recolor(self);
            }
        }
    }

    /// The title and detail colours of a cell in this row now.
    pub(super) fn colors(&self) -> (Retained<NSColor>, Retained<NSColor>) {
        use super::super::color::ns_color;
        let paint = self.ivars().paint.get();
        let look = self.ivars().look.borrow().clone();
        match look {
            Some(look) => {
                let row = if !paint.enabled {
                    look.disabled
                } else if self.isSelected() {
                    if self.isEmphasized() {
                        look.selected
                    } else {
                        look.selected_unfocused
                    }
                } else if paint.hovered {
                    look.hovered
                } else if paint.alternate {
                    look.alternate
                } else {
                    look.row
                };
                (ns_color(row.title), ns_color(row.detail))
            }
            None if !paint.enabled => (
                NSColor::tertiaryLabelColor(),
                NSColor::quaternaryLabelColor(),
            ),
            None => (NSColor::labelColor(), NSColor::secondaryLabelColor()),
        }
    }
}

// ---------------------------------------------------------------------------
// The text of a cell

define_class!(
    // SAFETY: NSTextField has no subclassing requirements; no `Drop` impl.
    #[unsafe(super(NSTextField, objc2_app_kit::NSControl, NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumTableCellText"]
    /// AppKit's label, and where assistive technology presses the row: its
    /// `AXPress` is there while the table offers it and the row is enabled.
    ///
    /// It is not on the row or the cell. Their elements are AppKit's own
    /// stand-ins for the views: the row's passes no press or custom action on,
    /// and the cell's passes the press on and then tells the client that it
    /// failed (-25205), whatever the view answers, and a client that sees that
    /// may press again.
    pub(in super::super) struct AluCellText;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for AluCellText {}

    // SAFETY: the methods it overrides are below.
    unsafe impl NSAccessibility for AluCellText {}

    impl AluCellText {
        // SAFETY: overrides NSView's method with the same signature; the
        // argument is a selector.
        #[unsafe(method(isAccessibilitySelectorAllowed:))]
        fn is_accessibility_selector_allowed(&self, selector: Sel) -> bool {
            if selector == sel!(accessibilityPerformPress) {
                self.row_press().is_some()
            } else {
                // SAFETY: the superclass implementation, same argument.
                unsafe { msg_send![super(self), isAccessibilitySelectorAllowed: selector] }
            }
        }

        // SAFETY: as above, without arguments.
        #[unsafe(method(accessibilityPerformPress))]
        fn accessibility_perform_press(&self) -> bool {
            self.press_row()
        }
    }
);

impl AluCellText {
    /// An empty one.
    fn empty(_mtm: MainThreadMarker) -> Retained<Self> {
        // SAFETY: NSTextField's convenience constructor makes an instance of
        // the receiving class, which has no instance variables of its own.
        let text: Retained<Self> =
            unsafe { msg_send![Self::class(), labelWithString: objc2_foundation::ns_string!("")] };
        super::cells::set_up_label(&text);
        text
    }

    /// Press the row it is in; whether that was taken.
    fn press_row(&self) -> bool {
        let Some((shared, pressed)) = self.row_press() else {
            return false;
        };
        let taken = !shared.refuses(&pressed);
        shared.dispatch(pressed);
        taken
    }

    /// The press of the row it is in, if that may be pressed now.
    fn row_press(&self) -> Option<(Rc<Shared>, Event)> {
        // SAFETY: plain reads of this view's ancestors.
        let cell = unsafe { self.superview() }?
            .downcast::<AluCellView>()
            .ok()?;
        let mut above = unsafe { cell.superview() };
        let table = loop {
            match above?.downcast::<AluTableView>() {
                Ok(table) => break table,
                // SAFETY: as above.
                Err(view) => above = unsafe { view.superview() },
            }
        };
        super::row_press(&table, cell.shows().0?)
    }
}

// ---------------------------------------------------------------------------
// The cell view

pub(in super::super) struct CellViewIvars {
    /// The icon: a layer-backed view showing the symbol as its layer's
    /// contents, as a composed row's `Image` does (`lists-pair`).
    pub(super) icon: Retained<NSView>,
    pub(super) title: Retained<AluCellText>,
    pub(super) detail: Retained<AluCellText>,
    /// What it shows: the row's id (none for a placeholder) and index.
    pub(super) shows: Cell<(Option<aluminium_core::protocol::RowId>, u32)>,
    pub(super) layout: RefCell<super::cells::CellLayout>,
}

define_class!(
    // SAFETY: NSTableCellView has no subclassing requirements; the ivars
    // are retained subviews and plain data, and there is no `Drop` impl.
    #[unsafe(super(NSTableCellView, NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumTableCellView"]
    #[ivars = CellViewIvars]
    pub(in super::super) struct AluCellView;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for AluCellView {}

    impl AluCellView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(layout))]
        fn layout(&self) {
            // SAFETY: the superclass implementation.
            let _: () = unsafe { msg_send![super(self), layout] };
            self.place();
        }

        // The icon is rendered at the window's backing scale: again in a
        // window of another scale.
        #[unsafe(method(viewDidMoveToWindow))]
        fn view_did_move_to_window(&self) {
            // SAFETY: the superclass implementation.
            let _: () = unsafe { msg_send![super(self), viewDidMoveToWindow] };
            super::cells::tint_icon(self);
        }

        #[unsafe(method(viewDidChangeBackingProperties))]
        fn view_did_change_backing_properties(&self) {
            // SAFETY: the superclass implementation.
            let _: () = unsafe { msg_send![super(self), viewDidChangeBackingProperties] };
            super::cells::tint_icon(self);
        }

        // Without a look, the native selection's inverted text: the title
        // and detail follow the row's background style, as an
        // `NSTableCellView`'s own text field does.
        #[unsafe(method(setBackgroundStyle:))]
        fn set_background_style(&self, style: NSBackgroundStyle) {
            // SAFETY: the superclass implementation.
            let _: () = unsafe { msg_send![super(self), setBackgroundStyle: style] };
            if let Some(cell) = self.ivars().detail.cell() {
                cell.setBackgroundStyle(style);
            }
        }
    }
);

impl AluCellView {
    pub(super) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let icon = NSView::new(mtm);
        icon.setWantsLayer(true);
        let title = AluCellText::empty(mtm);
        let detail = AluCellText::empty(mtm);
        let this = Self::alloc(mtm).set_ivars(CellViewIvars {
            icon: icon.clone(),
            title: title.clone(),
            detail: detail.clone(),
            shows: Cell::new((None, 0)),
            layout: RefCell::new(super::cells::CellLayout::default()),
        });
        // SAFETY: NSView's designated initializer on an allocated instance
        // with initialized ivars.
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        view.addSubview(&icon);
        view.addSubview(&title);
        view.addSubview(&detail);
        // SAFETY: a subview of this view, retained by its ivars.
        unsafe { view.setTextField(Some(&title)) };
        view
    }

    /// Set the title and detail colours for `row`'s state.
    pub(super) fn recolor(&self, row: &AluRowView) {
        let (title, detail) = row.colors();
        let secondary = self.ivars().layout.borrow().secondary;
        let title_color = if secondary { detail.clone() } else { title };
        self.ivars().title.setTextColor(Some(&title_color));
        self.ivars().detail.setTextColor(Some(&detail));
        self.ivars().layout.borrow_mut().icon_tint = Some(title_color);
        super::cells::tint_icon(self);
    }

    /// The row id and index this view shows.
    pub(super) fn shows(&self) -> (Option<aluminium_core::protocol::RowId>, u32) {
        self.ivars().shows.get()
    }

    /// The title it shows.
    pub(super) fn title_text(&self) -> String {
        self.ivars().title.stringValue().to_string()
    }
}
