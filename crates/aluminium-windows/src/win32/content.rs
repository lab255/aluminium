//! The content of the windows as Win32 draws it: common controls, painted
//! surfaces, and what the backend paints itself (tables, cell grids). This is
//! where the shell's calls come in ([`Content`]); each goes on to the module
//! that does it.

use std::cell::{Cell, Ref, RefCell, RefMut};
use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{
    Capabilities, Event, Key, Modifiers, Mutation, NativeParent, WidgetId, WidgetKind, WindowId,
};
use aluminium_core::AluError;

use super::frames::{apply_frame, apply_scroll_content, flush_frames};
use super::images::CachedImage;
use super::line::{
    Began, Bounds, Content, Edit, Enter, Focused, Held, InUse, KeyStep, Lent, Measuring, Modal,
    Offered, Place, Shell, Strips, Turn,
};
use super::metrics::Win32Metrics;
use super::state::{held, ContentState};
use super::surface_acc::NameChanges;
use super::text::Win32Measurer;
use super::util::{loword_l, signed_x, signed_y};
use super::widget_focus::{can_take_focus, focus_owner, focus_window, pointer_holds};
use super::widget_procs::{group_proc, scroll_proc, surface_proc};
use super::widgets::{apply_prop, create_widget, destroy_widget};
use super::window::register_class;
use super::{
    offer, overlay_scroll, ring_window, set_aside, transactions, widget_keys, widget_procs, Shared,
    ALU_GROUP_CLASS, ALU_SCROLL_CLASS, ALU_SURFACE_CLASS,
};
use crate::logic;
use crate::skipped::SkippedWidgets;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{DeleteObject, COLOR_BTNFACE, HBRUSH, HGDIOBJ};
use windows::Win32::Graphics::Imaging::IWICImagingFactory;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetWindowRect, IsWindowVisible, GA_ROOT, HTCLIENT, MSG, WM_CHANGEUISTATE,
    WM_ERASEBKGND, WM_GESTURE, WM_GESTURENOTIFY, WM_KEYDOWN, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCMOUSEMOVE, WM_SETCURSOR, WM_SYSKEYDOWN,
};

/// The widgets of a session.
pub(super) struct Win32Content {
    /// Itself, for what keeps it with a window it makes.
    me: Weak<Win32Content>,
    pub(super) shell: Shell,
    /// The widgets, and what is kept of each. Asked with `try_state` where a
    /// message may come in the middle of a change.
    pub(super) state: RefCell<ContentState>,
    /// The DPI each window's content was last placed at.
    placed: RefCell<HashMap<u32, u32>>,
    batch: RefCell<Batch>,
    /// The widget that has the focus as the core was told last.
    pub(super) told_focus: Cell<Option<WidgetId>>,
    /// The widgets, and the windows of theirs, that a curve cut when they last
    /// painted (`clipping.rs`).
    pub(super) cut: RefCell<std::collections::HashSet<(u64, isize)>>,
    /// Windows are being printed into a snapshot (`behind.rs`).
    pub(super) printing: Cell<bool>,
    /// WIC factory for `Image` decoding, created on first use (COM is
    /// initialized then too — nothing else here needs it).
    pub(super) wic: RefCell<Option<IWICImagingFactory>>,
    /// Decoded images by path, shared by every `Image` showing that file
    /// and reused when a frame changes size (`images.rs`).
    pub(super) images: RefCell<HashMap<String, CachedImage>>,
    /// The batch's transaction and the running animations.
    pub(super) transactions: RefCell<super::transactions::Transactions>,
    /// What had the focus behind the modal surfaces shown (`set_aside.rs`).
    pub(super) set_aside: RefCell<Vec<super::set_aside::SetAside>>,
    /// What assistive technology asked for and has not come yet (`asked.rs`).
    pub(super) requests: super::asked::Requests,
    /// Those that were shown as the last batch ended (`set_aside.rs`).
    pub(super) modals_shown: RefCell<std::collections::HashSet<u64>>,
    /// One of those has gone since a batch was last through.
    pub(super) modal_went: Cell<bool>,
    /// The widget whose press the app did not hear of, as a dialog came over
    /// it first: nor does it hear that the press is taken away.
    pub(super) unheard_press: Cell<Option<WidgetId>>,
    /// The window with the focus that `set_aside::keep_in_reach` found in
    /// order, until the next batch.
    pub(super) focus_seen: Cell<Option<isize>>,
    /// Where the focused list shows its focus visual (`list_focus.rs`).
    pub(super) list_focus: Cell<Option<super::list_focus::ListFocus>>,
    /// The window of a checkbox's, switch's or radio button's focus ring, while
    /// one shows.
    pub(super) ring_window: RefCell<Option<super::ring_window::Shown>>,
    /// The strips of hosted cells' windows that the ring of their row needs
    /// (`list_focus::set_host_strips`), by widget.
    pub(super) host_strips: RefCell<HashMap<u64, Vec<super::list_focus::Px>>>,
    /// What the curves they lie in cut from the windows of the editors
    /// (`clipping::cut_editors`), by widget and window.
    pub(super) curves: RefCell<HashMap<(u64, isize), Vec<super::list_focus::Px>>>,
    /// The focus ring last painted from a theme (`Ring::of`, `list_focus.rs`).
    pub(super) last_ring: Cell<Option<(WidgetId, super::draw::Ring)>>,
    /// What a finger pulls (`fingers.rs`).
    pub(super) pull: Cell<Option<super::fingers::Pull>>,
    /// The tables (`table/`).
    pub(super) tables: RefCell<super::table::Tables>,
    /// The cell grids (`cell_grid/`).
    pub(super) cell_grids: RefCell<super::cell_grid::Grids>,
    /// The web views (`web_view.rs`).
    pub(super) web: RefCell<super::web_view::WebViews<Win32Content>>,
    /// The log views (`log_view.rs`).
    pub(super) logs: RefCell<super::log_view::Logs>,
}

