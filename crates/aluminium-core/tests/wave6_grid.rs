//! The cell grid core (W6-D, `WAVE6.md` §6) through the headless backend:
//! the handle and its sender, the frame-paced patches, the key table, the
//! selection, the published text and each default of §6.3 with its
//! override.

use aluminium_core::cells::{CellGridHandle, GridDimensions};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::prelude::*;
use aluminium_core::protocol::*;
use aluminium_core::{show_alert, AlertBehavior, AlertOptions, AlertPresentation};
use std::cell::RefCell;
use std::rc::Rc;

const W: WindowId = WindowId(1);

type Inputs = Rc<RefCell<Vec<CellInput>>>;

/// A window with a grid above a default and a cancel button.
struct G {
    ui: HeadlessUi,
    handle: CellGridHandle,
    inputs: Inputs,
    sizes: Rc<RefCell<Vec<GridDimensions>>>,
    pressed: Signal<(u32, u32)>,
}

impl G {
    /// `make` builds the grid from the one `CellGrid::new` gives, with an
    /// `on_input` that records into `inputs`.
    fn new(make: impl Fn(CellGrid) -> CellGrid + 'static) -> Self {
        Self::with(true, make)
    }

    /// The same, read-only: no `on_input`.
    fn read_only(make: impl Fn(CellGrid) -> CellGrid + 'static) -> Self {
        Self::with(false, make)
    }

    fn with(input: bool, make: impl Fn(CellGrid) -> CellGrid + 'static) -> Self {
        let handle = CellGridHandle::new();
        let inputs: Inputs = Rc::default();
        let sizes: Rc<RefCell<Vec<GridDimensions>>> = Rc::default();
        let pressed = signal((0, 0));
        let ui = {
            let (handle, inputs, sizes) = (handle.clone(), inputs.clone(), sizes.clone());
            HeadlessUi::new(
                App::new().window(
                    Window::new("t", move || {
                        let mut grid = CellGrid::new(&handle).label("console");
                        if input {
                            let inputs = inputs.clone();
                            grid = grid.on_input(move |i| inputs.borrow_mut().push(i));
                        }
                        let sizes = sizes.clone();
                        grid = grid.on_resize(move |s| sizes.borrow_mut().push(s));
                        Column::new()
                            .child(make(grid))
                            .child(
                                Button::new("OK")
                                    .role(ButtonRole::Default)
                                    .on_click(move || pressed.update(|p| p.0 += 1)),
                            )
                            .child(
                                Button::new("Cancel")
                                    .role(ButtonRole::Cancel)
                                    .on_click(move || pressed.update(|p| p.1 += 1)),
                            )
                            .into()
                    })
                    .size(640.0, 480.0),
                ),
            )
        };
        let mut g = G {
            ui,
            handle,
            inputs,
            sizes,
            pressed,
        };
        g.settle();
        g
    }

    fn id(&self) -> WidgetId {
        self.ui.only(WidgetKind::CellGrid)
    }

    /// Run posted work and a few frames.
    fn settle(&mut self) {
        self.ui.flush();
        for _ in 0..4 {
            self.ui.advance_timers(16);
        }
        self.ui.flush();
    }

    fn write(&mut self, edit: impl FnOnce(&mut aluminium_core::cells::GridFrame<'_>)) {
        self.handle.sender().update(edit);
        self.settle();
    }

    /// The rows the backend shows, without trailing blanks.
    fn rows(&self) -> Vec<String> {
        self.ui
            .grid(self.id())
            .state
            .viewport
            .rows_text()
            .iter()
            .map(|r| r.trim_end().to_string())
            .collect()
    }

    fn inputs(&self) -> Vec<CellInput> {
        std::mem::take(&mut *self.inputs.borrow_mut())
    }

    fn press(&mut self, key: Key, modifiers: Modifiers) {
        let id = self.id();
        if self.ui.focused() != Some(id) {
            self.ui.focus(id);
        }
        // Written for the keyboard platform; headless swaps Control and
        // Command when that differs from the host's, so swap them back.
        let modifiers = self.ui.platform_modifiers(modifiers);
        self.ui.press_key(W, key, modifiers);
        self.settle();
    }
}

#[test]
fn a_mounted_grid_shows_what_a_sender_writes() {
    let mut g = G::new(|grid| grid);
    let id = g.id();
    // The core sends the cell size and whether the grid takes input.
    let grid = g.ui.grid(id);
    assert!(grid.input);
    assert!(grid
        .metrics
        .is_some_and(|m| m.width > 0.0 && m.height > 0.0));
    let sender = g.handle.sender();
    std::thread::spawn(move || {
        sender.update(|f| {
            f.put(0, 0, "hello", CellStyle::new());
            f.put(1, 2, "world", CellStyle::new().foreground(Ansi::Red));
        });
    })
    .join()
    .unwrap();
    g.settle();
    let rows = g.rows();
    assert_eq!(rows[0], "hello");
    assert_eq!(rows[1], "  world");
    // The published text reads the same, without waiting for a writer.
    let text = g.ui.core().cell_text(id).expect("published");
    assert!(
        text.visible_text().starts_with("hello\n  world"),
        "{:?}",
        text.visible_text()
    );
}

// ---------------------------------------------------------------------------
// Helpers

impl G {
    fn viewport(&self) -> &aluminium_core::cells::patch::CellViewport {
        &self.ui.grid(self.id()).state.viewport
    }

    fn metrics(&self) -> CellMetrics {
        self.ui.grid(self.id()).metrics.expect("cell metrics sent")
    }

    /// The paint the backend has for the cell at (`row`, `column`).
    fn paint_at(&self, row: u16, column: u16) -> CellPaint {
        let v = self.viewport();
        let id = v.cell(row, column).paint();
        v.paints[&id]
    }

    /// Fill `lines` lines of output, one at a time, as a shell scrolls.
    fn output(&mut self, lines: std::ops::Range<u32>) {
        self.handle.sender().update(|f| {
            let rows = f.size().rows;
            for n in lines {
                f.scroll(0..rows, 1);
                f.put(rows - 1, 0, &format!("line {n}"), CellStyle::new());
            }
        });
        self.settle();
    }

    /// Where the window shows cell (`row`, `column`): its centre.
    fn at(&self, row: u16, column: u16) -> (f32, f32) {
        let frame = self.ui.absolute_frame(self.id());
        let m = self.metrics();
        (
            frame.x + (column as f32 + 0.5) * m.width,
            frame.y + (row as f32 + 0.5) * m.height,
        )
    }

    fn drag(&mut self, from: (u16, u16), to: (u16, u16), modifiers: Modifiers, clicks: u32) {
        let (x0, y0) = self.at(from.0, from.1);
        let (x1, y1) = self.at(to.0, to.1);
        self.ui
            .pointer_down_with(W, x0, y0, PointerButton::Primary, modifiers, clicks);
        if from != to {
            self.ui.pointer_move(W, x1, y1);
        }
        self.ui.pointer_up(W, x1, y1, PointerButton::Primary);
        self.settle();
    }

    fn announcements(&mut self) -> Vec<String> {
        std::mem::take(&mut self.ui.chrome.announcements)
            .into_iter()
            .map(|(_, m)| m)
            .collect()
    }

