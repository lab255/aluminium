//! End-to-end tests: a TypeScript app is transpiled, executed on QuickJS,
//! attached to a core as its ops client, and driven through the headless
//! backend — clicks, typing, toggles, and resizes flow through the real
//! protocol and JS closures update real widgets.

use aluminium_core::{ImageFit, Key, Modifiers, WidgetKind, WindowId};
use aluminium_js::build_app;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The scratch directories of the test that this thread runs, which go when
/// the thread ends: after what the test loaded from them, and also when the
/// test fails.
struct Scratches(std::cell::RefCell<Vec<PathBuf>>);

impl Drop for Scratches {
    fn drop(&mut self) {
        for dir in self.0.take() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

thread_local! {
    static SCRATCHES: Scratches = const { Scratches(std::cell::RefCell::new(Vec::new())) };
}

/// A scratch directory of its own for each call. Tests run in parallel in
/// one process, and two of them may pick the same name: a directory named
/// only by the name and the process id would be shared, and one test could
/// load a script another is still writing.
fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let call = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "aluminium-js-e2e-{name}-{}-{call}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    SCRATCHES.with(|s| s.0.borrow_mut().push(dir.clone()));
    dir
}

#[test]
fn each_call_gets_a_scratch_directory_of_its_own() {
    assert_ne!(scratch("same"), scratch("same"));
}

#[test]
fn counter_clicks_update_label_across_the_bridge() {
    let dir = scratch("counter");
    // A relative .ts import exercises the module loader's resolution and
    // on-load transpiling.
    fs::write(
        dir.join("math.ts"),
        "export function add(a: number, b: number): number {\n  return a + b;\n}\n",
    )
    .expect("write math.ts");
    fs::write(
        dir.join("counter.ts"),
        r#"
import { signal, Column, Row, Text, Button, run } from 'aluminium';
import { add } from './math.ts';

run({ title: 'Counter', width: 320, height: 220 }, () => {
  const count = signal(0);
  return Column(
    Text(() => `Count: ${count.get()}`).fontSize(24).bold(),
    Row(
      Button('+1').onClick(() => count.set(add(count.get(), 1))),
      Button('-1').onClick(() => count.update((c: number) => c - 1)),
    ).gap(8),
  ).padding(16).gap(12);
});
"#,
    )
    .expect("write counter.ts");

    let app = build_app(&dir.join("counter.ts")).expect("build_app");
    let mut ui = app.headless();

    let window = ui.windows.values().next().expect("one window");
    assert_eq!(window.title, "Counter");
    assert_eq!(window.width, 320.0);
    assert_eq!(window.height, 220.0);

    assert!(ui.has_text("Count: 0"), "texts: {:?}", ui.texts());
    ui.click("+1");
    assert!(ui.has_text("Count: 1"), "texts: {:?}", ui.texts());
    ui.click("+1");
    ui.click("+1");
    ui.click("-1");
    assert!(ui.has_text("Count: 2"), "texts: {:?}", ui.texts());
}

#[test]
fn binding_show_list_and_computed() {
    let dir = scratch("todo");
    fs::write(
        dir.join("todo.ts"),
        r#"
import { signal, computed, Column, Text, TextInput, Button, Show, List, run } from 'aluminium';

run({ title: 'Todos', width: 400, height: 400 }, () => {
  const items = signal<string[]>([]);
  const draft = signal('');
  const count = computed(() => items.get().length);
  const add = () => {
    if (draft.get() !== '') {
      items.update((xs: string[]) => [...xs, draft.get()]);
      draft.set('');
    }
  };
  return Column(
    TextInput().placeholder('what?').bind(draft).onSubmit(add),
    Button('Add').onClick(add).enabled(() => draft.get() !== ''),
    Show(() => items.get().length === 0, () => Text('empty')),
    List(() => items.get(), (item: string, i: number) => Text(`${i + 1}. ${item}`)),
    Text(() => `count: ${count.get()}`),
  ).gap(8);
});
"#,
    )
    .expect("write todo.ts");

    let app = build_app(&dir.join("todo.ts")).expect("build_app");
    let mut ui = app.headless();

    assert!(ui.has_text("empty"));
    assert!(ui.has_text("count: 0"));
    let add_button = ui.find_by_text("Add").expect("Add button");
    assert!(!ui.widget(add_button).enabled, "empty draft disables Add");

    let input = ui.only(WidgetKind::TextInput);
    assert_eq!(ui.widget(input).placeholder, "what?");
    ui.type_text(input, "milk");
    assert!(ui.widget(add_button).enabled, "typed draft enables Add");
    ui.click("Add");

    assert!(ui.has_text("1. milk"), "texts: {:?}", ui.texts());
    assert!(!ui.has_text("empty"), "empty state unmounts");
    assert!(ui.has_text("count: 1"));
    // The two-way binding cleared the input from the JS side.
    assert_eq!(ui.widget(input).text, "");

    // Enter in the input adds too.
    ui.type_text(input, "eggs");
    ui.submit(input);
    assert!(ui.has_text("2. eggs"), "texts: {:?}", ui.texts());
    assert!(ui.has_text("count: 2"));
}

#[test]
fn checkbox_and_slider_two_way_bind() {
    let dir = scratch("bind");
    fs::write(
        dir.join("bind.ts"),
        r#"
import { signal, Column, Text, Checkbox, Slider, run } from 'aluminium';

run({ title: 'Bind', width: 300, height: 200 }, () => {
  const on = signal(false);
  const volume = signal(30);
  return Column(
    Checkbox('Enabled').bind(on),
    Slider(0, 100).bind(volume),
    Text(() => (on.get() ? `on at ${volume.get()}` : 'off')),
  ).gap(8);
});
"#,
    )
    .expect("write bind.ts");

    let app = build_app(&dir.join("bind.ts")).expect("build_app");
    let mut ui = app.headless();

    assert!(ui.has_text("off"));
    let slider = ui.only(WidgetKind::Slider);
    assert_eq!(ui.widget(slider).value, 30.0, "bound initial value");
    assert_eq!(ui.widget(slider).min, 0.0);
    assert_eq!(ui.widget(slider).max, 100.0);

    ui.toggle("Enabled");
    assert!(ui.has_text("on at 30"), "texts: {:?}", ui.texts());
    ui.set_slider(slider, 55.0);
    assert!(ui.has_text("on at 55"), "texts: {:?}", ui.texts());
    ui.toggle("Enabled");
    assert!(ui.has_text("off"));
}

#[test]
fn handlers_set_after_bind_compose_with_the_writeback() {
    let dir = scratch("bindorder");
    fs::write(
        dir.join("bindorder.ts"),
        r#"
import { signal, Column, Text, TextInput, Checkbox, Slider, Button, run } from 'aluminium';

run({ title: 'BindOrder', width: 400, height: 300 }, () => {
  const draft = signal('');
  const flag = signal(false);
  const volume = signal(10);
  const events = signal(0);
  const bump = () => events.update((n: number) => n + 1);
  return Column(
    // The handler is set AFTER bind(): both the user handler and the
    // two-way writeback must run.
    TextInput().bind(draft).onInput(bump),
    Checkbox('Flag').bind(flag).onToggle(bump),
    Slider(0, 100).bind(volume).onChange(bump),
    Button('Add').enabled(() => draft.get() !== ''),
    Text(() => `draft:${draft.get()} flag:${flag.get()} volume:${volume.get()} events:${events.get()}`),
  ).gap(8);
});
"#,
    )
    .expect("write bindorder.ts");

    let app = build_app(&dir.join("bindorder.ts")).expect("build_app");
    let mut ui = app.headless();

    assert!(
        ui.has_text("draft: flag:false volume:10 events:0"),
        "texts: {:?}",
        ui.texts()
    );
    let add = ui.find_by_text("Add").expect("Add button");
    assert!(!ui.widget(add).enabled, "empty draft disables Add");

    let input = ui.only(WidgetKind::TextInput);
    ui.type_text(input, "milk");
    assert!(
        ui.has_text("draft:milk flag:false volume:10 events:1"),
        "texts: {:?}",
        ui.texts()
    );
    assert!(ui.widget(add).enabled, "typed draft enables Add");

    ui.toggle("Flag");
    assert!(
        ui.has_text("draft:milk flag:true volume:10 events:2"),
        "texts: {:?}",
        ui.texts()
    );

    let slider = ui.only(WidgetKind::Slider);
    ui.set_slider(slider, 55.0);
    assert!(
        ui.has_text("draft:milk flag:true volume:55 events:3"),
        "texts: {:?}",
        ui.texts()
    );
}

/// Set for the re-invocation of this test binary by
/// `async_throws_and_late_run_reach_stderr`, whose child half must write to
/// the real stderr (libtest captures it otherwise).
const ASYNC_CHILD_ENV: &str = "ALU_E2E_ASYNC_CHILD";

#[test]
fn async_throws_and_late_run_reach_stderr() {
    if std::env::var_os(ASYNC_CHILD_ENV).is_some() {
        // Child mode: drive the app; the errors must land on stderr.
        let dir = scratch("asyncthrow");
        fs::write(
            dir.join("app.ts"),
            r#"
import { Column, Text, Button, run } from 'aluminium';

// Unhandled at module top level: must be reported after evaluation.
Promise.resolve().then(() => { throw new Error('TOP-BOOM'); });
// Handled promptly: must NOT be reported.
Promise.reject(new Error('HANDLED-BOOM')).catch(() => {});
// Handled one microtask later: must NOT be reported either (regression:
// eval_entry once reported rejections before the microtask drain).
const laterHandled = Promise.reject(new Error('LATER-HANDLED-BOOM'));
Promise.resolve().then(() => laterHandled.catch(() => {}));

run({ title: 'Async', width: 300, height: 200 }, () => {
  return Column(
    Button('Boom').onClick(async () => {
      await Promise.resolve();
      throw new Error('CLICK-BOOM');
    }),
    Button('Help').onClick(() => run({ title: 'Late' }, () => Text('late'))),
  );
});
"#,
        )
        .expect("write app.ts");
        let app = build_app(&dir.join("app.ts")).expect("build_app");
        let mut ui = app.headless();
        ui.click("Boom");
        ui.click("Help");
        return;
    }

    let exe = std::env::current_exe().expect("test binary path");
    let output = std::process::Command::new(exe)
        .args([
            "async_throws_and_late_run_reach_stderr",
            "--exact",
            "--nocapture",
        ])
        .env(ASYNC_CHILD_ENV, "1")
        .output()
        .expect("spawn child test");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "child failed; stderr: {stderr}");
    assert!(
        stderr.contains("aluminium: uncaught error in promise (async handler?): TOP-BOOM"),
        "top-level rejection missing from stderr: {stderr}"
    );
    assert!(
        stderr.contains("aluminium: uncaught error in promise (async handler?): CLICK-BOOM"),
        "async onClick throw missing from stderr: {stderr}"
    );
    assert!(
        !stderr.contains("LATER-HANDLED-BOOM"),
        "rejection handled one microtask later was falsely reported: {stderr}"
    );
    assert!(
        !stderr.contains("HANDLED-BOOM"),
        "promptly handled rejection must not be reported: {stderr}"
    );
    assert!(
        stderr.contains("run() must be called during module evaluation"),
        "late run() warning missing from stderr: {stderr}"
    );
}

