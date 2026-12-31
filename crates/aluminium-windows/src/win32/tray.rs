//! Status items as notification-area (tray) icons, through
//! `Shell_NotifyIconW` (contract: "Status items, activation policy and
//! Reopen").
//!
//! * **The owner window.** Each session creates, on its first status
//!   item, a hidden top-level window of its own class. It receives the
//!   icons' callback messages and the shell's `TaskbarCreated` broadcast
//!   (Explorer restarted: every icon is added again), and owns the status
//!   menus, which need a foreground window to close on an outside click.
//! * **Icons.** `NOTIFYICON_VERSION_4`, so a click arrives as one message
//!   per gesture: `NIN_SELECT` (primary button, or `NIN_KEYSELECT` from
//!   the keyboard), `WM_CONTEXTMENU` (secondary) and `WM_MBUTTONUP`. The
//!   image is the item's semantic `Icon` drawn from the core's fallback
//!   path with Direct2D at the small-icon size, white on a dark taskbar
//!   and black on a light one (redrawn when that setting changes); an
//!   item without an icon shows the stock application icon. Windows
//!   shows no title beside a tray icon, so the title becomes the tooltip
//!   (the shell's accessible name), followed by the tooltip on a second
//!   line when both are set.
//! * **Clicks.** An item with a menu opens it on a primary or secondary
//!   click (`TrackPopupMenuEx` at the click, from the owner window), and
//!   a choice reports `MenuAction` with no window, or performs its role
//!   (`Quit` asks the core to quit). An item without one reports
//!   `StatusItemClicked` with the button.
//! * **Updates.** `SetStatusItem` with an existing id modifies the same
//!   icon (`NIM_MODIFY`), so it keeps its place in the notification area;
//!   `None` removes it. The session's icons are removed when it ends.

use std::collections::{BTreeMap, VecDeque};
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::OnceLock;

use aluminium_core::protocol::{
    Event, Icon, LineCap, LineJoin, MenuItemId, MenuPresentation, NativeMenu, NativeStatusItem,
    PointerButton, Rgba, StatusItemId,
};

use super::dispatch::dispatch_event;
use super::drawn_menu::{self, End};
use super::driver::MenuPick;
use super::procs::{guarded, panicked};
use super::state::Shared;
use crate::drawn_menu_logic::Anchor;
use crate::menu_logic::{self, CommandIds};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIM_SETVERSION, NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, EndMenu, GetCursorPos, GetSystemMetrics, GetWindowLongPtrW, LoadIconW,
    PostMessageW, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, SetWindowLongPtrW,
    TrackPopupMenuEx, CREATESTRUCTW, GWLP_USERDATA, HICON, ICONINFO, IDI_APPLICATION, SM_CXSMICON,
    SM_CYSMICON, TPM_RETURNCMD, TPM_RIGHTBUTTON, WA_INACTIVE, WINDOW_STYLE, WM_ACTIVATE, WM_APP,
    WM_CONTEXTMENU, WM_DISPLAYCHANGE, WM_MBUTTONUP, WM_NCCREATE, WM_NCDESTROY, WM_NULL,
    WM_SETTINGCHANGE, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// The owner window's class.
const TRAY_CLASS: PCWSTR = w!("AluminiumTray");
/// The icons' callback message.
const CALLBACK: u32 = WM_APP + 0x51;
/// A deferred click (the core was busy when it arrived): `wParam` is the
/// icon's id, `lParam` the button (0 primary, 1 secondary, 2 middle).
const DEFERRED_CLICK: u32 = WM_APP + 0x52;
/// `NIN_SELECT` (`WM_USER`) and `NIN_KEYSELECT` (`NIN_SELECT | NINF_KEY`).
const NIN_SELECT: u32 = 0x0400;
const NIN_KEYSELECT: u32 = 0x0401;
/// The first command id of a status menu's items.
const STATUS_FIRST_COMMAND: u16 = 0xC000;

