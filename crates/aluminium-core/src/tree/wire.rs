//! The wire encoding of the op and event vocabulary (feature `wire`).
//!
//! A message is the [`PROTOCOL_VERSION`] as a varint, then the value in
//! [postcard](https://docs.rs/postcard)'s compact binary format. Any of the
//! vocabulary's types can be sent: batches of [`Op`](super::Op) and
//! [`AppEvent`](super::AppEvent) between a client and the tree, and
//! [`Mutation`](crate::protocol::Mutation) and
//! [`Event`](crate::protocol::Event) between the core and an out-of-process
//! backend.
//!
//! # Tags
//!
//! An enum variant is encoded as its index in declaration order (a varint),
//! so the order of every variant is part of the protocol: new variants are
//! only ever appended, and removing or reordering one requires a new
//! [`PROTOCOL_VERSION`]. Struct fields are encoded in declaration order
//! without names, under the same rule. The `golden_bytes` test pins the
//! encoding of a sample of every message family.
//!
//! [`Style`](crate::style::Style) is encoded through a mirror kept here,
//! field for field; adding a field to `Style` fails to compile under this
//! feature until the mirror (and, as it changes the encoding, the protocol
//! version) is updated.

use super::PROTOCOL_VERSION;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fmt;

/// Why a message could not be encoded or decoded.
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum WireError {
    /// The message was written for another protocol version.
    Version { found: u32 },
    /// The bytes are not a valid message of the expected type (truncated,
    /// an unknown tag, trailing bytes, ...).
    Malformed(String),
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WireError::Version { found } => write!(
                f,
                "message is protocol version {found}, expected {PROTOCOL_VERSION}"
            ),
            WireError::Malformed(why) => write!(f, "malformed message: {why}"),
        }
    }
}

impl std::error::Error for WireError {}

fn malformed(error: postcard::Error) -> WireError {
    WireError::Malformed(error.to_string())
}

/// Encode a message: the protocol version, then `value`.
pub fn encode<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, WireError> {
    let mut out = postcard::to_allocvec(&PROTOCOL_VERSION).map_err(malformed)?;
    out.extend(postcard::to_allocvec(value).map_err(malformed)?);
    Ok(out)
}

/// Decode a message written by [`encode`]. The whole input must be one
/// message of this protocol version.
pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, WireError> {
    let (version, rest) = postcard::take_from_bytes::<u32>(bytes).map_err(malformed)?;
    if version != PROTOCOL_VERSION {
        return Err(WireError::Version { found: version });
    }
    let (value, rest) = postcard::take_from_bytes::<T>(rest).map_err(malformed)?;
    if !rest.is_empty() {
        return Err(WireError::Malformed(format!(
            "{} trailing bytes",
            rest.len()
        )));
    }
    Ok(value)
}

/// `Style` (style.rs) encodes on its own, through a mirror kept here.
impl Serialize for crate::style::Style {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        style::serialize(self, s)
    }
}

impl<'de> serde::Deserialize<'de> for crate::style::Style {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        style::deserialize(d)
    }
}

/// Serde for [`Style`](crate::style::Style), through a mirror.
mod style {
    use super::super::composite::{metric_token_named, space_named, LengthSpec};
    use crate::components::layout::{ColumnWidth, GridCollapse, GridColumn};
    use crate::protocol::{ControlSize, FontFamily, FontWeight, Rgba, TextAlign};
    use crate::style::{
        Align, Dim, Edges, Fills, GridCell, GridFloor, GridTemplate, Justify, LayoutSemantics,
        LayoutTokens, Style,
    };
    use crate::theme::{Insets, Length};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    enum WireDim {
        Auto,
        Px(f32),
        Percent(f32),
    }

    #[derive(Serialize, Deserialize)]
    struct WireEdges {
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
    }

    #[derive(Serialize, Deserialize)]
    enum WireAlign {
        Start,
        Center,
        End,
        Stretch,
        Baseline,
    }

    #[derive(Serialize, Deserialize)]
    enum WireJustify {
        Start,
        Center,
        End,
        SpaceBetween,
        SpaceAround,
        SpaceEvenly,
    }

    #[derive(Serialize, Deserialize)]
    struct WireStyle {
        width: WireDim,
        height: WireDim,
        min_width: WireDim,
        min_height: WireDim,
        max_width: WireDim,
        max_height: WireDim,
        /// `None` where nothing was said: a view that fills its space does.
        flex_grow: Option<f32>,
        flex_shrink: f32,
        flex_basis: WireDim,
        padding: WireEdges,
        margin: WireEdges,
        gap: f32,
        align_items: Option<WireAlign>,
        justify_content: Option<WireJustify>,
        align_self: Option<WireAlign>,
        font_size: Option<f32>,
        bold: bool,
        font_family: FontFamily,
        text_color: Option<Rgba>,
        wrap: bool,
        text_align: TextAlign,
        control_size: ControlSize,
        // Version 4 (WS-3 Phase B).
        font_weight: Option<FontWeight>,
        line_height: Option<f32>,
        tokens: Option<WireTokens>,
        semantics: Option<WireSemantics>,
    }

    /// The spacing set with theme tokens, by token name; resolved against
    /// the node's theme in the core.
    #[derive(Serialize, Deserialize)]
    struct WireTokens {
        gap: Option<LengthSpec>,
        /// Left, top, right, bottom.
        padding: Option<[LengthSpec; 4]>,
        margin: Option<[LengthSpec; 4]>,
        row_gap: Option<LengthSpec>,
    }

    /// The layout primitives' semantics: alignment rects, grid tracks and
    /// cells.
    #[derive(Serialize, Deserialize)]
    struct WireSemantics {
        alignment_rects: bool,
        grid: Option<WireGrid>,
        cell: Option<WireCell>,
        /// `GridFloor`: the share left, then the points (version 9).
        grid_floor: Option<[f32; 2]>,
    }

    #[derive(Serialize, Deserialize)]
    struct WireGrid {
        columns: Vec<WireColumn>,
        row_gap: f32,
        /// `GridCollapse::Stack` (version 7).
        stack: bool,
    }

    #[derive(Serialize, Deserialize)]
    struct WireColumn {
        width: WireColumnWidth,
        align: Option<WireAlign>,
    }

    #[derive(Serialize, Deserialize)]
    enum WireColumnWidth {
        Fit,
        Fill(f32),
        Points(f32),
    }

    #[derive(Serialize, Deserialize)]
    struct WireCell {
        row: u16,
        column: u16,
        span: u16,
        row_span: u16,
        justify: Option<WireAlign>,
        /// `GridItem::behind` (version 7).
        behind: bool,
    }

    fn length(l: Length) -> LengthSpec {
        match l {
            Length::Points(p) => LengthSpec::Points(p),
            Length::Space(space, factor) => LengthSpec::Space(format!("{space:?}"), factor),
            Length::Metric(token, factor) => LengthSpec::Metric(format!("{token:?}"), factor),
        }
    }

    fn from_length<E: serde::de::Error>(l: LengthSpec) -> Result<Length, E> {
        Ok(match l {
            LengthSpec::Points(p) => Length::Points(p),
            LengthSpec::Space(name, factor) => Length::Space(
                space_named(&name).ok_or_else(|| E::custom(format!("unknown space {name:?}")))?,
                factor,
            ),
            LengthSpec::Metric(name, factor) => Length::Metric(
                metric_token_named(&name)
                    .ok_or_else(|| E::custom(format!("unknown metric {name:?}")))?,
                factor,
            ),
        })
    }

    fn insets(i: Insets) -> [LengthSpec; 4] {
        [
            length(i.left),
            length(i.top),
            length(i.right),
            length(i.bottom),
        ]
    }

    fn from_insets<E: serde::de::Error>(i: [LengthSpec; 4]) -> Result<Insets, E> {
        let [left, top, right, bottom] = i;
        Ok(Insets {
            left: from_length(left)?,
            top: from_length(top)?,
            right: from_length(right)?,
            bottom: from_length(bottom)?,
        })
    }

    /// The tokens an ops client can set; the builder-only ones (a themed
    /// control's sizer, layout-metric widths and heights) are not encoded.
    fn wire_tokens(t: Option<Box<LayoutTokens>>) -> Option<WireTokens> {
        let t = t?;
        let wire = WireTokens {
            gap: t.gap.map(length),
            padding: t.padding.map(insets),
            margin: t.margin.map(insets),
            row_gap: t.row_gap.map(length),
        };
        let empty = wire.gap.is_none()
            && wire.padding.is_none()
            && wire.margin.is_none()
            && wire.row_gap.is_none();
        (!empty).then_some(wire)
    }

