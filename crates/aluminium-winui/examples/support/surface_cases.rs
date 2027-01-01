//! Surfaces and shapes in the real content, for `content_probe`: `surface`
//! (clicks, the pointer's events, the hover), `surface-ends` (what ends a
//! press), `surface-off` (disabled ones), `surface-keys` (the focus and the
//! keys), `surface-ring`, `surface-through` (presses on what takes none), `surface-looks` and `shape-looks`
//! (pixels), `surface-fade`, `surface-gone` (what is left of them),
//! `surface-tree` (what assistive technology has of them).

use std::sync::atomic::AtomicBool;

use aluminium::protocol::{
    AccessibilityRole, CornerRadii, CursorKind, FillRule, GradientStop, LineCap, LinearGradient,
    PathCommand, PointerEvent, PointerMask, Shadow, ShapePath, Size, Stroke,
};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_F4, VK_MENU};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorInfo, LoadCursorW, SetForegroundWindow, CURSORINFO, IDC_CROSS, IDC_HAND,
};

use super::*;

/// The app hides the card (1), takes it away (2).
static WRITE: AtomicU32 = AtomicU32::new(0);

pub(super) const RED: Rgba = Rgba::rgb(220, 0, 0);
const BLUE: Rgba = Rgba::rgb(0, 0, 220);
pub(super) const WHITE: Rgba = Rgba::rgb(255, 255, 255);

fn four(r: [f32; 4]) -> CornerRadii {
    let mut radii = CornerRadii::all(0.0);
    radii.top_left = r[0];
    radii.top_right = r[1];
    radii.bottom_right = r[2];
    radii.bottom_left = r[3];
    radii
}

/// A pointer's event in a line, whole units.
pub(super) fn told(name: &'static str) -> impl Fn(PointerEvent) {
    move |e| {
        let button = e.button.map(|b| format!(" {b:?}")).unwrap_or_default();
        let count = match e.click_count {
            0 => String::new(),
            n => format!(" x{n}"),
        };
        let with = match e.modifiers {
            Modifiers::NONE => "",
            Modifiers::SHIFT => " with Shift",
            _ => " with more",
        };
        say(format!(
            "{name} {:?} {},{}{button}{count}{with}",
            e.phase,
            e.x.floor(),
            e.y.floor()
        ))
    }
}

fn hovers(name: &'static str) -> impl Fn(bool) {
    move |on| say(format!("over {name} {on}"))
}

pub(super) fn clicked(name: &'static str) -> impl Fn() {
    move || say(format!("clicked {name}"))
}

/// A row of 80 with a surface in it.
fn parts() -> View {
    let hidden = signal(false);
    let gone = signal(false);
    interval(20, move || match WRITE.swap(0, Ordering::SeqCst) {
        0 => {}
        1 => {
            hidden.set(true);
            say("hid");
        }
        2 => {
            gone.set(true);
            say("removed");
        }
        _ => {
            hidden.set(false);
            say("showed");
        }
    })
    .detach();
    Column::new()
        .gap(10.0)
        .padding(20.0)
        .child(show(
            move || !gone.get(),
            move || {
                // 200 x 80, with round corners and a border.
                Surface::new()
                    .width(200.0)
                    .height(80.0)
                    .background(RED)
                    .border_color(BLUE)
                    .border_width(4.0)
                    .corner_radius(30.0)
                    .on_pointer_events(PointerMask::ALL, told("card"))
                    .hidden(move || hidden.get())
                    .test_id("card")
                    .child(Text::new("A label in it").margin((60.0, 10.0)))
                    .into()
            },
        ))
        .child(
            Surface::new()
                .width(200.0)
                .height(60.0)
                .background(WHITE)
                .on_click(clicked("outer"))
                .on_hover(hovers("outer"))
                .test_id("outer")
                .child(
                    Row::new()
                        .gap(10.0)
                        .padding(10.0)
                        .child(
                            Surface::new()
                                .width(40.0)
                                .height(40.0)
                                .on_pointer(told("inner"))
                                .test_id("inner"),
                        )
                        .child(plain("in").width(40.0))
                        .child(plain("dis").width(40.0).enabled(false)),
                ),
        )
        .child(
            Shape::new(PathBuilder::ellipse(10.0, 10.0))
                .width(200.0)
                .height(40.0)
                .fill(BLUE)
                .cursor(CursorKind::Crosshair)
                .on_pointer_events(PointerMask::PRESS, told("shape"))
                .a11y_label("An ellipse")
                .test_id("shape"),
        )
        .child(
            // One over another: only the upper one hears of a press.
            Surface::new()
                .width(200.0)
                .height(40.0)
                .background(WHITE)
                .on_click(clicked("under"))
                .test_id("under"),
        )
        .child(
            Surface::new()
                .width(100.0)
                .height(40.0)
                .margin(Edges {
                    top: -50.0,
                    ..Edges::default()
                })
                .background(RED)
                .cursor(CursorKind::PointingHand)
                .on_click(clicked("over"))
                .test_id("over"),
        )
        .into()
}

fn drive(cases: fn(&Driver)) {
    let window = Window::new("Content", parts).size(420.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), cases);
    check("the app ends well", done.is_ok(), done);
}

impl Driver {
    /// The point `(x, y)` of widget `id`, in its units.
    pub(super) fn at(&self, id: &str, x: f64, y: f64) -> POINT {
        let (r, scale) = (self.rect(id), self.scale());
        POINT {
            x: r.left + (x * scale).round() as i32,
            y: r.top + (y * scale).round() as i32,
        }
    }

    pub(super) fn away(&self) {
        desk::move_to(desk::to_screen(self.hwnd, 380, 380));
    }
}

/// Between two events of the pointer.
pub(super) fn beat() {
    std::thread::sleep(Duration::from_millis(60));
}

/// Rest there first, as a hand does: Windows makes one event of a move and a
/// press in the same moment, and that is no move without a button.
pub(super) fn press(at: POINT) {
    desk::move_to(at);
    beat();
    desk::press(at);
}

fn click(at: POINT) {
    press(at);
    desk::release();
    beat();
}

