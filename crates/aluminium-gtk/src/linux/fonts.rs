//! App-bundled fonts on GTK: the face a style draws with
//! ([`aluminium_core::fonts::select_face`]) is added to fontconfig as an
//! application font (`FcConfigAppFontAddFile`) the first time it is drawn,
//! and Pango's font map is told the configuration changed.
//!
//! * **The bytes drawn are the bytes checked.** Fontconfig adds files, and
//!   an app's own file can change after the registry read it, so every face
//!   is added from a copy of the registry's bytes in a directory only this
//!   user can write ([`storage`]). Copies are named by content, so runs
//!   share them, and compared with the bytes before use.
//! * **A name selects exactly one face.** Each face gets a fontconfig
//!   family of its own, so neither another weight nor an installed font of
//!   the same name can be drawn in its place; the weight Pango is asked for
//!   is the face's, so it never emboldens a face to make up the difference.
//! * **Replaced faces go.** When the registry drops a face that was loaded,
//!   the application fonts are cleared and those still registered are added
//!   again.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::hash::{Hash, Hasher};
use std::io::{self, Write};
use std::os::raw::{c_char, c_int, c_void};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use aluminium_core::fonts::{
    all_faces, current_ids, generation, select_face, FamilyId, FontFace, Instances,
};
use aluminium_core::protocol::{Figures, FontWeight};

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
    fn FcConfigAppFontClear(config: *mut c_void);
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

extern "C" {
    fn geteuid() -> u32;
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
    /// Faces fontconfig has, by [`FontFace::id`].
    static LOADED: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
    /// The registry generation `LOADED` was last compared with.
    static SEEN: Cell<u64> = const { Cell::new(0) };
    /// The fontconfig configuration the faces were added to.
    static CONFIG: Cell<*mut c_void> = const { Cell::new(std::ptr::null_mut()) };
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
    if !load(&face) {
        return None;
    }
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
        family: name_of(&face),
        weight,
        variations: (!variations.is_empty()).then_some(variations),
    })
}

