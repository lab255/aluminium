//! A small reader for the parts of an OpenType (sfnt) file the registry
//! needs: the names a platform looks a face up by, its weight and style,
//! its variation axes, its vertical metrics, and enough of `cmap`, `hmtx`,
//! `GPOS` pair kerning and the `tnum` feature (with their variations, in
//! `var.rs`) for the headless measurer to measure with real advances.
//!
//! It reads TrueType (`glyf`) and CFF (`OTTO`) outlines alike, since it
//! never looks at outlines, and the first face of a collection (`ttcf`).
//! WOFF and WOFF2 are refused: no native text stack registers them.
//! Shaping beyond pair kerning (ligatures, contextual forms, marks) is
//! out of scope, as is every script that needs it.
//!
//! The file is untrusted. Every read is checked against its table, a table
//! that ends early is an error rather than a shorter table, nothing is
//! allocated for a count before the records it counts are known to be
//! there, and [`Budget`] bounds the work a file can ask for by pointing
//! many offsets at the same bytes.

use super::var::{self, AdvanceVariations, ItemVariationStore};
use std::collections::HashMap;
use std::sync::Arc;

/// Why a font file could not be read.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum ParseError {
    /// Not an sfnt font with outlines: WOFF, WOFF2, a bitmap-only font, or
    /// something else entirely.
    Unsupported(&'static str),
    /// An sfnt whose tables are truncated or inconsistent; what is wrong,
    /// usually the table's name.
    Malformed(&'static str),
    /// The only Unicode `cmap` is a format 4 whose overlapping segments map
    /// this code point to different glyphs, which platforms resolve
    /// differently.
    AmbiguousCmap(u32),
}

pub(super) type Parsed<T> = Result<T, ParseError>;

/// Bounds-checked big-endian reads from one table: a read past its end is
/// [`ParseError::Malformed`] with the table's name.
#[derive(Clone, Copy)]
pub(super) struct Reader<'a> {
    data: &'a [u8],
    name: &'static str,
}

impl<'a> Reader<'a> {
    pub(super) fn new(data: &'a [u8], name: &'static str) -> Self {
        Reader { data, name }
    }
    pub(super) fn bad(&self) -> ParseError {
        ParseError::Malformed(self.name)
    }
    /// `Err` unless `ok`.
    pub(super) fn ensure(&self, ok: bool) -> Parsed<()> {
        ok.then_some(()).ok_or(self.bad())
    }
    pub(super) fn slice(&self, at: usize, len: usize) -> Parsed<&'a [u8]> {
        at.checked_add(len)
            .and_then(|end| self.data.get(at..end))
            .ok_or(self.bad())
    }
    fn array<const N: usize>(&self, at: usize) -> Parsed<[u8; N]> {
        let mut out = [0; N];
        out.copy_from_slice(self.slice(at, N)?);
        Ok(out)
    }
    pub(super) fn u8(&self, at: usize) -> Parsed<u8> {
        self.array::<1>(at).map(|b| b[0])
    }
    pub(super) fn u16(&self, at: usize) -> Parsed<u16> {
        self.array(at).map(u16::from_be_bytes)
    }
    pub(super) fn i16(&self, at: usize) -> Parsed<i16> {
        self.array(at).map(i16::from_be_bytes)
    }
    pub(super) fn u32(&self, at: usize) -> Parsed<u32> {
        self.array(at).map(u32::from_be_bytes)
    }
    /// A 16.16 fixed-point number.
    fn fixed(&self, at: usize) -> Parsed<f32> {
        self.array(at)
            .map(|b| (f64::from(i32::from_be_bytes(b)) / 65536.0) as f32)
    }
    /// A 2.14 fixed-point number.
    pub(super) fn f2dot14(&self, at: usize) -> Parsed<f32> {
        self.i16(at).map(|v| f32::from(v) / 16384.0)
    }
    /// A 16-bit count or offset, as an index.
    pub(super) fn n16(&self, at: usize) -> Parsed<usize> {
        self.u16(at).map(usize::from)
    }
    /// A 32-bit count or offset, which must be no more than the table's
    /// length: nothing in a table is larger or further away.
    pub(super) fn n32(&self, at: usize) -> Parsed<usize> {
        let n = usize::try_from(self.u32(at)?).map_err(|_| self.bad())?;
        self.ensure(n <= self.data.len())?;
        Ok(n)
    }
    /// The rest of the table from `at`, where a subtable starts.
    pub(super) fn from(&self, at: usize) -> Parsed<Reader<'a>> {
        let data = self.data.get(at..).ok_or(self.bad())?;
        Ok(Reader { data, ..*self })
    }
    /// `count` records of `size` bytes at `at`, all inside the table.
    pub(super) fn records(&self, at: usize, count: usize, size: usize) -> Parsed<Reader<'a>> {
        let len = count.checked_mul(size).ok_or(self.bad())?;
        let data = self.slice(at, len)?;
        Ok(Reader { data, ..*self })
    }
}

