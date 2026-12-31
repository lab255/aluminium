//! What the pickers' flyouts share: a calendar's and a colour panel's.

use crate::style::{Dim, Fills, Style};
use crate::theme::ThemeHandle;
use crate::view::overlay::{popover_room, PopoverFit};
use crate::view::{
    AnchorLost, ElementBuilder, FocusHandle, OverlayHandle, Popover, ScopedView, Scroll, View,
    ViewNode,
};
use std::rc::Rc;

/// A popover of the control `anchor`, which is under `theme`, with what
/// `build` makes in it. The overlay layer it is mounted in is outside the
/// control's own theme scope, so it brings its theme.
///
/// It opens where content of `size` fits, and is as wide while it is open.
/// What is higher than the window leaves room for scrolls: a flyout never
/// runs past the window, whose edge would cut it off.
///
/// To be shown over `open`, if there is one, it stays on its side.
pub(super) fn popover(
    theme: &ThemeHandle,
    anchor: &FocusHandle,
    size: impl Fn() -> (f32, f32) + 'static,
    build: impl Fn() -> View + 'static,
    open: Option<&OverlayHandle>,
) -> Popover {
    let size: Rc<dyn Fn() -> (f32, f32)> = Rc::new(size);
    let fit = PopoverFit::new(anchor, size.clone(), open.and_then(OverlayHandle::edge));
    let edge = fit.edge;
    let (theme, height) = (theme.clone(), Rc::new(fit.height()));
    let (content, build) = (size.clone(), Rc::new(build));
    Popover::new(move || {
        let (theme, height) = (theme.clone(), height.clone());
        let (size, build) = (size.clone(), build.clone());
        View {
            place: None,
            node: ViewNode::Scoped(ScopedView {
                told: None,
                shape: crate::view::ViewShape::Unknown,
                build: Box::new(move || {
                    theme.provide();
                    scrolling(build(), move || size().0, move || height())
                }),
                scope: None,
                control: None,
                inline: None,
            }),
        }
    })
    .anchor(anchor)
    .edge(edge)
    // The control closes it, or leaves it to the one that takes its place.
    .anchor_lost(AnchorLost::Keep)
    .content_size(content)
}

fn scrolling(
    content: View,
    width: impl Fn() -> f32 + 'static,
    height: impl Fn() -> Option<f32> + 'static,
) -> View {
    let mut scroll = Scroll::new(content);
    let window = crate::runtime::try_use_window_size().ok();
    let el = scroll.el_mut();
    // As high as its content while there is room.
    el.style.fills = Fills::No;
    el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        let room = window.map_or(f32::INFINITY, |window| popover_room(window.get()));
        style.width = Dim::Px(width().min(room));
        style.max_height = height().map_or(Dim::Auto, Dim::Px);
    }));
    scroll.into()
}

/// Whether the backend gives Return to a surface with the default role: a
/// flyout then keeps it from the default button of the window beneath.
pub(super) fn takes_return() -> bool {
    super::dispatch::current_capabilities().surface_button_roles
}
