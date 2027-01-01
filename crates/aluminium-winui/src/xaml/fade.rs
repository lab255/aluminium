//! An element with all that is in it, faded as one.
//!
//! No opacity of XAML's or of the composition does that: each part fades by
//! itself, and what lies under another shows through it. So while it is half
//! there a live picture of the element is shown, at that opacity, and the
//! element itself is hidden by its visual. XAML knows nothing of that: the
//! element keeps the pointer, the focus and its place in the accessibility
//! tree. The picture is the same as the element, pixel for pixel.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows_core::Interface;
use windows_numerics::{Vector2, Vector3};

use super::Result;
use crate::bindings::*;

/// How much there is of what a panel shows, and the picture if it takes one.
pub(crate) struct Fading {
    panel: Panel,
    opacity: Cell<f32>,
    size: Cell<(f32, f32)>,
    /// How far out of its frame it draws.
    reach: Cell<f32>,
    fade: RefCell<Option<Rc<Fade>>>,
}

impl Fading {
    pub fn new(panel: Panel) -> Self {
        Self {
            panel,
            opacity: Cell::new(1.0),
            size: Cell::default(),
            reach: Cell::default(),
            fade: RefCell::default(),
        }
    }

    pub fn set(&self, opacity: f32) -> Result<()> {
        self.opacity.set(opacity);
        // Nothing to see needs no picture.
        let own = if opacity > 0.0 { 1.0 } else { 0.0 };
        self.panel.cast::<IUIElement>()?.SetOpacity(own)?;
        let list = self.panel.cast::<IPanel>()?.Children()?;
        if opacity <= 0.0 || opacity >= 1.0 {
            return self.end(&list);
        }
        let made = self.fade.borrow().clone();
        let fade = match made {
            Some(fade) => fade,
            // Nothing there yet: `show` asks again.
            None if list.Size()? == 0 => return Ok(()),
            None => {
                let fade = Rc::new(Fade::new(&list.GetAt(0)?)?);
                // A focus ring may be over it.
                list.InsertAt(1, &fade.host.cast::<UIElement>()?)?;
                *self.fade.borrow_mut() = Some(fade.clone());
                fade.place(self.size.get(), self.reach.get())?;
                fade
            }
        };
        fade.sprite.SetOpacity(opacity)
    }

    /// How much there is of it on the screen.
    pub fn shown(&self) -> Result<f32> {
        let fade = self.fade.borrow().clone();
        match fade {
            Some(fade) => fade.sprite.Opacity(),
            None => Ok(self.panel.cast::<IUIElement>()?.Opacity()? as f32),
        }
    }

    fn end(&self, list: &UIElementCollection) -> Result<()> {
        match self.fade.take() {
            Some(fade) => {
                fade.hidden.SetOpacity(1.0)?;
                list.RemoveAt(1)
            }
            None => Ok(()),
        }
    }

    /// The panel shows `element` from now on, and nothing else.
    pub fn show(&self, element: &UIElement) -> Result<()> {
        let list = self.panel.cast::<IPanel>()?.Children()?;
        self.end(&list)?;
        match list.Size()? {
            0 => list.Append(element)?,
            _ => list.SetAt(0, element)?,
        }
        self.set(self.opacity.get())
    }

    pub fn resize(&self, size: (f32, f32)) -> Result<()> {
        self.size.set(size);
        self.place()
    }

    pub fn reach(&self, reach: f32) -> Result<()> {
        self.reach.set(reach);
        self.place()
    }

    fn place(&self) -> Result<()> {
        let fade = self.fade.borrow().clone();
        match fade {
            Some(fade) => fade.place(self.size.get(), self.reach.get()),
            None => Ok(()),
        }
    }
}

struct Fade {
    host: Canvas,
    hidden: Visual,
    picture: CompositionVisualSurface,
    sprite: IVisual,
}

impl Fade {
    fn new(of: &UIElement) -> Result<Self> {
        let host = Canvas::new()?;
        let element = host.cast::<UIElement>()?;
        element.cast::<IUIElement>()?.SetIsHitTestVisible(false)?;
        let hidden = ElementCompositionPreview::GetElementVisual(of)?;
        let compositor = hidden.cast::<ICompositionObject>()?.Compositor()?;
        let picture = compositor
            .cast::<ICompositorWithVisualSurface>()?
            .CreateVisualSurface()?;
        picture.SetSourceVisual(&hidden)?;
        let brush =
            compositor.CreateSurfaceBrushWithSurface(&picture.cast::<ICompositionSurface>()?)?;
        let sprite = compositor.CreateSpriteVisual()?;
        sprite.SetBrush(&brush.cast::<CompositionBrush>()?)?;
        ElementCompositionPreview::SetElementChildVisual(&element, &sprite.cast::<Visual>()?)?;
        hidden.SetOpacity(0.0)?;
        Ok(Self {
            host,
            hidden,
            picture,
            sprite: sprite.cast()?,
        })
    }

    /// The element has this size, and draws so far out of it on each side.
    fn place(&self, (w, h): (f32, f32), reach: f32) -> Result<()> {
        // Whole pixels at every scale of Windows, or the picture is blurred.
        let reach = (reach / 4.0).ceil() * 4.0;
        let size = Vector2 {
            x: w + 2.0 * reach,
            y: h + 2.0 * reach,
        };
        self.picture.SetSourceOffset(Vector2 {
            x: -reach,
            y: -reach,
        })?;
        self.picture.SetSourceSize(size)?;
        self.sprite.SetSize(size)?;
        self.sprite.SetOffset(Vector3 {
            x: -reach,
            y: -reach,
            z: 0.0,
        })
    }
}
