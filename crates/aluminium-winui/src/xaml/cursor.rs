//! The pointer's look over an element. XAML shows that of the nearest element
//! under the pointer, from there up, that has one.

use aluminium_core::protocol::CursorKind;
use windows_core::Interface;

use super::Result;
use crate::bindings::InputSystemCursorShape as Shape;
use crate::bindings::{IUIElementProtected, InputCursor, InputSystemCursor, UIElement};

/// Windows has no open and no closed hand: the pointing hand and the four
/// arrows, as in the controls of Windows.
fn shape(kind: CursorKind) -> Shape {
    match kind {
        CursorKind::PointingHand | CursorKind::Grab => Shape::Hand,
        CursorKind::Text => Shape::IBeam,
        CursorKind::Crosshair => Shape::Cross,
        CursorKind::Move | CursorKind::Grabbing => Shape::SizeAll,
        CursorKind::ResizeHorizontal => Shape::SizeWestEast,
        CursorKind::ResizeVertical => Shape::SizeNorthSouth,
        CursorKind::NotAllowed => Shape::UniversalNo,
        _ => Shape::Arrow,
    }
}

/// Show `kind` over `element`. The property is meant for classes that derive
/// from the element, but every element answers to it.
pub(crate) fn set(element: &UIElement, kind: CursorKind) -> Result<()> {
    let cursor = InputSystemCursor::Create(shape(kind))?;
    element
        .cast::<IUIElementProtected>()?
        .SetProtectedCursor(&cursor.cast::<InputCursor>()?)
}
