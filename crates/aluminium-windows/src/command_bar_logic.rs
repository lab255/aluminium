//! The Fluent command bar's layout and keyboard order, as plain data: which
//! toolbar items show in the bar, where, and which go to its overflow menu.
//! The Win32 side (`win32/command_bar.rs`) measures the labels, paints the
//! result and routes input to it. None of this touches the `windows`
//! crate, so it is unit tested on every host.
//!
//! The bar follows WinUI 3's `CommandBar` with labels to the right of
//! their icons (`DefaultLabelPosition="Right"`), as Windows 11's own apps
//! (File Explorer, Photos) show it. All lengths are logical points.
//!
//! * **Zones.** Navigation items lead, then the primary commands
//!   (`ToolbarPlacement::Primary` leads the Windows command bar); principal
//!   items sit in the centre when there is room for them there; the search
//!   field and anything else placed `Search` trail, followed by the "…"
//!   overflow button when the overflow menu has anything in it. A
//!   `FlexibleSpace` among the leading items pushes the items after it
//!   towards the centre (or the trailing zone).
//! * **Looks.** A navigation button with an icon shows the icon alone; any
//!   other button with an icon shows the icon and its label; a button
//!   without one shows its label.
//! * **Overflow.** `Secondary` items always live in the overflow menu, as
//!   WinUI's secondary commands do. When the bar is too narrow, the search
//!   field first shrinks to its minimum, then collapses to a search button;
//!   then commands move into the overflow menu from the end, primary first,
//!   then principal, then navigation (WinUI's dynamic overflow). The menu
//!   lists the moved commands first, in bar order, then the secondary ones,
//!   with a separator between the two groups.
//! * **The focused search field goes last.** While the user types in a
//!   search field, the other fields collapse and the commands move first,
//!   and the field then shrinks below its minimum, to `SEARCH_KEPT_WIDTH`,
//!   beside the buttons that are left. If they do not fit even so, the bar
//!   is laid out as without a focused field: it collapses too.

// Off Windows only the unit tests use it.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use aluminium_core::protocol::{
    NativeToolbarItem, ToolbarItemId, ToolbarItemKind, ToolbarPlacement,
};

/// The bar's height: WinUI's command bar with labels to the right.
pub(crate) const BAR_HEIGHT: f32 = 48.0;
/// A button's height, centred in the bar.
pub(crate) const BUTTON_HEIGHT: f32 = 40.0;
/// An icon's side.
pub(crate) const ICON_SIZE: f32 = 16.0;
/// A button that shows its icon alone (and the "…" button) is square.
pub(crate) const ICON_BUTTON_WIDTH: f32 = 40.0;
/// The space either side of a labelled button's content.
pub(crate) const BUTTON_PADDING: f32 = 12.0;
/// Between an icon and its label.
pub(crate) const ICON_LABEL_GAP: f32 = 8.0;
/// Between two items.
pub(crate) const ITEM_GAP: f32 = 4.0;
/// Between the bar's edges and its first and last items.
pub(crate) const BAR_PADDING: f32 = 8.0;
/// A separator's slot: a one-point line with room either side.
pub(crate) const SEPARATOR_WIDTH: f32 = 9.0;
/// A separator line's height, centred.
pub(crate) const SEPARATOR_HEIGHT: f32 = 24.0;
/// The search field's preferred and least widths, and its height.
pub(crate) const SEARCH_WIDTH: f32 = 240.0;
pub(crate) const SEARCH_MIN_WIDTH: f32 = 160.0;
pub(crate) const SEARCH_HEIGHT: f32 = 32.0;
/// The least width of the field with the focus, which is the last to
/// collapse: room for its insets, its icon and a few letters.
pub(crate) const SEARCH_KEPT_WIDTH: f32 = 96.0;
/// The corner radius of a button's fill and of the search field
/// (`ControlCornerRadius`).
pub(crate) const CORNER_RADIUS: f32 = 4.0;

/// How a button shows itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Look {
    IconOnly,
    IconAndLabel,
    LabelOnly,
}

/// What occupies a place in the bar.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Slot {
    /// Toolbar item `index` (a button, or a separator).
    Item(usize),
    /// Search item `index`: its field, or, collapsed, a search button that
    /// opens it.
    Search { index: usize, collapsed: bool },
    /// The "…" button that opens the overflow menu.
    Overflow,
}

impl Slot {
    /// The toolbar item the slot shows, if any.
    pub(crate) fn item(self) -> Option<usize> {
        match self {
            Slot::Item(i) | Slot::Search { index: i, .. } => Some(i),
            Slot::Overflow => None,
        }
    }

    /// The slot of the same item, now at `index`.
    pub(crate) fn at(self, index: usize) -> Slot {
        match self {
            Slot::Item(_) => Slot::Item(index),
            Slot::Search { collapsed, .. } => Slot::Search { index, collapsed },
            Slot::Overflow => Slot::Overflow,
        }
    }
}

/// One slot placed in the bar, `x` from the bar's leading edge.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Placed {
    pub(crate) slot: Slot,
    pub(crate) x: f32,
    pub(crate) width: f32,
}

impl Placed {
    pub(crate) fn contains(&self, x: f32) -> bool {
        x >= self.x && x < self.x + self.width
    }
}

/// One entry of the overflow menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MenuEntry {
    Item(usize),
    Separator,
}

/// Where everything goes, for one width.
#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct BarLayout {
    /// Leading to trailing.
    pub(crate) placed: Vec<Placed>,
    /// The overflow menu, top to bottom; empty when there is no "…"
    /// button.
    pub(crate) overflow: Vec<MenuEntry>,
}

impl BarLayout {
    /// The slot at `x`, if a slot there takes the pointer (a separator
    /// does not).
    pub(crate) fn slot_at(&self, x: f32, items: &[NativeToolbarItem]) -> Option<Slot> {
        self.placed
            .iter()
            .find(|p| p.contains(x) && takes_pointer(p.slot, items))
            .map(|p| p.slot)
    }

    pub(crate) fn find(&self, slot: Slot) -> Option<&Placed> {
        self.placed.iter().find(|p| p.slot == slot)
    }

    /// Where item `index` is shown: its slot in the bar, if it has one.
    pub(crate) fn slot_of(&self, index: usize) -> Option<Slot> {
        self.placed
            .iter()
            .map(|p| p.slot)
            .find(|s| s.item() == Some(index))
    }

    /// Whether item `index` is in the overflow menu.
    pub(crate) fn in_overflow(&self, index: usize) -> bool {
        self.overflow.contains(&MenuEntry::Item(index))
    }

    /// The search fields shown open in the bar, leading to trailing.
    pub(crate) fn search_fields(&self) -> impl Iterator<Item = &Placed> {
        self.placed.iter().filter(|p| {
            matches!(
                p.slot,
                Slot::Search {
                    collapsed: false,
                    ..
                }
            )
        })
    }

