//! A surface: its rounded outline, what clips its children, whether the
//! pointer follows the clip, and a shadow that nothing clips.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use aluminium_winui::bindings::*;
use aluminium_winui::handler;
use windows_core::Interface;
use windows_numerics::{Vector2, Vector3};

use super::desk;
use super::probe::{beat, load, named, tree_stage, wait};
use super::stage::*;

/// Top left, top right, bottom right, bottom left.
const RADII: [f64; 4] = [30.0, 10.0, 40.0, 0.0];
/// The surface, in units.
const BOX: [f64; 4] = [60.0, 40.0, 160.0, 100.0];

struct View {
    stage: Stage,
    scale: f64,
}

/// What the screen shows of an area of the window, in pixels.
struct Shot {
    w: i32,
    h: i32,
    data: Vec<u8>,
}

impl Shot {
    fn at(&self, x: i32, y: i32) -> [f64; 3] {
        let (x, y) = (x.clamp(0, self.w - 1), y.clamp(0, self.h - 1));
        let i = ((y * self.w + x) * 4) as usize;
        [self.data[i + 2], self.data[i + 1], self.data[i]].map(f64::from)
    }
}

impl View {
    fn new(scale: f64) -> Result<Self, Box<dyn std::error::Error>> {
        let (stage, _) = tree_stage("<Canvas @ Background='White'/>")?;
        stage
            .island
            .bridge()?
            .cast::<IContentSiteBridge>()?
            .SetOverrideScale(scale as f32)?;
        stage.show();
        Ok(Self { stage, scale })
    }

    fn put(&self, xaml: &str) -> Result<FrameworkElement, Box<dyn std::error::Error>> {
        let root = load(xaml)?;
        self.stage.island.set_content(&root.cast()?)?;
        wait(350);
        Ok(root)
    }

    fn point(&self, x: f64, y: f64) -> windows::Win32::Foundation::POINT {
        desk::to_screen(
            self.stage.hwnd,
            (x * self.scale).floor() as i32,
            (y * self.scale).floor() as i32,
        )
    }

    fn shot(&self) -> Result<Shot, Box<dyn std::error::Error>> {
        // Out of the picture.
        // SAFETY: pointer input on a test machine.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetCursorPos(1000, 700);
        }
        wait(60);
        let (w, h) = (620, 440);
        let data = desk::read_screen(self.point(0.0, 0.0), w, h)?;
        Ok(Shot { w, h, data })
    }
}

fn radii_text() -> String {
    RADII.map(|r| r.to_string()).join(",")
}

/// A clip with the four radii.
fn rounded(compositor: &Compositor, size: Vector2) -> windows_core::Result<CompositionClip> {
    let both = |r: f64| Vector2 {
        x: r as f32,
        y: r as f32,
    };
    let clip = compositor.cast::<ICompositor7>()?.CreateRectangleClip()?;
    clip.SetRight(size.x)?;
    clip.SetBottom(size.y)?;
    clip.SetTopLeftRadius(both(RADII[0]))?;
    clip.SetTopRightRadius(both(RADII[1]))?;
    clip.SetBottomRightRadius(both(RADII[2]))?;
    clip.SetBottomLeftRadius(both(RADII[3]))?;
    clip.cast()
}

/// Clip what is in `element` to the box's outline by composition.
fn clip(element: &UIElement, how: &str) -> windows_core::Result<()> {
    let visual = ElementCompositionPreview::GetElementVisual(element)?;
    let compositor = visual.cast::<ICompositionObject>()?.Compositor()?;
    let both = |r: f64| Vector2 {
        x: r as f32,
        y: r as f32,
    };
    let size = Vector2 {
        x: BOX[2] as f32,
        y: BOX[3] as f32,
    };
    if how == "geometric clip" {
        // One radius for all corners is all this geometry has.
        let shape = compositor
            .cast::<ICompositor5>()?
            .CreateRoundedRectangleGeometry()?;
        shape.SetSize(size)?;
        shape.SetCornerRadius(both(RADII[0]))?;
        let clip = compositor
            .cast::<ICompositor6>()?
            .CreateGeometricClipWithGeometry(&shape.cast::<CompositionGeometry>()?)?;
        visual.SetClip(&clip.cast::<CompositionClip>()?)
    } else {
        visual.SetClip(&rounded(&compositor, size)?)
    }
}

