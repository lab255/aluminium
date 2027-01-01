//! The theme engine: semantic tokens, how they reach the widget tree, and
//! how colours resolve.
//!
//! A [`Theme`] is plain data: colours ([`Palette`]), type
//! ([`TypeScale`]), metrics ([`ThemeMetrics`]), motion ([`Motion`]),
//! per-control styles for the themed tier ([`Components`]), layout
//! metrics ([`LayoutMetrics`], named by [`Space`]) and the platform
//! conventions components follow ([`Idiom`]), plus the default
//! [`ControlStyle`].
//!
//! The theme reaches views as reactive context:
//!
//! * [`App::theme`](crate::App::theme) sets the app's theme;
//! * [`ThemeScope`] replaces or modifies it for a subtree, without adding a
//!   layout node;
//! * [`use_theme`] reads the nearest one while building.
//!
//! A builder method that takes a colour accepts `impl Into<Color>`. A
//! [`ColorToken`] or [`Color::Adaptive`] becomes a reactive prop that
//! re-resolves when the theme or the window's appearance changes, and
//! patches the widget with `SetProp` only.
//!
//! Builder props follow one override rule: **the last call wins**, whether
//! the earlier and later values are static, theme tokens or dynamic
//! closures. See `docs/THEMING.md`.

mod color;
mod components;
mod date;
mod geometry;
mod idiom;
pub mod kit;
mod layout;
mod menu;
mod presets;
mod snapshot;
mod swatch;
mod table;
mod terminal;
mod tokens;
mod typography;

#[cfg(test)]
mod defaults_tests;
#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod preset_tests;
#[cfg(test)]
mod tests;

pub use color::{Color, ColorToken, Palette, PaletteOverrides, MAX_TOKEN_ALIASES};
pub use components::{
    BannerAnatomy, ButtonStyles, ComponentStyle, Components, ControlState, StateStyle,
    TerminalStyle,
};
pub use geometry::{
    focused_row, ring_corners, ring_frame, rings_its_parts, rings_outside, Band, FocusRingBands,
    FocusRow, RING_AIR,
};
pub use idiom::{
    ButtonOrder, FormContext, FormStyle, Idiom, LabelAlignment, MenuPlacement, Platform, ReturnKey,
    SettingsPresentation,
};
pub use kit::{
    Accent, ContrastIssue, Density, DesignKit, ElevationStyle, FocusRing, KitError, KitWarning,
    MotionStyle, Neutral, RadiusScale, RadiusStyle, Stroke as KitStroke, TypeRamp,
};
pub use layout::{LayoutMetrics, Space, WidthRange};
pub use menu::{MenuItemLook, MenuLook};
pub use snapshot::{ThemePlace, ThemeSnapshot};
pub use table::{row_inset, sends_table_look, table_header_height, TABLE_HEADER_MIN};
pub use terminal::{ensure_contrast, indexed_color, TerminalColors, TerminalPair};
pub use tokens::{
    Contrast, ControlStyle, Easing, Elevation, ElevationLevel, Elevations, FocusRingStyle, Insets,
    Length, MetricToken, Motion, Radii, Radius, Shadow, Spacing, Strokes, ThemeMetrics,
};
pub use typography::{FontSlots, FontWeight, TextRole, TypeScale, TypeStyle};

use crate::app::App;
use crate::metrics::{DefaultMetrics, PlatformMetrics as _};
use crate::protocol::{Appearance, ColorValue, Environment, Prop, Rgba, TextStyle};
use crate::reactive::{provide_context, use_context, Memo, Signal};
use crate::view::{Element, ScopedView, View, ViewNode};
use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

