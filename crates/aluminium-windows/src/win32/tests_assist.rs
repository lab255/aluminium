//! What assistive technology does with the rows of a composed list, through
//! UI Automation (`uia_actions.rs`): `Invoke` and `SelectionItem`.

use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aluminium_core::components::content::{BuildRows, List, ListRow};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    AccessibilityRange, AccessibilityRole, Event, Key, Modifiers, Mutation, Prop, WidgetId,
    WidgetKind,
};
use aluminium_core::{AccessibilityAction as Action, AccessibilityActions as Actions};

use super::asked::What;
use super::driver::Win32TestDriver;
use super::tests::{nth, serial, start, window, SETTLE};
use super::tests_command_bar::W;
use super::tests_midway::{close_notice, midway, notice, Answer};
use super::tests_refused_changes::{asked, element, pattern, send};
use super::uia_actions::{provider, provider_of, RAISED};

use windows::core::{Interface, Result};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Controls::EM_GETRECT;
use windows::Win32::UI::WindowsAndMessaging::BM_CLICK;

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

/// The element named `name` in the driver's window.
fn of(driver: &Win32TestDriver, name: &str) -> IUIAutomationElement {
    element(driver.window_hwnd(W).unwrap(), Some(name))
}

fn window_of(driver: &Win32TestDriver, name: &str) -> HWND {
    // SAFETY: a plain property of a live object.
    unsafe { of(driver, name).CurrentNativeWindowHandle() }.unwrap()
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

/// The element of `hwnd` for a client that does not have UI Automation give
/// what it acts on the focus first, as it does by itself.
fn quietly(hwnd: HWND) -> IUIAutomationElement {
    // SAFETY: COM on this thread, which the driver initialized; plain calls on
    // live objects.
    unsafe {
        let automation: IUIAutomation2 =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).expect("UIA");
        automation.SetAutoSetFocus(false).expect("it is off");
        automation.ElementFromHandle(hwnd).expect("its element")
    }
}

/// The list has the focus, and nothing else.
fn list_is_focused(driver: &Win32TestDriver) -> bool {
    let st = driver.session().shared.state.borrow();
    let role = |id: WidgetId| st.widgets[&id.0].a11y.role;
    driver.focused().and_then(role) == Some(AccessibilityRole::List)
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
    let two = quietly(window_of(&driver, "Row 2"));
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
    let one = quietly(window_of(&driver, "Row 1"));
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
    assert!(list_is_focused(&driver), "{:?}", driver.focused());
}