#[test]
fn textarea_two_way_binds_and_composes() {
    let dir = scratch("textarea");
    fs::write(
        dir.join("area.ts"),
        r#"
import { signal, Column, Text, TextArea, run } from 'aluminium';

run({ title: 'Area', width: 400, height: 300 }, () => {
  const body = signal('draft');
  const edits = signal(0);
  return Column(
    // The handler is set AFTER bind(): both must run, writeback first.
    TextArea().bind(body).onInput(() => edits.update((n: number) => n + 1)),
    Text(() => `len:${body.get().length} edits:${edits.get()}`),
  ).gap(8);
});
"#,
    )
    .expect("write area.ts");

    let app = build_app(&dir.join("area.ts")).expect("build_app");
    let mut ui = app.headless();

    let area = ui.only(WidgetKind::TextArea);
    assert_eq!(ui.widget(area).text, "draft", "bound initial value");
    assert!(ui.has_text("len:5 edits:0"), "texts: {:?}", ui.texts());

    // A multi-line edit updates the signal and the label; the echo back
    // into the area is suppressed by the controlled-input rule, so the
    // native value is exactly what the user typed.
    ui.type_text(area, "line one\nline two");
    assert_eq!(ui.widget(area).text, "line one\nline two");
    assert!(ui.has_text("len:17 edits:1"), "texts: {:?}", ui.texts());
}

/// The headless driver has the host's keyboard: the script writes the
/// shortcut for the host it runs on (`control` off macOS), and the same
/// keys press it, from a focused text area too.
#[test]
fn a_shortcut_for_the_host_is_pressed_from_a_text_area() {
    let modifier = if cfg!(target_os = "macos") {
        "meta"
    } else {
        "control"
    };
    let (script, _) = load(
        "shortcut",
        &r#"
import { signal, Column, Text, TextArea, Button, run } from 'aluminium';

run({ title: 'Shortcut' }, () => {
  const sent = signal(0);
  return Column(
    TextArea(),
    Button('Send').keyEquivalent('Enter', { MODIFIER: true })
      .onClick(() => sent.update((n: number) => n + 1)),
    Text(() => `sent:${sent.get()}`),
  );
});
"#
        .replace("MODIFIER", modifier),
    );
    let mut ui = script.app.headless();
    let area = ui.only(WidgetKind::TextArea);
    ui.driver().focus(area);
    ui.driver()
        .press_key(WindowId(1), Key::Enter, Modifiers::PRIMARY);
    ui.settle();
    assert!(ui.has_text("sent:1"), "texts: {:?}", ui.texts());
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}

#[test]
fn image_and_progress_bar_track_reactive_props() {
    let dir = scratch("media");
    fs::write(
        dir.join("media.ts"),
        r#"
import { signal, Column, Button, Image, ProgressBar, Select, run } from 'aluminium';

run({ title: 'Media', width: 400, height: 400 }, () => {
  const icon = signal('a.png');
  const done = signal(0.25);
  const busy = signal(false);
  return Column(
    Image(() => icon.get()).fit('cover'),
    ProgressBar().range(0, 100).value(() => done.get() * 100)
      .indeterminate(() => busy.get()),
    Select(['x', 'y']).selected(() => 1).enabled(() => busy.get()),
    Button('more').onClick(() => done.update((d: number) => d + 0.25)),
    Button('busy').onClick(() => busy.set(true)),
    Button('swap').onClick(() => icon.set('b.png')),
  ).align('start').gap(8);
});
"#,
    )
    .expect("write media.ts");

    let app = build_app(&dir.join("media.ts")).expect("build_app");
    let mut ui = app.headless();

    let image = ui.only(WidgetKind::Image);
    assert_eq!(ui.widget(image).source, "a.png");
    assert_eq!(ui.widget(image).fit, ImageFit::Cover);
    // The core's default frame flows through the bridge unchanged.
    assert_eq!(
        (ui.widget(image).frame.width, ui.widget(image).frame.height),
        (100.0, 100.0)
    );

    let bar = ui.only(WidgetKind::ProgressBar);
    assert_eq!(ui.widget(bar).value, 25.0);
    assert_eq!((ui.widget(bar).min, ui.widget(bar).max), (0.0, 100.0));
    assert!(!ui.widget(bar).indeterminate);

    let select = ui.only(WidgetKind::Select);
    assert_eq!(ui.widget(select).items, vec!["x", "y"]);
    assert_eq!(ui.widget(select).selected, 1);
    assert!(!ui.widget(select).enabled);

    ui.click("more");
    assert_eq!(ui.widget(bar).value, 50.0);
    ui.click("busy");
    assert!(ui.widget(bar).indeterminate);
    assert!(ui.widget(select).enabled);
    ui.click("swap");
    assert_eq!(ui.widget(image).source, "b.png");
}

#[test]
fn select_binds_composes_and_clamps_silently() {
    let dir = scratch("select");
    fs::write(
        dir.join("select.ts"),
        r#"
import { signal, Column, Text, Button, Select, run } from 'aluminium';

run({ title: 'Select', width: 400, height: 300 }, () => {
  const options = signal(['small', 'medium', 'large']);
  const choice = signal(1);
  const picks = signal(0);
  return Column(
    // The handler is set AFTER bind(): both must run, writeback first.
    Select(() => options.get()).bind(choice)
      .onSelect(() => picks.update((n: number) => n + 1)),
    Button('shrink').onClick(() => options.set(['only'])),
    Text(() => `choice:${choice.get()} picks:${picks.get()}`),
  ).gap(8);
});
"#,
    )
    .expect("write select.ts");

    let app = build_app(&dir.join("select.ts")).expect("build_app");
    let mut ui = app.headless();

    let select = ui.only(WidgetKind::Select);
    assert_eq!(ui.widget(select).items, vec!["small", "medium", "large"]);
    assert_eq!(ui.widget(select).selected, 1, "bound initial selection");
    assert!(ui.has_text("choice:1 picks:0"), "texts: {:?}", ui.texts());

    // A user pick runs the writeback and then the handler.
    ui.select(select, 2);
    assert_eq!(ui.widget(select).selected, 2);
    assert!(ui.has_text("choice:2 picks:1"), "texts: {:?}", ui.texts());

    // Items shrink under the selection: the backend clamps silently, so no
    // SelectionChanged reaches the JS side — the signal keeps its value and
    // the pick count stays put.
    ui.click("shrink");
    assert_eq!(ui.widget(select).items, vec!["only"]);
    assert_eq!(ui.widget(select).selected, 0);
    assert!(ui.has_text("choice:2 picks:1"), "texts: {:?}", ui.texts());
}

#[test]
fn switch_binds_and_programmatic_check_never_echoes() {
    let dir = scratch("switch");
    fs::write(
        dir.join("switch.ts"),
        r#"
import { signal, Column, Text, Button, Switch, run } from 'aluminium';

run({ title: 'Switch', width: 300, height: 200 }, () => {
  const on = signal(false);
  const toggles = signal(0);
  return Column(
    // The handler is set AFTER bind(): both must run, writeback first.
    Switch().bind(on).onToggle(() => toggles.update((n: number) => n + 1))
      .enabled(() => !on.get()),
    Button('force').onClick(() => on.set(true)),
    Text(() => `on:${on.get()} toggles:${toggles.get()}`),
  ).gap(8);
});
"#,
    )
    .expect("write switch.ts");

    let app = build_app(&dir.join("switch.ts")).expect("build_app");
    let mut ui = app.headless();

    let switch = ui.only(WidgetKind::Switch);
    assert!(!ui.widget(switch).checked, "bound initial value");
    assert!(ui.widget(switch).enabled);
    assert!(ui.has_text("on:false toggles:0"), "texts: {:?}", ui.texts());

    // A programmatic set reaches the widget (and the enabled closure) but
    // never echoes back through onToggle.
    ui.click("force");
    assert!(ui.widget(switch).checked);
    assert!(!ui.widget(switch).enabled);
    assert!(ui.has_text("on:true toggles:0"), "texts: {:?}", ui.texts());

    // A real user flip runs the writeback first, then the handler.
    ui.flip(switch);
    assert!(!ui.widget(switch).checked);
    assert!(ui.widget(switch).enabled);
    assert!(ui.has_text("on:false toggles:1"), "texts: {:?}", ui.texts());
}

