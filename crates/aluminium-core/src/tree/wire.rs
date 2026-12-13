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
    use crate::protocol::{ControlSize, FontFamily, Rgba, TextAlign};
    use crate::style::{Align, Dim, Edges, Justify, Style};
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
        flex_grow: f32,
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
            flex_grow,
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
            // Theme-token spacing is resolved in the core before layout and
            // is not part of the wire format: an ops client sends points.
            // (Token lengths in ops are WS-3 Phase B's `Op::SetTheme` work.)
            tokens: _,
            // WS-1 Phase D's numeric weight and line height are not on the
            // wire yet: adding them changes the encoding, which is WS-3's
            // call (a version bump). An ops client sends `bold`.
            font_weight: _,
            line_height: _,
            // The overlay layer is built by the core, never by an ops client.
            absolute: _,
            // A themed control's layout kind is builder-layer state, like
            // the tokens: not encoded.
            control_kind: _,
            // Layout-primitive semantics (alignment rects, grid tracks and
            // cells) are not on the wire yet either: the primitives move
            // below the seam in WS-3 Phase B.
            semantics: _,
        } = style.clone();
        WireStyle {
            width: dim(width),
            height: dim(height),
            min_width: dim(min_width),
            min_height: dim(min_height),
            max_width: dim(max_width),
            max_height: dim(max_height),
            flex_grow,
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
        }
        .serialize(s)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Style, D::Error> {
        let w = WireStyle::deserialize(d)?;
        Ok(Style {
            width: from_dim(w.width),
            height: from_dim(w.height),
            min_width: from_dim(w.min_width),
            min_height: from_dim(w.min_height),
            max_width: from_dim(w.max_width),
            max_height: from_dim(w.max_height),
            flex_grow: w.flex_grow,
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
            tokens: None,
            font_weight: None,
            line_height: None,
            absolute: None,
            control_kind: None,
            semantics: None,
        })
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
mod tests {
    use super::super::{
        AppEvent, EventMask, NodeEventKind, NodeId, NodeKind, Op, OpError, WindowEventKind,
        WindowOptions,
    };
    use super::*;
    use crate::protocol::{
        AccessibilityRole, Appearance, ButtonRole, ColorValue, Event, FontFamily, Key, Material,
        Modifiers, Mutation, NativeParent, Prop, Rect, Rgba, Shortcut, SystemColor, TextAlign,
        TextEdit, WidgetId, WidgetKind, WindowId,
    };
    use crate::style::{Align, Dim, Edges, Justify, Style};

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The encoding is the protocol: these bytes change only with
    /// [`PROTOCOL_VERSION`]. Each line pins one family's tags.
    #[test]
    fn golden_bytes() {
        let cases: Vec<(Vec<u8>, &str)> = vec![
            // version 4, Vec len 3, CreateNode(0) id 1 kind Label(3),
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
                "04030001030301020004ac02",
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
                "0402010200026869050201",
            ),
            // SetText(10) id 7 "a" seq 3.
            (
                encode(&Op::SetText {
                    id: NodeId(7),
                    text: "a".into(),
                    seq: 3,
                })
                .unwrap(),
                "040a07016103",
            ),
            // AppEvent::Node(0) id 3 seq 0 Clicked(0); Timer(2) 9.
            (
                encode(&vec![
                    AppEvent::Node {
                        id: NodeId(3),
                        seq: 0,
                        kind: NodeEventKind::Clicked,
                    },
                    AppEvent::Timer { id: 9 },
                ])
                .unwrap(),
                "0402000300000209",
            ),
            // AppEvent::Rejected(3), OpError::UnknownNode(0) 4.
            (
                encode(&AppEvent::Rejected {
                    error: OpError::UnknownNode(NodeId(4)),
                })
                .unwrap(),
                "04030004",
            ),
            // Mutation::Destroy(6) 5; Event::Clicked(2) 5.
            (
                encode(&Mutation::Destroy { id: WidgetId(5) }).unwrap(),
                "040605",
            ),
            (
                encode(&Event::Clicked { id: WidgetId(5) }).unwrap(),
                "040205",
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
        // grow 1, shrink 0, basis Percent(25); padding 1-4; margin 5-8;
        // gap 9; Some(Stretch 3), Some(SpaceEvenly 5), Some(Center 1);
        // Some(13.0); bold; Mono (1); Some(ff0080ff); wrap; Center;
        // Small.
        assert_eq!(
            hex(&encode(&full_style()).unwrap()),
            "040100002041020000484200010000803f020000c84201000000400000803f\
             00000000020000c8410000803f0000004000004040000080400000a0400000\
             c0400000e04000000041000010410103010501010100005041010101ff0080\
             ff010100"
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
                    "04000000000000000000000000803f00000000000000000000000000000000\
                     0000000000000000000000000000000000000000000001{tag:02x}0000000000000001"
                )
            })
            .collect();
        assert_eq!(tags, want);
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
        assert_eq!(v1[0], 4, "the version varint");
        v1[0] = 1;
        let err = decode::<Vec<Op>>(&v1).unwrap_err();
        assert_eq!(err, WireError::Version { found: 1 });
        assert!(err.to_string().contains("protocol version 1, expected 4"));
    }

    #[test]
    fn bad_input_is_an_error_not_a_panic() {
        let ok = encode(&Op::RemoveNode { id: NodeId(1) }).unwrap();
        assert_eq!(
            decode::<Op>(&[9, 5, 1]),
            Err(WireError::Version { found: 9 })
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
                ..Style::default()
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
            match self.below(12) {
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
                _ => Op::Focus { id: self.node() },
            }
        }
        fn app_event(&mut self) -> AppEvent {
            match self.below(4) {
                0 => AppEvent::Node {
                    id: self.node(),
                    seq: self.next(),
                    kind: match self.below(9) {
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
                        _ => NodeEventKind::KeyDown {
                            key: self.key(),
                            modifiers: self.modifiers(),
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
                    error: match self.below(3) {
                        0 => OpError::UnknownNode(self.node()),
                        1 => OpError::CannotInsert {
                            parent: self.node(),
                            child: self.node(),
                        },
                        _ => OpError::ZeroDuration,
                    },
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
        ];
        for (mask, bit) in bits {
            assert_eq!(mask.0, bit);
        }
        assert_eq!(EventMask::ALL.0, (1 << 9) - 1);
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
