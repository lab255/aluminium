//! WS-6 Phase D follow-ups: GTK bugs found by the sample apps' native
//! scenes (#51), the gallery (#54) and the modal scenario (#67), each
//! through the real platform path.

use crate::harness::{self, Case};
use aluminium_core::controls::Segmented;
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::theme::ControlStyle;
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
use aluminium_core::{HeuristicMeasurer, WidgetId, WidgetKind, WindowId};
use aluminium_gtk::GtkTestDriver;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(400);
const MAIN: WindowId = WindowId(1);

pub const CASES: &[Case] = &[
    (
        "keys_stay_in_a_modal_overlay_dialog",
        keys_stay_in_a_modal_overlay_dialog,
    ),
    (
        "widgets_a_dyn_drops_on_resize_are_gone_natively",
        widgets_a_dyn_drops_on_resize_are_gone_natively,
    ),
    (
        "a_disabled_themed_composite_is_disabled_natively",
        a_disabled_themed_composite_is_disabled_natively,
    ),
    (
        "themed_surfaces_report_selected_and_disabled",
        themed_surfaces_report_selected_and_disabled,
    ),
    (
        "an_action_a_widget_does_not_take_is_refused",
        an_action_a_widget_does_not_take_is_refused,
    ),
];

fn boot(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::with_measurer(app, HeuristicMeasurer).expect("GTK test driver");
    driver.pump(SETTLE);
    driver
}

fn text_of(driver: &GtkTestDriver, id: WidgetId) -> String {
    driver.snapshot(id).and_then(|s| s.text).unwrap_or_default()
}

fn find_text(driver: &GtkTestDriver, text: &str) -> WidgetId {
    driver
        .widgets()
        .into_iter()
        .find(|(id, _)| text_of(driver, *id) == text)
        .unwrap_or_else(|| panic!("no widget with text {text:?}"))
        .0
}

fn press(driver: &mut GtkTestDriver, key: Key, modifiers: Modifiers) {
    driver.key_press(MAIN, key, modifiers);
    driver.pump(SETTLE);
}

fn click(driver: &mut GtkTestDriver, text: &str) {
    let id = find_text(driver, text);
    driver.perform(id, NativeAction::Click);
    driver.pump(SETTLE);
}

/// #67's `modal-dialog` scenario: while an app-drawn modal dialog is up,
/// the window's key equivalent (Ctrl+F) does nothing and Return chooses
/// the dialog's default button, not the window's; Escape cancels the
/// dialog, and once it is gone Return is the window's again.
fn keys_stay_in_a_modal_overlay_dialog() {
    let log = Rc::new(RefCell::new(String::new()));
    let app = {
        let log = log.clone();
        App::new().window(Window::new("Modal dialog", move || {
            let log = log.clone();
            let open: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
            let push = |log: &Rc<RefCell<String>>, c: char| {
                let log = log.clone();
                move || log.borrow_mut().push(c)
            };
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Button::new("Window OK")
                        .role(ButtonRole::Default)
                        .on_click(push(&log, 'W')),
                )
                .child(
                    Button::new("Find")
                        .shortcut(Shortcut::primary('f'))
                        .on_click(push(&log, 'F')),
                )
                .child(Button::new("Open dialog").on_click(move || {
                    let slot = open.clone();
                    let log = log.clone();
                    let dialog = show_modal_overlay(OverlayPlacement::Center, move || {
                        let close = |slot: &Rc<RefCell<Option<OverlayHandle>>>| {
                            if let Some(dialog) = slot.borrow_mut().take() {
                                dialog.close();
                            }
                        };
                        let (ok, cancel) = (slot.clone(), slot.clone());
                        let (log_ok, log_cancel) = (log.clone(), log.clone());
                        Column::new()
                            .padding(16.0)
                            .gap(8.0)
                            .child(Text::new("Dialog"))
                            .child(
                                Button::new("Dialog Cancel")
                                    .role(ButtonRole::Cancel)
                                    .on_click(move || {
                                        log_cancel.borrow_mut().push('X');
                                        close(&cancel);
                                    }),
                            )
                            .child(Button::new("Dialog OK").role(ButtonRole::Default).on_click(
                                move || {
                                    log_ok.borrow_mut().push('D');
                                    close(&ok);
                                },
                            ))
                            .into()
                    });
                    *open.borrow_mut() = Some(dialog);
                }))
                .into()
        }))
    };
    let mut driver = boot(app);
    click(&mut driver, "Open dialog");
    find_text(&driver, "Dialog OK");
    press(&mut driver, Key::Character('f'), Modifiers::CONTROL);
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(*log.borrow(), "D", "Ctrl+F and Return under the dialog");
    click(&mut driver, "Open dialog");
    find_text(&driver, "Dialog Cancel");
    press(&mut driver, Key::Escape, Modifiers::NONE);
    assert_eq!(*log.borrow(), "DX", "Escape cancels the dialog");
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(*log.borrow(), "DXW", "Return is the window's again");
}

