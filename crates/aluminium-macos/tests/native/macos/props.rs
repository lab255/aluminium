//! The presentation props: `ButtonStyle`, `ControlSize`, and a label's
//! `LineLimit`, `Truncation` and `Selectable`.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Mutation, Prop};
use aluminium_core::{WidgetKind, WindowId};

use objc2::rc::Retained;
use objc2_app_kit::{
    NSBorderType, NSButton, NSColor, NSControl, NSControlSize, NSFocusRingType, NSLineBreakMode,
    NSScrollView, NSTextField, NSTextView, NSView,
};
use objc2_foundation::NSObjectProtocol;

use super::common::{driver, find_text, only, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "props::radio_rows_fit_their_control_size_when_built_and_rebuilt",
        radio_rows_fit_their_control_size_when_built_and_rebuilt,
    ),
    (
        "props::button_styles_set_the_bezel_and_tint",
        button_styles_set_the_bezel_and_tint,
    ),
    (
        "props::control_size_reaches_every_part_of_a_control",
        control_size_reaches_every_part_of_a_control,
    ),
    (
        "props::a_labels_line_limit_and_truncation_set_its_line_breaks",
        a_labels_line_limit_and_truncation_set_its_line_breaks,
    ),
    (
        "props::a_selectable_label_is_selectable",
        a_selectable_label_is_selectable,
    ),
    (
        "props::borderless_text_editors_draw_no_frame",
        borderless_text_editors_draw_no_frame,
    ),
    (
        "props::a_surface_change_never_frames_a_borderless_editor",
        a_surface_change_never_frames_a_borderless_editor,
    ),
];

fn button(view: Retained<NSView>) -> Retained<NSButton> {
    view.downcast::<NSButton>().expect("a button")
}

fn same_color(a: Option<Retained<NSColor>>, b: &NSColor) -> bool {
    a.is_some_and(|a| a.isEqual(Some(b)))
}

/// Bordered is the standard push button; Prominent fills it with the
/// accent colour; Plain and Link are borderless, Link in the link colour.
fn button_styles_set_the_bezel_and_tint() {
    let app = App::new().window(Window::new("Styles", || {
        Column::new()
            .child(Button::new("Bordered").button_style(ButtonStyle::Bordered))
            .child(Button::new("Prominent").button_style(ButtonStyle::Prominent))
            .child(Button::new("Plain").button_style(ButtonStyle::Plain))
            .child(Button::new("Link").button_style(ButtonStyle::Link))
            .into()
    }));
    let driver = driver(app);
    let get = |text: &str| button(driver.view(find_text(&driver, text)).unwrap());

    let bordered = get("Bordered");
    assert!(bordered.isBordered());
    assert!(bordered.bezelColor().is_none());

    let prominent = get("Prominent");
    assert!(prominent.isBordered());
    // AppKit keeps its own copy of the bezel colour, so check one is set.
    assert!(prominent.bezelColor().is_some(), "filled with the accent");

    assert!(!get("Plain").isBordered());

    let link = get("Link");
    assert!(!link.isBordered());
    assert!(same_color(link.contentTintColor(), &NSColor::linkColor()));
}

fn control_size(view: &NSView) -> NSControlSize {
    view.downcast_ref::<NSControl>()
        .expect("a control")
        .controlSize()
}

/// `ControlSize` sets the control size of a plain control and of each part
/// of a composite, including radio rows rebuilt by a later `Items`.
fn control_size_reaches_every_part_of_a_control() {
    let app = App::new().window(Window::new("Sizes", || {
        Column::new()
            .child(Button::new("Small").control_size(ControlSize::Small))
            .child(Checkbox::new("Large").control_size(ControlSize::Large))
            .child(RadioGroup::new(["One", "Two"]).control_size(ControlSize::Small))
            .child(NumberInput::new(0.0, 10.0).control_size(ControlSize::Small))
            .into()
    }));
    let mut driver = driver(app);
    let small = driver.view(find_text(&driver, "Small")).unwrap();
    assert_eq!(control_size(&small), NSControlSize::Small);
    let large = driver.view(find_text(&driver, "Large")).unwrap();
    assert_eq!(control_size(&large), NSControlSize::Large);

    let number = driver.view(only(&driver, WidgetKind::NumberInput)).unwrap();
    for part in number.subviews().iter() {
        assert_eq!(control_size(&part), NSControlSize::Small);
    }

    let radio = only(&driver, WidgetKind::RadioGroup);
    driver.apply(vec![Mutation::SetProp {
        id: radio,
        prop: Prop::Items(vec!["A".into(), "B".into(), "C".into()]),
    }]);
    driver.pump(SETTLE);
    let rows = driver.view(radio).unwrap().subviews();
    assert_eq!(rows.len(), 3);
    for row in rows.iter() {
        assert_eq!(control_size(&row), NSControlSize::Small, "rebuilt row");
    }
}

