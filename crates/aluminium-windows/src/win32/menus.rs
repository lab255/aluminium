//! Menus: the app's menu bar as an `HMENU` in every window, item state,
//! standard role items, menu shortcuts in keyboard dispatch, and context
//! menus through `TrackPopupMenuEx`.
//!
//! * **The bar.** `SetMenuBar { menus: Some(..) }` builds one `HMENU` per
//!   open window (a menu belongs to one window) from the menus in their
//!   Windows form (`menu_logic::for_windows`: macOS-only roles omitted),
//!   and every window opened later gets one too. Attaching or removing a
//!   bar resizes the window so its content area keeps its size. `None`
//!   restores the standard bar, which on Windows is no bar at all.
//! * **Commands.** Windows carries a menu command in 16 bits, so items get
//!   small command ids per tree (`menu_logic::CommandIds`): a context menu
//!   from `0x8000`, a bar below that, consecutive bars in different halves
//!   ([`BAR_COMMANDS`]), so that no command of one bar names an item of the
//!   next. A bar item's `WM_COMMAND` reaches the
//!   window that owns the bar after the menu has closed, which is the
//!   contract's order.
//! * **An open menu is a snapshot.** A change to the bar (`SetMenuBar`, an
//!   item's state) waits from `WM_ENTERMENULOOP` to `WM_EXITMENULOOP`, and
//!   then, like every change to a bar, for the commands already in the
//!   queue: it is applied from a message posted behind them
//!   ([`post_release`]). A choice from a menu therefore always meets the
//!   bar it was made from. Changes that come while that message is on its
//!   way go with it, so an app that never stops changing the bar cannot put
//!   it off. A command posted with no menu open may then come behind the
//!   change; it finds no item and does nothing. An open context menu keeps the menu it was opened with.
//! * **Choosing.** An enabled item with `action: true` reports
//!   `MenuAction` with the window whose bar it was (the key window). A role
//!   item without an action performs the platform's behaviour: the editing
//!   roles send `WM_UNDO`, `WM_CUT`, `WM_COPY`, `WM_PASTE`, `WM_CLEAR` or a
//!   select-all to the focused control (an `EDIT` has no redo, so `Redo`
//!   does nothing); `CloseWindow` sends the key window's close request
//!   through the core; `Minimize` and `Zoom` minimize and maximize (or
//!   restore) it; `Quit` runs the termination sequence; `About` does
//!   nothing (Windows has no standard about box).
//! * **Shortcuts.** Matched by keyboard dispatch between button key
//!   equivalents and button roles: the first enabled bar item, depth first,
//!   whose shortcut matches exactly. With no app bar, Ctrl-Q quits and
//!   Ctrl-W closes the key window, as the contract's standard bar says.
//! * **Context menus.** `WM_CONTEXTMENU` (a secondary click, the Menu key,
//!   Shift-F10) on a widget with `ContextMenu(true)`, or inside one,
//!   reports `ContextMenuRequested` at the point relative to its frame
//!   (its centre from the keyboard). A text input keeps its own editing
//!   menu (the `EDIT` handles the message itself). The core's
//!   `ShowContextMenu` is held until the batch is applied and the core is
//!   idle, then shown from the loop with `TrackPopupMenuEx(TPM_RETURNCMD)`,
//!   which runs a modal loop; the chosen command (or none) decides the one
//!   report each opening gets. A newer `ShowContextMenu`, a
//!   `CloseContextMenu` or the widget's destruction takes the menu down
//!   with no report; hiding the widget takes it down with
//!   `ContextMenuClosed`.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::OnceLock;

use aluminium_core::backend::HeldMenuUpdates;
use aluminium_core::protocol::{
    Event, Key, MenuItemId, MenuPresentation, MenuRole, Modifiers, Mutation, NativeMenu,
    NativeMenuEntry, NativeMenuItem, Shortcut, StandardMenuBar, WidgetId, WindowId,
};

use super::dispatch::{dispatch_event, WINDOW_EX_STYLE_TOP_LEVEL, WINDOW_STYLE_TOP_LEVEL};
use super::drawn_menu::{self, End};
use super::driver::MenuPick;
use super::lifecycle::quit_explicitly;
use super::state::{Shared, State};
use super::util::{key, signed_x, signed_y, wide};
use super::widget_focus::focus_owner;
use crate::drawn_menu_logic::Anchor;
use crate::logic::to_pt;
use crate::menu_logic::{self, CommandIds};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CheckMenuItem, ChildWindowFromPointEx, CreateMenu, CreatePopupMenu, DestroyMenu,
    DrawMenuBar, EnableMenuItem, EndMenu, GetAncestor, GetClientRect, GetMenu, GetParent,
    GetSubMenu, GetWindowRect, IsWindowVisible, IsZoomed, PostMessageW, RegisterWindowMessageW,
    SendMessageW, SetForegroundWindow, SetMenu, SetWindowPos, TrackPopupMenuEx, CWP_SKIPINVISIBLE,
    GA_ROOT, HMENU, MENU_ITEM_FLAGS, MF_BYCOMMAND, MF_CHECKED, MF_ENABLED, MF_GRAYED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_CLEAR, WM_COPY,
    WM_CUT, WM_NULL, WM_PASTE, WM_SYSCOMMAND, WM_UNDO,
};

/// The command ids of the bars' items: each bar takes the range the one
/// before it did not. A command in the queue is at most one bar late, as a
/// change after that one waits behind it ([`post_release`]).
/// The first starts above the dialog manager's own command ids (`IDOK`
/// 1 to `IDCONTINUE` 11): `IsDialogMessageW` sends `IDCANCEL` for an
/// Escape that nothing took (and `IDOK` for a Return), which must not
/// name an item.
const BAR_COMMANDS: [Range<u16>; 2] = [FIRST_BAR_COMMAND..0x4000, 0x4000..CONTEXT_FIRST_COMMAND];
/// The first command id of the first bar's range.
pub(super) const FIRST_BAR_COMMAND: u16 = 0x100;
/// The first command id of a context menu's items.
const CONTEXT_FIRST_COMMAND: u16 = 0x8000;
/// `EM_SETSEL`, for the `SelectAll` role.
const EM_SETSEL: u32 = 0x00B1;

