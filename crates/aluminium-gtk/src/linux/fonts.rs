//! App-bundled fonts on GTK: a registered family's faces
//! ([`aluminium_core::fonts`]) are added to fontconfig as application fonts
//! (`FcConfigAppFontAddFile`) the first time the family is drawn, and
//! Pango's font map is told the configuration changed, so the family's
//! name selects them from then on, in widgets (Pango attributes, CSS) and
//! in the measurer alike.
//!
//! Fontconfig adds files, not bytes: a face registered from bytes is
//! written once to a file named by its content, under
//! `$XDG_RUNTIME_DIR/aluminium-fonts` (else the temporary directory), so
//! repeated runs reuse one file per font. A face registered by path is
//! added from that path.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::hash::{Hash, Hasher};
use std::os::raw::{c_char, c_int, c_void};
use std::path::PathBuf;

use aluminium_core::fonts::{faces, select_face, FamilyId, FontFace, Instances};
use aluminium_core::protocol::{Figures, FontWeight};
use gtk4::glib::object::ObjectType;
use gtk4::glib::translate::FromGlib;
use gtk4::prelude::*;

#[link(name = "fontconfig")]
extern "C" {
    fn FcConfigAppFontAddFile(config: *mut c_void, file: *const c_char) -> c_int;
}

#[link(name = "pangoft2-1.0")]
extern "C" {
    fn pango_fc_font_map_get_type() -> gtk4::glib::ffi::GType;
    fn pango_fc_font_map_get_config(fcfontmap: *mut c_void) -> *mut c_void;
    fn pango_fc_font_map_config_changed(fcfontmap: *mut c_void);
}

/// What Pango is asked for to draw a registered family.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Resolved {
    /// The family name the faces declare (nameID 16, else 1).
    pub family: String,
    /// `wght=NNN` for a variable face, as Pango spells variations.
    pub variations: Option<String>,
}

thread_local! {
    /// Families whose faces are in fontconfig, and whether that worked.
    static LOADED: RefCell<HashMap<FamilyId, bool>> = RefCell::new(HashMap::new());
    /// Faces already handed to fontconfig.
    static FACES: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
}

/// How `family` is drawn at `weight` with `figures`, or `None` when nothing
/// usable is registered under it (it draws in the system font, as it is
/// measured).
pub(crate) fn resolve(family: FamilyId, weight: FontWeight, figures: Figures) -> Option<Resolved> {
    let face = select_face(family, weight, figures, Instances::Variable)?;
    if !load(family) {
        return None;
    }
    let variations = face.weight_axis().map(|(min, _, max)| {
        let wght = f32::from(weight.0).clamp(min, max);
        format!("wght={}", wght.round())
    });
    Some(Resolved {
        family: face.family_name().to_owned(),
        variations,
    })
}

/// Hand every face of `family` not yet loaded to fontconfig, and tell
/// Pango. False when none could be added.
fn load(family: FamilyId) -> bool {
    let all = faces(family);
    let fresh: Vec<_> = FACES.with(|loaded| {
        let mut loaded = loaded.borrow_mut();
        all.iter()
            .filter(|f| loaded.insert(f.id()))
            .cloned()
            .collect()
    });
    if fresh.is_empty() {
        return LOADED.with(|l| l.borrow().get(&family).copied().unwrap_or(false));
    }
    let Some(font_map) = fc_font_map() else {
        return false;
    };
    // SAFETY: `font_map` is a live PangoFcFontMap; a null config is
    // fontconfig's current one, which the font map then uses.
    let config = unsafe { pango_fc_font_map_get_config(font_map.as_ptr().cast()) };
    let mut added = false;
    for face in &fresh {
        let Some(path) = file_of(face) else { continue };
        let Ok(path) = CString::new(path.into_os_string().into_encoded_bytes()) else {
            continue;
        };
        // SAFETY: a NUL-terminated path; a null config is the current one.
        added |= unsafe { FcConfigAppFontAddFile(config, path.as_ptr()) } != 0;
    }
    if added {
        // SAFETY: as above. Pango drops what it cached of the old config.
        unsafe { pango_fc_font_map_config_changed(font_map.as_ptr().cast()) };
    }
    let ok = added || LOADED.with(|l| l.borrow().get(&family).copied().unwrap_or(false));
    LOADED.with(|l| l.borrow_mut().insert(family, ok));
    ok
}

/// The default font map GTK draws with, when it is fontconfig's (it is on
/// Linux).
fn fc_font_map() -> Option<gtk4::pango::FontMap> {
    let map = gtk4::Label::new(None).pango_context().font_map()?;
    // SAFETY: a plain GType getter.
    let fc = unsafe { gtk4::glib::Type::from_glib(pango_fc_font_map_get_type()) };
    map.type_().is_a(fc).then_some(map)
}

/// The file fontconfig reads `face` from: its own path, or its bytes
/// written once under a name taken from their content.
fn file_of(face: &FontFace) -> Option<PathBuf> {
    if let Some(path) = face.path() {
        return Some(path.to_owned());
    }
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(std::env::temp_dir)
        .join("aluminium-fonts");
    std::fs::create_dir_all(&base).ok()?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    face.data().hash(&mut hasher);
    let path = base.join(format!(
        "{:016x}-{}.ttf",
        hasher.finish(),
        face.data().len()
    ));
    let current = std::fs::metadata(&path).map(|m| m.len()).ok();
    if current != Some(face.data().len() as u64) {
        // Written beside, then renamed: another process reading the same
        // font never sees half a file.
        let partial = path.with_extension(format!("{}.part", std::process::id()));
        std::fs::write(&partial, &face.data()[..]).ok()?;
        std::fs::rename(&partial, &path).ok()?;
    }
    Some(path)
}
