//! Tier dispatch: a control builder's element becomes its native widget or
//! its themed composite, decided at mount.

use super::{resolve_tier_for, ControlKind, ControlNeeds, Tier};
use crate::protocol::{Capabilities, Figures, FontFamily, FontWeight, Prop};
use crate::style::Style;
use crate::theme::{use_control_style, ControlStyle};
use crate::view::{
    DynProp, DynView, Element, Handlers, Interaction, Reactive, ScopedControl, ScopedView, Text,
    View, ViewNode,
};
use std::cell::Cell;
use std::mem::{discriminant, Discriminant};
use std::rc::Rc;

/// The view for a control builder's element: the native widget when the
/// control asked for it, else a view that resolves the tier at mount,
/// inside the theme scopes around it and with the backend known.
///
/// A control whose tier the theme decides (no `.control_style(..)` of its
/// own) follows the theme afterwards too: when a theme change changes how
/// it resolves, it is remounted at the new tier ([`swapping`]).
pub(crate) fn dispatch(
    el: Box<Element>,
    explicit: Option<ControlStyle>,
    kind: ControlKind,
) -> View {
    if explicit == Some(ControlStyle::Native) && kind.has_native() {
        return element_view(el);
    }
    let control = Some((
        ScopedControl::Kind(el.kind),
        crate::view::GivenWidth::App(el.style.width),
    ));
    View {
        place: None,
        node: ViewNode::Scoped(ScopedView {
            told: None,
            shape: crate::view::ViewShape::Unknown,
            control,
            build: Box::new(move || {
                // A tier the control fixes itself, or a kind with no
                // native widget, never changes.
                if explicit.is_some() || !kind.swaps_tier() || !el.children.is_empty() {
                    // Untracked: a rebuild that reads the theme would
                    // otherwise make the enclosing `Dyn` rebuild on every
                    // theme change.
                    let theme = crate::reactive::untrack(use_control_style);
                    let keys = needs_of(kind, &el);
                    return match resolve(kind, keys, explicit, theme, &current_capabilities()) {
                        Tier::Native => element_view(el),
                        Tier::Themed => themed(kind, *el),
                    };
                }
                swapping(kind, *el)
            }),
            scope: None,
            inline: None,
        }),
    }
}

/// A control whose tier follows the theme: a layout-transparent rebuild
/// boundary (it lays out exactly as the control alone) that remounts the
/// control when the tier the theme resolves to changes, and only then.
///
/// The remounted control keeps what the user did to the old one: an
/// unbound control's value (a bound one reads its signal anyway) and
/// keyboard focus.
fn swapping(kind: ControlKind, mut el: Element) -> View {
    let caps = current_capabilities();
    let theme = crate::theme::use_theme();
    let keys = needs_of(kind, &el);
    let tier = crate::reactive::memo(move || {
        let style = theme.with(|t| t.control_style);
        resolve(kind, keys, None, style, &caps)
    });
    let carried = Carried::install(&mut el);
    let focus = el
        .interaction
        .focus_handle
        .get_or_insert_with(crate::view::FocusHandle::new)
        .clone();
    // A text editor with focus holds an editing session the other tier's
    // widget would not have (its selection, an input method's
    // composition, its undo): it keeps its tier until it loses focus, and
    // changes then. Focus is read from the editor itself (its focus
    // handle, which a reconciler that reuses the editor binds again), so
    // an editor that kept focus through a rebuild around it still counts;
    // every focus report (both tiers forward `on_focus`) re-checks.
    let focus_reports = crate::reactive::signal(0u64);
    if kind.edits_text() {
        let next = el.handlers.on_focus.take();
        el.handlers.on_focus = Some(Rc::new(move |f| {
            focus_reports.update(|n| *n += 1);
            if let Some(next) = &next {
                next(f);
            }
        }));
    }
    let mounted: Rc<Cell<Option<Tier>>> = Rc::default();
    let m = mounted.clone();
    let editor = kind.edits_text().then(|| focus.clone());
    let tier = crate::reactive::memo(move || {
        let wanted = tier.get();
        let _ = focus_reports.get();
        match (m.get(), &editor) {
            (Some(current), Some(editor)) if editor.is_focused() => current,
            _ => wanted,
        }
    });
    let first = std::cell::Cell::new(true);
    View {
        place: None,
        node: ViewNode::Dyn(DynView {
            builder: Rc::new(move || {
                let tier = tier.get();
                mounted.set(Some(tier));
                #[cfg(test)]
                BUILDS.with(|n| n.set(n.get() + 1));
                crate::reactive::untrack(|| {
                    let mut el = clone_control(&el);
                    if !first.replace(false) {
                        carried.apply(&mut el);
                        // Focus moves to the new widget if the old one had
                        // it, and only then (an app's `.autofocus()` was
                        // for the first mount).
                        el.interaction.autofocus = focus.is_focused();
                    }
                    match tier {
                        Tier::Native => element_view(el),
                        Tier::Themed => themed(kind, el),
                    }
                })
            }),
            style: Box::new(Style::default()),
            transparent: true,
            inline: None,
            roots: Default::default(),
        }),
    }
}

