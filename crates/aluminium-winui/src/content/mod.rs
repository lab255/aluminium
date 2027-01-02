//! The widgets as WinUI controls, in the windows of `aluminium-windows`: its
//! shell has the loop, the queue, the windows and all around their content
//! (bars, menus, alerts, the tray), and calls this through its line
//! ([`Content`]).
//!
//! * `windows`: one island for each window, and where the focus is in it.
//! * `pointer`: whose a press is; `hover`: what it is over; `ring`: a surface's
//!   focus ring.
//! * `modals`: what is behind a dialog that the core draws.
//! * `tables`: what the tables show, and the rows they ask for.
//! * `wheel`: the wheel while a menu is open.
//! * `widgets`: the widgets and their order; what every kind has.
//! * `driver`: the test driver, for the test kit.
//! * The kinds themselves are `crate::kinds`, a file each.
//!
//! **When what runs.** XAML calls handlers of ours from inside its own code.
//! A handler only queues ([`Shell::emit`], [`Shell::later`]), and the shell
//! tells nothing while one runs ([`Shell::hold`], taken in [`start`] for all
//! of them). And XAML raises events from inside its setters, as Windows sends
//! messages from inside `SetFocus`: so no `RefCell` of this module is borrowed
//! while either is called.
//!
//! **What it cannot do** ends the session, by name, with all that a batch has
//! of it in one error.
//!
//! [`start`]: WinUiContent::start

mod asks;
mod cells;
mod colors;
mod drawn;
pub(crate) mod driver;
mod hover;
mod menu_keys;
mod modals;
mod pointer;
mod ring;
mod tables;
mod web;
mod wheel;
mod widgets;
pub(crate) mod windows;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use ::windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use ::windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus, VK_F6, VK_TAB};
use ::windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_POINTERDOWN,
    WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_UPDATEUISTATE,
};
use aluminium_core::protocol::{
    Capabilities, Event, Key, Modifiers, Mutation, NativeGeometry, NativeParent, TextTabPress,
    WidgetId, WidgetKind, WindowId,
};
use aluminium_core::theme::ReturnKey;
use aluminium_core::{AluError, UiCore};
use aluminium_windows::line::{
    equivalent_button, focused_key, next_part, page_owns, role_button, Began, Bounds, Content,
    Deliver, Edit, Enter, Focused, FocusedKey, Held, Hold, InUse, KeyStep, Lent, Measuring, Modal,
    Offered, Place, Rest, Shell, Strips, Turn,
};

use self::menu_keys::MenuKeys;
use crate::bindings::FocusState;
use crate::kinds::presses::Presses;
use crate::kinds::{keys, Across};
use crate::xaml::host::{pre_translate, Runtime};
use crate::xaml::local::{around, take_panic};
use crate::xaml::text::{Measurer, Metrics};
use crate::xaml::usable;
use aluminium_windows::web_view::{self, WebViews};
use widgets::{Widget, Wish};
use windows::{Inside, Window};

/// Run `core` with WinUI's controls in the windows.
pub(crate) fn run(core: UiCore) -> Result<(), AluError> {
    aluminium_windows::run_with(core, move |shell, measuring| {
        WinUiContent::start(shell, measuring)
    })
}

fn error(what: impl std::fmt::Display) -> AluError {
    AluError::Backend(format!("aluminium-winui: {what}"))
}

/// What the content adds to what the shell offers.
pub(crate) fn declared(offered: Capabilities) -> Capabilities {
    let mut c = offered;
    c.sibling_order = true;
    c.hidden = true;
    c.accessibility = true;
    c.focus = true;
    c.key_equivalents = true;
    c.button_roles = true;
    c.button_styles = true;
    c.tooltips = true;
    c.text_truncation = true;
    c.selectable_text = true;
    c.font_weights = true;
    c.slider_step = true;
    c.overlay_scroll_bars = true;
    c.ime_composition = true;
    c.surface_pointer = true;
    c.key_events = true;
    c.surface_key_equivalents = true;
    c.surface_button_roles = true;
    c.surface_accessibility_state = true;
    // WinUI's own controls, though they have one size.
    c.native_controls_preferred = true;
    c.accessibility_range = true;
    c.tables = true;
    c.accessibility_actions = true;
    c.pointer_events = true;
    c.cursors = true;
    c.surface_corner_radii = true;
    c.surface_shadow = true;
    c.surface_opacity = true;
    c.shapes = true;
    c.shape_gradients = true;
    c.context_menus = true;
    c.log_view = true;
    // The month in the page. The fields for a date or a time are drawn.
    c.calendar = true;
    c.calendar_limits = true;
    c.modal_surfaces = true;
    c.cell_grid = true;
    // One that changes shows what it would have been made with. `Classic`
    // is `Auto`, there as in a scroll view.
    c.text_area_scroll_bars_after_creation = true;
    c
}

