//! The test driver's half for widgets: their windows and frames, what they
//! show, the pointer over them and what an input method writes. Windows,
//! menus, dialogs and the loop are `driver.rs`.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::protocol::{
    ButtonStyle, ControlSize, NativeParent, Rect, Truncation, WidgetId, WidgetKind,
};

use super::driver::*;
use super::text::get_window_text;
use super::util::wide;

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::MapWindowPoints;
use windows::Win32::System::SystemServices::{SS_ELLIPSISMASK, SS_ENDELLIPSIS, SS_PATHELLIPSIS};
use windows::Win32::UI::Controls::{EM_REPLACESEL, EM_SETMODIFY, EM_SETSEL, PBS_MARQUEE};
use windows::Win32::UI::Input::Ime::GCS_RESULTSTR;
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongW, PostMessageW, SendMessageW, BM_CLICK, GWL_STYLE, WM_IME_COMPOSITION,
    WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION,
};

impl Win32TestDriver {
    /// The tooltip text the widget's window has, read back from the
    /// window's tooltip control (`TTM_GETTEXTW`); `None` without one.
    pub fn tooltip(&self, id: WidgetId) -> Option<String> {
        super::tooltip::tooltip_text(&self.session.shared, id)
    }

    pub(super) fn hwnd(&self, id: WidgetId) -> Option<HWND> {
        self.session
            .shared
            .state
            .borrow()
            .content
            .widgets
            .get(&id.0)
            .map(|w| w.hwnd)
    }

    /// A widget's native rectangle in logical points, relative to its
    /// protocol parent's coordinate space (the space of `SetFrame`).
    pub(super) fn native_frame(&self, id: WidgetId) -> Option<Rect> {
        self.placed_frame(id, false)
    }

    /// Where a widget shows in its window's client area, in logical points
    /// (the space of top-level frames, where a pointer press lands):
    /// mapped by `MapWindowPoints`, so a scroll view's offset and a split
    /// pane's position are counted as Win32 placed them.
    pub fn window_frame(&self, id: WidgetId) -> Option<Rect> {
        self.placed_frame(id, true)
    }

    /// Whether any of the widget shows through every scroll view around
    /// it: its window rectangle, cut to each enclosing scroll view's
    /// viewport in turn (`GetWindowRect`, so the scroll offset Win32 moved
    /// the content by is counted), is not empty. `None`: not a widget.
    pub fn scrolled_into_view(&self, id: WidgetId) -> Option<bool> {
        let st = self.session.shared.state.borrow();
        let w = st.content.widgets.get(&id.0)?;
        let mut shown = screen_rect(w.hwnd)?;
        let mut parent = w.parent;
        loop {
            let above = match parent {
                NativeParent::ScrollContent(s) => {
                    let scroll = st.content.widgets.get(&s.0)?;
                    let view = screen_rect(scroll.hwnd)?;
                    shown = RECT {
                        left: shown.left.max(view.left),
                        top: shown.top.max(view.top),
                        right: shown.right.min(view.right),
                        bottom: shown.bottom.min(view.bottom),
                    };
                    if shown.right <= shown.left || shown.bottom <= shown.top {
                        return Some(false);
                    }
                    scroll
                }
                NativeParent::SurfaceContent(s) | NativeParent::SplitPane { split: s, .. } => {
                    st.content.widgets.get(&s.0)?
                }
                // The window, which does not scroll.
                _ => return Some(true),
            };
            parent = above.parent;
        }
    }