/// A client that has not turned it off gives a row the focus before it acts
/// on it. The list has it then, as a native one, and not nobody.
#[test]
fn a_row_given_the_focus_hands_it_to_its_list() {
    let _serial = serial();
    for (what, then) in [("select", Some(2)), ("focus", None)] {
        let selected = signal(None);
        let mut driver = boot(move || {
            let list = rows(move |list| list.selection(selected));
            let field = TextInput::new().a11y_label("Field");
            Column::new().child(field).child(list).into()
        });
        let field = nth(&driver, WidgetKind::TextInput, 0);
        driver.perform(field, NativeAction::Focus);
        driver.pump(SETTLE);
        assert_eq!(driver.focused(), Some(field), "{what}");
        let row = of(&driver, "Row 2");
        // SAFETY: plain calls on live objects.
        let done = unsafe {
            match what {
                "select" => item(&row).expect("the pattern").Select(),
                _ => row.SetFocus(),
            }
        };
        done.expect("it is taken");
        driver.pump(SETTLE);
        assert_eq!(selected.get_untracked(), then, "{what}");
        assert!(list_is_focused(&driver), "{what}: {:?}", driver.focused());
        // The keys are the list's.
        let home = driver.key_press(W, Key::Home, Modifiers::NONE);
        home.expect("a key");
        driver.pump(SETTLE);
        assert_eq!(selected.get_untracked(), Some(1), "{what}");
    }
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

/// Whether a row can be pressed, and whether selecting it does anything. (One
/// that offers nothing keeps the system's proxy, which has the pattern for
/// every list item and selects nothing by it.)
#[test]
fn a_row_offers_what_its_list_does() {
    let _serial = serial();
    let offered = |list: fn(List<u32, u32>) -> List<u32, u32>, row: &str| {
        let mut driver = boot(move || rows(list));
        let row = quietly(window_of(&driver, row));
        driver.take_events();
        // SAFETY: a plain call on a live object. What the proxy answers is
        // its own.
        let _ = item(&row).map(|its| unsafe { its.Select() });
        driver.pump(SETTLE);
        let events = driver.take_events();
        let asked = |e: &Event| matches!(e, Event::AccessibilityAction { .. });
        (invoke(&row).is_some(), events.iter().any(asked))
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
    let hwnd = window_of(&driver, "Own");
    let mut widgets = driver.widgets().into_iter();
    let id = widgets.find(|id| driver.hwnd(*id) == Some(hwnd)).unwrap();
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
        (Actions::SELECT, true, Event::Clicked { id }),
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
    // By the time the message comes, too.
    let select = What::Action(Action::Select);
    asked(&driver, hwnd, select);
    assert_eq!(heard(&mut driver), []);
    offer(&mut driver, Actions::SELECT);
    asked(&driver, hwnd, select);
    let action = Action::Select;
    assert_eq!(
        heard(&mut driver),
        [Event::AccessibilityAction { id, action }]
    );
}

/// The surface of `role` that offers `actions`, alone in its window.
fn own(role: Option<AccessibilityRole>, clickable: bool, actions: Actions) -> Win32TestDriver {
    boot(move || {
        let mut own = Surface::new().height(40.0).focusable(true);
        if let Some(role) = role {
            own = own.a11y_role(role);
        }
        if clickable {
            own = own.on_click(|| {});
        }
        own.a11y_label("Own")
            .a11y_help("What it is")
            .test_id("own")
            .a11y_required(true)
            .a11y_actions(move || actions, |_| {})
            .into()
    })
}

/// The provider stands for the window's proxy, so it says what that would.
#[test]
fn a_surface_that_offers_says_what_it_is() {
    let _serial = serial();
    use AccessibilityRole::{Button, Group};
    for (role, clickable, kind) in [
        (None, false, UIA_GroupControlTypeId),
        (None, true, UIA_ButtonControlTypeId),
        (Some(Group), true, UIA_GroupControlTypeId),
        (Some(Button), false, UIA_ButtonControlTypeId),
    ] {
        let mut driver = own(role, clickable, Actions::PRESS | Actions::SELECT);
        let id = nth(&driver, WidgetKind::Surface, 0);
        let hwnd = driver.hwnd(id).unwrap();
        let what = format!("{role:?}, clickable: {clickable}");
        let its = element(hwnd, None);
        // SAFETY: plain calls on live objects (here and below).
        unsafe {
            assert_eq!(its.CurrentControlType(), Ok(kind), "{what}");
            assert_eq!(its.CurrentName().unwrap().to_string(), "Own", "{what}");
            let help = its.CurrentHelpText().unwrap().to_string();
            assert_eq!(help, "What it is", "{what}");
            assert_eq!(its.CurrentAutomationId().unwrap().to_string(), "own");
            assert!(its.CurrentIsRequiredForForm().unwrap().as_bool(), "{what}");
            assert!(its.CurrentIsEnabled().unwrap().as_bool(), "{what}");
            let focusable = its.CurrentIsKeyboardFocusable().unwrap();
            assert!(focusable.as_bool(), "{what}");
            assert!(its.CurrentIsControlElement().unwrap().as_bool(), "{what}");
            assert!(its.CurrentIsContentElement().unwrap().as_bool(), "{what}");
        }
        // It is selected while it offers no selection: it says so, and is
        // not selected or taken away.
        let offers =
            |on| Prop::AccessibilityActions(if on { Actions::SELECT } else { Actions::PRESS });
        let set = |driver: &mut Win32TestDriver, prop| {
            self::set(driver, id, prop);
            driver.pump(SETTLE);
            driver.take_events();
        };
        set(&mut driver, offers(false));
        set(&mut driver, Prop::AccessibilitySelected(true));
        let selected = item(&element(hwnd, None)).expect("it is selected");
        unsafe {
            assert!(selected.CurrentIsSelected().unwrap().as_bool(), "{what}");
            let invalid = Some(UIA_E_INVALIDOPERATION);
            assert_eq!(refusal(selected.Select()), invalid, "{what}");
            assert_eq!(refusal(selected.RemoveFromSelection()), invalid, "{what}");
        }
        // Disabled, it does nothing, whoever asks.
        set(&mut driver, offers(true));
        set(&mut driver, Prop::Enabled(false));
        let off = element(hwnd, None);
        unsafe {
            assert!(!off.CurrentIsEnabled().unwrap().as_bool(), "{what}");
            let focusable = off.CurrentIsKeyboardFocusable().unwrap();
            assert!(!focusable.as_bool(), "{what}");
            let refused = refusal(selected.Select());
            assert_eq!(refused, Some(UIA_E_ELEMENTNOTENABLED), "{what}");
        }
        asked(&driver, hwnd, What::Action(Action::Select));
        driver.pump(SETTLE);
        let events = driver.take_events();
        let asked = |e: &Event| matches!(e, Event::AccessibilityAction { .. });
        assert!(!events.iter().any(asked), "{what}: {events:?}");
        set(&mut driver, Prop::AccessibilityHidden(true));
        let hidden = element(hwnd, None);
        unsafe {
            assert!(!hidden.CurrentIsControlElement().unwrap().as_bool());
            assert!(!hidden.CurrentIsContentElement().unwrap().as_bool());
        }
    }
}

/// A role with a provider or a proxy of its own is pressed as well: a heading
/// by `Invoke`, a check box by its default action.
#[test]
fn another_role_is_pressed() {
    let _serial = serial();
    use AccessibilityRole::{Checkbox, Heading};
    for role in [Heading, Checkbox] {
        let mut driver = own(Some(role), false, Actions::PRESS);
        let id = nth(&driver, WidgetKind::Surface, 0);
        let its = element(driver.hwnd(id).unwrap(), None);
        driver.take_events();
        // SAFETY: plain calls on a live object.
        let done = unsafe {
            if role == Heading {
                invoke(&its).expect("it can be pressed").Invoke()
            } else {
                let legacy = UIA_LegacyIAccessiblePatternId;
                pattern::<IUIAutomationLegacyIAccessiblePattern>(&its, legacy).DoDefaultAction()
            }
        };
        done.expect("it is taken");
        driver.pump(SETTLE);
        let mut events = driver.take_events();
        events.retain(|e| matches!(e, Event::Clicked { .. } | Event::AccessibilityAction { .. }));
        let action = Action::Press;
        assert_eq!(
            events,
            [Event::AccessibilityAction { id, action }],
            "{role:?}"
        );
    }
}

/// A disabled cell keeps its window enabled, for the keys, and is not pressed
/// for all that.
#[test]
fn a_disabled_cell_is_not_pressed() {
    let _serial = serial();
    let press = What::Action(Action::Press);
    for (actions, what) in [(Actions::PRESS, press), (Actions::NONE, What::Click)] {
        let mut driver = own(Some(AccessibilityRole::Cell), true, actions);
        let id = nth(&driver, WidgetKind::Surface, 0);
        let hwnd = driver.hwnd(id).unwrap();
        for on in [false, true] {
            set(&mut driver, id, Prop::Enabled(on));
            came(&mut driver);
            asked(&driver, hwnd, what);
            assert_eq!(!came(&mut driver).is_empty(), on, "{actions:?}, on: {on}");
        }
    }
}

/// Asked for while the app answers another event, and that answer opens a
/// dialog: the action does not come, also if the dialog is gone at once.
#[test]
fn an_action_does_not_come_after_the_dialog() {
    let _serial = serial();
    for answer in Answer::ALL {
        let heard = std::rc::Rc::new(Cell::new(0));
        type Ask = Box<dyn Fn()>;
        let ask: std::rc::Rc<RefCell<Option<Ask>>> = Default::default();
        let (hears, asks) = (heard.clone(), ask.clone());
        let mut on = midway(move || {
            let (hears, asks) = (hears.clone(), asks.clone());
            let own = Surface::new()
                .height(40.0)
                .a11y_actions(|| Actions::SELECT, move |_| hears.set(hears.get() + 1));
            let go = Button::new("Go").on_click(move || {
                asks.borrow().as_ref().expect("a row")();
                answer.give();
            });
            Column::new().child(own).child(go).into()
        });
        let (shared, hwnd) = (
            on.driver.session().shared.clone(),
            on.hwnd(WidgetKind::Surface, 0),
        );
        let id = nth(&on.driver, WidgetKind::Surface, 0);
        ask.replace(Some(Box::new(move || {
            // Its message is there before the app has given its answer.
            let what = What::Action(Action::Select);
            let number = super::asked::accept(&shared, id, what);
            send(hwnd, super::window::asked_message(), number, 0);
        })));
        let go = nth(&on.driver, WidgetKind::Button, 0);
        on.driver.perform(go, NativeAction::Click);
        on.driver.run_for(Duration::from_millis(50));
        answer.was_given(&on, "a surface");
        assert_eq!(heard.get(), u32::from(!answer.comes()), "{answer:?}");
    }
}

/// Two things wait as the dialog comes, a check box's change and the action:
/// the change comes, and the app closes the dialog at that. The action, whose
/// turn is after, does not come over it.
#[test]
fn an_action_does_not_come_past_a_dialog_that_has_gone() {
    let _serial = serial();
    for comes in [false, true] {
        let heard = std::rc::Rc::new(Cell::new(0));
        type Ask = Box<dyn Fn()>;
        let ask: std::rc::Rc<RefCell<Option<Ask>>> = Default::default();
        let (hears, asks) = (heard.clone(), ask.clone());
        let mut on = midway(move || {
            let (hears, asks) = (hears.clone(), asks.clone());
            let own = Surface::new()
                .height(40.0)
                .a11y_actions(|| Actions::SELECT, move |_| hears.set(hears.get() + 1));
            let check = Checkbox::new("Check").on_toggle(|_| close_notice());
            let go = Button::new("Go").on_click(move || {
                asks.borrow().as_ref().expect("what waits")();
                if comes {
                    notice();
                }
            });
            Column::new().child(own).child(check).child(go).into()
        });
        let shared = on.driver.session().shared.clone();
        let hwnd = on.hwnd(WidgetKind::Surface, 0);
        let check = on.hwnd(WidgetKind::Checkbox, 0);
        let id = nth(&on.driver, WidgetKind::Surface, 0);
        ask.replace(Some(Box::new(move || {
            send(check, BM_CLICK, 0, 0);
            let number = super::asked::accept(&shared, id, What::Action(Action::Select));
            send(hwnd, super::window::asked_message(), number, 0);
        })));
        on.driver.take_events();
        let go = nth(&on.driver, WidgetKind::Button, 0);
        on.driver.perform(go, NativeAction::Click);
        on.driver.run_for(Duration::from_millis(50));
        let events = on.driver.take_events();
        let toggled = |e: &Event| matches!(e, Event::Toggled { .. });
        assert!(events.iter().any(toggled), "{comes}: {events:?}");
        assert!(on.modals_are_gone(), "{comes}");
        assert_eq!(heard.get(), u32::from(!comes), "{comes}: {events:?}");
    }
}

/// `SelectionItem.IsSelected` changes are told, with what it is now.
#[test]
fn a_changed_selected_state_is_told() {
    #[windows::core::implement(IUIAutomationPropertyChangedEventHandler)]
    struct States(Arc<Mutex<Vec<bool>>>);
    impl IUIAutomationPropertyChangedEventHandler_Impl for States_Impl {
        fn HandlePropertyChangedEvent(
            &self,
            _: windows::core::Ref<IUIAutomationElement>,
            property: UIA_PROPERTY_ID,
            new: &windows::Win32::System::Variant::VARIANT,
        ) -> Result<()> {
            assert_eq!(property, UIA_SelectionItemIsSelectedPropertyId);
            self.0.lock().unwrap().push(bool::try_from(new)?);
            Ok(())
        }
    }
    let _serial = serial();
    let _com = super::util::ComGuard::init();
    let selected = signal(None);
    let mut driver = boot(move || rows(move |list| list.selection(selected)));
    let told = Arc::new(Mutex::new(Vec::new()));
    let handler: IUIAutomationPropertyChangedEventHandler = States(told.clone()).into();
    // SAFETY: COM calls on live objects of this thread, removed below.
    let automation: IUIAutomation = unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).expect("UIA");
        let row = automation.ElementFromHandle(window_of(&driver, "Row 1"));
        automation
            .AddPropertyChangedEventHandlerNativeArray(
                &row.expect("its element"),
                TreeScope_Element,
                None,
                &handler,
                &[UIA_SelectionItemIsSelectedPropertyId],
            )
            .expect("listen");
        automation
    };
    let ui = driver.core().handle();
    RAISED.take();
    for (row, now) in [(1, true), (2, false)] {
        ui.setter(&selected).set(Some(row));
        driver.run_for(Duration::from_millis(300));
        let mut heard = std::mem::take(&mut *told.lock().unwrap());
        // UI Automation may tell a listener of the same process twice.
        heard.dedup();
        assert_eq!(heard, [now], "row {row}");
        // Once for each of the two rows that changed, and the event with it.
        let state = UIA_SelectionItemIsSelectedPropertyId.0;
        let raised = RAISED.take();
        let states = raised.iter().filter(|id| **id == state).count();
        assert_eq!(states, row as usize, "row {row}: {raised:?}");
    }
    // SAFETY: as above.
    let _ = unsafe { automation.RemoveAllEventHandlers() };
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
            let row = automation.ElementFromHandle(window_of(&driver, name));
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
        RAISED.take();
        change();
        driver.run_for(Duration::from_millis(300));
        let mut heard = std::mem::take(&mut *told.lock().unwrap());
        // UI Automation may tell a listener of the same process twice.
        heard.dedup();
        let expected: Vec<i32> = event.iter().map(|e| e.0).collect();
        assert_eq!(heard, expected, "step {n}");
        // Each once. The second takes the selection from one row for another,
        // which is told too.
        let state = UIA_SelectionItemIsSelectedPropertyId.0;
        let mut raised = RAISED.take();
        raised.sort();
        let mut expected = vec![state; if n == 1 { 2 } else { 1 }];
        expected.push(event.unwrap_or(events[0]).0);
        expected.sort();
        assert_eq!(raised, expected, "step {n}");
    }
    // SAFETY: as above.
    let _ = unsafe { automation.RemoveAllEventHandlers() };
}

