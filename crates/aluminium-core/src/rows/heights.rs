//! The heights rows were measured at, by position, with the sum before any
//! row: for the core of a table ([`RowsCore`](super::RowsCore)) and for what
//! a backend holds of it ([`TableState`](super::TableState)).
//!
//! Only measured rows are stored, in chunks of up to [`CHUNK`] in the order
//! of the rows. A chunk knows its sum, and where it starts; an edit of the
//! rows moves whole chunks and splits those it cuts. The sums of the chunks
//! before each are kept too, up to the first one that changed; the next
//! question works out those after it again, as far as it needs them. So
//! where rows are costs the same however many were measured, but for the
//! first question after a change: that takes a step for each chunk between
//! the change and the row it asks for. With a million rows measured it is
//! some 26 us after a change of the first row, and nothing after one of the
//! last. An edit of the rows costs what it cuts and a step for each chunk
//! after it.
//!
//! A sum is always made anew from the heights in it, never by adding and
//! taking away: it does not drift, and whole numbers are exact. Others are
//! nearer to the true sum than one running sum over every row, which rounds
//! at each: at the end of a million rows that one can be 0.024 pt off, and
//! this one 0.0002.

use std::cell::RefCell;

/// The most rows in a chunk. Two chunks side by side have more together.
const CHUNK: usize = 128;

#[derive(Clone, Debug)]
struct Chunk {
    /// The position of its first row.
    start: u32,
    /// How far each row is after `start`, and its height, in order; never
    /// empty.
    rows: Vec<(u32, f32)>,
    sum: f64,
}

impl Chunk {
    fn new(start: u32, rows: Vec<(u32, f32)>) -> Self {
        let mut chunk = Self {
            start,
            rows,
            sum: 0.0,
        };
        chunk.add_up();
        chunk
    }

    fn add_up(&mut self) {
        self.sum = self.rows.iter().map(|(_, h)| f64::from(*h)).sum();
    }

    fn last(&self) -> u32 {
        self.start + self.rows.last().map_or(0, |(at, _)| *at)
    }

    /// The first of its rows at `index` or after.
    fn at(&self, index: u32) -> usize {
        match index.checked_sub(self.start) {
            Some(rel) => self.rows.partition_point(|(at, _)| *at < rel),
            None => 0,
        }
    }
}

/// How many measured rows there are, and the sum of their heights.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(super) struct Sum {
    pub count: usize,
    pub height: f64,
}

#[derive(Clone, Debug, Default)]
pub(super) struct MeasuredHeights {
    chunks: Vec<Chunk>,
    /// What is before each chunk, as far as it is known.
    before: RefCell<Vec<Sum>>,
}

impl MeasuredHeights {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The first chunk with a row at `index` or after.
    fn chunk_at(&self, index: u32) -> usize {
        self.chunks.partition_point(|c| c.last() < index)
    }

    /// What is before chunk `k` stays; what is after it is another.
    fn changed(&mut self, k: usize) {
        self.before.get_mut().truncate(k + 1);
    }

    pub fn get(&self, index: u32) -> Option<f32> {
        let chunk = self.chunks.get(self.chunk_at(index))?;
        let (at, height) = *chunk.rows.get(chunk.at(index))?;
        (chunk.start + at == index).then_some(height)
    }

