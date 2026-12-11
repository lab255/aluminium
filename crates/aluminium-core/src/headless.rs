//! Headless backend: applies the mutation protocol to an in-memory widget
//! tree. Two uses:
//!
//! * [`HeadlessUi`] — a test driver. Build an [`App`], simulate clicks,
//!   typing, toggles, and resizes, and assert on the resulting widgets.
//!   It also *validates the protocol contract* (frames after creates,
//!   leaf-first destroys, no unknown ids), so core bugs fail loudly in
//!   tests before they ever reach a native backend.
//! * [`HeadlessBackend`] — a [`Backend`] impl that initializes the UI and
//!   exits. Used by `alu run --headless` as a cross-platform smoke test.

use crate::app::App;
use crate::backend::Backend;
use crate::error::AluError;
use crate::protocol::{
    Appearance, Event, FileDialogKind, FileDialogOptions, FontFamily, HeuristicMeasurer, ImageFit,
    Material, Mutation, NativeParent, Prop, Rect, Rgba, TextAlign, WidgetId, WidgetKind,
    WindowAppearance, WindowBackground, WindowId,
};
use crate::runtime::UiCore;
use std::collections::HashMap;
use std::path::PathBuf;

/// In-memory stand-in for a native widget.
#[derive(Debug)]
pub struct FakeWidget {
    pub kind: WidgetKind,
    pub parent: NativeParent,
    pub frame: Rect,
    pub has_frame: bool,
    pub text: String,
    pub placeholder: String,
    pub checked: bool,
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub enabled: bool,
    pub font_size: Option<f32>,
    pub bold: bool,
    pub wrap: bool,
    pub align: TextAlign,
    /// Effective text colour; `None` is the platform default.
    pub text_color: Option<Rgba>,
    pub scroll_content: Option<(f32, f32)>,
    pub source: String,
    pub symbol: Option<String>,
    pub image_tint: Option<Rgba>,
    pub fit: ImageFit,
    pub indeterminate: bool,
    pub items: Vec<String>,
    pub selected: usize,
    pub step: f64,
    pub background: Option<Rgba>,
    pub border_color: Option<Rgba>,
    pub border_width: f32,
    pub corner_radius: f32,
    pub material: Option<Material>,
    pub font_family: FontFamily,
    /// Creation order, for stable iteration in assertions.
    pub order: u64,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PendingFileDialog {
    pub window: WindowId,
    pub kind: FileDialogKind,
    pub options: FileDialogOptions,
}

#[derive(Debug)]
pub struct FakeWindow {
    pub title: String,
    pub width: f32,
    pub height: f32,
    pub open: bool,
    pub titlebar_transparent: bool,
    /// As created, except that a `Solid` colour holds the effective
    /// `ColorValue::Rgba` (system colours resolved like widget colours).
    pub background: WindowBackground,
    pub movable_by_background: bool,
    pub appearance: WindowAppearance,
    pub effective_appearance: Appearance,
}

/// Test driver: owns a [`UiCore`] plus the fake native tree.
pub struct HeadlessUi {
    core: UiCore,
    pub widgets: HashMap<WidgetId, FakeWidget>,
    pub windows: HashMap<WindowId, FakeWindow>,
    order: u64,
    quit: bool,
    timers: HashMap<u64, (u64, u64)>,
    pub file_dialogs: HashMap<u64, PendingFileDialog>,
    system_appearance: Appearance,
}

impl HeadlessUi {
    pub fn new(app: App) -> Self {
        let core = UiCore::new(app);
        core.set_measurer(HeuristicMeasurer);
        let mut ui = HeadlessUi {
            core,
            widgets: HashMap::new(),
            windows: HashMap::new(),
            order: 0,
            quit: false,
            timers: HashMap::new(),
            file_dialogs: HashMap::new(),
            system_appearance: Appearance::Light,
        };
        let batch = ui.core.init();
        ui.apply(batch);
        ui
    }

