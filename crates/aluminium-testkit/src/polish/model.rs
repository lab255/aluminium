//! The model the polish assertions read: a view mounted on a [`UiCore`]
//! under a [`Preset`], reduced to window-relative frames, text and tags.

use super::{align_offset, measure, window_name, Preset, Tag};
use aluminium_core::headless::headless_capabilities;
use aluminium_core::metrics::{ControlMetrics, DefaultMetrics, PlatformMetrics};
use aluminium_core::theme::{ColorToken, LayoutMetrics, Platform, Theme};
use aluminium_core::{
    App, Appearance, ButtonRole, ColorValue, ControlSize, Event, HeuristicMeasurer, Mutation,
    NativeParent, Prop, Rect, Rgba, Size, SystemColor, TextAlign, TextStyle, Truncation, UiCore,
    View, WidgetId, WidgetKind, Window, WindowAppearance, WindowBackground, WindowId,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Control sizes for a [`Preset`]: stand-ins until the backends report
/// measured metrics (their Phase D).
///
/// macOS is the core's [`DefaultMetrics`] (AppKit's regular sizes, what the
/// headless backend and the AppKit backend use today). Windows and GNOME
/// take the same widths but their platforms' control heights: 32 for
/// Fluent (WinUI 3's standard control height) and 34 for Adwaita (its
/// button and entry height), for push buttons, selects, text fields, check
/// box and radio rows, switches and sliders. `text_scale` multiplies the
/// body font, which is how the 200% text check is laid out (the core does
/// not scale fonts with `Environment::text_scale` yet).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PresetMetrics {
    pub preset: Preset,
    pub text_scale: f32,
}

impl PresetMetrics {
    pub fn new(preset: Preset) -> Self {
        Self {
            preset,
            text_scale: 1.0,
        }
    }

    /// The standard control height, `None` for macOS (keep the defaults).
    fn control_height(&self) -> Option<f32> {
        match self.preset {
            Preset::MacOS => None,
            Preset::Windows => Some(32.0),
            Preset::Gnome => Some(34.0),
        }
    }
}

impl PlatformMetrics for PresetMetrics {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        let base = DefaultMetrics.control_metrics(kind, size);
        let Some(h) = self.control_height() else {
            return base;
        };
        // One line of body text, as the heuristic measures it.
        let line = (13.0f32 * 1.4).ceil();
        match kind {
            WidgetKind::Button | WidgetKind::Select => {
                base.with_chrome(base.chrome.width, h - line)
            }
            WidgetKind::Checkbox | WidgetKind::RadioGroup => {
                base.with_chrome(base.chrome.width, h - line)
            }
            WidgetKind::TextInput
            | WidgetKind::SecureInput
            | WidgetKind::NumberInput
            | WidgetKind::Slider => base
                .with_default_size(base.default_width, Some(h))
                .with_min_size(base.min_size.map_or(0.0, |s| s.width), h),
            WidgetKind::Switch => base
                .with_default_size(Some(40.0), Some(h))
                .with_min_size(40.0, h),
            _ => base,
        }
    }

    fn body_font(&self) -> TextStyle {
        let mut body = DefaultMetrics.body_font();
        body.size *= self.text_scale;
        body
    }

    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        DefaultMetrics.system_color(color, appearance)
    }

    fn platform(&self) -> Platform {
        match self.preset {
            Preset::MacOS => Platform::MacOS,
            Preset::Windows => Platform::Windows,
            Preset::Gnome => Platform::Linux,
        }
    }

    fn layout_metrics(&self) -> LayoutMetrics {
        self.preset.layout_metrics()
    }
}

/// How to mount a view for the polish assertions.
#[derive(Clone, Debug)]
pub struct MountOptions {
    pub preset: Preset,
    /// The window's content size, in points.
    pub size: (f32, f32),
    /// The window's backing scale.
    pub scale: f32,
    /// Multiplies the body font (see [`PresetMetrics`]).
    pub text_scale: f32,
    pub appearance: Appearance,
    /// The theme; `None` for the preset's ([`Preset::theme`]).
    pub theme: Option<Theme>,
}

