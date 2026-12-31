//! The accessible object of a `Surface` that can be pressed or has a state:
//! a control we draw.
//!
//! **State.** Its own state (a themed control's disabled and checked state,
//! `AccessibilitySelected`) is added to the live state of its window (the
//! focus, whether it is shown) each time it is asked for. An annotated
//! state would replace both with what was true when it was set.
//!
//! **Pressing.**
//! A surface is a custom window class, so the system's accessible object
//! for it (`CreateStdAccessibleObject`) has no default action, and UI
//! Automation offers no Invoke pattern for it. For a clickable surface the
//! window answers `WM_GETOBJECT` with this wrapper instead: every property
//! comes from the standard object (and the annotations in `a11y.rs` still
//! apply on top), and the default action "Press" posts
//! [`invoke_message`] to the window, which reports one `Clicked`. UI
//! Automation's MSAA proxy turns a push button with a default action into
//! the Invoke pattern, so `IInvokeProvider::Invoke` reaches the same path.
//! The action is posted, not run, because Invoke must return before the
//! application handles it.
//!
//! A button needs a name: a clickable surface the app has not named is
//! called by the text inside it, as on macOS. The text is read when it is
//! asked for, so it is always what the surface shows; [`NameChanges`] tells
//! listening clients when a batch changed it.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::OnceLock;

use super::state::{Shared, WidgetData};
use super::text::get_window_text;
use super::util::key;

use aluminium_core::protocol::{Mutation, Prop, WidgetId, WidgetKind};

use windows::core::{implement, Interface, BSTR, GUID, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{
    IDispatch, IDispatch_Impl, ITypeInfo, DISPATCH_FLAGS, DISPPARAMS, EXCEPINFO,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CreateStdAccessibleObject, IAccessible, IAccessible_Impl, IsWinEventHookInstalled,
    LresultFromObject, NotifyWinEvent, UiaClientsAreListening,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindow, GetWindowLongW, PostMessageW, RegisterWindowMessageW, CHILDID_SELF,
    EVENT_OBJECT_NAMECHANGE, GWL_STYLE, GW_CHILD, GW_HWNDNEXT, OBJID_CLIENT, WM_NULL, WS_VISIBLE,
};

/// The private message a pressed surface posts to itself.
pub(super) fn invoke_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| {
        // SAFETY: a static NUL-terminated name.
        let id = unsafe { RegisterWindowMessageW(windows::core::w!("Aluminium.SurfaceInvoke")) };
        if id == 0 {
            WM_NULL
        } else {
            id
        }
    })
}

/// Whether surface `hwnd` answers with an object of its own: it can be
/// pressed, or its props give it a state.
pub(super) fn serves(shared: &Shared, hwnd: HWND) -> bool {
    let st = shared.state.borrow();
    st.content
        .widget_ids
        .get(&key(hwnd))
        .and_then(|id| st.content.widgets.get(&id.0))
        .is_some_and(|w| w.clickable || own_state(w) != 0)
}

fn own_state(w: &WidgetData) -> u32 {
    super::a11y::own_state(w.kind, &w.a11y, w.a11y.role, w.reachable_disabled())
}

/// Answer `WM_GETOBJECT` for a surface with an object of its own
/// ([`serves`]): its client object, with its state, and a default action if
/// it can be pressed. `None` for other object ids (and on failure), which
/// the window procedure passes on.
pub(super) fn get_object(
    shared: &Rc<Shared>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if lparam.0 as i32 != OBJID_CLIENT.0 {
        return None;
    }
    let mut raw = std::ptr::null_mut();
    // SAFETY: hwnd is live; raw receives an IAccessible reference that is
    // taken over below.
    let inner: IAccessible = unsafe {
        CreateStdAccessibleObject(hwnd, OBJID_CLIENT.0, &IAccessible::IID, &mut raw).ok()?;
        IAccessible::from_raw(raw)
    };
    let outer: IAccessible = DrawnControl {
        hwnd: hwnd.0 as isize,
        inner,
        session: super::ui_thread::session_ref(shared),
    }
    .into();
    // SAFETY: the documented way to hand a server object to oleacc.
    Some(unsafe { LresultFromObject(&IAccessible::IID, wparam, &outer) })
}

const PRESS: &str = "Press";

fn is_self(child: &VARIANT) -> bool {
    i32::try_from(child).is_ok_and(|c| c == CHILDID_SELF as i32)
}

#[implement(IAccessible, Agile = false)]
struct DrawnControl {
    hwnd: isize,
    inner: IAccessible,
    /// Read on the UI thread (`ui_thread.rs`), whichever thread COM calls
    /// on.
    session: super::ui_thread::SessionRef,
}