/// Whether `family` has a face for the style that could not be loaded, so
/// the next attempt may draw something else.
pub(crate) fn failed(family: FamilyId, weight: FontWeight, figures: Figures) -> bool {
    select_face(family, weight, figures, Instances::Variable)
        .is_some_and(|face| LOADED.with(|l| !l.borrow().contains(&face.id())))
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

/// See that fontconfig has `face`. A face that cannot be added is tried
/// again the next time it is asked for.
fn load(face: &FontFace) -> bool {
    let Some(font_map) = fc_font_map() else {
        return false;
    };
    // SAFETY: `font_map` is a live PangoFcFontMap; without a configuration
    // of its own it uses fontconfig's current one.
    let config = unsafe {
        let own = pango_fc_font_map_get_config(font_map);
        if own.is_null() {
            FcConfigGetCurrent()
        } else {
            own
        }
    };
    LOADED.with(|loaded| {
        let mut loaded = loaded.borrow_mut();
        // GTK makes a new configuration when the system's fonts change, and
        // the application fonts stay behind in the old one.
        if CONFIG.replace(config) != config || app_fonts(config).len() < loaded.len() {
            loaded.clear();
        }
        if update(config, &mut loaded, face, &storage) {
            // SAFETY: as above. Pango drops what it cached of the
            // configuration.
            unsafe { pango_fc_font_map_config_changed(font_map) };
        }
        loaded.contains(&face.id())
    })
}

/// Add `face` to `config` unless it is there, and take out those that were
/// replaced. Whether `config` changed.
fn update(
    config: *mut c_void,
    loaded: &mut HashSet<u64>,
    face: &FontFace,
    storage: &dyn Fn() -> Option<PathBuf>,
) -> bool {
    let changed = forget_replaced(config, loaded, storage);
    if loaded.contains(&face.id()) || !add(config, face, storage) {
        return changed;
    }
    loaded.insert(face.id());
    true
}

/// Take faces the registry no longer has out of fontconfig, which can only
/// remove every application font at once: the others are added again.
/// Whether anything changed.
fn forget_replaced(
    config: *mut c_void,
    loaded: &mut HashSet<u64>,
    storage: &dyn Fn() -> Option<PathBuf>,
) -> bool {
    let now = generation();
    if SEEN.replace(now) == now {
        return false;
    }
    let live = current_ids();
    if loaded.is_subset(&live) {
        return false;
    }
    // Application fonts the app added by itself.
    let ours = storage();
    let mut others: Vec<CString> = app_fonts(config)
        .into_iter()
        .filter_map(|pattern| string(pattern, c"file"))
        .filter(|file| {
            let path = Path::new(std::ffi::OsStr::from_bytes(file.to_bytes()));
            ours.as_deref().is_none_or(|dir| !path.starts_with(dir))
        })
        .collect();
    others.dedup();
    // SAFETY: a live configuration; NUL-terminated paths.
    unsafe {
        FcConfigAppFontClear(config);
        for file in &others {
            FcConfigAppFontAddFile(config, file.as_ptr());
        }
    }
    let keep: Vec<_> = all_faces()
        .into_iter()
        .filter(|f| loaded.contains(&f.id()))
        .collect();
    loaded.clear();
    loaded.extend(
        keep.iter()
            .filter(|f| add(config, f, storage))
            .map(|f| f.id()),
    );
    true
}

/// Add `face` to the application fonts under its own family.
fn add(config: *mut c_void, face: &FontFace, storage: &dyn Fn() -> Option<PathBuf>) -> bool {
    let Some(file) = storage().and_then(|dir| store(&dir, face.data()).ok()) else {
        return false;
    };
    let Ok(file) = CString::new(file.into_os_string().into_vec()) else {
        return false;
    };
    let before = app_fonts(config).len();
    // SAFETY: a live configuration and a NUL-terminated path.
    if unsafe { FcConfigAppFontAddFile(config, file.as_ptr()) } == 0 {
        return false;
    }
    let Ok(name) = CString::new(name_of(face)) else {
        return false;
    };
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

/// The directory for the copies: the session's runtime directory, else the
/// user's cache.
fn storage() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    let cache = gtk4::glib::user_cache_dir();
    runtime
        .into_iter()
        .chain([cache])
        .map(|base| base.join("aluminium-fonts"))
        .find(|dir| private_dir(dir).is_ok())
}

/// Make `dir`, or see that it is one that only this user can write.
fn private_dir(dir: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    // Not through a link: it could lead anywhere.
    let found = std::fs::symlink_metadata(dir)?;
    // SAFETY: a plain getter.
    if !found.is_dir() || found.uid() != unsafe { geteuid() } {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if found.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// The file in `dir` that holds exactly `data`, written unless it is there.
fn store(dir: &Path, data: &[u8]) -> io::Result<PathBuf> {
    let hash = |salt: u8| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (salt, data).hash(&mut hasher);
        hasher.finish()
    };
    let path = dir.join(format!("{:016x}{:016x}.ttf", hash(0), hash(1)));
    let holds_it = || -> io::Result<bool> {
        let regular = std::fs::symlink_metadata(&path)?.is_file();
        Ok(regular && std::fs::read(&path)? == data)
    };
    if !matches!(holds_it(), Ok(true)) {
        // Written beside, then renamed: another process reading the same
        // font never sees half a file.
        let partial = path.with_extension(format!("{}.part", std::process::id()));
        let _ = std::fs::remove_file(&partial);
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&partial)
            .and_then(|mut file| file.write_all(data))
            .and_then(|()| std::fs::rename(&partial, &path));
        if let Err(err) = written {
            let _ = std::fs::remove_file(&partial);
            return Err(err);
        }
        if !holds_it()? {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    Ok(path)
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
    use super::*;
    use aluminium_core::fonts::{faces, register_font, FontSource};
    use aluminium_core::FontFamily;

    /// A directory of the test's own, removed when it is done.
    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("alu-{name}-{}", std::process::id()));
            private_dir(&dir).unwrap();
            Scratch(dir)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    extern "C" {
        fn FcConfigCreate() -> *mut c_void;
        fn FcConfigDestroy(config: *mut c_void);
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

    /// Against a fontconfig configuration of the test's own: a face that
    /// could not be added is not taken for loaded, and a replaced one goes
    /// without the fonts the app added itself.
    #[test]
    fn faces_come_and_go_in_fontconfig() {
        let dir = Scratch::new("config");
        let storage = || Some(dir.0.clone());
        let register = |file: &str| {
            register_font("Loaded Sans", FontSource::path(format!("{DIR}{file}"))).unwrap()
        };
        let id = register("TypableSans-Regular.ttf");
        let regular = faces(id)[0].clone();
        // SAFETY: a configuration used and destroyed on this thread.
        let config = unsafe { FcConfigCreate() };
        let mut loaded = HashSet::new();
        assert!(!update(config, &mut loaded, &regular, &|| None));
        assert!(loaded.is_empty() && names(config).is_empty());
        assert!(update(config, &mut loaded, &regular, &storage));
        assert!(loaded.contains(&regular.id()));
        assert_eq!(names(config), [name_of(&regular)]);
        assert!(!update(config, &mut loaded, &regular, &storage));
        assert_eq!(names(config).len(), 1, "added once");

        // The app's own, by its own name.
        let own = CString::new(format!("{DIR}TypableSans-Medium.ttf")).unwrap();
        // SAFETY: as above, with a NUL-terminated path.
        unsafe { FcConfigAppFontAddFile(config, own.as_ptr()) };
        let own_names = names(config).split_off(1);
        let mut other = std::fs::read(format!("{DIR}TypableSans-Regular.ttf")).unwrap();
        other.push(0);
        register_font("Loaded Sans", FontSource::bytes(other)).unwrap();
        let replacement = faces(id)[0].clone();
        assert!(update(config, &mut loaded, &replacement, &storage));
        assert_eq!(loaded, HashSet::from([replacement.id()]));
        let mut expected = own_names;
        expected.push(name_of(&replacement));
        assert_eq!(names(config), expected);
        // SAFETY: the configuration is used no more.
        unsafe { FcConfigDestroy(config) };
    }

    #[test]
    fn a_stored_copy_is_compared_by_content_not_length() {
        let dir = Scratch::new("store");
        let path = store(&dir.0, b"the font").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"the font");
        assert_eq!(store(&dir.0, b"the font").unwrap(), path);
        // Of the same length, and not the font.
        std::fs::write(&path, b"no font!").unwrap();
        assert_eq!(store(&dir.0, b"the font").unwrap(), path);
        assert_eq!(std::fs::read(&path).unwrap(), b"the font");
        assert_ne!(store(&dir.0, b"another!").unwrap(), path);
        let files = std::fs::read_dir(&dir.0).unwrap().count();
        assert_eq!(files, 2, "no partial files are left");
    }

    #[test]
    fn the_storage_is_private_to_the_user() {
        let dir = Scratch::new("private");
        let open = dir.0.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
        private_dir(&open).unwrap();
        let mode = std::fs::metadata(&open).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        // A link in its place is refused.
        let link = dir.0.join("link");
        std::os::unix::fs::symlink(&open, &link).unwrap();
        assert!(private_dir(&link).is_err());
        let file = store(&open, b"the font").unwrap();
        let mode = std::fs::metadata(file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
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
