//! App-bundled fonts on Win32 (W6-F1): every control draws its text with
//! GDI, which knows static faces only, so a registered family
//! ([`aluminium_core::fonts`]) is drawn in the static face CSS's weight
//! rule picks ([`Instances::Static`]), installed with GDI privately
//! (`AddFontMemResourceEx`: visible to this process only) when it is first
//! drawn.
//!
//! * **A name selects exactly one face.** GDI picks a font by name and
//!   weight among all it knows, so a face installed under its own name
//!   could lose to an installed font, or to another weight. Each is
//!   installed with a `name` table made here ([`private_font`]), a family
//!   of its own.
//! * **Installed once, for every UI thread.** An [`Installed`] face is
//!   shared by all threads that draw it, whichever families it is
//!   registered under, and removed from GDI when the last [`FontCache`]
//!   that has a font of it lets go: when the face is replaced, or the UI
//!   that drew it ends.
//!
//! Tabular figures in a registered family select its tabular face
//! ([`FontFace::is_tabular`], the Tnum static), since GDI cannot turn on
//! the `tnum` feature. A variable face is drawn at its default instance;
//! the headless measurer for Windows measures the same faces.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use aluminium_core::fonts::{all_faces, generation, select_face, FontFace, Instances};
use aluminium_core::protocol::{Figures, FontFamily, FontWeight};
use aluminium_core::theme::TypeStyle;

use super::kit::Kit;

use windows::core::BOOL;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
use windows::Win32::Graphics::Gdi::{
    AddFontMemResourceEx, DeleteObject, RemoveFontMemResourceEx, HFONT,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumThreadWindows, GetWindowThreadProcessId, SendMessageW, WM_GETFONT,
};

/// A face GDI has, removed when the last user drops it.
pub(super) struct Installed {
    /// The handle of `AddFontMemResourceEx`.
    handle: isize,
    /// The GDI face name that selects it, NUL-terminated.
    name: [u16; 32],
    /// The registered file it was made from.
    data: Arc<[u8]>,
}

impl Drop for Installed {
    fn drop(&mut self) {
        // SAFETY: the handle came from AddFontMemResourceEx and is removed
        // once. A font still made from it would keep drawing in it, but
        // each user deletes its fonts first (`FontCache`).
        unsafe {
            let _ = RemoveFontMemResourceEx(HANDLE(self.handle as *mut _));
        }
    }
}

/// Every face the process has installed, for all its UI threads.
static INSTALLED: Mutex<Vec<Weak<Installed>>> = Mutex::new(Vec::new());

thread_local! {
    /// [`FontFace::id`] → its installation, so measuring takes no lock and
    /// compares no files; `None` for a face GDI refused.
    static KNOWN: RefCell<HashMap<u64, Option<Weak<Installed>>>> = RefCell::new(HashMap::new());
}

/// What GDI draws a registered family with.
pub(super) struct Resolved {
    /// The GDI face name, NUL-terminated.
    pub(super) face: [u16; 32],
    pub(super) weight: u16,
    /// Keeps the face installed; goes into the [`FontCache`] with the font.
    pub(super) installed: Arc<Installed>,
}

/// How `family` is drawn at `weight` with `figures`, or `None` for the
/// system font: a family that is not registered, or not registered by
/// name.
pub(super) fn resolve(family: FontFamily, weight: u16, figures: Figures) -> Option<Resolved> {
    let FontFamily::Named(id) = family else {
        return None;
    };
    let face = select_face(id, FontWeight(weight), figures, Instances::Static)?;
    let installed = installed(&face)?;
    Some(Resolved {
        face: installed.name,
        weight: face.weight().0,
        installed,
    })
}