/// The tray state of one session.
#[derive(Default)]
pub(super) struct Tray {
    /// The owner window; null until the first status item.
    owner: HWND,
    items: BTreeMap<StatusItemId, TrayItem>,
    /// The shell's icon ids (16-bit-safe, never reused in a session).
    next_icon: u32,
    /// A status menu is on screen.
    menu_open: Option<StatusItemId>,
    /// Test driver sessions only: the answers armed for the next status
    /// menus (the item's path, or `None` to dismiss). A menu that opens
    /// with none armed is dismissed.
    pub(super) responses: Option<VecDeque<Option<Vec<String>>>>,
    /// The status menus opened so far, for the test driver.
    pub(super) menus_opened: usize,
}

struct TrayItem {
    icon_id: u32,
    item: NativeStatusItem,
    /// The icon handed to the shell (owned; null for the stock icon).
    hicon: HICON,
    /// Whether the shell accepted the icon (`NIM_ADD` succeeded).
    added: bool,
}

impl Drop for TrayItem {
    fn drop(&mut self) {
        if !self.hicon.0.is_null() {
            // SAFETY: an icon we created; the shell copies it on NIM_ADD
            // and NIM_MODIFY, and the icon is removed before this drops.
            unsafe {
                let _ = DestroyIcon(self.hicon);
            }
        }
    }
}

fn taskbar_created() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    // SAFETY: registers (or looks up) the shell's broadcast name.
    *MESSAGE.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

// ---------------------------------------------------------------------------
// The owner window
// ---------------------------------------------------------------------------

fn owner(shared: &Rc<Shared>) -> Option<HWND> {
    let existing = shared.appliance.tray.borrow().owner;
    if !existing.0.is_null() {
        return Some(existing);
    }
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    let registered = *REGISTERED.get_or_init(|| {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_proc),
            hInstance: shared.kit.hinstance,
            lpszClassName: TRAY_CLASS,
            ..Default::default()
        };
        // SAFETY: wc is fully initialized and outlives the call.
        unsafe { RegisterClassW(&wc) != 0 || GetLastError().0 == 1410 } // ERROR_CLASS_ALREADY_EXISTS
    });
    if !registered {
        return None;
    }
    let raw = Rc::into_raw(shared.clone()) as *const c_void;
    // SAFETY: the class is registered; `raw` is stashed in GWLP_USERDATA
    // during WM_NCCREATE and released in WM_NCDESTROY.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            TRAY_CLASS,
            PCWSTR::null(),
            WINDOW_STYLE(WS_POPUP.0),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(shared.kit.hinstance),
            Some(raw),
        )
    };
    match hwnd {
        Ok(hwnd) => {
            // It has the focus while its menu is open.
            super::input_method::keep_out(hwnd);
            shared.appliance.tray.borrow_mut().owner = hwnd;
            Some(hwnd)
        }
        Err(e) => {
            // SAFETY: WM_NCCREATE never ran, so the reference is ours.
            unsafe { drop(Rc::from_raw(raw as *const Shared)) };
            eprintln!("aluminium-windows: the tray window could not be created: {e}");
            None
        }
    }
}