    fn platform(&self, platform: aluminium_core::theme::Platform) {
        self.ui.core().set_keyboard_platform(platform);
    }
}

use aluminium_core::theme::Platform;

fn ctrl_shift() -> Modifiers {
    Modifiers::CONTROL | Modifiers::SHIFT
}

// ---------------------------------------------------------------------------
// §6.3: typing

#[test]
fn typing_is_on_with_an_input_handler_and_return_is_the_programs() {
    let mut g = G::new(|grid| grid);
    let id = g.id();
    assert!(g.ui.grid(id).input);
    g.ui.focus(id);
    g.ui.type_cells(id, "ls");
    g.press(Key::Enter, Modifiers::NONE);
    g.press(Key::Escape, Modifiers::NONE);
    assert_eq!(
        g.inputs(),
        [
            CellInput::Focus(true),
            CellInput::Text("ls".into()),
            CellInput::Key {
                key: Key::Enter,
                modifiers: Modifiers::NONE
            },
            CellInput::Key {
                key: Key::Escape,
                modifiers: Modifiers::NONE
            },
        ]
    );
    // Return and Escape belonged to the program: no button fired.
    assert_eq!(g.pressed.get(), (0, 0));
}

#[test]
fn without_an_input_handler_a_grid_is_read_only_and_keys_reach_the_window() {
    let mut g = G::read_only(|grid| grid);
    let id = g.id();
    assert!(!g.ui.grid(id).input);
    g.press(Key::Enter, Modifiers::NONE);
    g.press(Key::Escape, Modifiers::NONE);
    // A key press on a focused read-only grid reaches the Default button.
    assert_eq!(g.pressed.get(), (1, 1));
    assert!(g.inputs().is_empty());
}

#[test]
fn mode_overrides_whether_the_grid_types() {
    // Read-only although it has an input handler.
    let mut g = G::new(|grid| grid.mode(GridMode::ReadOnly));
    let id = g.id();
    assert!(!g.ui.grid(id).input);
    g.press(Key::Enter, Modifiers::NONE);
    assert_eq!(g.pressed.get(), (1, 0));
    assert!(g.inputs().iter().all(|i| matches!(i, CellInput::Focus(_))));
    // Interactive without one: it takes Return, which nothing hears.
    let mut g = G::read_only(|grid| grid.mode(GridMode::Interactive));
    assert!(g.ui.grid(g.id()).input);
    g.press(Key::Enter, Modifiers::NONE);
    assert_eq!(g.pressed.get(), (0, 0));
}

// ---------------------------------------------------------------------------
// §6.3: size

#[test]
fn a_grid_fits_whole_cells_and_reports_them() {
    let mut g = G::new(|grid| grid);
    let id = g.id();
    let frame = g.ui.widget(id).frame;
    let m = g.metrics();
    let fit = GridDimensions {
        columns: (frame.width / m.width).floor() as u16,
        rows: (frame.height / m.height).floor() as u16,
    };
    assert_eq!(g.handle.size(), fit);
    assert_eq!(g.sizes.borrow().last(), Some(&fit));
    // The viewport has one more row, for scrolling by pixels.
    assert_eq!(g.viewport().size, (fit.columns, fit.rows + 1));
    // A smaller window has fewer cells.
    g.ui.resize(W, 400.0, 300.0);
    g.settle();
    let now = g.handle.size();
    assert!(now.columns < fit.columns && now.rows < fit.rows, "{now:?}");
    assert_eq!(g.sizes.borrow().last(), Some(&now));
}

#[test]
fn a_fixed_size_is_the_widgets_natural_size_and_is_not_reported() {
    let mut g = G::new(|grid| {
        grid.size(GridSize::Fixed {
            columns: 40,
            rows: 10,
        })
    });
    let id = g.id();
    let m = g.metrics();
    assert_eq!(
        g.handle.size(),
        GridDimensions {
            columns: 40,
            rows: 10
        }
    );
    let frame = g.ui.widget(id).frame;
    assert!((frame.width - 40.0 * m.width).abs() < 1.0, "{frame:?}");
    assert!((frame.height - 10.0 * m.height).abs() < 1.0, "{frame:?}");
    g.ui.resize(W, 900.0, 700.0);
    g.settle();
    assert_eq!(
        g.handle.size(),
        GridDimensions {
            columns: 40,
            rows: 10
        }
    );
    assert!(g.sizes.borrow().is_empty(), "{:?}", g.sizes.borrow());
}

/// Cells round to device pixels, so their size depends on the window's
/// scale: a fixed grid's natural size is whole cells at that scale, not at
/// 1×, and follows the window to another scale.
#[test]
fn a_fixed_size_follows_the_windows_scale() {
    // A size whose cells round differently at 1× and 2×.
    let size = (100..400)
        .map(|tenths| tenths as f32 / 10.0)
        .find(|&size| {
            let style = TextStyle::new(size).family(FontFamily::Mono);
            let one = HeuristicMeasurer.cell_metrics(&style, 1.0);
            let two = HeuristicMeasurer.cell_metrics(&style, 2.0);
            one.width != two.width
        })
        .expect("a size that rounds differently");
    let mut g = G::new(move |grid| {
        grid.font_size(size).size(GridSize::Fixed {
            columns: 40,
            rows: 10,
        })
    });
    let id = g.id();
    let at_one = g.metrics();
    for scale in [2.0, 1.0] {
        g.ui.set_scale(W, scale);
        g.settle();
        let m = g.metrics();
        if scale == 2.0 {
            assert_ne!(m, at_one, "measured again at 2×");
        }
        let frame = g.ui.widget(id).frame;
        assert!(
            (frame.width - 40.0 * m.width).abs() < 0.01
                && (frame.height - 10.0 * m.height).abs() < 0.01,
            "{scale}×: {frame:?} for {m:?}"
        );
        assert_eq!(
            g.handle.size(),
            GridDimensions {
                columns: 40,
                rows: 10
            }
        );
    }
}

// ---------------------------------------------------------------------------
// §6.3: font and line height

/// The default metrics with another body font size.
struct Body(f32);

impl aluminium_core::PlatformMetrics for Body {
    fn control_metrics(
        &self,
        kind: WidgetKind,
        size: ControlSize,
    ) -> aluminium_core::ControlMetrics {
        aluminium_core::DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> TextStyle {
        TextStyle::new(self.0)
    }
    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        aluminium_core::DefaultMetrics.system_color(color, appearance)
    }
}

#[test]
fn the_font_is_the_body_size_unless_set() {
    // The platform's body size, whatever it is.
    for body in [11.0, 17.0] {
        let handle = CellGridHandle::new();
        let content = handle.clone();
        let mut ui = HeadlessUi::with_metrics(
            App::new().window(Window::new("t", move || CellGrid::new(&content).into())),
            Body(body),
        );
        ui.flush();
        let id = ui.only(WidgetKind::CellGrid);
        let m = ui.grid(id).metrics.expect("cell metrics sent");
        assert_eq!(m.font_size, body);
    }
    let g = G::new(|grid| grid);
    let body = g.metrics();
    let size = body.font_size * 2.0;
    let g = G::new(move |grid| grid.font_size(size));
    let big = g.metrics();
    assert_eq!(big.font_size, body.font_size * 2.0);
    assert!(big.width > body.width && big.height > body.height);
    // Only monospaced families: System is refused, and Mono kept.
    let g = G::new(|grid| grid.font(FontFamily::System));
    assert_eq!(g.metrics(), body);
}

/// Built again with other options and its widget kept: an idle grid, whose
/// frame timer has stopped, takes them up without waiting for a write.
#[test]
fn an_idle_grid_built_again_takes_its_new_options() {
    let size = signal(13.0f32);
    let handle = CellGridHandle::new();
    let sizes: Rc<RefCell<Vec<GridDimensions>>> = Rc::default();
    let mut ui = {
        let (handle, sizes) = (handle.clone(), sizes.clone());
        HeadlessUi::new(
            App::new().window(
                Window::new("t", move || {
                    let (handle, sizes) = (handle.clone(), sizes.clone());
                    Dyn::new(move || {
                        let sizes = sizes.clone();
                        CellGrid::new(&handle)
                            .font_size(size.get())
                            .on_resize(move |s| sizes.borrow_mut().push(s))
                            .into()
                    })
                    .into()
                })
                .size(640.0, 480.0),
            ),
        )
    };
    let settle = |ui: &mut HeadlessUi| {
        ui.flush();
        for _ in 0..4 {
            ui.advance_timers(16);
        }
        ui.flush();
    };
    handle.sender().update(|f| {
        f.put(0, 0, "on", CellStyle::new());
    });
    settle(&mut ui);
    let id = ui.only(WidgetKind::CellGrid);
    let before = *sizes.borrow().last().expect("a size");

    size.set(26.0);
    settle(&mut ui);
    assert_eq!(ui.only(WidgetKind::CellGrid), id, "the widget is kept");
    let after = *sizes.borrow().last().unwrap();
    assert!(
        after.columns < before.columns && after.rows < before.rows,
        "{before:?} became {after:?}"
    );
    let metrics = ui.grid(id).metrics.expect("cell metrics sent");
    assert_eq!(metrics.font_size, 26.0);
}

/// The backend draws what the core measured: the font family is sent,
/// and paint 0 carries the terminal background the colours were solved
/// against.
#[test]
fn the_backend_gets_the_font_family_and_the_background() {
    let g = G::new(|grid| grid);
    assert_eq!(g.ui.widget(g.id()).font_family, FontFamily::Mono);
    assert!(g.viewport().paints[&0].background.is_some());
    // A named family is sent as named.
    let g = G::new(|grid| grid.font(FontFamily::named("Typable Mono")));
    assert_eq!(
        g.ui.widget(g.id()).font_family,
        FontFamily::named("Typable Mono")
    );
    // A theme's own terminal background reaches the backend as given.
    let custom = Rgba::rgb(40, 30, 20);
    let handle = CellGridHandle::new();
    let mut ui = {
        let handle = handle.clone();
        HeadlessUi::new(
            App::new()
                .map_theme(move |mut theme| {
                    theme.components.terminal.background = Some(custom.into());
                    theme
                })
                .window(Window::new("t", move || CellGrid::new(&handle).into())),
        )
    };
    ui.flush();
    let id = ui.only(WidgetKind::CellGrid);
    assert_eq!(
        ui.grid(id).state.viewport.paints[&0].background,
        Some(ColorValue::Rgba(custom))
    );
}

#[test]
fn line_height_is_the_fonts_own_unless_set() {
    let g = G::new(|grid| grid);
    let natural = g.metrics();
    let g = G::new(|grid| grid.line_height(1.5));
    let tall = g.metrics();
    assert!(tall.height > natural.height, "{tall:?} {natural:?}");
    assert_eq!(tall.width, natural.width);
}

// ---------------------------------------------------------------------------
// §6.3: colours and contrast

#[test]
fn colours_are_the_themes_unless_a_palette_is_given() {
    let mut g = G::new(|grid| grid);
    g.write(|f| {
        f.put(0, 0, "red", CellStyle::new().foreground(Ansi::Red));
    });
    let themed = g.paint_at(0, 0).foreground;
    // The default text and the red are the theme's, and differ.
    assert_ne!(themed, g.paint_at(0, 5).foreground);
    let mut palette = [Rgba::rgb(0, 0, 0); 16];
    palette[1] = Rgba::rgb(1, 2, 3);
    let mut g = G::new(move |grid| grid.palette(TerminalPalette(palette)));
    g.write(|f| {
        f.put(0, 0, "red", CellStyle::new().foreground(Ansi::Red));
    });
    assert_eq!(
        g.paint_at(0, 0).foreground,
        ColorValue::Rgba(Rgba::rgb(1, 2, 3))
    );
    assert_ne!(g.paint_at(0, 0).foreground, themed);
}

#[test]
fn colours_are_shown_as_given_unless_a_minimum_contrast_is_set() {
    let pale = Rgba::rgb(250, 250, 250);
    let mut g = G::new(|grid| grid);
    g.write(|f| {
        f.put(0, 0, "pale", CellStyle::new().foreground(pale));
    });
    assert_eq!(g.paint_at(0, 0).foreground, ColorValue::Rgba(pale));
    let mut g = G::new(|grid| grid.minimum_contrast(MinimumContrast::AtLeast(4.5)));
    g.write(|f| {
        f.put(0, 0, "pale", CellStyle::new().foreground(pale));
    });
    assert_ne!(g.paint_at(0, 0).foreground, ColorValue::Rgba(pale));
}

/// A true-colour program writes thousands of styles; those no cell uses
/// any more are dropped as it goes, and what is shown keeps its colours,
/// though the styles it uses were renumbered.
#[test]
fn styles_no_cell_uses_are_dropped_and_the_colours_stay() {
    let (a, b) = (Rgba::rgb(1, 2, 3), Rgba::rgb(4, 5, 6));
    let last = Rgba::rgb(200, 100, 50);
    let mut g = G::new(|grid| grid);
    // Shown before the table is compacted, and not written again.
    g.write(|f| {
        f.put(1, 0, "a", CellStyle::new().foreground(a));
        f.put(1, 1, "b", CellStyle::new().foreground(b));
    });
    assert_eq!(g.paint_at(1, 1).foreground, ColorValue::Rgba(b));
    // Over a thousand colours on another cell, in one update: the table is
    // compacted once, the cell written over first, so `a` and `b` move up.
    g.write(|f| {
        for n in 0..1_100u32 {
            let style = CellStyle::new().foreground(Rgba::rgb(9, (n >> 8) as u8, n as u8));
            f.put(0, 0, "x", style);
        }
        f.put(0, 0, "z", CellStyle::new().foreground(last));
    });
    assert_eq!(g.rows()[..2], ["z", "ab"]);
    assert_eq!(g.paint_at(0, 0).foreground, ColorValue::Rgba(last));
    assert_eq!(g.paint_at(1, 0).foreground, ColorValue::Rgba(a));
    assert_eq!(g.paint_at(1, 1).foreground, ColorValue::Rgba(b));
    let styles = g.handle.sender().update(|f| f.style_count());
    assert!(styles < 1_024, "{styles} styles kept");
}

#[test]
fn a_theme_change_resends_the_paints_and_no_text() {
    let mut g = G::new(|grid| grid);
    g.write(|f| {
        f.put(0, 0, "text", CellStyle::new().foreground(Ansi::Blue));
    });
    let before = g.viewport().clone();
    let light = g.paint_at(0, 0);
    g.ui.set_appearance(Appearance::Dark);
    g.settle();
    let after = g.viewport().clone();
    assert_ne!(g.paint_at(0, 0), light, "the blue is solved for dark");
    assert_eq!(after.cells, before.cells, "the same cells, by paint id");
    assert_eq!(after.rows_text(), before.rows_text());
}

// ---------------------------------------------------------------------------
// §6.3: history

#[test]
fn the_history_keeps_ten_thousand_lines_unless_set() {
    let mut g = G::new(|grid| grid);
    let rows = g.handle.size().rows as u64;
    g.output(0..200);
    let text = g.handle.text();
    assert_eq!(text.first_line(), 0, "all 200 kept");
    assert_eq!(text.screen_line(), 200);
    let mut g = G::new(|grid| grid.history(History::Lines(50)));
    g.output(0..200);
    let text = g.handle.text();
    assert_eq!(text.screen_line() - text.first_line(), 50);
    let mut g = G::new(|grid| grid.history(History::None));
    g.output(0..200);
    let text = g.handle.text();
    assert_eq!(text.first_line(), text.screen_line());
    assert_eq!(text.end_line() - text.screen_line(), rows);
}

// ---------------------------------------------------------------------------
// §6.3: following output, and typing while scrolled up

#[test]
fn new_output_leaves_a_scrolled_up_view_unless_follow_says_otherwise() {
    for (follow, stays) in [(None, true), (Some(Follow::Always), false)] {
        let mut g = G::new(move |grid| match follow {
            Some(f) => grid.follow(f),
            None => grid,
        });
        let id = g.id();
        g.output(0..100);
        g.ui.scroll_cells(id, 10.0);
        g.settle();
        assert_eq!(g.viewport().top_line, 10);
        g.output(100..110);
        let top = g.viewport().top_line;
        if stays {
            assert_eq!(top, 10, "{follow:?}");
        } else {
            assert_eq!(top, g.handle.text().screen_line(), "{follow:?}");
        }
    }
    // At the end, the view follows output by default, and not with Never.
    let mut g = G::new(|grid| grid);
    g.output(0..100);
    assert_eq!(g.viewport().top_line, 100);
    let mut g = G::new(|grid| grid.follow(Follow::Never));
    g.output(0..100);
    assert_eq!(g.viewport().top_line, 0);
}

#[test]
fn typing_while_scrolled_up_returns_to_the_end_unless_turned_off() {
    for back in [true, false] {
        let mut g = G::new(move |grid| grid.scroll_on_input(back));
        let id = g.id();
        g.output(0..100);
        g.ui.focus(id);
        g.ui.scroll_cells(id, 5.0);
        g.settle();
        g.ui.type_cells(id, "x");
        g.settle();
        let top = g.viewport().top_line;
        assert_eq!(top == 100, back, "scroll_on_input({back}): top {top}");
    }
}

// ---------------------------------------------------------------------------
// §6.3: cursor

#[test]
fn the_cursor_blinks_at_the_platform_rate_unless_set_and_is_steady_without_focus() {
    let cursor = |g: &G| g.viewport().cursor.expect("cursor shown");
    let mut g = G::new(|grid| grid);
    let id = g.id();
    // An interactive grid shows the default before the app sets one: a
    // block at the origin.
    assert_eq!((cursor(&g).row, cursor(&g).column), (0, 0));
    assert_eq!(cursor(&g).shape, CursorShape::Block);
    g.write(|f| f.cursor(Some(CellCursor::new(2, 3))));
    assert_eq!((cursor(&g).row, cursor(&g).column), (2, 3));
    assert!(!cursor(&g).blink, "unfocused: steady");
    g.ui.focus(id);
    g.settle();
    assert!(cursor(&g).blink, "focused: blinks");
    // Reduced motion steadies it.
    let mut env = Environment::default();
    env.reduce_motion = true;
    g.ui.set_environment(env);
    g.settle();
    assert!(!cursor(&g).blink, "reduced motion");
    // `Always` blinks even then; `Never` never does.
    let mut g = G::new(|grid| grid.cursor_blink(CursorBlink::Always));
    let id = g.id();
    g.ui.set_environment(env);
    g.write(|f| f.cursor(Some(CellCursor::new(0, 0))));
    g.ui.focus(id);
    g.settle();
    assert!(cursor(&g).blink);
    let mut g = G::new(|grid| grid.cursor_blink(CursorBlink::Never));
    let id = g.id();
    g.write(|f| f.cursor(Some(CellCursor::new(0, 0))));
    g.ui.focus(id);
    g.settle();
    assert!(!cursor(&g).blink);
}

/// §6.3's cursor default follows the mode: a fresh interactive grid shows
/// the blinking block, a read-only one none. The app overrides either way,
/// and once it has chosen, the default never comes back.
#[test]
fn the_cursor_is_shown_by_default_only_on_an_interactive_grid() {
    // Interactive (an input handler): the block at the origin, blinking
    // once focused; hidden by the app, it stays hidden.
    let mut g = G::new(|grid| grid);
    let id = g.id();
    let shown = g.viewport().cursor.expect("an interactive grid's cursor");
    assert_eq!(
        (shown.row, shown.column, shown.shape),
        (0, 0, CursorShape::Block)
    );
    g.ui.focus(id);
    g.settle();
    assert!(g.viewport().cursor.unwrap().blink);
    g.write(|f| f.cursor(None));
    assert_eq!(g.viewport().cursor, None);
    g.write(|f| {
        f.put(0, 0, "more", CellStyle::new());
    });
    assert_eq!(g.viewport().cursor, None, "the app's choice holds");
    // Read-only: none, unless the app shows one.
    let mut g = G::read_only(|grid| grid);
    assert_eq!(g.viewport().cursor, None);
    g.write(|f| f.cursor(Some(CellCursor::new(1, 2))));
    let shown = g.viewport().cursor.expect("the app's cursor");
    assert_eq!((shown.row, shown.column), (1, 2));
    // The mode override decides too: interactive without a handler.
    let g = G::read_only(|grid| grid.mode(GridMode::Interactive));
    assert!(g.viewport().cursor.is_some());
    let g = G::new(|grid| grid.mode(GridMode::ReadOnly));
    assert_eq!(g.viewport().cursor, None);
}

// ---------------------------------------------------------------------------
// §6.3: pointer and selection

#[test]
fn dragging_selects_unless_the_program_takes_the_mouse() {
    let mut g = G::new(|grid| grid);
    g.write(|f| {
        f.put(0, 0, "hello world", CellStyle::new());
    });
    g.drag((0, 0), (0, 4), Modifiers::NONE, 1);
    assert_eq!(g.handle.selected_text().as_deref(), Some("hello"));
    assert_eq!(g.viewport().selection, [CellSpan::new(0, 0, 5)]);
    // A click without a drag clears it.
    g.drag((0, 2), (0, 2), Modifiers::NONE, 1);
    assert_eq!(g.handle.selected_text(), None);
    assert!(g.viewport().selection.is_empty());

    let mode = signal(CellMouse::Report);
    let mut g = G::new(move |grid| grid.mouse(mode));
    g.write(|f| {
        f.put(0, 0, "hello world", CellStyle::new());
    });
    g.inputs();
    g.drag((0, 0), (0, 4), Modifiers::NONE, 1);
    let actions: Vec<_> = g
        .inputs()
        .into_iter()
        .filter_map(|i| match i {
            CellInput::Pointer(p) => Some((p.action, p.row, p.column)),
            _ => None,
        })
        .collect();
    assert_eq!(
        actions,
        [
            (CellPointerAction::Press(PointerButton::Primary), 0, 0),
            (
                CellPointerAction::Move {
                    held: Some(PointerButton::Primary)
                },
                0,
                4
            ),
            (CellPointerAction::Release(PointerButton::Primary), 0, 4),
        ]
    );
    assert_eq!(g.handle.selected_text(), None);
    // Shift-drag still selects.
    g.drag((0, 6), (0, 10), Modifiers::SHIFT, 1);
    assert_eq!(g.handle.selected_text().as_deref(), Some("world"));
    // The signal turns reporting off again.
    mode.set(CellMouse::Select);
    g.drag((0, 0), (0, 4), Modifiers::NONE, 1);
    assert_eq!(g.handle.selected_text().as_deref(), Some("hello"));
}

/// A press that the program did not hear of is none of its own, also where it
/// selects nothing.
#[test]
fn an_unreported_press_has_no_release() {
    let mode = signal(CellMouse::Select);
    let mut g = G::new(move |grid| grid.mouse(mode).selectable(false));
    let (x, y) = g.at(0, 1);
    for cancelled in [false, true] {
        mode.set(CellMouse::Select);
        g.settle();
        g.ui.pointer_down(W, x, y, PointerButton::Primary);
        mode.set(CellMouse::Report);
        g.settle();
        match cancelled {
            true => g.ui.pointer_cancel(),
            false => g.ui.pointer_up(W, x, y, PointerButton::Primary),
        }
        let inputs = g.inputs();
        let told = |i: &CellInput| matches!(i, CellInput::Pointer(_));
        assert!(!inputs.iter().any(told), "{cancelled}: {inputs:?}");
    }
}

/// The app's answer to a press may build the grid again. Its release comes all
/// the same if the widget is kept; with the widget the press goes, and is no
/// part of what the user does to the next one.
#[test]
fn a_press_belongs_to_the_widget() {
    for kept in [true, false] {
        let (built, there) = (signal(0), signal(true));
        let handle = CellGridHandle::new();
        let heard: Rc<RefCell<Vec<CellPointerAction>>> = Rc::default();
        let hears = heard.clone();
        let mut ui = HeadlessUi::new(
            App::new().window(
                Window::new("t", move || {
                    let (handle, hears) = (handle.clone(), hears.clone());
                    Dyn::new(move || {
                        built.get();
                        if !there.get() {
                            return Text::new("Gone").into();
                        }
                        let hears = hears.clone();
                        CellGrid::new(&handle)
                            .mouse(CellMouse::Report)
                            .on_input(move |input| {
                                let CellInput::Pointer(p) = input else {
                                    return;
                                };
                                hears.borrow_mut().push(p.action);
                                if matches!(p.action, CellPointerAction::Press(_)) {
                                    built.update(|n| *n += 1);
                                }
                            })
                            .into()
                    })
                    .into()
                })
                .size(640.0, 480.0),
            ),
        );
        let button = PointerButton::Primary;
        let id = ui.only(WidgetKind::CellGrid);
        ui.pointer_down(W, 20.0, 20.0, button);
        ui.flush();
        assert_eq!(ui.only(WidgetKind::CellGrid), id, "it is kept");
        if !kept {
            for on in [false, true] {
                there.set(on);
                ui.flush();
            }
            assert_ne!(ui.only(WidgetKind::CellGrid), id, "it is another");
            // The user selects in it.
            ui.pointer_down_with(W, 20.0, 20.0, button, Modifiers::SHIFT, 1);
        }
        ui.pointer_up(W, 20.0, 20.0, button);
        let mut told = vec![CellPointerAction::Press(button)];
        told.extend(kept.then_some(CellPointerAction::Release(button)));
        assert_eq!(*heard.borrow(), told, "kept: {kept}");
    }
}

/// A program that hears a press and no release stays in its drag, so it hears
/// one, once, however the press ends, at the last cell it was told of where the
/// pointer is taken away. Nothing ends for it that it has not heard begin.
#[test]
fn a_reported_press_is_released_however_it_ends() {
    use CellPointerAction::{Move, Press, Release};
    let button = PointerButton::Primary;
    let held = Some(button);
    let whole = |last| {
        vec![
            (Press(button), 0, 1),
            (Move { held }, 1, 3),
            (Release(button), 1, last),
        ]
    };
    let mode = signal(CellMouse::Report);
    let mut g = G::new(move |grid| grid.mouse(mode));
    let told = |g: &G| -> Vec<_> {
        let of = |i| match i {
            CellInput::Pointer(p) => Some((p.action, p.row, p.column)),
            _ => None,
        };
        g.inputs().into_iter().filter_map(of).collect()
    };
    for (how, shift, last) in [
        ("up", Modifiers::NONE, 5),
        ("cancel", Modifiers::NONE, 3),
        ("up", Modifiers::SHIFT, 5),
        ("off, up", Modifiers::NONE, 5),
        ("off, cancel", Modifiers::NONE, 3),
    ] {
        mode.set(CellMouse::Report);
        g.settle();
        g.inputs();
        let (x, y) = g.at(0, 1);
        g.ui.pointer_down(W, x, y, button);
        // With Shift held after it.
        let id = g.id();
        let frame = g.ui.absolute_frame(id);
        let goes_on = |g: &mut G, phase, (x, y): (f32, f32)| {
            let event = PointerEvent::new(id, phase, x - frame.x, y - frame.y);
            g.ui.deliver(Event::Pointer(event.button(held).modifiers(shift)));
        };
        let at = g.at(1, 3);
        goes_on(&mut g, PointerPhase::Move, at);
        if how.starts_with("off") {
            mode.set(CellMouse::Select);
            g.settle();
        }
        let at = g.at(1, 5);
        if how.ends_with("cancel") {
            g.ui.pointer_cancel();
        } else {
            goes_on(&mut g, PointerPhase::Up, at);
        }
        assert_eq!(told(&g), whole(last), "{how}, {shift:?}");
        assert_eq!(g.handle.selected_text(), None, "{how}");
        // Once: what ends nothing says nothing.
        g.ui.pointer_cancel();
        assert_eq!(told(&g), [], "{how}: again");
    }
    // A drag that selects, by the mode or with Shift, is none of the program's,
    // whatever the mode is as it ends.
    for by_shift in [false, true] {
        for cancelled in [false, true] {
            mode.set(match by_shift {
                true => CellMouse::Report,
                false => CellMouse::Select,
            });
            g.settle();
            g.inputs();
            let (x, y) = g.at(0, 1);
            let shift = match by_shift {
                true => Modifiers::SHIFT,
                false => Modifiers::NONE,
            };
            g.ui.pointer_down_with(W, x, y, button, shift, 1);
            mode.set(CellMouse::Report);
            g.settle();
            match cancelled {
                true => g.ui.pointer_cancel(),
                false => g.ui.pointer_up(W, x, y, button),
            }
            assert_eq!(told(&g), [], "shift: {by_shift}, cancelled: {cancelled}");
        }
    }
}

#[test]
fn double_and_triple_clicks_and_alt_drag_select_words_lines_and_blocks() {
    let mut g = G::new(|grid| grid);
    g.write(|f| {
        f.put(0, 0, "cargo test --release", CellStyle::new());
        f.put(1, 0, "abcdef", CellStyle::new());
        f.put(2, 0, "ghijkl", CellStyle::new());
    });
    g.drag((0, 7), (0, 7), Modifiers::NONE, 2);
    assert_eq!(g.handle.selected_text().as_deref(), Some("test"));
    g.drag((0, 7), (0, 7), Modifiers::NONE, 3);
    assert_eq!(
        g.handle.selected_text().as_deref(),
        Some("cargo test --release")
    );
    g.drag((1, 1), (2, 3), Modifiers::ALT, 1);
    assert_eq!(g.handle.selected_text().as_deref(), Some("bcd\nhij"));
    // Other separators make other words.
    let mut g = G::new(|grid| grid.word_separators(" -"));
    g.write(|f| {
        f.put(0, 0, "a.b.c --x", CellStyle::new());
    });
    g.drag((0, 2), (0, 2), Modifiers::NONE, 2);
    assert_eq!(g.handle.selected_text().as_deref(), Some("a.b.c"));
}

#[test]
fn selection_can_be_turned_off() {
    let mut g = G::new(|grid| grid.selectable(false));
    g.write(|f| {
        f.put(0, 0, "hello", CellStyle::new());
    });
    g.drag((0, 0), (0, 4), Modifiers::NONE, 1);
    assert_eq!(g.handle.selected_text(), None);
}

#[test]
fn writing_over_the_selection_clears_it_and_output_elsewhere_keeps_it() {
    let mut g = G::new(|grid| grid);
    g.write(|f| {
        f.put(0, 0, "hello world", CellStyle::new());
    });
    g.drag((0, 0), (0, 4), Modifiers::NONE, 1);
    g.write(|f| {
        f.put(3, 0, "elsewhere", CellStyle::new());
        f.put(0, 6, "WORLD", CellStyle::new());
    });
    assert_eq!(g.handle.selected_text().as_deref(), Some("hello"));
    // It stays on its text as output scrolls it into the history.
    g.output(0..3);
    assert_eq!(g.handle.selected_text().as_deref(), Some("hello"));
    assert_eq!(g.viewport().top_line, 3);
    g.ui.scroll_cells(g.id(), 0.0);
    g.settle();
    assert_eq!(g.viewport().selection, [CellSpan::new(0, 0, 5)]);
    // Writing over selected cells clears it.
    g.write(|f| {
        f.put(1, 0, "abcdef", CellStyle::new());
    });
    g.drag((4, 0), (4, 5), Modifiers::NONE, 1);
    assert_eq!(g.handle.selected_text().as_deref(), Some("abcdef"));
    g.write(|f| {
        f.put(1, 2, "X", CellStyle::new());
    });
    assert_eq!(g.handle.selected_text(), None);
}

/// A region scroll moves text to other line numbers: the selection goes
/// with it, either way, and is gone only when its text leaves the region
/// or the region cuts through it.
#[test]
fn a_selection_moves_with_text_a_region_scroll_moves() {
    let mut g = G::new(|grid| grid);
    g.write(|f| {
        f.put(0, 0, "status", CellStyle::new());
        f.put(2, 0, "hello", CellStyle::new());
    });
    g.drag((2, 0), (2, 4), Modifiers::NONE, 1);
    // Up one, below a status line.
    g.write(|f| {
        let rows = f.size().rows;
        f.scroll(1..rows, 1);
    });
    assert_eq!(g.rows()[1], "hello");
    assert_eq!(g.handle.selected_text().as_deref(), Some("hello"));
    assert_eq!(g.viewport().selection, [CellSpan::new(1, 0, 5)]);
    // Down two.
    g.write(|f| {
        let rows = f.size().rows;
        f.scroll(1..rows, -2);
    });
    assert_eq!(g.rows()[3], "hello");
    assert_eq!(g.handle.selected_text().as_deref(), Some("hello"));
    assert_eq!(g.viewport().selection, [CellSpan::new(3, 0, 5)]);
    // Out of the region: gone.
    g.write(|f| {
        f.scroll(1..4, 3);
    });
    assert_eq!(g.handle.selected_text(), None);

    // A region that cuts through a selection changes the text inside it.
    let mut g = G::new(|grid| grid);
    g.write(|f| {
        f.put(0, 0, "first", CellStyle::new());
        f.put(1, 0, "second", CellStyle::new());
        f.put(2, 0, "third", CellStyle::new());
    });
    g.drag((0, 0), (2, 4), Modifiers::NONE, 1);
    g.write(|f| {
        f.scroll(1..5, 1);
    });
    assert_eq!(g.handle.selected_text(), None);
}

/// More region scrolls in one frame than are tracked: a selection none of
/// them reached keeps its place; one inside them is gone (Astra r2 #9).
#[test]
fn a_selection_outside_too_many_region_scrolls_is_kept() {
    let scrolls = |f: &mut aluminium_core::cells::GridFrame| {
        for i in 0..257 {
            f.scroll(2..5, if i % 2 == 0 { 1 } else { -1 });
        }
    };
    let mut g = G::new(|grid| grid);
    g.write(|f| {
        f.put(0, 0, "status", CellStyle::new());
        f.put(3, 0, "inside", CellStyle::new());
        f.put(6, 0, "below", CellStyle::new());
    });
    g.drag((0, 1), (0, 1), Modifiers::NONE, 2);
    assert_eq!(g.handle.selected_text().as_deref(), Some("status"));
    g.write(scrolls);
    assert_eq!(g.handle.selected_text().as_deref(), Some("status"));
    assert_eq!(g.viewport().selection, [CellSpan::new(0, 0, 6)]);
    // Below the region too.
    g.drag((6, 1), (6, 1), Modifiers::NONE, 2);
    g.write(scrolls);
    assert_eq!(g.handle.selected_text().as_deref(), Some("below"));
    // Inside it: where its text went is not known.
    g.write(|f| {
        f.put(3, 0, "inside", CellStyle::new());
    });
    g.drag((3, 1), (3, 1), Modifiers::NONE, 2);
    assert_eq!(g.handle.selected_text().as_deref(), Some("inside"));
    g.write(scrolls);
    assert_eq!(g.handle.selected_text(), None);
}

/// A scroll and a write over the moved selection in one frame: the write
/// is checked against the selection's own text, not what its new line
/// numbers held before the scroll (Astra r2 #4).
#[test]
fn writing_over_a_selection_a_scroll_moved_in_the_same_frame_clears_it() {
    for (mode, clicks) in [("word", 2), ("line", 3)] {
        let mut g = G::new(|grid| grid);
        g.write(|f| {
            f.put(0, 0, "status", CellStyle::new());
            f.put(2, 0, "hello", CellStyle::new());
        });
        g.drag((2, 1), (2, 1), Modifiers::NONE, clicks);
        assert_eq!(g.handle.selected_text().as_deref(), Some("hello"), "{mode}");
        g.write(|f| {
            f.scroll(1..5, 1);
            f.put(1, 4, "X", CellStyle::new());
        });
        assert_eq!(g.rows()[1], "hellX", "{mode}");
        assert_eq!(g.handle.selected_text(), None, "{mode}");
    }
    // A write beside the moved word keeps it.
    let mut g = G::new(|grid| grid);
    g.write(|f| {
        f.put(1, 0, "abcdefghij", CellStyle::new());
        f.put(2, 0, "hello", CellStyle::new());
    });
    g.drag((2, 1), (2, 1), Modifiers::NONE, 2);
    g.write(|f| {
        f.scroll(1..5, 1);
        f.put(1, 8, "X", CellStyle::new());
    });
    assert_eq!(g.handle.selected_text().as_deref(), Some("hello"));
}

/// Text a scroll only moved is not new: it is not read out again.
#[test]
fn scrolled_text_is_not_announced_again() {
    let mut g = G::new(|grid| grid);
    g.write(|f| {
        let rows = f.size().rows;
        f.put(rows - 1, 0, "old", CellStyle::new());
    });
    assert_eq!(g.announcements(), ["old"]);
    std::thread::sleep(std::time::Duration::from_millis(1_050));
    g.write(|f| {
        let rows = f.size().rows;
        f.scroll(0..rows, 1);
        f.put(rows - 1, 0, "new", CellStyle::new());
    });
    assert_eq!(g.announcements(), ["new"]);
    // Nor in a region below a status line, either way.
    g.write(|f| {
        f.put(0, 0, "status", CellStyle::new());
    });
    g.announcements();
    std::thread::sleep(std::time::Duration::from_millis(1_050));
    g.write(|f| {
        let rows = f.size().rows;
        f.scroll(1..rows, 1);
        f.scroll(1..rows, -1);
        f.put(2, 0, "fresh", CellStyle::new());
    });
    assert_eq!(g.announcements(), ["fresh"]);
}

/// Lines of only white space, ideographic spaces included, are not read
/// out and do not use up the second's lines (Astra r2 #7).
#[test]
fn white_space_lines_are_not_announced() {
    let mut g = G::new(|grid| grid);
    g.write(|f| {
        let rows = f.size().rows;
        for _ in 0..5 {
            f.put(rows - 1, 0, "\u{3000}\u{3000}\u{3000}", CellStyle::new());
            f.scroll(0..rows, 1);
        }
        f.put(rows - 1, 0, "     ", CellStyle::new().bold());
        f.scroll(0..rows, 1);
        f.put(rows - 1, 0, "ready", CellStyle::new());
    });
    assert_eq!(g.announcements(), ["ready"]);
    // Five such rows at the top, scrolled into the history at once.
    let mut g = G::new(|grid| grid);
    g.write(|f| {
        for r in 0..5 {
            f.put(r, 0, "\u{3000}", CellStyle::new());
        }
        let rows = f.size().rows;
        f.scroll(0..rows, 5);
        f.put(0, 0, "ready", CellStyle::new());
    });
    assert_eq!(g.announcements(), ["ready"]);
}

// ---------------------------------------------------------------------------
// §6.3: copying

#[test]
fn copying_trims_blanks_and_joins_wrapped_lines_and_copy_on_select_is_off() {
    let mut g = G::new(|grid| grid);
    let columns = g.handle.size().columns;
    g.write(|f| {
        f.put(0, 0, &"a".repeat(columns as usize), CellStyle::new())
            .wrapped(true);
        f.put(1, 0, "bc   ", CellStyle::new());
        f.put(2, 0, "end", CellStyle::new());
    });
    g.drag((0, 0), (2, 2), Modifiers::NONE, 1);
    let expected = format!("{}bc\nend", "a".repeat(columns as usize));
    assert_eq!(g.handle.selected_text().as_deref(), Some(expected.as_str()));
    assert_eq!(g.ui.chrome.clipboard, None, "not copied by selecting");
    assert!(g.handle.copy());
    // Sent with the next batch.
    g.settle();
    assert_eq!(g.ui.chrome.clipboard.as_deref(), Some(expected.as_str()));

    let mut g = G::new(|grid| grid.copy_on_select(true));
    g.write(|f| {
        f.put(0, 0, "hello", CellStyle::new());
    });
    g.drag((0, 0), (0, 4), Modifiers::NONE, 1);
    assert_eq!(g.ui.chrome.clipboard.as_deref(), Some("hello"));
}

#[test]
fn ctrl_c_copies_a_selection_off_macos_unless_copy_key_says_otherwise() {
    let ctrl_c = (Key::Character('c'), Modifiers::CONTROL);
    let mut g = G::new(|grid| grid);
    g.platform(Platform::Linux);
    g.write(|f| {
        f.put(0, 0, "hello", CellStyle::new());
    });
    // No selection: the program gets it.
    g.press(ctrl_c.0, ctrl_c.1);
    assert!(g.inputs().contains(&CellInput::Key {
        key: ctrl_c.0,
        modifiers: ctrl_c.1
    }));
    g.drag((0, 0), (0, 4), Modifiers::NONE, 1);
    g.press(ctrl_c.0, ctrl_c.1);
    assert_eq!(g.ui.chrome.clipboard.as_deref(), Some("hello"));
    assert_eq!(g.handle.selected_text(), None, "copied and cleared");
    assert!(!g
        .inputs()
        .iter()
        .any(|i| matches!(i, CellInput::Key { .. })));

    let mut g = G::new(|grid| grid.copy_key(CopyKey::CtrlShiftOnly));
    g.platform(Platform::Linux);
    g.write(|f| {
        f.put(0, 0, "hello", CellStyle::new());
    });
    g.drag((0, 0), (0, 4), Modifiers::NONE, 1);
    g.press(ctrl_c.0, ctrl_c.1);
    assert_eq!(g.ui.chrome.clipboard, None);
    assert!(g.inputs().contains(&CellInput::Key {
        key: ctrl_c.0,
        modifiers: ctrl_c.1
    }));
    g.press(Key::Character('c'), ctrl_shift());
    assert_eq!(g.ui.chrome.clipboard.as_deref(), Some("hello"));
}

/// Ctrl-Insert is the old copy key: it copies and keeps the selection, as
/// Ctrl-Shift-C does; only Ctrl-C clears.
#[test]
fn ctrl_insert_copies_and_keeps_the_selection() {
    let mut g = G::new(|grid| grid);
    g.platform(Platform::Linux);
    g.write(|f| {
        f.put(0, 0, "hello", CellStyle::new());
    });
    g.drag((0, 0), (0, 4), Modifiers::NONE, 1);
    g.press(Key::Insert, Modifiers::CONTROL);
    assert_eq!(g.ui.chrome.clipboard.as_deref(), Some("hello"));
    assert_eq!(g.handle.selected_text().as_deref(), Some("hello"));
    g.press(Key::Character('c'), ctrl_shift());
    assert_eq!(g.handle.selected_text().as_deref(), Some("hello"));
}

// ---------------------------------------------------------------------------
// §6.3: Option, Tab, context menu

#[test]
fn option_types_characters_unless_it_is_meta() {
    let g = G::new(|grid| grid);
    assert!(!g.ui.grid(g.id()).option_as_meta);
    let g = G::new(|grid| grid.option_key(OptionKey::Meta));
    assert!(g.ui.grid(g.id()).option_as_meta);
}

/// Tab is the program's; Ctrl-Tab and Ctrl-Shift-Tab leave the grid, which
/// moves the focus itself in the window's Tab order (§6.4 step 2: no
/// platform's own traversal takes Ctrl-Tab from every view), and so does
/// Tab with `TabKey::MovesFocus`.
#[test]
fn tab_goes_to_the_program_unless_it_moves_focus_and_ctrl_tab_always_leaves() {
    let tab = CellInput::Key {
        key: Key::Tab,
        modifiers: Modifiers::NONE,
    };
    let mut g = G::new(|grid| grid);
    let id = g.id();
    let ok = g.ui.find_by_text("OK").expect("the default button");
    let cancel = g.ui.find_by_text("Cancel").expect("the cancel button");
    g.press(Key::Tab, Modifiers::NONE);
    assert!(g.inputs().contains(&tab));
    assert_eq!(g.ui.focused(), Some(id));
    // Ctrl-Tab leaves the grid for the next control: the program never
    // hears it, and the window's own traversal has nothing left to do.
    g.press(Key::Tab, Modifiers::CONTROL);
    assert!(!g
        .inputs()
        .iter()
        .any(|i| matches!(i, CellInput::Key { .. })));
    assert!(g.ui.core().key_consumed());
    assert_eq!(g.ui.focused(), Some(ok));
    // Ctrl-Shift-Tab goes back round, to the last control.
    g.ui.focus(id);
    g.press(Key::Tab, Modifiers::CONTROL | Modifiers::SHIFT);
    assert_eq!(g.ui.focused(), Some(cancel));

    let mut g = G::new(|grid| grid.tab_key(TabKey::MovesFocus));
    let ok = g.ui.find_by_text("OK").expect("the default button");
    g.press(Key::Tab, Modifiers::NONE);
    assert!(!g.inputs().contains(&tab));
    assert_eq!(g.ui.focused(), Some(ok));
}

/// With nothing else to focus, Ctrl-Tab goes on to the window.
#[test]
fn ctrl_tab_in_a_window_of_one_grid_goes_on() {
    let handle = CellGridHandle::new();
    let mut ui = {
        let handle = handle.clone();
        HeadlessUi::new(App::new().window(Window::new("t", move || {
            CellGrid::new(&handle).on_input(|_| {}).into()
        })))
    };
    let id = ui.only(WidgetKind::CellGrid);
    ui.focus(id);
    let ctrl = ui.platform_modifiers(Modifiers::CONTROL);
    ui.press_key(W, Key::Tab, ctrl);
    assert!(!ui.core().key_consumed());
    assert_eq!(ui.focused(), Some(id));
}

#[test]
fn the_context_menu_is_copy_paste_select_all_clear_unless_replaced_or_removed() {
    let mut g = G::new(|grid| grid);
    let id = g.id();
    g.write(|f| {
        f.put(0, 0, "hello", CellStyle::new());
    });
    assert!(g.ui.request_context_menu(id, 5.0, 5.0));
    for item in ["Copy", "Paste", "Select All", "Clear"] {
        assert!(g.ui.context_menu_item(&[item]).is_some(), "{item}");
    }
    g.ui.choose_context_menu_item(&["Select All"]).unwrap();
    g.settle();
    assert!(g
        .handle
        .selected_text()
        .is_some_and(|t| t.starts_with("hello")));
    assert!(g.ui.request_context_menu(id, 5.0, 5.0));
    g.ui.choose_context_menu_item(&["Clear"]).unwrap();
    g.settle();
    assert_eq!(g.rows()[0], "");

    let mut g =
        G::new(|grid| grid.context_menu(|| Menu::new("").item(MenuItem::new("Mine", || {}))));
    assert!(g.ui.request_context_menu(g.id(), 5.0, 5.0));
    assert!(g.ui.context_menu_item(&["Mine"]).is_some());
    assert!(g.ui.context_menu_item(&["Copy"]).is_none());
    let mut g = G::new(|grid| grid.no_context_menu());
    assert!(!g.ui.request_context_menu(g.id(), 5.0, 5.0));
}

// ---------------------------------------------------------------------------
// §6.3: announcements

#[test]
fn new_output_is_announced_five_lines_a_second_unless_turned_off() {
    let mut g = G::new(|grid| grid);
    g.announcements();
    g.write(|f| {
        f.put(0, 0, "Build finished", CellStyle::new());
    });
    assert_eq!(g.announcements(), ["Build finished"]);
    g.write(|f| {
        for row in 1..9 {
            f.put(row, 0, &format!("line {row}"), CellStyle::new());
        }
    });
    // The rest of this second's five, then a count of the others.
    assert_eq!(g.announcements(), ["line 1\nline 2\nline 3\nline 4"]);
    std::thread::sleep(std::time::Duration::from_millis(1_050));
    g.write(|f| {
        f.put(10, 0, "next", CellStyle::new());
    });
    assert_eq!(g.announcements(), ["and 4 more lines\nnext"]);

    let mut g = G::new(|grid| grid.announce(Announce::Off));
    g.announcements();
    g.write(|f| {
        f.put(0, 0, "quiet", CellStyle::new());
    });
    assert!(g.announcements().is_empty());
}

#[test]
fn an_echo_is_not_announced() {
    let mut g = G::new(|grid| grid);
    let id = g.id();
    g.announcements();
    // The app says so.
    g.write(|f| {
        f.put(0, 0, "$ ls", CellStyle::new());
        f.echo();
    });
    assert!(g.announcements().is_empty());
    // The grid guesses: what was just typed, at the cursor.
    g.ui.focus(id);
    g.ui.type_cells(id, "pwd");
    g.write(|f| {
        f.put(1, 0, "$ pwd", CellStyle::new());
        f.cursor(Some(CellCursor::new(1, 5)));
    });
    assert!(g.announcements().is_empty());
    g.write(|f| {
        f.put(2, 0, "/home", CellStyle::new());
        f.cursor(Some(CellCursor::new(3, 0)));
    });
    assert_eq!(g.announcements(), ["/home"]);
}

// ---------------------------------------------------------------------------
// §6.4: clipboard, history keys, pass-through

#[test]
fn paste_asks_the_backend_and_hands_the_text_to_the_program() {
    for platform in [Platform::MacOS, Platform::Linux] {
        let mut g = G::new(|grid| grid);
        g.platform(platform);
        g.ui.chrome.clipboard = Some("echo hi".into());
        let paste = match platform {
            Platform::MacOS => (Key::Character('v'), Modifiers::META),
            _ => (Key::Character('v'), ctrl_shift()),
        };
        g.press(paste.0, paste.1);
        assert!(
            g.inputs().contains(&CellInput::Paste("echo hi".into())),
            "{platform:?}"
        );
    }
    // A read-only grid does not paste.
    let mut g = G::read_only(|grid| grid);
    g.platform(Platform::Linux);
    g.ui.chrome.clipboard = Some("echo hi".into());
    g.press(Key::Character('v'), ctrl_shift());
    assert!(g.ui.grid(g.id()).sent.is_empty());
}

#[test]
fn select_all_and_copy_work_from_the_keyboard() {
    for platform in [Platform::MacOS, Platform::Linux] {
        let mut g = G::new(|grid| grid);
        g.platform(platform);
        g.write(|f| {
            f.put(0, 0, "one", CellStyle::new());
            f.put(1, 0, "two", CellStyle::new());
        });
        let (all, copy) = match platform {
            Platform::MacOS => (
                (Key::Character('a'), Modifiers::META),
                (Key::Character('c'), Modifiers::META),
            ),
            _ => (
                (Key::Character('a'), ctrl_shift()),
                (Key::Character('c'), ctrl_shift()),
            ),
        };
        g.press(all.0, all.1);
        g.press(copy.0, copy.1);
        let copied = g.ui.chrome.clipboard.clone().unwrap_or_default();
        assert!(copied.starts_with("one\ntwo"), "{platform:?}: {copied:?}");
    }
}

#[test]
fn shift_page_keys_scroll_the_history_and_plain_ones_only_when_read_only() {
    let mut g = G::new(|grid| grid);
    g.output(0..100);
    g.press(Key::PageUp, Modifiers::SHIFT);
    let rows = g.handle.size().rows as u64;
    assert_eq!(g.viewport().top_line, 100 - rows);
    g.press(Key::End, Modifiers::SHIFT);
    assert_eq!(g.viewport().top_line, 100);
    // Plain Page Up is the program's.
    g.press(Key::PageUp, Modifiers::NONE);
    assert_eq!(g.viewport().top_line, 100);
    assert!(g.inputs().contains(&CellInput::Key {
        key: Key::PageUp,
        modifiers: Modifiers::NONE
    }));
    // Read-only, it scrolls.
    let mut g = G::read_only(|grid| grid);
    g.output(0..100);
    g.press(Key::PageUp, Modifiers::NONE);
    assert_eq!(g.viewport().top_line, 100 - rows);
    g.press(Key::Home, Modifiers::NONE);
    assert_eq!(g.viewport().top_line, 0);
}

#[test]
fn pass_through_shortcuts_go_to_the_window_before_the_clipboard() {
    let paste = Shortcut::new(Key::Character('v'), ctrl_shift());
    let mut g = G::new(move |grid| grid.pass_through([paste]));
    g.platform(Platform::Linux);
    g.ui.chrome.clipboard = Some("x".into());
    g.press(Key::Character('v'), ctrl_shift());
    assert!(!g.ui.core().key_consumed());
    assert!(g.ui.grid(g.id()).sent.is_empty(), "no paste asked for");
}

// ---------------------------------------------------------------------------
// Assistive technology

#[test]
fn a_client_selects_through_the_core_and_reads_the_published_text() {
    let mut g = G::new(|grid| grid);
    let id = g.id();
    g.write(|f| {
        f.put(0, 0, "alpha beta", CellStyle::new());
        f.cursor(Some(CellCursor::new(0, 10)));
    });
    let text = g.ui.core().cell_text(id).unwrap();
    assert_eq!(text.caret, Some(TextPoint::new(0, 10)));
    g.ui.deliver(Event::CellSelectRequested {
        id,
        start: TextPoint::new(0, 6),
        end: TextPoint::new(0, 10),
    });
    g.settle();
    assert_eq!(g.handle.selected_text().as_deref(), Some("beta"));
    assert_eq!(g.viewport().selection, [CellSpan::new(0, 6, 4)]);
    let text = g.ui.core().cell_text(id).unwrap();
    assert_eq!(
        text.selection,
        Some((TextPoint::new(0, 6), TextPoint::new(0, 10)))
    );
}

/// The accessible value is what the grid shows: the history's lines in
/// view while the user reads them, the screen again at the end.
#[test]
fn the_accessible_value_follows_the_view_into_the_history() {
    use aluminium_core::cells::GridSize;
    let mut g = G::new(|grid| {
        grid.size(GridSize::Fixed {
            columns: 10,
            rows: 2,
        })
    });
    g.output(0..8);
    let id = g.id();
    let text = |g: &G| g.ui.core().cell_text(id).unwrap().visible_text();
    assert_eq!(text(&g), "line 6\nline 7");
    // The screen's two first rows went into the history before line 0.
    g.ui.scroll_cells(id, 3.0);
    g.settle();
    assert_eq!(g.rows()[0], "line 1");
    assert_eq!(text(&g), "line 1\nline 2");
    g.handle.scroll_to_end();
    g.settle();
    assert_eq!(text(&g), "line 6\nline 7");
}

#[test]
fn the_published_text_never_waits_for_a_writer() {
    let mut g = G::new(|grid| grid);
    let id = g.id();
    g.write(|f| {
        f.put(0, 0, "ready", CellStyle::new());
    });
    let sender = g.handle.sender();
    let (locked, release) = (
        std::sync::mpsc::channel::<()>(),
        std::sync::mpsc::channel::<()>(),
    );
    let (tell, wait) = (locked.0, release.1);
    let writer = std::thread::spawn(move || {
        sender.update(|f| {
            f.put(1, 0, "busy", CellStyle::new());
            tell.send(()).unwrap();
            wait.recv().unwrap();
        });
    });
    locked.1.recv().unwrap();
    let started = std::time::Instant::now();
    let text = g.ui.core().cell_text(id).unwrap();
    // A frame while the writer holds the lock: the UI does not wait.
    g.ui.advance_timers(16);
    g.ui.flush();
    assert!(started.elapsed() < std::time::Duration::from_millis(20));
    assert!(text.visible_text().starts_with("ready"));
    release.0.send(()).unwrap();
    writer.join().unwrap();
    g.settle();
    assert_eq!(g.rows()[1], "busy");
}

// ---------------------------------------------------------------------------
// The fallback

#[test]
fn without_the_capability_a_grid_is_monospaced_labels_in_a_scroll_view() {
    let mut caps = aluminium_core::headless::headless_capabilities();
    caps.cell_grid = false;
    let handle = CellGridHandle::new();
    let mut ui = {
        let handle = handle.clone();
        HeadlessUi::with_capabilities(
            App::new().window(Window::new("t", move || {
                CellGrid::new(&handle).on_input(|_| {}).into()
            })),
            caps,
        )
    };
    ui.flush();
    handle.sender().update(|f| {
        f.put(0, 0, "fallback", CellStyle::new().foreground(Ansi::Red));
        f.put(1, 0, "text", CellStyle::new());
    });
    ui.flush();
    for _ in 0..3 {
        ui.advance_timers(16);
    }
    ui.flush();
    assert!(ui.has_text("fallback"), "{:?}", ui.texts());
    assert!(ui.has_text("text"));
    assert!(ui.widgets.values().all(|w| w.kind != WidgetKind::CellGrid));
    ui.only(WidgetKind::Scroll);
}

/// What names the grid names its fallback: a test, or an assistive client,
/// finds it whether the capability is on or not.
/// The fallback shows the screen as it is when it mounts again, and has a
/// label for every row after a writer resizes the screen.
#[test]
fn the_fallback_shows_the_screen_on_remount_and_after_a_resize() {
    let mut caps = aluminium_core::headless::headless_capabilities();
    caps.cell_grid = false;
    let handle = CellGridHandle::new();
    let open = signal(true);
    let mut ui = {
        let handle = handle.clone();
        HeadlessUi::with_capabilities(
            App::new().window(Window::new("t", move || {
                let handle = handle.clone();
                show(
                    move || open.get(),
                    move || CellGrid::new(&handle).on_input(|_| {}).into(),
                )
            })),
            caps,
        )
    };
    let settle = |ui: &mut HeadlessUi| {
        ui.flush();
        for _ in 0..3 {
            ui.advance_timers(16);
        }
        ui.flush();
    };
    settle(&mut ui);
    handle.sender().update(|f| {
        f.put(0, 0, "persist", CellStyle::new());
    });
    settle(&mut ui);
    assert!(ui.has_text("persist"), "{:?}", ui.texts());
    // Closed and opened again on the same handle: no new write.
    open.set(false);
    settle(&mut ui);
    assert!(!ui.has_text("persist"));
    open.set(true);
    settle(&mut ui);
    assert!(ui.has_text("persist"), "after a remount: {:?}", ui.texts());
    // A writer grows the screen by a row and writes there (without
    // `cell_grid`, a fitting grid is the writer's size).
    let rows = handle.size().rows;
    handle.sender().update(|f| {
        let columns = f.size().columns;
        f.resize(columns, rows + 1);
        f.put(rows, 0, "new row", CellStyle::new());
    });
    settle(&mut ui);
    assert!(ui.has_text("new row"), "after growing: {:?}", ui.texts());
    // And shrinks it again: one label fewer.
    let labels = |ui: &HeadlessUi| {
        ui.widgets
            .values()
            .filter(|w| w.kind == WidgetKind::Label)
            .count()
    };
    let before = labels(&ui);
    handle.sender().update(|f| {
        let columns = f.size().columns;
        f.resize(columns, rows - 1);
    });
    settle(&mut ui);
    assert_eq!(labels(&ui), before - 2);
}

#[test]
fn the_fallback_keeps_the_grids_test_id_label_and_tooltip() {
    let mut caps = aluminium_core::headless::headless_capabilities();
    caps.cell_grid = false;
    let handle = CellGridHandle::new();
    let label = signal("Build log".to_string());
    let mut ui = {
        let handle = handle.clone();
        HeadlessUi::with_capabilities(
            App::new().window(Window::new("t", move || {
                CellGrid::new(&handle)
                    .label(label)
                    .tooltip("The last build")
                    .test_id("log")
                    .into()
            })),
            caps,
        )
    };
    ui.flush();
    let scroll = ui.only(WidgetKind::Scroll);
    assert_eq!(ui.find_by_test_id("log"), Some(scroll));
    let w = &ui.widgets[&scroll];
    assert_eq!(w.a11y_label.as_deref(), Some("Build log"));
    assert_eq!(w.tooltip.as_deref(), Some("The last build"));
    // A reactive label stays reactive.
    label.set("Test log".into());
    ui.flush();
    assert_eq!(ui.widgets[&scroll].a11y_label.as_deref(), Some("Test log"));
}

/// `.selectable(false)` turns off every way of selecting: the keyboard's
/// Select All, the handle's, assistive selection, and the menu's item.
#[test]
fn an_unselectable_grid_refuses_select_all_and_assistive_selection() {
    for (platform, all) in [
        (Platform::MacOS, Modifiers::META),
        (Platform::Linux, ctrl_shift()),
    ] {
        let mut g = G::new(|grid| grid.selectable(false));
        g.platform(platform);
        g.write(|f| {
            f.put(0, 0, "alpha beta", CellStyle::new());
        });
        g.press(Key::Character('a'), all);
        assert_eq!(g.handle.selected_text(), None, "{platform:?}");
    }
    let mut g = G::new(|grid| grid.selectable(false));
    let id = g.id();
    g.write(|f| {
        f.put(0, 0, "alpha beta", CellStyle::new());
    });
    g.handle.select_all();
    g.settle();
    assert_eq!(g.handle.selected_text(), None);
    g.ui.deliver(Event::CellSelectRequested {
        id,
        start: TextPoint::new(0, 6),
        end: TextPoint::new(0, 10),
    });
    g.settle();
    assert_eq!(g.handle.selected_text(), None);
    assert_eq!(g.ui.core().cell_text(id).unwrap().selection, None);
    assert!(g.ui.request_context_menu(id, 5.0, 5.0));
    assert!(g.ui.context_menu_item(&["Copy"]).is_some());
    assert!(g.ui.context_menu_item(&["Select All"]).is_none());
}

/// The documented pattern (`CellGrid`'s example): the handle is made in
/// the view and dropped there, kept only by the grid. Its contents survive
/// the mount, natively and in the fallback, and a sender kept elsewhere
/// still reaches the grid after it is mounted.
#[test]
fn a_grid_whose_handle_lives_only_in_the_view_keeps_its_contents() {
    use std::sync::{Arc, Mutex};
    for native in [true, false] {
        let mut caps = aluminium_core::headless::headless_capabilities();
        caps.cell_grid = native;
        type Kept = Arc<Mutex<Option<aluminium_core::cells::CellGridSender>>>;
        let kept: Kept = Arc::default();
        let (done_tx, done) = std::sync::mpsc::channel();
        let mut ui = {
            let kept = kept.clone();
            HeadlessUi::with_capabilities(
                App::new().window(Window::new("t", move || {
                    // As the example has it, a writer thread included.
                    let console = CellGridHandle::new();
                    let sender = console.sender();
                    let done_tx = done_tx.clone();
                    std::thread::spawn(move || {
                        sender.update(|frame| {
                            frame.put(
                                0,
                                0,
                                "$ cargo test",
                                CellStyle::new().foreground(Ansi::Green).bold(),
                            );
                            frame.cursor(Some(CellCursor::new(0, 12)));
                        });
                        let _ = done_tx.send(());
                    });
                    *kept.lock().unwrap() = Some(console.sender());
                    CellGrid::new(&console)
                        .label("build-01 console")
                        .on_input(|_| {})
                        .into()
                })),
                caps,
            )
        };
        done.recv().unwrap();
        let settle = |ui: &mut HeadlessUi| {
            ui.flush();
            for _ in 0..3 {
                ui.advance_timers(16);
            }
            ui.flush();
        };
        settle(&mut ui);
        let shows = |ui: &HeadlessUi, text: &str| match native {
            true => {
                let id = ui.only(WidgetKind::CellGrid);
                ui.grid(id)
                    .state
                    .viewport
                    .rows_text()
                    .iter()
                    .any(|r| r.contains(text))
            }
            false => ui.texts().iter().any(|t| t.contains(text)),
        };
        assert!(
            shows(&ui, "$ cargo test"),
            "native {native}: the example's write"
        );
        kept.lock().unwrap().as_ref().unwrap().update(|f| {
            f.put(1, 0, "late", CellStyle::new());
        });
        settle(&mut ui);
        assert!(shows(&ui, "late"), "native {native}: a write after mount");
    }
}

/// The view itself keeps its grid until it is mounted (Astra r3 #1): one
/// built outside any scope, written to, its handle dropped, and mounted
/// later still shows what was written, natively and in the fallback.
#[test]
fn a_grid_view_built_outside_any_scope_keeps_its_contents_until_mounted() {
    for native in [true, false] {
        let mut caps = aluminium_core::headless::headless_capabilities();
        caps.cell_grid = native;
        let view: View = {
            let console = CellGridHandle::new();
            console.sender().update(|f| {
                f.put(0, 0, "early", CellStyle::new());
            });
            CellGrid::new(&console).label("console").into()
        };
        let view = RefCell::new(Some(view));
        let mut ui = HeadlessUi::with_capabilities(
            App::new().window(Window::new("t", move || {
                view.borrow_mut()
                    .take()
                    .unwrap_or_else(|| Column::new().into())
            })),
            caps,
        );
        ui.flush();
        for _ in 0..3 {
            ui.advance_timers(16);
        }
        ui.flush();
        let shown = match native {
            true => {
                let id = ui.only(WidgetKind::CellGrid);
                ui.grid(id).state.viewport.rows_text()[0].starts_with("early")
            }
            false => ui.texts().iter().any(|t| t.contains("early")),
        };
        assert!(shown, "native {native}");
    }
}

/// A grid lives as long as the node it is mounted in (Astra r3 #1): in a
/// `show` child, it is freed when the child is removed, not kept until the
/// window goes, natively and in the fallback. Whether the grid is built in
/// the child or in the window's scope and only mounted in the child.
#[test]
fn a_grid_in_a_removed_child_is_freed() {
    for native in [true, false] {
        for built_in_child in [true, false] {
            let mut caps = aluminium_core::headless::headless_capabilities();
            caps.cell_grid = native;
            let shown = signal(true);
            let probe = Rc::new(());
            let freed = Rc::downgrade(&probe);
            let probe = RefCell::new(Some(probe));
            // Shared, not cloned: a clone would copy the probe's cell.
            let grid = Rc::new(move || -> View {
                let console = CellGridHandle::new();
                let probe = probe.borrow_mut().take();
                CellGrid::new(&console)
                    .label("console")
                    .on_input(move |_| {
                        let _ = &probe;
                    })
                    .into()
            });
            let mut ui = HeadlessUi::with_capabilities(
                App::new().window(Window::new("t", move || {
                    let child: Rc<dyn Fn() -> View> = if built_in_child {
                        let grid = grid.clone();
                        Rc::new(move || grid())
                    } else {
                        let view = RefCell::new(Some(grid()));
                        Rc::new(move || {
                            view.borrow_mut()
                                .take()
                                .unwrap_or_else(|| Column::new().into())
                        })
                    };
                    Column::new()
                        .child(Text::new("top"))
                        .child(show(move || shown.get(), move || child()))
                        .into()
                })),
                caps,
            );
            ui.flush();
            let case = format!("native {native}, built in the child {built_in_child}");
            assert!(freed.upgrade().is_some(), "{case}: alive while shown");
            shown.set(false);
            ui.flush();
            for _ in 0..3 {
                ui.advance_timers(16);
            }
            ui.flush();
            assert!(freed.upgrade().is_none(), "{case}: freed with its child");
        }
    }
}

/// A word or line selection keeps the cells it covered when the text
/// changes around it: text written beside it, with or without a scroll in
/// the same frame, is not taken in (Astra r3 #2).
#[test]
fn a_word_selection_does_not_grow_into_text_written_beside_it() {
    for scrolled in [true, false] {
        let mut g = G::new(|grid| grid);
        g.write(|f| {
            f.put(0, 0, "status", CellStyle::new());
            f.put(2, 0, "hello", CellStyle::new());
        });
        g.drag((2, 1), (2, 1), Modifiers::NONE, 2);
        assert_eq!(g.handle.selected_text().as_deref(), Some("hello"));
        g.write(|f| {
            let row = if scrolled {
                f.scroll(1..5, 1);
                1
            } else {
                2
            };
            f.put(row, 5, "X", CellStyle::new());
        });
        let row = if scrolled { 1 } else { 2 };
        assert_eq!(g.rows()[row], "helloX", "scrolled {scrolled}");
        assert_eq!(
            g.handle.selected_text().as_deref(),
            Some("hello"),
            "scrolled {scrolled}"
        );
        assert_eq!(
            g.viewport().selection,
            [CellSpan::new(row as u16, 0, 5)],
            "scrolled {scrolled}"
        );
    }
    // A line selection keeps its lines' cells.
    let mut g = G::new(|grid| grid);
    g.write(|f| {
        f.put(2, 0, "hello", CellStyle::new());
    });
    g.drag((2, 1), (2, 1), Modifiers::NONE, 3);
    g.write(|f| {
        f.scroll(1..5, 1);
        f.put(2, 0, "below", CellStyle::new());
    });
    assert_eq!(g.handle.selected_text().as_deref(), Some("hello"));
}

/// Writes on both sides of a selection, none on it, keep it: the cells
/// written are recorded as they were, not as one span from the first to
/// the last (Astra r3 #3). After a scroll, and on a row that stays put
/// beside more region scrolls than are tracked.
#[test]
fn writes_on_both_sides_of_a_selection_keep_it() {
    let both_sides = |f: &mut aluminium_core::cells::GridFrame, row: u16| {
        f.put(row, 0, "X", CellStyle::new());
        f.put(row, 7, "Y", CellStyle::new());
    };
    let mut g = G::new(|grid| grid);
    g.write(|f| {
        f.put(2, 2, "word", CellStyle::new());
    });
    g.drag((2, 3), (2, 3), Modifiers::NONE, 2);
    assert_eq!(g.handle.selected_text().as_deref(), Some("word"));
    g.write(|f| {
        f.scroll(1..5, 1);
        both_sides(f, 1);
    });
    assert_eq!(g.rows()[1], "X word Y");
    assert_eq!(g.handle.selected_text().as_deref(), Some("word"));

    let mut g = G::new(|grid| grid);
    g.write(|f| {
        f.put(0, 2, "word", CellStyle::new());
    });
    g.drag((0, 3), (0, 3), Modifiers::NONE, 2);
    g.write(|f| {
        for i in 0..257 {
            f.scroll(2..5, if i % 2 == 0 { 1 } else { -1 });
        }
        both_sides(f, 0);
    });
    assert_eq!(g.rows()[0], "X word Y");
    assert_eq!(g.handle.selected_text().as_deref(), Some("word"));
}

/// Astra r3 #4 through the grid: a double click on the right half of a
/// wide character ending a line selects it, alone or with a combining
/// mark, and the backend is sent a span of both its cells.
#[test]
fn a_double_click_on_a_line_ending_wide_cluster_selects_both_cells() {
    for cluster in ["界", "界\u{301}"] {
        let mut g = G::new(|grid| grid);
        g.write(|f| {
            f.put(1, 0, cluster, CellStyle::new());
        });
        g.drag((1, 1), (1, 1), Modifiers::NONE, 2);
        assert_eq!(
            g.handle.selected_text().as_deref(),
            Some(cluster),
            "{cluster:?}"
        );
        assert_eq!(
            g.viewport().selection,
            [CellSpan::new(1, 0, 2)],
            "{cluster:?}"
        );
    }
}

/// More region scrolls than are tracked reach only their region: the rows
/// right above and right below it keep their selections (Astra r3 #6).
#[test]
fn rows_next_to_an_overflowing_scroll_region_keep_their_selection() {
    for (row, word) in [(1u16, "status"), (5, "below")] {
        let mut g = G::new(|grid| grid);
        g.write(|f| {
            f.put(row, 0, word, CellStyle::new());
            f.put(3, 0, "inside", CellStyle::new());
        });
        g.drag((row, 1), (row, 1), Modifiers::NONE, 2);
        g.write(|f| {
            for i in 0..257 {
                f.scroll(2..5, if i % 2 == 0 { 1 } else { -1 });
            }
        });
        assert_eq!(g.rows()[row as usize], word);
        assert_eq!(g.handle.selected_text().as_deref(), Some(word), "row {row}");
    }
}

/// One handle mounted in a host without `cell_grid`, then (that host
/// gone) in one with it, and the other way: each mount shows the screen
/// its own way, not as the mount before it (Astra r4 #1).
#[test]
fn a_grid_remounted_in_a_host_with_other_capabilities_shows_its_screen() {
    let settle = |ui: &mut HeadlessUi| {
        ui.flush();
        for _ in 0..3 {
            ui.advance_timers(16);
        }
        ui.flush();
    };
    let shows = |ui: &HeadlessUi, native: bool, text: &str| match native {
        true => {
            let id = ui.only(WidgetKind::CellGrid);
            ui.grid(id)
                .state
                .viewport
                .rows_text()
                .iter()
                .any(|r| r.contains(text))
        }
        false => ui.texts().iter().any(|t| t.contains(text)),
    };
    for (first, then) in [(false, true), (true, false)] {
        let handle = CellGridHandle::new();
        let mount = |native: bool| {
            let mut caps = aluminium_core::headless::headless_capabilities();
            caps.cell_grid = native;
            let handle = handle.clone();
            HeadlessUi::with_capabilities(
                App::new().window(Window::new("t", move || {
                    CellGrid::new(&handle).label("console").into()
                })),
                caps,
            )
        };
        let case = format!("native {first} then {then}");
        let mut ui = mount(first);
        handle.sender().update(|f| {
            f.put(0, 0, "first", CellStyle::new());
        });
        settle(&mut ui);
        assert!(shows(&ui, first, "first"), "{case}: the first mount");
        drop(ui);
        let mut ui = mount(then);
        settle(&mut ui);
        assert!(shows(&ui, then, "first"), "{case}: the second mount");
        handle.sender().update(|f| {
            f.put(1, 0, "second", CellStyle::new());
        });
        settle(&mut ui);
        assert!(shows(&ui, then, "second"), "{case}: a write after it");
    }
}

/// A cluster is as wide as the writer drew it: `❤️` (a heart and VS16) is
/// two cells though its first character alone is one. A double click on
/// its right cell at the end of a line selects it, and a history row the
/// screen's edge cuts through it does not read it out (Astra r4 #2).
#[test]
fn a_cluster_is_as_wide_as_it_was_drawn() {
    let mut g = G::new(|grid| grid);
    g.write(|f| {
        f.put(1, 0, "❤\u{fe0f}", CellStyle::new());
    });
    g.drag((1, 1), (1, 1), Modifiers::NONE, 2);
    assert_eq!(g.handle.selected_text().as_deref(), Some("❤\u{fe0f}"));
    assert_eq!(g.viewport().selection, [CellSpan::new(1, 0, 2)]);
}

/// A write beside a moved selection keeps it, whatever the row it moved
/// onto held before: the write is checked against the selection's own
/// cells, not widened by that row's old wide character (Astra r4 #3).
#[test]
fn a_write_beside_a_moved_selection_keeps_it_over_an_old_wide_character() {
    let mut g = G::new(|grid| grid);
    g.write(|f| {
        f.put(1, 0, "界", CellStyle::new());
        f.put(2, 1, "a", CellStyle::new());
    });
    g.drag((2, 1), (2, 1), Modifiers::NONE, 2);
    assert_eq!(g.handle.selected_text().as_deref(), Some("a"));
    g.write(|f| {
        f.scroll(1..5, 1);
        f.put(1, 0, "!", CellStyle::new());
    });
    assert_eq!(g.rows()[1], "!a");
    assert_eq!(g.handle.selected_text().as_deref(), Some("a"));
    assert_eq!(g.viewport().selection, [CellSpan::new(1, 1, 1)]);
}

/// Two grids built from one handle, each with its own recorded input, and
/// whether each is shown.
struct Two {
    ui: HeadlessUi,
    handle: CellGridHandle,
    a: Inputs,
    b: Inputs,
    show_a: Signal<bool>,
    show_b: Signal<bool>,
    /// How often the default button below the grids fired.
    pressed: Signal<u32>,
}

impl Two {
    fn new(show_a: bool, show_b: bool) -> Self {
        Self::with(show_a, show_b, |grid| {
            grid.size(GridSize::Fixed {
                columns: 40,
                rows: 4,
            })
        })
    }

