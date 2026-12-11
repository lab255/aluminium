// Unit tests for the JS reactive runtime (reactive.js). Run under Node with
// `npm test` (or `node test/reactive.test.mjs`) and under Bun with
// `npm run test:bun` (or `bun test/reactive.test.mjs`).

import assert from 'node:assert/strict';
import { test, run } from './harness.mjs';
import {
  signal,
  computed,
  effect,
  batch,
  untrack,
  onCleanup,
  createScope,
  __countOperations,
} from '../reactive.js';

// ---------------------------------------------------------------------------
// Signals

test('a signal holding an object returns the same object on every read', () => {
  const obj = { nested: { n: 1 } };
  const s = signal(obj);
  assert.equal(s.get(), obj);
  assert.equal(s.get(), s.get());
  assert.equal(s.peek(), obj);
  const map = new Map([[1, 'one']]);
  const m = signal(map);
  assert.equal(m.get(), map, 'non-JSON values keep identity too');
});

test('set notifies only on change, by Object.is', () => {
  const s = signal(1);
  let runs = 0;
  effect(() => {
    s.get();
    runs++;
  });
  assert.equal(runs, 1);
  s.set(1);
  assert.equal(runs, 1, 'equal write is ignored');
  s.set(2);
  assert.equal(runs, 2);
  const n = signal(NaN);
  let nanRuns = 0;
  effect(() => {
    n.get();
    nanRuns++;
  });
  n.set(NaN);
  assert.equal(nanRuns, 1, 'NaN equals NaN under Object.is');
});

test('equals: false notifies on every write; a custom equals is honoured', () => {
  const list = [];
  const s = signal(list, { equals: false });
  let runs = 0;
  effect(() => {
    s.get();
    runs++;
  });
  list.push(1);
  s.set(list);
  assert.equal(runs, 2, 'same object re-set still notifies');

  const p = signal({ id: 1 }, { equals: (a, b) => a.id === b.id });
  let pRuns = 0;
  effect(() => {
    p.get();
    pRuns++;
  });
  p.set({ id: 1 });
  assert.equal(pRuns, 1);
  p.set({ id: 2 });
  assert.equal(pRuns, 2);
});

test('update passes the current value and does not track it', () => {
  const s = signal(1);
  const other = signal(0);
  let runs = 0;
  effect(() => {
    other.get();
    runs++;
    s.update((v) => v + 1); // must not subscribe this effect to s
  });
  assert.equal(s.peek(), 2);
  s.set(10);
  assert.equal(runs, 1, 'effect did not subscribe to s via update');
  other.set(1);
  assert.equal(runs, 2);
  assert.equal(s.peek(), 11);
});

test('peek does not subscribe', () => {
  const s = signal(1);
  let runs = 0;
  effect(() => {
    s.peek();
    runs++;
  });
  s.set(2);
  assert.equal(runs, 1);
});

// ---------------------------------------------------------------------------
// Computed

test('computed is lazy and cached', () => {
  const s = signal(2);
  let runs = 0;
  const double = computed(() => {
    runs++;
    return s.get() * 2;
  });
  assert.equal(runs, 0, 'nothing runs before the first read');
  assert.equal(double.get(), 4);
  assert.equal(double.get(), 4);
  assert.equal(runs, 1, 're-reads are cached');
  s.set(3);
  assert.equal(runs, 1, 'still lazy after a dependency changes');
  assert.equal(double.get(), 6);
  assert.equal(runs, 2);
});

test('computed returns the object it computed, with identity', () => {
  const s = signal(1);
  const box = computed(() => ({ v: s.get() }));
  const first = box.get();
  assert.equal(box.get(), first);
  s.set(2);
  assert.notEqual(box.get(), first);
  assert.equal(box.get().v, 2);
});

test('computed equality cutoff stops propagation', () => {
  const n = signal(1);
  const parity = computed(() => n.get() % 2);
  let runs = 0;
  effect(() => {
    parity.get();
    runs++;
  });
  n.set(3);
  assert.equal(runs, 1, 'parity unchanged: dependent did not run');
  n.set(4);
  assert.equal(runs, 2);
});

