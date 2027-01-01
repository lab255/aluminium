//! A text for input methods, of a view that XAML has none for: a document of the Text
//! Services Framework, in which an input method composes. The view draws what is being
//! composed, and is told what came of it.
//!
//! What is finished is read, and told, as the edit ends: a key that comes after it is
//! told after it. It is taken out of the document in an edit of its own later on, and
//! until then [`Inside::told`] says how much of the start the view has had.
#![allow(non_snake_case)]

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::ops::Range;
use std::rc::{Rc, Weak};

use windows::core::{IUnknown as Unknown, Interface, Result, BOOL};
use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL, HWND, RECT};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::TextServices::{
    CLSID_TF_ThreadMgr, ITfContext, ITfContextOwner, ITfContextOwnerCompositionServices,
    ITfContextOwnerServices, ITfDocumentMgr, ITfEditSession, ITfRange, ITfSource, ITfTextEditSink,
    ITfThreadMgr, GUID_PROP_COMPOSING, TF_ANCHOR_END, TF_ANCHOR_START,
    TF_CONTEXT_EDIT_CONTEXT_FLAGS, TF_DEFAULT_SELECTION, TF_ES_ASYNC, TF_ES_ASYNCDONTCARE,
    TF_ES_READWRITE, TF_E_NOLAYOUT, TF_POPF_ALL, TF_SELECTION, TF_TF_MOVESTART, TS_SS_NOHIDDENTEXT,
    TS_SS_TRANSITORY, TS_STATUS,
};
use windows_core::{implement_decl, interface_decl, IUnknown, HRESULT};

use super::local::{contain, OneThread};

/// A view that input methods write into.
pub(crate) trait Writes {
    /// What is being composed now, and the caret in it, in characters. None: it is over.
    fn compose(&self, text: &str, caret: usize);
    /// This is finished.
    fn commit(&self, text: &str);
    /// Where these characters of what is being composed are on the screen, in pixels.
    fn place(&self, characters: Range<usize>) -> Option<RECT>;
    /// Where the view is on the screen.
    fn whole(&self) -> Option<RECT>;
    /// The window that it is in.
    fn window(&self) -> Option<HWND>;
}

/// The document of a view, as long as this lives.
pub(crate) struct Document(Rc<Inside>);

struct Inside {
    manager: ITfThreadMgr,
    client: u32,
    document: ITfDocumentMgr,
    context: RefCell<Option<Context>>,
    view: Weak<dyn Writes>,
    /// What the view was told last of what is being composed, and the caret in it, in
    /// characters.
    composed: RefCell<(Vec<u16>, usize)>,
    /// How many compositions are not over.
    running: Cell<usize>,
    /// How much of the start the view has had, in UTF-16 units.
    told: Cell<usize>,
    /// Nobody gets what is in the document now, until it is taken out. If that fails,
    /// this context is done with: [`open`](Inside::open) makes another.
    drops: Cell<bool>,
    /// What is finished is going to be taken out.
    clears: Cell<bool>,
    /// Where the caret was when input methods last heard of it.
    placed: Cell<Option<RECT>>,
    /// Nothing can be taken out.
    #[cfg(test)]
    refuses: Cell<bool>,
}

struct Context {
    it: ITfContext,
    sinks: Vec<u32>,
}

impl Document {
    pub(crate) fn new(view: Weak<dyn Writes>) -> Result<Self> {
        // SAFETY: the thread's own manager, which XAML uses too.
        let (manager, client) = unsafe {
            let manager: ITfThreadMgr =
                CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER)?;
            let client = manager.Activate()?;
            (manager, client)
        };
        // SAFETY: a plain call on a live object.
        let document = match unsafe { manager.CreateDocumentMgr() } {
            Ok(document) => document,
            Err(why) => {
                // SAFETY: what was done above, undone.
                let _ = unsafe { manager.Deactivate() };
                return Err(why);
            }
        };
        // From here on dropping it undoes the above.
        Ok(Self(Rc::new(Inside {
            manager,
            client,
            document,
            context: RefCell::default(),
            view,
            composed: RefCell::default(),
            running: Cell::default(),
            told: Cell::default(),
            drops: Cell::default(),
            clears: Cell::default(),
            placed: Cell::default(),
            #[cfg(test)]
            refuses: Cell::default(),
        })))
    }

    /// The view has the keyboard, and takes text: input methods write here. Called again
    /// while it does, since XAML and Windows move the text focus too.
    pub(crate) fn take_focus(&self) -> Result<()> {
        self.0.open()?;
        if !self.0.has_focus() {
            // SAFETY: a plain call on live objects, with nothing borrowed.
            unsafe { self.0.manager.SetFocus(&self.0.document)? };
        }
        Ok(())
    }

    /// The view has not got the keyboard any more, or takes no text. What was being
    /// composed is dropped.
    pub(crate) fn leave(&self) {
        self.cancel();
        self.0.let_go();
    }

    /// Whether an input method is composing in it.
    pub(crate) fn is_composing(&self) -> bool {
        let inside = &self.0;
        !inside.drops.get() && (inside.running.get() > 0 || !inside.composed.borrow().0.is_empty())
    }

    /// Drop what is being composed. The view is told that it is over.
    pub(crate) fn cancel(&self) {
        if self.is_composing() {
            self.0.drop_it();
        }
    }

    /// The view shows the text at another place, maybe.
    pub(crate) fn moved(&self) {
        if self.is_composing() {
            self.0.say_place();
        }
    }
}

