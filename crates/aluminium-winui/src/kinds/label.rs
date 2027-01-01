//! `Label`: WinUI's `TextBlock`. It can cut a text only at its end: a cut in
//! the middle is ours (`middle.rs`), worked out again for each width.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use aluminium_core::protocol::{ColorValue, Figures, FontFamily, Prop, TextAlign, Truncation};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows_core::{EventRevoker, Interface};

use super::{middle, Control, Made, Read, Tell};
use crate::bindings::*;
use crate::handler;
use crate::xaml::fonts::{Font, Installed};
use crate::xaml::text::BODY;
use crate::xaml::usable::Usable;
use crate::xaml::Result;

pub struct Label {
    /// Before the control, whose events are in it. There with the first cut of
    /// a text that can be selected.
    copies: RefCell<Option<Copies>>,
    /// Before the control too. There once its text can be selected.
    selects: RefCell<Option<EventRevoker>>,
    text: TextBlock,
    me: Weak<Label>,
    unblocked: Usable,
    /// What is selected, as far as the user or a program could do that.
    selected: RefCell<Option<[TextPointer; 2]>>,
    selectable: Cell<bool>,
    /// The app has a menu for it, which the content shows: no other comes.
    has_menu: Cell<bool>,
    /// The app's text, of which the control may show less.
    whole: RefCell<String>,
    /// What the app wants it to be called, if not by its text.
    name: RefCell<String>,
    /// It is called by its text, which it does not show all of.
    named: Cell<bool>,
    truncation: Cell<Truncation>,
    wrap: Cell<bool>,
    lines: Cell<u32>,
    /// What it shows with the middle left out, and the length of its start.
    part: RefCell<Option<(String, usize)>>,
    /// Shows nothing: it measures parts of the text. There with the first cut.
    ruler: RefCell<Option<TextBlock>>,
    font: Cell<Font>,
    /// A font of the app's own, as long as the text is drawn in it.
    face: RefCell<Option<Arc<Installed>>>,
}

/// How a cut text gets to the clipboard. `TextBlock` tells nobody that it
/// copies, unlike `TextBox`: the keys are ours then, and so is the menu.
struct Copies {
    _events: [EventRevoker; 4],
    menu: MenuFlyout,
    /// WinUI's own menu and its bar for touch, for when it is not cut.
    usual: [Option<FlyoutBase>; 2],
}

/// It tells nothing.
pub fn make(tell: Tell) -> Result<Made<Label>> {
    let text = TextBlock::new()?;
    text.SetFontSize(BODY.into())?;
    let kind = Rc::new_cyclic(|me| Label {
        copies: RefCell::default(),
        selects: RefCell::default(),
        text,
        me: me.clone(),
        unblocked: tell.unblocked(),
        selected: RefCell::default(),
        selectable: Cell::new(false),
        has_menu: Cell::new(false),
        whole: RefCell::default(),
        name: RefCell::default(),
        named: Cell::new(false),
        truncation: Cell::default(),
        wrap: Cell::new(false),
        lines: Cell::new(0),
        ruler: RefCell::default(),
        part: RefCell::default(),
        font: Cell::new(Font {
            family: FontFamily::System,
            weight: 400,
            figures: Figures::Proportional,
        }),
        face: RefCell::default(),
    });
    Ok(Made {
        events: Vec::new(),
        kind,
    })
}

