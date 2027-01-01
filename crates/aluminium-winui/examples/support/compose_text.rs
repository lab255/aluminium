//! An input method of our own, inside this process: a composition through
//! the Text Services Framework, as a real one makes it.

// Windows' own names; and not each program asks for everything.
#![allow(non_snake_case, dead_code)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aluminium_winui::xaml::local::OneThread;
use windows::core::{IUnknown as IUnknown062, Interface, BOOL, HRESULT};
use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL, HWND, RECT};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Input::Ime::ImmGetContext;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::TextServices::*;
use windows_core::implement_decl;

pub type Edit = Box<dyn Fn(u32) -> windows::core::Result<()>>;

/// The two interfaces we implement, declared again: `windows` 0.62's macro
/// makes objects of its own `windows-core` only under the crate's name, which
/// is here the newer one's.
use windows_core::{interface_decl, IUnknown};

interface_decl! {
    unsafe trait IEdit(IEdit_Vtbl, IEdit_Impl): IUnknown
        = 0xaa80e803_2021_11d2_93e0_0060b067b86e
    {
        unsafe fn DoEditSession(&self, cookie: u32) -> windows_core::HRESULT;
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
        ) -> windows_core::HRESULT;
    }
}

interface_decl! {
    unsafe trait IOwner(IOwner_Vtbl, IOwner_Impl): IUnknown
        = 0xaa80e80c_2021_11d2_93e0_0060b067b86e
    {
        unsafe fn GetACPFromPoint(
            &self,
            point: *const core::ffi::c_void,
            flags: u32,
            at: *mut i32
        ) -> windows_core::HRESULT;
        unsafe fn GetTextExt(
            &self,
            start: i32,
            end: i32,
            rect: *mut core::ffi::c_void,
            clipped: *mut i32
        ) -> windows_core::HRESULT;
        unsafe fn GetScreenExt(&self, rect: *mut core::ffi::c_void) -> windows_core::HRESULT;
        unsafe fn GetStatus(&self, status: *mut core::ffi::c_void) -> windows_core::HRESULT;
        unsafe fn GetWnd(&self, hwnd: *mut *mut core::ffi::c_void) -> windows_core::HRESULT;
        unsafe fn GetAttribute(
            &self,
            what: *const core::ffi::c_void,
            value: *mut core::ffi::c_void
        ) -> windows_core::HRESULT;
    }
}

interface_decl! {
    unsafe trait IFocus(IFocus_Vtbl, IFocus_Impl): IUnknown
        = 0xaa80e80e_2021_11d2_93e0_0060b067b86e
    {
        unsafe fn OnInitDocumentMgr(&self, document: *mut core::ffi::c_void) -> windows_core::HRESULT;
        unsafe fn OnUninitDocumentMgr(&self, document: *mut core::ffi::c_void) -> windows_core::HRESULT;
        unsafe fn OnSetFocus(
            &self,
            now: *mut core::ffi::c_void,
            before: *mut core::ffi::c_void
        ) -> windows_core::HRESULT;
        unsafe fn OnPushContext(&self, context: *mut core::ffi::c_void) -> windows_core::HRESULT;
        unsafe fn OnPopContext(&self, context: *mut core::ffi::c_void) -> windows_core::HRESULT;
    }
}

/// Says that the text of a context is in this window, and no more.
struct Owner(usize);

implement_decl! {
    impl Owner as Owner_Impl: [IOwner]
}

impl IOwner_Impl for Owner_Impl {
    unsafe fn GetACPFromPoint(
        &self,
        _: *const core::ffi::c_void,
        _: u32,
        _: *mut i32,
    ) -> windows_core::HRESULT {
        windows_core::HRESULT(E_NOTIMPL.0)
    }
    unsafe fn GetTextExt(
        &self,
        _: i32,
        _: i32,
        _: *mut core::ffi::c_void,
        _: *mut i32,
    ) -> windows_core::HRESULT {
        windows_core::HRESULT(E_NOTIMPL.0)
    }
    unsafe fn GetScreenExt(&self, _: *mut core::ffi::c_void) -> windows_core::HRESULT {
        windows_core::HRESULT(E_NOTIMPL.0)
    }
    unsafe fn GetStatus(&self, _: *mut core::ffi::c_void) -> windows_core::HRESULT {
        windows_core::HRESULT(E_NOTIMPL.0)
    }
    unsafe fn GetWnd(&self, hwnd: *mut *mut core::ffi::c_void) -> windows_core::HRESULT {
        // SAFETY: the caller's own place for it.
        unsafe { *hwnd = self.0 as *mut _ };
        windows_core::HRESULT(0)
    }
    unsafe fn GetAttribute(
        &self,
        _: *const core::ffi::c_void,
        _: *mut core::ffi::c_void,
    ) -> windows_core::HRESULT {
        windows_core::HRESULT(E_NOTIMPL.0)
    }
}

