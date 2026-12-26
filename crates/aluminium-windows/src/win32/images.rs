//! `Image` widgets: WIC decoding and scaling into a DIB.

use std::ffi::c_void;
use std::rc::Rc;
use std::time::SystemTime;

use aluminium_core::protocol::{Icon, ImageFit, Rgba, SystemColor, WidgetId};

use super::state::Shared;
use super::util::{session_com, wide};
use super::widgets::composite;
use crate::logic::to_px;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{GENERIC_READ, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmap, IWICImagingFactory,
    WICBitmapCacheOnLoad, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand, WICRect,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, IMAGE_BITMAP, STM_SETIMAGE};

// ---------------------------------------------------------------------------
// Images
// ---------------------------------------------------------------------------

/// A decoded image, kept so a frame-size change re-scales from memory
/// instead of reading and decoding the file again.
pub(super) struct CachedImage {
    bitmap: IWICBitmap,
    /// The file's modification time and length when it was decoded; a
    /// mismatch means the file changed and is decoded again.
    stamp: Option<(SystemTime, u64)>,
}

fn file_stamp(path: &str) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// The decoded first frame of `source`, from the cache when the file is
/// unchanged.
fn decoded(
    shared: &Rc<Shared>,
    factory: &IWICImagingFactory,
    source: &str,
) -> windows::core::Result<IWICBitmap> {
    let stamp = file_stamp(source);
    if let Some(cached) = shared.images.borrow().get(source) {
        if cached.stamp.is_some() && cached.stamp == stamp {
            return Ok(cached.bitmap.clone());
        }
    }
    let path_w = wide(source);
    // SAFETY: path_w is NUL-terminated and outlives the call; all WIC
    // objects are reference-counted COM pointers used on this thread.
    let bitmap = unsafe {
        let decoder = factory.CreateDecoderFromFilename(
            PCWSTR(path_w.as_ptr()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?;
        let frame = decoder.GetFrame(0)?;
        // Decode now, into memory owned by the bitmap (the decoder and file
        // handle are released when this scope ends).
        factory.CreateBitmapFromSource(&frame, WICBitmapCacheOnLoad)?
    };
    shared.images.borrow_mut().insert(
        source.to_string(),
        CachedImage {
            bitmap: bitmap.clone(),
            stamp,
        },
    );
    Ok(bitmap)
}

/// Drop decoded images no live `Image` widget shows any more.
pub(super) fn prune_image_cache(shared: &Rc<Shared>) {
    let st = shared.state.borrow();
    shared.images.borrow_mut().retain(|path, _| {
        st.widgets
            .values()
            .any(|w| w.image.as_ref().is_some_and(|img| &img.source == path))
    });
}

/// The shared WIC factory, created on first use, under the session's COM
/// initialization; any real problem surfaces at CoCreateInstance.
pub(super) fn wic_factory(shared: &Rc<Shared>) -> Option<IWICImagingFactory> {
    if let Some(factory) = shared.wic.borrow().as_ref() {
        return Some(factory.clone());
    }
    session_com(shared);
    // SAFETY: standard in-process WIC factory activation.
    let created: windows::core::Result<IWICImagingFactory> =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) };
    match created {
        Ok(factory) => {
            *shared.wic.borrow_mut() = Some(factory.clone());
            Some(factory)
        }
        Err(e) => {
            eprintln!("aluminium: creating the WIC factory failed: {e}");
            None
        }
    }
}