impl DrawnControl {
    /// The state the surface's own props give, and whether it takes the
    /// focus while it is unavailable, read live.
    fn own_state(&self) -> (u32, bool) {
        let hwnd = self.hwnd;
        super::ui_thread::on_ui(self.session, HWND(hwnd as *mut _), move |shared| {
            let Ok(st) = shared.state.try_borrow() else {
                return (0, false);
            };
            st.content
                .widget_ids
                .get(&key(HWND(hwnd as *mut _)))
                .and_then(|id| st.content.widgets.get(&id.0))
                .map_or((0, false), |w| (own_state(w), w.reachable_disabled()))
        })
        .unwrap_or_default()
    }

    /// Whether the surface can be pressed.
    fn clickable(&self) -> bool {
        let hwnd = self.hwnd;
        super::ui_thread::on_ui(self.session, HWND(hwnd as *mut _), move |shared| {
            let st = shared.state.try_borrow().ok()?;
            let id = st.content.widget_ids.get(&key(HWND(hwnd as *mut _)))?;
            st.content.widgets.get(&id.0).map(|w| w.clickable)
        })
        .flatten()
        .unwrap_or(false)
    }

    /// The text inside the surface, if that is what it is called by
    /// (`a11y::content_names`). Empty with no text inside: the standard
    /// object would then answer with a label beside the surface.
    fn content_name(&self) -> Option<String> {
        let hwnd = self.hwnd;
        super::ui_thread::on_ui(self.session, HWND(hwnd as *mut _), move |shared| {
            let hwnd = HWND(hwnd as *mut _);
            let unnamed = {
                let st = shared.state.try_borrow().ok()?;
                let id = st.content.widget_ids.get(&key(hwnd))?;
                let w = st.content.widgets.get(&id.0)?;
                super::a11y::content_names(w.kind, &w.a11y, w.clickable)
            };
            unnamed.then(|| text_inside(shared, hwnd))
        })
        .flatten()
    }
}

/// What a surface is called by if the app has not named it.
fn text_inside(shared: &Shared, surface: HWND) -> String {
    let mut texts = Vec::new();
    collect_texts(shared, surface, &mut texts);
    texts.join(" ")
}

/// The text of the labels under `parent`, in sibling order, without what
/// is hidden from the user or from assistive technology.
fn collect_texts(shared: &Shared, parent: HWND, texts: &mut Vec<String>) {
    // SAFETY: plain window-manager queries (here and below).
    let mut next = unsafe { GetWindow(parent, GW_CHILD) }.ok();
    while let Some(child) = next {
        let label = {
            let Ok(st) = shared.state.try_borrow() else {
                return;
            };
            let widget = st
                .content
                .widget_ids
                .get(&key(child))
                .and_then(|id| st.content.widgets.get(&id.0));
            // A window that is no widget is part of a control.
            widget
                .filter(|w| !w.a11y.hidden)
                .map(|w| w.kind == WidgetKind::Label)
        };
        // SAFETY: as above.
        let shown = unsafe { GetWindowLongW(child, GWL_STYLE) } as u32 & WS_VISIBLE.0 != 0;
        // The text is read with no borrow held: it sends the label a message.
        match label.filter(|_| shown) {
            Some(true) => {
                texts.extend(Some(get_window_text(child)).filter(|text| !text.is_empty()));
            }
            Some(false) => collect_texts(shared, child, texts),
            None => {}
        }
        // SAFETY: as above.
        next = unsafe { GetWindow(child, GW_HWNDNEXT) }.ok();
    }
}

/// The surfaces a batch may rename by changing the text inside them, each
/// with its name before. Worked out only while a client listens for names,
/// and only for the surfaces around a widget the batch touches.
#[derive(Default)]
pub(super) struct NameChanges {
    /// Asked once, by the first mutation that could change a name.
    listening: Option<bool>,
    /// Created by this batch: nobody knows a name of theirs.
    created: HashSet<WidgetId>,
    before: HashMap<WidgetId, String>,
}

