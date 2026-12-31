//! Themed chrome around native text editors: text, secure and number
//! inputs, and the search field.
//!
//! The editor stays the platform's own widget, so text editing, the input
//! method, selection and the editing menu are native in both tiers, and
//! the editor is the accessibility element (with its own role, value and
//! placeholder). The chrome is a surface around it, painted from
//! `components.text_field` (or `search_field`) and following the editor's
//! hover and focus. It is presentational: an unnamed group with no
//! behaviour of its own, which assistive technology skips. It carries
//! `Prop::FieldChrome`, so the backend draws no frame of the editor's own
//! inside it.
//!
//! A borderless editor (`Prop::Borderless`, from `.borderless()`) gets
//! plain chrome (`components.plain_text_field`): no fill or border, focus
//! shown as the idiom shows it. The editor keeps the prop, so a native
//! editor draws no frame in either tier.

use super::dispatch::{element_view, reader};
use super::glyphs;
use super::indicator::glyph;
use super::state::{Machine, Painter};
use super::ControlKind;
use crate::protocol::{AccessibilityRole, CursorKind, Prop, WidgetKind};
use crate::reactive::{signal, untrack, Signal};
use crate::style::{Align, Dim, Style};
use crate::theme::{use_theme, ColorToken, ComponentStyle, ControlStyle, Space, Theme};
use crate::view::{
    Element, ElementBuilder, IntoReactive, Reactive, Row, ScopedView, Surface, TextInput, View,
    ViewNode,
};
use std::rc::Rc;

/// Provided by a [`Field`](crate::components::content::Field) with an
/// error around its control: whether the field is in error now (tracked).
/// A themed field's chrome built in its scope paints the theme's
/// [`Components::field_error`](crate::theme::Components) over its rest,
/// hover and pressed states while it is (R5-W8); focus keeps the focus
/// ring.
#[derive(Clone)]
pub(crate) struct FieldInvalid(pub(crate) Rc<dyn Fn() -> bool>);

/// Chrome around the native editor `el` (a text, secure or number input).
pub(super) fn from_element(kind: ControlKind, el: Element) -> View {
    let native = match kind {
        ControlKind::SecureInput => WidgetKind::SecureInput,
        ControlKind::NumberInput => WidgetKind::NumberInput,
        _ => WidgetKind::TextInput,
    };
    let borderless = el.props.iter().any(|p| matches!(p, Prop::Borderless(true)));
    let pick: fn(&Theme) -> ComponentStyle = if borderless {
        |t| t.components.plain_text_field
    } else {
        |t| t.components.text_field
    };
    chrome(el, native, pick, Vec::new(), Vec::new())
}

/// Wrap the editor `editor` in chrome painted from `pick`, with `leading`
/// and `trailing` views beside it.
fn chrome(
    mut editor: Element,
    native: WidgetKind,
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
    let styled: Rc<dyn Fn(&Theme) -> ComponentStyle> =
        match crate::reactive::use_context::<FieldInvalid>() {
            Some(FieldInvalid(invalid)) => Rc::new(move |t: &Theme| {
                let mut style = pick(t);
                if invalid() {
                    let error = t.components.field_error;
                    style.rest = error.or(style.rest);
                    style.hover = error.or(style.hover);
                    style.pressed = error.or(style.pressed);
                }
                style
            }),
            None => Rc::new(pick),
        };
    let painter = Painter {
        theme: theme.clone(),
        pick: styled,
        flags: Rc::new(move || m.flags(false)),
        cap: super::state::control_cap(editor.style.control_size),
    };
    // The chrome takes the editor's place in layout and its visibility;
    // the editor fills the chrome. Focus behaviour (autofocus, a focus
    // handle) stays with the editor, which is what takes focus.
    let size = editor.style.control_size;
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
    super::shell::restore_focus(&mut editor.interaction, &machine);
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
    // Structural: the backend draws no frame of the editor's own in here.
    el.push_static_prop(Prop::FieldChrome(true));
    if layout.align_items.is_none() {
        layout.align_items = Some(Align::Stretch);
    }
    if layout.justify_content.is_none() {
        layout.justify_content = Some(crate::style::Justify::Center);
    }
    // Laid out as the native field it stands in for.
    layout.control_kind = Some(native);
    el.style = layout;
    el.interaction.hidden = hidden;
    painter.paint(el, true);
    // At least the theme's control height, as the other themed controls
    // are (and as the painter's radius cap assumes).
    super::shell::control_box(&mut surface, move |t| {
        (Some(t.metrics.control_height(size)), pick(t).rest.padding)
    });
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
    props: SearchFieldProps,
    /// The signal `bind` gave, written by edits and by the clear button.
    bound: Option<Signal<String>>,
    on_input: Option<Rc<dyn Fn(String)>>,
    on_submit: Option<Rc<dyn Fn()>>,
    a11y_label: Option<String>,
    test_id: Option<String>,
    client: Option<crate::runtime::tree::NodeId>,
    focus: Option<crate::view::FocusHandle>,
    on_focus: Option<Rc<dyn Fn(bool)>>,
    cursor: Option<CursorKind>,
    style: Style,
}

