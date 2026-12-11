//! Walks the plain descriptor objects built by the JavaScript `aluminium`
//! module into aluminium-core [`View`] builders.
//!
//! A descriptor is `{ kind, style, props, on, ...payload }` (see
//! `packages/aluminium-ts/index.js`). Reactive pieces — dynamic text,
//! `enabled`/`checked`/`value` closures, handlers, `Dyn` builders — are
//! stored as [`Persistent`] function handles and invoked through the
//! engine, so reads of JS signals inside them track dependencies exactly
//! like Rust closures do.

use crate::engine::{js_error_message, Engine};
use aluminium_core::style::{Align, Dim, Edges, Justify, Style};
use aluminium_core::view::{
    Button, Checkbox, Column, Divider, Dyn, Image, NumberInput, ProgressBar, RadioGroup, Row,
    Scroll, Select, Slider, Spacer, Switch, Text, TextArea, TextInput, View,
};
use aluminium_core::{ImageFit, Rgba, TextAlign};
use rquickjs::{Array, Coerced, Ctx, Function, Object, Persistent, Value};
use std::rc::Rc;

type JsFn = Persistent<Function<'static>>;

/// Build the window root: call the JS root function and convert its result.
/// Errors are reported (stderr plus the app's error log) and yield an empty
/// view — a broken root must not poison the runtime.
pub(crate) fn build_root(engine: &Rc<Engine>, root: &JsFn) -> View {
    // Runs inside the window's reactive scope, so the scope's disposal
    // (the window closing) is observed here.
    engine.track_window();
    // The first moment a UI core exists: start timers that module-level
    // code created.
    engine.start_pending_timers();
    engine.with_js(|ctx| match call_view(engine, ctx, root) {
        Ok(view) => view,
        Err(message) => {
            engine.report("error while building the UI root", &message);
            Column::new().into()
        }
    })
}

/// Call a persisted JS function and convert its return value into a view.
fn call_view(engine: &Rc<Engine>, ctx: &Ctx<'_>, f: &JsFn) -> Result<View, String> {
    let func = f.clone().restore(ctx).map_err(|e| e.to_string())?;
    let value: Value = func.call(()).map_err(|e| js_error_message(ctx, e))?;
    to_view(engine, ctx, value)
}