    /// `make` finishes each grid.
    fn with(
        show_a: bool,
        show_b: bool,
        make: impl Fn(CellGrid) -> CellGrid + Clone + 'static,
    ) -> Self {
        let pressed = signal(0u32);
        let handle = CellGridHandle::new();
        let (a, b): (Inputs, Inputs) = (Rc::default(), Rc::default());
        let (show_a, show_b) = (signal(show_a), signal(show_b));
        let grid = {
            let handle = handle.clone();
            move |name: &'static str, inputs: Inputs| {
                make(
                    CellGrid::new(&handle)
                        .label(name)
                        .test_id(name)
                        .on_input(move |i| inputs.borrow_mut().push(i)),
                )
            }
        };
        let ui = {
            let (a, b) = (a.clone(), b.clone());
            HeadlessUi::new(
                App::new().window(
                    Window::new("t", move || {
                        let (grid_a, grid_b) = (grid.clone(), grid.clone());
                        let (a, b) = (a.clone(), b.clone());
                        Column::new()
                            .child(show(
                                move || show_a.get(),
                                move || grid_a("a", a.clone()).into(),
                            ))
                            .child(show(
                                move || show_b.get(),
                                move || grid_b("b", b.clone()).into(),
                            ))
                            .child(
                                Button::new("OK")
                                    .role(ButtonRole::Default)
                                    .on_click(move || pressed.update(|p| *p += 1)),
                            )
                            .into()
                    })
                    .size(640.0, 480.0),
                ),
            )
        };
        let mut two = Two {
            ui,
            handle,
            a,
            b,
            show_a,
            show_b,
            pressed,
        };
        two.settle();
        two
    }