/// `<scale>`: a child larger than its rounded parent. Where does it show,
/// and where does the pointer find it?
pub fn clips(args: &[String]) -> Outcome {
    let view = View::new(args[0].parse()?)?;
    let [x, y, w, h] = BOX;
    let child = format!(
        "<Rectangle x:Name='child' Fill='Red' Canvas.Left='-20' Canvas.Top='-20' Width='{}' Height='{}'/>",
        w + 40.0,
        h + 40.0
    );
    let place = format!("Canvas.Left='{x}' Canvas.Top='{y}' Width='{w}' Height='{h}'");
    let page =
        |inside: String| format!("<Canvas @ x:Name='behind' Background='White'>{inside}</Canvas>");
    let r = radii_text();
    let ways = [
        (
            "no clip",
            page(format!("<Canvas x:Name='box' {place} Background='Blue'>{child}</Canvas>")),
        ),
        (
            "Border with a corner radius",
            page(format!(
                "<Border x:Name='box' {place} CornerRadius='{r}' Background='Blue'><Canvas>{child}</Canvas></Border>"
            )),
        ),
        (
            "Border, its child as large as itself",
            page(format!(
                "<Border x:Name='box' {place} CornerRadius='{r}' Background='Blue'><Rectangle x:Name='child' Fill='Red'/></Border>"
            )),
        ),
        (
            "UIElement.Clip",
            page(format!(
                "<Canvas x:Name='box' {place} Background='Blue'><Canvas.Clip><RectangleGeometry Rect='0,0,{w},{h}'/></Canvas.Clip>{child}</Canvas>"
            )),
        ),
        (
            "rectangle clip",
            page(format!("<Canvas x:Name='box' {place} Background='Blue'>{child}</Canvas>")),
        ),
        (
            "geometric clip",
            page(format!("<Canvas x:Name='box' {place} Background='Blue'>{child}</Canvas>")),
        ),
        (
            "rectangle clip and UIElement.Clip",
            page(format!(
                "<Canvas x:Name='box' {place} Background='Blue'><Canvas.Clip><RectangleGeometry Rect='0,0,{w},{h}'/></Canvas.Clip>{child}</Canvas>"
            )),
        ),
    ];
    for (name, xaml) in ways {
        beat(name);
        let root = view.put(&xaml)?;
        if name.starts_with("rectangle clip") || name == "geometric clip" {
            clip(&named(&root, "box")?, name)?;
            wait(150);
        }
        let log: Rc<RefCell<Vec<&'static str>>> = Rc::default();
        let mut keep = Vec::new();
        for who in ["child", "box", "behind"] {
            let l = log.clone();
            keep.push(named::<IUIElement>(&root, who)?.PointerPressed(handler!(
                move |args: PointerRoutedEventArgs| {
                    l.borrow_mut().push(who);
                    let _ = args.SetHandled(true);
                }
            ))?);
        }
        let shot = view.shot()?;
        let shown = |x: f64, y: f64| {
            let c = shot.at((x * view.scale) as i32, (y * view.scale) as i32);
            match c {
                [r, g, b] if r > 128.0 && g < 128.0 && b < 128.0 => "child",
                [r, g, b] if r < 128.0 && g < 128.0 && b > 128.0 => "box",
                _ => "behind",
            }
        };
        let found = |x: f64, y: f64| -> windows_core::Result<String> {
            let at = Point {
                x: x as f32,
                y: y as f32,
            };
            let all = VisualTreeHelper::FindElementsInHostCoordinatesPoint(
                at,
                &root.cast::<UIElement>()?,
            )?;
            if let Some(one) = all.into_iter().next() {
                return Ok(one.cast::<FrameworkElement>()?.Name()?.to_string());
            }
            Ok("nothing".into())
        };
        // From outside the corner to inside it, by half a unit.
        let corners = [
            ("top left", x, y, 1.0, 1.0),
            ("top right", x + w, y, -1.0, 1.0),
            ("bottom right", x + w, y + h, -1.0, -1.0),
            ("bottom left", x, y + h, 1.0, -1.0),
        ];
        for ((corner, cx, cy, dx, dy), radius) in corners.into_iter().zip(RADII) {
            let first = |test: &dyn Fn(f64, f64) -> bool| {
                (-36..80)
                    .map(|i| f64::from(i) * 0.5 + 0.25)
                    .find(|t| test(cx + dx * t, cy + dy * t))
            };
            let seen = first(&|x, y| shown(x, y) == "child");
            let hit = first(&|x, y| found(x, y).is_ok_and(|f| f == "child"));
            // The arc on the diagonal.
            let arc = radius * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
            // A real press halfway between the corner and the arc, one just
            // inside the arc, and one outside the box.
            let mut pressed = Vec::new();
            for (what, t) in [
                ("outside the box", -6.0),
                ("in the cut corner", arc / 2.0),
                ("inside the arc", arc + 3.0),
            ] {
                if what == "in the cut corner" && arc < 2.0 {
                    continue;
                }
                log.borrow_mut().clear();
                let (px, py) = (cx + dx * t, cy + dy * t);
                desk::click(view.point(px, py));
                wait(90);
                pressed.push(format!(
                    "{what}: shows {}, press goes to {}",
                    shown(px, py),
                    log.borrow().join("+")
                ));
            }
            result(
                name,
                format!(
                    "{corner}, radius {radius}, arc at {arc:.1}: child seen from {seen:?}, found from {hit:?}; {}",
                    pressed.join("; ")
                ),
            );
        }
        drop(keep);
    }
    Ok(())
}

/// The part of a pixel inside a rounded rectangle, by 8 x 8 samples.
fn coverage(px: i32, py: i32, r: [f64; 4], radii: [f64; 4]) -> f64 {
    let mut inside = 0;
    for i in 0..64 {
        let x = f64::from(px) + (f64::from(i % 8) + 0.5) / 8.0 - r[0];
        let y = f64::from(py) + (f64::from(i / 8) + 0.5) / 8.0 - r[1];
        let (w, h) = (r[2], r[3]);
        if x < 0.0 || y < 0.0 || x > w || y > h {
            continue;
        }
        let corner = [
            (radii[0], radii[0] - x, radii[0] - y),
            (radii[1], x - (w - radii[1]), radii[1] - y),
            (radii[2], x - (w - radii[2]), y - (h - radii[2])),
            (radii[3], radii[3] - x, y - (h - radii[3])),
        ];
        let out = corner
            .iter()
            .any(|&(r, dx, dy)| dx > 0.0 && dy > 0.0 && dx * dx + dy * dy > r * r);
        inside += i32::from(!out);
    }
    f64::from(inside) / 64.0
}

/// `<scale>`: a `Border` with four radii against the outline as computed:
/// for several widths of its border.
pub fn outline(args: &[String]) -> Outcome {
    let view = View::new(args[0].parse()?)?;
    let [x, y, w, h] = BOX;
    let s = view.scale;
    let r = radii_text();
    for sizing in ["InnerBorderEdge", "OuterBorderEdge"] {
        for width in [0.0, 1.0, 3.0, 12.0] {
            beat("an outline");
            view.put(&format!(
                "<Canvas @ Background='White'><Border Canvas.Left='{x}' Canvas.Top='{y}' Width='{w}' Height='{h}'
                   CornerRadius='{r}' Background='Blue' BorderBrush='Red' BorderThickness='{width}'
                   BackgroundSizing='{sizing}'/></Canvas>"
            ))?;
            let shot = view.shot()?;
            // Borders are whole pixels, as layout rounds them.
            let line = (width * s).round();
            let outer = [x * s, y * s, w * s, h * s];
            let inner = [
                outer[0] + line,
                outer[1] + line,
                outer[2] - 2.0 * line,
                outer[3] - 2.0 * line,
            ];
            let radii = RADII.map(|r| r * s);
            let (mut worst, mut at, mut over, mut sum) = (0.0f64, (0, 0), 0, 0.0);
            let measure = |inner_radii: [f64; 4], keep: &mut dyn FnMut(f64, i32, i32)| {
                for py in (outer[1] as i32 - 3)..((outer[1] + outer[3]) as i32 + 4) {
                    for px in (outer[0] as i32 - 3)..((outer[0] + outer[2]) as i32 + 4) {
                        let co = coverage(px, py, outer, radii);
                        let ci = coverage(px, py, inner, inner_radii);
                        let ring = (co - ci).max(0.0);
                        let want = [
                            255.0 * (1.0 - co) + 255.0 * ring,
                            255.0 * (1.0 - co),
                            255.0 * (1.0 - co) + 255.0 * ci,
                        ];
                        let got = shot.at(px, py);
                        let off = (0..3).map(|i| (got[i] - want[i]).abs()).fold(0.0, f64::max);
                        keep(off, px, py);
                    }
                }
            };
            measure(radii.map(|r| (r - line).max(0.0)), &mut |off, px, py| {
                sum += off;
                if off > 48.0 {
                    over += 1;
                }
                if off > worst {
                    worst = off;
                    at = (px, py);
                }
            });
            result(
                "outline",
                format!(
                    "{sizing}, border {width}: worst {worst:.0} of 255 at {},{} in the box, {over} pixels over 48, sum {sum:.0}",
                    at.0 - outer[0] as i32,
                    at.1 - outer[1] as i32
                ),
            );
            desk::capture_screen(&format!("outline-{}-{sizing}-{width}.bmp", args[0]))?;
        }
        // Is the background under a border one can see through?
        view.put(&format!(
            "<Canvas @ Background='White'><Border Canvas.Left='{x}' Canvas.Top='{y}' Width='{w}' Height='{h}'
               CornerRadius='{r}' Background='Blue' BorderBrush='#80FF0000' BorderThickness='12'
               BackgroundSizing='{sizing}'/></Canvas>"
        ))?;
        let shot = view.shot()?;
        let middle = shot.at(((x + 6.0) * s) as i32, ((y + h / 2.0) * s) as i32);
        result("under a half-clear border", format!("{sizing}: {middle:?}"));
    }
    Ok(())
}

