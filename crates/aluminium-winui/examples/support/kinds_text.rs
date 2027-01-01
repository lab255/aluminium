//! `text`: an edit is told in the call that makes it, and a write of the app's
//! that comes before its turn is held back, by the shell's account of it. From
//! outside nobody can hit that moment.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aluminium_core::protocol::{Event, Mutation, Prop, TextEdit, UntoldValues, WidgetId};
use aluminium_winui::bindings::*;
use aluminium_winui::handler;
use aluminium_winui::kinds::{number_input, text_input, Control, Tell};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_F10, VK_SHIFT};
use windows_core::Interface;

use super::desk;
use super::kinds_first::{pixels, place};
use super::probe::{named, tree_stage, wait};
use super::stage::{result, Stage};

fn check(what: &str, ok: bool, saw: impl std::fmt::Debug) -> bool {
    result(what, format!("{} {saw:?}", if ok { "ok" } else { "WRONG" }));
    ok
}

/// What a step of a number field goes on from after the core changed its range.
pub fn number() -> Result<(), Box<dyn std::error::Error>> {
    let (stage, root) = tree_stage("<Canvas @ x:Name='root'/>")?;
    let root: Canvas = named(&root, "root")?;
    stage.show();
    let id = WidgetId(1);
    let told = Rc::new(RefCell::new(Vec::new()));
    let out = told.clone();
    let made = number_input::make(id, Tell::new(move |event| out.borrow_mut().push(event)))?;
    let control = made.kind.clone();
    let element = control.element()?;
    root.cast::<IPanel>()?.Children()?.Append(&element)?;
    let mut good = true;
    let range = |max: f64| Prop::Range { min: 0.0, max };
    for (what, props, by, want) in [
        (
            "a new maximum",
            vec![range(10.0), Prop::Value(9.0), range(5.0)],
            -1.0,
            4.0,
        ),
        (
            "a value past it",
            vec![range(5.0), Prop::Value(9.0)],
            -1.0,
            4.0,
        ),
        (
            "a value below it",
            vec![range(5.0), Prop::Value(-9.0)],
            1.0,
            1.0,
        ),
    ] {
        for prop in props {
            control.set(prop)?;
        }
        wait(100);
        let step = control.stepped(by, None);
        let is_it = step == Some(Event::ValueChanged { id, value: want });
        good &= check(&format!("a step after {what}"), is_it, step);
    }
    let said = told.take();
    good &= check("none of it is told", said.is_empty(), said);

    // 40, 70, a step down and 7 wait in the queue, and the app answers the 40
    // with a range up to 20. It hears each as the user gave it, and the step
    // from inside the range.
    control.set(range(100.0))?;
    control.set(Prop::Value(5.0))?;
    wait(100);
    let number = element.cast::<INumberBox>()?;
    let value = |value: f64| Event::ValueChanged { id, value };
    for to in [40.0, 70.0, 7.0] {
        number.SetValue(to)?;
    }
    let said = told.take();
    let want = [40.0, 70.0, 7.0].map(value);
    good &= check("three values are told", said == want, &said);
    let [first, second, last] = want;
    control.told(&first);
    control.set(range(20.0))?;
    control.told(&second);
    let step = control.stepped(-1.0, None);
    let is_it = step == Some(value(19.0));
    good &= check("a step in the new range", is_it, step);
    control.told(&last);
    let step = control.stepped(1.0, None);
    good &= check("and after the last value", step == Some(value(8.0)), step);
    let said = told.take();
    good &= check("no more is told", said.is_empty(), said);

    // The app gives it a menu and takes it away, twice. Then the field's own
    // comes up again, and the content, which would tell the app, hears nothing.
    let asked = Rc::new(Cell::new(0));
    let count = asked.clone();
    let ui = root.cast::<IUIElement>()?;
    let _asked = ui.ContextRequested(handler!(move || count.set(count.get() + 1)))?;
    for (what, on, heard, shown) in [
        ("at first", None, 0, true),
        ("with the app's menu", Some(true), 1, false),
        ("without it again", Some(false), 0, true),
        ("with it again", Some(true), 1, false),
        ("and without", Some(false), 0, true),
    ] {
        // Said twice, it is the same.
        for on in on.into_iter().chain(on) {
            control.set(Prop::ContextMenu(on))?;
        }
        asked.set(0);
        element
            .cast::<IUIElement>()?
            .Focus(FocusState::Programmatic)?;
        wait(200);
        desk::key_with(VK_F10, Some(VK_SHIFT));
        wait(500);
        let open = VisualTreeHelper::GetOpenPopupsForXamlRoot(&ui.XamlRoot()?)?;
        let open = (&open).into_iter().count() > 0;
        let saw = (asked.get(), open);
        let is_it = saw == (heard, shown);
        good &= check(&format!("its own menu, {what}"), is_it, saw);
        if open {
            desk::key_with(VK_ESCAPE, None);
            wait(300);
        }
    }
    let said = told.take();
    good &= check("a menu is nothing it tells", said.is_empty(), said);
    match good {
        true => Ok(()),
        false => Err("something is wrong".into()),
    }
}

