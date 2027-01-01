//! A surface's shadow: a composition `DropShadow` on a visual of ours, in an
//! empty `Canvas` that nothing clips.

use std::cell::OnceCell;

use aluminium_core::protocol::Rgba;
use windows_core::Interface;
use windows_numerics::{Vector2, Vector3};

use super::Result;
use crate::bindings::*;

pub(crate) struct Cast {
    pub host: Canvas,
    compositor: Compositor,
    sprite: SpriteVisual,
    shadow: DropShadow,
    /// The shape that casts it, for one with round corners. It has to be told
    /// every new size: composition does not follow XAML's layout.
    mask: OnceCell<Mask>,
}

struct Mask {
    fill: SpriteVisual,
    clip: RectangleClip,
    surface: CompositionVisualSurface,
    brush: CompositionBrush,
}

impl Cast {
    pub fn new() -> Result<Self> {
        let host = Canvas::new()?;
        let element = host.cast::<UIElement>()?;
        // A press on a shadow is one on what is behind it.
        element.cast::<IUIElement>()?.SetIsHitTestVisible(false)?;
        let visual = ElementCompositionPreview::GetElementVisual(&element)?;
        let compositor = visual.cast::<ICompositionObject>()?.Compositor()?;
        let sprite = compositor.CreateSpriteVisual()?;
        let shadow = compositor.cast::<ICompositor2>()?.CreateDropShadow()?;
        sprite
            .cast::<ISpriteVisual2>()?
            .SetShadow(&shadow.cast::<CompositionShadow>()?)?;
        ElementCompositionPreview::SetElementChildVisual(&element, &sprite.cast::<Visual>()?)?;
        Ok(Self {
            host,
            compositor,
            sprite,
            shadow,
            mask: OnceCell::new(),
        })
    }

    pub fn look(&self, color: Rgba, (x, y): (f32, f32), blur: f32) -> Result<()> {
        // A Gauss curve with a sigma of a third of `BlurRadius`; the core's
        // `blur` is twice the sigma.
        self.shadow.SetBlurRadius(blur * 1.5)?;
        self.shadow.SetOffset(Vector3 { x, y, z: 0.0 })?;
        let (r, g, b) = (color.r, color.g, color.b);
        self.shadow.SetColor(Color { a: 255, r, g, b })?;
        self.shadow.SetOpacity(f32::from(color.a) / 255.0)
    }

    /// The surface has this size and these radii (top left, top right, bottom
    /// right, bottom left).
    pub fn place(&self, (x, y): (f32, f32), radii: [f32; 4]) -> Result<()> {
        let size = Vector2 { x, y };
        self.sprite.cast::<IVisual>()?.SetSize(size)?;
        // Without a mask it is the shadow of the rectangle.
        if radii == [0.0; 4] {
            return self.shadow.SetMask(None);
        }
        let mask = match self.mask.get() {
            Some(mask) => mask,
            None => {
                let mask = Mask::new(&self.compositor)?;
                self.mask.get_or_init(|| mask)
            }
        };
        mask.place(size, radii)?;
        self.shadow.SetMask(&mask.brush)
    }
}

impl Mask {
    fn new(compositor: &Compositor) -> Result<Self> {
        let fill = compositor.CreateSpriteVisual()?;
        let black = compositor.CreateColorBrushWithColor(Color {
            a: 255,
            r: 0,
            g: 0,
            b: 0,
        })?;
        fill.SetBrush(&black.cast::<CompositionBrush>()?)?;
        let clip = compositor.cast::<ICompositor7>()?.CreateRectangleClip()?;
        fill.cast::<IVisual>()?
            .SetClip(&clip.cast::<CompositionClip>()?)?;
        // The picture is of what a visual shows in its parent.
        let group = compositor.CreateContainerVisual()?;
        group.Children()?.InsertAtTop(&fill.cast::<Visual>()?)?;
        let surface = compositor
            .cast::<ICompositorWithVisualSurface>()?
            .CreateVisualSurface()?;
        surface.SetSourceVisual(&group.cast::<Visual>()?)?;
        let brush = compositor
            .CreateSurfaceBrushWithSurface(&surface.cast::<ICompositionSurface>()?)?
            .cast()?;
        Ok(Self {
            fill,
            clip,
            surface,
            brush,
        })
    }

    fn place(&self, size: Vector2, radii: [f32; 4]) -> Result<()> {
        let [top_left, top_right, bottom_right, bottom_left] = radii.map(|x| Vector2 { x, y: x });
        self.fill.cast::<IVisual>()?.SetSize(size)?;
        self.clip.SetRight(size.x)?;
        self.clip.SetBottom(size.y)?;
        self.clip.SetTopLeftRadius(top_left)?;
        self.clip.SetTopRightRadius(top_right)?;
        self.clip.SetBottomRightRadius(bottom_right)?;
        self.clip.SetBottomLeftRadius(bottom_left)?;
        self.surface.SetSourceSize(size)
    }
}
