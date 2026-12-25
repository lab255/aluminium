// The TypeScript examples' sessions (the seven small apps and the
// gallery), written once for every worker-model
// host: each opens an example on the headless backend, plays what a user
// would do and checks what they would see. They mirror the QuickJS suite
// (crates/aluminium-js/tests/examples.rs) step for step, so the examples
// pass on QuickJS, Node and Bun from the one `aluminium` package.
//
// A host's test (packages/aluminium-{node,bun}/test/examples.test.mjs)
// calls `runExampleSuite(open, name)` with its `open(entry)`.
//
// When an `alu` binary is at hand (ALU_BIN, or target/debug/alu), each
// example's first frame is also compared with QuickJS's, widget for
// widget (`alu run --headless --dump`). ALUMINIUM_REQUIRE_ALU=1 makes a
// missing binary a failure (CI).

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';

const root = fileURLToPath(new URL('../../../', import.meta.url));
const examples = join(root, 'examples');

/** Read-only helpers over a driver dump, named after HeadlessUi's. */
class View {
  constructor(dump) {
    this.windows = dump.windows;
    this.widgets = dump.widgets;
  }
  texts() {
    return this.widgets.map((w) => w.text).filter((t) => t !== '');
  }
  has(text) {
    return this.widgets.some((w) => w.text === text);
  }
  find(text) {
    return this.widgets.find((w) => w.text === text);
  }
  all(kind) {
    return this.widgets.filter((w) => w.kind === kind);
  }
  byId(id) {
    return this.widgets.find((w) => w.id === id);
  }
  /** The widget with this accessible name. */
  labelled(label) {
    const w = this.widgets.find((x) => x.a11yLabel === label);
    assert.ok(w, `nothing is named ${JSON.stringify(label)}`);
    return w;
  }
  input(placeholder) {
    const w = this.all('TextInput').find((x) => x.placeholder === placeholder);
    assert.ok(w, `no input with placeholder ${JSON.stringify(placeholder)}`);
    return w;
  }
}

/** A session's driver, with a fresh view after every action. */
function wrap(session) {
  return {
    view: () => new View(session.command({ cmd: 'dump' })),
    act: (c) => session.act(c),
    click: (label) => session.act({ cmd: 'click', label }),
    clickId: (id) => session.act({ cmd: 'clickId', id }),
    type: (id, text) => session.act({ cmd: 'type', id, text }),
    submit: (id) => session.act({ cmd: 'submit', id }),
    toggle: (label) => session.act({ cmd: 'toggle', label }),
    slide: (id, value) => session.act({ cmd: 'slide', id, value }),
    resize: (window, width, height) => session.act({ cmd: 'resize', window, width, height }),
  };
}

