//! Wave 5, phase 5b-5: behaviours with a default and a typed override,
//! against the headless reference. Each default is checked beside its
//! override.

use aluminium_core::components::shell::{AlertAction, Dialog};
use aluminium_core::headless::{headless_capabilities, HeadlessUi};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    ButtonRole, Event, Key, MenuRole, Modifiers, Mutation, WindowControls, WindowId,
    WindowPlacement,
};
use aluminium_core::runtime::{on_close_requested, request_quit, CloseDecision, WindowHandle};
use aluminium_core::UiCore;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const W: WindowId = WindowId(1);

fn window(title: &str) -> Window {
    Window::new(title.to_string(), || Text::new("content").into()).size(400.0, 300.0)
}

// ---- window controls -------------------------------------------------------

/// Everything is on by default, and stays the platform's size minimum.
#[test]
fn a_window_has_every_control_by_default() {
    let mut ui = HeadlessUi::new(App::new().window(window("w")));
    assert_eq!(ui.windows[&W].controls, WindowControls::ALL);
    ui.resize(W, 500.0, 350.0);
    assert_eq!(
        (ui.windows[&W].width, ui.windows[&W].height),
        (500.0, 350.0)
    );
    assert!(ui.minimize(W) && ui.windows[&W].minimized);
    assert!(ui.zoom(W) && ui.windows[&W].zoomed);
    ui.request_close(W);
    assert!(!ui.windows[&W].open);
}

/// Each control that is off is off for the user, and leaves the others on;
/// a fixed size takes zoom with it, whatever order the app says so in.
#[test]
fn a_control_that_is_off_is_refused_and_the_others_stay() {
    let mut ui = HeadlessUi::new(
        App::new()
            .window(window("fixed").resizable(false).zoomable(true))
            .window(window("no minimise").minimizable(false))
            .window(window("no zoom").zoomable(false))
            .window(window("no close").closable(false)),
    );
    let (fixed, no_min, no_zoom, no_close) = (WindowId(1), WindowId(2), WindowId(3), WindowId(4));

    ui.resize(fixed, 900.0, 900.0);
    assert_eq!(
        (ui.windows[&fixed].width, ui.windows[&fixed].height),
        (400.0, 300.0)
    );
    assert!(!ui.zoom(fixed));
    assert!(ui.minimize(fixed));

    assert!(!ui.minimize(no_min));
    assert!(ui.zoom(no_min));

    assert!(!ui.zoom(no_zoom));
    ui.resize(no_zoom, 500.0, 350.0);
    assert_eq!(ui.windows[&no_zoom].width, 500.0);

    ui.request_close(no_close);
    assert!(ui.windows[&no_close].open);
    assert!(ui.minimize(no_close) && ui.zoom(no_close));
}

/// The menu bar's Close, Minimise and Zoom, and their shortcuts, respect
/// the window they act on.
#[test]
fn the_window_menu_respects_the_key_windows_controls() {
    let app = |shape: fn(Window) -> Window| {
        App::new().window(shape(window("w"))).menu_bar(|| {
            MenuBar::new().menu(
                Menu::new("Window")
                    .item(MenuItem::role(MenuRole::Minimize))
                    .item(MenuItem::role(MenuRole::Zoom))
                    .item(MenuItem::role(MenuRole::CloseWindow)),
            )
        })
    };
    let choose = |ui: &mut HeadlessUi| {
        for title in ["Minimize", "Zoom", "Close Window"] {
            ui.choose_menu_item(&["Window", title]).expect("the item");
        }
        let w = &ui.windows[&W];
        (w.minimized, w.zoomed, w.open)
    };
    let mut on = HeadlessUi::new(app(|w| w));
    assert_eq!(choose(&mut on), (true, true, false));
    let mut off = HeadlessUi::new(app(|w| {
        w.resizable(false).minimizable(false).closable(false)
    }));
    assert_eq!(choose(&mut off), (false, false, true));
}

/// A fixed size is the app's exact size, not raised to the default minimum.
#[test]
fn a_window_of_fixed_size_has_its_size_for_a_minimum() {
    let core = UiCore::new(
        App::new()
            .window(window("small").size(120.0, 80.0).resizable(false))
            .window(window("free").min_size(150.0, 90.0)),
    );
    let batch = core.init();
    let minimums: Vec<(f32, f32)> = batch
        .iter()
        .filter_map(|m| match m {
            Mutation::CreateWindow {
                min_width,
                min_height,
                ..
            } => Some((*min_width, *min_height)),
            _ => None,
        })
        .collect();
    assert_eq!(minimums, [(120.0, 80.0), (150.0, 90.0)]);
}

