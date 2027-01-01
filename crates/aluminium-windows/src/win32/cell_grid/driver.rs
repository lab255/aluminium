//! The test driver's hooks for cell grids: readbacks of what a grid holds
//! and drew, and input through the platform's message delivery (keys,
//! the IME's messages, the wheel, the scroll indicator, UI Automation).

use std::time::Duration;

use aluminium_core::inspect::{BackendTestDriver, CellsSnapshot, PresentedFrame};
use aluminium_core::protocol::{Event, Modifiers, WidgetId, WidgetKind};

use super::super::driver::Win32TestDriver;
use super::super::driver_shell::HOOK_SETTLE;
use super::keys::ScriptedIme;
use super::{read, with};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use windows::Win32::UI::Input::Ime::{GCS_COMPSTR, GCS_CURSORPOS, GCS_RESULTSTR};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyboardState, SetFocus, SetKeyboardState, VkKeyScanW, VIRTUAL_KEY, VK_CONTROL,
    VK_LCONTROL, VK_LSHIFT, VK_MENU, VK_PROCESSKEY, VK_RMENU, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClientRect, PostMessageW, GA_ROOT, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION,
    WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

/// How long a hook waits for what it sent to be delivered.
const SETTLE: Duration = Duration::from_millis(50);

/// A key press as the keyboard sends it: the virtual key and the keys
/// held with it (their virtual keys set in the thread's key state).
#[derive(Clone, Copy, Debug)]
pub struct VkPress {
    pub vk: u16,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// AltGr: right Alt with left Control, as Windows reports it.
    pub altgr: bool,
}

impl VkPress {
    pub fn plain(vk: u16) -> Self {
        Self {
            vk,
            shift: false,
            ctrl: false,
            alt: false,
            altgr: false,
        }
    }
}

impl Win32TestDriver {
    /// The window of cell grid `id`.
    pub fn cells_hwnd(&self, id: WidgetId) -> Result<HWND, String> {
        read(&self.session().shared, id, |g| g.hwnd)
            .ok_or_else(|| format!("{id} is not a native cell grid"))
    }

    /// Focus cell grid `id` as a click does.
    pub fn focus_cells(&mut self, id: WidgetId) -> Result<HWND, String> {
        let hwnd = self.cells_hwnd(id)?;
        // SAFETY: plain focus calls on a live window of this thread.
        unsafe {
            if GetFocus() != hwnd {
                super::super::driver_shell::activate_root(hwnd);
                let _ = SetFocus(Some(hwnd));
            }
        }
        super::super::dispatch::pump(&self.session().shared.shell.shared.clone());
        self.pump(SETTLE);
        // SAFETY: plain query.
        if unsafe { GetFocus() } != hwnd {
            return Err(format!("cell grid {id} cannot take focus"));
        }
        Ok(hwnd)
    }

    /// Type `text` into cell grid `id` as `NativeAction::SetText` types
    /// into a field: the grid takes the focus and the text is committed
    /// at once, as an IME commits it, so the program hears one
    /// `CellInput::Text`, as in the reference.
    pub fn type_cells(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        self.focus_cells(id)?;
        let shared = self.session().shared.clone();
        super::keys::commit_text(&shared, id, text);
        self.pump(SETTLE);
        Ok(())
    }

    /// Press the virtual key `press` in cell grid `id` (focusing it), as
    /// the keyboard delivers it: `WM_KEYDOWN` (`WM_SYSKEYDOWN` with Alt)
    /// and its release posted to the grid, the held keys in the thread's
    /// key state, so the message loop, the layout and `TranslateMessage`
    /// do the rest.
    pub fn press_cells_vk(&mut self, id: WidgetId, press: VkPress) -> Result<(), String> {
        let hwnd = self.focus_cells(id)?;
        post_vk(hwnd, press)?;
        self.pump(SETTLE);
        restore_keys();
        Ok(())
    }

