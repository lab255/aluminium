//! The native widget handle: creation, prop dispatch, and destruction.
//!
//! Each widget family's module creates its controls and applies the props
//! specific to it. This module holds what crosses families: the handle enum,
//! parenting, `Enabled`, and fonts.

use std::rc::Rc;

use aluminium_core::protocol::{
    ButtonRole, ButtonStyle, ControlSize, NativeParent, PointerMask, Prop, Shortcut, WidgetId,
    WidgetKind,
};
use aluminium_core::style::DEFAULT_FONT_SIZE;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{sel, Message};
use objc2_app_kit::{
    NSAccessibility, NSBox, NSButton, NSControl, NSControlSize, NSPopUpButton, NSProgressIndicator,
    NSScrollView, NSSecureTextField, NSStepper, NSTextField, NSTextView, NSView,
    NSWindowOrderingMode,
};
use objc2_foundation::NSArray;

use super::app::Shared;
use super::image::ImageView;
use super::surface::SurfaceView;
use super::violation;
use super::window::FlippedView;
use super::{button, choice, container, image, range, surface, text};
use crate::measure::system_font;

/// A native widget handle, one variant per [`WidgetKind`].
pub(super) enum NativeWidget {
    Label(Retained<NSTextField>),
    Button(Retained<NSButton>),
    TextInput(Retained<NSTextField>),
    SecureInput(Retained<NSSecureTextField>),
    Checkbox(Retained<NSButton>),
    Slider(Retained<super::range::AluSlider>),
    Scroll {
        scroll: Retained<NSScrollView>,
        /// Flipped document view that scroll children are parented into.
        content: Retained<FlippedView>,
    },
    TextArea {
        /// The enclosing scroll view; this is the frame target.
        scroll: Retained<NSScrollView>,
        /// The editable document view; this is the event source.
        text: Retained<NSTextView>,
    },
    /// Plain layer-backed view; the backing layer's `contentsGravity`
    /// implements all three [`ImageFit`](aluminium_core::ImageFit) modes
    /// (see [`image::backing_layer`]).
    Image(Retained<ImageView>),
    ProgressBar(Retained<NSProgressIndicator>),
    Select(Retained<NSPopUpButton>),
    Switch(button::Switch),
    RadioGroup {
        /// Dedicated per-group container sized to the frame; the rows are
        /// placed inside it mechanically (see [`choice::layout_radio_rows`]).
        container: Retained<FlippedView>,
        /// One radio-style `NSButton` per item, rebuilt by `Prop::Items`.
        buttons: Vec<Retained<NSButton>>,
        /// Owner-managed selection: the group always has one, per the
        /// contract, and AppKit's same-superview auto-grouping is not
        /// relied on.
        selected: usize,
        /// Carries `Prop::Enabled` onto rows a later `Items` creates.
        enabled: bool,
        /// Target for the rows' `aluRadio:` action; rows are created at
        /// `Items` time, long after `create_widget`'s delegate borrow ends.
        target: Retained<super::delegate::AluDelegate>,
    },
    NumberInput {
        /// Frame target holding the field + stepper composite.
        container: Retained<FlippedView>,
        /// The editable half; commits arrive via `controlTextDidEndEditing:`.
        field: Retained<NSTextField>,
        /// The arrow half; steps and clamps natively, sends `aluStep:`.
        stepper: Retained<NSStepper>,
        /// Last committed value: the revert target for unparsable edits and
        /// the dedupe reference for no-op commits.
        value: f64,
    },
    Divider(Retained<NSBox>),
    /// Stand-in for a widget kind this backend does not implement: an empty
    /// view, so frames, props and destroy for its id stay valid.
    Placeholder(Retained<NSView>),
    /// `Shape`: a view backed by a `CAShapeLayer` (`shape.rs`).
    Shape(Retained<super::shape::ShapeView>),
    /// Background, border, material and pointer state live on the view
    /// (see [`SurfaceView`]), which re-resolves its colours per appearance.
    Surface(Retained<SurfaceView>),
    /// `WKWebView` and its navigation state (`web_view.rs`).
    WebView(Box<super::web_view::WebView>),
    /// A read-only text view in a scroll view (`log_view.rs`).
    LogView(Box<super::log_view::LogView>),
    /// A terminal's cells in a scroll view (`cell_grid.rs`, W6-E).
    CellGrid(Box<super::cell_grid::CellGrid>),
    /// A view-based `NSTableView` in a scroll view (`table/`, W6-G).
    Table(Box<super::table::Table>),
    /// `NSDatePicker` (`pickers.rs`, W6-K3).
    DatePicker(Retained<super::pickers::AluDatePicker>),
    /// `NSColorWell` (`pickers.rs`, W6-K3).
    ColorWell(Retained<super::pickers::AluColorWell>),
    /// `SplitView`: an `NSSplitView` holding one container per pane
    /// (`split.rs`).
    SplitView(Retained<super::split::AluSplitView>),
}

