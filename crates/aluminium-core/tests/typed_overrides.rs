//! Wave 5, phase 5b-5: behaviours with a default and a typed override,
//! against the headless reference. Each default is checked beside its
//! override.

use aluminium_core::components::shell::{AlertAction, Dialog};
use aluminium_core::headless::{headless_capabilities, HeadlessUi};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    ButtonRole, Event, Key, MenuRole, Modifiers, Mutation, Prop, WidgetId, WidgetKind,
    WindowControls, WindowId, WindowPlacement,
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

// ---- web views ----------------------------------------------------------------

fn web_of(ui: &HeadlessUi) -> WidgetId {
    let mut web = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::WebView);
    *web.next().expect("the web view").0
}

fn web_app(
    restarts: Option<u32>,
    caps: aluminium_core::Capabilities,
) -> (HeadlessUi, Signal<Vec<WebViewFailure>>, WebViewHandle) {
    let failures = signal(Vec::new());
    let handle = WebViewHandle::new();
    let bound = handle.clone();
    let app = App::new().window(Window::new("w", move || {
        let mut web = WebView::new("https://example.com/")
            .handle(&bound)
            .on_load_failed(move |f| failures.update(|v| v.push(f)));
        if let Some(n) = restarts {
            web = web.max_restarts(n);
        }
        web.into()
    }));
    (HeadlessUi::with_capabilities(app, caps), failures, handle)
}

#[test]
fn a_page_that_cannot_be_loaded_is_reported_with_a_reason() {
    let (mut ui, failures, _) = web_app(None, headless_capabilities());
    let web = web_of(&ui);
    ui.fail_load(web, "https://nowhere/", WebViewFailureReason::HostNotFound);
    let seen = failures.get();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].url, "https://nowhere/");
    assert_eq!(seen[0].reason, WebViewFailureReason::HostNotFound);
}

/// A page whose process ends comes back, three times in a row by default or
/// as often as the app says; then the app hears of it, once.
#[test]
fn a_page_whose_process_ends_is_started_again_as_often_as_the_app_says() {
    for (asked, want) in [(None, 3), (Some(0), 0), (Some(1), 1), (Some(5), 5)] {
        let (mut ui, failures, handle) = web_app(asked, headless_capabilities());
        let web = web_of(&ui);
        for _ in 0..want {
            assert!(ui.end_page_process(web), "{asked:?}");
            assert!(failures.get().is_empty(), "{asked:?}");
        }
        assert!(!ui.end_page_process(web), "{asked:?}");
        let seen = failures.get();
        assert_eq!(seen.len(), 1, "{asked:?}");
        assert_eq!(seen[0].reason, WebViewFailureReason::ProcessEnded);
        assert!(ui.widgets[&web].chrome.page_lost);
        // Reloading brings it back and begins a new count.
        assert!(handle.reload());
        ui.flush();
        assert!(!ui.widgets[&web].chrome.page_lost);
        for _ in 0..want {
            assert!(ui.end_page_process(web), "{asked:?}, after a reload");
        }
        assert!(!ui.end_page_process(web), "{asked:?}, after a reload");
    }
}

#[test]
fn a_calm_minute_begins_a_new_count_of_restarts() {
    let (mut ui, failures, _) = web_app(Some(1), headless_capabilities());
    let web = web_of(&ui);
    for _ in 0..4 {
        assert!(ui.end_page_process(web));
        ui.advance_timers(61_000);
    }
    assert!(ui.end_page_process(web));
    ui.advance_timers(30_000);
    assert!(!ui.end_page_process(web), "within the minute");
    assert_eq!(failures.get().len(), 1);
}

#[test]
fn without_the_capability_a_web_view_gets_no_restarts_and_no_reload() {
    let mut caps = headless_capabilities();
    caps.web_view_failures = false;
    let (mut ui, _, handle) = web_app(Some(1), caps);
    let web = web_of(&ui);
    assert_eq!(ui.widgets[&web].chrome.max_restarts, None);
    assert!(!handle.reload());
    ui.flush();
    assert_eq!(ui.widgets[&web].chrome.reloads, 0);
}

