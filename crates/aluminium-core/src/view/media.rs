//! Images, progress bars and dividers.

use super::{Element, ElementBuilder, ElementKind, View, ViewNode};
use crate::protocol::{ImageFit, Prop};
use crate::style::{Align, Dim, Style};
use crate::theme::ControlStyle;
use crate::theme::{self, Color};

/// Image loaded from a file path or requested from the platform's symbol
/// library. Images have no intrinsic size in layout — give them an explicit
/// `width`/`height` (the default is 100×100).
pub struct Image {
    el: Box<Element>,
}

impl Image {
    pub fn new(source: impl Into<String>) -> Self {
        let mut el = Box::new(Element::new(ElementKind::Image));
        el.push_static_prop(Prop::Source(source.into()));
        Self { el }
    }

    /// An image whose source path re-renders reactively.
    pub fn dynamic(f: impl Fn() -> String + 'static) -> Self {
        let mut el = Box::new(Element::new(ElementKind::Image));
        el.push_dynamic(Prop::Source, f);
        Self { el }
    }

    /// An SF Symbol image on Apple platforms. Unsupported backends render an
    /// empty image while preserving its layout frame.
    pub fn symbol(name: impl Into<String>) -> Self {
        let mut el = Box::new(Element::new(ElementKind::Image));
        el.push_static_prop(Prop::Symbol(name.into()));
        Self { el }
    }

    /// Tint an SF Symbol (path-backed images ignore it); any colour
    /// `Text::color` accepts. The last call wins.
    pub fn tint(mut self, color: impl Into<Color>) -> Self {
        theme::push_color_prop(&mut self.el, color.into(), Prop::ImageTint);
        self
    }

    /// How the image scales into its frame (default: `Contain`).
    pub fn fit(mut self, fit: ImageFit) -> Self {
        self.el.push_static_prop(Prop::Fit(fit));
        self
    }
}
element_builder!(Image);
style_methods!(Image);
into_view!(Image);

/// Horizontal progress bar. Determinate by default over the range 0..=1.
pub struct ProgressBar {
    el: Box<Element>,
    /// The tier `.control_style(..)` asked for.
    tier: Option<ControlStyle>,
}

impl ProgressBar {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let mut el = Box::new(Element::new(ElementKind::ProgressBar));
        el.push_static_prop(Prop::Range { min: 0.0, max: 1.0 });
        Self { el, tier: None }
    }

    /// Change the value range (static; the default is 0..=1).
    pub fn range(mut self, min: f64, max: f64) -> Self {
        self.el.props.retain(|p| !matches!(p, Prop::Range { .. }));
        self.el.push_static_prop(Prop::Range { min, max });
        self
    }
    /// Reactive progress value, in the bar's range.
    pub fn value(mut self, f: impl Fn() -> f64 + 'static) -> Self {
        self.el.push_dynamic(Prop::Value, f);
        self
    }
    /// Reactively switch the platform's indeterminate animation on or off.
    /// While indeterminate, the value is ignored.
    pub fn indeterminate(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.push_dynamic(Prop::Indeterminate, f);
        self
    }
}
element_builder!(ProgressBar);
style_methods!(ProgressBar);
control_view!(ProgressBar, ProgressBar);

/// Thin separator line: 1pt thick along the parent stack's main axis and
/// stretched across the cross axis (full width in a `Column`, full height
/// in a `Row`).
pub struct Divider {
    el: Box<Element>,
    /// The tier `.control_style(..)` asked for.
    tier: Option<ControlStyle>,
}

impl Divider {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Box::new(Element::new(ElementKind::Divider)),
            tier: None,
        }
    }
}
element_builder!(Divider);
style_methods!(Divider);
control_view!(Divider, Divider);
