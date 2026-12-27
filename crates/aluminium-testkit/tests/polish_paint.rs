//! POL-2: the shared faults behind the Windows and GNOME polish audit
//! (`docs/design/reviews/polish-non-mac.md`), each as a fixture with
//! numbers written by hand, beside a deliberately broken one its check
//! must refuse. The checks are `polish::paint`'s.

use aluminium_core::components::content::ListStyle;
use aluminium_core::components::shell::{AlertAction, Dialog};
use aluminium_core::controls::{SearchField, Segmented};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::metrics::{ControlMetrics, ScrollMetrics};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{CornerRadii, NativeParent, PointerButton, SystemColor, TextStyle};
use aluminium_core::theme::{self, DesignKit, LayoutMetrics, Platform};
use aluminium_core::{
    App, Appearance, Capabilities, PlatformMetrics, Rect, UiCore, WidgetId, WidgetKind, Window,
    WindowId,
};
use aluminium_testkit::polish::paint::*;
use aluminium_testkit::polish::{Preset, PresetMetrics, Violation};
use std::cell::Cell;
use std::rc::Rc;

const W: WindowId = WindowId(1);
/// Fluent's ring: a 2-point stroke and a 1-point keyline inside it.
const FLUENT_RING: f32 = 3.0;
/// Adwaita's, and the colour of a GTK outline: 2 points.
const ADWAITA_RING: f32 = 2.0;
/// Win32's expanded thumb (6), its inset (2) and a point beside it.
const THUMB: f32 = 9.0;
/// A regular `GtkSpinButton`: its value, − and +.
const SPIN: f32 = 143.0;

/// A preset's metrics, with what a backend measures of its own.
struct Metrics {
    preset: PresetMetrics,
    scroll: ScrollMetrics,
    spin: f32,
}

impl PlatformMetrics for Metrics {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        let m = self.preset.control_metrics(kind, size);
        match kind {
            WidgetKind::NumberInput if self.spin > 0.0 => {
                let height = m.min_size.map_or(0.0, |s| s.height);
                m.with_min_size(self.spin, height)
            }
            _ => m,
        }
    }
    fn body_font(&self) -> TextStyle {
        self.preset.body_font()
    }
    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        self.preset.system_color(color, appearance)
    }
    fn platform(&self) -> Platform {
        self.preset.platform()
    }
    fn layout_metrics(&self) -> LayoutMetrics {
        self.preset.layout_metrics()
    }
    fn scroll_metrics(&self) -> ScrollMetrics {
        self.scroll
    }
}

fn metrics(preset: Preset) -> Metrics {
    Metrics {
        preset: PresetMetrics::new(preset),
        scroll: ScrollMetrics::OVERLAY,
        spin: 0.0,
    }
}

fn mount(
    metrics: Metrics,
    theme: Theme,
    size: (f32, f32),
    view: impl Fn() -> View + 'static,
) -> HeadlessUi {
    let able = aluminium_core::headless::headless_capabilities();
    mount_with(able, metrics, theme, size, view)
}

fn mount_with(
    able: Capabilities,
    metrics: Metrics,
    theme: Theme,
    size: (f32, f32),
    view: impl Fn() -> View + 'static,
) -> HeadlessUi {
    let window = Window::new("t", view).size(size.0, size.1);
    let core = UiCore::new(App::new().theme(theme).window(window));
    core.set_metrics(metrics);
    let mut ui = HeadlessUi::from_core(core, able);
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    ui
}

fn on(preset: Preset, view: impl Fn() -> View + 'static) -> HeadlessUi {
    mount(metrics(preset), preset.theme(), (500.0, 400.0), view)
}

#[track_caller]
fn holds(name: &str, found: Vec<Violation>) {
    assert!(found.is_empty(), "{name}: {found:#?}");
}

#[track_caller]
fn refused(name: &str, found: Vec<Violation>) {
    assert!(!found.is_empty(), "{name}: the broken fixture passed");
}

fn id(ui: &HeadlessUi, test_id: &str) -> WidgetId {
    ui.find_by_test_id(test_id)
        .unwrap_or_else(|| panic!("no {test_id}"))
}

fn child_at(ui: &HeadlessUi, parent: WidgetId, index: usize) -> WidgetId {
    ui.native_children(NativeParent::SurfaceContent(parent))[index]
}

// ---------------------------------------------------------------------------
// G1: a dialog gives its cue to a control

/// Open the dialog `dialog` builds from a button, on `preset`.
fn opened(preset: Preset, dialog: impl Fn() -> Dialog + Clone + 'static) -> HeadlessUi {
    let mut ui = on(preset, move || {
        let dialog = dialog.clone();
        Column::new()
            .child(Button::new("Open").on_click(move || {
                dialog().show();
            }))
            .into()
    });
    ui.click("Open");
    ui
}

fn rename(content: impl Fn() -> View + 'static) -> Dialog {
    Dialog::new("Rename", content)
        .action(AlertAction::cancel())
        .action(AlertAction::default("Rename"))
}

#[test]
fn a_dialog_focuses_its_first_control_not_its_panel() {
    for preset in [Preset::Windows, Preset::Gnome] {
        let ui = opened(preset, || {
            rename(|| {
                Column::new()
                    .child(Text::new("A new name"))
                    .child(TextInput::new().enabled(false).test_id("locked"))
                    .child(TextInput::new().test_id("name"))
                    .into()
            })
        });
        holds("dialog", focus_is_on_a_control(&ui, W));
        assert_eq!(ui.focused(), Some(id(&ui, "name")), "{preset}");
    }
}

/// With nothing to operate in its content, on the button Return chooses,
/// so that Return does what it did.
#[test]
fn a_dialog_of_text_focuses_the_button_return_chooses() {
    for preset in [Preset::Windows, Preset::Gnome] {
        let ui = opened(preset, || rename(|| Text::new("Sure?").into()));
        let focused = ui.focused().expect("a focus");
        assert_eq!(ui.widget(focused).text, "Rename", "{preset}");
        // No default action: Return has the cancel action.
        let ui = opened(preset, || {
            Dialog::new("Info", || Text::new("Done."))
                .action(AlertAction::new(
                    "More",
                    aluminium_core::components::shell::ActionRole::Alternate,
                ))
                .action(AlertAction::cancel())
        });
        let focused = ui.focused().expect("a focus");
        assert_eq!(ui.widget(focused).text, "Cancel", "{preset}");
    }
}

/// With nothing to operate at all the panel keeps the focus: there is
/// nothing else to point at.
#[test]
fn a_dialog_with_nothing_to_operate_keeps_the_focus_on_its_panel() {
    for preset in Preset::ALL {
        let ui = opened(preset, || Dialog::new("Info", || Text::new("Done.")));
        holds("empty", focus_is_on_a_control(&ui, W));
        let focused = ui.widget(ui.focused().expect("a focus"));
        assert_eq!(focused.a11y_label.as_deref(), Some("Info"), "{preset}");
    }
}

/// `.autofocus()` in the content wins over the dialog's order, on every
/// platform.
#[test]
fn autofocus_in_a_dialog_wins_everywhere() {
    for preset in Preset::ALL {
        let ui = opened(preset, || {
            rename(|| {
                Column::new()
                    .child(TextInput::new().test_id("first"))
                    .child(TextInput::new().test_id("second").autofocus())
                    .into()
            })
        });
        assert_eq!(ui.focused(), Some(id(&ui, "second")), "{preset}");
    }
}

/// macOS without `.autofocus()`: as before, the panel.
#[test]
fn a_macos_dialog_keeps_the_focus_on_its_panel() {
    let ui = opened(Preset::MacOS, || {
        rename(|| TextInput::new().test_id("name").into())
    });
    let panel = ui.widget(ui.focused().expect("a focus"));
    assert_eq!(panel.a11y_label.as_deref(), Some("Rename"));
    assert!(panel.focusable);
}

/// Tab in the dialog never lands on the panel, and closing it puts the
/// focus back.
#[test]
fn tab_in_a_dialog_visits_its_controls_only() {
    for preset in [Preset::Windows, Preset::Gnome] {
        let mut ui = opened(preset, || {
            rename(|| TextInput::new().test_id("name").into())
        });
        for forward in [true, true, true, true, true, false, false, false] {
            ui.tab(W, forward);
            holds("tab", focus_is_on_a_control(&ui, W));
        }
    }
}

#[test]
fn a_focused_panel_of_controls_is_refused() {
    let ui = on(Preset::Gnome, || {
        Surface::new()
            .focusable(true)
            .autofocus()
            .child(Button::new("OK"))
            .into()
    });
    refused("panel", focus_is_on_a_control(&ui, W));
}

// ---------------------------------------------------------------------------
// W1: the selection marker and the ring

fn rows() -> List<u32, u32> {
    let selected = signal(Some(1u32));
    List::new(
        || vec![0u32, 1, 2],
        |i| *i,
        |i| ListRow::new(format!("Row {i}")),
    )
    .selection(selected)
    .label("Rows")
}

/// The row named `name`.
fn row(ui: &HeadlessUi, name: &str) -> WidgetId {
    *ui.widgets
        .iter()
        .find(|(_, w)| {
            w.a11y_role == Some(AccessibilityRole::ListItem)
                && w.a11y_label.as_deref() == Some(name)
        })
        .expect("the row")
        .0
}

#[test]
fn a_selected_rows_marker_leaves_the_ring_whole() {
    for style in [ListStyle::Plain, ListStyle::Pane, ListStyle::Sidebar] {
        let ui = on(Preset::Windows, move || rows().style(style).into());
        let row = row(&ui, "Row 1");
        let marked = ui
            .native_children(NativeParent::SurfaceContent(row))
            .into_iter()
            .any(|id| (ui.widget(id).frame.width, ui.widget(id).frame.height) == (3.0, 16.0));
        assert!(marked, "{style:?}: a selected Fluent row has its marker");
        holds(
            "marker",
            focus_ring_is_whole(&ui, W, row, FLUENT_RING, None),
        );
    }
}

/// A row's text starts 12 points in on Windows, 6 past the marker. The
/// others have none and keep GNOME's 6 and macOS's 8.
#[test]
fn a_rows_text_keeps_clear_of_the_marker() {
    for (preset, inset) in [
        (Preset::Windows, 12.0),
        (Preset::Gnome, 6.0),
        (Preset::MacOS, 8.0),
    ] {
        for style in [ListStyle::Plain, ListStyle::Pane, ListStyle::Sidebar] {
            let ui = on(preset, move || rows().style(style).into());
            let row = ui.absolute_frame(row(&ui, "Row 1"));
            let title = ui.absolute_frame(ui.find_by_text("Row 1").expect("the title"));
            assert_eq!(title.x - row.x, inset, "{preset} {style:?}");
        }
        assert_eq!(theme::row_inset(&preset.theme(), false), inset);
        assert_eq!(theme::row_inset(&preset.theme(), true), inset);
    }
}

/// The override: a theme's own row padding, on every platform.
#[test]
fn a_themes_own_row_padding_wins() {
    for preset in Preset::ALL {
        let mut own = preset.theme();
        own.components.list_row.rest = own.components.list_row.rest.padding((20.0, 4.0));
        assert_eq!(theme::row_inset(&own, false), 20.0);
        let ui = mount(metrics(preset), own, (500.0, 400.0), || rows().into());
        let row = ui.absolute_frame(row(&ui, "Row 1"));
        let title = ui.absolute_frame(ui.find_by_text("Row 1").expect("the title"));
        assert_eq!(title.x - row.x, 20.0, "{preset}");
    }
}