impl Win32Content {
    /// The content's half of the state, unless either half is being changed.
    /// Both halves were one cell, and what a message does when it comes in the
    /// middle of a change was settled then.
    pub(super) fn try_state(&self) -> Result<Ref<'_, ContentState>, InUse> {
        match held(&self.shell.shared.state) {
            Held::Written => Err(InUse),
            _ => self.state.try_borrow().map_err(|_| InUse),
        }
    }

    /// The content's half to change it, unless either half is in use.
    pub(super) fn try_state_mut(&self) -> Result<RefMut<'_, ContentState>, InUse> {
        match held(&self.shell.shared.state) {
            Held::Free => self.state.try_borrow_mut().map_err(|_| InUse),
            _ => Err(InUse),
        }
    }

    /// The shell's half, for the tests and the driver.
    pub(super) fn shell_state(&self) -> Ref<'_, super::state::ShellState> {
        self.shell.shared.state.borrow()
    }

    /// The shell's half to change it, for the tests.
    #[cfg(test)]
    pub(super) fn shell_state_mut(&self) -> RefMut<'_, super::state::ShellState> {
        self.shell.shared.state.borrow_mut()
    }
}

/// Which half of the state a test is in the middle of changing. What a message
/// does then is the same for both.
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(super) enum Half {
    Shell,
    Content,
}

#[cfg(test)]
impl Half {
    pub(super) const BOTH: [Half; 2] = [Half::Shell, Half::Content];

    /// `f` in the middle of a change of it.
    pub(super) fn changing<R>(self, content: &Win32Content, f: impl FnOnce() -> R) -> R {
        let _held = match self {
            Half::Shell => (Some(content.shell_state_mut()), None),
            Half::Content => (None, Some(content.state.borrow_mut())),
        };
        f()
    }
}

impl std::ops::Deref for Win32Content {
    type Target = Shared;
    fn deref(&self) -> &Shared {
        &self.shell.shared
    }
}

impl AsRef<Shared> for Win32Content {
    fn as_ref(&self) -> &Shared {
        self
    }
}

/// What is remembered while a batch is applied.
#[derive(Default)]
struct Batch {
    /// The windows whose content it changes: an alert drawn over one prints
    /// it again; one over another window, or a batch that changes nothing on
    /// screen, prints nothing.
    touched: Vec<WindowId>,
    names: NameChanges,
}

