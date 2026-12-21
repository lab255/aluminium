//! Slots, polish tags, and how a field's label reaches its control.

use crate::protocol::Prop;
use crate::reactive::Signal;
use crate::view::{Element, ElementKind, View, ViewNode};
use std::cell::RefCell;
use std::mem::discriminant;
use std::rc::Rc;

/// Slot content: a function that builds a view. A [`Form`](super::Form)
/// builds each control once; a [`List`](super::List) builds a row's slots
/// again when its item changes, so a slot is a builder rather than a built
/// view.
///
/// Slot builders run untracked: reading a signal in one does not rebuild
/// the component. Create state outside the builder and bind it inside
/// (`move || TextInput::new().bind(name)`); use [`Dyn`](crate::view::Dyn)
/// inside a slot for structure that follows a signal.
pub type Slot = Rc<dyn Fn() -> View>;

/// Make a [`Slot`] from a view builder.
pub fn slot<V: Into<View>>(build: impl Fn() -> V + 'static) -> Slot {
    Rc::new(move || build().into())
}

/// Build a slot's view, untracked (see [`Slot`]).
pub(crate) fn build(slot: &Slot) -> View {
    crate::reactive::untrack(|| slot())
}

/// A prop that is plain data: a value, or a [`Signal`] holding one.
///
/// Component props hold no closures (rule 10), so a bindings client can
/// express every prop as data and every update as a value: a `Value` is
/// sent once, a `Signal` is state the client writes. Closures that derive
/// a prop from app state are Rust adapters on the component's builder
/// (`Field::error_with`, `ProgressView::tracking`), kept beside the props.
pub enum Bound<T: 'static> {
    Value(T),
    Signal(Signal<T>),
}

impl<T: Clone + 'static> Clone for Bound<T> {
    fn clone(&self) -> Self {
        match self {
            Bound::Value(v) => Bound::Value(v.clone()),
            Bound::Signal(s) => Bound::Signal(*s),
        }
    }
}

/// Values compare by value; signals by identity.
impl<T: PartialEq + 'static> PartialEq for Bound<T> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Bound::Value(a), Bound::Value(b)) => a == b,
            (Bound::Signal(a), Bound::Signal(b)) => a == b,
            _ => false,
        }
    }
}

impl<T: Clone + 'static> Bound<T> {
    /// The current value. Tracked when it is a signal.
    pub fn get(&self) -> T {
        match self {
            Bound::Value(v) => v.clone(),
            Bound::Signal(s) => s.get(),
        }
    }

    /// A reader for the value (see [`Bound::get`]).
    pub(crate) fn reader(&self) -> Rc<dyn Fn() -> T> {
        let bound = self.clone();
        Rc::new(move || bound.get())
    }
}

impl<T: Default + 'static> Default for Bound<T> {
    fn default() -> Self {
        Bound::Value(T::default())
    }
}

impl<T: std::fmt::Debug + 'static> std::fmt::Debug for Bound<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Bound::Value(v) => f.debug_tuple("Value").field(v).finish(),
            Bound::Signal(_) => f.write_str("Signal(..)"),
        }
    }
}

impl<T: 'static> From<Signal<T>> for Bound<T> {
    fn from(signal: Signal<T>) -> Self {
        Bound::Signal(signal)
    }
}

impl From<&str> for Bound<String> {
    fn from(s: &str) -> Self {
        Bound::Value(s.to_string())
    }
}

impl From<String> for Bound<String> {
    fn from(s: String) -> Self {
        Bound::Value(s)
    }
}

impl From<&str> for Bound<Option<String>> {
    fn from(s: &str) -> Self {
        Bound::Value(Some(s.to_string()))
    }
}

impl From<String> for Bound<Option<String>> {
    fn from(s: String) -> Self {
        Bound::Value(Some(s))
    }
}

impl From<Option<String>> for Bound<Option<String>> {
    fn from(s: Option<String>) -> Self {
        Bound::Value(s)
    }
}

