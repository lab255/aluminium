//! Direct2D drawing for the presentation primitives: rounded surfaces,
//! surface shadows, surface opacity and `Shape`.
//!
//! * **Rounded surfaces** (`CornerRadius`, `CornerRadii`). A surface with
//!   any radius paints itself with Direct2D, antialiased: what is behind
//!   it (`behind.rs`), then its fill and border as one rounded path
//!   (radii fitted as CSS does, `CornerRadii::fitted`). Windows clips a
//!   child window to the surface's rectangle only, so what draws itself (a
//!   surface, a shape, an image, a table, a cell grid) is cut to the inside
//!   of the outlines it lies in as it paints ([`Clip`]). A native control
//!   is not: it stands clear of the corners, or covers them.
//! * **Shadows** (`Shadow`). A child window cannot draw outside its
//!   bounds, so the *parent* draws each child surface's shadow when it
//!   paints its own background (a surface's `WM_PAINT`, a window's or
//!   scroll view's `WM_ERASEBKGND`), under the child, and so do the
//!   siblings the surface lies over (a card): the surface's rounded
//!   shape offset and blurred, approximated by stacked translucent layers
//!   (`logic::shadow_layers`), or by gradients when it is wide
//!   (`logic::shadow_ramp`). Moving, hiding or restyling a surface with a
//!   shadow repaints its parent.
//! * **Opacity** (`Opacity`). A surface with opacity below 1 becomes a
//!   layered child window (`WS_EX_LAYERED`, `SetLayeredWindowAttributes`),
//!   which the desktop compositor blends with everything inside it as one
//!   group. Layered child windows need Windows 8 and an executable that
//!   declares it in its manifest; `layered_children_supported` probes for
//!   them once, and `Capabilities::surface_opacity` reports the result. A
//!   shape draws its own opacity as a Direct2D layer, so shapes always
//!   have it. Opacity 0 is drawn at 1/255 so the surface keeps taking
//!   pointer input, as the contract asks.
//! * **Shapes.** A `Shape` is a surface-class window that paints what is
//!   behind it, then the path (`ID2D1PathGeometry`, the view box
//!   scaled to the frame on each axis; stroke widths are points, not
//!   scaled) filled, with a colour or the gradient that replaces it (an
//!   `ID2D1LinearGradientBrush`), then stroked, inside a layer at the
//!   shape's opacity.
//!
//! This is Direct2D drawing into each window's DC (an `ID2D1DCRenderTarget`
//! the session keeps), not a DirectComposition visual tree.

use aluminium_core::protocol::{
    ColorValue, CornerRadii, FillRule, LineCap, LineJoin, LinearGradient, PathCommand, Rect, Rgba,
    ShapePath, Stroke, WidgetId,
};
use aluminium_core::theme::{FocusRingBands, Theme};

use super::appearance::{resolve, Palette};
use super::behind::Behind;
use super::state::{Shared, State, WidgetData};
use crate::logic::{ring_px, shadow_layers, shadow_ramp};

use windows::core::{Interface, Result};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
    D2D1_FILL_MODE_ALTERNATE, D2D1_FILL_MODE_WINDING, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1Geometry, ID2D1GeometrySink,
    ID2D1LinearGradientBrush, ID2D1PathGeometry, ID2D1RenderTarget, ID2D1StrokeStyle,
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT,
    D2D1_ARC_SIZE_SMALL, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_BITMAP_PROPERTIES,
    D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_SQUARE, D2D1_COMBINE_MODE_INTERSECT,
    D2D1_DASH_STYLE_SOLID, D2D1_DEFAULT_FLATTENING_TOLERANCE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_GAMMA_2_2,
    D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_LINE_JOIN_BEVEL, D2D1_LINE_JOIN_MITER_OR_BEVEL, D2D1_LINE_JOIN_ROUND,
    D2D1_QUADRATIC_BEZIER_SEGMENT, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{InvalidateRect, HDC};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetParent, GetWindowLongPtrW, SetLayeredWindowAttributes,
    SetWindowLongPtrW, GWL_EXSTYLE, LWA_ALPHA, WINDOW_EX_STYLE, WS_CHILD, WS_EX_LAYERED, WS_POPUP,
};
use windows_numerics::Vector2 as D2D_POINT_2F;

/// A shape's drawing props (`WidgetData::shape`).
#[derive(Default)]
pub(super) struct ShapeData {
    pub(super) path: Option<ShapePath>,
    pub(super) fill: Option<ColorValue>,
    /// Drawn in the fill's place while set.
    pub(super) gradient: Option<LinearGradient>,
    pub(super) stroke: Option<Stroke>,
}

/// The session's Direct2D objects, created on first use.
pub(super) struct D2d {
    factory: ID2D1Factory,
    target: Option<ID2D1DCRenderTarget>,
}

/// `D2DERR_RECREATE_TARGET`: the render target must be created again.
const RECREATE_TARGET: i32 = 0x8899_000Cu32 as i32;

pub(super) fn color(c: Rgba, opacity: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(c.r) / 255.0,
        g: f32::from(c.g) / 255.0,
        b: f32::from(c.b) / 255.0,
        a: f32::from(c.a) / 255.0 * opacity,
    }
}

pub(super) fn point(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { X: x, Y: y }
}

/// A render target for any DC, in device pixels.
fn dc_target(factory: &ID2D1Factory) -> Result<ID2D1DCRenderTarget> {
    let props = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        // Device pixels: the callers convert points themselves.
        dpiX: 96.0,
        dpiY: 96.0,
        usage: D2D1_RENDER_TARGET_USAGE_NONE,
        minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
    };
    // SAFETY: props is fully initialized.
    unsafe { factory.CreateDCRenderTarget(&props) }
}

#[cfg(test)]
thread_local! {
    /// Tests: how many more drawings succeed before Direct2D fails, as it
    /// does when the device is lost.
    pub(super) static DRAWS_LEFT: std::cell::Cell<usize> =
        const { std::cell::Cell::new(usize::MAX) };
}

/// Paint into `hdc` (whose client area is `rect`, pixels) with `draw`,
/// on the session's render target. Returns false when Direct2D is not
/// available, so the caller can paint with GDI instead.
pub(super) fn with_target(
    shared: &Shared,
    hdc: HDC,
    rect: &RECT,
    draw: impl FnOnce(&ID2D1Factory, &ID2D1RenderTarget) -> Result<()>,
) -> bool {
    #[cfg(test)]
    {
        let left = DRAWS_LEFT.with(std::cell::Cell::get);
        if left == 0 {
            return false;
        }
        DRAWS_LEFT.with(|d| d.set(left - 1));
    }
    let mut slot = shared.d2d.borrow_mut();
    if slot.is_none() {
        // SAFETY: creates a single-threaded factory used on this thread.
        let factory =
            unsafe { D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) };
        match factory {
            Ok(factory) => {
                *slot = Some(D2d {
                    factory,
                    target: None,
                })
            }
            Err(_) => return false,
        }
    }
    let Some(d2d) = slot.as_mut() else {
        return false;
    };
    if d2d.target.is_none() {
        match dc_target(&d2d.factory) {
            Ok(target) => d2d.target = Some(target),
            Err(_) => return false,
        }
    }
    let (Some(target), factory) = (d2d.target.clone(), d2d.factory.clone()) else {
        return false;
    };
    drop(slot);
    // SAFETY: hdc is the DC being painted and rect its client area; the
    // drawing calls are bracketed by BeginDraw/EndDraw.
    let ok = unsafe {
        if target.BindDC(hdc, rect).is_err() {
            return false;
        }
        target.BeginDraw();
        target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        let drawn = draw(&factory, &target);
        let ended = target.EndDraw(None, None);
        if let Err(e) = &ended {
            if e.code().0 == RECREATE_TARGET {
                if let Some(d2d) = shared.d2d.borrow_mut().as_mut() {
                    d2d.target = None;
                }
            }
        }
        drawn.is_ok() && ended.is_ok()
    };
    ok
}

