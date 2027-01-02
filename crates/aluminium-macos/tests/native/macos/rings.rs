//! When a surface has AppKit's focus ring (`appkit/cues.rs`): the cases every
//! backend has (`aluminium-core/tests/common/ring_rule.rs`), and what a list
//! does by itself. These go by the mask of the ring and by its type, as a
//! capture of a view need not have the ring that is on the screen. What is
//! there for them was looked at on macOS 15, 26 and 27: a ring comes and goes
//! with the mask, and does not come for a type that is set after the focus.
//!
//! The mask alone is not enough: these tests passed by the type while the ring
//! stayed on the screen after a click, as AppKit keeps one that it has drawn
//! round the focused view. So two more look at the screen ([`screen`]), in CI
//! only. Whoever changes how a ring comes or goes runs those.

use aluminium_core::components::shell::{Sidebar, SidebarItem, SidebarSection};
use aluminium_core::inspect::{BackendTestDriver, NativeAction, PointerPress};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Rect, WidgetId, WidgetKind};
use aluminium_macos::MacosTestDriver;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSBitmapImageRep, NSFocusRingType};
use objc2_foundation::NSData;
use std::time::Duration;

use super::common::{driver, make_key};
use super::focus::{key_down, PLAIN};
use super::ring_pages::{self, Part};
use super::ring_rule::{app, check, check_arrows, check_said, saying_app, Over, Rings, MAIN};

pub const TESTS: &[(&str, fn())] = &[
    ("rings::a_sidebar_and_what_opens_over_it", || over(true)),
    ("rings::a_list_and_what_opens_over_it", || over(false)),
    ("rings::a_surface_has_what_the_app_says", || {
        check_said(&mut start(saying_app()));
    }),
    ("rings::a_key_that_brings_the_next_page", || {
        // (No focused control takes Return here.)
        let mut d = start(ring_pages::app(FocusRingVisibility::Shown));
        ring_pages::check_next_page(&mut d, "Surface", Key::Space);
    }),
    (
        "rings::a_key_that_closes_a_dialog_of_an_app_that_goes_on",
        || {
            for key in [Key::Escape, Key::Enter, Key::Space] {
                let mut d = start(ring_pages::closing_app(FocusRingVisibility::Shown));
                ring_pages::check_close(&mut d, key);
            }
        },
    ),
    ("rings::a_key_held_on_after_it_closed_a_dialog", || {
        for key in [Key::Escape, Key::Enter, Key::Space] {
            let mut d = start(ring_pages::closing_app(FocusRingVisibility::Shown));
            ring_pages::check_held(&mut d, key, part_of_a_key);
        }
    }),
    (
        "rings::a_list_has_one_while_no_row_is_selected",
        none_selected,
    ),
    ("rings::a_key_used_where_the_focus_was_without_one", late),
    ("rings::a_late_one_comes_to_the_screen", || {
        on_the_screen(late_ring)
    }),
    ("rings::a_click_takes_it_from_the_screen", || {
        on_the_screen(clicked_ring)
    }),
    (
        "rings::a_sidebars_goes_by_the_section_in_use",
        sections_of_a_sidebar,
    ),
];

impl Rings for MacosTestDriver {
    const SEEN: bool = false;
    const LISTS: bool = false;
    fn ids(&self) -> Vec<WidgetId> {
        self.widget_ids()
    }
    fn focus(&self) -> Option<WidgetId> {
        let has = |id: &WidgetId| self.snapshot(*id).is_some_and(|s| s.focused);
        self.widget_ids().into_iter().find(has)
    }
    fn ring(&self) -> Option<WidgetId> {
        let id = self.focus()?;
        let view = self.view(id)?;
        let has = view.focusRingType() != NSFocusRingType::None;
        (has && view.focusRingMaskBounds().size.width > 0.0).then_some(id)
    }
    fn in_window(&self, id: WidgetId) -> Rect {
        let view = self.view(id).expect("a widget");
        let window = view.window().expect("its window");
        let content = window.contentView().expect("content");
        let r = view.convertRect_toView(view.bounds(), Some(&content));
        let y = match content.isFlipped() {
            true => r.origin.y,
            false => content.bounds().size.height - r.origin.y - r.size.height,
        };
        Rect::new(
            r.origin.x as f32,
            y as f32,
            r.size.width as f32,
            r.size.height as f32,
        )
    }
    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.key_press(MAIN, key, modifiers).expect("the key");
    }
    fn menu_is_open(&self) -> bool {
        false
    }
}