/// A complete set of design tokens. Build one from a preset
/// ([`Theme::system`], [`Theme::macos`], [`Theme::fluent`],
/// [`Theme::adwaita`], [`Theme::aluminium`]) or a [`DesignKit`], and adjust
/// its public fields or use the `with_*` helpers.
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct Theme {
    /// A display name, for theme pickers and debugging.
    pub name: Cow<'static, str>,
    pub colors: Palette,
    pub type_scale: TypeScale,
    pub metrics: ThemeMetrics,
    pub motion: Motion,
    /// Per-control style tables. Boxed: they are ~29 KB, nearly all of a
    /// `Theme`, and a debug build gives every by-value `Theme` (a signal's
    /// value, a preset being built, an app's list of themes) a stack slot
    /// of its own (wave 6 S1). Reads and edits work through the box as on
    /// the table itself (`theme.components.button.prominent`,
    /// `theme.components.switch.rest.background = …`); to replace the
    /// whole table, assign through it (`*theme.components = …`) or give a
    /// new box (`theme.components = Box::new(…)` or `….into()`).
    pub components: Box<Components>,
    /// The tier controls use when neither the control nor a nearer
    /// [`ThemeScope`] chooses one.
    pub control_style: ControlStyle,
    /// Spacing conventions: what each [`Space`] resolves to.
    pub layout: LayoutMetrics,
    /// The platform conventions semantic components follow.
    pub idiom: Idiom,
    /// How each [`Elevation`] level is drawn.
    pub elevation: Elevations,
    /// Which palette colours resolve to: standard, high contrast, or the
    /// platform's choice (the default).
    pub contrast: Contrast,
    /// Colours that replace [`Theme::colors`] entries at high contrast.
    /// Sparse: tokens without an entry keep their palette colour.
    pub high_contrast: PaletteOverrides,
    /// The platform whose own palette this is: set by the platform presets
    /// ([`Theme::macos`], [`Theme::fluent`], [`Theme::adwaita`], and so
    /// [`Theme::system`]), `None` for kits and anything else. Only such a
    /// theme can claim a documented native contrast exception
    /// ([`kit::NATIVE_EXCEPTIONS`]), and only for pairs whose colours are
    /// still the preset's.
    pub native_palette: Option<Platform>,
    /// Who paints the window. `None` (every platform preset): the platform
    /// does, with its own window colour or material. `Some` (every design
    /// kit): the core paints the window and its title bar with this colour,
    /// so chrome and content are one surface. Applied from the theme in
    /// scope at a window's root, and re-applied when it changes.
    pub window_background: Option<Color>,
}

impl Default for Theme {
    fn default() -> Self {
        Theme::system()
    }
}

impl Theme {
    /// Rename the theme.
    pub fn with_name(mut self, name: impl Into<Cow<'static, str>>) -> Self {
        self.name = name.into();
        self
    }

    /// Replace one colour token, at every contrast: the token's
    /// high-contrast override, if it had one, is removed, and for `Danger` a
    /// kit's separate destructive fill ([`ButtonStyles::destructive`]).
    /// (Editing [`Theme::colors`] directly leaves both in place.)
    pub fn with_color(mut self, token: ColorToken, color: impl Into<Color>) -> Self {
        self.colors.set(token, color);
        self.high_contrast.remove(token);
        if token == ColorToken::Danger {
            self.components.button.destructive = StateStyle::default();
        }
        self
    }

    /// Replace one colour token at high contrast only.
    pub fn with_high_contrast_color(mut self, token: ColorToken, color: impl Into<Color>) -> Self {
        self.high_contrast.set(token, color);
        self
    }

    /// Replace the contrast mode.
    pub fn with_contrast(mut self, contrast: Contrast) -> Self {
        self.contrast = contrast;
        self
    }

    /// Replace the default control tier.
    pub fn with_control_style(mut self, style: ControlStyle) -> Self {
        self.control_style = style;
        self
    }

    /// Replace the layout metrics.
    pub fn with_layout(mut self, layout: LayoutMetrics) -> Self {
        self.layout = layout;
        self
    }

    /// Replace the idiom.
    pub fn with_idiom(mut self, idiom: Idiom) -> Self {
        self.idiom = idiom;
        self
    }

    /// The value of `space` in logical points: a semantic name from
    /// [`Theme::layout`], or a step of the spacing scale in
    /// [`ThemeMetrics::spacing`].
    pub fn space(&self, space: Space) -> f32 {
        let scale = &self.metrics.spacing;
        match space {
            Space::Xxs => scale.xxs,
            Space::Xs => scale.xs,
            Space::Sm => scale.sm,
            Space::Md => scale.md,
            Space::Lg => scale.lg,
            Space::Xl => scale.xl,
            Space::Xxl => scale.xxl,
            semantic => self
                .layout
                .get(semantic)
                .expect("every non-scale space is a layout metric"),
        }
    }

    /// The value of a step of the radius scale, in logical points.
    pub fn radius(&self, radius: Radius) -> f32 {
        self.metrics.radius.get(radius)
    }

    /// Resolve `color` against this theme in `appearance` (see
    /// [`Color::resolve`]).
    pub fn resolve(&self, color: impl Into<Color>, appearance: Appearance) -> ColorValue {
        color.into().resolve(self, appearance)
    }