#[test]
fn radio_group_binds_composes_and_clamps_silently() {
    let dir = scratch("radio");
    fs::write(
        dir.join("radio.ts"),
        r#"
import { signal, Column, Text, Button, RadioGroup, run } from 'aluminium';

run({ title: 'Radio', width: 400, height: 300 }, () => {
  const options = signal(['red', 'green', 'blue']);
  const choice = signal(1);
  const picks = signal(0);
  return Column(
    // The handler is set AFTER bind(): both must run, writeback first.
    RadioGroup(() => options.get()).bind(choice)
      .onSelect(() => picks.update((n: number) => n + 1)),
    Button('shrink').onClick(() => options.set(['only'])),
    Text(() => `choice:${choice.get()} picks:${picks.get()}`),
  ).gap(8);
});
"#,
    )
    .expect("write radio.ts");

    let app = build_app(&dir.join("radio.ts")).expect("build_app");
    let mut ui = app.headless();

    let group = ui.only(WidgetKind::RadioGroup);
    assert_eq!(ui.widget(group).items, vec!["red", "green", "blue"]);
    assert_eq!(ui.widget(group).selected, 1, "bound initial selection");
    assert!(ui.has_text("choice:1 picks:0"), "texts: {:?}", ui.texts());

    // A user pick runs the writeback and then the handler.
    ui.select(group, 2);
    assert_eq!(ui.widget(group).selected, 2);
    assert!(ui.has_text("choice:2 picks:1"), "texts: {:?}", ui.texts());

    // Items shrink under the selection: the backend clamps silently, so no
    // SelectionChanged reaches the JS side — the signal keeps its value and
    // the pick count stays put.
    ui.click("shrink");
    assert_eq!(ui.widget(group).items, vec!["only"]);
    assert_eq!(ui.widget(group).selected, 0);
    assert!(ui.has_text("choice:2 picks:1"), "texts: {:?}", ui.texts());
}

#[test]
fn number_input_spins_commits_and_clamps() {
    let dir = scratch("number");
    fs::write(
        dir.join("number.ts"),
        r#"
import { signal, Column, Text, Button, NumberInput, run } from 'aluminium';

run({ title: 'Numbers', width: 400, height: 300 }, () => {
  const qty = signal(5);
  const changes = signal(0);
  return Column(
    // The handler is set AFTER bind(): both must run, writeback first.
    NumberInput(0, 10).step(2.5).bind(qty)
      .onChange(() => changes.update((n: number) => n + 1)),
    Button('big').onClick(() => qty.set(50)),
    Text(() => `qty:${qty.get()} changes:${changes.get()}`),
  ).gap(8);
});
"#,
    )
    .expect("write number.ts");

    let app = build_app(&dir.join("number.ts")).expect("build_app");
    let mut ui = app.headless();

    let input = ui.only(WidgetKind::NumberInput);
    assert_eq!((ui.widget(input).min, ui.widget(input).max), (0.0, 10.0));
    assert_eq!(ui.widget(input).step, 2.5);
    assert_eq!(ui.widget(input).value, 5.0, "bound initial value");
    assert!(ui.has_text("qty:5 changes:0"), "texts: {:?}", ui.texts());

    // Arrow clicks step by 2.5 and run the writeback then the handler.
    ui.spin(input, true);
    assert_eq!(ui.widget(input).value, 7.5);
    assert!(ui.has_text("qty:7.5 changes:1"), "texts: {:?}", ui.texts());
    ui.spin(input, true);
    assert_eq!(ui.widget(input).value, 10.0);
    assert!(ui.has_text("qty:10 changes:2"), "texts: {:?}", ui.texts());

    // At the top of the range an up-arrow changes nothing and emits nothing.
    ui.spin(input, true);
    assert_eq!(ui.widget(input).value, 10.0);
    assert!(ui.has_text("qty:10 changes:2"), "texts: {:?}", ui.texts());

    // A typed commit beyond the range is clamped before it is emitted.
    ui.commit_number(input, -3.0);
    assert_eq!(ui.widget(input).value, 0.0);
    assert!(ui.has_text("qty:0 changes:3"), "texts: {:?}", ui.texts());

    // A programmatic out-of-range value clamps in the widget without
    // echoing — the signal keeps the raw value and the count stays put.
    ui.click("big");
    assert_eq!(ui.widget(input).value, 10.0);
    assert!(ui.has_text("qty:50 changes:3"), "texts: {:?}", ui.texts());
}

#[test]
fn divider_is_thin_and_follows_parent_axis() {
    let dir = scratch("divider");
    fs::write(
        dir.join("divider.ts"),
        r#"
import { Column, Row, Text, Button, Divider, run } from 'aluminium';

run({ title: 'Divided', width: 400, height: 300 }, () => {
  return Column(
    Text('above'),
    Divider(),
    Row(
      Button('left'),
      Divider(),
      Button('right'),
    ),
  );
});
"#,
    )
    .expect("write divider.ts");

    let app = build_app(&dir.join("divider.ts")).expect("build_app");
    let ui = app.headless();

    let dividers: Vec<_> = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::Divider)
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(dividers.len(), 2);
    let (a, b) = (ui.widget(dividers[0]), ui.widget(dividers[1]));
    let (horizontal, vertical) = if a.frame.width >= a.frame.height {
        (a, b)
    } else {
        (b, a)
    };
    // In the Column: full window width, 1pt tall.
    assert_eq!(horizontal.frame.height, 1.0);
    assert_eq!(horizontal.frame.width, 400.0);
    // In the Row: 1pt wide, stretched to the row's height.
    assert_eq!(vertical.frame.width, 1.0);
    let left = ui.widget(ui.find_by_text("left").expect("left button"));
    assert_eq!(
        vertical.frame.height, left.frame.height,
        "row divider should stretch to the row's height"
    );
}

#[test]
fn window_size_and_breakpoint_react_to_resizes() {
    let dir = scratch("responsive");
    fs::write(
        dir.join("responsive.ts"),
        r#"
import { Column, Text, Dyn, useWindowSize, useBreakpoint, run } from 'aluminium';

run({ title: 'Responsive', width: 800, height: 600 }, () => {
  const size = useWindowSize();
  const bp = useBreakpoint();
  return Column(
    Dyn(() => Text(`w: ${size.get().width}`)),
    Dyn(() => Text(`bp: ${bp.get()}`)),
  );
});
"#,
    )
    .expect("write responsive.ts");

    let app = build_app(&dir.join("responsive.ts")).expect("build_app");
    let mut ui = app.headless();

    assert!(ui.has_text("w: 800"), "texts: {:?}", ui.texts());
    assert!(ui.has_text("bp: medium"), "texts: {:?}", ui.texts());

    ui.resize(WindowId(1), 500.0, 400.0);
    assert!(ui.has_text("w: 500"), "texts: {:?}", ui.texts());
    assert!(ui.has_text("bp: compact"), "texts: {:?}", ui.texts());

    ui.resize(WindowId(1), 1200.0, 800.0);
    assert!(ui.has_text("bp: expanded"), "texts: {:?}", ui.texts());
}

#[test]
fn scripts_that_never_call_run_are_an_error() {
    let dir = scratch("norun");
    fs::write(dir.join("norun.ts"), "const x: number = 1;\nexport {};\n").expect("write");
    let Err(err) = build_app(&dir.join("norun.ts")) else {
        panic!("build_app must fail for a script that never calls run()");
    };
    assert!(err.to_string().contains("never called run"), "got: {err}");
}

#[test]
fn type_errors_in_entry_report_location() {
    let dir = scratch("badentry");
    fs::write(dir.join("bad.ts"), "let a = 1;\nconst x: = 2;\n").expect("write");
    let Err(err) = build_app(&dir.join("bad.ts")) else {
        panic!("build_app must fail for a script with syntax errors");
    };
    assert!(
        err.to_string().contains("bad.ts:2:"),
        "expected file:line in: {err}"
    );
}

// ---------------------------------------------------------------------------
// Coverage for the rest of the API: timers, effect/batch, Scroll, spacers,
// style props, window close and error paths.

/// Write `source` as `<name>.ts` in a fresh scratch dir and load it.
fn load(name: &str, source: &str) -> (aluminium_js::ScriptApp, PathBuf) {
    let dir = scratch(name);
    let path = dir.join(format!("{name}.ts"));
    fs::write(&path, source).expect("write script");
    let script = aluminium_js::load_app(&path).expect("load_app");
    (script, path)
}

/// 1-based line of the first line of `source` containing `marker`.
fn line_of(source: &str, marker: &str) -> usize {
    source
        .lines()
        .position(|line| line.contains(marker))
        .expect("marker present")
        + 1
}

#[test]
fn set_timeout_fires_on_core_timers() {
    let (script, _) = load(
        "timeout",
        r#"
import { signal, Column, Text, Button, run } from 'aluminium';

const log = signal<string[]>([]);
const push = (entry: string) => log.update((xs: string[]) => [...xs, entry]);

// Created during module evaluation: starts when the window builds.
setTimeout(() => push('top-level'), 10);
// Cleared before it is due: never fires.
const cancelled = setTimeout(() => push('cancelled'), 5);
clearTimeout(cancelled);

run({ title: 'Timers', width: 300, height: 200 }, () =>
  Column(
    Text(() => log.get().join(',')),
    Button('later').onClick(() => {
      // Extra arguments are passed through; 0ms runs after 1ms.
      setTimeout((a: string, b: number) => push(`${a}${b}`), 0, 'zero', 0);
      setTimeout(() => push('fifty'), 50);
    }),
  ),
);
"#,
    );
    let mut ui = script.app.headless();
    assert!(ui.has_text(""), "texts: {:?}", ui.texts());

    ui.advance_timers(9);
    assert!(!ui.has_text("top-level"), "fired early: {:?}", ui.texts());
    ui.advance_timers(1);
    assert!(ui.has_text("top-level"), "texts: {:?}", ui.texts());

    ui.click("later");
    ui.advance_timers(1);
    assert!(ui.has_text("top-level,zero0"), "texts: {:?}", ui.texts());
    ui.advance_timers(48);
    assert!(ui.has_text("top-level,zero0"), "texts: {:?}", ui.texts());
    ui.advance_timers(1);
    assert!(
        ui.has_text("top-level,zero0,fifty"),
        "texts: {:?}",
        ui.texts()
    );

    // One-shot timers fire once.
    ui.advance_timers(1000);
    assert!(
        ui.has_text("top-level,zero0,fifty"),
        "texts: {:?}",
        ui.texts()
    );
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}