impl From<bool> for Bound<bool> {
    fn from(v: bool) -> Self {
        Bound::Value(v)
    }
}

impl From<f64> for Bound<f64> {
    fn from(v: f64) -> Self {
        Bound::Value(v)
    }
}

/// Text that follows a [`Bound`] or an adapter closure: `Text::new` for a
/// fixed value, `Text::dynamic` otherwise.
pub(crate) fn bound_text(
    value: Option<&Bound<String>>,
    adapter: Option<&Rc<dyn Fn() -> String>>,
) -> crate::view::Text {
    match (adapter, value) {
        (Some(f), _) => {
            let f = f.clone();
            crate::view::Text::dynamic(move || f())
        }
        (None, Some(Bound::Value(s))) => crate::view::Text::new(s.clone()),
        (None, Some(Bound::Signal(s))) => {
            let s = *s;
            crate::view::Text::dynamic(move || s.get())
        }
        (None, None) => crate::view::Text::new(String::new()),
    }
}

/// The polish tags components put on the native widgets they create
/// ([`polish_tag`](crate::view::Text::polish_tag)), so the `polish`
/// assertions (`DESIGN_SYSTEM.md` §9.1) can find a form's labels and
/// controls, a list's rows, and so on. They are core-only metadata: never
/// sent to a backend nor read aloud, and they leave the test identifier
/// (`test_id`) to the app. A tag the app set itself wins.
pub mod tags {
    /// A field's visible label.
    pub const FORM_LABEL: &str = "form.label";
    /// A field's control (unless the app gave it an identifier).
    pub const FORM_CONTROL: &str = "form.control";
    /// A row's icon.
    pub const FORM_ICON: &str = "form.icon";
    /// A row's subtitle.
    pub const FORM_SUBTITLE: &str = "form.subtitle";
    /// A field's help text.
    pub const FORM_HELP: &str = "form.help";
    /// A field's error text.
    pub const FORM_ERROR: &str = "form.error";
    /// A field's error glyph and text, where the idiom marks the message
    /// with a glyph (Windows).
    pub const FORM_ERROR_ROW: &str = "form.error.row";
    /// The error glyph before a field's error text (Windows).
    pub const FORM_ERROR_GLYPH: &str = "form.error.glyph";
    /// A section's header.
    pub const FORM_SECTION_HEADER: &str = "form.section.header";
    /// A section's footer.
    pub const FORM_SECTION_FOOTER: &str = "form.section.footer";
    /// The surface behind a section's rows (painted only in the grouped
    /// style).
    pub const FORM_GROUP: &str = "form.group";
    /// A grouped row's own card (painted while rows are cards).
    pub const FORM_CARD: &str = "form.card";
    /// A navigable form row (the whole row is its button).
    pub const FORM_NAVIGABLE_ROW: &str = "form.navigable.row";
    /// A navigable form row's disclosure chevron.
    pub const FORM_DISCLOSURE: &str = "form.disclosure";
    /// The surface of a [`Group`](crate::components::content::Group).
    pub const GROUP: &str = "group";
    /// A group's title.
    pub const GROUP_TITLE: &str = "group.title";
    /// A list's focusable surface.
    pub const LIST: &str = "list";
    /// A list row's surface.
    pub const LIST_ROW: &str = "list.row";
    /// A list row's selection indicator (Fluent's pill).
    pub const ROW_INDICATOR: &str = "list.row.indicator";
    /// An empty state's title.
    pub const EMPTY_TITLE: &str = "empty.title";
    /// An empty state's message.
    pub const EMPTY_MESSAGE: &str = "empty.message";
    /// A banner's surface.
    pub const BANNER: &str = "banner";
    /// An empty state's action button.
    pub const EMPTY_ACTION: &str = "empty.action";
    /// A banner's action button.
    pub const BANNER_ACTION: &str = "banner.action";
    /// A banner's severity glyph (the InfoBar anatomy).
    pub const BANNER_ICON: &str = "banner.icon";
    /// A banner's dismiss button.
    pub const BANNER_DISMISS: &str = "banner.dismiss";
    /// A progress view's label.
    pub const PROGRESS_LABEL: &str = "progress.label";
    /// A progress view's bar.
    pub const PROGRESS_BAR: &str = "progress.bar";
}

