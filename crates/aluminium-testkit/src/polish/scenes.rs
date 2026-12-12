//! Reference scenes for the polish assertions: small windows built only
//! from layout primitives, controls and spacing tokens, tagged as the
//! components of WS-10 will tag theirs. Each passes every assertion under
//! every [`Preset`](super::Preset) (`tests/polish.rs`), and each seeded
//! fault in that test changes one thing in one of them.
//!
//! The forms here are hand-built (a row of label and control per field)
//! because `Form` arrives with WS-10 Phase A and `Grid` with WS-9 Phase B;
//! the label column's width is computed from the widest label, as a grid
//! would.

use super::{measure, tag};
use aluminium_core::components::PageProps;
use aluminium_core::prelude::*;
use aluminium_core::theme::{ButtonOrder, LabelAlignment};
use aluminium_core::{ButtonRole, TextAlign, TextStyle};

/// The window size every scene is checked at.
pub const SIZE: (f32, f32) = (480.0, 360.0);

/// A deliberate defect a scene can carry, for the tests that prove each
/// assertion catches its fault.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Fault {
    #[default]
    None,
    /// One gap of `n` points that is not on the scale (`spacing_on_scale`).
    OffScaleGap(u8),
    /// The page margin replaced by a literal (`window_margin`).
    LiteralMargin,
    /// One form label 2pt narrower than the label column
    /// (`form_columns_align`).
    MisalignedLabel,
    /// One stack item pushed 3pt in (`leading_edges_align`).
    IndentedItem,
    /// A label given a fixed width too narrow for its text
    /// (`no_clipped_text`).
    NarrowLabel,
    /// A button given an explicit height of 12 (`hit_targets`).
    TinyButton,
    /// The dialog's default and cancel buttons swapped (`button_order`).
    SwappedButtons,
    /// The dialog without a cancel role (`button_order`).
    NoCancel,
    /// The title in a light grey on the window background (`contrast`).
    FaintText,
    /// One grouped row's label inset 2pt more than the others
    /// (`form_columns_align`, grouped style).
    MisalignedRowLabel,
    /// The page margin one point wider than the theme's: the visual
    /// tolerance's calibration change (`tests/visual.rs --tune`).
    OnePointPadding,
    /// One stacked field's control pushed 2pt in from its label's edge
    /// (`form_columns_align`, stacked style).
    StackedControlOffset,
    /// The grouped section's row insets replaced by a literal 7pt
    /// (`spacing_on_scale`, inset in a tagged container).
    OffScaleInset,
}

/// The fields of the settings form: `(label, placeholder)`.
const FIELDS: [(&str, &str); 3] = [
    ("Name", "Ada Lovelace"),
    ("Email address", "ada@example.com"),
    ("Website", "https://example.com"),
];

