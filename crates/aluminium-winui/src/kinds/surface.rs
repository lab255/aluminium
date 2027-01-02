//! `Surface`: a panel of ours with up to three parts, from back to front.
//!
//! - The shadow, in an element that nothing clips (`xaml/cast.rs`).
//! - The face: a `Border` that draws the background and the border, and that
//!   the pointer is on. It is there once one of them is needed.
//! - The frame inside the border, which cuts what is in it, for the eye and
//!   for the pointer: a second `Border`, with the inner radii. In a single one
//!   the children would paint over the corners of the border.
//!
//! The three are in a `Grid`, which is what fades: as one, so by a picture of
//! it that lies beside it as long as it is half there (`xaml/fade.rs`).
//!
//! The children are in a `Canvas` of the surface's own size, so their places
//! count from its outside, as the core gives them. `KINDS.md`, section 2, has
//! the measurements behind this, and what each part costs.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{
    AccessibilityAction, AccessibilityRole, ColorValue, CornerRadii, CursorKind, Prop, Rgba,
    Shadow, WidgetId,
};
use windows_core::Interface;

use super::outline::{drawn_radii, inner_radii, is_inside, is_within};
use super::pointer::Pointer;
use super::ring::{Ring, Strokes};
use super::states::{Limits, Said, States};
use super::{Choice, Control, Drawn, Keys, Made, Read, Tell};
use crate::bindings::*;
use crate::xaml::cast::Cast;
use crate::xaml::compose::grid;
use crate::xaml::fade::Fading;
use crate::xaml::panel::{self, Part, Parts};
use crate::xaml::usable::Usable;
use crate::xaml::Result;

const CLEAR: Rgba = Rgba::new(0, 0, 0, 0);

pub struct Surface {
    // Before the element it listens to.
    pointer: Rc<Pointer>,
    panel: Panel,
    parts: UIElementCollection,
    look: Rc<Look>,
    /// The app lets it have the focus.
    focusable: Cell<bool>,
    fading: Rc<Fading>,
    ring: Strokes,
    has_cursor: Cell<bool>,
    has_tooltip: Cell<bool>,
}

/// What it looks like, which its panel asks for in the layout.
struct Look {
    usable: Usable,
    /// Weak: it has the panel, which has this.
    fading: RefCell<Weak<Fading>>,
    face: RefCell<Option<Border>>,
    inside: Border,
    /// Cuts the inside where it has no round corner to do it.
    square: RectangleGeometry,
    canvas: Canvas,
    cast: RefCell<Option<Rc<Cast>>>,
    fill: Cell<Rgba>,
    line: Cell<Rgba>,
    width: Cell<f32>,
    radii: Cell<CornerRadii>,
    shadow: Cell<Option<(Shadow, Rgba)>>,
    size: Cell<(f32, f32)>,
    role: Cell<Option<AccessibilityRole>>,
    states: RefCell<States>,
    drawn: Rc<dyn Drawn>,
    pointer: RefCell<Weak<Pointer>>,
}

/// It tells of the pointer.
pub fn make(id: WidgetId, tell: Tell) -> Result<Made<Surface>> {
    let inside = Border::new()?;
    let canvas = Canvas::new()?;
    inside
        .cast::<IBorder>()?
        .SetChild(&canvas.cast::<UIElement>()?)?;
    let all = grid()?;
    let look = Rc::new(Look {
        usable: tell.usable(),
        fading: RefCell::default(),
        face: RefCell::default(),
        inside,
        square: RectangleGeometry::new()?,
        canvas,
        cast: RefCell::default(),
        fill: Cell::new(CLEAR),
        line: Cell::new(CLEAR),
        width: Cell::default(),
        radii: Cell::new(CornerRadii::all(0.0)),
        shadow: Cell::default(),
        size: Cell::default(),
        role: Cell::default(),
        states: RefCell::default(),
        drawn: tell.drawn(),
        pointer: RefCell::default(),
    });
    let panel = panel::make(look.clone())?;
    let fading = Rc::new(Fading::new(panel.clone()));
    *look.fading.borrow_mut() = Rc::downgrade(&fading);
    fading.show(&all.cast()?)?;
    let parts = all.cast::<IPanel>()?.Children()?;
    parts.Append(&look.inside.cast::<UIElement>()?)?;
    let on = Rc::downgrade(&look);
    let is_on = move |at, size| {
        on.upgrade()
            .is_some_and(|look| is_inside(at, size, look.radii.get()))
    };
    let pointer = Pointer::new(panel.cast()?, id, tell, Box::new(is_on));
    *look.pointer.borrow_mut() = Rc::downgrade(&pointer);
    let kind = Rc::new(Surface {
        pointer,
        panel,
        parts,
        look,
        focusable: Cell::default(),
        fading,
        ring: Strokes::default(),
        has_cursor: Cell::default(),
        has_tooltip: Cell::default(),
    });
    kind.look.cut()?;
    Ok(Made {
        events: Vec::new(),
        kind,
    })
}

