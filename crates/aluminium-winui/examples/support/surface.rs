//! A picture painted with GDI, shown by a XAML `Image`; and the web view's
//! own COM object behind WinUI's control.

#![allow(non_snake_case)] // Windows' own names

use std::cell::Cell;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use aluminium_winui::bindings::*;
use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2, ICoreWebView2Settings};
use webview2_com::WebMessageReceivedEventHandler;
use windows::core::Interface as _;
use windows::Win32::Foundation::{COLORREF, HMODULE, POINT, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BOX,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::WinRT::IBufferByteAccess;
use windows_core::Interface;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The same object for the workspace's `windows`.
pub fn other_core(object: &impl Interface) -> windows::core::IUnknown {
    let object: windows_core::IUnknown = object.cast().expect("every COM object has it");
    // SAFETY: one COM pointer with one reference, moved from one crate's
    // type to the other's.
    unsafe { windows::core::IUnknown::from_raw(object.into_raw()) }
}

// microsoft.ui.xaml.media.dxinterop.h; `windows` has the older one of
// Windows.UI.Xaml, with another identifier.
#[windows_core::interface("cb833102-d5d1-448b-a31a-52a9509f24e6")]
unsafe trait ISurfaceImageSourceNativeWithD2D: windows_core::IUnknown {
    unsafe fn SetDevice(&self, device: *mut c_void) -> windows_core::HRESULT;
    unsafe fn BeginDraw(
        &self,
        area: *const RECT,
        iid: *const windows_core::GUID,
        object: *mut *mut c_void,
        offset: *mut POINT,
    ) -> windows_core::HRESULT;
    unsafe fn EndDraw(&self) -> windows_core::HRESULT;
    unsafe fn SuspendDraw(&self) -> windows_core::HRESULT;
    unsafe fn ResumeDraw(&self) -> windows_core::HRESULT;
}

/// Where the painted pixels go.
pub struct Painter {
    /// With a device, a `SurfaceImageSource`; without, a `WriteableBitmap`.
    device: Option<(ID3D11Device, ID3D11DeviceContext)>,
    warp: Cell<bool>,
}

impl Painter {
    pub fn new(shared: bool) -> Result<Self> {
        let warp = Cell::new(false);
        let device = if shared {
            let (mut device, mut context) = (None, None);
            for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
                // SAFETY: the out-pointers are valid for writes.
                let made = unsafe {
                    D3D11CreateDevice(
                        None,
                        driver,
                        HMODULE::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        None,
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut context),
                    )
                };
                if made.is_ok() {
                    warp.set(driver == D3D_DRIVER_TYPE_WARP);
                    break;
                }
            }
            Some((device.ok_or("no device")?, context.ok_or("no context")?))
        } else {
            None
        };
        Ok(Self { device, warp })
    }

    pub fn name(&self) -> &'static str {
        match (&self.device, self.warp.get()) {
            (None, _) => "WriteableBitmap",
            (Some(_), false) => "SurfaceImageSource",
            (Some(_), true) => "SurfaceImageSource-WARP",
        }
    }

    /// A picture of `width` x `height` pixels, painted for `scale`.
    pub fn show(&self, width: i32, height: i32, scale: f32) -> Result<ImageSource> {
        let source: ImageSource = if let Some((device, _)) = &self.device {
            let source =
                SurfaceImageSource::CreateInstanceWithDimensionsAndOpacity(width, height, false)?;
            let native: ISurfaceImageSourceNativeWithD2D = source.cast()?;
            let device: IDXGIDevice = device.cast()?;
            // SAFETY: a live device.
            unsafe { native.SetDevice(device.as_raw()) }.ok()?;
            source.cast()?
        } else {
            WriteableBitmap::CreateInstanceWithDimensions(width, height)?.cast()?
        };
        let picture = Picture::paint(width, height, scale, 0)?;
        self.hand_over(&source, &picture)?;
        Ok(source)
    }

    /// Paint and show again: how long each half took.
    pub fn repaint(
        &self,
        source: &ImageSource,
        width: i32,
        height: i32,
        seed: i32,
    ) -> Result<(Duration, Duration)> {
        let t = Instant::now();
        let picture = Picture::paint(width, height, 1.0, seed)?;
        let painted = t.elapsed();
        let t = Instant::now();
        self.hand_over(source, &picture)?;
        Ok((painted, t.elapsed()))
    }

    fn hand_over(&self, source: &ImageSource, picture: &Picture) -> Result<()> {
        let (width, height) = (picture.width, picture.height);
        let Some((_, context)) = &self.device else {
            let bitmap: WriteableBitmap = source.cast()?;
            let access: IBufferByteAccess = other_core(&bitmap.PixelBuffer()?).cast()?;
            // SAFETY: the buffer has four bytes for each of the pixels, and
            // so has the picture.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    picture.bits.cast::<u8>(),
                    access.Buffer()?,
                    (width * height * 4) as usize,
                );
            }
            bitmap.Invalidate()?;
            return Ok(());
        };
        let native: ISurfaceImageSourceNativeWithD2D = source.cast()?;
        let area = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        let iid = windows_core::GUID::from_u128(IDXGISurface::IID.to_u128());
        let mut surface = std::ptr::null_mut();
        let mut offset = POINT::default();
        // SAFETY: valid out-pointers; the surface is released before
        // `EndDraw`; the box is as large as the picture.
        unsafe {
            native
                .BeginDraw(&area, &iid, &mut surface, &mut offset)
                .ok()?;
            let surface = IDXGISurface::from_raw(surface);
            let texture: ID3D11Texture2D = surface.cast()?;
            let place = D3D11_BOX {
                left: offset.x as u32,
                top: offset.y as u32,
                front: 0,
                right: (offset.x + width) as u32,
                bottom: (offset.y + height) as u32,
                back: 1,
            };
            context.UpdateSubresource(
                &texture,
                0,
                Some(&place),
                picture.bits,
                (width * 4) as u32,
                0,
            );
            drop((surface, texture));
            native.EndDraw().ok()?;
        }
        Ok(())
    }
}