impl Inside {
    /// A context that input methods can write into, unless there is one.
    fn open(self: &Rc<Self>) -> Result<()> {
        // SAFETY: plain calls on live objects. Another may have taken ours out of the
        // document: then it is over with that one.
        unsafe {
            let ours = self.context.borrow().as_ref().map(|c| c.it.clone());
            let top = self.document.GetTop().ok();
            // Nobody got what is in it, and it could not be taken out.
            let is_spoilt = self.drops.get() && !self.clears.get();
            if ours.is_some() && is_same(top.as_ref(), ours.as_ref()) && !is_spoilt {
                return Ok(());
            }
            self.close();
            let sink: Unknown = passed(IComposes::from(Sink(OneThread::new(Rc::downgrade(self)))));
            let (mut context, mut cookie) = (None, 0);
            (self.document).CreateContext(self.client, 0, &sink, &mut context, &mut cookie)?;
            let it = context.ok_or(E_FAIL)?;
            let source: ITfSource = it.cast()?;
            let sinks = vec![
                source.AdviseSink(&ITfContextOwner::IID, &sink)?,
                source.AdviseSink(&ITfTextEditSink::IID, &sink)?,
            ];
            self.document.Push(&it)?;
            self.context.replace(Some(Context { it, sinks }));
        }
        Ok(())
    }

    fn close(&self) {
        if let Some(Context { it, sinks }) = self.context.take() {
            // SAFETY: what `open` did, undone.
            unsafe {
                if let Ok(source) = it.cast::<ITfSource>() {
                    for sink in sinks {
                        let _ = source.UnadviseSink(sink);
                    }
                }
                let _ = self.document.Pop(TF_POPF_ALL);
            }
        }
        self.composed.take();
        self.running.set(0);
        self.told.set(0);
        self.drops.set(false);
        self.clears.set(false);
        self.placed.set(None);
    }

    fn has_focus(&self) -> bool {
        // SAFETY: a plain call on a live object.
        let now = unsafe { self.manager.GetFocus() };
        is_same(now.ok().as_ref(), Some(&self.document))
    }

    fn let_go(&self) {
        if self.has_focus() {
            // SAFETY: a plain call on a live object. Whoever gets the keyboard says so.
            let _ = unsafe { self.manager.SetFocus(None) };
        }
    }

    fn now(&self) -> Option<ITfContext> {
        self.context.borrow().as_ref().map(|c| c.it.clone())
    }

    fn drop_it(self: &Rc<Self>) {
        let Some(context) = self.now() else {
            return;
        };
        self.drops.set(true);
        self.tell(Vec::new(), 0);
        // SAFETY: a plain call on a live object, with nothing borrowed: the sink hears
        // of it meanwhile.
        let ended = unsafe {
            let services = context.cast::<ITfContextOwnerCompositionServices>();
            services.and_then(|services| services.TerminateComposition(None))
        };
        // Refused, the text in it goes all the same.
        let _ = ended;
        self.clear(&context, TF_ES_ASYNCDONTCARE);
    }

    /// What is being composed is this now.
    fn tell(&self, text: Vec<u16>, caret: usize) {
        let now = (text, caret);
        if *self.composed.borrow() == now {
            return;
        }
        let text = String::from_utf16_lossy(&now.0);
        self.composed.replace(now);
        if let Some(view) = self.view.upgrade() {
            view.compose(&text, caret);
        }
    }