impl MountOptions {
    pub fn new(preset: Preset, size: (f32, f32)) -> Self {
        Self {
            preset,
            size,
            scale: 1.0,
            text_scale: 1.0,
            appearance: Appearance::Light,
            theme: None,
        }
    }

    pub fn scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    pub fn text_scale(mut self, text_scale: f32) -> Self {
        self.text_scale = text_scale;
        self
    }

    pub fn appearance(mut self, appearance: Appearance) -> Self {
        self.appearance = appearance;
        self
    }

    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = Some(theme);
        self
    }
}

/// Mount `content` in a `size` window under `preset` at 1×, Light.
pub fn mount(preset: Preset, size: (f32, f32), content: impl Fn() -> View + 'static) -> Layout {
    mount_with(MountOptions::new(preset, size), content)
}

/// Mount `content` as `options` say.
pub fn mount_with(options: MountOptions, content: impl Fn() -> View + 'static) -> Layout {
    let theme = options
        .theme
        .clone()
        .unwrap_or_else(|| options.preset.theme());
    let metrics = PresetMetrics {
        preset: options.preset,
        text_scale: options.text_scale,
    };
    let appearance = match options.appearance {
        Appearance::Dark => WindowAppearance::Dark,
        _ => WindowAppearance::Light,
    };
    let (width, height) = options.size;
    let app = App::new().theme(theme.clone()).window(
        Window::new("Polish", content)
            .size(width, height)
            .appearance(appearance),
    );
    let core = UiCore::new(app);
    core.set_measurer(HeuristicMeasurer);
    core.set_metrics(metrics);
    core.set_capabilities(headless_capabilities());
    let mut model = Model::default();
    model.apply(core.init());
    // A backend reports a window's effective appearance once it exists,
    // which is what the core resolves the window's colours with (until
    // then, light). Without it a dark mount pairs light fills and text
    // colours with the dark defaults.
    if options.appearance == Appearance::Dark {
        let windows: Vec<WindowId> = model.windows.keys().copied().collect();
        for window in windows {
            model.apply(core.handle_event(Event::WindowAppearanceChanged {
                window,
                appearance: Appearance::Dark,
            }));
        }
    }
    if options.scale != 1.0 {
        let windows: Vec<WindowId> = model.windows.keys().copied().collect();
        for window in windows {
            model.windows.get_mut(&window).expect("window").scale = options.scale;
            model.apply(core.handle_event(Event::WindowScaleChanged {
                window,
                scale: options.scale,
            }));
        }
    }
    let mut layout = model.layout(options, theme, metrics);
    // The same view at other window sizes, so a gap can be told flexible
    // (it follows the window) from fixed. Odd deltas, larger and smaller,
    // so a clamped column and a growing one both move.
    let windows: Vec<WindowId> = model.windows.keys().copied().collect();
    for (dw, dh) in RESIZES {
        for window in &windows {
            model.apply(core.handle_event(Event::WindowResized {
                window: *window,
                width: (width + dw).max(1.0),
                height: (height + dh).max(1.0),
            }));
        }
        layout.resized.push(
            model
                .order
                .iter()
                .filter(|id| model.window_of(model.widgets[id].parent).is_some())
                .map(|id| (*id, model.absolute(*id).0))
                .collect(),
        );
    }
    layout
}

/// The window size changes [`Layout::resized`] holds frames for.
const RESIZES: [(f32, f32); 2] = [(61.0, 47.0), (-37.0, -29.0)];

#[derive(Default)]
struct Model {
    windows: BTreeMap<WindowId, WindowLayout>,
    widgets: HashMap<WidgetId, Widget>,
    order: Vec<WidgetId>,
}

struct Widget {
    kind: WidgetKind,
    parent: NativeParent,
    frame: Rect,
    props: Vec<Prop>,
    /// A scroll view's scrollable content size.
    content_size: Option<(f32, f32)>,
}