pub(super) struct WidgetEntry {
    pub(super) kind: WidgetKind,
    pub(super) widget: NativeWidget,
    /// Current font parameters, so `FontSize`, `Bold` and `FontWeight`
    /// compose (the later of `Bold` and `FontWeight` wins).
    pub(super) font_size: f32,
    pub(super) weight: aluminium_core::FontWeight,
    /// A label's `LineHeight` multiple (`text::apply_line_height`).
    pub(super) line_height: Option<f32>,
    pub(super) family: aluminium_core::FontFamily,
    /// `Prop::Figures`: proportional or tabular digits.
    pub(super) figures: aluminium_core::Figures,
    /// A programmatic `Text` that arrived while an input method was
    /// composing in this text input, secure input or text area. Writing it
    /// then would destroy the composition, so it waits for the composition
    /// to end (see `text::settle_composition`).
    pub(super) deferred_text: Option<String>,
    /// An `AccessibilityHelp` is set. AppKit reports a view's tooltip as
    /// its help when it has none, so the AX dump needs to know which help
    /// is the app's own.
    pub(super) has_a11y_help: bool,
    /// `Prop::Tooltip`, kept so a radio group's rebuilt rows get it too.
    pub(super) tooltip: Option<String>,
    /// `Prop::AccessibilityHidden`, kept for the same reason.
    pub(super) a11y_hidden: bool,
    /// A button's `KeyEquivalent` and `ButtonRole`, resolved by the
    /// window's keyboard dispatch (`keyboard.rs`).
    pub(super) key_equivalent: Option<Shortcut>,
    pub(super) button_role: ButtonRole,
    pub(super) button_style: ButtonStyle,
    /// `ControlSize`, kept so a radio group's rebuilt rows get it too.
    pub(super) control_size: ControlSize,
    /// A label's `Wrap`, `LineLimit` and `Truncation`, which together
    /// decide its line-break mode (`text::apply_lines`).
    pub(super) lines: text::Lines,
    /// `Prop::ContextMenu`: a secondary click asks the core for a menu
    /// (see `context_menu.rs`).
    pub(super) context_menu: bool,
    /// `Prop::PointerEvents` (surfaces and shapes; see `pointer.rs`).
    pub(super) pointer_mask: PointerMask,
    /// `Prop::Cursor`: the tracking area that sets it.
    pub(super) cursor: Option<super::pointer::CursorArea>,
    /// The batch that gave the widget its first frame: later frames may
    /// animate (`animation.rs`).
    pub(super) first_frame: Option<u64>,
    /// `Prop::Borderless`: an editor that draws no frame anywhere, field
    /// chrome or not (`text::set_borderless`).
    pub(super) borderless: bool,
}

impl WidgetEntry {
    /// The outermost view for this widget (frame target, superview child).
    pub(super) fn view(&self) -> &NSView {
        match &self.widget {
            NativeWidget::Label(field) | NativeWidget::TextInput(field) => field,
            NativeWidget::SecureInput(field) => field,
            NativeWidget::Button(button) | NativeWidget::Checkbox(button) => button,
            NativeWidget::Slider(slider) => slider,
            NativeWidget::Scroll { scroll, .. } | NativeWidget::TextArea { scroll, .. } => scroll,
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
            NativeWidget::LogView(log) => &log.scroll,
            NativeWidget::CellGrid(grid) => &grid.scroll,
            NativeWidget::Table(table) => &table.scroll,
            NativeWidget::DatePicker(picker) => picker,
            NativeWidget::ColorWell(well) => well,
            NativeWidget::SplitView(split) => split,
        }
    }

    /// The widget as an `NSControl`, when it is one. Composites return
    /// `None` — their `Enabled` and font handling address each half
    /// explicitly.
    pub(super) fn control(&self) -> Option<&NSControl> {
        match &self.widget {
            NativeWidget::Label(field) | NativeWidget::TextInput(field) => Some(field),
            NativeWidget::SecureInput(field) => Some(field),
            NativeWidget::Button(button) | NativeWidget::Checkbox(button) => Some(button),
            NativeWidget::Slider(slider) => Some(slider),
            NativeWidget::Select(popup) => Some(popup),
            NativeWidget::Switch(switch) => Some(switch),
            NativeWidget::DatePicker(picker) => Some(picker),
            NativeWidget::ColorWell(well) => Some(well),
            NativeWidget::Scroll { .. }
            | NativeWidget::TextArea { .. }
            | NativeWidget::Image(_)
            | NativeWidget::ProgressBar(_)
            | NativeWidget::RadioGroup { .. }
            | NativeWidget::NumberInput { .. }
            | NativeWidget::Divider(_) => None,
            NativeWidget::WebView(_) | NativeWidget::LogView(_) | NativeWidget::CellGrid(_) => None,
            NativeWidget::Table(_) => None,
            NativeWidget::Surface(_)
            | NativeWidget::Placeholder(_)
            | NativeWidget::Shape(_)
            | NativeWidget::SplitView(_) => None,
        }
    }