/// A rounded rectangle path in `rect` (pixels) with radii already fitted.
pub(super) fn rounded_path(
    factory: &ID2D1Factory,
    rect: D2D_RECT_F,
    radii: CornerRadii,
) -> Result<ID2D1PathGeometry> {
    let r = [
        radii.top_left,
        radii.top_right,
        radii.bottom_right,
        radii.bottom_left,
    ];
    // SAFETY: COM calls on objects of this thread; the sink is closed
    // before the geometry is used.
    unsafe {
        let path = factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        let (l, t, rt, b) = (rect.left, rect.top, rect.right, rect.bottom);
        let arc = |sink: &ID2D1GeometrySink, x: f32, y: f32, radius: f32| {
            if radius > 0.0 {
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: point(x, y),
                    size: D2D_SIZE_F {
                        width: radius,
                        height: radius,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: D2D1_ARC_SIZE_SMALL,
                });
            } else {
                sink.AddLine(point(x, y));
            }
        };
        sink.BeginFigure(point(l + r[0], t), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(point(rt - r[1], t));
        arc(&sink, rt, t + r[1], r[1]);
        sink.AddLine(point(rt, b - r[2]));
        arc(&sink, rt - r[2], b, r[2]);
        sink.AddLine(point(l + r[3], b));
        arc(&sink, l, b - r[3], r[3]);
        sink.AddLine(point(l, t + r[0]));
        arc(&sink, l + r[0], t, r[0]);
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        Ok(path)
    }
}

pub(super) fn radii_px(radii: CornerRadii, dpi: u32) -> CornerRadii {
    crate::logic::radii_px(radii, dpi as f32 / 96.0)
}

/// A rectangle's width and height.
fn extent(r: &D2D_RECT_F) -> (f32, f32) {
    (r.right - r.left, r.bottom - r.top)
}

/// All of a window whose client area is `rect`, in its own pixels.
fn whole(rect: &RECT) -> D2D_RECT_F {
    D2D_RECT_F {
        left: 0.0,
        top: 0.0,
        right: (rect.right - rect.left) as f32,
        bottom: (rect.bottom - rect.top) as f32,
    }
}

/// `radii` fitted to `rect` ([`CornerRadii::fitted`]).
fn fitted(radii: CornerRadii, rect: &D2D_RECT_F) -> CornerRadii {
    let (w, h) = extent(rect);
    radii.fitted(w, h)
}

/// The outline `by` pixels inside `rect` with `radii`: its rectangle, and
/// its corners round the same centres.
pub(super) fn inside(rect: D2D_RECT_F, radii: CornerRadii, by: f32) -> (D2D_RECT_F, CornerRadii) {
    let inner = D2D_RECT_F {
        left: rect.left + by,
        top: rect.top + by,
        right: rect.right - by,
        bottom: rect.bottom - by,
    };
    let radii = fitted(fitted(radii, &rect).inset(by), &inner);
    (inner, radii)
}

/// The inside of a surface's outline, in the pixels of a window in it,
/// whose own drawing it cuts: a surface clips its children to it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Clip {
    pub(super) rect: D2D_RECT_F,
    pub(super) radii: CornerRadii,
}

/// `draw`, cut to every one of `clips`.
fn clipped(
    factory: &ID2D1Factory,
    target: &ID2D1RenderTarget,
    clips: &[Clip],
    draw: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let mut pushed = 0;
    let mut push = |clip: &Clip| -> Result<()> {
        let mask: ID2D1Geometry = rounded_path(factory, clip.rect, clip.radii)?.cast()?;
        let mut layer = D2D1_LAYER_PARAMETERS {
            contentBounds: clip.rect,
            geometricMask: std::mem::ManuallyDrop::new(Some(mask)),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: windows_numerics::Matrix3x2::identity(),
            opacity: 1.0,
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        // SAFETY: between BeginDraw and EndDraw; the target keeps its own
        // reference to the mask, and ours is released here, once.
        unsafe {
            target.PushLayer(&layer, None);
            std::mem::ManuallyDrop::drop(&mut layer.geometricMask);
        }
        pushed += 1;
        Ok(())
    };
    let drawn = clips.iter().try_for_each(&mut push).and_then(|()| draw());
    for _ in 0..pushed {
        // SAFETY: one for each layer pushed above.
        unsafe { target.PopLayer() };
    }
    drawn
}

pub(super) fn has_radius(radii: CornerRadii) -> bool {
    [
        radii.top_left,
        radii.top_right,
        radii.bottom_right,
        radii.bottom_left,
    ]
    .iter()
    .any(|r| *r > 0.0)
}

/// Whether surface `w` paints itself with Direct2D (rounded, or a shape).
pub(super) fn paints_with_d2d(w: &WidgetData) -> bool {
    w.shape.is_some() || has_radius(w.radii)
}

/// What a surface paints over what is behind it, resolved from its state.
pub(super) struct SurfacePaint {
    pub(super) behind: Behind,
    /// As the app gave it, alpha included; `None` draws nothing.
    pub(super) fill: Option<Rgba>,
    pub(super) border: Option<(Rgba, f32)>,
    pub(super) radii: CornerRadii,
    /// The shadows that fall on it.
    pub(super) shadows: Vec<ChildShadow>,
    /// A text field's bottom stroke, colour and width in pixels, over its
    /// border (`field_frame.rs`).
    pub(super) underline: Option<(Rgba, f32)>,
}

/// One surface in `rect`: its fill, its border, the shadows on it.
fn draw_surface(
    factory: &ID2D1Factory,
    target: &ID2D1RenderTarget,
    rect: D2D_RECT_F,
    radii: CornerRadii,
    fill: Option<Rgba>,
    border: Option<(Rgba, f32)>,
    shadows: &[ChildShadow],
) -> Result<()> {
    let r = fitted(radii, &rect);
    // SAFETY: drawing between BeginDraw and EndDraw on this thread.
    unsafe {
        if let Some(fill) = fill {
            let brush = target.CreateSolidColorBrush(&color(fill, 1.0), None)?;
            target.FillGeometry(&rounded_path(factory, rect, r)?, &brush, None);
        }
        if let Some((border, width)) = border {
            let (inset, inner) = inside(rect, radii, width / 2.0);
            let brush = target.CreateSolidColorBrush(&color(border, 1.0), None)?;
            target.DrawGeometry(&rounded_path(factory, inset, inner)?, &brush, width, None);
        }
    }
    draw_shadows(factory, target, shadows)
}

/// The layers of what is behind a window, over the base painted already.
fn draw_layers(
    factory: &ID2D1Factory,
    target: &ID2D1RenderTarget,
    layers: &[super::behind::Layer],
) -> Result<()> {
    for l in layers {
        clipped(factory, target, &l.clips, || {
            draw_surface(
                factory, target, l.rect, l.radii, l.fill, l.border, &l.shadows,
            )
        })?;
    }
    Ok(())
}

/// Paint what is behind a window over all of `rect`.
pub(super) fn paint_layers(shared: &Shared, hdc: HDC, rect: &RECT, behind: &Behind) -> bool {
    behind.paint_base(hdc, rect);
    behind.layers.is_empty()
        || with_target(shared, hdc, rect, |factory, target| {
            draw_layers(factory, target, &behind.layers)
        })
}

/// Paint a surface: what is behind it, its fill and border, then the
/// shadows that fall on it.
pub(super) fn paint_surface(shared: &Shared, hdc: HDC, rect: &RECT, paint: &SurfacePaint) -> bool {
    paint.behind.paint_base(hdc, rect);
    with_target(shared, hdc, rect, |factory, target| {
        draw_layers(factory, target, &paint.behind.layers)?;
        let all = whole(rect);
        draw_surface(
            factory,
            target,
            all,
            paint.radii,
            paint.fill,
            paint.border,
            &paint.shadows,
        )?;
        match paint.underline {
            Some(line) => draw_underline(factory, target, all, fitted(paint.radii, &all), line),
            None => Ok(()),
        }
    })
}

/// A field's bottom stroke: the band `width` pixels high at the bottom of
/// `rect`, inside its rounded shape (`r`, fitted), so it follows the
/// bottom corners as WinUI's does.
fn draw_underline(
    factory: &ID2D1Factory,
    target: &ID2D1RenderTarget,
    rect: D2D_RECT_F,
    r: CornerRadii,
    (line, width): (Rgba, f32),
) -> Result<()> {
    if width <= 0.0 {
        return Ok(());
    }
    // SAFETY: COM calls between BeginDraw and EndDraw on this thread; the
    // sink is closed before the geometry is used.
    unsafe {
        let shape = rounded_path(factory, rect, r)?;
        let band = factory.CreateRectangleGeometry(&D2D_RECT_F {
            top: (rect.bottom - width).max(rect.top),
            ..rect
        })?;
        let out = factory.CreatePathGeometry()?;
        let sink = out.Open()?;
        shape.CombineWithGeometry(
            &band,
            D2D1_COMBINE_MODE_INTERSECT,
            None,
            D2D1_DEFAULT_FLATTENING_TOLERANCE,
            &sink,
        )?;
        sink.Close()?;
        let brush = target.CreateSolidColorBrush(&color(line, 1.0), None)?;
        target.FillGeometry(&out, &brush, None);
    }
    Ok(())
}

/// A push button (`button.rs`): what is behind it, its fill, its border.
pub(super) struct ButtonPaint {
    pub(super) behind: Behind,
    /// Alpha included; `None` draws nothing.
    pub(super) fill: Option<Rgba>,
    /// The fill reaches the outer edge, under the border
    /// (`BackgroundSizing`'s `OuterBorderEdge`), not its inner one.
    pub(super) fill_under_border: bool,
    pub(super) border: Option<super::button::Border>,
    /// The border's width and the corner radius, in pixels.
    pub(super) width: f32,
    pub(super) radius: f32,
    /// Pixels per logical point.
    pub(super) scale: f32,
}

/// Paint a push button over all of `rect`.
pub(super) fn paint_button(shared: &Shared, hdc: HDC, rect: &RECT, paint: &ButtonPaint) -> bool {
    use super::button::Edge;
    paint.behind.paint_base(hdc, rect);
    with_target(shared, hdc, rect, |factory, target| {
        draw_layers(factory, target, &paint.behind.layers)?;
        let all = whole(rect);
        let h = all.bottom;
        // The button's shape, `by` pixels inside its edge.
        let inside = |by: f32| {
            let (shape, radii) = inside(all, CornerRadii::all(paint.radius), by);
            rounded_path(factory, shape, radii)
        };
        // SAFETY: drawing between BeginDraw and EndDraw on this thread; the
        // gradient's stops outlive the call that copies them.
        unsafe {
            if let Some(fill) = paint.fill {
                let to_edge = paint.border.is_none() || paint.fill_under_border;
                let shape = inside(if to_edge { 0.0 } else { paint.width })?;
                let brush = target.CreateSolidColorBrush(&color(fill, 1.0), None)?;
                target.FillGeometry(&shape, &brush, None);
            }
            if let Some(border) = paint.border {
                // `ControlElevationBorderBrush`: absolute, 3 points long.
                let stop = |position: f32, c: Rgba| D2D1_GRADIENT_STOP {
                    position,
                    color: color(c, 1.0),
                };
                let stops = target.CreateGradientStopCollection(
                    &[stop(0.33, border.edge), stop(1.0, border.rest)],
                    D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                )?;
                let reach = 3.0 * paint.scale;
                let (from, to) = match border.shaded {
                    Edge::Top => (0.0, reach),
                    Edge::Bottom => (h, h - reach),
                };
                let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: point(0.0, from),
                    endPoint: point(0.0, to),
                };
                let brush = target.CreateLinearGradientBrush(&line, None, &stops)?;
                let shape = inside(paint.width / 2.0)?;
                target.DrawGeometry(&shape, &brush, paint.width, None);
            }
        }
        Ok(())
    })
}