/// The menu state of one session.
#[derive(Default)]
pub(super) struct MenuState {
    /// The window whose bar has a menu open: Windows runs its menu loop.
    open: Option<isize>,
    /// The changes to the bar that wait ([`update_bar`]).
    held: HeldMenuUpdates,
    /// The newest release message ([`post_release`]).
    release: usize,
    /// Whether that message is on its way.
    releasing: bool,
    /// The menu that was open is closed and its choice handled, which the
    /// core is yet to hear ([`take_bar_ended`]).
    ended: bool,
    /// The app's bar in its Windows form, with each item's current state;
    /// `None` for the standard bar (none on Windows).
    bar: Option<Vec<NativeMenu>>,
    /// The bar's command ids.
    bar_commands: CommandIds,
    /// Whether the bar is drawn: a strip of titles in each window
    /// (`drawn_menu_bar.rs`) instead of an `HMENU`.
    bar_drawn: bool,
    /// Whether the next bar takes the second of [`BAR_COMMANDS`].
    second_range: bool,
    /// The range the bar took.
    bar_range: Range<u16>,
    /// Each open window's bar `HMENU` (destroyed with the window, or when
    /// replaced).
    window_menus: HashMap<u32, HMENU>,
    /// The context menu waiting for the loop.
    pending: Option<PendingContext>,
    /// The keyboard is asking for a context menu ([`on_context_request`]).
    pub(super) by_keyboard: bool,
    /// The native context menu on screen.
    showing: Option<ShowingContext>,
    /// What the platform adds of its own: with `None`, Ctrl-Q and Ctrl-W
    /// are the app's ([`set_standard`]).
    standard: StandardMenuBar,
}

struct PendingContext {
    id: WidgetId,
    menu: NativeMenu,
    x: f32,
    y: f32,
    opening: u64,
    /// Asked for with the keyboard.
    keyboard: bool,
}

/// A test driver's armed answer to the next context menu.
pub(super) enum ArmedMenu {
    /// Choose the item at this path, or dismiss the menu for `None`.
    Answer(Option<Vec<String>>),
    /// Leave it up, until an answer is armed ([`hold_idle`]).
    Hold,
}

