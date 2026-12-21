//! How a variable font's advances and kerning vary: `avar`, `HVAR`, the
//! item variation stores `HVAR` and `GDEF` hold, and `gvar` for a font
//! without `HVAR` (its phantom points carry the advance). The rules of
//! `sfnt.rs` apply: untrusted input, every extent checked before use.

use super::sfnt::{Budget, Parsed, Reader};

/// Where on one axis a delta applies, and where fully: normalized
/// coordinates.
#[derive(Clone, Copy, Debug)]
pub(super) struct Tent {
    start: f32,
    peak: f32,
    end: f32,
}

impl Tent {
    /// How much of the delta applies at `at` (0 to 1).
    fn scalar(self, at: f32) -> f32 {
        let Tent { start, peak, end } = self;
        // Not a tent, or one that says nothing about this axis.
        if peak == 0.0 || start > peak || peak > end || (start < 0.0 && end > 0.0) {
            return 1.0;
        }
        if at == peak {
            1.0
        } else if at <= start || at >= end {
            0.0
        } else if at < peak {
            (at - start) / (peak - start)
        } else {
            (end - at) / (end - peak)
        }
    }
}

fn region_scalar(region: &[Tent], coords: &[f32]) -> f32 {
    region
        .iter()
        .zip(coords)
        .map(|(tent, &at)| tent.scalar(at))
        .product()
}

/// `avar`: for each of `axes` axes, the (from, to) pairs of its map.
pub(super) fn read_axis_maps(t: Reader<'_>, axes: usize) -> Parsed<Vec<Vec<(f32, f32)>>> {
    t.ensure(t.n16(6)? == axes)?;
    let mut at = 8;
    (0..axes)
        .map(|_| {
            let n = t.n16(at)?;
            let pairs = t.records(at + 2, n, 4)?;
            at += 2 + n * 4;
            let map: Vec<(f32, f32)> = (0..n)
                .map(|i| Ok((pairs.f2dot14(i * 4)?, pairs.f2dot14(i * 4 + 2)?)))
                .collect::<Parsed<_>>()?;
            t.ensure(map.windows(2).all(|w| w[0].0 <= w[1].0))?;
            Ok(map)
        })
        .collect()
}

/// `value` through an `avar` map, linear between its pairs.
pub(super) fn map_coordinate(map: &[(f32, f32)], value: f32) -> f32 {
    let i = map.partition_point(|&(from, _)| from < value);
    match (i.checked_sub(1).and_then(|p| map.get(p)), map.get(i)) {
        (_, Some(&(from, to))) if from == value => to,
        (Some(&(from0, to0)), Some(&(from1, to1))) => {
            to0 + (value - from0) / (from1 - from0) * (to1 - to0)
        }
        _ => value,
    }
}

/// An `ItemVariationStore`: sets of deltas, each set over regions of the
/// design space.
#[derive(Clone, Debug)]
pub(super) struct ItemVariationStore {
    regions: Vec<Vec<Tent>>,
    sets: Vec<DeltaSets>,
}

#[derive(Clone, Debug)]
struct DeltaSets {
    /// Indices into the store's regions, one per column.
    regions: Vec<usize>,
    /// Rows of `regions.len()` deltas.
    deltas: Vec<i32>,
}

impl ItemVariationStore {
    /// The delta at (outer, inner); 0 for an index the store does not
    /// have, such as `0xFFFF, 0xFFFF`, "no variation".
    pub(super) fn delta(&self, outer: u16, inner: u16, coords: &[f32]) -> f32 {
        let Some(set) = self.sets.get(usize::from(outer)) else {
            return 0.0;
        };
        let columns = set.regions.len();
        let row = usize::from(inner) * columns;
        let Some(row) = set.deltas.get(row..row + columns) else {
            return 0.0;
        };
        row.iter()
            .zip(&set.regions)
            .map(|(&delta, &region)| delta as f32 * region_scalar(&self.regions[region], coords))
            .sum()
    }
}