struct WinUiContent {
    me: Weak<WinUiContent>,
    // In the order they end: the widgets, their windows, WinUI.
    widgets: RefCell<HashMap<u64, Rc<Widget>>>,
    /// The widget each element is, by the element's address.
    elements: RefCell<HashMap<usize, WidgetId>>,
    /// The children of each parent in document order, as XAML has them.
    order: RefCell<HashMap<NativeParent, Vec<WidgetId>>>,
    windows: RefCell<HashMap<u32, Rc<Window>>>,
    /// The surfaces that are modal, shown or not, and which of them showed
    /// after the last batch.
    modals: RefCell<Vec<WidgetId>>,
    modals_shown: RefCell<Vec<WidgetId>>,
    /// The focus of each window with one.
    aside: RefCell<HashMap<u32, modals::Aside>>,
    /// The widgets the user can type into.
    texts: RefCell<Vec<WidgetId>>,
    tables: tables::Tables,
    grids: RefCell<Vec<WidgetId>>,
    /// The surfaces that are hovered, the outermost first; some may not be any
    /// more.
    hovered: RefCell<Vec<WidgetId>>,
    clock: RefCell<Option<Rc<hover::Clock>>>,
    /// The pointer that was last seen is the mouse's.
    by_mouse: Cell<bool>,
    /// The presses that a dialog came over before they were told.
    presses: RefCell<Presses>,
    /// The widgets to be scrolled into view as soon as XAML can, in the order
    /// of the app's wishes.
    unshown: RefCell<Vec<Wish>>,
    batch: RefCell<Batch>,
    ring: RefCell<ring::Shown>,
    web: RefCell<WebViews<WinUiContent>>,
    /// The user's last input was a key, and whether XAML knows nothing of it.
    by_key: Cell<bool>,
    key: Cell<ring::Pressed>,
    /// The last input was a key, whatever was done since.
    keyed: Cell<bool>,
    /// What the app asked the focus for after that key, and whether XAML knows
    /// nothing of the key.
    to_focus: Cell<Option<(WidgetId, bool)>>,
    by_own_key: Cell<bool>,
    /// That key was Tab, and whether it was back.
    tab: Cell<Option<bool>>,
    menu_keys: MenuKeys,
    /// The window of a surface whose key was told, until the app's answer to it
    /// is looked at.
    asked: Cell<Option<WindowId>>,
    shell: Shell,
    /// What the core measures with, when it is ours.
    measurer: Measurer,
    _runtime: Rc<Runtime>,
}

/// What is remembered while a batch is applied.
#[derive(Default)]
struct Batch {
    touched: HashSet<u32>,
    /// What it asks for that this backend has not got.
    missing: Vec<String>,
    /// The widgets that show their changes at its end.
    unsettled: Vec<WidgetId>,
    /// The widgets to be scrolled into view.
    show: Vec<WidgetId>,
    /// The widget that had the focus as it began, its window, and the table that it is
    /// in a cell of.
    focused: Option<(WidgetId, WindowId, Option<WidgetId>)>,
}

/// Where a scroll view shows its content, for what the core places by it.
struct Geometry(Weak<WinUiContent>);

impl NativeGeometry for Geometry {
    fn scroll_offset(&self, scroll: WidgetId) -> Option<(f32, f32)> {
        let widget = self.0.upgrade()?.widget(scroll)?;
        if let Some(table) = widget.control.as_table() {
            return table.scrolled_to();
        }
        let offset = widget.control.as_scroll()?.offset().ok()?;
        Some((0.0, offset))
    }
}

/// Lives while a handler of ours runs in XAML's code.
struct InHandler {
    shell: Shell,
    _hold: Hold,
}

impl Drop for InHandler {
    fn drop(&mut self) {
        if let Some(panic) = take_panic() {
            self.shell
                .fail(error(format_args!("a handler panicked: {panic}")));
        }
    }
}

impl WinUiContent {
    /// `by_own_key`: for a key that XAML knows nothing of.
    fn give_focus(&self, widget: WidgetId, by_own_key: bool) -> Focused {
        // Also where the app answers Tab with it: a table has the keys at its rows.
        self.tab.set(None);
        let Some(widget) = self.widget(widget) else {
            return Focused::Moved;
        };
        if modals::ask(self, &widget) {
            return Focused::SetAside;
        }
        // XAML shows its ring after a key, if it knows of it.
        let state = match by_own_key {
            true => FocusState::Keyboard,
            false => FocusState::Programmatic,
        };
        let focused = widget.focus(&self.shell, state).unwrap_or(Focused::Moved);
        // XAML scrolls to it only after Tab. A press keeps what it is on under
        // the pointer.
        if focused == Focused::Moved && !pointer::holds(self, &widget) {
            let (id, part, moved) = (widget.id, None, Vec::new());
            self.report(self.show(Wish { id, part, moved }));
        }
        focused
    }