/// Told when the thread's text focus moves.
struct Watcher(OneThread<Rc<dyn Fn()>>);

/// Puts another context into a document that loses one.
struct Again {
    client: u32,
    inside: OneThread<Cell<bool>>,
}

implement_decl! {
    impl Again as Again_Impl: [IFocus]
}

impl IFocus_Impl for Again_Impl {
    unsafe fn OnInitDocumentMgr(&self, _: *mut core::ffi::c_void) -> windows_core::HRESULT {
        windows_core::HRESULT(0)
    }
    /// The last context of a document has gone.
    unsafe fn OnUninitDocumentMgr(
        &self,
        document: *mut core::ffi::c_void,
    ) -> windows_core::HRESULT {
        if self.inside.get().replace(true) {
            return windows_core::HRESULT(0);
        }
        let push = || -> windows::core::Result<()> {
            // SAFETY: the document that is told of, alive for this call.
            unsafe {
                let document = ITfDocumentMgr::from_raw_borrowed(&document).ok_or(E_FAIL)?;
                let (mut new, mut cookie) = (None, 0);
                document.CreateContext(self.client, 0, None, &mut new, &mut cookie)?;
                document.Push(new.as_ref().ok_or(E_FAIL)?)
            }
        };
        println!("AGAIN {:?}", push());
        self.inside.get().set(false);
        windows_core::HRESULT(0)
    }
    unsafe fn OnSetFocus(
        &self,
        _: *mut core::ffi::c_void,
        _: *mut core::ffi::c_void,
    ) -> windows_core::HRESULT {
        windows_core::HRESULT(0)
    }
    unsafe fn OnPushContext(&self, _: *mut core::ffi::c_void) -> windows_core::HRESULT {
        windows_core::HRESULT(0)
    }
    unsafe fn OnPopContext(&self, _: *mut core::ffi::c_void) -> windows_core::HRESULT {
        windows_core::HRESULT(0)
    }
}

implement_decl! {
    impl Watcher as Watcher_Impl: [IFocus]
}

impl IFocus_Impl for Watcher_Impl {
    unsafe fn OnInitDocumentMgr(&self, _: *mut core::ffi::c_void) -> windows_core::HRESULT {
        windows_core::HRESULT(0)
    }
    unsafe fn OnUninitDocumentMgr(&self, _: *mut core::ffi::c_void) -> windows_core::HRESULT {
        windows_core::HRESULT(0)
    }
    unsafe fn OnSetFocus(
        &self,
        _: *mut core::ffi::c_void,
        _: *mut core::ffi::c_void,
    ) -> windows_core::HRESULT {
        self.0.get()();
        windows_core::HRESULT(0)
    }
    unsafe fn OnPushContext(&self, _: *mut core::ffi::c_void) -> windows_core::HRESULT {
        windows_core::HRESULT(0)
    }
    unsafe fn OnPopContext(&self, _: *mut core::ffi::c_void) -> windows_core::HRESULT {
        windows_core::HRESULT(0)
    }
}

struct Session(OneThread<Edit>);

implement_decl! {
    impl Session as Session_Impl: [IEdit]
}

impl IEdit_Impl for Session_Impl {
    unsafe fn DoEditSession(&self, cookie: u32) -> windows_core::HRESULT {
        let done = self.0.get()(cookie);
        windows_core::HRESULT(done.map_or_else(|e| e.code().0, |()| 0))
    }
}

/// Told when the text's owner ends the composition itself.
struct Sink;

implement_decl! {
    impl Sink as Sink_Impl: [IEnded]
}

