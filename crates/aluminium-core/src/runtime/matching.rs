//! Which old child each view of a rebuilt list takes over.
//!
//! The rule is that what the app did not change keeps its widget. A list of
//! siblings is matched in three passes, each over what the one before left:
//!
//! 1. **Key.** The app's own ([`View::key`](crate::view::View::key)), the
//!    ops client's node a view stands for, or the name a component gives one
//!    of its parts. A key matches an equal key and nothing else. Of equal
//!    keys in one list the first matches the first, and so on.
//! 2. **Name.** Without a key: a form row's label, a section's title, among
//!    the rows of that kind. Only where as many on each side have it, the
//!    first for the first.
//! 3. **Order.** The rest, between the neighbours that did match, and only
//!    with a child of the same kind.
//!
//! A list can be the cells of several rows (a form is one grid), so a child
//! has a path ([`Place`]): its rows are matched first, then the cells of the
//! rows that did. A key or name counts among the siblings of its own list
//! only. The client's nodes are the exception: they are unique, and may move
//! between the rows of one grid.

use super::tree::NodeId;
use crate::steps;
use crate::view::{Place, ViewKey, ViewShape as Shape};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

/// A child of the list, old or new.
pub(super) struct Item {
    pub place: Option<Rc<Place>>,
    /// The client's node it stands for.
    pub client: Option<NodeId>,
    pub shape: Shape,
}

impl Item {
    /// The client's node, also of a view that only wraps one.
    fn client(&self) -> Option<NodeId> {
        self.client
            .or_else(|| self.place.as_ref()?.key.as_ref()?.client_id())
    }
}

/// For each of `new`, the index of the child of `old` it takes over. Each
/// is taken once.
pub(super) fn claims(old: &[&Item], new: &[&Item]) -> Vec<Option<usize>> {
    let mut claims = vec![None; new.len()];
    // The client's nodes, wherever they are: they are unique.
    let mut clients: HashMap<NodeId, VecDeque<usize>> = HashMap::new();
    for (i, item) in old.iter().enumerate() {
        if let Some(id) = item.client() {
            clients.entry(id).or_default().push_back(i);
        }
    }
    for (claim, item) in claims.iter_mut().zip(new) {
        if let Some(id) = item.client() {
            *claim = clients.get_mut(&id).and_then(VecDeque::pop_front);
        }
    }
    let rest = |items: &[&Item]| -> Vec<usize> {
        let others = items.iter().enumerate();
        let others = others.filter(|(_, item)| item.client().is_none());
        others.map(|(i, _)| i).collect()
    };
    let (olds, news) = (rest(old), rest(new));
    if old.iter().chain(new).all(|item| item.place.is_none()) {
        // An app's plain list, or a composite's own header and divider.
        align(&olds, &news, |o, n| fit(old[o].shape, new[n].shape))
            .into_iter()
            .for_each(|(o, n)| claims[n] = Some(o));
        return claims;
    }
    if by_keys_alone(old, new, &mut claims) {
        return claims;
    }
    level(
        &Side::new(old),
        &Side::new(new),
        &olds,
        &news,
        0,
        &mut claims,
    );
    claims
}

/// One of the two lists, with the path of each child.
struct Side<'a> {
    items: &'a [&'a Item],
    steps: Vec<Vec<&'a Rc<Place>>>,
}

impl<'a> Side<'a> {
    fn new(items: &'a [&'a Item]) -> Self {
        let steps = items
            .iter()
            .map(|item| item.place.as_ref().map(Place::steps).unwrap_or_default())
            .collect();
        Self { items, steps }
    }

    /// The siblings that `indices` are at `depth`: the children themselves,
    /// and the rows of those that are deeper.
    fn units(&self, indices: &[usize], depth: usize) -> Vec<Unit<'a>> {
        let mut units: Vec<Unit<'a>> = Vec::new();
        for &index in indices {
            let steps = &self.steps[index];
            let place = steps.get(depth).copied();
            let row = steps.len() > depth + 1;
            let same = |unit: &&mut Unit<'a>| match (unit.place, place) {
                (Some(one), Some(other)) => row && unit.row && Rc::ptr_eq(one, other),
                _ => false,
            };
            match units.last_mut().filter(same) {
                Some(unit) => unit.items.push(index),
                None => units.push(Unit {
                    place,
                    row,
                    items: vec![index],
                }),
            }
        }
        units
    }
}

