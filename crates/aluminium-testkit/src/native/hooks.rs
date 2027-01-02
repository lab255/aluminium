//! How a backend's test driver supplies the conformance inputs and the
//! accessibility dump, without the backend depending on the test kit.
//!
//! The test kit depends on the backends, so a backend cannot implement a
//! test-kit trait. Instead, a driver offers each capability as an
//! **inherent public method** with the name and parameters below, and the
//! test kit calls it by name. Until a driver has the method, the call
//! resolves to the fallback in [`DriverHooks`], which refuses, so the
//! scenarios that need it fail and are listed as expected failures. Rust
//! resolves an inherent method before a trait method of the same name, so
//! adding the method to the driver is all a backend does; nothing in the
//! test kit changes.
//!
//! | Inherent method on the driver | Used for |
//! |---|---|
//! | `fn a11y_tree(&self) -> String` | [`Step::A11y`](crate::Step::A11y): the platform tree in the [`crate::a11y`] format |
//! | `fn a11y_element(&self, id: WidgetId) -> String` | what a drawn control is to assistive technology: its line of that tree, with the name it gives the control |
//! | `fn key_press(&mut self, window: WindowId, key: Key, modifiers: Modifiers)` | [`Step::Key`](crate::Step::Key), through the platform's key event delivery |
//! | `fn compose_text(&mut self, id: WidgetId, text: &str)` | [`Step::Compose`](crate::Step::Compose): set marked text through the input method path |
//! | `fn commit_composition(&mut self, id: WidgetId, text: &str)` | [`Step::CommitComposition`](crate::Step::CommitComposition) |
//! | `fn cancel_composition(&mut self, id: WidgetId)` | [`Step::CancelComposition`](crate::Step::CancelComposition) |
//! | `fn simulate_scale(&mut self, window: WindowId, scale: f32)` | [`Step::Scale`](crate::Step::Scale) |
//! | `fn simulate_system_appearance(&mut self, appearance: Option<Appearance>)` | [`Step::SystemAppearance`](crate::Step::SystemAppearance) |
//! | `fn respond_to_next_file_dialog(&mut self, response: Option<Vec<PathBuf>>) -> Result<(), String>` | [`Step::RespondToNextFileDialog`](crate::Step::RespondToNextFileDialog): arm one response (`None` cancels), used in order by the next panels; a panel opened with nothing armed is cancelled |
//! | `fn window_scale(&self, window: WindowId) -> f32` | the scale the backend reported to the core; the shadow lays out at it (fallback: 1.0, not an error) |
//! | `fn tooltip(&self, id: WidgetId) -> Option<String>` | [`Field::Tooltip`] |
//! | `fn selectable(&self, id: WidgetId) -> Option<bool>` | [`Field::Selectable`] |
//! | `fn line_limit(&self, id: WidgetId) -> Option<u32>` | [`Field::LineLimit`] (0: no limit) |
//! | `fn truncation(&self, id: WidgetId) -> Option<Truncation>` | [`Field::Truncation`] |
//! | `fn control_size(&self, id: WidgetId) -> Option<ControlSize>` | [`Field::ControlSize`] |
//! | `fn button_style(&self, id: WidgetId) -> Option<ButtonStyle>` | [`Field::ButtonStyle`] |
//! | `fn indeterminate(&self, id: WidgetId) -> Option<bool>` | [`Field::Indeterminate`] |
//! | `fn opacity(&self, id: WidgetId) -> Option<f64>` | [`Field::Opacity`] (or `f32`) |
//! | `fn scroll_bars(&self, id: WidgetId) -> Option<ScrollBars>` | [`Field::ScrollBars`] (asked for the presentations that the backend honours) |
//! | `fn type_in_toolbar_search(&mut self, window: WindowId, item: ToolbarItemId, text: &str) -> Result<(), String>` | [`Step::TypeInToolbarSearch`](crate::Step::TypeInToolbarSearch) on a native toolbar (through the `by_name!` adapter) |
//!
//! The readback hooks return `None` when the property does not apply to
//! the widget's kind, and read the value from the native control, never
//! from what the backend last applied. Each input hook may instead return
//! `Result<(), String>` (`Result<String, String>` for `a11y_tree`) to
//! report that it could not act. The receiver must be
//! exactly as shown (`&self` or `&mut self`): with another receiver the
//! fallback may still win. A method that exists but is never used shows
//! up as its scenarios still failing with the fallback's message
//! ("... has no `key_press`"), never as a silent pass.
//!
//! When the core's `BackendTestDriver` gains these methods (a request to
//! WS-1), this indirection goes away.
//!
//! The #12 inputs (menus, context menus, alerts, pointer, environment)
//! are WS-1D's unified `BackendTestDriver` methods
//! (`choose_menu_item(window, path)`, `respond_to_next_context_menu`,
//! `secondary_click`, `respond_to_next_alert`, `pointer_down`/
//! `pointer_move`/`pointer_up`/`pointer_cancel`, `simulate_environment`),
//! which the backends adopt in wave 4. Their current methods of those
//! names take other parameters on each backend (AppKit's
//! `choose_menu_item(path)`, Win32's `pointer_down(window, (x, y), ...)`),
//! so they cannot be called by name here. Instead each backend's module
//! implements [`DriverHooks::unified_input`] for its driver, forwarding
//! each input to the method the backend has; an input with no backend
//! method refuses with [`missing_unified`]. A multi-path file panel
//! (`Input::RespondToNextFilePanel`) goes to `respond_to_next_file_dialog`,
//! which takes every path on each backend. [`Input::Wake`]
//! needs no method: the backend's own waker delivers it while the runner
//! pumps.

