//! End-to-end tests: a TypeScript app is transpiled, executed on QuickJS,
//! built into an `App`, and driven through the aluminium-core headless
//! backend — clicks, typing, toggles, and resizes flow through the real
//! protocol and JS closures update real widgets.

use aluminium_core::headless::HeadlessUi;
use aluminium_core::{ImageFit, WidgetKind, WindowId};
use aluminium_js::build_app;
use std::fs;
use std::path::PathBuf;

/// A fresh scratch directory for one test's script files.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aluminium-js-e2e-{name}-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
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
    let mut ui = HeadlessUi::new(app);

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
    let mut ui = HeadlessUi::new(app);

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
    let mut ui = HeadlessUi::new(app);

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
    let mut ui = HeadlessUi::new(app);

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
        let mut ui = HeadlessUi::new(app);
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
    let mut ui = HeadlessUi::new(app);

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
    let mut ui = HeadlessUi::new(app);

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
    let mut ui = HeadlessUi::new(app);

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
    let mut ui = HeadlessUi::new(app);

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
