//! Scenario runner over the core's [`HeadlessUi`], the protocol's reference
//! backend. Every batch it applies is checked against the contract (frames
//! after creates, leaf-first destroys, no unknown ids).

use crate::a11y::{A11yNode, AttrValue};
use crate::scenario::{
    refuse_if_disabled, AlertResponse, Field, Input, ScenarioTarget, WindowAction,
};
use crate::tree::{document_positions, state_snapshot, NodeInfo, Tree, WindowInfo};
use aluminium_core::headless::{FakeWidget, HeadlessUi};
use aluminium_core::inspect::{NativeAction, WidgetSnapshot};
use aluminium_core::metrics::ScrollMetrics;
use aluminium_core::{
    App, ButtonRole, Event, HeuristicMeasurer, Key, Modifiers, NativeParent, WidgetId, WidgetKind,
    WindowId,
};
use std::collections::VecDeque;
use std::path::PathBuf;

/// An armed answer to a file panel.
#[derive(Clone, Debug)]
pub(crate) struct FileAnswer {
    /// The chosen paths; `None` cancels.
    pub paths: Option<Vec<PathBuf>>,
    /// Report every path with `FileDialogFinished`
    /// ([`Input::RespondToNextFilePanel`]) rather than the first with the
    /// legacy `FileDialogCompleted` ([`Input::RespondToNextFileDialog`]).
    pub every: bool,
}

/// An armed answer for the next context menu.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum ContextAnswer {
    /// Choose the item at this path, or dismiss with `None`.
    Choose(Option<Vec<String>>),
    /// Leave it up, unanswered ([`Input::HoldNextContextMenu`]).
    Hold,
}

/// What the dialogs, menus and alerts on screen get answered with, in
/// the order the answers were armed. A native test driver answers them the
/// same way: each takes the next armed answer of its kind, and one that
/// opens with nothing armed is cancelled (a file panel) or dismissed (a
/// context menu, an alert).
#[derive(Default, Debug)]
pub(crate) struct Armed {
    pub files: VecDeque<FileAnswer>,
    /// `Some(path)` chooses, `None` dismisses, `Hold` leaves it up.
    pub context_menus: VecDeque<ContextAnswer>,
    /// The context menu on screen was held ([`Input::HoldNextContextMenu`]):
    /// it waits for the next armed answer rather than being dismissed.
    pub held_context_menu: bool,
    pub alerts: VecDeque<AlertResponse>,
    /// Alerts an answer left up (Return with no default button). Each
    /// waits for the next armed answer rather than being dismissed.
    pub held_alerts: std::collections::BTreeSet<u64>,
}

impl Armed {
    /// Arm the answer an input carries; `false` for any other input.
    pub fn arm(&mut self, input: &Input) -> bool {
        match input {
            Input::RespondToNextFileDialog(paths) => self.files.push_back(FileAnswer {
                paths: paths.clone(),
                every: false,
            }),
            Input::RespondToNextFilePanel(paths) => self.files.push_back(FileAnswer {
                paths: paths.clone(),
                every: true,
            }),
            Input::RespondToNextContextMenu(path) => self
                .context_menus
                .push_back(ContextAnswer::Choose(path.clone())),
            Input::HoldNextContextMenu => self.context_menus.push_back(ContextAnswer::Hold),
            Input::RespondToNextAlert(response) => self.alerts.push_back(*response),
            _ => return false,
        }
        true
    }

    /// The answer for the context menu on screen: `Some(Some(path))` to
    /// choose, `Some(None)` to dismiss, `None` to leave it up (held, with
    /// nothing armed since).
    pub fn answer_context_menu(&mut self) -> Option<Option<Vec<String>>> {
        if self.held_context_menu && self.context_menus.is_empty() {
            return None;
        }
        match self.context_menus.pop_front() {
            Some(ContextAnswer::Hold) => {
                self.held_context_menu = true;
                None
            }
            Some(ContextAnswer::Choose(path)) => {
                self.held_context_menu = false;
                Some(path)
            }
            None => {
                self.held_context_menu = false;
                Some(None)
            }
        }
    }

    /// Answer alert `id` (buttons with these roles), the front alert of
    /// its window, with the next armed answer ([`alert_outcome`]):
    /// `Some(button)` to complete it, `None` to leave it up. An alert
    /// already left up takes only an armed answer.
    pub fn answer_alert(
        &mut self,
        id: u64,
        roles: &[ButtonRole],
    ) -> Result<Option<Option<usize>>, String> {
        if self.held_alerts.contains(&id) && self.alerts.is_empty() {
            return Ok(None);
        }
        let outcome = alert_outcome(id, self.alerts.pop_front(), roles)?;
        if outcome.is_some() {
            self.held_alerts.remove(&id);
        } else {
            self.held_alerts.insert(id);
        }
        Ok(outcome)
    }

    /// The next file panel's answer (cancel if none is armed).
    pub fn file(&mut self) -> FileAnswer {
        self.files.pop_front().unwrap_or(FileAnswer {
            paths: None,
            every: false,
        })
    }
}

/// What an answer does to an alert, given the roles of its buttons, as
/// the core's headless reference answers ([`HeadlessUi::press_alert_key`]):
/// `Some(button)` completes it with that button (`None`: no button);
/// `None` leaves it up. An index is checked against the button count.
/// Return chooses the `Default`-role button and, with none, leaves the
/// alert up; Escape (and `Dismiss`, which is pressing Escape) chooses the
/// `Cancel`-role button, or closes the alert without a button; any other
/// key leaves it up.
pub(crate) fn alert_outcome(
    id: u64,
    response: Option<AlertResponse>,
    roles: &[ButtonRole],
) -> Result<Option<Option<usize>>, String> {
    let with_role = |role| roles.iter().position(|r| *r == role);
    match response {
        Some(AlertResponse::Button(index)) if index < roles.len() => Ok(Some(Some(index))),
        Some(AlertResponse::Button(index)) => Err(format!(
            "alert {id} has {} buttons, so button {index} cannot be chosen",
            roles.len()
        )),
        Some(AlertResponse::Key(Key::Enter)) => Ok(with_role(ButtonRole::Default).map(Some)),
        Some(AlertResponse::Key(Key::Escape) | AlertResponse::Dismiss) | None => {
            Ok(Some(with_role(ButtonRole::Cancel)))
        }
        Some(AlertResponse::Key(_) | AlertResponse::Hold) => Ok(None),
    }
}

