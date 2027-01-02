//! The widgets: which there are, in what order, and what every kind has (its
//! place, whether it shows and is enabled, its names, its keys). What only one
//! kind has is in its own file (`crate::kinds`).

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use aluminium_core::protocol::{
    AccessibilityRole, ButtonRole, CellKey, ColorValue, Event, FocusRingVisibility, Key,
    ModalToolbar, Modifiers, Mutation, NativeParent, Prop, Rect, Rgba, Shortcut, TableLook,
    WidgetId, WidgetKind, WindowId,
};
use aluminium_windows::line::{focused_key, Bounds, Focused, FocusedKey, KeyButton, Shell};
use aluminium_windows::table_rules::table_of;
use aluminium_windows::web_view;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows_core::{EventRevoker, Interface};

use super::colors::{self, Named};
use super::drawn::Around;
use super::{modals, WinUiContent};
use crate::bindings::{
    AccessibilityView, AutomationProperties, Canvas, DependencyObject, FocusState, IControl,
    IFrameworkElement, IUIElement, IUIElementCollection, KeyboardNavigationMode, ToolTipService,
    UIElement, UIElementCollection, Visibility,
};
use crate::handler;
use crate::kinds::{self, Across, Control, Own, Tell};
use crate::xaml::fonts::{Font, Installed};
use crate::xaml::{boxed, cursor, usable, Result};

pub(super) struct Widget {
    // Before the element they listen to.
    _events: Vec<EventRevoker>,
    /// Until it is loaded, for what waits for that.
    loaded: RefCell<Option<EventRevoker>>,
    pub(super) id: WidgetId,
    pub(super) kind: WidgetKind,
    pub(super) window: WindowId,
    pub(super) parent: NativeParent,
    pub(super) control: Rc<dyn Control>,
    pub(super) element: UIElement,
    /// In its parent, as the core gave it.
    pub(super) frame: Cell<Rect>,
    pub(super) hidden: Cell<bool>,
    pub(super) enabled: Cell<bool>,
    /// The app gave it a context menu.
    pub(super) has_menu: Cell<bool>,
    /// What a surface says of itself, and paints.
    pub(super) a11y_role: Cell<Option<AccessibilityRole>>,
    pub(super) a11y_selected: Rc<Cell<Option<bool>>>,
    /// Of a control of XAML's. A label has its own.
    font: Cell<Font>,
    /// A font of the app's own, as long as the control draws in it.
    face: RefCell<Option<Arc<Installed>>>,
    pub(super) fill: Cell<Rgba>,
    /// Whether it is one, of a surface that is modal, and what it leaves of the
    /// toolbar.
    modal: Cell<bool>,
    pub(super) modal_toolbar: Cell<ModalToolbar>,
    /// Whether a surface has a focus ring (`ring.rs`).
    pub(super) focus_ring: Cell<FocusRingVisibility>,
    /// A surface that is the box of the field in it.
    chrome: Cell<bool>,
    named: RefCell<Named>,
    role: Cell<ButtonRole>,
    /// `Prop::AccessibilityHidden`.
    unseen: Cell<bool>,
    equivalent: Cell<Option<Shortcut>>,
}

impl Widget {
    pub(super) fn focus(&self, shell: &Shell, state: FocusState) -> Result<Focused> {
        let part = self.control.focus_part()?.cast::<IUIElement>()?;
        let moved = part.Focus(state)?;
        Ok(match moved || self.is_loaded(shell)? {
            true => Focused::Moved,
            false => Focused::NotNow,
        })
    }

    /// Whether XAML has it loaded; if not, there is a turn when it has.
    fn is_loaded(&self, shell: &Shell) -> Result<bool> {
        let element = self.element.cast::<IFrameworkElement>()?;
        if element.IsLoaded()? {
            return Ok(true);
        }
        let turn = shell.clone();
        let loaded = element.Loaded(handler!(move || turn.later()))?;
        self.loaded.replace(Some(loaded));
        Ok(false)
    }

    /// How far down what is in it is scrolled, in points: 0 where nothing is.
    pub(super) fn scrolled(&self) -> f32 {
        if let Some(table) = self.control.as_table() {
            return table.with(|table| table.offset() as f32).unwrap_or(0.0);
        }
        let scroll = self.control.as_scroll();
        scroll.map_or(0.0, |scroll| scroll.offset().unwrap_or(0.0))
    }

