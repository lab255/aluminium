//! Labels and text entry: `Label`, `TextInput`, `SecureInput`, `TextArea`.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{
    Event, Key, Modifiers, Prop, TextAlign, TextEdit, TextTabKey, TextTabPress, ToolbarItemId,
    Truncation, WidgetId,
};

use objc2::rc::{Retained, Weak as ObjcWeak};
use objc2::runtime::{AnyClass, AnyObject, ProtocolObject, Sel};
use objc2::{
    define_class, msg_send, AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSColor, NSControl, NSEvent, NSFocusRingType, NSFontAttributeName,
    NSForegroundColorAttributeName, NSLineBreakMode, NSParagraphStyleAttributeName, NSResponder,
    NSScrollView, NSSearchField, NSSecureTextField, NSSecureTextFieldCell, NSText, NSTextAlignment,
    NSTextDelegate, NSTextDidChangeNotification, NSTextField, NSTextFieldCell, NSTextInputClient,
    NSTextView, NSView,
};
use objc2_foundation::{
    ns_string, NSAttributedString, NSDictionary, NSNotification, NSObject, NSObjectProtocol,
    NSPoint, NSRange, NSRect, NSSize, NSString, NSUndoManager,
};

use super::app::Shared;
use super::color::ns_color;
use super::delegate::AluDelegate;
use super::toolbar::ToolbarDelegate;
use super::widget::{NativeWidget, WidgetEntry};
use super::UNBOUNDED;

pub(super) fn create_label(mtm: MainThreadMarker, id: WidgetId) -> NativeWidget {
    let label = AluLabel::empty(mtm);
    // What a table asks the core about the labels in its rows by
    // (`table/hosted_text.rs`).
    label.setTag(id.0 as isize);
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

pub(super) fn create_text_area(
    mtm: MainThreadMarker,
    shared: Weak<Shared>,
    delegate: &AluDelegate,
) -> NativeWidget {
    let scroll = NSScrollView::new(mtm);
    // Bezel to match `NSTextField`, so both text widgets read as
    // editable fields.
    scroll.setBorderType(objc2_app_kit::NSBorderType::BezelBorder);
    scroll.setHasVerticalScroller(true);
    scroll.setHasHorizontalScroller(false);
    scroll.setAutohidesScrollers(true);
    let text: Retained<NSTextView> = AluTextView::new(mtm, shared).into_super();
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
            // composition under the user's fingers. Hold the value; the
            // end of the composition discards it and tells the core (see
            // `settle_composition`).
            if is_composing(&entry.widget) {
                entry.deferred_text = Some(text);
                return;
            }
            entry.deferred_text = None;
            match &entry.widget {
                NativeWidget::Label(field) => {
                    field.setStringValue(&NSString::from_str(&text));
                    apply_line_height(entry);
                }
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
                    if let Some(view) = view.downcast_ref::<AluTextView>() {
                        view.forget_history();
                    }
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
        Prop::Borderless(borderless) => set_borderless(entry, borderless),
        Prop::TextTabKey(tab) => {
            if let NativeWidget::TextArea { text, .. } = &entry.widget {
                if let Some(text) = text.downcast_ref::<AluTextView>() {
                    text.ivars().tab_key.set(tab.known());
                }
            }
        }
        Prop::TextColor(color) => {
            if let NativeWidget::Label(field) = &entry.widget {
                // `None` restores the default label colour. Both it and
                // system colours are dynamic: the field redraws them for
                // its appearance.
                let color = color.map_or_else(NSColor::labelColor, ns_color);
                field.setTextColor(Some(&color));
                super::table::hosted_text::colored(field);
                apply_line_height(entry);
            }
        }
        Prop::Wrap(wrap) => {
            entry.lines.wrap = wrap;
            apply_lines(entry);
        }
        Prop::LineLimit(limit) => {
            entry.lines.limit = limit;
            apply_lines(entry);
        }
        Prop::Truncation(truncation) => {
            entry.lines.truncation = truncation;
            apply_lines(entry);
        }
        Prop::Selectable(selectable) => {
            if let NativeWidget::Label(field) = &entry.widget {
                field.setSelectable(selectable);
            }
        }
        Prop::Align(align) => {
            if let NativeWidget::Label(field) = &entry.widget {
                // While its text is selected, the label keeps its old
                // alignment whatever it is told: select it again after.
                let selected = field.currentEditor().map(|e| e.selectedRange());
                if selected.is_some() {
                    field.abortEditing();
                }
                field.setAlignment(match align {
                    TextAlign::Start => NSTextAlignment::Natural,
                    TextAlign::Center => NSTextAlignment::Center,
                    TextAlign::End => NSTextAlignment::Right,
                });
                apply_line_height(entry);
                if let Some(range) = selected {
                    // SAFETY: no sender is needed to select the text.
                    unsafe { field.selectText(None) };
                    if let Some(editor) = field.currentEditor() {
                        editor.setSelectedRange(range);
                    }
                }
            }
        }
        _ => {}
    }
}

/// A label's `Wrap`, `LineLimit` and `Truncation`.
#[derive(Clone, Copy, Default)]
pub(super) struct Lines {
    pub(super) wrap: bool,
    pub(super) limit: u32,
    pub(super) truncation: Truncation,
}

/// Set a label's line-break mode and line count from its [`Lines`]:
///
/// * single-line (no `Wrap`): clip, or an ellipsis at the end or in the
///   middle;
/// * wrapping: word wrap, at most `limit` lines, and with a truncation the
///   last visible line ends in an ellipsis (`truncatesLastVisibleLine`).
///   AppKit cannot cut a wrapped label in the middle, so `Middle` ends it
///   too;
/// * wrapping limited to one line: that line is the whole label, so it is
///   laid out single-line, where `Middle` can cut in the middle.
pub(super) fn apply_lines(entry: &WidgetEntry) {
    let NativeWidget::Label(field) = &entry.widget else {
        return;
    };
    let Lines {
        wrap,
        limit,
        truncation,
    } = entry.lines;
    let wrap = wrap && limit != 1;
    let truncates = truncation != Truncation::None;
    let mode = match (wrap, truncation) {
        (true, _) => NSLineBreakMode::ByWordWrapping,
        (false, Truncation::End) => NSLineBreakMode::ByTruncatingTail,
        (false, Truncation::Middle) => NSLineBreakMode::ByTruncatingMiddle,
        (false, Truncation::None) => NSLineBreakMode::ByClipping,
        (false, other) => {
            aluminium_core::unhandled!("appkit", "Truncation", &other);
            NSLineBreakMode::ByClipping
        }
    };
    field.setLineBreakMode(mode);
    field.setMaximumNumberOfLines(limit as isize);
    if let Some(cell) = field.cell() {
        cell.setTruncatesLastVisibleLine(wrap && truncates);
    }
    apply_line_height(entry);
}

/// `LineHeight` on a label changed from `was`: back to plain text when it
/// is removed, otherwise drawn with it ([`apply_line_height`]).
pub(super) fn set_line_height(entry: &WidgetEntry, was: Option<f32>) {
    if let (NativeWidget::Label(field), None, Some(_)) = (&entry.widget, entry.line_height, was) {
        // A plain string takes the field's own font, colour, alignment
        // and line-break mode again.
        let text = field.stringValue();
        field.setStringValue(&text);
    }
    apply_line_height(entry);
}

/// Draw a label with its `LineHeight` multiple: its text as an attributed
/// string whose paragraph style has that `lineHeightMultiple`, and the
/// field's own font, colour, alignment and line-break mode, which an
/// attributed value would otherwise replace. The measurer measures with
/// the same paragraph style. A label without one is left alone.
pub(super) fn apply_line_height(entry: &WidgetEntry) {
    let (NativeWidget::Label(field), Some(multiple)) = (&entry.widget, entry.line_height) else {
        return;
    };
    let paragraph = crate::measure::line_height_style(multiple);
    paragraph.setAlignment(field.alignment());
    paragraph.setLineBreakMode(field.lineBreakMode());
    let font = field.font().unwrap_or_else(|| {
        crate::measure::system_font(entry.font_size, entry.weight, entry.family, entry.figures)
    });
    let color = field.textColor().unwrap_or_else(NSColor::labelColor);
    // SAFETY: AppKit's attribute-name constants.
    let keys: [&NSString; 3] = unsafe {
        [
            NSFontAttributeName,
            NSForegroundColorAttributeName,
            NSParagraphStyleAttributeName,
        ]
    };
    let values: [&AnyObject; 3] = [&font, &color, &paragraph];
    let attributes = NSDictionary::from_slices(&keys, &values);
    // SAFETY: the dictionary maps attribute names to values of their types.
    let string = unsafe {
        NSAttributedString::initWithString_attributes(
            NSAttributedString::alloc(),
            &field.stringValue(),
            Some(&attributes),
        )
    };
    field.setAttributedStringValue(&string);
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

/// How a composition ended, as [`AluTextView`] observes it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum CompositionEnd {
    /// The input method committed text (`insertText:`, or `unmarkText`
    /// keeping the marked text as typed), possibly empty.
    Committed,
    /// The input method removed the marked text without committing any
    /// (`setMarkedText:` with an empty string, as Escape does).
    Cancelled,
}

/// What settling a held `Text` did (see [`settle_composition`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Settled {
    /// The held write was discarded. The edit that ends the composition
    /// says so (`TextEdit::discarded_text`), and the core answers with the
    /// text the app wants, if that differs from what the input shows.
    Discarded,
}

