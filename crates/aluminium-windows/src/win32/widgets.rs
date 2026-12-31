//! Widget creation, props, and destruction.

use std::ffi::c_void;
use std::rc::Rc;

use aluminium_core::layout::RADIO_ROW_GAP;
use aluminium_core::protocol::{
    ButtonRole, ButtonStyle, CornerRadii, Event, Figures, FontFamily, ImageFit, LinearGradient,
    ModalToolbar, NativeParent, PointerMask, Prop, Rect, ScrollBars, Size, TextAlign, Truncation,
    WidgetId, WidgetKind,
};
use aluminium_core::AluError;

use super::a11y;
use super::comctl::comctl32;
use super::dispatch::dispatch_event;
use super::images::{prune_image_cache, refresh_image};
use super::order::place;
use super::palette::{composite, resolve, Palette};
use super::pointer::hover_prop_changed;
use super::set_aside::Began;
use super::state::{
    A11yData, ImageData, NumberData, RadioData, ScrollData, Shared, State, WidgetData,
};
use super::subclass::{edit_proc, number_edit_proc, text_area_proc};
use super::text::{create_font, get_window_text, text_metrics};
use super::tooltip::{remove_tooltip, set_tooltip};
use super::util::{colorref, key, static_style_bits, wide};
use super::widget_look::theme_subtree;
use super::{
    ALU_ES_PASSWORD, ALU_GROUP_CLASS, ALU_SCROLL_CLASS, ALU_SURFACE_CLASS, PROGRESS_TICKS,
    SLIDER_TICKS, UPDOWN_RANGE,
};
use crate::logic::{
    clamp_range, clamp_selection, commit_number, format_number, radio_row_rects, step_number,
    to_pt, to_px, WheelAccumulator,
};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateSolidBrush, DeleteDC, DeleteObject, InvalidateRect, RedrawWindow,
    HBITMAP, HBRUSH, HFONT, RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE,
};
use windows::Win32::System::SystemServices::{
    SS_BITMAP, SS_ETCHEDHORZ, SS_ETCHEDVERT, SS_REALSIZECONTROL, SS_TYPEMASK,
};
use windows::Win32::UI::Controls::{
    BCM_GETIDEALSIZE, BST_CHECKED, BST_UNCHECKED, EM_GETMODIFY, EM_GETSEL, EM_SETCUEBANNER,
    EM_SETMODIFY, EM_SETSEL, PBM_SETMARQUEE, PBM_SETPOS, PBM_SETRANGE32, PBS_MARQUEE,
    PROGRESS_CLASSW, TBM_SETPOS, TBM_SETRANGEMAX, TBM_SETRANGEMIN, TBS_HORZ, TRACKBAR_CLASSW,
    UDM_SETBUDDY, UDM_SETPOS32, UDM_SETRANGE32, UDS_ALIGNRIGHT, UDS_ARROWKEYS, UPDOWN_CLASSW,
    WC_BUTTON, WC_COMBOBOX, WC_EDIT, WC_STATIC,
};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW,
    SendMessageW, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, BM_SETCHECK,
    BS_AUTOCHECKBOX, BS_PUSHBUTTON, BS_RADIOBUTTON, CBS_DROPDOWNLIST, CB_ADDSTRING, CB_GETCOUNT,
    CB_GETCURSEL, CB_GETITEMHEIGHT, CB_RESETCONTENT, CB_SETCURSEL, CB_SETITEMHEIGHT,
    ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_WANTRETURN, GWL_STYLE, SWP_NOACTIVATE,
    SWP_NOZORDER, SW_HIDE, SW_SHOWNA, WINDOW_EX_STYLE, WINDOW_STYLE, WM_SETFONT, WS_BORDER,
    WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_CONTROLPARENT, WS_GROUP, WS_TABSTOP,
    WS_VISIBLE, WS_VSCROLL,
};

