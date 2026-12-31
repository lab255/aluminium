//! Accessibility props, exposed to UI Automation through dynamic
//! annotation (`IAccPropServices`).
//!
//! Common controls already have UI Automation providers (through the
//! MSAA proxy): a button's name is its text, an edit is an `Edit`, and so
//! on. The props override what the proxy reports, per HWND, without a
//! custom provider:
//!
//! * `AccessibilityLabel` → the name (`PROPID_ACC_NAME`). Without one, a
//!   widget whose kind has no visible name of its own (anything but a
//!   label, button or checkbox) is annotated with an **empty** name, so the
//!   proxy's label heuristic (the text of the preceding static control)
//!   does not invent one: the contract says only a label's, button's or
//!   checkbox's text is a name.
//! * `AccessibilityHelp` → UIA `HelpText` (`PROPID_ACC_HELP`).
//! * `AccessibilityIdentifier` → UIA `AutomationId` (UIA property
//!   annotation, Windows 8 and later).
//! * `AccessibilityHidden` → removed from UI Automation's control and
//!   content views (`IsControlElement` and `IsContentElement` false).
//! * `AccessibilityRole` on a surface or image, a clickable surface's
//!   implicit button role, a plain surface's group role and a divider's
//!   separator role → the MSAA role (`PROPID_ACC_ROLE`), which the proxy
//!   maps to a UIA control type. So do a radio group's container
//!   (grouping), a scroll container (pane) and a number input's `EDIT`
//!   (spin button); the number input's up-down is left out of UI
//!   Automation's control view, so the pair reads as one spin button.
//! * A `Switch` (a text-less checkbox here) is annotated with the
//!   localized control type "toggle switch", as Windows' own toggle
//!   switches report (English only: there is no system string to borrow).
//! * A `Status` is a group with the localized control type "status" and UIA
//!   `LiveSetting` polite, as browsers expose ARIA's `status`. The backend
//!   raises no `LiveRegionChanged` for it: the app's `announce` reads the
//!   message, and both would read it twice.
//!
//! * States: `AccessibilitySelected` → `STATE_SYSTEM_SELECTED` (UIA
//!   SelectionItem), `AccessibilityRequired` → UIA `IsRequiredForForm`.
//!   A themed control is a surface carrying its control's role and state
//!   (`Enabled`, `Checked`, `Value` with `Range`, `Items` with
//!   `Selected`): disabled → `STATE_SYSTEM_UNAVAILABLE` (UIA IsEnabled
//!   false), checked → `STATE_SYSTEM_CHECKED` (the Toggle pattern of a
//!   check button), and the value or selected item → the accessible value
//!   (the Value and LegacyIAccessible patterns). An annotated state
//!   replaces the whole live one, the focus included, so a surface's is
//!   never annotated: its accessible object adds these bits to the live
//!   ones (`surface_acc.rs`). A native control's `AccessibilitySelected`
//!   is, by a server that reads the live state when asked
//!   (`selected_state.rs`).
//!
//! Annotation needs COM; the backend initializes it (apartment-threaded)
//! on first use, as it does for WIC.
//!
//! The first annotation of a process has to come before its first WebView2:
//! after one, Windows says that each annotation is set and sets none, for as
//! long as the process lives. So the service comes with a first annotation
//! (`annotate_once`), and `web_view.rs` asks for the service before it makes a
//! web view.

use std::rc::Rc;

use aluminium_core::protocol::{
    AccessibilityRole, NativeParent, Prop, WidgetId, WidgetKind, WindowId,
};

use super::state::{A11yData, Shared, State};
use super::util::session_com;

use windows::core::{w, Interface, GUID, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    AccessibleObjectFromWindow, AutomationId_Property_GUID, CLSID_AccPropServices, IAccPropServer,
    IAccPropServices, IAccessible, IsContentElement_Property_GUID, IsControlElement_Property_GUID,
    IsRequiredForForm_Property_GUID, LiveSetting_Property_GUID, LocalizedControlType_Property_GUID,
    Polite, ANNO_THIS, PROPID_ACC_HELP, PROPID_ACC_NAME, PROPID_ACC_ROLE, PROPID_ACC_STATE,
    PROPID_ACC_VALUE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, CHILDID_SELF, OBJID_CLIENT, WINDOW_EX_STYLE, WS_POPUP,
};

