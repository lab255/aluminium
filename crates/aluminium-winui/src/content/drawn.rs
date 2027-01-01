//! What a drawn control is made of, by the widgets that are in it: the options
//! of a radio group, the parts of a slider's track.

use std::rc::{Rc, Weak};

use aluminium_core::protocol::{AccessibilityRole, NativeParent, WidgetId, WidgetKind};

use super::widgets::{self, Widget};
use super::WinUiContent;
use crate::bindings::UIElement;
use crate::kinds::Drawn;
use crate::xaml::panel::Part;

/// Around and in the surface `id`.
pub(super) struct Around {
    pub(super) content: Weak<WinUiContent>,
    pub(super) id: WidgetId,
}

/// The surfaces that show in surface `id`, in order.
fn parts(content: &WinUiContent, id: WidgetId) -> Vec<Rc<Widget>> {
    let order = content.order.borrow();
    let ids = order.get(&NativeParent::SurfaceContent(id));
    ids.into_iter()
        .flatten()
        .filter_map(|id| content.widget(*id))
        .filter(|widget| widget.kind == WidgetKind::Surface && !widget.hidden.get())
        .collect()
}

impl Drawn for Around {
    fn parts(&self) -> Vec<(UIElement, f32)> {
        let Some(content) = self.content.upgrade() else {
            return Vec::new();
        };
        let parts = parts(&content, self.id).into_iter();
        parts
            .map(|part| (part.element.clone(), part.frame.get().width))
            .collect()
    }

    fn option(&self) -> Option<Part> {
        let content = self.content.upgrade()?;
        let group = content.widget(content.widget(self.id)?.parent.container()?)?;
        let choice = group.control.choice()?;
        let parts = parts(&content, group.id);
        let at = parts.iter().position(|part| part.id == self.id)?;
        (parts.len() == choice.names.len()).then(|| Part {
            name: choice.names[at].clone(),
            place: (at + 1, parts.len()),
            is_chosen: choice.chosen == at,
            is_enabled: choice.is_enabled,
            group: group.element.clone(),
        })
    }

    fn list(&self) -> Option<UIElement> {
        let content = self.content.upgrade()?;
        let row = content.widget(self.id)?;
        let list = widgets::around(&content, &row)
            .find(|around| around.a11y_role.get() == Some(AccessibilityRole::List))?;
        widgets::can_focus(&content, list.id).then(|| list.element.clone())
    }
}