    pub(super) fn is_focused_by_pointer(&self) -> bool {
        let part = self.control.focus_part();
        let state = part.and_then(|part| part.cast::<IUIElement>()?.FocusState());
        state == Ok(FocusState::Pointer)
    }
}

/// Apply `mutation`, one about a widget.
pub(super) fn apply(content: &WinUiContent, mutation: Mutation) -> Result<()> {
    if let Some(id) = table_of(&mutation) {
        if let Some(table) = changed(content, id)
            .as_ref()
            .and_then(|w| w.control.as_table())
        {
            table.apply(&mutation);
        }
        return Ok(());
    }
    match mutation {
        Mutation::Create {
            id,
            kind,
            parent,
            props,
            before,
        } => create(content, id, kind, parent, props, before),
        Mutation::SetProp { id, prop } => match changed(content, id) {
            Some(widget) => {
                unsettle(content, &widget);
                set_prop(content, &widget, prop)
            }
            None => Ok(()),
        },
        Mutation::SetFrame { id, frame } => match changed(content, id) {
            Some(widget) => {
                unsettle(content, &widget);
                set_frame(&widget, frame)
            }
            None => Ok(()),
        },
        Mutation::Reorder { id, before } => match changed(content, id) {
            Some(widget) => reorder(content, id, &widget, before),
            None => Ok(()),
        },
        Mutation::SetScrollContentSize { id, width, height } => {
            let widget = changed(content, id);
            match widget
                .as_ref()
                .and_then(|widget| widget.control.as_scroll())
            {
                Some(scroll) => scroll.set_content_size(width, height),
                None => Ok(()),
            }
        }
        Mutation::AppendText { id, text } => {
            if let Some(widget) = changed(content, id) {
                widget.control.append(&text);
                unsettle(content, &widget);
            }
            Ok(())
        }
        Mutation::UpdateCells { id, patch } => {
            if let Some(widget) = changed(content, id) {
                if let Some(grid) = widget.control.as_cells() {
                    grid.receive(&patch);
                }
                unsettle(content, &widget);
            }
            Ok(())
        }
        Mutation::PasteCells { id } => {
            let widget = content.widget(id);
            if let Some(grid) = widget.as_ref().and_then(|w| w.control.as_cells()) {
                grid.paste();
            }
            Ok(())
        }
        // With the frames that the whole batch gives.
        Mutation::ScrollToVisible { id } => {
            content.batch.borrow_mut().show.push(id);
            Ok(())
        }
        Mutation::Destroy { id } => destroy(content, id),
        Mutation::DecideNavigation {
            id,
            navigation,
            allow,
        } => {
            web_view::decide(&content.me(), id, navigation, allow);
            Ok(())
        }
        Mutation::PostWebMessage { id, message } => {
            web_view::post_message(&content.me(), id, message);
            Ok(())
        }
        Mutation::ReloadWebView { id } => {
            web_view::reload(&content.me(), id);
            Ok(())
        }
        other => {
            let text = format!("{other:?}");
            let name = text.split([' ', '{', '(']).next().unwrap_or_default();
            missing(content, format!("Mutation::{name}"));
            Ok(())
        }
    }
}

/// It shows what the batch has for it when that is all there.
fn unsettle(content: &WinUiContent, widget: &Widget) {
    let waiting = &mut content.batch.borrow_mut().unsettled;
    let waits = matches!(widget.kind, WidgetKind::LogView | WidgetKind::CellGrid);
    if waits && !waiting.contains(&widget.id) {
        waiting.push(widget.id);
    }
}

fn missing(content: &WinUiContent, what: String) {
    content.batch.borrow_mut().missing.push(what);
}

fn touch(content: &WinUiContent, window: WindowId) {
    content.batch.borrow_mut().touched.insert(window.0);
}

/// Widget `id`, which the batch changes. `None`: it was refused, and the batch
/// ends with that.
fn changed(content: &WinUiContent, id: WidgetId) -> Option<Rc<Widget>> {
    let widget = content.widget(id)?;
    touch(content, widget.window);
    Some(widget)
}

/// XAML's list of the widgets in `parent`.
pub(super) fn children(
    content: &WinUiContent,
    parent: NativeParent,
) -> Result<Option<UIElementCollection>> {
    match parent {
        NativeParent::Window(id) => content.window(id).map(|w| w.children()).transpose(),
        NativeParent::SurfaceContent(id) | NativeParent::ScrollContent(id) => {
            match content.widget(id) {
                Some(widget) => widget.control.children(),
                None => Ok(None),
            }
        }
        NativeParent::TableCell(key) => {
            let widget = content.widget(key.table);
            let table = widget.as_ref().and_then(|widget| widget.control.as_table());
            table.map(|table| table.cell(key)).transpose()
        }
        _ => Ok(None),
    }
}

