//! The JS package's `ui` namespace, generated from the composite registry:
//! one component per kind ([`ui_module`], `ui.js`) and its props
//! ([`ui_types`], `ui.d.ts`). A new kind appears in both without code
//! written for it.
//!
//! The components are thin: `component('Form')` in `index.js` reads the
//! kind's props, slots and events from `schema.js` when it is first used.
//! Nothing here repeats a default; the ones in the documentation comments
//! are read from the registry too.

use aluminium_core::tree::composite::{
    registry, CompositeSpec, FieldSpec, PropDefault, PropSpec, PropType, SlotSpec,
};
use serde_reflection::{ContainerFormat, Format, Named, Registry, VariantFormat};
use std::fmt::Write as _;

/// A kind whose component is written by hand.
pub struct Adapter {
    pub name: &'static str,
    /// The module it is in, without its extension.
    pub module: &'static str,
    /// The props, slots and events the module declares itself: the rest is
    /// generated, as `<Name>BaseProps`.
    pub own: &'static [&'static str],
}

/// Kinds without a generated component: their items are JS objects and
/// their cells closures, or they take frames, which only an adapter
/// written by hand can turn into records and ops (WAVE6.md §8.2, ruling 3).
pub const ADAPTERS: [Adapter; 3] = [
    Adapter {
        name: "List",
        module: "rows",
        own: &[
            "items",
            "rows",
            "selection",
            "selected",
            "accessoryKeys",
            "accessory",
            "scrollTo",
        ],
    },
    Adapter {
        name: "Table",
        module: "rows",
        own: &[
            "columns",
            "items",
            "rows",
            "selection",
            "selected",
            "sortMode",
            "sort",
            "layout",
            "scrollTo",
        ],
    },
    Adapter {
        name: "CellGrid",
        module: "cells",
        own: &["contextMenu"],
    },
];

/// The adapter of the kind `name`, if a component written by hand has it.
pub fn adapter(name: &str) -> Option<&'static Adapter> {
    ADAPTERS.iter().find(|a| a.name == name)
}

/// How each composite event reaches an app: the event, the handler prop's
/// name, the [`EventMask`](aluminium_core::tree::EventMask) bit that asks
/// for it, the handler's parameters in TypeScript, and when it runs.
pub const HANDLERS: [(&str, &str, &str, &str, &str); 25] = [
    (
        "DownloadRequested",
        "onDownload",
        "DOWNLOADS",
        "request: DownloadRequest",
        "Choose a download destination.",
    ),
    (
        "DownloadChanged",
        "onDownload",
        "DOWNLOADS",
        "request: DownloadRequest",
        "The listener registered with request.onChange receives progress and the result.",
    ),
    (
        "TextChanged",
        "onInput",
        "TEXT",
        "text: string",
        "The user changed the text.",
    ),
    (
        "Submitted",
        "onSubmit",
        "SUBMITTED",
        "",
        "Return was pressed in the field.",
    ),
    (
        "Toggled",
        "onToggle",
        "TOGGLED",
        "on: boolean",
        "The user switched it.",
    ),
    (
        "ValueChanged",
        "onChange",
        "VALUE",
        "value: number",
        "The user changed the value.",
    ),
    (
        "SelectionChanged",
        "onSelect",
        "SELECTION",
        "index: number",
        "The user chose an item, by its index.",
    ),
    ("Invoked", "onInvoke", "INVOKED", "", "It was pressed."),
    (
        "FocusChanged",
        "onFocus",
        "FOCUS",
        "focused: boolean",
        "It gained (`true`) or lost (`false`) the keyboard focus.",
    ),
    (
        "Selected",
        "onSelect",
        "SELECTION",
        "keys: string[]",
        "The user changed the selection.",
    ),
    (
        "Activated",
        "onActivate",
        "ACTIVATED",
        "keys: string[]",
        "Items were opened: a double-click, or Return.",
    ),
    (
        "Dismissed",
        "onDismiss",
        "DISMISSED",
        "",
        "The user closed it.",
    ),
    (
        "SplitChanged",
        "onSplitChange",
        "CONTENT",
        "change: SplitChange",
        "The user moved a divider or collapsed a pane.",
    ),
    (
        "Navigated",
        "onNavigate",
        "CONTENT",
        "url: string",
        "The page went to another address. Keep the displayed address separate from `url`. \
         Writing a changed address back to `url` resets download panel counts and refusals. \
         Each new WebView starts fresh. Reuse the current view for new-window requests to keep its counts and decisions.",
    ),
    (
        "TitleChanged",
        "onTitleChange",
        "CONTENT",
        "title: string",
        "The page's title changed.",
    ),
    (
        "Message",
        "onMessage",
        "CONTENT",
        "text: string",
        "The page's script posted a message.",
    ),
    (
        "LoadFailed",
        "onLoadFailed",
        "CONTENT",
        "failure: LoadFailure",
        "The page did not load.",
    ),
    (
        "DownloadsMissed",
        "onDownloadsMissed",
        "DOWNLOADS_MISSED",
        "missed: DownloadsMissed",
        "Downloads that the page asked for will not come. Without a handler they are a line on stderr.",
    ),
    (
        "DateChanged",
        "onChange",
        "VALUE",
        "value: string",
        "The user chose another value, given as `value` is written.",
    ),
    (
        "ColorChanged",
        "onChange",
        "VALUE",
        "value: string, final: boolean",
        "The user chose a colour, given as `value` is written. It is `final` when they have let go: a drag reports each step before that.",
    ),
    (
        "SortRequested",
        "onSort",
        "ROWS",
        "sort: TableSort",
        "The user chose a column's sort.",
    ),
    (
        "ColumnsChanged",
        "onColumnsChange",
        "ROWS",
        "columns: ColumnWidth[]",
        "The user resized or moved columns.",
    ),
    (
        "CellInput",
        "onInput",
        "CELLS",
        "input: CellInput",
        "What the user typed, pasted or pointed at.",
    ),
    (
        "CellsResized",
        "onResize",
        "CELLS",
        "size: CellSize",
        "How many whole cells fit.",
    ),
    (
        "CellsCleared",
        "onClear",
        "CELLS",
        "",
        "The user chose Clear: the grid is empty.",
    ),
];

