//! The tree that assistive technology gets, in the form of the headless
//! reference's (`HeadlessUi::a11y_tree`).
//!
//! It is read from the automation peers that other programs are given, in this
//! process. What is in a control of XAML's (the button of a number field, the
//! rows of a list) is no widget, and is left out.

use std::fmt::Write as _;

use aluminium_core::protocol::{AccessibilityRole as Role, NativeParent, WidgetKind};
use windows_core::Interface;

use super::act::{pattern, peer};
use super::read::unboxed;
use super::{said, WinUiTestDriver};
use crate::bindings::{
    AccessibilityView, AutomationControlType, AutomationProperties, DependencyObject,
    IAutomationPeerOverrides, IItemsControl, IPasswordBox, IProgressBar, IRadioButtons,
    IRangeValueProvider, ISelectionItemProvider, ISelectionProvider, ISelector, ITextBox,
    IToggleProvider, IUIElement, IValueProvider, PatternInterface, ToggleState,
};
use crate::content::widgets::Widget;
use crate::xaml::Result;

impl WinUiTestDriver {
    /// Every open window with what is in it, a line each.
    pub fn a11y_tree(&self) -> std::result::Result<String, String> {
        let mut out = String::new();
        for window in self.shell.windows() {
            let Some(shown) = self.shell.window_snapshot(window).filter(|w| w.open) else {
                continue;
            };
            let _ = writeln!(out, "window {:?}", shown.title);
            self.lines(NativeParent::Window(window), 1, &mut out)
                .map_err(said)?;
        }
        Ok(out)
    }

    fn lines(&self, parent: NativeParent, depth: usize, out: &mut String) -> Result<()> {
        for id in self.inside(parent)? {
            let Some(widget) = self.content.widget(id) else {
                continue;
            };
            let object = widget.element.cast::<DependencyObject>()?;
            let view = AutomationProperties::GetAccessibilityView(&object)?;
            if widget.hidden.get() || view == AccessibilityView::Raw {
                continue;
            }
            let peer = peer(&widget.element)?;
            // Not an element itself: what is in it is there in its place.
            let depth = match peer.IsControlElementCore()? {
                true => {
                    let _ = write!(out, "{}", "  ".repeat(depth));
                    self.line(&widget, &peer, out)?;
                    depth + 1
                }
                false => depth,
            };
            for inside in self.content_of(id) {
                self.lines(inside, depth, out)?;
            }
        }
        Ok(())
    }

    fn line(
        &self,
        widget: &Widget,
        peer: &IAutomationPeerOverrides,
        out: &mut String,
    ) -> Result<()> {
        let role = role(widget, peer)?;
        match role {
            Some(role) => out.push_str(role.name()),
            None => {
                let _ = write!(out, "xaml-{}", peer.GetAutomationControlTypeCore()?.0);
            }
        }
        let name = match widget.kind {
            // The one it has from the text in it is not the app's.
            WidgetKind::Surface => {
                AutomationProperties::GetName(&widget.element.cast::<DependencyObject>()?)?
            }
            _ => peer.GetNameCore()?,
        };
        if !name.is_empty() {
            let _ = write!(out, " {name:?}");
        }
        let id = peer.GetAutomationIdCore()?;
        if !id.is_empty() {
            let _ = write!(out, " id={id:?}");
        }
        value(widget, peer, role, out)?;
        let placeholder = match widget.kind {
            WidgetKind::TextInput => widget.element.cast::<ITextBox>()?.PlaceholderText()?,
            WidgetKind::SecureInput => widget.element.cast::<IPasswordBox>()?.PlaceholderText()?,
            _ => String::new(),
        };
        if !placeholder.is_empty() {
            let _ = write!(out, " placeholder={placeholder:?}");
        }
        let help = peer.GetHelpTextCore()?;
        if !help.is_empty() {
            let _ = write!(out, " help={help:?}");
        }
        if !peer.IsEnabledCore()? {
            out.push_str(" disabled");
        }
        let item = pattern::<ISelectionItemProvider>(peer, PatternInterface::SelectionItem);
        if item.is_some_and(|item| item.IsSelected() == Ok(true)) {
            out.push_str(" selected");
        }
        if peer.IsRequiredForFormCore()? {
            out.push_str(" required");
        }
        // One with a control's role can have the focus as that control can.
        let is_control = widget.a11y_role.get().is_some_and(Role::is_interactive);
        if widget.kind == WidgetKind::Surface
            && !is_control
            && widget.element.cast::<IUIElement>()?.IsTabStop()?
        {
            out.push_str(" focusable");
        }
        if self.focused() == Some(widget.id) {
            out.push_str(" focused");
        }
        out.push('\n');
        Ok(())
    }
}

