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
//! * A composition started over a selection replaces it. GTK deletes the
//!   selection from the buffer on the input method's `preedit-start`,
//!   before the first `preedit-changed`, and does not put it back when the
//!   input method cancels. That deletion opens the composition
//!   ([`PreeditStart`]) instead of being reported as an edit of its own: a
//!   report would let the app write into the starting composition. If no
//!   preedit text follows, the deletion is reported as the plain edit it
//!   then was.

use super::native::Native;
use super::{dispatch, Shared};
use aluminium_core::protocol::{Event, TextEdit, WidgetId};
use gtk4::glib;
use gtk4::glib::gobject_ffi;
use gtk4::glib::translate::IntoGlib;
use gtk4::prelude::*;
use std::cell::{Cell, OnceCell};
use std::ffi::{c_uint, c_ulong};
use std::rc::{Rc, Weak};

/// The object data key holding whether a text widget has preedit text
/// ([`marked`]).
const PREEDIT: &str = "alu-preedit";

/// One input's open composition.
#[derive(Default, Debug)]
pub(super) struct Composition {
    /// Opened by the deletion of the selection it replaces; no preedit text
    /// has come yet.
    starting: bool,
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

/// Notices an input method starting a preedit before the text widget does.
///
/// The text widgets do not announce `preedit-start`, and the input-method
/// context that emits it is private to them, so this is an emission hook
/// on `GtkIMContext::preedit-start`. GLib runs hooks before the connected
/// handlers, so also before the one that deletes the selection.
#[derive(Default)]
pub(super) struct PreeditStart {
    hook: OnceCell<Option<PreeditHook>>,
    /// Set from a `preedit-start` to its first preedit text, or to the end
    /// of the main-loop turn if none comes.
    starting: Cell<bool>,
}

/// An installed emission hook, removed on drop.
struct PreeditHook {
    signal: c_uint,
    hook: c_ulong,
}

impl PreeditHook {
    fn install(shared: &Rc<Shared>) -> Option<Self> {
        unsafe extern "C" fn started(
            _hint: *mut gobject_ffi::GSignalInvocationHint,
            _n_values: c_uint,
            _values: *const gobject_ffi::GValue,
            data: glib::ffi::gpointer,
        ) -> glib::ffi::gboolean {
            // SAFETY: `data` is the `Weak` boxed below, alive while the hook
            // is installed. The clone keeps nothing borrowed from it.
            let weak = unsafe { (*(data as *const Weak<Shared>)).clone() };
            if let Some(shared) = weak.upgrade() {
                preedit_starting(&shared);
            }
            glib::ffi::GTRUE
        }
        unsafe extern "C" fn drop_data(data: glib::ffi::gpointer) {
            // SAFETY: GLib calls this once, with the box leaked below.
            drop(unsafe { Box::from_raw(data as *mut Weak<Shared>) });
        }
        let context = gtk4::IMContext::static_type();
        // A type's signals exist once its class does.
        let _class = glib::Class::<gtk4::IMContext>::from_type(context)?;
        let data = Box::into_raw(Box::new(Rc::downgrade(shared)));
        // SAFETY: the signal exists and allows hooks. Input-method contexts
        // emit on GTK's thread, the one `Shared` lives on. GLib owns `data`
        // until it calls `drop_data`.
        unsafe {
            let signal =
                gobject_ffi::g_signal_lookup(c"preedit-start".as_ptr(), context.into_glib());
            let hook = gobject_ffi::g_signal_add_emission_hook(
                signal,
                0,
                Some(started),
                data.cast(),
                Some(drop_data),
            );
            Some(Self { signal, hook })
        }
    }
}

impl Drop for PreeditHook {
    fn drop(&mut self) {
        // SAFETY: the hook was added with these ids and always stays
        // installed (it returns `GTRUE`).
        unsafe { gobject_ffi::g_signal_remove_emission_hook(self.signal, self.hook) };
    }
}

/// An input method is about to start a preedit in some text widget. Runs
/// once per context the signal passes through (the input method's own and
/// the widget's `GtkIMMulticontext`).
fn preedit_starting(shared: &Rc<Shared>) {
    if shared.preedit_start.starting.replace(true) {
        return;
    }
    // Before GTK changes the buffer their reports read.
    let ending: Vec<WidgetId> = shared
        .compositions
        .borrow()
        .iter()
        .filter_map(|(id, c)| c.ending.then_some(*id))
        .collect();
    for id in ending {
        end(&Rc::downgrade(shared), id);
    }
    let weak = Rc::downgrade(shared);
    glib::idle_add_local_full(glib::Priority::HIGH, move || {
        if let Some(shared) = weak.upgrade() {
            settle_start(&shared);
        }
        glib::ControlFlow::Break
    });
}

/// The turn a preedit started in is over: what changed in an input that
/// got no preedit text was a plain edit.
fn settle_start(shared: &Rc<Shared>) {
    shared.preedit_start.starting.set(false);
    let plain: Vec<(WidgetId, bool)> = {
        let mut compositions = shared.compositions.borrow_mut();
        let plain = compositions
            .iter()
            .filter_map(|(id, c)| c.starting.then_some((*id, c.held)))
            .collect();
        compositions.retain(|_, c| !c.starting);
        plain
    };
    for (id, held) in plain {
        if let Some(text) = buffer_text(shared, id) {
            dispatch(
                shared,
                Event::TextEdited(TextEdit::new(id, text).discarded_text(held)),
            );
        }
    }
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
    if reports {
        shared
            .preedit_start
            .hook
            .get_or_init(|| PreeditHook::install(shared));
    }
    let weak = Rc::downgrade(shared);
    // `GtkText` and `GtkTextView` both have `preedit-changed`.
    text.connect_local("preedit-changed", false, move |args| {
        let preedit = note(args);
        if reports {
            if let Some(shared) = weak.upgrade() {
                preedit_changed(&shared, id, preedit);
            }
        }
        None
    });
}

/// Only mark the preedit text of `text`, a text widget the core has no
/// widget for (a toolbar's search field).
pub(super) fn mark(text: &impl IsA<glib::Object>) {
    text.connect_local("preedit-changed", false, |args| {
        note(args);
        None
    });
}

/// A `preedit-changed`: note whether its text widget has preedit text, and
/// return that.
fn note(args: &[glib::Value]) -> String {
    let preedit = args[1].get::<String>().unwrap_or_default();
    if let Ok(widget) = args[0].get::<glib::Object>() {
        // SAFETY: the key is only ever set to a `bool`, here, and read as
        // one.
        unsafe { widget.set_data(PREEDIT, !preedit.is_empty()) };
    }
    preedit
}

/// Whether text widget `text` has preedit text.
pub(super) fn marked(text: &gtk4::Widget) -> bool {
    // SAFETY: `note` only ever stores a `bool` under the key.
    unsafe { text.data::<bool>(PREEDIT).is_some_and(|p| *p.as_ref()) }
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
    shared.preedit_start.starting.set(false);
    {
        let mut compositions = shared.compositions.borrow_mut();
        let composition = compositions.entry(id).or_default();
        composition.starting = false;
        composition.preedit.clone_from(&preedit);
    }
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
/// belongs to an open composition (its commit), or to one that is starting
/// (the deletion of the selection it replaces), and must not be reported on
/// its own.
pub(super) fn absorb_edit(shared: &Shared, id: WidgetId) -> bool {
    if shared.suppress.get() {
        return false;
    }
    let mut compositions = shared.compositions.borrow_mut();
    match compositions.get_mut(&id) {
        Some(c) => {
            // While it starts, GTK is still deleting the selection.
            if !c.starting {
                c.committed = true;
            }
            true
        }
        None if shared.preedit_start.starting.get() => {
            let composition = Composition {
                starting: true,
                ..Composition::default()
            };
            compositions.insert(id, composition);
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
