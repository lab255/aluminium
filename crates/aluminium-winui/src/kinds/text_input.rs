//! `TextInput` and `TextArea`: WinUI's `TextBox`, with one line or with more.
//!
//! XAML tells of a change at once (`TextChanging`), so each edit is told in its
//! place among what else the user does.
//!
//! **Whose text counts.** The core may write a text before it has heard of what
//! the user typed. While an edit is queued the shell keeps the write from the
//! field (`UntoldValues`). What comes while an input method composes, or while
//! the field has half a character, is held here, never applied, and the last
//! edit says so when its turn has come (`discarded_text`): the core then says
//! what the field is to show.
//!
//! In a `TextArea` Return is a letter, Tab may be one, and the text comes and goes
//! with the ends of lines that each side has (`lines.rs`).

use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{
    Event, Key, Modifiers, Prop, ScrollBars, TextEdit, TextTabKey, TextTabPress, WidgetId,
};
use aluminium_windows::line::Edit;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows_core::{EventRevoker, Interface};

use super::{lines, middle, Across, Control, Made, Read, Tell};
use crate::bindings::*;
use crate::handler;
use crate::xaml::{usable, Result};

pub struct TextInput {
    id: WidgetId,
    field: TextBox,
    tell: Tell,
    /// The text of the last edit queued, or written by the core.
    known: RefCell<String>,
    /// The text the core has: of the last edit that it heard of, or its own.
    told: RefCell<String>,
    /// The core has heard of a draft, and not of its end.
    drafted: Cell<bool>,
    /// A draft was not told, as a dialog came: nor is the end then.
    untold: Cell<bool>,
    /// The edits whose turn has not come, as they are in the queue.
    turns: RefCell<VecDeque<Turn>>,
    /// The core wrote during a composition, or with half a character typed.
    held: Cell<bool>,
    /// An input method composes; whether its last draft is empty.
    composing: Cell<Option<bool>>,
    /// The text before the composition, and without what was selected then,
    /// whose place the draft takes.
    before: RefCell<[String; 3]>,
    /// The core's text is being put in.
    writing: Cell<bool>,
    /// The box is the core's.
    in_chrome: Cell<bool>,
    area: Option<Area>,
}

/// What a field with more than one line has besides.
#[derive(Default)]
struct Area {
    tab_key: Cell<TextTabKey>,
    /// As the app asked for them.
    bars: Cell<ScrollBars>,
}

/// An edit in the queue.
enum Turn {
    Edit,
    /// The end of a composition. It has its place, and its text later: XAML
    /// says that it is over with the last draft in the field still, also when
    /// it was cancelled.
    End(End),
}

struct End {
    /// The last draft was empty.
    emptied: bool,
    before: [String; 3],
    /// The text as XAML said that it is over.
    draft: String,
    /// The text after it, and whether it was cancelled, once that is known.
    text: Option<(String, bool)>,
}

impl End {
    /// Whether the input method took its draft away, if `text` is there after
    /// it: that is the text from before without what had been selected, as the
    /// draft had its place. With that again the user has chosen the same text,
    /// which is no cancellation.
    fn is_cancelled_by(&self, text: &str) -> bool {
        let [all, without, line] = &self.before;
        (text == without || text == line) && (text != all || all == without)
    }

    /// The text that it has is the one it ended with.
    fn close(&mut self) -> String {
        self.is(self.draft.clone(), self.emptied)
    }

    fn is(&mut self, text: String, cancelled: bool) -> String {
        self.text = Some((text.clone(), cancelled));
        text
    }
}

pub fn make(id: WidgetId, tell: Tell) -> Result<Made<TextInput>> {
    let mut made = make_with(id, tell.clone(), None)?;
    let shown = shown_by_us(&made.kind.field, tell)?;
    made.events.push(shown);
    Ok(made)
}

