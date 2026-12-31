//! `WidgetKind::Button` drawn as WinUI 3's `Button` (D2: Aluminium draws
//! the Windows 11 look itself, over Win32).
//!
//! The control stays a real `BUTTON`: it clicks, takes Space, is tabbed to
//! and is a button to UI Automation. comctl32's own look has one style, a
//! tighter label and, in dark, one fill for every button, so this subclass
//! paints it instead: fill, border and label by `ButtonStyle` and state,
//! from WinUI's resources (`controls/dev/CommonStyles`,
//! `Button_themeresources.xaml` and `HyperlinkButton_themeresources.xaml`),
//! named beside each value below. WinUI draws the focus visual 3 points
//! outside the button; a child window cannot draw there, so it is inside
//! the edge, as on every control this backend draws.
//!
//! [`drawn_proc`] is the subclass itself, shared with the switch
//! (`switch.rs`).

use std::rc::Rc;

use aluminium_core::protocol::{
    ButtonRole, ButtonStyle, CornerRadii, Rgba, Size, SystemColor, WidgetId, WidgetKind,
};

use super::comctl::comctl32;
use super::draw::{paint_button, ButtonPaint};
use super::palette::{composite, sys_color, system_rgba, Palette};
use super::procs::guarded;
use super::text::get_window_text;
use super::window::focus_cues_shown;
use super::Win32Content;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, RedrawWindow, COLOR_BTNFACE, COLOR_BTNTEXT,
    COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_HOTLIGHT, COLOR_WINDOW,
    COLOR_WINDOWTEXT, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HDC,
    HFONT, PAINTSTRUCT, RDW_INVALIDATE, RDW_UPDATENOW,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::Shell::SUBCLASSPROC;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowLongW, SendMessageW, BM_CLICK, BM_GETSTATE, BM_SETCHECK, BM_SETSTATE,
    BM_SETSTYLE, GWL_STYLE, PRF_CLIENT, WM_CAPTURECHANGED, WM_ENABLE, WM_ERASEBKGND, WM_GETFONT,
    WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT, WM_PRINTCLIENT, WM_SETFOCUS, WM_SETREDRAW, WM_SETTEXT,
    WM_THEMECHANGED, WM_UPDATEUISTATE, WS_VISIBLE,
};

const BST_PUSHED: usize = 0x4;
const BST_FOCUS: usize = 0x8;
const BST_HOT: usize = 0x200;

/// `ButtonBorderThemeThickness`.
const BORDER: f32 = 1.0;
/// `ButtonPadding` (11, 5, 11, 6): each side, and top and bottom together.
const PADDING_X: f32 = 11.0;
const PADDING_Y: f32 = 5.0 + 6.0;
/// `ControlCornerRadius`.
const RADIUS: f32 = 4.0;

/// What a button adds to its label: `ButtonPadding` and its border.
pub(super) const CHROME: Size = Size {
    width: 2.0 * (PADDING_X + BORDER),
    height: PADDING_Y + 2.0 * BORDER,
};

/// The four states WinUI's button templates have.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Pointer {
    Rest,
    Over,
    Pressed,
    Disabled,
}

/// A border: `edge` on the shadowed edge (`shaded`), fading to `rest` 3
/// points in (`ControlElevationBorderBrush`). One colour when they match.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Border {
    pub(super) edge: Rgba,
    pub(super) rest: Rgba,
    pub(super) shaded: Edge,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Edge {
    Top,
    Bottom,
}

impl Border {
    fn solid(color: Rgba) -> Option<Border> {
        Some(Border {
            edge: color,
            rest: color,
            shaded: Edge::Bottom,
        })
    }
}

/// A button's colours, alpha included.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Look {
    pub(super) fill: Option<Rgba>,
    pub(super) border: Option<Border>,
    pub(super) label: Rgba,
}

