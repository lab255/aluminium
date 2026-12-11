//! Widget creation, props, and destruction.

use std::ffi::c_void;
use std::rc::Rc;

use aluminium_core::protocol::{
    Event, ImageFit, NativeParent, Prop, Rect, Size, TextAlign, WidgetId, WidgetKind,
};
use aluminium_core::style::DEFAULT_FONT_SIZE;
use aluminium_core::AluError;

use super::dispatch::dispatch_event;
use super::images::refresh_image;
use super::state::{ImageData, NumberData, RadioData, ScrollData, Shared, WidgetData};
use super::subclass::{edit_proc, number_edit_proc};
use super::text::create_font;
use super::util::{key, resolve_color, static_style_bits, to_px, wide};
use super::{
    ALU_ES_PASSWORD, ALU_GROUP_CLASS, ALU_SCROLL_CLASS, ALU_SURFACE_CLASS, PROGRESS_TICKS,
    SLIDER_TICKS, UPDOWN_RANGE,
};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{DeleteObject, InvalidateRect, HBITMAP, HFONT};
use windows::Win32::System::SystemServices::{
    SS_BITMAP, SS_ETCHEDHORZ, SS_ETCHEDVERT, SS_TYPEMASK,
};
use windows::Win32::UI::Controls::{
    BST_CHECKED, BST_UNCHECKED, EM_GETMODIFY, EM_SETCUEBANNER, EM_SETMODIFY, PBM_SETMARQUEE,
    PBM_SETPOS, PBM_SETRANGE32, PBS_MARQUEE, PROGRESS_CLASSW, TBM_SETPOS, TBM_SETRANGEMAX,
    TBM_SETRANGEMIN, TBS_HORZ, TRACKBAR_CLASSW, UDM_SETBUDDY, UDM_SETPOS32, UDM_SETRANGE32,
    UDS_ALIGNRIGHT, UDS_ARROWKEYS, UPDOWN_CLASSW, WC_BUTTON, WC_COMBOBOX, WC_EDIT, WC_STATIC,
};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::SetWindowSubclass;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
    MoveWindow, SendMessageW, SetWindowLongPtrW, SetWindowTextW, BM_SETCHECK, BS_AUTOCHECKBOX,
    BS_PUSHBUTTON, BS_RADIOBUTTON, CBS_DROPDOWNLIST, CB_ADDSTRING, CB_GETCOUNT, CB_GETCURSEL,
    CB_RESETCONTENT, CB_SETCURSEL, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_WANTRETURN,
    GWL_STYLE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_SETFONT, WS_BORDER, WS_CHILD, WS_CLIPCHILDREN,
    WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

