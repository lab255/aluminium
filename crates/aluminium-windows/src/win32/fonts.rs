//! App-bundled fonts on Win32 (W6-F1): every control draws its text with
//! GDI, which knows static faces only, so a registered family
//! ([`aluminium_core::fonts`]) is drawn in the static face nearest the
//! weight asked for ([`Instances::Static`]), registered with GDI privately
//! (`AddFontMemResourceEx`: visible to this process only, gone when it
//! exits) the first time it is drawn. GDI names a face by its legacy
//! family name (nameID 1, "Typable Sans SemiBold") and weight, which is
//! what the font is created with.
//!
//! Tabular figures in a registered family select its tabular face
//! ([`FontFace::is_tabular`], the Tnum static), since GDI cannot turn on
//! the `tnum` feature. A variable face is drawn at its default instance;
//! the headless measurer measures the same faces.

use std::cell::RefCell;
use std::collections::HashMap;

use aluminium_core::fonts::{select_face, FontFace, Instances};
use aluminium_core::protocol::{Figures, FontFamily, FontWeight};
use windows::Win32::Graphics::Gdi::AddFontMemResourceEx;

thread_local! {
    /// Faces handed to GDI, and whether GDI took them.
    static LOADED: RefCell<HashMap<u64, bool>> = RefCell::new(HashMap::new());
}

/// The GDI face name (NUL-terminated) and weight that draw `family` at
/// `weight` with `figures`, or `None` for the system font: a family that
/// is not registered, or not registered by name.
pub(super) fn resolve(
    family: FontFamily,
    weight: u16,
    figures: Figures,
) -> Option<([u16; 32], u16)> {
    let FontFamily::Named(id) = family else {
        return None;
    };
    let face = select_face(id, FontWeight(weight), figures, Instances::Static)?;
    if !load(&face) {
        return None;
    }
    Some((
        super::text::face_buffer(face.legacy_family_name()),
        face.weight().0,
    ))
}

/// Register `face` with GDI for this process, once.
fn load(face: &FontFace) -> bool {
    if let Some(ok) = LOADED.with(|l| l.borrow().get(&face.id()).copied()) {
        return ok;
    }
    let data = face.data();
    let mut count = 0u32;
    // SAFETY: `data` is a whole font file, valid for its length; GDI copies
    // it. The handle is never removed: a registered face lives for the
    // process, as the registry's does.
    let handle = unsafe {
        AddFontMemResourceEx(
            data.as_ptr().cast(),
            u32::try_from(data.len()).unwrap_or(u32::MAX),
            None,
            // GDI writes the count through this pointer.
            (&raw mut count).cast_const(),
        )
    };
    let ok = !handle.0.is_null() && count > 0;
    LOADED.with(|l| l.borrow_mut().insert(face.id(), ok));
    ok
}
