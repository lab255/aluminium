//! What a table is drawn with: elements of XAML's that are used again. Each is
//! told only what is another than before, and none goes: one that is not in use
//! shows nothing.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use aluminium_core::protocol::{Icon, Rgba, TextAlign, TextStyle};
use aluminium_core::view::fallback_path;
use windows_core::Interface;

use super::plan::{Area, Fill, Ink, Key, Plan, Sign, Words};
use crate::bindings::*;
use crate::kinds::outline::path_data;
use crate::kinds::surface;
use crate::xaml::fonts::{Font, Installed};
use crate::xaml::Result;

const XMLNS: &str = "http://schemas.microsoft.com/winfx/2006/xaml/presentation";

/// The colours in use. One of WinUI's follows the theme only if it comes from
/// text, so it is a style; one of the app's is a brush. A table that changes from
/// one to the other gets new elements: a brush would stay over the style's.
#[derive(Default)]
struct Inks {
    styles: RefCell<HashMap<(&'static str, &'static str), Style>>,
    brushes: RefCell<HashMap<[u8; 4], Brush>>,
}

/// The app's colours that are kept: more come only if it changes them all the time.
const BRUSHES: usize = 64;

impl Inks {
    /// Give `ink` to `element`, a `class`, as its `property`.
    fn put(
        &self,
        element: &UIElement,
        (class, property): (&'static str, &'static str),
        ink: Ink,
        give: impl FnOnce(&Brush) -> Result<()>,
    ) -> Result<()> {
        match ink {
            Ink::Theme(name) => {
                let known = self.styles.borrow().get(&(class, name)).cloned();
                let style = match known {
                    Some(style) => style,
                    None => {
                        let text = format!(
                            r#"<Style xmlns="{XMLNS}" TargetType="{class}"><Setter Property="{property}" Value="{{ThemeResource {name}}}"/></Style>"#
                        );
                        let style: Style = XamlReader::Load(&text)?.cast()?;
                        (self.styles.borrow_mut()).insert((class, name), style.clone());
                        style
                    }
                };
                element.cast::<IFrameworkElement>()?.SetStyle(&style)
            }
            Ink::App(color @ Rgba { r, g, b, a }) => {
                let known = self.brushes.borrow().get(&[r, g, b, a]).cloned();
                let brush = match known {
                    Some(brush) => brush,
                    None => {
                        let brush = surface::brush(color)?;
                        let mut brushes = self.brushes.borrow_mut();
                        if brushes.len() >= BRUSHES {
                            brushes.clear();
                        }
                        brushes.insert([r, g, b, a], brush.clone());
                        brush
                    }
                };
                give(&brush)
            }
        }
    }
}

/// One of the elements that are used again.
trait Slot: Sized {
    type Wish;
    /// By what an element is found again for the same thing.
    type Key: Eq + std::hash::Hash + Clone;
    /// What an element can only be made for.
    type Kind: Eq + std::hash::Hash;
    fn key(wish: &Self::Wish, at: usize) -> Self::Key;
    fn kind(wish: &Self::Wish) -> Self::Kind;
    fn make(wish: &Self::Wish) -> Result<Self>;
    fn element(&self) -> Result<UIElement>;
    fn put(&mut self, wish: Self::Wish, inks: &Inks) -> Result<()>;
    /// Show nothing.
    fn clear(&mut self) -> Result<()>;
}

type Used<S> = HashMap<<S as Slot>::Key, (<S as Slot>::Kind, S)>;

struct Pool<S: Slot> {
    canvas: Canvas,
    used: RefCell<Used<S>>,
    free: RefCell<HashMap<S::Kind, Vec<S>>>,
}

impl<S: Slot> Pool<S> {
    fn new(on: &UIElementCollection) -> Result<Self> {
        let canvas = Canvas::new()?;
        on.Append(&canvas.cast::<UIElement>()?)?;
        Ok(Self {
            canvas,
            used: RefCell::default(),
            free: RefCell::default(),
        })
    }

