//! A UI Automation dump of a session's windows, in the form of
//! `HeadlessUi::a11y_tree` (`Win32TestDriver::a11y_tree`).
//!
//! The tree is walked with UI Automation's **control view** walker from
//! each top-level window, so what is left out (hidden windows,
//! `AccessibilityHidden` elements, a number input's up-down) and the
//! sibling order are UI Automation's. Elements that are not widgets (the
//! title bar, scroll bars, a combo box's list, radio rows) are skipped
//! with their content. Each line is read from UI Automation:
//!
//! * the role from the control type, with the platform's own tie-breakers
//!   where several roles share one: an `Edit` is a secure text field when
//!   `IsPassword`, a text area when its window is `ES_MULTILINE`; a
//!   check box is a switch when its localized control type says so; a
//!   group holding radio buttons is a radio group;
//! * the name, automation id and help text from those properties;
//! * a text input's or select's value from the Value pattern, a check
//!   box's state from the Toggle pattern, a radio group's selection from
//!   its rows' SelectionItem pattern, `disabled` from `IsEnabled`, and
//!   `focused` on the one widget that owns the focus window (a control
//!   inside a widget's window counts as that widget);
//! * what UI Automation does not expose in a comparable form is read from
//!   the control: a secure input's length (`WM_GETTEXTLENGTH`), a
//!   placeholder (`EM_GETCUEBANNER`), slider, progress and number values in
//!   protocol units (the driver's snapshot readback), an indeterminate
//!   progress bar (`PBS_MARQUEE`) and a surface's tab stop (`WS_TABSTOP`).

use std::fmt::Write as _;

use aluminium_core::protocol::{AccessibilityRole, WidgetId, WidgetKind};

use super::a11y::{HEADING_CONTROL_TYPE, SWITCH_CONTROL_TYPE};
use super::util::{key, ComGuard};
use super::widget_focus::focus_owner;
use super::Win32Content;

use windows::Win32::Foundation::{E_INVALIDARG, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationLegacyIAccessiblePattern,
    IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern, IUIAutomationTreeWalker,
    IUIAutomationValuePattern, ToggleState_On, UIA_LegacyIAccessiblePatternId,
    UIA_SelectionItemPatternId, UIA_TogglePatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::Controls::EM_GETCUEBANNER;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongW, GetWindowTextLengthW, SendMessageW, GWL_STYLE, WS_TABSTOP,
};

/// UIA control type ids (UIAutomationClient.h).
mod control_type {
    pub const BUTTON: i32 = 50000;
    pub const CHECK_BOX: i32 = 50002;
    pub const COMBO_BOX: i32 = 50003;
    pub const EDIT: i32 = 50004;
    pub const HYPERLINK: i32 = 50005;
    pub const IMAGE: i32 = 50006;
    pub const LIST_ITEM: i32 = 50007;
    pub const LIST: i32 = 50008;
    pub const PROGRESS_BAR: i32 = 50012;
    pub const RADIO_BUTTON: i32 = 50013;
    pub const SLIDER: i32 = 50015;
    pub const SPINNER: i32 = 50016;
    pub const TEXT: i32 = 50020;
    pub const GROUP: i32 = 50026;
    pub const PANE: i32 = 50033;
    pub const SEPARATOR: i32 = 50038;
    pub const THUMB: i32 = 50027;
    pub const DOCUMENT: i32 = 50030;
}

const ES_MULTILINE: i32 = 0x0004;
const PBS_MARQUEE: i32 = 0x0008;

/// Reads a widget's value in protocol units (slider, progress bar, number
/// input), from the native control.
pub(super) type ValueOf<'a> = &'a dyn Fn(WidgetId) -> Option<f64>;

/// Dump every open window of `shared` (see the module docs).
pub(super) fn dump(shared: &Win32Content, value_of: ValueOf<'_>) -> windows::core::Result<String> {
    // Declared first, so dropped after every interface below.
    let _com = ComGuard::init();
    // SAFETY: standard in-process activation of a system COM class.
    let automation: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }?;
    // SAFETY: plain COM call.
    let walker = unsafe { automation.ControlViewWalker() }?;
    let windows: Vec<HWND> = { shared.shell.roots() };
    let dumper = Dumper {
        shared,
        walker,
        value_of,
        content_names: false,
    };
    let mut out = String::new();
    for hwnd in windows {
        // SAFETY: hwnd is a live top-level window of this thread.
        let element = unsafe { automation.ElementFromHandle(hwnd) }?;
        // SAFETY: plain COM property read.
        let title = unsafe { element.CurrentName() }?.to_string();
        let _ = writeln!(out, "window {title:?}");
        dumper.children(&element, 1, &mut out)?;
    }
    Ok(out)
}