/// (Re-)decode an `Image` widget's source into a DIB matching its frame in
/// device pixels and hand it to the STATIC. `force` re-renders even at an
/// unchanged pixel size (Source/Fit changes); SetFrame passes `false` so
/// pure moves keep the bitmap. A source that fails to load renders empty.
pub(super) fn refresh_image(shared: &Rc<Shared>, id: WidgetId, force: bool) {
    let (hwnd, source, fit, w_px, h_px, bg, behind, symbol) = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        let Some(img) = w.image.as_ref() else {
            return;
        };
        let dpi = st.windows.get(&w.window.0).map(|d| d.dpi).unwrap_or(96);
        let (w_px, h_px) = (to_px(w.frame.width, dpi), to_px(w.frame.height, dpi));
        let palette = super::appearance::Palette::of(&st, w.window);
        let behind = super::behind::behind(&st, id);
        let bg = behind.color(palette.face());
        let over = (bg, behind.cut());
        if !force && (w_px, h_px) == img.size_px && img.behind == Some(over) {
            return;
        }
        let symbol = img.symbol.clone().map(|name| {
            let tint = img.tint.map_or_else(
                || super::appearance::system_rgba(SystemColor::Label, palette),
                |c| super::appearance::resolve(c, palette),
            );
            (name, composite(tint, bg))
        });
        (
            w.hwnd,
            img.source.clone(),
            img.fit,
            w_px,
            h_px,
            bg,
            behind,
            symbol,
        )
    };
    let hbitmap = if let Some((name, tint)) = symbol.filter(|_| w_px > 0 && h_px > 0) {
        render_symbol(shared, &name, tint, w_px, h_px, bg)
            .map(|pixels| super::draw::clip_pixels(shared, &behind, (w_px, h_px), pixels))
            .and_then(|pixels| create_frame_dib(w_px, h_px, &pixels))
            .unwrap_or_default()
    } else if !source.is_empty() && w_px > 0 && h_px > 0 {
        wic_factory(shared)
            .and_then(|factory| render_image_pixels(shared, &factory, &source, fit, w_px, h_px, bg))
            .map(|pixels| super::draw::clip_pixels(shared, &behind, (w_px, h_px), pixels))
            .and_then(|pixels| create_frame_dib(w_px, h_px, &pixels))
            .unwrap_or_default()
    } else {
        HBITMAP::default()
    };
    let old = {
        let mut st = shared.state.borrow_mut();
        let Some(img) = st.widgets.get_mut(&id.0).and_then(|w| w.image.as_mut()) else {
            return;
        };
        img.size_px = (w_px, h_px);
        img.behind = Some((bg, behind.cut()));
        std::mem::replace(&mut img.hbitmap, hbitmap)
    };
    // SAFETY: STM_SETIMAGE swaps the displayed bitmap and raises no
    // core-visible events. The handle it returns is either our previous DIB
    // or — when comctl32 v6 pre-multiplied its own copy of an alpha bitmap —
    // that control-owned copy; each distinct handle is deleted exactly once,
    // and the control auto-destroys any copy it made itself.
    unsafe {
        let prev = SendMessageW(
            hwnd,
            STM_SETIMAGE,
            Some(WPARAM(IMAGE_BITMAP.0 as usize)),
            Some(LPARAM(hbitmap.0 as isize)),
        );
        let prev = HBITMAP(prev.0 as *mut c_void);
        if !prev.0.is_null() && prev != hbitmap {
            let _ = DeleteObject(prev.into());
        }
        if !old.0.is_null() && old != prev && old != hbitmap {
            let _ = DeleteObject(old.into());
        }
    }
}

/// Every image whose size or background changed since it was rendered
/// renders again (after a batch or an animation step: a card under a
/// transparent image may have changed colour).
pub(super) fn refresh_changed(shared: &Rc<Shared>) {
    let images: Vec<WidgetId> = {
        let st = shared.state.borrow();
        st.widgets
            .iter()
            .filter(|(_, w)| {
                w.image
                    .as_ref()
                    .is_some_and(|i| !i.source.is_empty() || i.symbol.is_some())
            })
            .map(|(id, _)| WidgetId(*id))
            .collect()
    };
    for id in images {
        refresh_image(shared, id, false);
    }
}

