//! Fonts and figures of a `Text` in the real content, for `content_probe`: `fonts`,
//! and of the controls that are XAML's: `kinds-fonts`.
//! How wide a text is drawn tells its font: the core knows it from the font's own
//! numbers.

use std::path::PathBuf;

use aluminium::fonts::{register_font, FontSource};
use aluminium::protocol::{HeuristicMeasurer, TextMeasurer, TextStyle};
use aluminium_core::font_fixture;
use windows::Win32::UI::Accessibility::{IUIAutomationTextPattern, UIA_TextPatternId};

use super::*;

const SIZE: f32 = 20.0;
const TEXT: &str = "Hamburgefonstiv, quickly";
const ONES: &str = "1111111111";
const NOUGHTS: &str = "0000000000";

/// What the driver asks the app for; 0 when it was done.
static ASK: AtomicU32 = AtomicU32::new(0);

/// Registered as files of one family, as one variable file, and only later.
const STATIC: &str = "Ours";
const VARIABLE: &str = "Ours, variable";
const LATER: &str = "Ours later";
/// Of a text that goes and comes back.
const AGAIN: &str = "Ours again";

fn bytes(family: &str, data: &'static [u8]) {
    let done = register_font(family, FontSource::bytes(data));
    check(&format!("{family} is registered"), done.is_ok(), done);
}

fn text(id: &'static str, text: &str, family: FontFamily) -> Text {
    Text::new(text)
        .font_size(SIZE)
        .font_family(family)
        .test_id(id)
}

fn view() -> View {
    let there = signal(true);
    interval(10, move || {
        match ASK.load(Ordering::SeqCst) {
            0 => return,
            1 => bytes(LATER, font_fixture!(face "Regular")),
            2 => bytes(LATER, font_fixture!(variable)),
            3 => there.set(false),
            _ => there.set(true),
        }
        ASK.store(0, Ordering::SeqCst);
    })
    .detach();
    let (ours, variable) = (FontFamily::named(STATIC), FontFamily::named(VARIABLE));
    let system = FontFamily::System;
    let even = Figures::Tabular;
    // A row each: a column would make them as wide as itself.
    let rows = [
        text("system", TEXT, system),
        text("regular", TEXT, ours),
        text("light", TEXT, ours).weight(FontWeight(300)),
        text("medium", TEXT, ours).weight(FontWeight::MEDIUM),
        text("bold", TEXT, ours).bold(),
        text("black", TEXT, ours).weight(FontWeight(900)),
        text("variable", TEXT, variable).weight(FontWeight(550)),
        text("mono", TEXT, FontFamily::Mono),
        text("nowhere", TEXT, FontFamily::named("Nowhere")),
        text("later", TEXT, FontFamily::named(LATER)),
        text("system ones", ONES, system),
        text("system noughts", NOUGHTS, system),
        text("system even ones", ONES, system).figures(even),
        text("system even noughts", NOUGHTS, system).figures(even),
        text("digits ones", ONES, FontFamily::MonoDigits),
        text("digits noughts", NOUGHTS, FontFamily::MonoDigits),
        text("our ones", ONES, ours),
        text("our noughts", NOUGHTS, ours),
        text("our even ones", ONES, variable).figures(even),
        text("our even noughts", NOUGHTS, variable).figures(even),
    ];
    let mut column = Column::new().padding(10.0).spacing(2.0);
    for row in rows {
        column = column.child(Row::new().child(row));
    }
    column
        .child(list_keyed(
            move || match there.get() {
                true => vec![()],
                false => vec![],
            },
            |_| 0,
            move |_, _| {
                Row::new()
                    .child(text("again", TEXT, FontFamily::named(AGAIN)).weight(FontWeight(650)))
                    .into()
            },
        ))
        .into()
}

/// How wide `text` is by the font's own numbers.
fn own(text: &str, family: &str, weight: u16) -> f64 {
    let mut style = TextStyle::new(SIZE);
    style.family = FontFamily::named(family);
    style.weight = FontWeight(weight);
    f64::from(HeuristicMeasurer.measure(text, &style, None).width)
}

/// The files of fonts that this process has made and not yet given back.
fn files() -> Vec<PathBuf> {
    files_of(std::process::id())
}

