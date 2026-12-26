//! Polish assertions: deterministic geometry and colour checks over the
//! widget tree (`DESIGN_SYSTEM.md` §9.1).
//!
//! Native conformance proves that a control exists and reports the right
//! value; it says nothing about whether a window looks right. These
//! assertions check what a designer checks first: gaps come from the
//! spacing scale, page content sits [`Space::WindowMargin`] from the edge,
//! form columns line up, nothing clips its text, every click target is big
//! enough, every edge is on the pixel grid, dialog buttons follow the
//! platform's order, and text has enough contrast.
//!
//! # How it works
//!
//! [`mount`] builds a view in one window of a fixed size on a [`UiCore`](aluminium_core::UiCore),
//! under one of the three platform [`Preset`]s: the preset's theme
//! ([`LayoutMetrics`], [`Idiom`]) and its stand-in [`PresetMetrics`]
//! (control sizes), measuring text with the headless heuristic. It applies
//! the core's mutations to a small model ([`Layout`]) holding each native
//! widget's window-relative frame, text, font and tags. The assertions are
//! plain functions over a [`Layout`], each returning [`Violation`]s, so a
//! native readback can feed them the same way in Phase D.
//!
//! # Tags
//!
//! Components tag their nodes so the assertions know what a frame *is*.
//! There is no tag prop yet (a request to WS-1), so a tag travels in the
//! test identifier (`.test_id()`, `AccessibilityIdentifier`): one or more
//! whitespace-separated tags, each `component.part`, optionally followed by
//! `:group` (build one with [`tag`]). For example a form label is
//! `form.label:account`; with a page tag as well,
//! `page.content form.label:account`. Identifiers without a `.` are not
//! tags. The tags the assertions read:
//!
//! | Tag | Read by |
//! |---|---|
//! | any | [`spacing_on_scale`] |
//! | `page.*` | [`window_margin`]: a window with one is a page |
//! | `form.label:g`, `form.control:g`, `form.row:g` | [`form_columns_align`] |
//! | `vstack.item:g` | [`leading_edges_align`] |
//! | `dialog.button:g` | [`button_order`] |
//! | `form.label:g` beside `form.control:g` | [`baselines_align`] |
//! | `metric.<metric>:g` | [`metric_matches_platform`] |
//!
//! Tags also come from `.polish_tag(...)` (core-only metadata the content
//! components set, read through `UiCore::polish_tag`), parsed the same
//! way, so a scene built from the real `Form` is checked like a hand-built
//! one.
//!
//! [`no_clipped_text`], [`hit_targets`], [`pixel_grid`] and
//! [`contrast_in_layout`] check every widget, tagged or not.
//! [`theme_contrast`] checks the built-in themes' token pairs, through the
//! core's `Theme::contrast_issues`. [`command_reachability`] checks the
//! commands a mount declares ([`MountOptions::commands`]) against the menu
//! bar, toolbars and context menus the core sent.
//!
//! # Native layouts
//!
//! [`native::mount_on`] builds the same [`Layout`] from a backend's test
//! driver: the props and tags of a headless shadow of the same app, the
//! frames, visibility, scale (and, where a backend reports them, first
//! baselines and alignment rects) read back from the native widgets. The
//! assertions then run on the native layout unchanged
//! (`tests/polish_native.rs`).

mod contrast;
mod model;
pub mod native;
pub mod paint;
pub use native::mount_native;
pub mod scenes;

pub use contrast::{
    contrast_ratio, relative_luminance, theme_contrast, theme_contrast_exceptions,
    theme_contrast_with, CONTRAST_PAIRS,
};
pub use model::{
    mount, mount_app, mount_with, Controls, Layout, MountOptions, Node, PresetMetrics, WindowLayout,
};

use aluminium_core::protocol::ToolbarItemKind;
use aluminium_core::theme::{
    ButtonOrder, Idiom, Insets, LabelAlignment, LayoutMetrics, Platform, Space, Theme,
};
use aluminium_core::{
    ButtonRole, MenuRole, NativeMenuItem, NativeParent, Rect, Shortcut, TextAlign, TextStyle,
    WidgetId, WidgetKind, WindowId,
};
use aluminium_core::{HeuristicMeasurer, TextMeasurer};
use std::fmt;

/// Two lengths closer than this are equal: frames are snapped to device
/// pixels, so a real difference is at least half a pixel at 2×.
pub const EPSILON: f32 = 0.01;

/// The three platform design systems the assertions run under.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Preset {
    MacOS,
    Windows,
    Gnome,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::MacOS, Preset::Windows, Preset::Gnome];

    pub fn name(self) -> &'static str {
        match self {
            Preset::MacOS => "macos",
            Preset::Windows => "windows",
            Preset::Gnome => "gnome",
        }
    }

    pub fn layout_metrics(self) -> LayoutMetrics {
        match self {
            Preset::MacOS => LayoutMetrics::macos(),
            Preset::Windows => LayoutMetrics::windows(),
            Preset::Gnome => LayoutMetrics::gnome(),
        }
    }

    pub fn idiom(self) -> Idiom {
        match self {
            Preset::MacOS => Idiom::macos(),
            Preset::Windows => Idiom::windows(),
            Preset::Gnome => Idiom::gnome(),
        }
    }

    /// The platform's design-system theme, WS-9C's preset (whatever the
    /// host): [`Theme::macos`], [`Theme::fluent`] or [`Theme::adwaita`],
    /// with its palette, type scale, control styles, layout metrics and
    /// idiom.
    pub fn theme(self) -> Theme {
        match self {
            Preset::MacOS => Theme::macos(),
            Preset::Windows => Theme::fluent(),
            Preset::Gnome => Theme::adwaita(),
        }
    }
}

impl fmt::Display for Preset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// One failed check.
#[derive(Clone, PartialEq, Debug)]
pub struct Violation {
    /// The assertion's name (`spacing_on_scale`, ...).
    pub assertion: &'static str,
    /// What is wrong, with the frames and values involved.
    pub message: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.assertion, self.message)
    }
}

fn violation(assertion: &'static str, message: String) -> Violation {
    Violation { assertion, message }
}

/// Build a tag for `.test_id()`: `component.part:group`, or
/// `component.part` when `group` is empty.
pub fn tag(component_part: &str, group: &str) -> String {
    if group.is_empty() {
        component_part.to_string()
    } else {
        format!("{component_part}:{group}")
    }
}

/// The tags without a part: a component's own container surface (the
/// content components' `tags::GROUP`, `tags::LIST` and `tags::BANNER`). Any
/// other word without a dot is an ordinary test identifier, not a tag.
pub const CONTAINER_TAGS: [&str; 3] = ["group", "list", "banner"];

/// One parsed tag of a node: `component.part` (or a bare container tag,
/// [`CONTAINER_TAGS`]) and its group (empty when it has none).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Tag {
    pub name: String,
    pub group: String,
}

impl Tag {
    /// The tags in a test identifier (see the module docs).
    pub fn parse_all(identifier: &str) -> Vec<Tag> {
        identifier
            .split_whitespace()
            .filter_map(|word| {
                let (name, group) = word.split_once(':').unwrap_or((word, ""));
                let valid = match name.split_once('.') {
                    Some((component, part)) => !component.is_empty() && !part.is_empty(),
                    None => CONTAINER_TAGS.contains(&name),
                };
                valid.then(|| Tag {
                    name: name.to_string(),
                    group: group.to_string(),
                })
            })
            .collect()
    }

    pub fn component(&self) -> &str {
        self.name
            .split_once('.')
            .map_or(self.name.as_str(), |(c, _)| c)
    }
}

/// Every assertion that runs on one layout, in order: spacing, margin,
/// form columns, baselines, leading edges, clipped text, hit targets,
/// button order, contrast, platform metrics and command reachability.
/// [`pixel_grid`] and the 200% text check need their own mounts (see
/// [`check_scene`]).
pub fn check_layout(layout: &Layout) -> Vec<Violation> {
    let mut all = Vec::new();
    all.extend(spacing_on_scale(layout));
    all.extend(window_margin(layout));
    all.extend(form_columns_align(layout));
    all.extend(baselines_align(layout));
    all.extend(leading_edges_align(layout));
    all.extend(no_clipped_text(layout));
    all.extend(hit_targets(layout));
    all.extend(button_order(layout));
    all.extend(contrast_in_layout(layout));
    all.extend(metric_matches_platform(layout));
    all.extend(command_reachability(layout));
    all
}