test('diamond dependencies update glitch-free, once per change', () => {
  const a = signal(1);
  const b = computed(() => a.get() + 1);
  const c = computed(() => a.get() * 10);
  const seen = [];
  effect(() => {
    seen.push([b.get(), c.get()]);
  });
  a.set(2);
  assert.deepEqual(seen, [
    [2, 10],
    [3, 20],
  ]);
});

test('computed receives its previous value', () => {
  const s = signal(1);
  const history = computed((prev) => [...(prev ?? []), s.get()]);
  assert.deepEqual(history.get(), [1]);
  s.set(2);
  assert.deepEqual(history.get(), [1, 2]);
});

test('a throwing computed rethrows on every read until a dependency changes', () => {
  const s = signal(0);
  let runs = 0;
  const inv = computed(() => {
    runs++;
    if (s.get() === 0) throw new Error('zero');
    return 1 / s.get();
  });
  assert.throws(() => inv.get(), /zero/);
  assert.throws(() => inv.get(), /zero/);
  assert.equal(runs, 1, 'the error is cached');
  s.set(2);
  assert.equal(inv.get(), 0.5);
});

test('a computed depending on itself reports a cycle', () => {
  let self;
  self = computed(() => self.get() + 1);
  assert.throws(() => self.get(), /cycle/);
});

test('dynamic dependencies: branches not taken are unsubscribed', () => {
  const useA = signal(true);
  const a = signal('a');
  const b = signal('b');
  let runs = 0;
  const pick = computed(() => {
    runs++;
    return useA.get() ? a.get() : b.get();
  });
  let seen;
  effect(() => {
    seen = pick.get();
  });
  assert.equal(seen, 'a');
  b.set('B');
  assert.equal(runs, 1, 'b is not a dependency yet');
  useA.set(false);
  assert.equal(seen, 'B');
  a.set('A');
  assert.equal(runs, 2, 'a is no longer a dependency');
  b.set('BB');
  assert.equal(seen, 'BB');
});

// ---------------------------------------------------------------------------
// Effects

test('effect runs immediately and on change; the disposer stops it', () => {
  const s = signal(1);
  const seen = [];
  const stop = effect(() => {
    seen.push(s.get());
  });
  s.set(2);
  stop();
  s.set(3);
  assert.deepEqual(seen, [1, 2]);
  stop(); // idempotent
});

test('an effect cleanup runs before each re-run and on disposal', () => {
  const s = signal(1);
  const log = [];
  const stop = effect(() => {
    const v = s.get();
    log.push(`run ${v}`);
    onCleanup(() => log.push(`onCleanup ${v}`));
    return () => log.push(`returned ${v}`);
  });
  s.set(2);
  stop();
  assert.deepEqual(log, [
    'run 1',
    'onCleanup 1',
    'returned 1',
    'run 2',
    'onCleanup 2',
    'returned 2',
  ]);
});

test('effects created inside an effect are disposed before it re-runs', () => {
  const outer = signal(0);
  const inner = signal(0);
  let innerRuns = 0;
  effect(() => {
    outer.get();
    effect(() => {
      inner.get();
      innerRuns++;
    });
  });
  assert.equal(innerRuns, 1);
  outer.set(1); // old inner disposed, a new one created
  assert.equal(innerRuns, 2);
  inner.set(1); // only the live inner effect runs
  assert.equal(innerRuns, 3);
});

test('an effect writing a signal another effect reads settles in one flush', () => {
  const a = signal(1);
  const b = signal(0);
  const seen = [];
  effect(() => b.set(a.get() * 2));
  effect(() => seen.push(b.get()));
  a.set(5);
  assert.deepEqual(seen, [2, 10]);
});

test('an effect that keeps re-triggering itself is stopped with an error', () => {
  const s = signal(0);
  const stop = effect(() => {
    s.get();
  });
  let loops = 0;
  const looping = effect(() => {
    loops++;
    s.get();
    if (loops > 1) s.set(s.peek() + 1);
  });
  assert.throws(() => s.set(1), /did not settle/);
  looping();
  stop();
  // The graph is still usable afterwards.
  const t = signal(1);
  let seen;
  effect(() => {
    seen = t.get();
  });
  t.set(2);
  assert.equal(seen, 2);
});

