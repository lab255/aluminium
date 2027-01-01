//! `Image`: a picture from a file, in WinUI's `Image`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::rc::Rc;
use std::time::SystemTime;

use aluminium_core::protocol::{ImageFit, Prop};
use windows_core::Interface;

use super::{file_uri, Control, Made, Read};
use crate::bindings::*;
use crate::handler;
use crate::xaml::panel::control_type;
use crate::xaml::Result;

pub struct Picture {
    image: Image,
    /// The file, for the message when it does not load.
    source: Rc<RefCell<String>>,
}

type Stamp = Option<(SystemTime, u64)>;

thread_local! {
    /// The files XAML may keep by their URI, as they were when first shown.
    static SEEN: RefCell<HashMap<String, Stamp>> = RefCell::default();
}

/// It tells the core nothing.
pub fn make() -> Result<Made<Picture>> {
    let image = Image::new()?;
    image.SetStretch(Stretch::Uniform)?;
    let source = Rc::new(RefCell::new(String::new()));
    let name = source.clone();
    let failed = image.ImageFailed(handler!(move |args: ExceptionRoutedEventArgs| {
        eprintln!(
            "aluminium-winui: the picture {:?} does not load: {}",
            name.borrow(),
            args.ErrorMessage().unwrap_or_default()
        );
    }))?;
    Ok(Made {
        events: vec![failed],
        kind: Rc::new(Picture { image, source }),
    })
}

impl Control for Picture {
    fn element(&self) -> Result<UIElement> {
        self.image.cast()
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        match prop {
            Prop::Source(path) => {
                let picture = load(&path)?;
                *self.source.borrow_mut() = path;
                self.image.SetSource(picture.as_ref())?;
            }
            Prop::Fit(fit) => self.image.SetStretch(match fit {
                ImageFit::Cover => Stretch::UniformToFill,
                ImageFit::Stretch => Stretch::Fill,
                _ => Stretch::Uniform,
            })?,
            Prop::AccessibilityRole(role) => {
                let (kind, name) = control_type(role);
                AutomationProperties::SetAutomationControlType(&self.element()?, kind)?;
                let object = self.image.cast::<DependencyObject>()?;
                let name = name.unwrap_or_default();
                AutomationProperties::SetLocalizedControlType(&object, name)?;
            }
            // Apple's symbols: empty here, as the contract says, and so is
            // the tint only they have.
            Prop::Symbol(_) | Prop::ImageTint(_) => {}
            other => return Ok(Some(other)),
        }
        Ok(None)
    }

    fn read(&self) -> Result<Read> {
        Ok(Read::default())
    }
}

/// The picture for a path, relative to the working directory or absolute.
/// None for a file that cannot be read: XAML might still have what was in it.
fn load(path: &str) -> Result<Option<ImageSource>> {
    if path.is_empty() {
        return Ok(None);
    }
    let uri = std::path::absolute(path)
        .ok()
        .and_then(|p| file_uri::from_path(p.to_str()?));
    let Some(uri) = uri else {
        eprintln!("aluminium-winui: {path:?} is no picture's path");
        return Ok(None);
    };
    let stamp = match File::open(path).and_then(|file| file.metadata()) {
        Ok(m) => m.modified().ok().map(|time| (time, m.len())),
        Err(error) => return Ok(unreadable(path, &error)),
    };
    let picture = BitmapImage::new()?;
    let changed = SEEN.with_borrow_mut(|seen| *seen.entry(uri.clone()).or_insert(stamp) != stamp);
    // XAML keeps pictures by their URI: for a file that was written again it
    // gets the bytes.
    if changed {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => stream(&bytes)?,
            Err(error) => return Ok(unreadable(path, &error)),
        };
        if let Err(error) = picture.cast::<IBitmapSource>()?.SetSource(&bytes) {
            return Ok(unreadable(path, &error));
        }
    } else {
        picture.SetUriSource(&Uri::CreateUri(&uri)?)?;
    }
    Ok(Some(picture.cast()?))
}

fn unreadable(path: &str, error: &dyn std::fmt::Display) -> Option<ImageSource> {
    eprintln!("aluminium-winui: the picture {path:?} does not load: {error}");
    None
}

fn stream(bytes: &[u8]) -> Result<InMemoryRandomAccessStream> {
    let stream = InMemoryRandomAccessStream::new()?;
    let start = stream.cast::<IRandomAccessStream>()?.GetOutputStreamAt(0)?;
    let writer = DataWriter::CreateDataWriter(&start)?;
    writer.WriteBytes(bytes)?;
    // To memory: there is nothing to wait for.
    writer
        .StoreAsync()?
        .cast::<windows_future::IAsyncOperation<u32>>()?
        .join()?;
    // Or the writer closes it as it goes.
    writer.DetachStream()?;
    Ok(stream)
}