    /// The views whose pointers identify this widget in callbacks: the
    /// control itself for target/action senders and text-field
    /// notifications, the text area's inner text view for `textDidChange:`
    /// (the notification object is the document view, not the enclosing
    /// scroll view), the radio group's container (row buttons come and go
    /// with `Items`, so `aluRadio:` resolves the sender through its
    /// superview instead), and both halves of the number composite (the
    /// stepper sends `aluStep:`; the field posts end-editing
    /// notifications). Empty for widgets that emit no events.
    pub(super) fn event_sources(&self) -> Vec<&NSView> {
        match &self.widget {
            NativeWidget::TextArea { text, .. } => vec![text.as_ref()],
            NativeWidget::RadioGroup { container, .. } => {
                let container: &NSView = container;
                vec![container]
            }
            NativeWidget::NumberInput { field, stepper, .. } => {
                vec![field.as_ref(), stepper.as_ref()]
            }
            NativeWidget::Scroll { .. }
            | NativeWidget::Image(_)
            | NativeWidget::ProgressBar(_)
            | NativeWidget::Divider(_) => Vec::new(),
            NativeWidget::Surface(_) | NativeWidget::SplitView(_) => Vec::new(),
            _ => self
                .control()
                .map(|control| control.as_ref())
                .into_iter()
                .collect(),
        }
    }
}

