//! Where the focus ring of a surface is, and when: while the keyboard is used,
//! as Windows keeps it for each window (`cues.rs` of the shell, which has the
//! rule, "The ring follows what was used last" in `docs/BACKEND_CONTRACT.md`).
//! A surface that is to have none (`Prop::FocusRing`) has none. The controls
//! of XAML show their own.

use std::rc::Rc;

use aluminium_core::protocol::{
    AccessibilityRole, ColorValue, NativeParent, Rect, Rgba, WidgetId, WidgetKind,
};
use aluminium_core::theme::{focused_row, ColorToken, FocusRingBands, FocusRow, ThemePlace};
use aluminium_core::SurfaceCounts;
use aluminium_windows::line::{readable_on, View};
use windows::Win32::Foundation::{HWND, WPARAM};
use windows::Win32::Graphics::Gdi::{GetSysColor, COLOR_WINDOW, COLOR_WINDOWTEXT, SYS_COLOR_INDEX};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, MSG, WM_CHANGEUISTATE, WM_QUERYUISTATE,
};

use super::widgets::{self, Widget};
use super::windows::Window;
use super::{Inside, WinUiContent};
use crate::kinds::ring::Ring;

const UIS_SET: usize = 1;
const UIS_CLEAR: usize = 2;
const UISF_HIDEFOCUS: usize = 1;

/// The ring that shows, and what has the focus with it or without.
#[derive(Default)]
pub(super) struct Shown {
    ring: Option<(WidgetId, Ring)>,
    on: Option<WidgetId>,
    /// The control of XAML's that had the focus.
    control: Option<WidgetId>,
}

impl Shown {
    pub(super) fn shows(&self) -> Option<WidgetId> {
        self.ring.map(|(id, _)| id)
    }
}

/// The key that was pressed last, and what was open then.
#[derive(Clone, Copy, Default)]
pub(super) struct Pressed {
    key: usize,
    surfaces: SurfaceCounts,
    /// Escape only ever closes. And a key that was pressed where none is seen
    /// here, in a dialog of Windows' own, is taken to have closed that.
    closes: bool,
}

/// Bit 30 of a key-down's `lParam`: the key was down already.
const REPEATED: isize = 1 << 30;

/// A key goes down. Held, it comes again: the first press stands, and what
/// that closed it closed for its repeats too.
pub(super) fn key_down(content: &WinUiContent, msg: &MSG) {
    let (key, repeated) = (msg.wParam.0, msg.lParam.0 & REPEATED != 0);
    content.keyed.set(true);
    if repeated && content.key.get().key == key {
        return;
    }
    content.to_focus.set(None);
    content.key.set(Pressed {
        key,
        surfaces: content.shell.core().surface_counts(),
        closes: repeated || key == usize::from(VK_ESCAPE.0),
    });
}

/// Whether the last key closed a dialog or a popover and opened none: then it
/// does not count, though the focus moved back.
fn only_closed(content: &WinUiContent) -> bool {
    let (was, now) = (content.key.get(), content.shell.core().surface_counts());
    let closed = was.closes || now.closed != was.surfaces.closed;
    closed && now.opened == was.surfaces.opened
}

/// The app asks the focus for `id`. If the last input was a key, that key does
/// it, though it may be a while: XAML clicks with Space only as it is let go,
/// and a new page gets the focus once it is loaded, asked for again until then.
/// Gives whether XAML knows nothing of the key.
pub(super) fn asked(content: &WinUiContent, id: WidgetId) -> bool {
    if let Some((_, by_own_key)) = content.to_focus.get().filter(|(to, _)| *to == id) {
        return by_own_key;
    }
    let by_own_key = content.by_own_key.get();
    if content.keyed.get() {
        content.to_focus.set(Some((id, by_own_key)));
    }
    by_own_key
}

/// The pointer was used: what comes is no work of the last key.
pub(super) fn no_key(content: &WinUiContent) {
    content.by_key.set(false);
    content.by_own_key.set(false);
    content.keyed.set(false);
    content.to_focus.set(None);
}

/// The core is in the middle of something: what shows stays until the batch
/// that follows.
struct Busy;

/// A press of the pointer in `window`, whatever has it: the keyboard is not
/// used any more. The shell sees none of them, as they go to a window of
/// XAML's.
pub(super) fn pressed(content: &WinUiContent, window: &Window) {
    no_key(content);
    set_cues(window.hwnd, false);
}

/// A control of ours in `window` used a key: where it has the focus shows.
pub(super) fn used(content: &WinUiContent, window: &Window) {
    if !only_closed(content) {
        set_cues(window.hwnd, true);
    }
}

/// The app has answered the last key: one that it used for something shows
/// where that was, whichever key it is.
pub(super) fn answered(content: &WinUiContent) {
    let window = content.asked.take().and_then(|id| content.window(id));
    let counts = || content.shell.core().key_consumed() && !only_closed(content);
    if let Some(window) = window.filter(|_| counts()) {
        set_cues(window.hwnd, true);
    }
}

