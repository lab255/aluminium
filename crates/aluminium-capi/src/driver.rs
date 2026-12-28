//! A headless test driver for hosts.
//!
//! A host's own test suite (Node, Bun) plays sessions against its app the
//! way the Rust tests drive a `HeadlessUi`: click a button, type into an
//! input, read the widgets back. [`Driver`] wraps the headless reference
//! backend around a prepared core and takes its commands as JSON, so one
//! function carries the whole driver over any boundary: the C ABI
//! ([`alu_app_drive_headless`](crate::alu_app_drive_headless),
//! [`alu_driver_command`](crate::alu_driver_command)) for Bun, an N-API
//! method for Node. `alu run --headless --dump` prints [`dump`] for a
//! QuickJS app, so a host's test can check that its first frame is the
//! QuickJS one, widget for widget.
//!
//! A driver applies an action and returns. It does not wait for the app:
//! a worker-model host's app answers on another thread, posting its ops,
//! and the host's test drains them with `flush` once the app has handled
//! the events (`posted` says whether anything is queued).
//!
//! # Commands
//!
//! Each command is an object with a `cmd` field; the result is JSON.
//!
//! | `cmd` | Fields | Does | Result |
//! |---|---|---|---|
//! | `dump` | | | [`dump`] |
//! | `a11y` | | | the accessibility tree as text |
//! | `posted` | | | whether posted work is queued |
//! | `flush` | | drains posted work (what a backend's waker does) | `null` |
//! | `quit?` | | | whether the core has quit |
//! | `click` | `label` | clicks the button with this text, native or drawn | `null` |
//! | `clickId` | `id` | clicks the widget | `null` |
//! | `type` | `label` or `id`, `text` | replaces an input's text, as typed | `null` |
//! | `compose` | `label` or `id`, `text` | an input method composes: the input's text is this, of which some is marked | `null` |
//! | `submit` | `label` or `id` | presses Enter in an input | `null` |
//! | `key` | `window`, `key`, `modifiers` (as on the wire: `"Enter"` or `{"Character":"s"}`, shift 1, control 2, alt 4, meta 8) | presses a key in a window | `null` |
//! | `toggle` | `label` or `id` | flips the checkbox with this text or accessible name | `null` |
//! | `flip` | `id` | flips a checkbox or switch | `null` |
//! | `slide` | `id`, `value` | moves a slider | `null` |
//! | `select` | `id`, `index` | picks an option | `null` |
//! | `spin` | `id`, `up` | clicks a number input's arrow | `null` |
//! | `number` | `id`, `value` | commits a number input's value | `null` |
//! | `resize` | `window`, `width`, `height` (points, `0..=f32::MAX`) | resizes a window | `null` |
//! | `close` | `window` | asks to close a window | `null` |
//! | `nativeTables` | `on` | whether tables mounted from now on are the backend's (as at first) or composed, as on one without | `null` |
//! | `timers` | `ms` | advances the core's timers | `null` |
//! | `alerts` | | | the alerts asked for and not answered: `[{ title, message, window, behavior, buttons }]` |
//! | `alert` | `title`, `button` (an index, a title, or `null`) | answers the alert with this title | `null` |
//! | `alertKey` | `title`, `key` (`Enter` or `Escape`) | presses a key in the alert | whether it ended it |
//! | `alertSuppress` | `title` | flips the alert's "Don't ask again" checkbox | `null` |
//! | `quit` | | the platform's Quit | whether the core quit |
//! | `menus` | | | the menu bar (`null` without one), as `[{ title, items: [...] }]`; an item is `{ title, enabled, checked, shortcut }`, a submenu `{ title, items }`, and a separator `null` |
//! | `openMenus`, `closeMenus` | | the user opens the menu bar's menus, which stay as they are until closed | `null` |
//! | `menu` | `path` (titles) | chooses an item of the menu bar | `null` |
//! | `contextMenu` | `label` or `id` | a secondary click on the widget (on a row, see `row`) | the menu that opened, or `null` |
//! | `contextItems` | | | the menu on screen, or `null` |
//! | `choose` | `path` | chooses an item of the context menu | `null` |
//! | `dismiss` | | closes the context menu | `null` |
//! | `toolbar` | `window` | | its items: `[{ title, kind, enabled, text }]` |
//! | `toolbarClick` | `window`, `title` | clicks a toolbar button | `null` |
//! | `toolbarSearch` | `window`, `prompt`, `text` | types in a toolbar's search field | `null` |
//! | `files` | | | the file dialogs not answered: `[{ kind, window, options }]` |
//! | `file` | `paths` | answers the oldest one | `null` |
//! | `table` | `id`, or `of` (its label), or the only table | | `{ columns, count, built, top, rows: [{ index, cells, height, enabled }], selected }`: the rows it has, how many are built, and how far it is scrolled |
//! | `row` | as for `table`, `index`, `do` (`click`, `doubleClick`, `menu`, `return`), `modifiers` (as for `key`, or `"primary"`) | the user acts on a row | for `menu` the menu, else `null` |
//! | `header` | as for `table`, `column` (an index) | clicks a column's header | `null` |
//! | `scrollRows` | as for `table`, `top` | scrolls a table to a row | `null` |
//! | `cells` | `id`, or `of` (its label), or the only cell grid | | its `size`, the line at the `top` (lines count from the start of the history), the `rows` on screen as text (without the blanks at the end), `cursor` (`[row, column]` or `null`), and whether it takes `input` |
//! | `scrollCells` | as for `cells`, `line` | scrolls a cell grid to a line | `null` |
//! | `scroll` | `label` or `id`, `y` (optional) | scrolls a scroll view to `y` | how far it is scrolled |
//! | `typeCells` | as for `cells`, `text` | focuses a cell grid and types in it | `null` |
//! | `pointer` | `label` or `id`, `phase` (`down`, `move`, `up`), `dx`, `dy` | the primary button at a widget's centre, moved by that | `null` |
//! | `focus` | `label` or `id` | gives the widget the keyboard | `null` |
//! | `focused` | | | the focused widget, or `null` |
//! | `editing` | | | of the focused widget its `id`, `label`, `text` whether some of that is being composed (`composing`) and the characters selected (`selection`: `[start, end]`), or `null` |
//! | `caret` | `label` or `id`, `start`, `end` (optional) | selects characters of a text input, or puts the caret at `start` | `null` |
//! | `adjust` | `label` or `id`, `value` | an assistive technology sets a range | `null` |
//!
//! A `label` or `of` names a widget among those the command can act on; one
//! that names several is an error, which lists them (`click` takes the first).
//!
//! A command the headless backend refuses (no button with that text, an
//! action on the wrong kind of widget) is an error, not a panic, and so is
//! a user's action in a window that an alert blocks.

