//! Touches for the test driver on X11. The virtual X server has no touch
//! screen, and XTEST sends none. So a finger's event is put into the queue GDK
//! reads from as the X Input extension delivers it: GDK makes its touch event
//! of it, and GTK picks the widget and runs its gestures, as for a real one.

use super::xtest::{self, symbol};
use gtk4::prelude::*;
use std::ffi::{c_char, c_double, c_int, c_uint, c_ulong, c_void};

extern "C" {
    fn calloc(count: usize, size: usize) -> *mut c_void;
}

/// What a finger does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchStep {
    Begin,
    Move,
    End,
}

const GENERIC_EVENT: c_int = 35;
/// `XITouchEmulatingPointer`.
const EMULATING_POINTER: c_int = 1 << 17;
/// The server's core pointer, and its XTEST device: what a touch comes from.
const MASTER_POINTER: c_int = 2;
const XTEST_POINTER: c_int = 4;

/// `XIButtonState`.
#[repr(C)]
struct Buttons {
    len: c_int,
    mask: *mut u8,
}

/// `XIValuatorState`.
#[repr(C)]
struct Valuators {
    len: c_int,
    mask: *mut u8,
    values: *mut c_double,
}

/// `XIDeviceEvent` (`X11/extensions/XInput2.h`).
#[repr(C)]
struct DeviceEvent {
    kind: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut c_void,
    extension: c_int,
    evtype: c_int,
    time: c_ulong,
    deviceid: c_int,
    sourceid: c_int,
    detail: c_int,
    root: c_ulong,
    event: c_ulong,
    child: c_ulong,
    root_x: c_double,
    root_y: c_double,
    event_x: c_double,
    event_y: c_double,
    flags: c_int,
    buttons: Buttons,
    valuators: Valuators,
    mods: [c_int; 4],
    group: [c_int; 4],
}

/// `XGenericEventCookie`, padded to the size of an `XEvent`.
#[repr(C)]
struct Cookie {
    kind: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut c_void,
    extension: c_int,
    evtype: c_int,
    cookie: c_uint,
    data: *mut DeviceEvent,
    rest: [c_ulong; 24],
}

type QueryExtension =
    unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_int, *mut c_int, *mut c_int) -> c_int;
type PutBackEvent = unsafe extern "C" fn(*mut c_void, *mut Cookie) -> c_int;

/// Put `step` of finger `finger` at `(x, y)` of `surface`, in points, before
/// GDK; `alone`: no other is down. `None` off X11.
pub(super) fn send(
    surface: &gtk4::gdk::Surface,
    finger: i32,
    step: TouchStep,
    (x, y): (f64, f64),
    alone: bool,
) -> Option<()> {
    use gtk4::glib::translate::ToGlibPtr;
    let window = xtest::xid(surface)?;
    let time = xtest::server_time(surface)?;
    let gdk = surface.display();
    let scale = f64::from(surface.scale_factor());
    // SAFETY: each symbol is of a library GDK's X11 backend has loaded, and
    // has the type given; the display lives as long as GDK's.
    unsafe {
        let all = std::ptr::null_mut();
        let display_of: unsafe extern "C" fn(*mut c_void) -> *mut c_void =
            symbol(all, c"gdk_x11_display_get_xdisplay")?;
        let root_of: unsafe extern "C" fn(*mut c_void) -> c_ulong =
            symbol(all, c"XDefaultRootWindow")?;
        let query: QueryExtension = symbol(all, c"XQueryExtension")?;
        let put_back: PutBackEvent = symbol(all, c"XPutBackEvent")?;
        let gdk: *mut gtk4::gdk::ffi::GdkDisplay = gdk.to_glib_none().0;
        let display = display_of(gdk.cast());
        let (mut opcode, mut event, mut error) = (0, 0, 0);
        let name = c"XInputExtension".as_ptr();
        if query(display, name, &mut opcode, &mut event, &mut error) == 0 {
            return None;
        }
        // Xlib frees the event it is given: one block, with room for the
        // (empty) button and valuator masks behind it.
        let data = calloc(1, size_of::<DeviceEvent>() + 16).cast::<DeviceEvent>();
        if data.is_null() {
            return None;
        }
        let masks = data.add(1).cast::<u8>();
        let evtype = match step {
            TouchStep::Begin => 18,
            TouchStep::Move => 19,
            TouchStep::End => 20,
        };
        data.write(DeviceEvent {
            kind: GENERIC_EVENT,
            serial: 0,
            send_event: 0,
            display,
            extension: opcode,
            evtype,
            time: time.into(),
            deviceid: MASTER_POINTER,
            sourceid: XTEST_POINTER,
            detail: finger,
            root: root_of(display),
            event: window,
            child: 0,
            root_x: x * scale,
            root_y: y * scale,
            event_x: x * scale,
            event_y: y * scale,
            flags: if alone { EMULATING_POINTER } else { 0 },
            buttons: Buttons {
                len: 4,
                mask: masks,
            },
            valuators: Valuators {
                len: 4,
                mask: masks.add(4),
                values: masks.add(8).cast(),
            },
            mods: [0; 4],
            group: [0; 4],
        });
        let mut cookie = Cookie {
            kind: GENERIC_EVENT,
            serial: 0,
            send_event: 0,
            display,
            extension: opcode,
            evtype,
            cookie: 0,
            data,
            rest: [0; 24],
        };
        put_back(display, &mut cookie);
    }
    Some(())
}