pub(super) fn create_widget(
    shared: &Rc<Shared>,
    id: WidgetId,
    kind: WidgetKind,
    parent: NativeParent,
    props: Vec<Prop>,
) -> Result<(), AluError> {
    let resolved = {
        let st = shared.state.borrow();
        match parent {
            NativeParent::Window(w) => st.windows.get(&w.0).map(|d| (d.hwnd, w)),
            NativeParent::ScrollContent(s) => st.widgets.get(&s.0).map(|d| (d.hwnd, d.window)),
            NativeParent::SurfaceContent(s) => st.widgets.get(&s.0).map(|d| (d.hwnd, d.window)),
            other => {
                // No parent HWND to attach to: the widget is not created,
                // and every later mutation for it (or for children of its
                // content area) is dropped by `SkippedWidgets`.
                aluminium_core::unhandled!("win32", "NativeParent", &other);
                drop(st);
                shared.state.borrow_mut().skipped.skip(id);
                return Ok(());
            }
        }
    };
    let Some((parent_hwnd, window)) = resolved else {
        debug_assert!(false, "Create {id} under unknown parent {parent:?}");
        return Ok(());
    };

    let (class, style) = match kind {
        WidgetKind::Label => (
            WC_STATIC,
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(static_style_bits(TextAlign::Start, false)),
        ),
        WidgetKind::Button => (
            WC_BUTTON,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
        ),
        WidgetKind::TextInput => (
            WC_EDIT,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
        ),
        WidgetKind::SecureInput => (
            WC_EDIT,
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_BORDER
                | WINDOW_STYLE(ES_AUTOHSCROLL as u32 | ALU_ES_PASSWORD),
        ),
        WidgetKind::Checkbox => (
            WC_BUTTON,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
        ),
        WidgetKind::Slider => (
            TRACKBAR_CLASSW,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(TBS_HORZ),
        ),
        WidgetKind::Scroll => (
            ALU_SCROLL_CLASS,
            WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_CLIPCHILDREN,
        ),
        WidgetKind::TextArea => (
            WC_EDIT,
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_BORDER
                | WS_VSCROLL
                | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32),
        ),
        WidgetKind::Image => (WC_STATIC, WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_BITMAP.0)),
        WidgetKind::ProgressBar => (PROGRESS_CLASSW, WS_CHILD | WS_VISIBLE),
        WidgetKind::Select => (
            WC_COMBOBOX,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
        ),
        // Documented fallback: Win32 has no native switch control, so a
        // bare auto-checkbox with no text stands in.
        WidgetKind::Switch => (
            WC_BUTTON,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
        ),
        // A dedicated container for the owner-managed BS_RADIOBUTTON rows
        // (created by `apply_radio_items` when the Items prop arrives).
        WidgetKind::RadioGroup => (ALU_GROUP_CLASS, WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN),
        WidgetKind::NumberInput => (
            WC_EDIT,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
        ),
        // The etched type bit is re-derived from the frame's orientation at
        // every SetFrame (`update_divider_style`).
        WidgetKind::Divider => (
            WC_STATIC,
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_ETCHEDHORZ.0),
        ),
        // Painted surface class (GDI fill + border). Material is intentionally
        // ignored below; native blur has no faithful Win32 equivalent.
        WidgetKind::Surface => (ALU_SURFACE_CLASS, WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN),
        // An empty STATIC keeps the id valid for the frames, props and
        // destroy the core will still send for it.
        other => {
            aluminium_core::unhandled!("win32", "WidgetKind", &other);
            (WC_STATIC, WS_CHILD | WS_VISIBLE)
        }
    };

    // Scroll and radio-group containers use our own classes and need the
    // shared state pointer (same WM_NCCREATE/WM_NCDESTROY protocol as
    // top-level windows).
    let create_params = if matches!(
        kind,
        WidgetKind::Scroll | WidgetKind::RadioGroup | WidgetKind::Surface
    ) {
        Some(Rc::into_raw(shared.clone()) as *const c_void)
    } else {
        None
    };
    // SAFETY: class names are registered or stock control classes;
    // parent_hwnd is live. The frame arrives via SetFrame in the same batch,
    // so the control starts at 0,0 with zero size.
    let created = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            PCWSTR::null(),
            style,
            0,
            0,
            0,
            0,
            Some(parent_hwnd),
            None,
            Some(shared.hinstance),
            create_params,
        )
    };
    let hwnd = match created {
        Ok(hwnd) => hwnd,
        Err(e) => {
            // A scroll's create-params Rc leaks if WM_NCCREATE never ran; we
            // are about to abort the run, so nothing will dereference it.
            return Err(AluError::Backend(format!(
                "CreateWindowExW({kind:?}) failed: {e}"
            )));
        }
    };

    {
        let mut st = shared.state.borrow_mut();
        st.widgets.insert(
            id.0,
            WidgetData {
                hwnd,
                kind,
                parent,
                window,
                frame: Rect::default(),
                font_size: DEFAULT_FONT_SIZE,
                bold: false,
                color: None,
                align: TextAlign::Start,
                wrap: false,
                min: 0.0,
                max: 1.0,
                value: 0.0,
                indeterminate: false,
                scroll: (kind == WidgetKind::Scroll).then(|| ScrollData {
                    offset_px: 0,
                    content: Size::default(),
                }),
                image: (kind == WidgetKind::Image).then(|| ImageData {
                    source: String::new(),
                    fit: ImageFit::default(),
                    hbitmap: HBITMAP::default(),
                    size_px: (0, 0),
                }),
                radio: (kind == WidgetKind::RadioGroup).then(|| RadioData {
                    items: Vec::new(),
                    selected: 0,
                    enabled: true,
                    buttons: Vec::new(),
                }),
                number: (kind == WidgetKind::NumberInput).then(|| NumberData {
                    updown: HWND::default(), // created just below
                    step: 1.0,
                }),
                background: None,
                border_color: None,
                border_width: 0.0,
            },
        );
        st.widget_ids.insert(key(hwnd), id);
    }

    match kind {
        WidgetKind::Slider => {
            // Fixed 0..=SLIDER_TICKS tick range; f64 values map onto it.
            // SAFETY: hwnd is a live trackbar; these messages do not raise
            // WM_HSCROLL notifications.
            unsafe {
                SendMessageW(hwnd, TBM_SETRANGEMIN, Some(WPARAM(0)), Some(LPARAM(0)));
                SendMessageW(
                    hwnd,
                    TBM_SETRANGEMAX,
                    Some(WPARAM(1)),
                    Some(LPARAM(SLIDER_TICKS as isize)),
                );
            }
        }
        WidgetKind::ProgressBar => {
            // Fixed 0..=PROGRESS_TICKS integer range; f64 values map onto
            // it. SAFETY: hwnd is a live progress bar; these messages raise
            // no notifications.
            unsafe {
                SendMessageW(
                    hwnd,
                    PBM_SETRANGE32,
                    Some(WPARAM(0)),
                    Some(LPARAM(PROGRESS_TICKS as isize)),
                );
            }
        }
        WidgetKind::TextInput => {
            // Subclass to catch Enter (VK_RETURN -> Event::Submitted).
            // TextArea deliberately keeps the stock proc: it has no
            // Submitted event, and Enter must insert a newline instead
            // (ES_WANTRETURN).
            let raw = Rc::into_raw(shared.clone());
            // SAFETY: edit_proc is 'static; `raw` stays valid until the
            // subclass releases it in WM_NCDESTROY.
            let installed =
                unsafe { SetWindowSubclass(hwnd, Some(edit_proc), id.0 as usize, raw as usize) };
            if !installed.as_bool() {
                // Subclass not installed: Enter-submit is unavailable but the
                // control still works. Reclaim the reference.
                // SAFETY: `raw` came from Rc::into_raw above and was not
                // handed to the subclass.
                unsafe { drop(Rc::from_raw(raw)) };
            }
        }
        WidgetKind::NumberInput => {
            // The spin half: an up-down aligned into the EDIT's right edge.
            // Deliberately NOT UDS_SETBUDDYINT (integer-only): the value
            // lives in `WidgetData.value`, and UDN_DELTAPOS applies
            // fractional steps to it, rewriting the text itself.
            // SAFETY: stock comctl32 class; parent_hwnd is live.
            let created = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    UPDOWN_CLASSW,
                    PCWSTR::null(),
                    WS_CHILD | WS_VISIBLE | WINDOW_STYLE(UDS_ALIGNRIGHT | UDS_ARROWKEYS),
                    0,
                    0,
                    0,
                    0,
                    Some(parent_hwnd),
                    None,
                    Some(shared.hinstance),
                    None,
                )
            };
            let updown = match created {
                Ok(updown) => updown,
                Err(e) => {
                    return Err(AluError::Backend(format!(
                        "CreateWindowExW(msctls_updown32) failed: {e}"
                    )))
                }
            };
            {
                let mut st = shared.state.borrow_mut();
                if let Some(n) = st.widgets.get_mut(&id.0).and_then(|w| w.number.as_mut()) {
                    n.updown = updown;
                }
                st.widget_ids.insert(key(updown), id);
            }
            // Park the control's own position mid-range (see UPDOWN_RANGE).
            // SAFETY: updown is live; these messages raise no notifications.
            unsafe {
                SendMessageW(
                    updown,
                    UDM_SETRANGE32,
                    Some(WPARAM(0)),
                    Some(LPARAM(UPDOWN_RANGE)),
                );
                SendMessageW(updown, UDM_SETPOS32, None, Some(LPARAM(UPDOWN_RANGE / 2)));
                SendMessageW(updown, UDM_SETBUDDY, Some(WPARAM(hwnd.0 as usize)), None);
            }
            // Enter commits the typed value (focus loss commits via the
            // EN_KILLFOCUS notification; same subclass protocol as
            // TextInput's edit_proc).
            let raw = Rc::into_raw(shared.clone());
            // SAFETY: number_edit_proc is 'static; `raw` stays valid until
            // the subclass releases it in WM_NCDESTROY.
            let installed = unsafe {
                SetWindowSubclass(hwnd, Some(number_edit_proc), id.0 as usize, raw as usize)
            };
            if !installed.as_bool() {
                // Enter-commit unavailable; focus-loss commits still work.
                // SAFETY: `raw` came from Rc::into_raw above and was not
                // handed to the subclass.
                unsafe { drop(Rc::from_raw(raw)) };
            }
        }
        _ => {}
    }

    for prop in props {
        apply_prop(shared, id, prop);
    }
    if kind == WidgetKind::NumberInput {
        // Whatever Value/Range did (or did not) arrive, the EDIT starts
        // out showing the committed value.
        update_number_display(shared, id);
    }
    apply_font(shared, id);
    Ok(())
}

