//! `WidgetKind::LogView`: read-only, monospaced, append-only text.
//!
//! An `NSTextView` in a scroll view (`+[NSTextView scrollableTextView]`),
//! not editable but selectable, so the user can copy from it, in the
//! monospaced system font at the widget's `FontSize`, with the text
//! colour that follows the appearance.
//!
//! **Appending.** `AppendText` inserts only the new text at the end of the
//! text storage; nothing already shown is touched again. The layout
//! manager lays out non-contiguously, so a 10,000-line log stays
//! responsive: only what is on screen is laid out.
//!
//! **The line cap.** The view keeps the length of each line (in UTF-16
//! units, the text storage's indexing) in a queue, counting lines as the
//! core does (`str::split_inclusive('\n')`: an unterminated last line is a
//! line). After each append beyond `MaxLines`, the oldest lines are
//! deleted from the front of the storage, in one edit, at a cost of the
//! lines dropped, not of the log's length. When the user has scrolled up,
//! the text they are reading stays where it is on screen as lines above it
//! go.
//!
//! **Wrapping.** By default the text container tracks the view's width, so
//! long lines wrap. `Wrap(false)` is AppKit's horizontal-scrolling recipe:
//! the container is unbounded and does not track the view, the text view
//! resizes horizontally to its longest line, and the scroll view gets a
//! horizontal scroller (auto-hidden, as the vertical one is).
//!
//! **Following the tail.** With `FollowTail`, the view scrolls to the end
//! after an append, unless the user has scrolled away from the end: the
//! decision is taken from where the view is when the first append of a
//! batch arrives, so scrolling back to the end resumes following. The
//! scroll itself runs once per batch, from the run loop right after it
//! (`CFRunLoopPerformBlock`), however many appends the batch held. It
//! moves the view down only: the column the user scrolled to stays. A log
//! that was never laid out has no scroll position to judge, so it is
//! pinned to its end until its first follow at a size (text can arrive
//! before the first `SetFrame`).

use std::collections::VecDeque;
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{Prop, WidgetId};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AllocAnyThread, MainThreadMarker};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSColor, NSFont, NSFontAttributeName, NSFontWeightRegular,
    NSForegroundColorAttributeName, NSScrollView, NSTextView,
};
use objc2_core_foundation::{kCFRunLoopCommonModes, CFRunLoop};
use objc2_foundation::{
    NSAttributedString, NSAttributedStringKey, NSDictionary, NSPoint, NSRange, NSSize, NSString,
};

use super::app::Shared;
use super::widget::{NativeWidget, WidgetEntry};

/// A log view's native parts and its line bookkeeping.
pub(super) struct LogView {
    pub(super) scroll: Retained<NSScrollView>,
    pub(super) text: Retained<NSTextView>,
    /// Each line's length in UTF-16 units, oldest first, its `\n`
    /// included; the last may be unterminated (see `open`).
    lines: VecDeque<usize>,
    /// The last line has no `\n` yet: the next append continues it.
    open: bool,
    /// UTF-16 units in the storage (the sum of `lines`).
    length: usize,
    max_lines: u32,
    follow_tail: bool,
    /// Long lines wrap at the view's width (`Prop::Wrap`).
    wrap: bool,
    font_size: f32,
    attributes: Retained<NSDictionary<NSAttributedStringKey, AnyObject>>,
    /// A follow-the-tail scroll is queued for the end of the batch.
    scroll_queued: bool,
    /// New, or its text was replaced, while following: the view belongs at
    /// the end as soon as it has a size (a log opened on text it already
    /// holds, or sent before its first layout), whatever its scroll
    /// position says about the user.
    pin_end: bool,
    /// What crossed into the text storage, for tests: UTF-16 units
    /// inserted and deleted, and edits made.
    pub(super) stats: LogStats,
}

/// Counts of text storage operations, read by the native tests to show
/// that appending never re-sends what is already shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LogStats {
    pub inserted_units: u64,
    pub deleted_units: u64,
    pub edits: u64,
}

fn attributes(size: f32) -> Retained<NSDictionary<NSAttributedStringKey, AnyObject>> {
    // SAFETY: `NSFontWeightRegular` is an immutable AppKit constant.
    let font =
        NSFont::monospacedSystemFontOfSize_weight(f64::from(size), unsafe { NSFontWeightRegular });
    let colour = NSColor::textColor();
    let font: &AnyObject = &font;
    let colour: &AnyObject = &colour;
    // SAFETY: the attribute names are immutable AppKit constants.
    let keys: [&NSAttributedStringKey; 2] =
        unsafe { [NSFontAttributeName, NSForegroundColorAttributeName] };
    NSDictionary::from_slices(&keys, &[font, colour])
}

