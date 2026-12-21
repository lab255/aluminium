//! App-bundled fonts on GTK: the face a style draws with
//! ([`aluminium_core::fonts::select_face`]) is added to fontconfig as an
//! application font (`FcConfigAppFontAddFile`) the first time it is drawn,
//! and Pango's font map is told the configuration changed.
//!
//! * **The bytes drawn are the bytes checked.** Fontconfig adds files, and
//!   an app's own file can change after the registry read it, so every face
//!   is added from a copy of the registry's bytes in a directory only this
//!   user can write, which goes with the process ([`super::font_copies`]).
//! * **A name selects exactly one face.** Each face gets a fontconfig
//!   family of its own, so neither another weight nor an installed font of
//!   the same name can be drawn in its place; the weight Pango is asked for
//!   is the face's, so it never emboldens a face to make up the difference.
//! * **The app's own fonts are left alone.** Fontconfig can only take out
//!   every application font at once, those the app added itself included, so
//!   nothing is ever taken out: a replaced face stays, under a name nothing
//!   asks for any more, until the process ends.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString, OsString};
use std::os::raw::{c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::font_copies::{storage, store};
use aluminium_core::fonts::{all_faces, current_ids, select_face, FamilyId, FontFace, Instances};
use aluminium_core::protocol::{Figures, FontWeight};
use gtk4::glib::translate::from_glib_none;
use gtk4::glib::{Object, SignalHandlerId, WeakRef};
use gtk4::prelude::*;

/// `FcFontSet`.
#[repr(C)]
struct FcFontSet {
    nfont: c_int,
    sfont: c_int,
    fonts: *mut *mut c_void,
}

/// `FcSetApplication`: the fonts the process added.
const FC_SET_APPLICATION: c_int = 1;

#[link(name = "fontconfig")]
extern "C" {
    fn FcConfigGetCurrent() -> *mut c_void;
    fn FcConfigAppFontAddFile(config: *mut c_void, file: *const c_char) -> c_int;
    fn FcConfigGetFonts(config: *mut c_void, set: c_int) -> *mut FcFontSet;
    fn FcPatternDel(pattern: *mut c_void, object: *const c_char) -> c_int;
    fn FcPatternAddString(
        pattern: *mut c_void,
        object: *const c_char,
        value: *const c_char,
    ) -> c_int;
    fn FcPatternGetString(
        pattern: *mut c_void,
        object: *const c_char,
        n: c_int,
        value: *mut *mut c_char,
    ) -> c_int;
    fn FcPatternGetInteger(
        pattern: *mut c_void,
        object: *const c_char,
        n: c_int,
        value: *mut c_int,
    ) -> c_int;
}

#[link(name = "pangoft2-1.0")]
extern "C" {
    fn pango_fc_font_map_get_type() -> gtk4::glib::ffi::GType;
    fn pango_fc_font_map_get_config(fcfontmap: *mut c_void) -> *mut c_void;
    fn pango_fc_font_map_config_changed(fcfontmap: *mut c_void);
}

#[link(name = "pangocairo-1.0")]
extern "C" {
    fn pango_cairo_font_map_get_default() -> *mut c_void;
}

/// What Pango is asked for to draw a registered family.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Resolved {
    /// The face's own fontconfig family ([`name_of`]).
    pub family: String,
    /// The weight to ask for: a static face's own, else the one requested
    /// as far as the variable face goes.
    pub weight: u16,
    /// `wght=600,opsz=13` for a variable face, as Pango spells variations.
    pub variations: Option<String>,
}

impl Resolved {
    /// The variations as CSS's `font-variation-settings` spells them.
    pub(crate) fn css_variations(&self) -> Option<String> {
        let settings: Vec<String> = self
            .variations
            .as_ref()?
            .split(',')
            .filter_map(|v| v.split_once('='))
            .map(|(axis, value)| format!("\"{axis}\" {value}"))
            .collect();
        Some(settings.join(", "))
    }
}