pub(super) fn read_store(
    t: Reader<'_>,
    axes: usize,
    budget: &mut Budget,
) -> Parsed<ItemVariationStore> {
    t.ensure(t.u16(0)? == 1)?;
    let list = t.from(t.n32(2)?)?;
    let region_count = list.n16(2)?;
    t.ensure(region_count == 0 || list.n16(0)? == axes)?;
    let tents = list.records(4, region_count, axes * 6)?;
    budget.spend(region_count * axes, &t)?;
    let regions = (0..region_count)
        .map(|r| {
            (0..axes)
                .map(|a| {
                    let at = (r * axes + a) * 6;
                    Ok(Tent {
                        start: tents.f2dot14(at)?,
                        peak: tents.f2dot14(at + 2)?,
                        end: tents.f2dot14(at + 4)?,
                    })
                })
                .collect::<Parsed<_>>()
        })
        .collect::<Parsed<_>>()?;
    let count = t.n16(6)?;
    let offsets = t.records(8, count, 4)?;
    budget.spend(count, &t)?;
    let mut sets = Vec::with_capacity(count);
    for i in 0..count {
        let at = usize::try_from(offsets.u32(i * 4)?).map_err(|_| t.bad())?;
        sets.push(read_delta_sets(t.from(at)?, region_count, budget)?);
    }
    Ok(ItemVariationStore { regions, sets })
}

fn read_delta_sets(t: Reader<'_>, region_count: usize, budget: &mut Budget) -> Parsed<DeltaSets> {
    let rows = t.n16(0)?;
    let words = t.u16(2)?;
    let columns = t.n16(4)?;
    let (long, wide) = (words & 0x8000 != 0, usize::from(words & 0x7FFF));
    t.ensure(wide <= columns)?;
    let indices = t.records(6, columns, 2)?;
    budget.spend(columns, &t)?;
    let regions = (0..columns)
        .map(|i| {
            let region = indices.n16(i * 2)?;
            t.ensure(region < region_count)?;
            Ok(region)
        })
        .collect::<Parsed<_>>()?;
    let (big, small) = if long { (4, 2) } else { (2, 1) };
    let stride = wide * big + (columns - wide) * small;
    let records = t.records(6 + columns * 2, rows, stride)?;
    let cells = rows * columns;
    budget.spend(cells, &t)?;
    let mut deltas = Vec::with_capacity(cells);
    for row in 0..rows {
        let mut at = row * stride;
        for column in 0..columns {
            let size = if column < wide { big } else { small };
            deltas.push(match size {
                4 => records.u32(at)? as i32,
                2 => i32::from(records.i16(at)?),
                _ => i32::from(records.u8(at)? as i8),
            });
            at += size;
        }
    }
    Ok(DeltaSets { regions, deltas })
}

/// How each glyph's advance varies.
#[derive(Clone, Debug)]
pub(super) enum AdvanceVariations {
    /// `HVAR`: a store, and the glyphs' indices into it (without a map the
    /// glyph is the inner index of the first set).
    Store {
        store: ItemVariationStore,
        map: Option<Vec<(u16, u16)>>,
    },
    /// `gvar`: each glyph's regions and the delta its advance has there,
    /// and the glyph whose metrics each glyph has (usually its own).
    Glyphs {
        glyphs: Vec<Vec<(Vec<Tent>, f32)>>,
        metrics_of: Vec<usize>,
    },
}