/// The window `parent` is or is in.
fn window_of(content: &WinUiContent, parent: NativeParent) -> Option<WindowId> {
    match parent {
        NativeParent::Window(id) => Some(id),
        _ => Some(content.widget(parent.container()?)?.window),
    }
}

fn create(
    content: &WinUiContent,
    id: WidgetId,
    kind: WidgetKind,
    parent: NativeParent,
    props: Vec<Prop>,
    before: Option<WidgetId>,
) -> Result<()> {
    let (Some(window), Some(list)) = (window_of(content, parent), children(content, parent)?)
    else {
        missing(content, format!("{kind:?} in {parent:?}"));
        return Ok(());
    };
    if kind == WidgetKind::WebView {
        content.shell.before_a_web_view();
    }
    let tell = tongue(content, window, id);
    let front = content.me.clone();
    let held = content.me.clone();
    let covered = content.me.clone();
    let came = content.me.clone();
    let placed = content.me.clone();
    let pressing = content.me.clone();
    let (there, inside) = (content.me.clone(), content.me.clone());
    let keyboard = content.me.clone();
    let shell = content.shell.clone();
    // Another one may have its number later.
    let made: Rc<OnceCell<Weak<Widget>>> = Rc::default();
    let own = made.clone();
    let selected: Rc<Cell<Option<bool>>> = Rc::default();
    let tell = tell
        .chosen_by(selected.clone())
        .when_in_front(move |args| {
            let front = front.upgrade().and_then(|content| {
                super::hover::passed(&content, window, args);
                super::pointer::target(&content, window, args)
            });
            front.is_some_and(|widget| widget.id == id)
        })
        .when_covered(move |args| {
            let content = covered.upgrade();
            content.is_some_and(|content| super::hover::is_covered(&content, window, id, args))
        })
        .when_came(move |args| match came.upgrade() {
            Some(content) => {
                super::hover::passed(&content, window, args);
                true
            }
            None => false,
        })
        .when_placed(move |args| {
            let content = placed.upgrade()?;
            super::pointer::on_screen(&content, window, args)
        })
        .when_press_held(move || {
            let content = pressing.upgrade();
            content.is_some_and(|content| super::pointer::is_held(&content, window))
        })
        .when_pointer_free(move || !shell.has_menu())
        .when_there(move || {
            let (Some(content), Some(own)) = (there.upgrade(), own.get()) else {
                return false;
            };
            let widget = content.widget(id);
            widget.is_some_and(|widget| {
                std::ptr::eq(Rc::as_ptr(&widget), own.as_ptr()) && is_shown(&content, &widget)
            })
        })
        .when_inside(move |hwnd| {
            let content = inside.upgrade();
            content.is_some_and(|content| {
                let window = content.window(window);
                window.is_some_and(|window| window.has_text_of(&content.shell, hwnd))
            })
        })
        .when_keyboard(move || {
            let content = keyboard.upgrade();
            content.is_some_and(|content| {
                let window = content.window(window);
                window.is_some_and(|window| window.has_keyboard(&content.shell))
            })
        })
        .when_let_go(move |args| {
            if let Some(content) = held.upgrade() {
                super::pointer::let_go(&content, window, args);
            }
        })
        .drawn_as(Around {
            content: content.me.clone(),
            id,
        });
    let Some(Own(mut events, control)) = kinds::make(kind, id, tell.clone())? else {
        missing(content, format!("WidgetKind::{kind:?}"));
        return Ok(());
    };
    let element = control.element()?;
    events.extend(super::wheel::keep_still(kind, &element, tell)?);
    let widget = Rc::new(Widget {
        _events: events,
        loaded: RefCell::new(None),
        id,
        kind,
        window,
        parent,
        control,
        element,
        frame: Cell::new(Rect::default()),
        hidden: Cell::new(false),
        enabled: Cell::new(true),
        has_menu: Cell::new(false),
        a11y_role: Cell::new(None),
        a11y_selected: selected,
        font: Cell::new(Font::PLAIN),
        face: RefCell::default(),
        fill: Cell::new(Rgba::new(0, 0, 0, 0)),
        modal: Cell::new(false),
        modal_toolbar: Cell::default(),
        focus_ring: Cell::default(),
        chrome: Cell::new(false),
        named: RefCell::default(),
        role: Cell::new(ButtonRole::Normal),
        unseen: Cell::new(false),
        equivalent: Cell::new(None),
    });
    let _ = made.set(Rc::downgrade(&widget));
    let key = widget.element.as_raw() as usize;
    content.elements.borrow_mut().insert(key, id);
    content.widgets.borrow_mut().insert(id.0, widget.clone());
    if takes_text(kind) {
        content.texts.borrow_mut().push(id);
    }
    if let Some(table) = widget.control.as_table() {
        super::tables::add(content, id, table);
    }
    if let Some(grid) = widget.control.as_cells() {
        super::cells::created(content, window, id, grid);
    }
    touch(content, window);
    unsettle(content, &widget);
    // Before it is in the tree: a control takes its template there, with what
    // it has been told by then.
    let (page, props): (Vec<_>, Vec<_>) =
        (props.into_iter()).partition(|prop| matches!(prop, Prop::Url(_) | Prop::MaxRestarts(_)));
    for prop in props {
        set_prop(content, &widget, prop)?;
    }
    if takes_text(kind)
        && around(content, &widget)
            .next()
            .is_some_and(|w| w.chrome.get())
    {
        widget.control.in_chrome()?;
    }
    let (at, last) = {
        let mut order = content.order.borrow_mut();
        let siblings = order.entry(parent).or_default();
        let at = before.and_then(|b| siblings.iter().position(|s| *s == b));
        let at = at.unwrap_or(siblings.len());
        siblings.insert(at, id);
        (at, at + 1 == siblings.len())
    };
    match last {
        true => list.Append(&widget.element)?,
        false => list.InsertAt(at as u32, &widget.element)?,
    }
    if kind == WidgetKind::WebView {
        super::web::created(&content.me(), &widget);
    }
    for prop in page {
        set_prop(content, &widget, prop)?;
    }
    Ok(())
}

