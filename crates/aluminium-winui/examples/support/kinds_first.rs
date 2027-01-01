//! `first`: checkbox, picture and progress bar as the preview has them: what
//! they show after a prop, what they tell, and what they do not.

use std::cell::RefCell;
use std::rc::Rc;

use aluminium_core::protocol::{Event, ImageFit, Prop, Truncation, WidgetId};
use aluminium_winui::bindings::*;
use aluminium_winui::kinds::{
    checkbox, image, label, progress_bar, radio_group, select, slider, switch, Control, Tell,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_DOWN, VK_END, VK_ESCAPE, VK_F10, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE,
    VK_TAB, VK_UP,
};
use windows_core::Interface;

use super::desk;
use super::probe::{beat, load, named, tree_stage, wait};
use super::stage::*;

/// What the kinds told. No borrow outlives a call.
#[derive(Clone, Default)]
struct Told(Rc<RefCell<Vec<Event>>>);

impl Told {
    fn is(&self, events: &[Event]) -> bool {
        *self.0.borrow() == events
    }

    fn silent(&self) -> bool {
        self.is(&[])
    }

    fn take(&self) -> Vec<Event> {
        self.0.take()
    }
}

fn check(what: &str, ok: bool, saw: impl std::fmt::Debug) -> bool {
    result(what, format!("{} {saw:?}", if ok { "ok" } else { "WRONG" }));
    ok
}

pub fn place(
    root: &Canvas,
    element: &UIElement,
    [x, y, w, h]: [f64; 4],
) -> windows_core::Result<()> {
    Canvas::SetLeft(element, x)?;
    Canvas::SetTop(element, y)?;
    let sized = element.cast::<IFrameworkElement>()?;
    sized.SetWidth(w)?;
    sized.SetHeight(h)?;
    root.cast::<IPanel>()?.Children()?.Append(element)
}

/// The colours at some places of the window, 100 %.
pub fn pixels(
    stage: &Stage,
    at: &[(i32, i32)],
) -> Result<Vec<[u8; 3]>, Box<dyn std::error::Error>> {
    let (w, h) = (600, 400);
    let data = desk::read_screen(desk::to_screen(stage.hwnd, 0, 0), w, h)?;
    Ok(at
        .iter()
        .map(|(x, y)| {
            let i = ((y * w + x) * 4) as usize;
            [data[i + 2], data[i + 1], data[i]]
        })
        .collect())
}

/// 40 x 20 pixels, red and blue halves; or with green for the red.
fn picture(green: bool) -> Vec<u8> {
    let first = if green {
        [0, 255, 0, 255]
    } else {
        [0, 0, 255, 255]
    };
    let mut file = b"BM".to_vec();
    for v in [
        54 + 3200,
        0,
        54,
        40,
        40,
        20,
        1 | 32 << 16,
        0,
        0,
        0,
        0,
        0,
        0u32,
    ] {
        file.extend(v.to_le_bytes());
    }
    for _ in 0..20 {
        for x in 0..40 {
            file.extend(if x < 20 { first } else { [255, 0, 0, 255] });
        }
    }
    file
}

