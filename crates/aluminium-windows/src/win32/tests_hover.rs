//! A surface is hovered while the pointer is over it or over what is inside
//! it, however it got there (`pointer::moved_over`). The pointer is moved for
//! real, and the moves that Windows makes count, as for a user.

use std::time::{Duration, Instant};

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, Mutation, Prop, WidgetId, WidgetKind};
use aluminium_core::view::OverlayPlacement;

use super::content::Half;
use super::driver::Win32TestDriver;
use super::tests::{nth, screen_rect, serial, SETTLE};
use super::tests_command_bar::W;
use super::tests_midway::{midway, Midway};

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, PeekMessageW, PostMessageW, SetCursorPos,
    WindowFromPoint, MSG, PM_REMOVE, WM_MOUSEMOVE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

/// `n` times a surface, and in the innermost a button and a disabled one. The
/// surfaces have room around what is in them.
fn cards(n: u32) -> View {
    let card = Surface::new().padding(24.0).on_hover(|_| {});
    if n > 1 {
        return card.child(cards(n - 1)).into();
    }
    let column = Column::new().gap(16.0).child(Button::new("Inside"));
    card.child(column.child(Button::new("Off").enabled(false)))
        .into()
}

struct Hover {
    on: Midway,
    /// The hover of each surface as it was last told.
    now: Vec<(WidgetId, bool)>,
}

impl Hover {
    fn new(content: impl Fn() -> View + 'static) -> Self {
        let mut on = midway(content);
        on.driver.shell.driving_pointer = false;
        // The window may have come under the pointer: that is not counted.
        let r = screen_rect(on.driver.window_hwnd(W).unwrap());
        // SAFETY: a plain cursor call.
        unsafe { SetCursorPos(r.left - 40, r.top - 40) }.unwrap();
        on.driver.run_for(SETTLE);
        on.driver.take_events();
        let now = Vec::new();
        Hover { on, now }
    }

    fn driver(&mut self) -> &mut Win32TestDriver {
        &mut self.on.driver
    }

    fn surface(&self, n: usize) -> WidgetId {
        nth(&self.on.driver, WidgetKind::Surface, n)
    }

    fn button(&self, n: usize) -> HWND {
        self.on.hwnd(WidgetKind::Button, n)
    }

    /// What is told until nothing was for a while.
    fn told(&mut self) -> Vec<(WidgetId, bool)> {
        self.driver().run_for(Duration::from_millis(400));
        let all = self.driver().take_events();
        let told: Vec<_> = all
            .iter()
            .filter_map(|e| match e {
                Event::HoverChanged { id, hovered } => Some((*id, *hovered)),
                _ => None,
            })
            .collect();
        for (id, hovered) in &told {
            let was = self.now.iter().position(|(of, _)| of == id);
            let was = was.is_some_and(|at| self.now.remove(at).1);
            assert_ne!(was, *hovered, "told twice: {told:?}");
            self.now.push((*id, *hovered));
        }
        assert!(self.driver().take_error().is_none());
        told
    }

    /// The pointer goes to `x`, `y`, and what is under it hears of a move, on a
    /// desktop that delivers no input too.
    fn to(&mut self, (x, y): (i32, i32)) -> Vec<(WidgetId, bool)> {
        // SAFETY: plain cursor calls; posting to whatever window is there.
        unsafe {
            SetCursorPos(x, y).unwrap();
            let under = WindowFromPoint(POINT { x, y });
            let root = self.on.driver.window_hwnd(W).unwrap();
            if windows::Win32::UI::WindowsAndMessaging::IsChild(root, under).as_bool() {
                moves(under);
            }
        }
        self.told()
    }

    fn onto(&mut self, hwnd: HWND) -> Vec<(WidgetId, bool)> {
        self.to(centre(hwnd))
    }

    /// Onto surface `n` itself, at its edge.
    fn edge(&mut self, n: usize) -> Vec<(WidgetId, bool)> {
        let r = screen_rect(self.on.driver.hwnd(self.surface(n)).unwrap());
        self.to((r.left + 4, r.top + 4))
    }

    fn away(&mut self) -> Vec<(WidgetId, bool)> {
        let r = screen_rect(self.on.driver.window_hwnd(W).unwrap());
        self.to((r.left - 40, r.top - 40))
    }

    fn set(&mut self, id: WidgetId, prop: Prop) -> Vec<(WidgetId, bool)> {
        let batch = vec![Mutation::SetProp { id, prop }];
        super::batch::apply_batch(&self.on.driver.session().shared.shell.shared, batch).unwrap();
        self.told()
    }
}

fn centre(hwnd: HWND) -> (i32, i32) {
    let r: RECT = screen_rect(hwnd);
    ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
}