    /// The slots the keyboard reaches with the arrow keys, leading to
    /// trailing: enabled buttons, a collapsed search's button and the "…"
    /// button. The search field is a tab stop of its own.
    pub(crate) fn focus_order(&self, items: &[NativeToolbarItem]) -> Vec<Slot> {
        self.placed
            .iter()
            .map(|p| p.slot)
            .filter(|s| focusable(*s, items))
            .collect()
    }
}

/// Whether `slot` takes the pointer and can hold the bar's focus.
fn takes_pointer(slot: Slot, items: &[NativeToolbarItem]) -> bool {
    match slot {
        Slot::Item(i) => items
            .get(i)
            .is_some_and(|it| it.kind == ToolbarItemKind::Button),
        Slot::Search { .. } | Slot::Overflow => true,
    }
}

/// Whether the keyboard can reach `slot`: a disabled item is skipped, as
/// WinUI skips a disabled command.
pub(crate) fn focusable(slot: Slot, items: &[NativeToolbarItem]) -> bool {
    match slot {
        Slot::Item(i) => items
            .get(i)
            .is_some_and(|it| it.kind == ToolbarItemKind::Button && it.enabled),
        Slot::Search {
            index,
            collapsed: true,
        } => items.get(index).is_some_and(|it| it.enabled),
        Slot::Search {
            collapsed: false, ..
        } => false,
        Slot::Overflow => true,
    }
}

/// How item `item` looks as a button.
pub(crate) fn look(item: &NativeToolbarItem) -> Look {
    match (item.icon.is_some(), item.placement) {
        (true, ToolbarPlacement::Navigation) => Look::IconOnly,
        (true, _) if item.title.is_empty() => Look::IconOnly,
        (true, _) => Look::IconAndLabel,
        (false, _) => Look::LabelOnly,
    }
}

/// A button's width for its look, its label `label` points wide.
pub(crate) fn button_width(look: Look, label: f32) -> f32 {
    match look {
        Look::IconOnly => ICON_BUTTON_WIDTH,
        Look::IconAndLabel => BUTTON_PADDING * 2.0 + ICON_SIZE + ICON_LABEL_GAP + label,
        Look::LabelOnly => (BUTTON_PADDING * 2.0 + label).max(ICON_BUTTON_WIDTH),
    }
}

/// Which zone an item is in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Zone {
    Start,
    Centre,
    End,
    /// The overflow menu, always.
    Menu,
}

fn zone(item: &NativeToolbarItem) -> Zone {
    match item.placement {
        ToolbarPlacement::Navigation | ToolbarPlacement::Primary => Zone::Start,
        ToolbarPlacement::Principal => Zone::Centre,
        ToolbarPlacement::Search => Zone::End,
        // `Secondary`, and placements added later: into the overflow.
        _ if matches!(item.kind, ToolbarItemKind::Search { .. }) => Zone::End,
        _ => Zone::Menu,
    }
}

/// The order commands move into the overflow menu: primary from the end,
/// then principal, then navigation, then the trailing zone's buttons.
fn overflow_rank(item: &NativeToolbarItem) -> u8 {
    match item.placement {
        ToolbarPlacement::Primary => 0,
        ToolbarPlacement::Principal => 1,
        ToolbarPlacement::Navigation => 2,
        _ => 3,
    }
}