/// On Windows a section's caption starts where its rows' icons do.
#[test]
fn a_sidebars_captions_line_up_with_its_rows() {
    use aluminium_core::components::shell::{Sidebar, SidebarItem, SidebarSection};
    let ui = on(Preset::Windows, || {
        Sidebar::new(signal(Some(0u32)))
            .section(
                SidebarSection::new("Library")
                    .item(SidebarItem::new(0u32, "Work"))
                    .item(SidebarItem::new(1, "Home")),
            )
            .into()
    });
    let x = |text: &str| ui.absolute_frame(ui.find_by_text(text).expect(text)).x;
    assert_eq!(x("Library"), x("Work"));
}

/// One ring: round the list's one selected row while all of it shows, else
/// round the list.
#[test]
fn a_focused_list_shows_its_focus_once() {
    let selected = signal(None::<u32>);
    let mut ui = on(Preset::Windows, move || {
        List::new(
            || (0u32..40).collect::<Vec<_>>(),
            |i| *i,
            |i| ListRow::new(format!("Row {i}")),
        )
        .selection(selected)
        .label("Rows")
        .into()
    });
    assert_eq!(ui.focus_visual(), None, "nothing has the focus");
    let list = *ui
        .widgets
        .iter()
        .find(|(_, w)| w.a11y_role == Some(AccessibilityRole::List))
        .expect("the list")
        .0;
    ui.focus(list);
    assert_eq!(ui.focus_visual(), Some(list), "no row selected");
    selected.set(Some(1));
    ui.flush();
    assert_eq!(ui.focus_visual(), Some(row(&ui, "Row 1")));
    // Row 39 is below the window's edge until the list scrolls to it.
    selected.set(Some(39));
    ui.flush();
    let last = row(&ui, "Row 39");
    let f = ui.absolute_frame(last);
    let shown = f.y >= 0.0 && f.y + f.height <= 400.0;
    assert_eq!(ui.focus_visual(), Some(if shown { last } else { list }));
    selected.set(Some(1));
    ui.flush();
    ui.resize(W, 500.0, 60.0);
    assert_eq!(ui.focus_visual(), Some(list), "the row is cut off");
}

/// The audit's fault: a 3 × 16 marker at the row's edge.
fn marked_row(at: f32) -> HeadlessUi {
    on(Preset::Windows, move || {
        Surface::new()
            .height(36.0)
            .justify(Justify::Center)
            .test_id("row")
            .child(
                Row::new().padding((at, 0.0)).child(
                    Surface::new()
                        .width(3.0)
                        .height(16.0)
                        .background(Rgba::rgb(0, 0, 0)),
                ),
            )
            .into()
    })
}

#[test]
fn a_marker_on_the_ring_is_refused() {
    for (at, whole) in [(0.0, false), (2.0, false), (3.0, true)] {
        let ui = marked_row(at);
        let found = focus_ring_is_whole(&ui, W, id(&ui, "row"), FLUENT_RING, None);
        assert_eq!(found.is_empty(), whole, "marker at {at}: {found:?}");
    }
    // A thumb over the trailing edge, and a scroll view that cuts it.
    let ui = marked_row(3.0);
    let thumb = Rect::new(495.0, 0.0, 3.0, 24.0);
    refused(
        "thumb",
        focus_ring_is_whole(&ui, W, id(&ui, "row"), FLUENT_RING, Some(thumb)),
    );
    let ui = on(Preset::Gnome, || {
        Scroll::new(Surface::new().min_height(900.0).test_id("tall")).into()
    });
    refused(
        "cut",
        focus_ring_is_whole(&ui, W, id(&ui, "tall"), ADWAITA_RING, None),
    );
}

// ---------------------------------------------------------------------------
// W4: the selected segment follows its track

fn segmented(ui: &HeadlessUi) -> (WidgetId, Vec<WidgetId>) {
    let track = id(ui, "view");
    let chips = ui.native_children(NativeParent::SurfaceContent(track));
    assert_eq!(chips.len(), 3);
    (track, chips)
}

/// What the user presses is as high as the track, and so no lower than the
/// platform's controls; a press on the track's edge picks the segment.
#[test]
fn a_segments_target_is_as_high_as_its_track() {
    for (preset, least) in [(Preset::Windows, 32.0), (Preset::Gnome, 34.0)] {
        let view = signal(0usize);
        let mut ui = on(preset, move || {
            Column::new()
                .align(Align::Start)
                .child(
                    Segmented::new(["Day", "Week", "Month"])
                        .bind(view)
                        .test_id("view"),
                )
                .into()
        });
        let (track, chips) = segmented(&ui);
        let t = ui.absolute_frame(track);
        for (i, &chip) in chips.iter().enumerate() {
            let f = ui.absolute_frame(chip);
            assert_eq!((f.y, f.height), (t.y + 2.0, t.height - 4.0), "{preset}");
            assert!(t.height >= least, "{preset}: {t:?}");
            let press = |ui: &mut HeadlessUi, from: (f32, f32), to: (f32, f32)| {
                view.set((i + 1) % 3);
                ui.flush();
                ui.pointer_down(W, from.0, from.1, PointerButton::Primary);
                ui.pointer_up(W, to.0, to.1, PointerButton::Primary);
                view.get()
            };
            let x = f.x + f.width / 2.0;
            for y in [t.y, t.y + 1.0, t.y + t.height / 2.0, t.y + t.height - 1.0] {
                assert_eq!(press(&mut ui, (x, y), (x, y)), i, "{preset} at {y}");
            }
            // One target: into the padding from the segment, and back.
            for (from, to) in [(t.y + 3.0, t.y + 1.0), (t.y + 1.0, t.y + 3.0)] {
                assert_eq!(
                    press(&mut ui, (x, from), (x, to)),
                    i,
                    "{preset} {from} to {to}"
                );
            }
            // Into the next segment, from either: no click.
            let next = &chips[(i + 1) % 3];
            let beside = ui.absolute_frame(*next);
            for from in [t.y + 1.0, t.y + 3.0] {
                for to in [t.y + 1.0, t.y + 3.0] {
                    let to = (beside.x + beside.width / 2.0, to);
                    assert_eq!(
                        press(&mut ui, (x, from), to),
                        (i + 1) % 3,
                        "{preset}: selected before, and still"
                    );
                }
            }
            // Let go elsewhere, it is no click.
            let other = (i + 1) % 3;
            let below = (x, t.y + t.height + 5.0);
            assert_eq!(press(&mut ui, (x, t.y + 1.0), below), other, "{preset}");
        }
    }
}

#[test]
fn segments_fill_their_track_and_follow_its_ends() {
    let themes = [
        ("fluent", Preset::Windows, Theme::fluent()),
        ("adwaita", Preset::Gnome, Theme::adwaita()),
        ("macos", Preset::MacOS, Theme::macos()),
        ("sorbet", Preset::Windows, DesignKit::sorbet().build()),
        ("paper", Preset::Gnome, DesignKit::paper().build()),
        ("graphite", Preset::Windows, DesignKit::graphite().build()),
    ];
    for (name, preset, theme) in themes {
        for size in [ControlSize::Small, ControlSize::Regular, ControlSize::Large] {
            let ui = mount(metrics(preset), theme.clone(), (500.0, 200.0), move || {
                let view = signal(0usize);
                Column::new()
                    .align(Align::Start)
                    .child(
                        Segmented::new(["Day", "Week", "Month"])
                            .control_size(size)
                            .bind(view)
                            .test_id("view"),
                    )
                    .into()
            });
            let (track, segments) = segmented(&ui);
            let height = ui.widget(track).frame.height;
            for segment in &segments {
                let f = ui.widget(*segment).frame;
                assert_eq!(
                    (f.y, f.y + f.height),
                    (2.0, height - 2.0),
                    "{name} {size:?}: 2 points of track above and below"
                );
            }
            holds(name, corners_follow(&ui, track, segments[0], &Corner::LEFT));
            holds(
                name,
                corners_follow(&ui, track, segments[2], &Corner::RIGHT),
            );
        }
    }
}

/// By hand: Sorbet's capsule is 39 high, so 2 points in the segment is 35
/// high and 17.5 round; Fluent's 4 leaves 2; Paper is square.
#[test]
fn a_segments_radius_is_its_tracks_less_the_inset() {
    for (theme, height, radius) in [
        (DesignKit::sorbet().build(), 35.0, 17.5),
        (Theme::fluent(), 28.0, 2.0),
        (DesignKit::paper().build(), 26.0, 0.0),
    ] {
        let name = theme.name.clone();
        let ui = mount(metrics(Preset::Windows), theme, (500.0, 200.0), || {
            Column::new()
                .align(Align::Start)
                .child(
                    Segmented::new(["A", "B", "C"])
                        .bind(signal(0usize))
                        .test_id("view"),
                )
                .into()
        });
        let (_, segments) = segmented(&ui);
        let segment = ui.widget(segments[0]);
        assert_eq!(segment.frame.height, height, "{name}");
        assert_eq!(segment.corner_radius, radius, "{name}");
    }
}

/// The override: a theme that gives segments a radius keeps it.
#[test]
fn a_theme_can_give_segments_a_radius_of_its_own() {
    let mut theme = DesignKit::sorbet().build();
    theme.components.segment.rest = theme.components.segment.rest.radius(5.0);
    let ui = mount(metrics(Preset::Windows), theme, (500.0, 200.0), || {
        Segmented::new(["A", "B", "C"])
            .bind(signal(0usize))
            .test_id("view")
            .into()
    });
    let (track, segments) = segmented(&ui);
    assert_eq!(ui.widget(segments[0]).corner_radius, 5.0);
    refused(
        "own radius",
        corners_follow(&ui, track, segments[0], &Corner::LEFT),
    );
}

/// The audit's fault: a 40 × 24 segment, 6 round, in a 39-high capsule.
#[test]
fn a_squat_segment_in_a_capsule_is_refused() {
    let nested = |height: f32, top: f32, radius: f32| {
        let ui = on(Preset::Windows, move || {
            Surface::new()
                .test_id("track")
                .width(120.0)
                .height(39.0)
                .corner_radius(999.0)
                .padding((2.0, top))
                .align(Align::Start)
                .child(
                    Surface::new()
                        .width(40.0)
                        .height(height)
                        .corner_radius(radius),
                )
                .into()
        });
        let track = id(&ui, "track");
        corners_follow(&ui, track, child_at(&ui, track, 0), &Corner::LEFT)
    };
    refused("squat", nested(24.0, 7.5, 6.0));
    refused("tall but not round", nested(35.0, 2.0, 6.0));
    holds("concentric", nested(35.0, 2.0, 17.5));
}

// ---------------------------------------------------------------------------
// G3: a number input keeps its buttons

fn spinning(width: f32, view: impl Fn() -> View + 'static) -> HeadlessUi {
    let m = Metrics {
        spin: SPIN,
        ..metrics(Preset::Gnome)
    };
    mount(m, Theme::adwaita(), (width, 300.0), view)
}

fn hours() -> NumberInput {
    NumberInput::new(0.0, 23.0)
}