/// Runs scenarios against [`HeadlessUi`].
///
/// File panels, context menus and alerts are answered as a native test
/// driver answers them (from the answers armed by the steps), after every step, oldest first:
/// file panels, then the context menu, then alerts, repeating while an
/// answer opens another.
pub struct HeadlessTarget {
    pub ui: HeadlessUi,
    /// Keep the launch metrics to override only the scroll style, without
    /// wrapping one override in another on each change.
    shared_metrics: Option<SharedMetrics>,
    armed: Armed,
    /// The items of the last context menu that opened, also once it was
    /// answered (what the loopback driver reports as the platform's menu).
    pub(crate) opened_menu: Option<Vec<String>>,
}

impl HeadlessTarget {
    pub fn new(app: App) -> Self {
        Self::with_capabilities(app, aluminium_core::headless::headless_capabilities())
    }

    /// The reference for `scenario`: its app, declaring its
    /// [`reference_capabilities`](crate::Scenario::reference_capabilities).
    pub fn for_scenario(scenario: &crate::Scenario) -> Self {
        Self::with_capabilities(scenario.app(), scenario.reference_capabilities())
    }

    /// The reference declaring `capabilities` instead of the headless
    /// ones: a native target's shadow declares the backend's, so the core
    /// takes the same paths on both sides (the control tier `Auto`
    /// resolves to, the composed fallbacks for chrome the backend lacks).
    pub fn with_capabilities(app: App, capabilities: aluminium_core::Capabilities) -> Self {
        let mut target = HeadlessTarget {
            ui: HeadlessUi::with_capabilities(app, capabilities),
            shared_metrics: None,
            armed: Armed::default(),
            opened_menu: None,
        };
        target
            .answer_pending()
            .expect("nothing is armed before the first step");
        target
    }

    /// [`with_capabilities`](Self::with_capabilities) with the core on
    /// `metrics` from the start, so the first build already reads them, and
    /// text measured as on their platform
    /// ([`HeuristicMeasurer::for_platform`]): a
    /// native target's shadow runs on its driver's
    /// ([`TestDriverExt::installed_metrics`](crate::TestDriverExt::installed_metrics)).
    pub fn with_metrics(
        app: App,
        capabilities: aluminium_core::Capabilities,
        metrics: std::rc::Rc<dyn aluminium_core::PlatformMetrics>,
    ) -> Self {
        let core = aluminium_core::UiCore::new(app);
        core.set_measurer(HeuristicMeasurer::for_platform(metrics.platform()));
        let metrics = SharedMetrics {
            scroll: metrics.scroll_metrics(),
            base: metrics,
        };
        core.set_metrics(metrics.clone());
        let mut ui = HeadlessUi::from_core(core, capabilities);
        let batch = ui.core().init();
        ui.apply_mutations(batch);
        let mut target = HeadlessTarget {
            ui,
            shared_metrics: Some(metrics),
            armed: Armed::default(),
            opened_menu: None,
        };
        target
            .answer_pending()
            .expect("nothing is armed before the first step");
        target
    }

    pub(crate) fn set_scroll_metrics(&mut self, scroll: ScrollMetrics) {
        let Some(metrics) = &mut self.shared_metrics else {
            return;
        };
        if metrics.scroll != scroll {
            metrics.scroll = scroll;
            self.ui.core().set_metrics(metrics.clone());
            self.ui.flush();
        }
    }

    /// Whether `id` is a themed drop-down: a surface drawn as a pop-up
    /// button, whose items are in the menu a press opens.
    pub(crate) fn is_drop_down(&self, id: WidgetId) -> bool {
        self.ui.widgets.get(&id).is_some_and(|w| {
            w.kind == WidgetKind::Surface
                && w.role() == aluminium_core::AccessibilityRole::PopUpButton
        })
    }

    /// Press the themed drop-down `id` and leave its menu up, returning the
    /// path to its item at `index` and every item's title. The caller chooses it
    /// ([`choose_in_drop_down`](Self::choose_in_drop_down)) or closes the
    /// menu; on an error the menu is closed already.
    pub(crate) fn open_drop_down(
        &mut self,
        id: WidgetId,
        index: usize,
    ) -> Result<(Vec<String>, Vec<String>), String> {
        refuse_if_disabled(id, self.widget(id)?.enabled, &NativeAction::Select(index))?;
        self.ui.click_id(id);
        let opened = match &self.ui.context_menu {
            Some(shown) if shown.widget == id => drop_down_item(&shown.menu, index)
                .map(|path| (path, crate::scenario::menu_items(&shown.menu))),
            _ => Err(format!("a press on {id} opened no menu")),
        };
        if opened.is_err() {
            self.ui.dismiss_context_menu();
        }
        opened
    }

    /// Choose the item at `path` of the menu
    /// [`open_drop_down`](Self::open_drop_down) left up.
    pub(crate) fn choose_in_drop_down(&mut self, path: &[String]) -> Result<(), String> {
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        self.ui.choose_context_menu_item(&path)?;
        self.answer_pending()
    }

    /// Answer everything on screen that waits for the user (see
    /// [`HeadlessTarget`]).
    fn answer_pending(&mut self) -> Result<(), String> {
        // Work posted from another thread runs now, as a backend's waker
        // runs it as soon as it is posted (`Step::Wake` delivers the event
        // itself).
        self.ui.flush();
        loop {
            if let Some(id) = self.ui.file_dialogs.keys().min().copied() {
                let answer = self.armed.file();
                if answer.every {
                    self.ui
                        .finish_file_dialog(id, answer.paths.unwrap_or_default());
                } else {
                    let path = answer.paths.and_then(|paths| paths.into_iter().next());
                    self.ui.complete_file_dialog(id, path);
                }
            } else if let Some(shown) = &self.ui.context_menu {
                self.opened_menu = Some(crate::scenario::menu_items(&shown.menu));
                match self.armed.answer_context_menu() {
                    Some(Some(path)) => {
                        let path: Vec<&str> = path.iter().map(String::as_str).collect();
                        self.ui.choose_context_menu_item(&path)?;
                    }
                    Some(None) => self.ui.dismiss_context_menu(),
                    // Held: it stays up for the next armed answer.
                    None => return Ok(()),
                }
            } else if let Some(id) = self.ui.alerts.keys().min().copied() {
                // The lowest id is the front alert of its window.
                let roles: Vec<ButtonRole> =
                    self.ui.alerts[&id].buttons.iter().map(|b| b.role).collect();
                match self.armed.answer_alert(id, &roles)? {
                    Some(button) => self.ui.complete_alert(id, button),
                    // Left up: it waits for the next armed answer.
                    None => return Ok(()),
                }
            } else {
                return Ok(());
            }
        }
    }