/// `<scale>`: which outline does a `Border` draw for its radii and its border?
/// The outer radius is taken as the given one plus `out` borders, the inner
/// one as the given one less `inside` borders. `asked`: the radii are ours,
/// `Border` gets them less half its border.
pub fn fit(args: &[String]) -> Outcome {
    let view = View::new(args[0].parse()?)?;
    let [x, y, w, h] = BOX;
    let s = view.scale;
    for width in [1.0, 2.0, 3.0, 12.0] {
        let line = (width * s).round();
        for asked in [false, true] {
            beat("a fit");
            let given = RADII.map(|r| {
                if asked {
                    (r - line / s / 2.0).max(0.0)
                } else {
                    r
                }
            });
            view.put(&format!(
                "<Canvas @ Background='White'><Border Canvas.Left='{x}' Canvas.Top='{y}' Width='{w}' Height='{h}'
                   CornerRadius='{}' Background='Blue' BorderBrush='Red' BorderThickness='{width}'
                   BackgroundSizing='OuterBorderEdge'/></Canvas>",
                given.map(|r| r.to_string()).join(",")
            ))?;
            let shot = view.shot()?;
            let outer = [x * s, y * s, w * s, h * s];
            let inner = [
                outer[0] + line,
                outer[1] + line,
                outer[2] - 2.0 * line,
                outer[3] - 2.0 * line,
            ];
            let guesses: &[(&str, f64, f64)] = if asked {
                &[("as we ask: outer r, inner r - border", 0.0, 1.0)]
            } else {
                &[
                    ("outer r, inner r - border", 0.0, 1.0),
                    ("outer r + half, inner r - half", 0.5, 0.5),
                    ("outer r + border, inner r", 1.0, 0.0),
                    ("outer r, inner r", 0.0, 0.0),
                ]
            };
            for (guess, out, inside) in guesses {
                let round = |r: f64, by: f64| if r == 0.0 { 0.0 } else { (r * s + by).max(0.0) };
                let ro = RADII.map(|r| round(r, out * line));
                let ri = RADII.map(|r| round(r, -inside * line));
                let (mut worst, mut over, mut sum) = (0.0f64, 0, 0.0);
                for py in (outer[1] as i32 - 3)..((outer[1] + outer[3]) as i32 + 4) {
                    for px in (outer[0] as i32 - 3)..((outer[0] + outer[2]) as i32 + 4) {
                        let co = coverage(px, py, outer, ro);
                        let ci = coverage(px, py, inner, ri);
                        // Green is 255 outside only, blue outside and inside.
                        let want = [1.0 - ci, 1.0 - co, 1.0 - co + ci];
                        let got = shot.at(px, py);
                        let off = (0..3)
                            .map(|i| (got[i] - 255.0 * want[i]).abs())
                            .fold(0.0, f64::max);
                        sum += off;
                        worst = worst.max(off);
                        over += i32::from(off > 96.0);
                    }
                }
                result(
                    &format!("border {width}, given {given:?}"),
                    format!("{guess}: worst {worst:.0}, {over} pixels over 96, sum {sum:.0}"),
                );
            }
            desk::capture_screen(&format!("fit-{}-{width}-{asked}.bmp", args[0]))?;
        }
    }
    Ok(())
}

/// `<scale>`: what a child is cut to in a box with a border of 12 and an
/// outer radius of 30: put into the bordered `Border`, and into a second one
/// without a border, inside the first. Against an inner radius of 18.
pub fn inner(args: &[String]) -> Outcome {
    let view = View::new(args[0].parse()?)?;
    let [x, y, w, h] = BOX;
    let s = view.scale;
    let child = "<Canvas><Rectangle x:Name='child' Canvas.Left='-30' Canvas.Top='-30' Width='300' Height='200' Fill='Blue'/></Canvas>";
    let place = format!("Canvas.Left='{x}' Canvas.Top='{y}' Width='{w}' Height='{h}'");
    let line = "CornerRadius='24' BorderBrush='Red' BorderThickness='12'";
    for (name, inside) in [
        (
            "in the bordered one",
            format!("<Border {place} {line}>{child}</Border>"),
        ),
        (
            "in a second one",
            format!(
                "<Border {place} {line}/><Border Canvas.Left='{}' Canvas.Top='{}' Width='{}' Height='{}' CornerRadius='18'>{child}</Border>",
                x + 12.0,
                y + 12.0,
                w - 24.0,
                h - 24.0
            ),
        ),
    ] {
        beat(name);
        let root = view.put(&format!("<Canvas @ Background='White'>{inside}</Canvas>"))?;
        let shot = view.shot()?;
        let want = [(x + 12.0) * s, (y + 12.0) * s, (w - 24.0) * s, (h - 24.0) * s];
        let (mut over, mut under) = (0, 0);
        for py in (y * s) as i32..((y + h) * s) as i32 {
            for px in (x * s) as i32..((x + w) * s) as i32 {
                let ci = coverage(px, py, want, [18.0 * s; 4]);
                // The child is blue; the page around the box has as much blue
                // and is white, so red tells them apart.
                let [red, _, blue] = shot.at(px, py);
                let got = if red < 150.0 { blue / 255.0 } else { 0.0 };
                over += i32::from(ci < 0.05 && got > 0.6);
                under += i32::from(ci > 0.95 && got < 0.4);
            }
        }
        let found = (0..80).map(|i| f64::from(i) * 0.5 + 0.25).find(|t| {
            let at = Point {
                x: (x + t) as f32,
                y: (y + t) as f32,
            };
            root.cast::<UIElement>()
                .and_then(|r| VisualTreeHelper::FindElementsInHostCoordinatesPoint(at, &r))
                .is_ok_and(|all| {
                    all.into_iter().next().is_some_and(|e| {
                        e.cast::<FrameworkElement>()
                            .and_then(|e| e.Name())
                            .is_ok_and(|n| n == "child")
                    })
                })
        });
        result(
            name,
            format!(
                "{over} pixels of the child outside the inner outline, {under} missing inside; found on the diagonal from {found:?} (the arc is at 17.27)"
            ),
        );
        desk::capture_screen(&format!("inner-{}-{}.bmp", args[0], name.replace(' ', "")))?;
    }
    Ok(())
}

/// A shadow in `host`, for the outline of the box, by `way`.
struct Cast {
    sprite: SpriteVisual,
    surface: Option<CompositionVisualSurface>,
}

