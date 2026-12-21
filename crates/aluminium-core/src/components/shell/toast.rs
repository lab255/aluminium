//! `Toast` and its per-window queue on the overlay layer.

use super::tags;
use crate::components::content::{paint_component, slot_tagged};
use crate::protocol::AccessibilityRole;
use crate::style::Align;
use crate::theme::{ColorToken, Space};
use crate::timer::IntervalHandle;
use crate::view::{show_overlay, Button, OverlayHandle, OverlayPlacement, Surface, Text};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

/// How long a toast stays, in milliseconds, unless it sets its own: five
/// seconds, libadwaita's default timeout (`AdwToast`). Platform guidance,
/// not a theme value, so no token covers it.
pub const DEFAULT_TOAST_TIMEOUT_MS: u64 = 5_000;

/// The props of a [`Toast`].
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct ToastProps {
    pub message: String,
    /// The title of its one action ("Undo"), if any.
    pub action: Option<String>,
    /// How long it stays, in milliseconds.
    pub timeout_ms: u64,
}

/// A transient message with at most one action (typically Undo), shown
/// at the bottom of the window on the overlay layer
/// (`DESIGN_SYSTEM.md` §5.2).
///
/// Toasts are queued per window: one shows at a time, each for its
/// timeout, and the next follows. A toast never takes keyboard focus. It
/// is in the accessibility tree while shown, named by its message.
///
/// ```no_run
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::shell::{use_toasts, Toast};
/// let toasts = use_toasts();
/// let button = Button::new("Delete").on_click(move || {
///     toasts.show(Toast::new("Contact deleted").action("Undo", || { /* restore */ }));
/// });
/// # let _ = button;
/// ```
#[derive(Clone)]
pub struct Toast {
    pub props: ToastProps,
    /// The `action` event.
    pub on_action: Option<Rc<dyn Fn()>>,
}

impl Toast {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            props: ToastProps {
                message: message.into(),
                action: None,
                timeout_ms: DEFAULT_TOAST_TIMEOUT_MS,
            },
            on_action: None,
        }
    }

    /// Its one action: a button titled `title`. Choosing it dismisses the
    /// toast.
    pub fn action(mut self, title: impl Into<String>, f: impl Fn() + 'static) -> Self {
        self.props.action = Some(title.into());
        self.on_action = Some(Rc::new(f));
        self
    }

    /// How long it stays, in milliseconds (at least 1).
    pub fn timeout(mut self, ms: u64) -> Self {
        self.props.timeout_ms = ms.max(1);
        self
    }
}

/// The toast showing in a window and those waiting.
#[derive(Default)]
pub(crate) struct ToastQueue {
    state: Rc<RefCell<QueueState>>,
}

#[derive(Default)]
struct QueueState {
    waiting: VecDeque<Toast>,
    current: Option<(OverlayHandle, IntervalHandle)>,
}

/// A window's toast queue, from [`use_toasts`]. Cheap to clone; keep it
/// for event handlers.
#[derive(Clone)]
pub struct Toasts {
    state: Rc<RefCell<QueueState>>,
}

/// The toast queue of the window being built. Call it while building and
/// keep the handle for event handlers.
///
/// # Panics
///
/// Outside a window's build.
pub fn use_toasts() -> Toasts {
    let context =
        super::app::shell_context().expect("use_toasts() must be called while building a window");
    Toasts {
        state: context.window.toasts.state.clone(),
    }
}

impl Toasts {
    /// A toast queue of its own, for a window an ops client opened
    /// (`Op::ShowToast`, W6-A2). Toasts show on the overlay layer of the
    /// window current when [`Toasts::show`] is called.
    pub(crate) fn detached() -> Self {
        Self {
            state: Rc::default(),
        }
    }

    /// Queue `toast`: it shows now if no toast is showing, else after the
    /// ones before it. Call it while handling one of the window's events
    /// (or building it).
    pub fn show(&self, toast: Toast) {
        let idle = {
            let mut state = self.state.borrow_mut();
            state.waiting.push_back(toast);
            state.current.as_ref().is_none_or(|(h, _)| !h.is_open())
        };
        if idle {
            next(&self.state);
        }
    }

    /// Dismiss the showing toast (the next one follows).
    pub fn dismiss(&self) {
        dismiss(&self.state);
    }

    /// Whether a toast is showing.
    pub fn is_showing(&self) -> bool {
        self.state
            .borrow()
            .current
            .as_ref()
            .is_some_and(|(h, _)| h.is_open())
    }

    /// How many toasts are waiting behind the one showing.
    pub fn waiting(&self) -> usize {
        self.state.borrow().waiting.len()
    }
}

/// Close the showing toast and show the next.
fn dismiss(state: &Rc<RefCell<QueueState>>) {
    let current = state.borrow_mut().current.take();
    if let Some((overlay, timer)) = current {
        timer.cancel();
        overlay.close();
    }
    next(state);
}

/// Show the next waiting toast, if nothing is showing.
fn next(state: &Rc<RefCell<QueueState>>) {
    let toast = {
        let mut s = state.borrow_mut();
        if s.current.as_ref().is_some_and(|(h, _)| h.is_open()) {
            return;
        }
        s.current = None;
        s.waiting.pop_front()
    };
    let Some(toast) = toast else {
        return;
    };
    let Toast { props, on_action } = toast;
    let weak = Rc::downgrade(state);
    let message = props.message.clone();
    let action = props.action.clone();
    let overlay = show_overlay(OverlayPlacement::Bottom, move || {
        let mut row = crate::view::Row::new()
            .gap(Space::Control)
            .align(Align::Center)
            .child(Text::new(message.clone()).color(ColorToken::Label).wrap());
        if let (Some(title), Some(f)) = (action.clone(), on_action.clone()) {
            let weak = weak.clone();
            let action_style = crate::reactive::untrack(|| {
                crate::theme::use_theme().with(|t| t.components.toast_action)
            });
            row = row.child(slot_tagged(
                Button::new(title)
                    .button_style(action_style)
                    .on_click(move || {
                        f();
                        if let Some(state) = weak.upgrade() {
                            dismiss(&state);
                        }
                    }),
                tags::TOAST_ACTION,
            ));
        }
        let surface = paint_component(
            Surface::new()
                .padding(crate::theme::Insets::ROW)
                .margin(Space::WindowMargin)
                // A status message: read out politely (below), without
                // taking focus.
                .a11y_role(AccessibilityRole::Status)
                .a11y_label(message.clone())
                .child(row),
            |c| c.toast,
        );
        slot_tagged(surface, tags::TOAST).into()
    });
    // Assistive technology would not notice it otherwise.
    crate::view::chrome::announce(props.message.clone());
    // Owned by the queue, not the scope of whoever showed the toast (which
    // may be gone before it fires): cancelled when the toast is dismissed.
    let weak = Rc::downgrade(state);
    let timer = crate::reactive::without_scope(|| {
        crate::timer::interval(props.timeout_ms, move || {
            if let Some(state) = weak.upgrade() {
                dismiss(&state);
            }
        })
    });
    state.borrow_mut().current = Some((overlay, timer));
}