    fn start(shell: Shell, measuring: Measuring) -> Result<Rc<dyn Content>, AluError> {
        Ok(Self::make(shell, measuring)?)
    }

    fn make(shell: Shell, measuring: Measuring) -> Result<Rc<WinUiContent>, AluError> {
        // All that can fail comes before the core hears of anything.
        let runtime = crate::xaml::app::prepare(None)?;
        let measurer = Measurer::new().map_err(error)?;
        let held = shell.clone();
        around(Some(Rc::new(move || {
            Box::new(InHandler {
                _hold: held.hold(),
                shell: held.clone(),
            })
        })));
        if measuring == Measuring::Platform {
            shell.core().set_measurer(measurer.clone());
            shell.core().set_metrics(Metrics);
        }
        let content = Rc::new_cyclic(|me| WinUiContent {
            me: me.clone(),
            widgets: Default::default(),
            elements: Default::default(),
            order: Default::default(),
            windows: Default::default(),
            modals: Default::default(),
            modals_shown: Default::default(),
            aside: Default::default(),
            texts: Default::default(),
            tables: tables::Tables::default(),
            grids: Default::default(),
            hovered: Default::default(),
            clock: Default::default(),
            by_mouse: Cell::new(false),
            presses: Default::default(),
            unshown: Default::default(),
            batch: Default::default(),
            ring: Default::default(),
            web: Default::default(),
            by_key: Cell::new(false),
            key: Cell::default(),
            menu_keys: MenuKeys::default(),
            by_own_key: Cell::new(false),
            keyed: Cell::new(false),
            to_focus: Cell::new(None),
            tab: Cell::default(),
            asked: Cell::new(None),
            shell,
            measurer,
            _runtime: runtime,
        });
        let geometry = Geometry(content.me.clone());
        content.shell.core().set_native_geometry(geometry);
        Ok(content)
    }

    /// Itself: it is called, so it is there.
    fn me(&self) -> Rc<Self> {
        self.me.upgrade().expect("the content that is called")
    }

    fn window(&self, id: WindowId) -> Option<Rc<Window>> {
        self.windows.borrow().get(&id.0).cloned()
    }

    fn widget(&self, id: WidgetId) -> Option<Rc<Widget>> {
        self.widgets.borrow().get(&id.0).cloned()
    }

    /// Where the keyboard is in `window`, which has it.
    fn focus_in(&self, window: WindowId) -> Inside {
        let Some(window) = self.window(window) else {
            return Inside::Nothing;
        };
        let inside = window.focus(&self.shell, |element| {
            self.elements.borrow().get(&element).copied()
        });
        // XAML has a list that is open beside the tree, not under its control.
        match inside {
            Inside::Else => self.open_in(window.id).map_or(inside, Inside::Open),
            inside => inside,
        }
    }

    /// Whether what the user began to do with widget `id` at `began` is from
    /// before a dialog over it, though that may be gone again.
    fn is_late(&self, began: Began, id: WidgetId) -> bool {
        let window = self.widget(id).map(|widget| widget.window);
        window.is_some_and(|window| self.shell.came_since(began, window))
    }

    /// The widgets of `window`, to call them with nothing borrowed.
    fn widgets_in(&self, window: WindowId) -> Vec<(WidgetId, Rc<Widget>)> {
        let widgets = self.widgets.borrow();
        let all = widgets.iter().filter(|(_, w)| w.window == window);
        all.map(|(id, w)| (WidgetId(*id), w.clone())).collect()
    }

    /// The widgets the user can type into, to call them with nothing borrowed.
    fn texts(&self) -> Vec<(WidgetId, Rc<Widget>)> {
        let ids = self.texts.borrow().clone();
        let all = ids.into_iter();
        all.filter_map(|id| Some((id, self.widget(id)?))).collect()
    }

    /// Whether a composition is left behind in another widget than `focused`:
    /// its end comes before the focus is told.
    fn is_left_composing(&self, focused: Option<WidgetId>) -> bool {
        let mut texts = self.texts().into_iter();
        texts.any(|(id, text)| Some(id) != focused && text.control.is_composing())
    }

    /// Whether something typed was left behind in another widget than `focused`,
    /// which tells it now: it comes before the focus.
    fn is_left_typed(&self, focused: Option<WidgetId>) -> bool {
        let left = self
            .texts()
            .into_iter()
            .filter(|(id, _)| Some(*id) != focused);
        // Each is asked, also after one that had something.
        left.filter(|(_, text)| text.control.leaving()).count() > 0
    }