use aluminium_core::headless::{headless_capabilities, FakeWidget, HeadlessUi};
use aluminium_core::{
    Event, Key, NativeParent, Platform, Rgba, UiCore, WidgetId, WidgetKind, WindowId,
};
use serde_json::{json, Value};
use std::panic::{catch_unwind, AssertUnwindSafe};

mod parts;

/// The headless reference backend around a host's core, driven by JSON
/// commands (see the module docs).
pub struct Driver {
    ui: HeadlessUi,
}

impl Driver {
    /// Start `core` on the headless backend: its first batch (the windows
    /// the host already applied) is built, validated and applied. The
    /// keyboard is this host's, not the reference backend's macOS one: the
    /// app and its tests write shortcuts for the host they run on.
    pub fn new(core: UiCore) -> Self {
        core.set_keyboard_platform(Platform::current());
        let mut ui = HeadlessUi::from_core(core, headless_capabilities());
        let batch = ui.core().init();
        ui.apply_mutations(batch);
        Driver { ui }
    }

    /// The headless backend, for Rust callers.
    pub fn ui(&self) -> &HeadlessUi {
        &self.ui
    }

    /// The headless backend, mutably, for Rust callers.
    pub fn ui_mut(&mut self) -> &mut HeadlessUi {
        &mut self.ui
    }

