//! The Aluminium widget gallery — every widget kind in one window, plus a
//! responsive-layout demo. This doubles as the manual QA app: if a backend
//! renders this correctly and every control responds, the backend works.
//!
//! What to try:
//!
//! * **Resize the window.** Below 600 pt wide the sections stack in a
//!   `Column`; wider, they sit side by side in a `Row`. The switch is a
//!   [`Dyn`] over [`use_breakpoint`], so it happens exactly at the
//!   breakpoint — not on every resize pixel — and all control state
//!   (slider, checkbox, input) survives the rebuild.
//! * Drag the slider and watch the label track it live.
//! * Toggle the checkbox to enable the "Continue" button.
//! * Type in the input; press Enter to bump the submit counter.
//! * Type in the text area; the character/line count tracks every edit
//!   (Enter inserts a newline here — no submit).
//! * Drag the progress slider; the bar mirrors it. Check "Indeterminate"
//!   for the platform's marquee animation, un-check to snap back.
//! * Pick a fruit in the drop-down and watch the label follow.
//! * Flip the "Advanced options" switch to mount a hint, pick a size in
//!   the radio group, and step the quantity by 0.5 with the number
//!   input's arrows (or type a value and press Enter — out-of-range
//!   commits clamp, garbage reverts). Dividers separate the three demos.
//! * Compare the three image fits: letterboxed, cropped, stretched.
//!
//! Run natively:            cargo run -p gallery-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p gallery-rs

use aluminium::prelude::*;
use std::time::{SystemTime, UNIX_EPOCH};

/// A paragraph long enough to demonstrate word wrap at any window width.
const LONG_TEXT: &str = "Labels can opt into word wrap with .wrap(): this \
paragraph re-flows to fit whatever width the layout gives it, and the row \
of sections below reflows around it. Native text, native wrapping — the \
core only computes the frame.";

/// The options shown by the Select demo. The picked-item label indexes into
/// the same list, so the two can never disagree.
const FRUITS: &[&str] = &["Apple", "Banana", "Cherry", "Dragonfruit", "Elderberry"];

/// The options shown by the RadioGroup demo, same trick as `FRUITS`.
const SIZES: &[&str] = &["Small", "Medium", "Large"];

/// Committed test image, relative to the workspace root the example is run
/// from. If it is missing the image renders empty (never a panic), so
/// headless runs stay safe.
const GRADIENT: &str = "examples/gallery-rs/assets/gradient.png";

fn main() -> Result<(), aluminium::AluError> {
    App::new()
        .window(
            Window::new("Aluminium Gallery", ui)
                .size(760.0, 560.0)
                .min_size(320.0, 400.0)
                .titlebar_transparent(true)
                .background(WindowBackground::Glass)
                .movable_by_background(true),
        )
        .run()
}