/// A picker `build` makes at the tier `tier_of` gives for the theme's
/// control style, decided as it mounts. Where the app fixed the tier that
/// is for good; else the picker follows the theme as other controls do
/// ([`swapping`]): it is built again, with the focus it had, when a theme
/// change moves it to the other tier, and only then.
pub(super) fn by_tier(
    el: Box<Element>,
    explicit: Option<ControlStyle>,
    build: impl Fn(Tier, Box<Element>) -> View + 'static,
    tier_of: impl Fn(ControlStyle) -> Tier + 'static,
) -> View {
    if explicit.is_some() {
        return build(tier_of(crate::reactive::untrack(use_control_style)), el);
    }
    let theme = crate::theme::use_theme();
    let tier = crate::reactive::memo(move || tier_of(theme.with(|t| t.control_style)));
    let mut el = el;
    let focus = el
        .interaction
        .focus_handle
        .get_or_insert_with(crate::view::FocusHandle::new)
        .clone();
    let first = Cell::new(true);
    View {
        place: None,
        node: ViewNode::Dyn(DynView {
            builder: Rc::new(move || {
                let tier = tier.get();
                crate::reactive::untrack(|| {
                    let mut el = clone_control(&el);
                    if !first.replace(false) {
                        el.interaction.autofocus = false;
                        // The handle is the old widget's until the new one is
                        // mounted.
                        if focus.is_focused() {
                            let focus = focus.clone();
                            crate::runtime::after_batch(move || focus.focus_if_mounted());
                        }
                    }
                    build(tier, Box::new(el))
                })
            }),
            style: Box::new(Style::default()),
            transparent: true,
            inline: None,
            roots: Default::default(),
        }),
    }
}

#[cfg(test)]
thread_local! {
    /// How many times a tier-swapping control's builder has run on this
    /// thread (each run builds the control's widget again).
    static BUILDS: Cell<u64> = const { Cell::new(0) };
}

/// How many times a tier-swapping control has been built on this thread.
#[cfg(test)]
pub(super) fn swapping_builds() -> u64 {
    BUILDS.with(Cell::get)
}

/// What of the window's keyboard model a control takes part in that a
/// themed surface needs a backend capability for (see [`ControlNeeds`]).
fn needs_of(kind: ControlKind, el: &Element) -> ControlNeeds {
    if kind != ControlKind::Button {
        return ControlNeeds::default();
    }
    let has = |sample: &Prop| {
        let k = discriminant(sample);
        el.props.iter().any(|p| discriminant(p) == k) || el.dyn_props.iter().any(|d| d.kind() == k)
    };
    ControlNeeds {
        default_or_cancel_role: el.props.iter().any(|p| {
            matches!(
                p,
                Prop::ButtonRole(crate::protocol::ButtonRole::Default)
                    | Prop::ButtonRole(crate::protocol::ButtonRole::Cancel)
            )
        }),
        shortcut: has(&Prop::KeyEquivalent(crate::protocol::Shortcut::primary(
            'a',
        ))),
    }
}