/// A drawn text box frame over all of `rect` (`field_frame.rs`): `border`
/// round the rounded shape of `radius` pixels, then the bottom stroke.
/// Paints nothing else: the caller has filled the field.
pub(super) fn paint_field_strokes(
    shared: &Shared,
    hdc: HDC,
    rect: &RECT,
    radius: f32,
    border: Option<(Rgba, f32)>,
    bottom: (Rgba, f32),
) -> bool {
    with_target(shared, hdc, rect, |factory, target| {
        let all = whole(rect);
        let radii = CornerRadii::all(radius);
        draw_surface(factory, target, all, radii, None, border, &[])?;
        draw_underline(factory, target, all, fitted(radii, &all), bottom)
    })
}

/// One surface's shadow, resolved for painting by what it falls on.
#[derive(Clone)]
pub(super) struct ChildShadow {
    /// The surface's rectangle in the client pixels of the window painted.
    pub(super) rect: D2D_RECT_F,
    pub(super) radii: CornerRadii,
    pub(super) color: Rgba,
    pub(super) offset: (f32, f32),
    pub(super) blur: f32,
}

impl ChildShadow {
    pub(super) fn offset_by(&mut self, x: f32, y: f32) {
        self.rect.left += x;
        self.rect.right += x;
        self.rect.top += y;
        self.rect.bottom += y;
    }

    /// The rectangle the shadow may draw in.
    pub(super) fn reach(&self) -> D2D_RECT_F {
        let spread = self.blur / 2.0;
        D2D_RECT_F {
            left: self.rect.left + self.offset.0 - spread,
            top: self.rect.top + self.offset.1 - spread,
            right: self.rect.right + self.offset.0 + spread,
            bottom: self.rect.bottom + self.offset.1 + spread,
        }
    }
}

fn draw_shadows(
    factory: &ID2D1Factory,
    target: &ID2D1RenderTarget,
    shadows: &[ChildShadow],
) -> Result<()> {
    for s in shadows {
        let alpha = f32::from(s.color.a) / 255.0;
        if s.blur > SOFT_BLUR {
            draw_soft_shadow(target, s, alpha)?;
            continue;
        }
        for (spread, layer_alpha) in shadow_layers(s.blur, alpha) {
            let rect = D2D_RECT_F {
                left: s.rect.left + s.offset.0 - spread,
                top: s.rect.top + s.offset.1 - spread,
                right: s.rect.right + s.offset.0 + spread,
                bottom: s.rect.bottom + s.offset.1 + spread,
            };
            if rect.right <= rect.left || rect.bottom <= rect.top {
                continue;
            }
            let radii = fitted(s.radii.outset(spread), &rect);
            let opaque = Rgba { a: 255, ..s.color };
            // SAFETY: drawing between BeginDraw and EndDraw on this thread.
            unsafe {
                let brush = target.CreateSolidColorBrush(&color(opaque, layer_alpha), None)?;
                target.FillGeometry(&rounded_path(factory, rect, radii)?, &brush, None);
            }
        }
    }
    Ok(())
}

/// A shadow blurred over more pixels than this is a gradient: stacked layers
/// (`shadow_layers`, a pixel apart up to here) would show as steps.
const SOFT_BLUR: f32 = 16.0;