    fn open_window(&self, window: WindowId) -> Result<(), String> {
        match self.ui.windows.get(&window) {
            Some(w) if w.open => Ok(()),
            Some(_) => Err(format!("window {} is closed", window.0)),
            None => Err(format!("no window {}", window.0)),
        }
    }

    fn widget(&self, id: WidgetId) -> Result<&FakeWidget, String> {
        self.ui
            .widgets
            .get(&id)
            .ok_or_else(|| format!("no widget {id}"))
    }

    fn web_view(&self, id: WidgetId) -> Result<(), String> {
        match self.widget(id)?.kind {
            WidgetKind::WebView => Ok(()),
            kind => Err(format!("{id} is a {kind:?}, not a web view")),
        }
    }

    /// The id of the native toolbar item titled `title` on `window`.
    pub fn toolbar_item(
        &self,
        window: WindowId,
        title: &str,
    ) -> Result<aluminium_core::protocol::ToolbarItemId, String> {
        self.ui
            .toolbar_item(window, title)
            .map(|item| item.id)
            .ok_or_else(|| format!("no native toolbar item {title:?} in window {}", window.0))
    }

    /// The id of the enabled toolbar search field whose placeholder is
    /// `placeholder` (a search field has no title).
    pub fn toolbar_search(
        &self,
        window: WindowId,
        placeholder: &str,
    ) -> Result<aluminium_core::protocol::ToolbarItemId, String> {
        self.ui
            .windows
            .get(&window)
            .and_then(|w| w.toolbar.as_ref())
            .and_then(|t| t.items.iter().find(|i| is_search(i, placeholder)))
            .filter(|i| i.enabled && self.ui.topmost_modal(window).is_none())
            .map(|i| i.id)
            .ok_or_else(|| {
                format!(
                    "no enabled native toolbar search field {placeholder:?} in window {}",
                    window.0
                )
            })
    }

    /// The id of the status item titled `title`.
    pub fn status_item(
        &self,
        title: &str,
    ) -> Result<aluminium_core::protocol::StatusItemId, String> {
        self.ui
            .status_item(title)
            .map(|(id, _)| id)
            .ok_or_else(|| format!("no status item {title:?}"))
    }
}

/// Whether `item` is a toolbar search field with this placeholder.
/// Whether `item` is the search field `placeholder` names (`""`: any
/// search field, the first in the toolbar).
pub(crate) fn is_search(
    item: &aluminium_core::protocol::NativeToolbarItem,
    placeholder: &str,
) -> bool {
    matches!(
        &item.kind,
        aluminium_core::protocol::ToolbarItemKind::Search { placeholder: p }
            if placeholder.is_empty() || p == placeholder
    )
}

/// Widget `id`'s state in driver terms, including whether it has keyboard
/// focus.
pub fn snapshot_in(ui: &HeadlessUi, id: WidgetId) -> Option<WidgetSnapshot> {
    let mut snapshot = snapshot_of(ui.widgets.get(&id)?);
    snapshot.focused = ui.focused() == Some(id);
    Some(snapshot)
}

/// A [`FakeWidget`]'s state in driver terms, without focus (which is the
/// window's, not the widget's; see [`snapshot_in`]). `hidden` is the
/// widget's own `Hidden`; [`Tree::effectively_hidden`] adds its ancestors'.
pub fn snapshot_of(w: &FakeWidget) -> WidgetSnapshot {
    let mut snapshot = state_snapshot(
        w.kind,
        w.frame,
        &w.text,
        w.enabled,
        w.checked,
        w.value,
        w.selected,
        w.items.len(),
    );
    snapshot.hidden = w.hidden;
    snapshot
}

/// The headless tree in backend-neutral terms.
pub fn tree_of(ui: &HeadlessUi) -> Tree {
    let positions = document_positions(ui.windows.keys().copied(), |parent| {
        ui.native_children(parent)
    });
    Tree {
        windows: ui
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
        nodes: ui
            .widgets
            .iter()
            .map(|(id, w)| NodeInfo {
                id: *id,
                parent: w.parent,
                order: positions.get(id).copied().unwrap_or(u64::MAX),
                placeholder: w.placeholder.clone(),
                test_id: w.a11y_identifier.clone(),
                clickable: w.clickable,
                context_menu: w.context_menu,
                button_role: w.button_role,
                role: w.role(),
                presentational: w.is_presentational(),
                a11y_label: w.a11y_label.clone(),
                state: snapshot_in(ui, *id),
            })
            .collect(),
        problems: Vec::new(),
    }
}

/// The path to the item at `index` of a drop-down's open menu, as an armed
/// answer names it (by title). A menu is answered by title, so an item
/// whose title an earlier one shares cannot be chosen by it.
pub(crate) fn drop_down_item(
    menu: &aluminium_core::protocol::NativeMenu,
    index: usize,
) -> Result<Vec<String>, String> {
    use aluminium_core::protocol::NativeMenuEntry;
    let items: Vec<_> = menu
        .entries
        .iter()
        .filter_map(|entry| match entry {
            NativeMenuEntry::Item(item) => Some(item),
            _ => None,
        })
        .collect();
    let item = items
        .get(index)
        .ok_or_else(|| format!("index {index} out of range ({} items)", items.len()))?;
    if !item.enabled {
        return Err(format!("item {index} ({:?}) is disabled", item.title));
    }
    if items[..index].iter().any(|i| i.title == item.title) {
        return Err(format!(
            "item {index} cannot be chosen by its title: an earlier one is {:?} too",
            item.title
        ));
    }
    Ok(vec![item.title.clone()])
}

