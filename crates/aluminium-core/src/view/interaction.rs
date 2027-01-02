//! Interaction builder methods: accessibility, visibility, focus and
//! keyboard, control variants and label text policies.
//!
//! They live here, written against [`ElementBuilder`], rather than in each
//! widget's module, so the widget modules stay focused on their own props.

use super::{
    Button, CellGrid, Checkbox, Column, Divider, ElementBuilder, Image, IntoReactive, NumberInput,
    ProgressBar, RadioGroup, Row, Scroll, SecureInput, Select, Slider, Spacer, Surface, Switch,
    Text, TextArea, TextInput,
};
use crate::protocol::{
    AccessibilityRole, ButtonRole, ButtonStyle, ControlSize, Figures, FontFamily, Key, Modifiers,
    Prop, Shortcut, Truncation,
};
use crate::runtime::FocusHandle;
use std::rc::Rc;

/// `.hidden(..)` for every element builder, virtual containers included.
macro_rules! visibility_methods {
    ($($ty:ident),* $(,)?) => {$(
        impl $ty {
            /// Hide this view without destroying it: while hidden it takes
            /// no layout space and its native widgets are hidden, keeping
            /// their identity and state. Takes a `bool`, a closure, or a
            /// signal.
            pub fn hidden(mut self, hidden: impl IntoReactive<bool>) -> Self {
                self.el_mut().interaction.hidden = Some(hidden.into_reactive());
                self
            }
        }
    )*};
}

visibility_methods!(
    Column,
    Row,
    Spacer,
    Text,
    Button,
    TextInput,
    SecureInput,
    Checkbox,
    Slider,
    TextArea,
    Image,
    ProgressBar,
    Select,
    Switch,
    RadioGroup,
    NumberInput,
    Divider,
    Surface,
    Scroll,
);

/// Accessibility and tooltip methods for every native widget builder.
macro_rules! accessibility_methods {
    ($($ty:ident),* $(,)?) => {$(
        impl $ty {
            /// The accessible name read by assistive technology, replacing
            /// the visible text. Takes a string or a closure.
            pub fn a11y_label(mut self, label: impl IntoReactive<String>) -> Self {
                self.el_mut().push_reactive(label, Prop::AccessibilityLabel);
                self
            }
            /// A longer description of what the widget does, read after its
            /// name (a VoiceOver hint).
            pub fn a11y_help(mut self, help: impl IntoReactive<String>) -> Self {
                self.el_mut().push_reactive(help, Prop::AccessibilityHelp);
                self
            }
            /// Remove the widget (and its content) from the accessibility
            /// tree while keeping it visible. For decoration only.
            pub fn a11y_hidden(mut self, hidden: impl IntoReactive<bool>) -> Self {
                self.el_mut().push_reactive(hidden, Prop::AccessibilityHidden);
                self
            }
            /// Mark the widget as the selected one of its group (a list
            /// row, a tab), for assistive technology.
            pub fn a11y_selected(mut self, selected: impl IntoReactive<bool>) -> Self {
                self.el_mut().push_reactive(selected, Prop::AccessibilitySelected);
                self
            }
            /// Mark a control as required before its form is submitted, for
            /// assistive technology.
            pub fn a11y_required(mut self, required: impl IntoReactive<bool>) -> Self {
                self.el_mut().push_reactive(required, Prop::AccessibilityRequired);
                self
            }
            /// A semantic role tag for polish assertions (`"form.label"`,
            /// `"list.row"`), set by components. Core-only metadata: never
            /// sent to the backend nor exposed to assistive technology; read
            /// it with [`UiCore::polish_tag`](crate::UiCore::polish_tag) or
            /// [`WidgetSnapshot::polish_tag`](crate::inspect::WidgetSnapshot::polish_tag).
            pub fn polish_tag(mut self, tag: &'static str) -> Self {
                self.el_mut().handlers.polish_tag = Some(tag);
                self
            }
            /// A stable identifier for UI tests. Never read aloud.
            pub fn test_id(mut self, id: impl Into<String>) -> Self {
                self.el_mut()
                    .props
                    .push(Prop::AccessibilityIdentifier(id.into()));
                self
            }
            /// Help text shown when the pointer rests on the widget.
            pub fn tooltip(mut self, text: impl IntoReactive<String>) -> Self {
                self.el_mut().push_reactive(text, Prop::Tooltip);
                self
            }
        }
    )*};
}