/// Lay `items` out in a bar `width` points wide. `label_width` measures a
/// label in points. With `expanded_search` set, that search field covers
/// the bar (a collapsed search the user opened). The search field
/// `focused_search` has the keyboard focus: it is the last to collapse.
pub(crate) fn layout(
    items: &[NativeToolbarItem],
    width: f32,
    label_width: &dyn Fn(&str) -> f32,
    expanded_search: Option<usize>,
    focused_search: Option<usize>,
) -> BarLayout {
    if let Some(index) = expanded_search.filter(|i| {
        items
            .get(*i)
            .is_some_and(|it| matches!(it.kind, ToolbarItemKind::Search { .. }))
    }) {
        return BarLayout {
            placed: vec![Placed {
                slot: Slot::Search {
                    index,
                    collapsed: false,
                },
                x: BAR_PADDING,
                width: (width - 2.0 * BAR_PADDING).max(0.0),
            }],
            overflow: Vec::new(),
        };
    }
    let natural: Vec<f32> = items
        .iter()
        .map(|it| match it.kind {
            ToolbarItemKind::Button => button_width(look(it), label_width(&it.title)),
            ToolbarItemKind::Separator => SEPARATOR_WIDTH,
            ToolbarItemKind::FlexibleSpace => 0.0,
            ToolbarItemKind::Search { .. } => SEARCH_WIDTH,
            // Kinds added later have no look of their own yet.
            _ => 0.0,
        })
        .collect();
    let zones: Vec<Zone> = items.iter().map(zone).collect();
    let is_search = |i: usize| matches!(items[i].kind, ToolbarItemKind::Search { .. });
    let is_space = |i: usize| matches!(items[i].kind, ToolbarItemKind::FlexibleSpace);
    let is_separator = |i: usize| matches!(items[i].kind, ToolbarItemKind::Separator);

    // What the bar shows, and the search fields' state.
    let mut shown: Vec<bool> = zones.iter().map(|z| *z != Zone::Menu).collect();
    let mut search_width = SEARCH_WIDTH;
    let mut collapsed = false;
    let mut moved: Vec<usize> = Vec::new();
    let secondary: Vec<usize> = (0..items.len())
        .filter(|i| zones[*i] == Zone::Menu && !is_space(*i))
        .collect();
    let avail = (width - 2.0 * BAR_PADDING).max(0.0);

    // The search field that stays open when the others collapse.
    let kept = focused_search.filter(|i| *i < items.len() && is_search(*i) && shown[*i]);

    let widths = |shown: &[bool], search_width: f32, collapsed: bool| -> Vec<f32> {
        (0..items.len())
            .map(|i| {
                if !shown[i] {
                    0.0
                } else if is_search(i) {
                    if collapsed && kept != Some(i) {
                        ICON_BUTTON_WIDTH
                    } else {
                        search_width
                    }
                } else {
                    natural[i]
                }
            })
            .collect()
    };
    let separators_needed = |shown: &[bool]| tidy_separators(items, &zones, shown);
    let total = |shown: &[bool], search_width: f32, collapsed: bool, overflow: bool| -> f32 {
        let shown = separators_needed(shown);
        let w = widths(&shown, search_width, collapsed);
        let mut count: usize = 0;
        let mut sum = 0.0;
        for i in 0..items.len() {
            if shown[i] && !is_space(i) {
                count += 1;
                sum += w[i];
            }
        }
        if overflow {
            count += 1;
            sum += ICON_BUTTON_WIDTH;
        }
        sum + ITEM_GAP * count.saturating_sub(1) as f32
    };
    let has_search = (0..items.len()).any(|i| shown[i] && is_search(i));
    loop {
        let overflow = !secondary.is_empty() || !moved.is_empty();
        let need = total(&shown, search_width, collapsed, overflow);
        if need <= avail + 0.01 {
            break;
        }
        if has_search && !collapsed && search_width > SEARCH_MIN_WIDTH {
            search_width = (search_width - (need - avail)).max(SEARCH_MIN_WIDTH);
            continue;
        }
        if has_search && !collapsed {
            collapsed = true;
            continue;
        }
        // The next command to move: the lowest rank, the last in the bar.
        let next = (0..items.len())
            .filter(|i| shown[*i] && items[*i].kind == ToolbarItemKind::Button)
            .min_by_key(|i| (overflow_rank(&items[*i]), std::cmp::Reverse(*i)));
        match next {
            Some(i) => {
                shown[i] = false;
                moved.push(i);
            }
            // Only search buttons and "…" are left beside the kept field: it
            // makes room for them, and collapses where that is not enough.
            None if kept.is_some() && search_width > SEARCH_KEPT_WIDTH => {
                search_width = (search_width - (need - avail)).max(SEARCH_KEPT_WIDTH);
            }
            None if kept.is_some() => return layout(items, width, label_width, None, None),
            None => break, // nothing left to move: the bar clips
        }
    }
    let shown = separators_needed(&shown);
    let w = widths(&shown, search_width, collapsed);
    moved.sort_unstable();

    let mut overflow: Vec<MenuEntry> = moved.iter().map(|i| MenuEntry::Item(*i)).collect();
    let secondary_entries: Vec<MenuEntry> = tidy_menu(
        secondary
            .iter()
            .map(|i| {
                if is_separator(*i) {
                    MenuEntry::Separator
                } else {
                    MenuEntry::Item(*i)
                }
            })
            .collect(),
    );
    if !overflow.is_empty() && !secondary_entries.is_empty() {
        overflow.push(MenuEntry::Separator);
    }
    overflow.extend(secondary_entries);
    let show_overflow = overflow.iter().any(|e| matches!(e, MenuEntry::Item(_)));
    if !show_overflow {
        overflow.clear();
    }

    let slot = |i: usize| {
        if is_search(i) {
            Slot::Search {
                index: i,
                collapsed: collapsed && kept != Some(i),
            }
        } else {
            Slot::Item(i)
        }
    };
    // Each zone in display order; in the leading zone the navigation
    // items come first, whatever order the toolbar gives them in.
    let in_zone = |z: Zone| -> Vec<usize> {
        let mut run: Vec<usize> = (0..items.len())
            .filter(|i| shown[*i] && zones[*i] == z)
            .collect();
        run.sort_by_key(|i| items[*i].placement != ToolbarPlacement::Navigation);
        run
    };
    let run_width = |run: &[usize]| -> f32 {
        let solid: Vec<&usize> = run.iter().filter(|i| !is_space(**i)).collect();
        solid.iter().map(|i| w[**i]).sum::<f32>() + ITEM_GAP * solid.len().saturating_sub(1) as f32
    };

    // The trailing zone, right-aligned, the "…" button last.
    let end = in_zone(Zone::End);
    let mut end_width = run_width(&end);
    if show_overflow {
        end_width += ICON_BUTTON_WIDTH + if end.is_empty() { 0.0 } else { ITEM_GAP };
    }
    let end_start = BAR_PADDING + avail - end_width;
    let start = in_zone(Zone::Start);
    let start_width = run_width(&start);
    let centre = in_zone(Zone::Centre);
    let centre_width = run_width(&centre);
    let gap_if = |a: f32, b: f32| if a > 0.0 && b > 0.0 { ITEM_GAP } else { 0.0 };
    // Centred in the bar when it fits between the other two; else right
    // after the leading zone.
    let start_end = BAR_PADDING + start_width;
    let centred = BAR_PADDING + (avail - centre_width) / 2.0;
    let centre_x = if centred >= start_end + gap_if(start_width, centre_width)
        && centred + centre_width + gap_if(centre_width, end_width) <= end_start
    {
        centred
    } else {
        start_end + gap_if(start_width, centre_width)
    };

    let mut placed = Vec::new();
    let place_run = |run: &[usize], x0: f32, limit: f32, placed: &mut Vec<Placed>| {
        // Flexible spaces share what the run leaves of its room.
        let spaces = run.iter().filter(|i| is_space(**i)).count();
        let slack = (limit - x0 - run_width(run)).max(0.0);
        let per_space = if spaces > 0 {
            slack / spaces as f32
        } else {
            0.0
        };
        let mut x = x0;
        let mut first = true;
        for &i in run {
            if is_space(i) {
                x += per_space;
                continue;
            }
            if !first {
                x += ITEM_GAP;
            }
            first = false;
            placed.push(Placed {
                slot: slot(i),
                x,
                width: w[i],
            });
            x += w[i];
        }
    };
    let start_limit = if centre.is_empty() {
        end_start - gap_if(start_width, end_width)
    } else {
        centre_x - gap_if(start_width, centre_width)
    };
    place_run(&start, BAR_PADDING, start_limit, &mut placed);
    place_run(&centre, centre_x, centre_x + centre_width, &mut placed);
    place_run(&end, end_start, end_start + run_width(&end), &mut placed);
    if show_overflow {
        placed.push(Placed {
            slot: Slot::Overflow,
            x: BAR_PADDING + avail - ICON_BUTTON_WIDTH,
            width: ICON_BUTTON_WIDTH,
        });
    }
    BarLayout { placed, overflow }
}

/// What giving search item `index` the focus does to the bar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Reveal {
    /// Nothing, and it gets no focus: it is disabled, or no search item.
    Refused,
    /// Nothing: its field is open.
    Open,
    /// The bar is laid out again, with this search over it.
    Covered(Option<usize>),
}

/// What the bar has to become for search item `index` to have the focus, so
/// that its field shows. `shown` is the bar now, and `uncovered` the bar
/// without a search over it. A field that is open stays as it is; any other
/// search stops covering the bar, and `index` covers it only if it is a
/// button there, as when the user opens it.
pub(crate) fn covering_to_focus(
    items: &[NativeToolbarItem],
    index: usize,
    shown: &BarLayout,
    uncovered: &BarLayout,
) -> Reveal {
    let field = Slot::Search {
        index,
        collapsed: false,
    };
    if !open_field_usable(field, items) {
        Reveal::Refused
    } else if shown.find(field).is_some() {
        Reveal::Open
    } else if uncovered.find(field).is_some() {
        Reveal::Covered(None)
    } else {
        Reveal::Covered(Some(index))
    }
}

