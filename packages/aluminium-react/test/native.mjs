// An app in a real window, on AppKit, GTK or Win32: a text is typed in it and a
// button pressed, through the backend's test driver. First the example of the
// signals API, then its React twin: what fails in both is no fault of React.
// Then a React list, whose rows change while the views in them are used, and a text
// area whose text the app answers, beside an image and a shape, and a cell grid
// that a program writes in through its ref. Then each example runs once as
// `alu-node run` runs it, in the backend's own loop.
//
//   cargo build -p aluminium-node --features native-driver --target-dir <dir>
//   npm run build:examples
//   ALUMINIUM_NATIVE_DRIVER=<its library> node test/native.mjs
//
// It opens windows, so it needs a display. ALUMINIUM_NODE_ADDON, or the staged
// package, is the library of the second part.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { setImmediate as turn } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { hasTestDriver } from '../../scripts/stage.mjs';

const DEADLINE = 60_000;
const examples = {
  'signals example': fileURLToPath(new URL('../../../examples/temperature.ts', import.meta.url)),
  'React example': fileURLToPath(new URL('../dist/temperature.js', import.meta.url)),
};
const cli = fileURLToPath(new URL('../../aluminium-node/bin/alu-node.js', import.meta.url));

const built = process.env.ALUMINIUM_NATIVE_DRIVER;
assert.ok(built, 'ALUMINIUM_NATIVE_DRIVER names the library with the test driver');
assert.ok(hasTestDriver(readFileSync(built)), 'stage.mjs knows a library with the test driver');
// The run has the library of the package; the driven app has this one.
const { ALUMINIUM_NATIVE_DRIVER, ALUMINIUM_HEADLESS, ...plain } = process.env;
delete process.env.ALUMINIUM_HEADLESS;
const folder = mkdtempSync(join(tmpdir(), 'aluminium-native-'));
// Node loads only what ends in `.node`.
const addon = join(folder, 'driver.node');
copyFileSync(resolve(built), addon);
process.env.ALUMINIUM_NODE_ADDON = addon;
const { openEntry } = await import('../../aluminium-node/host.js');
const { default: native } = await import('../../aluminium-node/main-native.js');
const { loadNative } = await import('../../aluminium-node/native.js');
const lib = loadNative();
const inWindow = {
  ...native,
  capabilities: () => native.capabilities(false),
  drive(app) {
    const driver = lib.__driveNative(app);
    return { command: (json) => lib.__nativeCommand(driver, json), free: () => lib.__freeNativeDriver(driver) };
  },
};

/** Run the native loop, and let the worker's answers in, until `check` gives something. */
async function wait(s, what, check) {
  const end = Date.now() + DEADLINE;
  for (;;) {
    const seen = s.command({ cmd: 'dump' });
    const found = check(seen);
    if (found) return found;
    assert.ok(Date.now() < end, `waited too long: ${what}\n${JSON.stringify(seen, null, 1)}`);
    s.command({ cmd: 'flush' });
    await turn();
  }
}

