//! Split views (WS-1 Phase D): two or three side-by-side panes separated by
//! native, draggable dividers.
//!
//! The core owns the pane sizes: it lays the panes out (each but the last
//! at its size, the last taking the rest) and sends them to the backend
//! with [`Prop::SplitPanes`]; the backend draws the dividers and reports a
//! drag or collapse with [`Event::SplitChanged`](crate::Event::SplitChanged),
//! which updates the sizes. A collapsed pane's widgets are hidden, not
//! destroyed, and its size is kept so that expanding it restores the same
//! divider position.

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
}

impl Pane {
    /// The size of a pane given none, in points.
    pub(crate) const DEFAULT_SIZE: f32 = 240.0;

    /// A pane showing `content`, 240 points wide, with no limits.
    pub fn new(content: impl Into<View>) -> Self {
        Self {
            content: content.into(),
            size: Self::DEFAULT_SIZE,
            min: 0.0,
            max: f32::INFINITY,
            collapsible: false,
            collapsed: false,
            role: PaneRole::Content,
        }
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
struct PaneState {
    /// The size it has, or would have expanded: kept while collapsed.
    size: f32,
    collapsed: bool,
    /// Collapsed by [`SplitView::collapse_below`], so widening the window
    /// expands it again.
    auto: bool,
}

/// The widths a split view's panes are shown at, shared with what is built
/// inside them (a `NavigationSplit`'s `use_pane_width`).
#[derive(Clone)]
pub(crate) struct SplitWidths {
    /// Each pane's minimum, maximum and whether it collapses.
    specs: Rc<[(f32, f32, bool)]>,
    state: Signal<Vec<PaneState>>,
}

impl SplitWidths {
    /// The widths of panes of these ideal sizes and limits, as
    /// [`Pane::size`] and [`Pane::limits`] take them.
    pub(crate) fn new(panes: &[(f32, f32, f32, bool)]) -> Self {
        let state = panes
            .iter()
            .map(|&(size, min, max, _)| PaneState {
                size: size.clamp(min, max.max(min)).round(),
                collapsed: false,
                auto: false,
            })
            .collect();
        Self {
            specs: panes
                .iter()
                .map(|&(_, min, max, collapsible)| (min, max.max(min), collapsible))
                .collect(),
            state: signal(state),
        }
    }

    /// The width pane `index` is shown at in a split view `extent` points
    /// wide (reactive); 0 while it is collapsed.
    pub(crate) fn shown(&self, index: usize, extent: f32) -> f32 {
        let roles = vec![PaneRole::Content; self.specs.len()];
        let panes = self.state.with(|s| native_panes(&self.specs, &roles, s));
        crate::protocol::split_shown_sizes(&panes, extent)[index]
    }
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
        }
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
    /// under `name` (AppKit's autosave name).
    pub fn autosave(mut self, name: impl Into<String>) -> Self {
        self.autosave = name.into();
        self
    }

    /// Run `f` after the user moves a divider or collapses or expands a
    /// pane, with every pane's size and collapsed state.
    pub fn on_change(mut self, f: impl Fn(SplitChange) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }

    /// Keep the pane sizes in `widths`, made from the same panes.
    pub(crate) fn widths(mut self, widths: &SplitWidths) -> Self {
        self.state = Some(widths.state);
        self
    }

    /// A stable identifier for UI tests.
    pub fn test_id(mut self, id: impl Into<String>) -> Self {
        self.test_id = Some(id.into());
        self
    }
}

/// The protocol's view of the panes.
fn native_panes(
    specs: &[(f32, f32, bool)],
    roles: &[PaneRole],
    state: &[PaneState],
) -> Vec<SplitPane> {
    specs
        .iter()
        .zip(roles)
        .zip(state)
        .map(|((&(min, max, collapsible), &role), s)| {
            SplitPane::new(if s.collapsed { 0.0 } else { s.size })
                .limits(min, max)
                .collapsible(collapsible)
                .collapsed(s.collapsed)
                .role(role)
        })
        .collect()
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
        } = split;
        assert!(
            (2..=3).contains(&panes.len()),
            "a split view has 2 or 3 panes, got {}",
            panes.len()
        );
        let specs: Vec<(f32, f32, bool)> = panes
            .iter()
            .map(|p| (p.min, p.max.max(p.min), p.collapsible))
            .collect();
        let roles: Vec<PaneRole> = panes.iter().map(|p| p.role).collect();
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
        let native = super::chrome::supports(|c| c.split_views, "split_views", "a split view");

        // Without the capability: an ordinary row of panes, the same sizes
        // and collapsing, with no native dividers to drag.
        let mut el = Element::new(if native {
            ElementKind::SplitView
        } else {
            ElementKind::Row
        });
        el.style.flex_grow = 1.0;
        el.style.align_self = Some(Align::Stretch);
        el.style.gap = SPLIT_DIVIDER_THICKNESS;
        // Growing alone leaves flexbox's content-sized minimum, which kept
        // the split as tall as its tallest pane (so a long page never
        // scrolled). It fills its parent and no more.
        el.style.min_height = Dim::Px(0.0);
        if let (true, Some(id)) = (native, test_id) {
            el.props.push(Prop::AccessibilityIdentifier(id));
        }
        if native {
            let specs = specs.clone();
            el.push_dyn_prop(
                Prop::SplitPanes(Vec::new()),
                Rc::new(move || Prop::SplitPanes(state.with(|s| native_panes(&specs, &roles, s)))),
            );
        }
        if native && !autosave.is_empty() {
            el.push_static_prop(Prop::SplitAutosave(autosave));
        }

        // The backend's report: the sizes it shows, clamped to the limits.
        // A collapsed pane reports 0 and keeps the size it had.
        if native {
            let specs = specs.clone();
            el.handlers.split_writeback = Some(Rc::new(move |change: SplitChange| {
                state.update(|panes| {
                    for (i, pane) in panes.iter_mut().enumerate() {
                        let (min, max, collapsible) = specs[i];
                        let collapsed =
                            change.collapsed.get(i).copied().unwrap_or(false) && collapsible;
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
            }));
        }
        el.handlers.on_split = on_change;

        for (i, pane) in panes.into_iter().enumerate() {
            let mut column = Column::new().child(pane.content);
            let pane_el = column.el_mut();
            pane_el.style.align_self = Some(Align::Stretch);
            if i == last {
                pane_el.style.flex_grow = 1.0;
                pane_el.style.flex_shrink = 1.0;
                pane_el.style.flex_basis = Dim::Px(0.0);
                pane_el.style.min_width = Dim::Px(specs[i].0);
            } else {
                // The preferred size is the basis; a window too narrow for
                // every pane at its preferred size shrinks the panes toward
                // their minimums, so none leaves the window, and widening
                // it again restores the preferred sizes (kept in `state`).
                pane_el.style.flex_shrink = 1.0;
                pane_el.style.min_width = Dim::Px(specs[i].0);
                pane_el.interaction.restyle = Some(Rc::new(move |style| {
                    let size = state.with(|s| s[i].size);
                    style.width = Dim::Px(size);
                }));
            }
            pane_el.interaction.hidden = Some(super::Reactive::Dynamic(Rc::new(move || {
                state.with(|s| s[i].collapsed)
            })));
            el.children.push(column.into());
        }

        if let Some(threshold) = collapse_below {
            if let Some(size) = crate::runtime::current_window_size() {
                let target = specs.iter().position(|s| s.2);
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
            node: ViewNode::Element(Box::new(el)),
        }
    }
}
