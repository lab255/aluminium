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
//!
//! [`no_clipped_text`], [`hit_targets`], [`pixel_grid`] and
//! [`contrast_in_layout`] check every widget, tagged or not.
//! [`theme_contrast`] checks the built-in themes' token pairs.
//!
//! `baselines_align` and `metric_matches_platform` need readbacks from the
//! backends' Phase D, and `command_reachability` needs WS-10 Phase B's
//! commands; they arrive with WS-7 Phase D.

mod contrast;
mod model;
pub mod scenes;

pub use contrast::{
    contrast_ratio, relative_luminance, theme_contrast, theme_contrast_with, ContrastPair,
};
pub use model::{mount, mount_with, Layout, MountOptions, Node, PresetMetrics, WindowLayout};

use aluminium_core::theme::{ButtonOrder, Idiom, LabelAlignment, LayoutMetrics, Space, Theme};
use aluminium_core::{
    ButtonRole, NativeParent, Rect, TextAlign, TextStyle, WidgetId, WidgetKind, WindowId,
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

/// Every assertion of this phase that runs on one layout, in order:
/// spacing, margin, form columns, leading edges, clipped text, hit
/// targets, button order and contrast. [`pixel_grid`] and the 200% text
/// check need their own mounts (see [`check_scene`]).
pub fn check_layout(layout: &Layout) -> Vec<Violation> {
    let mut all = Vec::new();
    all.extend(spacing_on_scale(layout));
    all.extend(window_margin(layout));
    all.extend(form_columns_align(layout));
    all.extend(leading_edges_align(layout));
    all.extend(no_clipped_text(layout));
    all.extend(hit_targets(layout));
    all.extend(button_order(layout));
    all.extend(contrast_in_layout(layout));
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
    let base = MountOptions::new(preset, size);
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
/// value of the theme's spacing ([`on_scale_values`]).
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
pub fn spacing_on_scale(layout: &Layout) -> Vec<Violation> {
    let values = on_scale_values(&layout.theme);
    let vertical = |r: &Rect| (r.y, r.y + r.height);
    let horizontal = |r: &Rect| (r.x, r.x + r.width);
    let mut out = Vec::new();
    for group in layout.sibling_groups(|n| !n.tags.is_empty()) {
        let rows = bands(&group, vertical);
        for pair in rows.windows(2) {
            let gap = pair[1].start - pair[0].end;
            if gap > EPSILON
                && !on_scale(gap, &values)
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
            let columns = bands(&members, horizontal);
            for pair in columns.windows(2) {
                let gap = pair[1].start - pair[0].end;
                if gap > EPSILON
                    && !on_scale(gap, &values)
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
    // view): its leading or its trailing inset is on the scale.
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
        let leading = node.frame.x - container.frame.x;
        let trailing =
            container.frame.x + container.frame.width - (node.frame.x + node.frame.width);
        // Strictly on the scale: a wide inset is no flexible space here,
        // since only one of the two sides has to fit.
        let fits = |inset: f32| {
            inset.abs() < EPSILON || values.iter().any(|v| (inset - v).abs() < EPSILON)
        };
        if !fits(leading) && !fits(trailing) {
            out.push(violation(
                "spacing_on_scale",
                format!(
                    "{} is inset {leading} / {trailing} in {}: neither is on the scale {values:?}",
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

/// Merge `nodes` into bands along the axis `span` reads, in order.
fn bands(nodes: &[&Node], span: impl Fn(&Rect) -> (f32, f32)) -> Vec<Band> {
    let mut sorted: Vec<&&Node> = nodes.iter().collect();
    sorted.sort_by(|a, b| span(&a.frame).0.total_cmp(&span(&b.frame).0));
    let mut out: Vec<Band> = Vec::new();
    for node in sorted {
        let (start, end) = span(&node.frame);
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
/// [`Space::WindowMargin`] from the leading and top edges and ends at
/// least that far from the trailing and bottom ones (a scrolling page's:
/// the edges of its scrollable content, which may run past the window). It measures visible
/// edges ([`Node::alignment_rect`]): a label's frame stands out by its
/// text inset so its glyphs align with the margin.
pub fn window_margin(layout: &Layout) -> Vec<Violation> {
    let margin = layout.theme.space(Space::WindowMargin);
    let mut out = Vec::new();
    for window in &layout.windows {
        let is_page = layout
            .nodes
            .iter()
            .any(|n| n.window == window.id && n.tags.iter().any(|t| t.component() == "page"));
        if !is_page {
            continue;
        }
        let fills_window = |n: &Node| {
            n.frame.x.abs() < EPSILON
                && n.frame.y.abs() < EPSILON
                && (n.frame.width - window.width).abs() < EPSILON
                && (n.frame.height - window.height).abs() < EPSILON
        };
        // A scrolling page is a scroll view filling the window with the
        // margin inside it: its content stands in for it.
        let page_scroll: Vec<WidgetId> = layout
            .nodes
            .iter()
            .filter(|n| n.window == window.id && n.top_level && n.visible)
            .filter(|n| n.kind == WidgetKind::Scroll && fills_window(n))
            .map(|n| n.id)
            .collect();
        let top: Vec<&Node> = layout
            .nodes
            .iter()
            .filter(|n| n.window == window.id && n.visible)
            .filter(|n| match n.parent {
                NativeParent::Window(_) => !page_scroll.contains(&n.id),
                NativeParent::ScrollContent(p) => page_scroll.contains(&p),
                _ => false,
            })
            .collect();
        let Some(bounds) = union(top.iter().map(|n| n.alignment_rect())) else {
            continue;
        };
        let (right, bottom) = (bounds.x + bounds.width, bounds.y + bounds.height);
        // The trailing and bottom edges: the window's, or for a scrolling
        // page the scrollable content's, which the margin ends.
        let (width, height) = page_scroll.first().and_then(|id| layout.by_id(*id)).map_or(
            (window.width, window.height),
            |scroll| {
                let (w, h) = scroll.content_size.unwrap_or((0.0, 0.0));
                (
                    scroll.frame.x + w.max(scroll.frame.width),
                    scroll.frame.y + h.max(scroll.frame.height),
                )
            },
        );
        let checks = [
            ("leading", bounds.x, true),
            ("top", bounds.y, true),
            ("trailing", width - right, false),
            ("bottom", height - bottom, false),
        ];
        for (edge, inset, exact) in checks {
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
                        "window {}: the content's {edge} inset is {inset}, not {want} the \
                         window margin {margin} (content {})",
                        window.id.0,
                        crate::tree::frame(bounds)
                    ),
                ));
            }
        }
    }
    out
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
///   from its trailing edge by the same amount.
/// * **Stacked** (each label sits above its control): labels and controls
///   share one leading alignment edge.
/// * **Column** (labels beside controls): the labels' alignment edges
///   coincide (the trailing edge of their text under
///   [`LabelAlignment::Trailing`], the leading edge otherwise) and the
///   controls' leading alignment edges coincide.
pub fn form_columns_align(layout: &Layout) -> Vec<Violation> {
    let mut out = Vec::new();
    for form in layout.groups_of("form.") {
        let tagged = |name: &str| layout.tagged(name, &form);
        let (labels, controls) = (tagged("form.label"), tagged("form.control"));
        // Row containers: `form.row`, or `form.card` (a grouped row that is
        // a card of its own, as Windows settings rows are).
        let mut rows = tagged("form.row");
        rows.extend(tagged("form.card"));
        if rows.is_empty() {
            // The content components' grouped style: rows sit directly on
            // a painted `form.group` surface (it is there, unpainted, in
            // the other styles too: no background, or a transparent one).
            rows = tagged("form.group")
                .into_iter()
                .filter(|g| g.background.is_some_and(|c| c.placeholder_rgba().a > 0))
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
                    let edge = control.alignment_rect();
                    trailing.push((
                        row.frame.x + row.frame.width - (edge.x + edge.width),
                        *control,
                    ));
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
/// is measured at that width and must fit its height; other text must fit
/// both. Text the app asked to truncate is exempt.
pub fn no_clipped_text(layout: &Layout) -> Vec<Violation> {
    let mut out = Vec::new();
    for node in layout.nodes.iter().filter(|n| n.visible && n.has_text()) {
        if node.truncates {
            continue;
        }
        let room = node.text_room();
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

/// **`hit_targets`**: every visible interactive widget is at least the
/// theme's `min_hit_target` in both dimensions.
pub fn hit_targets(layout: &Layout) -> Vec<Violation> {
    let min = layout.theme.layout.min_hit_target;
    layout
        .nodes
        .iter()
        .filter(|n| n.visible && n.interactive)
        .filter(|n| n.frame.width < min - EPSILON || n.frame.height < min - EPSILON)
        .map(|n| {
            violation(
                "hit_targets",
                format!(
                    "{} is {}x{}, below the minimum hit target {min}",
                    layout.describe(n),
                    n.frame.width,
                    n.frame.height
                ),
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------
// pixel_grid

/// **`pixel_grid`**: every frame edge is on a device pixel at the window's
/// scale. Mount at each of [`PIXEL_GRID_SCALES`] to cover them.
pub fn pixel_grid(layout: &Layout) -> Vec<Violation> {
    let mut out = Vec::new();
    for node in &layout.nodes {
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

/// Measure `text` with the headless heuristic (what [`mount`] lays out
/// with).
pub(crate) fn measure(
    text: &str,
    font: &TextStyle,
    max_width: Option<f32>,
) -> aluminium_core::Size {
    HeuristicMeasurer.measure(text, font, max_width)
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
