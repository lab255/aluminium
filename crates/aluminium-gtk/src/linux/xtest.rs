//! Real pointer and keyboard input for the test driver on X11, so a driver
//! click or key press is delivered by GTK itself, as a user's is: picked at
//! the pointer (or sent to the focus window), run through the capture,
//! target and bubble phases, and subject to grabs, sensitivity and each
//! controller's propagation phase.
//!
//! The input comes from the X server's XTEST extension. libX11 is opened at
//! run time, so the backend links neither X11 nor libXtst (which is often
//! not installed): the one XTEST request needed, FakeInput, is written
//! with libX11's own request buffer (`_XGetRequest`).

use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CStr, CString};

extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

const RTLD_NOW: c_int = 2;
/// `X_XTestFakeInput`, the XTEST minor opcode.
const FAKE_INPUT: u8 = 2;
/// Core event types, as FakeInput takes them.
const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;
const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;
/// `sz_xXTestFakeInputReq`: the request header and one core event.
const FAKE_INPUT_LEN: usize = 36;

type XDisplay = c_void;

type OpenDisplay = unsafe extern "C" fn(*const c_char) -> *mut XDisplay;
type CloseDisplay = unsafe extern "C" fn(*mut XDisplay) -> c_int;
type DefaultRootWindow = unsafe extern "C" fn(*mut XDisplay) -> c_ulong;
type QueryExtension =
    unsafe extern "C" fn(*mut XDisplay, *const c_char, *mut c_int, *mut c_int, *mut c_int) -> c_int;
type WarpPointer = unsafe extern "C" fn(
    *mut XDisplay,
    c_ulong,
    c_ulong,
    c_int,
    c_int,
    c_uint,
    c_uint,
    c_int,
    c_int,
) -> c_int;
type Sync = unsafe extern "C" fn(*mut XDisplay, c_int) -> c_int;
type SetInputFocus = unsafe extern "C" fn(*mut XDisplay, c_ulong, c_int, c_ulong) -> c_int;
type RaiseWindow = unsafe extern "C" fn(*mut XDisplay, c_ulong) -> c_int;
type MoveWindow = unsafe extern "C" fn(*mut XDisplay, c_ulong, c_int, c_int) -> c_int;
type ResizeWindow = unsafe extern "C" fn(*mut XDisplay, c_ulong, c_uint, c_uint) -> c_int;
type GetRequest = unsafe extern "C" fn(*mut XDisplay, u8, usize) -> *mut u8;
type KeysymToKeycode = unsafe extern "C" fn(*mut XDisplay, c_ulong) -> u8;
type QueryPointer = unsafe extern "C" fn(
    *mut XDisplay,
    c_ulong,
    *mut c_ulong,
    *mut c_ulong,
    *mut c_int,
    *mut c_int,
    *mut c_int,
    *mut c_int,
    *mut c_uint,
) -> c_int;

/// The libX11 entry points used.
struct Xlib {
    open_display: OpenDisplay,
    close_display: CloseDisplay,
    default_root_window: DefaultRootWindow,
    query_extension: QueryExtension,
    warp_pointer: WarpPointer,
    sync: Sync,
    get_request: GetRequest,
    keysym_to_keycode: KeysymToKeycode,
    query_pointer: QueryPointer,
    set_input_focus: SetInputFocus,
    raise_window: RaiseWindow,
    move_window: MoveWindow,
    resize_window: ResizeWindow,
}

/// The function `name` in `lib`, as the function pointer type `F`.
///
/// # Safety
/// `F` must be the symbol's real signature.
pub(super) unsafe fn symbol<F: Copy>(lib: *mut c_void, name: &CStr) -> Option<F> {
    assert_eq!(size_of::<F>(), size_of::<*mut c_void>());
    // SAFETY: a valid handle and a NUL-terminated name.
    let ptr = unsafe { dlsym(lib, name.as_ptr()) };
    // SAFETY: a non-null symbol of type `F`, per the caller.
    (!ptr.is_null()).then(|| unsafe { std::mem::transmute_copy::<*mut c_void, F>(&ptr) })
}