/// MSAA role numbers (oleacc.h), for the roles a widget can be annotated
/// with.
fn msaa_role(role: AccessibilityRole) -> i32 {
    match role {
        AccessibilityRole::Group | AccessibilityRole::RadioGroup => 20, // ROLE_SYSTEM_GROUPING
        AccessibilityRole::Text | AccessibilityRole::Heading => 41,     // ROLE_SYSTEM_STATICTEXT
        // A drawn calendar and its days: a day outside a table is pressed
        // as a button is.
        AccessibilityRole::Calendar => 20, // ROLE_SYSTEM_GROUPING
        AccessibilityRole::Status => 20,   // ROLE_SYSTEM_GROUPING (`refresh` adds the rest)
        // No role is a colour well's: Windows' own colour buttons are buttons.
        AccessibilityRole::Button | AccessibilityRole::Cell | AccessibilityRole::ColorWell => 43, // ROLE_SYSTEM_PUSHBUTTON
        AccessibilityRole::Link => 30, // ROLE_SYSTEM_LINK
        AccessibilityRole::Checkbox | AccessibilityRole::Switch => 44, // ROLE_SYSTEM_CHECKBUTTON
        AccessibilityRole::RadioButton => 45, // ROLE_SYSTEM_RADIOBUTTON
        AccessibilityRole::Slider => 51, // ROLE_SYSTEM_SLIDER
        AccessibilityRole::ProgressIndicator => 48, // ROLE_SYSTEM_PROGRESSBAR
        AccessibilityRole::PopUpButton => 46, // ROLE_SYSTEM_COMBOBOX
        AccessibilityRole::TextField
        | AccessibilityRole::SecureTextField
        | AccessibilityRole::TextArea => 42, // ROLE_SYSTEM_TEXT
        AccessibilityRole::SpinButton => 52, // ROLE_SYSTEM_SPINBUTTON
        AccessibilityRole::Image => 40, // ROLE_SYSTEM_GRAPHIC
        AccessibilityRole::ScrollArea => 16, // ROLE_SYSTEM_PANE
        AccessibilityRole::Separator => 21, // ROLE_SYSTEM_SEPARATOR
        AccessibilityRole::List => 33, // ROLE_SYSTEM_LIST
        AccessibilityRole::ListItem => 34, // ROLE_SYSTEM_LISTITEM
        AccessibilityRole::WebArea => 15, // ROLE_SYSTEM_DOCUMENT
        AccessibilityRole::Log => 42,  // ROLE_SYSTEM_TEXT
        other => {
            aluminium_core::unhandled!("win32", "AccessibilityRole", &other);
            20
        }
    }
}

/// The annotation service, created on first use.
fn services(shared: &Shared) -> Option<IAccPropServices> {
    if let Some(s) = shared.acc_props.borrow().as_ref() {
        return Some(s.clone());
    }
    session_com(shared);
    // SAFETY: standard in-process activation of a system COM class.
    let created: windows::core::Result<IAccPropServices> =
        unsafe { CoCreateInstance(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER) };
    let services = created.ok()?;
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| annotate_once(&services));
    *shared.acc_props.borrow_mut() = Some(services.clone());
    Some(services)
}

/// Before the session's first web view: see the module's documentation.
pub(super) fn before_a_web_view(shared: &Shared) {
    let _ = services(shared);
}

/// The process's first annotation, on a window that is never shown. Says so if
/// it is lost: then someone else made a web view before.
fn annotate_once(services: &IAccPropServices) {
    // SAFETY: a system class, and a window that is gone when this returns.
    unsafe {
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        );
        let Ok(hwnd) = hwnd else {
            return;
        };
        set_str(services, hwnd, PROPID_ACC_NAME, Some("first"));
        if name_of(hwnd).is_ok_and(|name| name != "first") {
            eprintln!(
                "aluminium-windows: this process made a WebView2 before Aluminium started. \
                 Roles, names and states are missing for assistive technology \
                 (see the crate's documentation)"
            );
        }
        let _ = DestroyWindow(hwnd);
    }
}