/// Decode `source` and produce a top-down 32bpp PBGRA buffer of exactly
/// `w_px` x `h_px`: scaled per `fit` (Cover is clipped to the frame) and
/// composed over `bg` (the window colour), which fills both the
/// Contain letterbox bars and any source alpha.
pub(super) fn render_image_pixels(
    shared: &Rc<Shared>,
    factory: &IWICImagingFactory,
    source: &str,
    fit: ImageFit,
    w_px: i32,
    h_px: i32,
    bg: Rgba,
) -> Option<Vec<u8>> {
    let attempt = || -> windows::core::Result<Vec<u8>> {
        let frame = decoded(shared, factory, source)?;
        // SAFETY: all WIC objects are reference-counted COM pointers used
        // on this thread.
        unsafe {
            let (mut iw, mut ih) = (0u32, 0u32);
            frame.GetSize(&mut iw, &mut ih)?;
            let (iw, ih) = (iw.max(1) as f64, ih.max(1) as f64);

            // Scaled size, clip rect (Cover), and destination offset
            // (Contain), all in device pixels.
            let (sw, sh, clip, ox, oy) = match fit {
                ImageFit::Stretch => (w_px, h_px, None, 0, 0),
                ImageFit::Cover => {
                    let scale = (w_px as f64 / iw).max(h_px as f64 / ih);
                    let sw = ((iw * scale).round() as i32).max(w_px);
                    let sh = ((ih * scale).round() as i32).max(h_px);
                    let clip = WICRect {
                        X: (sw - w_px) / 2,
                        Y: (sh - h_px) / 2,
                        Width: w_px,
                        Height: h_px,
                    };
                    (sw, sh, Some(clip), 0, 0)
                }
                // Contain. `Prop::Fit` never stores an unknown fit, so this
                // arm only sees Contain in practice.
                _ => {
                    let scale = (w_px as f64 / iw).min(h_px as f64 / ih);
                    let sw = ((iw * scale).round() as i32).clamp(1, w_px);
                    let sh = ((ih * scale).round() as i32).clamp(1, h_px);
                    (sw, sh, None, (w_px - sw) / 2, (h_px - sh) / 2)
                }
            };
            let scaler = factory.CreateBitmapScaler()?;
            scaler.Initialize(&frame, sw as u32, sh as u32, WICBitmapInterpolationModeFant)?;
            let converter = factory.CreateFormatConverter()?;
            match &clip {
                Some(rect) => {
                    let clipper = factory.CreateBitmapClipper()?;
                    clipper.Initialize(&scaler, rect)?;
                    converter.Initialize(
                        &clipper,
                        &GUID_WICPixelFormat32bppPBGRA,
                        WICBitmapDitherTypeNone,
                        None,
                        0.0,
                        WICBitmapPaletteTypeCustom,
                    )?;
                }
                None => converter.Initialize(
                    &scaler,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )?,
            }
            let (cw, ch) = match clip {
                Some(_) => (w_px, h_px), // already clipped to the frame
                None => (sw, sh),
            };
            let stride = cw as usize * 4;
            let mut pixels = vec![0u8; stride * ch as usize];
            converter.CopyPixels(std::ptr::null(), stride as u32, &mut pixels)?;

            // Compose over the window background (DIB byte order B,G,R,A;
            // COLORREF is 0x00bbggrr with red in the low byte).
            let (bg_r, bg_g, bg_b) = (u32::from(bg.r), u32::from(bg.g), u32::from(bg.b));
            let mut out =
                [bg_b as u8, bg_g as u8, bg_r as u8, 255].repeat(w_px as usize * h_px as usize);
            for row in 0..ch as usize {
                for col in 0..cw as usize {
                    let s = (row * cw as usize + col) * 4;
                    let d = ((row + oy as usize) * w_px as usize + col + ox as usize) * 4;
                    let alpha = pixels[s + 3] as u32;
                    if alpha == 0 {
                        continue;
                    }
                    // PBGRA is premultiplied: out = src + bg * (1 - alpha).
                    let inv = 255 - alpha;
                    out[d] = (pixels[s] as u32 + bg_b * inv / 255).min(255) as u8;
                    out[d + 1] = (pixels[s + 1] as u32 + bg_g * inv / 255).min(255) as u8;
                    out[d + 2] = (pixels[s + 2] as u32 + bg_r * inv / 255).min(255) as u8;
                    out[d + 3] = 255;
                }
            }
            Ok(out)
        }
    };
    match attempt() {
        Ok(pixels) => Some(pixels),
        Err(e) => {
            eprintln!("aluminium: loading image {source:?} failed: {e}");
            None
        }
    }
}

