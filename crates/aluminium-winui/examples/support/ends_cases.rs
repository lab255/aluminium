//! Where something ends, for `content_probe`: `nothing` (Tab where nothing
//! takes the focus), `behind` (UI Automation behind a dialog), `handles` (two
//! prepared backends on one thread) and `kept` (a core that outlives WinUI).

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

use aluminium_core::components::content::{Cell, Table, TableColumn, TableColumnWidth};
use aluminium_core::protocol::{TextMeasurer, TextStyle};
use aluminium_core::UiCore;
use windows::core::{IUnknown, IUnknown_Vtbl, Interface, GUID, HRESULT};
use windows::Win32::Foundation::{E_NOINTERFACE, S_OK};
use windows::Win32::System::Com::IAgileObject;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

use super::*;

/// The app turns the button on (1) or off (2), or hides the checkbox (3) and
/// shows it again (4), or turns it round (5).
static SET: AtomicU32 = AtomicU32::new(0);

fn one_button() -> View {
    let on = signal(false);
    interval(20, move || {
        match SET.swap(0, Ordering::SeqCst) {
            0 => return,
            what => on.set(what == 1),
        }
        say(format!("set {}", on.get_untracked()));
    })
    .detach();
    Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(Text::new("Nothing else"))
        .child(plain("only").enabled(move || on.get()))
        .into()
}

pub fn nothing_to_focus() {
    let window = Window::new("Content", one_button).size(320.0, 240.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        let nothing = |when: &str| {
            for (key, modifier) in [("Tab", None), ("Shift+Tab", Some(VK_SHIFT))] {
                let at = d.mark();
                for _ in 0..3 {
                    desk::key_with(VK_TAB, modifier);
                }
                d.told(&format!("{key}, {when}"), at, &[]);
            }
        };
        let set = |on: u32, lines: &[&str]| {
            let at = d.mark();
            SET.store(on, Ordering::SeqCst);
            d.told("the app sets it", at, lines);
        };
        nothing("nothing takes the focus");
        set(1, &["set true"]);
        let at = d.mark();
        d.key(VK_TAB);
        d.told("Tab, now it does", at, &["focus only true"]);
        for modifier in [None, Some(VK_SHIFT)] {
            desk::key_with(VK_TAB, modifier);
            d.settle();
            d.until("the only one keeps it", || d.focused() == "only");
        }
        set(2, &["set false", "focus only false"]);
        nothing("it went with the focus");
        set(1, &["set true"]);
        let at = d.mark();
        d.key_with(VK_TAB, VK_SHIFT);
        d.told("Shift+Tab, on again", at, &["focus only true"]);
    });
    check("the app ends well", done.is_ok(), done);
}

const WORDS: &str = "one two three";

/// `length` characters of the words from `from`, as another program has them.
fn part(d: &Driver, from: i32, length: i32) -> IUIAutomationTextRange {
    let text: IUIAutomationTextPattern = d.pattern("words", UIA_TextPatternId);
    // SAFETY: a UI Automation client.
    let part = unsafe {
        text.DocumentRange().and_then(|part| {
            let unit = TextUnit_Character;
            let rest = from + length - WORDS.len() as i32;
            part.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, unit, from)?;
            part.MoveEndpointByUnit(TextPatternRangeEndpoint_End, unit, rest)?;
            Ok(part)
        })
    };
    part.unwrap()
}

fn selected(d: &Driver) -> String {
    let text: IUIAutomationTextPattern = d.pattern("words", UIA_TextPatternId);
    // SAFETY: plain reads.
    let text = unsafe {
        text.GetSelection()
            .and_then(|all| all.GetElement(0))
            .and_then(|part| part.GetText(-1))
    };
    text.unwrap_or_default().to_string()
}

