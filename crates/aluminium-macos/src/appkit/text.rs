//! Labels and text entry: `Label`, `TextInput`, `SecureInput`, `TextArea`.

use aluminium_core::protocol::{Prop, TextAlign};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{define_class, msg_send, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSColor, NSLineBreakMode, NSScrollView, NSSecureTextField,
    NSSecureTextFieldCell, NSTextAlignment, NSTextField, NSTextFieldCell, NSTextInputClient,
    NSTextView,
};
use objc2_foundation::{
    ns_string, NSNotFound, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};

use super::color::ns_color;
use super::delegate::AluDelegate;
use super::widget::{NativeWidget, WidgetEntry};
use super::UNBOUNDED;

pub(super) fn create_label(mtm: MainThreadMarker) -> NativeWidget {
    let label = NSTextField::labelWithString(ns_string!(""), mtm);
    // Support embedded newlines by default; `Wrap` switches the
    // line-break mode.
    label.setUsesSingleLineMode(false);
    label.setMaximumNumberOfLines(0);
    label.setLineBreakMode(NSLineBreakMode::ByClipping);
    NativeWidget::Label(label)
}

pub(super) fn create_text_input(
    mtm: MainThreadMarker,
    delegate: &AluDelegate,
    target: &AnyObject,
    action: Option<Sel>,
) -> NativeWidget {
    let field = NSTextField::textFieldWithString(ns_string!(""), mtm);
    install_centered_text_cell(&field, mtm);
    // SAFETY: `AluDelegate` conforms to `NSTextFieldDelegate`.
    unsafe { field.setDelegate(Some(ProtocolObject::from_ref(delegate))) };
    // `textFieldWithString:` (unlike `initWithFrame:`) enables
    // `sendsActionOnEndEditing`, which fires the action on any
    // end of editing (Tab, click-away, teardown of a focused
    // field). The action maps to `Submitted`, which the
    // contract defines as Enter only, so disable it.
    if let Some(cell) = field.cell() {
        cell.setSendsActionOnEndEditing(false);
    }
    // SAFETY: `aluAction:` is defined on `AluDelegate` (the target), taking
    // a single object argument.
    unsafe {
        field.setTarget(Some(target));
        field.setAction(action);
    }
    NativeWidget::TextInput(field)
}

pub(super) fn create_secure_input(
    mtm: MainThreadMarker,
    delegate: &AluDelegate,
    target: &AnyObject,
    action: Option<Sel>,
) -> NativeWidget {
    let field = NSSecureTextField::initWithFrame(NSSecureTextField::alloc(mtm), NSRect::ZERO);
    install_centered_secure_text_cell(&field, mtm);
    // SAFETY: `AluDelegate` conforms to `NSTextFieldDelegate`, and
    // `aluAction:` is defined on it, taking a single object argument.
    unsafe {
        field.setDelegate(Some(ProtocolObject::from_ref(delegate)));
        field.setTarget(Some(target));
        field.setAction(action);
    }
    if let Some(cell) = field.cell() {
        cell.setSendsActionOnEndEditing(false);
    }
    NativeWidget::SecureInput(field)
}

pub(super) fn create_text_area(mtm: MainThreadMarker, delegate: &AluDelegate) -> NativeWidget {
    let scroll = NSScrollView::new(mtm);
    // Bezel to match `NSTextField`, so both text widgets read as
    // editable fields.
    scroll.setBorderType(objc2_app_kit::NSBorderType::BezelBorder);
    scroll.setHasVerticalScroller(true);
    scroll.setHasHorizontalScroller(false);
    scroll.setAutohidesScrollers(true);
    let text = NSTextView::initWithFrame(
        NSTextView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0)),
    );
    // The standard document-view recipe: the text view tracks
    // the scroll view's width and grows vertically with its
    // content, which the scroll view then scrolls.
    text.setVerticallyResizable(true);
    text.setHorizontallyResizable(false);
    text.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    text.setMinSize(NSSize::new(0.0, 0.0));
    text.setMaxSize(NSSize::new(UNBOUNDED, UNBOUNDED));
    // SAFETY: the container is owned by the text view's text
    // system, which the view keeps alive; it is used only within
    // this scope.
    if let Some(container) = unsafe { text.textContainer() } {
        container.setWidthTracksTextView(true);
        container.setContainerSize(NSSize::new(0.0, UNBOUNDED));
    }
    // Plain text only; `Prop::Text` round-trips verbatim.
    text.setRichText(false);
    text.setAllowsUndo(true);
    // `Enabled(false)` clears editability but the text must stay
    // selectable/copyable, so selectability is fixed here.
    text.setSelectable(true);
    text.setEditable(true);
    // The delegate's `textDidChange:` maps to `TextChanged`.
    text.setDelegate(Some(ProtocolObject::from_ref(delegate)));
    scroll.setDocumentView(Some(&text));
    NativeWidget::TextArea { scroll, text }
}