/// How a control tells.
fn tongue(content: &WinUiContent, window: WindowId, id: WidgetId) -> Tell {
    let (me, shell) = (content.me.clone(), content.shell.clone());
    let shown = me.clone();
    let event = move |event| shell.emit(event);
    let tell = Tell::with(event, move || {
        let Some(content) = me.upgrade() else {
            return false;
        };
        match content.widget(id) {
            Some(widget) => is_unblocked(&content, &widget),
            None => content
                .window(window)
                .is_some_and(|window| window.is_usable()),
        }
    });
    tell.when_to_show(move |part| {
        if let Some(content) = shown.upgrade() {
            content.show_by_xaml(id, part);
        }
    })
}

/// The widget that `event` says the user did something with.
pub(super) fn used(event: &Event) -> Option<WidgetId> {
    match event {
        Event::TextEdited(edit) => Some(edit.id),
        Event::Clicked { id }
        | Event::Submitted { id }
        | Event::Toggled { id, .. }
        | Event::SelectionChanged { id, .. }
        | Event::DateChanged { id, .. }
        | Event::ValueChanged { id, .. } => Some(*id),
        _ => None,
    }
}

/// Whether the user can type into a `kind`.
fn takes_text(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::TextInput
            | WidgetKind::TextArea
            | WidgetKind::SecureInput
            | WidgetKind::NumberInput
    )
}

/// The system's colours in `window` once more.
pub(super) fn recolor(content: &WinUiContent, window: WindowId) -> Result<()> {
    for (_, widget) in content.widgets_in(window) {
        let named = widget.named.borrow().all();
        for prop in named {
            set_prop(content, &widget, prop)?;
        }
    }
    Ok(())
}

