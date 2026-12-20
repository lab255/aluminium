//! A small reader for the parts of an OpenType (sfnt) file the registry
//! needs: the names a platform looks a face up by, its weight and style,
//! whether it is variable, its vertical metrics, and enough of `cmap`,
//! `hmtx` and `GPOS` pair kerning for the headless measurer to measure
//! with real advances.
//!
//! It reads TrueType (`glyf`) and CFF (`OTTO`) outlines alike, since it
//! never looks at outlines, and the first face of a collection (`ttcf`).
//! WOFF and WOFF2 are refused: no native text stack registers them.
//! Shaping beyond pair kerning (ligatures, contextual forms, marks) is
//! out of scope, as is every script that needs it.

use std::collections::HashMap;

/// Why a font file could not be read.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum ParseError {
    /// Not an sfnt font: WOFF, WOFF2, or something else entirely.
    Unsupported(&'static str),
    /// An sfnt whose tables are truncated or inconsistent.
    Malformed(&'static str),
}

/// Bounds-checked big-endian reads.
#[derive(Clone, Copy)]
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn u16(&self, at: usize) -> Option<u16> {
        let b = self.0.get(at..at + 2)?;
        Some(u16::from_be_bytes([b[0], b[1]]))
    }
    fn i16(&self, at: usize) -> Option<i16> {
        self.u16(at).map(|v| v as i16)
    }
    fn u32(&self, at: usize) -> Option<u32> {
        let b = self.0.get(at..at + 4)?;
        Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// A 16.16 fixed-point number.
    fn fixed(&self, at: usize) -> Option<f32> {
        self.u32(at).map(|v| v as i32 as f32 / 65536.0)
    }
    fn slice(&self, at: usize, len: usize) -> Option<&'a [u8]> {
        self.0.get(at..at.checked_add(len)?)
    }
    fn from(&self, at: usize) -> Option<Reader<'a>> {
        self.0.get(at..).map(Reader)
    }
}

/// The face's names, as a platform looks them up.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct Names {
    /// nameID 1: the legacy (RIBBI) family, what GDI calls the face name.
    pub family: String,
    /// nameID 2.
    pub subfamily: String,
    /// nameID 16, else 1: the typographic family that groups every weight.
    pub typographic_family: String,
    /// nameID 17, else 2.
    pub typographic_subfamily: String,
    /// nameID 4.
    pub full: String,
    /// nameID 6.
    pub postscript: String,
}

/// One variation axis from `fvar`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Axis {
    pub tag: [u8; 4],
    pub min: f32,
    pub default: f32,
    pub max: f32,
}

/// The vertical metrics a text stack lays lines out with, in font units.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct VMetrics {
    pub units_per_em: u16,
    /// Positive, above the baseline.
    pub ascender: i16,
    /// Positive, below the baseline.
    pub descender: i16,
    pub line_gap: i16,
}

/// A pair-adjustment subtable, as the measurer evaluates it.
#[derive(Clone, Debug)]
enum PairTable {
    /// Format 1: explicit pairs.
    Pairs(HashMap<(u16, u16), i16>),
    /// Format 2: a class matrix over the covered first glyphs.
    Classes {
        coverage: Coverage,
        first: ClassDef,
        second: ClassDef,
        second_count: u16,
        /// `first_class * second_count + second_class` → x advance.
        matrix: Vec<i16>,
    },
}

/// The glyphs a subtable applies to.
#[derive(Clone, Debug, Default)]
struct Coverage(Vec<(u16, u16)>);

impl Coverage {
    fn contains(&self, glyph: u16) -> bool {
        self.0.iter().any(|&(lo, hi)| glyph >= lo && glyph <= hi)
    }
}

/// Glyph classes; a glyph not listed is class 0.
#[derive(Clone, Debug, Default)]
struct ClassDef(Vec<(u16, u16, u16)>);

impl ClassDef {
    fn class(&self, glyph: u16) -> u16 {
        self.0
            .iter()
            .find(|&&(lo, hi, _)| glyph >= lo && glyph <= hi)
            .map_or(0, |&(_, _, class)| class)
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
}

impl Glyphs {
    /// The glyph `c` maps to, if the face has one.
    pub fn glyph(&self, c: char) -> Option<u16> {
        self.cmap.get(&u32::from(c)).copied().filter(|&g| g != 0)
    }

