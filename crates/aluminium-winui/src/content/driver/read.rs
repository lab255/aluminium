//! What the widgets show, asked of XAML.

use aluminium_core::inspect::WidgetSnapshot;
use aluminium_core::protocol::{
    ButtonStyle, ControlSize, NativeParent, Rect, ScrollBars, Truncation, WidgetId, WidgetKind,
    WindowId,
};
use windows_core::{Interface, HSTRING};
use windows_reference::IReference;

use super::WinUiTestDriver;
use crate::bindings::{
    AutomationProperties, DependencyObject, IControl, IFrameworkElement, IGeneralTransform,
    IScrollViewer, ITextBlock, ITextBox, IUIElement, Point, ScrollBarVisibility, ToolTipService,
    UIElement, VisualTreeHelper,
};
use crate::content::widgets::{self, Widget};
use crate::content::windows::Inside;
use crate::xaml::Result;

/// The text in an object that XAML shows as text.
pub(super) fn unboxed(object: windows_core::IInspectable) -> Result<String> {
    let text = object.cast::<IReference<HSTRING>>()?.Value()?;
    Ok(text.to_string_lossy())
}

/// The corner of `element`, in the units of `of`.
fn corner(element: &UIElement, of: &UIElement) -> Result<(f32, f32)> {
    let to = element.cast::<IUIElement>()?.TransformToVisual(of)?;
    let at = (to.cast::<IGeneralTransform>()?).TransformPoint(Point::default())?;
    Ok((at.x, at.y))
}

/// How large XAML has made it. The actual size of a `TextBlock` is that of its
/// text, so a label has the room it was given.
fn size(widget: &Widget) -> Result<(f32, f32)> {
    let sized = widget.element.cast::<IFrameworkElement>()?;
    let (width, height) = match widget.kind {
        WidgetKind::Label => (sized.Width()?, sized.Height()?),
        _ => (sized.ActualWidth()?, sized.ActualHeight()?),
    };
    Ok((width as f32, height as f32))
}

impl WinUiTestDriver {
    /// The widget with the focus: also one that waits behind a dialog for it.
    pub fn focused(&self) -> Option<WidgetId> {
        let windows = self.shell.windows();
        let found = windows.iter().find_map(|window| {
            match self.content.focus_in(*window) {
                // The core hears nothing of a label that is selected in.
                Inside::Widget(id) => Some(id).filter(|id| !self.content.is_label(*id)),
                Inside::Open(id) => Some(id),
                _ => None,
            }
        });
        found.or_else(|| {
            let blocked = windows.iter().filter_map(|id| self.content.window(*id));
            let mut blocked = blocked.filter(|window| !window.is_usable());
            blocked.find_map(|window| window.left.get()?.1)
        })
    }

    pub(super) fn read(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        let widget = self.content.widget(id)?;
        let mut snapshot = WidgetSnapshot::new(widget.kind, self.frame(&widget).ok()?);
        snapshot.hidden = !widgets::is_shown(&self.content, &widget);
        snapshot.enabled = match widget.element.cast::<IControl>() {
            Ok(control) => control.IsEnabled().ok()?,
            Err(_) => widget.enabled.get(),
        };
        snapshot.focused = self.focused() == Some(id);
        let object = widget.element.cast::<DependencyObject>().ok()?;
        let label = AutomationProperties::GetName(&object).ok()?;
        snapshot.a11y_label = Some(label).filter(|label| !label.is_empty());
        let read = widget.control.read().ok()?;
        snapshot.text = read.text;
        snapshot.checked = read.checked;
        snapshot.value = read.value;
        snapshot.selected = read.selected;
        match widget.kind {
            WidgetKind::Label => {
                // The whole text, if that is what it has: a cut in the middle
                // is in the text that XAML has.
                let shown = widget.element.cast::<ITextBlock>().ok()?.Text().ok()?;
                let cut = read.truncation == Some(Truncation::Middle) && shown.contains('…');
                if !cut {
                    snapshot.text = Some(shown.replace("\r\n", "\n").replace('\r', "\n"));
                }
            }
            // What is typed in its field is there before it is a value.
            WidgetKind::NumberInput => {
                let field = widget.control.focus_part().ok()?.cast::<ITextBox>();
                if let Some(text) = field.ok().and_then(|field| field.Text().ok()) {
                    snapshot.value = text.trim().parse().ok();
                    snapshot.text = Some(text);
                }
            }
            _ => {}
        }
        Some(snapshot)
    }

