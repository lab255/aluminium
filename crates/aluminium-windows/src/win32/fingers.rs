//! A finger that pulls what scrolls: one rule for all of it, in one place.
//!
//! Windows tells a pull from a tap by itself, for a window that asks: as a finger lands
//! it asks the window under it which pulls it wants (`WM_GESTURENOTIFY`), and then sends
//! either the pull (`WM_GESTURE`), with its swing after the finger has left, or what the
//! mouse would do. So what is under a finger that scrolls hears of no press. Both
//! messages come up from window to window to the top-level one, and here:
//!
//! * the pull goes to the innermost of what is round the finger that has more than it
//!   shows, and only in the directions that it has more in;
//! * what pulls by itself (a slider, a divider, a scroll indicator) keeps the finger, and
//!   so does a text area for a pull sideways, which selects; one that shows all its
//!   lines leaves a pull up or down to what is round it;
//! * what does not pull gets the finger as the mouse, as before.

use std::rc::Rc;

use aluminium_core::protocol::{WidgetId, WidgetKind};

use super::pan::{ask, step, Finger, Ways};
use super::table::input::{self as table, Scroll};
use super::util::key;
use super::Win32Content;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINTS};
use windows::Win32::UI::Input::Touch::GESTURENOTIFYSTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{GetParent, GetPropW, SetPropW};

/// On a window that was asked for pulls.
const ASKED: PCWSTR = w!("AluminiumPullsAsked");

/// What a finger pulls.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Pulled {
    Table(WidgetId),
    Scroll(WidgetId),
    /// A text area, which goes by whole lines: the pixels since the last one.
    Lines(WidgetId, i32),
}

/// The finger is on what pulls by itself.
pub(super) struct Kept;

/// What the finger that is down pulls, or the last one's swing.
#[derive(Clone, Copy)]
pub(super) struct Pull {
    of: Pulled,
    finger: Finger,
    ways: Ways,
}

/// What is round window `at` that a finger can pull, and in which directions.
fn pulled_from(
    shared: &Rc<Win32Content>,
    mut at: HWND,
    point: POINTS,
) -> Result<Option<(Pulled, Ways)>, Kept> {
    let mut selects = false;
    while !at.is_invalid() {
        if let Some((id, mut ways)) = table::pulls(shared, at, (point.x.into(), point.y.into()))? {
            ways.along &= !selects;
            if ways != Ways::default() {
                return Ok(Some((Pulled::Table(id), ways)));
            }
        }
        let widget = {
            let st = shared.try_state().map_err(|_| Kept)?;
            if super::overlay_scroll::scrolled_by(&st, at).is_some() {
                return Err(Kept);
            }
            let id = st.widget_ids.get(&key(at)).copied();
            id.and_then(|id| Some((id, st.widgets.get(&id.0)?.kind)))
        };
        match widget {
            Some((id, WidgetKind::Scroll)) => {
                let more = super::frames::snapshot_scroll(shared, id).is_some_and(|s| s.3 > 0);
                if more {
                    let ways = Ways {
                        down: true,
                        along: false,
                    };
                    return Ok(Some((Pulled::Scroll(id), ways)));
                }
            }
            Some((
                _,
                WidgetKind::Slider
                | WidgetKind::LogView
                | WidgetKind::SplitView
                | WidgetKind::WebView
                | WidgetKind::CellGrid,
            )) => return Err(Kept),
            Some((id, WidgetKind::TextArea)) => {
                if super::overlay_scroll::has_more_lines(shared, id) {
                    let ways = Ways {
                        down: true,
                        along: false,
                    };
                    return Ok(Some((Pulled::Lines(id, 0), ways)));
                }
                // Sideways a finger selects in it, also where what is round it goes along.
                selects = true;
            }
            _ => {}
        }
        // SAFETY: a plain query.
        at = unsafe { GetParent(at) }.unwrap_or_default();
    }
    Ok(None)
}

/// `WM_GESTURENOTIFY`: a finger lands on a window in a top-level one.
pub(super) fn lands(shared: &Rc<Win32Content>, lparam: LPARAM) {
    // SAFETY: what the message points at, for its length.
    let Some(told) = (unsafe { (lparam.0 as *const GESTURENOTIFYSTRUCT).as_ref() }) else {
        return;
    };
    let (target, at) = (told.hwndTarget, told.ptsLocation);
    shared.pull.set(None);
    let in_reach = super::set_aside::in_reach(shared, target);
    let pulled = match in_reach.then(|| pulled_from(shared, target, at)) {
        Some(Ok(pulled)) => pulled,
        // The finger is not ours, and a window keeps what it was asked for an earlier
        // one: it is asked for no pull. One that was never asked is as Windows has it,
        // which a log view scrolls by.
        // SAFETY: a plain query on a live window.
        None | Some(Err(Kept)) => match unsafe { GetPropW(target, ASKED) }.is_invalid() {
            true => return,
            false => None,
        },
    };
    let ways = pulled.map_or(Ways::default(), |(_, ways)| ways);
    shared.pull.set(pulled.map(|(of, ways)| Pull {
        of,
        finger: Finger::lands(at),
        ways,
    }));
    // SAFETY: a live window of this thread, and a mark that is never followed and goes
    // with it.
    let _ = unsafe { SetPropW(target, ASKED, Some(HANDLE(std::ptr::dangling_mut()))) };
    ask(target, ways);
}

/// `WM_GESTURE`: the finger pulls, or its swing goes on. `None`: it is not ours.
pub(super) fn pulls(shared: &Rc<Win32Content>, lparam: LPARAM) -> Option<LRESULT> {
    let pull = shared.pull.get()?;
    let (now, by) = step(pull.finger, lparam)?;
    shared.pull.set(now.map(|finger| Pull { finger, ..pull }));
    let down = if pull.ways.down { by.1 } else { 0 };
    let along = if pull.ways.along { by.0 } else { 0 };
    go(shared, pull.of, down, along);
    Some(LRESULT(0))
}

/// What was pulled goes `down` and `along` by so many pixels, if it is there and in
/// reach: a dialog may have come over it.
fn go(shared: &Rc<Win32Content>, of: Pulled, down: i32, along: i32) {
    let behind = |id| match shared.try_state() {
        Ok(st) => super::widget_keys::behind_modal(&st, id),
        Err(_) => true,
    };
    match of {
        Pulled::Table(id) => {
            if table::in_reach(shared, id) {
                let scale = f64::from(super::table::table_dpi(shared, id)) / 96.0;
                if down != 0 {
                    table::scroll(shared, id, Scroll::By(f64::from(down) / scale));
                }
                if along != 0 {
                    table::scroll(shared, id, Scroll::SidewaysBy(f64::from(along) / scale));
                }
            }
        }
        Pulled::Lines(id, rest) => {
            if behind(id) {
                return;
            }
            let rest = super::overlay_scroll::scroll_lines(shared, id, rest + down);
            if let Some(pull) = shared.pull.get().filter(|pull| pull.of == of) {
                let of = Pulled::Lines(id, rest);
                shared.pull.set(Some(Pull { of, ..pull }));
            }
        }
        Pulled::Scroll(id) => {
            let now = super::frames::snapshot_scroll(shared, id);
            if let Some((offset, ..)) = now.filter(|_| !behind(id) && down != 0) {
                super::frames::scroll_to(shared, id, offset + down);
            }
        }
    }
}