struct ShowingContext {
    id: WidgetId,
    /// The window the widget is in.
    window: WindowId,
    /// A test driver's menu left up: its loop is left when it is idle.
    held: bool,
    /// The menu's own window, once its loop was idle.
    popup: Option<HWND>,
    opening: u64,
    menu: NativeMenu,
    commands: CommandIds,
    /// How the opening ends, decided while it was on screen: `None` while
    /// nothing happened to it.
    end: Option<ContextEnd>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ContextEnd {
    /// Taken down with no report (replaced, closed by the core, or its
    /// widget destroyed).
    Silent,
    /// Taken down because its widget was hidden: `ContextMenuClosed`.
    Hidden,
}

// ---------------------------------------------------------------------------
// Building native menus
// ---------------------------------------------------------------------------

/// Build `menu`'s entries into `hmenu`, allocating command ids.
pub(super) fn fill(hmenu: HMENU, menu: &NativeMenu, commands: &mut CommandIds) {
    for entry in &menu.entries {
        // SAFETY (each arm): `hmenu` is a live menu we created; strings
        // outlive the calls (AppendMenuW copies them).
        match entry {
            NativeMenuEntry::Item(item) => {
                let label = wide(&menu_logic::item_label(item));
                let command = commands.allocate(item.id);
                let mut flags = MF_STRING | state_flags(item);
                if command.is_none() {
                    flags |= MF_GRAYED;
                }
                unsafe {
                    let _ = AppendMenuW(
                        hmenu,
                        flags,
                        usize::from(command.unwrap_or(0)),
                        PCWSTR(label.as_ptr()),
                    );
                }
            }
            NativeMenuEntry::Submenu(sub) => {
                let Ok(popup) = (unsafe { CreatePopupMenu() }) else {
                    continue;
                };
                fill(popup, sub, commands);
                let title = wide(&menu_logic::escape_title(&sub.title));
                unsafe {
                    let _ = AppendMenuW(hmenu, MF_POPUP, popup.0 as usize, PCWSTR(title.as_ptr()));
                }
            }
            NativeMenuEntry::Separator => unsafe {
                let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            },
            _ => {}
        }
    }
}

fn state_flags(item: &NativeMenuItem) -> MENU_ITEM_FLAGS {
    let mut flags = if item.enabled { MF_ENABLED } else { MF_GRAYED };
    if item.checked == Some(true) {
        flags |= MF_CHECKED;
    }
    flags
}

/// A menu bar `HMENU` for `menus`, with command ids from `commands`.
fn build_bar(menus: &[NativeMenu], commands: &mut CommandIds) -> Option<HMENU> {
    // SAFETY: plain menu creation; the caller owns the result.
    let bar = unsafe { CreateMenu() }.ok()?;
    for menu in menus {
        // SAFETY: as above; the popup is owned by the bar once appended.
        let Ok(popup) = (unsafe { CreatePopupMenu() }) else {
            continue;
        };
        fill(popup, menu, commands);
        let title = wide(&menu_logic::escape_title(&menu.title));
        // SAFETY: both menus are live; the title outlives the call.
        unsafe {
            let _ = AppendMenuW(bar, MF_POPUP, popup.0 as usize, PCWSTR(title.as_ptr()));
        }
    }
    Some(bar)
}

/// Attach `menu` (or none) to window `hwnd` and resize the window so its
/// content area keeps its size. Destroys the menu it replaces.
fn attach(hwnd: HWND, dpi: u32, menu: Option<HMENU>) {
    let mut client = RECT::default();
    // SAFETY: plain queries and calls on a live top-level window of this
    // thread; the old menu is ours once detached.
    unsafe {
        let _ = GetClientRect(hwnd, &mut client);
        let old = GetMenu(hwnd);
        let _ = SetMenu(hwnd, menu);
        if !old.0.is_null() && Some(old) != menu {
            let _ = DestroyMenu(old);
        }
        keep_client_size(
            hwnd,
            dpi,
            client.right - client.left,
            client.bottom - client.top,
        );
    }
}

/// Resize top-level `hwnd` so its client area is `width` × `height`
/// pixels with its current menu bar (which may wrap onto several lines:
/// one correction measures the real result).
fn keep_client_size(hwnd: HWND, dpi: u32, width: i32, height: i32) {
    let (before, _) = super::dispatch::visible_frame(hwnd);
    // SAFETY: plain calls on a live top-level window of this thread.
    unsafe {
        let has_menu = !GetMenu(hwnd).0.is_null();
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        // A window with a menu bar keeps the standard title bar
        // (`chrome.rs`); its frame is as its controls made it.
        let style = windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::GWL_STYLE,
        );
        let style = windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
            style as u32 & WINDOW_STYLE_TOP_LEVEL.0,
        );
        let _ =
            AdjustWindowRectExForDpi(&mut rect, style, has_menu, WINDOW_EX_STYLE_TOP_LEVEL, dpi);
        let (mut outer_w, mut outer_h) = (rect.right - rect.left, rect.bottom - rect.top);
        let resize = |w: i32, h: i32| {
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                w,
                h,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        };
        resize(outer_w, outer_h);
        let mut got = RECT::default();
        if GetClientRect(hwnd, &mut got).is_ok() {
            let (dw, dh) = (width - got.right, height - got.bottom);
            if dw != 0 || dh != 0 {
                outer_w += dw;
                outer_h += dh;
                resize(outer_w, outer_h);
            }
        }
    }
    // Grown (a menu bar attached after the window was placed, at
    // startup): a window that was inside the work area stays inside it.
    let (after, work) = super::dispatch::visible_frame(hwnd);
    let top = crate::logic::grown_top(
        before.top,
        before.bottom,
        after.bottom - after.top,
        (work.top, work.bottom),
    );
    if top != after.top {
        let mut window = RECT::default();
        // SAFETY: plain calls on a live top-level window of this thread.
        unsafe {
            let _ = GetWindowRect(hwnd, &mut window);
            let _ = SetWindowPos(
                hwnd,
                None,
                window.left,
                window.top + (top - after.top),
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// The menu bar
// ---------------------------------------------------------------------------

/// The private message behind which the bar may change ([`post_release`]).
pub(super) fn release_message() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| {
        // SAFETY: registers (or looks up) a message name; no other effect.
        let id = unsafe { RegisterWindowMessageW(windows::core::w!("Aluminium.MenuClosed")) };
        if id == 0 {
            WM_NULL
        } else {
            id
        }
    })
}

/// `WM_ENTERMENULOOP` for a menu of window `hwnd`'s bar.
pub(super) fn bar_opened(shared: &Rc<Shared>, hwnd: HWND) {
    let shown = {
        let mut state = shared.menus.borrow_mut();
        state.open = Some(key(hwnd));
        // A choice from this menu comes behind a release on its way: the
        // end of the menu posts the next.
        state.releasing = false;
        state.ended = false;
        let mut items = state.bar.iter().flatten().flat_map(|menu| menu.items());
        items.next().map(|item| item.id)
    };
    if let Some(item) = shown {
        dispatch_event(shared, Event::MenuBarShown { item });
    }
}

/// `WM_EXITMENULOOP` for window `hwnd`, or the window is going: Windows
/// sends none to a window destroyed with its menu open.
pub(super) fn bar_closed(shared: &Shared, hwnd: HWND) {
    let closed = shared.menus.borrow_mut().open.take_if(|w| *w == key(hwnd));
    if closed.is_some() {
        post_release(shared);
    }
}

/// Have the queue say when every command posted so far was handled. Two
/// messages, one after the other: Windows posts the bar's `WM_COMMAND`
/// only after `WM_EXITMENULOOP`, so behind the first.
fn post_release(shared: &Shared) {
    let release = {
        let mut state = shared.menus.borrow_mut();
        state.release += 1;
        state.release
    };
    let sent = post(shared, release_message(), release, 0);
    shared.menus.borrow_mut().releasing = sent;
}

/// The release message `release`, its first or second `turn`: the bar takes
/// what was held, unless a menu opened since it was posted, whose end posts
/// another. The core then drops a bar replaced while its menu was open.
pub(super) fn release(shared: &Rc<Shared>, release: usize, turn: isize) {
    let current = |state: &MenuState| state.releasing && state.release == release;
    if !current(&shared.menus.borrow()) {
        return;
    }
    if turn == 0 && post(shared, release_message(), release, 1) {
        return;
    }
    let held = {
        let mut state = shared.menus.borrow_mut();
        state.releasing = false;
        state.ended = true;
        state.held.take()
    };
    for update in held {
        apply_to_bar(shared, update);
    }
    super::dispatch::pump(shared);
}

/// Whether the bar's menu closed since this was last asked, and what the
/// user chose from it was handled: the pump then tells the core
/// (`UiCore::menu_bar_closed`).
pub(super) fn take_bar_ended(shared: &Shared) -> bool {
    std::mem::take(&mut shared.menus.borrow_mut().ended)
}

/// `Mutation::SetMenuBar`, or a `SetMenuItemState` for the bar. A choice
/// from the bar may be in the queue, so the update takes its place behind
/// it, and waits for a menu that is open. A choice comes only from a menu,
/// which ends the release on its way as it opens: without one, that release
/// will do for this update too. With no bar there is no choice to wait for.
pub(super) fn update_bar(shared: &Rc<Shared>, update: Mutation) {
    let mut guard = shared.menus.borrow_mut();
    let state = &mut *guard;
    if state.bar.is_none() && state.held.is_empty() && state.open.is_none() {
        drop(guard);
        return apply_to_bar(shared, update);
    }
    let bar = state.bar.as_deref().unwrap_or_default();
    let in_bar = |item| menu_logic::find_item(bar, item).is_some();
    state.held.hold(update, in_bar);
    let waits = !state.held.is_empty() && state.open.is_none() && !state.releasing;
    drop(guard);
    if waits {
        post_release(shared);
    }
}

fn apply_to_bar(shared: &Rc<Shared>, update: Mutation) {
    match update {
        Mutation::SetMenuBar {
            menus,
            presentation,
        } => set_menu_bar(shared, menus, presentation),
        Mutation::SetMenuItemState {
            item,
            enabled,
            checked,
            ..
        } => set_bar_item_state(shared, item, enabled, checked),
        _ => {}
    }
}

/// The bar is drawn or native by its own presentation, never half of each
/// (BACKEND_CONTRACT.md, "A drawn menu bar"): a native bar opens every
/// menu natively, and a drawn one opens a menu that asks for `Native` as a
/// native popup under its drawn title.
fn set_menu_bar(
    shared: &Rc<Shared>,
    menus: Option<Vec<NativeMenu>>,
    presentation: MenuPresentation,
) {
    let windows: Vec<(u32, HWND, u32)> = {
        let st = shared.state.borrow();
        st.shell
            .windows
            .iter()
            .map(|(id, w)| (*id, w.hwnd, w.dpi))
            .collect()
    };
    let mut state = shared.menus.borrow_mut();
    state.bar = menus.map(|menus| menus.iter().map(menu_logic::for_windows).collect());
    let drawn = presentation == MenuPresentation::Drawn
        && state.bar.as_ref().is_some_and(|bar| !bar.is_empty());
    state.bar_drawn = drawn;
    state.window_menus.clear();
    let bar = state.bar.clone();
    if bar.is_some() {
        state.bar_range = BAR_COMMANDS[usize::from(state.second_range)].clone();
        state.second_range = !state.second_range;
    }
    let range = state.bar_range.clone();
    drop(state);
    let any_window = !windows.is_empty();
    for (id, hwnd, dpi) in windows {
        let menu = bar.as_deref().and_then(|menus| {
            let mut commands = CommandIds::within(range.clone());
            let menu = build_bar(menus, &mut commands);
            // Every window's tree allocates the same ids in the same order.
            shared.menus.borrow_mut().bar_commands = commands;
            menu
        });
        if drawn {
            if let Some(menu) = menu {
                // SAFETY: a menu we just created and attached to nothing.
                unsafe {
                    let _ = DestroyMenu(menu);
                }
            }
            attach(hwnd, dpi, None);
            super::drawn_menu_bar::show(shared, WindowId(id), true);
        } else {
            super::drawn_menu_bar::show(shared, WindowId(id), false);
            attach(hwnd, dpi, menu);
            if let Some(menu) = menu {
                shared.menus.borrow_mut().window_menus.insert(id, menu);
            }
        }
        // A menu bar takes a custom title band back to the standard title
        // bar, and removing it gives the band back (`chrome.rs`).
        super::chrome::refresh(shared, hwnd);
    }
    super::drawn_menu_bar::bar_changed(shared);
    if bar.is_some() && !any_window {
        // No window yet: allocate the ids now, for the shortcuts.
        let mut commands = CommandIds::within(range);
        if let Some(menu) = bar.as_deref().and_then(|m| build_bar(m, &mut commands)) {
            // SAFETY: a menu we just created and attached to nothing.
            unsafe {
                let _ = DestroyMenu(menu);
            }
        }
        shared.menus.borrow_mut().bar_commands = commands;
    }
}

/// A window was just created: give it the app's bar, if there is one.
pub(super) fn window_created(shared: &Rc<Shared>, window: WindowId, hwnd: HWND, dpi: u32) {
    let (bar, range, drawn) = {
        let state = shared.menus.borrow();
        (state.bar.clone(), state.bar_range.clone(), state.bar_drawn)
    };
    let Some(bar) = bar else {
        return;
    };
    if drawn {
        super::drawn_menu_bar::show(shared, window, true);
        return;
    }
    let mut commands = CommandIds::within(range);
    if let Some(menu) = build_bar(&bar, &mut commands) {
        attach(hwnd, dpi, Some(menu));
        shared
            .menus
            .borrow_mut()
            .window_menus
            .insert(window.0, menu);
    }
}

/// A window is closing: its menu goes with it (`DestroyWindow` destroys
/// the attached menu).
pub(super) fn window_closed(shared: &Rc<Shared>, window: WindowId, hwnd: HWND) {
    drawn_menu::owner_closing(shared, hwnd);
    bar_closed(shared, hwnd);
    shared.menus.borrow_mut().window_menus.remove(&window.0);
}

/// `Mutation::SetMenuItemState` for the context menu that waits for the
/// loop. One on screen keeps the states it opened with.
pub(super) fn set_pending_item_state(
    shared: &Shared,
    item: MenuItemId,
    enabled: bool,
    checked: Option<bool>,
) {
    if let Some(pending) = shared.menus.borrow_mut().pending.as_mut() {
        let menu = std::slice::from_mut(&mut pending.menu);
        menu_logic::set_item_state(menu, item, enabled, checked);
    }
}

fn set_bar_item_state(shared: &Rc<Shared>, item: MenuItemId, enabled: bool, checked: Option<bool>) {
    let mut guard = shared.menus.borrow_mut();
    let state = &mut *guard;
    let mut targets: Vec<(HMENU, u16)> = Vec::new();
    if let Some(bar) = state.bar.as_mut() {
        if menu_logic::set_item_state(bar, item, enabled, checked) {
            if let Some(command) = state.bar_commands.command(item) {
                targets.extend(state.window_menus.values().map(|m| (*m, command)));
            }
        }
    }
    drop(guard);
    for (hmenu, command) in targets {
        let check = if checked == Some(true) {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        let enable = if enabled { MF_ENABLED } else { MF_GRAYED };
        // SAFETY: live menus we own; MF_BYCOMMAND searches submenus.
        unsafe {
            let _ = EnableMenuItem(hmenu, u32::from(command), MF_BYCOMMAND | enable);
            let _ = CheckMenuItem(hmenu, u32::from(command), (MF_BYCOMMAND | check).0);
        }
    }
    // Top-level titles are never items, so the bars need no redraw for
    // their items' state; DrawMenuBar keeps a window that shows an item
    // (a wrapped bar) current anyway.
    let windows: Vec<HWND> = shared
        .state
        .borrow()
        .shell
        .windows
        .values()
        .map(|w| w.hwnd)
        .collect();
    for hwnd in windows {
        // SAFETY: live windows of this thread.
        unsafe {
            let _ = DrawMenuBar(hwnd);
        }
    }
}

/// The bar's titles, in order; none without a bar.
pub(super) fn bar_titles(shared: &Shared) -> Vec<String> {
    let state = shared.menus.borrow();
    let bar = state.bar.iter().flatten();
    bar.map(|menu| menu.title.clone()).collect()
}

/// The bar's menus, as Windows shows them.
pub(super) fn bar_menus(shared: &Shared) -> Option<Vec<NativeMenu>> {
    shared.menus.try_borrow().ok()?.bar.clone()
}

/// The bar's menu `index` as a native popup with the bar's command ids,
/// and the bar `HMENU` it is in, which the caller destroys (a drawn bar's
/// menu that asks for `Native`).
pub(super) fn bar_popup(shared: &Shared, index: usize) -> Option<(HMENU, HMENU)> {
    let state = shared.menus.borrow();
    let bar = state.bar.as_deref()?;
    let mut commands = CommandIds::within(state.bar_range.clone());
    let hbar = build_bar(bar, &mut commands)?;
    // SAFETY: a live menu we just made.
    let popup = unsafe { GetSubMenu(hbar, index as i32) };
    if popup.is_invalid() {
        // SAFETY: as above, attached to nothing.
        unsafe {
            let _ = DestroyMenu(hbar);
        }
        return None;
    }
    Some((hbar, popup))
}

/// The bar's item with command id `command`.
pub(super) fn bar_item(shared: &Shared, command: u16) -> Option<NativeMenuItem> {
    let state = shared.menus.borrow();
    let item = state.bar_commands.item(command)?;
    menu_logic::find_item(state.bar.as_deref()?, item).cloned()
}

/// A bar item's `WM_COMMAND` (`lParam` 0, high word 0) to window `hwnd`.
pub(super) fn bar_command(shared: &Rc<Shared>, hwnd: HWND, command: u16) -> bool {
    let window = shared
        .state
        .borrow()
        .shell
        .window_ids
        .get(&key(hwnd))
        .copied();
    let item = {
        let state = shared.menus.borrow();
        let Some(bar) = state.bar.as_deref() else {
            return false;
        };
        let Some(item) = state.bar_commands.item(command) else {
            return false;
        };
        menu_logic::find_item(bar, item).cloned()
    };
    if let Some(item) = item {
        choose(shared, &item, window);
    }
    true
}

/// The user chose `item` (from the bar, a shortcut, or a context menu
/// whose report the caller makes): report it, or perform its role.
pub(super) fn choose(shared: &Rc<Shared>, item: &NativeMenuItem, window: Option<WindowId>) {
    if !item.enabled {
        return;
    }
    if item.action {
        dispatch_event(
            shared,
            Event::MenuAction {
                item: item.id,
                window,
            },
        );
    } else if let Some(role) = item.role {
        perform_role(shared, role, window);
    }
}

/// The platform's behaviour for a role item without an app action.
fn perform_role(shared: &Rc<Shared>, role: MenuRole, window: Option<WindowId>) {
    let edit = |msg: u32, wparam: usize, lparam: isize| {
        // SAFETY: plain query; the message goes to this thread's focused
        // control, which belongs to one of the session's windows. One behind
        // a dialog is not edited by way of the menu either.
        unsafe {
            let focus = GetFocus();
            let ours = !focus.0.is_null() && {
                let root = GetAncestor(focus, GA_ROOT);
                shared.state.try_borrow().is_ok_and(|st| {
                    let owner = super::widget_focus::focus_owner(&st, focus);
                    st.shell.window_ids.contains_key(&key(root))
                        && !owner.is_some_and(|id| super::widget_keys::behind_modal(&st, id))
                })
            };
            if ours {
                SendMessageW(focus, msg, Some(WPARAM(wparam)), Some(LPARAM(lparam)));
            }
        }
    };
    let window_hwnd = || {
        let st = shared.state.borrow();
        window
            .and_then(|w| st.shell.windows.get(&w.0))
            .map(|w| w.hwnd)
    };
    match role {
        MenuRole::Undo => edit(WM_UNDO, 0, 0),
        MenuRole::Cut => edit(WM_CUT, 0, 0),
        MenuRole::Copy => edit(WM_COPY, 0, 0),
        MenuRole::Paste => edit(WM_PASTE, 0, 0),
        MenuRole::Delete => edit(WM_CLEAR, 0, 0),
        MenuRole::SelectAll => edit(EM_SETSEL, 0, -1),
        MenuRole::CloseWindow => {
            if let Some(window) = window {
                dispatch_event(shared, Event::WindowCloseRequested { window });
            }
        }
        // Through `WM_SYSCOMMAND`, as the title bar's buttons and its
        // double-click are: a control the app turned off refuses there
        // (`procs`), by this route too.
        MenuRole::Minimize => {
            if let Some(hwnd) = window_hwnd() {
                // SAFETY: a live top-level window of this thread.
                unsafe {
                    SendMessageW(
                        hwnd,
                        WM_SYSCOMMAND,
                        Some(WPARAM(SC_MINIMIZE as usize)),
                        Some(LPARAM(0)),
                    );
                }
            }
        }
        MenuRole::Zoom => {
            if let Some(hwnd) = window_hwnd() {
                // SAFETY: as above.
                unsafe {
                    let command = if IsZoomed(hwnd).as_bool() {
                        SC_RESTORE
                    } else {
                        SC_MAXIMIZE
                    };
                    SendMessageW(
                        hwnd,
                        WM_SYSCOMMAND,
                        Some(WPARAM(command as usize)),
                        Some(LPARAM(0)),
                    );
                }
            }
        }
        MenuRole::Quit => quit_explicitly(shared),
        // Redo (an EDIT has none), About (no standard box), Settings (sent
        // disabled) and the macOS-only roles (omitted) do nothing.
        _ => {}
    }
}

/// `Mutation::SetStandardMenuBar`: the standard bar on Windows is no bar,
/// Ctrl-Q and Ctrl-W, so `None` gives those two keys to the app.
pub(super) fn set_standard(shared: &Rc<Shared>, bar: StandardMenuBar) {
    shared.menus.borrow_mut().standard = bar;
}

/// The contract's menu-shortcut step of keyboard dispatch, for a key
/// pressed in window `root`: whether a menu item (or, with no app bar and
/// the standard bar not turned off, the standard Ctrl-Q or Ctrl-W) took
/// it.
pub(super) fn perform_shortcut(
    shared: &Rc<Shared>,
    root: HWND,
    key_pressed: Key,
    modifiers: Modifiers,
) -> bool {
    let window = shared
        .state
        .borrow()
        .shell
        .window_ids
        .get(&key(root))
        .copied();
    let shortcut = Shortcut::new(key_pressed, modifiers);
    let (bar, standard) = {
        let menus = shared.menus.borrow();
        (menus.bar.clone(), menus.standard)
    };
    match bar {
        Some(bar) => match menu_logic::find_shortcut(&bar, shortcut) {
            Some(item) => {
                let item = item.clone();
                choose(shared, &item, window);
                true
            }
            None => false,
        },
        None if modifiers == Modifiers::CONTROL && standard != StandardMenuBar::None => {
            match key_pressed {
                Key::Character('q') => {
                    quit_explicitly(shared);
                    true
                }
                Key::Character('w') => {
                    if let Some(window) = window {
                        dispatch_event(shared, Event::WindowCloseRequested { window });
                    }
                    true
                }
                _ => false,
            }
        }
        None => false,
    }
}

// ---------------------------------------------------------------------------
// Context menus
// ---------------------------------------------------------------------------

/// The private message that opens a waiting context menu.
pub(super) fn context_message() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| {
        // SAFETY: registers (or looks up) a message name; no other effect.
        let id = unsafe { RegisterWindowMessageW(windows::core::w!("Aluminium.ContextMenu")) };
        if id == 0 {
            WM_NULL
        } else {
            id
        }
    })
}