    /// Apply a mutation batch, validating protocol invariants.
    fn apply(&mut self, batch: Vec<Mutation>) {
        let mut created: Vec<WidgetId> = Vec::new();
        let mut appearance_reports = Vec::new();
        for m in batch {
            match m {
                Mutation::CreateWindow {
                    window,
                    title,
                    width,
                    height,
                    titlebar_transparent,
                    background,
                    movable_by_background,
                    appearance,
                    ..
                } => {
                    assert!(
                        !self.windows.contains_key(&window),
                        "window {window:?} created twice"
                    );
                    let effective_appearance = match appearance {
                        WindowAppearance::Dark => Appearance::Dark,
                        WindowAppearance::Light => Appearance::Light,
                        WindowAppearance::System => self.system_appearance,
                        #[allow(unreachable_patterns)]
                        other => unreferenced_variant("WindowAppearance", &other),
                    };
                    self.windows.insert(
                        window,
                        FakeWindow {
                            title,
                            width,
                            height,
                            open: true,
                            titlebar_transparent,
                            background: match background {
                                WindowBackground::Solid(color) => {
                                    WindowBackground::Solid(color.placeholder_rgba().into())
                                }
                                other => other,
                            },
                            movable_by_background,
                            appearance,
                            effective_appearance,
                        },
                    );
                    appearance_reports.push((window, effective_appearance));
                }
                Mutation::SetWindowTitle { window, title } => {
                    self.windows
                        .get_mut(&window)
                        .unwrap_or_else(|| panic!("SetWindowTitle for unknown {window:?}"))
                        .title = title;
                }
                Mutation::Create {
                    id,
                    kind,
                    parent,
                    props,
                } => {
                    assert!(!self.widgets.contains_key(&id), "widget {id} created twice");
                    match parent {
                        NativeParent::Window(w) => {
                            assert!(
                                self.windows.contains_key(&w),
                                "widget {id} created in unknown window {w:?}"
                            );
                        }
                        NativeParent::ScrollContent(s) => {
                            let sw = self.widgets.get(&s).unwrap_or_else(|| {
                                panic!("widget {id} created in unknown scroll {s}")
                            });
                            assert_eq!(sw.kind, WidgetKind::Scroll, "parent of {id} not a Scroll");
                        }
                        NativeParent::SurfaceContent(s) => {
                            let sw = self.widgets.get(&s).unwrap_or_else(|| {
                                panic!("widget {id} created in unknown surface {s}")
                            });
                            assert_eq!(sw.kind, WidgetKind::Surface);
                        }
                        #[allow(unreachable_patterns)]
                        other => unreferenced_variant("NativeParent", &other),
                    }
                    self.order += 1;
                    let mut w = FakeWidget {
                        kind,
                        parent,
                        frame: Rect::default(),
                        has_frame: false,
                        text: String::new(),
                        placeholder: String::new(),
                        checked: false,
                        value: 0.0,
                        min: 0.0,
                        max: 1.0,
                        enabled: true,
                        font_size: None,
                        bold: false,
                        wrap: false,
                        align: TextAlign::Start,
                        text_color: None,
                        scroll_content: None,
                        source: String::new(),
                        symbol: None,
                        image_tint: None,
                        fit: ImageFit::Contain,
                        indeterminate: false,
                        items: Vec::new(),
                        selected: 0,
                        step: 1.0,
                        background: None,
                        border_color: None,
                        border_width: 0.0,
                        corner_radius: 0.0,
                        material: None,
                        font_family: FontFamily::System,
                        order: self.order,
                    };
                    for p in props {
                        apply_prop(&mut w, p);
                    }
                    self.widgets.insert(id, w);
                    created.push(id);
                }
                Mutation::SetProp { id, prop } => {
                    let w = self
                        .widgets
                        .get_mut(&id)
                        .unwrap_or_else(|| panic!("SetProp for unknown widget {id}"));
                    apply_prop(w, prop);
                }
                Mutation::SetFrame { id, frame } => {
                    let w = self
                        .widgets
                        .get_mut(&id)
                        .unwrap_or_else(|| panic!("SetFrame for unknown widget {id}"));
                    w.frame = frame;
                    w.has_frame = true;
                }
                Mutation::SetScrollContentSize { id, width, height } => {
                    let w = self
                        .widgets
                        .get_mut(&id)
                        .unwrap_or_else(|| panic!("SetScrollContentSize for unknown widget {id}"));
                    assert_eq!(w.kind, WidgetKind::Scroll);
                    w.scroll_content = Some((width, height));
                }
                Mutation::Destroy { id } => {
                    // Leaf-first contract: nothing may still live inside it.
                    let inside: Vec<WidgetId> = self
                        .widgets
                        .iter()
                        .filter(|(_, w)| matches!(w.parent, NativeParent::ScrollContent(p) | NativeParent::SurfaceContent(p) if p == id))
                        .map(|(id, _)| *id)
                        .collect();
                    assert!(
                        inside.is_empty(),
                        "Destroy {id} while children {inside:?} still exist"
                    );
                    assert!(
                        self.widgets.remove(&id).is_some(),
                        "Destroy for unknown widget {id}"
                    );
                }
                Mutation::CloseWindow { window } => {
                    self.windows
                        .get_mut(&window)
                        .unwrap_or_else(|| panic!("CloseWindow for unknown {window:?}"))
                        .open = false;
                }
                Mutation::Quit => {
                    self.quit = true;
                }
                Mutation::SetWindowAppearance { window, appearance } => {
                    let effective = match appearance {
                        WindowAppearance::Dark => Appearance::Dark,
                        WindowAppearance::Light => Appearance::Light,
                        WindowAppearance::System => self.system_appearance,
                        #[allow(unreachable_patterns)]
                        other => unreferenced_variant("WindowAppearance", &other),
                    };
                    let fake = self.windows.get_mut(&window).expect("unknown window");
                    fake.appearance = appearance;
                    if fake.effective_appearance != effective {
                        fake.effective_appearance = effective;
                        appearance_reports.push((window, effective));
                    }
                }
                Mutation::StartTimer { id, ms } => {
                    self.timers.insert(id, (ms, 0));
                }
                Mutation::StopTimer { id } => {
                    self.timers.remove(&id);
                }
                Mutation::ShowFileDialog {
                    id,
                    window,
                    kind,
                    options,
                } => {
                    self.file_dialogs.insert(
                        id,
                        PendingFileDialog {
                            window,
                            kind,
                            options,
                        },
                    );
                }
                #[allow(unreachable_patterns)]
                other => unreferenced_variant("Mutation", &other),
            }
        }
        // Contract: every Create is followed by a SetFrame in the same batch.
        for id in created {
            if let Some(w) = self.widgets.get(&id) {
                assert!(
                    w.has_frame,
                    "widget {id} created without a SetFrame in the same batch"
                );
            }
        }
        // A native backend may observe the effective appearance synchronously
        // while applying this mutation. Report only after the full batch.
        for (window, appearance) in appearance_reports {
            let batch = self
                .core
                .handle_event(Event::WindowAppearanceChanged { window, appearance });
            self.apply(batch);
        }
    }