fn set_prop(content: &WinUiContent, widget: &Widget, prop: Prop) -> Result<()> {
    let is_named = widget.named.borrow_mut().note(&prop);
    let view = content.shell.view(widget.window).filter(|_| is_named);
    let prop = match view {
        Some(view) => colors::resolved(prop, &view),
        None => prop,
    };
    let object = || widget.element.cast::<DependencyObject>();
    match prop {
        Prop::Enabled(on) => {
            widget.enabled.set(on);
            // What is no control of XAML's has no such state. A surface has
            // one of its own; the others, a label, hand it back.
            match widget.element.cast::<IControl>() {
                Ok(control) => control.SetIsEnabled(on)?,
                Err(_) => _ = widget.control.set(Prop::Enabled(on))?,
            }
        }
        Prop::Hidden(hidden) => {
            widget.hidden.set(hidden);
            if hidden {
                cancel(content, widget);
            }
            let shown = match hidden {
                true => Visibility::Collapsed,
                false => Visibility::Visible,
            };
            widget.element.cast::<IUIElement>()?.SetVisibility(shown)?;
            widget.control.set(Prop::Hidden(hidden))?;
            if hidden {
                content.shell.hidden();
            }
        }
        Prop::AccessibilityLabel(text) => {
            AutomationProperties::SetName(&object()?, &text)?;
            // A label that shows less than its text has a name of its own.
            widget.control.set(Prop::AccessibilityLabel(text))?;
        }
        Prop::AccessibilityHelp(text) => AutomationProperties::SetHelpText(&object()?, &text)?,
        Prop::AccessibilityIdentifier(text) => {
            AutomationProperties::SetAutomationId(&object()?, &text)?
        }
        Prop::AccessibilityHidden(hidden) => {
            widget.unseen.set(hidden);
            let view = match hidden {
                true => AccessibilityView::Raw,
                false => AccessibilityView::Content,
            };
            AutomationProperties::SetAccessibilityView(&object()?, view)?
        }
        Prop::AccessibilityRequired(on) => {
            AutomationProperties::SetIsRequiredForForm(&object()?, on)?
        }
        Prop::Tooltip(text) => {
            match text.is_empty() {
                true => ToolTipService::SetToolTip(&object()?, None)?,
                false => ToolTipService::SetToolTip(&object()?, &boxed(&text))?,
            }
            // A surface is under the pointer only where something needs it.
            widget.control.set(Prop::Tooltip(text))?;
        }
        Prop::Cursor(kind) => {
            cursor::set(&widget.element, kind)?;
            widget.control.set(Prop::Cursor(kind))?;
        }
        Prop::Url(url) if widget.kind == WidgetKind::WebView => {
            web_view::set_url(&content.me(), widget.id, url);
        }
        Prop::MaxRestarts(max) if widget.kind == WidgetKind::WebView => {
            web_view::set_max_restarts(&content.me(), widget.id, max);
        }
        // A text field keeps its own, as the contract says.
        Prop::ContextMenu(_)
            if matches!(
                widget.kind,
                WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::TextArea
            ) => {}
        Prop::ContextMenu(on) => {
            widget.has_menu.set(on);
            // What has one of its own, a label or a number field, leaves it.
            widget.control.set(Prop::ContextMenu(on))?;
        }
        Prop::Modal(on) => {
            widget.modal.set(on);
            let mut all = content.modals.borrow_mut();
            all.retain(|id| *id != widget.id);
            all.extend(on.then_some(widget.id));
            drop(all);
            // Tab goes round in it.
            let ui = widget.element.cast::<IUIElement>()?;
            ui.SetTabFocusNavigation(match on {
                true => KeyboardNavigationMode::Cycle,
                false => KeyboardNavigationMode::Local,
            })?;
        }
        Prop::FocusRing(ring) => widget.focus_ring.set(ring),
        Prop::ModalToolbar(toolbar) => widget.modal_toolbar.set(toolbar),
        Prop::KeyEquivalent(shortcut) => widget.equivalent.set(Some(shortcut)),
        prop => {
            let mut selected = None;
            match prop {
                Prop::ButtonRole(role) => widget.role.set(role),
                Prop::AccessibilityRole(role) => widget.a11y_role.set(Some(role)),
                Prop::AccessibilitySelected(on) => {
                    selected = Some((widget.a11y_selected.replace(Some(on)), on))
                }
                Prop::Background(ColorValue::Rgba(color)) => widget.fill.set(color),
                Prop::FieldChrome(on) => widget.chrome.set(on),
                Prop::TableLook(ref look) => widget.fill.set(match look.as_deref() {
                    Some(TableLook {
                        background: ColorValue::Rgba(color),
                        ..
                    }) => *color,
                    _ => Rgba::new(0, 0, 0, 0),
                }),
                _ => {}
            }
            let other = widget.control.set(prop)?;
            match other {
                None => {}
                // Of a control of XAML's, whose peer asks for it.
                Some(Prop::AccessibilitySelected(_)) => {
                    if let Some((was, now)) = selected {
                        if (was == Some(true)) != now {
                            usable::tell_chosen(&widget.element, now);
                        }
                    }
                }
                Some(Prop::FontFamily(family)) => {
                    dress(widget, |font| font.family = family)?;
                }
                Some(Prop::Figures(figures)) => dress(widget, |font| font.figures = figures)?,
                Some(prop) => missing(content, format!("{prop:?} of {:?}", widget.kind)),
            }
        }
    }
    Ok(())
}