/// `item` of the surface `hwnd`, as UI Automation has it: called at once, and
/// nothing is delivered in between.
fn kept<T: Interface>(driver: &Win32TestDriver, hwnd: HWND, pattern: UIA_PATTERN_ID) -> T {
    let its = provider(&driver.session().shared, hwnd).expect("its provider");
    // SAFETY: a plain call on a live object.
    unsafe { its.GetPatternProvider(pattern) }
        .and_then(|pattern| pattern.cast())
        .expect("the pattern")
}

fn set(driver: &mut Win32TestDriver, id: WidgetId, prop: Prop) {
    let set = Mutation::SetProp { id, prop };
    driver.apply_mutations(vec![set]).expect("it is applied");
}

/// What came of what was asked for.
fn came(driver: &mut Win32TestDriver) -> Vec<Event> {
    driver.pump(SETTLE);
    let mut events = driver.take_events();
    events.retain(|e| matches!(e, Event::Clicked { .. } | Event::AccessibilityAction { .. }));
    events
}

/// A row is added and taken away again, or the other way round, before the
/// app hears of the first: both are done.
#[test]
fn two_things_asked_for_at_once_are_both_done() {
    let _serial = serial();
    for before in [vec![], vec![1]] {
        let (selected, was) = (signal(before.clone()), !before.is_empty());
        let mut driver = boot(move || rows(move |list| list.multi_selection(selected)));
        let row = window_of(&driver, "Row 1");
        let its: ISelectionItemProvider = kept(&driver, row, UIA_SelectionItemPatternId);
        // SAFETY: plain calls on a live object.
        unsafe {
            let done = if was {
                its.RemoveFromSelection()
                    .and_then(|()| its.AddToSelection())
            } else {
                its.AddToSelection()
                    .and_then(|()| its.RemoveFromSelection())
            };
            done.expect("both are taken");
        }
        driver.pump(SETTLE);
        assert_eq!(selected.get_untracked(), before);
    }
}