    /// Show `wishes`, and nothing else. Nothing is borrowed while XAML is called.
    /// Refused or not, every element that is in the canvas is kept.
    fn show(&self, wishes: Vec<S::Wish>, inks: &Inks) -> Result<()> {
        let (mut before, mut free) = (self.used.take(), self.free.take());
        let mut used = HashMap::with_capacity(wishes.len());
        let mut done = Ok(());
        let mut others = Vec::new();
        for (at, wish) in wishes.into_iter().enumerate() {
            let (key, kind) = (S::key(&wish, at), S::kind(&wish));
            match before.remove(&key) {
                Some((was, slot)) if was == kind => {
                    others.push((key, kind, Some(slot), wish));
                }
                was => {
                    if let Some((was, slot)) = was {
                        free.entry(was).or_default().push(slot);
                    }
                    others.push((key, kind, None, wish));
                }
            }
        }
        // What is not shown any more is there for what is new.
        for (_, (kind, slot)) in before {
            free.entry(kind).or_default().push(slot);
        }
        for (key, kind, slot, wish) in others {
            let slot = slot.or_else(|| free.get_mut(&kind)?.pop());
            let slot = match (slot, &done) {
                (Some(slot), _) => slot,
                (None, Err(_)) => continue,
                (None, Ok(())) => match self.add(&wish) {
                    Ok(slot) => slot,
                    Err(refused) => {
                        done = Err(refused);
                        continue;
                    }
                },
            };
            let mut slot = slot;
            if done.is_ok() {
                done = slot.put(wish, inks);
            }
            used.insert(key, (kind, slot));
        }
        for slot in free.values_mut().flatten() {
            done = done.and(slot.clear());
        }
        *self.used.borrow_mut() = used;
        *self.free.borrow_mut() = free;
        done
    }

    fn add(&self, wish: &S::Wish) -> Result<S> {
        let slot = S::make(wish)?;
        let all = self.canvas.cast::<IPanel>()?.Children()?;
        all.Append(&slot.element()?)?;
        Ok(slot)
    }
}

/// Tell XAML of `now` if it is another than `was`. Refused, it is told again.
fn change<T: PartialEq + Copy>(
    was: &mut Option<T>,
    now: T,
    tell: impl FnOnce(T) -> Result<()>,
) -> Result<()> {
    if *was != Some(now) {
        *was = None;
        tell(now)?;
        *was = Some(now);
    }
    Ok(())
}

fn place(element: &UIElement, was: &mut Option<(f64, f64)>, at: (f64, f64)) -> Result<()> {
    let (x, y) = was.unwrap_or((f64::NAN, f64::NAN));
    *was = None;
    if x != at.0 {
        Canvas::SetLeft(element, at.0)?;
    }
    if y != at.1 {
        Canvas::SetTop(element, at.1)?;
    }
    *was = Some(at);
    Ok(())
}

fn size(element: &UIElement, was: &mut Option<(f64, f64)>, (w, h): (f64, f64)) -> Result<()> {
    change(was, (w, h), |(w, h)| {
        let element = element.cast::<IFrameworkElement>()?;
        element.SetWidth(w)?;
        element.SetHeight(h)
    })
}

/// A fill, a marker or a line.
struct Box {
    border: Border,
    at: Option<(f64, f64)>,
    size: Option<(f64, f64)>,
    radius: Option<f32>,
    ink: Option<Ink>,
}

impl Slot for Box {
    type Wish = Fill;
    type Key = usize;
    type Kind = ();

    fn key(_: &Fill, at: usize) -> usize {
        at
    }

    fn kind(_: &Fill) {}

    fn make(_: &Fill) -> Result<Self> {
        Ok(Self {
            border: Border::new()?,
            at: None,
            size: None,
            radius: None,
            ink: None,
        })
    }

