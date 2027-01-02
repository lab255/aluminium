//! The widgets' side of a key: which button or role answers it, what is in
//! reach of the topmost modal surface, which button has the default look, and
//! the walk of Tab. In which order a key is offered is `keyboard.rs`.

use std::rc::Rc;

use std::collections::{HashMap, HashSet};

use aluminium_core::protocol::{
    ButtonRole, Key, ModalToolbar, Modifiers, NativeParent, WidgetId, WidgetKind, WindowId,
};
use aluminium_core::theme::ReturnKey;

use super::line::{InUse, KeyStep, Modal};
use super::order::document_children;
use super::state::ContentState;
use super::window::modifiers_now;
use super::Win32Content;
use crate::logic::{equivalent_button, role_button, KeyButton};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled, SetFocus, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindow, GetWindowLongW, IsChild, IsWindowVisible, SendMessageW, BM_SETSTYLE,
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, DLGC_HASSETSEL, DLGC_WANTALLKEYS, DLGC_WANTTAB, GWL_EXSTYLE,
    GWL_STYLE, GW_CHILD, GW_HWNDNEXT, MSG, WM_GETDLGCODE, WM_KEYDOWN, WS_EX_CONTROLPARENT,
    WS_TABSTOP,
};

/// The topmost modal surface shown in the window whose HWND is `root`.
pub(super) fn root_modal(shared: &Win32Content, root: HWND) -> Option<WidgetId> {
    let st = shared.try_state().ok()?;
    let window = st.shell.window_at(root)?;
    topmost_modal(&st, window)
}

pub(super) fn root_matches(st: &ContentState, window: WindowId, root: HWND) -> bool {
    st.shell.root(window) == Some(root)
}

/// What in `window` a key clicks at `step` (`keyboard.rs`), of what is in
/// reach of its modal surfaces.
pub(super) fn key_target(
    shared: &Win32Content,
    window: WindowId,
    key: Key,
    modifiers: Modifiers,
    step: KeyStep,
) -> Result<Option<WidgetId>, InUse> {
    // The others press no role.
    let presses = modifiers.is_empty() && matches!(key, Key::Enter | Key::Escape);
    if step == KeyStep::Role && !presses {
        return Ok(None);
    }
    let st = shared.try_state().map_err(|_| InUse)?;
    let mut buttons = KeyTargets::default();
    collect_key_targets(shared, &st, NativeParent::Window(window), &mut buttons);
    // While a modal surface is shown, only what is in reach counts.
    if let Some(reach) = reach(&st, window) {
        for found in [
            &mut buttons.buttons,
            &mut buttons.equivalents,
            &mut buttons.surfaces,
        ] {
            found.retain(|b| reach.has(&st, b.id));
        }
    }
    if step == KeyStep::Equivalent {
        return Ok(equivalent_button(&buttons.equivalents, key, modifiers));
    }
    // Role surfaces (a popover's scrim) come before any button, the
    // topmost (last in document order) first.
    let by_role: Vec<KeyButton> = buttons
        .surfaces
        .iter()
        .rev()
        .chain(&buttons.buttons)
        .copied()
        .collect();
    Ok(role_button(&by_role, key, modifiers))
}

/// What keyboard dispatch can click in a window, in document order.
#[derive(Default)]
struct KeyTargets {
    /// Visible, enabled push buttons.
    buttons: Vec<KeyButton>,
    /// The push buttons and clickable surfaces with a key equivalent
    /// (`surface_key_equivalents`), in document order: step 3.
    equivalents: Vec<KeyButton>,
    /// Visible, enabled clickable surfaces with a `Default` or `Cancel`
    /// role (`surface_button_roles`). A disabled one never takes Return or
    /// Escape (coordinator ruling, wave 4).
    surfaces: Vec<KeyButton>,
}

/// The visible, enabled push buttons and role surfaces under `parent`, in
/// document order (the native sibling order, which equals it), depth
/// first. In a table, those in the rows in view.
fn collect_key_targets(
    shared: &Win32Content,
    st: &ContentState,
    parent: NativeParent,
    out: &mut KeyTargets,
) {
    collect_among(shared, st, document_children(st, parent), out);
}

