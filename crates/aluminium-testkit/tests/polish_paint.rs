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
use aluminium_core::protocol::{NativeParent, SystemColor, TextStyle};
use aluminium_core::theme::{self, DesignKit, LayoutMetrics, Platform};
use aluminium_core::{
    App, Appearance, PlatformMetrics, Rect, UiCore, WidgetId, WidgetKind, Window, WindowId,
};
use aluminium_testkit::polish::paint::*;
use aluminium_testkit::polish::{Preset, PresetMetrics, Violation};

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
    let window = Window::new("t", view).size(size.0, size.1);
    let core = UiCore::new(App::new().theme(theme).window(window));
    core.set_metrics(metrics);
    let mut ui = HeadlessUi::from_core(core, aluminium_core::headless::headless_capabilities());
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
    let segments = ui.native_children(NativeParent::SurfaceContent(track));
    assert_eq!(segments.len(), 3);
    (track, segments)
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

/// A centred control moves half as far as its room narrows, so the points
/// it lacked at the full width are not enough: it gets the whole 9.
#[test]
fn a_centred_control_clears_the_thumb_too() {
    // (its width, where it ends): 389 and 387 end 5.5 and 6.5 points from
    // the edge of 400, so they are centred in 391; 380 ends 10 from it and
    // stays.
    for (width, edge) in [(389.0, 390.0), (387.0, 389.0), (380.0, 390.0)] {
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

/// Content too wide for its viewport does not make the thumb's room grow:
/// the layout settles, with at most the whole clearance taken.
#[test]
fn content_wider_than_its_viewport_settles() {
    let ui = thumbed(|| {
        Scroll::new(
            Column::new()
                .child(Surface::new().height(1.0).test_id("content"))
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
                .align(Align::Start)
                .child(
                    Surface::new()
                        .height(1.0)
                        .width_percent(100.0)
                        .test_id("fill"),
                )
                .child(Dyn::new(move || {
                    Surface::new()
                        .height(32.0)
                        .focusable(true)
                        .width(if wide.get() { 500.0 } else { 100.0 })
                        .into()
                }))
                .child(Surface::new().min_height(900.0)),
        )
        .into()
    });
    for (now, edge) in [(false, 500.0), (true, 491.0), (false, 500.0), (true, 491.0)] {
        wide.set(now);
        ui.flush();
        assert_eq!(trailing_edge(&ui, "fill"), edge, "wide: {now}");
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