/// Whether `slot` is an open search field that the user can type into.
pub(crate) fn open_field_usable(slot: Slot, items: &[NativeToolbarItem]) -> bool {
    let Slot::Search {
        index,
        collapsed: false,
    } = slot
    else {
        return false;
    };
    let item = items.get(index);
    item.is_some_and(|it| it.enabled && matches!(it.kind, ToolbarItemKind::Search { .. }))
}

/// Whether the field of search item `index` has no place in `layout`: it is
/// a button there, or behind an opened search. A layout asks it of the bar as
/// it is when it comes to hide the field, not as it was when the layout
/// started: an event that reached the app in between may have laid the bar out
/// again.
pub(crate) fn field_hides(layout: &BarLayout, index: usize) -> bool {
    let field = Slot::Search {
        index,
        collapsed: false,
    };
    layout.find(field).is_none()
}

/// Whether an operation of the bar may still give the keyboard to the field it
/// was for, after it called out: the field is the `latest` one asked for, and
/// the keyboard is where the bar `expects` it, so neither the app nor the user
/// has moved it since, in the bar or out of it.
pub(crate) fn may_take_focus<F: PartialEq>(latest: bool, expects: F, focus: F) -> bool {
    latest && expects == focus
}

/// Where in the bar the keyboard is safe from a field that is about to hide:
/// at the slot it was at last, if that can have it, else at the first that
/// can. No field: the app could take it out of one again. `None`: the bar has
/// no such slot.
pub(crate) fn refuge(
    layout: &BarLayout,
    items: &[NativeToolbarItem],
    last: Option<Slot>,
) -> Option<Slot> {
    let order = layout.focus_order(items);
    last.filter(|slot| order.contains(slot))
        .or_else(|| order.first().copied())
}

/// Where the keyboard is as its search field stops having it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum From {
    /// At this item, collapsed or disabled.
    Item(usize),
    /// Before the slot placed here: its item is gone (`place_of_gone`).
    Place(usize),
}

/// Where in `layout`, the bar of `items`, item `gone` of the bar's `old`
/// items was: after the nearest item before it that is still placed, or
/// before the nearest one after it.
pub(crate) fn place_of_gone(
    old: &[NativeToolbarItem],
    gone: ToolbarItemId,
    items: &[NativeToolbarItem],
    layout: &BarLayout,
) -> usize {
    // As the bar shows them, leading to trailing.
    let mut order: Vec<&NativeToolbarItem> = old.iter().collect();
    order.sort_by_key(|i| {
        let zone = match zone(i) {
            Zone::Start => 0,
            Zone::Centre => 1,
            Zone::End => 2,
            Zone::Menu => 3,
        };
        (zone, i.placement != ToolbarPlacement::Navigation)
    });
    let Some(at) = order.iter().position(|i| i.id == gone) else {
        return layout.placed.len();
    };
    let placed = |i: &&NativeToolbarItem| {
        let index = items.iter().position(|now| now.id == i.id)?;
        let mut slots = layout.placed.iter();
        slots.position(|p| p.slot.item() == Some(index))
    };
    let before = order[..at].iter().rev().find_map(placed);
    before
        .map(|p| p + 1)
        .or_else(|| order[at + 1..].iter().find_map(placed))
        .unwrap_or(at.min(layout.placed.len()))
}

/// Where the keyboard goes from a search field that cannot have it any more:
/// to its own button, else to the next button or open field along, else to
/// the one before. `None`: the bar has nothing for it.
pub(crate) fn focus_after(
    layout: &BarLayout,
    items: &[NativeToolbarItem],
    from: From,
) -> Option<Slot> {
    let slots: Vec<Slot> = layout.placed.iter().map(|p| p.slot).collect();
    let at = match from {
        From::Item(index) => slots.iter().position(|s| s.item() == Some(index)),
        From::Place(at) => Some(at.min(slots.len())),
    }
    .unwrap_or(slots.len());
    let along = slots[at..].iter().chain(slots[..at].iter().rev());
    along
        .copied()
        .find(|s| focusable(*s, items) || open_field_usable(*s, items))
}

/// `shown` with the separators that would lead, trail or follow another
/// separator within their zone hidden.
fn tidy_separators(items: &[NativeToolbarItem], zones: &[Zone], shown: &[bool]) -> Vec<bool> {
    let mut out = shown.to_vec();
    for zone in [Zone::Start, Zone::Centre, Zone::End] {
        let run: Vec<usize> = (0..items.len())
            .filter(|i| out[*i] && zones[*i] == zone)
            .filter(|i| items[*i].kind != ToolbarItemKind::FlexibleSpace)
            .collect();
        let mut previous_solid = false;
        let mut last_separator: Option<usize> = None;
        for &i in &run {
            if items[i].kind == ToolbarItemKind::Separator {
                if !previous_solid {
                    out[i] = false;
                } else {
                    last_separator = Some(i);
                    previous_solid = false;
                }
            } else {
                previous_solid = true;
                last_separator = None;
            }
        }
        if let Some(i) = last_separator {
            out[i] = false;
        }
    }
    out
}

/// A menu with its leading, trailing and doubled separators removed.
fn tidy_menu(entries: Vec<MenuEntry>) -> Vec<MenuEntry> {
    let mut out: Vec<MenuEntry> = Vec::new();
    for e in entries {
        if e == MenuEntry::Separator && out.last().is_none_or(|l| *l == MenuEntry::Separator) {
            continue;
        }
        out.push(e);
    }
    if out.last() == Some(&MenuEntry::Separator) {
        out.pop();
    }
    out
}

/// A key that moves the bar's focus among its slots.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Move {
    Previous,
    Next,
    First,
    Last,
}

/// The slot `step` moves the focus to from `from` in `order`: no wrapping
/// at either end, as WinUI's command bar does not wrap. `None` when the
/// bar has nothing to focus.
pub(crate) fn step(order: &[Slot], from: Option<Slot>, step: Move) -> Option<Slot> {
    if order.is_empty() {
        return None;
    }
    let at = from.and_then(|f| order.iter().position(|s| *s == f));
    let to = match (step, at) {
        (Move::First, _) | (Move::Next, None) => 0,
        (Move::Last, _) | (Move::Previous, None) => order.len() - 1,
        (Move::Next, Some(i)) => (i + 1).min(order.len() - 1),
        (Move::Previous, Some(i)) => i.saturating_sub(1),
    };
    Some(order[to])
}

#[cfg(test)]
mod tests {
    use super::*;
    use aluminium_core::protocol::Icon;

    fn button(id: u64, title: &str, placement: ToolbarPlacement, icon: bool) -> NativeToolbarItem {
        let mut item = NativeToolbarItem::new(ToolbarItemId(id), title);
        item.placement = placement;
        if icon {
            item.icon = Some(Icon::Add);
        }
        item
    }

