//! The widgets: one WinUI control for each.

use std::rc::Rc;

use aluminium_core::protocol::{
    ColorValue, Event, NativeParent, Prop, Rect, TextAlign, TextEdit, WidgetId, WidgetKind,
    WindowId as CoreWindow,
};
use windows_core::{EventRevoker, Interface};

use super::app::Session;
use super::table::Table;
use super::{boxed, Result};
use crate::bindings::*;
use crate::handler;
use crate::kinds::{
    checkbox, image, progress_bar, radio_group, select, slider, switch, Control, Own, Tell,
};

pub(crate) struct Widget {
    // Before the element they listen to.
    _events: Vec<EventRevoker>,
    pub(crate) window: CoreWindow,
    parent: NativeParent,
    pub(crate) kind: Kind,
    pub(crate) element: UIElement,
}

pub(crate) enum Kind {
    Label(TextBlock),
    Button(Button),
    TextInput {
        field: TextBox,
        /// The text both sides know: `TextChanged` comes later than the
        /// change, also for a change of ours.
        known: String,
        composing: bool,
        /// The composition is over, and its text not yet reported.
        ended: bool,
        /// The text before the composition.
        before: String,
        /// The core wrote while the user composed.
        discarded: bool,
    },
    /// One with a file of its own.
    Own(WidgetKind, Rc<dyn Control>),
    Table(Box<Table>),
    /// A container. The proof draws nothing of its own.
    Surface(Canvas),
}

fn children(session: &Session, parent: NativeParent) -> Result<Option<UIElementCollection>> {
    let canvas = match parent {
        NativeParent::Window(id) => {
            let windows = session.windows.borrow();
            windows.get(&id.0).map(|w| w.canvas.clone())
        }
        NativeParent::SurfaceContent(id) => match session.widgets.borrow().get(&id.0) {
            Some(Widget {
                kind: Kind::Surface(canvas),
                ..
            }) => Some(canvas.clone()),
            _ => None,
        },
        _ => None,
    };
    canvas.map(|c| c.cast::<IPanel>()?.Children()).transpose()
}

/// Whether the widget can have the keyboard focus now.
pub(crate) fn takes_focus(session: &Session, id: WidgetId) -> bool {
    let widgets = session.widgets.borrow();
    let mut next = Some(id);
    while let Some(widget) = next.and_then(|id| widgets.get(&id.0)) {
        let shown = widget
            .element
            .cast::<IUIElement>()
            .and_then(|e| e.Visibility())
            .is_ok_and(|v| v == Visibility::Visible);
        let enabled = widget
            .element
            .cast::<IControl>()
            .map_or(true, |c| c.IsEnabled().unwrap_or(false));
        if !shown || !enabled {
            return false;
        }
        next = match widget.parent {
            NativeParent::SurfaceContent(id) => Some(id),
            _ => return true,
        };
    }
    false
}

/// Put `element` before `before`, or last.
fn insert(
    session: &Session,
    list: &UIElementCollection,
    element: &UIElement,
    before: Option<WidgetId>,
) -> Result<()> {
    let widgets = session.widgets.borrow();
    if let Some(next) = before.and_then(|id| widgets.get(&id.0)) {
        let mut at = 0;
        if list.IndexOf(&next.element, &mut at)? {
            return list.InsertAt(at, element);
        }
    }
    list.Append(element)
}