pub(super) fn create_widget(
    shared: &Rc<Shared>,
    id: WidgetId,
    kind: WidgetKind,
    parent: NativeParent,
    props: Vec<Prop>,
    before: Option<WidgetId>,
) -> Result<(), AluError> {
    let resolved = {
        let st = shared.state.borrow();
        match parent {
            NativeParent::Window(w) => st.shell.windows.get(&w.0).map(|d| (d.hwnd, w)),
            NativeParent::ScrollContent(s) => {
                st.content.widgets.get(&s.0).map(|d| (d.hwnd, d.window))
            }
            NativeParent::SurfaceContent(s) => {
                st.content.widgets.get(&s.0).map(|d| (d.hwnd, d.window))
            }
            // A hosted cell is a child of the table's body, which clips it
            // to the rows (`table/mod.rs`).
            NativeParent::TableCell(cell) => st.content.widgets.get(&cell.table.0).and_then(|d| {
                let body = super::table::read(shared, cell.table, |t| t.body)?;
                (!body.0.is_null()).then_some((body, d.window))
            }),
            other => {
                // No parent HWND to attach to: the widget is not created,
                // and every later mutation for it (or for children of its
                // content area) is dropped by `SkippedWidgets`.
                aluminium_core::unhandled!("win32", "NativeParent", &other);
                drop(st);
                shared.state.borrow_mut().content.skipped.skip(id);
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
            WS_CHILD
                | WS_VISIBLE
                | WINDOW_STYLE(static_style_bits(
                    TextAlign::Start,
                    false,
                    Truncation::None,
                    0,
                )),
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
        // No WS_VSCROLL: the scroll bar is the drawn overlay one
        // (`overlay_scroll.rs`), which takes no gutter.
        WidgetKind::Scroll => (ALU_SCROLL_CLASS, WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN),
        WidgetKind::TextArea => (
            WC_EDIT,
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_BORDER
                | WS_VSCROLL
                | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32),
        ),
        // SS_REALSIZECONTROL: a bitmap STATIC otherwise resizes itself to
        // its bitmap on every STM_SETIMAGE, to 0x0 for an image that failed
        // to load (or has no source yet), undoing the core's frame. The
        // DIB is rendered at the frame's pixel size, so nothing stretches.
        WidgetKind::Image => (
            WC_STATIC,
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_BITMAP.0 | SS_REALSIZECONTROL.0),
        ),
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
        // `WS_CLIPSIBLINGS`: a surface paints its whole rect, so without it
        // a backdrop at the bottom of the z-order paints over the rows that
        // lie on it whenever it repaints after them.
        WidgetKind::Surface => (
            ALU_SURFACE_CLASS,
            WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
        ),
        // Drawn with Direct2D by the surface class (`draw.rs`).
        WidgetKind::Shape => (ALU_SURFACE_CLASS, WS_CHILD | WS_VISIBLE),
        // WS-5E: a host for the WebView2 controller (`web_view.rs`), and a
        // read-only EDIT (`log_view.rs`).
        WidgetKind::WebView if super::web_view::register_class(shared.kit.hinstance) => {
            (super::web_view::HOST_CLASS, super::web_view::style())
        }
        WidgetKind::LogView => (
            WC_EDIT,
            super::log_view::style(super::log_view::wraps(&props)),
        ),
        // W6-F: drawn by the backend (`table/`).
        WidgetKind::Table => (
            super::table::TABLE_CLASS,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_CLIPCHILDREN,
        ),
        // W6-J: drawn by the backend (`cell_grid/`), no scroll bar of its
        // own (a drawn indicator over the cells takes no column).
        WidgetKind::CellGrid => (
            super::cell_grid::GRID_CLASS,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
        ),
        // An empty STATIC keeps the id valid for the frames, props and
        // destroy the core will still send for it.
        other => {
            aluminium_core::unhandled!("win32", "WidgetKind", &other);
            (WC_STATIC, WS_CHILD | WS_VISIBLE)
        }
    };
    // An editor in a text field's themed chrome draws no frame of its own,
    // nor does a borderless one (`Prop::Borderless`, decided at creation as
    // `WS_BORDER` is: see `in_field_chrome`).
    let borderless = props.iter().any(|p| matches!(p, Prop::Borderless(true)));
    let frameless =
        is_editor(kind) && (borderless || in_field_chrome(&shared.state.borrow(), parent));
    // Any other editor gets Fluent's text box frame, drawn by the backend
    // around its client area (`field_frame.rs`) in place of the classic
    // black border; a text area's scroll bar is the drawn overlay one
    // (R5-W11, R5-W12).
    let drawn_frame = is_editor(kind) && !frameless;
    let style = if frameless || drawn_frame {
        style & !WS_BORDER
    } else {
        style
    };
    // Scroll bars: Fluent's overlay ones unless the app asks for the
    // classic bar (`ScrollBars::Classic`). A text area's is decided at
    // creation, as `WS_BORDER` is: an EDIT reads its style once.
    let scroll_bars = ScrollBars::of(&props);
    let classic_bars = matches!(kind, WidgetKind::Scroll | WidgetKind::TextArea)
        && scroll_bars == ScrollBars::Classic;
    let style = match (kind, classic_bars) {
        (WidgetKind::TextArea, false) => style & !WS_VSCROLL,
        (WidgetKind::Scroll, true) => style | WS_VSCROLL,
        _ => style,
    };

    // Scroll and radio-group containers use our own classes and need the
    // shared state pointer (same WM_NCCREATE/WM_NCDESTROY protocol as
    // top-level windows).
    let container = matches!(
        kind,
        WidgetKind::Scroll
            | WidgetKind::RadioGroup
            | WidgetKind::Surface
            | WidgetKind::Shape
            | WidgetKind::Table
            | WidgetKind::CellGrid
    );
    let create_params = container.then(|| Rc::into_raw(shared.clone()) as *const c_void);
    // The web view host keeps the shared state as the containers do.
    let web_host = kind == WidgetKind::WebView && class == super::web_view::HOST_CLASS;
    let create_params =
        create_params.or_else(|| web_host.then(|| super::web_view::create_params(shared)));
    // Containers are control parents, so the dialog manager's Tab and
    // arrow-key navigation descends into them. A cell grid keeps the
    // shared state as they do but has no children: it is a tab stop.
    let ex_style = if container && kind != WidgetKind::CellGrid {
        WS_EX_CONTROLPARENT
    } else {
        WINDOW_EX_STYLE(0)
    };
    // SAFETY: class names are registered or stock control classes;
    // parent_hwnd is live. The frame arrives via SetFrame in the same batch,
    // so the control starts at 0,0 with zero size.
    let created = unsafe {
        CreateWindowExW(
            ex_style,
            class,
            PCWSTR::null(),
            // Whatever lies over a control stays visible when the control
            // repaints.
            style | WS_CLIPSIBLINGS,
            0,
            0,
            0,
            0,
            Some(parent_hwnd),
            None,
            Some(shared.kit.hinstance),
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
    super::input_method::widget_created(kind, hwnd);
    if frameless {
        super::widget_procs::set_frameless(hwnd);
    }
    if drawn_frame {
        super::field_frame::set_drawn_frame(hwnd);
    }

    {
        let mut st = shared.state.borrow_mut();
        st.content.widgets.insert(
            id.0,
            WidgetData {
                hwnd,
                field_chrome: false,
                indicator: HWND::default(),
                classic_bars,
                scroll_bars,
                tab_key: Default::default(),
                kind,
                parent,
                window,
                frame: Rect::default(),
                selection: -1,
                font_size: shared.kit.body_size,
                weight: 400,
                family: FontFamily::System,
                figures: Figures::Proportional,
                color: None,
                align: TextAlign::Start,
                wrap: false,
                min: 0.0,
                max: 1.0,
                value: 0.0,
                slider_step: 0.0,
                indeterminate: false,
                scroll: (kind == WidgetKind::Scroll).then(|| ScrollData {
                    offset_px: 0,
                    content: Size::default(),
                    wheel: WheelAccumulator::default(),
                }),
                image: (kind == WidgetKind::Image).then(|| ImageData {
                    source: String::new(),
                    fit: ImageFit::default(),
                    hbitmap: HBITMAP::default(),
                    size_px: (0, 0),
                    behind: None,
                    symbol: None,
                    tint: None,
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
                surface_fill: None,
                surface_brush: HBRUSH::default(),
                surface_px: (0, 0),
                border_color: None,
                border_width: 0.0,
                color_value: None,
                background_value: None,
                border_value: None,
                hidden: false,
                backdrop: false,
                tooltip: String::new(),
                button_role: ButtonRole::Normal,
                button_style: ButtonStyle::Bordered,
                modal: false,
                modal_toolbar: ModalToolbar::default(),
                key_equivalent: None,
                truncation: Truncation::None,
                line_limit: 0,
                line_height: None,
                rendered: None,
                focusable: false,
                clickable: false,
                hoverable: false,
                context_menu: false,
                pointer_mask: PointerMask::NONE,
                radii: Default::default(),
                shadow: None,
                opacity: 1.0,
                shape: (kind == WidgetKind::Shape).then(Default::default),
                presented: None,
                framed: false,
                cursor: None,
                capture: None,
                last_pointer: (0.0, 0.0),
                last_move: None,
                clicks: Default::default(),
                hovered: false,
                pressed: false,
                a11y: A11yData::default(),
                composing: false,
                held_text: None,
                ime_result: false,
                ime_ending: false,
                end_queued: false,
                value_queued: false,
            },
        );
        st.content.widget_ids.insert(key(hwnd), id);
    }

    match kind {
        // Its body and its state, before its props arrive.
        WidgetKind::Table => super::table::created(shared, id, hwnd, window),
        WidgetKind::CellGrid => super::cell_grid::created(shared, id, hwnd, window),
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
        WidgetKind::Divider => {
            // Painted in Fluent's divider colour, not the etched line's
            // system grey (R5-W18, `divider.rs`).
            super::divider::install(shared, hwnd, id);
        }
        WidgetKind::Label => {
            // Paints itself when wrapping to a line limit with a final
            // ellipsis; otherwise the STATIC draws it.
            super::label_paint::install(shared, hwnd, id);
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
        WidgetKind::Switch => {
            // Drawn as a Fluent toggle switch (`switch.rs`).
            let procedure = Some(super::switch::switch_proc as _);
            super::button::install(shared, hwnd, id.0 as usize, procedure);
        }
        WidgetKind::Button => {
            // Drawn as a WinUI button (`button.rs`).
            let procedure = Some(super::button::button_proc as _);
            super::button::install(shared, hwnd, id.0 as usize, procedure);
        }
        WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::TextArea => {
            // Subclass for IME composition, and on single-line inputs to
            // catch plain Enter (VK_RETURN -> Event::Submitted). A
            // TextArea's subclass leaves Enter alone: it has no Submitted
            // event, and Enter inserts a newline (ES_WANTRETURN).
            let proc_ = if kind == WidgetKind::TextArea {
                text_area_proc
            } else {
                edit_proc
            };
            let raw = Rc::into_raw(shared.clone());
            // SAFETY: the procedure is 'static; `raw` stays valid until the
            // subclass releases it in WM_NCDESTROY.
            let installed = unsafe {
                comctl32().set_window_subclass(hwnd, Some(proc_), id.0 as usize, raw as usize)
            };
            if !installed {
                // Subclass not installed: Enter-submit and composition
                // tracking are unavailable but the control still works.
                // Reclaim the reference.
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
                    WS_CHILD
                        | WS_VISIBLE
                        | WS_CLIPSIBLINGS
                        | WINDOW_STYLE(UDS_ALIGNRIGHT | UDS_ARROWKEYS),
                    0,
                    0,
                    0,
                    0,
                    Some(parent_hwnd),
                    None,
                    Some(shared.kit.hinstance),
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
                if let Some(n) = st
                    .content
                    .widgets
                    .get_mut(&id.0)
                    .and_then(|w| w.number.as_mut())
                {
                    n.updown = updown;
                }
                st.content.widget_ids.insert(key(updown), id);
            }
            // Drawn as Fluent's spin buttons (`spin.rs`); without the
            // subclass it keeps comctl32's look.
            super::spin::install(shared, updown, id.0);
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
                comctl32().set_window_subclass(
                    hwnd,
                    Some(number_edit_proc),
                    id.0 as usize,
                    raw as usize,
                )
            };
            if !installed {
                // Enter-commit unavailable; focus-loss commits still work.
                // SAFETY: `raw` came from Rc::into_raw above and was not
                // handed to the subclass.
                unsafe { drop(Rc::from_raw(raw)) };
            }
        }
        WidgetKind::WebView if web_host => super::web_view::created(shared, id, hwnd),
        WidgetKind::LogView => super::log_view::created(shared, id, hwnd),
        _ => {}
    }

    // Outside every subclass above that paints.
    super::clipping::install(shared, hwnd, id, kind);

    // Document order among its siblings (z-order; see `order.rs`), with a
    // NumberInput's up-down kept directly below its EDIT.
    place(shared, id, before);
    for prop in props {
        apply_prop(shared, id, prop);
    }
    if kind == WidgetKind::LogView {
        super::log_view::props_applied(shared, id);
    }
    if kind == WidgetKind::NumberInput {
        // Whatever Value/Range did (or did not) arrive, the EDIT starts
        // out showing the committed value.
        update_number_display(shared, id);
    }
    if kind == WidgetKind::Surface {
        // A surface without a background shows its parent surface's.
        refresh_surface_fill(shared, id);
    }
    apply_font(shared, id);
    // Annotations the kind needs even without accessibility props.
    a11y::refresh(shared, id);
    theme_for_window(shared, id);
    Ok(())
}

/// Whether the widgets in `parent` sit in a text field's themed chrome:
/// the core's field chrome (`controls::field`) is a presentational group
/// surface (`a11y::is_presentational`: an unnamed `Group` with no
/// behaviour of its own), known from its `Create`. Decided by that shape,
/// not its paint: a theme may leave the resting chrome transparent and
/// borderless and paint a border only on focus. An editor there is created
/// without `WS_BORDER`, so it draws no frame of its own; inside any other
/// surface (a dialog panel, a card, a named group) it keeps it.
/// Decided at creation: an `EDIT` created with `WS_BORDER` drops the style
/// and draws the border inside its client area itself, which a later
/// style change does not undo.
fn in_field_chrome(st: &State, parent: NativeParent) -> bool {
    let NativeParent::SurfaceContent(s) = parent else {
        return false;
    };
    st.content.widgets.get(&s.0).is_some_and(is_field_chrome)
}

fn is_field_chrome(w: &WidgetData) -> bool {
    a11y::is_presentational(w)
}

/// The text editors (inputs, text areas) among widget kinds.
fn is_editor(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::TextInput
            | WidgetKind::SecureInput
            | WidgetKind::TextArea
            | WidgetKind::NumberInput
    )
}

pub(super) fn apply_prop(shared: &Rc<Shared>, id: WidgetId, prop: Prop) {
    let (hwnd, kind) = {
        let st = shared.state.borrow();
        match st.content.widgets.get(&id.0) {
            Some(w) => (w.hwnd, w.kind),
            None => {
                debug_assert!(false, "SetProp for unknown widget {id}");
                return;
            }
        }
    };
    use WidgetKind as K;
    // A themed control's state on its outer surface, and the accessibility
    // states of any widget, are UI Automation annotations (`a11y.rs`).
    if super::a11y::is_state_prop(kind, &prop) {
        let enabled = matches!((kind, &prop), (K::Surface, Prop::Enabled(_)));
        super::a11y::apply_state(shared, id, prop);
        if enabled {
            enable_surface(shared, id);
        }
        return;
    }
    if kind == K::Table && super::table::prop(shared, id, &prop) {
        return;
    }
    if kind == K::CellGrid && super::cell_grid::prop(shared, id, &prop) {
        return;
    }
    match prop {
        Prop::Text(text) => match kind {
            K::Label => {
                set_text(shared, hwnd, &text);
                // The accessible name of a label with '&' (`a11y.rs`).
                a11y::refresh(shared, id);
            }
            // BUTTON-class controls always treat '&' as a mnemonic prefix
            // (there is no SS_NOPREFIX equivalent), so double it to render
            // literally; the measurer uses DT_NOPREFIX on the unescaped
            // text, which matches what the control then draws.
            K::Button | K::Checkbox => set_text(shared, hwnd, &text.replace('&', "&&")),
            // The marked-text guard: a programmatic Text never lands while
            // the input method is composing. It is held (the latest
            // replaces an earlier one) and discarded when the composition
            // ends, which reports `discarded_text` (`subclass.rs`). So is one
            // that comes before the core has heard of that end.
            K::TextInput | K::SecureInput | K::TextArea if holds_text(shared, id) => {
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.held_text = Some(text);
                }
            }
            // Controlled-input rule: writing a value the control already
            // holds must not move the caret — skip entirely (guard).
            K::TextInput | K::SecureInput if get_window_text(hwnd) != text => {
                set_edit_text(shared, hwnd, &text)
            }
            // Same controlled-input rule; multi-line EDITs store CRLF line
            // breaks while the protocol carries LF, so compare and write in
            // the control's own convention.
            K::TextArea if get_window_text(hwnd).replace("\r\n", "\n") != text => {
                set_edit_text(
                    shared,
                    hwnd,
                    &text.replace("\r\n", "\n").replace('\n', "\r\n"),
                );
            }
            K::LogView => super::log_view::set_text(shared, id, &text),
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
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.value = value;
                }
                if kind == K::Slider {
                    update_trackbar_pos(shared, id);
                } else {
                    update_progress_pos(shared, id);
                }
            } else if kind == K::NumberInput {
                // The user has committed a number the core has not heard yet:
                // it wins, as a committed composition does.
                let queued = shared
                    .state
                    .borrow()
                    .content
                    .widgets
                    .get(&id.0)
                    .is_some_and(|w| w.value_queued);
                if queued {
                    return;
                }
                // Clamped to the range on application (reference behavior);
                // the display write is EN_CHANGE-suppressed, so nothing
                // echoes.
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.value = clamp_range(value, w.min, w.max);
                }
                update_number_display(shared, id);
            }
        }
        Prop::Range { min, max } => {
            if matches!(kind, K::Slider | K::ProgressBar) {
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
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
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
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
                    | K::Table
                    | K::CellGrid
            ) {
                // Composites also toggle their satellite HWNDs: the radio
                // rows must gray out (a disabled container alone blocks
                // input but doesn't repaint them) and the up-down must stop
                // spinning.
                let satellites = {
                    let mut st = shared.state.borrow_mut();
                    match st.content.widgets.get_mut(&id.0) {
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
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.font_size = size;
                }
                apply_font(shared, id);
            }
        }
        Prop::Bold(bold) => {
            if matches!(kind, K::Label | K::Button) {
                set_weight(shared, id, if bold { 700 } else { 400 });
            }
        }
        // Supersedes Bold (the later wins), so both write the one weight.
        Prop::FontWeight(weight) => {
            if kind == K::Label {
                set_weight(shared, id, weight.0);
            }
        }
        Prop::TextColor(color) => {
            if kind == K::Label {
                let mut st = shared.state.borrow_mut();
                let palette = st
                    .content
                    .widgets
                    .get(&id.0)
                    .map(|w| Palette::of(&st, w.window));
                if let (Some(w), Some(palette)) = (st.content.widgets.get_mut(&id.0), palette) {
                    w.color_value = color;
                    w.color = color.map(|c| resolve(c, palette));
                }
                drop(st);
                // The color takes effect in WM_CTLCOLORSTATIC; repaint now.
                // SAFETY: hwnd is live.
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, true);
                }
            }
        }
        Prop::Wrap(wrap) if kind == K::LogView => super::log_view::set_wrap(shared, id, wrap),
        Prop::Wrap(wrap) => {
            if kind == K::Label {
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.wrap = wrap;
                }
                update_label_style(shared, id);
            }
        }
        Prop::Align(align) => {
            if kind == K::Label {
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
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
                    .content
                    .widgets
                    .get_mut(&id.0)
                    .and_then(|w| w.image.as_mut())
                {
                    Some(img) if img.source != source || img.symbol.is_some() => {
                        img.source = source;
                        img.symbol = None;
                        true
                    }
                    _ => false,
                };
                if changed {
                    refresh_image(shared, id, true);
                    prune_image_cache(shared);
                }
            }
        }
        // A symbol is drawn from the core's bundled drawings
        // (`images::symbol_icon`), stroked in the tint (R5-W7).
        Prop::Symbol(name) => {
            if kind == K::Image {
                let changed = match shared
                    .state
                    .borrow_mut()
                    .content
                    .widgets
                    .get_mut(&id.0)
                    .and_then(|w| w.image.as_mut())
                {
                    Some(img) if img.symbol.as_deref() != Some(name.as_str()) => {
                        img.source.clear();
                        img.symbol = Some(name);
                        true
                    }
                    _ => false,
                };
                if changed {
                    refresh_image(shared, id, true);
                    prune_image_cache(shared);
                }
            }
        }
        Prop::ImageTint(tint) => {
            if kind == K::Image {
                if let Some(img) = shared
                    .state
                    .borrow_mut()
                    .content
                    .widgets
                    .get_mut(&id.0)
                    .and_then(|w| w.image.as_mut())
                {
                    img.tint = Some(tint);
                }
                refresh_image(shared, id, true);
            }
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
                    .content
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
            if matches!(kind, K::ProgressBar | K::Surface) {
                // A themed progress bar's surface keeps it for its range
                // provider (`uia_provider.rs`): indeterminate, no value.
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.indeterminate = on;
                }
            }
            if kind == K::ProgressBar {
                set_progress_marquee(shared, id, on);
            }
        }
        Prop::Items(items) => match kind {
            K::Select => {
                apply_select_items(shared, hwnd, &items);
                note_selection(shared, id);
            }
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
                        choose_item(shared, hwnd, sel);
                    }
                }
                note_selection(shared, id);
            }
            K::RadioGroup => {
                let picked = {
                    let mut st = shared.state.borrow_mut();
                    let Some(r) = st
                        .content
                        .widgets
                        .get_mut(&id.0)
                        .and_then(|w| w.radio.as_mut())
                    else {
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
                check_radio_rows(&picked.1, picked.0);
            }
            _ => {}
        },
        Prop::Step(step) => {
            if kind == K::Slider {
                // Applying it moves nothing: an applied value is shown as it
                // is, on a step or not (the contract's slider rules).
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.slider_step = if step.is_finite() && step > 0.0 {
                        step
                    } else {
                        0.0
                    };
                }
            } else if kind == K::NumberInput {
                if let Some(n) = shared
                    .state
                    .borrow_mut()
                    .content
                    .widgets
                    .get_mut(&id.0)
                    .and_then(|w| w.number.as_mut())
                {
                    n.step = step;
                }
            }
        }
        Prop::Background(color) => {
            if kind == K::Surface {
                let mut st = shared.state.borrow_mut();
                let palette = st
                    .content
                    .widgets
                    .get(&id.0)
                    .map(|w| Palette::of(&st, w.window));
                if let (Some(w), Some(palette)) = (st.content.widgets.get_mut(&id.0), palette) {
                    w.background_value = Some(color);
                    w.background = Some(resolve(color, palette));
                }
                drop(st);
                refresh_surface_fill(shared, id);
            }
        }
        Prop::BorderColor(color) => {
            let mut st = shared.state.borrow_mut();
            let palette = st
                .content
                .widgets
                .get(&id.0)
                .map(|w| Palette::of(&st, w.window));
            if let (Some(w), Some(palette)) = (st.content.widgets.get_mut(&id.0), palette) {
                if w.kind == K::Surface {
                    w.border_value = Some(color);
                    w.border_color = Some(resolve(color, palette));
                    outline_changed(w.hwnd);
                }
            }
        }
        Prop::BorderWidth(width) => {
            if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                if w.kind == K::Surface {
                    w.border_width = width.max(0.0);
                    outline_changed(w.hwnd);
                }
            }
        }
        Prop::CornerRadius(r) => set_radii(shared, id, CornerRadii::all(r)),
        Prop::CornerRadii(radii) => set_radii(shared, id, radii),
        Prop::Material(_) => {
            // No native material blur on Win32.
        }
        Prop::Shadow(shadow) => {
            if kind == K::Surface {
                let mut st = shared.state.borrow_mut();
                if let Some(w) = st.content.widgets.get_mut(&id.0) {
                    if w.shadow != shadow {
                        w.shadow = shadow;
                        let parent = w.parent;
                        super::behind::set_shadowed(&mut st, parent, id, shadow.is_some());
                        super::draw::repaint_shadow(&st, id.0);
                    }
                }
            }
        }
        Prop::Opacity(opacity) => {
            let opacity = if opacity.is_finite() {
                opacity.clamp(0.0, 1.0)
            } else {
                1.0
            };
            if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                w.opacity = opacity;
            }
            match kind {
                K::Surface => super::draw::apply_opacity(hwnd, opacity),
                // SAFETY: hwnd is a live shape window.
                K::Shape => unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                },
                _ => {}
            }
        }
        Prop::Path(_) | Prop::Fill(_) | Prop::Gradient(_) | Prop::Stroke(_) => {
            if let Some(shape) = shared
                .state
                .borrow_mut()
                .content
                .widgets
                .get_mut(&id.0)
                .and_then(|w| w.shape.as_mut())
            {
                match prop {
                    Prop::Path(path) => shape.path = path.validate().is_ok().then_some(path),
                    Prop::Fill(fill) => shape.fill = fill,
                    // An invalid one draws nothing, as an invalid path.
                    Prop::Gradient(g) => shape.gradient = g.filter(LinearGradient::is_valid),
                    Prop::Stroke(stroke) => shape.stroke = stroke,
                    _ => {}
                }
            }
            // SAFETY: hwnd is a live window of this thread.
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        // A registered family draws in its own face (`fonts.rs`), and is
        // sent again when it gains one: `apply_font` resolves it afresh.
        // TODO: implement MonoDigits; the built-in families draw in the
        // UI face on Win32.
        Prop::FontFamily(family) => {
            if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                w.family = family;
            }
            apply_font(shared, id);
        }
        Prop::Figures(figures) => {
            if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                w.figures = figures;
            }
            apply_font(shared, id);
        }
        Prop::Clickable(on) => {
            if kind == K::Surface {
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.clickable = on;
                    if !on {
                        w.pressed = false;
                    }
                }
                a11y::refresh(shared, id);
            }
        }
        Prop::Hoverable(on) => {
            if kind == K::Surface {
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.hoverable = on;
                }
                hover_prop_changed(shared, id);
            }
        }
        Prop::Focusable(on) => {
            if kind == K::Surface {
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.focusable = on;
                }
                // A focusable surface is a tab stop for the dialog manager.
                set_style_bit(hwnd, WS_TABSTOP.0, on);
                enable_surface(shared, id);
                // A focusable group is an element, no longer presentational.
                a11y::refresh(shared, id);
            }
        }
        Prop::Hidden(hidden) => {
            set_hidden(shared, id, hidden);
            super::draw::shadow_changed(&shared.state.borrow(), id.0);
            super::behind::repaint_over(&shared.state.borrow(), id, None);
            hover_prop_changed(shared, id);
            if hidden {
                super::menus::close_out_of_reach(shared);
                super::pointer::capture_hidden(shared);
            }
        }
        Prop::PointerEvents(mask) => {
            if matches!(kind, K::Surface | K::Shape) {
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.pointer_mask = mask;
                }
                // Pointer handlers make a group an element (presentational).
                a11y::refresh(shared, id);
            }
        }
        Prop::Cursor(cursor) => {
            if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                w.cursor = Some(cursor);
            }
        }
        Prop::ContextMenu(on) => {
            // Text inputs keep the EDIT's own editing menu (it handles
            // WM_CONTEXTMENU itself), as the contract asks.
            if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                w.context_menu = on;
            }
        }
        Prop::Tooltip(text) => set_tooltip(shared, id, text),
        // A clickable surface takes a role too (`surface_button_roles`).
        Prop::ButtonRole(role) => {
            if matches!(kind, K::Button | K::Surface) {
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.button_role = role;
                }
                // The default button has the platform's emphasis, unless a
                // focused push button holds it, and the accent fill.
                super::widget_keys::sync_default_emphasis(shared);
                super::button::redraw(shared, id);
            }
        }
        Prop::Modal(on) => {
            if kind == K::Surface {
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.modal = on;
                }
                let modals = &mut shared.state.borrow_mut().content.modals;
                match on {
                    true => modals.insert(id.0),
                    false => modals.remove(&id.0),
                };
                super::widget_keys::sync_default_emphasis(shared);
            }
        }
        Prop::ModalToolbar(toolbar) => {
            if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                w.modal_toolbar = toolbar;
            }
        }
        // A clickable surface (a themed button) takes one too
        // (`surface_key_equivalents`).
        Prop::KeyEquivalent(shortcut) => {
            if matches!(kind, K::Button | K::Surface) {
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.key_equivalent = Some(shortcut);
                }
            }
        }
        Prop::LineHeight(line_height) => {
            if kind == K::Label {
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.line_height = line_height;
                }
                // Painted by `label_paint` while it is not the natural one.
                // SAFETY: hwnd is a live label of this thread.
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, true);
                }
            }
        }
        Prop::LineLimit(lines) => {
            if kind == K::Label {
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.line_limit = lines;
                }
                update_label_style(shared, id);
            }
        }
        Prop::Truncation(truncation) => {
            let known = matches!(
                truncation,
                Truncation::None | Truncation::End | Truncation::Middle
            );
            if !known {
                aluminium_core::unhandled!("win32", "Truncation", &truncation);
            }
            if known && kind == K::Label {
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.truncation = truncation;
                }
                update_label_style(shared, id);
            }
        }
        // Read from the `Create` props, where the EDIT's border is decided
        // (`create_widget`); an EDIT cannot change it afterwards, and the
        // core sets it once, when the editor is built.
        Prop::Borderless(_) if is_editor(kind) => {}
        // A themed field's chrome: the editor inside it is still found by
        // the chrome's shape (`in_field_chrome`) until that rule reads this
        // marker. The marker draws the chrome's bottom stroke and keeps
        // the editor inside its border.
        Prop::FieldChrome(on) => {
            if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                w.field_chrome = on;
            }
            // SAFETY: a live window of this thread.
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false);
            }
        }
        Prop::ScrollBars(bars) => set_scroll_bars(shared, id, hwnd, bars),
        Prop::TextTabKey(tab) => {
            if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                w.tab_key = tab.known();
            }
        }
        Prop::Backdrop(backdrop) => {
            let changed = super::order::set_backdrop(&mut shared.state.borrow_mut(), id, backdrop);
            if changed {
                super::order::restack(shared, id);
            }
        }
        Prop::AccessibilityLabel(_)
        | Prop::AccessibilityHelp(_)
        | Prop::AccessibilityRole(_)
        | Prop::AccessibilityHidden(_)
        | Prop::AccessibilityIdentifier(_) => {
            let role = matches!(prop, Prop::AccessibilityRole(_));
            a11y::apply(shared, id, prop);
            if role && kind == K::Surface {
                enable_surface(shared, id);
            }
        }
        Prop::ButtonStyle(style) => {
            if kind == K::Button {
                if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                    w.button_style = style;
                }
                super::button::redraw(shared, id);
            }
        }
        // Not rendered on Win32 (`Capabilities` says so): the native tier
        // has no control sizes here, and a selectable label would have to
        // be a read-only EDIT, which this backend does not switch to.
        Prop::ControlSize(_) | Prop::Selectable(_) => {}
        // WS-5E's kinds (`web_view.rs`, `log_view.rs`).
        Prop::Url(url) if kind == K::WebView => super::web_view::set_url(shared, id, url),
        Prop::MaxRestarts(max) if kind == K::WebView => {
            super::web_view::set_max_restarts(shared, id, max)
        }
        Prop::MaxLines(max) if kind == K::LogView => {
            super::log_view::set_max_lines(shared, id, max)
        }
        Prop::FollowTail(follow) if kind == K::LogView => {
            super::log_view::set_follow_tail(shared, id, follow)
        }
        other => aluminium_core::unhandled!("win32", "Prop", &other),
    }
}