    fn kind(id: u64, kind: ToolbarItemKind, placement: ToolbarPlacement) -> NativeToolbarItem {
        let mut item = NativeToolbarItem::new(ToolbarItemId(id), "");
        item.kind = kind;
        item.placement = placement;
        item
    }

    fn search(id: u64) -> NativeToolbarItem {
        let mut item = kind(
            id,
            ToolbarItemKind::Search {
                placeholder: "Search".into(),
            },
            ToolbarPlacement::Search,
        );
        item.title = "Search".into();
        item
    }

    /// Every label is 10 points per character.
    fn ten(label: &str) -> f32 {
        label.chars().count() as f32 * 10.0
    }

    use ToolbarPlacement::{Navigation, Primary, Principal, Secondary};

    #[test]
    fn looks_follow_the_placement_and_the_icon() {
        assert_eq!(look(&button(1, "Back", Navigation, true)), Look::IconOnly);
        assert_eq!(look(&button(1, "Add", Primary, true)), Look::IconAndLabel);
        assert_eq!(look(&button(1, "Add", Primary, false)), Look::LabelOnly);
        assert_eq!(look(&button(1, "", Primary, true)), Look::IconOnly);
        assert_eq!(button_width(Look::IconOnly, 99.0), 40.0);
        // 12 + 16 + 8 + label + 12.
        assert_eq!(button_width(Look::IconAndLabel, 30.0), 78.0);
        assert_eq!(button_width(Look::LabelOnly, 30.0), 54.0);
        assert_eq!(button_width(Look::LabelOnly, 2.0), 40.0);
    }

    /// Navigation, then primary at the start; principal centred; search at
    /// the end; secondary in the menu behind "…".
    #[test]
    fn placements_go_to_their_zones() {
        let items = vec![
            button(1, "Add", Primary, true),
            button(2, "Back", Navigation, true),
            button(3, "Mode", Principal, false),
            search(4),
            button(5, "Print", Secondary, true),
        ];
        let l = layout(&items, 1000.0, &ten, None, None);
        let slots: Vec<Slot> = l.placed.iter().map(|p| p.slot).collect();
        assert_eq!(
            slots,
            [
                Slot::Item(1),
                Slot::Item(0),
                Slot::Item(2),
                Slot::Search {
                    index: 3,
                    collapsed: false
                },
                Slot::Overflow,
            ]
        );
        let at = |s| *l.find(s).unwrap();
        assert_eq!(at(Slot::Item(1)).x, BAR_PADDING);
        assert_eq!(at(Slot::Item(0)).x, BAR_PADDING + 40.0 + ITEM_GAP);
        // "Mode": 24 + 40 = 64 wide, centred in the bar.
        assert_eq!(at(Slot::Item(2)).x, (1000.0 - 64.0) / 2.0);
        assert_eq!(at(Slot::Overflow).x, 1000.0 - BAR_PADDING - 40.0);
        let field = at(Slot::Search {
            index: 3,
            collapsed: false,
        });
        assert_eq!(field.width, SEARCH_WIDTH);
        assert_eq!(field.x + field.width + ITEM_GAP, at(Slot::Overflow).x);
        assert_eq!(l.overflow, [MenuEntry::Item(4)]);
    }

    /// No overflow button without anything to overflow.
    #[test]
    fn no_overflow_button_when_everything_fits() {
        let items = vec![button(1, "Add", Primary, true), search(2)];
        let l = layout(&items, 800.0, &ten, None, None);
        assert!(l.find(Slot::Overflow).is_none());
        assert!(l.overflow.is_empty());
        let field = l.search_fields().next().unwrap();
        assert_eq!(field.x + field.width, 800.0 - BAR_PADDING);
    }

    /// The conformance scenario's toolbar: a flexible space pushes the
    /// search field to the far edge.
    #[test]
    fn a_flexible_space_pushes_what_follows_it() {
        let items = vec![
            button(1, "Add", Primary, true),
            button(2, "Delete", Primary, true),
            kind(3, ToolbarItemKind::FlexibleSpace, Primary),
            button(4, "Share", Primary, false),
        ];
        let l = layout(&items, 600.0, &ten, None, None);
        let share = l.find(Slot::Item(3)).unwrap();
        assert_eq!(share.x + share.width, 600.0 - BAR_PADDING);
        let delete = l.find(Slot::Item(1)).unwrap();
        assert_eq!(delete.x, BAR_PADDING + 78.0 + ITEM_GAP);
    }

    /// Narrowing: the search field shrinks, then collapses, then commands
    /// move into the overflow from the end, primary before navigation.
    #[test]
    fn narrowing_shrinks_collapses_then_overflows() {
        let items = vec![
            button(1, "Back", Navigation, true),
            button(2, "Add", Primary, true),
            button(3, "Delete", Primary, true),
            search(4),
        ];
        // 40 + 4 + 78 + 4 + 108 + 4 + 240 = 478, plus padding.
        let full = layout(&items, 494.0, &ten, None, None);
        assert_eq!(full.search_fields().next().unwrap().width, SEARCH_WIDTH);
        assert!(full.overflow.is_empty());

        let shrunk = layout(&items, 454.0, &ten, None, None);
        assert_eq!(
            shrunk.search_fields().next().unwrap().width,
            SEARCH_WIDTH - 40.0
        );

        let collapsed = layout(&items, 300.0, &ten, None, None);
        assert!(collapsed.search_fields().next().is_none());
        assert!(collapsed
            .find(Slot::Search {
                index: 3,
                collapsed: true
            })
            .is_some());
        assert!(collapsed.overflow.is_empty());

        // 40 + 4 + 78 + 4 + 108 + 4 + 40 = 278: Delete goes, and "…"
        // comes (40 + 4 + 78 + 4 + 40 + 4 + 40 = 210).
        let narrow = layout(&items, 230.0, &ten, None, None);
        assert_eq!(narrow.overflow, [MenuEntry::Item(2)]);
        assert!(narrow.find(Slot::Overflow).is_some());
        assert!(narrow.slot_of(2).is_none());
        assert!(narrow.slot_of(1).is_some());

        // Narrower still: Add goes too, then Back, last.
        let narrower = layout(&items, 160.0, &ten, None, None);
        assert_eq!(narrower.overflow, [MenuEntry::Item(1), MenuEntry::Item(2)]);
        let narrowest = layout(&items, 100.0, &ten, None, None);
        assert_eq!(
            narrowest.overflow,
            [MenuEntry::Item(0), MenuEntry::Item(1), MenuEntry::Item(2)]
        );
    }