    /// Whether the high-contrast palette applies under `increase_contrast`,
    /// the platform's report that the user asked for more contrast.
    ///
    /// As [`Contrast::is_high`], except for a theme whose high-contrast
    /// palette is the platform's contrast theme (the Fluent preset, whose
    /// high-contrast tokens are a Windows contrast theme's system colours).
    /// There the palette follows whether that contrast theme is active,
    /// even when the app asks for [`Contrast::High`]: without one, its
    /// system colours are the ordinary ones, and the selection would turn
    /// into the solid accent, with less contrast than the standard palette
    /// gives (14.48:1 to 4.53:1). An app that asks for more contrast never
    /// gets less. [`Contrast::Standard`] still keeps the standard palette.
    pub(crate) fn resolves_high(&self, increase_contrast: bool) -> bool {
        match self.contrast {
            Contrast::High if self.high_contrast_follows_os() => increase_contrast,
            contrast => contrast.is_high(increase_contrast),
        }
    }

    /// Whether this theme's high-contrast palette is the platform's
    /// contrast theme rather than colours of its own: the Windows preset.
    pub(crate) fn high_contrast_follows_os(&self) -> bool {
        self.native_palette == Some(Platform::Windows)
    }

    /// Resolve `color` in `appearance`, with `increase_contrast` standing for
    /// the platform's contrast setting (see [`Color::resolve_with`]).
    ///
    /// The high-contrast colours apply as [`Contrast`] says, with one
    /// exception: the Windows preset's high-contrast colours are a Windows
    /// contrast theme's system colours, so for it [`Contrast::High`] applies
    /// them only while `increase_contrast` is true (a contrast theme is
    /// active), and resolves the standard colours otherwise. An app that asks
    /// for more contrast never gets less.
    pub fn resolve_with(
        &self,
        color: impl Into<Color>,
        appearance: Appearance,
        increase_contrast: bool,
    ) -> ColorValue {
        color
            .into()
            .resolve_with(self, appearance, increase_contrast)
    }
}

// ---------------------------------------------------------------------------
// Sources and context

/// Where a theme comes from: a fixed [`Theme`], a [`Signal`] or [`Memo`]
/// holding one, or a closure computed reactively. Accepted by
/// [`App::theme`](crate::App::theme) and [`ThemeScope::new`].
#[derive(Clone)]
pub struct ThemeSource(SourceKind);

#[derive(Clone)]
enum SourceKind {
    Fixed(Rc<Theme>),
    Signal(Signal<Theme>),
    Memo(Memo<Theme>),
    Computed(Rc<dyn Fn() -> Theme>),
    /// `App::map_theme`: the app's own source (or, with none, the theme
    /// around it) passed through a function.
    Mapped(Option<Rc<ThemeSource>>, Rc<dyn Fn(Theme) -> Theme>),
}

impl ThemeSource {
    /// A theme computed by `f` on each read; readers re-run when the
    /// signals `f` reads change. (Re-running with an unchanged result costs
    /// no mutations: unchanged props are cut off.) Wrap `f` in a
    /// [`memo`](crate::memo) and pass the `Memo` to skip recomputation.
    ///
    /// Inside `f`, [`use_theme`] is the theme around the place the source
    /// is used (the enclosing scope or app theme), so `f` can derive from
    /// it rather than from itself.
    pub fn computed(f: impl Fn() -> Theme + 'static) -> Self {
        ThemeSource(SourceKind::Computed(Rc::new(f)))
    }

    /// A reader for this source. `around` gives the theme around the place
    /// the source is used; a computed theme sees it as the nearest theme
    /// (so it can derive from it with [`use_theme`]).
    fn reader(&self, around: impl FnOnce() -> ThemeReader) -> ThemeReader {
        match &self.0 {
            SourceKind::Fixed(theme) => ThemeReader::Fixed(theme.clone()),
            SourceKind::Signal(signal) => ThemeReader::Signal(*signal),
            SourceKind::Memo(memo) => ThemeReader::Memo(*memo),
            SourceKind::Computed(f) => ThemeReader::Computed {
                compute: f.clone(),
                around: Rc::new(around()),
                env: ThemeEnv::current(),
            },
            // The inner reader is made here, where the source is used (a
            // window being built), so a computed inner source captures
            // that window's environment, as it would unwrapped.
            SourceKind::Mapped(inner, f) => {
                let around = around();
                let inner = match inner {
                    // Boxed: one instantiation however deep sources nest.
                    Some(source) => {
                        let around: Box<dyn FnOnce() -> ThemeReader> = Box::new(move || around);
                        source.reader(around)
                    }
                    None => around,
                };
                ThemeReader::Mapped {
                    inner: Rc::new(inner),
                    map: f.clone(),
                }
            }
        }
    }
}

