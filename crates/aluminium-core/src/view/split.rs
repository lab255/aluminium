//! Split views (WS-1 Phase D): two or three side-by-side panes separated by
//! draggable dividers.
//!
//! The core owns the pane sizes: it lays the panes out (each but the last
//! at its size, the last taking the rest) and sends them to the backend
//! with [`Prop::SplitPanes`]; the backend draws the dividers and reports a
//! drag or collapse with [`Event::SplitChanged`](crate::Event::SplitChanged),
//! which updates the sizes. A collapsed pane's widgets are hidden, not
//! destroyed, and its size is kept so that expanding it restores the same
//! divider position.
//!
//! Without [`Capabilities::split_views`](crate::Capabilities::split_views) the
//! core composes it: a row of the panes with a line between them, and over the
//! line what the user moves it with (`split_handle`).

use super::split_handle::Composed;
use super::{Column, Element, ElementBuilder, ElementKind, View, ViewNode};
use crate::protocol::{PaneRole, Prop, SplitChange, SplitPane, SPLIT_DIVIDER_THICKNESS};
use crate::reactive::{effect, signal, untrack, Signal};
use crate::style::{Align, Dim};
use std::rc::Rc;

/// One pane of a [`SplitView`]: its content, its ideal size and limits, and
/// whether the user may collapse it.
pub struct Pane {
    content: View,
    size: f32,
    min: f32,
    max: f32,
    collapsible: bool,
    collapsed: bool,
    role: PaneRole,
    label: Option<String>,
}

/// How the user moves the dividers of a [`SplitView`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SplitDividers {
    /// With the pointer, with the keys once Tab has reached the divider, and
    /// with assistive technology. A native split view
    /// ([`Capabilities::split_views`](crate::Capabilities::split_views), on macOS
    /// and GNOME) has no keys yet.
    #[default]
    Adjustable,
    /// As `Adjustable`, without the keys: Tab passes the dividers.
    PointerOnly,
    /// Not at all: a line between the panes. Each pane but the last has the size
    /// that the app gives it, however narrow the window is, and
    /// [`SplitView::collapse_below`] holds.
    Fixed,
}

/// What assistive technology is told of a [`SplitView`]'s dividers, for localising.
/// A native split view names its dividers itself.
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct SplitStrings {
    /// The name of a divider after a pane without a [`Pane::label`].
    pub resize: String,
    /// The name of one after a pane with it: `{pane}` is the label.
    pub resize_pane: String,
    /// The value of a divider: `{size}` is the pane's width.
    pub size: String,
    /// Its value while the pane is collapsed.
    pub collapsed: String,
}

impl Default for SplitStrings {
    fn default() -> Self {
        Self {
            resize: "Resize".into(),
            resize_pane: "Resize {pane}".into(),
            size: "{size} points".into(),
            collapsed: "collapsed".into(),
        }
    }
}

impl Pane {
    /// A pane showing `content`, 240 points wide, with no limits.
    pub fn new(content: impl Into<View>) -> Self {
        Self {
            content: content.into(),
            size: 240.0,
            min: 0.0,
            max: f32::INFINITY,
            collapsible: false,
            collapsed: false,
            role: PaneRole::Content,
            label: None,
        }
    }

    /// What the pane is called, for assistive technology: the divider after
    /// it is "Resize Sidebar" for a pane labelled "Sidebar", else "Resize"
    /// ([`SplitStrings`]). A native split view names its dividers itself.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Mark the pane as the window's sidebar: a source list or navigation
    /// pane, normally the first. Where the platform has a native sidebar
    /// layout (macOS, for a split view filling the window) the pane gets it:
    /// full window height under a translucent title bar, the toolbar's
    /// sidebar toggle and tracking separator bound to it. Elsewhere it is an
    /// ordinary pane.
    pub fn sidebar(mut self) -> Self {
        self.role = PaneRole::Sidebar;
        self
    }

    /// Mark the pane as an inspector: details of the selection, normally
    /// the last. Like [`Pane::sidebar`], a hint the platform may honour
    /// with its native inspector layout.
    pub fn inspector(mut self) -> Self {
        self.role = PaneRole::Inspector;
        self
    }

