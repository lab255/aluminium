//! `WidgetKind::LogView`: a read-only, monospaced `GtkTextView` in a
//! `GtkScrolledWindow`.
//!
//! * **Appending.** `AppendText` is one insertion at the buffer's end; text
//!   already shown is never set again. `Prop::Text` replaces everything
//!   (the log's text when it is built counts as no replacement).
//! * **The line cap.** `MaxLines` then deletes the oldest lines in one
//!   deletion at the start. Lines count as the contract (and the headless
//!   reference) counts them: by LF, so a trailing newline ends the last
//!   line rather than starting another, and a bare CR (a progress line
//!   redrawn in captured output) ends none. The buffer's own lines are no
//!   guide: GTK ends a paragraph at a CR too. The LFs are counted as text
//!   goes in and out, never by reading the buffer.
//! * **Wrapping.** Long lines wrap at word or character boundaries
//!   (`GTK_WRAP_WORD_CHAR`) with no horizontal scrolling, by default.
//!   `Wrap(false)` sets `GTK_WRAP_NONE` and lets the scrolled window
//!   scroll sideways (an automatic horizontal policy).
//! * **Following the tail.** With `FollowTail` (the default), an append
//!   scrolls to the end if the view was at the end before it, so a user
//!   who scrolls up stops the following and scrolling back to the end
//!   resumes it. "At the end" is a flag the user's own scrolling sets
//!   (a value change the log did not make), not a measurement taken at
//!   append time: GTK lays long text out incrementally and its estimate
//!   of the height keeps changing after an append, so a measurement would
//!   stop following by itself. While the flag is set, every change of the
//!   scrollable height (new lines laid out, the log first shown, resized)
//!   moves the view to the end again.
//! * **Reading while trimming.** When the user is scrolled up and the cap
//!   deletes lines above what they read, the line at the top of the view
//!   is kept at the top.
//! * It takes keyboard focus (to select and copy) without being reported
//!   focused: the contract's focusable kinds do not include it.
//! * Its accessible role is `GTK_ACCESSIBLE_ROLE_LOG`, AT-SPI's `log`.

use super::font::FontState;
use aluminium_core::protocol::FontFamily;
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

/// What a log view does beyond its widgets, and counters a test reads to
/// check that only appended text is ever inserted.
#[derive(Default)]
pub(crate) struct LogState {
    max_lines: Cell<u32>,
    follow: Cell<bool>,
    /// Characters inserted into the buffer, by any means (GTK's
    /// `insert-text`).
    pub(crate) inserted: Cell<usize>,
    /// Characters deleted from the buffer, by any means (`delete-range`).
    pub(crate) deleted: Cell<usize>,
    /// LFs in the buffer.
    newlines: Cell<usize>,
    /// `Text` props that replaced text the log already held.
    pub(crate) replacements: Cell<usize>,
    /// Lines the cap deleted.
    pub(crate) trimmed: Cell<usize>,
    /// Appends that kept the end in view.
    pub(crate) follow_scrolls: Cell<usize>,
    /// The view is at the end, as of the user's last scroll (true until
    /// they scroll away).
    stuck: Cell<bool>,
    /// The log is moving the view itself (not the user).
    moving: Cell<bool>,
}

pub(crate) struct LogView {
    pub(crate) scrolled: gtk4::ScrolledWindow,
    pub(crate) view: gtk4::TextView,
    /// The first line in view while the user reads above the end; kept at
    /// the top across a trim.
    reading: gtk4::TextMark,
    pub(crate) state: Rc<LogState>,
    /// The CSS font class on the view.
    pub(crate) font_class: Option<String>,
}

impl LogView {
    pub(crate) fn new() -> Self {
        let view: gtk4::TextView = gtk4::glib::Object::builder()
            .property("accessible-role", gtk4::AccessibleRole::Log)
            .build();
        view.set_editable(false);
        view.set_cursor_visible(false);
        view.set_monospace(true);
        // Even read-only, a `GtkTextView` keeps Tab otherwise.
        view.set_accepts_tab(false);
        view.set_wrap_mode(gtk4::WrapMode::WordChar);
        view.add_css_class("alu-log");
        let buffer = view.buffer();
        let reading = buffer.create_mark(None, &buffer.start_iter(), true);
        let scrolled = gtk4::ScrolledWindow::new();
        scrolled.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
        scrolled.set_child(Some(&view));
        let state = Rc::new(LogState::default());
        state.follow.set(true);
        state.stuck.set(true);
        let st = Rc::downgrade(&state);
        buffer.connect_insert_text(move |_, _, text| {
            if let Some(state) = st.upgrade() {
                state
                    .inserted
                    .set(state.inserted.get() + text.chars().count());
                state
                    .newlines
                    .set(state.newlines.get() + text.bytes().filter(|b| *b == b'\n').count());
            }
        });
        let st = Rc::downgrade(&state);
        // Before the default handler: the text is still there to count.
        buffer.connect_delete_range(move |buffer, start, end| {
            if let Some(state) = st.upgrade() {
                let text = buffer.text(start, end, true);
                state
                    .deleted
                    .set(state.deleted.get() + text.chars().count());
                state
                    .newlines
                    .set(state.newlines.get() - text.bytes().filter(|b| *b == b'\n').count());
            }
        });
        let adjustment = scrolled.vadjustment();
        let st = Rc::downgrade(&state);
        adjustment.connect_value_changed(move |adjustment| {
            if let Some(state) = st.upgrade() {
                if !state.moving.get() {
                    state.stuck.set(at_end(adjustment));
                }
            }
        });
        let st = Rc::downgrade(&state);
        adjustment.connect_changed(move |adjustment| {
            if let Some(state) = st.upgrade() {
                if state.follow.get() && state.stuck.get() {
                    move_to_end(&state, adjustment);
                }
            }
        });
        LogView {
            scrolled,
            view,
            reading,
            state,
            font_class: None,
        }
    }

