//! The commands of the Edit menu, chosen with the mouse: in a text field, in a
//! web page with the focus, in a field of it and of a frame in it, and in a
//! cell grid.

use crate::harness::Case;
use aluminium_core::inspect::{BackendTestDriver, NativeAction, PointerPress};
use aluminium_core::prelude::*;
use aluminium_core::protocol::MenuRole;
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement, WebView};
use aluminium_core::{WidgetId, WidgetKind, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const MAIN: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(300);
const WAIT: Duration = Duration::from_secs(20);

pub const CASES: &[Case] = &[
    (
        "the_edit_menu_works_in_a_field",
        the_edit_menu_works_in_a_field,
    ),
    (
        "the_edit_menu_works_in_a_page",
        the_edit_menu_works_in_a_page,
    ),
    (
        "the_edit_menu_works_in_a_grid",
        the_edit_menu_works_in_a_grid,
    ),
    ("f6_leaves_a_page", f6_leaves_a_page),
    (
        "a_page_that_comes_first_leaves_the_app_the_rest",
        a_page_that_comes_first_leaves_the_app_the_rest,
    ),
    ("f6_of_a_page_alone", f6_of_a_page_alone),
    ("f6_from_a_page_in_a_dialog", f6_from_a_page_in_a_dialog),
];

fn edit_menu() -> MenuBar {
    let roles = [
        MenuRole::Undo,
        MenuRole::Cut,
        MenuRole::Copy,
        MenuRole::Paste,
        MenuRole::Delete,
        MenuRole::SelectAll,
    ];
    let edit = Menu::new("Edit");
    MenuBar::new().menu(roles.into_iter().map(MenuItem::role).fold(edit, Menu::item))
}

/// F5 shows a dialog in which nothing takes the focus.
fn opens_a_dialog(shown: &Rc<RefCell<Option<OverlayHandle>>>) -> Button {
    let shown = shown.clone();
    let show = move || {
        let notice = || Text::new("Notice").into();
        let notice = show_modal_overlay(OverlayPlacement::Center, notice);
        shown.replace(Some(notice));
    };
    let open = Button::new("Open").shortcut(Shortcut::new(Key::F(5), Modifiers::NONE));
    open.on_click(show)
}

fn boot(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    // A page's clipboard is the display's: a private one.
    driver.use_real_services();
    driver.pump(SETTLE);
    driver
}

fn only(driver: &GtkTestDriver, kind: WidgetKind) -> WidgetId {
    let all = driver.widgets().into_iter().filter(|(_, k)| *k == kind);
    let all: Vec<_> = all.map(|(id, _)| id).collect();
    assert_eq!(all.len(), 1, "one {kind:?}");
    all[0]
}

fn choose(driver: &mut GtkTestDriver, item: &str) {
    driver.choose_menu_item(MAIN, &["Edit", item]).unwrap();
    driver.pump(SETTLE);
}

fn clipboard() -> gtk4::gdk::Clipboard {
    gtk4::gdk::Display::default().unwrap().clipboard()
}

fn copied(driver: &mut GtkTestDriver) -> String {
    let text: Rc<RefCell<Option<String>>> = Rc::default();
    let read = text.clone();
    clipboard().read_text_async(gtk4::gio::Cancellable::NONE, move |got| {
        let got = got.ok().flatten().unwrap_or_default();
        read.replace(Some(got.to_string()));
    });
    let end = Instant::now() + Duration::from_secs(5);
    while text.borrow().is_none() && Instant::now() < end {
        driver.pump(Duration::from_millis(20));
    }
    text.take().expect("the clipboard")
}

/// What was not as it should be: all of it is told at the end.
#[derive(Default)]
struct Wrong(Vec<String>);

impl Wrong {
    fn is(&mut self, what: &str, saw: String, want: &str) {
        if saw != want {
            self.0.push(format!("{what}: {saw:?} and not {want:?}"));
        }
    }

    fn end(self) {
        assert!(self.0.is_empty(), "{}", self.0.join("\n"));
    }
}

fn the_edit_menu_works_in_a_field() {
    let window = || {
        let text = signal(String::from("one two"));
        TextInput::new().bind(text).into()
    };
    let mut driver = boot(
        App::new()
            .window(Window::new("Edit", window))
            .menu_bar(edit_menu),
    );
    let d = &mut driver;
    let field = only(d, WidgetKind::TextInput);
    let mut wrong = Wrong::default();
    let text = |d: &GtkTestDriver| d.snapshot(field).unwrap().text.unwrap_or_default();
    d.perform(field, NativeAction::Focus);
    d.pump(SETTLE);
    clipboard().set_text("before");
    choose(d, "Select All");
    choose(d, "Copy");
    wrong.is("Copy", copied(d), "one two");
    choose(d, "Delete");
    wrong.is("Delete", text(d), "");
    choose(d, "Paste");
    choose(d, "Paste");
    wrong.is("Paste", text(d), "one twoone two");
    choose(d, "Select All");
    choose(d, "Cut");
    wrong.is("Cut", text(d), "");
    wrong.is("Cut copies", copied(d), "one twoone two");
    choose(d, "Undo");
    wrong.is("Undo", text(d), "one twoone two");
    wrong.end();
}

/// A page with a field and a frame that has one too. Both tell what they hear.
const PAGE: &str = r#"<!doctype html><body style="margin:0">
<input id="field" style="position:absolute;left:0;top:0;width:200px;height:30px">
<iframe id="frame" style="position:absolute;left:0;top:40px;width:200px;height:50px;border:0"
 srcdoc='<body style="margin:0"><input id="field" style="width:190px;height:30px">'></iframe>
<p id="words" style="position:absolute;left:0;top:100px">words</p>
<script>
window.log = []; window.refuses = '';
const KINDS = ['keydown', 'keypress', 'keyup', 'copy', 'cut', 'paste', 'beforeinput'];
window.hear = (from, name) => KINDS.forEach(t => from.addEventListener(t, e => {
  const more = t.startsWith('key') ? e.key + e.code : t == 'beforeinput' ? e.inputType : '';
  log.push(name + t + (more && '[' + more + ']'));
  if (refuses == t) e.preventDefault();
}, true));
hear(window, '');
frame.onload = () => { hear(frame.contentWindow, 'frame '); window.ready = true; };
window.at = where => where == 'frame' ? frame.contentDocument.getElementById('field')
  : document.getElementById('field');
window.now = where => {
  const f = at(where);
  return f.value + '|' + f.selectionStart + '-' + f.selectionEnd + '|' + log.join(' ');
};
</script>"#;

fn the_edit_menu_works_in_a_page() {
    let dir = std::env::temp_dir().join(format!("aluminium-edit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("page.html"), PAGE).unwrap();
    let start = format!("file://{}/page.html", dir.display());
    let address: Rc<RefCell<Option<Signal<String>>>> = Rc::default();
    let shown: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let (given, opened) = (address.clone(), shown.clone());
    let window = move || {
        let url = signal(start.clone());
        given.replace(Some(url));
        let ours = signal(String::from("ours"));
        Column::new()
            .child(WebView::new(url).height(200.0))
            .child(TextInput::new().bind(ours))
            .child(opens_a_dialog(&opened))
            .into()
    };
    let window = Window::new("Edit", window).size(480.0, 360.0);
    let mut driver = boot(App::new().window(window).menu_bar(edit_menu));
    let d = &mut driver;
    let has_pages = d.capabilities().web_view;
    assert_eq!(has_pages, cfg!(feature = "webkit"));
    if !has_pages {
        return;
    }
    let page = only(d, WidgetKind::WebView);
    let ours = only(d, WidgetKind::TextInput);
    let js = |d: &mut GtkTestDriver, script: &str| d.evaluate_js(page, script, WAIT).unwrap();
    let end = Instant::now() + WAIT;
    while js(d, "String(window.ready)") != "true" && Instant::now() < end {
        d.pump(Duration::from_millis(50));
    }
    let click = |d: &mut GtkTestDriver, x: f32, y: f32| {
        let frame = d.frame(page).unwrap();
        let (x, y) = (frame.x + x, frame.y + y);
        let press = PointerPress::new(PointerButton::Primary);
        d.pointer_down(MAIN, x, y, press).unwrap();
        d.pointer_up(MAIN, x, y, press).unwrap();
        d.pump(SETTLE);
    };
    let mut wrong = Wrong::default();
    for (place, y, name) in [("page", 15.0, ""), ("frame", 55.0, "frame ")] {
        let case = |d: &mut GtkTestDriver,
                    wrong: &mut Wrong,
                    from: (u32, u32),
                    item: &str,
                    want: &str| {
            click(d, 20.0, y);
            let (a, b) = from;
            js(d, &format!("(f => {{ f.value = 'one two'; f.focus(); f.setSelectionRange({a}, {b}); log.length = 0; return ''; }})(at('{place}'))"));
            choose(d, item);
            let saw = js(d, &format!("now('{place}')"));
            wrong.is(&format!("{place}, {item}"), saw, &want.replace('@', name));
        };
        clipboard().set_text("before");
        case(d, &mut wrong, (0, 3), "Copy", "one two|0-3|@copy");
        wrong.is(&format!("{place}, copied"), copied(d), "one");
        case(
            d,
            &mut wrong,
            (3, 3),
            "Paste",
            "oneone two|6-6|@paste @beforeinput[insertFromPaste]",
        );
        case(
            d,
            &mut wrong,
            (0, 4),
            "Cut",
            "two|0-0|@cut @beforeinput[deleteByCut]",
        );
        case(
            d,
            &mut wrong,
            (0, 3),
            "Delete",
            " two|0-0|@beforeinput[deleteContent]",
        );
        case(d, &mut wrong, (3, 3), "Select All", "one two|0-7|");
        // What was typed goes again.
        click(d, 20.0, y);
        js(
            d,
            &format!("at('{place}').value = ''; at('{place}').focus(); ''"),
        );
        d.type_text(MAIN, "typed");
        d.pump(SETTLE);
        js(d, "log.length = 0; ''");
        choose(d, "Undo");
        let saw = js(d, &format!("now('{place}')"));
        wrong.is(
            &format!("{place}, Undo"),
            saw,
            &format!("|0-0|{name}beforeinput[historyUndo]"),
        );
        // The page may refuse.
        js(d, "refuses = 'paste'; ''");
        case(d, &mut wrong, (0, 3), "Paste", "one two|0-3|@paste");
        js(d, "refuses = ''; ''");
    }
    // No field of it has the focus.
    click(d, 20.0, 110.0);
    js(d, "log.length = 0; getSelection().removeAllRanges(); ''");
    choose(d, "Select All");
    wrong.is("words", js(d, "getSelection().toString().trim()"), "words");
    choose(d, "Copy");
    wrong.is("words, Copy", js(d, "log.join(' ')"), "copy");
    wrong.is("words copied", copied(d).trim().into(), "words");

    // A field of ours has the focus, or a dialog is over the page.
    let ready =
        "f = at(''); f.value = 'one two'; f.focus(); f.setSelectionRange(0, 3); log.length = 0; ''";
    let all = ["Select All", "Copy", "Cut", "Paste", "Delete", "Undo"];
    click(d, 20.0, 15.0);
    js(d, ready);
    d.perform(ours, NativeAction::Focus);
    // As for any two texts of an app: once ours gives up what is selected in it,
    // nothing is selected in the page either. So it is selected there again for
    // each of those that would change it.
    let (keep, change) = all.split_at(2);
    for item in keep {
        choose(d, item);
    }
    wrong.is("ours", js(d, "now('')"), "one two|0-3|");
    for item in change {
        js(d, "at('').setSelectionRange(0, 3); ''");
        choose(d, item);
        let heard = js(d, "at('').value + '|' + log.join(' ')");
        wrong.is(&format!("ours, {item}"), heard, "one two|");
    }
    wrong.is("ours copied", copied(d), "ours");
    click(d, 20.0, 15.0);
    js(d, ready);
    d.key_press(MAIN, Key::F(5), Modifiers::NONE);
    d.pump(SETTLE);
    assert!(shown.borrow().is_some(), "no dialog");
    js(d, "log.length = 0; ''");
    for item in all {
        // The primary menu, with libadwaita, does not even open.
        let _ = d.choose_menu_item(MAIN, &["Edit", item]);
        d.pump(SETTLE);
    }
    wrong.is("behind", js(d, "now('')"), "one two|0-3|");
    wrong.is("behind copied", copied(d), "ours");
    shown.take().unwrap().close();
    d.flush();
    d.pump(SETTLE);

    // Nor does the page hear them that is to go, while the next one loads.
    click(d, 20.0, 15.0);
    js(d, ready);
    let site = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = address.borrow().unwrap();
    url.set(format!("http://{}/", site.local_addr().unwrap()));
    d.flush();
    d.pump(SETTLE);
    for item in ["Copy", "Cut"] {
        choose(d, item);
    }
    wrong.is("loading", js(d, "now('')"), "one two|0-3|");
    wrong.is("loading copied", copied(d), "ours");
    // Nor what WebKit shows where none came.
    drop(site);
    let end = Instant::now() + WAIT;
    while (d.web_view_failures_reported(page) == 0 || d.web_view_loading(page) == Some(true))
        && Instant::now() < end
    {
        d.pump(Duration::from_millis(50));
    }
    d.pump(SETTLE);
    click(d, 20.0, 15.0);
    for item in ["Select All", "Copy"] {
        choose(d, item);
    }
    wrong.is("no page", copied(d), "ours");
    let _ = std::fs::remove_dir_all(dir);
    wrong.end();
}

fn the_edit_menu_works_in_a_grid() {
    let mut wrong = Wrong::default();
    for takes_text in [true, false] {
        let heard: Rc<RefCell<Vec<String>>> = Rc::default();
        let program = heard.clone();
        let shown: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
        let opened = shown.clone();
        let window = move || {
            let handle = CellGridHandle::new();
            handle.update(|f| {
                f.put(0, 0, "$ ", CellStyle::new());
            });
            let size = GridSize::Fixed {
                columns: 20,
                rows: 3,
            };
            let grid = CellGrid::new(&handle).label("console").size(size);
            let program = program.clone();
            let grid = match takes_text {
                true => grid.on_input(move |input| {
                    if !matches!(input, CellInput::Focus(_)) {
                        program.borrow_mut().push(format!("{input:?}"));
                    }
                }),
                false => grid,
            };
            let open = opens_a_dialog(&opened);
            Column::new().padding(8.0).child(grid).child(open).into()
        };
        let window = Window::new("Edit", window).size(300.0, 200.0);
        let mut driver = boot(App::new().window(window).menu_bar(edit_menu));
        let d = &mut driver;
        let id = only(d, WidgetKind::CellGrid);
        d.perform(id, NativeAction::Focus);
        d.pump(SETTLE);
        clipboard().set_text("before");
        let what = |item: &str| format!("takes text {takes_text}, {item}");
        for item in ["Undo", "Cut", "Delete"] {
            choose(d, item);
        }
        let none = d.cells(id).unwrap().selection.is_empty();
        wrong.is(&what("the rest"), none.to_string(), "true");
        choose(d, "Select All");
        let all = !d.cells(id).unwrap().selection.is_empty();
        wrong.is(&what("Select All"), all.to_string(), "true");
        choose(d, "Copy");
        wrong.is(&what("Copy"), copied(d), "$");
        wrong.is(&what("so far"), heard.borrow().join(" "), "");
        choose(d, "Paste");
        let want = if takes_text { "Paste(\"$\")" } else { "" };
        wrong.is(&what("Paste"), heard.borrow().join(" "), want);
        if takes_text {
            // F5 is the program's.
            continue;
        }
        d.perform(id, NativeAction::Focus);
        d.key_press(MAIN, Key::F(5), Modifiers::NONE);
        d.pump(SETTLE);
        assert!(shown.borrow().is_some(), "no dialog");
        clipboard().set_text("before");
        // The primary menu, with libadwaita, does not even open.
        let _ = d.choose_menu_item(MAIN, &["Edit", "Copy"]);
        d.pump(SETTLE);
        wrong.is("behind a dialog", copied(d), "before");
    }
    wrong.end();
}

/// The page with the focus, which writes down the keys it gets.
fn enter_page(d: &mut GtkTestDriver, page: WidgetId) {
    let there = "String(!!document.getElementById('f'))";
    let end = Instant::now() + WAIT;
    while d.evaluate_js(page, there, WAIT).unwrap() != "true" && Instant::now() < end {
        d.pump(Duration::from_millis(50));
    }
    let hear = "window.keys ??= (addEventListener('keydown', e => keys.push(e.key), true), []);
        keys.length = 0; const f = document.getElementById('f'); f.focus(); f.value = ''";
    d.evaluate_js(page, &format!("(() => {{ {hear}; return 'ok' }})()"), WAIT)
        .unwrap();
    d.pointer_move(page, 30.0, 18.0).unwrap();
    for pressed in [true, false] {
        d.pointer_button(1, pressed).unwrap();
        d.pump(SETTLE);
    }
    // The keys do come to it.
    d.key_press(MAIN, Key::F(8), Modifiers::NONE);
    d.pump(SETTLE);
    assert_eq!(page_got(d, page), "F8|", "the page has the keyboard");
    d.evaluate_js(page, "keys.length = 0, 'ok'", WAIT).unwrap();
}

/// What the page got, and what is in its field.
fn page_got(d: &mut GtkTestDriver, page: WidgetId) -> String {
    let got = "keys.filter(k => k != 'Shift').join(' ') + '|' + document.getElementById('f').value";
    d.evaluate_js(page, got, WAIT).unwrap()
}

const FIELD: &str = "data:text/html,<input id=f>";

/// F6 goes where Tab would go from the page, and with Shift back; a command of
/// the app's has it first.
fn f6_leaves_a_page() {
    let enabled: Rc<RefCell<Option<Signal<bool>>>> = Rc::default();
    let given = enabled.clone();
    let called = Rc::new(std::cell::Cell::new(0));
    let n = called.clone();
    let window = move || {
        let (n, on) = (n.clone(), signal(false));
        given.replace(Some(on));
        let f6 = Shortcut::new(Key::F(6), Modifiers::NONE);
        let command = Button::new("Command")
            .shortcut(f6)
            .enabled(move || on.get())
            .on_click(move || n.set(n.get() + 1));
        Column::new()
            .child(TextInput::new())
            .child(WebView::new(FIELD.to_string()).height(200.0))
            .child(Button::new("After").on_click(move || on.set(true)))
            .child(command)
            .into()
    };
    let mut driver = boot(App::new().window(Window::new("Keys", window)));
    let d = &mut driver;
    if !d.capabilities().web_view {
        return;
    }
    let page = only(d, WidgetKind::WebView);
    let before = only(d, WidgetKind::TextInput);
    let after = d
        .widgets()
        .into_iter()
        .map(|(id, _)| id)
        .find(|id| {
            d.snapshot(*id)
                .is_some_and(|s| s.text.as_deref() == Some("After"))
        })
        .expect("the button");
    for (modifiers, to) in [(Modifiers::NONE, after), (Modifiers::SHIFT, before)] {
        enter_page(d, page);
        d.key_press(MAIN, Key::F(6), modifiers);
        d.pump(SETTLE);
        let got = page_got(d, page);
        assert_eq!(
            (d.focused(), got.as_str()),
            (Some(to), "|"),
            "{modifiers:?}"
        );
    }
    d.perform(after, NativeAction::Click);
    enter_page(d, page);
    d.key_press(MAIN, Key::F(6), Modifiers::NONE);
    d.pump(SETTLE);
    assert_eq!(called.get(), 1);
    d.type_text(MAIN, "x");
    d.pump(SETTLE);
    assert_eq!(page_got(d, page), "x|x");
}

/// A page that has its keys first has the app's too, once each. What it does not
/// use the app gets, once, and F6 in any case.
fn a_page_that_comes_first_leaves_the_app_the_rest() {
    let log: Rc<RefCell<Vec<&str>>> = Rc::default();
    let said = log.clone();
    let window = move || {
        let say = |what| {
            let said = said.clone();
            move || said.borrow_mut().push(what)
        };
        let control = |c| Shortcut::new(Key::Character(c), Modifiers::CONTROL);
        let save = Button::new("Save").shortcut(control('s'));
        let cancel = Button::new("Cancel").role(ButtonRole::Cancel);
        let page = WebView::new(FIELD.to_string()).keys(WebKeys::PageFirst);
        Column::new()
            .child(page.height(200.0))
            .child(save.on_click(say("save")))
            .child(cancel.on_click(say("cancel")))
            .into()
    };
    let mut driver = boot(App::new().window(Window::new("Keys", window)));
    let d = &mut driver;
    if !d.capabilities().web_view {
        return;
    }
    let page = only(d, WidgetKind::WebView);
    enter_page(d, page);
    let veto = "(() => { addEventListener('keydown', e => window.veto && e.preventDefault()); \
        return 'ok' })()";
    d.evaluate_js(page, veto, WAIT).unwrap();
    for uses in [true, false] {
        d.evaluate_js(page, &format!("window.veto = {uses}, 'ok'"), WAIT)
            .unwrap();
        for (key, modifiers, pages, apps) in [
            (Key::Character('s'), Modifiers::CONTROL, "s|", "save"),
            (Key::Escape, Modifiers::NONE, "Escape|", "cancel"),
        ] {
            d.evaluate_js(page, "keys.length = 0, 'ok'", WAIT).unwrap();
            log.borrow_mut().clear();
            d.key_press(MAIN, key, modifiers);
            // What comes back takes its way through the page's process.
            let end = Instant::now() + Duration::from_secs(2);
            while Instant::now() < end && (uses || log.borrow().is_empty()) {
                d.pump(Duration::from_millis(50));
                std::thread::sleep(Duration::from_millis(10));
            }
            d.pump(SETTLE);
            let got = page_got(d, page).replace("Control ", "");
            assert_eq!(got, pages, "the page uses it: {uses}");
            let apps = if uses { vec![] } else { vec![apps] };
            assert_eq!(*log.borrow(), apps, "{key:?}, the page uses it: {uses}");
        }
    }
    d.type_text(MAIN, "x");
    d.pump(SETTLE);
    assert!(
        page_got(d, page).ends_with("|x"),
        "the page has the keyboard"
    );
    d.evaluate_js(page, "window.veto = true, 'ok'", WAIT)
        .unwrap();
    d.key_press(MAIN, Key::F(6), Modifiers::NONE);
    d.pump(SETTLE);
    assert_ne!(d.focused(), Some(page), "F6 leaves");
}

/// With nothing beside it the page has the key, and the keyboard still.
fn f6_of_a_page_alone() {
    let window = || WebView::new(FIELD.to_string()).height(200.0).into();
    let mut driver = boot(App::new().window(Window::new("Keys", window)));
    let d = &mut driver;
    if !d.capabilities().web_view {
        return;
    }
    let page = only(d, WidgetKind::WebView);
    enter_page(d, page);
    d.key_press(MAIN, Key::F(6), Modifiers::NONE);
    d.pump(SETTLE);
    d.type_text(MAIN, "x");
    d.pump(SETTLE);
    assert_eq!(page_got(d, page), "F6 x|x");
}

/// From a page in a dialog F6 goes to what is in the dialog, both ways.
fn f6_from_a_page_in_a_dialog() {
    let window = || {
        let _ = show_modal_overlay(OverlayPlacement::Center, || {
            let page = WebView::new(FIELD.to_string()).width(300.0).height(150.0);
            let inside = Button::new("Inside");
            Column::new().child(inside).child(page).into()
        });
        let behind = TextInput::new;
        Column::new().child(behind()).child(behind()).into()
    };
    let mut driver = boot(App::new().window(Window::new("Keys", window).size(480.0, 360.0)));
    let d = &mut driver;
    if !d.capabilities().web_view {
        return;
    }
    let page = only(d, WidgetKind::WebView);
    let inside = only(d, WidgetKind::Button);
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
        enter_page(d, page);
        d.key_press(MAIN, Key::F(6), modifiers);
        d.pump(SETTLE);
        let got = page_got(d, page);
        assert_eq!(
            (d.focused(), got.as_str()),
            (Some(inside), "|"),
            "{modifiers:?}"
        );
    }
}
