//! `WidgetKind::CellGrid` on AppKit (`WAVE6.md` §6.5 and §6.8, W6-E).
//!
//! The core owns the screen, the history, the selection, the copy text and
//! the key table from step 2 on. This module shows the viewport the core
//! sends, does step 1 of the key table (the text system), and reports what
//! the user does.
//!
//! # Views
//!
//! ```text
//! NSScrollView              the widget's frame; native scrolling
//! └── CellClip              an NSClipView that reports where it scrolled
//!     └── document          FlippedView, as tall as the history
//!         └── CellView      the viewport's rows, at the position of their
//!                           line; draws, takes the keys, is the a11y element
//! ```
//!
//! The document is as tall as every line the core keeps (`CellHistory`)
//! plus the padding under the screen's last whole row, so the scroller is
//! the history's. The `CellView` is only as tall as the viewport (the rows
//! that fit plus one) and sits where its first line (`top_line`) belongs.
//! When the user scrolls, the clip view moves at once to the pixel and
//! reports `CellScrolled` with the line at the top edge; until the core's
//! answer moves the view, what it does not cover shows the scroll view's
//! background (paint 0's), never a wrong line.
//!
//! # Drawing
//!
//! The view is layer-backed and redraws only the rows a patch changed
//! (`setNeedsDisplayInRect:` per row). Cells are placed on whole device
//! pixels: the core rounds the metrics up at the window's scale. Each
//! glyph is drawn at its cell's origin with Core Text (`CTFontDrawGlyphs`,
//! never the run's own advances, so no ligatures), from the font family
//! the core measured the cells in. A character the font lacks is drawn in
//! Core Text's fallback font, scaled down if it is wider than its cells.
//! Box drawing and block characters (U+2500 to U+259F) are geometry from
//! the core's `box_glyph`, so lines join at every scale. A cluster of more
//! than one scalar (an emoji sequence, a letter with marks) is drawn as one
//! Core Text line, scaled down to fit and clipped to its cells, which may
//! be the width the program gave it (`GridFrame::put_cluster`). An emoji's
//! image can be wider than its advance: every glyph not in a batch is
//! clipped to its cells.
//!
//! The cursor is paint 1: a block, bar or underline while the grid has
//! focus in the key window, an outline otherwise. It blinks when the core
//! says so, at the platform's insertion point rate, and is steady in a
//! capture. Marked text is drawn at the cursor, underlined, over the cells.
//!
//! # Keys
//!
//! The window's dispatch hands every key press in a focused grid to
//! [`Shared::cell_grid_key`] before anything else. Step 1 runs the press
//! through `interpretKeyEvents:`, so the input method, dead keys and the
//! layout see it. A press that comes back as `doCommandBySelector:` was not
//! consumed and goes on, with the original event, as `KeyDown`; whether the
//! core took it (`key_consumed`) decides whether it goes on to the window's
//! key equivalents, menus and default and cancel buttons. Every other
//! press was consumed by the text system, and only `insertText:` commits
//! text (`CellText`). Skipped by step 1: Command combinations, Option
//! combinations with `OptionAsMeta`, Control combinations the layout gives
//! no text for (unless the input method is composing), and every press in
//! a read-only grid.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use aluminium_core::cells::patch::{Cell as GridCell, CellGridState, PatchError, Received};
use aluminium_core::cells::{box_glyph, BoxCell, BoxPart, Quarter};
use aluminium_core::inspect::{CellsSnapshot, FrameTime, PresentedFrame, PresentedRow};
use aluminium_core::protocol::{
    CellMetrics, CellPaint, CellPatch, CursorShape, Event, FontFamily, FontWeight, Key, Modifiers,
    Mutation, PointerButton, PointerEvent, PointerPhase, Prop, TextPoint, Underline, WidgetId,
    PAINT_CURSOR, PAINT_DEFAULT, PAINT_SELECTION, PAINT_SELECTION_UNFOCUSED,
};
use aluminium_core::Figures;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityTextAreaRole, NSAttributedStringNSStringDrawing, NSClipView,
    NSColor, NSEvent, NSEventModifierFlags, NSFont, NSFontAttributeName, NSFontManager,
    NSForegroundColorAttributeName, NSGraphicsContext, NSResponder, NSScrollView,
    NSTextInputClient, NSUnderlineStyleAttributeName, NSView, NSWindow,
};
use objc2_core_foundation::{CFRange, CFRetained, CFString, CGAffineTransform, CGFloat, CGPoint};
use objc2_core_graphics::{CGColor, CGContext, CGGlyph, CGLineCap};
use objc2_core_text::CTFont;
use objc2_foundation::{
    NSArray, NSAttributedString, NSAttributedStringKey, NSDictionary, NSNumber, NSObjectProtocol,
    NSPoint, NSRange, NSRect, NSSize, NSString, NSTimer,
};

use super::app::Shared;
use super::color::ns_color;
use super::widget::{NativeWidget, WidgetEntry};
use super::window::FlippedView;

/// `NSNotFound`, as an `NSRange` location.
const NOT_FOUND: usize = isize::MAX as usize;

/// How many presented frames a grid keeps for the test driver before the
/// oldest go (`BackendTestDriver::presented`).
const PRESENTED_KEPT: usize = 4096;

/// How many frame times are kept for `BackendTestDriver::frame_times`.
const FRAME_TIMES_KEPT: usize = 4096;

// ---------------------------------------------------------------------------
// The widget

/// A cell grid's native parts.
pub(super) struct CellGrid {
    pub(super) scroll: Retained<NSScrollView>,
    pub(super) document: Retained<FlippedView>,
    pub(super) view: Retained<CellView>,
}

pub(super) fn create_cell_grid(
    mtm: MainThreadMarker,
    shared: Weak<Shared>,
    id: WidgetId,
) -> NativeWidget {
    let scroll: Retained<NSScrollView> = CellScroll::new(mtm).into_super();
    // Overlay scroll bars take no room from the cells (see `CellScroll`).
    scroll.setScrollerStyle(objc2_app_kit::NSScrollerStyle::Overlay);
    let clip = CellClip::new(mtm);
    scroll.setContentView(&clip);
    let document = FlippedView::new(mtm);
    let view = CellView::new(mtm, shared, id);
    document.addSubview(&view);
    scroll.setDocumentView(Some(&document));
    scroll.setHasVerticalScroller(true);
    scroll.setHasHorizontalScroller(false);
    scroll.setAutohidesScrollers(true);
    scroll.setDrawsBackground(true);
    // The rows are opaque; what they do not cover (the padding, or an
    // area scrolled to before the core's answer) is the terminal
    // background, set from paint 0.
    scroll.setBackgroundColor(&NSColor::textBackgroundColor());
    clip.ivars()
        .view
        .replace(Some(objc2::rc::Weak::from(&*view)));
    clip.setPostsBoundsChangedNotifications(true);
    // SAFETY: the selector is defined on `CellClip` and takes the
    // notification; the centre drops the observer when it deallocates, and
    // the name is AppKit's immutable constant.
    unsafe {
        objc2_foundation::NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &clip,
            objc2::sel!(aluCellClipMoved:),
            Some(objc2_app_kit::NSViewBoundsDidChangeNotification),
            Some(&clip),
        );
    }
    // The scroll view is not an element: the grid is.
    scroll.setAccessibilityElement(false);
    NativeWidget::CellGrid(Box::new(CellGrid {
        scroll,
        document,
        view,
    }))
}

/// A cell grid prop; false if `prop` is not one.
pub(super) fn apply_prop(entry: &mut WidgetEntry, prop: &Prop) -> bool {
    let NativeWidget::CellGrid(grid) = &entry.widget else {
        return false;
    };
    let view = &grid.view;
    match prop {
        Prop::CellMetrics(m) => {
            view.st().metrics = Some(*m);
            view.fonts_changed();
            grid.layout();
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
            if !on {
                view.reset_input_method(true);
            }
            view.setNeedsDisplay(true);
        }
        _ => return false,
    }
    true
}

impl CellGrid {
    /// Size the document to the history and place the rows at their line
    /// (see the module docs), keeping where the user scrolled when it
    /// still shows the core's top line.
    pub(super) fn layout(&self) {
        let clip = self.scroll.contentView();
        let clip_size = clip.bounds().size;
        let view = &self.view;
        let (h, rows, first, end, top, size) = {
            let st = view.st();
            let Some(m) = st.metrics else { return };
            let v = &st.grid.viewport;
            (
                f64::from(m.height),
                v.size.1,
                v.history.first_line,
                v.history.end_line,
                v.top_line,
                v.size,
            )
        };
        if h <= 0.0 || size.1 == 0 {
            return;
        }
        // The screen is the viewport less its extra row; what is left of
        // the clip view under it is padding.
        let screen_rows = f64::from(rows.saturating_sub(1));
        let padding = (clip_size.height - screen_rows * h).max(0.0);
        let lines = end.saturating_sub(first) as f64;
        let doc_height = (lines * h + padding).max(clip_size.height);
        let width = clip_size.width;
        let (old_first, old_top_y) = {
            let st = view.st();
            (st.laid_first, clip.bounds().origin.y)
        };
        // The line at the top edge now, by the numbering the document was
        // laid out in.
        let current = old_first.map(|f| f as f64 + old_top_y / h);
        let keep = current.filter(|c| c.floor() as u64 == top && c.is_finite());
        let target_line = keep.unwrap_or(top as f64);
        self.document.setFrameSize(NSSize::new(width, doc_height));
        let y = (top - first.min(top)) as f64 * h;
        let height = (f64::from(rows) * h + padding).max(f64::from(rows) * h);
        let frame = NSRect::new(NSPoint::new(0.0, y), NSSize::new(width, height));
        if view.frame() != frame {
            view.setFrame(frame);
        }
        view.st().laid_first = Some(first);
        let target_y =
            ((target_line - first as f64) * h).clamp(0.0, (doc_height - clip_size.height).max(0.0));
        if (clip.bounds().origin.y - target_y).abs() > 0.01 {
            view.st().scrolling_by_code = true;
            clip.scrollToPoint(NSPoint::new(0.0, target_y));
            self.scroll.reflectScrolledClipView(&clip);
            view.st().scrolling_by_code = false;
        }
    }
}

// ---------------------------------------------------------------------------
// The scroll view

define_class!(
    // SAFETY: NSScrollView has no subclassing requirements; no ivars and
    // no `Drop` impl.
    #[unsafe(super(NSScrollView, NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumCellScroll"]
    pub(super) struct CellScroll;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for CellScroll {}

    impl CellScroll {
        // The scroll bar overlays the cells whatever the system's "Show
        // scroll bars" setting: a legacy scroll bar would take its width
        // from the clip view, and the core sizes the grid (and counts a
        // fitting grid's columns) from the widget's frame, so the last
        // columns would be hidden under it. AppKit sets the style again
        // when the setting changes; this keeps it overlay.
        // SAFETY: overrides NSScrollView's setter with the same signature.
        #[unsafe(method(setScrollerStyle:))]
        fn set_scroller_style(&self, _style: objc2_app_kit::NSScrollerStyle) {
            // SAFETY: the superclass's setter, with a valid style.
            let _: () = unsafe {
                msg_send![super(self), setScrollerStyle: objc2_app_kit::NSScrollerStyle::Overlay]
            };
        }
    }
);

impl CellScroll {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSView's designated initializer on an allocated instance.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }
}

// ---------------------------------------------------------------------------
// The clip view

pub(super) struct CellClipIvars {
    view: RefCell<Option<objc2::rc::Weak<CellView>>>,
    /// Where the bounds were last reported, so a frame change alone is
    /// not a scroll.
    last_y: std::cell::Cell<Option<f64>>,
}

