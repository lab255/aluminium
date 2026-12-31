//! The AppKit driver against the headless reference: the same scripted form
//! driven through both must leave the same widget state.

use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{
    Appearance, ControlMetrics, ControlSize, DefaultMetrics, HeuristicMeasurer, PlatformMetrics,
    Rgba, SystemColor, TextStyle, WidgetId, WidgetKind,
};
use aluminium_macos::MacosTestDriver;

use std::rc::Rc;

use super::common::{assert_matches_headless, find_text, only, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "conformance::actions_on_disabled_controls_do_nothing",
        actions_on_disabled_controls_do_nothing,
    ),
    (
        "conformance::driver_snapshots_match_headless_for_a_scripted_form",
        driver_snapshots_match_headless_for_a_scripted_form,
    ),
    (
        "conformance::backend_declares_its_capabilities",
        backend_declares_its_capabilities,
    ),
];

/// A form with one of each interactive kind, wired so that most actions
/// change some other widget too.
fn form() -> App {
    App::new().window(
        Window::new("Form", || {
            let name = signal(String::new());
            let submitted = signal(String::new());
            let agree = signal(false);
            let notify = signal(true);
            let volume = signal(0.25);
            let colour = signal(1usize);
            let size = signal(0usize);
            let quantity = signal(3.0);
            let clicks = signal(0);
            let notes = signal(String::new());
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::dynamic(move || format!("Hello, {}", name.get())))
                .child(
                    TextInput::new()
                        .bind(name)
                        .placeholder("Name")
                        .on_submit(move || submitted.set(name.get())),
                )
                .child(Text::dynamic(move || {
                    format!("Submitted: {}", submitted.get())
                }))
                .child(Checkbox::new("I agree").bind(agree))
                .child(
                    Row::new()
                        .gap(8.0)
                        .child(Text::new("Notify"))
                        .child(Switch::new().bind(notify)),
                )
                .child(Slider::new(0.0, 1.0).bind(volume))
                .child(ProgressBar::new().value(move || volume.get()))
                .child(Select::new(["Red", "Green", "Blue"]).bind(colour))
                .child(RadioGroup::new(["Small", "Medium", "Large"]).bind(size))
                .child(NumberInput::new(0.0, 10.0).step(0.5).bind(quantity))
                .child(
                    Row::new()
                        .gap(8.0)
                        .child(Button::new("Click me").on_click(move || clicks.update(|c| *c += 1)))
                        .child(Button::new("Delete").enabled(move || agree.get())),
                )
                .child(Text::dynamic(move || format!("Clicks: {}", clicks.get())))
                .child(TextArea::new().bind(notes).height(60.0))
                .into()
        })
        .size(420.0, 720.0),
    )
}

/// Both sides of the comparison, stepped together.
struct Pair {
    native: MacosTestDriver,
    headless: HeadlessUi,
}

impl Pair {
    fn act(&mut self, step: &str, id: WidgetId, action: NativeAction) {
        self.native.perform(id, action.clone());
        self.native.pump(SETTLE);
        match action {
            NativeAction::SetText(text) => self.headless.type_text(id, &text),
            NativeAction::Submit => self.headless.submit(id),
            NativeAction::Click => self.headless.click_id(id),
            NativeAction::Toggle => match self.headless.widget(id).kind {
                WidgetKind::Switch => self.headless.flip(id),
                _ => {
                    let label = self.headless.widget(id).text.clone();
                    self.headless.toggle(&label);
                }
            },
            NativeAction::SetValue(value) => match self.headless.widget(id).kind {
                WidgetKind::NumberInput => self.headless.commit_number(id, value),
                _ => self.headless.set_slider(id, value),
            },
            NativeAction::Step(up) => self.headless.spin(id, up),
            NativeAction::Select(index) => self.headless.select(id, index),
            other => panic!("unscripted action {other:?}"),
        }
        assert_matches_headless(&self.native, &self.headless, step);
    }
}

/// The reference's metrics with the native core's switches: AppKit draws a
/// switch at one size only, and macOS 15's is not macOS 26's.
struct Switches(Rc<dyn PlatformMetrics>);

impl PlatformMetrics for Switches {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        match kind {
            WidgetKind::Switch => self.0.control_metrics(kind, size),
            _ => DefaultMetrics.control_metrics(kind, size),
        }
    }

    fn body_font(&self) -> TextStyle {
        DefaultMetrics.body_font()
    }

    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        DefaultMetrics.system_color(color, appearance)
    }
}