/// Another font for a control of XAML's. What is none has the one that it draws in:
/// no app fails for a font.
fn dress(widget: &Widget, change: impl FnOnce(&mut Font)) -> Result<()> {
    let mut font = widget.font.get();
    change(&mut font);
    widget.font.set(font);
    if let Ok(control) = widget.element.cast::<IControl>() {
        // The one before is in use until here.
        let face = font.put_on(&control)?;
        drop(widget.face.replace(face));
    }
    Ok(())
}

/// Nobody can use `widget` any more, nor what is in it.
fn cancel(content: &WinUiContent, widget: &Widget) {
    widget.control.cancel(true);
    for (_, inside) in content.widgets_in(widget.window) {
        if around(content, &inside).any(|around| std::ptr::eq(&*around, widget)) {
            inside.control.cancel(true);
        }
    }
}

fn set_frame(widget: &Widget, frame: Rect) -> Result<()> {
    widget.frame.set(frame);
    Canvas::SetLeft(&widget.element, f64::from(frame.x))?;
    Canvas::SetTop(&widget.element, f64::from(frame.y))?;
    let sized = widget.element.cast::<IFrameworkElement>()?;
    sized.SetWidth(f64::from(frame.width.max(0.0)))?;
    sized.SetHeight(f64::from(frame.height.max(0.0)))?;
    widget.control.framed()
}

/// Before `before`, or last. Moved within the list, not out and in again: that
/// would take the focus from it.
fn reorder(
    content: &WinUiContent,
    id: WidgetId,
    widget: &Widget,
    before: Option<WidgetId>,
) -> Result<()> {
    let Some(list) = children(content, widget.parent)? else {
        return Ok(());
    };
    let moved = {
        let mut order = content.order.borrow_mut();
        let siblings = order.entry(widget.parent).or_default();
        siblings.iter().position(|s| *s == id).map(|from| {
            siblings.remove(from);
            let to = before.and_then(|b| siblings.iter().position(|s| *s == b));
            let to = to.unwrap_or(siblings.len());
            siblings.insert(to, id);
            (from, to)
        })
    };
    match moved {
        Some((from, to)) if from != to => list
            .cast::<IUIElementCollection>()?
            .Move(from as u32, to as u32),
        _ => Ok(()),
    }
}

fn destroy(content: &WinUiContent, id: WidgetId) -> Result<()> {
    let widget = content.widgets.borrow_mut().remove(&id.0);
    let Some(widget) = widget else {
        return Ok(());
    };
    touch(content, widget.window);
    if widget.kind == WidgetKind::WebView {
        web_view::destroyed(&content.me(), id);
    }
    widget.control.cancel(true);
    let key = widget.element.as_raw() as usize;
    content.elements.borrow_mut().remove(&key);
    content.texts.borrow_mut().retain(|text| *text != id);
    content.tables.remove(id);
    content.modals.borrow_mut().retain(|modal| *modal != id);
    content.grids.borrow_mut().retain(|grid| *grid != id);
    content.presses.borrow_mut().forget(id);
    let at = {
        let mut order = content.order.borrow_mut();
        let siblings = order.entry(widget.parent).or_default();
        let at = siblings.iter().position(|s| *s == id);
        at.map(|at| siblings.remove(at));
        at
    };
    // Its children went before it.
    for inside in [
        NativeParent::SurfaceContent(id),
        NativeParent::ScrollContent(id),
    ] {
        content.order.borrow_mut().remove(&inside);
    }
    super::tables::let_go_of(content, id);
    content.shell.gone(id);
    if let (Some(at), Some(list)) = (at, children(content, widget.parent)?) {
        list.RemoveAt(at as u32)?;
    }
    super::tables::left_cell(content, widget.parent)
}

/// The widgets that `widget` is in, from the inside out.
pub(super) fn around<'c>(
    content: &'c WinUiContent,
    widget: &Widget,
) -> impl Iterator<Item = Rc<Widget>> + 'c {
    let up = move |parent: NativeParent| parent.container().and_then(|id| content.widget(id));
    std::iter::successors(up(widget.parent), move |around| up(around.parent))
}