/// What a field tells assistive technology about its control.
pub(crate) struct ControlA11y {
    /// The accessible name: the field's label.
    pub label: String,
    /// The description, or `None` for none: the error, then the help text.
    pub description: Option<Rc<dyn Fn() -> String>>,
    /// The field is required: the control says so to assistive technology.
    pub required: bool,
}

/// Who holds a field's label: the first control in document order that is
/// known when the field is built, or else the first deferred builder (a
/// `Dyn` or scoped view) whose content turns out to hold one.
#[derive(Default)]
struct Claim {
    /// A control outside any deferred builder has the label.
    fixed: bool,
    /// The deferred builder, by document-order index, that has it.
    deferred: Option<usize>,
    /// The next deferred builder's index.
    next: usize,
}

/// Label the first control in `view` (depth first, in document order) by
/// the field's label, describe it by the field's help and error, and tag
/// it [`tags::FORM_CONTROL`]. Whatever the app set explicitly
/// (`a11y_label`, `a11y_help`, `test_id`) is kept.
///
/// A `Dyn` or scoped view's content is not known until it builds, so it
/// does not count as the control in advance: a control after it that is
/// known now takes the label (`[Dyn(status), TextInput]` labels the
/// input). A deferred builder labels its first control when it builds,
/// unless a known control or an earlier builder already holds the label.
/// A keyed list is left alone.
pub(crate) fn label_control(view: &mut View, a11y: &Rc<ControlA11y>) {
    let claim = Rc::new(RefCell::new(Claim::default()));
    walk(view, a11y, &claim, None);
}

/// Label the first control in `view` for the holder `holder` (`None`: the
/// field's build; `Some(i)`: deferred builder `i`). Returns whether it
/// found one.
fn walk(
    view: &mut View,
    a11y: &Rc<ControlA11y>,
    claim: &Rc<RefCell<Claim>>,
    holder: Option<usize>,
) -> bool {
    match &mut view.node {
        ViewNode::Element(el) => {
            if is_control(el) {
                annotate(el, a11y);
                let mut c = claim.borrow_mut();
                match holder {
                    None => c.fixed = true,
                    Some(i) => c.deferred = Some(i),
                }
                return true;
            }
            el.children
                .iter_mut()
                .any(|child| walk(child, a11y, claim, holder))
        }
        ViewNode::Dyn(dv) => {
            let index = next_index(claim);
            let inner = dv.builder.clone();
            let (a11y, claim) = (a11y.clone(), claim.clone());
            dv.builder = Rc::new(move || {
                let mut view = inner();
                build_deferred(&mut view, &a11y, &claim, index);
                view
            });
            false
        }
        ViewNode::Scoped(sv) => {
            let index = next_index(claim);
            let build = std::mem::replace(&mut sv.build, Box::new(unreachable_view));
            let (a11y, claim) = (a11y.clone(), claim.clone());
            sv.build = Box::new(move || {
                let mut view = build();
                build_deferred(&mut view, &a11y, &claim, index);
                view
            });
            false
        }
        // A client node a composite adopts: the core labels its first
        // control when placing it, unless the client labelled it.
        ViewNode::Adopt(adopt) => {
            use crate::view::AdoptDefault;
            adopt
                .defaults
                .push(AdoptDefault::Control(Prop::AccessibilityLabel(
                    a11y.label.clone(),
                )));
            if let Some(description) = &a11y.description {
                adopt
                    .defaults
                    .push(AdoptDefault::Description(description.clone()));
            }
            if a11y.required {
                adopt
                    .defaults
                    .push(AdoptDefault::Control(Prop::AccessibilityRequired(true)));
            }
            let mut c = claim.borrow_mut();
            match holder {
                None => c.fixed = true,
                Some(i) => c.deferred = Some(i),
            }
            true
        }
        ViewNode::Keyed(_) => false,
    }
}