impl IEnded_Impl for Sink_Impl {
    unsafe fn OnCompositionTerminated(
        &self,
        _: u32,
        _: *mut core::ffi::c_void,
    ) -> windows_core::HRESULT {
        println!("RESULT composition: ended by the text field");
        windows_core::HRESULT(0)
    }
}

pub fn ended_sink() -> ITfCompositionSink {
    passed(IEnded::from(Sink))
}

/// The same object for `windows` 0.62.
pub fn passed<T: Interface>(object: impl windows_core::Interface) -> T {
    // SAFETY: `T` is the interface `object` implements; the reference moves.
    unsafe { T::from_raw(windows_core::Interface::into_raw(object)) }
}

/// A composition that is not over.
pub struct Draft {
    context: ITfContext,
    live: Rc<RefCell<Option<(ITfComposition, ITfRange)>>>,
}

pub struct Service {
    pub manager: ITfThreadMgr,
    pub client: u32,
}

impl Service {
    pub fn start() -> windows::core::Result<Self> {
        // SAFETY: the thread's own manager.
        unsafe {
            let manager: ITfThreadMgr =
                CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER)?;
            let client = manager.Activate()?;
            Ok(Self { manager, client })
        }
    }

    pub fn context(&self) -> windows::core::Result<ITfContext> {
        // SAFETY: plain calls on live objects.
        unsafe { self.manager.GetFocus()?.GetTop() }
    }

    fn edit(&self, write: bool, f: Edit) -> windows::core::Result<()> {
        self.edit_in(&self.context()?, write, f)
    }

    pub fn edit_in(&self, context: &ITfContext, write: bool, f: Edit) -> windows::core::Result<()> {
        let session: ITfEditSession = passed(IEdit::from(Session(OneThread::new(f))));
        let access = if write { TF_ES_READWRITE } else { TF_ES_READ };
        // SAFETY: the session runs before the call returns.
        let answer =
            unsafe { context.RequestEditSession(self.client, &session, TF_ES_SYNC | access)? };
        answer.ok()
    }

    /// Compose `first`, then `second`; commit it, or take it all back as an
    /// input method does on Escape.
    pub fn compose(
        &self,
        first: &str,
        second: &str,
        commit: bool,
        wait: &dyn Fn(u64),
    ) -> windows::core::Result<()> {
        self.compose_steps(&[first.into(), second.into()], commit, &|_| {
            wait(100);
            true
        })
    }

    /// Compose each text of `steps` in the place of the one before it, in the
    /// field that has the focus now; `between` runs after each, and says
    /// whether to go on.
    pub fn compose_steps(
        &self,
        steps: &[String],
        commit: bool,
        between: &dyn Fn(usize) -> bool,
    ) -> windows::core::Result<()> {
        let draft = self.begin()?;
        for (i, step) in steps.iter().enumerate() {
            self.draft(&draft, step)?;
            if !between(i) {
                break;
            }
        }
        self.end(draft, commit)
    }

    /// A composition in the field that has the focus now, with nothing in it.
    pub fn begin(&self) -> windows::core::Result<Draft> {
        let live = Rc::default();
        let context = self.context()?;
        Ok(Draft { context, live })
    }

    /// `text` in the place of what `draft` has.
    pub fn draft(&self, draft: &Draft, text: &str) -> windows::core::Result<()> {
        let text: Vec<u16> = text.encode_utf16().collect();
        let (slot, inside) = (draft.live.clone(), draft.context.clone());
        self.edit_in(
            &draft.context,
            true,
            Box::new(move |cookie| {
                if let Some((_, range)) = slot.borrow().as_ref() {
                    // SAFETY: inside an edit session with leave to write.
                    return unsafe { range.SetText(cookie, 0, &text) };
                }
                // SAFETY: as above.
                unsafe {
                    let insert: ITfInsertAtSelection = inside.cast()?;
                    let range = insert.InsertTextAtSelection(cookie, TF_IAS_QUERYONLY, &[])?;
                    let compositions: ITfContextComposition = inside.cast()?;
                    let sink: ITfCompositionSink = passed(IEnded::from(Sink));
                    let composition = compositions.StartComposition(cookie, &range, &sink)?;
                    range.SetText(cookie, 0, &text)?;
                    *slot.borrow_mut() = Some((composition, range));
                }
                Ok(())
            }),
        )
    }

    /// It is over: committed, or all taken back as on Escape.
    pub fn end(&self, draft: Draft, commit: bool) -> windows::core::Result<()> {
        let Draft { context, live } = draft;
        self.edit_in(
            &context,
            true,
            Box::new(move |cookie| {
                let (composition, range) = live.borrow_mut().take().ok_or(E_FAIL)?;
                // SAFETY: as above.
                unsafe {
                    if !commit {
                        range.SetText(cookie, 0, &[])?;
                    }
                    composition.EndComposition(cookie)
                }
            }),
        )
    }

    /// `text` at the selection, by an input method that does not compose.
    pub fn insert(&self, text: &str) -> windows::core::Result<()> {
        let text: Vec<u16> = text.encode_utf16().collect();
        let context = self.context()?;
        let inside = context.clone();
        self.edit_in(
            &context,
            true,
            Box::new(move |cookie| {
                // SAFETY: inside an edit session with leave to write.
                unsafe {
                    let insert: ITfInsertAtSelection = inside.cast()?;
                    insert
                        .InsertTextAtSelection(cookie, Default::default(), &text)
                        .map(drop)
                }
            }),
        )
    }

    /// The document with the focus loses its contexts.
    pub fn take_out(&self) -> windows::core::Result<()> {
        // SAFETY: plain calls on live objects.
        unsafe { self.manager.GetFocus()?.Pop(TF_POPF_ALL) }
    }

    /// Where the selection is on the screen: an input method asks this to
    /// place its candidates.
    pub fn text_rect(&self) -> windows::core::Result<(i32, i32, i32, i32)> {
        let context = self.context()?;
        let place = Rc::new(RefCell::new(RECT::default()));
        let out = place.clone();
        self.edit(
            false,
            Box::new(move |cookie| {
                // SAFETY: valid out-pointers, inside an edit session.
                unsafe {
                    let view = context.GetActiveView()?;
                    let mut selection = [TF_SELECTION::default()];
                    let mut got = 0;
                    context.GetSelection(cookie, TF_DEFAULT_SELECTION, &mut selection, &mut got)?;
                    let range = std::mem::ManuallyDrop::take(&mut selection[0].range)
                        .ok_or::<windows::core::Error>(E_FAIL.into())?;
                    let (mut r, mut clipped) = (RECT::default(), BOOL(0));
                    view.GetTextExt(cookie, &range, &mut r, &mut clipped)?;
                    *out.borrow_mut() = r;
                }
                Ok(())
            }),
        )?;
        let r = *place.borrow();
        Ok((r.left, r.top, r.right, r.bottom))
    }
}

