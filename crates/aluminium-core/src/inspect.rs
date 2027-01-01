//! The native backends' test-driver interface.
//!
//! A backend that can be driven by the conformance suite implements
//! [`BackendTestDriver`]: it pumps its native event loop, reads a widget's
//! native state back as a [`WidgetSnapshot`], performs a [`NativeAction`]
//! the way a user would, and offers the inputs and readbacks below, so the
//! resulting events flow through the backend's real event path. The suite
//! runs the same scripted scenario against the headless backend
//! ([`HeadlessUi`](crate::headless::HeadlessUi), which implements every
//! method) and compares.
//!
//! # The driver methods
//!
//! Every method beyond `pump`, `snapshot` and `perform` has a default that
//! refuses with [`missing_hook`]'s message (`the test driver has no
//! `name``), so a backend implements what it supports and a scenario that
//! needs the rest fails visibly instead of passing silently. Inputs must
//! go through the platform's real event delivery where one exists (a
//! synthesized `NSEvent` sent through `NSApplication`, a `SendInput` or
//! posted message, an injected GDK event), never by calling the backend's
//! handlers.
//!
//! | Group | Method |
//! |---|---|
//! | Loop | [`pump`](BackendTestDriver::pump), [`run_for`](BackendTestDriver::run_for) |
//! | Widgets | [`snapshot`](BackendTestDriver::snapshot), [`snapshot_fields`](BackendTestDriver::snapshot_fields), [`perform`](BackendTestDriver::perform), [`cursor`](BackendTestDriver::cursor) |
//! | Windows | [`window_snapshot`](BackendTestDriver::window_snapshot), [`resize_window`](BackendTestDriver::resize_window), [`request_window_close`](BackendTestDriver::request_window_close), [`capture`](BackendTestDriver::capture) |
//! | Keyboard and IME | [`send_key`](BackendTestDriver::send_key), [`ime_compose`](BackendTestDriver::ime_compose), [`ime_commit`](BackendTestDriver::ime_commit), [`ime_cancel`](BackendTestDriver::ime_cancel) |
//! | Pointer | [`pointer_down`](BackendTestDriver::pointer_down), [`pointer_move`](BackendTestDriver::pointer_move), [`pointer_up`](BackendTestDriver::pointer_up), [`pointer_cancel`](BackendTestDriver::pointer_cancel), [`secondary_click`](BackendTestDriver::secondary_click) |
//! | Menus and dialogs | [`choose_menu_item`](BackendTestDriver::choose_menu_item), [`respond_to_next_context_menu`](BackendTestDriver::respond_to_next_context_menu), [`respond_to_next_alert`](BackendTestDriver::respond_to_next_alert), [`respond_to_next_file_panel`](BackendTestDriver::respond_to_next_file_panel) |
//! | System | [`simulate_backing_scale`](BackendTestDriver::simulate_backing_scale), [`simulate_appearance`](BackendTestDriver::simulate_appearance), [`simulate_environment`](BackendTestDriver::simulate_environment), [`simulate_reopen`](BackendTestDriver::simulate_reopen), [`simulate_quit_request`](BackendTestDriver::simulate_quit_request) |
//! | Chrome | [`click_toolbar_item`](BackendTestDriver::click_toolbar_item), [`click_status_item`](BackendTestDriver::click_status_item), [`drag_split_divider`](BackendTestDriver::drag_split_divider) |
//! | Readbacks | [`accessibility_tree`](BackendTestDriver::accessibility_tree), [`clipboard_text`](BackendTestDriver::clipboard_text) |
//! | Tables and grids (wave 6) | [`table_rows`](BackendTestDriver::table_rows), [`table_selection`](BackendTestDriver::table_selection), [`scroll_table`](BackendTestDriver::scroll_table), [`cells`](BackendTestDriver::cells), [`cell_text`](BackendTestDriver::cell_text) |
//! | Frames (wave 6) | [`presented`](BackendTestDriver::presented), [`frame_times`](BackendTestDriver::frame_times) |
//!
//! # Mapping from the wave 2 and 3 driver names
//!
//! The backends grew these as inherent methods under different names, and
//! the test kit calls them through `aluminium_testkit::native::hooks`.
//! Backends rename theirs to the trait's in wave 4; the test kit then
//! drops its hooks. The trait's names deliberately differ from the test
//! kit's hook names, so both can coexist until then.
//!
//! | Trait method | AppKit (`MacosTestDriver`) | GTK (`GtkTestDriver`) | Win32 (`Win32TestDriver`) | Test-kit hook |
//! |---|---|---|---|---|
//! | `send_key(window, key, mods)` | `key_press` | `key_press` | `key_press` | `key_press` |
//! | `ime_compose(id, text)` | `compose_text` | `compose_text` | `compose_text` | `compose_text` |
//! | `ime_commit(id, text)` | `commit_composition` | `commit_composition` | `commit_composition` | `commit_composition` |
//! | `ime_cancel(id)` | `cancel_composition` | `cancel_composition` | `cancel_composition` | `cancel_composition` |
//! | `pointer_down(window, x, y, press)` | `pointer_down_with(window, x, y, button, mods, clicks)` | `pointer_move(id, x, y)` then `pointer_button(b, true)` | `pointer_down(window, (x, y), button, mods)` | — |
//! | `pointer_move(window, x, y, mods)` | `pointer_move(window, x, y)` | `pointer_move(id, x, y)` (widget coordinates) | `pointer_move(window, (x, y), mods)` | — |
//! | `pointer_up(window, x, y, press)` | `pointer_up(window, x, y, button)` | `pointer_button(b, false)` | `pointer_up(window, (x, y), button, mods)` | — |
//! | `pointer_cancel(window)` | — | — | `cancel_pointer()` | — |
//! | `secondary_click(id, x, y)` | `context_click(id, x, y, false)` | `secondary_click(id)` (centre) | via `pointer_down`/`pointer_up` with `Secondary` | — |
//! | `choose_menu_item(window, path)` | `choose_menu_item(path)` | `choose_menu_item(window, path)` | `choose_menu_item(window, path)` | — |
//! | `respond_to_next_context_menu(path)` | `respond_to_next_context_menu(Option<Vec<String>>)` | `choose_context_menu_item(path)` after it opens | `respond_to_next_context_menu(Option<&[&str]>)` | — |
//! | `respond_to_next_alert(response)` | `respond_to_next_alert(button)`, `respond_to_next_alert_with_key(key)` | `respond_to_alert(id, button)` after it opens | `respond_to_next_alert(button)` | — |
//! | `respond_to_next_file_panel(paths)` | `respond_to_next_file_dialog` | `respond_to_next_file_dialog`, `cancel_file_dialogs` | `respond_to_next_file_dialog`, `cancel_file_dialogs` | `respond_to_next_file_dialog` |
//! | `simulate_backing_scale(window, scale)` | `simulate_scale` | `simulate_scale` | `simulate_scale` | `simulate_scale` |
//! | `simulate_appearance(appearance)` | `simulate_system_appearance` | `simulate_system_appearance` | `simulate_system_appearance` | `simulate_system_appearance` |
//! | `simulate_environment(env)` | `simulate_environment` | — | `simulate_environment` | — |
//! | `window_snapshot(window).scale` | `window_scale` | `window_scale` | `window_scale` | `window_scale` |
//! | `window_snapshot(window)` | test kit `TestDriverExt::window` | same | same | `window` |
//! | `resize_window`, `request_window_close` | test kit `TestDriverExt::perform_window` | same | same | `perform_window` |
//! | `run_for(duration)` | `run_for` | test kit `advance` | test kit `advance` | `advance` |
//! | `accessibility_tree()` | `a11y_tree` | `a11y_tree` | `a11y_tree` | `a11y_tree` |
//! | `capture(window)` | — | `capture(window) -> Option<Capture>` | — | — |
//! | `cursor(id)` | `cursor(id) -> NSCursor` | `cursor(id) -> CSS name` | `cursor_at(window, point)` at the widget's centre | — |
//! | `snapshot(id).tooltip` and the other [`SnapshotFields`] | `tooltip`, `selectable`, `line_limit`, `truncation`, `control_size`, `button_style`, `indeterminate` | same | same | same names |
//!
//! # Polish tags
//!
//! Components tag their widgets with a semantic role for polish assertions
//! (`.polish_tag("form.label")`, `"form.control"`, `"list.row"`,
//! `"empty_state.title"`). The tag is core-only metadata: it never goes on
//! the wire, to a backend or to assistive technology. Read it through the
//! core — [`UiCore::polish_tag`](crate::UiCore::polish_tag),
//! [`UiCore::widgets_with_polish_tag`](crate::UiCore::widgets_with_polish_tag),
//! [`HeadlessUi::find_by_polish_tag`](crate::headless::HeadlessUi::find_by_polish_tag)
//! — and in [`WidgetSnapshot::polish_tag`], which `HeadlessUi` fills and
//! the test kit fills for native drivers from the core.
//!
//! New in Phase D, with no backend method yet: `click_toolbar_item`,
//! `click_status_item`, `drag_split_divider`, `simulate_reopen`,
//! `simulate_quit_request`, `clipboard_text`, and the snapshot's
//! `first_baseline` and `alignment_rect`.