define_class!(
    // SAFETY: NSClipView has no subclassing requirements; the ivar is a
    // weak reference and there is no `Drop` impl.
    #[unsafe(super(NSClipView, NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumCellClip"]
    #[ivars = CellClipIvars]
    pub(super) struct CellClip;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for CellClip {}

    impl CellClip {
        // Every way the clip view moves (the wheel, the scroller, an
        // accessibility scroll, `scrollToPoint:`) posts
        // `NSViewBoundsDidChangeNotification`. Not `setBoundsOrigin:`:
        // the wheel's scrolling moves the bounds without calling it.
        // SAFETY: a notification observer's selector, one object argument.
        #[unsafe(method(aluCellClipMoved:))]
        fn bounds_changed(&self, _notification: &AnyObject) {
            let y = self.bounds().origin.y;
            if self.ivars().last_y.replace(Some(y)) == Some(y) {
                return;
            }
            let view = self.ivars().view.borrow().as_ref().and_then(|w| w.load());
            if let Some(view) = view {
                view.clip_moved(y);
            }
        }
    }
);

impl CellClip {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(CellClipIvars {
            view: RefCell::new(None),
            last_y: std::cell::Cell::new(None),
        });
        // SAFETY: NSView's designated initializer on an allocated instance
        // with initialized ivars.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }
}

// ---------------------------------------------------------------------------
// The view's state

/// The fonts a grid draws in: regular, bold, italic, bold italic.
struct Fonts {
    faces: [Retained<NSFont>; 4],
}

impl Fonts {
    fn new(size: f32, family: FontFamily) -> Self {
        let regular =
            crate::measure::system_font(size, FontWeight::REGULAR, family, Figures::Proportional);
        let bold =
            crate::measure::system_font(size, FontWeight::BOLD, family, Figures::Proportional);
        let manager =
            NSFontManager::sharedFontManager(MainThreadMarker::new().expect("main thread"));
        let italic_mask = objc2_app_kit::NSFontTraitMask::ItalicFontMask;
        let italic = manager.convertFont_toHaveTrait(&regular, italic_mask);
        let bold_italic = manager.convertFont_toHaveTrait(&bold, italic_mask);
        Self {
            faces: [regular, bold, italic, bold_italic],
        }
    }

    fn face(&self, paint: &CellPaint) -> &NSFont {
        &self.faces[Self::index(paint)]
    }

    fn index(paint: &CellPaint) -> usize {
        usize::from(paint.bold) + 2 * usize::from(paint.italic)
    }
}

/// An `NSFont` as the `CTFont` it is toll-free bridged to.
fn ct(font: &NSFont) -> &CTFont {
    // SAFETY: `NSFont` is toll-free bridged to `CTFont`.
    unsafe { &*(font as *const NSFont as *const CTFont) }
}

/// What a grid's view holds.
pub(super) struct GridState {
    grid: CellGridState,
    metrics: Option<CellMetrics>,
    family: FontFamily,
    fonts: Option<Fonts>,
    /// `CellInput`: takes text and keys.
    input: bool,
    option_as_meta: bool,
    enabled: bool,
    /// The button that is down, and where the pointer was last reported.
    held: Option<(PointerButton, (f32, f32))>,
    /// The input method's marked text, and the caret in it (characters).
    marked: Option<(String, usize)>,
    /// Set while `interpretKeyEvents:` runs: the command the text system
    /// handed back, which means the press was not consumed.
    command: Option<Sel>,
    in_text_system: bool,
    /// A press passed on to AppKit after the grid's dispatch: `keyDown:`
    /// forwards it up the responder chain.
    passing: bool,
    /// A `CellSnapshotRequested` owed to the core (`have`).
    snapshot_owed: Option<Option<u64>>,
    /// `PasteCells` requests not yet answered.
    pastes_owed: usize,
    /// A patch that broke the contract was logged.
    warned: bool,
    /// The history's first line the document was laid out with.
    laid_first: Option<u64>,
    /// The clip view is being moved by `layout`, not by the user.
    scrolling_by_code: bool,
    /// The cursor's blink phase: shown.
    blink_on: bool,
    blink_timer: Option<Retained<NSTimer>>,
    /// Frames drawn, kept while the test driver reads them.
    presented: Vec<PresentedFrame>,
    frame_times: Vec<FrameTime>,
    /// The UI-thread time spent taking the patches not yet drawn.
    pending_work: Option<Duration>,
    /// Events the grid sent, kept while the test driver records them
    /// (`MacosTestDriver::record_cells_events`).
    recorded: Option<Vec<Event>>,
    /// The cached accessibility text.
    a11y: Option<A11yText>,
    /// A scripted input method the native tests install
    /// (`MacosTestDriver::set_cells_input_context`).
    input_context: Option<Retained<objc2_app_kit::NSTextInputContext>>,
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
            held: None,
            marked: None,
            command: None,
            in_text_system: false,
            passing: false,
            snapshot_owed: None,
            pastes_owed: 0,
            warned: false,
            laid_first: None,
            scrolling_by_code: false,
            blink_on: true,
            blink_timer: None,
            presented: Vec::new(),
            frame_times: Vec::new(),
            pending_work: None,
            recorded: None,
            a11y: None,
            input_context: None,
        }
    }
}

pub(super) struct CellViewIvars {
    shared: Weak<Shared>,
    id: WidgetId,
    st: RefCell<GridState>,
}

thread_local! {
    /// Captures draw the cursor steady (§6.9): the driver turns blinking
    /// off around a capture.
    static STEADY: Cell<bool> = const { Cell::new(false) };
    /// When the driver started, for `FrameTime::presented`.
    static EPOCH: Instant = Instant::now();
}

/// Draw every cursor steady (shown) while `on`, for captures.
pub(super) fn set_steady_cursor(on: bool) {
    STEADY.with(|s| s.set(on));
}

// ---------------------------------------------------------------------------
// The view

define_class!(
    // SAFETY: NSView has no subclassing requirements; the ivars hold no
    // Objective-C state that needs a `Drop` beyond Rust's own.
    #[unsafe(super(NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumCellView"]
    #[ivars = CellViewIvars]
    pub(super) struct CellView;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for CellView {}

    impl CellView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool { true }

        #[unsafe(method(isOpaque))]
        fn is_opaque(&self) -> bool { true }

        // SAFETY: overrides NSResponder's method with the same signature.
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            self.st().enabled
        }

        #[unsafe(method(canBecomeKeyView))]
        fn can_become_key_view(&self) -> bool {
            self.st().enabled && !self.isHiddenOrHasHiddenAncestor()
        }

        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            // SAFETY: the superclass implementation.
            let ok: bool = unsafe { msg_send![super(self), becomeFirstResponder] };
            if ok {
                self.focus_changed();
            }
            ok
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> bool {
            // SAFETY: the superclass implementation.
            let ok: bool = unsafe { msg_send![super(self), resignFirstResponder] };
            if ok {
                // The input method is reset and marked text dropped
                // (§6.4): nothing reaches a program the user has left.
                self.reset_input_method(true);
                self.focus_changed();
            }
            ok
        }

        #[unsafe(method(viewDidMoveToWindow))]
        fn view_did_move_to_window(&self) {
            self.watch_key_window();
            self.update_blink();
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn view_did_change_effective_appearance(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidChangeEffectiveAppearance] };
            self.background_changed();
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(viewDidChangeBackingProperties))]
        fn view_did_change_backing_properties(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidChangeBackingProperties] };
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, dirty: NSRect) {
            self.draw(dirty);
        }

        // Keys reach the grid through the window's dispatch
        // (`Shared::cell_grid_key`); one AppKit sees afterwards goes up
        // the responder chain.
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            // SAFETY: the superclass implementation, same argument.
            let _: () = unsafe { msg_send![super(self), keyDown: event] };
        }

        #[unsafe(method_id(inputContext))]
        fn input_context(&self) -> Option<Retained<objc2_app_kit::NSTextInputContext>> {
            let scripted = self.st().input_context.clone();
            // SAFETY: the superclass implementation.
            scripted.or_else(|| unsafe { msg_send![super(self), inputContext] })
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if !self.st().enabled {
                return;
            }
            if let Some(window) = self.window() {
                window.makeFirstResponder(Some(self));
            }
            // What lost the focus may have told the app something, and that
            // may have shown a dialog, which ends the press.
            if self.shared().is_none_or(|shared| shared.refuse_change(self)) {
                return;
            }
            self.pointer(event, PointerPhase::Down);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            // The rest of a drag that is over.
            if self.st().held.is_none() {
                return;
            }
            // Dragging past an edge scrolls, natively.
            self.autoscroll(event);
            self.pointer(event, PointerPhase::Move);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            self.pointer(event, PointerPhase::Up);
        }

        #[unsafe(method(otherMouseDown:))]
        fn other_mouse_down(&self, event: &NSEvent) {
            self.pointer(event, PointerPhase::Down);
        }

        #[unsafe(method(otherMouseUp:))]
        fn other_mouse_up(&self, event: &NSEvent) {
            self.pointer(event, PointerPhase::Up);
        }

        // The Edit menu's standard actions, when chosen with the pointer:
        // the same as their keys, which the window's dispatch already
        // gives the grid before any menu (so they never come twice).
        #[unsafe(method(copy:))]
        fn copy_action(&self, _sender: Option<&AnyObject>) {
            self.menu_key('c');
        }

        #[unsafe(method(paste:))]
        fn paste_action(&self, _sender: Option<&AnyObject>) {
            self.menu_key('v');
        }

        #[unsafe(method(selectAll:))]
        fn select_all_action(&self, _sender: Option<&AnyObject>) {
            self.menu_key('a');
        }

        // ---- accessibility (§6.8) ----

        #[unsafe(method(isAccessibilityElement))]
        fn is_accessibility_element(&self) -> bool { true }

        #[unsafe(method(isAccessibilityEnabled))]
        fn is_accessibility_enabled(&self) -> bool { self.st().enabled }

        #[unsafe(method_id(accessibilityRole))]
        fn accessibility_role(&self) -> Option<Retained<NSString>> {
            // SAFETY: an immutable AppKit constant.
            Some(unsafe { NSAccessibilityTextAreaRole }.retain())
        }

        #[unsafe(method_id(accessibilityRoleDescription))]
        fn accessibility_role_description(&self) -> Option<Retained<NSString>> {
            Some(NSString::from_str("terminal"))
        }

        #[unsafe(method_id(accessibilityValue))]
        fn accessibility_value(&self) -> Option<Retained<AnyObject>> {
            // The whole text, history too, so the value agrees with the
            // number of characters and the ranges (§6.8: the text range
            // covers the history); the visible character range says which
            // part is on screen.
            self.a11y(|t| t.whole().clone())
                .map(|text| NSString::from_str(&text).into())
        }

        #[unsafe(method(accessibilityNumberOfCharacters))]
        fn accessibility_number_of_characters(&self) -> isize {
            self.a11y(|t| t.length_utf16 as isize).unwrap_or(0)
        }

        #[unsafe(method(accessibilityVisibleCharacterRange))]
        fn accessibility_visible_character_range(&self) -> NSRange {
            self.a11y(|t| t.visible_range()).unwrap_or(NSRange::new(0, 0))
        }

        #[unsafe(method(accessibilityInsertionPointLineNumber))]
        fn accessibility_insertion_point_line_number(&self) -> isize {
            self.a11y(|t| t.caret_line().map_or(-1, |l| l as isize)).unwrap_or(-1)
        }

        #[unsafe(method(accessibilitySelectedTextRange))]
        fn accessibility_selected_text_range(&self) -> NSRange {
            self.a11y(|t| t.selected_range()).unwrap_or(NSRange::new(0, 0))
        }

        #[unsafe(method(setAccessibilitySelectedTextRange:))]
        fn set_accessibility_selected_text_range(&self, range: NSRange) {
            let points = self.a11y(|t| {
                let start = t.point_at(range.location);
                let end = t.point_at(range.location + range.length);
                (start, end)
            });
            if let Some((start, end)) = points {
                self.send(Event::CellSelectRequested {
                    id: self.ivars().id,
                    start,
                    end,
                });
            }
        }

        #[unsafe(method_id(accessibilitySelectedText))]
        fn accessibility_selected_text(&self) -> Option<Retained<NSString>> {
            // As copying gives it: a wrapped line joins the next.
            self.a11y(|t| t.selected_string())
                .map(|text| NSString::from_str(&text))
        }

        #[unsafe(method(accessibilityLineForIndex:))]
        fn accessibility_line_for_index(&self, index: isize) -> isize {
            self.a11y(|t| t.line_for(index.max(0) as usize) as isize).unwrap_or(0)
        }

        #[unsafe(method(accessibilityRangeForLine:))]
        fn accessibility_range_for_line(&self, line: isize) -> NSRange {
            self.a11y(|t| t.range_for_line(line.max(0) as usize)).unwrap_or(NSRange::new(0, 0))
        }

        #[unsafe(method_id(accessibilityStringForRange:))]
        fn accessibility_string_for_range(&self, range: NSRange) -> Option<Retained<NSString>> {
            self.a11y(|t| t.string_for(range))
                .map(|text| NSString::from_str(&text))
        }

        #[unsafe(method(accessibilityFrameForRange:))]
        fn accessibility_frame_for_range(&self, range: NSRange) -> NSRect {
            let points = self.a11y(|t| {
                let start = t.point_at(range.location);
                // The last character's, for a range that has one.
                let last = t.point_at(range.location + range.length.saturating_sub(1));
                (start, last, range.length == 0)
            });
            match points.and_then(|(start, last, empty)| self.range_rect(start, last, empty)) {
                Some(rect) => self.screen_rect(rect),
                None => NSRect::ZERO,
            }
        }

        #[unsafe(method(accessibilityPerformPress))]
        fn accessibility_perform_press(&self) -> bool { false }
    }

    // SAFETY: the methods below have the protocol's signatures.
    unsafe impl NSTextInputClient for CellView {
        #[unsafe(method(insertText:replacementRange:))]
        fn insert_text(&self, string: &AnyObject, _replacement: NSRange) {
            let text = plain_string(string);
            self.inserted(text);
        }

        #[unsafe(method(doCommandBySelector:))]
        fn do_command_by_selector(&self, selector: Sel) {
            let mut st = self.st();
            if st.in_text_system {
                st.command = Some(selector);
            }
        }

        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        fn set_marked_text(&self, string: &AnyObject, selected: NSRange, _replacement: NSRange) {
            let text = plain_string(string);
            // The caret in characters, from UTF-16 units (§6.4).
            let caret = utf16_to_chars(&text, selected.location.min(utf16_len(&text)));
            self.marked(text, caret);
        }

        #[unsafe(method(unmarkText))]
        fn unmark_text(&self) {
            // The input method commits what it marked.
            let marked = self.st().marked.clone();
            if let Some((text, _)) = marked {
                self.inserted(text);
            }
        }

        #[unsafe(method(selectedRange))]
        fn selected_range(&self) -> NSRange {
            match &self.st().marked {
                Some((text, caret)) => NSRange::new(chars_to_utf16(text, *caret), 0),
                None => NSRange::new(0, 0),
            }
        }

        #[unsafe(method(markedRange))]
        fn marked_range(&self) -> NSRange {
            match &self.st().marked {
                Some((text, _)) => NSRange::new(0, utf16_len(text)),
                None => NSRange::new(NOT_FOUND, 0),
            }
        }

        #[unsafe(method(hasMarkedText))]
        fn has_marked_text(&self) -> bool {
            self.st().marked.is_some()
        }

        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        fn attributed_substring(
            &self,
            range: NSRange,
            actual: *mut NSRange,
        ) -> Option<Retained<NSAttributedString>> {
            let marked = self.st().marked.clone();
            marked.map(|marked| {
                let units: Vec<u16> = marked.0.encode_utf16().collect();
                let start = range.location.min(units.len());
                let end = (range.location.saturating_add(range.length)).min(units.len());
                if !actual.is_null() {
                    // SAFETY: AppKit passes a valid pointer or null.
                    unsafe { *actual = NSRange::new(start, end - start) };
                }
                let text = String::from_utf16_lossy(&units[start..end]);
                NSAttributedString::from_nsstring(&NSString::from_str(&text))
            })
        }

        #[unsafe(method_id(validAttributesForMarkedText))]
        fn valid_attributes_for_marked_text(&self) -> Retained<NSArray<NSAttributedStringKey>> {
            NSArray::new()
        }

        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        fn first_rect_for_character_range(&self, range: NSRange, actual: *mut NSRange) -> NSRect {
            if !actual.is_null() {
                // SAFETY: AppKit passes a valid pointer or null.
                unsafe { *actual = range };
            }
            self.screen_rect(self.candidate_rect(range.location))
        }

        #[unsafe(method(characterIndexForPoint:))]
        fn character_index_for_point(&self, _point: NSPoint) -> usize {
            NOT_FOUND
        }
    }
);