    /// [`Self::native_frame`], or with `in_window` [`Self::window_frame`].
    pub(super) fn placed_frame(&self, id: WidgetId, in_window: bool) -> Option<Rect> {
        let st = self.session.shared.state.borrow();
        let w = st.content.widgets.get(&id.0)?;
        let dpi = st.shell.windows.get(&w.window.0).map_or(96, |d| d.dpi);
        let window = st.shell.windows.get(&w.window.0)?;
        // The parent's origin in its own client pixels: its content's
        // origin is that far up (a scroll offset) or in (a table cell).
        let mut cell_x_px = 0;
        let (parent, scroll_offset_px) = match w.parent {
            // The window's content starts below its command bar.
            NativeParent::Window(win) => (
                st.shell.windows.get(&win.0)?.hwnd,
                -super::command_bar::content_top_px(&st, win),
            ),
            NativeParent::SurfaceContent(s) => (st.content.widgets.get(&s.0)?.hwnd, 0),
            NativeParent::ScrollContent(s) => {
                let p = st.content.widgets.get(&s.0)?;
                (p.hwnd, p.scroll.as_ref().map_or(0, |sc| sc.offset_px))
            }
            // A hosted cell's root is placed from its cell's content box
            // in the table's body.
            NativeParent::TableCell(cell) if !in_window => {
                let (body, x, y) = super::table::host_origin(&self.session.shared, cell, dpi)?;
                cell_x_px = x;
                (body, -y)
            }
            // In the window's space the protocol parent is not needed.
            _ if in_window => (window.hwnd, 0),
            _ => return None,
        };
        let mut rect = screen_rect(w.hwnd)?;
        if let Some(n) = w.number.as_ref() {
            // A NumberInput is the EDIT plus the up-down tiled into its
            // right edge.
            if let Some(updown) = screen_rect(n.updown) {
                rect.left = rect.left.min(updown.left);
                rect.top = rect.top.min(updown.top);
                rect.right = rect.right.max(updown.right);
                rect.bottom = rect.bottom.max(updown.bottom);
            }
        }
        let mut corners = [
            POINT {
                x: rect.left,
                y: rect.top,
            },
            POINT {
                x: rect.right,
                y: rect.bottom,
            },
            // The protocol parent's origin.
            POINT::default(),
        ];
        // SAFETY: corners is valid for reads and writes; the windows are
        // live.
        unsafe {
            MapWindowPoints(None, Some(window.hwnd), &mut corners[..2]);
            MapWindowPoints(Some(parent), Some(window.hwnd), &mut corners[2..]);
        }
        // Edges in window space, converted as the core snaps them (a device
        // pixel over the scale, in f64), and the frame taken from them as
        // the core takes it: the size is far edge minus near edge in f32,
        // which a size converted on its own can miss by an ulp.
        let scale = f64::from(dpi as f32 / 96.0);
        let edge = |px: i32| (f64::from(px) / scale) as f32;
        let (left, top) = (edge(corners[0].x), edge(corners[0].y));
        let (origin_x, origin_y) = if in_window {
            (0.0, edge(super::command_bar::content_top_px(&st, w.window)))
        } else {
            (
                edge(corners[2].x + cell_x_px),
                edge(corners[2].y - scroll_offset_px),
            )
        };
        Some(Rect::new(
            left - origin_x,
            top - origin_y,
            edge(corners[1].x) - left,
            edge(corners[1].y) - top,
        ))
    }

    /// Replace an EDIT's text as typing would: select everything, then
    /// replace the selection (undoable, raises `EN_CHANGE` once).
    pub(super) fn type_into(&self, hwnd: HWND, text: &str) {
        let text_w = wide(text);
        // SAFETY: hwnd is a live EDIT; the string outlives the call.
        unsafe {
            SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            SendMessageW(
                hwnd,
                EM_REPLACESEL,
                Some(WPARAM(1)),
                Some(LPARAM(text_w.as_ptr() as isize)),
            );
            // Typing marks the control modified (NumberInput commits only
            // modified text).
            SendMessageW(hwnd, EM_SETMODIFY, Some(WPARAM(1)), None);
        }
    }

    /// Press and release a live button with `BM_CLICK`, as a pointer click:
    /// the focus the press gives it is reported as a press's, which does
    /// not scroll it into view (R5-W1), as a real click delivered through
    /// the message loop is.
    pub(super) fn press_button(&self, hwnd: HWND) {
        let shared = &self.session.shared;
        let _press = super::focus::PointerPress::enter(shared, true);
        // SAFETY: BM_CLICK synthesizes a press and release on a live
        // button, which notifies its parent with BN_CLICKED.
        logging(hwnd, || unsafe {
            SendMessageW(hwnd, BM_CLICK, None, None);
        });
        super::dispatch::pump(&shared.shell.shared);
    }

