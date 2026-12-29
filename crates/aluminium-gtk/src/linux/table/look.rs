//! The tables' stylesheet (`WAVE6.md` §3.4's GTK column, "Kit themes"):
//! one CSS provider for every table of a backend, with
//!
//! * base rules: a row and a cell take no padding or minimum of their own,
//!   so a bound row is exactly as tall as the core measured it, and the
//!   header is `theme::table_header_height` tall (coordinator ruling A);
//! * one class per look in use, generated from the table's
//!   [`TableLook`]: the background, the rows in each state, the header,
//!   the lines, the border and the radii. Without a look the platform's
//!   own styles draw (`.rich-list`, `.navigation-sidebar`, `.data-table`).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use aluminium_core::protocol::{ColorValue, Rgba, TableLook};
use aluminium_core::theme::{FocusRingBands, ThemeSnapshot};
use gtk4::gdk;

/// Rules for every table, whatever its look.
const BASE: &str = "\
listview.alu-table > row, columnview.alu-table > listview > row {
  padding: 0; margin: 0; min-height: 0; border-top: none; border-bottom: none; }
/* GTK's separators are a row's bottom border, which would make each row a
   pixel taller than the core measured it: drawn inside the row instead.
   A look draws its own (`look_rules`). */
listview.alu-table:not(.alu-look).separators > row:not(:last-child),
columnview.alu-table:not(.alu-look) > listview.separators > row:not(:last-child) {
  box-shadow: inset 0 -1px alpha(currentColor, 0.15); }
columnview.alu-table > listview > row > cell { padding: 0; margin: 0; min-height: 0; }
columnview.alu-table > header > button { min-height: 0; padding-top: 0; padding-bottom: 0; }
/* The header is exactly as tall as the core counts it: no border adds to
   it (GTK's own theme draws its line as a bottom border). */
columnview.alu-table > header, columnview.alu-table > header > button {
  border-top-width: 0; border-bottom-width: 0; margin-top: 0; margin-bottom: 0; }
/* A placeholder and a disabled row: no hover, and the platform look dims
   a disabled row's text as GTK dims an insensitive label. */
listview.alu-table:not(.alu-look) > row.alu-row-disabled alu-cell,
columnview.alu-table:not(.alu-look) > listview > row.alu-row-disabled alu-cell { opacity: 0.5; }
columnview.alu-table.alu-no-header > header { min-height: 0; }
";

/// Without libadwaita, GTK's own theme: the header's line, which it draws
/// as a bottom border (taken away above), drawn inside the header instead.
const PLAIN_GTK: &str = "\
columnview.alu-table:not(.alu-look) > header {
  box-shadow: inset 0 -1px alpha(currentColor, 0.15); }
/* Its ring on a selected row is the colour of the selection. */
listview.alu-table:not(.alu-look) > row:selected:focus:focus-visible,
columnview.alu-table:not(.alu-look) > listview > row:selected:focus:focus-visible {
  outline-color: alpha(@theme_selected_fg_color, 0.8); }
";

/// A colour as CSS.
fn css(color: ColorValue) -> String {
    let c: Rgba = super::super::props::resolve_color(color);
    let rgba: gdk::RGBA = super::super::props::gdk_rgba(c);
    format!(
        "rgba({},{},{},{:.4})",
        (rgba.red() * 255.0).round() as u8,
        (rgba.green() * 255.0).round() as u8,
        (rgba.blue() * 255.0).round() as u8,
        rgba.alpha()
    )
}

/// The geometry rules of one table: its header height and the insets of
/// the header's titles, which the cells' text lines up under.
pub(super) fn geometry_rules(class: &str, header: f64, lead: f64, pad: f64) -> String {
    let mut s = String::new();
    let _ = writeln!(
        s,
        "columnview.{class} > header > button {{ min-height: {h}px; padding-left: {lead}px; \
         padding-right: {pad}px; }}",
        h = header.round().max(0.0),
        lead = lead.round().max(0.0),
        pad = pad.round().max(0.0),
    );
    s
}

