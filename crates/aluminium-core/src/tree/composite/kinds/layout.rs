//! Kinds for the layout primitives.

use super::{children, control_size, first_view, length, pick, CONTROL_SIZE};
use crate::components::layout::{
    ColumnWidth, ControlSizeScope, Grid, GridColumn, HStack, Inset, Page, PageScroll, PageWidth,
    VStack,
};
use crate::protocol::ControlSize;
use crate::style::{Align, Justify};
use crate::tree::composite::{CompositeSpec, PropDefault, PropSpec, PropType, SlotSpec};
use crate::view::View;

pub(crate) const ALIGNS: &[&str] = &["Default", "Start", "Center", "End", "Stretch", "Baseline"];
pub(crate) const ALIGN_TABLE: &[(&str, Option<Align>)] = &[
    ("Default", None),
    ("Stretch", Some(Align::Stretch)),
    ("Start", Some(Align::Start)),
    ("Center", Some(Align::Center)),
    ("End", Some(Align::End)),
    ("Baseline", Some(Align::Baseline)),
];
pub(crate) const JUSTIFIES: &[&str] = &[
    "Start",
    "Center",
    "End",
    "SpaceBetween",
    "SpaceAround",
    "SpaceEvenly",
];
pub(crate) const JUSTIFY_TABLE: &[(&str, Justify)] = &[
    ("Start", Justify::Start),
    ("Center", Justify::Center),
    ("End", Justify::End),
    ("SpaceBetween", Justify::SpaceBetween),
    ("SpaceAround", Justify::SpaceAround),
    ("SpaceEvenly", Justify::SpaceEvenly),
];

const PADDING: PropSpec = PropSpec::new(
    "padding",
    PropType::Insets,
    PropDefault::Null,
    "The space around the children, all of them together: for every edge, or for each (none when unset).",
);

const STACK_PROPS: &[PropSpec] = &[
    PropSpec::length("gap", "The gap between children (the theme's default when unset)."),
    PropSpec::length("spacing", "Another name for `gap`."),
    PADDING,
    PropSpec::choice(
        "align",
        ALIGNS,
        "Default",
        "Cross-axis alignment of the children (the stack's default: stretched in a VStack, first baselines in an HStack).",
    ),
    PropSpec::choice(
        "justify",
        JUSTIFIES,
        "Start",
        "Main-axis distribution of the children.",
    ),
    PropSpec::flag("grow", false, "Fill the space the parent leaves."),
    CONTROL_SIZE,
];

const CHILDREN: &[SlotSpec] = &[SlotSpec::new("children", "The stack's children, in order.")];

macro_rules! stack_kind {
    ($static:ident, $name:literal, $ty:ident, $doc:literal) => {
        pub(crate) static $static: CompositeSpec =
            CompositeSpec::new($name, concat!("components::layout::", $name), |c| {
                let mut s = $ty::new().justify(pick(c, "justify", JUSTIFY_TABLE));
                if let Some(gap) = length(c, "gap") {
                    s = s.gap(gap);
                }
                if let Some(padding) = c.insets("padding") {
                    s = s.padding(padding);
                }
                if let Some(align) = pick(c, "align", ALIGN_TABLE) {
                    s = s.align(align);
                }
                if c.flag("grow") {
                    s = s.grow();
                }
                if let Some(size) = control_size(c) {
                    s = s.control_size(size);
                }
                s.children(children(c, "children")).into()
            })
            .doc($doc)
            .props(STACK_PROPS)
            .slots(CHILDREN);
    };
}

stack_kind!(VSTACK, "VStack", VStack, "A vertical stack.");
stack_kind!(HSTACK, "HStack", HStack, "A horizontal stack.");

pub(crate) static INSET: CompositeSpec =
    CompositeSpec::new("Inset", "components::layout::Inset", |c| {
        let mut inset = Inset::new(first_view(c, "content"));
        if let Some(insets) = length(c, "insets") {
            inset = inset.insets(insets);
        }
        inset.into()
    })
    .doc("Content inset by a margin on every edge.")
    .props(&[PropSpec::length(
        "insets",
        "The margin (the theme's default when unset).",
    )])
    .slots(&[SlotSpec::one("content", "The inset content.")]);

