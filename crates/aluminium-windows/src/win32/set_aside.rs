//! What is behind a modal surface (`Prop::Modal`): it has not the keyboard,
//! and the user changes nothing in it, by whatever way that comes.
//!
//! **The focus.** The dispatch in `keyboard.rs` gives a control behind a
//! dialog no key. But the window with Windows' focus gets text without one:
//! from an input method, the emoji panel, text sent as `VK_PACKET`; and a
//! page's keys never come through our loop. So such a control does not keep
//! the focus: it is set aside ([`keep_in_reach`]), the top-level window has
//! the focus, and the control has it again, with its selection, when nothing
//! is over it any more and nothing else took it.
//!
//! What had the focus as the dialog opened stays the one set aside: UI
//! Automation, which focuses any window, does not change that, nor what in the
//! dialog has the focus. The app's own request does ([`ask`]). The core is told nothing of it: for the core the
//! control keeps the focus ([`focused`]), and where the dialog had it the core
//! gives it back itself.
//!
//! **Changes.** What assistive technology or another program asks for comes
//! as a message, without the focus. Where one would change something, it asks
//! [`may_change`].
//!
//! **As the dialog comes** ([`dialog_came`], at the end of each batch): what
//! is being composed is cancelled before anything else gets the focus, and
//! what holds the pointer lets go of it. One input can also come to two events,
//! and the app's answer to the first be a dialog: the second is not told
//! ([`too_late`]), and if it is the release of a press the app has heard of,
//! the press is told to be taken away ([`taken_away`]). That holds when the
//! dialog is gone again by then: what the
//! user did before it is not done after it. So an input that goes on after the
//! app was told of it asks whether one came since it [`Began`] (`modals.rs`).

use std::collections::HashSet;
use std::rc::Rc;

use aluminium_core::protocol::{Event, PointerEvent, PointerPhase, WidgetId, WidgetKind, WindowId};

use super::modals::Began;
use super::state::ContentState;
use super::util::key;
use super::widget_focus::{can_take_focus, focus_owner, focus_window};
use super::widget_keys::{behind_modal, topmost_modal};
use super::Win32Content;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetFocus, IsWindowEnabled, ReleaseCapture, SetFocus,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EndMenu, GetAncestor, GetGUIThreadInfo, IsChild, IsWindowVisible, SendMessageW, GA_ROOT,
    GUITHREADINFO, GUI_INMENUMODE, WM_CANCELMODE,
};

/// What had the focus of a window when a modal surface came over it.
#[derive(Clone, Copy)]
pub(super) struct SetAside {
    window: WindowId,
    /// The topmost modal surface.
    modal: WidgetId,
    /// `None`: nothing behind it had the focus, or it is the core's to give
    /// back, since something in the dialog has had it.
    control: Option<Control>,
    /// What in the dialog had the focus last. A focus from outside on what is
    /// behind it goes back there.
    within: Option<HWND>,
}

#[derive(Clone, Copy)]
struct Control {
    hwnd: HWND,
    /// The widget it is, or is in; `None` for a control of the command bar.
    widget: Option<WidgetId>,
}

/// A batch is applied: count the modal surfaces it showed.
fn note_came(shared: &Win32Content, st: &ContentState) {
    let mut shown = shared.modals_shown.borrow_mut();
    if st.modals.is_empty() && shown.is_empty() {
        return;
    }
    let mut now = HashSet::new();
    for id in &st.modals {
        let Some(w) = st.widgets.get(id) else {
            continue;
        };
        // SAFETY: a plain query.
        if !unsafe { IsWindowVisible(w.hwnd) }.as_bool() {
            continue;
        }
        if !shown.contains(id) {
            shared.shell.modal_came(w.window, w.modal_toolbar);
        }
        now.insert(*id);
    }
    if shown.iter().any(|id| !now.contains(id)) {
        shared.modal_went.set(true);
    }
    *shown = now;
}

impl Began {
    /// Whether the input still goes on on `hwnd`: that is [`in_reach`], and
    /// no modal surface came to its window since, gone again or not.
    pub(super) fn goes_on(self, shared: &Win32Content, hwnd: HWND) -> bool {
        // SAFETY: a plain query.
        let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
        let state = shared.try_state();
        state.is_ok_and(|st| {
            let window = st.shell.window_at(root);
            !is_covered(shared, &st, hwnd) && !window.is_some_and(|w| self.is_over(shared, w))
        })
    }

    /// Whether what the user did to widget `id` is from before a modal surface
    /// that came over it.
    pub(super) fn is_late(self, shared: &Win32Content, st: &ContentState, id: WidgetId) -> bool {
        let window = st.widgets.get(&id.0).map(|w| w.window);
        behind_modal(st, id) || window.is_some_and(|w| self.is_over(shared, w))
    }
}