/// One of each kind that another program can work, bound to what the label
/// shows.
fn worked() -> View {
    let (check, switch) = (signal(false), signal(false));
    let (radio, select) = (signal(0), signal(0));
    let slider = signal(5.0);
    let gone = signal(false);
    let text = signal(String::from("one"));
    interval(20, move || {
        match SET.swap(0, Ordering::SeqCst) {
            0 => return,
            5 => {
                check.update(|on| *on = !*on);
                return say(format!("set check {}", check.get_untracked()));
            }
            what => gone.set(what == 3),
        }
        say(format!("gone {}", gone.get_untracked()));
    })
    .detach();
    let all = move || {
        let (check, switch, radio) = (check.get(), switch.get(), radio.get());
        let (slider, select, text) = (slider.get(), select.get(), text.get());
        format!("{check} {switch} {radio} {slider} {select} [{text}]")
    };
    let mut rows = Column::new();
    for i in 0..9 {
        rows = rows.child(Text::new(format!("Row {i}")));
    }
    let names = |names: [&str; 3]| names.map(String::from).to_vec();
    Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(Text::dynamic(all).test_id("all"))
        .child(Text::new(WORDS).selectable(true).test_id("words"))
        .child(
            Checkbox::new("Check")
                .control_style(ControlStyle::Native)
                .checked(move || check.get())
                .on_toggle(move |on| {
                    say(format!("check {on}"));
                    check.set(on);
                })
                .hidden(move || gone.get())
                .test_id("check"),
        )
        .child(
            Switch::new()
                .control_style(ControlStyle::Native)
                .checked(move || switch.get())
                .on_toggle(move |on| {
                    say(format!("switch {on}"));
                    switch.set(on);
                })
                .test_id("switch"),
        )
        .child(
            RadioGroup::new(names(["One", "Two", "Three"]))
                .control_style(ControlStyle::Native)
                .selected(move || radio.get())
                .on_select(move |i| {
                    say(format!("radio {i}"));
                    radio.set(i);
                })
                .test_id("radio"),
        )
        .child(
            Slider::new(0.0, 10.0)
                .control_style(ControlStyle::Native)
                .value(move || slider.get())
                .on_change(move |v| {
                    say(format!("slider {v}"));
                    slider.set(v);
                })
                .test_id("slider"),
        )
        .child(
            Select::new(names(["A", "B", "C"]))
                .control_style(ControlStyle::Native)
                .selected(move || select.get())
                .on_select(move |i| {
                    say(format!("select {i}"));
                    select.set(i);
                })
                .test_id("select"),
        )
        .child(
            TextInput::new()
                .control_style(ControlStyle::Native)
                .text(move || text.get())
                .on_input(move |typed| {
                    say(format!("field {typed}"));
                    text.set(typed);
                })
                .test_id("field"),
        )
        .child(
            Column::new()
                .height(40.0)
                .child(Scroll::new(rows).test_id("view")),
        )
        .child(
            Button::new("press")
                .control_style(ControlStyle::Native)
                .test_id("press")
                .on_click(|| say("clicked press")),
        )
        .child(
            Surface::new()
                .on_click(|| say("clicked card"))
                .width(80.0)
                .height(24.0)
                .test_id("card"),
        )
        .child(
            Button::new("ask")
                .control_style(ControlStyle::Native)
                .test_id("ask")
                .on_click(|| {
                    let options = AlertOptions::new("Sure?")
                        .button(AlertButton::new("Yes").role(ButtonRole::Default));
                    show_alert(options, |which| say(format!("answered {which:?}")));
                }),
        )
        .into()
}

fn other() -> View {
    let on = signal(false);
    Column::new()
        .padding(20.0)
        .child(
            Checkbox::new("Other")
                .control_style(ControlStyle::Native)
                .checked(move || on.get())
                .on_toggle(move |v| {
                    say(format!("other {v}"));
                    on.set(v);
                })
                .test_id("other"),
        )
        .into()
}