    fn from_tokens<E: serde::de::Error>(
        t: Option<WireTokens>,
    ) -> Result<Option<Box<LayoutTokens>>, E> {
        let Some(t) = t else { return Ok(None) };
        Ok(Some(Box::new(LayoutTokens {
            gap: t.gap.map(from_length).transpose()?,
            padding: t.padding.map(from_insets).transpose()?,
            margin: t.margin.map(from_insets).transpose()?,
            row_gap: t.row_gap.map(from_length).transpose()?,
            ..LayoutTokens::default()
        })))
    }

    fn column(c: &GridColumn) -> WireColumn {
        WireColumn {
            width: match c.width {
                ColumnWidth::Fit => WireColumnWidth::Fit,
                ColumnWidth::Fill(w) => WireColumnWidth::Fill(w),
                ColumnWidth::Points(p) => WireColumnWidth::Points(p),
            },
            align: c.align.map(align),
        }
    }

    fn from_column(c: WireColumn) -> GridColumn {
        let column = GridColumn::new(match c.width {
            WireColumnWidth::Fit => ColumnWidth::Fit,
            WireColumnWidth::Fill(w) => ColumnWidth::Fill(w),
            WireColumnWidth::Points(p) => ColumnWidth::Points(p),
        });
        match c.align {
            Some(a) => column.align(from_align(a)),
            None => column,
        }
    }

    fn wire_semantics(s: Option<Box<LayoutSemantics>>) -> Option<WireSemantics> {
        let s = s?;
        Some(WireSemantics {
            alignment_rects: s.alignment_rects,
            grid: s.grid.map(|g| WireGrid {
                columns: g.columns.iter().map(column).collect(),
                row_gap: g.row_gap,
                stack: g.collapse == GridCollapse::Stack,
            }),
            cell: s.cell.map(|c| WireCell {
                row: c.row,
                column: c.column,
                span: c.span,
                row_span: c.row_span,
                justify: c.justify.map(align),
                behind: c.behind,
            }),
            grid_floor: s.grid_floor.map(|f| [f.leave, f.less]),
        })
    }

    fn from_semantics(s: Option<WireSemantics>) -> Option<Box<LayoutSemantics>> {
        let s = s?;
        Some(Box::new(LayoutSemantics {
            alignment_rects: s.alignment_rects,
            grid: s.grid.map(|g| GridTemplate {
                columns: g.columns.into_iter().map(from_column).collect(),
                row_gap: g.row_gap,
                collapse: if g.stack {
                    GridCollapse::Stack
                } else {
                    GridCollapse::Never
                },
            }),
            cell: s.cell.map(|c| GridCell {
                row: c.row,
                column: c.column,
                span: c.span,
                row_span: c.row_span,
                justify: c.justify.map(from_align),
                behind: c.behind,
            }),
            // The grid that read it cleared it: it is never on a node.
            shares_cell: false,
            grid_floor: s.grid_floor.map(|[leave, less]| GridFloor { leave, less }),
            // Not in the encoding yet: a client that sends its styles gets
            // the default until a wire version has it.
            scroll_clearance: Default::default(),
        }))
    }

    fn dim(d: Dim) -> WireDim {
        match d {
            Dim::Auto => WireDim::Auto,
            Dim::Px(v) => WireDim::Px(v),
            Dim::Percent(v) => WireDim::Percent(v),
        }
    }

    fn from_dim(d: WireDim) -> Dim {
        match d {
            WireDim::Auto => Dim::Auto,
            WireDim::Px(v) => Dim::Px(v),
            WireDim::Percent(v) => Dim::Percent(v),
        }
    }

    fn edges(e: Edges) -> WireEdges {
        let Edges {
            left,
            top,
            right,
            bottom,
        } = e;
        WireEdges {
            left,
            top,
            right,
            bottom,
        }
    }

    fn from_edges(e: WireEdges) -> Edges {
        Edges {
            left: e.left,
            top: e.top,
            right: e.right,
            bottom: e.bottom,
        }
    }

    fn align(a: Align) -> WireAlign {
        match a {
            Align::Start => WireAlign::Start,
            Align::Center => WireAlign::Center,
            Align::End => WireAlign::End,
            Align::Stretch => WireAlign::Stretch,
            Align::Baseline => WireAlign::Baseline,
        }
    }

    fn from_align(a: WireAlign) -> Align {
        match a {
            WireAlign::Start => Align::Start,
            WireAlign::Center => Align::Center,
            WireAlign::End => Align::End,
            WireAlign::Stretch => Align::Stretch,
            WireAlign::Baseline => Align::Baseline,
        }
    }

    fn justify(j: Justify) -> WireJustify {
        match j {
            Justify::Start => WireJustify::Start,
            Justify::Center => WireJustify::Center,
            Justify::End => WireJustify::End,
            Justify::SpaceBetween => WireJustify::SpaceBetween,
            Justify::SpaceAround => WireJustify::SpaceAround,
            Justify::SpaceEvenly => WireJustify::SpaceEvenly,
        }
    }

    fn from_justify(j: WireJustify) -> Justify {
        match j {
            WireJustify::Start => Justify::Start,
            WireJustify::Center => Justify::Center,
            WireJustify::End => Justify::End,
            WireJustify::SpaceBetween => Justify::SpaceBetween,
            WireJustify::SpaceAround => Justify::SpaceAround,
            WireJustify::SpaceEvenly => Justify::SpaceEvenly,
        }
    }

