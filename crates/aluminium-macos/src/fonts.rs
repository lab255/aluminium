//! App-bundled fonts on AppKit: each registered face
//! ([`aluminium_core::fonts`]) is made into a font descriptor from its
//! bytes once, registered with Core Text for the process
//! (`CTFontManagerRegisterFontDescriptors`), and drawn as a `CTFont` made
//! from that very descriptor (toll-free bridged to `NSFont`), so the face
//! drawn is the face the core chose (`fonts::select_face`), whatever names
//! other faces share. A variable face gets its `wght` from the text's
//! weight and its `opsz` from the size; tabular figures turn on the `tnum`
//! feature (kNumberSpacingType / kMonospacedNumbersSelector). A face the
//! registry has replaced is unregistered, and its bytes go with the last
//! `NSFont` made from it.
//!
//! Fonts are made on the main thread only, like every other AppKit object
//! here, so the cache is thread-local.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

use aluminium_core::fonts::{current_ids, generation, select_face, FamilyId, FontFace, Instances};
use aluminium_core::protocol::{Figures, FontWeight};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSFont, NSFontDescriptor, NSFontFeatureSelectorIdentifierKey, NSFontFeatureSettingsAttribute,
    NSFontFeatureTypeIdentifierKey, NSFontVariationAttribute,
};
use objc2_core_foundation::{CFArray, CFData, CFRetained};
use objc2_core_text::{
    CTFont, CTFontDescriptor, CTFontManagerCreateFontDescriptorFromData,
    CTFontManagerRegisterFontDescriptors, CTFontManagerScope,
    CTFontManagerUnregisterFontDescriptors,
};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

/// AAT feature type `kNumberSpacingType` and its selector
/// `kMonospacedNumbersSelector`: Core Text's spelling of OpenType `tnum`.
const NUMBER_SPACING_TYPE: i64 = 6;
const MONOSPACED_NUMBERS_SELECTOR: i64 = 0;

thread_local! {
    /// Face id → the face's descriptor, made and registered once (`None`:
    /// Core Text could not read the face).
    static LOADED: RefCell<HashMap<u64, Option<CFRetained<CTFontDescriptor>>>> =
        RefCell::new(HashMap::new());
    /// The registry generation `LOADED` was last compared with.
    static SEEN: Cell<u64> = const { Cell::new(0) };
}

/// Unregister the faces the registry has replaced and let them go.
fn forget_replaced() {
    let now = generation();
    if SEEN.replace(now) == now {
        return;
    }
    let live = current_ids();
    let gone: Vec<_> = LOADED.with(|loaded| {
        let mut loaded = loaded.borrow_mut();
        let gone = loaded.extract_if(|id, _| !live.contains(id));
        gone.filter_map(|(_, descriptor)| descriptor).collect()
    });
    if gone.is_empty() {
        return;
    }
    let array = CFArray::from_retained_objects(&gone);
    // SAFETY: an array of font descriptors, as the call wants; no handler
    // is asked for. One that was never registered (its name was taken) is
    // skipped.
    unsafe {
        CTFontManagerUnregisterFontDescriptors(
            array.as_opaque(),
            CTFontManagerScope::Process,
            None,
        );
    }
}

/// The descriptor of `face`, made from its data and registered for the
/// process on first use; `None` when Core Text cannot read it (it then
/// draws in the system font).
fn face_descriptor(face: &FontFace) -> Option<CFRetained<CTFontDescriptor>> {
    LOADED.with(|loaded| {
        loaded
            .borrow_mut()
            .entry(face.id())
            .or_insert_with(|| {
                let data = CFData::from_bytes(face.data());
                // SAFETY: `data` is a live CFData holding the whole file.
                let descriptor = unsafe { CTFontManagerCreateFontDescriptorFromData(&data) }?;
                // Process scope, so a lookup by name finds it too. A face
                // whose PostScript name another registered face has (a
                // variable font beside its own static Regular) is refused
                // by name; it is still drawn, from its own descriptor, so
                // the outcome is not waited for.
                let array = CFArray::from_retained_objects(std::slice::from_ref(&descriptor));
                // SAFETY: an array of font descriptors, as the call wants;
                // no handler is asked for.
                unsafe {
                    CTFontManagerRegisterFontDescriptors(
                        array.as_opaque(),
                        CTFontManagerScope::Process,
                        true,
                        None,
                    );
                }
                Some(descriptor)
            })
            .clone()
    })
}

/// The font `family` draws with at `size` points, `weight` and `figures`,
/// or `None` when nothing (readable) is registered under it: the caller
/// draws the system font, as it measures it.
pub(crate) fn registered_font(
    family: FamilyId,
    size: f32,
    weight: FontWeight,
    figures: Figures,
) -> Option<Retained<NSFont>> {
    let face: Arc<FontFace> = select_face(family, weight, figures, Instances::Variable)?;
    forget_replaced();
    let base = face_descriptor(&face)?;
    let attributes = descriptor(&face, size, weight, figures);
    // SAFETY: `NSFontDescriptor` is toll-free bridged to `CTFontDescriptor`.
    let attributes: &CTFontDescriptor =
        unsafe { &*(Retained::as_ptr(&attributes) as *const CTFontDescriptor) };
    // SAFETY: a null matrix is the identity; both descriptors are live.
    let font: CFRetained<CTFont> = unsafe {
        let plain = CTFont::with_font_descriptor(&base, f64::from(size), std::ptr::null());
        plain.copy_with_attributes(f64::from(size), std::ptr::null(), Some(attributes))
    };
    // SAFETY: `CTFont` is toll-free bridged to `NSFont`; the retain is
    // handed over from the `CFRetained`.
    let raw = CFRetained::into_raw(font).cast::<NSFont>();
    unsafe { Retained::from_raw(raw.as_ptr()) }
}