#[test]
fn set_interval_repeats_until_cleared_and_outlives_dyn_rebuilds() {
    let (script, _) = load(
        "interval",
        r#"
import { signal, Column, Text, Button, Dyn, run } from 'aluminium';

const ticks = signal(0);
const epoch = signal(0);
let id = 0;

run({ title: 'Interval', width: 300, height: 200 }, () =>
  Column(
    Text(() => `ticks:${ticks.get()}`),
    // Created inside a Dyn builder: a rebuild must not cancel it, because
    // timers follow setInterval/clearInterval, not reactive scopes.
    Dyn(() => {
      if (epoch.get() === 0 && id === 0) {
        id = setInterval(() => {
          ticks.update((n: number) => n + 1);
          if (ticks.get() === 3) clearInterval(id);
        }, 20);
      }
      return Text(`epoch:${epoch.get()}`);
    }),
    Button('rebuild').onClick(() => epoch.update((n: number) => n + 1)),
  ),
);
"#,
    );
    let mut ui = script.app.headless();
    ui.advance_timers(20);
    assert!(ui.has_text("ticks:1"), "texts: {:?}", ui.texts());
    ui.click("rebuild");
    assert!(ui.has_text("epoch:1"), "texts: {:?}", ui.texts());
    ui.advance_timers(20);
    assert!(
        ui.has_text("ticks:2"),
        "survived the rebuild: {:?}",
        ui.texts()
    );
    ui.advance_timers(20);
    assert!(ui.has_text("ticks:3"), "texts: {:?}", ui.texts());
    // Cleared from inside its own callback: no more ticks.
    ui.advance_timers(200);
    assert!(ui.has_text("ticks:3"), "texts: {:?}", ui.texts());
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}

#[test]
fn effect_reruns_on_change_and_batch_coalesces_writes() {
    let (script, _) = load(
        "effectbatch",
        r#"
import { signal, effect, batch, Column, Text, Button, run } from 'aluminium';

const a = signal(1);
const b = signal(10);
const runs = signal(0);
const sum = signal(0);
// A plain counter: `runs.update` would read `runs` inside the effect and
// subscribe it to its own write.
let count = 0;

run({ title: 'Effects', width: 300, height: 200 }, () => {
  effect(() => {
    sum.set(a.get() + b.get());
    runs.set(++count);
  });
  return Column(
    Text(() => `sum:${sum.get()} runs:${runs.get()}`),
    Button('one').onClick(() => a.set(2)),
    // Handlers are batched by the core anyway; batch() inside an effect-free
    // timer callback is what proves the JS batch() itself coalesces.
    Button('both').onClick(() => setTimeout(() => batch(() => { a.set(5); b.set(20); }), 1)),
    Button('unbatched').onClick(() => setTimeout(() => { a.set(7); b.set(30); }, 1)),
  );
});
"#,
    );
    let mut ui = script.app.headless();
    assert!(ui.has_text("sum:11 runs:1"), "texts: {:?}", ui.texts());
    ui.click("one");
    assert!(ui.has_text("sum:12 runs:2"), "texts: {:?}", ui.texts());
    ui.click("both");
    ui.advance_timers(1);
    assert!(
        ui.has_text("sum:25 runs:3"),
        "two writes in one batch must run the effect once: {:?}",
        ui.texts()
    );
    ui.click("unbatched");
    ui.advance_timers(1);
    // Timer callbacks are batched by the core too, so even unbatched
    // writes run the effect once per tick.
    assert!(ui.has_text("sum:37 runs:4"), "texts: {:?}", ui.texts());
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}

#[test]
fn batch_inside_an_effect_defers_dependents_until_it_returns() {
    let (script, _) = load(
        "nestedbatch",
        r#"
import { signal, effect, batch, Column, Text, run } from 'aluminium';

const first = signal('a');
const last = signal('b');
// Plain array: writing a signal the effect also reads would loop.
const seen: string[] = [];

run({ title: 'Batch', width: 300, height: 200 }, () => {
  effect(() => {
    seen.push(`${first.get()}${last.get()}`);
  });
  // A write pair outside any handler or tick: without batch() the effect
  // would observe the half-updated 'xb'.
  batch(() => {
    first.set('x');
    last.set('y');
  });
  return Column(Text(seen.join(' ')));
});
"#,
    );
    let ui = script.app.headless();
    assert!(ui.has_text("ab xy"), "texts: {:?}", ui.texts());
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}

#[test]
fn scroll_wraps_its_content_and_spacers_shape_layout() {
    let (script, _) = load(
        "scrollspacer",
        r#"
import { Column, Row, Text, Button, Scroll, Spacer, FixedSpacer, run } from 'aluminium';

run({ title: 'Layout', width: 400, height: 300 }, () =>
  Column(
    Row(Button('left'), Spacer(), Button('right')),
    Text('above'),
    FixedSpacer(30),
    Text('below'),
    Scroll(Column(...Array.from({ length: 40 }, (_, i) => Text(`row ${i}`)))),
  ),
);
"#,
    );
    let ui = script.app.headless();

    // Spacer pushes 'right' against the window's right edge.
    let left = ui.widget(ui.find_by_text("left").expect("left"));
    let right = ui.widget(ui.find_by_text("right").expect("right"));
    assert_eq!(left.frame.x, 0.0);
    assert_eq!(right.frame.x + right.frame.width, 400.0);

    // FixedSpacer opens an exact 30pt gap in the column.
    let above = ui.widget(ui.find_by_text("above").expect("above"));
    let below = ui.widget(ui.find_by_text("below").expect("below"));
    assert_eq!(below.frame.y - (above.frame.y + above.frame.height), 30.0);

    // Scroll grows into the remaining height and its content is taller.
    let scroll = ui.widget(ui.only(WidgetKind::Scroll));
    assert_eq!(scroll.frame.y + scroll.frame.height, 300.0);
    let (_, content_height) = scroll.scroll_content.expect("content size reported");
    assert!(
        content_height > scroll.frame.height,
        "40 rows overflow the viewport: {content_height} vs {}",
        scroll.frame.height
    );
    assert!(ui.has_text("row 39"));
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}

#[test]
fn style_props_reach_the_native_widgets() {
    let (script, _) = load(
        "style",
        r#"
import { Column, Row, Text, Button, TextInput, Checkbox, run } from 'aluminium';

run({ title: 'Style', width: 400, height: 400 }, () =>
  Column(
    Text('styled').fontSize(20).bold().color('#3366cc').wrap().textAlign('center'),
    Text('plain'),
    Button('big').fontSize(18).width(120).height(40),
    TextInput().fontSize(15).margin(10),
    Checkbox('check').fontSize(11),
    Row(Text('padded')).padding([12, 6]),
    Column(Text('min')).minWidth(150).minHeight(50).alignSelf('start'),
    // Wrapping text far wider than the cap: only maxWidth keeps it at 60.
    Column(Text('max: a label that is much wider than sixty points').wrap()).maxWidth(60).alignSelf('start'),
    Row(Text('a'), Text('b')).gap(25).justify('end'),
  ).align('stretch'),
);
"#,
    );
    let ui = script.app.headless();

    let styled = ui.widget(ui.find_by_text("styled").expect("styled"));
    assert_eq!(styled.font_size, Some(20.0));
    assert!(styled.bold);
    assert_eq!(
        styled.text_color,
        Some(aluminium_core::Rgba::rgb(0x33, 0x66, 0xcc))
    );
    assert!(styled.wrap);
    assert_eq!(styled.align, aluminium_core::TextAlign::Center);

    let plain = ui.widget(ui.find_by_text("plain").expect("plain"));
    assert_eq!(plain.font_size, None);
    assert!(!plain.bold);
    assert_eq!(plain.text_color, None);

    let big = ui.widget(ui.find_by_text("big").expect("big"));
    assert_eq!(big.font_size, Some(18.0));
    assert_eq!((big.frame.width, big.frame.height), (120.0, 40.0));

    let input = ui.widget(ui.only(WidgetKind::TextInput));
    assert_eq!(input.font_size, Some(15.0));
    assert_eq!(input.frame.x, 10.0, "margin insets the input");

    let check = ui.widget(ui.only(WidgetKind::Checkbox));
    assert_eq!(check.font_size, Some(11.0));

    let padded = ui.widget(ui.find_by_text("padded").expect("padded"));
    assert_eq!(padded.frame.x, 12.0, "horizontal padding");

    let min = ui.widget(ui.find_by_text("min").expect("min"));
    let max = ui.widget(
        ui.find_by_text("max: a label that is much wider than sixty points")
            .expect("max"),
    );
    assert!(min.frame.y + 50.0 <= max.frame.y, "minHeight reserves 50pt");
    assert_eq!(max.frame.width, 60.0, "maxWidth caps the label");
    assert!(
        max.frame.height > min.frame.height,
        "the capped label wraps"
    );

    let a = ui.widget(ui.find_by_text("a").expect("a"));
    let b = ui.widget(ui.find_by_text("b").expect("b"));
    assert_eq!(b.frame.x - (a.frame.x + a.frame.width), 25.0, "gap");
    assert_eq!(b.frame.x + b.frame.width, 400.0, "justify end");
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}

#[test]
fn closing_the_last_window_quits_and_stops_timers() {
    let (script, _) = load(
        "close",
        r#"
import { signal, Column, Text, Button, run } from 'aluminium';

const ticks = signal(0);
// A 1 MiB buffer captured by the interval callback: teardown must release
// the callback, not just stop the core timer.
const ballast = new Uint8Array(1 << 20);
setInterval(() => ticks.update((n: number) => n + ballast[0] + 1), 10);

run({ title: 'Closable', width: 300, height: 200 }, () =>
  Column(
    Text(() => `ticks:${ticks.get()}`),
    // Outstanding at close: a one-shot that never got to fire.
    Button('arm').onClick(() => setTimeout(() => ticks.set(-1), 10_000)),
  ),
);
"#,
    );
    let runtime = script.runtime.clone();
    let mut ui = script.app.headless();
    ui.advance_timers(10);
    assert!(ui.has_text("ticks:1"), "texts: {:?}", ui.texts());
    ui.click("arm");
    assert_eq!(runtime.timer_slots(), 2, "interval + armed timeout");
    assert_eq!(runtime.timer_callbacks(), 2);

    ui.request_close(WindowId(1));
    assert!(ui.is_quit(), "closing the only window quits");
    assert!(!ui.windows[&WindowId(1)].open);
    // Teardown empties both registries: no host timer slot and no JS
    // callback (with whatever it captured) outlives the app.
    assert_eq!(runtime.timer_slots(), 0, "host timer slots after close");
    assert_eq!(
        runtime.timer_callbacks(),
        0,
        "JS timer callbacks after close"
    );
    // The core ignores events after quitting; a late tick is harmless.
    ui.advance_timers(100);
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}