impl Xlib {
    fn load() -> Option<Self> {
        // SAFETY: each symbol is read as its documented libX11 signature.
        unsafe {
            let lib = dlopen(c"libX11.so.6".as_ptr(), RTLD_NOW);
            if lib.is_null() {
                return None;
            }
            Some(Self {
                open_display: symbol(lib, c"XOpenDisplay")?,
                close_display: symbol(lib, c"XCloseDisplay")?,
                default_root_window: symbol(lib, c"XDefaultRootWindow")?,
                query_extension: symbol(lib, c"XQueryExtension")?,
                warp_pointer: symbol(lib, c"XWarpPointer")?,
                sync: symbol(lib, c"XSync")?,
                get_request: symbol(lib, c"_XGetRequest")?,
                keysym_to_keycode: symbol(lib, c"XKeysymToKeycode")?,
                query_pointer: symbol(lib, c"XQueryPointer")?,
                set_input_focus: symbol(lib, c"XSetInputFocus")?,
                raise_window: symbol(lib, c"XRaiseWindow")?,
                move_window: symbol(lib, c"XMoveWindow")?,
                resize_window: symbol(lib, c"XResizeWindow")?,
            })
        }
    }
}

/// A private connection to an X server with XTEST, driving its pointer.
/// Used from one thread only (the GTK thread), so Xlib's display lock is
/// never contended.
pub(super) struct Pointer {
    xlib: Xlib,
    display: *mut XDisplay,
    root: c_ulong,
    xtest: u8,
}

impl Pointer {
    /// Connect to the X display named `name` (as GDK reports it); `None`
    /// without libX11, a connection, or XTEST.
    pub(super) fn open(name: &str) -> Option<Self> {
        let xlib = Xlib::load()?;
        let name = CString::new(name).ok()?;
        // SAFETY: calls into libX11 with a valid display for its lifetime.
        unsafe {
            let display = (xlib.open_display)(name.as_ptr());
            if display.is_null() {
                return None;
            }
            let (mut opcode, mut event, mut error) = (0, 0, 0);
            let found = (xlib.query_extension)(
                display,
                c"XTEST".as_ptr(),
                &mut opcode,
                &mut event,
                &mut error,
            );
            let Ok(xtest) = u8::try_from(opcode) else {
                (xlib.close_display)(display);
                return None;
            };
            if found == 0 {
                (xlib.close_display)(display);
                return None;
            }
            let root = (xlib.default_root_window)(display);
            Some(Self {
                xlib,
                display,
                root,
                xtest,
            })
        }
    }

    /// Move the pointer to `(x, y)` on the root window, in device pixels.
    pub(super) fn move_to(&self, x: i32, y: i32) {
        // SAFETY: a valid display; `root` belongs to it.
        unsafe {
            (self.xlib.warp_pointer)(self.display, 0, self.root, 0, 0, 0, 0, x, y);
            (self.xlib.sync)(self.display, 0);
        }
    }

    /// Where the pointer is on the root window, in device pixels.
    pub(super) fn position(&self) -> Option<(i32, i32)> {
        let (mut root, mut child) = (0, 0);
        let (mut x, mut y, mut wx, mut wy, mut mask) = (0, 0, 0, 0, 0);
        // SAFETY: a valid display and root window; every out-pointer is a
        // live local.
        let on_screen = unsafe {
            (self.xlib.query_pointer)(
                self.display,
                self.root,
                &mut root,
                &mut child,
                &mut x,
                &mut y,
                &mut wx,
                &mut wy,
                &mut mask,
            )
        };
        (on_screen != 0).then_some((x, y))
    }

    /// Move the pointer by `(dx, dy)` device pixels.
    pub(super) fn move_by(&self, dx: i32, dy: i32) {
        // SAFETY: a valid display; `None` windows make the warp relative.
        unsafe {
            (self.xlib.warp_pointer)(self.display, 0, 0, 0, 0, 0, 0, dx, dy);
            (self.xlib.sync)(self.display, 0);
        }
    }