export const SESSIONS = {
  async 'counter.ts'(ui) {
    const count = () => ui.view().labelled('Count').text;
    assert.equal(count(), '0');
    const reset = ui.view().find('Reset');
    assert.equal(reset.enabled, false);
    await ui.click('+1');
    await ui.click('+1');
    await ui.click('−1');
    assert.equal(count(), '1');
    assert.equal(ui.view().byId(reset.id).enabled, true);
    await ui.click('Reset');
    assert.equal(count(), '0');
    assert.equal(ui.view().byId(reset.id).enabled, false);
  },

  async 'calc.ts'(ui) {
    for (const key of ['7', '×', '6', '=']) await ui.click(key);
    assert.ok(ui.view().has('42'), ui.view().texts());
    // `=` repeats the last operation.
    await ui.click('=');
    assert.ok(ui.view().has('252'), ui.view().texts());
    for (const key of ['C', '1', '÷', '0', '=']) await ui.click(key);
    assert.ok(ui.view().has('Error'), ui.view().texts());
  },

  async 'temperature.ts'(ui) {
    const [celsius, fahrenheit] = ui.view().all('TextInput').map((w) => w.id);
    await ui.type(celsius, '100');
    assert.equal(ui.view().byId(fahrenheit).text, '212');
    await ui.type(fahrenheit, 'abc');
    let v = ui.view();
    const error = 'Not a number. Celsius keeps its last value.';
    assert.ok(v.has(error), v.texts());
    assert.equal(v.byId(celsius).text, '100', 'keeps its last value');
    await ui.click('−40°');
    v = ui.view();
    assert.equal(v.byId(celsius).text, '-40');
    assert.equal(v.byId(fahrenheit).text, '-40');
    assert.ok(!v.has(error), v.texts());
  },

  async 'colors.ts'(ui) {
    const preset = () => ui.view().labelled('Preset');
    assert.ok(ui.view().has('#3A7BD5'), ui.view().texts());
    assert.equal(preset().selected, 6, 'Custom');
    await ui.click('Sky');
    let v = ui.view();
    assert.ok(v.has('#87CEEB'), v.texts());
    assert.ok(v.has('rgb(135, 206, 235)'));
    // The swatch surface's background follows the mix.
    assert.deepEqual(v.labelled('Swatch').background.slice(0, 3), [135, 206, 235]);
    await ui.act({ cmd: 'flip', id: v.labelled('Web safe').id });
    assert.ok(ui.view().has('#99CCFF'), ui.view().texts());
    await ui.slide(ui.view().labelled('Red').id, 10);
    assert.ok(ui.view().has('#00CCFF'), ui.view().texts());
    assert.equal(preset().selected, 6, 'a mix of the user’s own');
    // Custom brings the user's mix back after a preset.
    await ui.click('Coral');
    await ui.click('Custom');
    assert.ok(ui.view().has('#00CCFF'), ui.view().texts());
  },

  async 'crud.ts'(ui) {
    const filter = ui.view().input('Surname prefix').id;
    await ui.type(filter, 'must');
    const rows = ui
      .view()
      .all('Button')
      .map((w) => w.text)
      .filter((t) => t.includes(', '));
    assert.deepEqual(rows, ['   Mustermann, Max', '   Mustermann, Erika']);
    await ui.click('   Mustermann, Erika');
    let v = ui.view();
    assert.ok(v.has('▸ Mustermann, Erika'), v.texts());
    assert.equal(v.input('Name').text, 'Erika');
    // The layout switches at the compact breakpoint; the state survives.
    await ui.resize(1, 400, 500);
    v = ui.view();
    assert.ok(v.has('▸ Mustermann, Erika'), v.texts());
    assert.equal(v.input('Name').text, 'Erika');
    await ui.click('Delete');
    assert.ok(!ui.view().texts().some((t) => t.includes('Erika')), ui.view().texts());
    await ui.type(filter, 'zz');
    assert.ok(ui.view().has('No contacts match the filter.'));
  },

  async 'tictactoe.ts'(ui) {
    assert.ok(ui.view().has('X to move'));
    const cells = ui
      .view()
      .all('Button')
      .filter((w) => w.text === '')
      .map((w) => w.id);
    assert.equal(cells.length, 9);
    for (const i of [0, 3, 1, 4, 2]) await ui.clickId(cells[i]);
    let v = ui.view();
    assert.ok(v.texts().some((t) => t.startsWith('X wins')), v.texts());
    assert.ok(v.has('X 1 · O 0 · draws 0'));
    assert.equal(v.byId(cells[8]).enabled, false, 'the round is over');
    await ui.click('New round');
    v = ui.view();
    assert.ok(v.has('O to move'), 'the loser opens the next round');
    assert.equal(v.byId(cells[8]).enabled, true);
  },

  async 'todo.ts'(ui) {
    const draft = ui.view().input('What needs doing?').id;
    for (const title of ['milk', 'eggs', 'bread']) {
      await ui.type(draft, title);
      await ui.submit(draft);
    }
    let v = ui.view();
    assert.equal(v.byId(draft).text, '', 'the binding clears the draft');
    assert.ok(v.has('3 left · 0 done'), v.texts());
    const eggs = v.find('eggs').id;
    await ui.toggle('eggs');
    assert.ok(ui.view().has('2 left · 1 done'));
    await ui.click('Clear completed');
    v = ui.view();
    assert.ok(!v.find('eggs'));
    assert.ok(!v.byId(eggs), 'its row was removed');
    assert.deepEqual(
      v.all('Checkbox').map((w) => w.text),
      ['milk', 'bread'],
    );
    assert.ok(v.has('2 left · 0 done'));
  },

  async 'gallery.ts'(ui) {
    let v = ui.view();
    for (const kind of [
      'Label', 'Button', 'TextInput', 'SecureInput', 'TextArea', 'Checkbox', 'Slider', 'ProgressBar',
      'Select', 'Switch', 'RadioGroup', 'NumberInput', 'Divider', 'Image', 'Surface', 'Scroll',
    ]) {
      assert.ok(v.all(kind).length > 0, `the gallery shows a ${kind}`);
    }
    assert.ok(v.has('760 × 560 pt · Medium'), v.texts());
    await ui.click('Click me');
    assert.ok(ui.view().has('1 clicks'));
    const next = ui.view().find('Continue');
    assert.equal(next.enabled, false);
    await ui.toggle('I have read the fine print');
    assert.equal(ui.view().byId(next.id).enabled, true);
    await ui.act({ cmd: 'select', id: ui.view().all('Select')[0].id, index: 2 });
    assert.ok(ui.view().has('Picked: Cherry'));
    // Below 600 pt the sections stack; the state survives the rebuild.
    await ui.resize(1, 400, 560);
    v = ui.view();
    assert.ok(v.has('400 × 560 pt · Compact'), v.texts());
    assert.ok(v.has('1 clicks') && v.has('Picked: Cherry'));
    // The image strip fits the scroll viewport at every supported width.
    for (const width of [320, 400, 599, 600, 760, 999, 1000, 1400]) {
      await ui.resize(1, width, 560);
      v = ui.view();
      const scroll = v.all('Scroll')[0];
      for (const image of v.all('Image')) {
        const [x, , w] = image.frame;
        assert.ok(
          x >= 0 && x + w <= scroll.frame[2] + 0.5,
          `at ${width} pt, ${image.a11yLabel} spans ${x}…${x + w} in a ${scroll.frame[2]} pt viewport`,
        );
      }
    }
  },
};