/// How many records may still be read from a layout table. A table's
/// records do not overlap in any real font but for a little sharing, so
/// reading more than its length allows means many offsets point at the
/// same bytes: a small file that would take minutes, or gigabytes.
pub(super) struct Budget(usize);

impl Budget {
    fn of(table: &Reader<'_>) -> Self {
        Budget(table.data.len().saturating_mul(4).max(4096))
    }
    pub(super) fn spend(&mut self, records: usize, r: &Reader<'_>) -> Parsed<()> {
        self.0 = self.0.checked_sub(records.max(1)).ok_or(r.bad())?;
        Ok(())
    }
}

/// The face's names, as a platform looks them up.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct Names {
    /// nameID 1: the legacy (RIBBI) family.
    pub family: String,
    /// nameID 16, else 1: the typographic family that groups every weight.
    pub typographic_family: String,
    /// nameID 17, else 2.
    pub typographic_subfamily: String,
    /// nameID 6.
    pub postscript: String,
}

/// One variation axis from `fvar`, with `min <= default <= max`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Axis {
    pub tag: [u8; 4],
    pub min: f32,
    pub default: f32,
    pub max: f32,
}

/// The vertical metrics text stacks lay lines out with, in font units.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct VMetrics {
    pub units_per_em: u16,
    /// Positive, above the baseline.
    pub ascender: i16,
    /// Positive, below the baseline.
    pub descender: i16,
    pub line_gap: i16,
    /// `OS/2` `usWinAscent` and `usWinDescent`, which GDI's lines are made
    /// of.
    pub win_ascent: u16,
    pub win_descent: u16,
}

/// An x adjustment: its default and, in a variable font, its deltas (the
/// outer and inner index into `GDEF`'s variation store).
#[derive(Clone, Copy, Debug, Default)]
struct Adjust {
    units: i16,
    deltas: Option<(u16, u16)>,
}

/// A pair-adjustment subtable, as the measurer evaluates it.
#[derive(Clone, Debug)]
enum PairTable {
    /// Format 1: the covered first glyph's own set of second glyphs,
    /// sorted. Sets are shared where the file shares them.
    Pairs {
        coverage: Ranges,
        sets: Vec<Arc<[(u16, Adjust)]>>,
    },
    /// Format 2: a class matrix over the covered first glyphs.
    Classes {
        coverage: Ranges,
        first: Ranges,
        second: Ranges,
        second_count: usize,
        /// `first_class * second_count + second_class` → x advance.
        matrix: Vec<Adjust>,
    },
}

/// Glyph ranges, ascending and apart, each with the value of its first
/// glyph: a coverage table (the value is the coverage index, which counts
/// up along the range) or a class definition (one class for the range).
#[derive(Clone, Debug, Default)]
struct Ranges(Vec<(u16, u16, u16)>);

impl Ranges {
    fn push(&mut self, r: &Reader<'_>, lo: u16, hi: u16, value: u16) -> Parsed<()> {
        r.ensure(lo <= hi && self.0.last().is_none_or(|&(_, last, _)| last < lo))?;
        self.0.push((lo, hi, value));
        Ok(())
    }
    fn find(&self, glyph: u16) -> Option<(u16, u16)> {
        let i = self.0.partition_point(|&(_, hi, _)| hi < glyph);
        let &(lo, _, value) = self.0.get(i).filter(|&&(lo, ..)| lo <= glyph)?;
        Some((glyph - lo, value))
    }
    /// The coverage index of `glyph`.
    fn index(&self, glyph: u16) -> Option<usize> {
        self.find(glyph)
            .map(|(along, first)| usize::from(first) + usize::from(along))
    }
    /// The class of `glyph`; one not listed is class 0.
    fn class(&self, glyph: u16) -> usize {
        self.find(glyph).map_or(0, |(_, class)| usize::from(class))
    }
}

/// What the headless measurer needs to lay out text in this face.
#[derive(Clone, Debug, Default)]
pub(crate) struct Glyphs {
    cmap: HashMap<u32, u16>,
    advances: Vec<u16>,
    /// The `kern` feature's pair lookups, each a list of subtables tried in
    /// order (the first that covers a pair applies).
    kerning: Vec<Vec<PairTable>>,
    /// The `tnum` feature: digit glyph → its tabular form.
    tabular: HashMap<u16, u16>,
    /// How advances vary (`HVAR`, else `gvar`).
    variations: Option<AdvanceVariations>,
    /// `GDEF`'s variation store, which kerning varies by.
    kerning_store: Option<ItemVariationStore>,
}

impl Glyphs {
    /// The glyph `c` maps to, if the face has one.
    pub fn glyph(&self, c: char) -> Option<u16> {
        self.cmap.get(&u32::from(c)).copied().filter(|&g| g != 0)
    }

    /// The tabular form of `glyph` (`tnum`), itself when it has none.
    pub fn tabular(&self, glyph: u16) -> u16 {
        self.tabular.get(&glyph).copied().unwrap_or(glyph)
    }