/// Once no composition is in progress, discard the `Text` held during it,
/// if any, as the contract's step 3 requires whether the composition was
/// committed or cancelled: the core owns the wanted text and decides what
/// the input shows (a commit wins over the held write; after a cancel the
/// app's write stands and comes back in the core's reply).
pub(super) fn settle_composition(entry: &mut WidgetEntry) -> Option<Settled> {
    if is_composing(&entry.widget) {
        return None;
    }
    entry.deferred_text.take().map(|_| Settled::Discarded)
}

/// The text the input shows now, marked text included: a field being
/// edited shows its field editor's text.
fn live_text(widget: &NativeWidget) -> Option<String> {
    let editor = match widget {
        NativeWidget::TextInput(field) => field_editor(field),
        NativeWidget::SecureInput(field) => field_editor(field),
        _ => None,
    };
    match editor {
        Some(editor) => Some(editor.string().to_string()),
        None => native_text(widget),
    }
}

/// The text a text input, secure input or text area holds.
pub(super) fn native_text(widget: &NativeWidget) -> Option<String> {
    match widget {
        NativeWidget::TextInput(field) => Some(field.stringValue().to_string()),
        NativeWidget::SecureInput(field) => Some(field.stringValue().to_string()),
        NativeWidget::TextArea { text, .. } => Some(text.string().to_string()),
        _ => None,
    }
}

/// The edit event for text widget `id` holding `text` once no composition
/// is in progress: a committed `TextEdited`, with `discarded_text` when
/// settling the composition discarded a held write and `cancelled` when
/// the input method cancelled the composition this edit ends. Edits made
/// while marked text exists are reported with `composing: true` by
/// [`Shared::input_call_ended`].
pub(super) fn edit_event(
    id: WidgetId,
    text: String,
    settled: Option<Settled>,
    cancelled: bool,
) -> Event {
    Event::TextEdited(
        TextEdit::new(id, text)
            .discarded_text(settled == Some(Settled::Discarded))
            .cancelled(cancelled),
    )
}

