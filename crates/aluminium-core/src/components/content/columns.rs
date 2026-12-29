//! How a table's columns share its width (`WAVE6.md` §9.2): the flexible
//! ones take what the others leave, and a width the user gave a column
//! stays.

/// One column, as the theme, its title and its rows have it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Column {
    pub min: f32,
    /// Its ideal width, or the width it has whatever the others do.
    pub width: f32,
    pub max: Option<f32>,
    /// Takes part of the width left over.
    pub flexible: bool,
}

impl Column {
    /// `width` within the column's bounds; the least wins over the most.
    pub fn bounded(min: f32, width: f32, max: Option<f32>) -> f32 {
        max.map_or(width, |max| width.min(max)).max(min)
    }
}

/// The widths of a table's columns while it is shown. Columns are in their
/// declared order throughout.
#[derive(Debug, Default)]
pub(super) struct Widths {
    /// The user's (or the app's) widths the state below is for.
    layout: Vec<(String, f32)>,
    /// What the user's last resize left: the widths then, and the table's.
    /// Only a change of the table's width is shared from there, so no
    /// column but the ones that made room moves with the pointer.
    held: Option<(Vec<f32>, f32)>,
    room: f32,
    shown: Vec<f32>,
}

impl Widths {
    /// The columns' widths in a table with `room` for them (0 while it is
    /// not laid out: their own), `layout` being the widths set by hand.
    pub fn in_room(&mut self, columns: &[Column], layout: &[(String, f32)], room: f32) -> Vec<f32> {
        if self.layout != layout {
            // The app's change, not the user's resize: from the start.
            self.layout = layout.to_vec();
            self.held = None;
        }
        let own = |c: &Column| c.width;
        let (mut widths, extra) = match &self.held {
            Some((held, at)) if held.len() == columns.len() => {
                // A column that fits its content has grown since: that is
                // room the others do not have.
                let widths: Vec<f32> = held
                    .iter()
                    .zip(columns)
                    .map(|(h, c)| if c.flexible { *h } else { c.width.max(*h) })
                    .collect();
                let total: f32 = held.iter().sum();
                let grown = widths.iter().sum::<f32>() - total;
                let now = room - grown;
                // Room the user left free, or columns pushed out, stay so.
                let (least, most) = (total.min(*at), total.max(*at));
                (widths, now - now.clamp(least, most))
            }
            _ => {
                let widths: Vec<f32> = columns.iter().map(own).collect();
                let extra = room - widths.iter().sum::<f32>();
                (widths, extra)
            }
        };
        if room > 0.0 {
            share(&mut widths, columns, extra, |_| true);
        }
        self.room = room;
        self.shown = widths.clone();
        widths
    }

    /// The user made column `at` `width` wide; `layout` says so from now
    /// on, and `order` is the columns on screen. The flexible columns after
    /// it take or give the difference; those before it stay where they are
    /// unless the last column would end up outside the table.
    pub fn resized(
        &mut self,
        columns: &[Column],
        order: &[usize],
        at: usize,
        width: f32,
        layout: &[(String, f32)],
    ) {
        let mut widths = match self.shown.len() == columns.len() {
            true => self.shown.clone(),
            false => columns.iter().map(|c| c.width).collect(),
        };
        widths[at] = width;
        if self.room > 0.0 {
            let place = |i: usize| order.iter().position(|o| *o == i);
            let after = |i: usize| place(i) > place(at);
            let left = self.room - widths.iter().sum::<f32>();
            share(&mut widths, columns, left, after);
            let over = self.room - widths.iter().sum::<f32>();
            if over < 0.0 {
                share(&mut widths, columns, over, |i| i != at);
            }
        }
        self.layout = layout.to_vec();
        self.held = Some((widths, self.room));
    }
}

/// Share `extra` (less than none: take it) among the flexible columns `among`
/// picks, within each one's bounds: whole points, then the fraction left to
/// the last of them that has room, so the columns end where they are to. What
/// none can take is left.
fn share(widths: &mut [f32], columns: &[Column], extra: f32, among: impl Fn(usize) -> bool) {
    let picks: Vec<usize> = (0..widths.len())
        .filter(|i| columns[*i].flexible && among(*i))
        .collect();
    let room = |i: usize, w: f32| match extra > 0.0 {
        true => columns[i].max.map_or(f32::INFINITY, |max| max - w),
        false => w - columns[i].min,
    };
    let mut left = extra.trunc();
    // Each round gives every column that still can its part, and settles at
    // least one of them or the whole of the rest.
    while left.abs() >= 1.0 {
        // Whole points each can take, leaving out who can take none.
        let able: Vec<(usize, f32)> = picks
            .iter()
            .map(|i| (*i, room(*i, widths[*i]).floor()))
            .filter(|(_, room)| *room >= 1.0)
            .collect();
        if able.is_empty() {
            break;
        }
        let part = (left.abs() / able.len() as f32).floor();
        // Fewer points than columns: one each, from the first.
        let part = part.max(1.0);
        for (i, room) in able {
            let points = part.min(room).min(left.abs());
            let points = points.copysign(left);
            widths[i] += points;
            left -= points;
            if left == 0.0 {
                break;
            }
        }
    }
    let mut rest = left + extra.fract();
    for i in picks.into_iter().rev() {
        let part = rest.abs().min(room(i, widths[i]).max(0.0)).copysign(rest);
        widths[i] += part;
        rest -= part;
    }
}
