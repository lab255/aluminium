//! App-bundled fonts: a process-wide registry of font files the app ships,
//! named by family.
//!
//! An app registers a font file (its bytes, or a path) under a family name
//! with [`register_font`] (or [`App::font`](crate::App::font), or
//! [`Op::RegisterFont`](crate::tree::Op::RegisterFont) from a binding), then
//! selects it with [`FontFamily::Named`](crate::FontFamily::Named): on a
//! text element (`Text::font_family`), or for a whole theme through the
//! type scale's family slots ([`FontSlots`](crate::theme::FontSlots)).
//! Nothing changes for an app that registers nothing: every preset keeps
//! the platform's system font.
//!
//! * **By name.** A family is a name, interned to a [`FamilyId`] in
//!   process: `FamilyId` is a small `Copy` handle, so text styles stay
//!   `Copy`, and it travels on the wire as its name. Names compare without
//!   regard to ASCII case.
//! * **At any time.** Registration may happen before the app runs or while
//!   it runs. A registration bumps [`generation`]; the core then re-measures
//!   the text that uses the family and re-sends its font, so what was drawn
//!   in the system font switches to the registered one.
//! * **Unknown families fall back.** A family nobody registered draws and
//!   measures as the system font, with no error and a one-time warning in
//!   debug builds.
//! * **Faces.** A family may hold several files: static instances (one per
//!   weight), a variable font, and tabular-figures statics. Which face a
//!   backend draws with is [`select_face`]'s answer (CSS's weight rule), so
//!   every backend and the headless measurers pick alike. Win32 draws with
//!   GDI, which only uses static instances, and draws
//!   [`Figures::Tabular`](crate::protocol::Figures) in the family's
//!   tabular static (a face whose name says `Tnum`).
//! * **One face per slot.** A slot is a family, a weight (a variable
//!   font's range), a style and figures. Registering into an occupied slot
//!   replaces the face in it: the last registration wins.
//!
//! The registry is process-wide, as font registration is on every
//! platform (CoreText's process scope, fontconfig's application fonts,
//! GDI's private fonts). See `docs/FONTS.md`.

#[doc(hidden)]
pub mod fixture;
mod sfnt;
mod var;

use crate::protocol::{Figures, FontMetrics, FontWeight, Size, TextStyle};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

// ---------------------------------------------------------------------------
// Family names

/// A font family's name, interned: a `Copy` handle that compares, hashes
/// and travels like its name. Two names that differ only in ASCII case are
/// the same family (the first spelling is kept).
///
/// ```
/// use aluminium_core::fonts::FamilyId;
/// let id = FamilyId::new("Typable Sans");
/// assert_eq!(id, FamilyId::new("typable sans"));
/// assert_eq!(id.name(), "Typable Sans");
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FamilyId(u16);

/// The id every name past the first 65 535 gets: a family that can never be
/// registered, so it draws in the system font. Two bytes keep
/// [`FontFamily`](crate::FontFamily), and every style holding one, small.
const OVERFLOW: u16 = u16::MAX;

#[derive(Default)]
struct Interner {
    names: Vec<&'static str>,
    ids: HashMap<String, u16>,
}

fn interner() -> MutexGuard<'static, Interner> {
    static NAMES: OnceLock<Mutex<Interner>> = OnceLock::new();
    NAMES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl FamilyId {
    /// The id of the family `name` (surrounding whitespace ignored),
    /// interning it on first use. Interning does not register anything:
    /// a family is drawn with registered faces only once
    /// [`register_font`] has been called for it.
    pub fn new(name: &str) -> FamilyId {
        let name = name.trim();
        let key = name.to_ascii_lowercase();
        let mut interner = interner();
        if let Some(&id) = interner.ids.get(&key) {
            return FamilyId(id);
        }
        let id = match u16::try_from(interner.names.len()) {
            Ok(id) if id < OVERFLOW => id,
            _ => return FamilyId(OVERFLOW),
        };
        // Family names are few and live for the process, like the fonts
        // registered under them; leaking one keeps `name` a plain `&str`.
        interner
            .names
            .push(Box::leak(name.to_owned().into_boxed_str()));
        interner.ids.insert(key, id);
        FamilyId(id)
    }

    /// The family's name, as first spelled (empty for a name interned past
    /// the 65 535th, which never draws in a registered face).
    pub fn name(self) -> &'static str {
        interner()
            .names
            .get(usize::from(self.0))
            .copied()
            .unwrap_or("")
    }
}

