//! Fonts of a `TextBlock`: the system's, the one with fixed width, and those that the
//! app brings (`aluminium_core::fonts`).
//!
//! XAML takes a font of the app's from its resources only, and from a file only. So
//! each face is asked for by an address among the resources that is nobody's, XAML's
//! resource manager asks what is there ([`answer`]), and gets a file of this process:
//! the registered bytes, written when the face is first drawn. The file is open as long
//! as the face is in use. So nobody else can write to it, and Windows deletes it when
//! it is closed, however the program ends.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use aluminium_core::fonts::{select_face, FontFace, Instances};
use aluminium_core::protocol::{Figures, FontFamily as Family, FontWeight as Weight};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_TEMPORARY, FILE_FLAG_DELETE_ON_CLOSE, FILE_SHARE_DELETE, FILE_SHARE_READ,
};
use windows_core::{EventRevoker, Interface};

use super::Result;
use crate::bindings::*;
use crate::handler;

/// With fixed width: Windows 11 has the one, all have the other.
pub(crate) const MONO: &str = "Cascadia Mono, Consolas";

/// Where the faces are among the resources.
const FOLDER: &str = "aluminium-fonts";

/// A face that XAML can draw. It goes when nothing draws in it.
pub(crate) struct Installed {
    /// By which XAML knows it.
    source: String,
    path: PathBuf,
    _open: File,
}

/// By [`FontFace::id`]. `None`: it could not be done, which was said.
static FACES: Mutex<Option<HashMap<u64, Option<Weak<Installed>>>>> = Mutex::new(None);

/// What a text is drawn in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Font {
    pub family: Family,
    pub weight: u16,
    pub figures: Figures,
}

impl Font {
    pub const PLAIN: Font = Font {
        family: Family::System,
        weight: 400,
        figures: Figures::Proportional,
    };

    /// The face of the app's own, if it is one.
    fn face(self) -> Option<(Arc<Installed>, Arc<FontFace>)> {
        let chosen = match self.family {
            Family::Named(id) => {
                select_face(id, Weight(self.weight), self.figures, Instances::Variable)
            }
            _ => None,
        };
        chosen.and_then(|face| Some((installed(&face)?, face)))
    }

    /// As XAML knows it. `None`: the control's own.
    fn source(self, face: Option<&Installed>) -> Result<Option<FontFamily>> {
        let source = match face {
            Some(installed) => &*installed.source,
            None if self.family == Family::Mono => MONO,
            None => return Ok(None),
        };
        FontFamily::CreateInstanceWithName(source).map(Some)
    }

    fn put_figures(self, on: &DependencyObject) -> Result<()> {
        let even = self.figures == Figures::Tabular || self.family == Family::MonoDigits;
        let figures = match even {
            true => FontNumeralAlignment::Tabular,
            false => FontNumeralAlignment::Normal,
        };
        Typography::SetNumeralAlignment(on, figures)
    }

    /// Give it to `control`, whose texts have it from there. The weight stays as it is.
    /// What comes back is to be kept as long as the control draws in it.
    pub fn put_on(self, control: &IControl) -> Result<Option<Arc<Installed>>> {
        let face = self.face();
        let object = control.cast::<DependencyObject>()?;
        match self.source(face.as_ref().map(|(installed, _)| &**installed))? {
            Some(source) => control.SetFontFamily(&source)?,
            None => object.ClearValue(&Control::FontFamilyProperty()?)?,
        }
        self.put_figures(&object)?;
        Ok(face.map(|(installed, _)| installed))
    }

    /// Give it to `block`. What comes back is to be kept as long as the block draws in
    /// it.
    pub fn put(self, block: &TextBlock) -> Result<Option<Arc<Installed>>> {
        let face = self.face();
        match self.source(face.as_ref().map(|(installed, _)| &**installed))? {
            Some(source) => block.SetFontFamily(&source)?,
            None => {
                let object = block.cast::<DependencyObject>()?;
                object.ClearValue(&TextBlock::FontFamilyProperty()?)?;
            }
        }
        // That of the face: XAML would thicken one that is lighter than what it is
        // asked for.
        let weight = face
            .as_ref()
            .map_or(self.weight, |(_, face)| match face.weight_axis() {
                Some((min, _, max)) => f32::from(self.weight).clamp(min, max).round() as u16,
                None => face.weight().0,
            });
        block.SetFontWeight(FontWeight { weight })?;
        self.put_figures(&block.cast()?)?;
        Ok(face.map(|(installed, _)| installed))
    }
}