impl CellView {
    fn new(mtm: MainThreadMarker, shared: Weak<Shared>, id: WidgetId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(CellViewIvars {
            shared,
            id,
            st: RefCell::new(GridState::default()),
        });
        // SAFETY: NSView's designated initializer on an allocated instance
        // with initialized ivars.
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        view.setWantsLayer(true);
        // Redraw only what `setNeedsDisplayInRect:` names.
        view.setLayerContentsRedrawPolicy(
            objc2_app_kit::NSViewLayerContentsRedrawPolicy::OnSetNeedsDisplay,
        );
        view
    }

    fn st(&self) -> std::cell::RefMut<'_, GridState> {
        self.ivars().st.borrow_mut()
    }

    pub(super) fn id(&self) -> WidgetId {
        self.ivars().id
    }

    fn shared(&self) -> Option<Rc<Shared>> {
        self.ivars().shared.upgrade()
    }

    fn send(&self, event: Event) {
        self.record(&event);
        if let Some(shared) = self.shared() {
            shared.dispatch(event);
        }
    }

    /// Keep `event` for the test driver, if it records.
    pub(super) fn record(&self, event: &Event) {
        if let Some(recorded) = self.st().recorded.as_mut() {
            recorded.push(event.clone());
        }
    }

    /// Whether the grid has the keyboard: it is the first responder of the
    /// key window.
    fn has_focus(&self) -> bool {
        self.window().is_some_and(|w| {
            w.isKeyWindow()
                && w.firstResponder()
                    .is_some_and(|r| std::ptr::eq(Retained::as_ptr(&r).cast(), self))
        })
    }

    fn focus_changed(&self) {
        self.update_blink();
        self.invalidate_cursor();
    }

    fn fonts_changed(&self) {
        let mut st = self.st();
        st.fonts = st.metrics.map(|m| Fonts::new(m.font_size, st.family));
        drop(st);
        self.setNeedsDisplay(true);
    }

    /// Paint 0's background is the scroll view's, for what the rows do not
    /// cover.
    fn background_changed(&self) {
        let paint = self.st().grid.viewport.paints.get(&PAINT_DEFAULT).copied();
        let Some(paint) = paint else { return };
        let Some(background) = paint.background else {
            return;
        };
        if let Some(scroll) = self.enclosingScrollView() {
            scroll.setBackgroundColor(&ns_color(background));
        }
    }

    // ---- patches ----

    /// Take a patch from the core. Returns whether it was applied.
    pub(super) fn receive(&self, patch: &CellPatch) -> bool {
        let started = Instant::now();
        let before = {
            let st = self.st();
            Before::of(&st.grid.viewport)
        };
        let received = self.st().grid.receive(patch);
        match received {
            Ok(Received::Applied) => {
                {
                    let mut st = self.st();
                    st.snapshot_owed = None;
                    *st.pending_work.get_or_insert(Duration::ZERO) += started.elapsed();
                    st.a11y = None;
                }
                self.invalidate_patch(patch, &before);
                true
            }
            Ok(Received::RequestSnapshot { have }) => {
                self.st().snapshot_owed = Some(have);
                false
            }
            Ok(Received::Ignored) => false,
            Err(PatchError::Invalid(why)) => {
                let mut st = self.st();
                if !std::mem::replace(&mut st.warned, true) {
                    eprintln!(
                        "aluminium-macos: ignoring an invalid cell patch for {} (a core bug): {why}",
                        self.id()
                    );
                }
                false
            }
            Err(PatchError::MissingBase { have }) => {
                self.st().snapshot_owed = Some(have);
                false
            }
        }
    }

    /// Mark the rows a patch changed for drawing.
    fn invalidate_patch(&self, patch: &CellPatch, before: &Before) {
        let (size, paints_changed, cursor, selection_rows) = {
            let st = self.st();
            let v = &st.grid.viewport;
            (
                v.size,
                !patch.paints.is_empty(),
                v.cursor.map(|c| c.row),
                v.selection.iter().map(|s| s.row).collect::<Vec<_>>(),
            )
        };
        if patch.paints.iter().any(|(id, _)| *id == PAINT_DEFAULT) {
            self.background_changed();
        }
        if patch.is_snapshot() || paints_changed || size != before.size {
            self.setNeedsDisplay(true);
            return;
        }
        let mut rows: Vec<u16> = Vec::new();
        if let Some(shift) = patch.shift {
            rows.extend(shift.top..shift.bottom);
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
    }

    fn invalidate_row(&self, row: u16) {
        let Some(m) = self.st().metrics else {
            self.setNeedsDisplay(true);
            return;
        };
        let h = f64::from(m.height);
        let rect = NSRect::new(
            NSPoint::new(0.0, f64::from(row) * h),
            NSSize::new(self.bounds().size.width, h),
        );
        self.setNeedsDisplayInRect(rect);
    }

    fn invalidate_cursor(&self) {
        let (cursor, marked) = {
            let st = self.st();
            (st.grid.viewport.cursor, st.marked.is_some())
        };
        match cursor {
            Some(c) => self.invalidate_row(c.row),
            None if marked => self.setNeedsDisplay(true),
            None => {}
        }
    }

    /// What the grid owes the core, taken: a snapshot request, then pastes.
    pub(super) fn take_request(&self) -> Option<Event> {
        let id = self.id();
        let mut st = self.st();
        if let Some(have) = st.snapshot_owed.take() {
            // Asked once until a snapshot comes (§2.4).
            st.grid.awaiting_snapshot = true;
            return Some(Event::CellSnapshotRequested { id, have });
        }
        if st.pastes_owed > 0 {
            st.pastes_owed -= 1;
            drop(st);
            let text = self
                .shared()
                .and_then(|s| s.services.borrow().clipboard_text())
                .unwrap_or_default();
            return Some(Event::CellPaste { id, text });
        }
        None
    }

    pub(super) fn paste_requested(&self) {
        self.st().pastes_owed += 1;
    }

    // ---- scrolling ----

    fn clip_moved(&self, y: f64) {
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
        let (Some(h), Some(first)) = (h, first) else {
            return;
        };
        if h <= 0.0 {
            return;
        }
        let line = first as f64 + y / h;
        // From the run loop, not from inside a batch: AppKit may move the
        // clip view while a batch resizes it.
        let applying = self
            .shared()
            .is_some_and(|s| s.state.try_borrow().map_or(true, |st| st.applying));
        if applying {
            return;
        }
        self.send(Event::CellScrolled {
            id: self.id(),
            line,
        });
    }

    // ---- pointer ----

    fn pointer(&self, event: &NSEvent, phase: PointerPhase) {
        if !self.st().enabled {
            return;
        }
        let point = self.convertPoint_fromView(event.locationInWindow(), None);
        let button = match event.buttonNumber() {
            0 => PointerButton::Primary,
            1 => PointerButton::Secondary,
            _ => PointerButton::Middle,
        };
        let at = (point.x as f32, point.y as f32);
        let button = {
            let mut st = self.st();
            match (phase, st.held) {
                (PointerPhase::Down, None) => {
                    st.held = Some((button, at));
                    button
                }
                (PointerPhase::Up, Some((held, _))) if held == button => {
                    st.held = None;
                    button
                }
                (PointerPhase::Move, Some((held, _))) => {
                    st.held = Some((held, at));
                    held
                }
                // Another button while one is held, or the rest of a drag that
                // is over.
                _ => return,
            }
        };
        let click_count = match phase {
            PointerPhase::Down | PointerPhase::Up => {
                u32::try_from(event.clickCount()).unwrap_or(1).max(1)
            }
            _ => 0,
        };
        let pointer = PointerEvent::new(self.id(), phase, at.0, at.1)
            .button(Some(button))
            .modifiers(modifiers_of(event.modifierFlags()))
            .click_count(click_count);
        self.send(Event::Pointer(pointer));
    }

    /// The drag is over, and no release comes.
    fn cancel_press(&self) {
        let held = self.st().held.take();
        if let Some((button, (x, y))) = held {
            let over = PointerEvent::new(self.id(), PointerPhase::Cancel, x, y);
            self.send(Event::Pointer(over.button(Some(button))));
        }
    }

    fn menu_key(&self, c: char) {
        self.send(Event::KeyDown {
            id: self.id(),
            key: Key::Character(c),
            modifiers: Modifiers::META,
        });
    }

    // ---- text input (step 1) ----

    /// Whether step 1, the text system, sees `event` (see the module docs).
    fn text_system_takes(&self, event: &NSEvent) -> bool {
        let st = self.st();
        if !st.input || !st.enabled {
            return false;
        }
        let flags = event.modifierFlags();
        if flags.contains(NSEventModifierFlags::Command) {
            return false;
        }
        if st.marked.is_some() {
            return true;
        }
        if flags.contains(NSEventModifierFlags::Option) && st.option_as_meta {
            return false;
        }
        if flags.contains(NSEventModifierFlags::Control) {
            // A Control combination the layout gives text for (rare) is
            // text; one it gives a control character or nothing for is a
            // key for the program.
            let text = event
                .characters()
                .map(|s| s.to_string())
                .unwrap_or_default();
            return !text.is_empty()
                && !text.chars().any(|c| c.is_control() || is_function_char(c));
        }
        true
    }

    /// Run `event` through the text system. Returns whether it consumed
    /// the press.
    fn interpret(&self, event: &NSEvent) -> bool {
        {
            let mut st = self.st();
            st.command = None;
            st.in_text_system = true;
        }
        let events = NSArray::from_retained_slice(&[event.retain()]);
        self.interpretKeyEvents(&events);
        let mut st = self.st();
        st.in_text_system = false;
        st.command.take().is_none()
    }

    fn inserted(&self, text: String) {
        let was_marked = self.st().marked.take().is_some();
        let in_key = self.st().in_text_system;
        // A key's own text that is no text (a control or function key
        // character) is a command: the press goes on as a key.
        if in_key && !was_marked && text.chars().any(|c| c.is_control() || is_function_char(c)) {
            self.st().command = Some(sel!(noop:));
            return;
        }
        let id = self.id();
        if !text.is_empty() {
            self.send(Event::CellText { id, text });
        }
        if was_marked {
            self.send(Event::CellComposition {
                id,
                text: String::new(),
                caret: 0,
            });
            self.setNeedsDisplay(true);
        }
    }

    fn marked(&self, text: String, caret: usize) {
        let id = self.id();
        if text.is_empty() {
            // The input method emptied its marked text: a cancel.
            if self.st().marked.take().is_some() {
                self.send(Event::CellComposition {
                    id,
                    text: String::new(),
                    caret: 0,
                });
            }
        } else {
            self.st().marked = Some((text.clone(), caret));
            self.send(Event::CellComposition {
                id,
                text,
                caret: caret as u32,
            });
        }
        self.setNeedsDisplay(true);
    }

    /// Reset the input method and drop marked text; with `report`, tell the
    /// core the composition ended.
    pub(super) fn reset_input_method(&self, report: bool) {
        let had = self.st().marked.take().is_some();
        if let Some(context) = self.inputContext() {
            context.discardMarkedText();
        }
        if had {
            if report {
                self.send(Event::CellComposition {
                    id: self.id(),
                    text: String::new(),
                    caret: 0,
                });
            }
            self.setNeedsDisplay(true);
        }
    }

    /// Where the candidate window goes: below the cell the caret is in
    /// (§6.4), in view coordinates.
    fn candidate_rect(&self, _location: usize) -> NSRect {
        let st = self.st();
        let Some(m) = st.metrics else {
            return self.bounds();
        };
        let (row, column) = st
            .grid
            .viewport
            .cursor
            .map_or((0, 0), |c| (c.row, c.column));
        let before: u16 = st.marked.as_ref().map_or(0, |(text, caret)| {
            text.chars().take(*caret).map(char_cells).sum::<u16>()
        });
        let columns = st.grid.viewport.size.0.max(1);
        let column = (column + before).min(columns - 1);
        let (w, h) = (f64::from(m.width), f64::from(m.height));
        NSRect::new(
            NSPoint::new(f64::from(column) * w, f64::from(row) * h),
            NSSize::new(w, h),
        )
    }

    /// A rect in this view, in screen coordinates.
    fn screen_rect(&self, rect: NSRect) -> NSRect {
        let Some(window) = self.window() else {
            return NSRect::ZERO;
        };
        let in_window = self.convertRect_toView(rect, None);
        window.convertRectToScreen(in_window)
    }

    // ---- blinking ----

    fn watch_key_window(&self) {
        // The window's key state decides between the block and the
        // outline; AppKit redisplays the first responder as it changes,
        // which `update_blink` from `drawRect:` follows.
    }

    /// Start or stop the blink timer as the cursor asks for it.
    fn update_blink(&self) {
        let wants = {
            let st = self.st();
            st.grid.viewport.cursor.is_some_and(|c| c.blink)
        } && self.has_focus();
        let running = self.st().blink_timer.is_some();
        if wants == running {
            return;
        }
        if !wants {
            if let Some(timer) = self.st().blink_timer.take() {
                timer.invalidate();
            }
            self.st().blink_on = true;
            return;
        }
        let weak = objc2::rc::Weak::from(self);
        let period = blink_period();
        let block = block2::RcBlock::new(move |_timer: NonNull<NSTimer>| {
            if let Some(view) = weak.load() {
                view.blink();
            }
        });
        // SAFETY: a repeating timer on the main run loop; the block holds
        // the view weakly, and the timer is invalidated when it stops.
        let timer =
            unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(period, true, &block) };
        self.st().blink_timer = Some(timer);
    }

    fn blink(&self) {
        let still = {
            let st = self.st();
            st.grid.viewport.cursor.is_some_and(|c| c.blink)
        } && self.has_focus();
        if !still {
            self.update_blink();
            self.st().blink_on = true;
            self.invalidate_cursor();
            return;
        }
        {
            let mut st = self.st();
            st.blink_on = !st.blink_on;
        }
        self.invalidate_cursor();
    }

    // ---- drawing ----

    fn draw(&self, dirty: NSRect) {
        let started = Instant::now();
        let Some(context) = NSGraphicsContext::currentContext() else {
            return;
        };
        let cg = context.CGContext();
        let ctx = Some(&*cg);
        let focused = self.has_focus();
        let st = self.ivars().st.borrow();
        let Some(m) = st.metrics else {
            drop(st);
            return;
        };
        let Some(fonts) = st.fonts.as_ref() else {
            return;
        };
        let v = &st.grid.viewport;
        let (w, h) = (f64::from(m.width), f64::from(m.height));
        let scale = self.window().map_or(1.0, |w| w.backingScaleFactor()) as f32;
        // Colours, resolved for the view's appearance (drawing runs with it
        // current).
        let colors: BTreeMap<u32, (Retained<NSColor>, Option<Retained<NSColor>>)> = v
            .paints
            .iter()
            .map(|(id, p)| (*id, (ns_color(p.foreground), p.background.map(ns_color))))
            .collect();
        let cg_colors: BTreeMap<u32, (Retained<CGColor>, Option<Retained<CGColor>>)> = colors
            .iter()
            .map(|(id, (fg, bg))| (*id, (fg.CGColor(), bg.as_ref().map(|bg| bg.CGColor()))))
            .collect();
        let mut glyphs: HashMap<(usize, char), Option<(CGGlyph, f64)>> = HashMap::new();
        let default_bg = colors
            .get(&PAINT_DEFAULT)
            .and_then(|(_, bg)| bg.clone())
            .unwrap_or_else(NSColor::textBackgroundColor);
        CGContext::set_fill_color_with_color(ctx, Some(&default_bg.CGColor()));
        CGContext::fill_rect(ctx, dirty);
        if v.size.0 == 0 || v.size.1 == 0 || h <= 0.0 || w <= 0.0 {
            return;
        }
        let first_row = (dirty.origin.y / h).floor().max(0.0) as u16;
        let end_row = (((dirty.origin.y + dirty.size.height) / h).ceil() as u16).min(v.size.1);
        let selection = if focused {
            PAINT_SELECTION
        } else {
            PAINT_SELECTION_UNFOCUSED
        };
        let blink_on = st.blink_on || STEADY.with(Cell::get);
        reset_text_matrix(ctx);
        let mut drawn_rows = Vec::new();
        for row in first_row..end_row {
            let y = f64::from(row) * h;
            let cells = v.row(row);
            let selected: Vec<(u16, u16)> = v
                .selection
                .iter()
                .filter(|s| s.row == row)
                .map(|s| (s.first, s.first + s.count))
                .collect();
            let is_selected = |col: u16| selected.iter().any(|(a, b)| col >= *a && col < *b);
            // The paint each cell is drawn in: the selection's replaces
            // the cell's colours.
            let look = |col: u16, paint: u32| -> (u32, u32) {
                if is_selected(col) {
                    (selection, paint)
                } else {
                    (paint, paint)
                }
            };
            // Backgrounds: one fill for each run of cells with the same
            // background other than the default (already filled).
            let mut col = 0usize;
            while col < cells.len() {
                let (paint, _) = look(col as u16, cells[col].paint());
                let mut end = col + 1;
                while end < cells.len() && look(end as u16, cells[end].paint()).0 == paint {
                    end += 1;
                }
                if let Some(bg) = cg_colors.get(&paint).and_then(|(_, bg)| bg.as_ref()) {
                    if paint != PAINT_DEFAULT {
                        CGContext::set_fill_color_with_color(ctx, Some(bg));
                        CGContext::fill_rect(
                            ctx,
                            rect(col as f64 * w, y, (end - col) as f64 * w, h),
                        );
                    }
                }
                col = end;
            }
            // Text: runs of plain glyphs in one colour and face go to Core
            // Text at once, each glyph placed on its cell; anything else
            // (box drawing, fallback, clusters, a glyph wider than its
            // cells) is drawn on its own.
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
                let face = Fonts::index(paint);
                let cell_rect = rect(f64::from(col) * w, y, w * f64::from(span), h);
                let plain = single_char(text)
                    .filter(|c| !(0x2500..=0x259F).contains(&(*c as u32)))
                    .and_then(|c| {
                        *glyphs
                            .entry((face, c))
                            .or_insert_with(|| plain_glyph(ct(&fonts.faces[face]), c))
                    })
                    .filter(|(_, advance)| *advance <= cell_rect.size.width + 0.01);
                if let Some((glyph, advance)) = plain {
                    if batch.key != Some((colour_paint, face)) {
                        batch.flush(ctx, &fonts.faces, &cg_colors, y + f64::from(m.baseline));
                        batch.key = Some((colour_paint, face));
                    }
                    batch.glyphs.push(glyph);
                    let x = cell_rect.origin.x + ((cell_rect.size.width - advance) / 2.0).max(0.0);
                    batch.positions.push(CGPoint::new(x, 0.0));
                } else {
                    let fg = &colors[&colour_paint].0;
                    draw_text(ctx, fonts.face(paint), fg, text, cell_rect, &m, scale);
                }
                if paint.underline != Underline::None || paint.strikethrough {
                    let fg = &colors[&colour_paint].0;
                    draw_lines(ctx, fg, paint, cell_rect, &m, scale);
                }
            }
            batch.flush(ctx, &fonts.faces, &cg_colors, y + f64::from(m.baseline));
            // The cursor.
            if let Some(c) = v.cursor.filter(|c| c.row == row) {
                let span = if c.wide { 2.0 } else { 1.0 };
                let r = rect(f64::from(c.column) * w, y, w * span, h);
                let (fg, bg) = colors
                    .get(&PAINT_CURSOR)
                    .map(|(fg, bg)| (fg.clone(), bg.clone().unwrap_or_else(|| fg.clone())))
                    .unwrap_or_else(|| (NSColor::textBackgroundColor(), NSColor::textColor()));
                let px = 1.0 / f64::from(scale.max(1.0));
                if !focused {
                    // An outline while unfocused.
                    CGContext::set_stroke_color_with_color(ctx, Some(&bg.CGColor()));
                    CGContext::stroke_rect_with_width(ctx, inset(r, px / 2.0), px);
                } else if blink_on && st.marked.is_none() {
                    match c.shape {
                        CursorShape::Block => {
                            CGContext::set_fill_color_with_color(ctx, Some(&bg.CGColor()));
                            CGContext::fill_rect(ctx, r);
                            if let GridCell::Text { text, paint } | GridCell::Wide { text, paint } =
                                &cells[c.column as usize]
                            {
                                let style = v.paints.get(paint).copied().unwrap_or(CellPaint::new(
                                    aluminium_core::protocol::ColorValue::Rgba(
                                        aluminium_core::protocol::Rgba::rgb(0, 0, 0),
                                    ),
                                ));
                                draw_text(ctx, fonts.face(&style), &fg, text, r, &m, scale);
                            }
                        }
                        CursorShape::Bar => {
                            let bar = (2.0 * px).max(1.0_f64.min(w / 4.0));
                            CGContext::set_fill_color_with_color(ctx, Some(&bg.CGColor()));
                            CGContext::fill_rect(ctx, rect(r.origin.x, r.origin.y, bar, h));
                        }
                        _ => {
                            let line = (2.0 * px).max(1.0_f64.min(h / 8.0));
                            CGContext::set_fill_color_with_color(ctx, Some(&bg.CGColor()));
                            CGContext::fill_rect(
                                ctx,
                                rect(r.origin.x, r.origin.y + h - line, r.size.width, line),
                            );
                        }
                    }
                }
            }
            drawn_rows.push(row);
        }
        // Marked text, at the cursor, underlined, over the cells.
        if let (Some((text, _)), Some(c)) = (&st.marked, v.cursor) {
            let cells: u16 = text.chars().map(char_cells).sum();
            let r = rect(
                f64::from(c.column) * w,
                f64::from(c.row) * h,
                w * f64::from(cells.max(1)),
                h,
            );
            CGContext::set_fill_color_with_color(ctx, Some(&default_bg.CGColor()));
            CGContext::fill_rect(ctx, r);
            let fg = colors
                .get(&PAINT_DEFAULT)
                .map_or_else(NSColor::textColor, |(fg, _)| fg.clone());
            draw_string(&fonts.faces[0], &fg, text, r, &m, true);
        }
        // What the driver reads back (§9.7: each presented row against the
        // line it stands for).
        let top_edge = self
            .enclosingScrollView()
            .map(|s| s.contentView().bounds().origin.y - self.frame().origin.y)
            .unwrap_or(0.0);
        let visible = self.visibleRect();
        let rows: Vec<PresentedRow> = (0..v.size.1)
            .filter_map(|row| {
                let y = f64::from(row) * h - top_edge;
                let on = f64::from(row) * h + h > visible.origin.y
                    && f64::from(row) * h < visible.origin.y + visible.size.height;
                on.then(|| {
                    // A grid's row stands for a line: its index is the
                    // line number (saturating), its title the line's text.
                    let line = u32::try_from(v.top_line + u64::from(row)).unwrap_or(u32::MAX);
                    PresentedRow::new(line, None, y, h as f32, v.row_text(row))
                })
            })
            .collect();
        let revision = v.revision;
        drop(st);
        let mut st = self.st();
        let mut frame = PresentedFrame::default();
        frame.revision = revision;
        frame.rows = rows;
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
        drop(st);
        let _ = drawn_rows;
        self.update_blink();
    }

    /// The rect of the cell `point` falls in, if it is in the viewport.
    /// The cells of the characters from `start` to `last` (inclusive; only
    /// the caret's place when `empty`) on the rows in view: one line's run
    /// of cells, or the rows of several lines, full width but for the first
    /// and the last.
    fn range_rect(&self, start: TextPoint, last: TextPoint, empty: bool) -> Option<NSRect> {
        if empty || last < start {
            return self.cell_rect_for(start);
        }
        let (w, h, top, rows, columns) = {
            let st = self.st();
            let m = st.metrics?;
            let v = &st.grid.viewport;
            (
                f64::from(m.width),
                f64::from(m.height),
                v.top_line,
                u64::from(v.size.1),
                f64::from(v.size.0),
            )
        };
        // Only what is in view.
        let first_line = start.line.max(top);
        let last_line = last.line.min(top + rows.saturating_sub(1));
        if first_line > last_line {
            return None;
        }
        let start_x = if first_line == start.line {
            self.cell_rect_for(start)?.origin.x
        } else {
            0.0
        };
        let end_x = if last_line == last.line {
            let r = self.cell_rect_for(last)?;
            r.origin.x + r.size.width
        } else {
            columns * w
        };
        let (x0, x1) = if first_line == last_line {
            (start_x, end_x)
        } else {
            (0.0, columns * w)
        };
        Some(rect(
            x0,
            (first_line - top) as f64 * h,
            (x1 - x0).max(w),
            (last_line - first_line + 1) as f64 * h,
        ))
    }

    fn cell_rect_for(&self, point: TextPoint) -> Option<NSRect> {
        let st = self.st();
        let m = st.metrics?;
        let v = &st.grid.viewport;
        let row = point.line.checked_sub(v.top_line)?;
        if row >= u64::from(v.size.1) {
            return None;
        }
        let text = st.a11y.as_ref()?;
        // The character's cluster: two cells for a wide one.
        let (column, end) = text.text.text_line(point.line).map_or(
            (point.character as u16, point.character as u16 + 1),
            |l| {
                let column = l.column_of(point.character as usize);
                (column, l.cluster_end(column).max(column + 1))
            },
        );
        Some(rect(
            f64::from(column) * f64::from(m.width),
            row as f64 * f64::from(m.height),
            f64::from(end - column) * f64::from(m.width),
            f64::from(m.height),
        ))
    }

    // ---- accessibility text ----

    /// Run `f` on the published text, read from the core without the
    /// screen's lock (§6.8), and cached until it changes.
    fn a11y<R>(&self, f: impl FnOnce(&A11yText) -> R) -> Option<R> {
        let shared = self.shared()?;
        let text = shared.core.cell_text(self.id())?;
        let mut st = self.st();
        let fresh = st
            .a11y
            .as_ref()
            .is_none_or(|cached| !std::sync::Arc::ptr_eq(&cached.text, &text));
        if fresh {
            st.a11y = Some(A11yText::new(text));
        }
        st.a11y.as_ref().map(f)
    }

    // ---- readbacks for the test driver ----

    pub(super) fn snapshot(&self) -> CellsSnapshot {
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

    /// The accessible value, as the driver reads it: without the blank
    /// lines at the end.
    pub(super) fn accessible_text(&self) -> Option<String> {
        let text = self.a11y(|t| t.text.visible_text())?;
        Some(text.trim_end_matches('\n').to_string())
    }

    pub(super) fn take_presented(&self) -> Vec<PresentedFrame> {
        std::mem::take(&mut self.st().presented)
    }

    pub(super) fn take_frame_times(&self) -> Vec<FrameTime> {
        std::mem::take(&mut self.st().frame_times)
    }

    /// The marked text, while the input method composes.
    pub(super) fn marked_text(&self) -> Option<String> {
        self.st().marked.as_ref().map(|(t, _)| t.clone())
    }

    /// The scroll position, as the line at the top edge.
    pub(super) fn scrolled_line(&self) -> Option<f64> {
        let st = self.st();
        let h = f64::from(st.metrics?.height);
        let first = st.laid_first?;
        drop(st);
        let clip = self.enclosingScrollView()?.contentView();
        Some(first as f64 + clip.bounds().origin.y / h)
    }
}