/// A field asks to be seen when it has the focus or is typed in, and for some
/// points around its caret too, which scrolls further than needed. So the
/// content shows it, by the core's rule, and XAML's scroll views do nothing.
pub(super) fn shown_by_us(field: &impl Interface, tell: Tell) -> Result<EventRevoker> {
    let to = field.cast::<IUIElement>()?;
    let to = to.cast::<DependencyObject>()?.downgrade()?;
    (field.cast::<IUIElement>()?).BringIntoViewRequested(handler!(
        move |args: BringIntoViewRequestedEventArgs| {
            let _ = args.SetHandled(true);
            let part = to.upgrade().and_then(|field| asked_for(args, &field).ok());
            tell.show(part.unwrap_or_default());
        }
    ))
}

/// The part of `field` that XAML wishes to see: about the caret, or all of it.
fn asked_for(args: &BringIntoViewRequestedEventArgs, field: &DependencyObject) -> Result<Across> {
    let (of, part) = (args.TargetElement()?, args.TargetRect()?);
    let way = of.cast::<IUIElement>()?;
    let way = way.TransformToVisual(&field.cast::<UIElement>()?)?;
    let at = way.cast::<IGeneralTransform>()?.TransformPoint(Point {
        x: part.x,
        y: part.y,
    })?;
    Ok((at.x, part.width))
}

/// A `TextArea`.
pub fn make_area(id: WidgetId, tell: Tell) -> Result<Made<TextInput>> {
    let made = make_with(id, tell, Some(Area::default()))?;
    let field = &made.kind.field;
    let text = field.cast::<ITextBox>()?;
    text.SetAcceptsReturn(true)?;
    text.SetTextWrapping(TextWrapping::Wrap)?;
    // WinUI has none in a field unless it is asked to.
    ScrollViewer::SetVerticalScrollBarVisibility(field, ScrollBarVisibility::Auto)?;
    Ok(made)
}

fn make_with(id: WidgetId, tell: Tell, area: Option<Area>) -> Result<Made<TextInput>> {
    let me: Rc<OnceCell<Weak<TextInput>>> = Rc::default();
    let its = me.clone();
    let field = usable::text_box(tell.says(), move || {
        if let Some(kind) = its.get().and_then(Weak::upgrade) {
            kind.close_end();
        }
    })?;
    let kind = Rc::new(TextInput {
        id,
        field,
        tell,
        known: RefCell::default(),
        told: RefCell::default(),
        drafted: Cell::new(false),
        untold: Cell::new(false),
        turns: RefCell::default(),
        held: Cell::new(false),
        composing: Cell::new(None),
        before: RefCell::default(),
        writing: Cell::new(false),
        in_chrome: Cell::new(false),
        area,
    });
    let _ = me.set(Rc::downgrade(&kind));
    let events = kind.listen()?;
    Ok(Made { events, kind })
}

impl Control for TextInput {
    fn element(&self) -> Result<UIElement> {
        self.field.cast()
    }

    fn in_chrome(&self) -> Result<()> {
        self.in_chrome.set(true);
        strip(&self.field.cast()?)
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        match prop {
            Prop::Text(text) => self.write(&text)?,
            Prop::TextTabKey(key) if self.area.is_some() => {
                (self.area.iter()).for_each(|area| area.tab_key.set(key));
            }
            // The bar over the text is the only one: `Classic` is `Auto` then,
            // as the capabilities say, and a change to `Overlay` or back shows
            // what was there.
            Prop::ScrollBars(bars) if self.area.is_some() => {
                (self.area.iter()).for_each(|area| area.bars.set(bars.known()));
            }
            Prop::Placeholder(text) => {
                (self.field.cast::<ITextBox>()?).SetPlaceholderText(&text)?;
            }
            Prop::FontSize(size) => self.field.cast::<IControl>()?.SetFontSize(size.into())?,
            // In the core's box it has none of its own, whatever comes later.
            Prop::Borderless(_) if self.in_chrome.get() => {}
            Prop::Borderless(plain) => dress(&self.field.cast()?, plain)?,
            // WinUI has one size, and the docs say so.
            Prop::ControlSize(_) => {}
            other => return Ok(Some(other)),
        }
        Ok(None)
    }