async function drive(entry) {
  const s = await openEntry(inWindow, entry);
  try {
    const until = (what, check) => wait(s, what, check);
    const fields = ({ widgets }) => widgets.filter((w) => w.kind === 'TextInput');
    const show = (celsius, fahrenheit) =>
      until(`the fields show ${celsius} and ${fahrenheit}`, (seen) => {
        const texts = fields(seen).map((w) => w.text);
        return texts.length === 2 && texts[0] === celsius && texts[1] === fahrenheit;
      });
    /** The window's pixels, once they are others than `before`. */
    const drawn = (window, before) =>
      until('the window is drawn', () => {
        const now = s.command({ cmd: 'pixels', window });
        // One colour, or two, is a window with nothing in it.
        return now && now.colours > 8 && now.hash !== before && now;
      });

    const { id: window } = await until('the window opens', ({ windows }) => windows.find((w) => w.open && w.title === 'Temperature'));
    await show('', '');
    const empty = await drawn(window);

    const { widgets } = s.command({ cmd: 'dump' });
    s.command({ cmd: 'type', id: fields({ widgets })[0].id, text: '100' });
    await show('100', '212');
    const typed = await drawn(window, empty.hash);

    // The platform's own, or (on Windows) a drawn one: a label on a surface.
    const button = widgets.find((w) => w.text === '0 °C');
    assert.ok(button, `no button in ${JSON.stringify(widgets, null, 1)}`);
    s.command({ cmd: 'click', id: button.surface ?? button.id });
    await show('0', '32');
    await drawn(window, typed.hash);

    s.command({ cmd: 'close', window });
    await until('the window closes', ({ windows }) => windows.length === 0);
    assert.equal(s.errors, 0, 'errors of the app');
  } finally {
    await s.close();
  }
}

/** The component in a row goes on when the row's text changes and it is made anew,
 *  and when the list is hidden and shown. */
async function rows(entry) {
  const s = await openEntry(inWindow, entry);
  try {
    const button = (label) => wait(s, `a button says "${label}"`, ({ widgets }) => widgets.find((w) => w.text === label));
    const { id: window } = await wait(s, 'the window opens', ({ windows }) => windows.find((w) => w.open && w.title === 'Rows'));
    // What the driver would ignore is an error, and at once.
    await button('b 0 0');
    const table = s.command({ cmd: 'dump' }).widgets.find((w) => w.kind === 'Table');
    assert.throws(() => s.command({ cmd: 'click', id: table.id }), { message: new RegExp(`${table.id}.*Table`) });
    for (const n of [0, 1, 2]) {
      const one = await button(`b ${n} ${n}`);
      s.command({ cmd: 'click', id: one.surface ?? one.id });
    }
    await button('b 3 3');
    for (const id of ['a', 'c']) await button(`${id} 0 0`);
    for (const label of ['hide', 'show', 'hide', 'show']) {
      const one = await button(label);
      s.command({ cmd: 'click', id: one.surface ?? one.id });
      await button(label === 'hide' ? 'show' : 'hide');
      // Long enough for the window to be laid out, and for the core's answer.
      const end = Date.now() + 100;
      await wait(s, 'some frames', () => Date.now() > end);
    }
    await button('b 3 3');
    s.command({ cmd: 'close', window });
    await wait(s, 'the window closes', ({ windows }) => windows.length === 0);
    assert.equal(s.errors, 0, 'errors of the app');
  } finally {
    await s.close();
  }
}

/** A text area shows what the app makes of an edit, and stays the same control; so does what is in a box that is clicked. */
async function views(entry) {
  const s = await openEntry(inWindow, entry);
  try {
    const area = (text) => wait(s, `the text area shows "${text}"`, ({ widgets }) => widgets.find((w) => w.kind === 'TextArea' && w.text === text));
    const { id: window } = await wait(s, 'the window opens', ({ windows }) => windows.find((w) => w.open && w.title === 'Views'));
    const { id } = await area('first');
    for (const [typed, answer] of [['one', 'ONE'], ['two words', 'TWO WORDS']]) {
      s.command({ cmd: 'type', id, text: typed });
      assert.equal((await area(answer)).id, id);
    }
    const words = (text) => wait(s, `a box says "${text}"`, ({ widgets }) => widgets.find((w) => w.text === text));
    const label = await words('clicked 0');
    const boxes = s.command({ cmd: 'dump' }).widgets.filter((w) => w.kind === 'Surface');
    for (const n of [1, 2, 3]) {
      s.command({ cmd: 'click', id: boxes[0].id });
      assert.equal((await words(`clicked ${n}`)).id, label.id, 'its text is the same control');
    }
    s.command({ cmd: 'close', window });
    await wait(s, 'the window closes', ({ windows }) => windows.length === 0);
    assert.equal(s.errors, 0, 'errors of the app');
  } finally {
    await s.close();
  }
}