/// A settings page: a title, a column form of three text fields, a check
/// box and help text, inside a [`Page`]. Tags: `page.content` on every
/// top-level widget, `form.label:prefs` and `form.control:prefs`.
pub fn settings(fault: Fault) -> impl Fn() -> View + Clone + 'static {
    move || {
        let handle = use_theme();
        let theme = handle.get();
        let trailing = theme.idiom.label_alignment == LabelAlignment::Trailing;
        // The body font in scope (the platform's, through the type scale),
        // which unstyled labels are measured at.
        let body = TextStyle {
            size: handle.type_style(TextRole::Body).size,
            ..TextStyle::default()
        };
        // The label column is as wide as the widest label plus the label
        // cell's chrome (what a grid's auto column gives).
        let widest = FIELDS
            .iter()
            .map(|(label, _)| measure(label, &body, None).width)
            .fold(0.0f32, f32::max);
        let column = widest + LABEL_CHROME;
        let mut form = VStack::new();
        if let Fault::OffScaleGap(n) = fault {
            form = form.spacing(f32::from(n));
        }
        for (i, (label, placeholder)) in FIELDS.iter().enumerate() {
            let narrow = fault == Fault::MisalignedLabel && i == 2;
            let label = Text::new(*label)
                .align_text(if trailing {
                    TextAlign::End
                } else {
                    TextAlign::Start
                })
                .width(if narrow { column - 2.0 } else { column })
                .test_id(format!("page.content {}", tag("form.label", "prefs")));
            let field = TextInput::new()
                .placeholder(*placeholder)
                .grow()
                .test_id(format!("page.content {}", tag("form.control", "prefs")));
            form = form.child(
                HStack::new()
                    .spacing(Space::Related)
                    .child(label)
                    .child(field),
            );
        }
        let help = Text::new("Your address is never shown to other people.")
            .wrap()
            .test_id("page.content form.help:prefs");
        let help = help.color(ColorToken::SecondaryLabel);
        let title = Text::new("Account")
            .text_style(TextRole::Title2)
            .test_id("page.content page.title");
        let title = if fault == Fault::FaintText {
            title.color(aluminium_core::Rgba::rgb(200, 200, 200))
        } else {
            title
        };
        let title = if fault == Fault::NarrowLabel {
            title.width(30.0)
        } else {
            title
        };
        let page = match fault {
            Fault::LiteralMargin => {
                let mut props = PageProps::default();
                props.margin = Insets::all(16.0);
                Page::with_props(props)
            }
            Fault::OnePointPadding => {
                let mut props = PageProps::default();
                props.margin = Insets::all(theme.space(Space::WindowMargin) + 1.0);
                Page::with_props(props)
            }
            _ => Page::new(),
        };
        page.child(title)
            .child(form)
            .child(Checkbox::new("Send me product news").test_id("page.content form.control:news"))
            .child(help)
            .into()
    }
}

/// The horizontal chrome of a label cell in the core's default metrics.
const LABEL_CHROME: f32 = 4.0;

/// A confirmation dialog: a message and two buttons in the idiom's order
/// at the trailing end. Tags: `page.content`, `dialog.button:confirm`.
pub fn confirm(fault: Fault) -> impl Fn() -> View + Clone + 'static {
    move || {
        let theme = use_theme().get();
        let cancel_role = if fault == Fault::NoCancel {
            ButtonRole::Normal
        } else {
            ButtonRole::Cancel
        };
        let tag = format!("page.content {}", tag("dialog.button", "confirm"));
        let cancel = Button::new("Cancel").role(cancel_role).test_id(tag.clone());
        let ok = Button::new("Delete Draft")
            .role(ButtonRole::Default)
            .test_id(tag);
        let ok = if fault == Fault::TinyButton {
            ok.height(12.0)
        } else {
            ok
        };
        let default_trailing = theme.idiom.button_order == ButtonOrder::DefaultTrailing;
        let (first, second) = if default_trailing != (fault == Fault::SwappedButtons) {
            (View::from(cancel), View::from(ok))
        } else {
            (View::from(ok), View::from(cancel))
        };
        Page::new()
            .child(
                Text::new("Delete the draft? You cannot undo this.")
                    .wrap()
                    .test_id("page.content dialog.message"),
            )
            .child(Spacer::new())
            .child(
                HStack::new()
                    .spacing(Space::Button)
                    .justify(Justify::End)
                    .child(first)
                    .child(second),
            )
            .into()
    }
}

/// A vertical stack of mixed controls sharing a leading edge. Tags:
/// `page.content`, `vstack.item:stack`.
pub fn stack(fault: Fault) -> impl Fn() -> View + Clone + 'static {
    move || {
        let tag = format!("page.content {}", tag("vstack.item", "stack"));
        let indented = |v: Text| {
            if fault == Fault::IndentedItem {
                v.margin(Insets {
                    left: 3.0.into(),
                    ..Insets::all(0.0)
                })
            } else {
                v
            }
        };
        Page::new()
            .child(
                VStack::new()
                    .align(Align::Start)
                    .child(indented(Text::new("Notifications").test_id(tag.clone())))
                    .child(Checkbox::new("Show previews").test_id(tag.clone()))
                    .child(Switch::new().test_id(tag.clone()))
                    .child(Button::new("Reset to Defaults").test_id(tag.clone())),
            )
            .into()
    }
}