    /// Every measured row and its height, in order.
    pub fn iter(&self) -> impl Iterator<Item = (u32, f32)> + '_ {
        self.chunks
            .iter()
            .flat_map(|c| c.rows.iter().map(|(at, h)| (c.start + at, *h)))
    }

    /// The rows measured before `index`.
    pub fn before(&self, index: u32) -> Sum {
        let k = self.chunk_at(index);
        let mut before = self.before.borrow_mut();
        for i in before.len()..=k {
            let sum = match i.checked_sub(1) {
                Some(last) => Sum {
                    count: before[last].count + self.chunks[last].rows.len(),
                    height: before[last].height + self.chunks[last].sum,
                },
                None => Sum::default(),
            };
            before.push(sum);
        }
        let mut sum = before[k];
        if let Some(chunk) = self.chunks.get(k) {
            let rows = &chunk.rows[..chunk.at(index)];
            sum.count += rows.len();
            sum.height += rows.iter().map(|(_, h)| f64::from(*h)).sum::<f64>();
        }
        sum
    }

    pub fn set(&mut self, index: u32, height: f32) {
        let mut k = self.chunk_at(index);
        if k == self.chunks.len() {
            // After every row: in the last chunk, if there is room.
            match self.chunks.last() {
                Some(last) if last.rows.len() < CHUNK => k -= 1,
                _ => return self.insert_chunk(k, index, height),
            }
        }
        let chunk = &mut self.chunks[k];
        let at = chunk.at(index);
        if let Some(row) = chunk.rows.get_mut(at) {
            if index >= chunk.start && row.0 == index - chunk.start {
                if row.1 != height {
                    row.1 = height;
                    chunk.add_up();
                    self.changed(k);
                }
                return;
            }
        }
        let full = chunk.rows.len() == CHUNK;
        if at == 0 {
            // Between two chunks: at the end of the first, if there is room,
            // so rows measured in order leave full chunks.
            if let Some(last) = k.checked_sub(1) {
                let chunk = &mut self.chunks[last];
                if chunk.rows.len() < CHUNK {
                    chunk.rows.push((index - chunk.start, height));
                    chunk.add_up();
                    return self.changed(last);
                }
            }
            if full {
                return self.insert_chunk(k, index, height);
            }
        } else if full {
            self.split(k, at);
            self.set(index, height);
            self.join(k + 2);
            return self.join(k);
        }
        let chunk = &mut self.chunks[k];
        if index < chunk.start {
            let by = chunk.start - index;
            chunk.rows.iter_mut().for_each(|(at, _)| *at += by);
            chunk.start = index;
        }
        chunk.rows.insert(at, (index - chunk.start, height));
        chunk.add_up();
        self.changed(k);
    }

    pub fn remove(&mut self, index: u32) {
        let k = self.chunk_at(index);
        let Some(chunk) = self.chunks.get_mut(k) else {
            return;
        };
        let at = chunk.at(index);
        if index < chunk.start || chunk.rows[at].0 != index - chunk.start {
            return;
        }
        chunk.rows.remove(at);
        chunk.add_up();
        match chunk.rows.first() {
            Some(&(first, _)) => {
                chunk.rows.iter_mut().for_each(|(at, _)| *at -= first);
                chunk.start += first;
            }
            None => drop(self.chunks.remove(k)),
        }
        self.changed(k);
        self.tidy(k);
    }

    /// `removed` rows at `at` went, and `inserted` came there, not measured.
    pub fn splice(&mut self, at: u32, removed: u32, inserted: u32) {
        let (a, _) = self.take(at, removed);
        for chunk in &mut self.chunks[a..] {
            chunk.start += inserted;
        }
        self.tidy(a);
    }

    /// `count` rows at `from` moved to `to`, counted without them.
    pub fn move_rows(&mut self, from: u32, count: u32, to: u32) {
        let (a, mut moved) = self.take(from, count);
        self.tidy(a);
        let c = self.cut(to);
        for chunk in &mut self.chunks[c..] {
            chunk.start += count;
        }
        for chunk in &mut moved {
            chunk.start = chunk.start - from + to;
        }
        let end = c + moved.len();
        self.chunks.splice(c..c, moved);
        self.tidy(end);
        self.tidy(c);
    }

    /// Take out `count` rows at `at`: their chunks, where they were, and the
    /// first one after them.
    fn take(&mut self, at: u32, count: u32) -> (usize, Vec<Chunk>) {
        let a = self.cut(at);
        let b = self.cut(at + count);
        let taken = self.chunks.drain(a..b).collect();
        for chunk in &mut self.chunks[a..] {
            chunk.start -= count;
        }
        (a, taken)
    }

    /// Keep only the rows `stays` says, by their height.
    pub fn retain(&mut self, stays: impl Fn(f32) -> bool) {
        *self = self.iter().filter(|(_, h)| stays(*h)).collect();
    }

    fn insert_chunk(&mut self, k: usize, index: u32, height: f32) {
        self.chunks.insert(k, Chunk::new(index, vec![(0, height)]));
        self.changed(k);
    }

    /// Make a chunk start at the first row at `index` or after: which one.
    fn cut(&mut self, index: u32) -> usize {
        let k = self.chunk_at(index);
        // What starts here may be moved or go.
        self.changed(k);
        match self.chunks.get(k).map_or(0, |chunk| chunk.at(index)) {
            0 => k,
            at => {
                self.split(k, at);
                k + 1
            }
        }
    }

    /// Make a chunk of its own of chunk `k`'s rows from the `at`th.
    fn split(&mut self, k: usize, at: usize) {
        let chunk = &mut self.chunks[k];
        let mut rows = chunk.rows.split_off(at);
        chunk.add_up();
        let first = rows[0].0;
        rows.iter_mut().for_each(|(at, _)| *at -= first);
        let next = Chunk::new(chunk.start + first, rows);
        self.chunks.insert(k + 1, next);
        self.changed(k);
    }

    /// Join what an edit left small around where chunk `k` starts.
    fn tidy(&mut self, k: usize) {
        self.join(k + 1);
        self.join(k);
        self.join(k.saturating_sub(1));
    }

    /// Make one of chunk `k` and the one before, if there is room.
    fn join(&mut self, k: usize) {
        if k == 0 || k >= self.chunks.len() {
            return;
        }
        if self.chunks[k - 1].rows.len() + self.chunks[k].rows.len() > CHUNK {
            return;
        }
        let next = self.chunks.remove(k);
        let chunk = &mut self.chunks[k - 1];
        let by = next.start - chunk.start;
        chunk
            .rows
            .extend(next.rows.into_iter().map(|(at, h)| (at + by, h)));
        chunk.add_up();
        self.changed(k - 1);
    }
}