    /// Type `text` into cell grid `id` by keys: one press per character,
    /// from the layout's own key for it (`VkKeyScanW`).
    pub fn type_cells_by_keys(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        let hwnd = self.focus_cells(id)?;
        for c in text.chars() {
            let mut units = [0u16; 2];
            let unit = c.encode_utf16(&mut units)[0];
            // SAFETY: a pure layout query.
            let scan = unsafe { VkKeyScanW(unit) };
            if scan == -1 {
                return Err(format!("the keyboard layout has no key for {c:?}"));
            }
            let (vk, shifts) = ((scan & 0xFF) as u16, (scan >> 8) as u8);
            let press = VkPress {
                vk,
                shift: shifts & 1 != 0,
                ctrl: shifts & 6 == 2,
                alt: shifts & 6 == 4,
                altgr: shifts & 6 == 6,
            };
            post_vk(hwnd, press)?;
            self.pump(SETTLE);
        }
        restore_keys();
        Ok(())
    }

    /// Stand the driver's scripted IME in for cell grid `id`'s (`true`), or
    /// give it back the system's: the grid reads the IME's strings from
    /// the script when the IME's messages come.
    pub fn script_cells_ime(&mut self, id: WidgetId, on: bool) -> Result<(), String> {
        with(&self.session().shared, id, |g| {
            g.ime.script = on.then(ScriptedIme::default);
        })
        .ok_or_else(|| format!("{id} is not a native cell grid"))
    }

    /// The scripted IME's state of cell grid `id`.
    pub fn cells_ime_script(&self, id: WidgetId) -> Result<Option<ScriptedIme>, String> {
        read(&self.session().shared, id, |g| g.ime.script.clone())
            .ok_or_else(|| format!("{id} is not a native cell grid"))
    }

    pub(super) fn edit_script(
        &self,
        id: WidgetId,
        edit: impl FnOnce(&mut ScriptedIme),
    ) -> Result<(), String> {
        with(&self.session().shared, id, |g| {
            let script = g.ime.script.get_or_insert_with(ScriptedIme::default);
            edit(script);
        })
        .ok_or_else(|| format!("{id} is not a native cell grid"))
    }

    /// A key the IME takes, as Windows delivers it: `VK_PROCESSKEY`.
    pub fn press_cells_ime_key(&mut self, id: WidgetId) -> Result<(), String> {
        self.press_cells_vk(id, VkPress::plain(VK_PROCESSKEY.0))
    }

    /// The IME marks `text` in cell grid `id`, the caret at its end: the
    /// composition starts (`WM_IME_STARTCOMPOSITION`) if it has not, then
    /// `WM_IME_COMPOSITION` with the composition string, as an IME posts
    /// them.
    pub fn compose_cells(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        let hwnd = self.focus_cells(id)?;
        if !read(&self.session().shared, id, |g| g.input).unwrap_or(false) {
            return Err(format!(
                "cell grid {id} is read-only: it takes no composition"
            ));
        }
        let composing = read(&self.session().shared, id, |g| g.ime.composing).unwrap_or(false);
        self.edit_script(id, |s| {
            s.composition = text.to_string();
            s.cursor = text.chars().count();
            s.result.clear();
        })?;
        // SAFETY: posting to a live window of this thread.
        unsafe {
            if !composing {
                let _ = PostMessageW(Some(hwnd), WM_IME_STARTCOMPOSITION, WPARAM(0), LPARAM(0));
            }
            let _ = PostMessageW(
                Some(hwnd),
                WM_IME_COMPOSITION,
                WPARAM(0),
                LPARAM((GCS_COMPSTR.0 | GCS_CURSORPOS.0) as isize),
            );
        }
        self.pump(SETTLE);
        Ok(())
    }

    /// The IME commits `text` in cell grid `id`: `WM_IME_COMPOSITION` with
    /// the result string (and an empty composition), then
    /// `WM_IME_ENDCOMPOSITION`.
    pub fn commit_cells(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        let hwnd = self.cells_hwnd(id)?;
        if read(&self.session().shared, id, |g| g.ime.marked.is_none()).unwrap_or(true) {
            return Err(format!("no composition in progress in {id}"));
        }
        self.edit_script(id, |s| {
            s.composition.clear();
            s.cursor = 0;
            s.result = text.to_string();
        })?;
        // SAFETY: posting to a live window of this thread.
        unsafe {
            let _ = PostMessageW(
                Some(hwnd),
                WM_IME_COMPOSITION,
                WPARAM(0),
                LPARAM((GCS_RESULTSTR.0 | GCS_COMPSTR.0) as isize),
            );
            let _ = PostMessageW(Some(hwnd), WM_IME_ENDCOMPOSITION, WPARAM(0), LPARAM(0));
        }
        self.pump(SETTLE);
        Ok(())
    }