/// As the keyboard sends it to the window.
fn part_of_a_key(d: &mut MacosTestDriver, key: Key, part: Part) {
    let (characters, code) = match key {
        Key::Escape => ("\u{1b}", 53),
        Key::Enter => ("\r", 36),
        Key::Space => (" ", 49),
        _ => ("\t", 48),
    };
    if part != Part::Up {
        let window = d.window(MAIN).expect("the window");
        let event = key_down(&window, characters, code, PLAIN, part == Part::Repeat);
        let mtm = MainThreadMarker::new().expect("main thread");
        NSApplication::sharedApplication(mtm).sendEvent(&event);
    }
    d.run_for(Duration::from_millis(50));
}

fn start(app: App) -> MacosTestDriver {
    let mut driver = driver(app);
    make_key(&mut driver, MAIN);
    driver
}

/// Lists that are to have the ring have it by the rule.
fn over(side: bool) {
    let mut d = start(app(FocusRingVisibility::Shown));
    check_arrows(&mut d, side);
    let wrong: Vec<String> = [Over::Dialog, Over::Popover]
        .into_iter()
        .flat_map(|over| check(&mut d, side, over))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    // A menu is over when the press or the key that opens it returns.
    let row = if side { "Place 1" } else { "Row 1" };
    let id = named(&d, row);
    for by_key in [false, true] {
        click_in(&mut d, id, (10.0, 4.0));
        assert_eq!(d.ring(), None, "{row}: clicked");
        d.respond_to_next_context_menu(None);
        match by_key {
            true => d.key(Key::F(10), Modifiers::SHIFT),
            false => d.secondary_click(id, 10.0, 4.0).expect("the click"),
        }
        d.pump(Duration::from_millis(100));
        assert!(d.last_context_menu().is_some(), "{row}: a menu");
        assert_eq!(d.ring().is_some(), by_key, "{row}: after a menu, {by_key}");
    }
    // And those of an app that says nothing have none, whatever is used.
    let mut d = start(app(FocusRingVisibility::Platform));
    let id = named(&d, row);
    click_in(&mut d, id, (10.0, 4.0));
    assert_eq!(d.ring(), None, "{row}: clicked");
    d.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(d.ring(), None, "{row}: after an arrow");
}

fn named(d: &MacosTestDriver, text: &str) -> WidgetId {
    let named = |id: &WidgetId| {
        d.snapshot(*id).is_some_and(|s| {
            s.text.as_deref() == Some(text) || s.a11y_label.as_deref() == Some(text)
        })
    };
    let mut ids = d.widget_ids().into_iter();
    ids.find(named).unwrap_or_else(|| panic!("no {text:?}"))
}

fn click_in(d: &mut MacosTestDriver, id: WidgetId, (x, y): (f32, f32)) {
    let r = d.in_window(id);
    let press = PointerPress::new(PointerButton::Primary);
    let (x, y) = (r.x + x, r.y + y);
    BackendTestDriver::pointer_down(d, MAIN, x, y, press).expect("down");
    BackendTestDriver::pointer_up(d, MAIN, x, y, press).expect("up");
    d.pump(Duration::from_millis(100));
}

/// With none of its rows selected the ring is all that says where the focus
/// is. It follows what was used last.
fn none_selected() {
    for rows in [4u32, 0] {
        let what = format!("{rows} rows");
        let window = move || {
            let list = List::new(
                move || (0..rows).collect::<Vec<_>>(),
                |i: &u32| *i,
                |i: &u32| ListRow::new(format!("Row {i}")),
            );
            // A key of a row that is not there (yet) selects nothing.
            let list = list.label("Rows").selection(signal(Some(99u32)));
            Column::new()
                .grow()
                .padding(20.0)
                .gap(12.0)
                .align(Align::Stretch)
                .child(TextInput::new().a11y_label("Before"))
                .child(list)
                .into()
        };
        let mut d = start(App::new().window(Window::new("None", window).size(300.0, 300.0)));
        let field = d.widget_ids().into_iter().find(|id| {
            d.snapshot(*id)
                .is_some_and(|s| s.kind == WidgetKind::TextInput)
        });
        let field = field.expect("the field");
        let list = named(&d, "Rows");
        for round in 0..2 {
            let what = format!("{what}, round {round}");
            d.perform(field, NativeAction::Focus);
            d.key(Key::Tab, Modifiers::NONE);
            assert!(d.focus().is_some_and(|id| id != field), "{what}: Tab");
            assert!(d.ring().is_some(), "{what}: after Tab");
            // Below the rows.
            click_in(&mut d, list, (100.0, 180.0));
            assert_eq!(d.ring(), None, "{what}: after a click");
        }
        d.key(Key::Tab, Modifiers::SHIFT);
        d.key(Key::Tab, Modifiers::NONE);
        d.key(Key::ArrowDown, Modifiers::NONE);
        assert_eq!(d.ring().is_some(), rows == 0, "{what}: after an arrow");
    }
}