impl Control for Surface {
    fn element(&self) -> Result<UIElement> {
        self.panel.cast()
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        let look = &self.look;
        match prop {
            Prop::Background(ColorValue::Rgba(color)) => {
                look.fill.set(color);
                self.show_face()?;
            }
            Prop::BorderColor(ColorValue::Rgba(color)) => {
                look.line.set(color);
                self.show_face()?;
            }
            Prop::BorderWidth(width) => {
                look.width.set(width);
                self.show_face()?;
                look.cut()?;
                self.panel.cast::<IUIElement>()?.InvalidateArrange()?;
            }
            Prop::CornerRadius(radius) => self.set_radii(CornerRadii::all(radius))?,
            Prop::CornerRadii(radii) => self.set_radii(radii)?,
            Prop::Shadow(None) => {
                look.shadow.set(None);
                self.show_shadow()?;
            }
            Prop::Shadow(Some(shadow)) => {
                let ColorValue::Rgba(color) = shadow.color else {
                    return Ok(Some(Prop::Shadow(Some(shadow))));
                };
                look.shadow.set(Some((shadow, color)));
                self.show_shadow()?;
            }
            Prop::Opacity(opacity) => self.fading.set(opacity)?,
            Prop::PointerEvents(mask) => {
                self.pointer.set_mask(mask)?;
                self.show_face()?;
            }
            Prop::Clickable(on) => {
                self.pointer.set_clickable(on)?;
                self.show_face()?;
            }
            Prop::Enabled(on) => {
                self.pointer.set_enabled(on);
                self.show_keys()?;
            }
            Prop::Focusable(on) => {
                self.focusable.set(on);
                self.show_keys()?;
                self.show_face()?;
            }
            // What comes later lies over it anyway.
            Prop::Backdrop(_) => {}
            // The content tells the field in it.
            Prop::FieldChrome(_) => {}
            // The content knows which button a key clicks.
            Prop::ButtonRole(_) => {}
            Prop::Hoverable(on) => {
                self.pointer.set_hoverable(on)?;
                self.show_face()?;
            }
            // Shown by the content, where the pointer is on the surface.
            Prop::Cursor(kind) => {
                self.has_cursor.set(kind != CursorKind::Default);
                self.show_face()?;
            }
            Prop::Tooltip(text) => {
                self.has_tooltip.set(!text.is_empty());
                self.show_face()?;
            }
            Prop::AccessibilityRole(role) => {
                look.role.set(Some(role));
                self.show_keys()?;
            }
            // Nothing here blurs what is behind it: the background is all
            // there is, as with the controls of Windows.
            Prop::Material(_) => {}
            other => return self.set_state(other),
        }
        Ok(None)
    }

    fn read(&self) -> Result<Read> {
        Ok(Read {
            opacity: Some(self.fading.shown()?),
            ..Read::default()
        })
    }

    fn children(&self) -> Result<Option<UIElementCollection>> {
        Ok(Some(self.look.canvas.cast::<IPanel>()?.Children()?))
    }

    fn cancel(&self, hidden: bool) {
        self.pointer.cancel(hidden);
    }

    fn pointer(&self) -> Option<&Pointer> {
        Some(&self.pointer)
    }

    fn shows_inside(&self, at: (f32, f32), size: (f32, f32)) -> bool {
        let look = &self.look;
        is_within(at, size, look.radii.get(), look.width.get())
    }

    fn offers(&self, action: AccessibilityAction) -> bool {
        self.pointer.is_enabled() && self.look.states.borrow().actions().offers(action)
    }

    fn ring(&self, ring: Option<Ring>) -> Result<()> {
        self.ring.show(&self.panel, ring)
    }

    fn choice(&self) -> Option<Choice> {
        let (names, chosen) = self.look.choice()?;
        Some(Choice {
            names,
            chosen,
            is_enabled: self.pointer.is_enabled(),
        })
    }

    fn keys(&self) -> Option<Keys> {
        // An unavailable day of the calendar still has the focus and the keys.
        let day = self.look.role.get() == Some(AccessibilityRole::Cell);
        let on = self.pointer.is_enabled();
        Some(Keys {
            takes: self.focusable.get() && (on || day),
            click: self.pointer.is_clickable() && on,
        })
    }
}