/// More than the time of a double click.
fn pause() {
    std::thread::sleep(Duration::from_millis(700));
}

pub fn pointer() {
    drive(|d| {
        d.away();
        // A press, a drag past the edge and the release.
        let at = d.mark();
        press(d.at("card", 40.0, 40.0));
        desk::move_to(d.at("card", 50.0, 45.0));
        beat();
        desk::move_to(d.at("card", 300.0, -10.0));
        beat();
        desk::release();
        d.told(
            "press, drag, release",
            at,
            &[
                "card Move 40,40",
                "card Down 40,40 Primary x1",
                "card Move 50,45 Primary",
                "card Move 300,-10 Primary",
                "card Up 300,-10 Primary x1",
            ],
        );
        pause();

        // Twice, on the label: it gives it to the surface it is in.
        d.away();
        let at = d.mark();
        let label = d.at("card", 70.0, 24.0);
        click(label);
        desk::click(label);
        d.told(
            "a double click on a label in it",
            at,
            &[
                "card Move 70,24",
                "card Down 70,24 Primary x1",
                "card Up 70,24 Primary x1",
                "card Down 70,24 Primary x2",
                "card Up 70,24 Primary x2",
            ],
        );
        pause();

        // Another button meanwhile.
        d.away();
        let at = d.mark();
        press(d.at("card", 40.0, 40.0));
        desk::right(true);
        beat();
        desk::release();
        beat();
        desk::right(false);
        d.told(
            "the right button during a press",
            at,
            &[
                "card Move 40,40",
                "card Down 40,40 Primary x1",
                "card Up 40,40 Primary x1",
            ],
        );
        let at = d.mark();
        desk::right(true);
        beat();
        desk::right(false);
        d.told(
            "the right button alone",
            at,
            &["card Down 40,40 Secondary x1", "card Up 40,40 Secondary x1"],
        );
        pause();

        // The cut corner: 3 in from both sides, where the arc is at 8.8.
        d.away();
        let at = d.mark();
        desk::click(d.at("card", 3.0, 3.0));
        d.told("a press in the cut corner", at, &[]);
        let at = d.mark();
        click(d.at("card", 12.0, 12.0));
        d.told(
            "a press inside it",
            at,
            &[
                "card Move 12,12",
                "card Down 12,12 Primary x1",
                "card Up 12,12 Primary x1",
            ],
        );
        pause();

        // Clicks, and what in a clickable surface is not its own.
        d.away();
        let at = d.mark();
        desk::click(d.at("outer", 180.0, 30.0));
        d.told("a click", at, &["over outer true", "clicked outer"]);
        let at = d.mark();
        desk::press(d.at("outer", 180.0, 30.0));
        desk::move_to(d.at("outer", 180.0, 90.0));
        beat();
        desk::release();
        beat();
        d.told("released elsewhere", at, &["over outer false"]);
        d.away();
        let at = d.mark();
        desk::click(d.at("outer", 30.0, 30.0));
        d.told(
            "a press on the one in it",
            at,
            &[
                "over outer true",
                "inner Down 20,20 Primary x1",
                "inner Up 20,20 Primary x1",
            ],
        );
        let at = d.mark();
        desk::click(d.at("outer", 80.0, 30.0));
        d.told("on a button in it", at, &["focus in true", "clicked in"]);
        let at = d.mark();
        desk::right(true);
        beat();
        desk::right(false);
        d.told("the right button on a button in it", at, &[]);
        let at = d.mark();
        desk::click(d.at("outer", 130.0, 30.0));
        d.told("on a disabled button in it", at, &[]);
        let at = d.mark();
        d.away();
        d.told("away from it", at, &["over outer false"]);

        // A shape takes a press on its whole frame, and has a cursor.
        let at = d.mark();
        desk::click(d.at("shape", 2.0, 2.0));
        d.told(
            "a press on a shape, beside its ink",
            at,
            &["shape Down 2,2 Primary x1", "shape Up 2,2 Primary x1"],
        );
        check("the cross", shows(IDC_CROSS), ());

        let at = d.mark();
        desk::click(d.at("over", 50.0, 20.0));
        d.told(
            "two, one over the other",
            at,
            &["focus in false", "clicked over"],
        );
        check("the hand", shows(IDC_HAND), ());
        let at = d.mark();
        desk::click(d.at("under", 150.0, 20.0));
        d.told("beside the upper one", at, &["clicked under"]);
        check("no hand there", !shows(IDC_HAND), ());
    });
}

/// Whether the pointer looks like `cursor`.
fn shows(cursor: windows::core::PCWSTR) -> bool {
    std::thread::sleep(Duration::from_millis(100));
    let mut info = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain queries.
    unsafe {
        GetCursorInfo(&mut info).is_ok()
            && LoadCursorW(None, cursor).is_ok_and(|c| c == info.hCursor)
    }
}

pub fn ends() {
    drive(|d| {
        // Another window comes: it is the desktop's.
        d.away();
        let at = d.mark();
        press(d.at("card", 40.0, 40.0));
        beat();
        // SAFETY: plain calls.
        unsafe {
            let _ = SetForegroundWindow(windows::Win32::UI::WindowsAndMessaging::GetShellWindow());
        }
        beat();
        d.ends("the window is left", at, &["card Cancel 40,40 Primary"]);
        let at = d.mark();
        desk::release();
        d.told("and the release tells nothing", at, &[]);
        pause();
        desk::click(d.at("outer", 180.0, 30.0));
        pause();

        d.away();
        desk::key_half(VK_SHIFT, false);
        press(d.at("card", 40.0, 40.0));
        let at = d.mark();
        WRITE.store(1, Ordering::SeqCst);
        d.ends(
            "it is hidden while Shift is down",
            at,
            &[
                "hid",
                "card Cancel 40,40 Primary with Shift",
                "over outer true",
            ],
        );
        desk::release();
        desk::key_half(VK_SHIFT, true);
        d.settle();
        WRITE.store(3, Ordering::SeqCst);
        pause();

        d.away();
        let at = d.mark();
        press(d.at("card", 40.0, 40.0));
        desk::move_to(d.at("card", 44.0, 40.0));
        beat();
        WRITE.store(1, Ordering::SeqCst);
        d.told(
            "it is hidden",
            at,
            &[
                "card Move 40,40",
                "card Down 40,40 Primary x1",
                "card Move 44,40 Primary",
                "hid",
                "card Cancel 44,40 Primary",
                // What was below it has come up.
                "over outer true",
            ],
        );
        let at = d.mark();
        desk::release();
        d.told("and the release tells nothing", at, &[]);
        WRITE.store(3, Ordering::SeqCst);
        pause();

        d.away();
        let at = d.mark();
        press(d.at("card", 40.0, 40.0));
        WRITE.store(2, Ordering::SeqCst);
        beat();
        beat();
        desk::release();
        d.told(
            "it is taken away",
            at,
            &[
                "card Move 40,40",
                "card Down 40,40 Primary x1",
                "removed",
                "over outer true",
            ],
        );
        let at = d.mark();
        desk::click(d.at("outer", 180.0, 30.0));
        d.ends("the pointer is free", at, &["clicked outer"]);
    });
}