    /// An edit has ended: see what there is now.
    fn look(self: &Rc<Self>, context: &ITfContext, cookie: u32) -> Result<()> {
        // SAFETY: plain calls on live objects, inside the edit that `cookie` is for.
        let (all, start) = unsafe { (whole(context, cookie)?, context.GetStart(cookie)?) };
        let text = text_of(&all, cookie)?;
        if self.drops.get() {
            return Ok(());
        }
        let composing = composing(context, cookie, &all)?;
        let finished = composing.as_ref().map_or(text.len(), |units| units.start);
        let told = self.told.get().min(finished);
        self.told.set(finished);
        if told < finished {
            let text = String::from_utf16_lossy(&text[told..finished]);
            if let Some(view) = self.view.upgrade() {
                view.commit(&text);
            }
        }
        match composing {
            Some(units) => {
                let caret = match selected(context, cookie)? {
                    Some(range) => before(&start, &range, cookie)?,
                    None => units.end,
                };
                let text = text[units.clone()].to_vec();
                let caret = characters(&text, caret.saturating_sub(units.start));
                self.tell(text, caret);
                self.say_place();
            }
            None => self.tell(Vec::new(), 0),
        }
        if finished > 0 {
            self.clear(context, TF_ES_ASYNC);
        }
        Ok(())
    }

    /// Take out what is finished, or with `drops` all of it.
    fn clear(self: &Rc<Self>, context: &ITfContext, how: TF_CONTEXT_EDIT_CONTEXT_FLAGS) {
        if self.clears.replace(true) {
            return;
        }
        let me = Rc::downgrade(self);
        let inside = context.clone();
        let act = move |cookie| match me.upgrade() {
            Some(me) => me.clear_now(&inside, cookie),
            None => Ok(()),
        };
        let session: ITfEditSession =
            passed(IEdit::from(Session(OneThread::new(Box::new(act) as Act))));
        // SAFETY: plain calls on live objects, with nothing borrowed.
        let ask =
            || unsafe { context.RequestEditSession(self.client, &session, TF_ES_READWRITE | how) };
        #[cfg(test)]
        let ask = || match self.refuses.get() {
            true => Err(E_FAIL.into()),
            false => ask(),
        };
        if ask().and_then(|answer| answer.ok()).is_err() {
            // For what is finished the next edit asks again. What was dropped stays
            // so, and goes with the context.
            self.clears.set(false);
        }
    }

    fn clear_now(&self, context: &ITfContext, cookie: u32) -> Result<()> {
        self.clears.set(false);
        let (drops, told) = (self.drops.get(), self.told.get());
        // SAFETY: plain calls on live objects, inside an edit with leave to write.
        unsafe {
            let range = whole(context, cookie)?;
            if !drops {
                range.Collapse(cookie, TF_ANCHOR_START)?;
                let mut moved = 0;
                range.ShiftEnd(cookie, told as i32, &mut moved, std::ptr::null())?;
            }
            range.SetText(cookie, 0, &[])?;
        }
        self.drops.set(false);
        self.told.set(0);
        Ok(())
    }

    /// Input methods ask again where the text is, if it is at another place.
    fn say_place(&self) {
        let caret = self.composed.borrow().1;
        let place = self.view.upgrade().and_then(|v| v.place(caret..caret));
        if self.placed.replace(place) == place {
            return;
        }
        if let Some(context) = self.now() {
            // SAFETY: a plain call on a live object, with nothing borrowed.
            let _ = unsafe {
                let services = context.cast::<ITfContextOwnerServices>();
                services.and_then(|services| services.OnLayoutChange())
            };
        }
    }

    /// Where the units `from` to `to` of the document are.
    fn place(&self, from: i32, to: i32) -> Option<RECT> {
        let told = self.told.get();
        let [from, to] = {
            let composed = self.composed.borrow();
            [from, to].map(|unit| characters(&composed.0, (unit.max(0) as usize).max(told) - told))
        };
        self.view.upgrade()?.place(from..to.max(from))
    }
}

impl Drop for Inside {
    fn drop(&mut self) {
        self.let_go();
        self.close();
        // SAFETY: what `new` did, undone on the same thread.
        let _ = unsafe { self.manager.Deactivate() };
    }
}

/// How many characters the first `units` of `text` are.
fn characters(text: &[u16], units: usize) -> usize {
    let text = &text[..units.min(text.len())];
    char::decode_utf16(text.iter().copied()).count()
}

