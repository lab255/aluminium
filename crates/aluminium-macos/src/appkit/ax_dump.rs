//! A text dump of the NSAccessibility tree in the form of
//! `HeadlessUi::a11y_tree()` (see the contract's [Accessibility] section),
//! read from what AppKit reports to assistive apps.
//!
//! The walk follows `accessibilityChildren` from each window's content
//! view. An element that is a widget's accessibility element gets a line,
//! built only from its accessibility attributes (role, subrole, label,
//! title, value, identifier, help, placeholder, enabled, focused); the
//! walk enters a surface's or scroll area's children. Any other element is
//! looked through (a scroll view's clip view, say), except scroll bars,
//! which are scroll-area chrome rather than content.
//!
//! [Accessibility]: https://github.com/eliotlim/aluminium/blob/main/docs/BACKEND_CONTRACT.md#accessibility

use std::collections::HashMap;
use std::fmt::Write;

use aluminium_core::protocol::{WidgetId, WidgetKind, WindowId};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, sel, Message};
use objc2_app_kit::NSView;
use objc2_foundation::{NSArray, NSNumber, NSString};

use super::app::Shared;
use super::surface::SurfaceView;
use super::widget::NativeWidget;

/// A role and subrole AppKit reports, as the protocol's role name.
fn role_name(role: &str, subrole: Option<&str>) -> Option<&'static str> {
    Some(match (role, subrole) {
        ("AXGroup", Some(super::a11y::LIST_ITEM_SUBROLE)) => "list-item",
        ("AXGroup", Some(super::a11y::STATUS_SUBROLE)) => "status",
        ("AXGroup", _) => "group",
        ("AXStaticText", _) => "text",
        ("AXHeading", _) => "heading",
        ("AXButton", _) => "button",
        ("AXColorWell", _) => "color-well",
        ("AXLink", _) => "link",
        ("AXCheckBox", Some("AXSwitch")) => "switch",
        ("AXCheckBox", _) => "checkbox",
        ("AXRadioGroup", _) => "radio-group",
        ("AXRadioButton", _) => "radio-button",
        ("AXSlider", _) => "slider",
        // An indeterminate spinner reports itself as busy.
        ("AXProgressIndicator" | "AXBusyIndicator", _) => "progress",
        ("AXPopUpButton", _) => "pop-up-button",
        ("AXTextField", Some("AXSecureTextField")) => "secure-text-field",
        ("AXTextField", _) => "text-field",
        ("AXTextArea", Some(super::a11y::LOG_SUBROLE)) => "log",
        ("AXTextArea", _) => "text-area",
        ("AXWebArea", _) => "web-area",
        ("AXIncrementor", _) => "spin-button",
        ("AXImage", _) => "image",
        ("AXScrollArea", _) => "scroll-area",
        ("AXSplitter", _) => "separator",
        ("AXSplitGroup", _) => "split-group",
        ("AXList", _) => "list",
        ("AXDateTimeArea", _) => "calendar",
        _ => return None,
    })
}

fn string(object: Option<Retained<AnyObject>>) -> Option<String> {
    object?.downcast::<NSString>().ok().map(|s| s.to_string())
}

fn ns_string_attr(element: &AnyObject, selector: objc2::runtime::Sel) -> Option<String> {
    if !element.class().responds_to(selector) {
        return None;
    }
    // SAFETY: the accessibility getters used here take no arguments and
    // return an object or nil.
    let value: Option<Retained<AnyObject>> =
        unsafe { msg_send![element, performSelector: selector] };
    string(value).filter(|s| !s.is_empty())
}

fn value(element: &AnyObject) -> Option<Retained<AnyObject>> {
    // SAFETY: `accessibilityValue` returns an object or nil.
    unsafe { msg_send![element, accessibilityValue] }
}

fn number(value: &Option<Retained<AnyObject>>) -> Option<f64> {
    value
        .as_ref()?
        .downcast_ref::<NSNumber>()
        .map(|n| n.doubleValue())
}

fn children(element: &AnyObject) -> Vec<Retained<AnyObject>> {
    // SAFETY: `accessibilityChildren` returns an array or nil.
    let children: Option<Retained<NSArray<AnyObject>>> =
        unsafe { msg_send![element, accessibilityChildren] };
    children.map(|c| c.to_vec()).unwrap_or_default()
}