#[test]
fn a_number_input_is_never_narrower_than_its_parts() {
    let ui = spinning(600.0, || {
        Row::new()
            .align(Align::Center)
            .child(hours().width(72.0))
            .child(Text::new(":"))
            .child(hours().width(72.0))
            .into()
    });
    holds("two of 72", number_inputs_are_whole(&ui, W, SPIN));
    // A wider one is as wide as asked.
    let ui = spinning(600.0, || {
        Row::new().child(hours().width(180.0).test_id("n")).into()
    });
    assert_eq!(ui.widget(id(&ui, "n")).frame.width, 180.0);
}

/// In a themed field the frame round the editor takes its padding besides.
#[test]
fn a_themed_number_input_has_room_for_its_editors_parts() {
    let ui = spinning(600.0, || {
        ThemeScope::modify_with(
            |t| t.control_style = ControlStyle::Themed,
            || Row::new().child(hours().width(72.0)),
        )
        .into()
    });
    holds("themed", number_inputs_are_whole(&ui, W, SPIN));
}

/// A backend that measures the control on screen says what that one needs:
/// more digits, a larger font or the app's stylesheet make it wider.
#[test]
fn a_number_input_is_as_wide_as_the_backend_measured_it() {
    for style in [ControlStyle::Native, ControlStyle::Themed] {
        let mut ui = spinning(600.0, move || {
            ThemeScope::modify_with(
                move |t| t.control_style = style,
                || {
                    Row::new()
                        .child(hours().width(72.0).test_id("measured"))
                        .child(hours().width(72.0).test_id("other"))
                        .child(hours().min_width(50.0).width(50.0).test_id("own"))
                },
            )
            .into()
        });
        let ids = ["measured", "other", "own"].map(|name| id(&ui, name));
        let width = |ui: &HeadlessUi, i: usize| ui.widget(ids[i]).frame.width;
        let before = [0, 1, 2].map(|i| width(&ui, i));
        for i in [0, 2] {
            ui.core().set_number_input_min_width(ids[i], 200.0);
        }
        ui.flush();
        assert_eq!(width(&ui, 0), 200.0, "{style:?}: the editor");
        assert_eq!(width(&ui, 1), before[1], "{style:?}: only that one");
        if style == ControlStyle::Native {
            // (A themed one's is its frame's; the editor in it is cut.)
            assert_eq!(width(&ui, 2), before[2], "the app's own wins");
        }
        ui.core().set_number_input_min_width(ids[0], 90.0);
        ui.flush();
        assert!(width(&ui, 0) < 200.0, "{style:?}: and narrower again");
    }
}

#[test]
fn a_number_input_keeps_its_parts_in_a_narrow_row_or_form() {
    let ui = spinning(320.0, || {
        List::new(
            || vec![0u32],
            |i| *i,
            |_| {
                ListRow::new("A long title that leaves little room for what follows it")
                    .accessory(hours())
            },
        )
        .into()
    });
    holds("row", number_inputs_are_whole(&ui, W, SPIN));
    let ui = spinning(320.0, || {
        Form::new()
            .section(
                Section::untitled().field(Field::new("Every so many minutes or so", || {
                    hours().width(72.0)
                })),
            )
            .into()
    });
    holds("form", number_inputs_are_whole(&ui, W, SPIN));
}

/// Every way a layout gives a width comes to the same floor: a share of
/// the row, a list row's accessory with a width or in a line of its own,
/// and a grid's columns, which stack before two inputs overlap.
#[test]
fn a_number_inputs_floor_holds_in_every_layout() {
    use aluminium_core::components::{Grid, GridCollapse, GridColumn, GridItem};
    let share = || {
        Row::new()
            .width(300.0)
            .child(hours().width_percent(20.0))
            .into()
    };
    let accessory = |view: fn() -> View| {
        move || {
            List::new(
                || vec![0u32],
                |i| *i,
                move |_| ListRow::new("Remind me").accessory(view()),
            )
            .into()
        }
    };
    let one = accessory(|| hours().width(72.0).into());
    let two = accessory(|| {
        Row::new()
            .child(hours().width(72.0))
            .child(hours().width(72.0))
            .into()
    });
    let grid = || {
        Column::new()
            .width(200.0)
            .child(
                Grid::new()
                    .collapse(GridCollapse::Stack)
                    .columns([GridColumn::fill(), GridColumn::fill()])
                    .row([
                        GridItem::new(hours().width(72.0)),
                        GridItem::new(hours().width(72.0)),
                    ]),
            )
            .into()
    };
    type Case = (&'static str, f32, Box<dyn Fn() -> View>);
    let views: [Case; 5] = [
        ("share", 600.0, Box::new(share)),
        ("accessory", 600.0, Box::new(one)),
        ("narrow accessory", 200.0, Box::new(one)),
        ("two in an accessory", 320.0, Box::new(two)),
        ("grid", 600.0, Box::new(grid)),
    ];
    for (name, width, view) in views {
        let ui = spinning(width, view);
        holds(name, number_inputs_are_whole(&ui, W, SPIN));
        let inputs = ui.widgets.iter();
        let inputs = inputs.filter(|(_, w)| w.kind == WidgetKind::NumberInput);
        let frames: Vec<Rect> = inputs.map(|(id, _)| ui.absolute_frame(*id)).collect();
        assert!(!frames.is_empty(), "{name}");
        for f in &frames {
            // 200 is what the grid has; the others have the window.
            let end = if name == "grid" { 200.0 } else { width };
            assert!(f.x + f.width <= end, "{name}: {f:?} in {end}");
        }
        if let [a, b] = frames[..] {
            let apart = (a.x - b.x).abs() >= SPIN || (a.y - b.y).abs() >= a.height;
            assert!(apart, "{name}: {a:?} over {b:?}");
        }
    }
}

/// The override: an explicit minimum, 0 included, beats the platform's.
#[test]
fn an_explicit_minimum_makes_a_number_input_narrower() {
    let ui = spinning(600.0, || {
        Row::new()
            .child(hours().width(72.0).min_width(0.0).test_id("n"))
            .into()
    });
    assert_eq!(ui.widget(id(&ui, "n")).frame.width, 72.0);
    refused("72 wide", number_inputs_are_whole(&ui, W, SPIN));
}

// ---------------------------------------------------------------------------
// G4: one frame round an editor

#[test]
fn every_themed_field_marks_the_frame_it_draws() {
    for theme in [
        DesignKit::paper().build(),
        DesignKit::sorbet().build(),
        Theme::adwaita(),
    ] {
        let ui = mount(metrics(Preset::Gnome), theme, (500.0, 400.0), || {
            ThemeScope::modify_with(
                |t| t.control_style = ControlStyle::Themed,
                || {
                    Column::new()
                        .child(TextInput::new())
                        .child(SecureInput::new())
                        .child(hours())
                        .child(SearchField::new())
                },
            )
            .into()
        });
        holds("fields", editors_have_one_frame(&ui, W));
        let marked = ui.widgets.values().filter(|w| w.chrome.field_chrome);
        assert_eq!(marked.count(), 4);
    }
    let ui = on(Preset::Gnome, || {
        Surface::new()
            .border_width(1.0)
            .border_color(Rgba::rgb(0, 0, 0))
            .child(TextInput::new())
            .into()
    });
    refused("two frames", editors_have_one_frame(&ui, W));
}

// ---------------------------------------------------------------------------
// W6, W7: one focus ring

/// Win32 rings a focused surface itself, with both strokes and only while
/// the window shows focus cues. A border in the ring's colour from the core
/// lay under it, and stayed after a click, where Windows shows none. GTK does
/// the same: there the border was a second ring, round a checkbox's mark
/// inside the one round the checkbox. AppKit keeps the core's, and so does a
/// select, whose focused style is its theme's own.
#[test]
fn a_windows_or_gnome_controls_focus_is_drawn_once() {
    for (preset, theme, rings) in [
        (Preset::Windows, Theme::fluent(), false),
        (Preset::Gnome, Theme::adwaita(), false),
        (Preset::MacOS, Theme::macos(), true),
    ] {
        let width = theme.metrics.focus_ring_width;
        let mut ui = mount(metrics(preset), theme, (400.0, 400.0), || {
            ThemeScope::modify_with(
                |t| t.control_style = ControlStyle::Themed,
                || {
                    Column::new()
                        .child(Button::new("Save").test_id("button"))
                        .child(Checkbox::new("On").test_id("checkbox"))
                        .child(Switch::new().test_id("switch"))
                        .child(RadioGroup::new(["A", "B"]).test_id("radio"))
                        .child(Slider::new(0.0, 1.0).test_id("slider"))
                },
            )
            .into()
        });
        for name in ["button", "checkbox", "switch", "radio", "slider"] {
            let control = id(&ui, name);
            let borders = |ui: &HeadlessUi| {
                let mut inside = vec![control];
                let mut found = Vec::new();
                while let Some(id) = inside.pop() {
                    found.push((ui.widget(id).border_width, ui.widget(id).border_color));
                    inside.extend(ui.native_children(NativeParent::SurfaceContent(id)));
                }
                found
            };
            let rest = borders(&ui);
            ui.focus(control);
            assert_eq!(ui.focused(), Some(control));
            let focused = borders(&ui);
            assert_eq!(rest != focused, rings, "{preset:?} {name}");
            let ringed = focused.iter().any(|(w, _)| *w == width);
            assert!(!rings || ringed, "{preset:?} {name}: {focused:?}");
        }
    }
}

/// The sides of `ui`'s focus ring: left, top, right and bottom, from those
/// of what the control paints, outwards.
fn ring_sides(ui: &HeadlessUi, control: WidgetId) -> [f32; 4] {
    let own = ui.absolute_frame(control);
    let mut painted: Option<[f32; 4]> = None;
    let mut inside = vec![control];
    while let Some(id) = inside.pop() {
        let w = ui.widget(id);
        let drawn = w.kind != WidgetKind::Surface
            || w.border_width > 0.0
            || w.background.is_some_and(|c| c.a > 0);
        if drawn {
            let f = ui.absolute_frame(id);
            let f = [f.x, f.y, f.x + f.width, f.y + f.height];
            painted = Some(painted.map_or(f, |p| {
                [
                    p[0].min(f[0]),
                    p[1].min(f[1]),
                    p[2].max(f[2]),
                    p[3].max(f[3]),
                ]
            }));
        }
        inside.extend(ui.native_children(NativeParent::SurfaceContent(id)));
    }
    let p = painted.expect("it paints something");
    let ring = ui.focus_ring().expect("a focused control").frame;
    let (x, y) = (own.x + ring.x, own.y + ring.y);
    [
        p[0] - x,
        p[1] - y,
        x + ring.width - p[2],
        y + ring.height - p[3],
    ]
}

fn near(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01)
}

/// Both platforms whose backend draws the ring, with the ring's own depth:
/// how far it lies outside a control without any room.
fn ringed() -> [(Preset, Theme, f32); 2] {
    [
        (Preset::Windows, Theme::fluent(), FLUENT_RING),
        (Preset::Gnome, Theme::adwaita(), ADWAITA_RING),
    ]
}

/// The 2 points of air and the 2 of the ring.
const OUT: f32 = 4.0;

/// `view`'s "control" with the focus, in a 360 × 300 window.
fn ring_in(preset: Preset, theme: &Theme, view: impl Fn() -> View + 'static) -> HeadlessUi {
    ring_with(
        aluminium_core::headless::headless_capabilities(),
        preset,
        theme,
        view,
    )
}