impl Control for Label {
    fn element(&self) -> Result<UIElement> {
        self.text.cast()
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        let text = &self.text;
        match prop {
            Prop::Text(to) => {
                *self.whole.borrow_mut() = to;
                self.show()?;
            }
            Prop::FontSize(size) => {
                text.SetFontSize(size.into())?;
                self.show()?;
            }
            Prop::Bold(bold) => self.dress(|font| font.weight = if bold { 700 } else { 400 })?,
            Prop::FontWeight(weight) => self.dress(|font| font.weight = weight.0)?,
            // The same family again: it has another face now.
            Prop::FontFamily(family) => self.dress(|font| font.family = family)?,
            Prop::Figures(figures) => self.dress(|font| font.figures = figures)?,
            Prop::Wrap(wrap) => {
                self.wrap.set(wrap);
                text.SetTextWrapping(match wrap {
                    true => TextWrapping::Wrap,
                    false => TextWrapping::NoWrap,
                })?;
                self.show()?;
            }
            Prop::Align(align) => text.SetTextAlignment(match align {
                TextAlign::Center => TextAlignment::Center,
                TextAlign::End => TextAlignment::Right,
                _ => TextAlignment::Left,
            })?,
            Prop::LineLimit(lines) => {
                self.lines.set(lines);
                text.SetMaxLines(lines.try_into().unwrap_or(i32::MAX))?;
                self.show()?;
            }
            Prop::Truncation(at) => {
                self.truncation.set(at);
                self.show()?;
            }
            // To show it is the content's.
            Prop::ContextMenu(on) => {
                self.has_menu.set(on);
                self.show()?;
                return Ok(Some(prop));
            }
            // The content has given it to the control already.
            Prop::AccessibilityLabel(name) => {
                *self.name.borrow_mut() = name;
                self.show()?;
            }
            Prop::Selectable(on) => {
                self.selectable.set(on);
                text.SetIsTextSelectionEnabled(on)?;
                self.watch_selection()?;
                self.show()?;
            }
            // The theme's own colour is the style's: what was set over it goes.
            Prop::TextColor(None) => text
                .cast::<DependencyObject>()?
                .ClearValue(&TextBlock::ForegroundProperty()?)?,
            Prop::TextColor(Some(ColorValue::Rgba(c))) => {
                let (a, r, g, b) = (c.a, c.r, c.g, c.b);
                let brush = SolidColorBrush::CreateInstanceWithColor(Color { a, r, g, b })?;
                text.SetForeground(&brush.cast::<Brush>()?)?
            }
            other => return Ok(Some(other)),
        }
        Ok(None)
    }

    fn framed(&self) -> Result<()> {
        match self.is_cut_in_the_middle() {
            true => self.show(),
            false => Ok(()),
        }
    }

    fn read(&self) -> Result<Read> {
        Ok(Read {
            text: Some(self.whole.borrow().clone()),
            // XAML has no cut in the middle: that one is ours.
            truncation: Some(match self.text.cast::<ITextBlock>()?.TextTrimming()? {
                _ if self.is_cut_in_the_middle() => Truncation::Middle,
                TextTrimming::None => Truncation::None,
                _ => Truncation::End,
            }),
            ..Read::default()
        })
    }
}

impl Label {
    fn dress(&self, change: impl FnOnce(&mut Font)) -> Result<()> {
        let mut font = self.font.get();
        change(&mut font);
        self.font.set(font);
        let face = font.put(&self.text)?;
        if let Some(ruler) = self.ruler.borrow().clone() {
            font.put(&ruler)?;
        }
        // The one before is in use until here.
        let before = self.face.replace(face);
        drop(before);
        self.show()
    }

    /// One line that is too long loses its middle; of several, only the last
    /// one could be cut, which is XAML's to do, at the end.
    fn is_cut_in_the_middle(&self) -> bool {
        self.truncation.get() == Truncation::Middle
            && (!self.wrap.get() || self.lines.get() == 1)
            && !self.whole.borrow().contains(['\n', '\r'])
    }

    /// The text as far as it fits.
    fn show(&self) -> Result<()> {
        let whole = self.whole.borrow().clone();
        let part = match self.is_cut_in_the_middle() {
            true => self.fitted(&whole)?,
            false => None,
        };
        self.text.SetTextTrimming(match self.truncation.get() {
            Truncation::None => TextTrimming::None,
            _ if part.is_some() => TextTrimming::None,
            _ => TextTrimming::CharacterEllipsis,
        })?;
        let shown = part.as_ref().map_or(&whole, |part| &part.0);
        if self.text.Text()? != *shown {
            self.text.SetText(shown)?;
            // The app's doing, also behind a dialog.
            self.keep_selection();
        }
        let ours = part.is_some() && self.name.borrow().is_empty();
        let cut = part.is_some();
        *self.part.borrow_mut() = part;
        self.show_menu(cut)?;
        // Called by all of its text, whatever it shows of it.
        let name = self.name.borrow().clone();
        if self.named.replace(ours) || ours {
            let name = if ours { whole } else { name };
            AutomationProperties::SetName(&self.text.cast::<DependencyObject>()?, &name)?;
        }
        Ok(())
    }

