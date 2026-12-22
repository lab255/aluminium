//! A grid's key table, from step 2 on (`WAVE6.md` §6.4). The backend does
//! step 1, the text system, and sends `KeyDown` only for a press it did
//! not take; this says what happens to that press, once, in the core.

use crate::protocol::{Key, Modifiers, Shortcut};

/// Who copies with Ctrl-C on Windows and Linux.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum CopyKey {
    /// Ctrl-C copies while there is a selection (and clears it), and goes
    /// to the program otherwise. Ctrl-Shift-C and Ctrl-Insert always copy.
    #[default]
    CtrlCWithSelection,
    /// Only Ctrl-Shift-C and Ctrl-Insert copy; Ctrl-C always goes to the
    /// program.
    CtrlShiftOnly,
}

/// What Tab does in a grid.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum TabKey {
    /// Tab and Shift-Tab go to the program; Ctrl-Tab leaves the grid.
    #[default]
    Program,
    /// Tab and Shift-Tab move the focus, as in a form.
    MovesFocus,
}

/// How far a history key scrolls.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ScrollBy {
    Lines(i32),
    Pages(i32),
    Start,
    End,
}

/// What a press does.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum KeyAction {
    /// Step 2: move the focus on.
    FocusNext,
    /// Step 2: move the focus back.
    FocusPrevious,
    /// Steps 3 and 6, and a read-only grid's other keys: the window's
    /// shortcuts, menus and default buttons get it.
    Window,
    /// Step 4.
    Copy,
    Paste,
    SelectAll,
    /// Step 5.
    Scroll(ScrollBy),
    /// Step 7: `CellInput::Key`.
    Program,
}

impl KeyAction {
    /// Whether the grid takes the press: everything but [`KeyAction::Window`].
    pub fn consumed(self) -> bool {
        self != KeyAction::Window
    }
}

/// What the table needs to know.
#[derive(Clone, Debug, Default)]
pub struct KeyContext<'a> {
    /// Command-key platform rules (macOS).
    pub mac: bool,
    /// The grid takes text and keys (`GridMode::Interactive` with an
    /// input handler).
    pub interactive: bool,
    pub tab: TabKey,
    pub copy_key: CopyKey,
    pub has_selection: bool,
    pub has_history: bool,
    /// `.pass_through([..])`.
    pub pass_through: &'a [Shortcut],
}

