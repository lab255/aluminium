//! The vendored Typable Sans fixtures (`tests/fonts/`, docs/FONTS.md),
//! named in one place for the repository's own tests: their directory,
//! file names, family and face names. A Typable release that renames the
//! family or its files (or moves the directory) changes [`font_fixture!`](crate::font_fixture)
//! and nothing else; `examples/fonts-rs`, `examples/fonts.ts` and the
//! TypeScript tests name them once each, as an app would.
//!
//! Not for apps: an app registers its own files under its own family name.
//! This module is hidden from the documentation, holds no font data (each
//! test includes the files it needs with [`font_fixture!`](crate::font_fixture)), and is
//! `pub` only so that every crate's tests can name the fixtures.

use std::path::PathBuf;

/// The fixtures' names and files: the one place they are written.
///
/// * `font_fixture!(dir)`: the directory from the repository's root, with
///   a trailing `/`.
/// * `font_fixture!(family)`, `font_fixture!(tnum_family)`: the family the
///   static and variable fonts carry, and the tabular statics' family.
/// * `font_fixture!(stem)`, `font_fixture!(tnum_stem)`: the statics' file
///   and PostScript name stems (`<stem>-<Style>.ttf`, `<stem>-<Style>`).
/// * `font_fixture!(variable_file)`: the variable font's file name.
/// * `font_fixture!(path "<file>")`: a fixture's absolute path, a literal
///   (from the calling crate's manifest directory, two levels below the
///   repository's root, as every crate and example is).
/// * `font_fixture!(face "<Style>")`, `font_fixture!(tnum "<Style>")`,
///   `font_fixture!(variable)`: a static's, a tabular static's or the
///   variable font's bytes (`&'static [u8; _]`, by `include_bytes!`).
#[doc(hidden)]
#[macro_export]
macro_rules! font_fixture {
    (dir) => {
        "tests/fonts/typable-sans-0.301/"
    };
    (family) => {
        "Typable Sans"
    };
    (tnum_family) => {
        "Typable Sans Tnum"
    };
    (stem) => {
        "TypableSans"
    };
    (tnum_stem) => {
        "TypableSansTnum"
    };
    (variable_file) => {
        "TypableSans[wght,opsz,GRAD].ttf"
    };
    (path $file:expr) => {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../",
            $crate::font_fixture!(dir),
            $file
        )
    };
    (face $style:literal) => {
        include_bytes!($crate::font_fixture!(path concat!(
            $crate::font_fixture!(stem),
            "-",
            $style,
            ".ttf"
        )))
    };
    (tnum $style:literal) => {
        include_bytes!($crate::font_fixture!(path concat!(
            $crate::font_fixture!(tnum_stem),
            "-",
            $style,
            ".ttf"
        )))
    };
    (variable) => {
        include_bytes!($crate::font_fixture!(path $crate::font_fixture!(variable_file)))
    };
}

/// The fixtures' directory from the repository's root, with a trailing `/`.
pub const DIR: &str = crate::font_fixture!(dir);
/// The family name the static and variable fonts carry.
pub const FAMILY: &str = crate::font_fixture!(family);
/// The tabular statics' family name.
pub const TNUM_FAMILY: &str = crate::font_fixture!(tnum_family);
/// The variable font's file name.
pub const VARIABLE_FILE: &str = crate::font_fixture!(variable_file);

/// A static's file name: `file("Bold")`.
pub fn file(style: &str) -> String {
    format!("{}-{style}.ttf", crate::font_fixture!(stem))
}

/// A tabular static's file name: `tnum_file("Bold")`.
pub fn tnum_file(style: &str) -> String {
    format!("{}-{style}.ttf", crate::font_fixture!(tnum_stem))
}

/// A static's PostScript name: `postscript("Bold")`.
pub fn postscript(style: &str) -> String {
    format!("{}-{style}", crate::font_fixture!(stem))
}

/// The legacy family a static (or a variable font's named instance) is in,
/// as GDI and fontconfig group faces: Regular and Bold are styles of
/// [`FAMILY`], every other weight a family of its own (`"<family>
/// Medium"`).
pub fn legacy_family(style: &str) -> String {
    match style {
        "Regular" | "Bold" => FAMILY.to_string(),
        style => format!("{FAMILY} {style}"),
    }
}

/// A face's full name: `full_name("Bold")` is `"<family> Bold"`.
pub fn full_name(style: &str) -> String {
    format!("{FAMILY} {style}")
}

/// A fixture's absolute path, from this repository's checkout.
pub fn path(file: &str) -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../"))
        .join(DIR)
        .join(file)
}