/// Whether `hwnd`, in one of the session's windows, is behind a modal
/// surface: it is (in) a widget there, or in the command bar.
fn is_covered(shared: &Win32Content, st: &ContentState, hwnd: HWND) -> bool {
    if st.modals.is_empty() {
        return false;
    }
    // A scroll bar's thumb is beside what it scrolls, not in it.
    let owner = super::overlay_scroll::scrolled_by(st, hwnd).or_else(|| focus_owner(st, hwnd));
    if let Some(id) = owner {
        return behind_modal(st, id);
    }
    shared
        .shell
        .strip_window(hwnd)
        .is_some_and(|window| topmost_modal(st, window).is_some() && shared.shell.blocked(window))
}

/// Whether the keyboard may go to `hwnd`: no modal surface is over it. What
/// cannot be checked, with the state borrowed, may not.
pub(super) fn in_reach(shared: &Win32Content, hwnd: HWND) -> bool {
    let state = shared.try_state();
    state.is_ok_and(|st| !is_covered(shared, &st, hwnd))
}

/// Whether the user may change control `hwnd` now, directly or through
/// assistive technology: it is enabled, as is its window
/// ([`usable`](super::window::usable)), it shows as far as its window does, and
/// it is [`in_reach`]. Asked where the change is made; the app's own do not ask.
pub(super) fn may_change(shared: &Win32Content, hwnd: HWND) -> bool {
    // SAFETY: a plain query.
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    super::window::usable(hwnd) && super::window::is_shown_in(root, hwnd) && in_reach(shared, hwnd)
}

/// A batch is applied, and what it asks the focus for has not got it yet. What
/// a dialog is over now ends what it was doing, as something in the dialog may
/// be about to take the focus, with which a field would commit what is being
/// composed. And what is set aside and can have the focus no more has lost it,
/// in the windows that are not active too.
pub(super) fn dialog_came(shared: &Rc<Win32Content>) {
    note_came(shared, &shared.state.borrow());
    forget_unusable(shared);
    if shared.state.borrow().modals.is_empty() {
        return;
    }
    // SAFETY: plain queries.
    let (focus, held) = unsafe { (GetFocus(), GetCapture()) };
    if !focus.0.is_null() && !in_reach(shared, focus) {
        leave(shared, focus);
    }
    if !held.0.is_null() && !in_reach(shared, held) {
        // As the system takes the pointer away: a control ends its drag, a
        // surface or a grid reports `Cancel`.
        // SAFETY: a message to a live window of this thread; the capture is
        // this thread's.
        unsafe {
            SendMessageW(held, WM_CANCELMODE, Some(WPARAM(0)), Some(LPARAM(0)));
            if GetCapture() == held {
                let _ = ReleaseCapture();
            }
        }
    }
}

/// What is set aside and was disabled, hidden or removed has lost the focus
/// for good: enabled again it does not have it back.
fn forget_unusable(shared: &Win32Content) {
    let st = shared.state.borrow();
    for aside in shared.set_aside.borrow_mut().iter_mut() {
        let root = st.shell.root(aside.window);
        aside.control = aside.control.filter(|control| {
            root.is_some_and(|root| still_usable(shared, &st, root, *control).is_some())
        });
    }
}

/// `event`, whose turn it is, as `Cancel`, if it is the release of a press that
/// the app has heard of and a modal surface came since it was queued: every
/// `Down` ends once, and with an `Up` the app would do what was let go for. The
/// capture is gone by then, so nothing else ends it.
pub(super) fn taken_away(shared: &Win32Content, began: Began, event: &Event) -> Option<Event> {
    let Event::Pointer(up) = event else {
        return None;
    };
    let st = shared.state.borrow();
    let heard = shared.unheard_press.get() != Some(up.id);
    if up.phase != PointerPhase::Up || !heard || !began.is_late(shared, &st, up.id) {
        return None;
    }
    // Where it was before the release, as any other `Cancel`.
    let (x, y) = st.widgets.get(&up.id.0)?.last_pointer;
    let cancel = PointerEvent::new(up.id, PointerPhase::Cancel, x, y);
    Some(Event::Pointer(cancel.button(up.button)))
}