/// The line of [`dump`] for widget `id`, with the name it has from the text in
/// it, if that is its name.
pub(super) fn element(
    shared: &Win32Content,
    value_of: ValueOf<'_>,
    id: WidgetId,
) -> windows::core::Result<String> {
    let none = || windows::core::Error::from(E_INVALIDARG);
    let of = |w: &super::state::WidgetData| (w.kind, w.hwnd);
    let widget = shared.state.borrow().widgets.get(&id.0).map(of);
    let (kind, hwnd) = widget.ok_or_else(none)?;
    // Declared first, so dropped after every interface below.
    let _com = ComGuard::init();
    // SAFETY: standard in-process activation of a system COM class, then
    // plain COM calls on it and on a live window of this thread.
    let (walker, element) = unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let element = automation.ElementFromHandle(hwnd)?;
        (automation.ControlViewWalker()?, element)
    };
    let dumper = Dumper {
        shared,
        walker,
        value_of,
        content_names: true,
    };
    let mut out = String::new();
    dumper.line(&element, id, kind, hwnd, 0, &mut out)?;
    Ok(out)
}

/// The title a task dialog shows: the text of its main instruction.
pub(super) fn main_instruction(dialog: HWND) -> Result<String, String> {
    // Declared first, so dropped after every interface below.
    let _com = ComGuard::init();
    let failed = |e: windows::core::Error| e.to_string();
    // SAFETY: standard in-process activation of a system COM class, then
    // plain COM calls on it and on a live window of this process.
    let (walker, root) = unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(failed)?;
        let root = automation.ElementFromHandle(dialog).map_err(failed)?;
        (automation.RawViewWalker().map_err(failed)?, root)
    };
    let mut seen = Vec::new();
    let mut next = vec![root];
    while let Some(element) = next.pop() {
        // SAFETY: plain COM property reads and tree steps; no element where
        // the tree ends.
        unsafe {
            let id = element
                .CurrentAutomationId()
                .unwrap_or_default()
                .to_string();
            let name = element.CurrentName().unwrap_or_default().to_string();
            if id == "MainInstruction" {
                return Ok(name);
            }
            seen.push(format!("{id}={name:?}"));
            let mut child = walker.GetFirstChildElement(&element).ok();
            while let Some(c) = child {
                child = walker.GetNextSiblingElement(&c).ok();
                next.push(c);
            }
        }
    }
    Err(format!("no main instruction among {}", seen.join(", ")))
}

struct Dumper<'a> {
    shared: &'a Win32Content,
    walker: IUIAutomationTreeWalker,
    value_of: ValueOf<'a>,
    /// Whether a name that a widget has from the text in it is written.
    content_names: bool,
}

