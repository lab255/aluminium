//! Popovers on AppKit: the core's overlay (a scrim surface and a panel
//! surface) with `surface_button_roles`, so Escape and Return reach the
//! topmost clickable surface with a Cancel or Default role, before any
//! button, from anywhere in the window.
//!
//! Keys go through real key events (`key_press`), clicks through real
//! mouse events at window positions, and frames are read from the views.

use std::cell::Cell;
use std::rc::Rc;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Mutation, Prop};
use aluminium_core::SurfaceRole;
use aluminium_core::{Edge, Key, Modifiers, WidgetId, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;
use objc2_app_kit::{NSVisualEffectMaterial, NSVisualEffectView};
use objc2_foundation::{NSOperatingSystemVersion, NSProcessInfo, NSRect};

use super::common::{driver, find_text, only, QUIET, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "popover::a_themed_default_behind_a_modal_dialog_does_not_take_return",
        a_themed_default_behind_a_modal_dialog_does_not_take_return,
    ),
    (
        "popover::a_popover_shows_on_its_preferred_edge_and_a_click_outside_dismisses_it",
        a_popover_shows_on_its_preferred_edge_and_a_click_outside_dismisses_it,
    ),
    (
        "popover::a_press_in_a_popover_beside_its_controls_leaves_it_open",
        a_press_in_a_popover_beside_its_controls_leaves_it_open,
    ),
    (
        "popover::the_popover_panel_has_appkits_popover_look",
        the_popover_panel_has_appkits_popover_look,
    ),
    (
        "popover::a_popover_without_room_below_flips_above_its_anchor",
        a_popover_without_room_below_flips_above_its_anchor,
    ),
    (
        "popover::escape_from_a_text_field_in_a_popover_dismisses_it_once_and_nothing_else",
        escape_from_a_text_field_in_a_popover_dismisses_it_once_and_nothing_else,
    ),
    (
        "popover::return_clicks_an_enabled_default_role_surface_before_the_default_button",
        return_clicks_an_enabled_default_role_surface_before_the_default_button,
    ),
    (
        "popover::an_open_popover_follows_its_anchor_when_the_window_resizes",
        an_open_popover_follows_its_anchor_when_the_window_resizes,
    ),
];

const WINDOW: WindowId = WindowId(1);

/// `id`'s frame in its window's content, top-left origin, read from the
/// view itself.
fn frame(driver: &MacosTestDriver, id: WidgetId) -> NSRect {
    let view = driver.view(id).expect("view");
    let window = view.window().expect("in a window");
    let content = window.contentView().expect("content view");
    let r = view.convertRect_toView(view.bounds(), Some(&content));
    if content.isFlipped() {
        r
    } else {
        let h = content.bounds().size.height;
        NSRect::new(
            objc2_foundation::NSPoint::new(r.origin.x, h - r.origin.y - r.size.height),
            r.size,
        )
    }
}

fn click_at(driver: &mut MacosTestDriver, x: f64, y: f64) {
    let mtm = objc2::MainThreadMarker::new().expect("main thread");
    #[allow(deprecated)]
    objc2_app_kit::NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    driver
        .window(WINDOW)
        .expect("window")
        .makeKeyAndOrderFront(None);
    driver.pump(SETTLE);
    let (x, y) = (x as f32, y as f32);
    driver
        .pointer_down(WINDOW, x, y, PointerButton::Primary)
        .expect("press");
    driver
        .pointer_up(WINDOW, x, y, PointerButton::Primary)
        .expect("release");
    driver.pump(SETTLE);
}

fn escape(driver: &mut MacosTestDriver) {
    driver
        .key_press(WINDOW, Key::Escape, Modifiers::NONE)
        .expect("Escape");
    driver.pump(SETTLE);
}

fn popover_app(edge: Edge, dismissed: Rc<Cell<u32>>, at_bottom: bool) -> App {
    App::new().window(
        Window::new("Popover", move || {
            let anchor = FocusHandle::new();
            let a = anchor.clone();
            let dismissed = dismissed.clone();
            let button = Button::new("Info").focus_handle(&anchor).on_click(move || {
                let dismissed = dismissed.clone();
                Popover::new(|| Text::new("Details").into())
                    .anchor(&a)
                    .edge(edge)
                    .on_dismiss(move || dismissed.set(dismissed.get() + 1))
                    .show();
            });
            let column = Column::new().padding(20.0);
            if at_bottom {
                column.child(Spacer::new()).child(button).into()
            } else {
                column.child(button).child(Spacer::new()).into()
            }
        })
        .size(400.0, 300.0),
    )
}

