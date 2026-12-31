//! The measuring sheet: what each control of the preview takes, where its
//! text and its parts are, what its focus ring needs, and its colours.
//! `sizes <scale> <default|compact> <Light|Dark>` and `colours <theme>`.

use aluminium_winui::bindings::*;
use windows::Win32::System::WinRT::IBufferByteAccess;
use windows::Win32::UI::WindowsAndMessaging::{SetCursorPos, SM_CXSCREEN};
use windows_core::Interface;

use super::desk;
use super::probe::{beat, load, named, tree_stage, wait};
use super::stage::*;
use super::surface::other_core;

const AT: f64 = 40.0;

/// Name, XAML with `#` for the place and the name, and whether to look for
/// its focus ring.
const CONTROLS: &[(&str, &str, bool)] = &[
    ("Label 14", "<TextBlock # Text='Sample'/>", false),
    ("Label 20", "<TextBlock # Text='Sample' FontSize='20'/>", false),
    ("Button", "<Button # Content='Sample'/>", true),
    ("Button 20", "<Button # Content='Sample' FontSize='20'/>", false),
    ("HyperlinkButton", "<HyperlinkButton # Content='Sample'/>", true),
    ("CheckBox", "<CheckBox # Content='Sample'/>", true),
    ("CheckBox, MinWidth 0", "<CheckBox # Content='Sample' MinWidth='0'/>", false),
    ("CheckBox 20, MinWidth 0", "<CheckBox # Content='Sample' MinWidth='0' FontSize='20'/>", false),
    ("CheckBox, no text, MinWidth 0", "<CheckBox # MinWidth='0'/>", true),
    ("ToggleSwitch", "<ToggleSwitch #/>", true),
    ("ToggleSwitch, empty content", "<ToggleSwitch # OnContent='' OffContent=''/>", false),
    (
        "ToggleSwitch, empty content, MinWidth 0",
        "<ToggleSwitch # OnContent='' OffContent='' MinWidth='0'/>",
        true,
    ),
    (
        "ToggleSwitch, empty content, MinWidth 0, on",
        "<ToggleSwitch # OnContent='' OffContent='' MinWidth='0' IsOn='True'/>",
        false,
    ),
    ("RadioButton", "<RadioButton # Content='Sample'/>", true),
    ("RadioButton, MinWidth 0", "<RadioButton # Content='Sample' MinWidth='0'/>", false),
    (
        "RadioButtons of 3",
        "<RadioButtons # SelectedIndex='0'><x:String>Sample</x:String><x:String>Two</x:String><x:String>Three</x:String></RadioButtons>",
        false,
    ),
    (
        "RadioButtons of 3, no margin under the header",
        "<RadioButtons # SelectedIndex='0'><RadioButtons.Resources><Thickness x:Key='RadioButtonsTopHeaderMargin'>0</Thickness></RadioButtons.Resources><x:String>Sample</x:String><x:String>Two</x:String><x:String>Three</x:String></RadioButtons>",
        false,
    ),
    (
        "RadioButtons of 3, no margin and rows close",
        "<RadioButtons # SelectedIndex='0'><RadioButtons.Resources><Thickness x:Key='RadioButtonsTopHeaderMargin'>0</Thickness><x:Double x:Key='RadioButtonsRowSpacing'>0</x:Double></RadioButtons.Resources><x:String>Sample</x:String><x:String>Two</x:String><x:String>Three</x:String></RadioButtons>",
        false,
    ),
    ("Slider at 0", "<Slider # Width='200'/>", true),
    ("Slider at 100", "<Slider # Width='200' Value='100'/>", false),
    ("Slider, no width", "<Slider #/>", false),
    ("ProgressBar", "<ProgressBar # Width='200' Value='50'/>", false),
    ("ProgressBar, no width", "<ProgressBar # Value='50'/>", false),
    ("ProgressBar, indeterminate", "<ProgressBar # Width='200' IsIndeterminate='True'/>", false),
    (
        "ComboBox",
        "<ComboBox # SelectedIndex='0'><x:String>Sample</x:String><x:String>A much longer choice</x:String></ComboBox>",
        true,
    ),
    (
        "ComboBox 20",
        "<ComboBox # SelectedIndex='0' FontSize='20'><x:String>Sample</x:String></ComboBox>",
        false,
    ),
    ("ComboBox, nothing chosen", "<ComboBox #><x:String>Sample</x:String></ComboBox>", false),
    ("NumberBox", "<NumberBox # Value='100'/>", false),
    (
        "NumberBox, inline buttons",
        "<NumberBox # Value='100' SpinButtonPlacementMode='Inline'/>",
        false,
    ),
    (
        "NumberBox, compact buttons",
        "<NumberBox # Value='100' SpinButtonPlacementMode='Compact'/>",
        false,
    ),
    ("TextBox", "<TextBox # Text='Sample'/>", false),
    ("TextBox 20", "<TextBox # Text='Sample' FontSize='20'/>", false),
    ("PasswordBox", "<PasswordBox # Password='Sample'/>", false),
];