fn installed(face: &FontFace) -> Option<Arc<Installed>> {
    let known = KNOWN.with(|k| k.borrow().get(&face.id()).cloned());
    match known {
        Some(None) => return None,
        Some(Some(weak)) => {
            if let Some(installed) = weak.upgrade() {
                return Some(installed);
            }
        }
        None => {}
    }
    let installed = install(face);
    KNOWN.with(|k| {
        let mut known = k.borrow_mut();
        known.retain(|_, i| i.as_ref().is_none_or(|w| w.strong_count() > 0));
        known.insert(face.id(), installed.as_ref().map(Arc::downgrade));
    });
    installed
}

/// The process's installation of `face`'s file, made unless there is one.
fn install(face: &FontFace) -> Option<Arc<Installed>> {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    // Held throughout, so two threads never install the same file.
    let mut all = INSTALLED.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|w| w.strong_count() > 0);
    let same = all
        .iter()
        .filter_map(Weak::upgrade)
        .find(|i| i.data == *face.data());
    if same.is_some() {
        return same;
    }
    let name = private_name(
        face.legacy_family_name(),
        NEXT.fetch_add(1, Ordering::Relaxed),
    );
    let file = private_font(face.data(), &name)?;
    let len = u32::try_from(file.len()).ok()?;
    let mut count = 0u32;
    // SAFETY: `file` is a whole font file, valid for its length; GDI copies
    // it.
    let handle = unsafe {
        AddFontMemResourceEx(
            file.as_ptr().cast(),
            len,
            None,
            // GDI writes the count through this pointer.
            (&raw mut count).cast_const(),
        )
    };
    if handle.0.is_null() {
        return None;
    }
    let installed = Arc::new(Installed {
        handle: handle.0 as isize,
        name: super::text::face_buffer(&name),
        data: Arc::clone(face.data()),
    });
    if count == 0 {
        return None;
    }
    all.push(Arc::downgrade(&installed));
    Some(installed)
}

/// A name no other font has, within GDI's 31 UTF-16 units: the font's own,
/// cut short, and a number.
fn private_name(own: &str, number: u32) -> String {
    let mut units = 0;
    let own: String = own
        // GDI turns a font whose name starts with @ on its side.
        .trim_start_matches('@')
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= 20
        })
        .collect();
    format!("{own} #{number}")
}

/// Tables left out of the font given to GDI: a signature the new names
/// would break, and what makes a font variable. GDI lists a variable
/// font's named instances as families of their own; without these it is the
/// static font of its default instance.
const LEFT_OUT: [&[u8; 4]; 9] = [
    b"DSIG", b"STAT", b"avar", b"cvar", b"fvar", b"gvar", b"HVAR", b"MVAR", b"VVAR",
];