/// [`resolve_tier_for`], saying once (in debug builds) when keyboard
/// needs keep a control native that the app or theme asked to theme.
fn resolve(
    kind: ControlKind,
    needs: ControlNeeds,
    explicit: Option<ControlStyle>,
    theme: ControlStyle,
    caps: &Capabilities,
) -> Tier {
    let tier = resolve_tier_for(kind, needs, explicit, theme, caps);
    let asked = explicit.unwrap_or(theme) == ControlStyle::Themed;
    if asked && tier == Tier::Native && kind.has_native() {
        let missing = if needs.default_or_cancel_role && !caps.surface_button_roles {
            "surface_button_roles"
        } else {
            "surface_key_equivalents"
        };
        warn_once(missing);
    }
    tier
}

/// The capabilities already warned about on this thread.
fn warn_once(capability: &'static str) {
    thread_local! {
        static WARNED: std::cell::RefCell<std::collections::HashSet<&'static str>> =
            std::cell::RefCell::default();
    }
    if WARNED.with(|w| w.borrow_mut().insert(capability)) && cfg!(debug_assertions) {
        eprintln!(
            "aluminium: this backend does not declare `Capabilities::{capability}`, so a \
             themed button with a default or cancel role or a shortcut stays native (its keys \
             keep working)"
        );
    }
}

/// The value the user last gave a control, so a remount at the other tier
/// starts from it: the write-back slot (which both tiers call before the
/// app's handler) records it, with the value the control's own reactive
/// source had at that moment.
#[derive(Clone, Default)]
struct Carried {
    slots: Rc<std::cell::RefCell<Vec<Slot>>>,
}

/// One carried value: the prop the user's edit set, and what the
/// control's reactive source for that prop gave at the time (`None` for a
/// static prop or none).
#[derive(Clone)]
struct Slot {
    live: Prop,
    source_then: Option<Prop>,
}

impl Carried {
    fn install(el: &mut Element) -> Self {
        let carried = Carried::default();
        let source = |el: &Element, sample: &Prop| {
            let kind = discriminant(sample);
            el.dyn_props.iter().find(|d| d.kind() == kind).cloned()
        };
        // Record `prop`, reading the source untracked before the app's
        // write-back runs (a binding's write-back updates the source).
        let recorder = |source: Option<DynProp>| {
            let slots = carried.slots.clone();
            move |prop: Prop| {
                let source_then = source
                    .as_ref()
                    .map(|d| crate::reactive::untrack(|| d.eval()));
                let mut slots = slots.borrow_mut();
                slots.retain(|s| discriminant(&s.live) != discriminant(&prop));
                slots.push(Slot {
                    live: prop,
                    source_then,
                });
            }
        };
        // A carried value lasts while its source still gives what it gave
        // at the edit, across any number of remounts: once the source
        // moves (a binding's own write-back, or the app resetting or
        // replacing the value), the edit is the app's to show, and is
        // dropped for good. Watched here, for the control's lifetime, and
        // not by each mount (which would not see a move made before it).
        for sample in [
            Prop::Checked(false),
            Prop::Value(0.0),
            Prop::Selected(0),
            Prop::Text(String::new()),
        ] {
            if let Some(source) = source(el, &sample) {
                let carried = carried.clone();
                let kind = discriminant(&sample);
                crate::reactive::effect(move || {
                    let now = source.eval();
                    crate::reactive::untrack(|| carried.current(kind, &now));
                });
            }
        }
        let record = recorder(source(el, &Prop::Checked(false)));
        let next = el.handlers.toggle_writeback.take();
        el.handlers.toggle_writeback = Some(Rc::new(move |v| {
            record(Prop::Checked(v));
            if let Some(f) = &next {
                f(v);
            }
        }));
        let record = recorder(source(el, &Prop::Value(0.0)));
        let next = el.handlers.change_writeback.take();
        el.handlers.change_writeback = Some(Rc::new(move |v| {
            record(Prop::Value(v));
            if let Some(f) = &next {
                f(v);
            }
        }));
        let record = recorder(source(el, &Prop::Selected(0)));
        let next = el.handlers.select_writeback.take();
        el.handlers.select_writeback = Some(Rc::new(move |v| {
            record(Prop::Selected(v));
            if let Some(f) = &next {
                f(v);
            }
        }));
        let record = recorder(source(el, &Prop::Text(String::new())));
        let next = el.handlers.input_writeback.take();
        el.handlers.input_writeback = Some(Rc::new(move |v: String| {
            record(Prop::Text(v.clone()));
            if let Some(f) = &next {
                f(v);
            }
        }));
        carried
    }