/// An input method of the system for `language`, in this session of a test
/// machine, ready to take Latin letters. The answer says what is active then.
pub fn use_language(service: &Service, language: u16) -> windows::core::Result<String> {
    // SAFETY: plain calls; the out-values are valid for writes.
    unsafe {
        let profiles: ITfInputProcessorProfileMgr =
            CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
        let all = profiles.EnumProfiles(language)?;
        let mut said = Vec::new();
        loop {
            let mut one = [TF_INPUTPROCESSORPROFILE::default()];
            let mut got = 0;
            all.Next(&mut one, &mut got)?;
            if got == 0 {
                return Err(E_FAIL.into());
            }
            let one = one[0];
            if one.dwProfileType == TF_PROFILETYPE_INPUTPROCESSOR
                && one.catid == GUID_TFCAT_TIP_KEYBOARD
            {
                let done = profiles.ActivateProfile(
                    TF_PROFILETYPE_INPUTPROCESSOR,
                    language,
                    &one.clsid,
                    &one.guidProfile,
                    Default::default(),
                    TF_IPPMF_FORSESSION
                        | TF_IPPMF_ENABLEPROFILE
                        | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
                );
                said.push(format!("activated: {done:?}"));
                break;
            }
        }
        let mut now = TF_INPUTPROCESSORPROFILE::default();
        profiles.GetActiveProfile(&GUID_TFCAT_TIP_KEYBOARD, &mut now)?;
        said.push(format!(
            "active: type {}, language {:#06x}, flags {:#x}",
            now.dwProfileType, now.langid, now.dwFlags
        ));
        let states: ITfCompartmentMgr = service.manager.cast()?;
        for (name, what, value) in [
            // Hiragana from Latin letters, for the Japanese one.
            (
                "conversion",
                GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION,
                0x19,
            ),
            ("open", GUID_COMPARTMENT_KEYBOARD_OPENCLOSE, 1),
        ] {
            let state = states.GetCompartment(&what)?;
            // The Korean one has one mode for its letters.
            let value = if (language, name) == (0x0412, "conversion") {
                1
            } else {
                value
            };
            if language != 0x0804 {
                state.SetValue(service.client, &VARIANT::from(value))?;
            }
            let value = state.GetValue()?;
            said.push(format!("{name}: {:?}", i32::try_from(&value).ok()));
        }
        Ok(said.join(", "))
    }
}