    pub(super) fn serialize<S: Serializer>(style: &Style, s: S) -> Result<S::Ok, S::Error> {
        // Exhaustive: a new `Style` field fails to compile here.
        let Style {
            width,
            height,
            min_width,
            min_height,
            max_width,
            max_height,
            flex_grow: _,
            no_grow: _,
            flex_shrink,
            flex_basis,
            padding,
            margin,
            gap,
            align_items,
            justify_content,
            align_self,
            font_size,
            bold,
            font_family,
            text_color,
            wrap,
            text_align,
            control_size,
            // Token spacing goes by token name and is resolved against the
            // node's theme in the core (version 4).
            tokens,
            font_weight,
            line_height,
            // The overlay layer is built by the core, never by an ops client.
            absolute: _,
            // A themed control's layout kind is builder-layer state, like
            // the tokens: not encoded.
            control_kind: _,
            // So is what a view does by default.
            fills: _,
            // Layout-primitive semantics: alignment rects, grid tracks and
            // cells (version 4).
            semantics,
        } = style.clone();
        WireStyle {
            width: dim(width),
            height: dim(height),
            min_width: dim(min_width),
            min_height: dim(min_height),
            max_width: dim(max_width),
            max_height: dim(max_height),
            flex_grow: style.grow_said(),
            flex_shrink,
            flex_basis: dim(flex_basis),
            padding: edges(padding),
            margin: edges(margin),
            gap,
            align_items: align_items.map(align),
            justify_content: justify_content.map(justify),
            align_self: align_self.map(align),
            font_size,
            bold,
            font_family,
            text_color,
            wrap,
            text_align,
            control_size,
            font_weight,
            line_height,
            tokens: wire_tokens(tokens),
            semantics: wire_semantics(semantics),
        }
        .serialize(s)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Style, D::Error> {
        let w = WireStyle::deserialize(d)?;
        let mut style = Style {
            width: from_dim(w.width),
            height: from_dim(w.height),
            min_width: from_dim(w.min_width),
            min_height: from_dim(w.min_height),
            max_width: from_dim(w.max_width),
            max_height: from_dim(w.max_height),
            flex_grow: 0.0,
            no_grow: false,
            flex_shrink: w.flex_shrink,
            flex_basis: from_dim(w.flex_basis),
            padding: from_edges(w.padding),
            margin: from_edges(w.margin),
            gap: w.gap,
            align_items: w.align_items.map(from_align),
            justify_content: w.justify_content.map(from_justify),
            align_self: w.align_self.map(from_align),
            font_size: w.font_size,
            bold: w.bold,
            font_family: w.font_family,
            text_color: w.text_color,
            wrap: w.wrap,
            text_align: w.text_align,
            control_size: w.control_size,
            fills: Fills::No,
            tokens: from_tokens::<D::Error>(w.tokens)?,
            font_weight: w.font_weight,
            line_height: w.line_height,
            absolute: None,
            control_kind: None,
            semantics: from_semantics(w.semantics),
        };
        style.say_grow(w.flex_grow);
        Ok(style)
    }

    /// The mirror's enums are wire tags too: each variant encodes as its
    /// index in declaration order. Exhaustive over the public types, so a
    /// new variant does not compile until it is listed here.
    #[cfg(test)]
    mod pins {
        use super::*;

        fn index_dim(d: Dim) -> u8 {
            match d {
                Dim::Auto => 0,
                Dim::Px(_) => 1,
                Dim::Percent(_) => 2,
            }
        }

        fn index_align(a: Align) -> u8 {
            match a {
                Align::Start => 0,
                Align::Center => 1,
                Align::End => 2,
                Align::Stretch => 3,
                Align::Baseline => 4,
            }
        }

        fn index_justify(j: Justify) -> u8 {
            match j {
                Justify::Start => 0,
                Justify::Center => 1,
                Justify::End => 2,
                Justify::SpaceBetween => 3,
                Justify::SpaceAround => 4,
                Justify::SpaceEvenly => 5,
            }
        }

        fn tag<T: Serialize>(value: &T) -> u8 {
            postcard::to_allocvec(value).unwrap()[0]
        }

        #[test]
        fn every_style_variant_encodes_as_its_declaration_index() {
            for d in [Dim::Auto, Dim::Px(1.0), Dim::Percent(1.0)] {
                assert_eq!(tag(&dim(d)), index_dim(d), "{d:?}");
            }
            for a in [
                Align::Start,
                Align::Center,
                Align::End,
                Align::Stretch,
                Align::Baseline,
            ] {
                assert_eq!(tag(&align(a)), index_align(a), "{a:?}");
            }
            for j in [
                Justify::Start,
                Justify::Center,
                Justify::End,
                Justify::SpaceBetween,
                Justify::SpaceAround,
                Justify::SpaceEvenly,
            ] {
                assert_eq!(tag(&justify(j)), index_justify(j), "{j:?}");
            }
        }
    }
}

#[cfg(test)]
mod tags;
#[cfg(test)]
mod wave6;
#[cfg(test)]
mod wave6_payloads;

#[cfg(test)]
mod tests {
    use super::super::composite::values::METRIC_TOKENS;
    use super::super::composite::{
        ColorSpec, CompositeKind, LengthSpec, ThemePreset, ThemeSpec, ThemeTarget, Value,
    };
    use super::super::{
        AppEvent, BatchId, EventMask, NodeEventKind, NodeId, NodeKind, Op, OpError,
        WindowEventKind, WindowOptions,
    };
    use super::*;
    use crate::components::layout::{ColumnWidth, GridCollapse, GridColumn};
    use crate::protocol::FontWeight;
    use crate::protocol::{
        AccessibilityRole, Appearance, ButtonRole, ColorValue, Event, FontFamily, Key, Material,
        Modifiers, Mutation, NativeParent, Prop, Rect, Rgba, Shortcut, SystemColor, TextAlign,
        TextEdit, WidgetId, WidgetKind, WindowId,
    };
    use crate::style::{
        Align, Dim, Edges, GridCell, GridFloor, GridTemplate, Justify, LayoutSemantics,
        LayoutTokens, Style,
    };
    use crate::theme::{ColorToken, Insets, Length, Space};

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The encoding is the protocol: these bytes change only with
    /// [`PROTOCOL_VERSION`]. Each line pins one family's tags.
    #[test]
    fn golden_bytes() {
        let cases: Vec<(Vec<u8>, &str)> = vec![
            // version 8, Vec len 3, CreateNode(0) id 1 kind Label(3),
            // InsertChild(3) 1 2 None, RemoveNode(4) 300 (varint ac 02).
            (
                encode(&vec![
                    Op::CreateNode {
                        id: NodeId(1),
                        kind: NodeKind::Label,
                    },
                    Op::InsertChild {
                        parent: NodeId(1),
                        child: NodeId(2),
                        before: None,
                    },
                    Op::RemoveNode { id: NodeId(300) },
                ])
                .unwrap(),
                "24030001030301020004ac02",
            ),
            // SetProp(1) id 2, Prop::Text(0) "hi"; Listen(5) mask 1.
            (
                encode(&vec![
                    Op::SetProp {
                        id: NodeId(2),
                        prop: Prop::Text("hi".into()),
                    },
                    Op::Listen {
                        id: NodeId(2),
                        events: EventMask::CLICKED,
                    },
                ])
                .unwrap(),
                "2402010200026869050201",
            ),
            // SetText(10) id 7 "a" seq 3.
            (
                encode(&Op::SetText {
                    id: NodeId(7),
                    text: "a".into(),
                    seq: 3,
                })
                .unwrap(),
                "240a07016103",
            ),
            // AppEvent::Node(0) id 3 seq 0 subject 0 Clicked(0); Timer(2) 9.
            (
                encode(&vec![
                    AppEvent::Node {
                        id: NodeId(3),
                        seq: 0,
                        subject: 0,
                        kind: NodeEventKind::Clicked,
                    },
                    AppEvent::Timer { id: 9 },
                ])
                .unwrap(),
                "240200030000000209",
            ),
            // AppEvent::Rejected(3), OpError::UnknownNode(0) 4.
            (
                encode(&AppEvent::Rejected {
                    error: OpError::UnknownNode(NodeId(4)),
                    batch: None,
                    op: 0,
                    node: None,
                    request: None,
                    lost: 0,
                    stale: Vec::new(),
                    name: String::new(),
                })
                .unwrap(),
                "2403000400000000000000",
            ),
            // Mutation::Destroy(6) 5; Event::Clicked(2) 5.
            (
                encode(&Mutation::Destroy { id: WidgetId(5) }).unwrap(),
                "240605",
            ),
            (
                encode(&Event::Clicked { id: WidgetId(5) }).unwrap(),
                "240205",
            ),
            // Version 17: SetProp(1) id 2, Prop::FontFamily(24) Named(3)
            // by name "Ab"; Prop::Figures(83 = 0x53) Tabular(1).
            (
                encode(&vec![
                    Op::SetProp {
                        id: NodeId(2),
                        prop: Prop::FontFamily(FontFamily::named("Ab")),
                    },
                    Op::SetProp {
                        id: NodeId(2),
                        prop: Prop::Figures(crate::protocol::Figures::Tabular),
                    },
                ])
                .unwrap(),
                "24020102180302416201025301",
            ),
            // RegisterFont(29 = 0x1d) "F", FontSource::Bytes(0) [1, 2], figures
            // Some(1) Tabular(1); Path(1) NativePath::Utf8(0) "p", None(0).
            (
                encode(&vec![
                    Op::RegisterFont {
                        family: "F".into(),
                        source: crate::fonts::FontSource::bytes([1u8, 2]),
                        figures: Some(crate::protocol::Figures::Tabular),
                    },
                    Op::RegisterFont {
                        family: "F".into(),
                        source: crate::fonts::FontSource::path("p"),
                        figures: None,
                    },
                ])
                .unwrap(),
                "24021d01460002010201011d01460100017000",
            ),
            // AppEvent::Rejected(3), OpError::Font(23 = 0x17) "F" "x".
            (
                encode(&AppEvent::Rejected {
                    error: OpError::Font {
                        family: "F".into(),
                        reason: "x".into(),
                    },
                    batch: None,
                    op: 0,
                    node: None,
                    request: None,
                    lost: 0,
                    stale: Vec::new(),
                    name: String::new(),
                })
                .unwrap(),
                "2403170146017800000000000000",
            ),
        ];
        for (bytes, want) in cases {
            assert_eq!(hex(&bytes), want);
        }
    }