pub(crate) fn create(
    session: &Rc<Session>,
    id: WidgetId,
    kind: WidgetKind,
    parent: NativeParent,
    props: Vec<Prop>,
    before: Option<WidgetId>,
    missing: &mut Vec<String>,
) -> Result<()> {
    let window = match parent {
        NativeParent::Window(window) => Some(window),
        NativeParent::SurfaceContent(id) => session.widgets.borrow().get(&id.0).map(|w| w.window),
        _ => None,
    };
    let Some(window) = window else {
        missing.push(format!("{kind:?} in {parent:?}"));
        return Ok(());
    };
    let mut events = Vec::new();
    let tell = || -> Tell {
        let me = Rc::downgrade(session);
        Tell::new(move |event| {
            if let Some(me) = me.upgrade() {
                me.emit(event);
            }
        })
    };
    let of = kind;
    let own = |events: &mut Vec<EventRevoker>, made: Own| -> Result<(Kind, UIElement)> {
        events.extend(made.0);
        let element = made.1.element()?;
        Ok((Kind::Own(of, made.1), element))
    };
    let (kind, element): (Kind, UIElement) = match kind {
        WidgetKind::Checkbox => own(&mut events, checkbox::make(id, tell())?.into())?,
        WidgetKind::Switch => own(&mut events, switch::make(id, tell())?.into())?,
        WidgetKind::RadioGroup => own(&mut events, radio_group::make(id, tell())?.into())?,
        WidgetKind::Slider => own(&mut events, slider::make(id, tell())?.into())?,
        WidgetKind::Select => own(&mut events, select::make(id, tell())?.into())?,
        WidgetKind::Image => own(&mut events, image::make()?.into())?,
        WidgetKind::ProgressBar => own(&mut events, progress_bar::make(&tell())?.into())?,
        WidgetKind::Label => {
            let label = TextBlock::new()?;
            label.SetFontSize(f64::from(super::text::BODY))?;
            let element = label.cast()?;
            (Kind::Label(label), element)
        }
        WidgetKind::Button => {
            let button = Button::new()?;
            let me = Rc::downgrade(session);
            events.push(button.cast::<IButtonBase>()?.Click(handler!(move || {
                if let Some(me) = me.upgrade() {
                    me.emit(Event::Clicked { id });
                }
            }))?);
            let element = button.cast()?;
            (Kind::Button(button), element)
        }
        WidgetKind::TextInput => {
            let field = TextBox::new()?;
            let me = Rc::downgrade(session);
            events.push(field.TextChanged(handler!(move || {
                if let Some(me) = me.upgrade() {
                    text_changed(&me, id);
                }
            }))?);
            for composing in [true, false] {
                let me = Rc::downgrade(session);
                let set = move || {
                    if let Some(me) = me.upgrade() {
                        composition(&me, id, composing);
                    }
                };
                let field = field.cast::<ITextBox>()?;
                events.push(if composing {
                    field.TextCompositionStarted(handler!(move || set()))?
                } else {
                    field.TextCompositionEnded(handler!(move || set()))?
                });
            }
            let me = Rc::downgrade(session);
            events.push(field.cast::<IUIElement>()?.KeyDown(handler!(
                move |args: KeyRoutedEventArgs| {
                    let enter = args.Key() == Ok(VirtualKey::Enter);
                    if let (true, Some(me)) = (enter, me.upgrade()) {
                        me.emit(Event::Submitted { id });
                    }
                }
            ))?);
            let element = field.cast()?;
            (
                Kind::TextInput {
                    field,
                    known: String::new(),
                    composing: false,
                    ended: false,
                    before: String::new(),
                    discarded: false,
                },
                element,
            )
        }
        WidgetKind::Table => {
            let (table, element) = Table::new(session, id, &mut events)?;
            (Kind::Table(Box::new(table)), element)
        }
        WidgetKind::Surface => {
            let canvas = Canvas::new()?;
            let element = canvas.cast()?;
            (Kind::Surface(canvas), element)
        }
        other => {
            missing.push(format!("WidgetKind::{other:?}"));
            return Ok(());
        }
    };
    // The loop looks where the focus is, once it is done moving.
    if !matches!(kind, Kind::Surface(_)) {
        let ui = element.cast::<IUIElement>()?;
        let me = Rc::downgrade(session);
        events.push(ui.GotFocus(handler!(move || {
            if let Some(me) = me.upgrade() {
                me.later();
            }
        }))?);
        let me = Rc::downgrade(session);
        events.push(ui.LostFocus(handler!(move || {
            if let Some(me) = me.upgrade() {
                me.later();
            }
        }))?);
    }
    if let Some(list) = children(session, parent)? {
        insert(session, &list, &element, before)?;
    }
    session.widgets.borrow_mut().insert(
        id.0,
        Widget {
            _events: events,
            window,
            parent,
            kind,
            element,
        },
    );
    for prop in props {
        set_prop(session, id, prop, missing)?;
    }
    Ok(())
}

/// The field's text, or nothing while it has half a character: a key press
/// may bring only one of the two units of an emoji.
fn whole_text(field: &TextBox) -> Result<Option<String>> {
    let field = field.cast::<ITextBox>()?;
    // The bindings' own call puts a U+FFFD in the half's place.
    // SAFETY: the call as the bindings make it.
    let text: windows_core::HSTRING = unsafe {
        let mut text = std::mem::zeroed();
        (Interface::vtable(&field).Text)(field.as_raw(), &mut text)
            .map(|| std::mem::transmute(text))
    }?;
    Ok(String::from_utf16(&text).ok())
}

fn text_changed(session: &Rc<Session>, id: WidgetId) {
    let edit = match session.widgets.borrow_mut().get_mut(&id.0) {
        Some(Widget {
            kind:
                Kind::TextInput {
                    field,
                    known,
                    composing,
                    ended: false,
                    ..
                },
            ..
        }) => match whole_text(field).inspect(|text| {
            super::app::note(|| format!("TextChanged at {}: {text:?}", super::app::tick()));
        }) {
            Ok(Some(text)) if text != *known => {
                known.clone_from(&text);
                Some(TextEdit::new(id, text).composing(*composing))
            }
            _ => None,
        },
        _ => None,
    };
    if let Some(edit) = edit {
        session.emit(Event::TextEdited(edit));
    }
}