/// What was accepted comes, or nothing: a press that is withdrawn meanwhile is
/// no click, and a click is none that is offered since. Asked for after that,
/// the surface has a click or nothing to press.
#[test]
fn what_was_accepted_comes_or_nothing() {
    let _serial = serial();
    let invalid = Some(UIA_E_INVALIDOPERATION);
    for role in [None, Some(AccessibilityRole::Heading)] {
        for clickable in [true, false] {
            let what = format!("{role:?}, clickable: {clickable}");
            let mut driver = own(role, clickable, Actions::PRESS);
            let id = nth(&driver, WidgetKind::Surface, 0);
            let hwnd = driver.hwnd(id).unwrap();
            let press: IInvokeProvider = if role.is_none() {
                kept(&driver, hwnd, UIA_InvokePatternId)
            } else {
                let shared = &driver.session().shared;
                let role = super::uia_provider::Role::Heading;
                let its = super::uia_provider::provider(shared, hwnd, role).unwrap();
                // SAFETY: a plain call on a live object (here and below).
                let its = unsafe { its.GetPatternProvider(UIA_InvokePatternId) };
                its.and_then(|its| its.cast()).expect("the pattern")
            };
            came(&mut driver);
            unsafe { press.Invoke() }.expect("it is taken");
            set(&mut driver, id, Prop::AccessibilityActions(Actions::NONE));
            assert_eq!(came(&mut driver), [], "{what}");
            let after = refusal(unsafe { press.Invoke() });
            assert_eq!(after, if clickable { None } else { invalid }, "{what}");
            set(&mut driver, id, Prop::AccessibilityActions(Actions::PRESS));
            let click = [Event::Clicked { id }];
            let expected: &[Event] = if clickable { &click } else { &[] };
            assert_eq!(came(&mut driver), expected, "{what}");
        }
    }
}