/// Mount `content` under `preset` and run every assertion: those of
/// [`check_layout`] at 1×, [`pixel_grid`] at 1×, 1.25×, 1.5× and 2×, and
/// [`no_clipped_text`] again with text at 200%.
pub fn check_scene(
    preset: Preset,
    size: (f32, f32),
    content: impl Fn() -> aluminium_core::View + Clone + 'static,
) -> Vec<Violation> {
    check_scene_with(MountOptions::new(preset, size), content)
}

/// [`check_scene`] with mount options (a menu bar, a toolbar, declared
/// commands, another theme or control metrics).
pub fn check_scene_with(
    base: MountOptions,
    content: impl Fn() -> aluminium_core::View + Clone + 'static,
) -> Vec<Violation> {
    let layout = mount_with(base.clone(), content.clone());
    let mut all = check_layout(&layout);
    for scale in PIXEL_GRID_SCALES {
        let scaled = mount_with(base.clone().scale(scale), content.clone());
        all.extend(pixel_grid(&scaled));
    }
    let large = mount_with(base.text_scale(2.0), content);
    all.extend(no_clipped_text(&large).into_iter().map(|mut v| {
        v.message = format!("at 200% text: {}", v.message);
        v
    }));
    all
}

/// The scales [`pixel_grid`] is checked at.
pub const PIXEL_GRID_SCALES: [f32; 4] = [1.0, 1.25, 1.5, 2.0];

// ---------------------------------------------------------------------------
// spacing_on_scale

/// Every value a gap may take under `theme`: each [`Space`], semantic
/// names and scale steps.
pub fn on_scale_values(theme: &Theme) -> Vec<f32> {
    let mut values: Vec<f32> = Space::ALL.iter().map(|s| theme.space(*s)).collect();
    values.sort_by(f32::total_cmp);
    values.dedup_by(|a, b| (*a - *b).abs() < EPSILON);
    values
}

fn on_scale(gap: f32, values: &[f32]) -> bool {
    values.iter().any(|v| (gap - v).abs() < EPSILON)
}

/// **`spacing_on_scale`**: every gap between adjacent tagged frames is a
/// value of the theme's spacing ([`on_scale_values`]). Gaps and insets are
/// measured between visible edges ([`Node::alignment_rect`]): a label's
/// frame stands out of its column by its text inset, so its text, not its
/// frame, is where the gap starts, as the layout primitives space it.
///
/// Adjacent is defined the way a stack lays things out. The tagged frames
/// of one native parent are grouped into **rows**: frames whose vertical
/// spans overlap belong to the same row (a label beside its field, a row of
/// buttons). The gap between consecutive rows, and between consecutive
/// frames within a row (frames whose horizontal spans overlap count as
/// one), must be on the scale. Frames that touch (gap 0) or overlap are
/// not gaps. A gap that changes when the window is resized
/// ([`Layout::follows_the_window`]) is flexible space (a `Spacer`, a
/// justified stack, a growing sibling), which the layout primitives
/// produce on purpose, so it is not checked; a fixed gap of any size is.
/// Nor is a gap with an untagged sibling inside it (a heading between two
/// tagged frames): the tagged frames are not adjacent, and the untagged
/// one is not asserted on.
///
/// A tagged widget directly inside a tagged container (a surface or scroll
/// view) is inset on the scale from the container's leading or trailing
/// edge, measured for its row: from the first sibling beside it to the
/// last (the gaps between them are checked above). A side counts as
/// fitting when that inset is on the scale (or 0), or when the row's edge
/// lines up with a sibling's edge whose row fits (a grid column, a stack
/// cell). A widget centred under a wider sibling that fits, or centred in
/// a container that grows with the window (both insets follow it), is
/// placed by alignment (an empty state's lines) and is not checked.
pub fn spacing_on_scale(layout: &Layout) -> Vec<Violation> {
    let values = on_scale_values(&layout.theme);
    let vertical = |r: &Rect| (r.y, r.y + r.height);
    let horizontal = |r: &Rect| (r.x, r.x + r.width);
    let siblings = |node: &Node| -> Vec<&Node> {
        layout
            .nodes
            .iter()
            .filter(|n| n.visible && n.parent == node.parent && n.index != node.index)
            .collect()
    };
    // An untagged sibling of the group lies wholly inside the gap between
    // `end` and `start` along `span` (and, for a gap within a row,
    // overlaps the row across it).
    let interrupted = |group: &[&Node],
                       end: f32,
                       start: f32,
                       span: &dyn Fn(&Rect) -> (f32, f32),
                       across: Option<(f32, f32)>| {
        let Some(first) = group.first() else {
            return false;
        };
        siblings(first).into_iter().chain([*first]).any(|n| {
            let (s, e) = span(&n.alignment_rect());
            n.tags.is_empty()
                && e - s > EPSILON
                && s >= end - EPSILON
                && e <= start + EPSILON
                && across.is_none_or(|(a, b)| {
                    let (y0, y1) = vertical(&n.alignment_rect());
                    y0 < b - EPSILON && a < y1 - EPSILON
                })
        })
    };
    let mut out = Vec::new();
    for group in layout.sibling_groups(|n| !n.tags.is_empty()) {
        let rows = bands(&group, Node::alignment_rect, vertical);
        for pair in rows.windows(2) {
            let gap = pair[1].start - pair[0].end;
            if gap > EPSILON
                && !on_scale(gap, &values)
                && !interrupted(&group, pair[0].end, pair[1].start, &vertical, None)
                && !layout.follows_the_window(&pair[0].nodes, &pair[1].nodes, vertical)
            {
                out.push(violation(
                    "spacing_on_scale",
                    format!(
                        "vertical gap of {gap} between {} and {} is not on the scale {values:?}",
                        layout.describe_all(&pair[0].nodes),
                        layout.describe_all(&pair[1].nodes)
                    ),
                ));
            }
        }
        for row in &rows {
            let members: Vec<&Node> = row.nodes.iter().map(|id| layout.node(*id)).collect();
            let columns = bands(&members, Node::alignment_rect, horizontal);
            for pair in columns.windows(2) {
                let gap = pair[1].start - pair[0].end;
                if gap > EPSILON
                    && !on_scale(gap, &values)
                    && !interrupted(
                        &group,
                        pair[0].end,
                        pair[1].start,
                        &horizontal,
                        Some((row.start, row.end)),
                    )
                    && !layout.follows_the_window(&pair[0].nodes, &pair[1].nodes, horizontal)
                {
                    out.push(violation(
                        "spacing_on_scale",
                        format!(
                            "horizontal gap of {gap} between {} and {} is not on the scale \
                             {values:?}",
                            layout.describe_all(&pair[0].nodes),
                            layout.describe_all(&pair[1].nodes)
                        ),
                    ));
                }
            }
        }
    }
    // A tagged widget inside a tagged container (a surface or scroll
    // view): its row's leading or trailing inset is on the scale (see
    // above). Strictly on the scale: a wide inset is no flexible space
    // here, since only one of the two sides has to fit.
    let fits =
        |inset: f32| inset.abs() < EPSILON || values.iter().any(|v| (inset - v).abs() < EPSILON);
    let insets = |node: &Node, container: &Node| {
        (
            node.alignment_rect().x - container.alignment_rect().x,
            container.alignment_rect().x + container.alignment_rect().width
                - (node.alignment_rect().x + node.alignment_rect().width),
        )
    };
    // Each side's inset in every resized layout, or `None` once a frame is
    // gone from one.
    let resized_insets = |node: &Node, container: &Node| -> Vec<Option<(f32, f32)>> {
        layout
            .resized
            .iter()
            .map(|frames| {
                let (n, c) = (frames.get(&node.id)?, frames.get(&container.id)?);
                Some((n.x - c.x, c.x + c.width - (n.x + n.width)))
            })
            .collect()
    };
    for node in layout
        .nodes
        .iter()
        .filter(|n| n.visible && !n.tags.is_empty())
    {
        let container = match node.parent {
            NativeParent::SurfaceContent(c) | NativeParent::ScrollContent(c) => layout.by_id(c),
            _ => None,
        };
        let Some(container) = container.filter(|c| !c.tags.is_empty()) else {
            continue;
        };
        let (leading, trailing) = insets(node, container);
        let solid =
            |n: &Node| n.alignment_rect().width > EPSILON && n.alignment_rect().height > EPSILON;
        // The insets of `of`'s row in the container: from the leading edge
        // of the first sibling beside it to the trailing edge of the last
        // (siblings whose vertical spans overlap its own; not a backdrop
        // behind it).
        let row_insets = |of: &Node| -> (f32, f32) {
            let (b0, b1) = vertical(&of.alignment_rect());
            let (mut x0, mut x1) = (
                of.alignment_rect().x,
                of.alignment_rect().x + of.alignment_rect().width,
            );
            for n in siblings(of).into_iter().filter(|n| solid(n)) {
                let (a0, a1) = vertical(&n.alignment_rect());
                if a0 < b1 - EPSILON
                    && b0 < a1 - EPSILON
                    && !contains(&n.alignment_rect(), &of.alignment_rect())
                {
                    x0 = x0.min(n.alignment_rect().x);
                    x1 = x1.max(n.alignment_rect().x + n.alignment_rect().width);
                }
            }
            (
                x0 - container.alignment_rect().x,
                container.alignment_rect().x + container.alignment_rect().width - x1,
            )
        };
        let (row_leading, row_trailing) = row_insets(node);
        let others: Vec<&Node> = siblings(node)
            .into_iter()
            .filter(|n| solid(n) && !contains(&n.alignment_rect(), &node.alignment_rect()))
            .collect();
        // The row's edge lines up with another sibling's edge whose own row
        // inset fits: a column of a grid, a cell of a stack.
        let leading_lined_up = others.iter().any(|n| {
            (n.alignment_rect().x - container.alignment_rect().x - row_leading).abs() < EPSILON
                && fits(row_insets(n).0)
        });
        let trailing_lined_up = others.iter().any(|n| {
            (container.alignment_rect().x + container.alignment_rect().width
                - (n.alignment_rect().x + n.alignment_rect().width)
                - row_trailing)
                .abs()
                < EPSILON
                && fits(row_insets(n).1)
        });
        // Against the resized layouts' frames, so from this one's frames.
        let framed = (
            node.frame.x - container.frame.x,
            container.frame.x + container.frame.width - (node.frame.x + node.frame.width),
        );
        let moved = |side: fn((f32, f32)) -> f32| {
            resized_insets(node, container)
                .iter()
                .any(|r| r.is_none_or(|r| (side(r) - side(framed)).abs() > 0.01))
        };
        let centred = (leading - trailing).abs() < 1.0
            && others.iter().any(|n| {
                let (l, t) = row_insets(n);
                n.alignment_rect().width > node.alignment_rect().width + EPSILON
                    && (fits(l) || fits(t))
            });
        // Both sides follow the window: centred in a growing container.
        // (One side alone does whenever the widget is aligned to the other,
        // so it says nothing about the inset that is meant to fit.)
        let flexible = moved(|(l, _)| l) && moved(|(_, t)| t);
        let leading_fits = fits(row_leading) || leading_lined_up;
        let trailing_fits = fits(row_trailing) || trailing_lined_up;
        if !leading_fits && !trailing_fits && !centred && !flexible {
            out.push(violation(
                "spacing_on_scale",
                format!(
                    "{} is inset {row_leading} / {row_trailing} (its row's) in {}: neither is \
                     on the scale {values:?}",
                    layout.describe(node),
                    layout.describe(container)
                ),
            ));
        }
    }
    out
}