use crate::protocol::{
    Appearance, ButtonStyle, CellCursor, CellPaint, CellSpan, ControlSize, CursorKind, DateTime,
    Environment, Key, Modifiers, PointerButton, Rect, Rgba, RowId, RowRange, StatusItemId,
    ToolbarItemId, Truncation, WidgetId, WidgetKind, WindowId, WindowInsets,
};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// A widget's state as read back from the native toolkit.
///
/// Fields that don't apply to the widget's kind are `None` (or `false`). The
/// struct is `#[non_exhaustive]`: build one with [`WidgetSnapshot::new`] and
/// assign the fields that apply.
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct WidgetSnapshot {
    pub kind: WidgetKind,
    /// The native frame in logical points, relative to the widget's native
    /// parent (the same space as `SetFrame`).
    pub frame: Rect,
    /// Visible or edited text: a label's or button's text, an input's value.
    pub text: Option<String>,
    pub enabled: bool,
    /// Checkbox and switch state.
    pub checked: Option<bool>,
    /// Slider, progress bar and number input value.
    pub value: Option<f64>,
    /// Select and radio group selection index.
    pub selected: Option<usize>,
    pub hidden: bool,
    pub focused: bool,
    /// The accessibility role the platform reports, in the platform's own
    /// vocabulary (for example `AXButton`).
    pub a11y_role: Option<String>,
    /// The accessibility label the platform reports.
    pub a11y_label: Option<String>,
    /// The tooltip the platform shows (`None`: none, or not readable; see
    /// [`BackendTestDriver::snapshot_fields`] for which fields a driver
    /// reads).
    pub tooltip: Option<String>,
    /// Whether a label's text can be selected.
    pub selectable: Option<bool>,
    /// A label's line limit (0: none).
    pub line_limit: Option<u32>,
    pub truncation: Option<Truncation>,
    pub control_size: Option<ControlSize>,
    pub button_style: Option<ButtonStyle>,
    /// Whether a progress bar is indeterminate.
    pub indeterminate: Option<bool>,
    /// The y of the control's first text baseline, in the frame's
    /// coordinate space (the same space as `frame`), as the platform lays
    /// the text out.
    pub first_baseline: Option<f32>,
    /// The control's alignment rect (its visible bounds, without bezel
    /// overhang or text-cell insets), in the frame's coordinate space.
    pub alignment_rect: Option<Rect>,
    /// The component's polish tag (`.polish_tag("form.label")`): core-only
    /// metadata the backend never sees. A native driver leaves it `None`;
    /// the test kit fills it from [`UiCore::polish_tag`](crate::UiCore::polish_tag),
    /// so polish assertions find "every form label" on any backend.
    pub polish_tag: Option<&'static str>,
}