/// Give the core the metrics of Windows, from the system font and real
/// controls.
fn install_metrics(shell: &Shell) {
    let (core, kit) = (&shell.shared.core, &shell.shared.kit);
    let metrics = Win32Metrics::measure(kit.hinstance, &kit.face, kit.measure_dpi.get());
    core.set_metrics(metrics);
}

impl Win32Content {
    /// For a driver with a measurer of its own that runs on the metrics of
    /// Windows all the same: before the app is built.
    pub(super) fn install_metrics(&self) {
        install_metrics(&self.shell);
    }

    /// The content of a session that starts ([`run`](super::run)).
    pub(super) fn start(shell: Shell, measuring: Measuring) -> Result<Rc<dyn Content>, AluError> {
        Ok(Self::make(shell, measuring)?)
    }

    /// The content of a session that starts: its window classes, and what the
    /// core measures and places with.
    pub(super) fn make(shell: Shell, measuring: Measuring) -> Result<Rc<Self>, AluError> {
        let (core, kit) = (&shell.shared.core, &shell.shared.kit);
        register_widget_classes(kit.hinstance)?;
        // With the platform measurer the metrics come from the system font
        // and real controls; a driver with its own measurer keeps the core's
        // defaults so its frames match `HeadlessUi`.
        if measuring == Measuring::Platform {
            core.set_measurer(Win32Measurer::new(kit.face, kit.measure_dpi.clone())?);
            install_metrics(&shell);
        }
        let state = ContentState {
            shell: shell.clone(),
            widgets: HashMap::new(),
            widget_ids: HashMap::new(),
            modals: Default::default(),
            skipped: SkippedWidgets::default(),
            pending_frames: Vec::new(),
            backdrops: HashMap::new(),
            reveal: Vec::new(),
            lifted: Default::default(),
            cuts: Default::default(),
            top_order: Default::default(),
            restack: Default::default(),
            stack_passes: 0,
            brushes: Default::default(),
            shadowed: HashMap::new(),
            snapshots: Default::default(),
            tooltips: HashMap::new(),
            cell_fills: HashMap::new(),
        };
        let content = Rc::new_cyclic(|me| Win32Content {
            me: me.clone(),
            state: RefCell::new(state),
            shell,
            placed: Default::default(),
            batch: Default::default(),
            told_focus: Cell::new(None),
            pull: Cell::new(None),
            cut: Default::default(),
            printing: Default::default(),
            wic: Default::default(),
            images: Default::default(),
            transactions: Default::default(),
            set_aside: Default::default(),
            modals_shown: Default::default(),
            modal_went: Default::default(),
            unheard_press: Default::default(),
            requests: Default::default(),
            focus_seen: Default::default(),
            list_focus: Default::default(),
            ring_window: Default::default(),
            host_strips: Default::default(),
            curves: Default::default(),
            last_ring: Default::default(),
            tables: Default::default(),
            cell_grids: Default::default(),
            web: Default::default(),
            logs: Default::default(),
        });
        // Where a scroll view shows its content, for the core's popover
        // and scroll-to-visible placement (`frames::Win32Geometry`).
        content
            .core
            .set_native_geometry(super::frames::Win32Geometry(content.me.clone()));
        Ok(content)
    }

    fn me(&self) -> Rc<Win32Content> {
        self.me.upgrade().expect("called through an `Rc`")
    }

    /// Window `window` is one whose content the batch changes.
    fn touch(&self, window: Option<WindowId>) {
        let mut batch = self.batch.borrow_mut();
        batch.touched.extend(window);
    }

    fn window_now(&self, id: WidgetId) -> Option<WindowId> {
        let st = self.state.borrow();
        st.widgets.get(&id.0).map(|w| w.window)
    }

    fn root(&self, window: WindowId) -> Option<HWND> {
        let st = self.try_state().ok()?;
        st.shell.root(window)
    }
}

impl Content for Win32Content {
    fn held(&self) -> Held {
        held(&self.state)
    }

    fn capabilities(&self, offered: Capabilities) -> Capabilities {
        crate::capabilities::with_widgets(
            offered,
            super::draw::layered_children_supported(),
            super::web_view::runtime_available(),
        )
    }

    /// The widgets are children of the window itself.
    fn open(&self, _window: WindowId, _parent: HWND) -> Result<(), AluError> {
        Ok(())
    }

