//! Surfaces assistive technology can adjust (`Prop::AccessibilityRange`):
//! one app and one script for the native tests of every backend (WAVE6.md
//! §2.3, §9.9). Each backend reads and sets the values through its
//! platform's accessibility interface, by [`Assistive`].

use aluminium_core::prelude::*;
use aluminium_core::protocol::{AccessibilityRange, AccessibilityRole, Date};
use aluminium_core::{DatePicker, WidgetId};

/// What an assistive client is told of a value.
#[derive(Clone, PartialEq, Debug)]
pub struct Reading {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    /// In words, where the platform gives any.
    pub words: Option<String>,
}

/// An assistive client of one platform.
pub trait Assistive {
    /// The widget with this test identifier.
    fn find(&self, test_id: &str) -> Option<WidgetId>;
    fn read(&self, id: WidgetId) -> Reading;
    /// Ask for a value; whether the platform took it.
    fn set(&mut self, id: WidgetId, value: f64) -> bool;
    /// Ask for one step up or down, `by`, as the platform's clients do;
    /// whether it was taken.
    fn step(&mut self, id: WidgetId, up: bool, by: f64) -> bool;
    /// Whether the platform says the value can be set, where it says.
    fn settable(&self, id: WidgetId) -> Option<bool>;
    /// Whether a label in the window reads `text`, once things settle.
    fn shows(&mut self, text: &str) -> bool;
}

pub fn app() -> App {
    let window = Window::new("Adjustable", || {
        let (level, heard) = (signal(0.5f64), signal(0u32));
        let (due, locked) = (
            signal(Date::new(2024, 10, 16).unwrap()),
            signal(Date::new(2024, 10, 16).unwrap()),
        );
        let slider = Surface::new()
            .width(120.0)
            .height(20.0)
            .a11y_role(AccessibilityRole::Slider)
            .a11y_label("Level")
            .test_id("level")
            .a11y_range(
                move || {
                    AccessibilityRange::new(level.get(), 0.0, 1.0, 0.25)
                        .text(format!("{} percent", (level.get() * 100.0).round()))
                },
                move |value| {
                    level.set(value);
                    heard.update(|n| *n += 1);
                },
            );
        // Drawn sliders, which bring a range of their own. The first is set
        // between two of its steps.
        let (coarse, heard_coarse) = (signal(45.0f64), signal(0u32));
        let (smooth, off) = (signal(0.5f64), signal(30.0f64));
        let drawn = |slider: Slider, id: &str| {
            let slider = slider.control_style(ControlStyle::Themed);
            slider.a11y_label("Drawn").width(120.0).test_id(id)
        };
        let sliders = Column::new()
            .child(drawn(
                Slider::new(0.0, 100.0)
                    .step(30.0)
                    .value(move || coarse.get())
                    .on_change(move |value| {
                        coarse.set(value);
                        heard_coarse.update(|n| *n += 1);
                    }),
                "coarse",
            ))
            .child(drawn(Slider::new(0.0, 1.0).bind(smooth), "smooth"))
            .child(drawn(
                Slider::new(0.0, 100.0).step(30.0).bind(off).enabled(false),
                "off",
            ));
        // Without a range: its value is only read.
        let reading = Surface::new()
            .width(120.0)
            .height(20.0)
            .a11y_role(AccessibilityRole::Slider)
            .a11y_label("Reading")
            .test_id("reading");
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(slider)
            .child(reading)
            .child(sliders)
            .child(Text::dynamic(move || {
                let (value, heard) = (coarse.get(), heard_coarse.get());
                format!("coarse {value} heard {heard}")
            }))
            .child(Text::dynamic(move || format!("smooth {:.3}", smooth.get())))
            .child(Text::dynamic(move || format!("off {}", off.get())))
            // The drawn field: a native one has parts of its own.
            .child(
                DatePicker::new(due)
                    .control_style(ControlStyle::Themed)
                    .test_id("due"),
            )
            .child(
                DatePicker::new(locked)
                    .control_style(ControlStyle::Themed)
                    .enabled(false)
                    .test_id("locked"),
            )
            .child(Text::dynamic(move || {
                format!("level {} heard {}", level.get(), heard.get())
            }))
            .child(Text::dynamic(move || format!("due {}", due.get())))
            .child(Text::dynamic(move || format!("locked {}", locked.get())))
            .into()
    });
    App::new().window(window.size(420.0, 480.0))
}