impl AdvanceVariations {
    pub(super) fn delta(&self, glyph: u16, coords: &[f32]) -> f32 {
        match self {
            AdvanceVariations::Store { store, map } => {
                let (outer, inner) = match map {
                    // The last entry repeats for the glyphs after it.
                    Some(map) => match map.get(usize::from(glyph)).or(map.last()) {
                        Some(&index) => index,
                        None => return 0.0,
                    },
                    None => (0, glyph),
                };
                store.delta(outer, inner, coords)
            }
            AdvanceVariations::Glyphs { glyphs, metrics_of } => metrics_of
                .get(usize::from(glyph))
                .and_then(|&g| glyphs.get(g))
                .into_iter()
                .flatten()
                .map(|(region, delta)| delta * region_scalar(region, coords))
                .sum(),
        }
    }
}

pub(super) fn read_hvar(
    t: Reader<'_>,
    axes: usize,
    budget: &mut Budget,
) -> Parsed<AdvanceVariations> {
    let store = read_store(t.from(t.n32(4)?)?, axes, budget)?;
    let map = match t.n32(8)? {
        0 => None,
        at => Some(read_index_map(t.from(at)?)?),
    };
    Ok(AdvanceVariations::Store { store, map })
}

/// A `DeltaSetIndexMap`.
fn read_index_map(t: Reader<'_>) -> Parsed<Vec<(u16, u16)>> {
    let (format, entry) = (t.u8(0)?, t.u8(1)?);
    let (count, at) = match format {
        0 => (t.n16(2)?, 4),
        1 => (t.n32(2)?, 6),
        _ => return Err(t.bad()),
    };
    let size = usize::from((entry >> 4) & 3) + 1;
    let inner_bits = u32::from(entry & 0xF) + 1;
    let entries = t.records(at, count, size)?;
    (0..count)
        .map(|i| {
            let value = entries
                .slice(i * size, size)?
                .iter()
                .fold(0u32, |v, &b| (v << 8) | u32::from(b));
            let outer = u16::try_from(value >> inner_bits).map_err(|_| t.bad())?;
            Ok((outer, (value & ((1 << inner_bits) - 1)) as u16))
        })
        .collect()
}

/// The tables that say how many points a glyph has.
pub(super) struct Outlines<'a> {
    pub glyf: Reader<'a>,
    pub loca: Reader<'a>,
    pub long_loca: bool,
    pub glyph_count: usize,
}

impl<'a> Outlines<'a> {
    fn glyph(&self, glyph: usize) -> Parsed<Option<Reader<'a>>> {
        let at = |i: usize| {
            if self.long_loca {
                self.loca
                    .u32(i * 4)
                    .and_then(|v| usize::try_from(v).map_err(|_| self.loca.bad()))
            } else {
                self.loca.n16(i * 2).map(|v| v * 2)
            }
        };
        let (start, end) = (at(glyph)?, at(glyph + 1)?);
        self.loca.ensure(start <= end)?;
        if start == end {
            return Ok(None);
        }
        self.glyf.records(start, end - start, 1).map(Some)
    }

    /// How many points `gvar` numbers in `glyph` before its phantom points
    /// (a composite glyph has one per component), and the component whose
    /// metrics a composite uses instead of its own.
    fn points(&self, glyph: usize) -> Parsed<(usize, Option<usize>)> {
        let Some(t) = self.glyph(glyph)? else {
            return Ok((0, None));
        };
        let contours = t.i16(0)?;
        if contours == 0 {
            return Ok((0, None));
        }
        if contours > 0 {
            let last = t.n16(10 + (usize::from(contours.unsigned_abs()) - 1) * 2)?;
            return Ok((last + 1, None));
        }
        let (mut at, mut components, mut metrics) = (10, 0, None);
        loop {
            let (flags, component) = (t.u16(at)?, t.n16(at + 2)?);
            components += 1;
            // USE_MY_METRICS
            if flags & 0x0200 != 0 {
                metrics = Some(component);
            }
            at += 4 + if flags & 0x0001 != 0 { 4 } else { 2 };
            at += match flags {
                f if f & 0x0008 != 0 => 2,
                f if f & 0x0040 != 0 => 4,
                f if f & 0x0080 != 0 => 8,
                _ => 0,
            };
            // MORE_COMPONENTS
            if flags & 0x0020 == 0 {
                return Ok((components, metrics));
            }
        }
    }
}