/// The names of the controls that turned on or off, as another program hears
/// of it.
static TURNED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// What listens. By hand: `windows::core::implement` names the crate
/// `windows_core`, and that is another version here than the one `windows`
/// uses. The object has no state and lives as long as the process.
#[repr(transparent)]
struct Turned(&'static IUIAutomationPropertyChangedEventHandler_Vtbl);

static TURNS: Turned = Turned(&IUIAutomationPropertyChangedEventHandler_Vtbl {
    base__: IUnknown_Vtbl {
        QueryInterface: turned_is,
        AddRef: turned_count,
        Release: turned_count,
    },
    HandlePropertyChangedEvent: turned,
});

impl Turned {
    fn listener() -> IUIAutomationPropertyChangedEventHandler {
        let this = &TURNS as *const Turned as *mut c_void;
        // SAFETY: a COM object of that interface; it is never freed, so the
        // count does not matter.
        unsafe { IUIAutomationPropertyChangedEventHandler::from_raw(this) }
    }
}

unsafe extern "system" fn turned_is(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    let known = [
        IUnknown::IID,
        IAgileObject::IID,
        IUIAutomationPropertyChangedEventHandler::IID,
    ];
    // SAFETY: COM's contract of `QueryInterface`.
    unsafe {
        let is = known.contains(&*iid);
        *out = if is { this } else { std::ptr::null_mut() };
        if is {
            S_OK
        } else {
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn turned_count(_: *mut c_void) -> u32 {
    1
}

unsafe extern "system" fn turned(
    _: *mut c_void,
    sender: *mut c_void,
    _: UIA_PROPERTY_ID,
    value: VARIANT,
) -> HRESULT {
    // The caller's to clear.
    std::mem::forget(value);
    // SAFETY: the sender is lent for the call; a plain read.
    let id = unsafe {
        IUIAutomationElement::from_raw_borrowed(&sender).map(|sender| sender.CurrentAutomationId())
    };
    if let Some(Ok(id)) = id {
        TURNED.lock().unwrap().push(id.to_string());
    }
    S_OK
}

/// What another program can do in the window, by patterns it got when nothing
/// was in the way.
pub(super) struct Worker {
    check: IUIAutomationTogglePattern,
    switch: IUIAutomationTogglePattern,
    row: IUIAutomationSelectionItemPattern,
    slider: IUIAutomationRangeValuePattern,
    list: IUIAutomationExpandCollapsePattern,
    item: IUIAutomationSelectionItemPattern,
    press: IUIAutomationInvokePattern,
    field: IUIAutomationValuePattern,
    view: IUIAutomationScrollPattern,
    card: IUIAutomationInvokePattern,
}

impl Worker {
    pub(super) fn new(d: &Driver) -> Worker {
        let list: IUIAutomationExpandCollapsePattern =
            d.pattern("select", UIA_ExpandCollapsePatternId);
        // SAFETY: a UI Automation client.
        let opened = unsafe { list.Expand() };
        check("the list opens", opened.is_ok(), opened);
        d.until("it is open", || d.is_open("select"));
        d.settle();
        let item = d.item("select", "B");
        // SAFETY: a UI Automation client.
        let closed = unsafe { list.Collapse() };
        check("the list closes", closed.is_ok(), closed);
        d.until("it is closed", || !d.is_open("select"));
        d.settle();
        Worker {
            check: d.pattern("check", UIA_TogglePatternId),
            switch: d.pattern("switch", UIA_TogglePatternId),
            row: d.item("radio", "Two"),
            slider: d.pattern("slider", UIA_RangeValuePatternId),
            list,
            item,
            press: d.pattern("press", UIA_InvokePatternId),
            field: d.pattern("field", UIA_ValuePatternId),
            view: d.pattern("view", UIA_ScrollPatternId),
            card: d.pattern("card", UIA_InvokePatternId),
        }
    }

    /// Each does one thing; `after` sees what came of it.
    pub(super) fn work(&self, mut after: impl FnMut(&str, windows::core::Result<()>)) {
        // SAFETY: a UI Automation client.
        unsafe {
            after("check", self.check.Toggle());
            after("switch", self.switch.Toggle());
            after("radio", self.row.Select());
            after("slider", self.slider.SetValue(8.0));
            after("select", self.item.Select());
            after("list", self.list.Expand());
            after("press", self.press.Invoke());
            after("field", self.field.SetValue(&"typed".into()));
            let same = UIA_ScrollPatternNoScroll;
            after("view", self.view.SetScrollPercent(same, 100.0));
            after("card", self.card.Invoke());
        }
    }

    /// The rows of the two that have some.
    pub(super) fn choose(&self) -> [(&str, windows::core::Result<()>); 2] {
        // SAFETY: a UI Automation client.
        unsafe { [("radio", self.row.Select()), ("select", self.item.Select())] }
    }
}

/// What the controls themselves show, and the app's label.
pub(super) fn shown(d: &Driver) -> (String, String) {
    // SAFETY: a plain read.
    let is_on = |row: &&str| {
        unsafe { d.item("radio", row).CurrentIsSelected() }
            .unwrap()
            .0
            != 0
    };
    let row = ["One", "Two", "Three"].into_iter().find(is_on);
    let view: IUIAutomationScrollPattern = d.pattern("view", UIA_ScrollPatternId);
    // SAFETY: a plain read.
    let scrolled = unsafe { view.CurrentVerticalScrollPercent() }.unwrap();
    let own = format!(
        "{} {} {} {} {} [{}] {scrolled:.0}",
        d.is_on("check"),
        d.is_on("switch"),
        row.unwrap_or("none"),
        d.value("slider"),
        d.chosen("select"),
        d.text("field"),
    );
    (own, d.name("all"))
}

pub fn behind_a_dialog() {
    let app = App::new()
        .window(Window::new("Content", worked).size(420.0, 690.0))
        .window(Window::new("Other", other).size(320.0, 240.0));
    let done = run(app, WinUiBackend::new(), |d| {
        // The app ends with its last window.
        struct Close(HWND);
        impl Drop for Close {
            fn drop(&mut self) {
                desk::post(self.0, WM_CLOSE);
            }
        }
        let second = Driver::find("Other");
        let _close = Close(second.hwnd);
        let handler = Turned::listener();
        // SAFETY: a UI Automation client.
        let listens = unsafe {
            d.automation.AddPropertyChangedEventHandlerNativeArray(
                &d.root,
                TreeScope_Subtree,
                None,
                &handler,
                &[UIA_ToggleToggleStatePropertyId],
            )
        };
        check("another program listens", listens.is_ok(), listens);
        // XAML forgets the peer of a control that has something to say while
        // it is hidden, and makes another when it shows.
        for (set, line) in [
            (3, "gone true"),
            (5, "set check true"),
            (5, "set check false"),
            (4, "gone false"),
        ] {
            let at = d.mark();
            SET.store(set, Ordering::SeqCst);
            d.told("the checkbox goes and comes", at, &[line]);
            let tree = desk::read_tree(d.hwnd.0 as isize).unwrap_or_default();
            let there = tree.iter().any(|(_, name, ..)| name == "Check");
            check("it is there when it shows", there == (set == 4), there);
        }
        let worker = Worker::new(d);
        let text: IUIAutomationTextPattern = d.pattern("field", UIA_TextPatternId);
        // SAFETY: a UI Automation client.
        let select_all = || unsafe { text.DocumentRange().and_then(|all| all.Select()) };
        // SAFETY: a plain read.
        let in_field = || unsafe {
            let ranges = text.GetSelection().unwrap();
            let range = ranges.GetElement(0).unwrap();
            range.GetText(-1).unwrap().to_string()
        };
        let before = shown(d);
        let is = ("false false One 5 A [one] 0", "false false 0 5 0 [one]");
        check("at first", (&*before.0, &*before.1) == is, &before);

        // SAFETY: a UI Automation client, here and below.
        let select = |part: &IUIAutomationTextRange| {
            let done = unsafe { part.Select() };
            check("asked to select", done.is_ok(), done);
            d.settle();
        };
        let (two, three) = (part(d, 4, 3), part(d, 8, 5));
        select(&two);
        check("a word is selected", selected(d) == "two", selected(d));

        d.invoke("ask");
        // SAFETY: a plain query.
        let blocked = || !unsafe { IsWindowEnabled(d.hwnd) }.as_bool();
        d.until("the dialog blocks it", blocked);
        d.settle();
        let at = d.mark();
        worker.work(|what, done| {
            d.settle();
            check(&format!("{what}: refused"), done.is_err(), done);
            let now = shown(d);
            check(&format!("{what}: as before"), now == before, now);
            d.told(&format!("{what}: the app hears nothing"), at, &[]);
        });
        check("no list either", !d.is_open("select"), ());
        let done = select_all();
        d.settle();
        let now = in_field();
        check(
            "nothing is selected in the field",
            now.is_empty(),
            (done, now),
        );
        check("the word still is", selected(d) == "two", selected(d));
        for (what, part) in [("another", &three), ("the whole", &part(d, 0, 13))] {
            select(part);
            check(&format!("not {what}"), selected(d) == "two", selected(d));
        }

        // The other window is not the dialog's.
        let toggle: IUIAutomationTogglePattern = second.pattern("other", UIA_TogglePatternId);
        // SAFETY: a UI Automation client.
        let done = unsafe { toggle.Toggle() };
        check("the other window: done", done.is_ok(), done);
        d.told("the other window's app hears it", at, &["other true"]);
        check("and it shows it", second.is_on("other"), ());

        // SAFETY: a UI Automation client.
        let answered = unsafe {
            let dialog = d.automation.ElementFromHandle(window("Sure?").unwrap());
            let yes = VARIANT::from("Yes");
            dialog
                .and_then(|dialog| {
                    let named = d
                        .automation
                        .CreatePropertyCondition(UIA_NamePropertyId, &yes)?;
                    dialog.FindFirst(TreeScope_Descendants, &named)
                })
                .and_then(|yes| yes.GetCurrentPattern(UIA_InvokePatternId))
                .and_then(|p| p.cast::<IUIAutomationInvokePattern>()?.Invoke())
        };
        check("the answer", answered.is_ok(), answered);
        d.until("nothing blocks it", || !blocked());
        d.settle();
        check(
            "the word is selected still",
            selected(d) == "two",
            selected(d),
        );
        select(&three);
        check("and now another", selected(d) == "three", selected(d));
        let at = d.mark();
        let mut lines = vec![
            "check true",
            "switch true",
            "radio 1",
            "slider 8",
            "select 1",
            "clicked press",
            "field typed",
            "clicked card",
        ];
        worker.work(|what, done| {
            check(&format!("{what}: done"), done.is_ok(), done);
            d.settle();
        });
        let said = d.since(at);
        lines.retain(|line| !said.iter().any(|said| said == line));
        check("the app hears all of it", lines.is_empty(), (said, lines));
        let after = shown(d);
        let is = ("true true Two 8 B [typed] 100", "true true 1 8 1 [typed]");
        check("and all show it", (&*after.0, &*after.1) == is, after);
        let both = ["check", "switch"];
        let heard = || {
            let heard = TURNED.lock().unwrap().clone();
            both.iter().all(|id| heard.iter().any(|h| h == id))
        };
        d.until("another program hears of both", heard);
        let done = select_all();
        d.settle();
        let now = in_field();
        check(
            "its text can be selected again",
            now == "typed",
            (done, now),
        );
    });
    check("the app ends well", done.is_ok(), done);
}

thread_local! {
    static SECOND: RefCell<Option<WinUiBackend>> = const { RefCell::new(None) };
}

fn dropper() -> View {
    Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(plain("one"))
        .child(button("drop").on_click(|| {
            let ended = Runtime::end();
            say(format!("end refused {}", ended.is_err()));
            let had = SECOND.take().is_some();
            say(format!("dropped {had}"));
        }))
        .child(plain("two"))
        .into()
}

fn prepared() -> WinUiBackend {
    WinUiBackend::prepare().expect("WinUI")
}

fn window_of(ui: fn() -> View) -> App {
    App::new().window(Window::new("Content", ui).size(320.0, 240.0))
}

pub fn two_handles() {
    let first = prepared();
    SECOND.set(Some(prepared()));
    let done = run(window_of(dropper), first, |d| {
        let at = d.mark();
        d.click("drop");
        let lines = ["focus drop true", "end refused true", "dropped true"];
        d.told("the app drops the other one", at, &lines);
        let at = d.mark();
        d.click("one");
        let lines = ["focus drop false", "focus one true", "clicked one"];
        d.told("and goes on", at, &lines);
        let at = d.mark();
        d.key(VK_TAB);
        d.key(VK_SPACE);
        d.ends("by keys too", at, &["end refused true", "dropped false"]);
    });
    check("the app ends well", done.is_ok(), done);
    check("WinUI ends with it", !Runtime::started(), ());

    // The first one's app ends while the second is only prepared.
    let (first, second) = (prepared(), prepared());
    for (which, backend) in [("first", first), ("second", second)] {
        let done = run(window_of(dropper), backend, |d| {
            let at = d.mark();
            d.click("one");
            d.told("a click", at, &["focus one true", "clicked one"]);
        });
        check(&format!("the {which} one's app"), done.is_ok(), done);
        let is_last = which == "second";
        check(
            "WinUI stays for the last",
            Runtime::started() != is_last,
            (),
        );
    }
}

thread_local! {
    static KEPT: RefCell<Option<UiCore>> = const { RefCell::new(None) };
    /// What a view that measures by itself got when it was mounted.
    static VIEWS: RefCell<Option<Rc<dyn TextMeasurer>>> = const { RefCell::new(None) };
}

struct Keeping(WinUiBackend);

impl Backend for Keeping {
    fn run(self, core: UiCore) -> Result<(), aluminium_core::AluError> {
        KEPT.set(Some(core.clone()));
        self.0.run(core)
    }
}

/// With a table as a backend with native ones gets it: its cells measure
/// themselves for a column that fits them. The core keeps what is mounted
/// when the app ends, which is at once: it has a split view too, as if the
/// content had said that it has that kind.
fn measuring() -> View {
    VIEWS.set(Runtime::measurer());
    KEPT.with_borrow(|core| {
        let core = core.as_ref().expect("the core");
        let mut capabilities = core.capabilities();
        capabilities.split_views = true;
        core.set_capabilities(capabilities);
    });
    let rows = || vec!["a row".to_string()];
    let column = TableColumn::new("name", "Name", |row: &String| Cell::text(row.clone()));
    let pane = |name: &'static str| Pane::new(plain(name));
    Column::new()
        .padding(20.0)
        .child(plain("one"))
        .child(
            Table::new(rows, |row: &String| row.clone())
                .column(column.width(TableColumnWidth::Fit)),
        )
        .child(SplitView::new().pane(pane("left")).pane(pane("right")))
        .into()
}

/// The width of a text by what a mounted view measures with.
fn by_the_view() -> f32 {
    let style = TextStyle::default();
    VIEWS.with_borrow(|measurer| {
        let measurer = measurer.as_ref().expect("the view's");
        measurer
            .measure("a text, measured late", &style, None)
            .width
    })
}

fn still_kept() {
    check("WinUI ends with it", !Runtime::started(), ());
    let has = Runtime::is_measured_with();
    check("with nothing of XAML's in it", !has, ());
    let width = by_the_view();
    check("the view still gets an answer", width > 0.0, width);
    let kept = (KEPT.take(), VIEWS.take());
    let there = kept.0.is_some() && kept.1.is_some();
    check("the core and the view are still there", there, ());
    let can = kept
        .0
        .as_ref()
        .is_some_and(|core| core.capabilities().selectable_text);
    check("an app is told that labels can be selected", can, ());
    drop(kept);
    println!("RESULT they went after WinUI: ok ()");
}

/// A view that keeps what it measures with for longer than its window, as a
/// callback of the app's or a panic may make it.
fn keeping() -> View {
    VIEWS.set(Runtime::measurer());
    let shown = by_the_view();
    let again = move || {
        let same = by_the_view() == shown;
        say(format!("measures as before {same}"));
    };
    Column::new()
        .padding(20.0)
        .child(plain("one"))
        .child(button("measure").on_click(again))
        .into()
}

pub fn kept_core() {
    let backend = Keeping(WinUiBackend::new().in_shell());
    let done = run_by(window_of(keeping), backend, |d| {
        let at = d.mark();
        d.click("one");
        d.told("a click", at, &["focus one true", "clicked one"]);
        let at = d.mark();
        d.click("measure");
        d.ends("the view measures", at, &["measures as before true"]);
    });
    check("the app ends well", done.is_ok(), done);
    still_kept();

    let backend = Keeping(WinUiBackend::new().in_shell());
    let done = Backend::run(backend, UiCore::new(window_of(measuring)));
    let refused = done
        .as_ref()
        .is_err_and(|e| e.to_string().contains("SplitView"));
    check("the split view is refused", refused, done);
    still_kept();
}