/// The event that says a picker was emptied: its handler is the one for a
/// new value, which gets `null`.
fn clears(spec: &CompositeSpec, event: &str) -> bool {
    event == "TextChanged" && spec.events.contains(&"DateChanged")
}

/// The prop each widget prop of a composite (`Op::SetProp`) is in JS.
pub const CLIENT_PROPS: [(&str, &str, &str, &str); 8] = [
    (
        "Hidden",
        "hidden",
        "boolean",
        "Hide the view; it keeps no space.",
    ),
    ("Tooltip", "tooltip", "string", "Hover tooltip."),
    (
        "AccessibilityLabel",
        "a11yLabel",
        "string",
        "The accessible name.",
    ),
    (
        "AccessibilityHelp",
        "a11yHelp",
        "string",
        "A longer description for assistive technology.",
    ),
    (
        "AccessibilityHidden",
        "a11yHidden",
        "boolean",
        "Leave it out of the accessibility tree.",
    ),
    (
        "AccessibilityIdentifier",
        "testId",
        "string",
        "A stable identifier for UI tests.",
    ),
    (
        "AccessibilitySelected",
        "a11ySelected",
        "boolean",
        "Announce it as selected.",
    ),
    (
        "AccessibilityRequired",
        "a11yRequired",
        "boolean",
        "Announce it as required.",
    ),
];

const HEADER: &str =
    "// Generated by aluminium-capi from the core's composite kinds; do not edit.\n\
     // Regenerate: ALUMINIUM_BLESS=1 cargo test -p aluminium-capi --test generated\n";

/// The kinds with a generated component, in registry order.
pub fn generated() -> impl Iterator<Item = &'static CompositeSpec> {
    registry()
        .iter()
        .copied()
        .filter(|s| adapter(s.name).is_none())
}

/// The two-way or one-way event of a bound prop, if the user can change it.
pub(crate) fn reported_by(spec: &CompositeSpec, prop: &PropSpec) -> Option<&'static str> {
    let candidates: &[&'static str] = match prop.ty {
        _ if !prop.bound => &[],
        PropType::Text | PropType::OptText if spec.events.contains(&"DateChanged") => {
            &["DateChanged"]
        }
        PropType::Text if spec.events.contains(&"ColorChanged") => &["ColorChanged"],
        PropType::Bool => &["Toggled"],
        PropType::Number => &["ValueChanged"],
        PropType::Int => &["SelectionChanged"],
        PropType::Text | PropType::OptText => &["Selected", "TextChanged"],
        PropType::TextList => &["Selected"],
        _ => &[],
    };
    candidates.iter().copied().find(|e| spec.events.contains(e))
}