    /// The IME cancels the composition in cell grid `id` (the user's
    /// Escape): an empty composition string, then the end.
    pub fn cancel_cells(&mut self, id: WidgetId) -> Result<(), String> {
        let hwnd = self.cells_hwnd(id)?;
        if read(&self.session().shared, id, |g| g.ime.marked.is_none()).unwrap_or(true) {
            return Err(format!("no composition in progress in {id}"));
        }
        self.edit_script(id, |s| {
            s.composition.clear();
            s.cursor = 0;
            s.result.clear();
        })?;
        // SAFETY: posting to a live window of this thread.
        unsafe {
            let _ = PostMessageW(
                Some(hwnd),
                WM_IME_COMPOSITION,
                WPARAM(0),
                LPARAM(GCS_COMPSTR.0 as isize),
            );
            let _ = PostMessageW(Some(hwnd), WM_IME_ENDCOMPOSITION, WPARAM(0), LPARAM(0));
        }
        self.pump(SETTLE);
        Ok(())
    }

    /// The text marked in cell grid `id`, while an IME or a dead key
    /// composes.
    pub fn cells_marked_text(&self, id: WidgetId) -> Result<Option<String>, String> {
        read(&self.session().shared, id, |g| {
            g.ime.marked.as_ref().map(|m| m.0.clone())
        })
        .ok_or_else(|| format!("{id} is not a native cell grid"))
    }

    /// How many times cell grid `id` cancelled its composition.
    pub fn cells_ime_resets(&self, id: WidgetId) -> Result<u32, String> {
        read(&self.session().shared, id, |g| g.ime.resets)
            .ok_or_else(|| format!("{id} is not a native cell grid"))
    }

    /// Where cell grid `id` put the IME's candidate window: the cell's
    /// rectangle in the grid's client pixels.
    pub fn cells_candidates(&self, id: WidgetId) -> Result<Option<RECT>, String> {
        read(&self.session().shared, id, |g| g.ime.candidates)
            .ok_or_else(|| format!("{id} is not a native cell grid"))
    }

    /// Start keeping the events cell grid `id` sends to the core, dropping
    /// any kept.
    pub fn record_cells_events(&mut self, id: WidgetId) -> Result<(), String> {
        with(&self.session().shared, id, |g| {
            g.recorded = Some(Vec::new())
        })
        .ok_or_else(|| format!("{id} is not a native cell grid"))
    }

    /// The events cell grid `id` sent since the last call.
    pub fn take_cells_events(&mut self, id: WidgetId) -> Result<Vec<Event>, String> {
        with(&self.session().shared, id, |g| {
            g.recorded.as_mut().map(std::mem::take)
        })
        .ok_or_else(|| format!("{id} is not a native cell grid"))?
        .ok_or_else(|| "not recording".into())
    }

    /// The size of cell grid `id`'s cells in device pixels (width,
    /// height, baseline).
    pub fn cells_cell_px(&self, id: WidgetId) -> Result<(i32, i32, i32), String> {
        let shared = &self.session().shared;
        let dpi = super::dpi(shared, id);
        read(shared, id, |g| g.cell_px(dpi))
            .flatten()
            .ok_or_else(|| "the grid has no metrics yet".into())
    }

    /// The line at the top edge of cell grid `id`.
    pub fn cells_scrolled_line(&self, id: WidgetId) -> Result<f64, String> {
        let (_, h, _) = self.cells_cell_px(id)?;
        read(&self.session().shared, id, |g| g.scrolled_line(h))
            .flatten()
            .ok_or_else(|| "the grid has no layout".into())
    }