/// Who has a page's keys first is sent only if it is the page, and only to a
/// backend that can do it.
#[test]
fn a_page_has_its_keys_first_only_if_the_app_says_so() {
    let first = |keys: Option<WebKeys>, can: bool| {
        let app = App::new().window(Window::new("w", move || {
            let web = WebView::new("https://example.com/");
            match keys {
                Some(keys) => web.keys(keys).into(),
                None => web.into(),
            }
        }));
        let core = UiCore::new(app);
        let mut caps = headless_capabilities();
        caps.web_view_keys = can;
        core.set_capabilities(caps);
        let sent = core.init().into_iter().flat_map(|m| match m {
            Mutation::Create { props, .. } => props,
            Mutation::SetProp { prop, .. } => vec![prop],
            _ => vec![],
        });
        let keys = sent.filter_map(|prop| match prop {
            Prop::WebKeys(keys) => Some(keys),
            _ => None,
        });
        keys.collect::<Vec<_>>()
    };
    for can in [true, false] {
        assert_eq!(first(None, can), []);
        assert_eq!(first(Some(WebKeys::AppFirst), can), []);
    }
    assert_eq!(first(Some(WebKeys::PageFirst), true), [WebKeys::PageFirst]);
    assert_eq!(first(Some(WebKeys::PageFirst), false), []);
}

// ---- the standard menu bar ------------------------------------------------------

#[test]
fn the_standard_shortcuts_go_with_the_standard_menu_bar() {
    let app = |bar: Option<StandardMenuBar>| {
        let app = App::new().window(window("w"));
        HeadlessUi::new(match bar {
            Some(bar) => app.standard_menu_bar(bar),
            None => app,
        })
    };
    for (key, quits) in [('q', true), ('w', false)] {
        for bar in [None, Some(StandardMenuBar::Auto)] {
            let mut ui = app(bar);
            ui.press_key(W, Key::Character(key), Modifiers::PRIMARY);
            assert!(!ui.windows[&W].open, "{key}");
            assert!(ui.is_quit() || !quits);
        }
        let mut ui = app(Some(StandardMenuBar::None));
        ui.press_key(W, Key::Character(key), Modifiers::PRIMARY);
        assert!(ui.windows[&W].open && !ui.is_quit(), "{key}");
        // The system's own way still works.
        assert!(ui.request_quit());
    }
}

/// The choice comes before anything else in the first batch, and only when
/// it is one.
#[test]
fn the_standard_menu_bar_is_sent_first_and_only_when_turned_off() {
    let first = |app: App| {
        let core = UiCore::new(app.window(window("w")));
        core.set_capabilities(headless_capabilities());
        core.init().remove(0)
    };
    let none = first(App::new().standard_menu_bar(StandardMenuBar::None));
    assert!(matches!(
        none,
        Mutation::SetStandardMenuBar {
            bar: StandardMenuBar::None
        }
    ));
    for app in [
        App::new(),
        App::new().standard_menu_bar(StandardMenuBar::Auto),
    ] {
        assert!(matches!(first(app), Mutation::CreateWindow { .. }));
    }
}

// ---- slider steps -----------------------------------------------------------------

fn slider_app(step: Option<f64>, style: ControlStyle, caps: bool) -> (HeadlessUi, Signal<f64>) {
    let value = signal(0.0);
    let app = App::new().window(Window::new("w", move || {
        let mut slider = Slider::new(0.0, 10.0)
            .bind(value)
            .control_style(style)
            .test_id("slider");
        if let Some(step) = step {
            slider = slider.step(step);
        }
        slider.into()
    }));
    let mut capabilities = headless_capabilities();
    capabilities.slider_step = caps;
    (HeadlessUi::with_capabilities(app, capabilities), value)
}