/// Convert one descriptor (or bare string) into a [`View`].
fn to_view<'js>(engine: &Rc<Engine>, ctx: &Ctx<'js>, value: Value<'js>) -> Result<View, String> {
    if let Some(s) = value.as_string() {
        let text = s.to_string().map_err(|e| e.to_string())?;
        return Ok(Text::new(text).into());
    }
    if value.is_promise() {
        return Err(
            "got a Promise instead of a view — the run root, Dyn builders and other view \
             functions must return their view synchronously (not be async); await inside \
             an event handler instead"
                .into(),
        );
    }
    let Some(obj) = value.into_object() else {
        return Err(
            "a view must be a builder (Column, Text, …) or a string — got something else".into(),
        );
    };
    let kind: String = get_opt(&obj, "kind")?.ok_or_else(|| {
        "object is not a view descriptor (no 'kind') — did a builder return a plain object?"
            .to_string()
    })?;
    let style = read_style(&obj, &kind)?;

    match kind.as_str() {
        "column" => {
            let mut col = Column::new().style(style);
            for child in children_of(&obj)? {
                col = col.child(to_view(engine, ctx, child)?);
            }
            Ok(col.into())
        }
        "row" => {
            let mut row = Row::new().style(style);
            for child in children_of(&obj)? {
                row = row.child(to_view(engine, ctx, child)?);
            }
            Ok(row.into())
        }
        "spacer" => {
            let size: Option<f64> = get_opt(&obj, "size")?;
            Ok(match size {
                Some(size) => Spacer::fixed(size as f32).into(),
                None => Spacer::new().into(),
            })
        }
        "text" => {
            let mut text = match text_source(engine, ctx, &obj, "text", "Text")? {
                TextSource::Static(s) => Text::new(s),
                TextSource::Dynamic(f) => Text::dynamic(f),
            };
            text = text.style(style.clone());
            // Re-apply text styling through the builder methods so the
            // corresponding native props are emitted, not just layout style.
            if let Some(size) = style.font_size {
                text = text.font_size(size);
            }
            if style.bold {
                text = text.bold();
            }
            if let Some(color) = style.text_color {
                text = text.color(color);
            }
            if style.wrap {
                text = text.wrap();
            }
            if style.text_align != TextAlign::Start {
                text = text.align_text(style.text_align);
            }
            Ok(text.into())
        }
        "button" => {
            let mut button = match text_source(engine, ctx, &obj, "text", "Button")? {
                TextSource::Static(s) => Button::new(s),
                TextSource::Dynamic(f) => Button::dynamic(f),
            };
            button = button.style(style.clone());
            if let Some(size) = style.font_size {
                button = button.font_size(size);
            }
            if let Some(f) = handler(&obj, "click")? {
                let call = js_action(engine, ctx, f, "onClick");
                button = button.on_click(call);
            }
            if let Some(f) = prop_fn(&obj, "enabled")? {
                button = button.enabled(js_bool_getter(engine, ctx, f, "enabled", true));
            }
            Ok(button.into())
        }
        "textInput" => {
            let font_size = style.font_size;
            let mut input = TextInput::new().style(style);
            if let Some(placeholder) = prop_opt::<String>(&obj, "placeholder")? {
                input = input.placeholder(placeholder);
            }
            if let Some(f) = prop_fn(&obj, "value")? {
                input = input.text(js_string_getter(engine, ctx, f, "value"));
            }
            if let Some(f) = handler(&obj, "input")? {
                let engine = engine.clone();
                let pers = Persistent::save(ctx, f);
                input = input.on_input(move |text: String| {
                    if let Err(message) = engine.call_js::<(String,), ()>(&pers, (text,)) {
                        engine.report("error in onInput handler", &message);
                    }
                });
            }
            if let Some(f) = handler(&obj, "submit")? {
                input = input.on_submit(js_action(engine, ctx, f, "onSubmit"));
            }
            if let Some(f) = prop_fn(&obj, "enabled")? {
                input = input.enabled(js_bool_getter(engine, ctx, f, "enabled", true));
            }
            if let Some(size) = font_size {
                input = input.font_size(size);
            }
            Ok(input.into())
        }
        "checkbox" => {
            let label: String = get_opt(&obj, "text")?
                .ok_or_else(|| "Checkbox(label) expects a string label".to_string())?;
            let font_size = style.font_size;
            let mut checkbox = Checkbox::new(label).style(style);
            if let Some(f) = prop_fn(&obj, "checked")? {
                checkbox = checkbox.checked(js_bool_getter(engine, ctx, f, "checked", false));
            }
            if let Some(f) = handler(&obj, "toggle")? {
                let engine = engine.clone();
                let pers = Persistent::save(ctx, f);
                checkbox = checkbox.on_toggle(move |v: bool| {
                    if let Err(message) = engine.call_js::<(bool,), ()>(&pers, (v,)) {
                        engine.report("error in onToggle handler", &message);
                    }
                });
            }
            if let Some(f) = prop_fn(&obj, "enabled")? {
                checkbox = checkbox.enabled(js_bool_getter(engine, ctx, f, "enabled", true));
            }
            if let Some(size) = font_size {
                checkbox = checkbox.font_size(size);
            }
            Ok(checkbox.into())
        }
        "slider" => {
            let min: f64 = get_opt(&obj, "min")?.unwrap_or(0.0);
            let max: f64 = get_opt(&obj, "max")?.unwrap_or(1.0);
            let mut slider = Slider::new(min, max).style(style);
            if let Some(f) = prop_fn(&obj, "value")? {
                slider = slider.value(js_f64_getter(engine, ctx, f, "value"));
            }
            if let Some(f) = handler(&obj, "change")? {
                let engine = engine.clone();
                let pers = Persistent::save(ctx, f);
                slider = slider.on_change(move |v: f64| {
                    if let Err(message) = engine.call_js::<(f64,), ()>(&pers, (v,)) {
                        engine.report("error in onChange handler", &message);
                    }
                });
            }
            if let Some(f) = prop_fn(&obj, "enabled")? {
                slider = slider.enabled(js_bool_getter(engine, ctx, f, "enabled", true));
            }
            Ok(slider.into())
        }
        "textArea" => {
            let font_size = style.font_size;
            let mut area = TextArea::new().style(style);
            if let Some(f) = prop_fn(&obj, "text")? {
                area = area.text(js_string_getter(engine, ctx, f, "text"));
            }
            if let Some(f) = handler(&obj, "input")? {
                let engine = engine.clone();
                let pers = Persistent::save(ctx, f);
                area = area.on_input(move |text: String| {
                    if let Err(message) = engine.call_js::<(String,), ()>(&pers, (text,)) {
                        engine.report("error in onInput handler", &message);
                    }
                });
            }
            if let Some(f) = prop_fn(&obj, "enabled")? {
                area = area.enabled(js_bool_getter(engine, ctx, f, "enabled", true));
            }
            if let Some(size) = font_size {
                area = area.font_size(size);
            }
            Ok(area.into())
        }
        "image" => {
            let mut image = match text_source(engine, ctx, &obj, "src", "Image")? {
                TextSource::Static(s) => Image::new(s),
                TextSource::Dynamic(f) => Image::dynamic(f),
            };
            image = image.style(style);
            if let Some(fit) = prop_opt::<String>(&obj, "fit")? {
                image = image.fit(parse_fit(&fit)?);
            }
            Ok(image.into())
        }
        "progressBar" => {
            let mut bar = ProgressBar::new().style(style);
            // `range(min, max)` records both endpoints, so one implies both.
            if let Some(min) = get_opt::<f64>(&obj, "min")? {
                let max: f64 = get_opt(&obj, "max")?.unwrap_or(1.0);
                bar = bar.range(min, max);
            }
            if let Some(f) = prop_fn(&obj, "value")? {
                bar = bar.value(js_f64_getter(engine, ctx, f, "value"));
            }
            if let Some(f) = prop_fn(&obj, "indeterminate")? {
                bar = bar.indeterminate(js_bool_getter(engine, ctx, f, "indeterminate", false));
            }
            Ok(bar.into())
        }
        "select" => {
            let mut select = match items_source(engine, ctx, &obj, "Select")? {
                ItemsSource::Static(items) => Select::new(items),
                ItemsSource::Dynamic(f) => Select::dynamic(f),
            };
            select = select.style(style);
            if let Some(f) = prop_fn(&obj, "selected")? {
                let engine = engine.clone();
                let pers = Persistent::save(ctx, f);
                // Out-of-range indices are the backend's problem (it clamps
                // silently); only negatives need flooring here.
                select = select.selected(move || {
                    engine
                        .call_js::<(), Coerced<f64>>(&pers, ())
                        .map(|v| v.0.max(0.0) as usize)
                        .unwrap_or_else(|message| {
                            engine.report("error in selected() closure", &message);
                            0
                        })
                });
            }
            if let Some(f) = handler(&obj, "select")? {
                let engine = engine.clone();
                let pers = Persistent::save(ctx, f);
                select = select.on_select(move |index: usize| {
                    if let Err(message) = engine.call_js::<(f64,), ()>(&pers, (index as f64,)) {
                        engine.report("error in onSelect handler", &message);
                    }
                });
            }
            if let Some(f) = prop_fn(&obj, "enabled")? {
                select = select.enabled(js_bool_getter(engine, ctx, f, "enabled", true));
            }
            Ok(select.into())
        }
        "switch" => {
            let mut switch = Switch::new().style(style);
            if let Some(f) = prop_fn(&obj, "checked")? {
                switch = switch.checked(js_bool_getter(engine, ctx, f, "checked", false));
            }
            if let Some(f) = handler(&obj, "toggle")? {
                let engine = engine.clone();
                let pers = Persistent::save(ctx, f);
                switch = switch.on_toggle(move |v: bool| {
                    if let Err(message) = engine.call_js::<(bool,), ()>(&pers, (v,)) {
                        engine.report("error in onToggle handler", &message);
                    }
                });
            }
            if let Some(f) = prop_fn(&obj, "enabled")? {
                switch = switch.enabled(js_bool_getter(engine, ctx, f, "enabled", true));
            }
            Ok(switch.into())
        }
        "radioGroup" => {
            let font_size = style.font_size;
            let mut group = match items_source(engine, ctx, &obj, "RadioGroup")? {
                ItemsSource::Static(items) => RadioGroup::new(items),
                ItemsSource::Dynamic(f) => RadioGroup::dynamic(f),
            };
            group = group.style(style);
            if let Some(f) = prop_fn(&obj, "selected")? {
                let engine = engine.clone();
                let pers = Persistent::save(ctx, f);
                // Out-of-range indices are the backend's problem (it clamps
                // silently); only negatives need flooring here.
                group = group.selected(move || {
                    engine
                        .call_js::<(), Coerced<f64>>(&pers, ())
                        .map(|v| v.0.max(0.0) as usize)
                        .unwrap_or_else(|message| {
                            engine.report("error in selected() closure", &message);
                            0
                        })
                });
            }
            if let Some(f) = handler(&obj, "select")? {
                let engine = engine.clone();
                let pers = Persistent::save(ctx, f);
                group = group.on_select(move |index: usize| {
                    if let Err(message) = engine.call_js::<(f64,), ()>(&pers, (index as f64,)) {
                        engine.report("error in onSelect handler", &message);
                    }
                });
            }
            if let Some(f) = prop_fn(&obj, "enabled")? {
                group = group.enabled(js_bool_getter(engine, ctx, f, "enabled", true));
            }
            if let Some(size) = font_size {
                group = group.font_size(size);
            }
            Ok(group.into())
        }
        "numberInput" => {
            let min: f64 = get_opt(&obj, "min")?.unwrap_or(0.0);
            let max: f64 = get_opt(&obj, "max")?.unwrap_or(1.0);
            let font_size = style.font_size;
            let mut input = NumberInput::new(min, max).style(style);
            if let Some(step) = prop_opt::<f64>(&obj, "step")? {
                input = input.step(step);
            }
            if let Some(f) = prop_fn(&obj, "value")? {
                input = input.value(js_f64_getter(engine, ctx, f, "value"));
            }
            if let Some(f) = handler(&obj, "change")? {
                let engine = engine.clone();
                let pers = Persistent::save(ctx, f);
                input = input.on_change(move |v: f64| {
                    if let Err(message) = engine.call_js::<(f64,), ()>(&pers, (v,)) {
                        engine.report("error in onChange handler", &message);
                    }
                });
            }
            if let Some(f) = prop_fn(&obj, "enabled")? {
                input = input.enabled(js_bool_getter(engine, ctx, f, "enabled", true));
            }
            if let Some(size) = font_size {
                input = input.font_size(size);
            }
            Ok(input.into())
        }
        "divider" => Ok(Divider::new().style(style).into()),
        "scroll" => {
            let content: Value = obj
                .get::<_, Option<Value>>("content")
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "Scroll(content) expects a child view".to_string())?;
            let content = to_view(engine, ctx, content)?;
            Ok(Scroll::new(content).style(style).into())
        }
        "dyn" => {
            let builder: Function = obj
                .get::<_, Option<Function>>("builder")
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "Dyn(builder) expects a function".to_string())?;
            let pers = Persistent::save(ctx, builder);
            let engine = engine.clone();
            let dyn_view = Dyn::new(move || {
                engine.with_js(|ctx| match call_view(&engine, ctx, &pers) {
                    Ok(view) => view,
                    Err(message) => {
                        engine.report("error in Dyn builder", &message);
                        Column::new().into()
                    }
                })
            });
            Ok(dyn_view.container_style(style).into())
        }
        other => Err(format!("unknown view kind '{other}'")),
    }
}