/// Whether `event`, whose turn it is, says what the user did to something that
/// a modal surface came over since it was queued (`began`): the app's answer to
/// an event before it opened one. Only what changed nothing here, so that the
/// app and the control do not come to differ; a change is asked for before it is
/// made.
pub(super) fn too_late(shared: &Win32Content, began: Began, event: &Event) -> bool {
    let st = shared.state.borrow();
    let late = |id: WidgetId| began.is_late(shared, &st, id);
    if let Event::Pointer(press) = event {
        match press.phase {
            PointerPhase::Down => {
                let unheard = late(press.id).then_some(press.id);
                shared.unheard_press.set(unheard);
            }
            PointerPhase::Cancel if shared.unheard_press.get() == Some(press.id) => {
                shared.unheard_press.set(None);
                return true;
            }
            _ => {}
        }
    }
    match event {
        Event::Clicked { id }
        | Event::Submitted { id }
        | Event::KeyDown { id, .. }
        | Event::RowsActivated { id, .. }
        | Event::ColumnResized { id, .. }
        | Event::SortRequested { id, .. }
        | Event::AccessibilityAdjusted { id, .. }
        | Event::AccessibilityAction { id, .. }
        | Event::RowPressed { id, .. }
        | Event::CellText { id, .. }
        | Event::CellSelectRequested { id, .. } => late(*id),
        Event::Pointer(event) if event.phase != PointerPhase::Cancel => late(event.id),
        _ => false,
    }
}

/// What [`keep_in_reach`] does with the focus.
enum Step {
    /// The control with the focus is behind a modal surface.
    Leave,
    GiveBack(HWND),
    Nothing,
}

/// Set aside the control with the focus when it is behind a modal surface, or
/// give the focus back to the one that was, when it no longer is. The other
/// windows have their turn when they have the focus.
pub(super) fn keep_in_reach(shared: &Rc<Win32Content>) {
    // SAFETY: a plain query.
    let focus = unsafe { GetFocus() };
    // Only a batch, or the focus moving, changes the answer.
    if focus.0.is_null() || shared.focus_seen.get() == Some(key(focus)) {
        return;
    }
    // SAFETY: a plain query.
    let root = unsafe { GetAncestor(focus, GA_ROOT) };
    let covered = {
        let Ok(st) = shared.try_state() else {
            return;
        };
        let mut aside = shared.set_aside.borrow_mut();
        aside.retain(|aside| st.shell.root(aside.window).is_some());
        if st.modals.is_empty() && aside.is_empty() {
            return;
        }
        !st.modals.is_empty()
    };
    if covered {
        // Before the focus: a menu that has a page's gives it back.
        shared.shell.hidden();
    }
    if shared.shell.has_lent() {
        return;
    }
    let step = {
        let Ok(st) = shared.try_state() else {
            return;
        };
        let Some(window) = st.shell.window_at(root) else {
            return;
        };
        let mut aside = shared.set_aside.borrow_mut();
        let was = aside.iter().position(|aside| aside.window == window);
        let was = was.map(|at| aside.remove(at));
        let modal = topmost_modal(&st, window);
        let nothing = |modal| SetAside {
            window,
            modal,
            control: None,
            within: None,
        };
        let (now, step) = if focus == root {
            let control = was.and_then(|was| was.control);
            let control = control.and_then(|control| still_usable(shared, &st, root, control));
            match (control, modal) {
                (Some(control), Some(modal)) if is_covered(shared, &st, control.hwnd) => {
                    let control = Some(control);
                    let kept = SetAside {
                        control,
                        ..nothing(modal)
                    };
                    (Some(kept), Step::Nothing)
                }
                (Some(control), modal) => (modal.map(nothing), Step::GiveBack(control.hwnd)),
                (None, modal) => (modal.map(nothing), Step::Nothing),
            }
        } else if let Some(modal) = modal.filter(|_| is_covered(shared, &st, focus)) {
            // The first stays, or what a dialog had that another covers.
            let first = was.filter(|was| was.control.is_some() || was.modal == modal);
            let control = match first {
                Some(first) => first.control,
                None => Some(control_at(&st, focus)),
            };
            // SAFETY: plain queries, on a window that may be gone.
            let usable = |hwnd: &HWND| unsafe {
                IsChild(root, *hwnd).as_bool()
                    && super::window::usable(*hwnd)
                    && super::window::is_shown_in(root, *hwnd)
                    && !is_covered(shared, &st, *hwnd)
            };
            let within = first.and_then(|first| first.within).filter(usable);
            let kept = SetAside {
                control,
                within,
                ..nothing(modal)
            };
            (Some(kept), within.map_or(Step::Leave, Step::GiveBack))
        } else {
            let has = |modal| SetAside {
                within: Some(focus),
                ..nothing(modal)
            };
            (modal.map(has), Step::Nothing)
        };
        aside.extend(now);
        step
    };
    let to = match step {
        Step::Leave => {
            leave(shared, focus);
            root
        }
        Step::GiveBack(control) => control,
        Step::Nothing => {
            shared.focus_seen.set(Some(key(focus)));
            return;
        }
    };
    // SAFETY: a live window of this thread. An `EDIT` keeps its selection; a
    // page's host hands the focus on to the page.
    unsafe {
        let _ = SetFocus(Some(to));
    }
}