    /// The widgets move with the frames the core gives them. A new scale is
    /// taken for measuring, and the scroll positions stay where they were.
    fn place(&self, window: WindowId, place: Place) {
        let last = self.placed.borrow_mut().insert(window.0, place.dpi);
        if !logic::takes_scale(last, place.dpi) {
            return;
        }
        let shared = &self.me();
        if let Some(old) = last {
            let mut st = shared.state.borrow_mut();
            for w in st.widgets.values_mut().filter(|w| w.window == window) {
                if let Some(sc) = w.scroll.as_mut() {
                    sc.offset_px = (sc.offset_px as i64 * place.dpi as i64 / old as i64) as i32;
                }
            }
        }
        shared.kit.measure_dpi.set(place.dpi);
    }

    fn refit(&self, window: WindowId) {
        widget_procs::refresh_window_widgets(&self.me(), window);
    }

    fn appearance(&self, window: WindowId) {
        let look = {
            let root = self.shell.root(window);
            root.map(|hwnd| (hwnd, self.shell.palette(window)))
        };
        if let Some((hwnd, palette)) = look {
            super::widget_look::restyle(&self.me(), window, hwnd, palette);
        }
    }

    fn active(&self, window: WindowId, active: bool) {
        if let Some(hwnd) = self.root(window).filter(|_| !active) {
            super::pointer::window_deactivated(&self.me(), hwnd);
        }
    }

    /// Web views in the window learn their new screen position.
    fn moved(&self, window: WindowId) {
        if let Some(hwnd) = self.root(window) {
            super::web_host::moved(&self.me(), hwnd);
        }
    }

    fn close(&self, window: WindowId) {
        self.placed.borrow_mut().remove(&window.0);
        let mut st = self.state.borrow_mut();
        st.tooltips.remove(&window.0);
        let parent = NativeParent::Window(window);
        st.top_order.remove(&parent);
        st.shadowed.remove(&parent);
    }

    /// Web view controllers and the WebView2 environment, and the decoded
    /// images the core never destroyed (a vetoed close, a panicking cleanup):
    /// COM, released before COM goes.
    fn stop(&self) {
        let shared = &self.me();
        super::web_view::release_all(shared);
        super::behind::release_all(shared);
        shared.images.borrow_mut().clear();
        shared.wic.borrow_mut().take();
    }

    /// The GDI objects that widgets own which the core did not destroy.
    fn end(&self) {
        let owned: Vec<HGDIOBJ> = {
            let mut st = self.state.borrow_mut();
            let widgets = st.widgets.values_mut();
            widgets
                .flat_map(|w| {
                    let brush = std::mem::take(&mut w.surface_brush);
                    let bitmap = w
                        .image
                        .as_mut()
                        .map(|img| std::mem::take(&mut img.hbitmap))
                        .unwrap_or_default();
                    [HGDIOBJ(brush.0), HGDIOBJ(bitmap.0)]
                })
                .filter(|h| !h.0.is_null())
                .collect()
        };
        for object in owned {
            // SAFETY: GDI objects the widgets owned; the controls that used
            // them are destroyed.
            unsafe {
                let _ = DeleteObject(object);
            }
        }
    }

    fn begin_batch(&self) {
        *self.batch.borrow_mut() = Batch::default();
    }

    fn apply(&self, mutation: Mutation) -> Result<(), AluError> {
        let shared = &self.me();
        if !shared.state.borrow_mut().skipped.admit(&mutation) {
            return Ok(());
        }
        note_change(shared, &mutation);
        self.batch.borrow_mut().names.before(shared, &mutation);
        let created = match &mutation {
            Mutation::Create { id, .. } => Some(*id),
            _ => {
                let window = changes(&mutation).and_then(|id| self.window_now(id));
                self.touch(window);
                None
            }
        };
        apply_one(shared, mutation)?;
        // A new widget's window is known once it exists.
        self.touch(created.and_then(|id| self.window_now(id)));
        Ok(())
    }