fn ring_with(
    able: Capabilities,
    preset: Preset,
    theme: &Theme,
    view: impl Fn() -> View + 'static,
) -> HeadlessUi {
    let view = Rc::new(view);
    let size = (360.0, 300.0);
    let mut ui = mount_with(able, metrics(preset), theme.clone(), size, move || {
        let view = view.clone();
        ThemeScope::modify_with(|t| t.control_style = ControlStyle::Themed, move || view()).into()
    });
    let control = id(&ui, "control");
    ui.focus(control);
    ui
}

/// A checkbox whose shell is no higher than its label.
fn task() -> Checkbox {
    Checkbox::new("Task").test_id("control")
}

/// A checkbox, switch or radio group has its ring outside its mark and
/// label, with air between, however wide its shell is; a button, painted or
/// borderless, on its own frame.
#[test]
fn a_ring_is_round_what_a_control_paints_and_not_its_empty_width() {
    type Make = fn() -> View;
    let controls: [(&str, bool, Make); 5] = [
        ("checkbox", false, || task().into()),
        ("switch", false, || {
            Switch::new().width(280.0).test_id("control").into()
        }),
        ("radio", false, || {
            RadioGroup::new(["A", "B"]).test_id("control").into()
        }),
        ("button", true, || {
            Button::new("Save").test_id("control").into()
        }),
        ("plain", true, || {
            let plain = Button::new("More").button_style(ButtonStyle::Plain);
            plain.test_id("control").into()
        }),
    ];
    for (preset, theme, _) in ringed() {
        for (name, whole, make) in controls {
            let ui = ring_in(preset, &theme, move || {
                Column::new()
                    .padding(40.0)
                    .align(Align::Stretch)
                    .child(make())
                    .into()
            });
            let control = id(&ui, "control");
            let frame = ui.absolute_frame(control);
            assert_eq!(frame.width, 280.0, "{preset:?} {name}: stretched");
            let ring = ui.focus_ring().unwrap();
            assert_eq!(ring.clip, NativeParent::Window(W));
            if name == "switch" {
                // Its track is a capsule, and so is the ring round it.
                let ends = CornerRadii::all(ring.frame.height / 2.0);
                assert_eq!(ring.radii, ends, "{preset:?}");
            }
            assert_eq!(ring.origin, (40.0, 40.0));
            if whole {
                let own = Rect::new(0.0, 0.0, frame.width, frame.height);
                assert_eq!(ring.frame, own, "{preset:?} {name}");
                continue;
            }
            assert!(ring.frame.width < 180.0, "{preset:?} {name}: {ring:?}");
            let sides = ring_sides(&ui, control);
            assert!(near(&sides, &[OUT; 4]), "{preset:?} {name}: {sides:?}");
        }
    }
}

/// Nothing else has its ring past its own frame, whatever its role: a
/// colour to pick and a tab are radio buttons to a screen reader, and a
/// segmented control a radio group.
#[test]
fn only_a_checkbox_a_switch_and_a_radio_group_have_their_ring_outside() {
    use aluminium_core::components::shell::{Tab, Tabs, TabsStyle};
    let red = Rgba::rgb(200, 0, 0);
    let grey = Rgba::rgb(128, 128, 128);
    for (preset, theme, _) in ringed() {
        let mut ui = ring_in(preset, &theme, move || {
            let picker = ColorPicker::new(signal(red)).style(ColorPickerStyle::Inline);
            let own = |role| Surface::new().a11y_role(role).on_click(|| ()).padding(3.0);
            Column::new()
                .padding(20.0)
                .gap(20.0)
                .child(picker.palette(vec![red, grey]))
                .child(
                    Tabs::new(signal(0))
                        .style(TabsStyle::Bar)
                        .tab(Tab::new(0, "One", || Text::new("1")))
                        .tab(Tab::new(1, "Two", || Text::new("2"))),
                )
                .child(Segmented::new(["A", "B"]))
                .child(Button::new("Save").test_id("control"))
                .child(TextInput::new())
                .child(
                    own(AccessibilityRole::Checkbox)
                        .background(grey)
                        .child(Text::new("Own")),
                )
                .child(own(AccessibilityRole::RadioButton).child(Text::new("Own")))
                .into()
        });
        let mut seen = Vec::new();
        let all: Vec<WidgetId> = ui.widgets.keys().copied().collect();
        for control in all {
            ui.focus(control);
            if ui.focused() != Some(control) {
                continue;
            }
            let (ring, own) = (ui.focus_ring().unwrap().frame, ui.widget(control).frame);
            let role = ui.widget(control).a11y_role;
            assert!(
                ring.x >= 0.0
                    && ring.y >= 0.0
                    && ring.x + ring.width <= own.width + 0.01
                    && ring.y + ring.height <= own.height + 0.01,
                "{preset:?} {role:?}: {ring:?} of {own:?}"
            );
            seen.push(role);
        }
        // The palette's one Tab stop, both tabs and the app's own.
        let count = |role| seen.iter().filter(|r| **r == Some(role)).count();
        assert_eq!(count(AccessibilityRole::RadioButton), 4, "{seen:?}");
        assert_eq!(count(AccessibilityRole::RadioGroup), 1, "{seen:?}");
        assert_eq!(count(AccessibilityRole::Checkbox), 1, "{seen:?}");
    }
}

/// A side without room moves in until it fits, by itself, and at worst to
/// where the ring lies on the control's edge.
#[test]
fn a_rings_side_without_room_moves_in_alone() {
    let red = Rgba::rgb(200, 0, 0);
    for (preset, theme, depth) in ringed() {
        // (what, the control's place, the sides expected)
        type Place = fn(Rgba) -> View;
        let places: [(&str, Place, [Option<f32>; 4]); 5] = [
            (
                "at the edge of a scroll view",
                |_| {
                    let page = Column::new()
                        .padding(Edges {
                            top: 20.0,
                            ..Edges::default()
                        })
                        .child(task())
                        .child(Surface::new().min_height(900.0));
                    let scroll = Scroll::new(page);
                    Column::new().padding(30.0).child(scroll.grow()).into()
                },
                [Some(0.0), Some(OUT), Some(OUT), Some(OUT)],
            ),
            (
                "at the edge of a card without padding",
                |red| {
                    let card = Surface::new().background(red).corner_radius(8.0);
                    let card = card.child(task()).child(Surface::new().min_height(40.0));
                    Column::new().padding(30.0).child(card).into()
                },
                [Some(0.0), None, Some(OUT), Some(OUT)],
            ),
            (
                "a point inside a card's border",
                |red| {
                    let card = Surface::new().border_width(1.0).border_color(red);
                    let card = card.padding(3.0).child(task());
                    Column::new().padding(30.0).child(card).into()
                },
                [Some(2.0), None, Some(OUT), None],
            ),
            (
                "beside neighbours without a gap",
                |red| {
                    let next = || Surface::new().background(red).height(30.0);
                    let rows = Column::new().child(next()).child(task()).child(next());
                    Column::new().padding(30.0).child(rows).into()
                },
                [Some(OUT); 4],
            ),
            (
                "at the window's edge",
                |_| Column::new().child(task()).into(),
                [Some(0.0), None, Some(OUT), Some(OUT)],
            ),
        ];
        for (what, place, expected) in places {
            let ui = ring_in(preset, &theme, move || place(red));
            let sides = ring_sides(&ui, id(&ui, "control"));
            for (at, expected) in sides.into_iter().zip(expected) {
                let right = match expected {
                    Some(by) => (at - by).abs() < 0.01,
                    // As far as the shell and the clip leave: a label is
                    // not as high as its shell on every platform.
                    None => (0.0..=OUT).contains(&at) && (at <= depth || at == OUT),
                };
                assert!(right, "{preset:?} {what}: {sides:?}, not {expected:?}");
            }
        }
    }
}

/// While the control scrolls out of view its ring goes with it: it comes no
/// further in than onto the control's edge, and is cut there.
#[test]
fn a_ring_is_cut_with_a_control_scrolled_half_away() {
    for (preset, theme, depth) in ringed() {
        let mut ui = ring_in(preset, &theme, || {
            let page = Column::new()
                .padding(20.0)
                .child(task())
                .child(Surface::new().min_height(900.0));
            Scroll::new(page).test_id("scroll").into()
        });
        let (control, scroll) = (id(&ui, "control"), id(&ui, "scroll"));
        let open = ui.focus_ring().unwrap();
        assert_eq!(open.clip, NativeParent::ScrollContent(scroll));
        assert_eq!(open.origin, (20.0, 20.0));
        assert!(near(&ring_sides(&ui, control), &[OUT; 4]));
        // What it paints starts this far down in the page.
        let top = 20.0 + open.frame.y + OUT;
        // With room for the ring, for 3 points and 1 of it, for none, and
        // with half of the control gone.
        for (left, side) in [
            (4.0f32, 4.0f32),
            (3.0, 3.0),
            (1.0, 1.0),
            (0.0, 0.0),
            (-10.0, 0.0),
        ] {
            ui.scroll_to(scroll, 0.0, top - left);
            let ring = ui.focus_ring().unwrap();
            let sides = ring_sides(&ui, control);
            // The shell may be higher than its parts: the ring then stops
            // before it comes to them.
            let inmost = depth.min(-ring.frame.y.min(0.0) + open.frame.y + OUT);
            assert!(
                (sides[0], sides[2], sides[3]) == (OUT, OUT, OUT)
                    && (sides[1] - side.max(inmost)).abs() < 0.01,
                "{preset:?} {left}: {sides:?}, {inmost}"
            );
            // It is cut at the view's edge, and drawn where the control is
            // in the page.
            assert!((ring.room.y - (open.frame.y + OUT - left)).abs() < 0.01);
            assert_eq!(ring.origin, open.origin);
        }
        // Scrolled with room on every side it does not change.
        ui.scroll_to(scroll, 0.0, 0.0);
        assert_eq!(ui.focus_ring().unwrap(), open);
        ui.scroll_to(scroll, 0.0, 7.0);
        assert_eq!(ui.focus_ring().unwrap().frame, open.frame);
    }
}

/// Every clip round the control counts, and the nearest is named: not a
/// surface between that paints nothing.
#[test]
fn a_ring_names_the_nearest_clip_and_has_the_room_of_all() {
    let (preset, theme, _) = ringed()[1].clone();
    let mut ui = ring_in(preset, &theme, || {
        let card = Surface::new()
            .background(Rgba::rgb(240, 240, 240))
            .padding(3.0)
            .test_id("card")
            .child(
                Surface::new()
                    .padding(1.0)
                    .test_id("plain")
                    .child(Row::new().child(task())),
            );
        let page = Column::new()
            .child(card)
            .child(Surface::new().min_height(900.0));
        Column::new()
            .padding(10.0)
            .child(Scroll::new(page).test_id("scroll").grow())
            .into()
    });
    let (card, scroll) = (id(&ui, "card"), id(&ui, "scroll"));
    let ring = ui.focus_ring().unwrap();
    assert_eq!(ring.clip, NativeParent::SurfaceContent(card));
    assert_eq!(ring.origin, (4.0, 4.0), "in the card, not in the plain one");
    assert_eq!(ring_sides(&ui, id(&ui, "control"))[0], OUT);
    let height = ui.widget(card).frame.height;
    assert_eq!((ring.room.y, ring.room.height), (-4.0, height));
    // The scroll view takes the card's top: the room is what both leave.
    ui.scroll_to(scroll, 0.0, 6.0);
    let ring = ui.focus_ring().unwrap();
    assert_eq!(ring.clip, NativeParent::SurfaceContent(card));
    assert_eq!((ring.room.y, ring.room.height), (2.0, height - 6.0));
}