test('an effect writing a signal it read during the run re-runs once', () => {
  const s = signal(0);
  const seen = [];
  effect(() => {
    const v = s.get();
    seen.push(v);
    if (v < 3) s.set(v + 1);
  });
  assert.deepEqual(seen, [0, 1, 2, 3], 'runs until it stops writing');
  s.set(0);
  assert.deepEqual(seen, [0, 1, 2, 3, 0, 1, 2, 3]);
});

test('one throwing effect does not starve the others; the error surfaces', () => {
  const s = signal(0);
  let other = 0;
  effect(() => {
    if (s.get() === 1) throw new Error('effect failed');
  });
  effect(() => {
    s.get();
    other++;
  });
  assert.throws(() => s.set(1), /effect failed/);
  assert.equal(other, 2, 'the second effect still ran');
  s.set(2);
  assert.equal(other, 3, 'the throwing effect stays subscribed');
});

// ---------------------------------------------------------------------------
// batch and untrack

test('batch defers effects to the end and coalesces writes', () => {
  const a = signal(1);
  const b = signal(1);
  const seen = [];
  effect(() => seen.push(a.get() + b.get()));
  const result = batch(() => {
    a.set(2);
    b.set(3);
    assert.deepEqual(seen, [2], 'nothing ran inside the batch');
    return 'done';
  });
  assert.equal(result, 'done');
  assert.deepEqual(seen, [2, 5]);
});

test('nested batches flush once, at the outermost end', () => {
  const s = signal(0);
  let runs = 0;
  effect(() => {
    s.get();
    runs++;
  });
  batch(() => {
    s.set(1);
    batch(() => s.set(2));
    assert.equal(runs, 1);
    s.set(3);
  });
  assert.equal(runs, 2);
  assert.equal(s.peek(), 3);
});

test('a throwing batch body still flushes and rethrows its own error', () => {
  const s = signal(0);
  let seen;
  effect(() => {
    seen = s.get();
  });
  assert.throws(
    () =>
      batch(() => {
        s.set(7);
        throw new Error('body failed');
      }),
    /body failed/,
  );
  assert.equal(seen, 7);
});

test('untrack reads without subscribing', () => {
  const tracked = signal(1);
  const untracked = signal(1);
  let runs = 0;
  effect(() => {
    tracked.get();
    untrack(() => untracked.get());
    runs++;
  });
  untracked.set(2);
  assert.equal(runs, 1);
  tracked.set(2);
  assert.equal(runs, 2);
  assert.equal(untrack(() => 42), 42);
});

// ---------------------------------------------------------------------------
// Scopes and cleanup

test('disposing a scope disposes its effects and runs its cleanups', () => {
  const s = signal(0);
  const log = [];
  const scope = createScope();
  scope.run(() => {
    effect(() => log.push(`effect ${s.get()}`));
    onCleanup(() => log.push('cleanup'));
  });
  s.set(1);
  scope.dispose();
  s.set(2);
  assert.deepEqual(log, ['effect 0', 'effect 1', 'cleanup']);
  assert.equal(scope.disposed, true);
  assert.throws(() => scope.run(() => {}), /disposed scope/);
  scope.dispose(); // idempotent
});

test('child scopes are disposed with their parent, children first', () => {
  const log = [];
  const parent = createScope();
  parent.run(() => {
    onCleanup(() => log.push('parent'));
    const child = createScope();
    child.run(() => {
      onCleanup(() => log.push('child'));
      const grandchild = createScope();
      grandchild.run(() => onCleanup(() => log.push('grandchild')));
    });
  });
  parent.dispose();
  assert.deepEqual(log, ['grandchild', 'child', 'parent']);
});