pub(super) fn read_gvar(
    t: Reader<'_>,
    outlines: &Outlines<'_>,
    axes: usize,
    budget: &mut Budget,
) -> Parsed<AdvanceVariations> {
    let count = t.n16(12)?;
    t.ensure(t.n16(4)? == axes && count == outlines.glyph_count)?;
    let shared_count = t.n16(6)?;
    let shared = t.records(t.n32(8)?, shared_count, axes * 2)?;
    let long = t.u16(14)? & 1 != 0;
    let data = t.from(t.n32(16)?)?;
    let size = if long { 4 } else { 2 };
    let offsets = t.records(20, count + 1, size)?;
    let offset = |i: usize| {
        if long {
            offsets
                .u32(i * 4)
                .and_then(|v| usize::try_from(v).map_err(|_| t.bad()))
        } else {
            offsets.n16(i * 2).map(|v| v * 2)
        }
    };
    let mut glyphs = Vec::with_capacity(count);
    let mut uses = Vec::with_capacity(count);
    for glyph in 0..count {
        let (points, metrics) = outlines.points(glyph)?;
        uses.push(metrics);
        let (start, end) = (offset(glyph)?, offset(glyph + 1)?);
        // Ascending offsets: no glyph's data is another's.
        t.ensure(start <= end)?;
        glyphs.push(if start == end {
            Vec::new()
        } else {
            let own = data.records(start, end - start, 1)?;
            glyph_advances(own, shared, shared_count, points, axes, budget)?
        });
    }
    // Follow USE_MY_METRICS, which may be nested a few deep.
    let metrics_of = (0..count)
        .map(|glyph| {
            (0..8).fold(glyph, |from, _| {
                uses[from].filter(|&next| next < count).unwrap_or(from)
            })
        })
        .collect();
    Ok(AdvanceVariations::Glyphs { glyphs, metrics_of })
}

/// The regions of one glyph's variation data and its advance's delta in
/// each: the second phantom point's x delta less the first's.
fn glyph_advances(
    t: Reader<'_>,
    shared: Reader<'_>,
    shared_count: usize,
    points: usize,
    axes: usize,
    budget: &mut Budget,
) -> Parsed<Vec<(Vec<Tent>, f32)>> {
    let flags = t.u16(0)?;
    let mut data = t.n16(2)?;
    let first_data = data;
    let mut shared_points = PointNumbers::All;
    if flags & 0x8000 != 0 {
        shared_points = PointNumbers::read(&t, &mut data)?;
    }
    let mut header = 4;
    let mut found = Vec::new();
    for _ in 0..flags & 0x0FFF {
        let (size, index) = (t.n16(header)?, t.u16(header + 2)?);
        header += 4;
        let coordinates = |r: Reader<'_>, at: usize| -> Parsed<Vec<f32>> {
            (0..axes).map(|a| r.f2dot14(at + a * 2)).collect()
        };
        let peak = if index & 0x8000 != 0 {
            header += axes * 2;
            coordinates(t, header - axes * 2)?
        } else {
            let tuple = usize::from(index & 0x0FFF);
            t.ensure(tuple < shared_count)?;
            coordinates(shared, tuple * axes * 2)?
        };
        let region = if index & 0x4000 != 0 {
            let (start, end) = (coordinates(t, header)?, coordinates(t, header + axes * 2)?);
            header += axes * 4;
            (0..axes)
                .map(|a| Tent {
                    start: start[a],
                    peak: peak[a],
                    end: end[a],
                })
                .collect()
        } else {
            peak.iter()
                .map(|&peak| Tent {
                    start: peak.min(0.0),
                    peak,
                    end: peak.max(0.0),
                })
                .collect()
        };
        // The tuple's own data, which nothing below reads past.
        let tuple = t.records(data, size, 1)?;
        data += size;
        let mut at = 0;
        let own;
        let numbers = if index & 0x2000 != 0 {
            own = PointNumbers::read(&tuple, &mut at)?;
            &own
        } else {
            &shared_points
        };
        let delta = advance_delta(&tuple, at, numbers, points)?;
        if delta != 0 {
            budget.spend(axes, &t)?;
            found.push((region, delta as f32));
        }
    }
    // The tuples' headers end where their data begins.
    t.ensure(header <= first_data)?;
    Ok(found)
}