/// The viewport's state before a patch, for invalidation.
struct Before {
    size: (u16, u16),
    cursor: Option<u16>,
    selection: Vec<u16>,
}

impl Before {
    fn of(v: &aluminium_core::cells::patch::CellViewport) -> Self {
        Self {
            size: v.size,
            cursor: v.cursor.map(|c| c.row),
            selection: v.selection.iter().map(|s| s.row).collect(),
        }
    }
}

// ---------------------------------------------------------------------------
// Drawing helpers

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn inset(r: NSRect, by: f64) -> NSRect {
    rect(
        r.origin.x + by,
        r.origin.y + by,
        (r.size.width - 2.0 * by).max(0.0),
        (r.size.height - 2.0 * by).max(0.0),
    )
}

/// Whether `c` is a character AppKit gives function keys (U+F700 to
/// U+F8FF).
fn is_function_char(c: char) -> bool {
    (0xF700..=0xF8FF).contains(&(c as u32))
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

/// Plain glyphs of one colour and face in a row, drawn with one
/// `CTFontDrawGlyphs`.
#[derive(Default)]
struct GlyphBatch {
    /// Colour paint, face index.
    key: Option<(u32, usize)>,
    glyphs: Vec<CGGlyph>,
    /// From the row's baseline, in text space.
    positions: Vec<CGPoint>,
}

impl GlyphBatch {
    fn flush(
        &mut self,
        ctx: Option<&CGContext>,
        faces: &[Retained<NSFont>; 4],
        colors: &BTreeMap<u32, (Retained<CGColor>, Option<Retained<CGColor>>)>,
        baseline: f64,
    ) {
        let Some((paint, face)) = self.key.take() else {
            return;
        };
        if self.glyphs.is_empty() {
            return;
        }
        if let Some((fg, _)) = colors.get(&paint) {
            CGContext::set_fill_color_with_color(ctx, Some(fg));
            // Glyph positions are in text space: flip it upright at the
            // baseline.
            CGContext::save_g_state(ctx);
            CGContext::translate_ctm(ctx, 0.0, baseline);
            CGContext::scale_ctm(ctx, 1.0, -1.0);
            // SAFETY: as many positions as glyphs.
            unsafe {
                ct(&faces[face]).draw_glyphs(
                    NonNull::new(self.glyphs.as_mut_ptr()).expect("glyphs"),
                    NonNull::new(self.positions.as_mut_ptr()).expect("positions"),
                    self.glyphs.len(),
                    ctx.expect("context"),
                )
            };
            CGContext::restore_g_state(ctx);
        }
        self.glyphs.clear();
        self.positions.clear();
    }
}

/// The one character of `text`, if it has one.
fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let c = chars.next()?;
    chars.next().is_none().then_some(c)
}

