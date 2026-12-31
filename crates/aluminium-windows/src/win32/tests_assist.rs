//! What assistive technology does with the rows of a composed list, through
//! UI Automation (`uia_actions.rs`): `Invoke` and `SelectionItem`.

use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aluminium_core::components::content::{BuildRows, List, ListRow};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, WidgetId, WidgetKind};
use aluminium_core::{AccessibilityAction as Action, AccessibilityActions as Actions};

use super::driver::Win32TestDriver;
use super::tests::{nth, serial, start, window, SETTLE};
use super::tests_refused_changes::{element, send};

use windows::core::Result;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Accessibility::*;

thread_local! {
    static ACTIVATED: RefCell<Vec<Vec<u32>>> = const { RefCell::new(Vec::new()) };
}

fn boot(content: impl Fn() -> View + 'static) -> Win32TestDriver {
    ACTIVATED.take();
    let mut driver = start(window(content));
    driver.pump(SETTLE);
    driver
}

/// The rows 1 to 3, and 3 is disabled.
fn rows(list: impl Fn(List<u32, u32>) -> List<u32, u32>) -> View {
    let row = |n: &u32| ListRow::new(format!("Row {n}")).disabled(*n == 3);
    let rows = List::new(|| vec![1, 2, 3], |n| *n, row);
    list(rows.build_rows(BuildRows::All)).into()
}

fn activates(list: List<u32, u32>) -> List<u32, u32> {
    list.on_activate(|keys| ACTIVATED.with_borrow_mut(|all| all.push(keys)))
}

fn named(driver: &Win32TestDriver, name: &str) -> WidgetId {
    let called = |id: &WidgetId| driver.snapshot(*id).and_then(|s| s.a11y_label);
    let mut all = driver.widgets().into_iter();
    all.find(|id| called(id).as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no {name:?}"))
}

/// The element named `name` in the driver's window.
fn of(driver: &Win32TestDriver, name: &str) -> IUIAutomationElement {
    element(driver.hwnd(named(driver, name)).unwrap(), None)
}

fn invoke(element: &IUIAutomationElement) -> Option<IUIAutomationInvokePattern> {
    // SAFETY: a plain call on a live object (here and below).
    unsafe { element.GetCurrentPatternAs(UIA_InvokePatternId) }.ok()
}

fn item(element: &IUIAutomationElement) -> Option<IUIAutomationSelectionItemPattern> {
    // SAFETY: as above.
    unsafe { element.GetCurrentPatternAs(UIA_SelectionItemPatternId) }.ok()
}

/// The code an action is refused with; `None`: it was taken.
fn refusal(result: Result<()>) -> Option<u32> {
    result.err().map(|e| e.code().0 as u32)
}

/// Selecting leaves the keyboard focus where it is, as in a native table; a
/// press selects, activates and takes the focus, as a click does.
#[test]
fn a_row_is_selected_and_pressed() {
    let _serial = serial();
    let selected = signal(None);
    let mut driver = boot(move || {
        let list = rows(move |list| activates(list.selection(selected)));
        let field = TextInput::new().a11y_label("Field");
        Column::new().child(field).child(list).into()
    });
    let field = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(field));
    let two = of(&driver, "Row 2");
    // SAFETY: plain calls on live objects (here and below).
    unsafe {
        assert_eq!(two.CurrentControlType(), Ok(UIA_ListItemControlTypeId));
        assert_eq!(two.CurrentName().unwrap().to_string(), "Row 2");
    }
    let its = item(&two).expect("it is selected with it");
    unsafe { its.Select() }.expect("it is taken");
    driver.pump(SETTLE);
    assert_eq!(selected.get_untracked(), Some(2));
    assert_eq!(
        unsafe { its.CurrentIsSelected() }.map(|on| on.as_bool()),
        Ok(true)
    );
    assert_eq!(driver.focused(), Some(field), "the focus stays");
    assert_eq!(ACTIVATED.take(), [[0; 0]; 0]);
    // A selection of one: nothing is added to it, and it is not emptied.
    let one = of(&driver, "Row 1");
    let other = item(&one).expect("the pattern");
    let invalid = Some(UIA_E_INVALIDOPERATION);
    unsafe {
        assert_eq!(refusal(its.AddToSelection()), None, "it is selected");
        assert_eq!(refusal(its.RemoveFromSelection()), invalid);
        assert_eq!(refusal(other.AddToSelection()), invalid);
        assert_eq!(refusal(other.RemoveFromSelection()), None, "it is not");
    }
    driver.pump(SETTLE);
    assert_eq!(selected.get_untracked(), Some(2));
    unsafe { invoke(&one).expect("it is pressed with it").Invoke() }.expect("it is taken");
    driver.pump(SETTLE);
    assert_eq!(selected.get_untracked(), Some(1));
    assert_eq!(ACTIVATED.take(), [[1]]);
    assert_ne!(driver.focused(), Some(field), "the list has the focus");
}

