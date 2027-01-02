//! A headless target that records the exact mutation stream.
//!
//! [`HeadlessUi`](aluminium_core::headless::HeadlessUi) applies batches
//! internally and does not expose them, so the recorder drives a
//! [`UiCore`] itself, declaring the same capabilities. It applies every
//! batch to its own [`Mirror`] (which checks the same contract invariants
//! as `HeadlessUi`, including native sibling order against the core's
//! document order, plus "`Quit` ends its batch"), synthesizes events with the same rules as `HeadlessUi`'s
//! interaction helpers, and keeps a text log of every event and batch for
//! golden files. A test runs each example scenario on both targets and
//! requires identical trees after every step, so the mirror cannot drift
//! from the reference.

use crate::headless::{field_of, tab_direction, Armed, FieldValues};
use crate::scenario::{refuse_if_disabled, Field, Input, ScenarioTarget, WindowAction};
use crate::tree::{document_positions, state_snapshot, NodeInfo, Tree, WindowInfo};
use aluminium_core::headless::HEADLESS_TITLEBAR_INSETS;
use aluminium_core::headless::{headless_capabilities, never_resolves, WebMessages};
use aluminium_core::inspect::{NativeAction, WidgetSnapshot};
use aluminium_core::protocol::{
    next_step, snap_to_step, split_pane_offsets_in, split_shown_sizes, ModalToolbar,
    NativeStatusItem, NativeToolbar, SplitPane, StatusItemId, TextTabPress, ToolbarItemId,
    ToolbarItemKind, SPLIT_DIVIDER_THICKNESS,
};
use aluminium_core::protocol::{
    DownloadsMissed, DownloadsMissedReason, WebDownloadAnswer, WebDownloadChange,
    WebDownloadRequest, WebDownloadState, WebViewFailure, WebViewFailureReason,
};
use aluminium_core::{
    App, Appearance, ButtonRole, Environment, Event, FileDialogResult, HeuristicMeasurer, Key,
    MenuItemId, MenuRole, Modifiers, Mutation, NativeMenu, NativeMenuEntry, NativeMenuItem,
    NativeParent, PointerButton, PointerEvent, PointerMask, PointerPhase, Prop, Rect, Shortcut,
    TextEdit, UiCore, WidgetId, WidgetKind, WindowAppearance, WindowId,
};
use aluminium_core::{ButtonStyle, ControlSize, Truncation};
use aluminium_core::{
    Capabilities, NavigationKind, NavigationRequest, SplitChange, WindowInsets, WindowStyle,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

/// The fields of a native widget that scenarios observe.
#[derive(Clone, Debug)]
pub struct MirrorWidget {
    pub kind: WidgetKind,
    pub parent: NativeParent,
    pub frame: Option<Rect>,
    pub text: String,
    pub placeholder: String,
    pub checked: bool,
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub enabled: bool,
    pub items: Vec<String>,
    pub selected: usize,
    /// `Prop::Hidden` as applied to this widget (see [`Mirror::is_hidden`]).
    pub hidden: bool,
    /// A scroll view's content size (`SetScrollContentSize`).
    pub scroll_content: Option<(f32, f32)>,
    /// `Prop::Focusable`, which makes a surface keyboard-focusable.
    pub focusable: bool,
    /// `Prop::CellInput`: a cell grid takes typed text.
    pub cell_input: bool,
    /// `Prop::Clickable`.
    pub clickable: bool,
    /// `Prop::AccessibilityIdentifier`.
    pub test_id: Option<String>,
    /// `Prop::AccessibilityLabel`, to locate a widget by it.
    pub a11y_label: Option<String>,
    /// `Prop::AccessibilityRole`, to tell a themed drop-down.
    pub a11y_role: Option<aluminium_core::AccessibilityRole>,
    /// `Prop::AccessibilityHidden`.
    pub a11y_hidden: bool,
    /// `Prop::AccessibilityActions`.
    pub a11y_actions: aluminium_core::AccessibilityActions,
    /// The messages that reached a web view's pages.
    pub posted_messages: Vec<String>,
    /// Those waiting for the page the batch loads.
    messages: WebMessages,
    /// A web view's address whose load failed last, which a reload loads
    /// again; `None` once a page loads.
    pub failed_url: Option<String>,
    /// How many load failures a web view reported.
    pub failures: u32,
    pub key_equivalent: Option<Shortcut>,
    pub button_role: ButtonRole,
    /// `Prop::Modal`: a surface that keeps the keyboard to itself.
    pub modal: bool,
    /// `Prop::FocusRing`.
    pub focus_ring: aluminium_core::protocol::FocusRingVisibility,
    /// `Prop::ModalToolbar`: what the toolbar does behind it.
    pub modal_toolbar: aluminium_core::protocol::ModalToolbar,
    /// An input method has marked text in this input.
    pub composing: bool,
    /// A `Text` held while composing, discarded when the composition ends.
    pub deferred_text: Option<String>,
    /// The text from before the composition, restored by a cancel.
    pub composition_base: Option<String>,
    pub tooltip: Option<String>,
    pub selectable: bool,
    pub line_limit: u32,
    pub truncation: Truncation,
    pub control_size: ControlSize,
    pub button_style: ButtonStyle,
    pub indeterminate: bool,
    pub opacity: f32,
    /// `Prop::ScrollBars` (an unknown presentation as `Auto`).
    pub scroll_bars: aluminium_core::protocol::ScrollBars,
    /// `Prop::TextTabKey` (an unknown choice as `MovesFocus`).
    pub tab_key: aluminium_core::protocol::TextTabKey,
    /// `Prop::ContextMenu`.
    pub context_menu: bool,
    /// `Prop::PointerEvents`.
    pub pointer_events: PointerMask,
    /// `Prop::MaxLines` of a log view (0: no cap).
    pub max_lines: u32,
    /// `Prop::SplitPanes` of a split view.
    pub split_panes: Vec<SplitPane>,
}

/// A cell grid as the mirror holds it, as `HeadlessGrid` does.
#[derive(Clone, Debug, Default)]
pub struct MirrorGrid {
    pub state: aluminium_core::cells::patch::CellGridState,
    /// A `CellSnapshotRequested` to send: the revision held.
    snapshot: Option<Option<u64>>,
    /// Pastes to send, in order.
    pastes: Vec<String>,
    /// The input method's marked text, while composing.
    composing: Option<String>,
}

impl MirrorWidget {
    /// Whether this widget can take keyboard focus, ignoring visibility:
    /// the same rule as the headless reference.
    fn can_focus(&self) -> bool {
        match self.kind {
            WidgetKind::Surface => self.focusable,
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
            | WidgetKind::DatePicker
            | WidgetKind::ColorWell
            | WidgetKind::CellGrid => self.enabled,
            _ => false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct MirrorWindow {
    pub title: String,
    pub width: f32,
    pub height: f32,
    pub open: bool,
    pub appearance: WindowAppearance,
    pub effective: Appearance,
    /// The insets the window reports (the recorder reports the headless
    /// title bar for a full-size-content window, when the core was told
    /// the backend reports insets).
    pub insets: WindowInsets,
    /// Whether the user may resize it.
    pub resizable: bool,
}

/// A validating model of the native tree, built only from mutations.
#[derive(Default, Debug)]
pub struct Mirror {
    pub widgets: HashMap<WidgetId, MirrorWidget>,
    pub windows: BTreeMap<WindowId, MirrorWindow>,
    /// Timer id → (period, elapsed) in milliseconds.
    pub timers: BTreeMap<u64, (u64, u64)>,
    pub quit: bool,
    /// Native children of each parent, in native sibling order.
    pub children: HashMap<NativeParent, Vec<WidgetId>>,
    /// The widget with keyboard focus.
    pub focused: Option<WidgetId>,
    /// `Focus` requests from the last batch, applied after it by
    /// [`RecordingTarget`].
    focus_requests: Vec<WidgetId>,
    /// File panels shown and not completed yet, with their window and
    /// whether they allow several paths.
    pub file_dialogs: BTreeMap<u64, (WindowId, bool)>,
    /// The system appearance windows following `System` resolve to.
    pub system_appearance: Appearance,
    /// The menu bar the core installed (`None`: the platform's standard).
    pub menu_bar: Option<Vec<NativeMenu>>,
    /// The context menu on screen.
    pub context_menu: Option<MirrorContextMenu>,
    /// Context menus that closed after the last batch (their widget was
    /// hidden), to report with `ContextMenuClosed`.
    closed_menus: Vec<(WidgetId, u64)>,
    /// Alerts on screen or queued: id → (window, each button's role). The
    /// window is `None` for an alert with no window (`ShowAppAlert`).
    pub alerts: BTreeMap<u64, (Option<WindowId>, Vec<ButtonRole>)>,
    /// Windows the core asked to bring forward (`FocusWindow`), in order.
    pub window_focus_requests: Vec<WindowId>,
    /// Whether each alert's "Don't ask again" checkbox is checked, by id, of
    /// those that have one.
    pub alert_suppressed: BTreeMap<u64, bool>,
    /// Each alert's title, by id, while it is in [`Mirror::alerts`].
    pub alert_titles: BTreeMap<u64, String>,
    /// The widget holding the pointer capture.
    pub capture: Option<PointerCapture>,
    /// The widget a primary press started on, for a clickable surface's
    /// `Clicked` on release.
    pub press_target: Option<WidgetId>,
    /// The pointer buttons held down.
    pub buttons_down: Vec<PointerButton>,
    /// The platform settings last reported.
    pub environment: Environment,
    /// Whether the core was told the backend reports window insets.
    pub window_insets: bool,
    /// Insets to report after the batch (`WindowInsetsChanged`).
    inset_reports: Vec<(WindowId, WindowInsets)>,
    /// Failed addresses a `ReloadWebView` loads again, after the batch.
    reload_retries: Vec<(WidgetId, String)>,
    /// Each window's native toolbar.
    pub toolbars: BTreeMap<WindowId, NativeToolbar>,
    /// The text of each toolbar search field: what the app wrote
    /// (`SetToolbarSearchText`) or the user typed.
    pub toolbar_search_text: BTreeMap<(WindowId, ToolbarItemId), String>,
    /// The toolbar search field holding each window's keyboard focus
    /// (`FocusToolbarItem`), until a widget takes it.
    pub focused_toolbar_item: BTreeMap<WindowId, ToolbarItemId>,
    /// `FocusToolbarItem`s to apply after the batch, as focus requests are.
    toolbar_focus_requests: Vec<(WindowId, ToolbarItemId)>,
    /// The status items shown.
    pub status_items: BTreeMap<StatusItemId, NativeStatusItem>,
    pub clipboard: Option<String>,
    /// Each cell grid's viewport and what it asks for (`WAVE6.md` §2.4).
    pub grids: HashMap<WidgetId, MirrorGrid>,
    pub opened_urls: Vec<String>,
    /// The core's decisions, by navigation id.
    pub navigation_decisions: BTreeMap<u64, bool>,
    next_navigation: u64,
    download_navigations: BTreeSet<u64>,
    answered_downloads: BTreeSet<(WidgetId, u64)>,
    cancelled_downloads: Vec<(WidgetId, u64)>,
    /// Widgets the core asked to scroll into view.
    pub scrolled_into_view: Vec<WidgetId>,
    /// Those of them to scroll to after the batch.
    pending_scrolls: Vec<WidgetId>,
    /// How far each scroll view is scrolled, shared with the core as its
    /// `NativeGeometry`, as the headless reference keeps it.
    scroll_offsets: ScrollOffsets,
}

type ScrollOffsets = std::rc::Rc<std::cell::RefCell<HashMap<WidgetId, (f32, f32)>>>;

/// The mirror's answers to the core's `NativeGeometry` questions.
struct MirrorGeometry(ScrollOffsets);

impl aluminium_core::NativeGeometry for MirrorGeometry {
    fn scroll_offset(&self, scroll: WidgetId) -> Option<(f32, f32)> {
        self.0.borrow().get(&scroll).copied()
    }
}

/// A context menu on screen, as the headless reference keeps it.
#[derive(Clone, Debug)]
pub struct MirrorContextMenu {
    pub widget: WidgetId,
    pub menu: NativeMenu,
    pub opening: u64,
}

/// A pointer capture, as the headless reference keeps it.
#[derive(Clone, Copy, Debug)]
pub struct PointerCapture {
    pub widget: WidgetId,
    pub button: PointerButton,
    pub click_count: u32,
    /// The last position reported, relative to the widget.
    pub last: (f32, f32),
}

impl Mirror {
    /// Apply one batch, panicking on any contract violation. Returns the
    /// appearance reports a backend sends once the batch is applied.
    pub fn apply(&mut self, batch: &[Mutation]) -> Vec<(WindowId, Appearance)> {
        let mut created = Vec::new();
        let mut reports = Vec::new();
        // Context menus shown by this batch, in order: they appear after it.
        let mut context_requests: Vec<MirrorContextMenu> = Vec::new();
        for (index, m) in batch.iter().enumerate() {
            match m {
                Mutation::CreateWindow {
                    window,
                    title,
                    width,
                    height,
                    appearance,
                    style,
                    controls,
                    ..
                } => {
                    assert!(
                        !self.windows.contains_key(window),
                        "contract: window {window:?} created twice"
                    );
                    let effective = effective(*appearance, self.system_appearance);
                    self.windows.insert(
                        *window,
                        MirrorWindow {
                            title: title.clone(),
                            width: *width,
                            height: *height,
                            open: true,
                            appearance: *appearance,
                            effective,
                            insets: WindowInsets::ZERO,
                            resizable: controls.resizable,
                        },
                    );
                    reports.push((*window, effective));
                    if *style == WindowStyle::FullSizeContent && self.window_insets {
                        self.inset_reports.push((*window, HEADLESS_TITLEBAR_INSETS));
                        self.window_mut(*window).insets = HEADLESS_TITLEBAR_INSETS;
                    }
                }
                Mutation::SetWindowTitle { window, title } => {
                    self.window_mut(*window).title = title.clone();
                }
                // WS-9 Phase D: changes nothing the mirror compares, but only
                // an open window may get one.
                Mutation::SetWindowBackground { window, .. } => {
                    assert!(
                        self.windows.get(window).is_some_and(|w| w.open),
                        "contract: SetWindowBackground for a window that is not open: {window:?}"
                    );
                }
                Mutation::Create {
                    id,
                    kind,
                    parent,
                    props,
                    before,
                } => {
                    assert!(
                        !self.widgets.contains_key(id),
                        "contract: widget {id} created twice"
                    );
                    self.check_parent(*id, *parent);
                    self.insert_child(*parent, *id, *before);
                    let mut w = MirrorWidget {
                        kind: *kind,
                        parent: *parent,
                        frame: None,
                        text: String::new(),
                        placeholder: String::new(),
                        checked: false,
                        value: 0.0,
                        min: 0.0,
                        max: 1.0,
                        // A slider has steps only once told of them.
                        step: match kind {
                            WidgetKind::Slider => 0.0,
                            _ => 1.0,
                        },
                        enabled: true,
                        items: Vec::new(),
                        selected: 0,
                        hidden: false,
                        scroll_content: None,
                        focusable: false,
                        cell_input: false,
                        clickable: false,
                        test_id: None,
                        a11y_label: None,
                        a11y_role: None,
                        a11y_hidden: false,
                        a11y_actions: Default::default(),
                        posted_messages: Vec::new(),
                        messages: WebMessages::default(),
                        failed_url: None,
                        failures: 0,
                        key_equivalent: None,
                        button_role: ButtonRole::Normal,
                        modal: false,
                        focus_ring: Default::default(),
                        modal_toolbar: Default::default(),
                        composing: false,
                        deferred_text: None,
                        composition_base: None,
                        tooltip: None,
                        selectable: false,
                        line_limit: 0,
                        truncation: Truncation::default(),
                        control_size: ControlSize::default(),
                        button_style: ButtonStyle::default(),
                        indeterminate: false,
                        opacity: 1.0,
                        scroll_bars: aluminium_core::protocol::ScrollBars::Auto,
                        tab_key: aluminium_core::protocol::TextTabKey::MovesFocus,
                        context_menu: false,
                        pointer_events: PointerMask::NONE,
                        max_lines: 0,
                        split_panes: Vec::new(),
                    };
                    for prop in props {
                        apply_prop(&mut w, prop);
                    }
                    if *kind == WidgetKind::CellGrid {
                        self.grids.insert(*id, MirrorGrid::default());
                    }
                    self.widgets.insert(*id, w);
                    created.push(*id);
                }
                Mutation::Reorder { id, before } => {
                    let parent = self.widget_mut(*id, "Reorder").parent;
                    assert_ne!(Some(*id), *before, "contract: {id} reordered before itself");
                    self.remove_child(parent, *id);
                    self.insert_child(parent, *id, *before);
                }
                Mutation::Focus { id } => {
                    self.widget_mut(*id, "Focus");
                    self.focus_requests.push(*id);
                }
                Mutation::SetProp { id, prop } => apply_prop(self.widget_mut(*id, "SetProp"), prop),
                Mutation::SetFrame { id, frame } => {
                    self.widget_mut(*id, "SetFrame").frame = Some(*frame);
                }
                Mutation::SetScrollContentSize { id, width, height } => {
                    let w = self.widget_mut(*id, "SetScrollContentSize");
                    let kind = w.kind;
                    w.scroll_content = Some((*width, *height));
                    assert_eq!(
                        kind,
                        WidgetKind::Scroll,
                        "contract: SetScrollContentSize on a {kind:?}"
                    );
                }
                Mutation::Destroy { id } => {
                    let inside: Vec<WidgetId> = self
                        .widgets
                        .iter()
                        .filter(|(_, w)| crate::tree::container_of(w.parent) == Some(*id))
                        .map(|(child, _)| *child)
                        .collect();
                    assert!(
                        inside.is_empty(),
                        "contract: Destroy {id} while children {inside:?} still exist"
                    );
                    self.scroll_offsets.borrow_mut().remove(id);
                    self.grids.remove(id);
                    let gone = self.widgets.remove(id);
                    let gone =
                        gone.unwrap_or_else(|| panic!("contract: Destroy for unknown widget {id}"));
                    self.remove_child(gone.parent, *id);
                    if self.focused == Some(*id) {
                        // A destroyed widget loses focus silently: there is
                        // no widget left to report it for.
                        self.focused = None;
                    }
                    // Its context menu closes and its pointer capture ends,
                    // silently: no widget is left to tell.
                    if self.context_menu.as_ref().is_some_and(|c| c.widget == *id) {
                        self.context_menu = None;
                    }
                    if self.capture.is_some_and(|c| c.widget == *id) {
                        self.capture = None;
                    }
                    if self.press_target == Some(*id) {
                        self.press_target = None;
                    }
                }
                Mutation::CloseWindow { window } => {
                    self.window_mut(*window).open = false;
                    // Its dialogs go with it, and report nothing.
                    self.alerts.retain(|_, (w, _)| *w != Some(*window));
                    self.file_dialogs.retain(|_, (w, _)| w != window);
                }
                Mutation::Quit => {
                    assert_eq!(
                        index,
                        batch.len() - 1,
                        "contract: Quit must be the last mutation of its batch"
                    );
                    self.quit = true;
                }
                Mutation::SetWindowAppearance { window, appearance } => {
                    let effective = effective(*appearance, self.system_appearance);
                    let w = self.window_mut(*window);
                    w.appearance = *appearance;
                    if w.effective != effective {
                        w.effective = effective;
                        reports.push((*window, effective));
                    }
                }
                Mutation::StartTimer { id, ms } => {
                    self.timers.insert(*id, (*ms, 0));
                }
                Mutation::StopTimer { id } => {
                    self.timers.remove(id);
                }
                Mutation::ShowFileDialog {
                    id,
                    window,
                    kind,
                    options,
                } => {
                    assert!(
                        self.windows.contains_key(window),
                        "contract: ShowFileDialog for unknown window {window:?}"
                    );
                    let multiple =
                        *kind == aluminium_core::FileDialogKind::Open && options.multiple;
                    self.file_dialogs.insert(*id, (*window, multiple));
                }
                // Animation is a native concern; the changes it covers are
                // applied as they come.
                Mutation::Transaction { .. } => {}
                Mutation::SetMenuBar { menus, .. } => self.menu_bar = menus.clone(),
                Mutation::SetMenuItemState {
                    item,
                    enabled,
                    checked,
                } => {
                    // Batch order: a menu shown earlier in this batch is
                    // the one on screen when this applies. An id in neither
                    // menu is ignored, as the contract says.
                    let shown = match context_requests.last_mut() {
                        Some(pending) => Some(&mut pending.menu),
                        None => self.context_menu.as_mut().map(|c| &mut c.menu),
                    };
                    for menu in self.menu_bar.iter_mut().flatten().chain(shown) {
                        if let Some(found) = find_item_mut(menu, *item) {
                            found.enabled = *enabled;
                            found.checked = *checked;
                        }
                    }
                }
                Mutation::ShowContextMenu {
                    id, menu, opening, ..
                } => {
                    self.widget_mut(*id, "ShowContextMenu");
                    context_requests.push(MirrorContextMenu {
                        widget: *id,
                        menu: menu.clone(),
                        opening: *opening,
                    });
                }
                Mutation::CloseContextMenu { id, opening } => {
                    self.widget_mut(*id, "CloseContextMenu");
                    context_requests.retain(|r| r.opening != *opening);
                    if self
                        .context_menu
                        .as_ref()
                        .is_some_and(|c| c.opening == *opening)
                    {
                        self.context_menu = None;
                    }
                }
                Mutation::ShowAlert {
                    id,
                    window,
                    buttons,
                    title,
                    suppression,
                    ..
                } => {
                    self.alert_titles.insert(*id, title.clone());
                    if let Some(checkbox) = suppression {
                        self.alert_suppressed.insert(*id, checkbox.checked);
                    }
                    assert!(
                        self.windows.get(window).is_some_and(|w| w.open),
                        "contract: ShowAlert {id} for a window that is not open: {window:?}"
                    );
                    assert!(
                        !buttons.is_empty(),
                        "contract: ShowAlert {id} without buttons"
                    );
                    assert!(
                        self.alerts
                            .insert(
                                *id,
                                (Some(*window), buttons.iter().map(|b| b.role).collect())
                            )
                            .is_none(),
                        "contract: ShowAlert {id} while alert {id} is still shown"
                    );
                }
                Mutation::ShowAppAlert {
                    id,
                    buttons,
                    title,
                    suppression,
                    ..
                } => {
                    self.alert_titles.insert(*id, title.clone());
                    if let Some(checkbox) = suppression {
                        self.alert_suppressed.insert(*id, checkbox.checked);
                    }
                    assert!(
                        !buttons.is_empty(),
                        "contract: ShowAppAlert {id} without buttons"
                    );
                    assert!(
                        self.alerts
                            .insert(*id, (None, buttons.iter().map(|b| b.role).collect()))
                            .is_none(),
                        "contract: ShowAppAlert {id} while alert {id} is still shown"
                    );
                }
                Mutation::FocusWindow { window } => {
                    assert!(
                        self.windows.get(window).is_some_and(|w| w.open),
                        "contract: FocusWindow for a window that is not open: {window:?}"
                    );
                    self.window_focus_requests.push(*window);
                }
                Mutation::SetWindowSubtitle { window, .. } => {
                    self.window_mut(*window);
                }
                Mutation::SetToolbar { window, toolbar } => {
                    assert!(
                        self.windows.get(window).is_some_and(|w| w.open),
                        "contract: SetToolbar for a window that is not open: {window:?}"
                    );
                    match toolbar {
                        Some(toolbar) => {
                            self.toolbars.insert(*window, toolbar.clone());
                        }
                        None => {
                            self.toolbars.remove(window);
                        }
                    }
                    // A field stays if its item does.
                    let kept = |id: &ToolbarItemId| {
                        let items = toolbar.iter().flat_map(|t| &t.items);
                        items.map(|i| i.id).any(|i| i == *id)
                    };
                    self.toolbar_search_text
                        .retain(|(w, id), _| w != window || kept(id));
                    if self
                        .focused_toolbar_item
                        .get(window)
                        .is_some_and(|id| !kept(id))
                    {
                        self.focused_toolbar_item.remove(window);
                    }
                }
                Mutation::SetToolbarSearchText { window, item, text } => {
                    if self.is_toolbar_search(*window, *item) {
                        self.toolbar_search_text
                            .insert((*window, *item), text.clone());
                    }
                }
                Mutation::FocusToolbarItem { window, item } => {
                    // A disabled field takes no focus, and nothing else
                    // loses it.
                    let toolbar = self.toolbars.get(window);
                    let enabled =
                        toolbar.is_some_and(|t| t.items.iter().any(|i| i.id == *item && i.enabled));
                    if enabled && self.is_toolbar_search(*window, *item) {
                        self.toolbar_focus_requests.push((*window, *item));
                    }
                }
                Mutation::SetToolbarItemState {
                    window,
                    item,
                    enabled,
                    checked,
                } => {
                    if let Some(found) = self
                        .toolbars
                        .get_mut(window)
                        .and_then(|t| t.items.iter_mut().find(|i| i.id == *item))
                    {
                        found.enabled = *enabled;
                        found.checked = *checked;
                    }
                }
                Mutation::DownloadNavigation { id, navigation } => {
                    self.widget_mut(*id, "DownloadNavigation");
                    assert!(self
                        .navigation_decisions
                        .insert(*navigation, false)
                        .is_none());
                    self.download_navigations.insert(*navigation);
                }
                Mutation::AnswerWebDownload {
                    id,
                    download,
                    answer,
                } => {
                    self.widget_mut(*id, "AnswerWebDownload");
                    assert!(self.answered_downloads.insert((*id, *download)));
                    if matches!(answer, WebDownloadAnswer::Refuse) {
                        self.cancelled_downloads.push((*id, *download));
                    }
                }
                Mutation::CancelWebDownload { id, download } => {
                    self.widget_mut(*id, "CancelWebDownload");
                    assert!(self.answered_downloads.contains(&(*id, *download)));
                    self.cancelled_downloads.push((*id, *download));
                }
                Mutation::DecideNavigation {
                    id,
                    navigation,
                    allow,
                } => {
                    self.widget_mut(*id, "DecideNavigation");
                    assert!(
                        self.navigation_decisions
                            .insert(*navigation, *allow)
                            .is_none(),
                        "contract: navigation {navigation} decided twice"
                    );
                }
                Mutation::PostWebMessage { id, message } => {
                    let w = self.widget_mut(*id, "PostWebMessage");
                    assert_eq!(
                        w.kind,
                        WidgetKind::WebView,
                        "contract: PostWebMessage to {id}"
                    );
                    let now = w.messages.post(message.clone());
                    w.posted_messages.extend(now);
                }
                Mutation::AppendText { id, text } => {
                    let w = self.widget_mut(*id, "AppendText");
                    assert_eq!(w.kind, WidgetKind::LogView, "contract: AppendText to {id}");
                    w.text.push_str(text);
                    trim_lines(w);
                }
                Mutation::SetStatusItem { id, item } => match item {
                    Some(item) => {
                        self.status_items.insert(*id, item.clone());
                    }
                    None => {
                        self.status_items.remove(id);
                    }
                },
                Mutation::SetActivationPolicy { .. } => {}
                Mutation::SetStandardMenuBar { .. } => {}
                Mutation::ReloadWebView { id } => {
                    let w = self.widget_mut(*id, "ReloadWebView");
                    assert_eq!(
                        w.kind,
                        WidgetKind::WebView,
                        "contract: ReloadWebView for {id}, which is not a web view"
                    );
                    // The failed address is loaded again, as headless does.
                    if let Some(url) = w.failed_url.take() {
                        self.reload_retries.push((*id, url));
                    }
                }
                Mutation::SetClipboardText { text } => self.clipboard = Some(text.clone()),
                // A cell grid applies each patch with the reference applier;
                // one it cannot apply asks for a snapshot once.
                Mutation::UpdateCells { id, patch } => {
                    let grid = self.grids.get_mut(id).unwrap_or_else(|| {
                        panic!("contract: UpdateCells for {id}, not a cell grid")
                    });
                    use aluminium_core::cells::patch::{PatchError, Received};
                    match grid.state.receive(patch) {
                        Ok(Received::Applied) => grid.snapshot = None,
                        Ok(Received::RequestSnapshot { have }) => grid.snapshot = Some(have),
                        Ok(Received::Ignored) => {}
                        Err(PatchError::Invalid(why)) => panic!("contract: cell grid {id}: {why}"),
                        Err(PatchError::MissingBase { have }) => grid.snapshot = Some(have),
                    }
                }
                Mutation::PasteCells { id } => {
                    let text = self.clipboard.clone().unwrap_or_default();
                    self.grids
                        .get_mut(id)
                        .unwrap_or_else(|| panic!("contract: PasteCells for {id}, not a cell grid"))
                        .pastes
                        .push(text);
                }
                Mutation::OpenUrl { url } => {
                    assert!(!url.is_empty(), "contract: OpenUrl without a URL");
                    self.opened_urls.push(url.clone());
                }
                // A table's rows (W6-C): the mirror checks each names a
                // table; what the rows are is the headless reference's.
                Mutation::EditRows { id, .. }
                | Mutation::PutRows { id, .. }
                | Mutation::ReleaseRows { id, .. }
                | Mutation::ForgetRowHeights { id }
                | Mutation::SelectRows { id, .. }
                | Mutation::ScrollToRow { id, .. }
                | Mutation::RowLocated { id, .. } => {
                    let w = self.widget_mut(*id, "a rows mutation");
                    assert_eq!(
                        w.kind,
                        WidgetKind::Table,
                        "contract: a rows mutation to {id}, which is not a table"
                    );
                }
                Mutation::ScrollToVisible { id } => {
                    self.widget_mut(*id, "ScrollToVisible");
                    self.scrolled_into_view.push(*id);
                    self.pending_scrolls.push(*id);
                }
                // An announcement is spoken, not shown: the mirror checks
                // the window it names is open. (A toast sends one.)
                Mutation::Announce { window, .. } => {
                    if let Some(window) = window {
                        assert!(
                            self.windows.get(window).is_some_and(|w| w.open),
                            "contract: Announce in window {} which is not open",
                            window.0
                        );
                    }
                }
                other => panic!("mirror: no model for {other:?}; add it to recorder.rs"),
            }
        }
        // A new `Url` loads after the batch that set it.
        for w in self.widgets.values_mut() {
            w.posted_messages.extend(w.messages.loaded());
        }
        // A context menu appears after the batch, if its widget is still
        // there and visible; a newer one replaces the one on screen. One for
        // a widget hidden by now is not shown and is reported closed; one on
        // screen whose widget became hidden closes and says so; one whose
        // widget was destroyed closes silently. (The headless reference's
        // rules.)
        for request in context_requests {
            if !self.widgets.contains_key(&request.widget) {
                continue;
            }
            if self.is_hidden(request.widget) {
                self.closed_menus.push((request.widget, request.opening));
            } else {
                self.context_menu = Some(request);
            }
        }
        if let Some(shown) = &self.context_menu {
            if !self.widgets.contains_key(&shown.widget) {
                self.context_menu = None;
            } else if self.is_hidden(shown.widget) {
                self.closed_menus.push((shown.widget, shown.opening));
                self.context_menu = None;
            }
        }
        for id in created {
            if let Some(w) = self.widgets.get(&id) {
                assert!(
                    w.frame.is_some(),
                    "contract: widget {id} created without a SetFrame in the same batch"
                );
            }
        }
        reports
    }

    /// The `Focus` requests of the batch just applied, in order.
    pub fn take_focus_requests(&mut self) -> Vec<WidgetId> {
        std::mem::take(&mut self.focus_requests)
    }

    /// Whether `item` is a search field of `window`'s current toolbar.
    fn is_toolbar_search(&self, window: WindowId, item: ToolbarItemId) -> bool {
        self.toolbars.get(&window).is_some_and(|t| {
            t.items
                .iter()
                .any(|i| i.id == item && matches!(i.kind, ToolbarItemKind::Search { .. }))
        })
    }

    /// The context menus the batch just applied closed, to report.
    pub fn take_closed_menus(&mut self) -> Vec<(WidgetId, u64)> {
        std::mem::take(&mut self.closed_menus)
    }

    /// Scroll to the widgets the batch asked for, as the headless
    /// reference does (`HeadlessUi`'s `ScrollToVisible`).
    pub fn scroll_pending(&mut self) {
        for id in std::mem::take(&mut self.pending_scrolls) {
            let Some(w) = self.widgets.get(&id) else {
                continue;
            };
            let mut rect = w.frame.unwrap_or_default();
            let mut parent = w.parent;
            while let Some(container) = crate::tree::container_of(parent) {
                let Some(cw) = self.widgets.get(&container) else {
                    break;
                };
                let (cframe, cparent) = (cw.frame.unwrap_or_default(), cw.parent);
                let (ox, oy) = if let NativeParent::ScrollContent(scroll) = parent {
                    let (x, value) = self.scroll_offset(scroll);
                    let page = cframe.height;
                    let content = cw.scroll_content.map_or(page, |(_, h)| h);
                    let to = aluminium_core::protocol::least_scroll(
                        value,
                        page,
                        rect.y,
                        rect.height,
                        content,
                    );
                    self.scroll_offsets.borrow_mut().insert(scroll, (x, to));
                    (-x, -to)
                } else {
                    self.content_origin(parent)
                };
                rect.x += cframe.x + ox;
                rect.y += cframe.y + oy;
                parent = cparent;
            }
        }
    }

    /// How far `scroll` is scrolled; `(0, 0)` until it is.
    pub fn scroll_offset(&self, scroll: WidgetId) -> (f32, f32) {
        self.scroll_offsets
            .borrow()
            .get(&scroll)
            .copied()
            .unwrap_or((0.0, 0.0))
    }

    /// A widget's frame in its window's content coordinates, less the
    /// offsets of the scroll views it is in, as the headless reference
    /// computes it.
    pub fn absolute_frame(&self, id: WidgetId) -> Rect {
        let w = &self.widgets[&id];
        let mut frame = w.frame.unwrap_or_default();
        let mut parent = w.parent;
        while let Some(p) = crate::tree::container_of(parent) {
            let pw = &self.widgets[&p];
            let f = pw.frame.unwrap_or_default();
            let (ox, oy) = self.content_origin(parent);
            frame.x += f.x + ox;
            frame.y += f.y + oy;
            parent = pw.parent;
        }
        frame
    }

    /// Where `parent`'s coordinate space starts relative to its
    /// container's frame origin: a split pane's offset, as
    /// `HeadlessUi::content_origin` places it.
    fn content_origin(&self, parent: NativeParent) -> (f32, f32) {
        match parent {
            NativeParent::SplitPane { split, pane } => {
                let w = &self.widgets[&split];
                let width = w.frame.map_or(0.0, |f| f.width);
                let offsets = split_pane_offsets_in(&w.split_panes, width);
                (offsets.get(pane as usize).copied().unwrap_or(0.0), 0.0)
            }
            NativeParent::ScrollContent(scroll) => {
                let (x, y) = self.scroll_offset(scroll);
                (-x, -y)
            }
            _ => (0.0, 0.0),
        }
    }

    /// Whether `parent` hides its content: a collapsed split pane does.
    fn parent_hides(&self, parent: NativeParent) -> bool {
        match parent {
            NativeParent::SplitPane { split, pane } => self
                .widgets
                .get(&split)
                .and_then(|w| w.split_panes.get(pane as usize))
                .is_some_and(|p| p.collapsed),
            _ => false,
        }
    }

    /// The widget that takes a pointer press at `(x, y)` in `window`, by
    /// `HeadlessUi::hit_test`'s rules.
    pub fn hit_test(&self, window: WindowId, x: f32, y: f32) -> Option<WidgetId> {
        self.hit_in(NativeParent::Window(window), x, y)
    }

    fn hit_in(&self, parent: NativeParent, x: f32, y: f32) -> Option<WidgetId> {
        let children = self.children.get(&parent).map(Vec::as_slice).unwrap_or(&[]);
        for &id in children.iter().rev() {
            let w = &self.widgets[&id];
            if w.hidden {
                continue;
            }
            let f = self.absolute_frame(id);
            if !contains(f, x, y) {
                continue;
            }
            let content: Vec<NativeParent> = match w.kind {
                WidgetKind::Surface => vec![NativeParent::SurfaceContent(id)],
                WidgetKind::Scroll => vec![NativeParent::ScrollContent(id)],
                WidgetKind::SplitView => (0..w.split_panes.len() as u32)
                    .map(|pane| NativeParent::SplitPane { split: id, pane })
                    .filter(|p| !self.parent_hides(*p))
                    .collect(),
                _ => Vec::new(),
            };
            if let Some(hit) = content.into_iter().find_map(|c| self.hit_in(c, x, y)) {
                return Some(hit);
            }
            let takes_pointer = match w.kind {
                WidgetKind::Surface | WidgetKind::Shape => {
                    !w.pointer_events.is_empty() || w.clickable
                }
                WidgetKind::Label
                | WidgetKind::Image
                | WidgetKind::Divider
                | WidgetKind::ProgressBar
                | WidgetKind::Scroll => false,
                _ => true,
            };
            if takes_pointer {
                return Some(id);
            }
        }
        None
    }

    /// `(x, y)` in window coordinates, relative to `id`'s frame.
    fn local(&self, id: WidgetId, x: f32, y: f32) -> (f32, f32) {
        let f = self.absolute_frame(id);
        (x - f.x, y - f.y)
    }

    /// Whether `id` or a native ancestor (scroll or surface) is hidden.
    pub fn is_hidden(&self, id: WidgetId) -> bool {
        let mut current = Some(id);
        while let Some(id) = current {
            let Some(w) = self.widgets.get(&id) else {
                return false;
            };
            if w.hidden || self.parent_hides(w.parent) {
                return true;
            }
            current = crate::tree::container_of(w.parent);
        }
        false
    }

    /// Whether `id` can take focus right now: live, visible and focusable.
    pub fn can_take_focus(&self, id: WidgetId) -> bool {
        self.widgets.get(&id).is_some_and(MirrorWidget::can_focus) && !self.is_hidden(id)
    }

    /// Insert `id` into `parent`'s native children before `before`, which
    /// must be an existing sibling, or last.
    fn insert_child(&mut self, parent: NativeParent, id: WidgetId, before: Option<WidgetId>) {
        let siblings = self.children.entry(parent).or_default();
        let index = match before {
            None => siblings.len(),
            Some(b) => siblings.iter().position(|s| *s == b).unwrap_or_else(|| {
                panic!("contract: {id} placed before {b}, which is not a sibling in {parent:?}")
            }),
        };
        siblings.insert(index, id);
    }

    fn remove_child(&mut self, parent: NativeParent, id: WidgetId) {
        if let Some(siblings) = self.children.get_mut(&parent) {
            siblings.retain(|s| *s != id);
            if siblings.is_empty() {
                self.children.remove(&parent);
            }
        }
    }

    /// Contract: native sibling order equals the core's document order, for
    /// every native parent, after every batch.
    pub fn assert_document_order(&self, document: Vec<(NativeParent, Vec<WidgetId>)>) {
        let expected: HashMap<NativeParent, Vec<WidgetId>> = document.into_iter().collect();
        for (parent, order) in &expected {
            let actual = self.children.get(parent).map(Vec::as_slice).unwrap_or(&[]);
            assert_eq!(
                actual,
                order.as_slice(),
                "contract: native sibling order in {parent:?} differs from document order"
            );
        }
        for (parent, actual) in &self.children {
            assert!(
                expected.contains_key(parent),
                "contract: native children {actual:?} in {parent:?} are not in the document"
            );
        }
    }

    fn check_parent(&self, id: WidgetId, parent: NativeParent) {
        let container = |p: WidgetId, kind: WidgetKind| {
            let w = self
                .widgets
                .get(&p)
                .unwrap_or_else(|| panic!("contract: widget {id} created in unknown parent {p}"));
            assert_eq!(
                w.kind, kind,
                "contract: parent {p} of {id} is not a {kind:?}"
            );
        };
        match parent {
            NativeParent::Window(w) => assert!(
                self.windows.contains_key(&w),
                "contract: widget {id} created in unknown window {w:?}"
            ),
            NativeParent::ScrollContent(p) => container(p, WidgetKind::Scroll),
            NativeParent::SurfaceContent(p) => container(p, WidgetKind::Surface),
            NativeParent::SplitPane { split, .. } => container(split, WidgetKind::SplitView),
            other => panic!("mirror: no model for parent {other:?}"),
        }
    }

    fn widget_mut(&mut self, id: WidgetId, what: &str) -> &mut MirrorWidget {
        self.widgets
            .get_mut(&id)
            .unwrap_or_else(|| panic!("contract: {what} for unknown widget {id}"))
    }

    fn window_mut(&mut self, id: WindowId) -> &mut MirrorWindow {
        self.windows
            .get_mut(&id)
            .unwrap_or_else(|| panic!("contract: mutation for unknown window {id:?}"))
    }

    /// Widget `id`'s state in driver terms, including keyboard focus.
    fn snapshot(&self, id: WidgetId, w: &MirrorWidget) -> WidgetSnapshot {
        let mut snapshot = state_snapshot(
            w.kind,
            w.frame.unwrap_or_default(),
            &w.text,
            w.enabled,
            w.checked,
            w.value,
            w.selected,
            w.items.len(),
        );
        snapshot.focused = self.focused == Some(id);
        snapshot.hidden = w.hidden;
        snapshot
    }

    /// The tree in backend-neutral terms.
    pub fn tree(&self) -> Tree {
        let positions = document_positions(self.windows.keys().copied(), |parent| {
            self.children.get(&parent).cloned().unwrap_or_default()
        });
        Tree {
            windows: self
                .windows
                .iter()
                .map(|(id, w)| WindowInfo {
                    id: *id,
                    title: w.title.clone(),
                    width: w.width,
                    height: w.height,
                    open: w.open,
                    verified: true,
                })
                .collect(),
            nodes: self
                .widgets
                .iter()
                .map(|(id, w)| NodeInfo {
                    id: *id,
                    parent: w.parent,
                    order: positions.get(id).copied().unwrap_or(u64::MAX),
                    placeholder: w.placeholder.clone(),
                    test_id: w.test_id.clone(),
                    clickable: w.clickable,
                    context_menu: w.context_menu,
                    button_role: w.button_role,
                    role: crate::tree::role_of(w.kind, w.a11y_role, w.clickable),
                    presentational: w.a11y_role == Some(aluminium_core::AccessibilityRole::Group)
                        && w.kind == WidgetKind::Surface
                        && w.a11y_label.is_none()
                        && w.test_id.is_none()
                        && !w.clickable,
                    a11y_label: w.a11y_label.clone(),
                    state: Some(self.snapshot(*id, w)),
                })
                .collect(),
            problems: Vec::new(),
        }
    }
}

/// A window's effective appearance, as the headless reference resolves it.
fn effective(appearance: WindowAppearance, system: Appearance) -> Appearance {
    match appearance {
        WindowAppearance::Dark => Appearance::Dark,
        WindowAppearance::Light => Appearance::Light,
        _ => system,
    }
}

fn contains(f: Rect, x: f32, y: f32) -> bool {
    x >= f.x && x < f.x + f.width && y >= f.y && y < f.y + f.height
}

fn find_item_mut(menu: &mut NativeMenu, id: MenuItemId) -> Option<&mut NativeMenuItem> {
    for entry in &mut menu.entries {
        let found = match entry {
            NativeMenuEntry::Item(item) if item.id == id => Some(item),
            NativeMenuEntry::Submenu(sub) => find_item_mut(sub, id),
            _ => None,
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

/// The item reached by `path` in a menu: submenu titles, then the item's.
fn find_in_menu<'a>(menu: &'a NativeMenu, path: &[String]) -> Option<&'a NativeMenuItem> {
    let (first, rest) = path.split_first()?;
    menu.entries.iter().find_map(|entry| match entry {
        NativeMenuEntry::Item(item) if rest.is_empty() && item.title == *first => Some(item),
        NativeMenuEntry::Submenu(sub) if !rest.is_empty() && sub.title == *first => {
            find_in_menu(sub, rest)
        }
        _ => None,
    })
}

/// Same semantics as the headless reference for the observed fields.
/// Drop a log view's oldest lines beyond its cap, as the headless
/// reference does.
fn trim_lines(w: &mut MirrorWidget) {
    let max = w.max_lines as usize;
    if max == 0 {
        return;
    }
    let lines = w.text.split_inclusive('\n').count();
    if lines > max {
        let cut: usize = w
            .text
            .split_inclusive('\n')
            .take(lines - max)
            .map(str::len)
            .sum();
        w.text.drain(..cut);
    }
}

fn apply_prop(w: &mut MirrorWidget, prop: &Prop) {
    match prop {
        // The marked-text guard, as in the headless reference.
        Prop::Text(t) if w.composing => w.deferred_text = Some(t.clone()),
        Prop::Text(t) => {
            w.text = t.clone();
            w.deferred_text = None;
        }
        Prop::Placeholder(p) => w.placeholder = p.clone(),
        Prop::Checked(c) => w.checked = *c,
        // As the headless reference: never a panic on an empty or NaN range.
        Prop::Value(v) if w.kind == WidgetKind::NumberInput => {
            w.value = aluminium_core::protocol::clamp_to_range(*v, w.min, w.max)
        }
        Prop::Value(v) => w.value = *v,
        Prop::Range { min, max } => {
            w.min = *min;
            w.max = *max;
            if w.kind == WidgetKind::NumberInput {
                w.value = aluminium_core::protocol::clamp_to_range(w.value, *min, *max);
            }
        }
        Prop::Enabled(e) => w.enabled = *e,
        Prop::Items(items) => {
            w.items = items.clone();
            w.selected = w.selected.min(w.items.len().saturating_sub(1));
        }
        Prop::Selected(i) => w.selected = (*i).min(w.items.len().saturating_sub(1)),
        Prop::Step(s) => w.step = *s,
        Prop::Hidden(h) => w.hidden = *h,
        Prop::Focusable(f) => w.focusable = *f,
        Prop::CellInput(on) => w.cell_input = *on,
        Prop::Clickable(c) => w.clickable = *c,
        Prop::AccessibilityIdentifier(id) => w.test_id = Some(id.clone()),
        Prop::AccessibilityLabel(label) => w.a11y_label = Some(label.clone()),
        Prop::AccessibilityRole(role) => w.a11y_role = Some(*role),
        Prop::AccessibilityHidden(hidden) => w.a11y_hidden = *hidden,
        Prop::AccessibilityActions(actions) => w.a11y_actions = *actions,
        Prop::KeyEquivalent(shortcut) => w.key_equivalent = Some(*shortcut),
        Prop::ButtonRole(role) => w.button_role = *role,
        Prop::Modal(on) => w.modal = *on,
        Prop::FocusRing(ring) => w.focus_ring = *ring,
        Prop::ModalToolbar(toolbar) => w.modal_toolbar = *toolbar,
        Prop::Tooltip(tip) => w.tooltip = Some(tip.clone()).filter(|t| !t.is_empty()),
        Prop::Selectable(on) => w.selectable = *on,
        Prop::LineLimit(n) => w.line_limit = *n,
        Prop::Truncation(t) => w.truncation = *t,
        Prop::ControlSize(size) => w.control_size = *size,
        Prop::ButtonStyle(style) => w.button_style = *style,
        Prop::Indeterminate(on) => w.indeterminate = *on,
        Prop::Opacity(o) => w.opacity = *o,
        Prop::ScrollBars(bars) => w.scroll_bars = bars.known(),
        Prop::TextTabKey(tab) => w.tab_key = tab.known(),
        Prop::ContextMenu(on) => w.context_menu = *on,
        Prop::PointerEvents(mask) => w.pointer_events = *mask,
        Prop::MaxLines(n) => {
            w.max_lines = *n;
            trim_lines(w);
        }
        Prop::SplitPanes(panes) => w.split_panes = panes.clone(),
        Prop::Url(url) => {
            w.failed_url = None;
            w.messages.declare(url);
        }
        // Recorded in the mutation log; not observed by scenarios.
        _ => {}
    }
}

/// Which `Prop` and `Event` variants a recording has seen, by name: every
/// prop in a `Create` or `SetProp`, and every event delivered to the core.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Coverage {
    pub props: BTreeSet<String>,
    pub events: BTreeSet<String>,
    /// The `Mutation` variants the core sent.
    pub mutations: BTreeSet<String>,
}

impl Coverage {
    pub fn extend(&mut self, other: &Coverage) {
        self.props.extend(other.props.iter().cloned());
        self.events.extend(other.events.iter().cloned());
        self.mutations.extend(other.mutations.iter().cloned());
    }
}

/// An enum value's variant name: the identifier its `Debug` form starts
/// with (`Text("a")` → `Text`, `Clicked { id: .. }` → `Clicked`).
pub fn variant_name(value: &dyn std::fmt::Debug) -> String {
    format!("{value:?}")
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect()
}

/// Drives a [`UiCore`] directly and records every event and batch.
pub struct RecordingTarget {
    core: UiCore,
    pub mirror: Mirror,
    log: String,
    coverage: Coverage,
    /// Each window's backing scale, once a step changed it.
    scales: HashMap<WindowId, f32>,
    /// Answers armed for file panels, context menus and alerts.
    armed: Armed,
    /// Each web view's page title, as the page last set it.
    page_titles: HashMap<WidgetId, String>,
    modal_changes: aluminium_core::modals::ModalChanges,
}

impl RecordingTarget {
    pub fn new(app: App) -> Self {
        Self::with_capabilities(app, headless_capabilities())
    }

    /// The recorder for `scenario`, declaring its
    /// [`reference_capabilities`](crate::Scenario::reference_capabilities).
    pub fn for_scenario(scenario: &crate::Scenario) -> Self {
        Self::with_capabilities(scenario.app(), scenario.reference_capabilities())
    }

    pub fn with_capabilities(app: App, capabilities: Capabilities) -> Self {
        let core = UiCore::new(app);
        core.set_measurer(HeuristicMeasurer);
        // A headless reference: macOS' keyboard on every host, as
        // `HeadlessUi`'s.
        core.set_keyboard_platform(aluminium_core::Platform::MacOS);
        core.set_capabilities(capabilities);
        let mirror = Mirror {
            window_insets: capabilities.window_insets,
            ..Mirror::default()
        };
        core.set_native_geometry(MirrorGeometry(mirror.scroll_offsets.clone()));
        let mut target = RecordingTarget {
            core,
            mirror,
            log: String::new(),
            coverage: Coverage::default(),
            scales: HashMap::new(),
            armed: Armed::default(),
            page_titles: HashMap::new(),
            modal_changes: Default::default(),
        };
        let batch = target.core.init();
        target.log.push_str("> init\n");
        target.apply(batch);
        target
            .answer_pending()
            .expect("nothing is armed before the first step");
        target
    }

    /// Answer everything on screen that waits for the user, with the
    /// headless reference's rules and order (see
    /// [`HeadlessTarget`](crate::HeadlessTarget)): file panels, then the
    /// context menu, then alerts, repeating while an answer opens another.
    fn answer_pending(&mut self) -> Result<(), String> {
        // Work posted from another thread runs now, delivered as a
        // backend's waker delivers it: `Wake`, only when there is some.
        if self.core.has_posted_work() {
            self.event(Event::Wake);
        }
        loop {
            if let Some((id, (_, multiple))) = self.mirror.file_dialogs.pop_first() {
                let answer = self.armed.file();
                if answer.every {
                    let paths = answer.paths.unwrap_or_default();
                    assert!(
                        multiple || paths.len() <= 1,
                        "file dialog {id} allows one path, got {}",
                        paths.len()
                    );
                    self.event(Event::FileDialogFinished(FileDialogResult::new(id, paths)));
                } else {
                    let path = answer.paths.and_then(|paths| paths.into_iter().next());
                    self.event(Event::FileDialogCompleted { id, path });
                }
            } else if self.mirror.context_menu.is_some() {
                match self.armed.answer_context_menu() {
                    Some(Some(path)) => self.choose_context_menu_item(&path)?,
                    Some(None) => self.dismiss_context_menu(),
                    // Held: it stays up for the next armed answer.
                    None => return Ok(()),
                }
            } else if let Some((&id, (_, roles))) = self.mirror.alerts.iter().next() {
                // The lowest id is the front alert of its window.
                let roles = roles.clone();
                match self.armed.answer_alert(id, &roles)? {
                    Some(button) => {
                        self.mirror.alerts.remove(&id);
                        let suppressed =
                            self.mirror.alert_suppressed.remove(&id).unwrap_or_default();
                        self.event(Event::AlertCompleted {
                            id,
                            button,
                            suppressed,
                        });
                    }
                    // Left up: it waits for the next armed answer.
                    None => return Ok(()),
                }
            } else {
                return Ok(());
            }
        }
    }

    /// The window a menu bar action targets: the focused widget's window,
    /// else the first open window (`HeadlessUi::key_window`).
    fn key_window(&self) -> Option<WindowId> {
        if let Some(id) = self.mirror.focused {
            if let Some(window) = self.window_of(id) {
                return Some(window);
            }
        }
        self.mirror
            .windows
            .iter()
            .find(|(_, w)| w.open)
            .map(|(id, _)| *id)
    }

    /// Activate an enabled menu item, as `HeadlessUi` does: report
    /// `MenuAction` when the app handles it, otherwise perform the role's
    /// standard behaviour where it reaches the core (Quit and Close Window
    /// ask to close windows).
    fn activate_menu_item(&mut self, item: &NativeMenuItem, window: Option<WindowId>) {
        if item.action {
            self.event(Event::MenuAction {
                item: item.id,
                window,
            });
            return;
        }
        match item.role {
            Some(MenuRole::Quit) => {
                let open: Vec<WindowId> = self
                    .mirror
                    .windows
                    .iter()
                    .filter(|(_, w)| w.open)
                    .map(|(id, _)| *id)
                    .collect();
                for window in open {
                    if self.mirror.windows[&window].open && !self.mirror.quit {
                        self.event(Event::WindowCloseRequested { window });
                    }
                }
            }
            Some(MenuRole::CloseWindow) => {
                if let Some(window) = window.filter(|w| self.mirror.windows[w].open) {
                    self.event(Event::WindowCloseRequested { window });
                }
            }
            _ => {}
        }
    }

    fn choose_menu_item(&mut self, path: &[String]) -> Result<(), String> {
        let (first, rest) = path
            .split_first()
            .ok_or_else(|| "an empty menu path".to_string())?;
        let item = self
            .mirror
            .menu_bar
            .iter()
            .flatten()
            .find(|m| m.title == *first)
            .and_then(|menu| find_in_menu(menu, rest))
            .cloned()
            .ok_or_else(|| format!("no menu bar item {path:?}"))?;
        if !item.enabled {
            return Err(format!("menu item {path:?} is disabled"));
        }
        // As a native bar does when the user opens one of its menus.
        self.event(Event::MenuBarShown { item: item.id });
        let window = self.key_window();
        self.activate_menu_item(&item, window);
        // And closes, its choice reported.
        let batch = self.core.menu_bar_closed();
        self.apply(batch);
        Ok(())
    }

    fn request_context_menu(&mut self, id: WidgetId, x: f32, y: f32) {
        if !self.mirror.widgets[&id].context_menu || self.mirror.is_hidden(id) {
            return;
        }
        self.mirror.context_menu = None;
        self.event(Event::ContextMenuRequested { id, x, y });
    }

    fn choose_context_menu_item(&mut self, path: &[String]) -> Result<(), String> {
        let item = self
            .mirror
            .context_menu
            .as_ref()
            .and_then(|shown| find_in_menu(&shown.menu, path))
            .cloned()
            .ok_or_else(|| format!("no context menu item {path:?}"))?;
        if !item.enabled {
            return Err(format!("context menu item {path:?} is disabled"));
        }
        let shown = self.mirror.context_menu.take().expect("menu on screen");
        let window = self.window_of(shown.widget);
        self.activate_menu_item(&item, window);
        // An item the platform performs itself reports no action, so the
        // menu's end is reported instead.
        if !item.action && self.mirror.widgets.contains_key(&shown.widget) {
            self.event(Event::ContextMenuClosed {
                id: shown.widget,
                opening: shown.opening,
            });
        }
        Ok(())
    }

    /// `NativeAction::Select` on a themed drop-down, as the headless
    /// reference performs it: a press, then the menu's item at `index`.
    fn select_in_drop_down(&mut self, id: WidgetId, index: usize) -> Result<(), String> {
        let drop_down =
            self.mirror.widgets.get(&id).is_some_and(|w| {
                w.a11y_role == Some(aluminium_core::AccessibilityRole::PopUpButton)
            });
        if !drop_down {
            return Err(format!("{id} is a Surface that is not a drop-down"));
        }
        self.event(Event::Clicked { id });
        let path = match &self.mirror.context_menu {
            Some(shown) if shown.widget == id => {
                crate::headless::drop_down_item(&shown.menu, index)
            }
            _ => Err(format!("a press on {id} opened no menu")),
        };
        match path {
            Ok(path) => self.choose_context_menu_item(&path)?,
            Err(why) => {
                self.dismiss_context_menu();
                return Err(why);
            }
        }
        self.answer_pending()
    }

    fn dismiss_context_menu(&mut self) {
        if let Some(shown) = self.mirror.context_menu.take() {
            self.event(Event::ContextMenuClosed {
                id: shown.widget,
                opening: shown.opening,
            });
        }
    }

    /// `HeadlessUi::pointer_down_with`.
    fn pointer_down(
        &mut self,
        window: WindowId,
        (x, y): (f32, f32),
        button: PointerButton,
        modifiers: Modifiers,
        click_count: u32,
    ) {
        if !self.mirror.buttons_down.contains(&button) {
            self.mirror.buttons_down.push(button);
        }
        if self.mirror.capture.is_some() {
            return;
        }
        let Some(target) = self.mirror.hit_test(window, x, y) else {
            return;
        };
        if button == PointerButton::Primary {
            self.mirror.press_target = Some(target);
        }
        if !self.mirror.widgets[&target]
            .pointer_events
            .contains(PointerMask::PRESS)
        {
            return;
        }
        let (lx, ly) = self.mirror.local(target, x, y);
        self.mirror.capture = Some(PointerCapture {
            widget: target,
            button,
            click_count,
            last: (lx, ly),
        });
        self.event(Event::Pointer(
            PointerEvent::new(target, PointerPhase::Down, lx, ly)
                .button(Some(button))
                .modifiers(modifiers)
                .click_count(click_count),
        ));
    }

    /// `HeadlessUi::pointer_move`.
    fn pointer_move(&mut self, window: WindowId, x: f32, y: f32) {
        if let Some(mut capture) = self.mirror.capture {
            let (lx, ly) = self.mirror.local(capture.widget, x, y);
            capture.last = (lx, ly);
            self.mirror.capture = Some(capture);
            if self.mirror.widgets[&capture.widget]
                .pointer_events
                .contains(PointerMask::DRAG)
            {
                self.event(Event::Pointer(
                    PointerEvent::new(capture.widget, PointerPhase::Move, lx, ly)
                        .button(Some(capture.button)),
                ));
            }
            return;
        }
        if !self.mirror.buttons_down.is_empty() {
            return;
        }
        let Some(target) = self.mirror.hit_test(window, x, y) else {
            return;
        };
        if self.mirror.widgets[&target]
            .pointer_events
            .contains(PointerMask::HOVER)
        {
            let (lx, ly) = self.mirror.local(target, x, y);
            self.event(Event::Pointer(PointerEvent::new(
                target,
                PointerPhase::Move,
                lx,
                ly,
            )));
        }
    }

    /// `HeadlessUi::pointer_up`.
    fn pointer_up(&mut self, window: WindowId, x: f32, y: f32, button: PointerButton) {
        self.mirror.buttons_down.retain(|b| *b != button);
        if let Some(capture) = self.mirror.capture.filter(|c| c.button == button) {
            self.mirror.capture = None;
            let (lx, ly) = self.mirror.local(capture.widget, x, y);
            self.event(Event::Pointer(
                PointerEvent::new(capture.widget, PointerPhase::Up, lx, ly)
                    .button(Some(button))
                    .click_count(capture.click_count),
            ));
        }
        if button != PointerButton::Primary {
            return;
        }
        if let Some(pressed) = self.mirror.press_target.take() {
            let clickable = self
                .mirror
                .widgets
                .get(&pressed)
                .is_some_and(|w| w.kind == WidgetKind::Surface && w.clickable)
                && contains(self.mirror.absolute_frame(pressed), x, y)
                && self.window_of(pressed) == Some(window)
                && !self.mirror.is_hidden(pressed);
            if clickable {
                self.event(Event::Clicked { id: pressed });
            }
        }
    }

    /// `HeadlessUi::pointer_cancel`.
    fn pointer_cancel(&mut self) {
        self.mirror.press_target = None;
        self.mirror.buttons_down.clear();
        if let Some(capture) = self.mirror.capture.take() {
            let (x, y) = capture.last;
            self.event(Event::Pointer(
                PointerEvent::new(capture.widget, PointerPhase::Cancel, x, y)
                    .button(Some(capture.button)),
            ));
        }
    }

    fn open_window(&self, window: WindowId) -> Result<(), String> {
        match self.mirror.windows.get(&window) {
            Some(w) if w.open => Ok(()),
            Some(_) => Err(format!("window {} is closed", window.0)),
            None => Err(format!("no window {}", window.0)),
        }
    }

    /// Whether the focused widget of `window` has marked text.
    fn composing_in(&self, window: WindowId) -> bool {
        self.mirror.focused.is_some_and(|id| {
            self.mirror.widgets.get(&id).is_some_and(|w| w.composing)
                && self.window_of(id) == Some(window)
        })
    }

    /// Every event and mutation so far, one per line. Lines starting with
    /// `#` label scenario steps, `>` an event, and the rest are mutations
    /// in `Debug` form, so nothing the core emits is left out.
    pub fn log(&self) -> &str {
        &self.log
    }

    /// The WS-1 Phase D inputs, with the headless reference's rules.
    fn chrome_input(&mut self, input: &Input) -> Result<(), String> {
        match input {
            Input::ClickToolbarItem { window, title, .. } => {
                self.open_window(*window)?;
                let (item, kind, enabled) = self.toolbar_item(*window, title)?;
                // A disabled item is greyed out, and so is one a modal
                // surface covers: clicking does nothing.
                let search = matches!(kind, ToolbarItemKind::Search { .. });
                let over = self.over_toolbar(*window);
                if enabled && ModalToolbar::lets_through(over, search) {
                    if kind != ToolbarItemKind::Button {
                        return Err(format!("toolbar item {title:?} is not a button"));
                    }
                    self.event(Event::ToolbarAction {
                        window: *window,
                        item,
                    });
                }
            }
            Input::TypeInToolbarSearch {
                window,
                title,
                text,
                ..
            } => {
                self.open_window(*window)?;
                let item = self
                    .mirror
                    .toolbars
                    .get(window)
                    .and_then(|t| {
                        t.items
                            .iter()
                            .find(|i| crate::headless::is_search(i, title))
                    })
                    .filter(|i| i.enabled && self.topmost_modal(*window).is_none())
                    .map(|i| i.id)
                    .ok_or_else(|| {
                        format!(
                            "no enabled native toolbar search field {title:?} in window {}",
                            window.0
                        )
                    })?;
                self.mirror
                    .toolbar_search_text
                    .insert((*window, item), text.clone());
                self.event(Event::ToolbarSearchChanged {
                    window: *window,
                    item,
                    text: text.clone(),
                });
            }
            Input::ClickStatusItem { title, button, .. } => {
                let (id, menu) = self
                    .mirror
                    .status_items
                    .iter()
                    .find(|(_, item)| item.title == *title)
                    .map(|(id, item)| (*id, item.menu.clone()))
                    .ok_or_else(|| format!("no status item {title:?}"))?;
                // An item with a menu opens it instead of reporting a click.
                match menu {
                    None => self.event(Event::StatusItemClicked {
                        id,
                        button: *button,
                    }),
                    Some(menu) => {
                        if let Some(item) = menu.items().first().map(|item| item.id) {
                            self.event(Event::StatusMenuShown { id, item });
                        }
                    }
                }
            }
            Input::DragSplitDivider {
                id,
                divider,
                position,
            } => self.drag_divider(*id, *divider, *position)?,
            Input::SimulateReopen => {
                let has_visible_windows = self.mirror.windows.values().any(|w| w.open);
                self.event(Event::Reopen {
                    has_visible_windows,
                });
            }
            Input::SimulateQuitRequest => self.event(Event::QuitRequested),
            Input::WebNavigate { id, url } => {
                self.web_view(*id)?;
                self.mirror.next_navigation += 1;
                let navigation = self.mirror.next_navigation;
                self.event(Event::NavigationRequested(
                    NavigationRequest::new(*id, navigation, url.as_str())
                        .kind(NavigationKind::LinkActivated)
                        .new_window(false),
                ));
                if self.mirror.widgets.contains_key(id) {
                    let allow = *self
                        .mirror
                        .navigation_decisions
                        .get(&navigation)
                        .ok_or_else(|| {
                            format!("the core did not decide navigation {navigation}")
                        })?;
                    let download = self.mirror.download_navigations.remove(&navigation);
                    if download && !self.core.can_begin_download(*id, false, 0, 0) {
                        self.event(Event::WebDownloadsMissed {
                            id: *id,
                            missed: Box::new(DownloadsMissed {
                                reason: DownloadsMissedReason::Limit,
                                count: 1,
                                url: url.clone(),
                                origin: None,
                                trusted: false,
                            }),
                        });
                    } else if download {
                        let download = navigation;
                        self.event(Event::WebDownloadRequested(Box::new(WebDownloadRequest {
                            id: *id,
                            download,
                            url: url.clone(),
                            name: String::new(),
                            mime: String::new(),
                            size: None,
                            origin: None,
                            trusted: false,
                            user_initiated: None,
                        })));
                    } else if allow {
                        self.load(*id, url.clone());
                    }
                }
            }
            Input::WebSetPageTitle { id, title } => {
                self.web_view(*id)?;
                // The reference reports a title only when it changes.
                if self.page_titles.get(id).map_or("", String::as_str) != title {
                    self.page_titles.insert(*id, title.clone());
                    self.event(Event::WebViewTitleChanged {
                        id: *id,
                        title: title.clone(),
                    });
                }
            }
            Input::WebPostFromPage { id, message } => {
                self.web_view(*id)?;
                self.event(Event::WebViewMessage {
                    id: *id,
                    message: message.clone(),
                });
            }
            Input::InterceptOpenUrl => {}
            other => return Err(format!("the recorder does not model {}", other.describe())),
        }
        Ok(())
    }

    fn web_view(&self, id: WidgetId) -> Result<(), String> {
        let w = self
            .mirror
            .widgets
            .get(&id)
            .ok_or_else(|| format!("no widget {id}"))?;
        match w.kind {
            WidgetKind::WebView => Ok(()),
            kind => Err(format!("{id} is a {kind:?}, not a web view")),
        }
    }

    /// The native toolbar item titled `title` on `window`: its id, kind
    /// and whether it is enabled.
    fn toolbar_item(
        &self,
        window: WindowId,
        title: &str,
    ) -> Result<(ToolbarItemId, ToolbarItemKind, bool), String> {
        self.mirror
            .toolbars
            .get(&window)
            .and_then(|t| t.items.iter().find(|i| i.title == title))
            .map(|i| (i.id, i.kind.clone(), i.enabled))
            .ok_or_else(|| format!("no native toolbar item {title:?} in window {}", window.0))
    }

    /// `HeadlessUi::drag_divider`'s rules.
    fn drag_divider(&mut self, id: WidgetId, divider: usize, position: f32) -> Result<(), String> {
        let w = self
            .mirror
            .widgets
            .get(&id)
            .ok_or_else(|| format!("no widget {id}"))?;
        if w.kind != WidgetKind::SplitView {
            return Err(format!("{id} is a {:?}, not a split view", w.kind));
        }
        let mut panes = w.split_panes.clone();
        if divider + 1 >= panes.len() {
            return Err(format!("{id} has no divider {divider}"));
        }
        let total = w.frame.map_or(0.0, |f| f.width);
        let offsets = split_pane_offsets_in(&panes, total);
        let shown = split_shown_sizes(&panes, total);
        let start = offsets[divider];
        let wanted = (position - start).max(0.0);
        let pane = &mut panes[divider];
        if pane.collapsible && wanted < pane.min / 2.0 {
            pane.collapsed = true;
        } else {
            pane.collapsed = false;
            let last = panes.len() - 1;
            let after: f32 = panes[divider + 1..]
                .iter()
                .enumerate()
                .map(|(k, p)| {
                    if p.collapsed {
                        0.0
                    } else if divider + 1 + k == last {
                        p.min + SPLIT_DIVIDER_THICKNESS
                    } else {
                        shown[divider + 1 + k] + SPLIT_DIVIDER_THICKNESS
                    }
                })
                .sum();
            let pane = &mut panes[divider];
            let room = (total - start - after).max(pane.min);
            pane.size = wanted.clamp(pane.min, pane.max.min(room)).round();
        }
        if self.mirror.widgets[&id].split_panes == panes {
            return Ok(());
        }
        let change = SplitChange::new(
            id,
            panes.iter().map(|p| p.size).collect(),
            panes.iter().map(|p| p.collapsed).collect(),
        );
        self.mirror
            .widgets
            .get_mut(&id)
            .expect("live widget")
            .split_panes = panes;
        self.event(Event::SplitChanged(change));
        Ok(())
    }

    /// The `Prop`, `Event` and `Mutation` variants seen so far.
    pub fn coverage(&self) -> &Coverage {
        &self.coverage
    }

    fn apply(&mut self, batch: Vec<Mutation>) {
        for m in &batch {
            let _ = writeln!(self.log, "{m:?}");
            self.coverage.mutations.insert(variant_name(m));
            match m {
                Mutation::Create { props, .. } => {
                    for prop in props {
                        self.coverage.props.insert(variant_name(prop));
                    }
                }
                Mutation::SetProp { prop, .. } => {
                    self.coverage.props.insert(variant_name(prop));
                }
                _ => {}
            }
        }
        let reports = self.mirror.apply(&batch);
        self.mirror.scroll_pending();
        let focus_requests = self.mirror.take_focus_requests();
        self.mirror
            .assert_document_order(self.core.document_order());
        // Before anything of this batch is told, as `HeadlessUi` does.
        let windows = self.mirror.windows.keys();
        let shown = windows.map(|window| (*window, self.topmost_modal(*window)));
        self.modal_changes.note(shown);
        // The headless reference's order after a batch: closed context
        // menus, the press and the capture of a hidden widget, then focus.
        for (id, opening) in self.mirror.take_closed_menus() {
            self.event(Event::ContextMenuClosed { id, opening });
        }
        if self
            .mirror
            .press_target
            .is_some_and(|id| !self.mirror.widgets.contains_key(&id) || self.mirror.is_hidden(id))
        {
            self.mirror.press_target = None;
        }
        if let Some(capture) = self.mirror.capture {
            if self.mirror.is_hidden(capture.widget) {
                self.mirror.capture = None;
                let (x, y) = capture.last;
                self.event(Event::Pointer(
                    PointerEvent::new(capture.widget, PointerPhase::Cancel, x, y)
                        .button(Some(capture.button)),
                ));
            }
        }
        // Focus, with the headless reference's semantics. A focused widget
        // that became hidden or disabled loses focus.
        if let Some(id) = self.mirror.focused {
            if !self.mirror.can_take_focus(id) {
                self.mirror.focused = None;
                self.event(Event::FocusChanged { id, focused: false });
            }
        }
        // Requests take effect after the full batch; one for a widget that
        // cannot take focus (gone, hidden, disabled, not focusable) is
        // ignored.
        for id in focus_requests {
            if self.mirror.widgets.contains_key(&id) {
                self.move_focus(Some(id));
            }
        }
        // A toolbar search field takes focus from its window's widget (one
        // focus owner), as the headless reference does.
        for (window, item) in std::mem::take(&mut self.mirror.toolbar_focus_requests) {
            if self
                .mirror
                .focused
                .is_some_and(|id| self.window_of(id) == Some(window))
            {
                self.move_focus(None);
            }
            self.mirror.focused_toolbar_item.insert(window, item);
        }
        for (window, appearance) in reports {
            self.event(Event::WindowAppearanceChanged { window, appearance });
        }
        for (id, download) in std::mem::take(&mut self.mirror.cancelled_downloads) {
            if self.mirror.widgets.contains_key(&id) {
                self.event(Event::WebDownloadChanged(WebDownloadChange {
                    id,
                    download,
                    state: WebDownloadState::Cancelled,
                }));
            }
        }
        // Reloads of a failed address, as headless retries them.
        for (id, url) in std::mem::take(&mut self.mirror.reload_retries) {
            if self.mirror.widgets.contains_key(&id) {
                self.load(id, url);
            }
        }
        for (window, insets) in std::mem::take(&mut self.mirror.inset_reports) {
            self.event(Event::WindowInsetsChanged { window, insets });
        }
        // A cell grid's requests: a snapshot it lacks, then pastes.
        let grids: Vec<WidgetId> = self.mirror.grids.keys().copied().collect();
        for id in grids {
            while let Some(grid) = self.mirror.grids.get_mut(&id) {
                let request = if let Some(have) = grid.snapshot.take() {
                    Event::CellSnapshotRequested { id, have }
                } else if !grid.pastes.is_empty() {
                    Event::CellPaste {
                        id,
                        text: grid.pastes.remove(0),
                    }
                } else {
                    break;
                };
                self.event(request);
            }
        }
    }

    /// Move focus to `target` (or clear it), as the headless reference
    /// does: the old owner hears `FocusChanged(false)` first. If its handler
    /// moved focus itself, that newer move wins; if it made the target
    /// unable to take focus, focus stays cleared and the target hears
    /// nothing.
    fn move_focus(&mut self, target: Option<WidgetId>) {
        if target.is_some_and(|id| !self.mirror.can_take_focus(id)) || self.mirror.focused == target
        {
            return;
        }
        if let Some(old) = self.mirror.focused.take() {
            self.event(Event::FocusChanged {
                id: old,
                focused: false,
            });
            if self.mirror.focused.is_some() {
                return;
            }
        }
        if let Some(id) = target.filter(|id| self.mirror.can_take_focus(*id)) {
            // A widget taking focus takes it from a toolbar search field.
            if let Some(window) = self.window_of(id) {
                self.mirror.focused_toolbar_item.remove(&window);
            }
            self.mirror.focused = Some(id);
            self.event(Event::FocusChanged { id, focused: true });
        }
    }

    /// Web view `id` loads `url`, as the headless reference does: one
    /// under `.invalid` fails, any other loads.
    fn load(&mut self, id: WidgetId, url: String) {
        if let Some(w) = self.mirror.widgets.get_mut(&id) {
            if never_resolves(&url) {
                w.failed_url = Some(url.clone());
                w.failures += 1;
            } else {
                w.failed_url = None;
            }
        }
        if never_resolves(&url) {
            self.event(Event::WebViewLoadFailed(WebViewFailure::new(
                id,
                url.as_str(),
                WebViewFailureReason::HostNotFound,
            )));
        } else {
            self.event(Event::WebViewNavigated { id, url });
        }
    }

    /// Deliver an event and apply the batch it returns.
    pub fn event(&mut self, event: Event) {
        let _ = writeln!(self.log, "> {event:?}");
        self.coverage.events.insert(variant_name(&event));
        let batch = self.core.handle_event(event);
        self.apply(batch);
    }

    fn text_input(&mut self, id: WidgetId) -> Result<&mut MirrorWidget, String> {
        let w = self.widget(id)?;
        refuse_if_disabled(id, w.enabled, &NativeAction::Focus)?;
        match w.kind {
            WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::TextArea => Ok(w),
            kind => Err(format!("IME composition does not apply to a {kind:?}")),
        }
    }

    /// Commit (`Some`) or cancel (`None`) a composition, as the headless
    /// reference does.
    fn end_composition(&mut self, id: WidgetId, committed: Option<&String>) -> Result<(), String> {
        let w = self.text_input(id)?;
        if !w.composing {
            return Err(format!("no composition in progress on {id}"));
        }
        let base = w.composition_base.take();
        w.text = match committed {
            Some(text) => text.clone(),
            None => base.unwrap_or_default(),
        };
        w.composing = false;
        let discarded = w.deferred_text.take().is_some();
        let text = w.text.clone();
        self.event(Event::TextEdited(
            TextEdit::new(id, text)
                .discarded_text(discarded)
                .cancelled(committed.is_none()),
        ));
        Ok(())
    }

    /// Every widget of `window` in native order (parents before content).
    fn widgets_in_order(&self, window: WindowId) -> Vec<WidgetId> {
        let positions = document_positions([window], |parent| {
            self.mirror
                .children
                .get(&parent)
                .cloned()
                .unwrap_or_default()
        });
        let mut ids: Vec<(u64, WidgetId)> = positions.into_iter().map(|(id, n)| (n, id)).collect();
        ids.sort();
        ids.into_iter().map(|(_, id)| id).collect()
    }

    fn window_of(&self, id: WidgetId) -> Option<WindowId> {
        let mut id = id;
        loop {
            match self.mirror.widgets.get(&id)?.parent {
                NativeParent::Window(window) => return Some(window),
                parent => id = crate::tree::container_of(parent)?,
            }
        }
    }

    /// The key-view loop, as `HeadlessUi::tab`.
    fn tab(&mut self, window: WindowId, forward: bool) {
        let modal = self.topmost_modal(window);
        let mut order: Vec<WidgetId> = self
            .widgets_in_order(window)
            .into_iter()
            .filter(|id| self.mirror.can_take_focus(*id))
            .filter(|id| modal.is_none_or(|modal| self.is_inside(*id, modal)))
            .collect();
        if order.is_empty() {
            return;
        }
        if !forward {
            order.reverse();
        }
        let next = match self
            .mirror
            .focused
            .and_then(|f| order.iter().position(|id| *id == f))
        {
            Some(i) => order[(i + 1) % order.len()],
            None => order[0],
        };
        self.move_focus(Some(next));
    }

    /// `modifiers` in the scenario's (the host's) convention, in the
    /// core's platform's, as `HeadlessUi::platform_modifiers`.
    fn platform_modifiers(&self, modifiers: Modifiers) -> Modifiers {
        modifiers.for_platform(
            aluminium_core::Platform::current(),
            self.core.keyboard_platform(),
        )
    }

    /// What the modal surfaces leave of the toolbar, as `HeadlessUi`'s.
    fn over_toolbar(&self, window: WindowId) -> Option<ModalToolbar> {
        let shown = self.widgets_in_order(window).into_iter();
        let modal = shown
            .filter(|id| !self.mirror.is_hidden(*id))
            .map(|id| &self.mirror.widgets[&id])
            .filter(|w| w.modal);
        ModalToolbar::together(modal.map(|w| w.modal_toolbar))
    }

    /// The topmost visible modal surface in `window`, as `HeadlessUi`'s.
    fn topmost_modal(&self, window: WindowId) -> Option<WidgetId> {
        self.widgets_in_order(window)
            .into_iter()
            .rev()
            .find(|id| self.mirror.widgets[id].modal && !self.mirror.is_hidden(*id))
    }

    /// Whether `id` lies inside the container `ancestor`.
    fn is_inside(&self, id: WidgetId, ancestor: WidgetId) -> bool {
        let mut current = self
            .mirror
            .widgets
            .get(&id)
            .and_then(|w| crate::tree::container_of(w.parent));
        while let Some(c) = current {
            if c == ancestor {
                return true;
            }
            current = self
                .mirror
                .widgets
                .get(&c)
                .and_then(|w| crate::tree::container_of(w.parent));
        }
        false
    }

    /// The widget a key pressed in `window` goes to first: the focused one,
    /// if it is in that window and in its topmost modal surface, if any.
    fn hears_keys(&self, window: WindowId) -> Option<WidgetId> {
        let modal = self.topmost_modal(window);
        self.mirror.focused.filter(|id| {
            self.window_of(*id) == Some(window)
                && modal.is_none_or(|modal| self.is_inside(*id, modal))
        })
    }

    /// Keyboard dispatch, as `HeadlessUi::press_key`: while a modal surface
    /// is shown, only the widgets inside the topmost one take keys.
    fn press_key(&mut self, window: WindowId, key: Key, modifiers: Modifiers) {
        let plain = modifiers.is_empty();
        let modal = self.topmost_modal(window);
        let changes = self.modal_changes.count(window);
        if let Some(id) = self.hears_keys(window) {
            let w = &self.mirror.widgets[&id];
            let (kind, clickable, focusable, composing, checked) =
                (w.kind, w.clickable, w.focusable, w.composing, w.checked);
            if composing {
                return;
            }
            let text_entry = matches!(
                kind,
                WidgetKind::TextInput
                    | WidgetKind::SecureInput
                    | WidgetKind::TextArea
                    | WidgetKind::NumberInput
            );
            if text_entry && is_editing_key(key, modifiers, self.core.keyboard_platform()) {
                return;
            }
            match kind {
                WidgetKind::TextArea if key == Key::Enter && !modifiers.has_control_or_meta() => {
                    return
                }
                WidgetKind::TextInput | WidgetKind::SecureInput if key == Key::Enter && plain => {
                    self.event(Event::Submitted { id });
                    // One key, one owner: a submit handler that showed or
                    // closed a modal, or both, took the key with it.
                    if self.modal_changes.count(window) != changes {
                        return;
                    }
                }
                WidgetKind::Button if key == Key::Space && plain => {
                    self.event(Event::Clicked { id });
                    return;
                }
                WidgetKind::Checkbox | WidgetKind::Switch if key == Key::Space && plain => {
                    let value = !checked;
                    self.mirror.widgets.get_mut(&id).expect("focused").checked = value;
                    self.event(Event::Toggled { id, value });
                    return;
                }
                WidgetKind::Surface if focusable => {
                    self.event(Event::KeyDown { id, key, modifiers });
                    if self.core.key_consumed() || self.modal_changes.count(window) != changes {
                        return;
                    }
                    if clickable
                        && key == Key::Space
                        && plain
                        && self.mirror.focused == Some(id)
                        && self.mirror.can_take_focus(id)
                    {
                        self.event(Event::Clicked { id });
                        return;
                    }
                }
                // The core decides whose a grid's keys are (WAVE6.md §6.4);
                // what the text system types is not a key too.
                WidgetKind::CellGrid => {
                    let types = matches!(key, Key::Character(_) | Key::Space)
                        && (plain || modifiers == Modifiers::SHIFT);
                    if types && self.mirror.widgets[&id].cell_input {
                        return;
                    }
                    self.event(Event::KeyDown { id, key, modifiers });
                    if self.core.key_consumed() || self.modal_changes.count(window) != changes {
                        return;
                    }
                }
                WidgetKind::Slider | WidgetKind::Select | WidgetKind::RadioGroup
                    if matches!(
                        key,
                        Key::ArrowLeft
                            | Key::ArrowRight
                            | Key::ArrowUp
                            | Key::ArrowDown
                            | Key::Home
                            | Key::End
                            | Key::PageUp
                            | Key::PageDown
                            | Key::Space
                    ) =>
                {
                    return;
                }
                _ => {}
            }
        }
        if !self.mirror.windows.get(&window).is_some_and(|w| w.open) {
            return;
        }
        let in_order: Vec<WidgetId> = self
            .widgets_in_order(window)
            .into_iter()
            .filter(|id| {
                let w = &self.mirror.widgets[id];
                w.enabled
                    && !self.mirror.is_hidden(*id)
                    && modal.is_none_or(|modal| self.is_inside(*id, modal))
            })
            .collect();
        let kind = |id: &WidgetId| self.mirror.widgets[id].kind;
        // Clickable surfaces take key equivalents and roles (themed buttons)
        // in document order with the buttons; one that is no button to a user
        // (a popover's scrim) has Return or Escape before them all, as in
        // `HeadlessUi::press_key`.
        let clickable_surface =
            |id: &WidgetId| kind(id) == WidgetKind::Surface && self.mirror.widgets[id].clickable;
        let buttons: Vec<WidgetId> = in_order
            .iter()
            .copied()
            .filter(|id| kind(id) == WidgetKind::Button || clickable_surface(id))
            .collect();
        let shortcut = Shortcut::new(key, modifiers);
        let by_equivalent = buttons
            .iter()
            .copied()
            .find(|id| self.mirror.widgets[id].key_equivalent == Some(shortcut));
        let by_role = || {
            let role = match (key, plain) {
                (Key::Enter, true) => ButtonRole::Default,
                (Key::Escape, true) => ButtonRole::Cancel,
                _ => return None,
            };
            let mut with_role = buttons
                .iter()
                .copied()
                .filter(|id| self.mirror.widgets[id].button_role == role);
            let unseen = with_role
                .clone()
                .rev()
                .find(|id| clickable_surface(id) && self.mirror.widgets[id].a11y_hidden);
            unseen.or_else(|| with_role.next())
        };
        if let Some(hit) = by_equivalent.or_else(by_role) {
            self.event(Event::Clicked { id: hit });
        }
    }

    fn widget(&mut self, id: WidgetId) -> Result<&mut MirrorWidget, String> {
        self.mirror
            .widgets
            .get_mut(&id)
            .ok_or_else(|| format!("no widget {id}"))
    }
}

impl ScenarioTarget for RecordingTarget {
    fn tree(&self) -> Tree {
        self.mirror.tree()
    }

    fn perform(&mut self, id: WidgetId, action: &NativeAction) -> Result<(), String> {
        use WidgetKind as K;
        let w = self.widget(id)?;
        refuse_if_disabled(id, w.enabled, action)?;
        if let (NativeAction::Select(index), K::Surface) = (action, w.kind) {
            return self.select_in_drop_down(id, *index);
        }
        let wrong_kind =
            |w: &MirrorWidget| Err(format!("{action:?} does not apply to a {:?}", w.kind));
        let event = match action {
            NativeAction::Click => Some(Event::Clicked { id }),
            NativeAction::SetText(text) => match w.kind {
                K::TextInput | K::SecureInput | K::TextArea => {
                    w.text = text.clone();
                    w.composing = false;
                    w.composition_base = None;
                    if w.deferred_text.take().is_some() {
                        Some(Event::TextEdited(
                            TextEdit::new(id, text.clone()).discarded_text(true),
                        ))
                    } else {
                        Some(Event::TextChanged {
                            id,
                            text: text.clone(),
                        })
                    }
                }
                // Typed into a cell grid through its text system, as in the
                // headless reference; a read-only grid takes none.
                K::CellGrid if w.cell_input => Some(Event::CellText {
                    id,
                    text: text.clone(),
                }),
                K::CellGrid => None,
                _ => return wrong_kind(w),
            },
            NativeAction::Submit => match w.kind {
                K::TextInput | K::SecureInput => Some(Event::Submitted { id }),
                _ => return wrong_kind(w),
            },
            NativeAction::Toggle => match w.kind {
                K::Checkbox | K::Switch => {
                    w.checked = !w.checked;
                    Some(Event::Toggled {
                        id,
                        value: w.checked,
                    })
                }
                _ => return wrong_kind(w),
            },
            NativeAction::SetValue(value) => match w.kind {
                K::Slider => {
                    w.value = match w.step > 0.0 {
                        true => snap_to_step(*value, w.min, w.max, w.step),
                        false => *value,
                    };
                    Some(Event::ValueChanged { id, value: w.value })
                }
                K::NumberInput => {
                    w.value = aluminium_core::protocol::clamp_to_range(*value, w.min, w.max);
                    Some(Event::ValueChanged { id, value: w.value })
                }
                _ => return wrong_kind(w),
            },
            // An arrow click at a bound changes nothing and emits nothing.
            NativeAction::Step(up) => match w.kind {
                K::NumberInput => {
                    let delta = if *up { w.step } else { -w.step };
                    let value =
                        aluminium_core::protocol::clamp_to_range(w.value + delta, w.min, w.max);
                    (value != w.value).then(|| {
                        w.value = value;
                        Event::ValueChanged { id, value }
                    })
                }
                // With a step of its own; else the amount is the platform's.
                K::Slider if w.step > 0.0 => {
                    let value = next_step(w.value, w.min, w.max, w.step, *up);
                    (value != w.value).then(|| {
                        w.value = value;
                        Event::ValueChanged { id, value }
                    })
                }
                _ => return wrong_kind(w),
            },
            NativeAction::Select(index) => match w.kind {
                K::Select | K::RadioGroup if *index < w.items.len() => {
                    w.selected = *index;
                    Some(Event::SelectionChanged { id, index: *index })
                }
                K::Select | K::RadioGroup => {
                    return Err(format!(
                        "index {index} out of range ({} items)",
                        w.items.len()
                    ))
                }
                _ => return wrong_kind(w),
            },
            NativeAction::SetDate(value) => match w.kind {
                K::DatePicker => Some(Event::DateChanged { id, value: *value }),
                _ => return wrong_kind(w),
            },
            NativeAction::SetColor { color, committed } => match w.kind {
                K::ColorWell => Some(Event::ColorChanged {
                    id,
                    color: *color,
                    committed: *committed,
                }),
                _ => return wrong_kind(w),
            },
            NativeAction::Hover(hovered) => Some(Event::HoverChanged {
                id,
                hovered: *hovered,
            }),
            NativeAction::Focus => {
                self.move_focus(Some(id));
                None
            }
            other => return Err(format!("recorder does not support {other:?}")),
        };
        if let Some(event) = event {
            self.event(event);
        }
        self.answer_pending()
    }

    fn input(&mut self, input: &Input) -> Result<(), String> {
        match input {
            Input::Key {
                window,
                key,
                modifiers,
            } => {
                if !self.mirror.windows.contains_key(window) {
                    return Err(format!("no window {}", window.0));
                }
                // The input method has first refusal on every key, Tab
                // included (see the headless reference).
                let modifiers = self.platform_modifiers(*modifiers);
                let focused = self.hears_keys(*window);
                let grid_focused = focused.is_some_and(|id| self.mirror.grids.contains_key(&id));
                // A text area's Tab, by the rule of its `TextTabKey`.
                let area = focused.and_then(|id| {
                    let w = self.mirror.widgets.get(&id)?;
                    (w.kind == WidgetKind::TextArea && !self.composing_in(*window))
                        .then(|| w.tab_key.press(*key, modifiers, w.enabled))?
                        .map(|press| (id, press))
                });
                match area {
                    Some((id, TextTabPress::Types)) => {
                        // The mirror keeps no caret: at the end, where it is
                        // after typing.
                        let w = self.mirror.widgets.get_mut(&id).expect("focused");
                        w.text.push('\t');
                        let text = w.text.clone();
                        self.event(Event::TextChanged { id, text });
                        return self.answer_pending();
                    }
                    Some((_, TextTabPress::Nothing)) => return Ok(()),
                    Some((_, TextTabPress::LeavesFirst { forward })) => {
                        self.tab(*window, forward);
                        return self.answer_pending();
                    }
                    _ => {}
                }
                match tab_direction(*key, modifiers) {
                    // A cell grid has the first say on Tab (see the headless
                    // driver).
                    Some(forward) if !self.composing_in(*window) && grid_focused => {
                        self.press_key(*window, *key, modifiers);
                        if !self.core.key_consumed() {
                            self.tab(*window, forward);
                        }
                    }
                    Some(forward) if !self.composing_in(*window) => self.tab(*window, forward),
                    _ => self.press_key(*window, *key, modifiers),
                }
            }
            // A cell grid's input method, as in the headless reference.
            Input::Compose { id, text } if self.mirror.grids.contains_key(id) => {
                let w = self.widget(*id)?;
                if w.cell_input && w.enabled {
                    self.mirror.grids.get_mut(id).expect("a grid").composing = Some(text.clone());
                    self.event(Event::CellComposition {
                        id: *id,
                        text: text.clone(),
                        caret: text.chars().count() as u32,
                    });
                }
            }
            Input::CommitComposition { id, text } if self.mirror.grids.contains_key(id) => {
                let grid = self.mirror.grids.get_mut(id).expect("a grid");
                if grid.composing.take().is_none() {
                    return Err(format!("no composition in progress on {id}"));
                }
                self.event(Event::CellText {
                    id: *id,
                    text: text.clone(),
                });
                self.event(Event::CellComposition {
                    id: *id,
                    text: String::new(),
                    caret: 0,
                });
            }
            Input::CancelComposition { id } if self.mirror.grids.contains_key(id) => {
                let grid = self.mirror.grids.get_mut(id).expect("a grid");
                if grid.composing.take().is_none() {
                    return Err(format!("no composition in progress on {id}"));
                }
                self.event(Event::CellComposition {
                    id: *id,
                    text: String::new(),
                    caret: 0,
                });
            }
            Input::Compose { id, text } => {
                let w = self.text_input(*id)?;
                let before = std::mem::replace(&mut w.text, text.clone());
                w.composing = true;
                w.composition_base.get_or_insert(before);
                self.event(Event::TextEdited(
                    TextEdit::new(*id, text.clone()).composing(true),
                ));
            }
            Input::CommitComposition { id, text } => self.end_composition(*id, Some(text))?,
            Input::CancelComposition { id } => self.end_composition(*id, None)?,
            Input::Scale { window, scale } => {
                if !self.mirror.windows.contains_key(window) {
                    return Err(format!("no window {}", window.0));
                }
                // Headless starts every window at scale 1 and reports only
                // changes.
                let previous = self.scales.insert(*window, *scale).unwrap_or(1.0);
                if previous != *scale {
                    self.event(Event::WindowScaleChanged {
                        window: *window,
                        scale: *scale,
                    });
                }
            }
            Input::SystemAppearance(appearance) => {
                self.mirror.system_appearance = *appearance;
                let windows: Vec<WindowId> = self.mirror.windows.keys().copied().collect();
                for window in windows {
                    let w = self.mirror.windows.get_mut(&window).expect("known window");
                    if w.appearance == WindowAppearance::System && w.effective != *appearance {
                        w.effective = *appearance;
                        self.event(Event::WindowAppearanceChanged {
                            window,
                            appearance: *appearance,
                        });
                    }
                }
            }
            Input::RespondToNextFileDialog(_)
            | Input::RespondToNextFilePanel(_)
            | Input::RespondToNextContextMenu(_)
            | Input::HoldNextContextMenu
            | Input::RespondToNextAlert(_) => {
                self.armed.arm(input);
            }
            Input::ChooseMenuItem { window, path } => {
                self.open_window(*window)?;
                self.choose_menu_item(path)?;
            }
            Input::SecondaryClick { id, x, y } => {
                self.widget(*id)?;
                self.request_context_menu(*id, *x, *y);
            }
            Input::PerformAccessibility { id, action } => {
                let w = self.widget(*id)?;
                if !w.enabled || !w.a11y_actions.offers(*action) {
                    return Err(format!("{id} does not offer {action:?}"));
                }
                self.event(Event::AccessibilityAction {
                    id: *id,
                    action: *action,
                });
            }
            Input::AdjustAccessibility { id, value } => {
                if !self.widget(*id)?.enabled {
                    return Err(format!("{id} is disabled"));
                }
                self.event(Event::AccessibilityAdjusted {
                    id: *id,
                    value: *value,
                });
            }
            Input::PointerDown {
                window,
                x,
                y,
                press,
            } => {
                self.open_window(*window)?;
                let modifiers = self.platform_modifiers(press.modifiers);
                self.pointer_down(
                    *window,
                    (*x, *y),
                    press.button,
                    modifiers,
                    press.click_count,
                );
            }
            Input::PointerMove { window, x, y, .. } => {
                self.open_window(*window)?;
                self.pointer_move(*window, *x, *y);
            }
            Input::PointerUp {
                window,
                x,
                y,
                press,
            } => {
                self.open_window(*window)?;
                self.pointer_up(*window, *x, *y, press.button);
            }
            Input::PointerCancel { window } => {
                self.open_window(*window)?;
                self.pointer_cancel();
            }
            Input::SimulateEnvironment(environment) => {
                if self.mirror.environment != *environment {
                    self.mirror.environment = *environment;
                    self.event(Event::EnvironmentChanged(*environment));
                }
            }
            Input::Wake => self.event(Event::Wake),
            other => self.chrome_input(other)?,
        }
        self.answer_pending()
    }

    fn cells(&self, id: WidgetId) -> Result<aluminium_core::inspect::CellsSnapshot, String> {
        let grid = self
            .mirror
            .grids
            .get(&id)
            .ok_or_else(|| format!("{id} is not a cell grid"))?;
        let v = &grid.state.viewport;
        let mut snapshot = aluminium_core::inspect::CellsSnapshot::default();
        snapshot.revision = v.revision;
        snapshot.size = v.size;
        snapshot.top_line = v.top_line;
        snapshot.rows = v.rows_text();
        snapshot.paints = v.rows_paints();
        snapshot.paint_table = v.paints_in_use();
        snapshot.cursor = v.cursor;
        snapshot.selection = v.selection.clone();
        Ok(snapshot)
    }

    fn cell_text(&self, id: WidgetId) -> Result<String, String> {
        let rows = self.cells(id)?.rows;
        let lines: Vec<&str> = rows.iter().map(|l| l.trim_end_matches(' ')).collect();
        Ok(lines.join("\n").trim_end_matches('\n').to_string())
    }

    fn clipboard(&self) -> Result<Option<String>, String> {
        Ok(self.mirror.clipboard.clone())
    }

    fn window_frame(&self, id: WidgetId) -> Result<(WindowId, Rect), String> {
        let window = self
            .window_of(id)
            .ok_or_else(|| format!("{id} is in no window"))?;
        let frame = crate::tree::revealed_frame(
            id,
            |w| self.mirror.widgets.get(&w).map(|w| w.parent),
            |w| self.mirror.absolute_frame(w),
            &self.mirror.scrolled_into_view,
        );
        Ok((window, frame))
    }

    fn scrolled_into_view(&self, id: WidgetId) -> Result<bool, String> {
        if !self.mirror.widgets.contains_key(&id) {
            return Err(format!("{id} is not mounted"));
        }
        Ok(self.mirror.scrolled_into_view.contains(&id))
    }

    fn web_messages(&self, id: WidgetId) -> Result<Vec<String>, String> {
        self.mirror
            .widgets
            .get(&id)
            .map(|w| w.posted_messages.clone())
            .ok_or_else(|| format!("{id} is not mounted"))
    }

    fn web_failures(&mut self, id: WidgetId, _at_least: u32) -> Result<u32, String> {
        self.mirror
            .widgets
            .get(&id)
            .map(|w| w.failures)
            .ok_or_else(|| format!("{id} is not mounted"))
    }

    fn context_menu_items(&self, window: WindowId) -> Result<Option<Vec<String>>, String> {
        Ok(self
            .mirror
            .context_menu
            .as_ref()
            .filter(|shown| self.window_of(shown.widget) == Some(window))
            .map(|shown| crate::scenario::menu_items(&shown.menu)))
    }

    fn alert_titles(&self, window: WindowId) -> Result<Vec<String>, String> {
        Ok(self
            .mirror
            .alerts
            .iter()
            .filter(|(_, (w, _))| *w == Some(window))
            .filter_map(|(id, _)| self.mirror.alert_titles.get(id).cloned())
            .collect())
    }

    fn window_insets(&self, window: WindowId) -> Result<WindowInsets, String> {
        self.mirror
            .windows
            .get(&window)
            .map(|w| w.insets)
            .ok_or_else(|| format!("{window:?} is not open"))
    }

    fn opened_urls(&self) -> Result<Vec<String>, String> {
        Ok(self.mirror.opened_urls.clone())
    }

    fn read_field(&self, id: WidgetId, field: Field) -> Result<Option<String>, String> {
        let w = self
            .mirror
            .widgets
            .get(&id)
            .ok_or_else(|| format!("no widget {id}"))?;
        Ok(field_of(
            w.kind,
            field,
            FieldValues {
                tooltip: w.tooltip.clone(),
                selectable: w.selectable,
                line_limit: w.line_limit,
                truncation: format!("{:?}", w.truncation),
                control_size: format!("{:?}", w.control_size),
                button_style: format!("{:?}", w.button_style),
                indeterminate: w.indeterminate,
                opacity: w.opacity,
                scroll_bars: w.scroll_bars,
            },
        ))
    }

    fn window_action(&mut self, window: WindowId, action: &WindowAction) -> Result<(), String> {
        let w = self
            .mirror
            .windows
            .get_mut(&window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        let event = match action {
            // The user cannot resize a window that is not resizable.
            WindowAction::Resize { .. } if !w.resizable => return self.answer_pending(),
            WindowAction::Resize { width, height } => {
                w.width = *width;
                w.height = *height;
                Event::WindowResized {
                    window,
                    width: *width,
                    height: *height,
                }
            }
            WindowAction::RequestClose => Event::WindowCloseRequested { window },
        };
        self.event(event);
        self.answer_pending()
    }

    /// Same deterministic clock as `HeadlessUi::advance_timers`: due ticks
    /// fire by ascending timer id, skipping timers stopped meanwhile.
    fn wait(&mut self, ms: u64) {
        let mut due = Vec::new();
        for (&id, (period, elapsed)) in &mut self.mirror.timers {
            *elapsed += ms;
            due.extend(std::iter::repeat_n(id, (*elapsed / *period) as usize));
            *elapsed %= *period;
        }
        due.sort_unstable();
        for id in due {
            if self.mirror.timers.contains_key(&id) {
                self.event(Event::Tick { id });
            }
        }
        if let Err(message) = self.answer_pending() {
            panic!("answering after a wait: {message}");
        }
    }

    fn begin_step(&mut self, index: usize, description: &str) {
        let _ = writeln!(self.log, "# step {index}: {description}");
    }
}

/// Keys a focused text-entry control consumes; the same table as the
/// headless reference's (`is_editing_key` in `aluminium-core/src/headless.rs`).
fn is_editing_key(key: Key, modifiers: Modifiers, platform: aluminium_core::Platform) -> bool {
    let shift_only = (modifiers | Modifiers::SHIFT) == Modifiers::SHIFT;
    let primary = Modifiers::primary_for(platform);
    let apple = platform == aluminium_core::Platform::MacOS;
    match key {
        Key::Character(_) if shift_only => true,
        Key::Character(c) => {
            let editing = (modifiers == primary || modifiers == (primary | Modifiers::SHIFT))
                && (matches!(c, 'a' | 'c' | 'v' | 'x' | 'z') || (!apple && c == 'y'));
            let emacs = apple
                && modifiers == Modifiers::CONTROL
                && matches!(
                    c,
                    'a' | 'b' | 'd' | 'e' | 'f' | 'h' | 'k' | 'n' | 'o' | 'p' | 't' | 'v' | 'y'
                );
            let unicode_entry = platform == aluminium_core::Platform::Linux
                && modifiers == (primary | Modifiers::SHIFT)
                && c == 'u';
            editing || emacs || unicode_entry
        }
        Key::Space => shift_only,
        Key::ArrowLeft
        | Key::ArrowRight
        | Key::ArrowUp
        | Key::ArrowDown
        | Key::Home
        | Key::End
        | Key::PageUp
        | Key::PageDown
        | Key::Backspace
        | Key::Delete => true,
        _ => false,
    }
}