    /// Press or release `button`, as the device would, and wait until the
    /// server has processed it.
    pub(super) fn button(&self, button: u8, pressed: bool) {
        self.fake(
            if pressed {
                BUTTON_PRESS
            } else {
                BUTTON_RELEASE
            },
            button,
        );
    }

    /// Raise X window `window` and give it the input focus, as a window
    /// manager does when the user activates it: the server sends FocusOut
    /// to the old focus window and FocusIn to this one.
    pub(super) fn activate(&self, window: c_ulong) {
        /// `RevertToParent`.
        const REVERT_TO_PARENT: c_int = 2;
        // SAFETY: a valid display; an unknown window only makes the server
        // send an error, which Xlib reports without aborting the request.
        unsafe {
            (self.xlib.raise_window)(self.display, window);
            // `CurrentTime`: the server's time, never older than its last
            // focus change.
            (self.xlib.set_input_focus)(self.display, window, REVERT_TO_PARENT, 0);
            (self.xlib.sync)(self.display, 0);
        }
    }

    /// Resize X window `window`, frame included, as a window manager that
    /// minds no minimum size (a tiling one) would.
    pub(super) fn resize_window(&self, window: c_ulong, width: u32, height: u32) {
        // SAFETY: a valid display; an unknown window only makes the server
        // send an error, which Xlib reports without aborting the request.
        unsafe {
            (self.xlib.resize_window)(self.display, window, width, height);
            (self.xlib.sync)(self.display, 0);
        }
    }

    /// Move X window `window` to `(x, y)` on the root window, as a window
    /// manager (or the user dragging it) would.
    pub(super) fn move_window(&self, window: c_ulong, x: i32, y: i32) {
        // SAFETY: a valid display; an unknown window only makes the server
        // send an error, which Xlib reports without aborting the request.
        unsafe {
            (self.xlib.move_window)(self.display, window, x, y);
            (self.xlib.sync)(self.display, 0);
        }
    }

    /// The keycode the server's keymap gives `keysym`, if any.
    pub(super) fn keycode(&self, keysym: u32) -> Option<u8> {
        // SAFETY: a valid display.
        let code = unsafe { (self.xlib.keysym_to_keycode)(self.display, c_ulong::from(keysym)) };
        (code != 0).then_some(code)
    }

    /// Press or release the key with `keycode`, as the keyboard would. The
    /// server sends the event to the focus window (the window under the
    /// pointer, without a window manager).
    pub(super) fn key(&self, keycode: u8, pressed: bool) {
        self.fake(if pressed { KEY_PRESS } else { KEY_RELEASE }, keycode);
    }

    /// One XTEST FakeInput request for a core device event.
    fn fake(&self, event: u8, detail: u8) {
        // SAFETY: `_XGetRequest` reserves FAKE_INPUT_LEN bytes in the
        // display's buffer and fills in the 4-byte header (major opcode,
        // length); the rest is written here before the next Xlib call.
        unsafe {
            let req = (self.xlib.get_request)(self.display, self.xtest, FAKE_INPUT_LEN);
            if req.is_null() {
                return;
            }
            let req = std::slice::from_raw_parts_mut(req, FAKE_INPUT_LEN);
            req[4..].fill(0);
            req[1] = FAKE_INPUT;
            req[4] = event;
            req[5] = detail;
            // time 0: no delay; root, coordinates and device unused for a
            // core button event.
            (self.xlib.sync)(self.display, 0);
        }
    }
}

/// The X window of a GTK surface on X11 (`gdk_x11_surface_get_xid`, looked
/// up in the running process so the backend does not link GDK's X11 API).
pub(super) fn xid(surface: &gtk4::gdk::Surface) -> Option<c_ulong> {
    use gtk4::glib::translate::ToGlibPtr;
    type GetXid = unsafe extern "C" fn(*mut c_void) -> c_ulong;
    // SAFETY: `RTLD_DEFAULT` (null) searches the loaded libraries; the
    // symbol has this signature, and `surface` is a live GdkSurface.
    unsafe {
        let get: GetXid = symbol(std::ptr::null_mut(), c"gdk_x11_surface_get_xid")?;
        let ptr: *mut gtk4::gdk::ffi::GdkSurface = surface.to_glib_none().0;
        let id = get(ptr.cast());
        (id != 0).then_some(id)
    }
}

