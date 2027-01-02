//! The outer surface every themed control is: the one accessibility
//! element, the focus and key target, the press target.

use super::dispatch::Common;
use super::state::{Machine, Painter};
use crate::protocol::{
    AccessibilityRole, Key, Modifiers, PointerButton, PointerEvent, PointerMask, PointerPhase,
    Prop, WidgetKind,
};
use crate::style::{Align, Dim, Justify};
use crate::theme::{ComponentStyle, Insets, Theme};
use crate::view::{Element, ElementBuilder, Surface, View};
use std::rc::Rc;

/// What a control does when the user presses it (a click, Space, Return,
/// or the platform's accessibility press action).
pub(super) type Activate = Rc<dyn Fn()>;

/// A key handler for the keys a control handles beyond its press: returns
/// whether it used the key.
pub(super) type Keys = Rc<dyn Fn(Key, Modifiers) -> bool>;

/// The outer surface of a themed control.
pub(super) struct Shell {
    pub role: AccessibilityRole,
    pub machine: Machine,
    pub common: Common,
    /// The accessible name when the app gave no `.a11y_label(..)`: the
    /// control's visible text, if it has any.
    pub name: Option<Rc<dyn Fn() -> String>>,
    /// The press action; `None` for a control the user does not press
    /// (a progress bar).
    pub activate: Option<Activate>,
    /// Keys beyond the press (arrows on a slider, say).
    pub keys: Option<Keys>,
    /// Pointer presses and drags, for a control the user drags (a
    /// slider's thumb). Reported after the pressed state is updated.
    pub drag: Option<Rc<dyn Fn(PointerEvent)>>,
}

impl Shell {
    /// The surface, holding `content`, painted by `painter` (with the
    /// focus ring when `ring`). It takes the control's layout style, with
    /// content centred unless the app aligned it.
    pub fn build(self, content: Vec<View>, painter: Option<&Painter>, ring: bool) -> Surface {
        let Shell {
            role,
            machine,
            mut common,
            name,
            activate,
            keys,
            drag,
        } = self;
        let interactive = activate.is_some() || keys.is_some();
        let mut surface = Surface::new().a11y_role(role).children(content);

        // Hover and focus drive the look; the app's handlers still run.
        let on_hover = common.on_hover.take();
        if interactive || on_hover.is_some() {
            let m = machine.clone();
            surface = surface.on_hover(move |hovered| m.hover(hovered, &on_hover));
        }
        let on_focus = common.on_focus.take();

        if interactive {
            let m = machine.clone();
            surface = surface.on_focus(move |focused| m.focus(focused, &on_focus));
            restore_focus(&mut common.interaction, &machine);
            let takes_focus = pressed_control_needs_focus(role);
            let takes_focus = takes_focus.then(|| common.interaction.focus_handle.clone());
            let takes_focus = takes_focus.flatten();
            let m = machine.clone();
            let mask = if drag.is_some() {
                PointerMask::PRESS | PointerMask::DRAG
            } else {
                PointerMask::PRESS
            };
            surface = surface.on_pointer_events(mask, move |event| {
                // Only the primary button presses or drags a control; a
                // secondary press is the context menu's.
                if event.button != Some(PointerButton::Primary) {
                    return;
                }
                m.pointer(&event);
                if event.phase == PointerPhase::Down && m.is_enabled() {
                    if let Some(control) = &takes_focus {
                        control.focus();
                    }
                }
                if let Some(drag) = &drag {
                    drag(event);
                }
            });
            if let Some(activate) = activate.clone() {
                let m = machine.clone();
                surface = surface.on_click(move || {
                    if m.is_enabled() {
                        activate();
                    }
                });
            }
            // The focused control has the first claim on a key. Where the
            // platform's focused button takes Return (Windows, GTK), Return
            // presses it and is consumed, so the window's default button does
            // not also fire; on macOS Return goes on to the default button.
            // The control's own keys come first and are consumed when used,
            // and anything else continues. Space presses through the click the backend
            // reports for it, on every platform.
            let return_presses = return_presses_focused_button();
            let m = machine.clone();
            surface = surface.on_key_press(move |key, modifiers| {
                if !m.is_enabled() {
                    return false;
                }
                if keys.as_ref().is_some_and(|keys| keys(key, modifiers)) {
                    return true;
                }
                if return_presses && key == Key::Enter && modifiers.is_empty() {
                    if let Some(activate) = &activate {
                        activate();
                        return true;
                    }
                }
                false
            });
        } else if on_focus.is_some() {
            let m = machine.clone();
            surface = surface.on_focus(move |focused| m.focus(focused, &on_focus));
        }

        let el = surface.el_mut();
        let mut style = std::mem::take(&mut common.style);
        if style.align_items.is_none() {
            style.align_items = Some(Align::Center);
        }
        if style.justify_content.is_none() {
            style.justify_content = Some(Justify::Center);
        }
        // Laid out as the native control it stands in for.
        style.control_kind = native_twin(role);
        el.style = style;
        if let Some(painter) = painter {
            painter.paint(el, ring && super::state::rings_itself());
        }
        let enabled = machine.enabled.clone();
        el.push_dynamic(Prop::Enabled, move || enabled());
        if interactive {
            let enabled = machine.enabled.clone();
            el.push_dynamic(Prop::Focusable, move || enabled());
        }
        match common.a11y_label.take() {
            Some(label) => el.push_reactive(label, Prop::AccessibilityLabel),
            None => {
                if let Some(name) = name {
                    el.push_dynamic(Prop::AccessibilityLabel, move || name());
                }
            }
        }
        common.apply_props(el);
        surface
    }
}