/// Which points a tuple's deltas are for.
enum PointNumbers {
    All,
    /// Ascending.
    Some(Vec<usize>),
}

impl PointNumbers {
    /// Packed point numbers at `at`, which moves past them.
    fn read(t: &Reader<'_>, at: &mut usize) -> Parsed<Self> {
        let mut next = |size: usize| -> Parsed<usize> {
            let value = if size == 2 {
                t.n16(*at)?
            } else {
                usize::from(t.u8(*at)?)
            };
            *at += size;
            Ok(value)
        };
        let mut count = next(1)?;
        if count & 0x80 != 0 {
            count = ((count & 0x7F) << 8) | next(1)?;
        }
        if count == 0 {
            return Ok(PointNumbers::All);
        }
        let mut numbers = Vec::new();
        let mut last = 0;
        while numbers.len() < count {
            let control = next(1)?;
            let size = if control & 0x80 != 0 { 2 } else { 1 };
            for _ in 0..(control & 0x7F) + 1 {
                last += next(size)?;
                numbers.push(last);
            }
        }
        t.ensure(numbers.len() == count)?;
        Ok(PointNumbers::Some(numbers))
    }
}

/// The x delta of phantom point 2 less that of point 1, from the packed
/// deltas at `at` to the end of the tuple `t`. A point without a delta of
/// its own does not move: phantom points are in no contour to interpolate
/// along. The y deltas do not matter to a width, but the text stack that
/// draws the glyph reads them, so they must be there.
fn advance_delta(
    t: &Reader<'_>,
    mut at: usize,
    numbers: &PointNumbers,
    points: usize,
) -> Parsed<i32> {
    let count = match numbers {
        PointNumbers::All => points + 4,
        PointNumbers::Some(numbers) => numbers.len(),
    };
    if let PointNumbers::Some(numbers) = numbers {
        t.ensure(numbers.last().is_none_or(|&last| last < points + 4))?;
    }
    let mut delta = 0i32;
    read_deltas(t, &mut at, count, |i, value| {
        let point = match numbers {
            PointNumbers::All => i,
            PointNumbers::Some(numbers) => numbers[i],
        };
        if point == points {
            delta = delta.saturating_sub(value);
        } else if point == points + 1 {
            delta = delta.saturating_add(value);
        }
    })?;
    read_deltas(t, &mut at, count, |_, _| {})?;
    Ok(delta)
}

/// `count` packed deltas at `at`, which moves past them.
fn read_deltas(
    t: &Reader<'_>,
    at: &mut usize,
    count: usize,
    mut each: impl FnMut(usize, i32),
) -> Parsed<()> {
    let mut i = 0;
    while i < count {
        let control = t.u8(*at)?;
        *at += 1;
        let run = usize::from(control & 0x3F) + 1;
        let size = match control & 0xC0 {
            0x80 => 0,
            0x40 => 2,
            0xC0 => 4,
            _ => 1,
        };
        t.ensure(i + run <= count)?;
        let values = t.records(*at, run, size)?;
        *at += run * size;
        for k in 0..run {
            each(
                i + k,
                match size {
                    4 => values.u32(k * 4)? as i32,
                    2 => i32::from(values.i16(k * 2)?),
                    1 => i32::from(values.u8(k)? as i8),
                    _ => 0,
                },
            );
        }
        i += run;
    }
    Ok(())
}