    /// Run one command (JSON, see the module docs) and return its result
    /// as JSON.
    pub fn command(&mut self, json: &str) -> Result<String, String> {
        let parsed: Value =
            serde_json::from_str(json).map_err(|e| format!("invalid driver command JSON: {e}"))?;
        command(&mut self.ui, &parsed).map(|value| value.to_string())
    }
}

/// Run one command (see the module docs) on a headless backend, whoever
/// drives it: a session written as commands plays on every host.
pub fn command(ui: &mut HeadlessUi, command: &Value) -> Result<Value, String> {
    match catch_unwind(AssertUnwindSafe(|| run(ui, command))) {
        Ok(result) => result,
        Err(payload) => Err(payload
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "the headless backend refused the command".into())),
    }
}

/// The alert the command names by its `title`.
fn alert(ui: &HeadlessUi, command: &Value) -> Result<u64, String> {
    let title = text(command, "title")?;
    let mut called = ui.alerts.iter().filter(|(_, a)| a.title == title);
    match (called.next(), called.next()) {
        (Some((id, _)), None) => Ok(*id),
        (None, _) => Err(format!("no alert titled {title:?}")),
        _ => Err(format!("several alerts titled {title:?}")),
    }
}

/// The alerts not answered yet, in the order they were asked for.
fn alerts(ui: &HeadlessUi) -> Value {
    let mut alerts: Vec<_> = ui.alerts.iter().collect();
    alerts.sort_by_key(|(id, _)| **id);
    alerts
        .into_iter()
        .map(|(_, a)| {
            json!({
                "title": a.title,
                "message": a.message,
                "window": a.window.map(|w| w.0),
                "behavior": format!("{:?}", a.behavior),
                "buttons": a.buttons.iter().map(|b| b.title.as_str()).collect::<Vec<_>>(),
            })
        })
        .collect()
}

fn field<'a>(command: &'a Value, name: &str) -> Result<&'a Value, String> {
    command
        .get(name)
        .ok_or_else(|| format!("the command needs a `{name}` field"))
}

fn text<'a>(command: &'a Value, name: &str) -> Result<&'a str, String> {
    field(command, name)?
        .as_str()
        .ok_or_else(|| format!("`{name}` must be a string"))
}

fn number(command: &Value, name: &str) -> Result<f64, String> {
    field(command, name)?
        .as_f64()
        .ok_or_else(|| format!("`{name}` must be a number"))
}

/// A window dimension in points: finite, not negative, and within `f32`
/// (a finite `f64` such as `1e40` would become infinity).
fn dimension(command: &Value, name: &str) -> Result<f32, String> {
    let value = number(command, name)?;
    let points = value as f32;
    if value >= 0.0 && points.is_finite() {
        Ok(points)
    } else {
        Err(format!(
            "`{name}` must be a size in points, from 0 to {:e}; got {value}",
            f32::MAX
        ))
    }
}

fn widget(ui: &HeadlessUi, command: &Value) -> Result<WidgetId, String> {
    let id = field(command, "id")?
        .as_u64()
        .ok_or("`id` must be a widget id")?;
    let id = WidgetId(id);
    if ui.widgets.contains_key(&id) {
        reachable(ui, id)
    } else {
        Err(format!("no widget {id}"))
    }
}

/// `id`, unless an alert keeps the user from its window.
fn reachable(ui: &HeadlessUi, id: WidgetId) -> Result<WidgetId, String> {
    unblocked(ui, ui.window_of(id)).map(|_| id)
}

fn unblocked(ui: &HeadlessUi, window: WindowId) -> Result<WindowId, String> {
    if ui.alert_blocks_window(window) {
        return Err(format!("an alert blocks window {}", window.0));
    }
    Ok(window)
}