/// Whose menu and whose bar for touch a label has that is cut or not, and that
/// the app has a menu for or not.
fn menus(root: &Canvas) -> Result<bool, Box<dyn std::error::Error>> {
    let mut good = true;
    let made = label::make(Tell::new(|_| {}))?;
    let l = made.kind.clone();
    let element = l.element()?;
    place(root, &element, [40.0, 40.0, 120.0, 20.0])?;
    let text = "a-long-name-of-a-file-that-does-not-fit-2026-report.tar.gz";
    for prop in [
        Prop::Text(text.into()),
        Prop::Selectable(true),
        Prop::Truncation(Truncation::Middle),
    ] {
        good &= check("a prop it has", l.set(prop)?.is_none(), "");
    }
    let block: TextBlock = element.cast()?;
    let ui: IUIElement = element.cast()?;
    // As it is before anything is cut: the text fits.
    l.set(Prop::Text("short".into()))?;
    let now = || (ui.ContextFlyout().ok(), block.SelectionFlyout().ok());
    let usual = now();
    println!("RESULT WinUI's own: menu {:?}, bar {:?}", usual.0, usual.1);
    l.set(Prop::Text(text.into()))?;
    let cut = now();
    good &= check("it is cut", block.Text()? != text, block.Text()?);
    let ours = cut.0.is_some() && cut.0 != usual.0 && cut.1.is_none();
    good &= check("cut: our menu and no bar", ours, &cut);

    // The app's: the kind cannot show it and says so, and no other comes.
    let left = l.set(Prop::ContextMenu(true))?;
    let back = matches!(left, Some(Prop::ContextMenu(true)));
    good &= check("the app's menu is the content's to show", back, left);
    good &= check(
        "cut, with the app's menu: not ours",
        now().0.is_none(),
        now(),
    );
    ui.Focus(FocusState::Programmatic)?;
    wait(200);
    desk::key_with(VK_F10, Some(VK_SHIFT));
    wait(500);
    let open = VisualTreeHelper::GetOpenPopupsForXamlRoot(&ui.XamlRoot()?)?;
    let open = (&open).into_iter().count();
    good &= check("nothing comes up beside it", open == 0, open);
    let _ = desk::capture_screen("label-menu.bmp");
    l.set(Prop::ContextMenu(false))?;
    good &= check("the app takes it away: ours", now() == cut, now());

    // Room again.
    element.cast::<IFrameworkElement>()?.SetWidth(500.0)?;
    l.framed()?;
    good &= check("it is whole", block.Text()? == text, block.Text()?);
    good &= check("whole: WinUI's menu and its bar", now() == usual, now());
    l.set(Prop::ContextMenu(true))?;
    let theirs = now().0.is_none() && now().1 == usual.1;
    good &= check("whole, with the app's menu", theirs, now());
    l.set(Prop::ContextMenu(false))?;
    good &= check("and without", now() == usual, now());
    element.cast::<IFrameworkElement>()?.SetWidth(120.0)?;
    l.framed()?;
    good &= check("cut again", now() == cut, now());
    l.set(Prop::Selectable(false))?;
    good &= check("not to be selected", now() == usual, now());
    let weak = Rc::downgrade(&l);
    root.cast::<IPanel>()?.Children()?.Clear()?;
    drop((made, l));
    good &= check("nothing keeps it", weak.upgrade().is_none(), "");
    Ok(good)
}