use crate::scenario::{Field, Input};
use aluminium_core::{
    Appearance, ButtonStyle, ControlSize, Key, Modifiers, Truncation, WidgetId, WindowId,
};
use std::path::PathBuf;

/// The fallbacks: each refuses, naming the method the driver lacks.
pub trait DriverHooks {
    fn a11y_element(&self, id: WidgetId) -> Result<String, String> {
        let _ = id;
        Err(missing("a11y_element(&self, WidgetId) -> String"))
    }
    fn a11y_tree(&self) -> Result<String, String> {
        Err(missing("a11y_tree(&self) -> String"))
    }
    fn key_press(
        &mut self,
        window: WindowId,
        key: Key,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        let _ = (window, key, modifiers);
        Err(missing("key_press(&mut self, WindowId, Key, Modifiers)"))
    }
    fn compose_text(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        let _ = (id, text);
        Err(missing("compose_text(&mut self, WidgetId, &str)"))
    }
    fn commit_composition(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        let _ = (id, text);
        Err(missing("commit_composition(&mut self, WidgetId, &str)"))
    }
    fn cancel_composition(&mut self, id: WidgetId) -> Result<(), String> {
        let _ = id;
        Err(missing("cancel_composition(&mut self, WidgetId)"))
    }
    fn simulate_scale(&mut self, window: WindowId, scale: f32) -> Result<(), String> {
        let _ = (window, scale);
        Err(missing("simulate_scale(&mut self, WindowId, f32)"))
    }
    fn simulate_system_appearance(&mut self, appearance: Option<Appearance>) -> Result<(), String> {
        let _ = appearance;
        Err(missing(
            "simulate_system_appearance(&mut self, Option<Appearance>)",
        ))
    }
    fn respond_to_next_file_dialog(
        &mut self,
        response: Option<Vec<PathBuf>>,
    ) -> Result<(), String> {
        let _ = response;
        Err(missing(
            "respond_to_next_file_dialog(&mut self, Option<Vec<PathBuf>>) -> Result<(), String>",
        ))
    }
    /// Not an error: a backend that never reports a scale runs the core at
    /// 1.0.
    fn window_scale(&self, window: WindowId) -> f32 {
        let _ = window;
        1.0
    }
    fn tooltip(&self, id: WidgetId) -> Result<Option<String>, String> {
        let _ = id;
        Err(missing_readback(Field::Tooltip))
    }
    fn selectable(&self, id: WidgetId) -> Result<Option<bool>, String> {
        let _ = id;
        Err(missing_readback(Field::Selectable))
    }
    fn line_limit(&self, id: WidgetId) -> Result<Option<u32>, String> {
        let _ = id;
        Err(missing_readback(Field::LineLimit))
    }
    fn truncation(&self, id: WidgetId) -> Result<Option<Truncation>, String> {
        let _ = id;
        Err(missing_readback(Field::Truncation))
    }
    fn control_size(&self, id: WidgetId) -> Result<Option<ControlSize>, String> {
        let _ = id;
        Err(missing_readback(Field::ControlSize))
    }
    fn button_style(&self, id: WidgetId) -> Result<Option<ButtonStyle>, String> {
        let _ = id;
        Err(missing_readback(Field::ButtonStyle))
    }
    fn indeterminate(&self, id: WidgetId) -> Result<Option<bool>, String> {
        let _ = id;
        Err(missing_readback(Field::Indeterminate))
    }
    fn opacity(&self, id: WidgetId) -> Result<Option<f32>, String> {
        let _ = id;
        Err(missing_readback(Field::Opacity))
    }
    fn scroll_bars(
        &self,
        id: WidgetId,
    ) -> Result<Option<aluminium_core::protocol::ScrollBars>, String> {
        let _ = id;
        Err(missing_readback(Field::ScrollBars))
    }
    /// Type `text` into the native toolbar search field `item` of
    /// `window`, as the user would ([`Step::TypeInToolbarSearch`](crate::Step::TypeInToolbarSearch)).
    /// Not in the core trait (a WS-1 request); the macOS (WS-4D) and GTK
    /// (WS-6D) drivers add it as an inherent method of this signature,
    /// which each backend module's `by_name!` adapter then calls.
    fn type_in_toolbar_search(
        &mut self,
        window: WindowId,
        item: aluminium_core::protocol::ToolbarItemId,
        text: &str,
    ) -> Result<(), String> {
        let _ = (window, item, text);
        Err(missing_unified(TOOLBAR_SEARCH))
    }
    /// The page in web view `id` navigates to `url` itself
    /// ([`Step::WebNavigate`](crate::Step::WebNavigate)). Not in the core
    /// trait (a WS-1 request): a driver offers it by name (Win32's from
    /// WS-5E), and each backend module's `by_name!` adapter calls it.
    fn web_navigate(&mut self, id: WidgetId, url: &str) -> Result<(), String> {
        let _ = (id, url);
        Err(missing_unified("web_navigate(&mut self, WidgetId, &str)"))
    }
    /// The page in web view `id` sets its title, as for [`Self::web_navigate`].
    fn web_set_page_title(&mut self, id: WidgetId, title: &str) -> Result<(), String> {
        let _ = (id, title);
        Err(missing_unified(
            "web_set_page_title(&mut self, WidgetId, &str)",
        ))
    }
    /// The page in web view `id` posts `message` to the app, as for
    /// [`Self::web_navigate`].
    fn web_post_from_page(&mut self, id: WidgetId, message: &str) -> Result<(), String> {
        let _ = (id, message);
        Err(missing_unified(
            "web_post_from_page(&mut self, WidgetId, &str)",
        ))
    }
    /// Record `OpenUrl` instead of launching anything, as for
    /// [`Self::web_navigate`].
    fn intercept_open_url(&mut self) -> Result<(), String> {
        Err(missing_unified("intercept_open_url(&mut self)"))
    }
    /// The URLs `OpenUrl` asked to open since [`Self::intercept_open_url`],
    /// in order (`Vec<String>` or a `Result` of it).
    fn opened_urls(&self) -> Result<Vec<String>, String> {
        Err(aluminium_core::inspect::missing_hook("opened_urls"))
    }
    /// The messages web view `id`'s page received from the app
    /// (`PostWebMessage`), in order, as the driver's bridge logged them.
    /// `None` (the fallback): not read back.
    fn page_messages(&self, id: WidgetId) -> Option<Vec<String>> {
        let _ = id;
        None
    }
    /// The insets `window` reported to its core with
    /// `WindowInsetsChanged`, for a driver that keeps them (Win32 reports
    /// its Fluent caption's, #36). `None` (the fallback): not read back.
    fn reported_window_insets(&self, window: WindowId) -> Option<aluminium_core::WindowInsets> {
        let _ = window;
        None
    }
    /// The WS-1D inputs ([`unified_signature`]): a backend's module
    /// overrides this for its driver, forwarding each input to the method
    /// the backend has, and refusing the rest with [`refuse_unified`].
    fn unified_input(&mut self, input: &Input) -> Result<(), String> {
        refuse_unified(input)
    }
}

