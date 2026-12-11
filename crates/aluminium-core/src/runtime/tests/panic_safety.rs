//! H10: a panic caught by an embedder must leave this thread's reactive
//! runtime and build context as they were, so later updates still work.

use crate::headless::HeadlessUi;
use crate::prelude::*;
use crate::reactive::call_state;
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