    /// How many `WM_MOUSEWHEEL` messages cell grid `id` took.
    pub fn cells_wheels_seen(&self, id: WidgetId) -> Result<u64, String> {
        read(&self.session().shared, id, |g| g.wheels_seen)
            .ok_or_else(|| format!("{id} is not a native cell grid"))
    }

    /// How many key presses reached cell grid `id`'s window.
    pub fn cells_keys_seen(&self, id: WidgetId) -> Result<u64, String> {
        read(&self.session().shared, id, |g| g.keys_seen)
            .ok_or_else(|| format!("{id} is not a native cell grid"))
    }

    /// Press the primary button on cell (`column`, `row`) of cell grid `id`
    /// (its middle), move to cell `to` (the same cell if `None`) and let go,
    /// with the mouse's messages through the window under the pointer.
    pub fn drag_cells(
        &mut self,
        id: WidgetId,
        from: (u16, u16),
        to: Option<(u16, u16)>,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        let (cw, ch, _) = self.cells_cell_px(id)?;
        let shared = self.session().shared.clone();
        let top = read(&shared, id, |g| g.row_y(0, ch)).ok_or("no grid")?;
        let at = |(column, row): (u16, u16)| {
            (
                i32::from(column) * cw + cw / 2,
                (top + f64::from(row) * f64::from(ch)) as i32 + ch / 2,
            )
        };
        let hwnd = self.cells_hwnd(id)?;
        let (_, a) = self.cells_screen_point(id, Some(at(from)))?;
        let (_, b) = self.cells_screen_point(id, Some(at(to.unwrap_or(from))))?;
        // SAFETY: plain query.
        let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
        self.shell.mouse_at(root, a, WM_MOUSEMOVE, modifiers)?;
        self.shell.held_buttons |= 0x0001;
        self.shell.mouse_at(root, a, WM_LBUTTONDOWN, modifiers)?;
        if to.is_some() {
            let steps = 4;
            for i in 1..=steps {
                let p = POINT {
                    x: a.x + (b.x - a.x) * i / steps,
                    y: a.y + (b.y - a.y) * i / steps,
                };
                self.shell.mouse_at(root, p, WM_MOUSEMOVE, modifiers)?;
            }
        }
        self.shell.held_buttons &= !0x0001;
        self.shell.mouse_at(root, b, WM_LBUTTONUP, modifiers)?;
        self.pump(HOOK_SETTLE);
        Ok(())
    }

    /// Cell grid `id`'s rows drawn as at `dpi` (`rows_at`): the cell's
    /// width and height in pixels, the image's width and height, and its
    /// BGRA pixels, top row first.
    #[cfg(test)]
    pub(in super::super) fn cells_rows_at(
        &mut self,
        id: WidgetId,
        dpi: u32,
    ) -> Result<(i32, i32, i32, i32, Vec<u8>), String> {
        super::paint::rows_at(&self.session().shared, id, dpi)
            .ok_or_else(|| format!("cell grid {id} drew nothing at {dpi} dpi"))
    }

    /// The grid's centre (or `at`, client pixels) on the screen.
    fn cells_screen_point(
        &self,
        id: WidgetId,
        at: Option<(i32, i32)>,
    ) -> Result<(HWND, POINT), String> {
        let hwnd = self.cells_hwnd(id)?;
        let mut r = RECT::default();
        // SAFETY: plain queries on a live window.
        unsafe {
            GetClientRect(hwnd, &mut r).map_err(|e| e.to_string())?;
        }
        let (x, y) = at.unwrap_or((r.right / 2, r.bottom / 2));
        let mut p = POINT { x, y };
        // SAFETY: plain conversion on a live window.
        unsafe {
            let _ = ClientToScreen(hwnd, &mut p);
        }
        Ok((hwnd, p))
    }