/// Apply a text-family prop: `Text`, `Placeholder`, and the label-only
/// `TextColor`, `Wrap` and `Align`. Other props do not apply.
pub(super) fn apply_prop(entry: &mut WidgetEntry, prop: Prop) {
    match prop {
        Prop::Text(text) => {
            // While an input method is composing, the field editor holds
            // marked text; replacing the string would cancel the
            // composition under the user's fingers. Hold the value until
            // the composition ends.
            if let Some(editor) = composing_editor(&entry.widget) {
                // The text around the composition, recorded at the first
                // held write, tells a cancelled composition from a commit.
                let base = match entry.deferred_text.take() {
                    Some(held) => held.base,
                    None => unmarked_text(&editor),
                };
                entry.deferred_text = Some(DeferredText { text, base });
                return;
            }
            entry.deferred_text = None;
            match &entry.widget {
                NativeWidget::Label(field) => field.setStringValue(&NSString::from_str(&text)),
                // Controlled-input rule: writing a value the field already
                // has would reset the caret/selection, so only unequal text
                // lands.
                NativeWidget::TextInput(field) if field.stringValue().to_string() != text => {
                    field.setStringValue(&NSString::from_str(&text));
                }
                NativeWidget::SecureInput(field) if field.stringValue().to_string() != text => {
                    field.setStringValue(&NSString::from_str(&text))
                }
                // Same rule for the text area.
                NativeWidget::TextArea { text: view, .. } if view.string().to_string() != text => {
                    view.setString(&NSString::from_str(&text));
                }
                _ => {}
            }
        }
        Prop::Placeholder(text) => match &entry.widget {
            NativeWidget::TextInput(field) => {
                field.setPlaceholderString(Some(&NSString::from_str(&text)))
            }
            NativeWidget::SecureInput(field) => {
                field.setPlaceholderString(Some(&NSString::from_str(&text)))
            }
            _ => {}
        },
        Prop::TextColor(color) => {
            if let NativeWidget::Label(field) = &entry.widget {
                // `None` restores the default label colour. Both it and
                // system colours are dynamic: the field redraws them for
                // its appearance.
                let color = color.map_or_else(NSColor::labelColor, ns_color);
                field.setTextColor(Some(&color));
            }
        }
        Prop::Wrap(wrap) => {
            if let NativeWidget::Label(field) = &entry.widget {
                field.setLineBreakMode(if wrap {
                    NSLineBreakMode::ByWordWrapping
                } else {
                    NSLineBreakMode::ByClipping
                });
            }
        }
        Prop::Align(align) => {
            if let NativeWidget::Label(field) = &entry.widget {
                field.setAlignment(match align {
                    TextAlign::Start => NSTextAlignment::Natural,
                    TextAlign::Center => NSTextAlignment::Center,
                    TextAlign::End => NSTextAlignment::Right,
                });
            }
        }
        _ => {}
    }
}

/// A programmatic `Text` held while an input method composes.
pub(super) struct DeferredText {
    /// The text to write.
    text: String,
    /// The widget's text without the marked text, when the write was held.
    base: String,
}

/// Whether an input method is composing (holding marked text) in this
/// text input, secure input or text area.
pub(super) fn is_composing(widget: &NativeWidget) -> bool {
    composing_editor(widget).is_some()
}

/// The text view holding marked text for this widget, if an input method
/// is composing in it. A field composes in the window's field editor, which
/// only exists while the field is being edited.
fn composing_editor(widget: &NativeWidget) -> Option<Retained<NSTextView>> {
    let editor = match widget {
        NativeWidget::TextInput(field) => field_editor(field),
        NativeWidget::SecureInput(field) => field_editor(field),
        NativeWidget::TextArea { text, .. } => Some(text.clone()),
        _ => None,
    };
    editor.filter(|editor| editor.hasMarkedText())
}

fn field_editor(field: &NSTextField) -> Option<Retained<NSTextView>> {
    field
        .currentEditor()
        .and_then(|editor| editor.downcast::<NSTextView>().ok())
}

/// The editor's text with the marked (uncommitted) text taken out.
fn unmarked_text(editor: &NSTextView) -> String {
    let marked = editor.markedRange();
    let string = editor.string();
    if marked.location == NSNotFound as usize || marked.length == 0 {
        return string.to_string();
    }
    string
        .stringByReplacingCharactersInRange_withString(marked, ns_string!(""))
        .to_string()
}