fn expect_kind(w: &FakeWidget, kinds: &[WidgetKind], action: &NativeAction) -> Result<(), String> {
    if kinds.contains(&w.kind) {
        Ok(())
    } else {
        Err(format!("{action:?} does not apply to a {:?}", w.kind))
    }
}

impl ScenarioTarget for HeadlessTarget {
    fn tree(&self) -> Tree {
        tree_of(&self.ui)
    }

    fn perform(&mut self, id: WidgetId, action: &NativeAction) -> Result<(), String> {
        use WidgetKind as K;
        let w = self.widget(id)?;
        refuse_if_disabled(id, w.enabled, action)?;
        match action {
            NativeAction::Click => self.ui.click_id(id),
            // Typed into a cell grid, through its text system (it holds no
            // text to replace).
            NativeAction::SetText(text) if w.kind == K::CellGrid => self.ui.type_cells(id, text),
            NativeAction::SetText(text) => {
                expect_kind(w, &[K::TextInput, K::SecureInput, K::TextArea], action)?;
                self.ui.type_text(id, text);
            }
            NativeAction::Submit => {
                expect_kind(w, &[K::TextInput, K::SecureInput], action)?;
                self.ui.submit(id);
            }
            NativeAction::Toggle => match w.kind {
                K::Switch => self.ui.flip(id),
                // HeadlessUi toggles checkboxes by label only, so the label
                // must lead back to this checkbox.
                K::Checkbox => {
                    let label = w.text.clone();
                    if self.ui.find_by_text(&label) != Some(id) {
                        return Err(format!(
                            "cannot toggle {id}: an earlier widget shares its label {label:?}"
                        ));
                    }
                    self.ui.toggle(&label);
                }
                _ => return expect_kind(w, &[K::Checkbox, K::Switch], action),
            },
            NativeAction::SetValue(value) => match w.kind {
                K::Slider => self.ui.set_slider(id, *value),
                K::NumberInput => self.ui.commit_number(id, *value),
                _ => return expect_kind(w, &[K::Slider, K::NumberInput], action),
            },
            NativeAction::Step(up) => match w.kind {
                K::Slider => self.ui.step_slider(id, *up),
                K::NumberInput => self.ui.spin(id, *up),
                _ => return expect_kind(w, &[K::Slider, K::NumberInput], action),
            },
            NativeAction::SetDate(value) => {
                expect_kind(w, &[K::DatePicker], action)?;
                self.ui.set_date(id, *value);
            }
            NativeAction::SetColor { color, committed } => {
                expect_kind(w, &[K::ColorWell], action)?;
                self.ui.set_color(id, *color, *committed);
            }
            NativeAction::Select(index) if self.is_drop_down(id) => {
                let (path, _) = self.open_drop_down(id, *index)?;
                self.choose_in_drop_down(&path)?;
            }
            NativeAction::Select(index) => {
                expect_kind(w, &[K::Select, K::RadioGroup], action)?;
                if *index >= w.items.len() {
                    return Err(format!(
                        "index {index} out of range ({} items)",
                        w.items.len()
                    ));
                }
                self.ui.select(id, *index);
            }
            NativeAction::Hover(inside) => self.ui.hover(id, *inside),
            NativeAction::Focus => self.ui.focus(id),
            other => return Err(format!("headless target does not support {other:?}")),
        }
        self.answer_pending()
    }

    fn window_action(&mut self, window: WindowId, action: &WindowAction) -> Result<(), String> {
        if !self.ui.windows.contains_key(&window) {
            return Err(format!("no window {}", window.0));
        }
        match action {
            WindowAction::Resize { width, height } => self.ui.resize(window, *width, *height),
            WindowAction::RequestClose => self.ui.request_close(window),
        }
        self.answer_pending()
    }

    fn wait(&mut self, ms: u64) {
        self.ui.advance_timers(ms);
        if let Err(message) = self.answer_pending() {
            panic!("answering after a wait: {message}");
        }
    }