/// Whether nothing hides `widget`, not what it is in either.
pub(super) fn is_shown(content: &WinUiContent, widget: &Widget) -> bool {
    !widget.hidden.get() && !around(content, widget).any(|around| around.hidden.get())
}

/// Whether the user can do something with `widget`: it shows, is enabled, and
/// no dialog blocks its window.
pub(super) fn is_usable(content: &WinUiContent, widget: &Widget) -> bool {
    widget.enabled.get() && is_shown(content, widget) && is_unblocked(content, widget)
}

/// Whether no dialog is over `widget`.
pub(super) fn is_unblocked(content: &WinUiContent, widget: &Widget) -> bool {
    let window = content.window(widget.window);
    !modals::is_behind(content, widget) && window.is_some_and(|window| window.is_usable())
}

/// The app asks to see a widget.
pub(super) struct Wish {
    pub(super) id: WidgetId,
    /// What of it, if all of it is wider than the view: about the caret.
    pub(super) part: Option<Across>,
    /// The scroll views that a later wish has moved: they stay as they are.
    pub(super) moved: Vec<WidgetId>,
}

/// Scroll what the widget of `wish` is in so far that it is in view. Returns the
/// scroll views; `None`: not yet, one that is not loaded has no size, and there
/// is a turn when it is.
pub(super) fn show(content: &WinUiContent, wish: &Wish) -> Result<Option<Vec<WidgetId>>> {
    let Some(widget) = content.widget(wish.id) else {
        return Ok(Some(Vec::new()));
    };
    let up = std::iter::successors(widget.parent.container(), |id| {
        content.widget(*id)?.parent.container()
    });
    let up: Vec<_> = up
        .filter_map(|id| Some((id, content.widget(id)?)))
        .collect();
    let mut scrolls = Vec::new();
    for (id, around) in &up {
        if around.control.as_scroll().is_none() || wish.moved.contains(id) {
            continue;
        }
        if !around.is_loaded(&content.shell)? {
            return Ok(None);
        }
        scrolls.push(*id);
    }
    let mut frame = widget.frame.get();
    let mut parent = widget.parent;
    let whole = (0.0, frame.width);
    let part = wish.part.unwrap_or(whole);
    for (id, around) in &up {
        if let Some(scroll) = around.control.as_scroll() {
            frame.y -= match scrolls.contains(id) {
                true => scroll.show(frame.y, frame.height)?,
                false => scroll.offset()?,
            };
        } else if let (NativeParent::TableCell(key), Some(table)) =
            (parent, around.control.as_table())
        {
            let (x, y) = table.show_cell(key, &frame, part);
            (frame.x, frame.y) = (frame.x + x, frame.y + y);
        } else {
            frame.y += inside_at(around, parent).1;
        }
        let around_it = around.frame.get();
        (frame.x, frame.y) = (frame.x + around_it.x, frame.y + around_it.y);
        parent = around.parent;
    }
    Ok(Some(scrolls))
}

/// Whether widget `id` can have the focus: there, shown, enabled, and of a
/// kind that takes it.
pub(super) fn can_focus(content: &WinUiContent, id: WidgetId) -> bool {
    content.widget(id).is_some_and(|widget| {
        let takes = match widget.control.keys() {
            Some(keys) => keys.takes,
            None => {
                let none = matches!(
                    widget.kind,
                    WidgetKind::Label
                        | WidgetKind::Image
                        | WidgetKind::Divider
                        | WidgetKind::ProgressBar
                        | WidgetKind::Scroll
                        | WidgetKind::Shape
                );
                !none && widget.enabled.get()
            }
        };
        takes && is_shown(content, &widget)
    })
}

/// Whether it may have the keyboard: what the core can focus, and a label
/// whose text the user selects and copies. XAML lets no other label have it.
/// The core hears nothing of that, as on macOS.
pub(super) fn can_hold_focus(content: &WinUiContent, id: WidgetId) -> bool {
    let label = |widget: Rc<Widget>| widget.kind == WidgetKind::Label && is_shown(content, &widget);
    can_focus(content, id) || content.widget(id).is_some_and(label)
}

/// Whether plain Return is the control's own here, beside what the contract's
/// table gives it: a button clicks, as everywhere in Windows, and a closed
/// drop-down opens, as WinUI has it. The default button does not get it then.
pub(super) fn owns_return(kind: WidgetKind, key: Key, modifiers: Modifiers) -> bool {
    matches!(kind, WidgetKind::Button | WidgetKind::Select)
        && key == Key::Enter
        && modifiers.is_empty()
}