unsafe extern "system" fn tray_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            return guarded(None, || {
                // SAFETY: lparam is the CREATESTRUCTW of this creation; its
                // create params are the Rc handed over by `owner`.
                unsafe {
                    let cs = &*(lparam.0 as *const CREATESTRUCTW);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
            });
        }
        WM_NCDESTROY => {
            return guarded(None, || {
                // SAFETY: releases the reference stashed in WM_NCCREATE.
                unsafe {
                    let raw = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    if raw != 0 {
                        drop(Rc::from_raw(raw as *const Shared));
                    }
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
            });
        }
        _ => {}
    }
    // SAFETY: the stashed pointer is live until WM_NCDESTROY; bump the
    // count so it survives this message.
    let shared = unsafe {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Shared;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        Rc::increment_strong_count(raw);
        Rc::from_raw(raw)
    };
    guarded(Some(&shared), || {
        if !panicked(&shared) {
            if let Some(result) = message(&shared, hwnd, msg, wparam, lparam) {
                return result;
            }
        }
        // SAFETY: default handling for our own window.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    })
}

fn message(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        CALLBACK => {
            // NOTIFYICON_VERSION_4: the event in the low word, the icon's
            // id in the high word, the anchor point in wParam.
            let event = (lparam.0 as u32) & 0xFFFF;
            let icon = ((lparam.0 as u32) >> 16) & 0xFFFF;
            let button = match event {
                NIN_SELECT | NIN_KEYSELECT => PointerButton::Primary,
                WM_CONTEXTMENU => PointerButton::Secondary,
                WM_MBUTTONUP => PointerButton::Middle,
                _ => return Some(LRESULT(0)),
            };
            let at = POINT {
                x: (wparam.0 as u32 & 0xFFFF) as u16 as i16 as i32,
                y: ((wparam.0 as u32 >> 16) & 0xFFFF) as u16 as i16 as i32,
            };
            let keyboard = event == NIN_KEYSELECT;
            clicked(shared, icon, button, Some(at), keyboard);
            Some(LRESULT(0))
        }
        DEFERRED_CLICK => {
            let button = match lparam.0 {
                1 => PointerButton::Secondary,
                2 => PointerButton::Middle,
                _ => PointerButton::Primary,
            };
            clicked(shared, wparam.0 as u32, button, None, false);
            Some(LRESULT(0))
        }
        WM_SETTINGCHANGE => {
            // The taskbar may have turned light or dark, and an open menu
            // with it.
            refresh_icons(shared);
            drawn_menu::refresh(shared);
            None
        }
        // The user went elsewhere: the menu this window owns closes.
        WM_ACTIVATE if wparam.0 as u32 & 0xFFFF == WA_INACTIVE => {
            drawn_menu::owner_changed(shared, hwnd);
            None
        }
        WM_DISPLAYCHANGE => {
            drawn_menu::owner_changed(shared, hwnd);
            None
        }
        m if m == taskbar_created() && m != 0 => {
            readd_all(shared);
            Some(LRESULT(0))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Icons
// ---------------------------------------------------------------------------

/// Whether the taskbar is light (`SystemUsesLightTheme`).
fn taskbar_is_light() -> bool {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: the buffers outlive the call and `size` is their size.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    // Windows 11's default taskbar is dark.
    status.is_ok() && value != 0
}

/// Draw `icon` at the small-icon size as an `HICON` (null on failure).
fn render_icon(shared: &Shared, icon: Icon) -> HICON {
    // SAFETY: plain metric queries.
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON)) };
    let (w, h) = (w.max(16), h.max(16));
    let ink = if taskbar_is_light() {
        Rgba::new(0, 0, 0, 255)
    } else {
        Rgba::new(255, 255, 255, 255)
    };
    let path = aluminium_core::view::fallback_path(icon);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    // SAFETY (block): a memory DC and a DIB section we own and release
    // below; `bits` points at w*h*4 bytes while the section lives.
    unsafe {
        let hdc = CreateCompatibleDC(None);
        let Ok(color) = CreateDIBSection(Some(hdc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(hdc);
            return HICON::default();
        };
        let previous = SelectObject(hdc, color.into());
        let rect = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        // The contract's fallback stroke: 2/24 of the icon's size.
        let stroke = w as f32 * 2.0 / 24.0;
        let drawn = super::draw::paint_shape(
            shared,
            hdc,
            &rect,
            None,
            Some(&path),
            None,
            None,
            Some((ink, stroke, LineCap::Round, LineJoin::Round)),
            1.0,
        );
        SelectObject(hdc, previous);
        let _ = DeleteDC(hdc);
        if !drawn || bits.is_null() {
            let _ = DeleteObject(color.into());
            return HICON::default();
        }
        // Direct2D wrote premultiplied BGRA; an icon's alpha is straight.
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
        for px in pixels.as_chunks_mut::<4>().0 {
            let a = u32::from(px[3]);
            if a != 0 && a != 255 {
                for c in &mut px[..3] {
                    *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        // An all-zero mask: the alpha channel decides.
        let mask = CreateBitmap(w, h, 1, 1, None);
        let icon_info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let hicon = CreateIconIndirect(&icon_info).unwrap_or_default();
        let _ = DeleteObject(mask.into());
        let _ = DeleteObject(color.into());
        hicon
    }
}

/// The tooltip (the shell's accessible name): the title, and the
/// tooltip on a second line when both are set. At most 127 units.
fn tip_text(item: &NativeStatusItem) -> String {
    let (title, tooltip) = (item.title.trim(), item.tooltip.trim());
    match (title.is_empty(), tooltip.is_empty()) {
        (false, true) => title.to_owned(),
        (true, _) => tooltip.to_owned(),
        (false, false) if title == tooltip => title.to_owned(),
        (false, false) => format!("{title}\n{tooltip}"),
    }
}

fn notify_data(owner: HWND, icon_id: u32, hicon: HICON, tip: &str) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: owner,
        uID: icon_id,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
        uCallbackMessage: CALLBACK,
        hIcon: hicon,
        ..Default::default()
    };
    let units: Vec<u16> = tip.encode_utf16().take(data.szTip.len() - 1).collect();
    data.szTip[..units.len()].copy_from_slice(&units);
    data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    data
}

/// The icon to show for `item`: its own (owned, in `slot`) or the stock
/// application icon.
fn shell_icon(shared: &Shared, item: &NativeStatusItem, slot: &mut HICON) -> HICON {
    if !slot.0.is_null() {
        // SAFETY: an icon we created and no longer hand out.
        unsafe {
            let _ = DestroyIcon(*slot);
        }
        *slot = HICON::default();
    }
    if let Some(icon) = item.icon {
        *slot = render_icon(shared, icon);
    }
    if slot.0.is_null() {
        // SAFETY: a stock icon (shared; never destroyed).
        unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default()
    } else {
        *slot
    }
}

/// Hand an item to the shell: add it (with version 4) or modify it.
fn submit(owner: HWND, entry: &mut TrayItem, hicon: HICON) -> bool {
    let data = notify_data(owner, entry.icon_id, hicon, &tip_text(&entry.item));
    // SAFETY: data is fully initialized for the calls.
    unsafe {
        if entry.added && Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() {
            return true;
        }
        if Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
            entry.added = true;
            return true;
        }
    }
    entry.added = false;
    false
}

// ---------------------------------------------------------------------------
// Mutations
// ---------------------------------------------------------------------------

/// `SetStatusItem`: show, update or (`None`) remove item `id`.
pub(super) fn set_status_item(
    shared: &Rc<Shared>,
    id: StatusItemId,
    item: Option<NativeStatusItem>,
) {
    match item {
        Some(item) => {
            let Some(owner) = owner(shared) else {
                return;
            };
            let mut tray = shared.appliance.tray.borrow_mut();
            let icon_id = match tray.items.get(&id) {
                Some(existing) => existing.icon_id,
                None => {
                    tray.next_icon += 1;
                    tray.next_icon
                }
            };
            let mut entry = tray.items.remove(&id).unwrap_or(TrayItem {
                icon_id,
                item: NativeStatusItem::default(),
                hicon: HICON::default(),
                added: false,
            });
            entry.item = item;
            let mut slot = entry.hicon;
            let hicon = shell_icon(shared, &entry.item, &mut slot);
            entry.hicon = slot;
            if !submit(owner, &mut entry, hicon) {
                eprintln!(
                    "aluminium-windows: the notification area refused status item {}",
                    id.0
                );
            }
            tray.items.insert(id, entry);
        }
        None => {
            let removed = shared.appliance.tray.borrow_mut().items.remove(&id);
            if let Some(entry) = removed {
                remove_icon(shared, &entry);
            }
            drawn_menu::end_status(shared, id);
            if shared.appliance.tray.borrow().menu_open == Some(id) {
                // SAFETY: ends this thread's menu loop.
                unsafe {
                    let _ = EndMenu();
                }
            }
        }
    }
}

fn remove_icon(shared: &Shared, entry: &TrayItem) {
    let owner = shared.appliance.tray.borrow().owner;
    if entry.added && !owner.0.is_null() {
        let data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: owner,
            uID: entry.icon_id,
            ..Default::default()
        };
        // SAFETY: data identifies one of our icons.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        }
    }
}