fn label(view: Retained<NSView>) -> Retained<NSTextField> {
    view.downcast::<NSTextField>().expect("a label")
}

/// A single-line label cuts its text at the end or in the middle; a
/// wrapping one shows at most `LineLimit` lines and ends the last in an
/// ellipsis when it truncates. Clearing the props restores clipping.
fn a_labels_line_limit_and_truncation_set_its_line_breaks() {
    let long = "A long line of text that will not fit in a narrow window at all";
    let app = App::new().window(Window::new("Lines", move || {
        Column::new()
            .child(Text::new(format!("End: {long}")).truncation(Truncation::End))
            .child(Text::new(format!("Middle: {long}")).truncation(Truncation::Middle))
            .child(
                Text::new(format!("Wrap: {long}"))
                    .wrap()
                    .line_limit(2)
                    .truncation(Truncation::End),
            )
            .into()
    }));
    let mut driver = driver(app);
    let get = |prefix: &str| {
        let id = find_text(&driver, &format!("{prefix}: {long}"));
        (id, label(driver.view(id).unwrap()))
    };

    let (_, end) = get("End");
    assert_eq!(end.lineBreakMode(), NSLineBreakMode::ByTruncatingTail);
    let (middle_id, middle) = get("Middle");
    assert_eq!(middle.lineBreakMode(), NSLineBreakMode::ByTruncatingMiddle);

    let (_, wrapped) = get("Wrap");
    assert_eq!(wrapped.lineBreakMode(), NSLineBreakMode::ByWordWrapping);
    assert_eq!(wrapped.maximumNumberOfLines(), 2);
    assert!(wrapped.cell().unwrap().truncatesLastVisibleLine());

    driver.apply(vec![Mutation::SetProp {
        id: middle_id,
        prop: Prop::Truncation(Truncation::None),
    }]);
    driver.pump(SETTLE);
    assert_eq!(middle.lineBreakMode(), NSLineBreakMode::ByClipping);
    let _ = WindowId(1);
}

/// `Selectable` lets the user select a label's text; labels are not
/// selectable by default.
fn a_selectable_label_is_selectable() {
    let app = App::new().window(Window::new("Select", || {
        Column::new()
            .child(Text::new("Copy me").selectable(true))
            .child(Text::new("Plain"))
            .into()
    }));
    let driver = driver(app);
    assert!(label(driver.view(find_text(&driver, "Copy me")).unwrap()).isSelectable());
    assert!(!label(driver.view(find_text(&driver, "Plain")).unwrap()).isSelectable());
}

/// Every radio row is as big as AppKit fits it at the group's control
/// size: when the group is built, and when a later `Items` rebuilds them.
fn radio_rows_fit_their_control_size_when_built_and_rebuilt() {
    let app = App::new().window(Window::new("Rows", || {
        Column::new()
            .child(RadioGroup::new(["One", "Two"]).control_size(ControlSize::Large))
            .into()
    }));
    let mut driver = driver(app);
    let radio = only(&driver, WidgetKind::RadioGroup);
    let check = |driver: &aluminium_macos::MacosTestDriver, when: &str| {
        let rows = driver.view(radio).unwrap().subviews();
        assert!(!rows.is_empty());
        for row in rows.iter() {
            assert_eq!(control_size(&row), NSControlSize::Large, "{when}");
            let (frame, fit) = (row.frame().size, row.fittingSize());
            assert_eq!(
                (frame.width, frame.height),
                (fit.width, fit.height),
                "{when}: row clipped"
            );
        }
    };
    check(&driver, "built");
    driver.apply(vec![Mutation::SetProp {
        id: radio,
        prop: Prop::Items(vec!["Alpha".into(), "Beta".into(), "Gamma".into()]),
    }]);
    driver.pump(SETTLE);
    check(&driver, "rebuilt");
}