/// The rules of one look, for the views with class `class`.
pub(super) fn look_rules(class: &str, look: &TableLook) -> String {
    let mut s = String::new();
    let lv = format!("listview.{class} > row, columnview.{class} > listview > row");
    let state = |s: &mut String, sel: &str, l: &aluminium_core::protocol::RowLook| {
        let rows: Vec<String> = [
            format!("listview.{class} > row{sel}"),
            format!("columnview.{class} > listview > row{sel}"),
        ]
        .into();
        let _ = writeln!(
            s,
            "{} {{ background-color: {}; color: {}; }}",
            rows.join(", "),
            css(l.background),
            css(l.title)
        );
        let titles: Vec<String> = rows
            .iter()
            .flat_map(|r| {
                [
                    format!("{r} .alu-cell-title"),
                    format!("{r} .alu-cell-icon"),
                ]
            })
            .collect();
        let _ = writeln!(s, "{} {{ color: {}; }}", titles.join(", "), css(l.title));
        let details: Vec<String> = rows
            .iter()
            .flat_map(|r| {
                [
                    format!("{r} .alu-cell-detail"),
                    format!("{r} .alu-cell-secondary"),
                ]
            })
            .collect();
        let _ = writeln!(s, "{} {{ color: {}; }}", details.join(", "), css(l.detail));
    };
    let _ = writeln!(
        s,
        "listview.{class}, columnview.{class}, columnview.{class} > listview {{ \
         background-color: {}; }}",
        css(look.background)
    );
    let _ = writeln!(
        s,
        "{lv} {{ border-radius: {}px; box-shadow: none; outline-color: transparent; }}",
        look.row_radius.max(0.0)
    );
    state(&mut s, "", &look.row);
    state(&mut s, ".alu-alt", &look.alternate);
    state(&mut s, ":hover", &look.hovered);
    state(&mut s, ":selected", &look.selected_unfocused);
    // The focused table's selection: GTK sets `:focus-within` on the view
    // while it or a row has the keyboard focus.
    for sel in [
        format!("listview.{class}:focus-within > row:selected"),
        format!("columnview.{class}:focus-within > listview > row:selected"),
    ] {
        let rows = sel.clone();
        let _ = writeln!(
            s,
            "{rows} {{ background-color: {}; color: {}; }}",
            css(look.selected.background),
            css(look.selected.title)
        );
        let _ = writeln!(
            s,
            "{rows} .alu-cell-title, {rows} .alu-cell-icon {{ color: {}; }}",
            css(look.selected.title)
        );
        let _ = writeln!(
            s,
            "{rows} .alu-cell-detail, {rows} .alu-cell-secondary {{ color: {}; }}",
            css(look.selected.detail)
        );
    }
    state(&mut s, ".alu-row-disabled", &look.disabled);
    // Straight, and clear of a rounded row's corners: a shadow or a border
    // would follow them up.
    if look.separator_width > 0.0 {
        let _ = writeln!(
            s,
            "listview.{class}.alu-lines > row:not(:last-child), \
             columnview.{class}.alu-lines > listview > row:not(:last-child) {{ \
             background-image: linear-gradient({c}, {c}); \
             background-size: calc(100% - {ends}px) {w}px; \
             background-position: center bottom; background-repeat: no-repeat; }}",
            w = look.separator_width,
            c = css(look.separator),
            ends = 2.0 * look.row_radius.max(0.0),
        );
    }
    let _ = writeln!(
        s,
        "columnview.{class} > header {{ background-color: {}; box-shadow: inset 0 -{}px {}; }}",
        css(look.header.background),
        look.separator_width.max(0.0),
        css(look.separator)
    );
    let _ = writeln!(
        s,
        "columnview.{class} > header > button {{ background: none; color: {}; \
         box-shadow: none; border: none; }}",
        css(look.header.title)
    );
    // The titles are in a box, which libadwaita gives 40 % of the button's
    // colour, and more under the pointer.
    let _ = writeln!(
        s,
        "columnview.{class} > header > button > box {{ color: {}; }}",
        css(look.header.title)
    );
    let _ = writeln!(
        s,
        "columnview.{class} > header > button sort-indicator {{ color: {}; }}",
        css(look.header.detail)
    );
    if look.border_width > 0.0 || look.corner_radius > 0.0 {
        let _ = writeln!(
            s,
            "listview.{class}, columnview.{class} {{ border: {}px solid {}; \
             border-radius: {}px; }}",
            look.border_width.max(0.0),
            css(look.border),
            look.corner_radius.max(0.0)
        );
    }
    s
}