    fn end_batch(&self) -> Result<Vec<WindowId>, AluError> {
        let shared = &self.me();
        flush_frames(shared);
        super::order::stack_overlaps(shared);
        // Once everything else is in place: what overlays cover, and what
        // images are composed over.
        super::behind::refresh(shared);
        super::images::refresh_changed(shared);
        // A modal surface shown or hidden moves the default emphasis.
        widget_keys::sync_default_emphasis(shared);
        self.shell.strips_on_top(Strips::Bars);
        super::overlay_scroll::update_all(shared);
        self.shell.strips_on_top(Strips::Captions);
        let reveal = std::mem::take(&mut shared.state.borrow_mut().reveal);
        for id in reveal {
            super::frames::scroll_to_visible(shared, id);
        }
        transactions::end_batch(shared);
        super::list_focus::update(shared);
        super::clipping::cut_editors(shared);
        Ok(std::mem::take(&mut self.batch.borrow_mut().touched))
    }

    fn before_focus(&self) {
        set_aside::dialog_came(&self.me());
        self.focus_seen.set(None);
    }

    fn batch_told(&self) {
        let names = std::mem::take(&mut self.batch.borrow_mut().names);
        names.raise(&self.me());
        let went = self.modal_went.take();
        if went || !self.modals_shown.borrow().is_empty() {
            super::pointer::modals_changed(&self.me(), went);
        }
    }

    fn telling(&self, began: Began, event: Event) -> Option<Event> {
        telling(&self.me(), began, event)
    }

    fn idle(&self, turn: &Turn) -> Vec<Event> {
        // The tables' rounds.
        super::table::row_step(&self.me(), turn);
        // What the cell grids owe the core after the batches that asked:
        // snapshot requests and pastes.
        super::cell_grid::take_requests(&self.me())
    }

    fn tick(&self) {
        transactions::tick(&self.me());
    }

    fn composing(&self, _window: WindowId, msg: &MSG) -> bool {
        if msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN {
            super::cell_grid::key_seen(&self.me(), msg.hwnd);
        }
        offer::composing(&self.me())
    }

    fn offer(&self, window: Option<WindowId>, msg: &MSG, key: Option<(Key, Modifiers)>) -> Offered {
        if matches!(msg.message, WM_MOUSEMOVE | WM_NCMOUSEMOVE) {
            super::pointer::moved_over(&self.me(), msg.hwnd);
        }
        match (window.and_then(|w| self.root(w)), key) {
            (Some(root), Some((key, modifiers))) => {
                offer::offer(&self.me(), root, msg, key, modifiers)
            }
            _ => Offered::Pass {
                walk: window.is_some(),
            },
        }
    }

    /// Never asked: no key of its waits (`offer.rs`).
    fn declined(&self, _widget: WidgetId, _key: Key, _modifiers: Modifiers) -> bool {
        false
    }

    fn untaken(&self, widget: WidgetId, key: Key, modifiers: Modifiers) {
        super::web_host::untaken(&self.me(), widget, key, modifiers);
    }

    fn key_target(
        &self,
        window: WindowId,
        key: Key,
        modifiers: Modifiers,
        step: KeyStep,
    ) -> Result<Option<WidgetId>, InUse> {
        widget_keys::key_target(&self.me(), window, key, modifiers, step)
    }

    fn walk(&self, window: WindowId, msg: &MSG, menu_has_it: bool) -> bool {
        let root = self.root(window);
        root.is_some_and(|root| offer::walk(&self.me(), root, msg, menu_has_it))
    }

    fn keep_in_reach(&self) {
        set_aside::keep_in_reach(&self.me());
    }

    fn holds(&self, window: WindowId) -> bool {
        set_aside::holds(&self.me(), window)
    }

    fn give_back(&self, _window: WindowId) -> bool {
        false
    }

    fn focused(&self, window: WindowId) -> Result<Option<WidgetId>, InUse> {
        let st = self.try_state().map_err(|_| InUse)?;
        // SAFETY: a plain query.
        let focus = unsafe { GetFocus() };
        let root = st.shell.root(window);
        Ok(match root == Some(focus) {
            // None, or one behind a dialog, which keeps it for the core.
            true => set_aside::focused(&self.me(), &st, focus),
            false => focus_owner(&st, focus),
        })
    }

    fn can_focus(&self, widget: WidgetId) -> Result<bool, InUse> {
        let st = self.try_state().map_err(|_| InUse)?;
        Ok(can_take_focus(&st, widget))
    }