/// The style a button is drawn in: the window's default button is the
/// accent one, unless the app gave it another style, as the core's own
/// buttons are.
fn drawn_style(style: ButtonStyle, role: ButtonRole) -> ButtonStyle {
    match (role, style) {
        (ButtonRole::Default, ButtonStyle::Bordered) => ButtonStyle::Prominent,
        _ => style,
    }
}

/// The colours of a button of `style` in `pointer`'s state: WinUI's, but
/// for the accent and a link's label, which are this backend's
/// `SystemColor::Accent` and `Link` (WinUI's shades of them are asked for in
/// `docs/design/WAVE4B.md`).
pub(super) fn look(style: ButtonStyle, pointer: Pointer, palette: Palette) -> Look {
    match palette {
        Palette::HighContrast => contrast_look(style, pointer),
        Palette::Light | Palette::Dark => fluent_look(style, pointer, palette),
    }
}

fn fluent_look(style: ButtonStyle, pointer: Pointer, palette: Palette) -> Look {
    use Pointer::{Disabled, Over, Pressed, Rest};
    let dark = palette.is_dark();
    let black = |a: u8| Rgba::new(0, 0, 0, a);
    let white = |a: u8| Rgba::new(255, 255, 255, a);
    let grey = |a: u8| Rgba::new(0xF9, 0xF9, 0xF9, a);
    let pick = |light: Rgba, in_dark: Rgba| if dark { in_dark } else { light };
    // `TextFillColorPrimary`, `Secondary` (pressed) and `Disabled`.
    let label = match pointer {
        Rest | Over => pick(black(0xE4), white(0xFF)),
        Pressed => pick(black(0x9E), white(0xC5)),
        Disabled => pick(black(0x5C), white(0x5D)),
    };
    match style {
        ButtonStyle::Prominent => {
            let accent = palette.accent();
            let faded = |a: u8| Rgba { a, ..accent };
            // `TextOnAccentFillColorPrimary`: white in light and black in
            // dark for WinUI's shades; here whichever reads on the accent.
            let on = crate::logic::text_on(accent);
            Look {
                // `AccentFillColorDefault`, `Secondary` (90%), `Tertiary`
                // (80%) and `Disabled`.
                fill: Some(match pointer {
                    Rest => accent,
                    Over => faded(230),
                    Pressed => faded(204),
                    Disabled => pick(black(0x37), white(0x28)),
                }),
                // `AccentControlElevationBorderBrush`: `OnAccentSecondary`
                // on the bottom edge, `OnAccentDefault` round the rest.
                border: matches!(pointer, Rest | Over).then_some(Border {
                    edge: pick(black(0x66), black(0x23)),
                    rest: white(0x14),
                    shaded: Edge::Bottom,
                }),
                label: match pointer {
                    Rest | Over => on,
                    Pressed if on.r == 0 => Rgba { a: 0x80, ..on },
                    Pressed => Rgba { a: 0xB3, ..on },
                    Disabled => pick(white(0xFF), white(0x87)),
                },
            }
        }
        ButtonStyle::Plain | ButtonStyle::Link => Look {
            // `SubtleFillColorSecondary` and `Tertiary`.
            fill: match pointer {
                Rest | Disabled => None,
                Over => Some(pick(black(0x09), white(0x0F))),
                Pressed => Some(pick(black(0x06), white(0x0A))),
            },
            border: None,
            label: if style == ButtonStyle::Link && pointer != Disabled {
                system_rgba(SystemColor::Link, palette)
            } else {
                label
            },
        },
        _ => {
            // `ControlStrokeColorDefault` and `Secondary`.
            let stroke = pick(black(0x0F), white(0x12));
            let edge = pick(black(0x29), white(0x18));
            Look {
                // `ControlFillColorDefault`, `Secondary`, `Tertiary` and
                // `Disabled`.
                fill: Some(match pointer {
                    Rest => pick(white(0xB3), white(0x0F)),
                    Over => pick(grey(0x80), white(0x15)),
                    Pressed => pick(grey(0x4D), white(0x08)),
                    Disabled => pick(grey(0x4D), white(0x0B)),
                }),
                border: match pointer {
                    Rest | Over => Some(Border {
                        edge,
                        rest: stroke,
                        shaded: if dark { Edge::Top } else { Edge::Bottom },
                    }),
                    Pressed | Disabled => Border::solid(stroke),
                },
                label,
            }
        }
    }
}