impl Surface {
    /// What assistive technology is told of the state.
    fn set_state(&self, prop: Prop) -> Result<Option<Prop>> {
        let look = &self.look;
        let (was, options) = (look.said(), look.choice());
        // Nothing borrowed after this: what is told is asked for at once.
        let other = look.states.borrow_mut().set(prop);
        if other.is_some() {
            return Ok(other);
        }
        let panel = self.element()?;
        // A divider's value moves with the window too, which is news only to who has
        // the focus on it.
        let divider = self.look.role() == AccessibilityRole::Separator;
        if !divider || panel.FocusState()? != FocusState::Unfocused {
            panel::tell(&panel, &was, &look.said());
        }
        match (options, look.choice()) {
            (None, None) => {}
            (Some((names, was)), Some((now_names, now))) if names == now_names => {
                if was != now {
                    panel::tell_chosen(&look.options(), was, now);
                }
            }
            // Others, or the first, or none any more.
            _ => panel::tell_options(&panel),
        }
        Ok(None)
    }

    /// Whether Tab and a press give it the focus.
    fn show_keys(&self) -> Result<()> {
        let takes = self.keys().is_some_and(|keys| keys.takes);
        self.panel.cast::<IUIElement>()?.SetIsTabStop(takes)?;
        self.pointer.set_focusable(takes)
    }

    fn set_radii(&self, radii: CornerRadii) -> Result<()> {
        self.look.radii.set(radii);
        self.show_face()?;
        self.look.cut()?;
        self.show_shadow()
    }

    /// The background and the border, and whether the pointer is on them.
    fn show_face(&self) -> Result<()> {
        let look = &self.look;
        let (fill, line, width) = (look.fill.get(), look.line.get(), look.width.get());
        let wanted = self.pointer.is_wanted() || self.has_cursor.get() || self.has_tooltip.get();
        let made = look.face.borrow().clone();
        let face = match made {
            Some(face) => face,
            None if wanted || fill.a > 0 || (line.a > 0 && width > 0.0) => {
                let face = Border::new()?;
                // The background is under a border that lets it through.
                face.cast::<IBorder>()?
                    .SetBackgroundSizing(BackgroundSizing::OuterBorderEdge)?;
                let before = u32::from(look.cast.borrow().is_some());
                self.parts.InsertAt(before, &face.cast::<UIElement>()?)?;
                *look.face.borrow_mut() = Some(face.clone());
                face
            }
            None => return Ok(()),
        };
        let border = face.cast::<IBorder>()?;
        // A clear brush, not none: the pointer goes through none.
        border.SetBackground(&brush(fill)?)?;
        border.SetBorderBrush(&brush(line)?)?;
        border.SetBorderThickness(all_round(width))?;
        border.SetCornerRadius(corners(drawn_radii(look.radii.get(), width)))?;
        face.cast::<IUIElement>()?.SetIsHitTestVisible(wanted)
    }

    fn show_shadow(&self) -> Result<()> {
        let look = &self.look;
        let made = look.cast.borrow().clone();
        let Some((shadow, color)) = look.shadow.get() else {
            // Its memory goes with it.
            if look.cast.take().is_some() {
                self.parts.RemoveAt(0)?;
            }
            return look.reach();
        };
        let cast = match made {
            Some(cast) => cast,
            None => {
                let cast = Rc::new(Cast::new()?);
                self.parts.InsertAt(0, &cast.host.cast::<UIElement>()?)?;
                *look.cast.borrow_mut() = Some(cast.clone());
                cast
            }
        };
        cast.look(color, (shadow.offset_x, shadow.offset_y), shadow.blur)?;
        cast.place(look.size.get(), drawn_radii(look.radii.get(), 0.0))?;
        look.reach()
    }
}

impl Look {
    /// The options, as the core gave them.
    fn choice(&self) -> Option<(Vec<String>, usize)> {
        let states = self.states.borrow();
        let (names, chosen) = states.options(self.role())?;
        Some((names.to_vec(), chosen))
    }

    /// Cut what is inside at the inner side of the border.
    fn cut(&self) -> Result<()> {
        let width = self.width.get();
        let radii = inner_radii(self.radii.get(), width);
        let inside = self.inside.cast::<IBorder>()?;
        inside.SetCornerRadius(corners(radii))?;
        // A `Border` with square corners cuts nothing.
        let clip = (radii == [0.0; 4]).then_some(&self.square);
        self.inside.cast::<IUIElement>()?.SetClip(clip)?;
        (self.inside.cast::<IFrameworkElement>()?).SetMargin(all_round(width))?;
        // The children's places count from the outside.
        self.canvas
            .cast::<IFrameworkElement>()?
            .SetMargin(all_round(-width))
    }

    fn reach(&self) -> Result<()> {
        // A shadow ends at three times its sigma.
        let reach = self.shadow.get().map_or(0.0, |(shadow, _)| {
            1.5 * shadow.blur + shadow.offset_x.abs().max(shadow.offset_y.abs())
        });
        let fading = self.fading.borrow().upgrade();
        match fading {
            Some(fading) => fading.reach(reach),
            None => Ok(()),
        }
    }
}