    /// Scroll a widget into view, now or when what it is in is loaded. A later
    /// wish wins: where an earlier one would move the same view, it does not.
    fn show(&self, wish: Wish) -> crate::xaml::Result<()> {
        let moved = widgets::show(self, &wish)?;
        let mut waiting = self.unshown.borrow_mut();
        match moved {
            None => waiting.push(wish),
            Some(moved) => {
                for earlier in waiting.iter_mut() {
                    earlier.moved.extend(&moved);
                }
            }
        }
        Ok(())
    }

    /// XAML wishes to see `part` of a widget, a field that has the focus or is typed
    /// in.
    fn show_by_xaml(&self, id: WidgetId, part: Across) {
        let (part, moved) = (Some(part), Vec::new());
        self.report(self.show(Wish { id, part, moved }));
    }

    /// What Tab, which is pressed now, does in the text area with the focus.
    /// `None`: there is none, or its input method has the key.
    fn text_tab(&self, window: WindowId) -> Option<TextTabPress> {
        let Inside::Widget(id) = self.focus_in(window) else {
            return None;
        };
        let control = self.widget(id)?.control.clone();
        let press = control.tab(Key::Tab, windows::tab_modifiers())?;
        (!control.is_composing()).then_some(press)
    }

    /// The focus on, or `back`, from the control of `window` that has it.
    /// Whether the key was of use.
    fn step(&self, window: WindowId, back: bool) -> bool {
        self.window(window).is_some_and(|window| window.step(back))
    }

    fn is_label(&self, id: WidgetId) -> bool {
        self.widget(id).is_some_and(|w| w.kind == WidgetKind::Label)
    }

    fn open_in(&self, window: WindowId) -> Option<WidgetId> {
        let all = self.widgets_in(window).into_iter();
        let mut open = all.filter(|(_, widget)| widget.control.is_open());
        open.next().map(|(id, _)| id)
    }

    /// The batch may have taken the control with the focus away. XAML has no
    /// focus on nothing: it gives it to a neighbour, which nobody asked for.
    /// So the window has it then, where Tab starts over, or `next`.
    fn park_focus(&self, window: WindowId, next: Option<WidgetId>) -> Result<(), AluError> {
        let Some(window) = self.window(window) else {
            return Ok(());
        };
        if window.has_keyboard(&self.shell) {
            let next = next.filter(|next| widgets::can_focus(self, *next));
            if let Some(next) = next.and_then(|next| self.widget(next)) {
                next.focus(&self.shell, FocusState::Programmatic)
                    .map_err(error)?;
                return Ok(());
            }
            // SAFETY: a live window of this thread.
            unsafe {
                let _ = SetFocus(Some(window.hwnd));
            }
        }
        Ok(())
    }
}

impl Content for WinUiContent {
    /// A message in the middle of a change meets nothing half changed: nothing
    /// is borrowed while XAML is called.
    fn held(&self) -> Held {
        Held::Free
    }

    fn capabilities(&self, offered: Capabilities) -> Capabilities {
        let mut c = declared(offered);
        c.web_view = web_view::runtime_available();
        c.web_view_failures = c.web_view;
        c.web_view_keys = c.web_view;
        c
    }

    fn open(&self, id: WindowId, parent: HWND) -> Result<(), AluError> {
        let window = Window::open(id, parent, &self.me).map_err(error)?;
        self.windows.borrow_mut().insert(id.0, Rc::new(window));
        Ok(())
    }

    fn place(&self, window: WindowId, place: Place) {
        if let Some(window) = self.window(window) {
            self.report(window.place(place));
            self.report(cells::restyle(self, window.id));
        }
    }

    /// XAML follows the scale of the window it is in by itself.
    fn refit(&self, _window: WindowId) {}

    fn appearance(&self, id: WindowId) {
        let dark = self.shell.view(id).map(|view| view.is_dark());
        if let (Some(window), Some(dark)) = (self.window(id), dark) {
            self.report(window.set_dark(dark));
            self.report(widgets::recolor(self, id));
            self.report(cells::restyle(self, id));
        }
    }

    fn active(&self, id: WindowId, active: bool) {
        self.menu_keys.pressed();
        let Some(window) = self.window(id).filter(|_| !active) else {
            return;
        };
        // First, so that the control itself has the focus to come back to.
        for (_, widget) in self.widgets_in(id) {
            widget.control.cancel(false);
        }
        let had = window.has_keyboard(&self.shell).then(|| {
            let widget = match self.focus_in(id) {
                Inside::Widget(widget) | Inside::Open(widget) => Some(widget),
                _ => None,
            };
            // SAFETY: a plain query.
            (unsafe { GetFocus() }, widget)
        });
        window.left.set(had);
        window.let_go();
    }