fn details(driver: &MacosTestDriver) -> Option<WidgetId> {
    driver
        .widget_ids()
        .into_iter()
        .find(|&id| driver.snapshot(id).and_then(|s| s.text).as_deref() == Some("Details"))
}

fn a_popover_shows_on_its_preferred_edge_and_a_click_outside_dismisses_it() {
    let dismissed = Rc::new(Cell::new(0));
    let mut driver = driver(popover_app(Edge::Bottom, dismissed.clone(), false));
    let info = find_text(&driver, "Info");
    driver.perform(info, NativeAction::Click);
    driver.pump(SETTLE);
    let a = frame(&driver, info);
    let d = frame(&driver, details(&driver).expect("popover shown"));
    assert!(
        d.origin.y >= a.origin.y + a.size.height,
        "{d:?} below the anchor {a:?}"
    );
    // The panel is painted above the window's content: a click on the
    // anchor's spot now lands on the scrim, and dismisses.
    // Inside the content, clear of the window's resize corner.
    click_at(&mut driver, 300.0, 240.0);
    assert!(details(&driver).is_none(), "dismissed by the click outside");
    assert_eq!(dismissed.get(), 1);
    // The scrim went with it: the anchor takes clicks again.
    // (In its middle: macOS 15 draws a push button 5 to 7 pt inside its frame,
    // and takes no click on that margin.)
    let (x, y) = (a.size.width / 2.0, a.size.height / 2.0);
    click_at(&mut driver, a.origin.x + x, a.origin.y + y);
    assert!(details(&driver).is_some(), "the anchor opened it again");
    escape(&mut driver);
    assert!(details(&driver).is_none());
    assert_eq!(dismissed.get(), 2, "Escape dismissed it once");
}

/// A press on the label or the panel's padding is not one outside.
fn a_press_in_a_popover_beside_its_controls_leaves_it_open() {
    let dismissed = Rc::new(Cell::new(0));
    let mut driver = driver(popover_app(Edge::Bottom, dismissed.clone(), false));
    let info = find_text(&driver, "Info");
    driver.perform(info, NativeAction::Click);
    driver.pump(SETTLE);
    let d = frame(&driver, details(&driver).expect("popover shown")).origin;
    for (x, y) in [(d.x + 5.0, d.y + 5.0), (d.x - 4.0, d.y - 4.0)] {
        click_at(&mut driver, x, y);
        assert!(details(&driver).is_some(), "pressed at {x},{y}");
    }
    assert_eq!(dismissed.get(), 0);
    click_at(&mut driver, 300.0, 240.0);
    assert_eq!(dismissed.get(), 1);
}

fn a_popover_without_room_below_flips_above_its_anchor() {
    let mut driver = driver(popover_app(Edge::Bottom, Rc::default(), true));
    let info = find_text(&driver, "Info");
    driver.perform(info, NativeAction::Click);
    driver.pump(SETTLE);
    let a = frame(&driver, info);
    let d = frame(&driver, details(&driver).expect("popover shown"));
    assert!(
        d.origin.y + d.size.height <= a.origin.y,
        "{d:?} above the anchor {a:?}"
    );
}

fn escape_from_a_text_field_in_a_popover_dismisses_it_once_and_nothing_else() {
    let (dismissed, cancelled) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (d, c) = (dismissed.clone(), cancelled.clone());
    let app = App::new().window(
        Window::new("Popover", move || {
            let anchor = FocusHandle::new();
            let a = anchor.clone();
            let (dismissed, cancelled) = (d.clone(), c.clone());
            Column::new()
                .padding(20.0)
                .child(Button::new("Edit").focus_handle(&anchor).on_click(move || {
                    let dismissed = dismissed.clone();
                    Popover::new(|| TextInput::new().into())
                        .anchor(&a)
                        .on_dismiss(move || dismissed.set(dismissed.get() + 1))
                        .show();
                }))
                .child(
                    Button::new("Cancel")
                        .role(ButtonRole::Cancel)
                        .on_click(move || cancelled.set(cancelled.get() + 1)),
                )
                .into()
        })
        .size(400.0, 300.0),
    );
    let mut driver = driver(app);
    let edit = find_text(&driver, "Edit");
    driver.perform(edit, NativeAction::Click);
    driver.pump(SETTLE);
    let field = only(&driver, WidgetKind::TextInput);
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    escape(&mut driver);
    assert!(
        driver
            .widget_ids()
            .into_iter()
            .all(|id| driver.snapshot(id).map(|s| s.kind) != Some(WidgetKind::TextInput)),
        "dismissed"
    );
    assert_eq!((dismissed.get(), cancelled.get()), (1, 0));
    // With the popover gone, Escape is the window's again.
    escape(&mut driver);
    assert_eq!((dismissed.get(), cancelled.get()), (1, 1));
}