#[test]
fn rows_are_added_and_removed() {
    let _serial = serial();
    let selected = signal(vec![]);
    let mut driver = boot(move || rows(move |list| list.multi_selection(selected)));
    let steps = [
        (2, Action::Select, &[2][..]),
        (1, Action::AddToSelection, &[1, 2]),
        (2, Action::RemoveFromSelection, &[1]),
        (2, Action::AddToSelection, &[1, 2]),
        (1, Action::Select, &[1]),
    ];
    for (row, action, then) in steps {
        let its = item(&of(&driver, &format!("Row {row}"))).expect("the pattern");
        // SAFETY: plain calls on a live object.
        let taken = unsafe {
            match action {
                Action::AddToSelection => its.AddToSelection(),
                Action::RemoveFromSelection => its.RemoveFromSelection(),
                _ => its.Select(),
            }
        };
        taken.expect("it is taken");
        driver.pump(SETTLE);
        assert_eq!(selected.get_untracked(), then, "{action:?} {row}");
    }
}

#[test]
fn a_row_offers_what_its_list_does() {
    let _serial = serial();
    let offered = |list: fn(List<u32, u32>) -> List<u32, u32>, row: &str| {
        let driver = boot(move || rows(list));
        let row = of(&driver, row);
        (invoke(&row).is_some(), item(&row).is_some())
    };
    let one = |list: List<u32, u32>| list.selection(signal(None));
    let both = |list: List<u32, u32>| activates(list.selection(signal(None)));
    assert_eq!(offered(|list| list, "Row 1"), (false, false));
    assert_eq!(offered(activates, "Row 1"), (true, false));
    assert_eq!(offered(one, "Row 1"), (false, true));
    assert_eq!(offered(both, "Row 1"), (true, true));
    assert_eq!(offered(both, "Row 3"), (false, false), "it is disabled");
}

/// An app's own surface: what is offered is what the app offers now, also
/// through a pattern a client already has, and by the time a message
/// arrives. A press is an action where it offers one, else the click of a
/// clickable one.
#[test]
fn what_is_offered_follows() {
    let _serial = serial();
    thread_local! {
        static OFFERS: Cell<Option<Signal<Actions>>> = const { Cell::new(None) };
    }
    let mut driver = boot(|| {
        let offers = signal(Actions::NONE);
        OFFERS.set(Some(offers));
        Surface::new()
            .height(40.0)
            .a11y_label("Own")
            .on_click(|| {})
            .a11y_actions(move || offers.get(), |_| {})
            .into()
    });
    let id = named(&driver, "Own");
    let hwnd: HWND = driver.hwnd(id).unwrap();
    let offer = |driver: &mut Win32TestDriver, actions| {
        let set = move || OFFERS.get().unwrap().set(actions);
        driver.core().handle().run_on_ui(set).expect("it runs");
        driver.pump(SETTLE);
        driver.take_events();
    };
    let heard = |driver: &mut Win32TestDriver| {
        driver.pump(SETTLE);
        let events = driver.take_events().into_iter();
        let of_it = events
            .filter(|e| matches!(e, Event::Clicked { .. } | Event::AccessibilityAction { .. }));
        of_it.collect::<Vec<_>>()
    };
    let pressed = Event::AccessibilityAction {
        id,
        action: Action::Press,
    };
    for (actions, selects, then) in [
        (Actions::NONE, false, Event::Clicked { id }),
        (Actions::PRESS, false, pressed.clone()),
        (Actions::PRESS | Actions::SELECT, true, pressed),
        (Actions::NONE, false, Event::Clicked { id }),
    ] {
        offer(&mut driver, actions);
        let own = element(hwnd, None);
        assert_eq!(item(&own).is_some(), selects, "{actions:?}");
        let press = invoke(&own).expect("it can be pressed");
        // SAFETY: a plain call on a live object.
        unsafe { press.Invoke() }.expect("it is taken");
        assert_eq!(heard(&mut driver), [then], "{actions:?}");
    }
    offer(&mut driver, Actions::SELECT);
    let its = item(&element(hwnd, None)).expect("the pattern");
    offer(&mut driver, Actions::PRESS);
    // SAFETY: as above.
    let refused = refusal(unsafe { its.Select() });
    assert_eq!(refused, Some(UIA_E_INVALIDOPERATION));
    // What was posted while it was offered arrives.
    let posted = || send(hwnd, super::window::action_message(), 0, 0);
    posted();
    assert_eq!(heard(&mut driver), []);
    offer(&mut driver, Actions::SELECT);
    posted();
    let action = Action::Select;
    assert_eq!(
        heard(&mut driver),
        [Event::AccessibilityAction { id, action }]
    );
}