/// Programmatic text set with the EN_CHANGE echo suppressed.
pub(super) fn set_text(shared: &Shared, hwnd: HWND, text: &str) {
    let text_w = wide(text);
    // EDIT controls send EN_CHANGE synchronously from inside SetWindowTextW;
    // the suppress counter keeps that echo away from the core.
    shared.kit.suppress.set(shared.kit.suppress.get() + 1);
    // SAFETY: text_w is NUL-terminated and outlives the call.
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(text_w.as_ptr()));
    }
    shared.kit.suppress.set(shared.kit.suppress.get() - 1);
}

/// Choose item `index` of combo box `hwnd` for the app, which may while the
/// user may not (`clipping.rs`).
pub(super) fn choose_item(shared: &Shared, hwnd: HWND, index: usize) {
    shared.kit.suppress.set(shared.kit.suppress.get() + 1);
    // SAFETY: a plain message to a live combobox.
    unsafe {
        SendMessageW(hwnd, CB_SETCURSEL, Some(WPARAM(index)), None);
    }
    shared.kit.suppress.set(shared.kit.suppress.get() - 1);
}

/// Programmatic text set on an EDIT that keeps the caret and selection
/// where they were (clamped to the new text), instead of the stock
/// `WM_SETTEXT` behaviour of moving the caret to the start. A controlled
/// input that transforms what is typed (upper-casing, say) then keeps the
/// caret in place.
pub(super) fn set_edit_text(shared: &Shared, hwnd: HWND, text: &str) {
    let (mut start, mut end) = (0u32, 0u32);
    // SAFETY: hwnd is a live EDIT; EM_GETSEL writes two DWORDs through the
    // pointers, which outlive the call. Raises no notifications.
    unsafe {
        SendMessageW(
            hwnd,
            EM_GETSEL,
            Some(WPARAM(&mut start as *mut u32 as usize)),
            Some(LPARAM(&mut end as *mut u32 as isize)),
        );
    }
    set_text(shared, hwnd, text);
    // SAFETY: plain query on a live control.
    let len = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as u32;
    let (start, end) = clamp_selection(start, end, len);
    select_text(shared, hwnd, start as usize, end as usize);
}