/// The view behind an element: the element itself, or a cell's control.
fn view_ptr(element: &AnyObject) -> usize {
    if element.class().responds_to(sel!(controlView)) && !element.class().responds_to(sel!(window))
    {
        // SAFETY: a cell's `controlView` returns its view or nil.
        let view: Option<Retained<AnyObject>> = unsafe { msg_send![element, controlView] };
        if let Some(view) = view {
            return Retained::as_ptr(&view) as usize;
        }
    }
    element as *const AnyObject as usize
}

/// The tooltip of the view behind an element (see [`view_ptr`]).
fn tooltip(element: &AnyObject) -> Option<String> {
    let view: Retained<AnyObject> = if element.class().responds_to(sel!(toolTip)) {
        element.retain()
    } else if element.class().responds_to(sel!(controlView)) {
        // SAFETY: a cell's `controlView` returns its view or nil.
        unsafe { msg_send![element, controlView] }
    } else {
        return None;
    };
    // SAFETY: `toolTip` returns an NSString or nil.
    let tip: Option<Retained<AnyObject>> = unsafe { msg_send![&*view, toolTip] };
    string(tip).filter(|s| !s.is_empty())
}

impl Shared {
    /// The accessibility tree of every window (see the module docs).
    pub(super) fn a11y_tree(&self) -> String {
        let (windows, by_element) = {
            let st = self.state.borrow();
            let mut windows: Vec<(WindowId, String, Retained<NSView>)> = st
                .windows
                .iter()
                .map(|(&id, w)| {
                    (
                        id,
                        w.window.title().to_string(),
                        w.root.retain().into_super(),
                    )
                })
                .collect();
            windows.sort_by_key(|(id, _, _)| *id);
            let by_element: HashMap<usize, (WidgetId, WidgetKind)> = st
                .widgets
                .iter()
                .map(|(&id, entry)| {
                    let element = super::a11y::element(&entry.widget);
                    (element as *const _ as *const () as usize, (id, entry.kind))
                })
                .collect();
            (windows, by_element)
        };
        let mut out = String::new();
        for (_, title, root) in windows {
            let _ = writeln!(out, "window {title:?}");
            self.dump_children(root.as_ref(), 1, &by_element, &mut out);
        }
        out
    }

    fn dump_children(
        &self,
        element: &AnyObject,
        depth: usize,
        by_element: &HashMap<usize, (WidgetId, WidgetKind)>,
        out: &mut String,
    ) {
        for child in self.children_of(element) {
            // A presentational surface is not an element: its children
            // are listed in its place.
            if child
                .downcast_ref::<SurfaceView>()
                .is_some_and(SurfaceView::is_presentational)
            {
                self.dump_children(&child, depth, by_element, out);
                continue;
            }
            match by_element.get(&view_ptr(&child)) {
                Some(&(id, kind)) => {
                    self.dump_element(&child, id, depth, out);
                    if matches!(kind, WidgetKind::Surface | WidgetKind::Scroll) {
                        self.dump_children(&child, depth + 1, by_element, out);
                    }
                    // A split view's panes, in order: in the split view, or
                    // in the items of the controller hosting it.
                    if kind == WidgetKind::SplitView {
                        for pane in self.split_panes_of(id) {
                            self.dump_children(&pane, depth + 1, by_element, out);
                        }
                    }
                }
                None => {
                    // SAFETY: `accessibilityRole` returns an NSString or nil.
                    let role: Option<Retained<AnyObject>> =
                        unsafe { msg_send![&*child, accessibilityRole] };
                    if string(role).as_deref() != Some("AXScrollBar") {
                        self.dump_children(&child, depth, by_element, out);
                    }
                }
            }
        }
    }