/// The widget at screen point `point`, at or under `from`: the deepest
/// visible child window that is a widget.
fn widget_at(st: &State, from: HWND, point: POINT) -> Option<WidgetId> {
    let mut hwnd = from;
    loop {
        let mut local = point;
        // SAFETY: plain coordinate conversion and query on live windows.
        let child = unsafe {
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut local);
            ChildWindowFromPointEx(hwnd, local, CWP_SKIPINVISIBLE)
        };
        if child.0.is_null() || child == hwnd {
            break;
        }
        hwnd = child;
    }
    focus_owner(st, hwnd)
}

/// The nearest widget at or above `id` with `ContextMenu(true)`.
fn context_target(st: &State, mut id: Option<WidgetId>) -> Option<WidgetId> {
    while let Some(current) = id {
        let w = st.content.widgets.get(&current.0)?;
        if w.context_menu {
            return Some(current);
        }
        // SAFETY: plain window-manager query.
        let parent = unsafe { GetParent(w.hwnd) }.unwrap_or_default();
        id = focus_owner(st, parent);
    }
    None
}

/// `WM_CONTEXTMENU` reaching a container (`wparam` is the window the user
/// asked on). Reports `ContextMenuRequested` for the widget it belongs to
/// and consumes the message; `None` lets it go on to the parent.
pub(super) fn on_context_request(
    shared: &Rc<Shared>,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    let from = HWND(wparam.0 as *mut std::ffi::c_void);
    let keyboard = lparam.0 as i32 == -1 || (signed_x(lparam) == -1 && signed_y(lparam) == -1);
    let (id, point, dpi, window) = {
        let st = shared.state.try_borrow().ok()?;
        let target = if keyboard {
            // SAFETY: plain query.
            context_target(&st, focus_owner(&st, unsafe { GetFocus() }))
        } else {
            let point = POINT {
                x: signed_x(lparam),
                y: signed_y(lparam),
            };
            context_target(&st, widget_at(&st, from, point))
        }?;
        let w = st.content.widgets.get(&target.0)?;
        let dpi = st.shell.windows.get(&w.window.0).map_or(96, |d| d.dpi);
        let mut rect = RECT::default();
        // SAFETY: plain query on a live window.
        unsafe { GetWindowRect(w.hwnd, &mut rect) }.ok()?;
        let point = if keyboard {
            POINT {
                x: (rect.right - rect.left) / 2,
                y: (rect.bottom - rect.top) / 2,
            }
        } else {
            POINT {
                x: signed_x(lparam) - rect.left,
                y: signed_y(lparam) - rect.top,
            }
        };
        (target, point, dpi, w.window)
    };
    // Behind an alert (or any modal) the app hears nothing: its menu's
    // builder does not run, however the menu was asked for (the pointer,
    // Shift+F10, the Menu key, a message posted straight to the widget).
    if super::command_bar::blocked(shared, window) {
        return Some(LRESULT(0));
    }
    shared.menus.borrow_mut().by_keyboard = keyboard;
    dispatch_event(
        shared,
        Event::ContextMenuRequested {
            id,
            x: to_pt(point.x, dpi),
            y: to_pt(point.y, dpi),
        },
    );
    shared.menus.borrow_mut().by_keyboard = false;
    Some(LRESULT(0))
}