/// Show the ring where it goes now. In a turn of the loop, with nothing
/// borrowed.
pub(super) fn update(content: &WinUiContent) {
    // The queue is empty: what follows is no work of that key, unless the app
    // asks for the focus ([`asked`]).
    let by_key = content.by_key.replace(false);
    content.by_own_key.set(false);
    let focused = focused(content);
    // A list says it for its rows.
    let hidden = focused
        .as_ref()
        .is_some_and(|(_, widget)| !widget.focus_ring.get().or_platform(true));
    let (on, control) = match focused {
        Some((window, widget)) => match surface(content, &widget) {
            Some(on) => {
                // A key moved it: the ring shows where it is now. Tab is for
                // that, also where there is nowhere to go.
                let moved = content.ring.borrow().on != Some(on);
                let asked = content
                    .to_focus
                    .get()
                    .is_some_and(|(to, _)| to == widget.id);
                if asked {
                    content.to_focus.set(None);
                }
                let tab = content.key.get().key == usize::from(VK_TAB.0);
                let counts = by_key && (moved || tab) || asked && moved;
                if counts && !only_closed(content) {
                    set_cues(window.hwnd, true);
                }
                (Some(on), None)
            }
            None => {
                if (content.to_focus.get()).is_some_and(|(to, _)| to == widget.id) {
                    content.to_focus.set(None);
                }
                // A control of XAML's keeps its press to itself.
                let new = content.ring.borrow().control != Some(widget.id);
                if new && widget.is_focused_by_pointer() {
                    set_cues(window.hwnd, false);
                }
                (None, Some(widget.id))
            }
        },
        None => (None, None),
    };
    {
        let mut shown = content.ring.borrow_mut();
        (shown.on, shown.control) = (on, control);
    }
    let now = match on.filter(|_| !hidden).map(|on| ring_on(content, on)) {
        Some(Err(Busy)) => return,
        Some(Ok(ring)) => ring,
        None => None,
    };
    let was = content.ring.borrow().ring;
    if was == now {
        return;
    }
    content.ring.borrow_mut().ring = now;
    let show = |id: WidgetId, ring| {
        if let Some(widget) = content.widget(id) {
            content.report(widget.control.ring(ring));
        }
    };
    if let Some((id, _)) = was.filter(|(id, _)| now.is_none_or(|(now, _)| now != *id)) {
        show(id, None);
    }
    if let Some((id, ring)) = now {
        show(id, Some(ring));
    }
}

/// The widget that has the focus, and its window.
fn focused(content: &WinUiContent) -> Option<(Rc<Window>, Rc<Widget>)> {
    let windows: Vec<_> = content.windows.borrow().values().cloned().collect();
    windows
        .into_iter()
        .find_map(|window| match content.focus_in(window.id) {
            Inside::Widget(id) => Some((window, content.widget(id)?)),
            _ => None,
        })
}

/// The surface that shows the focus of `widget`: itself, or a list's row.
/// None for a control of XAML's.
fn surface(content: &WinUiContent, widget: &Widget) -> Option<WidgetId> {
    // Ours too, though its keys are not the app's.
    if matches!(widget.kind, WidgetKind::LogView | WidgetKind::Table) {
        return Some(widget.id);
    }
    // The cursor of a grid says it.
    if widget.kind == WidgetKind::CellGrid {
        return None;
    }
    widget.control.keys().filter(|keys| keys.takes)?;
    if widget.a11y_role.get() != Some(AccessibilityRole::List) {
        return Some(widget.id);
    }
    let mut rows = Vec::new();
    add_rows(content, widget.id, &mut rows);
    Some(focused_row(rows).unwrap_or(widget.id))
}

/// The rows of a list, however deep they are in it. Not those of a list inside
/// it, which has a selection of its own.
fn add_rows(content: &WinUiContent, around: WidgetId, rows: &mut Vec<FocusRow<WidgetId>>) {
    let ids = [
        NativeParent::SurfaceContent(around),
        NativeParent::ScrollContent(around),
    ]
    .map(|parent| content.order.borrow().get(&parent).cloned())
    .into_iter()
    .flatten();
    for id in ids.into_iter().flatten() {
        let Some(widget) = content.widget(id).filter(|widget| !widget.hidden.get()) else {
            continue;
        };
        match widget.a11y_role.get() {
            Some(AccessibilityRole::ListItem) => rows.push(FocusRow {
                row: id,
                selected: widget.a11y_selected.get() == Some(true),
                enabled: widget.enabled.get(),
                whole: is_whole(content, id),
            }),
            Some(AccessibilityRole::List) => {}
            _ if matches!(widget.kind, WidgetKind::Surface | WidgetKind::Scroll) => {
                add_rows(content, id, rows)
            }
            _ => {}
        }
    }
}