fn composition(session: &Rc<Session>, id: WidgetId, on: bool) {
    if on {
        // One composition may begin where the last one ends.
        settle(session, Some(id));
    }
    if let Some(Widget {
        kind:
            Kind::TextInput {
                known,
                composing,
                ended,
                before,
                ..
            },
        ..
    }) = session.widgets.borrow_mut().get_mut(&id.0)
    {
        if on {
            *composing = true;
            before.clone_from(known);
        } else {
            *ended = true;
            session.later();
        }
    }
}

/// Report the compositions that ended. When XAML says so the field still has
/// the composed text, also for one that was cancelled: the loop looks again.
pub(crate) fn settle(session: &Rc<Session>, only: Option<WidgetId>) {
    let mut edits = Vec::new();
    for (id, widget) in session.widgets.borrow_mut().iter_mut() {
        let Kind::TextInput {
            field,
            known,
            composing,
            ended,
            before,
            discarded,
        } = &mut widget.kind
        else {
            continue;
        };
        if !*ended || only.is_some_and(|o| o.0 != *id) {
            continue;
        }
        (*ended, *composing) = (false, false);
        if let Ok(Some(text)) = whole_text(field) {
            known.clone_from(&text);
        }
        // XAML does not tell a cancel from a commit of the same text.
        edits.push(
            TextEdit::new(WidgetId(*id), known.clone())
                .discarded_text(std::mem::take(discarded))
                .cancelled(known == before),
        );
    }
    for edit in edits {
        session.emit(Event::TextEdited(edit));
    }
}

pub(crate) fn set_prop(
    session: &Rc<Session>,
    id: WidgetId,
    prop: Prop,
    missing: &mut Vec<String>,
) -> Result<()> {
    let mut widgets = session.widgets.borrow_mut();
    let Some(widget) = widgets.get_mut(&id.0) else {
        return Ok(());
    };
    let object = widget.element.cast::<DependencyObject>()?;
    // What every control has.
    match &prop {
        Prop::Enabled(on) => {
            if let Ok(control) = widget.element.cast::<IControl>() {
                control.SetIsEnabled(*on)?;
            }
            return Ok(());
        }
        Prop::Hidden(hidden) => {
            return widget
                .element
                .cast::<IUIElement>()?
                .SetVisibility(if *hidden {
                    Visibility::Collapsed
                } else {
                    Visibility::Visible
                });
        }
        Prop::AccessibilityLabel(text) => return AutomationProperties::SetName(&object, text),
        Prop::AccessibilityHelp(text) => return AutomationProperties::SetHelpText(&object, text),
        Prop::AccessibilityIdentifier(text) => {
            return AutomationProperties::SetAutomationId(&object, text)
        }
        _ => {}
    }
    // The kinds with a file of their own. XAML raises events from inside a
    // setter: no borrow across it.
    if let Kind::Own(of, kind) = &widget.kind {
        let (of, kind) = (*of, kind.clone());
        drop(widgets);
        if let Some(prop) = kind.set(prop)? {
            missing.push(format!("{prop:?} of {of:?}"));
        }
        return Ok(());
    }
    set_own(session, id, widgets, prop, missing)
}