    fn read(&self) -> Result<Read> {
        Ok(Read {
            text: Some(self.lines(&self.field.cast::<ITextBox>()?.Text()?).into()),
            scroll_bars: self.area.as_ref().map(|area| area.bars.get()),
            ..Read::default()
        })
    }

    /// Of a composition that the core has heard of it is told also behind a
    /// dialog, as it waits for the end. Of another it hears nothing. Nobody can
    /// put a draft back, so that is for the end's turn.
    fn telling(&self, edit: TextEdit, late: bool) -> Option<TextEdit> {
        let is_end = matches!(self.turns.borrow().front(), Some(Turn::End(_)));
        if is_end {
            // XAML tells of some changes only with the next layout.
            if let Some(now) = self.text() {
                self.settle_end(&now);
            }
            self.close_end();
        }
        let turn = self.turns.borrow_mut().pop_front();
        // The end may come of the dialog, and so after it.
        let late = late || is_end && self.untold.get();
        let edit = match turn {
            Some(Turn::End(End {
                text: Some((text, cancelled)),
                ..
            })) => TextEdit::new(self.id, text).cancelled(cancelled),
            _ => edit,
        };
        let last = !self.is_busy();
        self.untold.set(late && edit.composing);
        if late && !self.drafted.get() {
            if last {
                self.held.set(false);
                // It stays as it is if XAML refuses.
                let _ = self.put_back();
            }
            return None;
        }
        self.drafted.set(edit.composing);
        self.told.replace(edit.text.clone());
        let held = last && self.held.take();
        Some(edit.discarded_text(held))
    }

    fn put_back(&self) -> Result<()> {
        let told = self.told.borrow().clone();
        self.put(&told)
    }

    fn is_composing(&self) -> bool {
        let ends = |turn: &Turn| matches!(turn, Turn::End(_));
        self.composing.get().is_some() || self.turns.borrow().iter().any(ends)
    }

    /// XAML has no word for it. So the composition ends here, and the text is
    /// what it was; what XAML says of the end later finds none.
    fn abandon(&self) -> Result<()> {
        if self.composing.get().is_none() {
            return Ok(());
        }
        let [before, ..] = self.before.borrow().clone();
        self.ended();
        self.open_end(|end| end.is(before.clone(), true));
        self.put(&before)
    }

    fn edit(&self, command: Edit) -> Result<()> {
        self.close_end();
        edit(&self.field.cast()?, command)
    }

    fn tab(&self, key: Key, modifiers: Modifiers) -> Option<TextTabPress> {
        let editable = self.field.cast::<IControl>().and_then(|f| f.IsEnabled());
        let area = self.area.as_ref()?;
        (area.tab_key.get()).press(key, modifiers, editable == Ok(true))
    }

    fn type_tab(&self) -> Result<()> {
        if !self.tell.is_unblocked() {
            return Ok(());
        }
        self.close_end();
        let field = self.field.cast::<ITextBox>()?;
        field.SetSelectedText("\t")?;
        // What was put in is selected.
        field.Select(field.SelectionStart()? + field.SelectionLength()?, 0)
    }
}

/// A command of the Edit menu, for the field of any kind.
pub(super) fn edit(field: &ITextBox, command: Edit) -> Result<()> {
    match command {
        Edit::Undo => field.Undo(),
        Edit::Cut => field.CutSelectionToClipboard(),
        Edit::Copy => field.CopySelectionToClipboard(),
        Edit::Paste => field.PasteFromClipboard(),
        Edit::Delete => field.SetSelectedText(""),
        Edit::SelectAll => field.SelectAll(),
    }
}

/// Without its box, if `plain`. The border keeps its width, so that the text
/// stays in its place.
pub(super) fn dress(field: &IFrameworkElement, plain: bool) -> Result<()> {
    if !plain {
        return field.SetResources(None);
    }
    give(field, PLAIN)
}

