//! The schema export: the op and event vocabulary of
//! [`aluminium_core::tree`] described as data, traced from the core's own
//! serde implementations, so bindings are generated from the core instead
//! of being copied from it by hand.
//!
//! [`registry`] traces every type reachable from [`Op`] and [`AppEvent`]
//! (the backend protocol's `Prop`, `Style`, colours, keys, ...) with
//! [serde-reflection](https://docs.rs/serde-reflection): each struct's
//! fields and each enum's variants, in wire order. [`schema_json`] wraps
//! it with the facts serde cannot see (the protocol version, the
//! [`EventMask`] bits, default values), and [`typescript`] renders the
//! JSON form of every type as TypeScript declarations.
//!
//! Both renderings are committed in `packages/aluminium-ts` (`schema.js`
//! and `wire.d.ts`); a test regenerates them and fails when they are stale
//! (`ALUMINIUM_BLESS=1` rewrites them).

use aluminium_core::cells::screen::grapheme_width;
use aluminium_core::tree::{
    AppEvent, CallbackId, CommandSpec, DialogSpec, EventMask, Op, ToastSpec, WindowOptions,
    PROTOCOL_VERSION,
};
use aluminium_core::Breakpoint;
use serde_json::{json, Value};
use serde_reflection::{
    ContainerFormat, Format, Named, Registry, Samples, Tracer, TracerConfig, VariantFormat,
};
use std::fmt::Write as _;

/// The root types a client sends and receives.
const ROOTS: [&str; 2] = ["Op", "AppEvent"];

/// Every [`EventMask`] bit, by the name of its constant. ALL covers
/// reporting only. DOWNLOADS takes over a decision and requires opting in.
pub const EVENT_MASK_BITS: [(&str, EventMask); 18] = [
    ("CLICKED", EventMask::CLICKED),
    ("TEXT", EventMask::TEXT),
    ("SUBMITTED", EventMask::SUBMITTED),
    ("TOGGLED", EventMask::TOGGLED),
    ("VALUE", EventMask::VALUE),
    ("SELECTION", EventMask::SELECTION),
    ("HOVER", EventMask::HOVER),
    ("FOCUS", EventMask::FOCUS),
    ("KEY_DOWN", EventMask::KEY_DOWN),
    ("INVOKED", EventMask::INVOKED),
    ("ACTIVATED", EventMask::ACTIVATED),
    ("DISMISSED", EventMask::DISMISSED),
    ("CONTENT", EventMask::CONTENT),
    ("POINTER", EventMask::POINTER),
    ("ROWS", EventMask::ROWS),
    ("CELLS", EventMask::CELLS),
    ("DOWNLOADS", EventMask::DOWNLOADS),
    ("DOWNLOADS_MISSED", EventMask::DOWNLOADS_MISSED),
];

/// Trace the vocabulary into a registry of every named type.
///
/// serde-reflection completes an enum's variants only when that enum is the
/// type being traced (a nested enum stays at the variants it happened to
/// visit), so every enum of the vocabulary is traced as a root, listed in
/// `trace_roots`. The list cannot silently fall behind the core: an enum
/// it misses is left incomplete and this panics naming it, and an enum
/// that gains a variant is explored in full because it is a root.
pub fn registry() -> Registry {
    // A design kit colour is a string that must parse as one.
    let mut tracer = Tracer::new(TracerConfig::default().default_string_value("#000000".into()));
    let samples = Samples::new();
    trace_roots(&mut tracer, &samples).expect("the vocabulary is traceable");
    match tracer.registry() {
        Ok(registry) => registry,
        Err(serde_reflection::Error::MissingVariants(names)) => panic!(
            "schema: enums {names:?} are not traced as roots; add them to `trace_roots` \
             (crates/aluminium-capi/src/schema.rs)"
        ),
        Err(other) => panic!("schema tracing failed: {other}"),
    }
}

