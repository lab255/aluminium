//! Accessibility: the `Accessibility*` props, `Tooltip`, and how each
//! widget appears in the NSAccessibility tree.
//!
//! Every widget is one accessibility element, as the contract's
//! [Accessibility] section requires, with the implicit role of its kind
//! (`WidgetKind::accessibility_role`). Most kinds get that from the AppKit
//! control itself. The rest are set up here:
//!
//! * A **text area** is its text view. The enclosing scroll view is not an
//!   element of its own, so assistive apps see one text area, not a scroll
//!   area holding one.
//! * A **radio group** is its row container, with the radio-group role; its
//!   rows are the radio buttons inside it.
//! * A **number input** is its container, with the incrementor role (the
//!   macOS spin button); the field and stepper stay reachable inside it.
//! * A **divider** has the splitter role, which is how macOS exposes a
//!   separator (WebKit maps `<hr>` to it too).
//! * An **image** and a **surface** are plain views, made elements with the
//!   image and group roles (a clickable surface is a button; see
//!   `surface.rs`), or the role an `AccessibilityRole` prop names.
//!
//! [Accessibility]: https://github.com/eliotlim/aluminium/blob/main/docs/BACKEND_CONTRACT.md#accessibility

use aluminium_core::protocol::{AccessibilityRole, Prop, WidgetKind};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, Message};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityButtonRole, NSAccessibilityCheckBoxRole,
    NSAccessibilityColorWellRole, NSAccessibilityGroupRole, NSAccessibilityImageRole,
    NSAccessibilityIncrementorRole, NSAccessibilityLinkRole, NSAccessibilityListRole,
    NSAccessibilityPopUpButtonRole, NSAccessibilityProgressIndicatorRole,
    NSAccessibilityRadioButtonRole, NSAccessibilityRadioGroupRole, NSAccessibilityRole,
    NSAccessibilityScrollAreaRole, NSAccessibilitySecureTextFieldSubrole,
    NSAccessibilitySliderRole, NSAccessibilitySplitGroupRole, NSAccessibilitySplitterRole,
    NSAccessibilityStaticTextRole, NSAccessibilitySubrole, NSAccessibilitySwitchSubrole,
    NSAccessibilityTextAreaRole, NSAccessibilityTextFieldRole, NSControl, NSView,
};
use objc2_foundation::NSString;

use super::widget::{NativeWidget, WidgetEntry};

/// The subrole this backend gives a `ListItem` surface. NSAccessibility
/// has no list-item role: an item of an `AXList` is a group, and the
/// subrole tells it apart (VoiceOver ignores subroles it does not know).
pub(crate) const LIST_ITEM_SUBROLE: &str = "AXListItem";

/// The subrole of a log view's text area: WebKit's for ARIA `log`.
pub(crate) const LOG_SUBROLE: &str = "AXApplicationLog";

/// The subrole of a `Status`: WebKit's for ARIA `status`, a group
/// (`kAXApplicationStatusSubrole` in HIServices' `AXWebConstants.h`; AppKit
/// has no constant of its own). The backend posts no
/// `AXLiveRegionChanged` for it: the app's `announce` reads the message
/// (`services.rs`), and both would read it twice.
pub(crate) const STATUS_SUBROLE: &str = "AXApplicationStatus";

/// The role of a heading: AppKit's `NSAccessibilityHeadingRole`, which WebKit
/// has long used by this name. The constant itself came with macOS 26, and a
/// program linked to it does not start on an older system.
const HEADING_ROLE: &str = "AXHeading";

