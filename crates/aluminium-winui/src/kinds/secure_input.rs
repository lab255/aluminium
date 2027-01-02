//! `SecureInput`: WinUI's `PasswordBox`. It has no input method
//! (`xaml::keep_out`), so nothing is ever composed in it. Whose
//! text counts is as in `text_input`: here a write of the core's waits only
//! while the field has half a character.
//!
//! WinUI has no place for the caret here: after a write it is at the start.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{Event, Prop, TextEdit, WidgetId};
use aluminium_windows::line::Edit;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};
use windows_core::{EventRevoker, Interface};

use super::text_input::{dress, is_enter, shown_by_us, strip};
use super::{Control, Made, Read, Tell};
use crate::bindings::*;
use crate::handler;
use crate::xaml::keep_out::{self, Kept, Secret};
use crate::xaml::local::later;
use crate::xaml::usable::password_box;
use crate::xaml::Result;

pub struct SecureInput {
    id: WidgetId,
    field: PasswordBox,
    tell: Tell,
    /// The text of the last edit queued, or written by the core.
    known: RefCell<String>,
    /// The text the core has.
    told: RefCell<String>,
    /// The edits in the queue.
    queued: Cell<u32>,
    /// The core wrote with half a character typed.
    held: Cell<bool>,
    /// Another program is setting the text.
    by_program: Rc<Cell<bool>>,
    kept: OnceCell<Kept>,
    /// An input method could not be kept out: no typed text.
    refuses: Cell<bool>,
    /// What to call it then.
    label: RefCell<String>,
    placeholder: RefCell<String>,
    /// The box is the core's.
    in_chrome: Cell<bool>,
}

pub fn make(id: WidgetId, tell: Tell) -> Result<Made<SecureInput>> {
    // XAML gives it the focus then, and it is not typed all the same.
    let by_program = Rc::new(Cell::new(false));
    let (on, off) = (by_program.clone(), by_program.clone());
    let field = password_box(tell.says(), move || on.set(true), move || off.set(false))?;
    let kind = Rc::new(SecureInput {
        id,
        field,
        tell,
        known: RefCell::default(),
        told: RefCell::default(),
        queued: Cell::new(0),
        held: Cell::new(false),
        by_program,
        kept: OnceCell::new(),
        refuses: Cell::new(false),
        label: RefCell::default(),
        placeholder: RefCell::default(),
        in_chrome: Cell::new(false),
    });
    let secret: Weak<SecureInput> = Rc::downgrade(&kind);
    match keep_out::keep(secret) {
        Ok(kept) => _ = kind.kept.set(kept),
        Err(why) => kind.refuse(&why.to_string()),
    }
    let mut events = kind.listen()?;
    events.push(shown_by_us(&kind.field, kind.tell.clone())?);
    Ok(Made { events, kind })
}

impl Control for SecureInput {
    fn element(&self) -> Result<UIElement> {
        self.field.cast()
    }

    fn in_chrome(&self) -> Result<()> {
        self.in_chrome.set(true);
        strip(&self.field.cast()?)
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        match prop {
            Prop::Text(text) => self.write(&text)?,
            Prop::Placeholder(text) => {
                (self.field.cast::<IPasswordBox>()?).SetPlaceholderText(&text)?;
                self.placeholder.replace(text);
            }
            Prop::AccessibilityLabel(text) => _ = self.label.replace(text),
            Prop::FontSize(size) => self.field.cast::<IControl>()?.SetFontSize(size.into())?,
            // In the core's box it has none of its own, whatever comes later.
            Prop::Borderless(_) if self.in_chrome.get() => {}
            Prop::Borderless(plain) => dress(&self.field.cast()?, plain)?,
            // WinUI has one size, and the docs say so.
            Prop::ControlSize(_) => {}
            other => return Ok(Some(other)),
        }
        Ok(None)
    }

    fn read(&self) -> Result<Read> {
        Ok(Read {
            text: Some(self.field.cast::<IPasswordBox>()?.Password()?),
            ..Read::default()
        })
    }

    fn telling(&self, edit: TextEdit, late: bool) -> Option<TextEdit> {
        self.queued.set(self.queued.get().saturating_sub(1));
        let last = self.queued.get() == 0;
        if late {
            if last {
                self.held.set(false);
                // It stays as it is if XAML refuses.
                let _ = self.put_back();
            }
            return None;
        }
        self.told.replace(edit.text.clone());
        Some(edit.discarded_text(last && self.held.take()))
    }

    fn put_back(&self) -> Result<()> {
        let told = self.told.borrow().clone();
        self.put(&told)
    }

    /// WinUI has no undo here, and nothing copies a password.
    fn edit(&self, command: Edit) -> Result<()> {
        let field = self.field.cast::<IPasswordBox>()?;
        match command {
            Edit::Paste => field.PasteFromClipboard(),
            Edit::SelectAll => field.SelectAll(),
            Edit::Undo | Edit::Cut | Edit::Copy | Edit::Delete => Ok(()),
        }
    }
}

impl Secret for SecureInput {
    fn has_focus(&self) -> bool {
        has_focus(&self.field) && self.tell.has_keyboard()
    }

    fn is_inside(&self, hwnd: HWND) -> bool {
        self.tell.is_inside(hwnd)
    }