/// The focus ring of the row the keyboard is on, in a table with a look:
/// the theme's, in a colour that shows on that row's fill. The rows are
/// GTK's, so it is CSS; a keyline is an inset shadow, of which the outline
/// covers all but the innermost part.
pub(super) fn ring_rules(class: &str, look: &TableLook, theme: &ThemeSnapshot) -> String {
    use super::super::ring;
    let bands = FocusRingBands::within(&theme.theme().metrics);
    let mut s = String::new();
    for (state, fill) in [
        ("", look.background),
        (":selected", look.selected.background),
    ] {
        let fill = super::super::props::resolve_color(fill);
        let keyline = bands.keyline.map_or(String::new(), |band| {
            let color = css(ColorValue::Rgba(ring::keyline(theme)));
            format!(" box-shadow: inset 0 0 0 {}px {color};", band.inner)
        });
        let _ = writeln!(
            s,
            "listview.{class} > row{state}:focus:focus-visible, \
             columnview.{class} > listview > row{state}:focus:focus-visible {{ \
             outline: {}px solid {}; outline-offset: {}px;{keyline} }}",
            bands.ring.width(),
            css(ColorValue::Rgba(ring::color(theme, Some(fill)))),
            -bands.ring.inner,
        );
    }
    s
}

/// The stylesheet's rules, keyed by class, and the provider that shows
/// them.
pub(crate) struct TableCss {
    provider: gtk4::CssProvider,
    rules: BTreeMap<String, String>,
    installed: bool,
    dirty: bool,
}

impl Default for TableCss {
    fn default() -> Self {
        Self {
            provider: gtk4::CssProvider::new(),
            rules: BTreeMap::new(),
            installed: false,
            dirty: true,
        }
    }
}

impl TableCss {
    /// Make sure rules `css` exist under `class`.
    pub(super) fn set(&mut self, class: &str, css: String) {
        if self.rules.get(class) != Some(&css) {
            self.rules.insert(class.to_owned(), css);
            self.dirty = true;
        }
    }

    /// Drop the rules of a class no table uses.
    pub(super) fn remove(&mut self, class: &str) {
        if self.rules.remove(class).is_some() {
            self.dirty = true;
        }
    }

    /// Load the stylesheet if a rule changed.
    pub(super) fn flush(&mut self) {
        if !self.installed {
            if let Some(display) = gdk::Display::default() {
                // Above the application's own provider (fonts), which a
                // cell's attributes override anyway.
                gtk4::style_context_add_provider_for_display(
                    &display,
                    &self.provider,
                    gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
                );
                self.installed = true;
            }
        }
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        let mut sheet = String::from(BASE);
        if !super::super::adw::enabled() {
            sheet.push_str(PLAIN_GTK);
        }
        for css in self.rules.values() {
            sheet.push_str(css);
        }
        self.provider.load_from_string(&sheet);
    }
}

impl Drop for TableCss {
    fn drop(&mut self) {
        if self.installed {
            if let Some(display) = gdk::Display::default() {
                gtk4::style_context_remove_provider_for_display(&display, &self.provider);
            }
        }
    }
}
