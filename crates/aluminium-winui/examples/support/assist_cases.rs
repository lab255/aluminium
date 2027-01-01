//! For `content_probe`: `rows-asked`. What assistive technology may ask of a
//! surface (`AccessibilityActions`), and what it is refused.

use aluminium::view::{ModalOverlay, OverlayHandle, OverlayPlacement};
use aluminium_core::components::content::{BuildRows, List, ListRow};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::protocol::{
    AccessibilityRole, Event, Key, Modifiers, Rect, WidgetId, WidgetKind,
};
use aluminium_core::{AccessibilityAction as Action, AccessibilityActions as Actions};
use aluminium_winui::WinUiTestDriver;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use windows::Win32::UI::Accessibility::*;

use super::driver_cases::settle;
use super::*;

/// What the app does next, whatever the user can do.
static WAY: Mutex<Option<&str>> = Mutex::new(None);

/// The app's answer to an action of `changes` is to offer no press any more.
static WITHDRAWS: AtomicBool = AtomicBool::new(false);

fn own(
    id: &'static str,
    actions: impl Fn() -> Actions + 'static,
    then: impl Fn() + 'static,
) -> Surface {
    Surface::new()
        .width(200.0)
        .height(24.0)
        .a11y_role(AccessibilityRole::ListItem)
        .a11y_actions(actions, move |action| {
            say(format!("{id} {action:?}"));
            then();
        })
        .child(Text::new(id))
        .test_id(id)
}

fn view() -> View {
    let open: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let offered = signal(Actions::PRESS);
    interval(10, move || match WAY.lock().unwrap().take() {
        Some("open") => {
            let dialog = || Button::new("Close").into();
            let shown = ModalOverlay::new(OverlayPlacement::Center, dialog).show();
            open.borrow_mut().replace(shown);
        }
        Some("select") => offered.set(Actions::SELECT),
        Some(_) => {
            if let Some(shown) = open.borrow_mut().take() {
                shown.close();
            }
        }
        None => {}
    })
    .detach();
    let picked = signal(None::<&str>);
    let row = |name: &&'static str| ListRow::new(*name).disabled(*name == "c").test_id(*name);
    let list = List::new(|| vec!["a", "b", "c"], |name| *name, row)
        .build_rows(BuildRows::All)
        .selection(picked)
        .on_activate(|names| say(format!("opened {}", names.join(" "))));
    let withdraw = move || {
        if WITHDRAWS.swap(false, Ordering::SeqCst) {
            offered.set(Actions::SELECT);
        }
    };
    Column::new()
        .padding(20.0)
        .gap(8.0)
        .child(Button::new("Before").control_style(ControlStyle::Native))
        .child(Text::dynamic(move || format!("picked {:?}", picked.get())))
        .child(list)
        .child(own("changes", move || offered.get(), withdraw).on_click(|| say("clicked")))
        .child(own("several", || Actions::EXTEND, || ()).a11y_selected(|| true))
        .into()
}

fn said() -> Vec<String> {
    std::mem::take(&mut *SAID.lock().unwrap())
}

/// The element `id` for another program, here in the app's own thread: what it asks
/// for has its turn when the driver pumps.
fn element(id: &str) -> IUIAutomationElement {
    let automation = desk::automation().unwrap();
    // SAFETY: a UI Automation client of a window of this thread.
    let root = unsafe { automation.ElementFromHandle(window("Content").unwrap()) };
    desk::find(&automation, &root.unwrap(), id).unwrap()
}