/// The refusal of an input the driver has no method for.
pub fn refuse_unified(input: &Input) -> Result<(), String> {
    Err(unified_signature(input)
        .map(missing_unified)
        .unwrap_or_else(|| format!("no driver method for {input:?}")))
}

const MISSING_HOOK: &str = "the test driver has no `";
const MISSING_READBACK: &str = "the test driver cannot read `";

fn missing(signature: &str) -> String {
    format!("{MISSING_HOOK}{signature}` (see aluminium_testkit::native::hooks)")
}

/// The error for a WS-1D input (`aluminium_core::inspect`, wave 4) that
/// the backend has no method to forward to (see
/// [`DriverHooks::unified_input`]).
pub fn missing_unified(signature: &str) -> String {
    format!(
        "{MISSING_HOOK}{signature}` (WS-1D's unified BackendTestDriver method; \
         the backend has no method to forward it to)"
    )
}

/// The error for a hook the driver does not have that is not one of
/// WS-1D's inputs (`click_table_row`): `missing-hook <name>`.
pub fn missing_hook_named(name: &str) -> String {
    missing(name)
}

/// The error of a driver that cannot read `field` back.
pub fn missing_readback(field: Field) -> String {
    format!(
        "{MISSING_READBACK}{field}` back: it has no `{field}(&self, WidgetId)` \
         (see aluminium_testkit::native::hooks)"
    )
}

/// The error for a value the driver cannot read back that is not a
/// [`Field`] of a widget (a window's insets): `missing-readback <name>`.
pub fn missing_readback_named(name: &str) -> String {
    format!("{MISSING_READBACK}{name}` back (see aluminium_testkit::native::hooks)")
}