/// A move that `hwnd` gets.
fn moves(hwnd: HWND) {
    // SAFETY: posting to a window.
    unsafe { PostMessageW(Some(hwnd), WM_MOUSEMOVE, WPARAM(0), LPARAM(0)) }.unwrap();
}

/// A window of another program that comes over the pointer ends a hover, and
/// starts it again as it goes. Where one does so by itself in a test, it is
/// tried again: up to three times.
fn steadily(
    content: impl Fn() -> View + Clone + 'static,
    test: impl Fn(&mut Hover) -> Result<(), String>,
) {
    let _serial = serial();
    let mut last = Ok(());
    for _ in 0..3 {
        last = test(&mut Hover::new(content.clone()));
        if last.is_ok() {
            return;
        }
    }
    panic!("{}", last.unwrap_err());
}

fn same<T: PartialEq + std::fmt::Debug>(got: T, want: T, what: &str) -> Result<(), String> {
    match got == want {
        true => Ok(()),
        false => Err(format!("{what}: {got:?}, not {want:?}")),
    }
}

#[test]
fn the_pointer_straight_on_a_control_inside_hovers_the_surface() {
    // The second button is disabled: its moves are its parent's.
    for n in [0, 1] {
        steadily(
            || cards(1),
            move |on| {
                let (card, button) = (on.surface(0), on.button(n));
                same(on.onto(button), vec![(card, true)], "onto the control")?;
                same(on.edge(0), vec![], "to the surface")?;
                same(on.onto(button), vec![], "and back")?;
                same(on.away(), vec![(card, false)], "away")
            },
        );
    }
}

#[test]
fn surfaces_inside_one_another_are_each_hovered() {
    steadily(
        || cards(2),
        |on| {
            let (outer, inner) = (on.surface(0), on.surface(1));
            let button = on.button(0);
            let both = vec![(outer, true), (inner, true)];
            same(on.onto(button), both, "onto the control")?;
            same(on.edge(1), vec![], "to the inner")?;
            same(on.edge(0), vec![(inner, false)], "to the outer")?;
            same(on.onto(button), vec![(inner, true)], "back")?;
            let mut gone = on.away();
            gone.sort_by_key(|(id, _)| id.0);
            same(gone, vec![(outer, false), (inner, false)], "away")
        },
    );
}