    /// Behind a dialog the selection stays what it is. `TextBlock` tells of a
    /// selection when it is made: so it is put back at once.
    fn watch_selection(&self) -> Result<()> {
        if !self.selectable.get() || self.selects.borrow().is_some() {
            return Ok(());
        }
        self.keep_selection();
        let me = self.me.clone();
        let changed = self.text.SelectionChanged(handler!(move || {
            let Some(me) = me.upgrade() else {
                return;
            };
            match (me.unblocked)() {
                true => me.keep_selection(),
                // Refused, there is nothing else to do about it.
                false => _ = me.restore_selection(),
            }
        }))?;
        *self.selects.borrow_mut() = Some(changed);
        Ok(())
    }

    fn selection(&self) -> Result<[TextPointer; 2]> {
        Ok([self.text.SelectionStart()?, self.text.SelectionEnd()?])
    }

    fn keep_selection(&self) {
        let selection = self.selectable.get().then(|| self.selection().ok());
        *self.selected.borrow_mut() = selection.flatten();
    }

    fn restore_selection(&self) -> Result<()> {
        let Some([start, end]) = self.selected.borrow().clone() else {
            return Ok(());
        };
        let now = self.selection()?;
        let same = now[0].Offset()? == start.Offset()? && now[1].Offset()? == end.Offset()?;
        match same {
            true => Ok(()),
            false => self.text.Select(&start, &end),
        }
    }

    /// The app's text for what is selected of ours. None: nothing is selected,
    /// or nothing is left out and the control copies by itself.
    fn chosen(&self) -> Result<Option<String>> {
        let Some((shown, kept)) = self.part.borrow().clone() else {
            return Ok(None);
        };
        let whole = self.whole.borrow().clone();
        let units: Vec<u16> = shown.encode_utf16().collect();
        let chosen: Vec<u16> = self.text.SelectedText()?.encode_utf16().collect();
        if chosen.is_empty() {
            return Ok(None);
        }
        // XAML counts more than characters: the edges of the paragraph and of the
        // run come first. So from where the run's text starts, and a selection
        // of all starts before that.
        let run = self.text.Inlines()?.GetAt(0)?.cast::<TextElement>()?;
        let first = run.ContentStart()?.Offset()?;
        let ends = [self.text.SelectionStart()?, self.text.SelectionEnd()?];
        let start = ends[0].Offset()?.min(ends[1].Offset()?) - first;
        let start = usize::try_from(start).unwrap_or(0);
        let range = start..start + chosen.len();
        // Never what is not there: all of it, if the place is not certain.
        Ok(Some(match units.get(range.clone()) == Some(&chosen[..]) {
            true => middle::behind(&whole, &shown, kept, range),
            false => whole,
        }))
    }

    /// The menu, and the bar that a finger's selection brings: WinUI's own, or
    /// ours, as theirs copy what is shown. The app's menu goes before both.
    fn show_menu(&self, cut: bool) -> Result<()> {
        let cut = cut && self.selectable.get();
        if self.copies.borrow().is_none() {
            if !cut && !self.has_menu.get() {
                return Ok(());
            }
            let copies = self.copies()?;
            *self.copies.borrow_mut() = Some(copies);
        }
        let (ours, [menu, bar]) = match &*self.copies.borrow() {
            Some(copies) => (copies.menu.clone(), copies.usual.clone()),
            None => return Ok(()),
        };
        let menu = match (self.has_menu.get(), cut) {
            (true, _) => None,
            (_, true) => Some(ours.cast()?),
            _ => menu,
        };
        self.text
            .cast::<IUIElement>()?
            .SetContextFlyout(menu.as_ref())?;
        self.text
            .SetSelectionFlyout(if cut { None } else { bar.as_ref() })
    }

