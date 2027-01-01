//! Text in rows and columns, drawn by blocks of XAML's that are used again: for
//! views that show a small part of what they have.
//!
//! All of it is in one monospaced font. A row has the height of whole points, so
//! that all are equally far apart at every scale, whatever characters are in them.

use std::cell::RefCell;
use std::collections::HashMap;

use windows_core::Interface;

use crate::bindings::*;
use crate::xaml::Result;

/// The first that is there: Windows 11 has the one, all have the other.
const FACES: &str = "Cascadia Mono, Consolas";

/// How many characters are measured at once: a width comes in whole pixels.
const AT_ONCE: usize = 16;

/// The font, and what it measures, in points.
pub(super) struct Font {
    family: FontFamily,
    size: f64,
    /// A column.
    pub width: f64,
    /// A row.
    pub height: f64,
    /// It is in no window, and tells nobody of what it measures.
    ruler: TextBlock,
}

impl Font {
    pub fn new(size: f64) -> Result<Self> {
        let mut font = Self {
            family: FontFamily::CreateInstanceWithName(FACES)?,
            size,
            width: 0.0,
            height: 0.0,
            ruler: TextBlock::new()?,
        };
        font.ruler.SetFontFamily(&font.family)?;
        font.ruler.SetFontSize(size)?;
        let one = font.measured(&"0".repeat(8 * AT_ONCE))?;
        font.width = (f64::from(one.width) / (8 * AT_ONCE) as f64).max(1.0);
        font.height = f64::from(one.height).ceil().max(1.0);
        Ok(font)
    }

    /// How many columns `cluster` takes.
    pub fn columns(&self, cluster: &str) -> Result<f32> {
        // Between others: blanks at an end count for nothing.
        let text = format!("0{}0", cluster.repeat(AT_ONCE));
        let width = f64::from(self.measured(&text)?.width) / self.width - 2.0;
        Ok((width.max(0.0) / AT_ONCE as f64) as f32)
    }

    fn measured(&self, text: &str) -> Result<Size> {
        self.ruler.SetText(text)?;
        let ruler = self.ruler.cast::<IUIElement>()?;
        ruler.Measure(Size {
            width: f32::INFINITY,
            height: f32::INFINITY,
        })?;
        ruler.DesiredSize()
    }
}

/// A text at a place of the canvas, in points.
pub(super) struct Piece {
    /// What it is a part of: the same the next time, it keeps its block.
    pub key: (u64, usize, usize),
    pub at: (f64, f64),
    pub text: String,
}

struct Block {
    block: TextBlock,
    key: Option<(u64, usize, usize)>,
    at: (f64, f64),
    text: String,
}

/// The blocks.
pub(super) struct Blocks {
    pub canvas: Canvas,
    /// The theme's brush that they draw with; `None`: as all text.
    brush: Option<&'static str>,
    all: RefCell<Vec<Block>>,
}

impl Blocks {
    pub fn new(brush: Option<&'static str>) -> Result<Self> {
        let canvas = Canvas::new()?;
        canvas.cast::<IUIElement>()?.SetIsHitTestVisible(false)?;
        Ok(Self {
            canvas,
            brush,
            all: RefCell::default(),
        })
    }

    /// Show `pieces`, and nothing else.
    pub fn show(&self, font: &Font, pieces: Vec<Piece>) -> Result<()> {
        // Nothing is borrowed while XAML is called.
        let mut free = self.all.take();
        let places: HashMap<_, _> = (free.iter().enumerate())
            .filter_map(|(i, block)| Some((block.key?, i)))
            .collect();
        let mut kept: Vec<Option<Block>> = free.drain(..).map(Some).collect();
        let mut used: Vec<Option<Block>> = (pieces.iter())
            .map(|piece| kept[*places.get(&piece.key)?].take())
            .collect();
        let mut rest = kept.into_iter().flatten();
        // Refused or not, every block that is in the canvas is kept: the next change
        // finds what this one did not clear.
        let mut all = Vec::new();
        let mut done = Ok(());
        for (piece, used) in pieces.into_iter().zip(&mut used) {
            if done.is_err() {
                break;
            }
            match used
                .take()
                .or_else(|| rest.next())
                .map_or_else(|| self.add(font), Ok)
            {
                Ok(mut block) => {
                    done = block.put(piece);
                    all.push(block);
                }
                Err(refused) => done = Err(refused),
            }
        }
        for mut block in used.into_iter().flatten().chain(rest) {
            done = done.and(block.clear());
            all.push(block);
        }
        *self.all.borrow_mut() = all;
        done
    }