/// The backend's own selection in `EDIT` `hwnd`, behind a dialog too.
pub(super) fn select_text(shared: &Shared, hwnd: HWND, start: usize, end: usize) {
    shared.kit.suppress.set(shared.kit.suppress.get() + 1);
    // SAFETY: a plain message to a live control. EM_SETSEL raises no
    // EN_CHANGE.
    unsafe {
        let (start, end) = (WPARAM(start), LPARAM(end as isize));
        SendMessageW(hwnd, EM_SETSEL, Some(start), Some(end));
    }
    shared.kit.suppress.set(shared.kit.suppress.get() - 1);
}

/// Recompute a Surface's colour over its parents' and a brush of it, then
/// its child surfaces' (which composite over it), and repaint the surface
/// with the controls inside it. Controls on a plain surface take the brush;
/// what surfaces and controls paint otherwise comes from `behind.rs`, which
/// also knows the siblings and content behind them.
pub(super) fn refresh_surface_fill(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, old_brush, children) = {
        let mut st = shared.state.borrow_mut();
        let Some((parent, window)) = st.content.widgets.get(&id.0).map(|w| (w.parent, w.window))
        else {
            return;
        };
        let face = Palette::of(&st, window).face();
        let parent_fill =
            enclosing_surface(&st, parent).and_then(|p| st.content.widgets.get(&p.0)?.surface_fill);
        let Some(w) = st.content.widgets.get_mut(&id.0) else {
            return;
        };
        let fill = match w.background {
            Some(bg) => Some(composite(bg, parent_fill.unwrap_or(face))),
            None => parent_fill,
        };
        let brush = match fill {
            // SAFETY: plain GDI object creation; owned by the widget.
            Some(c) => unsafe { CreateSolidBrush(colorref(c)) },
            None => HBRUSH::default(),
        };
        w.surface_fill = fill;
        let old_brush = std::mem::replace(&mut w.surface_brush, brush);
        let hwnd = w.hwnd;
        let children: Vec<WidgetId> = st
            .content
            .widgets
            .iter()
            .filter(|(_, c)| {
                c.kind == WidgetKind::Surface && enclosing_surface(&st, c.parent) == Some(id)
            })
            .map(|(child, _)| WidgetId(*child))
            .collect();
        (hwnd, old_brush, children)
    };
    // SAFETY: hwnd is live; the old brush is no longer handed out once the
    // new one is stored, and nothing paints between here and the redraw.
    unsafe {
        if !old_brush.0.is_null() {
            let _ = DeleteObject(old_brush.into());
        }
        let _ = RedrawWindow(
            Some(hwnd),
            None,
            None,
            RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN,
        );
    }
    super::behind::repaint_over(&shared.state.borrow(), id, None);
    for child in children {
        refresh_surface_fill(shared, child);
    }
}