impl fmt::Debug for FamilyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("FamilyId").field(&self.name()).finish()
    }
}

impl fmt::Display for FamilyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// On the wire a family is its name, interned again on arrival.
#[cfg(feature = "wire")]
impl serde::Serialize for FamilyId {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_newtype_struct("FamilyId", self.name())
    }
}

#[cfg(feature = "wire")]
impl<'de> serde::Deserialize<'de> for FamilyId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        #[serde(rename = "FamilyId")]
        struct Name(String);
        let Name(name) = Name::deserialize(d)?;
        Ok(FamilyId::new(&name))
    }
}

// ---------------------------------------------------------------------------
// Sources and errors

/// Where a font file comes from.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FontSource {
    /// The file's bytes, as `include_bytes!` gives them.
    Bytes(Arc<[u8]>),
    /// A file on disk, read when it is registered. A relative path is
    /// relative to the process's working directory.
    Path(PathBuf),
}

impl FontSource {
    /// A font from its bytes (`FontSource::bytes(include_bytes!("x.ttf"))`).
    pub fn bytes(bytes: impl AsRef<[u8]>) -> Self {
        FontSource::Bytes(Arc::from(bytes.as_ref()))
    }

    /// A font file on disk.
    pub fn path(path: impl Into<PathBuf>) -> Self {
        FontSource::Path(path.into())
    }
}

impl fmt::Debug for FontSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // The bytes would bury everything else in a log.
            FontSource::Bytes(bytes) => write!(f, "Bytes({} bytes)", bytes.len()),
            FontSource::Path(path) => f.debug_tuple("Path").field(path).finish(),
        }
    }
}

/// On the wire: the bytes, or the path as a string.
#[cfg(feature = "wire")]
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename = "FontSource")]
enum WireFontSource {
    Bytes(Vec<u8>),
    /// Lossless, as file-dialog paths are (`NativePath`).
    Path(crate::tree::NativePath),
}

#[cfg(feature = "wire")]
impl serde::Serialize for FontSource {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            FontSource::Bytes(bytes) => WireFontSource::Bytes(bytes.to_vec()),
            FontSource::Path(path) => {
                WireFontSource::Path(crate::tree::NativePath::from_path(path))
            }
        }
        .serialize(s)
    }
}

#[cfg(feature = "wire")]
impl<'de> serde::Deserialize<'de> for FontSource {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match WireFontSource::deserialize(d)? {
            WireFontSource::Bytes(bytes) => FontSource::Bytes(Arc::from(bytes)),
            WireFontSource::Path(path) => FontSource::Path(path.to_path_buf()),
        })
    }
}

/// Why a font could not be registered.
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum FontError {
    /// The family name is empty.
    EmptyFamily,
    /// The file could not be read.
    Io { path: PathBuf, message: String },
    /// Not a TrueType or OpenType font (WOFF and WOFF2 are refused: no
    /// native text stack registers them).
    Unsupported { reason: String },
    /// An OpenType file whose tables are truncated or inconsistent.
    Malformed { reason: String },
    /// The process has interned 65 535 family names already.
    TooManyFamilies,
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FontError::EmptyFamily => f.write_str("a font family needs a name"),
            FontError::Io { path, message } => {
                write!(f, "cannot read font {}: {message}", path.display())
            }
            FontError::Unsupported { reason } => {
                write!(f, "unsupported font ({reason}); use a TTF or OTF file")
            }
            FontError::Malformed { reason } => write!(f, "malformed font: {reason}"),
            FontError::TooManyFamilies => f.write_str("too many font family names"),
        }
    }
}

impl std::error::Error for FontError {}

// ---------------------------------------------------------------------------
// Faces

/// The vertical metrics of a face, in font units.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct FaceMetrics {
    pub units_per_em: u16,
    /// Above the baseline, positive.
    pub ascender: i16,
    /// Below the baseline, positive.
    pub descender: i16,
    pub line_gap: i16,
    /// GDI's line (`OS/2` `usWinAscent` and `usWinDescent`), both positive.
    pub win_ascent: u16,
    pub win_descent: u16,
}