/// The control `focus` is, or is in.
fn control_at(st: &ContentState, focus: HWND) -> Control {
    let widget = focus_owner(st, focus);
    let page = widget
        .and_then(|id| st.widgets.get(&id.0))
        .filter(|w| w.kind == WidgetKind::WebView);
    Control {
        // The page's own window is the browser's.
        hwnd: page.map_or(focus, |w| w.hwnd),
        widget,
    }
}

/// `control` of window `root` as it can have the focus now, unless it was
/// disabled or hidden meanwhile, or is gone: then it has lost the focus.
fn still_usable(
    shared: &Win32Content,
    st: &ContentState,
    root: HWND,
    control: Control,
) -> Option<Control> {
    let Control { hwnd, widget } = control;
    // SAFETY: plain queries, on a window that may be gone.
    let live = |hwnd| unsafe { IsChild(root, hwnd).as_bool() && IsWindowEnabled(hwnd).as_bool() };
    match widget {
        Some(id) => {
            let w = st.widgets.get(&id.0).filter(|_| can_take_focus(st, id))?;
            let same = live(hwnd) && focus_owner(st, hwnd) == Some(id);
            // A radio group's is the row chosen by now: Windows chooses the
            // one that gets the focus.
            let hwnd = match same && w.radio.is_none() {
                true => hwnd,
                false => focus_window(w),
            };
            Some(Control { hwnd, widget })
        }
        None => {
            let shown = live(hwnd) && super::window::is_shown_in(root, hwnd);
            (shown && shared.shell.strip_window(hwnd).is_some()).then_some(control)
        }
    }
}

/// `focus` is about to lose the focus to a dialog: what it is composing is
/// cancelled, and its own menu closes, whose Paste goes to it directly.
fn leave(shared: &Win32Content, focus: HWND) {
    let mut thread = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `thread` is valid for writes; `EndMenu` ends this thread's own
    // menu loop.
    unsafe {
        let known = GetGUIThreadInfo(GetCurrentThreadId(), &mut thread).is_ok();
        if known && thread.flags.contains(GUI_INMENUMODE) && thread.hwndMenuOwner == focus {
            let _ = EndMenu();
        }
    }
    // Before the focus goes, when the field would take the text. A field that
    // composes nothing is not touched: the user can undo in it after.
    if super::offer::composing(shared) || shared.shell.strip_composing() {
        super::input_method::cancel(focus);
    }
}

/// The app asks for the focus for widget `id`, whose window is `hwnd`: whether
/// that is behind a modal surface, and so has it once nothing is over it.
/// What is set aside already stays as it is. Where something in the dialog has
/// the focus the core keeps the request, and gives it after.
pub(super) fn ask(shared: &Win32Content, id: WidgetId, hwnd: HWND) -> bool {
    let st = shared.state.borrow();
    if !is_covered(shared, &st, hwnd) {
        return false;
    }
    let Some(window) = st.widgets.get(&id.0).map(|w| w.window) else {
        return true;
    };
    let Some(modal) = topmost_modal(&st, window) else {
        return true;
    };
    let mut aside = shared.set_aside.borrow_mut();
    let same = |aside: &SetAside| {
        aside.window == window && aside.control.is_some_and(|c| c.widget == Some(id))
    };
    if !aside.iter().any(same) {
        aside.retain(|aside| aside.window != window);
        // SAFETY: a plain query.
        let has = control_at(&st, unsafe { GetFocus() });
        // It has the focus now: as it has it.
        let control = match has.widget == Some(id) {
            true => has,
            false => Control {
                hwnd,
                widget: Some(id),
            },
        };
        aside.push(SetAside {
            window,
            modal,
            control: Some(control),
            within: None,
        });
    }
    shared.focus_seen.set(None);
    true
}

/// The widget of the window `root` that is set aside, which has the focus for
/// the core still.
pub(super) fn focused(shared: &Win32Content, st: &ContentState, root: HWND) -> Option<WidgetId> {
    let window = st.shell.window_at(root)?;
    let all = shared.set_aside.borrow();
    let aside = all.iter().find(|aside| aside.window == window)?;
    aside.control?.widget
}

/// Whether a control of `window` is set aside: activated, the window has the
/// focus itself.
pub(super) fn holds(shared: &Win32Content, window: WindowId) -> bool {
    let all = shared.set_aside.borrow();
    all.iter()
        .any(|aside| aside.window == window && aside.control.is_some())
}