/// `Mutation::ShowContextMenu`: hold it for the loop (replacing a menu
/// waiting or on screen, which ends with no report).
pub(super) fn show_context_menu(
    shared: &Rc<Shared>,
    id: WidgetId,
    menu: NativeMenu,
    x: f32,
    y: f32,
    opening: u64,
) {
    drawn_menu::end_context(shared, |_, _| true, End::Silent);
    {
        let mut state = shared.menus.borrow_mut();
        state.pending = Some(PendingContext {
            id,
            menu: menu_logic::for_windows(&menu),
            x,
            y,
            opening,
            keyboard: state.by_keyboard,
        });
        if let Some(showing) = state.showing.as_mut() {
            showing.end.get_or_insert(ContextEnd::Silent);
            // SAFETY: ends this thread's menu loop.
            unsafe {
                let _ = EndMenu();
            }
        }
    }
    post_context(shared);
}

fn post_context(shared: &Shared) {
    post(shared, context_message(), 0, 0);
}

/// Whether the message is on its way.
fn post(shared: &Shared, message: u32, wparam: usize, lparam: isize) -> bool {
    let hwnd = shared.state.borrow().shell.timer_hwnd;
    // SAFETY: a private message to this session's message-only window.
    !hwnd.0.is_null()
        && unsafe { PostMessageW(Some(hwnd), message, WPARAM(wparam), LPARAM(lparam)) }.is_ok()
}