/// `c`'s glyph in `font` and its advance, if the font has it.
fn plain_glyph(font: &CTFont, c: char) -> Option<(CGGlyph, f64)> {
    let mut units = [0u16; 2];
    let count = c.encode_utf16(&mut units).len();
    let mut glyphs = [0 as CGGlyph; 2];
    // SAFETY: both buffers hold `count` entries.
    let found = unsafe {
        font.glyphs_for_characters(
            NonNull::new(units.as_mut_ptr()).expect("a buffer"),
            NonNull::new(glyphs.as_mut_ptr()).expect("a buffer"),
            count as isize,
        )
    };
    if !found || glyphs[0] == 0 || count != 1 {
        return None;
    }
    let mut advance = objc2_core_foundation::CGSize::new(0.0, 0.0);
    // SAFETY: one glyph, one advance.
    unsafe {
        font.advances_for_glyphs(
            objc2_core_text::CTFontOrientation::Horizontal,
            NonNull::from(&mut glyphs[0]),
            &mut advance,
            1,
        );
    }
    Some((glyphs[0], advance.width))
}

/// Draw one cell's `text` in `cell` (one or two cells wide): a box glyph
/// as geometry, a single character from `font` or its fallback, a cluster
/// as one Core Text line.
fn draw_text(
    ctx: Option<&CGContext>,
    font: &NSFont,
    color: &NSColor,
    text: &str,
    cell: NSRect,
    m: &CellMetrics,
    scale: f32,
) {
    let mut chars = text.chars();
    let Some(first) = chars.next() else { return };
    let single = chars.next().is_none();
    if single && (0x2500..=0x259F).contains(&(first as u32)) {
        draw_box(ctx, color, first, cell, m, scale);
        return;
    }
    if !single {
        draw_cluster(ctx, font, color, text, cell, m);
        return;
    }
    let mut units = [0u16; 2];
    let encoded = first.encode_utf16(&mut units);
    let count = encoded.len();
    let mut glyphs = [0 as CGGlyph; 2];
    let ct_font = ct(font);
    // SAFETY: both buffers hold `count` entries.
    let found = unsafe {
        ct_font.glyphs_for_characters(
            NonNull::new(units.as_mut_ptr()).expect("a buffer"),
            NonNull::new(glyphs.as_mut_ptr()).expect("a buffer"),
            count as isize,
        )
    };
    CGContext::set_fill_color_with_color(ctx, Some(&color.CGColor()));
    if found && glyphs[0] != 0 {
        draw_glyph(ctx, ct_font, glyphs[0], cell, m);
        return;
    }
    // Core Text's fallback for a character the font lacks.
    let string = CFString::from_str(&first.to_string());
    // SAFETY: the range lies within the string.
    let fallback: CFRetained<CTFont> =
        unsafe { ct_font.for_string(&string, CFRange::new(0, count as isize)) };
    // SAFETY: as above.
    let found = unsafe {
        fallback.glyphs_for_characters(
            NonNull::new(units.as_mut_ptr()).expect("a buffer"),
            NonNull::new(glyphs.as_mut_ptr()).expect("a buffer"),
            count as isize,
        )
    };
    if found && glyphs[0] != 0 {
        draw_glyph(ctx, &fallback, glyphs[0], cell, m);
    } else {
        draw_cluster(ctx, font, color, text, cell, m);
    }
}