/// The `HighContrast` dictionaries of the same resources, whose brushes
/// are the contrast theme's system colours (`generic.xaml`).
fn contrast_look(style: ButtonStyle, pointer: Pointer) -> Look {
    use Pointer::{Disabled, Over, Pressed, Rest};
    let (face, text) = (sys_color(COLOR_BTNFACE), sys_color(COLOR_BTNTEXT));
    let highlight = sys_color(COLOR_HIGHLIGHT);
    let on_highlight = sys_color(COLOR_HIGHLIGHTTEXT);
    let gray = sys_color(COLOR_GRAYTEXT);
    let (fill, border, label) = match (style, pointer) {
        (ButtonStyle::Link, _) => {
            return Look {
                // `SystemControlPageBackgroundTransparentBrush`, which is
                // the window's colour here, not transparent.
                fill: Some(sys_color(COLOR_WINDOW)),
                border: None,
                label: match pointer {
                    Rest => sys_color(COLOR_HOTLIGHT),
                    Over => sys_color(COLOR_WINDOWTEXT),
                    Pressed => highlight,
                    Disabled => gray,
                },
            };
        }
        (_, Disabled) => (face, gray, gray),
        (ButtonStyle::Prominent, Rest) => (highlight, highlight, on_highlight),
        (ButtonStyle::Prominent, Over) => (text, highlight, face),
        (ButtonStyle::Prominent, Pressed) => (face, highlight, highlight),
        // `SubtleButtonStyle` has the standard button's here.
        (_, Rest) => (face, text, text),
        (_, Over) => (on_highlight, highlight, highlight),
        (_, Pressed) => (on_highlight, on_highlight, highlight),
    };
    Look {
        fill: Some(fill),
        border: Border::solid(border),
        label,
    }
}