impl From<Theme> for ThemeSource {
    fn from(theme: Theme) -> Self {
        ThemeSource(SourceKind::Fixed(Rc::new(theme)))
    }
}

impl From<Signal<Theme>> for ThemeSource {
    fn from(signal: Signal<Theme>) -> Self {
        ThemeSource(SourceKind::Signal(signal))
    }
}

impl From<Memo<Theme>> for ThemeSource {
    fn from(memo: Memo<Theme>) -> Self {
        ThemeSource(SourceKind::Memo(memo))
    }
}

/// A theme in effect somewhere in the tree, read by reference with
/// tracking. Owns no reactive state, so it can be created anywhere.
#[derive(Clone)]
enum ThemeReader {
    Fixed(Rc<Theme>),
    Signal(Signal<Theme>),
    Memo(Memo<Theme>),
    /// A computed theme, evaluated with `around` as the nearest theme and
    /// `env` (captured where the source was used) as the window's.
    Computed {
        compute: Rc<dyn Fn() -> Theme>,
        around: Rc<ThemeReader>,
        env: ThemeEnv,
    },
    /// A [`ThemeScope`]'s theme.
    Scope(Rc<ScopeState>),
    /// A theme read from `inner` and passed through `map`
    /// ([`App::map_theme`]).
    Mapped {
        inner: Rc<ThemeReader>,
        map: Rc<dyn Fn(Theme) -> Theme>,
    },
}

impl ThemeReader {
    /// Read the theme by reference, with tracking.
    ///
    /// A thin generic shim over [`ThemeReader::read`], which is not
    /// generic: every theme read in the toolkit goes through here, and a
    /// debug build gives each instantiation the frame of its whole body,
    /// so a body that held a computed or mapped `Theme` (about 30 KB) by
    /// value cost every read, at any depth of view building, ~100 KB of
    /// stack (wave 6 S1).
    fn with<R>(&self, f: impl FnOnce(&Theme) -> R) -> R {
        let mut f = Some(f);
        let mut out = None;
        self.read(&mut |theme| out = f.take().map(|f| f(theme)));
        out.expect("ThemeReader::read calls its reader once")
    }

    /// Call `f` once with the theme. A theme made for the read (computed,
    /// mapped or modified) is built on the heap by an out-of-line helper,
    /// so no `Theme` is held in this frame while `f` runs.
    fn read(&self, f: &mut dyn FnMut(&Theme)) {
        match self {
            ThemeReader::Fixed(theme) => f(theme),
            ThemeReader::Signal(signal) => signal.with(|theme| f(theme)),
            ThemeReader::Memo(memo) => memo.with(|theme| f(theme)),
            ThemeReader::Computed {
                compute,
                around,
                env,
            } => f(&computed_theme(&**compute, around, env)),
            ThemeReader::Scope(state) => state.read(f),
            ThemeReader::Mapped { inner, map } => f(&mapped_theme(inner, &**map)),
        }
    }

    /// A copy of the theme, on the heap.
    fn boxed(&self) -> Box<Theme> {
        let mut out = None;
        self.read(&mut |theme| out = Some(boxed_clone(theme)));
        out.expect("ThemeReader::read calls its reader once")
    }
}

/// `theme` copied to the heap. Out of line: the copy is made in this
/// frame, which is gone before the caller goes on.
#[inline(never)]
fn boxed_clone(theme: &Theme) -> Box<Theme> {
    Box::new(theme.clone())
}

/// A computed theme, evaluated with `around` as the nearest theme and
/// `env` as the window's (see [`ThemeReader::Computed`]).
#[inline(never)]
fn computed_theme(compute: &dyn Fn() -> Theme, around: &ThemeReader, env: &ThemeEnv) -> Box<Theme> {
    let _around = ActiveScope::enter(around.clone(), env.clone());
    Box::new(compute())
}

/// The theme read from `inner`, passed through `map`. The read happens
/// before the mapping's frame exists, so nested sources do not stack it.
fn mapped_theme(inner: &ThemeReader, map: &dyn Fn(Theme) -> Theme) -> Box<Theme> {
    apply_map(inner.boxed(), map)
}

#[inline(never)]
fn apply_map(theme: Box<Theme>, map: &dyn Fn(Theme) -> Theme) -> Box<Theme> {
    Box::new(map(*theme))
}