/// What the outermost input-method call on an [`AluTextView`] was.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum InputKind {
    Insert,
    SetMarked,
    Unmark,
}

/// An input-method call in progress on an [`AluTextView`]. AppKit nests
/// them (`unmarkText` empties the marked text with `setMarkedText:` and
/// then inserts it), so only the outermost call settles a composition,
/// once, from its net effect, and the edit notifications posted inside it
/// become at most one `TextChanged`.
struct InputCall {
    depth: u32,
    view: *const (),
    kind: InputKind,
    was_composing: bool,
    /// The widget the view edits, found when the call began: ending the
    /// edit inside the call detaches a field editor from its field.
    widget: Option<WidgetId>,
    /// The toolbar search field the view edits, found likewise.
    search: Option<SearchField>,
    /// An edit notification for `widget` arrived during the call.
    edited: bool,
}

/// A toolbar's search field: its delegate and item.
type SearchField = (Retained<ToolbarDelegate>, ToolbarItemId);

/// A field being disabled ([`while_disabling`]).
#[derive(Clone)]
pub(super) enum Disabling {
    /// A toolbar's search field.
    Search(SearchField),
    /// A text widget's field, by its address (`State::widget_by_ptr`).
    Widget(usize),
}

thread_local! {
    static CALL: RefCell<Option<InputCall>> = const { RefCell::new(None) };
    /// The field being disabled ([`while_disabling`]).
    static DISABLING: RefCell<Option<DisablingCall>> = const { RefCell::new(None) };
}

struct DisablingCall {
    /// The editor that composes in the field.
    editor: *const (),
    field: Disabling,
    /// The editor's text as the composition ended.
    left: Option<String>,
}

/// Disable `field`, whose control is `control`, while `editor` composes in
/// it. AppKit commits the composition then, but only once it has taken the
/// editor from the field, and posts no edit notification of the field's:
/// the editor alone cannot tell whose text the commit is. The field does not
/// take the text either, and would show the one it last read from the
/// editor, from before the composition: it is given what the input method
/// left.
pub(super) fn while_disabling(editor: &NSTextView, field: Disabling, control: &NSTextField) {
    /// Puts back what an outer call had noted.
    struct Reset(Option<DisablingCall>);
    impl Drop for Reset {
        fn drop(&mut self) {
            DISABLING.with(|d| *d.borrow_mut() = self.0.take());
        }
    }
    let editor: *const NSTextView = editor;
    let call = DisablingCall {
        editor: editor.cast(),
        field,
        left: None,
    };
    let _reset = Reset(DISABLING.with(|d| d.borrow_mut().replace(call)));
    control.setEnabled(false);
    let left = DISABLING.with(|d| d.borrow_mut().as_mut().and_then(|call| call.left.take()));
    if let Some(left) = left.filter(|left| control.stringValue().to_string() != *left) {
        control.setStringValue(&NSString::from_str(&left));
    }
}

/// Disable the text widget's field `field`, as [`while_disabling`] when an
/// input method composes in it.
pub(super) fn disable_field(field: &NSTextField) {
    match field_editor(field).filter(|editor| editor.hasMarkedText()) {
        Some(editor) => {
            let address = field as *const NSTextField as usize;
            while_disabling(&editor, Disabling::Widget(address), field);
        }
        None => field.setEnabled(false),
    }
}

/// A composition in a text widget that ended while a batch was applied (the
/// batch disabled or hid the field, or moved the focus). The core hears
/// nothing during a batch, so it is settled after it
/// ([`Shared::settle_ended_compositions`]).
pub(super) struct EndedComposition {
    id: WidgetId,
    how: CompositionEnd,
}

/// For the delegate's edit notification for widget `id`: inside an
/// input-method call on it, record the edit, which the call reports when
/// it returns, and return true.
pub(super) fn defer_edit(id: WidgetId) -> bool {
    CALL.with(|call| match call.borrow_mut().as_mut() {
        Some(call) if call.widget == Some(id) => {
            call.edited = true;
            true
        }
        _ => false,
    })
}

/// Whether an input-method call on widget `id` is in progress. It settles
/// any composition itself when it returns, and a programmatic `Text` for
/// the widget waits for it: written mid-call, it would land between the
/// steps of an edit (`unmarkText` empties the marked text, then inserts
/// it), splicing the two.
pub(super) fn in_input_call(id: WidgetId) -> bool {
    CALL.with(|call| {
        call.borrow()
            .as_ref()
            .is_some_and(|call| call.widget == Some(id))
    })
}

/// Whether an input-method call on the field of `delegate`'s search item
/// `id` is in progress, which reports the edit and settles a write when it
/// returns.
pub(super) fn in_search_call(delegate: &ToolbarDelegate, id: ToolbarItemId) -> bool {
    CALL.with(|call| {
        call.borrow()
            .as_ref()
            .and_then(|call| call.search.as_ref())
            .is_some_and(|(d, item)| std::ptr::eq(&**d, delegate) && *item == id)
    })
}

/// How [`enter_call`] entered an input-method call. Dropping it leaves
/// the call, also when a panic unwinds through it, so the depth can never
/// stay raised.
enum CallScope {
    /// Inside a call already in progress on the same view.
    Nested(NestedGuard),
    /// The outermost call; [`OuterGuard::finish`] returns its record.
    Outer(OuterGuard),
}

struct NestedGuard;

impl Drop for NestedGuard {
    fn drop(&mut self) {
        CALL.with(|call| {
            if let Some(call) = call.borrow_mut().as_mut() {
                call.depth -= 1;
            }
        });
    }
}

struct OuterGuard {
    /// The record of a call on another view that this one runs inside
    /// (only app code can nest those), restored on leaving.
    enclosing: Option<Option<InputCall>>,
}