    fn moved(&self, _window: WindowId) {}

    fn close(&self, window: WindowId) {
        self.order
            .borrow_mut()
            .remove(&NativeParent::Window(window));
        self.aside.borrow_mut().remove(&window.0);
        let window = self.windows.borrow_mut().remove(&window.0);
        drop(window); // with nothing borrowed
    }

    /// All of XAML's but the runtime: an island goes before the window it is
    /// in.
    fn stop(&self) {
        let clock = self.clock.take();
        drop(clock);
        if let Some(me) = self.me.upgrade() {
            web_view::release_all(&me);
        }
        usable::settle_parents();
        let widgets = self.widgets.take();
        self.elements.take();
        self.order.take();
        drop(widgets);
        drop(self.windows.take());
        // The core may outlive WinUI, and views keep its measurer.
        self.measurer.end();
        around(None);
    }

    fn end(&self) {}

    fn begin_batch(&self) {
        usable::settle_parents();
        let focused = self.windows.borrow().keys().copied().collect::<Vec<_>>();
        let focused =
            focused
                .into_iter()
                .map(WindowId)
                .find_map(|window| match self.focus_in(window) {
                    Inside::Widget(id) | Inside::Open(id) => {
                        let widget = self.widget(id)?;
                        let cell = widgets::cell_around(self, &widget);
                        Some((id, window, cell.map(|cell| cell.table)))
                    }
                    _ => None,
                });
        *self.batch.borrow_mut() = Batch {
            focused,
            ..Default::default()
        };
    }

    fn apply(&self, mutation: Mutation) -> Result<(), AluError> {
        widgets::apply(self, mutation).map_err(error)
    }

    fn end_batch(&self) -> Result<Vec<WindowId>, AluError> {
        let Batch {
            touched,
            mut missing,
            unsettled,
            show,
            focused,
        } = self.batch.take();
        if !missing.is_empty() {
            missing.sort();
            missing.dedup();
            return Err(error(format_args!(
                "not supported yet: {}",
                missing.join("; ")
            )));
        }
        if let Some((id, window, table)) = focused {
            if !widgets::can_hold_focus(self, id) {
                // Of a control that went with its row, the table has it next.
                let table = table.filter(|_| self.widget(id).is_none());
                self.park_focus(window, table)?;
            }
        }
        for widget in unsettled.iter().filter_map(|id| self.widget(*id)) {
            widget.control.settle().map_err(error)?;
        }
        // What is behind a grid may be another.
        cells::each(self, |widget, _| {
            let waits = touched.contains(&widget.window.0) && !unsettled.contains(&widget.id);
            if waits {
                widget.control.settle()
            } else {
                Ok(())
            }
        })
        .map_err(error)?;
        for id in show {
            let moved = Vec::new();
            let part = None;
            self.show(Wish { id, part, moved }).map_err(error)?;
        }
        self.shell.strips_on_top(Strips::Bars);
        self.shell.strips_on_top(Strips::Captions);
        Ok(touched.into_iter().map(WindowId).collect())
    }

    fn before_focus(&self) {
        modals::came(self);
    }

    fn batch_told(&self) {}

    /// The app's answer to an event before this one may have been a dialog:
    /// then what the user did is not done any more, and what shows it is put
    /// back.
    fn telling(&self, began: Began, event: Event) -> Option<Event> {
        ring::answered(self);
        // Also after a change of the user's region.
        if let Event::EnvironmentChanged(_) = event {
            let widgets: Vec<_> = self.widgets.borrow().values().cloned().collect();
            for widget in widgets {
                self.report(widget.control.region());
            }
        }
        let late = |id| self.is_late(began, id);
        // A number field's step is a value only now: the app may have answered
        // to what was typed before it, also so that there is no step any more.
        if let Event::AccessibilityAdjusted { id, value } = event {
            let widget = self.widget(id)?;
            if widget.kind == WidgetKind::NumberInput {
                if late(id) || !widgets::is_usable(self, &widget) {
                    return None;
                }
                let held = self.shell.held_back(id);
                let step = widget.control.stepped(value, held)?;
                self.shell.stepped(&step);
                return Some(step);
            }
        }
        // What it offered as it was asked may not be there any more.
        if let Event::AccessibilityAction { id, action } = event {
            let widget = self.widget(id)?;
            let goes =
                !late(id) && widgets::is_usable(self, &widget) && widget.control.offers(action);
            return goes.then_some(event);
        }
        if let Event::CellScrolled { id, .. } = event {
            return self.widget(id)?.control.as_cells()?.scrolled();
        }
        let event = pointer::telling(self, late, event)?;
        let event = tables::telling(self, late, event)?;
        match &event {
            // Of a surface: nothing shows it yet, so nothing is to be put back.
            Event::KeyDown { id, .. }
            | Event::AccessibilityAdjusted { id, .. }
            | Event::ContextMenuRequested { id, .. }
            | Event::CellText { id, .. }
            | Event::CellSelectRequested { id, .. }
                if late(*id) =>
            {
                return None;
            }
            Event::KeyDown { id, .. } => {
                self.asked.set(self.widget(*id).map(|widget| widget.window));
            }
            _ => {}
        }
        let Some(id) = widgets::used(&event) else {
            return Some(event);
        };
        let widget = self.widget(id)?;
        let late = self.is_late(began, id);
        if let Event::TextEdited(edit) = event {
            let edit = widget.control.telling(edit, late)?;
            return Some(Event::TextEdited(edit));
        }
        if !late {
            widget.control.told(&event);
            return Some(event);
        }
        self.report(widget.control.put_back());
        None
    }

