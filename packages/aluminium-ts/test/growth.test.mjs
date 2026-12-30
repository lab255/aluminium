// What a rebuild of a long list does goes up with the list, not with its
// square: over the whole of it, from the scopes that are built to the ops
// that are sent. Counted, not timed: how often each block of the package ran
// (Node tells; Bun does not, and counts the rest), and the length of each
// array that a method of the language goes through. The core's own is in
// crates/aluminium-core/src/runtime/tests/growth.rs.

import assert from 'node:assert/strict';
import { test, run } from './harness.mjs';

let runtime;
let sent = 0;
const reported = [];
globalThis[Symbol.for('aluminium.host')] = {
  attach: (to) => (runtime = to),
  send: (batch) => void (sent += JSON.parse(batch).filter((op) => !op.Batch).length),
  report: (context, error) => reported.push(`${context}: ${error}`),
  teardown() {},
  platform: 'macos',
};
const session = globalThis.Bun ? null : new (await import('node:inspector')).Session();
const ask = (method, params) => {
  let answer;
  session.post(method, params, (error, result) => {
    if (error) throw new Error(method, { cause: error });
    answer = result;
  });
  return answer;
};
if (session !== null) {
  // Before the package is loaded: only what is compiled from then on has its
  // blocks counted.
  session.connect();
  ask('Profiler.enable');
  ask('Profiler.startPreciseCoverage', { callCount: true, detailed: true });
}
const { run: show, signal, ui, List, TextInput, Text } = await import('../index.js');

/** How often the blocks of the package ran since it was last asked. */
function blocks() {
  if (session === null) return 0;
  const { result } = ask('Profiler.takePreciseCoverage');
  const own = result.filter(({ url }) => /aluminium-ts\/[a-z]+\.js$/.test(url));
  assert.ok(own.length > 0, 'the package is counted');
  return own.flatMap(({ functions }) => functions.flatMap(({ ranges }) => ranges)).reduce((sum, { count }) => sum + count, 0);
}

/** Those that go through an array, or move what is in it. */
const WALKS = [
  ...['shift', 'unshift', 'splice', 'indexOf', 'lastIndexOf', 'includes', 'find', 'findIndex', 'filter', 'slice', 'concat'],
  ...['map', 'flatMap', 'forEach', 'some', 'every', 'reduce', 'reverse', 'fill', 'sort', 'join', Symbol.iterator],
];

function countSteps(call) {
  let steps = 0;
  const originals = WALKS.map((name) => [name, Array.prototype[name]]);
  blocks();
  for (const [name, original] of originals) {
    Array.prototype[name] = function (...args) {
      steps += this.length;
      return Reflect.apply(original, this, args);
    };
  }
  try {
    call();
  } finally {
    for (const [name, original] of originals) Array.prototype[name] = original;
  }
  return steps + blocks();
}

const each = (n, make) => Array.from({ length: n }, (_, i) => make(i));
const all = (n) => each(n, (i) => i);
const some = (n) => all(n).filter((i) => i % 3 !== 1);
const others = (n) => all(n).map((i) => n + i);
const backwards = (n) => all(n).reverse();
const changes = {
  'the same': [all, all],
  'keys that go': [all, some],
  'keys that come': [some, all],
  'all others': [all, others],
  backwards: [all, backwards],
};

const field = (key) => ui.TextInput({ key });
const inScopes = (row) => ui.ThemeScope({ theme: 'system', key: 'all of one key' }, row);
const column = (row) => (rows) => ui.VStack({}, () => rows.get().map(row));
const lists = {
  keys: column(field),
  'rows of two': column((key) => ui.VStack({ key }, Text(''), TextInput())),
  scopes: column((key) => inScopes(ui.ControlSizeScope({ controlSize: 'small' }, field(key)))),
  'scopes built late': column((key) => inScopes(ui.ControlSizeScope({ controlSize: 'small', key }, () => field('one')))),
  'one key on all': column(() => field('one')),
  'no keys': column((i) => (i % 2 ? TextInput() : Text(''))),
  'a keyed List': (rows) => List(() => rows.get(), () => TextInput(), (key) => key),
};

const rows = signal([]);
const list = signal(lists.keys);
show({ title: 't' }, () => ui.VStack({}, () => list.get()(rows)));
runtime.loaded();
runtime.start();

const FEW = 1000;
for (const [what, make] of Object.entries(lists)) {
  for (const [change, [before, after]] of Object.entries(changes)) {
    test(`${what}, ${change}: the work goes up with the list`, () => {
      const [few, many] = [FEW, 4 * FEW].map((n) => {
        rows.set([]);
        list.set(make);
        rows.set(before(n));
        const next = after(n);
        return countSteps(() => rows.set(next));
      });
      if (process.env.STEPS) console.log(what, change, few, many, (many / few).toFixed(2));
      assert.ok(few >= FEW / 2, `${few} are not all of them`);
      assert.ok(many <= 5 * few, `${few} steps for ${FEW}, ${many} for ${4 * FEW}`);
    });
  }
}

test('the lists are really shown', () => {
  assert.ok(sent > 0);
  assert.deepEqual(reported, []);
});

await run();
