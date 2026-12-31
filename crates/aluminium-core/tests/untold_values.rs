//! A backend that queues events, around the real core: the app writes a
//! control's value while values of the user's for it are queued. In every order
//! the app and the control have the same value once the queue is empty
//! (docs/BACKEND_CONTRACT.md, "A queued value of the user's").

use aluminium_core::prelude::*;
use aluminium_core::protocol::*;
use aluminium_core::tree::*;
use aluminium_core::{App, UiCore};
use std::cell::Cell;
use std::collections::VecDeque;
use std::mem::discriminant;
use std::rc::Rc;

/// The app: what it has, and how it writes a value of its own.
struct TestApp {
    core: UiCore,
    value: Box<dyn Fn() -> Prop>,
    write: Box<dyn Fn(Prop)>,
    /// What the app does with an event it hears.
    hears: Box<dyn Fn(&Event)>,
}

/// A backend with one control.
struct Shell {
    app: TestApp,
    id: WidgetId,
    queue: VecDeque<Event>,
    untold: UntoldValues,
    shown: Prop,
    limits: (f64, f64),
    /// Writes that the control got.
    writes: usize,
    /// The app wrote while something was queued.
    wrote: bool,
    /// The last value was not told, and the app had written none.
    lost: bool,
}

impl Shell {
    fn of(app: TestApp, kind: WidgetKind) -> Self {
        let first = (app.value)();
        let batch = app.core.init();
        let id = batch.iter().find_map(|m| match m {
            Mutation::Create { id, kind: k, .. } if *k == kind => Some(*id),
            _ => None,
        });
        Shell {
            app,
            id: id.expect("the native control"),
            queue: VecDeque::new(),
            untold: UntoldValues::default(),
            shown: first,
            limits: (0.0, 100.0),
            writes: 0,
            wrote: false,
            lost: false,
        }
    }

    fn user(&mut self, value: Prop) {
        let id = self.id;
        let event = match value {
            Prop::Checked(value) => Event::Toggled { id, value },
            Prop::Value(value) => Event::ValueChanged { id, value },
            Prop::Selected(index) => Event::SelectionChanged { id, index },
            Prop::DateValue(value) => Event::DateChanged { id, value },
            Prop::WellColor(color) => Event::ColorChanged {
                id,
                color,
                committed: true,
            },
            other => panic!("{other:?}"),
        };
        self.shown = value;
        self.lost = false;
        self.untold.queued(&event);
        self.queue.push_back(event);
    }

    /// The turn of the next event.
    fn next(&mut self, told: bool) {
        let Some(mut event) = self.queue.pop_front() else {
            return;
        };
        let last = self.queue.is_empty();
        let wrote = self.wrote;
        self.wrote &= !last;
        let shows = match told {
            true => self.untold.told(&mut event),
            false => self.untold.dropped(&event),
        };
        if let Some(shows) = shows {
            self.show(shows);
        }
        if !told {
            self.lost = last && !wrote;
            return;
        }
        let batch = self.app.core.handle_event(event.clone());
        self.apply(batch);
        (self.app.hears)(&event);
        self.app.core.take_app_events();
        self.flush();
    }

    /// The app writes, from a timer.
    fn write(&mut self, value: Prop) {
        (self.app.write)(value);
        self.flush();
    }

    fn flush(&mut self) {
        let batch = self.app.core.flush();
        self.apply(batch);
    }

    fn apply(&mut self, batch: Vec<Mutation>) {
        for mutation in batch {
            if self.is_value(&mutation) && !self.queue.is_empty() {
                self.wrote = true;
            }
            if !self.untold.holds_back(&mutation) {
                self.show(mutation);
            }
        }
    }

    fn is_value(&self, mutation: &Mutation) -> bool {
        matches!(mutation, Mutation::SetProp { id, prop }
            if *id == self.id && discriminant(prop) == discriminant(&self.shown))
    }

    fn show(&mut self, mutation: Mutation) {
        let Mutation::SetProp { id, prop } = mutation else {
            return;
        };
        if id != self.id {
            return;
        }
        if let Prop::Range { min, max } = prop {
            self.limits = (min, max);
            self.clamp();
        }
        if discriminant(&prop) == discriminant(&self.shown) {
            self.shown = prop;
            self.writes += 1;
            self.lost = false;
            self.clamp();
        }
    }

    /// As a native slider does.
    fn clamp(&mut self) {
        if let Prop::Value(value) = &mut self.shown {
            *value = value.clamp(self.limits.0, self.limits.1);
        }
    }
}

const KINDS: [WidgetKind; 5] = [
    WidgetKind::Slider,
    WidgetKind::Checkbox,
    WidgetKind::Select,
    WidgetKind::DatePicker,
    WidgetKind::ColorWell,
];