/// The WS-1D method an input needs, for the inputs that have no test-kit
/// hook (see [`missing_unified`]).
pub fn unified_signature(input: &crate::Input) -> Option<&'static str> {
    use crate::Input;
    Some(match input {
        Input::ChooseMenuItem { .. } => "choose_menu_item(&mut self, WindowId, &[&str])",
        Input::RespondToNextContextMenu(_) => {
            "respond_to_next_context_menu(&mut self, Option<&[&str]>)"
        }
        Input::AdjustAccessibility { .. } => "adjust_accessibility(&mut self, WidgetId, f64)",
        Input::PerformAccessibility { .. } => {
            "perform_accessibility(&mut self, WidgetId, AccessibilityAction)"
        }
        Input::SecondaryClick { .. } => "secondary_click(&mut self, WidgetId, f32, f32)",
        Input::RespondToNextAlert(_) => "respond_to_next_alert(&mut self, AlertResponse)",
        Input::PointerDown { .. } => "pointer_down(&mut self, WindowId, f32, f32, PointerPress)",
        Input::PointerMove { .. } => "pointer_move(&mut self, WindowId, f32, f32, Modifiers)",
        Input::PointerUp { .. } => "pointer_up(&mut self, WindowId, f32, f32, PointerPress)",
        Input::PointerCancel { .. } => "pointer_cancel(&mut self, WindowId)",
        Input::SimulateEnvironment(_) => "simulate_environment(&mut self, Environment)",
        Input::ClickToolbarItem { .. } => "click_toolbar_item(&mut self, WindowId, ToolbarItemId)",
        Input::ClickStatusItem { .. } => {
            "click_status_item(&mut self, StatusItemId, PointerButton)"
        }
        Input::DragSplitDivider { .. } => "drag_split_divider(&mut self, WidgetId, usize, f32)",
        Input::SimulateReopen => "simulate_reopen(&mut self)",
        Input::SimulateQuitRequest => "simulate_quit_request(&mut self)",
        // Not in the core trait yet (a request to WS-1): the names a
        // backend's driver would offer.
        Input::TypeInToolbarSearch { .. } => TOOLBAR_SEARCH,
        Input::WebNavigate { .. } => "web_navigate(&mut self, WidgetId, &str)",
        Input::WebSetPageTitle { .. } => "web_set_page_title(&mut self, WidgetId, &str)",
        Input::WebPostFromPage { .. } => "web_post_from_page(&mut self, WidgetId, &str)",
        Input::InterceptOpenUrl => "intercept_open_url(&mut self)",
        Input::HoldNextContextMenu => "hold_next_context_menu(&mut self)",
        _ => return None,
    })
}

/// Forward a WS-1 Phase D input to the core's [`BackendTestDriver`](aluminium_core::inspect::BackendTestDriver)
/// method for it, for a backend driver that implements the trait (Win32,
/// GTK). `None` for any other input. A toolbar or status item the
/// reference has no native item for (the backend does not declare the
/// capability, so the core composed it from widgets) cannot be clicked
/// natively, and refuses as the missing method.
pub fn forward_phase_d<D: aluminium_core::inspect::BackendTestDriver + ?Sized>(
    driver: &mut D,
    input: &Input,
) -> Option<Result<(), String>> {
    Some(match input {
        Input::AdjustAccessibility { id, value } => driver.adjust_accessibility(*id, *value),
        Input::PerformAccessibility { id, action } => driver.perform_accessibility(*id, *action),
        Input::ClickToolbarItem { window, item, .. } => match item {
            Some(item) => driver.click_toolbar_item(*window, *item),
            None => refuse_unified(input),
        },
        Input::ClickStatusItem { item, button, .. } => match item {
            Some(item) => driver.click_status_item(*item, *button),
            None => refuse_unified(input),
        },
        Input::DragSplitDivider {
            id,
            divider,
            position,
        } => driver.drag_split_divider(*id, *divider, *position),
        Input::SimulateReopen => driver.simulate_reopen(),
        Input::SimulateQuitRequest => driver.simulate_quit_request().map(drop),
        _ => return None,
    })
}

/// The toolbar-search method a driver offers by name
/// ([`DriverHooks::type_in_toolbar_search`]).
const TOOLBAR_SEARCH: &str = "type_in_toolbar_search(&mut self, WindowId, ToolbarItemId, &str)";

/// The adapter for the inputs a driver offers by name, not through the
/// core trait ([`Input::TypeInToolbarSearch`], the web page inputs and
/// [`Input::InterceptOpenUrl`]), in a backend module's
/// [`DriverHooks::unified_input`]. Each call resolves to the driver's
/// inherent method once it has one (returning `()` or a `Result`), and to
/// the refusing [`DriverHooks`] fallback until then. A search field the
/// reference has no native item for (the backend does not declare
/// `toolbars`) refuses as the missing method. `None` for any other input.
macro_rules! by_name {
    ($driver:expr, $input:expr) => {{
        #[allow(unused_imports)]
        use $crate::native::hooks::{DriverHooks as _, HookOutput as _};
        use $crate::scenario::Input;
        match $input {
            Input::TypeInToolbarSearch {
                window,
                item: Some(item),
                text,
                ..
            } => Some(
                $driver
                    .type_in_toolbar_search(*window, *item, text)
                    .into_hook(),
            ),
            other @ Input::TypeInToolbarSearch { item: None, .. } => {
                Some($crate::native::hooks::refuse_unified(other))
            }
            Input::WebNavigate { id, url } => Some($driver.web_navigate(*id, url).into_hook()),
            Input::WebSetPageTitle { id, title } => {
                Some($driver.web_set_page_title(*id, title).into_hook())
            }
            Input::WebPostFromPage { id, message } => {
                Some($driver.web_post_from_page(*id, message).into_hook())
            }
            Input::InterceptOpenUrl => Some($driver.intercept_open_url().into_hook()),
            _ => None,
        }
    }};
}
pub(crate) use by_name;

/// [`TestDriverExt::opened_urls`](crate::TestDriverExt::opened_urls) from
/// a driver's `opened_urls` by name (see [`by_name!`]).
macro_rules! opened_urls_by_name {
    ($driver:expr) => {{
        #[allow(unused_imports)]
        use $crate::native::hooks::{DriverHooks as _, HookOutput as _};
        $driver.opened_urls().into_hook()
    }};
}
pub(crate) use opened_urls_by_name;