    /// `element`'s accessibility children, with a hosted split view put
    /// back among its root's: hosted, it is no element (the controller's
    /// split group is the one assistive technology meets, `sidebar.rs`),
    /// but the tree lists it where the core has it, at its place among the
    /// root's subviews.
    fn children_of(&self, element: &AnyObject) -> Vec<Retained<AnyObject>> {
        let mut kids = children(element);
        let Some(parent) = element.downcast_ref::<NSView>() else {
            return kids;
        };
        let hosted: Vec<Retained<super::split::AluSplitView>> = self
            .state
            .borrow()
            .windows
            .values()
            .filter_map(|w| w.sidebar.as_ref().map(|h| h.split.clone()))
            .collect();
        for split in hosted {
            // SAFETY: `superview` is a plain property read.
            let in_parent = unsafe { split.superview() }.is_some_and(|p| std::ptr::eq(&*p, parent));
            if !in_parent {
                continue;
            }
            let subviews = parent.subviews();
            let index = subviews
                .iter()
                .position(|v| std::ptr::eq(&*v, &**split as &NSView))
                .unwrap_or(subviews.count());
            let before: Vec<Retained<NSView>> = subviews.iter().take(index).collect();
            let at = kids
                .iter()
                .filter(|kid| {
                    kid.downcast_ref::<NSView>()
                        .is_some_and(|v| before.iter().any(|b| v.isDescendantOf(b)))
                })
                .count();
            let view: Retained<NSView> = Retained::into_super(Retained::into_super(split));
            let object: Retained<AnyObject> = Retained::into(view);
            kids.insert(at.min(kids.len()), object);
        }
        kids
    }

    /// The pane containers of split view `id`.
    fn split_panes_of(&self, id: WidgetId) -> Vec<Retained<super::window::FlippedView>> {
        match self.state.borrow().widgets.get(&id).map(|e| &e.widget) {
            Some(super::widget::NativeWidget::SplitView(split)) => split.panes(),
            _ => Vec::new(),
        }
    }

