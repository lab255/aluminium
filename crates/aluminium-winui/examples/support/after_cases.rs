//! For `content_probe`: `after-dialog`. A field has the focus after a dialog or
//! an alert with what was selected, of every kind, WinUI's own or drawn.

use aluminium_core::inspect::{BackendTestDriver, NativeAction as A};
use aluminium_core::protocol::{Key, WidgetId, WidgetKind as K, WindowId};
use aluminium_core::{show_alert, AlertButton, AlertOptions};
use aluminium_winui::WinUiTestDriver;
use std::cell::RefCell;
use std::rc::Rc;

use super::driver_cases::settle;
use super::*;

/// What the app does next, whatever the user can do.
static WAY: Mutex<Option<&str>> = Mutex::new(None);

/// A text area is always the platform's own.
const ALL: [(K, ControlStyle); 5] = [
    (K::TextInput, ControlStyle::Native),
    (K::SecureInput, ControlStyle::Native),
    (K::TextArea, ControlStyle::Native),
    (K::TextInput, ControlStyle::Themed),
    (K::SecureInput, ControlStyle::Themed),
];

fn view() -> View {
    let open: Rc<RefCell<Option<aluminium::view::OverlayHandle>>> = Rc::default();
    interval(10, move || match WAY.lock().unwrap().take() {
        Some("dialog") => {
            let inside = || TextInput::new().into();
            let place = aluminium::view::OverlayPlacement::Center;
            let shown = aluminium::view::ModalOverlay::new(place, inside).show();
            open.borrow_mut().replace(shown);
        }
        Some(panel @ ("panel" | "panel with a field")) => {
            let field = panel != "panel";
            let inside = move || match field {
                true => TextInput::new().bind(signal("a name".into())).into(),
                false => Text::new("Notice").into(),
            };
            open.borrow_mut().replace(Popover::new(inside).show());
        }
        Some("alert") => {
            let button = AlertButton::new("Ok").role(ButtonRole::Default);
            show_alert(AlertOptions::new("Sure?").button(button), |_| ());
        }
        Some(_) => {
            if let Some(shown) = open.borrow_mut().take() {
                shown.close();
            }
        }
        None => {}
    })
    .detach();
    let fields = ALL.into_iter().map(|(kind, style)| -> View {
        match kind {
            K::TextInput => TextInput::new().control_style(style).on_input(say).into(),
            K::SecureInput => SecureInput::new().control_style(style).on_input(say).into(),
            _ => TextArea::new().height(50.0).on_input(say).into(),
        }
    });
    let column = Column::new().padding(20.0).gap(8.0);
    fields
        .fold(column, |column, field| column.child(field))
        .into()
}

fn go(d: &mut WinUiTestDriver, way: &'static str) {
    *WAY.lock().unwrap() = Some(way);
    let until = Instant::now() + Duration::from_secs(5);
    while WAY.lock().unwrap().is_some() && Instant::now() < until {
        d.pump(Duration::from_millis(20));
    }
    settle(d);
}

pub fn after_dialog() {
    let window = Window::new("Content", view).size(420.0, 460.0);
    let app = App::new().window(window);
    let mut d = WinUiTestDriver::new(app).expect("a driver");
    settle(&mut d);
    let of = |d: &WinUiTestDriver, kind: K| -> Vec<WidgetId> {
        let all = d.widgets().into_iter();
        all.filter(|id| d.snapshot(*id).is_some_and(|s| s.kind == kind))
            .collect()
    };
    for (kind, style) in ALL {
        let nth = usize::from(style != ControlStyle::Native);
        let field = of(&d, kind)[nth];
        for what in ["dialog", "alert", "panel", "panel with a field"] {
            let name = format!("{kind:?} {style:?} after a {what}");
            let _ = d.try_perform(field, A::SetText("abcdef".into()));
            let _ = d.try_perform(field, A::Focus);
            settle(&mut d);
            let key = |d: &mut WinUiTestDriver, key, with| {
                let done = d.send_key(WindowId(1), key, with);
                check(&format!("{name}: {key:?} is pressed"), done.is_ok(), done);
                settle(d);
            };
            key(&mut d, Key::End, Modifiers::NONE);
            key(&mut d, Key::ArrowLeft, Modifiers::NONE);
            for _ in 0..2 {
                key(&mut d, Key::ArrowLeft, Modifiers::SHIFT);
            }
            if what == "alert" {
                d.respond_to_next_alert(Some(0));
                go(&mut d, what);
            } else {
                go(&mut d, what);
                let had = d.focused();
                check(&format!("{name}: left"), had != Some(field), had);
                go(&mut d, "close");
            }
            settle(&mut d);
            check(
                &format!("{name}: focus"),
                d.focused() == Some(field),
                d.focused(),
            );
            SAID.lock().unwrap().clear();
            key(&mut d, Key::Delete, Modifiers::NONE);
            let heard = std::mem::take(&mut *SAID.lock().unwrap());
            check(&format!("{name}: selection"), heard == ["abcf"], heard);
        }
    }
}