/// Trace each root type in full.
fn trace_roots(tracer: &mut Tracer, samples: &Samples) -> serde_reflection::Result<()> {
    use aluminium_core::protocol::*;
    use aluminium_core::tree::composite::{
        ColorSpec, LengthSpec, ThemePreset, ThemeSpec, ThemeTarget, Value,
    };
    use aluminium_core::tree::{
        CommandGroupSpec, CommandRoleSpec, DismissalSpec, MenuEntrySpec, NativePath, NodeEventKind,
        NodeKind, OpError, ToolbarItemRoleSpec, WindowEventKind,
    };
    macro_rules! roots {
        ($($ty:ty),* $(,)?) => {
            $( tracer.trace_type::<$ty>(samples)?; )*
        };
    }
    roots!(
        Op,
        AppEvent,
        NodeKind,
        NodeEventKind,
        WindowEventKind,
        OpError,
        Prop,
        Key,
        ColorValue,
        SystemColor,
        Material,
        WindowBackground,
        WindowAppearance,
        aluminium_core::AnnouncementPriority,
        Appearance,
        FontFamily,
        Figures,
        aluminium_core::fonts::FontSource,
        ImageFit,
        TextAlign,
        ControlSize,
        ButtonStyle,
        ButtonRole,
        Truncation,
        AccessibilityRole,
        CursorKind,
        PathCommand,
        FillRule,
        LineCap,
        LineJoin,
        WindowStyle,
        WindowActivation,
        WindowPlacement,
        AlertPresentation,
        StandardMenuBar,
        MenuPresentation,
        ScrollBars,
        aluminium_core::TextTabKey,
        aluminium_core::ModalToolbar,
        aluminium_core::FocusRingVisibility,
        aluminium_core::WebKeys,
        aluminium_core::AccessibilityAction,
        WebViewFailureReason,
        aluminium_core::DownloadAnswer,
        aluminium_core::WebDownloadState,
        aluminium_core::WebDownloadFailure,
        aluminium_core::DownloadsMissedReason,
        SurfaceRole,
        Icon,
        PaneRole,
        Value,
        ColorSpec,
        LengthSpec,
        ThemeTarget,
        ThemeSpec,
        ThemePreset,
        // A `DesignKit` in `ThemeSpec::Kit`.
        aluminium_core::theme::Contrast,
        aluminium_core::theme::Easing,
        aluminium_core::theme::FocusRingStyle,
        aluminium_core::theme::kit::Density,
        aluminium_core::theme::kit::ElevationStyle,
        aluminium_core::theme::kit::RadiusStyle,
        mirror::WireDim,
        mirror::WireAlign,
        mirror::WireJustify,
        mirror::WireColumnWidth,
        // Wave 6 (protocol version 16): app-level requests and their specs.
        AlertStyle,
        AlertBehavior,
        DialogPresentation,
        FileDialogKind,
        DismissalSpec,
        CommandRoleSpec,
        CommandGroupSpec,
        MenuEntrySpec,
        ToolbarItemRoleSpec,
        ToolbarPlacement,
        // Wave 6: a file-dialog path, without loss.
        NativePath,
        // Wave 6: pointer events a composite asks for (`EventMask::POINTER`).
        PointerButton,
        PointerPhase,
        // Wave 6: tables.
        TableSemantics,
        TableSelection,
        RowActivation,
        TableStyle,
        RowSeparators,
        SortDirection,
        // Wave 6: pickers.
        DateParts,
        DateStyle,
        ColorUpdate,
        // Wave 6: cell grids.
        CellEdit,
        CellColor,
        Ansi,
        CursorShape,
        Underline,
        CellInput,
        CellPointerAction,
    );
    Ok(())
}

/// The enums `Style` encodes through (private to the core's wire module):
/// mirrored here so they can be traced as roots under the same names. The
/// core encodes them variant for variant from the public `Dim`, `Align` and
/// `Justify`, which are exhaustive enums: the matches below stop compiling
/// when one gains or loses a variant, which is when a mirror needs an
/// update (as does the core's, with a protocol version bump).
mod mirror {
    use aluminium_core::style::{Align, Dim, Justify};

    #[allow(dead_code)]
    fn in_sync(dim: Dim, align: Align, justify: Justify) {
        match dim {
            Dim::Auto | Dim::Px(_) | Dim::Percent(_) => {}
        }
        match align {
            Align::Start | Align::Center | Align::End | Align::Stretch | Align::Baseline => {}
        }
        match justify {
            Justify::Start
            | Justify::Center
            | Justify::End
            | Justify::SpaceBetween
            | Justify::SpaceAround
            | Justify::SpaceEvenly => {}
        }
    }

    #[derive(serde::Deserialize)]
    #[allow(dead_code)]
    pub enum WireDim {
        Auto,
        Px(f32),
        Percent(f32),
    }

    #[derive(serde::Deserialize)]
    #[allow(dead_code)]
    pub enum WireAlign {
        Start,
        Center,
        End,
        Stretch,
        Baseline,
    }

    #[derive(serde::Deserialize)]
    #[allow(dead_code)]
    pub enum WireColumnWidth {
        Fit,
        Fill(f32),
        Points(f32),
    }

    #[derive(serde::Deserialize)]
    #[allow(dead_code)]
    pub enum WireJustify {
        Start,
        Center,
        End,
        SpaceBetween,
        SpaceAround,
        SpaceEvenly,
    }
}