fn installed(face: &FontFace) -> Option<Arc<Installed>> {
    let mut faces = FACES.lock().unwrap_or_else(PoisonError::into_inner);
    let faces = faces.get_or_insert_default();
    match faces.get(&face.id()) {
        Some(None) => return None,
        Some(Some(known)) => {
            if let Some(known) = known.upgrade() {
                return Some(known);
            }
        }
        None => {}
    }
    let made = match install(face) {
        Ok(made) => Some(Arc::new(made)),
        Err(why) => {
            let name = face.family_name();
            eprintln!("aluminium-winui: the font \"{name}\" is not used: {why}");
            None
        }
    };
    faces.retain(|_, one| one.as_ref().is_none_or(|one| one.strong_count() > 0));
    faces.insert(face.id(), made.as_ref().map(Arc::downgrade));
    made
}

fn install(face: &FontFace) -> std::result::Result<Installed, String> {
    // Its address ends with its name, and there a comma would begin another font.
    let names = [face.family_name(), face.legacy_family_name()];
    let name = (names.into_iter())
        .find(|name| !name.is_empty() && !name.contains([',', '#']))
        .ok_or("XAML cannot find it by its name")?;
    let kind = match face.data().get(..4) {
        Some(b"ttcf") => "ttc",
        Some(b"OTTO") => "otf",
        _ => "ttf",
    };
    // Never the same address again: XAML remembers what it found there, and that file is
    // gone when the face was.
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    let file = format!("{}-{next}.{kind}", face.id());
    let (path, mut open) = new_file(&file).map_err(|why| format!("its file: {why}"))?;
    (open.write_all(face.data())).map_err(|why| format!("{}: {why}", path.display()))?;
    Ok(Installed {
        source: format!("ms-appx:///{FOLDER}/{file}#{name}"),
        path,
        _open: open,
    })
}

/// In the user's folder for such files, by a name that is not taken.
fn new_file(name: &str) -> std::io::Result<(PathBuf, File)> {
    let folder = std::env::temp_dir();
    loop {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |since| since.as_nanos() as u64);
        let process = std::process::id();
        let path = folder.join(format!("aluminium-{process}-{now:x}-{name}"));
        let open = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0)
            .attributes(FILE_ATTRIBUTE_TEMPORARY.0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
            .open(&path);
        match open {
            Err(why) if why.kind() == std::io::ErrorKind::AlreadyExists => {}
            open => return open.map(|open| (path, open)),
        }
    }
}

/// The file of the face that is asked for as `name`, if it is one.
fn file_of(name: &str) -> Option<PathBuf> {
    let (_, file) = name.split_once(FOLDER)?;
    let id = file.trim_start_matches('/').split('-').next()?;
    let faces = FACES.lock().unwrap_or_else(PoisonError::into_inner);
    let face = faces
        .as_ref()?
        .get(&id.parse().ok()?)?
        .as_ref()?
        .upgrade()?;
    Some(face.path.clone())
}

/// Tell XAML where the faces are, when it asks `resources` for one.
pub(super) fn answer(resources: &IResourceManager) -> Result<EventRevoker> {
    resources.ResourceNotFound(handler!(move |args: ResourceNotFoundEventArgs| {
        let Some(path) = args.Name().ok().and_then(|name| file_of(&name.to_string())) else {
            return;
        };
        let path = path.to_string_lossy();
        // Refused, the text is drawn in the system's font.
        let _ = ResourceCandidate::CreateInstance(ResourceCandidateKind::FilePath, &path)
            .and_then(|found| args.SetResolvedCandidate(&found));
    }))
}