impl WidgetSnapshot {
    /// A snapshot of an enabled, visible, unfocused widget with no
    /// kind-specific state.
    pub fn new(kind: WidgetKind, frame: Rect) -> Self {
        Self {
            kind,
            frame,
            text: None,
            enabled: true,
            checked: None,
            value: None,
            selected: None,
            hidden: false,
            focused: false,
            a11y_role: None,
            a11y_label: None,
            tooltip: None,
            selectable: None,
            line_limit: None,
            truncation: None,
            control_size: None,
            button_style: None,
            indeterminate: None,
            first_baseline: None,
            alignment_rect: None,
            polish_tag: None,
        }
    }
}

/// A user action a test driver performs on a native widget. The backend
/// performs it through the native control (or the closest native
/// equivalent), so the events it causes take the same path as a real user's.
///
/// Every action targets a widget. Window-level actions are driver methods
/// ([`BackendTestDriver::resize_window`],
/// [`BackendTestDriver::request_window_close`]).
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub enum NativeAction {
    /// Activate a button or clickable surface.
    Click,
    /// Replace an input's or text area's contents, as if typed.
    SetText(String),
    /// Press Enter in a text input.
    Submit,
    /// Flip a checkbox or switch.
    Toggle,
    /// Move a slider, or type and commit a number-input value.
    SetValue(f64),
    /// Click a number input's up (`true`) or down (`false`) arrow, or press
    /// the arrow key that moves a slider with a `Prop::Step` by one.
    Step(bool),
    /// Pick an option in a select or radio group.
    Select(usize),
    /// Move the pointer into (`true`) or out of (`false`) a hoverable
    /// surface.
    Hover(bool),
    /// Give the widget keyboard focus.
    Focus,
    /// Choose a date, a time or both in a date picker, as a click on a day
    /// or a stepped part does.
    SetDate(DateTime),
    /// Choose a colour in a colour well's panel; `committed` once the pick
    /// ends (a drag was let go of), and not while it goes on.
    SetColor { color: Rgba, committed: bool },
}

/// Which optional [`WidgetSnapshot`] fields a driver reads from the native
/// toolkit. A field the driver does not read is always `None`; one it
/// reads is `None` only when it does not apply to the widget's kind.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct SnapshotFields(u16);

