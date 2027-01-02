//! The normalized accessibility-tree format, and comparison of two trees.
//!
//! Every target describes its accessibility tree in one text format: the
//! headless reference with
//! [`HeadlessUi::a11y_tree`](aluminium_core::headless::HeadlessUi::a11y_tree),
//! and each native test driver by reading the platform tree back (AX on
//! macOS, UI Automation on Windows, AT-SPI / `GtkAccessible` on Linux). The
//! conformance runner parses both with [`A11yTree::parse`] and compares
//! them with [`A11yTree::diff`].
//!
//! # Format
//!
//! ```text
//! window "Form"
//!   text "Hello, Ada"
//!   text-field "Name" id="name" value="Ada" placeholder="Name" focused
//!   group
//!     button "OK" help="Saves the form"
//!     button "Delete" disabled
//!   slider "Volume" value=0.25
//! ```
//!
//! * One line per open window, `window` and its title as a quoted string,
//!   in window-id order.
//! * Under it, one line per widget the platform exposes to assistive
//!   technology, indented two spaces per level under its native parent
//!   (a scroll's or surface's content one level deeper than the scroll or
//!   surface), siblings in native order. Hidden and `AccessibilityHidden`
//!   widgets and their content are left out. Platform-internal elements
//!   (clip views, scroll bars, window chrome, the inner parts of a
//!   composite control) are left out too: one Aluminium widget, one line.
//! * Each line is the **role**, one of the names in [`ROLES`] (the
//!   `AccessibilityRole::name` vocabulary); then the accessible **name** as
//!   a quoted string, if there is one; then attributes, each either
//!   `key=value` or a bare flag, in this order:
//!   `id=` (test identifier), `value=`, `value-text=` (an accessible range's
//!   value in words, where they say more than the number), `checked`,
//!   `selected=` (the selected item's text), `placeholder=`, `help=`,
//!   `disabled`,
//!   `focusable` (a focusable surface without an explicit interactive
//!   role: a surface given a control's role, a themed control, is
//!   focusable as that control is), `focused`. A surface with an explicit
//!   control role reports that control's attributes (`checked`, `value=`,
//!   `selected=`) from the same props as the native kind. A presentational
//!   surface (explicit `group` role, no name, not clickable or focusable,
//!   no pointer events) is left out and its children listed in its place.
//! * Quoted strings use Rust's `{:?}` escaping. A `value=` is quoted for
//!   text (a secure field shows one `•` per character), and bare for
//!   numbers or `indeterminate`.
//!
//! Comparison is structural, not textual: attribute order and number
//! formatting (`0.5` and `0.50`) do not matter, and unknown attributes are
//! compared like known ones, so a field added to the format is checked
//! without a parser change. `focused` is ignored by default
//! ([`A11yCompare::focus`]): platforms legitimately differ about which
//! control is first responder when a window opens, and scenarios assert
//! focus explicitly with [`Expect::Focused`](crate::Expect::Focused).

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};