/// The app is not bound by `closable(false)`, and quitting is not closing:
/// the window's `on_close_requested` is asked by a quit alone.
#[test]
fn the_app_and_a_quit_close_what_the_user_may_not() {
    let asked = Rc::new(Cell::new(0));
    let handle: Rc<RefCell<Option<WindowHandle>>> = Rc::default();
    let refuse = Rc::new(Cell::new(true));
    let app = || {
        let (asked, handle, refuse) = (asked.clone(), handle.clone(), refuse.clone());
        App::new().window(
            Window::new("w", move || {
                *handle.borrow_mut() = WindowHandle::current();
                let (asked, refuse) = (asked.clone(), refuse.clone());
                on_close_requested(move || {
                    asked.set(asked.get() + 1);
                    if refuse.get() {
                        CloseDecision::Cancel
                    } else {
                        CloseDecision::Close
                    }
                });
                Button::new("Quit").on_click(request_quit).into()
            })
            .closable(false),
        )
    };
    let mut ui = HeadlessUi::new(app());
    // Even a backend that reports the request, having kept its button.
    ui.deliver(Event::WindowCloseRequested { window: W });
    assert!(ui.windows[&W].open);
    assert_eq!(
        asked.get(),
        0,
        "the app is not asked for a close it ruled out"
    );
    ui.click("Quit");
    assert_eq!(asked.get(), 1);
    assert!(!ui.is_quit(), "it refused the quit");
    refuse.set(false);
    ui.click("Quit");
    assert!(
        ui.is_quit(),
        "closable(false) is no reason to refuse a quit"
    );

    let mut ui = HeadlessUi::new(app());
    handle.borrow().as_ref().expect("the window").close();
    ui.flush();
    assert!(!ui.windows[&W].open);
}

/// Without the capabilities the core asks for the defaults, and keeps the
/// one promise it can keep alone.
#[test]
fn a_backend_without_window_controls_hears_the_defaults_and_the_core_refuses_the_close() {
    let mut caps = headless_capabilities();
    caps.window_controls = false;
    caps.window_placement = false;
    let mut ui = HeadlessUi::with_capabilities(
        App::new().window(
            window("w")
                .closable(false)
                .minimizable(false)
                .placement(WindowPlacement::Centered),
        ),
        caps,
    );
    assert_eq!(ui.windows[&W].controls, WindowControls::ALL);
    assert_eq!(ui.windows[&W].placement, WindowPlacement::Auto);
    ui.request_close(W);
    assert!(ui.windows[&W].open);
}

/// A backend that goes away closes every window, whatever the user may do.
#[test]
fn take_down_window_asks_nobody() {
    let core = UiCore::new(App::new().window(window("w").closable(false)));
    core.init();
    let batch = core.take_down_window(W);
    assert!(batch
        .iter()
        .any(|m| matches!(m, Mutation::CloseWindow { window } if *window == W)));
    assert!(core.take_down_window(W).is_empty(), "closed already");
}

// ---- window placement ------------------------------------------------------

#[test]
fn a_window_opens_where_the_platform_likes_unless_the_app_says() {
    let at = WindowPlacement::At { x: 12.0, y: 34.0 };
    let ui = HeadlessUi::new(
        App::new()
            .window(window("auto"))
            .window(window("centred").placement(WindowPlacement::Centered))
            .window(window("at").placement(at)),
    );
    let placed: Vec<WindowPlacement> = (1..=3)
        .map(|id| ui.windows[&WindowId(id)].placement)
        .collect();
    assert_eq!(
        placed,
        [WindowPlacement::Auto, WindowPlacement::Centered, at]
    );
}

// ---- dismissal --------------------------------------------------------------

/// How a panel is shown.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Panel {
    Popover,
    /// With a cancel action, or only a "Save".
    Dialog {
        cancel: bool,
    },
}