impl Shared {
    pub(super) fn create_widget(
        self: &Rc<Self>,
        id: WidgetId,
        kind: WidgetKind,
        parent: NativeParent,
        props: Vec<Prop>,
        before: Option<WidgetId>,
    ) {
        let (mtm, delegate) = {
            let st = self.state.borrow();
            (st.mtm, st.delegate.clone())
        };
        let Some(delegate) = delegate else {
            violation(format_args!("Create {id} before delegate installation"));
            return;
        };
        let target: &AnyObject = &delegate;
        let action = Some(sel!(aluAction:));

        let widget = match kind {
            WidgetKind::Label => text::create_label(mtm, id),
            WidgetKind::Button => button::create_button(mtm, target, action),
            WidgetKind::TextInput => text::create_text_input(mtm, &delegate, target, action),
            WidgetKind::SecureInput => text::create_secure_input(mtm, &delegate, target, action),
            WidgetKind::Checkbox => button::create_checkbox(mtm, target, action),
            WidgetKind::Slider => range::create_slider(mtm, target, action),
            WidgetKind::Scroll => container::create_scroll(mtm),
            WidgetKind::TextArea => text::create_text_area(mtm, Rc::downgrade(self), &delegate),
            WidgetKind::Image => image::create_image(mtm),
            WidgetKind::ProgressBar => range::create_progress_bar(mtm),
            WidgetKind::Select => choice::create_select(mtm, target, action),
            WidgetKind::Switch => button::create_switch(mtm, target, action),
            WidgetKind::RadioGroup => choice::create_radio_group(mtm, &delegate),
            WidgetKind::NumberInput => range::create_number_input(mtm, &delegate, target),
            WidgetKind::Divider => container::create_divider(mtm),
            WidgetKind::Surface => surface::create_surface(mtm, Rc::downgrade(self), id),
            WidgetKind::Shape => super::shape::create_shape(mtm, Rc::downgrade(self)),
            WidgetKind::WebView => super::web_view::create_web_view(mtm, Rc::downgrade(self), id),
            WidgetKind::LogView => super::log_view::create_log_view(mtm),
            WidgetKind::CellGrid => {
                super::cell_grid::create_cell_grid(mtm, Rc::downgrade(self), id)
            }
            WidgetKind::SplitView => super::split::create_split(mtm, Rc::downgrade(self), id),
            WidgetKind::Table => super::table::create_table(mtm, Rc::downgrade(self), id),
            WidgetKind::DatePicker => super::pickers::create_date_picker(mtm, id, target, action),
            WidgetKind::ColorWell => {
                super::pickers::create_color_well(mtm, Rc::downgrade(self), id, target, action)
            }
            other => {
                // An empty view keeps the id valid for the frames, props and
                // destroy the core will still send for it.
                aluminium_core::unhandled!("appkit", "WidgetKind", &other);
                container::create_placeholder(mtm)
            }
        };

        if let NativeWidget::Scroll { scroll, .. } = &widget {
            super::row_step::observe_clip(&delegate, scroll);
        }

        let mut entry = WidgetEntry {
            kind,
            widget,
            font_size: DEFAULT_FONT_SIZE,
            weight: aluminium_core::FontWeight::REGULAR,
            line_height: None,
            family: aluminium_core::FontFamily::System,
            figures: aluminium_core::Figures::Proportional,
            deferred_text: None,
            has_a11y_help: false,
            tooltip: None,
            a11y_hidden: false,
            key_equivalent: None,
            button_role: ButtonRole::Normal,
            button_style: ButtonStyle::Bordered,
            control_size: ControlSize::Regular,
            lines: text::Lines::default(),
            context_menu: false,
            pointer_mask: PointerMask::NONE,
            cursor: None,
            first_frame: None,
            borderless: false,
        };
        // Match the core's measurement font (system font at the default
        // size) even before any FontSize prop arrives.
        update_font(&mut entry);
        super::a11y::configure(&entry);

        // Resolve the native parent under a short borrow; `addSubview` and
        // the prop setters below run with no borrow held (see the
        // `apply_mutation` invariant).
        enum ParentView {
            Flipped(Retained<FlippedView>),
            Detached,
        }
        // Field chrome draws an editor's frame: the editor draws none
        // (`SurfaceView::paints_field_chrome`; decided again as the
        // surface's props change, `refresh_field_chrome`).
        if let NativeParent::SurfaceContent(surface_id) = parent {
            let chrome = match self
                .state
                .borrow()
                .widgets
                .get(&surface_id)
                .map(|e| &e.widget)
            {
                Some(NativeWidget::Surface(surface)) => surface.paints_field_chrome(),
                _ => false,
            };
            if let Some(editor) = chrome
                .then(|| super::text::EditorFrame::of(&entry.widget))
                .flatten()
            {
                editor.set_framed(false);
            }
        }
        let parent_view = {
            let st = self.state.borrow();
            match parent {
                NativeParent::Window(window) => match st.windows.get(&window) {
                    Some(win) => ParentView::Flipped(win.root.clone()),
                    None => {
                        violation(format_args!("Create {id} in unknown window {window:?}"));
                        return;
                    }
                },
                NativeParent::ScrollContent(scroll_id) => match st.widgets.get(&scroll_id) {
                    Some(WidgetEntry {
                        widget: NativeWidget::Scroll { content, .. },
                        ..
                    }) => ParentView::Flipped(content.clone()),
                    Some(_) => {
                        violation(format_args!("Create {id} parent {scroll_id} not a Scroll"));
                        return;
                    }
                    None => {
                        violation(format_args!("Create {id} in unknown scroll {scroll_id}"));
                        return;
                    }
                },
                NativeParent::SurfaceContent(surface_id) => match st.widgets.get(&surface_id) {
                    Some(WidgetEntry {
                        widget: NativeWidget::Surface(view),
                        ..
                    }) => ParentView::Flipped(view.content()),
                    Some(_) => {
                        violation(format_args!(
                            "Create {id} parent {surface_id} not a Surface"
                        ));
                        return;
                    }
                    None => {
                        violation(format_args!("Create {id} in unknown surface {surface_id}"));
                        return;
                    }
                },
                NativeParent::SplitPane { split, pane } => match st.widgets.get(&split) {
                    Some(WidgetEntry {
                        widget: NativeWidget::SplitView(view),
                        ..
                    }) => match view.panes().get(pane as usize) {
                        Some(container) => ParentView::Flipped(container.clone()),
                        None => {
                            violation(format_args!(
                                "Create {id} in pane {pane} of split view {split}, which has {} panes",
                                view.panes().len()
                            ));
                            return;
                        }
                    },
                    Some(_) => {
                        violation(format_args!("Create {id} parent {split} not a SplitView"));
                        return;
                    }
                    None => {
                        violation(format_args!("Create {id} in unknown split view {split}"));
                        return;
                    }
                },
                // A hosted cell's host, in the table's host layer
                // (`table::Shared::table_host`, W6-G).
                NativeParent::TableCell(key) => match self.table_host(key) {
                    Some(host) => ParentView::Flipped(host),
                    None => {
                        violation(format_args!(
                            "Create {id} in a cell of {}, which is no table",
                            key.table
                        ));
                        return;
                    }
                },
                other => {
                    aluminium_core::unhandled!("appkit", "NativeParent", &other);
                    ParentView::Detached
                }
            }
        };
        // Sibling order is document order: in front of `before`, which the
        // core guarantees is a sibling in the same native parent, or last.
        // AppKit keeps subviews back to front, so "in front of `before` in
        // document order" is directly below it in the subview list.
        let before_view = before.and_then(|before| {
            let st = self.state.borrow();
            let view = st.widgets.get(&before).map(|entry| entry.view().retain());
            if view.is_none() {
                violation(format_args!("Create {id} before unknown widget {before}"));
            }
            view
        });
        match parent_view {
            ParentView::Flipped(view) => match before_view {
                // SAFETY: `superview` is a plain property read on the main thread.
                Some(before) if unsafe { before.superview() }.as_deref() == Some(&**view) => view
                    .addSubview_positioned_relativeTo(
                        entry.view(),
                        NSWindowOrderingMode::Below,
                        Some(&before),
                    ),
                Some(_) => {
                    violation(format_args!(
                        "Create {id} before a widget in another parent"
                    ));
                    view.addSubview(entry.view());
                }
                None => view.addSubview(entry.view()),
            },
            ParentView::Detached => {}
        }
        self.state.borrow_mut().key_loop_dirty = true;
        if props.contains(&Prop::Modal(true)) {
            self.may_be_modal(id);
        }

        // Apply `Range` before `Value` regardless of prop order: AppKit
        // clamps the slider's value to the current min/max.
        for prop in props
            .iter()
            .filter(|p| matches!(p, Prop::Range { .. }))
            .cloned()
        {
            apply_prop(&mut entry, prop);
        }
        for prop in props
            .into_iter()
            .filter(|p| !matches!(p, Prop::Range { .. }))
        {
            apply_prop(&mut entry, prop);
        }

        let mut st = self.state.borrow_mut();
        st.widget_by_view
            .insert(entry.view() as *const NSView as usize, id);
        // Register widgets that emit events for pointer-based dispatch.
        for source in entry.event_sources() {
            st.widget_by_ptr
                .insert(source as *const NSView as *const () as usize, id);
        }
        st.widgets.insert(id, entry);
    }