    /// Moved commands lead the menu; a separator splits them from the
    /// secondary ones; separators never lead, trail or double up.
    #[test]
    fn the_overflow_menu_orders_moved_then_secondary() {
        let items = vec![
            button(1, "Add", Primary, true),
            kind(2, ToolbarItemKind::Separator, Primary),
            button(3, "Delete", Primary, true),
            kind(4, ToolbarItemKind::Separator, Secondary),
            button(5, "Print", Secondary, false),
            kind(6, ToolbarItemKind::Separator, Secondary),
            kind(7, ToolbarItemKind::Separator, Secondary),
            button(8, "Export", Secondary, false),
            kind(9, ToolbarItemKind::Separator, Secondary),
        ];
        let l = layout(&items, 200.0, &ten, None, None);
        assert_eq!(
            l.overflow,
            [
                MenuEntry::Item(2),
                MenuEntry::Separator,
                MenuEntry::Item(4),
                MenuEntry::Separator,
                MenuEntry::Item(7),
            ]
        );
        // The separator before Delete trails Add now, so it goes.
        assert!(l.slot_of(1).is_none());
    }

    #[test]
    fn separators_between_shown_items_stay() {
        let items = vec![
            kind(1, ToolbarItemKind::Separator, Primary),
            button(2, "Add", Primary, true),
            kind(3, ToolbarItemKind::Separator, Primary),
            button(4, "Delete", Primary, true),
            kind(5, ToolbarItemKind::Separator, Primary),
        ];
        let l = layout(&items, 800.0, &ten, None, None);
        let slots: Vec<Slot> = l.placed.iter().map(|p| p.slot).collect();
        assert_eq!(slots, [Slot::Item(1), Slot::Item(2), Slot::Item(3)]);
    }

    /// Focus order: enabled buttons, a collapsed search's button and "…";
    /// separators, disabled items and the field itself are skipped.
    #[test]
    fn the_focus_order_skips_what_the_keyboard_cannot_use() {
        let mut items = vec![
            button(1, "Add", Primary, true),
            kind(2, ToolbarItemKind::Separator, Primary),
            button(3, "Delete", Primary, true),
            button(4, "Share", Primary, true),
            search(5),
            button(6, "Print", Secondary, false),
        ];
        items[2].enabled = false;
        let wide = layout(&items, 1000.0, &ten, None, None);
        assert_eq!(
            wide.focus_order(&items),
            [Slot::Item(0), Slot::Item(3), Slot::Overflow]
        );
        let narrow = layout(&items, 420.0, &ten, None, None);
        assert_eq!(
            narrow.focus_order(&items),
            [
                Slot::Item(0),
                Slot::Item(3),
                Slot::Search {
                    index: 4,
                    collapsed: true
                },
                Slot::Overflow
            ]
        );
    }

    #[test]
    fn arrow_steps_stop_at_the_ends() {
        let order = [Slot::Item(0), Slot::Item(2), Slot::Overflow];
        assert_eq!(step(&order, None, Move::Next), Some(Slot::Item(0)));
        assert_eq!(step(&order, None, Move::Previous), Some(Slot::Overflow));
        assert_eq!(
            step(&order, Some(Slot::Item(0)), Move::Next),
            Some(Slot::Item(2))
        );
        assert_eq!(
            step(&order, Some(Slot::Overflow), Move::Next),
            Some(Slot::Overflow)
        );
        assert_eq!(
            step(&order, Some(Slot::Item(0)), Move::Previous),
            Some(Slot::Item(0))
        );
        assert_eq!(
            step(&order, Some(Slot::Item(2)), Move::Last),
            Some(Slot::Overflow)
        );
        assert_eq!(
            step(&order, Some(Slot::Overflow), Move::First),
            Some(Slot::Item(0))
        );
        assert_eq!(step(&[], None, Move::Next), None);
    }

    #[test]
    fn hit_tests_find_buttons_but_not_separators() {
        let items = vec![
            button(1, "Add", Primary, true),
            kind(2, ToolbarItemKind::Separator, Primary),
            button(3, "Delete", Primary, true),
        ];
        let l = layout(&items, 800.0, &ten, None, None);
        assert_eq!(l.slot_at(BAR_PADDING + 1.0, &items), Some(Slot::Item(0)));
        let sep = l.find(Slot::Item(1)).unwrap();
        assert_eq!(l.slot_at(sep.x + 4.0, &items), None);
        assert_eq!(l.slot_at(790.0, &items), None);
    }

    /// Two search items: each has its own field, in toolbar order, and
    /// they collapse together.
    #[test]
    fn two_search_items_each_have_a_field() {
        let mut second = search(3);
        second.title = "Places".into();
        let items = vec![button(1, "Add", Primary, true), search(2), second];
        let l = layout(&items, 640.0, &ten, None, None);
        let fields: Vec<Slot> = l.search_fields().map(|p| p.slot).collect();
        assert_eq!(
            fields,
            [
                Slot::Search {
                    index: 1,
                    collapsed: false
                },
                Slot::Search {
                    index: 2,
                    collapsed: false
                }
            ]
        );
        let narrow = layout(&items, 200.0, &ten, None, None);
        assert_eq!(narrow.search_fields().count(), 0);
        assert!(narrow.focus_order(&items).contains(&Slot::Search {
            index: 2,
            collapsed: true
        }));
    }

    /// An opened search covers the bar.
    #[test]
    fn an_expanded_search_covers_the_bar() {
        let items = vec![button(1, "Add", Primary, true), search(2)];
        let l = layout(&items, 200.0, &ten, Some(1), None);
        assert_eq!(
            l.placed,
            [Placed {
                slot: Slot::Search {
                    index: 1,
                    collapsed: false
                },
                x: BAR_PADDING,
                width: 200.0 - 2.0 * BAR_PADDING,
            }]
        );
    }
    /// Items by what they show: a search field's width, `None` as a button.
    fn searches(l: &BarLayout) -> Vec<(usize, Option<f32>)> {
        let of = |p: &Placed| match p.slot {
            Slot::Search { index, collapsed } => Some((index, (!collapsed).then_some(p.width))),
            _ => None,
        };
        l.placed.iter().filter_map(of).collect()
    }

    /// Nothing is cut off at an edge or lies over its neighbour.
    fn fits(l: &BarLayout, width: f32) -> bool {
        let mut x = BAR_PADDING;
        l.placed.iter().all(|p| {
            let clear = p.x >= x - 0.01;
            x = p.x + p.width;
            clear
        }) && x <= width - BAR_PADDING + 0.01
    }

    /// Filter and Find; with `sidebar`, Show Sidebar in front of them.
    fn filter_and_find(sidebar: bool) -> Vec<NativeToolbarItem> {
        let show = sidebar.then(|| button(1, "Show Sidebar", Navigation, true));
        show.into_iter().chain([search(2), search(3)]).collect()
    }