pub(super) fn apply_prop(shared: &Rc<Shared>, id: WidgetId, prop: Prop) {
    let (hwnd, kind) = {
        let st = shared.state.borrow();
        match st.widgets.get(&id.0) {
            Some(w) => (w.hwnd, w.kind),
            None => {
                debug_assert!(false, "SetProp for unknown widget {id}");
                return;
            }
        }
    };
    use WidgetKind as K;
    match prop {
        Prop::Text(text) => match kind {
            K::Label => set_text(shared, hwnd, &text),
            // BUTTON-class controls always treat '&' as a mnemonic prefix
            // (there is no SS_NOPREFIX equivalent), so double it to render
            // literally; the measurer uses DT_NOPREFIX on the unescaped
            // text, which matches what the control then draws.
            K::Button | K::Checkbox => set_text(shared, hwnd, &text.replace('&', "&&")),
            // Controlled-input rule: writing a value the control already
            // holds must not move the caret — skip entirely (guard).
            K::TextInput | K::SecureInput if get_window_text(hwnd) != text => {
                set_text(shared, hwnd, &text)
            }
            // Same controlled-input rule; multi-line EDITs store CRLF line
            // breaks while the protocol carries LF, so compare and write in
            // the control's own convention.
            K::TextArea if get_window_text(hwnd).replace("\r\n", "\n") != text => {
                set_text(
                    shared,
                    hwnd,
                    &text.replace("\r\n", "\n").replace('\n', "\r\n"),
                );
            }
            _ => {}
        },
        Prop::Placeholder(text) => {
            if matches!(kind, K::TextInput | K::SecureInput) {
                let placeholder = wide(&text);
                // SAFETY: the edit copies the string during the call;
                // wParam 1 keeps the cue banner visible while focused.
                unsafe {
                    SendMessageW(
                        hwnd,
                        EM_SETCUEBANNER,
                        Some(WPARAM(1)),
                        Some(LPARAM(placeholder.as_ptr() as isize)),
                    );
                }
            }
        }
        Prop::Checked(checked) => {
            if matches!(kind, K::Checkbox | K::Switch) {
                let value = if checked { BST_CHECKED } else { BST_UNCHECKED };
                // SAFETY: BM_SETCHECK does not raise BN_CLICKED (no echo).
                unsafe {
                    SendMessageW(hwnd, BM_SETCHECK, Some(WPARAM(value.0 as usize)), None);
                }
            }
        }
        Prop::Value(value) => {
            if matches!(kind, K::Slider | K::ProgressBar) {
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.value = value;
                }
                if kind == K::Slider {
                    update_trackbar_pos(shared, id);
                } else {
                    update_progress_pos(shared, id);
                }
            } else if kind == K::NumberInput {
                // Clamped to the range on application (reference behavior);
                // the display write is EN_CHANGE-suppressed, so nothing
                // echoes.
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.value = clamp_range(value, w.min, w.max);
                }
                update_number_display(shared, id);
            }
        }
        Prop::Range { min, max } => {
            if matches!(kind, K::Slider | K::ProgressBar) {
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.min = min;
                    w.max = max;
                }
                if kind == K::Slider {
                    update_trackbar_pos(shared, id);
                } else {
                    update_progress_pos(shared, id);
                }
            } else if kind == K::NumberInput {
                // A narrowed range re-clamps the current value — silently.
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.min = min;
                    w.max = max;
                    w.value = clamp_range(w.value, min, max);
                }
                update_number_display(shared, id);
            }
        }
        Prop::Enabled(enabled) => {
            if matches!(
                kind,
                K::Button
                    | K::TextInput
                    | K::SecureInput
                    | K::Checkbox
                    | K::Slider
                    | K::TextArea
                    | K::Select
                    | K::Switch
                    | K::RadioGroup
                    | K::NumberInput
            ) {
                // Composites also toggle their satellite HWNDs: the radio
                // rows must gray out (a disabled container alone blocks
                // input but doesn't repaint them) and the up-down must stop
                // spinning.
                let satellites = {
                    let mut st = shared.state.borrow_mut();
                    match st.widgets.get_mut(&id.0) {
                        Some(w) => {
                            if let Some(r) = w.radio.as_mut() {
                                r.enabled = enabled;
                                r.buttons.clone()
                            } else if let Some(n) = w.number.as_ref() {
                                vec![n.updown]
                            } else {
                                Vec::new()
                            }
                        }
                        None => Vec::new(),
                    }
                };
                // SAFETY: all HWNDs are live; raises no core-visible events.
                unsafe {
                    let _ = EnableWindow(hwnd, enabled);
                    for satellite in satellites {
                        let _ = EnableWindow(satellite, enabled);
                    }
                }
            }
        }
        Prop::FontSize(size) => {
            if matches!(
                kind,
                K::Label
                    | K::Button
                    | K::Checkbox
                    | K::TextInput
                    | K::SecureInput
                    | K::TextArea
                    | K::RadioGroup
                    | K::NumberInput
            ) {
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.font_size = size;
                }
                apply_font(shared, id);
            }
        }
        Prop::Bold(bold) => {
            if matches!(kind, K::Label | K::Button) {
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.bold = bold;
                }
                apply_font(shared, id);
            }
        }
        Prop::TextColor(color) => {
            if kind == K::Label {
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.color = color.map(resolve_color);
                }
                // The color takes effect in WM_CTLCOLORSTATIC; repaint now.
                // SAFETY: hwnd is live.
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, true);
                }
            }
        }
        Prop::Wrap(wrap) => {
            if kind == K::Label {
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.wrap = wrap;
                }
                update_label_style(shared, id);
            }
        }
        Prop::Align(align) => {
            if kind == K::Label {
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.align = align;
                }
                update_label_style(shared, id);
            }
        }
        Prop::Source(source) => {
            if kind == K::Image {
                let changed = match shared
                    .state
                    .borrow_mut()
                    .widgets
                    .get_mut(&id.0)
                    .and_then(|w| w.image.as_mut())
                {
                    Some(img) if img.source != source => {
                        img.source = source;
                        true
                    }
                    _ => false,
                };
                if changed {
                    refresh_image(shared, id, true);
                }
            }
        }
        Prop::Symbol(_) => {
            // TODO: render a native symbolic-image source on Win32.
            if kind == K::Image {
                let changed = match shared
                    .state
                    .borrow_mut()
                    .widgets
                    .get_mut(&id.0)
                    .and_then(|w| w.image.as_mut())
                {
                    Some(img) if !img.source.is_empty() => {
                        img.source.clear();
                        true
                    }
                    _ => false,
                };
                if changed {
                    refresh_image(shared, id, true);
                }
            }
        }
        Prop::ImageTint(_) => {
            // TODO: apply when Win32 gains a symbolic-image source.
        }
        Prop::Fit(fit) => {
            // An unknown fit is never stored, so the current one stays.
            let known = matches!(fit, ImageFit::Contain | ImageFit::Cover | ImageFit::Stretch);
            if !known {
                aluminium_core::unhandled!("win32", "ImageFit", &fit);
            }
            if known && kind == K::Image {
                let changed = match shared
                    .state
                    .borrow_mut()
                    .widgets
                    .get_mut(&id.0)
                    .and_then(|w| w.image.as_mut())
                {
                    Some(img) if img.fit != fit => {
                        img.fit = fit;
                        true
                    }
                    _ => false,
                };
                if changed {
                    refresh_image(shared, id, true);
                }
            }
        }
        Prop::Indeterminate(on) => {
            if kind == K::ProgressBar {
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.indeterminate = on;
                }
                set_progress_marquee(shared, id, on);
            }
        }
        Prop::Items(items) => match kind {
            K::Select => apply_select_items(hwnd, &items),
            K::RadioGroup => apply_radio_items(shared, id, items),
            _ => {}
        },
        Prop::Selected(index) => match kind {
            K::Select => {
                // Clamp to the current item count — silently (contract);
                // CB_SETCURSEL raises no CBN_SELCHANGE, so no echo either.
                // SAFETY: hwnd is a live combobox.
                unsafe {
                    let count = SendMessageW(hwnd, CB_GETCOUNT, None, None).0;
                    if count > 0 {
                        let sel = index.min(count as usize - 1);
                        SendMessageW(hwnd, CB_SETCURSEL, Some(WPARAM(sel)), None);
                    }
                }
            }
            K::RadioGroup => {
                let picked = {
                    let mut st = shared.state.borrow_mut();
                    let Some(r) = st.widgets.get_mut(&id.0).and_then(|w| w.radio.as_mut()) else {
                        return;
                    };
                    // Clamp to the current item count — silently (contract).
                    let sel = if r.items.is_empty() {
                        0
                    } else {
                        index.min(r.items.len() - 1)
                    };
                    r.selected = sel;
                    (sel, r.buttons.clone())
                };
                // SAFETY: rows are live; BM_SETCHECK raises no BN_CLICKED,
                // so the core never sees an echo.
                unsafe {
                    for (i, button) in picked.1.iter().enumerate() {
                        let check = if i == picked.0 {
                            BST_CHECKED
                        } else {
                            BST_UNCHECKED
                        };
                        SendMessageW(*button, BM_SETCHECK, Some(WPARAM(check.0 as usize)), None);
                    }
                }
            }
            _ => {}
        },
        Prop::Step(step) => {
            if kind == K::NumberInput {
                if let Some(n) = shared
                    .state
                    .borrow_mut()
                    .widgets
                    .get_mut(&id.0)
                    .and_then(|w| w.number.as_mut())
                {
                    n.step = step;
                }
            }
        }
        Prop::Background(color) => {
            if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                if w.kind == K::Surface {
                    w.background = Some(resolve_color(color));
                    unsafe {
                        let _ = InvalidateRect(Some(w.hwnd), None, true);
                    }
                }
            }
        }
        Prop::BorderColor(color) => {
            if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                if w.kind == K::Surface {
                    w.border_color = Some(resolve_color(color));
                    unsafe {
                        let _ = InvalidateRect(Some(w.hwnd), None, true);
                    }
                }
            }
        }
        Prop::BorderWidth(width) => {
            if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                if w.kind == K::Surface {
                    w.border_width = width.max(0.0);
                    unsafe {
                        let _ = InvalidateRect(Some(w.hwnd), None, true);
                    }
                }
            }
        }
        Prop::CornerRadius(_) | Prop::Material(_) => {
            // GDI fallback is rectangular and has no native material blur.
        }
        Prop::FontFamily(_) => {
            // TODO: implement MonoDigits; all families currently fall back
            // to the System face on Win32.
        }
        Prop::Clickable(_) | Prop::Hoverable(_) => {
            // Capability hints are consumed by AppKit; explicit no-op keeps
            // this cfg-gated match exhaustive.
        }
        other => aluminium_core::unhandled!("win32", "Prop", &other),
    }
}