/// The name assistive technology reads of `hwnd`, a window of this thread.
fn name_of(hwnd: HWND) -> windows::core::Result<String> {
    let mut object: Option<IAccessible> = None;
    // SAFETY: the object is written as the interface asked for; a COM call on
    // it.
    unsafe {
        AccessibleObjectFromWindow(
            hwnd,
            OBJID_CLIENT.0 as u32,
            &IAccessible::IID,
            (&raw mut object).cast(),
        )?;
        let object = object.ok_or_else(windows::core::Error::empty)?;
        let name = object.get_accName(&VARIANT::from(CHILDID_SELF as i32))?;
        Ok(name.to_string())
    }
}

/// Whether `prop` is a state this module annotates: `AccessibilitySelected`
/// and `AccessibilityRequired` on any widget, and on a surface the themed
/// control state (`Enabled`, `Checked`, `Value`, `Range`,
/// `AccessibilityRange`, `Items`, `Selected`), which a native widget shows
/// itself.
pub(super) fn is_state_prop(kind: WidgetKind, prop: &Prop) -> bool {
    match prop {
        Prop::AccessibilitySelected(_) | Prop::AccessibilityRequired(_) => true,
        Prop::Enabled(_)
        | Prop::Checked(_)
        | Prop::Value(_)
        | Prop::Range { .. }
        | Prop::AccessibilityRange(_)
        | Prop::Items(_)
        | Prop::Selected(_)
        | Prop::Text(_) => kind == WidgetKind::Surface,
        _ => false,
    }
}

/// Apply a state prop ([`is_state_prop`]) to widget `id`.
pub(super) fn apply_state(shared: &Rc<Shared>, id: WidgetId, prop: Prop) {
    let selection = matches!(prop, Prop::Selected(_));
    let mut was = None;
    let mut options = false;
    {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.widgets.get_mut(&id.0) else {
            return;
        };
        let a = &mut w.a11y;
        match prop {
            Prop::AccessibilitySelected(on) => a.selected = on,
            Prop::AccessibilityRequired(on) => a.required = on,
            Prop::Enabled(on) => a.themed.enabled = on,
            Prop::Checked(on) => a.themed.checked = on,
            Prop::Value(v) => a.themed.value = Some(v),
            Prop::Range { min, max } => a.themed.range = Some((min, max)),
            Prop::AccessibilityRange(range) => {
                was = Some(std::mem::replace(&mut a.themed.adjustable, range));
            }
            Prop::Items(items) => {
                options = a.themed.items != items;
                a.themed.items = items;
            }
            Prop::Selected(index) => a.themed.selected = index,
            Prop::Text(text) => a.themed.text = text,
            _ => return,
        }
    }
    refresh(shared, id);
    if options {
        super::uia_choice::options_changed(shared, id);
    }
    if let Some(was) = was {
        super::uia_provider::range_changed(shared, id, was.as_deref());
    }
    if selection {
        super::uia_choice::selection_changed(shared, id);
    }
}

/// The MSAA state bits (`STATE_SYSTEM_*`) a surface's own props give, which
/// its accessible object adds to the live ones of its window: a themed
/// control's disabled and checked state, and `selected`.
pub(super) fn own_state(
    kind: WidgetKind,
    a: &A11yData,
    role: Option<AccessibilityRole>,
    reachable: bool,
) -> u32 {
    const UNAVAILABLE: u32 = 0x1;
    const SELECTED: u32 = 0x2;
    const FOCUSABLE: u32 = 0x10_0000;
    const CHECKED: u32 = 0x10;
    const SELECTABLE: u32 = 0x20_0000;
    let mut state = 0;
    if kind == WidgetKind::Surface {
        if !a.themed.enabled {
            state |= UNAVAILABLE;
        }
        // Disabled and reachable: a calendar's day the arrows reach.
        if (a.themed.enabled || reachable) && role.is_some_and(|r| r.is_interactive()) {
            state |= FOCUSABLE;
        }
        if a.themed.checked
            && matches!(
                role,
                Some(AccessibilityRole::Checkbox | AccessibilityRole::Switch)
            )
        {
            state |= CHECKED;
        }
    }
    if a.selected {
        state |= SELECTED | SELECTABLE;
        // Which of a radio group's options is chosen is their checked
        // state, as a native radio button has it.
        if kind == WidgetKind::Surface && role == Some(AccessibilityRole::RadioButton) {
            state |= CHECKED;
        }
    }
    state
}