    /// A wheel `delta` (`WHEEL_DELTA` is a notch; a precision touchpad
    /// sends smaller ones) over cell grid `id`, as Windows delivers it to
    /// the window under the pointer: posted to the top-level window with
    /// the point in screen coordinates (`to_grid`: to the grid's own
    /// window, as a focus-routed wheel arrives).
    pub fn wheel_cells(&mut self, id: WidgetId, delta: i32, to_grid: bool) -> Result<(), String> {
        let (hwnd, p) = self.cells_screen_point(id, None)?;
        // SAFETY: plain query.
        let target = if to_grid {
            hwnd
        } else {
            unsafe { GetAncestor(hwnd, GA_ROOT) }
        };
        let wparam = WPARAM(((delta as i16 as u16 as usize) << 16) & 0xFFFF_0000);
        let lparam = LPARAM(((p.y as i16 as u16 as isize) << 16) | (p.x as i16 as u16 as isize));
        // SAFETY: posting to a live window of this thread.
        unsafe {
            PostMessageW(Some(target), WM_MOUSEWHEEL, wparam, lparam).map_err(|e| e.to_string())?;
        }
        self.pump(SETTLE);
        Ok(())
    }

    /// Drag cell grid `id`'s scroll indicator by `dy` pixels from its
    /// thumb's middle, with the mouse's messages through the window under
    /// the pointer.
    pub fn drag_cells_indicator(&mut self, id: WidgetId, dy: i32) -> Result<(), String> {
        let shared = self.session().shared.clone();
        let hwnd = self.cells_hwnd(id)?;
        let dpi = super::dpi(&shared, id);
        let track = super::track(hwnd, dpi);
        let bar = read(&shared, id, |g| g.bar.thumb(g.extent(), &track))
            .flatten()
            .ok_or("the grid shows no scroll indicator: nothing to scroll")?;
        let x = (bar.x + bar.width / 2.0) as i32;
        let y = (bar.y + bar.height / 2.0) as i32;
        let (_, from) = self.cells_screen_point(id, Some((x, y)))?;
        let (_, to) = self.cells_screen_point(id, Some((x, y + dy)))?;
        // SAFETY: plain query.
        let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
        self.shell
            .mouse_at(root, from, WM_MOUSEMOVE, Modifiers::NONE)?;
        self.shell.held_buttons |= 0x0001;
        self.shell
            .mouse_at(root, from, WM_LBUTTONDOWN, Modifiers::NONE)?;
        let steps = 4;
        for i in 1..=steps {
            let p = POINT {
                x: to.x,
                y: from.y + (to.y - from.y) * i / steps,
            };
            self.shell
                .mouse_at(root, p, WM_MOUSEMOVE, Modifiers::NONE)?;
        }
        self.shell.held_buttons &= !0x0001;
        self.shell
            .mouse_at(root, to, WM_LBUTTONUP, Modifiers::NONE)?;
        self.pump(HOOK_SETTLE);
        Ok(())
    }

    /// Paint cell grid `id` as its window shows it (`WM_PRINTCLIENT` into a
    /// bitmap): width, height and BGRA pixels, top row first.
    pub fn cells_paint(&mut self, id: WidgetId) -> Result<(u32, u32, Vec<u8>), String> {
        let hwnd = self.cells_hwnd(id)?;
        let mut r = RECT::default();
        // SAFETY: plain query on a live window.
        unsafe { GetClientRect(hwnd, &mut r) }.map_err(|e| e.to_string())?;
        let (w, h) = (r.right, r.bottom);
        if w <= 0 || h <= 0 {
            return Err(format!("cell grid {id} has no size ({w} x {h})"));
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let shared = self.session().shared.clone();
        // SAFETY: a DIB section and memory DC owned here and released
        // below; the bits are read while the section lives.
        unsafe {
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| e.to_string())?;
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, bitmap.into());
            super::paint::paint(&shared, id, dc, false);
            let len = (w * h * 4) as usize;
            let pixels = std::slice::from_raw_parts(bits as *const u8, len).to_vec();
            SelectObject(dc, old);
            let _ = DeleteDC(dc);
            let _ = DeleteObject(bitmap.into());
            Ok((w as u32, h as u32, pixels))
        }
    }

    /// Whether `id` is a grid the backend shows natively.
    pub fn is_native_cells(&self, id: WidgetId) -> bool {
        let kind = self
            .session()
            .shared
            .state
            .borrow()
            .widgets
            .get(&id.0)
            .map(|w| w.kind);
        kind == Some(WidgetKind::CellGrid) && read(&self.session().shared, id, |_| ()).is_some()
    }
}

