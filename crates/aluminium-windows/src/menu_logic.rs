//! Menu logic that does not depend on the `windows` crate, so it is
//! unit-tested on every host: the Windows form of a menu (macOS-only roles
//! omitted), item labels with their shortcut text, shortcut matching, and
//! item state updates.

use aluminium_core::protocol::{
    Key, MenuItemId, MenuRole, Modifiers, NativeMenu, NativeMenuEntry, NativeMenuItem, Shortcut,
};

/// `menu` as Windows shows it: items whose role is macOS-only
/// (`MenuRole::is_macos_only`) are omitted, at every level. In a menu that
/// lost an item that way, separators left leading, trailing or doubled are
/// dropped too; a menu that lost nothing keeps its separators as the app
/// placed them.
pub(crate) fn for_windows(menu: &NativeMenu) -> NativeMenu {
    let mut omitted = false;
    let mut out = menu.clone();
    out.entries = menu
        .entries
        .iter()
        .filter_map(|entry| match entry {
            NativeMenuEntry::Item(item) if item.role.is_some_and(MenuRole::is_macos_only) => {
                omitted = true;
                None
            }
            NativeMenuEntry::Submenu(sub) => Some(NativeMenuEntry::Submenu(for_windows(sub))),
            other => Some(other.clone()),
        })
        .collect();
    if omitted {
        let separator = |e: &NativeMenuEntry| matches!(e, NativeMenuEntry::Separator);
        out.entries.dedup_by(|a, b| separator(a) && separator(b));
        while out.entries.first().is_some_and(separator) {
            out.entries.remove(0);
        }
        while out.entries.last().is_some_and(separator) {
            out.entries.pop();
        }
    }
    out
}

/// The Windows text of a key in a shortcut ("S", "F5", "Del").
fn key_text(key: Key) -> Option<String> {
    Some(match key {
        Key::Character(c) => c.to_uppercase().collect(),
        Key::Enter => "Enter".into(),
        Key::Tab => "Tab".into(),
        Key::Space => "Space".into(),
        Key::Escape => "Esc".into(),
        Key::Backspace => "Backspace".into(),
        Key::Delete => "Del".into(),
        Key::ArrowLeft => "Left".into(),
        Key::ArrowRight => "Right".into(),
        Key::ArrowUp => "Up".into(),
        Key::ArrowDown => "Down".into(),
        Key::Home => "Home".into(),
        Key::End => "End".into(),
        Key::PageUp => "PgUp".into(),
        Key::PageDown => "PgDn".into(),
        Key::F(n) => format!("F{n}"),
        _ => return None,
    })
}

/// A shortcut as Windows menus show it: "Ctrl+Shift+S".
pub(crate) fn shortcut_text(shortcut: Shortcut) -> Option<String> {
    let mut text = String::new();
    let m = shortcut.modifiers;
    for (flag, name) in [
        (Modifiers::META, "Win+"),
        (Modifiers::CONTROL, "Ctrl+"),
        (Modifiers::ALT, "Alt+"),
        (Modifiers::SHIFT, "Shift+"),
    ] {
        if m.contains(flag) {
            text.push_str(name);
        }
    }
    text.push_str(&key_text(shortcut.key)?);
    Some(text)
}

/// The text of a menu entry for `AppendMenuW`: `&` doubled (Windows reads
/// a single one as a mnemonic marker), then a tab and the shortcut, which
/// Windows right-aligns.
pub(crate) fn item_label(item: &NativeMenuItem) -> String {
    let mut label = escape_title(&item.title);
    if let Some(text) = item.shortcut.and_then(shortcut_text) {
        label.push('\t');
        label.push_str(&text);
    }
    label
}

/// A menu or submenu title with `&` escaped.
pub(crate) fn escape_title(title: &str) -> String {
    title.replace('&', "&&")
}

/// The title a native menu string shows, undoing [`item_label`]: the text
/// before the tab, with `&&` read as `&`.
pub(crate) fn title_of_label(label: &str) -> String {
    label.split('\t').next().unwrap_or("").replace("&&", "&")
}