/// The accessible value a themed control's surface reports: its number,
/// or its words (`AccessibilityRange`), for a slider, progress indicator or
/// spin button, its selected item's text for a pop-up button or radio group,
/// its text for a group (a date picker's date in words).
fn annotated_value(a: &A11yData, role: Option<AccessibilityRole>) -> Option<String> {
    match role? {
        AccessibilityRole::Slider
        | AccessibilityRole::ProgressIndicator
        | AccessibilityRole::SpinButton => a
            .themed
            .words()
            .map(str::to_owned)
            .or_else(|| a.themed.current().map(|v| v.to_string())),
        AccessibilityRole::PopUpButton | AccessibilityRole::RadioGroup => Some(
            a.themed
                .items
                .get(a.themed.selected)
                .cloned()
                .unwrap_or_default(),
        ),
        AccessibilityRole::Group | AccessibilityRole::ColorWell => {
            Some(a.themed.text.clone()).filter(|t| !t.is_empty())
        }
        _ => None,
    }
}

/// Apply one accessibility prop to widget `id`.
pub(super) fn apply(shared: &Rc<Shared>, id: WidgetId, prop: Prop) {
    let prop_kind = if matches!(prop, Prop::AccessibilityHidden(_)) {
        PropKind::Hidden
    } else {
        PropKind::Other
    };
    {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.widgets.get_mut(&id.0) else {
            return;
        };
        let a = &mut w.a11y;
        match prop {
            Prop::AccessibilityLabel(s) => a.label = s,
            Prop::AccessibilityHelp(s) => a.help = s,
            Prop::AccessibilityIdentifier(s) => a.identifier = s,
            Prop::AccessibilityHidden(h) => a.hidden = h,
            // Other kinds keep their implicit role (contract).
            Prop::AccessibilityRole(r) => {
                if matches!(w.kind, WidgetKind::Surface | WidgetKind::Image) {
                    a.role = Some(r);
                }
            }
            _ => return,
        }
    }
    refresh(shared, id);
    if matches!(prop_kind, PropKind::Hidden) {
        // Hiding a container hides its whole subtree (and showing it shows
        // it again): every descendant re-reads its inherited state.
        let descendants: Vec<WidgetId> = {
            let st = shared.state.borrow();
            st.widgets
                .iter()
                .filter(|(_, w)| ancestors(&st, w.parent).any(|a| a == id))
                .map(|(k, _)| WidgetId(*k))
                .collect()
        };
        for d in descendants {
            refresh(shared, d);
        }
    }
}

#[derive(Clone, Copy)]
enum PropKind {
    Hidden,
    Other,
}

/// The container widgets (Surface and Scroll contents) above `parent`,
/// nearest first.
fn ancestors<'a>(st: &'a State, parent: NativeParent) -> impl Iterator<Item = WidgetId> + 'a {
    let mut next = parent;
    std::iter::from_fn(move || match next {
        NativeParent::SurfaceContent(p) | NativeParent::ScrollContent(p) => {
            next = st
                .widgets
                .get(&p.0)
                .map_or(NativeParent::Window(WindowId(0)), |w| w.parent);
            Some(p)
        }
        _ => None,
    })
}

/// Whether an enclosing container is hidden from assistive technology.
fn inherited_hidden(st: &State, parent: NativeParent) -> bool {
    ancestors(st, parent).any(|a| st.widgets.get(&a.0).is_some_and(|w| w.a11y.hidden))
}

/// Whether widget `id` is hidden from accessibility, by its own prop or a
/// hidden ancestor.
pub(super) fn effectively_hidden(st: &State, id: WidgetId) -> bool {
    st.widgets
        .get(&id.0)
        .is_some_and(|w| w.a11y.hidden || inherited_hidden(st, w.parent))
}