    /// The advance of `glyph` in the default instance, in font units
    /// (`hmtx` repeats the last full metric for the glyphs after it).
    pub fn advance(&self, glyph: u16) -> u16 {
        self.advances
            .get(usize::from(glyph))
            .or(self.advances.last())
            .copied()
            .unwrap_or(0)
    }

    /// The advance of `glyph` at `coords` (normalized, one per axis; empty
    /// for the default instance).
    pub fn advance_at(&self, glyph: u16, coords: &[f32]) -> f32 {
        let delta = match &self.variations {
            Some(v) if !coords.is_empty() => v.delta(glyph, coords),
            _ => 0.0,
        };
        f32::from(self.advance(glyph)) + delta
    }

    /// The kerning between two adjacent glyphs at `coords`, in font units:
    /// the sum of what each `kern` lookup's first covering subtable gives.
    pub fn kerning_at(&self, left: u16, right: u16, coords: &[f32]) -> f32 {
        let value = |a: Adjust| {
            let delta = match (a.deltas, &self.kerning_store) {
                (Some((outer, inner)), Some(store)) if !coords.is_empty() => {
                    store.delta(outer, inner, coords)
                }
                _ => 0.0,
            };
            f32::from(a.units) + delta
        };
        self.kerning
            .iter()
            .filter_map(|lookup| lookup.iter().find_map(|table| table.adjust(left, right)))
            .map(value)
            .sum()
    }
}

impl PairTable {
    /// What the subtable gives the pair, `None` when it does not cover it.
    fn adjust(&self, left: u16, right: u16) -> Option<Adjust> {
        match self {
            PairTable::Pairs { coverage, sets } => {
                let set = sets.get(coverage.index(left)?)?;
                let i = set.partition_point(|&(second, _)| second < right);
                set.get(i)
                    .filter(|&&(second, _)| second == right)
                    .map(|&(_, adjust)| adjust)
            }
            PairTable::Classes {
                coverage,
                first,
                second,
                second_count,
                matrix,
            } => {
                coverage.index(left)?;
                let (row, col) = (first.class(left), second.class(right));
                if col >= *second_count {
                    return Some(Adjust::default());
                }
                Some(
                    matrix
                        .get(row * second_count + col)
                        .copied()
                        .unwrap_or_default(),
                )
            }
        }
    }
}

/// Everything read from one face.
#[derive(Clone, Debug)]
pub(crate) struct Face {
    pub names: Names,
    /// `OS/2` `usWeightClass`, 400 when absent.
    pub weight: u16,
    pub italic: bool,
    pub axes: Vec<Axis>,
    /// `avar`: for each axis, the map from linear to normalized
    /// coordinates; empty without the table.
    pub axis_maps: Vec<Vec<(f32, f32)>>,
    pub metrics: VMetrics,
    /// Whether there is a `GSUB` table, without which GDI does not shape
    /// text in the font, nor so kern it.
    pub has_substitutions: bool,
    pub glyphs: Glyphs,
}

impl Face {
    /// The normalized coordinates of the instance `value` gives for each
    /// axis; empty for the default instance, which needs no deltas.
    pub fn normalize(&self, value: impl Fn(&Axis) -> f32) -> Vec<f32> {
        let coords: Vec<f32> = self
            .axes
            .iter()
            .enumerate()
            .map(|(i, axis)| {
                let v = value(axis).clamp(axis.min, axis.max);
                let linear = if v < axis.default {
                    (v - axis.default) / (axis.default - axis.min)
                } else if v > axis.default {
                    (v - axis.default) / (axis.max - axis.default)
                } else {
                    0.0
                };
                match self.axis_maps.get(i) {
                    Some(map) => var::map_coordinate(map, linear),
                    None => linear,
                }
            })
            .collect();
        if coords.iter().all(|&c| c == 0.0) {
            return Vec::new();
        }
        coords
    }
}