/// One of a list of siblings: a child, or a row of several.
struct Unit<'a> {
    place: Option<&'a Rc<Place>>,
    row: bool,
    items: Vec<usize>,
}

impl<'a> Unit<'a> {
    fn key(&self) -> Option<&'a ViewKey> {
        self.place?.key.as_ref()
    }

    /// What it goes by without a key.
    fn name(&self) -> Option<(Option<&'static str>, &'a str)> {
        let place = self.place?;
        let name = place.name.as_deref().filter(|_| place.key.is_none())?;
        Some((place.kind, name))
    }

    /// Which of a component's rows it is.
    fn kind(&self) -> Option<&'static str> {
        self.place?.kind
    }
}

/// Match the siblings that `olds` and `news` are at `depth`, and what is in
/// the rows that match.
fn level(
    old: &Side<'_>,
    new: &Side<'_>,
    olds: &[usize],
    news: &[usize],
    depth: usize,
    claims: &mut [Option<usize>],
) {
    let (from, to) = (old.units(olds, depth), new.units(news, depth));
    let mut pairs = Pairs {
        old: vec![false; from.len()],
        new: vec![None; to.len()],
    };
    by_key(&from, &to, &mut pairs);
    by_name(&from, &to, &mut pairs);
    let fits = |o: usize, n: usize| {
        let (o, n) = (&from[o], &to[n]);
        if o.row != n.row || o.kind() != n.kind() {
            return None;
        }
        if o.kind().is_some() {
            // A component's row is one whatever cells it has now (the last
            // of a form has no separator).
            steps::count(1);
            return Some(Match::Kept);
        }
        if o.items.len() != n.items.len() {
            return None;
        }
        // A row is worth what the most in it is.
        let mut cells = o.items.iter().zip(&n.items);
        cells.try_fold(Match::Plain, |row, (o, n)| {
            let cell = fit(old.items[*o].shape, new.items[*n].shape)?;
            Some(row.max(cell))
        })
    };
    by_order(&from, &to, &mut pairs, fits);
    for (unit, found) in to.iter().zip(&pairs.new) {
        let Some(before) = found.map(|found| &from[found]) else {
            continue;
        };
        if before.kind() != unit.kind() {
            continue;
        }
        match (before.row, unit.row) {
            (true, true) => level(old, new, &before.items, &unit.items, depth + 1, claims),
            (false, false) => {
                let (o, n) = (before.items[0], unit.items[0]);
                if fit(old.items[o].shape, new.items[n].shape).is_some() {
                    claims[n] = Some(o);
                }
            }
            _ => {}
        }
    }
}

/// Which siblings are matched so far.
struct Pairs {
    old: Vec<bool>,
    new: Vec<Option<usize>>,
}

impl Pairs {
    fn add(&mut self, old: usize, new: usize) {
        self.old[old] = true;
        self.new[new] = Some(old);
    }
}

/// Match two lists all of whose items have a key of the app's and are in no
/// row (a keyed list): what [`level`] would find, without what it needs for
/// the others. `false` where they are not.
fn by_keys_alone(old: &[&Item], new: &[&Item], claims: &mut [Option<usize>]) -> bool {
    let alone = |item: &&Item| {
        let place = item.place.as_ref();
        item.client().is_none() && place.is_some_and(|p| p.above.is_none() && p.key.is_some())
    };
    if !old.iter().chain(new).all(alone) {
        return false;
    }
    let kind = |item: &Item| item.place.as_ref().and_then(|place| place.kind);
    fn key<'a>(item: &&'a Item) -> Option<&'a ViewKey> {
        item.place.as_ref()?.key.as_ref()
    }
    pair_keys(old.iter().map(key), new.iter().map(key), |o, n| {
        if kind(old[o]) == kind(new[n]) && fit(old[o].shape, new[n].shape).is_some() {
            claims[n] = Some(o);
        }
    });
    true
}

fn by_key(from: &[Unit<'_>], to: &[Unit<'_>], pairs: &mut Pairs) {
    let (from, to) = (from.iter().map(Unit::key), to.iter().map(Unit::key));
    pair_keys(from, to, |old, new| pairs.add(old, new));
}