fn give(field: &IFrameworkElement, model: &str) -> Result<()> {
    let model: IFrameworkElement = XamlReader::Load(model)?.cast()?;
    let resources = model.Resources()?;
    // A dictionary has one owner.
    model.SetResources(None)?;
    field.SetResources(&resources)
}

/// The same inside the box that the core draws, which has the room beside the text
/// too. Above and under the text there is as much as ever, so it stays in the middle.
pub(super) fn strip(field: &IFrameworkElement) -> Result<()> {
    // With the focus the border gets another width, of its sides too.
    let focused =
        r#"<Thickness x:Key="TextControlBorderThemeThicknessFocused">0,1,0,1</Thickness>"#;
    let end = "</TextBox.Resources>";
    give(field, &PLAIN.replace(end, &format!("{focused}{end}")))?;
    let control = field.cast::<IControl>()?;
    let sides = |top, bottom| Thickness {
        left: 0.0,
        top,
        right: 0.0,
        bottom,
    };
    control.SetPadding(sides(5.0, 6.0))?;
    control.SetBorderThickness(sides(1.0, 1.0))
}

/// `text`, which `field` has, and the same without what is selected there: what
/// a composition that is cancelled leaves. The last one still has the end of the
/// line that the selection ends with: what is typed does not replace that.
pub(super) fn without_draft(field: &TextBox, text: String) -> [String; 3] {
    let selected = || {
        let field = field.cast::<ITextBox>().ok()?;
        let from = usize::try_from(field.SelectionStart().ok()?).ok()?;
        let length = usize::try_from(field.SelectionLength().ok()?).ok()?;
        Some((from, from + length))
    };
    let (from, to) = selected().unwrap_or_default();
    let last = to.checked_sub(1).filter(|last| *last >= from);
    let end = last.filter(|last| text.encode_utf16().nth(*last) == Some(u16::from(b'\n')));
    let without = |to| middle::without(&text, from, to).unwrap_or_else(|| text.clone());
    let cut = [without(to), without(end.unwrap_or(to))];
    let [all, line] = cut;
    [text, all, line]
}

/// Whether it is Return, with no other key held.
pub(super) fn is_enter(args: &KeyRoutedEventArgs) -> bool {
    args.Key() == Ok(VirtualKey::Enter) && is_plain()
}

/// Whether the key that is pressed now has no other one held with it.
pub(super) fn is_plain() -> bool {
    let up = [VK_SHIFT, VK_CONTROL, VK_MENU]
        // SAFETY: a plain query.
        .map(|key| unsafe { GetKeyState(i32::from(key.0)) } >= 0);
    up == [true; 3]
}

impl TextInput {
    /// The text now, and as a draft over it may leave it.
    fn without_draft(&self) -> [String; 3] {
        without_draft(&self.field, self.known.borrow().clone())
    }

    /// The text changed, and not by the core: queue the edit.
    fn changed(&self) {
        // Half a character is no edit yet.
        let Some(text) = self.text() else {
            return;
        };
        // XAML may have it with other characters than it was given, or with fewer.
        if self.writing.get() {
            self.known.replace(text);
            return;
        }
        self.settle_end(&text);
        if self.open_end(|_| ()).is_some() {
            return;
        }
        if text == *self.known.borrow() {
            // The half went again: the core's text was held for it.
            if !self.is_busy() && self.held.take() {
                let _ = self.put_back();
            }
            return;
        }
        self.known.replace(text.clone());
        let edit = TextEdit::new(self.id, text).composing(self.composing.get().is_some());
        self.turns.borrow_mut().push_back(Turn::Edit);
        (self.tell)(Event::TextEdited(edit));
    }

    /// The core has not heard of all that the user does in it.
    fn is_busy(&self) -> bool {
        self.composing.get().is_some() || !self.turns.borrow().is_empty()
    }