pub(super) fn create_log_view(mtm: MainThreadMarker) -> NativeWidget {
    let scroll = NSTextView::scrollableTextView(mtm);
    let text = scroll
        .documentView()
        .and_then(|view| view.downcast::<NSTextView>().ok())
        .expect("scrollableTextView holds a text view");
    text.setEditable(false);
    text.setSelectable(true);
    text.setRichText(false);
    text.setImportsGraphics(false);
    text.setAllowsUndo(false);
    text.setTextContainerInset(NSSize::new(4.0, 4.0));
    // SAFETY: plain property reads and writes on the main thread.
    unsafe {
        if let Some(layout) = text.layoutManager() {
            layout.setAllowsNonContiguousLayout(true);
        }
    }
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    let size = aluminium_core::style::DEFAULT_FONT_SIZE;
    let log = LogView {
        scroll,
        text,
        lines: VecDeque::new(),
        open: false,
        length: 0,
        max_lines: 0,
        follow_tail: true,
        wrap: true,
        font_size: size,
        attributes: attributes(size),
        scroll_queued: false,
        pin_end: true,
        stats: LogStats::default(),
    };
    log.text.setFont(Some(&monospaced(size)));
    NativeWidget::LogView(Box::new(log))
}

fn monospaced(size: f32) -> Retained<NSFont> {
    // SAFETY: `NSFontWeightRegular` is an immutable AppKit constant.
    NSFont::monospacedSystemFontOfSize_weight(f64::from(size), unsafe { NSFontWeightRegular })
}

/// UTF-16 lengths of `text` split as `split_inclusive('\n')`, and whether
/// its last piece is unterminated.
fn pieces(text: &str) -> (Vec<usize>, bool) {
    let lengths = text
        .split_inclusive('\n')
        .map(|piece| piece.encode_utf16().count())
        .collect();
    (lengths, !text.is_empty() && !text.ends_with('\n'))
}

impl LogView {
    /// The view's text, as the storage holds it.
    pub(super) fn string(&self) -> String {
        self.text.string().to_string()
    }

    /// How many lines the view holds, counted as the core counts them.
    pub(super) fn line_count(&self) -> usize {
        self.lines.len()
    }

    fn storage_edit(&mut self, edit: impl FnOnce(&objc2_app_kit::NSTextStorage)) {
        // SAFETY: a plain property read on the main thread.
        let Some(storage) = (unsafe { self.text.textStorage() }) else {
            return;
        };
        storage.beginEditing();
        edit(&storage);
        storage.endEditing();
        self.stats.edits += 1;
    }

    /// Replace everything (`Prop::Text`).
    fn set_text(&mut self, text: &str) {
        let attributed = self.attributed(text);
        self.storage_edit(|storage| {
            let all = NSRange::new(0, storage.length());
            storage.replaceCharactersInRange_withAttributedString(all, &attributed);
        });
        let (lines, open) = pieces(text);
        self.length = lines.iter().sum();
        self.stats.inserted_units += self.length as u64;
        self.lines = lines.into();
        self.open = open;
        self.pin_end = self.follow_tail;
        self.trim();
    }

    fn attributed(&self, text: &str) -> Retained<NSAttributedString> {
        // SAFETY: the dictionary holds attribute names mapped to values of
        // the types those attributes take (a font, a colour).
        unsafe {
            NSAttributedString::initWithString_attributes(
                NSAttributedString::alloc(),
                &NSString::from_str(text),
                Some(&self.attributes),
            )
        }
    }

    /// `AppendText`: insert `text` at the end, then apply the cap.
    fn append(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let attributed = self.attributed(text);
        self.storage_edit(|storage| storage.appendAttributedString(&attributed));
        let (mut lines, open) = pieces(text);
        let added: usize = lines.iter().sum();
        self.length += added;
        self.stats.inserted_units += added as u64;
        if self.open {
            if let (Some(last), Some(first)) = (self.lines.back_mut(), lines.first()) {
                *last += first;
                lines.remove(0);
            }
        }
        self.lines.extend(lines);
        self.open = open;
        self.trim();
    }