impl SnapshotFields {
    pub const NONE: SnapshotFields = SnapshotFields(0);
    pub const TOOLTIP: SnapshotFields = SnapshotFields(1);
    pub const SELECTABLE: SnapshotFields = SnapshotFields(1 << 1);
    pub const LINE_LIMIT: SnapshotFields = SnapshotFields(1 << 2);
    pub const TRUNCATION: SnapshotFields = SnapshotFields(1 << 3);
    pub const CONTROL_SIZE: SnapshotFields = SnapshotFields(1 << 4);
    pub const BUTTON_STYLE: SnapshotFields = SnapshotFields(1 << 5);
    pub const INDETERMINATE: SnapshotFields = SnapshotFields(1 << 6);
    pub const FIRST_BASELINE: SnapshotFields = SnapshotFields(1 << 7);
    pub const ALIGNMENT_RECT: SnapshotFields = SnapshotFields(1 << 8);
    pub const ALL: SnapshotFields = SnapshotFields((1 << 9) - 1);

    pub const fn contains(self, other: SnapshotFields) -> bool {
        self.0 & other.0 == other.0
    }
}

impl std::ops::BitOr for SnapshotFields {
    type Output = SnapshotFields;
    fn bitor(self, rhs: SnapshotFields) -> SnapshotFields {
        SnapshotFields(self.0 | rhs.0)
    }
}

/// A window's state as read back from the native toolkit.
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct WindowSnapshot {
    pub title: String,
    /// Content-area size in logical points.
    pub width: f32,
    pub height: f32,
    /// The window is open and visible.
    pub open: bool,
    /// Device pixels per logical point.
    pub scale: f32,
    /// The area the title bar and window buttons cover.
    pub insets: WindowInsets,
}

impl WindowSnapshot {
    /// An open window at scale 1 with no insets.
    pub fn new(title: impl Into<String>, width: f32, height: f32) -> Self {
        Self {
            title: title.into(),
            width,
            height,
            open: true,
            scale: 1.0,
            insets: WindowInsets::ZERO,
        }
    }
}

/// A window's pixels, read back by [`BackendTestDriver::capture`]: 8-bit
/// sRGB RGBA, not premultiplied, rows top to bottom, `width × height × 4`
/// bytes, at the window's backing scale.
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct WindowCapture {
    /// In device pixels.
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl WindowCapture {
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        assert_eq!(
            rgba.len(),
            width as usize * height as usize * 4,
            "a capture holds width × height RGBA pixels"
        );
        Self {
            width,
            height,
            rgba,
        }
    }
}

/// A pointer button press for [`BackendTestDriver::pointer_down`] and
/// [`BackendTestDriver::pointer_up`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct PointerPress {
    pub button: PointerButton,
    pub modifiers: Modifiers,
    /// 1 for a single press, 2 for the second press of a double click.
    pub click_count: u32,
}

impl PointerPress {
    /// A single press of `button` with no modifiers.
    pub fn new(button: PointerButton) -> Self {
        Self {
            button,
            modifiers: Modifiers::NONE,
            click_count: 1,
        }
    }

    pub fn modifiers(mut self, modifiers: Modifiers) -> Self {
        self.modifiers = modifiers;
        self
    }

    pub fn click_count(mut self, click_count: u32) -> Self {
        self.click_count = click_count;
        self
    }
}

/// How the driver answers the next alert, for
/// [`BackendTestDriver::respond_to_next_alert`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum AlertResponse {
    /// Click the button at this index into the alert's buttons as sent.
    Button(usize),
    /// Press this key in the alert (Return for the default button, Escape
    /// for the cancel button). A key that does not end the alert, such as
    /// Return with no default button, leaves it up.
    Key(Key),
    /// Dismiss the alert as a user does, with Escape: it answers with its
    /// `Cancel`-role button if it has one, and closes without a button
    /// (`None`) otherwise.
    Dismiss,
}

/// What a driver method returns: `Err` explains why it could not act.
pub type DriverResult<T = ()> = Result<T, String>;

/// The error of a driver that lacks the method `name`. The test kit
/// recognises the prefix and lists the scenario as needing that method.
pub fn missing_hook(name: &str) -> String {
    format!("the test driver has no `{name}`")
}

/// Drives a real backend for conformance tests. See the
/// [module documentation](self) for the methods and their mapping from the
/// backends' earlier names.
///
/// Coordinates are logical points with a top-left origin: window methods
/// take positions in the window's content area, widget methods relative to
/// the widget's frame origin. Call [`pump`](Self::pump) after an input to
/// let its events and mutation batches settle.
pub trait BackendTestDriver {
    /// Run the native event loop until it is idle or `max` has elapsed.
    fn pump(&mut self, max: Duration);

    /// Read a widget's native state, or `None` if no native widget has this
    /// id.
    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot>;

    /// Perform a user action on a widget. Call [`BackendTestDriver::pump`]
    /// afterwards to let the resulting events and mutation batches settle.
    fn perform(&mut self, id: WidgetId, action: NativeAction);

    /// Which optional snapshot fields [`snapshot`](Self::snapshot) reads.
    fn snapshot_fields(&self) -> SnapshotFields {
        SnapshotFields::NONE
    }

