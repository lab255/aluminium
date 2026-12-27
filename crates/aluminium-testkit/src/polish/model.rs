//! The model the polish assertions read: a view mounted on a [`UiCore`]
//! under a [`Preset`], reduced to window-relative frames, text and tags.

use super::{align_offset, measure, window_name, Command, PlatformReference, Preset, Tag};
use aluminium_core::headless::headless_capabilities;
use aluminium_core::metrics::{ContentPlacement, ControlMetrics, DefaultMetrics, PlatformMetrics};
use aluminium_core::protocol::{
    split_pane_offsets_in, AccessibilityRole, NativeToolbar, PointerMask, SplitPane,
};
use aluminium_core::theme::{ColorToken, LayoutMetrics, Platform, Theme};
use aluminium_core::{
    App, Appearance, ButtonRole, ColorValue, ControlSize, Edges, Event, HeuristicMeasurer, MenuBar,
    Mutation, NativeMenu, NativeParent, Prop, Rect, Rgba, Shortcut, Size, SystemColor, TextAlign,
    TextMeasurer, TextStyle, Toolbar, Truncation, UiCore, View, WidgetId, WidgetKind, Window,
    WindowAppearance, WindowBackground, WindowId,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

/// Control sizes for a [`Preset`].
///
/// macOS is the core's [`DefaultMetrics`] (AppKit's regular sizes, what the
/// headless backend and the AppKit backend use). Windows and GNOME take
/// their platforms' control heights (32 for Fluent, 34 for Adwaita) with
/// the core default's widths, and their backends' visible edges: where the
/// Win32 and GTK backends say a label's text, a check box's indicator or a
/// slider's trough is inside its frame (phase 5b-7; a label's is 0 on
/// Windows and 2 pt on GNOME). `tests/preset_metrics.rs` starts each
/// backend and checks those edges against it. `text_scale` multiplies the
/// body font, which is how the 200% text check is laid out (the core does
/// not scale fonts with `Environment::text_scale` yet).
///
/// With [`Controls::CoreDefault`] they are the core's [`DefaultMetrics`]
/// throughout (control sizes, body font, system colours and the platform
/// it reports), whatever the preset: what a native backend's test driver
/// lays out with when it measures text with the headless heuristic
/// (`native::launch`), so a layout read back from it is modelled with the
/// metrics it was laid out with.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PresetMetrics {
    pub preset: Preset,
    pub text_scale: f32,
    pub controls: Controls,
}

/// Which control metrics a [`PresetMetrics`] reports.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Controls {
    /// The preset platform's own (see [`PresetMetrics`]).
    #[default]
    Preset,
    /// The core's [`DefaultMetrics`], as a native test driver in heuristic
    /// mode uses them.
    CoreDefault,
}

impl PresetMetrics {
    pub fn new(preset: Preset) -> Self {
        Self {
            preset,
            text_scale: 1.0,
            controls: Controls::Preset,
        }
    }
}

/// Left and right alignment insets.
const fn sides(left: f32, right: f32) -> Edges {
    Edges {
        left,
        top: 0.0,
        right,
        bottom: 0.0,
    }
}

