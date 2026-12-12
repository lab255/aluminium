//! Themed chrome around native text editors: text, secure and number
//! inputs, and the search field.
//!
//! The editor stays the platform's own widget, so text editing, the input
//! method, selection and the editing menu are native in both tiers, and
//! the editor is the accessibility element (with its own role, value and
//! placeholder). The chrome is a surface around it, painted from
//! `components.text_field` (or `search_field`) and following the editor's
//! hover and focus. It is presentational: an unnamed group with no
//! behaviour of its own, which assistive technology skips.

use super::dispatch::{element_view, reader};
use super::glyphs;
use super::indicator::glyph;
use super::state::{Machine, Painter};
use super::ControlKind;
use crate::protocol::{AccessibilityRole, Prop};
use crate::reactive::Signal;
use crate::style::{Align, Dim, Style};
use crate::theme::{use_theme, ColorToken, ComponentStyle, ControlStyle, Space, Theme};
use crate::view::{
    Element, ElementBuilder, IntoReactive, Reactive, Row, ScopedView, Surface, TextInput, View,
    ViewNode,
};
use std::rc::Rc;

/// The chrome's props: which style it takes and whether it is enabled
/// (it follows the editor's `Enabled`).
#[non_exhaustive]
pub struct FieldProps {
    pub enabled: Reactive<bool>,
}

/// Chrome around the native editor `el` (a text, secure or number input).
pub(super) fn from_element(_kind: ControlKind, el: Element) -> View {
    chrome(
        el,
        |t: &Theme| t.components.text_field,
        Vec::new(),
        Vec::new(),
    )
}

/// Wrap the editor `editor` in chrome painted from `pick`, with `leading`
/// and `trailing` views beside it.
fn chrome(
    mut editor: Element,
    pick: fn(&Theme) -> ComponentStyle,
    leading: Vec<View>,
    trailing: Vec<View>,
) -> View {
    let theme = use_theme();
    // The editor's enabled state is the chrome's (read, not taken: the
    // editor keeps its prop).
    let enabled: Rc<dyn Fn() -> bool> = match find_enabled(&editor) {
        Some(Reactive::Static(v)) => Rc::new(move || v),
        Some(Reactive::Dynamic(f)) => f,
        None => Rc::new(|| true),
    };
    let machine = Machine::new(enabled);
    let m = machine.clone();
    let painter = Painter {
        theme: theme.clone(),
        pick: Rc::new(pick),
        flags: Rc::new(move || m.flags(false)),
    };
    // The chrome takes the editor's place in layout and its visibility;
    // the editor fills the chrome. Focus behaviour (autofocus, a focus
    // handle) stays with the editor, which is what takes focus.
    let mut layout = std::mem::take(&mut editor.style);
    editor.style = Style {
        font_size: layout.font_size,
        font_family: layout.font_family,
        control_size: layout.control_size,
        flex_grow: 1.0,
        flex_shrink: 1.0,
        ..Style::default()
    };
    let hidden = editor.interaction.hidden.take();
    // Hover and focus on the editor drive the chrome.
    let app_focus = editor.handlers.on_focus.take();
    let m = machine.clone();
    editor.handlers.on_focus = Some(Rc::new(move |focused| m.focus(focused, &app_focus)));
    let app_hover = editor.handlers.on_hover.take();

    let mut row = Row::new().gap(Space::Related).align(Align::Center).grow();
    for view in leading {
        row = row.child(view);
    }
    row = row.child(element_view(editor));
    for view in trailing {
        row = row.child(view);
    }
    let m = machine.clone();
    let mut surface = Surface::new()
        .a11y_role(AccessibilityRole::Group)
        .on_hover(move |hovered| m.hover(hovered, &app_hover))
        .child(row);
    let el = surface.el_mut();
    if layout.align_items.is_none() {
        layout.align_items = Some(Align::Stretch);
    }
    if layout.justify_content.is_none() {
        layout.justify_content = Some(crate::style::Justify::Center);
    }
    el.style = layout;
    el.interaction.hidden = hidden;
    painter.paint(el, true);
    let padding = theme.with(|t| pick(t).rest.padding);
    super::shell::pad(&mut surface, padding);
    surface.into()
}

/// The editor's `Enabled`, static or reactive, without removing it.
fn find_enabled(el: &Element) -> Option<Reactive<bool>> {
    let kind = std::mem::discriminant(&Prop::Enabled(true));
    if let Some(Prop::Enabled(v)) = el
        .props
        .iter()
        .rev()
        .find(|p| std::mem::discriminant(*p) == kind)
    {
        return Some(Reactive::Static(*v));
    }
    let dynamic = el
        .dyn_props
        .iter()
        .rev()
        .find(|d| d.kind() == kind)?
        .clone();
    Some(Reactive::Dynamic(Rc::new(move || {
        matches!(dynamic.eval(), Prop::Enabled(true))
    })))
}

// ---------------------------------------------------------------------------
// Search field

/// A search field: themed chrome (`components.search_field`) around a
/// native text input, with a magnifying glass and a clear button. It has
/// no native kind, so it is themed on every platform; the editor inside is
/// native, so typing, the input method and accessibility are the
/// platform's.
///
/// Data-shaped: the props are the placeholder, the text and whether it is
/// enabled; the events are `on_input` and `on_submit`.
pub struct SearchField {
    placeholder: String,
    text: Option<Reactive<String>>,
    bound: Option<Signal<String>>,
    enabled: Reactive<bool>,
    on_input: Option<Rc<dyn Fn(String)>>,
    on_submit: Option<Rc<dyn Fn()>>,
    a11y_label: Option<String>,
    test_id: Option<String>,
    style: Style,
}