/// The gallery window's content. Public so the accessibility snapshot test
/// (`tests/a11y.rs`) can build it headlessly.
pub fn ui() -> View {
    // Reactive window metrics. `use_breakpoint()` is a memo over the window
    // size: dependents re-run only when the breakpoint actually changes.
    let size = use_window_size();
    let bp = use_breakpoint();

    // Shared state, created once in the window scope. It lives *outside*
    // the responsive `Dyn` below, so switching between Row and Column
    // layouts rebuilds widgets but keeps every value.
    let clicks = signal(0u32);
    let level = signal(35.0f64);
    let agreed = signal(false);
    let name = signal(String::new());
    let submits = signal(0u32);
    let notes = signal(String::new());
    let progress = signal(0.4f64);
    let busy = signal(false);
    let fruit = signal(0usize);
    let advanced = signal(false);
    let shirt = signal(0usize);
    let qty = signal(1.0f64);
    let password = signal(String::new());
    let hovered = signal(false);
    let clock = signal(0_u64);
    let timer = interval(1_000, move || {
        clock.set(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |v| v.as_secs()),
        );
    });
    timer.detach(); // the window scope's cleanup remains authoritative
    let appearance_read = use_appearance();
    let appearance = signal(Appearance::Light);
    effect(move || appearance.set(appearance_read()));

    // The title bar is transparent and shows no title, so the page's own
    // heading names the window.
    Page::new()
        // Header with a live readout of the window size and breakpoint,
        // under the heading so it fits at any width.
        .child(
            VStack::new()
                .spacing(Space::Related)
                .child(Text::new("Aluminium gallery").text_style(TextRole::Title1))
                .child(
                    Text::dynamic(move || {
                        let s = size.get();
                        format!("{:.0} × {:.0} pt · {:?}", s.width, s.height, bp.get())
                    })
                    .color(ColorToken::SecondaryLabel),
                ),
        )
        .child(
            Text::new(
                "Resize the window: sections sit side by side when there is \
                 room and stack vertically below 600 pt.",
            )
            .wrap()
            .color(ColorToken::SecondaryLabel),
        )
        // The responsive body. The scroll viewport stays put; only the
        // arrangement inside it rebuilds when the breakpoint flips.
        .child(Scroll::new(Dyn::new(move || {
            if bp.get() == Breakpoint::Compact {
                Column::new()
                    .gap(Space::Group)
                    .padding(Insets::symmetric(0.0, Space::Sm))
                    .child(text_section())
                    .child(controls_section(clicks, level, agreed))
                    .child(input_section(name, submits))
                    .child(textarea_section(notes))
                    .child(progress_section(progress, busy))
                    .child(select_section(fruit))
                    .child(form_section(advanced, shirt, qty))
                    .child(image_section())
                    .child(glass_section(password, hovered, clock, appearance))
                    .into()
            } else {
                // Two rows of three sections, then the form controls next
                // to the image strip — the strip keeps its intrinsic width
                // for the three fits and the form takes the leftover.
                Column::new()
                    .gap(Space::Group)
                    .padding(Insets::symmetric(0.0, Space::Sm))
                    .child(
                        HStack::new()
                            .spacing(Space::Group)
                            .align(Align::Start)
                            .child(text_section().grow())
                            .child(controls_section(clicks, level, agreed).grow())
                            .child(input_section(name, submits).grow()),
                    )
                    .child(
                        HStack::new()
                            .spacing(Space::Group)
                            .align(Align::Start)
                            .child(textarea_section(notes).grow())
                            .child(progress_section(progress, busy).grow())
                            .child(select_section(fruit).grow()),
                    )
                    .child(
                        HStack::new()
                            .spacing(Space::Group)
                            .align(Align::Start)
                            .child(form_section(advanced, shirt, qty).grow())
                            .child(image_section()),
                    )
                    .child(glass_section(password, hovered, clock, appearance))
                    .into()
            }
        })))
        .into()
}

fn glass_section(
    password: Signal<String>,
    hovered: Signal<bool>,
    clock: Signal<u64>,
    appearance: Signal<Appearance>,
) -> Surface {
    // Read once: the gallery never switches themes.
    let (border, radius) = use_theme().with(|t| (t.metrics.border_width, t.metrics.radius.large));
    Surface::new()
        .material(Some(Material::Glass))
        .dynamic_background(move || {
            if hovered.get() {
                Color::from(ColorToken::FillHover)
            } else {
                // A faint white veil over the glass material, which no
                // colour token describes.
                Color::from(Rgba::new(255, 255, 255, 24))
            }
        })
        .border_color(ColorToken::Separator)
        .border_width(border)
        .corner_radius(radius)
        .padding(Space::Md)
        .gap(Space::Control)
        .on_hover(move |value| hovered.set(value))
        .child(Text::new("Glass & appearance").text_style(TextRole::Headline))
        .child(Text::dynamic(move || {
            format!("Effective appearance: {:?}", appearance.get())
        }))
        .child(
            Text::dynamic(move || format!("1-second clock: {}", clock.get()))
                .font_family(FontFamily::Mono),
        )
        .child(
            SecureInput::new()
                .placeholder("Secure input")
                .a11y_label("Password")
                .bind(password),
        )
}