/// The widget with the text in the command's `label`.
fn labelled(ui: &HeadlessUi, command: &Value) -> Result<WidgetId, String> {
    let label = text(command, "label")?;
    let id = ui
        .find_by_text(label)
        .ok_or_else(|| format!("no widget with text {label:?}"))?;
    reachable(ui, id)
}

/// The button the command names by its `label`: a native one, or the
/// clickable surface that a themed button's label is in.
fn button(ui: &HeadlessUi, command: &Value) -> Result<WidgetId, String> {
    let hit = labelled(ui, command)?;
    let mut id = hit;
    loop {
        let w = &ui.widgets[&id];
        if w.kind == WidgetKind::Button || w.clickable {
            return Ok(id);
        }
        id = w
            .parent
            .container()
            .ok_or_else(|| format!("{:?} is not on a button", ui.widgets[&hit].text))?;
    }
}

fn window(command: &Value) -> Result<WindowId, String> {
    let id = field(command, "window")?
        .as_u64()
        .and_then(|id| u32::try_from(id).ok())
        .ok_or("`window` must be a window id")?;
    Ok(WindowId(id))
}

fn run(ui: &mut HeadlessUi, command: &Value) -> Result<Value, String> {
    let name = text(command, "cmd")?;
    match name {
        "dump" => return Ok(dump(ui)),
        "a11y" => return Ok(Value::String(ui.a11y_tree())),
        "posted" => return Ok(Value::Bool(ui.core().has_posted_work())),
        "quit?" => return Ok(Value::Bool(ui.is_quit())),
        "flush" => ui.flush(),
        "click" => {
            let id = button(ui, command)?;
            ui.click_id(id);
        }
        "clickId" => {
            let id = widget(ui, command)?;
            ui.click_id(id);
        }
        "type" => {
            let id = parts::named(ui, command, parts::EDITOR)?;
            ui.type_text(id, text(command, "text")?);
        }
        "compose" => {
            let id = parts::named(ui, command, parts::EDITOR)?;
            ui.compose_text(id, text(command, "text")?);
        }
        "caret" => {
            let id = parts::named(ui, command, parts::EDITOR)?;
            let at = |name| -> Result<Option<usize>, String> {
                let value = command.get(name).filter(|value| !value.is_null());
                let count = value.map(|v| v.as_u64().ok_or(format!("`{name}` must be a count")));
                Ok(count.transpose()?.map(|count| count as usize))
            };
            let start = at("start")?.ok_or("`start` is missing")?;
            let end = at("end")?.unwrap_or(start);
            ui.select_text(id, start..end);
        }
        "submit" => {
            let id = parts::named(ui, command, parts::EDITOR)?;
            ui.submit(id);
        }
        "key" => {
            let window = unblocked(ui, window(command)?)?;
            let key = serde_json::from_value(field(command, "key")?.clone())
                .map_err(|e| format!("`key` is not a key: {e}"))?;
            let modifiers = serde_json::from_value(field(command, "modifiers")?.clone())
                .map_err(|e| format!("`modifiers` are not modifiers: {e}"))?;
            ui.press_key(window, key, modifiers);
        }
        "toggle" => {
            let id = parts::named(ui, command, parts::CHECKBOX)?;
            let w = ui.widgets.get_mut(&id).expect("just found");
            w.checked = !w.checked;
            let value = w.checked;
            ui.deliver(Event::Toggled { id, value });
        }
        "flip" => {
            let id = widget(ui, command)?;
            ui.flip(id);
        }
        "slide" => {
            let id = widget(ui, command)?;
            ui.set_slider(id, number(command, "value")?);
        }
        "select" => {
            let id = widget(ui, command)?;
            let index = field(command, "index")?
                .as_u64()
                .ok_or("`index` must be a non-negative integer")?;
            ui.select(id, index as usize);
        }
        "spin" => {
            let id = widget(ui, command)?;
            let up = field(command, "up")?
                .as_bool()
                .ok_or("`up` must be a boolean")?;
            ui.spin(id, up);
        }
        "number" => {
            let id = widget(ui, command)?;
            ui.commit_number(id, number(command, "value")?);
        }
        "resize" => {
            let window = window(command)?;
            let width = dimension(command, "width")?;
            let height = dimension(command, "height")?;
            ui.resize(window, width, height);
        }
        "nativeTables" => {
            let on = field(command, "on")?.as_bool();
            let mut capabilities = ui.core().capabilities();
            capabilities.tables = on.ok_or("`on` must be a boolean")?;
            ui.core().set_capabilities(capabilities);
        }
        "close" => ui.request_close(unblocked(ui, window(command)?)?),
        "timers" => {
            let ms = field(command, "ms")?
                .as_u64()
                .ok_or("`ms` must be a non-negative integer")?;
            ui.advance_timers(ms);
        }
        "alerts" => return Ok(alerts(ui)),
        "alert" => {
            let id = alert(ui, command)?;
            let button = match field(command, "button")? {
                Value::Null => None,
                Value::String(title) => Some(
                    ui.alerts[&id]
                        .buttons
                        .iter()
                        .position(|b| b.title == *title)
                        .ok_or_else(|| format!("the alert has no button {title:?}"))?,
                ),
                index => Some(
                    index
                        .as_u64()
                        .ok_or("`button` must be an index, a title or null")?
                        as usize,
                ),
            };
            ui.complete_alert(id, button);
        }
        "alertKey" => {
            let id = alert(ui, command)?;
            let key = match text(command, "key")? {
                "Enter" => Key::Enter,
                "Escape" => Key::Escape,
                other => return Err(format!("`key` must be Enter or Escape, not {other}")),
            };
            return Ok(Value::Bool(ui.press_alert_key(id, key)));
        }
        "alertSuppress" => {
            let id = alert(ui, command)?;
            ui.toggle_alert_suppression(id);
        }
        "quit" => return Ok(Value::Bool(ui.request_quit())),
        other => return parts::run(ui, other, command),
    }
    Ok(Value::Null)
}