/// [`collect_key_targets`] of `siblings` and what is in them.
fn collect_among(
    shared: &Win32Content,
    st: &ContentState,
    siblings: Vec<WidgetId>,
    out: &mut KeyTargets,
) {
    for id in siblings {
        let Some(w) = st.widgets.get(&id.0) else {
            continue;
        };
        // SAFETY: plain queries on live windows of this thread.
        let visible = unsafe { IsWindowVisible(w.hwnd) }.as_bool();
        if !visible {
            continue; // nothing inside a hidden widget counts either
        }
        match w.kind {
            WidgetKind::Button => {
                // SAFETY: as above.
                if unsafe { IsWindowEnabled(w.hwnd) }.as_bool() {
                    let button = KeyButton {
                        id,
                        equivalent: w.key_equivalent,
                        role: w.button_role,
                    };
                    out.buttons.push(button);
                    if button.equivalent.is_some() {
                        out.equivalents.push(button);
                    }
                }
            }
            WidgetKind::Scroll => {
                collect_key_targets(shared, st, NativeParent::ScrollContent(id), out)
            }
            WidgetKind::Table => {
                let hosted = super::table::hosted_in_view(shared, st, id);
                collect_among(shared, st, hosted, out);
            }
            WidgetKind::Surface => {
                if w.clickable && w.key_equivalent.is_some() && w.a11y.themed.enabled {
                    out.equivalents.push(KeyButton {
                        id,
                        equivalent: w.key_equivalent,
                        role: w.button_role,
                    });
                }
                if w.clickable && w.button_role != ButtonRole::Normal && w.a11y.themed.enabled {
                    out.surfaces.push(KeyButton {
                        id,
                        equivalent: None,
                        role: w.button_role,
                    });
                }
                collect_key_targets(shared, st, NativeParent::SurfaceContent(id), out)
            }
            _ => {}
        }
    }
}

/// The topmost (last in document order) visible modal surface
/// (`Prop::Modal`) in `window`.
pub(super) fn topmost_modal(st: &ContentState, window: WindowId) -> Option<WidgetId> {
    modals(st, window).pop()
}

/// The topmost modal surface shown in `window`, and what all of them leave of
/// its command bar.
pub(super) fn modal(st: &ContentState, window: WindowId) -> Modal {
    let shown = modals(st, window);
    let toolbar = |id: &WidgetId| st.widgets[&id.0].modal_toolbar;
    Modal {
        topmost: shown.last().copied(),
        toolbar: ModalToolbar::together(shown.iter().map(toolbar)),
    }
}