/// Programmatic text set with the EN_CHANGE echo suppressed.
pub(super) fn set_text(shared: &Shared, hwnd: HWND, text: &str) {
    let text_w = wide(text);
    // EDIT controls send EN_CHANGE synchronously from inside SetWindowTextW;
    // the suppress counter keeps that echo away from the core.
    shared.suppress.set(shared.suppress.get() + 1);
    // SAFETY: text_w is NUL-terminated and outlives the call.
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(text_w.as_ptr()));
    }
    shared.suppress.set(shared.suppress.get() - 1);
}

/// Read a control's current text.
pub(super) fn get_window_text(hwnd: HWND) -> String {
    // SAFETY: hwnd is a live control owned by this backend.
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    // SAFETY: the wrapper passes the slice length (which includes the NUL
    // slot) as the buffer capacity.
    let copied = unsafe { GetWindowTextW(hwnd, &mut buf) };
    let copied = copied.clamp(0, len) as usize;
    String::from_utf16_lossy(&buf[..copied])
}

/// (Re-)send WM_SETFONT with the widget's effective font at its window DPI.
/// A radio group's rows render the text, so they receive the font too.
pub(super) fn apply_font(shared: &Rc<Shared>, id: WidgetId) {
    let (targets, size, bold, dpi) = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        let dpi = st.windows.get(&w.window.0).map(|d| d.dpi).unwrap_or(96);
        let mut targets = vec![w.hwnd];
        if let Some(r) = w.radio.as_ref() {
            targets.extend(r.buttons.iter().copied());
        }
        (targets, w.font_size, w.bold, dpi)
    };
    let Some(font) = get_font(shared, size, bold, dpi) else {
        return; // font creation failed; the control keeps the system font
    };
    for hwnd in targets {
        // SAFETY: hwnd and font are live; lParam 1 = redraw.
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
    }
}