impl NameChanges {
    /// `mutation` is about to be applied.
    pub(super) fn before(&mut self, shared: &Shared, mutation: &Mutation) {
        // The widget whose text goes, comes or changes, or where it goes.
        let mut at = match mutation {
            Mutation::SetProp {
                id,
                prop: Prop::Text(_) | Prop::Hidden(_) | Prop::AccessibilityHidden(_),
            }
            | Mutation::Destroy { id }
            | Mutation::Reorder { id, .. } => {
                let st = shared.state.borrow();
                st.content
                    .widgets
                    .get(&id.0)
                    .and_then(|w| w.parent.container())
            }
            Mutation::Create { parent, .. } => parent.container(),
            _ => return,
        };
        if !*self.listening.get_or_insert_with(listening) {
            return;
        }
        if let Mutation::Create { id, .. } = mutation {
            self.created.insert(*id);
        }
        while let Some(id) = at {
            let named = {
                let st = shared.state.borrow();
                let Some(w) = st.content.widgets.get(&id.0) else {
                    return;
                };
                at = w.parent.container();
                super::a11y::content_names(w.kind, &w.a11y, w.clickable).then_some(w.hwnd)
            };
            if let Some(hwnd) = named.filter(|_| !self.created.contains(&id)) {
                self.before
                    .entry(id)
                    .or_insert_with(|| text_inside(shared, hwnd));
            }
        }
    }

    /// The batch is applied: tell of the names that are not what they were.
    /// UI Automation hears this event of the window as a change of its
    /// `Name`.
    pub(super) fn raise(self, shared: &Shared) {
        for (id, before) in self.before {
            let hwnd = {
                let st = shared.state.borrow();
                (st.content.widgets.get(&id.0))
                    .filter(|w| super::a11y::content_names(w.kind, &w.a11y, w.clickable))
                    .map(|w| w.hwnd)
            };
            if let Some(hwnd) = hwnd.filter(|hwnd| text_inside(shared, *hwnd) != before) {
                // SAFETY: a live window of this thread.
                unsafe {
                    NotifyWinEvent(
                        EVENT_OBJECT_NAMECHANGE,
                        hwnd,
                        OBJID_CLIENT.0,
                        CHILDID_SELF as i32,
                    );
                }
            }
        }
    }
}

/// Whether some client may want to hear of a changed name.
fn listening() -> bool {
    // SAFETY: plain queries.
    unsafe {
        IsWinEventHookInstalled(EVENT_OBJECT_NAMECHANGE).as_bool()
            || UiaClientsAreListening().as_bool()
    }
}

// Every method but the name, the state and the default action delegates to the standard object.
#[allow(non_snake_case)]
impl IDispatch_Impl for DrawnControl_Impl {
    fn GetTypeInfoCount(&self) -> windows::core::Result<u32> {
        // SAFETY: delegation to a live COM object.
        unsafe { self.inner.GetTypeInfoCount() }
    }
    fn GetTypeInfo(&self, itinfo: u32, lcid: u32) -> windows::core::Result<ITypeInfo> {
        // SAFETY: as above.
        unsafe { self.inner.GetTypeInfo(itinfo, lcid) }
    }
    fn GetIDsOfNames(
        &self,
        riid: *const GUID,
        rgsznames: *const PCWSTR,
        cnames: u32,
        lcid: u32,
        rgdispid: *mut i32,
    ) -> windows::core::Result<()> {
        // SAFETY: as above; the pointers come from the caller unchanged.
        unsafe {
            self.inner
                .GetIDsOfNames(riid, rgsznames, cnames, lcid, rgdispid)
        }
    }
    fn Invoke(
        &self,
        dispidmember: i32,
        riid: *const GUID,
        lcid: u32,
        wflags: DISPATCH_FLAGS,
        pdispparams: *const DISPPARAMS,
        pvarresult: *mut VARIANT,
        pexcepinfo: *mut EXCEPINFO,
        puargerr: *mut u32,
    ) -> windows::core::Result<()> {
        // SAFETY: as above.
        unsafe {
            self.inner.Invoke(
                dispidmember,
                riid,
                lcid,
                wflags,
                pdispparams,
                (!pvarresult.is_null()).then_some(pvarresult),
                (!pexcepinfo.is_null()).then_some(pexcepinfo),
                (!puargerr.is_null()).then_some(puargerr),
            )
        }
    }
}