    fn input(&mut self, input: &Input) -> Result<(), String> {
        match input {
            Input::Key {
                window,
                key,
                modifiers,
            } => {
                if !self.ui.windows.contains_key(window) {
                    return Err(format!("no window {}", window.0));
                }
                // The input method has first refusal on every key, Tab
                // included; then a cell grid or a text area; and Tab nothing
                // took moves the focus (`HeadlessUi::press_key`).
                self.ui.press_key(*window, *key, *modifiers);
            }
            // A cell grid's input method (WAVE6.md §6.4): marked text, then
            // a commit or a cancel.
            Input::Compose { id, text } if self.is_grid(*id) => {
                self.ui.compose_cells(*id, text);
            }
            Input::CommitComposition { id, text } if self.is_grid(*id) => {
                self.grid_composing(*id)?;
                self.ui.commit_cells(*id, text);
            }
            Input::CancelComposition { id } if self.is_grid(*id) => {
                self.grid_composing(*id)?;
                self.ui.cancel_cells_composition(*id);
            }
            Input::Compose { id, text } => {
                self.text_input(*id)?;
                self.ui.compose_text(*id, text);
            }
            Input::CommitComposition { id, text } => {
                self.composing(*id)?;
                self.ui.commit_text(*id, text);
            }
            Input::CancelComposition { id } => {
                self.composing(*id)?;
                self.ui.cancel_composition(*id);
            }
            Input::Scale { window, scale } => {
                if !self.ui.windows.contains_key(window) {
                    return Err(format!("no window {}", window.0));
                }
                self.ui.set_scale(*window, *scale);
            }
            Input::SystemAppearance(appearance) => self.ui.set_appearance(*appearance),
            Input::RespondToNextFileDialog(_)
            | Input::RespondToNextFilePanel(_)
            | Input::RespondToNextContextMenu(_)
            | Input::HoldNextContextMenu
            | Input::RespondToNextAlert(_) => {
                self.armed.arm(input);
            }
            Input::ChooseMenuItem { window, path } => {
                self.open_window(*window)?;
                let path: Vec<&str> = path.iter().map(String::as_str).collect();
                self.ui.choose_menu_item(&path)?;
            }
            Input::SecondaryClick { id, x, y } => {
                self.widget(*id)?;
                // A widget without a context menu ignores it, as natively.
                self.ui.request_context_menu(*id, *x, *y);
            }
            Input::PerformAccessibility { id, action } => {
                self.ui.perform_accessibility(*id, *action)?;
            }
            Input::AdjustAccessibility { id, value } => {
                self.widget(*id)?;
                aluminium_core::inspect::BackendTestDriver::adjust_accessibility(
                    &mut self.ui,
                    *id,
                    *value,
                )?;
            }
            Input::PointerDown {
                window,
                x,
                y,
                press,
            } => {
                self.open_window(*window)?;
                self.ui.pointer_down_with(
                    *window,
                    *x,
                    *y,
                    press.button,
                    press.modifiers,
                    press.click_count,
                );
            }
            // The reference reports hover moves without modifiers.
            Input::PointerMove { window, x, y, .. } => {
                self.open_window(*window)?;
                self.ui.pointer_move(*window, *x, *y);
            }
            Input::PointerUp {
                window,
                x,
                y,
                press,
            } => {
                self.open_window(*window)?;
                self.ui.pointer_up(*window, *x, *y, press.button);
            }
            Input::PointerCancel { window } => {
                self.open_window(*window)?;
                self.ui.pointer_cancel();
            }
            Input::SimulateEnvironment(environment) => self.ui.set_environment(*environment),
            Input::Wake => {
                self.ui.deliver(Event::Wake);
            }
            Input::ClickToolbarItem { window, title, .. } => {
                self.open_window(*window)?;
                let item = self.toolbar_item(*window, title)?;
                // A disabled item is greyed out: clicking does nothing.
                aluminium_core::inspect::BackendTestDriver::click_toolbar_item(
                    &mut self.ui,
                    *window,
                    item,
                )?;
            }
            Input::TypeInToolbarSearch {
                window,
                title,
                text,
                ..
            } => {
                self.open_window(*window)?;
                let item = self.toolbar_search(*window, title)?;
                self.ui.search_toolbar(*window, item, text);
            }
            Input::ClickStatusItem { title, button, .. } => {
                let item = self.status_item(title)?;
                aluminium_core::inspect::BackendTestDriver::click_status_item(
                    &mut self.ui,
                    item,
                    *button,
                )?;
            }
            Input::DragSplitDivider {
                id,
                divider,
                position,
            } => {
                self.widget(*id)?;
                self.ui.drag_divider(*id, *divider, *position)?;
            }
            Input::SimulateReopen => self.ui.reopen(),
            Input::SimulateQuitRequest => {
                self.ui.request_quit();
            }
            Input::WebNavigate { id, url } => {
                self.web_view(*id)?;
                self.ui.navigate(
                    *id,
                    url,
                    aluminium_core::NavigationKind::LinkActivated,
                    false,
                );
            }
            Input::WebSetPageTitle { id, title } => {
                self.web_view(*id)?;
                self.ui.set_page_title(*id, title);
            }
            Input::WebPostFromPage { id, message } => {
                self.web_view(*id)?;
                self.ui.post_from_page(*id, message);
            }
            // The reference only ever records opened URLs.
            Input::InterceptOpenUrl => {}
        }
        self.answer_pending()
    }

    fn clipboard(&self) -> Result<Option<String>, String> {
        Ok(self.ui.chrome.clipboard.clone())
    }

    fn table_rows(
        &self,
        id: WidgetId,
    ) -> Result<Vec<aluminium_core::inspect::TableRowSnapshot>, String> {
        aluminium_core::inspect::BackendTestDriver::table_rows(&self.ui, id)
    }

    fn table_selection(
        &self,
        id: WidgetId,
    ) -> Result<aluminium_core::inspect::TableSelectionSnapshot, String> {
        aluminium_core::inspect::BackendTestDriver::table_selection(&self.ui, id)
    }

    fn table_room(&self, id: WidgetId) -> Result<f32, String> {
        Ok(self.window_frame(id)?.1.height - self.table_header(id)?)
    }

    fn return_key(&self) -> aluminium_core::theme::ReturnKey {
        self.ui.core().return_key()
    }

    fn table_rows_in_view(&self, id: WidgetId) -> Result<Vec<u32>, String> {
        if !self.ui.has_table(id) {
            return Err(format!("{id} is not a table"));
        }
        Ok(self
            .ui
            .table(id)
            .visible()
            .map(|r| (r.first..r.first + r.count).collect())
            .unwrap_or_default())
    }

    fn scroll_table(&mut self, id: WidgetId, top: u32) -> Result<(), String> {
        aluminium_core::inspect::BackendTestDriver::scroll_table(&mut self.ui, id, top)?;
        self.answer_pending()
    }

    fn click_table_row(
        &mut self,
        id: WidgetId,
        index: u32,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        let w = self.widget(id)?;
        refuse_if_disabled(id, w.enabled, &NativeAction::Click)?;
        let count = self.ui.table(id).count;
        if index >= count {
            return Err(format!("row {index} of {count}"));
        }
        self.ui.click_row_with(id, index, modifiers);
        self.answer_pending()
    }

    fn press_table_row(&mut self, id: WidgetId, index: u32) -> Result<(), String> {
        self.ui.press_table_row(id, index)?;
        self.answer_pending()
    }

    fn context_click_table_row(&mut self, id: WidgetId, index: u32) -> Result<(), String> {
        let w = self.widget(id)?;
        refuse_if_disabled(id, w.enabled, &NativeAction::Click)?;
        let count = self.ui.table(id).count;
        if index >= count {
            return Err(format!("row {index} of {count}"));
        }
        self.ui.context_click_row(id, Some(index));
        self.answer_pending()
    }

    fn presented(
        &mut self,
        id: WidgetId,
    ) -> Result<Vec<aluminium_core::inspect::PresentedFrame>, String> {
        aluminium_core::inspect::BackendTestDriver::presented(&mut self.ui, id)
    }