/// The NSAccessibility role and subrole for a protocol role.
pub(super) fn ns_role(
    role: AccessibilityRole,
) -> Option<(
    Retained<NSAccessibilityRole>,
    Option<Retained<NSAccessibilitySubrole>>,
)> {
    use objc2::Message;
    // SAFETY: AppKit's role and subrole constants are immutable NSStrings,
    // read on the main thread.
    let (role, subrole): (&NSAccessibilityRole, Option<&NSAccessibilitySubrole>) = unsafe {
        match role {
            AccessibilityRole::Group => (NSAccessibilityGroupRole, None),
            AccessibilityRole::Text => (NSAccessibilityStaticTextRole, None),
            AccessibilityRole::Heading => return Some((NSString::from_str(HEADING_ROLE), None)),
            AccessibilityRole::Button => (NSAccessibilityButtonRole, None),
            AccessibilityRole::Link => (NSAccessibilityLinkRole, None),
            AccessibilityRole::Checkbox => (NSAccessibilityCheckBoxRole, None),
            AccessibilityRole::Switch => (
                NSAccessibilityCheckBoxRole,
                Some(NSAccessibilitySwitchSubrole),
            ),
            AccessibilityRole::RadioGroup => (NSAccessibilityRadioGroupRole, None),
            AccessibilityRole::RadioButton => (NSAccessibilityRadioButtonRole, None),
            AccessibilityRole::Slider => (NSAccessibilitySliderRole, None),
            AccessibilityRole::ProgressIndicator => (NSAccessibilityProgressIndicatorRole, None),
            AccessibilityRole::PopUpButton => (NSAccessibilityPopUpButtonRole, None),
            AccessibilityRole::TextField => (NSAccessibilityTextFieldRole, None),
            AccessibilityRole::SecureTextField => (
                NSAccessibilityTextFieldRole,
                Some(NSAccessibilitySecureTextFieldSubrole),
            ),
            AccessibilityRole::TextArea => (NSAccessibilityTextAreaRole, None),
            AccessibilityRole::SpinButton => (NSAccessibilityIncrementorRole, None),
            AccessibilityRole::Image => (NSAccessibilityImageRole, None),
            AccessibilityRole::ScrollArea => (NSAccessibilityScrollAreaRole, None),
            AccessibilityRole::Separator => (NSAccessibilitySplitterRole, None),
            AccessibilityRole::List => (NSAccessibilityListRole, None),
            AccessibilityRole::SplitGroup => (NSAccessibilitySplitGroupRole, None),
            // A drawn calendar: AppKit's own date picker is no table to
            // VoiceOver either, and a day outside a table is pressed as a
            // button is.
            AccessibilityRole::Calendar => (NSAccessibilityGroupRole, None),
            AccessibilityRole::Cell => (NSAccessibilityButtonRole, None),
            AccessibilityRole::ColorWell => (NSAccessibilityColorWellRole, None),
            AccessibilityRole::ListItem => {
                return Some((
                    NSAccessibilityGroupRole.retain(),
                    Some(NSString::from_str(LIST_ITEM_SUBROLE)),
                ))
            }
            AccessibilityRole::Status => {
                return Some((
                    NSAccessibilityGroupRole.retain(),
                    Some(NSString::from_str(STATUS_SUBROLE)),
                ))
            }
            other => {
                aluminium_core::unhandled!("appkit", "AccessibilityRole", &other);
                return None;
            }
        }
    };
    Some((role.retain(), subrole.map(|s| s.retain())))
}