/// `ui.js`.
pub fn ui_module() -> String {
    let mut out = format!(
        "{HEADER}//\n\
         // The design-system components, one per composite kind: `import {{ ui }} from\n\
         // '@able.online/aluminium'`. Each takes `(props, ...children)`; ui.d.ts documents them.\n\n\
         import {{ component }} from './index.js';\n\n\
         export {{ ThemeScope }} from './index.js';\n\n"
    );
    for spec in generated() {
        let _ = writeln!(out, "export const {0} = component('{0}');", spec.name);
    }
    for a in ADAPTERS {
        let _ = writeln!(out, "export {{ {} }} from './{}.js';", a.name, a.module);
    }
    out
}

/// `ui.d.ts`.
pub fn ui_types() -> String {
    let mut out = format!(
        "{HEADER}//\n\
         // The design-system components: `import {{ ui }} from '@able.online/aluminium'`. A prop\n\
         // takes a value, or a signal or closure to follow; one documented \"Two-way\"\n\
         // also writes the user's change back to a signal. Children that are `null`,\n\
         // `undefined` or `false` are left out.\n\n\
         import type {{\n  Alignment,\n  Bound,\n  Dynamic,\n  Edges,\n  Handle,\n  InsetsValue,\n  LengthValue,\n  \
         DownloadsMissed,\n  LoadFailure,\n  MenuEntry,\n  Size,\n  Slot,\n  SlotChild,\n  SplitChange,\n  ThemeColor,\n  View,\n}} from './index.js';\n\n\
         export {{ ThemeScope }} from './index.js';\n\n"
    );
    icons(&mut out);
    out.push_str(LAYOUT_PROPS);
    for spec in registry() {
        match adapter(spec.name) {
            Some(adapter) => base_props(&mut out, spec, adapter),
            None => component(&mut out, spec),
        }
    }
    out
}

/// The kinds whose component in `@able.online/aluminium-react` is written by hand.
const NOT_IN_REACT: [&str; 2] = ["List", "Table"];

fn in_react() -> impl Iterator<Item = &'static CompositeSpec> {
    registry()
        .iter()
        .copied()
        .filter(|s| !NOT_IN_REACT.contains(&s.name))
}

/// `ui.js` of `@able.online/aluminium-react`.
pub fn react_module() -> String {
    let mut out = format!(
        "{HEADER}//\n\
         // The design-system components for React, one per composite kind.\n\n\
         import {{ host }} from './host.js';\n\n"
    );
    for spec in in_react() {
        let _ = writeln!(out, "export const {0} = host('{0}');", spec.name);
    }
    out
}

/// `ui.d.ts` of `@able.online/aluminium-react`: the props are those of `ui.d.ts` in the
/// `@able.online/aluminium` package, made React's by one type (`types.d.ts`).
pub fn react_types() -> String {
    let mut out = format!(
        "{HEADER}//\n\
         // The design-system components for React. Their props are those of the\n\
         // `@able.online/aluminium` package, which documents them (`ui.d.ts` there).\n\n\
         import type {{ ui }} from '@able.online/aluminium';\n\
         import type {{ Leaf, Parent, TextOf }} from './types.js';\n"
    );
    for spec in in_react() {
        let name = spec.name;
        let two_way: Vec<String> = spec
            .props
            .iter()
            .filter(|p| reported_by(spec, p).is_some())
            .map(|p| format!("'{}'", p.name))
            .collect();
        let children = matches!(spec.slots, [slot] if !slot.aside);
        let host = match name {
            "Text" => "TextOf",
            _ if children => "Parent",
            _ => "Leaf",
        };
        let more = match two_way.is_empty() {
            true => String::new(),
            false => format!(", {}", two_way.join(" | ")),
        };
        let _ = writeln!(
            out,
            "\n/** {} */\nexport const {name}: {host}<ui.{name}Props{more}>;",
            component_doc(spec)
        );
    }
    out
}

