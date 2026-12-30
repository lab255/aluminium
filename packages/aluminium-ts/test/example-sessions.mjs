// The TypeScript examples' sessions (the seven small apps, Notes,
// the gallery and the primitives), written once for every worker-model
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
export function wrap(session) {
  return {
    view: () => new View(session.command({ cmd: 'dump' })),
    act: (c) => session.act(c),
    /** Press the row that shows `text`, and at once type `typed`, if given, in the field `id`.
     *  The app may be quick, and that field gone: then nothing is typed. */
    pressAndType: async (text, id, typed) => {
      const row = new View(session.command({ cmd: 'dump' })).all('Label').find((w) => w.text === text);
      for (const phase of ['down', 'up']) session.command({ cmd: 'pointer', id: row.id, phase, dx: 0, dy: 0 });
      try {
        if (typed !== undefined) session.command({ cmd: 'type', id, text: typed });
      } catch (e) {
        assert.match(e.message, new RegExp(`no widget #${id}$`));
      }
      await session.act({ cmd: 'flush' });
    },
    /** The accessible name of what has the focus. */
    focused: () => {
      const id = session.command({ cmd: 'focused' });
      return session.command({ cmd: 'dump' }).widgets.find((w) => w.id === id)?.a11yLabel;
    },
    click: (label) => session.act({ cmd: 'click', label }),
    clickId: (id) => session.act({ cmd: 'clickId', id }),
    type: (id, text) => session.act({ cmd: 'type', id, text }),
    submit: (id) => session.act({ cmd: 'submit', id }),
    toggle: (label) => session.act({ cmd: 'toggle', label }),
    /** Press the primary button on what shows `label`, a list's row say. */
    press: async (label) => {
      for (const phase of ['down', 'up']) await session.act({ cmd: 'pointer', label, phase, dx: 0, dy: 0 });
    },
    menu: (...path) => session.act({ cmd: 'menu', path }),
    answer: (title, button) => session.act({ cmd: 'alert', title, button }),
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
    assert.ok(ui.view().has('42'), ui.view().texts().join(' | '));
    // `=` repeats the last operation.
    await ui.click('=');
    assert.ok(ui.view().has('252'), ui.view().texts().join(' | '));
    for (const key of ['C', '1', '÷', '0', '=']) await ui.click(key);
    assert.ok(ui.view().has('Error'), ui.view().texts().join(' | '));
  },

  async 'temperature.ts'(ui) {
    const [celsius, fahrenheit] = ui.view().all('TextInput').map((w) => w.id);
    await ui.type(celsius, '100');
    assert.equal(ui.view().byId(fahrenheit).text, '212');
    await ui.type(fahrenheit, 'abc');
    let v = ui.view();
    const error = 'Not a number. Celsius keeps its last value.';
    assert.ok(v.has(error), v.texts().join(' | '));
    assert.equal(v.byId(celsius).text, '100', 'keeps its last value');
    await ui.click('−40°');
    v = ui.view();
    assert.equal(v.byId(celsius).text, '-40');
    assert.equal(v.byId(fahrenheit).text, '-40');
    assert.ok(!v.has(error), v.texts().join(' | '));
  },

  async 'colors.ts'(ui) {
    const preset = () => ui.view().labelled('Preset');
    assert.ok(ui.view().has('#3A7BD5'), ui.view().texts().join(' | '));
    assert.equal(preset().selected, 6, 'Custom');
    await ui.click('Sky');
    let v = ui.view();
    assert.ok(v.has('#87CEEB'), v.texts().join(' | '));
    assert.ok(v.has('rgb(135, 206, 235)'));
    // The swatch surface's background follows the mix.
    assert.deepEqual(v.labelled('Swatch').background.slice(0, 3), [135, 206, 235]);
    await ui.act({ cmd: 'flip', id: v.labelled('Web safe').id });
    assert.ok(ui.view().has('#99CCFF'), ui.view().texts().join(' | '));
    await ui.slide(ui.view().labelled('Red').id, 10);
    assert.ok(ui.view().has('#00CCFF'), ui.view().texts().join(' | '));
    assert.equal(preset().selected, 6, 'a mix of the user’s own');
    // Custom brings the user's mix back after a preset.
    await ui.click('Coral');
    await ui.click('Custom');
    assert.ok(ui.view().has('#00CCFF'), ui.view().texts().join(' | '));
  },

  async 'crud.ts'(ui) {
    const filter = () => ui.view().labelled('Filter by surname').id;
    const listed = (name) => ui.view().has(name);
    assert.ok(ui.view().has('No Contact Selected'), ui.view().texts().join(' | '));
    await ui.type(filter(), 'must');
    assert.ok(listed('Max Mustermann') && listed('Erika Mustermann') && !listed('John Doe'), ui.view().texts().join(' | '));
    await ui.press('Erika Mustermann');
    assert.equal(ui.view().labelled('First name').text, 'Erika');
    // What is typed for one contact is never in the draft of the next.
    await ui.pressAndType('Max Mustermann', ui.view().labelled('First name').id, 'Erik');
    assert.equal(ui.view().labelled('First name').text, 'Max');
    await ui.press('Erika Mustermann');
    assert.equal(ui.view().labelled('First name').text, 'Erika');
    // The layout switches at the compact breakpoint; the state survives.
    await ui.resize(1, 400, 500);
    assert.equal(ui.view().labelled('First name').text, 'Erika');
    // Delete asks first.
    await ui.menu('Edit', 'Delete Contact…');
    await ui.answer('Delete Erika Mustermann?', 'Cancel');
    assert.ok(listed('Erika Mustermann'));
    await ui.click('Delete…');
    await ui.answer('Delete Erika Mustermann?', 'Delete');
    assert.ok(!listed('Erika Mustermann') && listed('Max Mustermann'), ui.view().texts().join(' | '));
    await ui.type(filter(), 'zz');
    assert.ok(ui.view().has('No Results'), ui.view().texts().join(' | '));
    // A new contact the filter would hide clears it.
    await ui.menu('File', 'New Contact');
    assert.equal(ui.focused(), 'First name');
    await ui.type(ui.view().labelled('First name').id, 'Ada');
    await ui.type(ui.view().labelled('Surname').id, 'Lovelace');
    await ui.click('Create');
    assert.equal(ui.view().byId(filter()).text, '');
    assert.ok(listed('Ada Lovelace'), ui.view().texts().join(' | '));
    // From one contact to a new one: its fields are others, and the first has the focus.
    await ui.press('Max Mustermann');
    await ui.act({ cmd: 'focus', id: ui.view().labelled('Surname').id });
    await ui.menu('File', 'New Contact');
    assert.equal(ui.view().labelled('First name').text, '');
    assert.equal(ui.focused(), 'First name');
  },

  async 'tictactoe.ts'(ui) {
    assert.ok(ui.view().has('X to move'));
    const cell = (i, mark) => ui.view().labelled(`Row ${Math.floor(i / 3) + 1}, column ${(i % 3) + 1}: ${mark}`);
    for (const i of [0, 3, 1, 4]) await ui.clickId(cell(i, 'empty').id);
    // The winning move, from the keyboard.
    await ui.act({ cmd: 'focus', id: cell(2, 'empty').id });
    await ui.act({ cmd: 'key', window: 1, key: 'Space', modifiers: 0 });
    let v = ui.view();
    assert.ok(v.has('X wins') && v.has('Three in the top row.'), v.texts().join(' | '));
    assert.ok(v.has('X 1 · O 0 · Draws 0'), v.texts().join(' | '));
    await ui.clickId(cell(8, 'empty').id);
    assert.ok(ui.view().has('X wins'), 'the round is over');
    await ui.click('Play Again');
    v = ui.view();
    assert.ok(v.has('O to move'), 'the loser opens the next round');
    await ui.clickId(cell(8, 'empty').id);
    assert.ok(ui.view().has('X to move'));
    await ui.menu('Game', 'New Round');
    cell(8, 'empty');
  },

  async 'todo.ts'(ui) {
    assert.ok(ui.view().has('Nothing to Do'), ui.view().texts().join(' | '));
    const draft = ui.view().input('What needs doing?').id;
    for (const title of ['milk', 'eggs', 'bread']) {
      await ui.type(draft, title);
      await ui.submit(draft);
    }
    const listed = () => ['milk', 'eggs', 'bread'].filter((t) => ui.view().has(t));
    assert.equal(ui.view().byId(draft).text, '', 'the binding clears the draft');
    assert.ok(ui.view().has('3 todos left'), ui.view().texts().join(' | '));
    await ui.toggle('eggs done');
    assert.ok(ui.view().has('2 todos left'), ui.view().texts().join(' | '));
    await ui.click('Clear Completed');
    assert.deepEqual(listed(), ['milk', 'bread']);
    assert.ok(ui.view().has('Cleared 1 completed todo'), ui.view().texts().join(' | '));
    await ui.click('Undo');
    assert.deepEqual(listed(), ['milk', 'eggs', 'bread']);
    await ui.press('bread');
    await ui.menu('Edit', 'Delete Todo');
    assert.deepEqual(listed(), ['milk', 'eggs']);
  },

  async 'showcase-notes.ts'(ui) {
    const title = () => ui.view().windows[0].title;
    const selected = () => ui.view().labelled('Title').text;
    const listed = (name) => ui.view().has(name);
    assert.equal(title(), 'Notes — Work', 'the title set while the window is built');
    assert.equal(selected(), 'Design review');
    // A title typed for one note is never the next one's.
    await ui.pressAndType('Release notes', ui.view().labelled('Title').id, 'Late');
    assert.equal(selected(), 'Release notes');
    assert.ok(listed('Design review') && !listed('Late'), ui.view().texts().join(' | '));
    await ui.pressAndType('Design review');
    assert.equal(selected(), 'Design review');
    assert.notEqual(ui.focused(), 'Title', 'the user is in the list');
    // An edit reaches the list.
    await ui.type(ui.view().labelled('Title').id, 'Design notes');
    assert.ok(listed('Design notes') && ui.view().has('Edited just now'), ui.view().texts().join(' | '));
    // Delete asks; Cancel leaves the note. The next one is selected after.
    await ui.menu('Note', 'Delete');
    await ui.answer('Delete “Design notes”?', 'Cancel');
    assert.ok(listed('Design notes'));
    await ui.menu('Note', 'Delete');
    await ui.act({ cmd: 'alertSuppress', title: 'Delete “Design notes”?' });
    await ui.answer('Delete “Design notes”?', 'Delete');
    assert.ok(!listed('Design notes') && ui.view().has('Note moved to Trash'), ui.view().texts().join(' | '));
    assert.equal(selected(), 'Release notes');
    // Who types goes on typing in the note that is there next. React's twin
    // cannot do that yet: it has no text area, and its fields tell of no focus.
    const twin = ui.view().all('TextArea').length === 0;
    await ui.act({ cmd: 'focus', id: ui.view().labelled(twin ? 'New line' : 'Note').id });
    await ui.click('Undo');
    assert.equal(selected(), 'Design notes');
    if (!twin) assert.equal(ui.focused(), 'Note');
    await ui.act({ cmd: 'focus', id: ui.view().labelled('Title').id });
    // Not again: the user said so.
    await ui.menu('Note', 'Delete');
    assert.ok(!listed('Design notes'));
    if (!twin) assert.equal(ui.focused(), 'Title');
    // The dialogs.
    await ui.menu('Note', 'Move to Folder…');
    await ui.click('Move');
    assert.ok(!listed('Release notes') && ui.view().has('3 notes'), ui.view().texts().join(' | '));
    await ui.menu('File', 'New Folder');
    await ui.type(ui.view().labelled('Folder name').id, 'Ideas');
    await ui.click('Create');
    assert.equal(title(), 'Notes — Ideas');
    assert.ok(ui.view().has('No Notes'), ui.view().texts().join(' | '));
    // The search looks in every folder.
    await ui.act({ cmd: 'toolbarSearch', window: 1, prompt: 'Search', text: 'dal' });
    assert.ok(listed('Weeknight dal') && ui.view().has('1 note'), ui.view().texts().join(' | '));
    // The compact stack: a note opens, Back returns to the list.
    await ui.resize(1, 420, 600);
    await ui.press('Weeknight dal');
    assert.equal(selected(), 'Weeknight dal');
    await ui.click('Back');
    assert.ok(!ui.view().widgets.some((w) => w.a11yLabel === 'Title') && listed('Weeknight dal'));
  },

  async 'gallery.ts'(ui) {
    // Every page, and what the View menu shows in place of one.
    for (const [page, shows] of [
      ['Text', 'Type ramp'],
      ['Forms', 'The address is checked as you type.'],
      ['Lists', 'Release notes'],
      ['Dialogs', 'Dialog with a form'],
      ['Navigation', 'The General tab’s content.'],
      ['Feedback', 'Storage is almost full.'],
      ['Layout', 'HStack, baseline alignment'],
      ['Design kit', 'Sorbet'],
      ['Controls', 'Selection and range'],
    ]) {
      await ui.press(page);
      assert.ok(ui.view().has(shows), `${page}: ${ui.view().texts().join(' | ')}`);
    }
    for (const [command, shows] of [
      ['Show Pickers', 'Calendar'],
      ['Show Color Pickers', 'Wells and swatches'],
      ['Show Terminal', 'Terminal'],
      ['Show Form Rows', 'Icons and subtitles'],
      ['Show Tables', 'Go to Row 5,000'],
    ]) {
      await ui.menu('View', command);
      assert.ok(ui.view().has(shows), `${command}: ${ui.view().texts().join(' | ')}`);
    }
    await ui.press('Dialogs');
    await ui.click('Show Destructive Alert');
    await ui.answer('Delete “Report”?', 'Archive');
    assert.ok(ui.view().has('Chose Archive'));
    // The search filters the sidebar; the page stays.
    await ui.act({ cmd: 'toolbarSearch', window: 1, prompt: 'Search', text: 'zzz' });
    assert.ok(ui.view().has('No Results') && ui.view().has('Chose Archive'));
  },

  async 'primitives.ts'(ui) {
    let v = ui.view();
    for (const kind of [
      'Label', 'Button', 'TextInput', 'SecureInput', 'TextArea', 'Checkbox', 'Slider', 'ProgressBar',
      'Select', 'Switch', 'RadioGroup', 'NumberInput', 'Divider', 'Image', 'Surface', 'Scroll',
    ]) {
      assert.ok(v.all(kind).length > 0, `it shows a ${kind}`);
    }
    assert.ok(v.has('760 × 560 pt · Medium'), v.texts().join(' | '));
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
    assert.ok(v.has('400 × 560 pt · Compact'), v.texts().join(' | '));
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