    pub(super) fn destroy_widget(self: &Rc<Self>, id: WidgetId) {
        // Unregister under the borrow, then release it: removing a focused
        // text field ends its editing session, which can synchronously
        // fire its action. The re-entrant callback must be able to borrow
        // `state`; it then finds the id gone (and `applying` set) and
        // returns.
        let entry = {
            let mut st = self.state.borrow_mut();
            let Some(entry) = st.widgets.remove(&id) else {
                violation(format_args!("Destroy for unknown widget {id}"));
                return;
            };
            // A destroyed widget's focus loss is not reported.
            if st.focused == Some(id) {
                st.focused = None;
            }
            for source in entry.event_sources() {
                st.widget_by_ptr
                    .remove(&(source as *const NSView as *const () as usize));
            }
            st.widget_by_view
                .remove(&(entry.view() as *const NSView as usize));
            entry
        };
        self.modals.borrow_mut().retain(|modal| *modal != id);
        self.context_menu_widget_destroyed(id);
        self.pointer_widget_destroyed(id);
        let mut entry = entry;
        super::pointer::clear_cursor(&mut entry);
        match &mut entry.widget {
            // Detach the delegate so no callbacks arrive for a dead id.
            // SAFETY: clearing the delegate is always valid.
            NativeWidget::TextInput(field) => unsafe { field.setDelegate(None) },
            NativeWidget::SecureInput(field) => unsafe { field.setDelegate(None) },
            NativeWidget::NumberInput { field, .. } => unsafe { field.setDelegate(None) },
            NativeWidget::TextArea { text, .. } => text.setDelegate(None),
            NativeWidget::Surface(view) => view.clear_tracking_area(),
            NativeWidget::WebView(web) => {
                self.cancel_web_panels(id, None);
                web.destroy();
            }
            NativeWidget::ColorWell(well) => well.destroy(),
            _ => {}
        }
        entry.view().removeFromSuperview();
        self.state.borrow_mut().key_loop_dirty = true;
    }

    /// `Reorder`: move a widget within its native parent to sit in front of
    /// `before` in document order (below it in the subview list), or last.
    ///
    /// The subview list is replaced as a whole with `setSubviews:`, which
    /// reorders views that stay in it without removing them from the
    /// window. Removing and re-adding the view would end an edit in
    /// progress and drop keyboard focus, and the contract keeps the
    /// widget's state and focus across a reorder.
    pub(super) fn reorder_widget(self: &Rc<Self>, id: WidgetId, before: Option<WidgetId>) {
        let (view, before_view) = {
            let st = self.state.borrow();
            let Some(entry) = st.widgets.get(&id) else {
                violation(format_args!("Reorder for unknown widget {id}"));
                return;
            };
            let before_view = match before {
                Some(before) => match st.widgets.get(&before) {
                    Some(entry) => Some(entry.view().retain()),
                    None => {
                        violation(format_args!("Reorder {id} before unknown widget {before}"));
                        return;
                    }
                },
                None => None,
            };
            (entry.view().retain(), before_view)
        };
        // SAFETY: `superview` is a plain property read on the main thread.
        let Some(parent) = (unsafe { view.superview() }) else {
            return; // detached (an unknown native parent)
        };
        let mut order: Vec<Retained<NSView>> = parent
            .subviews()
            .iter()
            .filter(|v| !std::ptr::eq(&**v, &*view))
            .collect();
        let at = match &before_view {
            Some(before) => match order.iter().position(|v| std::ptr::eq(&**v, &**before)) {
                Some(at) => at,
                None => {
                    violation(format_args!(
                        "Reorder {id} before a widget in another parent"
                    ));
                    return;
                }
            },
            None => order.len(),
        };
        order.insert(at, view);
        let refs: Vec<&NSView> = order.iter().map(|v| &**v).collect();
        parent.setSubviews(&NSArray::from_slice(&refs));
        self.state.borrow_mut().key_loop_dirty = true;
    }