    fn settle(&mut self) {
        self.ui.flush();
        for _ in 0..4 {
            self.ui.advance_timers(16);
        }
        self.ui.flush();
    }

    fn write(&mut self, row: u16, text: &str) {
        self.handle.sender().update(|f| {
            f.put(row, 0, text, CellStyle::new());
        });
        self.settle();
    }

    /// The one live grid widget, which must be `name`'s.
    fn live(&self, name: &str) -> WidgetId {
        let id = self.ui.only(WidgetKind::CellGrid);
        assert_eq!(
            self.ui.find_by_test_id(name),
            Some(id),
            "{name} is the live grid"
        );
        id
    }

    fn shows(&self, name: &str, text: &str) -> bool {
        let id = self.live(name);
        self.ui
            .grid(id)
            .state
            .viewport
            .rows_text()
            .iter()
            .any(|r| r.contains(text))
    }

    fn type_into(&mut self, name: &str, text: &str) {
        let id = self.live(name);
        self.ui.focus(id);
        self.ui.type_cells(id, text);
        self.settle();
    }

    fn typed(inputs: &Inputs) -> Vec<String> {
        inputs
            .borrow()
            .iter()
            .filter_map(|i| match i {
                CellInput::Text(t) => Some(t.clone()),
                _ => None,
            })
            .collect()
    }
}