const fn tag(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

/// Read the face at the start of `data` (or the first face of a
/// collection).
pub(crate) fn parse(data: &[u8]) -> Parsed<Face> {
    let r = Reader::new(data, "table directory");
    let not_a_font = ParseError::Unsupported("not a TrueType or OpenType font");
    let magic = r.u32(0).map_err(|_| not_a_font.clone())?;
    let offset = match magic {
        0x0001_0000 => 0,
        m if m == tag(b"OTTO") || m == tag(b"true") => 0,
        m if m == tag(b"ttcf") => r.n32(12)?,
        m if m == tag(b"wOFF") => return Err(ParseError::Unsupported("WOFF")),
        m if m == tag(b"wOF2") => return Err(ParseError::Unsupported("WOFF2")),
        _ => return Err(not_a_font),
    };
    let tables = table_directory(r, offset)?;
    let table = |t: &[u8; 4], name: &'static str| -> Option<Reader<'_>> {
        let &(off, len) = tables.get(&tag(t))?;
        Some(Reader::new(r.slice(off, len).ok()?, name))
    };
    let required = |t: &[u8; 4], name: &'static str| -> Parsed<Reader<'_>> {
        table(t, name).ok_or(ParseError::Malformed(name))
    };

    // Apple's bitmap-only fonts (NISC18030) have `bhed`, `bdat` and `bloc`
    // in place of `head`, outlines and metrics: nothing here can measure or
    // draw them, but nothing in them is damaged. A font with outlines but
    // no `head` is damaged, whatever else it has.
    let has = |t: &[u8; 4]| tables.contains_key(&tag(t));
    let outlines = has(b"glyf") || has(b"loca") || has(b"CFF ") || has(b"CFF2");
    if !has(b"head") && has(b"bhed") && has(b"bdat") && has(b"bloc") && !outlines {
        return Err(ParseError::Unsupported("a bitmap-only font (bhed)"));
    }
    let head = required(b"head", "head")?;
    let units_per_em = head.u16(18)?;
    head.ensure((16..=16384).contains(&units_per_em))?;
    let mac_style = head.u16(44)?;
    let long_loca = head.u16(50)? != 0;
    let glyph_count = required(b"maxp", "maxp")?.n16(4)?;

    let hhea = required(b"hhea", "hhea")?;
    let line = (hhea.i16(4)?, hhea.i16(6)?, hhea.i16(8)?);
    let advance_count = hhea.n16(34)?;
    hhea.ensure((1..=glyph_count).contains(&advance_count))?;

    let mut weight = 400;
    let mut fs_selection = 0;
    let mut line = line;
    let mut win = None;
    if let Some(os2) = table(b"OS/2", "OS/2") {
        weight = Some(os2.u16(4)?)
            .filter(|w| (1..=1000).contains(w))
            .unwrap_or(400);
        fs_selection = os2.u16(62)?;
        // The first Apple version of the table ends here, at 68 bytes.
        if os2.slice(68, 1).is_ok() {
            win = Some((os2.u16(74)?, os2.u16(76)?));
            // USE_TYPO_METRICS (fsSelection bit 7): the typo metrics are
            // the ones the designer means.
            if fs_selection & (1 << 7) != 0 {
                line = (os2.i16(68)?, os2.i16(70)?, os2.i16(72)?);
            }
        }
    }
    let (ascender, descender) = (line.0, line.1.saturating_abs());
    let line_gap = line.2.max(0);
    hhea.ensure(i32::from(ascender) + i32::from(descender) > 0)?;
    // Without usable Windows metrics GDI takes hhea's.
    let (win_ascent, win_descent) = win.filter(|&(a, d)| a > 0 || d > 0).unwrap_or((
        ascender.max(0).unsigned_abs(),
        descender.max(0).unsigned_abs(),
    ));
    let metrics = VMetrics {
        units_per_em,
        ascender,
        descender,
        line_gap,
        win_ascent,
        win_descent,
    };
    // fsSelection ITALIC or OBLIQUE, else the head's macStyle italic bit.
    let italic = fs_selection & 0x0201 != 0 || mac_style & 0x2 != 0;

    let names = read_names(required(b"name", "name")?)?;
    if names.typographic_family.is_empty() {
        return Err(ParseError::Malformed("name table without a family name"));
    }
    let axes = match table(b"fvar", "fvar") {
        Some(t) => read_axes(t)?,
        None => Vec::new(),
    };
    let axis_maps = match table(b"avar", "avar") {
        Some(t) if !axes.is_empty() => var::read_axis_maps(t, axes.len())?,
        _ => Vec::new(),
    };

    let hmtx = required(b"hmtx", "hmtx")?;
    hmtx.records(advance_count * 4, glyph_count - advance_count, 2)?;
    let metrics_records = hmtx.records(0, advance_count, 4)?;
    let advances = (0..advance_count)
        .map(|i| metrics_records.u16(i * 4))
        .collect::<Parsed<_>>()?;

    let variations = if axes.is_empty() {
        None
    } else if let Some(t) = table(b"HVAR", "HVAR") {
        Some(var::read_hvar(t, axes.len(), &mut Budget::of(&t))?)
    } else if let Some(t) = table(b"gvar", "gvar") {
        let outlines = var::Outlines {
            glyf: required(b"glyf", "glyf")?,
            loca: required(b"loca", "loca")?,
            long_loca,
            glyph_count,
        };
        Some(var::read_gvar(
            t,
            &outlines,
            axes.len(),
            &mut Budget::of(&t),
        )?)
    } else {
        None
    };
    let kerning_store = match table(b"GDEF", "GDEF") {
        Some(t) if !axes.is_empty() => read_gdef_store(t, axes.len())?,
        _ => None,
    };

    let glyphs = Glyphs {
        cmap: read_cmap(required(b"cmap", "cmap")?, glyph_count)?,
        advances,
        kerning: match table(b"GPOS", "GPOS") {
            Some(t) => read_kerning(t)?,
            None => Vec::new(),
        },
        tabular: match table(b"GSUB", "GSUB") {
            Some(t) => read_tabular(t)?,
            None => HashMap::new(),
        },
        variations,
        kerning_store,
    };
    Ok(Face {
        names,
        weight,
        italic,
        axes,
        axis_maps,
        metrics,
        has_substitutions: table(b"GSUB", "GSUB").is_some(),
        glyphs,
    })
}

/// tag → (offset, length) of every table, each checked to lie inside the
/// file and apart from the face's others: a backend may copy a face table
/// by table, and what it copies is then no larger than the file. The faces
/// of a collection may share tables with each other.
fn table_directory(r: Reader<'_>, at: usize) -> Parsed<HashMap<u32, (usize, usize)>> {
    let r = r.from(at)?;
    let count = r.n16(4)?;
    let records = r.records(12, count, 16)?;
    let file = Reader::new(r.data, "a table lies outside the file");
    // Offsets are from the start of the file, also in a collection.
    let file_len = at + file.data.len();
    let mut tables = HashMap::with_capacity(count);
    for i in 0..count {
        let rec = i * 16;
        let to_index = |v: u32| usize::try_from(v).map_err(|_| file.bad());
        let (off, len) = (
            to_index(records.u32(rec + 8)?)?,
            to_index(records.u32(rec + 12)?)?,
        );
        file.ensure(off.checked_add(len).is_some_and(|end| end <= file_len))?;
        let twice = tables.insert(records.u32(rec)?, (off, len)).is_some();
        r.ensure(!twice)?;
    }
    let mut extents: Vec<_> = tables.values().filter(|(_, len)| *len > 0).collect();
    extents.sort_unstable();
    if extents.windows(2).any(|w| w[0].0 + w[0].1 > w[1].0) {
        return Err(ParseError::Malformed("overlapping tables"));
    }
    Ok(tables)
}

fn read_names(t: Reader<'_>) -> Parsed<Names> {
    let count = t.n16(2)?;
    let storage = t.from(t.n16(4)?)?;
    let records = t.records(6, count, 12)?;
    // nameID → (priority, value): Windows Unicode English first, then any
    // Windows Unicode, then Unicode platform, then Mac Roman.
    let mut found: HashMap<u16, (u8, String)> = HashMap::new();
    for rec in (0..count).map(|i| i * 12) {
        let id = records.u16(rec + 6)?;
        if !matches!(id, 1 | 2 | 6 | 16 | 17) {
            continue;
        }
        let priority = match (records.u16(rec)?, records.u16(rec + 2)?) {
            (3, 1 | 10) if records.u16(rec + 4)? == 0x0409 => 0,
            (3, 1 | 10) => 1,
            (0, _) => 2,
            (1, 0) => 3,
            _ => continue,
        };
        if found.get(&id).is_some_and(|(p, _)| *p <= priority) {
            continue;
        }
        let bytes = storage.slice(records.n16(rec + 10)?, records.n16(rec + 8)?)?;
        let text = match priority {
            3 => bytes.iter().map(|&b| char::from(b)).collect(),
            _ => utf16be(bytes),
        };
        if !text.is_empty() {
            found.insert(id, (priority, text));
        }
    }
    let mut take = |id: u16| found.remove(&id).map(|(_, s)| s);
    let family = take(1).unwrap_or_default();
    let subfamily = take(2).unwrap_or_default();
    Ok(Names {
        typographic_family: take(16).unwrap_or_else(|| family.clone()),
        typographic_subfamily: take(17).unwrap_or(subfamily),
        postscript: take(6).unwrap_or_default(),
        family,
    })
}

fn utf16be(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_be_bytes(c))
        .collect();
    String::from_utf16_lossy(&units)
}