/// The hook a fallback's error names (`a11y_tree`, `key_press`, ...).
pub fn missing_hook_name(message: &str) -> Option<&str> {
    let rest = message.strip_prefix(MISSING_HOOK)?;
    let end = rest.find(['(', '`'])?;
    Some(&rest[..end]).filter(|name| !name.is_empty())
}

/// The field a [`missing_readback`] error names.
pub fn missing_readback_field(message: &str) -> Option<&str> {
    let rest = message.strip_prefix(MISSING_READBACK)?;
    let end = rest.find('`')?;
    Some(&rest[..end]).filter(|name| !name.is_empty())
}

/// The canonical text of a read-back value, as [`Step::ExpectField`]
/// compares it.
///
/// [`Step::ExpectField`]: crate::Step::ExpectField
pub trait FieldText {
    fn field_text(&self) -> String;
}

impl FieldText for String {
    fn field_text(&self) -> String {
        self.clone()
    }
}
impl FieldText for bool {
    fn field_text(&self) -> String {
        self.to_string()
    }
}
impl FieldText for u32 {
    fn field_text(&self) -> String {
        self.to_string()
    }
}
impl FieldText for Truncation {
    fn field_text(&self) -> String {
        format!("{self:?}")
    }
}
impl FieldText for ControlSize {
    fn field_text(&self) -> String {
        format!("{self:?}")
    }
}
impl FieldText for f32 {
    fn field_text(&self) -> String {
        crate::headless::opacity_text(*self)
    }
}
impl FieldText for f64 {
    fn field_text(&self) -> String {
        crate::headless::opacity_text(*self as f32)
    }
}
impl FieldText for ButtonStyle {
    fn field_text(&self) -> String {
        format!("{self:?}")
    }
}
impl FieldText for aluminium_core::protocol::ScrollBars {
    fn field_text(&self) -> String {
        format!("{:?}", self.known())
    }
}

/// A hook's readback, as text.
pub fn field_text<T: FieldText>(
    value: Result<Option<T>, String>,
) -> Result<Option<String>, String> {
    value.map(|v| v.map(|v| v.field_text()))
}

/// What a hook may return: nothing (it acted), a value, or a `Result`.
pub trait HookOutput<T> {
    fn into_hook(self) -> Result<T, String>;
}

impl HookOutput<()> for () {
    fn into_hook(self) -> Result<(), String> {
        Ok(())
    }
}

impl HookOutput<String> for String {
    fn into_hook(self) -> Result<String, String> {
        Ok(self)
    }
}

impl<T> HookOutput<T> for Result<T, String> {
    fn into_hook(self) -> Result<T, String> {
        self
    }
}

impl<T> HookOutput<Option<T>> for Option<T> {
    fn into_hook(self) -> Result<Option<T>, String> {
        Ok(self)
    }
}

impl HookOutput<Vec<String>> for Vec<String> {
    fn into_hook(self) -> Result<Vec<String>, String> {
        Ok(self)
    }
}

impl HookOutput<f32> for f32 {
    fn into_hook(self) -> Result<f32, String> {
        Ok(self)
    }
}

