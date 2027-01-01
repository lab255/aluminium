//! What an input method does, done by one of ours in this process, through the
//! Text Services Framework: no other way of composing reaches a field of
//! XAML's. It is registered nowhere, and is gone with the driver.
#![allow(non_snake_case)] // Windows' own names.

use std::cell::RefCell;
use std::rc::Rc;

use aluminium_core::protocol::{WidgetId, WidgetKind};
use windows::core::Interface as _;
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::TextServices::{
    CLSID_TF_ThreadMgr, ITfComposition, ITfCompositionSink, ITfContext, ITfContextComposition,
    ITfEditSession, ITfInsertAtSelection, ITfRange, ITfThreadMgr, TF_ES_READWRITE, TF_ES_SYNC,
    TF_IAS_QUERYONLY,
};
use windows_core::{implement_decl, interface_decl, IUnknown, Interface, HRESULT};

use super::{said, WinUiTestDriver};
use crate::bindings::{IPasswordBox, ITextBox};
use crate::content::widgets;
use crate::xaml::local::OneThread;

type Edit = Box<dyn Fn(u32) -> windows::core::Result<()>>;

interface_decl! {
    unsafe trait IEdit(IEdit_Vtbl, IEdit_Impl): IUnknown
        = 0xaa80e803_2021_11d2_93e0_0060b067b86e
    {
        unsafe fn DoEditSession(&self, cookie: u32) -> HRESULT;
    }
}

interface_decl! {
    unsafe trait IEnded(IEnded_Vtbl, IEnded_Impl): IUnknown
        = 0xa781718c_579a_4b15_a280_32b8577acc5e
    {
        unsafe fn OnCompositionTerminated(
            &self,
            cookie: u32,
            composition: *mut core::ffi::c_void
        ) -> HRESULT;
    }
}

struct Session(OneThread<Edit>);

implement_decl! {
    impl Session as Session_Impl: [IEdit]
}

impl IEdit_Impl for Session_Impl {
    unsafe fn DoEditSession(&self, cookie: u32) -> HRESULT {
        let done = self.0.get()(cookie);
        HRESULT(done.map_or_else(|e| e.code().0, |()| 0))
    }
}

/// Told when the field ends the composition itself: the next edit finds out.
struct Sink;

implement_decl! {
    impl Sink as Sink_Impl: [IEnded]
}

impl IEnded_Impl for Sink_Impl {
    unsafe fn OnCompositionTerminated(&self, _: u32, _: *mut core::ffi::c_void) -> HRESULT {
        HRESULT(0)
    }
}

/// The same object for the other version of `windows-core`.
fn passed<T: windows::core::Interface>(object: impl Interface) -> T {
    // SAFETY: `T` is the interface `object` implements; the reference moves.
    unsafe { T::from_raw(Interface::into_raw(object)) }
}

/// A composition that is not over.
struct Draft {
    context: ITfContext,
    live: Rc<RefCell<Option<(ITfComposition, ITfRange)>>>,
}

/// What a field had before, and has now.
pub(super) struct Composing {
    draft: Draft,
    /// What stays before the draft.
    kept: String,
    now: String,
}

impl Composing {
    /// What the draft is for the whole text to be `text`.
    fn draft_of<'t>(&self, text: &'t str) -> Result<&'t str, String> {
        let draft = text.strip_prefix(self.kept.as_str());
        draft.ok_or_else(|| "the composition is after the text that was there".into())
    }
}

pub(super) struct Method {
    manager: ITfThreadMgr,
    client: u32,
}

impl Drop for Method {
    fn drop(&mut self) {
        // SAFETY: what `start` activated.
        let _ = unsafe { self.manager.Deactivate() };
    }
}

impl Method {
    fn start() -> windows::core::Result<Self> {
        // SAFETY: the thread's own manager.
        unsafe {
            let manager: ITfThreadMgr =
                CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER)?;
            let client = manager.Activate()?;
            Ok(Self { manager, client })
        }
    }

    /// A composition in the field that has the focus, with nothing in it yet.
    fn begin(&self) -> windows::core::Result<Draft> {
        // SAFETY: plain calls on live objects.
        let context = unsafe { self.manager.GetFocus()?.GetTop() }?;
        let live = Rc::default();
        Ok(Draft { context, live })
    }

    fn edit(&self, context: &ITfContext, edit: Edit) -> windows::core::Result<()> {
        let session: ITfEditSession = passed(IEdit::from(Session(OneThread::new(edit))));
        let how = TF_ES_SYNC | TF_ES_READWRITE;
        // SAFETY: the session runs before the call returns.
        unsafe { context.RequestEditSession(self.client, &session, how)? }.ok()
    }

    /// `text` in the place of what `draft` has: of the selection at first.
    fn write(&self, draft: &Draft, text: &str) -> windows::core::Result<()> {
        let text: Vec<u16> = text.encode_utf16().collect();
        let (slot, context) = (draft.live.clone(), draft.context.clone());
        let edit = move |cookie| {
            if let Some((_, range)) = slot.borrow().as_ref() {
                // SAFETY: inside an edit session with leave to write.
                return unsafe { range.SetText(cookie, 0, &text) };
            }
            // SAFETY: as above.
            unsafe {
                let insert: ITfInsertAtSelection = context.cast()?;
                let range = insert.InsertTextAtSelection(cookie, TF_IAS_QUERYONLY, &[])?;
                let sink: ITfCompositionSink = passed(IEnded::from(Sink));
                let all: ITfContextComposition = context.cast()?;
                let composition = all.StartComposition(cookie, &range, &sink)?;
                range.SetText(cookie, 0, &text)?;
                *slot.borrow_mut() = Some((composition, range));
            }
            Ok(())
        };
        self.edit(&draft.context, Box::new(edit))
    }

    /// The composition is over, with `text` in the place of the draft: in one
    /// session, so that a field hears of one change. `None`: with the draft.
    fn end(&self, draft: Draft, text: Option<&str>) -> windows::core::Result<()> {
        let Draft { context, live } = draft;
        let text: Option<Vec<u16>> = text.map(|text| text.encode_utf16().collect());
        let edit = move |cookie| {
            let (composition, range) = live.borrow_mut().take().ok_or(E_FAIL)?;
            // SAFETY: inside an edit session with leave to write.
            unsafe {
                if let Some(text) = &text {
                    range.SetText(cookie, 0, text)?;
                }
                composition.EndComposition(cookie)
            }
        };
        self.edit(&context, Box::new(edit))
    }
}