/// A string payload of Text/Button/Image: a static string or a JS closure.
enum TextSource {
    Static(String),
    Dynamic(Box<dyn Fn() -> String>),
}

fn text_source<'js>(
    engine: &Rc<Engine>,
    ctx: &Ctx<'js>,
    obj: &Object<'js>,
    key: &'static str,
    what: &str,
) -> Result<TextSource, String> {
    let value: Value = obj
        .get::<_, Option<Value>>(key)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{what}(...) expects a string or a () => string closure"))?;
    if let Some(f) = value.as_function() {
        let getter = js_string_getter(engine, ctx, f.clone(), key);
        Ok(TextSource::Dynamic(Box::new(getter)))
    } else if let Some(s) = value.as_string() {
        Ok(TextSource::Static(
            s.to_string().map_err(|e| e.to_string())?,
        ))
    } else {
        Err(format!(
            "{what}(...) expects a string or a () => string closure"
        ))
    }
}

/// The `items` payload of Select/RadioGroup: a static string array or a JS
/// closure returning one.
enum ItemsSource {
    Static(Vec<String>),
    Dynamic(Box<dyn Fn() -> Vec<String>>),
}

fn items_source<'js>(
    engine: &Rc<Engine>,
    ctx: &Ctx<'js>,
    obj: &Object<'js>,
    what: &str,
) -> Result<ItemsSource, String> {
    let bad = || format!("{what}(items) expects a string array or a () => string[] closure");
    let value: Value = obj
        .get::<_, Option<Value>>("items")
        .map_err(|e| e.to_string())?
        .ok_or_else(bad)?;
    if let Some(f) = value.as_function() {
        let engine = engine.clone();
        let pers = Persistent::save(ctx, f.clone());
        Ok(ItemsSource::Dynamic(Box::new(move || {
            engine
                .call_js::<(), Vec<Coerced<String>>>(&pers, ())
                .map(|items| items.into_iter().map(|s| s.0).collect())
                .unwrap_or_else(|message| {
                    engine.report("error in items() closure", &message);
                    Vec::new()
                })
        })))
    } else if let Some(array) = value.as_array() {
        let mut out = Vec::with_capacity(array.len());
        for item in array.iter::<Coerced<String>>() {
            out.push(item.map_err(|e| e.to_string())?.0);
        }
        Ok(ItemsSource::Static(out))
    } else {
        Err(bad())
    }
}