/// Cached control font for (size, bold) at `dpi`.
pub(super) fn get_font(shared: &Rc<Shared>, size: f32, bold: bool, dpi: u32) -> Option<HFONT> {
    let mut st = shared.state.borrow_mut();
    let cache_key = (size.to_bits(), bold, dpi);
    if let Some(font) = st.fonts.get(&cache_key) {
        return Some(*font);
    }
    let font = create_font(&st.face, size, bold, dpi);
    if font.0.is_null() {
        return None;
    }
    st.fonts.insert(cache_key, font);
    Some(font)
}

/// Re-derive a label's STATIC style bits after Wrap/Align changes.
pub(super) fn update_label_style(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, align, wrap) = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        (w.hwnd, w.align, w.wrap)
    };
    let style = WS_CHILD | WS_VISIBLE | WINDOW_STYLE(static_style_bits(align, wrap));
    // SAFETY: hwnd is a live STATIC control; SS_* bits may be swapped after
    // creation, followed by a repaint.
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_STYLE, style.0 as isize);
        let _ = InvalidateRect(Some(hwnd), None, true);
    }
}

/// Push the stored slider value to the trackbar as a tick position.
pub(super) fn update_trackbar_pos(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, tick) = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        let tick = if w.max > w.min {
            (((w.value - w.min) / (w.max - w.min)) * SLIDER_TICKS)
                .round()
                .clamp(0.0, SLIDER_TICKS)
        } else {
            0.0
        };
        (w.hwnd, tick as isize)
    };
    // SAFETY: TBM_SETPOS does not raise WM_HSCROLL (no echo).
    unsafe {
        SendMessageW(hwnd, TBM_SETPOS, Some(WPARAM(1)), Some(LPARAM(tick)));
    }
}

