//! H10: a panic caught by an embedder must leave this thread's reactive
//! runtime and build context as they were, so later updates still work.

use crate::headless::HeadlessUi;
use crate::prelude::*;
use crate::reactive::{call_state, create_scope, dispose_scope};
use crate::runtime::context::{current_appearance, current_window_size};
use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;

/// Nothing the runtime sets around a call is left behind.
#[track_caller]
fn assert_clean() {
    assert_eq!(
        call_state(),
        (0, false, false, None),
        "(batch depth, flushing, observer set, current scope)"
    );
    assert!(current_window_size().is_none(), "a window is still current");
    assert!(
        current_appearance().is_none(),
        "an appearance is still current"
    );
    assert!(
        super::super::current_metrics().is_none(),
        "a core is still current"
    );
}

/// Later writes on this thread still run their effects.
#[track_caller]
fn assert_effects_run() {
    let source = signal(0);
    let seen = Rc::new(Cell::new(-1));
    {
        let seen = seen.clone();
        effect(move || seen.set(source.get()));
    }
    source.set(7);
    assert_eq!(seen.get(), 7, "an effect missed a later write");
    batch(|| source.set(8));
    assert_eq!(seen.get(), 8, "an effect missed a later batched write");
}

fn quietly<R>(f: impl FnOnce() -> R) -> std::thread::Result<R> {
    catch_unwind(AssertUnwindSafe(f))
}

fn app() -> App {
    App::new().window(Window::new("panics", || {
        let count = signal(0);
        let broken = signal(false);
        Column::new()
            .child(Button::new("handler panics").on_click(|| panic!("handler")))
            .child(Button::new("break builder").on_click(move || broken.set(true)))
            .child(Button::new("add").on_click(move || count.update(|n| *n += 1)))
            .child(Text::dynamic(move || format!("count {}", count.get())))
            .child(Dyn::new(move || {
                if broken.get() {
                    panic!("builder");
                }
                Text::new("built").into()
            }))
            .into()
    }))
}

#[test]
fn a_caught_handler_effect_or_builder_panic_leaves_later_updates_working() {
    // A handler.
    let mut ui = HeadlessUi::new(app());
    assert!(quietly(|| ui.click("handler panics")).is_err());
    assert_clean();
    ui.click("add");
    assert!(ui.has_text("count 1"), "{:?}", ui.texts());
    assert_effects_run();

    // An effect, outside any core.
    let trigger = signal(0);
    let runs = Rc::new(Cell::new(0));
    {
        let runs = runs.clone();
        effect(move || {
            runs.set(runs.get() + 1);
            if trigger.get() == 1 {
                panic!("effect");
            }
        });
    }
    assert!(quietly(|| trigger.set(1)).is_err());
    assert_clean();
    trigger.set(2);
    assert_eq!(runs.get(), 3, "the effect that panicked runs again");
    assert_effects_run();

    // A builder, on a rebuild inside an event...
    assert!(quietly(|| ui.click("break builder")).is_err());
    assert_clean();
    ui.click("add");
    assert!(ui.has_text("count 2"), "{:?}", ui.texts());
    assert_effects_run();

    // ...and while a window is first built.
    let unbuildable = App::new().window(Window::new("panics", || panic!("builder")));
    assert!(quietly(|| HeadlessUi::new(unbuildable)).is_err());
    assert_clean();
    let mut fresh = HeadlessUi::new(app());
    fresh.click("add");
    assert!(fresh.has_text("count 1"), "{:?}", fresh.texts());
    assert_effects_run();
}