/// The hook-backed half of [`TestDriverExt`](crate::TestDriverExt):
/// `input`, `accessibility_dump`, `window_scale` and `read_field`, calling
/// the hooks on the field `$inner` of `self`. It must expand where
/// `$inner` has a concrete type, so that inherent methods are found.
///
/// With `before_input = method`, `input` first offers each input to
/// `self.method(input) -> Option<Result<(), String>>`, which may handle it
/// (`Some`) or pass (`None`).
macro_rules! hooked_methods {
    ($inner:ident) => {
        $crate::native::hooks::hooked_methods!($inner, before_input = __none);
    };
    ($inner:ident, before_input = $before:ident) => {
        fn input(&mut self, input: &$crate::Input) -> Result<(), String> {
            #[allow(unused_imports)]
            use $crate::native::hooks::DriverHooks as _;
            use $crate::native::hooks::HookOutput as _;
            use $crate::Input;
            $crate::native::hooks::hooked_methods!(@before self, input, $before);
            match input {
                Input::Key {
                    window,
                    key,
                    modifiers,
                } => self.$inner.key_press(*window, *key, *modifiers).into_hook(),
                Input::Compose { id, text } => self.$inner.compose_text(*id, text).into_hook(),
                Input::CommitComposition { id, text } => {
                    self.$inner.commit_composition(*id, text).into_hook()
                }
                Input::CancelComposition { id } => self.$inner.cancel_composition(*id).into_hook(),
                Input::Scale { window, scale } => {
                    self.$inner.simulate_scale(*window, *scale).into_hook()
                }
                Input::SystemAppearance(appearance) => self
                    .$inner
                    .simulate_system_appearance(Some(*appearance))
                    .into_hook(),
                // A multi-path panel: every backend's file dialog hook
                // takes every path.
                Input::RespondToNextFileDialog(response) | Input::RespondToNextFilePanel(response) => self
                    .$inner
                    .respond_to_next_file_dialog(response.clone())
                    .into_hook(),
                // The backend's waker delivers `Wake` while the runner
                // pumps; there is nothing to call.
                Input::Wake => Ok(()),
                other => $crate::native::hooks::DriverHooks::unified_input(&mut self.$inner, other),
            }
        }

        fn accessibility_dump(&self) -> Result<String, String> {
            #[allow(unused_imports)]
            use $crate::native::hooks::DriverHooks as _;
            use $crate::native::hooks::HookOutput as _;
            self.$inner.a11y_tree().into_hook()
        }

        fn accessibility_element(
            &self,
            id: aluminium_core::WidgetId,
        ) -> Result<Option<String>, String> {
            #[allow(unused_imports)]
            use $crate::native::hooks::DriverHooks as _;
            use $crate::native::hooks::HookOutput as _;
            match self.$inner.a11y_element(id).into_hook() {
                Err(why) if $crate::native::hooks::missing_hook_name(&why).is_some() => Ok(None),
                line => line.map(Some),
            }
        }

        fn window_scale(&self, window: aluminium_core::WindowId) -> f32 {
            #[allow(unused_imports)]
            use $crate::native::hooks::DriverHooks as _;
            use $crate::native::hooks::HookOutput as _;
            self.$inner.window_scale(window).into_hook().unwrap_or(1.0)
        }

        fn read_field(
            &self,
            id: aluminium_core::WidgetId,
            field: $crate::Field,
        ) -> Result<Option<String>, String> {
            #[allow(unused_imports)]
            use $crate::native::hooks::DriverHooks as _;
            use $crate::native::hooks::{field_text, HookOutput as _};
            use $crate::Field;
            match field {
                Field::Tooltip => field_text(self.$inner.tooltip(id).into_hook()),
                Field::Selectable => field_text(self.$inner.selectable(id).into_hook()),
                Field::LineLimit => field_text(self.$inner.line_limit(id).into_hook()),
                Field::Truncation => field_text(self.$inner.truncation(id).into_hook()),
                Field::ControlSize => field_text(self.$inner.control_size(id).into_hook()),
                Field::ButtonStyle => field_text(self.$inner.button_style(id).into_hook()),
                Field::Indeterminate => field_text(self.$inner.indeterminate(id).into_hook()),
                Field::Opacity => field_text(self.$inner.opacity(id).into_hook()),
                Field::ScrollBars => field_text(self.$inner.scroll_bars(id).into_hook()),
            }
        }
    };
    (@before $self:ident, $input:ident, __none) => {};
    (@before $self:ident, $input:ident, $before:ident) => {
        if let Some(result) = $self.$before($input) {
            return result;
        }
    };
}
pub(crate) use hooked_methods;

#[cfg(test)]
mod tests {
    //! The resolution rule the hooks rely on.

    use super::*;
    use crate::{Input, TestDriverExt, WindowAction, WindowReadback};
    use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
    use std::time::Duration;

    /// A driver that implements two hooks itself.
    #[derive(Default)]
    struct Capable {
        keys: Vec<Key>,
        cancels: usize,
    }
    impl Capable {
        pub fn a11y_tree(&self) -> String {
            "window \"w\"\n".to_string()
        }
        pub fn key_press(&mut self, _: WindowId, key: Key, _: Modifiers) {
            self.keys.push(key);
        }
        pub fn respond_to_next_file_dialog(
            &mut self,
            _: Option<Vec<PathBuf>>,
        ) -> Result<(), String> {
            Err("panels are not supported".into())
        }
        pub fn tooltip(&self, _: WidgetId) -> Option<String> {
            Some("tip".into())
        }
        pub fn control_size(&self, _: WidgetId) -> Option<ControlSize> {
            None
        }
        pub fn window_scale(&self, _: WindowId) -> f32 {
            2.0
        }
    }
    impl DriverHooks for Capable {
        fn unified_input(&mut self, input: &Input) -> Result<(), String> {
            match input {
                Input::PointerCancel { .. } => {
                    self.cancels += 1;
                    Ok(())
                }
                other => refuse_unified(other),
            }
        }
    }

    /// A driver that implements none.
    struct Bare;
    impl DriverHooks for Bare {}

    struct Wrap<D> {
        inner: D,
    }

    macro_rules! ext_for {
        ($ty:ty) => {
            impl BackendTestDriver for Wrap<$ty> {
                fn pump(&mut self, _: Duration) {}
                fn snapshot(&self, _: aluminium_core::WidgetId) -> Option<WidgetSnapshot> {
                    None
                }
                fn perform(&mut self, _: aluminium_core::WidgetId, _: NativeAction) {}
            }
            impl TestDriverExt for Wrap<$ty> {
                fn perform_window(&mut self, _: WindowId, _: &WindowAction) {}
                fn window(&self, _: WindowId) -> WindowReadback {
                    WindowReadback::Unverifiable
                }
                hooked_methods!(inner);
            }
        };
    }
    ext_for!(Capable);
    ext_for!(Bare);