/// A wide shadow, with nothing in it but gradients: each corner fades from
/// the centre of its arc, each side straight out, and the middle is even.
/// Like a blur, it is rounder than its shape where that has tighter corners
/// than the blur is wide; its corners are all alike.
fn draw_soft_shadow(target: &ID2D1RenderTarget, s: &ChildShadow, alpha: f32) -> Result<()> {
    let (w, h) = extent(&s.rect);
    if w <= 0.0 || h <= 0.0 {
        return Ok(());
    }
    let spread = s.blur / 2.0;
    let r = &s.radii;
    let radius = [r.top_left, r.top_right, r.bottom_right, r.bottom_left]
        .into_iter()
        .fold(spread, f32::max)
        .min(w / 2.0)
        .min(h / 2.0);
    let (left, top) = (s.rect.left + s.offset.0, s.rect.top + s.offset.1);
    // SAFETY: a plain query.
    let seen = unsafe { target.GetPixelSize() };
    let seen = |r: &D2D_RECT_F| {
        let (w, h) = (seen.width as f32, seen.height as f32);
        r.left < r.right
            && r.top < r.bottom
            && r.left < w
            && r.top < h
            && r.right > 0.0
            && r.bottom > 0.0
    };
    let ramp = shadow_ramp(radius, spread, alpha);
    let opaque = Rgba { a: 255, ..s.color };
    // The arcs' centres, and how far the shadow reaches from them.
    let xs = [left + radius, left + w - radius];
    let ys = [top + radius, top + h - radius];
    let reach = radius + spread;
    let rect = |left, top, right, bottom| D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    };
    let [x0, x1] = xs;
    let [y0, y1] = ys;
    // The parts to be seen: most windows on a card have none of its shadow's
    // edges in them.
    let mut corners = Vec::new();
    for (x, sx) in [(x0, -1.0), (x1, 1.0)] {
        for (y, sy) in [(y0, -1.0), (y1, 1.0)] {
            let (fx, fy) = (x + sx * reach, y + sy * reach);
            corners.push((rect(x.min(fx), y.min(fy), x.max(fx), y.max(fy)), (x, y)));
        }
    }
    corners.retain(|(part, _)| seen(part));
    let mut sides = Vec::new();
    for (y, far) in [(y0, y0 - reach), (y1, y1 + reach)] {
        let side = rect(x0, y.min(far), x1, y.max(far));
        sides.push((side, point(0.0, y), point(0.0, far)));
    }
    for (x, far) in [(x0, x0 - reach), (x1, x1 + reach)] {
        let side = rect(x.min(far), y0, x.max(far), y1);
        sides.push((side, point(x, 0.0), point(far, 0.0)));
    }
    sides.retain(|(part, ..)| seen(part));
    // SAFETY: drawing between BeginDraw and EndDraw on this thread; the
    // stops and the properties outlive the calls that copy them. The parts
    // meet at whole pixels (no antialiasing), so nothing is drawn twice.
    unsafe {
        let edges = || -> Result<()> {
            if corners.is_empty() && sides.is_empty() {
                return Ok(());
            }
            let stops: Vec<D2D1_GRADIENT_STOP> = ramp
                .iter()
                .map(|&(position, alpha)| D2D1_GRADIENT_STOP {
                    position,
                    color: color(opaque, alpha),
                })
                .collect();
            let stops = target.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            for (part, (x, y)) in &corners {
                let brush = target.CreateRadialGradientBrush(
                    &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                        center: point(*x, *y),
                        gradientOriginOffset: point(0.0, 0.0),
                        radiusX: reach,
                        radiusY: reach,
                    },
                    None,
                    &stops,
                )?;
                target.FillRectangle(part, &brush);
            }
            for (part, from, to) in &sides {
                let brush = target.CreateLinearGradientBrush(
                    &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: *from,
                        endPoint: *to,
                    },
                    None,
                    &stops,
                )?;
                target.FillRectangle(part, &brush);
            }
            Ok(())
        };
        let middle = || -> Result<()> {
            let part = rect(x0, y0, x1, y1);
            if seen(&part) {
                let alpha = ramp.first().map_or(0.0, |(_, alpha)| *alpha);
                let brush = target.CreateSolidColorBrush(&color(opaque, alpha), None)?;
                target.FillRectangle(&part, &brush);
            }
            Ok(())
        };
        target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
        let drawn = edges().and_then(|()| middle());
        target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        drawn
    }
}

/// Paint a shape: what is behind it (`None`: nothing, for a bitmap with
/// transparency), then its path.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_shape(
    shared: &Shared,
    hdc: HDC,
    rect: &RECT,
    behind: Option<&Behind>,
    path: Option<&ShapePath>,
    fill: Option<Rgba>,
    gradient: Option<&LinearGradient>,
    stroke: Option<(Rgba, f32, LineCap, LineJoin)>,
    opacity: f32,
) -> bool {
    if let Some(behind) = behind {
        behind.paint_base(hdc, rect);
    }
    with_target(shared, hdc, rect, |factory, target| {
        if let Some(behind) = behind {
            draw_layers(factory, target, &behind.layers)?;
        }
        // SAFETY: drawing between BeginDraw and EndDraw on this thread.
        unsafe {
            if behind.is_none() {
                target.Clear(Some(&color(Rgba::new(0, 0, 0, 0), 1.0)));
            }
            let Some(path) = path else {
                return Ok(());
            };
            let (w, h) = (
                (rect.right - rect.left) as f32,
                (rect.bottom - rect.top) as f32,
            );
            let geometry = shape_geometry(factory, path, w, h)?;
            {
                let layer = target.CreateLayer(None)?;
                target.PushLayer(
                    &D2D1_LAYER_PARAMETERS {
                        contentBounds: D2D_RECT_F {
                            left: 0.0,
                            top: 0.0,
                            right: w,
                            bottom: h,
                        },
                        geometricMask: std::mem::ManuallyDrop::new(None),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Default::default(),
                        opacity: opacity.clamp(0.0, 1.0),
                        opacityBrush: std::mem::ManuallyDrop::new(None),
                        layerOptions: D2D1_LAYER_OPTIONS_NONE,
                    },
                    &layer,
                );
                // A gradient with no line to run along is one colour.
                let solid = gradient.map_or(fill, LinearGradient::solid);
                if let Some(fill) = solid {
                    let brush = target.CreateSolidColorBrush(&color(fill, 1.0), None)?;
                    target.FillGeometry(&geometry, &brush, None);
                } else if let Some(gradient) = gradient {
                    let brush = gradient_brush(target, gradient, w, h)?;
                    target.FillGeometry(&geometry, &brush, None);
                }
                if let Some((c, width, cap, join)) = stroke {
                    if width > 0.0 {
                        let brush = target.CreateSolidColorBrush(&color(c, 1.0), None)?;
                        let style = stroke_style(factory, cap, join)?;
                        target.DrawGeometry(&geometry, &brush, width, &style);
                    }
                }
                target.PopLayer();
            }
        }
        Ok(())
    })
}

/// `pixels`, what a window painted (all of it, or a part `all` large), over
/// what is behind it there and cut to `behind`'s clips.
fn compose(shared: &Shared, dc: HDC, all: &RECT, behind: &Behind, pixels: &[u32]) -> bool {
    let (w, h) = (all.right, all.bottom);
    behind.paint_base(dc, all);
    with_target(shared, dc, all, |factory, target| {
        draw_layers(factory, target, &behind.layers)?;
        let size = D2D_SIZE_U {
            width: w as u32,
            height: h as u32,
        };
        let properties = D2D1_BITMAP_PROPERTIES {
            // GDI leaves the alpha of what it draws at 0.
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let bits = Some(pixels.as_ptr().cast());
        // SAFETY: `pixels` holds h rows of w pixels, copied by the
        // call; drawing between BeginDraw and EndDraw.
        unsafe {
            let bitmap = target.CreateBitmap(size, bits, size.width * 4, &properties)?;
            clipped(factory, target, &behind.clips, || {
                let nearest = D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR;
                target.DrawBitmap(&bitmap, None, 1.0, nearest, None);
                Ok(())
            })
        }
    })
}

/// A window of no more pixels than this is cut in one go, not band by band:
/// the time goes to each start of Direct2D's drawing, little to pixels.
const AT_ONCE: i32 = 256 * 1024;

fn whole_px((right, bottom): (i32, i32)) -> RECT {
    RECT {
        left: 0,
        top: 0,
        right,
        bottom,
    }
}

/// Paint a whole window of `rect`'s size, cut to the inside of the outlines
/// `behind` found it to lie in: `paint` draws all of it into a bitmap, as if
/// there were none, and where they leave some out ([`Behind::bands`]) what is
/// behind the window goes over it.
pub(super) fn paint_clipped(
    shared: &Shared,
    hdc: HDC,
    rect: &RECT,
    behind: &Behind,
    paint: impl FnOnce(HDC) -> bool,
) -> bool {
    use windows::Win32::Graphics::Gdi::{
        GdiFlush, GetClipBox, IntersectRect, OffsetRect, NULLREGION,
    };
    if behind.clips.is_empty() {
        return super::behind::buffered(hdc, rect, paint);
    }
    // What of the window shows: no more is worth cutting.
    let mut shown = RECT::default();
    // SAFETY: a plain query on a live DC, and a rectangle of our own.
    unsafe {
        match GetClipBox(hdc, &mut shown) {
            NULLREGION => return true,
            _ => {
                let _ = OffsetRect(&mut shown, -rect.left, -rect.top);
            }
        }
    }
    let size = (rect.right - rect.left, rect.bottom - rect.top);
    let bands = match size.0 * size.1 > AT_ONCE {
        true => behind.bands(size),
        false => vec![whole_px(size)],
    };
    super::behind::buffered_with(hdc, rect, |dc, pixels| {
        paint(dc)
            && bands.iter().all(|band| {
                let mut part = RECT::default();
                // SAFETY: rectangles of our own.
                if !unsafe { IntersectRect(&mut part, band, &shown) }.as_bool() {
                    return true;
                }
                let (w, h) = (part.right - part.left, part.bottom - part.top);
                // SAFETY: GDI has finished with the bitmap, whose rows are
                // `size.0` pixels long; the part is inside it.
                let drawn: Vec<u32> = unsafe {
                    let _ = GdiFlush();
                    let mut drawn = Vec::with_capacity((w * h) as usize);
                    for y in part.top..part.bottom {
                        let from = (y * size.0) as usize + part.left as usize;
                        drawn.extend_from_slice(std::slice::from_raw_parts(
                            pixels.add(from),
                            w as usize,
                        ));
                    }
                    drawn
                };
                let mut there = behind.clone();
                there.shift(-part.left as f32, -part.top as f32);
                let all = whole_px((w, h));
                super::behind::buffered(dc, &part, |dc| compose(shared, dc, &all, &there, &drawn))
            })
    })
}

/// `gradient` across a frame of `w` by `h` pixels: interpolated in sRGB
/// (`GAMMA_2_2`), alpha apart from the colours as a stop collection made by
/// a Direct2D 1.0 target does, and its end colours running on.
fn gradient_brush(
    target: &ID2D1RenderTarget,
    gradient: &LinearGradient,
    w: f32,
    h: f32,
) -> Result<ID2D1LinearGradientBrush> {
    let stops: Vec<D2D1_GRADIENT_STOP> = gradient
        .stops
        .iter()
        .map(|stop| D2D1_GRADIENT_STOP {
            position: stop.offset,
            color: color(stop.color, 1.0),
        })
        .collect();
    let at = |(x, y): (f32, f32)| D2D_POINT_2F { X: x * w, Y: y * h };
    // SAFETY: the stops and the properties outlive the calls that copy them.
    unsafe {
        let stops =
            target.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        target.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: at(gradient.from),
                endPoint: at(gradient.to),
            },
            None,
            &stops,
        )
    }
}