    fn frame_times(&mut self) -> Result<Vec<aluminium_core::inspect::FrameTime>, String> {
        aluminium_core::inspect::BackendTestDriver::frame_times(&mut self.ui)
    }

    fn cells(&self, id: WidgetId) -> Result<aluminium_core::inspect::CellsSnapshot, String> {
        aluminium_core::inspect::BackendTestDriver::cells(&self.ui, id)
    }

    fn cell_text(&self, id: WidgetId) -> Result<String, String> {
        aluminium_core::inspect::BackendTestDriver::cell_text(&self.ui, id)
    }

    fn a11y_selected(&self, id: WidgetId) -> Result<bool, String> {
        self.ui
            .widgets
            .get(&id)
            .map(|w| w.chrome.a11y_selected)
            .ok_or_else(|| format!("no widget {id}"))
    }

    /// Where the widget shows in its window: scroll views taken as
    /// scrolled to the last widget scrolled into view inside them
    /// (`tree::revealed_frame`; the core keeps no scroll offset).
    fn window_frame(&self, id: WidgetId) -> Result<(WindowId, aluminium_core::Rect), String> {
        if !self.ui.widgets.contains_key(&id) {
            return Err(format!("{id} is not mounted"));
        }
        let frame = crate::tree::revealed_frame(
            id,
            |w| self.ui.widgets.get(&w).map(|w| w.parent),
            |w| self.ui.absolute_frame(w),
            &self.ui.chrome.scrolled_into_view,
        );
        Ok((self.ui.window_of(id), frame))
    }

    fn scrolled_into_view(&self, id: WidgetId) -> Result<bool, String> {
        self.widget(id)?;
        Ok(self.ui.chrome.scrolled_into_view.contains(&id))
    }

    fn web_messages(&self, id: WidgetId) -> Result<Vec<String>, String> {
        Ok(self.widget(id)?.chrome.posted_messages.clone())
    }

    fn web_failures(&mut self, id: WidgetId, _at_least: u32) -> Result<u32, String> {
        Ok(self.widget(id)?.chrome.failures)
    }

    fn context_menu_items(&self, window: WindowId) -> Result<Option<Vec<String>>, String> {
        Ok(self
            .ui
            .context_menu
            .as_ref()
            .filter(|shown| self.ui.window_of(shown.widget) == window)
            .map(|shown| crate::scenario::menu_items(&shown.menu)))
    }

    fn alert_titles(&self, window: WindowId) -> Result<Vec<String>, String> {
        let mut ids: Vec<u64> = self
            .ui
            .alerts
            .iter()
            .filter(|(_, a)| a.window == Some(window))
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        Ok(ids
            .iter()
            .map(|id| self.ui.alerts[id].title.clone())
            .collect())
    }

    fn window_insets(&self, window: WindowId) -> Result<aluminium_core::WindowInsets, String> {
        self.ui
            .windows
            .get(&window)
            .map(|w| w.insets)
            .ok_or_else(|| format!("{window:?} is not open"))
    }

    fn opened_urls(&self) -> Result<Vec<String>, String> {
        Ok(self.ui.chrome.opened_urls.clone())
    }

    fn a11y(&self) -> Result<String, String> {
        Ok(self.ui.a11y_tree())
    }

    fn element(&self, id: WidgetId) -> Result<Option<A11yNode>, String> {
        Ok(Some(self.element_of(id, self.widget(id)?)))
    }

    fn reference(&self, id: WidgetId) -> Option<&FakeWidget> {
        self.ui.widgets.get(&id)
    }

    fn read_field(&self, id: WidgetId, field: Field) -> Result<Option<String>, String> {
        let w = self.widget(id)?;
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
                scroll_bars: w.chrome.scroll_bars,
            },
        ))
    }
}

impl HeadlessTarget {
    /// What assistive technology is told of widget `w`, a control that is
    /// drawn on a surface: `a11y_tree`'s line for it, called by the text in it
    /// where the app gave it no name.
    fn element_of(&self, id: WidgetId, w: &FakeWidget) -> A11yNode {
        let named = w.accessible_name().map(str::to_owned);
        let mut attrs = std::collections::BTreeMap::new();
        let mut flags = Vec::new();
        let mut put = |key: &str, value| attrs.insert(key.to_string(), value);
        match w.value_kind() {
            WidgetKind::ProgressBar if w.indeterminate => {
                put("value", AttrValue::Bare("indeterminate".to_string()));
            }
            WidgetKind::Slider | WidgetKind::NumberInput | WidgetKind::ProgressBar => {
                let value = w.wave6.range.as_ref().map_or(w.value, |range| range.value);
                put("value", AttrValue::Bare(value.to_string()));
            }
            WidgetKind::Select | WidgetKind::RadioGroup => {
                let item = w.items.get(w.selected).cloned().unwrap_or_default();
                put("selected", AttrValue::Text(item));
            }
            WidgetKind::Checkbox | WidgetKind::Switch if w.checked => flags.push("checked"),
            _ => {}
        }
        if !w.enabled {
            flags.push("disabled");
        }
        A11yNode {
            role: w.role().name().to_string(),
            name: named.or_else(|| w.clickable.then(|| self.text_in(id))),
            attrs,
            flags: flags.into_iter().map(str::to_string).collect(),
            children: Vec::new(),
        }
    }

    /// The text that shows in surface `id`, in order.
    fn text_in(&self, id: WidgetId) -> String {
        let mut texts = Vec::new();
        for child in self.ui.native_children(NativeParent::SurfaceContent(id)) {
            let w = &self.ui.widgets[&child];
            match w.kind {
                _ if w.hidden => {}
                WidgetKind::Label => texts.push(w.text.clone()),
                WidgetKind::Surface => texts.push(self.text_in(child)),
                _ => {}
            }
        }
        texts.retain(|text| !text.is_empty());
        texts.join(" ")
    }

    /// The height of table `id`'s header in the theme there.
    pub(crate) fn table_header(&self, id: WidgetId) -> Result<f32, String> {
        use aluminium_core::theme::{table_header_height, TextRole, ThemePlace};
        if !self.ui.has_table(id) {
            return Err(format!("{id} is not a table"));
        }
        let theme = self.ui.core().theme_at(ThemePlace::Widget(id));
        let theme = theme.ok_or_else(|| format!("no theme at {id}"))?;
        let body = theme.type_style(TextRole::Body);
        Ok(table_header_height(theme.theme(), &body))
    }