impl Cast {
    fn new(root: &FrameworkElement, way: &str, n: &str, blur: f32) -> windows_core::Result<Self> {
        let host: UIElement = named(root, &format!("host{n}"))?;
        let element: UIElement = named(root, &format!("box{n}"))?;
        let visual = ElementCompositionPreview::GetElementVisual(&host)?;
        let compositor = visual.cast::<ICompositionObject>()?.Compositor()?;
        let size = Vector2 {
            x: BOX[2] as f32,
            y: BOX[3] as f32,
        };
        let sprite = compositor.CreateSpriteVisual()?;
        sprite.cast::<IVisual>()?.SetSize(size)?;
        let shadow = compositor.cast::<ICompositor2>()?.CreateDropShadow()?;
        shadow.SetBlurRadius(blur)?;
        shadow.SetOffset(Vector3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        })?;
        shadow.SetColor(Color {
            a: 255,
            r: 0,
            g: 0,
            b: 0,
        })?;
        let mut kept = None;
        match way {
            "a picture of the box" => {
                let surface = compositor
                    .cast::<ICompositorWithVisualSurface>()?
                    .CreateVisualSurface()?;
                surface.SetSourceVisual(&ElementCompositionPreview::GetElementVisual(&element)?)?;
                surface.SetSourceSize(size)?;
                let brush = compositor
                    .CreateSurfaceBrushWithSurface(&surface.cast::<ICompositionSurface>()?)?;
                shadow.SetMask(&brush.cast::<CompositionBrush>()?)?;
                kept = Some(surface);
            }
            "a shape of our own" => {
                // Nothing of XAML's: a filled visual with four round corners.
                let fill = compositor.CreateSpriteVisual()?;
                fill.cast::<IVisual>()?.SetSize(size)?;
                let black = compositor.CreateColorBrushWithColor(Color {
                    a: 255,
                    r: 0,
                    g: 0,
                    b: 0,
                })?;
                fill.SetBrush(&black.cast::<CompositionBrush>()?)?;
                fill.cast::<IVisual>()?
                    .SetClip(&rounded(&compositor, size)?)?;
                let group = compositor.CreateContainerVisual()?;
                group.Children()?.InsertAtTop(&fill.cast::<Visual>()?)?;
                let surface = compositor
                    .cast::<ICompositorWithVisualSurface>()?
                    .CreateVisualSurface()?;
                surface.SetSourceVisual(&group.cast::<Visual>()?)?;
                surface.SetSourceSize(size)?;
                let brush = compositor
                    .CreateSurfaceBrushWithSurface(&surface.cast::<ICompositionSurface>()?)?;
                shadow.SetMask(&brush.cast::<CompositionBrush>()?)?;
                kept = Some(surface);
            }
            "a shape's alpha mask" => {
                let shape: Shape = named(root, &format!("shape{n}"))?;
                shadow.SetMask(&shape.GetAlphaMask()?)?;
            }
            _ => {}
        }
        sprite
            .cast::<ISpriteVisual2>()?
            .SetShadow(&shadow.cast::<CompositionShadow>()?)?;
        ElementCompositionPreview::SetElementChildVisual(&host, &sprite.cast::<Visual>()?)?;
        Ok(Self {
            sprite,
            surface: kept,
        })
    }
}

/// The outline as a path's data, from 0, 0.
fn outline_path(w: f64, h: f64) -> String {
    let [a, b, c, d] = RADII;
    format!(
        "M{a},0 L{},0 A{b},{b} 0 0 1 {w},{b} L{w},{} A{c},{c} 0 0 1 {},{h} L{d},{h} A{d},{d} 0 0 1 0,{} L0,{a} A{a},{a} 0 0 1 {a},0 Z",
        w - b,
        h - c,
        w - c,
        h - d
    )
}

fn shadowed(n: &str, x: f64, y: f64) -> String {
    let [_, _, w, h] = BOX;
    let size = format!("Canvas.Left='{x}' Canvas.Top='{y}' Width='{w}' Height='{h}'");
    format!(
        "<Path x:Name='shape{n}' {size} Fill='Black' Opacity='0' IsHitTestVisible='False' Data='{}'/>
         <Canvas x:Name='host{n}' {size}/>
         <Border x:Name='box{n}' {size} CornerRadius='{}' Background='White'/>",
        outline_path(w, h),
        radii_text()
    )
}