    /// The carried value of prop `kind` given that its source now gives
    /// `now`: the user's edit while the source still gives what it gave at
    /// the edit, and `None` (dropping the edit for good) once it does not.
    fn current(&self, kind: Discriminant<Prop>, now: &Prop) -> Option<Prop> {
        let mut slots = self.slots.borrow_mut();
        let i = slots.iter().position(|s| discriminant(&s.live) == kind)?;
        if slots[i].source_then.as_ref() == Some(now) {
            Some(slots[i].live.clone())
        } else {
            slots.remove(i);
            None
        }
    }

    /// Give `el` the carried values. A static prop is replaced. A reactive
    /// one shows the carried value while its source still gives what it
    /// gave at the user's edit, and the source once that changes (see
    /// [`Carried::current`]): a one-way source the user typed over keeps
    /// the edit until the app moves it, and a binding (whose write-back
    /// moved its source to the edit) reads its source. A value is carried
    /// only for an event the control reported, so only for a prop of its
    /// kind.
    fn apply(&self, el: &mut Element) {
        for slot in self.slots.borrow().iter().cloned() {
            let kind = discriminant(&slot.live);
            let Some(i) = el.dyn_props.iter().position(|d| d.kind() == kind) else {
                el.push_static_prop(slot.live);
                continue;
            };
            let source = el.dyn_props.remove(i);
            let carried = self.clone();
            el.push_dyn_prop(
                slot.live.clone(),
                Rc::new(move || {
                    let now = source.eval();
                    crate::reactive::untrack(|| carried.current(kind, &now)).unwrap_or(now)
                }),
            );
        }
    }
}

/// A copy of a control's element (a control has no children), to build
/// again at the other tier.
fn clone_control(el: &Element) -> Element {
    let mut copy = Element::new(el.kind);
    copy.style = el.style.clone();
    copy.props = el.props.clone();
    copy.dyn_props = el.dyn_props.clone();
    copy.reserve_bold = el.reserve_bold;
    copy.min_lines = el.min_lines;
    let h = &el.handlers;
    copy.handlers = Handlers {
        on_click: h.on_click.clone(),
        on_input: h.on_input.clone(),
        on_submit: h.on_submit.clone(),
        on_toggle: h.on_toggle.clone(),
        on_change: h.on_change.clone(),
        on_select: h.on_select.clone(),
        on_hover: h.on_hover.clone(),
        on_focus: h.on_focus.clone(),
        on_key_down: h.on_key_down.clone(),
        on_pointer: h.on_pointer.clone(),
        context_menu: h.context_menu.clone(),
        input_writeback: h.input_writeback.clone(),
        toggle_writeback: h.toggle_writeback.clone(),
        change_writeback: h.change_writeback.clone(),
        select_writeback: h.select_writeback.clone(),
        split_writeback: h.split_writeback.clone(),
        on_split: h.on_split.clone(),
        web: h.web.clone(),
        on_navigated: h.on_navigated.clone(),
        on_title_changed: h.on_title_changed.clone(),
        on_adjust: h.on_adjust.clone(),
        on_accessibility_action: h.on_accessibility_action.clone(),
        on_message: h.on_message.clone(),
        on_load_failed: h.on_load_failed.clone(),
        part: h.part.clone(),
        polish_tag: h.polish_tag,
    };
    let i = &el.interaction;
    copy.interaction = Interaction {
        hidden: i.hidden.as_ref().map(|h| match h {
            Reactive::Static(v) => Reactive::Static(*v),
            Reactive::Dynamic(f) => Reactive::Dynamic(f.clone()),
        }),
        autofocus: i.autofocus,
        focus_handle: i.focus_handle.clone(),
        restyle: i.restyle.clone(),
        shown_width: i.shown_width,
        client: i.client,
    };
    copy
}