/// The platforms' control heights the presets lay out with: Fluent's
/// (WinUI 3's standard control height) and Adwaita's (its button and entry
/// height), for push buttons, selects, text fields, check box and radio
/// rows, switches and sliders, with the core default's widths.
fn heights(kind: WidgetKind, base: ControlMetrics, line: f32, h: f32) -> ControlMetrics {
    match kind {
        WidgetKind::Button | WidgetKind::Select | WidgetKind::Checkbox | WidgetKind::RadioGroup => {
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

/// GNOME: Adwaita's 34 pt, and what the GTK backend measures
/// (`linux/metrics.rs`, regular size; checked by `tests/preset_metrics.rs`).
/// Visible edges: a label's text 2 pt inside its frame
/// (`css::LABEL_PADDING_X`), a check box's and a radio button's indicator
/// 3 pt, a slider's trough 4 pt. Indicator controls at GTK's own sizes, not
/// button height (phase 5c; `polish::hit_targets` holds them to WCAG
/// 2.5.8): a 26 pt check row, a 35 pt radio row, a 46 × 26 switch. Chrome
/// widths as GTK draws them: a check or radio row 30 (indicator and
/// spacing), a drop-down 42 (its arrow), a text field 18, a spin button 106
/// (its − and + buttons sit inline).
fn gnome(kind: WidgetKind, base: ControlMetrics, line: f32) -> ControlMetrics {
    let sized = heights(kind, base, line, 34.0);
    let chrome_width = |m: ControlMetrics, w: f32| m.with_chrome(w, m.chrome.height);
    match kind {
        WidgetKind::Label => sized
            .with_chrome(4.0, 0.0)
            .with_alignment_insets(sides(2.0, 2.0)),
        WidgetKind::Checkbox => chrome_width(heights(kind, base, line, 26.0), 30.0)
            .with_alignment_insets(sides(3.0, 3.0)),
        WidgetKind::RadioGroup => chrome_width(heights(kind, base, line, 35.0), 30.0)
            .with_alignment_insets(sides(3.0, 3.0)),
        WidgetKind::Switch => base
            .with_default_size(Some(46.0), Some(26.0))
            .with_min_size(46.0, 26.0),
        WidgetKind::Select => chrome_width(sized, 42.0),
        WidgetKind::TextInput | WidgetKind::SecureInput => chrome_width(sized, 18.0),
        WidgetKind::NumberInput => chrome_width(sized, 106.0),
        WidgetKind::Slider => sized.with_alignment_insets(sides(4.0, 4.0)),
        _ => sized,
    }
}

/// Windows: Fluent's 32 pt, and the Win32 backend's edges
/// (`win32/metrics.rs`): a label is a STATIC that draws its text at its
/// frame's edge, with a 2 pt chrome for rounding and no alignment inset.
///
/// Indicator controls at Win32's own sizes (phase 5c): a 22 pt check or
/// radio row with a 19 pt chrome width (the indicator and its gap), a
/// 48 × 26 switch. A drop-down keeps WinUI's 32 pt chrome (its chevron
/// area), as the Win32 select does (phase 5d-1).
fn windows(kind: WidgetKind, base: ControlMetrics, line: f32) -> ControlMetrics {
    let sized = heights(kind, base, line, 32.0);
    match kind {
        WidgetKind::Label => sized
            .with_chrome(2.0, 0.0)
            .with_alignment_insets(sides(0.0, 0.0)),
        WidgetKind::Checkbox | WidgetKind::RadioGroup => {
            let row = heights(kind, base, line, 22.0);
            row.with_chrome(19.0, row.chrome.height)
        }
        WidgetKind::Switch => base
            .with_default_size(Some(48.0), Some(26.0))
            .with_min_size(48.0, 26.0),
        _ => sized,
    }
}

impl PlatformMetrics for PresetMetrics {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        let base = DefaultMetrics.control_metrics(kind, size);
        // One line of body text, as the heuristic measures it.
        let line = (13.0f32 * 1.4).ceil();
        match (self.controls, self.preset) {
            (Controls::CoreDefault, _) | (_, Preset::MacOS) => base,
            (Controls::Preset, Preset::Windows) => windows(kind, base, line),
            (Controls::Preset, Preset::Gnome) => gnome(kind, base, line),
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
        if self.controls == Controls::CoreDefault {
            return DefaultMetrics.platform();
        }
        match self.preset {
            Preset::MacOS => Platform::MacOS,
            Preset::Windows => Platform::Windows,
            Preset::Gnome => Platform::Linux,
        }
    }

    fn layout_metrics(&self) -> LayoutMetrics {
        if self.controls == Controls::CoreDefault {
            return DefaultMetrics.layout_metrics();
        }
        self.preset.layout_metrics()
    }
}

/// How to mount a view for the polish assertions.
#[derive(Clone)]
pub struct MountOptions {
    pub preset: Preset,
    /// The window's content size, in points.
    pub size: (f32, f32),
    /// The window's backing scale.
    pub scale: f32,
    /// Multiplies the body font (see [`PresetMetrics`]).
    pub text_scale: f32,
    pub appearance: Appearance,
    /// The theme; `None` for the preset's ([`Preset::theme`]). Boxed, as
    /// in [`Layout::theme`]: options move through every frame of a mount.
    pub theme: Option<Box<Theme>>,
    /// The control metrics laid out with (see [`PresetMetrics`]).
    pub controls: Controls,
    /// The app's menu bar ([`App::menu_bar`]), for
    /// [`command_reachability`](super::command_reachability).
    pub menu_bar: Option<Rc<dyn Fn() -> MenuBar>>,
    /// The window's toolbar ([`Window::toolbar`]).
    pub toolbar: Option<Rc<dyn Fn() -> Toolbar>>,
    /// The commands the app declares, each of which must be reachable
    /// ([`command_reachability`](super::command_reachability)).
    pub commands: Vec<Command>,
    /// What the platform's own containers produce, for
    /// [`metric_matches_platform`](super::metric_matches_platform); `None`
    /// for the values the preset declares ([`PlatformReference::of`]).
    pub reference: Option<PlatformReference>,
    /// The capabilities the core is told the backend has; `None` for the
    /// headless reference's (every one). A native mount
    /// ([`mount_native`](super::mount_native)) gives the driver's, so the
    /// shadow composes what the backend composes, with the same ids.
    pub capabilities: Option<aluminium_core::Capabilities>,
    /// Applied to the app last ([`MountOptions::app_with`]): what the app
    /// declares beside its window, such as [`App::commands`],
    /// [`App::settings`] and [`App::name`].
    pub app_builder: Option<Rc<dyn Fn(App) -> App>>,
}

impl std::fmt::Debug for MountOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MountOptions")
            .field("preset", &self.preset)
            .field("size", &self.size)
            .field("scale", &self.scale)
            .field("text_scale", &self.text_scale)
            .field("appearance", &self.appearance)
            .field("theme", &self.theme.as_ref().map(|t| t.name.clone()))
            .field("controls", &self.controls)
            .field("menu_bar", &self.menu_bar.is_some())
            .field("toolbar", &self.toolbar.is_some())
            .field("commands", &self.commands)
            .field("reference", &self.reference)
            .field("capabilities", &self.capabilities)
            .field("app_builder", &self.app_builder.is_some())
            .finish()
    }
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
            controls: Controls::Preset,
            menu_bar: None,
            toolbar: None,
            commands: Vec::new(),
            reference: None,
            capabilities: None,
            app_builder: None,
        }
    }

    /// Build the app on: `build` gets the mounted app (its one window,
    /// theme, menu bar) and returns it with what the app declares beside
    /// its window, as the real app's `main` does: its commands, so a
    /// `Button::command` shows the command's title and runs it, its
    /// settings, its name.
    ///
    /// ```no_run
    /// # use aluminium_core::components::shell::{Command, CommandGroup, Commands};
    /// # use aluminium_testkit::polish::{MountOptions, Preset};
    /// let options = MountOptions::new(Preset::MacOS, (480.0, 320.0)).app_with(|app| {
    ///     app.commands(|| {
    ///         Commands::new().command(CommandGroup::File, Command::new("doc.save", "Save"))
    ///     })
    /// });
    /// ```
    pub fn app_with(mut self, build: impl Fn(App) -> App + 'static) -> Self {
        self.app_builder = Some(Rc::new(build));
        self
    }

    /// Mount with the core told the backend has `capabilities`
    /// ([`MountOptions::capabilities`]).
    pub fn capabilities(mut self, capabilities: aluminium_core::Capabilities) -> Self {
        self.capabilities = Some(capabilities);
        self
    }

    pub fn controls(mut self, controls: Controls) -> Self {
        self.controls = controls;
        self
    }

    /// Install a menu bar, as [`App::menu_bar`] does.
    pub fn menu_bar(mut self, build: impl Fn() -> MenuBar + 'static) -> Self {
        self.menu_bar = Some(Rc::new(build));
        self
    }

    /// Give the window a toolbar, as [`Window::toolbar`] does.
    pub fn toolbar(mut self, build: impl Fn() -> Toolbar + 'static) -> Self {
        self.toolbar = Some(Rc::new(build));
        self
    }

    /// Declare the app's commands.
    pub fn commands(mut self, commands: impl IntoIterator<Item = Command>) -> Self {
        self.commands = commands.into_iter().collect();
        self
    }

    /// Compare produced metrics with `reference` instead of the preset's
    /// declared values (a native harness's readback of the platform's own
    /// containers).
    pub fn reference(mut self, reference: PlatformReference) -> Self {
        self.reference = Some(reference);
        self
    }

    /// The theme laid out with: [`MountOptions::theme`], else the
    /// preset's.
    pub fn resolved_theme(&self) -> Theme {
        *self.resolved_theme_boxed()
    }

    /// [`MountOptions::resolved_theme`] on the heap. Out of line, so the
    /// copy is made in a frame that is gone before the mount goes on (a
    /// `Theme` is about 30 KB; wave 6 S1).
    #[inline(never)]
    fn resolved_theme_boxed(&self) -> Box<Theme> {
        match &self.theme {
            Some(theme) => theme.clone(),
            None => Box::new(self.preset.theme()),
        }
    }

    /// The metrics laid out with.
    pub fn metrics(&self) -> PresetMetrics {
        PresetMetrics {
            preset: self.preset,
            text_scale: self.text_scale,
            controls: self.controls,
        }
    }

    /// The app these options mount `content` in: one window of
    /// [`MountOptions::size`] in the options' appearance, with the theme,
    /// menu bar and toolbar. A native harness launches the same app.
    pub fn app(&self, content: impl Fn() -> View + 'static) -> App {
        let appearance = match self.appearance {
            Appearance::Dark => WindowAppearance::Dark,
            _ => WindowAppearance::Light,
        };
        let (width, height) = self.size;
        let mut window = Window::new("Polish", content)
            .size(width, height)
            .appearance(appearance);
        if let Some(toolbar) = self.toolbar.clone() {
            window = window.toolbar(move || toolbar());
        }
        let mut app = App::new().theme(self.resolved_theme()).window(window);
        if let Some(menu_bar) = self.menu_bar.clone() {
            app = app.menu_bar(move || menu_bar());
        }
        match &self.app_builder {
            Some(build) => build(app),
            None => app,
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
        self.theme = Some(Box::new(theme));
        self
    }
}

