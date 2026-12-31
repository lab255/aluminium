//! Presentation primitives: `Shape` on a `CAShapeLayer`, and a surface's
//! shadow, opacity and per-corner radii.

use std::cell::RefCell;
use std::rc::Rc;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{
    CornerRadii, LineCap, LineJoin, PathBuilder, Rgba, Shadow, Stroke, WidgetId, WidgetKind,
    WindowId,
};
use aluminium_macos::MacosTestDriver;

use objc2::rc::Retained;
use objc2_core_foundation::CGSize;

use super::common::{driver, render_layer, SETTLE};

#[path = "../../../../../tests/native/gradients.rs"]
mod gradients;

pub const TESTS: &[(&str, fn())] = &[
    (
        "primitives::a_step_takes_the_number_that_was_typed",
        a_step_takes_the_number_that_was_typed,
    ),
    (
        "primitives::gradients_have_the_contracts_pixels",
        gradients_have_the_contracts_pixels,
    ),
    (
        "primitives::a_gradient_is_drawn_again_at_another_scale",
        a_gradient_is_drawn_again_at_another_scale,
    ),
    (
        "primitives::a_shape_draws_its_path_scaled_to_its_frame",
        a_shape_draws_its_path_scaled_to_its_frame,
    ),
    (
        "primitives::a_shape_without_a_mask_is_transparent_to_the_hit_test",
        a_shape_without_a_mask_is_transparent_to_the_hit_test,
    ),
    (
        "primitives::a_shadow_moves_clipping_to_the_content",
        a_shadow_moves_clipping_to_the_content,
    ),
    (
        "primitives::a_border_follows_unequal_corners",
        a_border_follows_unequal_corners,
    ),
    (
        "primitives::corner_radii_round_the_corners_they_name",
        corner_radii_round_the_corners_they_name,
    ),
    (
        "primitives::a_positive_shadow_offset_y_falls_downward",
        a_positive_shadow_offset_y_falls_downward,
    ),
    (
        "primitives::a_hidden_labelled_shape_is_not_an_element",
        a_hidden_labelled_shape_is_not_an_element,
    ),
    (
        "primitives::a_number_input_takes_an_empty_or_nan_range_without_panicking",
        a_number_input_takes_an_empty_or_nan_range_without_panicking,
    ),
    (
        "primitives::opacity_applies_to_the_view",
        opacity_applies_to_the_view,
    ),
];

thread_local! {
    static SHADOW: RefCell<Option<Signal<bool>>> = const { RefCell::new(None) };
}

fn only_kind(driver: &MacosTestDriver, kind: WidgetKind) -> Vec<WidgetId> {
    driver
        .widget_ids()
        .into_iter()
        .filter(|id| driver.snapshot(*id).is_some_and(|s| s.kind == kind))
        .collect()
}

/// Interpolation, straight alpha, hard edges, the colours that run on, the
/// outline over the gradient, stacked gradients, and the changes: none (the
/// fill again), other colours, another size.
fn gradients_have_the_contracts_pixels() {
    let mut driver = driver(gradients::app());
    let shot = driver.capture_window(WindowId(1)).expect("a capture");
    gradients::check(&shot, false).unwrap_or_else(|e| panic!("before:\n{e}"));
    let button = only_kind(&driver, WidgetKind::Button)[0];
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    let shot = driver.capture_window(WindowId(1)).expect("a capture");
    gradients::check(&shot, true).unwrap_or_else(|e| panic!("after:\n{e}"));
}