fn driver_snapshots_match_headless_for_a_scripted_form() {
    // Both sides measure text with the same heuristic, so the core computes
    // identical frames and the comparison isolates what the backend does
    // with them. (Native measurement is tested against AppKit's own
    // controls in `measure`.)
    let mut native = MacosTestDriver::with_measurer(form(), HeuristicMeasurer).expect("driver");
    native.pump(SETTLE);
    let headless = HeadlessUi::with_metrics(form(), Switches(native.core().metrics()));
    assert_matches_headless(&native, &headless, "initial");
    let mut pair = Pair { native, headless };

    let input = only(&pair.native, WidgetKind::TextInput);
    pair.act("type a name", input, NativeAction::SetText("Ada".into()));
    assert!(pair.headless.has_text("Hello, Ada"));
    pair.act("submit it", input, NativeAction::Submit);
    assert!(pair.headless.has_text("Submitted: Ada"));

    let delete = find_text(&pair.native, "Delete");
    assert!(!pair.headless.widget(delete).enabled);
    let agree = find_text(&pair.native, "I agree");
    pair.act("tick the checkbox", agree, NativeAction::Toggle);
    assert!(pair.headless.widget(delete).enabled);

    let switch = only(&pair.native, WidgetKind::Switch);
    pair.act("flip the switch", switch, NativeAction::Toggle);

    let slider = only(&pair.native, WidgetKind::Slider);
    pair.act("move the slider", slider, NativeAction::SetValue(0.75));
    let bar = only(&pair.native, WidgetKind::ProgressBar);
    assert_eq!(pair.headless.widget(bar).value, 0.75);

    let select = only(&pair.native, WidgetKind::Select);
    pair.act("pick a colour", select, NativeAction::Select(2));
    let radio = only(&pair.native, WidgetKind::RadioGroup);
    pair.act("pick a size", radio, NativeAction::Select(1));

    let number = only(&pair.native, WidgetKind::NumberInput);
    pair.act("type a quantity", number, NativeAction::SetValue(7.5));
    pair.act("step it up", number, NativeAction::Step(true));
    assert_eq!(pair.headless.widget(number).value, 8.0);

    let button = find_text(&pair.native, "Click me");
    pair.act("click once", button, NativeAction::Click);
    pair.act("click twice", button, NativeAction::Click);
    assert!(pair.headless.has_text("Clicks: 2"));

    let area = only(&pair.native, WidgetKind::TextArea);
    pair.act(
        "write notes",
        area,
        NativeAction::SetText("Line one".into()),
    );
}

fn backend_declares_its_capabilities() {
    let driver = super::common::driver(form());
    let capabilities = driver.core().capabilities();
    assert!(capabilities.timers);
    assert!(capabilities.window_appearance_reports);
    assert!(capabilities.window_appearance_override);
    assert!(capabilities.window_chrome);
    assert!(capabilities.materials);
    assert!(capabilities.surface_corner_radius);
    assert!(capabilities.surface_alpha);
    assert!(capabilities.surface_pointer);
    assert!(capabilities.file_dialogs);
    assert!(capabilities.system_colors);
    assert!(capabilities.symbol_images);
    assert!(capabilities.image_tint);
    assert!(capabilities.sibling_order);
    assert!(capabilities.hidden);
    assert!(capabilities.accessibility);
    assert!(capabilities.focus);
    assert!(capabilities.key_events);
    assert!(capabilities.key_equivalents);
    assert!(capabilities.button_roles);
    assert!(capabilities.button_styles);
    assert!(capabilities.control_sizes);
    assert!(capabilities.tooltips);
    assert!(capabilities.text_truncation);
    assert!(capabilities.selectable_text);
    assert!(capabilities.window_scale);
    assert!(capabilities.ime_composition);
}

/// A user cannot operate a disabled control, so neither can a script: the
/// driver's actions on disabled controls change nothing, natively or in the
/// model, including the paths that set a native value and send the action
/// directly (slider, select, number input and its stepper).
fn actions_on_disabled_controls_do_nothing() {
    let mut driver = super::common::driver(App::new().window(Window::new("Disabled", || {
        let slider = signal(0.0);
        let number = signal(3.0);
        let choice = signal(0usize);
        let radio = signal(0usize);
        let clicks = signal(0);
        let text = signal(String::from("before"));
        let checked = signal(false);
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(Slider::new(0.0, 10.0).bind(slider).enabled(|| false))
            .child(NumberInput::new(0.0, 10.0).bind(number).enabled(|| false))
            .child(Select::new(["A", "B", "C"]).bind(choice).enabled(|| false))
            .child(RadioGroup::new(["X", "Y"]).bind(radio).enabled(|| false))
            .child(
                Button::new("Press")
                    .on_click(move || clicks.set(clicks.get() + 1))
                    .enabled(|| false),
            )
            .child(TextInput::new().bind(text).enabled(|| false))
            .child(Checkbox::new("Check").bind(checked).enabled(|| false))
            .child(Text::dynamic(move || {
                format!(
                    "{} {} {} {} {} {} {}",
                    slider.get(),
                    number.get(),
                    choice.get(),
                    radio.get(),
                    clicks.get(),
                    text.get(),
                    checked.get()
                )
            }))
            .into()
    })));
    let model = "0 3 0 0 0 before false";
    find_text(&driver, model);
    let actions = [
        (WidgetKind::Slider, NativeAction::SetValue(8.0)),
        (WidgetKind::NumberInput, NativeAction::SetValue(7.0)),
        (WidgetKind::NumberInput, NativeAction::Step(true)),
        (WidgetKind::Select, NativeAction::Select(2)),
        (WidgetKind::RadioGroup, NativeAction::Select(1)),
        (WidgetKind::Button, NativeAction::Click),
        (WidgetKind::TextInput, NativeAction::SetText("after".into())),
        (WidgetKind::Checkbox, NativeAction::Toggle),
    ];
    for (kind, action) in actions {
        let id = only(&driver, kind);
        let before = driver.snapshot(id).expect("snapshot");
        assert!(!before.enabled, "{kind:?} is disabled");
        driver.perform(id, action.clone());
        driver.pump(SETTLE);
        let after = driver.snapshot(id).expect("snapshot");
        assert_eq!(
            (&after.value, &after.selected, &after.text, &after.checked),
            (
                &before.value,
                &before.selected,
                &before.text,
                &before.checked
            ),
            "{action:?} changed the disabled {kind:?}"
        );
        find_text(&driver, model);
    }
}