/// Frames merged along one axis: a run of overlapping spans.
struct Band {
    start: f32,
    end: f32,
    nodes: Vec<usize>,
}

/// Merge `nodes` into bands along the axis `span` reads of each node's
/// `rect` (its frame, or its visible edges), in order.
fn bands(
    nodes: &[&Node],
    rect: impl Fn(&Node) -> Rect,
    span: impl Fn(&Rect) -> (f32, f32),
) -> Vec<Band> {
    let mut sorted: Vec<&&Node> = nodes.iter().collect();
    sorted.sort_by(|a, b| span(&rect(a)).0.total_cmp(&span(&rect(b)).0));
    let mut out: Vec<Band> = Vec::new();
    for node in sorted {
        let (start, end) = span(&rect(node));
        match out.last_mut() {
            Some(band) if start < band.end - EPSILON => {
                band.end = band.end.max(end);
                band.nodes.push(node.index);
            }
            _ => out.push(Band {
                start,
                end,
                nodes: vec![node.index],
            }),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// window_margin

/// **`window_margin`**: in a window holding a `page.*` tag, the content
/// (every visible widget placed directly in the window, or directly in a
/// scrolling page's scroll view, which fills the window) starts exactly
/// [`Space::WindowMargin`] from the leading edge and
/// [`Space::WindowMarginBlock`] from the top, and ends at least those far
/// from the trailing and bottom ones (a scrolling page's:
/// the edges of its scrollable content, which may run past the window). It measures visible
/// edges ([`Node::alignment_rect`]): a label's frame stands out by its
/// text inset so its glyphs align with the margin.
///
/// A window filled by a split view (a `NavigationSplit`) is checked pane
/// by pane: each pane holding a `page.*` tag is a page of its own, its
/// content measured from the pane's edges (a sidebar holds no page).
pub fn window_margin(layout: &Layout) -> Vec<Violation> {
    let mut out = Vec::new();
    for window in &layout.windows {
        for region in page_regions(layout, window) {
            margin_of(layout, &region, &mut out);
        }
    }
    out
}

/// Where a page lies: a window, or one pane of a split view filling it.
struct PageRegion {
    /// What the violations name: `window 1`, `window 1 pane 1`.
    name: String,
    window: WindowId,
    /// The region, in window coordinates.
    rect: Rect,
    /// The native parent of the region's direct content.
    parent: NativeParent,
}

/// The pages of `window`: the window itself when it holds a `page.*` tag,
/// or, when a split view fills it, each of its panes that holds one.
fn page_regions(layout: &Layout, window: &WindowLayout) -> Vec<PageRegion> {
    let is_page = |n: &Node| n.tags.iter().any(|t| t.component() == "page");
    let fills = |n: &Node| {
        n.frame.x.abs() < EPSILON
            && n.frame.y.abs() < EPSILON
            && (n.frame.width - window.width).abs() < EPSILON
            && (n.frame.height - window.height).abs() < EPSILON
    };
    let split = layout.nodes.iter().find(|n| {
        n.window == window.id
            && n.top_level
            && n.visible
            && n.kind == WidgetKind::SplitView
            && fills(n)
    });
    let Some(split) = split else {
        let any_page = layout
            .nodes
            .iter()
            .any(|n| n.window == window.id && is_page(n));
        return if any_page {
            vec![PageRegion {
                name: format!("window {}", window.id.0),
                window: window.id,
                rect: Rect::new(0.0, 0.0, window.width, window.height),
                parent: NativeParent::Window(window.id),
            }]
        } else {
            Vec::new()
        };
    };
    let offsets =
        aluminium_core::protocol::split_pane_offsets_in(&split.split_panes, split.frame.width);
    let sizes = aluminium_core::protocol::split_shown_sizes(&split.split_panes, split.frame.width);
    let pane_of = |n: &Node| -> Option<u32> {
        let mut parent = n.parent;
        loop {
            match parent {
                NativeParent::SplitPane { split: s, pane } if s == split.id => return Some(pane),
                NativeParent::Window(_) => return None,
                other => parent = layout.by_id(crate::tree::container_of(other)?)?.parent,
            }
        }
    };
    (0..split.split_panes.len() as u32)
        .filter(|&pane| !split.split_panes[pane as usize].collapsed)
        .filter(|&pane| {
            layout
                .nodes
                .iter()
                .any(|n| n.window == window.id && is_page(n) && pane_of(n) == Some(pane))
        })
        .map(|pane| PageRegion {
            name: format!("window {} pane {pane}", window.id.0),
            window: window.id,
            rect: Rect::new(
                split.frame.x + offsets[pane as usize],
                split.frame.y,
                sizes[pane as usize],
                split.frame.height,
            ),
            parent: NativeParent::SplitPane {
                split: split.id,
                pane,
            },
        })
        .collect()
}

/// [`window_margin`] for one page region.
fn margin_of(layout: &Layout, region: &PageRegion, out: &mut Vec<Violation>) {
    let margin = layout.theme.space(Space::WindowMargin);
    // WS-9 Phase D: a page's top and bottom margin is its own token.
    let block = layout.theme.space(Space::WindowMarginBlock);
    let r = region.rect;
    let fills_region = |n: &Node| {
        (n.frame.x - r.x).abs() < EPSILON
            && (n.frame.y - r.y).abs() < EPSILON
            && (n.frame.width - r.width).abs() < EPSILON
            && (n.frame.height - r.height).abs() < EPSILON
    };
    let direct = |n: &Node| n.window == region.window && n.visible && n.parent == region.parent;
    // A scrolling page is a scroll view filling the region with the
    // margin inside it: its content stands in for it.
    let page_scroll: Vec<WidgetId> = layout
        .nodes
        .iter()
        .filter(|n| direct(n) && n.kind == WidgetKind::Scroll && fills_region(n))
        .map(|n| n.id)
        .collect();
    let top: Vec<&Node> = layout
        .nodes
        .iter()
        .filter(|n| n.window == region.window && n.visible)
        .filter(|n| match n.parent {
            NativeParent::ScrollContent(p) if page_scroll.contains(&p) => true,
            _ => direct(n) && !page_scroll.contains(&n.id),
        })
        .collect();
    let Some(bounds) = union(top.iter().map(|n| n.alignment_rect())) else {
        return;
    };
    let (right, bottom) = (bounds.x + bounds.width, bounds.y + bounds.height);
    // The trailing and bottom edges: the region's, or for a scrolling
    // page the scrollable content's, which the margin ends.
    let (end_x, end_y) = page_scroll.first().and_then(|id| layout.by_id(*id)).map_or(
        (r.x + r.width, r.y + r.height),
        |scroll| {
            let (w, h) = scroll.content_size.unwrap_or((0.0, 0.0));
            (
                scroll.frame.x + w.max(scroll.frame.width),
                scroll.frame.y + h.max(scroll.frame.height),
            )
        },
    );
    let checks = [
        ("leading", bounds.x - r.x, true, margin),
        ("top", bounds.y - r.y, true, block),
        ("trailing", end_x - right, false, margin),
        ("bottom", end_y - bottom, false, block),
    ];
    for (edge, inset, exact, margin) in checks {
        let ok = if exact {
            (inset - margin).abs() < EPSILON
        } else {
            inset > margin - EPSILON
        };
        if !ok {
            let want = if exact { "exactly" } else { "at least" };
            out.push(violation(
                "window_margin",
                format!(
                    "{}: the content's {edge} inset is {inset}, not {want} the \
                     window margin {margin} (content {})",
                    region.name,
                    crate::tree::frame(bounds)
                ),
            ));
        }
    }
}

fn union(frames: impl Iterator<Item = Rect>) -> Option<Rect> {
    frames.reduce(|a, b| {
        let x = a.x.min(b.x);
        let y = a.y.min(b.y);
        let r = (a.x + a.width).max(b.x + b.width);
        let bt = (a.y + a.height).max(b.y + b.height);
        Rect::new(x, y, r - x, bt - y)
    })
}

// ---------------------------------------------------------------------------
// form_columns_align

/// **`form_columns_align`**: for each form (the group of its
/// `form.label`, `form.control`, `form.row` and `form.group` tags):
///
/// * **Grouped** (it has `form.row`s, or a painted `form.group` surface,
///   the content components' grouped style): every row container insets
///   its labels from its leading edge by the same amount, and its controls
///   from its trailing edge by the same amount. A control's trailing edge
///   is its slot's: what follows the control on its line (a value, a
///   unit) ends the slot.
/// * **Stacked** (each label sits above its control): labels and controls
///   share one leading alignment edge.
/// * **Column** (labels beside controls): the labels' alignment edges
///   coincide (the trailing edge of their text under
///   [`LabelAlignment::Trailing`], the leading edge otherwise) and the
///   controls' leading alignment edges coincide.
///
/// Separate forms that share a group (every `Form` tags its parts with
/// the empty group) are told apart as [`forms`] does, and compared only
/// within themselves.
pub fn form_columns_align(layout: &Layout) -> Vec<Violation> {
    let mut out = Vec::new();
    for (form, members) in forms(layout) {
        let tagged = |name: &str| members_tagged(&members, name);
        let (labels, controls) = (tagged("form.label"), tagged("form.control"));
        // Row containers: `form.row`, or `form.card` (a grouped row that is
        // a card of its own, as Windows settings rows are).
        let mut rows = tagged("form.row");
        rows.extend(tagged("form.card"));
        if rows.is_empty() {
            // The content components' grouped style: rows sit directly on
            // a painted `form.group` surface (it is there, unpainted, in
            // the other styles too: with no background, or a transparent
            // one).
            rows = tagged("form.group")
                .into_iter()
                .filter(|g| g.background.is_some_and(|bg| layout.rgba(bg).a > 0))
                .collect();
        }
        if !rows.is_empty() {
            let mut leading = Vec::new();
            let mut trailing = Vec::new();
            for row in &rows {
                let inside = |n: &&&Node| contains(&row.frame, &n.frame);
                for label in labels.iter().filter(inside) {
                    leading.push((label.text_box().x - row.frame.x, *label));
                }
                for control in controls.iter().filter(inside) {
                    let slot = control_slot_trailing(layout, row, control);
                    trailing.push((row.frame.x + row.frame.width - slot, *control));
                }
            }
            out.extend(all_equal(
                layout,
                "form_columns_align",
                &format!("form {form:?}: the label inset from each row's leading edge"),
                &leading,
            ));
            out.extend(all_equal(
                layout,
                "form_columns_align",
                &format!("form {form:?}: the control inset from each row's trailing edge"),
                &trailing,
            ));
            continue;
        }
        let (mut sorted_labels, mut sorted_controls) = (labels.clone(), controls.clone());
        sorted_labels.sort_by(|a, b| a.frame.y.total_cmp(&b.frame.y));
        sorted_controls.sort_by(|a, b| a.frame.y.total_cmp(&b.frame.y));
        let stacked = !labels.is_empty()
            && labels.len() == controls.len()
            && sorted_labels
                .iter()
                .zip(&sorted_controls)
                .all(|(l, c)| c.frame.y >= l.frame.y + l.frame.height - EPSILON);
        if stacked {
            let edges: Vec<(f32, &Node)> = sorted_labels
                .iter()
                .map(|l| (l.alignment_rect().x, *l))
                .chain(sorted_controls.iter().map(|c| (c.alignment_rect().x, *c)))
                .collect();
            out.extend(all_equal(
                layout,
                "form_columns_align",
                &format!("form {form:?} (stacked): the labels' and controls' leading edges"),
                &edges,
            ));
            continue;
        }
        let trailing = layout.theme.idiom.label_alignment == LabelAlignment::Trailing;
        let label_edges: Vec<(f32, &Node)> = labels
            .iter()
            .map(|l| {
                let text = l.text_box();
                (
                    if trailing {
                        text.x + text.width
                    } else {
                        text.x
                    },
                    *l,
                )
            })
            .collect();
        let edge = if trailing { "trailing" } else { "leading" };
        out.extend(all_equal(
            layout,
            "form_columns_align",
            &format!("form {form:?}: the labels' {edge} text edges"),
            &label_edges,
        ));
        let control_edges: Vec<(f32, &Node)> = controls
            .iter()
            .map(|c| (c.alignment_rect().x, *c))
            .collect();
        out.extend(all_equal(
            layout,
            "form_columns_align",
            &format!("form {form:?}: the controls' leading edges"),
            &control_edges,
        ));
    }
    out
}

/// The forms on a layout: for each group of `form.*` tags, its tagged
/// nodes, split into separate forms where they can be told apart. Every
/// `Form` tags its parts with the empty group, so one page's forms share
/// it. A form's sections (`form.group` surfaces, with their
/// `form.section.*` headers and footers) are siblings in one grid, so the
/// sections of one native parent belong to one form until a sibling with
/// no `form.*` tag of the group comes between them (a heading, another
/// component), and sections side by side that do not overlap across are
/// separate forms (two specimens in a row). Each of the group's tagged
/// nodes then belongs to the form
/// whose span holds its centre; nodes outside every form's span (forms
/// tagged by hand, with no `form.group`) make one form of their own. The
/// name is the group, with `#2`, `#3`… after the first form.
pub fn forms(layout: &Layout) -> Vec<(String, Vec<&Node>)> {
    let vertical = |r: &Rect| (r.y, r.y + r.height);
    let mut out = Vec::new();
    for group in layout.groups_of("form.") {
        let in_group = |n: &Node| {
            n.tags
                .iter()
                .any(|t| t.name.starts_with("form.") && t.group == group)
        };
        let section = |n: &Node| {
            n.tags.iter().any(|t| {
                t.group == group
                    && matches!(
                        t.name.as_str(),
                        "form.group" | "form.section.header" | "form.section.footer"
                    )
            })
        };
        // Each form's span: its window and its bounds.
        let mut spans: Vec<(WindowId, Rect)> = Vec::new();
        for siblings in layout.sibling_groups(|_| true) {
            if !siblings.iter().any(|n| section(n)) {
                continue;
            }
            // The forms of the current run, side by side: a section joins
            // every form whose span it overlaps across (merging them), or
            // starts one beside them.
            let mut current: Vec<(WindowId, Rect)> = Vec::new();
            let across =
                |a: &Rect, b: &Rect| a.x < b.x + b.width - EPSILON && b.x < a.x + a.width - EPSILON;
            for band in bands(&siblings, |n| n.frame, vertical) {
                let nodes: Vec<&Node> = band.nodes.iter().map(|i| layout.node(*i)).collect();
                if !nodes.iter().any(|n| in_group(n)) {
                    spans.append(&mut current);
                    continue;
                }
                for n in nodes.into_iter().filter(|n| section(n)) {
                    let (joined, apart): (Vec<_>, Vec<_>) = current
                        .drain(..)
                        .partition(|(w, r)| *w == n.window && across(r, &n.frame));
                    let frame =
                        union(joined.iter().map(|(_, r)| *r).chain([n.frame])).unwrap_or(n.frame);
                    current = apart;
                    current.push((n.window, frame));
                }
            }
            spans.append(&mut current);
        }
        let mut split: Vec<Vec<&Node>> = vec![Vec::new(); spans.len() + 1];
        for node in layout.nodes.iter().filter(|n| n.visible && in_group(n)) {
            let (cx, cy) = (
                node.frame.x + node.frame.width / 2.0,
                node.frame.y + node.frame.height / 2.0,
            );
            let at = spans.iter().position(|(w, r)| {
                *w == node.window
                    && cx >= r.x - EPSILON
                    && cx <= r.x + r.width + EPSILON
                    && cy >= r.y - EPSILON
                    && cy <= r.y + r.height + EPSILON
            });
            split[at.unwrap_or(spans.len())].push(node);
        }
        for (n, form) in split.into_iter().filter(|f| !f.is_empty()).enumerate() {
            let name = if n == 0 {
                group.clone()
            } else {
                format!("{group}#{}", n + 1)
            };
            out.push((name, form));
        }
    }
    out
}

/// The trailing edge of a grouped row's control slot: the control's
/// alignment edge, or past it the trailing edge of whatever the app put
/// after the control on its line (a slider's "14 pt", a number's
/// "minutes", a row of swatches). Those are visible nodes in the row that
/// start at or after the control's trailing edge and overlap it
/// vertically, and are not the row's label, help or error text.
fn control_slot_trailing(layout: &Layout, row: &Node, control: &Node) -> f32 {
    let edge = control.alignment_rect();
    let end = edge.x + edge.width;
    let on_line = |n: &&Node| {
        n.visible
            && n.window == control.window
            && n.frame.width > 0.0
            && contains(&row.frame, &n.frame)
            && n.frame.x >= end - EPSILON
            && n.frame.y < control.frame.y + control.frame.height - EPSILON
            && control.frame.y < n.frame.y + n.frame.height - EPSILON
            && !n.tags.iter().any(|t| {
                matches!(
                    t.name.as_str(),
                    "form.label" | "form.help" | "form.error" | "form.control"
                )
            })
    };
    layout
        .nodes
        .iter()
        .filter(on_line)
        .map(|n| {
            let r = n.alignment_rect();
            r.x + r.width
        })
        .fold(end, f32::max)
}

/// The members carrying a tag named `name` (of any group).
fn members_tagged<'a>(members: &[&'a Node], name: &str) -> Vec<&'a Node> {
    members
        .iter()
        .copied()
        .filter(|n| n.tags.iter().any(|t| t.name == name))
        .collect()
}