fn stroke_style(factory: &ID2D1Factory, cap: LineCap, join: LineJoin) -> Result<ID2D1StrokeStyle> {
    let cap = match cap {
        LineCap::Round => D2D1_CAP_STYLE_ROUND,
        LineCap::Square => D2D1_CAP_STYLE_SQUARE,
        _ => D2D1_CAP_STYLE_FLAT,
    };
    let join = match join {
        LineJoin::Round => D2D1_LINE_JOIN_ROUND,
        LineJoin::Bevel => D2D1_LINE_JOIN_BEVEL,
        _ => D2D1_LINE_JOIN_MITER_OR_BEVEL,
    };
    // SAFETY: the properties are fully initialized; no dashes.
    unsafe {
        factory.CreateStrokeStyle(
            &D2D1_STROKE_STYLE_PROPERTIES {
                startCap: cap,
                endCap: cap,
                dashCap: cap,
                lineJoin: join,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            },
            None,
        )
    }
}

/// `path` stroked in `line` (`width` pixels, round caps and joins) into a
/// `w_px` x `h_px` opaque top-down BGRA buffer filled with `bg`, its view
/// box fitted (contained, centred) in it: a symbol image (`images.rs`).
pub(super) fn render_path_pixels(
    shared: &Shared,
    path: &ShapePath,
    line: Rgba,
    width: f32,
    w_px: i32,
    h_px: i32,
    bg: Rgba,
) -> Option<Vec<u8>> {
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    if w_px <= 0 || h_px <= 0 {
        return None;
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w_px,
            biHeight: -h_px,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let len = w_px as usize * h_px as usize * 4;
    // SAFETY: a memory DC and a DIB section made, used and deleted here;
    // `bits` is the section's own w_px * h_px * 4 bytes while it lives.
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return None;
        };
        let old = SelectObject(dc, dib.into());
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, len);
        for px in pixels.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[bg.b, bg.g, bg.r, 255]);
        }
        let rect = RECT {
            left: 0,
            top: 0,
            right: w_px,
            bottom: h_px,
        };
        let drawn = with_target(shared, dc, &rect, |factory, target| {
            let side = w_px.min(h_px) as f32;
            let inset = width / 2.0;
            let box_side = (side - width).max(1.0);
            let origin = (
                (w_px as f32 - side) / 2.0 + inset,
                (h_px as f32 - side) / 2.0 + inset,
            );
            let geometry = shape_geometry_at(factory, path, origin, box_side, box_side)?;
            let style = stroke_style(factory, LineCap::Round, LineJoin::Round)?;
            let brush = target.CreateSolidColorBrush(&color(line, 1.0), None)?;
            target.DrawGeometry(&geometry, &brush, width, &style);
            Ok(())
        });
        let out = drawn.then(|| {
            let mut out = pixels.to_vec();
            for px in out.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
            out
        });
        SelectObject(dc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(dc);
        out
    }
}

/// `path` scaled from its view box to `width` x `height` pixels.
fn shape_geometry(
    factory: &ID2D1Factory,
    path: &ShapePath,
    width: f32,
    height: f32,
) -> Result<ID2D1PathGeometry> {
    shape_geometry_at(factory, path, (0.0, 0.0), width, height)
}

/// `path` scaled from its view box to `width` x `height` pixels, its
/// origin at `origin`.
fn shape_geometry_at(
    factory: &ID2D1Factory,
    path: &ShapePath,
    origin: (f32, f32),
    width: f32,
    height: f32,
) -> Result<ID2D1PathGeometry> {
    let sx = width / path.view_box.width;
    let sy = height / path.view_box.height;
    let p = |x: f32, y: f32| point(origin.0 + x * sx, origin.1 + y * sy);
    // SAFETY: COM calls on objects of this thread; the sink is closed
    // before the geometry is used.
    unsafe {
        let geometry = factory.CreatePathGeometry()?;
        let sink = geometry.Open()?;
        sink.SetFillMode(match path.fill_rule {
            FillRule::EvenOdd => D2D1_FILL_MODE_ALTERNATE,
            _ => D2D1_FILL_MODE_WINDING,
        });
        // SVG semantics: a figure is open from MoveTo to the next MoveTo or
        // Close; after a Close the pen is back at the figure's start.
        let mut open = false;
        let mut start = (0.0, 0.0);
        let mut current = (0.0, 0.0);
        let begin = |sink: &ID2D1GeometrySink, open: &mut bool, at: (f32, f32)| {
            if !*open {
                sink.BeginFigure(p(at.0, at.1), D2D1_FIGURE_BEGIN_FILLED);
                *open = true;
            }
        };
        for command in &path.commands {
            match *command {
                PathCommand::MoveTo { x, y } => {
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        open = false;
                    }
                    start = (x, y);
                    current = (x, y);
                    begin(&sink, &mut open, start);
                }
                PathCommand::LineTo { x, y } => {
                    begin(&sink, &mut open, current);
                    sink.AddLine(p(x, y));
                    current = (x, y);
                }
                PathCommand::QuadTo { cx, cy, x, y } => {
                    begin(&sink, &mut open, current);
                    sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                        point1: p(cx, cy),
                        point2: p(x, y),
                    });
                    current = (x, y);
                }
                PathCommand::CubicTo {
                    c1x,
                    c1y,
                    c2x,
                    c2y,
                    x,
                    y,
                } => {
                    begin(&sink, &mut open, current);
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: p(c1x, c1y),
                        point2: p(c2x, c2y),
                        point3: p(x, y),
                    });
                    current = (x, y);
                }
                PathCommand::Close => {
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        open = false;
                    }
                    current = start;
                }
                _ => {}
            }
        }
        if open {
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        sink.Close()?;
        Ok(geometry)
    }
}