/// `Mutation::CloseContextMenu`: take that opening down, waiting or on
/// screen, with no report.
pub(super) fn close_context_menu(shared: &Shared, id: WidgetId, opening: u64) {
    drawn_menu::end_context(shared, |i, o| (i, o) == (id, opening), End::Silent);
    let mut state = shared.menus.borrow_mut();
    if state
        .pending
        .as_ref()
        .is_some_and(|p| p.id == id && p.opening == opening)
    {
        state.pending = None;
    }
    if let Some(showing) = state.showing.as_mut() {
        if showing.id == id && showing.opening == opening {
            showing.end.get_or_insert(ContextEnd::Silent);
            // SAFETY: ends this thread's menu loop.
            unsafe {
                let _ = EndMenu();
            }
        }
    }
}

/// Widget `id` is being destroyed: its menu goes, with no report.
pub(super) fn widget_destroyed(shared: &Shared, id: WidgetId) {
    drawn_menu::end_context(shared, |i, _| i == id, End::Silent);
    let mut state = shared.menus.borrow_mut();
    if state.pending.as_ref().is_some_and(|p| p.id == id) {
        state.pending = None;
    }
    if let Some(showing) = state.showing.as_mut() {
        if showing.id == id {
            showing.end.get_or_insert(ContextEnd::Silent);
            // SAFETY: ends this thread's menu loop.
            unsafe {
                let _ = EndMenu();
            }
        }
    }
}