/// The `n`th value for a control of `kind`; the app starts with the first.
fn value(kind: WidgetKind, n: u8) -> Prop {
    match kind {
        WidgetKind::Slider => Prop::Value(n.into()),
        WidgetKind::Checkbox => Prop::Checked(n % 2 == 1),
        WidgetKind::Select => Prop::Selected(n.into()),
        WidgetKind::DatePicker => {
            let date = Date::new(2026, 1, n + 1).unwrap();
            Prop::DateValue(DateTime::new(date, Time::default()))
        }
        _ => Prop::WellColor(Rgba::rgb(n, n, n)),
    }
}

fn items() -> Vec<String> {
    (0..30).map(|i| i.to_string()).collect()
}

fn signals(kind: WidgetKind) -> TestApp {
    let (number, on, at) = (signal(0.0), signal(false), signal(0usize));
    let Prop::DateValue(day) = value(WidgetKind::DatePicker, 0) else {
        unreachable!()
    };
    let (date, color) = (signal(day), signal(Rgba::rgb(0, 0, 0)));
    let native = ControlStyle::Native;
    let core = UiCore::new(App::new().window(Window::new("w", move || {
        match kind {
            WidgetKind::Slider => Slider::new(0.0, 100.0)
                .control_style(native)
                .bind(number)
                .into(),
            WidgetKind::Checkbox => Checkbox::new("c").control_style(native).bind(on).into(),
            WidgetKind::Select => Select::new(items()).control_style(native).bind(at).into(),
            WidgetKind::DatePicker => DateTimePicker::new(date).control_style(native).into(),
            _ => ColorPicker::new(color).control_style(native).into(),
        }
    })));
    let mut capabilities = Capabilities::default();
    (capabilities.date_picker, capabilities.color_well) = (true, true);
    core.set_capabilities(capabilities);
    TestApp {
        core,
        value: Box::new(move || match kind {
            WidgetKind::Slider => Prop::Value(number.get()),
            WidgetKind::Checkbox => Prop::Checked(on.get()),
            WidgetKind::Select => Prop::Selected(at.get()),
            WidgetKind::DatePicker => Prop::DateValue(date.get()),
            _ => Prop::WellColor(color.get()),
        }),
        write: Box::new(move |value| match value {
            Prop::Value(value) => number.set(value),
            Prop::Checked(value) => on.set(value),
            Prop::Selected(value) => at.set(value),
            Prop::DateValue(value) => date.set(value),
            Prop::WellColor(value) => color.set(value),
            other => panic!("{other:?}"),
        }),
        hears: Box::new(|_| {}),
    }
}

const NODE: NodeId = NodeId(2);

/// A client of the ops that keeps what it hears and writes it back.
fn ops(kind: WidgetKind) -> TestApp {
    let core = UiCore::new(App::new().name("Ops"));
    let node = match kind {
        WidgetKind::Slider => NodeKind::Slider,
        WidgetKind::Checkbox => NodeKind::Checkbox,
        _ => NodeKind::Select,
    };
    let root = NodeId(1);
    let mut start = vec![
        Op::CreateNode {
            id: root,
            kind: NodeKind::Column,
        },
        Op::CreateNode {
            id: NODE,
            kind: node,
        },
        Op::Listen {
            id: NODE,
            events: EventMask::VALUE | EventMask::TOGGLED | EventMask::SELECTION,
        },
    ];
    let mut set = |prop| start.push(Op::SetProp { id: NODE, prop });
    match kind {
        WidgetKind::Slider => set(Prop::Range {
            min: 0.0,
            max: 100.0,
        }),
        WidgetKind::Select => set(Prop::Items(items())),
        _ => {}
    }
    start.extend([
        Op::InsertChild {
            parent: root,
            child: NODE,
            before: None,
        },
        Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new("o"),
            root,
        },
    ]);
    core.apply_ops(&start).unwrap();
    let has = Rc::new(Cell::new(0u8));
    let write = {
        let (core, has) = (core.clone(), has.clone());
        move |prop: Prop| {
            has.set(match prop {
                Prop::Value(value) => value as u8,
                Prop::Checked(value) => value.into(),
                Prop::Selected(value) => value as u8,
                ref other => panic!("{other:?}"),
            });
            core.apply_ops(&[Op::SetProp { id: NODE, prop }]).unwrap();
        }
    };
    let hears = write.clone();
    TestApp {
        core,
        value: Box::new(move || value(kind, has.get())),
        write: Box::new(write),
        hears: Box::new(move |event| {
            if let Some((_, value)) = event.user_value() {
                hears(value);
            }
        }),
    }
}

type Make = fn(WidgetKind) -> TestApp;

/// Every app there is, with the kind of its control.
fn apps() -> Vec<(&'static str, WidgetKind, Make)> {
    let mut all: Vec<(_, _, Make)> = Vec::new();
    all.extend(KINDS.map(|kind| ("signals", kind, signals as _)));
    all.extend(KINDS[..3].iter().map(|kind| ("ops", *kind, ops as _)));
    all
}