impl Service {
    /// What the field with the focus tells an input method: whether to keep
    /// out of it.
    pub fn state(&self) -> windows::core::Result<String> {
        let context = self.context()?;
        let mut said = Vec::new();
        // SAFETY: plain calls on live objects.
        unsafe {
            let states: ITfCompartmentMgr = context.cast()?;
            for (name, what) in [
                ("keyboard disabled", GUID_COMPARTMENT_KEYBOARD_DISABLED),
                ("empty context", GUID_COMPARTMENT_EMPTYCONTEXT),
            ] {
                let value = states.GetCompartment(&what)?.GetValue()?;
                said.push(format!("{name}: {:?}", i32::try_from(&value).ok()));
            }
            let status = context.GetStatus()?;
            said.push(format!(
                "status {:#x} {:#x}",
                status.dwDynamicFlags, status.dwStaticFlags
            ));
            let old = ImmGetContext(GetFocus());
            said.push(format!("an IMM context: {}", !old.is_invalid()));
        }
        said.push(format!("input scopes: {:?}", self.scopes()));
        Ok(said.join(", "))
    }

    /// What the field says its text is: 31 is a password.
    fn scopes(&self) -> windows::core::Result<Vec<i32>> {
        let context = self.context()?;
        let found = Rc::new(RefCell::new(Vec::new()));
        let out = found.clone();
        self.edit(
            false,
            Box::new(move |cookie| {
                // SAFETY: valid out-pointers, inside an edit session; the
                // array is ours to free.
                unsafe {
                    let property = context.GetAppProperty(&GUID_PROP_INPUTSCOPE)?;
                    let start = context.GetStart(cookie)?;
                    let value = property.GetValue(cookie, &start)?;
                    let scope: ITfInputScope = IUnknown062::try_from(&value)?.cast()?;
                    let (mut list, mut count) = (std::ptr::null_mut(), 0);
                    scope.GetInputScopes(&mut list, &mut count)?;
                    for i in 0..count as usize {
                        out.borrow_mut().push((*list.add(i)).0);
                    }
                    CoTaskMemFree(Some(list.cast()));
                }
                Ok(())
            }),
        )?;
        let found = found.borrow().clone();
        Ok(found)
    }

    /// Tell input methods to keep out of the field with the focus.
    pub fn keep_out(&self) -> windows::core::Result<()> {
        // SAFETY: plain calls on live objects.
        unsafe {
            let states: ITfCompartmentMgr = self.context()?.cast()?;
            states
                .GetCompartment(&GUID_COMPARTMENT_KEYBOARD_DISABLED)?
                .SetValue(self.client, &VARIANT::from(1))
        }
    }

    /// Which input context has the text focus, or 0: only to compare.
    pub fn focused(&self) -> usize {
        self.context().map_or(0, |c| c.as_raw() as usize)
    }

    /// Whether an input method finds a context to write into: Windows has an
    /// empty one of its own for a window without text.
    pub fn is_open(&self) -> bool {
        self.context().is_ok_and(|context| {
            // SAFETY: plain calls on live objects.
            let empty = unsafe {
                context
                    .cast::<ITfCompartmentMgr>()
                    .and_then(|states| states.GetCompartment(&GUID_COMPARTMENT_EMPTYCONTEXT))
                    .and_then(|state| state.GetValue())
            };
            !empty.is_ok_and(|value| i32::try_from(&value) == Ok(1))
        })
    }

    /// A context more, in the document with the text focus.
    pub fn push_now(&self) -> windows::core::Result<()> {
        self.push(None)
    }