/// The generated part of the props of a component written by hand.
fn base_props(out: &mut String, spec: &CompositeSpec, adapter: &Adapter) {
    let name = spec.name;
    let own = |n: &str| adapter.own.contains(&n);
    let _ = writeln!(
        out,
        "\n/** The props of {{@link {name}}} that `{name}Props` adds the rest to. */\n\
         export interface {name}BaseProps extends CommonProps, LayoutProps {{"
    );
    for p in spec.props.iter().filter(|p| !p.stream && !own(p.name)) {
        prop(out, spec, p);
    }
    client_props(out, spec);
    for s in spec.slots.iter().filter(|s| !own(s.name)) {
        slot(out, s);
    }
    let _ = writeln!(
        out,
        "}}\n\nexport {{ {name}, type {name}Props }} from './{}.js';",
        adapter.module
    );
}

fn client_props(out: &mut String, spec: &CompositeSpec) {
    for (wire, api, ty, doc) in CLIENT_PROPS {
        if spec.client_props.contains(&wire) && spec.prop(api).is_none() {
            let _ = writeln!(out, "  /** {doc} */\n  {api}?: Dynamic<{ty}>;");
        }
    }
}

fn slot(out: &mut String, s: &SlotSpec) {
    let ty = if s.single { "SlotChild" } else { "Slot" };
    let _ = writeln!(out, "  /** {} */\n  {}?: {ty};", doc(s.doc), s.name);
}

fn icons(out: &mut String) {
    out.push_str(
        "/** A standard icon: the platform's symbol where it has one, else a drawn one. */\n\
         export type IconName =\n",
    );
    for icon in aluminium_core::protocol::Icon::ALL {
        let _ = writeln!(out, "  | '{}'", icon.name());
    }
    out.pop();
    out.push_str(";\n\n");
}

/// The names in [`LAYOUT_PROPS`]' `LayoutProps`.
const LAYOUT_NAMES: [&str; 10] = [
    "width",
    "height",
    "minWidth",
    "minHeight",
    "maxWidth",
    "maxHeight",
    "margin",
    "grow",
    "shrink",
    "alignSelf",
];

const LAYOUT_PROPS: &str = "\
/** Props of every component. */
export interface CommonProps {
  /** Identifies it among its siblings when a slot's children change. */
  key?: string | number;
}

/** How a component is placed in what holds it. */
export interface LayoutProps {
  width?: Dynamic<Size | undefined>;
  height?: Dynamic<Size | undefined>;
  minWidth?: Dynamic<Size>;
  minHeight?: Dynamic<Size>;
  maxWidth?: Dynamic<Size>;
  maxHeight?: Dynamic<Size>;
  /** Space around it. */
  margin?: Dynamic<Edges>;
  /** Its share of the space left along the stack (`true` for 1). A view that
   *  fills its space by default (a list, a table, a web view) does so while this
   *  and its size along the stack are not given; 0 is given. */
  grow?: Dynamic<number | boolean | undefined>;
  /** How much it gives way when the stack is too small. */
  shrink?: Dynamic<number>;
  /** Its own alignment across the stack. */
  alignSelf?: Dynamic<Alignment>;
}
";