impl WinUiTestDriver {
    /// The input method's draft in widget `id`: all of its text is `text` then.
    pub fn compose_text(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        self.takes_text(id)?;
        if !self.drafts.contains_key(&id) {
            let composing = self.begin(id, text)?;
            self.drafts.insert(id, composing);
        }
        self.write(id, text)
    }

    /// The input method is done: all of the field's text is `text` then.
    pub fn commit_composition(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        self.takes_text(id)?;
        let composing = self.composing(id)?;
        let is_new = composing.now != text;
        let draft = composing.draft_of(text)?.to_string();
        self.end(id, is_new.then_some(&draft))
    }

    /// The user gives the draft up: it goes, and leaves the text beside it.
    /// What had been selected, and had its place, does not come back.
    pub fn cancel_composition(&mut self, id: WidgetId) -> Result<(), String> {
        self.takes_text(id)?;
        self.composing(id)?;
        self.end(id, Some(""))
    }

    fn composing(&self, id: WidgetId) -> Result<&Composing, String> {
        let composing = self.drafts.get(&id);
        composing.ok_or_else(|| format!("no composition in progress in {id}"))
    }

    fn takes_text(&self, id: WidgetId) -> Result<(), String> {
        let widget = self.widget(id)?;
        match widget.kind {
            WidgetKind::TextInput
            | WidgetKind::SecureInput
            | WidgetKind::TextArea
            | WidgetKind::CellGrid => {}
            other => return Err(format!("{id} is a {other:?}, not a text input")),
        }
        match widgets::is_usable(&self.content, &widget) {
            true => Ok(()),
            false => Err(format!("the user can do nothing with {id} now")),
        }
    }

    /// Begin one that makes the field's text `text`: after the text there is, if
    /// that is how it begins, else in the place of it. In a cell grid it is
    /// at the cursor: what is there is the program's.
    fn begin(&mut self, id: WidgetId, text: &str) -> Result<Composing, String> {
        self.focus(id)?;
        let widget = self.widget(id)?;
        let before = match widget.kind {
            WidgetKind::CellGrid => None,
            _ => widget.control.read().map_err(said)?.text,
        };
        let before = before.unwrap_or_default();
        let goes_on = text.starts_with(&before);
        let select = || match widget.element.cast::<ITextBox>() {
            _ if widget.kind == WidgetKind::CellGrid => Ok(()),
            Ok(field) => {
                let all = field.Text()?.encode_utf16().count() as i32;
                field.SetSelectionStart(if goes_on { all } else { 0 })?;
                field.SetSelectionLength(if goes_on { 0 } else { all })
            }
            Err(_) => widget.element.cast::<IPasswordBox>()?.SelectAll(),
        };
        select().map_err(said)?;
        if self.method.is_none() {
            self.method = Some(Method::start().map_err(|e| e.to_string())?);
        }
        let method = self.method.as_ref().expect("just made");
        let draft = method.begin();
        let draft = draft.map_err(|e| format!("{id} lets no input method in: {e}"))?;
        let kept = if goes_on { before } else { String::new() };
        Ok(Composing {
            draft,
            kept,
            now: String::new(),
        })
    }

    fn write(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        let composing = self.drafts.get_mut(&id).ok_or("no composition")?;
        let draft = composing.draft_of(text)?;
        let method = self.method.as_ref().ok_or("no input method")?;
        let done = method.write(&composing.draft, draft);
        done.map_err(|e| format!("{id} does not take the draft: {e}"))?;
        composing.now = text.to_string();
        self.settle();
        Ok(())
    }

    fn end(&mut self, id: WidgetId, text: Option<&str>) -> Result<(), String> {
        let composing = self.drafts.remove(&id).ok_or("no composition")?;
        let method = self.method.as_ref().ok_or("no input method")?;
        let done = method.end(composing.draft, text);
        done.map_err(|e| format!("the composition in {id} was over: {e}"))?;
        self.settle();
        Ok(())
    }
}
