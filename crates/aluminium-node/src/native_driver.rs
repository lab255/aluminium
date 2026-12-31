//! An app in a real window, driven by a test (the `native-driver` feature).
//!
//! As [`drive_headless`](crate::drive_headless), but on the platform's backend,
//! through its test driver: the test presses the native controls and reads them
//! back. Only what `packages/aluminium-react/test/native.mjs` needs.
//!
//! | `cmd` | Fields | Does | Result |
//! |---|---|---|---|
//! | `dump` | | | `{ windows: [{ id, title, open }], widgets: [{ id, kind, text, surface, enabled }] }`, as the toolkit has them; `surface` is the id of the one a widget is in |
//! | `posted` | | | whether posted work is queued |
//! | `flush` | | runs the native loop until it is idle | `null` |
//! | `click` | `id` | presses a button, native or drawn (its surface); an error for anything else | `null` |
//! | `type` | `id`, `text` | replaces an input's text, as typed | `null` |
//! | `cells` | `id` | | a cell grid's `size` (`[columns, rows]`) and the `rows` it has on screen, as the native control shows them, without the blanks at their ends |
//! | `typeKeys` | `id`, `text` | focuses a cell grid and presses a key for each character | `null` |
//! | `close` | `window` | the window's close button | `null` |
//! | `pixels` | `window` | | `{ colours, hash }` of what it shows, or `null` |

use crate::{failure, guard, registry, take_app};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::{NativeParent, WidgetId, WidgetKind, WindowId};
use napi::Result;
use napi_derive::napi;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::time::Duration;

#[cfg(target_os = "linux")]
use aluminium_gtk::GtkTestDriver as Driver;
#[cfg(target_os = "macos")]
use aluminium_macos::MacosTestDriver as Driver;
#[cfg(target_os = "windows")]
use aluminium_windows::Win32TestDriver as Driver;

/// Ids count up from 1, and the apps are small.
const IDS: std::ops::Range<u64> = 1..500;

/// How long the native loop runs at most before the test looks again.
const PUMP: Duration = Duration::from_millis(100);

thread_local! {
    static DRIVERS: RefCell<HashMap<u32, Driver>> = RefCell::default();
}

/// Run the app in the platform backend's test driver, until
/// [`free_native_driver`]. Consumes the app.
#[napi(js_name = "__driveNative")]
pub fn drive_native(app: u32) -> Result<u32> {
    guard(|| {
        let driver = Driver::from_core(take_app(app)?).map_err(|e| failure(e.to_string()))?;
        DRIVERS.with(|d| d.borrow_mut().insert(app, driver));
        Ok(app)
    })
}

/// Run one command (JSON) and return its result (JSON).
#[napi(js_name = "__nativeCommand")]
pub fn native_command(driver: u32, command: String) -> Result<String> {
    guard(|| {
        let command: Value =
            serde_json::from_str(&command).map_err(|e| failure(format!("bad command: {e}")))?;
        DRIVERS.with(|d| {
            let mut drivers = d.borrow_mut();
            let driver = drivers
                .get_mut(&driver)
                .ok_or_else(|| failure(format!("no native driver {driver} on this thread")))?;
            let result = perform(driver, &command).map_err(failure)?;
            Ok(result.to_string())
        })
    })
}

/// End a driven run: its windows close.
#[napi(js_name = "__freeNativeDriver")]
pub fn free_native_driver(driver: u32) -> Result<()> {
    guard(|| {
        let ended = DRIVERS.with(|d| d.borrow_mut().remove(&driver));
        drop(ended);
        let over = registry().remove(&driver);
        drop(over);
        Ok(())
    })
}