/// `<scale>`: shadows by composition: their shape, how far they reach
/// against a Gauss curve, what clips them, and the pointer over them.
pub fn shadows(args: &[String]) -> Outcome {
    let view = View::new(args[0].parse()?)?;
    let [x, y, w, h] = BOX;
    let s = view.scale;
    let page =
        |inside: String| format!("<Canvas @ x:Name='behind' Background='White'>{inside}</Canvas>");
    for way in ["a picture of the box", "a shape of our own"] {
        for blur in [0.0f32, 8.0, 24.0, 48.0] {
            beat("a shadow");
            let root = view.put(&page(shadowed("", x, y)))?;
            let cast = Cast::new(&root, way, "", blur)?;
            wait(200);
            let shot = view.shot()?;
            let dark = |x: f64, y: f64| 1.0 - shot.at((x * s) as i32, (y * s) as i32)[1] / 255.0;
            // Below the middle of the lower edge, by whole units.
            let below: Vec<String> = [0.5, 2.0, 4.0, 6.0, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0]
                .map(|d| format!("{d}: {:.3}", dark(x + 80.0, y + h + d)))
                .into();
            // How far until it is 16 %, and until 2.3 %: one and two sigma.
            let until = |part: f64| {
                (0..240)
                    .map(|i| f64::from(i) * 0.25)
                    .find(|d| dark(x + 80.0, y + h + d) < part)
            };
            // On the diagonal, just outside the box's corner: a round corner
            // is lighter there than the square one below left.
            let corner = |dx: f64, dy: f64| {
                format!(
                    "{:.3}",
                    dark(
                        if dx < 0.0 { x + dx } else { x + w + dx },
                        if dy < 0.0 { y + dy } else { y + h + dy }
                    )
                )
            };
            result(
                way,
                format!(
                    "blur {blur}: below {}; 16% at {:?}, 2.3% at {:?}; corners tl {} tr {} br {} bl {}",
                    below.join(", "),
                    until(0.1587),
                    until(0.0228),
                    corner(-2.0, -2.0),
                    corner(2.0, -2.0),
                    corner(2.0, 2.0),
                    corner(-2.0, 2.0)
                ),
            );
            desk::capture_screen(&format!(
                "shadow-{}-{}-{blur}.bmp",
                args[0],
                way.replace([' ', '\''], "")
            ))?;
            if blur == 24.0 {
                // A larger box: who has to be told?
                for name in ["box", "host"] {
                    named::<IFrameworkElement>(&root, name)?.SetWidth(w + 100.0)?;
                }
                wait(150);
                let size = Vector2 {
                    x: (w + 100.0) as f32,
                    y: h as f32,
                };
                cast.sprite.cast::<IVisual>()?.SetSize(size)?;
                if let Some(surface) = &cast.surface {
                    surface.SetSourceSize(size)?;
                }
                wait(200);
                let shot = view.shot()?;
                let dark =
                    |x: f64, y: f64| 1.0 - shot.at((x * s) as i32, (y * s) as i32)[1] / 255.0;
                result(
                    way,
                    format!(
                        "100 wider: 4 below the added part {:.3}, 4 right of it {:.3}",
                        dark(x + w + 40.0, y + h + 4.0),
                        dark(x + w + 104.0, y + 40.0)
                    ),
                );
                // The pointer over the shadow.
                let log: Rc<RefCell<Vec<&'static str>>> = Rc::default();
                let mut keep = Vec::new();
                for who in ["host", "box", "behind"] {
                    let l = log.clone();
                    keep.push(named::<IUIElement>(&root, who)?.PointerPressed(handler!(
                        move |args: PointerRoutedEventArgs| {
                            l.borrow_mut().push(who);
                            let _ = args.SetHandled(true);
                        }
                    ))?);
                }
                desk::click(view.point(x + 80.0, y + h + 5.0));
                wait(100);
                result(
                    way,
                    format!("a press on the shadow: {}", log.borrow().join("+")),
                );
            }
        }
    }
    // Inside a parent that clips to round corners, and in one that does not.
    let root = view.put(&page(
        shadowed("", x, y).replace("Background='White'", "Background='#40FFFFFF'"),
    ))?;
    for way in ["a picture of the box", "a shape of our own"] {
        let cast = Cast::new(&root, way, "", 24.0)?;
        wait(250);
        let shot = view.shot()?;
        let at =
            |d: f64| 1.0 - shot.at(((x + 80.0) * s) as i32, ((y + h + d) * s) as i32)[1] / 255.0;
        let inside = 1.0 - shot.at(((x + 80.0) * s) as i32, ((y + 50.0) * s) as i32)[1] / 255.0;
        result(
            way,
            format!(
                "a box of a quarter's cover: {:.3} at 2 below, {inside:.3} through it",
                at(2.0)
            ),
        );
        drop(cast);
    }
    for (name, open, close) in [
        (
            "in a Border with a radius",
            "<Border Canvas.Left='20' Canvas.Top='20' Width='240' Height='125' CornerRadius='20' Background='#FFFFFE'><Canvas>",
            "</Canvas></Border>",
        ),
        (
            "in a plain Canvas",
            "<Canvas Canvas.Left='20' Canvas.Top='20' Width='240' Height='125'>",
            "</Canvas>",
        ),
    ] {
        let root = view.put(&page(format!("{open}{}{close}", shadowed("", 40.0, 20.0))))?;
        let _cast = Cast::new(&root, "a picture of the box", "", 48.0)?;
        wait(200);
        let shot = view.shot()?;
        let dark =
            |x: f64, y: f64| 1.0 - shot.at((x * s) as i32, (y * s) as i32)[1] / 255.0;
        // The parent ends at 145; the box at 140.
        result(
            name,
            format!("2 inside {:.3}, 3 outside {:.3}", dark(140.0, 143.0), dark(140.0, 148.0)),
        );
    }
    Ok(())
}

/// `<way|none> <n>`: what many shadows cost.
pub fn cost(args: &[String]) -> Outcome {
    let view = View::new(1.0)?;
    let n = args[1].parse::<usize>()?;
    let mut inside = String::new();
    for i in 0..n {
        inside += &shadowed(
            &i.to_string(),
            (i % 20) as f64 * 20.0,
            (i / 20) as f64 * 20.0,
        );
    }
    let before = desk::private_mb();
    let begun = Instant::now();
    let root = view.put(&format!("<Canvas @ Background='White'>{inside}</Canvas>"))?;
    let mut casts = Vec::new();
    if args[0] != "none" {
        for i in 0..n {
            casts.push(Cast::new(&root, &args[0], &i.to_string(), 24.0)?);
        }
    }
    let made = begun.elapsed().as_millis();
    wait(1500);
    result(
        &args[0],
        format!(
            "{n} boxes: {made} ms with 350 ms of waiting, {} MB more",
            desk::private_mb() as i64 - before as i64
        ),
    );
    Ok(())
}

/// How far a shadow of this `BlurRadius` is drawn round its shape.
fn reach(blur: f32) -> f32 {
    (blur * 1.5).ceil()
}

/// One brush for every box with these radii: `mask` is the smallest shape that
/// has the corners, else the shadow itself of a shape a little larger. Nine
/// parts, of which the middle ones stretch. Also the surface, to keep.
fn shared(
    compositor: &Compositor,
    mask: bool,
    blur: f32,
) -> windows_core::Result<(CompositionBrush, CompositionVisualSurface)> {
    let [tl, tr, br, bl] = RADII.map(|r| r as f32);
    let m = if mask { 0.0 } else { reach(blur) };
    // Within `m` of an edge the blur still changes, inside as outside.
    let [l, t, r, b] = [tl.max(bl), tl.max(tr), tr.max(br), bl.max(br)].map(|v| v + m);
    let shape = Vector2 {
        x: l + r + 2.0,
        y: t + b + 2.0,
    };
    let whole = Vector2 {
        x: shape.x + 2.0 * m,
        y: shape.y + 2.0 * m,
    };
    let group = compositor.CreateContainerVisual()?;
    let black = Color {
        a: 255,
        r: 0,
        g: 0,
        b: 0,
    };
    let fill = compositor.CreateSpriteVisual()?;
    fill.cast::<IVisual>()?.SetSize(shape)?;
    fill.SetBrush(
        &compositor
            .CreateColorBrushWithColor(black)?
            .cast::<CompositionBrush>()?,
    )?;
    fill.cast::<IVisual>()?
        .SetClip(&rounded(compositor, shape)?)?;
    if mask {
        group.Children()?.InsertAtTop(&fill.cast::<Visual>()?)?;
    } else {
        let inner = compositor.CreateContainerVisual()?;
        inner.Children()?.InsertAtTop(&fill.cast::<Visual>()?)?;
        let surface = picture(compositor, &inner, shape)?;
        let shadow = compositor.cast::<ICompositor2>()?.CreateDropShadow()?;
        shadow.SetBlurRadius(blur)?;
        shadow.SetColor(black)?;
        shadow.SetMask(
            &compositor
                .CreateSurfaceBrushWithSurface(&surface.cast::<ICompositionSurface>()?)?
                .cast::<CompositionBrush>()?,
        )?;
        let caster = compositor.CreateSpriteVisual()?;
        let v = caster.cast::<IVisual>()?;
        v.SetSize(shape)?;
        v.SetOffset(Vector3 { x: m, y: m, z: 0.0 })?;
        caster
            .cast::<ISpriteVisual2>()?
            .SetShadow(&shadow.cast::<CompositionShadow>()?)?;
        group.Children()?.InsertAtTop(&caster.cast::<Visual>()?)?;
    }
    let surface = picture(compositor, &group, whole)?;
    let brush =
        compositor.CreateSurfaceBrushWithSurface(&surface.cast::<ICompositionSurface>()?)?;
    // By itself it keeps the picture's proportions, inside the nine parts too.
    brush.SetStretch(CompositionStretch::Fill)?;
    let nine = compositor.cast::<ICompositor2>()?.CreateNineGridBrush()?;
    nine.SetSource(&brush.cast::<CompositionBrush>()?)?;
    nine.SetLeftInset(l + m)?;
    nine.SetTopInset(t + m)?;
    nine.SetRightInset(r + m)?;
    nine.SetBottomInset(b + m)?;
    Ok((nine.cast()?, surface))
}