/// Buttons drawn by the core, which are surfaces, in one that can be clicked.
fn drawn_buttons() -> View {
    let drawn = |id: &'static str| {
        Button::new(id)
            .control_style(ControlStyle::Themed)
            .width(80.0)
            .height(40.0)
            .on_click(clicked(id))
            .test_id(id)
    };
    let own = |theme: &mut Theme| *theme = Theme::aluminium();
    ThemeScope::modify_with(own, move || {
        Surface::new()
            .width(200.0)
            .height(60.0)
            .background(WHITE)
            .on_click(clicked("outer"))
            .test_id("outer")
            .child(
                Row::new()
                    .gap(10.0)
                    .padding(10.0)
                    .child(drawn("on"))
                    .child(drawn("off").enabled(false)),
            )
    })
    .into()
}

pub fn disabled() {
    let window = Window::new("Content", drawn_buttons).size(420.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        d.away();
        let at = d.mark();
        click(d.at("on", 20.0, 20.0));
        d.told("a drawn button", at, &["clicked on"]);
        let at = d.mark();
        click(d.at("off", 20.0, 20.0));
        d.told("a disabled one", at, &[]);
        // SAFETY: a UI Automation client.
        let (on, off, pressed) = unsafe {
            let off = d.element("off");
            let pressed = off
                .GetCurrentPattern(UIA_InvokePatternId)
                .and_then(|p| p.cast::<IUIAutomationInvokePattern>()?.Invoke());
            (
                d.element("on").CurrentIsEnabled(),
                off.CurrentIsEnabled(),
                pressed,
            )
        };
        let states = (on.map(|on| on.as_bool()), off.map(|on| on.as_bool()));
        check(
            "assistive technology is told",
            states == (Ok(true), Ok(false)),
            &states,
        );
        check("and cannot press it", pressed.is_err(), &pressed);
        d.told("nothing came of it", at, &[]);
        let at = d.mark();
        click(d.at("outer", 195.0, 30.0));
        d.told("the one around them", at, &["clicked outer"]);
    });
    check("the app ends well", done.is_ok(), done);
}

// --- looks -------------------------------------------------------------------

struct Shot {
    w: i32,
    data: Vec<u8>,
}

impl Shot {
    fn of(d: &Driver) -> Self {
        let (w, h) = (420, 420);
        let data = desk::read_screen(desk::to_screen(d.hwnd, 0, 0), w, h).unwrap();
        Self { w, data }
    }

    fn at(&self, x: i32, y: i32) -> [i32; 3] {
        let i = ((y * self.w + x) * 4) as usize;
        [self.data[i + 2], self.data[i + 1], self.data[i]].map(i32::from)
    }
}

fn near(a: [i32; 3], b: [i32; 3], by: i32) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= by)
}

/// Every box at `(20, y)`, 160 wide, on white.
fn boxes() -> View {
    Surface::new()
        .background(WHITE)
        .grow()
        .child(
            Column::new()
                .gap(20.0)
                .padding(20.0)
                // y 20 to 100: a border that lets the background through, and
                // a child larger than what is inside.
                .child(
                    Surface::new()
                        .width(160.0)
                        .height(80.0)
                        .background(RED)
                        .border_color(Rgba::new(0, 0, 220, 128))
                        .border_width(10.0)
                        .corner_radii(four([30.0, 10.0, 40.0, 0.0]))
                        .child(
                            Surface::new()
                                .width(200.0)
                                .height(120.0)
                                .background(Rgba::rgb(0, 160, 0)),
                        ),
                )
                // y 120 to 180: square, no border; the child is cut.
                .child(
                    Surface::new()
                        .width(160.0)
                        .height(60.0)
                        .child(Surface::new().width(300.0).height(100.0).background(BLUE)),
                )
                // y 200 to 260: a shadow, 10 down, and half the cover.
                .child(
                    Surface::new()
                        .width(160.0)
                        .height(60.0)
                        .background(WHITE)
                        .corner_radius(20.0)
                        .shadow(Shadow::new(Rgba::rgb(0, 0, 0), 0.0, 10.0, 16.0)),
                )
                // y 280 to 320: half there, as a whole.
                .child(
                    Surface::new()
                        .width(160.0)
                        .height(40.0)
                        .background(RED)
                        .opacity(0.5)
                        .child(Surface::new().width(80.0).height(40.0).background(BLUE)),
                ),
        )
        .into()
}