impl Dumper<'_> {
    /// A themed range surface's `RangeValue` (in the control's own units;
    /// a native trackbar's pattern counts ticks, so it is not read).
    fn themed_range(&self, hwnd: HWND, element: &IUIAutomationElement) -> Option<f64> {
        super::uia_provider::is_range(self.shared, hwnd)
            .then(|| range_value(element))
            .flatten()
    }

    fn children(
        &self,
        parent: &IUIAutomationElement,
        depth: usize,
        out: &mut String,
    ) -> windows::core::Result<()> {
        // SAFETY: plain COM navigation; a missing child is an error/null.
        let mut child = unsafe { self.walker.GetFirstChildElement(parent) }.ok();
        while let Some(element) = child {
            if let Some((id, kind, hwnd)) = self.widget(&element) {
                self.line(&element, id, kind, hwnd, depth, out)?;
                self.children(&element, depth + 1, out)?;
            }
            // SAFETY: as above.
            child = unsafe { self.walker.GetNextSiblingElement(&element) }.ok();
        }
        Ok(())
    }

    /// The widget `element` is the main window of, if any.
    fn widget(&self, element: &IUIAutomationElement) -> Option<(WidgetId, WidgetKind, HWND)> {
        // SAFETY: plain COM property read.
        let hwnd = unsafe { element.CurrentNativeWindowHandle() }.ok()?;
        if hwnd.0.is_null() {
            return None;
        }
        let st = self.shared.state.borrow();
        let id = *st.widget_ids.get(&key(hwnd))?;
        let w = st.widgets.get(&id.0)?;
        // A number input's up-down maps to the widget too; only the EDIT
        // stands for it.
        (w.hwnd == hwnd).then_some((id, w.kind, hwnd))
    }

    fn line(
        &self,
        element: &IUIAutomationElement,
        id: WidgetId,
        kind: WidgetKind,
        hwnd: HWND,
        depth: usize,
        out: &mut String,
    ) -> windows::core::Result<()> {
        // SAFETY (all blocks below): COM property and pattern reads on a
        // live element, and plain queries on its live window.
        let control_type = unsafe { element.CurrentControlType() }?.0;
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) };
        let role = self.role(element, control_type, style)?;
        let _ = write!(out, "{}", "  ".repeat(depth));
        match role {
            Some(role) => {
                let _ = write!(out, "{}", role.name());
            }
            None => {
                let _ = write!(out, "uia-control-type-{control_type}");
            }
        }
        let name = unsafe { element.CurrentName() }?.to_string();
        // The name an unnamed clickable surface has from its text is one
        // the reference tree does not have (as in AppKit's dump).
        let from_content = self
            .shared
            .state
            .borrow()
            .widgets
            .get(&id.0)
            .is_some_and(|w| super::a11y::content_names(w.kind, &w.a11y, w.clickable));
        if !name.is_empty() && (self.content_names || !from_content) {
            let _ = write!(out, " {name:?}");
        }
        let automation_id = unsafe { element.CurrentAutomationId() }?.to_string();
        if !automation_id.is_empty() {
            let _ = write!(out, " id={automation_id:?}");
        }
        let number = |v: f64| (v * 1e9).round() / 1e9;
        match role {
            Some(AccessibilityRole::TextField | AccessibilityRole::TextArea) => {
                let value = value_pattern(element).unwrap_or_default();
                let _ = write!(out, " value={:?}", value.replace("\r\n", "\n"));
            }
            Some(AccessibilityRole::SecureTextField) => {
                let len = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize;
                let _ = write!(out, " value=\"{}\"", "•".repeat(len));
            }
            Some(
                AccessibilityRole::Slider
                | AccessibilityRole::SpinButton
                | AccessibilityRole::Separator,
            ) if role != Some(AccessibilityRole::Separator)
                || super::uia_provider::is_range(self.shared, hwnd) =>
            {
                if let Some(v) = self
                    .themed_range(hwnd, element)
                    .or_else(|| (self.value_of)(id))
                    .or_else(|| legacy_number(element))
                {
                    let _ = write!(out, " value={}", number(v));
                }
                if super::uia_provider::is_range(self.shared, hwnd) {
                    if let Some(words) = value_pattern(element) {
                        let _ = write!(out, " value-text={words:?}");
                    }
                }
            }
            Some(AccessibilityRole::ProgressIndicator) if style & PBS_MARQUEE != 0 => {
                let _ = write!(out, " value=indeterminate");
            }
            Some(AccessibilityRole::ProgressIndicator) => {
                if let Some(v) = self
                    .themed_range(hwnd, element)
                    .or_else(|| (self.value_of)(id))
                    .or_else(|| legacy_number(element))
                {
                    let _ = write!(out, " value={}", number(v));
                } else if kind == WidgetKind::Surface {
                    // A drawn bar that shows no amount has no range.
                    let _ = write!(out, " value=indeterminate");
                }
            }
            Some(AccessibilityRole::Checkbox | AccessibilityRole::Switch) => {
                let on = unsafe {
                    element.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                }
                .and_then(|p| unsafe { p.CurrentToggleState() })
                .is_ok_and(|s| s == ToggleState_On);
                // A themed check box's surface: its annotated state.
                if on || legacy_state(element) & STATE_CHECKED != 0 {
                    let _ = write!(out, " checked");
                }
            }
            Some(AccessibilityRole::PopUpButton) => {
                let value = value_pattern(element)
                    .or_else(|| legacy_value(element))
                    .unwrap_or_default();
                let _ = write!(out, " selected={value:?}");
            }
            // The value in words of a date picker's group or a colour well,
            // which UIA has as a button. Another button's is not the app's.
            Some(AccessibilityRole::Group | AccessibilityRole::Button)
                if role == Some(AccessibilityRole::Group) || self.is_color_well(id) =>
            {
                if let Some(value) = legacy_value(element).filter(|v| !v.is_empty()) {
                    let _ = write!(out, " value={value:?}");
                }
            }
            Some(AccessibilityRole::RadioGroup) => {
                // A themed group's options are elements too
                // (`uia_choice.rs`). A surface the app made a group of, with
                // options of its own, reports no choice.
                let own = kind == WidgetKind::Surface && !self.has_items(id);
                let row = (!own).then(|| self.selected_row(element)).flatten();
                let value = row.or_else(|| legacy_value(element)).unwrap_or_default();
                let _ = write!(out, " selected={value:?}");
            }
            _ => {}
        }
        if matches!(kind, WidgetKind::TextInput | WidgetKind::SecureInput) {
            if let Some(placeholder) = cue_banner(hwnd).filter(|p| !p.is_empty()) {
                let _ = write!(out, " placeholder={placeholder:?}");
            }
        }
        let help = unsafe { element.CurrentHelpText() }?.to_string();
        if !help.is_empty() {
            let _ = write!(out, " help={help:?}");
        }
        if !unsafe { element.CurrentIsEnabled() }?.as_bool() {
            let _ = write!(out, " disabled");
        }
        // `AccessibilitySelected` and `AccessibilityRequired` (`a11y.rs`).
        if kind != WidgetKind::RadioGroup && legacy_state(element) & STATE_SELECTED != 0 {
            let _ = write!(out, " selected");
        }
        if unsafe { element.CurrentIsRequiredForForm() }.is_ok_and(|r| r.as_bool()) {
            let _ = write!(out, " required");
        }
        // A surface the app gave an interactive role (a themed control)
        // is focusable as that control is; only a plain surface says so.
        let control_role = self
            .shared
            .state
            .borrow()
            .widgets
            .get(&id.0)
            .and_then(|w| w.a11y.role)
            .is_some_and(|r| r.is_interactive());
        if kind == WidgetKind::Surface && !control_role && style & WS_TABSTOP.0 as i32 != 0 {
            let _ = write!(out, " focusable");
        }
        // Only the widget that owns the focus window (the nearest widget at
        // or above it), as the headless tree marks only the focused
        // widget: a Surface holding a focused input is not focused itself.
        let focused = focus_owner(&self.shared.state.borrow(), unsafe { GetFocus() }) == Some(id);
        if focused {
            let _ = write!(out, " focused");
        }
        out.push('\n');
        Ok(())
    }

    fn role(
        &self,
        element: &IUIAutomationElement,
        ty: i32,
        style: i32,
    ) -> windows::core::Result<Option<AccessibilityRole>> {
        use control_type as ct;
        use AccessibilityRole as R;
        // SAFETY (all blocks below): COM property reads on a live element.
        Ok(Some(match ty {
            ct::TEXT => {
                let localized = unsafe { element.CurrentLocalizedControlType() }?.to_string();
                if localized == HEADING_CONTROL_TYPE {
                    R::Heading
                } else {
                    R::Text
                }
            }
            ct::BUTTON => R::Button,
            ct::CHECK_BOX => {
                let localized = unsafe { element.CurrentLocalizedControlType() }?.to_string();
                if localized == SWITCH_CONTROL_TYPE {
                    R::Switch
                } else {
                    R::Checkbox
                }
            }
            ct::EDIT if unsafe { element.CurrentIsPassword() }?.as_bool() => R::SecureTextField,
            ct::EDIT
                if unsafe { element.CurrentLocalizedControlType() }?
                    == super::a11y::LOG_CONTROL_TYPE =>
            {
                R::Log
            }
            ct::EDIT if style & ES_MULTILINE != 0 => R::TextArea,
            ct::DOCUMENT => R::WebArea,
            ct::EDIT => R::TextField,
            ct::SPINNER => R::SpinButton,
            ct::SLIDER => R::Slider,
            ct::PROGRESS_BAR => R::ProgressIndicator,
            ct::COMBO_BOX => R::PopUpButton,
            ct::IMAGE => R::Image,
            ct::PANE => R::ScrollArea,
            ct::GROUP if self.has_radio_rows(element) => R::RadioGroup,
            ct::GROUP
                if unsafe { element.CurrentLocalizedControlType() }?
                    == super::a11y::STATUS_CONTROL_TYPE =>
            {
                R::Status
            }
            ct::GROUP => R::Group,
            ct::SEPARATOR | ct::THUMB => R::Separator,
            ct::HYPERLINK => R::Link,
            ct::LIST => R::List,
            ct::LIST_ITEM => R::ListItem,
            ct::RADIO_BUTTON => R::RadioButton,
            _ => return Ok(None),
        }))
    }

    fn rows(&self, group: &IUIAutomationElement) -> Vec<IUIAutomationElement> {
        let mut rows = Vec::new();
        // SAFETY: plain COM navigation and property reads.
        let mut child = unsafe { self.walker.GetFirstChildElement(group) }.ok();
        while let Some(element) = child {
            if unsafe { element.CurrentControlType() }
                .is_ok_and(|t| t.0 == control_type::RADIO_BUTTON)
            {
                rows.push(element.clone());
            }
            child = unsafe { self.walker.GetNextSiblingElement(&element) }.ok();
        }
        rows
    }

    fn is_color_well(&self, id: WidgetId) -> bool {
        let st = self.shared.state.borrow();
        let w = st.widgets.get(&id.0);
        w.is_some_and(|w| w.a11y.role == Some(AccessibilityRole::ColorWell))
    }

    /// Whether widget `id` was given its options (`Prop::Items`).
    fn has_items(&self, id: WidgetId) -> bool {
        let st = self.shared.state.borrow();
        let w = st.widgets.get(&id.0);
        w.is_some_and(|w| !w.a11y.themed.items.is_empty())
    }

    fn has_radio_rows(&self, group: &IUIAutomationElement) -> bool {
        !self.rows(group).is_empty()
    }

    fn selected_row(&self, group: &IUIAutomationElement) -> Option<String> {
        self.rows(group).into_iter().find_map(|row| {
            // SAFETY: COM pattern and property reads on a live element.
            let selected = unsafe {
                row.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                    UIA_SelectionItemPatternId,
                )
            }
            .and_then(|p| unsafe { p.CurrentIsSelected() })
            .is_ok_and(|b| b.as_bool());
            selected
                .then(|| unsafe { row.CurrentName() }.ok().map(|n| n.to_string()))
                .flatten()
        })
    }
}