/// The X server's current time (`gdk_x11_get_server_time`, looked up as in
/// [`xid`]); `None` for a surface that is not on X11.
pub(super) fn server_time(surface: &gtk4::gdk::Surface) -> Option<u32> {
    use gtk4::glib::translate::ToGlibPtr;
    use gtk4::prelude::*;
    type GetTime = unsafe extern "C" fn(*mut c_void) -> u32;
    if surface.display().type_().name() != "GdkX11Display" {
        return None;
    }
    // SAFETY: as in `xid`; the surface belongs to an X11 display.
    unsafe {
        let get: GetTime = symbol(std::ptr::null_mut(), c"gdk_x11_get_server_time")?;
        let ptr: *mut gtk4::gdk::ffi::GdkSurface = surface.to_glib_none().0;
        Some(get(ptr.cast()))
    }
}

/// Date the last user interaction with `surface`'s window
/// (`gdk_x11_surface_set_user_time`: `_NET_WM_USER_TIME`); 0 asks the
/// window manager not to focus it when it maps. Nothing off X11.
pub(super) fn set_user_time(surface: &gtk4::gdk::Surface, time: u32) {
    use gtk4::glib::translate::ToGlibPtr;
    use gtk4::prelude::*;
    type SetTime = unsafe extern "C" fn(*mut c_void, u32);
    if surface.display().type_().name() != "GdkX11Display" {
        return;
    }
    // SAFETY: as in `server_time`.
    unsafe {
        let set: Option<SetTime> = symbol(std::ptr::null_mut(), c"gdk_x11_surface_set_user_time");
        if let Some(set) = set {
            let ptr: *mut gtk4::gdk::ffi::GdkSurface = surface.to_glib_none().0;
            set(ptr.cast(), time);
        }
    }
}

/// The time [`set_user_time`] left on `surface`'s window, as the window
/// manager reads it; `None` without one, or off X11.
pub(super) fn user_time(surface: &gtk4::gdk::Surface) -> Option<u32> {
    type Intern = unsafe extern "C" fn(*mut XDisplay, *const c_char, c_int) -> c_ulong;
    type GetProperty = unsafe extern "C" fn(
        *mut XDisplay,
        c_ulong,
        c_ulong,
        c_long,
        c_long,
        c_int,
        c_ulong,
        *mut c_ulong,
        *mut c_int,
        *mut c_ulong,
        *mut c_ulong,
        *mut *mut c_ulong,
    ) -> c_int;
    type Free = unsafe extern "C" fn(*mut c_void) -> c_int;
    let window = xid(surface)?;
    let xlib = Xlib::load()?;
    // SAFETY: documented libX11 signatures, a connection of our own closed
    // at the end, and a live window of this process; a CARDINAL property
    // comes back as an array of longs.
    unsafe {
        let intern: Intern = symbol(std::ptr::null_mut(), c"XInternAtom")?;
        let get: GetProperty = symbol(std::ptr::null_mut(), c"XGetWindowProperty")?;
        let free: Free = symbol(std::ptr::null_mut(), c"XFree")?;
        let display = (xlib.open_display)(std::ptr::null());
        if display.is_null() {
            return None;
        }
        let atom = intern(display, c"_NET_WM_USER_TIME".as_ptr(), 0);
        let (mut kind, mut format, mut items, mut after) = (0, 0, 0, 0);
        let mut data: *mut c_ulong = std::ptr::null_mut();
        // 6: XA_CARDINAL.
        let status = get(
            display,
            window,
            atom,
            0,
            1,
            0,
            6,
            &mut kind,
            &mut format,
            &mut items,
            &mut after,
            &mut data,
        );
        let time = (status == 0 && items == 1 && !data.is_null()).then(|| *data as u32);
        if !data.is_null() {
            free(data.cast());
        }
        (xlib.close_display)(display);
        time
    }
}