/// A reactive `() -> String` reading a JS closure (coercing the result).
fn js_string_getter<'js>(
    engine: &Rc<Engine>,
    ctx: &Ctx<'js>,
    f: Function<'js>,
    what: &'static str,
) -> impl Fn() -> String + 'static {
    let engine = engine.clone();
    let pers = Persistent::save(ctx, f);
    move || {
        engine
            .call_js::<(), Coerced<String>>(&pers, ())
            .map(|s| s.0)
            .unwrap_or_else(|message| {
                engine.report(&format!("error in {what}() closure"), &message);
                String::new()
            })
    }
}

/// A reactive `() -> f64` reading a JS closure (coercing the result).
fn js_f64_getter<'js>(
    engine: &Rc<Engine>,
    ctx: &Ctx<'js>,
    f: Function<'js>,
    what: &'static str,
) -> impl Fn() -> f64 + 'static {
    let engine = engine.clone();
    let pers = Persistent::save(ctx, f);
    move || {
        engine
            .call_js::<(), Coerced<f64>>(&pers, ())
            .map(|v| v.0)
            .unwrap_or_else(|message| {
                engine.report(&format!("error in {what}() closure"), &message);
                0.0
            })
    }
}

/// A reactive `() -> bool` reading a JS closure (coercing the result).
fn js_bool_getter<'js>(
    engine: &Rc<Engine>,
    ctx: &Ctx<'js>,
    f: Function<'js>,
    what: &'static str,
    fallback: bool,
) -> impl Fn() -> bool + 'static {
    let engine = engine.clone();
    let pers = Persistent::save(ctx, f);
    move || {
        engine
            .call_js::<(), Coerced<bool>>(&pers, ())
            .map(|b| b.0)
            .unwrap_or_else(|message| {
                engine.report(&format!("error in {what}() closure"), &message);
                fallback
            })
    }
}

