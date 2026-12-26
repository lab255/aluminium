// aluminium/reactive — the JavaScript reactive runtime.
//
// Signals, computed values, effects, batching, untracking and ownership
// scopes, implemented entirely in JavaScript: values keep their object
// identity (nothing is serialized) and no read crosses into native code.
// The `aluminium` module's signals, builders and reconciler sit on it, on
// every host (see docs/TYPESCRIPT.md).
//
// The algorithm is a push-pull graph with three colours (Reactively/Solid
// style). A write marks direct observers DIRTY and everything downstream of
// them CHECK, and queues the effects it reaches. Running the queue pulls:
// a CHECK node first brings its computed sources up to date and re-runs
// only if one of them actually changed. That gives glitch-free updates (no
// effect ever sees a half-updated graph), each computation runs at most
// once per flush, and equality cutoffs stop propagation early.
//
// Plain modern JavaScript with no dependencies, so it runs unchanged on
// QuickJS, Node and Bun.

const CLEAN = 0;
const CHECK = 1;
const DIRTY = 2;

/** Effect runs allowed in one flush before it is declared a loop. */
const MAX_FLUSH_RUNS = 100000;

/** The owner new computations, scopes and cleanups attach to. */
let currentOwner = null;
/** The computation whose reads are currently being tracked. */
let currentObserver = null;
let batchDepth = 0;
let flushing = false;
/**
 * Effects waiting to run, first in first out from `queueHead`. Plain FIFO
 * is fair: an effect that keeps re-queuing itself goes to the back each
 * time, so it cannot starve the rest. Owners still run before their
 * descendants because {@link runTop} brings a node's stale owners up to
 * date before the node itself, whatever order they were queued in.
 */
let queue = [];
let queueHead = 0;
/**
 * Advanced whenever a computation that owns children leaves CLEAN, which
 * is the only way an owner chain that was clean can become stale. A
 * computation whose `_chainCleanAt` equals it is known to be CLEAN together
 * with every computation above it, so owner walks can stop there.
 */
let staleEpoch = 0;

/**
 * Operation counters for the linearity tests, or null (the default, when
 * nothing is counted). See {@link __countOperations}.
 */
let counters = null;

/**
 * Test-only: count owner-walk steps, queue operations and computation runs
 * into `target` (`{ walkSteps, queueOps, runs }`, numbers), or stop
 * counting with `null`. Not part of the public API.
 * @internal
 */
export function __countOperations(target) {
  counters = target;
}

/**
 * The computations that are running, innermost last, or null (the default,
 * when nothing asks). See {@link __recover}.
 */
let running = null;

/**
 * Dev mode on a host that can end a script in the middle (QuickJS): keep
 * track of what runs, so that {@link __recover} can put it right.
 * @internal
 */
export function __watchRuns() {
  running = [];
}

/**
 * The host ended the script in the middle of something: no `finally` ran.
 * Go back to where nothing runs, and run the effects still queued. A
 * computed value that was cut short is worked out again when it is read.
 * @internal
 */
export function __recover() {
  currentOwner = null;
  currentObserver = null;
  batchDepth = 0;
  flushing = false;
  for (const node of running.splice(0)) {
    node._running = false;
    if (!node._effect) node._state = DIRTY;
  }
  flush();
}

/** Whether what is made now has an owner. @internal */
export const __owned = () => currentOwner !== null;

/** Run `fn` with no owner and no observer: what it makes outlives both. @internal */
export function __detached(fn) {
  const prevOwner = currentOwner;
  const prevObserver = currentObserver;
  currentOwner = null;
  currentObserver = null;
  try {
    return fn();
  } finally {
    currentOwner = prevOwner;
    currentObserver = prevObserver;
  }
}

function enqueue(node) {
  if (counters !== null) counters.queueOps++;
  queue.push(node);
}

function dequeue() {
  if (counters !== null) counters.queueOps++;
  const node = queue[queueHead];
  queue[queueHead++] = undefined;
  if (queueHead === queue.length) {
    queue = [];
    queueHead = 0;
  } else if (queueHead >= 1024 && queueHead * 2 >= queue.length) {
    // Drop the consumed front so a long flush does not keep it alive.
    if (counters !== null) counters.queueOps += queue.length - queueHead;
    queue = queue.slice(queueHead);
    queueHead = 0;
  }
  return node;
}