    /// The end in the queue whose text is not known yet. What comes after it
    /// makes it known, so it is the last one.
    fn open_end<R>(&self, with: impl FnOnce(&mut End) -> R) -> Option<R> {
        match self.turns.borrow_mut().back_mut() {
            Some(Turn::End(end)) if end.text.is_none() => Some(with(end)),
            _ => None,
        }
    }

    /// The field has `now` after a composition: what that says of its end.
    fn settle_end(&self, now: &str) {
        let known = self.open_end(|end| {
            if now == end.draft {
                return None;
            }
            // The draft goes only now: for nothing, or for another text that the
            // user chose. What is an edit of its own closes the end first
            // (`close_end`), or comes in a later turn.
            let cancelled = end.is_cancelled_by(now);
            Some(end.is(now.into(), cancelled))
        });
        if let Some(text) = known.flatten() {
            self.known.replace(text);
        }
    }

    /// Nothing more comes of an end that is open. Before all that changes the
    /// text and is not the input method's: what is the text from before then is
    /// an edit, and no cancellation. (The core's own write waits for the end.)
    fn close_end(&self) {
        if let Some(text) = self.open_end(End::close) {
            self.known.replace(text);
        }
    }

    /// The composition is over, if there is one: XAML says so, or the field has
    /// lost the focus, whichever comes first.
    fn ended(&self) {
        let Some(emptied) = self.composing.take() else {
            return;
        };
        let draft = self.text().unwrap_or_else(|| self.known.borrow().clone());
        self.turns.borrow_mut().push_back(Turn::End(End {
            emptied,
            before: self.before.take(),
            draft,
            text: None,
        }));
        // Its text comes with its turn.
        (self.tell)(Event::TextEdited(TextEdit::new(self.id, "")));
    }

    fn listen(self: &Rc<Self>) -> Result<Vec<EventRevoker>> {
        let field = self.field.cast::<ITextBox>()?;
        let me = Rc::downgrade(self);
        // In the call that changes it; `TextChanged` comes in a later turn.
        let changed = field.TextChanging(handler!(move || {
            if let Some(me) = me.upgrade() {
                me.changed();
            }
        }))?;
        let me = Rc::downgrade(self);
        let are_in = Cell::new(false);
        // Its template is there then.
        let loaded = (self.field.cast::<IFrameworkElement>()?).Loaded(handler!(move || {
            if let Some(me) = me.upgrade().filter(|_| !are_in.replace(true)) {
                (me.field.cast())
                    .and_then(|field| {
                        if me.in_chrome.get() {
                            usable::leave_out_clear_button(&field)?;
                        }
                        usable::stand_in_buttons(&field, me.tell.usable())
                    })
                    .expect("the buttons of a text field");
            }
        }))?;
        let me = Rc::downgrade(self);
        let started = field.TextCompositionStarted(handler!(move || {
            if let Some(me) = me.upgrade() {
                me.close_end();
                me.before.replace(me.without_draft());
                me.composing.set(Some(false));
            }
        }))?;
        let me = Rc::downgrade(self);
        let drafted = field.TextCompositionChanged(handler!(
            move |args: TextCompositionChangedEventArgs| {
                if let Some(me) = me.upgrade().filter(|me| me.composing.get().is_some()) {
                    me.composing.set(Some(args.Length() == Ok(0)));
                }
            }
        ))?;
        let me = Rc::downgrade(self);
        // Its arguments do not say how it ended.
        let ended = field.TextCompositionEnded(handler!(move || {
            if let Some(me) = me.upgrade() {
                me.ended();
            }
        }))?;
        let me = Rc::downgrade(self);
        // An input method may tell the end to what has the focus next.
        let left = (self.field.cast::<IUIElement>()?).LostFocus(handler!(move || {
            if let Some(me) = me.upgrade() {
                me.ended();
            }
        }))?;
        let me = Rc::downgrade(self);
        let selecting =
            field.SelectionChanging(handler!(move |args: TextBoxSelectionChangingEventArgs| {
                // Behind a dialog only the app changes anything, not another
                // program by the text's ranges.
                let me = me.upgrade();
                if me.is_some_and(|me| !me.writing.get() && !me.tell.is_unblocked()) {
                    let _ = args.SetCancel(true);
                }
            }))?;
        let me = Rc::downgrade(self);
        let key = self.field.cast::<IUIElement>()?.KeyDown(handler!(
            move |args: KeyRoutedEventArgs| {
                let me = me
                    .upgrade()
                    .filter(|me| me.area.is_none() && is_enter(args));
                if let Some(me) = me.filter(|me| !me.is_composing()) {
                    (me.tell)(Event::Submitted { id: me.id });
                }
            }
        ))?;
        Ok(vec![
            changed, loaded, started, drafted, ended, left, key, selecting,
        ])
    }

