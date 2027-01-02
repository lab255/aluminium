//! Web views, for `content_probe`: `web` (a page, the messages both ways, the
//! mouse, typing and Tab), `web-ask` (who decides where a page goes), `web-fails`
//! (a page that is not there, and a browser that ends), `web-place` (what is
//! over the page, what cuts it, a menu, a dialog, hidden and gone), `web-keys`
//! (whose a key is), `web-f6`, `web-f6-alone` and `web-f6-dialog` (the way out of a page) and
//! `web-edit` (whose the Edit menu is).

use std::path::PathBuf;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_A, VK_DOWN, VK_F, VK_F10, VK_F4, VK_F6, VK_MENU, VK_V, VK_X,
};

use super::*;

/// What the driver asks the app for.
static ASK: AtomicU32 = AtomicU32::new(0);
const POST: u32 = 1;
const RELOAD: u32 = 2;
const DEAD: u32 = 3;
const BACK: u32 = 4;
const HIDE: u32 = 5;
const SHOW: u32 = 6;
const GONE: u32 = 7;
const DIALOG: u32 = 8;
const COVER: u32 = 9;
const SCROLL: u32 = 10;

/// The first page of a runner takes its browser's start.
const PAGE: Duration = Duration::from_secs(60);

fn ask(what: u32) {
    ASK.store(what, Ordering::SeqCst);
}

/// A page whose things are at fixed places, and which tells what happens to it.
fn page(name: &str, color: &str) -> String {
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><title>{name}</title><style>
body {{ margin: 0; background: {color}; font: 16px sans-serif; }}
body > * {{ position: absolute; left: 10px; width: 120px; height: 24px; box-sizing: border-box; }}
</style></head><body>
<input id="field" style="top: 10px">
<a href="b.html" style="top: 50px">to b</a>
<a href="c.html" style="top: 80px">to c</a>
<a href="b.html" target="_blank" style="top: 110px">b, a new window</a>
<button style="top: 140px">press</button>
<script>
  const say = (t) => window.aluminium.postMessage("{name} " + t);
  const field = document.getElementById("field");
  field.oninput = () => say("has " + field.value);
  field.onfocus = () => say("focus");
  field.onblur = () => say("blur");
  const button = document.querySelector("button");
  button.onclick = () => say("pressed");
  button.onfocus = () => say("at its button");
  window.aluminium.onmessage = (m) => say("heard " + m);
  onload = () => say("loaded");
</script></body></html>"#
    )
}

/// The pages `a`, `b` and `c`, in a directory of this run.
fn pages() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aluminium-pages-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, color) in [("a", "#00c800"), ("b", "#c800c8"), ("c", "#c8c800")] {
        std::fs::write(dir.join(format!("{name}.html")), page(name, color)).unwrap();
    }
    std::fs::write(dir.join("edit.html"), EDITED).unwrap();
    let cancels = r#"addEventListener("keydown", (e) => e.preventDefault(), true); onload ="#;
    std::fs::write(
        dir.join("cancels.html"),
        EDITED.replace("onload =", cancels),
    )
    .unwrap();
    dir
}