const defaultEquals = Object.is;
const neverEquals = () => false;

function equalsOption(options) {
  if (options && options.equals === false) return neverEquals;
  if (options && typeof options.equals === 'function') return options.equals;
  return defaultEquals;
}

// ---------------------------------------------------------------------------
// Ownership

/**
 * A node in the ownership tree. Disposing an owner disposes everything it
 * owns (child scopes, effects, computed values) and runs its cleanups.
 */
class Owner {
  constructor(parent) {
    this._parent = null;
    /**
     * The nearest computation (effect or computed value) above this node,
     * skipping plain scopes: the owners whose re-run would dispose it.
     */
    this._ownerComputation = null;
    this._owned = null;
    this._cleanups = null;
    this._disposed = false;
    if (parent && !parent._disposed) {
      this._parent = parent;
      this._ownerComputation = parent instanceof Computation ? parent : parent._ownerComputation;
      (parent._owned || (parent._owned = [])).push(this);
    }
  }
}

/**
 * Dispose owned children (in creation order, each one depth-first), then run
 * this owner's cleanups (in registration order), then unlink a computation
 * from its sources. Every step runs even if an earlier one throws; the
 * first error is rethrown at the end.
 *
 * The subtree is walked with an explicit stack rather than by recursion, so
 * a deeply nested ownership tree cannot overflow the call stack.
 */
function cleanNode(node) {
  let failed = false;
  let error;
  const fail = (e) => {
    if (!failed) {
      failed = true;
      error = e;
    }
  };
  // Each frame is an owner whose children are being disposed; `next` is
  // the index of the next child in its (detached) `owned` list.
  const stack = [{ node, owned: takeOwned(node), next: 0 }];
  while (stack.length > 0) {
    const frame = stack[stack.length - 1];
    if (frame.owned && frame.next < frame.owned.length) {
      const child = frame.owned[frame.next++];
      // Detach first so the child does not search this (dropped) list.
      child._parent = null;
      // A cleanup that ran earlier may have disposed it already.
      if (child._disposed) continue;
      child._disposed = true;
      if (child instanceof Scope) liveScopes--;
      stack.push({ node: child, owned: takeOwned(child), next: 0 });
      continue;
    }
    stack.pop();
    finishNode(frame.node, fail);
    if (frame.node !== node) unlinkDisposed(frame.node);
  }
  if (failed) throw error;
}

function takeOwned(node) {
  const owned = node._owned;
  node._owned = null;
  return owned;
}

/** Run `node`'s cleanups and unlink it from its sources. */
function finishNode(node, fail) {
  const cleanups = node._cleanups;
  node._cleanups = null;
  if (cleanups) {
    for (const cleanup of cleanups) {
      try {
        untrack(cleanup);
      } catch (e) {
        fail(e);
      }
    }
  }
  if (node._sources) {
    for (const source of node._sources) source._observers.delete(node);
    node._sources.clear();
  }
}

/** The last step of disposing `node`: stop notifying its dependents. */
function unlinkDisposed(node) {
  if (node._observers) {
    // Dependents keep the last value; they just stop being notified.
    for (const observer of node._observers) observer._sources.delete(node);
    node._observers.clear();
  }
  node._state = CLEAN;
}

function dispose(node) {
  if (node._disposed) return;
  node._disposed = true;
  if (node instanceof Scope) liveScopes--;
  const parent = node._parent;
  node._parent = null;
  if (parent && parent._owned) {
    const i = parent._owned.indexOf(node);
    if (i >= 0) parent._owned.splice(i, 1);
  }
  try {
    cleanNode(node);
  } finally {
    unlinkDisposed(node);
  }
}

/** How many scopes there are that are not disposed. */
let liveScopes = 0;

/**
 * Test-only: the scopes that are still live. Not part of the public API.
 * @internal
 */
export const __liveScopes = () => liveScopes;

/** An explicit ownership scope. See {@link createScope}. */
class Scope extends Owner {
  constructor(parent) {
    super(parent);
    liveScopes++;
  }

