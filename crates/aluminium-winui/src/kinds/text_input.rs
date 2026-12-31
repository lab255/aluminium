//! `TextInput`: WinUI's `TextBox`.
//!
//! XAML tells of a change late, after the text is drawn, so what else the user
//! did meanwhile could overtake it. [`Control::catch_up`] tells it at once; the
//! content calls that before it tells anything else.
//!
//! **Whose text counts.** The core may write a text before it has heard of what
//! the user typed: the app's answer to an older edit, or a write of its own
//! while an input method composes. Such a write is held, never applied, and the
//! last edit says so when its turn has come (`discarded_text`): the core then
//! says what the field is to show.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aluminium_core::protocol::{Event, Prop, TextEdit, WidgetId};
use aluminium_windows::line::Edit;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows_core::{EventRevoker, Interface};

use super::{Control, Later, Made, Read, Tell};
use crate::bindings::*;
use crate::handler;
use crate::xaml::Result;

pub struct TextInput {
    id: WidgetId,
    field: TextBox,
    tell: Tell,
    later: Later,
    /// The text of the last edit told, or written by the core.
    known: RefCell<String>,
    /// The text the core has: of the last edit that it heard of, or its own.
    told: RefCell<String>,
    /// The core has heard of a draft, and not of its end.
    drafted: Cell<bool>,
    /// The edits told whose turn has not come.
    queued: Cell<u32>,
    /// The core wrote in the meantime.
    held: Cell<bool>,
    stage: Cell<Stage>,
    /// The core's text is being put in.
    writing: Cell<bool>,
    /// The text before the composition, and when XAML said that it is over.
    before: RefCell<String>,
    at_end: RefCell<String>,
}

/// Where an input method is with its composition.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    None,
    Composing {
        /// Its last draft is empty.
        emptied: bool,
    },
    /// It is over. The field has its last draft still, also when it was
    /// cancelled: it is looked at in the next turn.
    Ended {
        emptied: bool,
    },
    /// The end is told, and its turn has not come.
    Told,
}

pub fn make(id: WidgetId, tell: Tell, later: Later) -> Result<Made<TextInput>> {
    let field = tell.control::<TextBox>()?;
    let kind = Rc::new(TextInput {
        id,
        field,
        tell,
        later,
        known: RefCell::default(),
        told: RefCell::default(),
        drafted: Cell::new(false),
        queued: Cell::new(0),
        held: Cell::new(false),
        stage: Cell::new(Stage::None),
        writing: Cell::new(false),
        before: RefCell::default(),
        at_end: RefCell::default(),
    });
    let events = kind.listen()?;
    Ok(Made { events, kind })
}

impl Control for TextInput {
    fn element(&self) -> Result<UIElement> {
        self.field.cast()
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        match prop {
            Prop::Text(text) => self.write(&text)?,
            Prop::Placeholder(text) => {
                (self.field.cast::<ITextBox>()?).SetPlaceholderText(&text)?;
            }
            Prop::FontSize(size) => self.field.cast::<IControl>()?.SetFontSize(size.into())?,
            Prop::Borderless(plain) => self.dress(plain)?,
            // WinUI has one size, and the docs say so.
            Prop::ControlSize(_) => {}
            other => return Ok(Some(other)),
        }
        Ok(None)
    }

    fn read(&self) -> Result<Read> {
        Ok(Read {
            text: Some(self.field.cast::<ITextBox>()?.Text()?),
            ..Read::default()
        })
    }

    fn catch_up(&self) -> bool {
        // The turn after the end has the text.
        if matches!(self.stage.get(), Stage::Ended { .. }) {
            return false;
        }
        let text = self.text().filter(|text| *text != *self.known.borrow());
        let Some(text) = text else {
            return false;
        };
        self.known.replace(text.clone());
        let composing = self.is_drafting();
        self.edited(TextEdit::new(self.id, text).composing(composing));
        true
    }

    fn settle(&self) {
        let Stage::Ended { emptied } = self.stage.get() else {
            return;
        };
        let text = self.text().unwrap_or_else(|| self.known.borrow().clone());
        // Cancelled: the text is again what it was before, and the draft was
        // emptied, or it went after the end. Without either the same text is the
        // user's: they typed it again.
        let gone = emptied || text != *self.at_end.borrow();
        let cancelled = gone && text == *self.before.borrow();
        self.known.replace(text.clone());
        self.stage.set(Stage::Told);
        self.edited(TextEdit::new(self.id, text).cancelled(cancelled));
    }