/// Nor is the click that was accepted one of a surface that takes none by then.
#[test]
fn an_accepted_click_needs_a_clickable_surface() {
    let _serial = serial();
    let mut driver = own(None, true, Actions::NONE);
    let id = nth(&driver, WidgetKind::Surface, 0);
    let hwnd = driver.hwnd(id).unwrap();
    for clickable in [false, true] {
        came(&mut driver);
        let shared = driver.session().shared.clone();
        super::asked::press(&shared, hwnd, id).expect("it is taken");
        set(&mut driver, id, Prop::Clickable(clickable));
        let expected = clickable.then_some(Event::Clicked { id });
        assert_eq!(came(&mut driver), Vec::from_iter(expected), "{clickable}");
        set(&mut driver, id, Prop::Clickable(true));
    }
}

/// The window of a surface with `within` in it, and another beside it.
fn beside(actions: Actions) -> (Win32TestDriver, [WidgetId; 3]) {
    let driver = boot(move || {
        let own = |name: &str| {
            Surface::new()
                .height(40.0)
                .on_click(|| {})
                .a11y_label(name.to_string())
                .a11y_actions(move || actions, |_| {})
        };
        let inside = Surface::new().child(own("One"));
        Column::new().child(inside).child(own("Two")).into()
    });
    let named = |name: &str| {
        let hwnd = window_of(&driver, name);
        super::asked::widget_at(&driver.session().shared, hwnd).unwrap()
    };
    let (one, two) = (named("One"), named("Two"));
    let around = {
        let st = driver.session().shared.state.borrow();
        st.widgets[&one.0].parent.container().unwrap()
    };
    (driver, [around, one, two])
}

/// What was asked for before a dialog came is not done after it, though the
/// dialog is gone by the time the message arrives.
#[test]
fn a_dialog_that_came_and_went_makes_it_late() {
    let _serial = serial();
    let (mut driver, [_, one, two]) = beside(Actions::PRESS | Actions::SELECT);
    let hwnd = driver.hwnd(one).unwrap();
    for dialog in [true, false] {
        for what in [What::Action(Action::Select), What::Click, What::Value(1.0)] {
            // (One of these makes a number field of it.)
            let role = Prop::AccessibilityRole(AccessibilityRole::Group);
            set(&mut driver, one, role);
            driver.pump(SETTLE);
            driver.take_events();
            let shared = driver.session().shared.clone();
            super::asked::ask(&shared, hwnd, one, |_| Ok(Some(what))).expect("it is taken");
            if what == What::Value(1.0) {
                let range = aluminium_core::protocol::AccessibilityRange::new(2.0, 0.0, 5.0, 1.0);
                let role = Prop::AccessibilityRole(AccessibilityRole::SpinButton);
                set(&mut driver, one, role);
                set(
                    &mut driver,
                    one,
                    Prop::AccessibilityRange(Some(Box::new(range))),
                );
            }
            if dialog {
                set(&mut driver, two, Prop::Modal(true));
                set(&mut driver, two, Prop::Modal(false));
            }
            driver.pump(SETTLE);
            let events = driver.take_events();
            let done = |e: &Event| {
                matches!(
                    e,
                    Event::Clicked { .. }
                        | Event::AccessibilityAction { .. }
                        | Event::AccessibilityAdjusted { .. }
                )
            };
            let done = events.iter().filter(|e| done(e)).count();
            assert_eq!(done, usize::from(!dialog), "{what:?}, {dialog}: {events:?}");
        }
    }
}

/// What does not show is refused, and so is what was asked for before it was
/// hidden.
#[test]
fn what_is_hidden_is_refused() {
    let _serial = serial();
    let (mut driver, [around, one, _]) = beside(Actions::PRESS | Actions::SELECT);
    let hwnd = driver.hwnd(one).unwrap();
    let its: ISelectionItemProvider = kept(&driver, hwnd, UIA_SelectionItemPatternId);
    let press: IInvokeProvider = kept(&driver, hwnd, UIA_InvokePatternId);
    for hidden in [around, one] {
        came(&mut driver);
        // SAFETY: plain calls on live objects (here and below).
        unsafe { its.Select().and_then(|()| press.Invoke()) }.expect("they are taken");
        set(&mut driver, hidden, Prop::Hidden(true));
        assert_eq!(came(&mut driver), []);
        let off = Some(UIA_E_ELEMENTNOTENABLED);
        assert_eq!(refusal(unsafe { its.Select() }), off);
        assert_eq!(refusal(unsafe { press.Invoke() }), off);
        set(&mut driver, hidden, Prop::Hidden(false));
        unsafe { its.Select() }.expect("it is taken");
        let action = Action::Select;
        assert_eq!(
            came(&mut driver),
            [Event::AccessibilityAction { id: one, action }]
        );
    }
}

/// Windows gives a window that is gone to another: the provider of the first
/// does nothing to the second, and neither does what was asked of the first.
#[test]
fn another_widget_with_the_window_gets_nothing() {
    let _serial = serial();
    let (mut driver, [_, one, two]) = beside(Actions::PRESS | Actions::SELECT);
    let shared = driver.session().shared.clone();
    let hwnd = driver.hwnd(two).unwrap();
    came(&mut driver);
    let gone = provider_of(&shared, hwnd, one);
    let refused = Some(UIA_E_ELEMENTNOTAVAILABLE);
    // SAFETY: plain calls on a live object.
    unsafe {
        assert_eq!(
            refusal(gone.GetPatternProvider(UIA_InvokePatternId).map(drop)),
            refused
        );
        let its: ISelectionItemProvider = gone.cast().unwrap();
        assert_eq!(refusal(its.Select()), refused);
        let press: IInvokeProvider = gone.cast().unwrap();
        assert_eq!(refusal(press.Invoke()), refused);
    }
    let what = What::Action(Action::Select);
    assert_eq!(
        refusal(super::asked::ask(&shared, hwnd, one, |_| Ok(Some(what)))),
        refused
    );
    let number = super::asked::accept(&shared, one, what);
    send(hwnd, super::window::asked_message(), number, 0);
    // Nor a number that is nobody's.
    send(hwnd, super::window::asked_message(), number + 1, 0);
    assert_eq!(came(&mut driver), []);
    // The same of its own is done.
    asked(&driver, hwnd, what);
    assert_eq!(came(&mut driver).len(), 1);
}