pub fn asked() {
    let window = Window::new("Content", view).size(420.0, 420.0);
    let mut d = WinUiTestDriver::new(App::new().window(window)).expect("a driver");
    settle(&mut d);
    // The smallest surface round the text `name`.
    let named = |d: &WinUiTestDriver, name: &str| -> WidgetId {
        let all: Vec<_> = (d.widgets().into_iter())
            .filter_map(|id| Some((id, d.snapshot(id)?, d.window_frame(id)?)))
            .collect();
        let text = (all.iter()).find(|(_, s, _)| s.text.as_deref() == Some(name));
        let (_, _, text) = text.unwrap_or_else(|| panic!("no {name}"));
        let (x, y) = (text.x + text.width / 2.0, text.y + text.height / 2.0);
        let round = all.iter().filter(|(_, s, at)| {
            let within = (at.x..at.x + at.width).contains(&x);
            s.kind == WidgetKind::Surface && within && (at.y..at.y + at.height).contains(&y)
        });
        let area = |at: &Rect| at.width * at.height;
        let round = round.min_by(|a, b| area(&a.2).total_cmp(&area(&b.2)));
        round.unwrap_or_else(|| panic!("nothing round {name}")).0
    };
    let picked = |d: &WinUiTestDriver| {
        let texts = d
            .widgets()
            .into_iter()
            .filter_map(|id| d.snapshot(id)?.text);
        texts.into_iter().find(|text| text.starts_with("picked"))
    };
    let go = |d: &mut WinUiTestDriver, way: &'static str| {
        *WAY.lock().unwrap() = Some(way);
        let until = Instant::now() + Duration::from_secs(5);
        while WAY.lock().unwrap().is_some() && Instant::now() < until {
            d.pump(Duration::from_millis(20));
        }
        settle(d);
    };
    // What comes of `action` on `of`: `None` if it is refused.
    let ask = |d: &mut WinUiTestDriver, of: &str, action: Action| {
        said();
        let done = d.perform_accessibility(named(d, of), action);
        settle(d);
        println!("{action:?} of {of}: {done:?}");
        let heard = said();
        match done {
            Ok(()) => Some(heard),
            Err(_) => {
                check("what is refused does nothing", heard.is_empty(), heard);
                None
            }
        }
    };

    let button = d.widgets().into_iter().find(|id| {
        let is = d.snapshot(*id).map(|s| s.kind);
        is == Some(WidgetKind::Button)
    });
    let button = button.expect("a button");
    let _ = d.try_perform(button, NativeAction::Focus);
    settle(&mut d);
    let content = d.window_of(button).expect("its window");
    let _ = d.send_key(content, Key::Tab, Modifiers::NONE);
    settle(&mut d);
    let list = d.focused();
    check(
        "Tab goes to the list",
        list.is_some_and(|id| id != button),
        list,
    );
    let _ = d.try_perform(button, NativeAction::Focus);
    settle(&mut d);
    check("and back", d.focused() == Some(button), d.focused());
    // SAFETY: a UI Automation client.
    let done = unsafe { element("b").SetFocus() };
    settle(&mut d);
    check("a row may have the focus", done.is_ok(), done);
    check("its list has it then", d.focused() == list, d.focused());
    let _ = d.try_perform(button, NativeAction::Focus);
    settle(&mut d);
    let heard = ask(&mut d, "b", Action::Select);
    check("selecting opens nothing", heard == Some(vec![]), heard);
    let is = picked(&d);
    check(
        "it is selected",
        is.as_deref() == Some("picked Some(\"b\")"),
        is,
    );
    check("the focus stays", d.focused() == Some(button), d.focused());
    let heard = ask(&mut d, "a", Action::AddToSelection);
    check("not one more where one is", heard.is_none(), heard);
    let heard = ask(&mut d, "b", Action::AddToSelection);
    check("nothing to do", heard == Some(vec![]), heard);
    let heard = ask(&mut d, "a", Action::RemoveFromSelection);
    check("nor to take away", heard == Some(vec![]), heard);
    let heard = ask(&mut d, "a", Action::Press);
    check(
        "a press opens it",
        heard == Some(vec!["opened a".into()]),
        heard,
    );
    let is = picked(&d);
    check(
        "and selects it",
        is.as_deref() == Some("picked Some(\"a\")"),
        is,
    );
    check(
        "the list has the focus",
        d.focused() != Some(button),
        d.focused(),
    );

    let heard = ask(&mut d, "several", Action::AddToSelection);
    let want = Some(vec!["several AddToSelection".into()]);
    check("offered, it is asked for anyway", heard == want, heard);
    let heard = ask(&mut d, "several", Action::RemoveFromSelection);
    let want = Some(vec!["several RemoveFromSelection".into()]);
    check("taken away", heard == want, heard);
    for (of, action) in [
        ("several", Action::Press),
        ("several", Action::Select),
        ("c", Action::Press),
        ("c", Action::Select),
    ] {
        let heard = ask(&mut d, of, action);
        check(
            &format!("{action:?} of {of} is refused"),
            heard.is_none(),
            heard,
        );
    }

    let heard = ask(&mut d, "changes", Action::Press);
    let want = Some(vec!["changes Press".into()]);
    check("the press it offers, and no click", heard == want, heard);
    go(&mut d, "open");
    let heard = ask(&mut d, "changes", Action::Press);
    check("behind a dialog it is refused", heard.is_none(), heard);
    let heard = ask(&mut d, "b", Action::Select);
    check("a row too", heard.is_none(), heard);
    go(&mut d, "close");

    // Two presses in one turn, both offered. The answer to the first ends that.
    let press: IUIAutomationInvokePattern =
        // SAFETY: a UI Automation client.
        unsafe { element("changes").GetCurrentPattern(UIA_InvokePatternId) }
            .and_then(|press| press.cast())
            .unwrap();
    WITHDRAWS.store(true, Ordering::SeqCst);
    said();
    d.take_events();
    // SAFETY: as before.
    let done = unsafe { [press.Invoke(), press.Invoke()] };
    check(
        "two presses are taken",
        done.iter().all(Result::is_ok),
        done,
    );
    check("none had its turn yet", said().is_empty(), ());
    settle(&mut d);
    let heard = said();
    check("one is for the app", heard == ["changes Press"], heard);
    // The core would not pass it on either.
    let mut told = d.take_events();
    told.retain(|event| matches!(event, Event::AccessibilityAction { .. }));
    check("nor is the core told of the other", told.len() == 1, told);
    go(&mut d, "select");
    let heard = ask(&mut d, "changes", Action::Press);
    let want = Some(vec!["clicked".into()]);
    check("no press offered: its click", heard == want, heard);
    let heard = ask(&mut d, "changes", Action::Select);
    let want = Some(vec!["changes Select".into()]);
    check("what it offers by now", heard == want, heard);
}