    /// Version 4's composite ops and events: the kind tag is the FNV-1a
    /// hash of the kind's name (`Button` encodes as the varint
    /// `91b5a09c03`), props and slots go by name, tokens by token name.
    #[test]
    fn composite_golden_bytes() {
        let button = CompositeKind::named("Button");
        let cases: Vec<(Vec<u8>, &str)> = vec![
            // CreateNode(0) id 1, NodeKind::Composite(20 = 0x14) kind.
            (
                encode(&Op::CreateNode {
                    id: NodeId(1),
                    kind: NodeKind::Composite(button),
                })
                .unwrap(),
                "2400011491b5a09c03",
            ),
            // SetCompositeProp(12) id 1 "label" Value::Text(4) "Go";
            // InsertSlotChild(13) 1 "control" 2 None; SetTheme(14)
            // Node(2) 1 Preset(2) Fluent(1).
            (
                encode(&vec![
                    Op::SetCompositeProp {
                        id: NodeId(1),
                        name: "label".into(),
                        value: Value::Text("Go".into()),
                    },
                    Op::InsertSlotChild {
                        parent: NodeId(1),
                        slot: "control".into(),
                        child: NodeId(2),
                        before: None,
                    },
                    Op::SetTheme {
                        target: ThemeTarget::Node(NodeId(1)),
                        theme: ThemeSpec::Preset(ThemePreset::Fluent),
                    },
                ])
                .unwrap(),
                "24030c01056c6162656c0402476f0d0107636f6e74726f6c02000e02010201",
            ),
            // Value::Color(5) Token(1) "Accent"; Value::Length(6)
            // Space(1) "Control" 2.0.
            (
                encode(&vec![
                    Value::Color(ColorSpec::Token("Accent".into())),
                    Value::Length(LengthSpec::Space("Control".into(), 2.0)),
                ])
                .unwrap(),
                "2402050106416363656e74060107436f6e74726f6c00000040",
            ),
            // AppEvent::Node(0) id 1 seq 0 subject 0 Invoked(9).
            (
                encode(&AppEvent::Node {
                    id: NodeId(1),
                    seq: 0,
                    subject: 0,
                    kind: NodeEventKind::Invoked,
                })
                .unwrap(),
                "240001000009",
            ),
        ];
        for (bytes, want) in cases {
            assert_eq!(hex(&bytes), want);
        }
    }

    /// A style with every field off its default, and every enum of the
    /// mirror in a position: the bytes pin the field order and each tag.
    fn full_style() -> Style {
        Style {
            width: Dim::Px(10.0),
            height: Dim::Percent(50.0),
            min_width: Dim::Auto,
            min_height: Dim::Px(1.0),
            max_width: Dim::Percent(100.0),
            max_height: Dim::Px(2.0),
            flex_grow: 1.0,
            no_grow: false,
            flex_shrink: 0.0,
            flex_basis: Dim::Percent(25.0),
            padding: Edges {
                left: 1.0,
                top: 2.0,
                right: 3.0,
                bottom: 4.0,
            },
            margin: Edges {
                left: 5.0,
                top: 6.0,
                right: 7.0,
                bottom: 8.0,
            },
            gap: 9.0,
            align_items: Some(Align::Stretch),
            justify_content: Some(Justify::SpaceEvenly),
            align_self: Some(Align::Center),
            font_size: Some(13.0),
            bold: true,
            font_family: FontFamily::Mono,
            text_color: Some(Rgba::rgb(255, 0, 128)),
            wrap: true,
            text_align: TextAlign::Center,
            control_size: crate::protocol::ControlSize::Small,
            fills: crate::style::Fills::No,
            // Not encoded (see `serialize`).
            tokens: None,
            font_weight: None,
            line_height: None,
            absolute: None,
            control_kind: None,
            semantics: None,
        }
    }

    #[test]
    fn style_golden_bytes() {
        // version; width Px(10); height Percent(50); min_width Auto;
        // min_height Px(1); max_width Percent(100); max_height Px(2);
        // Some(grow 1), shrink 0, basis Percent(25); padding 1-4; margin 5-8;
        // gap 9; Some(Stretch 3), Some(SpaceEvenly 5), Some(Center 1);
        // Some(13.0); bold; Mono (1); Some(ff0080ff); wrap; Center;
        // Small; then version 4's font_weight, line_height, tokens and
        // semantics, all None.
        assert_eq!(
            hex(&encode(&full_style()).unwrap()),
            "240100002041020000484200010000803f020000c8420100000040010000803f\
             00000000020000c8410000803f0000004000004040000080400000a0400000\
             c0400000e04000000041000010410103010501010100005041010101ff0080\
             ff01010000000000"
        );
        let justified = |j| Style {
            justify_content: Some(j),
            ..Style::default()
        };
        let tags: Vec<String> = [
            Justify::Start,
            Justify::Center,
            Justify::End,
            Justify::SpaceBetween,
            Justify::SpaceAround,
            Justify::SpaceEvenly,
        ]
        .into_iter()
        .map(|j| hex(&encode(&justified(j)).unwrap()))
        .collect();
        // Default style; `justify_content` is `Some` (01) and its tag.
        let want: Vec<String> = (0..6)
            .map(|tag| {
                format!(
                    "24000000000000000000803f00000000000000000000000000000000\
                     0000000000000000000000000000000000000000000001{tag:02x}000000000000000100000000"
                )
            })
            .collect();
        assert_eq!(tags, want);
    }

    /// A menu presentation from a newer peer is not refused: it reads as
    /// `Unknown`, which a backend takes as `Auto`.
    #[test]
    fn an_unknown_menu_presentation_decodes_and_reads_as_auto() {
        use crate::protocol::*;
        let menu: NativeMenu =
            decode(&[PROTOCOL_VERSION as u8, 0, 0, 0, 7]).expect("a later presentation");
        assert_eq!(menu.presentation, MenuPresentation::Unknown);
        assert_eq!(menu.presentation.known(), MenuPresentation::Auto);
        let toolbar: NativeToolbar =
            decode(&[PROTOCOL_VERSION as u8, 0, 200, 1]).expect("a later presentation");
        assert_eq!(toolbar.overflow.known(), MenuPresentation::Auto);
    }

    /// Version 18: an item's icon and style come last, and a style from a
    /// newer peer reads as `Normal`.
    #[test]
    fn a_menu_items_icon_and_style_have_golden_bytes() {
        use crate::protocol::*;
        let mut item = NativeMenuItem::new(MenuItemId(1), "a");
        item.icon = Some(Icon::Delete);
        item.style = MenuItemStyle::Destructive;
        // Id 1, "a", no shortcut, enabled, not checkable, no role, action;
        // then Some, Icon::Delete(4), Destructive(1).
        let bytes = encode(&item).unwrap();
        assert_eq!(hex(&bytes), "240101610001000001010401");
        assert_eq!(decode::<NativeMenuItem>(&bytes), Ok(item.clone()));
        let mut newer = bytes.clone();
        *newer.last_mut().unwrap() = 9;
        let read: NativeMenuItem = decode(&newer).expect("a later style");
        assert_eq!(read.style, MenuItemStyle::Unknown);
        assert_eq!(read.style.known(), MenuItemStyle::Normal);
        // An item as version 17 sent it is refused, by its version or, under
        // this one's number, as too short.
        let mut old = bytes[..bytes.len() - 3].to_vec();
        assert!(matches!(
            decode::<NativeMenuItem>(&old),
            Err(WireError::Malformed(_))
        ));
        old[0] = 17;
        assert_eq!(
            decode::<NativeMenuItem>(&old),
            Err(WireError::Version { found: 17 })
        );
    }

    /// Version 33: what assistive technology may do with a surface. A bit or an
    /// action this build does not know decodes, and is none it knows.
    #[test]
    fn an_unknown_assistive_action_decodes_and_is_no_other() {
        use crate::protocol::*;
        let version = PROTOCOL_VERSION as u8;
        // The prop alone: AccessibilityActions(86 = 0x56), every bit.
        let prop: Prop = decode(&[version, 86, 0b1111_1010]).expect("later bits");
        assert_eq!(
            prop,
            Prop::AccessibilityActions(AccessibilityActions::SELECT)
        );
        // The event: AccessibilityAction(64 = 0x40), widget 5, action 9.
        let event: Event = decode(&[version, 64, 5, 9]).expect("a later action");
        let (id, action) = (WidgetId(5), AccessibilityAction::Unknown);
        assert_eq!(event, Event::AccessibilityAction { id, action });
        assert!(!AccessibilityActions::from_bits(u8::MAX).offers(action));
        let actions = AccessibilityActions::PRESS | AccessibilityActions::EXTEND;
        assert_eq!(
            hex(&encode(&Prop::AccessibilityActions(actions)).unwrap()),
            "245605"
        );
        let action = AccessibilityAction::RemoveFromSelection;
        assert_eq!(
            hex(&encode(&Event::AccessibilityAction { id, action }).unwrap()),
            "24400503"
        );
    }