impl Model {
    fn apply(&mut self, batch: Vec<Mutation>) {
        for mutation in batch {
            match mutation {
                Mutation::CreateWindow {
                    window,
                    width,
                    height,
                    background,
                    ..
                } => {
                    self.windows.insert(
                        window,
                        WindowLayout {
                            id: window,
                            width,
                            height,
                            scale: 1.0,
                            background,
                        },
                    );
                }
                Mutation::Create {
                    id,
                    kind,
                    parent,
                    props,
                    ..
                } => {
                    self.order.push(id);
                    self.widgets.insert(
                        id,
                        Widget {
                            kind,
                            parent,
                            frame: Rect::default(),
                            props,
                            content_size: None,
                        },
                    );
                }
                Mutation::SetProp { id, prop } => {
                    if let Some(w) = self.widgets.get_mut(&id) {
                        w.props.push(prop);
                    }
                }
                Mutation::SetFrame { id, frame } => {
                    if let Some(w) = self.widgets.get_mut(&id) {
                        w.frame = frame;
                    }
                }
                Mutation::SetScrollContentSize { id, width, height } => {
                    if let Some(w) = self.widgets.get_mut(&id) {
                        w.content_size = Some((width, height));
                    }
                }
                Mutation::Destroy { id } => {
                    self.widgets.remove(&id);
                    self.order.retain(|w| *w != id);
                }
                Mutation::CloseWindow { window } => {
                    self.windows.remove(&window);
                }
                _ => {}
            }
        }
    }

    fn window_of(&self, mut parent: NativeParent) -> Option<WindowId> {
        loop {
            match parent {
                NativeParent::Window(w) => return Some(w),
                NativeParent::ScrollContent(p) | NativeParent::SurfaceContent(p) => {
                    parent = self.widgets.get(&p)?.parent;
                }
                _ => return None,
            }
        }
    }

    /// The frame in window coordinates, and whether the widget or an
    /// ancestor is hidden.
    fn absolute(&self, id: WidgetId) -> (Rect, bool) {
        let w = &self.widgets[&id];
        let mut frame = w.frame;
        let mut hidden = last_bool(&w.props, |p| match p {
            Prop::Hidden(h) => Some(*h),
            _ => None,
        });
        let mut parent = w.parent;
        while let NativeParent::ScrollContent(p) | NativeParent::SurfaceContent(p) = parent {
            let Some(pw) = self.widgets.get(&p) else {
                break;
            };
            frame.x += pw.frame.x;
            frame.y += pw.frame.y;
            hidden |= last_bool(&pw.props, |p| match p {
                Prop::Hidden(h) => Some(*h),
                _ => None,
            });
            parent = pw.parent;
        }
        (frame, hidden)
    }

    fn layout(&self, options: MountOptions, theme: Theme, metrics: PresetMetrics) -> Layout {
        let mut nodes = Vec::new();
        let mut index_of = HashMap::new();
        for id in &self.order {
            let w = &self.widgets[id];
            let Some(window) = self.window_of(w.parent) else {
                continue;
            };
            let (frame, hidden) = self.absolute(*id);
            let mut node = Node {
                index: nodes.len(),
                id: *id,
                window,
                parent: w.parent,
                top_level: matches!(w.parent, NativeParent::Window(_)),
                kind: w.kind,
                frame,
                text: String::new(),
                font: metrics.body_font(),
                wrap: false,
                align: TextAlign::Start,
                truncates: false,
                tags: Vec::new(),
                button_role: ButtonRole::Normal,
                enabled: true,
                visible: !hidden,
                interactive: false,
                text_color: None,
                background: None,
                control_size: ControlSize::Regular,
                metrics: ControlMetrics::default(),
                clickable: false,
                focusable: false,
                content_size: w.content_size,
            };
            for prop in &w.props {
                node.apply(prop);
            }
            node.metrics = metrics.control_metrics(node.kind, node.control_size);
            node.interactive = node.clickable
                || node.focusable
                || matches!(
                    node.kind,
                    WidgetKind::Button
                        | WidgetKind::TextInput
                        | WidgetKind::SecureInput
                        | WidgetKind::TextArea
                        | WidgetKind::Checkbox
                        | WidgetKind::Slider
                        | WidgetKind::Select
                        | WidgetKind::Switch
                        | WidgetKind::RadioGroup
                        | WidgetKind::NumberInput
                );
            index_of.insert(*id, node.index);
            nodes.push(node);
        }
        Layout {
            preset: options.preset,
            theme,
            metrics,
            appearance: options.appearance,
            windows: self.windows.values().cloned().collect(),
            nodes,
            index_of,
            resized: Vec::new(),
        }
    }
}