/// The text stack a headless measurer stands in for: how it picks a face
/// and what it adds up.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum TextStack {
    /// Core Text and Pango: any instance of a variable face, `tnum`, pair
    /// kerning, fractional advances, the typographic line.
    Shaping,
    /// GDI at 100% scale: static instances, no OpenType features to turn
    /// on, advances, kerning and line metrics each in whole pixels, the
    /// Windows line.
    Gdi,
}

/// One registered font file, read once at registration. Backends load it
/// into their text stack from [`FontFace::data`] (or [`FontFace::path`])
/// and look it up by the names it declares.
pub struct FontFace {
    id: u64,
    family: FamilyId,
    data: Arc<[u8]>,
    path: Option<PathBuf>,
    tabular: bool,
    face: sfnt::Face,
}

impl fmt::Debug for FontFace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FontFace")
            .field("family", &self.family)
            .field("postscript", &self.face.names.postscript)
            .field("weight", &self.face.weight)
            .field("variable", &self.is_variable())
            .field("tabular", &self.tabular)
            .finish()
    }
}

impl FontFace {
    /// Unique for the process: a key for a backend's cache of loaded faces.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The family it was registered under.
    pub fn family(&self) -> FamilyId {
        self.family
    }

    /// The whole font file.
    pub fn data(&self) -> &Arc<[u8]> {
        &self.data
    }

    /// The file it was read from, when it was registered by path.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The typographic family the font declares (nameID 16, else 1): the
    /// name fontconfig and Core Text group its weights under.
    pub fn family_name(&self) -> &str {
        &self.face.names.typographic_family
    }

    /// The legacy family (nameID 1): a static "Medium" instance is usually
    /// its own legacy family, `Typable Sans Medium`.
    pub fn legacy_family_name(&self) -> &str {
        &self.face.names.family
    }

    /// The style within the typographic family (nameID 17, else 2).
    pub fn style_name(&self) -> &str {
        &self.face.names.typographic_subfamily
    }

    /// The PostScript name (nameID 6).
    pub fn postscript_name(&self) -> &str {
        &self.face.names.postscript
    }

    /// The face's weight (`OS/2` `usWeightClass`); a variable face's
    /// default instance.
    pub fn weight(&self) -> FontWeight {
        FontWeight(self.face.weight)
    }

    pub fn is_italic(&self) -> bool {
        self.face.italic
    }

    /// Whether the font has variation axes (`fvar`).
    pub fn is_variable(&self) -> bool {
        !self.face.axes.is_empty()
    }

    /// The `wght` axis as (min, default, max), for a variable face.
    pub fn weight_axis(&self) -> Option<(f32, f32, f32)> {
        self.face
            .axes
            .iter()
            .find(|a| &a.tag == b"wght")
            .map(|a| (a.min, a.default, a.max))
    }

    /// Whether this face's figures are tabular: a static instance meant for
    /// [`Figures::Tabular`] where the text stack cannot switch the OpenType
    /// `tnum` feature (Win32's GDI).
    pub fn is_tabular(&self) -> bool {
        self.tabular
    }

    pub fn metrics(&self) -> FaceMetrics {
        let m = self.face.metrics;
        FaceMetrics {
            units_per_em: m.units_per_em,
            ascender: m.ascender,
            descender: m.descender,
            line_gap: m.line_gap,
            win_ascent: m.win_ascent,
            win_descent: m.win_descent,
        }
    }

    /// Whether the face has a glyph for `c`.
    pub fn has_glyph(&self, c: char) -> bool {
        self.face.glyphs.glyph(c).is_some()
    }

    /// The weight this face draws `want` at, by an instance of its `wght`
    /// axis when `instances` allows: CSS matches `want` against it.
    fn weight_for(&self, want: u16, instances: Instances) -> u16 {
        match self.weight_axis() {
            Some((min, _, max)) if instances == Instances::Variable => {
                f32::from(want).clamp(min, max).round() as u16
            }
            _ => self.face.weight,
        }
    }

    /// The axis settings a text stack that draws variable instances gives
    /// this face for text of `size` points at `weight`: (tag, value) for
    /// each axis it sets. `wght` follows the weight and `opsz` (optical
    /// size) the size, as CSS and Core Text have it; the other axes stay at
    /// their defaults. Empty for a static face.
    pub fn variations(&self, weight: FontWeight, size: f32) -> Vec<([u8; 4], f32)> {
        self.face
            .axes
            .iter()
            .filter_map(|axis| {
                let value = match &axis.tag {
                    b"wght" => f32::from(weight.0),
                    b"opsz" => size,
                    _ => return None,
                };
                Some((axis.tag, value.clamp(axis.min, axis.max)))
            })
            .collect()
    }