/// Whoever listens is told which row is selected now, and which is added and
/// taken away where several can be.
#[test]
fn a_changed_selection_is_told() {
    #[windows::core::implement(IUIAutomationEventHandler)]
    struct Told(Arc<Mutex<Vec<i32>>>);
    impl IUIAutomationEventHandler_Impl for Told_Impl {
        fn HandleAutomationEvent(
            &self,
            _: windows::core::Ref<IUIAutomationElement>,
            event: UIA_EVENT_ID,
        ) -> Result<()> {
            self.0.lock().unwrap().push(event.0);
            Ok(())
        }
    }
    let _serial = serial();
    let _com = super::util::ComGuard::init();
    let (one, many) = (signal(None), signal(vec![]));
    let mut driver = boot(move || {
        let list = |label: &str| {
            let label = label.to_string();
            let row = move |n: &u32| ListRow::new(format!("{label} {n}"));
            List::new(|| vec![1u32, 2], |n| *n, row).build_rows(BuildRows::All)
        };
        let (one, many) = (
            list("One").selection(one),
            list("Many").multi_selection(many),
        );
        Column::new().child(one).child(many).into()
    });
    let events = [
        UIA_SelectionItem_ElementSelectedEventId,
        UIA_SelectionItem_ElementAddedToSelectionEventId,
        UIA_SelectionItem_ElementRemovedFromSelectionEventId,
    ];
    let told = Arc::new(Mutex::new(Vec::new()));
    let handler: IUIAutomationEventHandler = Told(told.clone()).into();
    // SAFETY: COM calls on live objects of this thread, removed below.
    let automation: IUIAutomation = unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).expect("UIA");
        for name in ["One 1", "Many 1"] {
            let row = automation.ElementFromHandle(driver.hwnd(named(&driver, name)).unwrap());
            let row = row.expect("its element");
            for event in events {
                automation
                    .AddAutomationEventHandler(event, &row, TreeScope_Element, None, &handler)
                    .expect("listen");
            }
        }
        automation
    };
    let ui = driver.core().handle();
    type Step<'a> = (&'a dyn Fn(), Option<UIA_EVENT_ID>);
    let steps: [Step; 4] = [
        (&|| ui.setter(&one).set(Some(1)), Some(events[0])),
        (&|| ui.setter(&one).set(Some(2)), None),
        (&|| ui.setter(&many).set(vec![1]), Some(events[1])),
        (&|| ui.setter(&many).set(vec![]), Some(events[2])),
    ];
    for (n, (change, event)) in steps.into_iter().enumerate() {
        told.lock().unwrap().clear();
        change();
        driver.run_for(Duration::from_millis(300));
        let mut heard = std::mem::take(&mut *told.lock().unwrap());
        // UI Automation may tell a listener of the same process twice.
        heard.dedup();
        let expected: Vec<i32> = event.iter().map(|e| e.0).collect();
        assert_eq!(heard, expected, "step {n}");
    }
    // SAFETY: as above.
    let _ = unsafe { automation.RemoveAllEventHandlers() };
}