/// The `Create` in `batch` of the widget showing `text`.
pub(super) fn widget_with_text(batch: &[crate::protocol::Mutation], text: &str) -> crate::WidgetId {
    batch
        .iter()
        .find_map(|m| match m {
            crate::protocol::Mutation::Create { id, props, .. }
                if props.contains(&crate::Prop::Text(text.into())) =>
            {
                Some(*id)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no widget {text:?} in {batch:?}"))
}

#[test]
fn by_default_a_panic_becomes_a_quit_batch_and_its_message() {
    use crate::protocol::{Event, Mutation};
    use crate::runtime::{PanicPolicy, UiCore};
    let core = UiCore::new(app());
    let init = core.init();
    let boom = widget_with_text(&init, "handler panics");
    let add = widget_with_text(&init, "add");
    assert_eq!(core.take_panic(), None);
    assert_eq!(
        core.handle_event(Event::Clicked { id: boom }),
        vec![Mutation::Quit]
    );
    assert_eq!(core.take_panic().as_deref(), Some("handler"));
    assert_eq!(core.take_panic(), None, "taken once");
    assert_clean();
    // The core is stopped; the thread is not.
    assert!(core.handle_event(Event::Clicked { id: add }).is_empty());
    assert!(core.flush().is_empty());
    assert_effects_run();

    // A builder that panics while the window is first built.
    let core = UiCore::new(App::new().window(Window::new("x", || panic!("init"))));
    assert_eq!(core.init(), vec![Mutation::Quit]);
    assert_eq!(core.take_panic().as_deref(), Some("init"));
    assert_clean();

    // `Unwind` is an explicit opt-in.
    let core = UiCore::new(app());
    core.set_panic_policy(PanicPolicy::Unwind);
    let init = core.init();
    let boom = widget_with_text(&init, "handler panics");
    assert!(quietly(|| core.handle_event(Event::Clicked { id: boom })).is_err());
    assert_eq!(core.take_panic(), None);
}

/// A bare `UiCore` contains panics by default, so a native backend that
/// calls it from an `extern "C"` callback is safe without opting in: the
/// panicking handler's event returns the error batch, and nothing unwinds
/// into the caller (no `catch_unwind` here; an unwind fails the test).
#[test]
fn a_native_style_dispatch_contains_a_panicking_handler_by_default() {
    use crate::protocol::{Event, Mutation};
    use crate::runtime::UiCore;
    let core = UiCore::new(app());
    let init = core.init();
    let boom = widget_with_text(&init, "handler panics");
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let batch = core.handle_event(Event::Clicked { id: boom });
    std::panic::set_hook(hook);
    assert_eq!(batch, vec![Mutation::Quit]);
    assert_eq!(core.take_panic().as_deref(), Some("handler"));
}

/// A window whose "go" button writes `count`, which an effect created
/// before the label reads and panics on (once, while `armed`), so the
/// label's own update is still queued when the effect unwinds.
fn effect_panics_app(armed: Rc<Cell<bool>>) -> App {
    App::new().window(Window::new("effect panics", move || {
        let count = signal(0);
        let armed = armed.clone();
        effect(move || {
            if count.get() > 0 && armed.replace(false) {
                panic!("effect");
            }
        });
        Column::new()
            .child(Button::new("go").on_click(move || count.update(|n| *n += 1)))
            .child(Text::dynamic(move || format!("count {}", count.get())))
            .into()
    }))
}

/// The label of a fresh UI on this thread still follows its signal.
#[track_caller]
fn assert_fresh_ui_updates() {
    let mut fresh = HeadlessUi::new(app());
    fresh.click("add");
    assert!(fresh.has_text("count 1"), "{:?}", fresh.texts());
}

#[test]
fn an_effect_panic_inside_a_contained_event_leaves_the_thread_usable() {
    use crate::protocol::{Event, Mutation};
    use crate::runtime::UiCore;
    let core = UiCore::new(effect_panics_app(Rc::new(Cell::new(true))));
    let init = core.init();
    let go = widget_with_text(&init, "go");
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let batch = core.handle_event(Event::Clicked { id: go });
    std::panic::set_hook(hook);
    assert_eq!(batch, vec![Mutation::Quit]);
    assert_eq!(core.take_panic().as_deref(), Some("effect"));
    assert_clean();
    assert!(crate::reactive::is_quiescent(), "nothing left queued");
    assert_effects_run();
    assert_fresh_ui_updates();
}

#[test]
fn an_effect_panic_caught_by_the_embedder_leaves_the_same_core_working() {
    // `HeadlessUi` lets panics unwind (`PanicPolicy::Unwind`), so the core
    // lives on.
    let mut ui = HeadlessUi::new(effect_panics_app(Rc::new(Cell::new(true))));
    assert!(quietly(|| ui.click("go")).is_err());
    assert_clean();
    // The label's update, queued behind the effect that panicked, is
    // delivered by the next entry point rather than left pending until an
    // unrelated write.
    ui.flush();
    assert!(ui.has_text("count 1"), "{:?}", ui.texts());
    ui.click("go");
    assert!(ui.has_text("count 2"), "{:?}", ui.texts());
    assert_effects_run();
    assert_fresh_ui_updates();
}

#[test]
fn a_panicking_cleanup_still_disposes_the_whole_scope() {
    let ran = Rc::new(Cell::new(0));
    let (scope, held) = create_scope(|| {
        let held = signal(1);
        let (first, second) = (ran.clone(), ran.clone());
        on_cleanup(move || first.set(first.get() + 1));
        on_cleanup(|| panic!("cleanup"));
        on_cleanup(move || second.set(second.get() + 1));
        let (_child, ()) = create_scope(|| on_cleanup(|| panic!("child cleanup")));
        held
    });
    let caught = quietly(|| dispose_scope(scope));
    let message = super::super::panic::message(&*caught.expect_err("the panic propagates"));
    assert_eq!(
        message, "child cleanup",
        "the first panic is the one raised"
    );
    assert_eq!(ran.get(), 2, "the other cleanups still ran");
    assert!(!crate::reactive::scope_is_alive(scope), "the scope is gone");
    assert_eq!(held.try_get(), None, "and its signals with it");
    assert_clean();
    assert_effects_run();
}

#[test]
fn a_panicking_prop_on_a_reused_editor_does_not_leak_its_text() {
    let mut ui = HeadlessUi::new(App::new().window(Window::new("reuse", || {
        let broken = signal(false);
        Column::new()
            .child(Button::new("break").on_click(move || broken.set(true)))
            .child(Dyn::new(move || {
                if broken.get() {
                    TextInput::new().text(|| panic!("prop")).into()
                } else {
                    TextInput::new().into()
                }
            }))
            .into()
    })));
    let input = ui.only(crate::protocol::WidgetKind::TextInput);
    ui.type_text(input, "draft");
    assert!(quietly(|| ui.click("break")).is_err());
    assert_eq!(
        crate::runtime::reused_editor_text(),
        None,
        "a later fresh mount would seed itself from the old editor's text"
    );
    assert_clean();
}
