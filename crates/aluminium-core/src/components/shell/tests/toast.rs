//! Toasts: announced in the accessibility tree, dismissed after their
//! timeout without stealing focus, queued one at a time, with an action.

use super::{mount, tagged, Caps, PLATFORMS};
use crate::components::shell::{tags, use_toasts, Toast, DEFAULT_TOAST_TIMEOUT_MS};
use crate::headless::HeadlessUi;
use crate::reactive::{signal, Signal};
use crate::view::{Button, Column, TextInput};
use crate::{App, Window};

const W: crate::protocol::WindowId = crate::protocol::WindowId(1);

/// A window with a text field and buttons that queue toasts.
fn app(undone: Signal<u32>) -> App {
    App::new().window(Window::new("Mail", move || {
        let toasts = use_toasts();
        let (one, two, three) = (toasts.clone(), toasts.clone(), toasts);
        Column::new()
            .child(TextInput::new().test_id("draft"))
            .child(Button::new("Archive").on_click(move || {
                one.show(
                    Toast::new("Message archived")
                        .action("Undo", move || undone.update(|n| *n += 1)),
                );
            }))
            .child(Button::new("Archive two").on_click(move || {
                two.show(Toast::new("First").timeout(1000));
                two.show(Toast::new("Second").timeout(1000));
            }))
            .child(Button::new("Dismiss").on_click(move || three.dismiss()))
            .into()
    }))
}

fn button(ui: &HeadlessUi, title: &str) -> crate::protocol::WidgetId {
    ui.find_by_text(title)
        .unwrap_or_else(|| panic!("no {title:?}"))
}

#[test]
fn a_toast_is_announced_and_dismissed_after_its_timeout_without_stealing_focus() {
    for (name, platform) in PLATFORMS {
        let mut ui = mount(app(signal(0)), platform, Caps::Full);
        let draft = ui.find_by_test_id("draft").unwrap();
        ui.focus(draft);
        ui.click_id(button(&ui, "Archive"));
        assert_eq!(ui.focused(), Some(draft), "{name}: focus stays");
        assert_eq!(tagged(&ui, tags::TOAST).len(), 1, "{name}");
        let tree = ui.a11y_tree();
        assert!(
            tree.contains("Message archived"),
            "{name}: in the tree\n{tree}"
        );
        let toast = tagged(&ui, tags::TOAST)[0];
        assert_eq!(
            ui.widgets[&toast].a11y_role,
            Some(crate::protocol::AccessibilityRole::Status),
            "{name}: a status"
        );
        assert_eq!(
            ui.chrome.announcements,
            vec![(Some(W), "Message archived".to_string())],
            "{name}: announced once, in its window"
        );

        ui.advance_timers(DEFAULT_TOAST_TIMEOUT_MS - 1);
        assert_eq!(tagged(&ui, tags::TOAST).len(), 1, "{name}: not yet");
        ui.advance_timers(1);
        assert!(tagged(&ui, tags::TOAST).is_empty(), "{name}: dismissed");
        assert!(!ui.a11y_tree().contains("Message archived"), "{name}");
        assert_eq!(ui.focused(), Some(draft), "{name}: focus stays");
    }
}

#[test]
fn toasts_queue_one_at_a_time() {
    let mut ui = mount(app(signal(0)), crate::theme::Platform::MacOS, Caps::Full);
    ui.click_id(button(&ui, "Archive two"));
    assert!(ui.has_text("First"));
    assert!(!ui.has_text("Second"));
    ui.advance_timers(1000);
    assert!(!ui.has_text("First"));
    assert!(ui.has_text("Second"), "the next follows");
    let announced: Vec<&str> = ui
        .chrome
        .announcements
        .iter()
        .map(|(_, m)| m.as_str())
        .collect();
    assert_eq!(announced, ["First", "Second"], "each as it is shown");
    assert_eq!(tagged(&ui, tags::TOAST).len(), 1);
    ui.advance_timers(1000);
    assert!(tagged(&ui, tags::TOAST).is_empty());
}

#[test]
fn dismissing_a_toast_shows_the_next() {
    let mut ui = mount(app(signal(0)), crate::theme::Platform::Windows, Caps::Full);
    ui.click_id(button(&ui, "Archive two"));
    ui.click_id(button(&ui, "Dismiss"));
    assert!(!ui.has_text("First"));
    assert!(ui.has_text("Second"));
}

#[test]
fn a_toasts_action_runs_and_dismisses_it() {
    let undone = signal(0);
    let mut ui = mount(app(undone), crate::theme::Platform::Linux, Caps::Full);
    ui.click_id(button(&ui, "Archive"));
    let action = tagged(&ui, tags::TOAST_ACTION);
    assert_eq!(action.len(), 1);
    ui.click_id(action[0]);
    assert_eq!(undone.get(), 1);
    assert!(tagged(&ui, tags::TOAST).is_empty());
    // The cancelled timer does nothing later.
    ui.advance_timers(DEFAULT_TOAST_TIMEOUT_MS);
    assert_eq!(undone.get(), 1);
}

#[test]
fn a_toast_shown_from_a_replaced_subtree_still_times_out() {
    use crate::view::{Dyn, Text};
    let first = signal(true);
    let app = App::new().window(Window::new("Mail", move || {
        let toasts = use_toasts();
        Dyn::new(move || {
            if first.get() {
                toasts.show(Toast::new("Saved").timeout(100));
                Text::new("editing").into()
            } else {
                Text::new("elsewhere").into()
            }
        })
        .into()
    }));
    let mut ui = mount(app, crate::theme::Platform::MacOS, Caps::Full);
    assert!(ui.has_text("Saved"));
    first.set(false);
    ui.flush();
    ui.advance_timers(200);
    assert!(tagged(&ui, tags::TOAST).is_empty(), "dismissed on time");
}

/// R5-W17: Fluent's toast action is a bordered button: a plain one there
/// has no tint and reads as text. Other presets keep the plain one.
#[test]
fn a_fluent_toasts_action_looks_like_a_button() {
    use crate::protocol::ButtonStyle;
    for (fluent, want) in [(true, ButtonStyle::Bordered), (false, ButtonStyle::Plain)] {
        let base = if fluent {
            crate::theme::Theme::fluent()
        } else {
            crate::theme::Theme::macos()
        };
        let core = crate::runtime::UiCore::new(app(signal(0)).theme(base));
        let mut ui = HeadlessUi::from_core(core, Caps::Full.capabilities());
        let batch = ui.core().init();
        ui.apply_mutations(batch);
        ui.click_id(button(&ui, "Archive"));
        let action = tagged(&ui, tags::TOAST_ACTION)[0];
        assert_eq!(ui.widgets[&action].button_style, want, "fluent: {fluent}");
    }
}