/// The gradient's image has the window's pixels, and is made again when the
/// window's scale changes; a shape without one has no image.
fn a_gradient_is_drawn_again_at_another_scale() {
    let driver = driver(gradients::app());
    let shapes = only_kind(&driver, WidgetKind::Shape);
    let pixels = |id: WidgetId| {
        let layer = driver.shape_layer(id).expect("a shape layer");
        // SAFETY: `contents` is a CGImage this backend set, or nil.
        let contents = unsafe { layer.contents() }?;
        let image: *const objc2_core_graphics::CGImage =
            objc2::rc::Retained::as_ptr(&contents).cast();
        // SAFETY: as above; the image is retained by `contents`.
        Some(unsafe { objc2_core_graphics::CGImage::width(Some(&*image)) })
    };
    let view = driver.view(shapes[0]).expect("view");
    let window = view.window().expect("a window");
    let scale = window.backingScaleFactor();
    assert_eq!(pixels(shapes[0]), Some((100.0 * scale) as usize));
    // The plain colour of a gradient without a line is the layer's fill.
    assert_eq!(pixels(shapes[5]), None);

    // What AppKit calls when the window moves to a screen of another scale.
    let layer = driver.shape_layer(shapes[0]).expect("a shape layer");
    // SAFETY: clearing the contents, and an NSView method with no arguments.
    unsafe {
        layer.setContents(None);
        let _: () = objc2::msg_send![&*view, viewDidChangeBackingProperties];
    }
    view.displayIfNeeded();
    assert_eq!(pixels(shapes[0]), Some((100.0 * scale) as usize));
}

/// A triangle in a 10 × 10 view box, drawn 100 × 50: the layer's path is
/// scaled per axis, the stroke keeps its width in points, and fill rule,
/// cap and join reach the layer.
fn a_shape_draws_its_path_scaled_to_its_frame() {
    let driver = driver(App::new().window(Window::new("Shape", || {
        Column::new()
            .padding(10.0)
            .child(
                Shape::new(
                    PathBuilder::new(10.0, 10.0)
                        .move_to(0.0, 0.0)
                        .line_to(10.0, 0.0)
                        .line_to(5.0, 10.0)
                        .close()
                        .build()
                        .fill_rule(aluminium_core::FillRule::EvenOdd),
                )
                .fill(Rgba::rgb(255, 0, 0))
                .stroke(
                    Stroke::new(Rgba::rgb(0, 0, 255), 3.0)
                        .cap(LineCap::Round)
                        .join(LineJoin::Bevel),
                )
                .width(100.0)
                .height(50.0),
            )
            .into()
    })));
    let shape = only_kind(&driver, WidgetKind::Shape)[0];
    let layer = driver.shape_layer(shape).expect("a shape layer");
    let path = layer.path().expect("a path");
    let bounds = objc2_core_graphics::CGPath::bounding_box(Some(&path));
    assert_eq!(
        (bounds.size.width, bounds.size.height),
        (100.0, 50.0),
        "{bounds:?}"
    );
    assert_eq!(layer.lineWidth(), 3.0);
    assert_eq!(layer.fillRule().to_string(), "even-odd");
    assert_eq!(layer.lineCap().to_string(), "round");
    assert_eq!(layer.lineJoin().to_string(), "bevel");
    assert!(layer.fillColor().is_some() && layer.strokeColor().is_some());
    assert!(layer.masksToBounds());
    // The fill is drawn: a good part of the rendering is red.
    let view = driver.view(shape).expect("view");
    let rep = render_layer(&view);
    let mut red = 0;
    for y in 0..rep.pixelsHigh() {
        for x in 0..rep.pixelsWide() {
            let srgb = rep.colorAtX_y(x, y).and_then(|c| {
                c.colorUsingColorSpace(&objc2_app_kit::NSColorSpace::sRGBColorSpace())
            });
            if srgb.is_some_and(|c| {
                c.alphaComponent() > 0.9 && c.redComponent() > 0.8 && c.blueComponent() < 0.3
            }) {
                red += 1;
            }
        }
    }
    let total = rep.pixelsHigh() * rep.pixelsWide();
    assert!(red * 5 > total, "{red} red pixels of {total}");
}

/// Shapes, like plain surfaces, take a press only with a pointer mask.
fn a_shape_without_a_mask_is_transparent_to_the_hit_test() {
    let driver = driver(App::new().window(Window::new("Shape", || {
        Row::new()
            .padding(10.0)
            .child(
                Shape::new(PathBuilder::ellipse(20.0, 20.0))
                    .fill(Rgba::rgb(0, 0, 0))
                    .width(20.0)
                    .height(20.0),
            )
            .child(
                Shape::new(PathBuilder::ellipse(20.0, 20.0))
                    .fill(Rgba::rgb(0, 0, 0))
                    .width(20.0)
                    .height(20.0)
                    .on_pointer(|_| {}),
            )
            .into()
    })));
    let shapes = only_kind(&driver, WidgetKind::Shape);
    let mut taken = Vec::new();
    for id in shapes {
        let view = driver.view(id).expect("view");
        let root = view.window().and_then(|w| w.contentView()).expect("root");
        // SAFETY: `superview` is a plain property read on the main thread.
        let frame_view = unsafe { root.superview() }.expect("frame view");
        let point = view.convertPoint_toView(
            objc2_foundation::NSPoint::new(10.0, 10.0),
            Some(&frame_view),
        );
        taken.push(root.hitTest(point).is_some_and(|hit| hit == view));
    }
    taken.sort();
    assert_eq!(taken, [false, true]);
}