test('a disposed child scope is removed from its parent', () => {
  const log = [];
  const parent = createScope();
  const child = parent.run(() => createScope());
  child.run(() => onCleanup(() => log.push('child')));
  child.dispose();
  parent.dispose();
  assert.deepEqual(log, ['child'], 'the child cleanup ran exactly once');
});

test('scope.run does not track reads, and returns the result', () => {
  const s = signal(1);
  let runs = 0;
  effect(() => {
    runs++;
    createScope().run(() => s.get());
  });
  s.set(2);
  assert.equal(runs, 1);
  assert.equal(createScope().run(() => 'value'), 'value');
});

test('scopes created inside an effect belong to the run', () => {
  const s = signal(0);
  const log = [];
  effect(() => {
    const v = s.get();
    createScope().run(() => onCleanup(() => log.push(`scope ${v}`)));
  });
  s.set(1);
  assert.deepEqual(log, ['scope 0']);
});

test('cleanups run untracked and all run even if one throws', () => {
  const s = signal(0);
  const log = [];
  const scope = createScope();
  scope.run(() => {
    onCleanup(() => {
      throw new Error('first cleanup failed');
    });
    onCleanup(() => log.push(`second sees ${s.get()}`));
  });
  assert.throws(() => scope.dispose(), /first cleanup failed/);
  assert.deepEqual(log, ['second sees 0']);
});

test('onCleanup outside any owner is dropped; bad arguments are rejected', () => {
  onCleanup(() => {
    throw new Error('must never run');
  });
  assert.throws(() => onCleanup(42), TypeError);
  assert.throws(() => effect(42), TypeError);
  assert.throws(() => computed(42), TypeError);
});

test('a computed owned by a disposed scope keeps its last value', () => {
  const s = signal(1);
  const scope = createScope();
  const c = scope.run(() => computed(() => s.get() * 2));
  assert.equal(c.get(), 2);
  scope.dispose();
  s.set(5);
  assert.equal(c.get(), 2, 'no longer updates');
});

// ---------------------------------------------------------------------------
// Regressions from review

// A parent effect owns a child that reads data the parent guards. When one
// batch both deletes the data and hides the child, the parent must run
// first and dispose the child, whatever order the writes came in, so the
// child never re-runs against deleted data (`Show`/list reconcilers rely
// on this).
for (const order of ['data first', 'guard first']) {
  test(`owners re-run before their descendants (${order})`, () => {
    const shown = signal(true);
    const row = signal({ label: 'a' });
    const labels = [];
    let childRuns = 0;
    effect(() => {
      if (!shown.get()) return;
      effect(() => {
        childRuns++;
        labels.push(row.get().label); // throws if row is null
      });
    });
    assert.deepEqual(labels, ['a']);
    batch(() => {
      if (order === 'data first') {
        row.set(null);
        shown.set(false);
      } else {
        shown.set(false);
        row.set(null);
      }
    });
    assert.equal(childRuns, 1, 'the doomed child never re-ran');
    // The parent can bring a fresh child back once the data is valid again.
    batch(() => {
      row.set({ label: 'b' });
      shown.set(true);
    });
    assert.deepEqual(labels, ['a', 'b']);
  });
}

test('a grandchild waits for a stale grandparent too', () => {
  const gate = signal(true);
  const data = signal({ v: 1 });
  const seen = [];
  effect(() => {
    if (!gate.get()) return;
    effect(() => {
      effect(() => seen.push(data.get().v));
    });
  });
  batch(() => {
    data.set(null);
    gate.set(false);
  });
  assert.deepEqual(seen, [1]);
});