fn page(density: &str, theme: &str, inside: &str) -> String {
    let resources = if density == "compact" {
        "<Canvas.Resources><ResourceDictionary Source='ms-appx:///Microsoft.UI.Xaml/DensityStyles/Compact.xaml'/></Canvas.Resources>"
    } else {
        ""
    };
    let back = if theme == "Dark" {
        "#202020"
    } else {
        "#F3F3F3"
    };
    format!("<Canvas @ RequestedTheme='{theme}' Background='{back}'>{resources}{inside}</Canvas>")
}

fn colour(brush: windows_core::Result<Brush>) -> Option<String> {
    let brush = brush.ok()?;
    Some(match brush.cast::<SolidColorBrush>() {
        Ok(solid) => {
            let c = solid.Color().ok()?;
            format!("#{:02X}{:02X}{:02X}{:02X}", c.a, c.r, c.g, c.b)
        }
        Err(_) => "gradient".into(),
    })
}

struct Part {
    name: String,
    text: Option<String>,
    rect: [f64; 4],
    look: String,
}

/// Everything in the control's template that shows, with its place in the
/// control.
fn parts(control: &FrameworkElement) -> windows_core::Result<Vec<Part>> {
    fn go(
        of: &DependencyObject,
        control: &UIElement,
        path: &str,
        out: &mut Vec<Part>,
    ) -> windows_core::Result<()> {
        for i in 0..VisualTreeHelper::GetChildrenCount(of)? {
            let child = VisualTreeHelper::GetChild(of, i)?;
            let mut below = path.to_string();
            if let Ok(e) = child.cast::<FrameworkElement>() {
                if e.cast::<IUIElement>()?.Visibility()? == Visibility::Collapsed {
                    continue;
                }
                let name = e.Name()?.to_string();
                if !name.is_empty() {
                    below = name.clone();
                }
                let at = e
                    .cast::<UIElement>()?
                    .TransformToVisual(control)?
                    .TransformPoint(Point { x: 0.0, y: 0.0 })?;
                let mut look = Vec::new();
                if let Ok(b) = child.cast::<Border>() {
                    look.extend(colour(b.Background()).map(|c| format!("back {c}")));
                    look.extend(colour(b.BorderBrush()).map(|c| format!("border {c}")));
                    let t = b.BorderThickness()?;
                    let r = b.CornerRadius()?;
                    look.push(format!("line {} radius {}", t.left, r.top_left));
                }
                if let Ok(s) = child.cast::<Shape>() {
                    look.extend(colour(s.Fill()).map(|c| format!("fill {c}")));
                    look.extend(colour(s.Stroke()).map(|c| format!("stroke {c}")));
                }
                if let Ok(p) = child.cast::<Panel>() {
                    look.extend(colour(p.Background()).map(|c| format!("back {c}")));
                }
                let mut text = None;
                if let Ok(t) = child.cast::<TextBlock>() {
                    look.extend(colour(t.Foreground()).map(|c| format!("text {c}")));
                    text = Some(t.Text()?.to_string());
                }
                let clear = e.cast::<IUIElement>()?.Opacity()?;
                if clear != 1.0 {
                    look.push(format!("opacity {clear:.2}"));
                }
                out.push(Part {
                    name: if name.is_empty() {
                        format!("({path})")
                    } else {
                        name
                    },
                    text,
                    rect: [
                        f64::from(at.x),
                        f64::from(at.y),
                        e.ActualWidth()?,
                        e.ActualHeight()?,
                    ],
                    look: look.join(", "),
                });
            }
            go(&child, control, &below, out)?;
        }
        Ok(())
    }
    let mut out = Vec::new();
    go(&control.cast()?, &control.cast()?, "", &mut out)?;
    Ok(out)
}

fn away() {
    // SAFETY: pointer input on a test machine.
    unsafe {
        let _ = SetCursorPos(1000, 740);
    }
    let _ = SM_CXSCREEN;
}