thread_local! {
    static LOADED: RefCell<Loaded> = RefCell::default();
    /// The font map [`watch`] is connected to, and its handler. Weak, so
    /// that the map can go; once it has, a new one at its address is not
    /// taken for it.
    static WATCHED: RefCell<Option<(WeakRef<Object>, SignalHandlerId)>> =
        const { RefCell::new(None) };
    /// Whether a [`restore`] is to run.
    static RESTORING: Cell<bool> = const { Cell::new(false) };
}

/// How `family` is drawn at `weight` and `size` with `figures`, or `None`
/// when nothing usable is registered under it (it draws in the system font,
/// as it is measured).
pub(crate) fn resolve(
    family: FamilyId,
    weight: FontWeight,
    size: f32,
    figures: Figures,
) -> Option<Resolved> {
    let face = select_face(family, weight, figures, Instances::Variable)?;
    let family = load(&face)?;
    let variations = face
        .variations(weight, size)
        .iter()
        .map(|(tag, value)| format!("{}={value}", String::from_utf8_lossy(tag)))
        .collect::<Vec<_>>()
        .join(",");
    let weight = match face.weight_axis() {
        Some((min, _, max)) => f32::from(weight.0).clamp(min, max).round() as u16,
        None => face.weight().0,
    };
    Some(Resolved {
        family,
        weight,
        variations: (!variations.is_empty()).then_some(variations),
    })
}

/// Whether `family` has a face for the style that could not be loaded, so
/// the next attempt may draw something else.
pub(crate) fn failed(family: FamilyId, weight: FontWeight, figures: Figures) -> bool {
    select_face(family, weight, figures, Instances::Variable)
        .is_some_and(|face| LOADED.with(|l| !l.borrow().faces.contains_key(&face.id())))
}

/// The fontconfig family that is `face` alone. No comma, which separates
/// families for Pango, and nothing CSS would need escaped but quotes.
fn name_of(face: &FontFace) -> String {
    let own: String = face
        .family_name()
        .chars()
        .map(|c| if c == ',' || c.is_control() { ' ' } else { c })
        .collect();
    format!("{own} (app font {})", face.id())
}

/// See that fontconfig has `face`, and under which family. A face that
/// cannot be added is tried again the next time it is asked for.
fn load(face: &FontFace) -> Option<String> {
    let font_map = fc_font_map()?;
    watch(font_map);
    let config = config_of(font_map);
    LOADED.with(|loaded| {
        let mut loaded = loaded.borrow_mut();
        if update(config, &mut loaded, face, &storage) {
            // SAFETY: a live PangoFcFontMap. Pango drops what it cached of
            // the configuration.
            unsafe { pango_fc_font_map_config_changed(font_map) };
        }
        loaded.faces.get(&face.id()).cloned()
    })
}

/// The configuration `font_map`, a live PangoFcFontMap, draws from: without
/// one of its own it uses fontconfig's current one.
fn config_of(font_map: *mut c_void) -> *mut c_void {
    // SAFETY: as said.
    unsafe {
        let own = pango_fc_font_map_get_config(font_map);
        if own.is_null() {
            FcConfigGetCurrent()
        } else {
            own
        }
    }
}

/// Have the faces on screen looked after when the fonts change under them:
/// the app clears its application fonts, or GTK makes a new configuration
/// as the system's fonts change. Fontconfig says nothing of it, but Pango,
/// which must be told for anything to be drawn differently, does.
///
/// `font_map` is the thread's default, which the app can replace: the one
/// before it is let go of.
fn watch(font_map: *mut c_void) {
    // SAFETY: a live GObject, which `from_glib_none` takes a reference to.
    let font_map: Object = unsafe { from_glib_none(font_map.cast()) };
    let watched = WATCHED.take();
    if let Some((map, handler)) = watched {
        match map.upgrade() {
            Some(map) if map == font_map => {
                WATCHED.set(Some((map.downgrade(), handler)));
                return;
            }
            Some(map) => map.disconnect(handler),
            None => {}
        }
    }
    let handler = font_map.connect_local("items-changed", false, |_| {
        // Pango is not done yet, and this may be our own doing: look once
        // the loop runs, which is before it draws.
        if !RESTORING.replace(true) {
            gtk4::glib::idle_add_local_full(gtk4::glib::Priority::DEFAULT, || {
                RESTORING.set(false);
                restore();
                gtk4::glib::ControlFlow::Break
            });
        }
        None
    });
    WATCHED.set(Some((font_map.downgrade(), handler)));
}