fn color(c: Option<Rgba>) -> Value {
    c.map_or(Value::Null, |c| json!([c.r, c.g, c.b, c.a]))
}

fn parent(p: &NativeParent) -> Value {
    match p {
        NativeParent::Window(w) => json!({ "window": w.0 }),
        NativeParent::ScrollContent(w) => json!({ "scroll": w.0 }),
        NativeParent::SurfaceContent(w) => json!({ "surface": w.0 }),
        NativeParent::SplitPane { split, pane } => json!({ "split": split.0, "pane": pane }),
        // A parent added to the protocol later.
        other => json!(format!("{other:?}")),
    }
}

fn widget_json(id: WidgetId, w: &FakeWidget) -> Value {
    json!({
        "id": id.0,
        "kind": format!("{:?}", w.kind),
        "parent": parent(&w.parent),
        "frame": [w.frame.x, w.frame.y, w.frame.width, w.frame.height],
        "text": w.text,
        "placeholder": w.placeholder,
        "enabled": w.enabled,
        "hidden": w.hidden,
        "checked": w.checked,
        "value": w.value,
        "min": w.min,
        "max": w.max,
        "step": w.step,
        "items": w.items,
        "selected": w.selected,
        "fontSize": w.font_size,
        "bold": w.bold,
        "color": color(w.text_color),
        "background": color(w.background),
        "a11yLabel": w.a11y_label,
    })
}