fn contains(outer: &Rect, inner: &Rect) -> bool {
    inner.x >= outer.x - EPSILON
        && inner.y >= outer.y - EPSILON
        && inner.x + inner.width <= outer.x + outer.width + EPSILON
        && inner.y + inner.height <= outer.y + outer.height + EPSILON
}

/// A violation unless every value equals the first.
fn all_equal(
    layout: &Layout,
    assertion: &'static str,
    what: &str,
    values: &[(f32, &Node)],
) -> Option<Violation> {
    let (first, _) = values.first()?;
    if values.iter().all(|(v, _)| (v - first).abs() < EPSILON) {
        return None;
    }
    let listed: Vec<String> = values
        .iter()
        .map(|(v, n)| format!("{} at {v}", layout.describe(n)))
        .collect();
    Some(violation(
        assertion,
        format!("{what} differ: {}", listed.join(", ")),
    ))
}

// ---------------------------------------------------------------------------
// leading_edges_align

/// **`leading_edges_align`**: the `vstack.item`s of each group share a
/// leading alignment edge (the frame less the kind's
/// `ControlMetrics::alignment_insets`): the ragged edge of review finding
/// B7.
pub fn leading_edges_align(layout: &Layout) -> Vec<Violation> {
    let mut out = Vec::new();
    for group in layout.groups_of("vstack.") {
        let items = layout.tagged("vstack.item", &group);
        let edges: Vec<(f32, &Node)> = items.iter().map(|n| (n.alignment_rect().x, *n)).collect();
        out.extend(all_equal(
            layout,
            "leading_edges_align",
            &format!("stack {group:?}: the leading edges"),
            &edges,
        ));
    }
    out
}