/// What a [`ThemeHandle`] knows about the window it was made for.
#[derive(Clone)]
struct ThemeEnv {
    appearance: Option<Signal<Appearance>>,
    environment: Option<Signal<Environment>>,
    platform_body: TextStyle,
    /// The backend's platform and layout metrics, for [`Theme::system`]
    /// inside a computed theme: a re-evaluation after a signal written
    /// outside the core has no current core to ask.
    platform: Option<PlatformContext>,
}

/// What [`Theme::system`] is chosen from: the platform whose preset
/// applies and the layout metrics the backend reports.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct PlatformContext {
    pub(crate) platform: Platform,
    pub(crate) layout: LayoutMetrics,
}

impl PlatformContext {
    /// The current core's backend, if there is a current core.
    fn of_current_core() -> Option<Self> {
        crate::runtime::current_metrics().map(|m| PlatformContext {
            platform: m.platform(),
            layout: m.layout_metrics(),
        })
    }
}

/// The platform context in effect: the one a computed theme being
/// evaluated captured when it was put in place, else the current core's,
/// else `None` (no backend: callers use the compile target).
pub(crate) fn platform_context() -> Option<PlatformContext> {
    ACTIVE_SCOPES
        .with(|s| s.borrow().last().and_then(|(_, env)| env.platform.clone()))
        .or_else(PlatformContext::of_current_core)
}

impl ThemeEnv {
    /// The window being built or mounted right now, if any. Outside one
    /// (a re-run during an event) there is no window: hence computed themes
    /// capture theirs when they are put in place.
    fn current() -> Self {
        ThemeEnv {
            appearance: crate::runtime::current_appearance(),
            environment: crate::runtime::with_current_host(|host, _, _| {
                crate::view::presentation::environment_signal(host)
            })
            .flatten(),
            platform_body: crate::runtime::current_metrics()
                .map(|m| m.body_font())
                .unwrap_or_else(|| DefaultMetrics.body_font()),
            platform: PlatformContext::of_current_core(),
        }
    }
}

/// The context value [`use_theme`] looks up.
#[derive(Clone)]
struct ThemeContext(ThemeReader);

thread_local! {
    /// The theme used where no app theme or `ThemeScope` is in scope: the
    /// last [`Theme::system`] built, with the platform context it was built
    /// for (`None`: no backend).
    #[allow(clippy::type_complexity)]
    static FALLBACK: RefCell<Option<(Option<PlatformContext>, Rc<Theme>)>> = const { RefCell::new(None) };
    /// While a computed theme is evaluated: the theme around it, which is
    /// the nearest theme inside it (innermost last).
    static ACTIVE_SCOPES: RefCell<Vec<(ThemeReader, ThemeEnv)>> = const { RefCell::new(Vec::new()) };
}

/// Makes a theme the nearest one while it is alive.
struct ActiveScope;

impl ActiveScope {
    fn enter(reader: ThemeReader, env: ThemeEnv) -> Self {
        ACTIVE_SCOPES.with(|s| s.borrow_mut().push((reader, env)));
        ActiveScope
    }
}

impl Drop for ActiveScope {
    fn drop(&mut self) {
        ACTIVE_SCOPES.with(|s| s.borrow_mut().pop());
    }
}

/// The nearest theme: the theme around a computed theme being evaluated,
/// else the nearest provided through reactive context (a `ThemeScope` or
/// the app's theme), else the fallback.
fn nearest_reader() -> ThemeReader {
    ACTIVE_SCOPES
        .with(|s| s.borrow().last().map(|(reader, _)| reader.clone()))
        .or_else(|| use_context::<ThemeContext>().map(|ctx| ctx.0))
        .unwrap_or_else(|| ThemeReader::Fixed(fallback()))
}

/// [`Theme::system`] for the backend in use here, built once while the
/// platform and its layout metrics stay the same.
fn fallback() -> Rc<Theme> {
    let context = platform_context();
    FALLBACK.with(|slot| {
        let mut slot = slot.borrow_mut();
        match &*slot {
            Some((built_for, theme)) if *built_for == context => theme.clone(),
            _ => {
                let theme = Rc::new(Theme::system_for(context.clone()));
                *slot = Some((context, theme.clone()));
                theme
            }
        }
    })
}

/// The nearest theme while building a view: the innermost [`ThemeScope`],
/// else the app's theme, else [`Theme::system`].
///
/// Call it while building (in a window's builder, a `Dyn` builder, or a
/// component function) and keep the handle: reads through it are reactive
/// in effects and dynamic props. It also remembers the window being built,
/// for appearance-dependent colours, and the backend's body font, for the
/// type scale.
pub fn use_theme() -> ThemeHandle {
    // Inside a computed theme, the window it was put in place for.
    let env = ACTIVE_SCOPES
        .with(|s| s.borrow().last().map(|(_, env)| env.clone()))
        .unwrap_or_else(ThemeEnv::current);
    ThemeHandle {
        theme: nearest_reader(),
        appearance: env.appearance,
        environment: env.environment,
        platform_body: env.platform_body,
    }
}