fn component(out: &mut String, spec: &CompositeSpec) {
    let name = spec.name;
    let has_view = !spec.client_props.is_empty();
    let streams: Vec<&PropSpec> = spec.props.iter().filter(|p| p.stream).collect();
    let handle = if streams.is_empty() {
        "Handle".to_string()
    } else {
        format!("{name}Handle")
    };
    out.push('\n');
    // A kind's own prop of a name wins over the layout one.
    let own: Vec<String> = LAYOUT_NAMES
        .iter()
        .filter(|n| spec.prop(n).is_some())
        .map(|n| format!("'{n}'"))
        .collect();
    let layout = match (spec.outer_layout, own.is_empty()) {
        (false, _) => String::new(),
        (true, true) => ", LayoutProps".into(),
        (true, false) => format!(", Omit<LayoutProps, {}>", own.join(" | ")),
    };
    let _ = writeln!(
        out,
        "/** Props of {{@link {name}}}. */\nexport interface {name}Props extends CommonProps{layout} {{"
    );
    if name == "WebView" {
        out.push_str("  downloadLimits?: import('./index.js').DownloadLimits;\n  downloadStrings?: import('./index.js').DownloadStrings;\n  onDownload?: import('./index.js').DownloadHandler;\n");
    }
    for p in spec.props.iter().filter(|p| !p.stream) {
        prop(out, spec, p);
    }
    client_props(out, spec);
    if spec.context_menu {
        // Where something is selected, the menu is opened for it.
        let (what, keys) = match spec.events.contains(&"Selected") {
            true => ("of a row, whose key its handlers get", "<string[]>"),
            false => ("a secondary click opens", ""),
        };
        let _ = writeln!(
            out,
            "  /** The menu {what}. */\n  \
             contextMenu?: Dynamic<readonly MenuEntry{keys}[]>;"
        );
    }
    // A slot is a prop, unless it is the one main slot: that takes children.
    let main = match spec.slots {
        [s] if !s.aside => Some(s),
        _ => None,
    };
    if main.is_none() {
        for s in spec.slots {
            slot(out, s);
        }
    }
    for event in spec.events.iter().filter(|e| !clears(spec, e)) {
        if matches!(*event, "DownloadRequested" | "DownloadChanged") {
            continue;
        }
        let (_, handler, _, params, doc) = handler(event);
        let _ = writeln!(
            out,
            "  /** {doc} */\n  {handler}?: ({}) => void;",
            if *event == "Selected" && selects_one(spec) {
                "key: string | null"
            } else if spec.events.iter().any(|e| clears(spec, e)) {
                "value: string | null"
            } else {
                params
            }
        );
    }
    if has_view {
        let _ = writeln!(
            out,
            "  /** For acting on it from outside its props. */\n  handle?: {handle};"
        );
    }
    out.push_str("}\n");

    if !streams.is_empty() {
        let _ = writeln!(
            out,
            "\n/** Acts on a {{@link {name}}}: make one with `{name}.handle()`. */\n\
             export interface {handle} extends Handle {{"
        );
        for p in &streams {
            let parameter = match p.ty {
                PropType::Bool => "",
                _ => "text: string",
            };
            let _ = writeln!(
                out,
                "  /** {} */\n  {}({parameter}): void;",
                doc(p.doc),
                p.name
            );
        }
        out.push_str("}\n");
    }

    let _ = writeln!(out, "\n/** {} */", component_doc(spec));
    let props = format!("props: {name}Props");
    match main {
        Some(s) if s.single => {
            let _ = writeln!(
                out,
                "export function {name}({props}, {}: SlotChild): View;",
                s.name
            );
        }
        Some(s) => {
            let _ = writeln!(
                out,
                "export function {name}({props}, ...{}: SlotChild[]): View;\n\
                 /** With children that change as a list: give each a `key`. */\n\
                 export function {name}({props}, {0}: () => readonly SlotChild[]): View;",
                s.name
            );
        }
        None if spec.slots.len() < 2 && !spec.props.iter().any(|p| p.required) => {
            let _ = writeln!(out, "export function {name}(props?: {name}Props): View;");
        }
        None => {
            let _ = writeln!(out, "export function {name}({props}): View;");
        }
    }
    if !streams.is_empty() {
        let _ = writeln!(
            out,
            "export namespace {name} {{\n  \
             /** A handle to pass as `handle`. What is written through it waits until the\n   \
             * component is shown. */\n  \
             function handle(): {handle};\n}}"
        );
    }
}

/// Whether `Selected` names one key: the bound prop is a text, not a list.
fn selects_one(spec: &CompositeSpec) -> bool {
    spec.props.iter().any(|p| {
        reported_by(spec, p) == Some("Selected")
            && matches!(p.ty, PropType::Text | PropType::OptText)
    })
}

fn handler(
    event: &str,
) -> (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
) {
    *HANDLERS
        .iter()
        .find(|(e, ..)| *e == event)
        .unwrap_or_else(|| panic!("no handler name for the composite event {event}: add it to HANDLERS (crates/aluminium-capi/src/ui.rs)"))
}