    /// Delete the oldest lines beyond `max_lines`, keeping what the user is
    /// reading in place when they are not at the end.
    fn trim(&mut self) {
        let max = self.max_lines as usize;
        if max == 0 || self.lines.len() <= max {
            return;
        }
        let drop = self.lines.len() - max;
        let units: usize = self.lines.drain(..drop).sum();
        let anchor = (!self.at_end()).then(|| self.top_anchor()).flatten();
        self.storage_edit(|storage| storage.deleteCharactersInRange(NSRange::new(0, units)));
        self.length -= units;
        self.stats.deleted_units += units as u64;
        if let Some((index, offset)) = anchor {
            // The line at the top of the view moved up by the text deleted
            // above it; scroll by as much, so it stays on screen. When it
            // was deleted itself, the new first line is at the top.
            let index = index.saturating_sub(units);
            if let Some(top) = self.char_top(index) {
                let y = (top + offset).max(0.0);
                let clip = self.scroll.contentView();
                clip.scrollToPoint(NSPoint::new(clip.bounds().origin.x, y));
                self.scroll.reflectScrolledClipView(&clip);
            }
        }
    }

    /// The character at the top of the visible rect, and how far below
    /// its line's top the visible rect starts.
    fn top_anchor(&self) -> Option<(usize, f64)> {
        let visible = self.scroll.documentVisibleRect();
        let index = self.text.characterIndexForInsertionAtPoint(visible.origin);
        let top = self.char_top(index)?;
        Some((index, visible.origin.y - top))
    }

    /// The top of the line holding character `index`, in the text view's
    /// (flipped) coordinates.
    fn char_top(&self, index: usize) -> Option<f64> {
        if index >= self.length {
            return None;
        }
        // SAFETY: plain reads of the text view's layout objects on the
        // main thread; the range is inside the storage.
        unsafe {
            let layout = self.text.layoutManager()?;
            let container = self.text.textContainer()?;
            let glyphs = layout.glyphRangeForCharacterRange_actualCharacterRange(
                NSRange::new(index, 1),
                std::ptr::null_mut(),
            );
            let rect = layout.boundingRectForGlyphRange_inTextContainer(glyphs, &container);
            Some(rect.origin.y + self.text.textContainerOrigin().y)
        }
    }

    /// Whether the view shows the end of the text (or all of it).
    pub(super) fn at_end(&self) -> bool {
        let visible = self.scroll.documentVisibleRect();
        let height = self.text.frame().size.height;
        visible.origin.y + visible.size.height >= height - 1.0
    }

    /// `Prop::Wrap`: wrap at the view's width, or lay each line out on
    /// one line and scroll sideways.
    fn set_wrap(&mut self, wrap: bool) {
        if self.wrap == wrap {
            return;
        }
        self.wrap = wrap;
        /// "Unbounded" for AppKit sizes, as `text.rs` uses.
        const UNBOUNDED: f64 = f32::MAX as f64;
        let text = &self.text;
        text.setMaxSize(NSSize::new(UNBOUNDED, UNBOUNDED));
        text.setHorizontallyResizable(!wrap);
        text.setAutoresizingMask(if wrap {
            NSAutoresizingMaskOptions::ViewWidthSizable
        } else {
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable
        });
        // SAFETY: the container is owned by the text view's text system,
        // which the view keeps alive; plain property writes on the main
        // thread.
        if let Some(container) = unsafe { text.textContainer() } {
            if wrap {
                let width = self.scroll.contentSize().width;
                container.setContainerSize(NSSize::new(width, UNBOUNDED));
                container.setWidthTracksTextView(true);
            } else {
                container.setWidthTracksTextView(false);
                container.setContainerSize(NSSize::new(UNBOUNDED, UNBOUNDED));
            }
        }
        if wrap {
            // Back to the clip view's width; the container follows it.
            let mut frame = text.frame();
            frame.size.width = self.scroll.contentSize().width;
            text.setFrame(frame);
        }
        self.scroll.setHasHorizontalScroller(!wrap);
        text.sizeToFit();
    }

    fn set_font_size(&mut self, size: f32) {
        self.font_size = size;
        self.attributes = attributes(size);
        self.text.setFont(Some(&monospaced(size)));
    }
}