    /// The instance `style` draws, for [`Self::line_width_as`].
    fn coordinates(&self, style: &TextStyle, stack: TextStack) -> Vec<f32> {
        if stack == TextStack::Gdi || !self.is_variable() {
            return Vec::new();
        }
        let set = self.variations(style.weight, style.size);
        self.face.normalize(|axis| {
            set.iter()
                .find(|(tag, _)| *tag == axis.tag)
                .map_or(axis.default, |&(_, value)| value)
        })
    }

    /// The natural width of one line of `text` in `style`, as `stack` lays
    /// it out: the advances of its glyphs plus the font's pair kerning. A
    /// character the face lacks takes the system font's average advance, as
    /// the native stacks fall back to a system face for it. No other
    /// shaping.
    fn line_width_as(
        &self,
        text: &str,
        style: &TextStyle,
        coords: &[f32],
        stack: TextStack,
    ) -> f32 {
        let glyphs = &self.face.glyphs;
        let upem = f32::from(self.face.metrics.units_per_em);
        let fallback = style.size * FALLBACK_ADVANCE;
        if stack == TextStack::Gdi {
            // The em, every advance and every pair's kerning in whole
            // pixels.
            let scale = gdi_em(style.size) / upem;
            let kerns = self.face.has_substitutions;
            let mut width = 0.0;
            let mut previous: Option<u16> = None;
            for c in text.chars() {
                let glyph = glyphs.glyph(c);
                width += match glyph {
                    Some(g) => (f32::from(glyphs.advance(g)) * scale).round(),
                    None => fallback,
                };
                if let (true, Some(p), Some(g)) = (kerns, previous, glyph) {
                    width += (glyphs.kerning_at(p, g, &[]) * scale).round();
                }
                previous = glyph;
            }
            return width;
        }
        let tabular = style.figures == Figures::Tabular;
        let scale = style.size / upem;
        let mut units = 0.0f64;
        let mut missing = 0u32;
        let mut previous: Option<u16> = None;
        for c in text.chars() {
            let Some(mut g) = glyphs.glyph(c) else {
                missing += 1;
                previous = None;
                continue;
            };
            if tabular {
                g = glyphs.tabular(g);
            }
            if let Some(p) = previous {
                units += f64::from(glyphs.kerning_at(p, g, coords));
            }
            units += f64::from(glyphs.advance_at(g, coords));
            previous = Some(g);
        }
        units as f32 * scale + missing as f32 * fallback
    }

    /// One line's natural ascent, descent and gap at `size` points.
    fn line_as(&self, size: f32, stack: TextStack) -> (f32, f32, f32) {
        let m = self.face.metrics;
        let upem = f32::from(m.units_per_em);
        match stack {
            TextStack::Gdi => {
                let px = |units: u16| (f32::from(units) * gdi_em(size) / upem).round();
                (px(m.win_ascent), px(m.win_descent), 0.0)
            }
            TextStack::Shaping => {
                let points = |units: i16| f32::from(units) * size / upem;
                (points(m.ascender), points(m.descender), points(m.line_gap))
            }
        }
    }

    /// The face's own metrics at `style`, for a measurer that measures
    /// with it ([`HeuristicMeasurer`](crate::HeuristicMeasurer) does).
    pub(crate) fn font_metrics(&self, style: &TextStyle, stack: TextStack) -> FontMetrics {
        let (ascent, descent, gap) = self.line_as(style.size, stack);
        let line = self.measure("", style, None, stack).height;
        // A taller line puts its extra above the glyphs, as AppKit does; a
        // compressed one takes its cut from the ascent.
        let ascent = (ascent + line - (ascent + descent + gap)).clamp(0.0, line);
        FontMetrics {
            ascent,
            descent,
            line_gap: (line - ascent - descent).max(0.0),
        }
    }