fn return_clicks_an_enabled_default_role_surface_before_the_default_button() {
    let (surface, button) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (s, b) = (surface.clone(), button.clone());
    // The last of them: it never has Return.
    let later = Rc::new(Cell::new(0));
    let l = later.clone();
    let show = signal(true);
    let app = App::new().window(
        Window::new("Roles", move || {
            let (s, b, l) = (s.clone(), b.clone(), l.clone());
            Column::new()
                .padding(20.0)
                .child(Button::new("Hide").on_click(move || show.set(false)))
                .child(
                    Surface::new()
                        .width(80.0)
                        .height(30.0)
                        .hidden(move || !show.get())
                        .on_click(move || s.set(s.get() + 1))
                        .button_role(ButtonRole::Default),
                )
                .child(
                    Button::new("OK")
                        .role(ButtonRole::Default)
                        .on_click(move || b.set(b.get() + 1)),
                )
                .child(
                    Surface::new()
                        .width(70.0)
                        .height(30.0)
                        .on_click(move || l.set(l.get() + 1))
                        .button_role(ButtonRole::Default),
                )
                .into()
        })
        .size(300.0, 200.0),
    );
    let mut driver = driver(app);
    // Surface has no `enabled` setter; the disabled case below sends the
    // prop as the core would.
    let target = driver
        .widget_ids()
        .into_iter()
        .find(|&id| {
            driver.snapshot(id).is_some_and(|s| {
                s.kind == WidgetKind::Surface && s.frame.width == 80.0 && s.frame.height == 30.0
            })
        })
        .expect("the clickable surface");
    driver
        .key_press(WINDOW, Key::Enter, Modifiers::NONE)
        .expect("Return");
    driver.pump(SETTLE);
    assert_eq!((surface.get(), button.get()), (1, 0), "the surface first");
    let hide = find_text(&driver, "Hide");
    driver.perform(hide, NativeAction::Click);
    driver.run_for(QUIET);
    driver
        .key_press(WINDOW, Key::Enter, Modifiers::NONE)
        .expect("Return");
    driver.run_for(QUIET);
    assert_eq!(
        (surface.get(), button.get()),
        (1, 1),
        "a hidden surface is skipped"
    );
    // Shown again but disabled: skipped too.
    driver.apply(vec![
        Mutation::SetProp {
            id: target,
            prop: Prop::Hidden(false),
        },
        Mutation::SetProp {
            id: target,
            prop: Prop::Enabled(false),
        },
    ]);
    driver.pump(SETTLE);
    driver
        .key_press(WINDOW, Key::Enter, Modifiers::NONE)
        .expect("Return");
    driver.run_for(QUIET);
    assert_eq!(
        (surface.get(), button.get()),
        (1, 2),
        "a disabled surface is skipped"
    );
    assert_eq!(later.get(), 0, "the last one");
}

fn an_open_popover_follows_its_anchor_when_the_window_resizes() {
    let app = App::new().window(
        Window::new("Resize", || {
            let anchor = FocusHandle::new();
            let a = anchor.clone();
            Row::new()
                .child(Spacer::new())
                .child(Button::new("More").focus_handle(&anchor).on_click(move || {
                    Popover::new(|| Text::new("Details").into())
                        .anchor(&a)
                        .show();
                }))
                .into()
        })
        .size(400.0, 300.0),
    );
    let mut driver = driver(app);
    let more = find_text(&driver, "More");
    driver.perform(more, NativeAction::Click);
    driver.pump(SETTLE);
    let offset = |driver: &MacosTestDriver| {
        let (a, p) = (
            frame(driver, more),
            frame(driver, details(driver).expect("open")),
        );
        (p.origin.x + p.size.width) - (a.origin.x + a.size.width)
    };
    let before = offset(&driver);
    let anchor_before = frame(&driver, more).origin.x;
    driver.resize_window(WINDOW, 600.0, 300.0).expect("resize");
    driver.pump(SETTLE);
    assert!(
        frame(&driver, more).origin.x > anchor_before + 150.0,
        "the anchor moved right"
    );
    assert!(
        (offset(&driver) - before).abs() < 0.5,
        "the popover kept its place next to the anchor: {} vs {before}",
        offset(&driver)
    );
}

