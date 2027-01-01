//! For `content_probe`: `driver`. The test driver (`WinUiTestDriver`), which
//! works the widgets by their automation peers, by keys and by real input, can
//! do nothing that the user could not.

use aluminium_core::inspect::{BackendTestDriver, NativeAction as A};
use aluminium_core::protocol::{PointerButton, PointerMask, WidgetId, WidgetKind as K, WindowId};
use aluminium_winui::WinUiTestDriver;
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
};

use super::*;

const WINDOW: WindowId = WindowId(1);
const SOON: Duration = Duration::from_millis(150);

/// What the app does next.
static WAY: Mutex<Option<&str>> = Mutex::new(None);

/// One of each kind that the driver can work, all of them as the app does next.
fn view() -> View {
    let way = signal("usable");
    interval(10, move || match WAY.lock().unwrap().take() {
        Some("dialog") => {
            let ok = AlertButton::new("OK").role(ButtonRole::Default);
            aluminium::show_alert(AlertOptions::new("Wait").button(ok), |_| {});
        }
        Some(to) => way.set(to),
        None => {}
    })
    .detach();
    let (check, switch) = (signal(false), signal(false));
    let (radio, select) = (signal(0), signal(0));
    let (slider, number) = (signal(5.0), signal(5.0));
    let text = || signal(String::from("one"));
    let (line, area, secret) = (text(), text(), text());
    let is = move |what: &str| way.with(|way| *way == what);
    let (off, away) = (move || !is("disabled"), move || is("hidden"));
    let three = || ["One", "Two", "Three"];
    macro_rules! each {
        ($($made:expr),* $(,)?) => {
            Column::new()
                .spacing(6.0)
                $(.child($made.control_style(ControlStyle::Native).enabled(off).hidden(away)))*
        };
    }
    let all = each![
        Button::new("Press").on_click(|| say("clicked")),
        Checkbox::new("Check").bind(check),
        Switch::new().bind(switch),
        RadioGroup::new(three()).bind(radio),
        Select::new(three()).bind(select),
        Slider::new(0.0, 10.0).step(1.0).bind(slider),
        NumberInput::new(0.0, 10.0).step(1.0).bind(number),
        TextInput::new().bind(line).on_submit(|| say("submitted")),
        SecureInput::new().bind(secret),
    ];
    Column::new()
        .padding(20.0)
        .spacing(6.0)
        .child(
            all.child(
                TextArea::new()
                    .height(40.0)
                    .bind(area)
                    .enabled(off)
                    .hidden(away),
            )
            .child(
                Surface::new()
                    .on_click(|| say("clicked the card"))
                    .width(80.0)
                    .height(24.0)
                    .hidden(away),
            ),
        )
        .into()
}

/// What the user can do with each kind.
fn actions(kind: K) -> Vec<A> {
    let text = || A::SetText("two".into());
    let mut all = match kind {
        K::Button => vec![A::Click],
        K::Checkbox | K::Switch => vec![A::Toggle],
        K::RadioGroup | K::Select => vec![A::Select(1), A::Select(2)],
        K::Slider => vec![A::SetValue(7.0), A::Step(true)],
        K::NumberInput => vec![A::SetValue(7.0), A::Step(true), A::SetText("3".into())],
        K::TextInput => vec![text(), A::Submit],
        K::SecureInput | K::TextArea => vec![text()],
        _ => return Vec::new(),
    };
    all.push(A::Focus);
    all
}

/// What each widget has, and the app has heard.
fn state(d: &WinUiTestDriver) -> Vec<String> {
    let read = |id: &WidgetId| {
        let s = d.snapshot(*id)?;
        Some(format!(
            "{id} {:?} {:?} {:?} {:?} {:?} {}",
            s.kind, s.text, s.checked, s.value, s.selected, s.focused
        ))
    };
    let mut all: Vec<_> = d.widgets().iter().filter_map(read).collect();
    all.extend(SAID.lock().unwrap().iter().cloned());
    all
}

/// Whatever a wrong action would do has been done.
pub(super) fn settle(d: &mut WinUiTestDriver) {
    let until = Instant::now() + SOON;
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        d.pump(left);
    }
}

/// The app does `way`, and it shows.
fn go(d: &mut WinUiTestDriver, way: &'static str, shows: impl Fn(&WinUiTestDriver) -> bool) {
    *WAY.lock().unwrap() = Some(way);
    let until = Instant::now() + Duration::from_secs(5);
    while !shows(d) && Instant::now() < until {
        d.pump(Duration::from_millis(50));
    }
    check(&format!("the app does it: {way}"), shows(d), ());
}

