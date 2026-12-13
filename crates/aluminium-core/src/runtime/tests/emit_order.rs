//! A handle's direct mutations (a web view's message, a log view's append)
//! go out in program order with the prop changes around them, though prop
//! effects are deferred to the end of the handler's batch.

use crate::headless::headless_capabilities;
use crate::prelude::*;
use crate::protocol::{Event, Mutation, Prop, WidgetId, WidgetKind};
use crate::view::web::{LogHandle, WebViewHandle};
use crate::view::{LogView, WebView};
use crate::UiCore;

fn core_for(app: App) -> (UiCore, Vec<Mutation>) {
    let core = UiCore::new(app);
    core.set_capabilities(headless_capabilities());
    let batch = core.init();
    (core, batch)
}

fn button(batch: &[Mutation], title: &str) -> WidgetId {
    batch
        .iter()
        .find_map(|m| match m {
            Mutation::Create {
                id,
                kind: WidgetKind::Button,
                props,
                ..
            } if props.contains(&Prop::Text(title.into())) => Some(*id),
            _ => None,
        })
        .expect("the button")
}

fn position(batch: &[Mutation], what: &str, f: impl Fn(&Mutation) -> bool) -> usize {
    batch
        .iter()
        .position(f)
        .unwrap_or_else(|| panic!("no {what} in {batch:?}"))
}

#[test]
fn a_web_view_message_follows_the_url_set_before_it_and_precedes_the_one_after() {
    let url = signal("https://example.com/a".to_string());
    let handle = WebViewHandle::new();
    let (h1, h2) = (handle.clone(), handle.clone());
    let (core, batch) = core_for(App::new().window(Window::new("web", move || {
        let (h1, h2) = (h1.clone(), h2.clone());
        Column::new()
            .child(WebView::new(move || url.get()).handle(&handle))
            .child(Button::new("Before").on_click(move || {
                url.set("https://example.com/b".into());
                h1.post_message("after the url");
            }))
            .child(Button::new("After").on_click(move || {
                h2.post_message("before the url");
                url.set("https://example.com/c".into());
            }))
            .into()
    })));
    let before = button(&batch, "Before");
    let after = button(&batch, "After");

    let batch = core.handle_event(Event::Clicked { id: before });
    let set = position(
        &batch,
        "SetProp(Url)",
        |m| matches!(m, Mutation::SetProp { prop: Prop::Url(u), .. } if u.ends_with("/b")),
    );
    let post = position(&batch, "PostWebMessage", |m| {
        matches!(m, Mutation::PostWebMessage { .. })
    });
    assert!(set < post, "the url was set first: {batch:?}");

    let batch = core.handle_event(Event::Clicked { id: after });
    let set = position(
        &batch,
        "SetProp(Url)",
        |m| matches!(m, Mutation::SetProp { prop: Prop::Url(u), .. } if u.ends_with("/c")),
    );
    let post = position(&batch, "PostWebMessage", |m| {
        matches!(m, Mutation::PostWebMessage { .. })
    });
    assert!(post < set, "the message was posted first: {batch:?}");
}

#[test]
fn a_log_append_follows_the_text_set_before_it() {
    let status = signal("idle".to_string());
    let log = LogHandle::new();
    let l = log.clone();
    let (core, batch) = core_for(App::new().window(Window::new("log", move || {
        let l = l.clone();
        Column::new()
            .child(Text::dynamic(move || status.get()))
            .child(LogView::new(&log))
            .child(Button::new("Run").on_click(move || {
                status.set("running".into());
                l.append("started\n");
            }))
            .into()
    })));
    let run = button(&batch, "Run");
    let batch = core.handle_event(Event::Clicked { id: run });
    let set = position(
        &batch,
        "SetProp(Text)",
        |m| matches!(m, Mutation::SetProp { prop: Prop::Text(t), .. } if t == "running"),
    );
    let append = position(&batch, "AppendText", |m| {
        matches!(m, Mutation::AppendText { .. })
    });
    assert!(set < append, "the status was set first: {batch:?}");
}
