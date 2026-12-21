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

use super::{measure, tag, Command, MountOptions};
use aluminium_core::components::PageProps;
use aluminium_core::prelude::*;
use aluminium_core::theme::{ButtonOrder, FormStyle, LabelAlignment};
use aluminium_core::{ButtonRole, Icon, TextAlign, TextStyle};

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
    /// One stacked field's label pushed 2pt in from its control's edge
    /// (`form_columns_align`, stacked style; WS-10A's
    /// `a_misaligned_label_fails_form_columns_align`).
    StackedLabelOffset,
    /// The title one point narrower than its text (`no_clipped_text`;
    /// WS-10A's `a_squeezed_label_fails_no_clipped_text`).
    SqueezedLabel,
    /// Every label-to-field gap a literal 7pt (`spacing_on_scale`,
    /// horizontal; WS-10A's
    /// `an_off_scale_horizontal_gap_fails_spacing_on_scale`).
    OffScaleHorizontalGap,
    /// The wrapping help text given a fixed width narrower than its longest
    /// word (`no_clipped_text`; WS-10A's
    /// `a_word_wider_than_its_wrapped_frame_fails_no_clipped_text`).
    WordWiderThanWrap,
    /// One column label moved 2pt off the label column's edges while its
    /// field stays (`form_columns_align`; WS-10A's
    /// `a_misaligned_column_label_fails_form_columns_align`).
    ShiftedColumnLabel,
    /// One field's row aligned to the top instead of first baselines
    /// (`baselines_align`).
    MisalignedBaseline,
    /// The metric probe's stack laid out with an off-platform control gap
    /// (the group spacing, on the scale but not the platform's
    /// `Space::Control`) (`metric_matches_platform`).
    OffPlatformMetric,
    /// The rename command's only entry point, its context menu item,
    /// dropped (`command_reachability`).
    UnreachableCommand,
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
        let body = TextStyle::new(handle.type_style(TextRole::Body).size);
        // The label column is as wide as the widest label plus the label
        // cell's chrome (what a grid's auto column gives).
        let widest = FIELDS
            .iter()
            .map(|(label, _)| measure(theme.idiom.platform, label, &body, None).width)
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
            // The seeded defects, literals on purpose.
            let label = if fault == Fault::ShiftedColumnLabel && i == 2 {
                label.margin(Insets {
                    left: 2.0.into(),
                    right: (-2.0).into(),
                    ..Insets::all(0.0)
                })
            } else {
                label
            };
            let field = TextInput::new()
                .placeholder(*placeholder)
                .grow()
                .test_id(format!("page.content {}", tag("form.control", "prefs")));
            let mut row = HStack::new();
            row = if fault == Fault::OffScaleHorizontalGap {
                row.spacing(7.0)
            } else {
                row.spacing(Space::Related)
            };
            if fault == Fault::MisalignedBaseline && i == 1 {
                row = row.align(Align::Start);
            }
            form = form.child(row.child(label).child(field));
        }
        let help = Text::new("Your address is never shown to other people.")
            .wrap()
            .test_id("page.content form.help:prefs");
        let help = help.color(ColorToken::SecondaryLabel);
        let help = if fault == Fault::WordWiderThanWrap {
            // Narrower than "address" (a literal on purpose).
            help.width(30.0)
        } else {
            help
        };
        let title = Text::new("Account")
            .text_style(TextRole::Title2)
            .test_id("page.content page.title");
        let title = if fault == Fault::SqueezedLabel {
            let role = handle.type_style(TextRole::Title2);
            let mut style = TextStyle::new(role.size);
            style.weight = role.weight;
            style.family = role.family;
            // A point narrower than its text, so it clips under any
            // preset's label chrome (4 pt on macOS and GNOME, 2 on Windows).
            title.width(measure(theme.idiom.platform, "Account", &style, None).width - 1.0)
        } else {
            title
        };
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
            let text = Text::new(label).test_id("form.label");
            let text = if fault == Fault::StackedLabelOffset && i == 1 {
                text.margin(Insets {
                    left: 2.0.into(),
                    ..Insets::all(0.0)
                })
            } else {
                text
            };
            form = form.child(
                VStack::new()
                    .spacing(Space::Xxs)
                    .align(Align::Stretch)
                    .child(text)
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

/// A form built from the real content component (`Form` with
/// `FormStyle::Columns`, WS-10A), tagged by the component itself through
/// `.polish_tag`: a label column and a column of fields.
pub fn content_columns(_fault: Fault) -> impl Fn() -> View + Clone + 'static {
    move || {
        let mut form = Form::new().style(FormStyle::Columns);
        for (label, placeholder) in FIELDS {
            form = form.field(Field::new(label, move || {
                TextInput::new().placeholder(placeholder)
            }));
        }
        Page::new().child(form).into()
    }
}

