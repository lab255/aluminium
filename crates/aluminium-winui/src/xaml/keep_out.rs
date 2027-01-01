//! No input method in a password field, as on the other platforms: its text
//! contexts are taken away when the thread's text focus moves while XAML's
//! focus is on such a field, when the field says that it has the focus, when
//! one is added, and before each key. Only the field's own: another window of
//! the same thread keeps its.
//!
//! A field whose context cannot be taken away takes no typed text
//! ([`Secret::refuse`]). It is never left as it is without a word.
#![allow(non_snake_case)]

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use windows::core::{IUnknown as Unknown, Interface};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::TextServices::{
    CLSID_TF_ThreadMgr, ITfCompartmentMgr, ITfContext, ITfDocumentMgr, ITfSource, ITfThreadMgr,
    ITfThreadMgrEventSink, GUID_COMPARTMENT_EMPTYCONTEXT, TF_POPF_ALL,
};
use windows_core::{implement_decl, interface_decl, IUnknown, HRESULT};

use super::local::{contain, OneThread};

/// A field that is to have no input method.
pub(crate) trait Secret {
    /// Whether it has the keyboard, and not only its window's focus.
    fn has_focus(&self) -> bool;
    /// Whether `hwnd` is the window it is in, or in that.
    fn is_inside(&self, hwnd: HWND) -> bool;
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

    /// A key comes, and the field does not have it yet.
    pub(crate) fn before_key(&self) {
        self.0.look();
    }

    /// Whether an input method could have made a change of the field with the
    /// focus: there is a context again, or nobody knows. It is taken away then,
    /// or refused.
    pub(crate) fn let_in(&self) -> bool {
        let field = self.0.focused();
        let open = field.is_some_and(|field| !matches!(self.0.open(&*field), Ok(None)));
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

    /// The field of ours that has the keyboard.
    fn focused(&self) -> Option<Rc<dyn Secret>> {
        let fields: Vec<_> = {
            let fields = self.fields.borrow();
            fields.iter().filter_map(Weak::upgrade).collect()
        };
        fields.into_iter().find(|field| field.has_focus())
    }

    /// The text focus may be on a field of ours: see to it.
    fn look(&self) {
        if self.inside.replace(true) {
            return;
        }
        if let Some(field) = self.focused() {
            if let Err(why) = self.empty(&*field) {
                field.refuse(&why);
            }
        }
        self.inside.set(false);
    }

    /// The document with the text focus, if it is `field`'s and has a context.
    fn open(&self, field: &dyn Secret) -> Result<Option<ITfDocumentMgr>, String> {
        // SAFETY: plain calls on live objects.
        let Some(document) = there(unsafe { self.manager.GetFocus() })? else {
            return Ok(None);
        };
        let ours = is_of(field, window_of(&document));
        Ok((ours && is_open(&document)?).then_some(document))
    }

    /// Take from `field`'s document what an input method would write into.
    fn empty(&self, field: &dyn Secret) -> Result<(), String> {
        let Some(document) = self.open(field)? else {
            return Ok(());
        };
        // SAFETY: a plain call on a live object.
        let popped = unsafe { document.Pop(TF_POPF_ALL) };
        // Asked itself: without a context it may not have the text focus.
        match (is_open(&document)?, popped) {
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

/// What Windows answers with, or that there is none. A question that fails says
/// neither.
fn there<T>(answer: windows::core::Result<T>) -> Result<Option<T>, String> {
    match answer {
        Ok(it) => Ok(Some(it)),
        Err(none) if none.code().is_ok() => Ok(None),
        Err(why) => Err(format!("its text context is not known: {why}")),
    }
}

/// Whether an input method finds a context in `document` to write into: one
/// that is there, and not the one Windows puts in the place of none.
fn is_open(document: &ITfDocumentMgr) -> Result<bool, String> {
    // SAFETY: a plain call on a live object.
    let context = there(unsafe { document.GetTop() })?;
    Ok(context.is_some_and(|context| !is_none(&context)))
}

/// Whether a document whose text is in `hwnd` is `field`'s, which has the
/// keyboard. One that names no window is.
fn is_of(field: &dyn Secret, hwnd: Option<HWND>) -> bool {
    hwnd.is_none_or(|hwnd| field.is_inside(hwnd))
}

/// The window that `document`'s text is in, if one of its contexts says so.
fn window_of(document: &ITfDocumentMgr) -> Option<HWND> {
    // SAFETY: plain calls on live objects.
    unsafe {
        let contexts = [document.GetTop(), document.GetBase()];
        contexts.into_iter().flatten().find_map(|context| {
            let hwnd = context
                .GetActiveView()
                .and_then(|view| view.GetWnd())
                .ok()?;
            (!hwnd.is_invalid()).then_some(hwnd)
        })
    }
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
        contain(|| {
            if let Some(watch) = self.0.get().upgrade() {
                watch.look();
            }
        });
        HRESULT(0)
    }

    unsafe fn OnPopContext(&self, _: Raw) -> HRESULT {
        HRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use windows::core::{w, Error};
    use windows::Win32::Foundation::{E_FAIL, HWND};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_STYLE, WS_CHILD, WS_POPUP,
    };

    use super::{is_of, there, Secret};
    use crate::content::windows::is_or_has;

    /// A field in this window, which asks as the content does.
    struct In(HWND);

    impl Secret for In {
        fn has_focus(&self) -> bool {
            true
        }
        fn is_inside(&self, hwnd: HWND) -> bool {
            is_or_has(self.0, hwnd)
        }
        fn refuse(&self, _: &str) {}
    }

    #[test]
    fn another_windows_document_is_not_the_fields() {
        let window = |style: WINDOW_STYLE, parent: Option<HWND>| {
            // SAFETY: a window of a class of Windows' own, which is not shown.
            let made = unsafe {
                CreateWindowExW(
                    Default::default(),
                    w!("STATIC"),
                    None,
                    style,
                    0,
                    0,
                    9,
                    9,
                    parent,
                    None,
                    None,
                    None,
                )
            };
            made.expect("a window")
        };
        let [own, other] = [(); 2].map(|()| window(WS_POPUP, None));
        let island = window(WS_CHILD, Some(own));
        let its = window(WS_CHILD, Some(island));
        let theirs = window(WS_CHILD, Some(other));
        for (hwnd, want) in [
            (Some(own), true),
            (Some(island), true),
            (Some(its), true),
            (Some(other), false),
            (Some(theirs), false),
            (None, true),
        ] {
            assert_eq!(is_of(&In(own), hwnd), want, "{hwnd:?}");
        }
        for window in [own, other] {
            // SAFETY: made above, by this thread.
            unsafe { DestroyWindow(window) }.expect("it goes");
        }
    }

    #[test]
    fn a_question_that_fails_is_no_answer() {
        assert_eq!(there(Ok(1)), Ok(Some(1)));
        assert_eq!(there::<u32>(Err(Error::empty())), Ok(None));
        assert!(there::<u32>(Err(E_FAIL.into())).is_err());
    }
}