/// Move `surface`'s X window so its top-left corner is at `(x, y)` on the
/// root window, in device pixels, on a connection of our own. Nothing off
/// X11. Without a window manager (Xvfb) the window goes there; with one,
/// the window manager is asked, as for any client's move.
pub(super) fn move_window(surface: &gtk4::gdk::Surface, (x, y): (i32, i32)) -> bool {
    use gtk4::prelude::*;
    if surface.display().type_().name() != "GdkX11Display" {
        return false;
    }
    let Some(window) = xid(surface) else {
        return false;
    };
    let Some(xlib) = Xlib::load() else {
        return false;
    };
    let Ok(name) = CString::new(surface.display().name().as_str()) else {
        return false;
    };
    // SAFETY: documented libX11 signatures, a connection of our own closed
    // at the end, and a live window of this process.
    unsafe {
        let display = (xlib.open_display)(name.as_ptr());
        if display.is_null() {
            return false;
        }
        (xlib.move_window)(display, window, x, y);
        (xlib.sync)(display, 0);
        (xlib.close_display)(display);
    }
    true
}

/// Where `surface`'s X window's top-left corner is on the root window, in
/// device pixels; `None` off X11.
pub(crate) fn window_origin(surface: &gtk4::gdk::Surface) -> Option<(i32, i32)> {
    use gtk4::prelude::*;
    type Translate = unsafe extern "C" fn(
        *mut XDisplay,
        c_ulong,
        c_ulong,
        c_int,
        c_int,
        *mut c_int,
        *mut c_int,
        *mut c_ulong,
    ) -> c_int;
    if surface.display().type_().name() != "GdkX11Display" {
        return None;
    }
    let window = xid(surface)?;
    let xlib = Xlib::load()?;
    let name = CString::new(surface.display().name().as_str()).ok()?;
    // SAFETY: as in `move_window`.
    unsafe {
        let translate: Translate = symbol(std::ptr::null_mut(), c"XTranslateCoordinates")?;
        let display = (xlib.open_display)(name.as_ptr());
        if display.is_null() {
            return None;
        }
        let root = (xlib.default_root_window)(display);
        let (mut x, mut y, mut child) = (0, 0, 0);
        let ok = translate(display, window, root, 0, 0, &mut x, &mut y, &mut child);
        (xlib.close_display)(display);
        (ok != 0).then_some((x, y))
    }
}

/// The work area of `monitor` on X11 (`gdk_x11_monitor_get_workarea`, looked
/// up as in [`xid`]): its geometry less panels, in logical pixels. `None`
/// off X11.
pub(super) fn monitor_workarea(monitor: &gtk4::gdk::Monitor) -> Option<gtk4::gdk::Rectangle> {
    use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
    use gtk4::prelude::*;
    type Workarea = unsafe extern "C" fn(*mut c_void, *mut gtk4::gdk::ffi::GdkRectangle);
    if monitor.display().type_().name() != "GdkX11Display" {
        return None;
    }
    // SAFETY: as in `xid`; the monitor belongs to an X11 display, and the
    // rectangle is filled in by the call.
    unsafe {
        let get: Workarea = symbol(std::ptr::null_mut(), c"gdk_x11_monitor_get_workarea")?;
        let ptr: *mut gtk4::gdk::ffi::GdkMonitor = monitor.to_glib_none().0;
        let mut rect = std::mem::zeroed::<gtk4::gdk::ffi::GdkRectangle>();
        get(ptr.cast(), &mut rect);
        Some(from_glib_none(&rect as *const _))
    }
}

impl Drop for Pointer {
    fn drop(&mut self) {
        // SAFETY: the display was opened by `open` and is closed once.
        unsafe {
            (self.xlib.close_display)(self.display);
        }
    }
}

/// What a window asked the window manager for (see
/// `GtkTestDriver::window_manager_requests`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WmRequest {
    /// `_NET_WM_STATE` add `_NET_WM_STATE_MAXIMIZED_*`.
    Maximize,
    /// `_NET_WM_STATE` add `_NET_WM_STATE_FULLSCREEN`.
    Fullscreen,
    /// `WM_CHANGE_STATE` to `IconicState` (`XIconifyWindow`).
    Minimize,
}