/// Whether the page with the focus has `key` before the window does: what one
/// types and edits with, Space and Return. It does not say whether it used them.
pub(super) fn page_owns(key: Key, modifiers: Modifiers) -> bool {
    let edits = focused_key(WidgetKind::TextArea, key, modifiers) == FocusedKey::Consumed;
    let presses = matches!(key, Key::Enter | Key::Space);
    edits || (presses && (modifiers | Modifiers::SHIFT) == Modifiers::SHIFT)
}

/// The buttons of `window` that a key can click, in document order: a surface
/// that can be clicked is one too.
pub(super) fn key_buttons(content: &WinUiContent, window: WindowId) -> Vec<KeyButton> {
    let mut found = Vec::new();
    add_key_buttons(content, NativeParent::Window(window), &mut found);
    found
}

fn add_key_buttons(content: &WinUiContent, parent: NativeParent, found: &mut Vec<KeyButton>) {
    let ids = content.order.borrow().get(&parent).cloned();
    for id in ids.into_iter().flatten() {
        let Some(w) = content.widget(id).filter(|w| !w.hidden.get()) else {
            continue;
        };
        let clicks = !modals::is_behind(content, &w)
            && match w.control.keys() {
                Some(keys) => keys.click,
                None => w.kind == WidgetKind::Button && w.enabled.get(),
            };
        if clicks {
            found.push(KeyButton {
                id,
                equivalent: w.equivalent.get(),
                role: w.role.get(),
                unseen: w.kind == WidgetKind::Surface && w.unseen.get(),
            });
        }
        add_key_buttons(content, NativeParent::SurfaceContent(id), found);
        add_key_buttons(content, NativeParent::ScrollContent(id), found);
        let cells = w.control.as_table().map(|table| table.cells_in_view());
        for cell in cells.into_iter().flatten() {
            add_key_buttons(content, NativeParent::TableCell(cell), found);
        }
    }
}

/// Where the place that `parent` counts from is in `around`, which it is of.
pub(super) fn inside_at(around: &Widget, parent: NativeParent) -> (f32, f32) {
    match (parent, around.control.as_table()) {
        (NativeParent::TableCell(key), Some(table)) => table.cell_origin(key),
        _ => (0.0, -around.scrolled()),
    }
}

/// The cell of a table that `widget` is in, however deep: the innermost.
pub(super) fn cell_around(content: &WinUiContent, widget: &Widget) -> Option<CellKey> {
    let around = around(content, widget).map(|around| around.parent);
    let mut parents = std::iter::once(widget.parent).chain(around);
    parents.find_map(|parent| match parent {
        NativeParent::TableCell(key) => Some(key),
        _ => None,
    })
}

/// Where `widget` is in its window, by the frames the core gave and how far
/// what it is in is scrolled.
pub(super) fn in_window(content: &WinUiContent, widget: &Widget) -> Rect {
    let mut frame = widget.frame.get();
    let mut parent = widget.parent;
    for around in around(content, widget) {
        let (at, inside) = (around.frame.get(), inside_at(&around, parent));
        frame.x += at.x + inside.0;
        frame.y += at.y + inside.1;
        parent = around.parent;
    }
    frame
}

/// Where widget `id` is on the screen, by the frames the core gave.
pub(super) fn bounds(content: &WinUiContent, id: WidgetId) -> Option<Bounds> {
    let widget = content.widget(id)?;
    let window = content.window(widget.window)?;
    let place = window.placed.get()?;
    let frame = in_window(content, &widget);
    let mut origin = POINT {
        x: place.rect.left,
        y: place.rect.top,
    };
    // SAFETY: a live window of this thread; `origin` is ours.
    unsafe {
        let _ = ClientToScreen(window.hwnd, &mut origin);
    }
    let pixels = |points: f32| (points * place.dpi as f32 / 96.0).round() as i32;
    Some(Bounds {
        window: widget.window,
        rect: RECT {
            left: origin.x + pixels(frame.x),
            top: origin.y + pixels(frame.y),
            right: origin.x + pixels(frame.x + frame.width),
            bottom: origin.y + pixels(frame.y + frame.height),
        },
        shows: is_shown(content, &widget) && !modals::is_behind(content, &widget),
    })
}