/// The nearest Surface enclosing a widget whose native parent is `parent`,
/// looking through `Scroll` viewports (which paint their parent's
/// background, see `widget_procs::background_brush`), so fills inherit across
/// them.
pub(super) fn enclosing_surface(st: &State, mut parent: NativeParent) -> Option<WidgetId> {
    loop {
        match parent {
            NativeParent::SurfaceContent(surface) => return Some(surface),
            NativeParent::ScrollContent(scroll) => {
                parent = st.content.widgets.get(&scroll.0)?.parent
            }
            _ => return None,
        }
    }
}

/// (Re-)send WM_SETFONT with the widget's effective font at its window DPI.
/// A radio group's rows render the text, so they receive the font too.
pub(super) fn apply_font(shared: &Rc<Shared>, id: WidgetId) {
    let (targets, size, weight, dpi, family, figures) = {
        let st = shared.state.borrow();
        let Some(w) = st.content.widgets.get(&id.0) else {
            return;
        };
        let dpi = st
            .shell
            .windows
            .get(&w.window.0)
            .map(|d| d.dpi)
            .unwrap_or(96);
        if w.kind == WidgetKind::LogView {
            // A log draws in a monospaced face (`log_view.rs`).
            let size = w.font_size;
            drop(st);
            super::log_view::apply_font(shared, id, size, dpi);
            return;
        }
        let mut targets = vec![w.hwnd];
        if let Some(r) = w.radio.as_ref() {
            targets.extend(r.buttons.iter().copied());
        }
        (targets, w.font_size, w.weight, dpi, w.family, w.figures)
    };
    let Some((font, _)) = get_font_in(shared, family, figures, size, weight, dpi) else {
        return; // font creation failed; the control keeps the system font
    };
    let radio = shared
        .state
        .borrow()
        .content
        .widgets
        .get(&id.0)
        .is_some_and(|w| w.radio.is_some());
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
    if radio {
        // Row heights and natural sizes follow the font.
        layout_radio_rows(shared, id);
    }
    // WM_SETFONT re-derives a combobox's field height from the font.
    fit_select_field(shared, id);
}