/// Give fontconfig back the faces in use that it has lost, under the names
/// widgets ask for them by.
fn restore() {
    let Some(font_map) = fc_font_map() else {
        return;
    };
    watch(font_map);
    let config = config_of(font_map);
    let mut changed = false;
    LOADED.with(|loaded| {
        let mut loaded = loaded.borrow_mut();
        for face in all_faces() {
            if loaded.faces.contains_key(&face.id()) {
                changed |= update(config, &mut loaded, &face, &storage);
            }
        }
    });
    if changed {
        // SAFETY: as in `load`.
        unsafe { pango_fc_font_map_config_changed(font_map) };
        // Something may have been drawn without them.
        for window in gtk4::Window::list_toplevels() {
            redraw(&window);
        }
    }
}

fn redraw(widget: &gtk4::Widget) {
    widget.queue_draw();
    let mut child = widget.first_child();
    while let Some(widget) = child {
        redraw(&widget);
        child = widget.next_sibling();
    }
}

/// What was added to fontconfig of the registry's. Whether it is still
/// there is for [`has`] to say.
#[derive(Default)]
struct Loaded {
    /// The fontconfig family of each face, by [`FontFace::id`]: the faces
    /// registered now, and at most one that was replaced.
    faces: HashMap<u64, String>,
    /// The fontconfig family each file was added under, by the name
    /// [`store`] gives its contents. A face registered again with the same
    /// bytes is not added again.
    files: HashMap<OsString, String>,
}

/// Whether `config` has our `family` among its application fonts.
fn has(config: *mut c_void, family: &str) -> bool {
    app_fonts(config).into_iter().any(|pattern| {
        let mut value = std::ptr::null_mut();
        // SAFETY: a live pattern; on success (0) the string is its own, and
        // is read at once.
        unsafe {
            FcPatternGetString(pattern, c"family".as_ptr(), 0, &mut value) == 0
                && !value.is_null()
                && CStr::from_ptr(value).to_bytes() == family.as_bytes()
        }
    })
}

/// Add `face` to `config` unless it is there. Whether `config` changed.
///
/// Faces that were replaced stay, under names nothing asks for any more:
/// fontconfig takes application fonts out only all at once, the app's own
/// among them, and those would come back as today's rules scan them. The
/// app itself may do that, and ours go with them, so what was added once is
/// not taken to be there: it is added again from the registry's bytes.
fn update(
    config: *mut c_void,
    loaded: &mut Loaded,
    face: &FontFace,
    storage: &dyn Fn() -> Option<PathBuf>,
) -> bool {
    if (loaded.faces.get(&face.id())).is_some_and(|family| has(config, family)) {
        return false;
    }
    loaded.faces.remove(&face.id());
    let Some(file) = storage().and_then(|dir| store(&dir, face.data()).ok()) else {
        return false;
    };
    let contents = file.file_name().unwrap_or_default().to_owned();
    let known = loaded.files.get(&contents).cloned();
    let there = known.as_ref().is_some_and(|family| has(config, family));
    let family = known.unwrap_or_else(|| name_of(face));
    if !there && !add(config, &file, &family) {
        return false;
    }
    loaded.files.insert(contents, family.clone());
    // One is new, so another may have been replaced.
    let live = current_ids();
    loaded.faces.retain(|id, _| live.contains(id));
    loaded.faces.insert(face.id(), family);
    !there
}