type Pixels = (i32, i32, Vec<u8>);

fn shot(stage: &Stage) -> Result<Pixels, Box<dyn std::error::Error>> {
    let (w, h) = (610, 430);
    let data = desk::read_screen(desk::to_screen(stage.hwnd, 0, 0), w, h)?;
    Ok((w, h, data))
}

/// Left, top, right, bottom of what differs, in units and relative to the
/// control's edges (positive: outside), and how many pixels.
fn differs(a: &Pixels, b: &Pixels, scale: f64, w: f64, h: f64) -> Option<([f64; 4], usize)> {
    let (mut l, mut t, mut r, mut d, mut n) = (i32::MAX, i32::MAX, 0, 0, 0);
    for y in 0..a.1 {
        for x in 0..a.0 {
            let i = ((y * a.0 + x) * 4) as usize;
            if (0..3).any(|k| a.2[i + k].abs_diff(b.2[i + k]) > 4) {
                (l, t, r, d) = (l.min(x), t.min(y), r.max(x + 1), d.max(y + 1));
                n += 1;
            }
        }
    }
    let u = |v: i32| f64::from(v) / scale;
    (n > 0).then(|| ([AT - u(l), AT - u(t), u(r) - AT - w, u(d) - AT - h], n))
}

pub fn sizes(args: &[String]) -> Outcome {
    let (scale, density, theme) = (args[0].parse::<f64>()?, args[1].as_str(), args[2].as_str());
    let (stage, _) = tree_stage("<Canvas @/>")?;
    stage
        .island
        .bridge()?
        .cast::<IContentSiteBridge>()?
        .SetOverrideScale(scale as f32)?;
    stage.show();
    for (name, xaml, ring) in CONTROLS {
        beat(name);
        away();
        let place = format!("x:Name='it' Canvas.Left='{AT}' Canvas.Top='{AT}'");
        let first = "<Button x:Name='other' Canvas.Left='400' Canvas.Top='5' Width='20' Height='20' Opacity='0'/>";
        let root = load(&page(
            density,
            theme,
            &format!("{first}{}", xaml.replace('#', &place)),
        ))?;
        stage.island.set_content(&root.cast()?)?;
        wait(120);
        let it: FrameworkElement = named(&root, "it")?;
        let element = it.cast::<IUIElement>()?;
        element.UpdateLayout()?;
        let (w, h) = (it.ActualWidth()?, it.ActualHeight()?);
        let wanted = element.DesiredSize()?;
        let all = parts(&it)?;
        let text = all.iter().find(|p| p.text.as_deref() == Some("Sample"));
        let words = text.map(|p| {
            format!(
                "text at {:.2},{:.2} size {:.2}x{:.2}, chrome {:.2}x{:.2}",
                p.rect[0],
                p.rect[1],
                p.rect[2],
                p.rect[3],
                w - p.rect[2],
                h - p.rect[3]
            )
        });
        result(
            &format!("size | {name}"),
            format!(
                "{w:.2}x{h:.2} | wants {:.2}x{:.2} | least {}x{} | {}",
                wanted.width,
                wanted.height,
                it.MinWidth()?,
                it.MinHeight()?,
                words.unwrap_or_default()
            ),
        );
        for p in &all {
            println!(
                "PART {name} | {} | {:.2},{:.2} {:.2}x{:.2} | {}{}",
                p.name,
                p.rect[0],
                p.rect[1],
                p.rect[2],
                p.rect[3],
                p.look,
                p.text
                    .as_ref()
                    .map(|t| format!(" text {t:?}"))
                    .unwrap_or_default()
            );
        }
        if *ring {
            named::<IUIElement>(&root, "other")?.Focus(FocusState::Programmatic)?;
            wait(250);
            let before = shot(&stage)?;
            element.Focus(FocusState::Keyboard)?;
            wait(350);
            let after = shot(&stage)?;
            let m = it.FocusVisualMargin()?;
            let (p, s) = (
                it.FocusVisualPrimaryThickness()?,
                it.FocusVisualSecondaryThickness()?,
            );
            result(
                &format!("ring | {name}"),
                format!(
                    "{:?} | margin {},{},{},{} | bands {} and {} | system's {}",
                    differs(&before, &after, scale, w, h),
                    m.left,
                    m.top,
                    m.right,
                    m.bottom,
                    p.left,
                    s.left,
                    element.UseSystemFocusVisuals()?
                ),
            );
            // The bands on the middle row, from outside to the edge.
            let y = ((AT + h / 2.0) * scale) as i32;
            let row: Vec<String> = (((AT - 8.0) * scale) as i32..((AT + 3.0) * scale) as i32)
                .map(|x| {
                    let i = ((y * after.0 + x) * 4) as usize;
                    format!(
                        "{:02x}{:02x}{:02x}",
                        after.2[i + 2],
                        after.2[i + 1],
                        after.2[i]
                    )
                })
                .collect();
            println!("ROW {name} | from 8 outside to 3 inside: {}", row.join(" "));
            let file = name.replace([' ', ','], "");
            desk::capture_screen(&format!("ring-{scale}-{density}-{theme}-{file}.bmp"))?;
        }
    }
    scroll(&stage, scale, density, theme)?;
    list(&stage, density, theme)
}