    /// A Surface's or Shape's opacity as the window presents it: the
    /// layered window's alpha (`GetLayeredWindowAttributes`) for a surface,
    /// 1 for a surface that is not layered, and the opacity the shape last
    /// drew its layer with; `None` for other kinds. Two decimals, as the
    /// conformance suite compares it.
    pub fn opacity(&self, id: WidgetId) -> Option<f32> {
        let hwnd = self.hwnd(id)?;
        match self.kind(id)? {
            WidgetKind::Surface => Some(super::draw::presented_opacity(hwnd)),
            WidgetKind::Shape => {
                let st = self.session.shared.state.borrow();
                st.content.widgets.get(&id.0).map(|w| w.opacity)
            }
            _ => None,
        }
    }

    /// The scroll bar presentation a scroll view or text area shows
    /// (`Field::ScrollBars`): `Classic` when its window has `WS_VSCROLL`,
    /// otherwise the overlay one it was given (`Auto` or `Overlay`, which
    /// look the same on Windows); `None` for other kinds.
    pub fn scroll_bars(&self, id: WidgetId) -> Option<aluminium_core::protocol::ScrollBars> {
        use aluminium_core::protocol::ScrollBars;
        use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongW, GWL_STYLE, WS_VSCROLL};
        let hwnd = self.hwnd(id)?;
        if !matches!(self.kind(id)?, WidgetKind::Scroll | WidgetKind::TextArea) {
            return None;
        }
        // SAFETY: a plain query on a live window.
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
        if style & WS_VSCROLL.0 != 0 {
            return Some(ScrollBars::Classic);
        }
        let st = self.session.shared.state.borrow();
        Some(match st.content.widgets.get(&id.0)?.scroll_bars {
            ScrollBars::Classic => ScrollBars::Auto,
            asked => asked,
        })
    }

    /// Set the input method's provisional text in `id`: the composition
    /// starts (`WM_IME_STARTCOMPOSITION`) if it has not, then the edit's
    /// text becomes `text` while composing.
    pub fn compose_text(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        if self.kind(id) == Some(WidgetKind::CellGrid) {
            return self.compose_cells(id, text);
        }
        let hwnd = self.text_hwnd(id)?;
        if !self.composing(id) {
            self.composition_base.insert(id, get_window_text(hwnd));
            // SAFETY: posting to a live control of this thread.
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_IME_STARTCOMPOSITION, WPARAM(0), LPARAM(0));
            }
            self.pump(HOOK_SETTLE);
        }
        self.type_into(hwnd, &edit_text(self.kind(id), text));
        self.pump(HOOK_SETTLE);
        Ok(())
    }

    /// The input method commits `text`: the result string replaces the
    /// provisional text, then the composition ends
    /// (`WM_IME_ENDCOMPOSITION`).
    pub fn commit_composition(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        if self.kind(id) == Some(WidgetKind::CellGrid) {
            return self.commit_cells(id, text);
        }
        self.end_composition(id, Some(text))
    }

    /// The user cancels the composition: the provisional text goes and the
    /// text from before the composition is back, then the composition
    /// ends.
    pub fn cancel_composition(&mut self, id: WidgetId) -> Result<(), String> {
        if self.kind(id) == Some(WidgetKind::CellGrid) {
            return self.cancel_cells(id);
        }
        self.end_composition(id, None)
    }

    /// Whether a Label's text can be selected: never on Win32 (a STATIC);
    /// `None` for other kinds.
    pub fn selectable(&self, id: WidgetId) -> Option<bool> {
        (self.kind(id)? == WidgetKind::Label).then_some(false)
    }

    /// A Label's line limit (0: none). Win32 has no native limit. A label
    /// that paints itself (a multi-line limit with `End` truncation)
    /// reports the limit its painted lines were laid out to; otherwise one
    /// line is a single-line STATIC style, and more are clipped at the
    /// frame the core sizes to the limit, so this reports the limit
    /// applied.
    pub fn line_limit(&self, id: WidgetId) -> Option<u32> {
        if let Some(rendered) = self.rendered(id) {
            return Some(rendered.limit);
        }
        let st = self.session.shared.state.borrow();
        let w = st.content.widgets.get(&id.0)?;
        (w.kind == WidgetKind::Label).then_some(w.line_limit)
    }

    /// The lines a Label that paints itself (a multi-line limit with `End`
    /// truncation, or a line height) drew, top to bottom, the last ending with `…` when text
    /// was left over; `None` for any other label or kind. Repaints first.
    pub fn rendered_lines(&self, id: WidgetId) -> Option<Vec<String>> {
        self.rendered(id).map(|r| r.lines)
    }

    /// Each painted line's top, in the label's client pixels, for a label
    /// that paints itself ([`Win32TestDriver::rendered_lines`]).
    pub fn rendered_line_tops(&self, id: WidgetId) -> Option<Vec<i32>> {
        self.rendered(id).map(|r| r.tops)
    }

    pub(super) fn rendered(&self, id: WidgetId) -> Option<super::label_paint::RenderedLabel> {
        if self.kind(id)? != WidgetKind::Label {
            return None;
        }
        let hwnd = self.hwnd(id)?;
        // SAFETY: a live label of this thread; UpdateWindow paints it now.
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, true);
            let _ = windows::Win32::Graphics::Gdi::UpdateWindow(hwnd);
        }
        let st = self.session.shared.state.borrow();
        st.content.widgets.get(&id.0)?.rendered.clone()
    }

    /// A Label's truncation: `End` for a label that painted its own final
    /// ellipsis, else read from its STATIC style: `SS_ENDELLIPSIS` is
    /// `End`, `SS_PATHELLIPSIS` is `Middle`.
    pub fn truncation(&self, id: WidgetId) -> Option<Truncation> {
        if self.rendered(id).is_some() {
            return Some(Truncation::End);
        }
        if self.kind(id)? != WidgetKind::Label {
            return None;
        }
        let hwnd = self.hwnd(id)?;
        // SAFETY: plain query on a live window.
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
        // The ellipsis styles share bits with each other (SS_ELLIPSISMASK).
        Some(match style & SS_ELLIPSISMASK.0 {
            x if x == SS_ENDELLIPSIS.0 => Truncation::End,
            x if x == SS_PATHELLIPSIS.0 => Truncation::Middle,
            _ => Truncation::None,
        })
    }

    /// Whether a ProgressBar is indeterminate, read from its native style
    /// (`PBS_MARQUEE`); `None` for other kinds.
    pub fn indeterminate(&self, id: WidgetId) -> Option<bool> {
        if self.kind(id)? != WidgetKind::ProgressBar {
            return None;
        }
        let hwnd = self.hwnd(id)?;
        // SAFETY: plain query on a live window.
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
        Some(style & PBS_MARQUEE != 0)
    }

    /// A control's size class: Win32 controls come in one size, so every
    /// sized control reads `Regular`; `None` for kinds without sizes.
    pub fn control_size(&self, id: WidgetId) -> Option<ControlSize> {
        use WidgetKind as K;
        matches!(
            self.kind(id)?,
            K::Button
                | K::Checkbox
                | K::RadioGroup
                | K::Switch
                | K::TextInput
                | K::SecureInput
                | K::NumberInput
                | K::Select
                | K::Slider
                | K::ProgressBar
        )
        .then_some(ControlSize::Regular)
    }

    /// The style a Button is drawn in (`button.rs`): `Bordered`, comctl32's
    /// only look, when the renderer is not installed on it. `None` for
    /// other kinds.
    pub fn button_style(&self, id: WidgetId) -> Option<ButtonStyle> {
        let st = self.session.shared.state.borrow();
        let w = st.content.widgets.get(&id.0)?;
        (w.kind == WidgetKind::Button).then(|| {
            if super::button::installed(w.hwnd, id) {
                w.button_style
            } else {
                ButtonStyle::Bordered
            }
        })
    }

    pub(super) fn kind(&self, id: WidgetId) -> Option<WidgetKind> {
        let st = self.session.shared.state.borrow();
        st.content.widgets.get(&id.0).map(|w| w.kind)
    }

    pub(super) fn composing(&self, id: WidgetId) -> bool {
        let st = self.session.shared.state.borrow();
        st.content.widgets.get(&id.0).is_some_and(|w| w.composing)
    }

    /// The EDIT of a text widget, refusing what a user could not type into.
    pub(super) fn text_hwnd(&self, id: WidgetId) -> Result<HWND, String> {
        match self.kind(id) {
            Some(WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::TextArea) => {}
            Some(other) => return Err(format!("{id} is a {other:?}, not a text input")),
            None => return Err(format!("no widget {id}")),
        }
        let hwnd = self
            .hwnd(id)
            .ok_or_else(|| format!("{id} has no control"))?;
        // SAFETY: plain query.
        if !unsafe { IsWindowEnabled(hwnd) }.as_bool() {
            return Err(format!("{id} is disabled"));
        }
        Ok(hwnd)
    }

    pub(super) fn end_composition(
        &mut self,
        id: WidgetId,
        committed: Option<&str>,
    ) -> Result<(), String> {
        let hwnd = self.text_hwnd(id)?;
        if !self.composing(id) {
            return Err(format!("no composition in progress in {id}"));
        }
        let base = self.composition_base.remove(&id).unwrap_or_default();
        let text = committed.map_or(base, str::to_string);
        // As an input method ends marked text: a commit delivers its result
        // string, a cancel clears the composition string (neither flag),
        // and the control then holds the final text.
        let flags = if committed.is_some() {
            GCS_RESULTSTR.0 as isize
        } else {
            0
        };
        // SAFETY: a message to a live control of this thread.
        unsafe {
            SendMessageW(
                hwnd,
                WM_IME_COMPOSITION,
                Some(WPARAM(0)),
                Some(LPARAM(flags)),
            );
        }
        if get_window_text(hwnd) != edit_text(self.kind(id), &text) {
            self.type_into(hwnd, &edit_text(self.kind(id), &text));
        }
        // SAFETY: posting to a live control of this thread.
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_IME_ENDCOMPOSITION, WPARAM(0), LPARAM(0));
        }
        self.pump(HOOK_SETTLE);
        Ok(())
    }
}