/// Add `file` to the application fonts as `family`.
fn add(config: *mut c_void, file: &Path, family: &str) -> bool {
    let (Ok(file), Ok(name)) = (
        CString::new(file.as_os_str().as_bytes()),
        CString::new(family),
    ) else {
        return false;
    };
    let before = app_fonts(config).len();
    // SAFETY: a live configuration and a NUL-terminated path.
    if unsafe { FcConfigAppFontAddFile(config, file.as_ptr()) } == 0 {
        return false;
    }
    let unused = c"aluminium: unused named instance";
    // A variable file is added as itself and as each of its named
    // instances (numbered in the index's upper half, 0x8000 being the
    // variable font); only the former is ours to draw with.
    let mut named = false;
    for &pattern in &app_fonts(config)[before..] {
        let mut index = 0;
        // SAFETY: a live pattern of the configuration's own set, not yet
        // matched against by anyone; constant object names.
        unsafe {
            FcPatternGetInteger(pattern, c"index".as_ptr(), 0, &mut index);
            let instance = (index >> 16) & 0x7FFF;
            let wanted = instance == 0;
            FcPatternDel(pattern, c"family".as_ptr());
            FcPatternDel(pattern, c"familylang".as_ptr());
            let family = if wanted { &name } else { unused };
            let ok = FcPatternAddString(pattern, c"family".as_ptr(), family.as_ptr()) != 0;
            named |= ok && wanted;
        }
    }
    named
}

/// The application fonts of `config`, as patterns it owns.
fn app_fonts(config: *mut c_void) -> Vec<*mut c_void> {
    // SAFETY: null, or a set of `nfont` patterns that lives until the
    // configuration's application fonts change.
    unsafe {
        match FcConfigGetFonts(config, FC_SET_APPLICATION).as_ref() {
            Some(set) if set.nfont > 0 => {
                std::slice::from_raw_parts(set.fonts, set.nfont as usize).to_vec()
            }
            _ => Vec::new(),
        }
    }
}

/// This thread's default font map, which GTK draws with, when it is
/// fontconfig's (it is on Linux).
fn fc_font_map() -> Option<*mut c_void> {
    // SAFETY: the map belongs to Pango and lives as long as the thread;
    // the check accepts any instance, null included.
    unsafe {
        let map = pango_cairo_font_map_get_default();
        let is_fc = gtk4::glib::gobject_ffi::g_type_check_instance_is_a(
            map.cast(),
            pango_fc_font_map_get_type(),
        );
        (is_fc != 0).then_some(map)
    }
}

/// Sizes by style and text, each with its style's family: a registration
/// changes what one family measures, not the others.
#[derive(Default)]
pub(crate) struct SizeCache<V> {
    entries: HashMap<u64, (aluminium_core::FontFamily, Box<str>, V)>,
}