fn picture(
    compositor: &Compositor,
    of: &ContainerVisual,
    size: Vector2,
) -> windows_core::Result<CompositionVisualSurface> {
    let surface = compositor
        .cast::<ICompositorWithVisualSurface>()?
        .CreateVisualSurface()?;
    surface.SetSourceVisual(&of.cast::<Visual>()?)?;
    surface.SetSourceSize(size)?;
    Ok(surface)
}

/// Shadows by shared brushes, for the hosts `0..n`; what has to live on.
fn cast_shared(
    root: &FrameworkElement,
    way: &str,
    n: usize,
    blur: f32,
    size: Vector2,
) -> windows_core::Result<(Vec<SpriteVisual>, CompositionVisualSurface)> {
    let first: UIElement = named(root, "host0")?;
    let compositor = ElementCompositionPreview::GetElementVisual(&first)?
        .cast::<ICompositionObject>()?
        .Compositor()?;
    let mask = way == "a shared mask";
    let (brush, surface) = shared(&compositor, mask, blur)?;
    let mut all = Vec::new();
    for i in 0..n {
        let sprite = compositor.CreateSpriteVisual()?;
        let v = sprite.cast::<IVisual>()?;
        if mask {
            v.SetSize(size)?;
            let shadow = compositor.cast::<ICompositor2>()?.CreateDropShadow()?;
            shadow.SetBlurRadius(blur)?;
            shadow.SetColor(Color {
                a: 255,
                r: 0,
                g: 0,
                b: 0,
            })?;
            shadow.SetMask(&brush)?;
            sprite
                .cast::<ISpriteVisual2>()?
                .SetShadow(&shadow.cast::<CompositionShadow>()?)?;
        } else {
            let m = reach(blur);
            v.SetSize(Vector2 {
                x: size.x + 2.0 * m,
                y: size.y + 2.0 * m,
            })?;
            v.SetOffset(Vector3 {
                x: -m,
                y: -m,
                z: 0.0,
            })?;
            sprite.SetBrush(&brush)?;
        }
        let host: UIElement = named(root, &format!("host{i}"))?;
        ElementCompositionPreview::SetElementChildVisual(&host, &sprite.cast::<Visual>()?)?;
        all.push(sprite);
    }
    Ok((all, surface))
}

/// `<scale>`: shadows by a shared brush against those with a mask each, pixel
/// by pixel, for two sizes and two blurs.
pub fn sharing(args: &[String]) -> Outcome {
    let view = View::new(args[0].parse()?)?;
    let [x, y, _, _] = BOX;
    let s = view.scale;
    for (w, h) in [(160.0, 100.0), (220.0, 140.0)] {
        for blur in [8.0f32, 24.0] {
            let size = Vector2 {
                x: w as f32,
                y: h as f32,
            };
            // No box: the whole of the shadow is to be seen.
            let xaml = format!(
                "<Canvas @ Background='White'><Canvas x:Name='host0' Canvas.Left='{x}' Canvas.Top='{y}'/><Border x:Name='box0'/></Canvas>"
            );
            let root = view.put(&xaml)?;
            let own = Cast::new(&root, "a shape of our own", "0", blur)?;
            let before = own.sprite.cast::<IVisual>()?;
            before.SetSize(size)?;
            // Its own mask at the new size: shape, clip and surface.
            let compositor =
                ElementCompositionPreview::GetElementVisual(&named::<UIElement>(&root, "host0")?)?
                    .cast::<ICompositionObject>()?
                    .Compositor()?;
            let fill = compositor.CreateSpriteVisual()?;
            fill.cast::<IVisual>()?.SetSize(size)?;
            fill.SetBrush(
                &compositor
                    .CreateColorBrushWithColor(Color {
                        a: 255,
                        r: 0,
                        g: 0,
                        b: 0,
                    })?
                    .cast::<CompositionBrush>()?,
            )?;
            fill.cast::<IVisual>()?
                .SetClip(&rounded(&compositor, size)?)?;
            let group = compositor.CreateContainerVisual()?;
            group.Children()?.InsertAtTop(&fill.cast::<Visual>()?)?;
            if let Some(surface) = &own.surface {
                surface.SetSourceVisual(&group.cast::<Visual>()?)?;
                surface.SetSourceSize(size)?;
            }
            wait(250);
            let want = view.shot()?;
            for way in ["a shared mask", "a shared picture"] {
                beat(way);
                let root = view.put(&xaml)?;
                let _kept = match cast_shared(&root, way, 1, blur, size) {
                    Ok(kept) => kept,
                    Err(e) => {
                        result(way, format!("{w}x{h}, blur {blur}: refused, {e:?}"));
                        continue;
                    }
                };
                wait(250);
                let got = view.shot()?;
                let (mut worst, mut at, mut off, mut dark) = (0.0f64, (0, 0), 0, 0);
                for py in 0..(300.0 * s).min(f64::from(want.h)) as i32 {
                    for px in 0..(340.0 * s).min(f64::from(want.w)) as i32 {
                        let (a, b) = (want.at(px, py)[1], got.at(px, py)[1]);
                        dark += i32::from(a < 250.0);
                        off += i32::from((a - b).abs() > 6.0);
                        if (a - b).abs() > worst {
                            worst = (a - b).abs();
                            at = (px, py);
                        }
                    }
                }
                result(
                    way,
                    format!(
                        "{w}x{h}, blur {blur}: worst {worst:.0} of 255 at {:.1},{:.1} in the box, {off} pixels off by more than 6 of {dark} in the shadow",
                        f64::from(at.0) / s - x,
                        f64::from(at.1) / s - y
                    ),
                );
                desk::capture_screen(&format!(
                    "sharing-{}-{w}-{blur}-{}.bmp",
                    args[0],
                    way.replace(' ', "")
                ))?;
            }
        }
    }
    Ok(())
}