/// Paint the button into `hdc` (its client area).
fn paint(shared: &Win32Content, hwnd: HWND, hdc: HDC) -> bool {
    // SAFETY: plain queries on a live button of this thread.
    let (state, enabled, font) = unsafe {
        (
            SendMessageW(hwnd, BM_GETSTATE, None, None).0 as usize,
            IsWindowEnabled(hwnd).as_bool(),
            HFONT(SendMessageW(hwnd, WM_GETFONT, None, None).0 as *mut _),
        )
    };
    let pointer = match () {
        _ if !enabled => Pointer::Disabled,
        _ if state & BST_PUSHED != 0 => Pointer::Pressed,
        _ if state & BST_HOT != 0 => Pointer::Over,
        _ => Pointer::Rest,
    };
    let (style, look, behind, palette, dpi) = {
        let Ok(st) = shared.state.try_borrow() else {
            // A press sent while the backend changes the state: later.
            // SAFETY: a live window of this thread; nothing is sent.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            return true;
        };
        let Some((id, w)) = st
            .content
            .widget_ids
            .get(&super::util::key(hwnd))
            .and_then(|id| Some((*id, st.content.widgets.get(&id.0)?)))
        else {
            return false;
        };
        let palette = Palette::of(&st, w.window);
        let style = drawn_style(w.button_style, w.button_role);
        (
            style,
            look(style, pointer, palette),
            super::behind::behind(&st, id),
            palette,
            st.shell.windows.get(&w.window.0).map_or(96, |w| w.dpi),
        )
    };
    let mut rect = RECT::default();
    // SAFETY: plain query on a live window.
    let _ = unsafe { GetClientRect(hwnd, &mut rect) };
    // GDI text has no alpha: the label's colour over what it is drawn on.
    let under = behind.color(palette.face());
    let under = look.fill.map_or(under, |fill| composite(fill, under));
    let scale = dpi as f32 / 96.0;
    let paint = ButtonPaint {
        behind,
        fill: look.fill,
        // `AccentButtonStyle`'s `BackgroundSizing`; the others' is inner.
        fill_under_border: style == ButtonStyle::Prominent,
        border: look.border,
        width: (BORDER * scale).round().max(1.0),
        radius: RADIUS * scale,
        scale,
    };
    if !paint_button(shared, hdc, &rect, &paint) {
        return false;
    }
    // The border is left to rounding: a label that fits is never cut.
    let inset = (PADDING_X * scale).floor() as i32;
    super::text::draw_label(
        hdc,
        font,
        &get_window_text(hwnd).replace("&&", "&"),
        RECT {
            left: rect.left + inset,
            right: rect.right - inset,
            ..rect
        },
        composite(look.label, under),
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
    if state & BST_FOCUS != 0 && focus_cues_shown(hwnd) {
        let radii = CornerRadii::all(RADIUS * scale);
        let ring = super::draw::Ring::fluent(palette, dpi);
        return super::draw::paint_focus_visual(shared, hdc, &rect, radii, &ring);
    }
    true
}

/// Repaint push button `id` (nothing, for another kind): its style or role
/// changed, which the control knows nothing of.
pub(super) fn redraw(shared: &Win32Content, id: WidgetId) {
    let st = shared.state.borrow();
    if let Some(w) = st
        .content
        .widgets
        .get(&id.0)
        .filter(|w| w.kind == WidgetKind::Button)
    {
        // SAFETY: a live window of this thread; nothing is sent.
        unsafe {
            let _ = InvalidateRect(Some(w.hwnd), None, false);
        }
    }
}

/// The push button's subclass procedure.
pub(super) unsafe extern "system" fn button_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uidsubclass: usize,
    dwrefdata: usize,
) -> LRESULT {
    let args = (hwnd, msg, wparam, lparam);
    // SAFETY: this procedure's own arguments.
    unsafe { drawn_proc(args, uidsubclass, dwrefdata, Some(button_proc), paint) }
}

/// Whether [`button_proc`] draws push button `id`, `hwnd`.
pub(super) fn installed(hwnd: HWND, id: WidgetId) -> bool {
    comctl32().has_window_subclass(hwnd, Some(button_proc), id.0 as usize)
}

/// Install `procedure`, a [`drawn_proc`], on the live button `hwnd`. The
/// button keeps comctl32's look if it cannot be.
pub(super) fn install(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    uidsubclass: usize,
    procedure: SUBCLASSPROC,
) {
    let raw = Rc::into_raw(shared.clone());
    // SAFETY: the procedure is 'static; `raw` stays valid until the
    // subclass releases it in WM_NCDESTROY.
    let installed =
        unsafe { comctl32().set_window_subclass(hwnd, procedure, uidsubclass, raw as usize) };
    if !installed {
        // SAFETY: `raw` came from Rc::into_raw above and was not handed to
        // the subclass.
        unsafe { drop(Rc::from_raw(raw)) };
    }
}

/// After these the button may have drawn its own look itself.
fn redraws_after(msg: u32) -> bool {
    matches!(
        msg,
        BM_SETSTATE
            | BM_SETCHECK
            | BM_SETSTYLE
            | BM_CLICK
            | WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_LBUTTONUP
            | WM_CAPTURECHANGED
            | WM_SETFOCUS
            | WM_KILLFOCUS
            | WM_ENABLE
            | WM_UPDATEUISTATE
            | WM_SETTEXT
            | WM_THEMECHANGED
    )
}

/// These come in streams (a moving pointer, a held key) and only sometimes
/// change what the button shows: it is redrawn when they did.
fn may_change_state(msg: u32) -> bool {
    matches!(msg, WM_MOUSEMOVE | WM_MOUSELEAVE | WM_KEYDOWN | WM_KEYUP)
}

/// On these comctl32 draws its own look straight onto the window, which
/// would show until the button is redrawn.
fn draws_at_once(msg: u32) -> bool {
    matches!(msg, WM_ENABLE | WM_SETTEXT)
}