/// Push the stored progress value to the bar as a tick position. A no-op in
/// marquee mode; `set_progress_marquee` re-sends the value on the way out.
pub(super) fn update_progress_pos(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, tick) = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        if w.indeterminate {
            return;
        }
        let tick = if w.max > w.min {
            (((w.value - w.min) / (w.max - w.min)) * PROGRESS_TICKS)
                .round()
                .clamp(0.0, PROGRESS_TICKS)
        } else {
            0.0
        };
        (w.hwnd, tick as usize)
    };
    // SAFETY: hwnd is a live progress bar; raises no notifications.
    unsafe {
        SendMessageW(hwnd, PBM_SETPOS, Some(WPARAM(tick)), None);
    }
}

/// Switch a progress bar in or out of marquee mode. The PBS_MARQUEE style
/// bit must be present before PBM_SETMARQUEE starts the animation; leaving
/// marquee restores the most recent determinate value.
pub(super) fn set_progress_marquee(shared: &Rc<Shared>, id: WidgetId, on: bool) {
    let hwnd = {
        let st = shared.state.borrow();
        match st.widgets.get(&id.0) {
            Some(w) => w.hwnd,
            None => return,
        }
    };
    // SAFETY: hwnd is a live progress bar; PBS_* bits may be swapped after
    // creation. Raises no core-visible events.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let with_marquee = if on {
            style | PBS_MARQUEE as isize
        } else {
            style & !(PBS_MARQUEE as isize)
        };
        if with_marquee != style {
            SetWindowLongPtrW(hwnd, GWL_STYLE, with_marquee);
        }
        SendMessageW(
            hwnd,
            PBM_SETMARQUEE,
            Some(WPARAM(on as usize)),
            Some(LPARAM(0)),
        );
    }
    if !on {
        update_progress_pos(shared, id);
    }
}