/** A cell grid shows what is written through its ref, hears each key, and says its
 *  size: at first, and when it changes. */
async function grid(entry) {
  const s = await openEntry(inWindow, entry);
  try {
    const { id: window } = await wait(s, 'the window opens', ({ windows }) => windows.find((w) => w.open && w.title === 'Grid'));
    const { id } = await wait(s, 'there is a grid', ({ widgets }) => widgets.find((w) => w.kind === 'CellGrid'));
    /** The app writes the size that `onResize` gave it, so the first row says what it heard. */
    const shows = async (what, check) => {
      let cells;
      const all = () => {
        cells = s.command({ cmd: 'cells', id });
        return cells.rows[0] === `size ${cells.size.join(' by ')}` && check(cells.rows, cells.size) && cells.size;
      };
      try {
        return await wait(s, what, all);
      } catch (e) {
        throw new Error(`${e.message}\n${JSON.stringify(cells)}`, { cause: e });
      }
    };
    const [columns, lines] = await shows('the grid has its size, and a prompt', (rows) => rows[1] === '$');
    s.command({ cmd: 'typeKeys', id, text: 'ls' });
    await shows('the grid shows the two keys', (rows) => rows[1] === '$ ls' && rows[2] === 'text:l text:s');
    const { widgets } = s.command({ cmd: 'dump' });
    const smaller = widgets.find((w) => w.text === 'smaller');
    s.command({ cmd: 'click', id: smaller.surface ?? smaller.id });
    await shows('the grid is smaller, and written again', (rows, now) => now[0] < columns && now[1] < lines && rows[1] === '$ ls');
    // The same control all the time.
    assert.equal(s.command({ cmd: 'dump' }).widgets.find((w) => w.kind === 'CellGrid').id, id);
    s.command({ cmd: 'close', window });
    await wait(s, 'the window closes', ({ windows }) => windows.length === 0);
    assert.equal(s.errors, 0, 'errors of the app');
  } finally {
    await s.close();
  }
}

/** As a user starts it, in the library of the package. */
function start(entry) {
  const env = { ...plain, ALUMINIUM_SMOKE_MS: '1500' };
  const { status, signal, stdout, stderr } = spawnSync(process.execPath, [cli, 'run', entry], { env, encoding: 'utf8', timeout: DEADLINE });
  assert.equal(status, 0, `exit ${status} ${signal ?? ''}\n${stdout}\n${stderr}`);
  assert.match(stderr, /ALUMINIUM_SMOKE_ELAPSED_MS=\d+/, 'its loop ran');
}

let failed = 0;
let ran = 0;
const list = { 'React list': new URL('./apps/native-rows.mjs', import.meta.url), 'React table': new URL('./apps/native-rows.mjs?table', import.meta.url) };
const cells = { 'React cell grid': new URL('./apps/native-cells.mjs', import.meta.url) };
const area = { 'React text area': new URL('./apps/native-views.mjs', import.meta.url) };
for (const [how, run, entries] of [['is typed in and pressed', drive, examples], ['keeps what is in its rows', rows, list], ['is typed in and answered', views, area], ['is written, typed in and resized', grid, cells], ['runs until it is told to quit', start, examples]]) {
  for (const [api, entry] of Object.entries(entries)) {
    ran++;
    const began = performance.now();
    try {
      await run(entry);
      console.log(`ok   ${process.platform}: the ${api} in a window ${how} (${Math.round(performance.now() - began)} ms)`);
    } catch (e) {
      failed++;
      console.log(`FAIL ${process.platform}: the ${api} in a window ${how}\n${e.stack ?? e}`);
    }
  }
}
try {
  rmSync(folder, { recursive: true, force: true });
} catch {
  // Windows keeps a library that is loaded.
}
console.log(`${ran - failed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
