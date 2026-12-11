//! The theme engine: semantic tokens, how they reach the widget tree, and
//! how colours resolve.
//!
//! A [`Theme`] is plain data in five groups: colours ([`Palette`]), type
//! ([`TypeScale`]), metrics ([`ThemeMetrics`]), motion ([`Motion`]) and
//! per-control styles for the themed tier ([`Components`]), plus the
//! default [`ControlStyle`].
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
mod presets;
mod tokens;
mod typography;

#[cfg(test)]
mod tests;

pub use color::{Color, ColorToken, Palette, MAX_TOKEN_ALIASES};
pub use tokens::{
    ButtonStyles, ComponentStyle, Components, ControlState, ControlStyle, Easing, Insets, Length,
    MetricToken, Motion, Radii, Shadow, Spacing, StateStyle, ThemeMetrics,
};
pub use typography::{FontWeight, TextRole, TypeScale, TypeStyle};

use crate::app::App;
use crate::metrics::{DefaultMetrics, PlatformMetrics as _};
use crate::protocol::{Appearance, ColorValue, Prop, Rgba, TextStyle};
use crate::reactive::{
    adopt_scope, create_scope, current_scope, parent_scope, provide_context, provides_context_here,
    signal, use_context, Memo, Signal,
};
use crate::view::{Element, ElementKind, KeyedDriver, View, ViewNode};
use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::mem::{discriminant, Discriminant};
use std::rc::{Rc, Weak};

/// A complete set of design tokens. Build one from a preset
/// ([`Theme::system`], [`Theme::aluminium`]) and adjust its public fields
/// or use the `with_*` helpers.
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct Theme {
    /// A display name, for theme pickers and debugging.
    pub name: Cow<'static, str>,
    pub colors: Palette,
    pub type_scale: TypeScale,
    pub metrics: ThemeMetrics,
    pub motion: Motion,
    pub components: Components,
    /// The tier controls use when neither the control nor a nearer
    /// [`ThemeScope`] chooses one.
    pub control_style: ControlStyle,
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

    /// Replace one colour token.
    pub fn with_color(mut self, token: ColorToken, color: impl Into<Color>) -> Self {
        self.colors.set(token, color);
        self
    }

    /// Replace the default control tier.
    pub fn with_control_style(mut self, style: ControlStyle) -> Self {
        self.control_style = style;
        self
    }

    /// Resolve `color` against this theme in `appearance`.
    pub fn resolve(&self, color: impl Into<Color>, appearance: Appearance) -> ColorValue {
        color.into().resolve(self, appearance)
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
            },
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
    /// A computed theme, evaluated with `around` as the nearest theme.
    Computed {
        compute: Rc<dyn Fn() -> Theme>,
        around: Rc<ThemeReader>,
    },
    /// A [`ThemeScope`]'s theme.
    Scope(Rc<ScopeState>),
}

impl ThemeReader {
    fn with<R>(&self, f: impl FnOnce(&Theme) -> R) -> R {
        match self {
            ThemeReader::Fixed(theme) => f(theme),
            ThemeReader::Signal(signal) => signal.with(f),
            ThemeReader::Memo(memo) => memo.with(f),
            ThemeReader::Computed { compute, around } => {
                let theme = {
                    let _around = ActiveScope::enter((**around).clone());
                    compute()
                };
                f(&theme)
            }
            ThemeReader::Scope(state) => state.with(f),
        }
    }
}

/// The context value [`use_theme`] looks up.
#[derive(Clone)]
struct ThemeContext(ThemeReader);

thread_local! {
    /// The theme used where no app theme or `ThemeScope` is in scope.
    static FALLBACK: Rc<Theme> = Rc::new(Theme::system());
    /// Themes of the `ThemeScope`s whose props are being evaluated right
    /// now, innermost last (see [`ScopeState`]).
    static ACTIVE_SCOPES: RefCell<Vec<ThemeReader>> = const { RefCell::new(Vec::new()) };
}

/// Makes a scope's theme the nearest one while it is alive.
struct ActiveScope;

impl ActiveScope {
    fn enter(reader: ThemeReader) -> Self {
        ACTIVE_SCOPES.with(|s| s.borrow_mut().push(reader));
        ActiveScope
    }
}

impl Drop for ActiveScope {
    fn drop(&mut self) {
        ACTIVE_SCOPES.with(|s| s.borrow_mut().pop());
    }
}