    /// Show Sidebar comes in a window 360 wide, by itself or as the window
    /// goes from 361 to 360: the field with the focus stays open, whichever
    /// it is, and the other one collapses.
    #[test]
    fn show_sidebar_leaves_the_focused_search_field_open() {
        for width in [360.0, 361.0] {
            for focused in [None, Some(0), Some(1)] {
                let l = layout(&filter_and_find(false), width, &ten, None, focused);
                assert_eq!(l.search_fields().count(), 2, "{width}, {focused:?}");
            }
        }
        let with = filter_and_find(true);
        let l = layout(&with, 360.0, &ten, None, None);
        assert_eq!(searches(&l), [(1, None), (2, None)]);
        let l = layout(&with, 360.0, &ten, None, Some(1));
        assert_eq!(searches(&l), [(1, Some(SEARCH_MIN_WIDTH)), (2, None)]);
        assert!(fits(&l, 360.0));
        let l = layout(&with, 360.0, &ten, None, Some(2));
        assert_eq!(searches(&l), [(1, None), (2, Some(SEARCH_MIN_WIDTH))]);
        assert!(fits(&l, 360.0));
        // The other field is a button that the arrow keys reach.
        assert!(l.focus_order(&with).contains(&Slot::Search {
            index: 1,
            collapsed: true
        }));
    }

    /// Every toolbar of one to four search fields, with and without commands
    /// beside them, at every width: the focused field is the last to
    /// collapse. While open it has room for its text and is inside the bar,
    /// over nothing; where it cannot be, the layout is the unfocused one.
    #[test]
    fn the_focused_search_field_is_the_last_to_collapse() {
        let commands = || {
            [
                button(1, "Back", Navigation, true),
                button(2, "Add", Primary, true),
            ]
        };
        let print = || button(9, "Print", Secondary, false);
        for n in 1..=4u64 {
            for (primary, secondary) in [(false, false), (false, true), (true, false), (true, true)]
            {
                let mut items: Vec<_> = commands().into_iter().filter(|_| primary).collect();
                let first = items.len();
                items.extend((3..3 + n).map(search));
                items.extend(secondary.then(print));
                for focused in first..first + n as usize {
                    // Open from some width on: no flipping as it grows.
                    let mut was_open = false;
                    for width in 40..=900 {
                        let width = width as f32;
                        let what = format!("{n}, {primary}, {secondary}: {focused} at {width}");
                        let plain = layout(&items, width, &ten, None, None);
                        let l = layout(&items, width, &ten, None, Some(focused));
                        assert!(fits(&l, width) || !fits(&plain, width), "{what}: {l:?}");
                        let open: Vec<_> = l.search_fields().collect();
                        let field = open.iter().find(|p| p.slot.item() == Some(focused));
                        assert!(field.is_some() || !was_open, "{what}");
                        was_open = field.is_some();
                        let Some(field) = field else {
                            assert_eq!(l, plain, "{what}");
                            continue;
                        };
                        assert!(field.width >= SEARCH_KEPT_WIDTH, "{what}: {field:?}");
                        assert!(fits(&l, width), "{what}: {l:?}");
                        if plain.search_fields().count() == n as usize {
                            assert_eq!(l, plain, "{what}: nothing has to give way");
                        } else {
                            assert_eq!(open.len(), 1, "{what}: the others first");
                        }
                        // Every item is in the bar or in the menu, and the
                        // commands are in the menu before the field is
                        // under its usual least width.
                        for i in 0..items.len() {
                            assert!(l.slot_of(i).is_some() != l.in_overflow(i), "{what}: {i}");
                        }
                        if field.width < SEARCH_MIN_WIDTH {
                            assert!((0..first).all(|i| l.in_overflow(i)), "{what}");
                        }
                    }
                    assert!(was_open);
                }
            }
        }
    }

    /// Where the focused field collapses: beside two search buttons and "…"
    /// it needs 96 + 3 * 44 points, and the bar's padding.
    #[test]
    fn the_focused_search_field_collapses_where_96_points_are_too_many() {
        let items = [
            search(1),
            search(2),
            search(3),
            button(4, "Print", Secondary, false),
        ];
        let at = |width| searches(&layout(&items, width, &ten, None, Some(0)));
        assert_eq!(at(244.0), [(0, Some(96.0)), (1, None), (2, None)]);
        assert_eq!(at(243.0), [(0, None), (1, None), (2, None)]);
        // 361 to 360 with the same items: nothing changes but the room.
        assert_eq!(at(361.0), at(360.0));
        // Alone.
        let at = |width| searches(&layout(&items[..1], width, &ten, None, Some(0)));
        assert_eq!(at(112.0), [(0, Some(96.0))]);
        assert_eq!(at(111.0), [(0, None)]);
    }

    /// The app focuses a search item: its field shows then, whatever
    /// covered the bar, and the bar is covered only by a field that is a
    /// button in it.
    #[test]
    fn a_search_to_focus_ends_what_covers_the_bar() {
        let items = vec![button(1, "Add", Primary, true), search(2), search(3)];
        for width in [150.0, 200.0, 300.0, 420.0, 700.0] {
            let bar = |covering| layout(&items, width, &ten, covering, None);
            let uncovered = bar(None);
            let collapsed = uncovered.search_fields().next().is_none();
            for covering in [None, Some(1), Some(2)] {
                for index in [1, 2] {
                    let what = format!("{index} at {width}, covered by {covering:?}");
                    let shown = bar(covering);
                    let next = match covering_to_focus(&items, index, &shown, &uncovered) {
                        Reveal::Refused => panic!("{what}"),
                        Reveal::Open => covering,
                        Reveal::Covered(next) => next,
                    };
                    let open = bar(next);
                    let fields: Vec<_> = open.search_fields().map(|p| p.slot.item()).collect();
                    assert!(fields.contains(&Some(index)), "{what}");
                    if covering == Some(index) {
                        assert_eq!(next, covering, "{what}: it stays open");
                    } else {
                        assert_eq!(next, collapsed.then_some(index), "{what}");
                    }
                }
            }
        }
    }

    /// A disabled search item, and any other kind of item, changes nothing,
    /// whether it shows, is a button, or is behind an opened search.
    #[test]
    fn a_disabled_item_to_focus_changes_nothing() {
        let mut items = vec![
            button(1, "Add", Primary, true),
            search(2),
            search(3),
            button(4, "Print", Secondary, false),
        ];
        items[2].enabled = false;
        for width in [200.0, 700.0] {
            let bar = |covering| layout(&items, width, &ten, covering, None);
            for covering in [None, Some(1), Some(2)] {
                for index in [0, 2, 3, 9] {
                    let next = covering_to_focus(&items, index, &bar(covering), &bar(None));
                    assert_eq!(next, Reveal::Refused, "{index} at {width}, {covering:?}");
                }
            }
        }
    }