impl OuterGuard {
    /// Leave the call, returning its record.
    fn finish(mut self) -> Option<InputCall> {
        let enclosing = self.enclosing.take().flatten();
        CALL.with(|call| std::mem::replace(&mut *call.borrow_mut(), enclosing))
    }
}

impl Drop for OuterGuard {
    fn drop(&mut self) {
        if let Some(enclosing) = self.enclosing.take() {
            CALL.with(|call| *call.borrow_mut() = enclosing);
        }
    }
}

/// Enter an input-method call on `view`: one level deeper when a call on
/// it is in progress, or a new outermost call recorded by `outer`.
fn enter_call(view: *const (), outer: impl FnOnce() -> InputCall) -> CallScope {
    let nested = CALL.with(|call| match call.borrow_mut().as_mut() {
        Some(call) if call.view == view => {
            call.depth += 1;
            true
        }
        _ => false,
    });
    if nested {
        return CallScope::Nested(NestedGuard);
    }
    let record = outer();
    let enclosing = CALL.with(|call| call.borrow_mut().replace(record));
    CallScope::Outer(OuterGuard {
        enclosing: Some(enclosing),
    })
}

pub(super) struct AluTextViewIvars {
    shared: Weak<Shared>,
    /// `Prop::TextTabKey` of a text area. A field editor has no choice to
    /// make: AppKit moves on from it.
    tab_key: Cell<TextTabKey>,
    /// What the user can undo in a text area; see [`AluTextView::history`].
    history: OnceCell<Retained<NSUndoManager>>,
    /// Whether the delegate has heard of a change since this was cleared.
    told: Cell<bool>,
    /// The history is of another text, and goes once the change it is
    /// making is over.
    stale: Cell<bool>,
}

define_class!(
    // SAFETY: NSTextView has no subclassing requirements beyond calling
    // super initializers (done in `new`); `AluTextView` has no `Drop` impl.
    #[unsafe(super = NSTextView)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumTextView"]
    #[ivars = AluTextViewIvars]
    /// The text view of a text area, and each window's field editor for
    /// text and number inputs. It observes the input method's calls, so a
    /// held `Text` is settled the moment the composition ends, committed
    /// or cancelled, without waiting for the next edit or for focus loss.
    /// A text area's Tab moves the focus unless `TextTabKey` says otherwise,
    /// where AppKit's own text view types a tab.
    pub(super) struct AluTextView;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for AluTextView {}

    impl AluTextView {
        // Asked before every edit of the user's, typed or not: a drop,
        // dictation or an assistive app's edit needs no key window.
        // SAFETY: overrides the NSTextView method with the same signature.
        #[unsafe(method(shouldChangeTextInRange:replacementString:))]
        fn should_change_text(&self, range: NSRange, replacement: Option<&NSString>) -> bool {
            let refused = self
                .ivars()
                .shared
                .upgrade()
                .is_some_and(|shared| shared.refuse_input(self.window()));
            // SAFETY: the superclass implementation, same arguments.
            !refused && unsafe {
                msg_send![super(self), shouldChangeTextInRange: range, replacementString: replacement]
            }
        }

        // Tab, once the input method, the shortcuts and the menus have left
        // it. `sender` is not used, so an assistive app may send it too.
        // SAFETY: overrides the NSResponder method with the same signature.
        #[unsafe(method(insertTab:))]
        fn insert_tab(&self, sender: Option<&AnyObject>) {
            if self.leaves_by_tab() {
                self.leave(true);
            } else {
                // SAFETY: the superclass implementation, same arguments.
                let _: () = unsafe { msg_send![super(self), insertTab: sender] };
            }
        }

        // SAFETY: as above.
        #[unsafe(method(insertBacktab:))]
        fn insert_backtab(&self, sender: Option<&AnyObject>) {
            if self.leaves_by_tab() {
                self.leave(false);
            } else {
                // SAFETY: the superclass implementation, same arguments.
                let _: () = unsafe { msg_send![super(self), insertBacktab: sender] };
            }
        }

        // SAFETY: overrides the NSTextInputClient method with the same
        // signature.
        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        fn set_marked_text(&self, string: &AnyObject, selected: NSRange, replacement: NSRange) {
            self.input_call(InputKind::SetMarked, || {
                // SAFETY: the superclass implementation, same arguments.
                let _: () = unsafe {
                    msg_send![super(self), setMarkedText: string, selectedRange: selected, replacementRange: replacement]
                };
            });
        }

        // SAFETY: as above.
        #[unsafe(method(unmarkText))]
        fn unmark_text(&self) {
            self.input_call(InputKind::Unmark, || {
                // SAFETY: the superclass implementation, no arguments.
                let _: () = unsafe { msg_send![super(self), unmarkText] };
            });
        }

        // SAFETY: as above.
        #[unsafe(method(insertText:replacementRange:))]
        fn insert_text(&self, string: &AnyObject, replacement: NSRange) {
            self.input_call(InputKind::Insert, || {
                // SAFETY: the superclass implementation, same arguments.
                let _: () = unsafe { msg_send![super(self), insertText: string, replacementRange: replacement] };
            });
        }
    }
);

struct TextHistoryIvars {
    view: ObjcWeak<AluTextView>,
}