/// A no-argument JS handler wrapped for core `on_click`/`on_submit`.
fn js_action<'js>(
    engine: &Rc<Engine>,
    ctx: &Ctx<'js>,
    f: Function<'js>,
    what: &'static str,
) -> impl Fn() + 'static {
    let engine = engine.clone();
    let pers = Persistent::save(ctx, f);
    move || {
        if let Err(message) = engine.call_js::<(), ()>(&pers, ()) {
            engine.report(&format!("error in {what} handler"), &message);
        }
    }
}

/// The `children` array of a container, empty when absent.
fn children_of<'js>(obj: &Object<'js>) -> Result<Vec<Value<'js>>, String> {
    let Some(array) = obj
        .get::<_, Option<Array>>("children")
        .map_err(|e| e.to_string())?
    else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(array.len());
    for item in array.iter::<Value>() {
        out.push(item.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

/// A named function from the descriptor's `on` handler group.
fn handler<'js>(obj: &Object<'js>, name: &str) -> Result<Option<Function<'js>>, String> {
    let Some(group) = obj
        .get::<_, Option<Object>>("on")
        .map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    group
        .get::<_, Option<Function>>(name)
        .map_err(|e| e.to_string())
}

/// A named function from the descriptor's `props` group.
fn prop_fn<'js>(obj: &Object<'js>, name: &str) -> Result<Option<Function<'js>>, String> {
    let Some(group) = obj
        .get::<_, Option<Object>>("props")
        .map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    group
        .get::<_, Option<Function>>(name)
        .map_err(|e| e.to_string())
}