/// From rows in order.
impl FromIterator<(u32, f32)> for MeasuredHeights {
    fn from_iter<I: IntoIterator<Item = (u32, f32)>>(rows: I) -> Self {
        let mut heights = Self::default();
        rows.into_iter().for_each(|(i, h)| heights.set(i, h));
        heights
    }
}

#[cfg(test)]
mod tests {
    use super::super::keys::tests::Rng;
    use super::*;

    impl MeasuredHeights {
        fn check(&self, rows: &[Option<f32>], whole: bool) {
            let expected: Vec<(u32, f32)> = (0..)
                .zip(rows)
                .filter_map(|(i, h)| h.map(|h| (i, h)))
                .collect();
            assert_eq!(self.iter().collect::<Vec<_>>(), expected);
            let mut sum = Sum::default();
            for (i, height) in (0..).zip(rows) {
                let got = self.before(i);
                assert_eq!(got.count, sum.count, "before {i}");
                assert!((got.height - sum.height).abs() < 0.001, "before {i}");
                assert!(!whole || got == sum, "before {i}");
                assert_eq!(self.get(i), *height);
                if let Some(h) = height {
                    sum.count += 1;
                    sum.height += f64::from(*h);
                }
            }
            assert_eq!(self.before(u32::MAX).count, sum.count);
            for pair in self.chunks.windows(2) {
                assert!(pair[0].last() < pair[1].start);
                assert!(pair[0].rows.len() + pair[1].rows.len() > CHUNK);
            }
            assert!(self.chunks.iter().all(|c| c.rows[0].0 == 0));
            assert!(self.chunks.iter().all(|c| c.rows.len() <= CHUNK));
        }
    }