define_class!(
    // SAFETY: NSUndoManager has no subclassing requirements; `TextHistory`
    // has no `Drop` impl.
    #[unsafe(super = NSUndoManager)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumTextHistory"]
    #[ivars = TextHistoryIvars]
    /// A text area's undo manager. AppKit sends no `textDidChange:` for what
    /// is undone in a text view that is not being edited; this one does.
    struct TextHistory;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for TextHistory {}

    impl TextHistory {
        // SAFETY: overrides the NSUndoManager method with the same signature.
        #[unsafe(method(undoNestedGroup))]
        fn undo_nested_group(&self) {
            // SAFETY: the superclass implementation, no arguments.
            self.telling(|| unsafe { msg_send![super(self), undoNestedGroup] });
        }

        // SAFETY: as above.
        #[unsafe(method(redo))]
        fn redo(&self) {
            // SAFETY: the superclass implementation, no arguments.
            self.telling(|| unsafe { msg_send![super(self), redo] });
        }
    }
);

impl TextHistory {
    fn new(view: &AluTextView) -> Retained<Self> {
        let this = Self::alloc(view.mtm()).set_ivars(TextHistoryIvars {
            view: ObjcWeak::new(view),
        });
        // SAFETY: `NSUndoManager`'s initializer, called on an allocated
        // instance with initialized ivars.
        unsafe { msg_send![super(this), init] }
    }

    /// Run `change`, AppKit's undo or redo, and tell the text view's delegate
    /// of it when AppKit has not.
    fn telling(&self, change: impl FnOnce()) {
        let Some(view) = self.ivars().view.load() else {
            return change();
        };
        let before = view.string().to_string();
        view.ivars().told.set(false);
        change();
        let missed = !view.ivars().told.get() && view.string().to_string() != before;
        if let Some(delegate) = view.delegate().filter(|_| missed) {
            // SAFETY: the notification's name and object are those of the one
            // AppKit sends.
            let notification = unsafe {
                NSNotification::notificationWithName_object(
                    NSTextDidChangeNotification,
                    Some(&view),
                )
            };
            delegate.textDidChange(&notification);
        }
        if view.ivars().stale.get() {
            view.forget_history();
        }
    }
}

impl AluTextView {
    pub(super) fn new(mtm: MainThreadMarker, shared: Weak<Shared>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(AluTextViewIvars {
            shared,
            tab_key: Cell::default(),
            history: OnceCell::new(),
            told: Cell::new(false),
            stale: Cell::new(false),
        });
        // SAFETY: `NSTextView`'s designated initializer, called on an
        // allocated instance with initialized ivars.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    /// A text area's own undo manager; `None` in a field editor, whose edits
    /// the window's has until the field loses the focus. A text area's stay
    /// for as long as it lives, and in the window's any Undo in the window
    /// would take them back: one behind a dialog, or in another field.
    pub(super) fn history(&self) -> Option<Retained<NSUndoManager>> {
        if self.isFieldEditor() {
            return None;
        }
        let new = || TextHistory::new(self).into_super();
        Some(self.ivars().history.get_or_init(new).clone())
    }

    /// The app has set the text. AppKit's edits are positions in the text
    /// before: undoing one would fail with an exception, or change some
    /// other place.
    fn forget_history(&self) {
        let Some(history) = self.ivars().history.get() else {
            return;
        };
        let busy = history.isUndoing() || history.isRedoing();
        self.ivars().stale.set(busy);
        if !busy {
            self.breakUndoCoalescing();
            history.removeAllActions();
        }
    }

    /// The delegate has heard of a change (see [`TextHistory`]).
    pub(super) fn told(&self) {
        self.ivars().told.set(true);
    }

    /// What Tab does here; `None` in a field editor, whose Tab is AppKit's.
    pub(super) fn tab_key(&self) -> Option<TextTabKey> {
        (!self.isFieldEditor()).then(|| self.ivars().tab_key.get())
    }

    /// Whether a Tab that reached the view moves the focus.
    fn leaves_by_tab(&self) -> bool {
        self.tab_key().is_some_and(|tab| {
            let press = tab.press(Key::Tab, Modifiers::NONE, self.isEditable());
            press != Some(TextTabPress::Types)
        })
    }

    /// Move the focus to the control after this one, or before it.
    fn leave(&self, forward: bool) {
        if let (Some(id), Some(shared)) = (self.widget(), self.ivars().shared.upgrade()) {
            shared.leave(id, forward);
        }
    }

    /// Run the input-method call `f`. The outermost call records the
    /// widget and whether a composition was in progress, and when it
    /// returns settles the composition if it ended (a `setMarkedText:` that
    /// leaves no marked text cancels; `insertText:` and `unmarkText`
    /// commit) and reports the edit, once.
    pub(super) fn input_call(&self, kind: InputKind, f: impl FnOnce()) {
        let me: *const Self = self;
        let scope = enter_call(me.cast(), || InputCall {
            depth: 1,
            view: me.cast(),
            kind,
            was_composing: self.hasMarkedText(),
            widget: self.widget(),
            search: self.search_field(),
            edited: false,
        });
        f();
        let CallScope::Outer(guard) = scope else {
            return;
        };
        let Some(call) = guard.finish() else {
            return;
        };
        let ended = call.was_composing && !self.hasMarkedText();
        if ended {
            DISABLING.with(|d| {
                if let Some(d) = d.borrow_mut().as_mut().filter(|d| d.editor == me.cast()) {
                    d.left = Some(self.string().to_string());
                }
            });
        }
        if let Some((toolbar, item)) = call.search {
            toolbar.input_call_ended(item, ended && call.kind == InputKind::SetMarked);
            return;
        }
        let (Some(id), Some(shared)) = (call.widget, self.ivars().shared.upgrade()) else {
            return;
        };
        // A `Text` held during the call settles now: a commit (or a plain
        // edit) wins over it, a cancel applies it. While a composition is
        // still in progress it waits for that instead.
        let how = match call.kind {
            InputKind::SetMarked if ended => CompositionEnd::Cancelled,
            _ => CompositionEnd::Committed,
        };
        if ended && shared.note_ended_composition(id, how) {
            return;
        }
        shared.input_call_ended(id, call.kind, how, ended, call.edited);
    }

    /// The field being disabled, if this view, as the field editor, composes
    /// in it.
    fn disabling(&self) -> Option<Disabling> {
        let me: *const Self = self;
        DISABLING.with(|d| {
            let disabling = d.borrow();
            let call = disabling.as_ref().filter(|call| call.editor == me.cast())?;
            Some(call.field.clone())
        })
    }

    /// The toolbar search field this view, as the field editor, edits.
    fn search_field(&self) -> Option<SearchField> {
        match self.disabling() {
            Some(Disabling::Search(field)) => return Some(field),
            Some(Disabling::Widget(_)) => return None,
            None => {}
        }
        // SAFETY: `delegate` returns the text view's delegate or nil.
        let field: Option<Retained<AnyObject>> = unsafe { msg_send![self, delegate] };
        let field = field?.downcast::<NSSearchField>().ok()?;
        // SAFETY: as above, the field's.
        let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![&*field, delegate] };
        let toolbar = delegate?.downcast::<ToolbarDelegate>().ok()?;
        Some((toolbar, ToolbarItemId(field.tag() as u64)))
    }