#[test]
fn closing_one_of_two_windows_keeps_timers_running() {
    let (script, _) = load(
        "closeone",
        r#"
import { signal, Column, Text, run } from 'aluminium';

const ticks = signal(0);
setInterval(() => ticks.update((n: number) => n + 1), 10);

run({ title: 'First' }, () => Column(Text(() => `first:${ticks.get()}`)));
run({ title: 'Second' }, () => Column(Text(() => `second:${ticks.get()}`)));
"#,
    );
    let runtime = script.runtime.clone();
    let mut ui = script.app.headless();
    ui.request_close(WindowId(1));
    assert!(!ui.is_quit());
    assert_eq!(
        runtime.timer_slots(),
        1,
        "timers are app-wide, not per window"
    );
    ui.advance_timers(10);
    assert!(ui.has_text("second:1"), "texts: {:?}", ui.texts());
    ui.request_close(WindowId(2));
    assert!(ui.is_quit());
    assert_eq!(runtime.timer_slots(), 0);
    assert_eq!(runtime.timer_callbacks(), 0);
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}

const WEIGHTED: &str = r#"
import { Column, Text, run } from 'aluminium';
run({ title: 'Type' }, () => Column(Text('semibold').fontWeight(600).lineHeight(1.5)));
"#;

#[test]
fn a_numeric_weight_and_line_height_reach_a_backend_that_has_them() {
    let (script, _) = load("weighted", WEIGHTED);
    let ui = script.app.headless();
    let label = &ui.widgets[&ui.find_by_text("semibold").unwrap()];
    assert_eq!(
        label.chrome.font_weight,
        Some(aluminium_core::FontWeight::SEMIBOLD)
    );
    assert_eq!(label.chrome.line_height, Some(1.5));
}

#[test]
fn without_the_capabilities_the_core_lowers_weight_to_bold_and_drops_line_height() {
    let (script, _) = load("weightedoff", WEIGHTED);
    let mut caps = aluminium_core::headless::headless_capabilities();
    caps.font_weights = false;
    caps.line_height = false;
    let ui = script.app.headless_with(caps);
    let label = &ui.widgets[&ui.find_by_text("semibold").unwrap()];
    assert_eq!(label.chrome.font_weight, None, "no FontWeight sent");
    assert!(label.bold, "semibold shows bold");
    assert_eq!(label.chrome.line_height, None, "no LineHeight sent");
}

/// Two windows: `Keep` refuses to close while `dirty` is set.
const VETO: &str = r#"
import { Column, Text, run } from 'aluminium';

let dirty = true;
(globalThis as any).setDirty = (d: boolean) => { dirty = d; };
run({ title: 'Other' }, () => Column(Text('other')));
run({ title: 'Keep', onCloseRequested: () => !dirty }, () => Column(Text('unsaved')));
"#;

#[test]
fn a_platform_quit_asks_script_windows_and_honours_a_veto() {
    let (script, _) = load("quitveto", VETO);
    let mut ui = script.app.headless();
    ui.request_close(WindowId(2));
    assert!(ui.windows[&WindowId(2)].open, "a close is vetoed");

    ui.request_quit();
    assert!(!ui.is_quit(), "the quit is vetoed too");
    assert!(ui.windows[&WindowId(2)].open, "and the window stays");
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}

#[test]
fn a_host_request_quit_asks_script_windows_and_honours_a_veto() {
    let (script, _) = load("hostquitveto", VETO);
    let mut ui = script.app.headless();
    ui.core().handle().request_quit().unwrap();
    ui.flush();
    assert!(!ui.is_quit(), "vetoed");
    assert!(ui.windows[&WindowId(2)].open);
}

#[test]
fn a_platform_quit_closes_agreeing_script_windows_and_quits() {
    let (script, _) = load(
        "quitok",
        r#"
import { Column, Text, run } from 'aluminium';
run({ title: 'One', onCloseRequested: () => true }, () => Column(Text('one')));
run({ title: 'Two' }, () => Column(Text('two')));
"#,
    );
    let mut ui = script.app.headless();
    ui.request_quit();
    assert!(ui.is_quit());
    assert!(ui.windows.values().all(|w| !w.open));
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}

/// A script with one timer from module evaluation and one from the root.
const TWO_TIMERS: &str = r#"
import { signal, Column, Text, run } from 'aluminium';

const ticks = signal(0);
setInterval(() => ticks.update((n: number) => n + 1), 10);

run({ title: 'Timers' }, () => {
  setTimeout(() => ticks.set(-1), 10_000);
  return Column(Text(() => `ticks:${ticks.get()}`));
});
"#;

#[test]
fn timers_are_released_when_run_with_returns() {
    // `HeadlessBackend` builds the UI and returns without closing any
    // window, so only the app's teardown can release the timers.
    let (script, _) = load("runreturn", TWO_TIMERS);
    let runtime = script.runtime.clone();
    script
        .app
        .run_with(aluminium_core::headless::HeadlessBackend)
        .expect("headless run");
    assert_eq!(runtime.timer_slots(), 0, "host timer slots after run_with");
    assert_eq!(runtime.timer_callbacks(), 0, "JS callbacks after run_with");
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}

#[test]
fn timers_are_released_when_a_running_app_is_dropped() {
    let (script, _) = load("dropapp", TWO_TIMERS);
    let runtime = script.runtime.clone();
    let mut ui = script.app.headless();
    ui.advance_timers(10);
    assert!(ui.has_text("ticks:1"), "texts: {:?}", ui.texts());
    assert_eq!(runtime.timer_slots(), 2, "interval + timeout while running");
    drop(ui);
    assert_eq!(runtime.timer_slots(), 0, "host timer slots after drop");
    assert_eq!(runtime.timer_callbacks(), 0, "JS callbacks after drop");
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}

#[test]
fn timers_are_released_when_an_app_is_dropped_unrun() {
    // Timers created during module evaluation wait for the first window;
    // an app that never runs must still release them.
    let (script, _) = load("unrun", TWO_TIMERS);
    let runtime = script.runtime.clone();
    assert_eq!(runtime.timer_slots(), 1, "the module's queued interval");
    drop(script.app);
    assert_eq!(runtime.timer_slots(), 0);
    assert_eq!(runtime.timer_callbacks(), 0);
}

#[test]
fn a_throwing_root_is_reported_with_its_typescript_line() {
    let source = r#"
import { Column, Text, run } from 'aluminium';

// Type-only declarations are erased, which shifts every generated line
// below them; the reported line must still be the TypeScript one.
interface Config {
  title: string;
  depth: number;
}
type Mode = 'a' | 'b';

run({ title: 'Broken' }, () => {
  const config: Config = { title: 'x', depth: 1 };
  const mode: Mode = 'a';
  if (config.depth > 0 && mode === 'a') {
    throw new Error('root exploded'); // THROW-HERE
  }
  return Column(Text('unreachable'));
});
"#;
    let (script, path) = load("rootthrow", source);
    let ui = script.app.headless();
    assert!(ui.texts().is_empty(), "a broken root renders empty");

    assert_eq!(script.errors.count(), 1, "{:?}", script.errors.messages());
    let message = &script.errors.messages()[0];
    assert!(
        message.starts_with("error while building the UI root: root exploded"),
        "{message}"
    );
    let canonical = path.canonicalize().expect("canonical path");
    let expected = format!("{}:{}:", canonical.display(), line_of(source, "THROW-HERE"));
    assert!(
        message.contains(&expected),
        "expected the TypeScript location {expected} in:\n{message}"
    );
}

#[test]
fn errors_in_imported_typescript_modules_map_to_their_own_lines() {
    let dir = scratch("importmap");
    let helper = r#"
export interface Shape {
  kind: 'circle';
  radius: number;
}

export function area(shape: Shape): number {
  if (shape.radius < 0) {
    throw new RangeError('negative radius'); // HELPER-THROW
  }
  return Math.PI * shape.radius ** 2;
}
"#;
    fs::write(dir.join("helper.ts"), helper).expect("write helper.ts");
    fs::write(
        dir.join("main.ts"),
        r#"
import { Column, Button, run } from 'aluminium';
import { area } from './helper.ts';

run({ title: 'Import' }, () =>
  Column(Button('measure').onClick(() => { area({ kind: 'circle', radius: -1 }); })),
);
"#,
    )
    .expect("write main.ts");
    let script = aluminium_js::load_app(&dir.join("main.ts")).expect("load_app");
    let mut ui = script.app.headless();
    ui.click("measure");

    assert_eq!(script.errors.count(), 1, "{:?}", script.errors.messages());
    let message = &script.errors.messages()[0];
    let helper_path = dir.join("helper.ts").canonicalize().expect("canonical");
    let expected = format!(
        "{}:{}:",
        helper_path.display(),
        line_of(helper, "HELPER-THROW")
    );
    assert!(message.contains("negative radius"), "{message}");
    assert!(
        message.contains(&expected),
        "expected {expected} in:\n{message}"
    );
}

#[test]
fn unknown_view_kinds_and_bad_props_are_reported() {
    let (script, _) = load(
        "badviews",
        r#"
import { signal, Column, Text, Dyn, Button, run } from 'aluminium';

const broken = signal(false);

run({ title: 'Bad views' }, () =>
  Column(
    Text('fine'),
    Dyn(() => (broken.get() ? ({ kind: 'blink' } as any) : Text('dyn ok'))),
    Button('break').onClick(() => broken.set(true)),
    Dyn(() => Text('bad colour').color('#nothex' as any)),
  ),
);
"#,
    );
    let mut ui = script.app.headless();
    assert!(
        ui.has_text("fine") && ui.has_text("dyn ok"),
        "{:?}",
        ui.texts()
    );
    assert_eq!(script.errors.count(), 1, "{:?}", script.errors.messages());
    assert!(
        script.errors.messages()[0].contains("invalid color '#nothex'"),
        "{:?}",
        script.errors.messages()
    );

    ui.click("break");
    assert!(!ui.has_text("dyn ok"), "{:?}", ui.texts());
    assert_eq!(script.errors.count(), 2, "{:?}", script.errors.messages());
    assert_eq!(
        script.errors.messages()[1],
        "error in Dyn builder: unknown view kind 'blink'"
    );
}