/// Pair each key of `to` with an equal one of `from`: of several the first
/// with the first, the second with the second.
fn pair_keys<'a>(
    from: impl DoubleEndedIterator<Item = Option<&'a ViewKey>> + ExactSizeIterator,
    to: impl ExactSizeIterator<Item = Option<&'a ViewKey>>,
    mut add: impl FnMut(usize, usize),
) {
    /// The first of `from` that is left, and whether `to` had the key.
    type Left = (Option<usize>, bool);
    let mut keys: HashMap<&ViewKey, Left> = HashMap::with_capacity(from.len());
    // The next with the same key.
    let mut after: Vec<Option<usize>> = vec![None; from.len()];
    for (i, key) in from.enumerate().rev() {
        if let Some(key) = key {
            let left = keys.entry(key).or_default();
            after[i] = left.0.replace(i);
        }
    }
    for (i, key) in to.enumerate() {
        let Some(key) = key else {
            continue;
        };
        let (left, seen) = keys.entry(key).or_default();
        if std::mem::replace(seen, true) {
            warn_twice(key);
        }
        if let Some(found) = *left {
            *left = after[found];
            add(found, i);
        }
    }
}

fn by_name(from: &[Unit<'_>], to: &[Unit<'_>], pairs: &mut Pairs) {
    fn names<'a>(units: &[Unit<'a>]) -> HashMap<(Option<&'static str>, &'a str), Vec<usize>> {
        let mut names: HashMap<_, Vec<_>> = HashMap::new();
        for (i, unit) in units.iter().enumerate() {
            steps::count(1);
            if let Some(name) = unit.name() {
                names.entry(name).or_default().push(i);
            }
        }
        names
    }
    let from = names(from);
    for (name, new) in names(to) {
        if let Some(old) = from.get(&name).filter(|old| old.len() == new.len()) {
            for (old, new) in old.iter().zip(new) {
                pairs.add(*old, new);
            }
        }
    }
}

