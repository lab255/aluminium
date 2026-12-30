//! A small input method of the tests' own, inside the test process: it
//! composes through the Text Services Framework, as an installed one does, so
//! Windows itself sends the `WM_IME_*` messages.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::core::{implement, Interface, Ref, Result};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::TextServices::*;

type Edit = Box<dyn Fn(u32) -> Result<()>>;

#[implement(ITfEditSession)]
struct Session(Edit);

impl ITfEditSession_Impl for Session_Impl {
    fn DoEditSession(&self, cookie: u32) -> Result<()> {
        (self.0)(cookie)
    }
}

/// Told when the text's owner ends the composition itself.
#[implement(ITfCompositionSink)]
struct Ended(Rc<Cell<bool>>);

impl ITfCompositionSink_Impl for Ended_Impl {
    fn OnCompositionTerminated(&self, _: u32, _: Ref<ITfComposition>) -> Result<()> {
        self.0.set(true);
        Ok(())
    }
}

type Live = Rc<RefCell<Option<(ITfContext, ITfComposition, ITfRange)>>>;

/// The input method, on the thread that made it. It has one composition at a
/// time.
pub(super) struct TextService {
    manager: ITfThreadMgr,
    client: u32,
    live: Live,
    ended: Rc<Cell<bool>>,
}

impl Drop for TextService {
    fn drop(&mut self) {
        self.live.take();
        // SAFETY: ends what `start` began on this thread.
        unsafe {
            let _ = self.manager.Deactivate();
        }
    }
}

impl TextService {
    pub(super) fn start() -> Result<Self> {
        // SAFETY: the thread's own manager.
        unsafe {
            let manager: ITfThreadMgr =
                CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER)?;
            let client = manager.Activate()?;
            Ok(Self {
                manager,
                client,
                live: Rc::default(),
                ended: Rc::default(),
            })
        }
    }

    fn edit(&self, context: &ITfContext, f: Edit) -> Result<()> {
        let session: ITfEditSession = Session(f).into();
        // SAFETY: the session runs before the call returns.
        unsafe { context.RequestEditSession(self.client, &session, TF_ES_SYNC | TF_ES_READWRITE)? }
            .ok()
    }

    /// Whether the text's owner ended the composition.
    pub(super) fn ended(&self) -> bool {
        self.ended.get()
    }

    /// Start a composition of `text` in whatever has the focus. An error when
    /// nothing there takes one.
    pub(super) fn begin(&self, text: &str) -> Result<()> {
        // SAFETY: plain calls on live objects.
        let context = unsafe { self.manager.GetFocus()?.GetTop()? };
        self.ended.set(false);
        self.live.take();
        let text: Vec<u16> = text.encode_utf16().collect();
        let (live, inside, ended) = (self.live.clone(), context.clone(), self.ended.clone());
        self.edit(
            &context,
            Box::new(move |cookie| {
                // SAFETY: inside an edit session with leave to write.
                unsafe {
                    let insert: ITfInsertAtSelection = inside.cast()?;
                    let range = insert.InsertTextAtSelection(cookie, TF_IAS_QUERYONLY, &[])?;
                    let compositions: ITfContextComposition = inside.cast()?;
                    let sink: ITfCompositionSink = Ended(ended.clone()).into();
                    let composition = compositions.StartComposition(cookie, &range, &sink)?;
                    range.SetText(cookie, 0, &text)?;
                    live.replace(Some((inside.clone(), composition, range)));
                }
                Ok(())
            }),
        )
    }

    /// Show `text` as the marked text, in the place of what was there.
    pub(super) fn show(&self, text: &str) -> Result<()> {
        let (context, _, range) = self.live.borrow().clone().ok_or(E_FAIL)?;
        let text: Vec<u16> = text.encode_utf16().collect();
        self.edit(
            &context,
            // SAFETY: inside an edit session with leave to write.
            Box::new(move |cookie| unsafe { range.SetText(cookie, 0, &text) }),
        )
    }

    /// Commit what is shown.
    pub(super) fn commit(&self) -> Result<()> {
        let (context, composition, _) = self.live.take().ok_or(E_FAIL)?;
        self.edit(
            &context,
            // SAFETY: as above.
            Box::new(move |cookie| unsafe { composition.EndComposition(cookie) }),
        )
    }

    /// Turn the system's Japanese input method on for this process: without
    /// one, Windows ends a composition in an `EDIT` by itself.
    pub(super) fn use_japanese(&self) -> Result<()> {
        const JAPANESE: u16 = 0x0411;
        // SAFETY: plain calls; the out-values are valid for writes.
        unsafe {
            let profiles: ITfInputProcessorProfileMgr =
                CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
            let all = profiles.EnumProfiles(JAPANESE)?;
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
                    return profiles.ActivateProfile(
                        TF_PROFILETYPE_INPUTPROCESSOR,
                        JAPANESE,
                        &one.clsid,
                        &one.guidProfile,
                        Default::default(),
                        TF_IPPMF_FORPROCESS
                            | TF_IPPMF_ENABLEPROFILE
                            | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
                    );
                }
            }
        }
    }
}