/// The value or the state that belongs to `role`.
fn value(
    widget: &Widget,
    peer: &IAutomationPeerOverrides,
    role: Option<Role>,
    out: &mut String,
) -> Result<()> {
    let text = || {
        let value = pattern::<IValueProvider>(peer, PatternInterface::Value);
        value.and_then(|value| value.Value().ok())
    };
    let number = || {
        let range = pattern::<IRangeValueProvider>(peer, PatternInterface::RangeValue);
        let value = range.and_then(|range| range.Value().ok());
        value.map(|value| (value * 1e9).round() / 1e9)
    };
    match role {
        Some(Role::TextField | Role::TextArea) => {
            let text = text().unwrap_or_default();
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            let _ = write!(out, " value={text:?}");
        }
        // No other program is told what it is.
        Some(Role::SecureTextField) => {
            let password = match widget.element.cast::<IPasswordBox>() {
                Ok(field) => field.Password()?,
                Err(_) => String::new(),
            };
            let _ = write!(out, " value=\"{}\"", "•".repeat(password.chars().count()));
        }
        Some(Role::ProgressIndicator)
            if (widget.element.cast::<IProgressBar>())
                .is_ok_and(|bar| bar.IsIndeterminate() == Ok(true)) =>
        {
            out.push_str(" value=indeterminate");
        }
        Some(Role::Slider | Role::SpinButton | Role::ProgressIndicator | Role::Separator) => {
            if let Some(number) = number() {
                let _ = write!(out, " value={number}");
            }
            let words = text().filter(|_| widget.kind == WidgetKind::Surface);
            if let Some(words) = words.filter(|words| !words.is_empty()) {
                let _ = write!(out, " value-text={words:?}");
            }
        }
        Some(Role::Checkbox | Role::Switch) => {
            let toggle = pattern::<IToggleProvider>(peer, PatternInterface::Toggle);
            if toggle.is_some_and(|toggle| toggle.ToggleState() == Ok(ToggleState::On)) {
                out.push_str(" checked");
            }
        }
        Some(Role::PopUpButton) => {
            let chosen = match widget.element.cast::<ISelector>() {
                Ok(list) => match u32::try_from(list.SelectedIndex()?) {
                    Ok(at) => {
                        let rows = widget.element.cast::<IItemsControl>()?.Items()?;
                        unboxed(rows.GetAt(at)?)?
                    }
                    Err(_) => String::new(),
                },
                Err(_) => text().unwrap_or_default(),
            };
            let _ = write!(out, " selected={chosen:?}");
        }
        Some(Role::RadioGroup) => {
            let chosen = match widget.element.cast::<IRadioButtons>() {
                Ok(group) => chosen_row(&group)?,
                // The options of a drawn group are parts of it. A group that the app
                // made has none: its options are in the tree themselves.
                Err(_) => chosen_part(peer)?,
            };
            let _ = write!(out, " selected={:?}", chosen.unwrap_or_default());
        }
        Some(Role::Group | Role::Button) if widget.kind == WidgetKind::Surface => {
            if let Some(words) = text().filter(|words| !words.is_empty()) {
                let _ = write!(out, " value={words:?}");
            }
        }
        _ => {}
    }
    Ok(())
}