fn by_order(
    from: &[Unit<'_>],
    to: &[Unit<'_>],
    pairs: &mut Pairs,
    fits: impl Fn(usize, usize) -> Fit,
) {
    // What is between two neighbours that matched stayed where it was, so it
    // is compared with what was between, or beside, them before.
    let matched = pairs.new.clone();
    let taken = pairs.old.clone();
    let mut start = 0;
    while start < to.len() {
        if matched[start].is_some() {
            start += 1;
            continue;
        }
        let end = (start..to.len())
            .find(|i| {
                steps::count(1);
                matched[*i].is_some()
            })
            .unwrap_or(to.len());
        let left = start.checked_sub(1).and_then(|i| matched[i]);
        let right = matched.get(end).copied().flatten();
        let after = left.map_or(0, |left| left + 1);
        let free = |i: &usize| {
            steps::count(1);
            !taken[*i]
        };
        let mut old: Vec<usize> = (after..from.len()).take_while(free).collect();
        if let (true, Some(right)) = (old.is_empty(), right) {
            old = (0..right).rev().take_while(free).collect();
            old.reverse();
        }
        old.retain(|i| !pairs.old[*i] && from[*i].key().is_none());
        let new: Vec<usize> = (start..end).filter(|i| to[*i].key().is_none()).collect();
        let found = align(&old, &new, &fits);
        // A row that changed its cells is still the row between its
        // neighbours.
        let mut gap = (0, 0);
        let ends = found.iter().copied().chain([(usize::MAX, usize::MAX)]);
        for (o, n) in ends {
            // The pairs are in order: each is behind the one before.
            let end = |list: &[usize], from: usize, pair: usize| {
                let before = |i: &&usize| {
                    steps::count(1);
                    **i != pair
                };
                from + list[from..].iter().take_while(before).count()
            };
            let (o_end, n_end) = (end(&old, gap.0, o), end(&new, gap.1, n));
            let rows = old[gap.0..o_end].iter().filter(|i| from[**i].row);
            let others = new[gap.1..n_end].iter().filter(|i| to[**i].row);
            let same = |(o, n): &(&usize, &usize)| from[**o].kind() == to[**n].kind();
            for (o, n) in rows.zip(others).filter(same) {
                pairs.add(*o, *n);
            }
            gap = (o_end + 1, n_end + 1);
        }
        for (o, n) in found {
            pairs.add(o, n);
        }
        start = end;
    }
    // What has neither key nor name is told by its order alone, wherever the
    // others went. One that has a name is not: a field that left and another
    // that came elsewhere are two fields.
    let nameless = |unit: &Unit<'_>| unit.key().is_none() && unit.name().is_none();
    let old: Vec<usize> = (0..from.len())
        .filter(|i| !pairs.old[*i] && nameless(&from[*i]))
        .collect();
    let new: Vec<usize> = (0..to.len())
        .filter(|i| pairs.new[*i].is_none() && nameless(&to[*i]))
        .collect();
    for (o, n) in align(&old, &new, &fits) {
        pairs.add(o, n);
    }
}

/// The most comparisons [`align`] makes for the changed middle of a list.
const MOST_COMPARED: usize = 1 << 16;

/// What two siblings have in common: `None` if one cannot take over the
/// other's widget.
type Fit = Option<Match>;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Match {
    /// The same, but nothing would be lost with it (a text, a line).
    Plain,
    /// It is not known before it is built.
    Perhaps,
    /// The same, and there is something of the user's in it, or may be: a
    /// field, a scroll view, a box around one.
    Kept,
}

/// How `new` fits the mounted child `old`.
fn fit(old: Shape, new: Shape) -> Fit {
    steps::count(1);
    if !new.fits(old) {
        return None;
    }
    Some(match new {
        Shape::Unknown => Match::Perhaps,
        _ if old.is_plain() => Match::Plain,
        _ => Match::Kept,
    })
}

/// The most of `old` and `new` that pair up in order, `fits` telling which
/// may: first of what the user may have something in, then of the rest.
fn align(old: &[usize], new: &[usize], fits: impl Fn(usize, usize) -> Fit) -> Vec<(usize, usize)> {
    let may = |(o, n): &(&usize, &usize)| fits(**o, **n).is_some();
    let pair = |(o, n): (&usize, &usize)| (*o, *n);
    if old.len() == new.len() && old.iter().zip(new).all(|both| may(&both)) {
        return old.iter().zip(new).map(pair).collect();
    }
    // What both lists begin and end with needs no search.
    let sure = |(o, n): &(&usize, &usize)| fits(**o, **n).is_some_and(|fit| fit != Match::Perhaps);
    let mut pairs: Vec<_> = old.iter().zip(new).take_while(sure).map(pair).collect();
    let (old, new) = (&old[pairs.len()..], &new[pairs.len()..]);
    let ends = old.iter().rev().zip(new.iter().rev());
    let ends: Vec<_> = ends.take_while(sure).map(pair).collect();
    let (old, new) = (
        &old[..old.len() - ends.len()],
        &new[..new.len() - ends.len()],
    );
    if old.len().saturating_mul(new.len()) > MOST_COMPARED {
        // Too many to search: what is in the same place from either end.
        let start = old.iter().zip(new).take_while(may).count();
        pairs.extend(old.iter().zip(new).take(start).map(pair));
        let (old, new) = (&old[start..], &new[start..]);
        let end = old.iter().rev().zip(new.iter().rev());
        let mut end: Vec<_> = end.filter(may).map(pair).collect();
        end.reverse();
        pairs.extend(end);
    } else if !old.is_empty() && !new.is_empty() {
        pairs.extend(best(old, new, fits));
    }
    pairs.extend(ends.into_iter().rev());
    pairs
}

/// The common subsequence of `old` and `new` with the most
/// [`Match::Kept`], and of those the longest.
fn best(old: &[usize], new: &[usize], fits: impl Fn(usize, usize) -> Fit) -> Vec<(usize, usize)> {
    // More than all the plain ones there can be.
    let kept = old.len().min(new.len()) as u32 + 1;
    let worth = |o: usize, n: usize| match fits(old[o], new[n]) {
        None => None,
        Some(Match::Kept) => Some(kept),
        Some(Match::Plain | Match::Perhaps) => Some(1),
    };
    // `most[o][n]` is what `old[o]` and `new[n]` on are worth together.
    let width = new.len() + 1;
    let mut most = vec![0_u32; (old.len() + 1) * width];
    for o in (0..old.len()).rev() {
        for n in (0..new.len()).rev() {
            let apart = most[(o + 1) * width + n].max(most[o * width + n + 1]);
            let both = worth(o, n).map_or(0, |worth| worth + most[(o + 1) * width + n + 1]);
            most[o * width + n] = apart.max(both);
        }
    }
    let mut pairs = Vec::new();
    let (mut o, mut n) = (0, 0);
    while o < old.len() && n < new.len() {
        let here = most[o * width + n];
        let after = most[(o + 1) * width + n + 1];
        if worth(o, n).is_some_and(|worth| worth + after == here) {
            pairs.push((old[o], new[n]));
            (o, n) = (o + 1, n + 1);
        } else if most[(o + 1) * width + n] == here {
            o += 1;
        } else {
            n += 1;
        }
    }
    pairs
}

/// Say once, in a debug build, that a list has a key twice.
fn warn_twice(key: &ViewKey) {
    if !cfg!(debug_assertions) || !key.is_the_apps() || key.is_a_rows() {
        return;
    }
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        eprintln!(
            "aluminium: the key {key} is on two views of one list, so they are told apart by \
             their order alone. A key must be unique among its siblings."
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::ElementKind;
    use Shape::Element;

    const TEXT: Shape = Element(ElementKind::Label);
    const INPUT: Shape = Element(ElementKind::TextInput);
    const BUTTON: Shape = Element(ElementKind::Button);

    fn claims(old: &[Item], new: &[Item]) -> Vec<Option<usize>> {
        let (old, new): (Vec<_>, Vec<_>) = (old.iter().collect(), new.iter().collect());
        super::claims(&old, &new)
    }

    fn plain(shape: Shape) -> Item {
        Item {
            place: None,
            client: None,
            shape,
        }
    }

    fn keyed(key: &str, shape: Shape) -> Item {
        Item {
            place: Some(Place::new(None, Some(key.into()), None)),
            ..plain(shape)
        }
    }

    fn client(id: u64) -> Item {
        Item {
            client: Some(NodeId(id)),
            ..plain(Shape::Unknown)
        }
    }

    /// The label and the input of a form row for each of `rows`: its key and
    /// its name.
    fn rows(rows: &[(Option<&str>, &str)]) -> Vec<Item> {
        let section = Place::new(None, None, None);
        let mut items = Vec::new();
        for (key, name) in rows {
            let name = Some(("field", *name));
            let row = Place::new(Some(&section), key.map(Into::into), name);
            for (part, shape) in [("label", TEXT), ("line", INPUT)] {
                items.push(Item {
                    place: Some(Place::part(&row, part)),
                    ..plain(shape)
                });
            }
        }
        items
    }

    fn named(names: &[&str]) -> Vec<Item> {
        rows(&names.iter().map(|name| (None, *name)).collect::<Vec<_>>())
    }

    /// The old row of each new row of two cells, which stay together.
    fn matched(old: &[Item], new: &[Item]) -> Vec<Option<usize>> {
        let found = claims(old, new);
        let rows = found.chunks(2).map(|cells| {
            let row = cells[0].map(|label| label / 2);
            assert_eq!(cells[1], row.map(|row| row * 2 + 1), "{found:?}");
            row
        });
        rows.collect()
    }

    #[test]
    fn a_plain_list_keeps_what_is_around_a_change() {
        let old = [plain(TEXT), plain(INPUT), plain(BUTTON)];
        // One more in front, one less, and another kind in the middle.
        let more = [plain(TEXT), plain(TEXT), plain(INPUT), plain(BUTTON)];
        assert_eq!(claims(&old, &more), [Some(0), None, Some(1), Some(2)]);
        let less = [plain(INPUT), plain(BUTTON)];
        assert_eq!(claims(&old, &less), [Some(1), Some(2)]);
        let other = [plain(TEXT), plain(BUTTON), plain(BUTTON)];
        assert_eq!(claims(&old, &other), [Some(0), None, Some(2)]);
        // Changes at both ends: of the text and the input, which passed each
        // other, the input stays.
        let ends = [plain(INPUT), plain(TEXT), plain(TEXT)];
        assert_eq!(claims(&old, &ends), [Some(1), None, None]);
        // So does one behind something that is not known yet.
        let unknown = [plain(Shape::Unknown), plain(INPUT), plain(BUTTON)];
        assert_eq!(claims(&old[1..], &unknown), [None, Some(0), Some(1)]);
    }

    #[test]
    fn what_a_list_begins_with_stays_when_more_of_the_same_follows() {
        let old = [plain(TEXT), plain(INPUT)];
        let twice = [plain(TEXT), plain(INPUT), plain(TEXT), plain(INPUT)];
        assert_eq!(claims(&old, &twice), [Some(0), Some(1), None, None]);
    }

    #[test]
    fn a_key_matches_only_an_equal_key() {
        let old = [keyed("a", INPUT), keyed("b", INPUT), plain(INPUT)];
        let new = [
            plain(INPUT),
            keyed("b", INPUT),
            keyed("c", INPUT),
            keyed("a", INPUT),
        ];
        assert_eq!(claims(&old, &new), [Some(2), Some(1), None, Some(0)]);
        // Nor does it keep a widget of another kind.
        assert_eq!(claims(&old, &[keyed("a", TEXT)]), [None]);
    }

    #[test]
    fn a_key_twice_goes_by_order_among_its_own() {
        let old = [keyed("a", INPUT), keyed("a", INPUT), keyed("b", INPUT)];
        let new = [
            keyed("b", INPUT),
            keyed("a", INPUT),
            keyed("a", INPUT),
            keyed("a", INPUT),
        ];
        assert_eq!(claims(&old, &new), [Some(2), Some(0), Some(1), None]);
    }

    #[test]
    fn a_name_stands_in_for_a_key() {
        let old = named(&["Name", "Email"]);
        let new = named(&["Phone", "Email", "Name"]);
        assert_eq!(matched(&old, &new), [None, Some(1), Some(0)]);
        // Two of one name are the first and the second of it.
        let old = named(&["A", "Address", "Address", "B"]);
        let new = named(&["New", "A", "Address", "Address", "B"]);
        let kept = [None, Some(0), Some(1), Some(2), Some(3)];
        assert_eq!(matched(&old, &new), kept);
        let new = named(&["New", "Address", "Address"]);
        assert_eq!(matched(&old[2..6], &new), [None, Some(0), Some(1)]);
    }

    #[test]
    fn a_name_that_changed_goes_by_order_between_its_neighbours() {
        let old = named(&["Name", "Items (3)", "Email"]);
        let new = named(&["Name", "Items (4)", "Email"]);
        assert_eq!(matched(&old, &new), [Some(0), Some(1), Some(2)]);
        // A change of language: every name.
        let new = named(&["Nom", "Articles (4)", "Courriel"]);
        assert_eq!(matched(&old, &new), [Some(0), Some(1), Some(2)]);
    }

    #[test]
    fn a_field_that_left_is_not_one_that_came_elsewhere() {
        let old = named(&["Name", "Email"]);
        let new = named(&["Email", "Phone"]);
        assert_eq!(matched(&old, &new), [Some(1), None]);
    }

    #[test]
    fn names_that_swap_take_their_rows_along_and_a_key_settles_it() {
        let old = named(&["From", "To"]);
        assert_eq!(matched(&old, &named(&["To", "From"])), [Some(1), Some(0)]);
        let old = rows(&[(Some("1"), "From"), (Some("2"), "To")]);
        let new = rows(&[(Some("1"), "To"), (Some("2"), "From")]);
        assert_eq!(matched(&old, &new), [Some(0), Some(1)]);
    }

    #[test]
    fn a_key_never_matches_in_another_list() {
        let two = |first: &'static str, second: &'static str| {
            let cell = |row: &Rc<Place>, key: &str| Item {
                place: Some(Place::new(Some(row), Some(key.into()), None)),
                ..plain(INPUT)
            };
            let (one, two) = (
                Place::new(None, Some("one".into()), None),
                Place::new(None, Some("two".into()), None),
            );
            vec![cell(&one, first), cell(&two, second)]
        };
        assert_eq!(claims(&two("a", "b"), &two("b", "a")), [None, None]);
        assert_eq!(claims(&two("a", "b"), &two("a", "b")), [Some(0), Some(1)]);
    }

    #[test]
    fn a_clients_node_is_found_in_any_row() {
        let old = [client(1), plain(TEXT), client(2)];
        let new = [client(2), client(3), plain(TEXT), client(1)];
        assert_eq!(claims(&old, &new), [Some(2), None, Some(1), Some(0)]);
    }

    #[test]
    fn a_row_with_another_cell_is_still_that_row() {
        let old = named(&["", "", ""]);
        let mut new = named(&["", "", ""]);
        let row = new[3].place.as_ref().unwrap().above.clone().unwrap();
        new.insert(
            4,
            Item {
                place: Some(Place::part(&row, "below")),
                ..plain(TEXT)
            },
        );
        let all = [Some(0), Some(1), Some(2), Some(3), None, Some(4), Some(5)];
        assert_eq!(claims(&old, &new), all);
    }

    /// What `claims` looks at goes up with the list, not with its square.
    #[test]
    fn a_long_list_is_matched_in_one_go() {
        const FEW: usize = 1_000;
        const MANY: usize = 4 * FEW;
        fn cells(names: &[String]) -> Vec<Item> {
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            named(&names)
        }
        let unnamed = |n: usize| cells(&vec![String::new(); n]);
        let labelled = |n: usize| cells(&(0..n).map(|i| format!("row {i}")).collect::<Vec<_>>());
        let keys = |n: usize, order: fn(usize, usize) -> usize| -> Vec<Item> {
            let key = |i| keyed(&order(i, n).to_string(), INPUT);
            (0..n).map(key).collect()
        };
        // Keys at the ends that change places around a long run without.
        let ends = |n: usize, order: [&str; 3]| {
            let mut items = vec![keyed(order[0], INPUT)];
            if order[1] == "b" {
                items.push(keyed("b", INPUT));
            }
            items.extend((0..n).map(|_| plain(INPUT)));
            items.push(keyed("c", INPUT));
            if order[2] == "b" {
                items.push(keyed("b", INPUT));
            }
            items
        };
        type Lists<'a> = Box<dyn Fn(usize) -> (Vec<Item>, Vec<Item>) + 'a>;
        let cases: Vec<(&str, Lists)> = vec![
            ("the same rows", Box::new(|n| (unnamed(n), unnamed(n)))),
            ("one row more", Box::new(|n| (unnamed(n), unnamed(n + 1)))),
            ("labels", Box::new(|n| (labelled(n), labelled(n + 1)))),
            ("other labels", Box::new(|n| (labelled(n), unnamed(n)))),
            (
                "keys the other way round",
                Box::new(|n| (keys(n, |i, _| i), keys(n, |i, n| n - 1 - i))),
            ),
            (
                "a run between keys that moved",
                Box::new(|n| (ends(n, ["a", "b", ""]), ends(n, ["a", "", "b"]))),
            ),
            (
                "a run before the key after it",
                Box::new(|n| (ends(n, ["a", "", "b"]), ends(n, ["a", "b", ""]))),
            ),
        ];
        for (what, lists) in cases {
            let count = |n| {
                let (old, new) = lists(n);
                steps::of(|| drop(claims(&old, &new)))
            };
            let (few, many) = (count(FEW), count(MANY));
            assert!(few >= FEW, "{what}: {few} steps are not all of them");
            assert!(many <= 5 * few, "{what}: {few} steps, then {many}");
        }
    }

    #[test]
    fn a_name_counts_among_its_kind() {
        let row = |kind, shape| {
            let place = Place::new(None, None, Some((kind, "Address")));
            Item {
                place: Some(place),
                ..plain(shape)
            }
        };
        let old = [row("section", BUTTON), row("field", INPUT)];
        let new = [row("field", INPUT), row("section", BUTTON)];
        assert_eq!(claims(&old, &new), [Some(1), Some(0)]);
    }

    #[test]
    fn a_long_list_that_changed_throughout_pairs_in_place() {
        let long =
            |shapes: [Shape; 2]| -> Vec<Item> { (0..600).map(|i| plain(shapes[i % 2])).collect() };
        let found = claims(&long([TEXT, INPUT]), &long([BUTTON, INPUT]));
        let kept = found.iter().filter(|found| found.is_some()).count();
        assert_eq!(kept, 300);
    }
}