    /// Version 35: whether a surface has a focus ring. A choice this build
    /// does not know decodes, and leaves it to the platform.
    #[test]
    fn an_unknown_focus_ring_decodes_and_reads_as_the_platforms() {
        use crate::protocol::*;
        // The prop alone: FocusRing(87 = 0x57), variant 9.
        let prop: Prop = decode(&[PROTOCOL_VERSION as u8, 87, 9]).expect("a later choice");
        assert_eq!(prop, Prop::FocusRing(FocusRingVisibility::Unknown));
        for platform in [false, true] {
            assert_eq!(FocusRingVisibility::Unknown.or_platform(platform), platform);
        }
        let bytes = |ring| hex(&encode(&Prop::FocusRing(ring)).unwrap());
        let all = [
            FocusRingVisibility::Platform,
            FocusRingVisibility::Shown,
            FocusRingVisibility::Hidden,
        ];
        assert_eq!(all.map(bytes), ["245700", "245701", "245702"]);
    }

    /// Version 36: who gets a page's keys first. A choice this build does not
    /// know decodes, and leaves them to the app.
    #[test]
    fn an_unknown_choice_of_web_keys_decodes_and_reads_as_the_apps() {
        use crate::protocol::*;
        // The prop alone: WebKeys(88 = 0x58), variant 9.
        let prop: Prop = decode(&[PROTOCOL_VERSION as u8, 88, 9]).expect("a later choice");
        assert_eq!(prop, Prop::WebKeys(WebKeys::Unknown));
        assert!(!WebKeys::Unknown.page_first());
        let bytes = |keys| hex(&encode(&Prop::WebKeys(keys)).unwrap());
        let all = [WebKeys::AppFirst, WebKeys::PageFirst];
        assert_eq!(all.map(bytes), ["245800", "245801"]);
    }

    /// Version 34: a row that assistive technology pressed.
    #[test]
    fn a_pressed_row_keeps_its_bytes() {
        use crate::protocol::*;
        // RowPressed(65 = 0x41), table 5, revision 3, row 7 with id 9.
        let (id, revision, row) = (WidgetId(5), 3, RowRef::new(7, Some(RowId(9))));
        let event = Event::RowPressed { id, revision, row };
        let bytes = encode(&event).unwrap();
        assert_eq!(hex(&bytes), "24410503070109");
        assert_eq!(decode::<Event>(&bytes).unwrap(), event);
    }

    /// Version 27: what the toolbar does behind a dialog. A choice this build
    /// does not know decodes, and leaves the toolbar blocked.
    #[test]
    fn an_unknown_toolbar_choice_decodes_and_reads_as_blocked() {
        use crate::protocol::*;
        // The prop alone: ModalToolbar(85 = 0x55), variant 9.
        let prop: Prop = decode(&[PROTOCOL_VERSION as u8, 85, 9]).expect("a later choice");
        assert_eq!(prop, Prop::ModalToolbar(ModalToolbar::Unknown));
        let shown = [ModalToolbar::Active, ModalToolbar::Unknown];
        let over = ModalToolbar::together(shown);
        assert_eq!(over, Some(ModalToolbar::Blocked));
        assert_eq!(ModalToolbar::together([]), None);
        assert_eq!(
            hex(&encode(&Prop::ModalToolbar(ModalToolbar::Active)).unwrap()),
            "245501"
        );
    }

    /// Version 25: what Tab does in a text area. A choice this build does
    /// not know decodes, and reads as the one that never traps the keyboard.
    #[test]
    fn an_unknown_tab_choice_decodes_and_reads_as_moves_focus() {
        use crate::protocol::*;
        // The prop alone: TextTabKey(84 = 0x54), variant 9.
        let prop: Prop = decode(&[PROTOCOL_VERSION as u8, 84, 9]).expect("a later choice");
        assert_eq!(prop, Prop::TextTabKey(TextTabKey::Unknown));
        assert_eq!(TextTabKey::Unknown.known(), TextTabKey::MovesFocus);
        assert_eq!(
            hex(&encode(&Prop::TextTabKey(TextTabKey::InsertsTab)).unwrap()),
            "245401"
        );
    }

    /// Version 15: a scroll bar presentation this build does not know
    /// decodes, and reads as `Auto`.
    #[test]
    fn an_unknown_scroll_bar_presentation_decodes_and_reads_as_auto() {
        use crate::protocol::*;
        // SetProp-free: the prop alone, ScrollBars(67 = 0x43), variant 9.
        let prop: Prop = decode(&[PROTOCOL_VERSION as u8, 67, 9]).expect("a later presentation");
        assert_eq!(prop, Prop::ScrollBars(ScrollBars::Unknown));
        assert_eq!(ScrollBars::of(&[prop]), ScrollBars::Auto);
        assert_eq!(
            hex(&encode(&Prop::ScrollBars(ScrollBars::Classic)).unwrap()),
            "244302"
        );
    }

    /// Version 13's families: window controls and placement, alert
    /// presentation and suppression, web view failures, the standard menu
    /// bar, and the two props.
    #[test]
    fn typed_override_golden_bytes() {
        use crate::protocol::*;
        let cases: Vec<(Vec<u8>, &str)> = vec![
            // Four bools: resizable, minimizable, zoomable, closable.
            (
                encode(&WindowControls::ALL.resizable(false).closable(false)).unwrap(),
                "2400010100",
            ),
            (encode(&WindowPlacement::Centered).unwrap(), "2401"),
            // At(2), then x 1.0 and y -2.0 as f32.
            (
                encode(&WindowPlacement::At { x: 1.0, y: -2.0 }).unwrap(),
                "24020000803f000000c0",
            ),
            // ShowAlert: id 1, window 2, style 0, "a", "", no buttons,
            // Block(0), InWindow(2), Some "b" checked.
            (
                encode(&Mutation::ShowAlert {
                    id: 1,
                    window: WindowId(2),
                    style: AlertStyle::Informational,
                    title: "a".into(),
                    message: String::new(),
                    buttons: Vec::new(),
                    behavior: AlertBehavior::Block,
                    presentation: AlertPresentation::InWindow,
                    suppression: Some(AlertSuppression::new("b").checked(true)),
                })
                .unwrap(),
                "241301020001610000000201016201",
            ),
            // ShowAppAlert(37 = 0x25): the same, with no window nor
            // presentation.
            (
                encode(&Mutation::ShowAppAlert {
                    id: 1,
                    style: AlertStyle::Informational,
                    title: "a".into(),
                    message: String::new(),
                    buttons: Vec::new(),
                    behavior: AlertBehavior::Block,
                    suppression: Some(AlertSuppression::new("b")),
                })
                .unwrap(),
                "24250100016100000001016200",
            ),
            // AlertCompleted(20 = 0x14): id 1, button Some(0), suppressed.
            (
                encode(&Event::AlertCompleted {
                    id: 1,
                    button: Some(0),
                    suppressed: true,
                })
                .unwrap(),
                "241401010001",
            ),
            // ReloadWebView(38 = 0x26) 5; SetStandardMenuBar(39) None(1).
            (
                encode(&vec![
                    Mutation::ReloadWebView { id: WidgetId(5) },
                    Mutation::SetStandardMenuBar {
                        bar: StandardMenuBar::None,
                    },
                ])
                .unwrap(),
                "240226052701",
            ),
            // WebViewLoadFailed(38): widget 5, "u", ProcessEnded(4), "d".
            (
                encode(&Event::WebViewLoadFailed(
                    WebViewFailure::new(WidgetId(5), "u", WebViewFailureReason::ProcessEnded)
                        .detail("d"),
                ))
                .unwrap(),
                "2426050175040164",
            ),
            // NodeEventKind::LoadFailed(17 = 0x11): "u", Certificate(3), "".
            (
                encode(&NodeEventKind::LoadFailed {
                    url: "u".into(),
                    reason: WebViewFailureReason::Certificate,
                    detail: String::new(),
                })
                .unwrap(),
                "241101750300",
            ),
            // MaxRestarts(66 = 0x42) 300 (varint ac 02).
            (encode(&Prop::MaxRestarts(300)).unwrap(), "2442ac02"),
            // A context menu "", no entries, no role, Drawn(1).
            (
                encode(&{
                    let mut menu = NativeMenu::new("");
                    menu.presentation = MenuPresentation::Drawn;
                    menu
                })
                .unwrap(),
                "2400000001",
            ),
            // A toolbar: no items, overflow Native(2).
            (
                encode(&{
                    let mut toolbar = NativeToolbar::new(Vec::new());
                    toolbar.overflow = MenuPresentation::Native;
                    toolbar
                })
                .unwrap(),
                "240002",
            ),
        ];
        let got: Vec<String> = cases.iter().map(|(bytes, _)| hex(bytes)).collect();
        let want: Vec<&str> = cases.iter().map(|(_, want)| *want).collect();
        assert_eq!(got, want);
    }