/// Apply a prop that concerns log views.
pub(super) fn apply_prop(entry: &mut WidgetEntry, prop: Prop) {
    let NativeWidget::LogView(log) = &mut entry.widget else {
        return;
    };
    match prop {
        Prop::Text(text) => log.set_text(&text),
        Prop::MaxLines(max) => {
            log.max_lines = max;
            log.trim();
        }
        Prop::FollowTail(follow) => {
            log.follow_tail = follow;
            log.pin_end &= follow;
        }
        Prop::Wrap(wrap) => log.set_wrap(wrap),
        _ => {}
    }
}

/// `FontSize` on a log view: the monospaced system font at that size.
pub(super) fn update_font(entry: &mut WidgetEntry) {
    let size = entry.font_size;
    if let NativeWidget::LogView(log) = &mut entry.widget {
        if log.font_size != size {
            log.set_font_size(size);
        }
    }
}

impl Shared {
    /// `AppendText`.
    pub(super) fn append_log_text(self: &Rc<Self>, id: WidgetId, text: &str) {
        // The entry is taken out of the map while AppKit edits the view, as
        // for `SetProp` (see `apply_mutation`).
        let Some(mut entry) = self.state.borrow_mut().widgets.remove(&id) else {
            super::violation(format_args!("AppendText for unknown widget {id}"));
            return;
        };
        let mut queue = false;
        match &mut entry.widget {
            NativeWidget::LogView(log) => {
                // Decide before the text lands: at the end now (or already
                // following in this batch) means follow.
                let follow = log.follow_tail && (log.scroll_queued || log.pin_end || log.at_end());
                log.append(text);
                queue = follow && !log.scroll_queued;
                log.scroll_queued |= follow;
            }
            _ => super::violation(format_args!("AppendText for non-log-view {id}")),
        }
        self.state.borrow_mut().widgets.insert(id, entry);
        if queue {
            queue_follow(Rc::downgrade(self), id);
        }
    }

    /// After `SetFrame`: a log pinned to its end (see `pin_end`)
    /// scrolls there once the batch is laid out.
    pub(super) fn log_frame_changed(self: &Rc<Self>, id: WidgetId) {
        let queue = {
            let mut st = self.state.borrow_mut();
            match st.widgets.get_mut(&id).map(|e| &mut e.widget) {
                Some(NativeWidget::LogView(log)) if log.pin_end && !log.scroll_queued => {
                    log.scroll_queued = true;
                    true
                }
                _ => false,
            }
        };
        if queue {
            queue_follow(Rc::downgrade(self), id);
        }
    }

    /// Scroll log view `id` to its end, if a follow is still queued.
    fn follow_log(&self, id: WidgetId) {
        let target = {
            let mut st = self.state.borrow_mut();
            match st.widgets.get_mut(&id).map(|e| &mut e.widget) {
                Some(NativeWidget::LogView(log)) => {
                    let follow = std::mem::take(&mut log.scroll_queued);
                    // Pinned until a scroll to the end happens at a size.
                    if follow && log.scroll.frame().size.height > 0.0 {
                        log.pin_end = false;
                    }
                    follow.then(|| (log.scroll.clone(), log.text.clone(), log.length))
                }
                _ => None,
            }
        };
        if let Some((scroll, view, length)) = target {
            let clip = scroll.contentView();
            let column = clip.bounds().origin.x;
            // Lays out the end, so the view's height is right there.
            view.scrollRangeToVisible(NSRange::new(length, 0));
            // That also scrolled to the last line's start, and may stop
            // short of the bottom inset (`at_end` would then read as the
            // user having scrolled up): go to the very end, in the column
            // the user chose (or the last one there still is).
            let mut bounds = clip.bounds();
            bounds.origin.x = column;
            bounds.origin.y = view.frame().size.height - bounds.size.height;
            clip.scrollToPoint(clip.constrainBoundsRect(bounds).origin);
            scroll.reflectScrolledClipView(&clip);
        }
    }
}

/// Run [`Shared::follow_log`] from the main run loop once the current
/// batch is done.
fn queue_follow(shared: Weak<Shared>, id: WidgetId) {
    let Some(main) = CFRunLoop::main() else {
        return;
    };
    let block = RcBlock::new(move || {
        if let Some(shared) = shared.upgrade() {
            shared.follow_log(id);
        }
    });
    // SAFETY: called on the main thread for the main run loop; the mode is
    // CoreFoundation's immutable common-modes constant, and the run loop
    // copies the block.
    unsafe {
        main.perform_block(kCFRunLoopCommonModes.map(|m| m.as_ref()), Some(&block));
    }
    main.wake_up();
}