fn is_same<T: Interface>(one: Option<&T>, other: Option<&T>) -> bool {
    let object = |it: Option<&T>| it.and_then(|it| it.cast::<Unknown>().ok());
    object(one) == object(other)
}

/// # Safety
///
/// `cookie` is for the edit of `context` that runs.
unsafe fn whole(context: &ITfContext, cookie: u32) -> Result<ITfRange> {
    // SAFETY: the caller's.
    unsafe {
        let all = context.GetStart(cookie)?;
        all.ShiftEndToRange(cookie, &context.GetEnd(cookie)?, TF_ANCHOR_END)?;
        Ok(all)
    }
}

fn text_of(range: &ITfRange, cookie: u32) -> Result<Vec<u16>> {
    let mut text = Vec::new();
    // SAFETY: plain calls on live objects; the range that moves is ours.
    unsafe {
        let rest = range.Clone()?;
        loop {
            let (mut part, mut got) = ([0; 256], 0);
            rest.GetText(cookie, TF_TF_MOVESTART, &mut part, &mut got)?;
            text.extend_from_slice(&part[..part.len().min(got as usize)]);
            if (got as usize) < part.len() {
                return Ok(text);
            }
        }
    }
}

/// How many units there are from `start` to the end of `range`.
fn before(start: &ITfRange, range: &ITfRange, cookie: u32) -> Result<usize> {
    // SAFETY: plain calls on live objects; the range that changes is ours.
    unsafe {
        let all = start.Clone()?;
        all.ShiftEndToRange(cookie, range, TF_ANCHOR_END)?;
        Ok(text_of(&all, cookie)?.len())
    }
}

/// Which units of `all` are being composed.
fn composing(context: &ITfContext, cookie: u32, all: &ITfRange) -> Result<Option<Range<usize>>> {
    let mut found: Option<Range<usize>> = None;
    // SAFETY: plain calls on live objects; the out-values are ours.
    unsafe {
        let property = context.GetProperty(&GUID_PROP_COMPOSING)?;
        let mut ranges = None;
        property.EnumRanges(cookie, &mut ranges, all)?;
        let Some(ranges) = ranges else {
            return Ok(None);
        };
        loop {
            let (mut next, mut got) = ([None], 0);
            ranges.Next(&mut next, &mut got)?;
            let [Some(range)] = next else {
                return Ok(found);
            };
            let value = property.GetValue(cookie, &range)?;
            if i32::try_from(&value).is_ok_and(|value| value != 0) {
                let end = before(all, &range, cookie)?;
                let start = end - text_of(&range, cookie)?.len().min(end);
                found = Some(found.map_or(start..end, |f| f.start.min(start)..f.end.max(end)));
            }
        }
    }
}

fn selected(context: &ITfContext, cookie: u32) -> Result<Option<ITfRange>> {
    let (mut selection, mut got) = ([TF_SELECTION::default()], 0);
    // SAFETY: plain calls on live objects; the range that is given is ours to drop.
    unsafe {
        context.GetSelection(cookie, TF_DEFAULT_SELECTION, &mut selection, &mut got)?;
        Ok(ManuallyDrop::take(&mut selection[0].range))
    }
}

/// The same object for `windows` 0.62.
fn passed<T: Interface>(object: impl windows_core::Interface) -> T {
    // SAFETY: each caller names an interface that `object` is of; the reference moves.
    unsafe { T::from_raw(windows_core::Interface::into_raw(object)) }
}

type Raw = *mut c_void;
type Act = Box<dyn Fn(u32) -> Result<()>>;