/// The theme in effect in the current reactive scope, copied without
/// subscribing anything to it: for [`ThemeSnapshot`].
pub(crate) fn nearest_theme_now() -> Box<Theme> {
    crate::reactive::untrack(|| nearest_reader().boxed())
}

/// A copy of `signal`'s theme on the heap, without subscribing to it.
pub(crate) fn signal_theme_now(signal: Signal<Theme>) -> Box<Theme> {
    crate::reactive::untrack(|| ThemeReader::Signal(signal).boxed())
}

/// The control tier from the nearest theme (see [`use_theme`]). Reactive
/// when read inside an effect or dynamic prop.
pub fn use_control_style() -> ControlStyle {
    use_theme().with(|t| t.control_style)
}

/// A reactive view of the nearest theme, from [`use_theme`].
#[derive(Clone)]
pub struct ThemeHandle {
    theme: ThemeReader,
    appearance: Option<Signal<Appearance>>,
    environment: Option<Signal<Environment>>,
    platform_body: TextStyle,
}

impl ThemeHandle {
    /// Make this the theme in scope for what is mounted in the current
    /// reactive scope: a pop-up part of a control, mounted in the overlay
    /// layer, uses the theme the control is in.
    pub(crate) fn provide(&self) {
        provide_context(ThemeContext(self.theme.clone()));
    }

    /// `platform`'s own preset where this theme is: in the same window, under
    /// the same settings of the user's.
    pub(crate) fn preset(&self, platform: Platform) -> ThemeHandle {
        ThemeHandle {
            theme: ThemeReader::Fixed(Rc::new(Theme::for_platform(platform))),
            ..self.clone()
        }
    }

    /// Read the theme by reference. Tracked: an effect or dynamic prop that
    /// calls this re-runs when the theme changes.
    pub fn with<R>(&self, f: impl FnOnce(&Theme) -> R) -> R {
        self.theme.with(f)
    }

    /// A copy of the theme. Tracked, like [`ThemeHandle::with`].
    pub fn get(&self) -> Theme {
        self.with(Theme::clone)
    }

    /// The effective appearance of the window that was being built when
    /// the handle was made (light when there was none). Tracked.
    pub fn appearance(&self) -> Appearance {
        self.appearance.map(|a| a.get()).unwrap_or_default()
    }

    /// Whether the platform reports that the user asked for more contrast
    /// (false when there was no window, or the backend reports nothing).
    /// Tracked.
    pub fn increase_contrast(&self) -> bool {
        self.environment
            .map(|e| e.with(|e| e.increase_contrast))
            .unwrap_or(false)
    }

    /// Resolve `color` to a protocol colour. Tracks the theme; the window's
    /// appearance only when the result depends on it, so a system colour
    /// does not re-fire on an appearance flip (the backend already follows
    /// it); and the platform's contrast setting only when the theme follows
    /// it and has a high-contrast colour for this token.
    pub fn resolve(&self, color: impl Into<Color>) -> ColorValue {
        let color = color.into();
        if let Some(value) = color.as_static() {
            return value;
        }
        self.with(|theme| {
            let high = if color.reads_contrast(theme) {
                self.increase_contrast()
            } else {
                theme.resolves_high(false)
            };
            let appearance = if color.reads_appearance(theme, high) {
                self.appearance()
            } else {
                Appearance::Light
            };
            color.resolve_at(theme, appearance, high)
        })
    }

    /// The font for `role`, scaled to the platform body font when the type
    /// scale asks for it. Tracked.
    pub fn type_style(&self, role: TextRole) -> TypeStyle {
        self.with(|theme| theme.type_scale.resolve(role, &self.platform_body))
    }
}

/// A [`ThemeHandle`] looked up on first use. Builders run before they are
/// mounted (and a [`ThemeScope`]'s child is built before the scope exists),
/// so a builder cannot look the theme up itself; its reactive props do, on
/// their first run, which happens at mount: in the right reactive scope,
/// inside any enclosing `ThemeScope`, and while the window is current, so
/// its appearance is captured too.
#[derive(Default)]
pub(crate) struct LazyTheme(OnceCell<ThemeHandle>);