    /// Its place in what it is in, as XAML has laid it out. What does not show
    /// XAML does not lay out: then it is the place it was given.
    fn frame(&self, widget: &Widget) -> Result<Rect> {
        if !widgets::is_shown(&self.content, widget) {
            return Ok(widget.frame.get());
        }
        widget.element.cast::<IUIElement>()?.UpdateLayout()?;
        let of = VisualTreeHelper::GetParent(&widget.element.cast::<DependencyObject>()?)?;
        let (x, y) = corner(&widget.element, &of.cast()?)?;
        let (width, height) = size(widget)?;
        Ok(Rect::new(x, y, width, height))
    }

    /// Where it shows in its window, as XAML has laid it out and scrolled it.
    pub fn window_frame(&self, id: WidgetId) -> Option<Rect> {
        let widget = self.content.widget(id)?;
        let window = self.content.window(widget.window)?;
        let frame = || {
            widget.element.cast::<IUIElement>()?.UpdateLayout()?;
            let (x, y) = corner(&widget.element, &window.list()?)?;
            let (width, height) = size(&widget)?;
            Ok::<_, windows_core::Error>(Rect::new(x, y, width, height))
        };
        frame().ok()
    }

    /// Whether any of it shows through every scroll view around it. `None`: no
    /// widget.
    pub fn scrolled_into_view(&self, id: WidgetId) -> Option<bool> {
        let widget = self.content.widget(id)?;
        let mut shown = self.window_frame(id)?;
        for around in widgets::around(&self.content, &widget) {
            if around.kind != WidgetKind::Scroll {
                continue;
            }
            let view = self.window_frame(around.id)?;
            let (left, top) = (shown.x.max(view.x), shown.y.max(view.y));
            let right = (shown.x + shown.width).min(view.x + view.width);
            let bottom = (shown.y + shown.height).min(view.y + view.height);
            if right <= left || bottom <= top {
                return Some(false);
            }
            shown = Rect::new(left, top, right - left, bottom - top);
        }
        Some(true)
    }

    /// The middle of it, in its window.
    pub(super) fn middle_of(
        &self,
        id: WidgetId,
    ) -> std::result::Result<(WindowId, (f32, f32)), String> {
        let frame = self.window_frame(id);
        let frame = frame.ok_or_else(|| format!("{id} has no place"))?;
        self.in_its_window(id, (frame.width / 2.0, frame.height / 2.0))
    }

    /// `(x, y)` in widget `id` as a place in its window.
    pub(super) fn in_its_window(
        &self,
        id: WidgetId,
        (x, y): (f32, f32),
    ) -> std::result::Result<(WindowId, (f32, f32)), String> {
        let window = self.widget(id)?.window;
        let frame = self.window_frame(id);
        let frame = frame.ok_or_else(|| format!("{id} has no place"))?;
        Ok((window, (frame.x + x, frame.y + y)))
    }

    /// How far down each scroll view and each table in `window` is.
    pub(super) fn scrolled(&self, window: WindowId) -> Vec<(WidgetId, f32)> {
        let all = self.content.widgets_in(window).into_iter();
        let mut all: Vec<_> = all
            .filter(|(_, widget)| matches!(widget.kind, WidgetKind::Scroll | WidgetKind::Table))
            .map(|(id, widget)| (id, widget.scrolled()))
            .collect();
        all.sort_by_key(|(id, _)| *id);
        all
    }

    pub fn tooltip(&self, id: WidgetId) -> Option<String> {
        let element = self.content.widget(id)?.element.cast::<DependencyObject>();
        let tip = ToolTipService::GetToolTip(&element.ok()?).ok()?;
        unboxed(tip).ok()
    }