thread_local! {
    pub(super) static PRESS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static OLD: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}
fn note(what: String) {
    PRESS.with(|p| {
        if let Ok(mut p) = p.try_borrow_mut() {
            p.push(what)
        }
    });
}
pub(super) fn where_all() -> String {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetCapture, GetFocus};
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let d = super::driver_front::describe_window;
    unsafe {
        format!(
            "focus {:?} in {}; capture {:?}; active {}; foreground {}",
            GetFocus(), d(GetFocus()), GetCapture(), d(GetActiveWindow()), d(GetForegroundWindow())
        )
    }
}
unsafe extern "system" fn logged(
    hwnd: HWND, msg: u32, w: windows::Win32::Foundation::WPARAM, l: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetCapture;
    note(format!("> {msg:#06x} w {:#x} l {:#x} capture {:?}", w.0, l.0, GetCapture()));
    let old = OLD.with(|o| o.get());
    let r = windows::Win32::UI::WindowsAndMessaging::CallWindowProcW(std::mem::transmute(old), hwnd, msg, w, l);
    note(format!("< {msg:#06x} = {:#x} capture {:?}", r.0, GetCapture()));
    r
}

/// Run `f`, writing down what `hwnd` is told meanwhile.
pub(super) fn logging(hwnd: HWND, f: impl FnOnce()) {
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowLongPtrW, GWLP_WNDPROC};
    PRESS.with(|p| p.borrow_mut().clear());
    note(format!("before: {}", where_all()));
    unsafe {
        let old = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, logged as *const () as isize);
        OLD.with(|o| o.set(old));
        f();
        SetWindowLongPtrW(hwnd, GWLP_WNDPROC, old);
    }
    note(format!("after: {}", where_all()));
}