/// A window whose own Cancel button logs "beneath", with `panel` open over
/// it, and a field in the panel.
fn panel_app(panel: Panel, dismissal: Dismissal, modal: bool) -> (HeadlessUi, Signal<Vec<String>>) {
    let log = signal(Vec::<String>::new());
    let add = move |entry: &str| log.update(|l| l.push(entry.to_string()));
    let app = App::new().window(
        Window::new("w", move || {
            Column::new()
                .child(Button::new("Open").on_click(move || {
                    let content = || TextInput::new().test_id("field");
                    match panel {
                        Panel::Popover => {
                            Popover::new(move || content().into())
                                .dismissal(dismissal)
                                .on_dismiss(move || add("dismissed"))
                                .show();
                        }
                        Panel::Dialog { cancel } => {
                            let mut dialog = Dialog::new("Edit", content)
                                .action(AlertAction::default("Save"))
                                .dismissal(dismissal)
                                .on_action(move |i| add(&format!("{i:?}")));
                            if cancel {
                                dialog = dialog.action(AlertAction::cancel());
                            }
                            dialog.show();
                        }
                    }
                }))
                .child(
                    Button::new("Beneath")
                        .role(ButtonRole::Cancel)
                        .on_click(move || add("beneath")),
                )
                .into()
        })
        .size(500.0, 400.0),
    );
    let mut caps = headless_capabilities();
    caps.modal_surfaces = modal;
    let mut ui = HeadlessUi::with_capabilities(app, caps);
    ui.click("Open");
    assert!(ui.find_by_test_id("field").is_some());
    (ui, log)
}

/// Each way to dismiss does so exactly when the app says it may, from the
/// panel and from a field in it, and never reaches the content beneath.
#[test]
fn a_panel_goes_by_the_ways_its_dismissal_names_and_no_other() {
    let panels = [
        Panel::Popover,
        Panel::Dialog { cancel: true },
        Panel::Dialog { cancel: false },
    ];
    for (panel, modal) in panels.into_iter().flat_map(|p| [(p, true), (p, false)]) {
        for (dismissal, outside, escape) in [
            (Dismissal::default(), true, true),
            (Dismissal::OutsideOrEscape, true, true),
            (Dismissal::EscapeOnly, false, true),
            (Dismissal::Explicit, false, false),
        ] {
            let answer = match panel {
                Panel::Popover => "dismissed",
                Panel::Dialog { cancel: true } => "Some(1)",
                Panel::Dialog { cancel: false } => "None",
            };
            let check = |how: &str, goes: bool, act: &dyn Fn(&mut HeadlessUi)| {
                let name = format!("{panel:?}, modal: {modal}, {dismissal:?}: {how}");
                let (mut ui, log) = panel_app(panel, dismissal, modal);
                act(&mut ui);
                let shown = ui.find_by_test_id("field").is_some();
                assert_eq!(shown, !goes, "{name}");
                let want: &[&str] = if goes { &[answer] } else { &[] };
                assert_eq!(log.get(), want, "{name}");
                if goes {
                    // The window's again.
                    ui.press_key(W, Key::Escape, Modifiers::NONE);
                    assert_eq!(log.get().last().unwrap(), "beneath", "{name}");
                }
            };
            check("a click outside", outside, &|ui| {
                let scrim = ui.hit_test(W, 495.0, 395.0).expect("the scrim");
                ui.click_id(scrim);
            });
            check("Escape as it opens", escape, &|ui| {
                ui.press_key(W, Key::Escape, Modifiers::NONE);
            });
            check("Escape in a field", escape, &|ui| {
                let field = ui.find_by_test_id("field").unwrap();
                ui.focus(field);
                ui.press_key(W, Key::Escape, Modifiers::NONE);
            });
        }
    }
}

/// With every other way off, a dialog's buttons and the app still close it.
#[test]
fn an_explicit_dialog_goes_by_its_buttons_and_return() {
    let panel = Panel::Dialog { cancel: true };
    let (mut ui, log) = panel_app(panel, Dismissal::Explicit, true);
    ui.click("Cancel");
    assert_eq!(log.get(), ["Some(1)"]);
    let (mut ui, log) = panel_app(panel, Dismissal::Explicit, true);
    ui.press_key(W, Key::Enter, Modifiers::NONE);
    assert_eq!(log.get(), ["Some(0)"]);
    assert_eq!(ui.find_by_test_id("field"), None);
}
