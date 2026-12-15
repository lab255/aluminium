//! Input-method composition ("Text input and IME composition" in
//! `docs/BACKEND_CONTRACT.md`; `HeadlessUi::compose_text`, `commit_text`
//! and `cancel_composition` are the reference).
//!
//! GTK keeps preedit (marked) text out of the buffer: `GtkText` and
//! `GtkTextView` draw it at the caret and announce it with
//! `preedit-changed`. So:
//!
//! * Each `preedit-changed` with non-empty preedit reports a `TextEdited`
//!   with `composing: true` and the buffer's text with the preedit spliced
//!   in at the caret, which is what the user sees.
//! * While a composition is open (and until its end is reported), a
//!   programmatic `Text` for the input is held, not applied: replacing the
//!   buffer would reset the input method.
//! * The composition ends when the preedit becomes empty. Input methods
//!   differ in order: `GtkIMContextSimple` clears the preedit and then
//!   emits `commit`, IBus usually commits first. The end is therefore
//!   reported from a high-priority idle, after both. A buffer edit seen
//!   during the composition is its commit: it is folded into the end
//!   report instead of being reported on its own, and its absence means
//!   the input method cancelled (`cancelled: true`). The end report carries
//!   the buffer's text and `discarded_text` when a `Text` was held.

use super::native::Native;
use super::{dispatch, Shared};
use aluminium_core::protocol::{Event, TextEdit, WidgetId};
use gtk4::glib;
use gtk4::prelude::*;
use std::rc::{Rc, Weak};

/// The object data key holding whether a text widget has preedit text; read
/// by keyboard dispatch, which leaves keys to the input method meanwhile.
pub(super) const PREEDIT: &str = "alu-preedit";

/// One input's open composition.
#[derive(Default, Debug)]
pub(super) struct Composition {
    /// The current preedit text; empty once the input method ended it.
    preedit: String,
    /// The preedit was cleared and the end report is queued.
    ending: bool,
    /// The buffer changed during the composition: the input method
    /// committed.
    committed: bool,
    /// Whether a programmatic `Text` was held (and so discarded).
    held: bool,
}

/// Follow the preedit text of a text control's GTK text widget, the widget
/// GTK focuses and the input method types into. Number inputs only mark
/// it, for keyboard dispatch: they report values, not text edits.
pub(super) fn track(shared: &Rc<Shared>, id: WidgetId, native: &Native) {
    let (text, reports): (gtk4::Widget, bool) = match native {
        Native::Entry(e) => match e.delegate() {
            Some(d) => (d.upcast(), true),
            None => return,
        },
        Native::Password(e) => match e.delegate() {
            Some(d) => (d.upcast(), true),
            None => return,
        },
        Native::Spin(field) => match field.widget().delegate() {
            Some(d) => (d.upcast(), false),
            None => return,
        },
        Native::TextArea { view, .. } => (view.clone().upcast(), true),
        _ => return,
    };
    let weak = Rc::downgrade(shared);
    // `GtkText` and `GtkTextView` both have `preedit-changed`.
    text.connect_local("preedit-changed", false, move |args| {
        let widget = args[0].get::<glib::Object>().ok()?;
        let preedit = args[1].get::<String>().unwrap_or_default();
        // SAFETY: the key is only ever set to a `bool`, here, and read as one.
        unsafe { widget.set_data(PREEDIT, !preedit.is_empty()) };
        if reports {
            if let Some(shared) = weak.upgrade() {
                preedit_changed(&shared, id, preedit);
            }
        }
        None
    });
}

fn preedit_changed(shared: &Rc<Shared>, id: WidgetId, preedit: String) {
    if preedit.is_empty() {
        let queue = {
            let mut compositions = shared.compositions.borrow_mut();
            match compositions.get_mut(&id) {
                Some(c) if !c.preedit.is_empty() => {
                    c.preedit.clear();
                    !std::mem::replace(&mut c.ending, true)
                }
                _ => false,
            }
        };
        if queue {
            let weak = Rc::downgrade(shared);
            glib::idle_add_local_full(glib::Priority::HIGH, move || {
                end(&weak, id);
                glib::ControlFlow::Break
            });
        }
        return;
    }
    // A new composition starting before the last one's end was reported
    // ends that one first, so every composition is reported as such.
    let pending = shared
        .compositions
        .borrow()
        .get(&id)
        .is_some_and(|c| c.ending);
    if pending {
        end(&Rc::downgrade(shared), id);
    }
    shared
        .compositions
        .borrow_mut()
        .entry(id)
        .or_default()
        .preedit
        .clone_from(&preedit);
    let Some(text) = text_with_preedit(shared, id, &preedit) else {
        return;
    };
    dispatch(
        shared,
        Event::TextEdited(TextEdit::new(id, text).composing(true)),
    );
}