/// One that says what the Edit menu does to it.
const EDITED: &str = r#"<!doctype html><html><head><meta charset="utf-8"><title>edit</title><style>
body { margin: 0; background: #00c800; }
input { position: absolute; left: 10px; top: 10px; width: 120px; height: 24px; }
</style></head><body><input id="field"><script>
  const say = (t) => window.aluminium.postMessage("edit " + t);
  const field = document.getElementById("field");
  for (const t of ["copy", "cut", "paste"]) addEventListener(t, () => say(t), true);
  addEventListener("keydown", (e) => say("key [" + e.key + e.code + "]"), true);
  addEventListener("keyup", (e) => e.key || say("keyup"), true);
  field.oninput = () => say("has " + field.value);
  onload = () => say("loaded");
</script></body></html>"#;

pub(super) fn url(name: &str) -> String {
    let path = pages().join(name).display().to_string();
    format!("file:///{}", path.replace('\\', "/"))
}

/// An address for the log: the same on each machine.
fn short(url: &str) -> String {
    url.rsplit('/').next().unwrap_or(url).to_string()
}

fn web(handle: &WebViewHandle, address: impl Fn() -> String + 'static) -> Surface {
    web_with(handle, address, WebKeys::AppFirst)
}

fn web_with(
    handle: &WebViewHandle,
    address: impl Fn() -> String + 'static,
    keys: WebKeys,
) -> Surface {
    let page = WebView::new(address)
        .keys(keys)
        .handle(handle)
        .on_navigated(|url| say(format!("at {}", short(&url))))
        .on_title_changed(|title| say(format!("title {title}")))
        .on_message(say)
        .on_navigation(|request| {
            let new = if request.new_window { " new" } else { "" };
            say(format!(
                "asks {}{new} {:?}",
                short(&request.url),
                request.kind
            ));
            request.url.ends_with("b.html")
        })
        .on_load_failed(|failure| {
            say(format!(
                "failed {} {:?}",
                short(&failure.url),
                failure.reason
            ));
        });
    Surface::new()
        .child(page.height(200.0))
        .height(200.0)
        .test_id("web")
}

fn view() -> View {
    let handle = WebViewHandle::new();
    let address = signal(url("a.html"));
    let (hidden, gone, cover) = (signal(false), signal(false), signal(false));
    let page = handle.clone();
    interval(10, move || {
        let what = ASK.swap(0, Ordering::SeqCst);
        match what {
            0 => return,
            POST => _ = page.post_message("hello"),
            RELOAD => _ = page.reload(),
            DEAD => address.set(url("none.html")),
            BACK => address.set(url("a.html")),
            HIDE => hidden.set(true),
            SHOW => hidden.set(false),
            GONE => gone.set(true),
            COVER => cover.set(true),
            DIALOG => {
                let no = AlertButton::new("No").role(ButtonRole::Cancel);
                show_alert(AlertOptions::new("Sure?").button(no), |_| say("answered"));
            }
            _ => {}
        }
        say(format!("did {what}"));
    })
    .detach();
    let view = move || match gone.get() {
        true => Column::new().height(200.0).into(),
        false => {
            let page = web(&handle, move || address.get());
            page.hidden(move || hidden.get()).into()
        }
    };
    Column::new()
        .padding(20.0)
        .gap(10.0)
        .child(plain("before"))
        .child(Dyn::new(view))
        .child(plain("after").role(ButtonRole::Default))
        .into()
}

impl Driver {
    /// A place in the page, in its own units.
    fn in_page(&self, x: f64, y: f64) -> POINT {
        let r = self.rect("web");
        // SAFETY: a plain query.
        let scale = f64::from(unsafe { GetDpiForWindow(self.hwnd) }) / 96.0;
        POINT {
            x: r.left + (x * scale).round() as i32,
            y: r.top + (y * scale).round() as i32,
        }
    }

    /// The app says `line` after `at`, as soon as a browser can.
    fn page_says(&self, line: &str, at: usize) -> bool {
        let end = Instant::now() + PAGE;
        let mut heard = false;
        while !heard && Instant::now() < end {
            heard = self.since(at).iter().any(|said| said == line);
            std::thread::sleep(Duration::from_millis(20));
        }
        check(line, heard, self.since(at));
        heard
    }

    /// Another program goes through the window, and comes to its end.
    fn is_read(&self, what: &str) {
        let program = std::env::current_exe().unwrap();
        let window = (self.hwnd.0 as isize).to_string();
        let out = std::process::Command::new(program)
            .args(["tree", &window])
            .output();
        let out = out.unwrap().stdout;
        let out = String::from_utf8_lossy(&out);
        let lines = out.lines().filter(|l| l.starts_with("UIA"));
        let fields = out.matches("id=\"field\"").count();
        let saw = (lines.count(), fields);
        check(what, saw.0 < 100 && saw.1 == 1, saw);
    }

    fn is_drawn(&self, what: &str, at: POINT, color: &str) {
        let mut saw = String::new();
        let done = wait(|| {
            saw = desk::pixel(at);
            saw == color
        });
        check(what, done, (saw, color));
    }
}

fn drive(ui: fn() -> View, drive: fn(&Driver)) {
    let window = Window::new("Content", ui).size(420.0, 420.0);
    let menus = || MenuBar::new().menu(Menu::new("File").item(MenuItem::new("New", || say("New"))));
    let app = App::new().menu_bar(menus).window(window);
    let done = run(app, WinUiBackend::new(), drive);
    check("the app ends well", done.is_ok(), done);
    let _ = std::fs::remove_dir_all(pages());
}

const GREEN: &str = "#00c800";
const PINK: &str = "#c800c8";

pub fn web_view() {
    drive(view, |d| {
        let start = Instant::now();
        // The keyboard is in the view before there is a page.
        d.click("before");
        d.key(VK_TAB);
        let early = !d.since(0).iter().any(|s| s == "a loaded");
        d.page_says("a loaded", 0);
        println!("RESULT Tab was early: {early}");
        d.settle();
        // A page that was there already took that key itself.
        let mut at = 0;
        if early {
            at = d.mark();
            d.key(VK_TAB);
        }
        d.page_says("a focus", at);
        println!("RESULT the first page: {:?}", start.elapsed());
        d.settle();
        let said = d.since(0);
        let order: Vec<_> = (said.iter())
            .filter(|s| ["at a.html", "title a", "a loaded"].contains(&&***s))
            .collect();
        check("each once", order.len() == 3, &order);
        check(
            "nobody asked",
            !said.iter().any(|s| s.starts_with("asks")),
            (),
        );
        d.is_drawn("the page", d.in_page(300.0, 100.0), GREEN);
        d.look("web");

        let at = d.mark();
        ask(POST);
        d.page_says("a heard hello", at);
        let at = d.mark();
        desk::click(d.in_page(40.0, 152.0));
        d.page_says("a pressed", at);

        // Typing, and who has the focus.
        let at = d.mark();
        d.click("before");
        d.ends(
            "the focus before it",
            at,
            &["focus before true", "clicked before"],
        );
        let at = d.mark();
        desk::click(d.in_page(60.0, 22.0));
        d.page_says("a focus", at);
        d.page_says("focus before false", at);
        desk::type_text("über");
        d.page_says("a has über", at);
        // Its links, its button, and out.
        let at = d.mark();
        for _ in 0..5 {
            d.key(VK_TAB);
        }
        d.page_says("focus after true", at);
        d.until("Tab goes on after the page", || d.focused() == "after");
        let at = d.mark();
        d.key_with(VK_TAB, VK_SHIFT);
        d.page_says("a at its button", at);
        d.key(VK_SPACE);
        d.page_says("a pressed", at);
        for _ in 0..4 {
            d.key_with(VK_TAB, VK_SHIFT);
        }
        let back = d.page_says("a focus", at);
        check("back to its field", back, d.since(at));
        d.key_with(VK_TAB, VK_SHIFT);
        d.until("and to what is before it", || d.focused() == "before");
        // By the keyboard from the other side.
        let at = d.mark();
        d.key(VK_TAB);
        d.page_says("a focus", at);
        desk::type_text("x");
        d.page_says("a has x", at);
    });
}

pub fn asks() {
    drive(view, |d| {
        d.page_says("a loaded", 0);
        let at = d.mark();
        desk::click(d.in_page(20.0, 92.0));
        d.page_says("asks c.html LinkActivated", at);
        d.settle();
        let went = d.since(at).iter().any(|s| s.starts_with("at "));
        check("refused, it stays", !went, d.since(at));
        d.is_drawn("the page", d.in_page(300.0, 100.0), GREEN);
        ask(POST);
        d.page_says("a heard hello", at);

        let at = d.mark();
        desk::click(d.in_page(20.0, 62.0));
        d.page_says("asks b.html LinkActivated", at);
        d.page_says("at b.html", at);
        d.page_says("title b", at);
        d.is_drawn("the other page", d.in_page(300.0, 100.0), PINK);
        // A new window opens here or not at all.
        let at = d.mark();
        desk::click(d.in_page(20.0, 122.0));
        d.page_says("asks b.html new LinkActivated", at);
        d.page_says("at b.html", at);
        d.settle();
        // Messages are for the app's own page, and not for where a link led.
        let heard = d.since(at).iter().any(|s| s.starts_with("b "));
        check("the app hears nothing of another page", !heard, d.since(at));
        // The app's own are not asked about.
        let at = d.mark();
        ask(BACK);
        d.settle();
        ask(DEAD);
        d.page_says("failed none.html Other", at);
        let asked = d.since(at).iter().any(|s| s.starts_with("asks"));
        check("the app is not asked about its own", !asked, d.since(at));
    });
}

pub fn fails() {
    drive(view, |d| {
        d.page_says("a loaded", 0);
        let at = d.mark();
        ask(DEAD);
        d.page_says("failed none.html Other", at);
        let at = d.mark();
        ask(BACK);
        d.page_says("a loaded", at);
        let at = d.mark();
        ask(RELOAD);
        d.page_says("a loaded", at);
        d.click("before");
        desk::click(d.in_page(60.0, 22.0));
        d.page_says("a focus", at);
        // The browser ends, all its programs with it: on a machine for tests.
        for turn in 1..=2 {
            let at = d.mark();
            let ended = std::process::Command::new("taskkill")
                .args(["/F", "/T", "/IM", "msedgewebview2.exe"])
                .output();
            println!("RESULT {turn}: ended {:?}", ended.map(|o| o.status.code()));
            d.page_says("a loaded", at);
            d.is_drawn("the page again", d.in_page(300.0, 100.0), GREEN);
            let went = d.since(at).iter().any(|s| s.starts_with("focus"));
            check("the view keeps the focus", !went, d.since(at));
            d.key(VK_TAB);
            d.page_says("a focus", at);
            let at = d.mark();
            desk::click(d.in_page(40.0, 152.0));
            d.page_says("a pressed", at);
            ask(POST);
            d.page_says("a heard hello", at);
            desk::click(d.in_page(60.0, 22.0));
            desk::type_text("x");
            d.page_says("a has x", at);
        }
        d.look("web-fails");
        d.is_read("another program reads the page that came after");
    });
}

/// A page in a scroll view, in a surface with round corners, and a surface over
/// both.
fn placed() -> View {
    let handle = WebViewHandle::new();
    let (cover, hidden) = (signal(false), signal(false));
    let (gone, menu) = (signal(false), signal(0));
    interval(10, move || {
        let what = ASK.swap(0, Ordering::SeqCst);
        match what {
            0 => return,
            COVER => cover.set(true),
            HIDE => hidden.set(true),
            SHOW => hidden.set(false),
            GONE => gone.set(true),
            DIALOG => {
                let no = AlertButton::new("No").role(ButtonRole::Cancel);
                show_alert(AlertOptions::new("Sure?").button(no), |_| say("answered"));
            }
            SCROLL => menu.set(menu.get() + 1),
            _ => {}
        }
        say(format!("did {what}"));
    })
    .detach();
    let page = move || match gone.get() {
        true => Column::new().height(200.0).into(),
        false => Surface::new()
            .corner_radius(40.0)
            .background(Rgba::rgb(0, 0, 255))
            .height(200.0)
            .child(web(&handle, || url("a.html")).hidden(move || hidden.get()))
            .into(),
    };
    let content = Column::new().child(Dyn::new(page)).child(
        Surface::new()
            .height(600.0)
            .background(Rgba::rgb(200, 200, 200)),
    );
    Column::new()
        .padding(20.0)
        .gap(10.0)
        .child(plain("before"))
        .child(
            Column::new()
                .height(280.0)
                .child(Scroll::new(content).height(280.0))
                .child(
                    Surface::new()
                        .width(80.0)
                        .height(60.0)
                        .margin(Edges {
                            top: -280.0,
                            ..Edges::default()
                        })
                        .background(Rgba::rgb(255, 0, 0))
                        .on_click(|| say("clicked over"))
                        .hidden(move || !cover.get())
                        .test_id("over"),
                ),
        )
        .into()
}

pub fn place() {
    drive(placed, |d| {
        d.page_says("a loaded", 0);
        let inner = d.in_page(300.0, 100.0);
        d.is_drawn("the page", inner, GREEN);
        let (corner, beside) = (d.in_page(3.0, 3.0), d.in_page(-5.0, 3.0));
        let drawn = (desk::pixel(corner), desk::pixel(beside));
        check("its corner is cut", drawn.0 == drawn.1, drawn);
        d.look("web-uncovered");
        d.is_read("another program reads it");
        let field = d.in_page(60.0, 22.0);

        // Something over it, which has the press, and the page beside it.
        let at = d.mark();
        ask(COVER);
        d.page_says("did 9", at);
        d.is_drawn("something over it", d.in_page(40.0, 30.0), "#ff0000");
        desk::click(d.in_page(40.0, 30.0));
        d.page_says("clicked over", at);
        let page = d.since(at).iter().any(|s| s.starts_with("a "));
        check("the page has nothing of it", !page, d.since(at));
        desk::click(d.in_page(40.0, 152.0));
        d.page_says("a pressed", at);
        d.look("web-place");

        // A menu by the keyboard, and the page has the keyboard again.
        let at = d.mark();
        desk::click(d.in_page(110.0, 22.0));
        d.page_says("a focus", at);
        desk::type_text("1");
        d.page_says("a has 1", at);
        desk::click(d.in_page(10.0, -82.0));
        d.settle();
        d.key(VK_DOWN);
        d.look("web-menu");
        d.is_read("with a menu open");
        d.key(VK_RETURN);
        d.page_says("New", at);
        desk::type_text("2");
        d.page_says("a has 12", at);

        // A dialog: the page has neither the keys nor the mouse.
        let at = d.mark();
        ask(DIALOG);
        d.page_says("did 8", at);
        std::thread::sleep(Duration::from_millis(500));
        desk::type_text("3");
        desk::click(d.in_page(20.0, 152.0));
        d.settle();
        let page = d
            .since(at)
            .iter()
            .any(|s| s == "a pressed" || s == "a has 123");
        check("behind a dialog it has nothing", !page, d.since(at));
        d.look("web-dialog");
        d.key(VK_ESCAPE);
        d.page_says("answered", at);
        desk::type_text("4");
        d.page_says("a has 124", at);
        d.is_read("after a dialog");

        // Scrolled: cut by the view it is in.
        let before = d.rect("before");
        desk::wheel(d.in_page(300.0, 100.0), -1);
        d.settle();
        std::thread::sleep(Duration::from_millis(600));
        let moved = d.rect("web");
        println!("RESULT scrolled: {before:?} {moved:?}");
        d.look("web-scrolled");

        let at = d.mark();
        ask(HIDE);
        d.page_says("did 5", at);
        d.is_drawn("hidden", inner, "#0000ff");
        ask(SHOW);
        d.page_says("did 6", at);
        d.is_drawn("shown again", inner, GREEN);
        let at = d.mark();
        ask(GONE);
        d.page_says("did 7", at);
        d.settle();
        d.click("before");
        d.page_says("clicked before", at);
        desk::click(field);
        d.settle();
        let page = d.since(at).iter().any(|s| s.starts_with("a "));
        check("gone", !page, d.since(at));
    });
}

/// Whose a key is while a page has the keyboard.
pub fn keys() {
    let window = Window::new("Content", view).size(420.0, 420.0);
    let menus = || {
        let new = MenuItem::new("New", || say("New"))
            .shortcut(Shortcut::new(Key::Character('k'), Modifiers::CONTROL));
        let file = Menu::new("File").item(new);
        MenuBar::new().menu(file).menu(Menu::standard_edit())
    };
    let app = App::new().menu_bar(menus).window(window);
    let done = run(app, WinUiBackend::new(), |d| {
        d.page_says("a loaded", 0);
        d.settle();
        let at = d.mark();
        desk::click(d.in_page(60.0, 22.0));
        d.page_says("a focus", at);
        let beat = || std::thread::sleep(Duration::from_millis(500));
        // The menu bar, and back: the page has the next letter.
        let mut text = String::new();
        let mut types = |what: &str, at: usize| {
            desk::type_text("x");
            text.push('x');
            d.page_says(&format!("a has {text}"), at);
            let wrong = |s: &&String| s.starts_with("a has") && **s != format!("a has {text}");
            let said = d.since(at);
            check(what, !said.iter().any(|s| wrong(&s)), said);
        };
        for way in ["F10", "Alt", "Alt+F"] {
            let at = d.mark();
            match way {
                "F10" => d.key(VK_F10),
                "Alt" => d.key(VK_MENU),
                _ => d.key_with(VK_F, VK_MENU),
            }
            beat();
            if way == "Alt+F" {
                d.look("web-alt-f");
            } else {
                d.key(VK_DOWN);
                beat();
            }
            d.key(VK_RETURN);
            d.page_says("New", at);
            beat();
            types(&format!("{way}, and nothing else is typed"), at);
        }
        let at = d.mark();
        d.key_with(VK_K, VK_CONTROL);
        d.page_says("New", at);
        types("a shortcut", at);
        // What one edits with is the page's, though the menu has it too.
        let at = d.mark();
        d.key_with(VK_A, VK_CONTROL);
        d.key_with(VK_X, VK_CONTROL);
        d.page_says("a has ", at);
        check(
            "cut from the page",
            desk::clipboard() == "xxxx",
            desk::clipboard(),
        );
        d.key_with(VK_V, VK_CONTROL);
        d.page_says("a has xxxx", at);
        // Return is the page's, and not the default button's.
        let at = d.mark();
        d.key(VK_RETURN);
        beat();
        d.settle();
        let clicked = d.since(at).iter().any(|s| s.starts_with("clicked"));
        check("Return is the page's", !clicked, d.since(at));
    });
    check("the app ends well", done.is_ok(), done);
}

fn first() -> View {
    let address = url("edit.html");
    let page = web_with(
        &WebViewHandle::new(),
        move || address.clone(),
        WebKeys::PageFirst,
    );
    Column::new()
        .padding(20.0)
        .gap(10.0)
        .child(plain("before"))
        .child(page)
        .child(plain("after").role(ButtonRole::Cancel))
        .into()
}

/// A page that has its keys first has the app's too. F6 leaves it, and then they
/// are the app's.
pub fn keys_page() {
    let window = Window::new("Content", first).size(420.0, 420.0);
    let menus = || {
        let new = MenuItem::new("New", || say("New"))
            .shortcut(Shortcut::new(Key::Character('k'), Modifiers::CONTROL));
        MenuBar::new().menu(Menu::new("File").item(new))
    };
    let app = App::new().menu_bar(menus).window(window);
    let done = run(app, WinUiBackend::new(), |d| {
        d.page_says("edit loaded", 0);
        d.settle();
        desk::click(d.in_page(60.0, 22.0));
        d.settle();
        let mut text = String::new();
        for (held, key, heard) in [
            (Some(VK_CONTROL), VK_K, "edit key [kKeyK]"),
            (None, VK_ESCAPE, "edit key [EscapeEscape]"),
            (Some(VK_MENU), VK_F, "edit key [fKeyF]"),
            (None, VK_F10, "edit key [F10F10]"),
            (None, VK_MENU, "edit key [AltAltLeft]"),
        ] {
            let at = d.mark();
            match held {
                Some(held) => d.key_with(key, held),
                None => d.key(key),
            }
            d.page_says(heard, at);
            std::thread::sleep(Duration::from_millis(500));
            // An open menu would have this.
            desk::type_text("x");
            text.push('x');
            d.page_says(&format!("edit has {text}"), at);
            let said = d.since(at);
            let app = |s: &String| s == "New" || s.starts_with("clicked");
            check("the app does nothing", !said.iter().any(app), said);
        }
        d.key(VK_F6);
        d.until("F6 leaves", || d.focused() == "after");
        let at = d.mark();
        d.key_with(VK_K, VK_CONTROL);
        d.page_says("New", at);
        d.key(VK_ESCAPE);
        d.page_says("clicked after", at);
    });
    check("the app ends well", done.is_ok(), done);
}

/// The window stays open when it is asked to close.
static KEEP: AtomicBool = AtomicBool::new(false);

fn closing(keys: WebKeys) -> View {
    on_close_requested(|| {
        say("asked to close");
        match KEEP.load(Ordering::SeqCst) {
            true => CloseDecision::Cancel,
            false => CloseDecision::Close,
        }
    });
    let address = url("cancels.html");
    web_with(&WebViewHandle::new(), move || address.clone(), keys).into()
}

/// Alt+F4 asks the window to close, once, though the page cancels every key.
fn closes(d: &Driver) {
    // A driver that gives up must not leave the app standing.
    struct Kept;
    impl Drop for Kept {
        fn drop(&mut self) {
            KEEP.store(false, Ordering::SeqCst);
        }
    }
    KEEP.store(true, Ordering::SeqCst);
    let _kept = Kept;
    d.page_says("edit loaded", 0);
    d.settle();
    desk::click(d.in_page(60.0, 22.0));
    d.settle();
    let at = d.mark();
    d.key(VK_V);
    d.page_says("edit key [vKeyV]", at);
    for press in ["Alt+F4", "Alt+F4 again"] {
        let at = d.mark();
        d.key_with(VK_F4, VK_MENU);
        let asked = || {
            (d.since(at).iter())
                .filter(|s| *s == "asked to close")
                .count()
        };
        d.until("the window is asked", || asked() > 0);
        // A second one would come behind it.
        std::thread::sleep(Duration::from_millis(500));
        check(&format!("{press} asks once"), asked() == 1, asked());
    }
}

/// With the app's shortcuts first in the page.
pub fn closes_app_first() {
    drive(|| closing(WebKeys::AppFirst), closes);
}

/// With the page's keys first.
pub fn closes_page_first() {
    drive(|| closing(WebKeys::PageFirst), closes);
}

/// F6 goes where Tab would go from the page, and with Shift back.
pub fn f6() {
    drive(view, |d| {
        d.page_says("a loaded", 0);
        d.settle();
        for (shift, to) in [(false, "after"), (true, "before")] {
            let at = d.mark();
            desk::click(d.in_page(60.0, 22.0));
            d.page_says("a focus", at);
            d.settle();
            match shift {
                false => d.key(VK_F6),
                true => d.key_with(VK_F6, VK_SHIFT),
            }
            d.until(&format!("F6 to {to}"), || d.focused() == to);
            d.page_says("a blur", at);
        }
    });
}

fn alone() -> View {
    let address = url("edit.html");
    web(&WebViewHandle::new(), move || address.clone()).into()
}

/// A page with nothing beside it has the key.
pub fn f6_alone() {
    drive(alone, |d| {
        d.page_says("edit loaded", 0);
        d.settle();
        desk::click(d.in_page(60.0, 22.0));
        d.settle();
        let at = d.mark();
        d.key(VK_F6);
        d.page_says("edit key [F6F6]", at);
        desk::type_text("x");
        d.page_says("edit has x", at);
    });
}

fn in_dialog() -> View {
    let address = url("a.html");
    let _ = show_modal_overlay(OverlayPlacement::Center, move || {
        let address = address.clone();
        let page = web(&WebViewHandle::new(), move || address.clone());
        Column::new()
            .width(300.0)
            .child(plain("inside"))
            .child(page)
            .into()
    });
    Column::new()
        .child(plain("before"))
        .child(plain("after"))
        .into()
}

/// From a page in a dialog it stays in there, both ways.
pub fn f6_dialog() {
    drive(in_dialog, |d| {
        d.page_says("a loaded", 0);
        d.settle();
        for shift in [false, true] {
            let at = d.mark();
            desk::click(d.in_page(60.0, 22.0));
            d.page_says("a focus", at);
            d.settle();
            match shift {
                false => d.key(VK_F6),
                true => d.key_with(VK_F6, VK_SHIFT),
            }
            let what = format!("in the dialog, with Shift: {shift}");
            d.until(&what, || d.focused() == "inside");
        }
    });
}

fn with_field() -> View {
    let ours = signal(String::new());
    let address = url("edit.html");
    Column::new()
        .padding(20.0)
        .gap(10.0)
        .child(
            TextInput::new()
                .control_style(ControlStyle::Native)
                .text(move || ours.get())
                .on_input(move |text| {
                    say(format!("ours {text}"));
                    ours.set(text);
                })
                .test_id("ours"),
        )
        .child(web(&WebViewHandle::new(), move || address.clone()))
        .into()
}

/// The commands of the Edit menu, picked with the mouse: the page's that has the
/// keyboard, and no page's while a field of ours has it.
pub fn edits() {
    let window = Window::new("Content", with_field).size(420.0, 420.0);
    let app = App::new().menu_bar(menu_cases::edit_bar).window(window);
    let done = run(app, WinUiBackend::new(), |d| {
        d.page_says("edit loaded", 0);
        d.settle();
        desk::set_clipboard("nothing").unwrap();
        desk::click(d.in_page(60.0, 22.0));
        let at = d.mark();
        desk::type_text("one");
        d.page_says("edit has one", at);
        let key = "edit key []";
        // What the page says of each, and the clipboard after it.
        for (nth, name, lines, has) in [
            (6, "Select All", &[key] as &[&str], "nothing"),
            (3, "Copy", &[key, "edit copy"], "one"),
            (2, "Cut", &[key, "edit cut", "edit has "], "one"),
            (4, "Paste", &[key, "edit paste", "edit has one"], "one"),
            (6, "Select All", &[key], "one"),
            (5, "Delete", &[key, "edit has "], "one"),
            (1, "Undo", &[key, "edit has one"], "one"),
        ] {
            let at = d.mark();
            menu_cases::choose(d, nth);
            d.page_says(lines[lines.len() - 1], at);
            // What comes too much comes soon.
            std::thread::sleep(Duration::from_millis(200));
            let mut said = d.since(at);
            said.retain(|line| line.starts_with("edit"));
            check(&format!("{name}, in the page"), said == lines, said);
            check(
                &format!("{name}: the clipboard"),
                desk::clipboard() == has,
                desk::clipboard(),
            );
        }
        d.click("ours");
        d.settle();
        desk::type_text("two");
        d.settle();
        let at = d.mark();
        for nth in [6, 2, 4, 4, 1] {
            menu_cases::choose(d, nth);
        }
        std::thread::sleep(Duration::from_millis(200));
        let said = d.since(at);
        let mut ours = said.clone();
        ours.retain(|line| line.starts_with("ours"));
        let good = ours.starts_with(&["ours ", "ours two", "ours twotwo"].map(String::from));
        check("in our field", good, ours);
        let page = said.iter().any(|line| line.starts_with("edit"));
        check("and the page hears nothing", !page, said.clone());
    });
    check("the app ends well", done.is_ok(), done);
    let _ = std::fs::remove_dir_all(pages());
}