    /// Measure `text` in this face, by the rules of
    /// [`TextMeasurer::measure`](crate::TextMeasurer::measure): lines break
    /// at `\n`; with `max_width` words wrap greedily at spaces, never
    /// narrower than the longest word.
    pub(crate) fn measure(
        &self,
        text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
        stack: TextStack,
    ) -> Size {
        let (ascent, descent, gap) = self.line_as(style.size, stack);
        let natural_line = (ascent + descent + gap) * style.line_height.unwrap_or(1.0);
        let line_h = match stack {
            TextStack::Shaping => natural_line.ceil(),
            TextStack::Gdi => natural_line.round().max(1.0),
        };
        if text.is_empty() {
            return Size::new(0.0, line_h);
        }
        let coords = self.coordinates(style, stack);
        let width = |s: &str| self.line_width_as(s, style, &coords, stack);
        let natural = text.lines().map(width).fold(0.0f32, f32::max);
        let lines = match max_width {
            Some(max) if natural > max => {
                let longest_word = text.split_whitespace().map(width).fold(0.0f32, f32::max);
                let limit = max.max(longest_word);
                let space = width(" ");
                let wrapped: usize = text
                    .lines()
                    .map(|line| {
                        let mut count = 1;
                        let mut used: Option<f32> = None;
                        for word in line.split_whitespace() {
                            let w = width(word);
                            used = Some(match used {
                                Some(u) if u + space + w <= limit + 0.01 => u + space + w,
                                Some(_) => {
                                    count += 1;
                                    w
                                }
                                None => w,
                            });
                        }
                        count
                    })
                    .sum();
                let width = limit.min(natural);
                return Size::new(width.ceil(), (wrapped.max(1) as f32 * line_h).ceil());
            }
            _ => text.lines().count().max(1),
        };
        Size::new(natural.ceil(), (lines as f32 * line_h).ceil())
    }
}

/// GDI's em for text of `size` points at 100% scale: whole pixels.
fn gdi_em(size: f32) -> f32 {
    size.round().max(1.0)
}

/// The advance, in ems, of a character a registered face lacks: the
/// heuristic measurer's regular system-font advance.
const FALLBACK_ADVANCE: f32 = 0.58;

// ---------------------------------------------------------------------------
// The registry

#[derive(Default)]
struct Registry {
    families: HashMap<FamilyId, Vec<Arc<FontFace>>>,
    warned: HashSet<FamilyId>,
    next_face: u64,
    /// The family each registration added a face to, by the generation it
    /// made: registrations are few, so the log is kept whole.
    log: Vec<(u64, FamilyId)>,
}

fn registry() -> MutexGuard<'static, Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

static GENERATION: AtomicU64 = AtomicU64::new(0);

/// How a registration says which figures a face has.
///
/// The default, `None` in [`FontRegistration::figures`], reads it from the
/// font's names: a face whose family or style name has the word `Tnum` (as
/// Typable names its tabular static) is tabular.
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct FontRegistration {
    pub family: String,
    pub source: FontSource,
    /// `Some(Figures::Tabular)` marks the face as the family's tabular
    /// static whatever its name; `Some(Figures::Proportional)` marks it as
    /// an ordinary face even if its name says `Tnum`.
    pub figures: Option<Figures>,
}

impl FontRegistration {
    pub fn new(family: impl Into<String>, source: FontSource) -> Self {
        Self {
            family: family.into(),
            source,
            figures: None,
        }
    }

    /// Say which figures the face has, instead of reading its name.
    pub fn figures(mut self, figures: Figures) -> Self {
        self.figures = Some(figures);
        self
    }
}

/// Register one font file under `family` for this process. Returns the
/// family's id. Registering the same file under the same family again does
/// nothing and succeeds.
///
/// A family has one face for each weight (or, of a variable font, weight
/// range), style (upright or italic) and figures. **The last registration
/// wins:** another file for the same slot replaces the face there, its
/// bytes are freed, and text drawn in it is drawn and laid out again.
///
/// The whole file is checked first; one that is damaged is an error and
/// changes nothing.
///
/// Callable at any time, from any thread. The core picks a registration up
/// at its next batch: it re-measures the text that uses the family and
/// re-sends its font, so register from the UI thread (in
/// [`App::on_start`](crate::App::on_start) or an event handler) to see it at
/// once.
pub fn register_font(family: &str, source: FontSource) -> Result<FamilyId, FontError> {
    register(FontRegistration::new(family, source))
}