    fn refuse(&self, why: &str) {
        if self.refuses.replace(true) {
            return;
        }
        // Without a place in the order of Tab a control cannot have the focus.
        let _ = (self.field.cast::<IUIElement>()).and_then(|ui| ui.SetIsTabStop(false));
        let named = [&self.label, &self.placeholder];
        let name = named.iter().find_map(|name| {
            let name = name.borrow();
            (!name.is_empty()).then(|| format!("{name:?}"))
        });
        let name = name.unwrap_or_else(|| format!("{}", self.id.0));
        eprintln!(
            "aluminium-winui: the password field {name} takes no typed text, \
             since no input method can be kept out of it: {why}"
        );
        // Not from inside the call that found it out.
        let (field, tell) = (self.field.clone(), self.tell.clone());
        later(move || {
            if tell.has_keyboard() {
                give_up_focus(&field);
            }
        });
    }
}

fn has_focus(field: &PasswordBox) -> bool {
    let ui = field.cast::<IUIElement>();
    ui.and_then(|ui| ui.FocusState())
        .is_ok_and(|state| state != FocusState::Unfocused)
}

/// The focus from `field`, if it has it, to the window, which has the keyboard:
/// XAML itself would give it to a neighbour.
fn give_up_focus(field: &PasswordBox) {
    if has_focus(field) {
        // SAFETY: plain calls about windows of this thread.
        unsafe {
            let _ = SetFocus(Some(GetAncestor(GetFocus(), GA_ROOT)));
        }
    }
}

impl SecureInput {
    fn listen(self: &Rc<Self>) -> Result<Vec<EventRevoker>> {
        let field = self.field.cast::<IPasswordBox>()?;
        let ui = self.field.cast::<IUIElement>()?;
        let me = Rc::downgrade(self);
        let changing = field.PasswordChanging(handler!(move || {
            if let Some(me) = me.upgrade() {
                me.changed();
            }
        }))?;
        let me = Rc::downgrade(self);
        let focus = ui.GotFocus(handler!(move || {
            let me = me.upgrade();
            if let Some(kept) = me.as_ref().and_then(|me| me.kept.get()) {
                kept.got_focus();
            }
        }))?;
        let me = Rc::downgrade(self);
        let left = ui.LostFocus(handler!(move || {
            if let Some(me) = me.upgrade() {
                me.drop_half();
            }
        }))?;
        let me = Rc::downgrade(self);
        // Before the control has it.
        let first = ui.PreviewKeyDown(handler!(move |args: KeyRoutedEventArgs| {
            let Some(me) = me.upgrade().filter(|me| !me.refuses.get()) else {
                return;
            };
            if let Some(kept) = me.kept.get() {
                kept.before_key();
            }
            if me.refuses.get() {
                let _ = args.SetHandled(true);
            }
        }))?;
        let me = Rc::downgrade(self);
        let key = ui.KeyDown(handler!(move |args: KeyRoutedEventArgs| {
            if let Some(me) = me.upgrade().filter(|_| is_enter(args)) {
                me.drop_half();
                (me.tell)(Event::Submitted { id: me.id });
            }
        }))?;
        Ok(vec![changing, focus, left, first, key])
    }

    /// The text changed, in this very call.
    fn changed(&self) {
        let text = self.text();
        if text.as_ref() == Some(&*self.known.borrow()) {
            // The half went again: the core's text was held for it.
            self.settle();
            return;
        }
        // Half a character is looked at too.
        let let_in = || self.kept.get().is_some_and(|kept| kept.let_in());
        let typed = has_focus(&self.field) && !self.by_program.get();
        if typed && (self.refuses.get() || let_in()) {
            // It still had the focus as this was typed, or an input method may
            // have written it, whatever we did against that.
            let known = self.known.borrow().clone();
            let _ = self.put(&known);
            self.settle();
            return;
        }
        // It is no edit yet.
        let Some(text) = text else {
            return;
        };
        self.known.replace(text.clone());
        self.queued.set(self.queued.get() + 1);
        (self.tell)(Event::TextEdited(TextEdit::new(self.id, text)));
    }

    /// The core's text was held, and nothing is left to wait for.
    fn settle(&self) {
        if self.queued.get() == 0 && self.held.take() {
            let _ = self.put_back();
        }
    }

    /// The other half of a character does not come any more.
    fn drop_half(&self) {
        if self.text().is_none() {
            let known = self.known.borrow().clone();
            let _ = self.put(&known);
            self.settle();
        }
    }

    /// The core writes `text`.
    fn write(&self, text: &str) -> Result<()> {
        self.told.replace(text.into());
        if self.text().is_none() {
            self.held.set(true);
            return Ok(());
        }
        self.put(text)
    }

    fn put(&self, text: &str) -> Result<()> {
        if self.text().is_some_and(|now| now == text) {
            self.known.replace(text.into());
            return Ok(());
        }
        // Known before XAML says it back.
        self.known.replace(text.into());
        self.field.cast::<IPasswordBox>()?.SetPassword(text)
    }

    /// The field's text, or nothing while it has half a character: a key press
    /// may bring only one of the two units of an emoji.
    fn text(&self) -> Option<String> {
        let field = self.field.cast::<IPasswordBox>().ok()?;
        // The bindings' own call puts a U+FFFD in the half's place.
        // SAFETY: the call as the bindings make it.
        let text: windows_core::HSTRING = unsafe {
            let mut text = std::mem::zeroed();
            (Interface::vtable(&field).Password)(field.as_raw(), &mut text)
                .map(|| std::mem::transmute(text))
        }
        .ok()?;
        String::from_utf16(&text).ok()
    }
}