  /**
   * Run `fn` with this scope as the owner of anything it creates, without
   * tracking its reads.
   */
  run(fn) {
    if (this._disposed) throw new Error('aluminium: Scope.run() on a disposed scope');
    const prevOwner = currentOwner;
    const prevObserver = currentObserver;
    currentOwner = this;
    currentObserver = null;
    try {
      return fn();
    } finally {
      currentOwner = prevOwner;
      currentObserver = prevObserver;
    }
  }

  /** Dispose everything created in this scope and run its cleanups. */
  dispose() {
    dispose(this);
  }

  /** True once disposed. */
  get disposed() {
    return this._disposed;
  }
}

/**
 * Create a scope owned by the current scope, effect or computed value (or a
 * root scope at top level). It is disposed with its owner, or explicitly.
 */
export function createScope() {
  return new Scope(currentOwner);
}

/**
 * Register `fn` to run when the current owner is disposed — or, inside an
 * effect or computed value, before it next re-runs. Outside any owner the
 * cleanup could never run, so it is dropped.
 */
export function onCleanup(fn) {
  if (typeof fn !== 'function') throw new TypeError('onCleanup() expects a function');
  if (currentOwner && !currentOwner._disposed) {
    (currentOwner._cleanups || (currentOwner._cleanups = [])).push(fn);
  }
}

// ---------------------------------------------------------------------------
// Graph nodes

function track(source) {
  const observer = currentObserver;
  if (observer && !observer._disposed) {
    observer._sources.add(source);
    source._observers.add(observer);
  }
}

/**
 * Raise `node` to at least `state`. A node leaving CLEAN queues itself (an
 * effect) or marks its dependents CHECK (a computed value).
 */
function mark(node, state) {
  if (node._state >= state) return;
  const wasClean = node._state === CLEAN;
  node._state = state;
  if (!wasClean) return;
  // A stale node heads no clean chain, whatever it owns right now: a node
  // with no children leaves the epoch alone, so drop its own stamp too.
  node._chainCleanAt = -1;
  if (node._owned !== null && node._owned.length > 0) staleEpoch++;
  if (node._effect) {
    enqueue(node);
  } else {
    for (const observer of node._observers) mark(observer, CHECK);
  }
}

class SignalNode {
  constructor(value, options) {
    this._value = value;
    this._observers = new Set();
    this._equals = equalsOption(options);
  }

  /** Read the value; inside an effect or computed value this subscribes it. */
  get() {
    track(this);
    return this._value;
  }

  /** Read the value without subscribing. */
  peek() {
    return this._value;
  }

  /** Replace the value. Equal values (`Object.is` by default) notify nobody. */
  set(value) {
    if (this._equals(this._value, value)) return;
    this._value = value;
    for (const observer of this._observers) mark(observer, DIRTY);
    if (batchDepth === 0) flush();
  }

  /** Replace the value with `f(current)`; the read is not tracked. */
  update(f) {
    this.set(f(this._value));
  }
}

class Computation extends Owner {
  constructor(fn, effect, options) {
    super(currentOwner);
    this._fn = fn;
    this._effect = effect;
    /** See {@link staleEpoch}. */
    this._chainCleanAt = -1;
    this._value = undefined;
    /** True once `_value` holds a successful result, so `equals` may compare. */
    this._hasValue = false;
    this._threw = false;
    this._running = false;
    this._state = DIRTY;
    this._sources = new Set();
    this._observers = effect ? null : new Set();
    this._equals = equalsOption(options);
  }
}

/** Bring `node` up to date: re-run it only if a source really changed. */
function update(node) {
  if (node._running) {
    throw new Error('aluminium: cycle detected — a computed value depends on itself');
  }
  if (node._state === CHECK) {
    // Sources in read order: an earlier source may decide whether a later
    // one is read at all, so stop as soon as a re-run is certain.
    for (const source of node._sources) {
      if (source instanceof Computation) {
        update(source);
        if (node._state === DIRTY) break;
      }
    }
  }
  if (node._state === DIRTY) {
    run(node);
  } else {
    node._state = CLEAN;
  }
}

