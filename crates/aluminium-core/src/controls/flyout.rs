//! What the pickers' flyouts share: a calendar's and a colour panel's.

use crate::theme::ThemeHandle;
use crate::view::{ScopedView, View, ViewNode};

/// What `build` makes, for a popover of a control under `theme`. The
/// overlay layer it is mounted in is outside the control's own theme scope,
/// so it brings its theme.
pub(super) fn content(theme: &ThemeHandle, build: impl FnOnce() -> View + 'static) -> View {
    let theme = theme.clone();
    View {
        node: ViewNode::Scoped(ScopedView {
            build: Box::new(move || {
                theme.provide();
                build()
            }),
            scope: None,
            control: None,
        }),
    }
}

/// Whether the backend gives Return to a surface with the default role: a
/// flyout then keeps it from the default button of the window beneath.
pub(super) fn takes_return() -> bool {
    super::dispatch::current_capabilities().surface_button_roles
}