/// A surface that a backend paints for its role alone cuts a ring as one
/// with a background of its own does, also in a scroll view; without a role
/// it paints nothing, and does not.
#[test]
fn a_ring_stays_in_a_surface_its_role_paints() {
    use aluminium_core::protocol::SurfaceRole;
    let roles = [
        None,
        Some(SurfaceRole::Group),
        Some(SurfaceRole::Sidebar),
        Some(SurfaceRole::Toolbar),
        Some(SurfaceRole::Card),
        Some(SurfaceRole::Banner),
        Some(SurfaceRole::Popover),
    ];
    for (preset, theme, _) in ringed() {
        for native in [true, false] {
            for role in roles {
                for scrolls in [false, true] {
                    let mut able = aluminium_core::headless::headless_capabilities();
                    able.surface_roles = native;
                    let ui = ring_with(able, preset, &theme, move || {
                        let surface = Surface::new().test_id("surface");
                        let surface = match role {
                            Some(role) => surface.role(role).border_width(0.0),
                            None => surface,
                        };
                        let surface = surface.child(task());
                        // Room beside it, which only the surface takes away.
                        let page = Column::new().padding(20.0).child(surface);
                        match scrolls {
                            true => Column::new()
                                .child(Scroll::new(page.child(Surface::new().min_height(900.0))))
                                .into(),
                            false => page.into(),
                        }
                    });
                    let what = format!("{preset:?} {role:?} native {native} scrolls {scrolls}");
                    let surface = id(&ui, "surface");
                    let w = ui.widget(surface);
                    let sent = w.chrome.surface_role;
                    assert_eq!(sent, role.filter(|_| native), "{what}");
                    if native {
                        assert!(w.background.is_none() && w.border_width == 0.0, "{what}");
                    }
                    let ring = ui.focus_ring().unwrap();
                    let [left, top, ..] = ring_sides(&ui, id(&ui, "control"));
                    if role.is_some() {
                        assert_eq!(ring.clip, NativeParent::SurfaceContent(surface), "{what}");
                        assert_eq!((ring.room.x, ring.room.y), (0.0, 0.0), "{what}");
                        assert_eq!(ring.room.height, w.frame.height, "{what}");
                        assert_eq!(left, 0.0, "{what}");
                        assert!(ring.frame.y >= 0.0, "{what}: {top} out at the top");
                    } else {
                        assert_ne!(ring.clip, NativeParent::SurfaceContent(surface), "{what}");
                        assert_eq!((left, top), (OUT, OUT), "{what}");
                    }
                }
            }
        }
    }
}

/// A pane of a split view and a table's cell cut what is in them, and a
/// cell goes with its table's rows.
#[test]
fn a_ring_stays_in_its_pane_and_its_tables_cell() {
    use aluminium_core::components::content::{Cell as TableCell, Table, TableColumn};
    let (preset, theme, _) = ringed()[1].clone();
    let ui = ring_in(preset, &theme, || {
        SplitView::new()
            .pane(Pane::new(Text::new("Sidebar")).size(120.0))
            .pane(Pane::new(Column::new().padding(1.0).child(task())))
            .into()
    });
    let ring = ui.focus_ring().unwrap();
    assert!(matches!(ring.clip, NativeParent::SplitPane { pane: 1, .. }));
    assert_eq!(ring.origin, (1.0, 1.0));
    assert_eq!((ring.room.x, ring.room.y), (-1.0, -1.0));
    assert!(ring.room.width < 360.0 - 120.0 + 0.01, "{ring:?}");
    assert_eq!(ring_sides(&ui, id(&ui, "control"))[0], 1.0);

    let ui = ring_in(preset, &theme, || {
        let on = TableColumn::new("on", "On", |i: &u32| {
            let i = *i;
            TableCell::view(move || match i {
                1 => Checkbox::new("").test_id("control"),
                _ => Checkbox::new(""),
            })
        });
        Table::new(|| vec![0u32, 1, 2], |i: &u32| *i)
            .column(on)
            .into()
    });
    let ring = ui.focus_ring().unwrap();
    let NativeParent::TableCell(cell) = ring.clip else {
        panic!("{ring:?}");
    };
    // The cell is no higher than its row, and in the table.
    let table = ui.absolute_frame(cell.table);
    let at = ui.absolute_frame(id(&ui, "control"));
    let (x, y) = (at.x + ring.room.x, at.y + ring.room.y);
    let inside = |at: f32, long: f32, from: f32, whole: f32| {
        at >= from - 0.01 && at + long <= from + whole + 0.01
    };
    assert!(inside(x, ring.room.width, table.x, table.width), "{ring:?}");
    assert!(
        inside(y, ring.room.height, table.y, table.height),
        "{ring:?}"
    );
    assert!(ring.room.height < table.height / 2.0, "{ring:?}");
    assert!(ring.origin.0 >= 0.0 && ring.origin.1 >= 0.0, "{ring:?}");
}

/// A classic scroll bar has a lane of its own: no room for a ring. Under an
/// overlay bar there is.
#[test]
fn a_rings_room_ends_before_a_classic_scroll_bar() {
    for (preset, theme, _) in ringed() {
        for (gutter, scroll) in [
            (17.0, ScrollMetrics::new(17.0, false)),
            (0.0, ScrollMetrics::OVERLAY),
        ] {
            let metrics = Metrics {
                scroll,
                ..metrics(preset)
            };
            let mut ui = mount(metrics, theme.clone(), (500.0, 300.0), || {
                let page = || {
                    let page = Column::new()
                        .align(Align::End)
                        .padding((0.0, 20.0))
                        .child(Switch::new().test_id("control"))
                        .child(Surface::new().min_height(900.0));
                    Scroll::new(page).grow()
                };
                ThemeScope::modify_with(|t| t.control_style = ControlStyle::Themed, page).into()
            });
            let control = id(&ui, "control");
            ui.focus(control);
            let (ring, own) = (ui.focus_ring().unwrap(), ui.absolute_frame(control));
            assert_eq!(own.x + own.width, 500.0 - gutter, "{preset:?}");
            let right = |r: Rect| own.x + r.x + r.width;
            assert_eq!(right(ring.room), 500.0 - gutter, "{preset:?}: {ring:?}");
            assert_eq!(right(ring.frame), 500.0 - gutter, "{preset:?}: {ring:?}");
            assert_eq!(ring_sides(&ui, control)[0], OUT, "{preset:?}");
        }
    }
}

/// A backend's answer for its tables' rows.
struct RowsAt(Option<f32>);

impl aluminium_core::protocol::NativeGeometry for RowsAt {
    fn scroll_offset(&self, _: WidgetId) -> Option<(f32, f32)> {
        self.0.map(|y| (0.0, y))
    }
}

/// A table's header is no room for a ring in a cell: the rows go under it.
#[test]
fn a_rings_room_in_a_cell_starts_under_the_tables_header() {
    use aluminium_core::components::content::{Cell as TableCell, Table, TableColumn};
    for (preset, theme, _) in ringed() {
        for headed in [true, false] {
            let ui = ring_in(preset, &theme, move || {
                let on = TableColumn::new("on", "On", |i: &u32| {
                    let i = *i;
                    TableCell::view(move || match i {
                        0 => Checkbox::new("").test_id("control"),
                        _ => Checkbox::new(""),
                    })
                });
                Table::new(|| (0..50u32).collect(), |i: &u32| *i)
                    .header(headed)
                    .column(on)
                    .into()
            });
            let snapshot = ui.core().theme_at(theme::ThemePlace::Window(W)).unwrap();
            let body = snapshot.type_style(theme::TextRole::Body);
            let header = match headed {
                true => theme::table_header_height(snapshot.theme(), &body),
                false => 0.0,
            };
            // The first row's cell, as high as the row, from the row's top.
            let rest = ui.focus_ring().unwrap();
            assert!(matches!(rest.clip, NativeParent::TableCell(_)));
            assert_eq!((rest.origin.1, rest.room.y), (0.0, 0.0), "{rest:?}");
            let height = rest.room.height;
            // A backend says how far the rows are scrolled, less the header.
            // The headless one does, and one with no answer is at rest.
            for answer in [Some(-header), None] {
                ui.core().set_native_geometry(RowsAt(answer));
                assert_eq!(ui.focus_ring().unwrap(), rest, "{preset:?} {answer:?}");
            }
            // What is scrolled under the header is no room, point by point.
            for scrolled in [1.0, 10.0, height - 1.0] {
                ui.core()
                    .set_native_geometry(RowsAt(Some(scrolled - header)));
                let room = ui.focus_ring().unwrap().room;
                let what = format!("{preset:?} header {header}, scrolled {scrolled}: {room:?}");
                assert!((room.y - scrolled).abs() < 0.01, "{what}");
                assert!((room.height - (height - scrolled)).abs() < 0.01, "{what}");
            }
        }
    }
}

/// What else the ring round `control` lies on in part: labels, shapes and
/// painting surfaces beside it.
fn under_ring(ui: &HeadlessUi, control: WidgetId) -> Vec<(WidgetId, Rect)> {
    let own = ui.absolute_frame(control);
    let ring = ui.focus_ring().unwrap().frame;
    let (left, top) = (own.x + ring.x, own.y + ring.y);
    let (right, bottom) = (left + ring.width, top + ring.height);
    let of_control = |id: WidgetId| {
        let mut at = Some(id);
        while let Some(id) = at {
            if id == control {
                return true;
            }
            at = ui.widget(id).parent.container();
        }
        false
    };
    let beside = ui.widgets.iter().filter_map(|(&id, w)| {
        let f = ui.absolute_frame(id);
        let (r, b) = (f.x + f.width, f.y + f.height);
        let on = f.x < right && r > left && f.y < bottom && b > top;
        // What it lies in altogether is its ground.
        let ground = f.x <= left && r >= right && f.y <= top && b >= bottom;
        let shows = w.kind != WidgetKind::Surface || w.background.is_some_and(|c| c.a > 0);
        (shows && !w.hidden && on && !ground && !of_control(id)).then_some((id, f))
    });
    beside.collect()
}