/// With a role of another provider, one that a client kept does no more.
#[test]
fn a_role_it_does_not_serve_ends_a_kept_pattern() {
    let _serial = serial();
    let (mut driver, [_, one, _]) = beside(Actions::PRESS | Actions::SELECT);
    let hwnd = driver.hwnd(one).unwrap();
    let its: ISelectionItemProvider = kept(&driver, hwnd, UIA_SelectionItemPatternId);
    set(
        &mut driver,
        one,
        Prop::AccessibilityRole(AccessibilityRole::Slider),
    );
    came(&mut driver);
    // SAFETY: a plain call on a live object.
    let refused = refusal(unsafe { its.Select() });
    assert_eq!(refused, Some(UIA_E_ELEMENTNOTAVAILABLE));
    assert_eq!(came(&mut driver), []);
}

/// Two of a kind, and a surface that can be over both.
struct Kept {
    driver: Win32TestDriver,
    hwnd: HWND,
    one: WidgetId,
    two: WidgetId,
    over: WidgetId,
    /// What a client does with the object it has of the first.
    act: Box<dyn Fn() -> Result<()>>,
}

const KINDS: [&str; 7] = [
    "heading",
    "check box",
    "cell",
    "row",
    "number",
    "choice",
    "scroll view",
];

fn kept_of(kind: &'static str) -> Kept {
    let driver = boot(move || {
        let surface = |role, name: &str| {
            let own = Surface::new().height(40.0).a11y_role(role);
            own.a11y_label(name.to_string())
        };
        let make = |name: &str| -> View {
            use AccessibilityRole::{Cell, Checkbox, Heading, ListItem, SpinButton};
            match kind {
                "heading" => surface(Heading, name).on_click(|| {}).into(),
                "check box" => surface(Checkbox, name).on_click(|| {}).into(),
                "cell" => surface(Cell, name).on_click(|| {}).into(),
                "row" => surface(ListItem, name)
                    .a11y_actions(|| Actions::SELECT, |_| {})
                    .into(),
                "number" => {
                    let range = || AccessibilityRange::new(2.0, 0.0, 5.0, 1.0);
                    surface(SpinButton, name).a11y_range(range, |_| {}).into()
                }
                "choice" => {
                    let group = RadioGroup::new(["A", "B"]).a11y_label(name.to_string());
                    ThemeScope::control_style(ControlStyle::Themed, group).into()
                }
                _ => Scroll::new(Surface::new().height(400.0))
                    .height(60.0)
                    .a11y_label(name.to_string())
                    .into(),
            }
        };
        let over = Surface::new().height(20.0).a11y_label("Over");
        Column::new()
            .child(make("One"))
            .child(make("Two"))
            .child(over)
            .into()
    });
    let shared = driver.session().shared.clone();
    let named = |name: &str| {
        let st = shared.state.borrow();
        let mut all = st.widgets.iter();
        let found = all.find(|(_, w)| w.a11y.label == name);
        WidgetId(*found.expect("a widget").0)
    };
    let [one, two, over] = ["One", "Two", "Over"].map(named);
    let hwnd = driver.hwnd(one).unwrap();
    let ranged = |pattern| {
        let role = super::uia_provider::Role::Heading;
        let its = super::uia_provider::provider(&shared, hwnd, role).unwrap();
        // SAFETY: a plain call on a live object (here and below).
        unsafe { its.GetPatternProvider(pattern) }.expect("the pattern")
    };
    let act: Box<dyn Fn() -> Result<()>> = match kind {
        "heading" => {
            let its: IInvokeProvider = ranged(UIA_InvokePatternId).cast().unwrap();
            Box::new(move || unsafe { its.Invoke() })
        }
        "check box" | "cell" => {
            let its = super::tests_states::own_acc(hwnd);
            let own = windows::Win32::System::Variant::VARIANT::from(0);
            Box::new(move || unsafe { its.accDoDefaultAction(&own) })
        }
        "row" => {
            let its: ISelectionItemProvider = kept(&driver, hwnd, UIA_SelectionItemPatternId);
            Box::new(move || unsafe { its.Select() })
        }
        "number" => {
            let its: IRangeValueProvider = ranged(UIA_RangeValuePatternId).cast().unwrap();
            Box::new(move || unsafe { its.SetValue(3.0) })
        }
        "choice" => {
            let its = super::uia_choice::option(&shared, hwnd, 1);
            Box::new(move || unsafe { its.Select() })
        }
        _ => {
            let its = super::uia_scroll::provider(&shared, hwnd).expect("overlay bars");
            let its: IScrollProvider = its.cast().unwrap();
            Box::new(move || unsafe { its.SetScrollPercent(UIA_ScrollPatternNoScroll, 50.0) })
        }
    };
    Kept {
        driver,
        hwnd,
        one,
        two,
        over,
        act,
    }
}