/// A surface has the focus without a ring, and a key is used there then: the
/// focus stays, and the ring comes.
fn late() {
    let window = || {
        let surface = Surface::new().height(40.0).focusable(true);
        let surface = surface
            .focus_ring(FocusRingVisibility::Shown)
            .on_key_press(|key, _| key == Key::Enter);
        Column::new()
            .grow()
            .padding(20.0)
            .gap(12.0)
            .align(Align::Stretch)
            .child(TextInput::new())
            .child(surface.a11y_label("Keyed"))
            .into()
    };
    let mut d = start(App::new().window(Window::new("Late", window).size(300.0, 200.0)));
    let keyed = named(&d, "Keyed");
    for round in 0..2 {
        click_in(&mut d, keyed, (100.0, 20.0));
        d.perform(keyed, NativeAction::Focus);
        d.run_for(Duration::from_millis(50));
        assert_eq!((d.focus(), d.ring()), (Some(keyed), None), "{round}");
        let view = d.view(keyed).expect("its view");
        // One that changes while it has the focus brings no ring.
        assert_eq!(view.focusRingType(), NSFocusRingType::Default, "{round}");
        d.key(Key::Enter, Modifiers::NONE);
        assert_eq!(d.ring(), Some(keyed), "{round}: a key it uses");
    }
}

/// The tests that look at the screen run with this variable only, which the
/// workflow sets. Without it macOS may ask whoever is at the machine to let
/// the program record the screen.
const SCREEN_VAR: &str = "ALUMINIUM_TEST_SCREEN";

fn on_the_screen(test: fn(MacosTestDriver)) {
    if std::env::var(SCREEN_VAR).as_deref() != Ok("1") {
        println!("left out: it takes a picture of the screen ({SCREEN_VAR}=1)");
        return;
    }
    let window = || {
        let keyed = Surface::new().height(40.0).focusable(true);
        let keyed = keyed
            .focus_ring(FocusRingVisibility::Shown)
            .on_key_press(|key, _| key == Key::Enter);
        let list = List::new(
            || (0..4u32).collect::<Vec<_>>(),
            |i: &u32| *i,
            |i: &u32| ListRow::new(format!("Row {i}")),
        );
        // No row is selected: the list has a ring.
        let list = list.label("Rows").selection(signal(Some(99u32)));
        Column::new()
            .grow()
            .padding(20.0)
            .gap(12.0)
            .align(Align::Stretch)
            .child(TextInput::new())
            .child(list)
            .child(keyed.a11y_label("Keyed"))
            .into()
    };
    let window = Window::new("Screen", window).size(300.0, 340.0);
    test(start(App::new().window(window)));
}

/// A key is used where the focus already was without a ring: it comes.
fn late_ring(mut d: MacosTestDriver) {
    let keyed = named(&d, "Keyed");
    let without = screen(&mut d);
    click_in(&mut d, keyed, (100.0, 20.0));
    d.perform(keyed, NativeAction::Focus);
    assert_round(&mut d, keyed, &without, false, "focused after a click");
    d.key(Key::Enter, Modifiers::NONE);
    assert_round(&mut d, keyed, &without, true, "a key it uses");
}

/// Tab brings a list's ring, and a click takes it away.
fn clicked_ring(mut d: MacosTestDriver) {
    let list = named(&d, "Rows");
    let field = d.widget_ids().into_iter().find(|id| {
        d.snapshot(*id)
            .is_some_and(|s| s.kind == WidgetKind::TextInput)
    });
    d.perform(field.expect("the field"), NativeAction::Focus);
    let without = screen(&mut d);
    d.key(Key::Tab, Modifiers::NONE);
    assert_eq!(d.focus(), Some(list), "Tab");
    assert_round(&mut d, list, &without, true, "Tab");
    let below = d.in_window(list).height - 10.0;
    click_in(&mut d, list, (100.0, below));
    assert_round(&mut d, list, &without, false, "a click");
}

/// What of the window's content is on the screen, by the pixel.
struct Picture {
    width: usize,
    rgb: Vec<[u8; 3]>,
}

