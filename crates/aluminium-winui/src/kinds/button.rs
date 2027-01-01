//! `Button`: WinUI's `Button`, in each of the four styles.

use std::cell::Cell;
use std::rc::Rc;

use aluminium_core::protocol::{ButtonRole, ButtonStyle, Event, Prop, WidgetId};
use windows_core::Interface;

use super::{Control, Made, Read, Tell};
use crate::bindings::*;
use crate::handler;
use crate::xaml::{boxed, Result};

pub struct Button {
    button: crate::bindings::Button,
    style: Cell<ButtonStyle>,
    role: Cell<ButtonRole>,
}

pub fn make(id: WidgetId, tell: Tell) -> Result<Made<Button>> {
    let button: crate::bindings::Button = tell.control()?;
    let click = button
        .cast::<IButtonBase>()?
        .Click(handler!(move || tell(Event::Clicked { id })))?;
    Ok(Made {
        events: vec![click],
        kind: Rc::new(Button {
            button,
            style: Cell::default(),
            role: Cell::default(),
        }),
    })
}

impl Control for Button {
    fn element(&self) -> Result<UIElement> {
        self.button.cast()
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        match prop {
            Prop::Text(text) => self
                .button
                .cast::<IContentControl>()?
                .SetContent(&boxed(&text))?,
            Prop::FontSize(size) => self.button.cast::<IControl>()?.SetFontSize(size.into())?,
            Prop::ButtonStyle(style) => {
                self.style.set(style);
                self.look()?;
            }
            Prop::ButtonRole(role) => {
                self.role.set(role);
                self.look()?;
            }
            // WinUI has one size, and the docs say so.
            Prop::ControlSize(_) => {}
            other => return Ok(Some(other)),
        }
        Ok(None)
    }

    fn read(&self) -> Result<Read> {
        let content = self.button.cast::<IContentControl>()?.Content()?;
        let text = content.cast::<windows_reference::IReference<windows_core::HSTRING>>()?;
        Ok(Read {
            text: Some(text.Value()?.to_string_lossy()),
            style: Some(self.style.get()),
            ..Read::default()
        })
    }
}

impl Button {
    /// The window's default button is the accent one, unless the app gave it
    /// another style, as in `aluminium-windows`.
    fn look(&self) -> Result<()> {
        let name = match (self.role.get(), self.style.get()) {
            (ButtonRole::Default, ButtonStyle::Bordered) | (_, ButtonStyle::Prominent) => {
                "AccentButtonStyle"
            }
            (_, ButtonStyle::Bordered) => "DefaultButtonStyle",
            // Text in the accent colour; a surface under it with the pointer.
            (_, ButtonStyle::Link) => "TextBlockButtonStyle",
            _ => return self.dress(PLAIN),
        };
        self.dress(&format!(
            r#"<Button {XMLNS} Style="{{StaticResource {name}}}"/>"#
        ))
    }

    /// Give it the style and the resources of the button in `text`. Only
    /// XAML's own reader finds a style of WinUI's by name.
    fn dress(&self, text: &str) -> Result<()> {
        let model: IFrameworkElement = XamlReader::Load(text)?.cast()?;
        let resources = model.Resources()?;
        // A dictionary has one owner.
        model.SetResources(None)?;
        let ours = self.button.cast::<IFrameworkElement>()?;
        ours.SetResources(&resources)?;
        ours.SetStyle(&model.Style()?)?;
        // As wide as the core measures it, whatever the style.
        self.button.cast::<IControl>()?.SetPadding(Thickness {
            left: 11.0,
            top: 5.0,
            right: 11.0,
            bottom: 6.0,
        })
    }
}

const XMLNS: &str = r#"xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml""#;

/// The default one with nothing to see at rest: the resources its template
/// asks for, in WinUI's subtle colours.
const PLAIN: &str = r#"<Button xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml" Style="{StaticResource DefaultButtonStyle}"><Button.Resources><ResourceDictionary><StaticResource x:Key="ButtonBackground" ResourceKey="SubtleFillColorTransparentBrush"/><StaticResource x:Key="ButtonBackgroundPointerOver" ResourceKey="SubtleFillColorSecondaryBrush"/><StaticResource x:Key="ButtonBackgroundPressed" ResourceKey="SubtleFillColorTertiaryBrush"/><StaticResource x:Key="ButtonBackgroundDisabled" ResourceKey="SubtleFillColorTransparentBrush"/><StaticResource x:Key="ButtonBorderBrush" ResourceKey="SubtleFillColorTransparentBrush"/><StaticResource x:Key="ButtonBorderBrushPointerOver" ResourceKey="SubtleFillColorTransparentBrush"/><StaticResource x:Key="ButtonBorderBrushPressed" ResourceKey="SubtleFillColorTransparentBrush"/><StaticResource x:Key="ButtonBorderBrushDisabled" ResourceKey="SubtleFillColorTransparentBrush"/></ResourceDictionary></Button.Resources></Button>"#;