/// A search field's props, as plain data: what the core needs to draw it.
/// Its events are `on_input` and `on_submit`.
#[non_exhaustive]
pub struct SearchFieldProps {
    /// The hint shown while the field is empty.
    pub placeholder: String,
    /// The query, one-way (`None`: the field keeps its own).
    pub text: Option<Reactive<String>>,
    pub enabled: Reactive<bool>,
}

impl SearchFieldProps {
    /// An empty, enabled field with no placeholder that keeps its own
    /// query.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        SearchFieldProps {
            placeholder: String::new(),
            text: None,
            enabled: Reactive::Static(true),
        }
    }
}

impl SearchField {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        SearchField::with_props(SearchFieldProps::new())
    }

    /// A field from its props.
    pub fn with_props(props: SearchFieldProps) -> Self {
        SearchField {
            props,
            bound: None,
            on_input: None,
            on_submit: None,
            a11y_label: None,
            test_id: None,
            client: None,
            focus: None,
            on_focus: None,
            cursor: None,
            style: Style::default(),
        }
    }

    /// The hint shown while the field is empty.
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.props.placeholder = text.into();
        self
    }
    /// Two-way bind the query to a signal; the clear button empties it.
    pub fn bind(mut self, s: Signal<String>) -> Self {
        self.bound = Some(s);
        self.props.text = None;
        self
    }
    /// The query, reactively (one-way; pair with `on_input`).
    pub fn text(mut self, f: impl Fn() -> String + 'static) -> Self {
        self.props.text = Some(Reactive::Dynamic(Rc::new(f)));
        self.bound = None;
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
    /// Enable or disable: a `bool`, a closure or a signal. A disabled
    /// field cannot be edited or cleared.
    pub fn enabled(mut self, enabled: impl IntoReactive<bool>) -> Self {
        self.props.enabled = enabled.into_reactive();
        self
    }
    /// The accessible name (the placeholder is read too).
    /// See `Interaction::client`.
    pub(crate) fn client(mut self, id: crate::runtime::tree::NodeId) -> Self {
        self.client = Some(id);
        self
    }
    pub fn a11y_label(mut self, label: impl Into<String>) -> Self {
        self.a11y_label = Some(label.into());
        self
    }
    /// A stable identifier for UI tests, on the editor.
    pub fn test_id(mut self, id: impl Into<String>) -> Self {
        self.test_id = Some(id.into());
        self
    }
    /// Bind a focus handle to the editor, so code elsewhere can move
    /// focus to the field.
    pub fn focus_handle(mut self, handle: &crate::view::FocusHandle) -> Self {
        self.focus = Some(handle.clone());
        self
    }
    /// Called with `true` when the editor gains keyboard focus and `false`
    /// when it loses it.
    pub fn on_focus(mut self, f: impl Fn(bool) + 'static) -> Self {
        self.on_focus = Some(Rc::new(f));
        self
    }
    /// The pointer's appearance while it is over the editor.
    pub fn cursor(mut self, cursor: CursorKind) -> Self {
        self.cursor = Some(cursor);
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
            props:
                SearchFieldProps {
                    placeholder,
                    text,
                    enabled,
                },
            bound,
            on_input,
            on_submit,
            a11y_label,
            test_id,
            client,
            focus,
            on_focus,
            cursor,
            style,
        } = f;
        let mut input = TextInput::new().placeholder(placeholder);
        // The query, for the clear button: the one-way text if the app
        // drives it, else a signal (the bound one, or the field's own) the
        // editor is bound to. The field's own is bound below, once the
        // editor is an element.
        let mut keeps_own = false;
        let (query, own): (Rc<dyn Fn() -> String>, Option<Signal<String>>) = match text {
            Some(t) => {
                let t = reader(t);
                let q = t.clone();
                input = input.text(move || t());
                (q, None)
            }
            None => {
                let s = match bound {
                    Some(s) => {
                        input = input.bind(s);
                        s
                    }
                    None => {
                        keeps_own = true;
                        signal(String::new())
                    }
                };
                (Rc::new(move || s.get()), Some(s))
            }
        };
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
        if let Some(handle) = &focus {
            input = input.focus_handle(handle);
        }
        if let Some(f) = on_focus {
            input = input.on_focus(move |focused| f(focused));
        }
        if let Some(cursor) = cursor {
            input = input.cursor(cursor);
        }
        let mut editor = match View::from(input.control_style(ControlStyle::Native)).node {
            ViewNode::Element(el) => *el,
            _ => unreachable!("a native control is its element"),
        };
        editor.style = style;
        editor.interaction.client = client;
        if let (true, Some(s)) = (keeps_own, own) {
            bind_own_query(&mut editor, s);
        }

        scoped(move || {
            let theme = use_theme();
            // Clear shows, and acts, only while a section's gate allows it
            // too (review r1 #2).
            let enabled = super::state::gated(enabled);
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
                cap: None,
            };
            let magnifier = glyph(glyphs::magnifier(), |t| t.type_scale.body.size, &secondary);
            let clear = {
                let query = query.clone();
                let on_input = on_input.clone();
                let can_clear = Rc::new(move || enabled() && !query().is_empty());
                let c = can_clear.clone();
                // Shown, and pressable, only while there is something to
                // clear and the field is enabled.
                Surface::new()
                    .a11y_label("Clear")
                    .a11y_role(AccessibilityRole::Button)
                    .focusable(false)
                    .on_click(move || {
                        if !untrack(|| c()) {
                            return;
                        }
                        if let Some(s) = own {
                            s.set(String::new());
                        }
                        if let Some(f) = &on_input {
                            f(String::new());
                        }
                    })
                    .hidden(move || !can_clear())
                    .child(glyph(
                        glyphs::cross(),
                        |t| t.type_scale.body.size,
                        &secondary,
                    ))
            };
            chrome(
                editor,
                WidgetKind::TextInput,
                |t: &Theme| t.components.search_field,
                vec![magnifier.into()],
                vec![clear.into()],
            )
        })
    }
}

/// Two-way bind the editor to the field's own query `s`. The query lives as
/// long as the editor, not the build: when a rebuild of an enclosing view
/// reuses the editor, the new signal starts from the text the editor shows
/// instead of emptying it.
fn bind_own_query(editor: &mut Element, s: Signal<String>) {
    let seeded = std::cell::Cell::new(false);
    editor.push_dynamic(Prop::Text, move || {
        if !seeded.replace(true) {
            if let Some(text) = crate::runtime::reused_editor_text() {
                s.set(text);
            }
        }
        s.get()
    });
    editor.handlers.input_writeback = Some(Rc::new(move |text: String| s.set(text)));
}

/// A view built at mount, inside the theme scopes around it.
pub(super) fn scoped(build: impl FnOnce() -> View + 'static) -> View {
    View {
        place: None,
        node: ViewNode::Scoped(ScopedView {
            told: None,
            shape: crate::view::ViewShape::Unknown,
            build: Box::new(build),
            scope: None,
            control: None,
            inline: None,
        }),
    }
}