    /// Re-place the internal children of a composite widget after its frame
    /// changes. Placement is mechanical per the contract, not layout: a
    /// radio group stacks natural-height rows on the core's measured pitch;
    /// a number input puts the stepper at the trailing edge and gives the
    /// field the rest. No-op for every other widget.
    pub(super) fn place_children(self: &Rc<Self>, id: WidgetId) {
        enum Composite {
            Radio(Vec<Retained<NSButton>>),
            Number(
                Retained<FlippedView>,
                Retained<NSTextField>,
                Retained<NSStepper>,
            ),
        }
        // A table's viewport and columns follow its frame (`table/`).
        if let Some(view) = self.table_view(id) {
            super::table::layout(&view);
            return;
        }
        // Handles are cloned out under a short borrow; the AppKit frame
        // work happens after it is released (see `apply_mutation`).
        let composite = {
            let st = self.state.borrow();
            match st.widgets.get(&id).map(|entry| &entry.widget) {
                Some(NativeWidget::RadioGroup { buttons, .. }) => {
                    Some(Composite::Radio(buttons.clone()))
                }
                Some(NativeWidget::NumberInput {
                    container,
                    field,
                    stepper,
                    ..
                }) => Some(Composite::Number(
                    container.clone(),
                    field.clone(),
                    stepper.clone(),
                )),
                _ => None,
            }
        };
        match composite {
            Some(Composite::Radio(buttons)) => choice::layout_radio_rows(&buttons),
            Some(Composite::Number(container, field, stepper)) => {
                range::layout_number_halves(&container, &field, &stepper);
            }
            None => {}
        }
    }
}

