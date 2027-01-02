//! The segmented control: exclusive choice among a few short options, as a
//! row of segments. No platform kind exists in the protocol, so it is
//! themed on every platform.

use super::button::text_role;
use super::dispatch::{element_view, reader, Common};
use super::field::scoped;
use super::indicator::{Choice, ChoiceEvents};
use super::shell::{control_box, press_takes_focus, Shell};
use super::state::{Machine, Painter};
use crate::protocol::{
    AccessibilityRole, ControlSize, PointerButton, PointerMask, PointerPhase, Prop,
};
use crate::reactive::Signal;
use crate::style::{Align, Dim};
use crate::theme::{use_theme, Theme};
use crate::view::{
    Dyn, Element, ElementBuilder, ElementKind, FocusHandle, IntoReactive, PressArea, Reactive, Row,
    Surface, Text, View,
};
use std::rc::Rc;

/// A segmented control's props.
#[non_exhaustive]
pub struct SegmentedProps {
    /// The segments' titles.
    pub items: Reactive<Vec<String>>,
    /// The selected segment, clamped to the items.
    pub selected: Reactive<usize>,
    pub size: ControlSize,
    pub enabled: Reactive<bool>,
}

/// A segmented control. Exposed to assistive technology as a radio group
/// whose value is the selected segment; arrow keys move the selection.
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::controls::Segmented;
/// let view = signal(0usize);
/// let picker: View = Segmented::new(["List", "Grid"]).bind(view).into();
/// ```
pub struct Segmented {
    props: SegmentedProps,
    on_select: Option<Rc<dyn Fn(usize)>>,
    writeback: Option<Rc<dyn Fn(usize)>>,
    a11y_label: Option<String>,
    test_id: Option<String>,
    client: Option<crate::runtime::tree::NodeId>,
    grow: bool,
    width: Option<f32>,
}

impl SegmentedProps {
    /// Regular-size, enabled segments titled `items`, the first selected.
    pub fn new(items: impl IntoIterator<Item = impl Into<String>>) -> Self {
        SegmentedProps {
            items: Reactive::Static(items.into_iter().map(Into::into).collect()),
            selected: Reactive::Static(0),
            size: ControlSize::Regular,
            enabled: Reactive::Static(true),
        }
    }
}

impl Segmented {
    pub fn new(items: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Segmented::with_props(SegmentedProps::new(items))
    }

    /// A segmented control from its props.
    pub fn with_props(props: SegmentedProps) -> Self {
        Segmented {
            props,
            on_select: None,
            writeback: None,
            a11y_label: None,
            test_id: None,
            client: None,
            grow: false,
            width: None,
        }
    }

    /// Two-way bind the selected index to a signal.
    pub fn bind(mut self, s: Signal<usize>) -> Self {
        self.props.selected = Reactive::Dynamic(Rc::new(move || s.get()));
        self.writeback = Some(Rc::new(move |i| s.set(i)));
        self
    }
    /// The selected index, reactively (one-way; pair with `on_select`).
    pub fn selected(mut self, f: impl Fn() -> usize + 'static) -> Self {
        self.props.selected = Reactive::Dynamic(Rc::new(f));
        self
    }
    /// Called when the user picks a segment, with its index.
    pub fn on_select(mut self, f: impl Fn(usize) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }
    /// Enable or disable: a `bool`, a closure or a signal.
    pub fn enabled(mut self, enabled: impl IntoReactive<bool>) -> Self {
        self.props.enabled = enabled.into_reactive();
        self
    }
    pub fn control_size(mut self, size: ControlSize) -> Self {
        self.props.size = size;
        self
    }
    /// See `Interaction::client`.
    pub(crate) fn client(mut self, id: crate::runtime::tree::NodeId) -> Self {
        self.client = Some(id);
        self
    }
    /// The accessible name of the group.
    pub fn a11y_label(mut self, label: impl Into<String>) -> Self {
        self.a11y_label = Some(label.into());
        self
    }
    /// A stable identifier for UI tests.
    pub fn test_id(mut self, id: impl Into<String>) -> Self {
        self.test_id = Some(id.into());
        self
    }
    /// Grow along the parent's main axis; segments share the width.
    pub fn grow(mut self) -> Self {
        self.grow = true;
        self
    }
    /// A fixed width in points; segments share it.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }
}

impl From<Segmented> for View {
    fn from(s: Segmented) -> View {
        scoped(move || build(s))
    }
}