/// What came of what was asked for, with what a value comes to.
fn done(driver: &mut Win32TestDriver) -> Vec<Event> {
    driver.pump(SETTLE);
    let mut events = driver.take_events();
    events.retain(|e| {
        matches!(
            e,
            Event::Clicked { .. }
                | Event::AccessibilityAction { .. }
                | Event::AccessibilityAdjusted { .. }
                | Event::Pointer(_)
        )
    });
    events
}

/// Asked for while a dialog is over it, or while it is disabled, whatever acts
/// is refused at once: nothing comes of it when that is over before a message
/// is read.
#[test]
fn what_is_out_of_reach_is_refused_at_once() {
    let _serial = serial();
    let off = Some(UIA_E_ELEMENTNOTENABLED);
    for kind in KINDS.into_iter().filter(|kind| *kind != "scroll view") {
        for covered in [true, false] {
            let what = format!("{kind}, covered: {covered}");
            let mut on = kept_of(kind);
            let out = |on: &mut Kept, is: bool| match covered {
                true => set(&mut on.driver, on.over, Prop::Modal(is)),
                false => set(&mut on.driver, on.one, Prop::Enabled(!is)),
            };
            done(&mut on.driver);
            out(&mut on, true);
            assert_eq!(refusal((on.act)()), off, "{what}");
            out(&mut on, false);
            assert_eq!(done(&mut on.driver), [], "{what}");
            (on.act)().expect("it is taken");
            assert!(!done(&mut on.driver).is_empty(), "{what}");
        }
    }
}

/// The window a client's object is of has another widget by now, one of the
/// same kind: the object is of nothing.
#[test]
fn a_kept_object_does_nothing_to_another_widget() {
    let _serial = serial();
    for kind in KINDS {
        let mut on = kept_of(kind);
        let shared = on.driver.session().shared.clone();
        let is = |id: WidgetId| {
            let mut st = shared.state.borrow_mut();
            st.widget_ids.insert(super::util::key(on.hwnd), id);
        };
        done(&mut on.driver);
        is(on.two);
        let refused = refusal((on.act)());
        is(on.one);
        assert_eq!(refused, Some(UIA_E_ELEMENTNOTAVAILABLE), "{kind}");
        assert_eq!(done(&mut on.driver), [], "{kind}");
        (on.act)().expect("it is taken");
        let came = done(&mut on.driver);
        assert!(!came.is_empty() || kind == "scroll view", "{kind}");
    }
}

/// What was accepted of a role is not done to one that has no such thing,
/// though the rest of what it offers is still there.
#[test]
fn a_changed_role_ends_what_was_accepted() {
    let _serial = serial();
    use AccessibilityRole::{Button, Checkbox, Slider};
    for (kind, role, stays) in [
        ("row", Slider, false),
        ("row", Button, true),
        ("number", Checkbox, false),
        ("number", Slider, true),
        // Any role is pressed.
        ("heading", Checkbox, true),
    ] {
        let mut on = kept_of(kind);
        done(&mut on.driver);
        (on.act)().expect("it is taken");
        set(&mut on.driver, on.one, Prop::AccessibilityRole(role));
        let came = done(&mut on.driver);
        assert_eq!(!came.is_empty(), stays, "{kind}, {role:?}: {came:?}");
    }
}

/// An option that was chosen is one still as its message comes: of a group that
/// is a choice, is enabled, and has that option there.
#[test]
fn an_option_is_chosen_while_it_is_one() {
    let _serial = serial();
    let items = |all: [&str; 2]| Prop::Items(all.map(String::from).to_vec());
    for (change, stays) in [
        (None, true),
        (Some(Prop::AccessibilityHelp("Help".into())), true),
        (
            Some(Prop::AccessibilityRole(AccessibilityRole::Group)),
            false,
        ),
        (Some(Prop::Enabled(false)), false),
        (Some(items(["B", "A"])), false),
    ] {
        let mut on = kept_of("choice");
        done(&mut on.driver);
        (on.act)().expect("it is taken");
        let what = format!("{change:?}");
        if let Some(prop) = change {
            set(&mut on.driver, on.one, prop);
        }
        assert_eq!(!done(&mut on.driver).is_empty(), stays, "{what}");
    }
    // Or another surface is where the option's was, or none.
    for gone in [false, true] {
        let mut on = kept_of("choice");
        let [first, second] = {
            let st = on.driver.session().shared.state.borrow();
            let group = aluminium_core::protocol::NativeParent::SurfaceContent(on.one);
            let parts = super::order::document_children(&st, group);
            [parts[0], parts[1]]
        };
        done(&mut on.driver);
        (on.act)().expect("it is taken");
        let change = match gone {
            true => Mutation::SetProp {
                id: first,
                prop: Prop::Hidden(true),
            },
            false => Mutation::Reorder {
                id: second,
                before: Some(first),
            },
        };
        on.driver.apply_mutations(vec![change]).expect("applied");
        assert_eq!(done(&mut on.driver), [], "gone: {gone}");
    }
}

/// A range may have no end, and a value that is no number is none of it.
#[test]
fn a_range_without_an_end_takes_numbers() {
    use windows::Win32::Foundation::E_INVALIDARG;
    let _serial = serial();
    let mut on = kept_of("number");
    let range = AccessibilityRange::new(2.0, f64::NEG_INFINITY, f64::INFINITY, 1.0);
    let range = Prop::AccessibilityRange(Some(Box::new(range)));
    set(&mut on.driver, on.one, range);
    let shared = on.driver.session().shared.clone();
    done(&mut on.driver);
    for value in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        let refused = super::uia_provider::set_range_value(&shared, on.hwnd, value);
        assert_eq!(refusal(refused), Some(E_INVALIDARG.0 as u32), "{value}");
        assert_eq!(done(&mut on.driver), [], "{value}");
    }
    super::uia_provider::set_range_value(&shared, on.hwnd, 1e6).expect("it is taken");
    let (id, value) = (on.one, 1e6);
    let adjusted = Event::AccessibilityAdjusted { id, value };
    assert_eq!(done(&mut on.driver), [adjusted]);
}