/// The kit's own rows leave the ring its room, and lie clear of it.
#[test]
fn the_kits_forms_and_lists_leave_a_ring_its_room() {
    use aluminium_core::components::content::{Field, Form, List, ListRow, Section};
    for (preset, theme, _) in ringed() {
        type Place = fn() -> View;
        let places: [(&str, Place); 4] = [
            ("a stack", || {
                VStack::new()
                    .padding(Space::Md)
                    .child(Checkbox::new("Before"))
                    .child(task())
                    .child(Checkbox::new("After"))
                    .into()
            }),
            ("a form", || {
                Form::new()
                    .field(Field::checkbox("Before", signal(true)))
                    .field(Field::new("Task", task))
                    .field(Field::checkbox("After", signal(true)))
                    .into()
            }),
            ("a section", || {
                let task = || Switch::new().test_id("control");
                let section = Section::new("Section")
                    .field(Field::toggle("Before", signal(true)))
                    .field(Field::new("Task", task))
                    .field(Field::toggle("After", signal(true)));
                Form::new().section(section).into()
            }),
            ("a list", || {
                let control = |i: &u32| match i {
                    1 => Switch::new().test_id("control"),
                    _ => Switch::new(),
                };
                let row = move |i: &u32| ListRow::new(format!("Row {i}")).accessory(control(i));
                List::new(|| vec![0u32, 1, 2], |i| *i, row).into()
            }),
        ];
        for (what, place) in places {
            let ui = ring_in(preset, &theme, place);
            let control = id(&ui, "control");
            let sides = ring_sides(&ui, control);
            assert!(near(&sides, &[OUT; 4]), "{preset:?} {what}: {sides:?}");
            let covered = under_ring(&ui, control);
            assert!(covered.is_empty(), "{preset:?} {what}: {covered:?}");
        }
    }
}

// ---------------------------------------------------------------------------
// W3: room for the scroll thumb

/// A 500 × 400 window on Windows, its overlay thumb 9 points wide with the
/// room beside it.
fn thumbed(view: impl Fn() -> View + 'static) -> HeadlessUi {
    thumbed_at((500.0, 400.0), view)
}

fn thumbed_at(size: (f32, f32), view: impl Fn() -> View + 'static) -> HeadlessUi {
    let m = Metrics {
        scroll: ScrollMetrics::OVERLAY.with_clearance(THUMB),
        ..metrics(Preset::Windows)
    };
    mount(m, Theme::fluent(), size, view)
}

/// A control as wide as the content, over a block that makes the content
/// `height` tall. The control is 32 high.
fn tall(height: f32, trailing: f32) -> View {
    Scroll::new(
        Column::new()
            .padding(Edges {
                right: trailing,
                ..Edges::default()
            })
            .child(
                Surface::new()
                    .height(32.0)
                    .focusable(true)
                    .test_id("control"),
            )
            .child(Surface::new().min_height(height - 32.0)),
    )
    .test_id("scroll")
    .into()
}

fn trailing_edge(ui: &HeadlessUi, test_id: &str) -> f32 {
    let f = ui.absolute_frame(id(ui, test_id));
    f.x + f.width
}

#[test]
fn content_that_overflows_by_a_point_clears_the_thumb_and_content_that_fits_does_not_move() {
    // (content height, padding at its trailing edge, where the control ends)
    for (height, padding, edge) in [
        (400.0, 0.0, 500.0),
        (401.0, 0.0, 491.0),
        (900.0, 0.0, 491.0),
        // Its own padding counts: 4 more points are 5, 16 are enough.
        (900.0, 4.0, 491.0),
        (900.0, 9.0, 491.0),
        (900.0, 16.0, 484.0),
    ] {
        let ui = thumbed(move || tall(height, padding));
        assert_eq!(
            trailing_edge(&ui, "control"),
            edge,
            "{height} tall, {padding} of padding"
        );
        if height > 400.0 {
            holds("thumb", thumb_is_clear(&ui, id(&ui, "scroll"), THUMB));
        }
    }
}

/// A platform that asks for no room gets the layout it had.
#[test]
fn without_a_clearance_nothing_moves() {
    let ui = on(Preset::Windows, || tall(900.0, 0.0));
    assert_eq!(trailing_edge(&ui, "control"), 500.0);
    refused("thumb", thumb_is_clear(&ui, id(&ui, "scroll"), THUMB));
}

/// The same content in the same viewport lays out the same, opened or
/// resized to it, and a second look at it moves nothing.
#[test]
fn the_room_for_the_thumb_does_not_depend_on_how_the_window_got_there() {
    let sizes = [
        (500.0, 400.0),
        (500.0, 401.0),
        (500.0, 100.0),
        (300.0, 700.0),
    ];
    let control = |ui: &HeadlessUi| ui.absolute_frame(id(ui, "control"));
    for to in sizes {
        let fresh = control(&thumbed_at(to, || tall(401.0, 0.0)));
        for from in sizes {
            let mut ui = thumbed_at(from, || tall(401.0, 0.0));
            ui.resize(W, to.0, to.1);
            assert_eq!(control(&ui), fresh, "{from:?} to {to:?}");
            ui.flush();
            assert_eq!(control(&ui), fresh, "{from:?} to {to:?}, again");
        }
    }
}

/// A grid of a label and a field that stacks below `width`, `rows` times.
fn stacking(rows: usize) -> View {
    use aluminium_core::components::{Grid, GridCollapse, GridColumn, GridItem};
    let mut grid = Grid::new()
        .collapse(GridCollapse::Stack)
        .columns([GridColumn::fit(), GridColumn::fill()]);
    for i in 0..rows {
        grid = grid.row([
            GridItem::new(Text::new(format!("Label number {i}"))),
            GridItem::new(Slider::new(0.0, 1.0).min_width(200.0)),
        ]);
    }
    Scroll::new(grid).test_id("scroll").into()
}

/// The hard case: at the full width the grid has its columns and overflows
/// by little; without the thumb's 9 points it stacks and is far taller. At
/// every width round the one where it stacks, opened or resized, it settles
/// in the same shape with the thumb clear.
#[test]
fn a_grid_that_stacks_when_narrowed_settles() {
    let shape = |ui: &HeadlessUi| {
        let mut frames: Vec<_> = ui.widgets.iter().map(|(id, w)| (*id, w.frame)).collect();
        frames.sort_by_key(|(id, _)| id.0);
        frames
    };
    let stacked_at = |w: f32| {
        let ui = thumbed_at((w, 100.0), || stacking(6));
        let mut sliders = ui.widgets.values().filter(|w| w.kind == WidgetKind::Slider);
        sliders.next().expect("a slider").frame.x < 50.0
    };
    let edge = (250..400)
        .map(|w| w as f32)
        .find(|w| !stacked_at(*w))
        .expect("wide enough for the columns");
    assert!(edge > 250.0, "narrow enough to stack");
    for w in -12..=12 {
        let w = edge + w as f32;
        let fresh = thumbed_at((w, 100.0), || stacking(6));
        holds("thumb", thumb_is_clear(&fresh, id(&fresh, "scroll"), THUMB));
        for from in [(600.0, 100.0), (250.0, 900.0)] {
            let mut ui = thumbed_at(from, || stacking(6));
            ui.resize(W, w, 100.0);
            assert_eq!(shape(&ui), shape(&fresh), "{from:?} to {w}");
        }
    }
}

/// A list's rows go on filling the width; what is in them keeps clear.
#[test]
fn a_rows_accessory_clears_the_thumb_and_its_text_already_does() {
    let list = |accessory: bool| {
        thumbed(move || {
            Scroll::new(
                List::new(
                    || (0u32..30).collect::<Vec<_>>(),
                    |i| *i,
                    move |i| {
                        let row = ListRow::new(format!("Row {i}"));
                        if accessory {
                            row.accessory(Button::new("Open"))
                        } else {
                            row
                        }
                    },
                )
                .style(ListStyle::Plain),
            )
            .test_id("scroll")
            .into()
        })
    };
    for accessory in [false, true] {
        let ui = list(accessory);
        holds("rows", thumb_is_clear(&ui, id(&ui, "scroll"), THUMB));
    }
}

/// A centred control moves half as far as its margin grows: it gets twice
/// what it lacked at the full width, and ends at the limit.
#[test]
fn a_centred_control_clears_the_thumb_too() {
    // (its width, where it ends): 389 and 387 would end at 394.5 and
    // 393.5; 380 ends 10 from the edge of 400 and stays.
    for (width, edge) in [(389.0, 391.0), (387.0, 391.0), (380.0, 390.0)] {
        let ui = thumbed_at((400.0, 300.0), move || {
            Scroll::new(
                Column::new()
                    .align(Align::Center)
                    .child(
                        Surface::new()
                            .width(width)
                            .height(32.0)
                            .focusable(true)
                            .test_id("control"),
                    )
                    .child(Surface::new().min_height(600.0)),
            )
            .test_id("scroll")
            .into()
        });
        assert_eq!(trailing_edge(&ui, "control"), edge, "{width} wide");
        holds("thumb", thumb_is_clear(&ui, id(&ui, "scroll"), THUMB));
    }
}

/// Backgrounds and dividers may lie under the thumb: they alone take no
/// room.
#[test]
fn a_background_under_the_thumb_takes_no_room() {
    let ui = thumbed(|| {
        Scroll::new(
            Column::new()
                .child(
                    Surface::new()
                        .min_height(600.0)
                        .background(Rgba::rgb(200, 200, 200))
                        .test_id("panel"),
                )
                .child(Divider::new()),
        )
        .into()
    });
    assert_eq!(trailing_edge(&ui, "panel"), 500.0);
}

/// Only texts and controls move: a card goes on under the thumb, and the
/// field and the text in it end 9 points from the edge.
#[test]
fn a_card_keeps_its_width_and_what_is_in_it_clears_the_thumb() {
    for padding in [0.0, 4.0, 16.0] {
        let ui = thumbed(move || {
            Scroll::new(
                Column::new()
                    .child(
                        Surface::new()
                            .background(Rgba::rgb(200, 200, 200))
                            .corner_radius(8.0)
                            .padding(padding)
                            .test_id("card")
                            .child(Row::new().child(TextInput::new().grow().test_id("field")))
                            .child(
                                Row::new()
                                    .child(Text::new("Name").grow())
                                    .child(Button::new("Clear").test_id("button")),
                            ),
                    )
                    .child(Surface::new().min_height(900.0)),
            )
            .test_id("scroll")
            .into()
        });
        assert_eq!(trailing_edge(&ui, "card"), 500.0, "{padding}");
        let edge = (500.0 - padding).min(491.0);
        assert_eq!(trailing_edge(&ui, "field"), edge, "{padding}");
        assert_eq!(trailing_edge(&ui, "button"), edge, "{padding}");
        holds("thumb", thumb_is_clear(&ui, id(&ui, "scroll"), THUMB));
    }
}

