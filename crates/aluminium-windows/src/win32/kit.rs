//! What the windows (the shell) and the widgets (the content) of a session
//! both use, and neither owns: the text's font, the window colours' brushes,
//! Direct2D, COM. It knows no widget, no event and not the core.
//!
//! Plain values, and cells that are borrowed only for the moment of their
//! use, never while Windows is called with a message.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aluminium_core::{DefaultMetrics, PlatformMetrics};

use super::palette;
use super::util::{colorref, wide};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, HBRUSH};
use windows::Win32::UI::Accessibility::IAccPropServices;
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, SetWindowTextW};

pub(super) struct Kit {
    pub(super) hinstance: HINSTANCE,
    /// UI font face name (NUL-terminated, from NONCLIENTMETRICSW).
    pub(super) face: [u16; 32],
    /// The size of the text of the title bars, toolbars, menus and alerts, and
    /// of a widget that sets none: the body font of the metrics the core has.
    /// The shell measures it, whatever content there is.
    pub(super) body_size: Cell<f32>,
    /// The DPI the text measurer measures at, shared with it: the DPI of the
    /// most recently created or rescaled window.
    pub(super) measure_dpi: Rc<Cell<u32>>,
    /// Non-zero while a programmatic `SetWindowTextW` is in flight, so the
    /// synchronous `EN_CHANGE` echo is not reported back to the core.
    pub(super) suppress: Cell<u32>,
    /// Owned brushes of the light and dark window colours and the dark
    /// control colour (`appearance.rs`).
    pub(super) light_face_brush: HBRUSH,
    pub(super) dark_face_brush: HBRUSH,
    pub(super) dark_control_brush: HBRUSH,
    /// The controls' fonts, deleted when the kit drops: any control that used
    /// them is destroyed by then. Borrowed for one lookup or one sweep.
    pub(super) fonts: RefCell<super::fonts::FontCache>,
    /// Direct2D, created on first use (`draw.rs`).
    pub(super) d2d: RefCell<Option<super::draw::D2d>>,
    /// The accessibility annotation service, created on first use
    /// (`annotate.rs`).
    pub(super) acc_props: RefCell<Option<IAccPropServices>>,
    /// COM, initialized for the session's long-lived interfaces (`wic`,
    /// `acc_props`) on first use and uninitialized after they are released
    /// when the session ends.
    pub(super) com: RefCell<Option<super::util::ComGuard>>,
}

impl Kit {
    /// `face`: the text's font. `measure_dpi`: what the text is measured at.
    pub(super) fn new(hinstance: HINSTANCE, face: [u16; 32], measure_dpi: Rc<Cell<u32>>) -> Self {
        // SAFETY: plain GDI object creation; owned by the kit.
        let brush = |color| unsafe { CreateSolidBrush(colorref(color)) };
        Kit {
            hinstance,
            face,
            body_size: Cell::new(DefaultMetrics.body_font().size),
            measure_dpi,
            suppress: Cell::new(0),
            light_face_brush: brush(palette::LIGHT_FACE),
            dark_face_brush: brush(palette::DARK_FACE),
            dark_control_brush: brush(palette::DARK_CONTROL),
            fonts: Default::default(),
            d2d: RefCell::new(None),
            acc_props: RefCell::new(None),
            com: RefCell::new(None),
        }
    }

    /// Programmatic text set with the EN_CHANGE echo suppressed.
    pub(super) fn set_text(&self, hwnd: HWND, text: &str) {
        let text_w = wide(text);
        // EDIT controls send EN_CHANGE synchronously from inside SetWindowTextW;
        // the suppress counter keeps that echo away from the core.
        self.suppress.set(self.suppress.get() + 1);
        // SAFETY: text_w is NUL-terminated and outlives the call.
        unsafe {
            let _ = SetWindowTextW(hwnd, PCWSTR(text_w.as_ptr()));
        }
        self.suppress.set(self.suppress.get() - 1);
    }

    /// Set the state of control `hwnd` for the app, which may while the user may
    /// not, and does not hear of it (`outside.rs`).
    pub(super) fn set_silently(&self, hwnd: HWND, msg: u32, wparam: usize, lparam: isize) {
        self.suppress.set(self.suppress.get() + 1);
        // SAFETY: a plain message to a live control.
        unsafe {
            SendMessageW(hwnd, msg, Some(WPARAM(wparam)), Some(LPARAM(lparam)));
        }
        self.suppress.set(self.suppress.get() - 1);
    }

    /// The backend's own selection in `EDIT` `hwnd`, behind a dialog too.
    pub(super) fn select_text(&self, hwnd: HWND, start: usize, end: usize) {
        self.suppress.set(self.suppress.get() + 1);
        // SAFETY: a plain message to a live control. EM_SETSEL raises no
        // EN_CHANGE.
        unsafe {
            let (start, end) = (WPARAM(start), LPARAM(end as isize));
            SendMessageW(hwnd, EM_SETSEL, Some(start), Some(end));
        }
        self.suppress.set(self.suppress.get() - 1);
    }
}

impl Drop for Kit {
    fn drop(&mut self) {
        for brush in [
            self.light_face_brush,
            self.dark_face_brush,
            self.dark_control_brush,
        ] {
            if !brush.0.is_null() {
                // SAFETY: owned brushes; every window that painted with
                // them is gone.
                unsafe {
                    let _ = DeleteObject(brush.into());
                }
            }
        }
    }
}