function run(node) {
  if (counters !== null) counters.runs++;
  let cleanupFailed = false;
  let cleanupError;
  try {
    // Dispose the previous run's children and cleanups, and drop its
    // dependencies; this run tracks a fresh set.
    cleanNode(node);
  } catch (e) {
    cleanupFailed = true;
    cleanupError = e;
  }
  const prevOwner = currentOwner;
  const prevObserver = currentObserver;
  currentOwner = node;
  currentObserver = node;
  node._running = true;
  if (running !== null) running.push(node);
  // CLEAN before the run, not after: a write during the run to something
  // the run already read marks the node again, so it re-runs instead of
  // ending up clean but stale.
  node._state = CLEAN;
  let value;
  let threw = false;
  try {
    value = node._fn(node._effect ? undefined : node._threw ? undefined : node._value);
  } catch (e) {
    threw = true;
    value = e;
  } finally {
    node._running = false;
    if (running !== null) running.pop();
    currentOwner = prevOwner;
    currentObserver = prevObserver;
  }
  if (!threw && cleanupFailed) {
    threw = true;
    value = cleanupError;
  }

  if (node._effect) {
    if (threw) throw value;
    if (typeof value === 'function') {
      (node._cleanups || (node._cleanups = [])).push(value);
    }
    return;
  }

  // Compare only two successful results: the first evaluation (and the
  // first success after a throw) just fills the cache, so a comparator
  // typed `(a: T, b: T)` never sees `undefined` or an error. A throwing
  // comparator counts as a throwing evaluation: its error is cached and
  // rethrown, never a stale or undefined value.
  let changed = true;
  if (!threw && node._hasValue && !node._threw) {
    try {
      changed = !node._equals(node._value, value);
    } catch (e) {
      threw = true;
      value = e;
    }
  }
  node._value = value;
  node._threw = threw;
  node._hasValue = node._hasValue || !threw;
  if (changed) {
    for (const observer of node._observers) mark(observer, DIRTY);
  }
}

/**
 * Update `node`, first bringing its stale owner computations up to date,
 * outermost first. An owner re-run disposes the children of its previous
 * run, so a child queued by the same write is skipped instead of re-running
 * against data its owner is about to remove (a `Show` hiding a row whose
 * data was just deleted). This makes the result independent of the order
 * in which writes reached the queue.
 *
 * The walk follows `_ownerComputation`, so plain scopes cost nothing, and
 * reaches every computation above `node` — including a lazy computed owner
 * behind intermediate scopes and effects, which nothing else would bring
 * up to date first. It stops at an owner already known to head a clean
 * chain (see {@link staleEpoch}) and records the clean outer part of what
 * it walked, so walks from many queued nodes under the same owners stay
 * linear overall.
 */
function runTop(node) {
  const chain = [node];
  for (
    let owner = node._ownerComputation;
    owner !== null && owner._chainCleanAt !== staleEpoch;
    owner = owner._ownerComputation
  ) {
    if (counters !== null) counters.walkSteps++;
    chain.push(owner);
  }
  // The outermost owners that are clean form a clean chain up to the root
  // (or up to an owner already recorded as one).
  for (let i = chain.length - 1; i > 0 && chain[i]._state === CLEAN; i--) {
    if (counters !== null) counters.walkSteps++;
    chain[i]._chainCleanAt = staleEpoch;
  }
  for (let i = chain.length - 1; i >= 0; i--) {
    const current = chain[i];
    if (!current._disposed && !current._running && current._state !== CLEAN) update(current);
  }
}

function flush() {
  if (flushing) return;
  flushing = true;
  let runs = 0;
  let failed = false;
  let error;
  try {
    while (queueHead < queue.length) {
      const node = dequeue();
      if (node._disposed || node._state === CLEAN) continue;
      if (++runs > MAX_FLUSH_RUNS) {
        // Leave nothing stuck in a queued state, or it could never be
        // queued again.
        node._state = CLEAN;
        for (let i = queueHead; i < queue.length; i++) queue[i]._state = CLEAN;
        queue = [];
        queueHead = 0;
        throw new Error(
          `aluminium: effects did not settle after ${MAX_FLUSH_RUNS} runs — ` +
            'an effect probably writes a signal it also reads',
        );
      }
      try {
        runTop(node);
      } catch (e) {
        // One failing effect must not starve the rest of the queue.
        if (!failed) {
          failed = true;
          error = e;
        }
      }
    }
  } finally {
    flushing = false;
  }
  if (failed) throw error;
}

// ---------------------------------------------------------------------------
// Public API