fn next_index(claim: &Rc<RefCell<Claim>>) -> usize {
    let mut c = claim.borrow_mut();
    c.next += 1;
    c.next - 1
}

/// Deferred builder `index` has built `view`: label its first control if
/// no known control and no earlier builder holds the label.
fn build_deferred(
    view: &mut View,
    a11y: &Rc<ControlA11y>,
    claim: &Rc<RefCell<Claim>>,
    index: usize,
) {
    let eligible = {
        let c = claim.borrow();
        !c.fixed && c.deferred.is_none_or(|held| held >= index)
    };
    if !eligible {
        return;
    }
    if walk(view, a11y, claim, Some(index)) {
        // The builder runs in the reactive scope of the subtree it builds:
        // when that subtree is disposed (a `Dyn` rebuilding, a `show`
        // hiding it), the label is free for whatever replaces it.
        let claim = claim.clone();
        crate::reactive::on_cleanup(move || release(&claim, index));
    } else {
        // It held the label and no longer has a control.
        release(claim, index);
    }
}

/// Free the label if deferred builder `index` holds it.
fn release(claim: &Rc<RefCell<Claim>>, index: usize) {
    let mut c = claim.borrow_mut();
    if c.deferred == Some(index) {
        c.deferred = None;
    }
}

/// A placeholder that is replaced before it can be called.
fn unreachable_view() -> View {
    crate::view::Column::new().into()
}

/// Whether the user operates `el` (see [`crate::view::is_operated`]).
fn is_control(el: &Element) -> bool {
    crate::view::is_operated(
        el.kind,
        el.handlers.on_click.is_some() || el.handlers.on_key_down.is_some(),
    )
}

/// Whether the scoped view being built is a form: [`gate_enabled`] sets it
/// to false around each build, and a form's build sets it to true.
#[derive(Clone, Copy)]
struct InForm(bool);

/// Called by a form's build, in its scope (see [`InForm`]).
pub(super) fn enter_form() {
    crate::reactive::provide_context(InForm(true));
}

/// Disable every control in `view` while `gate` is false, on top of its
/// own `enabled` (a section's [`enabled`](super::Section::enabled)). Views
/// built later (dynamic and scoped, and a keyed list's rows) are gated
/// when they are built. With `dim`, text outside a control (a row's value)
/// is drawn in the disabled label's colour too, a client's own text in a
/// composite included: a control draws its own disabled title. The dimming
/// stops at a nested form, whose text belongs to its own sections (an
/// error keeps its colour); its controls are still gated.
// TODO(WS-3 backlog): a control in an adopted client node is not gated.
pub(crate) fn gate_enabled(view: &mut View, gate: &Rc<dyn Fn() -> bool>, dim: bool) {
    match &mut view.node {
        ViewNode::Element(el) => {
            let control = is_control(el);
            if control {
                gate_element(el, gate.clone());
            } else if dim && el.kind == ElementKind::Label {
                dim_element(el, gate.clone());
            }
            for child in &mut el.children {
                gate_enabled(child, gate, dim && !control);
            }
        }
        ViewNode::Dyn(dv) => {
            let (inner, gate) = (dv.builder.clone(), gate.clone());
            dv.builder = Rc::new(move || {
                let mut view = inner();
                gate_enabled(&mut view, &gate, dim);
                view
            });
        }
        ViewNode::Scoped(sv) => {
            let build = std::mem::replace(&mut sv.build, Box::new(unreachable_view));
            let gate = gate.clone();
            sv.build = Box::new(move || {
                // A themed control built in this scope paints its state
                // from the gate too, under any outer gate.
                let outer = crate::reactive::use_context::<crate::controls::EnabledGate>();
                let inner = gate.clone();
                let both: Rc<dyn Fn() -> bool> = match outer {
                    Some(crate::controls::EnabledGate(outer)) => {
                        Rc::new(move || outer() && inner())
                    }
                    None => inner,
                };
                crate::reactive::provide_context(crate::controls::EnabledGate(both));
                crate::reactive::provide_context(InForm(false));
                let mut view = build();
                let form = crate::reactive::use_context::<InForm>().is_some_and(|f| f.0);
                gate_enabled(&mut view, &gate, dim && !form);
                view
            });
        }
        ViewNode::Adopt(adopt) if dim => {
            let (gate, theme) = (gate.clone(), crate::theme::LazyTheme::default());
            adopt
                .defaults
                .push(crate::view::AdoptDefault::Dim(Rc::new(move || {
                    // On every run: the theme is looked up on the first.
                    let theme = theme.get();
                    (!gate()).then(|| theme.resolve(DISABLED_TEXT))
                })));
        }
        ViewNode::Keyed(kv) => {
            let gated = GatedRows {
                inner: kv.driver.clone(),
                gate: gate.clone(),
                dim,
            };
            kv.driver = Rc::new(std::cell::RefCell::new(gated));
        }
        _ => {}
    }
}