fn last_bool(props: &[Prop], f: impl Fn(&Prop) -> Option<bool>) -> bool {
    props.iter().rev().find_map(f).unwrap_or(false)
}

/// A window of a [`Layout`].
#[derive(Clone, PartialEq, Debug)]
pub struct WindowLayout {
    pub id: WindowId,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub background: WindowBackground,
}

/// One native widget of a [`Layout`].
#[derive(Clone, PartialEq, Debug)]
pub struct Node {
    /// Position in [`Layout::nodes`] (creation order).
    pub index: usize,
    pub id: WidgetId,
    pub window: WindowId,
    pub parent: NativeParent,
    /// Placed directly in its window (not in a surface or scroll view).
    pub top_level: bool,
    pub kind: WidgetKind,
    /// The frame in window coordinates (scroll views at the top).
    pub frame: Rect,
    pub text: String,
    /// The font the core measured with.
    pub font: TextStyle,
    pub wrap: bool,
    pub align: TextAlign,
    /// The app asked for truncation, so clipped text is intended.
    pub truncates: bool,
    pub tags: Vec<Tag>,
    pub button_role: ButtonRole,
    pub enabled: bool,
    /// Neither it nor a native ancestor is hidden.
    pub visible: bool,
    pub interactive: bool,
    pub text_color: Option<ColorValue>,
    pub background: Option<ColorValue>,
    pub control_size: ControlSize,
    /// The preset's metrics for the kind.
    pub metrics: ControlMetrics,
    /// A scroll view's scrollable content size, as the core set it.
    pub content_size: Option<(f32, f32)>,
    clickable: bool,
    focusable: bool,
}

impl Node {
    fn apply(&mut self, prop: &Prop) {
        match prop {
            Prop::Text(t) => self.text = t.clone(),
            Prop::FontSize(s) => self.font.size = *s,
            Prop::Bold(b) => self.font = self.font.clone().bold(*b),
            Prop::FontWeight(w) => self.font.weight = *w,
            Prop::FontFamily(f) => self.font.family = *f,
            Prop::Wrap(w) => self.wrap = *w,
            Prop::Align(a) => self.align = *a,
            Prop::Truncation(t) => self.truncates = *t != Truncation::None,
            Prop::AccessibilityIdentifier(id) => self.tags = Tag::parse_all(id),
            Prop::ButtonRole(r) => self.button_role = *r,
            Prop::Enabled(e) => self.enabled = *e,
            Prop::TextColor(c) => self.text_color = *c,
            Prop::Background(c) => self.background = Some(*c),
            Prop::ControlSize(s) => self.control_size = *s,
            Prop::Clickable(c) => self.clickable = *c,
            Prop::Focusable(f) => self.focusable = *f,
            _ => {}
        }
    }

    /// Kinds whose frame is sized from one text: labels, buttons, check
    /// boxes.
    pub fn has_text(&self) -> bool {
        matches!(
            self.kind,
            WidgetKind::Label | WidgetKind::Button | WidgetKind::Checkbox
        ) && !self.text.is_empty()
    }

    /// The room the frame leaves for text: the frame less the chrome.
    pub fn text_room(&self) -> (f32, f32) {
        let chrome = self.metrics.chrome;
        (
            (self.frame.width - chrome.width).max(0.0),
            (self.frame.height - chrome.height).max(0.0),
        )
    }