/// With a shadow, the surface's own layer stops clipping (the shadow is
/// drawn outside it) and carries the shadow along its rounded shape; the
/// content layer clips the children and draws the background. Without
/// one again, the surface's layer clips as before.
fn a_shadow_moves_clipping_to_the_content() {
    let mut driver = driver(App::new().window(Window::new("Shadow", || {
        let on = signal(true);
        SHADOW.with(|s| *s.borrow_mut() = Some(on));
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .width(80.0)
                    .height(60.0)
                    .background(Rgba::rgb(255, 255, 255))
                    .corner_radius(8.0)
                    .dynamic_shadow(move || {
                        on.get()
                            .then(|| Shadow::new(Rgba::new(0, 0, 0, 128), 2.0, 4.0, 10.0))
                    })
                    .child(Text::new("Card")),
            )
            .into()
    })));
    let surface = only_kind(&driver, WidgetKind::Surface)[0];
    let view = driver.view(surface).expect("view");
    let host = view.layer().expect("layer");
    let content = driver
        .surface_content_layer(surface)
        .expect("content layer");
    assert!(!host.masksToBounds());
    assert_eq!(host.shadowOpacity(), 1.0);
    assert_eq!(host.shadowRadius(), 5.0);
    // Positive y is down: in this flipped hierarchy, the layer's y runs
    // down too (see `a_positive_shadow_offset_y_falls_downward`).
    assert_eq!(host.shadowOffset(), CGSize::new(2.0, 4.0));
    assert!(host.shadowPath().is_some());
    assert!(host.shadowColor().is_some());
    assert!(content.masksToBounds());
    assert_eq!(content.cornerRadius(), 8.0);
    assert!(
        content.backgroundColor().is_some(),
        "the content draws the background"
    );
    assert!(host.backgroundColor().is_none());

    SHADOW.with(|s| s.borrow().expect("built").set(false));
    let batch = driver.core().flush();
    driver.apply(batch);
    driver.pump(SETTLE);
    assert!(host.masksToBounds());
    assert_eq!(host.shadowOpacity(), 0.0);
    assert!(host.backgroundColor().is_some());
    assert!(content.backgroundColor().is_none());
    assert_eq!(host.cornerRadius(), 8.0);
}

/// Radii of one value or zero round only the corners they name
/// (`maskedCorners`): a white surface rounded at the top shows the window
/// behind its top-left corner but not its bottom-left one. Unequal radii
/// clip through a shape mask.
fn corner_radii_round_the_corners_they_name() {
    let driver = driver(App::new().window(Window::new("Corners", || {
        Column::new()
            .padding(20.0)
            .gap(10.0)
            .child(
                Surface::new()
                    .width(80.0)
                    .height(60.0)
                    .background(Rgba::rgb(255, 0, 0))
                    .corner_radii(CornerRadii::new(20.0, 20.0, 0.0, 0.0)),
            )
            .child(
                Surface::new()
                    .width(80.0)
                    .height(60.0)
                    .background(Rgba::rgb(255, 0, 0))
                    .corner_radii(CornerRadii::new(4.0, 20.0, 8.0, 0.0)),
            )
            .into()
    })));
    let surfaces = only_kind(&driver, WidgetKind::Surface);
    let views: Vec<_> = surfaces
        .iter()
        .map(|id| driver.view(*id).expect("view"))
        .collect();
    let (top, mixed) = if views[0].frame().origin.y < views[1].frame().origin.y {
        (&views[0], &views[1])
    } else {
        (&views[1], &views[0])
    };
    let layer = top.layer().expect("layer");
    assert_eq!(layer.cornerRadius(), 20.0);
    assert!(layer.mask().is_none());
    // Core Animation's software renderer ignores `maskedCorners`, so
    // check the corners against AppKit's view-to-layer mapping: the
    // rounded corners are the ones at the view's top.
    let top_is_min_y = top
        .convertPointToLayer(objc2_foundation::NSPoint::new(0.0, 0.0))
        .y
        < 1.0;
    let expected: usize = if top_is_min_y { 1 | 2 } else { 4 | 8 };
    // SAFETY: `maskedCorners` is a `CACornerMask` (NSUInteger) property.
    let masked: usize = unsafe { objc2::msg_send![&*layer, maskedCorners] };
    assert_eq!(masked, expected, "the rounded corners are not the top ones");
    let mixed_layer = mixed.layer().expect("layer");
    assert!(mixed_layer.mask().is_some(), "unequal radii use a mask");
    // The mask alone rounds the corners: a radius would round all four to
    // the largest.
    assert_eq!(mixed_layer.cornerRadius(), 0.0);
}