    fn text_input(&self, id: WidgetId) -> Result<&FakeWidget, String> {
        let w = self.widget(id)?;
        refuse_if_disabled(id, w.enabled, &NativeAction::Focus)?;
        match w.kind {
            WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::TextArea => Ok(w),
            kind => Err(format!("IME composition does not apply to a {kind:?}")),
        }
    }

    fn is_grid(&self, id: WidgetId) -> bool {
        self.widget(id)
            .is_ok_and(|w| w.kind == WidgetKind::CellGrid)
    }

    fn grid_composing(&self, id: WidgetId) -> Result<(), String> {
        match self.ui.grid(id).composing {
            Some(_) => Ok(()),
            None => Err(format!("no composition in progress on {id}")),
        }
    }

    fn composing(&self, id: WidgetId) -> Result<(), String> {
        if self.text_input(id)?.composing {
            Ok(())
        } else {
            Err(format!("no composition in progress on {id}"))
        }
    }
}

/// A widget's [`Field`] values, in their canonical text where an enum.
pub(crate) struct FieldValues {
    pub tooltip: Option<String>,
    pub selectable: bool,
    pub line_limit: u32,
    pub truncation: String,
    pub control_size: String,
    pub button_style: String,
    pub indeterminate: bool,
    pub opacity: f32,
    pub scroll_bars: aluminium_core::protocol::ScrollBars,
}

/// `field` of a widget of `kind`: `None` where the field does not apply to
/// the kind (the table on the core's `Prop`).
pub(crate) fn field_of(kind: WidgetKind, field: Field, v: FieldValues) -> Option<String> {
    use WidgetKind as K;
    let control = matches!(
        kind,
        K::Button
            | K::TextInput
            | K::SecureInput
            | K::Checkbox
            | K::Slider
            | K::Select
            | K::Switch
            | K::RadioGroup
            | K::NumberInput
    );
    match field {
        Field::Tooltip => v.tooltip,
        Field::Selectable => (kind == K::Label).then(|| v.selectable.to_string()),
        Field::LineLimit => (kind == K::Label).then(|| v.line_limit.to_string()),
        Field::Truncation => (kind == K::Label).then_some(v.truncation),
        Field::ControlSize => control.then_some(v.control_size),
        Field::ButtonStyle => (kind == K::Button).then_some(v.button_style),
        Field::Indeterminate => (kind == K::ProgressBar).then(|| v.indeterminate.to_string()),
        Field::Opacity => (kind == K::Surface).then(|| opacity_text(v.opacity)),
        Field::ScrollBars => {
            matches!(kind, K::Scroll | K::TextArea).then(|| format!("{:?}", v.scroll_bars))
        }
    }
}

/// An opacity as [`Field::Opacity`] reads it: two decimals, so a native
/// readback in another precision (AppKit's `CGFloat`, GTK's `double`)
/// compares equal.
pub fn opacity_text(opacity: f32) -> String {
    format!("{opacity:.2}")
}

/// `Some(forward)` when `key` moves focus through the key-view loop: plain
/// Tab forward, Shift-Tab backward.
pub(crate) fn tab_direction(key: Key, modifiers: Modifiers) -> Option<bool> {
    match key {
        Key::Tab if modifiers.is_empty() => Some(true),
        Key::Tab if modifiers == Modifiers::SHIFT => Some(false),
        _ => None,
    }
}

/// Another core's launch metrics, with the current scroll style.
/// The lint makes a new defaulted trait method an error here until
/// it is forwarded, so the shadow cannot silently use the default.
#[derive(Clone)]
struct SharedMetrics {
    base: std::rc::Rc<dyn aluminium_core::PlatformMetrics>,
    scroll: ScrollMetrics,
}

#[deny(clippy::missing_trait_methods)]
impl aluminium_core::PlatformMetrics for SharedMetrics {
    fn control_metrics(
        &self,
        kind: aluminium_core::WidgetKind,
        size: aluminium_core::ControlSize,
    ) -> aluminium_core::ControlMetrics {
        self.base.control_metrics(kind, size)
    }
    fn body_font(&self) -> aluminium_core::TextStyle {
        self.base.body_font()
    }
    fn system_color(
        &self,
        color: aluminium_core::SystemColor,
        appearance: aluminium_core::Appearance,
    ) -> aluminium_core::Rgba {
        self.base.system_color(color, appearance)
    }
    fn platform(&self) -> aluminium_core::Platform {
        self.base.platform()
    }
    fn layout_metrics(&self) -> aluminium_core::LayoutMetrics {
        self.base.layout_metrics()
    }
    fn scroll_metrics(&self) -> ScrollMetrics {
        self.scroll
    }
    fn table_inset(
        &self,
        style: aluminium_core::protocol::TableStyle,
        look: Option<&aluminium_core::protocol::TableLook>,
    ) -> f32 {
        self.base.table_inset(style, look)
    }
    fn own_table_look(&self) -> bool {
        self.base.own_table_look()
    }
    fn calendar_locale(&self) -> aluminium_core::metrics::CalendarLocale {
        self.base.calendar_locale()
    }
    fn date_picker_size(
        &self,
        parts: aluminium_core::protocol::DateParts,
        style: aluminium_core::protocol::DateStyle,
        size: aluminium_core::ControlSize,
    ) -> aluminium_core::Size {
        self.base.date_picker_size(parts, style, size)
    }
    fn local_now(&self) -> aluminium_core::protocol::DateTime {
        self.base.local_now()
    }
}

/// The core's default metrics ([`aluminium_core::DefaultMetrics`]) as
/// another platform: its idiom and spacing table
/// ([`HeadlessDriver::on_platform`](crate::HeadlessDriver::on_platform)).
pub(crate) struct PlatformDefaults(pub aluminium_core::Platform);