fn read_axes(t: Reader<'_>) -> Parsed<Vec<Axis>> {
    let (offset, count, size) = (t.n16(4)?, t.n16(8)?, t.n16(10)?);
    t.ensure(size >= 20)?;
    // Real fonts have a handful; each multiplies what a variation costs.
    if count > 64 {
        return Err(ParseError::Unsupported("over 64 variation axes"));
    }
    let records = t.records(offset, count, size)?;
    (0..count)
        .map(|i| {
            let at = i * size;
            let axis = Axis {
                tag: records.array(at)?,
                min: records.fixed(at + 4)?,
                default: records.fixed(at + 8)?,
                max: records.fixed(at + 12)?,
            };
            t.ensure(axis.min <= axis.default && axis.default <= axis.max)?;
            Ok(axis)
        })
        .collect()
}

/// Every code point the best Unicode subtable maps: format 12 (full
/// Unicode) when there is one, else format 4 (the BMP).
///
/// A format 4 subtable whose segments overlap is read differently by the
/// platforms (Core Text and FreeType take the first segment for a code
/// point, HarfBuzz another), so text must not depend on which: another
/// usable Unicode subtable is taken instead if there is one; else the
/// overlapping one is taken only if every segment that covers a code point
/// maps it to the same glyph, and the font is refused otherwise.
fn read_cmap(t: Reader<'_>, glyph_count: usize) -> Parsed<HashMap<u32, u16>> {
    let count = t.n16(2)?;
    let records = t.records(4, count, 8)?;
    let mut candidates: Vec<(u8, usize, Reader<'_>)> = Vec::new();
    for rec in (0..count).map(|i| i * 8) {
        let (platform, encoding) = (records.u16(rec)?, records.u16(rec + 2)?);
        let offset = t.n32(4 + rec + 4)?;
        let sub = t.from(offset)?;
        let rank = match (platform, encoding, sub.u16(0)?) {
            (3, 10, 12) | (0, 4 | 6, 12) => 0,
            (3, 1, 4) | (0, 3, 4) => 1,
            (0, _, 4) => 2,
            _ => continue,
        };
        // Two records may name one subtable: read it once.
        if !candidates.iter().any(|&(_, at, _)| at == offset) {
            candidates.push((rank, offset, sub));
        }
    }
    // Best first; among equals, in the order of the records.
    candidates.sort_by_key(|&(rank, ..)| rank);
    let mut overlapping: Option<Cmap4> = None;
    let mut chosen = None;
    for (rank, _, sub) in candidates {
        if rank == 0 {
            chosen = Some(cmap12(sub)?);
            break;
        }
        let read = cmap4(sub)?;
        if !read.overlaps {
            chosen = Some(read.map);
            break;
        }
        overlapping.get_or_insert(read);
    }
    let mut map = match (chosen, overlapping) {
        (Some(map), _) => map,
        (None, Some(read)) => match read.ambiguous {
            Some(c) => return Err(ParseError::AmbiguousCmap(c)),
            None => read.map,
        },
        (None, None) => HashMap::new(),
    };
    // A glyph the face does not have draws as a missing one.
    map.retain(|_, g| usize::from(*g) < glyph_count);
    Ok(map)
}

/// A format 4 subtable's mapping, and whether its segments overlap.
struct Cmap4 {
    map: HashMap<u32, u16>,
    overlaps: bool,
    /// The lowest code point two of the segments map to different glyphs.
    ambiguous: Option<u32>,
}

/// The most code points a format 4 subtable's segments may cover between
/// them, overlaps counted again: twice the BMP. Real fonts overlap by a
/// few code points; a crafted one could otherwise cost 32767 × 65536.
const CMAP4_COVERAGE: usize = 2 * 0x1_0000;

fn cmap4(t: Reader<'_>) -> Parsed<Cmap4> {
    // The subtable is no longer than it says, whatever follows it.
    let t = Reader::new(t.slice(0, t.n16(2)?)?, "cmap");
    let segs = t.n16(6)? / 2;
    let ends = 14;
    let starts = ends + segs * 2 + 2;
    let deltas = starts + segs * 2;
    let ranges = deltas + segs * 2;
    t.records(ranges, segs, 2)?;
    // Every code point a segment covers and the glyph the first covering
    // segment gives it, missing glyphs included.
    let mut first: HashMap<u16, u16> = HashMap::new();
    let mut overlaps = false;
    let mut ambiguous: Option<u16> = None;
    let mut coverage = 0usize;
    let mut previous_end: Option<u16> = None;
    for s in 0..segs {
        let (end, start) = (t.u16(ends + s * 2)?, t.u16(starts + s * 2)?);
        let (delta, range) = (t.u16(deltas + s * 2)?, t.n16(ranges + s * 2)?);
        // The last segment is the terminator, whose offset fonts leave
        // wild.
        if start == 0xFFFF {
            break;
        }
        // Sorted by end, as the format requires; a segment may begin inside
        // the one before (real fonts do: Druk Wide maps U+0394 in two).
        t.ensure(start <= end && previous_end.is_none_or(|p| p <= end))?;
        let span = usize::from(end - start) + 1;
        coverage += span;
        t.ensure(coverage <= CMAP4_COVERAGE)?;
        // Every glyph index the segment refers to lies inside the
        // subtable, whether or not another segment covers its code points.
        if range != 0 {
            t.records(ranges + s * 2 + range, span, 2)?;
        }
        if previous_end.is_some_and(|p| p >= start) {
            overlaps = true;
        }
        previous_end = Some(end);
        for c in start..=end {
            let glyph = if range == 0 {
                c.wrapping_add(delta)
            } else {
                match t.u16(ranges + s * 2 + range + usize::from(c - start) * 2)? {
                    0 => 0,
                    g => g.wrapping_add(delta),
                }
            };
            match first.get(&c) {
                None => {
                    first.insert(c, glyph);
                }
                Some(&other) if other != glyph => {
                    ambiguous = Some(ambiguous.map_or(c, |a| a.min(c)));
                }
                Some(_) => {}
            }
        }
    }
    let map = first
        .into_iter()
        .filter(|&(_, g)| g != 0)
        .map(|(c, g)| (u32::from(c), g))
        .collect();
    Ok(Cmap4 {
        map,
        overlaps,
        ambiguous: ambiguous.map(u32::from),
    })
}

fn cmap12(t: Reader<'_>) -> Parsed<HashMap<u32, u16>> {
    let mut map = HashMap::new();
    let count = t.n32(12)?;
    let groups = t.records(16, count, 12)?;
    let mut previous_end: Option<u32> = None;
    for at in (0..count).map(|g| g * 12) {
        let (start, end) = (groups.u32(at)?, groups.u32(at + 4)?);
        let first = groups.u32(at + 8)?;
        // Ascending, apart and inside Unicode, so at most 1.1 million code
        // points are ever mapped.
        t.ensure(start <= end && end <= 0x10_FFFF && previous_end.is_none_or(|p| p < start))?;
        previous_end = Some(end);
        for c in start..=end {
            let glyph = first.checked_add(c - start).map(u16::try_from);
            if let Some(Ok(glyph)) = glyph {
                map.insert(c, glyph);
            }
        }
    }
    Ok(map)
}

/// The subtables of type `wanted` that the features tagged `feature` of a
/// `GPOS` or `GSUB` table use, grouped by lookup, in lookup order.
/// `extension` is the table's extension lookup type.
fn feature_subtables<'a>(
    t: Reader<'a>,
    feature: &[u8; 4],
    wanted: u16,
    extension: u16,
    budget: &mut Budget,
) -> Parsed<Vec<Vec<Reader<'a>>>> {
    let features = t.from(t.n16(6)?)?;
    let lookups = t.from(t.n16(8)?)?;
    let count = features.n16(0)?;
    let records = features.records(2, count, 6)?;
    let mut indices: Vec<usize> = Vec::new();
    for rec in (0..count).map(|i| i * 6) {
        if records.slice(rec, 4)? != feature {
            continue;
        }
        let used = features.from(records.n16(rec + 4)?)?;
        let n = used.n16(2)?;
        budget.spend(n, &t)?;
        let used = used.records(4, n, 2)?;
        for k in 0..n {
            indices.push(used.n16(k * 2)?);
        }
    }
    indices.sort_unstable();
    indices.dedup();
    let lookup_count = lookups.n16(0)?;
    let offsets = lookups.records(2, lookup_count, 2)?;
    let mut found = Vec::new();
    for i in indices {
        t.ensure(i < lookup_count)?;
        let lookup = lookups.from(offsets.n16(i * 2)?)?;
        let lookup_kind = lookup.u16(0)?;
        let n = lookup.n16(4)?;
        budget.spend(n, &t)?;
        let subtables = lookup.records(6, n, 2)?;
        let mut tables = Vec::new();
        for k in 0..n {
            let mut sub = lookup.from(subtables.n16(k * 2)?)?;
            let mut kind = lookup_kind;
            // The real subtable is further on.
            if kind == extension {
                kind = sub.u16(2)?;
                sub = sub.from(sub.n32(4)?)?;
            }
            if kind == wanted {
                tables.push(sub);
            }
        }
        if !tables.is_empty() {
            found.push(tables);
        }
    }
    Ok(found)
}