/// Every way to a content lays it out as a window opened with it: the
/// layout before has no say. The contents wrap, stack, fit, overflow by a
/// little and reach the edge or not.
#[test]
fn the_room_for_the_thumb_depends_on_the_content_only() {
    use aluminium_core::components::{Grid, GridCollapse, GridColumn, GridItem};
    // 63 to a line of 500 points, a line fewer without the thumb's room.
    const TEXT: &str = "one two three four five six seven eight nine ten eleven twelve ";
    fn content(state: u32, height: f32) -> View {
        let part: View = match state {
            0 => Surface::new().height(32.0).focusable(true).into(),
            1 => Surface::new()
                .height(32.0)
                .width(100.0)
                .focusable(true)
                .into(),
            2 => Text::new(TEXT.repeat(4)).wrap().into(),
            3 => Grid::new()
                .collapse(GridCollapse::Stack)
                .columns([GridColumn::fill(), GridColumn::fill()])
                .row([
                    GridItem::new(Slider::new(0.0, 1.0).min_width(246.0)),
                    GridItem::new(Slider::new(0.0, 1.0).min_width(246.0)),
                ])
                .into(),
            4 => Column::new()
                .align(Align::End)
                .padding(Edges {
                    right: 3.0,
                    ..Edges::default()
                })
                .child(Button::new("Go"))
                .into(),
            _ => Scroll::new(Surface::new().min_height(200.0).focusable(true))
                .height(60.0)
                .into(),
        };
        Column::new()
            .child(Surface::new().height(1.0).background(Rgba::rgb(0, 0, 0)))
            .child(part)
            .child(TextInput::new())
            .child(Surface::new().height(height))
            .into()
    }
    let shape = |ui: &HeadlessUi| {
        let order: Vec<_> = ui
            .native_children(NativeParent::Window(W))
            .into_iter()
            .flat_map(|scroll| frames_under(ui, scroll))
            .collect();
        order
    };
    fn frames_under(ui: &HeadlessUi, id: WidgetId) -> Vec<(WidgetKind, Rect)> {
        let w = ui.widget(id);
        let mut out = vec![(w.kind, w.frame)];
        let parent = match w.kind {
            WidgetKind::Scroll => NativeParent::ScrollContent(id),
            _ => NativeParent::SurfaceContent(id),
        };
        for child in ui.native_children(parent) {
            out.extend(frames_under(ui, child));
        }
        out
    }
    let contents: Vec<(u32, f32)> = (0..6)
        .flat_map(|state| [250.0, 320.0, 345.0, 360.0, 900.0].map(|h| (state, h)))
        .collect();
    let fresh: Vec<_> = contents
        .iter()
        .map(|&(state, height)| {
            let ui = thumbed(move || Scroll::new(content(state, height)).into());
            shape(&ui)
        })
        .collect();
    for (from, _) in contents.iter().enumerate() {
        let now = signal(contents[from]);
        let mut ui = thumbed(move || {
            Scroll::new(Dyn::new(move || {
                let (state, height) = now.get();
                content(state, height)
            }))
            .into()
        });
        for (to, fresh) in fresh.iter().enumerate() {
            now.set(contents[to]);
            ui.flush();
            assert_eq!(
                &shape(&ui),
                fresh,
                "{:?} to {:?}",
                contents[from],
                contents[to]
            );
            now.set(contents[from]);
            ui.flush();
        }
    }
}