/// The variant names of an enum in the registry, in wire (tag) order.
pub fn variants<'a>(registry: &'a Registry, name: &str) -> Vec<&'a str> {
    match registry.get(name) {
        Some(ContainerFormat::Enum(variants)) => {
            variants.values().map(|v| v.name.as_str()).collect()
        }
        _ => Vec::new(),
    }
}

/// The whole schema as a JSON value.
pub fn schema() -> Value {
    let registry = registry();
    let mask: serde_json::Map<String, Value> = EVENT_MASK_BITS
        .iter()
        .map(|(name, bits)| (name.to_string(), json!(bits.0)))
        .collect();
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "roots": ROOTS,
        "nodeKinds": variants(&registry, "NodeKind"),
        "props": variants(&registry, "Prop"),
        "nodeEvents": variants(&registry, "NodeEventKind"),
        "windowEvents": variants(&registry, "WindowEventKind"),
        "eventMask": mask,
        "composites": composites(),
        // What a cell grid counts as no cell and as two, for a client that
        // counts columns itself (a terminal).
        "cellWidths": {
            "zero": cell_widths(0),
            "wide": cell_widths(2),
            // The characters that a variation selector after them gives
            // `cells` they do not have alone.
            "selected": [
                { "selector": 0xfe0f, "cells": 2, "of": selected_cells('\u{fe0f}', 2) },
                { "selector": 0xfe0e, "cells": 1, "of": selected_cells('\u{fe0e}', 1) },
                { "selector": 0xfe01, "cells": 2, "of": selected_cells('\u{fe01}', 2) },
            ],
            // The Khmer letters that take no cell under another one.
            "khmerSubscript": khmer_subscripts(),
        },
        // How many rows a list builds before it is told that it is long.
        "longList": aluminium_core::components::content::LONG_LIST,
        "capabilities": capabilities(),
        // How a composite's events and widget props are named in an API:
        // `{ event: { handler, mask } }` and `{ prop: name }`.
        "handlers": crate::ui::HANDLERS
            .iter()
            .map(|(event, handler, mask, ..)| {
                (event.to_string(), json!({ "handler": handler, "mask": mask }))
            })
            .collect::<serde_json::Map<_, _>>(),
        "clientProps": crate::ui::CLIENT_PROPS
            .iter()
            .map(|(wire, api, ..)| (wire.to_string(), json!(api)))
            .collect::<serde_json::Map<_, _>>(),
        "nodeIdReserved": aluminium_core::tree::NodeId::RESERVED.to_string(),
        "breakpoints": {
            "medium": first_width(Breakpoint::Medium),
            "expanded": first_width(Breakpoint::Expanded),
        },
        "defaults": {
            "style": serde_json::to_value(aluminium_core::style::Style::default())
                .expect("Style serialises"),
            "windowOptions": serde_json::to_value(WindowOptions::new(""))
                .expect("WindowOptions serialises"),
            "alertOptions": serde_json::to_value(aluminium_core::protocol::AlertOptions::default())
                .expect("AlertOptions serialises"),
            "designKit": serde_json::to_value(aluminium_core::theme::DesignKit::new(""))
                .expect("DesignKit serialises"),
            // Each as an object of its name and value.
            "props": spec(aluminium_core::tree::prop_defaults().to_vec()),
            "command": spec(CommandSpec::new("", "", CallbackId(0))),
            "toast": spec(ToastSpec::new("", "")),
            "dialog": spec(DialogSpec::new("", Vec::new())),
            "fileDialog": spec(aluminium_core::protocol::FileDialogOptions::default()),
        },
        "tokens": tokens(),
        "shortcuts": shortcuts(),
        "icons": aluminium_core::protocol::Icon::ALL.iter().map(|i| i.name()).collect::<Vec<_>>(),
        "registry": serde_json::to_value(&registry).expect("registry serialises"),
    })
}

/// How a shortcut is written (`aluminium_core::tree::composite::keys`): the
/// bit of each modifier, `null` for the platform's primary one, and each named
/// key as it is on the wire.
fn shortcuts() -> Value {
    use aluminium_core::tree::composite::keys;
    let modifiers = keys::MODIFIERS.iter().map(|(name, bit)| {
        let bit = (*name != "primary").then(|| spec(bit));
        (name.to_string(), bit.unwrap_or_default())
    });
    let named = keys::KEYS.iter();
    json!({
        "modifiers": modifiers.collect::<serde_json::Map<_, _>>(),
        "keys": named.map(|(name, key)| (name.to_string(), spec(key))).collect::<serde_json::Map<_, _>>(),
        "functionKeys": keys::FUNCTION_KEYS,
    })
}

