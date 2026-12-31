// What is in the rows of a list or a table, while that is hidden and shown, scrolled and
// changed in any order: once things are quiet, the components with effects are
// those in the cells that the core holds, in every kind of container.
import { assert, open, sound, test, widgets } from './kit.mjs';

const KINDS = ['VStack', 'Fragment', 'Page', 'Form', 'Section', 'Field', 'LabeledContent', 'Surface', 'Inset', 'Grid', 'Group', 'ControlSizeScope', 'ThemeScope', 'SplitView', 'NavigationSplit', 'Tabs', 'Dialog'];

/** Numbers from 0 to 1, the same for the same `seed`. */
function random(seed) {
  let a = Math.imul(seed, 2654435761);
  return () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 2 ** 32;
  };
}

/** The cells on screen: the number of the component in each, by its row (and column). */
function onScreen(s) {
  const all = new Map(widgets(s).map((w) => [w.id, w]));
  const above = (w) => (typeof w.parent === 'string' ? [Number(/table: WidgetId\((\d+)\)/.exec(w.parent)[1])] : Object.entries(w.parent).filter(([k]) => k !== 'window' && k !== 'pane').map(([, id]) => id));
  const hidden = (w) => w !== undefined && (w.hidden || above(w).some((id) => hidden(all.get(id))));
  return new Map([...all.values()].filter((w) => w.text?.startsWith('C|') && !hidden(w)).map((w) => w.text.split('|').slice(1).map(Number)));
}

/** The list's rows that are built, or null while there is no list: in a dialog that opens. */
function table(s) {
  try {
    return s.command({ cmd: 'table' }).rows;
  } catch (e) {
    if (/no table/.test(e.message)) return null;
    throw e;
  }
}
const numbers = (cells) => [...cells.values()].sort((a, b) => a - b);

/** What is wrong now, or null. Of `state`, `kept` are the cells that were on screen
 *  when the list has only been hidden and shown since: with what is beside it there
 *  may be room for fewer rows, or for more. */
async function fault(s, state) {
  const [effects, layoutEffects] = [await s.app('effects'), await s.app('layoutEffects')];
  const byRow = onScreen(s);
  const cells = numbers(byRow);
  if (state.hides || state.beside !== null) return cells.length + layoutEffects.length > 0 ? `hidden, with ${cells.length} cells on screen and ${layoutEffects.length} layout effects` : null;
  const { cells: held } = await s.app('held');
  const built = state.buildRows === 'all' ? state.items : table(s)?.map(({ index }) => state.items[index]);
  if (built === undefined) return 'no list';
  const each = state.table ? 2 : 1;
  const waiting = built.filter((it) => it?.waits).length * each;
  if (held !== built.length * each) return `the core holds ${held} cells for ${built.length} rows`;
  if (String(cells) !== String(layoutEffects)) return `cells ${cells} on screen, layout effects of ${layoutEffects}`;
  if (cells.length !== held - waiting) return `${cells.length} cells on screen, ${held} held, ${waiting} of them wait`;
  // One that was there and waits again keeps its effects, one that never was has none.
  if (effects.length > held || effects.length < cells.length) return `effects of ${effects.length} components, ${held} cells held, ${waiting} of them wait`;
  for (const [row, me] of state.kept ?? []) if (byRow.has(row) && byRow.get(row) !== me) return `row ${row} has another component after the list was only hidden`;
  return null;
}
/** Let what is under way end. React waits up to 300 ms before it shows what has its data. */
async function quiet(s, state, trail) {
  const end = Date.now() + 1500;
  for (;;) {
    for (let i = 0; i < 2; i++) {
      await s.app('effects');
      await s.act({ cmd: 'timers', ms: 1 });
    }
    const wrong = await fault(s, state);
    if (wrong === null) return;
    if (Date.now() > end) assert.fail(`${wrong}\nafter ${trail.join(', ')}`);
    await new Promise((r) => setTimeout(r, 10));
  }
}

const SHOWS = new Set(['hide', 'show', 'wait', 'answer', 'sibling']);
async function play(around, seed, steps, isTable = false) {
  const r = random(seed);
  const int = (n) => Math.floor(r() * n);
  const buildRows = seed % 4 === 3 ? 'all' : 'visible';
  const items = Array.from({ length: seed % 2 === 0 ? 60 : 5 }, (_, i) => ({ id: i + 1 }));
  const s = await open(`hidden.mjs?props=${encodeURIComponent(JSON.stringify({ around, items, buildRows, table: isTable }))}`);
  const state = { items, buildRows, table: isTable, hides: false, beside: null, kept: null };
  let [keys, sibling, turned] = [0, false, false];
  const rows = (now) => s.app('set', { items: (state.items = now) });
  const STEPS = {
    hide: () => s.app('set', { hides: (state.hides = true) }),
    show: () => s.app('set', { hides: (state.hides = false) }),
    wait: () => state.beside === null && s.app('set', { beside: (state.beside = `k${++keys}`) }),
    async answer() {
      if (state.beside === null) return;
      await s.app('answer', state.beside);
      state.beside = null;
    },
    // The core makes all the rows in the container anew for it.
    sibling: () => s.app('set', { sibling: (sibling = !sibling) }),
    scroll: () => buildRows !== 'all' && !state.hides && state.beside === null && table(s) !== null && s.act({ cmd: 'scrollRows', top: int(Math.max(1, state.items.length - 5)) }),
    turn: () => rows(state.items.toReversed()),
    remove: () => state.items.length > 1 && rows(state.items.toSpliced(int(state.items.length), 1)),
    add: () => rows(state.items.toSpliced(int(state.items.length + 1), 0, { id: 100 + ++keys })),
    another: () => rows(state.items.map((it) => ({ ...it }))),
    cell: () => rows(state.items.with(0, { ...state.items[0], waits: `k${++keys}` })),
    async cells() {
      for (const { waits } of state.items) if (waits) await s.app('answer', waits);
      await rows(state.items.map(({ id }) => ({ id })));
    },
  };
  if (isTable) STEPS.columns = () => s.app('set', { turned: (turned = !turned) });
  const names = Object.keys(STEPS);
  const trail = [`${around}, seed ${seed}${isTable ? ', a table' : ''}`];
  await quiet(s, state, trail);
  let shown = onScreen(s);
  // In the end all is shown, whatever came before.
  const program = [...Array.from({ length: steps }, () => names[int(names.length)]), 'show', 'answer', 'cells', 'hide', 'show', 'wait', 'answer'];
  for (const [i, name] of program.entries()) {
    trail.push(name);
    if (!SHOWS.has(name)) shown = null;
    // A dialog that is hidden closes: with the next one the list is another.
    state.kept = around === 'Dialog' ? null : shown;
    await STEPS[name]();
    // Some come before the last has ended.
    if (i < steps && r() < 0.3) continue;
    await quiet(s, state, trail);
    if (!state.hides && state.beside === null) shown = onScreen(s);
  }
  assert.deepEqual(await s.app('effects'), numbers(onScreen(s)), trail.join(', '));
  await sound(s, (await s.app('told')).filter(([, what]) => /cannot be hidden/.test(what)));
  await s.close();
}

for (const [i, around] of KINDS.entries()) {
  test(`components with effects are those in the cells that the core holds: ${around}`, async () => {
    const ends = await Promise.allSettled([...[0, 1, 2, 3].map((n) => play(around, 4 * i + n, 14)), ...[0, 1].map((n) => play(around, 100 + 3 * i + n, 14, true))]);
    for (const { reason } of ends) if (reason) throw reason;
  });
}