/// Every widget of the window, in order, with its frame.
fn all_frames(ui: &HeadlessUi) -> Vec<(WidgetKind, Rect)> {
    fn walk(ui: &HeadlessUi, parent: NativeParent, out: &mut Vec<(WidgetKind, Rect)>) {
        for id in ui.native_children(parent) {
            let w = ui.widget(id);
            // One that is hidden keeps the frame it had.
            if w.hidden {
                continue;
            }
            out.push((w.kind, w.frame));
            for inside in [
                NativeParent::ScrollContent(id),
                NativeParent::SurfaceContent(id),
            ] {
                walk(ui, inside, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(ui, NativeParent::Window(W), &mut out);
    out
}

/// A page edited row by row is the page opened with those rows: a changed
/// row is laid out alone, and nothing tells it from one that was always
/// there. The rows wrap, stack, scroll, share their width, are hidden, sit
/// at the end or the middle, and reach the thumb or not; the edits rebuild
/// a row or change a text in it, some at once, and take the page from
/// fitting to overflowing and back.
#[test]
fn an_edited_page_is_the_page_opened_so() {
    use aluminium_core::components::{
        ColumnWidth, Grid, GridCollapse, GridColumn, GridItem, HStack,
    };
    const ROWS: usize = 6;
    const KINDS: u32 = 16;
    fn words(n: u32) -> String {
        "one two three four five six seven ".repeat(1 + n as usize % 5)
    }
    fn row(kind: u32, text: Signal<u32>) -> View {
        let control = || Surface::new().height(32.0).focusable(true);
        match kind {
            0 => control().into(),
            1 => control().width(100.0).into(),
            2 => Text::dynamic(move || words(text.get())).wrap().into(),
            3 => Grid::new()
                .collapse(GridCollapse::Stack)
                .columns([GridColumn::fill(), GridColumn::fill()])
                .row([
                    GridItem::new(Slider::new(0.0, 1.0).min_width(246.0)),
                    GridItem::new(Slider::new(0.0, 1.0).min_width(246.0)),
                ])
                .into(),
            4 => Column::new()
                .align(Align::End)
                .child(Button::new("Go"))
                .into(),
            5 => Column::new()
                .align(Align::Center)
                .child(control().width(490.0))
                .into(),
            6 => Scroll::new(Surface::new().min_height(200.0).focusable(true))
                .height(60.0)
                .into(),
            7 => TextInput::new().width_percent(100.0).into(),
            8 => Row::new()
                .child(TextInput::new().width_percent(50.0))
                .child(TextInput::new().width_percent(50.0))
                .into(),
            9 => Surface::new()
                .background(Rgba::rgb(200, 200, 200))
                .padding(4.0)
                .child(
                    Row::new()
                        .child(Text::dynamic(move || words(text.get())).wrap().grow())
                        .child(Button::new("Clear")),
                )
                .into(),
            10 => HStack::new()
                .child(Text::dynamic(move || words(text.get() % 2)).grow())
                .child(Button::new("Open"))
                .into(),
            11 => control().hidden(true).into(),
            13 => Grid::new()
                .columns([
                    GridColumn::new(ColumnWidth::Points(375.0)),
                    GridColumn::fill(),
                ])
                .row([
                    GridItem::new(TextInput::new().width_percent(25.0)).justify(Align::End),
                    GridItem::new(TextInput::new().width_percent(60.0)).justify(Align::End),
                ])
                .into(),
            14 => Grid::new()
                .columns([GridColumn::fill()])
                .row([GridItem::new(TextInput::new().width_percent(50.0)).justify(Align::Center)])
                .into(),
            12 => control().max_width(495.0).margin(Edges::all(2.0)).into(),
            _ => Text::new("Plain").into(),
        }
    }
    #[derive(Clone, Copy)]
    struct Page {
        kinds: [Signal<u32>; ROWS],
        texts: [Signal<u32>; ROWS],
        height: Signal<f32>,
        /// The content has a height of its own, and its rows shrink to it.
        squeezed: bool,
    }
    fn page(p: Page) -> View {
        let mut column = match p.squeezed {
            true => Column::new().height(450.0),
            false => Column::new(),
        };
        for (kind, text) in p.kinds.into_iter().zip(p.texts) {
            column = column.child(Dyn::new(move || row(kind.get(), text)));
        }
        let filler = Dyn::new(move || Surface::new().height(p.height.get()).into());
        Scroll::new(column.child(filler)).into()
    }
    let open = |kinds: [u32; ROWS], texts: [u32; ROWS], height: f32, squeezed: bool| {
        let made = Rc::new(Cell::new(None));
        let out = made.clone();
        let ui = thumbed(move || {
            let p = Page {
                kinds: kinds.map(signal),
                texts: texts.map(signal),
                height: signal(height),
                squeezed,
            };
            out.set(Some(p));
            page(p)
        });
        (ui, made.get().expect("built"))
    };
    let mut seed = 20_261_227u32;
    let mut next = |below: u32| {
        // xorshift: the same edits every time.
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed % below
    };
    for run in 0..12 {
        let mut kinds = [0; ROWS].map(|_| next(KINDS));
        let mut texts = [0; ROWS].map(|_| next(5));
        let mut height = 900.0;
        let (mut ui, p) = open(kinds, texts, height, run % 3 == 2);
        for edit in 0..25 {
            for _ in 0..1 + next(3) {
                let at = next(ROWS as u32) as usize;
                match next(8) {
                    0 => {
                        height = [60.0, 120.0, 200.0, 900.0][next(4) as usize];
                        p.height.set(height);
                    }
                    1..=3 => {
                        texts[at] = next(5);
                        p.texts[at].set(texts[at]);
                    }
                    _ => {
                        kinds[at] = next(KINDS);
                        p.kinds[at].set(kinds[at]);
                    }
                }
            }
            ui.flush();
            let (fresh, _) = open(kinds, texts, height, run % 3 == 2);
            assert_eq!(
                all_frames(&ui),
                all_frames(&fresh),
                "run {run}, edit {edit}: {kinds:?} {texts:?} {height}"
            );
        }
    }
}

/// The same for a number input the backend measured: it changes no prop, and
/// its row is laid out alone, beside a thumb or not, as on a page that was
/// opened with that minimum.
#[test]
fn a_measured_number_input_is_laid_out_as_on_a_page_opened_so() {
    fn page(height: f32, least: [Option<f32>; 3]) -> View {
        let input = |i: usize, asks: Dim| {
            let input = NumberInput::new(0.0, 9.0).test_id(["a", "b", "c"][i]);
            let input = match asks {
                Dim::Percent(p) => input.width_percent(p),
                _ => input.width(72.0),
            };
            match least[i] {
                Some(least) => input.min_width(least),
                None => input,
            }
        };
        let words = "one two three four five six seven ".repeat(3);
        Scroll::new(
            Column::new()
                .child(input(0, Dim::Px(72.0)))
                .child(
                    Row::new()
                        .child(Text::new(words).wrap().grow())
                        .child(input(1, Dim::Px(72.0))),
                )
                .child(
                    Surface::new()
                        .padding(4.0)
                        .child(input(2, Dim::Percent(100.0))),
                )
                .child(Surface::new().height(height)),
        )
        .into()
    }
    for height in [60.0, 280.0, 900.0] {
        let mut ui = thumbed(move || page(height, [None; 3]));
        let ids = ["a", "b", "c"].map(|name| id(&ui, name));
        let mut least = [None; 3];
        for (i, width) in [
            (0, 200.0),
            (1, 300.0),
            (2, 495.0),
            (0, 495.0),
            (1, 90.0),
            (0, 520.0),
            (2, 80.0),
            (1, 460.0),
            (0, 60.0),
        ] {
            ui.core().set_number_input_min_width(ids[i], width);
            ui.flush();
            least[i] = Some(width);
            let fresh = thumbed(move || page(height, least));
            assert_eq!(all_frames(&ui), all_frames(&fresh), "{height}: {least:?}");
        }
    }
}

/// A row whose text wraps, in a column with a height of its own: by itself
/// it is far higher than the column lets it be, so its frame is the
/// window's layout to give, not the one of the row alone.
#[test]
fn a_row_squeezed_by_its_column_is_as_in_a_page_opened_so() {
    let page = |long: Signal<bool>, high: f32| {
        thumbed(move || {
            let text = move || "one two three four five ".repeat(if long.get() { 90 } else { 2 });
            let row = Row::new()
                .child(Text::dynamic(text).wrap().grow().test_id("text"))
                .child(Button::new("Clear").test_id("clear"));
            let row = Surface::new().child(row).test_id("row");
            let column = Column::new()
                .height(high)
                .child(row)
                .child(Surface::new().height(32.0).focusable(true).test_id("after"));
            Scroll::new(column.child(Surface::new().height(900.0))).into()
        })
    };
    for high in [60.0, 120.0, 300.0, 450.0] {
        let (long, other) = (signal(false), signal(true));
        let (mut ui, opened) = (page(long, high), page(other, high));
        long.set(true);
        ui.flush();
        assert_eq!(all_frames(&ui), all_frames(&opened), "{high}: longer");
        long.set(false);
        other.set(false);
        ui.flush();
        let opened = page(other, high);
        assert_eq!(all_frames(&ui), all_frames(&opened), "{high}: shorter");
    }
}

/// A width in percent that reaches under the thumb is one of the space
/// clear of it, whatever stands beside it, and however the content came to
/// it. A field whose own box is clear of the thumb does not change.
#[test]
fn a_width_in_percent_is_of_what_the_thumb_leaves() {
    use aluminium_core::components::{ColumnWidth, Grid, GridColumn, GridItem};
    let field =
        |name: &'static str, percent: f32| TextInput::new().width_percent(percent).test_id(name);
    let page = move |state: u32| -> View {
        let part: View = match state {
            // The reviewer's.
            0 => field("a", 100.0).into(),
            1 => Row::new()
                .child(field("a", 50.0))
                .child(field("b", 50.0))
                .into(),
            // The two share what is too much, as they do without a thumb.
            2 => Row::new()
                .gap(8.0)
                .child(Text::new("Name").width(100.0))
                .child(field("a", 100.0))
                .into(),
            // Clear of it by itself.
            3 => field("a", 50.0).into(),
            // In a box as wide as the content.
            4 => Surface::new()
                .width_percent(100.0)
                .padding(4.0)
                .child(field("a", 100.0))
                .into(),
            // In a grid's cells: one that ends far from the thumb, one that
            // ends at the window's edge, both, and one over a gap.
            7 => Grid::new()
                .columns([
                    GridColumn::new(ColumnWidth::Points(375.0)),
                    GridColumn::fill(),
                ])
                .column_gap(0.0)
                .row([
                    GridItem::new(field("a", 25.0)).justify(Align::End),
                    GridItem::new(field("b", 100.0)),
                ])
                .into(),
            8 => Grid::new()
                .columns([GridColumn::fill()])
                .row([GridItem::new(field("a", 50.0)).justify(Align::Center)])
                .row([GridItem::new(field("b", 100.0))])
                .into(),
            9 => Grid::new()
                .columns([
                    GridColumn::new(ColumnWidth::Points(100.0)),
                    GridColumn::new(ColumnWidth::Points(180.0)),
                    GridColumn::fill(),
                ])
                .column_gap(20.0)
                .padding(10.0)
                .row([GridItem::new(field("a", 100.0)).span(2)])
                .row([
                    GridItem::new(Text::new("Name")),
                    GridItem::new(field("b", 50.0)).span(2).justify(Align::End),
                ])
                .into(),
            _ => Text::new("Nothing").into(),
        };
        Column::new()
            .child(part)
            .child(Surface::new().height(900.0))
            .into()
    };
    let edges = [
        // The reviewer's.
        (7, vec![("a", 281.25, 375.0), ("b", 375.0, 491.0)]),
        (8, vec![("a", 125.0, 375.0), ("b", 0.0, 491.0)]),
        (0, vec![("a", 0.0, 491.0)]),
        (1, vec![("a", 0.0, 245.5), ("b", 245.5, 491.0)]),
        (2, vec![("a", 90.0, 491.0)]),
        (3, vec![("a", 0.0, 250.0)]),
        (4, vec![("a", 4.0, 491.0)]),
        // The second starts at 130; its cell ends at 490, clear by itself.
        (9, vec![("a", 10.0, 310.0), ("b", 310.0, 490.0)]),
    ];
    let at = |ui: &HeadlessUi, name: &str| {
        let f = ui.absolute_frame(id(ui, name));
        (f.x, f.x + f.width)
    };
    let near =
        |(a, b): (f32, f32), (c, d): (f32, f32)| (a - c).abs() <= 0.51 && (b - d).abs() <= 0.51;
    for (state, expected) in edges {
        let fresh = thumbed(move || Scroll::new(page(state)).test_id("scroll").into());
        holds("fresh", thumb_is_clear(&fresh, id(&fresh, "scroll"), THUMB));
        let now = signal(6u32);
        let mut edited = thumbed(move || {
            Scroll::new(Dyn::new(move || page(now.get())))
                .test_id("scroll")
                .into()
        });
        now.set(state);
        edited.flush();
        let mut resized = thumbed_at((321.0, 200.0), move || {
            Scroll::new(page(state)).test_id("scroll").into()
        });
        resized.resize(W, 500.0, 400.0);
        for (name, from, to) in expected {
            for (how, ui) in [
                ("fresh", &fresh),
                ("edited", &edited),
                ("resized", &resized),
            ] {
                let got = at(ui, name);
                assert!(near(got, (from, to)), "{state} {name} {how}: {got:?}");
            }
            assert_eq!(at(&edited, name), at(&fresh, name), "{state}");
            assert_eq!(at(&resized, name), at(&fresh, name), "{state}");
        }
        // The thumb goes, and so does the room.
        resized.resize(W, 500.0, 2000.0);
        let tall = thumbed_at((500.0, 2000.0), move || {
            Scroll::new(page(state)).test_id("scroll").into()
        });
        assert_eq!(at(&resized, "a"), at(&tall, "a"), "{state}: no thumb");
    }
}

/// Content too wide for its viewport does not make the thumb's room grow:
/// the layout settles, and what is beside it moves as it would without.
#[test]
fn content_wider_than_its_viewport_settles() {
    let ui = thumbed(|| {
        Scroll::new(
            Column::new()
                .child(Row::new().child(TextInput::new().grow().test_id("content")))
                .child(Surface::new().width(700.0).height(32.0).focusable(true))
                .child(Surface::new().min_height(600.0)),
        )
        .into()
    });
    assert_eq!(trailing_edge(&ui, "content"), 491.0);
}

/// Classic bars have a gutter of their own, and need no more.
#[test]
fn a_classic_scroll_bar_needs_no_clearance() {
    let m = Metrics {
        scroll: ScrollMetrics::new(17.0, false).with_clearance(THUMB),
        ..metrics(Preset::Windows)
    };
    let ui = mount(m, Theme::fluent(), (500.0, 400.0), || tall(900.0, 0.0));
    assert_eq!(trailing_edge(&ui, "control"), 483.0);
}

/// The override: a picture that should reach the edge does.
#[test]
fn a_scroll_view_can_let_the_thumb_cover_its_content() {
    use aluminium_core::view::ScrollClearance;
    let ui = thumbed(|| {
        Scroll::new(
            Surface::new()
                .min_height(900.0)
                .focusable(true)
                .test_id("control"),
        )
        .clearance(ScrollClearance::Overlay)
        .into()
    });
    assert_eq!(trailing_edge(&ui, "control"), 500.0);
}

/// What the content lacks is looked at again when a control comes to or
/// leaves the edge, with the content's height as it was.
#[test]
fn the_room_for_the_thumb_follows_the_content() {
    let wide = signal(false);
    let mut ui = thumbed(move || {
        Scroll::new(
            Column::new()
                .child(
                    Surface::new()
                        .height(1.0)
                        .background(Rgba::rgb(0, 0, 0))
                        .test_id("fill"),
                )
                .child(Dyn::new(move || {
                    let control = Surface::new().height(32.0).focusable(true);
                    let control = match wide.get() {
                        true => control,
                        false => control.width(100.0),
                    };
                    control.test_id("control").into()
                }))
                .child(Surface::new().min_height(900.0)),
        )
        .into()
    });
    for (now, edge) in [(false, 100.0), (true, 491.0), (false, 100.0), (true, 491.0)] {
        wide.set(now);
        ui.flush();
        assert_eq!(trailing_edge(&ui, "control"), edge, "wide: {now}");
        assert_eq!(trailing_edge(&ui, "fill"), 500.0, "wide: {now}");
    }
}

// ---------------------------------------------------------------------------
// W5: a banner's text clears its corners

/// Sorbet's controls are capsules 39 high, so a banner is 19.5 round
/// however tall its message is; macOS draws what it drew.
#[test]
fn a_tall_banner_is_no_rounder_than_a_control() {
    use aluminium_core::components::content::{Banner, Severity};
    for (preset, radius) in [
        (Preset::Windows, Some(19.5)),
        (Preset::Gnome, Some(19.5)),
        (Preset::MacOS, None),
    ] {
        let mut theme = DesignKit::sorbet().build();
        theme.idiom = preset.theme().idiom;
        let ui = mount(metrics(preset), theme, (240.0, 600.0), || {
            Column::new()
                .child(
                    Banner::new(Severity::Warning, "Storage almost full").message(
                        "A message long enough to take a good many lines in a window as \
                         narrow as this one is, so that the banner is tall",
                    ),
                )
                .into()
        });
        let banner = ui
            .widgets
            .values()
            .find(|w| w.kind == WidgetKind::Surface && w.corner_radius > 0.0)
            .expect("the banner");
        assert!(banner.frame.height > 100.0, "{:?}", banner.frame);
        let capsule = banner.frame.height / 2.0;
        assert_eq!(banner.corner_radius, radius.unwrap_or(capsule), "{preset}");
    }
}

// ---------------------------------------------------------------------------
// Corners that fit, and shadows that are whole

/// The backend gets each box's radii fitted to it once, in proportion: 30
/// and 10 on a side of 20 are 15 and 5, not 10 and 10.
#[test]
fn a_surfaces_radii_arrive_fitted_in_proportion() {
    use aluminium_core::protocol::CornerRadii;
    let height = signal(100.0f32);
    let mut ui = on(Preset::Windows, move || {
        Column::new()
            .align(Align::Start)
            .child(Dyn::new(move || {
                Surface::new()
                    .width(20.0)
                    .height(height.get())
                    .corner_radii(CornerRadii::new(30.0, 10.0, 0.0, 0.0))
                    .test_id("box")
                    .into()
            }))
            .into()
    });
    let radii = |ui: &HeadlessUi| ui.widget(id(ui, "box")).corner_radii;
    assert_eq!(radii(&ui), CornerRadii::new(15.0, 5.0, 0.0, 0.0));
    holds("fitted", radii_fit(&ui, W));
    // Lower than the corners want: 30 on a side of 10.
    height.set(10.0);
    ui.flush();
    assert_eq!(radii(&ui), CornerRadii::new(10.0, 10.0 / 3.0, 0.0, 0.0));
}

/// A shadow 12 round and 4 down reaches 12 beside its card, 8 above and 16
/// below it. A page's margin leaves room for it or cuts it, and it never
/// takes a press beside the card.
#[test]
fn a_shadow_needs_its_reach_round_the_card_and_takes_no_press() {
    use aluminium_core::protocol::Shadow;
    let page = |side: f32, top: f32| {
        on(Preset::Gnome, move || {
            Scroll::new(
                Column::new().padding((side, top)).child(
                    Surface::new()
                        .height(100.0)
                        .background(Rgba::rgb(255, 255, 255))
                        .shadow(Shadow::new(Rgba::rgb(0, 0, 0), 0.0, 4.0, 12.0))
                        .on_click(|| {})
                        .test_id("card"),
                ),
            )
            .into()
        })
    };
    let ui = page(12.0, 16.0);
    let card = id(&ui, "card");
    holds("room", shadow_is_whole(&ui, W, card));
    refused("beside", shadow_is_whole(&page(11.0, 16.0), W, card));
    refused("above", shadow_is_whole(&page(12.0, 7.0), W, card));
    assert_eq!(ui.hit_test(W, 12.5, 16.5), Some(card));
    for (x, y) in [(6.0, 60.0), (250.0, 10.0), (250.0, 125.0), (494.0, 60.0)] {
        assert_eq!(ui.hit_test(W, x, y), None, "its shadow at {x}, {y}");
    }
}
