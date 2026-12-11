//! Images, progress bars and dividers.

use super::{Element, ElementBuilder, ElementKind, View, ViewNode};
use crate::protocol::{ImageFit, Prop};
use crate::style::{Align, Dim, Edges, Style};
use crate::theme::{self, Color};
use std::rc::Rc;

/// Image loaded from a file path or requested from the platform's symbol
/// library. Images have no intrinsic size in layout — give them an explicit
/// `width`/`height` (the default is 100×100).
pub struct Image {
    el: Element,
}

impl Image {
    pub fn new(source: impl Into<String>) -> Self {
        let mut el = Element::new(ElementKind::Image);
        el.props.push(Prop::Source(source.into()));
        Self { el }
    }

    /// An image whose source path re-renders reactively.
    pub fn dynamic(f: impl Fn() -> String + 'static) -> Self {
        let mut el = Element::new(ElementKind::Image);
        el.dyn_props.push(Rc::new(move || Prop::Source(f())));
        Self { el }
    }

    /// An SF Symbol image on Apple platforms. Unsupported backends render an
    /// empty image while preserving its layout frame.
    pub fn symbol(name: impl Into<String>) -> Self {
        let mut el = Element::new(ElementKind::Image);
        el.props.push(Prop::Symbol(name.into()));
        Self { el }
    }

    /// Tint an SF Symbol. Path-backed images ignore this property.
    /// Tint an SF Symbol; any colour `Text::color` accepts. The last call
    /// wins.
    pub fn tint(mut self, color: impl Into<Color>) -> Self {
        theme::push_color_prop(&mut self.el, color.into(), Prop::ImageTint);
        self
    }

    /// How the image scales into its frame (default: `Contain`).
    pub fn fit(mut self, fit: ImageFit) -> Self {
        self.el.props.push(Prop::Fit(fit));
        self
    }
}
element_builder!(Image);
style_methods!(Image);
into_view!(Image);

/// Horizontal progress bar. Determinate by default over the range 0..=1.
pub struct ProgressBar {
    el: Element,
}

impl ProgressBar {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let mut el = Element::new(ElementKind::ProgressBar);
        el.props.push(Prop::Range { min: 0.0, max: 1.0 });
        Self { el }
    }

    /// Change the value range (static; the default is 0..=1).
    pub fn range(mut self, min: f64, max: f64) -> Self {
        self.el.props.retain(|p| !matches!(p, Prop::Range { .. }));
        self.el.props.push(Prop::Range { min, max });
        self
    }
    /// Reactive progress value, in the bar's range.
    pub fn value(mut self, f: impl Fn() -> f64 + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Value(f())));
        self
    }
    /// Reactively switch the platform's indeterminate animation on or off.
    /// While indeterminate, the value is ignored.
    pub fn indeterminate(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el
            .dyn_props
            .push(Rc::new(move || Prop::Indeterminate(f())));
        self
    }
}
element_builder!(ProgressBar);
style_methods!(ProgressBar);
into_view!(ProgressBar);

/// Thin separator line: 1pt thick along the parent stack's main axis and
/// stretched across the cross axis (full width in a `Column`, full height
/// in a `Row`).
pub struct Divider {
    el: Element,
}

impl Divider {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Element::new(ElementKind::Divider),
        }
    }
}
element_builder!(Divider);
style_methods!(Divider);
into_view!(Divider);