/// A table painted into memory. The first cell is green.
struct Picture {
    width: i32,
    height: i32,
    memory: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut c_void,
}

impl Picture {
    fn paint(width: i32, height: i32, scale: f32, seed: i32) -> Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        // SAFETY: GDI objects made here; what is selected is put back before
        // it is freed.
        unsafe {
            let memory = CreateCompatibleDC(None);
            let bitmap = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let old = SelectObject(memory, bitmap.into());
            let picture = Self {
                width,
                height,
                memory,
                bitmap,
                old,
                bits,
            };
            let font = CreateFontW(
                -(14.0 * scale) as i32,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                windows::core::w!("Segoe UI"),
            );
            let old_font = SelectObject(memory, font.into());
            SetBkMode(memory, TRANSPARENT);
            let (w, h) = ((100.0 * scale) as i32, (25.0 * scale) as i32);
            for row in 0..=height / h {
                for column in 0..=width / w {
                    let colour = match (row, column) {
                        (0, 0) => 0x0000_c800,
                        _ if (row + column) % 2 == 0 => 0x00ff_ffff,
                        _ => 0x00f0_e0d0,
                    };
                    let brush = CreateSolidBrush(COLORREF(colour));
                    let mut cell = RECT {
                        left: column * w,
                        top: row * h,
                        right: (column + 1) * w,
                        bottom: (row + 1) * h,
                    };
                    FillRect(memory, &cell, brush);
                    let _ = DeleteObject(brush.into());
                    let mut text: Vec<u16> = format!("Row {} {column}", row + seed)
                        .encode_utf16()
                        .collect();
                    cell.left += w / 3;
                    DrawTextW(memory, &mut text, &mut cell, DT_SINGLELINE | DT_VCENTER);
                }
            }
            SelectObject(memory, old_font);
            let _ = DeleteObject(font.into());
            let _ = GdiFlush();
            // GDI leaves the alpha at nought.
            let pixels =
                std::slice::from_raw_parts_mut(bits.cast::<u32>(), (width * height) as usize);
            for pixel in pixels {
                *pixel |= 0xff00_0000;
            }
            Ok(picture)
        }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: made by `paint`, freed once.
        unsafe {
            SelectObject(self.memory, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.memory);
        }
    }
}

// --- the web view -------------------------------------------------------------

/// WebView2Interop.h, for a `CoreWebView2` of WinRT.
#[windows_core::interface("b151ad7c-cfb0-4ecf-b9b2-afca868581a6")]
unsafe trait ICoreWebView2Interop2: windows_core::IUnknown {
    unsafe fn GetComICoreWebView2(&self, object: *mut *mut c_void) -> windows_core::HRESULT;
}

/// The COM object our web view code is written against, and how it came.
pub fn web_view(core: &CoreWebView2) -> Result<(ICoreWebView2, String)> {
    let cast = other_core(core).cast::<ICoreWebView2>();
    let mut raw = std::ptr::null_mut();
    let interop = core.cast::<ICoreWebView2Interop2>().and_then(|interop| {
        // SAFETY: `raw` is valid for writes.
        unsafe { interop.GetComICoreWebView2(&mut raw) }.ok()
    });
    let how = format!(
        "by a cast: {:?}; by GetComICoreWebView2: {:?}",
        cast.as_ref().map(|_| "yes").map_err(|e| e.to_string()),
        interop.as_ref().map(|_| "yes").map_err(|e| e.to_string()),
    );
    let view = if interop.is_ok() && !raw.is_null() {
        // SAFETY: one reference, given to us.
        unsafe { ICoreWebView2::from_raw(raw) }
    } else {
        cast?
    };
    // SAFETY: plain calls on a live object.
    let settings: ICoreWebView2Settings = unsafe { view.Settings()? };
    let mut on = windows::core::BOOL(0);
    // SAFETY: `on` is valid for writes.
    unsafe { settings.IsWebMessageEnabled(&mut on)? };
    Ok((
        view,
        format!("{how}; its settings answer ({})", on.as_bool()),
    ))
}

/// What the page posts, through our own binding.
pub fn on_message(view: &ICoreWebView2, f: impl Fn(String) + 'static) -> Result<()> {
    let mut token = 0;
    let handler = WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut text = windows::core::PWSTR::null();
            // SAFETY: the callee allocates the text; it is freed by the
            // helper that takes it.
            unsafe {
                args.TryGetWebMessageAsString(&mut text)?;
            }
            f(webview2_com::take_pwstr(text));
        }
        Ok(())
    }));
    // SAFETY: `token` is valid for writes.
    unsafe { view.add_WebMessageReceived(&handler, &mut token)? };
    Ok(())
}