#[allow(non_snake_case)]
impl IAccessible_Impl for DrawnControl_Impl {
    fn accParent(&self) -> windows::core::Result<IDispatch> {
        // SAFETY: delegation to a live COM object (here and below).
        unsafe { self.inner.accParent() }
    }
    fn accChildCount(&self) -> windows::core::Result<i32> {
        unsafe { self.inner.accChildCount() }
    }
    fn get_accChild(&self, varchild: &VARIANT) -> windows::core::Result<IDispatch> {
        unsafe { self.inner.get_accChild(varchild) }
    }
    fn get_accName(&self, varchild: &VARIANT) -> windows::core::Result<BSTR> {
        if is_self(varchild) {
            if let Some(name) = self.content_name() {
                return Ok(BSTR::from(name));
            }
        }
        unsafe { self.inner.get_accName(varchild) }
    }
    fn get_accValue(&self, varchild: &VARIANT) -> windows::core::Result<BSTR> {
        unsafe { self.inner.get_accValue(varchild) }
    }
    fn get_accDescription(&self, varchild: &VARIANT) -> windows::core::Result<BSTR> {
        unsafe { self.inner.get_accDescription(varchild) }
    }
    fn get_accRole(&self, varchild: &VARIANT) -> windows::core::Result<VARIANT> {
        unsafe { self.inner.get_accRole(varchild) }
    }
    fn get_accState(&self, varchild: &VARIANT) -> windows::core::Result<VARIANT> {
        let inner = unsafe { self.inner.get_accState(varchild) }?;
        if !is_self(varchild) {
            return Ok(inner);
        }
        // The standard object's bits (focused, focusable, invisible...)
        // plus the surface's own state.
        const UNAVAILABLE: i32 = 0x1;
        const FOCUSABLE: i32 = 0x10_0000;
        let (own, reachable) = self.own_state();
        let own = own as i32;
        let mut state = i32::try_from(&inner).unwrap_or(0) | own;
        // The arrows still go through a calendar's unavailable days.
        if own & UNAVAILABLE != 0 && !reachable {
            state &= !FOCUSABLE;
        }
        Ok(VARIANT::from(state))
    }
    fn get_accHelp(&self, varchild: &VARIANT) -> windows::core::Result<BSTR> {
        unsafe { self.inner.get_accHelp(varchild) }
    }
    fn get_accHelpTopic(
        &self,
        pszhelpfile: *mut BSTR,
        varchild: &VARIANT,
    ) -> windows::core::Result<i32> {
        unsafe { self.inner.get_accHelpTopic(pszhelpfile, varchild) }
    }
    fn get_accKeyboardShortcut(&self, varchild: &VARIANT) -> windows::core::Result<BSTR> {
        unsafe { self.inner.get_accKeyboardShortcut(varchild) }
    }
    fn accFocus(&self) -> windows::core::Result<VARIANT> {
        unsafe { self.inner.accFocus() }
    }
    fn accSelection(&self) -> windows::core::Result<VARIANT> {
        unsafe { self.inner.accSelection() }
    }
    fn get_accDefaultAction(&self, varchild: &VARIANT) -> windows::core::Result<BSTR> {
        if is_self(varchild) && self.clickable() {
            return Ok(BSTR::from(PRESS));
        }
        unsafe { self.inner.get_accDefaultAction(varchild) }
    }
    fn accSelect(&self, flagsselect: i32, varchild: &VARIANT) -> windows::core::Result<()> {
        unsafe { self.inner.accSelect(flagsselect, varchild) }
    }
    fn accLocation(
        &self,
        pxleft: *mut i32,
        pytop: *mut i32,
        pcxwidth: *mut i32,
        pcyheight: *mut i32,
        varchild: &VARIANT,
    ) -> windows::core::Result<()> {
        unsafe {
            self.inner
                .accLocation(pxleft, pytop, pcxwidth, pcyheight, varchild)
        }
    }
    fn accNavigate(&self, navdir: i32, varstart: &VARIANT) -> windows::core::Result<VARIANT> {
        unsafe { self.inner.accNavigate(navdir, varstart) }
    }
    fn accHitTest(&self, xleft: i32, ytop: i32) -> windows::core::Result<VARIANT> {
        unsafe { self.inner.accHitTest(xleft, ytop) }
    }
    fn accDoDefaultAction(&self, varchild: &VARIANT) -> windows::core::Result<()> {
        if !is_self(varchild) || !self.clickable() {
            // SAFETY: as above.
            return unsafe { self.inner.accDoDefaultAction(varchild) };
        }
        // SAFETY: posting to the surface's window (a stale handle fails).
        unsafe {
            PostMessageW(
                Some(HWND(self.hwnd as *mut _)),
                invoke_message(),
                WPARAM(0),
                LPARAM(0),
            )
        }
    }
    fn put_accName(&self, varchild: &VARIANT, szname: &BSTR) -> windows::core::Result<()> {
        unsafe { self.inner.put_accName(varchild, szname) }
    }
    fn put_accValue(&self, varchild: &VARIANT, szvalue: &BSTR) -> windows::core::Result<()> {
        unsafe { self.inner.put_accValue(varchild, szvalue) }
    }
}