/// Mark the themed text fields in `view` as in error while `invalid` is
/// true (a [`Field`](super::Field)'s error, R5-W8): each field's chrome,
/// built when it mounts, finds [`FieldInvalid`](crate::controls::FieldInvalid)
/// in its scope and paints the theme's `field_error` over its state.
pub(crate) fn mark_invalid(view: &mut View, invalid: &Rc<dyn Fn() -> bool>) {
    match &mut view.node {
        ViewNode::Element(el) => {
            for child in &mut el.children {
                mark_invalid(child, invalid);
            }
        }
        ViewNode::Dyn(dv) => {
            let (inner, invalid) = (dv.builder.clone(), invalid.clone());
            dv.builder = Rc::new(move || {
                let mut view = inner();
                mark_invalid(&mut view, &invalid);
                view
            });
        }
        ViewNode::Scoped(sv) => {
            let build = std::mem::replace(&mut sv.build, Box::new(unreachable_view));
            let invalid = invalid.clone();
            // A scoped view builds in a scope of its own, so the context
            // reaches only what it builds.
            sv.build = Box::new(move || {
                crate::reactive::provide_context(crate::controls::FieldInvalid(invalid.clone()));
                let mut view = build();
                mark_invalid(&mut view, &invalid);
                view
            });
        }
        // A keyed list's rows, as they are built (review r1 minor: a
        // field's keyed children kept their plain border).
        ViewNode::Keyed(kv) => {
            let marked = InvalidRows {
                inner: kv.driver.clone(),
                invalid: invalid.clone(),
            };
            kv.driver = Rc::new(std::cell::RefCell::new(marked));
        }
        _ => {}
    }
}

/// A keyed list whose rows are marked invalid as they are built (see
/// [`mark_invalid`]).
struct InvalidRows {
    inner: Rc<std::cell::RefCell<dyn crate::view::KeyedDriver>>,
    invalid: Rc<dyn Fn() -> bool>,
}

impl crate::view::KeyedDriver for InvalidRows {
    fn plan(&mut self) -> Vec<(Option<usize>, View)> {
        let mut rows = self.inner.borrow_mut().plan();
        for (_, view) in &mut rows {
            mark_invalid(view, &self.invalid);
        }
        rows
    }

    fn rows_are_boundaries(&self) -> bool {
        self.inner.borrow().rows_are_boundaries()
    }
}

/// A keyed list whose rows are gated as they are built (see
/// [`gate_enabled`]).
struct GatedRows {
    inner: Rc<std::cell::RefCell<dyn crate::view::KeyedDriver>>,
    gate: Rc<dyn Fn() -> bool>,
    dim: bool,
}

impl crate::view::KeyedDriver for GatedRows {
    fn plan(&mut self) -> Vec<(Option<usize>, View)> {
        let mut rows = self.inner.borrow_mut().plan();
        for (_, view) in &mut rows {
            gate_enabled(view, &self.gate, self.dim);
        }
        rows
    }

    fn rows_are_boundaries(&self) -> bool {
        self.inner.borrow().rows_are_boundaries()
    }
}