/// The pointer goes to the same place of a window that has just moved.
fn moved() {
    let view = || {
        Column::new()
            .padding(16.0)
            .child(
                Surface::new()
                    .width(100.0)
                    .height(100.0)
                    .on_pointer_events(PointerMask::ALL, |e| {
                        say(format!("{:?} {},{}", e.phase, e.x, e.y))
                    }),
            )
            .into()
    };
    let app = App::new().window(Window::new("Content", view).size(360.0, 400.0));
    let mut d = WinUiTestDriver::new(app).expect("a driver");
    settle(&mut d);
    let hwnd = d.window_hwnd(WINDOW).expect("the window");
    let mut wrong = Vec::new();
    // Without a wait for the move about one in sixteen is wrong.
    for turn in 0..60 {
        let _ = d.pointer_move(WINDOW, 200.0, 300.0, Modifiers::NONE);
        d.pump(Duration::from_millis(20));
        SAID.lock().unwrap().clear();
        let by = if turn % 2 == 0 { 30 } else { -30 };
        let mut at = RECT::default();
        // SAFETY: plain calls on a window of ours.
        unsafe {
            let _ = GetWindowRect(hwnd, &mut at);
            let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            let _ = SetWindowPos(hwnd, None, at.left, at.top + by, 0, 0, flags);
        }
        let done = d.pointer_move(WINDOW, 66.0, 66.0, Modifiers::NONE);
        d.pump(Duration::from_millis(50));
        let heard = SAID.lock().unwrap().clone();
        if done.is_err() || heard != ["Move 50,50"] {
            wrong.push((turn, done, heard));
        }
    }
    check(
        "the pointer finds a window that moved",
        wrong.is_empty(),
        &wrong,
    );
    SAID.lock().unwrap().clear();
}

pub fn driver() {
    moved();
    let app = App::new().window(Window::new("Content", view).size(360.0, 620.0));
    let mut d = WinUiTestDriver::new(app).expect("a driver");
    settle(&mut d);
    let widgets: Vec<(WidgetId, K)> = d
        .widgets()
        .into_iter()
        .filter_map(|id| Some((id, d.snapshot(id)?.kind)))
        .collect();
    let all: Vec<(WidgetId, K, A)> = widgets
        .iter()
        .flat_map(|(id, kind)| actions(*kind).into_iter().map(|a| (*id, *kind, a)))
        .collect();
    let card = widgets.iter().rev().find(|(_, kind)| *kind == K::Surface);
    let (card, _) = *card.expect("the card");
    let button = widgets.iter().find(|(_, kind)| *kind == K::Button);
    let (button, _) = *button.expect("the button");
    check("there is one of each kind", all.len() == 26, all.len());

    for (id, kind, action) in &all {
        let before = state(&d);
        let done = d.try_perform(*id, action.clone());
        settle(&mut d);
        let what = format!("{action:?} of a {kind:?} the user can work");
        check(&format!("{what} is done"), done.is_ok(), done);
        let changed = match action {
            A::Focus => d.snapshot(*id).is_some_and(|s| s.focused),
            _ => state(&d) != before,
        };
        check(&format!("{what} changes something"), changed, changed);
    }
    let before = state(&d);
    let done = d.try_perform(card, A::Click);
    settle(&mut d);
    let heard = state(&d).len() - before.len();
    check("the card is clicked", heard == 1, (done, heard));

    let middle = |d: &WinUiTestDriver, id| {
        let frame = d.window_frame(id).expect("a place");
        (frame.x + frame.width / 2.0, frame.y + frame.height / 2.0)
    };
    let at = middle(&d, button);
    let blocked = |d: &mut WinUiTestDriver, way: &str, clicks_card: bool| {
        settle(d);
        let before = state(d);
        for (id, kind, action) in &all {
            let done = d.try_perform(*id, action.clone());
            check(
                &format!("{way}, {action:?} of a {kind:?} is refused"),
                done.is_err(),
                done,
            );
        }
        for (id, kind) in &widgets {
            if matches!(kind, K::TextInput | K::SecureInput | K::TextArea) {
                let done = d.compose_text(*id, "ka");
                check(
                    &format!("{way}, composing in a {kind:?} is refused"),
                    done.is_err(),
                    done,
                );
            }
            if *kind == K::Slider {
                let done = d.adjust_accessibility(*id, 2.0);
                check(
                    &format!("{way}, {kind:?} set from outside is refused"),
                    done.is_err(),
                    done,
                );
            }
        }
        if !clicks_card {
            let done = d.try_perform(card, A::Click);
            check(
                &format!("{way}, a click on the card is refused"),
                done.is_err(),
                done,
            );
        }
        settle(d);
        let after = state(d);
        check(
            &format!("{way}, nothing has changed"),
            after == before,
            &after,
        );
    };
    // The app cannot disable a surface.
    for (to, clicks_card) in [("disabled", true), ("hidden", false)] {
        // The one that has the focus loses it with that.
        let _ = d.try_perform(card, A::Click);
        go(&mut d, to, |d| {
            let button = d.snapshot(button);
            button.is_some_and(|s| if to == "hidden" { s.hidden } else { !s.enabled })
        });
        blocked(&mut d, to, clicks_card);
        // The real pointer, where the button is or was.
        let before = state(&d);
        for press in [true, false] {
            let (x, y) = at;
            let button = aluminium_core::inspect::PointerPress::new(PointerButton::Primary);
            let done = match press {
                true => d.pointer_down(WINDOW, x, y, button),
                false => d.pointer_up(WINDOW, x, y, button),
            };
            check(
                &format!("{to}, the pointer gets there, {press}"),
                done.is_ok(),
                done,
            );
        }
        settle(&mut d);
        check(
            &format!("{to}, the button is not clicked"),
            state(&d) == before,
            (),
        );
        go(&mut d, "usable", |d| {
            let button = d.snapshot(button);
            button.is_some_and(|s| s.enabled && !s.hidden)
        });
        let done = d.try_perform(button, A::Click);
        check(
            &format!("{to} no more, it can be clicked"),
            done.is_ok(),
            done,
        );
    }

    d.hold_next_alert();
    go(&mut d, "dialog", |d| !d.alert_titles(WINDOW).is_empty());
    blocked(&mut d, "behind a dialog", false);
}