    fn element(&self) -> Result<UIElement> {
        self.border.cast()
    }

    fn put(&mut self, wish: Fill, inks: &Inks) -> Result<()> {
        let element = self.element()?;
        let (x, y, w, h): Area = wish.area;
        let look = self.border.cast::<IBorder>()?;
        change(&mut self.ink, wish.ink, |ink| {
            inks.put(&element, ("Border", "Background"), ink, |brush| {
                look.SetBackground(brush)
            })
        })?;
        change(&mut self.radius, wish.radius, |radius| {
            look.SetCornerRadius(surface::corners([radius; 4]))
        })?;
        place(&element, &mut self.at, (x, y))?;
        size(&element, &mut self.size, (w, h))
    }

    fn clear(&mut self) -> Result<()> {
        let element = self.element()?;
        size(&element, &mut self.size, (0.0, 0.0))
    }
}

/// An icon, made for its drawing.
struct Drawing {
    path: Path,
    at: Option<(f64, f64)>,
    side: Option<f64>,
    ink: Option<Ink>,
    shows: bool,
}

/// The side of the box that the core draws icons in, and their line there.
const ICON: f64 = 24.0;
const PEN: f64 = 2.0;

impl Slot for Drawing {
    type Wish = Sign;
    type Key = usize;
    type Kind = Icon;

    fn key(_: &Sign, at: usize) -> usize {
        at
    }

    fn kind(wish: &Sign) -> Icon {
        wish.icon
    }

    fn make(wish: &Sign) -> Result<Self> {
        let data = path_data(&fallback_path(wish.icon));
        let text = format!(
            r#"<Path xmlns="{XMLNS}" StrokeStartLineCap="Round" StrokeEndLineCap="Round" StrokeLineJoin="Round" Data="{data}"/>"#
        );
        Ok(Self {
            path: XamlReader::Load(&text)?.cast()?,
            at: None,
            side: None,
            ink: None,
            shows: true,
        })
    }

    fn element(&self) -> Result<UIElement> {
        self.path.cast()
    }

    fn put(&mut self, wish: Sign, inks: &Inks) -> Result<()> {
        let element = self.element()?;
        let shape = self.path.cast::<IShape>()?;
        change(&mut self.ink, wish.ink, |ink| {
            inks.put(&element, ("Path", "Stroke"), ink, |brush| {
                shape.SetStroke(brush)
            })
        })?;
        change(&mut self.side, wish.side, |side| {
            let scale = ScaleTransform::new()?;
            scale.SetScaleX(side / ICON)?;
            scale.SetScaleY(side / ICON)?;
            let data = self.path.cast::<IPath>()?.Data()?;
            data.cast::<IGeometry>()?
                .SetTransform(&scale.cast::<Transform>()?)?;
            shape.SetStrokeThickness((PEN * side / ICON).max(1.0))
        })?;
        place(&element, &mut self.at, wish.at)?;
        self.show(true)
    }

    fn clear(&mut self) -> Result<()> {
        self.show(false)
    }
}

impl Drawing {
    fn show(&mut self, on: bool) -> Result<()> {
        if self.shows != on {
            self.element()?
                .cast::<IUIElement>()?
                .SetVisibility(match on {
                    true => Visibility::Visible,
                    false => Visibility::Collapsed,
                })?;
            self.shows = on;
        }
        Ok(())
    }
}

/// A text.
struct Block {
    block: TextBlock,
    at: Option<(f64, f64)>,
    width: Option<f64>,
    text: String,
    font: Option<(Font, u32)>,
    /// A font of the app's own, as long as the text is drawn in it.
    face: Option<Arc<Installed>>,
    ink: Option<Ink>,
    align: Option<TextAlign>,
    lines: Option<u8>,
    ends: Option<bool>,
}

impl Slot for Block {
    type Wish = Words;
    type Key = Key;
    type Kind = ();

    fn key(wish: &Words, _: usize) -> Key {
        wish.key
    }