/// A handle has one live view: a second view mounted while the first is
/// shown is refused. It is an empty, inert grid with nothing to say to
/// assistive clients, and the first keeps its output, its binding and its
/// own input callback (Astra r5).
#[test]
fn a_second_view_of_a_live_handle_is_refused_and_the_first_keeps_its_input() {
    let mut two = Two::new(true, true);
    two.write(0, "both");
    assert!(two.shows("a", "both"), "the first view shows the output");
    // The refused view is no grid (`live` checks a is the only one), so
    // takes no focus or input, and says nothing.
    assert!(
        !two.ui.a11y_tree().contains("\"b\""),
        "the refused view is hidden from assistive clients:\n{}",
        two.ui.a11y_tree()
    );
    two.type_into("a", "x");
    assert_eq!(Two::typed(&two.a), ["x"], "a's own callback gets a's input");
    assert!(two.b.borrow().is_empty(), "b's callback gets nothing");
    assert!(
        two.handle.warned_of_a_waiting_view(),
        "a view still waiting once the update settled is warned about"
    );
}

/// Mounting and removing a refused view leaves the live one bound: it
/// shows what is written after (Astra r5).
#[test]
fn removing_a_refused_view_leaves_the_live_one_bound() {
    let mut two = Two::new(true, false);
    two.write(0, "one");
    assert!(two.shows("a", "one"));
    two.show_b.set(true);
    two.settle();
    two.show_b.set(false);
    two.settle();
    two.write(1, "two");
    assert!(two.shows("a", "two"), "the live view shows a write after");
    two.type_into("a", "y");
    assert_eq!(Two::typed(&two.a), ["y"]);
    assert!(two.b.borrow().is_empty());
}

