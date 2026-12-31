//! A small input method of the tests' own, inside the test process: it
//! composes through the Text Services Framework, as an installed one does, so
//! Windows itself sends the `WM_IME_*` messages.
//!
//! It changes nothing on the machine. Its profile is registered for this
//! process alone (`TF_RP_LOCALPROCESS`), and so is its class. No installed
//! input method is turned on: that writes the user's settings
//! (`TF_IPPMF_ENABLEPROFILE`), and so does Microsoft's Japanese one by itself
//! the first time it runs. The keyboard layout stays what it is.
//!
//! Windows itself keeps one thing: the place of its own composition window,
//! under `HKCU\Software\Microsoft\CTF\CUAS`, from the first composition of any
//! kind in a process. Nobody can tell whose that key is, so nothing here
//! touches it, and tests that compose run where it matters to no one
//! ([`may_compose`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::core::{implement, IUnknown, Interface, Ref, Result, BOOL, GUID};
use windows::Win32::Foundation::{CLASS_E_NOAGGREGATION, E_FAIL};
use windows::Win32::System::Com::{
    CoCreateInstance, CoRegisterClassObject, CoRevokeClassObject, IClassFactory,
    IClassFactory_Impl, CLSCTX_INPROC_SERVER, REGCLS_MULTIPLEUSE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardLayoutList, HKL};
use windows::Win32::UI::TextServices::*;

/// Whether this test may compose here, with this input method or the driver's
/// messages: in CI, or where `ALUMINIUM_TEST_COMPOSITION=1` asks for it.
/// Otherwise it says that the test is skipped.
pub(super) fn may_compose() -> bool {
    let asked = std::env::var("ALUMINIUM_TEST_COMPOSITION").as_deref() == Ok("1");
    let may = asked || std::env::var_os("CI").is_some();
    if !may {
        eprintln!(
            "skipped: a composition makes Windows write to the user's registry; \
             set ALUMINIUM_TEST_COMPOSITION=1 to compose"
        );
    }
    may
}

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

/// No client of the framework's.
const NOBODY: u32 = 0;

const CLASS: GUID = GUID::from_u128(0x5b0f4a52_3d0f_4a4e_9d0c_6c1f2f0a7e31);
const PROFILE: GUID = GUID::from_u128(0x5b0f4a52_3d0f_4a4e_9d0c_6c1f2f0a7e32);

/// What Windows makes and activates. It only keeps the number Windows gives it
/// as an input method: an `EDIT` is not told of anybody else's composition
/// before its end.
#[implement(ITfTextInputProcessor)]
struct Processor(Rc<Cell<u32>>);

impl ITfTextInputProcessor_Impl for Processor_Impl {
    fn Activate(&self, _: Ref<ITfThreadMgr>, client: u32) -> Result<()> {
        self.0.set(client);
        Ok(())
    }

    /// The keyboard layout takes its place before long, but Windows still knows its
    /// compositions by the number it had.
    fn Deactivate(&self) -> Result<()> {
        Ok(())
    }
}

#[implement(IClassFactory)]
struct Factory(Rc<Cell<u32>>);

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        wanted: *const GUID,
        made: *mut *mut std::ffi::c_void,
    ) -> Result<()> {
        if !outer.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let processor: ITfTextInputProcessor = Processor(self.0.clone()).into();
        // SAFETY: COM's own pointers.
        unsafe { processor.query(wanted, made).ok() }
    }

    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

/// The input method as Windows knows it, in this process alone.
struct Profile {
    profiles: ITfInputProcessorProfileMgr,
    language: u16,
    class: u32,
    client: Rc<Cell<u32>>,
}

impl Profile {
    fn start(language: u16) -> Result<Self> {
        let client = Rc::new(Cell::new(NOBODY));
        // SAFETY: plain calls; each step is undone by the drop.
        unsafe {
            let profiles: ITfInputProcessorProfileMgr =
                CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
            let factory: IClassFactory = Factory(client.clone()).into();
            let class =
                CoRegisterClassObject(&CLASS, &factory, CLSCTX_INPROC_SERVER, REGCLS_MULTIPLEUSE)?;
            let profile = Profile {
                profiles,
                language,
                class,
                client,
            };
            let name: Vec<u16> = "Aluminium tests".encode_utf16().collect();
            profile.profiles.RegisterProfile(
                &CLASS,
                language,
                &PROFILE,
                &name,
                &[],
                0,
                HKL::default(),
                0,
                true,
                TF_RP_LOCALPROCESS,
            )?;
            profile.profiles.ActivateProfile(
                TF_PROFILETYPE_INPUTPROCESSOR,
                language,
                &CLASS,
                &PROFILE,
                HKL::default(),
                TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
            )?;
            if profile.client.get() == NOBODY {
                return Err(windows::core::Error::new(E_FAIL, "it was not activated"));
            }
            Ok(profile)
        }
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        // SAFETY: ends what `start` began.
        unsafe {
            let _ = self.profiles.UnregisterProfile(
                &CLASS,
                self.language,
                &PROFILE,
                TF_URP_LOCALPROCESS,
            );
            let _ = CoRevokeClassObject(self.class);
        }
    }
}

type Live = Rc<RefCell<Option<(ITfContext, ITfComposition, ITfRange)>>>;

/// The input method, on the thread that made it. It has one composition at a
/// time.
pub(super) struct TextService {
    manager: ITfThreadMgr,
    live: Live,
    ended: Rc<Cell<bool>>,
    /// Goes after the manager is told to end (`drop`).
    profile: Profile,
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
    /// `None`, with a message, on a machine that lets no input method run; in
    /// CI that is a failure, or nobody would notice.
    pub(super) fn start() -> Option<Self> {
        if !may_compose() {
            return None;
        }
        match Self::try_start() {
            Ok(service) => Some(service),
            Err(error) => {
                assert!(
                    std::env::var_os("CI").is_none(),
                    "no input method in the tests: {error}"
                );
                println!("SKIPPED: no input method can run here: {error}");
                None
            }
        }
    }

    fn try_start() -> Result<Self> {
        // SAFETY: the thread's own manager; its state is this thread's.
        unsafe {
            let manager: ITfThreadMgr =
                CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER)?;
            manager.Activate()?;
            let profile = Profile::start(GetKeyboardLayout(0).0 as usize as u16)?;
            Ok(Self {
                manager,
                live: Rc::default(),
                ended: Rc::default(),
                profile,
            })
        }
    }

    fn edit(&self, context: &ITfContext, f: Edit) -> Result<()> {
        let session: ITfEditSession = Session(f).into();
        let client = self.profile.client.get();
        // SAFETY: the session runs before the call returns.
        unsafe { context.RequestEditSession(client, &session, TF_ES_SYNC | TF_ES_READWRITE)? }.ok()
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
}

/// What a [`TextService`] could leave behind: the layouts there are, and the
/// one in use.
pub(super) fn machine() -> (Vec<isize>, isize) {
    let mut there = [HKL::default(); 64];
    // SAFETY: plain queries; the list is valid for writes.
    let (n, active) = unsafe {
        (
            GetKeyboardLayoutList(Some(&mut there)).max(0) as usize,
            GetKeyboardLayout(0),
        )
    };
    let mut all: Vec<isize> = there[..n].iter().map(|l| l.0 as isize).collect();
    all.sort_unstable();
    (all, active.0 as isize)
}