/// `BM_GETSTATE`: checked, pushed, focused, hot.
fn state_of(hwnd: HWND) -> isize {
    // SAFETY: a plain query; a window that is gone answers 0.
    unsafe { SendMessageW(hwnd, BM_GETSTATE, None, None).0 }
}

/// The subclass of a `BUTTON` that `paint` draws: it keeps the button's
/// behaviour and replaces only its look, on `WM_PAINT`, `WM_PRINTCLIENT`
/// and after the messages it would draw itself for (it does so directly,
/// not through `WM_PAINT`).
///
/// # Safety
///
/// `args`, `uidsubclass` and `dwrefdata` are those `me` was called with,
/// and [`install`] installed it.
pub(super) unsafe fn drawn_proc(
    (hwnd, msg, wparam, lparam): (HWND, u32, WPARAM, LPARAM),
    uidsubclass: usize,
    dwrefdata: usize,
    me: SUBCLASSPROC,
    paint: fn(&Win32Content, HWND, HDC) -> bool,
) -> LRESULT {
    let comctl = comctl32();
    // SAFETY: standard forwarding along the subclass chain.
    let forward = || unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
    if msg == WM_NCDESTROY {
        return guarded(None, || {
            // SAFETY: uninstall ourselves and release the Rc taken at
            // install time, then let the chain see WM_NCDESTROY.
            unsafe {
                comctl.remove_window_subclass(hwnd, me, uidsubclass);
                if dwrefdata != 0 {
                    drop(Rc::from_raw(dwrefdata as *const Win32Content));
                }
            }
            forward()
        });
    }
    if dwrefdata == 0 {
        return forward();
    }
    let ptr = dwrefdata as *const Win32Content;
    // SAFETY: dwrefdata came from Rc::into_raw at install time and is
    // released only on WM_NCDESTROY; the count is bumped so the Rc
    // survives anything this message does.
    let shared = unsafe {
        Rc::increment_strong_count(ptr);
        Rc::from_raw(ptr)
    };
    let buffered = |hdc: HDC| {
        let mut rect = RECT::default();
        // SAFETY: plain query on a live window.
        let _ = unsafe { GetClientRect(hwnd, &mut rect) };
        super::buffer::buffered(hdc, &rect, |hdc| paint(&shared, hwnd, hdc))
    };
    guarded(Some(&shared), || match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: this is the button's WM_PAINT.
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            if !buffered(hdc) {
                // Direct2D failed: the button's own look, here and now.
                // Once EndPaint has validated the window, a forwarded
                // WM_PAINT would have nothing to paint.
                // SAFETY: standard forwarding; hdc is live until EndPaint.
                unsafe {
                    comctl.def_subclass_proc(
                        hwnd,
                        WM_PRINTCLIENT,
                        WPARAM(hdc.0 as usize),
                        LPARAM(PRF_CLIENT as isize),
                    );
                }
            }
            // SAFETY: pairs the BeginPaint above.
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_PRINTCLIENT => {
            if buffered(HDC(wparam.0 as *mut _)) {
                LRESULT(0)
            } else {
                forward()
            }
        }
        _ => {
            let before = may_change_state(msg).then(|| state_of(hwnd));
            // SAFETY: a plain query, and standard forwarding.
            let (held, set_redraw) = unsafe {
                let visible = GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0;
                let set = |on: usize| {
                    comctl.def_subclass_proc(hwnd, WM_SETREDRAW, WPARAM(on), LPARAM(0));
                };
                (draws_at_once(msg) && visible, set)
            };
            if held {
                set_redraw(0);
            }
            let result = forward();
            if held {
                set_redraw(1);
            }
            if redraws_after(msg) || before.is_some_and(|before| before != state_of(hwnd)) {
                // SAFETY: a live window of this thread.
                unsafe {
                    let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_UPDATENOW);
                }
            }
            result
        }
    })
}