    /// The same with one whose text is in `hwnd`, as its view says.
    pub fn push_of(&self, hwnd: HWND) -> windows::core::Result<()> {
        self.push(Some(hwnd))
    }

    fn push(&self, hwnd: Option<HWND>) -> windows::core::Result<()> {
        // SAFETY: plain calls on live objects; the out-values are valid, and
        // the context keeps its owner.
        unsafe {
            let document = self.manager.GetFocus()?;
            let (mut new, mut cookie) = (None, 0);
            document.CreateContext(self.client, 0, None, &mut new, &mut cookie)?;
            let context = new.ok_or(E_FAIL)?;
            if let Some(hwnd) = hwnd {
                let owner: IUnknown062 = passed(IOwner::from(Owner(hwnd.0 as usize)));
                let source: ITfSource = context.cast()?;
                source.AdviseSink(&ITfContextOwner::IID, &owner)?;
                if context.GetActiveView()?.GetWnd()? != hwnd {
                    return Err(E_FAIL.into());
                }
            }
            document.Push(&context)
        }
    }

    /// From now on a context that is taken away is followed by another.
    pub fn push_again(&self) -> windows::core::Result<()> {
        let again = Again {
            client: self.client,
            inside: OneThread::new(Cell::new(false)),
        };
        let sink: windows::core::IUnknown = passed(IFocus::from(again));
        // SAFETY: plain calls; the manager keeps the sink to the thread's end.
        unsafe {
            let source: ITfSource = self.manager.cast()?;
            source.AdviseSink(&ITfThreadMgrEventSink::IID, &sink)?;
        }
        Ok(())
    }

    /// Take the input context away from the field with the focus: the thread's
    /// text focus goes to a document without one.
    pub fn take_away(&self) -> windows::core::Result<()> {
        // SAFETY: plain calls; the manager keeps the document it focuses.
        unsafe {
            let empty = self.manager.CreateDocumentMgr()?;
            self.manager.SetFocus(&empty)
        }
    }

    /// Keep the input context away from the field with the focus while
    /// `secret` says it is a password. The answer's function asks again: for
    /// the field's own report of the focus.
    pub fn keep_away(
        &self,
        secret: impl Fn() -> bool + 'static,
    ) -> windows::core::Result<Rc<dyn Fn()>> {
        // SAFETY: plain calls; the manager keeps the sink to the thread's end.
        unsafe {
            let empty = self.manager.CreateDocumentMgr()?;
            let (manager, inside) = (self.manager.clone(), Cell::new(false));
            let look: Rc<dyn Fn()> = Rc::new(move || {
                // Our own change is told too.
                if inside.get() || !secret() {
                    return;
                }
                if manager.GetFocus().is_ok_and(|now| now == empty) {
                    return;
                }
                inside.set(true);
                if let Err(error) = manager.SetFocus(&empty) {
                    println!("RESULT not taken away: {error}");
                }
                inside.set(false);
            });
            let sink: windows::core::IUnknown =
                passed(IFocus::from(Watcher(OneThread::new(look.clone()))));
            let source: ITfSource = self.manager.cast()?;
            source.AdviseSink(&ITfThreadMgrEventSink::IID, &sink)?;
            Ok(look)
        }
    }
}

/// The input methods the system has.
pub fn input_methods() -> String {
    let list = || -> windows::core::Result<Vec<String>> {
        let mut names = Vec::new();
        // SAFETY: plain calls; the out-values are valid for writes.
        unsafe {
            let profiles: ITfInputProcessorProfileMgr =
                CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
            let all = profiles.EnumProfiles(0)?;
            loop {
                let mut one = [TF_INPUTPROCESSORPROFILE::default()];
                let mut got = 0;
                if all.Next(&mut one, &mut got).is_err() || got == 0 {
                    break;
                }
                let kind = if one[0].dwProfileType == TF_PROFILETYPE_INPUTPROCESSOR {
                    "input method"
                } else {
                    "layout"
                };
                names.push(format!("{kind} {:#06x}", one[0].langid));
            }
        }
        Ok(names)
    };
    match list() {
        Ok(names) => names.join(", "),
        Err(error) => HRESULT::from(error).message(),
    }
}