/// The name of the option that says it is chosen.
fn chosen_row(group: &IRadioButtons) -> Result<Option<String>> {
    for n in 0..group.Items()?.Size()? {
        let row = peer(&group.ContainerFromIndex(n as i32)?)?;
        let item = pattern::<ISelectionItemProvider>(&row, PatternInterface::SelectionItem);
        if item.is_some_and(|item| item.IsSelected() == Ok(true)) {
            return row.GetNameCore().map(Some);
        }
    }
    Ok(None)
}

/// The name of the option chosen among the parts of a group that has a choice.
fn chosen_part(group: &IAutomationPeerOverrides) -> Result<Option<String>> {
    if pattern::<ISelectionProvider>(group, PatternInterface::Selection).is_none() {
        return Ok(None);
    }
    for part in &group.GetChildrenCore()? {
        let part = part.cast::<IAutomationPeerOverrides>()?;
        let item = pattern::<ISelectionItemProvider>(&part, PatternInterface::SelectionItem);
        if item.is_some_and(|item| item.IsSelected() == Ok(true)) {
            return part.GetNameCore().map(Some);
        }
    }
    Ok(None)
}

/// UI Automation has no type for a group of radio buttons but by what is in it.
fn has_radio_buttons(group: &IAutomationPeerOverrides) -> bool {
    let first = || {
        let inside = group.GetChildrenCore()?.GetAt(0)?;
        (inside.cast::<IAutomationPeerOverrides>()?).GetAutomationControlTypeCore()
    };
    first() == Ok(AutomationControlType::RadioButton)
}

/// The role by what the peer says of its type, and by the type's name where
/// several roles have one (`xaml::panel`).
fn role(widget: &Widget, peer: &IAutomationPeerOverrides) -> Result<Option<Role>> {
    use AutomationControlType as T;
    let named = |name: &str| -> Result<bool> { Ok(peer.GetLocalizedControlTypeCore()? == name) };
    let toggles = || pattern::<IToggleProvider>(peer, PatternInterface::Toggle).is_some();
    // The peer of an `Image` does not know what the app has it be: UI Automation
    // goes by this property then, whose default is the type of a button.
    let other = widget.kind == WidgetKind::Image && widget.a11y_role.get().is_some();
    let kind = match other {
        true => AutomationProperties::GetAutomationControlType(&widget.element)?,
        false => peer.GetAutomationControlTypeCore()?,
    };
    Ok(Some(match kind {
        T::Text if named("heading")? => Role::Heading,
        T::Text => Role::Text,
        // XAML's switch is a button that can be on.
        T::Button if toggles() => Role::Switch,
        T::Button => Role::Button,
        T::CheckBox if named("toggle switch")? => Role::Switch,
        T::CheckBox => Role::Checkbox,
        T::Edit if peer.IsPasswordCore()? => Role::SecureTextField,
        T::Edit if named("log")? => Role::Log,
        T::Edit => {
            let field = widget.element.cast::<ITextBox>();
            match field.is_ok_and(|field| field.AcceptsReturn() == Ok(true)) {
                true => Role::TextArea,
                false => Role::TextField,
            }
        }
        T::Document if named("terminal")? => Role::Terminal,
        T::Document => Role::WebArea,
        T::Spinner => Role::SpinButton,
        T::Slider => Role::Slider,
        T::ProgressBar => Role::ProgressIndicator,
        T::ComboBox => Role::PopUpButton,
        T::Image => Role::Image,
        T::Pane => Role::ScrollArea,
        T::Group if widget.element.cast::<IRadioButtons>().is_ok() => Role::RadioGroup,
        T::Group if has_radio_buttons(peer) => Role::RadioGroup,
        T::Group if named("status")? => Role::Status,
        T::Group => Role::Group,
        T::Separator | T::Thumb => Role::Separator,
        T::Hyperlink => Role::Link,
        T::DataGrid => Role::Table,
        T::List => Role::List,
        T::ListItem => Role::ListItem,
        T::RadioButton => Role::RadioButton,
        _ => return Ok(None),
    }))
}