/// The bundled drawing standing in for the SF Symbol `name` (what
/// `Image::symbol` and an empty state's icon name), or `None` for a name
/// this backend does not know, which draws nothing. Suffixes are dropped
/// from the end until a name matches (`folder.badge.plus` is a folder,
/// `tray.fill` a tray).
pub(super) fn symbol_icon(name: &str) -> Option<Icon> {
    let mut name = name;
    loop {
        let icon = match name {
            "magnifyingglass" => Some(Icon::Search),
            "folder" => Some(Icon::Folder),
            "doc" | "doc.text" | "note.text" | "note" => Some(Icon::Document),
            "square.and.pencil" | "pencil" | "square.pencil" => Some(Icon::Edit),
            // An empty inbox or list: Fluent's mail glyph.
            "tray" | "envelope" | "tray.full" => Some(Icon::Mail),
            "square.dashed" | "square.grid.2x2" => Some(Icon::Grid),
            "trash" => Some(Icon::Delete),
            "plus" => Some(Icon::Add),
            "gear" | "gearshape" => Some(Icon::Settings),
            "star" => Some(Icon::Star),
            "heart" => Some(Icon::Heart),
            "bell" => Some(Icon::Bell),
            "bookmark" => Some(Icon::Bookmark),
            "flag" => Some(Icon::Flag),
            "tag" => Some(Icon::Tag),
            "person" => Some(Icon::User),
            "person.2" => Some(Icon::Users),
            "house" => Some(Icon::Home),
            "info" => Some(Icon::Info),
            "exclamationmark.triangle" => Some(Icon::Warning),
            "xmark.octagon" => Some(Icon::Error),
            "checkmark.circle" => Some(Icon::Success),
            "questionmark.circle" => Some(Icon::Help),
            "photo" => Some(Icon::Image),
            "calendar" => Some(Icon::Calendar),
            "clock" => Some(Icon::Clock),
            "lock" => Some(Icon::Lock),
            "globe" => Some(Icon::Globe),
            "link" => Some(Icon::Link),
            "paperclip" => Some(Icon::Attachment),
            "bubble.left" => Some(Icon::Chat),
            "list.bullet" => Some(Icon::List),
            "cloud" => Some(Icon::Cloud),
            "sidebar.left" => Some(Icon::Sidebar),
            _ => None,
        };
        if icon.is_some() {
            return icon;
        }
        name = &name[..name.rfind('.')?];
    }
}

/// `name`'s drawing (`symbol_icon`) in `tint` over `bg`, filling a
/// `w_px` x `h_px` frame. Fluent's large glyphs are drawn thin: the
/// stroke is 1/24 of the side (the bundled drawings' own weight is 2/24),
/// at least 1.5 pixels.
fn render_symbol(
    shared: &Rc<Shared>,
    name: &str,
    tint: Rgba,
    w_px: i32,
    h_px: i32,
    bg: Rgba,
) -> Option<Vec<u8>> {
    let icon = symbol_icon(name)?;
    let path = aluminium_core::view::fallback_path(icon);
    let width = (w_px.min(h_px) as f32 / 24.0).max(1.5);
    super::draw::render_path_pixels(shared, &path, tint, width, w_px, h_px, bg)
}

/// Wrap a pixel buffer from `render_image_pixels` in a DIB section.
pub(super) fn create_frame_dib(w_px: i32, h_px: i32, pixels: &[u8]) -> Option<HBITMAP> {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w_px,
            biHeight: -h_px, // negative = top-down, matching the buffer
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    // SAFETY: bmi and bits are valid; the DIB owns its pixel memory.
    let hbitmap = unsafe { CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) };
    let hbitmap = match hbitmap {
        Ok(h) if !bits.is_null() => h,
        _ => return None,
    };
    debug_assert_eq!(pixels.len(), w_px as usize * h_px as usize * 4);
    // SAFETY: the section is exactly w_px * h_px * 4 bytes, as is `pixels`.
    unsafe {
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
    }
    Some(hbitmap)
}