    /// The text measured as the core measures it.
    pub fn measure(&self, max_width: Option<f32>) -> Size {
        measure(&self.text, &self.font, max_width)
    }

    /// Where the text is drawn: measured at the room the frame leaves,
    /// placed by its alignment (labels) or centred (buttons), in window
    /// coordinates. For a widget without text, its frame.
    pub fn text_box(&self) -> Rect {
        if !self.has_text() {
            return self.frame;
        }
        let (room_w, room_h) = self.text_room();
        let size = self.measure(if self.wrap { Some(room_w) } else { None });
        let width = size.width.min(room_w);
        let align = match self.kind {
            WidgetKind::Button => TextAlign::Center,
            WidgetKind::Label => self.align,
            _ => TextAlign::Start,
        };
        let chrome = self.metrics.chrome;
        let x = self.frame.x + chrome.width / 2.0 + align_offset(align, room_w, width);
        let y = self.frame.y + (chrome.height + (room_h - size.height).max(0.0)) / 2.0;
        Rect::new(x, y, width, size.height.min(room_h))
    }

    /// The visible edge of the control: its frame less the kind's
    /// alignment insets.
    pub fn alignment_rect(&self) -> Rect {
        let i = self.metrics.alignment_insets;
        Rect::new(
            self.frame.x + i.left,
            self.frame.y + i.top,
            self.frame.width - i.left - i.right,
            self.frame.height - i.top - i.bottom,
        )
    }

    pub fn has_tag(&self, name: &str, group: &str) -> bool {
        self.tags.iter().any(|t| t.name == name && t.group == group)
    }
}

/// A mounted view, as the polish assertions read it.
#[derive(Clone, Debug)]
pub struct Layout {
    pub preset: Preset,
    pub theme: Theme,
    pub metrics: PresetMetrics,
    pub appearance: Appearance,
    pub windows: Vec<WindowLayout>,
    /// Every native widget in an open window, in creation order.
    pub nodes: Vec<Node>,
    index_of: HashMap<WidgetId, usize>,
    /// Every widget's frame (window coordinates) after resizing the window
    /// by each of a few deltas, for [`Layout::follows_the_window`]. Empty
    /// for a layout not built by [`mount_with`].
    pub resized: Vec<HashMap<WidgetId, Rect>>,
}

impl Layout {
    /// Whether the gap between the nodes `before` (indices) and `after`
    /// along an axis changes when the window is resized: flexible space
    /// (a spacer, a justified stack, a growing sibling) rather than a fixed
    /// gap. `span` reads a frame's extent on the axis. True when there are
    /// no resized frames to compare, or a node is gone from them.
    pub fn follows_the_window(
        &self,
        before: &[usize],
        after: &[usize],
        span: impl Fn(&Rect) -> (f32, f32),
    ) -> bool {
        let gap = |frame: &dyn Fn(usize) -> Option<Rect>| -> Option<f32> {
            let end = before
                .iter()
                .map(|i| frame(*i).map(|r| span(&r).1))
                .try_fold(f32::MIN, |m, e| e.map(|e| m.max(e)))?;
            let start = after
                .iter()
                .map(|i| frame(*i).map(|r| span(&r).0))
                .try_fold(f32::MAX, |m, s| s.map(|s| m.min(s)))?;
            Some(start - end)
        };
        let Some(here) = gap(&|i| Some(self.nodes[i].frame)) else {
            return true;
        };
        self.resized.is_empty()
            || self.resized.iter().any(|frames| {
                gap(&|i| frames.get(&self.nodes[i].id).copied())
                    .is_none_or(|there| (there - here).abs() > 0.01)
            })
    }

    pub fn node(&self, index: usize) -> &Node {
        &self.nodes[index]
    }

    pub fn by_id(&self, id: WidgetId) -> Option<&Node> {
        self.index_of.get(&id).map(|i| &self.nodes[*i])
    }