    /// Every input that needs a WS-1D method, with the method's name.
    fn unified_inputs() -> Vec<(Input, &'static str)> {
        use crate::{AlertResponse, PointerPress};
        use aluminium_core::{Environment, PointerButton};
        let press = PointerPress::new(PointerButton::Primary);
        let w = WindowId(1);
        vec![
            (
                Input::ChooseMenuItem {
                    window: w,
                    path: vec!["File".into(), "Save".into()],
                },
                "choose_menu_item",
            ),
            (
                Input::RespondToNextContextMenu(None),
                "respond_to_next_context_menu",
            ),
            (
                Input::SecondaryClick {
                    id: aluminium_core::WidgetId(1),
                    x: 1.0,
                    y: 1.0,
                },
                "secondary_click",
            ),
            (
                Input::RespondToNextAlert(AlertResponse::Dismiss),
                "respond_to_next_alert",
            ),
            (
                Input::PointerDown {
                    window: w,
                    x: 1.0,
                    y: 1.0,
                    press,
                },
                "pointer_down",
            ),
            (
                Input::PointerMove {
                    window: w,
                    x: 1.0,
                    y: 1.0,
                    modifiers: Modifiers::NONE,
                },
                "pointer_move",
            ),
            (
                Input::PointerUp {
                    window: w,
                    x: 1.0,
                    y: 1.0,
                    press,
                },
                "pointer_up",
            ),
            (Input::PointerCancel { window: w }, "pointer_cancel"),
            (
                Input::SimulateEnvironment(Environment::default()),
                "simulate_environment",
            ),
        ]
    }