accessibility_methods!(
    Text,
    Button,
    TextInput,
    SecureInput,
    Checkbox,
    Slider,
    TextArea,
    Image,
    ProgressBar,
    Select,
    Switch,
    RadioGroup,
    NumberInput,
    Divider,
    Surface,
    Scroll,
    CellGrid,
);

/// Focus methods for every builder whose widget can take keyboard focus.
macro_rules! focus_methods {
    ($($ty:ident),* $(,)?) => {$(
        impl $ty {
            /// Called with `true` when the widget gains keyboard focus and
            /// `false` when it loses it.
            pub fn on_focus(mut self, f: impl Fn(bool) + 'static) -> Self {
                self.el_mut().handlers.on_focus = Some(Rc::new(f));
                self
            }
            /// Request keyboard focus as soon as the widget is created.
            pub fn autofocus(mut self) -> Self {
                self.el_mut().interaction.autofocus = true;
                self
            }
            /// Bind a [`FocusHandle`] to this widget, so code elsewhere can
            /// move focus to it.
            pub fn focus_handle(mut self, handle: &FocusHandle) -> Self {
                self.el_mut().interaction.focus_handle = Some(handle.clone());
                self
            }
        }
    )*};
}

focus_methods!(
    Button,
    TextInput,
    SecureInput,
    Checkbox,
    Slider,
    TextArea,
    Select,
    Switch,
    RadioGroup,
    NumberInput,
    Surface,
);

/// `.control_size(..)` for the native controls.
macro_rules! control_size_methods {
    ($($ty:ident),* $(,)?) => {$(
        impl $ty {
            /// The control's size class: small, regular (the default) or
            /// large.
            pub fn control_size(mut self, size: ControlSize) -> Self {
                // Layout sizes the control from the metrics for its size.
                self.el_mut().style.control_size = size;
                self.el_mut().push_static_prop(Prop::ControlSize(size));
                self
            }
        }
    )*};
}

control_size_methods!(
    Button,
    TextInput,
    SecureInput,
    Checkbox,
    Slider,
    Select,
    Switch,
    RadioGroup,
    NumberInput,
);

/// `.font_family(..)` and `.figures(..)` for the controls with a text of
/// their own. Each sets that alone: in the themed tier the rest of the font
/// stays the theme's.
macro_rules! font_methods {
    ($($ty:ident),* $(,)?) => {$(
        impl $ty {
            /// The font family of the control's text. In the themed tier the
            /// platform's own families are the theme's fonts for them
            /// ([`FontSlots`](crate::theme::FontSlots)), except in a field,
            /// whose editor is the platform's.
            pub fn font_family(mut self, family: FontFamily) -> Self {
                self.el_mut().style.font_family = family;
                self.el_mut().push_static_prop(Prop::FontFamily(family));
                self
            }
            /// Proportional (the default) or tabular figures, as
            /// [`Text::figures`].
            pub fn figures(mut self, figures: Figures) -> Self {
                self.el_mut().push_static_prop(Prop::Figures(figures));
                self
            }
        }
    )*};
}

font_methods!(
    Button,
    TextInput,
    SecureInput,
    Checkbox,
    RadioGroup,
    NumberInput,
);

impl Button {
    /// The button's role in its window's keyboard model: Return activates
    /// the `Default` button and Escape the `Cancel` button.
    pub fn role(mut self, role: ButtonRole) -> Self {
        self.el_mut().push_static_prop(Prop::ButtonRole(role));
        self
    }
    /// The button's visual style.
    pub fn button_style(mut self, style: ButtonStyle) -> Self {
        self.el_mut().push_static_prop(Prop::ButtonStyle(style));
        self
    }
    /// A keyboard shortcut that clicks the button while its window is
    /// active, for example `Shortcut::primary('s')`.
    pub fn shortcut(mut self, shortcut: Shortcut) -> Self {
        // Sent in the keyboard platform's convention, resolved as the
        // button mounts: a button can be built before its core exists.
        self.el_mut().push_dyn_prop(
            Prop::KeyEquivalent(shortcut),
            std::rc::Rc::new(move || {
                Prop::KeyEquivalent(crate::runtime::platform_shortcut(shortcut))
            }),
        );
        self
    }
}