/// The scroll bar's thumb: at rest and with the pointer over it.
fn scroll(stage: &Stage, scale: f64, density: &str, theme: &str) -> Outcome {
    beat("a scroll view");
    let root = load(&page(
        density,
        theme,
        &format!("<ScrollViewer x:Name='it' Canvas.Left='{AT}' Canvas.Top='{AT}' Width='200' Height='200'><Canvas Height='800' Background='#804080'/></ScrollViewer>"),
    ))?;
    stage.island.set_content(&root.cast()?)?;
    away();
    wait(2500);
    let it: FrameworkElement = named(&root, "it")?;
    let plain = shot(stage)?;
    for (what, x) in [
        ("the pointer in the view", 100.0),
        ("the pointer on the bar", 194.0),
    ] {
        for step in 0..4 {
            desk::click(desk::to_screen(
                stage.hwnd,
                ((AT + x + f64::from(step) * 0.7) * scale) as i32,
                ((AT + 150.0) * scale) as i32,
            ));
            wait(60);
        }
        wait(1200);
        let now = shot(stage)?;
        // Inside the view: how far in from its trailing edge.
        let row = ((AT + 30.0) * scale) as i32;
        let columns: Vec<i32> = ((AT * scale) as i32..((AT + 200.0) * scale) as i32)
            .filter(|x| {
                let i = ((row * plain.0 + x) * 4) as usize;
                (0..3).any(|k| plain.2[i + k].abs_diff(now.2[i + k]) > 4)
            })
            .collect();
        let edge = (AT + 200.0) * scale;
        result(
            &format!("scroll | {what}"),
            format!(
                "drawn from {:?} to {:?} in from the edge",
                columns.first().map(|x| (edge - f64::from(*x)) / scale),
                columns.last().map(|x| (edge - f64::from(*x + 1)) / scale)
            ),
        );
        for p in parts(&it)? {
            if p.name.contains("Vertical") && p.rect[2] < 60.0 {
                println!(
                    "PART scroll, {what} | {} | {:.2},{:.2} {:.2}x{:.2} | {}",
                    p.name, p.rect[0], p.rect[1], p.rect[2], p.rect[3], p.look
                );
            }
        }
        desk::capture_screen(&format!(
            "scroll-{scale}-{density}-{theme}-{}.bmp",
            what.replace(' ', "")
        ))?;
    }
    Ok(())
}

/// The list of a `ComboBox`: its rows and where they come up.
fn list(stage: &Stage, density: &str, theme: &str) -> Outcome {
    beat("a list");
    let root = load(&page(
        density,
        theme,
        &format!("<ComboBox x:Name='it' Canvas.Left='{AT}' Canvas.Top='100' SelectedIndex='1'><x:String>Sample</x:String><x:String>Two</x:String><x:String>A much longer choice</x:String></ComboBox>"),
    ))?;
    stage.island.set_content(&root.cast()?)?;
    away();
    wait(200);
    let it: ComboBox = named(&root, "it")?;
    let closed = it.cast::<IFrameworkElement>()?.ActualWidth()?;
    it.SetIsDropDownOpen(true)?;
    wait(700);
    let open = it.cast::<IFrameworkElement>()?.ActualWidth()?;
    result(
        "list | width closed and open",
        format!("{closed:.2} {open:.2}"),
    );
    for i in 0..3 {
        let row = it.cast::<IItemContainerMapping>()?.ContainerFromIndex(i)?;
        let row: FrameworkElement = row.cast()?;
        let at = row
            .cast::<UIElement>()?
            .TransformToVisual(&it.cast::<UIElement>()?)?
            .TransformPoint(Point { x: 0.0, y: 0.0 })?;
        result(
            &format!("list | row {i}"),
            format!(
                "{:.2},{:.2} from the control, {:.2}x{:.2}",
                at.x,
                at.y,
                row.ActualWidth()?,
                row.ActualHeight()?
            ),
        );
    }
    desk::capture_screen(&format!("list-{density}-{theme}.bmp"))?;
    it.SetIsDropDownOpen(false)?;
    wait(300);
    Ok(())
}