/// Apply one property. Props that don't apply to the widget's kind are
/// ignored, per the contract.
///
/// Font and `Enabled` props cross widget families and are handled here;
/// every other known prop goes to the widget's family module, which ignores
/// the ones that do not apply. Unknown props are reported once and ignored.
pub(super) fn apply_prop(entry: &mut WidgetEntry, prop: Prop) {
    if super::a11y::apply_prop(entry, &prop) {
        return;
    }
    // A cell grid's own props, and the font and `Enabled` it handles
    // itself (`cell_grid.rs`).
    if super::cell_grid::apply_prop(entry, &prop) {
        return;
    }
    // A table's own props (`table/`, W6-G).
    if super::table::apply_prop(entry, &prop) {
        return;
    }
    // A picker's own props, and its `Enabled` and `Text` (`pickers.rs`).
    if super::pickers::apply_prop(entry, &prop) {
        return;
    }
    match prop {
        Prop::Enabled(enabled) => apply_enabled(entry, enabled),
        // A surface's text is its value to assistive technology.
        Prop::Text(text) if matches!(entry.widget, NativeWidget::Surface(_)) => {
            if let NativeWidget::Surface(view) = &entry.widget {
                view.set_value_text(text);
            }
        }
        // Hiding a view hides everything parented to it (a surface's or
        // scroll's content) and keeps all native state. Focus leaving a
        // hidden widget is reported after the batch (`Shared::sync_focus`).
        Prop::Hidden(hidden) => {
            if hidden {
                super::pickers::close_calendar_in(entry.view());
            }
            entry.view().setHidden(hidden);
        }
        Prop::KeyEquivalent(shortcut) => entry.key_equivalent = Some(shortcut),
        Prop::ContextMenu(enabled) => entry.context_menu = enabled,
        Prop::PointerEvents(mask) => {
            entry.pointer_mask = mask;
            match &entry.widget {
                NativeWidget::Surface(view) => view.set_pointer_mask(mask),
                NativeWidget::Shape(view) => view.set_pointer_mask(mask),
                _ => {}
            }
        }
        Prop::Cursor(kind) => super::pointer::set_cursor(entry, kind),
        Prop::ButtonRole(role) => {
            entry.button_role = role;
            button::apply_role(entry);
        }
        Prop::ButtonStyle(style) => {
            entry.button_style = style;
            button::apply_style(entry);
        }
        Prop::ControlSize(size) => {
            entry.control_size = size;
            apply_control_size(entry);
        }
        Prop::FontSize(size) => {
            entry.font_size = size;
            update_font(entry);
        }
        Prop::Bold(bold) => {
            if matches!(entry.kind, WidgetKind::Label) {
                entry.weight = if bold {
                    aluminium_core::FontWeight::BOLD
                } else {
                    aluminium_core::FontWeight::REGULAR
                };
                update_font(entry);
            }
        }
        Prop::FontWeight(weight) => {
            if matches!(entry.kind, WidgetKind::Label) {
                entry.weight = weight;
                update_font(entry);
            }
        }
        Prop::LineHeight(multiple) => {
            if matches!(entry.kind, WidgetKind::Label) {
                let was = std::mem::replace(&mut entry.line_height, multiple);
                text::set_line_height(entry, was);
            }
        }
        Prop::FontFamily(family) => {
            // An unknown family keeps the current font rather than
            // falling back to the system font.
            if !crate::measure::supports_family(family) {
                aluminium_core::unhandled!("appkit", "FontFamily", &family);
                return;
            }
            entry.family = family;
            update_font(entry);
        }
        Prop::Figures(figures) => {
            entry.figures = figures;
            update_font(entry);
        }
        prop @ (Prop::Text(_)
        | Prop::LineLimit(_)
        | Prop::Truncation(_)
        | Prop::Selectable(_)
        | Prop::Placeholder(_)
        | Prop::Borderless(_)
        | Prop::TextTabKey(_)
        | Prop::TextColor(_)
        | Prop::Wrap(_)
        | Prop::Align(_)
        | Prop::Checked(_)
        | Prop::Value(_)
        | Prop::Range { .. }
        | Prop::Indeterminate(_)
        | Prop::Step(_)
        | Prop::Items(_)
        | Prop::Selected(_)
        | Prop::Source(_)
        | Prop::Symbol(_)
        | Prop::Icon(_)
        | Prop::ImageTint(_)
        | Prop::Fit(_)
        | Prop::Background(_)
        | Prop::BorderColor(_)
        | Prop::BorderWidth(_)
        | Prop::CornerRadius(_)
        | Prop::Material(_)
        | Prop::SurfaceRole(_)
        | Prop::Clickable(_)
        | Prop::Focusable(_)
        | Prop::Hoverable(_)
        | Prop::Shadow(_)
        | Prop::CornerRadii(_)
        | Prop::Opacity(_)
        | Prop::Path(_)
        | Prop::Fill(_)
        | Prop::Gradient(_)
        | Prop::AccessibilityRange(_)
        | Prop::AccessibilityActions(_)
        | Prop::Stroke(_)) => match &entry.widget {
            NativeWidget::Label(_)
            | NativeWidget::TextInput(_)
            | NativeWidget::SecureInput(_)
            | NativeWidget::TextArea { .. } => text::apply_prop(entry, prop),
            NativeWidget::Button(_) | NativeWidget::Checkbox(_) | NativeWidget::Switch(_) => {
                button::apply_prop(entry, prop)
            }
            NativeWidget::Select(_) | NativeWidget::RadioGroup { .. } => {
                choice::apply_prop(entry, prop)
            }
            NativeWidget::Slider(_)
            | NativeWidget::ProgressBar(_)
            | NativeWidget::NumberInput { .. } => range::apply_prop(entry, prop),
            NativeWidget::Image(_) => image::apply_prop(entry, prop),
            NativeWidget::Surface(_) => surface::apply_prop(entry, prop),
            NativeWidget::Shape(_) => super::shape::apply_prop(entry, prop),
            NativeWidget::LogView(_) => super::log_view::apply_prop(entry, prop),
            NativeWidget::CellGrid(_) | NativeWidget::Table(_) => {}
            NativeWidget::DatePicker(_) | NativeWidget::ColorWell(_) => {}
            // No family-specific prop applies to these.
            NativeWidget::Scroll { .. }
            | NativeWidget::Divider(_)
            | NativeWidget::Placeholder(_)
            | NativeWidget::WebView(_) => {}
            NativeWidget::SplitView(_) => {}
        },
        // WS-1 Phase D's web and log view props.
        prop @ (Prop::Url(_) | Prop::MaxRestarts(_)) => super::web_view::apply_prop(entry, prop),
        prop @ (Prop::MaxLines(_) | Prop::FollowTail(_)) => {
            super::log_view::apply_prop(entry, prop)
        }
        // Sibling order already draws a backdrop below the later siblings
        // over it (AppKit's z-order is sibling order).
        Prop::Backdrop(_) => {}
        // A themed field's chrome: the editor inside keeps its own frame
        // here until the AppKit field-chrome rule (WS-4D) reads this
        // marker instead of the interim "Group surface with paint".
        Prop::FieldChrome(_) => {}
        // Not yet: a surface has the ring that its role has.
        Prop::FocusRing(_) => {}
        // Keyboard dispatch reads it (`keyboard.rs`).
        Prop::Modal(modal) => match &entry.widget {
            NativeWidget::Surface(surface) => surface.set_modal(modal),
            _ => violation(format_args!("Modal on a {:?}", entry.kind)),
        },
        Prop::ModalToolbar(toolbar) => match &entry.widget {
            NativeWidget::Surface(surface) => surface.set_modal_toolbar(toolbar),
            _ => violation(format_args!("ModalToolbar on a {:?}", entry.kind)),
        },
        Prop::SplitPanes(panes) => match &entry.widget {
            NativeWidget::SplitView(split) => split.set_panes(panes),
            _ => violation(format_args!("SplitPanes on a {:?}", entry.kind)),
        },
        Prop::SplitAutosave(name) => match &entry.widget {
            NativeWidget::SplitView(split) => split.set_autosave(name),
            _ => violation(format_args!("SplitAutosave on a {:?}", entry.kind)),
        },
        other => aluminium_core::unhandled!("appkit", "Prop", &other),
    }
}