    /// A message of version 12, whose alerts and windows are shorter, is
    /// refused by its version, in both directions.
    #[test]
    fn a_version_12_message_is_refused() {
        let refused = WireError::Version { found: 12 };
        let open = Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new("Old client"),
            root: NodeId(1),
        };
        let mut old = encode(&vec![open]).unwrap();
        old[0] = 12;
        assert_eq!(decode::<Vec<Op>>(&old), Err(refused.clone()));
        // AlertCompleted as version 12 had it: id 1, button Some(0).
        let old = [12, 0x14, 1, 1, 0];
        assert_eq!(decode::<Event>(&old), Err(refused));
        // Even under the current version's number its bytes are not
        // misread.
        let old = [PROTOCOL_VERSION as u8, 0x14, 1, 1, 0];
        assert!(matches!(
            decode::<Event>(&old),
            Err(WireError::Malformed(_))
        ));
    }

    /// Version 14's addition: a window hanging from a status item.
    #[test]
    fn status_item_popover_golden_bytes() {
        use crate::protocol::*;
        // StatusItem(3), then the item's id 5 as a varint.
        assert_eq!(
            hex(&encode(&WindowPlacement::StatusItem {
                id: StatusItemId(5)
            })
            .unwrap()),
            "240305"
        );
        let mut options = WindowOptions::new("");
        options.placement = WindowPlacement::StatusItem {
            id: StatusItemId(300),
        };
        let bytes = encode(&options).unwrap();
        assert_eq!(
            hex(&bytes[bytes.len() - 3..]),
            "03ac02",
            "the window's options end with the placement"
        );
        assert_eq!(decode::<WindowOptions>(&bytes).unwrap(), options);
    }

    /// `Event::ToolbarOverflowShown` (39), appended in version 14: the
    /// window's id as a varint, then the flag.
    #[test]
    fn toolbar_overflow_shown_golden_bytes() {
        use crate::protocol::*;
        let event = Event::ToolbarOverflowShown {
            window: WindowId(300),
            open: true,
        };
        let bytes = encode(&event).unwrap();
        assert_eq!(hex(&bytes), "2427ac0201");
        assert_eq!(decode::<Event>(&bytes).unwrap(), event);
    }