fn prop(out: &mut String, spec: &CompositeSpec, p: &PropSpec) {
    let two_way = reported_by(spec, p).is_some();
    let mut text = doc(p.doc);
    if two_way {
        text.push_str(" Two-way with a signal.");
    }
    if let Some(default) = default(p) {
        let _ = write!(text, " Default: {default}.");
    }
    let _ = writeln!(
        out,
        "  /** {text} */\n  {}{}: {}<{}>;",
        p.name,
        if p.required { "" } else { "?" },
        if two_way { "Bound" } else { "Dynamic" },
        match p.doc.starts_with("A symbol name") {
            true => "string | null".into(),
            // One that can be unset, also by a signal or a closure.
            false => match (p.default, ts(p.name, p.ty)) {
                (PropDefault::Null, ty) if !p.required && !ty.ends_with("| null") => {
                    format!("{ty} | null")
                }
                (_, ty) => ty,
            },
        }
    );
}

fn default(p: &PropSpec) -> Option<String> {
    Some(match p.default {
        PropDefault::Bool(b) => format!("`{b}`"),
        PropDefault::Int(i) => format!("`{i}`"),
        PropDefault::Number(n) => format!("`{n}`"),
        PropDefault::Text("") => return None,
        PropDefault::Text(t) => match p.ty {
            PropType::Enum(_) => format!("`'{}'`", camel(t)),
            _ => format!("`'{t}'`"),
        },
        _ => return None,
    })
}

fn ts(name: &str, ty: PropType) -> String {
    match ty {
        PropType::Bool => "boolean".into(),
        PropType::Int | PropType::Number => "number".into(),
        PropType::Text if name == "icon" => "IconName".into(),
        PropType::OptText if name == "icon" => "IconName | null".into(),
        PropType::OptText if name == "fontFamily" => {
            "'system' | 'mono' | 'monoDigits' | (string & {}) | { named: string } | null".into()
        }
        PropType::Text => "string".into(),
        PropType::OptText => "string | null".into(),
        PropType::Enum(names) => names
            .iter()
            .map(|n| format!("'{}'", camel(n)))
            .collect::<Vec<_>>()
            .join(" | "),
        PropType::Color => "ThemeColor | null".into(),
        PropType::Length => "LengthValue | null".into(),
        PropType::Insets => "InsetsValue | null".into(),
        PropType::TextList => "readonly string[]".into(),
        PropType::IntList => "readonly number[]".into(),
        PropType::Records(fields) => format!("readonly {}[]", record(fields)),
        PropType::Record(fields) => format!("{} | null", record(fields)),
        other => panic!("no TypeScript type for {}", other.name()),
    }
}

fn record(fields: &[FieldSpec]) -> String {
    let fields: Vec<String> = fields
        .iter()
        .map(|f| {
            let optional = if f.required { "" } else { "?" };
            format!("{}{optional}: {}", f.name, ts(f.name, f.ty))
        })
        .collect();
    format!("{{ {} }}", fields.join("; "))
}