/// The view that is this widget's accessibility element.
pub(super) fn element(widget: &NativeWidget) -> &NSView {
    match widget {
        NativeWidget::TextArea { text, .. } => text,
        NativeWidget::Label(field) | NativeWidget::TextInput(field) => field,
        NativeWidget::SecureInput(field) => field,
        NativeWidget::Button(button) | NativeWidget::Checkbox(button) => button,
        NativeWidget::Slider(slider) => slider,
        NativeWidget::Scroll { scroll, .. } => scroll,
        NativeWidget::Image(view) => view,
        NativeWidget::ProgressBar(bar) => bar,
        NativeWidget::Select(popup) => popup,
        NativeWidget::Switch(switch) => switch,
        NativeWidget::RadioGroup { container, .. }
        | NativeWidget::NumberInput { container, .. } => container,
        NativeWidget::Divider(separator) => separator,
        NativeWidget::Surface(view) => view,
        NativeWidget::Placeholder(view) => view,
        NativeWidget::Shape(view) => view,
        NativeWidget::WebView(web) => &web.view,
        // A log view is its text view, as a text area is.
        NativeWidget::LogView(log) => &log.text,
        // A cell grid is its view of cells (`cell_grid.rs`).
        NativeWidget::CellGrid(grid) => &grid.view,
        // A table is its `NSTableView` (`table/`, W6-G).
        NativeWidget::Table(table) => &table.view,
        NativeWidget::DatePicker(picker) => picker,
        NativeWidget::ColorWell(well) => well,
        NativeWidget::SplitView(split) => split,
    }
}

/// Every view a tooltip goes on: the outer view, and the inner controls of
/// composites, since AppKit shows the tooltip of the view under the
/// pointer.
fn tooltip_views(widget: &NativeWidget) -> Vec<&NSView> {
    match widget {
        NativeWidget::TextArea { scroll, text } => vec![scroll, text],
        NativeWidget::RadioGroup {
            container, buttons, ..
        } => {
            let mut views: Vec<&NSView> = vec![container];
            views.extend(buttons.iter().map(|b| -> &NSView { b }));
            views
        }
        NativeWidget::NumberInput {
            container,
            field,
            stepper,
            ..
        } => vec![container, field, stepper],
        NativeWidget::LogView(log) => vec![&log.scroll, &log.text],
        NativeWidget::CellGrid(grid) => vec![&grid.scroll, &grid.view],
        NativeWidget::Table(table) => vec![&table.scroll, &table.view],
        other => vec![element(other)],
    }
}

/// Set up a new widget's accessibility element (see the module docs).
pub(super) fn configure(entry: &WidgetEntry) {
    // Views that are not controls report themselves disabled unless told
    // otherwise; the ones that are elements here are enabled (a text area,
    // radio group and number input follow `Enabled`, see
    // `widget::apply_enabled`).
    match &entry.widget {
        NativeWidget::Scroll { .. }
        | NativeWidget::ProgressBar(_)
        | NativeWidget::Divider(_)
        | NativeWidget::Image(_)
        | NativeWidget::Shape(_)
        | NativeWidget::TextArea { .. }
        | NativeWidget::LogView(_)
        | NativeWidget::RadioGroup { .. }
        | NativeWidget::NumberInput { .. } => element(&entry.widget).setAccessibilityEnabled(true),
        _ => {}
    }
    // SAFETY: the role constants are immutable NSStrings.
    match &entry.widget {
        // NSSwitch reports itself as a plain button.
        NativeWidget::Switch(switch) => {
            switch.setAccessibilityRole(Some(unsafe { NSAccessibilityCheckBoxRole }));
            switch.setAccessibilitySubrole(Some(unsafe { NSAccessibilitySwitchSubrole }));
        }
        NativeWidget::TextArea { scroll, .. } => scroll.setAccessibilityElement(false),
        // A read-only text area with the log subrole, as WebKit exposes
        // ARIA's `log` (VoiceOver reads it as text, line by line).
        NativeWidget::LogView(log) => {
            log.scroll.setAccessibilityElement(false);
            log.text
                .setAccessibilitySubrole(Some(&NSString::from_str(LOG_SUBROLE)));
        }
        NativeWidget::RadioGroup { container, .. } => {
            container.setAccessibilityElement(true);
            container.setAccessibilityRole(Some(unsafe { NSAccessibilityRadioGroupRole }));
        }
        NativeWidget::NumberInput { container, .. } => {
            container.setAccessibilityElement(true);
            container.setAccessibilityRole(Some(unsafe { NSAccessibilityIncrementorRole }));
        }
        NativeWidget::Divider(separator) => {
            separator.setAccessibilityElement(true);
            separator.setAccessibilityRole(Some(unsafe { NSAccessibilitySplitterRole }));
        }
        NativeWidget::Image(view) => {
            view.setAccessibilityElement(true);
            view.setAccessibilityRole(Some(unsafe { NSAccessibilityImageRole }));
        }
        _ => {}
    }
}