/// Surface `id`'s shadow, or where it falls, changed: repaint what it
/// falls on, its parent and the siblings it lies over.
pub(super) fn repaint_shadow(st: &State, id: u64) {
    let Some(w) = st.widgets.get(&id) else {
        return;
    };
    // SAFETY: plain window-manager calls on live windows.
    unsafe {
        if let Ok(parent) = GetParent(w.hwnd) {
            let _ = InvalidateRect(Some(parent), None, true);
        }
        for below in super::behind::siblings_below(st, WidgetId(id)) {
            if let Some(b) = st.widgets.get(&below.0) {
                let _ = InvalidateRect(Some(b.hwnd), None, false);
            }
        }
    }
}

/// After a change that moves or reshapes widget `id`'s shadow.
pub(super) fn shadow_changed(st: &State, id: u64) {
    if st.widgets.get(&id).is_some_and(|w| w.shadow.is_some()) {
        repaint_shadow(st, id);
    }
}

/// Whether child windows can be layered (`WS_EX_LAYERED` on `WS_CHILD`),
/// which surface opacity needs: probed once with a throwaway pair of
/// windows.
pub(super) fn layered_children_supported() -> bool {
    static SUPPORTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        // SAFETY: creates and destroys two windows of a system class on
        // this thread; nothing else sees them.
        unsafe {
            let class = windows::core::w!("STATIC");
            let Ok(host) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                None,
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                None,
                None,
            ) else {
                return false;
            };
            let child = CreateWindowExW(
                WS_EX_LAYERED,
                class,
                None,
                WS_CHILD,
                0,
                0,
                5,
                5,
                Some(host),
                None,
                None,
                None,
            );
            let ok = match child {
                Ok(child) => {
                    let layered =
                        GetWindowLongPtrW(child, GWL_EXSTYLE) & WS_EX_LAYERED.0 as isize != 0;
                    layered
                        && SetLayeredWindowAttributes(child, Default::default(), 128, LWA_ALPHA)
                            .is_ok()
                }
                Err(_) => false,
            };
            let _ = DestroyWindow(host);
            ok
        }
    })
}

/// Apply surface opacity to `hwnd` as a layered child window; fully
/// opaque surfaces stop being layered.
pub(super) fn apply_opacity(hwnd: HWND, opacity: f32) {
    if !layered_children_supported() {
        return;
    }
    // SAFETY: style and layering calls on a live child window.
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if opacity >= 1.0 {
            if ex & WS_EX_LAYERED.0 as isize != 0 {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED.0 as isize));
            }
            return;
        }
        if ex & WS_EX_LAYERED.0 as isize == 0 {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
        }
        let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round().max(1.0) as u8;
        let _ = SetLayeredWindowAttributes(hwnd, Default::default(), alpha, LWA_ALPHA);
    }
}

/// The opacity `hwnd` is presented at: its layered alpha when it is a
/// layered window, else 1 (for the test driver's readback).
pub(super) fn presented_opacity(hwnd: HWND) -> f32 {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetLayeredWindowAttributes, LAYERED_WINDOW_ATTRIBUTES_FLAGS,
    };
    // SAFETY: plain queries on a live window; the out pointers are valid.
    unsafe {
        if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_LAYERED.0 as isize == 0 {
            return 1.0;
        }
        let mut alpha = 255u8;
        let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
        if GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)).is_err()
            || flags.0 & LWA_ALPHA.0 == 0
        {
            return 1.0;
        }
        f32::from(alpha) / 255.0
    }
}

/// The resolved stroke of a shape, in pixels.
pub(super) fn stroke_px(
    stroke: Option<Stroke>,
    palette: Palette,
    dpi: u32,
) -> Option<(Rgba, f32, LineCap, LineJoin)> {
    stroke.map(|s| {
        (
            resolve(s.color, palette),
            s.width * dpi as f32 / 96.0,
            s.cap,
            s.join,
        )
    })
}

/// The two strokes of Fluent's focus visual for `palette`: outer, inner.
fn focus_colors(palette: Palette) -> (Rgba, Rgba) {
    use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, COLOR_WINDOWTEXT};
    let sys = super::appearance::sys_color;
    match palette {
        // FocusStrokeColorOuter / Inner (Windows 11 light and dark).
        Palette::Light => (Rgba::new(0, 0, 0, 228), Rgba::new(255, 255, 255, 179)),
        Palette::Dark => (Rgba::rgb(255, 255, 255), Rgba::new(0, 0, 0, 179)),
        Palette::HighContrast => (sys(COLOR_WINDOWTEXT), sys(COLOR_WINDOW)),
    }
}

/// A focus ring as it is painted: where its strokes are, in whole pixels in
/// from the control's edge, and their colours.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Ring {
    pub(super) bands: FocusRingBands,
    /// The corners of a ring round a control's parts, pixels
    /// (`theme::ring_frame`): the theme's `RadiusSmall`.
    pub(super) small: f32,
    outer: Rgba,
    inner: Rgba,
}

impl Ring {
    /// Fluent's, for what Fluent draws whatever the theme: a native control,
    /// the command bar, an alert.
    pub(super) fn fluent(palette: Palette, dpi: u32) -> Self {
        thread_local! {
            static FLUENT: (aluminium_core::theme::ThemeMetrics, f32) = {
                let theme = Theme::fluent();
                (theme.metrics, theme.metrics.radius.small)
            };
        }
        let (outer, inner) = focus_colors(palette);
        Ring {
            bands: FLUENT.with(|(metrics, _)| ring_px(metrics, dpi as f32 / 96.0)),
            small: FLUENT.with(|(_, small)| small * dpi as f32 / 96.0),
            outer,
            inner,
        }
    }

    /// The ring of the theme widget `id` is under, on a fill of `on`.
    /// Fluent's own if the core has no theme for it.
    ///
    /// Not while the state is borrowed: a computed theme is the app's code.
    pub(super) fn of(shared: &Shared, id: WidgetId, palette: Palette, dpi: u32, on: Rgba) -> Self {
        let place = aluminium_core::theme::ThemePlace::Widget(id);
        let fluent = Ring::fluent(palette, dpi);
        let Some(theme) = shared.core.theme_at(place) else {
            // The core is busy: what the widget had, if it is the last one.
            let last = shared.last_ring.get();
            return last.filter(|(w, _)| *w == id).map_or(fluent, |(_, r)| r);
        };
        let bands = ring_px(&theme.theme().metrics, dpi as f32 / 96.0);
        let own = resolve(
            theme.resolve(aluminium_core::theme::ColorToken::FocusRing),
            palette,
        );
        // A contrast theme's colours are the system's. A keyline keeps the
        // ring readable on any fill; without one, its colour has to be.
        let outer = match palette {
            Palette::HighContrast => fluent.outer,
            _ if bands.keyline.is_some() => own,
            _ => crate::logic::readable_on(on, [own, fluent.outer, fluent.inner]),
        };
        let ring = Ring {
            bands,
            small: theme.theme().metrics.radius.small * dpi as f32 / 96.0,
            outer,
            inner: fluent.inner,
        };
        shared.last_ring.set(Some((id, ring)));
        ring
    }
}

/// Draw `ring` inside the edge of `rect` with corners of `radii`, pixels.
fn draw_ring(
    factory: &ID2D1Factory,
    target: &ID2D1RenderTarget,
    rect: &D2D_RECT_F,
    radii: CornerRadii,
    ring: &Ring,
) -> Result<()> {
    let (w, h) = extent(rect);
    let frame = Rect::new(rect.left, rect.top, w, h);
    let keyline = ring.bands.keyline.map(|band| (band, ring.inner));
    for (band, c) in [(ring.bands.ring, ring.outer)].into_iter().chain(keyline) {
        let (line, radii) = band.centreline(frame, radii);
        let line = D2D_RECT_F {
            left: line.x,
            top: line.y,
            right: line.x + line.width,
            bottom: line.y + line.height,
        };
        // SAFETY: drawing between BeginDraw and EndDraw on this thread.
        unsafe {
            let brush = target.CreateSolidColorBrush(&color(c, 1.0), None)?;
            let path = rounded_path(factory, line, radii)?;
            target.DrawGeometry(&path, &brush, band.width(), None);
        }
    }
    Ok(())
}