/// The text matrix glyphs are drawn in. Not part of the graphics state:
/// whatever sets the text position (a `CTLine`, `drawAtPoint:`) moves it
/// for every glyph drawn after, so it is set back after each.
fn reset_text_matrix(ctx: Option<&CGContext>) {
    CGContext::set_text_matrix(
        ctx,
        CGAffineTransform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx: 0.0,
            ty: 0.0,
        },
    );
}

/// Draw `text`, a cluster (an emoji sequence, a letter with marks), as one
/// Core Text line with the font's fallback: on the cell's baseline,
/// centred in its cells, scaled down to fit them, and clipped to them.
fn draw_cluster(
    ctx: Option<&CGContext>,
    font: &NSFont,
    color: &NSColor,
    text: &str,
    cell: NSRect,
    m: &CellMetrics,
) {
    let Some(context) = ctx else { return };
    let font_obj: &AnyObject = font;
    let from_context = NSNumber::new_bool(true);
    let from_context_obj: &AnyObject = &from_context;
    // SAFETY: immutable Core Text and AppKit attribute names; an `NSString`
    // is a `CFString` (toll-free bridged), and `NSFontAttributeName` is
    // Core Text's font attribute.
    let keys: [&NSAttributedStringKey; 2] = unsafe {
        [
            NSFontAttributeName,
            &*(objc2_core_text::kCTForegroundColorFromContextAttributeName as *const CFString)
                .cast::<NSString>(),
        ]
    };
    let attributes = NSDictionary::from_slices(&keys, &[font_obj, from_context_obj]);
    // SAFETY: a font and a boolean, as their keys require.
    let string =
        unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(text), &attributes) };
    // SAFETY: an `NSAttributedString` is a `CFAttributedString` (toll-free
    // bridged); `string` outlives the reference.
    let cf: &objc2_core_foundation::CFAttributedString =
        unsafe { &*Retained::as_ptr(&string).cast() };
    // SAFETY: a valid attributed string.
    let line = unsafe { objc2_core_text::CTLine::with_attributed_string(cf) };
    // SAFETY: null pointers: only the width is wanted.
    let advance = unsafe {
        line.typographic_bounds(
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    let width = cell.size.width;
    let factor = if advance > width && advance > 0.0 {
        width / advance
    } else {
        1.0
    };
    let x = cell.origin.x + ((width - advance * factor) / 2.0).max(0.0);
    let baseline = cell.origin.y + f64::from(m.baseline);
    CGContext::save_g_state(ctx);
    CGContext::clip_to_rect(ctx, cell);
    CGContext::set_fill_color_with_color(ctx, Some(&color.CGColor()));
    // Text space is upright: flip it at the baseline.
    CGContext::translate_ctm(ctx, x, baseline);
    CGContext::scale_ctm(ctx, factor, -factor);
    reset_text_matrix(ctx);
    CGContext::set_text_position(ctx, 0.0, 0.0);
    // SAFETY: a valid line and context.
    unsafe { line.draw(context) };
    CGContext::restore_g_state(ctx);
    reset_text_matrix(ctx);
}

/// Draw `glyph` at the cell's origin and baseline; centred, and scaled down
/// to fit if it is wider than the cell.
fn draw_glyph(
    ctx: Option<&CGContext>,
    font: &CTFont,
    mut glyph: CGGlyph,
    cell: NSRect,
    m: &CellMetrics,
) {
    let mut advance = objc2_core_foundation::CGSize::new(0.0, 0.0);
    // SAFETY: one glyph, one advance.
    unsafe {
        font.advances_for_glyphs(
            objc2_core_text::CTFontOrientation::Horizontal,
            NonNull::from(&mut glyph),
            &mut advance,
            1,
        );
    }
    let baseline = cell.origin.y + f64::from(m.baseline);
    let width = cell.size.width;
    let fits = advance.width <= width + 0.01 || advance.width <= 0.0;
    if fits {
        // A glyph narrower than its cells (a wide character, or a
        // fallback) is centred in them.
        let x = cell.origin.x + ((width - advance.width) / 2.0).max(0.0);
        // Glyph positions are in text space: flip the space upright at
        // the baseline and draw at its origin. An emoji's image can be
        // wider than its advance: never past its cells.
        CGContext::save_g_state(ctx);
        CGContext::clip_to_rect(ctx, cell);
        CGContext::translate_ctm(ctx, x, baseline);
        CGContext::scale_ctm(ctx, 1.0, -1.0);
        let mut position = CGPoint::new(0.0, 0.0);
        // SAFETY: one glyph, one position.
        unsafe {
            font.draw_glyphs(
                NonNull::from(&mut glyph),
                NonNull::from(&mut position),
                1,
                ctx.expect("context"),
            )
        };
        CGContext::restore_g_state(ctx);
    } else {
        let factor = width / advance.width;
        CGContext::save_g_state(ctx);
        CGContext::clip_to_rect(ctx, cell);
        CGContext::translate_ctm(ctx, cell.origin.x, baseline);
        CGContext::scale_ctm(ctx, factor, -factor);
        let mut position = CGPoint::new(0.0, 0.0);
        // SAFETY: as above.
        unsafe {
            font.draw_glyphs(
                NonNull::from(&mut glyph),
                NonNull::from(&mut position),
                1,
                ctx.expect("context"),
            )
        };
        CGContext::restore_g_state(ctx);
    }
}

/// Draw `text` as one attributed string in `cell`, clipped to it: marked
/// text, underlined when `underline`.
fn draw_string(
    font: &NSFont,
    color: &NSColor,
    text: &str,
    cell: NSRect,
    m: &CellMetrics,
    underline: bool,
) {
    let font_obj: &AnyObject = font;
    let color_obj: &AnyObject = color;
    let underline_value = NSNumber::new_isize(1);
    let underline_obj: &AnyObject = &underline_value;
    // SAFETY: immutable AppKit attribute names.
    let mut keys: Vec<&NSAttributedStringKey> =
        unsafe { vec![NSFontAttributeName, NSForegroundColorAttributeName] };
    let mut values: Vec<&AnyObject> = vec![font_obj, color_obj];
    if underline {
        // SAFETY: as above.
        keys.push(unsafe { NSUnderlineStyleAttributeName });
        values.push(underline_obj);
    }
    let attributes = NSDictionary::from_slices(&keys, &values);
    // SAFETY: the attributes are fonts, colours and a number, as their
    // keys require.
    let string =
        unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(text), &attributes) };
    let ascent = font.ascender();
    let Some(context) = NSGraphicsContext::currentContext() else {
        return;
    };
    context.saveGraphicsState();
    objc2_app_kit::NSBezierPath::clipRect(cell);
    // `drawAtPoint:` places the line's top (flipped) at the point; the
    // baseline goes on the cell's.
    let point = NSPoint::new(
        cell.origin.x,
        cell.origin.y + f64::from(m.baseline) - ascent,
    );
    string.drawAtPoint(point);
    context.restoreGraphicsState();
    reset_text_matrix(Some(&context.CGContext()));
}

/// Underline and strikethrough across `cell`.
fn draw_lines(
    ctx: Option<&CGContext>,
    color: &NSColor,
    paint: &CellPaint,
    cell: NSRect,
    m: &CellMetrics,
    scale: f32,
) {
    if paint.underline == Underline::None && !paint.strikethrough {
        return;
    }
    let px = 1.0 / f64::from(scale.max(1.0));
    let thick = (f64::from(m.font_size) / 14.0).max(px);
    let thick = (thick / px).round().max(1.0) * px;
    CGContext::set_fill_color_with_color(ctx, Some(&color.CGColor()));
    let baseline = cell.origin.y + f64::from(m.baseline);
    let under = ((baseline + 2.0 * px) / px).round() * px;
    match paint.underline {
        Underline::None => {}
        Underline::Double => {
            CGContext::fill_rect(ctx, rect(cell.origin.x, under, cell.size.width, thick));
            CGContext::fill_rect(
                ctx,
                rect(cell.origin.x, under + 2.0 * thick, cell.size.width, thick),
            );
        }
        Underline::Curly => {
            CGContext::save_g_state(ctx);
            CGContext::clip_to_rect(ctx, cell);
            CGContext::set_stroke_color_with_color(ctx, Some(&color.CGColor()));
            CGContext::set_line_width(ctx, thick);
            CGContext::begin_path(ctx);
            let amp = thick * 1.5;
            let step = (cell.size.width / 4.0).max(1.0);
            let mut x = cell.origin.x;
            CGContext::move_to_point(ctx, x, under + amp);
            let mut up = true;
            while x < cell.origin.x + cell.size.width {
                x += step;
                CGContext::add_line_to_point(ctx, x, if up { under } else { under + 2.0 * amp });
                up = !up;
            }
            CGContext::stroke_path(ctx);
            CGContext::restore_g_state(ctx);
        }
        _ => CGContext::fill_rect(ctx, rect(cell.origin.x, under, cell.size.width, thick)),
    }
    if paint.strikethrough {
        let middle = ((cell.origin.y + f64::from(m.baseline) - f64::from(m.font_size) * 0.3) / px)
            .round()
            * px;
        CGContext::fill_rect(ctx, rect(cell.origin.x, middle, cell.size.width, thick));
    }
}

/// A box drawing or block character, from the core's geometry.
fn draw_box(
    ctx: Option<&CGContext>,
    color: &NSColor,
    c: char,
    cell: NSRect,
    m: &CellMetrics,
    scale: f32,
) {
    let parts = box_glyph(c, BoxCell::new(m.width, m.height, scale));
    let cg = color.CGColor();
    CGContext::save_g_state(ctx);
    CGContext::clip_to_rect(
        ctx,
        rect(
            cell.origin.x,
            cell.origin.y,
            f64::from(m.width),
            f64::from(m.height),
        ),
    );
    CGContext::set_fill_color_with_color(ctx, Some(&cg));
    CGContext::set_stroke_color_with_color(ctx, Some(&cg));
    let (ox, oy) = (cell.origin.x, cell.origin.y);
    for part in parts {
        match part {
            BoxPart::Rect {
                x,
                y,
                width,
                height,
                alpha,
            } => {
                CGContext::set_alpha(ctx, CGFloat::from(alpha));
                CGContext::fill_rect(
                    ctx,
                    rect(
                        ox + f64::from(x),
                        oy + f64::from(y),
                        f64::from(width),
                        f64::from(height),
                    ),
                );
                CGContext::set_alpha(ctx, 1.0);
            }
            BoxPart::Arc {
                cx,
                cy,
                radius,
                quarter,
                width,
            } => {
                CGContext::set_line_width(ctx, f64::from(width));
                CGContext::set_line_cap(ctx, CGLineCap::Butt);
                CGContext::begin_path(ctx);
                // Angles in the flipped (y-down) space.
                use std::f64::consts::{FRAC_PI_2, PI};
                let (start, end) = match quarter {
                    Quarter::TopLeft => (PI, PI + FRAC_PI_2),
                    Quarter::TopRight => (PI + FRAC_PI_2, 2.0 * PI),
                    Quarter::BottomRight => (0.0, FRAC_PI_2),
                    Quarter::BottomLeft => (FRAC_PI_2, PI),
                };
                CGContext::add_arc(
                    ctx,
                    ox + f64::from(cx),
                    oy + f64::from(cy),
                    f64::from(radius),
                    start,
                    end,
                    0,
                );
                CGContext::stroke_path(ctx);
            }
            BoxPart::Diagonal {
                x0,
                y0,
                x1,
                y1,
                width,
            } => {
                CGContext::set_line_width(ctx, f64::from(width));
                CGContext::set_line_cap(ctx, CGLineCap::Butt);
                CGContext::begin_path(ctx);
                CGContext::move_to_point(ctx, ox + f64::from(x0), oy + f64::from(y0));
                CGContext::add_line_to_point(ctx, ox + f64::from(x1), oy + f64::from(y1));
                CGContext::stroke_path(ctx);
            }
        }
    }
    CGContext::restore_g_state(ctx);
}