/// How a composition with a held `Text` ended (see [`end_composition`]).
pub(super) enum CompositionEnd {
    /// The user committed text: it wins over the held write, which is
    /// dropped. The core recorded the held value as the native text, so it
    /// must be told what the widget really holds now; the app sees an
    /// ordinary edit and can transform it again.
    Committed(String),
    /// The composition was cancelled, leaving the text as it was before:
    /// the held write has been applied, and the widget and the core agree.
    Cancelled,
}

/// Called when a text widget's edit notification arrives. Once no
/// composition is in progress, settles a `Text` held during it, if any.
pub(super) fn end_composition(entry: &mut WidgetEntry) -> Option<CompositionEnd> {
    if is_composing(&entry.widget) {
        return None;
    }
    let held = entry.deferred_text.take()?;
    let current = match &entry.widget {
        NativeWidget::TextInput(field) => field.stringValue().to_string(),
        NativeWidget::SecureInput(field) => field.stringValue().to_string(),
        NativeWidget::TextArea { text, .. } => text.string().to_string(),
        _ => return None,
    };
    if current != held.base {
        return Some(CompositionEnd::Committed(current));
    }
    let text = NSString::from_str(&held.text);
    match &entry.widget {
        NativeWidget::TextInput(field) => field.setStringValue(&text),
        NativeWidget::SecureInput(field) => field.setStringValue(&text),
        NativeWidget::TextArea { text: view, .. } => view.setString(&text),
        _ => {}
    }
    Some(CompositionEnd::Cancelled)
}

define_class!(
    #[unsafe(super = NSTextFieldCell)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumCenteredTextFieldCell"]
    struct CenteredTextFieldCell;

    unsafe impl NSObjectProtocol for CenteredTextFieldCell {}

    impl CenteredTextFieldCell {
        #[unsafe(method(drawingRectForBounds:))]
        fn drawing_rect_for_bounds(&self, bounds: NSRect) -> NSRect {
            let mut drawing: NSRect = unsafe { msg_send![super(self), drawingRectForBounds: bounds] };
            let natural: NSSize = unsafe { msg_send![super(self), cellSizeForBounds: bounds] };
            let slack = drawing.size.height - natural.height;
            if slack > 0.0 {
                drawing.origin.y += (slack / 2.0).round();
                drawing.size.height -= slack;
            }
            drawing
        }
    }
);

impl CenteredTextFieldCell {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), initTextCell: ns_string!("")] }
    }
}

define_class!(
    #[unsafe(super = NSSecureTextFieldCell)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumCenteredSecureTextFieldCell"]
    struct CenteredSecureTextFieldCell;

    unsafe impl NSObjectProtocol for CenteredSecureTextFieldCell {}

    impl CenteredSecureTextFieldCell {
        #[unsafe(method(drawingRectForBounds:))]
        fn drawing_rect_for_bounds(&self, bounds: NSRect) -> NSRect {
            let mut drawing: NSRect = unsafe { msg_send![super(self), drawingRectForBounds: bounds] };
            let natural: NSSize = unsafe { msg_send![super(self), cellSizeForBounds: bounds] };
            let slack = drawing.size.height - natural.height;
            if slack > 0.0 {
                drawing.origin.y += (slack / 2.0).round();
                drawing.size.height -= slack;
            }
            drawing
        }
    }
);

impl CenteredSecureTextFieldCell {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), initTextCell: ns_string!("")] }
    }
}

fn configure_single_line_field(field: &NSTextField) {
    field.setBezeled(true);
    field.setDrawsBackground(true);
    field.setEditable(true);
    field.setSelectable(true);
    field.setUsesSingleLineMode(true);
    field.setLineBreakMode(NSLineBreakMode::ByClipping);
    // A replacement cell starts out non-scrolling, so text longer than the
    // field would not follow the caret. `textFieldWithString:`'s own cell
    // scrolls; match it.
    if let Some(cell) = field.cell() {
        cell.setScrollable(true);
        cell.setWraps(false);
    }
}

fn install_centered_text_cell(field: &NSTextField, mtm: MainThreadMarker) {
    let cell = CenteredTextFieldCell::new(mtm);
    field.setCell(Some(&cell));
    configure_single_line_field(field);
}

fn install_centered_secure_text_cell(field: &NSSecureTextField, mtm: MainThreadMarker) {
    let cell = CenteredSecureTextFieldCell::new(mtm);
    field.setCell(Some(&cell));
    configure_single_line_field(field);
}