fn files_of(process: u32) -> Vec<PathBuf> {
    let ours = format!("aluminium-{process}-");
    let all = std::fs::read_dir(std::env::temp_dir()).unwrap();
    all.filter_map(|file| Some(file.ok()?.path()))
        .filter(|file| {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with(&ours)
        })
        .collect()
}

impl Driver {
    /// How wide the text of `id` is drawn, in points.
    fn text_width(&self, id: &str) -> f64 {
        let text: IUIAutomationTextPattern = self.pattern(id, UIA_TextPatternId);
        // SAFETY: a UI Automation client.
        let all = unsafe { text.DocumentRange() }.unwrap();
        let places = read_cases::places(&all);
        check(&format!("{id} is on one line"), places.len() == 1, &places);
        places.first().map_or(0.0, |place| place[2]) / self.scale()
    }

    /// Drawn as wide as `want`, by `part` of it at most more or less, and with
    /// just that room.
    fn is_wide(&self, id: &str, want: f64, part: f64) {
        let drawn = self.text_width(id);
        let good = (drawn - want).abs() <= want * part + 1.0;
        check(&format!("the width of {id}"), good, (drawn, want));
        let r = self.rect(id);
        let room = f64::from(r.right - r.left) / self.scale();
        let good = (-0.6..=2.0).contains(&(room - drawn));
        check(&format!("the room of {id}"), good, (room, drawn));
    }

    fn ask_fonts(&self, what: u32) {
        ASK.store(what, Ordering::SeqCst);
        let done = wait(|| ASK.load(Ordering::SeqCst) == 0);
        assert!(done, "{what} was not done");
        self.settle();
    }
}

pub fn fonts() {
    bytes(STATIC, font_fixture!(face "Regular"));
    bytes(STATIC, font_fixture!(face "Medium"));
    bytes(STATIC, font_fixture!(face "Bold"));
    bytes(VARIABLE, font_fixture!(variable));
    bytes(AGAIN, font_fixture!(variable));
    let app = App::new().window(Window::new("Content", view).size(420.0, 700.0));
    let done = run(app, WinUiBackend::new(), |d| {
        let system = d.text_width("system");
        // By the rule for weights; nothing is thickened, which would be wider.
        let faces = [
            ("light", 400),
            ("regular", 400),
            ("medium", 500),
            ("bold", 700),
            ("black", 700),
        ];
        for (id, weight) in faces {
            d.is_wide(id, own(TEXT, STATIC, weight), 0.003);
        }
        // WinUI has its own rule for the optical size.
        d.is_wide("variable", own(TEXT, VARIABLE, 550), 0.04);
        d.is_wide("again", own(TEXT, AGAIN, 650), 0.04);
        d.is_wide("nowhere", system, 0.0);
        d.is_wide("later", system, 0.0);
        let mono = d.text_width("mono") / TEXT.len() as f64;
        let good = (10.0..=12.0).contains(&mono);
        check("a character of fixed width", good, mono);
        let pair = |of: &str| {
            [
                d.text_width(&format!("{of} ones")),
                d.text_width(&format!("{of} noughts")),
            ]
        };
        for of in ["system even", "digits", "our even"] {
            let [ones, noughts] = pair(of);
            let good = (ones - noughts).abs() < 0.6;
            check(&format!("{of}: as wide"), good, (ones, noughts));
        }
        for of in ["system", "our"] {
            let [ones, noughts] = pair(of);
            check(
                &format!("{of}: narrower"),
                ones + 2.0 < noughts,
                (ones, noughts),
            );
        }
        let at_first = files();
        check(
            "a file for each face in use",
            at_first.len() == 5,
            &at_first,
        );
        d.look("fonts");

        d.ask_fonts(1);
        d.is_wide("later", own(TEXT, LATER, 400), 0.003);
        check("one more", files().len() == 6, files());
        // Registered anew, so the measurer lets go of what it has.
        d.ask_fonts(3);
        d.ask_fonts(2);
        d.is_wide("later", own(TEXT, LATER, 400), 0.04);
        let gone = wait(|| files().len() == 5);
        check("one goes with its last text", gone, files());
        d.ask_fonts(4);
        d.is_wide("again", own(TEXT, AGAIN, 650), 0.04);
        check("and comes back", files().len() == 6, files());
        d.is_wide("medium", own(TEXT, STATIC, 500), 0.003);
    });
    check("the app ends well", done.is_ok(), done);
    let left = files();
    check("no file is left", left.is_empty(), left);
}