#[test]
fn handler_effect_and_timer_errors_are_reported_and_the_app_keeps_running() {
    let (script, _) = load(
        "handlererrors",
        r#"
import { signal, effect, Column, Text, Button, TextInput, run } from 'aluminium';

const clicks = signal(0);
const poisoned = signal(false);

run({ title: 'Errors' }, () => {
  effect(() => {
    if (poisoned.get()) throw new Error('effect failed');
  });
  return Column(
    Text(() => `clicks:${clicks.get()}`),
    Button('count').onClick(() => clicks.update((n: number) => n + 1)),
    Button('throw').onClick(() => { throw new Error('handler failed'); }),
    Button('poison').onClick(() => poisoned.set(true)),
    Button('timer').onClick(() => setTimeout(() => { throw new Error('timer failed'); }, 5)),
    Button('bad timer').onClick(() => setTimeout('not a function' as any, 5)),
    TextInput().onInput(() => { throw new Error('input failed'); }),
  );
});
"#,
    );
    let mut ui = script.app.headless();
    ui.click("throw");
    ui.click("poison");
    ui.click("timer");
    ui.advance_timers(5);
    ui.click("bad timer");
    let input = ui.only(WidgetKind::TextInput);
    ui.type_text(input, "x");

    // The UI still works after every failure.
    ui.click("count");
    assert!(ui.has_text("clicks:1"), "texts: {:?}", ui.texts());

    let messages = script.errors.messages();
    let expect = [
        "error in onClick handler: handler failed",
        "uncaught error in effect: effect failed",
        "uncaught error in timer callback: timer failed",
        "error in onClick handler: setTimeout: the callback must be a function",
        "error in onInput handler: input failed",
    ];
    assert_eq!(messages.len(), expect.len(), "{messages:#?}");
    for (message, prefix) in messages.iter().zip(expect) {
        assert!(
            message.starts_with(prefix),
            "{message:?} should start with {prefix:?}"
        );
    }
}

#[test]
fn misuse_errors_explain_themselves() {
    let (script, _) = load(
        "misuse",
        r#"
import { signal, Column, Text, Button, Dyn, run } from 'aluminium';

let stale: { get(): number } | undefined;
const epoch = signal(0);

run({ title: 'Misuse' }, () =>
  Column(
    Dyn(() => {
      epoch.get();
      if (!stale) stale = signal(1);
      return Text('dyn');
    }),
    Button('rebuild').onClick(() => epoch.update((n: number) => n + 1)),
    Button('read stale').onClick(() => stale!.get()),
    Button('bind').onClick(() => (Button('x') as any).bind(signal(''))),
  ),
);
"#,
    );
    let mut ui = script.app.headless();
    ui.click("rebuild");
    ui.click("read stale");
    ui.click("bind");
    let messages = script.errors.messages();
    assert_eq!(messages.len(), 2, "{messages:#?}");
    assert!(
        messages[0].contains("is no longer alive"),
        "{}",
        messages[0]
    );
    assert!(
        messages[1].contains("bind() is not supported on button"),
        "{}",
        messages[1]
    );
}

#[test]
fn promise_rejections_during_startup_are_logged() {
    let (script, _) = load(
        "startreject",
        r#"
import { Column, run } from 'aluminium';

Promise.reject(new Error('module-level rejection'));

run({ title: 'Rejections' }, () => {
  Promise.resolve().then(() => { throw new Error('root-level rejection'); });
  return Column();
});
"#,
    );
    // The module-level rejection is reported while loading...
    assert_eq!(script.errors.count(), 1, "{:?}", script.errors.messages());
    // ...and the root's during the initial build.
    let _ui = script.app.headless();
    let messages = script.errors.messages();
    assert_eq!(messages.len(), 2, "{messages:#?}");
    assert!(
        messages[0].contains("module-level rejection"),
        "{}",
        messages[0]
    );
    assert!(
        messages[1].contains("root-level rejection"),
        "{}",
        messages[1]
    );
}

#[test]
fn a_throwing_module_body_is_reported_once_with_its_typescript_line() {
    let dir = scratch("modulethrow");
    let source = r#"
type Unused = { a: number };
interface AlsoUnused {
  b: string;
}
throw new Error('module body failed'); // MODULE-THROW
"#;
    fs::write(dir.join("app.ts"), source).expect("write");
    let Err(err) = aluminium_js::load_app(&dir.join("app.ts")) else {
        panic!("a throwing module body must fail to load");
    };
    let message = err.to_string();
    let path = dir.join("app.ts").canonicalize().expect("canonical");
    let expected = format!("{}:{}:", path.display(), line_of(source, "MODULE-THROW"));
    assert!(message.contains("module body failed"), "{message}");
    assert!(
        message.contains(&expected),
        "expected {expected} in:\n{message}"
    );
}

#[test]
fn frames_map_when_the_path_contains_parentheses() {
    let dir = scratch("parens").join("folder (copy)");
    fs::create_dir_all(&dir).expect("create dir");
    let source = r#"
import { Column, Button, run } from 'aluminium';

interface Unused {
  a: number;
}

run({ title: 'Parens' }, () =>
  Column(Button('boom').onClick(() => { throw new Error('in parens'); })), // THROW-HERE
);
"#;
    fs::write(dir.join("app.ts"), source).expect("write");
    let script = aluminium_js::load_app(&dir.join("app.ts")).expect("load_app");
    let mut ui = script.app.headless();
    ui.click("boom");
    let message = &script.errors.messages()[0];
    let path = dir.join("app.ts").canonicalize().expect("canonical");
    let expected = format!("{}:{}:", path.display(), line_of(source, "THROW-HERE"));
    assert!(
        message.contains(&expected),
        "expected {expected} in:\n{message}"
    );
}

#[test]
fn two_apps_loaded_from_one_path_keep_their_own_source_maps() {
    let dir = scratch("samepath");
    let path = dir.join("app.ts");
    let first = r#"
import { Column, Button, run } from 'aluminium';
run({ title: 'First' }, () =>
  Column(Button('boom').onClick(() => { throw new Error('first'); })), // FIRST-THROW
);
"#;
    fs::write(&path, first).expect("write first");
    let first_app = aluminium_js::load_app(&path).expect("load first");

    // The same path, rewritten so the throw sits on a very different line.
    let second = format!(
        "{}\nimport {{ Column, Button, run }} from 'aluminium';\ntype T = number;\n\
         run({{ title: 'Second' }}, () =>\n  Column(Button('boom').onClick(() => {{ throw new Error('second'); }})),\n);\n",
        "interface Padding { a: number }\n".repeat(30)
    );
    fs::write(&path, &second).expect("write second");
    let second_app = aluminium_js::load_app(&path).expect("load second");

    let canonical = path.canonicalize().expect("canonical");
    let mut ui = first_app.app.headless();
    ui.click("boom");
    let message = &first_app.errors.messages()[0];
    let expected = format!("{}:{}:", canonical.display(), line_of(first, "FIRST-THROW"));
    assert!(
        message.contains(&expected),
        "the first app must use its own map ({expected}):\n{message}"
    );

    let mut ui = second_app.app.headless();
    ui.click("boom");
    let message = &second_app.errors.messages()[0];
    let expected = format!(
        "{}:{}:",
        canonical.display(),
        line_of(&second, "throw new Error('second')")
    );
    assert!(
        message.contains(&expected),
        "expected {expected} in:\n{message}"
    );
}

#[test]
fn an_async_handler_can_await_a_timer() {
    // The pattern docs/TYPESCRIPT.md recommends for awaiting timers.
    let (script, _) = load(
        "asynctimer",
        r#"
import { signal, Column, Text, Button, run } from 'aluminium';

const status = signal('idle');

run({ title: 'Async timer' }, () =>
  Column(
    Text(() => status.get()),
    Button('Save').onClick(async () => {
      status.set('saving');
      await new Promise((resolve) => setTimeout(resolve, 500));
      status.set('saved');
    }),
  ),
);
"#,
    );
    let mut ui = script.app.headless();
    ui.click("Save");
    assert!(ui.has_text("saving"), "texts: {:?}", ui.texts());
    ui.advance_timers(499);
    assert!(ui.has_text("saving"), "texts: {:?}", ui.texts());
    ui.advance_timers(1);
    assert!(ui.has_text("saved"), "texts: {:?}", ui.texts());
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}

#[test]
fn an_async_root_is_reported_as_such() {
    let (script, _) = load(
        "asyncroot",
        r#"
import { Column, Text, run } from 'aluminium';

run({ title: 'Async root' }, (async () => {
  await new Promise((resolve) => setTimeout(resolve, 10));
  return Column(Text('never'));
}) as any);
"#,
    );
    let _ui = script.app.headless();
    let messages = script.errors.messages();
    assert_eq!(messages.len(), 1, "{messages:#?}");
    assert!(
        messages[0]
            .starts_with("error while building the UI root: got a Promise instead of a view"),
        "{}",
        messages[0]
    );
}

#[test]
fn catching_thousands_of_pending_rejections_reports_only_the_uncaught_one() {
    // Every `Promise.reject` is recorded as unhandled and every `.catch`
    // then un-records it, both synchronously, so all 8,000 are pending at
    // once. The engine's unit tests check that this stays linear by
    // counting slot visits; this checks the outcome end to end.
    let (script, _) = load(
        "manyrejections",
        r#"
import { Column, Button, run } from 'aluminium';

function burst(n: number, uncaught: number) {
  const promises: Promise<never>[] = [];
  for (let i = 0; i < n; i++) promises.push(Promise.reject(new Error(`r${i}`)));
  promises.forEach((p, i) => {
    if (i !== uncaught) p.catch(() => {});
  });
}

run({ title: 'Rejections' }, () => Column(Button('burst').onClick(() => burst(8000, 4321))));
"#,
    );
    let mut ui = script.app.headless();
    ui.click("burst");
    let messages = script.errors.messages();
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains("r4321"), "{}", messages[0]);
    ui.click("burst");
    assert_eq!(
        script.errors.count(),
        2,
        "the storage is reusable after a drain"
    );
}