    fn event(&mut self, event: Event) {
        let batch = self.core.handle_event(event);
        self.apply(batch);
    }

    /// Complete a pending native file-dialog request in a headless test.
    pub fn complete_file_dialog(&mut self, id: u64, path: Option<PathBuf>) {
        self.file_dialogs
            .remove(&id)
            .unwrap_or_else(|| panic!("unknown file dialog {id}"));
        self.event(Event::FileDialogCompleted { id, path });
    }

    // ---- queries -------------------------------------------------------

    /// Find a widget by its visible text (labels, buttons, checkboxes).
    pub fn find_by_text(&self, text: &str) -> Option<WidgetId> {
        let mut hits: Vec<(&WidgetId, &FakeWidget)> = self
            .widgets
            .iter()
            .filter(|(_, w)| w.text == text)
            .collect();
        hits.sort_by_key(|(_, w)| w.order);
        hits.first().map(|(id, _)| **id)
    }

    pub fn has_text(&self, text: &str) -> bool {
        self.find_by_text(text).is_some()
    }

    /// All widget texts, in creation order. Handy for list assertions.
    pub fn texts(&self) -> Vec<String> {
        let mut all: Vec<&FakeWidget> = self.widgets.values().collect();
        all.sort_by_key(|w| w.order);
        all.iter()
            .filter(|w| !w.text.is_empty())
            .map(|w| w.text.clone())
            .collect()
    }