/// [`register_font`] with the full set of options.
pub fn register(registration: FontRegistration) -> Result<FamilyId, FontError> {
    let FontRegistration {
        family,
        source,
        figures,
    } = registration;
    if family.trim().is_empty() {
        return Err(FontError::EmptyFamily);
    }
    let (data, path) = match source {
        FontSource::Bytes(bytes) => (bytes, None),
        FontSource::Path(path) => match std::fs::read(&path) {
            Ok(bytes) => (Arc::from(bytes), Some(path)),
            Err(e) => {
                return Err(FontError::Io {
                    path,
                    message: e.to_string(),
                })
            }
        },
    };
    let face = sfnt::parse(&data).map_err(|e| match e {
        sfnt::ParseError::Unsupported(r) => FontError::Unsupported { reason: r.into() },
        sfnt::ParseError::Malformed(r) => FontError::Malformed { reason: r.into() },
        sfnt::ParseError::DuplicateCmapRecord(platform, encoding) => FontError::Malformed {
            reason: format!(
                "cmap: more than one ({platform}, {encoding}) record, naming different subtables"
            ),
        },
        sfnt::ParseError::OverlappingCmap(c) => FontError::Unsupported {
            reason: format!(
                "cmap: format 4 segments overlap at U+{c:04X}, \
                 which the platforms read differently"
            ),
        },
    })?;
    let tabular = match figures {
        Some(Figures::Tabular) => true,
        Some(_) => false,
        None => {
            says_tnum(&face.names.typographic_family)
                || says_tnum(&face.names.typographic_subfamily)
                || says_tnum(&face.names.family)
        }
    };
    let id = FamilyId::new(&family);
    if id.0 == OVERFLOW {
        return Err(FontError::TooManyFamilies);
    }
    let mut registry = registry();
    let faces = registry.families.entry(id).or_default();
    if faces
        .iter()
        .any(|f| *f.data == *data && f.tabular == tabular)
    {
        return Ok(id);
    }
    let next = registry.next_face;
    registry.next_face += 1;
    let face = Arc::new(FontFace {
        id: next,
        family: id,
        data,
        path,
        tabular,
        face,
    });
    let faces = registry.families.entry(id).or_default();
    let slot = face.slot();
    faces.retain(|f| f.slot() != slot);
    faces.push(face);
    // Bumped under the registry's lock, so the log stays in order.
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    registry.log.push((generation, id));
    Ok(id)
}

impl FontFace {
    /// What the face is in its family; one face is registered for each.
    /// Weights are a static's `(w, w)` or the range of a `wght` axis.
    fn slot(&self) -> ((u16, u16), bool, bool) {
        let weights = match self.weight_axis() {
            Some((min, _, max)) => (min.round() as u16, max.round() as u16),
            None => (self.face.weight, self.face.weight),
        };
        (weights, self.face.italic, self.tabular)
    }
}

/// Whether `name` has the word `Tnum` in it.
fn says_tnum(name: &str) -> bool {
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| w.eq_ignore_ascii_case("tnum"))
}

/// Counts registrations: it changes whenever a face is added or replaced,
/// so a cache
/// keyed on family names (a backend's fonts, the core's measurements) can
/// tell that a family may now draw differently.
pub fn generation() -> u64 {
    GENERATION.load(Ordering::SeqCst)
}

/// The families that gained a face, or had one replaced, after generation `since`, and the
/// generation now: what a cache taken at `since` must refresh.
pub fn changed_since(since: u64) -> (u64, Vec<FamilyId>) {
    let registry = registry();
    let now = generation();
    let mut changed: Vec<FamilyId> = registry
        .log
        .iter()
        .filter(|(g, _)| *g > since)
        .map(|&(_, id)| id)
        .collect();
    changed.sort_unstable();
    changed.dedup();
    (now, changed)
}

/// Whether any face is registered under `family`.
pub fn is_registered(family: FamilyId) -> bool {
    registry()
        .families
        .get(&family)
        .is_some_and(|f| !f.is_empty())
}

/// Every face registered under `family`, in registration order.
pub fn faces(family: FamilyId) -> Vec<Arc<FontFace>> {
    registry()
        .families
        .get(&family)
        .cloned()
        .unwrap_or_default()
}

/// Every face registered under any family, in no particular order.
pub fn all_faces() -> Vec<Arc<FontFace>> {
    registry().families.values().flatten().cloned().collect()
}