/// `el` enabled while its own `enabled` and `gate` both hold.
pub(crate) fn gate_element(el: &mut Element, gate: Rc<dyn Fn() -> bool>) {
    let kind = discriminant(&Prop::Enabled(true));
    let own: Rc<dyn Fn() -> bool> =
        if let Some(Prop::Enabled(on)) = el.props.iter().find(|p| discriminant(*p) == kind) {
            let on = *on;
            Rc::new(move || on)
        } else if let Some(prop) = el.dyn_props.iter().find(|d| d.kind() == kind).cloned() {
            Rc::new(move || matches!(prop.eval(), Prop::Enabled(true)))
        } else {
            Rc::new(|| true)
        };
    el.push_dyn_prop(
        Prop::Enabled(true),
        Rc::new(move || Prop::Enabled(own() && gate())),
    );
}

/// The text `el` in its own colour while `gate` holds, else in the one a
/// disabled row's label takes.
fn dim_element(el: &mut Element, gate: Rc<dyn Fn() -> bool>) {
    let kind = discriminant(&Prop::TextColor(None));
    let own: Rc<dyn Fn() -> Prop> =
        if let Some(prop) = el.props.iter().find(|p| discriminant(*p) == kind).cloned() {
            Rc::new(move || prop.clone())
        } else if let Some(prop) = el.dyn_props.iter().find(|d| d.kind() == kind).cloned() {
            Rc::new(move || prop.eval())
        } else {
            Rc::new(|| Prop::TextColor(None))
        };
    let theme = crate::theme::LazyTheme::default();
    el.push_dyn_prop(
        Prop::TextColor(None),
        Rc::new(move || {
            // Both on every run: each looks its theme up on the first one,
            // which must be the mount's.
            let (theme, own) = (theme.get(), own());
            if gate() {
                own
            } else {
                Prop::TextColor(Some(theme.resolve(DISABLED_TEXT)))
            }
        }),
    );
}

/// The colour of every text of a row whose section is disabled (but an
/// error's): one for all, so none reads stronger than the row's label.
pub(super) const DISABLED_TEXT: crate::theme::ColorToken = crate::theme::ColorToken::TertiaryLabel;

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
        if el.interaction.help_is_value {
            add_to_help(el, description.clone());
        } else if !has_prop(el, &Prop::AccessibilityHelp(String::new())) {
            let description = description.clone();
            el.push_dyn_prop(
                Prop::AccessibilityHelp(String::new()),
                Rc::new(move || Prop::AccessibilityHelp(description())),
            );
        }
    }
    if a11y.required && !has_prop(el, &Prop::AccessibilityRequired(false)) {
        el.push_static_prop(Prop::AccessibilityRequired(true));
    }
    tag(el, tags::FORM_CONTROL);
}

/// `el`'s reactive help, which is its value, with `description` after it.
fn add_to_help(el: &mut Element, description: Rc<dyn Fn() -> String>) {
    let kind = discriminant(&Prop::AccessibilityHelp(String::new()));
    let Some(value) = el.dyn_props.iter().find(|d| d.kind() == kind).cloned() else {
        return;
    };
    el.push_dyn_prop(
        Prop::AccessibilityHelp(String::new()),
        Rc::new(move || {
            let Prop::AccessibilityHelp(value) = value.eval() else {
                unreachable!("a reactive prop gives the prop it was declared with");
            };
            let said = [value, description()];
            let said: Vec<String> = said.into_iter().filter(|s| !s.is_empty()).collect();
            Prop::AccessibilityHelp(said.join(". "))
        }),
    );
}

/// Give `el` the polish tag `tag` unless it already has one.
pub(crate) fn tag(el: &mut Element, tag: &'static str) {
    el.handlers.polish_tag.get_or_insert(tag);
}

/// [`tag`] for a builder.
pub(crate) fn tagged<B: crate::view::ElementBuilder>(mut builder: B, name: &'static str) -> B {
    tag(builder.el_mut(), name);
    builder
}