pub(crate) static PAGE: CompositeSpec =
    CompositeSpec::new("Page", "components::layout::Page", |c| {
        let mut page = Page::new().scroll(pick(
            c,
            "scroll",
            &[
                ("Automatic", PageScroll::Automatic),
                ("Never", PageScroll::Never),
            ],
        ));
        page = page.width(pick(
            c,
            "contentWidth",
            &[("Readable", PageWidth::Readable), ("Full", PageWidth::Full)],
        ));
        if let Some(margin) = length(c, "margin") {
            page = page.margin(margin);
        }
        if let Some(gap) = length(c, "gap") {
            page = page.gap(gap);
        }
        if let Some(size) = control_size(c) {
            page = page.control_size(size);
        }
        page.children(children(c, "children")).into()
    })
    .doc("A window's or pane's content: margins, spacing and scrolling.")
    .props(&[
        PropSpec::length("margin", "The page margin (the idiom's when unset)."),
        PropSpec::length("gap", "The gap between children (the idiom's when unset)."),
        PropSpec::length("spacing", "Another name for `gap`."),
        PropSpec::choice(
            "scroll",
            &["Automatic", "Never"],
            "Automatic",
            "Whether the page scrolls when its content is taller.",
        ),
        PropSpec::choice(
            "contentWidth",
            &["Readable", "Full"],
            "Readable",
            "How wide the content grows: to a readable column, centred beyond it, or \
             to the page's whole width, for a split view or an editor.",
        ),
        CONTROL_SIZE,
    ])
    .slots(CHILDREN);

/// A grid column from its text form: `fit`, `fill`, `fill:<weight>` or a
/// width in points.
fn column(spec: &str) -> GridColumn {
    let spec = spec.trim();
    if spec == "fit" {
        GridColumn::fit()
    } else if spec == "fill" {
        GridColumn::fill()
    } else if let Some(weight) = spec.strip_prefix("fill:") {
        GridColumn::new(ColumnWidth::Fill(weight.parse().unwrap_or(1.0)))
    } else {
        match spec.parse::<f32>() {
            Ok(points) => GridColumn::new(ColumnWidth::Points(points)),
            Err(_) => GridColumn::fill(),
        }
    }
}

pub(crate) static GRID: CompositeSpec =
    CompositeSpec::new("Grid", "components::layout::Grid", |c| {
        // The Rust builder's defaults, overridden only by what is set: no
        // `columns` keeps its default columns, as `Grid::new()` does.
        let columns: Vec<GridColumn> = c.texts("columns").iter().map(|s| column(s)).collect();
        let count = match columns.len() {
            0 => crate::components::layout::GridProps::default()
                .columns
                .len(),
            n => n,
        };
        // A cell keeps its widgets in whichever row it is now.
        let mut grid = Grid::new().placed();
        if !columns.is_empty() {
            grid = grid.columns(columns);
        }
        if let Some(gap) = length(c, "gap") {
            grid = grid.gap(gap);
        }
        if let Some(gap) = length(c, "rowGap") {
            grid = grid.row_gap(gap);
        }
        if let Some(gap) = length(c, "columnGap") {
            grid = grid.column_gap(gap);
        }
        if let Some(padding) = c.insets("padding") {
            grid = grid.padding(padding);
        }
        if let Some(Some(align)) = ALIGN_TABLE
            .iter()
            .find(|(n, _)| *n == c.choice("align"))
            .map(|(_, a)| *a)
        {
            grid = grid.align(align);
        }
        if let Some(size) = control_size(c) {
            grid = grid.control_size(size);
        }
        let mut cells = children(c, "children").into_iter().peekable();
        while cells.peek().is_some() {
            let row: Vec<View> = cells.by_ref().take(count).collect();
            grid = grid.row(row);
        }
        grid.into()
    })
    .doc("A grid: children fill its columns row by row.")
    .props(&[
        PropSpec::new(
            "columns",
            PropType::TextList,
            PropDefault::Null,
            "The columns: each `fit`, `fill`, `fill:<weight>` or a width in points.",
        ),
        PropSpec::length("gap", "The gap between rows and columns."),
        PropSpec::length("rowGap", "The gap between rows."),
        PropSpec::length("columnGap", "The gap between columns."),
        PropSpec::length("spacing", "Another name for `gap`."),
        PropSpec::length("rowSpacing", "Another name for `rowGap`."),
        PropSpec::length("columnSpacing", "Another name for `columnGap`."),
        PADDING,
        PropSpec::choice("align", ALIGNS, "Default", "Cells' vertical alignment."),
        CONTROL_SIZE,
    ])
    .slots(CHILDREN);

pub(crate) static CONTROL_SIZE_SCOPE: CompositeSpec = CompositeSpec::new(
    "ControlSizeScope",
    "components::layout::ControlSizeScope",
    |c| {
        let size = control_size(c).unwrap_or(ControlSize::Regular);
        ControlSizeScope::new(size, first_view(c, "content")).into()
    },
)
.doc("Gives the controls in its content a size class.")
.props(&[PropSpec::choice(
    "controlSize",
    super::CONTROL_SIZES,
    "Regular",
    "The size class the content's controls inherit.",
)])
.slots(&[SlotSpec::one("content", "The scoped content.")])
.no_outer_layout();