pub fn all() -> Outcome {
    let (stage, root) = tree_stage("<Canvas @ x:Name='root' Background='White'/>")?;
    let root: Canvas = named(&root, "root")?;
    stage.show();
    let mut good = true;
    let told = Told::default();
    let tell: Tell = {
        let told = told.clone();
        Tell::new(move |event| told.0.borrow_mut().push(event))
    };

    beat("checkbox");
    let id = WidgetId(7);
    let made = checkbox::make(id, tell)?;
    let c = made.kind.clone();
    let element = c.element()?;
    place(&root, &element, [40.0, 40.0, 100.0, 32.0])?;
    for prop in [
        Prop::Text("Sämple & more".into()),
        Prop::FontSize(14.0),
        Prop::Checked(true),
        Prop::Checked(true),
    ] {
        good &= check("a prop it has", c.set(prop)?.is_none(), "");
    }
    wait(200);
    let read = c.read()?;
    good &= check(
        "shows what it was told",
        read.checked == Some(true) && read.text.as_deref() == Some("Sämple & more"),
        &read,
    );
    good &= check(
        "does not tell the app its own write",
        told.silent(),
        told.take(),
    );
    let left = c.set(Prop::Placeholder("x".into()))?;
    good &= check("gives back a prop it has not got", left.is_some(), left);
    let toggle = |value| Event::Toggled { id, value };
    desk::click(desk::to_screen(stage.hwnd, 50, 56));
    wait(200);
    good &= check("a click", told.is(&[toggle(false)]), told.take());
    good &= check("and shows it", c.read()?.checked == Some(false), "");
    desk::key_with(VK_SPACE, None);
    wait(200);
    good &= check("space", told.is(&[toggle(true)]), told.take());
    // As UI Automation toggles it: by the property, without a click.
    element.cast::<IToggleButton>()?.SetIsChecked(Some(false))?;
    wait(100);
    good &= check(
        "a toggle without a click",
        told.is(&[toggle(false)]),
        told.take(),
    );
    c.set(Prop::Checked(true))?;
    c.set(Prop::Checked(false))?;
    wait(100);
    good &= check("two writes, no word", told.silent(), told.take());
    c.set(Prop::Text(String::new()))?;
    good &= check("an empty text", c.read()?.text.as_deref() == Some(""), "");
    let weak = Rc::downgrade(&c);
    root.cast::<IPanel>()?.Children()?.Clear()?;
    drop((made, c));
    good &= check("nothing keeps it", weak.upgrade().is_none(), "");
    element.cast::<IToggleButton>()?.SetIsChecked(Some(true))?;
    good &= check("silent when it is gone", told.silent(), told.take());

    beat("progress bar");
    let made = progress_bar::make(&Tell::new(|_| ()))?;
    let bar = made.kind.clone();
    place(&root, &bar.element()?, [40.0, 40.0, 200.0, 3.0])?;
    // The value comes before the range it is in.
    bar.set(Prop::Value(75.0))?;
    bar.set(Prop::Range {
        min: 50.0,
        max: 150.0,
    })?;
    wait(700);
    let at = pixels(&stage, &[(50, 41), (85, 41), (95, 41), (200, 41)])?;
    good &= check(
        "a value before its range",
        bar.read()?.value == Some(75.0) && at[0] == at[1] && at[1] != at[2] && at[2] == at[3],
        (bar.read()?, at),
    );
    for (min, max, value, shows) in [
        (0.0, 1.0, 2.0, 1.0),
        (0.0, 1.0, -1.0, 0.0),
        (-10.0, -5.0, -7.0, -7.0),
        (100.0, 200.0, 150.0, 150.0),
        (0.0, 1.0, f64::NAN, 0.0),
        (5.0, 5.0, 5.0, 5.0),
        (9.0, 1.0, 3.0, 9.0),
    ] {
        bar.set(Prop::Range { min, max })?;
        bar.set(Prop::Value(value))?;
        let read = bar.read()?;
        good &= check(
            &format!("{value} in {min} to {max}"),
            read.value == Some(shows),
            read,
        );
    }
    bar.set(Prop::Range { min: 0.0, max: 1.0 })?;
    bar.set(Prop::Value(0.25))?;
    bar.set(Prop::Indeterminate(true))?;
    bar.set(Prop::Value(0.5))?;
    let read = bar.read()?;
    good &= check("indeterminate", read.indeterminate == Some(true), read);
    bar.set(Prop::Indeterminate(false))?;
    let read = bar.read()?;
    good &= check(
        "and back, with the newest value",
        read.indeterminate == Some(false) && read.value == Some(0.5),
        read,
    );
    // In a taller frame: where the bar is.
    let sized = bar.element()?.cast::<IFrameworkElement>()?;
    sized.SetHeight(12.0)?;
    wait(700);
    let at = pixels(&stage, &(38..56).map(|y| (60, y)).collect::<Vec<_>>())?;
    let rows: Vec<usize> = (0..at.len())
        .filter(|i| at[*i] != [255; 3])
        .map(|i| i + 38)
        .collect();
    result("a bar in 12 from 40 on", format!("{rows:?}"));
    root.cast::<IPanel>()?.Children()?.Clear()?;

    beat("menus of a label");
    good &= menus(&root)?;

    beat("picture");
    let folder = std::env::temp_dir().join("kinds #1 50% ü");
    std::fs::create_dir_all(&folder)?;
    let file = folder.join("a?".replace('?', "é") + ".bmp");
    let path = file.to_str().ok_or("a path")?.to_string();
    std::fs::write(&file, picture(false))?;
    let (red, blue, green, white) = ([255, 0, 0], [0, 0, 255], [0, 255, 0], [255; 3]);
    let spots = [(45, 90), (135, 90), (45, 45), (88, 90), (92, 90)];
    let made = image::make()?;
    let i = made.kind.clone();
    place(&root, &i.element()?, [40.0, 40.0, 100.0, 100.0])?;
    i.set(Prop::Source(path.clone()))?;
    wait(500);
    let at = pixels(&stage, &spots)?;
    good &= check(
        "contained, from a path with # % and accents",
        at == [red, blue, white, red, blue].map(|c: [u8; 3]| c),
        at,
    );
    i.set(Prop::Fit(ImageFit::Stretch))?;
    wait(200);
    let at = pixels(&stage, &spots)?;
    good &= check("stretched", at == [red, blue, red, red, blue], at);
    i.set(Prop::Fit(ImageFit::Cover))?;
    wait(200);
    let at = pixels(
        &stage,
        &[
            (45, 90),
            (135, 45),
            (80, 90),
            (100, 90),
            (35, 90),
            (145, 90),
        ],
    )?;
    good &= check(
        "covered, cut on both sides alike",
        at == [red, blue, red, blue, white, white],
        at,
    );
    // The file changes: a new picture shows it, whatever XAML has kept.
    std::fs::write(&file, [picture(true), vec![0]].concat())?;
    let second = image::make()?;
    place(&root, &second.kind.element()?, [200.0, 40.0, 100.0, 100.0])?;
    second.kind.set(Prop::Source(path.clone()))?;
    wait(500);
    let at = pixels(&stage, &[(205, 90), (295, 90)])?;
    good &= check("a file that changed", at == [green, blue], at);
    for (name, source) in [
        ("no such file", "no such file.png"),
        ("no path at all", r"\\.\x"),
    ] {
        second.kind.set(Prop::Source(source.into()))?;
        wait(400);
        let at = pixels(&stage, &[(205, 90), (295, 90)])?;
        good &= check(name, at == [white, white], at);
    }
    std::fs::write(folder.join("no.png"), b"not a picture")?;
    second.kind.set(Prop::Source(
        folder.join("no.png").to_str().ok_or("a path")?.into(),
    ))?;
    wait(400);
    let at = pixels(&stage, &[(205, 90), (295, 90)])?;
    good &= check("a file that is no picture", at == [white, white], at);
    std::env::set_current_dir(&folder)?;
    second.kind.set(Prop::Source(r"a\..\aé.bmp".into()))?;
    wait(400);
    let at = pixels(&stage, &[(205, 90), (295, 90)])?;
    good &= check("a relative path", at == [green, blue], at);
    std::fs::write(&file, b"no picture any more")?;
    good &= check(
        "a changed file that is no picture is no error of ours",
        second.kind.set(Prop::Source(path.clone())).is_ok(),
        "",
    );
    wait(300);
    let at = pixels(&stage, &[(205, 90), (295, 90)])?;
    good &= check("and shows nothing", at == [white, white], at);
    std::fs::write(&file, picture(false))?;
    // Each in a control of its own: nothing left over from the one before.
    let mut names = vec![
        folder.join("a%20b.bmp"),
        folder.join("a b.bmp"),
        folder.join("漢+&'~.bmp"),
    ];
    for name in &names {
        std::fs::write(name, picture(false))?;
    }
    // The same file by the machine's own share.
    let long = std::fs::canonicalize(&file)?;
    let long = long.to_str().ok_or("a path")?;
    let plain = long.trim_start_matches(r"\\?\");
    std::fs::write(&file, picture(true))?;
    let share = format!(r"\\localhost\{}$\{}", &plain[..1], &plain[3..]);
    result("the share is there", std::fs::metadata(&share).is_ok());
    let red_ones = names.len();
    names.extend([share.into(), long.into()]);
    for (n, name) in names.iter().enumerate() {
        let one = image::make()?;
        place(&root, &one.kind.element()?, [360.0, 40.0, 100.0, 100.0])?;
        one.kind
            .set(Prop::Source(name.to_str().ok_or("a path")?.into()))?;
        wait(400);
        let at = pixels(&stage, &[(365, 90), (455, 90)])?;
        let first = if n < red_ones { red } else { green };
        good &= check(&format!("{}", name.display()), at == [first, blue], at);
        let children = root.cast::<IPanel>()?.Children()?;
        children.RemoveAt(children.Size()? - 1)?;
    }
    second.kind.set(Prop::Source(String::new()))?;
    wait(200);
    let at = pixels(&stage, &[(205, 90)])?;
    good &= check("no path", at == [white], at);
    root.cast::<IPanel>()?.Children()?.Clear()?;
    if good {
        Ok(())
    } else {
        Err("some are wrong".into())
    }
}

/// `second`: switch, slider, drop-down and radio group.
pub fn second() -> Outcome {
    let (stage, root) = tree_stage("<Canvas @ x:Name='root' Background='White'/>")?;
    let root: Canvas = named(&root, "root")?;
    stage.show();
    let mut good = true;
    let told = Told::default();
    let tell: Tell = {
        let told = told.clone();
        Tell::new(move |event| told.0.borrow_mut().push(event))
    };
    let click = |x: i32, y: i32| {
        desk::click(desk::to_screen(stage.hwnd, x, y));
        wait(250);
    };
    let key = |k| {
        desk::key_with(k, None);
        wait(150);
    };
    let id = WidgetId(7);

    beat("switch");
    let made = switch::make(id, tell.clone())?;
    let s = made.kind.clone();
    place(&root, &s.element()?, [40.0, 40.0, 52.0, 40.0])?;
    let toggle = |value| Event::Toggled { id, value };
    s.set(Prop::Checked(true))?;
    wait(200);
    good &= check(
        "switch: silent write",
        s.read()?.checked == Some(true) && told.silent(),
        told.take(),
    );
    click(60, 60);
    good &= check("switch: a click", told.is(&[toggle(false)]), told.take());
    key(VK_SPACE);
    good &= check("switch: space", told.is(&[toggle(true)]), told.take());
    let natural = s.element()?.cast::<IUIElement>()?.DesiredSize()?;
    good &= check(
        "switch: size",
        (natural.width, natural.height) == (52.0, 40.0),
        natural,
    );
    root.cast::<IPanel>()?.Children()?.Clear()?;

    beat("slider");
    let made = slider::make(id, tell.clone())?;
    let s = made.kind.clone();
    // The thumb's middle goes from 49 to 231.
    place(&root, &s.element()?, [40.0, 40.0, 200.0, 32.0])?;
    s.set(Prop::Value(75.0))?;
    s.set(Prop::Range {
        min: 50.0,
        max: 150.0,
    })?;
    wait(200);
    good &= check(
        "slider: a value before its range",
        s.read()?.value == Some(75.0) && told.silent(),
        s.read()?,
    );
    let values = |told: &Told| -> Vec<f64> {
        told.take()
            .iter()
            .filter_map(|e| match e {
                Event::ValueChanged { value, .. } => Some(*value),
                _ => None,
            })
            .collect()
    };
    click(140, 56);
    let v = values(&told);
    good &= check(
        "slider: a click in the middle",
        v.last().is_some_and(|v| (99.0..=101.0).contains(v)),
        v,
    );
    s.set(Prop::Range { min: 0.0, max: 1.0 })?;
    s.set(Prop::Value(0.5))?;
    wait(100);
    good &= check("slider: silent range and value", told.silent(), told.take());
    key(VK_RIGHT);
    let v = values(&told);
    good &= check(
        "slider: an arrow without steps",
        v.len() == 1 && (v[0] - 0.51).abs() < 1e-9,
        v,
    );
    s.set(Prop::Range {
        min: 0.0,
        max: 0.25,
    })?;
    key(VK_LEFT);
    let v = values(&told);
    good &= check(
        "slider: an arrow after the range shrank below the value",
        v.len() == 1 && (v[0] - 0.2475).abs() < 1e-9,
        v,
    );
    // Steps of 0.3 from 0.1 to 1: the last one is shorter only from 0.05.
    s.set(Prop::Range {
        min: 0.05,
        max: 1.0,
    })?;
    s.set(Prop::Step(0.3))?;
    s.set(Prop::Value(0.5))?;
    wait(100);
    good &= check(
        "slider: a value between two steps stays",
        s.read()?.value == Some(0.5) && told.silent(),
        s.read()?,
    );
    let near = |saw: &[f64], want: &[f64]| {
        saw.len() == want.len() && saw.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9)
    };
    key(VK_RIGHT);
    let v = values(&told);
    good &= check("slider: right to the next step", near(&v, &[0.65]), v);
    s.set(Prop::Value(0.5))?;
    key(VK_LEFT);
    let v = values(&told);
    good &= check("slider: left to the one before", near(&v, &[0.35]), v);
    for k in [VK_RIGHT, VK_RIGHT, VK_RIGHT, VK_RIGHT] {
        key(k);
    }
    let v = values(&told);
    good &= check(
        "slider: and to the end, whose step is short",
        near(&v, &[0.65, 0.95, 1.0]),
        v,
    );
    key(VK_LEFT);
    let v = values(&told);
    good &= check("slider: back from it", near(&v, &[0.95]), v);
    key(VK_HOME);
    key(VK_END);
    let v = values(&told);
    good &= check("slider: home and end", near(&v, &[0.05, 1.0]), v);
    let shown = s.read()?.value;
    good &= check("slider: shows what it told", shown == Some(1.0), shown);
    // By UI Automation: the property, without a key.
    s.element()?.cast::<IRangeBase>()?.SetValue(0.6)?;
    wait(100);
    let v = values(&told);
    good &= check(
        "slider: a value from outside is rounded",
        near(&v, &[0.65]),
        (v, s.read()?),
    );
    s.set(Prop::Value(0.05))?;
    told.take();
    desk::press(desk::to_screen(stage.hwnd, 49, 56));
    for x in (49..=231).step_by(7) {
        desk::move_to(desk::to_screen(stage.hwnd, x, 56));
        wait(20);
    }
    desk::release();
    wait(150);
    let v = values(&told);
    good &= check(
        "slider: a drag, each step once",
        near(&v, &[0.35, 0.65, 0.95, 1.0]),
        v,
    );
    root.cast::<IPanel>()?.Children()?.Clear()?;

    let items = |all: &[&str]| Prop::Items(all.iter().map(|s| s.to_string()).collect());
    let picked = |index| Event::SelectionChanged { id, index };

    beat("drop-down");
    let made = select::make(id, tell.clone())?;
    let s = made.kind.clone();
    place(&root, &s.element()?, [40.0, 140.0, 160.0, 32.0])?;
    // In the page first: the choice is set again and again.
    for (prop, shows) in [
        (items(&["One", "Two", "Three"]), Some(0)),
        (Prop::Selected(2), Some(2)),
        (items(&["One", "Two"]), Some(1)),
        (Prop::Selected(9), Some(1)),
        (items(&["A", "B", "C"]), Some(1)),
        (items(&[]), None),
        (items(&["One", "Two", "Three"]), Some(0)),
    ] {
        let name = format!("select: {prop:?}");
        s.set(prop)?;
        wait(80);
        let read = s.read()?.selected;
        good &= check(&name, read == shows && told.silent(), (read, told.take()));
    }
    click(100, 156);
    wait(400);
    let open = s.element()?.cast::<IComboBox>()?.IsDropDownOpen()?;
    good &= check("select: a click opens it", open, "");
    key(VK_DOWN);
    good &= check(
        "select: an arrow in the list is no choice yet",
        told.silent(),
        told.take(),
    );
    key(VK_SPACE);
    wait(300);
    good &= check("select: space chooses", told.is(&[picked(1)]), told.take());
    key(VK_DOWN);
    good &= check(
        "select: an arrow in the closed one",
        told.is(&[picked(2)]),
        told.take(),
    );
    good &= check("select: shows it", s.read()?.selected == Some(2), "");
    root.cast::<IPanel>()?.Children()?.Clear()?;

    beat("radio group");
    let made = radio_group::make(id, tell.clone())?;
    let g = made.kind.clone();
    // Its props before it is in a page, as the core sends them.
    g.set(items(&["One", "Two", "Three"]))?;
    g.set(Prop::Selected(1))?;
    let before = load("<Button @ x:Name='before' Content='Before'/>")?.cast::<UIElement>()?;
    let after = load("<Button @ x:Name='after' Content='After'/>")?.cast::<UIElement>()?;
    place(&root, &before, [40.0, 5.0, 80.0, 30.0])?;
    place(&root, &g.element()?, [40.0, 40.0, 160.0, 112.0])?;
    place(&root, &after, [40.0, 200.0, 80.0, 30.0])?;
    wait(300);
    good &= check(
        "radio: starts with its choice",
        g.read()?.selected == Some(1) && told.silent(),
        (g.read()?, told.take()),
    );
    for (prop, shows) in [
        (Prop::Selected(2), Some(2)),
        (items(&["One", "Two"]), Some(1)),
        (items(&["A", "B", "C"]), Some(1)),
        (items(&[]), None),
        (items(&["One", "Two", "Three"]), Some(0)),
        (Prop::Selected(1), Some(1)),
    ] {
        let name = format!("radio: {prop:?}");
        g.set(prop)?;
        wait(120);
        let read = g.read()?.selected;
        good &= check(&name, read == shows && told.silent(), (read, told.take()));
    }
    let natural = g.element()?.cast::<IUIElement>()?.DesiredSize()?;
    good &= check(
        "radio: nothing above the first row",
        natural.height == 112.0,
        natural,
    );
    // The rows' rings are 20 high, at 6, 46 and 86.
    click(50, 136);
    good &= check(
        "radio: a click on the third",
        told.is(&[picked(2)]),
        told.take(),
    );
    key(VK_UP);
    good &= check("radio: up", told.is(&[picked(1)]), told.take());
    key(VK_DOWN);
    good &= check("radio: down", told.is(&[picked(2)]), told.take());
    let list = g.element()?.cast::<IRadioButtons>()?.Items()?;
    let mut places = Vec::new();
    for row in &list {
        let row: DependencyObject = row.cast()?;
        places.push((
            AutomationProperties::GetPositionInSet(&row)?,
            AutomationProperties::GetSizeOfSet(&row)?,
        ));
    }
    good &= check(
        "radio: places in the set",
        places == [(1, 3), (2, 3), (3, 3)],
        places,
    );
    AutomationProperties::SetName(&g.element()?.cast::<DependencyObject>()?, "Size")?;
    let window = stage.hwnd.0 as isize;
    let reader = std::thread::spawn(move || desk::read_tree(window));
    while !reader.is_finished() {
        wait(20);
    }
    let read = reader.join().map_err(|_| "the reader failed")??;
    let has = |name: &str, place: (i32, i32)| {
        read.iter()
            .any(|(_, n, at, of)| n == name && (*at, *of) == place)
    };
    good &= check(
        "radio: the group's name and the places, for another program",
        read.iter().any(|(_, n, ..)| n == "Size")
            && has("One", (1, 3))
            && has("Two", (2, 3))
            && has("Three", (3, 3)),
        &read,
    );
    let focused = |e: &UIElement| -> windows_core::Result<bool> {
        Ok(e.cast::<IUIElement>()?.FocusState()? != FocusState::Unfocused)
    };
    before.cast::<IUIElement>()?.Focus(FocusState::Keyboard)?;
    wait(100);
    key(VK_TAB);
    let rows: Vec<bool> = (&list)
        .into_iter()
        .map(|r| focused(&r.cast()?))
        .collect::<windows_core::Result<_>>()?;
    good &= check(
        "radio: Tab enters at the choice",
        rows == [false, false, true],
        rows,
    );
    key(VK_TAB);
    good &= check("radio: and the next Tab leaves", focused(&after)?, "");
    good &= check("radio: Tab chooses nothing", told.silent(), told.take());
    root.cast::<IPanel>()?.Children()?.Clear()?;

    // The heights, asked of the controls. The other kinds have no text size
    // of their own in the API, and hand the prop back.
    beat("heights");
    type Case = (&'static str, Rc<dyn Control>, Prop, [f32; 2]);
    let kinds: [Case; 2] = [
        (
            "checkbox",
            checkbox::make(id, tell.clone())?.kind,
            Prop::Text("One".into()),
            [32.0, 32.0],
        ),
        (
            "one radio row",
            radio_group::make(id, tell.clone())?.kind,
            items(&["One"]),
            [32.0, 33.0],
        ),
    ];
    for (name, kind, prop, expected) in kinds {
        kind.set(prop)?;
        let element = kind.element()?;
        root.cast::<IPanel>()?.Children()?.Append(&element)?;
        let mut heights = Vec::new();
        for size in [14.0, 20.0] {
            kind.set(Prop::FontSize(size))?;
            wait(100);
            heights.push(element.cast::<IUIElement>()?.DesiredSize()?.height);
        }
        good &= check(
            &format!("{name}: heights at text 14 and 20"),
            heights == expected,
            heights,
        );
        root.cast::<IPanel>()?.Children()?.Clear()?;
    }
    if good {
        Ok(())
    } else {
        Err("some are wrong".into())
    }
}

/// `third`: Enter and Escape in the open drop-down list, and whether the
/// window hears of them; the slider set by a UI Automation client.
pub fn third() -> Outcome {
    let (stage, root) = tree_stage("<Canvas @ x:Name='root' Background='White'/>")?;
    let root: Canvas = named(&root, "root")?;
    stage.show();
    let mut good = true;
    let id = WidgetId(7);
    let told = Told::default();
    let tell: Tell = {
        let told = told.clone();
        Tell::new(move |event| told.0.borrow_mut().push(event))
    };
    let key = |k| {
        desk::key_with(k, None);
        wait(200);
    };

    // The two ways a window can have a default button: it listens for keys
    // nobody took, or the button has them as accelerators.
    let heard: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let mut events = Vec::new();
    let to = heard.clone();
    events.push(
        root.cast::<IUIElement>()?
            .KeyDown(aluminium_winui::handler!(
                move |args: KeyRoutedEventArgs| {
                    match args.Key() {
                        Ok(VirtualKey::Enter) => to.borrow_mut().push("key Enter"),
                        Ok(VirtualKey::Escape) => to.borrow_mut().push("key Escape"),
                        _ => {}
                    }
                }
            ))?,
    );
    for (key, name) in [
        (VirtualKey::Enter, "button Enter"),
        (VirtualKey::Escape, "button Escape"),
    ] {
        let button = Button::new()?;
        let accelerator = KeyboardAccelerator::new()?;
        accelerator.SetKey(key)?;
        let element = button.cast::<IUIElement>()?;
        element.KeyboardAccelerators()?.Append(&accelerator)?;
        let to = heard.clone();
        events.push(
            button
                .cast::<IButtonBase>()?
                .Click(aluminium_winui::handler!(move || {
                    to.borrow_mut().push(name);
                }))?,
        );
        let x = if name.ends_with("Enter") {
            300.0
        } else {
            400.0
        };
        place(&root, &button.cast()?, [x, 300.0, 80.0, 32.0])?;
    }

    beat("slider by UI Automation");
    let made = slider::make(id, tell.clone())?;
    let s = made.kind.clone();
    place(&root, &s.element()?, [40.0, 40.0, 200.0, 32.0])?;
    s.set(Prop::Range {
        min: 0.05,
        max: 1.0,
    })?;
    s.set(Prop::Step(0.3))?;
    s.set(Prop::Value(0.05))?;
    wait(300);
    good &= check("nothing told so far", told.silent(), told.take());
    let window = stage.hwnd.0 as isize;
    // To, where it has to be then, and how many reports if it is not refused.
    for (to, at, reports) in [
        (0.6, 0.65, 1),
        (0.65, 0.65, 0),
        (0.7, 0.65, 0),
        (5.0, 1.0, 1),
        (5.0, 1.0, 0),
        (-3.0, 0.05, 1),
    ] {
        let was = s.read()?.value;
        let client = std::thread::spawn(move || desk::set_range(window, to));
        while !client.is_finished() {
            wait(20);
        }
        let (set, [value, min, max]) = client.join().map_err(|_| "the client failed")??;
        wait(100);
        let events = told.take();
        let now = s.read()?.value;
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let right = match &set {
            Ok(()) => {
                near(value, at)
                    && events.len() == reports
                    && events
                        .iter()
                        .all(|e| matches!(e, Event::ValueChanged { value, .. } if near(*value, at)))
            }
            // Only what is outside the range may be refused.
            Err(_) => !(0.05..=1.0).contains(&to) && events.is_empty() && now == was,
        };
        good &= check(
            &format!("slider: a client sets {to}"),
            right && now == Some(value) && near(min, 0.05) && near(max, 1.0),
            (set, value, events),
        );
    }

    beat("keys the window hears");
    s.element()?
        .cast::<IUIElement>()?
        .Focus(FocusState::Keyboard)?;
    wait(100);
    key(VK_RETURN);
    key(VK_ESCAPE);
    let saw = heard.take();
    good &= check(
        "control: from a slider both keys reach both listeners",
        ["key Enter", "button Enter", "key Escape", "button Escape"]
            .iter()
            .all(|k| saw.contains(k)),
        saw,
    );

    beat("drop-down");
    let made = select::make(id, tell)?;
    let s = made.kind.clone();
    place(&root, &s.element()?, [40.0, 140.0, 160.0, 32.0])?;
    s.set(Prop::Items(
        ["One", "Two", "Three"].map(String::from).to_vec(),
    ))?;
    wait(200);
    told.take();
    let list = s.element()?.cast::<IComboBox>()?;
    let picked = |index| Event::SelectionChanged { id, index };
    for (what, keys, reports, shows) in [
        (
            "Enter after an arrow",
            vec![VK_DOWN, VK_RETURN],
            vec![picked(1)],
            1,
        ),
        ("Escape after an arrow", vec![VK_DOWN, VK_ESCAPE], vec![], 1),
        ("Enter on the choice it has", vec![VK_RETURN], vec![], 1),
        ("Escape at once", vec![VK_ESCAPE], vec![], 1),
    ] {
        desk::click(desk::to_screen(stage.hwnd, 100, 156));
        wait(600);
        let opened = list.IsDropDownOpen()?;
        heard.take();
        for k in keys {
            key(k);
        }
        wait(300);
        let (events, saw) = (told.take(), heard.take());
        let (open, now) = (list.IsDropDownOpen()?, s.read()?.selected);
        good &= check(
            &format!("select: {what}"),
            opened && !open && events == reports && saw.is_empty() && now == Some(shows),
            (opened, open, events, now, saw),
        );
    }
    // The closed one, with the focus from the list and from the keyboard.
    for from in ["after the list", "by the keyboard"] {
        if from == "by the keyboard" {
            s.element()?
                .cast::<IUIElement>()?
                .Focus(FocusState::Keyboard)?;
            wait(100);
        }
        for (name, k) in [("Enter", VK_RETURN), ("Escape", VK_ESCAPE)] {
            let focus = s.element()?.cast::<IUIElement>()?.FocusState()?;
            key(k);
            wait(300);
            let open = list.IsDropDownOpen()?;
            result(
                &format!("select: closed, {from}, {name}"),
                format!(
                    "focus {focus:?}, open after it {open}, heard {:?}",
                    heard.take()
                ),
            );
            if open {
                list.SetIsDropDownOpen(false)?;
                wait(400);
            }
        }
    }
    good &= check(
        "select: closed, neither is told",
        told.silent(),
        told.take(),
    );
    drop(events);
    root.cast::<IPanel>()?.Children()?.Clear()?;
    if good {
        Ok(())
    } else {
        Err("some are wrong".into())
    }
}