/// The pair-adjustment lookups the `kern` feature uses, in lookup order.
fn read_kerning(t: Reader<'_>) -> Parsed<Vec<Vec<PairTable>>> {
    let mut budget = Budget::of(&t);
    feature_subtables(t, b"kern", 2, 9, &mut budget)?
        .into_iter()
        .map(|tables| {
            tables
                .into_iter()
                .filter_map(|sub| pair_table(sub, &mut budget).transpose())
                .collect()
        })
        .collect()
}

/// The digits' tabular forms: the `tnum` feature's single substitutions.
fn read_tabular(t: Reader<'_>) -> Parsed<HashMap<u16, u16>> {
    let mut budget = Budget::of(&t);
    let mut map = HashMap::new();
    for sub in feature_subtables(t, b"tnum", 1, 7, &mut budget)?
        .into_iter()
        .flatten()
    {
        let format = sub.u16(0)?;
        let coverage = coverage(sub.from(sub.n16(2)?)?, &mut budget)?;
        let covered = || coverage.0.iter().flat_map(|&(lo, hi, _)| lo..=hi);
        budget.spend(covered().count(), &sub)?;
        match format {
            1 => {
                let delta = sub.u16(4)?;
                for g in covered() {
                    map.entry(g).or_insert(g.wrapping_add(delta));
                }
            }
            2 => {
                let substitutes = sub.records(6, sub.n16(4)?, 2)?;
                for (i, g) in covered().enumerate() {
                    map.entry(g).or_insert(substitutes.u16(i * 2)?);
                }
            }
            _ => {}
        }
    }
    Ok(map)
}