/// The role names a dump may use, with each platform's closest role. A
/// backend maps its platform role to the first column; the other columns
/// are guidance for that mapping.
pub const ROLES: &[RoleRow] = &[
    RoleRow::new("group", "AXGroup", "Group / Pane", "GROUP / GENERIC"),
    RoleRow::new("text", "AXStaticText", "Text", "LABEL"),
    RoleRow::new("heading", "AXHeading", "Text (heading level)", "HEADING"),
    RoleRow::new("button", "AXButton", "Button", "BUTTON"),
    RoleRow::new("link", "AXLink", "Hyperlink", "LINK"),
    RoleRow::new("checkbox", "AXCheckBox", "CheckBox", "CHECKBOX"),
    RoleRow::new(
        "switch",
        "AXCheckBox (subrole AXSwitch)",
        "Button with TogglePattern",
        "SWITCH",
    ),
    RoleRow::new(
        "radio-group",
        "AXRadioGroup",
        "Group of RadioButton",
        "RADIO_GROUP",
    ),
    RoleRow::new(
        "radio-button",
        "AXRadioButton",
        "RadioButton with SelectionItemPattern",
        "RADIO_BUTTON",
    ),
    RoleRow::new("slider", "AXSlider", "Slider", "SLIDER"),
    RoleRow::new(
        "progress",
        "AXProgressIndicator",
        "ProgressBar",
        "PROGRESS_BAR",
    ),
    RoleRow::new("pop-up-button", "AXPopUpButton", "ComboBox", "COMBO_BOX"),
    RoleRow::new("text-field", "AXTextField", "Edit", "TEXT_BOX"),
    RoleRow::new(
        "secure-text-field",
        "AXTextField (subrole AXSecureTextField)",
        "Edit (IsPassword)",
        "TEXT_BOX (GtkPasswordEntry)",
    ),
    RoleRow::new(
        "text-area",
        "AXTextArea",
        "Edit (multi-line)",
        "TEXT_BOX (multi-line)",
    ),
    RoleRow::new(
        "spin-button",
        "AXIncrementor / AXTextField",
        "Spinner",
        "SPIN_BUTTON",
    ),
    RoleRow::new("image", "AXImage", "Image", "IMG"),
    RoleRow::new(
        "scroll-area",
        "AXScrollArea",
        "Pane (ScrollPattern)",
        "GENERIC",
    ),
    RoleRow::new(
        "separator",
        "AXSplitter / AXGroup",
        "Separator",
        "SEPARATOR",
    ),
    RoleRow::new("list", "AXList", "List", "LIST"),
    RoleRow::new("list-item", "AXCell / AXRow", "ListItem", "LIST_ITEM"),
    RoleRow::new("split-group", "AXSplitGroup", "Pane", "GROUP"),
    RoleRow::new("web-area", "AXWebArea", "Document", "DOCUMENT"),
    RoleRow::new("log", "AXTextArea (read-only)", "Document", "LOG"),
    // Compared as a group and buttons: see `PLATFORM_ROLES`.
    RoleRow::new("calendar", "AXGroup", "Group", "GROUP"),
    RoleRow::new("cell", "AXButton", "Button", "BUTTON"),
    RoleRow::new("color-well", "AXColorWell", "Button", "BUTTON"),
];

/// Core roles that not every platform has an element for, with the role the
/// others give them. The headless reference names the first; a comparison reads
/// it as the second, which is what a screen reader hears.
///
/// * `calendar`: a drawn calendar is a named group. Only GTK has a calendar
///   widget, and AT-SPI's calendar role is that widget's.
/// * `cell` in a calendar: a day. The platforms' cells belong to a table's
///   rows; a day is pressed, as a button is. A table's cell is a cell.
/// * `color-well`: AppKit has the role; UI Automation and GTK call their own
///   colour buttons buttons.
pub const PLATFORM_ROLES: &[(&str, &str)] = &[
    ("calendar", "group"),
    ("cell", "button"),
    ("color-well", "button"),
];

/// One row of [`ROLES`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RoleRow {
    /// The normalized name: `AccessibilityRole::name`.
    pub role: &'static str,
    /// The closest `NSAccessibility` role on macOS.
    pub appkit: &'static str,
    /// The closest UI Automation control type on Windows.
    pub uia: &'static str,
    /// The closest `GtkAccessibleRole` on Linux.
    pub gtk: &'static str,
}

impl RoleRow {
    const fn new(
        role: &'static str,
        appkit: &'static str,
        uia: &'static str,
        gtk: &'static str,
    ) -> Self {
        RoleRow {
            role,
            appkit,
            uia,
            gtk,
        }
    }
}

/// A parsed accessibility tree.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct A11yTree {
    pub windows: Vec<A11yWindow>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct A11yWindow {
    pub title: String,
    pub children: Vec<A11yNode>,
}

/// One exposed widget.
#[derive(Clone, PartialEq, Debug)]
pub struct A11yNode {
    pub role: String,
    pub name: Option<String>,
    /// `key=value` attributes, values unquoted.
    pub attrs: BTreeMap<String, AttrValue>,
    /// Bare flags (`checked`, `disabled`, ...), sorted.
    pub flags: Vec<String>,
    pub children: Vec<A11yNode>,
}

/// An attribute's value: quoted text, or a bare token (a number,
/// `indeterminate`).
#[derive(Clone, PartialEq, Debug)]
pub enum AttrValue {
    Text(String),
    Bare(String),
}

impl AttrValue {
    fn matches(&self, other: &AttrValue) -> bool {
        match (self, other) {
            (AttrValue::Bare(a), AttrValue::Bare(b)) => {
                match (a.parse::<f64>(), b.parse::<f64>()) {
                    (Ok(x), Ok(y)) => (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0),
                    _ => a == b,
                }
            }
            (a, b) => a == b,
        }
    }
}