/// Make a `Select`'s closed field exactly as tall as its frame. A
/// drop-down-list combobox ignores the height it is moved to (that is the
/// dropped-down extent, which comctl32 v6 sizes to the items anyway) and
/// derives the field's height from its font; `CB_SETITEMHEIGHT` with index
/// -1 sets the field height, so adjust it by the difference.
pub(super) fn fit_select_field(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, target) = {
        let st = shared.state.borrow();
        let Some(w) = st.content.widgets.get(&id.0) else {
            return;
        };
        if w.kind != WidgetKind::Select {
            return;
        }
        let dpi = st
            .shell
            .windows
            .get(&w.window.0)
            .map(|d| d.dpi)
            .unwrap_or(96);
        (w.hwnd, to_px(w.frame.height, dpi))
    };
    let mut rect = RECT::default();
    // SAFETY: rect is valid for writes; hwnd is a live combobox.
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
        return;
    }
    let actual = rect.bottom - rect.top;
    if target <= 0 || actual == target {
        return;
    }
    const FIELD: WPARAM = WPARAM(usize::MAX); // index -1: the selection field
                                              // SAFETY: plain messages to a live combobox.
    unsafe {
        let item = SendMessageW(hwnd, CB_GETITEMHEIGHT, Some(FIELD), None).0;
        if item < 0 {
            return; // CB_ERR
        }
        let height = item + (target - actual) as isize;
        if height >= 1 {
            SendMessageW(hwnd, CB_SETITEMHEIGHT, Some(FIELD), Some(LPARAM(height)));
        }
    }
}

/// A label's or button's numeric weight, then its font.
fn set_weight(shared: &Rc<Shared>, id: WidgetId, weight: u16) {
    if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
        w.weight = weight;
    }
    apply_font(shared, id);
}

/// Cached control font for (size, weight) at `dpi` in the UI face, with
/// its line height (`tmHeight`) in pixels.
#[cfg(test)]
pub(super) fn get_font(
    shared: &Rc<Shared>,
    size: f32,
    weight: u16,
    dpi: u32,
) -> Option<(HFONT, i32)> {
    get_font_in(
        shared,
        FontFamily::System,
        Figures::Proportional,
        size,
        weight,
        dpi,
    )
}

/// [`get_font`] in `family` with `figures`: a registered family's face
/// (`fonts::resolve`), else the UI face.
pub(super) fn get_font_in(
    shared: &Rc<Shared>,
    family: FontFamily,
    figures: Figures,
    size: f32,
    weight: u16,
    dpi: u32,
) -> Option<(HFONT, i32)> {
    let mut fonts = shared.kit.fonts.borrow_mut();
    let resolved = super::fonts::resolve(family, weight, figures);
    let (face, weight) = resolved
        .as_ref()
        .map_or((shared.kit.face, weight), |r| (r.face, r.weight));
    let cache_key = (size.to_bits(), weight, dpi, face);
    if let Some(entry) = fonts.get(&cache_key) {
        return Some(entry);
    }
    let font = create_font(&face, size, weight, dpi);
    if font.0.is_null() {
        return None;
    }
    // SAFETY: a temporary memory DC, deleted below.
    let hdc = unsafe { CreateCompatibleDC(None) };
    let line_px = text_metrics(hdc, font)
        .map(|tm| tm.tmHeight)
        .unwrap_or_else(|| to_px(size * 1.4, dpi));
    // SAFETY: hdc came from CreateCompatibleDC; the font is not selected.
    unsafe {
        let _ = DeleteDC(hdc);
    }
    fonts.insert(cache_key, font, line_px, resolved.map(|r| r.installed));
    Some((font, line_px))
}

/// Re-derive a label's STATIC style bits after Wrap/Align changes.
pub(super) fn update_label_style(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, align, wrap, truncation, lines, hidden) = {
        let st = shared.state.borrow();
        let Some(w) = st.content.widgets.get(&id.0) else {
            return;
        };
        (
            w.hwnd,
            w.align,
            w.wrap,
            w.truncation,
            w.line_limit,
            w.hidden,
        )
    };
    let visible = if hidden { WINDOW_STYLE(0) } else { WS_VISIBLE };
    let style = WS_CHILD
        | WS_CLIPSIBLINGS
        | visible
        | WINDOW_STYLE(static_style_bits(align, wrap, truncation, lines));
    // SAFETY: hwnd is a live STATIC control; SS_* bits may be swapped after
    // creation, followed by a repaint.
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_STYLE, style.0 as isize);
        let _ = InvalidateRect(Some(hwnd), None, true);
    }
}

/// The trackbar tick that shows `value` in `min..=max`.
pub(super) fn slider_tick(value: f64, min: f64, max: f64) -> f64 {
    if max > min {
        (((value - min) / (max - min)) * SLIDER_TICKS)
            .round()
            .clamp(0.0, SLIDER_TICKS)
    } else {
        0.0
    }
}