/// The app answers the first of `n` values with one of its own.
#[test]
fn the_app_and_the_control_have_the_users_last_value() {
    for (path, kind, app) in apps() {
        for n in 1..=4 {
            let mut shell = Shell::of(app(kind), kind);
            (1..=n).for_each(|k| shell.user(value(kind, k)));
            shell.next(true);
            shell.write(value(kind, 20));
            while !shell.queue.is_empty() {
                shell.next(true);
            }
            let last = if n == 1 { 20 } else { n };
            let case = format!("{path} {kind:?} {n}");
            assert_eq!((shell.app.value)(), value(kind, last), "{case}: the app");
            assert_eq!(shell.shown, value(kind, last), "{case}: the control");
            assert_eq!(shell.writes, usize::from(n == 1), "{case}: writes");
        }
    }
}

/// Every order of up to six steps: the user gives a value, the next is told or
/// dropped, the app writes.
#[test]
fn the_app_and_the_control_agree_in_every_order() {
    const STEPS: u32 = 6;
    let mut lost = 0;
    for (path, kind, app) in apps() {
        // The kinds differ in nothing here: every order with one of each path.
        let steps = if kind == WidgetKind::Slider { STEPS } else { 4 };
        for order in 0..4u32.pow(steps) {
            let mut shell = Shell::of(app(kind), kind);
            for step in 0..steps {
                let n = step as u8 + 1;
                match order / 4u32.pow(step) % 4 {
                    0 => shell.user(value(kind, n)),
                    1 => shell.next(true),
                    2 => shell.next(false),
                    _ => shell.write(value(kind, 20 + n)),
                }
            }
            while !shell.queue.is_empty() {
                shell.next(true);
            }
            // Nobody tells the app of it, nor the control: as without a queue.
            if shell.lost {
                lost += 1;
                continue;
            }
            let has = (shell.app.value)();
            assert_eq!(
                shell.shown, has,
                "{path} {kind:?}, order {order} of {steps}"
            );
        }
    }
    assert!(lost > 0);
}

/// The limits change at once, and the value stays the user's within them.
#[test]
fn the_value_is_shown_within_the_limits_there_are_when_it_is_told() {
    let limits = |shell: &mut Shell, max| {
        let prop = Prop::Range { min: 0.0, max };
        shell
            .app
            .core
            .apply_ops(&[Op::SetProp { id: NODE, prop }])
            .unwrap();
        shell.flush();
    };
    let slider = || Shell::of(ops(WidgetKind::Slider), WidgetKind::Slider);

    // Narrower for a moment.
    let mut shell = slider();
    shell.user(Prop::Value(30.0));
    limits(&mut shell, 20.0);
    assert_eq!(shell.shown, Prop::Value(20.0));
    shell.write(Prop::Value(5.0));
    limits(&mut shell, 100.0);
    assert_eq!(shell.shown, Prop::Value(20.0));
    shell.next(true);
    assert_eq!(shell.shown, Prop::Value(30.0));
    assert_eq!((shell.app.value)(), Prop::Value(30.0));

    // Narrower for good: the control shows its limit and the app has what the
    // user gave, as with no queue at all.
    let mut queued = slider();
    queued.user(Prop::Value(30.0));
    limits(&mut queued, 20.0);
    queued.next(true);
    let mut told = slider();
    told.user(Prop::Value(30.0));
    told.next(true);
    limits(&mut told, 20.0);
    for shell in [queued, told] {
        assert_eq!(shell.shown, Prop::Value(20.0));
        assert_eq!((shell.app.value)(), Prop::Value(30.0));
    }
}

/// The core says of every control that goes with its window that it goes.
#[test]
fn a_window_that_closes_leaves_nothing_owed() {
    let mut shell = Shell::of(ops(WidgetKind::Slider), WidgetKind::Slider);
    shell.user(Prop::Value(1.0));
    shell.write(Prop::Value(5.0));
    let window = WindowId(1);
    shell
        .app
        .core
        .apply_ops(&[Op::CloseWindow { window }])
        .unwrap();
    shell.flush();
    let event = shell.queue.pop_front().unwrap();
    assert_eq!(shell.untold.dropped(&event), None);
}

/// An app that keeps another value than the user's: it writes that after each
/// one, and the control has it in the end, as without a queue.
#[test]
fn an_app_that_changes_the_users_value_has_its_own_shown() {
    for queued in [false, true] {
        let level = signal(0.0);
        let snap = move |value: f64| level.set((value / 10.0).floor() * 10.0);
        let core = UiCore::new(App::new().window(Window::new("w", move || {
            let slider = Slider::new(0.0, 100.0).control_style(ControlStyle::Native);
            slider.value(move || level.get()).on_change(snap).into()
        })));
        let app = TestApp {
            core,
            value: Box::new(move || Prop::Value(level.get())),
            write: Box::new(|_| {}),
            hears: Box::new(|_| {}),
        };
        let mut shell = Shell::of(app, WidgetKind::Slider);
        for value in [54.0, 55.0, 56.0] {
            shell.user(Prop::Value(value));
            if !queued {
                shell.next(true);
            }
        }
        while !shell.queue.is_empty() {
            shell.next(true);
        }
        assert_eq!((shell.app.value)(), Prop::Value(50.0), "queued: {queued}");
        assert_eq!(shell.shown, Prop::Value(50.0), "queued: {queued}");
    }
}