fn opacity_applies_to_the_view() {
    let driver = driver(App::new().window(Window::new("Opacity", || {
        Surface::new()
            .width(40.0)
            .height(40.0)
            .opacity(0.25)
            .child(Text::new("Faint"))
            .into()
    })));
    let surface = only_kind(&driver, WidgetKind::Surface)[0];
    let view = driver.view(surface).expect("view");
    assert_eq!(view.alphaValue(), 0.25);
}

/// A red surface with a blue, unblurred shadow 12 points down, above a
/// green surface: rendered, the blue shows on the green surface's side of
/// the red one, not the other. (Compared by side, so the rendering's own
/// row order does not matter.)
fn a_positive_shadow_offset_y_falls_downward() {
    let mut driver = driver(App::new().window(Window::new("Shadow", || {
        Column::new()
            .padding(30.0)
            .gap(30.0)
            .child(
                Surface::new()
                    .width(100.0)
                    .height(40.0)
                    .background(Rgba::rgb(255, 0, 0))
                    .shadow(Shadow::new(Rgba::rgb(0, 0, 255), 0.0, 12.0, 0.0)),
            )
            .child(
                Surface::new()
                    .width(100.0)
                    .height(40.0)
                    .background(Rgba::rgb(0, 255, 0)),
            )
            .into()
    })));
    driver.pump(SETTLE);
    let window = driver.window(WindowId(1)).expect("window");
    let content = window.contentView().expect("content view");
    let rep = render_layer(&content);
    // Rows, down the column of pixels through the surfaces' middle (30 +
    // 50 points in), where each colour shows.
    let x = (80.0 * rep.pixelsWide() as f64 / content.bounds().size.width) as isize;
    let mut rows: [Vec<isize>; 3] = Default::default();
    for y in 0..rep.pixelsHigh() {
        let Some(color) = rep
            .colorAtX_y(x, y)
            .and_then(|c| c.colorUsingColorSpace(&objc2_app_kit::NSColorSpace::sRGBColorSpace()))
        else {
            continue;
        };
        let (r, g, b) = (
            color.redComponent(),
            color.greenComponent(),
            color.blueComponent(),
        );
        for (i, hit) in [
            r > 0.8 && g < 0.3 && b < 0.3,
            g > 0.8 && r < 0.3 && b < 0.3,
            b > 0.8 && r < 0.3 && g < 0.3,
        ]
        .into_iter()
        .enumerate()
        {
            if hit {
                rows[i].push(y);
            }
        }
    }
    let [red, green, blue] = rows;
    assert!(
        !red.is_empty() && !green.is_empty(),
        "red {red:?}, green {green:?}"
    );
    assert!(!blue.is_empty(), "no shadow drawn");
    let red_mid = (red[0] + red[red.len() - 1]) / 2;
    let green_side = (green[0] - red_mid).signum();
    for row in &blue {
        assert_eq!(
            (row - red_mid).signum(),
            green_side,
            "shadow row {row} is not on the green side (red {}..{}, green {}..{})",
            red[0],
            red[red.len() - 1],
            green[0],
            green[green.len() - 1]
        );
    }
}