/// Explorer restarted: add every icon again.
fn readd_all(shared: &Rc<Shared>) {
    let mut tray = shared.appliance.tray.borrow_mut();
    let owner = tray.owner;
    for entry in tray.items.values_mut() {
        entry.added = false;
        let mut slot = entry.hicon;
        let item = entry.item.clone();
        let hicon = shell_icon(shared, &item, &mut slot);
        entry.hicon = slot;
        submit(owner, entry, hicon);
    }
}

/// The taskbar's light or dark setting may have changed: redraw the
/// icons in the right ink.
fn refresh_icons(shared: &Rc<Shared>) {
    let mut tray = shared.appliance.tray.borrow_mut();
    let owner = tray.owner;
    for entry in tray.items.values_mut() {
        if entry.item.icon.is_none() {
            continue;
        }
        let mut slot = entry.hicon;
        let item = entry.item.clone();
        let hicon = shell_icon(shared, &item, &mut slot);
        entry.hicon = slot;
        submit(owner, entry, hicon);
    }
}

/// The session ends: remove its icons and its owner window.
pub(super) fn remove_all(shared: &Shared) {
    let items = std::mem::take(&mut shared.appliance.tray.borrow_mut().items);
    for entry in items.values() {
        remove_icon(shared, entry);
    }
    drop(items);
    let owner = std::mem::take(&mut shared.appliance.tray.borrow_mut().owner);
    if !owner.0.is_null() {
        // SAFETY: our own hidden window on this thread.
        unsafe {
            let _ = DestroyWindow(owner);
        }
    }
}