pub fn looks() {
    let window = Window::new("Content", boxes)
        .size(420.0, 420.0)
        .appearance(WindowAppearance::Light);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        d.away();
        std::thread::sleep(Duration::from_millis(300));
        d.look("surfaces");
        let shot = Shot::of(d);
        let green = [0, 160, 0];
        // Half the border's blue over the background's red.
        let border = [110, 0, 110];
        for (what, (x, y), want) in [
            ("outside the round corner", (22, 22), [255; 3]),
            ("the border, on the left", (24, 60), border),
            ("the border, above", (100, 24), border),
            ("the border in the square corner", (22, 98), border),
            // The inner arc has 20 and starts at 5.9 on the diagonal.
            ("the border in an inner corner", (33, 33), border),
            ("the child after it", (39, 39), green),
            ("the child at the other end", (165, 50), green),
            ("the border on the right", (175, 40), border),
            ("nothing past the box", (190, 60), [255; 3]),
            ("the square one's child", (100, 150), [0, 0, 220]),
            ("cut on the right", (185, 150), [255; 3]),
            ("cut below", (100, 185), [255; 3]),
            ("half red", (150, 300), [238, 128, 128]),
            ("half blue, with no red in it", (50, 300), [128, 128, 238]),
        ] {
            let saw = shot.at(x, y);
            check(what, near(saw, want, 3), saw);
        }
        // The shadow: a Gauss curve with a sigma of half the blur, 8, whose
        // middle is at the lower edge of the box moved by 10: y 270.
        for (y, part) in [(262, 0.8413), (270, 0.5), (278, 0.1587)] {
            let want = (255.0 * (1.0 - part)) as i32;
            let saw = shot.at(100, y);
            check(
                &format!("the shadow at {y}"),
                near(saw, [want; 3], 14),
                (saw, want),
            );
        }
        let (corner, side) = (shot.at(24, 266), shot.at(100, 266));
        check(
            "rounder in its corner",
            corner[0] > side[0] + 40,
            (corner, side),
        );
    });
    check("the app ends well", done.is_ok(), done);
}

/// How much there is of the card, in percent.
static PART: AtomicU32 = AtomicU32::new(100);

/// A red card from (20, 20) to (220, 100) with a shadow, and in it a blue one
/// and a button.
fn fading() -> View {
    let part = signal(1.0f32);
    interval(20, move || {
        part.set(PART.load(Ordering::SeqCst) as f32 / 100.0)
    })
    .detach();
    Surface::new()
        .background(WHITE)
        .grow()
        .padding(20.0)
        .child(
            Surface::new()
                .width(200.0)
                .height(80.0)
                .background(RED)
                .corner_radius(10.0)
                .shadow(Shadow::new(BLUE, 0.0, 0.0, 16.0))
                .opacity(move || part.get())
                .on_click(clicked("card"))
                .test_id("card")
                .child(
                    Row::new()
                        .gap(10.0)
                        .child(Surface::new().width(80.0).height(80.0).background(BLUE))
                        .child(plain("in").width(60.0).margin((0.0, 20.0))),
                ),
        )
        .into()
}

pub fn fade() {
    let window = Window::new("Content", fading)
        .size(420.0, 420.0)
        .appearance(WindowAppearance::Light);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        d.click("in");
        for percent in [100, 50, 25, 0, 100] {
            PART.store(percent, Ordering::SeqCst);
            d.away();
            std::thread::sleep(Duration::from_millis(300));
            let shot = Shot::of(d);
            let of = |c: [i32; 3]| c.map(|v| 255 - (255 - v) * percent as i32 / 100);
            for (what, (x, y), want) in [
                ("red", (200, 50), [220, 0, 0]),
                ("blue over it", (60, 60), [0, 0, 220]),
                // The middle of its shadow's edge.
                ("the shadow", (120, 101), [138, 138, 239]),
            ] {
                let (saw, want) = (shot.at(x, y), of(want));
                let by = if what == "the shadow" { 24 } else { 3 };
                let what = format!("{what} at {percent} %");
                check(&what, near(saw, want, by), (saw, want));
            }
            let kept = d.focused();
            check(
                &format!("the focus stays at {percent} %"),
                kept == "in",
                &kept,
            );
            let at = d.mark();
            click(d.at("card", 190.0, 40.0));
            click(d.at("in", 10.0, 10.0));
            d.told(
                &format!("presses at {percent} %"),
                at,
                &[
                    "focus in false",
                    "clicked card",
                    "focus in true",
                    "clicked in",
                ],
            );
        }
        d.look("fade");
    });
    check("the app ends well", done.is_ok(), done);
}

/// The cards begin to come and go.
static GO: AtomicBool = AtomicBool::new(false);
/// How often they came or went.
static TURNS: AtomicU32 = AtomicU32::new(0);

/// 50 half-there cards and a shape in each, there and gone by turns.
fn coming() -> View {
    let there = signal(true);
    interval(30, move || {
        if !GO.load(Ordering::SeqCst) {
            return;
        }
        there.update(|on| *on = !*on);
        TURNS.fetch_add(1, Ordering::SeqCst);
    })
    .detach();
    let cards = || {
        let card = |n| {
            Surface::new()
                .test_id(if n == 49 { "last" } else { "card" })
                .width(40.0)
                .height(4.0)
                .background(RED)
                .corner_radius(2.0)
                .shadow(Shadow::new(BLUE, 0.0, 0.0, 4.0))
                .opacity(0.5)
                .on_pointer(told("card"))
                .child(
                    Shape::new(PathBuilder::ellipse(4.0, 4.0))
                        .width(4.0)
                        .height(4.0)
                        .fill(BLUE)
                        .opacity(0.5),
                )
        };
        Column::new().children((0..50).map(card)).into()
    };
    Column::new()
        .padding(20.0)
        .child(show(move || there.get(), cards))
        .into()
}

pub fn gone() {
    let window = Window::new("Content", coming).size(420.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        // The first drawing of 50 shadows takes about 36 MB, which stay for the
        // next ones. Cards that come and go this fast may be drawn for the first
        // time after hundreds of turns, so they are drawn before the count.
        let (on, beside) = (d.at("last", 30.0, 2.0), d.at("last", 150.0, 2.0));
        d.until("they are drawn", || desk::pixel(on) != desk::pixel(beside));
        std::thread::sleep(Duration::from_millis(500));
        let drawn = desk::private_mb();
        GO.store(true, Ordering::SeqCst);
        let mut used = Vec::new();
        for turns in (100..=400).step_by(20) {
            wait(|| TURNS.load(Ordering::SeqCst) >= turns);
            used.push(desk::private_mb());
        }
        let turns = TURNS.load(Ordering::SeqCst);
        check("they came and went", turns >= 400, turns);
        // The heap goes up and down by some MB, what is left behind only up. 5000
        // cards came between the first five readings and the last.
        let least = |some: &[u64]| some.iter().copied().min().unwrap_or_default() as i64;
        let more = least(&used[used.len() - 5..]) - least(&used[..5]);
        check("and left nothing", more < 10, (more, drawn, &used));
    });
    check("the app ends well", done.is_ok(), done);
}