/// A named plain value from the descriptor's `props` group.
fn prop_opt<'js, T: rquickjs::FromJs<'js>>(
    obj: &Object<'js>,
    name: &str,
) -> Result<Option<T>, String> {
    let Some(group) = obj
        .get::<_, Option<Object>>("props")
        .map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    group.get::<_, Option<T>>(name).map_err(|e| e.to_string())
}

/// An optional property directly on the descriptor object.
fn get_opt<'js, T: rquickjs::FromJs<'js>>(
    obj: &Object<'js>,
    name: &str,
) -> Result<Option<T>, String> {
    obj.get::<_, Option<T>>(name).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// Style

/// Build a core [`Style`] from the descriptor's `style` object. `kind`
/// selects per-kind defaults (Scroll grows and stretches like the Rust
/// builder; `Dyn.grow()` also stretches).
fn read_style(obj: &Object<'_>, kind: &str) -> Result<Style, String> {
    let mut style = Style::default();
    if kind == "scroll" {
        style.flex_grow = 1.0;
        style.align_self = Some(Align::Stretch);
    }
    let Some(source) = obj
        .get::<_, Option<Object>>("style")
        .map_err(|e| e.to_string())?
    else {
        return Ok(style);
    };

    if let Some(v) = get_opt::<Value>(&source, "padding")? {
        style.padding = read_edges(v, "padding")?;
    }
    if let Some(v) = get_opt::<Value>(&source, "margin")? {
        style.margin = read_edges(v, "margin")?;
    }
    if let Some(gap) = get_opt::<f64>(&source, "gap")? {
        style.gap = gap as f32;
    }
    if let Some(w) = get_opt::<f64>(&source, "width")? {
        style.width = Dim::Px(w as f32);
    }
    if let Some(h) = get_opt::<f64>(&source, "height")? {
        style.height = Dim::Px(h as f32);
    }
    if let Some(w) = get_opt::<f64>(&source, "minWidth")? {
        style.min_width = Dim::Px(w as f32);
    }
    if let Some(h) = get_opt::<f64>(&source, "minHeight")? {
        style.min_height = Dim::Px(h as f32);
    }
    if let Some(w) = get_opt::<f64>(&source, "maxWidth")? {
        style.max_width = Dim::Px(w as f32);
    }
    if let Some(h) = get_opt::<f64>(&source, "maxHeight")? {
        style.max_height = Dim::Px(h as f32);
    }
    if get_opt::<bool>(&source, "grow")?.unwrap_or(false) {
        style.flex_grow = 1.0;
        if kind == "dyn" && style.align_self.is_none() {
            style.align_self = Some(Align::Stretch);
        }
    }
    if let Some(a) = get_opt::<String>(&source, "align")? {
        style.align_items = Some(parse_align(&a)?);
    }
    if let Some(j) = get_opt::<String>(&source, "justify")? {
        style.justify_content = Some(parse_justify(&j)?);
    }
    if let Some(a) = get_opt::<String>(&source, "alignSelf")? {
        style.align_self = Some(parse_align(&a)?);
    }
    if let Some(size) = get_opt::<f64>(&source, "fontSize")? {
        style.font_size = Some(size as f32);
    }
    if get_opt::<bool>(&source, "bold")?.unwrap_or(false) {
        style.bold = true;
    }
    if let Some(hex) = get_opt::<String>(&source, "color")? {
        style.text_color = Some(parse_hex_color(&hex)?);
    }
    if get_opt::<bool>(&source, "wrap")?.unwrap_or(false) {
        style.wrap = true;
    }
    if let Some(a) = get_opt::<String>(&source, "textAlign")? {
        style.text_align = parse_text_align(&a)?;
    }
    Ok(style)
}

/// `n` → all edges; `[h, v]` → symmetric.
fn read_edges(value: Value<'_>, what: &str) -> Result<Edges, String> {
    if let Some(n) = value.as_number() {
        return Ok(Edges::all(n as f32));
    }
    if let Some(array) = value.as_array() {
        let h: f64 = array.get(0).map_err(|e| e.to_string())?;
        let v: f64 = array.get(1).map_err(|e| e.to_string())?;
        return Ok(Edges::symmetric(h as f32, v as f32));
    }
    Err(format!(
        "{what}(...) expects a number or an [horizontal, vertical] pair"
    ))
}

fn parse_align(s: &str) -> Result<Align, String> {
    match s {
        "start" => Ok(Align::Start),
        "center" => Ok(Align::Center),
        "end" => Ok(Align::End),
        "stretch" => Ok(Align::Stretch),
        other => Err(format!(
            "invalid alignment '{other}' (expected 'start' | 'center' | 'end' | 'stretch')"
        )),
    }
}

fn parse_justify(s: &str) -> Result<Justify, String> {
    match s {
        "start" => Ok(Justify::Start),
        "center" => Ok(Justify::Center),
        "end" => Ok(Justify::End),
        "space-between" => Ok(Justify::SpaceBetween),
        "space-around" => Ok(Justify::SpaceAround),
        "space-evenly" => Ok(Justify::SpaceEvenly),
        other => Err(format!(
            "invalid justification '{other}' (expected 'start' | 'center' | 'end' | \
             'space-between' | 'space-around' | 'space-evenly')"
        )),
    }
}

fn parse_fit(s: &str) -> Result<ImageFit, String> {
    match s {
        "contain" => Ok(ImageFit::Contain),
        "cover" => Ok(ImageFit::Cover),
        "stretch" => Ok(ImageFit::Stretch),
        other => Err(format!(
            "invalid fit '{other}' (expected 'contain' | 'cover' | 'stretch')"
        )),
    }
}

fn parse_text_align(s: &str) -> Result<TextAlign, String> {
    match s {
        "start" => Ok(TextAlign::Start),
        "center" => Ok(TextAlign::Center),
        "end" => Ok(TextAlign::End),
        other => Err(format!(
            "invalid text alignment '{other}' (expected 'start' | 'center' | 'end')"
        )),
    }
}

/// Parse `'#rrggbb'` into an [`Rgba`].
fn parse_hex_color(s: &str) -> Result<Rgba, String> {
    let hex = s.strip_prefix('#').ok_or_else(|| bad_color(s))?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad_color(s));
    }
    let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| bad_color(s));
    Ok(Rgba::rgb(channel(0)?, channel(2)?, channel(4)?))
}

fn bad_color(s: &str) -> String {
    format!("invalid color '{s}' (expected '#rrggbb')")
}