/// Re-apply what lives on a composite's inner views after they are
/// rebuilt (a radio group's rows, on `Items`).
pub(super) fn refresh_inner(entry: &WidgetEntry) {
    let tooltip = entry.tooltip.as_deref().map(NSString::from_str);
    for view in tooltip_views(&entry.widget) {
        view.setToolTip(tooltip.as_deref());
    }
    if let NativeWidget::RadioGroup { buttons, .. } = &entry.widget {
        // A radio button is exposed through its cell; marking the button
        // view itself an element would add a second, role-less element.
        for button in buttons {
            button.setAccessibilityElement(false);
            if let Some(cell) = button.cell() {
                cell.setAccessibilityElement(!entry.a11y_hidden);
            }
        }
    }
}

/// Put `view` in the accessibility tree or take it out. A control is
/// exposed through its cell, so the cell is the element to switch; marking
/// the control view itself an element would add a second, role-less one.
fn expose(view: &NSView, exposed: bool) {
    match view
        .downcast_ref::<NSControl>()
        .and_then(|control| control.cell())
    {
        Some(cell) => cell.setAccessibilityElement(exposed),
        None => view.setAccessibilityElement(exposed),
    }
}

/// Where an accessibility attribute must be set: the element view, and
/// its cell when it has one. AppKit exposes most controls through their
/// cell (`NSButtonCell`, `NSSliderCell`, `NSTextFieldCell`...), and the
/// control's own setters do not reach it.
fn targets(view: &NSView) -> Vec<Retained<AnyObject>> {
    let mut targets: Vec<Retained<AnyObject>> = vec![view.retain().into()];
    if let Some(control) = view.downcast_ref::<NSControl>() {
        if let Some(cell) = control.cell() {
            targets.push(cell.into());
        }
    }
    targets
}

/// Set an accessibility attribute through the informal NSAccessibility
/// setters every view and cell implements.
trait AxSet {
    fn set_label(&self, value: Option<&NSString>);
    fn set_help(&self, value: Option<&NSString>);
    fn set_identifier(&self, value: Option<&NSString>);
}

impl AxSet for AnyObject {
    fn set_label(&self, value: Option<&NSString>) {
        // SAFETY: an NSAccessibility setter taking a nullable NSString.
        let _: () = unsafe { msg_send![self, setAccessibilityLabel: value] };
    }
    fn set_help(&self, value: Option<&NSString>) {
        // SAFETY: as above.
        let _: () = unsafe { msg_send![self, setAccessibilityHelp: value] };
    }
    fn set_identifier(&self, value: Option<&NSString>) {
        // SAFETY: as above.
        let _: () = unsafe { msg_send![self, setAccessibilityIdentifier: value] };
    }
}

/// Have `view` say `words` for its value. A date picker's own value is its
/// date, which AppKit's role for it asks for; the words describe it.
pub(super) fn set_value_words(view: &NSControl, words: &str) {
    let words = optional(words);
    let is_well = view.downcast_ref::<objc2_app_kit::NSColorWell>().is_some();
    for target in targets(view) {
        let value: Option<&AnyObject> = words.as_deref().map(|w| -> &AnyObject { w });
        if is_well {
            // SAFETY: an NSAccessibility setter taking a nullable object.
            let _: () = unsafe { msg_send![&*target, setAccessibilityValue: value] };
        } else {
            // SAFETY: an NSAccessibility setter taking a nullable NSString.
            let _: () =
                unsafe { msg_send![&*target, setAccessibilityValueDescription: words.as_deref()] };
        }
    }
}