/// A stepped slider takes the nearest step, and both ends, by dragging; one
/// step a press by key; and a plain one any value.
#[test]
fn a_stepped_slider_gives_the_app_steps_only() {
    let (mut ui, value) = slider_app(None, ControlStyle::Native, true);
    let slider = ui.find_by_test_id("slider").unwrap();
    ui.set_slider(slider, 4.4);
    assert_eq!(value.get(), 4.4, "every value by default");

    for caps in [true, false] {
        let (mut ui, value) = slider_app(Some(3.0), ControlStyle::Native, caps);
        let slider = ui.find_by_test_id("slider").unwrap();
        for (dragged, want) in [(4.4, 3.0), (4.6, 6.0), (9.4, 9.0), (9.6, 10.0), (0.2, 0.0)] {
            ui.set_slider(slider, dragged);
            assert_eq!(value.get(), want, "{dragged}, declared: {caps}");
        }
        // What the app sets is shown as it is.
        value.set(4.0);
        ui.flush();
        assert_eq!(ui.widgets[&slider].value, 4.0);
    }
    let (mut ui, value) = slider_app(Some(3.0), ControlStyle::Native, true);
    let slider = ui.find_by_test_id("slider").unwrap();
    value.set(4.0);
    ui.flush();
    for (up, want) in [
        (true, 6.0),
        (true, 9.0),
        (true, 10.0),
        (true, 10.0),
        (false, 9.0),
        (false, 6.0),
    ] {
        ui.step_slider(slider, up);
        assert_eq!(value.get(), want);
    }
}

/// The themed slider keeps the same steps, by pointer and by key.
#[test]
fn a_themed_stepped_slider_keeps_its_steps() {
    for caps in [true, false] {
        let (mut ui, value) = slider_app(Some(3.0), ControlStyle::Themed, caps);
        let slider = ui.find_by_test_id("slider").unwrap();
        ui.focus(slider);
        let mut press = |key: Key| {
            ui.press_key(W, key, Modifiers::NONE);
            value.get()
        };
        assert_eq!(press(Key::ArrowRight), 3.0);
        assert_eq!(press(Key::ArrowUp), 6.0);
        assert_eq!(press(Key::ArrowLeft), 3.0);
        assert_eq!(press(Key::PageUp), 6.0, "a page is a step at least");
        assert_eq!(press(Key::End), 10.0);
        assert_eq!(press(Key::ArrowDown), 9.0);
        assert_eq!(press(Key::Home), 0.0);
        let frame = ui.absolute_frame(slider);
        ui.pointer_down(
            W,
            frame.x + frame.width * 0.45,
            frame.y + frame.height / 2.0,
            PointerButton::Primary,
        );
        assert_eq!(value.get(), 3.0);
    }
}

/// A themed slider with one value only says so, and nothing moves it.
#[test]
fn a_themed_slider_with_one_value_stays_there() {
    for step in [None, Some(1.0)] {
        let heard = Rc::new(Cell::new(0));
        let h = heard.clone();
        let mut ui = HeadlessUi::new(App::new().window(Window::new("w", move || {
            let h = h.clone();
            let slider = Slider::new(5.0, 5.0)
                .value(|| 5.0)
                .on_change(move |_| h.set(h.get() + 1))
                .control_style(ControlStyle::Themed)
                .test_id("slider");
            match step {
                Some(step) => slider.step(step).into(),
                None => slider.into(),
            }
        })));
        let slider = ui.find_by_test_id("slider").unwrap();
        for asked in [4.0, 5.0, 6.0, 100.0] {
            ui.adjust_accessibility(slider, asked);
        }
        assert_eq!(heard.get(), 0, "{step:?}");
        let range = ui.widgets[&slider].wave6.range.clone().unwrap();
        assert_eq!((range.value, range.min, range.max), (5.0, 5.0, 5.0));
        assert!(range.step.is_finite(), "{range:?}");
    }
}