    /// The font is another one.
    pub fn dress(&self, font: &Font) -> Result<()> {
        let blocks: Vec<_> = (self.all.borrow().iter())
            .map(|block| block.block.clone())
            .collect();
        blocks.iter().try_for_each(|block| dress(block, font))
    }

    fn add(&self, font: &Font) -> Result<Block> {
        let block = match self.brush {
            Some(brush) => themed("TextBlock", "Foreground", brush)?.cast()?,
            None => TextBlock::new()?,
        };
        dress(&block, font)?;
        // A reader is told of the whole text, not of the part that shows.
        let object = block.cast::<DependencyObject>()?;
        AutomationProperties::SetAccessibilityView(&object, AccessibilityView::Raw)?;
        let all = self.canvas.cast::<IPanel>()?.Children()?;
        all.Append(&block.cast::<UIElement>()?)?;
        Ok(Block {
            block,
            key: None,
            at: (0.0, 0.0),
            text: String::new(),
        })
    }
}

/// An element with a brush of the theme's: it follows the theme only if it comes from
/// text.
fn themed(class: &str, property: &str, brush: &str) -> Result<UIElement> {
    let text = format!(
        r#"<{class} xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" {property}="{{ThemeResource {brush}}}"/>"#
    );
    XamlReader::Load(&text)?.cast()
}

/// What marks the selected text, behind it.
pub(super) struct Marks {
    pub canvas: Canvas,
    brush: &'static str,
    /// Each with its place and its size; those without one are not in use.
    all: RefCell<Vec<(UIElement, Option<Mark>)>>,
}

/// In points: left, top, width and height.
pub(super) type Mark = (f64, f64, f64, f64);

impl Marks {
    pub fn new(brush: &'static str) -> Result<Self> {
        let canvas = Canvas::new()?;
        canvas.cast::<IUIElement>()?.SetIsHitTestVisible(false)?;
        Ok(Self {
            canvas,
            brush,
            all: RefCell::default(),
        })
    }

    /// Show `marks`, and nothing else.
    pub fn show(&self, marks: Vec<Mark>) -> Result<()> {
        // Nothing is borrowed while XAML is called. Refused or not, all are kept.
        let mut all = self.all.take();
        let done = self.put(&mut all, marks);
        *self.all.borrow_mut() = all;
        done
    }

    fn put(&self, all: &mut Vec<(UIElement, Option<Mark>)>, marks: Vec<Mark>) -> Result<()> {
        let list = self.canvas.cast::<IPanel>()?.Children()?;
        while all.len() < marks.len() {
            let mark = themed("Border", "Background", self.brush)?;
            list.Append(&mark)?;
            all.push((mark, None));
        }
        let wanted = marks.into_iter().map(Some).chain(std::iter::repeat(None));
        for ((mark, is), want) in all.iter_mut().zip(wanted) {
            if *is == want {
                continue;
            }
            let frame = mark.cast::<IFrameworkElement>()?;
            let (left, top, width, height) = want.unwrap_or_default();
            // Refused half-way, it is equal to nothing.
            *is = Some((f64::NAN, f64::NAN, f64::NAN, f64::NAN));
            frame.SetWidth(width)?;
            frame.SetHeight(height)?;
            Canvas::SetLeft(&*mark, left)?;
            Canvas::SetTop(&*mark, top)?;
            *is = want;
        }
        Ok(())
    }
}

fn dress(block: &TextBlock, font: &Font) -> Result<()> {
    block.SetFontFamily(&font.family)?;
    block.SetFontSize(font.size)?;
    block.SetLineStackingStrategy(LineStackingStrategy::BlockLineHeight)?;
    block.SetLineHeight(font.height)
}

impl Block {
    fn put(&mut self, piece: Piece) -> Result<()> {
        if self.text != piece.text {
            self.block.SetText(&piece.text)?;
            self.text = piece.text;
        }
        let element = self.block.cast::<UIElement>()?;
        if self.at.0 != piece.at.0 {
            Canvas::SetLeft(&element, piece.at.0)?;
            self.at.0 = piece.at.0;
        }
        if self.at.1 != piece.at.1 {
            Canvas::SetTop(&element, piece.at.1)?;
            self.at.1 = piece.at.1;
        }
        self.key = Some(piece.key);
        Ok(())
    }

    fn clear(&mut self) -> Result<()> {
        self.key = None;
        if !self.text.is_empty() {
            self.block.SetText("")?;
            self.text.clear();
        }
        Ok(())
    }
}