/// Push the stored slider value to the trackbar as a tick position.
pub(super) fn update_trackbar_pos(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, tick) = {
        let st = shared.state.borrow();
        let Some(w) = st.content.widgets.get(&id.0) else {
            return;
        };
        (w.hwnd, slider_tick(w.value, w.min, w.max) as isize)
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
        let Some(w) = st.content.widgets.get(&id.0) else {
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
        match st.content.widgets.get(&id.0) {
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
pub(super) fn apply_select_items(shared: &Shared, hwnd: HWND, items: &[String]) {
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
            choose_item(shared, hwnd, sel);
        }
    }
}

/// Note what the combo box of `id` has chosen (`WidgetData::selection`).
pub(super) fn note_selection(shared: &Shared, id: WidgetId) {
    let mut state = shared.state.borrow_mut();
    if let Some(w) = state.content.widgets.get_mut(&id.0) {
        // SAFETY: plain query on a live combobox.
        w.selection = unsafe { SendMessageW(w.hwnd, CB_GETCURSEL, None, None) }.0;
    }
}

/// Rebuild a radio group's owner-managed rows for a new item list. The
/// current selection is kept when its index is still in range, clamped to
/// the last item otherwise (the first when the list empties) — silently:
/// BM_SETCHECK raises no BN_CLICKED, so the core never sees an echo.
pub(super) fn apply_radio_items(shared: &Rc<Shared>, id: WidgetId, items: Vec<String>) {
    let (group_hwnd, old_buttons, selected, enabled) = {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.content.widgets.get_mut(&id.0) else {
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
        // Owner-managed BS_RADIOBUTTON (not AUTO): `group_proc` sets the
        // check states itself, so a pick is reported before anything
        // changes. The first row starts the dialog-manager group (the
        // container bounds it); `check_radio_rows` makes the checked row
        // the tab stop. SAFETY: stock BUTTON class; group_hwnd is live;
        // text_w outlives the call.
        let group = if i == 0 { WS_GROUP } else { WINDOW_STYLE(0) };
        let created = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                WC_BUTTON,
                PCWSTR(text_w.as_ptr()),
                WS_CHILD | WS_VISIBLE | group | WINDOW_STYLE(BS_RADIOBUTTON as u32),
                0,
                0,
                0,
                0,
                Some(group_hwnd),
                None,
                Some(shared.kit.hinstance),
                None,
            )
        };
        let Ok(button) = created else {
            continue; // a missing row degrades the group but breaks nothing
        };
        // The row has the focus, not the group.
        super::input_method::keep_out(button);
        super::clipping::install(shared, button, id, WidgetKind::RadioGroup);
        // SAFETY: button is live; EnableWindow raises no core-visible
        // events.
        unsafe {
            let _ = EnableWindow(button, enabled);
        }
        buttons.push(button);
    }
    check_radio_rows(&buttons, selected);
    if let Some(r) = shared
        .state
        .borrow_mut()
        .content
        .widgets
        .get_mut(&id.0)
        .and_then(|w| w.radio.as_mut())
    {
        r.buttons = buttons;
    }
    // The font first: row natural sizes depend on it (`apply_font` lays
    // the rows out again afterwards).
    apply_font(shared, id);
    theme_for_window(shared, id);
    // The new rows inherit the group's accessibility state (hidden with
    // it, or with a hidden ancestor).
    super::a11y::refresh(shared, id);
}

/// Give a widget's windows (radio rows and up-down included) the control
/// themes of its window's appearance (`appearance.rs`).
pub(super) fn theme_for_window(shared: &Shared, id: WidgetId) {
    let (hwnd, updown, dark) = {
        let st = shared.state.borrow();
        let Some(w) = st.content.widgets.get(&id.0) else {
            return;
        };
        (
            w.hwnd,
            w.number.as_ref().map(|n| n.updown),
            Palette::of(&st, w.window).is_dark(),
        )
    };
    // Light too: a progress bar is restyled in both appearances.
    theme_subtree(hwnd, dark);
    if let Some(updown) = updown {
        theme_subtree(updown, dark);
    }
}