/// Report the end of `id`'s composition, if it is still owed.
fn end(shared: &Weak<Shared>, id: WidgetId) {
    let Some(shared) = shared.upgrade() else {
        return;
    };
    let composition = {
        let mut compositions = shared.compositions.borrow_mut();
        match compositions.get(&id) {
            Some(c) if c.ending => compositions.remove(&id),
            _ => None,
        }
    };
    let Some(composition) = composition else {
        return;
    };
    let Some(text) = buffer_text(&shared, id) else {
        return;
    };
    dispatch(
        &shared,
        Event::TextEdited(
            TextEdit::new(id, text)
                .discarded_text(composition.held)
                .cancelled(!composition.committed),
        ),
    );
}

/// Called by the input's buffer-change handler. `true` when the edit
/// belongs to an open composition (its commit) and must not be reported on
/// its own.
pub(super) fn absorb_edit(shared: &Shared, id: WidgetId) -> bool {
    if shared.suppress.get() {
        return false;
    }
    match shared.compositions.borrow_mut().get_mut(&id) {
        Some(c) => {
            c.committed = true;
            true
        }
        None => false,
    }
}

/// Called before a programmatic `Text` is applied to a text input. `true`
/// when a composition is open on it, so the write is held (dropped, and
/// reported as discarded when the composition ends).
pub(super) fn hold_text(shared: &Shared, id: WidgetId) -> bool {
    match shared.compositions.borrow_mut().get_mut(&id) {
        Some(c) => {
            c.held = true;
            true
        }
        None => false,
    }
}

/// Whether a composition is open on input `id`.
pub(super) fn composing(shared: &Shared, id: WidgetId) -> bool {
    shared.compositions.borrow().contains_key(&id)
}

/// Forget an input's composition when the input is destroyed.
pub(super) fn forget(shared: &Shared, id: WidgetId) {
    shared.compositions.borrow_mut().remove(&id);
}

/// The input's buffer text.
fn buffer_text(shared: &Shared, id: WidgetId) -> Option<String> {
    let state = shared.state.borrow();
    Some(match &state.widgets.get(&id)?.native {
        Native::Entry(e) => e.text().to_string(),
        Native::Password(e) => e.text().to_string(),
        Native::TextArea { view, .. } => {
            let buffer = view.buffer();
            let (start, end) = buffer.bounds();
            buffer.text(&start, &end, true).to_string()
        }
        _ => return None,
    })
}

/// The input's buffer text with `preedit` spliced in at the caret, as the
/// user sees it.
fn text_with_preedit(shared: &Shared, id: WidgetId, preedit: &str) -> Option<String> {
    let state = shared.state.borrow();
    let (text, caret) = match &state.widgets.get(&id)?.native {
        Native::Entry(e) => (e.text().to_string(), e.position()),
        Native::Password(e) => (e.text().to_string(), e.position()),
        Native::TextArea { view, .. } => {
            let buffer = view.buffer();
            let (start, end) = buffer.bounds();
            (
                buffer.text(&start, &end, true).to_string(),
                buffer.cursor_position(),
            )
        }
        _ => return None,
    };
    Some(splice(&text, caret, preedit))
}

/// `text` with `insert` at character offset `caret` (clamped).
pub(super) fn splice(text: &str, caret: i32, insert: &str) -> String {
    let at = text
        .char_indices()
        .nth(caret.max(0) as usize)
        .map_or(text.len(), |(i, _)| i);
    let mut out = String::with_capacity(text.len() + insert.len());
    out.push_str(&text[..at]);
    out.push_str(insert);
    out.push_str(&text[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::splice;

    #[test]
    fn preedit_is_spliced_at_the_character_caret() {
        assert_eq!(splice("draft", 5, "か"), "draftか");
        assert_eq!(splice("dráft", 3, "か"), "dráかft");
        assert_eq!(splice("ab", 0, "x"), "xab");
        assert_eq!(splice("ab", 9, "x"), "abx");
        assert_eq!(splice("ab", -1, "x"), "xab");
    }
}