fn field(id: &'static str, text: &'static str) -> TextInput {
    TextInput::new()
        .control_style(ControlStyle::Native)
        .text(move || text.into())
        .width(360.0)
        .test_id(id)
}

/// Each control of XAML's in a font of the app's choice.
fn kinds() -> View {
    let native = ControlStyle::Native;
    let button = |id: &'static str, text| Button::new(text).control_style(native).test_id(id);
    let (ours, even) = (FontFamily::named(STATIC), Figures::Tabular);
    macro_rules! each {
        ($($made:expr),* $(,)?) => {
            Column::new()
                .spacing(4.0)
                $(.child($made.control_style(native).font_family(ours).figures(even)))*
        };
    }
    let all = each![
        Button::new("Button"),
        Checkbox::new("Check"),
        RadioGroup::new(["One", "Two"]),
        SecureInput::new().text(|| "one".into()),
        NumberInput::new(0.0, 10.0),
    ];
    Column::new()
        .padding(10.0)
        .spacing(4.0)
        .child(all)
        .child(field("system", TEXT))
        .child(field("mono", TEXT).font_family(FontFamily::Mono))
        .child(field("ours", NOUGHTS).font_family(ours))
        .child(field("nowhere", TEXT).font_family(FontFamily::named("Nowhere")))
        .child(field("ones", ONES))
        .child(field("noughts", NOUGHTS))
        .child(
            Row::new()
                .gap(4.0)
                .child(button("odd 1", ONES))
                .child(button("odd 0", NOUGHTS)),
        )
        .child(
            Row::new()
                .gap(4.0)
                .child(button("even 1", ONES).figures(even))
                .child(button("even 0", NOUGHTS).figures(even)),
        )
        .into()
}

/// XAML may keep the file of a field's font for longer than the field, and it goes
/// with the program. So a second one shows them.
pub fn of_kinds() {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    let mut shown = command.arg("kinds-fonts-shown").spawn().unwrap();
    let done = shown.wait();
    let good = done.as_ref().is_ok_and(|done| done.success());
    check("the controls in their fonts", good, done);
    let left = files_of(shown.id());
    check("no file is left", left.is_empty(), left);
}

pub fn of_kinds_shown() {
    bytes(STATIC, font_fixture!(face "Regular"));
    let app = App::new().window(Window::new("Content", kinds).size(420.0, 640.0));
    let done = run(app, WinUiBackend::new(), |d| {
        d.settle();
        let width = |id: &str| d.text_width(id);
        let [system, mono, ours, nowhere] = ["system", "mono", "ours", "nowhere"].map(width);
        let fixed = mono / TEXT.len() as f64;
        check("a character of fixed width", mono > system + 5.0, fixed);
        let [ones, noughts] = ["ones", "noughts"].map(width);
        // The field has text of 14, and its own numbers say how wide that is.
        let want = own(NOUGHTS, STATIC, 400) * 14.0 / f64::from(SIZE);
        let good = (ours - want).abs() < want * 0.01 + 1.0 && (ours - noughts).abs() > 5.0;
        check("the app's own font", good, (ours, want, noughts));
        check(
            "one that is not there",
            (nowhere - system).abs() < 0.1,
            nowhere,
        );
        check(
            "digits of their own widths",
            ones + 2.0 < noughts,
            (ones, noughts),
        );
        let wide = |id: &str| {
            let r = d.rect(id);
            f64::from(r.right - r.left) / d.scale()
        };
        let [one, nought] = ["odd 1", "odd 0"].map(wide);
        check("in a button too", one + 2.0 < nought, (one, nought));
        let [one, nought] = ["even 1", "even 0"].map(wide);
        let good = (one - nought).abs() < 1.1;
        check("as wide as each other", good, (one, nought));
        check("one file", files().len() == 1, files());
        d.look("kinds-fonts");
    });
    check("the app ends well", done.is_ok(), done);
    println!("still there: {:?}", files());
}