pub fn text() -> Result<(), Box<dyn std::error::Error>> {
    let (stage, root) = tree_stage("<Canvas @ x:Name='root' Background='#FF80C080'/>")?;
    let root: Canvas = named(&root, "root")?;
    stage.show();
    let id = WidgetId(1);
    let told = Rc::new(RefCell::new(Vec::new()));
    // As the shell has it.
    let untold = Rc::new(RefCell::new(UntoldValues::default()));
    let tell = {
        let (told, untold) = (told.clone(), untold.clone());
        Tell::new(move |event| {
            untold.borrow_mut().queued(&event);
            told.borrow_mut().push(event);
        })
    };
    let made = text_input::make(id, tell)?;
    let control = made.kind.clone();
    let element = control.element()?;
    let sized = element.cast::<IFrameworkElement>()?;
    sized.SetWidth(200.0)?;
    root.cast::<IPanel>()?.Children()?.Append(&element)?;
    let field: ITextBox = element.cast()?;
    let write = |text: &str| {
        let prop = Prop::Text(text.into());
        let write = Mutation::SetProp { id, prop };
        let held = untold.borrow_mut().holds_back(&write);
        match write {
            Mutation::SetProp { prop, .. } if !held => control.set(prop).map(|_| ()),
            _ => Ok(()),
        }
    };
    let mut good = true;

    write("ab")?;
    wait(300);
    let said = told.take();
    good &= check("a write is not told", said.is_empty(), said);

    // `TextChanged` comes in a later turn.
    for (typed, wrote) in [("xab", "the app's"), ("yxab", "yxab")] {
        field.SetText(typed)?;
        let edit = TextEdit::new(id, typed);
        let said = told.take();
        let want = [Event::TextEdited(edit.clone())];
        good &= check("it is told at once", said == want, said);
        write(wrote)?;
        let said = told.take();
        good &= check("the write tells nothing", said.is_empty(), said);
        good &= check("and is left out", field.Text()? == typed, field.Text()?);
        wait(300);
        let said = told.take();
        good &= check("XAML's own word for it is dropped", said.is_empty(), said);
        let turn = control.telling(edit, false).expect("it is told");
        let mut turn = Event::TextEdited(turn);
        let shows = untold.borrow_mut().told(&mut turn);
        good &= check("nothing is to be applied", shows.is_none(), shows);
        let says = matches!(&turn, Event::TextEdited(edit) if edit.discarded_text);
        good &= check("its turn says so", says, turn);
    }
    write("next")?;
    good &= check(
        "the next write counts",
        field.Text()? == "next",
        field.Text()?,
    );
    wait(300);
    let said = told.take();
    good &= check("and is not told", said.is_empty(), said);
    drop(made);
    good &= borderless(&stage, &root)?;
    match good {
        true => Ok(()),
        false => Err("something is WRONG".into()),
    }
}

/// `Borderless`: nothing of the box shows, whatever state the field is in; the
/// field beside it shows that the places are the right ones.
fn borderless(stage: &Stage, root: &Canvas) -> Result<bool, Box<dyn std::error::Error>> {
    let ground = [0x80, 0xc0, 0x80];
    let mut good = true;
    for (plain, y) in [(false, 100), (true, 200)] {
        let made = text_input::make(WidgetId(2), Tell::new(|_| {}))?;
        let element = made.kind.element()?;
        made.kind.set(Prop::Text("ab".into()))?;
        if plain {
            made.kind.set(Prop::Borderless(true))?;
        }
        place(root, &element, [40.0, f64::from(y), 200.0, 32.0])?;
        let inside = desk::to_screen(stage.hwnd, 150, y + 16);
        let outside = desk::to_screen(stage.hwnd, 400, 40);
        for state in ["at rest", "under the pointer", "with the focus", "disabled"] {
            match state {
                "under the pointer" => desk::move_to(inside),
                "with the focus" => desk::click(inside),
                "disabled" => element.cast::<IControl>()?.SetIsEnabled(false)?,
                _ => desk::move_to(outside),
            }
            wait(500);
            // Its bottom line, and the fill beside the text.
            let at = pixels(stage, &[(150, y + 31), (150, y + 8)])?;
            let ok = match plain {
                true => at == [ground; 2],
                false => at.iter().all(|at| *at != ground),
            };
            let which = if plain { "no box" } else { "a box" };
            good &= check(&format!("{which} {state}"), ok, at);
            if state == "with the focus" {
                let has = element.cast::<IUIElement>()?.FocusState()? != FocusState::Unfocused;
                good &= check("the click gave it the focus", has, has);
            }
        }
    }
    Ok(good)
}