// What we implement, for the release of `windows-core` that can do so here:
// `ITfContextOwnerCompositionSink`, `ITfContextOwner`, `ITfTextEditSink` and
// `ITfEditSession`.
interface_decl! {
    unsafe trait IComposes(IComposes_Vtbl, IComposes_Impl): IUnknown
        = 0x5f20aa40_b57a_4f34_96ab_3576f377cc79
    {
        unsafe fn OnStartComposition(
            &self,
            composition: *mut core::ffi::c_void,
            good: *mut i32
        ) -> windows_core::HRESULT;
        unsafe fn OnUpdateComposition(
            &self,
            composition: *mut core::ffi::c_void,
            range: *mut core::ffi::c_void
        ) -> windows_core::HRESULT;
        unsafe fn OnEndComposition(&self, composition: *mut core::ffi::c_void) -> windows_core::HRESULT;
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
    unsafe trait IEdited(IEdited_Vtbl, IEdited_Impl): IUnknown
        = 0x8127d409_ccd3_4683_967a_b43d5b482bf7
    {
        unsafe fn OnEndEdit(
            &self,
            context: *mut core::ffi::c_void,
            cookie: u32,
            record: *mut core::ffi::c_void
        ) -> windows_core::HRESULT;
    }
}

interface_decl! {
    unsafe trait IEdit(IEdit_Vtbl, IEdit_Impl): IUnknown
        = 0xaa80e803_2021_11d2_93e0_0060b067b86e
    {
        unsafe fn DoEditSession(&self, cookie: u32) -> windows_core::HRESULT;
    }
}

struct Session(OneThread<Act>);

implement_decl! {
    impl Session as Session_Impl: [IEdit]
}

impl IEdit_Impl for Session_Impl {
    unsafe fn DoEditSession(&self, cookie: u32) -> HRESULT {
        let mut done = Ok(());
        contain(|| done = self.0.get()(cookie));
        HRESULT(done.map_or_else(|why| why.code().0, |()| 0))
    }
}

/// What a context asks of its owner, and tells it.
struct Sink(OneThread<Weak<Inside>>);

implement_decl! {
    impl Sink as Sink_Impl: [IComposes, IOwner, IEdited]
}

impl Sink {
    /// Write what `ask` answers with to `to`.
    fn answer<T>(&self, to: *mut T, ask: impl FnOnce(&Inside) -> Option<T>) -> HRESULT {
        let mut answer = None;
        contain(|| answer = self.0.get().upgrade().and_then(|inside| ask(&inside)));
        match answer {
            Some(answer) if !to.is_null() => {
                // SAFETY: the caller's own place for a `T`.
                unsafe { to.write(answer) };
                HRESULT(0)
            }
            _ => HRESULT(TF_E_NOLAYOUT.0),
        }
    }

    fn count(&self, change: impl FnOnce(usize) -> usize) -> HRESULT {
        contain(|| {
            if let Some(inside) = self.0.get().upgrade() {
                inside.running.set(change(inside.running.get()));
            }
        });
        HRESULT(0)
    }
}

impl IComposes_Impl for Sink_Impl {
    unsafe fn OnStartComposition(&self, _: Raw, good: *mut i32) -> HRESULT {
        if !good.is_null() {
            // SAFETY: the caller's own place for it.
            unsafe { good.write(1) };
        }
        self.count(|running| running + 1)
    }

    unsafe fn OnUpdateComposition(&self, _: Raw, _: Raw) -> HRESULT {
        HRESULT(0)
    }

    unsafe fn OnEndComposition(&self, _: Raw) -> HRESULT {
        self.count(|running| running.saturating_sub(1))
    }
}

impl IOwner_Impl for Sink_Impl {
    unsafe fn GetACPFromPoint(&self, _: *const c_void, _: u32, _: *mut i32) -> HRESULT {
        HRESULT(E_NOTIMPL.0)
    }

    unsafe fn GetTextExt(&self, start: i32, end: i32, rect: Raw, clipped: *mut i32) -> HRESULT {
        if !clipped.is_null() {
            // SAFETY: the caller's own place for it.
            unsafe { clipped.write(BOOL(0).0) };
        }
        self.answer(rect.cast::<RECT>(), |inside| inside.place(start, end))
    }

    unsafe fn GetScreenExt(&self, rect: Raw) -> HRESULT {
        self.answer(rect.cast::<RECT>(), |inside| inside.view.upgrade()?.whole())
    }

    unsafe fn GetStatus(&self, status: Raw) -> HRESULT {
        self.answer(status.cast::<TS_STATUS>(), |_| {
            Some(TS_STATUS {
                dwDynamicFlags: 0,
                // There is nothing in it but what is being written.
                dwStaticFlags: TS_SS_TRANSITORY | TS_SS_NOHIDDENTEXT,
            })
        })
    }

    unsafe fn GetWnd(&self, hwnd: *mut Raw) -> HRESULT {
        self.answer(hwnd, |inside| Some(inside.view.upgrade()?.window()?.0))
    }

    unsafe fn GetAttribute(&self, _: *const c_void, value: Raw) -> HRESULT {
        // It says nothing of itself.
        self.answer(value.cast::<VARIANT>(), |_| Some(VARIANT::default()))
    }
}

impl IEdited_Impl for Sink_Impl {
    unsafe fn OnEndEdit(&self, context: Raw, cookie: u32, _: Raw) -> HRESULT {
        contain(|| {
            // SAFETY: the context that is told of, alive for this call.
            let context = unsafe { ITfContext::from_raw_borrowed(&context) };
            if let Some((inside, context)) = self.0.get().upgrade().zip(context) {
                // Refused, the next edit says it too.
                let _ = inside.look(context, cookie);
            }
        });
        HRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::TextServices::{
        ITfCompositionSink, ITfContextComposition, ITfInsertAtSelection, TF_ES_SYNC,
        TF_IAS_QUERYONLY,
    };

    use super::*;

    #[test]
    fn units_to_characters() {
        let text: Vec<u16> = "a\u{1f680}\u{65e5}".encode_utf16().collect();
        let counts = [0, 1, 2, 3, 4, 9].map(|units| characters(&text, units));
        assert_eq!(counts, [0, 1, 2, 2, 3, 3]);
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

    /// An input method's: no composition begins without one.
    struct Ended;

    implement_decl! {
        impl Ended as Ended_Impl: [IEnded]
    }

    impl IEnded_Impl for Ended_Impl {
        unsafe fn OnCompositionTerminated(&self, _: u32, _: Raw) -> HRESULT {
            HRESULT(0)
        }
    }

    /// What it was told.
    #[derive(Default)]
    struct View(RefCell<Vec<String>>);

    impl Writes for View {
        fn compose(&self, text: &str, _: usize) {
            self.0.borrow_mut().push(format!("composes {text}"));
        }
        fn commit(&self, text: &str) {
            self.0.borrow_mut().push(format!("gets {text}"));
        }
        fn place(&self, _: Range<usize>) -> Option<RECT> {
            None
        }
        fn whole(&self) -> Option<RECT> {
            None
        }
        fn window(&self) -> Option<HWND> {
            None
        }
    }

    /// Put `text` into the document, composed or finished, as an input method does.
    fn write(document: &Document, text: &str, composed: bool) {
        let inside = &document.0;
        let context = inside.now().expect("a context");
        let (of, text): (_, Vec<u16>) = (context.clone(), text.encode_utf16().collect());
        let act = move |cookie| {
            // SAFETY: plain calls on live objects, inside an edit with leave to write.
            unsafe {
                let insert: ITfInsertAtSelection = of.cast()?;
                let range = insert.InsertTextAtSelection(cookie, TF_IAS_QUERYONLY, &[])?;
                // After what is there.
                range.Collapse(cookie, TF_ANCHOR_END)?;
                if composed {
                    let sink: ITfCompositionSink = passed(IEnded::from(Ended));
                    let all = of.cast::<ITfContextComposition>()?;
                    all.StartComposition(cookie, &range, &sink)?;
                }
                range.SetText(cookie, 0, &text)
            }
        };
        let session: ITfEditSession =
            passed(IEdit::from(Session(OneThread::new(Box::new(act) as Act))));
        let how = TF_ES_SYNC | TF_ES_READWRITE;
        // SAFETY: the session runs before the call returns.
        let asked = unsafe { context.RequestEditSession(inside.client, &session, how) };
        asked.and_then(|answer| answer.ok()).expect("an edit");
    }

    /// Also if it cannot be taken out of the document when it is dropped.
    #[test]
    fn nobody_gets_what_was_dropped() {
        // SAFETY: this thread's own.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.unwrap();
        for refuses in [false, true] {
            let view = Rc::new(View::default());
            let writes: Rc<dyn Writes> = view.clone();
            let document = Document::new(Rc::downgrade(&writes)).expect("text services");
            document.take_focus().unwrap();
            write(&document, "gone", true);
            assert_eq!(view.0.take(), ["composes gone"], "refuses: {refuses}");
            document.0.refuses.set(refuses);
            document.cancel();
            document.0.refuses.set(false);
            assert_eq!(view.0.take(), ["composes "], "refuses: {refuses}");
            if refuses {
                // It is still there, and an edit is made before the turn ends.
                write(&document, "late", false);
                assert!(view.0.borrow().is_empty(), "{:?}", view.0);
            }
            document.take_focus().unwrap();
            write(&document, "kept", false);
            assert_eq!(view.0.take(), ["gets kept"], "refuses: {refuses}");
        }
    }
}
