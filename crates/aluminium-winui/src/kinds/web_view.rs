//! `WebView`: WinUI's `WebView2`, which shows the page as a part of XAML's tree:
//! under what comes after it, and cut by what it is in.
//!
//! The rules of a web view (what starts when, who may load what, the messages)
//! are `aluminium_windows::web_view`'s, and `content/web.rs` goes between. This
//! is only where the page is shown. A control that has lost its browser does
//! not get another one: then there is a new control here (`WebPlace::renew`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aluminium_core::protocol::{AccessibilityRole, Prop};
use windows_core::{EventRevoker, Interface};

use super::{Control, Made, Read, Tell};
use crate::bindings::*;
use crate::handler;
use crate::xaml::panel::{self, Parts};
use crate::xaml::usable::Usable;
use crate::xaml::Result;

pub struct WebPlace {
    panel: Panel,
    control: RefCell<WebView2>,
    /// The control was asked for a page.
    used: Cell<bool>,
    /// The control has the focus as far as its events have told.
    focused: Rc<Cell<bool>>,
    told: RefCell<Option<[EventRevoker; 2]>>,
    hidden: Cell<bool>,
    blank: Cell<bool>,
}

struct Look(Usable);

impl Parts for Look {
    fn arrange(&self, panel: &UIElementCollection, size: Size) -> Result<()> {
        for part in &**panel {
            part.cast::<IUIElement>()?.Arrange(Rect {
                x: 0.0,
                y: 0.0,
                width: size.width,
                height: size.height,
            })?;
        }
        Ok(())
    }

    fn role(&self) -> AccessibilityRole {
        AccessibilityRole::WebArea
    }

    fn is_exposed(&self, _name: &str) -> bool {
        true
    }

    fn is_pressable(&self) -> bool {
        false
    }

    fn is_enabled(&self) -> bool {
        (self.0)()
    }

    fn press(&self) {}

    fn is_elsewhere(&self) -> bool {
        true
    }
}

/// It tells the core nothing itself: the rules do.
pub fn make(tell: Tell) -> Result<Made<WebPlace>> {
    let panel = panel::make(Rc::new(Look(tell.usable())))?;
    let control = WebView2::new()?;
    panel.cast::<IPanel>()?.Children()?.Append(&control)?;
    let focused = Rc::default();
    Ok(Made {
        events: Vec::new(),
        kind: Rc::new(WebPlace {
            panel,
            used: Cell::new(false),
            control: RefCell::new(control.clone()),
            told: RefCell::new(Some(hear(&control, &focused)?)),
            focused,
            hidden: Cell::new(false),
            blank: Cell::new(false),
        }),
    })
}

fn hear(control: &WebView2, focused: &Rc<Cell<bool>>) -> Result<[EventRevoker; 2]> {
    let control = control.cast::<IUIElement>()?;
    let (on, off) = (focused.clone(), focused.clone());
    Ok([
        control.GotFocus(handler!(move || on.set(true)))?,
        control.LostFocus(handler!(move || off.set(false)))?,
    ])
}

impl Control for WebPlace {
    fn element(&self) -> Result<UIElement> {
        self.panel.cast()
    }

    fn focus_part(&self) -> Result<UIElement> {
        self.control().cast()
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        match prop {
            // The page is told too: a hidden one rests.
            Prop::Hidden(hidden) => {
                self.hidden.set(hidden);
                self.show_page()?;
                Ok(None)
            }
            other => Ok(Some(other)),
        }
    }

    fn read(&self) -> Result<Read> {
        Ok(Read::default())
    }

    fn as_web(&self) -> Option<&WebPlace> {
        Some(self)
    }
}

impl WebPlace {
    pub(crate) fn control(&self) -> WebView2 {
        self.control.borrow().clone()
    }

    /// The control for the next start of a page: one that no start has used.
    pub(crate) fn to_start(&self) -> Result<WebView2> {
        if self.used.replace(true) {
            self.renew()?;
            self.used.set(true);
        }
        Ok(self.control())
    }

    /// The control is about to lose its page, or to go: the view keeps the focus.
    /// XAML gives it to what comes next, which would have the user's keys. If its
    /// browser has ended, that is done by now, and told in a later turn.
    pub(crate) fn keep_focus(&self) -> Result<()> {
        if !self.focused.get() {
            return Ok(());
        }
        let panel = self.panel.cast::<IUIElement>()?;
        panel.SetIsTabStop(true)?;
        panel.Focus(FocusState::Programmatic)?;
        Ok(())
    }

    /// The control has its page, which does not get a focus that came before it.
    pub(crate) fn come(&self) -> Result<()> {
        self.keep_focus()?;
        self.pass_focus()
    }

    /// The control has what the view has kept for it.
    fn pass_focus(&self) -> Result<()> {
        let panel = self.panel.cast::<IUIElement>()?;
        if panel.FocusState()? != FocusState::Unfocused {
            let control = self.control().cast::<IUIElement>()?;
            control.Focus(FocusState::Programmatic)?;
        }
        panel.SetIsTabStop(false)
    }

    /// Another control in place of this one, whose page is gone. The view keeps
    /// the focus until this one has a page too ([`come`](Self::come)).
    pub(crate) fn renew(&self) -> Result<()> {
        self.keep_focus()?;
        let new = WebView2::new()?;
        let list = self.panel.cast::<IPanel>()?.Children()?;
        list.Append(&new)?;
        self.told.take();
        self.focused.set(false);
        self.told.replace(Some(hear(&new, &self.focused)?));
        self.control.replace(new);
        self.used.set(false);
        self.show_page()?;
        list.RemoveAt(0)
    }

    /// Show the page, or nothing of it.
    pub(crate) fn show(&self, on: bool) -> Result<()> {
        self.blank.set(!on);
        if !on {
            self.keep_focus()?;
        }
        self.show_page()?;
        match on {
            true => self.pass_focus(),
            false => Ok(()),
        }
    }

    fn show_page(&self) -> Result<()> {
        let shown = match self.hidden.get() || self.blank.get() {
            true => Visibility::Collapsed,
            false => Visibility::Visible,
        };
        self.control().cast::<IUIElement>()?.SetVisibility(shown)
    }
}