fn gradient(from: (f32, f32), to: (f32, f32), stops: [Rgba; 2]) -> LinearGradient {
    let stops = vec![
        GradientStop::new(0.0, stops[0]),
        GradientStop::new(1.0, stops[1]),
    ];
    LinearGradient::new(from, to, stops)
}

/// Shapes of 200 x 40 at x 20, one under the other from y 20, 60 apart.
fn drawn() -> View {
    use PathCommand::*;
    let star = |rule| {
        // Two squares, one in the other, both turning the same way.
        let around = |a: f32, b: f32| {
            [
                MoveTo { x: a, y: a },
                LineTo { x: b, y: a },
                LineTo { x: b, y: b },
                LineTo { x: a, y: b },
                Close,
            ]
        };
        let commands = around(0.0, 10.0).into_iter().chain(around(3.0, 7.0));
        ShapePath::new(Size::new(10.0, 10.0), commands.collect()).fill_rule(rule)
    };
    let sized = |shape: Shape| shape.width(200.0).height(40.0);
    let rect = || Shape::new(PathBuilder::rect(10.0, 10.0));
    Surface::new()
        .background(WHITE)
        .grow()
        .child(
            Column::new()
                .gap(20.0)
                .padding(20.0)
                .child(sized(Shape::new(star(FillRule::EvenOdd)).fill(RED)))
                .child(sized(Shape::new(star(FillRule::NonZero)).fill(RED)))
                // A line across, 10 wide whatever the scale, cut at the frame.
                .child(sized(
                    Shape::new(
                        PathBuilder::new(10.0, 10.0)
                            .move_to(2.0, 5.0)
                            .line_to(8.0, 5.0)
                            .build(),
                    )
                    .stroke({
                        let mut stroke = Stroke::new(BLUE, 10.0);
                        stroke.cap = LineCap::Square;
                        stroke
                    }),
                ))
                .child(sized(rect().gradient(gradient(
                    (0.0, 0.0),
                    (1.0, 0.0),
                    [RED, BLUE],
                ))))
                // Along the diagonal, and to nothing.
                .child(sized(rect().gradient(gradient(
                    (0.0, 0.0),
                    (1.0, 1.0),
                    [RED, Rgba::new(0, 0, 220, 0)],
                ))))
                .child(sized(rect().stroke(Stroke::new(RED, 8.0)).fill(BLUE)))
                // Half there: its line over its fill.
                .child(
                    sized(rect().stroke(Stroke::new(RED, 8.0)).fill(BLUE))
                        .opacity(0.5)
                        .margin(Edges {
                            top: -60.0,
                            left: 210.0,
                            ..Edges::default()
                        }),
                ),
        )
        .into()
}

pub fn shapes() {
    let window = Window::new("Content", drawn)
        .size(420.0, 420.0)
        .appearance(WindowAppearance::Light);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        d.away();
        std::thread::sleep(Duration::from_millis(300));
        d.look("shapes");
        let shot = Shot::of(d);
        let (red, blue, white) = ([220, 0, 0], [0, 0, 220], [255; 3]);
        for (what, (x, y), want) in [
            ("even-odd: outside the inner one", (30, 40), red),
            ("even-odd: a hole", (120, 40), white),
            ("non-zero: none", (120, 100), red),
            ("the line", (120, 160), blue),
            ("it is 10 wide", (120, 156), blue),
            ("and no wider", (120, 153), white),
            ("its square end", (57, 160), blue),
            ("and no longer", (53, 160), white),
            ("the outline, half in the frame", (22, 340), red),
            ("cut at the frame", (18, 340), white),
            ("the fill in it", (28, 340), blue),
            ("half the line, no fill in it", (232, 340), [238, 128, 128]),
            ("half the fill", (300, 340), [128, 128, 238]),
        ] {
            let saw = shot.at(x, y);
            check(what, near(saw, want, 3), saw);
        }
        // The colour of the contract at the middle of a pixel, over white.
        let is = |what: &str, g: &LinearGradient, part: f32, x: i32, y: i32| {
            let c = g.color_at(part).unwrap();
            let over = |v: u8| {
                let a = f32::from(c.a) / 255.0;
                (f32::from(v) * a + 255.0 * (1.0 - a)).round() as i32
            };
            let want = [over(c.r), over(c.g), over(c.b)];
            let saw = shot.at(x, y);
            check(what, near(saw, want, 4), (saw, want));
        };
        let across = gradient((0.0, 0.0), (1.0, 0.0), [RED, BLUE]);
        for x in [25, 70, 120, 170, 215] {
            is(
                "a gradient",
                &across,
                (x as f32 + 0.5 - 20.0) / 200.0,
                x,
                220,
            );
        }
        let fades = gradient((0.0, 0.0), (1.0, 1.0), [RED, Rgba::new(0, 0, 220, 0)]);
        for (x, y) in [
            (30, 265),
            (70, 290),
            (120, 280),
            (170, 265),
            (170, 295),
            (210, 290),
        ] {
            let (px, py) = (x as f32 + 0.5 - 20.0, y as f32 + 0.5 - 260.0);
            // Along the line from (0, 0) to (200, 40), in points.
            let part = (px * 200.0 + py * 40.0) / (200.0 * 200.0 + 40.0 * 40.0);
            is("across, and to nothing", &fades, part, x, y);
        }
    });
    check("the app ends well", done.is_ok(), done);
}

// --- through what takes no press ---------------------------------------------