/// The window of another program lies over the control, and goes: Windows sends
/// a move, though the pointer is still.
#[test]
fn a_hover_comes_back_as_the_window_over_a_control_inside_goes() {
    steadily(
        || cards(1),
        |on| {
            let (card, button) = (on.surface(0), on.button(0));
            same(on.onto(button), vec![(card, true)], "onto the control")?;
            let (x, y) = centre(button);
            let other = std::thread::spawn(move || {
                // SAFETY: a window of this thread, of a system class.
                unsafe {
                    let hwnd = CreateWindowExW(
                        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                        w!("BUTTON"),
                        w!("Over it"),
                        WS_POPUP | WS_VISIBLE,
                        x - 30,
                        y - 30,
                        60,
                        60,
                        None,
                        None,
                        None,
                        None,
                    )
                    .unwrap();
                    let (end, mut msg) = (Instant::now() + SETTLE, MSG::default());
                    while Instant::now() < end {
                        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                            DispatchMessageW(&msg);
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    DestroyWindow(hwnd).unwrap();
                }
            });
            on.driver().run_for(SETTLE * 2);
            other.join().unwrap();
            same(
                on.told(),
                vec![(card, false), (card, true)],
                "it came and went",
            )
        },
    );
}

/// What a dialog or a panel is over does not start its hover, neither by the
/// pointer over that nor by a move that was on its way to the control.
#[test]
fn a_covered_surface_does_not_start_its_hover_through_a_control() {
    steadily(
        || cards(1),
        |on| {
            let (card, button) = (on.surface(0), on.button(0));
            on.on.open();
            same(on.onto(button), vec![], "behind the dialog")?;
            moves(button);
            same(on.told(), vec![], "a late move behind the dialog")?;
            on.on.close();
            on.told();
            on.away();
            same(on.onto(button), vec![(card, true)], "after the dialog")?;
            same(on.away(), vec![(card, false)], "away")
        },
    );
    let panel = || {
        let over = || {
            show_overlay(OverlayPlacement::Fill, || {
                let panel = Surface::new().width(400.0).height(300.0);
                panel.on_click(|| {}).child(Text::new("Over it")).into()
            });
        };
        Column::new()
            .child(cards(1))
            .child(Button::new("Cover").on_click(over))
            .into()
    };
    steadily(panel, |on| {
        let button = on.button(0);
        let cover = nth(&on.on.driver, WidgetKind::Button, 2);
        on.driver().perform(cover, NativeAction::Click);
        on.driver().run_for(SETTLE);
        same(on.onto(button), vec![], "under the panel")?;
        moves(button);
        same(on.told(), vec![], "a late move under the panel")
    });
}

/// Two cards, and a surface below them that covers neither.
fn cards_and_another() -> View {
    let other = Surface::new().width(60.0).height(30.0);
    Column::new().child(cards(2)).child(other).into()
}

/// The shared case `behind_a_modal_surface_elsewhere` (`tests/native/hover.rs`)
/// with the real pointer.
#[test]
fn behind_a_modal_surface_elsewhere_nothing_is_hovered() {
    steadily(cards_and_another, |on| {
        let (outer, inner) = (on.surface(0), on.surface(1));
        let (modal, button) = (on.surface(2), on.button(0));
        let both = vec![(outer, true), (inner, true)];
        let neither = vec![(inner, false), (outer, false)];
        let (up, gone) = (Prop::Modal(true), Prop::Modal(false));
        same(on.onto(button), both.clone(), "onto the control")?;
        for _ in 0..2 {
            same(on.set(modal, up.clone()), neither.clone(), "it comes")?;
            same(on.onto(button), vec![], "a move")?;
            same(on.set(modal, gone.clone()), both.clone(), "it goes")?;
            same(on.onto(button), vec![], "a move after it")?;
        }
        on.away();
        same(on.set(modal, up.clone()), vec![], "nothing is hovered")?;
        same(on.onto(button), vec![], "onto the control behind it")?;
        same(on.set(modal, gone.clone()), both, "it goes")?;
        same(on.set(modal, up.clone()), neither, "again")?;
        same(on.away(), vec![], "away behind it")?;
        same(on.set(modal, gone), vec![], "it goes, and nothing is there")
    });
}

/// An app that shows a dialog as a hover starts and closes it as that ends
/// flickers, and goes on.
#[test]
fn a_dialog_while_hovered_does_not_stop_the_loop() {
    let content = || {
        let turn = |on: bool| match on {
            true => super::tests_midway::notice(),
            false => super::tests_midway::close_notice(),
        };
        let card = Surface::new().width(200.0).height(100.0).on_hover(turn);
        card.child(Text::new("Card")).into()
    };
    steadily(content, |on| {
        let card = on.surface(0);
        let mut told = on.edge(0);
        told.extend(on.away());
        let turns = told.iter().enumerate();
        let in_turn = turns
            .into_iter()
            .all(|(n, t)| *t == (card, n.is_multiple_of(2)));
        same(in_turn && told.len() >= 2, true, &format!("{told:?}"))?;
        same(told.len().is_multiple_of(2), true, "it ended")
    });
}

/// A modal surface that covers nothing: the pointer is on the control, but it
/// takes no input.
#[test]
fn behind_a_modal_surface_no_hover_starts() {
    let content = || {
        let modal = Surface::new().width(60.0).height(30.0);
        Column::new().child(cards(1)).child(modal).into()
    };
    steadily(content, |on| {
        let (card, modal, button) = (on.surface(0), on.surface(1), on.button(0));
        on.set(modal, Prop::Modal(true));
        same(on.onto(button), vec![], "onto the control")?;
        same(on.edge(0), vec![], "onto the surface")?;
        on.away();
        on.set(modal, Prop::Modal(false));
        same(on.onto(button), vec![(card, true)], "without it")
    });
}

#[test]
fn a_hidden_surface_and_one_not_hoverable_now_start_no_hover() {
    for (off, back) in [
        (Prop::Hoverable(false), Prop::Hoverable(true)),
        (Prop::Hidden(true), Prop::Hidden(false)),
    ] {
        steadily(
            || cards(1),
            move |on| {
                let (card, button) = (on.surface(0), on.button(0));
                let at = centre(button);
                same(on.to(at), vec![(card, true)], "onto the control")?;
                same(on.set(card, off.clone()), vec![(card, false)], "it goes")?;
                moves(button);
                same(on.told(), vec![], "a move after that")?;
                on.away();
                same(on.set(card, back.clone()), vec![], "it is back")?;
                same(on.to(at), vec![(card, true)], "onto it again")
            },
        );
    }
}

/// In the middle of a change of either half nothing is told, and nothing is
/// taken for told.
#[test]
fn no_hover_starts_in_the_middle_of_a_change() {
    for n in [0, 1] {
        steadily(
            || cards(1),
            move |on| {
                let (card, button) = (on.surface(0), on.button(0));
                let shared = on.driver().session().shared.clone();
                let (x, y) = centre(button);
                // SAFETY: a plain cursor call.
                unsafe { SetCursorPos(x, y) }.unwrap();
                Half::BOTH[n].changing(&shared, || super::pointer::moved_over(&shared, button));
                let told = on.driver().take_events();
                let hover = |e: &Event| matches!(e, Event::HoverChanged { .. });
                same(told.iter().any(hover), false, "in the change")?;
                moves(button);
                same(on.told(), vec![(card, true)], "the next move")
            },
        );
    }
}