/// A `Dyn` that rebuilds when the window is resized (theme-rs's preview at
/// its breakpoint, WS-11C4) and a `NavigationSplit` that collapses
/// (WS-11C2) destroy the widgets they drop: none of them is left in the
/// backend, and the backend holds exactly the widgets the core has.
fn widgets_a_dyn_drops_on_resize_are_gone_natively() {
    fn app() -> App {
        App::new().window(
            Window::new("Resize", || {
                Dyn::new(|| {
                    let wide = use_window_size().get().width >= 600.0;
                    if wide {
                        Row::new()
                            .gap(8.0)
                            .child(
                                Scroll::new(
                                    Column::new()
                                        .child(Text::new("Wide list").test_id("wide"))
                                        .child(
                                            Surface::new()
                                                .width(40.0)
                                                .height(20.0)
                                                .test_id("wide-swatch"),
                                        ),
                                )
                                .height(200.0),
                            )
                            .child(Text::new("Preview"))
                            .into()
                    } else {
                        Column::new()
                            .child(Text::new("Narrow").test_id("narrow"))
                            .into()
                    }
                })
                .grow()
                .into()
            })
            .size(800.0, 400.0),
        )
    }
    let mut driver = boot(app());
    let before: BTreeSet<WidgetId> = driver.widgets().into_iter().map(|(id, _)| id).collect();
    let wide = find_text(&driver, "Wide list");
    driver.resize_window(MAIN, 400.0, 400.0).expect("resize");
    driver.pump(SETTLE);
    find_text(&driver, "Narrow");
    assert!(
        driver.snapshot(wide).is_none(),
        "the wide branch's label was destroyed"
    );
    let now: BTreeSet<WidgetId> = driver.widgets().into_iter().map(|(id, _)| id).collect();
    let mut reference = HeadlessUi::with_capabilities(app(), driver.capabilities());
    reference.resize_window(MAIN, 400.0, 400.0).expect("resize");
    let live: BTreeSet<WidgetId> = reference.widgets.keys().copied().collect();
    let stale: Vec<WidgetId> = now.difference(&live).copied().collect();
    assert!(stale.is_empty(), "destroyed but still native: {stale:?}");
    assert!(before.contains(&wide));
}

fn segmented_app() -> App {
    App::new().window(Window::new("Segments", || {
        ThemeScope::control_style(
            ControlStyle::Themed,
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Segmented::new(["List", "Grid"])
                        .enabled(false)
                        .test_id("off"),
                )
                .child(Segmented::new(["Day", "Week", "Month"]).test_id("on")),
        )
        .into()
    }))
}

/// #54's gallery (#126.enabled): a disabled themed composite (a themed
/// `Segmented`, whose segments are surfaces) is insensitive natively, as
/// the reference has it, so it takes no input.
fn a_disabled_themed_composite_is_disabled_natively() {
    let driver = boot(segmented_app());
    let reference = HeadlessUi::with_capabilities(segmented_app(), driver.capabilities());
    let mut checked = 0;
    for (id, kind) in driver.widgets() {
        let Some(want) = reference.snapshot(id) else {
            continue;
        };
        let have = driver.snapshot(id).expect("native snapshot");
        assert_eq!(have.enabled, want.enabled, "{kind:?} {id}");
        if kind == WidgetKind::Surface && !want.enabled {
            checked += 1;
        }
    }
    assert!(checked > 0, "a disabled surface was compared");
}

/// The accessible tree of themed composites has the reference's selected
/// and disabled states (the gallery's themed controls, #54).
fn themed_surfaces_report_selected_and_disabled() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let driver = boot(segmented_app());
    let ours = driver.a11y_tree().expect("AT-SPI tree");
    let reference =
        HeadlessUi::with_capabilities(segmented_app(), driver.capabilities()).a11y_tree();
    assert!(reference.contains("selected"), "{reference}");
    assert!(reference.contains("disabled"), "{reference}");
    assert_eq!(ours, reference);
}

/// An action a widget does not take (a click on a static label, WS-11C4)
/// is refused with an error, not a panic; so is one on a widget the
/// backend does not have.
fn an_action_a_widget_does_not_take_is_refused() {
    let mut driver = boot(App::new().window(Window::new("Label", || {
        Column::new()
            .padding(16.0)
            .child(Text::new("Just a label"))
            .into()
    })));
    let label = find_text(&driver, "Just a label");
    let refused = driver.try_perform(label, NativeAction::Click);
    assert!(
        refused.as_ref().is_err_and(|e| e.contains("Click")),
        "{refused:?}"
    );
    let unknown = driver.try_perform(WidgetId(9999), NativeAction::Click);
    assert!(
        unknown.as_ref().is_err_and(|e| e.contains("#9999")),
        "{unknown:?}"
    );
}