impl Text {
    /// Show at most `lines` lines (`0` means no limit); the core measures
    /// no more than that. Combine with [`Text::wrap`].
    pub fn line_limit(mut self, lines: u32) -> Self {
        self.el_mut().push_static_prop(Prop::LineLimit(lines));
        self
    }
    /// Cut text that does not fit with an ellipsis. A truncating label can
    /// shrink below its text width in a row.
    pub fn truncation(mut self, truncation: Truncation) -> Self {
        self.el_mut().push_static_prop(Prop::Truncation(truncation));
        self
    }
    /// Let the user select and copy the text.
    pub fn selectable(mut self, selectable: bool) -> Self {
        self.el_mut().push_static_prop(Prop::Selectable(selectable));
        self
    }
}

impl Surface {
    /// The accessibility role of this surface, so a composite control is
    /// exposed as the control it is. A surface with a click handler and no
    /// role is exposed as a button.
    pub fn a11y_role(mut self, role: AccessibilityRole) -> Self {
        self.el_mut()
            .push_static_prop(Prop::AccessibilityRole(role));
        self
    }
    /// Let the surface take keyboard focus (Tab stops at it). A surface
    /// with `on_click` or `on_key_down` is focusable by default;
    /// `.focusable(false)` opts it out, wherever it appears in the chain.
    pub fn focusable(mut self, focusable: bool) -> Self {
        self.el_mut().push_static_prop(Prop::Focusable(focusable));
        self
    }
    /// Called for each key pressed while the surface has focus. Makes the
    /// surface focusable unless it opts out with `.focusable(false)`.
    ///
    /// The key is not consumed: the backend goes on to its own handling
    /// (Space clicks a clickable surface, Return fires the window's default
    /// button). Use [`Surface::on_key_press`] to claim keys.
    pub fn on_key_down(mut self, f: impl Fn(Key, Modifiers) + 'static) -> Self {
        self.el_mut().handlers.on_key_down = Some(Rc::new(move |key, modifiers| {
            f(key, modifiers);
            false
        }));
        self
    }
    /// The surface's role in its window's keyboard model, as
    /// [`Button::role`] gives a native button: with
    /// [`ButtonRole::Default`], plain Return clicks it when the focused
    /// widget does not take the key; with [`ButtonRole::Cancel`], plain
    /// Escape does. The surface must be clickable (`on_click`) and is
    /// skipped while hidden or disabled. Among several, the first in
    /// document order wins, whether it is a surface or a native button. A
    /// surface that is hidden from assistive technology
    /// ([`a11y_hidden`](Self::a11y_hidden)) is no button to a user but, like
    /// a popover's backdrop, what has the key while it is there: it comes
    /// before all buttons, the topmost (last in document order) of several
    /// first. Themed buttons set this from their role. See "Keyboard dispatch" in `docs/BACKEND_CONTRACT.md`.
    ///
    /// Needs [`Capabilities::surface_button_roles`]; without it the core
    /// warns once when the surface mounts and sends nothing. `Normal` and `Destructive` have no
    /// keyboard meaning on a surface and send nothing either.
    ///
    /// [`Capabilities::surface_button_roles`]: crate::Capabilities::surface_button_roles
    pub fn button_role(mut self, role: ButtonRole) -> Self {
        // The last setter wins: a later `Normal` clears an earlier
        // `Default`. The capability is checked at mount.
        if matches!(role, ButtonRole::Default | ButtonRole::Cancel) {
            self.el_mut().push_static_prop(Prop::ButtonRole(role));
        } else {
            self.el_mut().clear_prop(Prop::ButtonRole(role));
        }
        self
    }
    /// [`Surface::on_key_down`] for a surface that claims keys: return
    /// `true` to consume the key, and the backend does nothing more with
    /// it (Space does not click the surface; Return does not fire the
    /// window's default button, nor Escape its cancel button). The focused
    /// widget has the first claim on every key; a key it does not consume
    /// continues as usual.
    pub fn on_key_press(mut self, f: impl Fn(Key, Modifiers) -> bool + 'static) -> Self {
        self.el_mut().handlers.on_key_down = Some(Rc::new(f));
        self
    }
}

impl Image {
    /// The accessibility role of this image (for example
    /// [`AccessibilityRole::Button`] for an image that acts as one).
    pub fn a11y_role(mut self, role: AccessibilityRole) -> Self {
        self.el_mut()
            .push_static_prop(Prop::AccessibilityRole(role));
        self
    }
}