/// The attributes a registered face is drawn with: a variable face's axis
/// settings (Core Text would set `opsz` to the size too, but says so
/// nowhere) and the `tnum` feature (tabular figures).
fn descriptor(
    face: &FontFace,
    size: f32,
    weight: FontWeight,
    figures: Figures,
) -> Retained<NSFontDescriptor> {
    let mut keys: Vec<&NSString> = Vec::new();
    let mut values: Vec<Retained<AnyObject>> = Vec::new();
    let axes = face.variations(weight, size);
    if !axes.is_empty() {
        // Core Text names an axis by its tag as a number.
        let (tags, settings): (Vec<_>, Vec<_>) = axes
            .iter()
            .map(|&(tag, value)| {
                (
                    NSNumber::new_u32(u32::from_be_bytes(tag)),
                    NSNumber::new_f64(f64::from(value)),
                )
            })
            .unzip();
        let tags: Vec<&NSNumber> = tags.iter().map(|n| &**n).collect();
        let settings: Vec<&NSNumber> = settings.iter().map(|n| &**n).collect();
        let axes = NSDictionary::from_slices(&tags, &settings);
        // SAFETY: AppKit's attribute-name constant.
        keys.push(unsafe { NSFontVariationAttribute });
        values.push(Retained::into_super(Retained::into_super(axes)));
    }
    if figures == Figures::Tabular {
        // SAFETY: AppKit's attribute-name constants.
        let (type_key, selector_key) = unsafe {
            (
                NSFontFeatureTypeIdentifierKey,
                NSFontFeatureSelectorIdentifierKey,
            )
        };
        let setting = NSDictionary::from_slices(
            &[type_key, selector_key],
            &[
                &*NSNumber::new_i64(NUMBER_SPACING_TYPE),
                &*NSNumber::new_i64(MONOSPACED_NUMBERS_SELECTOR),
            ],
        );
        let settings = NSArray::from_retained_slice(&[setting]);
        // SAFETY: AppKit's attribute-name constant.
        keys.push(unsafe { NSFontFeatureSettingsAttribute });
        values.push(Retained::into_super(Retained::into_super(settings)));
    }
    let values: Vec<&AnyObject> = values.iter().map(|v| &**v).collect();
    let attributes = NSDictionary::from_slices(&keys, &values);
    // SAFETY: the dictionary's keys are font attribute names and its values
    // the types Core Text documents for them.
    unsafe { NSFontDescriptor::fontDescriptorWithFontAttributes(Some(&attributes)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aluminium_core::fonts::register_font;
    use aluminium_core::fonts::FontSource;

    const REGULAR: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fonts/typable-sans-interim/TypableSans-Regular.ttf"
    ));
    const VARIABLE: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fonts/typable-sans-interim/TypableSans[wght,opsz,GRAD].ttf"
    ));

    fn has(descriptor: &NSFontDescriptor, key: &NSString) -> bool {
        descriptor.fontAttributes().objectForKey(key).is_some()
    }

    /// Tabular figures ask Core Text for `tnum`; a variable face is given
    /// its weight. (Core Text drops a feature the face lacks, so the drawn
    /// font is checked natively, not here.)
    #[test]
    fn the_descriptor_asks_for_tnum_and_the_weight() {
        let statics = register_font("Descriptor Static", FontSource::bytes(REGULAR)).unwrap();
        let face = &aluminium_core::fonts::faces(statics)[0];
        // SAFETY: AppKit's attribute-name constants.
        let (features, variations) =
            unsafe { (NSFontFeatureSettingsAttribute, NSFontVariationAttribute) };
        let tabular = descriptor(face, 13.0, FontWeight::REGULAR, Figures::Tabular);
        assert!(has(&tabular, features));
        assert!(!has(&tabular, variations), "a static face has no axes");
        let plain = descriptor(face, 13.0, FontWeight::REGULAR, Figures::Proportional);
        assert!(!has(&plain, features));

        let variable = register_font("Descriptor Variable", FontSource::bytes(VARIABLE)).unwrap();
        let face = &aluminium_core::fonts::faces(variable)[0];
        let heavy = descriptor(face, 13.0, FontWeight(950), Figures::Proportional);
        assert!(has(&heavy, variations));
    }

    /// A replaced face is unregistered and its descriptor (with its copy
    /// of the file) let go; the others stay loaded.
    #[test]
    fn a_replaced_face_is_let_go() {
        let id = register_font("Replaced Mac", FontSource::bytes(REGULAR)).unwrap();
        let kept = register_font("Kept Mac", FontSource::bytes(REGULAR)).unwrap();
        let draw = |id| registered_font(id, 13.0, FontWeight::REGULAR, Figures::Proportional);
        assert!(draw(id).is_some() && draw(kept).is_some());
        let face = |id| aluminium_core::fonts::faces(id)[0].id();
        let (old, bystander) = (face(id), face(kept));
        let mut other = REGULAR.to_vec();
        other.push(0);
        register_font("Replaced Mac", FontSource::bytes(other)).unwrap();
        assert!(draw(id).is_some());
        LOADED.with(|loaded| {
            let loaded = loaded.borrow();
            assert!(!loaded.contains_key(&old), "the replaced face is loaded");
            assert!(loaded.contains_key(&face(id)) && loaded.contains_key(&bystander));
        });
    }
}