    /// The widget this view edits: itself (a text area) or, for the field
    /// editor, the field it is editing, which is its delegate, or the one
    /// being disabled.
    fn widget(&self) -> Option<WidgetId> {
        let shared = self.ivars().shared.upgrade()?;
        let mut pointers = vec![self as *const Self as usize];
        // SAFETY: `delegate` returns the text view's delegate or nil.
        let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![self, delegate] };
        if let Some(delegate) = delegate {
            pointers.push(Retained::as_ptr(&delegate) as usize);
        }
        if let Some(Disabling::Widget(field)) = self.disabling() {
            pointers.push(field);
        }
        let st = shared.state.try_borrow().ok()?;
        pointers
            .iter()
            .find_map(|pointer| st.widget_by_ptr.get(pointer).copied())
    }
}

impl Shared {
    /// The composition in text widget `id` ended. While a batch is applied,
    /// note it for [`Self::settle_ended_compositions`] and return true.
    fn note_ended_composition(&self, id: WidgetId, how: CompositionEnd) -> bool {
        if !self.state.try_borrow().is_ok_and(|st| st.applying) {
            return false;
        }
        let mut ended = self.ended_compositions.borrow_mut();
        ended.retain(|other| other.id != id);
        ended.push(EndedComposition { id, how });
        true
    }

    /// Whether a composition in text widget `id` ended in the batch being
    /// applied. The app has not heard of the text yet, so a write in the
    /// rest of the batch is held, as one during the composition is.
    pub(super) fn composition_ended_in_batch(&self, id: WidgetId) -> bool {
        self.ended_compositions
            .borrow()
            .iter()
            .any(|ended| ended.id == id)
    }

    /// The batch is applied: report the compositions that ended in it, as
    /// [`Self::input_call_ended`] would have. What the user composed was
    /// taken before the batch, so it is reported also when the batch
    /// disabled the field, or shows an alert that blocks the window.
    pub(super) fn settle_ended_compositions(self: &Rc<Self>) {
        for EndedComposition { id, how } in self.ended_compositions.take() {
            let event = {
                let mut st = self.state.borrow_mut();
                // (Gone in the same batch, perhaps.)
                let Some(entry) = st.widgets.get_mut(&id) else {
                    continue;
                };
                if is_composing(&entry.widget) {
                    continue; // composing again: that one's end settles it
                }
                let settled = settle_composition(entry);
                let Some(text) = native_text(&entry.widget) else {
                    continue;
                };
                edit_event(id, text, settled, how == CompositionEnd::Cancelled)
            };
            self.dispatch(event);
        }
    }

    /// An input-method call on text widget `id` returned. While marked
    /// text remains, report the provisional text with `composing: true`
    /// (every call that set marked text, or edited the text). Otherwise
    /// discard a `Text` held during the call or the composition it ended
    /// (see [`settle_composition`]) and report the edit: always when a
    /// composition `ended` (with `cancelled` when `how` says so), else when
    /// the call edited the text or dropped a held write. When a
    /// composition ended, apply what waited for it.
    pub(super) fn input_call_ended(
        self: &Rc<Self>,
        id: WidgetId,
        kind: InputKind,
        how: CompositionEnd,
        ended: bool,
        edited: bool,
    ) {
        let event = {
            let Ok(mut st) = self.state.try_borrow_mut() else {
                return;
            };
            if st.applying {
                return;
            }
            let Some(entry) = st.widgets.get_mut(&id) else {
                return;
            };
            if is_composing(&entry.widget) {
                live_text(&entry.widget)
                    .filter(|_| edited || kind == InputKind::SetMarked)
                    .map(|text| Event::TextEdited(TextEdit::new(id, text).composing(true)))
            } else {
                let settled = settle_composition(entry);
                native_text(&entry.widget)
                    .filter(|_| ended || edited || settled.is_some())
                    .map(|text| {
                        edit_event(id, text, settled, ended && how == CompositionEnd::Cancelled)
                    })
            }
        };
        if let Some(event) = event {
            self.dispatch(event);
        }
        if ended {
            self.apply_pending_materials();
        }
    }

    /// Apply the `Material`s surfaces held while a child composed, where
    /// the composition is over. Each surface checks its own content, so a
    /// composing child that was removed releases its parent's material.
    pub(super) fn apply_pending_materials(&self) {
        if !self.materials_held.get() {
            return;
        }
        let surfaces: Vec<_> = match self.state.try_borrow() {
            Ok(st) => st
                .widgets
                .values()
                .filter_map(|entry| match &entry.widget {
                    NativeWidget::Surface(view) => Some(view.clone()),
                    _ => None,
                })
                .collect(),
            Err(_) => return,
        };
        let mut held = false;
        for surface in surfaces {
            held |= !surface.apply_pending_material();
        }
        self.materials_held.set(held);
    }
}