/// Read, set, step and clamp the slider and a date's segments, and be
/// refused by what cannot be adjusted.
pub fn run(client: &mut impl Assistive) {
    let find = |client: &_, id: &str| {
        Assistive::find(client, id).unwrap_or_else(|| panic!("nothing has the id {id}"))
    };
    let level = find(client, "level");
    let reading = |value: f64, min: f64, max: f64, words: &str| Reading {
        value,
        min,
        max,
        words: Some(words.to_owned()),
    };
    assert_eq!(client.read(level), reading(0.5, 0.0, 1.0, "50 percent"));
    assert_ne!(client.settable(level), Some(false));
    assert!(client.set(level, 0.375));
    assert!(client.shows("level 0.375 heard 1"), "set");
    assert_eq!(client.read(level), reading(0.375, 0.0, 1.0, "38 percent"));
    assert!(client.step(level, true, 0.25));
    assert!(client.shows("level 0.625 heard 2"), "one step up");
    assert!(client.step(level, false, 0.25));
    assert!(client.shows("level 0.375 heard 3"), "one step down");
    assert!(client.step(level, false, 0.25));
    assert!(client.step(level, false, 0.25));
    assert!(client.shows("level 0 heard 5"), "no lower than the least");
    assert_eq!(client.read(level), reading(0.0, 0.0, 1.0, "0 percent"));

    // A slider without a range is as it was: read, not set.
    let plain = find(client, "reading");
    assert_ne!(client.settable(plain), Some(true));
    assert!(!client.set(plain, 0.7));
    assert!(!client.step(plain, true, 0.25));

    // A drawn slider goes by its own steps, as it does by the arrow keys, and
    // the app hears of each change once.
    let coarse = find(client, "coarse");
    let number = |value: f64, max: f64| Reading {
        value,
        min: 0.0,
        max,
        words: None,
    };
    assert_eq!(client.read(coarse), number(45.0, 100.0));
    assert_ne!(client.settable(coarse), Some(false));
    for (up, now) in [
        (true, 60),
        (true, 90),
        (true, 100),
        (false, 90),
        (false, 60),
    ]
    .iter()
    .enumerate()
    .map(|(n, (up, value))| (*up, (value, n + 1)))
    {
        assert!(client.step(coarse, up, 30.0), "{now:?}");
        let (value, heard) = now;
        let text = format!("coarse {value} heard {heard}");
        assert!(client.shows(&text), "a step to {text}");
    }
    assert!(client.set(coarse, 41.0));
    assert!(client.shows("coarse 30 heard 6"), "the nearest");
    assert!(client.set(coarse, 29.0));
    assert!(client.shows("coarse 30 heard 6"), "it is there");
    assert_eq!(client.read(coarse), number(30.0, 100.0));
    let smooth = find(client, "smooth");
    assert_eq!(client.read(smooth), number(0.5, 1.0));
    assert!(client.set(smooth, 0.375));
    assert!(client.shows("smooth 0.375"), "exactly");
    assert!(client.step(smooth, true, 0.01));
    assert!(client.shows("smooth 0.385"), "a hundredth");
    let off = find(client, "off");
    assert_eq!(client.read(off), number(30.0, 100.0));
    assert_ne!(client.settable(off), Some(true));
    assert!(!client.set(off, 60.0));
    assert!(!client.step(off, true, 30.0));
    assert!(client.shows("off 30"));

    // A date's segments. A month reads out by its name.
    let month = find(client, "due.month");
    assert_eq!(client.read(month), reading(10.0, 1.0, 12.0, "October"));
    assert!(client.set(month, 3.0));
    assert!(client.shows("due 2024-03-16"), "the month set");
    assert_eq!(client.read(month), reading(3.0, 1.0, 12.0, "March"));
    let day = find(client, "due.day");
    assert!(client.step(day, true, 1.0));
    assert!(client.shows("due 2024-03-17"), "the day stepped");
    // Its words only repeat the number.
    assert_eq!(client.read(day).words, None);
    assert_eq!(client.read(day).value, 17.0);

    // A disabled picker's segments say their value and refuse another.
    let locked = find(client, "locked.month");
    assert_eq!(client.read(locked), reading(10.0, 1.0, 12.0, "October"));
    assert_ne!(client.settable(locked), Some(true));
    assert!(!client.set(locked, 3.0));
    assert!(!client.step(locked, true, 1.0));
    assert!(client.shows("locked 2024-10-16"));
    assert!(client.shows("level 0 heard 5"), "nothing else was heard");
}