/// Steps 2 to 7 of §6.4 for one press, in order: the first that takes it
/// decides.
pub fn classify(key: Key, m: Modifiers, cx: &KeyContext<'_>) -> KeyAction {
    let ctrl = m.contains(Modifiers::CONTROL);
    let shift = m.contains(Modifiers::SHIFT);
    let alt = m.contains(Modifiers::ALT);
    let cmd = m.contains(Modifiers::META);
    let only = |want: Modifiers| m == want;
    // 2. Focus escape: Ctrl-Tab always, Tab with `TabKey::MovesFocus`.
    if key == Key::Tab {
        let moves = ctrl || cx.tab == TabKey::MovesFocus;
        if moves && !alt && !cmd {
            return if shift {
                KeyAction::FocusPrevious
            } else {
                KeyAction::FocusNext
            };
        }
    }
    // 3. The app's own shortcuts.
    if cx
        .pass_through
        .iter()
        .any(|s| s.key == key && s.modifiers == m)
    {
        return KeyAction::Window;
    }
    // 4. Clipboard.
    let letter = |c: char| key == Key::Character(c);
    if cx.mac {
        if only(Modifiers::META) {
            if letter('c') {
                return KeyAction::Copy;
            }
            if letter('v') && cx.interactive {
                return KeyAction::Paste;
            }
            if letter('a') {
                return KeyAction::SelectAll;
            }
        }
    } else {
        let ctrl_shift = Modifiers::CONTROL | Modifiers::SHIFT;
        if only(ctrl_shift) && letter('c') || only(Modifiers::CONTROL) && key == Key::Insert {
            return KeyAction::Copy;
        }
        if cx.interactive
            && (only(ctrl_shift) && letter('v') || only(Modifiers::SHIFT) && key == Key::Insert)
        {
            return KeyAction::Paste;
        }
        if only(ctrl_shift) && letter('a') {
            return KeyAction::SelectAll;
        }
        if only(Modifiers::CONTROL)
            && letter('c')
            && cx.has_selection
            && cx.copy_key == CopyKey::CtrlCWithSelection
        {
            return KeyAction::Copy;
        }
    }
    // 5. History.
    if cx.has_history {
        let scroll = match key {
            Key::PageUp => Some(ScrollBy::Pages(-1)),
            Key::PageDown => Some(ScrollBy::Pages(1)),
            Key::Home => Some(ScrollBy::Start),
            Key::End => Some(ScrollBy::End),
            Key::ArrowUp if !cx.interactive => Some(ScrollBy::Lines(-1)),
            Key::ArrowDown if !cx.interactive => Some(ScrollBy::Lines(1)),
            _ => None,
        };
        let plain_ok = !cx.interactive && m.is_empty();
        if let Some(by) = scroll {
            if only(Modifiers::SHIFT) || plain_ok {
                return KeyAction::Scroll(by);
            }
        }
    }
    // 6. Window shortcuts.
    if cx.mac {
        if cmd {
            return KeyAction::Window;
        }
    } else {
        let ctrl_shift_letter = ctrl
            && shift
            && !alt
            && !cmd
            && matches!(key, Key::Character(c) if c.is_ascii_alphabetic());
        if ctrl_shift_letter || only(Modifiers::ALT) && key == Key::F(4) {
            return KeyAction::Window;
        }
    }
    // 7. The program; a read-only grid has none.
    if cx.interactive {
        KeyAction::Program
    } else {
        KeyAction::Window
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Key::*;

    const C: Modifiers = Modifiers::CONTROL;
    const S: Modifiers = Modifiers::SHIFT;
    const A: Modifiers = Modifiers::ALT;
    const M: Modifiers = Modifiers::META;
    const N: Modifiers = Modifiers::NONE;

    fn cx(mac: bool) -> KeyContext<'static> {
        KeyContext {
            mac,
            interactive: true,
            has_history: true,
            ..KeyContext::default()
        }
    }

    #[test]
    fn each_step_in_order() {
        let pc = cx(false);
        // 2.
        assert_eq!(classify(Tab, C, &pc), KeyAction::FocusNext);
        assert_eq!(classify(Tab, C | S, &pc), KeyAction::FocusPrevious);
        assert_eq!(classify(Tab, N, &pc), KeyAction::Program);
        let moves = KeyContext {
            tab: TabKey::MovesFocus,
            ..cx(false)
        };
        assert_eq!(classify(Tab, N, &moves), KeyAction::FocusNext);
        assert_eq!(classify(Tab, S, &moves), KeyAction::FocusPrevious);
        // 4.
        assert_eq!(classify(Character('c'), C | S, &pc), KeyAction::Copy);
        assert_eq!(classify(Character('v'), C | S, &pc), KeyAction::Paste);
        assert_eq!(classify(Character('a'), C | S, &pc), KeyAction::SelectAll);
        assert_eq!(classify(Insert, C, &pc), KeyAction::Copy);
        assert_eq!(classify(Insert, S, &pc), KeyAction::Paste);
        assert_eq!(classify(Character('c'), C, &pc), KeyAction::Program);
        let selected = KeyContext {
            has_selection: true,
            ..cx(false)
        };
        assert_eq!(classify(Character('c'), C, &selected), KeyAction::Copy);
        let strict = KeyContext {
            has_selection: true,
            copy_key: CopyKey::CtrlShiftOnly,
            ..cx(false)
        };
        assert_eq!(classify(Character('c'), C, &strict), KeyAction::Program);
        // 5.
        assert_eq!(
            classify(PageUp, S, &pc),
            KeyAction::Scroll(ScrollBy::Pages(-1))
        );
        assert_eq!(classify(End, S, &pc), KeyAction::Scroll(ScrollBy::End));
        assert_eq!(classify(PageUp, N, &pc), KeyAction::Program);
        let fresh = KeyContext {
            has_history: false,
            ..cx(false)
        };
        assert_eq!(classify(PageUp, S, &fresh), KeyAction::Program);
        // 6.
        assert_eq!(classify(Character('n'), C | S, &pc), KeyAction::Window);
        assert_eq!(classify(F(4), A, &pc), KeyAction::Window);
        // 7.
        for (k, m) in [
            (Enter, N),
            (Escape, N),
            (Backspace, N),
            (F(5), N),
            (Character('c'), C),
            (ArrowUp, N),
        ] {
            assert_eq!(classify(k, m, &pc), KeyAction::Program, "{k:?}");
        }
    }

    #[test]
    fn the_mac_table() {
        let mac = cx(true);
        assert_eq!(classify(Character('c'), M, &mac), KeyAction::Copy);
        assert_eq!(classify(Character('v'), M, &mac), KeyAction::Paste);
        assert_eq!(classify(Character('a'), M, &mac), KeyAction::SelectAll);
        assert_eq!(classify(Character('n'), M, &mac), KeyAction::Window);
        assert_eq!(classify(Character('c'), C, &mac), KeyAction::Program);
        assert_eq!(classify(Character('v'), C | S, &mac), KeyAction::Program);
    }

    #[test]
    fn pass_through_comes_before_the_clipboard() {
        let keys = [Shortcut::new(Character('v'), C | S)];
        let cx = KeyContext {
            pass_through: &keys,
            ..cx(false)
        };
        assert_eq!(classify(Character('v'), C | S, &cx), KeyAction::Window);
    }

    #[test]
    fn read_only_scrolls_with_plain_keys_and_lets_the_rest_go() {
        let ro = KeyContext {
            interactive: false,
            ..cx(false)
        };
        assert_eq!(
            classify(ArrowUp, N, &ro),
            KeyAction::Scroll(ScrollBy::Lines(-1))
        );
        assert_eq!(
            classify(PageDown, N, &ro),
            KeyAction::Scroll(ScrollBy::Pages(1))
        );
        assert_eq!(classify(Home, N, &ro), KeyAction::Scroll(ScrollBy::Start));
        assert_eq!(classify(Enter, N, &ro), KeyAction::Window);
        assert_eq!(classify(Escape, N, &ro), KeyAction::Window);
        assert_eq!(classify(Character('x'), N, &ro), KeyAction::Window);
        // Plain Tab goes on: the window moves the focus as from any view.
        assert_eq!(classify(Tab, N, &ro), KeyAction::Window);
        assert_eq!(classify(Tab, C, &ro), KeyAction::FocusNext);
        // No paste: Ctrl-Shift-V goes on to the window.
        assert_eq!(classify(Character('v'), C | S, &ro), KeyAction::Window);
        assert_eq!(classify(Character('c'), C | S, &ro), KeyAction::Copy);
    }
}