impl Parts for Look {
    fn arrange(&self, panel: &UIElementCollection, size: Size) -> Result<()> {
        let whole = rect(0.0, 0.0, size.width, size.height);
        for part in &**panel {
            part.cast::<IUIElement>()?.Arrange(whole)?;
        }
        let width = self.width.get();
        let (w, h) = (
            (size.width - 2.0 * width).max(0.0),
            (size.height - 2.0 * width).max(0.0),
        );
        self.square
            .cast::<IRectangleGeometry>()?
            .SetRect(rect(0.0, 0.0, w, h))?;
        let size = (size.width, size.height);
        self.size.set(size);
        let cast = self.cast.borrow().clone();
        if let Some(cast) = cast {
            cast.place(size, drawn_radii(self.radii.get(), 0.0))?;
        }
        let fading = self.fading.borrow().upgrade();
        match fading {
            Some(fading) => fading.resize(size),
            None => Ok(()),
        }
    }

    fn role(&self) -> AccessibilityRole {
        let pointer = self.pointer.borrow().upgrade();
        let clickable = pointer.is_some_and(|pointer| pointer.is_clickable());
        self.role.get().unwrap_or(match clickable {
            true => AccessibilityRole::Button,
            false => AccessibilityRole::Group,
        })
    }

    /// Not one that says it is a mere group, and that has neither a name nor
    /// anything to do: it is there for the looks.
    fn is_exposed(&self, name: &str) -> bool {
        let pointer = self.pointer.borrow().upgrade();
        self.role.get() != Some(AccessibilityRole::Group)
            || !name.is_empty()
            || !self.states.borrow().actions().is_empty()
            || pointer.is_some_and(|pointer| pointer.is_clickable() || pointer.has_mask())
    }

    fn is_pressable(&self) -> bool {
        let pointer = self.pointer.borrow().upgrade();
        pointer.is_some_and(|pointer| pointer.is_clickable())
            || (self.states.borrow().actions()).offers(AccessibilityAction::Press)
    }

    fn is_enabled(&self) -> bool {
        let pointer = self.pointer.borrow().upgrade();
        (self.usable)() && pointer.is_none_or(|pointer| pointer.is_enabled())
    }

    fn press(&self) {
        let pointer = self.pointer.borrow().upgrade();
        let offers = (self.states.borrow().actions()).offers(AccessibilityAction::Press);
        match pointer {
            Some(pointer) if offers => pointer.act(AccessibilityAction::Press),
            Some(pointer) => pointer.click(),
            None => {}
        }
    }

    fn act(&self, action: AccessibilityAction) {
        let pointer = self.pointer.borrow().upgrade();
        if let Some(pointer) = pointer {
            pointer.act(action);
        }
    }

    /// A row of a drawn list.
    fn list(&self) -> Option<UIElement> {
        let row = self.role.get() == Some(AccessibilityRole::ListItem);
        row.then(|| self.drawn.list()).flatten()
    }

    fn said(&self) -> Said {
        self.states.borrow().said(self.role())
    }

    fn set_value(&self, range: &Limits, value: f64) -> bool {
        let Some(pointer) = self.pointer.borrow().upgrade() else {
            return false;
        };
        if range.is_asked {
            pointer.adjust(value);
            return true;
        }
        // A drawn slider hears it as a press on its track, whose parts are
        // what is filled, the thumb and the rest.
        let thumb = match self.drawn.parts()[..] {
            [_, (_, width), _] => width,
            _ => 0.0,
        };
        let (width, height) = self.size.get();
        pointer.press_at((range.place(value, width, thumb), height / 2.0))
    }

    /// None if they are not drawn one by one.
    fn options(&self) -> Vec<UIElement> {
        let count = self.choice().map_or(0, |(names, _)| names.len());
        let parts = match count {
            0 => Vec::new(),
            _ => self.drawn.parts(),
        };
        match parts.len() == count {
            true => parts.into_iter().map(|(element, _)| element).collect(),
            false => Vec::new(),
        }
    }

    fn chosen(&self) -> usize {
        self.choice().map_or(0, |(_, chosen)| chosen)
    }

    fn option(&self) -> Option<Part> {
        self.drawn.option()
    }
}

pub(super) fn brush(Rgba { r, g, b, a }: Rgba) -> Result<Brush> {
    SolidColorBrush::CreateInstanceWithColor(Color { a, r, g, b })?.cast()
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

pub(super) fn all_round(width: f32) -> Thickness {
    let width = f64::from(width);
    Thickness {
        left: width,
        top: width,
        right: width,
        bottom: width,
    }
}

pub(super) fn corners(radii: [f32; 4]) -> CornerRadius {
    let [top_left, top_right, bottom_right, bottom_left] = radii.map(f64::from);
    CornerRadius {
        top_left,
        top_right,
        bottom_right,
        bottom_left,
    }
}
