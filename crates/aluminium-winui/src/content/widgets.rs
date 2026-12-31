//! The widgets: which there are, in what order, and what every kind has (its
//! place, whether it shows and is enabled, its names, its keys). What only one
//! kind has is in its own file (`crate::kinds`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aluminium_core::protocol::{
    ButtonRole, Key, Modifiers, Mutation, NativeParent, Prop, Rect, Shortcut, WidgetId, WidgetKind,
    WindowId,
};
use aluminium_windows::line::{Bounds, Focused, KeyButton, Shell};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows_core::{EventRevoker, Interface};

use super::WinUiContent;
use crate::bindings::{
    AccessibilityView, AutomationProperties, Canvas, DependencyObject, FocusState, IControl,
    IFrameworkElement, IUIElement, IUIElementCollection, ToolTipService, UIElement,
    UIElementCollection, Visibility,
};
use crate::handler;
use crate::kinds::{self, Control, Own, Tell};
use crate::xaml::{boxed, Result};

pub(super) struct Widget {
    // Before the element they listen to.
    _events: Vec<EventRevoker>,
    /// Until it is loaded, for a focus that waits for that.
    loaded: RefCell<Option<EventRevoker>>,
    pub(super) kind: WidgetKind,
    pub(super) window: WindowId,
    parent: NativeParent,
    pub(super) control: Rc<dyn Control>,
    element: UIElement,
    /// In its parent, as the core gave it.
    frame: Cell<Rect>,
    hidden: Cell<bool>,
    enabled: Cell<bool>,
    role: Cell<ButtonRole>,
    equivalent: Cell<Option<Shortcut>>,
}

impl Widget {
    pub(super) fn focus(&self, shell: &Shell) -> Result<Focused> {
        // XAML shows the focus visual when the keyboard was used last.
        let moved = self
            .element
            .cast::<IUIElement>()?
            .Focus(FocusState::Programmatic)?;
        let element = self.element.cast::<IFrameworkElement>()?;
        if moved || element.IsLoaded()? {
            return Ok(Focused::Moved);
        }
        let turn = shell.clone();
        let loaded = element.Loaded(handler!(move || turn.later()))?;
        self.loaded.replace(Some(loaded));
        Ok(Focused::NotNow)
    }
}