impl aluminium_core::PlatformMetrics for PlatformDefaults {
    fn control_metrics(
        &self,
        kind: aluminium_core::WidgetKind,
        size: aluminium_core::ControlSize,
    ) -> aluminium_core::ControlMetrics {
        aluminium_core::DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> aluminium_core::TextStyle {
        aluminium_core::DefaultMetrics.body_font()
    }
    fn system_color(
        &self,
        color: aluminium_core::SystemColor,
        appearance: aluminium_core::Appearance,
    ) -> aluminium_core::Rgba {
        aluminium_core::DefaultMetrics.system_color(color, appearance)
    }
    fn platform(&self) -> aluminium_core::Platform {
        self.0
    }
}

#[cfg(test)]
mod metrics_tests {
    use super::*;
    use aluminium_core::metrics::ScrollMetrics;
    use aluminium_core::protocol::{DateParts, DateStyle, TableLook, TableStyle};
    use aluminium_core::{
        Appearance, ControlMetrics, ControlSize, LayoutMetrics, Platform, PlatformMetrics, Rgba,
        Size, SystemColor, TextStyle, WidgetKind,
    };

    /// Answers no method as the defaults do.
    struct Odd;
    impl PlatformMetrics for Odd {
        fn control_metrics(&self, _: WidgetKind, _: ControlSize) -> ControlMetrics {
            ControlMetrics::chrome(91.0, 92.0)
        }
        fn body_font(&self) -> TextStyle {
            TextStyle::new(93.0)
        }
        fn system_color(&self, _: SystemColor, _: Appearance) -> Rgba {
            Rgba::rgb(1, 2, 3)
        }
        fn platform(&self) -> Platform {
            Platform::Windows
        }
        fn layout_metrics(&self) -> LayoutMetrics {
            // Not the platform's own, which the trait's default gives.
            LayoutMetrics::for_platform(Platform::Linux)
        }
        fn scroll_metrics(&self) -> ScrollMetrics {
            let mut scroll = ScrollMetrics::OVERLAY;
            scroll.gutter = 17.0;
            scroll
        }
        fn own_table_look(&self) -> bool {
            true
        }
        fn table_inset(&self, _: TableStyle, _: Option<&TableLook>) -> f32 {
            96.0
        }
        fn date_picker_size(&self, _: DateParts, _: DateStyle, _: ControlSize) -> Size {
            Size::new(94.0, 95.0)
        }
    }

    /// The reference's core answers every metric as the driver's core does.
    /// A method added to the trait is caught by the lint on
    /// [`SharedMetrics`].
    #[test]
    fn the_reference_takes_every_metric_of_the_drivers_core() {
        let target = HeadlessTarget::with_metrics(
            App::new(),
            aluminium_core::headless::headless_capabilities(),
            std::rc::Rc::new(Odd),
        );
        let have = target.ui.core().metrics();
        let control =
            |m: &dyn PlatformMetrics| m.control_metrics(WidgetKind::Button, ControlSize::Regular);
        assert_eq!(control(&*have), control(&Odd));
        assert_eq!(have.body_font(), Odd.body_font());
        let accent =
            |m: &dyn PlatformMetrics| m.system_color(SystemColor::Accent, Appearance::Light);
        assert_eq!(accent(&*have), accent(&Odd));
        assert_eq!(have.platform(), Odd.platform());
        assert_eq!(have.layout_metrics(), Odd.layout_metrics());
        assert_ne!(
            have.layout_metrics(),
            LayoutMetrics::for_platform(have.platform())
        );
        assert_eq!(have.scroll_metrics(), Odd.scroll_metrics());
        assert_eq!(have.table_inset(TableStyle::Plain, None), 96.0);
        assert!(have.own_table_look());
        let picker = |m: &dyn PlatformMetrics| {
            m.date_picker_size(DateParts::Date, DateStyle::Field, ControlSize::Regular)
        };
        assert_eq!(picker(&*have), picker(&Odd));
    }
}

#[cfg(test)]
mod alert_tests {
    use super::*;
    use aluminium_core::{show_alert, AlertButton, AlertOptions, Button, Window};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// An app whose one button shows an alert with buttons of these roles,
    /// and the answers its callback got.
    fn alert_app(roles: &'static [ButtonRole]) -> (HeadlessUi, Rc<RefCell<Vec<Option<usize>>>>) {
        let answers: Rc<RefCell<Vec<Option<usize>>>> = Rc::default();
        let a = answers.clone();
        let app = App::new().window(Window::new("Alerts", move || {
            let a = a.clone();
            Button::new("Ask")
                .on_click(move || {
                    let mut options = AlertOptions::new("Sure?");
                    for (i, role) in roles.iter().enumerate() {
                        options = options.button(AlertButton::new(format!("B{i}")).role(*role));
                    }
                    let a = a.clone();
                    show_alert(options, move |b| a.borrow_mut().push(b));
                })
                .into()
        }));
        (HeadlessUi::new(app), answers)
    }

    /// The testkit answers an alert as the core's reference does: for each
    /// set of roles and key, the same alert state and callback result.
    #[test]
    fn alert_answers_agree_with_the_core() {
        use ButtonRole::*;
        let role_sets: [&'static [ButtonRole]; 4] = [
            &[Destructive, Cancel],
            &[Default, Cancel],
            &[Destructive, Normal],
            &[Default],
        ];
        for roles in role_sets {
            for key in [Key::Enter, Key::Escape, Key::Tab] {
                let (mut core, core_answers) = alert_app(roles);
                core.click("Ask");
                let id = *core.alerts.keys().next().expect("an alert");
                core.press_alert_key(id, key);

                let (mut kit, kit_answers) = alert_app(roles);
                kit.click("Ask");
                let id = *kit.alerts.keys().next().expect("an alert");
                let mut armed = Armed::default();
                armed.alerts.push_back(AlertResponse::Key(key));
                if let Some(button) = armed.answer_alert(id, roles).unwrap() {
                    kit.complete_alert(id, button);
                }
                assert_eq!(
                    (kit.alerts.len(), kit_answers.borrow().clone()),
                    (core.alerts.len(), core_answers.borrow().clone()),
                    "{roles:?} {key:?}"
                );
                // Left up, it is not dismissed until an answer is armed.
                if !kit.alerts.is_empty() {
                    assert_eq!(armed.answer_alert(id, roles).unwrap(), None);
                }
            }
        }
    }
}