fn the_popover_panel_has_appkits_popover_look() {
    let mut driver = driver(popover_app(Edge::Bottom, Rc::default(), false));
    let info = find_text(&driver, "Info");
    driver.perform(info, NativeAction::Click);
    driver.pump(SETTLE);
    let panel = driver
        .widget_ids()
        .into_iter()
        .find(|&id| driver.surface_role(id) == Some(SurfaceRole::Popover))
        .expect("the panel carries the popover role");
    let view = driver.view(panel).expect("view");
    let effect = view
        .subviews()
        .iter()
        .find_map(|v| v.downcast::<NSVisualEffectView>().ok())
        .expect("a visual-effect view behind the panel");
    assert_eq!(effect.material(), NSVisualEffectMaterial::Popover);
    let layer = view.layer().expect("layer-backed");
    let modern =
        NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
            majorVersion: 26,
            minorVersion: 0,
            patchVersion: 0,
        });
    // The shadow is on this view's layer, so the rounding and outline
    // are on the clipping content layer (see `update_shape`).
    assert!(layer.shadowOpacity() > 0.0, "a shadow");
    assert!(layer.shadowRadius() >= 8.0, "a soft shadow");
    assert!(layer.shadowColor().is_some());
    let radius = if modern { 16.0 } else { 10.0 };
    let rounded = std::iter::once(layer.clone())
        .chain(view.subviews().iter().filter_map(|v| v.layer()))
        .any(|l| l.cornerRadius() == radius);
    assert!(rounded, "rounded to the system's {radius} pt");
    let outlined = std::iter::once(layer)
        .chain(view.subviews().iter().filter_map(|v| v.layer()))
        .any(|l| l.borderWidth() == 1.0);
    assert!(outlined, "a hairline outline");
    assert_eq!(
        view.focusRingType(),
        objc2_app_kit::NSFocusRingType::None,
        "the focused panel draws no focus ring, as NSPopover draws none"
    );
}

/// A themed default (a Default-role surface) behind a modal dialog is
/// inert: Return does not press it, though nothing in the dialog takes
/// Return either. A themed default inside the dialog does take it.
fn a_themed_default_behind_a_modal_dialog_does_not_take_return() {
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    let (behind, inside) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (b, i) = (behind.clone(), inside.clone());
    let app = App::new().window(
        Window::new("Modal", move || {
            let (b, i) = (b.clone(), i.clone());
            let show = signal(false);
            show_modal_overlay(OverlayPlacement::Center, move || {
                let i = i.clone();
                Column::new()
                    .padding(12.0)
                    .child(Button::new("Offer OK").on_click(move || show.set(true)))
                    .child(
                        Surface::new()
                            .width(60.0)
                            .height(24.0)
                            .hidden(move || !show.get())
                            .on_click(move || i.set(i.get() + 1))
                            .button_role(ButtonRole::Default),
                    )
                    .into()
            });
            Column::new()
                .padding(20.0)
                .child(
                    Surface::new()
                        .width(80.0)
                        .height(30.0)
                        .on_click(move || b.set(b.get() + 1))
                        .button_role(ButtonRole::Default),
                )
                .into()
        })
        .size(400.0, 300.0),
    );
    let mut driver = driver(app);
    assert!(driver.core().capabilities().modal_surfaces);
    driver
        .key_press(WINDOW, Key::Enter, Modifiers::NONE)
        .expect("Return");
    driver.pump(SETTLE);
    assert_eq!(
        (behind.get(), inside.get()),
        (0, 0),
        "nothing behind the dialog"
    );
    let offer = find_text(&driver, "Offer OK");
    driver.perform(offer, NativeAction::Click);
    driver.run_for(QUIET);
    driver
        .key_press(WINDOW, Key::Enter, Modifiers::NONE)
        .expect("Return");
    driver.run_for(QUIET);
    assert_eq!(
        (behind.get(), inside.get()),
        (0, 1),
        "the dialog's own default"
    );
}