/// The test's own window, by its number, once AppKit has brought a ring in or
/// taken it away.
fn screen(d: &mut MacosTestDriver) -> Picture {
    d.run_for(Duration::from_millis(400));
    let window = d.window(MAIN).expect("the window");
    let to = std::env::temp_dir().join(format!("aluminium-ring-{}.png", std::process::id()));
    let number = format!("-l{}", window.windowNumber());
    let taken = std::process::Command::new("screencapture")
        .args(["-x", "-o", &number])
        .arg(&to)
        .status();
    let bytes = std::fs::read(&to);
    let _ = std::fs::remove_file(&to);
    let bytes = bytes.unwrap_or_else(|_| panic!("no picture of the window: {taken:?}"));
    let image = NSBitmapImageRep::imageRepWithData(&NSData::with_bytes(&bytes));
    let image = image.expect("a picture");
    let (width, height) = (image.pixelsWide() as usize, image.pixelsHigh() as usize);
    let (each, line) = (
        image.samplesPerPixel() as usize,
        image.bytesPerRow() as usize,
    );
    let size = window.contentView().expect("content").bounds().size;
    let scale = window.backingScaleFactor();
    let content = (size.height * scale) as usize;
    assert_eq!(width, (size.width * scale) as usize, "the picture's width");
    assert!(height >= content && each >= 3 && image.bitsPerSample() == 8);
    // The title bar is above the content.
    let mut rgb = Vec::with_capacity(width * content);
    for y in height - content..height {
        for x in 0..width {
            // SAFETY: inside the picture, by its own numbers.
            let at = |i: usize| unsafe { *image.bitmapData().add(y * line + x * each + i) };
            rgb.push([at(0), at(1), at(2)]);
        }
    }
    Picture { width, rgb }
}

/// Whether there is a ring round `id` on the screen, at the middle of each of
/// its edges: where it is not as in `without`.
#[track_caller]
fn assert_round(d: &mut MacosTestDriver, id: WidgetId, without: &Picture, ring: bool, what: &str) {
    let now = screen(d);
    let window = d.window(MAIN).expect("the window");
    let scale = window.backingScaleFactor() as f32;
    let differs = |x: f32, y: f32| {
        let at = (y * scale) as usize * now.width + (x * scale) as usize;
        let (a, b) = (now.rgb[at], without.rgb[at]);
        a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > 24)
    };
    let r = d.in_window(id);
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let (right, bottom) = (r.x + r.width, r.y + r.height);
    let near = [0.5f32, 1.0, 1.5, 2.0, 2.5];
    let edges = [
        ("left", near.iter().any(|o| differs(r.x - o, y))),
        ("top", near.iter().any(|o| differs(x, r.y - o))),
        ("right", near.iter().any(|o| differs(right + o, y))),
        ("bottom", near.iter().any(|o| differs(x, bottom + o))),
    ];
    let wrong: Vec<_> = edges.iter().filter(|(_, is)| *is != ring).collect();
    assert!(
        wrong.is_empty(),
        "{what}: a ring on the screen is {ring}, but not so at {wrong:?}"
    );
}

/// The section with the focus says it: with the selected row where it is in
/// it, and with a ring where it is in another.
fn sections_of_a_sidebar() {
    let window = || {
        let item = |i: u32| SidebarItem::new(i, format!("Place {i}"));
        let section = |title: &str, of: [u32; 2]| {
            let section = SidebarSection::new(title);
            section.item(item(of[0])).item(item(of[1]))
        };
        Column::new()
            .child(TextInput::new())
            .child(
                Sidebar::new(signal(Some(3u32)))
                    .section(section("One", [0, 1]))
                    .section(section("Two", [2, 3])),
            )
            .into()
    };
    let mut d = start(App::new().window(Window::new("Side", window).size(240.0, 320.0)));
    let (one, two) = (named(&d, "One"), named(&d, "Two"));
    // The headers have the titles too.
    let list = |d: &MacosTestDriver, near: WidgetId| {
        let y = d.in_window(near).y;
        let lists = d.widget_ids().into_iter().filter(|id| {
            d.snapshot(*id)
                .is_some_and(|s| s.a11y_role.as_deref() == Some("AXList"))
                && d.in_window(*id).y >= y
        });
        lists
            .min_by(|a, b| d.in_window(*a).y.total_cmp(&d.in_window(*b).y))
            .expect("a list")
    };
    let (one, two) = (list(&d, one), list(&d, two));
    assert_ne!(one, two);
    let mut ringed = Vec::new();
    for _ in 0..4 {
        d.key(Key::Tab, Modifiers::NONE);
        ringed.extend(d.focus().map(|id| (id, d.ring().is_some())));
    }
    assert!(ringed.contains(&(one, true)), "{ringed:?}");
    assert!(ringed.contains(&(two, false)), "{ringed:?}");
    // A row of the first is chosen: now the other one has none.
    let row = named(&d, "Place 0");
    click_in(&mut d, row, (10.0, 4.0));
    assert_eq!((d.focus(), d.ring()), (Some(one), None));
    d.key(Key::Tab, Modifiers::NONE);
    assert_eq!((d.focus(), d.ring()), (Some(two), Some(two)));
}