// The same guarantee when the owner is a lazy computed value and the child
// sits below intermediate scopes or effects: nothing queues the computed,
// so the child must find it through its owner chain.
for (const between of ['a scope', 'a scope and an effect']) {
  for (const order of ['data first', 'guard first']) {
    test(`a stale computed owner re-runs before a child below ${between} (${order})`, () => {
      const shown = signal(true);
      const row = signal({ label: 'a' });
      const labels = [];
      let childRuns = 0;
      const view = computed(() => {
        if (!shown.get()) return null;
        const scope = createScope();
        scope.run(() => {
          const child = () =>
            effect(() => {
              childRuns++;
              labels.push(row.get().label); // throws if row is null
            });
          if (between === 'a scope') child();
          else effect(child);
        });
        return scope;
      });
      assert.ok(view.get());
      batch(() => {
        if (order === 'data first') {
          row.set(null);
          shown.set(false);
        } else {
          shown.set(false);
          row.set(null);
        }
      });
      assert.equal(childRuns, 1, 'the doomed child never re-ran');
      assert.equal(view.peek(), null);
      batch(() => {
        row.set({ label: 'b' });
        shown.set(true);
      });
      assert.ok(view.get());
      assert.deepEqual(labels, ['a', 'b']);
    });
  }
}

test('a computed whose last child was disposed is not cached as a clean owner', () => {
  // Owner walks stop at an owner stamped as heading a clean chain. The
  // stamp must not survive the owner going stale: here it has no children
  // when it does (so the global epoch does not move), then re-runs, makes
  // itself stale again by writing its own dependency, and creates a
  // replacement child. That child must still wait for it.
  const dep = signal(0);
  const data = signal(1);
  const seen = [];
  let scope;
  const view = computed(() => {
    const d = dep.get();
    if (d === 1) dep.set(2);
    scope = createScope();
    scope.run(() => effect(() => seen.push(`${d}:${data.get()}`)));
    return d;
  });
  view.get();
  data.set(2); // walks from the child stamp `view` as clean
  scope.dispose(); // its last child, explicitly
  dep.set(1);
  assert.equal(view.get(), 1, 'rebuilt, and stale again');
  seen.length = 0;
  data.set(3);
  assert.deepEqual(seen, ['2:3'], 'the stale owner re-ran before the old child');
});

test('a self-scheduling shallow effect does not starve a deeper one', () => {
  // `pump` re-queues itself on every run until `stop` is set; only the
  // deeper `watcher` sets it. Strict depth priority ran `pump` until the
  // flush limit; fair queueing lets `watcher` in after one retry.
  const go = signal(false);
  const n = signal(0);
  const stop = signal(false);
  let pumpRuns = 0;
  effect(() => {
    const v = n.get();
    if (go.get() && !stop.peek()) {
      pumpRuns++;
      n.set(v + 1);
    }
  });
  createScope().run(() =>
    createScope().run(() =>
      effect(() => {
        if (n.get() >= 2) stop.set(true);
      }),
    ),
  );
  go.set(true);
  assert.equal(stop.peek(), true);
  assert.ok(pumpRuns <= 4, `pump ran ${pumpRuns} times`);
});

test('an effect whose first run throws is disposed before the error propagates', () => {
  const s = signal(0);
  let runs = 0;
  let cleanups = 0;
  assert.throws(
    () =>
      effect(() => {
        runs++;
        s.get();
        onCleanup(() => cleanups++);
        throw new Error('first run failed');
      }),
    /first run failed/,
  );
  assert.equal(cleanups, 1, 'its cleanup ran');
  s.set(1);
  assert.equal(runs, 1, 'it no longer subscribes to what it read');
});

test('an effect whose first run throws does not dispose its owner or siblings', () => {
  const s = signal(0);
  let siblingRuns = 0;
  const scope = createScope();
  scope.run(() => {
    effect(() => {
      s.get();
      siblingRuns++;
    });
    assert.throws(() =>
      effect(() => {
        throw new Error('x');
      }),
    );
  });
  s.set(1);
  assert.equal(siblingRuns, 2);
  assert.equal(scope.disposed, false);
});

test('a custom equals never sees the uninitialised value', () => {
  const s = signal(1);
  const calls = [];
  const item = computed(() => ({ id: s.get() > 0 ? 1 : 2 }), {
    equals: (a, b) => {
      calls.push([a, b]);
      return a.id === b.id; // would throw on `undefined`
    },
  });
  assert.deepEqual(item.get(), { id: 1 });
  assert.equal(calls.length, 0, 'the first evaluation sets the cache without comparing');
  let runs = 0;
  effect(() => {
    item.get();
    runs++;
  });
  s.set(5); // same id: cut off
  assert.equal(runs, 1);
  assert.equal(calls.length, 1);
  s.set(-1); // new id
  assert.equal(runs, 2);
  assert.deepEqual(item.get(), { id: 2 });
});