    /// The core writes `text`.
    fn write(&self, text: &str) -> Result<()> {
        let text = &*self.lines(text);
        self.told.replace(text.into());
        if self.composing.get().is_some() || self.text().is_none() {
            self.held.set(true);
            return Ok(());
        }
        self.put(text)
    }

    /// Show `text`, which the core knows.
    fn put(&self, text: &str) -> Result<()> {
        if *self.known.borrow() == text {
            return Ok(());
        }
        // Known before XAML says it back.
        self.known.replace(text.into());
        let field = self.field.cast::<ITextBox>()?;
        let (start, length) = (field.SelectionStart()?, field.SelectionLength()?);
        self.writing.set(true);
        // Both ends of the selection stay, as far as the text goes.
        let all = text.encode_utf16().count() as i32;
        let (from, to) = (start.min(all), (start + length).min(all));
        let done = field
            .SetText(text)
            .and_then(|()| field.Select(from, to - from));
        self.writing.set(false);
        done
    }

    /// The field's text, or nothing while it has half a character: a key press
    /// may bring only one of the two units of an emoji.
    fn text(&self) -> Option<String> {
        let field = self.field.cast::<ITextBox>().ok()?;
        // The bindings' own call puts a U+FFFD in the half's place.
        // SAFETY: the call as the bindings make it.
        let text: windows_core::HSTRING = unsafe {
            let mut text = std::mem::zeroed();
            (Interface::vtable(&field).Text)(field.as_raw(), &mut text)
                .map(|| std::mem::transmute(text))
        }
        .ok()?;
        let text = String::from_utf16(&text).ok()?;
        Some(self.lines(&text).into())
    }

    /// `text` with the ends of lines that the core has.
    fn lines<'a>(&self, text: &'a str) -> Cow<'a, str> {
        match self.area {
            Some(_) => lines::of_app(text),
            None => text.into(),
        }
    }
}

/// The colours that the template of a `TextBox` asks for its box in, all
/// transparent: with none at all the pointer would go through.
const PLAIN: &str = concat!(
    r#"<TextBox xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"><TextBox.Resources>"#,
    r#"<SolidColorBrush x:Key="TextControlBackground" Color="Transparent"/>"#,
    r#"<SolidColorBrush x:Key="TextControlBackgroundPointerOver" Color="Transparent"/>"#,
    r#"<SolidColorBrush x:Key="TextControlBackgroundFocused" Color="Transparent"/>"#,
    r#"<SolidColorBrush x:Key="TextControlBackgroundDisabled" Color="Transparent"/>"#,
    r#"<SolidColorBrush x:Key="TextControlBorderBrush" Color="Transparent"/>"#,
    r#"<SolidColorBrush x:Key="TextControlBorderBrushPointerOver" Color="Transparent"/>"#,
    r#"<SolidColorBrush x:Key="TextControlBorderBrushFocused" Color="Transparent"/>"#,
    r#"<SolidColorBrush x:Key="TextControlBorderBrushDisabled" Color="Transparent"/>"#,
    "</TextBox.Resources></TextBox>"
);