/// Paint the focus visual `ring` over what `hdc` shows in `rect`, inside
/// the edge and following `radii` (pixels). Replaces GDI's dotted focus
/// rectangle.
pub(super) fn paint_focus_visual(
    shared: &Shared,
    hdc: HDC,
    rect: &RECT,
    radii: CornerRadii,
    ring: &Ring,
) -> bool {
    with_target(shared, hdc, rect, |factory, target| {
        draw_ring(factory, target, &whole(rect), radii, ring)
    })
}

/// A Fluent toggle switch's track size, in points.
pub(super) const TOGGLE_TRACK: (f32, f32) = (40.0, 20.0);

/// Room for the focus visual around the track, in points per side.
pub(super) const TOGGLE_MARGIN: f32 = 3.0;

/// The switch's width, in points. The core lays a themed switch out at the
/// native one's width, and a child window cannot draw outside its parent:
/// this holds the track with its focus ring (40 + 2 × 3) and a themed
/// track up to 48 wide (the Fluent preset's is 40, as WinUI's).
pub(super) const TOGGLE_WIDTH: f32 = 48.0;

/// What a toggle switch shows.
#[derive(Clone, Copy, Debug)]
pub(super) struct ToggleLook {
    pub(super) behind: Rgba,
    pub(super) on: bool,
    pub(super) enabled: bool,
    pub(super) hot: bool,
    pub(super) pressed: bool,
    pub(super) focused: bool,
    pub(super) palette: Palette,
    pub(super) accent: Rgba,
    pub(super) dpi: u32,
}

/// The colours of a toggle: track fill, track stroke, thumb. `None`: not
/// drawn.
pub(super) fn toggle_colors(
    look: &ToggleLook,
) -> (Option<D2D1_COLOR_F>, Option<D2D1_COLOR_F>, D2D1_COLOR_F) {
    use windows::Win32::Graphics::Gdi::{
        COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT,
    };
    let sys = |i| color(super::appearance::sys_color(i), 1.0);
    let (black, white) = (Rgba::rgb(0, 0, 0), Rgba::rgb(255, 255, 255));
    let dark = look.palette == Palette::Dark;
    // The Windows 11 ToggleSwitch resources, light and dark.
    let ink = if dark { white } else { black };
    match (look.palette, look.on, look.enabled) {
        (Palette::HighContrast, true, true) => (
            Some(sys(if look.hot {
                COLOR_WINDOWTEXT
            } else {
                COLOR_HIGHLIGHT
            })),
            None,
            sys(COLOR_HIGHLIGHTTEXT),
        ),
        (Palette::HighContrast, false, true) => (
            None,
            Some(sys(if look.hot {
                COLOR_HIGHLIGHT
            } else {
                COLOR_WINDOWTEXT
            })),
            sys(if look.hot {
                COLOR_HIGHLIGHT
            } else {
                COLOR_WINDOWTEXT
            }),
        ),
        (Palette::HighContrast, true, false) => {
            (Some(sys(COLOR_GRAYTEXT)), None, sys(COLOR_WINDOW))
        }
        (Palette::HighContrast, false, false) => {
            (None, Some(sys(COLOR_GRAYTEXT)), sys(COLOR_GRAYTEXT))
        }
        (_, true, true) => {
            // AccentFillColorDefault: the palette's accent (a lighter
            // shade in dark, `Palette::accent`); hover and pressed
            // fade it.
            let fill = look.accent;
            let opacity = if look.pressed {
                0.8
            } else if look.hot {
                0.9
            } else {
                1.0
            };
            let thumb = if dark { black } else { white };
            (Some(color(fill, opacity)), None, color(thumb, 1.0))
        }
        (_, false, true) => {
            // ControlAltFillColorSecondary/Tertiary/Quarternary,
            // ControlStrongStrokeColorDefault, TextFillColorSecondary.
            let fill = match (dark, look.hot, look.pressed) {
                (false, _, true) => 0.094,
                (false, true, _) => 0.059,
                (false, ..) => 0.024,
                (true, _, true) => 0.071,
                (true, true, _) => 0.043,
                (true, ..) => 0.1,
            };
            let fill = if dark {
                color(white, fill)
            } else {
                color(black, fill)
            };
            let (stroke, thumb) = if dark { (0.545, 0.773) } else { (0.612, 0.62) };
            (Some(fill), Some(color(ink, stroke)), color(ink, thumb))
        }
        (_, true, false) => {
            // AccentFillColorDisabled, TextOnAccentFillColorDisabled.
            let fill = if dark { 0.157 } else { 0.216 };
            let thumb = if dark {
                color(white, 0.53)
            } else {
                color(white, 1.0)
            };
            (Some(color(ink, fill)), None, thumb)
        }
        (_, false, false) => {
            // ControlStrongStrokeColorDisabled for stroke and thumb.
            let a = if dark { 0.157 } else { 0.216 };
            (None, Some(color(ink, a)), color(ink, a))
        }
    }
}

/// Paint a Fluent toggle switch in `rect`: `behind` everywhere, the track
/// centred with [`TOGGLE_MARGIN`] around it, the thumb at its end (12
/// points across, 14 hovered, a 17 by 14 pill pressed), and the focus
/// visual around the track when `focused`.
pub(super) fn paint_toggle(shared: &Shared, hdc: HDC, rect: &RECT, look: &ToggleLook) -> bool {
    let (fill, stroke, thumb) = toggle_colors(look);
    let focus = look.focused.then(|| Ring::fluent(look.palette, look.dpi));
    with_target(shared, hdc, rect, |factory, target| {
        let s = look.dpi as f32 / 96.0;
        let (w, h) = (
            (rect.right - rect.left) as f32,
            (rect.bottom - rect.top) as f32,
        );
        let (tw, th) = (TOGGLE_TRACK.0 * s, TOGGLE_TRACK.1 * s);
        let left = ((w - tw) / 2.0).round();
        let top = ((h - th) / 2.0).round();
        let track = D2D_RECT_F {
            left,
            top,
            right: left + tw,
            bottom: top + th,
        };
        let pill = |r: D2D_RECT_F| {
            let radius = (r.bottom - r.top) / 2.0;
            rounded_path(factory, r, CornerRadii::all(radius))
        };
        // SAFETY: drawing between BeginDraw and EndDraw on this thread.
        unsafe {
            target.Clear(Some(&color(look.behind, 1.0)));
            if let Some(fill) = fill {
                let brush = target.CreateSolidColorBrush(&fill, None)?;
                target.FillGeometry(&pill(track)?, &brush, None);
            }
            if let Some(stroke) = stroke {
                let width = s.round().max(1.0);
                let half = width / 2.0;
                let inset = D2D_RECT_F {
                    left: track.left + half,
                    top: track.top + half,
                    right: track.right - half,
                    bottom: track.bottom - half,
                };
                let brush = target.CreateSolidColorBrush(&stroke, None)?;
                target.DrawGeometry(&pill(inset)?, &brush, width, None);
            }
            // The thumb: centred 10 points from the track's end it sits at.
            let (thumb_w, thumb_h) = if look.pressed && look.enabled {
                (17.0 * s, 14.0 * s)
            } else if look.hot && look.enabled {
                (14.0 * s, 14.0 * s)
            } else {
                (12.0 * s, 12.0 * s)
            };
            let centre_y = top + th / 2.0;
            let inset = 3.0 * s;
            let (x0, x1) = if look.on {
                let right = track.right - inset - (14.0 * s - thumb_h) / 2.0;
                (right - thumb_w, right)
            } else {
                let left = track.left + inset + (14.0 * s - thumb_h) / 2.0;
                (left, left + thumb_w)
            };
            let knob = D2D_RECT_F {
                left: x0,
                top: centre_y - thumb_h / 2.0,
                right: x1,
                bottom: centre_y + thumb_h / 2.0,
            };
            let brush = target.CreateSolidColorBrush(&thumb, None)?;
            target.FillGeometry(&pill(knob)?, &brush, None);
            if let Some(ring) = focus {
                // Round the track, in the room the control has for it.
                let (around, _) = inside(track, CornerRadii::default(), -TOGGLE_MARGIN * s);
                draw_ring(factory, target, &around, CornerRadii::all(h), &ring)?;
            }
        }
        Ok(())
    })
}