    fn focus(&self, widget: WidgetId) -> Focused {
        let shared = &self.me();
        let hwnd = {
            let st = shared.state.borrow();
            st.widgets.get(&widget.0).map(focus_window)
        };
        let Some(hwnd) = hwnd else {
            return Focused::Moved;
        };
        if set_aside::ask(shared, widget, hwnd) {
            return Focused::SetAside;
        }
        // SAFETY: a live window of this thread. The focus messages come
        // synchronously; their events are queued while the batch applies.
        unsafe {
            let _ = SetFocus(Some(hwnd));
        }
        // R5-W1: focus moved by the app is revealed as keyboard focus is, but
        // for what a press is on, which would move under the pointer: a colour
        // picker's square, taller than the flyout it scrolls in.
        if !pointer_holds(shared, widget) {
            super::frames::scroll_to_visible(shared, widget);
        }
        Focused::Moved
    }

    fn enter(&self, window: WindowId, at: Enter, from: HWND) -> bool {
        let Some(root) = self.root(window) else {
            return false;
        };
        let next = widget_keys::next_stop(&self.me(), root, from, at == Enter::Last);
        if let Some(next) = next {
            if at != Enter::Jump {
                super::table::head::entering(&self.me(), next, at == Enter::Last);
            }
            // SAFETY: a live window of this thread.
            let _ = unsafe { SetFocus(Some(next)) };
        }
        next.is_some()
    }

    fn focus_told(&self, widget: WidgetId, gained: bool, by_pointer: bool) {
        self.told_focus.set(gained.then_some(widget));
        let shared = &self.me();
        // The default emphasis follows a focused push button.
        widget_keys::sync_default_emphasis(shared);
        // R5-W1: focus that comes to a widget any way but a pointer press
        // (Tab, a mnemonic, UI Automation's SetFocus, the app) brings it into
        // view, once the batch its report answers is applied. A press focuses
        // what is already under the pointer, and a held one goes on under it.
        if gained && !by_pointer && !pointer_holds(shared, widget) {
            shared.state.borrow_mut().reveal.push(widget);
        }
    }

    fn lend(&self) -> Option<Lent> {
        let st = self.try_state().ok()?;
        // SAFETY: a plain query.
        let widget = focus_owner(&st, unsafe { GetFocus() })?;
        let w = st.widgets.get(&widget.0)?;
        (w.kind == WidgetKind::WebView).then_some(Lent {
            widget,
            hwnd: w.hwnd,
        })
    }

    fn still_lent(&self, page: &Lent) -> bool {
        self.try_state().is_ok_and(|st| {
            let widget = st.widgets.get(&page.widget.0);
            widget.is_some_and(|w| w.hwnd == page.hwnd)
        })
    }

    fn window_of(&self, widget: WidgetId) -> Result<Option<WindowId>, InUse> {
        let st = self.try_state().map_err(|_| InUse)?;
        Ok(st.widgets.get(&widget.0).map(|w| w.window))
    }

    /// The widgets have no top-level window.
    fn owns(&self, _hwnd: HWND) -> Option<WindowId> {
        None
    }

    fn modal(&self, window: WindowId) -> Result<Modal, InUse> {
        let st = self.try_state().map_err(|_| InUse)?;
        Ok(widget_keys::modal(&st, window))
    }

    fn bounds(&self, widget: WidgetId) -> Result<Option<Bounds>, InUse> {
        let st = self.try_state().map_err(|_| InUse)?;
        let Some(w) = st.widgets.get(&widget.0) else {
            return Ok(None);
        };
        let mut rect = RECT::default();
        // SAFETY: plain queries on a live window; `rect` is valid for writes.
        let visible = unsafe {
            let _ = GetWindowRect(w.hwnd, &mut rect);
            IsWindowVisible(w.hwnd).as_bool()
        };
        Ok(Some(Bounds {
            window: w.window,
            rect,
            shows: visible && !widget_keys::behind_modal(&st, widget),
        }))
    }