/// `<structure> <n>`: what a surface costs by the elements it has, and the
/// shared shadows on top.
pub fn structure(args: &[String]) -> Outcome {
    let view = View::new(1.0)?;
    let what = args[0].as_str();
    let n = args[1].parse::<usize>()?;
    let [_, _, w, h] = BOX;
    let mut inside = String::new();
    for i in 0..n {
        let size = format!(
            "Canvas.Left='{}' Canvas.Top='{}' Width='{w}' Height='{h}'",
            (i % 40) * 10,
            (i / 40) * 10
        );
        let fill = "Background='White'";
        let radius = format!("CornerRadius='{}'", radii_text());
        let line = "BorderBrush='Gray' BorderThickness='1'";
        inside += &match what {
            "canvas" => format!("<Canvas {size} {fill}/>"),
            "square" => format!("<Border {size} {fill}><Canvas/></Border>"),
            "square outlined" => format!("<Border {size} {fill} {line}><Canvas/></Border>"),
            "one radius" => format!("<Border {size} {fill} CornerRadius='8'><Canvas/></Border>"),
            "one radius, empty" => format!("<Border {size} {fill} CornerRadius='8'/>"),
            "one radius, no fill" => format!("<Border {size} CornerRadius='8'><Canvas/></Border>"),
            "border" => format!("<Border {size} {fill} {radius}><Canvas/></Border>"),
            "outlined" => format!(
                "<Canvas {size}><Border Width='{w}' Height='{h}' {fill} {radius} {line}/><Border Canvas.Left='1' Canvas.Top='1' Width='{}' Height='{}' {radius}><Canvas/></Border></Canvas>",
                w - 2.0,
                h - 2.0
            ),
            _ => format!(
                "<Canvas {size}><Canvas x:Name='host{i}'/><Border x:Name='box{i}' Width='{w}' Height='{h}' {fill} {radius}><Canvas/></Border></Canvas>"
            ),
        };
    }
    let before = desk::private_mb();
    let begun = Instant::now();
    let root = load(&format!("<Canvas @ Background='White'>{inside}</Canvas>"))?;
    view.stage.island.set_content(&root.cast()?)?;
    root.cast::<IUIElement>()?.UpdateLayout()?;
    let size = Vector2 {
        x: w as f32,
        y: h as f32,
    };
    let mut casts = Vec::new();
    let mut kept = None;
    match what {
        "a shared mask" | "a shared picture" => {
            kept = Some(cast_shared(&root, what, n, 24.0, size)?);
        }
        "a rectangle's shadow" | "a shape of our own" => {
            for i in 0..n {
                casts.push(Cast::new(&root, what, &i.to_string(), 24.0)?);
            }
        }
        _ => {}
    }
    let made = begun.elapsed().as_millis();
    wait(2000);
    result(
        &format!("structure | {what}"),
        format!(
            "{n}: {made} ms, {} MB more",
            desk::private_mb() as i64 - before as i64
        ),
    );
    drop((casts, kept));
    Ok(())
}

/// `<structure> <n> <w> <h> <scale>`: cards with a line of text in them.
pub fn cards(args: &[String]) -> Outcome {
    let what = args[0].as_str();
    let n = args[1].parse::<usize>()?;
    let (w, h) = (args[2].parse::<f64>()?, args[3].parse::<f64>()?);
    let view = View::new(args[4].parse()?)?;
    let inner = "<TextBlock Canvas.Left='12' Canvas.Top='10' Text='A card'/>";
    let fill = "Background='White'";
    let line = "BorderBrush='Gray' BorderThickness='1'";
    let draws = |r: &str, extra: &str| {
        format!("<Border Width='{w}' Height='{h}' {fill} CornerRadius='{r}' {extra}/>")
    };
    let cuts = |r: &str| {
        format!(
            "<Border Canvas.Left='1' Canvas.Top='1' Width='{}' Height='{}' CornerRadius='{r}'><Canvas>{inner}</Canvas></Border>",
            w - 2.0,
            h - 2.0
        )
    };
    let mut inside = String::new();
    for i in 0..n {
        let content = match what {
            "square" => format!("<Border Width='{w}' Height='{h}' {fill} {line}><Canvas>{inner}</Canvas></Border>"),
            "one element" => format!("<Border Width='{w}' Height='{h}' {fill} {line} CornerRadius='8'><Canvas>{inner}</Canvas></Border>"),
            "drawn and cut" => format!("{}{}", draws("8", line), cuts("7")),
            "four radii, drawn and cut" => format!("{}{}", draws("8,4,12,2", line), cuts("7,3,11,1")),
            "drawn, not cut" => format!("{}<Canvas>{inner}</Canvas>", draws("8", line)),
            "no fill, cut" => cuts("7"),
            _ => inner.to_string(),
        };
        inside += &format!(
            "<Canvas Canvas.Left='{}' Canvas.Top='{}' Width='{w}' Height='{h}'>{content}</Canvas>",
            (i % 6) * 20,
            (i / 6) * 20
        );
    }
    let before = desk::private_mb();
    let root = load(&format!("<Canvas @ Background='#EEEEEE'>{inside}</Canvas>"))?;
    view.stage.island.set_content(&root.cast()?)?;
    root.cast::<IUIElement>()?.UpdateLayout()?;
    wait(1500);
    result(
        &format!("cards | {what}"),
        format!(
            "{n} of {w}x{h} at {}: {} MB more",
            args[4],
            desk::private_mb() as i64 - before as i64
        ),
    );
    Ok(())
}

/// A live picture of `source`, 10 larger on every side, shown in `host` at
/// `opacity`.
fn live(
    source: &UIElement,
    host: &UIElement,
    (w, h): (f32, f32),
    opacity: f32,
) -> windows_core::Result<CompositionVisualSurface> {
    let source = ElementCompositionPreview::GetElementVisual(source)?;
    let compositor = source.cast::<ICompositionObject>()?.Compositor()?;
    let size = Vector2 {
        x: w + 20.0,
        y: h + 20.0,
    };
    let picture = compositor
        .cast::<ICompositorWithVisualSurface>()?
        .CreateVisualSurface()?;
    picture.SetSourceVisual(&source)?;
    picture.SetSourceOffset(Vector2 { x: -10.0, y: -10.0 })?;
    picture.SetSourceSize(size)?;
    let brush =
        compositor.CreateSurfaceBrushWithSurface(&picture.cast::<ICompositionSurface>()?)?;
    let sprite = compositor.CreateSpriteVisual()?;
    sprite.SetBrush(&brush.cast::<CompositionBrush>()?)?;
    let visual = sprite.cast::<IVisual>()?;
    visual.SetSize(size)?;
    visual.SetOffset(Vector3 {
        x: -10.0,
        y: -10.0,
        z: 0.0,
    })?;
    visual.SetOpacity(opacity)?;
    ElementCompositionPreview::SetElementChildVisual(host, &sprite.cast::<Visual>()?)?;
    Ok(picture)
}