/// The first enabled item of `menus`, depth first in menu order, whose
/// shortcut is exactly `shortcut` (the contract's menu-shortcut step).
pub(crate) fn find_shortcut(menus: &[NativeMenu], shortcut: Shortcut) -> Option<&NativeMenuItem> {
    menus
        .iter()
        .flat_map(NativeMenu::items)
        .find(|item| item.enabled && item.shortcut == Some(shortcut))
}

/// The item `id` of `menus`, if it is there.
pub(crate) fn find_item(menus: &[NativeMenu], id: MenuItemId) -> Option<&NativeMenuItem> {
    menus
        .iter()
        .flat_map(NativeMenu::items)
        .find(|item| item.id == id)
}

/// Apply `SetMenuItemState` to the item `id` of `menus`; whether it was
/// there.
pub(crate) fn set_item_state(
    menus: &mut [NativeMenu],
    id: MenuItemId,
    enabled: bool,
    checked: Option<bool>,
) -> bool {
    fn walk(menu: &mut NativeMenu, id: MenuItemId, enabled: bool, checked: Option<bool>) -> bool {
        for entry in &mut menu.entries {
            match entry {
                NativeMenuEntry::Item(item) if item.id == id => {
                    item.enabled = enabled;
                    item.checked = checked;
                    return true;
                }
                NativeMenuEntry::Submenu(sub) => {
                    if walk(sub, id, enabled, checked) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }
    menus.iter_mut().any(|m| walk(m, id, enabled, checked))
}

/// The item of `menu` reached by following `path`, one title per level
/// (submenu titles, then the item's title).
pub(crate) fn item_at_path<'a>(menu: &'a NativeMenu, path: &[&str]) -> Option<&'a NativeMenuItem> {
    let (last, parents) = path.split_last()?;
    let mut current = menu;
    for title in parents {
        current = current.entries.iter().find_map(|e| match e {
            NativeMenuEntry::Submenu(sub) if sub.title == *title => Some(sub),
            _ => None,
        })?;
    }
    current.entries.iter().find_map(|e| match e {
        NativeMenuEntry::Item(item) if item.title == *last => Some(item),
        _ => None,
    })
}

/// Command ids for the items of one native menu tree. Windows carries a
/// menu command in a 16-bit word, so core item ids (64-bit, never reused)
/// are mapped to small ids allocated per tree.
#[derive(Default, Debug)]
pub(crate) struct CommandIds {
    first: u16,
    next: u16,
    items: Vec<MenuItemId>,
}

impl CommandIds {
    /// A fresh allocation starting at `first` (non-zero: `0` means "no
    /// command" to `TrackPopupMenuEx`).
    pub(crate) fn starting_at(first: u16) -> Self {
        debug_assert!(first != 0);
        CommandIds {
            first,
            next: first,
            items: Vec::new(),
        }
    }

    /// Where the allocation starts.
    pub(crate) fn first(&self) -> u16 {
        self.first
    }

    /// Where a later allocation of `count` ids below `end` starts so that
    /// it shares none with this one: after it, or from 1 again once the
    /// space is used up.
    pub(crate) fn after(&self, count: usize, end: u16) -> u16 {
        let next = self.next.max(1);
        if usize::from(next) + count <= usize::from(end) {
            next
        } else {
            1
        }
    }

    /// The command id for `item`, allocating one; `None` once the 16-bit
    /// space is used up (the item is then shown but cannot be chosen).
    pub(crate) fn allocate(&mut self, item: MenuItemId) -> Option<u16> {
        let id = self.next;
        if id == u16::MAX {
            return None;
        }
        self.next += 1;
        self.items.push(item);
        Some(id)
    }

    /// The item a command id stands for.
    pub(crate) fn item(&self, command: u16) -> Option<MenuItemId> {
        let index = command.checked_sub(self.first)?;
        self.items.get(usize::from(index)).copied()
    }

    /// The command id of `item`, if it has one.
    pub(crate) fn command(&self, item: MenuItemId) -> Option<u16> {
        let index = self.items.iter().position(|i| *i == item)?;
        Some(self.first + index as u16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u64, title: &str) -> NativeMenuEntry {
        NativeMenuEntry::Item(NativeMenuItem::new(MenuItemId(id), title))
    }

    fn role(id: u64, role: MenuRole) -> NativeMenuEntry {
        let mut item = NativeMenuItem::new(MenuItemId(id), role.title());
        item.role = Some(role);
        item.action = false;
        item.shortcut = role.shortcut();
        NativeMenuEntry::Item(item)
    }

    fn menu(title: &str, entries: Vec<NativeMenuEntry>) -> NativeMenu {
        let mut m = NativeMenu::new(title);
        m.entries = entries;
        m
    }

    fn titles(menu: &NativeMenu) -> Vec<String> {
        menu.entries
            .iter()
            .map(|e| match e {
                NativeMenuEntry::Item(i) => i.title.clone(),
                NativeMenuEntry::Submenu(s) => format!("[{}]", s.title),
                NativeMenuEntry::Separator => "-".into(),
                _ => "?".into(),
            })
            .collect()
    }

    #[test]
    fn macos_only_roles_are_omitted_with_the_separators_they_strand() {
        use NativeMenuEntry::Separator;
        let app = menu(
            "App",
            vec![
                item(1, "About"),
                Separator,
                role(2, MenuRole::Services),
                Separator,
                role(3, MenuRole::Hide),
                role(4, MenuRole::HideOthers),
                role(5, MenuRole::ShowAll),
                Separator,
                role(6, MenuRole::Quit),
            ],
        );
        assert_eq!(titles(&for_windows(&app)), ["About", "-", "Quit"]);

        let window = menu(
            "Window",
            vec![
                role(7, MenuRole::Minimize),
                role(8, MenuRole::Zoom),
                Separator,
                role(9, MenuRole::BringAllToFront),
            ],
        );
        assert_eq!(titles(&for_windows(&window)), ["Minimize", "Zoom"]);

        let leading = menu(
            "M",
            vec![role(10, MenuRole::Hide), Separator, item(11, "Open")],
        );
        assert_eq!(titles(&for_windows(&leading)), ["Open"]);
    }

    #[test]
    fn separators_the_app_placed_are_kept_when_nothing_is_omitted_beside_them() {
        use NativeMenuEntry::Separator;
        let m = menu(
            "File",
            vec![
                Separator,
                item(1, "New"),
                Separator,
                Separator,
                item(2, "Open"),
            ],
        );
        assert_eq!(titles(&for_windows(&m)), ["-", "New", "-", "-", "Open"]);
    }

    #[test]
    fn submenus_are_tidied_too() {
        use NativeMenuEntry::Separator;
        let m = menu(
            "Top",
            vec![
                item(1, "One"),
                NativeMenuEntry::Submenu(menu(
                    "Sub",
                    vec![item(2, "Two"), Separator, role(3, MenuRole::Services)],
                )),
            ],
        );
        let out = for_windows(&m);
        assert_eq!(titles(&out), ["One", "[Sub]"]);
        match &out.entries[1] {
            NativeMenuEntry::Submenu(sub) => assert_eq!(titles(sub), ["Two"]),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn shortcuts_read_as_windows_writes_them() {
        let s = |key, m| shortcut_text(Shortcut::new(key, m)).unwrap();
        assert_eq!(s(Key::Character('s'), Modifiers::CONTROL), "Ctrl+S");
        assert_eq!(
            s(Key::Character('z'), Modifiers::CONTROL | Modifiers::SHIFT),
            "Ctrl+Shift+Z"
        );
        assert_eq!(s(Key::F(5), Modifiers::NONE), "F5");
        assert_eq!(
            s(Key::Delete, Modifiers::CONTROL | Modifiers::ALT),
            "Ctrl+Alt+Del"
        );
        assert_eq!(s(Key::Character('q'), Modifiers::META), "Win+Q");
    }

    #[test]
    fn labels_escape_ampersands_and_carry_the_shortcut_after_a_tab() {
        let mut save = NativeMenuItem::new(MenuItemId(1), "Save & Close");
        save.shortcut = Some(Shortcut::new(Key::Character('w'), Modifiers::CONTROL));
        assert_eq!(item_label(&save), "Save && Close\tCtrl+W");
        assert_eq!(title_of_label(&item_label(&save)), "Save & Close");
        assert_eq!(
            item_label(&NativeMenuItem::new(MenuItemId(2), "Plain")),
            "Plain"
        );
    }

    #[test]
    fn the_first_enabled_item_depth_first_takes_a_shortcut() {
        let ctrl_s = Shortcut::new(Key::Character('s'), Modifiers::CONTROL);
        let with = |id: u64, enabled: bool| {
            let mut i = NativeMenuItem::new(MenuItemId(id), format!("item {id}"));
            i.shortcut = Some(ctrl_s);
            i.enabled = enabled;
            NativeMenuEntry::Item(i)
        };
        let menus = vec![
            menu(
                "File",
                vec![
                    with(1, false),
                    NativeMenuEntry::Submenu(menu("More", vec![with(2, true)])),
                ],
            ),
            menu("Edit", vec![with(3, true)]),
        ];
        assert_eq!(
            find_shortcut(&menus, ctrl_s).map(|i| i.id),
            Some(MenuItemId(2))
        );
        let ctrl_shift_s =
            Shortcut::new(Key::Character('s'), Modifiers::CONTROL | Modifiers::SHIFT);
        assert!(
            find_shortcut(&menus, ctrl_shift_s).is_none(),
            "modifiers match exactly"
        );
    }

    #[test]
    fn item_state_updates_find_the_item_at_any_depth() {
        let mut menus = vec![menu(
            "File",
            vec![NativeMenuEntry::Submenu(menu(
                "Recent",
                vec![item(7, "a.txt")],
            ))],
        )];
        assert!(set_item_state(&mut menus, MenuItemId(7), false, Some(true)));
        let item = find_item(&menus, MenuItemId(7)).unwrap();
        assert!(!item.enabled);
        assert_eq!(item.checked, Some(true));
        assert!(!set_item_state(&mut menus, MenuItemId(8), true, None));
    }

    #[test]
    fn a_path_names_an_item_through_its_submenus() {
        let m = menu(
            "",
            vec![
                item(1, "Open"),
                NativeMenuEntry::Submenu(menu("Share", vec![item(2, "Mail")])),
            ],
        );
        assert_eq!(
            item_at_path(&m, &["Open"]).map(|i| i.id),
            Some(MenuItemId(1))
        );
        assert_eq!(
            item_at_path(&m, &["Share", "Mail"]).map(|i| i.id),
            Some(MenuItemId(2))
        );
        assert!(
            item_at_path(&m, &["Share"]).is_none(),
            "a submenu is not an item"
        );
        assert!(item_at_path(&m, &[]).is_none());
    }

    #[test]
    fn command_ids_map_both_ways_and_stop_at_the_16_bit_limit() {
        let mut ids = CommandIds::starting_at(0x8000);
        assert_eq!(ids.allocate(MenuItemId(40)), Some(0x8000));
        assert_eq!(ids.allocate(MenuItemId(41)), Some(0x8001));
        assert_eq!(ids.item(0x8001), Some(MenuItemId(41)));
        assert_eq!(ids.command(MenuItemId(40)), Some(0x8000));
        assert_eq!(ids.item(0x7FFF), None);
        assert_eq!(ids.item(0x8002), None);
        // A later bar's ids are new, until the space is used up.
        assert_eq!(CommandIds::default().after(3, 0x8000), 1);
        let mut bar = CommandIds::starting_at(0x7FFB);
        assert_eq!(bar.allocate(MenuItemId(1)), Some(0x7FFB));
        assert_eq!(bar.first(), 0x7FFB);
        assert_eq!(bar.after(4, 0x8000), 0x7FFC);
        assert_eq!(bar.after(5, 0x8000), 1);
        assert_eq!(bar.item(0x7FFC), None);
        let mut full = CommandIds::starting_at(u16::MAX - 1);
        assert!(full.allocate(MenuItemId(1)).is_some());
        assert_eq!(full.allocate(MenuItemId(2)), None);
    }
}