/// A request goes with its message: also with one that comes while nothing can
/// be told, or that cannot be sent as the queue is full.
#[test]
fn no_request_stays_behind() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_NULL};
    let _serial = serial();
    let mut on = kept_of("row");
    let shared = on.driver.session().shared.clone();
    done(&mut on.driver);
    let what = What::Action(Action::Select);
    for half in super::content::Half::BOTH {
        let number = super::asked::accept(&shared, on.one, what);
        assert_eq!(shared.requests.count(), 1);
        let message = super::window::asked_message();
        half.changing(&shared, || send(on.hwnd, message, number, 0));
        assert_eq!(shared.requests.count(), 0, "it came: {half:?}");
    }
    // SAFETY: messages of no meaning to a live window of this thread.
    let post = || unsafe { PostMessageW(Some(on.hwnd), WM_NULL, WPARAM(0), LPARAM(0)) };
    let posted = (0..100_000).take_while(|_| post().is_ok()).count();
    assert!(posted < 100_000, "the queue takes no more at some time");
    assert!((on.act)().is_err(), "it cannot be sent");
    assert_eq!(shared.requests.count(), 0, "it was not sent");
    assert_eq!(done(&mut on.driver), []);
    (on.act)().expect("there is room again");
    assert_eq!(shared.requests.count(), 1);
    assert_eq!(done(&mut on.driver).len(), 1);
    assert_eq!(shared.requests.count(), 0);
}

/// A group that only offers an action is something: its text does not stand in
/// its place.
#[test]
fn a_group_that_offers_is_not_left_out() {
    let _serial = serial();
    let mut driver = boot(|| {
        Surface::new()
            .height(40.0)
            .a11y_role(AccessibilityRole::Group)
            .a11y_actions(|| Actions::PRESS, |_| {})
            .child(Text::new("Inside"))
            .into()
    });
    let id = nth(&driver, WidgetKind::Surface, 0);
    let hwnd = driver.hwnd(id).unwrap();
    for (actions, there) in [
        (Actions::PRESS, true),
        (Actions::NONE, false),
        (Actions::SELECT, true),
    ] {
        set(&mut driver, id, Prop::AccessibilityActions(actions));
        driver.pump(SETTLE);
        // SAFETY: a plain property of a live object.
        let shown = unsafe { element(hwnd, None).CurrentIsControlElement() }.unwrap();
        assert_eq!(shown.as_bool(), there, "{actions:?}");
    }
}

/// Nor is it the chrome of a field: an editor in it keeps its own frame.
#[test]
fn an_editor_in_a_group_that_offers_keeps_its_frame() {
    let _serial = serial();
    let driver = boot(|| {
        let group = |actions: Actions| {
            Surface::new()
                .a11y_role(AccessibilityRole::Group)
                .a11y_actions(move || actions, |_| {})
                .child(TextInput::new())
        };
        let offers = group(Actions::PRESS);
        Column::new()
            .child(group(Actions::NONE))
            .child(offers)
            .into()
    });
    // (The text starts further in where there is a frame.)
    let text_left = |n: usize| {
        let hwnd = driver.hwnd(nth(&driver, WidgetKind::TextInput, n)).unwrap();
        let mut rect = RECT::default();
        send(hwnd, EM_GETRECT, 0, &mut rect as *mut RECT as isize);
        rect.left
    };
    let lefts = [text_left(0), text_left(1)];
    assert!(lefts[0] < lefts[1], "{lefts:?}");
}

/// A field commits what was typed as it loses the focus, and the app may
/// answer that with a dialog: a press of a row comes after both.
#[test]
fn a_press_comes_after_the_commit() {
    let _serial = serial();
    for answer in Answer::ALL {
        let value = signal(1.0);
        let read: std::rc::Rc<RefCell<Vec<f64>>> = Default::default();
        let reads = read.clone();
        let mut on = midway(move || {
            let reads = reads.clone();
            let number = NumberInput::new(0.0, 10.0)
                .value(move || value.get())
                .on_change(move |to| {
                    value.set(to);
                    answer.give();
                });
            let list = rows(move |list| {
                let reads = reads.clone();
                list.on_activate(move |_| reads.borrow_mut().push(value.get_untracked()))
            });
            Column::new().child(number).child(list).into()
        });
        let field = nth(&on.driver, WidgetKind::NumberInput, 0);
        let hwnd = on.driver.hwnd(field).unwrap();
        on.driver.perform(field, NativeAction::Focus);
        on.driver.pump(SETTLE);
        send(hwnd, windows::Win32::UI::Controls::EM_SETSEL, 0, -1);
        on.driver
            .key_press(W, Key::Character('7'), Modifiers::NONE)
            .unwrap();
        assert_eq!(value.get_untracked(), 1.0, "it is typed, not committed");
        let row = window_of(&on.driver, "Row 1");
        let press: IInvokeProvider = kept(&on.driver, row, UIA_InvokePatternId);
        // SAFETY: a plain call on a live object.
        unsafe { press.Invoke() }.expect("it is taken");
        on.driver.run_for(Duration::from_millis(500));
        answer.was_given(&on, "a press");
        assert_eq!(value.get_untracked(), 7.0, "{answer:?}");
        let expected: &[f64] = if answer.comes() { &[] } else { &[7.0] };
        assert_eq!(*read.borrow(), expected, "{answer:?}");
    }
}