/// The role to annotate, if the widget's own provider would report the
/// wrong one.
fn annotated_role(kind: WidgetKind, a: &A11yData, clickable: bool) -> Option<AccessibilityRole> {
    match kind {
        WidgetKind::Surface => Some(a.role.unwrap_or(if clickable {
            AccessibilityRole::Button
        } else {
            AccessibilityRole::Group
        })),
        WidgetKind::Image => Some(a.role.unwrap_or(AccessibilityRole::Image)),
        // A labelled shape is an image; an unlabelled one is hidden.
        WidgetKind::Shape => Some(AccessibilityRole::Image),
        WidgetKind::Divider => Some(AccessibilityRole::Separator),
        WidgetKind::RadioGroup => Some(AccessibilityRole::RadioGroup),
        WidgetKind::Scroll => Some(AccessibilityRole::ScrollArea),
        WidgetKind::NumberInput => Some(AccessibilityRole::SpinButton),
        WidgetKind::WebView => Some(AccessibilityRole::WebArea),
        WidgetKind::LogView => Some(AccessibilityRole::Log),
        _ => None,
    }
}

/// A presentational surface: an explicit `Group` role, no name, help or
/// identifier, and no behaviour (themed chrome around a native editor).
/// The headless reference lists its content in its place (contract), so
/// UI Automation leaves it out of the control and content views and its
/// children appear one level up.
pub(super) fn is_presentational(w: &super::state::WidgetData) -> bool {
    w.kind == WidgetKind::Surface
        && w.a11y.role == Some(AccessibilityRole::Group)
        && w.a11y.label.is_empty()
        && w.a11y.help.is_empty()
        && w.a11y.identifier.is_empty()
        && w.a11y.themed.text.is_empty()
        && !w.clickable
        && !w.focusable
        && w.pointer_mask.is_empty()
}

/// Re-annotate widget `id` from its stored props (also after `Clickable`,
/// `Focusable` or `PointerEvents` changes, which decide a surface's
/// implicit role and whether it is presentational).
pub(super) fn refresh(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, kind, a, clickable, updown, hidden, presentational) = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        (
            w.hwnd,
            w.kind,
            w.a11y.clone(),
            w.clickable,
            w.number.as_ref().map(|n| n.updown),
            w.a11y.hidden
                || inherited_hidden(&st, w.parent)
                // An unlabelled shape is decoration (contract).
                || (w.kind == WidgetKind::Shape && w.a11y.label.is_empty()),
            is_presentational(w),
        )
    };
    let defaults = A11yData::default();
    let role = annotated_role(kind, &a, clickable);
    // The MSAA proxy treats '&' in a static's text as a mnemonic prefix
    // and drops it from the name, though the label (SS_NOPREFIX) shows it:
    // such a label is named with its text explicitly.
    let label_text = (kind == WidgetKind::Label && a.label.is_empty())
        .then(|| super::widgets::get_window_text(hwnd))
        .filter(|t| t.contains('&'));
    if a == defaults && !hidden && role.is_none() && names_itself(kind) && label_text.is_none() {
        // Nothing to override: drop every annotation an earlier state set
        // (a name for an earlier text, hidden, help, identifier).
        forget(shared, hwnd);
        set_internal_children_hidden(shared, hwnd, false);
        return;
    }
    let Some(services) = services(shared) else {
        return;
    };
    let name = if !a.label.is_empty() {
        Some(a.label.as_str())
    } else if let Some(text) = label_text.as_deref() {
        Some(text)
    } else if names_itself(kind) || content_names(kind, &a, clickable) {
        None
    } else {
        Some("")
    };
    set_str(&services, hwnd, PROPID_ACC_NAME, name);
    // Always annotated: without help, an edit would report its cue banner
    // as its help text.
    set_str(&services, hwnd, PROPID_ACC_HELP, Some(&a.help));
    set_str(
        &services,
        hwnd,
        AutomationId_Property_GUID,
        non_empty(&a.identifier),
    );
    match role {
        Some(role) => set(
            &services,
            hwnd,
            PROPID_ACC_ROLE,
            VARIANT::from(msaa_role(role)),
        ),
        None => clear(&services, hwnd, PROPID_ACC_ROLE),
    }
    for prop in [
        IsControlElement_Property_GUID,
        IsContentElement_Property_GUID,
    ] {
        // A presentational surface is no element of its own (its content
        // is, one level up); hidden, nothing inside it is either.
        if hidden || presentational {
            set(&services, hwnd, prop, VARIANT::from(false));
        } else {
            clear(&services, hwnd, prop);
        }
        if let Some(updown) = updown.filter(|u| !u.0.is_null()) {
            set(&services, updown, prop, VARIANT::from(false));
        }
    }
    set_internal_children_hidden(shared, hwnd, hidden);
    // States. A surface's come from its own accessible object, which reads
    // them live (`surface_acc.rs`): an annotation would replace them all,
    // the focus included. `selected` on a native control has no other way,
    // so what is annotated is a server that reads the live state when asked
    // (`selected_state.rs`). The value is the accessible value (the Value
    // and LegacyIAccessible patterns), `required` UIA's IsRequiredForForm.
    super::selected_state::annotate(shared, hwnd, a.selected && kind != WidgetKind::Surface);
    set_str(
        &services,
        hwnd,
        PROPID_ACC_VALUE,
        annotated_value(&a, role).as_deref(),
    );
    if a.required {
        set(
            &services,
            hwnd,
            IsRequiredForForm_Property_GUID,
            VARIANT::from(true),
        );
    } else {
        clear(&services, hwnd, IsRequiredForForm_Property_GUID);
    }
    // UIA has no heading control type: a heading is a Text element whose
    // localized control type says so (as a Switch is a check box), with a
    // HeadingLevel from its provider (`uia_provider.rs`).
    // A themed Switch is a surface with the Switch role: the same.
    let localized = if kind == WidgetKind::Switch || role == Some(AccessibilityRole::Switch) {
        Some(SWITCH_CONTROL_TYPE)
    } else if role == Some(AccessibilityRole::Heading) {
        Some(HEADING_CONTROL_TYPE)
    } else if role == Some(AccessibilityRole::Log) {
        // UIA has no log control type: an edit that says it is a log.
        Some(LOG_CONTROL_TYPE)
    } else if role == Some(AccessibilityRole::Status) {
        Some(STATUS_CONTROL_TYPE)
    } else {
        None
    };
    set_str(
        &services,
        hwnd,
        LocalizedControlType_Property_GUID,
        localized,
    );
    if role == Some(AccessibilityRole::Status) {
        set(
            &services,
            hwnd,
            LiveSetting_Property_GUID,
            VARIANT::from(Polite.0),
        );
    } else {
        clear(&services, hwnd, LiveSetting_Property_GUID);
    }
}