/// The [`FontFace::id`]s registered now: what a backend that has loaded
/// others can unload, as they were replaced.
pub fn current_ids() -> HashSet<u64> {
    registry()
        .families
        .values()
        .flatten()
        .map(|f| f.id)
        .collect()
}

/// Which instances a text stack can draw.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum Instances {
    /// Any weight of a variable face (Core Text, Pango): a variable face
    /// matches every weight its `wght` axis spans, and comes before a
    /// static of the same weight.
    Variable,
    /// Static instances only (GDI): a variable face is used only when the
    /// family has no static, at its default.
    Static,
}

/// The face a text stack that draws `instances` uses for `family` at
/// `weight` with `figures`, or `None` when nothing is registered under
/// `family` (the text is drawn in the system font).
///
/// A tabular face is chosen only by a static stack for
/// [`Figures::Tabular`], and is chosen then if the family has one.
/// Otherwise the family's ordinary faces serve both, and a backend turns
/// on their OpenType `tnum` feature for tabular figures.
/// The weight is matched as CSS matches it, on every backend: the exact
/// weight, else for 400–500 the next heavier up to 500, then lighter, then
/// heavier; below 400 lighter first; above 500 heavier first.
///
/// An italic face is never chosen: Aluminium's text has no italic yet, and
/// upright text must not come out slanted. A family of italic faces only
/// draws in the system font.
pub fn select_face(
    family: FamilyId,
    weight: FontWeight,
    figures: Figures,
    instances: Instances,
) -> Option<Arc<FontFace>> {
    let mut pool = faces(family);
    pool.retain(|f| !f.is_italic());
    // Only a static stack draws tabular figures from a face of their own;
    // the others switch the `tnum` feature of the ordinary face. Either
    // takes the other kind of face when it is all there is.
    let tabular = instances == Instances::Static && figures == Figures::Tabular;
    if pool.iter().any(|f| f.tabular == tabular) {
        pool.retain(|f| f.tabular == tabular);
    }
    if instances == Instances::Static && pool.iter().any(|f| !f.is_variable()) {
        pool.retain(|f| !f.is_variable());
    }
    let want = weight.0.clamp(1, 1000);
    // Of faces that match alike, a variable one, then the latest.
    pool.into_iter().rev().min_by_key(|f| {
        let has = f.weight_for(want, instances);
        (css_weight_order(want, has), f.weight_axis().is_none())
    })
}

/// CSS's font-matching order for weights: of the weights `has` of a
/// family's faces, the one with the least key draws `want`.
fn css_weight_order(want: u16, has: u16) -> (u8, u16) {
    let distance = has.abs_diff(want);
    let heavier = has > want;
    let step = match want {
        _ if distance == 0 => 0,
        400..=500 if heavier && has <= 500 => 1,
        400..=500 if !heavier => 2,
        400..=500 => 3,
        ..400 if !heavier => 1,
        501.. if heavier => 1,
        _ => 2,
    };
    (step, distance)
}

/// The face the headless measurer standing in for `stack` uses for
/// `style`, when its family is a registered one: the one that stack draws.
pub(crate) fn measuring_face(style: &TextStyle, stack: TextStack) -> Option<Arc<FontFace>> {
    let instances = match stack {
        TextStack::Shaping => Instances::Variable,
        TextStack::Gdi => Instances::Static,
    };
    match style.family {
        crate::protocol::FontFamily::Named(id) => {
            select_face(id, style.weight, style.figures, instances)
        }
        _ => None,
    }
}

/// Note that text uses `family`: in debug builds, the first use of a
/// family nobody has registered prints one warning (the text is drawn in
/// the system font until the family is registered).
pub(crate) fn note_use(family: crate::protocol::FontFamily) {
    let crate::protocol::FontFamily::Named(id) = family else {
        return;
    };
    if !cfg!(debug_assertions) {
        return;
    }
    let mut registry = registry();
    let faces = registry.families.get(&id).map_or(&[][..], Vec::as_slice);
    if faces.iter().any(|f| !f.is_italic()) {
        return;
    }
    let problem = if faces.is_empty() {
        "is not registered"
    } else {
        "has only italic faces, which upright text never uses"
    };
    if registry.warned.insert(id) {
        eprintln!(
            "aluminium: font family \"{}\" {problem}; drawing it in the system font \
             (reported once per family)",
            id.name()
        );
    }
}

#[cfg(test)]
mod tests;