/// Something was hidden, or a modal surface came: a menu on screen for a
/// widget that does not show, or is behind one, closes with
/// `ContextMenuClosed`. (A waiting one is checked when it would open.)
pub(super) fn close_out_of_reach(shared: &Shared) {
    let visible = |id: WidgetId| {
        shared.state.try_borrow().is_ok_and(|st| {
            let hwnd = st.content.widgets.get(&id.0).map(|w| w.hwnd);
            // SAFETY: plain query on a live window.
            let shows = hwnd.is_some_and(|h| unsafe { IsWindowVisible(h) }.as_bool());
            shows && !super::widget_keys::behind_modal(&st, id)
        })
    };
    if let Some(id) = drawn_menu::context_widget(shared).filter(|id| !visible(*id)) {
        drawn_menu::end_context(shared, |i, _| i == id, End::Dismissed);
    }
    let mut state = shared.menus.borrow_mut();
    let Some(showing) = state.showing.as_mut() else {
        return;
    };
    if !visible(showing.id) {
        showing.end.get_or_insert(ContextEnd::Hidden);
        // SAFETY: ends this thread's menu loop.
        unsafe {
            let _ = EndMenu();
        }
    }
}

/// The context message: open the waiting menu, once the core is idle.
pub(super) fn open_pending(shared: &Rc<Shared>) {
    if shared.menus.borrow().showing.is_some() {
        // A menu loop is running; it posts again once it ends.
        return;
    }
    if shared.dispatching.get() {
        post_context(shared);
        return;
    }
    loop {
        // Taken in its own statement: a `while let` would hold the borrow
        // through `open`, which runs the menu loop.
        let pending = shared.menus.borrow_mut().pending.take();
        let Some(pending) = pending else { break };
        if shared.quit.get() {
            return;
        }
        open(shared, pending);
    }
}

fn open(shared: &Rc<Shared>, pending: PendingContext) {
    let PendingContext {
        id,
        menu,
        x,
        y,
        opening,
        keyboard,
    } = pending;
    let found = {
        let st = shared.state.borrow();
        st.content.widgets.get(&id.0).map(|w| {
            let dpi = st.shell.windows.get(&w.window.0).map_or(96, |d| d.dpi);
            // SAFETY: plain query on a live window.
            let root = unsafe { GetAncestor(w.hwnd, GA_ROOT) };
            (w.hwnd, w.window, dpi, root)
        })
    };
    let Some((hwnd, window, dpi, root)) = found else {
        return; // an unknown widget: ignored
    };
    // SAFETY: plain query.
    let shows = unsafe { IsWindowVisible(hwnd) }.as_bool();
    if !shows || !super::set_aside::in_reach(shared, hwnd) {
        dispatch_event(shared, Event::ContextMenuClosed { id, opening });
        return;
    }
    let mut rect = RECT::default();
    // SAFETY: plain query on a live window.
    let _ = unsafe { GetWindowRect(hwnd, &mut rect) };
    let scale = dpi as f32 / 96.0;
    let at = POINT {
        x: rect.left + (x * scale).round() as i32,
        y: rect.top + (y * scale).round() as i32,
    };
    let armed = shared
        .context_responses
        .borrow_mut()
        .as_mut()
        .map(|armed| armed.pop_front());
    if menu.presentation == MenuPresentation::Drawn {
        let answer = match armed {
            None | Some(Some(ArmedMenu::Hold)) => None,
            Some(None) => Some(None),
            Some(Some(ArmedMenu::Answer(path))) => {
                Some(path.map(|p| p.into_iter().map(MenuPick::Title).collect()))
            }
        };
        return drawn_menu::open(
            shared,
            drawn_menu::Request {
                purpose: drawn_menu::Purpose::Context {
                    id,
                    window,
                    opening,
                },
                menu,
                owner: root,
                anchor: Anchor::Point(at.x, at.y),
                keyboard,
                answer,
            },
        );
    }
    let mut commands = CommandIds::starting_at(CONTEXT_FIRST_COMMAND);
    // SAFETY: plain menu creation; destroyed below.
    let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
        dispatch_event(shared, Event::ContextMenuClosed { id, opening });
        return;
    };
    fill(hmenu, &menu, &mut commands);
    // Only a loop the test can leave holds a menu; in another one it is
    // dismissed.
    let held = matches!(armed, Some(Some(ArmedMenu::Hold))) && super::driver_fiber::can_yield();
    shared.menus.borrow_mut().showing = Some(ShowingContext {
        window,
        held,
        popup: None,
        id,
        opening,
        menu,
        commands,
        end: None,
    });
    if let Some(armed) = armed.filter(|_| !held) {
        // A test driver answers from another thread while the menu runs
        // its modal loop on this one.
        let response = match armed {
            Some(ArmedMenu::Answer(path)) => path,
            Some(ArmedMenu::Hold) | None => None,
        };
        super::driver::answer_context_menu(response);
    }
    // SAFETY: the menu loop runs on this thread; `root` owns the popup.
    // The owner must be in the foreground for the menu to close when the
    // user clicks elsewhere (TrackPopupMenu's documented requirement), and
    // the posted WM_NULL afterwards lets the next click be seen.
    let command = unsafe {
        let _ = SetForegroundWindow(root);
        let command = TrackPopupMenuEx(
            hmenu,
            (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
            at.x,
            at.y,
            root,
            None,
        );
        let _ = PostMessageW(Some(root), WM_NULL, WPARAM(0), LPARAM(0));
        command.0
    };
    let showing = shared.menus.borrow_mut().showing.take();
    // SAFETY: the popup is ours and no longer shown.
    unsafe {
        let _ = DestroyMenu(hmenu);
    }
    let Some(showing) = showing else {
        return;
    };
    match showing.end {
        Some(ContextEnd::Silent) => {}
        Some(ContextEnd::Hidden) => {
            dispatch_event(shared, Event::ContextMenuClosed { id, opening });
        }
        None => {
            let chosen = u16::try_from(command)
                .ok()
                .and_then(|c| showing.commands.item(c))
                .and_then(|item| {
                    menu_logic::find_item(std::slice::from_ref(&showing.menu), item).cloned()
                });
            report_choice(shared, id, window, opening, chosen);
        }
    }
    if shared.menus.borrow().pending.is_some() {
        post_context(shared);
    }
}