/// A prop of a kind that is still in this file.
fn set_own(
    session: &Rc<Session>,
    id: WidgetId,
    mut widgets: std::cell::RefMut<'_, std::collections::HashMap<u64, Widget>>,
    prop: Prop,
    missing: &mut Vec<String>,
) -> Result<()> {
    let Some(widget) = widgets.get_mut(&id.0) else {
        return Ok(());
    };
    match (&mut widget.kind, prop) {
        (Kind::Label(label), prop) => match prop {
            Prop::Text(text) => label.SetText(&text)?,
            Prop::FontSize(size) => label.SetFontSize(f64::from(size))?,
            Prop::Bold(bold) => label.SetFontWeight(FontWeight {
                weight: if bold { 700 } else { 400 },
            })?,
            Prop::FontWeight(weight) => label.SetFontWeight(FontWeight { weight: weight.0 })?,
            Prop::Wrap(wrap) => label.SetTextWrapping(if wrap {
                TextWrapping::Wrap
            } else {
                TextWrapping::NoWrap
            })?,
            Prop::Align(align) => label.SetTextAlignment(match align {
                TextAlign::Center => TextAlignment::Center,
                TextAlign::End => TextAlignment::Right,
                _ => TextAlignment::Left,
            })?,
            // The control's own colour, in every theme.
            Prop::TextColor(None) => {}
            other => refuse("a label", &other, missing),
        },
        (Kind::Button(button), Prop::Text(text)) => {
            button
                .cast::<IContentControl>()?
                .SetContent(&boxed(&text))?;
        }
        (
            Kind::TextInput {
                field,
                known,
                composing,
                discarded,
                ..
            },
            prop,
        ) => match prop {
            Prop::Text(_) if *composing => *discarded = true,
            Prop::Text(text) => {
                // A key XAML has not told about yet: the core learns of it
                // before its own text takes its place.
                if let Ok(Some(newer)) = whole_text(field) {
                    if newer != *known {
                        known.clone_from(&newer);
                        session.emit(Event::TextEdited(TextEdit::new(id, newer)));
                    }
                }
                if *known != text {
                    known.clone_from(&text);
                    let field = field.clone();
                    drop(widgets);
                    let caret = field.SelectionStart()?;
                    field.SetText(&text)?;
                    field.Select(caret.min(text.encode_utf16().count() as i32), 0)?;
                }
            }
            Prop::Placeholder(text) => field.SetPlaceholderText(&text)?,
            other => refuse("a text field", &other, missing),
        },
        (Kind::Table(table), prop) => table.set_prop(prop, missing)?,
        (Kind::Surface(_), other) => {
            let clear = |c: &ColorValue| matches!(c, ColorValue::Rgba(c) if c.a == 0);
            let unseen = match &other {
                Prop::Background(color) => clear(color),
                // Nothing without a width.
                Prop::BorderColor(_) | Prop::CornerRadius(_) | Prop::CornerRadii(_) => true,
                Prop::BorderWidth(width) => *width == 0.0,
                Prop::Gradient(None) | Prop::Shadow(None) | Prop::Material(None) => true,
                Prop::Opacity(opacity) => *opacity == 1.0,
                _ => false,
            };
            if !unseen {
                refuse("a surface", &other, missing);
            }
        }
        (Kind::Button(_), other) => refuse("a button", &other, missing),
        // Set above.
        (Kind::Own(..), _) => {}
    }
    Ok(())
}

pub(crate) fn refuse(of: &str, prop: &Prop, missing: &mut Vec<String>) {
    missing.push(format!("{prop:?} of {of}"));
}

pub(crate) fn set_frame(session: &Session, id: WidgetId, frame: Rect) -> Result<()> {
    let element = session
        .widgets
        .borrow()
        .get(&id.0)
        .map(|w| w.element.clone());
    let Some(element) = element else {
        return Ok(());
    };
    Canvas::SetLeft(&element, f64::from(frame.x))?;
    Canvas::SetTop(&element, f64::from(frame.y))?;
    let sized = element.cast::<IFrameworkElement>()?;
    sized.SetWidth(f64::from(frame.width.max(0.0)))?;
    sized.SetHeight(f64::from(frame.height.max(0.0)))
}

pub(crate) fn destroy(session: &Session, id: WidgetId) -> Result<()> {
    let widget = session.widgets.borrow_mut().remove(&id.0);
    let Some(widget) = widget else { return Ok(()) };
    // No report for a widget that is gone.
    if session.reported.get() == Some(id) {
        session.reported.set(None);
    }
    let within: Vec<u64> = {
        let widgets = session.widgets.borrow();
        let inside = |w: &Widget| matches!(w.parent, NativeParent::SurfaceContent(p) if p == id);
        let found = widgets.iter().filter(|(_, w)| inside(w));
        found.map(|(id, _)| *id).collect()
    };
    for id in within {
        destroy(session, WidgetId(id))?;
    }
    if let Some(list) = children(session, widget.parent)? {
        let mut at = 0;
        if list.IndexOf(&widget.element, &mut at)? {
            list.RemoveAt(at)?;
        }
    }
    Ok(())
}

pub(crate) fn reorder(session: &Session, id: WidgetId, before: Option<WidgetId>) -> Result<()> {
    let found = session
        .widgets
        .borrow()
        .get(&id.0)
        .map(|w| (w.element.clone(), w.parent));
    let Some((element, parent)) = found else {
        return Ok(());
    };
    let Some(list) = children(session, parent)? else {
        return Ok(());
    };
    let mut at = 0;
    if !list.IndexOf(&element, &mut at)? {
        return Ok(());
    }
    // Its place counts without the control itself.
    let last = list.Size()?.saturating_sub(1);
    let next = before.and_then(|id| {
        let widgets = session.widgets.borrow();
        let mut next = 0;
        let found = list.IndexOf(&widgets.get(&id.0)?.element, &mut next);
        found.is_ok_and(|f| f).then_some(next)
    });
    let to = next.map_or(last, |next| if at < next { next - 1 } else { next });
    if to == at {
        return Ok(());
    }
    // Out and in again would take the focus from it.
    list.cast::<IUIElementCollection>()?.Move(at, to)
}