/// Whether neither its window nor a scroll view cuts any of it.
fn is_whole(content: &WinUiContent, id: WidgetId) -> bool {
    let place = || {
        let widget = content.widget(id)?;
        let place = content.window(widget.window)?.placed.get()?;
        let units = |pixels: i32| pixels as f32 * 96.0 / place.dpi as f32;
        let window = Rect {
            x: 0.0,
            y: 0.0,
            width: units(place.rect.right - place.rect.left),
            height: units(place.rect.bottom - place.rect.top),
        };
        let frame = widgets::in_window(content, &widget);
        let views = widgets::around(content, &widget)
            .filter(|around| around.kind == WidgetKind::Scroll)
            .map(|view| widgets::in_window(content, &view));
        // For rounding.
        let slack = 0.01;
        Some(views.chain([window]).all(|view| {
            frame.x >= view.x - slack
                && frame.y >= view.y - slack
                && frame.x + frame.width <= view.x + view.width + slack
                && frame.y + frame.height <= view.y + view.height + slack
        }))
    };
    place() == Some(true)
}

fn ring_on(content: &WinUiContent, id: WidgetId) -> Result<Option<(WidgetId, Ring)>, Busy> {
    let widget = content.widget(id).ok_or(Busy)?;
    let view = content.shell.view(widget.window).ok_or(Busy)?;
    if !has_cues(view.hwnd) {
        return Ok(None);
    }
    // Asked with nothing borrowed: a theme that is worked out is the app's code.
    let core = content.shell.core();
    let theme = core.theme_at(ThemePlace::Widget(id)).ok_or(Busy)?;
    let metrics = theme.theme().metrics;
    let place = core.focus_ring(id, &metrics).ok_or(Busy)?;
    let bands = FocusRingBands::within(&metrics);
    let (outer, inner) = fluent(&view);
    let outer = match theme.resolve(ColorToken::FocusRing) {
        // A contrast theme's colours are the system's.
        _ if view.is_high_contrast() => outer,
        ColorValue::Rgba(own) if bands.keyline.is_some() => own,
        ColorValue::Rgba(own) => readable_on(behind(content, id, &view), [own, outer, inner]),
        _ => outer,
    };
    let ring = Ring {
        frame: place.frame,
        radii: place.radii,
        bands,
        outer,
        inner,
    };
    Ok(Some((id, ring)))
}

/// Fluent's two strokes: `FocusStrokeColorOuter` and `Inner`.
fn fluent(view: &View) -> (Rgba, Rgba) {
    match (view.is_high_contrast(), view.is_dark()) {
        (true, _) => (system(COLOR_WINDOWTEXT), system(COLOR_WINDOW)),
        (_, false) => (Rgba::new(0, 0, 0, 228), Rgba::new(255, 255, 255, 179)),
        (_, true) => (Rgba::rgb(255, 255, 255), Rgba::new(0, 0, 0, 179)),
    }
}

fn system(index: SYS_COLOR_INDEX) -> Rgba {
    // SAFETY: a plain query.
    let [r, g, b, _] = unsafe { GetSysColor(index) }.to_le_bytes();
    Rgba::rgb(r, g, b)
}

/// The colour that the ring of `id` is on: what the surfaces it is in paint,
/// and itself, over the window's.
pub(super) fn behind(content: &WinUiContent, id: WidgetId, view: &View) -> Rgba {
    let mut fills = Vec::new();
    let mut at = content.widget(id);
    while let Some(widget) = at {
        fills.push(widget.fill.get());
        at = widget
            .parent
            .container()
            .and_then(|around| content.widget(around));
    }
    // `SolidBackgroundFillColorBase`, which the window has.
    let base = match view.is_dark() {
        true => Rgba::rgb(32, 32, 32),
        false => Rgba::rgb(243, 243, 243),
    };
    fills.into_iter().rev().fold(base, |under, fill| {
        let a = f32::from(fill.a) / 255.0;
        let mix = |c: u8, u: u8| (f32::from(c) * a + f32::from(u) * (1.0 - a)).round() as u8;
        Rgba::rgb(
            mix(fill.r, under.r),
            mix(fill.g, under.g),
            mix(fill.b, under.b),
        )
    })
}

fn has_cues(hwnd: HWND) -> bool {
    // SAFETY: a plain query to a live window of this thread.
    let state = unsafe { SendMessageW(hwnd, WM_QUERYUISTATE, None, None) };
    state.0 as usize & UISF_HIDEFOCUS == 0
}

fn set_cues(hwnd: HWND, shown: bool) {
    if has_cues(hwnd) == shown {
        return;
    }
    let action = if shown { UIS_CLEAR } else { UIS_SET };
    let what = WPARAM(action | (UISF_HIDEFOCUS << 16));
    // SAFETY: to a live window of this thread, which only keeps it and tells
    // what is in it.
    unsafe { SendMessageW(hwnd, WM_CHANGEUISTATE, Some(what), None) };
}