/// The headless backend's windows and widgets as JSON: `{ windows: [{ id,
/// title, width, height }], widgets: [...] }`, open windows by id and
/// widgets in creation order, each with its id, kind, native parent,
/// frame, text, placeholder, state (enabled, hidden, checked, value, min,
/// max, step, items, selected), font size, weight, text and background
/// colour (`[r, g, b, a]` or `null`) and accessibility label.
pub fn dump(ui: &HeadlessUi) -> Value {
    let mut windows: Vec<(&WindowId, _)> = ui.windows.iter().filter(|(_, w)| w.open).collect();
    windows.sort_by_key(|(id, _)| **id);
    let windows: Vec<Value> = windows
        .into_iter()
        .map(
            |(id, w)| json!({ "id": id.0, "title": w.title, "width": w.width, "height": w.height }),
        )
        .collect();
    let mut widgets: Vec<(&WidgetId, &FakeWidget)> = ui.widgets.iter().collect();
    widgets.sort_by_key(|(_, w)| w.order);
    let widgets: Vec<Value> = widgets
        .into_iter()
        .map(|(id, w)| widget_json(*id, w))
        .collect();
    json!({ "windows": windows, "widgets": widgets })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aluminium_core::tree::{AppEvent, EventMask, NodeId, NodeKind, Op, WindowOptions};
    use aluminium_core::{App, Key, Modifiers, Prop, Shortcut};

    /// An app's Command-Return (Control-Return off macOS), written for the
    /// host as a TypeScript app writes it, is pressed by the same keys in
    /// the test window, on every host and from a focused text area.
    #[test]
    fn the_hosts_primary_return_presses_a_surface_from_a_text_area() {
        let (root, note, send) = (NodeId(1), NodeId(2), NodeId(3));
        let create = |id, kind| Op::CreateNode { id, kind };
        let child = |child| Op::InsertChild {
            parent: root,
            child,
            before: None,
        };
        let core = UiCore::new(App::new());
        core.apply_ops(&[
            create(root, NodeKind::Column),
            create(note, NodeKind::TextArea),
            create(send, NodeKind::Surface),
            Op::SetProp {
                id: send,
                prop: Prop::KeyEquivalent(Shortcut::new(Key::Enter, Modifiers::PRIMARY)),
            },
            Op::Listen {
                id: send,
                events: EventMask::CLICKED,
            },
            child(note),
            child(send),
            Op::OpenWindow {
                window: WindowId(1),
                options: WindowOptions::new("Note"),
                root,
            },
            Op::Focus { id: note },
        ])
        .unwrap();
        let mut driver = Driver::new(core);
        let mut press = |modifiers: Modifiers| {
            let command = json!({
                "cmd": "key", "window": 1, "key": "Enter", "modifiers": modifiers.bits(),
            });
            driver.command(&command.to_string()).unwrap();
            let events = driver.ui().core().take_app_events();
            events
                .iter()
                .filter(|e| matches!(e, AppEvent::Node { id, .. } if *id == send))
                .count()
        };
        assert_eq!(press(Modifiers::NONE), 0, "the text area's");
        assert_eq!(press(Modifiers::PRIMARY), 1);
    }

    /// A key is a user's action too: refused in a window an alert blocks.
    #[test]
    fn a_key_in_a_window_an_alert_blocks_is_refused() {
        use aluminium_core::prelude::*;
        use aluminium_core::{show_alert, AlertButton, AlertOptions};
        let core = UiCore::new(App::new().window(Window::new("Ask", || {
            Button::new("Ask")
                .shortcut(Shortcut::primary('k'))
                .on_click(|| {
                    show_alert(
                        AlertOptions::new("Sure?").button(AlertButton::new("Yes")),
                        |_| {},
                    )
                })
                .into()
        })));
        let mut driver = Driver::new(core);
        let key = json!({
            "cmd": "key",
            "window": 1,
            "key": { "Character": "k" },
            "modifiers": Modifiers::PRIMARY.bits(),
        })
        .to_string();
        driver.command(&key).unwrap();
        assert_eq!(driver.ui().alerts.len(), 1, "the shortcut asks");
        let refused = driver.command(&key).unwrap_err();
        assert!(refused.contains("alert blocks window 1"), "{refused}");
        driver
            .command(r#"{"cmd":"alert","title":"Sure?","button":0}"#)
            .unwrap();
        driver.command(&key).unwrap();
        assert_eq!(driver.ui().alerts.len(), 1, "asked again");
    }
}