/// Apply `mutation`, one about a widget.
pub(super) fn apply(content: &WinUiContent, mutation: Mutation) -> Result<()> {
    match mutation {
        Mutation::Create {
            id,
            kind,
            parent,
            props,
            before,
        } => create(content, id, kind, parent, props, before),
        Mutation::SetProp { id, prop } => match changed(content, id) {
            Some(widget) => set_prop(content, &widget, prop),
            None => Ok(()),
        },
        Mutation::SetFrame { id, frame } => match changed(content, id) {
            Some(widget) => set_frame(&widget, frame),
            None => Ok(()),
        },
        Mutation::Reorder { id, before } => match changed(content, id) {
            Some(widget) => reorder(content, id, &widget, before),
            None => Ok(()),
        },
        Mutation::Destroy { id } => destroy(content, id),
        other => {
            let text = format!("{other:?}");
            let name = text.split([' ', '{', '(']).next().unwrap_or_default();
            missing(content, format!("Mutation::{name}"));
            Ok(())
        }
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
fn children(content: &WinUiContent, parent: NativeParent) -> Result<Option<UIElementCollection>> {
    match parent {
        NativeParent::Window(id) => content.window(id).map(|w| w.children()).transpose(),
        _ => Ok(None),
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
    let (NativeParent::Window(window), Some(list)) = (parent, children(content, parent)?) else {
        missing(content, format!("{kind:?} in {parent:?}"));
        return Ok(());
    };
    let shell = content.shell.clone();
    let me = content.me.clone();
    let tell = Tell::with(
        move |event| shell.emit(event),
        move || {
            let window = me.upgrade().and_then(|content| content.window(window));
            window.is_some_and(|window| window.is_usable())
        },
    );
    let Some(Own(events, control)) = kinds::make(kind, id, tell)? else {
        missing(content, format!("WidgetKind::{kind:?}"));
        return Ok(());
    };
    let element = control.element()?;
    let widget = Rc::new(Widget {
        _events: events,
        loaded: RefCell::new(None),
        kind,
        window,
        parent,
        control,
        element,
        frame: Cell::new(Rect::default()),
        hidden: Cell::new(false),
        enabled: Cell::new(true),
        role: Cell::new(ButtonRole::Normal),
        equivalent: Cell::new(None),
    });
    let key = widget.element.as_raw() as usize;
    content.elements.borrow_mut().insert(key, id);
    content.widgets.borrow_mut().insert(id.0, widget.clone());
    touch(content, window);
    // Before it is in the tree: a control takes its template there, with what
    // it has been told by then.
    for prop in props {
        set_prop(content, &widget, prop)?;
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
        true => list.Append(&widget.element),
        false => list.InsertAt(at as u32, &widget.element),
    }
}

fn set_prop(content: &WinUiContent, widget: &Widget, prop: Prop) -> Result<()> {
    let object = || widget.element.cast::<DependencyObject>();
    match prop {
        Prop::Enabled(on) => {
            widget.enabled.set(on);
            // What is no control has no such state: a label.
            if let Ok(control) = widget.element.cast::<IControl>() {
                control.SetIsEnabled(on)?;
            }
        }
        Prop::Hidden(hidden) => {
            widget.hidden.set(hidden);
            if hidden {
                widget.control.cancel(true);
            }
            let shown = match hidden {
                true => Visibility::Collapsed,
                false => Visibility::Visible,
            };
            widget.element.cast::<IUIElement>()?.SetVisibility(shown)?;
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
            let view = match hidden {
                true => AccessibilityView::Raw,
                false => AccessibilityView::Content,
            };
            AutomationProperties::SetAccessibilityView(&object()?, view)?
        }
        Prop::AccessibilityRequired(on) => {
            AutomationProperties::SetIsRequiredForForm(&object()?, on)?
        }
        Prop::Tooltip(text) => match text.is_empty() {
            true => ToolTipService::SetToolTip(&object()?, None)?,
            false => ToolTipService::SetToolTip(&object()?, &boxed(&text))?,
        },
        Prop::KeyEquivalent(shortcut) => widget.equivalent.set(Some(shortcut)),
        prop => {
            if let Prop::ButtonRole(role) = prop {
                widget.role.set(role);
            }
            if let Some(prop) = widget.control.set(prop)? {
                missing(content, format!("{prop:?} of {:?}", widget.kind));
            }
        }
    }
    Ok(())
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
    widget.control.cancel(true);
    let key = widget.element.as_raw() as usize;
    content.elements.borrow_mut().remove(&key);
    let at = {
        let mut order = content.order.borrow_mut();
        let siblings = order.entry(widget.parent).or_default();
        let at = siblings.iter().position(|s| *s == id);
        at.map(|at| siblings.remove(at));
        at
    };
    content.shell.gone(id);
    match (at, children(content, widget.parent)?) {
        (Some(at), Some(list)) => list.RemoveAt(at as u32),
        _ => Ok(()),
    }
}

/// Whether widget `id` can have the focus: there, shown, enabled, and of a
/// kind that takes it.
pub(super) fn can_focus(content: &WinUiContent, id: WidgetId) -> bool {
    content.widget(id).is_some_and(|widget| {
        let takes = !matches!(
            widget.kind,
            WidgetKind::Label | WidgetKind::Image | WidgetKind::ProgressBar
        );
        takes && widget.enabled.get() && !widget.hidden.get()
    })
}

/// Whether it may have the keyboard: what the core can focus, and a label
/// whose text the user selects and copies. XAML lets no other label have it.
/// The core hears nothing of that, as on macOS.
pub(super) fn can_hold_focus(content: &WinUiContent, id: WidgetId) -> bool {
    let label = |widget: Rc<Widget>| widget.kind == WidgetKind::Label && !widget.hidden.get();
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

/// The buttons of `window` that a key can click, in document order.
pub(super) fn key_buttons(content: &WinUiContent, window: WindowId) -> Vec<KeyButton> {
    let order = content.order.borrow();
    let widgets = content.widgets.borrow();
    let ids = order.get(&NativeParent::Window(window));
    ids.into_iter()
        .flatten()
        .filter_map(|id| Some((*id, widgets.get(&id.0)?)))
        .filter(|(_, w)| w.kind == WidgetKind::Button && w.enabled.get() && !w.hidden.get())
        .map(|(id, w)| KeyButton {
            id,
            equivalent: w.equivalent.get(),
            role: w.role.get(),
        })
        .collect()
}

/// Where widget `id` is on the screen, by the frames the core gave.
pub(super) fn bounds(content: &WinUiContent, id: WidgetId) -> Option<Bounds> {
    let widget = content.widget(id)?;
    let window = content.window(widget.window)?;
    let place = window.placed.get()?;
    let frame = widget.frame.get();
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
        shows: !widget.hidden.get(),
    })
}