    /// The advance of `glyph`, in font units (`hmtx` repeats the last full
    /// metric for the glyphs after it).
    pub fn advance(&self, glyph: u16) -> u16 {
        let i = usize::from(glyph);
        self.advances
            .get(i)
            .or(self.advances.last())
            .copied()
            .unwrap_or(0)
    }

    /// The kerning between two adjacent glyphs, in font units: the sum of
    /// what each `kern` lookup's first covering subtable gives.
    pub fn kerning(&self, left: u16, right: u16) -> i32 {
        self.kerning
            .iter()
            .filter_map(|lookup| {
                lookup.iter().find_map(|table| match table {
                    PairTable::Pairs(pairs) => pairs.get(&(left, right)).copied(),
                    PairTable::Classes {
                        coverage,
                        first,
                        second,
                        second_count,
                        matrix,
                    } => coverage.contains(left).then(|| {
                        let row = usize::from(first.class(left));
                        let col = usize::from(second.class(right));
                        matrix
                            .get(row * usize::from(*second_count) + col)
                            .copied()
                            .unwrap_or(0)
                    }),
                })
            })
            .map(i32::from)
            .sum()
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
    pub metrics: VMetrics,
    pub glyphs: Glyphs,
}

const fn tag(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

/// Read the face at the start of `data` (or the first face of a
/// collection).
pub(crate) fn parse(data: &[u8]) -> Result<Face, ParseError> {
    let r = Reader(data);
    let magic = r.u32(0).ok_or(ParseError::Unsupported("not a font file"))?;
    let offset = match magic {
        0x0001_0000 => 0,
        m if m == tag(b"OTTO") || m == tag(b"true") => 0,
        m if m == tag(b"ttcf") => {
            r.u32(12)
                .ok_or(ParseError::Malformed("collection header"))? as usize
        }
        m if m == tag(b"wOFF") => return Err(ParseError::Unsupported("WOFF")),
        m if m == tag(b"wOF2") => return Err(ParseError::Unsupported("WOFF2")),
        _ => return Err(ParseError::Unsupported("not a TrueType or OpenType font")),
    };
    let tables = table_directory(r, offset)?;
    let table = |t: &[u8; 4]| -> Option<Reader<'_>> {
        let &(off, len) = tables.get(&tag(t))?;
        r.slice(off, len).map(Reader)
    };
    let malformed = ParseError::Malformed;

    let head = table(b"head").ok_or(malformed("no head table"))?;
    let units_per_em = head.u16(18).filter(|&u| u > 0).ok_or(malformed("head"))?;
    let mac_style = head.u16(44).unwrap_or(0);

    let hhea = table(b"hhea").ok_or(malformed("no hhea table"))?;
    let os2 = table(b"OS/2");
    let fs_selection = os2.and_then(|t| t.u16(62)).unwrap_or(0);
    // USE_TYPO_METRICS (fsSelection bit 7): the typo metrics are the ones
    // the designer means.
    let typo = os2
        .filter(|_| fs_selection & (1 << 7) != 0)
        .and_then(|t| Some((t.i16(68)?, t.i16(70)?, t.i16(72)?)));
    let (ascender, descender, line_gap) = match typo {
        Some(m) => m,
        None => (
            hhea.i16(4).ok_or(malformed("hhea"))?,
            hhea.i16(6).ok_or(malformed("hhea"))?,
            hhea.i16(8).ok_or(malformed("hhea"))?,
        ),
    };
    let metrics = VMetrics {
        units_per_em,
        ascender,
        descender: descender.saturating_abs(),
        line_gap: line_gap.max(0),
    };

    let weight = os2
        .and_then(|t| t.u16(4))
        .filter(|w| (1..=1000).contains(w))
        .unwrap_or(400);
    // fsSelection ITALIC or OBLIQUE, else the head's macStyle italic bit.
    let italic = fs_selection & 0x0201 != 0 || mac_style & 0x2 != 0;

    let names = table(b"name").map(read_names).unwrap_or_default();
    if names.typographic_family.is_empty() {
        return Err(malformed("the name table has no family name"));
    }
    let axes = table(b"fvar").map(read_axes).unwrap_or_default();

    let metrics_count = usize::from(hhea.u16(34).unwrap_or(0));
    let advances = table(b"hmtx")
        .map(|t| (0..metrics_count).map_while(|i| t.u16(i * 4)).collect())
        .unwrap_or_default();
    let cmap = table(b"cmap").map(read_cmap).unwrap_or_default();
    let kerning = table(b"GPOS").map(read_kerning).unwrap_or_default();

    Ok(Face {
        names,
        weight,
        italic,
        axes,
        metrics,
        glyphs: Glyphs {
            cmap,
            advances,
            kerning,
        },
    })
}

/// tag → (offset, length) of every table, each checked to lie inside the
/// file.
fn table_directory(r: Reader<'_>, at: usize) -> Result<HashMap<u32, (usize, usize)>, ParseError> {
    let count = r
        .u16(at + 4)
        .ok_or(ParseError::Malformed("table directory"))?;
    let mut tables = HashMap::new();
    for i in 0..usize::from(count) {
        let rec = at + 12 + i * 16;
        let (Some(t), Some(off), Some(len)) = (r.u32(rec), r.u32(rec + 8), r.u32(rec + 12)) else {
            return Err(ParseError::Malformed("table directory"));
        };
        let (off, len) = (off as usize, len as usize);
        if r.slice(off, len).is_none() {
            return Err(ParseError::Malformed("a table lies outside the file"));
        }
        tables.insert(t, (off, len));
    }
    Ok(tables)
}

fn read_names(t: Reader<'_>) -> Names {
    let count = t.u16(2).unwrap_or(0);
    let storage = usize::from(t.u16(4).unwrap_or(0));
    // nameID → (priority, value): Windows Unicode English first, then any
    // Windows Unicode, then Unicode platform, then Mac Roman.
    let mut found: HashMap<u16, (u8, String)> = HashMap::new();
    for i in 0..usize::from(count) {
        let rec = 6 + i * 12;
        let (Some(platform), Some(encoding), Some(language), Some(id), Some(len), Some(off)) = (
            t.u16(rec),
            t.u16(rec + 2),
            t.u16(rec + 4),
            t.u16(rec + 6),
            t.u16(rec + 8),
            t.u16(rec + 10),
        ) else {
            break;
        };
        if !matches!(id, 1 | 2 | 4 | 6 | 16 | 17) {
            continue;
        }
        let Some(bytes) = t.slice(storage + usize::from(off), usize::from(len)) else {
            continue;
        };
        let (priority, text) = match (platform, encoding) {
            (3, 1 | 10) => (if language == 0x0409 { 0 } else { 1 }, utf16be(bytes)),
            (0, _) => (2, utf16be(bytes)),
            (1, 0) => (3, bytes.iter().map(|&b| char::from(b)).collect()),
            _ => continue,
        };
        if text.is_empty() {
            continue;
        }
        match found.get(&id) {
            Some((p, _)) if *p <= priority => {}
            _ => {
                found.insert(id, (priority, text));
            }
        }
    }
    let get = |id: u16| found.get(&id).map(|(_, s)| s.clone());
    let family = get(1).unwrap_or_default();
    let subfamily = get(2).unwrap_or_default();
    Names {
        typographic_family: get(16).unwrap_or_else(|| family.clone()),
        typographic_subfamily: get(17).unwrap_or_else(|| subfamily.clone()),
        full: get(4).unwrap_or_default(),
        postscript: get(6).unwrap_or_default(),
        family,
        subfamily,
    }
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

fn read_axes(t: Reader<'_>) -> Vec<Axis> {
    let (Some(offset), Some(count), Some(size)) = (t.u16(4), t.u16(8), t.u16(10)) else {
        return Vec::new();
    };
    (0..usize::from(count))
        .map_while(|i| {
            let at = usize::from(offset) + i * usize::from(size);
            let tag = t.slice(at, 4)?;
            Some(Axis {
                tag: [tag[0], tag[1], tag[2], tag[3]],
                min: t.fixed(at + 4)?,
                default: t.fixed(at + 8)?,
                max: t.fixed(at + 12)?,
            })
        })
        .collect()
}

/// Every code point the best Unicode subtable maps: format 12 (full
/// Unicode) when there is one, else format 4 (the BMP).
fn read_cmap(t: Reader<'_>) -> HashMap<u32, u16> {
    let count = t.u16(2).unwrap_or(0);
    let mut best: Option<(u8, usize)> = None;
    for i in 0..usize::from(count) {
        let rec = 4 + i * 8;
        let (Some(platform), Some(encoding), Some(off)) =
            (t.u16(rec), t.u16(rec + 2), t.u32(rec + 4))
        else {
            break;
        };
        let off = off as usize;
        let format = t.u16(off).unwrap_or(0);
        let rank = match (platform, encoding, format) {
            (3, 10, 12) | (0, 4 | 6, 12) => 0,
            (3, 1, 4) | (0, 3, 4) => 1,
            (0, _, 4) => 2,
            _ => continue,
        };
        if best.is_none_or(|(r, _)| rank < r) {
            best = Some((rank, off));
        }
    }
    let Some((_, off)) = best else {
        return HashMap::new();
    };
    let Some(sub) = t.from(off) else {
        return HashMap::new();
    };
    match sub.u16(0) {
        Some(12) => cmap12(sub),
        Some(4) => cmap4(sub),
        _ => HashMap::new(),
    }
}

fn cmap4(t: Reader<'_>) -> HashMap<u32, u16> {
    let mut map = HashMap::new();
    let segs = usize::from(t.u16(6).unwrap_or(0) / 2);
    let ends = 14;
    let starts = ends + segs * 2 + 2;
    let deltas = starts + segs * 2;
    let ranges = deltas + segs * 2;
    for s in 0..segs {
        let (Some(end), Some(start), Some(delta), Some(range)) = (
            t.u16(ends + s * 2),
            t.u16(starts + s * 2),
            t.u16(deltas + s * 2),
            t.u16(ranges + s * 2),
        ) else {
            break;
        };
        if start > end || start == 0xFFFF {
            continue;
        }
        for c in start..=end {
            let glyph = if range == 0 {
                c.wrapping_add(delta)
            } else {
                let at = ranges + s * 2 + usize::from(range) + usize::from(c - start) * 2;
                match t.u16(at) {
                    Some(0) | None => 0,
                    Some(g) => g.wrapping_add(delta),
                }
            };
            if glyph != 0 {
                map.insert(u32::from(c), glyph);
            }
        }
    }
    map
}

fn cmap12(t: Reader<'_>) -> HashMap<u32, u16> {
    let mut map = HashMap::new();
    let groups = t.u32(12).unwrap_or(0) as usize;
    for g in 0..groups {
        let at = 16 + g * 12;
        let (Some(start), Some(end), Some(first)) = (t.u32(at), t.u32(at + 4), t.u32(at + 8))
        else {
            break;
        };
        // A face maps at most 65 535 glyphs; a wild range is malformed.
        if end < start || end - start > 0x1_0000 {
            continue;
        }
        for (i, c) in (start..=end).enumerate() {
            let glyph = first as usize + i;
            if let Ok(glyph) = u16::try_from(glyph) {
                map.insert(c, glyph);
            }
        }
    }
    map
}

/// The pair-adjustment lookups the `kern` feature uses, in lookup order.
fn read_kerning(t: Reader<'_>) -> Vec<Vec<PairTable>> {
    let (Some(features), Some(lookups)) = (t.u16(6), t.u16(8)) else {
        return Vec::new();
    };
    let (features, lookups) = (usize::from(features), usize::from(lookups));
    let feature_count = usize::from(t.u16(features).unwrap_or(0));
    let mut indices: Vec<u16> = Vec::new();
    for i in 0..feature_count {
        let rec = features + 2 + i * 6;
        if t.slice(rec, 4) != Some(b"kern") {
            continue;
        }
        let Some(off) = t.u16(rec + 4) else { continue };
        let feature = features + usize::from(off);
        let n = t.u16(feature + 2).unwrap_or(0);
        indices.extend((0..usize::from(n)).filter_map(|k| t.u16(feature + 4 + k * 2)));
    }
    indices.sort_unstable();
    indices.dedup();
    let lookup_count = t.u16(lookups).unwrap_or(0);
    indices
        .into_iter()
        .filter(|&i| i < lookup_count)
        .filter_map(|i| {
            let lookup = lookups + usize::from(t.u16(lookups + 2 + usize::from(i) * 2)?);
            let kind = t.u16(lookup)?;
            let n = t.u16(lookup + 4)?;
            let tables: Vec<PairTable> = (0..usize::from(n))
                .filter_map(|k| {
                    let mut sub = lookup + usize::from(t.u16(lookup + 6 + k * 2)?);
                    let mut kind = kind;
                    // Extension (type 9): the real subtable is further on.
                    if kind == 9 {
                        kind = t.u16(sub + 2)?;
                        sub += t.u32(sub + 4)? as usize;
                    }
                    (kind == 2).then(|| pair_table(t.from(sub)?)).flatten()
                })
                .collect();
            (!tables.is_empty()).then_some(tables)
        })
        .collect()
}

/// The size in bytes of a value record of `format`, and the offset of its
/// x advance within it, if it has one.
fn value_record(format: u16) -> (usize, Option<usize>) {
    let size = (format & 0xFF).count_ones() as usize * 2;
    let x_advance = (format & 0x4 != 0).then(|| (format & 0x3).count_ones() as usize * 2);
    (size, x_advance)
}

fn pair_table(t: Reader<'_>) -> Option<PairTable> {
    let format = t.u16(0)?;
    let coverage = coverage(t.from(usize::from(t.u16(2)?))?)?;
    let (size1, advance1) = value_record(t.u16(4)?);
    let (size2, _) = value_record(t.u16(6)?);
    match format {
        1 => {
            let firsts = glyphs_of(&coverage);
            let count = usize::from(t.u16(8)?);
            let mut pairs = HashMap::new();
            for (i, &first) in firsts.iter().enumerate().take(count) {
                let set = usize::from(t.u16(10 + i * 2)?);
                let n = usize::from(t.u16(set)?);
                let stride = 2 + size1 + size2;
                for k in 0..n {
                    let rec = set + 2 + k * stride;
                    let second = t.u16(rec)?;
                    if let Some(x) = advance1.and_then(|a| t.i16(rec + 2 + a)) {
                        pairs.insert((first, second), x);
                    }
                }
            }
            Some(PairTable::Pairs(pairs))
        }
        2 => {
            let first = class_def(t.from(usize::from(t.u16(8)?))?)?;
            let second = class_def(t.from(usize::from(t.u16(10)?))?)?;
            let (c1, c2) = (t.u16(12)?, t.u16(14)?);
            let stride = size1 + size2;
            let mut matrix = Vec::with_capacity(usize::from(c1) * usize::from(c2));
            for row in 0..usize::from(c1) {
                for col in 0..usize::from(c2) {
                    let rec = 16 + (row * usize::from(c2) + col) * stride;
                    matrix.push(advance1.and_then(|a| t.i16(rec + a)).unwrap_or(0));
                }
            }
            Some(PairTable::Classes {
                coverage,
                first,
                second,
                second_count: c2,
                matrix,
            })
        }
        _ => None,
    }
}

fn coverage(t: Reader<'_>) -> Option<Coverage> {
    let n = usize::from(t.u16(2)?);
    match t.u16(0)? {
        1 => Some(Coverage(
            (0..n)
                .map(|i| t.u16(4 + i * 2).map(|g| (g, g)))
                .collect::<Option<_>>()?,
        )),
        2 => Some(Coverage(
            (0..n)
                .map(|i| Some((t.u16(4 + i * 6)?, t.u16(6 + i * 6)?)))
                .collect::<Option<_>>()?,
        )),
        _ => None,
    }
}

/// The covered glyphs in coverage-index order.
fn glyphs_of(coverage: &Coverage) -> Vec<u16> {
    coverage.0.iter().flat_map(|&(lo, hi)| lo..=hi).collect()
}

fn class_def(t: Reader<'_>) -> Option<ClassDef> {
    match t.u16(0)? {
        1 => {
            let start = t.u16(2)?;
            let n = t.u16(4)?;
            Some(ClassDef(
                (0..n)
                    .filter_map(|i| {
                        let g = start.checked_add(i)?;
                        Some((g, g, t.u16(6 + usize::from(i) * 2)?))
                    })
                    .collect(),
            ))
        }
        2 => {
            let n = usize::from(t.u16(2)?);
            Some(ClassDef(
                (0..n)
                    .map(|i| Some((t.u16(4 + i * 6)?, t.u16(6 + i * 6)?, t.u16(8 + i * 6)?)))
                    .collect::<Option<_>>()?,
            ))
        }
        _ => None,
    }
}