impl SearchField {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        SearchField {
            placeholder: String::new(),
            text: None,
            bound: None,
            enabled: Reactive::Static(true),
            on_input: None,
            on_submit: None,
            a11y_label: None,
            test_id: None,
            style: Style::default(),
        }
    }

    /// The hint shown while the field is empty.
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder = text.into();
        self
    }
    /// Two-way bind the query to a signal; the clear button empties it.
    pub fn bind(mut self, s: Signal<String>) -> Self {
        self.bound = Some(s);
        self
    }
    /// The query, reactively (one-way; pair with `on_input`).
    pub fn text(mut self, f: impl Fn() -> String + 'static) -> Self {
        self.text = Some(Reactive::Dynamic(Rc::new(f)));
        self
    }
    /// Called after every edit (and when the clear button empties it).
    pub fn on_input(mut self, f: impl Fn(String) + 'static) -> Self {
        self.on_input = Some(Rc::new(f));
        self
    }
    /// Called when Return is pressed.
    pub fn on_submit(mut self, f: impl Fn() + 'static) -> Self {
        self.on_submit = Some(Rc::new(f));
        self
    }
    /// Enable or disable: a `bool`, a closure or a signal.
    pub fn enabled(mut self, enabled: impl IntoReactive<bool>) -> Self {
        self.enabled = enabled.into_reactive();
        self
    }
    /// The accessible name (the placeholder is read too).
    pub fn a11y_label(mut self, label: impl Into<String>) -> Self {
        self.a11y_label = Some(label.into());
        self
    }
    /// A stable identifier for UI tests, on the editor.
    pub fn test_id(mut self, id: impl Into<String>) -> Self {
        self.test_id = Some(id.into());
        self
    }
    /// Grow along the parent's main axis.
    pub fn grow(mut self) -> Self {
        self.style.flex_grow = 1.0;
        self
    }
    /// A fixed width in points.
    pub fn width(mut self, width: f32) -> Self {
        self.style.width = Dim::Px(width);
        self
    }
}

impl From<SearchField> for View {
    fn from(f: SearchField) -> View {
        let SearchField {
            placeholder,
            text,
            bound,
            enabled,
            on_input,
            on_submit,
            a11y_label,
            test_id,
            style,
        } = f;
        let mut input = TextInput::new().placeholder(placeholder);
        // The query, for the clear button: the bound signal or the one-way
        // text (empty when there is neither).
        let query: Rc<dyn Fn() -> String> = match (&bound, &text) {
            (Some(s), _) => {
                let s = *s;
                Rc::new(move || s.get())
            }
            (None, Some(t)) => match t {
                Reactive::Static(v) => {
                    let v = v.clone();
                    Rc::new(move || v.clone())
                }
                Reactive::Dynamic(f) => f.clone(),
            },
            (None, None) => Rc::new(String::new),
        };
        if let Some(s) = bound {
            input = input.bind(s);
        } else if let Some(t) = text {
            let t = reader(t);
            input = input.text(move || t());
        }
        if let Some(f) = on_input.clone() {
            input = input.on_input(move |s| f(s));
        }
        if let Some(f) = on_submit {
            input = input.on_submit(move || f());
        }
        let enabled = reader(enabled);
        let e = enabled.clone();
        input = input.enabled(move || e());
        if let Some(label) = a11y_label {
            input = input.a11y_label(label);
        }
        if let Some(id) = test_id {
            input = input.test_id(id);
        }
        let mut editor = match View::from(input.control_style(ControlStyle::Native)).node {
            ViewNode::Element(el) => *el,
            _ => unreachable!("a native control is its element"),
        };
        editor.style = style;

        scoped(move || {
            let theme = use_theme();
            let size = theme.with(|t| t.type_scale.body.size);
            let machine = Machine::new(Rc::new(|| true));
            let m = machine.clone();
            let secondary = Painter {
                theme: theme.clone(),
                pick: Rc::new(|t: &Theme| {
                    let mut style = t.components.search_field;
                    style.rest.foreground = Some(ColorToken::SecondaryLabel.into());
                    style
                }),
                flags: Rc::new(move || m.flags(false)),
            };
            let magnifier = glyph(glyphs::magnifier(), size, &secondary);
            let clear = {
                let query = query.clone();
                let hidden = query.clone();
                let on_input = on_input.clone();
                Surface::new()
                    .a11y_label("Clear")
                    .a11y_role(AccessibilityRole::Button)
                    .focusable(false)
                    .on_click(move || {
                        if query().is_empty() {
                            return;
                        }
                        if let Some(s) = bound {
                            s.set(String::new());
                        }
                        if let Some(f) = &on_input {
                            f(String::new());
                        }
                    })
                    .hidden(move || hidden().is_empty())
                    .child(glyph(glyphs::cross(), size, &secondary))
            };
            chrome(
                editor,
                |t: &Theme| t.components.search_field,
                vec![magnifier.into()],
                vec![clear.into()],
            )
        })
    }
}

/// A view built at mount, inside the theme scopes around it.
pub(super) fn scoped(build: impl FnOnce() -> View + 'static) -> View {
    View {
        node: ViewNode::Scoped(ScopedView {
            build: Box::new(build),
            scope: None,
        }),
    }
}
