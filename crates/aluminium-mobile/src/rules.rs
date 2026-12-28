//! The iOS backend's decisions that need no UIKit, kept apart so their
//! tests run on every host.

/// What to do with a scene the system connects.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SceneUse {
    /// The first one: start the core and create its windows here.
    Start,
    /// The app's scene was discarded and this one replaces it: move the
    /// windows here.
    Reattach,
    /// Not for the app's windows.
    Ignore,
}

/// `application_role`: the session is an ordinary application one, not an
/// external display's (which iOS before 27 connects by itself, and which
/// takes no touches). `running`: whether the app has started, and if so
/// whether its scene is still connected.
pub(crate) fn scene_use(application_role: bool, running: Option<bool>) -> SceneUse {
    match (application_role, running) {
        (false, _) | (true, Some(true)) => SceneUse::Ignore,
        (true, None) => SceneUse::Start,
        (true, Some(false)) => SceneUse::Reattach,
    }
}

/// A rectangle in screen coordinates, y-down.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct ScreenRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl ScreenRect {
    fn right(self) -> f64 {
        self.x + self.width
    }

    fn bottom(self) -> f64 {
        self.y + self.height
    }
}

/// How far a docked keyboard covers `view` from the bottom.
///
/// Docked means along the whole bottom edge of the screen. A floating
/// keyboard is narrower and an undocked or split one is higher up; both can
/// be moved out of the way, so they take no space wherever the view is. A
/// hidden keyboard is below the screen.
pub(crate) fn keyboard_overlap(keyboard: ScreenRect, screen: ScreenRect, view: ScreenRect) -> f64 {
    // Frames converted between coordinate spaces are a little off.
    const SLACK: f64 = 1.0;
    let docked = keyboard.height > 0.0
        && keyboard.x <= screen.x + SLACK
        && keyboard.right() >= screen.right() - SLACK
        && keyboard.bottom() >= screen.bottom() - SLACK;
    let beside = keyboard.right() <= view.x || keyboard.x >= view.right();
    if !docked || beside {
        return 0.0;
    }
    (view.bottom() - keyboard.y).clamp(0.0, view.height.max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_application_scene_starts_the_app() {
        assert_eq!(scene_use(true, None), SceneUse::Start);
    }

    #[test]
    fn an_external_display_never_gets_the_windows() {
        for running in [None, Some(true), Some(false)] {
            assert_eq!(scene_use(false, running), SceneUse::Ignore, "{running:?}");
        }
    }

    #[test]
    fn a_second_scene_takes_the_windows_only_once_the_first_is_gone() {
        assert_eq!(scene_use(true, Some(true)), SceneUse::Ignore);
        assert_eq!(scene_use(true, Some(false)), SceneUse::Reattach);
    }

    const fn rect(x: f64, y: f64, width: f64, height: f64) -> ScreenRect {
        ScreenRect {
            x,
            y,
            width,
            height,
        }
    }

    const SCREEN: ScreenRect = rect(0.0, 0.0, 834.0, 1210.0);
    const DOCKED: ScreenRect = rect(0.0, 870.0, 834.0, 340.0);
    /// A window that does not fill the screen, its bottom 100 above the
    /// screen's.
    const SMALL: ScreenRect = rect(300.0, 500.0, 400.0, 610.0);

    #[test]
    fn a_docked_keyboard_covers_what_is_below_its_top() {
        assert_eq!(keyboard_overlap(DOCKED, SCREEN, SCREEN), 340.0);
        assert_eq!(keyboard_overlap(DOCKED, SCREEN, SMALL), 240.0);
        let above = rect(0.0, 100.0, 400.0, 500.0);
        assert_eq!(keyboard_overlap(DOCKED, SCREEN, above), 0.0);
        let low = rect(0.0, 900.0, 400.0, 200.0);
        assert_eq!(keyboard_overlap(DOCKED, SCREEN, low), 200.0, "all of it");
    }

    #[test]
    fn a_hidden_or_unknown_keyboard_covers_nothing() {
        let hidden = rect(0.0, 1210.0, 834.0, 340.0);
        assert_eq!(keyboard_overlap(hidden, SCREEN, SCREEN), 0.0);
        let unknown = rect(0.0, 0.0, 0.0, 0.0);
        assert_eq!(keyboard_overlap(unknown, SCREEN, SCREEN), 0.0);
    }

    #[test]
    fn a_floating_keyboard_covers_nothing() {
        // Across the small window's bottom edge, and at the screen's.
        let across = rect(340.0, 900.0, 320.0, 260.0);
        assert_eq!(keyboard_overlap(across, SCREEN, SMALL), 0.0);
        let lowest = rect(340.0, 950.0, 320.0, 260.0);
        assert_eq!(keyboard_overlap(lowest, SCREEN, SMALL), 0.0);
        assert_eq!(keyboard_overlap(lowest, SCREEN, SCREEN), 0.0);
    }

    #[test]
    fn an_undocked_keyboard_covers_nothing() {
        let undocked = rect(0.0, 700.0, 834.0, 340.0);
        assert_eq!(keyboard_overlap(undocked, SCREEN, SMALL), 0.0);
    }

    #[test]
    fn a_window_beside_the_keyboard_loses_nothing() {
        // On another screen to the right, in the same coordinates.
        let elsewhere = rect(900.0, 500.0, 400.0, 610.0);
        assert_eq!(keyboard_overlap(DOCKED, SCREEN, elsewhere), 0.0);
    }
}