    fn label(&self, id: WidgetId) -> Option<ITextBlock> {
        let widget = self.content.widget(id)?;
        let label = (widget.kind == WidgetKind::Label).then(|| widget.element.cast());
        label?.ok()
    }

    pub fn selectable(&self, id: WidgetId) -> Option<bool> {
        self.label(id)?.IsTextSelectionEnabled().ok()
    }

    /// 0: no limit.
    pub fn line_limit(&self, id: WidgetId) -> Option<u32> {
        self.label(id)?.MaxLines().ok()?.try_into().ok()
    }

    pub fn truncation(&self, id: WidgetId) -> Option<Truncation> {
        self.content.widget(id)?.control.read().ok()?.truncation
    }

    pub fn indeterminate(&self, id: WidgetId) -> Option<bool> {
        self.content.widget(id)?.control.read().ok()?.indeterminate
    }

    pub fn button_style(&self, id: WidgetId) -> Option<ButtonStyle> {
        self.content.widget(id)?.control.read().ok()?.style
    }

    pub fn opacity(&self, id: WidgetId) -> Option<f32> {
        self.content.widget(id)?.control.read().ok()?.opacity
    }

    /// WinUI's controls have one size.
    pub fn control_size(&self, id: WidgetId) -> Option<ControlSize> {
        use WidgetKind as K;
        let sized = matches!(
            self.content.widget(id)?.kind,
            K::Button
                | K::Checkbox
                | K::RadioGroup
                | K::Switch
                | K::TextInput
                | K::SecureInput
                | K::NumberInput
                | K::Select
                | K::Slider
                | K::ProgressBar
        );
        sized.then_some(ControlSize::Regular)
    }

    /// The bars a scroll view or a text area shows: `Classic` if it has one
    /// that stays. Else the ones over the content, as the app asked for them
    /// (`Auto` or `Overlay`, which look the same).
    pub fn scroll_bars(&self, id: WidgetId) -> Option<ScrollBars> {
        let widget = self.content.widget(id)?;
        let asked = widget.control.read().ok()?.scroll_bars?;
        if let Ok(view) = widget.element.cast::<IScrollViewer>() {
            if view.VerticalScrollBarVisibility().ok()? == ScrollBarVisibility::Visible {
                return Some(ScrollBars::Classic);
            }
        }
        Some(match asked {
            ScrollBars::Classic => ScrollBars::Auto,
            asked => asked,
        })
    }

    /// What is in `window`, each widget with what it is in, by XAML's tree: a
    /// widget before those in it, and these in XAML's order.
    pub fn tree(&self, window: WindowId) -> Vec<(WidgetId, NativeParent)> {
        let mut out = Vec::new();
        let mut next = vec![NativeParent::Window(window)];
        while let Some(parent) = next.pop() {
            let inside = self.inside(parent).unwrap_or_default();
            for id in &inside {
                out.push((*id, parent));
            }
            next.extend(
                inside
                    .into_iter()
                    .rev()
                    .flat_map(|id| self.content_of(id).into_iter().rev()),
            );
        }
        out
    }

    /// What a widget is for those in it.
    pub(super) fn content_of(&self, id: WidgetId) -> Vec<NativeParent> {
        let Some(widget) = self.content.widget(id) else {
            return Vec::new();
        };
        if let Some(table) = widget.control.as_table() {
            return table
                .cells()
                .into_iter()
                .map(NativeParent::TableCell)
                .collect();
        }
        match widget.kind {
            WidgetKind::Scroll => vec![NativeParent::ScrollContent(id)],
            WidgetKind::Surface => vec![NativeParent::SurfaceContent(id)],
            _ => Vec::new(),
        }
    }

    /// The widgets in `parent`, by what XAML has there.
    pub(super) fn inside(&self, parent: NativeParent) -> Result<Vec<WidgetId>> {
        let Some(list) = widgets::children(&self.content, parent)? else {
            return Ok(Vec::new());
        };
        let elements = self.content.elements.borrow();
        let all = (0..list.Size()?).map(|at| list.GetAt(at));
        Ok(all
            .filter_map(|element| elements.get(&(element.ok()?.as_raw() as usize)).copied())
            .collect())
    }
}