/// Static text styling: a text role, a colour token, wrapping, and
/// alignment.
fn text_section() -> Column {
    section("Text")
        .child(Text::new("Plain label"))
        .child(Text::new("Title 3 role").text_style(TextRole::Title3))
        .child(Text::new("Accent colour").color(ColorToken::Accent))
        .child(Text::new(LONG_TEXT).wrap())
        .child(Text::new("Centered within its box").align_text(TextAlign::Center))
}

/// Buttons, checkbox, and the slider-with-live-label demo.
fn controls_section(clicks: Signal<u32>, level: Signal<f64>, agreed: Signal<bool>) -> Column {
    section("Controls")
        .child(
            HStack::new()
                .child(
                    Button::new("Click me")
                        .tooltip("Counts your clicks")
                        .on_click(move || clicks.update(|c| *c += 1)),
                )
                .child(Text::dynamic(move || format!("{} clicks", clicks.get()))),
        )
        // The checkbox drives the button's enabled() binding; clicking
        // "Continue" un-checks it again, disabling itself.
        .child(Checkbox::new("I have read the fine print").bind(agreed))
        .child(
            Button::new("Continue")
                .enabled(move || agreed.get())
                .on_click(move || agreed.set(false)),
        )
        .child(breathing_room())
        // A slider bound to a live value label: both read the same signal.
        .child(Text::dynamic(move || {
            format!("Level: {:.0} %", level.get())
        }))
        .child(Slider::new(0.0, 100.0).a11y_label("Level").bind(level))
}

/// Text input: two-way binding, placeholder, submit, and a clear button.
fn input_section(name: Signal<String>, submits: Signal<u32>) -> Column {
    section("Input")
        .child(
            TextInput::new()
                .placeholder("Type your name…")
                .a11y_label("Name")
                .bind(name)
                .on_submit(move || submits.update(|n| *n += 1)),
        )
        .child(Text::dynamic(move || {
            name.with(|n| {
                if n.is_empty() {
                    "Hello, stranger.".to_string()
                } else {
                    format!("Hello, {n}!")
                }
            })
        }))
        .child(Text::dynamic(move || {
            format!("Enter pressed {} time(s)", submits.get())
        }))
        .child(breathing_room())
        .child(
            Button::new("Clear")
                .on_click(move || name.set(String::new()))
                .enabled(move || name.with(|n| !n.is_empty())),
        )
}

/// Multi-line text area with a live character/line count reading the same
/// signal. Enter inserts a newline — there is no submit event to demo.
fn textarea_section(notes: Signal<String>) -> Column {
    section("Text area")
        .child(TextArea::new().a11y_label("Notes").bind(notes).height(96.0))
        .child(
            Text::dynamic(move || {
                notes.with(|t| {
                    // `lines()` yields nothing for "", but an empty area
                    // still shows one (empty) line.
                    let lines = t.lines().count().max(1);
                    format!("{} chars · {} line(s)", t.chars().count(), lines)
                })
            })
            .color(ColorToken::SecondaryLabel),
        )
}

/// A slider and a progress bar sharing one signal, so dragging the slider
/// fills the bar, plus a checkbox flipping the bar to indeterminate.
fn progress_section(progress: Signal<f64>, busy: Signal<bool>) -> Column {
    section("Progress")
        .child(Text::dynamic(move || {
            format!("Progress: {:.0} %", progress.get() * 100.0)
        }))
        .child(Slider::new(0.0, 1.0).a11y_label("Progress").bind(progress))
        .child(
            ProgressBar::new()
                .a11y_label("Progress bar")
                .value(move || progress.get())
                .indeterminate(move || busy.get()),
        )
        // While checked the bar shows the platform's marquee animation and
        // ignores the value; un-checking snaps back to the slider position.
        .child(Checkbox::new("Indeterminate").bind(busy))
}