impl fmt::Display for AttrValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AttrValue::Text(text) => write!(f, "{text:?}"),
            AttrValue::Bare(token) => f.write_str(token),
        }
    }
}

/// What [`A11yTree::diff`] compares.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct A11yCompare {
    /// Compare the `focused` flag too.
    pub focus: bool,
}

impl A11yNode {
    /// Parse the line of one element, without its content.
    pub fn parse(line: &str) -> Result<A11yNode, String> {
        parse_node(&mut Tokens::new(line.trim())).map_err(|why| format!("{why}: {line:?}"))
    }

    /// Its line, as [`parse`](Self::parse) reads it.
    pub fn line(&self) -> String {
        let mut out = String::new();
        let alone = A11yNode {
            children: Vec::new(),
            ..self.clone()
        };
        render_node(&alone, 0, &mut out);
        out
    }

    /// Whether it is what `role` is on this platform
    /// ([`PLATFORM_ROLES`]).
    pub fn is(&self, role: aluminium_core::AccessibilityRole) -> bool {
        let heard = |role: &str| {
            let other = PLATFORM_ROLES.iter().find(|(core, _)| *core == role);
            other.map_or(role, |(_, platform)| platform).to_string()
        };
        heard(&self.role) == heard(role.name())
    }

    /// The bare value, as a number.
    pub fn number(&self) -> Option<f64> {
        match self.attrs.get("value")? {
            AttrValue::Bare(token) => token.parse().ok(),
            AttrValue::Text(_) => None,
        }
    }
}

impl A11yTree {
    /// Parse the text format (see the [module docs](self)).
    pub fn parse(text: &str) -> Result<A11yTree, String> {
        let mut tree = A11yTree::default();
        // The path of open nodes: (depth, index path into the window).
        let mut stack: Vec<usize> = Vec::new();
        for (number, line) in text.lines().enumerate() {
            let fail = |message: String| format!("line {}: {message}: {line:?}", number + 1);
            if line.trim().is_empty() {
                continue;
            }
            let indent = line.len() - line.trim_start_matches(' ').len();
            if indent % 2 != 0 {
                return Err(fail("indentation is not a multiple of two spaces".into()));
            }
            let depth = indent / 2;
            let mut tokens = Tokens::new(&line[indent..]);
            if depth == 0 {
                if tokens.word() != Some("window") {
                    return Err(fail("a top-level line must be `window \"title\"`".into()));
                }
                let title = tokens
                    .quoted()
                    .map_err(fail)?
                    .ok_or_else(|| fail("a window needs a quoted title".into()))?;
                if !tokens.is_empty() {
                    return Err(fail("unexpected text after the window title".into()));
                }
                tree.windows.push(A11yWindow {
                    title,
                    children: Vec::new(),
                });
                stack.clear();
                continue;
            }
            let Some(window) = tree.windows.last_mut() else {
                return Err(fail("a widget line before any window".into()));
            };
            if depth > stack.len() + 1 {
                return Err(fail("indented more than one level below its parent".into()));
            }
            stack.truncate(depth - 1);
            let node = parse_node(&mut tokens).map_err(fail)?;
            let mut siblings = &mut window.children;
            for &index in &stack {
                siblings = &mut siblings[index].children;
            }
            siblings.push(node);
            stack.push(siblings.len() - 1);
        }
        Ok(tree)
    }

    /// The canonical rendering: the same format, attributes in their
    /// documented order, unknown attributes after them alphabetically.
    pub fn render(&self) -> String {
        let mut out = String::new();
        for window in &self.windows {
            let _ = writeln!(out, "window {:?}", window.title);
            for node in &window.children {
                render_node(node, 1, &mut out);
            }
        }
        out
    }

    /// Every difference between `self` (the tree under test) and
    /// `reference`, one line each, naming where it is. Empty when they
    /// agree.
    pub fn diff(&self, reference: &A11yTree, options: A11yCompare) -> Vec<String> {
        let mut out = Vec::new();
        let titles = |t: &A11yTree| -> Vec<String> {
            t.windows.iter().map(|w| format!("{:?}", w.title)).collect()
        };
        if titles(self) != titles(reference) {
            out.push(format!(
                "windows: found [{}], expected [{}]",
                titles(self).join(", "),
                titles(reference).join(", ")
            ));
            return out;
        }
        for (window, expected) in self.windows.iter().zip(&reference.windows) {
            let path = format!("window {:?}", window.title);
            diff_children(
                &path,
                &window.children,
                &expected.children,
                options,
                false,
                &mut out,
            );
        }
        out
    }
}