    /// What an input method composes, and its end if the core has heard of a
    /// draft, are told also behind a dialog: nobody can put a draft back, and
    /// the core waits for the end.
    fn telling(&self, edit: TextEdit, late: bool) -> Option<TextEdit> {
        self.queued.set(self.queued.get().saturating_sub(1));
        let last = self.queued.get() == 0 && !edit.composing && !self.is_composing();
        if last {
            self.stage.set(Stage::None);
        }
        if late && !edit.composing && !self.drafted.get() {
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
        // What the user has typed since is told, with all that is in the field.
        if self.catch_up() {
            return Ok(());
        }
        let told = self.told.borrow().clone();
        self.put(&told)
    }

    fn is_composing(&self) -> bool {
        matches!(
            self.stage.get(),
            Stage::Composing { .. } | Stage::Ended { .. }
        )
    }

    fn edit(&self, command: Edit) -> Result<()> {
        let field = self.field.cast::<ITextBox>()?;
        match command {
            Edit::Undo => field.Undo(),
            Edit::Cut => field.CutSelectionToClipboard(),
            Edit::Copy => field.CopySelectionToClipboard(),
            Edit::Paste => field.PasteFromClipboard(),
            Edit::Delete => field.SetSelectedText(""),
            Edit::SelectAll => field.SelectAll(),
        }
    }
}

impl TextInput {
    /// Without its box, if `plain`. The border keeps its width, so that the
    /// text stays in its place.
    fn dress(&self, plain: bool) -> Result<()> {
        let field = self.field.cast::<IFrameworkElement>()?;
        if !plain {
            return field.SetResources(None);
        }
        let model: IFrameworkElement = XamlReader::Load(PLAIN)?.cast()?;
        let resources = model.Resources()?;
        // A dictionary has one owner.
        model.SetResources(None)?;
        field.SetResources(&resources)
    }

    fn is_drafting(&self) -> bool {
        matches!(self.stage.get(), Stage::Composing { .. })
    }

    fn listen(self: &Rc<Self>) -> Result<Vec<EventRevoker>> {
        let field = self.field.cast::<ITextBox>()?;
        let me = Rc::downgrade(self);
        let changed = field.TextChanged(handler!(move || {
            if let Some(me) = me.upgrade() {
                me.catch_up();
            }
        }))?;
        let me = Rc::downgrade(self);
        let started = field.TextCompositionStarted(handler!(move || {
            if let Some(me) = me.upgrade() {
                // One may begin where the last one ends.
                me.settle();
                me.catch_up();
                me.before.replace(me.known.borrow().clone());
                me.stage.set(Stage::Composing { emptied: false });
            }
        }))?;
        let me = Rc::downgrade(self);
        let drafted = field.TextCompositionChanged(handler!(
            move |args: TextCompositionChangedEventArgs| {
                if let Some(me) = me.upgrade().filter(|me| me.is_drafting()) {
                    let emptied = args.Length() == Ok(0);
                    me.stage.set(Stage::Composing { emptied });
                }
            }
        ))?;
        let me = Rc::downgrade(self);
        // Its arguments do not say how it ended.
        let ended = field.TextCompositionEnded(handler!(move || {
            if let Some(me) = me.upgrade() {
                let emptied = me.stage.get() == Stage::Composing { emptied: true };
                me.at_end.replace(me.text().unwrap_or_default());
                me.stage.set(Stage::Ended { emptied });
                (me.later)();
            }
        }))?;
        let me = Rc::downgrade(self);
        let selecting =
            field.SelectionChanging(handler!(move |args: TextBoxSelectionChangingEventArgs| {
                // Behind a dialog only the app changes anything, not another
                // program by the text's ranges.
                let me = me.upgrade();
                if me.is_some_and(|me| !me.writing.get() && !me.tell.is_usable()) {
                    let _ = args.SetCancel(true);
                }
            }))?;
        let me = Rc::downgrade(self);
        let key = self.field.cast::<IUIElement>()?.KeyDown(handler!(
            move |args: KeyRoutedEventArgs| {
                let plain = [VK_SHIFT, VK_CONTROL, VK_MENU]
                    // SAFETY: a plain query.
                    .map(|key| unsafe { GetKeyState(i32::from(key.0)) } >= 0);
                let enter = args.Key() == Ok(VirtualKey::Enter) && plain == [true; 3];
                if let Some(me) = me.upgrade().filter(|me| enter && !me.is_composing()) {
                    me.catch_up();
                    (me.tell)(Event::Submitted { id: me.id });
                }
            }
        ))?;
        Ok(vec![changed, started, drafted, ended, key, selecting])
    }

    fn edited(&self, edit: TextEdit) {
        self.queued.set(self.queued.get() + 1);
        (self.tell)(Event::TextEdited(edit));
    }

    /// The core writes `text`.
    fn write(&self, text: &str) -> Result<()> {
        self.told.replace(text.into());
        self.catch_up();
        if self.queued.get() > 0 || self.is_composing() {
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
        let caret = field.SelectionStart()?;
        self.writing.set(true);
        let end = text.encode_utf16().count() as i32;
        let done = field
            .SetText(text)
            .and_then(|()| field.Select(caret.min(end), 0));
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
        String::from_utf16(&text).ok()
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
