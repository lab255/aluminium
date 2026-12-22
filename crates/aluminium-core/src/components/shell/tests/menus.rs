//! Phase 5b-5: how menus are drawn ([`MenuPresentation`]), decided by the
//! core for every menu it sends: the bar's, context menus, status item
//! menus and a toolbar's overflow.

use super::{mount, Caps, PLATFORMS};
use crate::protocol::{MenuPresentation as P, NativeMenu, NativeMenuEntry};
use crate::theme::Platform;
use crate::view::{Menu, MenuBar, MenuItem, StatusItem, Surface, Toolbar, ToolbarItem};
use crate::{App, Window};

/// An app with a bar of two menus (the second with a submenu and its own
/// presentation), a context menu, a status item menu and a toolbar.
fn app(app_wide: Option<P>, bar: P, own: P) -> App {
    let menu = move |title: &str, presentation: P| {
        Menu::new(title)
            .item(MenuItem::new("Item", || {}))
            .submenu(Menu::new("More").item(MenuItem::new("Sub", || {})))
            .presentation(presentation)
    };
    let app = App::new()
        .menu_bar(move || {
            MenuBar::new()
                .menu(menu("File", P::Auto))
                .menu(menu("Edit", own))
                .presentation(bar)
        })
        .status_item(move || StatusItem::new("Status").menu(menu("", own)))
        .window(
            Window::new("w", move || {
                Surface::new()
                    .test_id("surface")
                    .context_menu(move || menu("", own))
                    .into()
            })
            .toolbar(move || {
                Toolbar::new()
                    .item(ToolbarItem::button("Go"))
                    .overflow_presentation(own)
            }),
        );
    match app_wide {
        Some(p) => app.menu_presentation(p),
        None => app,
    }
}

/// Every presentation in `menu`, its submenus' included.
fn all(menu: &NativeMenu) -> Vec<P> {
    let mut out = vec![menu.presentation];
    for entry in &menu.entries {
        if let NativeMenuEntry::Submenu(sub) = entry {
            out.extend(all(sub));
        }
    }
    out
}

/// What each menu was sent as: the bar's two menus, the context menu, the
/// status item's and the toolbar's overflow.
fn sent(app: App, platform: Platform, drawn: bool) -> [P; 5] {
    let caps = match drawn {
        true => Caps::DrawnMenus,
        false => Caps::Full,
    };
    let mut ui = mount(app, platform, caps);
    let one = |menu: &NativeMenu| {
        let all = all(menu);
        assert!(all.iter().all(|p| *p == all[0]), "submenus as their parent");
        assert!(matches!(all[0], P::Native | P::Drawn), "never Auto");
        all[0]
    };
    let bar = ui.menu_bar.clone().expect("a menu bar");
    let status = ui.status_item("Status").expect("status").1.clone();
    let overflow = ui.windows[&crate::protocol::WindowId(1)]
        .toolbar
        .as_ref()
        .expect("a toolbar")
        .overflow;
    let surface = ui.find_by_test_id("surface").expect("the surface");
    assert!(ui.request_context_menu(surface, 1.0, 1.0));
    let context = ui
        .context_menu
        .as_ref()
        .expect("a context menu")
        .menu
        .clone();
    [
        one(&bar[0]),
        one(&bar[1]),
        one(&context),
        one(status.menu.as_ref().expect("a status menu")),
        overflow,
    ]
}

/// A backend that draws no menus: whatever the app asks, on every platform,
/// every menu is native.
#[test]
fn without_drawn_menus_every_menu_is_native() {
    for (_, platform) in PLATFORMS {
        for app_wide in [None, Some(P::Auto), Some(P::Drawn), Some(P::Native)] {
            for own in [P::Auto, P::Drawn, P::Native] {
                assert_eq!(
                    sent(app(app_wide, own, own), platform, false),
                    [P::Native; 5],
                    "{platform:?} {app_wide:?} {own:?}"
                );
            }
        }
    }
}

/// With the capability, `Auto` is drawn on Windows and native elsewhere,
/// and the app's choice, then the bar's, then a menu's own, override it.
#[test]
fn with_drawn_menus_auto_is_drawn_on_windows_and_each_level_overrides() {
    use P::{Auto as A, Drawn as D, Native as N};
    for (_, platform) in PLATFORMS {
        let auto = match platform {
            Platform::Windows => D,
            _ => N,
        };
        // (app, bar, a menu's own) → (File, Edit, context, status, overflow)
        let cases = [
            (None, A, A, [auto; 5]),
            (Some(N), A, A, [N; 5]),
            (Some(D), A, A, [D; 5]),
            (Some(N), D, A, [D, D, N, N, N]),
            (Some(D), N, A, [N, N, D, D, D]),
            (Some(N), A, D, [N, D, D, D, D]),
            (Some(D), D, N, [D, N, N, N, N]),
            (None, N, D, [N, D, D, D, D]),
        ];
        for (app_wide, bar, own, want) in cases {
            assert_eq!(
                sent(app(app_wide, bar, own), platform, true),
                want,
                "{platform:?} app {app_wide:?} bar {bar:?} own {own:?}"
            );
        }
    }
}

/// The bar's own presentation travels with `SetMenuBar` (version 19),
/// resolved as a menu's: it says how the strip of titles is drawn, which a
/// menu's own value cannot (a drawn bar may hold a native menu, and a
/// native bar keeps a menu that asks to be drawn native).
#[test]
fn the_bar_sends_its_own_presentation() {
    use P::{Auto as A, Drawn as D, Native as N};
    for (_, platform) in PLATFORMS {
        let auto = match platform {
            Platform::Windows => D,
            _ => N,
        };
        // (app, bar, a menu's own, drawn_menus) → the strip
        let cases = [
            (None, A, A, true, auto),
            (None, A, N, true, auto),
            (None, N, D, true, N),
            (None, D, N, true, D),
            (Some(N), A, D, true, N),
            (Some(D), A, N, true, D),
            (Some(N), D, A, true, D),
            (Some(D), D, D, false, N),
            (None, A, A, false, N),
        ];
        for (app_wide, bar, own, drawn, want) in cases {
            let caps = match drawn {
                true => Caps::DrawnMenus,
                false => Caps::Full,
            };
            let ui = mount(app(app_wide, bar, own), platform, caps);
            assert_eq!(
                ui.menu_bar_presentation, want,
                "{platform:?} app {app_wide:?} bar {bar:?} own {own:?} drawn {drawn}"
            );
        }
    }
}

/// A value from a newer peer reads as `Auto`.
#[test]
fn an_unknown_presentation_is_auto() {
    assert_eq!(P::Unknown.known(), P::Auto);
    assert_eq!(P::Drawn.known(), P::Drawn);
}