test('after a throw, the next success sets the cache without comparing', () => {
  const s = signal(0);
  const calls = [];
  const c = computed(
    () => {
      if (s.get() === 1) throw new Error('bad');
      return { v: s.get() };
    },
    { equals: (a, b) => (calls.push(a), a.v === b.v) },
  );
  c.get();
  s.set(1);
  assert.throws(() => c.get(), /bad/);
  s.set(2);
  assert.deepEqual(c.get(), { v: 2 });
  assert.equal(calls.length, 0, 'never compared against the thrown error');
});

test('a throwing equals rethrows its error until a dependency changes, never undefined', () => {
  const s = signal(1);
  let runs = 0;
  let compare = false;
  const c = computed(
    () => {
      runs++;
      return s.get();
    },
    {
      equals: () => {
        if (compare) throw new Error('comparator failed');
        return false;
      },
    },
  );
  assert.equal(c.get(), 1);
  compare = true;
  s.set(2);
  assert.throws(() => c.get(), /comparator failed/);
  assert.throws(() => c.get(), /comparator failed/, 'the error is cached, not undefined');
  assert.equal(runs, 2);
  compare = false;
  s.set(3);
  assert.equal(c.get(), 3, 'recovers on the next dependency change');
  // A dependent that read the failing computed still hears about changes.
  let seen;
  effect(() => {
    try {
      seen = c.get();
    } catch (e) {
      seen = e.message;
    }
  });
  compare = true;
  s.set(4);
  assert.equal(seen, 'comparator failed');
  compare = false;
  s.set(5);
  assert.equal(seen, 5);
});

// ---------------------------------------------------------------------------
// Regressions from the second review

test('an effect whose queued first re-run throws is disposed too', () => {
  const s = signal(0);
  let runs = 0;
  let cleanups = 0;
  assert.throws(
    () =>
      effect(() => {
        runs++;
        const v = s.get();
        onCleanup(() => cleanups++);
        if (v === 0) s.set(1); // queues a re-run inside the initial batch
        else throw new Error('re-run failed');
      }),
    /re-run failed/,
  );
  assert.equal(runs, 2);
  assert.equal(cleanups, 2, 'both runs cleaned up');
  s.set(2);
  s.set(3);
  assert.equal(runs, 2, 'no orphan keeps running after effect() threw');
});

test('a computed that briefly refers to itself recovers when the condition clears', () => {
  const loop = signal(false);
  const base = signal(1);
  let self;
  self = computed(() => (loop.get() ? self.get() + 1 : base.get()));
  const seen = [];
  effect(() => {
    try {
      seen.push(self.get());
    } catch (e) {
      seen.push(/cycle/.test(e.message) ? 'cycle' : e.message);
    }
  });
  loop.set(true);
  loop.set(false);
  base.set(5);
  assert.deepEqual(seen, [1, 'cycle', 1, 5]);
});

/** Collect garbage where the runtime allows it (Bun; Node with --expose-gc). */
const collectGarbage = globalThis.Bun ? () => globalThis.Bun.gc(true) : (globalThis.gc ?? (() => {}));

/** Run `fn` with operation counting on; returns the counts. */
function counted(fn) {
  const counts = { walkSteps: 0, queueOps: 0, runs: 0 };
  __countOperations(counts);
  try {
    fn();
  } finally {
    __countOperations(null);
  }
  return counts;
}

/** `n` nested scopes, each holding an effect that reads the returned signal. */
function nestedScopes(n, body = () => {}) {
  const s = signal(0);
  const root = createScope();
  let scope = root;
  for (let i = 0; i < n; i++) {
    scope = scope.run(() => {
      effect(() => {
        s.get();
        body();
      });
      return createScope();
    });
  }
  return { s, root };
}