    fn dump_element(&self, element: &AnyObject, id: WidgetId, depth: usize, out: &mut String) {
        let role = ns_string_attr(element, sel!(accessibilityRole)).unwrap_or_default();
        let subrole = ns_string_attr(element, sel!(accessibilitySubrole));
        let name = if element.downcast_ref::<objc2_web_kit::WKWebView>().is_some() {
            // A WKWebView is a group in this process; the page's AXWebArea
            // is its child, served by WebKit's content process once an
            // assistive app connects (so not readable here). VoiceOver
            // meets the web area there, and the dump names the widget so.
            "web-area".to_string()
        } else {
            role_name(&role, subrole.as_deref()).map_or_else(|| role.clone(), str::to_string)
        };
        let _ = write!(out, "{}{name}", "  ".repeat(depth));

        let value = value(element);
        let surface = element.downcast_ref::<SurfaceView>();
        // A surface's own label only: the name AppKit makes up from its
        // text is a VoiceOver fallback the headless tree does not have.
        let own_label = match surface {
            Some(surface) => surface.explicit_label(),
            None => ns_string_attr(element, sel!(accessibilityLabel)),
        };
        let label = own_label.or_else(|| match name.as_str() {
            "button" | "checkbox" => ns_string_attr(element, sel!(accessibilityTitle)),
            "text" => string(value.clone()).filter(|s| !s.is_empty()),
            _ => None,
        });
        if let Some(label) = label {
            let _ = write!(out, " {label:?}");
        }
        if let Some(identifier) = ns_string_attr(element, sel!(accessibilityIdentifier)) {
            let _ = write!(out, " id={identifier:?}");
        }
        match name.as_str() {
            "text-field" | "text-area" => {
                let _ = write!(out, " value={:?}", string(value).unwrap_or_default());
            }
            "secure-text-field" => {
                // AppKit masks a secure field's value with one bullet per
                // UTF-16 unit; the reference format has one per character.
                let bullets = self
                    .secure_length(id)
                    .unwrap_or_else(|| string(value).map_or(0, |v| v.chars().count()));
                let _ = write!(out, " value=\"{}\"", "•".repeat(bullets));
            }
            "slider" | "spin-button" => {
                if let Some(v) = number(&value) {
                    let _ = write!(out, " value={v}");
                }
                if let Some(words) = ns_string_attr(element, sel!(accessibilityValueDescription))
                    .filter(|_| surface.is_some())
                {
                    let _ = write!(out, " value-text={words:?}");
                }
            }
            "progress" => match self.indeterminate(id) {
                true => {
                    let _ = write!(out, " value=indeterminate");
                }
                false => {
                    if let Some(v) = number(&value) {
                        let _ = write!(out, " value={v}");
                    }
                }
            },
            "checkbox" | "switch" if number(&value) == Some(1.0) => {
                let _ = write!(out, " checked");
            }
            "pop-up-button" => {
                let _ = write!(out, " selected={:?}", string(value).unwrap_or_default());
            }
            // Its value is the date itself.
            "calendar" => {
                if let Some(words) = ns_string_attr(element, sel!(accessibilityValueDescription)) {
                    let _ = write!(out, " value={words:?}");
                }
            }
            // A group's value, a date picker's date in words, and a colour
            // well's, its colour.
            "group" | "color-well" => {
                if let Some(value) = string(value).filter(|v| !v.is_empty()) {
                    let _ = write!(out, " value={value:?}");
                }
            }
            // A themed radio group reports its selected item's text as
            // its value; a native one has a selected row.
            "radio-group" if surface.is_some() => {
                let _ = write!(out, " selected={:?}", string(value).unwrap_or_default());
            }
            "radio-group" => {
                let selected = children(element)
                    .into_iter()
                    .find(|row| number(&self::value(row)) == Some(1.0))
                    .and_then(|row| ns_string_attr(&row, sel!(accessibilityTitle)))
                    .unwrap_or_default();
                let _ = write!(out, " selected={selected:?}");
            }
            _ => {}
        }
        if matches!(name.as_str(), "text-field" | "secure-text-field") {
            if let Some(placeholder) = ns_string_attr(element, sel!(accessibilityPlaceholderValue))
            {
                let _ = write!(out, " placeholder={placeholder:?}");
            }
        }
        // AppKit reports a view's tooltip as its help when it has none of
        // its own; that is the `Tooltip` prop, not `AccessibilityHelp`. An
        // explicit help is reported even when it reads like the tooltip.
        let tooltip = tooltip(element);
        let explicit = self.entry_flag(id, |entry| entry.has_a11y_help);
        if let Some(help) = ns_string_attr(element, sel!(accessibilityHelp))
            .filter(|h| explicit || Some(h) != tooltip.as_ref())
        {
            let _ = write!(out, " help={help:?}");
        }
        // SAFETY: BOOL accessibility getters with no arguments.
        let (enabled, focused): (bool, bool) = unsafe {
            (
                msg_send![element, isAccessibilityEnabled],
                msg_send![element, isAccessibilityFocused],
            )
        };
        if !enabled {
            let _ = write!(out, " disabled");
        }
        // SAFETY: BOOL accessibility getters with no arguments.
        let (selected, required): (bool, bool) = unsafe {
            (
                msg_send![element, isAccessibilitySelected],
                msg_send![element, isAccessibilityRequired],
            )
        };
        if selected {
            let _ = write!(out, " selected");
        }
        if required {
            let _ = write!(out, " required");
        }
        // A focusable surface (a clickable one is a button), unless the
        // app gave it a control's role (a themed control), which is
        // focusable as that control is. Read from the surface, not from
        // whether AppKit lets `AXFocused` be set, which depends on the
        // user's keyboard navigation setting.
        if surface.is_some_and(|s| s.is_focusable() && !s.has_control_role()) {
            let _ = write!(out, " focusable");
        }
        if focused {
            let _ = write!(out, " focused");
        }
        out.push('\n');
    }

    fn entry_flag(
        &self,
        id: WidgetId,
        f: impl FnOnce(&super::widget::WidgetEntry) -> bool,
    ) -> bool {
        self.state.borrow().widgets.get(&id).is_some_and(f)
    }

    /// How many characters a secure input holds.
    fn secure_length(&self, id: WidgetId) -> Option<usize> {
        match self.state.borrow().widgets.get(&id).map(|e| &e.widget) {
            Some(NativeWidget::SecureInput(field)) => {
                Some(field.stringValue().to_string().chars().count())
            }
            _ => None,
        }
    }

    /// Whether a progress bar is indeterminate, which NSAccessibility has no
    /// attribute for (its value is simply absent).
    fn indeterminate(&self, id: WidgetId) -> bool {
        match self.state.borrow().widgets.get(&id).map(|e| &e.widget) {
            Some(NativeWidget::ProgressBar(bar)) => bar.isIndeterminate(),
            Some(NativeWidget::Surface(view)) => view.is_indeterminate(),
            _ => false,
        }
    }
}