fn spec(value: impl serde::Serialize) -> Value {
    serde_json::to_value(value).expect("a spec serialises")
}

/// The characters a cell grid gives `width` cells, as `first-last` code
/// points in decimal, joined with commas: the core's own rule
/// ([`grapheme_width`]), so
/// a client's columns are the grid's. From U+00A0: what is below is one
/// cell, or a control.
fn cell_widths(width: usize) -> String {
    ranges_of('\u{a0}', char::MAX, |c| {
        grapheme_width(&c.to_string()) == width
    })
}

/// The characters that take `cells` before `selector`, and not alone.
fn selected_cells(selector: char, cells: usize) -> String {
    ranges_of('\u{20}', char::MAX, |c| {
        let alone = grapheme_width(&c.to_string());
        alone != cells && grapheme_width(&format!("{c}{selector}")) == cells
    })
}

/// The Khmer letters that share their cell with the one they go under.
fn khmer_subscripts() -> String {
    ranges_of('\u{1780}', '\u{17af}', |c| {
        grapheme_width(&format!("\u{1780}\u{17d2}{c}")) == 1
    })
}

/// The characters from `first` to `last` that `f` picks, as
/// [`cell_widths`] writes them.
fn ranges_of(first: char, last: char, f: impl Fn(char) -> bool) -> String {
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for c in (first..=last).filter(|c| f(*c)) {
        match ranges.last_mut() {
            Some((_, last)) if *last + 1 == c as u32 => *last = c as u32,
            _ => ranges.push((c as u32, c as u32)),
        }
    }
    let ranges: Vec<String> = ranges.iter().map(|(a, b)| format!("{a}-{b}")).collect();
    ranges.join(",")
}

/// The names of what a backend may support (the core's `Capabilities`).
pub fn capabilities() -> Vec<String> {
    match spec(aluminium_core::Capabilities::default()) {
        Value::Object(fields) => fields.keys().cloned().collect(),
        _ => unreachable!("Capabilities is a struct"),
    }
}

/// The theme tokens by group, by the names the wire takes.
fn tokens() -> Value {
    use aluminium_core::theme::{ColorToken, Space};
    use aluminium_core::tree::composite::metric_tokens;
    json!({
        "colors": ColorToken::ALL.iter().map(|t| format!("{t:?}")).collect::<Vec<_>>(),
        "spaces": Space::ALL.iter().map(|t| format!("{t:?}")).collect::<Vec<_>>(),
        "metrics": metric_tokens().iter().map(|t| format!("{t:?}")).collect::<Vec<_>>(),
    })
}

/// The smallest whole width that is in `breakpoint`.
fn first_width(breakpoint: Breakpoint) -> u32 {
    (0..100_000)
        .find(|w| Breakpoint::from_width(*w as f32) == breakpoint)
        .expect("breakpoint reachable")
}

/// [`schema`] as pretty JSON.
pub fn schema_json() -> String {
    serde_json::to_string_pretty(&schema()).expect("schema serialises")
}

/// `schema.js`: the schema as an ES module, for the JS package.
pub fn schema_module() -> String {
    format!(
        "// Generated by aluminium-capi from the core's types; do not edit.\n\
         // Regenerate: ALUMINIUM_BLESS=1 cargo test -p aluminium-capi --test generated\n\
         export const schema = {};\n",
        schema_json()
    )
}

/// `wire.d.ts`: the JSON form of every type of the vocabulary.
pub fn typescript() -> String {
    let registry = registry();
    let mut out = String::from(
        "// Generated by aluminium-capi from the core's types; do not edit.\n\
         // Regenerate: ALUMINIUM_BLESS=1 cargo test -p aluminium-capi --test generated\n\
         //\n\
         // The JSON form of the tree-ops vocabulary (`aluminium_core::tree`):\n\
         // what a host sends as an op batch (`Op[]`) and receives as an event\n\
         // batch (`AppEvent[]`). Enums are externally tagged: a unit variant\n\
         // is its name, any other variant `{ Name: payload }`.\n",
    );
    for (name, container) in &registry {
        out.push('\n');
        match container {
            ContainerFormat::UnitStruct => {
                let _ = writeln!(out, "export type {name} = null;");
            }
            ContainerFormat::NewTypeStruct(inner) => {
                let _ = writeln!(out, "export type {name} = {};", ts(inner));
            }
            ContainerFormat::TupleStruct(items) => {
                let _ = writeln!(out, "export type {name} = {};", tuple(items));
            }
            ContainerFormat::Struct(fields) => {
                let _ = writeln!(out, "export interface {name} {}", object(fields, ""));
            }
            ContainerFormat::Enum(variants) => {
                let _ = writeln!(out, "export type {name} =");
                for Named { name: v, value } in variants.values() {
                    let _ = writeln!(out, "  | {}", variant(v, value));
                }
                out.pop();
                out.push_str(";\n");
            }
        }
    }
    out
}