/// The themed composite for `el`, built in the scope being mounted.
fn themed(kind: ControlKind, el: Element) -> View {
    match kind {
        ControlKind::Button => super::button::from_element(el),
        ControlKind::Checkbox => super::indicator::checkbox_from_element(el),
        ControlKind::Switch => super::indicator::switch_from_element(el),
        ControlKind::RadioGroup => super::indicator::radio_from_element(el),
        ControlKind::Slider => super::slider::from_element(el),
        ControlKind::ProgressBar => super::progress::from_element(el),
        ControlKind::Select => super::select::from_element(el),
        ControlKind::TextInput | ControlKind::SecureInput | ControlKind::NumberInput => {
            super::field::from_element(kind, el)
        }
        ControlKind::Divider => super::progress::divider_from_element(el),
        // No builder of these kinds goes through dispatch: they are
        // themed-only builders of their own.
        ControlKind::Segmented
        | ControlKind::SearchField
        | ControlKind::DatePicker
        | ControlKind::ColorPicker => element_view(el),
    }
}

/// An element as a view, unchanged.
pub(super) fn element_view<E: Into<Box<Element>>>(el: E) -> View {
    View {
        place: None,
        node: ViewNode::Element(el.into()),
    }
}

/// What the backend of the core mounting this view supports. Outside a
/// core (or while it is borrowed), nothing: `Auto` then stays native.
pub(super) fn current_capabilities() -> Capabilities {
    crate::runtime::with_current_host(|host, _, _| host.capabilities()).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Reading a builder's element

/// Remove the prop of `sample`'s kind from `el`, static or reactive.
pub(super) fn take(el: &mut Element, sample: &Prop) -> Option<Reactive<Prop>> {
    let kind = discriminant(sample);
    if let Some(i) = el.props.iter().rposition(|p| discriminant(p) == kind) {
        let prop = el.props.remove(i);
        el.props.retain(|p| discriminant(p) != kind);
        return Some(Reactive::Static(prop));
    }
    let i = el.dyn_props.iter().rposition(|d| d.kind() == kind)?;
    let dynamic = el.dyn_props.remove(i);
    Some(Reactive::Dynamic(Rc::new(move || dynamic.eval())))
}

/// [`take`], mapped to the value inside the prop. `get` must accept every
/// value of the prop `sample` names.
pub(super) fn take_value<T: 'static>(
    el: &mut Element,
    sample: Prop,
    get: fn(Prop) -> Option<T>,
) -> Option<Reactive<T>> {
    Some(match take(el, &sample)? {
        Reactive::Static(prop) => Reactive::Static(get(prop)?),
        Reactive::Dynamic(f) => Reactive::Dynamic(Rc::new(move || {
            get(f()).expect("a reactive prop produces the prop it declared")
        })),
    })
}

/// A static-or-reactive value as a closure, read with tracking.
pub(super) fn reader<T: Clone + 'static>(value: Reactive<T>) -> Rc<dyn Fn() -> T> {
    match value {
        Reactive::Static(v) => Rc::new(move || v.clone()),
        Reactive::Dynamic(f) => f,
    }
}

/// What the app set of a control's font, each part on its own: the theme's
/// stands for the rest.
#[derive(Clone, Default)]
pub(super) struct Font {
    size: Option<f32>,
    weight: Option<FontWeight>,
    /// In the order they were given: a backend shows the last it has.
    families: Vec<FontFamily>,
    figures: Option<Figures>,
}

impl Font {
    fn of(el: &Element) -> Self {
        let style = &el.style;
        let mut families: Vec<FontFamily> = el
            .props
            .iter()
            .filter_map(|p| match p {
                Prop::FontFamily(family) => Some(*family),
                _ => None,
            })
            .collect();
        // From `.style(..)`, where the system's means none was given.
        if families.is_empty() && style.font_family != FontFamily::System {
            families.push(style.font_family);
        }
        Font {
            size: style.font_size,
            weight: style
                .font_weight
                .or_else(|| style.bold.then_some(FontWeight::BOLD)),
            families,
            figures: el.props.iter().rev().find_map(|p| match p {
                Prop::Figures(figures) => Some(*figures),
                _ => None,
            }),
        }
    }