/// Which opacity fades an element with what is in it as one: a child hides
/// what it covers before it lets the ground through. Each box is red with a
/// blue child on its left half, a green one outside of it and a text.
pub fn group(_: &[String]) -> Outcome {
    const WAYS: [(&str, &str, &str); 8] = [
        ("Opacity", "Opacity='.5'", ""),
        (
            "Opacity and a cache",
            "Opacity='.5' CacheMode='BitmapCache'",
            "",
        ),
        (
            "Opacity and a mode",
            "Opacity='.5' CompositeMode='SourceOver'",
            "",
        ),
        (
            "Opacity round a mode",
            "Opacity='.5'",
            "CompositeMode='SourceOver'",
        ),
        ("a picture of the hidden one itself", "", ""),
        ("a picture, hidden by the visual", "", ""),
        ("a whole picture", "", ""),
        ("no picture", "", ""),
    ];
    // In two columns, all of it in the capture at 150 % too.
    let place = |i: usize| (20 + 190 * (i / 4), 20 + 60 * (i % 4));
    for scale in [1.0, 1.5] {
        let view = View::new(scale)?;
        let one = |name: &str, (x, y): (usize, usize), outer: &str, inner: &str| {
            format!(
                "<Canvas x:Name='b{name}' Canvas.Left='{x}' Canvas.Top='{y}' Width='100' \
                 Height='40' {outer}><Canvas x:Name='in{name}' Background='#DC0000' \
                 Width='100' Height='40' {inner}><Canvas Background='#0000DC' Width='50' \
                 Height='40'/><Canvas Canvas.Left='110' Background='#00A000' Width='40' \
                 Height='40'/><TextBlock Canvas.Left='55' Foreground='White' Text='Text'/>\
                 <Button x:Name='press{name}' Canvas.Left='112' Canvas.Top='4' Width='30' \
                 Height='20' MinWidth='0' MinHeight='0'/></Canvas></Canvas>\
                 <Canvas x:Name='host{name}' Canvas.Left='{x}' Canvas.Top='{y}'/>"
            )
        };
        let boxes: String = (WAYS.iter().enumerate())
            .map(|(i, (_, outer, inner))| one(&i.to_string(), place(i), outer, inner))
            .collect();
        // A picture in a picture.
        let nested = format!(
            "<Canvas x:Name='bn' Canvas.Left='20' Canvas.Top='260'><Canvas x:Name='inn'>{}\
             </Canvas></Canvas><Canvas x:Name='hostn' Canvas.Left='20' Canvas.Top='260'/>",
            one("m", (0, 0), "", "")
        );
        let root = view.put(&format!(
            "<Canvas @ Background='White'>{boxes}{nested}</Canvas>"
        ))?;
        let get = |name: &str| named::<UIElement>(&root, name);
        let mut kept = Vec::new();
        for (n, opacity) in [("4", 0.5), ("5", 0.5), ("6", 1.0), ("m", 0.5), ("n", 0.5)] {
            ElementCompositionPreview::GetElementVisual(&get(&format!("b{n}"))?)?
                .SetOpacity(0.0)?;
            // The picture of the box round it, which hides itself.
            let of = if n == "4" { "b" } else { "in" };
            kept.push(live(
                &get(&format!("{of}{n}"))?,
                &get(&format!("host{n}"))?,
                (150.0, 40.0),
                opacity,
            )?);
        }
        let hit = Rc::new(RefCell::new(Vec::new()));
        let mut keep = Vec::new();
        for n in ["4", "5", "m"] {
            for (part, what) in [("in", "box"), ("press", "button")] {
                let hit = hit.clone();
                let one = get(&format!("{part}{n}"))?;
                keep.push(one.cast::<IUIElement>()?.PointerEntered(handler!(
                    move |_args: PointerRoutedEventArgs| hit.borrow_mut().push(what)
                ))?);
            }
        }
        wait(500);
        let shot = view.shot()?;
        let pixels = |(x, y): (usize, usize)| {
            move |dx: f64, dy: f64| {
                let of = |v: usize, d: f64| ((v as f64 + d) * scale) as i32;
                (of(x, dx), of(y, dy))
            }
        };
        let colours = |name: &str, at: (usize, usize)| {
            let at = pixels(at);
            let [blue, red, green] = [20.0, 80.0, 130.0].map(|dx| {
                let (x, y) = at(dx, 32.0);
                shot.at(x, y)
            });
            result(
                &format!("{name}, at {scale}"),
                format!("blue {blue:?} red {red:?} green outside {green:?}"),
            );
        };
        for (i, (name, ..)) in WAYS.iter().enumerate() {
            colours(name, place(i));
        }
        colours("a picture in a picture", (20, 260));
        // The text in the picture against the text itself.
        let (a, b) = (pixels(place(6))(0.0, 0.0), pixels(place(7))(0.0, 0.0));
        let (w, h) = ((150.0 * scale) as i32, (40.0 * scale) as i32);
        let mut worst = 0.0f64;
        let mut off = 0;
        for y in 0..h {
            for x in 0..w {
                let (p, q) = (shot.at(a.0 + x, a.1 + y), shot.at(b.0 + x, b.1 + y));
                let by = (0..3).map(|i| (p[i] - q[i]).abs()).fold(0.0, f64::max);
                worst = worst.max(by);
                off += i32::from(by > 8.0);
            }
        }
        result(
            &format!("the picture against the real one, at {scale}"),
            format!("{off} of {} pixels differ, at most by {worst}", w * h),
        );
        let _ = desk::capture_screen(&format!("group-{scale}.bmp"));
        for (n, (x, y)) in [("4", place(4)), ("5", place(5)), ("m", (20, 260))] {
            hit.borrow_mut().clear();
            for dx in [80.0, 126.0] {
                desk::move_to(view.point(x as f64 + dx, y as f64 + 14.0));
                wait(150);
            }
            result(
                &format!("the pointer on {n}, at {scale}"),
                format!("{:?}", hit.borrow()),
            );
        }
    }
    // What they cost: 30 of 360 x 80 with a line of text.
    for fades in [false, true] {
        let view = View::new(1.0)?;
        view.put("<Canvas @ Background='White'/>")?;
        let before = desk::private_mb();
        let cards: String = (0..30)
            .map(|i| {
                format!(
                    "<Canvas x:Name='b{i}' Canvas.Top='{0}'><Canvas x:Name='in{i}' Width='360' \
                     Height='80' Background='#DDDDDD'><TextBlock Text='Card {i}'/></Canvas>\
                     </Canvas><Canvas x:Name='host{i}' Canvas.Top='{0}'/>",
                    i * 14
                )
            })
            .collect();
        let root = view.put(&format!("<Canvas @ Background='White'>{cards}</Canvas>"))?;
        let mut kept = Vec::new();
        if fades {
            for i in 0..30 {
                let get = |name: &str| named::<UIElement>(&root, &format!("{name}{i}"));
                ElementCompositionPreview::GetElementVisual(&get("b")?)?.SetOpacity(0.0)?;
                kept.push(live(&get("in")?, &get("host")?, (360.0, 80.0), 0.5)?);
            }
        }
        wait(1500);
        result(
            &format!("30 cards, fading {fades}"),
            format!("{} MB more", desk::private_mb() as i64 - before as i64),
        );
    }
    Ok(())
}