    /// Run the event loop for the whole of `duration`, so timers fire on
    /// their own. The default pumps repeatedly until it has elapsed.
    fn run_for(&mut self, duration: Duration) {
        let end = Instant::now() + duration;
        loop {
            let now = Instant::now();
            if now >= end {
                break;
            }
            self.pump(end - now);
        }
    }

    // ---- windows ----------------------------------------------------------

    /// Read a window back, or `None` if the driver cannot (or there is no
    /// such window: a closed window reads back with `open: false`).
    fn window_snapshot(&self, window: WindowId) -> Option<WindowSnapshot> {
        let _ = window;
        None
    }

    /// Resize the window's content area as the user would (the backend
    /// then reports `WindowResized`).
    fn resize_window(&mut self, window: WindowId, width: f32, height: f32) -> DriverResult {
        let _ = (window, width, height);
        Err(missing_hook("resize_window"))
    }

    /// Ask to close the window as its close button does.
    fn request_window_close(&mut self, window: WindowId) -> DriverResult {
        let _ = window;
        Err(missing_hook("request_window_close"))
    }

    /// The window's content as rendered, or `None` if the driver cannot
    /// read pixels back.
    fn capture(&self, window: WindowId) -> Option<WindowCapture> {
        let _ = window;
        None
    }

    // ---- keyboard and IME ------------------------------------------------

    /// Press and release `key` with `modifiers` in `window`, delivered to
    /// whatever has focus.
    fn send_key(&mut self, window: WindowId, key: Key, modifiers: Modifiers) -> DriverResult {
        let _ = (window, key, modifiers);
        Err(missing_hook("send_key"))
    }

    /// Set marked (uncommitted) text in input `id` through the input-method
    /// path. Until it is committed or cancelled, keys go to the simulated
    /// input method and are consumed.
    fn ime_compose(&mut self, id: WidgetId, text: &str) -> DriverResult {
        let _ = (id, text);
        Err(missing_hook("ime_compose"))
    }

    /// Commit `text`, ending the composition.
    fn ime_commit(&mut self, id: WidgetId, text: &str) -> DriverResult {
        let _ = (id, text);
        Err(missing_hook("ime_commit"))
    }

    /// Cancel the composition (the backend reports
    /// `TextEdit::cancelled(true)`).
    fn ime_cancel(&mut self, id: WidgetId) -> DriverResult {
        let _ = id;
        Err(missing_hook("ime_cancel"))
    }

    // ---- pointer -----------------------------------------------------------

    /// Press a button at `(x, y)` in `window`.
    fn pointer_down(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        press: PointerPress,
    ) -> DriverResult {
        let _ = (window, x, y, press);
        Err(missing_hook("pointer_down"))
    }

    /// Move the pointer to `(x, y)` in `window`: a drag while a button is
    /// held, a hover otherwise.
    fn pointer_move(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        modifiers: Modifiers,
    ) -> DriverResult {
        let _ = (window, x, y, modifiers);
        Err(missing_hook("pointer_move"))
    }

    /// Release a button at `(x, y)` in `window`.
    fn pointer_up(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        press: PointerPress,
    ) -> DriverResult {
        let _ = (window, x, y, press);
        Err(missing_hook("pointer_up"))
    }

    /// End the pointer capture in `window` as the system does when it takes
    /// over a gesture (the capturing widget gets `Cancel`).
    fn pointer_cancel(&mut self, window: WindowId) -> DriverResult {
        let _ = window;
        Err(missing_hook("pointer_cancel"))
    }

    /// A secondary (right) click at `(x, y)` relative to widget `id`'s
    /// frame: asks for its context menu.
    fn secondary_click(&mut self, id: WidgetId, x: f32, y: f32) -> DriverResult {
        let _ = (id, x, y);
        Err(missing_hook("secondary_click"))
    }

    /// The cursor the platform shows over widget `id`, as a
    /// [`CursorKind`].
    fn cursor(&self, id: WidgetId) -> DriverResult<Option<CursorKind>> {
        let _ = id;
        Err(missing_hook("cursor"))
    }

    // ---- menus and dialogs ----------------------------------------------

    /// Choose a menu-bar item by its titles (menu, submenus, item), as a
    /// click does. A disabled item does nothing (an error).
    fn choose_menu_item(&mut self, window: WindowId, path: &[&str]) -> DriverResult {
        let _ = (window, path);
        Err(missing_hook("choose_menu_item"))
    }

    /// Arm the answer to the next context menu: the titles of the item to
    /// choose (submenus, then the item), or `None` to dismiss it. Answers
    /// are used in order; a menu shown with none armed is dismissed.
    fn respond_to_next_context_menu(&mut self, path: Option<Vec<String>>) -> DriverResult {
        let _ = path;
        Err(missing_hook("respond_to_next_context_menu"))
    }