/// Replace a combobox's option list. The current selection is kept when its
/// index is still in range, clamped to the last item otherwise, and falls
/// back to the first item when there was no selection — all silently:
/// CB_SETCURSEL raises no CBN_SELCHANGE, so the core never sees an echo.
pub(super) fn apply_select_items(hwnd: HWND, items: &[String]) {
    // SAFETY: hwnd is a live combobox; the added strings are copied by the
    // control during CB_ADDSTRING.
    unsafe {
        let old = SendMessageW(hwnd, CB_GETCURSEL, None, None).0;
        SendMessageW(hwnd, CB_RESETCONTENT, None, None);
        for item in items {
            let item_w = wide(item);
            SendMessageW(
                hwnd,
                CB_ADDSTRING,
                None,
                Some(LPARAM(item_w.as_ptr() as isize)),
            );
        }
        if !items.is_empty() {
            let sel = if old < 0 {
                0
            } else {
                (old as usize).min(items.len() - 1)
            };
            SendMessageW(hwnd, CB_SETCURSEL, Some(WPARAM(sel)), None);
        }
    }
}

/// Rebuild a radio group's owner-managed rows for a new item list. The
/// current selection is kept when its index is still in range, clamped to
/// the last item otherwise (the first when the list empties) — silently:
/// BM_SETCHECK raises no BN_CLICKED, so the core never sees an echo.
pub(super) fn apply_radio_items(shared: &Rc<Shared>, id: WidgetId, items: Vec<String>) {
    let (group_hwnd, old_buttons, selected, enabled) = {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.widgets.get_mut(&id.0) else {
            return;
        };
        let group_hwnd = w.hwnd;
        let Some(r) = w.radio.as_mut() else {
            return;
        };
        let selected = if items.is_empty() {
            0
        } else {
            r.selected.min(items.len() - 1)
        };
        r.selected = selected;
        r.items = items.clone();
        (
            group_hwnd,
            std::mem::take(&mut r.buttons),
            selected,
            r.enabled,
        )
    };
    // SAFETY: old rows are live children of the group container.
    unsafe {
        for button in old_buttons {
            let _ = DestroyWindow(button);
        }
    }
    let mut buttons = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        // Same '&' mnemonic escaping as Button/Checkbox text.
        let text_w = wide(&item.replace('&', "&&"));
        // Owner-managed BS_RADIOBUTTON (not AUTO): WS_GROUP tab-order
        // grouping is unreliable with interleaved siblings, so `group_proc`
        // sets the check states itself. SAFETY: stock BUTTON class;
        // group_hwnd is live; text_w outlives the call.
        let created = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                WC_BUTTON,
                PCWSTR(text_w.as_ptr()),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_RADIOBUTTON as u32),
                0,
                0,
                0,
                0,
                Some(group_hwnd),
                None,
                Some(shared.hinstance),
                None,
            )
        };
        let Ok(button) = created else {
            continue; // a missing row degrades the group but breaks nothing
        };
        let check = if i == selected {
            BST_CHECKED
        } else {
            BST_UNCHECKED
        };
        // SAFETY: button is live; BM_SETCHECK/EnableWindow raise no
        // core-visible events.
        unsafe {
            SendMessageW(button, BM_SETCHECK, Some(WPARAM(check.0 as usize)), None);
            let _ = EnableWindow(button, enabled);
        }
        buttons.push(button);
    }
    if let Some(r) = shared
        .state
        .borrow_mut()
        .widgets
        .get_mut(&id.0)
        .and_then(|w| w.radio.as_mut())
    {
        r.buttons = buttons;
    }
    layout_radio_rows(shared, id);
    apply_font(shared, id);
}

/// Position a radio group's rows inside its frame: pitch = height / n with
/// the remainder spread by integer division (mechanical, per the contract —
/// the backend holds no layout logic). Row coordinates are relative to the
/// group container, so scroll offsets never apply.
pub(super) fn layout_radio_rows(shared: &Rc<Shared>, id: WidgetId) {
    let (buttons, frame, dpi) = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        let Some(r) = w.radio.as_ref() else {
            return;
        };
        let dpi = st.windows.get(&w.window.0).map(|d| d.dpi).unwrap_or(96);
        (r.buttons.clone(), w.frame, dpi)
    };
    let n = buttons.len() as i32;
    if n == 0 {
        return;
    }
    let width = to_px(frame.width, dpi);
    let height = to_px(frame.height, dpi);
    for (i, button) in buttons.iter().enumerate() {
        let i = i as i32;
        let y0 = height * i / n;
        let y1 = height * (i + 1) / n;
        // SAFETY: button is a live child of the group container.
        unsafe {
            let _ = MoveWindow(*button, 0, y0, width, y1 - y0, true);
        }
    }
}

/// Re-derive a divider's etched type bit from its frame's orientation:
/// width >= height is a horizontal rule, otherwise vertical (contract).
pub(super) fn update_divider_style(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, horizontal) = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        (w.hwnd, w.frame.width >= w.frame.height)
    };
    let bits = if horizontal {
        SS_ETCHEDHORZ
    } else {
        SS_ETCHEDVERT
    };
    // SAFETY: hwnd is a live STATIC; the SS_TYPE bits may be swapped after
    // creation, followed by a repaint.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let with_type = (style & !(SS_TYPEMASK.0 as isize)) | bits.0 as isize;
        if with_type != style {
            SetWindowLongPtrW(hwnd, GWL_STYLE, with_type);
            let _ = InvalidateRect(Some(hwnd), None, true);
        }
    }
}