/// Load a script that is expected to fail, returning the error text.
fn load_err(name: &str, source: &str) -> String {
    let dir = scratch(name);
    let path = dir.join(format!("{name}.ts"));
    fs::write(&path, source).expect("write script");
    match aluminium_js::load_app(&path) {
        Ok(_) => panic!("{name} loaded"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn timers_are_released_when_the_module_throws() {
    let err = load_err(
        "throwtimers",
        r#"
const keep = new Uint8Array(1 << 20);
setInterval(() => keep[0]++, 10);
setTimeout(() => keep[0]++, 10);
throw new Error('startup failed');
"#,
    );
    assert!(err.contains("startup failed"), "{err}");
    assert_eq!(
        aluminium_js::thread_timer_usage(),
        (0, 0),
        "(slots, callbacks)"
    );
}

#[test]
fn timers_are_released_when_the_script_never_calls_run() {
    let err = load_err(
        "norun",
        r#"
setInterval(() => {}, 10);
setTimeout(() => {}, 10);
"#,
    );
    assert!(err.contains("never called run"), "{err}");
    assert_eq!(
        aluminium_js::thread_timer_usage(),
        (0, 0),
        "(slots, callbacks)"
    );
}

#[test]
fn a_signal_holding_an_object_returns_the_same_object_on_two_reads() {
    // State lives in the JS reactive runtime and is stored as-is: no JSON
    // round trip through native code, so object identity, prototypes and
    // non-JSON values (Maps, class instances, functions) all survive.
    let (script, _) = load(
        "identity",
        r#"
import { signal, computed, Column, Text, Button, run } from 'aluminium';

class Point { constructor(public x: number) {} norm() { return Math.abs(this.x); } }

const original = { nested: { deep: true }, map: new Map([['k', 1]]), point: new Point(-3), f: () => 7 };
const state = signal(original);
const derived = computed(() => state.get());
const report = signal('');

const checks = (expected: object) => {
  const a = state.get();
  const b = state.get();
  return [
    a === b,
    a === expected,
    state.peek() === a,
    derived.get() === a,
  ].join(',');
};

run({ title: 'Identity' }, () => {
  report.set(`start:${checks(original)}:${original.map.get('k')}:${state.get().point.norm()}:${state.get().f()}`);
  return Column(
    Text(() => report.get()),
    Button('replace').onClick(() => {
      const next = { nested: { deep: false }, map: new Map(), point: new Point(5), f: () => 8 };
      state.set(next);
      report.set(`replaced:${checks(next)}:${state.get().point instanceof Point}`);
    }),
  );
});
"#,
    );
    let mut ui = script.app.headless();
    assert!(
        ui.has_text("start:true,true,true,true:1:3:7"),
        "texts: {:?}",
        ui.texts()
    );
    ui.click("replace");
    assert!(
        ui.has_text("replaced:true,true,true,true:true"),
        "texts: {:?}",
        ui.texts()
    );
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}

#[test]
fn a_keyed_list_keeps_and_moves_rows_instead_of_rebuilding_them() {
    let (script, _) = load(
        "keyed",
        r#"
import { signal, Column, Row, Text, TextInput, Button, List, run } from 'aluminium';

const items = signal(['a', 'b', 'c', 'd']);

run({ title: 'Keyed' }, () =>
  Column(
    List(
      () => items.get(),
      (name: string) => Row(Text(`row ${name}`), TextInput().placeholder(name)),
      (name: string) => name,
    ),
    Button('shuffle').onClick(() => items.set(['d', 'a', 'e', 'c'])),
    Button('reverse').onClick(() => items.set([...items.get()].reverse())),
  ),
);
"#,
    );
    let mut ui = script.app.headless();
    let label = |ui: &aluminium_js::ScriptUi, name: &str| {
        ui.find_by_text(&format!("row {name}"))
            .unwrap_or_else(|| panic!("row {name}: {:?}", ui.texts()))
    };
    let input_of = |ui: &aluminium_js::ScriptUi, name: &str| {
        let mut hits: Vec<_> = ui
            .widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::TextInput && w.placeholder == name)
            .map(|(id, _)| *id)
            .collect();
        assert_eq!(hits.len(), 1, "one input for {name}");
        hits.pop().unwrap()
    };
    // Row order as the platform shows it: the row labels, top to bottom
    // (stacks are laid out by the core, not native containers).
    let order = |ui: &aluminium_js::ScriptUi| -> Vec<String> {
        let mut rows: Vec<(f32, String)> = ui
            .widgets
            .iter()
            .filter(|(_, w)| w.text.starts_with("row "))
            .map(|(id, w)| (ui.absolute_frame(*id).y, w.text.clone()))
            .collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        rows.into_iter().map(|(_, text)| text).collect()
    };
    assert_eq!(order(&ui), ["row a", "row b", "row c", "row d"]);
    let (a, c, d) = (label(&ui, "a"), label(&ui, "c"), label(&ui, "d"));
    let input_c = input_of(&ui, "c");
    ui.type_text(input_c, "typed into c");

    ui.click("shuffle");
    assert_eq!(order(&ui), ["row d", "row a", "row e", "row c"]);
    // Surviving keys kept their native widgets, and the text in them.
    assert_eq!(label(&ui, "a"), a);
    assert_eq!(label(&ui, "c"), c);
    assert_eq!(label(&ui, "d"), d);
    assert_eq!(input_of(&ui, "c"), input_c);
    assert_eq!(ui.widget(input_c).text, "typed into c");
    assert!(ui.find_by_text("row b").is_none(), "b was removed");

    ui.click("reverse");
    assert_eq!(order(&ui), ["row c", "row e", "row a", "row d"]);
    assert_eq!(label(&ui, "a"), a);
    assert_eq!(ui.widget(input_c).text, "typed into c");
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}

#[test]
fn the_visual_layer_reaches_the_platform() {
    let (script, _) = load(
        "visual",
        r#"
import { signal, Surface, Text, Button, run } from 'aluminium';

const dark = signal(false);

run({ title: 'Visual' }, () =>
  Surface(
    Text('card').fontFamily('mono').lineLimit(2).truncation('middle'),
    Button('Save').role('default').buttonStyle('prominent').tooltip('saves'),
    Button('toggle').onClick(() => dark.set(!dark.get())),
  )
    .background(() => (dark.get() ? '#202020' : '#ffffff'))
    .cornerRadius(12)
    .borderWidth(1)
    .borderColor({ system: 'separator' })
    .opacity(0.9)
    .testId('card'),
);
"#,
    );
    let mut ui = script.app.headless();
    let card = ui.find_by_test_id("card").expect("card by test id");
    let rgba = |r: u8, g: u8, b: u8| Some(aluminium_core::Rgba { r, g, b, a: 255 });
    {
        let w = ui.widget(card);
        assert_eq!(w.kind, WidgetKind::Surface);
        assert_eq!(w.background, rgba(255, 255, 255));
        assert_eq!(w.corner_radius, 12.0);
        assert_eq!(w.border_width, 1.0);
        assert!(w.border_color.is_some(), "the system colour resolved");
        assert!((w.opacity - 0.9).abs() < 1e-6, "opacity {}", w.opacity);
    }
    ui.click("toggle");
    assert_eq!(
        ui.widget(card).background,
        rgba(0x20, 0x20, 0x20),
        "reactive background"
    );

    let label = ui.widget(ui.find_by_text("card").expect("card label"));
    assert_eq!(label.font_family, aluminium_core::FontFamily::Mono);
    assert_eq!(label.line_limit, 2);
    assert_eq!(label.truncation, aluminium_core::Truncation::Middle);
    let save = ui.widget(ui.find_by_text("Save").expect("Save"));
    assert_eq!(save.button_role, aluminium_core::ButtonRole::Default);
    assert_eq!(save.button_style, aluminium_core::ButtonStyle::Prominent);
    assert_eq!(save.tooltip.as_deref(), Some("saves"));
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}

/// The y of the label showing `text`, in window coordinates, and its height.
fn label_y(ui: &aluminium_js::ScriptUi, text: &str) -> (f64, f64) {
    let (id, _) = ui
        .widgets
        .iter()
        .find(|(_, w)| w.text == text)
        .unwrap_or_else(|| panic!("no label {text:?}: {:?}", ui.texts()));
    let frame = ui.absolute_frame(*id);
    (frame.y as f64, frame.height as f64)
}

/// The app's root view fills the window, as a Rust app's does (Rust's
/// `fill_window`): an automatic-height column, Scroll or Surface grows to
/// the window, through a Dyn too, while an explicit height is kept and a
/// Row keeps its content height.
#[test]
fn the_root_view_fills_the_window_unless_it_has_a_height() {
    let dir = scratch("root-fill");
    let cases = [
        // (root expression, label, expected y given the label height h)
        (
            "Column(Text('centre')).justify('center')",
            "centre",
            "centred",
        ),
        (
            "Dyn(() => Column(Text('dyn')).justify('center'))",
            "dyn",
            "centred",
        ),
        (
            "Surface(Text('surface')).justify('center')",
            "surface",
            "centred",
        ),
        (
            "Column(Text('fixed')).height(100).justify('center')",
            "fixed",
            "in 100",
        ),
        (
            "Column(Text('min')).minHeight(150).justify('center')",
            "min",
            "centred",
        ),
        ("Row(Text('row')).align('center')", "row", "top"),
    ];
    for (i, (root, text, expect)) in cases.into_iter().enumerate() {
        let file = dir.join(format!("fill{i}.ts"));
        fs::write(
            &file,
            format!(
                "import {{ Column, Row, Text, Dyn, Surface, run }} from 'aluminium';\n\
                 run({{ title: 'Fill', width: 320, height: 200 }}, () => {root});\n"
            ),
        )
        .expect("write script");
        let app = build_app(&file).expect("build_app");
        let ui = app.headless();
        let (y, h) = label_y(&ui, text);
        let want = match expect {
            "centred" => (200.0 - h) / 2.0,
            "in 100" => (100.0 - h) / 2.0,
            _ => 0.0,
        };
        assert!(
            (y - want).abs() < 1.0,
            "{root}: the label sits at y = {y}, expected about {want}"
        );
    }
}

/// A controlled field with no input handler still takes model writes after
/// the user edits it: it listens for its own edits, so its writes echo the
/// core's latest edit seq instead of being dropped as stale.
#[test]
fn a_controlled_field_without_a_handler_takes_a_model_reset_after_an_edit() {
    let dir = scratch("controlled-reset");
    fs::write(
        dir.join("reset.ts"),
        r#"
import { signal, Column, TextInput, Button, run } from 'aluminium';

run({ title: 'Reset', width: 320, height: 200 }, () => {
  const model = signal('start');
  return Column(
    TextInput().value(() => model.get()),
    Button('reset').onClick(() => model.set('reset')),
  );
});
"#,
    )
    .expect("write reset.ts");
    let app = build_app(&dir.join("reset.ts")).expect("build_app");
    let mut ui = app.headless();
    let input = ui.only(WidgetKind::TextInput);
    assert_eq!(ui.widget(input).text, "start");
    ui.type_text(input, "typed");
    assert_eq!(ui.widget(input).text, "typed");
    ui.click("reset");
    assert_eq!(
        ui.widget(input).text,
        "reset",
        "the model reset reaches the field"
    );
}

/// Dropping a running script with a window open ends that window as an
/// explicit close does: its scope is disposed (an effect owned by it runs
/// its cleanup) and its `onCleanup`s run.
#[test]
fn dropping_a_running_script_runs_the_open_windows_cleanups() {
    let dir = scratch("drop-cleanups");
    fs::write(
        dir.join("drop.ts"),
        r#"
import { effect, onCleanup, Column, Text, run } from 'aluminium';

let effectDisposed = false;
run({ title: 'Drop', width: 320, height: 200 }, () => {
  effect(() => {
    onCleanup(() => {
      effectDisposed = true;
    });
  });
  // A scope disposes what it owns before running its own cleanups.
  onCleanup(() => {
    throw new Error(`window cleanup ran; effect disposed: ${effectDisposed}`);
  });
  return Column(Text('open'));
});
"#,
    )
    .expect("write drop.ts");
    let script = aluminium_js::load_app(&dir.join("drop.ts")).expect("load_app");
    let errors = script.errors.clone();
    let ui = script.app.headless();
    assert!(ui.has_text("open"));
    assert!(errors.is_empty(), "{:?}", errors.messages());
    drop(ui);
    let messages = errors.messages();
    assert!(
        messages
            .iter()
            .any(|m| m.contains("window cleanup ran; effect disposed: true")),
        "the window's scope was disposed and its onCleanup ran on drop: {messages:?}"
    );
}

/// Filling the window does not change the app's view: one used as a root
/// and again as a nested child lays out there as a fresh one, at its
/// content height, instead of growing to fill its parent.
#[test]
fn a_view_used_as_a_root_and_as_a_child_fills_only_as_the_root() {
    let dir = scratch("root-fill-shared");
    fs::write(
        dir.join("shared.ts"),
        r#"
import { Column, Text, Dyn, run } from 'aluminium';

const shared = Column(Text('shared')).justify('center');
const sharedDyn = Dyn(() => Column(Text('dyn shared')).justify('center'));
run({ title: 'Root', width: 320, height: 200 }, () => shared);
run({ title: 'Nested', width: 320, height: 200 }, () =>
  Column(shared, Text('after'), sharedDyn, Text('last')),
);
run({ title: 'Dyn root', width: 320, height: 200 }, () => sharedDyn);
"#,
    )
    .expect("write shared.ts");
    let app = build_app(&dir.join("shared.ts")).expect("build_app");
    let ui = app.headless();
    let labels = |text: &str| -> Vec<(WindowId, f64, f64)> {
        let mut found: Vec<_> = ui
            .widgets
            .iter()
            .filter(|(_, w)| w.text == text)
            .map(|(id, _)| {
                let f = ui.absolute_frame(*id);
                (ui.window_of(*id), f.y as f64, f.height as f64)
            })
            .collect();
        found.sort_by_key(|f| f.0);
        found
    };
    // The root copy fills its window: centred.
    let shared = labels("shared");
    assert_eq!(shared.len(), 2, "{shared:?}");
    let (_, root_y, h) = shared[0];
    assert!((root_y - (200.0 - h) / 2.0).abs() < 1.0, "root: {shared:?}");
    // The nested use keeps its content height, so the next label follows it.
    let (_, nested_y, _) = shared[1];
    assert!(nested_y.abs() < 1.0, "nested: {shared:?}");
    let (_, after_y, _) = labels("after")[0];
    assert!(
        after_y < 2.0 * h + 1.0,
        "'after' follows the nested view at y = {after_y}"
    );
    let dyn_shared = labels("dyn shared");
    let (_, last_y, _) = labels("last")[0];
    assert!(
        last_y < 4.0 * h + 1.0,
        "the nested Dyn keeps its content height: 'last' at y = {last_y}, {dyn_shared:?}"
    );
}

/// An app dropped before it ran releases its root builders, and whatever
/// they captured, as the runtime's `stop` clears what `run()` declared.
#[test]
fn an_app_dropped_unrun_releases_its_root_builders() {
    let dir = scratch("unrun-release");
    fs::write(
        dir.join("unrun.ts"),
        r#"
import { Column, run } from 'aluminium';

{
  const captured = { big: new Array(1000).fill(0) };
  (globalThis as any).__probe = new WeakRef(captured);
  run({ title: 'Unrun' }, () => {
    void captured;
    return Column();
  });
}
"#,
    )
    .expect("write unrun.ts");
    let script = aluminium_js::load_app(&dir.join("unrun.ts")).expect("load_app");
    let aluminium_js::ScriptApp { app, runtime, .. } = script;
    let alive = "String(globalThis.__probe.deref() !== undefined)";
    assert_eq!(
        runtime.collect_and_eval(alive).as_deref(),
        Ok("true"),
        "the declared root holds what it captured"
    );
    drop(app);
    assert_eq!(
        runtime.collect_and_eval(alive).as_deref(),
        Ok("false"),
        "dropping the unrun app released its root builder"
    );
}

/// `align('baseline')` reaches the core: in a Row, a small label moves
/// down so its first line meets a larger one's.
#[test]
fn a_row_aligns_its_labels_on_their_baselines() {
    let dir = scratch("baseline");
    fs::write(
        dir.join("baseline.ts"),
        r#"
import { Row, Text, run } from 'aluminium';

run({ title: 'Baseline', width: 320, height: 200 }, () =>
  Row(Text('small').fontSize(10), Text('large').fontSize(28)).align('baseline'),
);
"#,
    )
    .expect("write baseline.ts");
    let script = aluminium_js::load_app(&dir.join("baseline.ts")).expect("load_app");
    let errors = script.errors.clone();
    let ui = script.app.headless();
    assert!(errors.is_empty(), "{:?}", errors.messages());
    let (small_y, _) = label_y(&ui, "small");
    let (large_y, _) = label_y(&ui, "large");
    assert!(
        small_y > large_y + 1.0,
        "the small label moves down to the large one's baseline: small at {small_y}, large at {large_y}"
    );
}

/// `registerFont` from TypeScript: a relative path is found beside the
/// entry module, a registration made from a handler re-lays out the text
/// already using the family, and a file that cannot be read is reported
/// without dropping the ops queued around it.
#[test]
fn register_font_finds_files_beside_the_module_and_reports_bad_ones() {
    let dir = scratch("fonts");
    use aluminium_core::fonts::fixture;
    let fonts = fixture::path(&fixture::file("Regular"));
    fs::create_dir_all(dir.join("assets")).expect("assets dir");
    fs::copy(&fonts, dir.join("assets/Typable.ttf")).expect("copy the font");
    fs::write(
        dir.join("app.ts"),
        r#"
import { Column, Row, Text, Button, registerFont, run } from 'aluminium';

registerFont('Missing Sans', './assets/nowhere.ttf');

run({ title: 'Fonts', width: 400, height: 200 }, () => {
  return Column(
    Row(Text('WWWW MMMM iiii llll').fontFamily('E2E Typable')),
    Button('Register').onClick(() => registerFont('E2E Typable', './assets/Typable.ttf')),
    Text('after the bad font'),
  );
});
"#,
    )
    .expect("write app.ts");
    let script = aluminium_js::load_app(&dir.join("app.ts")).expect("load_app");
    let aluminium_js::ScriptApp { app, errors, .. } = script;
    let mut ui = app.headless();
    let messages = errors.messages();
    assert!(
        messages.iter().any(|m| m.contains("registerFont()")
            && m.contains("Missing Sans")
            && m.contains("nowhere.ttf")),
        "{messages:?}"
    );
    assert!(ui.has_text("after the bad font"), "{:?}", ui.texts());
    let label = ui
        .widgets
        .iter()
        .find(|(_, w)| w.text.starts_with("WWWW"))
        .map(|(id, _)| *id)
        .expect("the label");
    let before = ui.widgets[&label].frame.width;
    ui.click("Register");
    let after = ui.widgets[&label].frame.width;
    assert!(
        (after - before).abs() > 2.0,
        "the label stayed {before} wide after the registration ({after})"
    );
}

/// What a root builder does to its window is done once the window is there,
/// in the order it was asked for.
#[test]
fn a_root_builder_sets_the_title_of_its_own_window() {
    let dir = scratch("title-while-building");
    fs::write(
        dir.join("main.ts"),
        r#"
import { effect, signal, run, useWindow, Button } from 'aluminium';

run({ title: 'First' }, () => {
  const window = useWindow();
  const n = signal(0);
  window.setTitle('Second');
  effect(() => window.setTitle(`Number ${n.get()}`));
  return Button('More').onClick(() => n.update((n) => n + 1));
});
"#,
    )
    .expect("write main.ts");
    let script = aluminium_js::load_app(&dir.join("main.ts")).expect("load");
    let errors = script.errors.clone();
    let mut ui = script.app.headless();
    assert_eq!(ui.windows[&WindowId(1)].title, "Number 0");
    ui.click("More");
    assert_eq!(ui.windows[&WindowId(1)].title, "Number 1");
    assert!(errors.is_empty(), "{:?}", errors.messages());
}