/// Rows of 40, 50 apart from y 20: one that takes a press, and in front of it
/// one that does not.
fn covered() -> View {
    let back = Edges {
        top: -40.0,
        ..Edges::default()
    };
    let under = |name: &'static str| {
        Surface::new()
            .width(200.0)
            .height(40.0)
            .background(WHITE)
            .on_click(clicked(name))
            .test_id(name)
    };
    let row = |under: View, over: View| Column::new().child(under).child(over);
    let over = |id: &'static str| {
        Surface::new()
            .width(100.0)
            .height(40.0)
            .margin(back)
            .background(RED)
            .test_id(id)
    };
    Column::new()
        .gap(10.0)
        .padding(20.0)
        .child(row(
            under("a").into(),
            Text::new("A label over it")
                .margin(back)
                .test_id("label")
                .into(),
        ))
        .child(row(
            under("b").into(),
            over("hovered").on_hover(hovers("hovered")).into(),
        ))
        .child(row(
            under("c").into(),
            over("cursor").cursor(CursorKind::PointingHand).into(),
        ))
        .child(row(
            under("d").into(),
            ProgressBar::new()
                .value(|| 0.5)
                .width(100.0)
                .margin(back)
                .test_id("bar")
                .into(),
        ))
        // The one behind, not the one around both.
        .child(
            Surface::new()
                .on_click(clicked("around"))
                .child(row(under("e").into(), over("plain").into())),
        )
        // The one behind hears of the moves too.
        .child(row(
            Surface::new()
                .width(200.0)
                .height(40.0)
                .on_pointer_events(PointerMask::ALL, told("f"))
                .test_id("f")
                .into(),
            over("shade").on_hover(hovers("shade")).into(),
        ))
        .child(
            Surface::new()
                .width(200.0)
                .height(40.0)
                .background(WHITE)
                .on_click(clicked("g"))
                .test_id("g")
                .child(
                    Surface::new()
                        .width(100.0)
                        .height(40.0)
                        .background(RED)
                        .on_hover(hovers("in it"))
                        .test_id("in it"),
                ),
        )
        // It takes the focus, and has no use for the press itself.
        .child(row(
            under("h").on_focus(focused("h")).into(),
            over("keys")
                .focusable(true)
                .on_focus(focused("keys"))
                .into(),
        ))
        // Nothing presses a control of XAML's but XAML.
        .child(row(
            plain("button").width(200.0).height(40.0).into(),
            over("lid").on_hover(hovers("lid")).into(),
        ))
        .into()
}

pub fn through() {
    let window = Window::new("Content", covered).size(420.0, 480.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        for (what, id, lines) in [
            ("a label", "label", &["clicked a"][..]),
            (
                "one that wants the hover",
                "hovered",
                &["over hovered true", "clicked b", "over hovered false"],
            ),
            ("one with a cursor", "cursor", &["clicked c"]),
            ("a progress bar", "bar", &["clicked d"]),
            ("one for the looks", "plain", &["clicked e"]),
            (
                "one that takes the focus",
                "keys",
                &["focus keys true", "clicked h"],
            ),
            (
                "one before a button",
                "lid",
                &["over lid true", "over lid false"],
            ),
        ] {
            d.away();
            let at = d.mark();
            d.click(id);
            d.away();
            d.told(what, at, lines);
        }
        let at = d.mark();
        press(d.at("shade", 40.0, 20.0));
        desk::move_to(d.at("shade", 60.0, 20.0));
        beat();
        desk::move_to(d.at("f", 150.0, 20.0));
        d.settle();
        // The pointer is off it, though held. That and the move there are told
        // in either order.
        let mut left = d.since(at).split_off(4);
        left.sort();
        let want = ["f Move 150,20 Primary", "over shade false"];
        check("a drag off it", left == want, left);
        desk::release();
        d.settle();
        d.away();
        let mut said = d.since(at);
        said.retain(|line| line != "over shade false");
        check(
            "a drag that starts before it",
            said == [
                "over shade true",
                "f Move 40,20",
                "f Down 40,20 Primary x1",
                "f Move 60,20 Primary",
                "f Move 150,20 Primary",
                "f Up 150,20 Primary x1",
            ],
            said,
        );
        // One in it, which stays under the pointer.
        let at = d.mark();
        click(d.at("in it", 20.0, 20.0));
        d.settle();
        desk::move_to(d.at("in it", 30.0, 20.0));
        d.settle();
        d.away();
        d.told(
            "a click on one inside",
            at,
            &[
                "over in it true",
                // What can be clicked can have the focus.
                "focus keys false",
                "clicked g",
                "over in it false",
            ],
        );
        d.look("through");
    });
    check("the app ends well", done.is_ok(), done);
}

// --- the focus ring ----------------------------------------------------------

/// Two surfaces of 200 x 40 at x 20, from y 20 and 80, and a button.
fn ringed() -> View {
    let second = FocusHandle::new();
    let to_second = second.clone();
    let by_button = second.clone();
    let sized = || {
        Surface::new()
            .width(200.0)
            .height(40.0)
            .corner_radius(10.0)
            .background(RED)
    };
    Surface::new()
        .background(WHITE)
        .grow()
        .child(
            Column::new()
                .gap(20.0)
                .padding(20.0)
                .child(
                    sized()
                        .on_focus(focused("first"))
                        .on_key_press(move |key, _| {
                            if key == Key::ArrowDown {
                                to_second.focus();
                            }
                            matches!(key, Key::ArrowDown | Key::Character('x'))
                        })
                        .on_click(clicked("first"))
                        .test_id("first"),
                )
                .child(
                    sized()
                        .shadow(Shadow::new(BLUE, 0.0, 0.0, 16.0))
                        .on_focus(focused("second"))
                        .focus_handle(&second)
                        .on_click(clicked("second"))
                        .test_id("second"),
                )
                .child(plain("button").on_click(move || by_button.focus())),
        )
        .into()
}