/// `<Light|Dark>`: the colours of each control's parts in each state.
pub fn colours(args: &[String]) -> Outcome {
    let theme = args[0].as_str();
    let (stage, _) = tree_stage("<Canvas @/>")?;
    stage.show();
    away();
    let plain = ["Normal", "PointerOver", "Pressed", "Disabled"];
    let sets: &[(&str, &str, Vec<String>)] = &[
        (
            "Button",
            "<Button # Content='Sample'/>",
            plain.map(String::from).to_vec(),
        ),
        (
            "AccentButton",
            "<Button # Content='Sample' Style='{StaticResource AccentButtonStyle}'/>",
            plain.map(String::from).to_vec(),
        ),
        (
            "CheckBox",
            "<CheckBox # Content='Sample'/>",
            ["Unchecked", "Checked", "Indeterminate"]
                .iter()
                .flat_map(|a| plain.map(|b| format!("{a}{b}")))
                .collect(),
        ),
        (
            "ToggleSwitch off",
            "<ToggleSwitch # OnContent='' OffContent=''/>",
            plain.map(String::from).to_vec(),
        ),
        (
            "ToggleSwitch on",
            "<ToggleSwitch # OnContent='' OffContent='' IsOn='True'/>",
            plain.map(String::from).to_vec(),
        ),
        (
            "RadioButton off",
            "<RadioButton # Content='Sample'/>",
            plain.map(String::from).to_vec(),
        ),
        (
            "RadioButton on",
            "<RadioButton # Content='Sample' IsChecked='True'/>",
            plain.map(String::from).to_vec(),
        ),
        (
            "Slider",
            "<Slider # Width='200' Value='50'/>",
            plain.map(String::from).to_vec(),
        ),
        (
            "ProgressBar",
            "<ProgressBar # Width='200' Value='50'/>",
            vec!["Determinate".into()],
        ),
        (
            "ComboBox",
            "<ComboBox # SelectedIndex='0'><x:String>Sample</x:String></ComboBox>",
            plain.map(String::from).to_vec(),
        ),
    ];
    for (name, xaml, states) in sets {
        beat(name);
        let place = format!("x:Name='it' Canvas.Left='{AT}' Canvas.Top='{AT}'");
        let root = load(&page("default", theme, &xaml.replace('#', &place)))?;
        stage.island.set_content(&root.cast()?)?;
        wait(150);
        let it: FrameworkElement = named(&root, "it")?;
        // Where to look on the screen: a brush has an opacity of its own,
        // which the parts do not tell.
        let spots: &[(f64, f64)] = match *name {
            "CheckBox" => &[(3.0, 10.0)],
            "ToggleSwitch off" | "ToggleSwitch on" => &[(19.5, 13.0), (9.5, 20.0), (29.5, 20.0)],
            "RadioButton off" | "RadioButton on" => &[(2.5, 16.0), (10.0, 16.0)],
            "Slider" => &[(40.0, 16.0), (160.0, 16.0), (100.0, 16.0)],
            "ProgressBar" => &[(50.0, 1.5), (150.0, 1.5)],
            _ => &[(6.0, 6.0)],
        };
        for state in states {
            let went = VisualStateManager::GoToState(&it.cast::<Control>()?, state, false)?;
            wait(400);
            let now = shot(&stage)?;
            for (x, y) in spots {
                let i = (((AT + y) as i32 * now.0 + (AT + x) as i32) * 4) as usize;
                println!(
                    "PIXEL {name} | {state} | {x},{y} | #{:02X}{:02X}{:02X}",
                    now.2[i + 2],
                    now.2[i + 1],
                    now.2[i]
                );
            }
            for p in parts(&it)? {
                if !p.look.is_empty() {
                    println!("COLOUR {name} | {state} ({went}) | {} | {}", p.name, p.look);
                }
            }
        }
    }
    Ok(())
}

/// 40 x 20 pixels, red and blue halves, blue-green-red-alpha.
fn halves() -> Vec<u8> {
    (0..20)
        .flat_map(|_| {
            (0..40).map(|x| {
                if x < 20 {
                    [0, 0, 255, 255]
                } else {
                    [255, 0, 0, 255]
                }
            })
        })
        .flatten()
        .collect()
}