// ---------------------------------------------------------------------------
// no_clipped_text

/// **`no_clipped_text`**: no widget's measured text exceeds the room its
/// frame leaves for text (the frame less the kind's chrome). Wrapping text
/// is measured at that width and must fit its height, and since it breaks
/// between words, never inside one, each word must fit the width on its
/// own (however tall the frame); other text must fit both. Text the app
/// asked to truncate is exempt.
pub fn no_clipped_text(layout: &Layout) -> Vec<Violation> {
    let mut out = Vec::new();
    for node in layout.nodes.iter().filter(|n| n.visible && n.has_text()) {
        if node.truncates {
            continue;
        }
        let room = node.text_room();
        if node.wrap {
            let widest = node
                .text
                .split_whitespace()
                .map(|word| (word, measure(node.platform, word, &node.font, None).width))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((word, width)) = widest.filter(|(_, w)| *w > room.0 + EPSILON) {
                out.push(violation(
                    "no_clipped_text",
                    format!(
                        "{}: the word {word:?} needs {width} but the wrapped frame leaves {}",
                        layout.describe(node),
                        room.0
                    ),
                ));
                continue;
            }
        }
        let measured = node.measure(if node.wrap { Some(room.0) } else { None });
        let over_w = !node.wrap && measured.width > room.0 + EPSILON;
        let over_h = measured.height > room.1 + EPSILON;
        if over_w || over_h {
            out.push(violation(
                "no_clipped_text",
                format!(
                    "{}: its text needs {}x{} but the frame leaves {}x{}",
                    layout.describe(node),
                    measured.width,
                    measured.height,
                    room.0,
                    room.1
                ),
            ));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// hit_targets

/// **`hit_targets`**: every visible interactive widget is large enough to
/// hit. A push button, field or other control is at least the theme's
/// `min_hit_target` in both dimensions (the platform's control height:
/// 34 on GNOME, 32 under Fluent, 20 on macOS). An indicator control (a
/// check box, radio group or switch) is held to WCAG 2.5.8 instead, as the
/// platforms draw them below their button height (GTK: a 26 pt check row,
/// a 46 × 26 switch; AppKit: a 19 pt check row): at least
/// [`WCAG_TARGET`] in both dimensions, or, under WCAG's spacing exception,
/// a circle of that diameter at its centre meets no other target's frame
/// nor another undersized indicator's circle. Where a platform wants a
/// larger target the row gives it (an Adwaita action row is 50 pt), and
/// the row is checked as the row. A segmented control's segments are as high
/// as their track, which takes the presses beside them; in a `Small` one,
/// which the author asked for, both sides are held to the theme's small
/// control height where that is WCAG's target (24 on Windows and GNOME).
/// `Small` is known by its height: the theme's, or what its text needs.
pub fn hit_targets(layout: &Layout) -> Vec<Violation> {
    let min = layout.theme.layout.min_hit_target;
    let targets: Vec<&Node> = layout
        .nodes
        .iter()
        .filter(|n| n.visible && n.interactive)
        .collect();
    let indicator = |n: &Node| {
        matches!(
            n.kind,
            WidgetKind::Checkbox | WidgetKind::RadioGroup | WidgetKind::Switch
        )
    };
    let track = |n: &Node| match n.parent {
        _ if n.is_track() => Some(n.frame),
        NativeParent::SurfaceContent(id) => layout
            .by_id(id)
            .filter(|t| t.is_track() && n.clickable)
            .map(|t| t.frame),
        _ => None,
    };
    // The author asked for `Small`: exactly as high as the theme's small
    // control or, where that is more, as its text with the padding round it.
    // Held to the former, no less; any other height is held to the
    // platform's minimum.
    let theme = &layout.theme;
    let small = theme.metrics.control_height_small;
    let padding = |insets: Option<Insets>| {
        insets.map_or(0.0, |insets| {
            let insets = insets.resolve(theme);
            insets.top + insets.bottom
        })
    };
    let around = padding(theme.components.segment.rest.padding)
        + padding(theme.components.segmented.rest.padding);
    let is_small = |track: Rect, window| {
        let text = layout
            .nodes
            .iter()
            .filter(|l| l.kind == WidgetKind::Label && l.window == window && l.visible)
            .filter(|l| {
                let (x, y) = (
                    l.frame.x + l.frame.width / 2.0,
                    l.frame.y + l.frame.height / 2.0,
                );
                (track.x..track.x + track.width).contains(&x)
                    && (track.y..track.y + track.height).contains(&y)
            })
            .fold(0.0, |high: f32, l| high.max(l.frame.height));
        (track.height - small.max(text + around)).abs() <= EPSILON
    };
    let least = |n: &Node| match track(n) {
        Some(t) if small >= WCAG_TARGET && is_small(t, n.window) => small.min(min),
        _ => min,
    };
    // Two targets alone in a surface, one right behind the other, are one:
    // a colour's gap from the next belongs to the swatch, whose own box is
    // where its focus ring lies.
    // A segmented control's track takes the presses above and below its
    // segments for them, so each is as high as the track.
    let hit = |n: &Node| {
        if let Some(track) = track(n) {
            return Rect {
                y: track.y,
                height: track.height,
                ..n.frame
            };
        }
        let beside = targets
            .iter()
            .filter(|o| o.parent == n.parent && o.window == n.window && o.id != n.id);
        match (n.parent, &beside.collect::<Vec<_>>()[..]) {
            (NativeParent::SurfaceContent(_), [o])
                if o.clickable
                    && o.frame.x <= n.frame.x
                    && o.frame.y <= n.frame.y
                    && o.frame.x + o.frame.width >= n.frame.x + n.frame.width
                    && o.frame.y + o.frame.height >= n.frame.y + n.frame.height =>
            {
                o.frame
            }
            _ => n.frame,
        }
    };
    let undersized =
        |n: &Node| n.frame.width < WCAG_TARGET - EPSILON || n.frame.height < WCAG_TARGET - EPSILON;
    let centre = |n: &Node| {
        (
            n.frame.x + n.frame.width / 2.0,
            n.frame.y + n.frame.height / 2.0,
        )
    };
    let radius = WCAG_TARGET / 2.0;
    // Whether `n`'s circle is clear of every other target.
    let spaced = |n: &Node| {
        let (cx, cy) = centre(n);
        targets
            .iter()
            .filter(|o| o.id != n.id && o.window == n.window)
            .all(|o| {
                let f = o.frame;
                let dx = cx - cx.clamp(f.x, f.x + f.width);
                let dy = cy - cy.clamp(f.y, f.y + f.height);
                let clear_of_frame = dx * dx + dy * dy >= radius * radius - EPSILON;
                let clear_of_circle = !(indicator(o) && undersized(o)) || {
                    let (ox, oy) = centre(o);
                    (cx - ox).hypot(cy - oy) >= WCAG_TARGET - EPSILON
                };
                clear_of_frame && clear_of_circle
            })
    };
    targets
        .iter()
        .filter(|n| {
            if indicator(n) {
                undersized(n) && !spaced(n)
            } else {
                let (hit, min) = (hit(n), least(n));
                hit.width < min - EPSILON || hit.height < min - EPSILON
            }
        })
        .map(|n| {
            let message = if indicator(n) {
                format!(
                    "{} is {}x{}, below WCAG 2.5.8's {WCAG_TARGET} pt target, and too close \
                     to another target for its spacing exception",
                    layout.describe(n),
                    n.frame.width,
                    n.frame.height
                )
            } else {
                let (hit, min) = (hit(n), least(n));
                format!(
                    "{} is {}x{}, below the minimum hit target {min}",
                    layout.describe(n),
                    hit.width,
                    hit.height
                )
            };
            violation("hit_targets", message)
        })
        .collect()
}

/// WCAG 2.5.8 (Target Size, Minimum): 24 CSS pixels, a point here.
pub const WCAG_TARGET: f32 = 24.0;

// ---------------------------------------------------------------------------
// pixel_grid

/// **`pixel_grid`**: every visible frame edge is on a device pixel at the
/// window's scale. Mount at each of [`PIXEL_GRID_SCALES`] to cover them. A
/// hidden widget (or one in a hidden container) draws nothing, and the core
/// leaves its last frame unsnapped, so it is not checked.
pub fn pixel_grid(layout: &Layout) -> Vec<Violation> {
    let mut out = Vec::new();
    for node in layout.nodes.iter().filter(|n| n.visible) {
        let scale = layout.window(node.window).map_or(1.0, |w| w.scale);
        let f = node.frame;
        let edges = [
            ("x", f.x),
            ("y", f.y),
            ("right", f.x + f.width),
            ("bottom", f.y + f.height),
        ];
        for (edge, value) in edges {
            let device = value * scale;
            if (device - device.round()).abs() > 0.02 {
                out.push(violation(
                    "pixel_grid",
                    format!(
                        "{}: its {edge} edge {value} is {device} device pixels at {scale}x",
                        layout.describe(node)
                    ),
                ));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// button_order

/// **`button_order`**: in each dialog (the group of its `dialog.button`
/// tags), a default button exists and sits where the idiom puts it (the
/// trailing end under [`ButtonOrder::DefaultTrailing`], the leading end
/// under [`ButtonOrder::DefaultLeading`]); a cancel button exists, so
/// Escape has something to activate, and sits on the side of the default
/// button the idiom expects; and no destructive button is in the default
/// position.
pub fn button_order(layout: &Layout) -> Vec<Violation> {
    let order = layout.theme.idiom.button_order;
    let mut out = Vec::new();
    for dialog in layout.groups_of("dialog.") {
        let mut buttons = layout.tagged("dialog.button", &dialog);
        buttons.sort_by(|a, b| a.frame.x.total_cmp(&b.frame.x));
        let fail =
            |message: String| violation("button_order", format!("dialog {dialog:?}: {message}"));
        let Some(position) = (match order {
            ButtonOrder::DefaultLeading => buttons.first(),
            _ => buttons.last(),
        }) else {
            continue;
        };
        let default = buttons
            .iter()
            .position(|b| b.button_role == ButtonRole::Default);
        let cancel = buttons
            .iter()
            .position(|b| b.button_role == ButtonRole::Cancel);
        match default {
            None => out.push(fail("no button has the Default role".into())),
            Some(i) if buttons[i].index != position.index => out.push(fail(format!(
                "the default button {} is not at the {} end ({order:?})",
                layout.describe(buttons[i]),
                if order == ButtonOrder::DefaultLeading {
                    "leading"
                } else {
                    "trailing"
                }
            ))),
            Some(_) => {}
        }
        if position.button_role == ButtonRole::Destructive {
            out.push(fail(format!(
                "the destructive button {} is in the default position",
                layout.describe(position)
            )));
        }
        match (cancel, default) {
            (None, _) => out.push(fail(
                "no button has the Cancel role, so Escape activates nothing".into(),
            )),
            (Some(c), Some(d)) => {
                let wrong_side = match order {
                    ButtonOrder::DefaultLeading => c < d,
                    _ => c > d,
                };
                if wrong_side {
                    out.push(fail(format!(
                        "the cancel button {} is on the wrong side of the default button ({order:?})",
                        layout.describe(buttons[c])
                    )));
                }
            }
            _ => {}
        }
    }
    out
}

// ---------------------------------------------------------------------------
// contrast

/// The minimum contrast for text: 4.5:1, or 3:1 for large text (18pt, or
/// 14pt bold), as WCAG 2 AA sets it.
pub fn minimum_contrast(font: &TextStyle) -> f64 {
    if font.size >= 18.0 || (font.is_bold() && font.size >= 14.0) {
        3.0
    } else {
        4.5
    }
}

/// **`contrast`** in a layout: every visible enabled label's text colour
/// (the theme's `Label` when it sets none) against what is behind it (the
/// nearest surface background, else the window background) meets
/// [`minimum_contrast`], in the layout's appearance.
pub fn contrast_in_layout(layout: &Layout) -> Vec<Violation> {
    let mut out = Vec::new();
    for node in &layout.nodes {
        if !node.visible || !node.enabled || node.kind != WidgetKind::Label || node.text.is_empty()
        {
            continue;
        }
        let fg = layout.text_color(node);
        let bg = layout.background_behind(node);
        let ratio = contrast_ratio(fg, bg);
        let min = minimum_contrast(&node.font);
        if ratio + 1e-9 < min {
            out.push(violation(
                "contrast",
                format!(
                    "{}: text {fg:?} on {bg:?} is {ratio:.2}:1, below {min}:1 ({:?})",
                    layout.describe(node),
                    layout.appearance
                ),
            ));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// baselines_align

/// **`baselines_align`**: in each form, a label and the control beside it
/// (a `form.control` of the same group whose vertical span overlaps the
/// label's and which starts at or after the label's end) share a first
/// baseline within one device pixel at the window's scale. Baselines are
/// [`Node::first_baseline`]: a native readback where the backend reports
/// one, else what the control draws by its metrics. A stacked label (above
/// its control) and a control that draws no text (a switch, a slider) have
/// nothing to share, so are not compared. Separate forms are told apart
/// as [`forms`] does.
pub fn baselines_align(layout: &Layout) -> Vec<Violation> {
    let mut out = Vec::new();
    for (form, members) in forms(layout) {
        let controls = members_tagged(&members, "form.control");
        for label in members_tagged(&members, "form.label") {
            let Some(label_baseline) = label.first_baseline() else {
                continue;
            };
            let overlaps = |c: &&&Node| {
                c.frame.y < label.frame.y + label.frame.height - EPSILON
                    && label.frame.y < c.frame.y + c.frame.height - EPSILON
                    && c.frame.x >= label.frame.x + label.frame.width - EPSILON
            };
            let Some(control) = controls
                .iter()
                .filter(overlaps)
                .min_by(|a, b| a.frame.x.total_cmp(&b.frame.x))
            else {
                continue;
            };
            let Some(control_baseline) = control.first_baseline() else {
                continue;
            };
            let scale = layout.window(label.window).map_or(1.0, |w| w.scale);
            let pixel = 1.0 / scale;
            let apart = (label_baseline - control_baseline).abs();
            if apart > pixel + EPSILON {
                out.push(violation(
                    "baselines_align",
                    format!(
                        "form {form:?}: {} has its first baseline at {label_baseline}, {apart} \
                         from {} at {control_baseline} (more than one device pixel, {pixel})",
                        layout.describe(label),
                        layout.describe(control)
                    ),
                ));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// metric_matches_platform

/// What a platform's own containers and controls produce, which
/// [`metric_matches_platform`] holds a layout to.
///
/// Headless it is what the platform's preset declares
/// ([`PlatformReference::of`]): its [`LayoutMetrics`] table
/// (`DESIGN_SYSTEM.md` §6.1) and its theme's regular control height. A
/// native harness that can measure the platform's own containers
/// (`NSStackView`'s default spacing, a `GtkBox`'s, a native text field's
/// fitting height) builds one from those readbacks instead and passes it
/// with [`MountOptions::reference`]; no backend reports them yet (their
/// Phase D).
#[derive(Clone, PartialEq, Debug)]
pub struct PlatformReference {
    /// Where the values come from, for messages.
    pub source: String,
    pub layout: LayoutMetrics,
    /// The height of a regular push button or text field.
    pub control_height: f32,
}

impl PlatformReference {
    /// The values `preset` declares: [`Preset::layout_metrics`] and its
    /// theme's `control_height_regular`.
    pub fn of(preset: Preset) -> Self {
        Self {
            source: format!("the {preset} preset's declared values"),
            layout: preset.layout_metrics(),
            control_height: preset.theme().metrics.control_height_regular,
        }
    }

    /// The reference value of a metric probe (`metric.<name>`): a
    /// [`Space`] by its `LayoutMetrics` field name (`control`, `related`,
    /// `group`, `section_header`, `button`, `window_margin`,
    /// `row_inset_horizontal`, `row_inset_vertical`), or `control_height`.
    pub fn value(&self, name: &str) -> Option<f32> {
        let l = &self.layout;
        Some(match name {
            "window_margin" => l.window_margin,
            "control" => l.control,
            "related" => l.related,
            "group" => l.group,
            "section_header" => l.section_header,
            "button" => l.button,
            "row_inset_horizontal" => l.row_inset_horizontal,
            "row_inset_vertical" => l.row_inset_vertical,
            "control_height" => self.control_height,
            _ => return None,
        })
    }
}

/// The `LayoutMetrics` fields [`metric_matches_platform`] compares, by
/// name.
const LAYOUT_FIELDS: [&str; 8] = [
    "window_margin",
    "control",
    "related",
    "group",
    "section_header",
    "button",
    "row_inset_horizontal",
    "row_inset_vertical",
];

/// A criterion an assertion could not judge on this layout: reported, never
/// passed silently (see [`pending_criteria`]).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pending {
    /// The assertion and the part of it left unjudged.
    pub criterion: &'static str,
    /// Why, and who owns what would close it.
    pub reason: String,
}

impl std::fmt::Display for Pending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "pending {}: {}", self.criterion, self.reason)
    }
}

/// The criterion name of [`metric_matches_platform`]'s reported-table
/// comparison when it is [`Pending`].
pub const REPORTED_TABLE: &str = "metric_matches_platform (reported table)";

/// What [`check_layout`] could not judge on `layout`. Today: the reported
/// half of [`metric_matches_platform`] when the shadow laid out with the
/// core's defaults ([`Controls::CoreDefault`], a native driver in
/// heuristic mode) and the driver's core is not on the preset platform's
/// own table ([`Layout::installed`]: a test driver that keeps the core's
/// defaults, or a driver that does not report its table). A suite prints
/// these beside its pass/fail count, so the gap stays visible.
pub fn pending_criteria(layout: &Layout) -> Vec<Pending> {
    let mut out = Vec::new();
    if layout.metrics.controls != Controls::Preset && installed_table(layout).is_none() {
        let reason = match &layout.installed {
            Some((platform, _)) => format!(
                "the driver's core lays out with a {platform:?} PlatformMetrics table (the \
                 core's defaults, which a test driver in heuristic mode keeps), not the \
                 backend's own, so the backend's table is not compared with {}",
                layout.reference.source
            ),
            None => format!(
                "the driver does not report the PlatformMetrics table its core lays out with \
                 (TestDriverExt::installed_metrics), so it is not compared with {}",
                layout.reference.source
            ),
        };
        out.push(Pending {
            criterion: REPORTED_TABLE,
            reason,
        });
    }
    out
}

/// The table [`metric_matches_platform`] compares with the reference when
/// the layout was not laid out with the preset's: the one the driver's
/// core lays out with ([`Layout::installed`]), if it is the preset's
/// platform's (a core still on the defaults reports another).
fn installed_table(layout: &Layout) -> Option<LayoutMetrics> {
    let platform = match layout.preset {
        Preset::MacOS => Platform::MacOS,
        Preset::Windows => Platform::Windows,
        Preset::Gnome => Platform::Linux,
    };
    layout
        .installed
        .filter(|(p, _)| *p == platform)
        .map(|(_, table)| table)
}

/// **`metric_matches_platform`**: the layout metrics in use are the
/// platform's.
///
/// * **Reported.** The backend's table equals the
///   [`PlatformReference`]'s, field by field. That is the metrics laid out
///   with (`PlatformMetrics::layout_metrics`). When those are the core's
///   defaults ([`Controls::CoreDefault`], a native driver in heuristic
///   mode), it is the table the driver's core lays out with
///   ([`Layout::installed`], `UiCore::metrics`), if that is the preset
///   platform's. A core still on the defaults reports macOS whatever the
///   host, which says nothing about the platform. That case is not a pass:
///   [`pending_criteria`] reports it as [`REPORTED_TABLE`].
/// * **Produced.** Each metric probe produces the reference value: the
///   gaps between consecutive `metric.<space>:g` siblings (along the axis
///   they are stacked on) equal that space, and each `metric.control_height`
///   frame is the reference control height. A probe is a container left at
///   its defaults (a `VStack`'s gap is `Space::Control`), so this measures
///   what the container produces, in the layout as laid out (natively:
///   read back).
pub fn metric_matches_platform(layout: &Layout) -> Vec<Violation> {
    let mut out = Vec::new();
    let reference = &layout.reference;
    let reported = if layout.metrics.controls == Controls::Preset {
        Some(aluminium_core::metrics::PlatformMetrics::layout_metrics(
            &layout.metrics,
        ))
    } else {
        installed_table(layout)
    };
    if let Some(reported) = reported {
        let reported = PlatformReference {
            source: String::new(),
            layout: reported,
            control_height: reference.control_height,
        };
        for name in LAYOUT_FIELDS {
            let (have, want) = (reported.value(name), reference.value(name));
            if let (Some(have), Some(want)) = (have, want) {
                if (have - want).abs() > EPSILON {
                    out.push(violation(
                        "metric_matches_platform",
                        format!(
                            "the backend reports {name} = {have}, but {} is {want}",
                            reference.source
                        ),
                    ));
                }
            }
        }
    }
    let mut probes: Vec<(String, String)> = layout
        .nodes
        .iter()
        .flat_map(|n| n.tags.iter())
        .filter(|t| t.component() == "metric")
        .map(|t| (t.name.clone(), t.group.clone()))
        .collect();
    probes.sort();
    probes.dedup();
    for (name, group) in probes {
        let metric = name.trim_start_matches("metric.");
        let Some(want) = reference.value(metric) else {
            out.push(violation(
                "metric_matches_platform",
                format!("{name}:{group}: no such metric"),
            ));
            continue;
        };
        let nodes = layout.tagged(&name, &group);
        if metric == "control_height" {
            for node in nodes {
                if (node.frame.height - want).abs() > EPSILON {
                    out.push(violation(
                        "metric_matches_platform",
                        format!(
                            "{} is {} tall, but {} gives a control {want} tall",
                            layout.describe(node),
                            node.frame.height,
                            reference.source
                        ),
                    ));
                }
            }
            continue;
        }
        for pair in nodes.windows(2) {
            let (a, b) = (&pair[0].frame, &pair[1].frame);
            let vertical = b.y >= a.y + a.height - EPSILON;
            let gap = if vertical {
                b.y - (a.y + a.height)
            } else {
                b.x - (a.x + a.width)
            };
            if (gap - want).abs() > EPSILON {
                out.push(violation(
                    "metric_matches_platform",
                    format!(
                        "the {} gap between {} and {} is {gap}, but {} gives {metric} = {want}",
                        if vertical { "vertical" } else { "horizontal" },
                        layout.describe(pair[0]),
                        layout.describe(pair[1]),
                        reference.source
                    ),
                ));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// command_reachability

/// A command the app declares: what [`command_reachability`] needs to find
/// on screen. Until a command type exists in the core (WS-10 Phase B), an
/// app or scene lists its commands with [`MountOptions::commands`] and the
/// check matches them, by title or standard role, against the menu items
/// and toolbar items the core sent.
#[derive(Clone, PartialEq, Debug)]
pub struct Command {
    /// The title a menu or toolbar item shows for it.
    pub title: String,
    /// The standard role that performs it, which matches a role item
    /// whatever its (localized) title.
    pub role: Option<MenuRole>,
    /// Its keyboard shortcut, which must then be bound.
    pub shortcut: Option<Shortcut>,
}

impl Command {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            role: None,
            shortcut: None,
        }
    }

    /// The command a standard role performs (Copy, Close Window, ...).
    pub fn role(role: MenuRole) -> Self {
        Self {
            title: role.title().to_string(),
            role: Some(role),
            shortcut: role.shortcut(),
        }
    }

    pub fn shortcut(mut self, shortcut: Shortcut) -> Self {
        self.shortcut = Some(shortcut);
        self
    }

    fn matches_item(&self, item: &NativeMenuItem) -> bool {
        match (self.role, item.role) {
            (Some(want), Some(have)) => want == have,
            _ => item.title == self.title,
        }
    }
}

/// **`command_reachability`**: every declared command
/// ([`Layout::commands`]) is reachable on the layout's idiom through a
/// toolbar, a menu or a context menu.
///
/// * The menu bar the core sent counts on every idiom: the global menu bar
///   on macOS, the window's menu or command bar on Windows, the primary
///   menu on GNOME ([`MenuPlacement`](aluminium_core::theme::MenuPlacement)).
///   An item whose role exists only on macOS
///   ([`MenuRole::is_macos_only`]) counts only under the macOS idiom:
///   other backends leave it out.
/// * A toolbar button (or search field) titled like the command counts on
///   every idiom: a backend without native toolbars gets it composed.
/// * A context menu item counts on every idiom.
/// * A keyboard shortcut alone does not: it is invisible. A command that
///   declares one must also have it bound, by a menu item showing it or a
///   control's key equivalent.
///
/// Built over the protocol's menus and toolbars until WS-10 Phase B's
/// command type lands; then commands come from the app and this check
/// reads them instead of [`MountOptions::commands`].
pub fn command_reachability(layout: &Layout) -> Vec<Violation> {
    let idiom = layout.theme.idiom.platform;
    let mut out = Vec::new();
    let shown_here = |item: &NativeMenuItem| {
        idiom == Platform::MacOS || !item.role.is_some_and(MenuRole::is_macos_only)
    };
    let menu_items: Vec<&NativeMenuItem> = layout
        .menu_bar
        .iter()
        .flat_map(|m| m.items())
        .filter(|i| shown_here(i))
        .collect();
    let context_items: Vec<&NativeMenuItem> = layout
        .context_menus
        .iter()
        .flat_map(|(_, m)| m.items())
        .collect();
    for command in &layout.commands {
        let in_menu = menu_items.iter().any(|i| command.matches_item(i));
        let in_context = context_items.iter().any(|i| command.matches_item(i));
        let in_toolbar = layout.toolbars.iter().any(|(_, t)| {
            t.items.iter().any(|i| {
                matches!(
                    i.kind,
                    ToolbarItemKind::Button | ToolbarItemKind::Search { .. }
                ) && i.title == command.title
            })
        });
        if !(in_menu || in_context || in_toolbar) {
            let hidden_role = layout
                .menu_bar
                .iter()
                .flat_map(|m| m.items())
                .any(|i| command.matches_item(i));
            out.push(violation(
                "command_reachability",
                format!(
                    "the command {:?} is in no menu, toolbar or context menu on the {} idiom{}",
                    command.title,
                    layout.preset,
                    if hidden_role {
                        " (its only item has a macOS-only role, which this platform leaves out)"
                    } else if command.shortcut.is_some() {
                        " (only its shortcut reaches it)"
                    } else {
                        ""
                    }
                ),
            ));
        }
        if let Some(shortcut) = command.shortcut {
            // As the layout's (headless, macOS-keyboard) core sends it: a
            // role's own shortcut is the role's there; one the app wrote
            // (`Shortcut::primary`) is translated from the host's
            // convention.
            let keyboard = Platform::MacOS;
            let shortcut = match command.role {
                Some(role) if command.shortcut == role.shortcut() => {
                    match role.shortcut_for(keyboard) {
                        Some(s) => s,
                        None => continue,
                    }
                }
                _ => shortcut.for_platform(Platform::current(), keyboard),
            };
            let bound = menu_items
                .iter()
                .chain(&context_items)
                .any(|i| command.matches_item(i) && i.shortcut == Some(shortcut))
                || layout.nodes.iter().any(|n| {
                    n.visible && n.key_equivalent == Some(shortcut) && n.text == command.title
                });
            if !bound {
                // Another control holding the shortcut does not bind it to
                // this command: name it, since that is the likelier slip.
                let holder = layout
                    .nodes
                    .iter()
                    .find(|n| n.visible && n.key_equivalent == Some(shortcut));
                out.push(violation(
                    "command_reachability",
                    format!(
                        "the command {:?} declares the shortcut {shortcut:?}, but no menu item \
                         for it shows it and no control binds it{}",
                        command.title,
                        holder
                            .map(|n| format!(" ({} holds it)", layout.describe(n)))
                            .unwrap_or_default()
                    ),
                ));
            }
        }
    }
    out
}

/// Measure `text` with the headless heuristic for `platform` (what
/// [`mount`] lays out with).
pub(crate) fn measure(
    platform: aluminium_core::Platform,
    text: &str,
    font: &TextStyle,
    max_width: Option<f32>,
) -> aluminium_core::Size {
    HeuristicMeasurer::for_platform(platform).measure(text, font, max_width)
}

/// The window of a node, for messages.
pub(crate) fn window_name(id: WindowId) -> String {
    format!("window {}", id.0)
}

pub(crate) fn align_offset(align: TextAlign, room: f32, text: f32) -> f32 {
    match align {
        TextAlign::Center => (room - text) / 2.0,
        TextAlign::End => room - text,
        _ => 0.0,
    }
}