/// The platform's insertion point blink period, in seconds per phase.
fn blink_period() -> f64 {
    let defaults = objc2_foundation::NSUserDefaults::standardUserDefaults();
    let on = defaults.doubleForKey(&NSString::from_str("NSTextInsertionPointBlinkPeriodOn"));
    if on > 0.0 {
        on / 1000.0
    } else {
        0.5
    }
}

fn modifiers_of(flags: NSEventModifierFlags) -> Modifiers {
    let mut modifiers = Modifiers::NONE;
    for (flag, modifier) in [
        (NSEventModifierFlags::Shift, Modifiers::SHIFT),
        (NSEventModifierFlags::Control, Modifiers::CONTROL),
        (NSEventModifierFlags::Option, Modifiers::ALT),
        (NSEventModifierFlags::Command, Modifiers::META),
    ] {
        if flags.contains(flag) {
            modifiers |= modifier;
        }
    }
    modifiers
}

// ---------------------------------------------------------------------------
// Strings

/// The text of an `NSString` or `NSAttributedString` an input method
/// passes.
fn plain_string(string: &AnyObject) -> String {
    if let Some(attributed) = string.downcast_ref::<NSAttributedString>() {
        return attributed.string().to_string();
    }
    if let Some(s) = string.downcast_ref::<NSString>() {
        return s.to_string();
    }
    String::new()
}

/// UTF-16 units in `text`. ASCII (most of a terminal's text) is one unit
/// a byte, counted without walking the characters: a full history is 2 M
/// of them, and AppKit asks for each new text (§6.8's 20 ms).
fn utf16_len(text: &str) -> usize {
    if text.is_ascii() {
        return text.len();
    }
    text.encode_utf16().count()
}

/// The characters in the first `units` UTF-16 units of `text`.
fn utf16_to_chars(text: &str, units: usize) -> usize {
    if text.is_ascii() {
        return units.min(text.len());
    }
    let mut seen = 0;
    for (i, c) in text.chars().enumerate() {
        if seen >= units {
            return i;
        }
        seen += c.len_utf16();
    }
    text.chars().count()
}

/// The UTF-16 units in the first `chars` characters of `text`.
fn chars_to_utf16(text: &str, chars: usize) -> usize {
    if text.is_ascii() {
        return chars.min(text.len());
    }
    text.chars().take(chars).map(char::len_utf16).sum()
}

// ---------------------------------------------------------------------------
// The accessibility text (§6.8)

/// The published text with its offsets in UTF-16 units, as AppKit counts
/// them. The text is every line the core keeps, history included, each
/// followed by `\n` unless the program wrapped it onto the next (a soft
/// wrap joins, as Copy does); it is also the value, and the visible
/// character range is the lines in view. Offsets, ranges, lines and
/// bounds all count in this one text. An accessibility "line" is a row.
pub(super) struct A11yText {
    text: std::sync::Arc<aluminium_core::cells::CellText>,
    /// The line number of each line, and where it starts in UTF-16 units.
    starts: Vec<(u64, usize)>,
    /// Whether a `\n` follows each line: not after a wrapped one, nor
    /// after the last.
    breaks: Vec<bool>,
    length_utf16: usize,
    /// The whole text, made when first asked for.
    whole: std::cell::OnceCell<String>,
}

impl A11yText {
    fn new(text: std::sync::Arc<aluminium_core::cells::CellText>) -> Self {
        let mut starts = Vec::new();
        let mut breaks = Vec::new();
        let mut at = 0;
        {
            let mut lines = text.lines().peekable();
            while let Some((n, line)) = lines.next() {
                starts.push((n, at));
                at += utf16_len(&line.text);
                let newline = !line.wrapped && lines.peek().is_some();
                at += usize::from(newline);
                breaks.push(newline);
            }
        }
        Self {
            text,
            starts,
            breaks,
            length_utf16: at,
            whole: std::cell::OnceCell::new(),
        }
    }

    /// The whole text: the lines, each followed by its `\n` if it has one.
    fn whole(&self) -> &String {
        self.whole.get_or_init(|| {
            let mut out = String::with_capacity(self.length_utf16);
            for (&(n, _), &newline) in self.starts.iter().zip(&self.breaks) {
                out.push_str(self.text.line(n).unwrap_or(""));
                if newline {
                    out.push('\n');
                }
            }
            out
        })
    }

    /// The index of the line holding UTF-16 offset `offset`.
    fn line_for(&self, offset: usize) -> usize {
        match self
            .starts
            .binary_search_by(|(_, start)| start.cmp(&offset))
        {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    }

    fn range_for_line(&self, index: usize) -> NSRange {
        let Some(&(n, start)) = self.starts.get(index) else {
            return NSRange::new(self.length_utf16, 0);
        };
        let len = self.text.line(n).map_or(0, utf16_len);
        NSRange::new(start, len)
    }

    /// The selected text: the string for the selected range, which is
    /// what copying gives (a wrapped line joins the next).
    fn selected_string(&self) -> String {
        self.string_for(self.selected_range())
    }

    fn string_for(&self, range: NSRange) -> String {
        let end = (range.location.saturating_add(range.length)).min(self.length_utf16);
        let start = range.location.min(end);
        let mut out: Vec<u16> = Vec::new();
        let first = self.line_for(start);
        for (i, &(n, line_start)) in self.starts.iter().enumerate().skip(first) {
            if line_start > end {
                break;
            }
            let units: Vec<u16> = self.text.line(n).unwrap_or("").encode_utf16().collect();
            let newline = self.breaks[i].then_some(&10u16);
            // The line and its `\n`, if it has one.
            for (j, unit) in units.iter().chain(newline).enumerate() {
                let at = line_start + j;
                if at >= start && at < end {
                    out.push(*unit);
                }
            }
        }
        String::from_utf16_lossy(&out)
    }

    /// The UTF-16 offset of `point`.
    fn offset_of(&self, point: TextPoint) -> usize {
        let index = match self.starts.binary_search_by(|(n, _)| n.cmp(&point.line)) {
            Ok(i) => i,
            Err(0) => return 0,
            Err(_) => return self.length_utf16,
        };
        let (n, start) = self.starts[index];
        let line = self.text.line(n).unwrap_or("");
        start + chars_to_utf16(line, point.character as usize)
    }

    /// The point at UTF-16 offset `offset`.
    fn point_at(&self, offset: usize) -> TextPoint {
        let index = self.line_for(offset.min(self.length_utf16));
        let Some(&(n, start)) = self.starts.get(index) else {
            return TextPoint::new(self.text.first_line(), 0);
        };
        let line = self.text.line(n).unwrap_or("");
        TextPoint::new(n, utf16_to_chars(line, offset.saturating_sub(start)) as u32)
    }

    fn caret_line(&self) -> Option<usize> {
        let caret = self.text.caret?;
        self.starts
            .binary_search_by(|(n, _)| n.cmp(&caret.line))
            .ok()
    }

    fn selected_range(&self) -> NSRange {
        match self.text.selection {
            Some((start, end)) => {
                let (a, b) = (self.offset_of(start), self.offset_of(end));
                NSRange::new(a.min(b), a.abs_diff(b))
            }
            None => match self.text.caret {
                Some(caret) => NSRange::new(self.offset_of(caret), 0),
                None => NSRange::new(0, 0),
            },
        }
    }

    /// From the top line in view to the end of the last: as many lines as
    /// the screen has.
    fn visible_range(&self) -> NSRange {
        let top = self.text.view_line();
        let rows = self.text.end_line() - self.text.screen_line();
        let bottom = (top + rows).min(self.text.end_line()).saturating_sub(1);
        let start = self.offset_of(TextPoint::new(top, 0));
        let end = self.offset_of(TextPoint::new(bottom, u32::MAX));
        NSRange::new(start, end.saturating_sub(start))
    }
}

// ---------------------------------------------------------------------------
// The controller's side

impl Shared {
    /// The grid view of widget `id`, if it is a cell grid.
    pub(super) fn cell_view(&self, id: WidgetId) -> Option<Retained<CellView>> {
        match self.state.borrow().widgets.get(&id).map(|e| &e.widget) {
            Some(NativeWidget::CellGrid(grid)) => Some(grid.view.clone()),
            _ => None,
        }
    }

    /// `UpdateCells` and `PasteCells`; false for any other mutation.
    pub(super) fn apply_cells_mutation(&self, mutation: &Mutation) -> bool {
        match mutation {
            Mutation::UpdateCells { id, patch } => {
                let grid = {
                    let st = self.state.borrow();
                    match st.widgets.get(id).map(|e| &e.widget) {
                        Some(NativeWidget::CellGrid(grid)) => Some((
                            grid.view.clone(),
                            grid.scroll.clone(),
                            grid.document.clone(),
                        )),
                        _ => None,
                    }
                };
                let Some((view, scroll, document)) = grid else {
                    super::violation(format_args!(
                        "UpdateCells for {id}, which is not a cell grid"
                    ));
                    return true;
                };
                if view.receive(patch) {
                    CellGrid {
                        scroll,
                        document,
                        view: view.clone(),
                    }
                    .layout();
                    view.update_blink();
                }
                true
            }
            Mutation::PasteCells { id } => {
                match self.cell_view(*id) {
                    Some(view) => view.paste_requested(),
                    None => super::violation(format_args!(
                        "PasteCells for {id}, which is not a cell grid"
                    )),
                }
                true
            }
            _ => false,
        }
    }

    /// End the presses in the grids for which `ends` says so, with `Cancel`.
    pub(super) fn end_cells(self: &Rc<Self>, ends: impl Fn(&NSView, PointerButton) -> bool) {
        let held: Vec<Retained<CellView>> = {
            let st = self.state.borrow();
            let grids = st.widgets.values().filter_map(|e| match &e.widget {
                NativeWidget::CellGrid(grid) => Some(grid.view.clone()),
                _ => None,
            });
            let over = |view: &Retained<CellView>| {
                let held = view.st().held;
                held.is_some_and(|(button, _)| ends(view, button))
            };
            grids.filter(over).collect()
        };
        for view in held {
            view.cancel_press();
        }
    }

    /// After a batch: a grid that a modal surface has come over, or that is
    /// hidden or disabled, hears no more of a press.
    pub(super) fn end_lost_cells(self: &Rc<Self>) {
        let enabled = |view: &NSView| {
            let view = view.downcast_ref::<CellView>();
            view.is_none_or(|view| view.st().enabled)
        };
        self.end_cells(|view, button| {
            self.is_press_over(button) || view.isHiddenOrHasHiddenAncestor() || !enabled(view)
        });
    }

    /// The grids' requests, sent by the outer dispatcher after a batch
    /// (§2.4): a snapshot for a missing base, then the clipboard's text
    /// for each paste.
    pub(super) fn cell_grid_requests(self: &Rc<Self>) {
        loop {
            let views: Vec<Retained<CellView>> = {
                let st = self.state.borrow();
                st.widgets
                    .values()
                    .filter_map(|e| match &e.widget {
                        NativeWidget::CellGrid(grid) => Some(grid.view.clone()),
                        _ => None,
                    })
                    .collect()
            };
            let request = views.iter().find_map(|v| v.take_request());
            match request {
                Some(event) => self.dispatch(event),
                None => break,
            }
        }
    }