/// How much further AppKit insets a label's text on each side when it is
/// centred: 2pt on macOS 26 and 27, on top of the 2pt every label has.
/// Measured once, from AppKit's own label, as it is not documented.
fn centred_extra(mtm: MainThreadMarker) -> f64 {
    thread_local!(static EXTRA: Cell<Option<f64>> = const { Cell::new(None) });
    if let Some(extra) = EXTRA.get() {
        return extra;
    }
    let label = NSTextField::labelWithString(ns_string!("Measure"), mtm);
    let width = |align| {
        label.setAlignment(align);
        label.cell().map_or(0.0, |cell| cell.cellSize().width)
    };
    let extra = ((width(NSTextAlignment::Center) - width(NSTextAlignment::Natural)) / 2.0).max(0.0);
    EXTRA.set(Some(extra));
    extra
}

define_class!(
    // SAFETY: NSTextFieldCell has no subclassing requirements; no `Drop`
    // impl.
    #[unsafe(super = NSTextFieldCell)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumLabelCell"]
    /// A label's cell, which gives centred text the room every other
    /// alignment has. The core lays a label out at its measured text plus
    /// one inset, whatever the alignment, and AppKit insets centred text
    /// further ([`centred_extra`]): without this it would wrap, clip or
    /// truncate that much too early, and lose its last word.
    struct LabelCell;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for LabelCell {}

    impl LabelCell {
        // SAFETY: overrides NSCell's method with the same signature.
        #[unsafe(method(drawingRectForBounds:))]
        fn drawing_rect_for_bounds(&self, bounds: NSRect) -> NSRect {
            // SAFETY: the superclass implementation, same argument.
            let rect: NSRect = unsafe { msg_send![super(self), drawingRectForBounds: bounds] };
            widened(rect, self.extra())
        }

        // SAFETY: overrides NSCell's method with the same signature.
        #[unsafe(method(cellSizeForBounds:))]
        fn cell_size_for_bounds(&self, bounds: NSRect) -> NSSize {
            let extra = self.extra();
            // SAFETY: the superclass implementation, same argument type.
            let size: NSSize = unsafe {
                msg_send![super(self), cellSizeForBounds: widened(bounds, extra)]
            };
            NSSize::new((size.width - 2.0 * extra).max(0.0), size.height)
        }

        // The field editor that shows a selectable label's selection lies
        // over the text: it needs the same room, or its lines break
        // elsewhere than the label's.
        // SAFETY: overrides NSCell's method with the same signature.
        #[unsafe(method(selectWithFrame:inView:editor:delegate:start:length:))]
        fn select_with_frame(
            &self,
            frame: NSRect,
            view: &NSView,
            editor: &NSText,
            delegate: Option<&AnyObject>,
            start: isize,
            length: isize,
        ) {
            let frame = widened(frame, self.extra());
            // SAFETY: the superclass implementation, same arguments.
            unsafe {
                msg_send![
                    super(self),
                    selectWithFrame: frame,
                    inView: view,
                    editor: editor,
                    delegate: delegate,
                    start: start,
                    length: length
                ]
            }
        }

        // SAFETY: overrides NSCell's method with the same signature.
        #[unsafe(method(editWithFrame:inView:editor:delegate:event:))]
        fn edit_with_frame(
            &self,
            frame: NSRect,
            view: &NSView,
            editor: &NSText,
            delegate: Option<&AnyObject>,
            event: Option<&NSEvent>,
        ) {
            let frame = widened(frame, self.extra());
            // SAFETY: the superclass implementation, same arguments.
            unsafe {
                msg_send![
                    super(self),
                    editWithFrame: frame,
                    inView: view,
                    editor: editor,
                    delegate: delegate,
                    event: event
                ]
            }
        }
    }
);

impl LabelCell {
    /// What this cell's alignment insets its text by beyond the others'.
    fn extra(&self) -> f64 {
        if self.alignment() == NSTextAlignment::Center {
            centred_extra(self.mtm())
        } else {
            0.0
        }
    }
}

/// `rect` with `by` more on its left and right.
fn widened(rect: NSRect, by: f64) -> NSRect {
    NSRect::new(
        NSPoint::new(rect.origin.x - by, rect.origin.y),
        NSSize::new(rect.size.width + 2.0 * by, rect.size.height),
    )
}

define_class!(
    // SAFETY: NSTextField has no subclassing requirements; no `Drop` impl.
    #[unsafe(super(NSTextField, NSControl, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumLabel"]
    /// AppKit's label with a [`LabelCell`].
    struct AluLabel;

    impl AluLabel {
        // SAFETY: overrides NSControl's class method; the class returned is
        // an NSTextFieldCell, as NSTextField needs.
        #[unsafe(method(cellClass))]
        fn cell_class() -> Option<&'static AnyClass> {
            Some(LabelCell::class())
        }
    }
);

impl AluLabel {
    /// An empty label. `_mtm`: AppKit views are made on the main thread.
    fn empty(_mtm: MainThreadMarker) -> Retained<NSTextField> {
        // SAFETY: NSTextField's convenience constructor makes an instance
        // of the receiving class.
        unsafe { msg_send![Self::class(), labelWithString: ns_string!("")] }
    }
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

/// A native editor's frame: what `set_native_frame` changes.
pub(super) enum EditorFrame {
    Field(Retained<NSTextField>),
    Area(Retained<NSScrollView>, Retained<NSTextView>),
}

impl EditorFrame {
    /// The frame parts of `widget`, if it is a native editor.
    pub(super) fn of(widget: &NativeWidget) -> Option<Self> {
        match widget {
            NativeWidget::TextInput(field) | NativeWidget::NumberInput { field, .. } => {
                Some(Self::Field(field.clone()))
            }
            NativeWidget::SecureInput(field) => {
                Some(Self::Field(Retained::into_super(field.clone())))
            }
            NativeWidget::TextArea { scroll, text, .. } => {
                Some(Self::Area(scroll.clone(), text.clone()))
            }
            _ => None,
        }
    }