/// A labelled shape is an image element; `AccessibilityHidden` takes it
/// out, label or not, and showing it again brings it back.
fn a_hidden_labelled_shape_is_not_an_element() {
    let mut driver = driver(App::new().window(Window::new("Shape", || {
        Column::new()
            .child(
                Shape::new(
                    PathBuilder::new(10.0, 10.0)
                        .move_to(0.0, 0.0)
                        .line_to(10.0, 10.0)
                        .build(),
                )
                .a11y_label("Chart")
                .width(40.0)
                .height(40.0),
            )
            .into()
    })));
    let shape = only_kind(&driver, WidgetKind::Shape)[0];
    let view = driver.view(shape).expect("shape view");
    use objc2_app_kit::NSAccessibility;
    assert!(
        view.isAccessibilityElement(),
        "a labelled shape is an element"
    );
    // Not a control: enabled unless told otherwise, as headless has it.
    assert!(
        view.isAccessibilityEnabled(),
        "a labelled shape reads as disabled"
    );
    let tree = driver.a11y_tree();
    assert!(tree.contains("image \"Chart\"\n"), "{tree}");
    for (hidden, element) in [(true, false), (false, true)] {
        driver.apply(vec![aluminium_core::protocol::Mutation::SetProp {
            id: shape,
            prop: aluminium_core::protocol::Prop::AccessibilityHidden(hidden),
        }]);
        assert_eq!(view.isAccessibilityElement(), element, "hidden: {hidden}");
    }
}

/// With unequal corners the border follows each corner's curve: a point on
/// the 20 pt corner's arc, inside the 2 pt border band, is the border's
/// red (the layer's own border, cut off by the corner mask, has nothing
/// there).
fn a_border_follows_unequal_corners() {
    let driver = driver(App::new().window(Window::new("Border", || {
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .width(80.0)
                    .height(60.0)
                    .border_color(Rgba::rgb(255, 0, 0))
                    .border_width(2.0)
                    .corner_radii(CornerRadii::new(20.0, 4.0, 0.0, 0.0)),
            )
            .into()
    })));
    let surface = only_kind(&driver, WidgetKind::Surface)[0];
    let view = driver.view(surface).expect("view");
    let rep = super::common::render_layer(&view);
    let scale = rep.pixelsWide() as f64 / view.bounds().size.width;
    let height = view.bounds().size.height;
    // 19 pt from the arc's centre (20, 20), at 45°: inside the band.
    let offset = 20.0 - 19.0 * std::f64::consts::FRAC_1_SQRT_2;
    let red_at = |x: f64, y: f64| {
        rep.colorAtX_y((x * scale) as isize, (y * scale) as isize)
            .and_then(|c| c.colorUsingColorSpace(&objc2_app_kit::NSColorSpace::sRGBColorSpace()))
            .is_some_and(|c| c.alphaComponent() > 0.5 && c.redComponent() > 0.8)
    };
    // The rendering may be flipped; the 20 pt corner is at the top-left of
    // the view, so at the top-left or bottom-left of the bitmap.
    assert!(
        red_at(offset, offset) || red_at(offset, height - offset),
        "no border on the rounded corner's arc"
    );
    // Straight edges still have it.
    assert!(red_at(1.0, height / 2.0), "no border on the left edge");
}

/// A number input's range as a client may send it, empty or NaN (the
/// core's own `NumberInput::new` never does), does not panic the backend,
/// and the stepper takes the range `number_range` makes of it, never a
/// NaN one (NSStepper then reports NaN on some macOS versions).
fn a_number_input_takes_an_empty_or_nan_range_without_panicking() {
    use aluminium_core::protocol::{Mutation, Prop};
    let mut driver = driver(App::new().window(Window::new("Numbers", || {
        Column::new()
            .child(NumberInput::new(0.0, 10.0).bind(signal(3.0)))
            .into()
    })));
    let input = only_kind(&driver, WidgetKind::NumberInput)[0];
    // 7 held to the range the backend makes of each: `min` alone, below
    // 2, and no upper bound.
    for (min, max, want) in [(5.0, -3.0, 5.0), (f64::NAN, 2.0, 2.0), (1.0, f64::NAN, 7.0)] {
        driver.apply(vec![
            Mutation::SetProp {
                id: input,
                prop: Prop::Range { min, max },
            },
            Mutation::SetProp {
                id: input,
                prop: Prop::Value(7.0),
            },
        ]);
        let value = driver
            .snapshot(input)
            .and_then(|s| s.value)
            .expect("a value");
        assert_eq!(value, want, "({min}, {max})");
    }
}