    /// Arm the answer to the next alert. Answers are used in order; an
    /// alert shown with none armed is dismissed.
    fn respond_to_next_alert(&mut self, response: AlertResponse) -> DriverResult {
        let _ = response;
        Err(missing_hook("respond_to_next_alert"))
    }

    /// Arm the answer to the next file panel: the chosen paths, or `None`
    /// to cancel. A panel shown with none armed is cancelled.
    fn respond_to_next_file_panel(&mut self, paths: Option<Vec<PathBuf>>) -> DriverResult {
        let _ = paths;
        Err(missing_hook("respond_to_next_file_panel"))
    }

    // ---- system ------------------------------------------------------------

    /// Report `scale` as the window's backing scale, as moving it to such a
    /// display would.
    fn simulate_backing_scale(&mut self, window: WindowId, scale: f32) -> DriverResult {
        let _ = (window, scale);
        Err(missing_hook("simulate_backing_scale"))
    }

    /// Report `appearance` as the system's and hold it until called with
    /// `None`, which returns to the real one.
    fn simulate_appearance(&mut self, appearance: Option<Appearance>) -> DriverResult {
        let _ = appearance;
        Err(missing_hook("simulate_appearance"))
    }

    /// Report `environment` as the platform's and hold it until called with
    /// `None`.
    fn simulate_environment(&mut self, environment: Option<Environment>) -> DriverResult {
        let _ = environment;
        Err(missing_hook("simulate_environment"))
    }

    /// Ask the app to reopen, as clicking its Dock icon does (`Reopen`).
    fn simulate_reopen(&mut self) -> DriverResult {
        Err(missing_hook("simulate_reopen"))
    }

    /// Ask the app to quit as the platform does (`QuitRequested`). Returns
    /// whether it quit.
    fn simulate_quit_request(&mut self) -> DriverResult<bool> {
        Err(missing_hook("simulate_quit_request"))
    }

    // ---- chrome ------------------------------------------------------------

    /// Click toolbar item `item` of `window`.
    fn click_toolbar_item(&mut self, window: WindowId, item: ToolbarItemId) -> DriverResult {
        let _ = (window, item);
        Err(missing_hook("click_toolbar_item"))
    }

    /// Click status item `id` with `button`.
    fn click_status_item(&mut self, id: StatusItemId, button: PointerButton) -> DriverResult {
        let _ = (id, button);
        Err(missing_hook("click_status_item"))
    }

    /// Drag divider `divider` (0 between the first two panes) of split view
    /// `id` so that it sits `position` points from the split view's leading
    /// edge.
    fn drag_split_divider(&mut self, id: WidgetId, divider: usize, position: f32) -> DriverResult {
        let _ = (id, divider, position);
        Err(missing_hook("drag_split_divider"))
    }

    // ---- readbacks -------------------------------------------------------

    /// The platform accessibility tree, as text in the test kit's
    /// `a11y` format.
    fn accessibility_tree(&self) -> DriverResult<String> {
        Err(missing_hook("accessibility_tree"))
    }

    /// The text on the system clipboard (`None`: no text).
    fn clipboard_text(&self) -> DriverResult<Option<String>> {
        Err(missing_hook("clipboard_text"))
    }

    // ---- tables, grids and frames (wave 6) ------------------------------

    /// The rows table `id` holds now, in index order: what it was given
    /// with `PutRows` and has not released, and the height it keeps for
    /// each.
    fn table_rows(&self, id: WidgetId) -> DriverResult<Vec<TableRowSnapshot>> {
        let _ = id;
        Err(missing_hook("table_rows"))
    }

    /// Set the accessible range of surface `id` to `value` as an assistive
    /// client does, through the platform's accessibility interface
    /// (`accessibilityValue`, UIA `RangeValue`, the AT-SPI Value). `Err`
    /// where that interface refuses it, as for a disabled surface.
    fn adjust_accessibility(&mut self, id: WidgetId, value: f64) -> DriverResult {
        let _ = (id, value);
        Err(missing_hook("adjust_accessibility"))
    }

    /// Ask surface `id` for `action` as an assistive client does, through the
    /// platform's accessibility interface (`accessibilityPerformPress` and
    /// `accessibilitySelected`, UIA `Invoke` and `SelectionItem`, the
    /// AT-SPI Action). `Err` where that interface does not offer it, or
    /// refuses it, as for a disabled surface.
    fn perform_accessibility(
        &mut self,
        id: WidgetId,
        action: crate::protocol::AccessibilityAction,
    ) -> DriverResult {
        let _ = (id, action);
        Err(missing_hook("perform_accessibility"))
    }

    /// Press row `index` of table `id` as assistive technology does
    /// (`Event::RowPressed`), through the platform's accessibility API. `Err`
    /// where that row offers no press, or it may not be done now. Pump
    /// afterwards to see what it caused.
    fn press_table_row(&mut self, id: WidgetId, index: u32) -> DriverResult {
        let _ = (id, index);
        Err(missing_hook("press_table_row"))
    }