/// The nearest theme: the innermost `ThemeScope` being evaluated, else the
/// nearest provided through reactive context (a scope's `Dyn` or keyed
/// content, or the app's theme), else the fallback.
fn nearest_reader() -> ThemeReader {
    ACTIVE_SCOPES
        .with(|s| s.borrow().last().cloned())
        .or_else(|| use_context::<ThemeContext>().map(|ctx| ctx.0))
        .unwrap_or_else(|| ThemeReader::Fixed(FALLBACK.with(Rc::clone)))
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
    let platform_body = crate::runtime::current_metrics()
        .map(|m| m.body_font())
        .unwrap_or_else(|| DefaultMetrics.body_font());
    ThemeHandle {
        theme: nearest_reader(),
        appearance: crate::runtime::current_appearance(),
        platform_body,
    }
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
    platform_body: TextStyle,
}

impl ThemeHandle {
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

    /// Resolve `color` to a protocol colour. Tracks the theme, and the
    /// window's appearance only when the result depends on it, so a system
    /// colour does not re-fire on an appearance flip (the backend already
    /// follows it).
    pub fn resolve(&self, color: impl Into<Color>) -> ColorValue {
        let color = color.into();
        if let Some(value) = color.as_static() {
            return value;
        }
        self.with(|theme| {
            let appearance = if color.reads_appearance(theme) {
                self.appearance()
            } else {
                Appearance::Light
            };
            color.resolve(theme, appearance)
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

thread_local! {
    /// Which prop each reactive setter closure made by [`push_dyn_prop`]
    /// produces, keyed by the closure's address, from when it is pushed
    /// until its first run (at mount, when building is over). A later
    /// setter uses it to remove the closures it overrides without running
    /// them.
    static SETTER_KINDS: RefCell<SetterKinds> = RefCell::new(SetterKinds::default());
}

/// A reactive setter closure, as stored in an element's dynamic props.
type Setter = Rc<dyn Fn() -> Prop>;
type WeakSetter = Weak<dyn Fn() -> Prop>;

#[derive(Default)]
struct SetterKinds {
    by_address: HashMap<usize, (WeakSetter, Discriminant<Prop>)>,
    /// Size at which to drop entries of closures dropped unmounted.
    prune_at: usize,
}

fn address(prop: &Setter) -> usize {
    Rc::as_ptr(prop) as *const () as usize
}

/// The prop `setter` produces, if it is a not-yet-run [`push_dyn_prop`]
/// closure. (A live closure's address cannot belong to another live one;
/// an entry left by a dead closure at the same address has no strong
/// count.)
fn setter_kind(setter: &Setter) -> Option<Discriminant<Prop>> {
    SETTER_KINDS.with(|k| {
        k.borrow()
            .by_address
            .get(&address(setter))
            .filter(|(weak, _)| weak.strong_count() > 0)
            .map(|(_, kind)| *kind)
    })
}

/// Remove every earlier setter of `kind`'s prop from `el`, so the setter
/// about to be pushed is the last call and wins (see the module docs).
/// Earlier static values stay: static props reach the backend first, in
/// call order, so a backend can still skip an unsupported value and keep
/// the one before it. Earlier reactive setters are removed unrun. (Only
/// this module's helpers produce the props that setters override.)
fn remove_overridden(el: &mut Element, kind: Discriminant<Prop>) {
    el.dyn_props.retain(|p| setter_kind(p) != Some(kind));
}

/// Push a static prop that overrides every earlier setter of the same prop,
/// static or reactive.
pub(crate) fn push_static_prop(el: &mut Element, prop: Prop) {
    remove_overridden(el, discriminant(&prop));
    el.props.push(prop);
}

/// Push a reactive prop that overrides every earlier setter of the same
/// prop. `kind` is a sample of the prop `f` produces.
pub(crate) fn push_dyn_prop(el: &mut Element, kind: Prop, f: impl Fn() -> Prop + 'static) {
    let kind = discriminant(&kind);
    remove_overridden(el, kind);
    let key = Rc::new(Cell::new(0usize));
    let setter: Setter = Rc::new({
        let key = key.clone();
        move || {
            let key = key.replace(0);
            if key != 0 {
                SETTER_KINDS.with(|k| k.borrow_mut().by_address.remove(&key));
            }
            f()
        }
    });
    key.set(address(&setter));
    SETTER_KINDS.with(|k| {
        let mut k = k.borrow_mut();
        if k.by_address.len() >= k.prune_at {
            k.by_address.retain(|_, (weak, _)| weak.strong_count() > 0);
            k.prune_at = (k.by_address.len() * 2).max(64);
        }
        k.by_address
            .insert(address(&setter), (Rc::downgrade(&setter), kind));
    });
    el.dyn_props.push(setter);
}

/// Push a colour prop onto `el`: static when the colour needs no theme
/// (`Rgba`, `System`), else reactive through the theme and appearance.
/// Either way it overrides earlier setters of the same prop.
pub(crate) fn push_color_prop(el: &mut Element, color: Color, make: fn(ColorValue) -> Prop) {
    match color.as_static() {
        Some(value) => push_static_prop(el, make(value)),
        None => {
            let theme = LazyTheme::default();
            push_dyn_prop(el, make(SAMPLE), move || make(theme.get().resolve(color)));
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
    push_dyn_prop(el, make(SAMPLE), prop);
}

/// Any colour, to learn which prop a colour setter produces.
const SAMPLE: ColorValue = ColorValue::Rgba(Rgba::rgb(0, 0, 0));

// ---------------------------------------------------------------------------
// App and subtree themes

impl App {
    /// Set the app's theme: a [`Theme`], a `Signal<Theme>` (switch themes
    /// by setting it), a `Memo<Theme>`, or a [`ThemeSource::computed`]
    /// closure. Without one, the app uses [`Theme::system`]. If called more
    /// than once, the last call wins.
    ///
    /// Call this **after** adding the windows: it applies to the windows the
    /// app has when it is called.
    pub fn theme(mut self, theme: impl Into<ThemeSource>) -> Self {
        debug_assert!(
            !self.windows.is_empty(),
            "App::theme applies to the windows added so far; call it after App::window"
        );
        let source = theme.into();
        for window in &mut self.windows {
            let build = window.builder.clone();
            let source = source.clone();
            window.builder = Rc::new(move || {
                // The builder runs in the window's scope, so the theme is
                // provided to everything the window builds. A later
                // `App::theme` wraps this builder and runs first, so a theme
                // already provided here is the later one: keep it.
                if !provides_context_here::<ThemeContext>() {
                    let reader = source.reader(nearest_reader);
                    provide_context(ThemeContext(reader));
                }
                build()
            });
        }
        self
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
/// A `ThemeScope` is not a view of its own and adds nothing to layout: it
/// returns its child, laid out exactly as it would be without the scope.
/// (It works by attaching the theme to the child's reactive props and to
/// the builders of any `Dyn` or keyed list inside it.)
///
/// Colours, text roles and other reactive props inside `child` resolve
/// through the scope's theme even though `child` is built before the scope
/// exists: they look the theme up when they are mounted. Code that reads the
/// theme *while building* (calling [`use_theme`] or [`use_control_style`]
/// directly) sees the theme where it runs, so build such children inside
/// the scope with [`ThemeScope::new_with`] or [`ThemeScope::modify_with`].
/// Effects created while building those belong to the scope: they resolve
/// its theme on every run and are disposed with the part of the tree the
/// scope is mounted in. Effects a pre-built child created are not inside
/// the scope.
///
/// A scope finds the theme around it (for [`ThemeScope::modify`] and
/// computed themes) where it is mounted, so scopes nest however they are
/// built.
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

/// One `ThemeScope` once converted to a view.
struct ScopeState {
    theme: ScopeTheme,
    /// The theme around the scope, recorded where it is mounted (see
    /// [`ScopeState::mounted`]).
    around: OnceCell<ThemeReader>,
    /// For a `_with` scope, until it is mounted: the theme around the code
    /// that built it, and a signal set at mount so that reads made before
    /// then re-run against the real surroundings.
    early: OnceCell<(ThemeReader, Signal<bool>)>,
    /// The reactive scope a `_with` build ran in, adopted at mount by the
    /// scope the view is mounted in.
    build_scope: Cell<Option<crate::reactive::Scope>>,
}

impl ScopeState {
    fn new(theme: ScopeTheme) -> Rc<Self> {
        Rc::new(ScopeState {
            theme,
            around: OnceCell::new(),
            early: OnceCell::new(),
            build_scope: Cell::new(None),
        })
    }

    fn around(&self) -> ThemeReader {
        if let Some(around) = self.around.get() {
            return around.clone();
        }
        match self.early.get() {
            Some((early, mounted)) => {
                mounted.get();
                early.clone()
            }
            None => nearest_reader(),
        }
    }

    fn with<R>(&self, f: impl FnOnce(&Theme) -> R) -> R {
        match &self.theme {
            ScopeTheme::Replace(source) => source.reader(|| self.around()).with(f),
            ScopeTheme::Modify(edit) => {
                let mut theme = self.around().with(Theme::clone);
                edit(&mut theme);
                f(&theme)
            }
        }
    }

    /// Called from inside the scope's subtree as it is mounted, before the
    /// scope is made current: the nearest theme now is the one around the
    /// scope, and `owner` is the reactive scope the subtree is mounted in.
    /// Runs once; later calls (re-runs, rebuilds) do nothing.
    fn mounted(&self, owner: Option<crate::reactive::Scope>) {
        if self.around.get().is_some() {
            return;
        }
        let _ = self.around.set(nearest_reader());
        if let Some(build) = self.build_scope.take() {
            adopt_scope(build, owner);
        }
        if let Some((_, mounted)) = self.early.get() {
            mounted.set(true);
        }
    }
}

impl From<ThemeScope> for View {
    fn from(scope: ThemeScope) -> View {
        let state = ScopeState::new(scope.theme);
        let mut view = match scope.child {
            ScopeChild::Built(view) => view,
            ScopeChild::Build(build) => {
                // Build in a reactive scope of the scope's own that provides
                // its theme, so effects created here resolve it on every
                // run; the scope is adopted where the view is mounted.
                let early = nearest_reader();
                let (build_scope, mut view) = create_scope(|| {
                    let _ = state.early.set((early, signal(false)));
                    provide_context(ThemeContext(ThemeReader::Scope(state.clone())));
                    let _active = ActiveScope::enter(ThemeReader::Scope(state.clone()));
                    build()
                });
                state.build_scope.set(Some(build_scope));
                if !has_mount_hook(&view) {
                    add_mount_hook(&mut view);
                }
                view
            }
        };
        attach_scope(&mut view, &state);
        view
    }
}

/// Whether the runtime treats elements of `kind` as layout-only, without a
/// native widget (and so never runs their dynamic props).
fn is_virtual(kind: ElementKind) -> bool {
    matches!(
        kind,
        ElementKind::Column | ElementKind::Row | ElementKind::Spacer
    )
}

/// Whether something in `view` runs at mount that [`attach_scope`] can hook:
/// a dynamic prop on a native element, a `Dyn` or a keyed list.
fn has_mount_hook(view: &View) -> bool {
    match &view.node {
        ViewNode::Element(el) => {
            (!is_virtual(el.kind) && !el.dyn_props.is_empty())
                || el.children.iter().any(has_mount_hook)
        }
        ViewNode::Dyn(_) | ViewNode::Keyed(_) => true,
    }
}

/// Give a fully static view something that runs at mount: a dynamic copy
/// of a static prop on its first native element. It yields the value the
/// widget already has, so it costs no mutation. A view with no native
/// element that has a prop is left alone: its `_with` scope then stays
/// owned by the scope it was built in.
fn add_mount_hook(view: &mut View) -> bool {
    let ViewNode::Element(el) = &mut view.node else {
        return false;
    };
    if !is_virtual(el.kind) {
        let editable = matches!(
            el.kind,
            ElementKind::TextInput | ElementKind::TextArea | ElementKind::SecureInput
        );
        // Editable text is excluded: the runtime tracks it separately.
        if let Some(prop) = el
            .props
            .iter()
            .find(|p| !(editable && matches!(p, Prop::Text(_))))
            .cloned()
        {
            el.dyn_props.push(Rc::new(move || prop.clone()));
            return true;
        }
    }
    el.children.iter_mut().any(add_mount_hook)
}

/// Make `state`'s theme the nearest one for everything in `view`:
///
/// * an element's reactive props evaluate with the scope active;
/// * a `Dyn` or keyed list provides the scope's theme as reactive context
///   in the scope its content is built and mounted in, which also covers
///   everything it builds later.
///
/// Each of those first runs at mount, where it also tells the scope where
/// it is mounted ([`ScopeState::mounted`]). Static parts of the tree are
/// walked once, here; nothing is added to the tree.
fn attach_scope(view: &mut View, state: &Rc<ScopeState>) {
    match &mut view.node {
        ViewNode::Element(el) => {
            for prop in &mut el.dyn_props {
                let inner = prop.clone();
                let state = state.clone();
                *prop = Rc::new(move || {
                    // A prop effect runs in the scope that mounted it.
                    state.mounted(current_scope());
                    let _active = ActiveScope::enter(ThemeReader::Scope(state.clone()));
                    inner()
                });
            }
            for child in &mut el.children {
                attach_scope(child, state);
            }
        }
        ViewNode::Dyn(dv) => {
            let inner = dv.builder.clone();
            let state = state.clone();
            dv.builder = Rc::new(move || {
                enter_rebuild(&state);
                inner()
            });
        }
        ViewNode::Keyed(kv) => {
            kv.driver = Rc::new(RefCell::new(ScopedDriver {
                inner: kv.driver.clone(),
                state: state.clone(),
            }));
        }
    }
}

/// Start a `Dyn` or keyed rebuild inside `state`'s scope. A rebuild runs in
/// a fresh reactive scope whose parent is the one the host was mounted in.
fn enter_rebuild(state: &Rc<ScopeState>) {
    state.mounted(current_scope().and_then(parent_scope));
    provide_context(ThemeContext(ThemeReader::Scope(state.clone())));
}

/// A keyed list inside a `ThemeScope`: provides the scope's theme in the
/// scope its rows are built and mounted in.
struct ScopedDriver {
    inner: Rc<RefCell<dyn KeyedDriver>>,
    state: Rc<ScopeState>,
}

impl KeyedDriver for ScopedDriver {
    fn plan(&mut self) -> Vec<(Option<usize>, View)> {
        enter_rebuild(&self.state);
        self.inner.borrow_mut().plan()
    }
}