    fn edit(&self, command: Edit) {
        // SAFETY: plain query; the message goes to this thread's focused
        // control, which belongs to one of the session's windows. One behind
        // a dialog is not edited by way of the menu either.
        unsafe {
            let focus = GetFocus();
            if focus.0.is_null() {
                return;
            }
            let (kind, id) = {
                let Ok(st) = self.try_state() else { return };
                let owner = focus_owner(&st, focus);
                if st.shell.window_at(GetAncestor(focus, GA_ROOT)).is_none()
                    || owner.is_some_and(|id| widget_keys::behind_modal(&st, id))
                {
                    return;
                }
                let widget = owner.and_then(|id| st.widgets.get(&id.0));
                (widget.map(|w| w.kind), owner)
            };
            match (kind, id) {
                (Some(WidgetKind::CellGrid), Some(id)) => {
                    if let Some((key, with)) = command.in_cells() {
                        super::cell_grid::keys::to_core(&self.me(), id, key, with);
                    }
                }
                (Some(WidgetKind::WebView), Some(id)) => {
                    super::web_view::edit(&self.me(), id, command);
                }
                _ => command.send(focus),
            }
        }
    }

    fn window_message(
        &self,
        window: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        let shared = &self.me();
        match msg {
            // The cursor of the widget under the pointer, passed up by the
            // default procedure of each window from it to here.
            WM_SETCURSOR if loword_l(lparam) as u32 == HTCLIENT => {
                super::pointer::set_cursor(shared, HWND(wparam.0 as *mut c_void))
            }
            WM_CHANGEUISTATE => super::cues::refuse(window, wparam, lparam),
            WM_ERASEBKGND => widget_procs::erase_with_background(shared, window, wparam),
            WM_MOUSEWHEEL => widget_procs::on_top_level_wheel(shared, wparam, lparam),
            // Sideways: only a table scrolls that way.
            WM_MOUSEHWHEEL => {
                let at = (signed_x(lparam), signed_y(lparam));
                super::table::input::wheel_at(shared, at, wparam, true)
            }
            WM_GESTURENOTIFY => {
                super::fingers::lands(shared, lparam);
                None
            }
            WM_GESTURE => super::fingers::pulls(shared, lparam),
            _ => widget_procs::control_message(shared, window, msg, wparam, lparam),
        }
    }
}

/// Register the widgets' window classes. Idempotent within a process.
fn register_widget_classes(hinstance: HINSTANCE) -> Result<(), AluError> {
    let register = |name, proc, brush| register_class(hinstance, name, proc, brush);
    // The `COLOR_* + 1` convention selects a system-color class background.
    let button_face = HBRUSH((COLOR_BTNFACE.0 + 1) as isize as *mut c_void);
    register(ALU_SCROLL_CLASS, scroll_proc, button_face)?;
    register(ALU_GROUP_CLASS, group_proc, button_face)?;
    // Surfaces paint their whole client area in WM_PAINT and skip erasing.
    register(ALU_SURFACE_CLASS, surface_proc, HBRUSH::default())?;
    register(
        overlay_scroll::INDICATOR_CLASS,
        overlay_scroll::indicator_proc,
        HBRUSH::default(),
    )?;
    register(
        ring_window::RING_CLASS,
        ring_window::ring_proc,
        HBRUSH::default(),
    )?;
    // The table and its body paint everything from a back buffer.
    for (name, proc) in super::table::classes() {
        register(name, proc, HBRUSH::default())?;
    }
    // The cell grid paints everything from its buffers (`cell_grid/`).
    let (name, proc) = super::cell_grid::class();
    register(name, proc, HBRUSH::default())
}

/// The widget that `mutation` changes; none for one that changes nothing on
/// the screen, or creates one.
fn changes(mutation: &Mutation) -> Option<WidgetId> {
    match mutation {
        Mutation::SetProp { id, .. }
        | Mutation::SetFrame { id, .. }
        | Mutation::SetScrollContentSize { id, .. }
        | Mutation::Destroy { id }
        | Mutation::Reorder { id, .. }
        | Mutation::AppendText { id, .. }
        | Mutation::ScrollToVisible { id }
        | Mutation::PostWebMessage { id, .. }
        | Mutation::ReloadWebView { id }
        | Mutation::EditRows { id, .. }
        | Mutation::PutRows { id, .. }
        | Mutation::ReleaseRows { id, .. }
        | Mutation::ForgetRowHeights { id }
        | Mutation::SelectRows { id, .. }
        | Mutation::ScrollToRow { id, .. }
        | Mutation::RowLocated { id, .. } => Some(*id),
        _ => None,
    }
}