/// When the live view goes away the next one mounted binds as usual: it
/// shows the screen and gets its own input (Astra r5).
#[test]
fn after_the_live_view_goes_the_next_one_binds() {
    let mut two = Two::new(true, false);
    two.write(0, "kept");
    two.show_a.set(false);
    two.settle();
    two.show_b.set(true);
    two.settle();
    assert!(two.shows("b", "kept"), "the screen carries over");
    two.write(1, "after");
    assert!(two.shows("b", "after"));
    two.type_into("b", "z");
    assert_eq!(Two::typed(&two.b), ["z"]);
    assert!(Two::typed(&two.a).is_empty());
    // And a view refused while b is live binds once b goes and it is
    // mounted again.
    two.show_a.set(true);
    two.settle();
    two.live("b");
    two.show_b.set(false);
    two.show_a.set(false);
    two.settle();
    two.show_a.set(true);
    two.settle();
    assert!(two.shows("a", "after"));
}

/// A view rebuilt in place replaces the old one, which is disposed first:
/// that is not a second live view, so the new one binds and gets its own
/// callback (the round-4 rebuild ordering).
#[test]
fn a_view_rebuilt_in_place_takes_over_the_handle() {
    let handle = CellGridHandle::new();
    let typed: Rc<RefCell<Vec<(u32, String)>>> = Rc::default();
    let generation = signal(0u32);
    let mut ui = {
        let (handle, typed) = (handle.clone(), typed.clone());
        HeadlessUi::new(App::new().window(Window::new("t", move || {
            let (handle, typed) = (handle.clone(), typed.clone());
            Dyn::new(move || {
                let n = generation.get();
                let typed = typed.clone();
                CellGrid::new(&handle)
                    .on_input(move |i| {
                        if let CellInput::Text(t) = i {
                            typed.borrow_mut().push((n, t));
                        }
                    })
                    .into()
            })
            .into()
        })))
    };
    let settle = |ui: &mut HeadlessUi| {
        ui.flush();
        for _ in 0..4 {
            ui.advance_timers(16);
        }
        ui.flush();
    };
    settle(&mut ui);
    for n in 1..3 {
        generation.set(n);
        settle(&mut ui);
        let text = format!("gen{n}");
        handle.sender().update(|f| {
            f.put(0, 0, &text, CellStyle::new());
        });
        settle(&mut ui);
        let id = ui.only(WidgetKind::CellGrid);
        assert!(
            ui.grid(id)
                .state
                .viewport
                .rows_text()
                .iter()
                .any(|r| r.contains(&text)),
            "generation {n} shows the output"
        );
        ui.focus(id);
        ui.type_cells(id, "k");
        settle(&mut ui);
        assert_eq!(typed.borrow_mut().pop(), Some((n, "k".to_string())));
    }
}