    /// The ideal (initial) width. Ignored for the last pane, which takes
    /// whatever the others leave.
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    /// The narrowest and widest the user may drag the pane.
    pub fn limits(mut self, min: f32, max: f32) -> Self {
        self.min = min;
        self.max = max;
        self
    }

    /// Let the user collapse the pane (by dragging its divider past half
    /// its minimum, or with the platform's sidebar toggle).
    pub fn collapsible(mut self) -> Self {
        self.collapsible = true;
        self
    }

    /// Start collapsed (implies `collapsible`).
    pub fn collapsed(mut self) -> Self {
        self.collapsible = true;
        self.collapsed = true;
        self
    }
}

/// A pane's live state.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct PaneState {
    /// The size it has, or would have expanded: kept while collapsed.
    pub size: f32,
    pub collapsed: bool,
    /// Collapsed by [`SplitView::collapse_below`], so widening the window
    /// expands it again.
    pub auto: bool,
}

/// Two or three panes side by side with draggable dividers: a sidebar and
/// content, or a sidebar, content and an inspector.
///
/// Each pane but the last keeps its size; the last takes the rest. The
/// backend draws the dividers and reports drags and collapses. A collapsed
/// pane's widgets are hidden, not destroyed, and its size is kept, so
/// expanding it restores the same divider position.
///
/// ```
/// use aluminium_core::view::{Pane, SplitView, Text};
/// let view = SplitView::new()
///     .pane(Pane::new(Text::new("Sidebar")).size(220.0).limits(160.0, 320.0).collapsible())
///     .pane(Pane::new(Text::new("Content")).limits(300.0, f32::INFINITY))
///     .collapse_below(600.0)
///     .autosave("main-split");
/// # let _ = view;
/// ```
pub struct SplitView {
    panes: Vec<Pane>,
    collapse_below: Option<f32>,
    autosave: String,
    on_change: Option<Rc<dyn Fn(SplitChange)>>,
    state: Option<Signal<Vec<PaneState>>>,
    test_id: Option<String>,
    dividers: SplitDividers,
    strings: SplitStrings,
}

impl SplitView {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            panes: Vec::new(),
            collapse_below: None,
            autosave: String::new(),
            on_change: None,
            state: None,
            test_id: None,
            dividers: SplitDividers::default(),
            strings: SplitStrings::default(),
        }
    }

    /// What assistive technology is told of the dividers, in the app's language.
    pub fn strings(mut self, strings: SplitStrings) -> Self {
        self.strings = strings;
        self
    }

    /// How the user moves the dividers. [`SplitDividers::Adjustable`] by default.
    pub fn dividers(mut self, dividers: SplitDividers) -> Self {
        self.dividers = dividers;
        self
    }

    /// Append a pane. A split view has two or three.
    pub fn pane(mut self, pane: Pane) -> Self {
        self.panes.push(pane);
        self
    }

    /// Collapse the first collapsible pane while the window is narrower
    /// than `width`, and expand it to its previous size when the window is
    /// wide enough again (unless the user collapsed it themselves).
    pub fn collapse_below(mut self, width: f32) -> Self {
        self.collapse_below = Some(width);
        self
    }

    /// Let the backend persist the divider positions across launches
    /// under `name` (AppKit's autosave name). Only macOS does. Elsewhere
    /// nothing is stored: keep what [`on_change`](Self::on_change) reports,
    /// and give it to [`Pane::size`].
    pub fn autosave(mut self, name: impl Into<String>) -> Self {
        self.autosave = name.into();
        self
    }

    /// Run `f` after the user moves a divider or collapses or expands a
    /// pane, with every pane's size and collapsed state. Where the core
    /// composes the split view, the change has the id of the divider.
    pub fn on_change(mut self, f: impl Fn(SplitChange) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }

    /// A stable identifier for UI tests. Where the core composes the split
    /// view, its dividers have it, as `<id>-divider-0` and so on.
    pub fn test_id(mut self, id: impl Into<String>) -> Self {
        self.test_id = Some(id.into());
        self
    }
}

/// What a split view's panes were given, which does not change.
pub(super) struct Specs {
    /// The least and the greatest size, and whether the user may collapse it.
    pub panes: Vec<(f32, f32, bool)>,
    pub roles: Vec<PaneRole>,
    /// [`SplitDividers::Fixed`], for a native split view.
    pub fixed: bool,
}