impl<V: Copy> SizeCache<V> {
    /// The value under `key`, if it was stored for this `text` (the key is
    /// a hash).
    pub(crate) fn get(&self, key: u64, text: &str) -> Option<V> {
        let (_, cached, value) = self.entries.get(&key)?;
        (**cached == *text).then_some(*value)
    }
    /// Store a value; at `limit` entries the cache starts over.
    pub(crate) fn insert(
        &mut self,
        key: u64,
        family: aluminium_core::FontFamily,
        text: &str,
        value: V,
        limit: usize,
    ) {
        if self.entries.len() >= limit {
            self.entries.clear();
        }
        self.entries.insert(key, (family, text.into(), value));
    }
    /// Drop what was measured in `families`.
    pub(crate) fn forget(&mut self, families: &[FamilyId]) {
        self.entries.retain(|_, (family, ..)| match family {
            aluminium_core::FontFamily::Named(id) => !families.contains(id),
            _ => true,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::font_copies::tests::Scratch;
    use super::*;
    use aluminium_core::fonts::{faces, register_font, FontSource};
    use aluminium_core::FontFamily;
    use gtk4::glib::subclass::SignalId;
    use gtk4::glib::translate::{from_glib_full, IntoGlib};

    extern "C" {
        fn FcConfigCreate() -> *mut c_void;
        fn FcConfigDestroy(config: *mut c_void);
        fn FcConfigParseAndLoadFromMemory(
            config: *mut c_void,
            buffer: *const c_char,
            complain: c_int,
        ) -> c_int;
        fn FcConfigAppFontClear(config: *mut c_void);
    }

    /// The first string a pattern has for `object`.
    fn string(pattern: *mut c_void, object: &CStr) -> Option<CString> {
        let mut value = std::ptr::null_mut();
        // SAFETY: a live pattern; on success (0) the string is its own, and is
        // copied at once.
        unsafe {
            (FcPatternGetString(pattern, object.as_ptr(), 0, &mut value) == 0 && !value.is_null())
                .then(|| CStr::from_ptr(value).to_owned())
        }
    }

    const DIR: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fonts/typable-sans-interim/"
    );

    fn names(config: *mut c_void) -> Vec<String> {
        app_fonts(config)
            .into_iter()
            .filter_map(|p| string(p, c"family"))
            .map(|s| s.into_string().unwrap())
            .collect()
    }

    /// Have fonts added to `config` from now on called `family`.
    fn rename_scanned(config: *mut c_void, family: &str) {
        let rule = format!(
            "<fontconfig><match target=\"scan\"><edit name=\"family\" mode=\"assign\">\
             <string>{family}</string></edit></match></fontconfig>"
        );
        let rule = CString::new(rule).unwrap();
        // SAFETY: a live configuration and a NUL-terminated document.
        assert_ne!(
            unsafe { FcConfigParseAndLoadFromMemory(config, rule.as_ptr(), 1) },
            0
        );
    }

    /// Against a fontconfig configuration of the test's own: a face that
    /// could not be added is not taken for loaded, a replacement comes under
    /// a name of its own, and a font the app added itself is not touched.
    #[test]
    fn faces_come_to_fontconfig_and_leave_the_apps_own_alone() {
        let dir = Scratch::new("config");
        let storage = || Some(dir.0.clone());
        let register = |source: FontSource| {
            let id = register_font("Loaded Sans", source).unwrap();
            faces(id)[0].clone()
        };
        let file = |name: &str| std::fs::read(format!("{DIR}{name}")).unwrap();
        let regular = register(FontSource::bytes(file("TypableSans-Regular.ttf")));
        // SAFETY: a configuration used and destroyed on this thread.
        let config = unsafe { FcConfigCreate() };
        // The app's own font, as its own rule names it, before any of ours.
        rename_scanned(config, "Editor Private");
        let own = CString::new(format!("{DIR}TypableSans-Medium.ttf")).unwrap();
        // SAFETY: as above, with a NUL-terminated path.
        unsafe { FcConfigAppFontAddFile(config, own.as_ptr()) };
        assert_eq!(names(config), ["Editor Private"]);

        let mut loaded = Loaded::default();
        assert!(!update(config, &mut loaded, &regular, &|| None));
        assert!(loaded.faces.is_empty() && names(config).len() == 1);
        assert!(update(config, &mut loaded, &regular, &storage));
        assert!(!update(config, &mut loaded, &regular, &storage));
        assert_eq!(names(config), ["Editor Private", &name_of(&regular)]);

        // The app's rules change, then a face of ours is replaced.
        rename_scanned(config, "Future scans");
        let mut other = file("TypableSans-Regular.ttf");
        other.push(0);
        let replacement = register(FontSource::bytes(other));
        assert!(update(config, &mut loaded, &replacement, &storage));
        let expected = ["Editor Private", &name_of(&regular), &name_of(&replacement)];
        assert_eq!(names(config), expected);
        assert_eq!(loaded.faces[&replacement.id()], name_of(&replacement));

        // Back to the first file: a new face, which fontconfig has already.
        let again = register(FontSource::bytes(file("TypableSans-Regular.ttf")));
        assert_ne!(again.id(), regular.id());
        assert!(!update(config, &mut loaded, &again, &storage));
        assert_eq!(loaded.faces[&again.id()], name_of(&regular));
        assert_eq!(names(config), expected);

        // The app starts its fonts over, with as many as there were.
        // SAFETY: as above.
        unsafe {
            FcConfigAppFontClear(config);
            for _ in 0..3 {
                FcConfigAppFontAddFile(config, own.as_ptr());
            }
        }
        assert!(update(config, &mut loaded, &again, &storage));
        assert!(!update(config, &mut loaded, &again, &storage));
        let expected = [
            "Future scans",
            "Future scans",
            "Future scans",
            &name_of(&regular),
        ];
        assert_eq!(names(config), expected, "under its old name");
        // And in another configuration, which has none.
        // SAFETY: as above; `config` is used no more.
        let config = unsafe {
            FcConfigDestroy(config);
            FcConfigCreate()
        };
        assert!(update(config, &mut loaded, &again, &storage));
        assert_eq!(names(config), [name_of(&regular)]);

        // However often a slot is swapped, no more is kept than the faces
        // registered and the files there were.
        let files = [&regular, &replacement].map(|face| face.data().to_vec());
        for i in 0..20 {
            let face = register(FontSource::bytes(files[i % 2].clone()));
            update(config, &mut loaded, &face, &storage);
            assert!(loaded.faces.contains_key(&face.id()));
        }
        assert_eq!((loaded.faces.len(), loaded.files.len()), (1, 2));
        // SAFETY: the configuration is used no more.
        unsafe { FcConfigDestroy(config) };
    }

    /// Each default font map is connected to once, and let go of when
    /// another takes its place; none is kept alive, and a new one where a
    /// dead one was is connected to as well.
    #[test]
    fn the_font_map_watched_is_the_one_given() {
        #[link(name = "pangocairo-1.0")]
        extern "C" {
            fn pango_cairo_font_map_new() -> *mut c_void;
        }
        // SAFETY: a new map, whose reference `Object` takes over.
        let new = || -> Object { unsafe { from_glib_full(pango_cairo_font_map_new().cast()) } };
        let watch = |map: &Object| super::watch(map.as_ptr().cast());
        let signal = SignalId::lookup("items-changed", new().type_()).unwrap();
        // How many handlers `map` has: they are blocked one at a time.
        let handlers = |map: &Object| {
            use gtk4::glib::gobject_ffi as ffi;
            let mut found = Vec::new();
            // SAFETY: a live object and its own signal; each handler that is
            // blocked is unblocked again.
            unsafe {
                loop {
                    let none: *mut c_void = std::ptr::null_mut();
                    let id = ffi::g_signal_handler_find(
                        map.as_ptr(),
                        ffi::G_SIGNAL_MATCH_ID | ffi::G_SIGNAL_MATCH_UNBLOCKED,
                        signal.into_glib(),
                        0,
                        none.cast(),
                        none,
                        none,
                    );
                    if id == 0 {
                        break;
                    }
                    ffi::g_signal_handler_block(map.as_ptr(), id);
                    found.push(id);
                }
                for &id in &found {
                    ffi::g_signal_handler_unblock(map.as_ptr(), id);
                }
            }
            found.len()
        };
        let (a, b) = (new(), new());
        watch(&a);
        watch(&a);
        assert_eq!((handlers(&a), handlers(&b)), (1, 0));
        watch(&b);
        watch(&b);
        assert_eq!((handlers(&a), handlers(&b)), (0, 1));
        watch(&a);
        assert_eq!((handlers(&a), handlers(&b)), (1, 0));
        drop((a, b));

        let mut addresses = std::collections::HashSet::new();
        let reused = (0..1000).any(|_| {
            let map = new();
            watch(&map);
            assert_eq!(handlers(&map), 1);
            let weak = map.downgrade();
            let again = !addresses.insert(map.as_ptr() as usize);
            drop(map);
            assert!(weak.upgrade().is_none(), "kept alive");
            again
        });
        assert!(reused, "no address came twice");
    }

    #[test]
    fn a_registration_forgets_only_its_familys_sizes() {
        let [a, b] = ["Cache A", "Cache B"].map(FamilyId::new);
        let mut cache = SizeCache::default();
        cache.insert(1, FontFamily::Named(a), "a", 1.0, 8);
        cache.insert(2, FontFamily::Named(b), "b", 2.0, 8);
        cache.insert(3, FontFamily::System, "s", 3.0, 8);
        cache.forget(&[a]);
        assert_eq!(cache.get(1, "a"), None);
        assert_eq!(cache.get(2, "b"), Some(2.0));
        assert_eq!(cache.get(3, "s"), Some(3.0));
        assert_eq!(cache.get(3, "other text"), None);
    }
}