/// Two `show` branches on one signal, the same handle in each: switching
/// either way hands the grid over in the same update, so the destination
/// binds (shows the output, takes input, is in the a11y tree) and nothing
/// is warned about. Right to left mounts the destination before the source
/// goes (Astra r6).
#[test]
fn a_switch_between_two_show_branches_hands_the_grid_over_either_way() {
    let handle = CellGridHandle::new();
    let (left, right): (Inputs, Inputs) = (Rc::default(), Rc::default());
    let on_left = signal(true);
    let mut ui = {
        let (handle, left, right) = (handle.clone(), left.clone(), right.clone());
        HeadlessUi::new(
            App::new().window(
                Window::new("t", move || {
                    let grid = {
                        let handle = handle.clone();
                        move |name: &'static str, inputs: Inputs| -> View {
                            CellGrid::new(&handle)
                                .label(name)
                                .test_id(name)
                                .size(GridSize::Fixed {
                                    columns: 40,
                                    rows: 4,
                                })
                                .on_input(move |i| inputs.borrow_mut().push(i))
                                .into()
                        }
                    };
                    let (grid_l, grid_r) = (grid.clone(), grid);
                    let (left, right) = (left.clone(), right.clone());
                    Column::new()
                        .child(show(
                            move || on_left.get(),
                            move || grid_l("left", left.clone()),
                        ))
                        .child(show(
                            move || !on_left.get(),
                            move || grid_r("right", right.clone()),
                        ))
                        .into()
                })
                .size(640.0, 480.0),
            ),
        )
    };
    let settle = |ui: &mut HeadlessUi| {
        ui.flush();
        for _ in 0..4 {
            ui.advance_timers(16);
        }
        ui.flush();
    };
    settle(&mut ui);
    for (step, (go_left, name, inputs)) in [
        (false, "right", &right),
        (true, "left", &left),
        (false, "right", &right),
    ]
    .into_iter()
    .enumerate()
    {
        on_left.set(go_left);
        settle(&mut ui);
        let text = format!("step{step}");
        handle.sender().update(|f| {
            f.put(0, 0, &text, CellStyle::new());
        });
        settle(&mut ui);
        let id = ui.only(WidgetKind::CellGrid);
        assert_eq!(
            ui.find_by_test_id(name),
            Some(id),
            "step {step}: {name} is live"
        );
        assert!(
            ui.grid(id)
                .state
                .viewport
                .rows_text()
                .iter()
                .any(|r| r.contains(&text)),
            "step {step}: {name} shows the output"
        );
        assert!(
            ui.a11y_tree().contains(&format!("terminal \"{name}\"")),
            "step {step}: {name} is in the a11y tree:\n{}",
            ui.a11y_tree()
        );
        ui.focus(id);
        ui.type_cells(id, "k");
        settle(&mut ui);
        assert_eq!(Two::typed(inputs).last().map(String::as_str), Some("k"));
    }
    assert!(Two::typed(&left).len() == 1 && Two::typed(&right).len() == 2);
    assert!(
        !handle.warned_of_a_waiting_view(),
        "a handoff within one update is not warned about"
    );
}

/// A view left waiting takes over when the live one is removed in a later
/// update: it binds, shows the screen and later output, and gets its own
/// input (Astra r6).
#[test]
fn a_waiting_view_takes_over_when_the_live_one_goes_later() {
    let mut two = Two::new(true, true);
    two.write(0, "before");
    two.live("a");
    two.show_a.set(false);
    two.settle();
    assert!(two.shows("b", "before"), "the waiter shows the screen");
    two.write(1, "after");
    assert!(two.shows("b", "after"), "and later output");
    assert!(
        two.ui.a11y_tree().contains("terminal \"b\""),
        "b is the terminal assistive clients see:\n{}",
        two.ui.a11y_tree()
    );
    two.type_into("b", "w");
    assert_eq!(Two::typed(&two.b), ["w"]);
    assert!(Two::typed(&two.a).is_empty());
}

/// A waiter removed before the live view goes is never promoted: when the
/// live one goes no grid is left, and the next view mounted binds as
/// usual (Astra r6).
#[test]
fn a_waiter_removed_first_is_never_promoted() {
    let mut two = Two::new(true, true);
    two.write(0, "kept");
    two.show_b.set(false);
    two.settle();
    two.live("a");
    two.show_a.set(false);
    two.settle();
    assert!(
        two.ui.find_by_test_id("a").is_none() && two.ui.find_by_test_id("b").is_none(),
        "no view is left"
    );
    two.write(1, "later");
    assert!(two.b.borrow().is_empty());
    two.show_b.set(true);
    two.settle();
    assert!(two.shows("b", "later"));
}

/// The live grid had the focus when it was removed and nothing else took
/// it since: the view that takes over takes the focus in the same update,
/// so Return reaches its program and not the default button (Astra r7).
#[test]
fn a_view_that_takes_over_takes_the_focus_the_live_one_had() {
    let mut two = Two::new(true, true);
    let a = two.live("a");
    two.ui.focus(a);
    two.settle();
    two.show_a.set(false);
    two.settle();
    let b = two.live("b");
    assert_eq!(two.ui.focused(), Some(b), "the focus moved with the grid");
    two.ui.press_key(W, Key::Enter, Modifiers::NONE);
    two.settle();
    assert!(
        two.b.borrow().contains(&CellInput::Key {
            key: Key::Enter,
            modifiers: Modifiers::NONE
        }),
        "Return went to b's program: {:?}",
        two.b.borrow()
    );
    assert_eq!(two.pressed.get(), 0, "the default button did not fire");
}

/// When the focus went elsewhere before the live grid was removed, the
/// view that takes over leaves it there (Astra r7).
#[test]
fn a_view_that_takes_over_leaves_focus_that_moved_elsewhere() {
    let mut two = Two::new(true, true);
    let a = two.live("a");
    two.ui.focus(a);
    two.settle();
    let ok = two.ui.find_by_text("OK").expect("the button");
    two.ui.focus(ok);
    two.settle();
    two.show_a.set(false);
    two.settle();
    let b = two.live("b");
    assert_eq!(two.ui.focused(), Some(ok), "the focus stayed on the button");
    assert_ne!(two.ui.focused(), Some(b));
}

/// A waiting view takes no room, whatever size the app gave it; when it
/// takes over it gets that size (Astra r7).
#[test]
fn a_waiting_view_takes_no_room_until_it_takes_over() {
    let button_y = |two: &Two| {
        let ok = two.ui.find_by_text("OK").expect("the button");
        two.ui.widget(ok).frame.y
    };
    let mut two = Two::with(true, false, |grid| grid.height(120.0));
    let alone = button_y(&two);
    two.show_b.set(true);
    two.settle();
    two.live("a");
    assert_eq!(button_y(&two), alone, "the waiter moved the button");
    two.show_a.set(false);
    two.settle();
    let b = two.live("b");
    assert_eq!(
        two.ui.widget(b).frame.height,
        120.0,
        "b takes its own height"
    );
}