/// Hide (or stop hiding) the child windows of `hwnd` that are not widgets
/// themselves: the inner parts of a composite control (a radio group's
/// rows), which UIA's control view would otherwise promote when their
/// widget is hidden.
fn set_internal_children_hidden(shared: &Rc<Shared>, hwnd: HWND, hidden: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindow, GW_CHILD, GW_HWNDNEXT};
    let Some(services) = shared.acc_props.borrow().clone() else {
        return;
    };
    // SAFETY: plain window-manager queries on live windows of this thread.
    let mut child = unsafe { GetWindow(hwnd, GW_CHILD) }.unwrap_or_default();
    while !child.0.is_null() {
        let is_widget = shared
            .state
            .borrow()
            .widget_ids
            .contains_key(&super::util::key(child));
        if !is_widget {
            for prop in [
                IsControlElement_Property_GUID,
                IsContentElement_Property_GUID,
            ] {
                if hidden {
                    set(&services, child, prop, VARIANT::from(false));
                } else {
                    clear(&services, child, prop);
                }
            }
        }
        // SAFETY: as above.
        child = unsafe { GetWindow(child, GW_HWNDNEXT) }.unwrap_or_default();
    }
}

/// The localized control type a `Heading` reports (see `refresh`).
pub(super) const HEADING_CONTROL_TYPE: &str = "heading";
/// The localized control type of a log view's edit.
pub(super) const LOG_CONTROL_TYPE: &str = "log";
/// The localized control type of a `Status` (see the module docs).
pub(super) const STATUS_CONTROL_TYPE: &str = "status";

/// The localized control type a `Switch` reports (see the module docs).
pub(super) const SWITCH_CONTROL_TYPE: &str = "toggle switch";

/// Whether a widget of `kind` has a visible name its provider reports
/// (its own text), per the contract.
fn names_itself(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::Label | WidgetKind::Button | WidgetKind::Checkbox
    )
}