/// The protocol's view of the panes.
pub(super) fn native_panes(specs: &Specs, state: &[PaneState]) -> Vec<SplitPane> {
    let last = state.len() - 1;
    let all = specs.panes.iter().zip(&specs.roles).zip(state).enumerate();
    all.map(|(i, ((&(min, max, collapsible), &role), s))| {
        let (min, max) = match specs.fixed && i != last {
            true => (s.size, s.size),
            false => (min, max),
        };
        SplitPane::new(if s.collapsed { 0.0 } else { s.size })
            .limits(min, max)
            .collapsible(collapsible && !specs.fixed)
            .collapsed(s.collapsed)
            .role(role)
    })
    .collect()
}

/// Take the sizes that the user gave the panes, clamped to the limits. A collapsed
/// one keeps the size it had.
pub(super) fn write_back(specs: &Specs, state: Signal<Vec<PaneState>>, change: &SplitChange) {
    state.update(|panes| {
        let last = panes.len() - 1;
        for (i, pane) in panes.iter_mut().enumerate() {
            let (min, max, collapsible) = specs.panes[i];
            let collapsed = change.collapsed.get(i).copied().unwrap_or(false) && collapsible;
            if collapsed != pane.collapsed {
                pane.auto = false;
            }
            pane.collapsed = collapsed;
            if let Some(size) = change.sizes.get(i).copied() {
                if !collapsed && size.is_finite() && i != last {
                    pane.size = size.clamp(min, max).round();
                }
            }
        }
    });
}

