//! Alerts: WinUI's `ContentDialog`, one at a time in a window.

use std::rc::Rc;

use aluminium_core::protocol::{AlertButton, ButtonRole, Event, WindowId as CoreWindow};
use windows_core::{EventRevoker, Interface};

use super::app::Session;
use super::{boxed, Result};
use crate::bindings::*;
use crate::handler;

pub(crate) struct Request {
    pub(crate) id: u64,
    pub(crate) title: String,
    pub(crate) message: String,
    pub(crate) buttons: Vec<AlertButton>,
}

/// The dialog on screen.
pub(crate) struct Alert {
    _events: Vec<EventRevoker>,
    dialog: ContentDialog,
}

impl Drop for Alert {
    fn drop(&mut self) {
        let _ = self.dialog.Hide();
    }
}

/// The dialog's three places, each with the index of the alert's button in
/// it: primary, secondary, close.
fn places(buttons: &[AlertButton]) -> Option<[Option<usize>; 3]> {
    let close = buttons.iter().position(|b| b.role == ButtonRole::Cancel);
    let primary = buttons
        .iter()
        .position(|b| b.role == ButtonRole::Default)
        .or_else(|| (0..buttons.len()).find(|i| Some(*i) != close));
    let mut rest = (0..buttons.len()).filter(|i| Some(*i) != close && Some(*i) != primary);
    let secondary = rest.next();
    rest.next().is_none().then_some([primary, secondary, close])
}

/// Show an alert, after those the window has.
pub(crate) fn ask(
    session: &Rc<Session>,
    window: CoreWindow,
    request: Request,
    missing: &mut Vec<String>,
) -> Result<()> {
    if places(&request.buttons).is_none() {
        missing.push("an alert with this many buttons".into());
        return Ok(());
    }
    if let Some(window) = session.windows.borrow_mut().get_mut(&window.0) {
        window.alerts.push_back(request);
    }
    next(session, window)
}

fn next(session: &Rc<Session>, id: CoreWindow) -> Result<()> {
    let (request, root) = {
        let mut windows = session.windows.borrow_mut();
        let Some(window) = windows.get_mut(&id.0) else {
            return Ok(());
        };
        if window.alert.is_some() {
            return Ok(());
        }
        let Some(request) = window.alerts.pop_front() else {
            return Ok(());
        };
        (request, window.column.cast::<IUIElement>()?.XamlRoot()?)
    };
    let places = places(&request.buttons).expect("checked by `ask`");
    let dialog = ContentDialog::new()?;
    dialog.SetTitle(&boxed(&request.title))?;
    dialog
        .cast::<IContentControl>()?
        .SetContent(&boxed(&request.message))?;
    let title = |place: usize| places[place].map(|i| request.buttons[i].title.as_str());
    if let Some(title) = title(0) {
        dialog.SetPrimaryButtonText(title)?;
    }
    if let Some(title) = title(1) {
        dialog.SetSecondaryButtonText(title)?;
    }
    if let Some(title) = title(2) {
        dialog.SetCloseButtonText(title)?;
    }
    let default = |i: usize| request.buttons[i].role == ButtonRole::Default;
    // With no default button Return chooses nothing.
    dialog.SetDefaultButton(if places[0].is_some_and(default) {
        ContentDialogButton::Primary
    } else {
        ContentDialogButton::None
    })?;
    dialog.cast::<IUIElement>()?.SetXamlRoot(&root)?;
    let me = Rc::downgrade(session);
    let alert = request.id;
    let closed = dialog.Closed(handler!(move |args: ContentDialogClosedEventArgs| {
        let Some(me) = me.upgrade() else { return };
        let result = args.Result();
        let button = match result {
            Ok(ContentDialogResult::Primary) => places[0],
            Ok(ContentDialogResult::Secondary) => places[1],
            // The close button and Escape.
            _ => places[2],
        };
        let gone = me
            .windows
            .borrow_mut()
            .get_mut(&id.0)
            .and_then(|w| w.alert.take());
        // Dropped later: its own handler is running.
        if let Some(gone) = gone {
            me.retire(gone);
        }
        me.emit(Event::AlertCompleted {
            id: alert,
            button,
            suppressed: false,
        });
        if let Err(e) = next(&me, id) {
            me.fail(super::app::error(e));
        }
    }))?;
    // The answer comes with `Closed`.
    let _ = dialog.ShowAsync()?;
    if let Some(window) = session.windows.borrow_mut().get_mut(&id.0) {
        window.alert = Some(Alert {
            _events: vec![closed],
            dialog,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(role: ButtonRole) -> AlertButton {
        AlertButton::new("b").role(role)
    }

    #[test]
    fn each_button_gets_a_place_of_its_own() {
        use ButtonRole::{Cancel, Default, Destructive};
        let of =
            |roles: &[ButtonRole]| places(&roles.iter().map(|r| button(*r)).collect::<Vec<_>>());
        assert_eq!(of(&[Default]), Some([Some(0), None, None]));
        assert_eq!(of(&[Cancel, Default]), Some([Some(1), None, Some(0)]));
        assert_eq!(of(&[Cancel]), Some([None, None, Some(0)]));
        assert_eq!(
            of(&[Destructive, Cancel, Default]),
            Some([Some(2), Some(0), Some(1)])
        );
        assert_eq!(of(&[Destructive, Destructive, Destructive]), None);
    }
}
