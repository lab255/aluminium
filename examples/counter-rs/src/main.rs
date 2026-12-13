//! The canonical Aluminium example: a counter with reactive text, semantic
//! spacing, commands with shortcuts, and a disabled-state binding — on real
//! native widgets.
//!
//! * `Page` is the window's content root: it fills the window and keeps the
//!   platform's window margin; the `VStack` inside it grows to fill the page
//!   and centres the counter both ways, at any window size.
//! * Spacing and type come from the theme: the count in the large-title
//!   role, `Space::Button` between push buttons. No numbers.
//! * Increment, Decrement and Reset are also commands in a "Counter" menu,
//!   with the platform's primary-modifier shortcuts (⌘ on macOS, Ctrl
//!   elsewhere). Their enabled state is the same binding the buttons use.
//!
//! Run natively:            cargo run -p counter-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p counter-rs

use aluminium::prelude::*;

fn main() -> Result<(), aluminium::AluError> {
    app().0.run()
}

/// The app, and the state it owns (returned for the tests).
fn app() -> (App, Signal<i64>) {
    // The count is app state: the window and the menu bar both use it.
    // The state lives in a scope of its own, which goes when the app and
    // its windows do.
    let (scope, count) = aluminium::reactive::create_scope(|| signal(0i64));
    let owner = Owner::new(scope);
    let app = App::new()
        // TODO(WS-10B): declare these as `Commands`, so each idiom places
        // them (menu bar on macOS, command bar on Windows, primary menu on
        // GNOME). Until then they are a menu of the menu bar.
        .menu_bar(move || commands(count))
        .window(
            Window::new("Counter", move || {
                owner.hold();
                ui(count)
            })
            // Window sizes are the app's choice; no token describes
            // them. The minimum holds the count and its three buttons
            // inside the window margin on every platform.
            .size(320.0, 220.0)
            // As above.
            .min_size(280.0, 200.0),
        );
    (app, count)
}

/// Owns the scope the app's state lives in, and disposes it when its last
/// holder lets go: the window builder (so the state goes with the app)
/// and each window built from it (so no window outlives its state).
#[derive(Clone)]
struct Owner {
    // Held, never read: the last clone dropped disposes the scope.
    _scope: std::rc::Rc<OwnedScope>,
}

struct OwnedScope(aluminium::reactive::Scope);

impl Drop for OwnedScope {
    fn drop(&mut self) {
        aluminium::reactive::dispose_scope(self.0);
    }
}

impl Owner {
    fn new(scope: aluminium::reactive::Scope) -> Self {
        Owner {
            _scope: std::rc::Rc::new(OwnedScope(scope)),
        }
    }

    /// Keep the state alive while the window being built is open.
    fn hold(&self) {
        let held = self.clone();
        on_cleanup(move || drop(held));
    }
}

/// The standard menus, plus the counter's own commands.
fn commands(count: Signal<i64>) -> MenuBar {
    MenuBar::new()
        .menu(Menu::standard_file())
        .menu(
            Menu::new("Counter")
                .item(
                    MenuItem::new("Increment", move || count.update(|c| *c += 1))
                        .shortcut(Shortcut::primary('=')),
                )
                .item(
                    MenuItem::new("Decrement", move || count.update(|c| *c -= 1))
                        .shortcut(Shortcut::primary('-')),
                )
                .separator()
                .item(
                    MenuItem::new("Reset", move || count.set(0))
                        .shortcut(Shortcut::primary('r'))
                        .enabled(move || count.get() != 0),
                ),
        )
        .menu(Menu::standard_window())
}

fn ui(count: Signal<i64>) -> View {
    Page::new()
        .child(
            VStack::new()
                .grow()
                .align(Align::Center)
                .justify(Justify::Center)
                .spacing(Space::Group)
                .child(
                    Text::dynamic(move || count.get().to_string())
                        .text_style(TextRole::LargeTitle)
                        .a11y_label("Count"),
                )
                .child(
                    HStack::new()
                        .spacing(Space::Button)
                        .child(Button::new("−1").on_click(move || count.update(|c| *c -= 1)))
                        .child(
                            Button::new("Reset")
                                .on_click(move || count.set(0))
                                .enabled(move || count.get() != 0),
                        )
                        .child(Button::new("+1").on_click(move || count.update(|c| *c += 1))),
                ),
        )
        .into()
}

#[cfg(test)]
mod owner_tests {
    use super::*;

    /// Dropping the app disposes the state it built, so building it again
    /// (as the test kit does, many times) leaves no signals behind.
    #[test]
    fn dropping_the_app_disposes_its_state() {
        let (app, count) = app();
        assert!(count.try_get().is_some());
        drop(app);
        assert!(count.try_get().is_none());
    }
}