fn apply_one(shared: &Rc<Win32Content>, mutation: Mutation) -> Result<(), AluError> {
    match mutation {
        Mutation::Create {
            id,
            kind,
            parent,
            props,
            before,
        } => {
            transactions::created(shared, id);
            create_widget(shared, id, kind, parent, props, before)?
        }
        Mutation::Reorder { id, before } => super::order::place(shared, id, before),
        Mutation::SetProp { id, prop } => {
            if !transactions::set_prop(shared, id, &prop) {
                apply_prop(shared, id, prop)
            }
        }
        Mutation::SetFrame { id, frame } => {
            if !transactions::set_frame(shared, id, frame) {
                apply_frame(shared, id, frame)
            }
        }
        Mutation::Transaction { duration_ms, curve } => {
            transactions::begin(shared, duration_ms, curve)
        }
        Mutation::SetScrollContentSize { id, width, height } => {
            apply_scroll_content(shared, id, width, height)
        }
        Mutation::Destroy { id } => {
            transactions::destroyed(shared, id);
            destroy_widget(shared, id)
        }
        Mutation::ScrollToVisible { id } => shared.state.borrow_mut().reveal.push(id),
        // WS-5E: the Appliance kinds.
        Mutation::DecideNavigation {
            id,
            navigation,
            allow,
        } => super::web_view::decide(shared, id, navigation, allow),
        Mutation::ReloadWebView { id } => super::web_view::reload(shared, id),
        Mutation::PostWebMessage { id, message } => {
            super::web_view::post_message(shared, id, message)
        }
        Mutation::AppendText { id, text } => super::log_view::append(shared, id, &text),
        m @ (Mutation::EditRows { .. }
        | Mutation::PutRows { .. }
        | Mutation::ReleaseRows { .. }
        | Mutation::ForgetRowHeights { .. }
        | Mutation::SelectRows { .. }
        | Mutation::ScrollToRow { .. }
        | Mutation::RowLocated { .. }) => {
            super::table::mutation(shared, &m);
        }
        m @ (Mutation::UpdateCells { .. } | Mutation::PasteCells { .. }) => {
            super::cell_grid::mutation(shared, &m);
        }
        Mutation::Announce {
            window,
            message,
            priority,
        } => {
            super::cell_grid::uia::announce(shared, window, &message, priority);
        }
        other => aluminium_core::unhandled!("win32", "Mutation", &other),
    }
    Ok(())
}

/// `mutation` may change what an overlay covers (`behind.rs`).
fn note_change(shared: &Win32Content, mutation: &Mutation) {
    use NativeParent as P;
    let mut st = shared.state.borrow_mut();
    match mutation {
        Mutation::SetProp { id, .. }
        | Mutation::SetFrame { id, .. }
        | Mutation::SetScrollContentSize { id, .. }
        | Mutation::Reorder { id, .. }
        | Mutation::ScrollToVisible { id }
        | Mutation::AppendText { id, .. }
        | Mutation::Destroy { id } => super::behind::changed(&mut st, Some(*id)),
        Mutation::Create {
            parent: P::SurfaceContent(p) | P::ScrollContent(p),
            ..
        } => super::behind::changed(&mut st, Some(*p)),
        Mutation::Create { .. } => super::behind::changed(&mut st, None),
        _ => {}
    }
}

/// `event` as the core gets it, now that its turn has come. Nothing is told of
/// what a dialog has come over in the meantime (`set_aside.rs`), but that a
/// press the app has heard of was taken away.
fn telling(shared: &Rc<Win32Content>, began: Began, event: Event) -> Option<Event> {
    if let Some(cancel) = set_aside::taken_away(shared, began, &event) {
        return Some(cancel);
    }
    if set_aside::too_late(shared, began, &event) {
        return None;
    }
    match event {
        // The core waits for an answer: there is nothing to paste.
        Event::CellPaste { id, .. } if began.is_late(shared, &shared.state.borrow(), id) => {
            Some(Event::CellPaste {
                id,
                text: String::new(),
            })
        }
        event => Some(event),
    }
}