/// Whether a widget is called by the text inside it: a clickable surface
/// the app has not named (`surface_acc.rs` answers with that text), as a
/// button or another control that is one thing to press. Not a group or a
/// composite control that takes a click for its parts (a date picker): its
/// text is theirs.
pub(super) fn content_names(kind: WidgetKind, a: &A11yData, clickable: bool) -> bool {
    use AccessibilityRole as R;
    kind == WidgetKind::Surface
        && clickable
        && a.label.is_empty()
        && matches!(
            a.role,
            None | Some(
                R::Button
                    | R::Link
                    | R::Checkbox
                    | R::Switch
                    | R::RadioButton
                    | R::Cell
                    | R::ListItem
            )
        )
}

/// Give a window that is not a widget (the command bar's search field) an
/// accessible name.
pub(super) fn name_window(shared: &Shared, hwnd: HWND, name: &str) {
    if let Some(services) = services(shared) {
        set_str(&services, hwnd, PROPID_ACC_NAME, non_empty(name));
    }
}

fn non_empty(s: &str) -> Option<&str> {
    (!s.is_empty()).then_some(s)
}

fn set_str(services: &IAccPropServices, hwnd: HWND, prop: GUID, value: Option<&str>) {
    match value {
        Some(value) => {
            let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
            // SAFETY: hwnd is a live window of this thread; the string
            // outlives the call (the service copies it).
            unsafe {
                let _ = services.SetHwndPropStr(
                    hwnd,
                    OBJID_CLIENT.0 as u32,
                    CHILDID_SELF,
                    prop,
                    PCWSTR(wide.as_ptr()),
                );
            }
        }
        None => clear(services, hwnd, prop),
    }
}

/// Keep `hwnd`, a window that only draws, out of UI Automation's control and
/// content views.
pub(super) fn hide(shared: &Shared, hwnd: HWND) {
    let Some(services) = services(shared) else {
        return;
    };
    for prop in [
        IsControlElement_Property_GUID,
        IsContentElement_Property_GUID,
    ] {
        set(&services, hwnd, prop, VARIANT::from(false));
    }
}

fn set(services: &IAccPropServices, hwnd: HWND, prop: GUID, value: VARIANT) {
    // SAFETY: hwnd is a live window of this thread; the variant outlives
    // the call.
    unsafe {
        let _ = services.SetHwndProp(hwnd, OBJID_CLIENT.0 as u32, CHILDID_SELF, prop, &value);
    }
}

fn clear(services: &IAccPropServices, hwnd: HWND, prop: GUID) {
    // SAFETY: hwnd is a live window of this thread.
    unsafe {
        let _ = services.ClearHwndProps(hwnd, OBJID_CLIENT.0 as u32, CHILDID_SELF, &[prop]);
    }
}

/// Have `server` asked for `prop` of `hwnd`, if the service can be had.
pub(super) fn serve_property(shared: &Shared, hwnd: HWND, prop: GUID, server: &IAccPropServer) {
    if let Some(services) = services(shared) {
        let object = OBJID_CLIENT.0 as u32;
        // SAFETY: hwnd is a live window of this thread; the service holds a
        // reference of its own to the server.
        unsafe {
            let _ =
                services.SetHwndPropServer(hwnd, object, CHILDID_SELF, &[prop], server, ANNO_THIS);
        }
    }
}

/// Drop annotation `prop` of `hwnd`.
pub(super) fn clear_property(shared: &Shared, hwnd: HWND, prop: GUID) {
    if let Some(services) = shared.acc_props.borrow().as_ref() {
        clear(services, hwnd, prop);
    }
}

/// Drop every annotation of a widget's window before it is destroyed.
pub(super) fn forget(shared: &Rc<Shared>, hwnd: HWND) {
    let Some(services) = shared.acc_props.borrow().clone() else {
        return;
    };
    // SAFETY: hwnd is still live (called before DestroyWindow).
    unsafe {
        let _ = services.ClearHwndProps(
            hwnd,
            OBJID_CLIENT.0 as u32,
            CHILDID_SELF,
            &[
                PROPID_ACC_NAME,
                PROPID_ACC_HELP,
                PROPID_ACC_ROLE,
                AutomationId_Property_GUID,
                IsControlElement_Property_GUID,
                IsContentElement_Property_GUID,
                LocalizedControlType_Property_GUID,
                PROPID_ACC_STATE,
                PROPID_ACC_VALUE,
                IsRequiredForForm_Property_GUID,
                LiveSetting_Property_GUID,
            ],
        );
    }
}