/** The `alu` binary to compare first frames with, if any. */
function aluBinary() {
  if (process.env.ALU_BIN) return process.env.ALU_BIN;
  const exe = process.platform === 'win32' ? 'alu.exe' : 'alu';
  const path = join(process.env.CARGO_TARGET_DIR || join(root, 'target'), 'debug', exe);
  return existsSync(path) ? path : null;
}

/** QuickJS's first frame of `file`, through `alu run --headless --dump`. */
function quickjsFirstFrame(alu, file) {
  const run = spawnSync(alu, ['run', '--headless', '--dump', file], { encoding: 'utf8' });
  assert.equal(run.status, 0, `alu run --headless --dump ${file} failed:\n${run.stderr}`);
  return JSON.parse(run.stdout);
}

/**
 * Run every example session through `open(entry)` (a host's test-session
 * opener) and print one line per example. Throws on the first failure;
 * resolves to the number of examples played.
 */
export async function runExampleSuite(open, host) {
  const alu = aluBinary();
  if (!alu && process.env.ALUMINIUM_REQUIRE_ALU) {
    throw new Error('ALUMINIUM_REQUIRE_ALU is set but no alu binary was found (set ALU_BIN)');
  }
  let failures = 0;
  for (const [name, play] of Object.entries(SESSIONS)) {
    const file = join(examples, name);
    const session = await open(file);
    try {
      const first = session.command({ cmd: 'dump' });
      assert.ok(first.windows.length === 1 && first.widgets.length > 0, `${name}: no first frame`);
      if (alu) {
        assert.deepEqual(
          first,
          quickjsFirstFrame(alu, file),
          `${name}: the first frame on ${host} differs from QuickJS's`,
        );
      }
      await play(wrap(session));
      assert.equal(session.errors, 0, `${name}: the app reported errors (see above)`);
      console.log(`ok   ${host} ${name}${alu ? ' (first frame equals QuickJS)' : ''}`);
    } catch (e) {
      failures++;
      console.log(`FAIL ${host} ${name}\n${e.stack || e}`);
    } finally {
      await session.close();
    }
  }
  const total = Object.keys(SESSIONS).length;
  console.log(`${total - failures} passed, ${failures} failed`);
  if (failures) throw new Error(`${failures} example session(s) failed on ${host}`);
  return total;
}