    pub fn widget(&self, id: WidgetId) -> &FakeWidget {
        &self.widgets[&id]
    }

    /// The single widget of `kind`; panics if zero or several exist.
    pub fn only(&self, kind: WidgetKind) -> WidgetId {
        let mut hits: Vec<WidgetId> = self
            .widgets
            .iter()
            .filter(|(_, w)| w.kind == kind)
            .map(|(id, _)| *id)
            .collect();
        assert_eq!(hits.len(), 1, "expected exactly one {kind:?}");
        hits.pop().unwrap()
    }

    pub fn is_quit(&self) -> bool {
        self.quit
    }

    // ---- interactions --------------------------------------------------

    /// Click the button with the given label.
    pub fn click(&mut self, label: &str) {
        let id = self
            .find_by_text(label)
            .unwrap_or_else(|| panic!("no widget with text {label:?}"));
        assert_eq!(self.widgets[&id].kind, WidgetKind::Button);
        self.event(Event::Clicked { id });
    }

    pub fn click_id(&mut self, id: WidgetId) {
        self.event(Event::Clicked { id });
    }

    /// Simulate the user replacing a text input's or text area's contents.
    pub fn type_text(&mut self, id: WidgetId, text: &str) {
        let w = self.widgets.get_mut(&id).expect("unknown input");
        assert!(
            matches!(
                w.kind,
                WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::TextArea
            ),
            "type_text on a {:?}",
            w.kind
        );
        w.text = text.to_string();
        self.event(Event::TextChanged {
            id,
            text: text.to_string(),
        });
    }

    pub fn submit(&mut self, id: WidgetId) {
        self.event(Event::Submitted { id });
    }

    /// Toggle the checkbox with the given label.
    pub fn toggle(&mut self, label: &str) {
        let id = self
            .find_by_text(label)
            .unwrap_or_else(|| panic!("no widget with text {label:?}"));
        let w = self.widgets.get_mut(&id).expect("unknown checkbox");
        assert_eq!(w.kind, WidgetKind::Checkbox);
        w.checked = !w.checked;
        let value = w.checked;
        self.event(Event::Toggled { id, value });
    }

    pub fn set_slider(&mut self, id: WidgetId, value: f64) {
        let w = self.widgets.get_mut(&id).expect("unknown slider");
        assert_eq!(w.kind, WidgetKind::Slider);
        w.value = value;
        self.event(Event::ValueChanged { id, value });
    }

    /// Simulate the user picking an option in a select or radio group.
    pub fn select(&mut self, id: WidgetId, index: usize) {
        let w = self.widgets.get_mut(&id).expect("unknown select");
        assert!(
            matches!(w.kind, WidgetKind::Select | WidgetKind::RadioGroup),
            "select on a {:?}",
            w.kind
        );
        assert!(
            index < w.items.len(),
            "select index {index} out of range ({} items)",
            w.items.len()
        );
        w.selected = index;
        self.event(Event::SelectionChanged { id, index });
    }

    /// Simulate the user flipping a switch to its opposite state.
    pub fn flip(&mut self, id: WidgetId) {
        let w = self.widgets.get_mut(&id).expect("unknown switch");
        assert_eq!(w.kind, WidgetKind::Switch);
        w.checked = !w.checked;
        let value = w.checked;
        self.event(Event::Toggled { id, value });
    }

    /// Simulate an arrow click on a number input: one step up or down,
    /// clamped to the range. Nothing changes — and nothing is emitted —
    /// when the value is already at the bound.
    pub fn spin(&mut self, id: WidgetId, up: bool) {
        let w = self.widgets.get_mut(&id).expect("unknown number input");
        assert_eq!(w.kind, WidgetKind::NumberInput);
        let delta = if up { w.step } else { -w.step };
        let value = (w.value + delta).clamp(w.min, w.max);
        if value == w.value {
            return;
        }
        w.value = value;
        self.event(Event::ValueChanged { id, value });
    }

    /// Simulate the user typing a number and committing it (Enter or focus
    /// loss): parseable input is clamped to the range and emitted.
    pub fn commit_number(&mut self, id: WidgetId, value: f64) {
        let w = self.widgets.get_mut(&id).expect("unknown number input");
        assert_eq!(w.kind, WidgetKind::NumberInput);
        let value = value.clamp(w.min, w.max);
        w.value = value;
        self.event(Event::ValueChanged { id, value });
    }