/// Clamp to an inclusive range, tolerating a degenerate `max <= min` (the
/// min wins, mirroring the trackbar's `max > min` guards).
pub(super) fn clamp_range(value: f64, min: f64, max: f64) -> f64 {
    if max > min {
        value.max(min).min(max)
    } else {
        min
    }
}

/// Push a NumberInput's committed value into its EDIT. The write is
/// EN_CHANGE-suppressed and skipped when the text already matches (caret
/// safety, same guard as the controlled-input rule). Rust's `f64` Display
/// is shortest-round-trip, so the text stays trailing-zero-free.
pub(super) fn update_number_display(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, value) = {
        let st = shared.state.borrow();
        match st.widgets.get(&id.0) {
            Some(w) => (w.hwnd, w.value),
            None => return,
        }
    };
    let text = format!("{value}");
    if get_window_text(hwnd) != text {
        set_text(shared, hwnd, &text);
    }
}

/// Commit a NumberInput's typed text (Enter or focus loss): parseable input
/// is clamped to the range, stored, redisplayed, and emitted; unparsable
/// input reverts the display to the last committed value with no event.
/// The EDIT's modify flag gates the whole thing, so focus churn without an
/// actual edit stays silent (programmatic rewrites clear the flag — a
/// WM_SETTEXT resets it).
pub(super) fn commit_number_edit(shared: &Rc<Shared>, id: WidgetId) {
    let hwnd = {
        let st = shared.state.borrow();
        match st.widgets.get(&id.0) {
            Some(w) if w.kind == WidgetKind::NumberInput => w.hwnd,
            _ => return,
        }
    };
    // SAFETY: hwnd is a live EDIT; these messages raise no notifications.
    let modified = unsafe { SendMessageW(hwnd, EM_GETMODIFY, None, None) }.0 != 0;
    if !modified {
        return;
    }
    // SAFETY: as above.
    unsafe {
        SendMessageW(hwnd, EM_SETMODIFY, Some(WPARAM(0)), None);
    }
    match get_window_text(hwnd).trim().parse::<f64>() {
        Ok(value) if value.is_finite() => {
            let value = {
                let mut st = shared.state.borrow_mut();
                let Some(w) = st.widgets.get_mut(&id.0) else {
                    return;
                };
                w.value = clamp_range(value, w.min, w.max);
                w.value
            };
            update_number_display(shared, id);
            dispatch_event(shared, Event::ValueChanged { id, value });
        }
        _ => update_number_display(shared, id), // revert, no event
    }
}

/// Apply an up-down arrow click: absorb any uncommitted typed text first
/// (so the arrows step what the user sees), then step the committed value
/// by `delta * step`, clamped to the range. A click that lands where the
/// value already is (at a bound) emits nothing, matching the reference
/// backend's `spin`.
pub(super) fn spin_number(shared: &Rc<Shared>, id: WidgetId, delta: i32) {
    commit_number_edit(shared, id);
    let stepped = {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.widgets.get_mut(&id.0) else {
            return;
        };
        let Some(n) = w.number.as_ref() else {
            return;
        };
        let value = clamp_range(w.value + f64::from(delta) * n.step, w.min, w.max);
        if value == w.value {
            None
        } else {
            w.value = value;
            Some(value)
        }
    };
    if let Some(value) = stepped {
        update_number_display(shared, id);
        dispatch_event(shared, Event::ValueChanged { id, value });
    }
}

pub(super) fn destroy_widget(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, image_bitmap, updown) = {
        let mut st = shared.state.borrow_mut();
        match st.widgets.remove(&id.0) {
            Some(w) => {
                st.widget_ids.remove(&key(w.hwnd));
                let updown = w.number.as_ref().map(|n| n.updown);
                if let Some(u) = updown {
                    st.widget_ids.remove(&key(u));
                }
                (w.hwnd, w.image.map(|img| img.hbitmap), updown)
            }
            None => {
                debug_assert!(false, "Destroy for unknown widget {id}");
                return;
            }
        }
    };
    // SAFETY: hwnd is a child window owned by this backend. WM_NCDESTROY
    // releases any Rc the window holds (scroll/group class / edit subclass).
    // Radio rows are children of the group container and die with it; a
    // NumberInput's up-down is a *sibling* of the EDIT and must go
    // explicitly. The image DIB stays ours (the STATIC only ever owns its
    // own alpha copy), so it is deleted once the control no longer
    // references it.
    unsafe {
        if let Some(updown) = updown {
            let _ = DestroyWindow(updown);
        }
        let _ = DestroyWindow(hwnd);
        if let Some(hbitmap) = image_bitmap {
            if !hbitmap.0.is_null() {
                let _ = DeleteObject(hbitmap.into());
            }
        }
    }
}