/// The AppKit control size for a protocol one.
fn ns_control_size(size: ControlSize) -> NSControlSize {
    match size {
        ControlSize::Small => NSControlSize::Small,
        ControlSize::Large => NSControlSize::Large,
        ControlSize::Regular => NSControlSize::Regular,
        other => {
            aluminium_core::unhandled!("appkit", "ControlSize", &other);
            NSControlSize::Regular
        }
    }
}

/// Apply the entry's `ControlSize` to every control it is made of (a radio
/// group's rows, a number input's field and stepper). Only the control's
/// drawing changes: the font stays the one the core measured with, and
/// frames come from the core (sized by `PlatformMetrics`).
pub(super) fn apply_control_size(entry: &WidgetEntry) {
    let size = ns_control_size(entry.control_size);
    match &entry.widget {
        NativeWidget::RadioGroup { buttons, .. } => {
            for button in buttons {
                button.setControlSize(size);
            }
            // The rows were fitted at their old size.
            super::choice::layout_radio_rows(buttons);
        }
        NativeWidget::Switch(switch) => {
            button::set_switch_size(switch, size);
            if let Some(slot) = switch.slot.get() {
                switch.setFrame(button::centered_natural(switch, slot));
            }
        }
        NativeWidget::DatePicker(picker) => {
            picker.setControlSize(size);
            picker.refresh_frame();
        }
        NativeWidget::NumberInput { field, stepper, .. } => {
            field.setControlSize(size);
            stepper.setControlSize(size);
        }
        NativeWidget::Label(_) => {}
        _ => {
            if let Some(control) = entry.control() {
                control.setControlSize(size);
            }
        }
    }
}

fn apply_enabled(entry: &mut WidgetEntry, enabled: bool) {
    match &mut entry.widget {
        // A themed control (a surface with a control's role) reports it.
        NativeWidget::Surface(view) => view.set_enabled(enabled),
        // A text view is not a control: enabling maps to editability,
        // and the text stays selectable/copyable either way.
        NativeWidget::TextArea { text, .. } => {
            text.setEditable(enabled);
            text.setAccessibilityEnabled(enabled);
        }
        // Composites forward to every interactive half; the stored
        // flag carries the state onto rows a later `Items` creates.
        NativeWidget::RadioGroup {
            container,
            buttons,
            enabled: stored,
            ..
        } => {
            *stored = enabled;
            for button in buttons.iter() {
                button.setEnabled(enabled);
            }
            container.setAccessibilityEnabled(enabled);
        }
        NativeWidget::NumberInput {
            container,
            field,
            stepper,
            ..
        } => {
            field.setEnabled(enabled);
            stepper.setEnabled(enabled);
            container.setAccessibilityEnabled(enabled);
        }
        // Disabling a field ends a composition in it.
        NativeWidget::TextInput(field) if !enabled => super::text::disable_field(field),
        NativeWidget::SecureInput(field) if !enabled => super::text::disable_field(field),
        _ => {
            if let Some(control) = entry.control() {
                control.setEnabled(enabled);
            }
            // A disabled button's tint differs.
            button::apply_style(entry);
        }
    }
}

/// Push the entry's current font parameters to the native control. Kept in
/// lockstep with [`MacTextMeasurer`](crate::measure::MacTextMeasurer) via
/// [`system_font`].
pub(super) fn update_font(entry: &mut WidgetEntry) {
    if matches!(entry.widget, NativeWidget::LogView(_)) {
        super::log_view::update_font(entry);
        return;
    }
    if matches!(
        entry.kind,
        WidgetKind::Slider
            | WidgetKind::Scroll
            | WidgetKind::Image
            | WidgetKind::ProgressBar
            | WidgetKind::Switch
            | WidgetKind::Divider
            | WidgetKind::ColorWell
    ) {
        return;
    }
    // The text view is not a control (and defaults to a non-system font).
    if let NativeWidget::TextArea { text, .. } = &entry.widget {
        text.setFont(Some(&system_font(
            entry.font_size,
            entry.weight,
            entry.family,
            entry.figures,
        )));
        return;
    }
    // Composites push the font to their text-bearing halves; a radio
    // group's rows change size with it, so they are re-placed too.
    match &entry.widget {
        NativeWidget::RadioGroup { buttons, .. } => {
            let font = system_font(entry.font_size, entry.weight, entry.family, entry.figures);
            for button in buttons {
                button.setFont(Some(&font));
            }
            choice::layout_radio_rows(buttons);
            return;
        }
        NativeWidget::NumberInput {
            container,
            field,
            stepper,
            ..
        } => {
            field.setFont(Some(&system_font(
                entry.font_size,
                entry.weight,
                entry.family,
                entry.figures,
            )));
            // The field's natural bezel height tracks the font; re-center
            // the halves so the new height takes effect without a frame
            // change.
            range::layout_number_halves(container, field, stepper);
            return;
        }
        _ => {}
    }
    if let Some(control) = entry.control() {
        control.setFont(Some(&system_font(
            entry.font_size,
            entry.weight,
            entry.family,
            entry.figures,
        )));
    }
    text::apply_line_height(entry);
}