    fn kind(_: &Words) {}

    fn make(_: &Words) -> Result<Self> {
        let block = TextBlock::new()?;
        // A reader is told of the rows, not of the texts that they are drawn with.
        let object = block.cast::<DependencyObject>()?;
        AutomationProperties::SetAccessibilityView(&object, AccessibilityView::Raw)?;
        Ok(Self {
            block,
            at: None,
            width: None,
            text: String::new(),
            font: None,
            face: None,
            ink: None,
            align: None,
            lines: None,
            ends: None,
        })
    }

    fn element(&self) -> Result<UIElement> {
        self.block.cast()
    }

    fn put(&mut self, wish: Words, inks: &Inks) -> Result<()> {
        let (element, block) = (self.element()?, &self.block);
        change(&mut self.ink, wish.ink, |ink| {
            inks.put(&element, ("TextBlock", "Foreground"), ink, |brush| {
                block.SetForeground(brush)
            })
        })?;
        let font = font(&wish.style);
        if self.font != Some((font, wish.style.size.to_bits())) {
            self.font = None;
            block.SetFontSize(f64::from(wish.style.size))?;
            // The one before is in use until here.
            self.face = font.put(block)?;
            self.font = Some((font, wish.style.size.to_bits()));
        }
        change(&mut self.align, wish.align, |align| {
            block.SetTextAlignment(match align {
                TextAlign::Center => TextAlignment::Center,
                TextAlign::End => TextAlignment::Right,
                _ => TextAlignment::Left,
            })
        })?;
        change(&mut self.lines, wish.lines, |lines| {
            block.SetTextWrapping(match lines {
                0 | 1 => TextWrapping::NoWrap,
                _ => TextWrapping::Wrap,
            })?;
            block.SetMaxLines(lines.max(1).into())
        })?;
        change(&mut self.ends, wish.ends, |ends| {
            block.SetTextTrimming(match ends {
                true => TextTrimming::CharacterEllipsis,
                false => TextTrimming::Clip,
            })
        })?;
        change(&mut self.width, wish.width, |width| {
            element.cast::<IFrameworkElement>()?.SetWidth(width)
        })?;
        place(&element, &mut self.at, wish.at)?;
        self.say(wish.text)
    }

    fn clear(&mut self) -> Result<()> {
        self.say(String::new())
    }
}

impl Block {
    fn say(&mut self, text: String) -> Result<()> {
        if self.text != text {
            self.block.SetText(&text)?;
            self.text = text;
        }
        Ok(())
    }
}

fn font(style: &TextStyle) -> Font {
    Font {
        family: style.family,
        weight: style.weight.0,
        figures: style.figures,
    }
}

/// The header, or the rows: from back to front.
pub(super) struct Layer {
    pub canvas: Canvas,
    inks: Rc<Inks>,
    fills: Pool<Box>,
    marks: Pool<Box>,
    signs: Pool<Drawing>,
    words: Pool<Block>,
}

impl Layer {
    fn new(inks: &Rc<Inks>) -> Result<Self> {
        let canvas = Canvas::new()?;
        let on = canvas.cast::<IPanel>()?.Children()?;
        Ok(Self {
            fills: Pool::new(&on)?,
            marks: Pool::new(&on)?,
            signs: Pool::new(&on)?,
            words: Pool::new(&on)?,
            canvas,
            inks: inks.clone(),
        })
    }

    pub fn show(&self, plan: Plan) -> Result<()> {
        self.fills.show(plan.fills, &self.inks)?;
        self.marks.show(plan.marks, &self.inks)?;
        self.signs.show(plan.signs, &self.inks)?;
        self.words.show(plan.words, &self.inks)
    }
}

/// The header and the rows, each in a layer.
pub(super) fn layers() -> Result<[Layer; 2]> {
    let inks = Rc::default();
    Ok([Layer::new(&inks)?, Layer::new(&inks)?])
}