    /// A key press while a cell grid of `window` is the first responder
    /// (see the module docs). `None` when no grid is; otherwise whether the
    /// press was handled.
    pub(super) fn cell_grid_key(
        self: &Rc<Self>,
        window: &NSWindow,
        event: &NSEvent,
        native: &dyn Fn() -> bool,
    ) -> Option<bool> {
        let responder = window.firstResponder()?;
        let view = responder.downcast::<CellView>().ok()?;
        let id = view.id();
        if !self.can_focus(id) {
            return None;
        }
        let modal = self.topmost_modal(window);
        if !self.in_reach(window, modal.as_deref(), id) {
            // Behind a modal: the grid is inert, as any focused control.
            return None;
        }
        // Step 1, the text system.
        if view.text_system_takes(event) && view.interpret(event) {
            return Some(true);
        }
        // Steps 2 to 7, in the core.
        let pass_on = || {
            view.st().passing = true;
            let handled = native();
            view.st().passing = false;
            handled
        };
        let Some((key, modifiers)) = super::keyboard::key_of(event) else {
            return Some(pass_on());
        };
        let press = Event::KeyDown { id, key, modifiers };
        view.record(&press);
        let changes = self.modal_changes(window);
        self.dispatch(press);
        if self.core.key_consumed() {
            return Some(true);
        }
        // The reply ran app code: one that showed or closed a modal took
        // the key with it.
        if self.modal_changes(window) != changes {
            return Some(true);
        }
        Some(self.window_key(window, key, modifiers, modal.as_deref()) || pass_on())
    }
}

// ---------------------------------------------------------------------------
// The test driver's hooks

impl super::driver::MacosTestDriver {
    /// The grid view of cell grid `id`.
    pub(super) fn cell_view_of(&self, id: WidgetId) -> Result<Retained<CellView>, String> {
        self.shared
            .cell_view(id)
            .ok_or_else(|| format!("{id} is not a native cell grid"))
    }

    /// Type `text` into cell grid `id` as a text field is typed into by
    /// the driver (`NativeAction::SetText`): focus it, and the text system
    /// inserts the whole text at once (`insertText:replacementRange:`), so
    /// the program hears it as one `CellInput::Text`, as in the reference.
    /// [`type_cells_by_keys`](Self::type_cells_by_keys) presses keys.
    pub fn type_cells(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        let view = self.cell_view_of(id)?;
        if !self.focus_cell_view(&view) {
            return Err(format!("cell grid {id} cannot take focus"));
        }
        if !view.st().input {
            return Ok(());
        }
        let text = NSString::from_str(text);
        // SAFETY: the view implements NSTextInputClient.
        unsafe {
            let _: () =
                msg_send![&*view, insertText: &*text, replacementRange: NSRange::new(NOT_FOUND, 0)];
        }
        Ok(())
    }

    /// Type `text` into cell grid `id` as the user does: one key press per
    /// character, through the window's event dispatch and the text system
    /// (`interpretKeyEvents:`). Focuses the grid first.
    pub fn type_cells_by_keys(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        let view = self.cell_view_of(id)?;
        let window = view.window().ok_or("the grid is in no window")?;
        if !self.focus_cell_view(&view) {
            return Err(format!("cell grid {id} cannot take focus"));
        }
        let app = objc2_app_kit::NSApplication::sharedApplication(self.mtm);
        for c in text.chars() {
            let event = char_event(&window, c).ok_or_else(|| format!("no key event for {c:?}"))?;
            app.sendEvent(&event);
        }
        Ok(())
    }

    /// Focus the grid as a click does: its window becomes key (the app is
    /// activated if need be, as `key_press` does), then the grid its first
    /// responder. A first responder of a window that is not key is no
    /// focus to this backend, so the core would not hear it.
    pub(super) fn focus_cell_view(&mut self, view: &CellView) -> bool {
        let Some(window) = view.window() else {
            return false;
        };
        if !window.isKeyWindow() {
            let app = objc2_app_kit::NSApplication::sharedApplication(self.mtm);
            // Not the cooperative `activate` (macOS 14): it declines while
            // another app is frontmost, which a test run usually has.
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
            window.makeKeyAndOrderFront(None);
            aluminium_core::inspect::BackendTestDriver::pump(
                self,
                std::time::Duration::from_millis(300),
            );
        }
        if window
            .firstResponder()
            .is_some_and(|r| std::ptr::eq(Retained::as_ptr(&r).cast(), view))
        {
            return true;
        }
        window.makeFirstResponder(Some(view))
    }

    /// The input method marks `text` in cell grid `id`
    /// (`setMarkedText:selectedRange:replacementRange:`, as an input
    /// method calls it), the caret at its end.
    pub fn compose_cells(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        let view = self.cell_view_of(id)?;
        if !self.focus_cell_view(&view) {
            return Err(format!("cell grid {id} cannot take focus"));
        }
        if !view.st().input {
            return Err(format!(
                "cell grid {id} is read-only: it takes no composition"
            ));
        }
        let marked = NSString::from_str(text);
        // SAFETY: the view implements NSTextInputClient; an NSString is a
        // valid marked string.
        unsafe {
            let _: () = msg_send![
                &*view,
                setMarkedText: &*marked,
                selectedRange: NSRange::new(marked.length(), 0),
                replacementRange: NSRange::new(NOT_FOUND, 0)
            ];
        }
        Ok(())
    }

    /// The input method commits `text` in cell grid `id`
    /// (`insertText:replacementRange:`).
    pub fn commit_cells(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        let view = self.cell_view_of(id)?;
        if view.marked_text().is_none() {
            return Err(format!("no composition in progress in {id}"));
        }
        let text = NSString::from_str(text);
        // SAFETY: as in `compose_cells`.
        unsafe {
            let _: () =
                msg_send![&*view, insertText: &*text, replacementRange: NSRange::new(NOT_FOUND, 0)];
        }
        Ok(())
    }

    /// The input method cancels the composition in cell grid `id`: it
    /// empties its marked text and ends the composition.
    pub fn cancel_cells(&mut self, id: WidgetId) -> Result<(), String> {
        let view = self.cell_view_of(id)?;
        if view.marked_text().is_none() {
            return Err(format!("no composition in progress in {id}"));
        }
        let empty = NSString::from_str("");
        // SAFETY: as in `compose_cells`.
        unsafe {
            let _: () = msg_send![
                &*view,
                setMarkedText: &*empty,
                selectedRange: NSRange::new(0, 0),
                replacementRange: NSRange::new(NOT_FOUND, 0)
            ];
        }
        Ok(())
    }

    /// Scroll cell grid `id` as the user does with a trackpad, by `points`
    /// (positive: down, towards newer lines), in steps of precise pixel
    /// deltas through the window's event dispatch. Returns the line at the top edge after.
    pub fn scroll_cells_by(&mut self, id: WidgetId, points: f64) -> Result<f64, String> {
        let view = self.cell_view_of(id)?;
        let scroll = view.enclosingScrollView().ok_or("no scroll view")?;
        let window = view.window().ok_or("the grid is in no window")?;
        let centre = scroll.convertPoint_toView(
            NSPoint::new(
                scroll.bounds().size.width / 2.0,
                scroll.bounds().size.height / 2.0,
            ),
            None,
        );
        let steps = (points.abs() / 40.0).ceil().max(1.0) as usize;
        let per = points / steps as f64;
        for _ in 0..steps {
            wheel_at(&window, centre, -per)?;
            aluminium_core::inspect::BackendTestDriver::pump(
                self,
                std::time::Duration::from_millis(20),
            );
        }
        view.scrolled_line()
            .ok_or_else(|| "the grid has no layout".into())
    }

    /// The vertical scroller of cell grid `id`, as assistive apps reach it.
    pub fn cells_scroller(
        &self,
        id: WidgetId,
    ) -> Result<Retained<objc2_app_kit::NSScroller>, String> {
        self.cell_view_of(id)?
            .enclosingScrollView()
            .and_then(|s| s.verticalScroller())
            .ok_or_else(|| "the grid has no vertical scroller".into())
    }

    /// The line at the top edge of cell grid `id`'s view.
    pub fn cells_scrolled_line(&self, id: WidgetId) -> Result<f64, String> {
        self.cell_view_of(id)?
            .scrolled_line()
            .ok_or_else(|| "the grid has no layout".into())
    }

    /// The size of cell grid `id`'s cells in points (width, height), as
    /// the core's `CellMetrics` gave them.
    pub fn cells_cell_size(&self, id: WidgetId) -> Result<(f64, f64), String> {
        let view = self.cell_view_of(id)?;
        let st = view.st();
        let m = st.metrics.ok_or("the grid has no metrics yet")?;
        Ok((f64::from(m.width), f64::from(m.height)))
    }

    /// The text marked in cell grid `id`, while an input method composes.
    pub fn cells_marked_text(&self, id: WidgetId) -> Result<Option<String>, String> {
        Ok(self.cell_view_of(id)?.marked_text())
    }

    /// Whether cell grid `id` is the first responder of its window.
    pub fn cells_focused(&self, id: WidgetId) -> Result<bool, String> {
        let view = self.cell_view_of(id)?;
        Ok(view.window().is_some_and(|w| {
            w.firstResponder()
                .is_some_and(|r| std::ptr::eq(Retained::as_ptr(&r).cast(), &*view))
        }))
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

    /// Install `context` as cell grid `id`'s input context: a scripted
    /// input method for the native key tests. `None` restores AppKit's.
    pub fn set_cells_input_context(
        &mut self,
        id: WidgetId,
        context: Option<Retained<objc2_app_kit::NSTextInputContext>>,
    ) -> Result<(), String> {
        let view = self.cell_view_of(id)?;
        view.st().input_context = context;
        Ok(())
    }
}

/// A pixel scroll of `pixels` (positive: towards the top) at `at`, in
/// `window`'s coordinates, through the window's event dispatch.
fn wheel_at(window: &NSWindow, at: NSPoint, pixels: f64) -> Result<(), String> {
    use objc2_core_graphics::{CGEvent, CGScrollEventUnit};
    let event = CGEvent::new_scroll_wheel_event2(
        None,
        CGScrollEventUnit::Pixel,
        1,
        pixels.round() as i32,
        0,
        0,
    )
    .ok_or("no scroll event")?;
    // An `NSEvent` made from a `CGEvent` has no window, so its location is
    // the one on the screen, and the window's hit test takes that for its
    // own (as `MacosTestDriver::wheel` does). CoreGraphics counts from the
    // top of the screen with the menu bar.
    let top = objc2_app_kit::NSScreen::screens(window.mtm())
        .firstObject()
        .ok_or("no screen")?
        .frame()
        .size
        .height;
    CGEvent::set_location(Some(&event), NSPoint::new(at.x, top - at.y));
    let event = NSEvent::eventWithCGEvent(&event).ok_or("no NSEvent for the scroll")?;
    // A trackpad's scroll: pixel deltas AppKit takes as precise.
    if !event.hasPreciseScrollingDeltas() {
        return Err("the scroll event has no precise deltas".into());
    }
    window.sendEvent(&event);
    Ok(())
}

/// A key-down event typing `c` in `window`: the ANSI key code of the
/// character where it has one, and `c` as the event's characters, which
/// the text system reads.
fn char_event(window: &NSWindow, c: char) -> Option<Retained<NSEvent>> {
    let key = if c == ' ' {
        Key::Space
    } else {
        Key::Character(c.to_lowercase().next().unwrap_or(c))
    };
    let shift = c.is_uppercase() || "~!@#$%^&*()_+{}|:\"<>?".contains(c);
    let base = super::keyboard::key_event(
        window,
        key,
        if shift {
            Modifiers::SHIFT
        } else {
            Modifiers::NONE
        },
    )?;
    let text = NSString::from_str(&c.to_string());
    NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        objc2_app_kit::NSEventType::KeyDown,
        NSPoint::new(0.0, 0.0),
        base.modifierFlags(),
        0.0,
        window.windowNumber(),
        None,
        &text,
        &text,
        false,
        base.keyCode(),
    )
}
