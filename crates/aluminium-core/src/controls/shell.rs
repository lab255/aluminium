//! The outer surface every themed control is: the one accessibility
//! element, the focus and key target, the press target.

use super::dispatch::Common;
use super::state::{Machine, Painter};
use crate::protocol::{AccessibilityRole, Key, Modifiers, PointerEvent, PointerMask, Prop};
use crate::style::{Align, Dim, Justify};
use crate::view::{ElementBuilder, Surface, View};
use std::cell::Cell;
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
            // A Return press is reported as a key and, on backends that
            // press a focused clickable surface on Return, as a click right
            // after it. `skip` drops that click; anything else the user
            // does in between (a pointer press, another key, a focus
            // change) clears it, so a later click is never lost.
            let skip = Rc::new(Cell::new(false));
            let m = machine.clone();
            let s = skip.clone();
            surface = surface.on_focus(move |focused| {
                s.set(false);
                m.focus(focused, &on_focus);
            });
            let m = machine.clone();
            let s = skip.clone();
            let mask = if drag.is_some() {
                PointerMask::PRESS | PointerMask::DRAG
            } else {
                PointerMask::PRESS
            };
            surface = surface.on_pointer_events(mask, move |event| {
                s.set(false);
                m.pointer(&event);
                if let Some(drag) = &drag {
                    drag(event);
                }
            });
            if let Some(activate) = activate.clone() {
                let m = machine.clone();
                let s = skip.clone();
                surface = surface.on_click(move || {
                    if s.replace(false) || !m.is_enabled() {
                        return;
                    }
                    activate();
                });
            }
            let m = machine.clone();
            surface = surface.on_key_down(move |key, modifiers| {
                skip.set(false);
                if !m.is_enabled() {
                    return;
                }
                // Space presses through the click the backend reports.
                if key == Key::Enter && modifiers.is_empty() {
                    if let Some(activate) = &activate {
                        activate();
                        skip.set(true);
                        return;
                    }
                }
                if let Some(keys) = &keys {
                    keys(key, modifiers);
                }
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
        el.style = style;
        if let Some(painter) = painter {
            painter.paint(el, ring);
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

/// Size `surface` to at least `height` unless the app sized it.
pub(super) fn min_height(surface: &mut Surface, height: f32) {
    let style = &mut surface.el_mut().style;
    if style.height == Dim::Auto && style.min_height == Dim::Auto {
        style.min_height = Dim::Px(height);
    }
}

/// Pad `surface` by the style's `padding` unless the app padded it.
/// Token padding stays a token, so it follows theme changes.
pub(super) fn pad(surface: &mut Surface, padding: Option<crate::theme::Insets>) {
    let Some(padding) = padding else {
        return;
    };
    let style = &mut surface.el_mut().style;
    let tokened = style.tokens.as_ref().is_some_and(|t| t.padding.is_some());
    if style.padding == crate::style::Edges::default() && !tokened {
        style.set_padding(padding);
    }
}