/// `STATE_SYSTEM_CHECKED` and `STATE_SYSTEM_SELECTED` (oleacc.h).
const STATE_CHECKED: u32 = 0x10;
const STATE_SELECTED: u32 = 0x2;

/// The element's MSAA state through the LegacyIAccessible pattern (0 when
/// it has none): annotated states included.
fn legacy_state(element: &IUIAutomationElement) -> u32 {
    // SAFETY: COM pattern reads on a live element.
    unsafe {
        element
            .GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
                UIA_LegacyIAccessiblePatternId,
            )
            .and_then(|p| p.CurrentState())
            .unwrap_or(0)
    }
}

/// The element's MSAA value through the LegacyIAccessible pattern (a
/// themed control's annotated value), if it is not empty.
fn legacy_value(element: &IUIAutomationElement) -> Option<String> {
    // SAFETY: COM pattern reads on a live element.
    unsafe {
        let pattern: IUIAutomationLegacyIAccessiblePattern = element
            .GetCurrentPatternAs(UIA_LegacyIAccessiblePatternId)
            .ok()?;
        let value = pattern.CurrentValue().ok()?.to_string();
        (!value.is_empty()).then_some(value)
    }
}

/// The `RangeValue` pattern's current value, if the element has it.
fn range_value(element: &IUIAutomationElement) -> Option<f64> {
    // SAFETY: COM pattern reads on a live element.
    unsafe {
        element
            .GetCurrentPatternAs::<windows::Win32::UI::Accessibility::IUIAutomationRangeValuePattern>(
                windows::Win32::UI::Accessibility::UIA_RangeValuePatternId,
            )
            .and_then(|p| p.CurrentValue())
            .ok()
    }
}

fn legacy_number(element: &IUIAutomationElement) -> Option<f64> {
    legacy_value(element)?.parse().ok()
}

fn value_pattern(element: &IUIAutomationElement) -> Option<String> {
    // SAFETY: COM pattern and property reads on a live element.
    unsafe {
        let pattern: IUIAutomationValuePattern =
            element.GetCurrentPatternAs(UIA_ValuePatternId).ok()?;
        pattern.CurrentValue().ok().map(|v| v.to_string())
    }
}

fn cue_banner(edit: HWND) -> Option<String> {
    let mut buf = [0u16; 256];
    // SAFETY: the buffer outlives the call; its length is passed.
    let ok = unsafe {
        SendMessageW(
            edit,
            EM_GETCUEBANNER,
            Some(WPARAM(buf.as_mut_ptr() as usize)),
            Some(LPARAM(buf.len() as isize)),
        )
    };
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    (ok.0 != 0).then(|| String::from_utf16_lossy(&buf[..len]))
}