/// A themed slider's value from assistive technology: a step away it goes as an
/// arrow key does, else to the nearest, and the app hears of it once.
#[test]
fn assistive_technology_steps_a_themed_slider_as_a_key_does() {
    let heard = Rc::new(RefCell::new(Vec::new()));
    let (value, enabled) = (signal(45.0), signal(true));
    let h = heard.clone();
    let mut ui = HeadlessUi::new(App::new().window(Window::new("w", move || {
        let h = h.clone();
        Slider::new(0.0, 100.0)
            .step(30.0)
            .value(move || value.get())
            .on_change(move |v| {
                h.borrow_mut().push(v);
                value.set(v);
            })
            .enabled(move || enabled.get())
            .width(200.0)
            .control_style(ControlStyle::Themed)
            .test_id("slider")
            .into()
    })));
    let slider = ui.find_by_test_id("slider").unwrap();
    let told = || std::mem::take(&mut *heard.borrow_mut());
    for (from, asked, to) in [
        // From what the app set between two steps, as from a step.
        (45.0, 75.0, 60.0),
        (45.0, 15.0, 30.0),
        (30.0, 60.0, 60.0),
        // A little off, as a platform's own arithmetic has it.
        (30.0, 61.5, 60.0),
        // Both ends, and back.
        (90.0, 120.0, 100.0),
        (100.0, 70.0, 90.0),
        (5.0, -25.0, 0.0),
        (80.0, 100.0, 100.0),
        // No step: the nearest.
        (0.0, 74.0, 60.0),
        (0.0, 100.0, 100.0),
    ] {
        value.set(from);
        ui.adjust_accessibility(slider, asked);
        assert_eq!(told(), [to], "{from}, asked for {asked}");
        assert_eq!(value.get(), to);
    }
    value.set(30.0);
    ui.adjust_accessibility(slider, 29.0);
    assert!(told().is_empty(), "it is there");

    // While the user holds it the value is set, and the press goes on.
    let frame = ui.absolute_frame(slider);
    let (x, y) = (frame.x + frame.width / 2.0, frame.y + frame.height / 2.0);
    ui.pointer_down(W, x, y, PointerButton::Primary);
    assert_eq!(told(), [60.0]);
    ui.adjust_accessibility(slider, 90.0);
    assert_eq!(told(), [90.0]);
    ui.pointer_move(W, x + 1.0, y);
    assert_eq!(told(), [60.0], "the pointer has it still");
    ui.pointer_up(W, x + 1.0, y, PointerButton::Primary);
    assert!(told().is_empty());

    enabled.set(false);
    ui.adjust_accessibility(slider, 90.0);
    assert!(told().is_empty(), "disabled");
}

/// Steps that are no numbers, and steps that do not add up exactly.
#[test]
fn steps_are_exact_and_a_bad_step_is_none() {
    use aluminium_core::protocol::{next_step, snap_to_step};
    for step in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(snap_to_step(4.4, 0.0, 10.0, step), 4.4, "{step}");
        let (mut ui, value) = slider_app(Some(step), ControlStyle::Native, true);
        let slider = ui.find_by_test_id("slider").unwrap();
        ui.set_slider(slider, 4.4);
        assert_eq!(value.get(), 4.4, "{step}");
    }
    // Ten presses cross a range of ten tenths, and ten come back.
    let mut at = 0.0;
    for _ in 0..10 {
        at = next_step(at, 0.0, 1.0, 0.1, true);
    }
    assert_eq!(at, 1.0);
    for _ in 0..10 {
        at = next_step(at, 0.0, 1.0, 0.1, false);
    }
    assert_eq!(at, 0.0);
    assert_eq!(snap_to_step(50.0, 0.0, 10.0, 3.0), 10.0);
    assert_eq!(snap_to_step(-5.0, -10.0, 10.0, 3.0), -4.0);
}

/// A host under `.invalid` never exists: the reference fails such a load,
/// as every engine does, and the page before it stays.
#[test]
fn a_navigation_to_a_host_that_never_exists_fails() {
    use aluminium_core::headless::never_resolves;
    assert!(never_resolves("https://nowhere.invalid/a?b"));
    assert!(never_resolves("http://invalid:80"));
    assert!(!never_resolves("https://invalid.example/.invalid"));
    assert!(!never_resolves("about:blank?x.invalid"));
    let (mut ui, failures, _) = web_app(None, headless_capabilities());
    let web = web_of(&ui);
    let kind = aluminium_core::NavigationKind::LinkActivated;
    ui.navigate(web, "https://example.com/b", kind, false);
    ui.navigate(web, "https://nowhere.invalid/", kind, false);
    let seen = failures.get();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].reason, WebViewFailureReason::HostNotFound);
    assert_eq!(ui.widgets[&web].chrome.current_url, "https://example.com/b");
}

