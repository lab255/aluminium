//! Which of the kit's controls a click gives the focus: those whose like in GTK
//! takes it.

use crate::harness::Case;
use aluminium_core::components::shell::{Tab, Tabs, TabsStyle};
use aluminium_core::inspect::{BackendTestDriver, NativeAction, PointerPress};
use aluminium_core::prelude::*;
use aluminium_core::{WidgetId, WidgetKind, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::time::Duration;

const MAIN: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(300);

pub const CASES: &[Case] = &[
    ("a_click_gives_a_drawn_control_the_focus", drawn),
    ("a_click_on_gtks_own_controls", gtks_own),
    ("focus_given_back_keeps_the_selection", given_back),
];

/// What a control is, and whether a click gives it the focus.
const DRAWN: [(&str, bool); 8] = [
    ("Button", true),
    ("Checkbox", true),
    ("Slider", true),
    ("Tab", true),
    ("Switch", false),
    ("Off", false),
    ("Surface", false),
    ("Focusable surface", false),
];

fn view() -> View {
    let page = |name: &str| Tab::new(name.to_string(), name, || Text::new("page"));
    let tabs = Tabs::new(signal(String::from("First")))
        .style(TabsStyle::Bar)
        .tab(page("First"))
        .tab(page("Tab"));
    let column = Column::new()
        .gap(8.0)
        .child(TextInput::new())
        .child(Button::new("Button"))
        .child(Checkbox::new("Checkbox"))
        .child(Slider::new(0.0, 10.0).a11y_label("Slider"))
        .child(Switch::new().a11y_label("Switch"))
        .child(Button::new("Off").enabled(|| false))
        .child(plain("Surface"))
        .child(plain("Focusable surface").focusable(true))
        .child(Surface::new().height(60.0).child(tabs));
    ThemeScope::control_style(ControlStyle::Themed, column).into()
}

/// A surface of the app's own that does something at a click.
fn plain(name: &str) -> Surface {
    Surface::new().height(20.0).a11y_label(name).on_click(|| ())
}

fn drawn() {
    let app = App::new().window(Window::new("Clicks", view).size(360.0, 480.0));
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    let of = |driver: &GtkTestDriver, name: &str| -> WidgetId {
        let mut ids = driver.widgets().into_iter().map(|(id, _)| id);
        let named = |id: &WidgetId| {
            let seen = driver.snapshot(*id).expect("a widget");
            seen.kind == WidgetKind::Surface && seen.a11y_label.as_deref() == Some(name)
        };
        ids.find(named).unwrap_or_else(|| panic!("no {name}"))
    };
    let field = driver
        .widgets()
        .into_iter()
        .find(|(_, k)| *k == WidgetKind::TextInput);
    let field = field.expect("the field").0;
    driver.perform(field, NativeAction::SetText("kept".into()));
    let window = driver.window(MAIN).expect("the window");
    for (name, takes_it) in DRAWN {
        driver.perform(field, NativeAction::Focus);
        driver.pump(SETTLE);
        let control = of(&driver, name);
        let widget = driver.native_widget(control).expect("its widget");
        let at = place(&widget, &page_of(&widget));
        let held = click(&mut driver, at, |driver| driver.focused());
        let expected = Some(if takes_it { control } else { field });
        assert_eq!((held, driver.focused()), (expected, expected), "{name}");
        // No ring at a click.
        assert!(
            !gtk4::prelude::GtkWindowExt::gets_focus_visible(&window),
            "{name}"
        );
        let text = driver.snapshot(field).and_then(|field| field.text);
        assert_eq!(text.as_deref(), Some("kept"), "{name}");
    }
}

/// A button beside a field that gives it the focus back, as the app's Bold would:
/// the field has its selection as before.
fn given_back() {
    for style in [ControlStyle::Themed, ControlStyle::Native] {
        let window = move || {
            let (field, area) = (FocusHandle::new(), FocusHandle::new());
            let back = |name: &str, to: &FocusHandle| {
                let to = to.clone();
                Button::new(name)
                    .control_style(style)
                    .on_click(move || to.focus())
            };
            Column::new()
                .gap(8.0)
                .child(back("Field", &field))
                .child(back("Area", &area))
                .child(TextInput::new().focus_handle(&field))
                .child(TextArea::new().height(80.0).focus_handle(&area))
                .into()
        };
        let app = App::new().window(Window::new("Back", window).size(360.0, 300.0));
        let mut driver = GtkTestDriver::new(app).expect("GTK driver");
        driver.pump(SETTLE);
        for (kind, name) in [
            (WidgetKind::TextInput, "Field"),
            (WidgetKind::TextArea, "Area"),
        ] {
            let mut all = driver.widgets().into_iter();
            let id = all.find(|(_, k)| *k == kind).expect("the field").0;
            driver.perform(id, NativeAction::SetText("one two".into()));
            driver.perform(id, NativeAction::Focus);
            driver.pump(SETTLE);
            let native = driver.native_widget(id).expect("its widget");
            select(&native, 4, 7);
            driver.pump(SETTLE);
            let button = labelled(&driver, name);
            let widget = driver.native_widget(button).expect("its widget");
            let at = place(&widget, &page_of(&widget));
            let held = click(&mut driver, at, |driver| driver.focused());
            assert_eq!(held, Some(button), "{style:?} {name}");
            assert_eq!(driver.focused(), Some(id), "{style:?} {name}");
            assert_eq!(selected(&native), Some((4, 7)), "{style:?} {name}");
        }
    }
}

fn labelled(driver: &GtkTestDriver, name: &str) -> WidgetId {
    let mut ids = driver.widgets().into_iter().map(|(id, _)| id);
    let named = |id: &WidgetId| {
        let seen = driver.snapshot(*id).expect("a widget");
        matches!(seen.kind, WidgetKind::Surface | WidgetKind::Button)
            && (seen.a11y_label.as_deref() == Some(name) || seen.text.as_deref() == Some(name))
    };
    ids.find(named).unwrap_or_else(|| panic!("no {name}"))
}

fn view_in(widget: &gtk4::Widget) -> Option<gtk4::TextView> {
    let down = std::iter::successors(Some(widget.clone()), |w| w.first_child());
    down.filter_map(|w| w.downcast::<gtk4::TextView>().ok())
        .next()
}

fn select(widget: &gtk4::Widget, from: i32, to: i32) {
    if let Some(field) = widget.downcast_ref::<gtk4::Editable>() {
        return field.select_region(from, to);
    }
    let buffer = view_in(widget).expect("a text view").buffer();
    buffer.select_range(&buffer.iter_at_offset(to), &buffer.iter_at_offset(from));
}

fn selected(widget: &gtk4::Widget) -> Option<(i32, i32)> {
    if let Some(field) = widget.downcast_ref::<gtk4::Editable>() {
        return field.selection_bounds();
    }
    let bounds = view_in(widget)
        .expect("a text view")
        .buffer()
        .selection_bounds();
    bounds.map(|(from, to)| (from.offset(), to.offset()))
}

/// The window's content, which `widget` is in.
fn page_of(widget: &gtk4::Widget) -> gtk4::Widget {
    let parents = std::iter::successors(Some(widget.clone()), |w| w.parent());
    let canvases = parents.filter(|w| w.type_().name().starts_with("Aluminium"));
    canvases.last().expect("itself")
}

/// A point near the start of `widget`, in `page`.
fn place(widget: &gtk4::Widget, page: &gtk4::Widget) -> (f32, f32) {
    let at = widget.compute_bounds(page).expect("in the page");
    let x = at.x() + (at.width() / 2.0).min(12.0);
    (x, at.y() + at.height() / 2.0)
}

/// Click at `at`; what `see` sees while the button is down.
fn click<T>(
    driver: &mut GtkTestDriver,
    (x, y): (f32, f32),
    see: impl Fn(&GtkTestDriver) -> T,
) -> T {
    let press = PointerPress::new(PointerButton::Primary);
    driver.pointer_down(MAIN, x, y, press).expect("down");
    driver.pump(SETTLE);
    let held = see(driver);
    driver.pointer_up(MAIN, x, y, press).expect("up");
    driver.pump(SETTLE);
    held
}

/// GTK's own, which the kit's follow.
fn gtks_own() {
    let app = App::new().window(Window::new("Own", || Text::new("").into()).size(360.0, 600.0));
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    let text = driver.widgets()[0].0;
    let page = gtk4::prelude::WidgetExt::parent(&driver.native_widget(text).expect("the text"));
    let page = page.expect("the page");
    let column = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    let holder = page.parent().and_downcast::<gtk4::Box>();
    holder.expect("the window's box").prepend(&column);
    let entry = gtk4::Entry::new();
    column.append(&entry);

    let radio = gtk4::CheckButton::with_label("Other");
    radio.set_group(Some(&gtk4::CheckButton::new()));
    let linked = gtk4::ToggleButton::with_label("Other");
    linked.set_group(Some(&gtk4::ToggleButton::new()));
    let stack = gtk4::Stack::new();
    stack.add_titled(&gtk4::Label::new(None), Some("a"), "First");
    let switcher = gtk4::StackSwitcher::builder().stack(&stack).build();
    let (book, tab) = (gtk4::Notebook::new(), gtk4::Label::new(Some("First")));
    book.append_page(&gtk4::Label::new(None), Some(&tab));
    let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 10.0, 1.0);
    let list = gtk4::DropDown::from_strings(&["One", "Two"]);
    let own: [(gtk4::Widget, bool); 9] = [
        (gtk4::Button::with_label("Button").upcast(), true),
        (gtk4::CheckButton::with_label("Check").upcast(), true),
        (radio.upcast(), true),
        (linked.upcast(), true),
        (scale.upcast(), true),
        (book.upcast(), true),
        (gtk4::Switch::new().upcast(), false),
        (switcher.upcast(), false),
        // Last: it opens its list.
        (list.upcast(), true),
    ];
    for (control, _) in &own {
        control.set_halign(gtk4::Align::Start);
        column.append(control);
    }
    driver.pump(SETTLE);
    let window = driver.window(MAIN).expect("the window");
    for (control, takes_it) in &own {
        entry.grab_focus();
        // The book's is its tab.
        let target = match control.is::<gtk4::Notebook>() {
            true => tab.upcast_ref(),
            false => control,
        };
        let at = place(target, &page);
        let held = click(&mut driver, at, |_| {
            let focus = gtk4::prelude::RootExt::focus(&window);
            focus.is_some_and(|f| f == *control || f.is_ancestor(control))
        });
        assert_eq!(held, *takes_it, "{}", control.type_());
    }
}