test('owner-first flushing does constant work per effect in nested scopes', () => {
  // One write queues all `n` effects, each `i` owners deep. Walking every
  // effect's ancestor chain made this quadratic; owner walks now skip
  // plain scopes. Operation counts are deterministic, unlike timings.
  for (const n of [1000, 4000]) {
    const { s, root } = nestedScopes(n);
    const counts = counted(() => {
      for (let k = 1; k <= 5; k++) s.set(k);
    });
    root.dispose();
    assert.equal(counts.runs, 5 * n);
    const perRun = (counts.walkSteps + counts.queueOps) / counts.runs;
    assert.ok(perRun <= 3, `${n} scopes: ${JSON.stringify(counts)}`);
  }
});

test('owner walks under nested effects stay linear', () => {
  // `d` nested effects, each also owning a leaf effect that reads `s`. A
  // write queues every leaf, innermost first, and each leaf's owner chain
  // is up to `d` long, so uncached walks would take ~d^2/2 steps. Chains
  // already seen clean stop the walk.
  for (const d of [200, 800]) {
    const s = signal(0);
    const root = createScope();
    root.run(() => {
      const level = (i) => {
        if (i < d) effect(() => level(i + 1));
        effect(() => s.get());
      };
      level(0);
    });
    const counts = counted(() => s.set(1));
    root.dispose();
    assert.equal(counts.runs, d + 1, 'only the leaves re-ran');
    assert.ok(counts.walkSteps <= 3 * d, `depth ${d}: ${JSON.stringify(counts)}`);
  }
});

test('wall-clock smoke check: the nested-scope flush scales', () => {
  // The single timing check; the counts above are the precise ones. The
  // margin is wide on purpose (linear measures 2-9x, quadratic 17x+).
  const writes = (n) => {
    const { s, root } = nestedScopes(n);
    collectGarbage();
    const start = performance.now();
    for (let k = 1; k <= 5; k++) s.set(k);
    const elapsed = performance.now() - start;
    root.dispose();
    return elapsed;
  };
  writes(500); // warm up the JIT
  const best = (n) => Math.min(writes(n), writes(n), writes(n));
  const small = best(1000);
  const large = best(4000);
  if (process.env.ALU_TIMINGS) console.log(`    1k: ${small.toFixed(1)}ms, 4k: ${large.toFixed(1)}ms`);
  assert.ok(large < Math.max(small * 20, 100), `1k: ${small.toFixed(1)}ms, 4k: ${large.toFixed(1)}ms`);
});

test('effects still run in creation order within one depth', () => {
  const s = signal(0);
  const order = [];
  for (const name of ['a', 'b', 'c']) {
    effect(() => {
      s.get();
      order.push(name);
    });
  }
  order.length = 0;
  s.set(1);
  assert.deepEqual(order, ['a', 'b', 'c']);
});

test('disposing a deeply nested ownership tree does not overflow the stack', () => {
  // Recursive disposal overflowed the call stack a few thousand owners
  // deep. Each level owns an effect and then the next scope, and has a
  // cleanup of its own. Children go in creation order, each subtree before
  // its owner's cleanups: every effect outermost-first, then every scope's
  // cleanup innermost-first.
  const depth = 20_000;
  const s = signal(0);
  const order = [];
  const root = createScope();
  let scope = root;
  for (let i = 0; i < depth; i++) {
    scope = scope.run(() => {
      effect(() => {
        s.get();
        onCleanup(() => order.push(`effect${i}`));
      });
      onCleanup(() => order.push(`scope${i}`));
      return createScope();
    });
  }
  root.dispose();
  assert.equal(order.length, depth * 2);
  assert.deepEqual(order.slice(0, 2), ['effect0', 'effect1']);
  assert.deepEqual(order.slice(depth - 1, depth + 2), [
    `effect${depth - 1}`,
    `scope${depth - 1}`,
    `scope${depth - 2}`,
  ]);
  assert.equal(order.at(-1), 'scope0');
  order.length = 0;
  s.set(1);
  assert.deepEqual(order, [], 'every effect was disposed');
});

await run();