/// The visible modal surfaces of `window`, in document order.
fn modals(st: &ContentState, window: WindowId) -> Vec<WidgetId> {
    fn walk(st: &ContentState, parent: NativeParent, found: &mut Vec<WidgetId>) {
        for id in document_children(st, parent) {
            let Some(w) = st.widgets.get(&id.0) else {
                continue;
            };
            // SAFETY: plain query on a live window of this thread.
            if !unsafe { IsWindowVisible(w.hwnd) }.as_bool() {
                continue;
            }
            match w.kind {
                WidgetKind::Surface => {
                    if w.modal {
                        found.push(id);
                    }
                    walk(st, NativeParent::SurfaceContent(id), found);
                }
                WidgetKind::Scroll => walk(st, NativeParent::ScrollContent(id), found),
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    if !st.modals.is_empty() {
        walk(st, NativeParent::Window(window), &mut found);
    }
    found
}

/// What the keys and the pointer reach in `window` while a modal surface is
/// shown there: the topmost one and every widget from it on in document order,
/// which are what is in it and what is above it (a popover opened from a
/// dialog). `None` without one: everything.
pub(super) fn reach(st: &ContentState, window: WindowId) -> Option<Reach> {
    fn walk(st: &ContentState, parent: NativeParent, all: &mut Vec<u64>) {
        for id in document_children(st, parent) {
            all.push(id.0);
            walk(st, NativeParent::SurfaceContent(id), all);
            walk(st, NativeParent::ScrollContent(id), all);
        }
    }
    let modal = topmost_modal(st, window)?;
    let mut all = Vec::new();
    walk(st, NativeParent::Window(window), &mut all);
    let from_it = all.into_iter().skip_while(|id| *id != modal.0);
    Some(Reach(from_it.collect()))
}

/// See [`reach`].
pub(super) struct Reach(HashSet<u64>);

impl Reach {
    /// Whether widget `id` is one of them, or in a table's cell in one.
    pub(super) fn has(&self, st: &ContentState, id: WidgetId) -> bool {
        let mut at = Some(id);
        while let Some(id) = at {
            if self.0.contains(&id.0) {
                return true;
            }
            at = st.widgets.get(&id.0).and_then(|w| match w.parent {
                NativeParent::SurfaceContent(p) | NativeParent::ScrollContent(p) => Some(p),
                NativeParent::TableCell(cell) => Some(cell.table),
                _ => None,
            });
        }
        false
    }
}

/// Whether widget `id` lies behind its window's topmost modal surface
/// ([`reach`]): covered, it takes no input.
pub(super) fn behind_modal(st: &ContentState, id: WidgetId) -> bool {
    st.widgets
        .get(&id.0)
        .is_some_and(|w| reach(st, w.window).is_some_and(|r| !r.has(st, id)))
}

/// Whether `role` makes a push button the window's default (drawn with
/// `BS_DEFPUSHBUTTON`).
pub(super) fn is_default(role: ButtonRole) -> bool {
    role == ButtonRole::Default
}

/// Give the default emphasis (`BS_DEFPUSHBUTTON`) to the push button that
/// owns Return: where the focused control owns it, a focused push button,
/// as dialogs do; otherwise, and when focus is on anything else, the
/// `Default`-role buttons. Called when focus moves and when a role changes.
pub(super) fn sync_default_emphasis(shared: &Win32Content) {
    let changes: Vec<(HWND, bool)> = {
        let Ok(st) = shared.try_state() else {
            return;
        };
        let focused_button = shared
            .told_focus
            .get()
            .filter(|_| shared.core.return_key() == ReturnKey::FocusedControl)
            .and_then(|id| st.widgets.get(&id.0).map(|w| (id, w.kind, w.window)))
            .filter(|(_, kind, _)| *kind == WidgetKind::Button);
        // Behind a modal surface no default is emphasised.
        let mut reaches: HashMap<u32, Option<Reach>> = Default::default();
        st.widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::Button)
            .filter_map(|(id, w)| {
                let emphasised = match focused_button {
                    // Only the focused button's window changes.
                    Some((focused, _, window)) if window == w.window => *id == focused.0,
                    _ => {
                        is_default(w.button_role)
                            && reaches
                                .entry(w.window.0)
                                .or_insert_with(|| reach(&st, w.window))
                                .as_ref()
                                .is_none_or(|r| r.has(&st, WidgetId(*id)))
                    }
                };
                // SAFETY: plain query on a live button.
                let style = unsafe { GetWindowLongW(w.hwnd, GWL_STYLE) } as u32 & 0xF;
                let has = style == BS_DEFPUSHBUTTON as u32;
                (has != emphasised).then_some((w.hwnd, emphasised))
            })
            .collect()
    };
    for (hwnd, emphasised) in changes {
        let style = if emphasised {
            BS_DEFPUSHBUTTON
        } else {
            BS_PUSHBUTTON
        };
        // SAFETY: hwnd is a live button; BM_SETSTYLE (redraw) raises no
        // notification.
        unsafe {
            SendMessageW(
                hwnd,
                BM_SETSTYLE,
                Some(WPARAM(style as usize)),
                Some(LPARAM(1)),
            );
        }
    }
}

/// The window of the modal surface that covers `root`'s others, if one does:
/// Tab goes round what is in it, and the command bar is not.
pub(super) fn modal_scope(shared: &Win32Content, root: HWND) -> Option<HWND> {
    let st = shared.try_state().ok()?;
    let window = st.shell.window_at(root)?;
    let modal = topmost_modal(&st, window)?;
    st.widgets.get(&modal.0).map(|w| w.hwnd)
}

/// The windows Tab goes through in `scope`, in tab order: the visible, enabled
/// ones, and which of them stop it. A focusable surface (a themed button, a
/// list, a table) stops it and then its contents do. The dialog manager looks
/// for stops only *inside* such a window (`WS_EX_CONTROLPARENT`): it passes
/// the surface itself by, and never returns where it finds no other stop.
/// Of a table's controls only some are among them, by where the `focus` is
/// ([`tab_hosts`](super::table::tab_hosts)).
/// `modal`: `scope` is a surface, which may take the focus too, first.
fn tab_order(
    shared: &Win32Content,
    scope: HWND,
    modal: bool,
    focus: Option<HWND>,
) -> Vec<(HWND, bool)> {
    // SAFETY: plain window-manager queries on live windows of this thread.
    unsafe {
        let real = |hwnd: &HWND| !hwnd.0.is_null();
        let children = |of: HWND| -> Vec<HWND> {
            if let Some(table) = super::table::rows_in(shared, of) {
                return super::table::tab_hosts(shared, table, focus);
            }
            let first = GetWindow(of, GW_CHILD).ok().filter(real);
            let next = |at: &HWND| GetWindow(*at, GW_HWNDNEXT).ok().filter(real);
            std::iter::successors(first, next).collect()
        };
        let is_stop = |of: HWND| GetWindowLongW(of, GWL_STYLE) as u32 & WS_TABSTOP.0 != 0;
        // The bit is the maximize button's on a top-level window.
        let mut found = match modal && is_stop(scope) {
            true => vec![(scope, true)],
            false => Vec::new(),
        };
        let mut ahead = children(scope);
        ahead.reverse();
        while let Some(hwnd) = ahead.pop() {
            if !IsWindowVisible(hwnd).as_bool() || !IsWindowEnabled(hwnd).as_bool() {
                continue;
            }
            found.push((hwnd, is_stop(hwnd)));
            if is_container(hwnd) {
                ahead.extend(children(hwnd).into_iter().rev());
            }
        }
        found
    }
}

pub(super) fn is_container(hwnd: HWND) -> bool {
    // SAFETY: a plain query on a live window.
    unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_CONTROLPARENT.0 != 0 }
}

/// The stop after `from` (or before it) in `order`, wrapping round; without
/// `from`, the first (or last). `None` when there is no other.
pub(super) fn stop_after(
    order: &[(HWND, bool)],
    from: Option<HWND>,
    backwards: bool,
) -> Option<HWND> {
    let n = order.len();
    // A focus inside a control (a combo box's field) counts as the control.
    let at = from.and_then(|from| {
        // SAFETY: plain queries on live windows.
        let within = |h: HWND| h == from || unsafe { IsChild(h, from) }.as_bool();
        order.iter().rposition(|(h, _)| within(*h))
    });
    let after = |i: usize| match (at, backwards) {
        (Some(at), false) => (at + 1 + i) % n,
        (Some(at), true) => (at + n - 1 - i) % n,
        (None, false) => i,
        (None, true) => n - 1 - i,
    };
    let others = if at.is_some() { n - 1 } else { n };
    (0..others)
        .map(|i| order[after(i)])
        .find(|(_, stops)| *stops)
        .map(|(h, _)| h)
}

/// The next tab stop in `root` after `from`, or the one before it: what
/// `GetNextDlgTabItem` is for a window without focusable surfaces or a modal
/// one.
pub(super) fn next_stop(
    shared: &Win32Content,
    root: HWND,
    from: HWND,
    backwards: bool,
) -> Option<HWND> {
    let modal = modal_scope(shared, root);
    let order = tab_order(shared, modal.unwrap_or(root), modal.is_some(), Some(from));
    stop_after(&order, Some(from), backwards)
}

/// Tab or Shift+Tab, also with Ctrl as the dialog manager takes them, where
/// that does not move the focus as it
/// should: while the top-level window itself has it (no control focused), in a
/// window with a focusable surface ([`tab_order`]), and behind a modal one,
/// whose stops are the only ones. Returns whether the key was handled.
pub(super) fn tab(shared: &Rc<Win32Content>, root: HWND, msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN || msg.wParam.0 as u16 != VK_TAB.0 {
        return false;
    }
    let modifiers = modifiers_now();
    let either = Modifiers::CONTROL | Modifiers::SHIFT;
    if (modifiers | either) != either {
        return false;
    }
    // SAFETY: plain query.
    let focus = unsafe { GetFocus() };
    let modal = modal_scope(shared, root);
    let order = tab_order(shared, modal.unwrap_or(root), modal.is_some(), Some(focus));
    if focus != root {
        let ours = modal.is_some() || order.iter().any(|(h, stops)| *stops && is_container(*h));
        // SAFETY: a query of a live window; `msg` outlives it.
        let wanted = || unsafe {
            let (vk, at) = (WPARAM(VK_TAB.0.into()), LPARAM(msg as *const MSG as isize));
            SendMessageW(focus, WM_GETDLGCODE, Some(vk), Some(at)).0 as u32
                & (DLGC_WANTTAB | DLGC_WANTALLKEYS)
        };
        if !ours || msg.hwnd != focus || wanted() != 0 {
            return false;
        }
    }
    // With no stop in the modal the dialog manager would go behind it.
    move_on(shared, root, modifiers.contains(Modifiers::SHIFT)) || modal.is_some()
}

/// Move the focus of the window `root` to its next tab stop, or to the one
/// before. Returns whether there is one, or the only one has the focus.
pub(super) fn move_on(shared: &Rc<Win32Content>, root: HWND, backwards: bool) -> bool {
    let modal = modal_scope(shared, root);
    // SAFETY: plain query.
    let focus = unsafe { GetFocus() };
    let order = tab_order(shared, modal.unwrap_or(root), modal.is_some(), Some(focus));
    let from = (focus != root).then_some(focus);
    let here = order.iter().any(|(h, _)| *h == focus);
    if here && super::table::head::steps(shared, focus, backwards) {
        return true;
    }
    let Some(target) = stop_after(&order, from, backwards) else {
        super::table::head::entering(shared, focus, backwards);
        // The only stop keeps the focus.
        return focus != root;
    };
    // SAFETY: a live window of this thread. A field reached by Tab has its
    // text selected, as the dialog manager does.
    super::table::head::entering(shared, target, backwards);
    unsafe {
        let _ = SetFocus(Some(target));
        let code = SendMessageW(target, WM_GETDLGCODE, None, None).0 as u32;
        if code & DLGC_HASSETSEL != 0 {
            SendMessageW(target, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
    }
    true
}