    /// A message of version 13, which had no status item placement, is
    /// refused by its version, in both directions.
    #[test]
    fn a_version_13_message_is_refused() {
        let refused = WireError::Version { found: 13 };
        let open = Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new("Old client"),
            root: NodeId(1),
        };
        let mut old = encode(&vec![open]).unwrap();
        old[0] = 13;
        assert_eq!(decode::<Vec<Op>>(&old), Err(refused.clone()));
        let mut old = encode(&Event::Clicked { id: WidgetId(5) }).unwrap();
        old[0] = 13;
        assert_eq!(decode::<Event>(&old), Err(refused));
    }

    /// The format is unreleased, so `TextEdit::cancelled` did not bump
    /// [`PROTOCOL_VERSION`]; a `TextEdited` encoded before it (or cut short
    /// anywhere) must be an error, never a panic or a wrong value.
    #[test]
    fn an_older_shaped_or_truncated_text_edit_is_an_error() {
        // The current version, Event::TextEdited (13), widget 5, "hello",
        // composing false, discarded_text false: no `cancelled`.
        let older = [
            PROTOCOL_VERSION as u8,
            0x0d,
            0x04,
            0x05,
            b'h',
            b'e',
            b'l',
            b'l',
            b'o',
            0x00,
            0x00,
        ];
        assert!(matches!(
            decode::<Event>(&older),
            Err(WireError::Malformed(_))
        ));
        let edit = Event::TextEdited(
            TextEdit::new(WidgetId(5), "hello")
                .composing(true)
                .cancelled(true),
        );
        let bytes = encode(&edit).unwrap();
        assert_eq!(decode::<Event>(&bytes), Ok(edit));
        for len in 0..bytes.len() {
            assert!(
                decode::<Event>(&bytes[..len]).is_err(),
                "{len} of {} bytes decoded",
                bytes.len()
            );
        }
    }

    /// A version 1 message (before WS-1 Phase D added `style` and
    /// `subtitle` to `OpenWindow`) is refused with a version error, never
    /// misread or reported as a short buffer.
    #[test]
    fn a_version_1_message_is_a_clean_version_error() {
        let mut v1 = encode(&vec![Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new("Old client"),
            root: NodeId(1),
        }])
        .unwrap();
        assert_eq!(v1[0], PROTOCOL_VERSION as u8, "the version varint");
        v1[0] = 1;
        let err = decode::<Vec<Op>>(&v1).unwrap_err();
        assert_eq!(err, WireError::Version { found: 1 });
        assert!(err
            .to_string()
            .contains(&format!("protocol version 1, expected {PROTOCOL_VERSION}")));
    }

    #[test]
    fn bad_input_is_an_error_not_a_panic() {
        let ok = encode(&Op::RemoveNode { id: NodeId(1) }).unwrap();
        let future = PROTOCOL_VERSION as u8 + 1;
        assert_eq!(
            decode::<Op>(&[future, 5, 1]),
            Err(WireError::Version {
                found: u32::from(future)
            })
        );
        assert!(matches!(
            decode::<Op>(&ok[..ok.len() - 1]),
            Err(WireError::Malformed(_))
        ));
        let mut trailing = ok.clone();
        trailing.push(0);
        assert!(matches!(
            decode::<Op>(&trailing),
            Err(WireError::Malformed(_))
        ));
        assert!(matches!(
            decode::<Op>(&[PROTOCOL_VERSION as u8, 200]),
            Err(WireError::Malformed(_))
        ));
        // Arbitrary bytes never panic the decoder.
        let mut rng = Rng(0x5EED);
        for _ in 0..2000 {
            let len = rng.below(24) as usize;
            let mut bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
            if !bytes.is_empty() {
                bytes[0] = PROTOCOL_VERSION as u8;
            }
            let _ = decode::<Vec<Op>>(&bytes);
            let _ = decode::<Vec<AppEvent>>(&bytes);
            let _ = decode::<Vec<Mutation>>(&bytes);
            let _ = decode::<Vec<Event>>(&bytes);
        }
    }

    /// xorshift64: deterministic, so a failure names its seed.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
        fn bool(&mut self) -> bool {
            self.below(2) == 0
        }
        fn f32(&mut self) -> f32 {
            (self.below(20_000) as f32 - 10_000.0) / 8.0
        }
        fn f64(&mut self) -> f64 {
            (self.below(2_000_000) as f64 - 1_000_000.0) / 64.0
        }
        fn string(&mut self) -> String {
            const PARTS: [&str; 6] = ["", "a", "héllo", "日本", "🙂", " tab\t"];
            (0..self.below(4))
                .map(|_| PARTS[self.below(PARTS.len() as u64) as usize])
                .collect()
        }
        fn node(&mut self) -> NodeId {
            NodeId(match self.below(4) {
                0 => self.below(10),
                1 => self.next(),
                2 => NodeId::RESERVED + self.below(10),
                _ => u64::MAX,
            })
        }
        fn window(&mut self) -> WindowId {
            WindowId(self.next() as u32)
        }
        fn rgba(&mut self) -> Rgba {
            let v = self.next().to_le_bytes();
            Rgba {
                r: v[0],
                g: v[1],
                b: v[2],
                a: v[3],
            }
        }
        fn color(&mut self) -> ColorValue {
            if self.bool() {
                ColorValue::Rgba(self.rgba())
            } else {
                ColorValue::System(SystemColor::Label)
            }
        }
        fn key(&mut self) -> Key {
            match self.below(4) {
                0 => {
                    Key::Character(char::from_u32(0x20 + self.below(0x2000) as u32).unwrap_or('x'))
                }
                1 => Key::F(self.below(25) as u8),
                2 => Key::Enter,
                _ => Key::PageDown,
            }
        }
        fn modifiers(&mut self) -> Modifiers {
            let mut m = Modifiers::NONE;
            for flag in [
                Modifiers::SHIFT,
                Modifiers::CONTROL,
                Modifiers::ALT,
                Modifiers::META,
            ] {
                if self.bool() {
                    m |= flag;
                }
            }
            m
        }
        fn dim(&mut self) -> Dim {
            match self.below(3) {
                0 => Dim::Auto,
                1 => Dim::Px(self.f32()),
                _ => Dim::Percent(self.f32()),
            }
        }
        fn edges(&mut self) -> Edges {
            Edges {
                left: self.f32(),
                top: self.f32(),
                right: self.f32(),
                bottom: self.f32(),
            }
        }
        fn style(&mut self) -> Style {
            Style {
                width: self.dim(),
                height: self.dim(),
                min_width: self.dim(),
                max_height: self.dim(),
                flex_grow: self.f32(),
                no_grow: false,
                flex_basis: self.dim(),
                padding: self.edges(),
                margin: self.edges(),
                gap: self.f32(),
                align_items: self.bool().then_some(Align::Stretch),
                justify_content: self.bool().then_some(Justify::SpaceEvenly),
                align_self: self.bool().then_some(Align::Center),
                font_size: self.bool().then(|| self.f32()),
                bold: self.bool(),
                font_family: FontFamily::Mono,
                text_color: self.bool().then(|| self.rgba()),
                wrap: self.bool(),
                text_align: TextAlign::Center,
                font_weight: self.bool().then(|| FontWeight(self.below(1000) as u16)),
                line_height: self.bool().then(|| self.f32()),
                // An empty token set encodes as none, so none is generated.
                tokens: Some(LayoutTokens {
                    gap: self.bool().then(|| self.length()),
                    padding: self.bool().then(|| self.insets()),
                    margin: self.bool().then(|| self.insets()),
                    row_gap: self.bool().then(|| self.length()),
                    ..LayoutTokens::default()
                })
                .filter(|t| *t != LayoutTokens::default())
                .map(Box::new),
                semantics: self.bool().then(|| {
                    Box::new(LayoutSemantics {
                        shares_cell: false,
                        alignment_rects: self.bool(),
                        grid: self.bool().then(|| GridTemplate {
                            columns: (0..self.below(4))
                                .map(|_| match self.below(3) {
                                    0 => GridColumn::fit(),
                                    1 => GridColumn::fill().align(Align::End),
                                    _ => GridColumn::new(ColumnWidth::Points(self.f32())),
                                })
                                .collect(),
                            row_gap: self.f32(),
                            collapse: if self.bool() {
                                GridCollapse::Stack
                            } else {
                                GridCollapse::Never
                            },
                        }),
                        cell: self.bool().then(|| GridCell {
                            row: self.next() as u16,
                            column: self.next() as u16,
                            span: self.next() as u16,
                            row_span: self.next() as u16,
                            justify: self.bool().then_some(Align::Baseline),
                            behind: self.bool(),
                        }),
                        grid_floor: self.bool().then(|| GridFloor {
                            leave: self.f32(),
                            less: self.f32(),
                        }),
                        // Not in the encoding (`from_semantics`).
                        scroll_clearance: Default::default(),
                    })
                }),
                ..Style::default()
            }
        }
        fn length(&mut self) -> Length {
            match self.below(3) {
                0 => Length::Points(self.f32()),
                1 => Length::Space(
                    Space::ALL[self.below(Space::ALL.len() as u64) as usize],
                    self.f32(),
                ),
                _ => Length::Metric(
                    METRIC_TOKENS[self.below(METRIC_TOKENS.len() as u64) as usize],
                    self.f32(),
                ),
            }
        }
        fn insets(&mut self) -> Insets {
            Insets {
                left: self.length(),
                top: self.length(),
                right: self.length(),
                bottom: self.length(),
            }
        }
        fn color_spec(&mut self) -> ColorSpec {
            match self.below(4) {
                0 => ColorSpec::Rgba(self.rgba()),
                1 => ColorSpec::Token(format!(
                    "{:?}",
                    ColorToken::ALL[self.below(ColorToken::ALL.len() as u64) as usize]
                )),
                2 => ColorSpec::System(SystemColor::Label),
                _ => ColorSpec::Adaptive {
                    light: self.rgba(),
                    dark: self.rgba(),
                },
            }
        }
        fn length_spec(&mut self) -> LengthSpec {
            match self.below(3) {
                0 => LengthSpec::Points(self.f32()),
                1 => LengthSpec::Space("Control".into(), self.f32()),
                _ => LengthSpec::Metric(self.string(), self.f32()),
            }
        }
        fn value(&mut self, depth: u32) -> Value {
            match self.below(if depth == 0 { 7 } else { 9 }) {
                0 => Value::Null,
                1 => Value::Bool(self.bool()),
                2 => Value::Int(self.next() as i64),
                3 => Value::Number(self.f64()),
                4 => Value::Text(self.string()),
                5 => Value::Color(self.color_spec()),
                6 => Value::Length(self.length_spec()),
                7 => Value::List((0..self.below(4)).map(|_| self.value(depth - 1)).collect()),
                _ => Value::Record(
                    (0..self.below(4))
                        .map(|_| (self.string(), self.value(depth - 1)))
                        .collect(),
                ),
            }
        }
        fn composite_kind(&mut self) -> NodeKind {
            let registry = crate::tree::composite::registry();
            if self.below(8) == 0 {
                NodeKind::Composite(CompositeKind(self.next() as u32))
            } else {
                registry[self.below(registry.len() as u64) as usize]
                    .kind
                    .node_kind()
            }
        }
        fn theme_spec(&mut self) -> ThemeSpec {
            match self.below(4) {
                0 => ThemeSpec::Inherit,
                1 => ThemeSpec::System,
                2 => ThemeSpec::Preset(ThemePreset::Fluent),
                _ => ThemeSpec::Kit(Box::default()),
            }
        }
        fn prop(&mut self) -> Prop {
            match self.below(16) {
                0 => Prop::Text(self.string()),
                1 => Prop::Value(self.f64()),
                2 => Prop::Range {
                    min: self.f64(),
                    max: self.f64(),
                },
                3 => Prop::FontSize(self.f32()),
                4 => Prop::TextColor(self.bool().then(|| self.color())),
                5 => Prop::Items((0..self.below(4)).map(|_| self.string()).collect()),
                6 => Prop::Selected(self.next() as usize),
                7 => Prop::Background(self.color()),
                8 => Prop::Material(self.bool().then_some(Material::Sidebar)),
                9 => Prop::AccessibilityRole(AccessibilityRole::Heading),
                10 => Prop::KeyEquivalent(Shortcut {
                    key: self.key(),
                    modifiers: self.modifiers(),
                }),
                11 => Prop::ButtonRole(ButtonRole::Destructive),
                12 => Prop::LineLimit(self.next() as u32),
                13 => Prop::Hidden(self.bool()),
                14 => Prop::Align(TextAlign::End),
                _ => Prop::Tooltip(self.string()),
            }
        }
        fn op(&mut self) -> Op {
            match self.below(17) {
                16 => Op::RemoveChildren {
                    id: self.node(),
                    also: (0..self.below(3)).map(|_| self.node()).collect(),
                },
                0 => Op::CreateNode {
                    id: self.node(),
                    kind: NodeKind::ALL[self.below(NodeKind::ALL.len() as u64) as usize],
                },
                1 => Op::SetProp {
                    id: self.node(),
                    prop: self.prop(),
                },
                2 => Op::SetStyle {
                    id: self.node(),
                    style: self.style(),
                },
                3 => Op::InsertChild {
                    parent: self.node(),
                    child: self.node(),
                    before: self.bool().then(|| self.node()),
                },
                4 => Op::RemoveNode { id: self.node() },
                5 => Op::Listen {
                    id: self.node(),
                    events: EventMask(self.next() as u32),
                },
                6 => Op::OpenWindow {
                    window: self.window(),
                    options: {
                        let mut o = WindowOptions::new(self.string()).size(self.f32(), self.f32());
                        o.titlebar_transparent = self.bool();
                        o
                    },
                    root: self.node(),
                },
                7 => Op::CloseWindow {
                    window: self.window(),
                },
                8 => Op::StartTimer {
                    id: self.next(),
                    ms: self.next(),
                    repeat: self.bool(),
                },
                9 => Op::StopTimer { id: self.next() },
                10 => Op::SetText {
                    id: self.node(),
                    text: self.string(),
                    seq: self.next(),
                },
                11 => Op::Focus { id: self.node() },
                12 => Op::CreateNode {
                    id: self.node(),
                    kind: self.composite_kind(),
                },
                13 => Op::SetCompositeProp {
                    id: self.node(),
                    name: self.string(),
                    value: self.value(2),
                },
                14 => Op::InsertSlotChild {
                    parent: self.node(),
                    slot: self.string(),
                    child: self.node(),
                    before: self.bool().then(|| self.node()),
                },
                _ => Op::SetTheme {
                    target: match self.below(3) {
                        0 => ThemeTarget::App,
                        1 => ThemeTarget::Window(self.window()),
                        _ => ThemeTarget::Node(self.node()),
                    },
                    theme: self.theme_spec(),
                },
            }
        }
        fn app_event(&mut self) -> AppEvent {
            match self.below(4) {
                0 => AppEvent::Node {
                    id: self.node(),
                    seq: self.next(),
                    subject: 0,
                    kind: match self.below(18) {
                        0 => NodeEventKind::Clicked,
                        1 => NodeEventKind::TextChanged {
                            text: self.string(),
                            composing: self.bool(),
                        },
                        2 => NodeEventKind::Submitted,
                        3 => NodeEventKind::Toggled(self.bool()),
                        4 => NodeEventKind::ValueChanged(self.f64()),
                        5 => NodeEventKind::SelectionChanged(self.next() as usize),
                        6 => NodeEventKind::HoverChanged(self.bool()),
                        7 => NodeEventKind::FocusChanged(self.bool()),
                        8 => NodeEventKind::KeyDown {
                            key: self.key(),
                            modifiers: self.modifiers(),
                        },
                        9 => NodeEventKind::Invoked,
                        10 => NodeEventKind::Selected(
                            (0..self.below(3)).map(|_| self.string()).collect(),
                        ),
                        11 => NodeEventKind::Activated(
                            (0..self.below(3)).map(|_| self.string()).collect(),
                        ),
                        12 => NodeEventKind::Dismissed,
                        13 => NodeEventKind::SplitChanged(crate::protocol::SplitChange::new(
                            WidgetId(self.next()),
                            vec![self.f32()],
                            vec![self.bool()],
                        )),
                        14 => NodeEventKind::Navigated(self.string()),
                        15 => NodeEventKind::TitleChanged(self.string()),
                        16 => NodeEventKind::Message(self.string()),
                        _ => NodeEventKind::LoadFailed {
                            url: self.string(),
                            reason: crate::protocol::WebViewFailureReason::TimedOut,
                            detail: self.string(),
                        },
                    },
                },
                1 => AppEvent::Window {
                    window: self.window(),
                    kind: match self.below(4) {
                        0 => WindowEventKind::CloseRequested,
                        1 => WindowEventKind::Resized {
                            width: self.f32(),
                            height: self.f32(),
                        },
                        2 => WindowEventKind::AppearanceChanged(Appearance::Dark),
                        _ => WindowEventKind::ScaleChanged(self.f32()),
                    },
                },
                2 => AppEvent::Timer { id: self.next() },
                _ => AppEvent::Rejected {
                    error: match self.below(5) {
                        3 => OpError::UnknownComposite(CompositeKind(self.next() as u32)),
                        4 => OpError::BadPropValue {
                            id: self.node(),
                            name: self.string(),
                        },
                        0 => OpError::UnknownNode(self.node()),
                        1 => OpError::CannotInsert {
                            parent: self.node(),
                            child: self.node(),
                        },
                        _ => OpError::ZeroDuration,
                    },
                    batch: (self.below(2) == 0).then(|| BatchId {
                        generation: self.next(),
                        number: self.next(),
                    }),
                    op: self.next() as u32,
                    node: (self.below(2) == 0).then(|| self.node()),
                    request: (self.below(2) == 0).then(|| self.next()),
                    lost: self.next() as u32,
                    stale: (0..self.below(3)).map(|_| self.node()).collect(),
                    name: self.string(),
                },
            }
        }
        fn mutation(&mut self) -> Mutation {
            let id = WidgetId(self.next());
            match self.below(4) {
                0 => Mutation::Create {
                    id,
                    parent: NativeParent::Window(self.window()),
                    kind: WidgetKind::Button,
                    props: (0..self.below(4)).map(|_| self.prop()).collect(),
                    before: self.bool().then(|| WidgetId(self.next())),
                },
                1 => Mutation::SetProp {
                    id,
                    prop: self.prop(),
                },
                2 => Mutation::SetFrame {
                    id,
                    frame: Rect {
                        x: self.f32(),
                        y: self.f32(),
                        width: self.f32(),
                        height: self.f32(),
                    },
                },
                _ => Mutation::Destroy { id },
            }
        }
        fn event(&mut self) -> Event {
            let id = WidgetId(self.next());
            match self.below(4) {
                0 => Event::Clicked { id },
                1 => Event::TextEdited(TextEdit::new(id, self.string())),
                2 => Event::KeyDown {
                    id,
                    key: self.key(),
                    modifiers: self.modifiers(),
                },
                _ => Event::WindowResized {
                    window: self.window(),
                    width: self.f32(),
                    height: self.f32(),
                },
            }
        }
    }

    fn round_trip<T>(value: &T)
    where
        T: Serialize + DeserializeOwned + PartialEq + fmt::Debug,
    {
        let bytes = encode(value).unwrap();
        assert_eq!(&decode::<T>(&bytes).unwrap(), value);
    }

    /// `Style` is a message on its own, not only inside `SetStyle`.
    #[test]
    fn a_style_round_trips_on_its_own() {
        let mut rng = Rng(7);
        for _ in 0..50 {
            round_trip(&rng.style());
        }
        round_trip(&Style::default());
        let mut style = Style::default();
        style.say_grow(Some(0.0));
        round_trip(&style);
    }

    /// 0 is something that a client says, and not what is there without it.
    #[test]
    fn a_style_tells_a_grow_factor_of_0_from_none() {
        for said in [None, Some(0.0), Some(2.0)] {
            let mut style = Style::default();
            style.say_grow(said);
            let there: Style = decode(&encode(&style).unwrap()).unwrap();
            assert_eq!(there.grow_said(), said);
        }
    }

    /// The listener bits are on the wire too.
    #[test]
    fn event_mask_bits_are_pinned() {
        let bits = [
            (EventMask::CLICKED, 1 << 0),
            (EventMask::TEXT, 1 << 1),
            (EventMask::SUBMITTED, 1 << 2),
            (EventMask::TOGGLED, 1 << 3),
            (EventMask::VALUE, 1 << 4),
            (EventMask::SELECTION, 1 << 5),
            (EventMask::HOVER, 1 << 6),
            (EventMask::FOCUS, 1 << 7),
            (EventMask::KEY_DOWN, 1 << 8),
            (EventMask::INVOKED, 1 << 9),
            (EventMask::ACTIVATED, 1 << 10),
            (EventMask::DISMISSED, 1 << 11),
            (EventMask::CONTENT, 1 << 12),
            (EventMask::POINTER, 1 << 13),
            (EventMask::ROWS, 1 << 14),
            (EventMask::CELLS, 1 << 15),
            (EventMask::DOWNLOADS, 1 << 16),
            (EventMask::DOWNLOADS_MISSED, 1 << 17),
        ];
        for (mask, bit) in bits {
            assert_eq!(mask.0, bit);
        }
        assert_eq!(EventMask::ALL.0, 0x2_ffff);
        assert!(!EventMask::ALL.contains(EventMask::DOWNLOADS));
        assert_eq!(EventMask::NONE.0, 0);
    }

    /// Random batches of every message family survive the round trip.
    #[test]
    fn random_batches_round_trip() {
        for seed in 1..=500u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let ops: Vec<Op> = (0..rng.below(20)).map(|_| rng.op()).collect();
            let events: Vec<AppEvent> = (0..rng.below(20)).map(|_| rng.app_event()).collect();
            let mutations: Vec<Mutation> = (0..rng.below(10)).map(|_| rng.mutation()).collect();
            let backend: Vec<Event> = (0..rng.below(10)).map(|_| rng.event()).collect();
            round_trip(&ops);
            round_trip(&events);
            round_trip(&mutations);
            round_trip(&backend);
        }
    }
}