    #[test]
    fn inherent_methods_win_over_the_fallbacks() {
        let mut capable = Wrap {
            inner: Capable::default(),
        };
        let key = Input::Key {
            window: WindowId(1),
            key: Key::Enter,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(capable.input(&key), Ok(()));
        assert_eq!(capable.inner.keys, [Key::Enter]);
        assert_eq!(capable.accessibility_dump().unwrap(), "window \"w\"\n");
        assert_eq!(
            capable.input(&Input::RespondToNextFileDialog(None)),
            Err("panels are not supported".to_string())
        );
        // A multi-path panel goes to the same hook.
        assert_eq!(
            capable.input(&Input::RespondToNextFilePanel(None)),
            Err("panels are not supported".to_string())
        );
        // A WS-1D input the driver forwards itself.
        assert_eq!(
            capable.input(&Input::PointerCancel {
                window: WindowId(1)
            }),
            Ok(())
        );
        assert_eq!(capable.inner.cancels, 1);
        assert_eq!(capable.window_scale(WindowId(1)), 2.0);
        let id = aluminium_core::WidgetId(1);
        assert_eq!(
            capable.read_field(id, crate::Field::Tooltip),
            Ok(Some("tip".to_string()))
        );
        assert_eq!(capable.read_field(id, crate::Field::ControlSize), Ok(None));
        let error = capable.read_field(id, crate::Field::LineLimit).unwrap_err();
        assert_eq!(missing_readback_field(&error), Some("line_limit"));
        // Not implemented: the fallback refuses.
        let scale = Input::Scale {
            window: WindowId(1),
            scale: 2.0,
        };
        assert!(capable
            .input(&scale)
            .unwrap_err()
            .contains("simulate_scale"));
    }

    #[test]
    fn a_driver_without_hooks_refuses_every_input() {
        let mut bare = Wrap { inner: Bare };
        assert!(bare
            .accessibility_dump()
            .unwrap_err()
            .contains("has no `a11y_tree(&self) -> String`"));
        for input in [
            Input::Key {
                window: WindowId(1),
                key: Key::Tab,
                modifiers: Modifiers::NONE,
            },
            Input::Compose {
                id: aluminium_core::WidgetId(1),
                text: "x".into(),
            },
            Input::CommitComposition {
                id: aluminium_core::WidgetId(1),
                text: "x".into(),
            },
            Input::CancelComposition {
                id: aluminium_core::WidgetId(1),
            },
            Input::Scale {
                window: WindowId(1),
                scale: 2.0,
            },
            Input::SystemAppearance(Appearance::Dark),
            Input::RespondToNextFileDialog(None),
            Input::RespondToNextFilePanel(None),
        ]
        .into_iter()
        .chain(unified_inputs().into_iter().map(|(input, _)| input))
        {
            let error = bare.input(&input).unwrap_err();
            assert!(missing_hook_name(&error).is_some(), "{input:?}: {error}");
        }
        // A wake needs no hook: the backend's waker delivers it.
        assert_eq!(bare.input(&Input::Wake), Ok(()));
        assert_eq!(bare.window_scale(WindowId(1)), 1.0);
        for field in crate::Field::ALL {
            let error = bare
                .read_field(aluminium_core::WidgetId(1), field)
                .unwrap_err();
            assert_eq!(missing_readback_field(&error), Some(field.name()));
        }
    }

    #[test]
    fn the_messages_name_their_hook() {
        let mut bare = Wrap { inner: Bare };
        let name = |input: Input| {
            let error = Wrap { inner: Bare }.input(&input).unwrap_err();
            missing_hook_name(&error).map(str::to_string)
        };
        assert_eq!(
            missing_hook_name(&bare.accessibility_dump().unwrap_err()),
            Some("a11y_tree")
        );
        let _ = &mut bare;
        assert_eq!(
            name(Input::Key {
                window: WindowId(1),
                key: Key::Tab,
                modifiers: Modifiers::NONE,
            })
            .as_deref(),
            Some("key_press")
        );
        assert_eq!(
            name(Input::RespondToNextFileDialog(None)).as_deref(),
            Some("respond_to_next_file_dialog")
        );
        for (input, hook) in unified_inputs() {
            assert_eq!(name(input).as_deref(), Some(hook));
        }
        assert_eq!(missing_hook_name("the driver refused: x"), None);
        assert_eq!(missing_readback_field("expected tooltip"), None);
    }

    /// The toolbar-search adapter calls a driver's own
    /// `type_in_toolbar_search` once it has one (WS-4D, WS-6D), refuses
    /// with the owned missing-hook until then, and refuses a search field
    /// with no native item; other inputs are not its.
    #[test]
    fn the_toolbar_search_adapter_reaches_the_drivers_method() {
        use aluminium_core::protocol::ToolbarItemId;
        struct Lacking;
        impl DriverHooks for Lacking {}
        #[derive(Default)]
        struct Searching(Vec<(WindowId, ToolbarItemId, String)>);
        impl DriverHooks for Searching {}
        impl Searching {
            fn type_in_toolbar_search(
                &mut self,
                window: WindowId,
                item: ToolbarItemId,
                text: &str,
            ) -> Result<(), String> {
                self.0.push((window, item, text.to_string()));
                Ok(())
            }
        }
        let search = |item| Input::TypeInToolbarSearch {
            window: WindowId(1),
            title: "Search".into(),
            item,
            text: "abc".into(),
        };
        let mut driver = Searching::default();
        assert_eq!(
            by_name!(driver, &search(Some(ToolbarItemId(3)))),
            Some(Ok(()))
        );
        assert_eq!(
            driver.0,
            [(WindowId(1), ToolbarItemId(3), "abc".to_string())]
        );
        let mut lacking = Lacking;
        let refused = by_name!(lacking, &search(Some(ToolbarItemId(3))))
            .unwrap()
            .unwrap_err();
        assert_eq!(missing_hook_name(&refused), Some("type_in_toolbar_search"));
        let refused = by_name!(driver, &search(None)).unwrap().unwrap_err();
        assert_eq!(missing_hook_name(&refused), Some("type_in_toolbar_search"));
        assert_eq!(
            driver.0.len(),
            1,
            "no native item: the driver is not called"
        );
        assert_eq!(by_name!(driver, &Input::SimulateReopen), None);
    }

    /// The web page inputs, `OpenUrl` interception and the opened-URLs
    /// readback reach a driver's own methods by name (Win32's from WS-5E,
    /// whichever of `()`, a value or a `Result` they return), and refuse
    /// with the owned missing-hook until it has them.
    #[test]
    fn the_by_name_adapter_reaches_the_web_and_open_url_methods() {
        use aluminium_core::WidgetId;
        struct Lacking;
        impl DriverHooks for Lacking {}
        #[derive(Default)]
        struct Web(Vec<String>, bool);
        impl DriverHooks for Web {}
        impl Web {
            fn web_navigate(&mut self, id: WidgetId, url: &str) -> Result<(), String> {
                self.0.push(format!("{} navigate {url}", id.0));
                Ok(())
            }
            fn web_set_page_title(&mut self, id: WidgetId, title: &str) {
                self.0.push(format!("{} title {title}", id.0));
            }
            fn web_post_from_page(&mut self, id: WidgetId, message: &str) -> Result<(), String> {
                self.0.push(format!("{} post {message}", id.0));
                Ok(())
            }
            fn intercept_open_url(&mut self) -> Result<(), String> {
                self.1 = true;
                Ok(())
            }
            fn opened_urls(&self) -> Vec<String> {
                vec!["https://example.com".into()]
            }
        }
        let id = WidgetId(4);
        let inputs = [
            (
                Input::WebNavigate {
                    id,
                    url: "a.html".into(),
                },
                "web_navigate",
            ),
            (
                Input::WebSetPageTitle {
                    id,
                    title: "T".into(),
                },
                "web_set_page_title",
            ),
            (
                Input::WebPostFromPage {
                    id,
                    message: "hi".into(),
                },
                "web_post_from_page",
            ),
            (Input::InterceptOpenUrl, "intercept_open_url"),
        ];
        let mut web = Web::default();
        let mut lacking = Lacking;
        for (input, hook) in &inputs {
            assert_eq!(by_name!(web, input), Some(Ok(())), "{hook}");
            let refused = by_name!(lacking, input).unwrap().unwrap_err();
            assert_eq!(missing_hook_name(&refused), Some(*hook));
        }
        assert_eq!(web.0, ["4 navigate a.html", "4 title T", "4 post hi"]);
        assert!(web.1, "interception reached the driver");
        assert_eq!(
            opened_urls_by_name!(web),
            Ok(vec!["https://example.com".to_string()])
        );
        let refused = opened_urls_by_name!(lacking).unwrap_err();
        assert_eq!(missing_hook_name(&refused), Some("opened_urls"));
    }
}