/// Without `slider_step` the core rounds what the backend reports, and puts
/// the thumb where the value is: after a drag the two agree, every time,
/// also when the rounded value is the one the app had already.
#[test]
fn without_the_capability_the_thumb_follows_the_rounded_value() {
    let (mut ui, value) = slider_app(Some(3.0), ControlStyle::Native, false);
    let slider = ui.find_by_test_id("slider").unwrap();
    for (dragged, want) in [(4.2, 3.0), (5.0, 6.0), (6.4, 6.0), (6.0, 6.0), (9.9, 10.0)] {
        ui.set_slider(slider, dragged);
        assert_eq!(value.get(), want, "the app's value after {dragged}");
        assert_eq!(ui.widgets[&slider].value, want, "the thumb after {dragged}");
    }
}

/// The same for a slider that only listens (`on_change`, no signal): the
/// core puts the thumb back on the step itself.
#[test]
fn without_the_capability_an_unbound_slider_s_thumb_follows_too() {
    let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = heard.clone();
    let app = App::new().window(Window::new("w", move || {
        let log = log.clone();
        Slider::new(0.0, 10.0)
            .step(3.0)
            .on_change(move |v| log.borrow_mut().push(v))
            .test_id("slider")
            .into()
    }));
    let mut capabilities = headless_capabilities();
    capabilities.slider_step = false;
    let mut ui = HeadlessUi::with_capabilities(app, capabilities);
    let slider = ui.find_by_test_id("slider").unwrap();
    for (dragged, want) in [(4.2, 3.0), (5.0, 6.0), (6.4, 6.0), (9.9, 10.0)] {
        ui.set_slider(slider, dragged);
        assert_eq!(heard.borrow().last(), Some(&want), "heard after {dragged}");
        assert_eq!(ui.widgets[&slider].value, want, "the thumb after {dragged}");
    }
}

/// Without `alert_suppression` the alert shows no checkbox, so its answer
/// never says the user ticked one, whatever it would have opened with.
#[test]
fn a_box_the_backend_cannot_show_is_never_reported_ticked() {
    use aluminium_core::AlertSuppression;
    use aluminium_core::{show_alert_with_answer, AlertAnswer, AlertButton, AlertOptions};
    let mut caps = headless_capabilities();
    caps.alert_suppression = false;
    let answers: Rc<RefCell<Vec<AlertAnswer>>> = Rc::default();
    let log = answers.clone();
    let app = App::new().window(Window::new("w", move || {
        let log = log.clone();
        Button::new("Ask")
            .on_click(move || {
                let log = log.clone();
                show_alert_with_answer(
                    AlertOptions::new("Delete?")
                        .suppression(AlertSuppression::new("Don't ask again").checked(true))
                        .button(AlertButton::new("Delete").role(ButtonRole::Default)),
                    move |answer| log.borrow_mut().push(answer),
                );
            })
            .into()
    }));
    let mut ui = HeadlessUi::with_capabilities(app, caps);
    ui.click("Ask");
    let id = ui.front_alert(W).expect("the alert is up");
    ui.complete_alert(id, Some(0));
    let got = answers.borrow();
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].button, got[0].suppressed), (Some(0), false));
}

// ---- the toolbar behind a dialog -------------------------------------------