/// Position a radio group's rows inside its frame, per the contract's row
/// placement: row `i` starts at `i × (row_h + RADIO_ROW_GAP)`, where
/// `row_h` is the text-line height of the group's font at the window's DPI;
/// each row control has its natural size (`BCM_GETIDEALSIZE`), is
/// left-aligned and centred in its row; slack in a taller frame stays at
/// the bottom. Row coordinates are relative to the group container, so
/// scroll offsets never apply.
pub(super) fn layout_radio_rows(shared: &Rc<Shared>, id: WidgetId) {
    let (buttons, frame, dpi, size, weight, family, figures) = {
        let st = shared.state.borrow();
        let Some(w) = st.content.widgets.get(&id.0) else {
            return;
        };
        let Some(r) = w.radio.as_ref() else {
            return;
        };
        let dpi = st
            .shell
            .windows
            .get(&w.window.0)
            .map(|d| d.dpi)
            .unwrap_or(96);
        (
            r.buttons.clone(),
            w.frame,
            dpi,
            w.font_size,
            w.weight,
            w.family,
            w.figures,
        )
    };
    if buttons.is_empty() {
        return;
    }
    let row_h_pt = get_font_in(shared, family, figures, size, weight, dpi)
        .map(|(_, line_px)| to_pt(line_px, dpi))
        .unwrap_or_else(|| (size * 1.4).ceil());
    let frame_w = to_px(frame.width, dpi);
    let row_h_px = to_px(row_h_pt, dpi);
    let natural: Vec<(i32, i32)> = buttons
        .iter()
        .map(|button| {
            let mut ideal = SIZE::default();
            // SAFETY: button is live; BCM_GETIDEALSIZE writes a SIZE through
            // the pointer, which outlives the call.
            let ok = unsafe {
                SendMessageW(
                    *button,
                    BCM_GETIDEALSIZE,
                    None,
                    Some(LPARAM(&mut ideal as *mut SIZE as isize)),
                )
            }
            .0 != 0;
            if ok && ideal.cx > 0 && ideal.cy > 0 {
                (ideal.cx, ideal.cy)
            } else {
                (frame_w, row_h_px)
            }
        })
        .collect();
    let rects = radio_row_rects(&natural, row_h_pt, RADIO_ROW_GAP, frame_w, dpi);
    for (button, (x, y, w, h)) in buttons.iter().zip(rects) {
        // SAFETY: button is a live child of the group container.
        unsafe {
            let _ = SetWindowPos(*button, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

/// Check row `selected` of a radio group and uncheck the rest. Only the
/// checked row is a tab stop (the first row starts the group), so Tab
/// enters the group at its selection and the arrow keys move within it, as
/// in a dialog. BM_SETCHECK raises no BN_CLICKED, so the core never sees an
/// echo.
pub(super) fn check_radio_rows(buttons: &[HWND], selected: usize) {
    for (i, button) in buttons.iter().enumerate() {
        let on = i == selected;
        let check = if on { BST_CHECKED } else { BST_UNCHECKED };
        // SAFETY: rows are live; neither call raises a notification.
        unsafe {
            SendMessageW(*button, BM_SETCHECK, Some(WPARAM(check.0 as usize)), None);
            let style = GetWindowLongPtrW(*button, GWL_STYLE);
            let tab = WS_TABSTOP.0 as isize;
            let with_tab = if on { style | tab } else { style & !tab };
            if with_tab != style {
                SetWindowLongPtrW(*button, GWL_STYLE, with_tab);
            }
        }
    }
}

/// Re-derive a divider's etched type bit from its frame's orientation:
/// width >= height is a horizontal rule, otherwise vertical (contract).
pub(super) fn update_divider_style(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, horizontal) = {
        let st = shared.state.borrow();
        let Some(w) = st.content.widgets.get(&id.0) else {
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

/// Push a NumberInput's committed value into its EDIT. The write is
/// EN_CHANGE-suppressed and skipped when the text already matches (caret
/// safety, same guard as the controlled-input rule). The text is the plain
/// shortest decimal of the value (`format_number`), which parses back to it
/// exactly.
pub(super) fn update_number_display(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, value) = {
        let st = shared.state.borrow();
        match st.content.widgets.get(&id.0) {
            Some(w) => (w.hwnd, w.value),
            None => return,
        }
    };
    let text = format_number(value);
    if get_window_text(hwnd) != text {
        set_text(shared, hwnd, &text);
    }
}

/// Commit a NumberInput's typed text (Enter or focus loss): parseable input
/// is clamped to the range (never rounded to the step), stored, redisplayed,
/// and emitted; unparsable
/// input reverts the display to the last committed value with no event.
/// The EDIT's modify flag gates the whole thing, so focus churn without an
/// actual edit stays silent (programmatic rewrites clear the flag — a
/// WM_SETTEXT resets it).
pub(super) fn commit_number_edit(shared: &Rc<Shared>, id: WidgetId) {
    let hwnd = {
        let st = shared.state.borrow();
        match st.content.widgets.get(&id.0) {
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
                let Some(w) = st.content.widgets.get_mut(&id.0) else {
                    return;
                };
                // Exactly the reference commit: clamped, never quantized.
                w.value = commit_number(value, w.min, w.max);
                w.value_queued = true;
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
    let began = Began::now(shared);
    commit_number_edit(shared, id);
    // The app may have opened a dialog at that: what was typed is all.
    let hwnd = shared
        .state
        .borrow()
        .content
        .widgets
        .get(&id.0)
        .map(|w| w.hwnd);
    if !hwnd.is_some_and(|hwnd| super::window::usable(hwnd) && began.goes_on(shared, hwnd)) {
        return;
    }
    let stepped = {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.content.widgets.get_mut(&id.0) else {
            return;
        };
        let Some(n) = w.number.as_ref() else {
            return;
        };
        // The reference step without its float noise (0.1 stepped three
        // times is 0.3, not 0.30000000000000004), clamped to the bounds.
        let value = step_number(w.value, n.step, delta, w.min, w.max);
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

/// `Prop::ScrollBars` after creation: a scroll view swaps its overlay bar
/// for the classic one or back; a text area keeps what it was created
/// with (an EDIT reads `WS_VSCROLL` once).
fn set_scroll_bars(shared: &Rc<Shared>, id: WidgetId, hwnd: HWND, bars: ScrollBars) {
    let classic = bars.known() == ScrollBars::Classic;
    let (kind, was, indicator) = {
        let st = shared.state.borrow();
        let Some(w) = st.content.widgets.get(&id.0) else {
            return;
        };
        (w.kind, w.classic_bars, w.indicator)
    };
    if kind != WidgetKind::Scroll {
        return;
    }
    if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
        w.scroll_bars = bars.known();
    }
    if was == classic {
        return;
    }
    if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
        w.classic_bars = classic;
        if classic {
            w.indicator = HWND::default();
        }
    }
    if classic {
        super::overlay_scroll::destroy(indicator);
    }
    // SAFETY: a live window of this thread; the frame is recomputed for
    // the style.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let style = if classic {
            style | WS_VSCROLL.0 as isize
        } else {
            style & !(WS_VSCROLL.0 as isize)
        };
        SetWindowLongPtrW(hwnd, GWL_STYLE, style);
        // The style bit alone does not drop a bar that has a range: user32
        // keeps its scroll state and shows it again. ShowScrollBar sets and
        // clears WS_VSCROLL with that state.
        if !classic {
            let _ = windows::Win32::UI::Controls::ShowScrollBar(
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::SB_VERT,
                false,
            );
        }
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            windows::Win32::UI::WindowsAndMessaging::SWP_FRAMECHANGED
                | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE
                | SWP_NOZORDER
                | SWP_NOACTIVATE,
        );
    }
    super::frames::update_scroll_metrics(shared, id);
}

pub(super) fn destroy_widget(shared: &Rc<Shared>, id: WidgetId) {
    remove_tooltip(shared, id);
    // A web view's controller closes before its host goes (`web_view.rs`).
    super::web_view::destroyed(shared, id);
    super::log_view::destroyed(shared, id);
    super::table::slider_goes(shared, id);
    super::table::destroyed(shared, id);
    super::cell_grid::destroyed(shared, id);
    super::draw::shadow_changed(&shared.state.borrow(), id.0);
    super::menus::widget_destroyed(shared, id);
    let (hwnd, image_bitmap, updown, brush, indicator) = {
        let mut st = shared.state.borrow_mut();
        st.content.modals.remove(&id.0);
        match st.content.widgets.remove(&id.0) {
            Some(w) => {
                st.content.widget_ids.remove(&key(w.hwnd));
                if w.backdrop {
                    super::order::forget_backdrop(&mut st, w.parent, id);
                }
                super::order::forget(&mut st, w.parent, id);
                shared.host_strips.borrow_mut().remove(&id.0);
                shared.curves.borrow_mut().retain(|(of, _), _| *of != id.0);
                super::behind::set_shadowed(&mut st, w.parent, id, false);
                let updown = w.number.as_ref().map(|n| n.updown);
                if let Some(u) = updown {
                    st.content.widget_ids.remove(&key(u));
                }
                (
                    w.hwnd,
                    w.image.map(|img| img.hbitmap),
                    updown,
                    w.surface_brush,
                    w.indicator,
                )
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
            a11y::forget(shared, updown);
            let _ = DestroyWindow(updown);
        }
        a11y::forget(shared, hwnd);
        let _ = DestroyWindow(hwnd);
        // The overlay scroll bar is a sibling too (`overlay_scroll.rs`).
        super::overlay_scroll::destroy(indicator);
        if let Some(hbitmap) = image_bitmap {
            if !hbitmap.0.is_null() {
                let _ = DeleteObject(hbitmap.into());
            }
        }
        // A surface's brush, once its children (destroyed first) and the
        // surface itself no longer paint with it.
        if !brush.0.is_null() {
            let _ = DeleteObject(brush.into());
        }
    }
    if image_bitmap.is_some() {
        prune_image_cache(shared);
    }
}

/// Whether a programmatic `Text` waits: the input method is composing in the
/// text input (`subclass.rs`), or the core has not heard yet how that ended.
fn holds_text(shared: &Shared, id: WidgetId) -> bool {
    let st = shared.state.borrow();
    (st.content.widgets.get(&id.0)).is_some_and(|w| w.composing || w.end_queued)
}

/// Set or clear one `GWL_STYLE` bit on a live window.
pub(super) fn set_style_bit(hwnd: HWND, bit: u32, on: bool) {
    // SAFETY: hwnd is a live window of this thread; the bit only changes
    // dialog-manager behaviour (WS_TABSTOP) and raises no events.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let updated = if on {
            style | bit as isize
        } else {
            style & !(bit as isize)
        };
        if updated != style {
            SetWindowLongPtrW(hwnd, GWL_STYLE, updated);
        }
    }
}

/// Apply `CornerRadius`/`CornerRadii` to a surface: it repaints, and so
/// does its parent when it casts a shadow (which follows the corners).
fn set_radii(shared: &Rc<Shared>, id: WidgetId, radii: CornerRadii) {
    let mut st = shared.state.borrow_mut();
    let Some(w) = st.content.widgets.get_mut(&id.0) else {
        return;
    };
    if w.kind != WidgetKind::Surface || w.radii == radii {
        return;
    }
    w.radii = radii;
    outline_changed(w.hwnd);
    super::draw::shadow_changed(&st, id.0);
}

/// Repaint a surface whose outline changed, and what is in it: that cuts
/// itself to the outline, and paints its corners.
fn outline_changed(surface: HWND) {
    // SAFETY: a live window of this thread.
    unsafe {
        let _ = RedrawWindow(
            Some(surface),
            None,
            None,
            RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
        );
    }
}

/// Apply `Hidden`: hide or show the widget's window (and a NumberInput's
/// up-down with it). Its children go with it, its state stays. Focus
/// leaves a hidden widget through `focus::next_focus_event`, which reports
/// the loss once the batch is done.
pub(super) fn set_hidden(shared: &Rc<Shared>, id: WidgetId, hidden: bool) {
    let windows = {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.content.widgets.get_mut(&id.0) else {
            return;
        };
        if w.hidden == hidden {
            return;
        }
        w.hidden = hidden;
        let parent = w.parent;
        super::order::touch(&mut st, parent);
        let w = st.content.widgets.get_mut(&id.0).expect("just found");
        let mut windows = vec![w.hwnd];
        if let Some(n) = w.number.as_ref() {
            windows.push(n.updown);
        }
        windows
    };
    let command = if hidden { SW_HIDE } else { SW_SHOWNA };
    for hwnd in windows {
        // SAFETY: live child windows; showing never activates (SW_SHOWNA).
        unsafe {
            let _ = ShowWindow(hwnd, command);
        }
    }
}

/// A disabled surface (a themed control) is a disabled window too: it
/// takes no input, its standard accessible object reports it unavailable,
/// and its inner widgets go with it. One that stays focusable (a
/// calendar's day that cannot be chosen, which the arrows still reach)
/// keeps its window enabled to have the keyboard; it is reported
/// unavailable all the same (`a11y::annotated_state`).
fn enable_surface(shared: &Rc<Shared>, id: WidgetId) {
    let found = {
        let st = shared.state.borrow();
        st.content
            .widgets
            .get(&id.0)
            .map(|w| (w.hwnd, w.a11y.themed.enabled || w.reachable_disabled()))
    };
    if let Some((hwnd, on)) = found {
        // SAFETY: hwnd is live; raises no core-visible events.
        unsafe {
            let _ = EnableWindow(hwnd, on);
        }
    }
}