    fn copies(&self) -> Result<Copies> {
        let ui = self.text.cast::<IUIElement>()?;
        let me = self.me.clone();
        let keys = ui.PreviewKeyDown(handler!(move |args: KeyRoutedEventArgs| {
            let Some(me) = me.upgrade().filter(|_| is_copy(args)) else {
                return;
            };
            if let Ok(Some(text)) = me.chosen() {
                // Refused, the clipboard keeps what it has: better than a
                // name that is wrong.
                let _ = args.SetHandled(true);
                give(&text);
            }
        }))?;
        let menu = MenuFlyout::new()?;
        let base = menu.cast::<FlyoutBase>()?;
        // As it was when the menu came, should the selection go with the focus.
        let ready = Rc::new(RefCell::new(None));
        let (me, was, open) = (self.me.clone(), ready.clone(), base.clone());
        let (copy, copying) = item(StandardUICommandKind::Copy, move || {
            let now = me.upgrade().and_then(|me| me.chosen().ok().flatten());
            let was = was.borrow_mut().take();
            // Its key may bring it without the menu.
            let was = was.filter(|_| open.IsOpen().unwrap_or(false));
            if let Some(text) = now.or(was) {
                give(&text);
            }
        })?;
        let me = self.me.clone();
        let (all, choosing) = item(StandardUICommandKind::SelectAll, move || {
            if let Some(me) = me.upgrade() {
                let _ = me.text.SelectAll();
            }
        })?;
        for item in [&copy, &all] {
            menu.Items()?.Append(&item.cast::<MenuFlyoutItemBase>()?)?;
        }
        let me = self.me.clone();
        let copy = copy.cast::<IUIElement>()?;
        let opening = base.Opening(handler!(move || {
            let text = me.upgrade().and_then(|me| me.chosen().ok().flatten());
            // WinUI's own has no Copy either while nothing is selected.
            let _ = copy.SetVisibility(match text.is_some() {
                true => Visibility::Visible,
                false => Visibility::Collapsed,
            });
            *ready.borrow_mut() = text;
        }))?;
        Ok(Copies {
            _events: [keys, opening, copying, choosing],
            menu,
            // An error is what XAML's null comes as.
            usual: [ui.ContextFlyout().ok(), self.text.SelectionFlyout().ok()],
        })
    }

    /// The text without its middle, if it does not fit the width that the core
    /// gave. (Not the width in pixels: rounded, it is a little less than what
    /// the core measured.)
    fn fitted(&self, whole: &str) -> Result<Option<(String, usize)>> {
        let width = self.text.cast::<IFrameworkElement>()?.Width()?;
        if width.is_nan() {
            return Ok(None);
        }
        let ruler = match self.ruler.borrow().clone() {
            Some(ruler) => ruler,
            None => {
                let ruler = TextBlock::new()?;
                self.font.get().put(&ruler)?;
                ruler
            }
        };
        *self.ruler.borrow_mut() = Some(ruler.clone());
        ruler.SetFontSize(self.text.FontSize()?)?;
        let ui = ruler.cast::<IUIElement>()?;
        middle::cut(whole, |part| {
            ruler.SetText(part)?;
            ui.Measure(Size {
                width: f32::INFINITY,
                height: f32::INFINITY,
            })?;
            Ok(f64::from(ui.DesiredSize()?.width) <= width + 0.05)
        })
    }
}

/// An item of the menu, with WinUI's own words, picture and key for it.
pub(super) fn item(
    kind: StandardUICommandKind,
    act: impl Fn() + 'static,
) -> Result<(MenuFlyoutItem, EventRevoker)> {
    let command = StandardUICommand::CreateInstanceWithKind(kind)?.cast::<XamlUICommand>()?;
    let asked = command.ExecuteRequested(handler!(move || act()))?;
    let item = MenuFlyoutItem::new()?;
    item.SetCommand(&command.cast::<ICommand>()?)?;
    Ok((item, asked))
}

/// Ctrl+C or Ctrl+Insert.
fn is_copy(args: &KeyRoutedEventArgs) -> bool {
    // SAFETY: a plain query of this thread's keyboard.
    let down = |key: u16| unsafe { GetKeyState(i32::from(key)) } < 0;
    matches!(args.Key(), Ok(VirtualKey::C | VirtualKey::Insert))
        && down(VK_CONTROL.0)
        && !down(VK_SHIFT.0)
        && !down(VK_MENU.0)
}

/// Put `text` on the clipboard.
pub(super) fn give(text: &str) {
    let set = || {
        let package = DataPackage::new()?;
        package.SetText(text)?;
        Clipboard::SetContent(&package)?;
        // It stays there when the app has ended.
        Clipboard::Flush()
    };
    // Another program may be reading it just now.
    let mut done = set();
    for _ in 0..10 {
        if done.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
        done = set();
    }
    if let Err(error) = done {
        eprintln!("aluminium-winui: a text did not get to the clipboard: {error}");
    }
}