    /// Against a list of every row, through every kind of edit.
    #[test]
    fn random_edits_agree_with_a_list_of_every_row() {
        for seed in 0..40 {
            let mut rng = Rng::new(seed);
            let whole = seed % 2 == 0;
            let mut rows: Vec<Option<f32>> = vec![None; 3_000];
            let mut heights = MeasuredHeights::default();
            for _ in 0..60 {
                let n = rows.len() as u32;
                let mut below = |n: u32| rng.below(n as usize) as u32;
                let at = below(n + 1);
                let count = below(700).min(n - at);
                let down = below(2) == 0;
                match below(6) {
                    0 | 1 => {
                        for i in 0..count {
                            let i = at + if down { count - 1 - i } else { i };
                            let h = 20.0 + below(60) as f32;
                            let h = if whole { h } else { h + 0.1 };
                            heights.set(i, h);
                            rows[i as usize] = Some(h);
                        }
                    }
                    2 => {
                        for _ in 0..count.min(200) {
                            let i = below(n);
                            heights.remove(i);
                            rows[i as usize] = None;
                        }
                    }
                    3 => {
                        let inserted = below(500);
                        heights.splice(at, count, inserted);
                        let new = std::iter::repeat_n(None, inserted as usize);
                        rows.splice(at as usize..(at + count) as usize, new);
                    }
                    4 => {
                        let to = below(n - count + 1);
                        heights.move_rows(at, count, to);
                        let range = at as usize..(at + count) as usize;
                        let moved: Vec<_> = rows.drain(range).collect();
                        rows.splice(to as usize..to as usize, moved);
                    }
                    _ => {
                        heights.retain(|h| h < 78.0);
                        rows.iter_mut().for_each(|h| *h = h.filter(|h| *h < 78.0));
                    }
                }
                heights.check(&rows, whole);
            }
        }
    }

    /// A sum by chunks rounds once for each chunk, one over every row at each
    /// row: this far apart the two may be, and the first is the nearer one.
    #[test]
    fn a_million_rows_add_up_nearer_than_one_by_one() {
        let height = |i: u32| {
            if i < 800_000 {
                1_500.0
            } else {
                1.0_f32.next_up()
            }
        };
        let chunks = (0..1_000_000 / 125).map(|k| {
            let rows = (0..125).map(|at| (at, height(k * 125 + at))).collect();
            Chunk::new(k * 125, rows)
        });
        let heights = MeasuredHeights {
            chunks: chunks.collect(),
            ..Default::default()
        };
        let end = heights.before(1_000_000);
        assert_eq!(end.count, 1_000_000);
        let exact = 1_200_200_000.0 + 200_000.0 * f64::from(f32::EPSILON);
        let off = (end.height - exact).abs();
        assert!(
            off < 0.000_25,
            "{off} off, in {} chunks",
            heights.chunks.len()
        );
        let running: f64 = (0..1_000_000).map(|i| f64::from(height(i))).sum();
        assert!((0.02..0.024).contains(&(exact - running)), "{running}");
    }

    /// Rows measured in order leave full chunks, whichever way.
    #[test]
    fn rows_measured_in_order_fill_their_chunks() {
        let up: MeasuredHeights = (0..12_800).map(|i| (i, 20.0)).collect();
        let down: MeasuredHeights = (0..12_800).rev().map(|i| (i, 20.0)).collect();
        // The end was seen before the rest, as after a jump there and back.
        let rows = (20_000..20_100).chain(0..12_700);
        let mut back = MeasuredHeights::default();
        rows.for_each(|i| back.set(i, 20.0));
        for heights in [up, down, back] {
            assert_eq!(heights.iter().count(), 12_800);
            assert!(heights.chunks.len() <= 101, "{}", heights.chunks.len());
        }
    }
}