/// The live grid has the focus in window 1 and a view of it waits in
/// window 2: when the live one goes, the focus does not follow it into the
/// other window. Window 1 stays the key window and the waiter hears no
/// `Focus(true)` (Astra r8).
#[test]
fn a_takeover_never_moves_the_focus_to_another_window() {
    let handle = CellGridHandle::new();
    let (a, b): (Inputs, Inputs) = (Rc::default(), Rc::default());
    let show_a = signal(true);
    let grid = {
        let handle = handle.clone();
        move |name: &'static str, inputs: Inputs| -> View {
            CellGrid::new(&handle)
                .label(name)
                .test_id(name)
                .on_input(move |i| inputs.borrow_mut().push(i))
                .into()
        }
    };
    let (grid_a, grid_b, a2, b2) = (grid.clone(), grid, a.clone(), b.clone());
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("one", move || {
                let (grid_a, a2) = (grid_a.clone(), a2.clone());
                show(move || show_a.get(), move || grid_a("a", a2.clone()))
            }))
            .window(Window::new("two", move || grid_b("b", b2.clone()))),
    );
    let settle = |ui: &mut HeadlessUi| {
        ui.flush();
        for _ in 0..4 {
            ui.advance_timers(16);
        }
        ui.flush();
    };
    settle(&mut ui);
    let live = ui.only(WidgetKind::CellGrid);
    assert_eq!(ui.find_by_test_id("a"), Some(live));
    ui.focus(live);
    settle(&mut ui);
    let one = ui.key_window().expect("a key window");
    show_a.set(false);
    settle(&mut ui);
    let b_id = ui.only(WidgetKind::CellGrid);
    assert_eq!(ui.find_by_test_id("b"), Some(b_id), "b took over");
    assert_ne!(ui.focused(), Some(b_id), "the focus stayed out of window 2");
    assert_eq!(
        ui.key_window(),
        Some(one),
        "the key window is still window 1"
    );
    assert!(
        !b.borrow().contains(&CellInput::Focus(true)),
        "b heard no Focus(true): {:?}",
        b.borrow()
    );
}

/// The live grid's Return opens a modal overlay whose button asks for the
/// focus, and removes the grid in the same update: the view taking over
/// leaves the focus to the modal (Astra r8).
#[test]
fn a_takeover_leaves_the_focus_to_a_modal_opened_in_the_same_update() {
    let handle = CellGridHandle::new();
    let b: Inputs = Rc::default();
    let show_a = signal(true);
    let mut ui = {
        let (handle, b) = (handle.clone(), b.clone());
        HeadlessUi::new(
            App::new().window(
                Window::new("t", move || {
                    let (h1, h2, b) = (handle.clone(), handle.clone(), b.clone());
                    Column::new()
                        .child(show(
                            move || show_a.get(),
                            move || {
                                CellGrid::new(&h1)
                                    .test_id("a")
                                    .on_input(move |i| {
                                        if let CellInput::Key {
                                            key: Key::Enter, ..
                                        } = i
                                        {
                                            show_modal_overlay(OverlayPlacement::Center, || {
                                                Button::new("Done").autofocus().into()
                                            });
                                            show_a.set(false);
                                        }
                                    })
                                    .size(GridSize::Fixed {
                                        columns: 20,
                                        rows: 3,
                                    })
                                    .into()
                            },
                        ))
                        .child(
                            CellGrid::new(&h2)
                                .test_id("b")
                                .on_input(move |i| b.borrow_mut().push(i))
                                .size(GridSize::Fixed {
                                    columns: 20,
                                    rows: 3,
                                }),
                        )
                        .into()
                })
                .size(640.0, 480.0),
            ),
        )
    };
    let settle = |ui: &mut HeadlessUi| {
        ui.flush();
        for _ in 0..4 {
            ui.advance_timers(16);
        }
        ui.flush();
    };
    settle(&mut ui);
    let a = ui.only(WidgetKind::CellGrid);
    ui.focus(a);
    settle(&mut ui);
    ui.press_key(W, Key::Enter, Modifiers::NONE);
    settle(&mut ui);
    let done = ui.find_by_text("Done").expect("the modal's button");
    let b_id = ui.only(WidgetKind::CellGrid);
    assert_eq!(ui.find_by_test_id("b"), Some(b_id), "b took over");
    assert_eq!(ui.focused(), Some(done), "the modal keeps the focus");
    assert!(!b.borrow().contains(&CellInput::Focus(true)));
}

/// A waiting view in a stacked grid takes no row, as a hidden cell takes
/// none: the labels around it are one row spacing apart (Astra r8).
#[test]
fn a_waiting_view_takes_no_row_in_a_stacked_grid() {
    use aluminium_core::components::layout::{Grid, GridCollapse, GridItem};
    let handle = CellGridHandle::new();
    let ui = {
        let handle = handle.clone();
        let mut ui = HeadlessUi::new(
            App::new().window(
                Window::new("t", move || {
                    Column::new()
                        .child(CellGrid::new(&handle).height(40.0).width(120.0))
                        .child(
                            Grid::new()
                                .collapse(GridCollapse::Stack)
                                .row_spacing(10.0)
                                .row([
                                    GridItem::new(Text::new("first label")),
                                    GridItem::new(CellGrid::new(&handle).test_id("waiter")),
                                ])
                                .row([
                                    GridItem::new(Text::new("second label")),
                                    GridItem::new(Text::new("third label")),
                                ]),
                        )
                        .into()
                })
                .size(120.0, 300.0),
            ),
        );
        ui.flush();
        ui
    };
    let frame = |text: &str| ui.widget(ui.find_by_text(text).expect(text)).frame;
    let (first, second, third) = (
        frame("first label"),
        frame("second label"),
        frame("third label"),
    );
    assert!(third.y > second.y, "stacked: {second:?} {third:?}");
    assert_eq!(
        second.y - (first.y + first.height),
        10.0,
        "{first:?} {second:?}"
    );
}

/// One window: grid `a` (live, shown while `show_a`) and a waiting view
/// `b` of the same handle. `a`'s Return runs `on_enter` with `show_a`, in
/// the update that handles the key. Window 2 ("two") is opened while
/// window 1 is built; its handle is kept for the test.
struct Handoff {
    ui: HeadlessUi,
    b: Inputs,
    show_a: Signal<bool>,
    two: Rc<RefCell<Option<WindowHandle>>>,
}

impl Handoff {
    fn new(on_enter: impl Fn(Signal<bool>, Option<WindowHandle>) + 'static) -> Self {
        let handle = CellGridHandle::new();
        let b: Inputs = Rc::default();
        let show_a = signal(true);
        let two: Rc<RefCell<Option<WindowHandle>>> = Rc::default();
        let on_enter = Rc::new(on_enter);
        let ui = {
            let (b, two) = (b.clone(), two.clone());
            HeadlessUi::new(
                App::new().window(
                    Window::new("one", move || {
                        if two.borrow().is_none() {
                            *two.borrow_mut() = Some(open_window(Window::new("two", || {
                                Button::new("Elsewhere").into()
                            })));
                        }
                        let (h1, h2, b) = (handle.clone(), handle.clone(), b.clone());
                        let (on_enter, two) = (on_enter.clone(), two.clone());
                        Column::new()
                            .child(show(
                                move || show_a.get(),
                                move || {
                                    let (on_enter, two) = (on_enter.clone(), two.clone());
                                    CellGrid::new(&h1)
                                        .test_id("a")
                                        .on_input(move |i| {
                                            if let CellInput::Key {
                                                key: Key::Enter, ..
                                            } = i
                                            {
                                                on_enter(show_a, two.borrow().clone());
                                            }
                                        })
                                        .size(GridSize::Fixed {
                                            columns: 20,
                                            rows: 3,
                                        })
                                        .into()
                                },
                            ))
                            .child(
                                CellGrid::new(&h2)
                                    .test_id("b")
                                    .on_input(move |i| b.borrow_mut().push(i))
                                    .size(GridSize::Fixed {
                                        columns: 20,
                                        rows: 3,
                                    }),
                            )
                            .into()
                    })
                    .size(640.0, 480.0),
                ),
            )
        };
        let mut h = Handoff { ui, b, show_a, two };
        h.settle();
        let a = h.ui.find_by_test_id("a").expect("a is live");
        h.ui.focus(a);
        h.settle();
        h
    }

    fn settle(&mut self) {
        self.ui.flush();
        for _ in 0..4 {
            self.ui.advance_timers(16);
        }
        self.ui.flush();
    }

    fn enter(&mut self) {
        self.ui.press_key(W, Key::Enter, Modifiers::NONE);
        self.settle();
    }

    /// `b` took over, and the focus did not come with it.
    fn b_took_over_without_the_focus(&self) {
        let b = self.ui.only(WidgetKind::CellGrid);
        assert_eq!(self.ui.find_by_test_id("b"), Some(b), "b took over");
        assert_ne!(self.ui.focused(), Some(b), "b took the focus");
        assert!(
            !self.b.borrow().contains(&CellInput::Focus(true)),
            "b heard Focus(true): {:?}",
            self.b.borrow()
        );
    }
}

/// Return focuses another window and removes the grid: the view taking
/// over in window 1 does not take the focus back (Astra r9).
#[test]
fn a_takeover_leaves_the_focus_to_a_window_focused_in_the_same_update() {
    let mut h = Handoff::new(|show_a, two| {
        two.expect("window two").focus();
        show_a.set(false);
    });
    h.enter();
    h.b_took_over_without_the_focus();
    assert!(h.two.borrow().as_ref().is_some_and(|w| w.is_open()));
}

/// A blocking native alert opened in the same update as the removal:
/// the view taking over leaves the focus to it (Astra r9).
#[test]
fn a_takeover_leaves_the_focus_to_an_alert_opened_in_the_same_update() {
    let mut h = Handoff::new(|show_a, _| {
        show_alert(
            AlertOptions::new("Sure?")
                .behavior(AlertBehavior::Block)
                .presentation(AlertPresentation::Native),
            |_| {},
        );
        show_a.set(false);
    });
    h.enter();
    assert_eq!(h.ui.alerts.len(), 1, "the alert is up");
    h.b_took_over_without_the_focus();
}

/// A blocking native alert opened in an earlier update, still up when the
/// grid is removed: the window is blocked, so the view taking over does
/// not take the focus (Astra r9).
#[test]
fn a_takeover_leaves_the_focus_alone_behind_an_alert_opened_earlier() {
    let mut h = Handoff::new(|_, _| {
        show_alert(
            AlertOptions::new("Sure?")
                .behavior(AlertBehavior::Block)
                .presentation(AlertPresentation::Native),
            |_| {},
        );
    });
    h.enter();
    assert_eq!(h.ui.alerts.len(), 1, "the alert is up");
    h.show_a.set(false);
    h.settle();
    h.b_took_over_without_the_focus();
}

/// A popover opened in the same update as the removal: the view taking
/// over leaves the focus to it (Astra r9).
#[test]
fn a_takeover_leaves_the_focus_to_a_popover_opened_in_the_same_update() {
    let mut h = Handoff::new(|show_a, _| {
        Popover::new(|| Text::new("More").into()).show();
        show_a.set(false);
    });
    h.enter();
    assert!(h.ui.find_by_text("More").is_some(), "the popover is up");
    h.b_took_over_without_the_focus();
}

/// What the app says of a grid's size wins; the grid fills the space only
/// where the app said nothing, in a column and in a row.
#[test]
fn a_grid_fills_only_where_the_app_gave_no_size() {
    type Make = fn(CellGrid) -> CellGrid;
    // In a box of 600 by 400 with a second view of 100 by 100 in it.
    let cases: [(&str, bool, Make, (f32, f32)); 13] = [
        ("nothing", false, |g| g, (600.0, 300.0)),
        ("height", false, |g| g.height(120.0), (600.0, 120.0)),
        (
            "height %",
            false,
            |g| g.height_percent(50.0),
            (600.0, 200.0),
        ),
        ("width", false, |g| g.width(200.0), (200.0, 300.0)),
        (
            "both",
            false,
            |g| g.width(200.0).height(120.0),
            (200.0, 120.0),
        ),
        ("max height", false, |g| g.max_height(120.0), (600.0, 120.0)),
        ("min height", false, |g| g.min_height(120.0), (600.0, 300.0)),
        ("grow", false, |g| g.height(120.0).grow(), (600.0, 300.0)),
        ("nothing", true, |g| g, (500.0, 400.0)),
        ("height", true, |g| g.height(120.0), (500.0, 120.0)),
        ("width", true, |g| g.width(200.0), (200.0, 400.0)),
        (
            "both",
            true,
            |g| g.width(200.0).height(120.0),
            (200.0, 120.0),
        ),
        ("grow", true, |g| g.width(200.0).grow(), (500.0, 400.0)),
    ];
    for (what, row, make, expected) in cases {
        let handle = CellGridHandle::new();
        let ui = HeadlessUi::new(
            App::new().window(
                Window::new("t", move || {
                    let grid = make(CellGrid::new(&handle).test_id("grid"));
                    let other = Surface::new().width(100.0).height(100.0);
                    let children: Vec<View> = vec![grid.into(), other.flex_shrink(0.0).into()];
                    let line: View = match row {
                        true => (Row::new().width(600.0).height(400.0))
                            .children(children)
                            .into(),
                        false => (Column::new().width(600.0).height(400.0))
                            .children(children)
                            .into(),
                    };
                    // Not the root itself, which has the window's size.
                    Column::new().child(line).into()
                })
                .size(800.0, 600.0),
            ),
        );
        let frame = ui.widget(ui.find_by_test_id("grid").unwrap()).frame;
        let line = if row { "row" } else { "column" };
        assert_eq!((frame.width, frame.height), expected, "{what}, in a {line}");
    }
}

/// In a scroll view too: a height above or below the view's is the grid's, and
/// without one it fills the view.
#[test]
fn a_grid_in_a_scroll_view_has_its_height_or_the_views() {
    for (height, expected) in [(None, 200.0), (Some(120.0), 120.0), (Some(500.0), 500.0)] {
        let handle = CellGridHandle::new();
        let ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
            let grid = CellGrid::new(&handle).test_id("grid");
            let grid = match height {
                Some(height) => grid.height(height),
                None => grid,
            };
            let scroll = Scroll::new(grid).height(200.0).flex_grow(0.0);
            Column::new().child(scroll).into()
        })));
        let frame = ui.widget(ui.find_by_test_id("grid").unwrap()).frame;
        assert_eq!(frame.height, expected, "{height:?}");
    }
}