    pub fn by_test_id(&self, test_id: &str) -> Option<&Node> {
        let tags = Tag::parse_all(test_id);
        self.nodes
            .iter()
            .find(|n| n.tags == tags && !tags.is_empty())
    }

    pub fn window(&self, id: WindowId) -> Option<&WindowLayout> {
        self.windows.iter().find(|w| w.id == id)
    }

    /// The visible nodes `keep` accepts, grouped by native parent.
    pub fn sibling_groups(&self, keep: impl Fn(&Node) -> bool) -> Vec<Vec<&Node>> {
        let mut groups: Vec<(NativeParent, Vec<&Node>)> = Vec::new();
        for node in self.nodes.iter().filter(|n| n.visible && keep(n)) {
            match groups.iter_mut().find(|(p, _)| *p == node.parent) {
                Some((_, members)) => members.push(node),
                None => groups.push((node.parent, vec![node])),
            }
        }
        groups.into_iter().map(|(_, m)| m).collect()
    }

    /// The groups of every tag whose name starts with `prefix`, sorted.
    pub fn groups_of(&self, prefix: &str) -> Vec<String> {
        let set: BTreeSet<String> = self
            .nodes
            .iter()
            .flat_map(|n| n.tags.iter())
            .filter(|t| t.name.starts_with(prefix))
            .map(|t| t.group.clone())
            .collect();
        set.into_iter().collect()
    }

    /// The visible nodes tagged `name` in `group`, in creation order.
    pub fn tagged(&self, name: &str, group: &str) -> Vec<&Node> {
        self.nodes
            .iter()
            .filter(|n| n.visible && n.has_tag(name, group))
            .collect()
    }

    /// `Label #4 "Name" [x,y wxh]`, for messages.
    pub fn describe(&self, node: &Node) -> String {
        let text = if node.text.is_empty() {
            String::new()
        } else {
            format!(" {:?}", node.text)
        };
        format!(
            "{:?} {}{text} [{}] in {}",
            node.kind,
            node.id,
            crate::tree::frame(node.frame),
            window_name(node.window)
        )
    }

    pub fn describe_all(&self, indices: &[usize]) -> String {
        let all: Vec<String> = indices
            .iter()
            .map(|i| self.describe(&self.nodes[*i]))
            .collect();
        all.join(" + ")
    }

    /// A colour as an opaque-or-not RGBA value in this layout's appearance.
    pub fn rgba(&self, color: ColorValue) -> Rgba {
        match color {
            ColorValue::Rgba(rgba) => rgba,
            ColorValue::System(system) => self.metrics.system_color(system, self.appearance),
            _ => Rgba::rgb(0, 0, 0),
        }
    }

    /// The colour `token` resolves to under the layout's theme.
    pub fn token(&self, token: ColorToken) -> Rgba {
        self.rgba(self.theme.resolve(token, self.appearance))
    }

    /// A node's text colour: its own, else the theme's label colour.
    pub fn text_color(&self, node: &Node) -> Rgba {
        node.text_color
            .map(|c| self.rgba(c))
            .unwrap_or_else(|| self.token(ColorToken::Label))
    }

    /// What is painted behind a node: the nearest enclosing surface's
    /// background composited over what is behind it, ending at the
    /// window's background (its solid colour, else the theme's window
    /// background).
    pub fn background_behind(&self, node: &Node) -> Rgba {
        let mut layers = Vec::new();
        let mut parent = node.parent;
        while let NativeParent::SurfaceContent(p) | NativeParent::ScrollContent(p) = parent {
            let Some(pn) = self.by_id(p) else { break };
            if let Some(bg) = pn.background {
                layers.push(self.rgba(bg));
            }
            parent = pn.parent;
        }
        let window = self.window(node.window).and_then(|w| match w.background {
            WindowBackground::Solid(c) => Some(self.rgba(c)),
            _ => None,
        });
        let mut color = window.unwrap_or_else(|| self.token(ColorToken::WindowBackground));
        color.a = 255;
        for layer in layers.into_iter().rev() {
            color = super::contrast::over(layer, color);
        }
        color
    }
}