/// An API name: a variant's name with a small first letter.
pub(crate) fn camel(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// What a component is, with the events that it reports by the props that take
/// them: an app never sees the core's names.
fn component_doc(spec: &CompositeSpec) -> String {
    let mut text = doc(spec.doc);
    for event in spec.events {
        // That one has no prop of its own: the handler gets `null`.
        if clears(spec, event) {
            text = text.replace(&format!("`{event}` with an empty text"), "with `null`");
            continue;
        }
        let Some((_, prop, ..)) = HANDLERS.iter().find(|(e, ..)| e == event) else {
            continue;
        };
        for (says, calls) in [("Reports", "Calls"), ("reports", "calls")] {
            text = text.replace(&format!("{says} `{event}`"), &format!("{calls} `{prop}`"));
        }
        text = text.replace(&format!("`{event}`"), &format!("`{prop}`"));
    }
    text
}

/// A Rust doc string on one line, safe in a block comment.
fn doc(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("*/", "* /")
}

/// `kit.d.ts`: the options of `designKit()`, the core's `DesignKit` with
/// every field optional and in camel case.
pub fn kit_types() -> String {
    let registry = crate::schema::registry();
    let mut out = format!(
        "{HEADER}//\n\
         // The options of `designKit()`: the core's `DesignKit` (docs/THEMING.md), whose\n\
         // defaults fill in what is left out. And the names of a theme's tokens.\n\n\
         import type {{ FontFamily, HexColor }} from './index.js';\n"
    );
    let schema = crate::schema::schema();
    for (title, groups, doc) in [
        (
            "ColorTokenName",
            &["colors"][..],
            "A colour of the theme, by its token.",
        ),
        (
            "LengthTokenName",
            &["spaces", "metrics"],
            "A length of the theme, by its token: a gap, or a metric.",
        ),
    ] {
        let _ = write!(out, "\n/** {doc} */\nexport type {title} =");
        for name in groups
            .iter()
            .flat_map(|g| schema["tokens"][g].as_array().expect("a token group"))
        {
            let _ = write!(out, "\n  | '{}'", camel(name.as_str().expect("a name")));
        }
        out.push_str(";\n");
    }
    let mut todo = vec!["DesignKit".to_string()];
    let mut done = Vec::new();
    while let Some(name) = todo.pop() {
        if done.contains(&name) {
            continue;
        }
        let Some(ContainerFormat::Struct(fields)) = registry.get(&name) else {
            continue;
        };
        let title = if name == "DesignKit" {
            "DesignKitOptions".to_string()
        } else {
            format!("Kit{}", name.trim_start_matches("Kit"))
        };
        let _ = writeln!(out, "\nexport interface {title} {{");
        for Named {
            name: field,
            value: format,
        } in fields
        {
            let ty = kit_ts(&registry, &name, field, format, &mut todo);
            let _ = writeln!(out, "  {}?: {ty};", snake_to_camel(field));
        }
        out.push_str("}\n");
        done.push(name);
    }
    out.push_str(
        "\n/** What the platform's backend supports: the core's `Capabilities`. */\n\
         export interface Capabilities {\n",
    );
    for name in crate::schema::capabilities() {
        let _ = writeln!(out, "  readonly {}: boolean;", snake_to_camel(&name));
    }
    out.push_str("}\n");
    out
}

fn kit_ts(
    registry: &Registry,
    owner: &str,
    field: &str,
    format: &Format,
    todo: &mut Vec<String>,
) -> String {
    match format {
        Format::Bool => "boolean".into(),
        Format::F32 | Format::U16 => "number".into(),
        Format::Str if field == "accent" => "'system' | HexColor".into(),
        Format::Str if field == "name" => "string".into(),
        Format::Str => "HexColor".into(),
        Format::Option(inner) => {
            format!("{} | null", kit_ts(registry, owner, field, inner, todo))
        }
        Format::TypeName(name) if name == "FontFamily" => "FontFamily".into(),
        Format::TypeName(name) => match &registry[name] {
            ContainerFormat::Struct(fields) => {
                todo.insert(0, name.clone());
                let title = format!("Kit{}", name.trim_start_matches("Kit"));
                // A radius scale is mostly its base.
                match fields.first() {
                    Some(f) if f.name == "base" && name == "RadiusScale" => {
                        format!("number | {title}")
                    }
                    _ => title,
                }
            }
            ContainerFormat::Enum(variants) => variants
                .values()
                .map(|v| match &v.value {
                    VariantFormat::Unit => format!("'{}'", snake_to_camel(&camel(&v.name))),
                    VariantFormat::NewType(inner) => format!(
                        "{{ {}: {} }}",
                        snake_to_camel(&camel(&v.name)),
                        kit_ts(registry, owner, "", inner, todo)
                    ),
                    VariantFormat::Tuple(items) => format!(
                        "{{ {}: [{}] }}",
                        snake_to_camel(&camel(&v.name)),
                        items
                            .iter()
                            .map(|i| kit_ts(registry, owner, "", i, todo))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    other => panic!("{owner}.{field}: no TypeScript for {other:?}"),
                })
                .collect::<Vec<_>>()
                .join(" | "),
            ContainerFormat::NewTypeStruct(inner) => kit_ts(registry, owner, field, inner, todo),
            other => panic!("{owner}.{field}: no TypeScript for {other:?}"),
        },
        other => panic!("{owner}.{field}: no TypeScript for {other:?}"),
    }
}

fn snake_to_camel(name: &str) -> String {
    let mut out = String::new();
    let mut upper = false;
    for c in name.chars() {
        if c == '_' {
            upper = true;
        } else if std::mem::take(&mut upper) {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
    }
    out
}