    /// Table `id`'s native selection: its ranges at the backend's revision
    /// and its lead row.
    fn table_selection(&self, id: WidgetId) -> DriverResult<TableSelectionSnapshot> {
        let _ = id;
        Err(missing_hook("table_selection"))
    }

    /// Scroll table `id` as the user would (a wheel or a drag of the scroll
    /// bar, through the platform's events) until row `top` is at the top
    /// edge of its viewport.
    fn scroll_table(&mut self, id: WidgetId, top: u32) -> DriverResult {
        let _ = (id, top);
        Err(missing_hook("scroll_table"))
    }

    /// The indexes of the rows table `id` shows in its viewport now, top
    /// to bottom (the logical-row steps' readback, W6-C2).
    fn table_rows_in_view(&self, id: WidgetId) -> DriverResult<Vec<u32>> {
        let _ = id;
        Err(missing_hook("table_rows_in_view"))
    }

    /// Click row `index` of table `id` with `modifiers`, as the user would
    /// (through the platform's events), and let the result settle.
    fn click_table_row(&mut self, id: WidgetId, index: u32, modifiers: Modifiers) -> DriverResult {
        let _ = (id, index, modifiers);
        Err(missing_hook("click_table_row"))
    }

    /// What cell grid `id` shows now: its viewport as the backend holds it.
    fn cells(&self, id: WidgetId) -> DriverResult<CellsSnapshot> {
        let _ = id;
        Err(missing_hook("cells"))
    }

    /// The text cell grid `id` gives assistive technology: its lines
    /// joined with `\n`, without trailing blanks.
    fn cell_text(&self, id: WidgetId) -> DriverResult<String> {
        let _ = id;
        Err(missing_hook("cell_text"))
    }

    /// Each frame drawn of table or cell grid `id` since the last call, in
    /// order: for a table, each visible row's id (or a placeholder), its
    /// position and its title; for a grid, the revision shown. A native
    /// table keeps the last 3,072 frames at least, and no more than 4,096:
    /// ask more often for all of them. The headless reference keeps all.
    fn presented(&mut self, id: WidgetId) -> DriverResult<Vec<PresentedFrame>> {
        let _ = id;
        Err(missing_hook("presented"))
    }

    /// The render duration and presentation time of each frame since the
    /// last call (`WAVE6.md` §1.3). Reported by CI, never gated on.
    ///
    /// Only a native backend measures. The headless reference draws
    /// nothing: its entries say how many frames there were and in what
    /// order, each marked [`FrameTime::synthetic`], and
    /// [`FrameTime::measured`] is `None` for them. A report of render
    /// durations or dropped frames reads `measured`, so it cannot take a
    /// number from the headless backend.
    fn frame_times(&mut self) -> DriverResult<Vec<FrameTime>> {
        Err(missing_hook("frame_times"))
    }
}

/// A row a table holds, for [`BackendTestDriver::table_rows`].
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct TableRowSnapshot {
    pub index: u32,
    pub id: RowId,
    pub height: f32,
    /// The first cell's title. Several rows may have the same.
    pub title: String,
    /// The row's test identifier (`TableRow::identifier`); empty for none.
    pub identifier: String,
    pub enabled: bool,
}

impl TableRowSnapshot {
    /// An enabled row with no identifier.
    pub fn new(index: u32, id: RowId, height: f32, title: impl Into<String>) -> Self {
        Self {
            index,
            id,
            height,
            title: title.into(),
            identifier: String::new(),
            enabled: true,
        }
    }

    pub fn identifier(mut self, identifier: impl Into<String>) -> Self {
        self.identifier = identifier.into();
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// A table's native selection, for [`BackendTestDriver::table_selection`].
#[derive(Clone, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub struct TableSelectionSnapshot {
    pub revision: u64,
    pub ranges: Vec<RowRange>,
    pub lead: Option<u32>,
}

impl TableSelectionSnapshot {
    pub fn new(revision: u64, ranges: Vec<RowRange>, lead: Option<u32>) -> Self {
        Self {
            revision,
            ranges,
            lead,
        }
    }
}

/// A cell grid's viewport as the backend holds it, for
/// [`BackendTestDriver::cells`].
#[derive(Clone, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct CellsSnapshot {
    /// The revision shown.
    pub revision: Option<u64>,
    /// Columns, rows.
    pub size: (u16, u16),
    pub top_line: u64,
    /// Each row's text, a wide character once, blanks as spaces.
    pub rows: Vec<String>,
    /// Each row's paint id per cell.
    pub paints: Vec<Vec<u32>>,
    /// What each paint id the rows use draws, by id.
    pub paint_table: Vec<(u32, CellPaint)>,
    pub cursor: Option<CellCursor>,
    pub selection: Vec<CellSpan>,
}