/// Metric probes for `metric_matches_platform`: three labels in a `VStack`
/// left at its default gap (`Space::Control`, tagged `metric.control`)
/// and a text field left at its default height (`metric.control_height`).
pub fn metrics(fault: Fault) -> impl Fn() -> View + Clone + 'static {
    move || {
        let probe = VStack::new()
            .align(Align::Start)
            .child(Text::new("Sidebar").test_id("page.content metric.control:stack"))
            .child(Text::new("Toolbar").test_id("page.content metric.control:stack"))
            .child(Text::new("Status bar").test_id("page.content metric.control:stack"));
        let probe: View = if fault == Fault::OffPlatformMetric {
            // The seeded defect: a theme whose control gap is not the
            // platform's (the group spacing, still on the scale).
            ThemeScope::modify(|t| t.layout.control = t.layout.group, probe).into()
        } else {
            probe.into()
        };
        Page::new()
            .child(probe)
            .child(
                TextInput::new()
                    .placeholder("Search")
                    .test_id("page.content metric.control_height"),
            )
            .into()
    }
}

/// A drafts window whose commands are spread over the menu bar, the
/// toolbar and a context menu: the view. Mount it with
/// [`commands_options`], which adds the chrome and declares the commands.
pub fn commands(fault: Fault) -> impl Fn() -> View + Clone + 'static {
    move || {
        let draft = Text::new("Quarterly report")
            .test_id("page.content")
            .context_menu(move || {
                let menu = Menu::new("").item(MenuItem::new("Duplicate", || {}));
                if fault == Fault::UnreachableCommand {
                    menu
                } else {
                    menu.item(MenuItem::new("Rename", || {}))
                }
            });
        Page::new()
            .child(
                Text::new("Drafts")
                    .text_style(TextRole::Title2)
                    .test_id("page.content page.title"),
            )
            .child(draft)
            .into()
    }
}

/// [`commands`]' chrome and declared commands: New Draft (in the Draft
/// menu, with its shortcut, and the toolbar), Share (toolbar only), Delete
/// Draft (menu only), Rename (context menu only) and Copy (the standard
/// Edit menu's role).
pub fn commands_options(_fault: Fault, options: MountOptions) -> MountOptions {
    let new_draft = Shortcut::primary('n');
    options
        .menu_bar(move || {
            MenuBar::new().menu(Menu::standard_edit()).menu(
                Menu::new("Draft")
                    .item(MenuItem::new("New Draft", || {}).shortcut(new_draft))
                    .item(MenuItem::new("Delete Draft", || {})),
            )
        })
        .toolbar(|| {
            Toolbar::new()
                .item(ToolbarItem::button("New Draft").icon(Icon::Add))
                .item(ToolbarItem::flexible_space())
                .item(ToolbarItem::button("Share").icon(Icon::Share))
        })
        .commands([
            Command::new("New Draft").shortcut(new_draft),
            Command::new("Share"),
            Command::new("Delete Draft"),
            Command::new("Rename"),
            Command::role(MenuRole::Copy),
        ])
}