/// The readbacks behind `BackendTestDriver::cells`, `cell_text` and
/// `presented`.
pub(in super::super) fn cells(
    driver: &Win32TestDriver,
    id: WidgetId,
) -> Result<CellsSnapshot, String> {
    super::snapshot_cells(&driver.session().shared, id)
        .ok_or_else(|| format!("{id} is not a native cell grid"))
}

/// The visible text, as the driver's `cell_text` reads it: the core's
/// published visible lines, without the blank lines at the end.
pub(in super::super) fn cell_text(
    driver: &Win32TestDriver,
    id: WidgetId,
) -> Result<String, String> {
    let shared = &driver.session().shared;
    if read(shared, id, |_| ()).is_none() {
        return Err(format!("{id} is not a native cell grid"));
    }
    let text = super::a11y(shared, id).ok_or("no published text")?;
    Ok(text
        .text()
        .visible_text()
        .trim_end_matches('\n')
        .to_string())
}

pub(in super::super) fn presented(
    driver: &Win32TestDriver,
    id: WidgetId,
) -> Option<Vec<PresentedFrame>> {
    super::take_presented(&driver.session().shared, id)
}

/// Post `press` to `hwnd` with its held keys in the thread's key state
/// (restored by [`restore_keys`] once it is delivered).
fn post_vk(hwnd: HWND, press: VkPress) -> Result<(), String> {
    let mut keys = [0u8; 256];
    // SAFETY: the buffer is the documented 256 bytes.
    unsafe { GetKeyboardState(&mut keys) }.map_err(|e| e.to_string())?;
    SAVED.with(|s| {
        if s.get().is_none() {
            s.set(Some(keys));
        }
    });
    let mut set = |vk: VIRTUAL_KEY| keys[vk.0 as usize] = 0x80;
    if press.shift {
        set(VK_SHIFT);
        set(VK_LSHIFT);
    }
    if press.ctrl || press.altgr {
        set(VK_CONTROL);
        set(VK_LCONTROL);
    }
    if press.alt {
        set(VK_MENU);
        set(windows::Win32::UI::Input::KeyboardAndMouse::VK_LMENU);
    }
    if press.altgr {
        set(VK_MENU);
        set(VK_RMENU);
    }
    let sys = press.alt && !press.altgr && !press.ctrl;
    let (down, up, context) = if sys {
        (WM_SYSKEYDOWN, WM_SYSKEYUP, 1 << 29)
    } else {
        (WM_KEYDOWN, WM_KEYUP, 0)
    };
    // SAFETY: a pure layout query.
    let scan = unsafe {
        windows::Win32::UI::Input::KeyboardAndMouse::MapVirtualKeyW(
            u32::from(press.vk),
            windows::Win32::UI::Input::KeyboardAndMouse::MAPVK_VK_TO_VSC,
        )
    } as isize;
    let scan = (scan & 0xFF) << 16;
    // SAFETY: the key state buffer is 256 bytes; posting to a live window
    // of this thread.
    unsafe {
        SetKeyboardState(&keys).map_err(|e| e.to_string())?;
        let _ = PostMessageW(
            Some(hwnd),
            down,
            WPARAM(usize::from(press.vk)),
            LPARAM(1 | scan | context),
        );
        let _ = PostMessageW(
            Some(hwnd),
            up,
            WPARAM(usize::from(press.vk)),
            LPARAM((0xC000_0001u32 as isize) | scan | context),
        );
    }
    Ok(())
}

thread_local! {
    static SAVED: std::cell::Cell<Option<[u8; 256]>> = const { std::cell::Cell::new(None) };
}

fn restore_keys() {
    if let Some(keys) = SAVED.with(|s| s.take()) {
        // SAFETY: the 256-byte state saved before the presses.
        unsafe {
            let _ = SetKeyboardState(&keys);
        }
    }
}