/// Nothing in it reacts, unless every modal surface shown says it does; and
/// then its buttons do, not its search field, as the keyboard stays in the
/// dialog.
#[test]
fn a_toolbar_works_behind_a_dialog_only_where_that_says_so() {
    use aluminium_core::view::{ModalOverlay, OverlayPlacement};
    let (blocked, active) = (ModalToolbar::Blocked, ModalToolbar::Active);
    let dialog = |toolbar: Option<ModalToolbar>| {
        let dialog = Dialog::new("Edit", || Text::new("dialog"));
        match toolbar {
            Some(toolbar) => dialog.toolbar(toolbar),
            None => dialog,
        }
        .show();
    };
    let overlay = |toolbar: Option<ModalToolbar>| {
        let shown = || Text::new("overlay").into();
        let overlay = ModalOverlay::new(OverlayPlacement::Center, shown);
        match toolbar {
            Some(toolbar) => overlay.toolbar(toolbar),
            None => overlay,
        }
        .show();
    };
    // What the dialog says, and the overlay shown over it; what works.
    for (first, second, works) in [
        (Some(None), None, false),
        (Some(Some(blocked)), None, false),
        (Some(Some(active)), None, true),
        (None, Some(None), false),
        (None, Some(Some(active)), true),
        (Some(Some(active)), Some(Some(active)), true),
        (Some(Some(active)), Some(None), false),
        (Some(None), Some(Some(active)), false),
    ] {
        let name = format!("{first:?}, {second:?}");
        let ran = signal(0);
        let content = move || {
            let open = Button::new("Open").on_click(move || {
                if let Some(first) = first {
                    dialog(first);
                }
                if let Some(second) = second {
                    overlay(second);
                }
            });
            open.into()
        };
        let window = Window::new("w", content).size(500.0, 400.0);
        let app = App::new().window(window.toolbar(move || {
            Toolbar::new()
                .item(ToolbarItem::button("Run").on_action(move || ran.update(|n| *n += 1)))
                .item(ToolbarItem::search("Find"))
        }));
        let mut ui = HeadlessUi::new(app);
        let items = ui.windows[&W].toolbar.as_ref().expect("a toolbar");
        let (run, find) = (items.items[0].id, items.items[1].id);
        ui.click_toolbar(W, run).expect("nothing is over it");
        ui.click("Open");
        assert_eq!(ui.click_toolbar(W, run).is_ok(), works, "{name}");
        assert_eq!(ran.get_untracked(), 1 + u32::from(works), "{name}");
        let over = ui.over_toolbar(W);
        assert!(!ModalToolbar::lets_through(over, true), "{name}: {find:?}");
    }
}

// ---- the focus ring --------------------------------------------------------

/// Whether a surface, a list and the lists of a sidebar have a focus ring is
/// sent as it is said, and only then.
/// On Windows, as a list says more on macOS (the next test).
#[test]
fn a_ring_is_as_the_app_says_and_else_the_platforms() {
    use aluminium_core::components::shell::{Sidebar, SidebarItem, SidebarSection};
    use aluminium_core::protocol::AccessibilityRole;
    let ring = signal(None::<FocusRingVisibility>);
    let content = move || {
        let ring = ring.get();
        let mut surface = Surface::new().focusable(true).a11y_label("Box");
        let item = |i: u32| SidebarItem::new(i, format!("Place {i}"));
        let mut sidebar = Sidebar::new(signal(Some(0u32)))
            .section(SidebarSection::new("One").item(item(0)))
            .section(SidebarSection::new("Two").item(item(1)))
            .footer(item(2));
        let mut list = List::new(
            || vec![1u32],
            |i: &u32| *i,
            |i: &u32| ListRow::new(format!("Row {i}")),
        );
        if let Some(ring) = ring {
            surface = surface.focus_ring(ring);
            sidebar = sidebar.focus_ring(ring);
            list = list.focus_ring(ring);
        }
        Column::new()
            .child(surface)
            .child(sidebar)
            .child(list)
            .into()
    };
    let app =
        App::new().window(Window::new("w", move || Dyn::new(content).into()).size(500.0, 400.0));
    let mut ui = HeadlessUi::with_metrics(app, On(aluminium_core::theme::Platform::Windows));
    let takes = |ui: &HeadlessUi| -> Vec<WidgetId> {
        let of = |w: &aluminium_core::headless::FakeWidget| {
            w.a11y_role == Some(AccessibilityRole::List) || w.a11y_label.as_deref() == Some("Box")
        };
        let found = ui.widgets.iter().filter(|(_, w)| of(w));
        let mut ids: Vec<_> = found.map(|(id, _)| *id).collect();
        ids.sort_by_key(|id| id.0);
        ids
    };
    let all = takes(&ui);
    assert_eq!(all.len(), 5, "a surface, three lists of a sidebar, a list");
    for said in [
        None,
        Some(FocusRingVisibility::Hidden),
        Some(FocusRingVisibility::Shown),
        None,
        Some(FocusRingVisibility::Hidden),
        Some(FocusRingVisibility::Platform),
    ] {
        ring.set(said);
        ui.flush();
        assert_eq!(takes(&ui), all, "{said:?}: the widgets stay");
        for id in &all {
            let has = ui.widgets[id].chrome.focus_ring;
            assert_eq!(has, said.unwrap_or_default(), "{said:?}");
            ui.focus(*id);
            let ringed = ui.focus_visual().is_some();
            assert_eq!(
                ringed,
                said != Some(FocusRingVisibility::Hidden),
                "{said:?}"
            );
        }
    }
}