    pub fn resize(&mut self, window: WindowId, width: f32, height: f32) {
        if let Some(w) = self.windows.get_mut(&window) {
            w.width = width;
            w.height = height;
        }
        self.event(Event::WindowResized {
            window,
            width,
            height,
        });
    }

    pub fn request_close(&mut self, window: WindowId) {
        self.event(Event::WindowCloseRequested { window });
    }

    pub fn hover(&mut self, id: WidgetId, hovered: bool) {
        self.event(Event::HoverChanged { id, hovered });
    }
    pub fn set_appearance(&mut self, value: Appearance) {
        self.system_appearance = value;
        let windows = self.windows.keys().copied().collect::<Vec<_>>();
        for window in windows {
            if self.windows[&window].appearance == WindowAppearance::System {
                let fake = self.windows.get_mut(&window).expect("known window");
                if fake.effective_appearance != value {
                    fake.effective_appearance = value;
                    self.event(Event::WindowAppearanceChanged {
                        window,
                        appearance: value,
                    });
                }
            }
        }
    }
    /// Advance the deterministic clock; simultaneous timers fire by ascending id.
    pub fn advance_timers(&mut self, elapsed_ms: u64) {
        let mut due = Vec::new();
        for (&id, (period, elapsed)) in &mut self.timers {
            *elapsed += elapsed_ms;
            let count = *elapsed / *period;
            *elapsed %= *period;
            due.extend(std::iter::repeat_n(id, count as usize));
        }
        due.sort_unstable();
        for id in due {
            if self.timers.contains_key(&id) {
                self.event(Event::Tick { id });
            }
        }
    }
}

fn apply_prop(w: &mut FakeWidget, prop: Prop) {
    match prop {
        Prop::Text(t) => {
            // Controlled-input contract: equal text must not disturb state.
            // The fake tracks it plainly; native backends guard the caret.
            w.text = t;
        }
        Prop::Placeholder(p) => w.placeholder = p,
        Prop::Checked(c) => w.checked = c,
        // NumberInput values are range-clamped on application (reference
        // behavior; native spin controls do the same). Sliders and progress
        // bars record as-is. Neither ever emits.
        Prop::Value(v) => {
            w.value = if w.kind == WidgetKind::NumberInput {
                v.clamp(w.min, w.max)
            } else {
                v
            };
        }
        Prop::Range { min, max } => {
            w.min = min;
            w.max = max;
            if w.kind == WidgetKind::NumberInput {
                w.value = w.value.clamp(min, max);
            }
        }
        Prop::Enabled(e) => w.enabled = e,
        Prop::FontSize(s) => w.font_size = Some(s),
        Prop::Bold(b) => w.bold = b,
        // The contract assigns TextColor to labels; other kinds ignore it.
        Prop::TextColor(color) if w.kind == WidgetKind::Label => {
            w.text_color = color.map(|c| c.placeholder_rgba());
        }
        Prop::TextColor(_) => {}
        Prop::Wrap(wr) => w.wrap = wr,
        Prop::Align(a) => w.align = a,
        Prop::Source(s) => {
            w.source = s;
            w.symbol = None;
        }
        Prop::Symbol(s) => {
            w.source.clear();
            w.symbol = Some(s);
        }
        // Headless resolves system colours through the static placeholder
        // table, so assertions compare concrete sRGB values.
        Prop::ImageTint(color) => w.image_tint = Some(color.placeholder_rgba()),
        Prop::Fit(f) => w.fit = f,
        Prop::Indeterminate(i) => w.indeterminate = i,
        // Reference implementation of the Select/RadioGroup clamping
        // contract: keep the selection when still in range, clamp otherwise,
        // emit nothing.
        Prop::Items(items) => {
            w.items = items;
            w.selected = w.selected.min(w.items.len().saturating_sub(1));
        }
        Prop::Selected(i) => {
            w.selected = i.min(w.items.len().saturating_sub(1));
        }
        Prop::Step(s) => w.step = s,
        Prop::Background(v) => w.background = Some(v.placeholder_rgba()),
        Prop::BorderColor(v) => w.border_color = Some(v.placeholder_rgba()),
        Prop::BorderWidth(v) => w.border_width = v,
        Prop::CornerRadius(v) => w.corner_radius = v,
        Prop::Material(v) => w.material = v,
        Prop::FontFamily(v) => w.font_family = v,
        // Native resource hints only; headless interaction helpers dispatch
        // through the core's registered handlers directly.
        Prop::Clickable(_) | Prop::Hoverable(_) => {}
        #[allow(unreachable_patterns)]
        other => unreferenced_variant("Prop", &other),
    }
}

/// The headless backend is the protocol's reference implementation: every
/// variant needs reference behaviour here before anything emits it. The
/// wildcard arms that call this are unreachable today; they keep core
/// compiling when a variant is added, and fail loudly in any test that
/// emits the variant before headless handles it.
fn unreferenced_variant(category: &str, value: &dyn std::fmt::Debug) -> ! {
    panic!(
        "headless backend has no reference behaviour for {category} {value:?}; \
         add it to headless.rs before emitting this variant"
    )
}

/// Backend that builds the UI and immediately quits. For smoke-testing app
/// startup (including TypeScript apps) on any platform, CI included.
pub struct HeadlessBackend;

impl Backend for HeadlessBackend {
    fn run(self, core: UiCore) -> Result<(), AluError> {
        core.set_measurer(HeuristicMeasurer);
        let batch = core.init();
        // Reuse the validating applier so contract violations fail even in
        // smoke mode.
        let mut ui = HeadlessUi {
            core,
            widgets: HashMap::new(),
            windows: HashMap::new(),
            order: 0,
            quit: false,
            timers: HashMap::new(),
            file_dialogs: HashMap::new(),
            system_appearance: Appearance::Light,
        };
        ui.apply(batch);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{ColorValue, SystemColor};

    fn only_widget(kind: WidgetKind, view: fn() -> crate::view::View) -> FakeWidget {
        let ui = HeadlessUi::new(App::new().window(crate::app::Window::new("t", view)));
        let id = ui.only(kind);
        let mut widgets = ui.widgets;
        widgets.remove(&id).expect("widget exists")
    }

    fn surface() -> FakeWidget {
        only_widget(WidgetKind::Surface, || crate::view::Surface::new().into())
    }

    fn label() -> FakeWidget {
        only_widget(WidgetKind::Label, || crate::view::Text::new("a").into())
    }

    #[test]
    fn colour_props_resolve_system_colours_through_the_placeholder_table() {
        let mut w = surface();
        apply_prop(&mut w, Prop::Background(SystemColor::Accent.into()));
        apply_prop(
            &mut w,
            Prop::BorderColor(ColorValue::Rgba(Rgba::rgb(1, 2, 3))),
        );
        apply_prop(&mut w, Prop::ImageTint(SystemColor::Label.into()));
        assert_eq!(w.background, Some(SystemColor::Accent.placeholder_rgba()));
        assert_eq!(w.border_color, Some(Rgba::rgb(1, 2, 3)));
        assert_eq!(w.image_tint, Some(SystemColor::Label.placeholder_rgba()));
    }

    #[test]
    fn text_colour_records_the_effective_colour_and_resets_to_default() {
        let mut w = label();
        assert_eq!(w.text_color, None);
        apply_prop(&mut w, Prop::TextColor(Some(Rgba::rgb(9, 8, 7).into())));
        assert_eq!(w.text_color, Some(Rgba::rgb(9, 8, 7)));
        apply_prop(
            &mut w,
            Prop::TextColor(Some(SystemColor::SecondaryLabel.into())),
        );
        assert_eq!(
            w.text_color,
            Some(SystemColor::SecondaryLabel.placeholder_rgba())
        );
        apply_prop(&mut w, Prop::TextColor(None));
        assert_eq!(w.text_color, None, "None restores the platform default");

        // TextColor applies to labels only; a surface ignores it.
        let mut s = surface();
        apply_prop(&mut s, Prop::TextColor(Some(Rgba::rgb(9, 8, 7).into())));
        assert_eq!(s.text_color, None);
    }
}
