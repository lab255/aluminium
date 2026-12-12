//! Slots, polish tags, and how a field's label reaches its control.

use crate::protocol::Prop;
use crate::view::{Element, ElementKind, View, ViewNode};
use std::mem::discriminant;
use std::rc::Rc;

/// Slot content: a function that builds a view. Components rebuild their
/// slots when they re-present (a [`Form`](super::Form) switching between
/// grouped rows and stacked labels, a [`List`](super::List) re-rendering a
/// row), so a slot is a builder rather than a built view.
///
/// Slot builders run untracked: reading a signal in one does not rebuild
/// the component. Create state outside the builder and bind it inside
/// (`move || TextInput::new().bind(name)`), so a rebuild finds the same
/// state; use [`Dyn`](crate::view::Dyn) inside a slot for structure that
/// follows a signal.
pub type Slot = Rc<dyn Fn() -> View>;

/// Make a [`Slot`] from a view builder.
pub fn slot<V: Into<View>>(build: impl Fn() -> V + 'static) -> Slot {
    Rc::new(move || build().into())
}

/// Build a slot's view, untracked (see [`Slot`]).
pub(crate) fn build(slot: &Slot) -> View {
    crate::reactive::untrack(|| slot())
}

/// Text a component shows that may follow a signal: a field's error, a
/// banner's message.
#[derive(Clone)]
pub enum TextSource {
    Static(String),
    Dynamic(Rc<dyn Fn() -> String>),
}

impl TextSource {
    /// The current text. Tracked when dynamic.
    pub fn get(&self) -> String {
        match self {
            TextSource::Static(s) => s.clone(),
            TextSource::Dynamic(f) => f(),
        }
    }
}

impl std::fmt::Debug for TextSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TextSource::Static(s) => f.debug_tuple("Static").field(s).finish(),
            TextSource::Dynamic(_) => f.write_str("Dynamic(..)"),
        }
    }
}

impl From<&str> for TextSource {
    fn from(s: &str) -> Self {
        TextSource::Static(s.to_string())
    }
}

impl From<String> for TextSource {
    fn from(s: String) -> Self {
        TextSource::Static(s)
    }
}

impl<F: Fn() -> String + 'static> From<F> for TextSource {
    fn from(f: F) -> Self {
        TextSource::Dynamic(Rc::new(f))
    }
}

/// The tags components put on the native widgets they create, as their
/// test identifier (`AccessibilityIdentifier`), so the `polish` assertions
/// (`DESIGN_SYSTEM.md` §9.1) can find a form's labels and controls, a
/// list's rows, and so on, in any backend's widget tree. An identifier the
/// app set itself always wins: a control the app tagged keeps its tag.
pub mod tags {
    /// A field's visible label.
    pub const FORM_LABEL: &str = "form.label";
    /// A field's control (unless the app gave it an identifier).
    pub const FORM_CONTROL: &str = "form.control";
    /// A field's help text.
    pub const FORM_HELP: &str = "form.help";
    /// A field's error text.
    pub const FORM_ERROR: &str = "form.error";
    /// A section's header.
    pub const FORM_SECTION_HEADER: &str = "form.section.header";
    /// A section's footer.
    pub const FORM_SECTION_FOOTER: &str = "form.section.footer";
    /// The surface behind a section's rows (painted only in the grouped
    /// style).
    pub const FORM_GROUP: &str = "form.group";
    /// The surface of a [`Group`](crate::components::content::Group).
    pub const GROUP: &str = "group";
    /// A group's title.
    pub const GROUP_TITLE: &str = "group.title";
    /// A list's focusable surface.
    pub const LIST: &str = "list";
    /// A list row's surface.
    pub const LIST_ROW: &str = "list.row";
    /// An empty state's title.
    pub const EMPTY_TITLE: &str = "empty.title";
    /// An empty state's message.
    pub const EMPTY_MESSAGE: &str = "empty.message";
    /// A banner's surface.
    pub const BANNER: &str = "banner";
    /// A progress view's label.
    pub const PROGRESS_LABEL: &str = "progress.label";
}

