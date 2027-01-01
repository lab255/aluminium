//! `Divider`: a line in the colour that WinUI's theme has for one, as long as the
//! core makes it. WinUI has no control for it.

use std::rc::Rc;

use aluminium_core::protocol::{AccessibilityRole, Prop};
use windows_core::Interface;

use super::{Control, Made, Read};
use crate::bindings::*;
use crate::xaml::panel::{self, Parts};
use crate::xaml::Result;

/// From text, as no code can name a theme's brush.
const LINE: &str = r#"<Border xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" Background="{ThemeResource DividerStrokeColorDefaultBrush}"/>"#;

pub struct Divider {
    panel: Panel,
}

struct Line;

impl Parts for Line {
    fn arrange(&self, panel: &UIElementCollection, size: Size) -> Result<()> {
        for part in &**panel {
            part.cast::<IUIElement>()?.Arrange(Rect {
                x: 0.0,
                y: 0.0,
                width: size.width,
                height: size.height,
            })?;
        }
        Ok(())
    }

    fn role(&self) -> AccessibilityRole {
        AccessibilityRole::Separator
    }

    fn is_exposed(&self, _name: &str) -> bool {
        true
    }

    fn is_pressable(&self) -> bool {
        false
    }

    fn is_enabled(&self) -> bool {
        true
    }

    fn press(&self) {}
}

/// It tells the core nothing.
pub fn make() -> Result<Made<Divider>> {
    let panel = panel::make(Rc::new(Line))?;
    let line: UIElement = XamlReader::Load(LINE)?.cast()?;
    panel.cast::<IPanel>()?.Children()?.Append(&line)?;
    Ok(Made {
        events: Vec::new(),
        kind: Rc::new(Divider { panel }),
    })
}

impl Control for Divider {
    fn element(&self) -> Result<UIElement> {
        self.panel.cast()
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        Ok(Some(prop))
    }

    fn read(&self) -> Result<Read> {
        Ok(Read::default())
    }
}