/// A connection of its own listening on the root window for the client
/// messages a window sends the window manager (as a window manager would),
/// so a test without one (Xvfb) can still see a maximise or minimise
/// being asked for.
pub(crate) struct WmWatch {
    xlib: Xlib,
    display: *mut XDisplay,
    pending: unsafe extern "C" fn(*mut XDisplay) -> c_int,
    next: unsafe extern "C" fn(*mut XDisplay, *mut c_long) -> c_int,
    atoms: [c_ulong; 6],
}

impl WmWatch {
    pub(crate) fn open(name: &str) -> Option<Self> {
        type Intern = unsafe extern "C" fn(*mut XDisplay, *const c_char, c_int) -> c_ulong;
        type Select = unsafe extern "C" fn(*mut XDisplay, c_ulong, c_long) -> c_int;
        let xlib = Xlib::load()?;
        let name = CString::new(name).ok()?;
        // SAFETY: documented libX11 signatures and a connection of our own,
        // closed on drop.
        unsafe {
            let intern: Intern = symbol(std::ptr::null_mut(), c"XInternAtom")?;
            let select: Select = symbol(std::ptr::null_mut(), c"XSelectInput")?;
            let pending = symbol(std::ptr::null_mut(), c"XPending")?;
            let next = symbol(std::ptr::null_mut(), c"XNextEvent")?;
            let display = (xlib.open_display)(name.as_ptr());
            if display.is_null() {
                return None;
            }
            let atoms = [
                c"_NET_WM_STATE",
                c"_NET_WM_STATE_MAXIMIZED_VERT",
                c"_NET_WM_STATE_MAXIMIZED_HORZ",
                c"_NET_WM_STATE_FULLSCREEN",
                c"WM_CHANGE_STATE",
                c"_NET_WM_STATE_HIDDEN",
            ]
            .map(|a| intern(display, a.as_ptr(), 0));
            // SubstructureNotifyMask: client messages sent to the root
            // for the window manager reach this connection too.
            select(display, (xlib.default_root_window)(display), 1 << 19);
            (xlib.sync)(display, 0);
            Some(Self {
                xlib,
                display,
                pending,
                next,
                atoms,
            })
        }
    }

    /// The requests made since the last call, with the X window each is
    /// for.
    pub(crate) fn drain(&self) -> Vec<(c_ulong, WmRequest)> {
        const CLIENT_MESSAGE: c_long = 33;
        const ICONIC_STATE: c_long = 3;
        let [state, max_v, max_h, full, change, _] = self.atoms.map(|a| a as c_long);
        let mut out = Vec::new();
        // SAFETY: an `XEvent` is a union of 24 longs; a ClientMessage
        // keeps its window at long 4, its type at 5 and its data at 7...
        unsafe {
            (self.xlib.sync)(self.display, 0);
            while (self.pending)(self.display) > 0 {
                let mut event = [0 as c_long; 24];
                (self.next)(self.display, event.as_mut_ptr());
                if event[0] as c_int as c_long != CLIENT_MESSAGE {
                    continue;
                }
                let (window, kind, data) = (event[4] as c_ulong, event[5], &event[7..12]);
                let request = if kind == state && data[0] == 1 {
                    if data[1] == max_v || data[1] == max_h || data[2] == max_v {
                        Some(WmRequest::Maximize)
                    } else if data[1] == full {
                        Some(WmRequest::Fullscreen)
                    } else {
                        None
                    }
                } else if kind == change && data[0] == ICONIC_STATE {
                    Some(WmRequest::Minimize)
                } else {
                    None
                };
                if let Some(request) = request {
                    out.push((window, request));
                }
            }
        }
        out
    }
}

impl Drop for WmWatch {
    fn drop(&mut self) {
        // SAFETY: opened in `open`, closed once.
        unsafe {
            (self.xlib.close_display)(self.display);
        }
    }
}