    /// The font a log draws with: the app's size and weight, monospaced.
    pub(crate) fn font(font: &FontState) -> FontState {
        let mut font = *font;
        font.family = FontFamily::Mono;
        font
    }

    /// Everything the log shows.
    pub(crate) fn text(&self) -> String {
        let buffer = self.view.buffer();
        let (start, end) = buffer.bounds();
        buffer.text(&start, &end, true).to_string()
    }

    /// `Mutation::AppendText`.
    pub(crate) fn append(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        let follow = self.should_follow();
        let buffer = self.view.buffer();
        let mut end = buffer.end_iter();
        buffer.insert(&mut end, text);
        self.trim(follow);
        if follow {
            self.scroll_to_end();
        }
    }

    /// `Prop::Text`: replace everything.
    pub(crate) fn set_text(&self, text: &str) {
        let buffer = self.view.buffer();
        if buffer.char_count() > 0 {
            self.state
                .replacements
                .set(self.state.replacements.get() + 1);
        } else if text.is_empty() {
            return;
        }
        let follow = self.should_follow();
        buffer.set_text(text);
        self.trim(follow);
        if follow {
            self.scroll_to_end();
        }
    }

    /// `Prop::MaxLines`.
    pub(crate) fn set_max_lines(&self, max: u32) {
        self.state.max_lines.set(max);
        let follow = self.should_follow();
        self.trim(follow);
    }

    /// `Prop::Wrap`: wrap at the view's width, or keep each line on one
    /// line and scroll sideways.
    pub(crate) fn set_wrap(&self, wrap: bool) {
        let (mode, policy) = if wrap {
            (gtk4::WrapMode::WordChar, gtk4::PolicyType::Never)
        } else {
            (gtk4::WrapMode::None, gtk4::PolicyType::Automatic)
        };
        self.view.set_wrap_mode(mode);
        self.scrolled
            .set_policy(policy, gtk4::PolicyType::Automatic);
    }

    /// `Prop::FollowTail`.
    pub(crate) fn set_follow_tail(&self, follow: bool) {
        self.state.follow.set(follow);
    }

    /// Lines as the contract counts them: the LFs, and a last line
    /// without one.
    pub(crate) fn line_count(&self) -> usize {
        let buffer = self.view.buffer();
        let mut last = buffer.end_iter();
        let unterminated = last.backward_char() && last.char() != '\n';
        self.state.newlines.get() + usize::from(unterminated)
    }

    /// Whether an append now keeps the end in view: following is on and
    /// the user has not scrolled away from the end.
    fn should_follow(&self) -> bool {
        self.state.follow.get() && self.state.stuck.get()
    }

    /// Whether the view shows its last line.
    pub(crate) fn at_end(&self) -> bool {
        at_end(&self.scrolled.vadjustment())
    }

    /// Keep the end in view: now, and as the new text is laid out (the
    /// adjustment's `changed` handler).
    fn scroll_to_end(&self) {
        move_to_end(&self.state, &self.scrolled.vadjustment());
        self.state
            .follow_scrolls
            .set(self.state.follow_scrolls.get() + 1);
    }

    /// Drop the oldest lines beyond the cap, in one deletion. When the
    /// user is reading above the end, what the view shows stays where it is.
    fn trim(&self, following: bool) {
        let max = self.state.max_lines.get() as usize;
        if max == 0 {
            return;
        }
        let excess = self.line_count().saturating_sub(max);
        if excess == 0 {
            return;
        }
        let buffer = self.view.buffer();
        // Just past the `excess`th LF (not GTK's lines: a CR ends one).
        let mut cut = buffer.start_iter();
        for _ in 0..excess {
            match cut.forward_search("\n", gtk4::TextSearchFlags::empty(), None) {
                Some((_, after)) => cut = after,
                None => return,
            }
        }
        // Away from the end and shown: keep the line being read in place.
        let keep = !following && self.view.is_mapped() && !self.state.stuck.get();
        // How far that line is above the top edge. If it goes, the first line
        // that is left takes its place, whole.
        let mut above = 0.0;
        if keep {
            let top = self.scrolled.vadjustment().value();
            let (iter, line_top) = self.view.line_at_y(top as i32);
            if iter >= cut {
                above = top - f64::from(line_top);
            }
            buffer.move_mark(&self.reading, &iter);
        }
        let mut start = buffer.start_iter();
        buffer.delete(&mut start, &mut cut);
        self.state.trimmed.set(self.state.trimmed.get() + excess);
        if keep {
            // Down only: `scroll_to_mark` would also go to the line's
            // start, losing the column the user scrolled to.
            let line = buffer.iter_at_mark(&self.reading);
            let (top, _) = self.view.line_yrange(&line);
            self.state.moving.set(true);
            self.scrolled
                .vadjustment()
                .set_value(f64::from(top) + above);
            self.state.moving.set(false);
        }
    }
}

fn at_end(adjustment: &gtk4::Adjustment) -> bool {
    adjustment.value() + adjustment.page_size() >= adjustment.upper() - 1.0
}

fn move_to_end(state: &LogState, adjustment: &gtk4::Adjustment) {
    state.moving.set(true);
    adjustment.set_value(adjustment.upper() - adjustment.page_size());
    state.moving.set(false);
}