/// A grouped form: each field is a row (a surface with the control
/// background) holding its label at the leading row inset and its control
/// at the trailing one. Tags: `page.content` on the rows,
/// `form.row:general`, `form.label:general`, `form.control:general`.
pub fn grouped(fault: Fault) -> impl Fn() -> View + Clone + 'static {
    move || {
        let rows = [("Show sidebar", true), ("Open new windows in tabs", false)];
        let mut group = VStack::new().spacing(Space::Xxs);
        for (i, (label, on)) in rows.into_iter().enumerate() {
            let inset = Insets::symmetric(Space::RowInsetHorizontal, Space::RowInsetVertical);
            let label = Text::new(label)
                .grow()
                .test_id(tag("form.label", "general"));
            // The seeded defect, a literal on purpose.
            let label = if fault == Fault::MisalignedRowLabel && i == 1 {
                label.margin(Insets {
                    left: 2.0.into(),
                    ..Insets::all(0.0)
                })
            } else {
                label
            };
            group = group.child(
                Surface::new()
                    .background(ColorToken::ControlBackground)
                    .padding(inset)
                    .test_id(format!("page.content {}", tag("form.row", "general")))
                    .child(
                        HStack::new().child(label).child(
                            Switch::new()
                                .checked(move || on)
                                .test_id(tag("form.control", "general")),
                        ),
                    ),
            );
        }
        Page::new().child(group).into()
    }
}

/// A stacked form as the content components build it (`Form` with
/// `FormStyle::Stacked`, WS-10A): each label above its control, with the
/// components' own ungrouped tags `form.label` and `form.control`.
pub fn content_stacked(fault: Fault) -> impl Fn() -> View + Clone + 'static {
    move || {
        let mut form = VStack::new().spacing(Space::Related).align(Align::Stretch);
        for (i, (label, placeholder)) in FIELDS.into_iter().enumerate() {
            let control = TextInput::new()
                .placeholder(placeholder)
                .test_id("form.control");
            // The seeded defect, a literal on purpose.
            let control = if fault == Fault::StackedControlOffset && i == 1 {
                control.margin(Insets {
                    left: 2.0.into(),
                    ..Insets::all(0.0)
                })
            } else {
                control
            };
            form = form.child(
                VStack::new()
                    .spacing(Space::Xxs)
                    .align(Align::Stretch)
                    .child(Text::new(label).test_id("form.label"))
                    .child(control),
            );
        }
        Page::new().child(form).into()
    }
}

/// A grouped form section as the content components build it
/// (`FormStyle::Grouped`): the rows sit directly on one painted surface
/// tagged `form.group`, each label at the leading row inset and each
/// control at the trailing one.
pub fn content_grouped(fault: Fault) -> impl Fn() -> View + Clone + 'static {
    move || {
        let rows = [("Show sidebar", true), ("Open new windows in tabs", false)];
        let mut section = VStack::new().spacing(Space::Related);
        for (label, on) in rows {
            section = section.child(
                HStack::new()
                    .child(Text::new(label).grow().test_id("form.label"))
                    .child(Switch::new().checked(move || on).test_id("form.control")),
            );
        }
        let inset = if fault == Fault::OffScaleInset {
            // The seeded defect, a literal on purpose.
            Insets::all(7.0)
        } else {
            Insets::symmetric(Space::RowInsetHorizontal, Space::RowInsetVertical)
        };
        Page::new()
            .child(
                Surface::new()
                    .background(ColorToken::ControlBackground)
                    .padding(inset)
                    .test_id("form.group")
                    .child(section),
            )
            .into()
    }
}