/// Drop-down bound to an index signal, with a label naming the picked item.
fn select_section(fruit: Signal<usize>) -> Column {
    section("Select")
        .child(
            Select::new(FRUITS.iter().copied())
                .a11y_label("Fruit")
                .bind(fruit),
        )
        .child(Text::dynamic(move || {
            format!(
                "Picked: {}",
                FRUITS.get(fruit.get()).copied().unwrap_or("?")
            )
        }))
}

/// The form-control batch: a Switch gating a hint, a RadioGroup driving a
/// label, and a fractional-step NumberInput, with a 1-pt Divider between
/// each demo (full width here, because the parent is a Column).
fn form_section(advanced: Signal<bool>, shirt: Signal<usize>, qty: Signal<f64>) -> Column {
    section("Form controls")
        // A Switch is a bare toggle with no built-in label, so the
        // settings-row idiom pairs it with a Text pushed apart by a Spacer.
        .child(
            HStack::new()
                .child(Text::new("Advanced options"))
                .child(Spacer::new())
                .child(Switch::new().a11y_label("Advanced options").bind(advanced)),
        )
        // The switch gates this hint through show(): flipping it on mounts
        // the label, flipping it off destroys the subtree (not just hides).
        .child(show(
            move || advanced.get(),
            || {
                Text::new("Advanced mode is on.")
                    .color(ColorToken::Accent)
                    .into()
            },
        ))
        .child(Divider::new())
        // One logical widget: the whole group is a single id with a single
        // bound index — a Select with every option visible. The label
        // indexes the same SIZES array, so they can never disagree.
        .child(
            RadioGroup::new(SIZES.iter().copied())
                .a11y_label("Size")
                .bind(shirt),
        )
        .child(Text::dynamic(move || {
            format!("Size: {}", SIZES.get(shirt.get()).copied().unwrap_or("?"))
        }))
        .child(Divider::new())
        // Fractional step: the arrows move in halves, clamped to 0..=10.
        // Typing works too — commits on Enter or focus loss, garbage
        // reverts.
        .child(Text::dynamic(move || format!("Quantity: {}", qty.get())))
        .child(
            NumberInput::new(0.0, 10.0)
                .step(0.5)
                .a11y_label("Quantity")
                .bind(qty),
        )
}

/// The same image three times, once per fit. The frame is deliberately
/// non-square so the three behaviors are visibly different: Contain
/// letterboxes, Cover crops (clipped to the frame), Stretch distorts.
fn image_section() -> Column {
    section("Image").child(
        HStack::new()
            .spacing(Space::Lg)
            .align(Align::Start)
            .child(fitted_image("Contain", ImageFit::Contain))
            .child(fitted_image("Cover", ImageFit::Cover))
            .child(fitted_image("Stretch", ImageFit::Stretch)),
    )
}

/// One labeled image at a fixed 120×80 frame.
fn fitted_image(label: &str, fit: ImageFit) -> VStack {
    VStack::new()
        .spacing(Space::Related)
        .child(
            Image::new(GRADIENT)
                .fit(fit)
                .a11y_label(format!("Gradient, {label}"))
                .width(120.0)
                .height(80.0),
        )
        .child(Text::new(label).color(ColorToken::SecondaryLabel))
}

/// Extra room between two groups inside one section: the theme's
/// `Space::Xs` step (a `Spacer` takes points, not a `Space`).
fn breathing_room() -> Spacer {
    Spacer::fixed(use_theme().with(|t| t.metrics.spacing.xs))
}

/// A titled section column, shared by the sections above.
fn section(title: &str) -> Column {
    Column::new()
        .gap(Space::Control)
        .child(Text::new(title).text_style(TextRole::Headline))
}