pub fn ring() {
    let window = Window::new("Content", ringed)
        .size(420.0, 420.0)
        .appearance(WindowAppearance::Light);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        let red = [220, 0, 0];
        let shot = |name: &str| {
            d.away();
            d.settle();
            std::thread::sleep(Duration::from_millis(200));
            let _ = desk::capture_screen(&format!("{name}.bmp"));
            Shot::of(d)
        };
        // Which of the two has it.
        let rings = |name: &str, want: [bool; 2]| {
            let shot = shot(name);
            let saw = [20, 80].map(|top| {
                // Two rows of a dark line, a light one, and the fill.
                let line = [0, 1, 2, 5].map(|y| shot.at(120, top + y));
                let dark = |c: [i32; 3]| c.iter().all(|v| *v < 90);
                let has = dark(line[0]) && dark(line[1]) && line[2].iter().all(|v| *v > 150);
                let none = line.iter().all(|c| near(*c, red, 3));
                (has, none, line)
            });
            let good = saw
                .iter()
                .zip(want)
                .all(|(s, want)| s.0 == want && s.1 != want);
            check(name, good, saw);
            shot
        };
        click(d.at("first", 100.0, 20.0));
        rings("none after a click", [false, false]);
        d.key(VIRTUAL_KEY(b'Y'.into()));
        rings("nor after a key without a use", [false, false]);
        d.key(VIRTUAL_KEY(b'X'.into()));
        rings("after one that the app used", [true, false]);
        d.key(VK_TAB);
        let shot = rings("after Tab", [false, true]);
        // Round as the surface is: its corner stays the shadow's.
        let (corner, beside) = (shot.at(21, 81), shot.at(120, 76));
        check(
            "its corner is round, and has its shadow",
            corner[2] > corner[0] + 10 && beside[2] > beside[0] + 10,
            (corner, beside),
        );
        d.key_with(VK_TAB, VK_SHIFT);
        rings("after Shift+Tab", [true, false]);
        d.key(VK_DOWN);
        rings("where a key's handler moved it", [false, true]);
        click(d.at("second", 100.0, 20.0));
        rings("a press hides it", [false, false]);
        d.key(VK_DOWN);
        rings("an arrow shows it", [false, true]);
        d.key(VK_TAB);
        rings("a button has the focus", [false, false]);
        d.key_with(VK_TAB, VK_SHIFT);
        rings("and back", [false, true]);
        d.leave();
        rings("another window has the keyboard", [false, false]);
        d.come_back();
        rings("back by a press", [false, false]);
        d.key(VK_TAB);
        d.key_with(VK_TAB, VK_SHIFT);
        rings("back by a key", [false, true]);
        d.click("button");
        rings("where a press on a button moved it", [false, false]);
    });
    check("the app ends well", done.is_ok(), done);
}

// --- the keyboard --------------------------------------------------------------

fn focused(name: &'static str) -> impl Fn(bool) {
    move |on| say(format!("focus {name} {on}"))
}

fn typed(name: &'static str, key: Key, modifiers: Modifiers) {
    let with = match modifiers {
        Modifiers::NONE => "",
        Modifiers::SHIFT => " with Shift",
        _ => " with more",
    };
    say(format!("{name} {key:?}{with}"));
}

fn keyed() -> View {
    let hidden = signal(false);
    interval(20, move || {
        if WRITE.swap(0, Ordering::SeqCst) == 1 {
            hidden.set(true);
        }
    })
    .detach();
    let mid = FocusHandle::new();
    let to_mid = mid.clone();
    let sized = |s: Surface| s.width(200.0).height(40.0).corner_radius(10.0);
    Column::new()
        .gap(10.0)
        .padding(20.0)
        .child(plain("one"))
        .child(
            sized(Surface::new())
                .background(WHITE)
                .on_click(clicked("card"))
                .on_focus(focused("card"))
                .on_key_press(move |key, modifiers| {
                    typed("card", key, modifiers);
                    if key == Key::ArrowDown {
                        to_mid.focus();
                    }
                    matches!(key, Key::ArrowDown | Key::Character('x'))
                })
                .test_id("card")
                .child(plain("in").width(60.0)),
        )
        .child(
            sized(Surface::new())
                .on_focus(focused("mid"))
                .focus_handle(&mid)
                .on_key_down(|key, modifiers| typed("mid", key, modifiers))
                .test_id("mid"),
        )
        .child(
            sized(Surface::new())
                .focusable(false)
                .button_role(ButtonRole::Cancel)
                .on_click(clicked("cancel"))
                .on_focus(focused("cancel"))
                .test_id("cancel"),
        )
        .child(
            Surface::new().hidden(move || hidden.get()).child(
                sized(Surface::new())
                    .on_click(clicked("inside"))
                    .on_focus(focused("inside"))
                    .test_id("inside"),
            ),
        )
        .child(ThemeScope::modify_with(
            |theme: &mut Theme| *theme = Theme::aluminium(),
            || {
                Button::new("off")
                    .control_style(ControlStyle::Themed)
                    .on_click(clicked("off"))
                    .enabled(false)
            },
        ))
        .child(plain("OK").role(ButtonRole::Default))
        .child(
            sized(Surface::new())
                .on_click(clicked("last"))
                .on_focus(focused("last"))
                .test_id("last"),
        )
        .into()
}