    /// `text`, in a role of the theme's, with this in place of the role's.
    pub fn over(&self, mut text: Text) -> Text {
        if let Some(size) = self.size {
            text = text.font_size(size);
        }
        text = match self.weight {
            Some(FontWeight::BOLD) => text.bold(),
            Some(weight) => text.weight(weight),
            None => text,
        };
        text.themed_font(&self.families, self.figures)
    }
}

/// The parts of a control's element the themed composite carries over to
/// its outer surface unchanged: layout, visibility and focus behaviour,
/// focus and hover handlers, the context menu, and the props every widget
/// takes (help, selected and required state, test identifier, tooltip,
/// cursor and so on).
pub(super) struct Common {
    pub style: Style,
    /// What the app set of the control's font.
    pub font: Font,
    pub interaction: Interaction,
    pub on_focus: Option<Rc<dyn Fn(bool)>>,
    pub on_hover: Option<Rc<dyn Fn(bool)>>,
    pub context_menu: Option<crate::view::presentation::ContextMenuSource>,
    /// `.a11y_label(..)`: replaces the visible text as the accessible name.
    pub a11y_label: Option<Reactive<String>>,
    props: Vec<Prop>,
    dyn_props: Vec<DynProp>,
}

/// Props every widget takes that the outer surface takes over as they are.
fn carried() -> [Discriminant<Prop>; 8] {
    [
        discriminant(&Prop::AccessibilityHelp(String::new())),
        discriminant(&Prop::AccessibilitySelected(false)),
        discriminant(&Prop::AccessibilityRequired(false)),
        discriminant(&Prop::AccessibilityIdentifier(String::new())),
        discriminant(&Prop::AccessibilityHidden(false)),
        discriminant(&Prop::Tooltip(String::new())),
        discriminant(&Prop::ContextMenu(false)),
        discriminant(&Prop::Cursor(crate::protocol::CursorKind::Default)),
    ]
}

impl Common {
    /// Take the common parts out of `el`.
    pub fn take(el: &mut Element) -> Self {
        let a11y_label = take_value(el, Prop::AccessibilityLabel(String::new()), |p| match p {
            Prop::AccessibilityLabel(s) => Some(s),
            _ => None,
        });
        let carried = carried();
        let (props, rest): (Vec<Prop>, Vec<Prop>) = std::mem::take(&mut el.props)
            .into_iter()
            .partition(|p| carried.contains(&discriminant(p)));
        el.props = rest;
        let (dyn_props, rest): (Vec<DynProp>, Vec<DynProp>) = std::mem::take(&mut el.dyn_props)
            .into_iter()
            .partition(|d| carried.contains(&d.kind()));
        el.dyn_props = rest;
        let font = Font::of(el);
        let handlers: &mut Handlers = &mut el.handlers;
        Common {
            font,
            style: std::mem::take(&mut el.style),
            interaction: std::mem::take(&mut el.interaction),
            on_focus: handlers.on_focus.take(),
            on_hover: handlers.on_hover.take(),
            context_menu: handlers.context_menu.take(),
            a11y_label,
            props,
            dyn_props,
        }
    }

    /// Put the carried props, visibility, focus behaviour and context menu
    /// on `outer` (the composite's outer surface). The layout style,
    /// focus and hover handlers and accessible name are the composite's to
    /// apply.
    pub fn apply_props(&mut self, outer: &mut Element) {
        for prop in self.props.drain(..) {
            outer.push_static_prop(prop);
        }
        outer.dyn_props.append(&mut self.dyn_props);
        outer.interaction = std::mem::take(&mut self.interaction);
        if let Some(menu) = self.context_menu.take() {
            outer.handlers.context_menu = Some(menu);
        }
    }
}