impl LazyTheme {
    pub(crate) fn get(&self) -> &ThemeHandle {
        self.0.get_or_init(use_theme)
    }
}

/// Push a colour prop onto `el`: static when the colour needs no theme
/// (`Rgba`, `System`), else reactive through the theme and appearance.
/// Either way it overrides earlier setters of the same prop.
pub(crate) fn push_color_prop(el: &mut Element, color: Color, make: fn(ColorValue) -> Prop) {
    match color.as_static() {
        Some(value) => el.push_static_prop(make(value)),
        None => {
            let theme = LazyTheme::default();
            el.push_dyn_prop(
                make(SAMPLE),
                Rc::new(move || make(theme.get().resolve(color))),
            );
        }
    }
}

/// Push a reactive colour prop whose colour is computed by `f`; it
/// overrides earlier setters of the same prop.
pub(crate) fn push_dynamic_color_prop<C: Into<Color>>(
    el: &mut Element,
    f: impl Fn() -> C + 'static,
    make: fn(ColorValue) -> Prop,
) {
    let theme = LazyTheme::default();
    let prop = move || {
        // Look the theme up on the first run whatever `f` returns: that run
        // happens at mount, where the window and scope are known. A later
        // first lookup (when `f` first returns a token) would run during an
        // event and capture neither.
        let theme = theme.get();
        let color = f().into();
        make(match color.as_static() {
            Some(value) => value,
            None => theme.resolve(color),
        })
    };
    el.push_dyn_prop(make(SAMPLE), Rc::new(prop));
}

/// Any colour, to learn which prop a colour setter produces.
const SAMPLE: ColorValue = ColorValue::Rgba(Rgba::rgb(0, 0, 0));

// ---------------------------------------------------------------------------
// App and subtree themes

impl App {
    /// Set the app's theme: a [`Theme`], a `Signal<Theme>` (switch themes
    /// by setting it), a `Memo<Theme>`, or a [`ThemeSource::computed`]
    /// closure. Every window reads it, whether it was added before or after
    /// this call. Without one, the app uses [`Theme::system`]. If called
    /// more than once, the last call wins.
    pub fn theme(mut self, theme: impl Into<ThemeSource>) -> Self {
        self.theme = Some(theme.into());
        self
    }

    /// Pass the app's theme (the one set with [`App::theme`], or the
    /// default) through `f` on each read. It tracks what the app's theme
    /// tracks, so a theme switch still reaches `f`. A test harness uses it
    /// to adjust whatever theme an app chose, without replacing it.
    pub fn map_theme(mut self, f: impl Fn(Theme) -> Theme + 'static) -> Self {
        let inner = self.theme.take().map(Rc::new);
        self.theme = Some(ThemeSource(SourceKind::Mapped(inner, Rc::new(f))));
        self
    }
}

/// Provide the app's theme, if it has one, in the scope of the window about
/// to be built (called by the runtime for each window).
pub(crate) fn provide_app_theme(app: &App) {
    if let Some(source) = &app.theme {
        let reader = source.reader(nearest_reader);
        provide_context(ThemeContext(reader));
    }
}

enum ScopeTheme {
    Replace(ThemeSource),
    Modify(Rc<dyn Fn(&mut Theme)>),
}

/// Applies a theme to a subtree: everything inside resolves tokens, text
/// roles and the control tier through it, including views rebuilt later by
/// a `Dyn` inside.
///
/// A `ThemeScope` adds nothing to layout: its child is laid out exactly as
/// it would be without the scope. When the scope is mounted it opens a
/// reactive scope of its own under the part of the tree mounting it,
/// provides its theme there, and mounts the child inside it, so everything
/// the child sets up at mount (reactive props, `Dyn` and keyed rebuilds,
/// reactive visibility) resolves through the scope's theme and is disposed
/// with that part of the tree. The scope finds the theme around it (what
/// [`ThemeScope::modify`] edits) at the same moment, so scopes nest however
/// they are built.
///
/// Colours, text roles and other reactive props inside `child` resolve
/// through the scope's theme even though `child` is built before the scope
/// is mounted. Code that reads the theme *while building* (calling
/// [`use_theme`] or [`use_control_style`] directly) sees the theme where it
/// runs, so build such children inside the scope with
/// [`ThemeScope::new_with`] or [`ThemeScope::modify_with`]: their `build`
/// runs at mount, inside the scope, and effects it creates belong to the
/// scope. Effects a pre-built child created are not inside the scope.
pub struct ThemeScope {
    theme: ScopeTheme,
    child: ScopeChild,
}