/// One thing a drawn control paints (the command bar, `command_bar.rs`),
/// in the client pixels of the DC it paints.
pub(super) enum Mark {
    /// A rounded fill.
    Fill {
        rect: D2D_RECT_F,
        radius: f32,
        color: Rgba,
    },
    /// A fill with each corner's own radius (a table's header, rounded only
    /// at the top).
    FillCorners {
        rect: D2D_RECT_F,
        radii: CornerRadii,
        color: Rgba,
    },
    /// A rounded outline `width` pixels wide, inside `rect`.
    Outline {
        rect: D2D_RECT_F,
        radius: f32,
        color: Rgba,
        width: f32,
    },
    /// A straight line.
    Line {
        from: (f32, f32),
        to: (f32, f32),
        color: Rgba,
        width: f32,
    },
    /// An icon drawing (`aluminium_core::view::fallback_path`) stroked in
    /// `rect`, `width` pixels wide, with round caps and joins.
    Icon {
        rect: D2D_RECT_F,
        path: ShapePath,
        color: Rgba,
        width: f32,
    },
    /// The focus visual just inside `rect`.
    Focus {
        rect: D2D_RECT_F,
        radii: CornerRadii,
        ring: Ring,
    },
}

/// Paint `marks`, in order, into `hdc`, whose client area is `rect`.
/// False when Direct2D is not available.
pub(super) fn paint_marks(shared: &Shared, hdc: HDC, rect: &RECT, marks: &[Mark]) -> bool {
    if marks.is_empty() {
        return true;
    }
    with_target(shared, hdc, rect, |factory, target| {
        for mark in marks {
            // SAFETY: drawing between BeginDraw and EndDraw on this thread.
            unsafe {
                match mark {
                    Mark::Fill {
                        rect,
                        radius,
                        color: c,
                    } => {
                        let r = fitted(CornerRadii::all(*radius), rect);
                        let brush = target.CreateSolidColorBrush(&color(*c, 1.0), None)?;
                        target.FillGeometry(&rounded_path(factory, *rect, r)?, &brush, None);
                    }
                    Mark::FillCorners {
                        rect,
                        radii,
                        color: c,
                    } => {
                        let r = fitted(*radii, rect);
                        let brush = target.CreateSolidColorBrush(&color(*c, 1.0), None)?;
                        target.FillGeometry(&rounded_path(factory, *rect, r)?, &brush, None);
                    }
                    Mark::Outline {
                        rect,
                        radius,
                        color: c,
                        width,
                    } => {
                        let radii = CornerRadii::all(*radius);
                        let (inset, r) = inside(*rect, radii, width / 2.0);
                        let brush = target.CreateSolidColorBrush(&color(*c, 1.0), None)?;
                        target.DrawGeometry(
                            &rounded_path(factory, inset, r)?,
                            &brush,
                            *width,
                            None,
                        );
                    }
                    Mark::Line {
                        from,
                        to,
                        color: c,
                        width,
                    } => {
                        let brush = target.CreateSolidColorBrush(&color(*c, 1.0), None)?;
                        target.DrawLine(
                            point(from.0, from.1),
                            point(to.0, to.1),
                            &brush,
                            *width,
                            None,
                        );
                    }
                    Mark::Icon {
                        rect,
                        path,
                        color: c,
                        width,
                    } => {
                        let geometry = shape_geometry_at(
                            factory,
                            path,
                            (rect.left, rect.top),
                            rect.right - rect.left,
                            rect.bottom - rect.top,
                        )?;
                        let brush = target.CreateSolidColorBrush(&color(*c, 1.0), None)?;
                        let style = stroke_style(factory, LineCap::Round, LineJoin::Round)?;
                        target.DrawGeometry(&geometry, &brush, *width, &style);
                    }
                    Mark::Focus { rect, radii, ring } => {
                        draw_ring(factory, target, rect, *radii, ring)?;
                    }
                }
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    //! Drawing into a bitmap in memory: no window, and nothing on screen.

    use super::*;
    use aluminium_core::protocol::GradientStop;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, SelectObject,
        BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };

    /// `gradient` filling a white `w` by `h` bitmap: its `[r, g, b]`s.
    fn filled(gradient: &LinearGradient, w: i32, h: i32) -> Vec<[u8; 3]> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        // SAFETY: a memory DC and a DIB section made, drawn on, read and
        // deleted here; `bits` is the section's `w * h * 4` bytes.
        unsafe {
            let dc = CreateCompatibleDC(None);
            let dib = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
                .expect("a bitmap");
            let old = SelectObject(dc, dib.into());
            let factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).expect("Direct2D");
            let target = dc_target(&factory).expect("a target");
            let rect = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            target.BindDC(dc, &rect).expect("bound");
            target.BeginDraw();
            target.Clear(Some(&color(Rgba::rgb(255, 255, 255), 1.0)));
            let (fw, fh) = (w as f32, h as f32);
            let brush = gradient_brush(&target, gradient, fw, fh).expect("a brush");
            let whole = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: fw,
                bottom: fh,
            };
            target.FillRectangle(&whole, &brush);
            target.EndDraw(None, None).expect("drawn");
            let _ = GdiFlush();
            let bytes = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
            let pixels = bytes.as_chunks::<4>().0.iter();
            let pixels = pixels.map(|&[b, g, r, _]| [r, g, b]).collect();
            SelectObject(dc, old);
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(dc);
            pixels
        }
    }

    fn near(found: [u8; 3], expected: [u8; 3]) -> bool {
        found.iter().zip(expected).all(|(f, e)| f.abs_diff(e) <= 5)
    }

    /// Every pixel of a row is the colour the contract gives there: sRGB
    /// interpolation, alpha not premultiplied (half red at half alpha over
    /// white is `[191, 128, 128]`), hard edges, and end colours running on.
    #[test]
    fn a_gradient_brush_has_the_contracts_colours() {
        let (red, blue) = (Rgba::rgb(255, 0, 0), Rgba::rgb(0, 0, 255));
        let across = |from: f32, to: f32, stops: &[(f32, Rgba)]| {
            let stops = stops.iter().map(|&(at, c)| GradientStop::new(at, c));
            LinearGradient::new((from, 0.0), (to, 0.0), stops.collect())
        };
        let (w, h) = (100, 4);
        for gradient in [
            across(0.0, 1.0, &[(0.0, red), (1.0, blue)]),
            across(0.0, 1.0, &[(0.0, Rgba::new(0, 0, 0, 0)), (1.0, red)]),
            across(0.25, 0.75, &[(0.0, red), (1.0, blue)]),
            across(
                0.0,
                1.0,
                &[(0.0, red), (0.5, red), (0.5, blue), (1.0, blue)],
            ),
        ] {
            let pixels = filled(&gradient, w, h);
            for x in 0..w as usize {
                let along = (x as f32 + 0.5) / w as f32;
                let at = (along - gradient.from.0) / (gradient.to.0 - gradient.from.0);
                let c = gradient.color_at(at).expect("a colour");
                let alpha = f32::from(c.a) / 255.0;
                let over = |v: u8| (f32::from(v) * alpha + 255.0 * (1.0 - alpha)).round() as u8;
                let expected = [over(c.r), over(c.g), over(c.b)];
                let found = pixels[2 * w as usize + x];
                assert!(
                    near(found, expected),
                    "{gradient:?} at {x}: {found:?}, not {expected:?}"
                );
            }
        }
    }

    /// The bands are at right angles to the line in points, not in
    /// fractions of the frame.
    #[test]
    fn a_diagonal_gradients_bands_are_at_right_angles_to_it() {
        let stops = vec![
            GradientStop::new(0.0, Rgba::rgb(255, 0, 0)),
            GradientStop::new(1.0, Rgba::rgb(0, 0, 255)),
        ];
        let gradient = LinearGradient::new((0.0, 0.0), (1.0, 1.0), stops);
        let pixels = filled(&gradient, 100, 30);
        let lower_left = pixels[29 * 100];
        assert!(near(lower_left, [234, 0, 21]), "{lower_left:?}");
    }
}
