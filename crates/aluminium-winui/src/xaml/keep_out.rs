//! No input method in a password field, as on the other platforms: its text
//! contexts are taken away when the thread's text focus moves while XAML's
//! focus is on such a field, and when the field says that it has the focus.
//!
//! A field whose context cannot be taken away takes no typed text
//! ([`Secret::refuse`]). It is never left as it is without a word.
#![allow(non_snake_case)]

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use windows::core::{IUnknown as Unknown, Interface};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::TextServices::{
    CLSID_TF_ThreadMgr, ITfCompartmentMgr, ITfContext, ITfDocumentMgr, ITfSource, ITfThreadMgr,
    ITfThreadMgrEventSink, GUID_COMPARTMENT_EMPTYCONTEXT, TF_POPF_ALL,
};
use windows_core::{implement_decl, interface_decl, IUnknown, HRESULT};

use super::local::{contain, OneThread};

/// A field that is to have no input method.
pub(crate) trait Secret {
    fn has_focus(&self) -> bool;
    /// One could not be kept out of it: take no typed text from now on.
    fn refuse(&self, why: &str);
}

/// A field that is looked after, as long as this lives.
pub(crate) struct Kept(Rc<Watch>);

struct Watch {
    manager: ITfThreadMgr,
    sink: Cell<Option<u32>>,
    fields: RefCell<Vec<Weak<dyn Secret>>>,
    /// What we do to a document is told too.
    inside: Cell<bool>,
}

thread_local! {
    /// There while there is a field.
    static WATCH: RefCell<Weak<Watch>> = const { RefCell::new(Weak::new()) };
}

/// Look after `field` from now on.
pub(crate) fn keep(field: Weak<dyn Secret>) -> windows::core::Result<Kept> {
    let there = WATCH.with_borrow(Weak::upgrade);
    let watch = match there {
        Some(watch) => watch,
        None => {
            let watch = Watch::start()?;
            WATCH.set(Rc::downgrade(&watch));
            watch
        }
    };
    let mut fields = watch.fields.borrow_mut();
    fields.retain(|field| field.strong_count() > 0);
    fields.push(field);
    drop(fields);
    Ok(Kept(watch))
}

impl Kept {
    /// The field has the focus now, says XAML.
    pub(crate) fn got_focus(&self) {
        self.0.look();
    }

    /// Whether an input method could have made a change of the field with the
    /// focus: there is a context again. It is taken away then, or refused.
    pub(crate) fn let_in(&self) -> bool {
        // SAFETY: a plain call on a live object.
        let document = unsafe { self.0.manager.GetFocus() };
        let open = document.is_ok_and(|document| is_open(&document));
        if open {
            self.0.look();
        }
        open
    }
}

impl Watch {
    fn start() -> windows::core::Result<Rc<Self>> {
        // SAFETY: the thread's own manager, which XAML uses too.
        let manager: ITfThreadMgr = unsafe {
            let manager: ITfThreadMgr =
                CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER)?;
            manager.Activate()?;
            manager
        };
        // From here on dropping it undoes the above.
        let watch = Rc::new(Self {
            manager,
            sink: Cell::new(None),
            fields: RefCell::default(),
            inside: Cell::new(false),
        });
        let sink = IThreadSink::from(Moved(OneThread::new(Rc::downgrade(&watch))));
        // SAFETY: the same object for the other release of `windows-core`, whose
        // reference moves; the manager keeps the sink.
        unsafe {
            let sink = Unknown::from_raw(windows_core::Interface::into_raw(sink));
            let source: ITfSource = watch.manager.cast()?;
            let cookie = source.AdviseSink(&ITfThreadMgrEventSink::IID, &sink)?;
            watch.sink.set(Some(cookie));
        }
        Ok(watch)
    }

    /// The text focus may be on a field of ours: see to it.
    fn look(&self) {
        if self.inside.replace(true) {
            return;
        }
        let fields: Vec<_> = {
            let fields = self.fields.borrow();
            fields.iter().filter_map(Weak::upgrade).collect()
        };
        if let Some(field) = fields.iter().find(|field| field.has_focus()) {
            if let Err(why) = self.empty() {
                field.refuse(&why);
            }
        }
        self.inside.set(false);
    }

    /// Take from the document with the text focus what an input method would
    /// write into.
    fn empty(&self) -> Result<(), String> {
        // SAFETY: plain calls on live objects, here and in `is_open`.
        let document = unsafe { self.manager.GetFocus() };
        let Some(document) = document.ok().filter(is_open) else {
            return Ok(());
        };
        // SAFETY: as above.
        let popped = unsafe { document.Pop(TF_POPF_ALL) };
        match (is_open(&document), popped) {
            (false, _) => Ok(()),
            (true, Ok(())) => Err("it has another text context".into()),
            (true, Err(why)) => Err(format!("its text context stays: {why}")),
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: what `start` did, undone on the same thread.
        unsafe {
            if let (Some(sink), Ok(source)) = (self.sink.get(), self.manager.cast::<ITfSource>()) {
                let _ = source.UnadviseSink(sink);
            }
            let _ = self.manager.Deactivate();
        }
    }
}

/// Whether an input method finds a context to write into: one that is there,
/// and not the one Windows puts in the place of none.
fn is_open(document: &ITfDocumentMgr) -> bool {
    // SAFETY: plain calls on a live object.
    unsafe { document.GetTop() }.is_ok_and(|context| !is_none(&context))
}

fn is_none(context: &ITfContext) -> bool {
    // SAFETY: as above.
    let value = unsafe {
        let states = context.cast::<ITfCompartmentMgr>();
        states
            .and_then(|states| states.GetCompartment(&GUID_COMPARTMENT_EMPTYCONTEXT))
            .and_then(|state| state.GetValue())
    };
    value.is_ok_and(|value| i32::try_from(&value) == Ok(1))
}

type Raw = *mut c_void;

// `ITfThreadMgrEventSink`, for the release of `windows-core` that can
// implement it here.
interface_decl! {
    unsafe trait IThreadSink(IThreadSink_Vtbl, IThreadSink_Impl): IUnknown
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

struct Moved(OneThread<Weak<Watch>>);

implement_decl! {
    impl Moved as Moved_Impl: [IThreadSink]
}

impl IThreadSink_Impl for Moved_Impl {
    unsafe fn OnInitDocumentMgr(&self, _: Raw) -> HRESULT {
        HRESULT(0)
    }

    unsafe fn OnUninitDocumentMgr(&self, _: Raw) -> HRESULT {
        HRESULT(0)
    }

    unsafe fn OnSetFocus(&self, _: Raw, _: Raw) -> HRESULT {
        contain(|| {
            if let Some(watch) = self.0.get().upgrade() {
                watch.look();
            }
        });
        HRESULT(0)
    }

    unsafe fn OnPushContext(&self, _: Raw) -> HRESULT {
        HRESULT(0)
    }

    unsafe fn OnPopContext(&self, _: Raw) -> HRESULT {
        HRESULT(0)
    }
}