/// `SetMenuItemState` for an item of a status menu: the stored menu is
/// updated, so the next time it opens the item shows its new state. (A
/// status menu is built afresh at each opening; one open now stays as the
/// user sees it, while its loop goes on delivering the core's work.)
pub(super) fn set_item_state(
    shared: &Shared,
    item: MenuItemId,
    enabled: bool,
    checked: Option<bool>,
) {
    let mut tray = shared.appliance.tray.borrow_mut();
    for entry in tray.items.values_mut() {
        if let Some(menu) = entry.item.menu.as_mut() {
            if menu_logic::set_item_state(std::slice::from_mut(menu), item, enabled, checked) {
                return;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Clicks and menus
// ---------------------------------------------------------------------------

/// Icon `icon_id` was clicked with `button` at `at` (screen pixels; the
/// cursor when `None`).
fn clicked(
    shared: &Rc<Shared>,
    icon_id: u32,
    button: PointerButton,
    at: Option<POINT>,
    keyboard: bool,
) {
    // The drawn menu goes, as an outside press closes a native one, and
    // then the click is as any other. (The app hears it closed, and may
    // change the item.)
    if !shared.dispatching.get() {
        drawn_menu::dismiss(shared);
    }
    let (owner, found) = {
        let tray = shared.appliance.tray.borrow();
        let found = tray
            .items
            .iter()
            .find(|(_, e)| e.icon_id == icon_id)
            .map(|(id, e)| (*id, e.item.menu.clone()));
        (tray.owner, found)
    };
    let Some((id, menu)) = found else {
        return;
    };
    if shared.dispatching.get() || shared.appliance.tray.borrow().menu_open.is_some() {
        // The core is mid-event (a nested loop delivered this) or a menu
        // is up: take the click once the loop is back.
        let code = match button {
            PointerButton::Secondary => 1,
            PointerButton::Middle => 2,
            _ => 0,
        };
        // SAFETY: posting to our own live window.
        unsafe {
            let _ = PostMessageW(
                Some(owner),
                DEFERRED_CLICK,
                WPARAM(icon_id as usize),
                LPARAM(code),
            );
        }
        return;
    }
    match menu {
        Some(menu) if button != PointerButton::Middle => {
            show_menu(shared, owner, id, menu, at, keyboard)
        }
        Some(_) => {}
        None => dispatch_event(shared, Event::StatusItemClicked { id, button }),
    }
}

fn show_menu(
    shared: &Rc<Shared>,
    owner: HWND,
    id: StatusItemId,
    menu: NativeMenu,
    at: Option<POINT>,
    keyboard: bool,
) {
    // The core keeps the commands of the menu on screen, however often the
    // menu's own loop delivers a new one.
    if let Some(item) = menu.items().first().map(|item| item.id) {
        dispatch_event(shared, Event::StatusMenuShown { id, item });
        if shared.quit.get() {
            return;
        }
    }
    let at = at.unwrap_or_else(|| {
        let mut p = POINT::default();
        // SAFETY: p is valid for writes.
        let _ = unsafe { GetCursorPos(&mut p) };
        p
    });
    if menu.presentation == MenuPresentation::Drawn {
        let answer = {
            let mut tray = shared.appliance.tray.borrow_mut();
            tray.menu_open = Some(id);
            tray.menus_opened += 1;
            tray.responses.as_mut().map(|a| a.pop_front().flatten())
        };
        let picks = |path: Vec<String>| path.into_iter().map(MenuPick::Title).collect();
        return drawn_menu::open(
            shared,
            drawn_menu::Request {
                purpose: drawn_menu::Purpose::Status(id),
                menu: menu_logic::for_windows(&menu),
                owner,
                anchor: Anchor::Point(at.x, at.y),
                keyboard,
                answer: answer.map(|path| path.map(picks)),
            },
        );
    }
    let mut commands = CommandIds::starting_at(STATUS_FIRST_COMMAND);
    // SAFETY: plain menu creation; destroyed below.
    let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    super::menus::fill(hmenu, &menu, &mut commands);
    {
        let mut tray = shared.appliance.tray.borrow_mut();
        tray.menu_open = Some(id);
        tray.menus_opened += 1;
        if let Some(answers) = tray.responses.as_mut() {
            // A test driver answers from another thread while the menu
            // runs its modal loop on this one.
            let response = answers.pop_front().flatten();
            super::driver::answer_context_menu(response);
        }
    }
    // SAFETY: the menu loop runs on this thread; the owner must be in the
    // foreground for the menu to close on an outside click
    // (TrackPopupMenu's documented requirement), and the WM_NULL after it
    // lets the next click be seen.
    let command = unsafe {
        let _ = SetForegroundWindow(owner);
        let command = TrackPopupMenuEx(
            hmenu,
            (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
            at.x,
            at.y,
            owner,
            None,
        );
        let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(hmenu);
        command.0
    };
    let still_there = {
        let mut tray = shared.appliance.tray.borrow_mut();
        tray.menu_open = None;
        tray.items.contains_key(&id)
    };
    if !still_there {
        // Removed while its menu was open: its commands went with it.
        return;
    }
    let chosen = u16::try_from(command)
        .ok()
        .and_then(|c| commands.item(c))
        .and_then(|item| menu_logic::find_item(std::slice::from_ref(&menu), item).cloned());
    if let Some(item) = chosen {
        // The status menu belongs to no window.
        super::menus::choose(shared, &item, None);
    }
}

/// The menu of item `id` that the backend drew ended.
pub(super) fn menu_ended(shared: &Rc<Shared>, id: StatusItemId, end: End) {
    let still_there = {
        let mut tray = shared.appliance.tray.borrow_mut();
        tray.menu_open = None;
        tray.items.contains_key(&id)
    };
    // Removed while its menu was open: its commands went with it.
    if let (true, End::Chosen(item)) = (still_there, end) {
        super::menus::choose(shared, &item, None);
    }
}

// ---------------------------------------------------------------------------
// Test driver access
// ---------------------------------------------------------------------------

/// The ids of the items shown, ascending.
pub(super) fn ids(shared: &Shared) -> Vec<StatusItemId> {
    shared
        .appliance
        .tray
        .borrow()
        .items
        .keys()
        .copied()
        .collect()
}

/// What the driver reads back of item `id`: the tooltip handed to the
/// shell, whether it has its own icon, and whether the shell still has
/// the icon (a no-change `NIM_MODIFY` succeeds only for a live icon).
pub(super) fn readback(shared: &Shared, id: StatusItemId) -> Option<(String, bool, bool)> {
    let tray = shared.appliance.tray.borrow();
    let entry = tray.items.get(&id)?;
    let tip = tip_text(&entry.item);
    let hicon = if entry.hicon.0.is_null() {
        // SAFETY: a stock icon.
        unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default()
    } else {
        entry.hicon
    };
    let data = notify_data(tray.owner, entry.icon_id, hicon, &tip);
    // SAFETY: data identifies one of our icons, unchanged.
    let live = entry.added && unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.as_bool();
    Some((tip, !entry.hicon.0.is_null(), live))
}

/// The titles of item `id`'s stored menu: the one its next opening shows.
#[cfg(test)]
pub(super) fn menu_titles(shared: &Shared, id: StatusItemId) -> Vec<String> {
    let tray = shared.appliance.tray.borrow();
    let menu = tray.items.get(&id).and_then(|e| e.item.menu.as_ref());
    menu.map(|m| m.items().iter().map(|item| item.title.clone()).collect())
        .unwrap_or_default()
}

/// Whether the item titled `title` of status item `id`'s stored menu is
/// enabled, for this crate's tests.
#[cfg(test)]
pub(super) fn menu_item_enabled(shared: &Shared, id: StatusItemId, title: &str) -> Option<bool> {
    let tray = shared.appliance.tray.borrow();
    let menu = tray.items.get(&id)?.item.menu.as_ref()?;
    let item = menu.items().into_iter().find(|item| item.title == title)?;
    Some(item.enabled)
}

/// Whether the shell has icon `icon_id` of `owner` (a no-change
/// `NIM_MODIFY` succeeds only for a live icon), for the test driver to
/// check icons are removed with their session.
#[cfg(test)]
pub(super) fn shell_has_icon(owner: HWND, icon_id: u32) -> bool {
    let data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: owner,
        uID: icon_id,
        ..Default::default()
    };
    // SAFETY: data is fully initialized and changes nothing.
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.as_bool()
}

/// The owner window and the shell id of item `id`, to post the shell's
/// callback message as a click on the icon would.
pub(super) fn callback_target(shared: &Shared, id: StatusItemId) -> Option<(HWND, u32, u32)> {
    let tray = shared.appliance.tray.borrow();
    tray.items
        .get(&id)
        .map(|e| (tray.owner, e.icon_id, CALLBACK))
}

// ---------------------------------------------------------------------------
// A status item's popover window (`WindowPlacement::StatusItem`)
// ---------------------------------------------------------------------------

/// Place a status item's popover window `hwnd` at item `id`'s tray icon
/// (`logic::status_popover_origin`), once: `Centered` where the shell does
/// not say where the icon is (removed, never added, or in a shell without
/// a notification area).
pub(super) fn place_popover(shared: &Rc<Shared>, hwnd: HWND, id: StatusItemId) {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::Shell::{Shell_NotifyIconGetRect, NOTIFYICONIDENTIFIER};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    };
    let icon = {
        let tray = shared.appliance.tray.borrow();
        tray.items
            .get(&id)
            .filter(|item| item.added)
            .map(|item| (tray.owner, item.icon_id))
    };
    let at = icon.and_then(|(owner, uid)| {
        let identifier = NOTIFYICONIDENTIFIER {
            cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: owner,
            uID: uid,
            ..Default::default()
        };
        // SAFETY: a local identifier of the right size, for our own icon.
        let rect = unsafe { Shell_NotifyIconGetRect(&identifier) }.ok()?;
        (rect.right > rect.left).then_some(rect)
    });
    let Some(icon) = at else {
        super::dispatch::place_window(
            hwnd,
            aluminium_core::protocol::WindowPlacement::Centered,
            HWND::default(),
        );
        return;
    };
    // SAFETY: plain queries on a live window and a monitor; every out
    // pointer is a local of the right size.
    unsafe {
        let monitor = MonitorFromRect(&icon, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return;
        }
        let mut window = RECT::default();
        let _ = GetWindowRect(hwnd, &mut window);
        // The frame the user sees: the extended bounds, without the
        // invisible resize borders.
        let mut visible = window;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut visible as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_err()
            || visible.right <= visible.left
        {
            visible = window;
        }
        let rect = |r: RECT| (r.left, r.top, r.right, r.bottom);
        let (x, y) = crate::logic::status_popover_origin(
            rect(icon),
            (visible.right - visible.left, visible.bottom - visible.top),
            rect(info.rcMonitor),
            rect(info.rcWork),
        );
        let _ = SetWindowPos(
            hwnd,
            None,
            x - (visible.left - window.left),
            y - (visible.top - window.top),
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Posted to a status item's popover window when it loses activation, so
/// the close request goes once the current work is done.
pub(super) fn popover_deactivated_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    // SAFETY: a static NUL-terminated name.
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("Aluminium.StatusPopoverDeactivated")) })
}

/// `WM_ACTIVATE` with `WA_INACTIVE` on window `hwnd`: a status item's
/// popover asks to close (the core closes it when its dismissal takes a
/// click outside), from the loop.
pub(super) fn window_deactivated(shared: &Shared, hwnd: HWND) {
    let popover = shared.state.borrow().shell.windows.values().any(|w| {
        w.hwnd == hwnd
            && matches!(
                w.placement.0,
                aluminium_core::protocol::WindowPlacement::StatusItem { .. }
            )
    });
    let message = popover_deactivated_message();
    if popover && message != 0 {
        // SAFETY: a post to a live window of this thread.
        unsafe {
            let _ = PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(0));
        }
    }
}

/// The posted message: still open and still not active, it asks to close.
pub(super) fn on_popover_deactivated(shared: &Rc<Shared>, hwnd: HWND) {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let id = shared
        .state
        .borrow()
        .shell
        .window_ids
        .get(&super::util::key(hwnd))
        .copied();
    // Active again by now (a bounce), it stays. Another window of the app
    // (this thread's active window) or of another app (the foreground
    // one) has the keyboard: it goes.
    // SAFETY: plain queries.
    let active = unsafe { GetActiveWindow() == hwnd && GetForegroundWindow() == hwnd };
    if let (Some(window), false) = (id, active) {
        dispatch_event(shared, Event::WindowCloseRequested { window });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tip_names_the_item_by_its_title_then_its_tooltip() {
        let mut item = NativeStatusItem::new("Appliance");
        assert_eq!(tip_text(&item), "Appliance");
        item.tooltip = "2 jobs running".into();
        assert_eq!(tip_text(&item), "Appliance\n2 jobs running");
        item.title.clear();
        assert_eq!(tip_text(&item), "2 jobs running");
        item.title = "2 jobs running".into();
        assert_eq!(tip_text(&item), "2 jobs running");
    }

    #[test]
    fn a_long_tip_is_cut_to_the_shells_buffer() {
        let item = NativeStatusItem::new("x".repeat(300));
        let data = notify_data(HWND::default(), 1, HICON::default(), &tip_text(&item));
        assert_eq!(data.szTip[126], u16::from(b'x'));
        assert_eq!(data.szTip[127], 0);
    }
}