    /// Whether the editor draws its own frame. Inside field chrome (a
    /// surface that paints a field's look, `SurfaceView::
    /// paints_field_chrome`) it draws none: no bezel and no background of
    /// its own for a text field, no border and no background for a text
    /// area's scroll view and text. Anywhere else it keeps the native
    /// frame it was created with.
    pub(super) fn set_framed(&self, framed: bool) {
        match self {
            Self::Field(field) => {
                if field.isBezeled() != framed || field.drawsBackground() != framed {
                    field.setBordered(false);
                    field.setBezeled(framed);
                    field.setDrawsBackground(framed);
                }
            }
            Self::Area(scroll, text) => {
                scroll.setBorderType(if framed {
                    objc2_app_kit::NSBorderType::BezelBorder
                } else {
                    objc2_app_kit::NSBorderType::NoBorder
                });
                scroll.setDrawsBackground(framed);
                text.setDrawsBackground(framed);
            }
        }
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

/// `Prop::Borderless`: a plain editor, its text on the content behind it.
/// It draws no frame ([`EditorFrame::set_framed`]: a field neither
/// bezelled nor bordered, without a background; a text area's scroll view
/// without a border, and no backgrounds) wherever it is, and a field shows
/// focus by its caret alone (no focus ring), as a note's title in Notes.
/// The entry remembers it, so field chrome never frames it again
/// (`refresh_field_chrome`).
fn set_borderless(entry: &mut WidgetEntry, borderless: bool) {
    entry.borderless = borderless;
    let Some(editor) = EditorFrame::of(&entry.widget) else {
        return;
    };
    editor.set_framed(!borderless);
    if let EditorFrame::Field(field) = &editor {
        field.setFocusRingType(if borderless {
            NSFocusRingType::None
        } else {
            NSFocusRingType::Default
        });
    }
}

impl super::app::Shared {
    /// Decide again whether the editors directly inside surface `id` draw
    /// their own frame, after a prop that makes it field chrome (or stops
    /// it being so) changed (`EditorFrame::set_framed`).
    pub(super) fn refresh_field_chrome(&self, id: aluminium_core::protocol::WidgetId) {
        let (chrome, editors) = {
            let st = self.state.borrow();
            let Some(NativeWidget::Surface(surface)) = st.widgets.get(&id).map(|e| &e.widget)
            else {
                return;
            };
            let content = surface.content();
            let children: Vec<usize> = content
                .subviews()
                .iter()
                .map(|v| &*v as *const objc2_app_kit::NSView as usize)
                .collect();
            let editors: Vec<EditorFrame> = st
                .widgets
                .values()
                .filter(|e| children.contains(&(e.view() as *const objc2_app_kit::NSView as usize)))
                // A borderless editor draws no frame anywhere.
                .filter(|e| !e.borderless)
                .filter_map(|e| EditorFrame::of(&e.widget))
                .collect();
            (surface.paints_field_chrome(), editors)
        };
        for editor in editors {
            editor.set_framed(!chrome);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in for a text view's address; never dereferenced.
    fn view(n: usize) -> *const () {
        std::ptr::without_provenance(n)
    }

    fn record(n: usize) -> InputCall {
        InputCall {
            depth: 1,
            view: view(n),
            kind: InputKind::Insert,
            was_composing: false,
            search: None,
            widget: Some(WidgetId(7)),
            edited: false,
        }
    }

    fn depth() -> Option<u32> {
        CALL.with(|call| call.borrow().as_ref().map(|call| call.depth))
    }

    /// A panic inside a nested or outermost call leaves the call as a
    /// normal return would: the depth drops back, and the outermost call's
    /// record goes, so later calls are not taken for nested ones and
    /// programmatic text is not held forever.
    #[test]
    fn a_panic_inside_an_input_call_leaves_it() {
        let outer = enter_call(view(1), || record(1));
        assert_eq!(depth(), Some(1));
        assert!(in_input_call(WidgetId(7)));
        let caught = std::panic::catch_unwind(|| {
            let _nested = enter_call(view(1), || unreachable!("nested"));
            assert_eq!(depth(), Some(2));
            panic!("injected");
        });
        assert!(caught.is_err());
        assert_eq!(depth(), Some(1), "the nested level was left");
        drop(outer);

        let caught = std::panic::catch_unwind(|| {
            let _outer = enter_call(view(1), || record(1));
            let _nested = enter_call(view(1), || unreachable!("nested"));
            panic!("injected");
        });
        assert!(caught.is_err());
        assert_eq!(depth(), None, "the outermost call was left");
        assert!(!in_input_call(WidgetId(7)));
    }

    /// A call on another view inside one in progress keeps its own record,
    /// and leaving it restores the enclosing call's.
    #[test]
    fn a_call_on_another_view_restores_the_enclosing_one() {
        let outer = enter_call(view(1), || record(1));
        let CallScope::Outer(inner) = enter_call(view(2), || record(2)) else {
            panic!("a call on another view is outermost");
        };
        assert_eq!(inner.finish().map(|call| call.view as usize), Some(2));
        assert_eq!(depth(), Some(1));
        let CallScope::Outer(outer) = outer else {
            panic!("the first call is outermost");
        };
        assert_eq!(outer.finish().map(|call| call.view as usize), Some(1));
        assert_eq!(depth(), None);
    }
}