fn parse_node(tokens: &mut Tokens<'_>) -> Result<A11yNode, String> {
    let role = tokens
        .word()
        .ok_or_else(|| "a widget line must start with its role".to_string())?
        .to_string();
    if !ROLES.iter().any(|row| row.role == role) {
        return Err(format!("unknown role {role:?}"));
    }
    let name = tokens.quoted()?;
    let mut attrs = BTreeMap::new();
    let mut flags = Vec::new();
    while !tokens.is_empty() {
        let word = tokens
            .word()
            .ok_or_else(|| "expected an attribute".to_string())?;
        if let Some(key) = word.strip_suffix('=') {
            let value = match tokens.quoted()? {
                Some(text) => AttrValue::Text(text),
                None => AttrValue::Bare(
                    tokens
                        .word()
                        .ok_or_else(|| format!("{key}= needs a value"))?
                        .to_string(),
                ),
            };
            if attrs.insert(key.to_string(), value).is_some() {
                return Err(format!("attribute {key} given twice"));
            }
        } else if let Some((key, value)) = word.split_once('=') {
            if attrs
                .insert(key.to_string(), AttrValue::Bare(value.to_string()))
                .is_some()
            {
                return Err(format!("attribute {key} given twice"));
            }
        } else {
            flags.push(word.to_string());
        }
    }
    flags.sort();
    flags.dedup();
    Ok(A11yNode {
        role,
        name,
        attrs,
        flags,
        children: Vec::new(),
    })
}

/// The documented attribute order; anything else follows alphabetically.
const ORDER: &[&str] = &[
    "id",
    "value",
    "value-text",
    "checked",
    "selected",
    "placeholder",
    "help",
    "disabled",
    "focusable",
    "focused",
];

fn render_node(node: &A11yNode, depth: usize, out: &mut String) {
    let _ = write!(out, "{}{}", "  ".repeat(depth), node.role);
    if let Some(name) = &node.name {
        let _ = write!(out, " {name:?}");
    }
    let mut keys: Vec<&str> = node
        .attrs
        .keys()
        .map(String::as_str)
        .chain(node.flags.iter().map(String::as_str))
        .collect();
    let rank = |k: &str| ORDER.iter().position(|o| *o == k).unwrap_or(ORDER.len());
    keys.sort_by(|a, b| rank(a).cmp(&rank(b)).then(a.cmp(b)));
    for key in keys {
        match node.attrs.get(key) {
            Some(value) => {
                let _ = write!(out, " {key}={value}");
            }
            None => {
                let _ = write!(out, " {key}");
            }
        }
    }
    out.push('\n');
    for child in &node.children {
        render_node(child, depth + 1, out);
    }
}

/// The role a platform shows for `node`'s ([`PLATFORM_ROLES`]), in a
/// calendar or not.
fn shown(node: &A11yNode, calendar: bool) -> &str {
    PLATFORM_ROLES
        .iter()
        .find(|(core, _)| *core == node.role && (calendar || *core != "cell"))
        .map_or(&node.role, |(_, shown)| shown)
}

fn label(node: &A11yNode, calendar: bool) -> String {
    match &node.name {
        Some(name) => format!("{} {name:?}", shown(node, calendar)),
        None => shown(node, calendar).to_string(),
    }
}