    fn idle(&self, turn: &Turn) -> Vec<Event> {
        self.report(tables::step(self, turn));
        for wish in self.unshown.take() {
            // One that fails now is no more than a wish that is not met.
            let _ = self.show(wish);
        }
        ring::answered(self);
        ring::update(self);
        cells::idle(self)
    }

    fn tick(&self) {}

    /// The toolbar asks too: F6 is the input method's while it composes.
    fn composing(&self, window: WindowId, _msg: &MSG) -> bool {
        match self.focus_in(window) {
            Inside::Widget(id) => {
                let widget = self.widget(id);
                widget.is_some_and(|widget| widget.control.is_composing())
            }
            _ => false,
        }
    }

    /// Who takes a key is decided before XAML has it, by the contract's table:
    /// the same one as for the controls of Windows. XAML gets a key when it is
    /// the control's, or when no step of the window took it
    /// ([`walk`](Content::walk)).
    fn offer(&self, window: Option<WindowId>, msg: &MSG, key: Option<(Key, Modifiers)>) -> Offered {
        keys::see(msg);
        if matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
            self.by_key.set(true);
            ring::key_down(self, msg);
            self.by_own_key.set(false);
            let is_tab = msg.wParam.0 == usize::from(VK_TAB.0);
            self.tab.set(is_tab.then(windows::is_shift_down));
        } else if matches!(
            msg.message,
            WM_POINTERDOWN | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN
        ) {
            ring::no_key(self);
            self.menu_keys.pressed();
        }
        let alt_alone = self.menu_keys.see(msg, key);
        if cells::types(self, window, msg, key.is_some()) {
            self.by_own_key.set(true);
            return Offered::Used;
        }
        let (Some(window), Some((key, modifiers))) = (window, key) else {
            if let Some(window) = window.filter(|_| alt_alone) {
                // In an open drop-down it is that one's, and elsewhere it is
                // the window's anyway.
                // A page that has its keys first has this one too.
                let (bar, with) = (Key::F(10), Modifiers::NONE);
                let ours = |id| !web_view::is_pages(self, id, bar, with);
                if matches!(self.focus_in(window), Inside::Widget(id) if ours(id)) {
                    if let Some(window) = self.window(window) {
                        menu_keys::menu_bar(window.hwnd);
                    }
                }
            }
            return match pre_translate(msg) {
                true => Offered::Used,
                false => Offered::Pass { walk: false },
            };
        };
        match self.focus_in(window) {
            // A drop-down that is open: its keys, Escape among them.
            Inside::Open(_) | Inside::Else => Offered::Pass { walk: true },
            Inside::Nothing => Offered::left(key, modifiers),
            Inside::Widget(id) => {
                let Some(widget) = self.widget(id) else {
                    return Offered::left(key, modifiers);
                };
                // The window has the keyboard in a moment.
                if modals::is_behind(self, &widget) {
                    return Offered::NotTaken(Deliver::Never);
                }
                if widget.control.is_composing() {
                    return Offered::Pass { walk: true };
                }
                if let Some(table) = widget.control.as_table() {
                    if widgets::is_usable(self, &widget) {
                        let used = table.key(key, modifiers);
                        let used = used.unwrap_or_else(|refused| {
                            self.report(Err(refused));
                            false
                        });
                        if used {
                            self.by_own_key.set(true);
                            if let Some(window) = self.window(window) {
                                ring::used(self, &window);
                            }
                            return Offered::Used;
                        }
                    }
                }
                // A surface tells the app of each key, whose answer comes in
                // the queue's turn: `declined` and `untaken` then.
                if widget.control.keys().is_some_and(|keys| keys.takes) {
                    self.by_own_key.set(true);
                    let down = Event::KeyDown { id, key, modifiers };
                    let rest = Rest::StepsThenUntaken;
                    (self.shell).emit_key(window, id, Some(down), key, modifiers, rest);
                    return Offered::Used;
                }
                let of_page = widget.kind == WidgetKind::WebView
                    && (page_owns(key, modifiers) || web_view::is_pages(self, id, key, modifiers));
                if of_page || widgets::owns_return(widget.kind, key, modifiers) {
                    return Offered::Pass { walk: true };
                }
                match widget.control.tab(key, modifiers) {
                    Some(TextTabPress::Types) => {
                        self.report(widget.control.type_tab());
                        return Offered::Used;
                    }
                    Some(TextTabPress::Nothing) => return Offered::Used,
                    Some(TextTabPress::LeavesFirst { forward }) => {
                        if self.step(window, !forward) {
                            return Offered::Used;
                        }
                    }
                    // In `walk`, if nothing takes it.
                    Some(TextTabPress::Leaves { .. }) | None => {}
                }
                let own = widget.control.own_key(key, modifiers);
                match own.unwrap_or_else(|| focused_key(widget.kind, key, modifiers)) {
                    FocusedKey::Consumed => Offered::Pass { walk: true },
                    FocusedKey::ThenContinue => Offered::NotTaken(Deliver::Before),
                    FocusedKey::Continue => Offered::left(key, modifiers),
                }
            }
        }
    }

    /// Space clicks a surface, and so does Return where the focused control
    /// has it, if it still has the focus after what the app did with the key.
    fn declined(&self, id: WidgetId, key: Key, modifiers: Modifiers) -> bool {
        let clicks = key == Key::Space
            || (key == Key::Enter && self.shell.core().return_key() == ReturnKey::FocusedControl);
        let still = || {
            let widget = self.widget(id)?;
            let click = widget.control.keys()?.click;
            let has = self.focused(widget.window) == Ok(Some(id));
            let has = has && !modals::is_behind(self, &widget);
            Some(click && has && widgets::can_focus(self, id))
        };
        let taken = clicks && modifiers.is_empty() && still() == Some(true);
        if taken {
            self.shell.emit(Event::Clicked { id });
        }
        taken
    }

    fn untaken(&self, id: WidgetId, key: Key, modifiers: Modifiers) {
        let window = self
            .widget(id)
            .and_then(|widget| self.window(widget.window));
        let Some(window) = window else {
            return;
        };
        let back = modifiers == Modifiers::SHIFT;
        if key == Key::Tab && (back || modifiers.is_empty()) {
            // What the app gave the focus to meanwhile keeps it.
            if self.focused(window.id) == Ok(Some(id)) {
                window.step(back);
            }
            return;
        }
        if (key, modifiers) == (Key::F(10), Modifiers::SHIFT) {
            return asks::by_key(self, id);
        }
        menu_keys::command(window.hwnd, key, modifiers);
    }

    fn key_target(
        &self,
        window: WindowId,
        key: Key,
        modifiers: Modifiers,
        step: KeyStep,
    ) -> Result<Option<WidgetId>, InUse> {
        let buttons = widgets::key_buttons(self, window);
        Ok(match step {
            KeyStep::Equivalent => equivalent_button(&buttons, key, modifiers),
            KeyStep::Role => role_button(&buttons, key, modifiers),
        })
    }

    /// XAML moves the focus itself, except from the window into its content.
    fn walk(&self, id: WindowId, msg: &MSG, menu_has_it: bool) -> bool {
        if menu_has_it {
            return false;
        }
        let Some(window) = self.window(id) else {
            return false;
        };
        let tab = msg.message == WM_KEYDOWN && msg.wParam.0 == usize::from(VK_TAB.0);
        // SAFETY: a plain query.
        if tab && unsafe { GetFocus() } == window.hwnd {
            window.enter(windows::is_shift_down());
            return true;
        }
        if tab {
            if let Some(TextTabPress::Leaves { forward }) = self.text_tab(id) {
                if self.step(id, !forward) {
                    return true;
                }
            }
        }
        let page = match self.focus_in(id) {
            Inside::Widget(id) => self.widget(id).filter(|w| w.kind == WidgetKind::WebView),
            _ => None,
        };
        // A page keeps F6 only if nothing else here can have the focus.
        let f6 = msg.message == WM_KEYDOWN && msg.wParam.0 == usize::from(VK_F6.0);
        let back = f6.then(|| next_part(Key::F(6), windows::tab_modifiers()));
        if let (Some(page), Some(back)) = (&page, back.flatten()) {
            if window.has_more_than(&page.element) && window.step(back) {
                return true;
            }
        }
        let (bar, with) = (Key::F(10), Modifiers::NONE);
        let silent = page.is_some_and(|page| match web_view::is_pages(self, page.id, bar, with) {
            true => self.menu_keys.page_first(),
            false => self.menu_keys.page_key(window.hwnd),
        });
        if silent {
            // The page has the key and not the character, which it would type.
            // SAFETY: a message of this thread's queue.
            unsafe { DispatchMessageW(msg) };
            return true;
        }
        pre_translate(msg)
    }

    fn keep_in_reach(&self) {
        modals::keep_in_reach(self);
    }

    fn holds(&self, window: WindowId) -> bool {
        modals::holds(self, window)
    }

    /// XAML keeps the focused element of an island that lost the keyboard. Its
    /// window for input is one that never "shows", so the shell cannot do it.
    fn give_back(&self, window: WindowId) -> bool {
        let window = self.window(window);
        let had = window.and_then(|window| {
            let had = window.left.take();
            had.filter(|(hwnd, _)| window.has(*hwnd))
        });
        let Some((hwnd, widget)) = had else {
            return false;
        };
        // One that was removed meanwhile: XAML chose a neighbour then.
        if widget.is_some_and(|widget| !widgets::can_hold_focus(self, widget)) {
            return false;
        }
        // SAFETY: the island's window for input, of this thread. `SetFocus`
        // gives what had it before, which is nothing after another program.
        unsafe {
            let _ = SetFocus(Some(hwnd));
            GetFocus() == hwnd
        }
    }

    fn focused(&self, window: WindowId) -> Result<Option<WidgetId>, InUse> {
        let now = match self.focus_in(window) {
            Inside::Widget(id) if self.is_label(id) => None,
            Inside::Widget(id) | Inside::Open(id) => Some(id),
            Inside::Nothing => modals::focused(self, window).filter(|id| !self.is_label(*id)),
            Inside::Else => return Err(InUse),
        };
        if self.is_left_composing(now) || self.is_left_typed(now) {
            return Err(InUse);
        }
        Ok(now)
    }

    fn can_focus(&self, widget: WidgetId) -> Result<bool, InUse> {
        Ok(widgets::can_focus(self, widget))
    }

    fn focus(&self, widget: WidgetId) -> Focused {
        let by_own_key = ring::asked(self, widget);
        self.give_focus(widget, by_own_key)
    }

    fn enter(&self, window: WindowId, at: Enter, _from: HWND) -> bool {
        self.window(window)
            .is_some_and(|window| window.enter(at == Enter::Last))
    }

    fn focus_told(&self, _widget: WidgetId, _gained: bool, _by_pointer: bool) {}

    fn lend(&self) -> Option<Lent> {
        web::lend(self)
    }

    fn still_lent(&self, page: &Lent) -> bool {
        web::still_lent(self, page)
    }

    fn window_of(&self, widget: WidgetId) -> Result<Option<WindowId>, InUse> {
        Ok(self.widget(widget).map(|widget| widget.window))
    }

    /// XAML's popups are windows of their own, each owned by the one it is
    /// for.
    fn owns(&self, hwnd: HWND) -> Option<WindowId> {
        self.shell.window_at(windows::owner_of_popup(hwnd)?)
    }

    fn modal(&self, window: WindowId) -> Result<Modal, InUse> {
        Ok(modals::modal(self, window))
    }

    fn bounds(&self, widget: WidgetId) -> Result<Option<Bounds>, InUse> {
        Ok(widgets::bounds(self, widget))
    }

    fn edit(&self, command: Edit) {
        let windows = self.windows.borrow().keys().copied().collect::<Vec<_>>();
        for window in windows.into_iter().map(WindowId) {
            if let Inside::Widget(id) = self.focus_in(window) {
                let widget = self.widget(id);
                if let Some(widget) = widget.filter(|widget| !modals::is_behind(self, widget)) {
                    if widget.kind == WidgetKind::WebView {
                        if let Some(me) = self.me.upgrade() {
                            web_view::edit(&me, id, command);
                        }
                        continue;
                    }
                    // Nothing to paste, or nothing to undo.
                    let _ = widget.control.edit(command);
                }
            }
        }
    }

    fn window_message(
        &self,
        _window: HWND,
        msg: u32,
        _wparam: WPARAM,
        _lparam: LPARAM,
    ) -> Option<LRESULT> {
        // The ring comes or goes: in a turn of its own.
        if msg == WM_UPDATEUISTATE {
            self.shell.later();
        }
        None
    }
}

impl WinUiContent {
    /// End the session if XAML refused what no app can have caused.
    fn report(&self, done: crate::xaml::Result<()>) {
        if let Err(refused) = done {
            self.shell.fail(error(refused));
        }
    }
}