/// Report how a context menu of widget `id` ended: with `chosen`, or
/// dismissed.
fn report_choice(
    shared: &Rc<Shared>,
    id: WidgetId,
    window: WindowId,
    opening: u64,
    chosen: Option<NativeMenuItem>,
) {
    match chosen.filter(|item| item.enabled) {
        Some(item) if item.action => dispatch_event(
            shared,
            Event::MenuAction {
                item: item.id,
                window: Some(window),
            },
        ),
        chosen => {
            if let Some(role) = chosen.and_then(|item| item.role) {
                perform_role(shared, role, Some(window));
            }
            dispatch_event(shared, Event::ContextMenuClosed { id, opening });
        }
    }
}

/// A context menu the backend drew ended ([`drawn_menu::close`]).
pub(super) fn context_ended(
    shared: &Rc<Shared>,
    id: WidgetId,
    window: WindowId,
    opening: u64,
    end: End,
) {
    match end {
        End::Silent => {}
        End::Dismissed => report_choice(shared, id, window, opening, None),
        End::Chosen(item) => report_choice(shared, id, window, opening, Some(item)),
    }
}

/// A window's bar has a menu open.
pub(super) fn bar_is_open(shared: &Shared) -> bool {
    shared.menus.borrow().open.is_some()
}

/// Whether an armed answer leaves the next context menu up.
pub(super) fn may_hold(shared: &Shared) -> bool {
    let armed = shared.context_responses.borrow();
    armed.iter().flatten().any(|a| matches!(a, ArmedMenu::Hold))
}

/// `WM_ENTERIDLE` from a menu (`popup` is its window): its loop has
/// nothing to do, so a held one goes back to the test.
pub(super) fn hold_idle(shared: &Shared, popup: HWND) {
    let held = match shared.menus.borrow_mut().showing.as_mut() {
        Some(s) if s.held => {
            s.popup.get_or_insert(popup);
            true
        }
        _ => false,
    };
    // A drawn bar's native popup goes back to the test as well.
    let native = super::drawn_menu_bar::tracking_native();
    if native {
        super::drawn_menu_bar::native_idle(popup);
    }
    if held || native {
        super::driver_fiber::yield_to_test();
    }
}

/// The test is about to pump again: the held menu's loop gets a message to
/// go on with, and the next armed answer.
pub(super) fn resume_held(shared: &Shared) {
    if drawn_menu::context_widget(shared).is_some() {
        return answer_drawn(shared);
    }
    // A drawn bar's native popup waits in its loop for a message, as a
    // held one: it has no answers.
    if let Some(popup) = super::drawn_menu_bar::native_idle_popup() {
        // SAFETY: a post, which accepts any handle.
        unsafe {
            let _ = PostMessageW(Some(popup), WM_NULL, WPARAM(0), LPARAM(0));
        }
        return;
    }
    let popup = match shared.menus.borrow().showing.as_ref() {
        Some(s) if s.held => s.popup,
        _ => return,
    };
    let answer = {
        let mut armed = shared.context_responses.borrow_mut();
        let armed = armed.get_or_insert_with(Default::default);
        match armed.front() {
            Some(ArmedMenu::Answer(_)) => armed.pop_front(),
            _ => None,
        }
    };
    if let Some(ArmedMenu::Answer(path)) = answer {
        if let Some(s) = shared.menus.borrow_mut().showing.as_mut() {
            s.held = false;
        }
        super::driver::answer_context_menu(path);
    }
    // SAFETY: a post, which accepts any handle.
    unsafe {
        let _ = PostMessageW(popup, WM_NULL, WPARAM(0), LPARAM(0));
    }
}

/// The next armed answer goes to the drawn context menu left up, if one is.
fn answer_drawn(shared: &Shared) {
    if drawn_menu::answering(shared) {
        return;
    }
    let answer = {
        let mut armed = shared.context_responses.borrow_mut();
        match armed.as_ref().and_then(|a| a.front()) {
            Some(ArmedMenu::Answer(_)) => armed.as_mut().and_then(|a| a.pop_front()),
            _ => None,
        }
    };
    if let Some(ArmedMenu::Answer(path)) = answer {
        let path = path.map(|p| p.into_iter().map(MenuPick::Title).collect());
        drawn_menu::answer(shared, path);
    }
}

/// The window of the context menu held over `window`.
pub(super) fn held_popup(shared: &Shared, window: WindowId) -> Option<HWND> {
    if let Some(popup) = drawn_menu::held(shared, window) {
        return Some(popup);
    }
    let state = shared.menus.borrow();
    let showing = state.showing.as_ref()?;
    showing
        .popup
        .filter(|_| showing.held && showing.window == window)
}

/// Take the held menu down, unreported (the session ends).
pub(super) fn end_held(shared: &Shared) {
    if super::drawn_menu_bar::tracking_native() {
        // SAFETY: ends this thread's menu loop, once it runs again.
        unsafe {
            let _ = EndMenu();
        }
    }
    if let Some(s) = shared.menus.borrow_mut().showing.as_mut() {
        s.end.get_or_insert(ContextEnd::Silent);
        // SAFETY: ends this thread's menu loop, once it runs again.
        unsafe {
            let _ = EndMenu();
        }
    }
}

/// The window and command id of the enabled bar item at `path` (menu
/// title, submenu titles, item title) in `window`, for the test driver.
pub(super) fn bar_item_command(
    shared: &Shared,
    window: WindowId,
    path: &[&str],
) -> Result<(HWND, u16), String> {
    let hwnd = shared
        .state
        .borrow()
        .shell
        .windows
        .get(&window.0)
        .map(|w| w.hwnd)
        .ok_or_else(|| format!("no window {}", window.0))?;
    let state = shared.menus.borrow();
    let bar = state.bar.as_deref().ok_or("the app has no menu bar")?;
    let (top, rest) = path.split_first().ok_or("an empty menu path")?;
    let menu = bar
        .iter()
        .find(|m| m.title == *top)
        .ok_or_else(|| format!("no menu {top:?}"))?;
    let item = menu_logic::item_at_path(menu, rest).ok_or_else(|| format!("no item {path:?}"))?;
    if !item.enabled {
        return Err(format!("{path:?} is disabled"));
    }
    let command = state
        .bar_commands
        .command(item.id)
        .ok_or_else(|| format!("{path:?} has no command"))?;
    // The window's bar must show it, native or drawn.
    // SAFETY: plain query.
    if unsafe { GetMenu(hwnd) }.0.is_null() && !super::drawn_menu_bar::has_strip(hwnd) {
        return Err(format!("window {} shows no menu bar", window.0));
    }
    Ok((hwnd, command))
}