impl From<SplitView> for View {
    fn from(split: SplitView) -> View {
        let SplitView {
            panes,
            collapse_below,
            autosave,
            on_change,
            state,
            test_id,
            dividers,
            strings,
        } = split;
        assert!(
            (2..=3).contains(&panes.len()),
            "a split view has 2 or 3 panes, got {}",
            panes.len()
        );
        let specs = Rc::new(Specs {
            panes: panes
                .iter()
                .map(|p| (p.min, p.max.max(p.min), p.collapsible))
                .collect(),
            roles: panes.iter().map(|p| p.role).collect(),
            fixed: dividers == SplitDividers::Fixed,
        });
        let initial: Vec<PaneState> = panes
            .iter()
            .map(|p| PaneState {
                size: p.size.clamp(p.min, p.max.max(p.min)).round(),
                collapsed: p.collapsed,
                auto: false,
            })
            .collect();
        let state = state.unwrap_or_else(|| signal(initial));
        let last = panes.len() - 1;
        let has = |of: fn(&crate::Capabilities) -> bool| {
            crate::runtime::with_current_host(|host, _, _| of(&host.capabilities()))
        };
        let native = has(|c| c.split_views).unwrap_or(true);
        if !native && !autosave.is_empty() {
            super::chrome::supports(|c| c.split_views, "split_views", "a split view's autosave");
        }

        // Without the capability: a row of panes, the same sizes and
        // collapsing, with dividers of the core's own.
        let fixed = specs.fixed;
        let mut el = Element::new(if native {
            ElementKind::SplitView
        } else {
            ElementKind::Row
        });
        el.style.fills = crate::style::Fills::Rest;
        el.style.align_self = Some(Align::Stretch);
        // A native split draws its dividers in the gap; without one a
        // divider line (as thick as the gap) stands between the panes
        // (R5-W13: Win32's nested split had nothing between its panes).
        el.style.gap = if native { SPLIT_DIVIDER_THICKNESS } else { 0.0 };
        // Growing alone leaves flexbox's content-sized minimum, which kept
        // the split as tall as its tallest pane (so a long page never
        // scrolled). It fills its parent and no more.
        el.style.min_height = Dim::Px(0.0);
        if let (true, Some(id)) = (native, &test_id) {
            el.props.push(Prop::AccessibilityIdentifier(id.clone()));
        }
        if native {
            let specs = specs.clone();
            el.push_dyn_prop(
                Prop::SplitPanes(Vec::new()),
                Rc::new(move || Prop::SplitPanes(state.with(|s| native_panes(&specs, s)))),
            );
        }
        if native && !autosave.is_empty() {
            el.push_static_prop(Prop::SplitAutosave(autosave));
        }

        // The backend's report: the sizes it shows, clamped to the limits.
        // A collapsed pane reports 0 and keeps the size it had.
        if native {
            let specs = specs.clone();
            el.handlers.split_writeback =
                Some(Rc::new(move |change| write_back(&specs, state, &change)));
        }
        // Without the pointer, as on iPad, a line.
        let moves = !native
            && dividers != SplitDividers::Fixed
            && has(|c| c.pointer_events).unwrap_or(false);
        let composed = moves.then(|| {
            let total = signal(0.0);
            el.interaction.shown_width = Some(total);
            Composed {
                specs: specs.clone(),
                state,
                total,
                on_change: on_change.clone(),
                keys: dividers == SplitDividers::Adjustable,
                strings: Rc::new(strings),
                test_id,
            }
        });
        el.handlers.on_split = on_change;
        // The label of the pane before, and the dividers of collapsed panes: they lie
        // over whatever pane is at their edge, so they come after all.
        let (mut label, mut edges) = (None::<String>, Vec::new());

        for (i, pane) in panes.into_iter().enumerate() {
            let mut column = Column::new().child(pane.content);
            let pane_el = column.el_mut();
            pane_el.style.align_self = Some(Align::Stretch);
            if i == last {
                pane_el.style.flex_grow = 1.0;
                pane_el.style.flex_shrink = 1.0;
                pane_el.style.flex_basis = Dim::Px(0.0);
                // Its minimum holds beside another pane. Shown alone, it
                // yields to the window like any single page, so a window
                // narrower than the minimum is not overflowed.
                let min = specs.panes[i].0;
                pane_el.style.min_width = Dim::Px(min);
                pane_el.interaction.restyle = Some(Rc::new(move |style| {
                    let alone = state.with(|s| s[..i].iter().all(|p| p.collapsed));
                    style.min_width = Dim::Px(if alone { 0.0 } else { min });
                }));
            } else {
                // The preferred size is the basis; a window too narrow for
                // every pane at its preferred size shrinks the panes toward
                // their minimums, so none leaves the window, and widening
                // it again restores the preferred sizes (kept in `state`).
                pane_el.style.flex_shrink = 1.0;
                pane_el.style.min_width = Dim::Px(specs.panes[i].0);
                pane_el.interaction.restyle = Some(Rc::new(move |style| {
                    let size = state.with(|s| s[i].size);
                    style.width = Dim::Px(size);
                    if fixed {
                        style.min_width = Dim::Px(size);
                    }
                }));
            }
            pane_el.interaction.hidden = Some(super::Reactive::Dynamic(Rc::new(move || {
                state.with(|s| s[i].collapsed)
            })));
            if i > 0 && !native {
                // Before this pane while it and some pane before it show,
                // so a collapsed pane between two shown ones still leaves
                // one divider between them.
                let hidden =
                    move || state.with(|s| s[i].collapsed || s[..i].iter().all(|p| p.collapsed));
                if let Some(split) = &composed {
                    let (between, edge) = split.divider(i - 1, label.as_deref(), hidden);
                    el.children.push(between);
                    edges.push(edge);
                } else {
                    let divider = super::Divider::new().hidden(hidden);
                    el.children.push(divider.into());
                }
            }
            el.children.push(column.into());
            label = pane.label;
        }
        el.children.extend(edges);

        if let Some(threshold) = collapse_below {
            if let Some(size) = crate::runtime::current_window_size() {
                let target = specs.panes.iter().position(|s| s.2);
                if let Some(target) = target {
                    effect(move || {
                        let narrow = size.get().width < threshold;
                        let now = untrack(|| state.get())[target];
                        if narrow && !now.collapsed {
                            state.update(|s| {
                                s[target].collapsed = true;
                                s[target].auto = true;
                            });
                        } else if !narrow && now.collapsed && now.auto {
                            state.update(|s| {
                                s[target].collapsed = false;
                                s[target].auto = false;
                            });
                        }
                    });
                }
            }
        }

        View {
            place: None,
            node: ViewNode::Element(Box::new(el)),
        }
    }
}