/**
 * Create a reactive value. Values are stored as-is, so a signal holding an
 * object returns that same object on every read. Writing an equal value
 * (`Object.is`, or `options.equals`) notifies nobody; pass
 * `{ equals: false }` to notify on every write, for example after mutating
 * the held object in place.
 */
export function signal(initial, options) {
  return new SignalNode(initial, options);
}

/**
 * A derived value. It is lazy (nothing runs until the first read), cached
 * (re-reads are free until a dependency changes), and has an equality
 * cutoff (dependents re-run only when the result changes). `fn` receives
 * the previous value. A throwing `fn` rethrows from every read until a
 * dependency changes.
 */
export function computed(fn, options) {
  if (typeof fn !== 'function') throw new TypeError('computed() expects a function');
  const node = new Computation(fn, false, options);
  return {
    get() {
      if (!node._disposed) {
        // Only a cycle makes update() throw. Do not subscribe then: inside
        // the cycle the observer is this node itself, and a self-dependency
        // would keep it from recovering once the condition clears.
        update(node);
        track(node);
      }
      if (node._threw) throw node._value;
      return node._value;
    },
    peek() {
      if (!node._disposed) update(node);
      if (node._threw) throw node._value;
      return node._value;
    },
  };
}

/**
 * Run `fn` now, and again whenever a signal or computed value it read
 * changes. `fn` may return a cleanup function, which runs before the next
 * run and on disposal (like `onCleanup`). Effects, scopes and computed
 * values created inside `fn` belong to that run and are disposed before the
 * next one. Returns a disposer; the effect is also disposed with its owner.
 */
export function effect(fn) {
  if (typeof fn !== 'function') throw new TypeError('effect() expects a function');
  const node = new Computation(fn, true);
  let failed = false;
  let error;
  // The caller only receives a disposer if effect() returns, so whenever an
  // error escapes — from the first run, or from the flush that ends the
  // initial batch (which may re-run this very effect) — the new node must
  // not stay subscribed or keep its cleanups.
  try {
    // The first run is batched like a flush, so writes it makes queue
    // effects (itself included) instead of re-entering it.
    batch(() => {
      try {
        run(node);
      } catch (e) {
        failed = true;
        error = e;
        // Dispose before the batch flushes, so a write the failed run
        // made cannot re-run it.
        disposeQuietly(node);
      }
    });
  } catch (e) {
    disposeQuietly(node);
    throw e;
  }
  if (failed) throw error;
  return () => dispose(node);
}

/** Dispose `node`, swallowing cleanup errors: another error is in flight. */
function disposeQuietly(node) {
  try {
    dispose(node);
  } catch {
    // The error already propagating is the one to report.
  }
}

/**
 * Run `fn`, deferring effects until it returns, so several writes cause one
 * update. Nests; effects run when the outermost batch ends. Returns `fn`'s
 * result.
 */
export function batch(fn) {
  batchDepth++;
  let result;
  try {
    result = fn();
  } catch (e) {
    if (--batchDepth === 0) {
      try {
        flush();
      } catch {
        // The batch body's error is the one to report.
      }
    }
    throw e;
  }
  if (--batchDepth === 0) flush();
  return result;
}

/** Run `fn` without subscribing the current effect or computed to its reads. */
export function untrack(fn) {
  const prev = currentObserver;
  currentObserver = null;
  try {
    return fn();
  } finally {
    currentObserver = prev;
  }
}

/** @type {any} */
let spareProbe = null;

/**
 * Run `fn` and say whether it read anything that can change: `value` is its
 * result and `read` is true when it read a signal or a computed value. It
 * subscribes nothing, and what it creates has no owner. For lists, whose
 * thousands of rows mostly read no signal and need no effect each.
 * @internal
 */
export function probe(fn) {
  // One that nothing was read under is as new: the next probe has it.
  const observer = spareProbe ?? { _sources: new Set(), _disposed: false, _state: DIRTY };
  spareProbe = null;
  const prevOwner = currentOwner;
  const prevObserver = currentObserver;
  currentOwner = null;
  currentObserver = observer;
  try {
    const value = fn();
    return { value, read: observer._sources.size > 0 };
  } finally {
    currentOwner = prevOwner;
    currentObserver = prevObserver;
    if (observer._sources.size === 0) spareProbe = observer;
    else for (const source of observer._sources) source._observers.delete(observer);
  }
}