fn perform(driver: &mut Driver, command: &Value) -> std::result::Result<Value, String> {
    let number = |name: &str| command[name].as_u64().ok_or(format!("no `{name}`"));
    let window = || {
        u32::try_from(number("window")?)
            .map(WindowId)
            .map_err(|e| e.to_string())
    };
    match command["cmd"].as_str().unwrap_or_default() {
        "posted" => return Ok(driver.core().has_posted_work().into()),
        "dump" => return Ok(dump(driver)),
        "pixels" => return Ok(pixels(driver, window()?)),
        "flush" => driver.pump(PUMP),
        "click" => click(driver, WidgetId(number("id")?))?,
        "type" => {
            let text = command["text"].as_str().ok_or("no `text`")?;
            let id = WidgetId(number("id")?);
            act(driver, id, NativeAction::SetText(text.into()))?;
        }
        "cells" => {
            let cells = driver
                .cells(WidgetId(number("id")?))
                .map_err(|e| e.to_string())?;
            // The control also has the row below them, for when it is scrolled.
            let size = (cells.size.0, cells.size.1.saturating_sub(1));
            let rows = cells.rows.iter().take(size.1.into());
            let rows: Vec<_> = rows.map(|r| r.trim_end()).collect();
            return Ok(json!({ "size": size, "rows": rows }));
        }
        "typeKeys" => {
            let text = command["text"].as_str().ok_or("no `text`")?;
            driver.type_cells_by_keys(WidgetId(number("id")?), text)?;
        }
        "close" => close(driver, window()?)?,
        other => return Err(format!("no command `{other}` in a native run")),
    }
    Ok(Value::Null)
}

/// A driver ignores a press on what is no button, and the test would wait for
/// what it does until its time is over.
fn click(driver: &mut Driver, id: WidgetId) -> std::result::Result<(), String> {
    let widget = driver.snapshot(id).ok_or(format!("no widget {id}"))?;
    if !matches!(widget.kind, WidgetKind::Button | WidgetKind::Surface) {
        return Err(format!("{id} is a {:?}, no button to press", widget.kind));
    }
    if !widget.enabled {
        return Err(format!("{id}, a {:?}, is disabled", widget.kind));
    }
    act(driver, id, NativeAction::Click)
}

fn act(driver: &mut Driver, id: WidgetId, action: NativeAction) -> std::result::Result<(), String> {
    driver.snapshot(id).ok_or(format!("no widget {id}"))?;
    driver.perform(id, action);
    Ok(())
}

fn dump(driver: &Driver) -> Value {
    let surface = |id| match driver.core().native_parent(id) {
        Some(NativeParent::SurfaceContent(surface)) => Some(surface.0),
        _ => None,
    };
    let widgets = IDS.filter_map(|id| {
        let widget = driver.snapshot(WidgetId(id))?;
        Some(json!({
            "id": id,
            "kind": format!("{:?}", widget.kind),
            "text": widget.text,
            "surface": surface(WidgetId(id)),
            "enabled": widget.enabled,
        }))
    });
    let windows = (1..50).filter_map(|id| {
        let (title, open) = window(driver, WindowId(id))?;
        Some(json!({ "id": id, "title": title, "open": open }))
    });
    json!({ "widgets": widgets.collect::<Vec<_>>(), "windows": windows.collect::<Vec<_>>() })
}

/// The title of a window that is there, and whether it is on the screen.
#[cfg(not(target_os = "linux"))]
fn window(driver: &Driver, id: WindowId) -> Option<(String, bool)> {
    let window = driver.window_snapshot(id)?;
    window.open.then_some((window.title, true))
}

#[cfg(target_os = "linux")]
fn window(driver: &Driver, id: WindowId) -> Option<(String, bool)> {
    use gtk4::prelude::{GtkWindowExt, WidgetExt};
    let window = driver.window(id)?;
    Some((
        window.title().unwrap_or_default().into(),
        window.is_visible(),
    ))
}

#[cfg(not(target_os = "linux"))]
fn close(driver: &mut Driver, id: WindowId) -> std::result::Result<(), String> {
    driver.request_window_close(id)
}

#[cfg(target_os = "linux")]
fn close(driver: &mut Driver, id: WindowId) -> std::result::Result<(), String> {
    driver.window(id).ok_or(format!("no window {}", id.0))?;
    driver.request_close(id);
    Ok(())
}

fn pixels(driver: &Driver, id: WindowId) -> Value {
    let Some(capture) = driver.capture(id) else {
        return Value::Null;
    };
    #[cfg(target_os = "linux")]
    let pixels = capture.pixels;
    #[cfg(not(target_os = "linux"))]
    let pixels = capture.rgba;
    let colours: HashSet<&[u8]> = pixels.chunks(4).collect();
    let mut hash = DefaultHasher::new();
    pixels.hash(&mut hash);
    json!({ "colours": colours.len(), "hash": format!("{:x}", hash.finish()) })
}