/// The variation store of a `GDEF` table (version 1.3).
fn read_gdef_store(t: Reader<'_>, axes: usize) -> Parsed<Option<ItemVariationStore>> {
    if (t.u16(0)?, t.u16(2)?) < (1, 3) {
        return Ok(None);
    }
    match t.n32(14)? {
        0 => Ok(None),
        at => var::read_store(t.from(at)?, axes, &mut Budget::of(&t)).map(Some),
    }
}

/// A value record of one format: its size in bytes, and where in it the x
/// advance and that advance's variation offset are, if it has them.
struct ValueRecord {
    size: usize,
    advance: Option<usize>,
    variation: Option<usize>,
}

impl ValueRecord {
    fn new(format: u16) -> Self {
        let before = |bit: u16| (format & (bit - 1)).count_ones() as usize * 2;
        ValueRecord {
            size: (format & 0xFF).count_ones() as usize * 2,
            advance: (format & 0x04 != 0).then(|| before(0x04)),
            variation: (format & 0x40 != 0).then(|| before(0x40)),
        }
    }

    /// The x adjustment of the record at `at` in `t`, which its variation
    /// offset is from: the pair set in format 1, the subtable in format 2.
    fn read(&self, t: &Reader<'_>, at: usize) -> Parsed<Adjust> {
        let units = match self.advance {
            Some(a) => t.i16(at + a)?,
            None => 0,
        };
        let deltas = match self.variation {
            Some(v) => match t.n16(at + v)? {
                0 => None,
                offset => {
                    let index = t.from(offset)?;
                    // 0x8000: a VariationIndex. The others are device
                    // tables, tweaks for one pixel size.
                    (index.u16(4)? == 0x8000)
                        .then(|| Ok((index.u16(0)?, index.u16(2)?)))
                        .transpose()?
                }
            },
            None => None,
        };
        Ok(Adjust { units, deltas })
    }
}