fn diff_children(
    path: &str,
    found: &[A11yNode],
    expected: &[A11yNode],
    options: A11yCompare,
    calendar: bool,
    out: &mut Vec<String>,
) {
    let shape =
        |nodes: &[A11yNode]| -> Vec<String> { nodes.iter().map(|n| label(n, calendar)).collect() };
    let roles = |nodes: &[A11yNode]| -> Vec<String> {
        nodes
            .iter()
            .map(|n| shown(n, calendar).to_string())
            .collect()
    };
    // The same widgets in another order is an order problem, not a
    // rename at each position.
    let mut sorted_found = shape(found);
    let mut sorted_expected = shape(expected);
    sorted_found.sort();
    sorted_expected.sort();
    let reordered = shape(found) != shape(expected) && sorted_found == sorted_expected;
    if reordered || roles(found) != roles(expected) {
        out.push(format!(
            "{path}: children are [{}], expected [{}]",
            shape(found).join(", "),
            shape(expected).join(", ")
        ));
        return;
    }
    for (index, (node, want)) in found.iter().zip(expected).enumerate() {
        let here = format!("{path} > {} #{index}", label(want, calendar));
        if node.name != want.name {
            out.push(format!(
                "{here}: name is {:?}, expected {:?}",
                node.name, want.name
            ));
        }
        let keys: std::collections::BTreeSet<&String> =
            node.attrs.keys().chain(want.attrs.keys()).collect();
        for key in keys {
            match (node.attrs.get(key), want.attrs.get(key)) {
                (Some(a), Some(b)) if a.matches(b) => {}
                (a, b) => out.push(format!(
                    "{here}: {key} is {}, expected {}",
                    a.map_or("absent".to_string(), |v| v.to_string()),
                    b.map_or("absent".to_string(), |v| v.to_string()),
                )),
            }
        }
        let relevant = |flags: &[String]| -> Vec<String> {
            flags
                .iter()
                .filter(|f| options.focus || f.as_str() != "focused")
                .cloned()
                .collect()
        };
        let (have, need) = (relevant(&node.flags), relevant(&want.flags));
        if have != need {
            out.push(format!(
                "{here}: flags are [{}], expected [{}]",
                have.join(" "),
                need.join(" ")
            ));
        }
        let inside = calendar || want.role == "calendar";
        diff_children(&here, &node.children, &want.children, options, inside, out);
    }
}

/// A tiny tokenizer: bare words separated by spaces, and Rust-escaped
/// quoted strings.
struct Tokens<'a> {
    rest: &'a str,
}

impl<'a> Tokens<'a> {
    fn new(text: &'a str) -> Self {
        Tokens { rest: text }
    }

    fn is_empty(&self) -> bool {
        self.rest.trim().is_empty()
    }