/// `<scale>`: the size an `Image` takes for a picture of 40 x 20 pixels, and
/// where the picture is in a frame, by way of loading and by `Stretch`.
pub fn images(args: &[String]) -> Outcome {
    let scale = args[0].parse::<f64>()?;
    let (stage, _) = tree_stage("<Canvas @/>")?;
    stage
        .island
        .bridge()?
        .cast::<IContentSiteBridge>()?
        .SetOverrideScale(scale as f32)?;
    stage.show();
    away();
    // A bitmap file: 14 and 40 bytes of header, rows from the bottom up.
    let bits = halves();
    let mut file = b"BM".to_vec();
    for v in [
        54 + bits.len() as u32,
        0,
        54,
        40,
        40,
        20,
        1 | 32 << 16,
        0,
        0,
        0,
        0,
        0,
        0,
    ] {
        file.extend(v.to_le_bytes());
    }
    file.extend(&bits);
    let path = std::env::temp_dir().join("kinds-halves.bmp");
    std::fs::write(&path, file)?;
    let file = format!("file:///{}", path.display()).replace('\\', "/");
    let missing = file.replace("halves", "missing");
    for (from, source) in [
        ("pixels", ""),
        ("a file", &*file),
        ("no such file", &*missing),
    ] {
        for (what, frame) in [
            ("no frame", ""),
            ("no frame, None", "Stretch='None'"),
            (
                "100x100, Uniform",
                "Width='100' Height='100' Stretch='Uniform'",
            ),
            (
                "100x100, UniformToFill",
                "Width='100' Height='100' Stretch='UniformToFill'",
            ),
            ("100x100, Fill", "Width='100' Height='100' Stretch='Fill'"),
        ] {
            let name = format!("{from}, {what}");
            beat(&name);
            let source = if source.is_empty() {
                String::new()
            } else {
                format!("Source='{source}'")
            };
            let root = load(&page(
                "default",
                "Light",
                &format!(
                    "<Image x:Name='it' Canvas.Left='{AT}' Canvas.Top='{AT}' {frame} {source}/>"
                ),
            ))?;
            stage.island.set_content(&root.cast()?)?;
            if from == "pixels" {
                let bitmap = WriteableBitmap::CreateInstanceWithDimensions(40, 20)?;
                let buffer = other_core(&bitmap.PixelBuffer()?);
                let access: IBufferByteAccess = windows::core::Interface::cast(&buffer)?;
                // SAFETY: the buffer has four bytes for each of the pixels.
                unsafe {
                    std::ptr::copy_nonoverlapping(bits.as_ptr(), access.Buffer()?, bits.len());
                }
                bitmap.Invalidate()?;
                named::<Image>(&root, "it")?.SetSource(&bitmap.cast::<ImageSource>()?)?;
            }
            wait(400);
            let it: FrameworkElement = named(&root, "it")?;
            let at = it
                .cast::<UIElement>()?
                .TransformToVisual(&root.cast::<UIElement>()?)?
                .TransformPoint(Point { x: 0.0, y: 0.0 })?;
            let now = shot(&stage)?;
            let (mut l, mut t, mut r, mut d) = (i32::MAX, i32::MAX, 0, 0);
            let mut mixed = 0;
            for y in 0..now.1 {
                for x in 0..now.0 {
                    let i = ((y * now.0 + x) * 4) as usize;
                    if now.2[i + 1] < 128 {
                        (l, t, r, d) = (l.min(x), t.min(y), r.max(x + 1), d.max(y + 1));
                        mixed += i32::from(now.2[i].abs_diff(now.2[i + 2]) < 250);
                    }
                }
            }
            let u = |v: i32| f64::from(v) / scale;
            let seen = (r > 0).then(|| {
                format!(
                    "{:.2},{:.2} {:.2}x{:.2}, {mixed} pixels mixed",
                    u(l) - AT,
                    u(t) - AT,
                    u(r - l),
                    u(d - t)
                )
            });
            result(
                &format!("image | {name}"),
                format!(
                    "{:.2}x{:.2} at {:.2},{:.2} | seen {seen:?}",
                    it.ActualWidth()?,
                    it.ActualHeight()?,
                    f64::from(at.x) - AT,
                    f64::from(at.y) - AT
                ),
            );
        }
    }
    Ok(())
}