/// A pair subtable; `None` for a format this reader does not know.
fn pair_table(t: Reader<'_>, budget: &mut Budget) -> Parsed<Option<PairTable>> {
    let format = t.u16(0)?;
    if !matches!(format, 1 | 2) {
        return Ok(None);
    }
    let coverage = coverage(t.from(t.n16(2)?)?, budget)?;
    let first = ValueRecord::new(t.u16(4)?);
    let both = first.size + ValueRecord::new(t.u16(6)?).size;
    if format == 1 {
        let count = t.n16(8)?;
        let offsets = t.records(10, count, 2)?;
        let mut read: HashMap<usize, Arc<[(u16, Adjust)]>> = HashMap::new();
        let mut sets = Vec::with_capacity(count);
        for i in 0..count {
            let at = offsets.n16(i * 2)?;
            if let Some(set) = read.get(&at) {
                sets.push(Arc::clone(set));
                continue;
            }
            let set = t.from(at)?;
            let n = set.n16(0)?;
            let stride = 2 + both;
            set.records(2, n, stride)?;
            budget.spend(n, &t)?;
            let mut pairs = Vec::with_capacity(n);
            for k in 0..n {
                let rec = 2 + k * stride;
                pairs.push((set.u16(rec)?, first.read(&set, rec + 2)?));
            }
            pairs.sort_by_key(|&(second, _)| second);
            let set: Arc<[_]> = pairs.into();
            read.insert(at, Arc::clone(&set));
            sets.push(set);
        }
        return Ok(Some(PairTable::Pairs { coverage, sets }));
    }
    let first_class = class_def(t.from(t.n16(8)?)?, budget)?;
    let second_class = class_def(t.from(t.n16(10)?)?, budget)?;
    let (rows, second_count) = (t.n16(12)?, t.n16(14)?);
    let cells = rows * second_count;
    // Records of no size would let any count through.
    t.ensure(both > 0 || cells == 0)?;
    t.records(16, cells, both)?;
    budget.spend(cells, &t)?;
    let matrix = (0..cells)
        .map(|i| first.read(&t, 16 + i * both))
        .collect::<Parsed<_>>()?;
    Ok(Some(PairTable::Classes {
        coverage,
        first: first_class,
        second: second_class,
        second_count,
        matrix,
    }))
}

fn coverage(t: Reader<'_>, budget: &mut Budget) -> Parsed<Ranges> {
    let n = t.n16(2)?;
    budget.spend(n, &t)?;
    let mut ranges = Ranges::default();
    match t.u16(0)? {
        1 => {
            let glyphs = t.records(4, n, 2)?;
            for i in 0..n {
                let g = glyphs.u16(i * 2)?;
                ranges.push(&t, g, g, i as u16)?;
            }
        }
        2 => {
            let records = t.records(4, n, 6)?;
            for at in (0..n).map(|i| i * 6) {
                ranges.push(
                    &t,
                    records.u16(at)?,
                    records.u16(at + 2)?,
                    records.u16(at + 4)?,
                )?;
            }
        }
        _ => return Err(t.bad()),
    }
    Ok(ranges)
}

fn class_def(t: Reader<'_>, budget: &mut Budget) -> Parsed<Ranges> {
    let mut ranges = Ranges::default();
    match t.u16(0)? {
        1 => {
            let (start, n) = (t.u16(2)?, t.u16(4)?);
            budget.spend(usize::from(n), &t)?;
            let classes = t.records(6, usize::from(n), 2)?;
            for i in 0..n {
                let g = start.checked_add(i).ok_or(t.bad())?;
                ranges.push(&t, g, g, classes.u16(usize::from(i) * 2)?)?;
            }
        }
        2 => {
            let n = t.n16(2)?;
            budget.spend(n, &t)?;
            let records = t.records(4, n, 6)?;
            for at in (0..n).map(|i| i * 6) {
                ranges.push(
                    &t,
                    records.u16(at)?,
                    records.u16(at + 2)?,
                    records.u16(at + 4)?,
                )?;
            }
        }
        _ => return Err(t.bad()),
    }
    Ok(ranges)
}