/// The font file `data` (the first face of a collection) with `name` as
/// its only name. `None` if its table directory makes no sense, or its
/// tables add up to more than the file, which the registry has ruled out.
pub(super) fn private_font(data: &[u8], name: &str) -> Option<Vec<u8>> {
    let u16_at = |at: usize| {
        Some(usize::from(u16::from_be_bytes(
            *data.get(at..)?.first_chunk()?,
        )))
    };
    let u32_at = |at: usize| {
        let value = u32::from_be_bytes(*data.get(at..)?.first_chunk()?);
        usize::try_from(value).ok()
    };
    let start = if data.starts_with(b"ttcf") {
        u32_at(12)?
    } else {
        0
    };
    let names = name_table(name);
    let mut tables: Vec<([u8; 4], Cow<'_, [u8]>)> = vec![(*b"name", names.into())];
    let mut taken = 0usize;
    for i in 0..u16_at(start + 4)? {
        let record = start + 12 + i * 16;
        let tag: [u8; 4] = *data.get(record..)?.first_chunk()?;
        if tag == *b"name" || LEFT_OUT.contains(&&tag) {
            continue;
        }
        let (at, len) = (u32_at(record + 8)?, u32_at(record + 12)?);
        let table = data.get(at..at.checked_add(len)?)?;
        // Tables apart from each other are no more than the file they are
        // in. The registry refuses others; nothing is copied before this.
        taken = taken.checked_add(len)?;
        if taken > data.len() {
            return None;
        }
        tables.push((tag, table.into()));
    }
    if let Some((_, head)) = tables.iter_mut().find(|(tag, _)| tag == b"head") {
        // checkSumAdjustment, zero while the sums are made.
        head.to_mut().get_mut(8..12)?.fill(0);
    }
    tables.sort();
    let count = tables.len();
    let size = tables
        .iter()
        .try_fold(12 + count * 16, |size, (_, table)| {
            size.checked_add(table.len().checked_next_multiple_of(4)?)
        })?;
    // Every offset is below it.
    u32::try_from(size).ok()?;
    let mut file = Vec::with_capacity(size);
    file.extend_from_slice(data.get(start..start + 4)?);
    let power = count.ilog2();
    let range = 16usize << power;
    for v in [count, range, power as usize, count * 16 - range] {
        file.extend_from_slice(&u16::try_from(v).ok()?.to_be_bytes());
    }
    let mut offset = 12 + count * 16;
    let mut head = None;
    for (tag, table) in &tables {
        if tag == b"head" {
            head = Some(offset);
        }
        file.extend_from_slice(tag);
        for v in [checksum(table), offset as u32, table.len() as u32] {
            file.extend_from_slice(&v.to_be_bytes());
        }
        offset += table.len().next_multiple_of(4);
    }
    for (_, table) in &tables {
        file.extend_from_slice(table);
        file.resize(file.len().next_multiple_of(4), 0);
    }
    let adjustment = 0xB1B0_AFBAu32.wrapping_sub(checksum(&file));
    file.get_mut(head? + 8..)?
        .get_mut(..4)?
        .copy_from_slice(&adjustment.to_be_bytes());
    Some(file)
}

/// The sum of a table's big-endian words, the last one filled up with
/// zeros.
fn checksum(table: &[u8]) -> u32 {
    table.chunks(4).fold(0u32, |sum, chunk| {
        let mut word = [0; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

/// A `name` table that calls the font `name`, for Windows in English.
fn name_table(name: &str) -> Vec<u8> {
    let postscript: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
    // Family, subfamily, unique id, full name, version, PostScript name.
    let strings = [name, "Regular", name, name, "Version 1.0", &postscript];
    let mut records = Vec::new();
    let mut storage = Vec::new();
    for (id, string) in (1u16..).zip(strings) {
        let text: Vec<u8> = string.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let (len, at) = (text.len() as u16, storage.len() as u16);
        for v in [3, 1, 0x409, id, len, at] {
            records.extend_from_slice(&v.to_be_bytes());
        }
        storage.extend_from_slice(&text);
    }
    let count = strings.len() as u16;
    let mut table = Vec::new();
    for v in [0, count, 6 + count * 12] {
        table.extend_from_slice(&v.to_be_bytes());
    }
    table.extend_from_slice(&records);
    table.extend_from_slice(&storage);
    table
}

/// Size in points as `f32` bits, weight, dpi, face name.
pub(super) type FontKey = (u32, u16, u32, [u16; 32]);

/// The GDI fonts one user (a window tree's controls, or a measurer) has
/// made, each with its line height (`tmHeight`) in pixels. The face is the
/// UI face or a registered one's ([`resolve`]), so a family that gains a
/// face after mount resolves to a new entry.
#[derive(Default)]
pub(super) struct FontCache {
    entries: HashMap<FontKey, CachedFont>,
    /// The registry generation the entries were last compared with.
    seen: u64,
    /// Fonts of replaced faces were still in use then.
    left: bool,
}

struct CachedFont {
    font: HFONT,
    line_px: i32,
    /// The registered face the font is of, installed as long as the font
    /// exists.
    installed: Option<Arc<Installed>>,
}

// Runs before the field `installed` is dropped: the font goes before its
// face.
impl Drop for CachedFont {
    fn drop(&mut self) {
        if !self.font.0.is_null() {
            // SAFETY: a font the cache owns; its owner has destroyed the
            // controls that used it, or found none that does.
            unsafe {
                let _ = DeleteObject(self.font.into());
            }
        }
    }
}

impl FontCache {
    /// The font under `key` and its line height in pixels.
    pub(super) fn get(&self, key: &FontKey) -> Option<(HFONT, i32)> {
        self.entries.get(key).map(|c| (c.font, c.line_px))
    }

    /// Hand `font` to the cache, with the installed face it is of.
    pub(super) fn insert(
        &mut self,
        key: FontKey,
        font: HFONT,
        line_px: i32,
        installed: Option<Arc<Installed>>,
    ) {
        self.entries.insert(
            key,
            CachedFont {
                font,
                line_px,
                installed,
            },
        );
    }

    /// Whether faces may have been replaced since [`Self::sweep`].
    pub(super) fn needs_sweep(&self) -> bool {
        self.left || self.seen != generation()
    }

    /// Delete the fonts of faces no longer registered, and with them their
    /// installations. One that is `in_use` stays until the next sweep.
    pub(super) fn sweep(&mut self, in_use: &dyn Fn(HFONT) -> bool) {
        self.seen = generation();
        let live = all_faces();
        let mut left = false;
        self.entries.retain(|_, cached| {
            let Some(installed) = &cached.installed else {
                return true;
            };
            if live.iter().any(|f| *f.data() == installed.data) {
                return true;
            }
            let keep = in_use(cached.font);
            left |= keep;
            keep
        });
        self.left = left;
    }
}

/// The fonts the windows of this thread are set to draw with.
pub(super) fn fonts_in_use() -> Vec<HFONT> {
    unsafe extern "system" fn collect(hwnd: HWND, fonts: LPARAM) -> BOOL {
        // SAFETY: `fonts` is the vector below, which outlives the
        // enumeration on this same thread; `hwnd` is live, and the message
        // is only sent within the thread, so it cannot wait on another.
        unsafe {
            if GetWindowThreadProcessId(hwnd, None) == GetCurrentThreadId() {
                let font = SendMessageW(hwnd, WM_GETFONT, None, None);
                (*(fonts.0 as *mut Vec<HFONT>)).push(HFONT(font.0 as *mut _));
            }
        }
        BOOL(1)
    }
    unsafe extern "system" fn collect_tree(hwnd: HWND, fonts: LPARAM) -> BOOL {
        // SAFETY: as in `collect`.
        unsafe {
            let _ = collect(hwnd, fonts);
            let _ = EnumChildWindows(Some(hwnd), Some(collect), fonts);
        }
        BOOL(1)
    }
    let mut fonts: Vec<HFONT> = Vec::new();
    // SAFETY: the callbacks run during the call only, with a pointer to
    // `fonts`.
    unsafe {
        let _ = EnumThreadWindows(
            GetCurrentThreadId(),
            Some(collect_tree),
            LPARAM(&raw mut fonts as isize),
        );
    }
    fonts
}

/// How many live installations there are of the file `data` (tests).
#[cfg(test)]
pub(super) fn installations_of(data: &[u8]) -> usize {
    INSTALLED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter_map(Weak::upgrade)
        .filter(|i| *i.data == *data)
        .count()
}

/// A font, deleted with this, and the app's face it is of.
pub(super) struct Font {
    pub(super) font: HFONT,
    pub(super) _face: Option<Arc<super::fonts::Installed>>,
}

impl Drop for Font {
    fn drop(&mut self) {
        // SAFETY: our own font, selected into no DC any more.
        unsafe {
            let _ = DeleteObject(self.font.into());
        }
    }
}

/// `style` at `dpi`, in the app's registered font when it names one.
pub(super) fn make_font(kit: &Kit, style: &TypeStyle, dpi: u32) -> Font {
    let (weight, size) = (style.weight.0, style.size);
    match resolve(style.family, weight, style.figures) {
        Some(app) => Font {
            font: super::text::create_font(&app.face, size, app.weight, dpi),
            _face: Some(app.installed),
        },
        None => Font {
            font: super::text::create_font(&kit.face, size, weight, dpi),
            _face: None,
        },
    }
}