/// Whether Return presses the focused button on the platform whose idiom
/// applies: yes on Windows and GTK/libadwaita, no on macOS (Return is the
/// default button's there; Space presses the focused control).
fn return_presses_focused_button() -> bool {
    use crate::theme::Platform;
    let platform =
        crate::runtime::with_current_host(|host, _, _| host.platform()).unwrap_or(Platform::MacOS);
    matches!(platform, Platform::Windows | Platform::Linux)
}

/// Whether a press on a control that is not for text gives it the focus on the
/// platform whose idiom applies, as on its own controls: yes on Windows and GNOME,
/// no on macOS and iPadOS, where the focus stays in the text field that has it.
pub(super) fn press_takes_focus() -> bool {
    use crate::theme::Platform;
    let platform =
        crate::runtime::with_current_host(|host, _, _| host.platform()).unwrap_or(Platform::MacOS);
    matches!(platform, Platform::Windows | Platform::Linux)
}

/// Whether the core gives a drawn control of `role` the focus at a press on it. It
/// does where the system's own control takes it and the backend gives it to no
/// surface of its own accord: on GNOME, where GTK's button, check button, scale and
/// drop-down take it, and its switch does not. Win32 and WinUI give it themselves.
pub(crate) fn pressed_control_needs_focus(role: AccessibilityRole) -> bool {
    use crate::theme::Platform;
    let platform = crate::runtime::with_current_host(|host, _, _| host.platform());
    platform == Some(Platform::Linux) && role != AccessibilityRole::Switch
}

/// The native control a themed control with accessibility role `role`
/// stands in for, for layout. A segmented control (a radio group to
/// assistive technology) sizes like one.
fn native_twin(role: AccessibilityRole) -> Option<WidgetKind> {
    use AccessibilityRole as R;
    Some(match role {
        R::Button => WidgetKind::Button,
        R::Checkbox => WidgetKind::Checkbox,
        R::Switch => WidgetKind::Switch,
        R::Slider => WidgetKind::Slider,
        R::ProgressIndicator => WidgetKind::ProgressBar,
        R::PopUpButton => WidgetKind::Select,
        R::RadioGroup => WidgetKind::RadioGroup,
        R::Separator => WidgetKind::Divider,
        _ => return None,
    })
}

/// Size `surface` from the theme in scope, now and whenever it changes:
/// `size` gives its minimum height and its padding (each `None` to leave
/// it). The app's own height or padding wins.
pub(super) fn control_box(
    surface: &mut Surface,
    size: impl Fn(&Theme) -> (Option<f32>, Option<Insets>) + Send + Sync + 'static,
) {
    let style = &mut surface.el_mut().style;
    let app_height = style.height != Dim::Auto || style.min_height != Dim::Auto;
    let app_padding = style.padding != crate::style::Edges::default()
        || style.tokens.as_ref().is_some_and(|t| t.padding.is_some());
    style.set_sizer(move |theme, style| {
        let (height, padding) = size(theme);
        if let (Some(height), false) = (height, app_height) {
            style.min_height = Dim::Px(height);
        }
        if let (Some(padding), false) = (padding, app_padding) {
            style.padding = padding.resolve(theme);
        }
    });
}

/// Size `el` from the theme in scope, now and whenever it changes: `size`
/// gives its width and height (`None` leaves an axis to layout).
pub(super) fn sized(
    el: &mut Element,
    size: impl Fn(&Theme) -> (Option<f32>, Option<f32>) + Send + Sync + 'static,
) {
    el.style.set_sizer(move |theme, style| {
        let (width, height) = size(theme);
        if let Some(width) = width {
            style.width = Dim::Px(width);
        }
        if let Some(height) = height {
            style.height = Dim::Px(height);
        }
    });
}

/// A part sized by its component style's resting width and height.
pub(super) fn part(el: &mut Element, pick: fn(&Theme) -> ComponentStyle) {
    sized(el, move |t| pick(t).rest.resolved_size(t));
}

/// A rebuild that keeps a widget (and its focus) builds a new, unfocused
/// machine, and no focus event follows: read the focus back once the new
/// build is mounted, so the ring stays. `interaction` is the focusable
/// element's (it gains a focus handle if it has none).
pub(super) fn restore_focus(interaction: &mut crate::view::Interaction, machine: &Machine) {
    let handle = interaction
        .focus_handle
        .get_or_insert_with(crate::view::FocusHandle::new)
        .clone();
    let focused = machine.focused;
    when_focus_kept(&handle, move || {
        let _ = focused.try_set(true);
    });
}

/// Run `f` once the build being made is mounted, where the widget of
/// `handle` has the keyboard focus by then: a rebuild kept it, and the new
/// build has not heard of it (see [`restore_focus`]).
pub(super) fn when_focus_kept(handle: &crate::view::FocusHandle, f: impl FnOnce() + 'static) {
    let handle = handle.clone();
    crate::runtime::after_batch(move || {
        if handle.is_focused() {
            f();
        }
    });
}