    /// The next bare word, up to a space or an opening quote after `=`.
    fn word(&mut self) -> Option<&'a str> {
        self.rest = self.rest.trim_start_matches(' ');
        if self.rest.is_empty() || self.rest.starts_with('"') {
            return None;
        }
        let end = self
            .rest
            .char_indices()
            .find(|&(i, c)| c == ' ' || (c == '"' && self.rest[..i].ends_with('=')))
            .map_or(self.rest.len(), |(i, _)| i);
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        Some(word)
    }

    /// The next quoted string, unescaped; `None` if the next token is not
    /// quoted.
    fn quoted(&mut self) -> Result<Option<String>, String> {
        let trimmed = self.rest.trim_start_matches(' ');
        let Some(body) = trimmed.strip_prefix('"') else {
            return Ok(None);
        };
        let mut out = String::new();
        let mut chars = body.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => {
                    self.rest = &body[i + 1..];
                    return Ok(Some(out));
                }
                '\\' => match chars.next().map(|(_, c)| c) {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some('0') => out.push('\0'),
                    Some('\\') => out.push('\\'),
                    Some('"') => out.push('"'),
                    Some('\'') => out.push('\''),
                    Some('u') => {
                        let rest: String = chars
                            .by_ref()
                            .map(|(_, c)| c)
                            .take_while(|c| *c != '}')
                            .collect();
                        let hex = rest
                            .strip_prefix('{')
                            .ok_or_else(|| "bad \\u escape".to_string())?;
                        let code = u32::from_str_radix(hex, 16)
                            .ok()
                            .and_then(char::from_u32)
                            .ok_or_else(|| format!("bad \\u escape {hex:?}"))?;
                        out.push(code);
                    }
                    other => return Err(format!("unknown escape \\{other:?}")),
                },
                c => out.push(c),
            }
        }
        Err("unterminated string".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "window \"Form\"\n  text \"Hello, \\\"Ada\\\"\"\n  text-field \"Name\" id=\"name\" value=\"Ada\" placeholder=\"Name\" focused\n  group\n    button \"OK\" help=\"Saves\"\n    button \"Delete\" disabled\n  slider \"Volume\" value=0.25\n";

    #[test]
    fn parse_and_render_round_trip() {
        let tree = A11yTree::parse(SAMPLE).unwrap();
        assert_eq!(tree.windows.len(), 1);
        assert_eq!(tree.windows[0].children.len(), 4);
        assert_eq!(
            tree.windows[0].children[0].name.as_deref(),
            Some("Hello, \"Ada\"")
        );
        assert_eq!(tree.windows[0].children[2].children.len(), 2);
        assert_eq!(tree.render(), SAMPLE);
    }

    #[test]
    fn attribute_order_and_number_format_do_not_matter() {
        let a = A11yTree::parse("window \"w\"\n  slider \"s\" disabled value=0.5\n").unwrap();
        let b = A11yTree::parse("window \"w\"\n  slider \"s\" value=0.50 disabled\n").unwrap();
        assert!(a.diff(&b, A11yCompare::default()).is_empty());
    }

    #[test]
    fn differences_name_their_place() {
        let found = A11yTree::parse("window \"w\"\n  group\n    button \"Ok\"\n").unwrap();
        let want = A11yTree::parse("window \"w\"\n  group\n    button \"OK\" disabled\n").unwrap();
        let diff = found.diff(&want, A11yCompare::default());
        assert_eq!(
            diff,
            [
                "window \"w\" > group #0 > button \"OK\" #0: name is Some(\"Ok\"), expected Some(\"OK\")",
                "window \"w\" > group #0 > button \"OK\" #0: flags are [], expected [disabled]",
            ]
        );
    }

    #[test]
    fn sibling_order_is_compared() {
        let found = A11yTree::parse("window \"w\"\n  button \"B\"\n  text \"A\"\n").unwrap();
        let want = A11yTree::parse("window \"w\"\n  text \"A\"\n  button \"B\"\n").unwrap();
        let diff = found.diff(&want, A11yCompare::default());
        assert_eq!(
            diff,
            ["window \"w\": children are [button \"B\", text \"A\"], expected [text \"A\", button \"B\"]"]
        );
    }

    #[test]
    fn focus_is_compared_only_on_request() {
        let found = A11yTree::parse("window \"w\"\n  button \"B\" focused\n").unwrap();
        let want = A11yTree::parse("window \"w\"\n  button \"B\"\n").unwrap();
        assert!(found.diff(&want, A11yCompare::default()).is_empty());
        assert_eq!(found.diff(&want, A11yCompare { focus: true }).len(), 1);
    }

    #[test]
    fn malformed_dumps_are_rejected() {
        for bad in [
            "  button \"x\"\n",
            "window \"w\"\n   button\n",
            "window \"w\"\n      button\n",
            "window \"w\"\n  widget \"x\"\n",
            "window \"w\"\n  button \"x\n",
            "window \"w\"\n  slider value=1 value=2\n",
            "window w\n",
        ] {
            assert!(A11yTree::parse(bad).is_err(), "{bad:?} parsed");
        }
    }

    #[test]
    fn a_drawn_calendar_reads_as_the_platforms_show_it() {
        let parse = |s: &str| A11yTree::parse(s).unwrap();
        let core = parse("window \"w\"\n  calendar \"May\"\n    cell \"1 May\"\n");
        let native = parse("window \"w\"\n  group \"May\"\n    button \"1 May\"\n");
        assert_eq!(
            native.diff(&core, A11yCompare::default()),
            Vec::<String>::new()
        );
    }

    /// A cell outside a calendar (a table's, W6-C) is a cell to every
    /// platform: only a calendar's day reads as a button.
    #[test]
    fn a_cell_outside_a_calendar_is_not_a_button() {
        let parse = |s: &str| A11yTree::parse(s).unwrap();
        let core = parse("window \"w\"\n  group \"T\"\n    cell \"1\"\n");
        let native = parse("window \"w\"\n  group \"T\"\n    button \"1\"\n");
        assert_ne!(
            native.diff(&core, A11yCompare::default()),
            Vec::<String>::new()
        );
        assert_eq!(
            core.diff(&core, A11yCompare::default()),
            Vec::<String>::new()
        );
    }

    #[test]
    fn every_core_role_has_a_row() {
        use aluminium_core::WidgetKind as K;
        for kind in [
            K::Label,
            K::Button,
            K::TextInput,
            K::Checkbox,
            K::Slider,
            K::Scroll,
            K::TextArea,
            K::Image,
            K::ProgressBar,
            K::Select,
            K::Switch,
            K::RadioGroup,
            K::NumberInput,
            K::Divider,
            K::Surface,
            K::SecureInput,
        ] {
            let name = kind.accessibility_role().name();
            assert!(ROLES.iter().any(|r| r.role == name), "{name} has no row");
        }
    }
}