/// What a field tells assistive technology about its control.
pub(crate) struct ControlA11y {
    /// The accessible name: the field's label.
    pub label: String,
    /// The description, or `None` for none: the error, then the help text.
    pub description: Option<Rc<dyn Fn() -> String>>,
}

/// Label the first control in `view` (depth first, in document order) by
/// the field's label, describe it by the field's help and error, and tag
/// it [`tags::FORM_CONTROL`]. Whatever the app set explicitly
/// (`a11y_label`, `a11y_help`, `test_id`) is kept. A `Dyn` or scoped view
/// in the way is labelled when it builds; a keyed list is left alone.
/// Returns whether a control was found (or deferred to a builder).
pub(crate) fn label_control(view: &mut View, a11y: &Rc<ControlA11y>) -> bool {
    match &mut view.node {
        ViewNode::Element(el) => {
            if is_control(el) {
                annotate(el, a11y);
                return true;
            }
            el.children
                .iter_mut()
                .any(|child| label_control(child, a11y))
        }
        ViewNode::Dyn(dv) => {
            let inner = dv.builder.clone();
            let a11y = a11y.clone();
            dv.builder = Rc::new(move || {
                let mut view = inner();
                label_control(&mut view, &a11y);
                view
            });
            true
        }
        ViewNode::Scoped(sv) => {
            let build = std::mem::replace(&mut sv.build, Box::new(unreachable_view));
            let a11y = a11y.clone();
            sv.build = Box::new(move || {
                let mut view = build();
                label_control(&mut view, &a11y);
                view
            });
            true
        }
        ViewNode::Keyed(_) => false,
    }
}

/// A placeholder that is replaced before it can be called.
fn unreachable_view() -> View {
    crate::view::Column::new().into()
}

/// Whether the user operates `el`: a native control, or a surface that
/// acts as one (it takes clicks or keys).
fn is_control(el: &Element) -> bool {
    match el.kind {
        ElementKind::Button
        | ElementKind::TextInput
        | ElementKind::SecureInput
        | ElementKind::TextArea
        | ElementKind::Checkbox
        | ElementKind::Switch
        | ElementKind::Slider
        | ElementKind::Select
        | ElementKind::RadioGroup
        | ElementKind::NumberInput => true,
        ElementKind::Surface => el.handlers.on_click.is_some() || el.handlers.on_key_down.is_some(),
        _ => false,
    }
}

/// Whether `el` already has a prop of `sample`'s kind, static or reactive.
fn has_prop(el: &Element, sample: &Prop) -> bool {
    let kind = discriminant(sample);
    el.props.iter().any(|p| discriminant(p) == kind)
        || el.dyn_props.iter().any(|d| d.kind() == kind)
}

fn annotate(el: &mut Element, a11y: &Rc<ControlA11y>) {
    if !has_prop(el, &Prop::AccessibilityLabel(String::new())) {
        el.push_static_prop(Prop::AccessibilityLabel(a11y.label.clone()));
    }
    if let Some(description) = &a11y.description {
        if !has_prop(el, &Prop::AccessibilityHelp(String::new())) {
            let description = description.clone();
            el.push_dyn_prop(
                Prop::AccessibilityHelp(String::new()),
                Rc::new(move || Prop::AccessibilityHelp(description())),
            );
        }
    }
    tag(el, tags::FORM_CONTROL);
}

/// Give `el` the polish tag `tag` unless it already has an identifier.
pub(crate) fn tag(el: &mut Element, tag: &str) {
    if !has_prop(el, &Prop::AccessibilityIdentifier(String::new())) {
        el.props
            .push(Prop::AccessibilityIdentifier(tag.to_string()));
    }
}

/// [`tag`] for a builder.
pub(crate) fn tagged<B: crate::view::ElementBuilder>(mut builder: B, name: &str) -> B {
    tag(builder.el_mut(), name);
    builder
}