/// On macOS a list with a selected row of its own has no ring: that row in
/// the accent colour says where the focus is. The app's word wins over it.
#[test]
fn a_macos_list_has_a_ring_only_while_no_row_of_it_is_selected() {
    use aluminium_core::components::shell::{Sidebar, SidebarItem, SidebarSection};
    use aluminium_core::protocol::AccessibilityRole;
    use aluminium_core::theme::Platform;
    use FocusRingVisibility::{Hidden, Platform as Default, Shown};

    let rings = |ui: &HeadlessUi| -> Vec<FocusRingVisibility> {
        let lists = ui.widgets.iter();
        let mut lists: Vec<_> = lists
            .filter(|(_, w)| w.a11y_role == Some(AccessibilityRole::List))
            .collect();
        lists.sort_by_key(|(id, _)| id.0);
        lists.iter().map(|(_, w)| w.chrome.focus_ring).collect()
    };
    let list = |platform: Platform, said: Option<FocusRingVisibility>| {
        let (rows, selected) = (signal(vec![1u32, 2]), signal(None::<u32>));
        let content = move || {
            let mut list = List::new(
                move || rows.get(),
                |i: &u32| *i,
                |i: &u32| ListRow::new(format!("Row {i}")),
            )
            .selection(selected);
            if let Some(said) = said {
                list = list.focus_ring(said);
            }
            list.into()
        };
        let app = App::new().window(Window::new("w", content).size(300.0, 300.0));
        (HeadlessUi::with_metrics(app, On(platform)), rows, selected)
    };

    let (mut ui, rows, selected) = list(Platform::MacOS, None);
    assert_eq!(rings(&ui), [Default], "nothing selected");
    for (row, ring) in [(Some(1), Hidden), (None, Default), (Some(2), Hidden)] {
        selected.set(row);
        ui.flush();
        assert_eq!(rings(&ui), [ring], "{row:?} selected");
    }
    rows.set(vec![1]);
    ui.flush();
    assert_eq!(rings(&ui), [Default], "the selected row went");
    rows.set(vec![]);
    ui.flush();
    assert_eq!(rings(&ui), [Default], "no rows");

    for (platform, said, ring) in [
        (Platform::MacOS, Some(Shown), Shown),
        (Platform::MacOS, Some(Hidden), Hidden),
        (Platform::Windows, None, Default),
        (Platform::Linux, None, Default),
    ] {
        let (mut ui, _, selected) = list(platform, said);
        for row in [None, Some(1)] {
            selected.set(row);
            ui.flush();
            assert_eq!(rings(&ui), [ring], "{platform:?}, {said:?}, {row:?}");
        }
    }

    let place = signal(Some(0u32));
    let app = App::new().window(
        Window::new("w", move || {
            let item = |i: u32| SidebarItem::new(i, format!("Place {i}"));
            Sidebar::new(place)
                .section(SidebarSection::new("One").item(item(0)))
                .section(SidebarSection::new("Two").item(item(1)))
                .into()
        })
        .size(300.0, 300.0),
    );
    let mut ui = HeadlessUi::with_metrics(app, On(Platform::MacOS));
    assert_eq!(rings(&ui), [Hidden, Default], "the first section's");
    place.set(Some(1));
    ui.flush();
    assert_eq!(rings(&ui), [Default, Hidden], "the second section's");
}

/// The neutral metrics on another platform.
struct On(aluminium_core::theme::Platform);

impl aluminium_core::PlatformMetrics for On {
    fn control_metrics(
        &self,
        kind: WidgetKind,
        size: aluminium_core::protocol::ControlSize,
    ) -> aluminium_core::ControlMetrics {
        aluminium_core::DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> aluminium_core::protocol::TextStyle {
        aluminium_core::DefaultMetrics.body_font()
    }
    fn system_color(
        &self,
        color: aluminium_core::protocol::SystemColor,
        appearance: aluminium_core::protocol::Appearance,
    ) -> Rgba {
        aluminium_core::DefaultMetrics.system_color(color, appearance)
    }
    fn platform(&self) -> aluminium_core::theme::Platform {
        self.0
    }
}