/// Mount `content` in a `size` window under `preset` at 1×, Light.
pub fn mount(preset: Preset, size: (f32, f32), content: impl Fn() -> View + 'static) -> Layout {
    mount_with(MountOptions::new(preset, size), content)
}

/// Mount `content` as `options` say.
pub fn mount_with(options: MountOptions, content: impl Fn() -> View + 'static) -> Layout {
    let app = options.app(content);
    mount_app(options, app)
}

/// [`mount_with`] for an app already built from `options`
/// ([`MountOptions::app`]) and then adjusted: a native mount's shadow runs
/// the app as the driver does ([`TestDriverExt::shadow_app`], a pinned
/// control tier).
///
/// [`TestDriverExt::shadow_app`]: crate::TestDriverExt::shadow_app
pub fn mount_app(options: MountOptions, app: App) -> Layout {
    let theme = options.resolved_theme_boxed();
    let metrics = options.metrics();
    let (width, height) = options.size;
    let core = UiCore::new(app);
    core.set_measurer(HeuristicMeasurer::for_platform(metrics.platform()));
    // A headless reference: macOS' keyboard whatever the preset's metrics
    // (`command_reachability` relies on it).
    core.set_keyboard_platform(Platform::MacOS);
    core.set_metrics(metrics);
    core.set_capabilities(options.capabilities.unwrap_or_else(headless_capabilities));
    let mut model = Model::default();
    model.apply(core.init());
    // Tags components set with `.polish_tag` (core-only metadata, never in
    // the mutation stream).
    let ids: Vec<WidgetId> = model.order.clone();
    for id in ids {
        if let Some(tag) = core.polish_tag(id) {
            model.polish_tags.insert(id, tag);
        }
        // Where the core gives it presses beside it, likewise.
        if let Some(area) = core.press_area(id) {
            model.press_areas.insert(id, area);
        }
    }
    // Every context menu, as the user would open it: requested, shown,
    // dismissed.
    let with_menus: Vec<WidgetId> = model
        .order
        .iter()
        .copied()
        .filter(|id| {
            last_bool(&model.widgets[id].props, |p| match p {
                Prop::ContextMenu(c) => Some(*c),
                _ => None,
            })
        })
        .collect();
    for id in with_menus {
        model.apply(core.handle_event(Event::ContextMenuRequested { id, x: 0.0, y: 0.0 }));
        if let Some(opening) = model.opening.take() {
            model.apply(core.handle_event(Event::ContextMenuClosed { id, opening }));
        }
    }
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
pub(crate) const RESIZES: [(f32, f32); 2] = [(61.0, 47.0), (-37.0, -29.0)];

#[derive(Default)]
struct Model {
    windows: BTreeMap<WindowId, WindowLayout>,
    widgets: HashMap<WidgetId, Widget>,
    order: Vec<WidgetId>,
    polish_tags: HashMap<WidgetId, &'static str>,
    press_areas: HashMap<WidgetId, WidgetId>,
    menu_bar: Vec<NativeMenu>,
    toolbars: BTreeMap<WindowId, NativeToolbar>,
    context_menus: Vec<(WidgetId, NativeMenu)>,
    /// The context menu opening last shown, until it is closed.
    opening: Option<u64>,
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
                Mutation::SetMenuBar { menus, .. } => {
                    self.menu_bar = menus.unwrap_or_default();
                }
                Mutation::SetToolbar {
                    window, toolbar, ..
                } => match toolbar {
                    Some(toolbar) => {
                        self.toolbars.insert(window, toolbar);
                    }
                    None => {
                        self.toolbars.remove(&window);
                    }
                },
                Mutation::ShowContextMenu {
                    id, menu, opening, ..
                } => {
                    self.context_menus.push((id, menu));
                    self.opening = Some(opening);
                }
                _ => {}
            }
        }
    }

    fn window_of(&self, mut parent: NativeParent) -> Option<WindowId> {
        loop {
            match parent {
                NativeParent::Window(w) => return Some(w),
                NativeParent::ScrollContent(p)
                | NativeParent::SurfaceContent(p)
                | NativeParent::SplitPane { split: p, .. } => {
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
        while let Some(p) = container(parent) {
            let Some(pw) = self.widgets.get(&p) else {
                break;
            };
            if let NativeParent::SplitPane { pane, .. } = parent {
                let panes = last_split_panes(&pw.props);
                let (offset, collapsed) = pane_origin(&panes, pw.frame.width, pane);
                frame.x += offset;
                hidden |= collapsed;
            }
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

    fn layout(&self, options: MountOptions, theme: Box<Theme>, metrics: PresetMetrics) -> Layout {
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
                radio_group: false,
                presses: false,
                press_area: self.press_areas.get(id).copied(),
                content_size: w.content_size,
                key_equivalent: None,
                platform: metrics.platform(),
                native_first_baseline: None,
                native_alignment_rect: None,
                body_size: metrics.body_font().size,
                split_panes: Vec::new(),
            };
            for prop in &w.props {
                node.apply(prop);
            }
            if let Some(tag) = self.polish_tags.get(id) {
                for parsed in Tag::parse_all(tag) {
                    if !node.tags.contains(&parsed) {
                        node.tags.push(parsed);
                    }
                }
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
            reference: options
                .reference
                .clone()
                .unwrap_or_else(|| PlatformReference::of(options.preset)),
            theme,
            metrics,
            appearance: options.appearance,
            windows: self.windows.values().cloned().collect(),
            nodes,
            index_of,
            resized: Vec::new(),
            installed: None,
            menu_bar: self.menu_bar.clone(),
            toolbars: self.toolbars.clone().into_iter().collect(),
            context_menus: self.context_menus.clone(),
            commands: options.commands.clone(),
        }
    }
}

/// The widget whose content `parent` is: a scroll view, a surface or a
/// split view (`None` for a window).
pub(crate) fn container(parent: NativeParent) -> Option<WidgetId> {
    match parent {
        NativeParent::ScrollContent(p)
        | NativeParent::SurfaceContent(p)
        | NativeParent::SplitPane { split: p, .. } => Some(p),
        _ => None,
    }
}

/// Where pane `pane` of a split view `width` wide starts, from the split
/// view's leading edge (panes sit side by side, as the core lays them
/// out), and whether it is collapsed (which hides its content).
pub(crate) fn pane_origin(panes: &[SplitPane], width: f32, pane: u32) -> (f32, bool) {
    let offset = split_pane_offsets_in(panes, width)
        .get(pane as usize)
        .copied()
        .unwrap_or(0.0);
    let collapsed = panes.get(pane as usize).is_some_and(|p| p.collapsed);
    (offset, collapsed)
}

fn last_split_panes(props: &[Prop]) -> Vec<SplitPane> {
    props
        .iter()
        .rev()
        .find_map(|p| match p {
            Prop::SplitPanes(panes) => Some(panes.clone()),
            _ => None,
        })
        .unwrap_or_default()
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
    /// The platform whose text stack the core measured as.
    pub platform: Platform,
    /// A scroll view's scrollable content size, as the core set it.
    pub content_size: Option<(f32, f32)>,
    /// The shortcut that activates it (`.shortcut()`), if any.
    pub key_equivalent: Option<Shortcut>,
    /// The first baseline a native backend read back
    /// (`WidgetSnapshot::first_baseline`), in window coordinates; `None`
    /// headless or when the backend reports none.
    pub native_first_baseline: Option<f32>,
    /// The alignment rect a native backend read back
    /// (`WidgetSnapshot::alignment_rect`), in window coordinates.
    pub native_alignment_rect: Option<Rect>,
    /// The body font size of the metrics laid out with.
    pub body_size: f32,
    /// A split view's panes, as the core set them (`Prop::SplitPanes`).
    pub split_panes: Vec<SplitPane>,
    pub(super) clickable: bool,
    focusable: bool,
    radio_group: bool,
    presses: bool,
    /// The surface whose presses the core gives to this one
    /// (`UiCore::press_area`).
    pub(super) press_area: Option<WidgetId>,
}

impl Node {
    /// Whether it is a segmented control's track: a drawn radio group that
    /// takes presses itself, beside those its segments take.
    pub(super) fn is_track(&self) -> bool {
        self.kind == WidgetKind::Surface && self.radio_group && self.presses
    }

    fn apply(&mut self, prop: &Prop) {
        match prop {
            Prop::Text(t) => self.text = t.clone(),
            Prop::SplitPanes(panes) => self.split_panes = panes.clone(),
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
            Prop::AccessibilityRole(r) => {
                self.radio_group = *r == AccessibilityRole::RadioGroup;
            }
            Prop::PointerEvents(m) => self.presses = m.contains(PointerMask::PRESS),
            Prop::KeyEquivalent(s) => self.key_equivalent = Some(*s),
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
        measure(self.platform, &self.text, &self.font, max_width)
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

    /// The visible edge of the control: the native readback where there is
    /// one, else its frame less the kind's alignment insets.
    pub fn alignment_rect(&self) -> Rect {
        if let Some(rect) = self.native_alignment_rect {
            return rect;
        }
        let i = self.metrics.alignment_insets;
        Rect::new(
            self.frame.x + i.left,
            self.frame.y + i.top,
            self.frame.width - i.left - i.right,
            self.frame.height - i.top - i.bottom,
        )
    }

    /// The y of the first text baseline in window coordinates: the native
    /// readback where there is one, else what the control draws by its
    /// metrics (the text inset moved by the content placement, plus the
    /// heuristic font's ascent; a control without a text inset is assumed
    /// to centre one line), as the core's baseline alignment computes it.
    /// `None` for a kind that draws no text.
    pub fn first_baseline(&self) -> Option<f32> {
        if let Some(y) = self.native_first_baseline {
            return Some(y);
        }
        let draws_text = matches!(
            self.kind,
            WidgetKind::Label
                | WidgetKind::Button
                | WidgetKind::Checkbox
                | WidgetKind::RadioGroup
                | WidgetKind::Select
                | WidgetKind::TextInput
                | WidgetKind::SecureInput
                | WidgetKind::NumberInput
        );
        if !draws_text {
            return None;
        }
        let font = HeuristicMeasurer::for_platform(self.platform).font_metrics(&self.font);
        let line = measure(self.platform, "", &self.font, None).height;
        let m = self.metrics;
        let height = self.frame.height;
        if m.text_inset.is_none() {
            let box_height = if self.kind == WidgetKind::RadioGroup {
                height.min(line + m.chrome.height)
            } else {
                height
            };
            return Some(self.frame.y + (box_height - line) / 2.0 + font.ascent);
        }
        let natural = match m.content_placement {
            ContentPlacement::Top => height,
            _ => m
                .default_height_for(self.font.size, self.body_size)
                .unwrap_or_else(|| {
                    let room = (self.frame.width - m.chrome.width).max(0.0);
                    self.measure(if self.wrap { Some(room) } else { None })
                        .height
                        + m.chrome.height
                }),
        };
        m.first_baseline_in(height, natural, &font)
            .map(|b| self.frame.y + b)
    }

    pub fn has_tag(&self, name: &str, group: &str) -> bool {
        self.tags.iter().any(|t| t.name == name && t.group == group)
    }
}

/// A mounted view, as the polish assertions read it.
#[derive(Clone, Debug)]
pub struct Layout {
    pub preset: Preset,
    /// Boxed: a `Theme` is about 30 KB, and a layout moves through the
    /// frames of every check (wave 6 S1).
    pub theme: Box<Theme>,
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
    /// What the platform's own containers produce, which
    /// [`metric_matches_platform`](super::metric_matches_platform) compares
    /// the layout's metrics with.
    pub reference: PlatformReference,
    /// The app's menu bar as the core sent it (`SetMenuBar`).
    pub menu_bar: Vec<NativeMenu>,
    /// Each window's toolbar as the core sent it (`SetToolbar`).
    pub toolbars: Vec<(WindowId, NativeToolbar)>,
    /// The metrics table the driver's core lays out with, as the driver
    /// reports it (`UiCore::metrics`: the backend's production table once
    /// the backend installs it): its platform and layout metrics. `None`
    /// for a shadow-only layout or a driver that does not report it.
    pub installed: Option<(Platform, LayoutMetrics)>,
    /// Every widget's context menu, as shown when requested
    /// (`ShowContextMenu`).
    pub context_menus: Vec<(WidgetId, NativeMenu)>,
    /// The commands the app declares ([`MountOptions::commands`]).
    pub commands: Vec<Command>,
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
        while let Some(p) = container(parent) {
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

#[cfg(test)]
mod preset_tests {
    use super::*;

    /// Each preset's label sits where its backend draws the text: 2 pt in
    /// on macOS (AppKit's alignment rect) and GNOME (the label's padding),
    /// at the frame's edge on Windows (a STATIC).
    #[test]
    fn each_presets_label_text_is_where_its_backend_draws_it() {
        let label = |preset| {
            PresetMetrics::new(preset).control_metrics(WidgetKind::Label, ControlSize::Regular)
        };
        assert_eq!(label(Preset::MacOS).alignment_insets.left, 2.0);
        assert_eq!(label(Preset::Gnome).alignment_insets.left, 2.0);
        assert_eq!(label(Preset::Windows).alignment_insets, Edges::all(0.0));
        assert_eq!(label(Preset::Windows).chrome.width, 2.0);
        let check = PresetMetrics::new(Preset::Gnome)
            .control_metrics(WidgetKind::Checkbox, ControlSize::Regular);
        assert_eq!(check.alignment_insets.left, 3.0);
    }
}