fn optional(text: &str) -> Option<Retained<NSString>> {
    (!text.is_empty()).then(|| NSString::from_str(text))
}

/// Apply an accessibility prop or `Tooltip`. Returns `false` for any other
/// prop.
pub(super) fn apply_prop(entry: &mut WidgetEntry, prop: &Prop) -> bool {
    let view = element(&entry.widget);
    match prop {
        Prop::AccessibilityLabel(label) => {
            let label = optional(label);
            for target in targets(view) {
                target.set_label(label.as_deref());
            }
        }
        Prop::AccessibilityHelp(help) => {
            entry.has_a11y_help = !help.is_empty();
            if let NativeWidget::Surface(surface) = &entry.widget {
                surface.set_explicit_help(!help.is_empty());
            }
            let help = optional(help);
            for target in targets(view) {
                target.set_help(help.as_deref());
            }
        }
        Prop::AccessibilityIdentifier(id) => {
            let id = optional(id);
            for target in targets(view) {
                target.set_identifier(id.as_deref());
            }
        }
        Prop::AccessibilityRole(role) => {
            if !matches!(entry.kind, WidgetKind::Surface | WidgetKind::Image) {
                return true;
            }
            if let NativeWidget::Surface(surface) = &entry.widget {
                surface.set_explicit_role(Some(*role));
            } else if let Some((role, subrole)) = ns_role(*role) {
                view.setAccessibilityRole(Some(&role));
                view.setAccessibilitySubrole(subrole.as_deref());
            }
        }
        Prop::AccessibilityHidden(hidden) => {
            entry.a11y_hidden = *hidden;
            match &entry.widget {
                // Out with its content: the surface and scroll view answer
                // no children while hidden.
                NativeWidget::Surface(surface) => surface.set_a11y_hidden(*hidden),
                // Its element test reads its label; hidden overrides it.
                NativeWidget::Shape(shape) => shape.set_a11y_hidden(*hidden),
                NativeWidget::Scroll { scroll, content } => {
                    scroll.setAccessibilityElement(!*hidden);
                    content.set_a11y_hidden(*hidden);
                    if let Some(scroller) = scroll.verticalScroller() {
                        scroller.setAccessibilityElement(!*hidden);
                    }
                }
                NativeWidget::RadioGroup {
                    container, buttons, ..
                } => {
                    let _ = buttons;
                    container.setAccessibilityElement(!*hidden);
                    container.set_a11y_hidden(*hidden);
                    refresh_inner(entry);
                }
                NativeWidget::NumberInput {
                    container,
                    field,
                    stepper,
                    ..
                } => {
                    container.setAccessibilityElement(!*hidden);
                    container.set_a11y_hidden(*hidden);
                    expose(field, !*hidden);
                    expose(stepper, !*hidden);
                }
                NativeWidget::TextArea { text, .. } => text.setAccessibilityElement(!*hidden),
                other => expose(element(other), !*hidden),
            }
        }
        // `AXSelected` and `AXRequired`, on the view and its cell (which
        // AppKit asks for a control's attributes).
        Prop::AccessibilitySelected(selected) => {
            for target in targets(view) {
                // SAFETY: an NSAccessibility BOOL setter.
                let _: () = unsafe { msg_send![&*target, setAccessibilitySelected: *selected] };
            }
            // A radio button's value is whether it is selected.
            if let NativeWidget::Surface(surface) = &entry.widget {
                surface.control_changed();
            }
        }
        Prop::AccessibilityRequired(required) => {
            for target in targets(view) {
                // SAFETY: an NSAccessibility BOOL setter.
                let _: () = unsafe { msg_send![&*target, setAccessibilityRequired: *required] };
            }
        }
        Prop::Tooltip(tooltip) => {
            entry.tooltip = (!tooltip.is_empty()).then(|| tooltip.clone());
            refresh_inner(entry);
        }
        _ => return false,
    }
    true
}