pub fn keys() {
    let done = run(app(keyed), WinUiBackend::new(), |d| {
        d.click("one");
        let tab = |what: &str, lines: &[&str]| {
            let at = d.mark();
            d.key(VK_TAB);
            d.told(what, at, lines);
        };
        let back = |what: &str, lines: &[&str]| {
            let at = d.mark();
            d.key_with(VK_TAB, VK_SHIFT);
            d.told(what, at, lines);
        };
        let key = |what: &str, key, lines: &[&str]| {
            let at = d.mark();
            d.key(key);
            d.told(what, at, lines);
        };
        tab("Tab into it", &["focus one false", "focus card true"]);
        check("another program sees it", d.focused() == "card", ());
        key("Space", VK_SPACE, &["card Space", "clicked card"]);
        key("Return", VK_RETURN, &["card Enter", "clicked card"]);
        let x = VIRTUAL_KEY(b'X'.into());
        key("a key it uses", x, &["card Character('x')"]);
        let at = d.mark();
        d.key_with(VK_N, VK_CONTROL);
        let menu = ["card Character('n') with more", "menu New"];
        d.told("a menu's shortcut", at, &menu);
        back(
            "Shift+Tab out of it",
            &["card Tab with Shift", "focus card false", "focus one true"],
        );
        tab("Tab into it again", &["focus one false", "focus card true"]);
        let into = ["card Tab", "focus card false", "focus in true"];
        tab("to the button in it", &into);
        tab(
            "to one without a click",
            &["focus in false", "focus mid true"],
        );
        key("Space on it", VK_SPACE, &["mid Space"]);
        key("Return on it", VK_RETURN, &["mid Enter", "clicked OK"]);
        let out = ["mid Tab", "focus mid false", "focus inside true"];
        tab("past one that takes no focus", &out);
        key("Space there", VK_SPACE, &["clicked inside"]);
        tab(
            "past a disabled one",
            &["focus inside false", "focus OK true"],
        );
        tab("to the last", &["focus OK false", "focus last true"]);
        tab("around", &["focus last false", "focus one true"]);
        back("and back", &["focus one false", "focus last true"]);
        key("Escape", VK_ESCAPE, &["clicked cancel"]);

        // The pointer, and the app.
        let at = d.mark();
        d.click("cancel");
        d.told("a press on one that takes none", at, &["clicked cancel"]);
        let at = d.mark();
        click(d.at("card", 180.0, 20.0));
        let lines = ["focus last false", "focus card true", "clicked card"];
        d.told("a click", at, &lines);
        let lines = ["card ArrowDown", "focus card false", "focus mid true"];
        key("the app moves the focus", VK_DOWN, &lines);
        let at = d.mark();
        d.focus("one");
        d.ends("by another program", at, &["focus one true"]);
        let at = d.mark();
        d.click("mid");
        let lines = ["focus one false", "focus mid true"];
        d.told("a press on one without a click", at, &lines);

        // What it is in goes.
        d.focus("inside");
        let at = d.mark();
        WRITE.store(1, Ordering::SeqCst);
        d.told("what it is in hides", at, &["focus inside false"]);
        tab("Tab starts over", &["focus one true"]);

        d.focus("card");
        d.key_with(VK_F4, VK_MENU);
        check("Alt+F4 closes", wait(|| window("Content").is_none()), ());
    });
    check("the app ends well", done.is_ok(), done);
}

// --- assistive technology ------------------------------------------------------

fn named() -> View {
    let role = |id: &'static str, role| {
        Surface::new()
            .width(200.0)
            .height(24.0)
            .a11y_role(role)
            .test_id(id)
    };
    Column::new()
        .gap(4.0)
        .padding(10.0)
        .child(
            Surface::new()
                .on_click(clicked("press"))
                .test_id("press")
                .child(Row::new().child(Text::new("Save")).child(Text::new("all"))),
        )
        .child(
            role("given", AccessibilityRole::Link)
                .a11y_label("A link")
                .on_click(clicked("given")),
        )
        .child(role("heading", AccessibilityRole::Heading).a11y_label("Head"))
        .child(role("status", AccessibilityRole::Status).a11y_label("Ready"))
        .child(
            role("list", AccessibilityRole::List).child(role("item", AccessibilityRole::ListItem)),
        )
        // For the looks: what is in it stands in its place.
        .child(
            Surface::new()
                .a11y_role(AccessibilityRole::Group)
                .child(plain("within")),
        )
        // Hidden with all that is in it.
        .child(Surface::new().a11y_hidden(true).child(plain("unread")))
        .child(
            Shape::new(PathBuilder::ellipse(20.0, 20.0))
                .fill(RED)
                .a11y_label("A dot")
                .test_id("dot"),
        )
        .child(Shape::new(PathBuilder::ellipse(20.0, 20.0)).fill(RED))
        .into()
}

pub fn tree() {
    let window = Window::new("Content", named).size(420.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        d.print();
        // SAFETY: plain reads.
        let kind = |id: &str| unsafe {
            let e = d.element(id);
            (
                e.CurrentControlType().unwrap_or_default().0,
                e.CurrentLocalizedControlType()
                    .unwrap_or_default()
                    .to_string(),
            )
        };
        for (id, name, (of, called)) in [
            ("press", "Save all", (UIA_ButtonControlTypeId, "button")),
            ("given", "A link", (UIA_HyperlinkControlTypeId, "link")),
            ("heading", "Head", (UIA_TextControlTypeId, "heading")),
            ("status", "Ready", (UIA_GroupControlTypeId, "status")),
            ("list", "", (UIA_ListControlTypeId, "list")),
            ("item", "", (UIA_ListItemControlTypeId, "list item")),
            ("dot", "A dot", (UIA_ImageControlTypeId, "image")),
        ] {
            let saw = (d.name(id), kind(id));
            let want = (name.to_string(), (of.0, called.to_string()));
            check(id, saw == want, saw);
        }
        let read = desk::read_tree(d.hwnd.0 as isize).unwrap_or_default();
        let names: Vec<String> = read.into_iter().map(|r| r.1).collect();
        let has = |name: &str| names.iter().any(|n| n == name);
        check("what is in a group for the looks", has("within"), &names);
        check("nothing of what is hidden", !has("unread"), ());
        // SAFETY: a plain read.
        let live = unsafe {
            (d.element("status").cast::<IUIAutomationElement2>())
                .and_then(|e| e.CurrentLiveSetting())
        };
        check("a status is polite", live == Ok(Polite), live);

        let at = d.mark();
        d.invoke("press");
        // XAML gives it the focus first.
        d.ends("pressed by another program", at, &["clicked press"]);
        let at = d.mark();
        d.invoke("given");
        d.told("and the link", at, &["clicked given"]);
        // SAFETY: a plain read.
        let none = unsafe {
            (d.element("heading").GetCurrentPattern(UIA_InvokePatternId))
                .is_ok_and(|p| p.cast::<IUIAutomationInvokePattern>().is_ok())
        };
        check("a heading cannot be pressed", !none, ());
    });
    check("the app ends well", done.is_ok(), done);
}