enum ScopeChild {
    Built(View),
    Build(Box<dyn FnOnce() -> View>),
}

impl ThemeScope {
    /// Use `theme` for `child` and everything inside it.
    pub fn new(theme: impl Into<ThemeSource>, child: impl Into<View>) -> Self {
        Self {
            theme: ScopeTheme::Replace(theme.into()),
            child: ScopeChild::Built(child.into()),
        }
    }

    /// Like [`ThemeScope::new`], but `build` runs inside the scope, so it can
    /// read the scope's theme while building.
    pub fn new_with<V: Into<View>>(
        theme: impl Into<ThemeSource>,
        build: impl FnOnce() -> V + 'static,
    ) -> Self {
        Self {
            theme: ScopeTheme::Replace(theme.into()),
            child: ScopeChild::Build(Box::new(move || build().into())),
        }
    }

    /// Use the enclosing theme with changes: `f` edits a copy of it, and
    /// re-runs when the enclosing theme changes.
    ///
    /// ```
    /// use aluminium_core::prelude::*;
    /// # fn sidebar() -> View { Column::new().into() }
    /// let pink_sidebar =
    ///     ThemeScope::modify(|t| t.colors.accent = Rgba::rgb(200, 30, 90).into(), sidebar());
    /// # let _: View = pink_sidebar.into();
    /// ```
    pub fn modify(f: impl Fn(&mut Theme) + 'static, child: impl Into<View>) -> Self {
        Self {
            theme: ScopeTheme::Modify(Rc::new(f)),
            child: ScopeChild::Built(child.into()),
        }
    }

    /// Like [`ThemeScope::modify`], but `build` runs inside the scope.
    pub fn modify_with<V: Into<View>>(
        f: impl Fn(&mut Theme) + 'static,
        build: impl FnOnce() -> V + 'static,
    ) -> Self {
        Self {
            theme: ScopeTheme::Modify(Rc::new(f)),
            child: ScopeChild::Build(Box::new(move || build().into())),
        }
    }

    /// Use the enclosing theme with a different default control tier.
    pub fn control_style(style: ControlStyle, child: impl Into<View>) -> Self {
        Self::modify(move |t| t.control_style = style, child)
    }
}

/// One mounted `ThemeScope`'s theme.
enum ScopeState {
    /// The scope's own theme, put in place at mount.
    Replace(ThemeReader),
    /// The theme around the scope (found at mount) with an edit.
    Modify {
        around: ThemeReader,
        edit: Rc<dyn Fn(&mut Theme)>,
    },
}

impl ScopeState {
    /// Put `theme` in place where the scope is being mounted.
    fn mount(theme: ScopeTheme) -> Self {
        match theme {
            ScopeTheme::Replace(source) => ScopeState::Replace(source.reader(nearest_reader)),
            ScopeTheme::Modify(edit) => ScopeState::Modify {
                around: nearest_reader(),
                edit,
            },
        }
    }

    /// Call `f` once with the scope's theme (see [`ThemeReader::read`]).
    fn read(&self, f: &mut dyn FnMut(&Theme)) {
        match self {
            ScopeState::Replace(reader) => reader.read(f),
            ScopeState::Modify { around, edit } => f(&modified_theme(around, &**edit)),
        }
    }
}

/// The theme around a [`ThemeScope::modify`], edited, on the heap.
#[inline(never)]
fn modified_theme(around: &ThemeReader, edit: &dyn Fn(&mut Theme)) -> Box<Theme> {
    let mut theme = around.boxed();
    edit(&mut theme);
    theme
}

impl From<ThemeScope> for View {
    fn from(scope: ThemeScope) -> View {
        let ThemeScope { theme, mut child } = scope;
        // It mounts in its content's place, and takes that over: a key goes
        // around the content's own.
        let (inline, place, shape) = match &mut child {
            ScopeChild::Built(view) => {
                let place = crate::view::Place::of_scope(None, view.place.take());
                (view.stands_for(), place, view.shape())
            }
            ScopeChild::Build(_) => (None, None, crate::view::ViewShape::Unknown),
        };
        View {
            place,
            node: ViewNode::Scoped(ScopedView {
                told: None,
                shape,
                // Runs at mount, in the scope's own reactive scope.
                build: Box::new(move || {
                    let state = ScopeState::mount(theme);
                    provide_context(ThemeContext(ThemeReader::Scope(Rc::new(state))));
                    match child {
                        ScopeChild::Built(view) => view,
                        ScopeChild::Build(build) => build(),
                    }
                }),
                scope: None,
                control: None,
                inline,
            }),
        }
    }
}