fn build(s: Segmented) -> View {
    let Segmented {
        props,
        on_select,
        writeback,
        a11y_label,
        test_id,
        client,
        grow,
        width,
    } = s;
    // The common parts, as a builder's element would carry them.
    let mut el = Element::new(ElementKind::Surface);
    if let Some(label) = a11y_label {
        el.push_static_prop(Prop::AccessibilityLabel(label));
    }
    if let Some(id) = test_id {
        el.push_static_prop(Prop::AccessibilityIdentifier(id));
    }
    if grow {
        el.style.flex_grow = 1.0;
    }
    if let Some(width) = width {
        el.style.width = Dim::Px(width);
    }
    el.interaction.client = client;
    let mut common = Common::take(&mut el);

    let theme = use_theme();
    let machine = Machine::new(reader(props.enabled));
    let choice = Choice::new(
        props.items,
        props.selected,
        ChoiceEvents::new(on_select, writeback),
    );
    let m = machine.clone();
    let track = Painter {
        theme: theme.clone(),
        pick: Rc::new(|t: &Theme| t.components.segmented),
        flags: Rc::new(move || m.flags(false)),
        cap: super::state::control_cap(props.size),
    };
    let size = props.size;
    // What a user has to hit is as high as the control, though the segments
    // are drawn inside its padding: a press beside one is its own.
    let track_handle = &mut common.interaction.focus_handle;
    let track_handle = track_handle.get_or_insert_with(FocusHandle::new).clone();
    let presses = PressArea::new(track_handle.clone(), Vec::new());
    let takes_focus = press_takes_focus().then_some(track_handle);
    let segments = {
        let presses = presses.clone();
        let choice = choice.clone();
        let machine = machine.clone();
        let theme = theme.clone();
        Dyn::new(move || {
            let items = (choice.items)();
            let mut row = Row::new().align(Align::Stretch).grow();
            let mut mounted = Vec::with_capacity(items.len());
            for (index, item) in items.into_iter().enumerate() {
                let (mut chip, handle) =
                    segment(&theme, &machine, &choice, &takes_focus, index, item, size);
                chip.el_mut().handlers.set_press_area(&presses);
                mounted.push(handle);
                row = row.child(chip);
            }
            presses.set_targets(mounted);
            row.into()
        })
        // As high as the track, so the segments' corners follow its own.
        .grow()
    };
    let shell = Shell {
        role: AccessibilityRole::RadioGroup,
        machine,
        common,
        name: None,
        activate: None,
        keys: Some(choice.keys()),
        drag: None,
    };
    let mut surface = shell.build(vec![segments.into()], Some(&track), true);
    choice.expose(surface.el_mut());
    surface.el_mut().handlers.set_press_area(&presses);
    surface.el_mut().style.align_items = Some(Align::Stretch);
    control_box(&mut surface, move |t| {
        (
            Some(t.metrics.control_height(size)),
            t.components.segmented.rest.padding,
        )
    });
    let _ = element_view::<Element>;
    surface.into()
}

/// A segment's style: where the theme gives it no radius of its own, the
/// track's as drawn less the padding between them, so the two outlines are
/// as far apart round the corners as beside them.
fn segment_style(t: &Theme, size: ControlSize) -> crate::theme::ComponentStyle {
    let mut style = t.components.segment;
    if style.rest.radius.is_none() {
        let track = t.components.segmented.rest;
        let outer = track.radius.map_or(0.0, |r| r.resolve(t));
        let inset = track.padding.map_or(0.0, |p| {
            let p = p.resolve(t);
            p.top.max(p.left)
        });
        let outer = outer.min(t.metrics.control_height(size) / 2.0);
        style.rest.radius = Some(crate::theme::Length::Points((outer - inset).max(0.0)));
    }
    style
}

/// One segment: a press on it gives `control`, if any, the focus, and a click
/// picks it. Part of the control's one accessibility element.
fn segment(
    theme: &crate::theme::ThemeHandle,
    machine: &Machine,
    choice: &Choice,
    control: &Option<FocusHandle>,
    index: usize,
    item: String,
    size: ControlSize,
) -> (Surface, FocusHandle) {
    // Each segment has its own hover and press; enabled and focus are the
    // control's.
    let own = Machine::new(machine.enabled.clone());
    let c = choice.clone();
    let group = machine.clone();
    let o = own.clone();
    let painter = Painter {
        theme: theme.clone(),
        pick: Rc::new(move |t: &Theme| segment_style(t, size)),
        flags: Rc::new(move || {
            let mut flags = o.flags(c.current() == index);
            flags.focused = false;
            flags.enabled = group.is_enabled();
            flags
        }),
        // Inside the track's padding.
        cap: Some(Rc::new(move |t: &Theme| {
            let inset = t.components.segmented.rest.padding.map_or(0.0, |p| {
                let p = p.resolve(t);
                p.top + p.bottom
            });
            t.metrics.control_height(size) - inset
        })),
    };
    let p = painter.clone();
    let text = Text::new(item)
        .text_style(text_role(size))
        .dynamic_color(move || p.foreground());
    let c = choice.clone();
    let enabled = machine.enabled.clone();
    let hover = own.clone();
    let press = own.clone();
    let control = control.clone();
    let mut surface = Surface::new()
        .focusable(false)
        .a11y_hidden(true)
        .grow()
        .align(Align::Center)
        .justify(crate::style::Justify::Center)
        .on_hover(move |h| hover.hover(h, &None))
        .on_pointer_events(PointerMask::PRESS, move |e| {
            press.pointer(&e);
            let primary = e.button == Some(PointerButton::Primary);
            if primary && e.phase == PointerPhase::Down && press.is_enabled() {
                if let Some(control) = &control {
                    control.focus();
                }
            }
        })
        .on_click(move || {
            if enabled() {
                c.pick(index)
            }
        })
        .child(text);
    painter.paint(surface.el_mut(), false);
    control_box(&mut surface, |t| (None, t.components.segment.rest.padding));
    let handle = FocusHandle::new();
    (surface.focus_handle(&handle), handle)
}