fn variant(name: &str, value: &VariantFormat) -> String {
    match value {
        VariantFormat::Unit => format!("'{name}'"),
        VariantFormat::NewType(inner) => format!("{{ {name}: {} }}", ts(inner)),
        VariantFormat::Tuple(items) => format!("{{ {name}: {} }}", tuple(items)),
        VariantFormat::Struct(fields) => format!("{{ {name}: {} }}", object(fields, "  ")),
        VariantFormat::Variable(_) => unreachable!("normalised registry"),
    }
}

fn object(fields: &[Named<Format>], indent: &str) -> String {
    if fields.is_empty() {
        return "{}".into();
    }
    let mut out = String::from("{\n");
    for Named { name, value } in fields {
        let _ = writeln!(out, "{indent}  {name}: {};", ts(value));
    }
    out.push_str(indent);
    out.push('}');
    out
}

fn tuple(items: &[Format]) -> String {
    let items: Vec<String> = items.iter().map(ts).collect();
    format!("[{}]", items.join(", "))
}

fn ts(format: &Format) -> String {
    match format {
        Format::TypeName(name) => name.clone(),
        Format::Unit => "null".into(),
        Format::Bool => "boolean".into(),
        Format::I8
        | Format::I16
        | Format::I32
        | Format::I64
        | Format::I128
        | Format::U8
        | Format::U16
        | Format::U32
        | Format::U64
        | Format::U128
        | Format::F32
        | Format::F64 => "number".into(),
        Format::Char | Format::Str => "string".into(),
        Format::Bytes => "number[]".into(),
        Format::Option(inner) => format!("{} | null", ts(inner)),
        Format::Seq(inner) => match &**inner {
            Format::Option(_) => format!("({})[]", ts(inner)),
            _ => format!("{}[]", ts(inner)),
        },
        Format::Map { key, value } => format!("Record<{}, {}>", ts(key), ts(value)),
        Format::Tuple(items) => tuple(items),
        Format::TupleArray { content, size } => tuple(&vec![(**content).clone(); *size]),
        Format::Variable(_) => unreachable!("normalised registry"),
    }
}

/// The composite kinds (`tree::composite`): each one's tag, props, slots
/// and events, for generated bindings.
pub fn composites() -> Value {
    use aluminium_core::tree::composite::{registry, PropDefault, PropType};
    let default = |d: PropDefault| match d {
        PropDefault::Null => Value::Null,
        PropDefault::Bool(b) => json!(b),
        PropDefault::Int(i) => json!(i),
        PropDefault::Number(n) => json!(n),
        PropDefault::Text(t) => json!(t),
        _ => Value::Null,
    };
    /// A records type's fields, each with its own fields if it holds
    /// records.
    fn fields_json(ty: PropType) -> Vec<Value> {
        ty.fields()
            .iter()
            .map(|f| {
                json!({
                    "name": f.name,
                    "type": f.ty.name(),
                    "required": f.required,
                    "fields": fields_json(f.ty),
                })
            })
            .collect()
    }
    let kinds: Vec<Value> = registry()
        .iter()
        .map(|spec| {
            let props: Vec<Value> = spec
                .props
                .iter()
                .map(|p| {
                    json!({
                        "name": p.name,
                        "type": p.ty.name(),
                        "names": p.ty.names(),
                        "fields": fields_json(p.ty),
                        "default": default(p.default),
                        "bound": p.bound,
                        "stream": p.stream,
                        "required": p.required,
                        "reportedBy": crate::ui::reported_by(spec, p),
                        "doc": p.doc,
                    })
                })
                .collect();
            let slots: Vec<Value> = spec
                .slots
                .iter()
                .map(|s| json!({ "name": s.name, "single": s.single, "aside": s.aside, "doc": s.doc }))
                .collect();
            json!({
                "name": spec.name,
                "tag": spec.kind.0,
                "builder": spec.builder,
                "doc": spec.doc,
                "props": props,
                "slots": slots,
                "events": spec.events,
                "clientProps": spec.client_props,
                "outerLayout": spec.outer_layout,
                "contextMenu": spec.context_menu,
                "record": spec.record,
            })
        })
        .collect();
    Value::Array(kinds)
}
