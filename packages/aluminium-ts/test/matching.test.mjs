// The matching of a rebuilt list looks at a number of children that goes up
// with the length of the lists, however they changed. Counted, not timed.
// Run like reactive.test.mjs. The core's own is in
// crates/aluminium-core/src/runtime/matching.rs.

import assert from 'node:assert/strict';
import { test, run } from './harness.mjs';

// The package looks for its host when it loads. Nothing here is shown.
globalThis[Symbol.for('aluminium.host')] = { attach() {} };
const { __internals } = await import('../index.js');

let steps = 0;

/** `list`, each read of one of its items counted. */
const counted = (list) =>
  new Proxy(list, {
    get(target, name) {
      if (typeof name === 'string' && /^\d+$/.test(name)) steps++;
      return target[name];
    },
  });

/** Those that move or look at every item: each counts as that many steps. */
const WHOLE = ['shift', 'unshift', 'splice', 'indexOf', 'includes', 'find', 'findIndex', 'filter', 'slice', 'concat'];

function countSteps(call) {
  const originals = WHOLE.map((name) => [name, Array.prototype[name]]);
  for (const [name, original] of originals) {
    Array.prototype[name] = function (...args) {
      steps += this.length;
      return original.apply(this, args);
    };
  }
  steps = 0;
  try {
    return [call(), steps];
  } finally {
    for (const [name, original] of originals) Array.prototype[name] = original;
  }
}

/** A child by its key and its name. */
const child = (key, name) => ({ view: { kind: 'textInput' }, key, name });
const each = (n, make) => Array.from({ length: n }, (_, i) => make(i));

function match(old, next) {
  const views = next.map((c) => c.view);
  const [keys, names] = [next.map((c) => c.key), next.map((c) => c.name)];
  return countSteps(() => __internals.claims(counted(old), counted(views), counted(keys), counted(names)));
}

const plain = (n) => each(n, () => child());
const cases = {
  'the same rows': (n) => [plain(n), plain(n)],
  'one row more': (n) => [plain(n), plain(n + 1)],
  labels: (n) => [each(n, (i) => child(undefined, `row ${i}`)), each(n + 1, (i) => child(undefined, `row ${i}`))],
  'other labels': (n) => [each(n, (i) => child(undefined, `row ${i}`)), plain(n)],
  'one key on all': (n) => [each(n, () => child('same')), each(n, () => child('same'))],
  'keys the other way round': (n) => [each(n, (i) => child(i)), each(n, (i) => child(n - 1 - i))],
  'a run between keys that moved': (n) => [
    [child('a'), child('b'), ...plain(n), child('c')],
    [child('a'), ...plain(n), child('c'), child('b')],
  ],
  'a run before the key after it': (n) => [
    [child('a'), ...plain(n), child('c'), child('b')],
    [child('a'), child('b'), ...plain(n), child('c')],
  ],
};

const FEW = 1000;
for (const [what, lists] of Object.entries(cases)) {
  test(`matching ${what} goes up with the length of the list`, () => {
    const [few, many] = [FEW, 4 * FEW].map((n) => {
      const [old, next] = lists(n);
      const [from, count] = match(old, next);
      const found = from.filter((o) => o >= 0);
      assert.equal(new Set(found).size, found.length, 'each is taken once');
      if (what !== 'other labels') assert.ok(found.length >= n, `${found.length} of ${n} found`);
      return count;
    });
    assert.ok(many <= 5 * few, `${few} steps for ${FEW}, ${many} for ${4 * FEW}`);
  });
}

await run();