    /// A field that cannot have the keyboard any more gives it to what is
    /// next to it and can.
    #[test]
    fn the_keyboard_leaves_a_field_for_the_nearest_usable_place() {
        let mut items = vec![button(1, "Add", Primary, true), search(2), search(3)];
        let field = |index, collapsed| Some(Slot::Search { index, collapsed });
        let wide = |items: &[_]| layout(items, 700.0, &ten, None, None);
        let narrow = |items: &[_]| layout(items, 200.0, &ten, None, None);
        // Collapsed: its own button.
        assert_eq!(
            focus_after(&narrow(&items), &items, From::Item(1)),
            field(1, true)
        );
        // Another one was opened over the bar: that one.
        let covered = layout(&items, 200.0, &ten, Some(2), None);
        assert_eq!(
            focus_after(&covered, &items, From::Item(1)),
            field(2, false)
        );
        // Disabled: the next one, else the one before.
        items[1].enabled = false;
        assert_eq!(
            focus_after(&wide(&items), &items, From::Item(1)),
            field(2, false)
        );
        assert_eq!(
            focus_after(&narrow(&items), &items, From::Item(1)),
            field(2, true)
        );
        items[2].enabled = false;
        for l in [wide(&items), narrow(&items)] {
            assert_eq!(focus_after(&l, &items, From::Item(2)), Some(Slot::Item(0)));
        }
        items[0].enabled = false;
        for l in [wide(&items), narrow(&items)] {
            assert_eq!(focus_after(&l, &items, From::Item(2)), None);
        }
        assert_eq!(
            focus_after(&BarLayout::default(), &[], From::Place(0)),
            None
        );
    }

    /// A field that is gone leaves the keyboard to its neighbour: the next one
    /// along, else the one before, whatever else changed in the toolbar.
    #[test]
    fn the_keyboard_leaves_a_field_that_is_gone_for_its_neighbour() {
        let search_at = |index| {
            Some(Slot::Search {
                index,
                collapsed: false,
            })
        };
        let add = || button(1, "Add", Primary, true);
        let old = vec![search(2), search(3), search(4), search(5), add()];
        let after = |old: &[_], gone, items: &[_]| {
            let bar = layout(items, 2000.0, &ten, None, None);
            let at = place_of_gone(old, ToolbarItemId(gone), items, &bar);
            focus_after(&bar, items, From::Place(at))
        };
        let without = |gone: u64| -> Vec<NativeToolbarItem> {
            let all = old.iter().cloned();
            all.filter(|i| i.id != ToolbarItemId(gone)).collect()
        };
        // A of A B C D: B; and so on; D, the last: C.
        for (gone, next) in [(2, 0), (3, 1), (4, 2), (5, 2)] {
            assert_eq!(after(&old, gone, &without(gone)), search_at(next), "{gone}");
        }
        // B is disabled: C.
        let mut items = without(2);
        items[0].enabled = false;
        assert_eq!(after(&old, 2, &items), search_at(1));
        // Every other search is gone too: the button.
        assert_eq!(after(&old, 3, &[add()]), Some(Slot::Item(0)));
        // Another in its place.
        let mut items = old.clone();
        items[1] = search(9);
        assert_eq!(after(&old, 3, &items), search_at(1));
        // Nothing of the old toolbar is left: the same place in the new one.
        let new = [search(7), search(8), search(9)];
        assert_eq!(after(&old[..3], 3, &new), search_at(1));
        assert_eq!(after(&old, 5, &[]), None);
    }

    /// A field a layout wanted to hide stays when the bar was laid out again
    /// with the field in it meanwhile.
    #[test]
    fn a_field_hides_by_the_bar_as_it_is() {
        let items: Vec<_> = (2..6).map(search).collect();
        let bar = |focused| layout(&items, 330.0, &ten, None, Some(focused));
        let (first, again) = (bar(0), bar(1));
        assert!(field_hides(&first, 1) && !field_hides(&first, 0));
        assert!(!field_hides(&again, 1) && field_hides(&again, 0));
        assert!((2..4).all(|i| field_hides(&first, i) && field_hides(&again, i)));
        // Opened over the bar: only that one shows.
        let covered = layout(&items, 330.0, &ten, Some(3), None);
        assert!((0..3).all(|i| field_hides(&covered, i)) && !field_hides(&covered, 3));
    }

    /// The keyboard goes to a field that was asked for unless somebody has
    /// moved it meanwhile: to another field of the bar, or out of the bar.
    #[test]
    fn a_field_takes_the_keyboard_only_from_where_the_bar_knows_it_to_be() {
        let (a, b, content) = (1, 2, 3);
        // Nothing moved it, or the bar's own layout did.
        assert!(may_take_focus(true, a, a) && may_take_focus(true, b, b));
        // The app moved it out of the bar, and asked the bar for nothing.
        assert!(!may_take_focus(true, a, content) && !may_take_focus(true, b, content));
        // Another field was asked for.
        assert!(!may_take_focus(false, b, b));
    }

    #[test]
    fn the_refuge_of_the_keyboard_is_a_button_of_the_bar() {
        let mut items = vec![
            button(1, "Add", Primary, true),
            button(2, "Edit", Primary, true),
            search(3),
        ];
        let bar = |items: &[_]| layout(items, 260.0, &ten, None, None);
        let refuge = |items: &[_], last| super::refuge(&bar(items), items, last);
        let button_of = |index| {
            Some(Slot::Search {
                index,
                collapsed: true,
            })
        };
        assert_eq!(refuge(&items, Some(Slot::Item(1))), Some(Slot::Item(1)));
        assert_eq!(refuge(&items, button_of(2)), button_of(2));
        assert_eq!(refuge(&items, None), Some(Slot::Item(0)));
        items[1].enabled = false;
        assert_eq!(refuge(&items, Some(Slot::Item(1))), Some(Slot::Item(0)));
        let alone = [search(3)];
        let narrow = layout(&alone, 100.0, &ten, None, None);
        assert_eq!(super::refuge(&narrow, &alone, None), button_of(0));
        for item in &mut items {
            item.enabled = false;
        }
        assert_eq!(refuge(&items, Some(Slot::Item(0))), None);
        // An open field is none: the keyboard would leave it again.
        let wide = layout(&alone, 700.0, &ten, None, None);
        assert_eq!(super::refuge(&wide, &alone, None), None);
    }

    /// Only a search field counts as one with the focus.
    #[test]
    fn a_focused_button_changes_no_layout() {
        let items = vec![button(1, "Add", Primary, true), search(2)];
        for width in [100.0, 200.0, 400.0] {
            let plain = layout(&items, width, &ten, None, None);
            for other in [0, 9] {
                assert_eq!(layout(&items, width, &ten, None, Some(other)), plain);
            }
        }
    }
}