/// An arrow click with a number typed and not committed: the number is the
/// app's first, and the click steps from what the app leaves there.
fn a_step_takes_the_number_that_was_typed() {
    use objc2_app_kit::{NSStepper, NSTextField, NSWindow};
    // What the app does with 7: nothing, sets another, disables the field.
    #[derive(Clone, Copy, PartialEq)]
    enum Answer {
        Takes,
        Sets(f64),
        Disables,
    }
    // Typed over what, and up or down; then what the app hears and the field
    // shows.
    type Step = (
        &'static str,
        f64,
        bool,
        Answer,
        &'static [f64],
        &'static str,
    );
    let cases: &[Step] = &[
        ("7", 1.0, true, Answer::Takes, &[7.0, 8.0], "8"),
        ("7", 1.0, false, Answer::Takes, &[7.0, 6.0], "6"),
        // AppKit steps from the number before, which is at an end here.
        ("7", 100.0, true, Answer::Takes, &[7.0, 8.0], "8"),
        ("7", 0.0, false, Answer::Takes, &[7.0, 6.0], "6"),
        ("250", 1.0, true, Answer::Takes, &[100.0], "100"),
        ("250", 1.0, false, Answer::Takes, &[100.0, 99.0], "99"),
        // Nothing to take.
        ("", 1.0, true, Answer::Takes, &[2.0], "2"),
        ("1", 1.0, true, Answer::Takes, &[2.0], "2"),
        ("x", 1.0, true, Answer::Takes, &[2.0], "2"),
        ("", 100.0, true, Answer::Takes, &[], "100"),
        ("", 0.0, false, Answer::Takes, &[], "0"),
        ("7", 1.0, true, Answer::Sets(50.0), &[7.0, 51.0], "51"),
        ("7", 1.0, true, Answer::Disables, &[7.0], "7"),
    ];
    for &(typed, from, up, answer, want, shows) in cases {
        let case = format!("{typed:?} typed over {from}, up: {up}");
        let heard: Rc<RefCell<Vec<f64>>> = Rc::default();
        let hears = heard.clone();
        let (number, enabled) = (signal(from), signal(true));
        let window = Window::new("Numbers", move || {
            let hears = hears.clone();
            let field = NumberInput::new(0.0, 100.0).step(1.0);
            let field = field
                .value(move || number.get())
                .enabled(move || enabled.get());
            let field = field.on_change(move |v| {
                hears.borrow_mut().push(v);
                match answer {
                    Answer::Sets(to) if v == 7.0 => number.set(to),
                    _ => number.set(v),
                }
                enabled.set(answer != Answer::Disables);
            });
            Column::new().child(field).into()
        });
        let mut driver = driver(App::new().window(window));
        let window: Retained<NSWindow> = super::common::make_key(&mut driver, WindowId(1));
        let id = only_kind(&driver, WidgetKind::NumberInput)[0];
        let field = driver.input_view(id).expect("its field");
        // (That selects what it holds.)
        window.makeFirstResponder(Some(&field));
        for character in typed.chars() {
            let character = character.to_string();
            super::focus::press(&mut driver, &window, &character, 26, super::focus::PLAIN);
        }
        let field = field.downcast::<NSTextField>().expect("a text field");
        if !typed.is_empty() {
            assert_eq!(field.stringValue().to_string(), typed, "{case}");
        }
        assert!(heard.borrow().is_empty(), "before the step: {case}");
        let whole = driver.view(id).expect("its view");
        let steppers = whole.subviews().to_vec().into_iter();
        let mut steppers = steppers.filter_map(|view| view.downcast::<NSStepper>().ok());
        let stepper = steppers.next().expect("its stepper");
        super::common::click_native_at(&mut driver, &stepper, if up { 0.25 } else { 0.75 });
        driver.pump(SETTLE);
        assert_eq!(*heard.borrow(), want, "{case}");
        assert_eq!(field.stringValue().to_string(), shows, "{case}");
    }
}