/// `Borderless`: a plain text field is neither bezelled nor bordered,
/// draws no background and no focus ring (the caret shows focus, as a
/// note's title in Notes); a plain text area has no border and draws no
/// background. Turning it off gives the frame back; a field without it
/// keeps its bezel.
fn borderless_text_editors_draw_no_frame() {
    let app = App::new().window(Window::new("Plain", || {
        Column::new()
            .child(
                TextInput::new()
                    .borderless()
                    .font_size(22.0)
                    .control_style(ControlStyle::Native),
            )
            .child(SecureInput::new().control_style(ControlStyle::Native))
            .child(TextArea::new().borderless())
            .into()
    }));
    let mut driver = driver(app);
    let field_of = |driver: &aluminium_macos::MacosTestDriver, kind| {
        driver
            .view(only(driver, kind))
            .unwrap()
            .downcast::<NSTextField>()
            .expect("a text field")
    };
    let area = only(&driver, WidgetKind::TextArea);
    let check = |driver: &aluminium_macos::MacosTestDriver, plain: bool, step: &str| {
        let title = field_of(driver, WidgetKind::TextInput);
        assert_eq!(title.isBezeled(), !plain, "{step}: bezel");
        assert!(!title.isBordered(), "{step}: no square border either");
        assert_eq!(title.drawsBackground(), !plain, "{step}: background");
        assert_eq!(
            title.focusRingType() == NSFocusRingType::None,
            plain,
            "{step}: focus ring"
        );
        let scroll = driver
            .view(area)
            .unwrap()
            .downcast::<NSScrollView>()
            .expect("a scroll view");
        let border = if plain {
            NSBorderType::NoBorder
        } else {
            NSBorderType::BezelBorder
        };
        assert_eq!(scroll.borderType(), border, "{step}: text area border");
        assert_eq!(scroll.drawsBackground(), !plain, "{step}");
        let text = scroll
            .documentView()
            .and_then(|v| v.downcast::<NSTextView>().ok())
            .expect("a text view");
        assert_eq!(
            text.drawsBackground(),
            !plain,
            "{step}: text view background"
        );
    };
    check(&driver, true, "built borderless");
    let secret = field_of(&driver, WidgetKind::SecureInput);
    assert!(
        secret.isBezeled(),
        "a field without the prop keeps its bezel"
    );
    assert!(secret.drawsBackground());

    let title = only(&driver, WidgetKind::TextInput);
    driver.apply(vec![
        Mutation::SetProp {
            id: title,
            prop: Prop::Borderless(false),
        },
        Mutation::SetProp {
            id: area,
            prop: Prop::Borderless(false),
        },
    ]);
    driver.pump(SETTLE);
    check(&driver, false, "turned off");
}

/// A surface whose paint changes decides again whether the editors in it
/// draw a frame (field chrome or not, `refresh_field_chrome`); a
/// borderless editor draws none either way.
fn a_surface_change_never_frames_a_borderless_editor() {
    let app = App::new().window(Window::new("Plain", || {
        Column::new()
            .child(
                Surface::new().padding(8.0).child(
                    TextInput::new()
                        .borderless()
                        .control_style(ControlStyle::Native),
                ),
            )
            .into()
    }));
    let mut driver = driver(app);
    let surface = only(&driver, WidgetKind::Surface);
    let field = || {
        driver
            .view(only(&driver, WidgetKind::TextInput))
            .unwrap()
            .downcast::<NSTextField>()
            .expect("a text field")
    };
    assert!(!field().isBezeled(), "built borderless");
    driver.apply(vec![Mutation::SetProp {
        id: surface,
        prop: Prop::Background(Rgba::rgb(240, 240, 240).into()),
    }]);
    driver.pump(SETTLE);
    let field = driver
        .view(only(&driver, WidgetKind::TextInput))
        .unwrap()
        .downcast::<NSTextField>()
        .expect("a text field");
    assert!(
        !field.isBezeled(),
        "still borderless after the surface changed"
    );
    assert!(!field.drawsBackground());
}