/// One visible row of a [`PresentedFrame`].
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct PresentedRow {
    pub index: u32,
    /// `None`: a placeholder was drawn.
    pub id: Option<RowId>,
    /// The row's top, from the viewport's top edge.
    pub y: f64,
    pub height: f32,
    /// The first cell's title as drawn; empty for a placeholder.
    pub title: String,
}

impl PresentedRow {
    pub fn new(
        index: u32,
        id: Option<RowId>,
        y: f64,
        height: f32,
        title: impl Into<String>,
    ) -> Self {
        Self {
            index,
            id,
            y,
            height,
            title: title.into(),
        }
    }
}

/// One drawn frame of a table or cell grid, for
/// [`BackendTestDriver::presented`].
#[derive(Clone, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct PresentedFrame {
    /// A table's visible rows, top to bottom.
    pub rows: Vec<PresentedRow>,
    /// A grid's revision shown.
    pub revision: Option<u64>,
}

/// One frame's timing, for [`BackendTestDriver::frame_times`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct FrameTime {
    /// UI-thread time from the start to the end of the frame's work, the
    /// core's included. Zero in a synthetic entry.
    pub render: Duration,
    /// When it reached the screen, from the driver's start. In a synthetic
    /// entry, only its order means anything.
    pub presented: Duration,
    /// Nothing was timed: the entry is for sequencing (the headless
    /// reference).
    pub synthetic: bool,
}

impl FrameTime {
    /// A measured frame.
    pub const fn new(render: Duration, presented: Duration) -> Self {
        Self {
            render,
            presented,
            synthetic: false,
        }
    }

    /// The headless reference's `frame`th frame: no measurement.
    pub const fn sequence(frame: u64) -> Self {
        Self {
            render: Duration::ZERO,
            presented: Duration::from_millis(16 * frame),
            synthetic: true,
        }
    }

    /// `(render, presented)` if they were measured: the only source for a
    /// §1.3 number.
    pub fn measured(&self) -> Option<(Duration, Duration)> {
        (!self.synthetic).then_some((self.render, self.presented))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_defaults_describe_a_plain_enabled_widget() {
        let snapshot = WidgetSnapshot::new(WidgetKind::Button, Rect::new(1.0, 2.0, 3.0, 4.0));
        assert!(snapshot.enabled && !snapshot.hidden && !snapshot.focused);
        assert_eq!(snapshot.text, None);
        assert_eq!(snapshot.checked, None);
    }

    #[test]
    fn driver_trait_is_object_safe() {
        fn _accepts(_: &mut dyn BackendTestDriver) {}
    }

    /// A driver that implements only the three required methods.
    struct Bare;
    impl BackendTestDriver for Bare {
        fn pump(&mut self, _: Duration) {}
        fn snapshot(&self, _: WidgetId) -> Option<WidgetSnapshot> {
            None
        }
        fn perform(&mut self, _: WidgetId, _: NativeAction) {}
    }

    #[test]
    fn unimplemented_methods_refuse_naming_themselves() {
        let mut bare = Bare;
        let w = WindowId(1);
        assert_eq!(
            bare.send_key(w, Key::Enter, Modifiers::NONE),
            Err("the test driver has no `send_key`".to_string())
        );
        assert!(bare
            .accessibility_tree()
            .unwrap_err()
            .contains("`accessibility_tree`"));
        assert!(bare
            .respond_to_next_alert(AlertResponse::Dismiss)
            .unwrap_err()
            .contains("`respond_to_next_alert`"));
        assert_eq!(bare.window_snapshot(w), None);
        // Wave 6's readbacks refuse by name too.
        let t = WidgetId(1);
        assert!(bare.table_rows(t).unwrap_err().contains("`table_rows`"));
        assert!(bare
            .table_selection(t)
            .unwrap_err()
            .contains("`table_selection`"));
        assert!(bare
            .scroll_table(t, 0)
            .unwrap_err()
            .contains("`scroll_table`"));
        assert!(bare.cells(t).unwrap_err().contains("`cells`"));
        assert!(bare.cell_text(t).unwrap_err().contains("`cell_text`"));
        assert!(bare.presented(t).unwrap_err().contains("`presented`"));
        assert!(bare.frame_times().unwrap_err().contains("`frame_times`"));
        assert_eq!(bare.capture(w), None);
        assert_eq!(bare.snapshot_fields(), SnapshotFields::NONE);
        // The default `run_for` returns once the time is up.
        let start = Instant::now();
        bare.run_for(Duration::from_millis(5));
        assert!(start.elapsed() >= Duration::from_millis(5));
    }

    #[test]
    #[should_panic(expected = "width × height RGBA")]
    fn a_capture_must_hold_every_pixel() {
        let _ = WindowCapture::new(2, 2, vec![0; 15]);
    }
}
