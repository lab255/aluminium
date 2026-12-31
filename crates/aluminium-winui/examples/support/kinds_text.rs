//! `text`: a write of the app's that comes when the field has an edit XAML has
//! not told of. From outside nobody can hit that moment.

use std::cell::RefCell;
use std::rc::Rc;

use aluminium_core::protocol::{Event, Prop, TextEdit, WidgetId};
use aluminium_winui::bindings::*;
use aluminium_winui::kinds::{text_input, Control, Tell};
use windows_core::Interface;

use super::desk;
use super::kinds_first::{pixels, place};
use super::probe::{named, tree_stage, wait};
use super::stage::{result, Stage};

fn check(what: &str, ok: bool, saw: impl std::fmt::Debug) -> bool {
    result(what, format!("{} {saw:?}", if ok { "ok" } else { "WRONG" }));
    ok
}

pub fn text() -> Result<(), Box<dyn std::error::Error>> {
    let (stage, root) = tree_stage("<Canvas @ x:Name='root' Background='#FF80C080'/>")?;
    let root: Canvas = named(&root, "root")?;
    stage.show();
    let id = WidgetId(1);
    let told = Rc::new(RefCell::new(Vec::new()));
    let tell = {
        let told = told.clone();
        Tell::new(move |event| told.borrow_mut().push(event))
    };
    let made = text_input::make(id, tell, Rc::new(|| {}))?;
    let control = made.kind.clone();
    let element = control.element()?;
    let sized = element.cast::<IFrameworkElement>()?;
    sized.SetWidth(200.0)?;
    root.cast::<IPanel>()?.Children()?.Append(&element)?;
    let field: ITextBox = element.cast()?;
    let write = |text: &str| control.set(Prop::Text(text.into())).map(|_| ());
    let mut good = true;

    write("ab")?;
    wait(300);
    let said = told.take();
    good &= check("a write is not told", said.is_empty(), said);

    // The field changes at once; `TextChanged` comes in a later turn.
    for (typed, wrote) in [("xab", "the app's"), ("yxab", "yxab")] {
        field.SetText(typed)?;
        let said = told.take();
        good &= check("XAML has not told of it", said.is_empty(), said);
        write(wrote)?;
        let edit = TextEdit::new(id, typed);
        let said = told.take();
        let want = [Event::TextEdited(edit.clone())];
        good &= check("the write tells of it first", said == want, said);
        good &= check("and is left out", field.Text()? == typed, field.Text()?);
        wait(300);
        let said = told.take();
        good &= check("XAML's own word for it is dropped", said.is_empty(), said);
        let turn = control.telling(edit, false).expect("it is told");
        good &= check("its turn says so", turn.discarded_text, turn);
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
        let made = text_input::make(WidgetId(2), Tell::new(|_| {}), Rc::new(|| {}))?;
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
