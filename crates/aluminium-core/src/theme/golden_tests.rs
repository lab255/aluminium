//! A golden of every colour a built-in theme resolves to.
//!
//! The platform presets come first: they are the default, native look, and
//! a change to the design kit's engine must leave every one of their lines
//! alone. The built-in kits follow. `ALUMINIUM_BLESS=1 cargo test -p
//! aluminium-core golden` rewrites the file; review its diff.

use super::kit::DesignKit;
use super::*;
use crate::protocol::Appearance;
use std::fmt::Write;

const GOLDEN: &str = include_str!("palettes.golden.txt");

fn hex(value: ColorValue) -> String {
    match value {
        ColorValue::Rgba(c) if c.a == 255 => format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b),
        ColorValue::Rgba(c) => format!("#{:02X}{:02X}{:02X}{:02X}", c.r, c.g, c.b, c.a),
        ColorValue::System(s) => format!("{s:?}"),
    }
}

fn describe(out: &mut String, title: &str, theme: &Theme) {
    let _ = writeln!(
        out,
        "\n{title}\n  token: light, dark | high contrast light, dark"
    );
    for token in ColorToken::ALL {
        let at = |appearance, high| hex(theme.resolve_with(token, appearance, high));
        let _ = writeln!(
            out,
            "  {token:?}: {}, {} | {}, {}",
            at(Appearance::Light, false),
            at(Appearance::Dark, false),
            at(Appearance::Light, true),
            at(Appearance::Dark, true),
        );
    }
    // The table's only colours a kit may change.
    let c = &theme.components;
    for (name, style) in [
        ("slider", &c.slider),
        ("progress", &c.progress),
        ("switch", &c.switch),
    ] {
        let _ = writeln!(out, "  {name} track: {:?}", style.rest.background);
    }
}

#[test]
fn the_built_in_palettes_match_their_golden() {
    let mut out = String::from("Colours of the built-in themes. See golden_tests.rs.\n");
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        describe(
            &mut out,
            &format!("preset {platform:?}"),
            &Theme::for_platform(platform),
        );
    }
    for kit in [
        DesignKit::aluminium(),
        DesignKit::fluent(),
        DesignKit::graphite(),
        DesignKit::sorbet(),
        DesignKit::paper(),
    ] {
        describe(
            &mut out,
            &format!("kit {}", kit.name),
            &kit.build_for(Platform::MacOS),
        );
    }
    if std::env::var_os("ALUMINIUM_BLESS").is_some() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/theme/palettes.golden.txt");
        std::fs::write(path, &out).expect("write the golden");
        return;
    }
    let golden = GOLDEN.replace("\r\n", "\n");
    let changed: Vec<String> = golden
        .lines()
        .zip(out.lines())
        .filter(|(want, got)| want != got)
        .map(|(want, got)| format!("- {want}\n+ {got}"))
        .collect();
    assert!(
        golden == out,
        "the built-in palettes changed; if that is intended, bless them:\n{}",
        changed.join("\n")
    );
}
