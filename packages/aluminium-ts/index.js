// aluminium — the TypeScript/JavaScript API for Aluminium apps.
//
// Builders, a reconciler and the app runtime, written once for every host
// (QuickJS in `alu run`, and Node and Bun later). The UI is kept in the
// core, behind the tree-ops seam (docs/BINDINGS.md): this module turns
// views into op batches (`Op[]` in wire.d.ts) and reacts to event batches
// (`AppEvent[]`). State lives here, in the JavaScript reactive runtime
// (reactive.js): signals keep object identity and reads never cross into
// native code.
//
// A host installs itself on `globalThis[Symbol.for('aluminium.host')]`
// before this module is evaluated:
//
//   interface Host {
//     send(batch: string): boolean | void;     // an Op[] batch as JSON; false
//                                              // if it is none: nothing of it
//                                              // reached the core
//     report(context: string, error: unknown): void; // an uncaught error
//     resolvePath?(path: string): string;      // a font file's path, made
//                                              // relative to the entry
//     attach(runtime: Runtime): void;          // called once, on load
//     teardown(): void;                        // the app's last window closed
//     platform: 'macos' | 'windows' | 'linux'; // whose keyboard it has
//     copiesOf?(name, stack, files): string[]; // where the package `name` is
//                                              // for the files of a stack
//   }
//   interface Runtime {
//     loaded(): number;   // module evaluation is over: how many windows
//                         // run() declared (later run() calls throw)
//     capabilities(json: string): void; // what the backend can do, as JSON:
//                         // before start(), and again if it changes
//     start(): void;      // the app runs: build and open those windows
//     dispatch(events: string | AppEvent[]): void; // an AppEvent[] batch
//     stop(): void;       // the app ended with windows open (the host
//                         // dropped it, or its backend returned): dispose
//                         // them as a close would, sending nothing
//     held(): object;     // how much of the app is still held, by what it is
//                         // (tests: all zero once the app has stopped)
//     ofTheGone(error): boolean; // a signal threw it that was gone when used
//   }
//
// Plain modern JavaScript with no TS syntax: hosts load it unchanged.

import {
  signal as createSignal,
  computed as createComputed,
  effect as createEffect,
  batch,
  untrack,
  onCleanup,
  createScope as createReactiveScope,
  __detached,
  __liveScopes,
} from './reactive.js';
import { schema } from './schema.js';
import * as shell from './shell.js';
import { adaptsOf, firstRows, heldCells } from './rows.js';
import { cellInput, isNodeTimer, nodeTimer, tellsHandle } from './cells.js';

// The design-system components, one per composite kind (generated).
import * as ui from './ui.js';
export { ui };

export { batch, untrack, onCleanup };
export { RowStore } from './rows.js';
export { cellStyle, cellWidth } from './cells.js';
export { announce, invokeCommand, openFileDialog, saveFileDialog, showDialog, showToast } from './shell.js';

const HOST = Symbol.for('aluminium.host');
const TIMERS = Symbol.for('aluminium.timers');

function host() {
  const h = globalThis[HOST];
  if (!h) {
    const start = typeof Bun === 'undefined' ? 'npx --no-install alu-node' : 'bunx --no-install alu-bun';
    throw new Error(`aluminium: an app needs its host to run: start it with \`${start} run <file>\`, or by a script in package.json that does (\`alu run <file>\` if you have alu)`);
  }
  return h;
}

/**
 * Dev mode (dev.js), once the host has turned it on; `null` in every other
 * app. Nothing here imports it.
 */
let dev = null;

/**
 * Do `effect`, which something in a window shows: what the app asked for with
 * the function `what`. Every one of them goes through here, with the version
 * of the app's code that has the handle it was given (`by`), if any: in dev
 * mode it is up to that one, or else the one that asks, whether it is done
 * now, once that version runs, or not at all (`gone` runs then).
 */
function act(what, by, effect, gone) {
  if (dev === null || dev.acts(what, by, effect, gone)) effect();
}

/**
 * What handles were asked for by a scope that is built before its turn (see
 * `known`), or null while none is.
 */
let heldBack = null;

/**
 * `act` on the component a handle is bound to. Asked for by a scope that is
 * built early it waits for the scope's turn, after what is in front of it is
 * mounted: until then the handle may be bound to a component that is going.
 */
function actOn(what, by, effect) {
  act(what, by, () => {
    if (heldBack === null) effect();
    else heldBack.push(effect);
  });
}

/**
 * Build something with a root of its own in the window `win`: a window's
 * content, a dialog's, a table's cell. A scope that is built early may ask
 * for it, but what is asked of handles in there is no part of that scope: it
 * has its turns there, and stays if the scope's builder throws.
 */
function buildApart(scope, win, build) {
  const outer = heldBack;
  heldBack = null;
  try {
    return scope.run(() => withWindow(win, build));
  } finally {
    heldBack = outer;
  }
}

/**
 * The scope of what is shown in `win`. In dev mode what somebody else keeps
 * there (`__renderer.outside`) has one of its own: the window gets new code,
 * and that content goes on.
 */
const contentScope = (win) => win.kept ?? win.scope;

/** In dev mode: whose a handle is that is made now. */
const maker = (handle) => (dev === null ? null : dev.asking(undefined, handle));

/** An error about a view, reported as its message alone (no stack). */
class ViewError {
  constructor(message) {
    this.message = message;
    // Dev mode says where it came from.
    if (dev !== null) this.stack = new Error(message).stack;
  }
  toString() {
    return this.message;
  }
}

/** Hears of each error that is reported (tests; `__coverage.watchReports`). */
let watchReports = null;

/** Report an uncaught error to the host; the app keeps running. */
function report(context, error) {
  watchReports?.(context, error);
  if (dev !== null) dev.reported(context, error);
  try {
    host().report(context, error instanceof ViewError ? error.message : error);
  } catch {
    // Reporting must never throw into the runtime.
  }
}

// ---------------------------------------------------------------------------
// The wire vocabulary, from the generated schema.

const MASK = schema.eventMask;
const STYLE_DEFAULT = JSON.stringify(schema.defaults.style);
const WINDOW_DEFAULT = schema.defaults.windowOptions;

/** The variant names of a wire enum. */
function variantsOf(type) {
  const container = schema.registry[type];
  if (!container || !container.ENUM) return [];
  return Object.values(container.ENUM).map((v) => Object.keys(v)[0]);
}

const enumCache = new Map();
/**
 * Convert an API name (`'cover'`, `'space-between'`, `'pointingHand'`) to
 * the wire variant of `type` (`'Cover'`, `'SpaceBetween'`, ...), or throw.
 */
function wireEnum(type, value, what) {
  let names = enumCache.get(type);
  if (!names) {
    names = new Map(variantsOf(type).map((n) => [n.toLowerCase(), n]));
    enumCache.set(type, names);
  }
  const key = typeof value === 'string' ? value.replace(/-/g, '').toLowerCase() : '';
  const found = names.get(key);
  if (!found) {
    const choices = [...names.values()].map((n) => `'${n[0].toLowerCase()}${n.slice(1)}'`);
    throw new ViewError(`invalid ${what} ${JSON.stringify(value)}: expected one of ${choices.join(', ')}`);
  }
  return found;
}

/** The built-in families by lower-case name. */
const BUILTIN_FAMILIES = new Set(['system', 'mono', 'monodigits']);

/**
 * A font family: a built-in one ('system', 'mono', 'monoDigits'), or any
 * other name, a family registered with `registerFont` (`{ named }` names
 * one that a built-in's name would shadow).
 */
function wireFamily(f) {
  if (f && typeof f === 'object' && typeof f.named === 'string') return { Named: f.named };
  if (typeof f === 'string' && !BUILTIN_FAMILIES.has(f.replace(/-/g, '').toLowerCase())) {
    if (f.trim() === '') throw new ViewError('invalid font family "": a family needs a name');
    return { Named: f };
  }
  return wireEnum('FontFamily', f, 'font family');
}

/** A colour: '#rrggbb', '#rrggbbaa', or { system: 'accent' }. */
function wireColor(c) {
  if (typeof c === 'string') {
    const m = /^#([0-9a-fA-F]{6})([0-9a-fA-F]{2})?$/.exec(c);
    if (m) {
      const n = parseInt(m[1], 16);
      const a = m[2] === undefined ? 255 : parseInt(m[2], 16);
      return { Rgba: { r: (n >> 16) & 255, g: (n >> 8) & 255, b: n & 255, a } };
    }
  } else if (c && typeof c === 'object' && typeof c.system === 'string') {
    return { System: wireEnum('SystemColor', c.system, 'system color') };
  }
  throw new ViewError(
    `invalid color ${typeof c === 'string' ? `'${c}'` : JSON.stringify(c)}: expected '#rrggbb', '#rrggbbaa' or { system: name }`,
  );
}

const COLOR_TOKENS = new Map(schema.tokens.colors.map((n) => [apiName(n), n]));
const SPACES = new Map(schema.tokens.spaces.map((n) => [apiName(n), n]));
const METRICS = new Map(schema.tokens.metrics.map((n) => [apiName(n), n]));

/** The API's name for a wire name: a small first letter. */
function apiName(name) {
  return name[0].toLowerCase() + name.slice(1);
}

/** The API's name for a wire field: `cell_grid` is `cellGrid`. */
function camel(name) {
  return apiName(name.replace(/_([a-z])/g, (_, c) => c.toUpperCase()));
}

/** A component's colour: a theme token by name, `{ light, dark }`, or any `wireColor`. */
function themeColor(c) {
  if (typeof c === 'string' && c[0] !== '#') {
    const token = COLOR_TOKENS.get(c);
    if (!token) {
      throw new ViewError(`unknown colour token '${c}': expected a hex colour or one of ${[...COLOR_TOKENS.keys()].join(', ')}`);
    }
    return { Token: token };
  }
  if (c && typeof c === 'object' && 'light' in c && 'dark' in c) {
    return { Adaptive: { light: rgba(c.light), dark: rgba(c.dark) } };
  }
  return wireColor(c);
}

function rgba(c) {
  const color = wireColor(c);
  if (!color.Rgba) throw new ViewError(`invalid color ${JSON.stringify(c)}: a light or dark colour is '#rrggbb' or '#rrggbbaa'`);
  return color.Rgba;
}

/** A component's length: points, a theme token by name, or `[token, factor]`. */
function themeLength(v) {
  if (typeof v === 'number') return { Points: num(v, 'length') };
  const [name, factor] = Array.isArray(v) ? v : [v, 1];
  if (SPACES.has(name)) return { Space: [SPACES.get(name), num(factor, 'factor')] };
  if (METRICS.has(name)) return { Metric: [METRICS.get(name), num(factor, 'factor')] };
  throw new ViewError(
    `invalid length ${JSON.stringify(v)}: expected points, one of ${[...SPACES.keys(), ...METRICS.keys()].join(', ')}, or [name, factor]`,
  );
}

/** A length for every edge, for each, or `[horizontal, vertical]`: an array
 *  is always the pair, whose lengths can be `[name, factor]`. */
function themeInsets(v, what) {
  if (Array.isArray(v)) {
    if (v.length !== 2) throw new ViewError(`${what}: an array is [horizontal, vertical], got ${JSON.stringify(v)}`);
    const [horizontal, vertical] = v;
    v = { left: horizontal, top: vertical, right: horizontal, bottom: vertical };
  }
  if (typeof v !== 'object') return { Length: themeLength(v) };
  const edges = Object.entries(v).filter(([, length]) => length !== undefined && length !== null);
  return {
    Record: edges.map(([edge, length]) => {
      if (!EDGES.includes(edge)) throw new ViewError(`${what} has no edge '${edge}': expected ${EDGES.join(', ')}`);
      return [edge, { Length: themeLength(length) }];
    }),
  };
}

const EDGES = ['left', 'top', 'right', 'bottom'];

function num(v, what) {
  if (typeof v !== 'number' || Number.isNaN(v)) throw new ViewError(`${what} must be a number, got ${JSON.stringify(v)}`);
  return v;
}

function dim(v) {
  if (typeof v === 'number') return { Px: v };
  if (typeof v === 'string' && /^\d+(\.\d+)?%$/.test(v)) return { Percent: parseFloat(v) };
  if (v === 'auto') return 'Auto';
  throw new ViewError(`invalid length ${JSON.stringify(v)}: expected points, 'n%' or 'auto'`);
}

function edges(e) {
  if (typeof e === 'number') return { left: e, top: e, right: e, bottom: e };
  if (Array.isArray(e) && e.length === 2) return { left: e[0], top: e[1], right: e[0], bottom: e[1] };
  if (e && typeof e === 'object') {
    return { left: e.left || 0, top: e.top || 0, right: e.right || 0, bottom: e.bottom || 0 };
  }
  throw new ViewError(`invalid edges ${JSON.stringify(e)}: expected n, [horizontal, vertical] or { left, top, right, bottom }`);
}

const MODIFIER_BITS = { shift: 1, control: 2, alt: 4, meta: 8 };
/** The bit of the platform's main modifier: Command on a Mac, or Control. */
const primary = () => (host().platform === 'macos' ? MODIFIER_BITS.meta : MODIFIER_BITS.control);

/** Without the spaces, tabs and line ends around it: no other white space
 *  goes from a shortcut (`trim()` would take more than the core does). */
const trimKeys = (text) => text.replace(/^[ \t\r\n]+|[ \t\r\n]+$/g, '');

/** A key by the core's rule (`tree/composite/keys.rs`), with its tables. */
function wireKey(key) {
  const given = String(key);
  const name = trimKeys(given);
  if (given !== '' && name === '') return 'Space';
  const text = name.toLowerCase();
  if ([...name].length === 1) {
    // As the core has it: in its small form, the first character of a longer one.
    if (!/[\s\p{Cc}]/u.test(name)) return { Character: [...text][0] };
  }
  const f = /^f(\d+)$/.exec(text);
  if (f && +f[1] >= 1 && +f[1] <= schema.shortcuts.functionKeys) return { F: +f[1] };
  const bare = text.replace(/-/g, '');
  if (Object.hasOwn(schema.shortcuts.keys, bare)) return schema.shortcuts.keys[bare];
  const names = variantsOf('Key').filter((n) => n !== 'Character' && n !== 'F').map((n) => `'${apiName(n)}'`);
  throw new ViewError(
    `invalid key ${JSON.stringify(key)}: expected a character, 'plus', 'F1' to 'F${schema.shortcuts.functionKeys}' or one of ${names.join(', ')}`,
  );
}

function modifierBits(mods) {
  let bits = 0;
  for (const [name, bit] of Object.entries(MODIFIER_BITS)) if (mods && mods[name]) bits |= bit;
  if (mods && mods.primary) bits |= primary();
  return bits;
}

// ---------------------------------------------------------------------------
// Signals. A signal created while UI is being built (a window root, a Dyn
// builder) belongs to that build: when the build is torn down (the window
// closes, the Dyn rebuilds) the signal dies, as in the Rust API, and using
// it afterwards is an error that says why.

let buildDepth = 0;
/** The errors of a signal that was used when it was gone, for the host to know them. */
const ofTheGone = new WeakSet();

class Signal {
  constructor(initial, options) {
    this._s = createSignal(initial, options);
    this._alive = true;
    if (buildDepth > 0) onCleanup(() => (this._alive = false));
  }
  _check() {
    if (!this._alive) {
      const error = new Error(
        'this aluminium signal is no longer alive: it was created inside a Dyn/Show/List ' +
          'subtree that has since been rebuilt (or a window that closed); create app state ' +
          'outside the builder instead',
      );
      ofTheGone.add(error);
      throw error;
    }
  }
  /** Read the value; inside an effect, computed value or reactive prop this subscribes it. */
  get() {
    this._check();
    return this._s.get();
  }
  /** Read the value without subscribing. */
  peek() {
    this._check();
    return this._s.peek();
  }
  /** Replace the value (equal values, by `Object.is`, notify nobody). */
  set(v) {
    this._check();
    this._s.set(v);
  }
  /** Replace the value with `f(current)`. */
  update(f) {
    this._check();
    this._s.update(f);
  }
}

/** Create a reactive value. A signal holding an object returns that same object. */
export function signal(initial, options) {
  if (dev !== null) return dev.signal(initial, options?.reload, (value) => new Signal(value, options));
  return new Signal(initial, options);
}

/** A lazy, cached derived value with an equality cutoff (`Object.is`). */
export function computed(f, options) {
  if (dev !== null) return dev.owned('computed', () => createComputed(f, options), f);
  return createComputed(f, options);
}

/**
 * Create a reactive scope owned by the current scope, effect or computed
 * value (or a root scope at top level). It is disposed with its owner, or
 * explicitly.
 */
export function createScope() {
  if (dev !== null) return dev.owned('scope', createReactiveScope);
  return createReactiveScope();
}

/**
 * Run `f` now and whenever what it read changes. A thrown error is
 * reported and the app keeps going. `f` may return a cleanup. Returns a
 * disposer.
 */
export function effect(f) {
  const guarded = () => {
    try {
      return f();
    } catch (e) {
      report('uncaught error in effect', e);
      return undefined;
    }
  };
  if (dev !== null) return dev.owned('effect', () => createEffect(guarded));
  return createEffect(guarded);
}

// ---------------------------------------------------------------------------
// What outlives a reload (docs/TYPESCRIPT.md, "Dev mode").

const slots = new Map();

/**
 * A value that is made once, under `key`, and is the same object after a
 * reload in dev mode. In an app that is not in dev mode: `create()`, once.
 * It belongs to no window and no `Dyn`. `options.bind` connects it to this
 * version's code: it runs when the app starts, or at once if it did, and
 * what it returns runs before a reloaded version binds. `options.dispose`
 * runs when a reloaded version no longer asks for it.
 */
export function keep(key, create, options) {
  if (dev !== null) return dev.keep(key, create, options);
  if (!slots.has(key)) {
    const value = unowned(create);
    slots.set(key, value);
    if (options?.bind) {
      const bind = () => guard(`error in the bind of keep('${key}')`, () => unowned(() => options.bind(value)));
      if (binds) binds.push(bind);
      else bind();
    }
  }
  return slots.get(key);
}

/** What `keep` binds when the app starts; `null` from then on. */
let binds = [];

/** Run `make` as code outside every window and builder. */
function unowned(make) {
  const depth = buildDepth;
  buildDepth = 0;
  try {
    return __detached(make);
  } finally {
    buildDepth = depth;
  }
}

/**
 * Run `cleanup` before the next version of the app's code starts, or when
 * this version is dropped because it failed to start. Not when the app ends;
 * in an app that is not in dev mode, never.
 */
export function onReload(cleanup) {
  if (dev !== null) dev.onReload(cleanup);
}

// ---------------------------------------------------------------------------
// The op queue. Ops collect during a turn (a startup, an event batch, a
// microtask) and go to the host as one batch at the end of it.

let pending = [];
let flushQueued = false;
let nextNode = 1;
let nextWindow = 1;

function emit(op) {
  pending.push(op);
  schedule();
}

/** An op that is written as JSON already. What is none throws here: in a batch
 *  it would be the core that finds out, and the batch that is lost. */
class RawOp {
  constructor(json, rowsOf, edits) {
    JSON.parse(json);
    this.json = json;
    /** The widget whose record it writes to; `edits`: of its rows, as JSON. */
    this.rowsOf = rowsOf;
    this.edits = edits;
  }
}

/**
 * Queue the op `json` (long lists and cell frames, written once). `rowsOf`:
 * the list whose rows it writes, by `edits` or, without, all of them.
 */
function emitRaw(json, rowsOf, edits) {
  emit(new RawOp(json, rowsOf, edits));
}

/**
 * Queue the op that selects rows of the list `id`, ahead of the edits of its
 * rows that are not sent yet. The core drops a selected row that goes, and
 * says so: it has to know of the new selection by then, or its report would
 * undo it. A selected row may come later than its selection.
 */
function emitSelection(id, op) {
  const at = pending.findIndex((p) => p.rowsOf === id);
  if (at < 0) pending.push(op);
  else pending.splice(at, 0, op);
  schedule();
}

/** Tell the core once more that `value` is what `m` has selected: the user
 *  chose a row that the app has taken away meanwhile. */
function selectAgain(m, value) {
  m.told.set('selected', value);
  emitSelection(m.id, { SetCompositeProp: { id: m.id, name: 'selected', value } });
}

/** Ops for a batch of their own, after the one that is queued. */
let apart = [];

/** Queue `op` for after what is queued: by then the core has had all that. */
function emitApart(op) {
  apart.push(op);
  schedule();
}
/** Whether `op`, queued so, is not sent yet. */
const isApart = (op) => apart.includes(op);

/** Send what is queued at the end of the turn. */
function schedule() {
  if (flushQueued) return;
  flushQueued = true;
  // Writes made from promise callbacks (an async handler) are sent at the
  // end of their microtask.
  if (dev === null) Promise.resolve().then(flushOps);
  else dev.soon(flushOps);
}

/** What still has ops to queue before the next batch goes, by who it is. */
const beforeNextFlush = new Map();

function beforeFlush(who, f) {
  beforeNextFlush.set(who, f);
  schedule();
}

/**
 * What a widget of each kind shows and acts on, as one: its record. A record
 * that is another goes to the core as one op (`Op::SetRecord`), whole or not at
 * all, so nothing on the screen is of one record and acts on another.
 */
const RECORDS = new Map(schema.composites.filter((c) => c.record.length > 0).map((c) => [c.name, new Set(c.record)]));

/** The parts of a record that the user changes. */
const USERS = new Set(['selected', 'value']);

/** The widgets whose record goes with the next batch as one op (see `ofAnother`). */
const others = new Set();

/** Those whose record was sent once more, as the core refused a part of it, and
 *  that did nothing since. */
const repaired = new Set();

/** The widget whose record `op` writes to, if it is one that has any. */
function recordOf(op) {
  const write = op.SetCompositeProp;
  const id = op.rowsOf ?? write?.id ?? op.SetContextMenu?.id;
  const m = id === undefined ? undefined : nodes.get(id);
  const parts = m && RECORDS.get(m.view.spec?.name);
  return parts && (!write || parts.has(write.name)) ? m : undefined;
}

/** Send the whole record of `m`, whatever the core has of it. */
function sendWhole(m) {
  m.again = true;
  others.add(m);
  schedule();
}

/** Take out of `ops` what they write to the records of `others`, and put in one
 *  op for each of these, where the first of them was. */
function withRecords(ops) {
  const parts = new Map();
  for (const m of others) {
    // One that is gone again is no node of the core's.
    if (nodes.get(m.id) !== m) continue;
    m.again ||= !!m.whole?.waits;
    parts.set(m, { at: -1, all: m.again || !!m.rows?.partial, edits: [], selects: false });
  }
  others.clear();
  if (parts.size === 0) return ops;
  const out = [];
  let commands = -1; // where the last ones are, which a menu before them may name
  for (const op of ops) {
    const part = parts.get(recordOf(op));
    if (!part) {
      if (op.SetCommands) commands = out.length;
      out.push(op);
      continue;
    }
    if (part.at < 0) part.at = out.push(null) - 1;
    if (op.edits !== undefined) part.edits.push(op.edits);
    else if (op.rowsOf !== undefined) part.all = true;
    if (op.SetCompositeProp?.name === 'selected') part.selects = true;
  }
  for (const [m, part] of parts) {
    const op = recordOp(m, part, part.at >= 0 && commands > part.at);
    if (part.at < 0) out.push(op);
    else out[part.at] = op;
  }
  return out;
}

/** The op that gives the core the record of `m`: `all` its rows, or the `edits`
 *  that make them of those it has. `changed`: what it names may come after it in
 *  the same batch. */
function recordOp(m, { all, edits, selects }, changed) {
  const { rows, again, surely } = m;
  const props = [];
  for (const name of RECORDS.get(m.view.spec.name)) {
    if (name === 'items' && rows) {
      props.push(all ? `["items",{"List":[${rows.whole()}]}]` : `["rows",{"List":[${edits.join(',')}]}]`);
      continue;
    }
    let value = m.told.get(name);
    // What the user chose, and the app does not hold, stays as the core has it.
    // A selection of another record goes by itself.
    const theirs = value === undefined || (m.users?.has(name) && m.last > 0);
    if (theirs && (name === 'selected' || (USERS.has(name) && !surely))) continue;
    // It may be on its way here. What repairs a record has it, as the core may
    // not have read the last one.
    if (name === 'selected' && !(again || selects || surely)) continue;
    value ??= 'Null';
    props.push(JSON.stringify([name, value]));
  }
  if (rows && !all) {
    if (m.whole) m.whole.changed = true;
  } else {
    // The next batch to go is this one.
    m.whole = { batch: batchesSent + 1, again, changed: again && changed, waits: false };
    if (again) repaired.add(m);
  }
  if (surely) m.left = batchesSent + 1;
  m.again = m.surely = false;
  const menu = JSON.stringify(shell.menuOf(m));
  return new RawOp(`{"SetRecord":{"id":${m.id},"subject":${m.subject},"maybe":${!surely},"props":[${props.join(',')}],"menu":${menu}}}`, m.id);
}

/** The app's data changed in widgets whose record was sent once more. Where the
 *  core refused that too, the next one may do better. */
function changesOf(ops) {
  for (const op of ops) {
    // A menu may have named one that was not there.
    if (op.SetCommands) for (const m of repaired) if (m.menu) changed(m);
    const m = recordOf(op);
    if (repaired.has(m)) changed(m);
  }
}

/** What the record of `m` says or names is not what was sent once more. The
 *  core's answer to that may still be on its way. */
function changed(m) {
  m.whole.changed = true;
  if (m.whole.waits) sendWhole(m);
}

let turns = 0;
let inTurn = false;
/** The number of the batch that what is queued now goes in. */
let batches = 0;
const batchNow = () => batches;

/** The flush that runs what `beforeFlush` queued, by its number; else 0. */
const flushTurn = () => (inTurn ? turns : 0);

/** Send what is queued. `within` a turn, the rest of it may still have rows to
 *  write, so a record that is another waits for the end, whole. */
function flushOps(within = false) {
  if (within && outsider?.busy()) return schedule();
  flushQueued = false;
  // What one of them queues for another waits for the next flush, and so
  // does the rest if one of them has what is queued sent at once (a toast).
  if (!inTurn) {
    inTurn = true;
    turns++;
    try {
      for (const who of [...beforeNextFlush.keys()]) {
        const f = beforeNextFlush.get(who);
        beforeNextFlush.delete(who);
        guard('uncaught error', () => f?.());
      }
    } finally {
      inTurn = false;
    }
  }
  sendFocus();
  let ops = pending;
  pending = [];
  batches++;
  shell.settle(ops, within);
  if (repaired.size > 0) changesOf(ops);
  if (within && others.size > 0) {
    const waits = (op) => others.has(recordOf(op));
    pending = ops.filter(waits);
    ops = ops.filter((op) => !waits(op));
  }
  if (!within && others.size > 0) ops = withRecords(ops);
  sendBatch(ops);
  const alone = apart;
  apart = [];
  sendBatch(alone);
}

/** What this client calls itself: after a reload in dev mode the core drops what
 *  the code before it has still queued and would show (`Op::Batch`). */
let generation = 1;
let batchesSent = 0;

function newGeneration() {
  generation++;
}

/** Send `ops` as one batch with a name, by which the core says what it refused. */
function sendBatch(ops) {
  if (ops.length === 0) return;
  outsider?.sent(ops, batchesSent + 1);
  let body = bodyOf(ops);
  const instead = watchSent?.(`[${body}]`);
  if (typeof instead === 'string') body = instead.slice(1, -1);
  const number = ++batchesSent;
  for (const op of ops) {
    const m = recordOf(op);
    if (m) m.last = number;
  }
  shell.requestsIn(ops, number);
  if (host().send(`[{"Batch":{"id":{"generation":${generation},"number":${number}}}},${body}]`) !== false) return;
  // The host has said why.
  noneOf(number);
  outsider?.refused({ error: 'the whole batch', batch: number, unnamed: true });
}

/** The ops that write to no record. One with another name may have been to. */
const opsBut = (names) => new Set(Object.values(schema.registry.Op.ENUM).map((op) => (typeof op === 'string' ? op : Object.keys(op)[0])).filter((name) => !names.includes(name)));
const OPS = opsBut([]);
const OF_RECORDS = ['SetCompositeProp', 'SetContextMenu', 'SetRecord'];
const ABOUT_NO_RECORD = opsBut(OF_RECORDS);
/** And those that are about no node. */
const ABOUT_NO_NODE = opsBut([
  ...OF_RECORDS, 'CreateNode', 'SetProp', 'SetStyle', 'SetText', 'SetTheme', 'Listen', 'Focus', 'UpdateCells',
  'InsertChild', 'InsertSlotChild', 'AttachCell', 'RemoveNode', 'RemoveChildren',
]);

/** Whether nobody here can say what is not as it should be: the refused op names no
 *  node, or it has an unknown name and names no component (one that was to go, or a root). */
function isUnnamed(error, node, name) {
  if (name === 'RemoveChildren') return true;
  if (!OPS.has(name)) return !outsider.has(node);
  return node === null && error.Unreadable !== undefined && !ABOUT_NO_NODE.has(name);
}

/** Nothing of the batch `number` is there: what it asked for has no answer. */
function noneOf(number) {
  shell.refusedRequests(number);
  missedOf(number);
}

/** The core cannot say which widget an op of the batch `number` was for: it may
 *  have been a part of any record that had one in it. */
function missedOf(number) {
  for (const m of nodes.values()) if (m.last >= number) missed(m, number, m.left >= number);
}

/** Send `op` now, in a batch of its own, after what is queued. */
function sendAlone(op) {
  if (outsider?.busy()) return emitApart(op);
  flushOps(true);
  sendBatch([op]);
}

/**
 * A part of the record of `m`, in the batch `number`, did not arrive: until it
 * has the whole one, the widget does nothing for the user. If that was the whole
 * one, sent for this very reason, it waits for a change of the app's data.
 */
function missed(m, number, surely) {
  const { whole } = m;
  if (whole && number < whole.batch) return; // a newer one is on its way
  if (surely) m.surely = true; // the core may not know yet that it is another one
  if (whole?.batch === number && whole.again && !whole.changed) whole.waits = true;
  else sendWhole(m);
}

/**
 * Who else keeps nodes (`__renderer.watch`), if anybody does:
 * - `sent(ops, number)`: this batch goes now;
 * - `refused({ error, batch, node, ofRecord, name, unnamed, say })`: see `rejected`.
 *   `ofRecord`: it was for a record alone, which is made good here. `unnamed`:
 *   see `isUnnamed`. Whether the app need not hear of it, or will: `say()` tells it;
 * - `has(id)`: whether the node `id` is one component's;
 * - `busy()`: what is queued is half of a change, and waits for the rest.
 */
let outsider = null;

/** Sees the ops of each batch before it is sent, and may give others (tests; `__coverage.watchSent`). */
let watchSent = null;
/** Sees each batch of events before it is handled, and gives those to handle (tests; `__coverage.watchEvents`). */
let watchEvents = null;

const bodyOf = (ops) => ops.map((op) => (op instanceof RawOp ? op.json : JSON.stringify(op))).join(',');

// ---------------------------------------------------------------------------
// Windows.

/** The window whose UI is being built, for useWindowSize and friends. */
let currentWindow = null;
/** The window whose event is being handled, for showAlert. */
let handlerWindow = null;
const windows = new Map();

function withWindow(win, f) {
  const previous = currentWindow;
  currentWindow = win;
  buildDepth++;
  try {
    return f();
  } finally {
    buildDepth--;
    currentWindow = previous;
  }
}

function needWindow(what) {
  if (!currentWindow) {
    throw new Error(`${what}() must be called while building UI (inside the run() root or a Dyn builder)`);
  }
  return currentWindow;
}

function windowOptions(o) {
  const w = { ...WINDOW_DEFAULT, title: o.title };
  if (o.width !== undefined) w.width = num(o.width, 'width');
  if (o.height !== undefined) w.height = num(o.height, 'height');
  if (o.minWidth !== undefined) w.min_width = num(o.minWidth, 'minWidth');
  if (o.minHeight !== undefined) w.min_height = num(o.minHeight, 'minHeight');
  if (o.titlebarTransparent !== undefined) w.titlebar_transparent = !!o.titlebarTransparent;
  if (o.movableByBackground !== undefined) w.movable_by_background = !!o.movableByBackground;
  if (o.appearance !== undefined) w.appearance = wireEnum('WindowAppearance', o.appearance, 'appearance');
  if (o.background !== undefined) {
    w.background =
      o.background && typeof o.background === 'object' && 'solid' in o.background
        ? { Solid: wireColor(o.background.solid) }
        : wireEnum('WindowBackground', o.background, 'window background');
  }
  if (o.style !== undefined) w.style = wireEnum('WindowStyle', o.style, 'window style');
  if (o.subtitle !== undefined) w.subtitle = String(o.subtitle);
  if (o.autosave !== undefined) w.autosave = String(o.autosave);
  if (o.activation !== undefined) w.activation = wireEnum('WindowActivation', o.activation, 'activation');
  if (o.controls !== undefined) {
    w.controls = { ...w.controls };
    for (const [name, on] of Object.entries(o.controls)) {
      if (!(name in w.controls)) {
        throw new ViewError(`unknown window control '${name}': expected ${Object.keys(w.controls).join(', ')}`);
      }
      w.controls[name] = !!on;
    }
  }
  if (o.placement !== undefined) {
    w.placement =
      o.placement && typeof o.placement === 'object' && 'x' in o.placement
        ? { At: { x: num(o.placement.x, 'placement x'), y: num(o.placement.y, 'placement y') } }
        : wireEnum('WindowPlacement', o.placement, 'placement');
  }
  return w;
}

/** Make the window of `options`, and declare its commands: those of every
 *  window are known before the views of any are built. */
function createWindow(options) {
  const win = makeWindow(options);
  declareCommands(win, options);
  return win;
}

function declareCommands(win, options) {
  win.scope.run(() => withWindow(win, () => shell.declareCommands(win, options.commands)));
}

/** The title as the window shows it. */
const shownTitle = (win, title) => (dev === null ? title : dev.title(win, title));

function makeWindow(options) {
  const id = nextWindow++;
  const opts = windowOptions(options);
  const win = {
    id,
    open: true,
    scope: createReactiveScope(),
    size: createSignal({ width: opts.width, height: opts.height }),
    appearance: createSignal('light'),
    onCloseRequested: options.onCloseRequested,
    rootNode: null,
    afterOpen: [], // what the window's builder asked of the window itself
  };
  win.handle = new WindowHandle(win);
  windows.set(id, win);
  return win;
}

/** The view that `root` gives. */
function buildRoot(root) {
  const out = root();
  if (out && typeof out.then === 'function') {
    throw new Error('got a Promise instead of a view: the run() root must return the view itself, not an async function');
  }
  return toView(out);
}

function openWindow(win, options, root) {
  buildApart(win.scope, win, () => {
    let view = null;
    try {
      view = dev === null ? buildRoot(root) : dev.root(win, () => buildRoot(root));
    } catch (e) {
      report('error while building the UI root', e);
    }
    showWindow(win, options, view);
  });
}

/** Whether `view` is a component, a scope round one too: one round a plain view
 *  is laid out as that is. */
function isRoot(view) {
  if (view instanceof V && view.outside) return true;
  if (!(view instanceof Component)) return false;
  const plain = (child) => child instanceof V || (child instanceof Component && !isRoot(child));
  return !passes(view) || ![...view.slots.values()].flat().some(plain);
}

/** Open the window with `view` in it, or empty; in its scope. */
function showWindow(win, options, view) {
  const { id } = win;
  if (isRoot(view)) {
    // A component is the window's root itself: the core fills the
    // window with it, as it does for a Rust component.
    win.rootNode = mountDetached(view, win);
  } else {
    // The root is a column, as for a Rust window; the view goes in it.
    win.rootNode = mountDetached(new V('column'), win);
    if (view) reconcile(win.rootNode, [fillWindow(view)], win);
  }
  const wire = windowOptions(options);
  wire.title = shownTitle(win, wire.title);
  emit({ OpenWindow: { window: id, options: wire, root: win.rootNode.id } });
  if (options.theme !== undefined) followTheme(win, options.theme);
  shell.declareToolbar(win, options.toolbar);
  opened(win);
}

function followTheme(win, value) {
  track(value, wireTheme, (theme) => emit({ SetTheme: { target: { Window: win.id }, theme } }));
}

/** Do what the window's builder asked of the window itself. */
function opened(win) {
  const { afterOpen } = win;
  win.afterOpen = null;
  for (const show of afterOpen) show();
}

/** What an app does with an open window: see {@link useWindow}. */
class WindowHandle {
  constructor(win, by = null) {
    this._win = win;
    this._by = by; // in dev mode: the version of the code that has it
  }
  /** Whether the window is still open. What follows does nothing once it is not. */
  get isOpen() {
    return this._win.open;
  }
  setTitle(title) {
    const text = String(title);
    this._send('setTitle', (window) => ({ SetWindowTitle: { window, title: shownTitle(this._win, text) } }));
  }
  setAppearance(appearance) {
    const wire = wireEnum('WindowAppearance', appearance, 'appearance');
    this._send('setAppearance', (window) => ({ SetWindowAppearance: { window, appearance: wire } }));
  }
  /** Bring the window to the front and give it the keyboard. */
  focus() {
    this._send('focus', (window) => ({ FocusWindow: { window } }));
  }
  /** While its UI is being built the window is not there yet. */
  _send(what, op) {
    const win = this._win;
    const send = () => {
      if (win.afterOpen) win.afterOpen.push(send);
      else if (win.open) emit(op(win.id));
    };
    act(`WindowHandle.${what}()`, this._by, send);
  }
}

/** The window being built. Call it while building UI and keep the handle. */
export function useWindow() {
  const win = needWindow('useWindow');
  if (dev !== null) {
    const by = dev.asking();
    if (win.handle._by !== by) win.handle = dev.remembers(new WindowHandle(win, by));
  }
  return win.handle;
}

/**
 * Make a window's root view fill the window, as Rust's `fill_window` does
 * (DESIGN_SYSTEM.md §6.3). The window root is a column pinned to the
 * window's content size. A column-like root view (Column, Scroll, Surface)
 * grows along it unless the app gave it a height or a grow factor of its
 * own (one that fills by default grows with a height too), so its `justify`, Spacers and growing children act on the whole
 * window. A Row or a single control keeps its content height. The rule
 * passes through a Dyn (its host column fills, and so does every view it
 * builds) and a scope, which has the layout of its content; a keyed List at the root is several siblings, which stack.
 */
function fillWindow(view) {
  if (view.kind === 'column' || view.kind === 'scroll' || view.kind === 'surface') {
    return filled(view);
  }
  if (view.kind === 'dyn') {
    const copy = filled(view);
    const build = view.builder;
    // Anything that is not a view is left to the Dyn's own error report.
    copy.builder = () => fillIfView(build());
    return copy;
  }
  if (passes(view)) {
    const copy = Object.assign(Object.create(Object.getPrototypeOf(view)), view);
    const filling = (out) => (Array.isArray(out) ? out.map(fillIfView) : fillIfView(out));
    copy.slots = new Map();
    for (const [name, given] of view.slots) copy.slots.set(name, typeof given === 'function' ? () => filling(given()) : filling(given));
    return copy;
  }
  // A component that holds others is a column to its parent, as in Rust,
  // except those laid out along a row, and those that take no layout.
  if (view instanceof Component && view.spec.hasLayout && view.spec.slots.some((s) => !s.aside) && !ROW_COMPONENTS.has(view.spec.name)) {
    return filled(view);
  }
  if (fillsByDefault(view) && (view.style.height !== undefined || view.layout.has('height'))) return filled(view);
  return view;
}

/** The components that fill the space left along their parent, and the props that
 *  have them take their own size instead: `crate::style::Fills` in the core. */
const FILLING = { CellGrid: ['columns', 'rows'], List: ['sizing', 'maxVisibleRows'], LogView: [], NavigationSplit: [], SplitView: [], Table: [], WebView: [] };

function fillsByDefault(view) {
  if (view.kind === 'scroll' || view.spec?.name === 'Scroll') return true;
  if (!(view instanceof Component) || !Object.hasOwn(FILLING, view.spec.name)) return false;
  return !FILLING[view.spec.name].some((name) => view.values.has(name));
}

const fillIfView = (out) => (out instanceof V || out instanceof Component ? fillWindow(out) : out);

const ROW_COMPONENTS = new Set(['HStack', 'StatusBar']);

/**
 * A copy of `view` that fills the window. The app's view is left as it
 * was, so a view used as a root and again elsewhere lays out there as a
 * fresh one.
 */
function filled(view) {
  const copy = Object.assign(Object.create(Object.getPrototypeOf(view)), view);
  copy.style = Object.assign({}, view.style);
  if (fillsByDefault(view)) copy.style.flex_grow ??= 1;
  fill(copy.style);
  return copy;
}

function fill(style) {
  if (style.height !== undefined && style.height !== 'Auto') return;
  // An app's own grow factor is kept.
  if (!style.flex_grow) style.flex_grow = 1;
  // Exactly the window's height, not at least its content's: taller content
  // overflows as its `justify` says instead of stretching the root.
  if (style.min_height === undefined || style.min_height === 'Auto') style.min_height = { Px: 0 };
}

function closeWindow(win) {
  if (!win.open) return;
  disposeWindow(win);
  emit({ CloseWindow: { window: win.id } });
  if (windows.size === 0) {
    shell.settleRequests(() => true); // the app's own: it ends here
    flushOps();
    shell.clear();
    live = false;
    host().teardown();
  }
}

/**
 * Dev mode: what `win` is for the app goes on as another window of the core,
 * with the size that `options` give it. Returns the one that is open, for
 * `closeWindow`.
 */
function moveWindow(win, options) {
  const was = { ...win };
  windows.set(was.id, was);
  win.id = nextWindow++;
  windows.set(win.id, win);
  const { width, height } = windowOptions(options);
  win.size.set({ width, height });
  win.rootNode = null;
  win.kept = undefined;
  win.toolbar = undefined;
  return was;
}

/** Forget a window and dispose its scope, running its cleanups. */
function disposeWindow(win) {
  win.open = false;
  windows.delete(win.id);
  shell.settleRequests((request) => request.win === win);
  if (win.rootNode) forget(win.rootNode);
  if (win.kept) dispose(win.kept, 'a window');
  dispose(win.scope, 'a window');
  if (dev !== null) dev.closed(win);
}

function dispose(scope, what) {
  try {
    scope.dispose();
  } catch (e) {
    report(`error while closing ${what}`, e);
  }
}

/**
 * The app ended with windows still open: the host dropped it, or its
 * backend returned. Each window's cleanups run and its scope is disposed,
 * as for an explicit close. No ops are sent: the core is going away.
 */
function stop() {
  live = false;
  downloads.clear();
  // An app dropped before it ran still holds its root builders, and with
  // them whatever they captured.
  declared.length = 0;
  for (const win of [...windows.values()]) disposeWindow(win);
  shell.settleRequests(() => true);
  shell.clear();
  beforeNextFlush.clear();
  others.clear();
  repaired.clear();
  kept.clear();
  pending = [];
}

/**
 * The window's content size as a reactive `{ get(): { width, height } }`.
 * Call it while building UI and keep the handle.
 */
export function useWindowSize() {
  const win = needWindow('useWindowSize');
  return { get: () => win.size.get(), peek: () => win.size.peek() };
}

const BP = schema.breakpoints;
function breakpointOf(width) {
  return width < BP.medium ? 'compact' : width < BP.expanded ? 'medium' : 'expanded';
}

/**
 * The window's breakpoint ('compact' | 'medium' | 'expanded'), changing
 * only when the breakpoint does. Call it while building UI.
 */
export function useBreakpoint() {
  const win = needWindow('useBreakpoint');
  return createComputed(() => breakpointOf(win.size.get().width));
}

/**
 * Register a font file under `family`, for `fontFamily(family)`. `source`
 * is the file's path (a relative one is relative to the app's entry module
 * under `alu run`) or its bytes (a Uint8Array or ArrayBuffer). Call it at
 * any time: text already using the family is laid out again in it. A
 * family that is never registered draws in the system font. Problems with
 * the file (unreadable, not OpenType) are reported, and the family keeps
 * its other faces. `options.figures` overrides whether the face has
 * tabular digits ('tabular') or not ('proportional'); by default a face
 * whose name has the word "Tnum" in it does.
 */
export function registerFont(family, source, options = {}) {
  if (typeof family !== 'string' || family.trim() === '') {
    throw new TypeError('registerFont(): family must be a non-empty string');
  }
  let wire;
  if (typeof source === 'string') {
    // Hosts that know the entry module resolve a relative path against it
    // (`alu run` does so natively).
    const h = host();
    wire = { Path: { Utf8: typeof h.resolvePath === 'function' ? h.resolvePath(source) : source } };
  } else if (source instanceof Uint8Array || source instanceof ArrayBuffer) {
    wire = { Bytes: Array.from(source instanceof ArrayBuffer ? new Uint8Array(source) : source) };
  } else {
    throw new TypeError('registerFont(): source must be a path or the font\'s bytes (Uint8Array, ArrayBuffer)');
  }
  let figures = null;
  if (options && options.figures !== undefined) {
    try {
      figures = wireEnum('Figures', options.figures, 'figures');
    } catch (e) {
      throw e instanceof ViewError ? new TypeError(`registerFont(): ${e.message}`) : e;
    }
  }
  // A batch of its own, after what is already queued: a font the core
  // refuses (an unreadable file) is reported without dropping other ops. It
  // has no number, so that nothing waits for the answer.
  const send = () => {
    flushOps(true);
    host().send(JSON.stringify([{ RegisterFont: { family, source: wire, figures } }]));
  };
  act('registerFont()', null, send);
}

// ---------------------------------------------------------------------------
// What the backend can do.

/** By API name, once the host has said. */
const backend = createSignal(null);
let backendJson = '';

function setCapabilities(json) {
  if (json === backendJson) return;
  backendJson = json;
  const wire = JSON.parse(json);
  backend.set(Object.fromEntries(schema.capabilities.map((name) => [camel(name), !!wire[name]])));
}

/**
 * What the platform's backend can do, by name: `capabilities.cellGrid`.
 * Known from the first render on. Reading one in a closure follows it, in
 * case the backend finds out more once it has started.
 */
export const capabilities = Object.freeze(
  Object.defineProperties(
    {},
    Object.fromEntries(
      schema.capabilities.map((name) => [
        camel(name),
        {
          enumerable: true,
          get() {
            const known = backend.get();
            if (!known) throw new Error('capabilities: not known yet; read them once the app runs (inside the run() root, say)');
            return known[camel(name)];
          },
        },
      ]),
    ),
  ),
);

/** The window's appearance ('light' | 'dark'). Call it while building UI. */
export function useAppearance() {
  const win = needWindow('useAppearance');
  return { get: () => win.appearance.get(), peek: () => win.appearance.peek() };
}

// ---------------------------------------------------------------------------
// Views. A view is a description (`V`); mounting turns it into a node.

const KINDS = {
  column: 'Column',
  row: 'Row',
  spacer: 'Spacer',
  text: 'Label',
  button: 'Button',
  textInput: 'TextInput',
  checkbox: 'Checkbox',
  slider: 'Slider',
  scroll: 'Scroll',
  textArea: 'TextArea',
  image: 'Image',
  progressBar: 'ProgressBar',
  select: 'Select',
  switch: 'Switch',
  radioGroup: 'RadioGroup',
  numberInput: 'NumberInput',
  divider: 'Divider',
  surface: 'Surface',
  secureInput: 'SecureInput',
  shape: 'Shape',
  // Hosts of a reactive subtree: a virtual column, as in the Rust API.
  dyn: 'Column',
  keyed: 'Column',
};

const EDITABLE = new Set(['textInput', 'textArea', 'secureInput']);

// Layout-only views: the core lays them out but draws nothing for them, so
// a prop other than Hidden, or a handler, would do nothing. As in the Rust
// API they take neither; a Surface is the container that can.
const NO_TARGET = new Set(['column', 'row', 'spacer', 'dyn', 'keyed']);
const NO_TARGET_NAMES = { column: 'Column', row: 'Row', spacer: 'Spacer', dyn: 'Dyn', keyed: 'List' };

function noTarget(view, what) {
  return new ViewError(
    `${what} has no effect on a ${NO_TARGET_NAMES[view.kind]}, which draws nothing: wrap it in a Surface`,
  );
}

/** Handler slots: the event mask bit and the API name used in reports. */
const SLOTS = {
  click: [MASK.CLICKED, 'onClick'],
  input: [MASK.TEXT, 'onInput'],
  submit: [MASK.SUBMITTED, 'onSubmit'],
  toggle: [MASK.TOGGLED, 'onToggle'],
  change: [MASK.VALUE, 'onChange'],
  select: [MASK.SELECTION, 'onSelect'],
  hover: [MASK.HOVER, 'onHover'],
  focus: [MASK.FOCUS, 'onFocus'],
  keyDown: [MASK.KEY_DOWN, 'onKeyDown'],
  pointer: [MASK.POINTER, 'onPointer'],
  adjust: [MASK.VALUE, 'onAdjust'],
};

class V {
  constructor(kind) {
    this.kind = kind;
    // Style fields set by the app (wire field names), applied over the
    // default style.
    this.style = {};
    // Props by wire name: { value, convert }, where a function value is
    // reactive and `convert` maps the app's value to the wire payload.
    this.props = new Map();
    // `on` holds the composed handlers; user handlers and bind()
    // writebacks are tracked separately so neither clobbers the other.
    this.on = {};
    this._user = {};
    this._writeback = {};
    this.menu = undefined;
    this.children = [];
  }

  _compose(slot) {
    if (NO_TARGET.has(this.kind)) throw noTarget(this, `${SLOTS[slot][1]}()`);
    const user = this._user[slot];
    const writeback = this._writeback[slot];
    // The writeback runs first, so a handler that reads the bound signal
    // sees the new value (the Rust core's order).
    if (user && writeback) {
      this.on[slot] = (v) => {
        writeback(v);
        user(v);
      };
    } else {
      this.on[slot] = user || writeback;
    }
  }

  _set(name, value, convert, raw = false) {
    if (!raw && name !== 'Hidden' && NO_TARGET.has(this.kind)) {
      throw noTarget(this, `${__coverage.props[name]}()`);
    }
    if (typeof value !== 'function') value = convert(value); // validate now
    else value = { reactive: value, convert };
    this.props.set(name, value);
    return this;
  }

  /** Set a prop by its wire name and payload (the escape hatch). */
  prop(name, value) {
    if (!schema.props.includes(name)) throw new ViewError(`unknown prop '${name}'`);
    return this._set(name, value, (v) => v, true);
  }

  // ---- layout ---------------------------------------------------------
  padding(p) { this.style.padding = edges(p); return this; }
  margin(m) { this.style.margin = edges(m); return this; }
  gap(g) { this.style.gap = num(g, 'gap'); return this; }
  width(n) { this.style.width = dim(n); return this; }
  height(n) { this.style.height = dim(n); return this; }
  minWidth(n) { this.style.min_width = dim(n); return this; }
  minHeight(n) { this.style.min_height = dim(n); return this; }
  maxWidth(n) { this.style.max_width = dim(n); return this; }
  maxHeight(n) { this.style.max_height = dim(n); return this; }
  grow(n = 1) { this.style.flex_grow = num(n, 'grow'); return this; }
  shrink(n) { this.style.flex_shrink = num(n, 'shrink'); return this; }
  align(a) { this.style.align_items = wireEnum('WireAlign', a, 'alignment'); return this; }
  justify(j) { this.style.justify_content = wireEnum('WireJustify', j, 'justification'); return this; }
  alignSelf(a) { this.style.align_self = wireEnum('WireAlign', a, 'alignment'); return this; }

  // ---- text -----------------------------------------------------------
  fontSize(n) {
    if (typeof n !== 'function') this.style.font_size = num(n, 'fontSize');
    return this._set('FontSize', n, (v) => num(v, 'fontSize'));
  }
  bold(b = true) {
    if (typeof b !== 'function') this.style.bold = !!b;
    return this._set('Bold', b, (v) => !!v);
  }
  color(c) {
    const set = this._set('TextColor', c, (v) => (v === null ? null : wireColor(v)));
    const p = this.props.get('TextColor');
    if (p && p.Rgba) this.style.text_color = p.Rgba;
    return set;
  }
  wrap(w = true) {
    if (typeof w !== 'function') this.style.wrap = !!w;
    return this._set('Wrap', w, (v) => !!v);
  }
  textAlign(a) {
    const set = this._set('Align', a, (v) => wireEnum('TextAlign', v, 'text alignment'));
    const p = this.props.get('Align');
    if (typeof p === 'string') this.style.text_align = p;
    return set;
  }
  fontFamily(f) {
    const set = this._set('FontFamily', f, wireFamily);
    const p = this.props.get('FontFamily');
    if (typeof p === 'string') this.style.font_family = p;
    return set;
  }
  figures(f) { return this._set('Figures', f, (v) => wireEnum('Figures', v, 'figures')); }
  lineLimit(n) { return this._set('LineLimit', n, (v) => num(v, 'lineLimit')); }
  truncation(t) { return this._set('Truncation', t, (v) => wireEnum('Truncation', v, 'truncation')); }
  selectable(b = true) { return this._set('Selectable', b, (v) => !!v); }

  // ---- widget props ---------------------------------------------------
  text(f) {
    if (EDITABLE.has(this.kind)) return this._controlled(f);
    return this._set('Text', f, String);
  }
  placeholder(s) { return this._set('Placeholder', s, String); }
  borderless(b = true) { return this._set('Borderless', b, (v) => !!v); }
  scrollBars(b) { return this._set('ScrollBars', b, (v) => wireEnum('ScrollBars', v, 'scroll bars')); }
  tabKey(t) { return this._set('TextTabKey', t, (v) => wireEnum('TextTabKey', v, 'Tab key')); }
  checked(f) { return this._set('Checked', f, (v) => !!v); }
  value(f) {
    if (EDITABLE.has(this.kind)) return this._controlled(f);
    return this._set('Value', f, (v) => num(v, 'value'));
  }
  enabled(f) { return this._set('Enabled', f, (v) => !!v); }
  range(min, max) {
    num(min, 'range min');
    num(max, 'range max');
    return this._set('Range', { min, max }, (v) => v);
  }
  indeterminate(f) { return this._set('Indeterminate', f, (v) => !!v); }
  selected(f) { return this._set('Selected', f, (v) => num(v, 'selected')); }
  items(f) { return this._set('Items', f, (v) => Array.from(v, String)); }
  step(n) { return this._set('Step', n, (v) => num(v, 'step')); }
  src(f) { return this._set('Source', f, String); }
  symbol(name) { return this._set('Symbol', name, String); }
  tint(c) { return this._set('ImageTint', c, wireColor); }
  fit(mode) { return this._set('Fit', mode, (v) => wireEnum('ImageFit', v, 'image fit')); }
  role(r) { return this._set('ButtonRole', r, (v) => wireEnum('ButtonRole', v, 'button role')); }
  buttonStyle(s) { return this._set('ButtonStyle', s, (v) => wireEnum('ButtonStyle', v, 'button style')); }
  controlSize(s) {
    const set = this._set('ControlSize', s, (v) => wireEnum('ControlSize', v, 'control size'));
    const p = this.props.get('ControlSize');
    if (typeof p === 'string') this.style.control_size = p;
    return set;
  }
  keyEquivalent(key, modifiers) {
    return this._set('KeyEquivalent', { key: wireKey(key), modifiers: modifierBits(modifiers) }, (v) => v);
  }

  // ---- surfaces and the visual layer ------------------------------------
  background(c) { return this._set('Background', c, wireColor); }
  borderColor(c) { return this._set('BorderColor', c, wireColor); }
  borderWidth(n) { return this._set('BorderWidth', n, (v) => num(v, 'borderWidth')); }
  cornerRadius(n) {
    this.props.delete('CornerRadii');
    return this._set('CornerRadius', n, (v) => num(v, 'cornerRadius'));
  }
  cornerRadii(r) {
    this.props.delete('CornerRadius');
    return this._set('CornerRadii', r, (v) => ({
      top_left: v.topLeft || 0,
      top_right: v.topRight || 0,
      bottom_right: v.bottomRight || 0,
      bottom_left: v.bottomLeft || 0,
    }));
  }
  material(m) {
    return this._set('Material', m, (v) => (v === null ? null : wireEnum('Material', v, 'material')));
  }
  shadow(s) {
    return this._set('Shadow', s, (v) =>
      v === null
        ? null
        : { color: wireColor(v.color), offset_x: v.x || 0, offset_y: v.y || 0, blur: v.blur || 0 },
    );
  }
  opacity(n) { return this._set('Opacity', n, (v) => num(v, 'opacity')); }
  clickable(b = true) { return this._set('Clickable', b, (v) => !!v); }
  hoverable(b = true) { return this._set('Hoverable', b, (v) => !!v); }
  focusable(b = true) { return this._set('Focusable', b, (v) => !!v); }
  focusRing(r) { return this._set('FocusRing', r, (v) => wireEnum('FocusRingVisibility', v, 'focus ring')); }
  cursor(c) { return this._set('Cursor', c, (v) => wireEnum('CursorKind', v, 'cursor')); }
  pointerEvents(m) {
    return this._set('PointerEvents', m, (v) => (v.press ? 1 : 0) | (v.drag ? 2 : 0) | (v.hover ? 4 : 0));
  }
  contextMenu(menu = true) {
    if (typeof menu === 'boolean') return this._set('ContextMenu', menu, (v) => !!v);
    if (NO_TARGET.has(this.kind)) throw noTarget(this, 'contextMenu()');
    this.menu = menu;
    return this;
  }
  path(p) { return this._set('Path', p, shapePath); }
  fill(c) { return this._set('Fill', c, (v) => (v === null ? null : wireColor(v))); }
  gradient(g) { return this._set('Gradient', g, (v) => (v === null ? null : linearGradient(v))); }
  stroke(s) {
    return this._set('Stroke', s, (v) =>
      v === null
        ? null
        : {
            color: wireColor(v.color),
            width: num(v.width, 'stroke width'),
            cap: wireEnum('LineCap', v.cap || 'butt', 'line cap'),
            join: wireEnum('LineJoin', v.join || 'miter', 'line join'),
          },
    );
  }

  // ---- presentation and accessibility -----------------------------------
  hidden(b = true) { return this._set('Hidden', b, (v) => !!v); }
  tooltip(s) { return this._set('Tooltip', s, String); }
  accessibilityLabel(s) { return this._set('AccessibilityLabel', s, String); }
  accessibilityHelp(s) { return this._set('AccessibilityHelp', s, String); }
  accessibilityRole(r) {
    return this._set('AccessibilityRole', r, (v) => wireEnum('AccessibilityRole', v, 'accessibility role'));
  }
  accessibilityHidden(b = true) { return this._set('AccessibilityHidden', b, (v) => !!v); }
  testId(s) { return this._set('AccessibilityIdentifier', s, String); }
  accessibilitySelected(b = true) { return this._set('AccessibilitySelected', b, (v) => !!v); }
  accessibilityRange(r) {
    if (this.kind !== 'surface') throw new ViewError(`accessibilityRange() is for Surface, not ${this.kind}`);
    return this._set('AccessibilityRange', r, (v) =>
      v === null
        ? null
        : {
            value: num(v.value, 'value'),
            min: num(v.min, 'min'),
            max: num(v.max, 'max'),
            step: num(v.step === undefined ? 1 : v.step, 'step'),
            text: v.text === undefined ? '' : String(v.text),
          },
    );
  }
  accessibilityRequired(b = true) { return this._set('AccessibilityRequired', b, (v) => !!v); }

  // ---- text (WS-1 Phase D) ----------------------------------------------
  // The core lowers these for a backend without the capability: a numeric
  // weight becomes bold or regular, and a line height is dropped.
  fontWeight(n) {
    if (this.kind !== 'text') throw new ViewError(`fontWeight() is for Text, not ${this.kind}`);
    return this._set('FontWeight', n, (v) => {
      const w = num(v, 'fontWeight');
      if (!Number.isInteger(w) || w < 1 || w > 1000) {
        throw new ViewError(`invalid fontWeight ${v}: expected a whole number from 1 to 1000`);
      }
      return w;
    });
  }
  lineHeight(n) {
    if (this.kind !== 'text') throw new ViewError(`lineHeight() is for Text, not ${this.kind}`);
    return this._set('LineHeight', n, (v) => {
      if (v === null) return null;
      const m = num(v, 'lineHeight');
      if (!(m > 0)) throw new ViewError(`invalid lineHeight ${v}: expected a positive multiple`);
      return m;
    });
  }

  /** A controlled text input: programmatic writes echo the edit seq. */
  _controlled(f) {
    this.controlled = typeof f === 'function' ? f : () => f;
    return this;
  }

  /**
   * Two-way binding. TextInput/TextArea/SecureInput ↔ Signal<string>,
   * Checkbox/Switch ↔ Signal<boolean>, Slider/NumberInput ↔ Signal<number>,
   * Select/RadioGroup ↔ Signal<number> (the selected index).
   */
  bind(sig) {
    if (EDITABLE.has(this.kind)) {
      this._controlled(() => sig.get());
      this._writeback.input = (t) => sig.set(t);
      this._compose('input');
    } else if (this.kind === 'checkbox' || this.kind === 'switch') {
      this.checked(() => sig.get());
      this._writeback.toggle = (v) => sig.set(v);
      this._compose('toggle');
    } else if (this.kind === 'slider' || this.kind === 'numberInput') {
      this.value(() => sig.get());
      this._writeback.change = (v) => sig.set(v);
      this._compose('change');
    } else if (this.kind === 'select' || this.kind === 'radioGroup') {
      this.selected(() => sig.get());
      this._writeback.select = (i) => sig.set(i);
      this._compose('select');
    } else {
      throw new TypeError(`bind() is not supported on ${this.kind}`);
    }
    return this;
  }

  // ---- handlers -------------------------------------------------------
  onClick(f) { this._user.click = f; this._compose('click'); return this; }
  onInput(f) { this._user.input = f; this._compose('input'); return this; }
  onSubmit(f) { this._user.submit = f; this._compose('submit'); return this; }
  onToggle(f) { this._user.toggle = f; this._compose('toggle'); return this; }
  onChange(f) { this._user.change = f; this._compose('change'); return this; }
  onSelect(f) { this._user.select = f; this._compose('select'); return this; }
  onHover(f) { this._user.hover = f; this._compose('hover'); return this; }
  onFocus(f) { this._user.focus = f; this._compose('focus'); return this; }
  onKeyDown(f) { this._user.keyDown = f; this._compose('keyDown'); return this; }
  /** Presses and drags, unless pointerEvents() asks for others. */
  onPointer(f) {
    if (this.kind !== 'surface' && this.kind !== 'shape') {
      throw new ViewError(`onPointer() is for Surface and Shape, not ${this.kind}`);
    }
    if (!this.props.has('PointerEvents')) this.pointerEvents({ press: true, drag: true });
    this._user.pointer = f;
    this._compose('pointer');
    return this;
  }
  onAdjust(f) { this._user.adjust = f; this._compose('adjust'); return this; }
}

// ---------------------------------------------------------------------------
// Shapes.

/** How many numbers each path command takes. */
const PATH_ARGS = { M: 2, L: 2, H: 1, V: 1, Q: 4, C: 6, Z: 0 };

/** `{ viewBox: [width, height], d, fillRule }` on the wire. */
function shapePath(p) {
  if (!p || !Array.isArray(p.viewBox) || p.viewBox.length !== 2 || typeof p.d !== 'string') {
    throw new ViewError(`invalid path ${JSON.stringify(p)}: expected { viewBox: [width, height], d: 'M 0 0 L 8 8' }`);
  }
  const [width, height] = p.viewBox.map((n) => num(n, 'viewBox'));
  return {
    view_box: { width, height },
    commands: pathCommands(p.d),
    fill_rule: wireEnum('FillRule', p.fillRule === undefined ? 'nonZero' : p.fillRule, 'fill rule'),
  };
}

/** The commands of an SVG path: M, L, H, V, Q, C and Z, absolute or not. */
function pathCommands(d) {
  const tokens = d.match(/[a-zA-Z]|[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?|[^\s,]/g) || [];
  const out = [];
  let x = 0;
  let y = 0;
  let start = [0, 0];
  let i = 0;
  while (i < tokens.length) {
    let letter = tokens[i++];
    let command = letter.toUpperCase();
    if (!(command in PATH_ARGS)) throw new ViewError(`invalid path '${d}': '${letter}' is none of ${Object.keys(PATH_ARGS).join(', ')}`);
    do {
      const relative = letter !== command;
      const n = tokens.slice(i, i + PATH_ARGS[command]).map(Number);
      if (n.length < PATH_ARGS[command] || n.some(Number.isNaN)) {
        throw new ViewError(`invalid path '${d}': '${letter}' takes ${PATH_ARGS[command]} numbers`);
      }
      i += n.length;
      if (relative && command === 'V') n[0] += y;
      else if (relative) for (let k = 0; k < n.length; k++) n[k] += k % 2 === 0 ? x : y;
      if (command === 'Z') {
        out.push('Close');
        [x, y] = start;
        break;
      }
      if (command === 'H') x = n[0];
      else if (command === 'V') y = n[0];
      else [x, y] = n.slice(-2);
      if (command === 'M') {
        out.push({ MoveTo: { x, y } });
        start = [x, y];
        // More pairs after a move are lines.
        command = 'L';
        letter = relative ? 'l' : 'L';
      } else if (command === 'Q') out.push({ QuadTo: { cx: n[0], cy: n[1], x, y } });
      else if (command === 'C') out.push({ CubicTo: { c1x: n[0], c1y: n[1], c2x: n[2], c2y: n[3], x, y } });
      else out.push({ LineTo: { x, y } });
    } while (i < tokens.length && !/[a-zA-Z]/.test(tokens[i]));
  }
  return out;
}

/** `{ from: [x, y], to: [x, y], stops: [[offset, color]] }`, in parts of the shape. */
function linearGradient(g) {
  const point = (p, name, normal) => {
    if (p === undefined) return normal;
    if (!Array.isArray(p) || p.length !== 2) throw new ViewError(`a gradient's '${name}' is [x, y], from 0 to 1`);
    return p.map((n) => num(n, name));
  };
  if (!g || !Array.isArray(g.stops) || g.stops.length === 0) throw new ViewError("a gradient needs 'stops': [[0, '#ffffff'], [1, '#000000']]");
  return {
    from: point(g.from, 'from', [0, 0]),
    to: point(g.to, 'to', [0, 1]),
    stops: g.stops.map(([offset, color]) => ({ offset: num(offset, 'offset'), color: rgba(color) })),
  };
}

/** A view child: a view, or a bare string (a Text). */
function toView(child) {
  if (child instanceof V || child instanceof Component) return child;
  if (typeof child === 'string') return Text(child);
  if (child && typeof child === 'object' && typeof child.kind === 'string') {
    throw new ViewError(`unknown view kind '${child.kind}'`);
  }
  throw new ViewError(`expected a view, got ${child === null ? 'null' : typeof child}`);
}

function container(kind, children) {
  const v = new V(kind);
  v.children = children.map(toView);
  return v;
}

/** Vertical stack. Children may be views or bare strings (become Text). */
export function Column(...children) { return container('column', children); }

/** Horizontal stack. Children may be views or bare strings (become Text). */
export function Row(...children) { return container('row', children); }

/**
 * A styled container: background, border, corner radius, material, shadow,
 * and click and hover handling. Lays its children out like a Column.
 */
export function Surface(...children) { return container('surface', children); }

/** Static text, or reactive text when given a `() => string` closure. */
export function Text(text) { return new V('text').text(text); }

/** Push button. The label may be a string or a reactive `() => string`. */
export function Button(label) { return new V('button').text(label); }

/** Single-line text entry. Pair with `.bind(signal)` or `.onInput(f)`. */
export function TextInput() { return new V('textInput'); }

/** Single-line text entry that hides what is typed. */
export function SecureInput() { return new V('secureInput'); }

/** Multi-line text entry. Pair with `.bind(signal)` or `.onInput(f)`. */
export function TextArea() { return new V('textArea'); }

/** Checkbox with a built-in label. */
export function Checkbox(label) { return new V('checkbox').text(label); }

/** Horizontal slider over `[min, max]`. */
export function Slider(min, max) { return new V('slider').range(min, max); }

/** Image from a file path (or a reactive `() => string`). */
export function Image(src) { return new V('image').src(src); }

/** Horizontal progress bar, determinate over `[0, 1]` by default. */
export function ProgressBar() { return new V('progressBar'); }

/** Drop-down of exclusive options (an array or a reactive `() => string[]`). */
export function Select(items) { return new V('select').items(items); }

/**
 * An outline drawn in the view's frame, with `fill`, `stroke` or
 * `gradient`: `Shape({ viewBox: [8, 8], d: 'M0 0L8 8' }).stroke(...)`.
 */
export function Shape(path) { return new V('shape').path(path); }

/** Bare on/off toggle switch, with no built-in label. */
export function Switch() { return new V('switch'); }

/** Vertical stack of mutually exclusive radio buttons. */
export function RadioGroup(items) { return new V('radioGroup').items(items); }

/** Editable numeric field with stepper arrows over `[min, max]`. */
export function NumberInput(min, max) { return new V('numberInput').range(min, max); }

/** Thin separator line along the parent stack's main axis. */
export function Divider() { return new V('divider'); }

/** Vertical scrolling viewport around one content view. */
export function Scroll(content) {
  const v = container('scroll', [content]);
  v.style.align_self = 'Stretch';
  return v;
}

/** Flexible empty space that expands to fill the parent's main axis. */
export function Spacer() {
  const v = new V('spacer');
  v.style.flex_grow = 1;
  return v;
}

/** Fixed-size empty space (logical points). */
export function FixedSpacer(size) {
  const v = new V('spacer');
  v.style.width = { Px: num(size, 'size') };
  v.style.height = { Px: size };
  v.style.flex_shrink = 0;
  return v;
}

/**
 * A reactive subtree: `builder` re-runs when signals it reads change. The
 * previous subtree's effects and signals are disposed, and its nodes are
 * patched in place where the new views match (same kind, same props), so
 * native widgets (and the focus and text in them) survive the rebuild.
 */
export function Dyn(builder) {
  if (typeof builder !== 'function') throw new TypeError('Dyn() expects a builder function');
  const v = new V('dyn');
  v.builder = builder;
  return v;
}

/** Conditionally mount a view. Sugar over `Dyn`. */
export function Show(cond, view) {
  return Dyn(() => (cond() ? view() : Column()));
}

/**
 * One view per item of a reactive list, stacked vertically. Without `key`
 * the rows are matched in order. With `key(item, index)`, a row
 * whose key survives keeps its nodes (and native widgets) through
 * insertions, removals and reorders; moved rows are moved, not rebuilt.
 */
export function List(items, render, key) {
  if (!key) return Dyn(() => Column(...items().map((item, i) => render(item, i))));
  const v = new V('keyed');
  v.items = items;
  v.render = render;
  v.keyOf = key; // not `key`, which is what a view goes by among its siblings
  return v;
}

/**
 * Declare a window and its UI. `root` builds the window's view; it runs
 * once, after the module has been evaluated, inside the window's scope.
 * Call at module top level.
 */
export function run(options, root) {
  if (dev === null ? started : !dev.declares()) {
    throw new Error('run() must be called during module evaluation; windows cannot be opened after startup');
  }
  if (!options || typeof options.title !== 'string') {
    throw new TypeError('run(): options.title is required and must be a string');
  }
  if (typeof root !== 'function') throw new TypeError('run(): root must be a function returning a view');
  try {
    windowOptions(options); // validate now, where the stack points at the call
    if (options.theme !== undefined && !isReactive(options.theme)) wireTheme(options.theme);
    if (options.commands !== undefined && !isReactive(options.commands)) shell.lowerCommands(options.commands);
    if (options.toolbar !== undefined && !isReactive(options.toolbar)) shell.lowerToolbar(options.toolbar);
  } catch (e) {
    throw e instanceof ViewError ? new TypeError(`run(): ${e.message}`) : e;
  }
  declared.push({ options, root });
}

// ---------------------------------------------------------------------------
// Components: the core's composite kinds, as `ui.<Kind>(props, ...children)`.
// Everything about a kind (its props and their types, slots, events) is read
// from the schema; ui.js only names the kinds.

const LAYOUT_PROPS = {
  width: ['width', dim],
  height: ['height', dim],
  minWidth: ['min_width', dim],
  minHeight: ['min_height', dim],
  maxWidth: ['max_width', dim],
  maxHeight: ['max_height', dim],
  margin: ['margin', edges],
  grow: ['flex_grow', (v) => (typeof v === 'boolean' ? Number(v) : num(v, 'grow'))],
  shrink: ['flex_shrink', (v) => num(v, 'shrink')],
  alignSelf: ['align_self', (v) => wireEnum('WireAlign', v, 'alignment')],
};
/** And those of a view that lays out its children itself (`BUILDERS`). */
const INNER_LAYOUT = {
  padding: ['padding', edges],
  gap: ['gap', (v) => num(v, 'gap')],
  align: ['align_items', (v) => wireEnum('WireAlign', v, 'alignment')],
  justify: ['justify_content', (v) => wireEnum('WireJustify', v, 'justification')],
};

const specs = new Map();

/** What a component needs to know of its kind, indexed once. */
function specOf(name) {
  let spec = specs.get(name);
  if (spec) return spec;
  if (Object.hasOwn(BUILDERS, name)) {
    specs.set(name, (spec = plainSpec(name)));
    return spec;
  }
  const kind = schema.composites.find((c) => c.name === name);
  if (!kind) throw new Error(`aluminium: the core has no composite kind '${name}'`);
  const props = new Map(kind.props.map((p) => [p.name, p]));
  // The widget props it takes, by API name; its own prop of a name wins.
  const client = new Map(
    kind.clientProps.map((wire) => [schema.clientProps[wire], wire]).filter(([api]) => !props.has(api)),
  );
  // By handler prop: the event it answers.
  // Emptied, a picker reports an empty text, which its `onChange` gets.
  const clears = kind.events.includes('DateChanged') && kind.events.includes('TextChanged');
  const handlers = new Map(
    kind.events
      // onDownload subscribes to both events. Changes go to the listener
      // on that request, leaving the component handler for new requests.
      .filter((e) => schema.handlers[e] && e !== 'DownloadChanged' && !(clears && e === 'TextChanged'))
      .map((e) => [schema.handlers[e].handler, e]),
  );
  const reported = kind.props.filter((p) => p.reportedBy);
  spec = {
    name,
    tag: kind.tag,
    props,
    client,
    handlers,
    slots: kind.slots,
    /** The one slot given as children; every other is a prop. */
    main: kind.slots.length === 1 && !kind.slots[0].aside ? kind.slots[0] : null,
    hasView: kind.clientProps.length > 0,
    hasLayout: kind.outerLayout,
    layout: LAYOUT_PROPS,
    hasMenu: kind.contextMenu,
    clears,
    streams: kind.props.filter((p) => p.stream).map((p) => p.name),
    // The two-way prop each event reports.
    reported: new Map(reported.map((p) => [p.reportedBy, p])),
    // `Selected` carries keys; a kind that keeps one key gives it alone.
    selectsOne: reported.some((p) => p.reportedBy === 'Selected' && p.type !== 'TextList'),
    // An editor's text is written with the edit it answers (`SetText`).
    editor: reported.some((p) => p.reportedBy === 'TextChanged'),
  };
  specs.set(name, spec);
  return spec;
}

// The views that are builders here and components in React (`__renderer` only).
// The core has no composite kind for them, so what one takes is written down
// here: that which the core sends to it (docs/BACKEND_CONTRACT.md). The
// builder's method of a prop checks and converts it.

/** The props of any of them, beside those that a component takes: `[method,
 *  wire name]`, and what the core has where the prop is not given. A prop
 *  without that cannot be taken back: it takes another node. */
const PLAIN_PROPS = {
  contextMenu: ['contextMenu', 'ContextMenu', false], // `true`: the platform's own
  cursor: ['cursor', 'Cursor', 'Default'],
};
const CLEAR = wireColor('#00000000');
/** As `onPointer()` of the builders: presses and drags, unless others are asked for. */
const pressed = (props) => (props.onPointer === undefined || props.pointerEvents !== undefined ? props : { ...props, pointerEvents: { press: true, drag: true } });
const BUILDERS = {
  TextArea: {
    builder: 'textArea',
    props: {
      text: ['text', 'Text', ''],
      enabled: ['enabled', 'Enabled', true],
      borderless: ['borderless', 'Borderless', false],
      scrollBars: ['scrollBars', 'ScrollBars', 'Auto'],
      tabKey: ['tabKey', 'TextTabKey', 'MovesFocus'],
      controlSize: ['controlSize', 'ControlSize'],
      fontSize: ['fontSize', 'FontSize'],
      fontFamily: ['fontFamily', 'FontFamily'],
      figures: ['figures', 'Figures', 'Proportional'],
    },
    events: ['TextChanged', 'FocusChanged'],
  },
  Image: {
    builder: 'image',
    props: {
      src: ['src', 'Source'],
      symbol: ['symbol', 'Symbol'],
      fit: ['fit', 'Fit', 'Contain'],
      tint: ['tint', 'ImageTint'],
      a11yRole: ['accessibilityRole', 'AccessibilityRole'],
    },
    events: [],
    given(props) {
      if ((props.src === undefined) === (props.symbol === undefined)) throw new ViewError("ui.Image() needs a 'src' or a 'symbol', and not both");
      return props;
    },
  },
  Shape: {
    builder: 'shape',
    props: {
      path: ['path', 'Path'],
      fill: ['fill', 'Fill', null],
      stroke: ['stroke', 'Stroke', null],
      gradient: ['gradient', 'Gradient', null],
      opacity: ['opacity', 'Opacity', 1],
      pointerEvents: ['pointerEvents', 'PointerEvents', 0],
    },
    needs: 'path',
    events: ['Pointer'],
    given: pressed,
  },
  Box: {
    builder: 'surface',
    props: {
      background: ['background', 'Background', CLEAR],
      borderColor: ['borderColor', 'BorderColor', CLEAR],
      borderWidth: ['borderWidth', 'BorderWidth', 0],
      // One radius, or one for each corner: they replace each other.
      cornerRadius: [(radius) => (typeof radius === 'object' ? ['cornerRadii', 'CornerRadii'] : ['cornerRadius', 'CornerRadius']), 'CornerRadius', 0],
      material: ['material', 'Material', null],
      shadow: ['shadow', 'Shadow', null],
      opacity: ['opacity', 'Opacity', 1],
      focusable: ['focusable', 'Focusable', false],
      focusRing: ['focusRing', 'FocusRing', 'Platform'],
      pointerEvents: ['pointerEvents', 'PointerEvents', 0],
      a11yRole: ['accessibilityRole', 'AccessibilityRole'],
      a11yRange: ['accessibilityRange', 'AccessibilityRange', null],
    },
    events: ['Clicked', 'Pointer', 'HoverChanged', 'FocusChanged', 'KeyDown', 'AccessibilityAdjusted'],
    slot: { name: 'content', single: false },
    layout: { ...LAYOUT_PROPS, ...INNER_LAYOUT },
    // The core gives a surface that is clicked or takes keys the focus, but not
    // once `focusable` was given and taken back: so it is always said here.
    given(props) {
      const takesKeys = props.focusable === undefined && (props.onInvoke !== undefined || props.onKeyDown !== undefined);
      return pressed(takesKeys ? { ...props, focusable: true } : props);
    },
  },
  Scroll: {
    builder: 'scroll',
    props: { scrollBars: ['scrollBars', 'ScrollBars', 'Auto'] },
    events: [],
    slot: { name: 'content', single: true },
    style: { align_self: 'Stretch' }, // as `Scroll()`: the core has it fill
  },
  // As `Spacer()`, and with a size as `FixedSpacer()`. The platform has nothing for it.
  Spacer: {
    builder: 'spacer',
    props: {},
    events: [],
    given({ size, ...others }) {
      const other = Object.keys(others).find((name) => others[name] !== undefined && name !== 'hidden' && name !== 'key');
      if (other !== undefined) throw new ViewError(`ui.Spacer() has no prop '${other}': it takes a 'size'`);
      return size === undefined ? { ...others, grow: 1 } : { ...others, width: size, height: size, shrink: 0 };
    },
  },
};
/** By event: the handler and the mask bit. */
const EVENTS = {
  ...schema.handlers,
  Clicked: { handler: 'onInvoke', mask: 'CLICKED' },
  HoverChanged: { handler: 'onHover', mask: 'HOVER' },
  FocusChanged: { handler: 'onFocus', mask: 'FOCUS' },
  KeyDown: { handler: 'onKeyDown', mask: 'KEY_DOWN' },
  Pointer: { handler: 'onPointer', mask: 'POINTER' },
  AccessibilityAdjusted: { handler: 'onAdjust', mask: 'VALUE' },
};

function plainSpec(name) {
  const { builder, props: own, events, needs, given, slot, style, layout = LAYOUT_PROPS } = BUILDERS[name];
  const drawn = !NO_TARGET.has(builder);
  const props = new Map();
  for (const [prop, [method, wire, ...unset]] of Object.entries({ ...own, ...(drawn && PLAIN_PROPS) })) {
    const convert = (value, what) => {
      if (prop === 'text') return { Text: value === null ? '' : String(value) };
      if (value === null && unset[0] !== null) throw new ViewError(`${what} must not be null`);
      const [by, as] = typeof method === 'function' ? method(value) : [method, wire];
      return { [as]: new V(builder)[by](value).props.get(as) };
    };
    const reportedBy = prop === 'text' ? 'TextChanged' : null;
    props.set(prop, { name: prop, convert, unset: unset.length > 0 ? { [wire]: unset[0] } : null, required: prop === needs, reportedBy });
  }
  return {
    name,
    plain: KINDS[builder],
    given,
    props,
    client: new Map(Object.entries(schema.clientProps).filter(([wire]) => drawn || wire === 'Hidden').map(([wire, api]) => [api, wire])),
    handlers: new Map(events.map((event) => [EVENTS[event].handler, event])),
    slots: slot ? [slot] : [],
    main: slot ?? null,
    hasView: drawn,
    hasLayout: true,
    layout,
    style,
    hasMenu: drawn,
    clears: false,
    streams: [],
    reported: new Map([...props.values()].filter((p) => p.reportedBy).map((p) => [p.reportedBy, p])),
    selectsOne: false,
    editor: name === 'TextArea',
  };
}

/** The kinds whose `icon` is a symbol of the platform's own, by its name there. */
const PLATFORM_ICONS = ['EmptyState', 'Banner'];

const DATED = new Set(['value', 'min', 'max']);
const DAY = /^([+-]\d{4,10}|\d{4})-(\d\d)-(\d\d)$/;
const CLOCK = /^(\d\d):(\d\d)(?::(\d\d))?$/;
/** What the pickers of dates take, by their name: the core reads a text it
 *  does not know as none, which would show today. */
const PICKERS = {
  disabledDates: ["'YYYY-MM-DD'", isDay],
  DatePicker: ["'YYYY-MM-DD'", isDay],
  TimePicker: ["'HH:MM' or 'HH:MM:SS'", isClock],
  DateTimePicker: ["'YYYY-MM-DDTHH:MM' or 'YYYY-MM-DDTHH:MM:SS'", isMoment],
};

function isDay(text) {
  const [, year, month, day] = (DAY.exec(text) ?? []).map(Number);
  if (year === undefined || (year | 0) !== year || month < 1 || month > 12 || day < 1) return false;
  const leap = year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
  return day <= [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][month - 1];
}

function isClock(text) {
  const [, hour, minute, second] = CLOCK.exec(text) ?? [];
  return hour !== undefined && +hour < 24 && +minute < 60 && (second === undefined || +second < 60);
}

/** A day alone is one too: its start, or for `max` its end. */
function isMoment(text) {
  const at = text.indexOf('T');
  return at < 0 ? isDay(text) : isDay(text.slice(0, at)) && isClock(text.slice(at + 1));
}

/** Refuse a picker's date that is none. The empty text is no date. */
function checkDate(v, what) {
  const [, kind, prop] = /^ui\.(\w+) (\w+)/.exec(what) ?? [];
  const [form, valid] = PICKERS[prop] ?? PICKERS[kind] ?? [];
  if (form === undefined || v === '' || valid(String(v))) return;
  throw new ViewError(`${what} must be a date or time that exists, as ${form} with no time zone, got ${JSON.stringify(v)}`);
}

/** The wire `Value` of `v` for a prop or field `p` of a kind. */
function wireValue(p, v, what) {
  if (p.convert) return p.convert(v, what); // of a plain view: the prop as it is sent
  if (v === null || v === undefined) return 'Null'; // the default
  switch (p.type) {
    case 'Bool':
      return { Bool: !!v };
    case 'Int':
      if (!Number.isInteger(v)) throw new ViewError(`${what} must be a whole number, got ${JSON.stringify(v)}`);
      return { Int: v };
    case 'Number':
      return { Number: num(v, what) };
    case 'Text':
    case 'OptText':
      if (p.name === 'icon' && !PLATFORM_ICONS.some((kind) => what.startsWith(`ui.${kind} `)) && !schema.icons.includes(v)) {
        throw new ViewError(`${what}: unknown icon ${JSON.stringify(v)} (the names are ui.IconName)`);
      }
      if (DATED.has(p.name)) checkDate(v, what);
      if (p.name === 'shortcut') shell.shortcut(v); // throws for one that is none
      if (p.name === 'fontFamily' && typeof v === 'object') {
        // In quotes it is the app's, also one called as the platform's are.
        if (typeof v.named !== 'string' || v.named.trim() === '') throw new ViewError(`${what}: a family needs a name`);
        return { Text: `"${v.named}"` };
      }
      return { Text: String(v) };
    case 'Enum': {
      const name = p.names.find((n) => apiName(n) === v);
      if (name === undefined) {
        throw new ViewError(
          `invalid ${what} ${JSON.stringify(v)}: expected one of ${p.names.map((n) => `'${apiName(n)}'`).join(', ')}`,
        );
      }
      return { Text: name };
    }
    case 'Color':
      return { Color: themeColor(v) };
    case 'Length':
      return { Length: themeLength(v) };
    case 'Insets':
      return themeInsets(v, what);
    case 'TextList':
      if (p.name === 'disabledDates') for (const day of list(v, what)) checkDate(day, what);
      if (p.name === 'passThrough') for (const keys of list(v, what)) shell.shortcut(keys);
      return { List: list(v, what).map((t) => ({ Text: String(t) })) };
    case 'IntList':
      return { List: list(v, what).map((n) => wireValue({ type: 'Int' }, n, what)) };
    case 'Records':
      return { List: list(v, what).map((row) => wireValue({ type: 'Record', fields: p.fields }, row, what)) };
    case 'Record':
      if (typeof v !== 'object') throw new ViewError(`${what} must be an object, got ${JSON.stringify(v)}`);
      return {
        Record: Object.entries(v)
          .filter(([, value]) => value !== undefined)
          .map(([name, value]) => {
            const field = p.fields.find((f) => f.name === name);
            if (!field) {
              throw new ViewError(`${what} has no field '${name}': expected ${p.fields.map((f) => f.name).join(', ')}`);
            }
            return [name, wireValue(field, value, `${what}.${name}`)];
          }),
      };
    default:
      throw new Error(`aluminium: no JS value for a ${p.type} prop`);
  }
}

function list(v, what) {
  if (!Array.isArray(v)) throw new ViewError(`${what} must be an array, got ${typeof v}`);
  return v;
}

/** Props as others call them, and what a component may have instead. */
const USUAL = { onClick: ['onInvoke'], onPress: ['onInvoke'], onChange: ['onInput', 'onToggle', 'onSelect'], value: ['text', 'on', 'selected'], checked: ['on'], title: ['label'], label: ['title', 'text'] };

/** How many letters must be changed, put in, left out or swapped with the next to make `b` of `a`. */
function slips(a, b) {
  const rows = [[...b, ''].map((_, j) => j)];
  for (let i = 1; i <= a.length; i++) {
    const row = (rows[i] = [i]);
    for (let j = 1; j <= b.length; j++) {
      row[j] = Math.min(rows[i - 1][j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1), rows[i - 1][j] + 1, row[j - 1] + 1);
      if (i > 1 && j > 1 && a[i - 1] === b[j - 2] && a[i - 2] === b[j - 1]) row[j] = Math.min(row[j], rows[i - 2][j - 2] + 1);
    }
  }
  return rows[a.length][b.length];
}

/** What to say of a prop `name` that a component of `spec` does not have: what may be meant. */
function meant(spec, name) {
  const { more, hides } = adaptsOf(spec.name);
  const has = [
    ...more,
    ...[...spec.props.values()].filter((p) => !p.stream && !hides.includes(p.name)).map((p) => p.name),
    ...spec.client.keys(),
    ...spec.handlers.keys(),
    ...(spec.main ? [] : spec.slots.map((s) => s.name)),
    ...(spec.hasLayout ? Object.keys(spec.layout) : []),
    ...(spec.hasMenu ? ['contextMenu'] : []),
  ];
  if (name === 'style' || name === 'className') return spec.hasLayout ? ": 'width', 'margin' and the like are props of their own" : '';
  if (name === 'disabled' && has.includes('enabled')) return ": did you mean its opposite, 'enabled'?";
  let found = Object.hasOwn(USUAL, name) ? USUAL[name].find((other) => has.includes(other)) : undefined;
  let least = Math.floor(name.length / 3) + 1;
  for (const other of found ? [] : has) {
    const n = slips(name.toLowerCase(), other.toLowerCase());
    if (n < least) [found, least] = [other, n];
  }
  return found ? `: did you mean '${found}'?` : '';
}

/** A view made by a component: its kind, props, handlers and slots. */
class Component {
  constructor(spec, props, children) {
    this.kind = 'component';
    this.spec = spec;
    this.style = { ...spec.style };
    this.layout = new Map(); // API name: a followed layout prop
    this.values = new Map(); // composite props, by name
    this.client = new Map(); // widget props, by wire name
    this.user = new Map(); // handlers, by event
    this.writeback = new Map(); // two-way bindings, by event
    this.slots = new Map(); // slot name: views, or a closure giving them
    this.handle = undefined;
    this.key = undefined;
    this.menu = undefined;
    /** What a component written by hand does beside this (rows.js, cells.js). */
    this.adapter = null;
    if (spec.name === 'WebView') {
      const { downloadLimits, downloadStrings, ...rest } = props;
      for (const group of [downloadLimits, downloadStrings]) {
        for (const [key, value] of Object.entries(group ?? {})) {
          const name = 'download' + key[0]?.toUpperCase() + key.slice(1);
          if (!spec.props.has(name)) throw new ViewError('Unknown download setting ' + key);
          rest[name] = key === 'panels' && value === null ? -1 : value;
        }
      }
      props = rest;
    }
    if (spec.given) props = spec.given(props);
    for (const [name, value] of Object.entries(props)) {
      if (value !== undefined) this._prop(name, value);
    }
    for (const p of spec.props.values()) {
      if (p.required && props[p.name] === undefined) throw new ViewError(`ui.${spec.name}() needs a '${p.name}'`);
    }
    if (spec.main) this._slot(spec.main, children);
    else if (children.length > 0) {
      throw new ViewError(
        spec.slots.length === 0
          ? `ui.${spec.name}() takes no children`
          : `ui.${spec.name}() takes its views as props: ${spec.slots.map((s) => s.name).join(', ')}`,
      );
    }
  }

  _prop(name, value) {
    const { spec } = this;
    const what = `ui.${spec.name} ${name}`;
    const prop = spec.props.get(name);
    if (name === 'contextMenu' && spec.hasMenu && typeof value !== 'boolean') {
      this.menu = value;
    } else if (prop && !prop.stream) {
      // Check a fixed value now, where the stack points at the call.
      if (!isReactive(value)) wireValue(prop, value, what);
      this.values.set(name, value);
      if (prop.reportedBy && typeof value === 'object' && value !== null && typeof value.set === 'function') {
        this.writeback.set(prop.reportedBy, (v) => value.set(v));
      }
    } else if (spec.client.has(name)) {
      this.client.set(spec.client.get(name), value);
    } else if (spec.handlers.has(name)) {
      if (typeof value !== 'function') throw new ViewError(`${what} must be a function`);
      this.user.set(spec.handlers.get(name), value);
    } else if (!spec.main && spec.slots.some((s) => s.name === name)) {
      const slot = spec.slots.find((s) => s.name === name);
      this._slot(slot, Array.isArray(value) ? value : [value]);
    } else if (spec.hasLayout && Object.hasOwn(spec.layout, name)) {
      const [field, convert] = spec.layout[name];
      if (isReactive(value)) this.layout.set(name, value);
      else this.style[field] = convert(value);
    } else if (name === 'key') {
      this.key = value;
    } else if (spec.hasView && name === 'handle') {
      if (!(value instanceof Handle) || (value._kind !== null && value._kind !== spec.name)) {
        throw new ViewError(`${what}: make it with ${spec.streams.length ? `ui.${spec.name}.handle()` : 'createHandle()'}`);
      }
      this.handle = value;
    } else {
      throw new ViewError(`ui.${spec.name}() has no prop '${name}'${meant(spec, name)}`);
    }
  }

  _slot(slot, children) {
    if (children.length === 1 && typeof children[0] === 'function') {
      this.slots.set(slot.name, children[0]);
      return;
    }
    this.slots.set(slot.name, this._views(slot, children));
  }

  _views(slot, children) {
    const views = children.filter((c) => c !== null && c !== undefined && c !== false).map(slotView);
    if (slot.single && views.length > 1) {
      throw new ViewError(`ui.${this.spec.name}() shows one view as its ${slot.name}, got ${views.length}: put them in a ui.VStack`);
    }
    return views;
  }
}

/** A child of a component: a view, or a bare string (a `ui.Text`). */
function slotView(child) {
  if (typeof child === 'string') return new Component(specOf('Text'), { text: child }, []);
  return toView(child);
}

/** The props a component was given, checked to be some. */
function propsOf(name, props) {
  if (props === null || typeof props !== 'object' || props instanceof V || props instanceof Component) {
    throw new ViewError(`ui.${name}() takes its props first: ui.${name}({}, ...)`);
  }
  return props;
}

/** The component of the composite kind `name` (ui.js). @internal */
export function component(name) {
  const make = (props = {}, ...children) => new Component(specOf(name), propsOf(name, props), children);
  Object.defineProperty(make, 'name', { value: name });
  make.handle = () => {
    const spec = specOf(name);
    const handle = new Handle(name);
    for (const stream of spec.streams) {
      const p = spec.props.get(stream);
      handle[stream] = (value = true) => handle._write(stream, wireValue(p, value, `ui.${name} ${stream}`));
    }
    return dev === null ? handle : dev.remembers(handle);
  };
  return make;
}

/** How many writes a handle keeps while nothing shows what it acts on. */
const MAX_WAITING = 10_000;

/** Acts on the component it is given to (its `handle` prop). */
class Handle {
  constructor(kind) {
    this._kind = kind; // the kind whose streams it writes, or null for any
    this._by = maker(this);
    this._node = null;
    // What waits for a component waits here: nothing else keeps a handle without one.
    this._waiting = [];
    this._asked = 0; // for the keyboard: which request it was, or 0
    this._over = false; // whether no component will have it any more
    this._stays = false; // whether it is of one component only, until that is over
  }
  /** Give the component's control the keyboard. */
  focus() {
    // One request waits, until its component is mounted in an open window.
    actOn('Handle.focus()', this._by, () => {
      if (this._over) return;
      this._asked = ++asked;
      if (this._node) this._queue();
    });
  }
  _queue() {
    waitingFocus.add(this);
    schedule();
  }
  _write(name, value) {
    actOn('Handle.write()', this._by, () => this._over || this._set(name, value));
  }
  _set(name, value) {
    if (this._node) {
      emit({ SetCompositeProp: { id: this._node.id, name, value } });
      return;
    }
    this._waiting.push([name, value]);
    if (this._waiting.length > MAX_WAITING) this._waiting.shift();
  }
  _attach(m) {
    this._node = m;
    for (const [name, value] of this._waiting.splice(0)) this._set(name, value);
    if (this._asked > 0) this._queue();
  }
  _detach(m) {
    if (this._node !== m) return;
    this._node = null;
    // A request made for the component that went is not the next one's.
    waitingFocus.delete(this);
    this._asked = 0;
  }
  /** Its component is gone, and no other gets it: nothing is asked of it any more. */
  _end() {
    this._over = true;
    this._waiting = [];
    this._asked = 0;
  }
}

/** The handles with a component that were asked for the keyboard. */
const waitingFocus = new Set();
/** How many times one was. */
let asked = 0;

/** Send the requests whose component is mounted. Not while UI is being
 *  built: its nodes may not be in their window yet. */
function sendFocus() {
  if (buildDepth > 0) return;
  for (const handle of [...waitingFocus].sort((a, b) => a._asked - b._asked)) {
    const m = handle._node;
    if (m.win.afterOpen) continue;
    waitingFocus.delete(handle);
    handle._asked = 0;
    if (m.win.open) pending.push({ Focus: { id: m.id } });
  }
}

/** A handle for any component without one of its own kind (`ui.LogView.handle()`). */
export function createHandle() {
  return new Handle(null);
}

/** What unsets each widget prop: the component's own value comes back. */
function unsetClientProp(wire) {
  return wire === 'Hidden' || wire === 'AccessibilityHidden' || wire === 'AccessibilitySelected' || wire === 'AccessibilityRequired'
    ? false
    : '';
}

/** The kinds whose menu is opened for rows, whose keys its handlers get. */
const ROW_MENUS = new Set(['List', 'Table', 'Sidebar']);

/** The prop by whose signal a control with something to open tells what it
 *  edits. */
const EDITED = new Map([['Select', 'selected'], ...['DatePicker', 'TimePicker', 'DateTimePicker', 'ColorPicker'].map((name) => [name, 'value'])]);

/** Whether `value` is a signal, computed or memo, written by the user or not.
 *  A closure is none: an inline one is a new one at each render. */
const isSignal = (value) => typeof value !== 'function' && isReactive(value);

/**
 * Whether two sources of rows are certainly the same. `given` is what the app
 * gave, `value` what that gives now, and `store` whether this is a `RowStore`:
 * a store is what it is, whatever gives it. Else the same signal or closure
 * is the same source, whose rows change; two closures are where they give the
 * same array.
 */
function sameSource(a, b) {
  if (a.store || b.store) return a.value === b.value;
  if (a.given === b.given) return true;
  return !isSignal(a.given) && !isSignal(b.given) && a.value === b.value;
}

const isKeyed = (m) => m.keys.length > 0 || m.inKeyed;

/** No rows, where there were some: any that come later are others. */
const NO_ROWS = { given: undefined, value: undefined, store: false };

/** The rows of `m` (those of its prop `name`) come from `source` now. Whether
 *  that is another one: nothing made from the one before is for its rows. The
 *  core has to hear of it where it keeps some of that: an open menu, or the
 *  view in a row that has the focus. How sure it is: `'keyed'` if the app says
 *  that it is the same, `'maybe'` for two plain arrays, else `'surely'`. An app
 *  may give a copy at each render: what the user types stays where it is only
 *  maybe another one's, and what they choose late is for nothing in both. */
function rowsFrom(m, name, source) {
  const before = m.sources.get(name);
  m.sources.set(name, source);
  const another = before !== undefined && !sameSource(before, source);
  if (!another) return null;
  if (isKeyed(m)) return 'keyed';
  const surely = before.store || source.store || isSignal(before.given) || isSignal(source.given);
  ofAnother(m, surely, m.menu || m.rows?.hostsViews());
  return surely ? 'surely' : 'maybe';
}

/**
 * The node `m` goes on and is of something else: what the user has open there
 * was for that, and closes. A key of the app's says that it is the same.
 * `surely`: else it may be of the same. `tell`: whether the core has to hear of it.
 */
function ofAnother(m, surely = true, tell = true) {
  if (isKeyed(m)) return;
  m.switched = switchOver();
  if (tell) renumber(m, surely);
  shell.ofAnother(m);
  leaveParts(m);
}

/**
 * Follow the rows in the prop `name` of a sidebar, its items or its footer.
 * Where the app cannot give them, those that are there stay while they are of
 * the same record; of another, there are none until it can.
 */
function followPart(m, name, given, convert) {
  m.parts ??= new Map();
  if (!m.parts.has(name)) m.parts.set(name, { made: 0, failed: false });
  const part = m.parts.get(name);
  const show = (value) => {
    const wire = convert(value);
    rowsFrom(m, name, { given, value, store: false });
    shell.gave(part);
    setProp(m, name, wire);
  };
  const failed = (e) => {
    report('error in reactive prop', e);
    part.failed = true;
    // Which rows they would have been, nobody knows.
    const none = { given, value: undefined, store: false };
    if (!sameSource(m.sources.get(name) ?? none, none)) rowsFrom(m, name, none);
    leaveParts(m);
  };
  if (!isReactive(given)) {
    try {
      show(given);
    } catch (e) {
      if (!m.sources.has(name)) throw e;
      failed(e);
    }
    return;
  }
  createEffect(() => {
    try {
      show(read(given));
    } catch (e) {
      failed(e);
    }
  });
}

/** The parts of the sidebar `m` that failed, and are another record's, go. */
function leaveParts(m) {
  for (const [name, part] of m.parts ?? []) {
    if (!shell.outdated(part, m.switched)) continue;
    m.sources.set(name, { given: m.sources.get(name)?.given, value: undefined, store: false });
    if (JSON.stringify(m.told.get(name) ?? 'Null') !== '"Null"') setProp(m, name, 'Null');
  }
}

/** How often a node went on as something else, or came with a menu of rows. */
let switched = 0;
const switches = () => switched;
const switchOver = () => ++switched;

/** The next batch gives `m` another record: what the user does until then, and
 *  has open, is for nothing. `surely`: the views in its rows go too. */
function renumber(m, surely = true) {
  m.surely ||= surely;
  m.subject++;
  others.add(m);
  schedule();
}

/** Set a prop of the component `m`. */
function setProp(m, name, value) {
  if (m.view.spec.plain) {
    const prop = value === 'Null' ? m.view.spec.props.get(name).unset : value;
    if (prop !== null) emit({ SetProp: { id: m.id, prop } });
    return;
  }
  m.told?.set(name, value);
  emit({ SetCompositeProp: { id: m.id, name, value } });
}

/** What an event of a select or picker is of, where it is a choice or a value. */
const OF_SUBJECT = new Set(['SelectionChanged', 'DateChanged', 'ColorChanged', 'TextChanged']);
/** The events by which the user changes a widget's record. */
const OF_RECORD = new Set(['Selected', 'SelectionChanged', 'DateChanged', 'ColorChanged']);

/**
 * Whether the core produced an event, `subject` in it, before it heard that
 * the node is of something else: what the user chose or typed was for that.
 */
const isLate = (m, event, subject) => subject !== m.subject && EDITED.has(m.view.spec.name) && OF_SUBJECT.has(event);

/**
 * Whether the select or picker `view` edits another thing than `old`. In doubt
 * a select closes. A picker given its value as it is goes on, as it shows a
 * new one at each step of a drag.
 */
function editsAnother(old, view) {
  const prop = EDITED.get(view.spec.name);
  if (prop === undefined) return false;
  const [before, now] = [old.values.get(prop), view.values.get(prop)];
  if (view.spec.name === 'Select') return !(before === now && isSignal(now));
  return before !== now && (isSignal(before) || isSignal(now));
}

/** Whether the sidebar `m` has a destination with the core's `key`. */
function hasDestination(m, key) {
  return ['items', 'footer'].some((name) => {
    const rows = m.told.get(name)?.List ?? [];
    return rows.some(({ Record: fields }, i) => (fields.find(([field]) => field === 'key')?.[1].Text ?? String(i)) === key);
  });
}

/** Apply the component `view` to the node `m`: see `configure`. */
function configureComponent(m, view, win, fresh, content) {
  const { spec } = view;
  const old = fresh ? null : m.view;
  m.view = view;
  if (RECORDS.has(spec.name)) m.told ??= new Map();
  if (old && (content?.another ?? editsAnother)(old, view)) ofAnother(m, !m.users?.has(EDITED.get(spec.name)));
  /** Whether a part is as it was, and is not looked at again (`__renderer` only). */
  const kept = (part, name) => content?.kept !== undefined && content.kept(part, name);

  // Layout: one style, sent when it is not the one the node has.
  const style = { ...view.style };
  const sendStyle = () => {
    const json = JSON.stringify(Object.assign(JSON.parse(STYLE_DEFAULT), style));
    if (json === (m.style || STYLE_DEFAULT)) return;
    m.style = json;
    emit({ SetStyle: { id: m.id, style: JSON.parse(json) } });
  };
  if (!kept('layout')) {
    for (const [name, value] of view.layout) {
      const [field, convert] = spec.layout[name];
      // Undefined says nothing, as when the prop is not there.
      track(value, (v) => (v === undefined ? view.style[field] : convert(v)), (wire) => {
        if (wire === undefined) delete style[field];
        else style[field] = wire;
        sendStyle();
      });
    }
    sendStyle();
  }

  if (old) {
    for (const name of old.values.keys()) {
      if (view.values.has(name)) continue;
      if (m.sources.has(name)) m.sources.set(name, NO_ROWS);
      m.parts?.delete(name);
      setProp(m, name, 'Null');
      if (name === NAMED_BY.get(spec.name)) m.name = undefined;
    }
    for (const wire of old.client.keys()) {
      if (!view.client.has(wire)) emit({ SetProp: { id: m.id, prop: { [wire]: unsetClientProp(wire) } } });
    }
  }
  const text = spec.editor ? spec.reported.get('TextChanged') : null;
  for (const [name, value] of view.values) {
    if (kept('values', name)) continue;
    const p = spec.props.get(name);
    const convert = (v) => wireValue(p, v, `ui.${spec.name} ${name}`);
    // Those of a list or table are followed by its adapter.
    if (spec.name === 'Sidebar' && (name === 'items' || name === 'footer')) {
      followPart(m, name, value, convert);
      continue;
    }
    let first = !old || !old.values.has(name);
    track(
      value,
      convert,
      (wire) => {
        if (p === text && !first) {
          // A write into an editor names the edit it answers, so that one
          // made before the user's latest keystroke is dropped.
          emit({ SetText: { id: m.id, text: wire === 'Null' ? '' : wire.Text, seq: m.seq } });
        } else {
          if (spec.name === 'WebView' && name === 'url' && !first && m.told.get(name)?.Text !== wire.Text) renumber(m);
          setProp(m, name, wire);
        }
        first = false;
        // A label that changes by itself is another name from then on.
        if (name === NAMED_BY.get(spec.name)) m.name = named(spec, wire === 'Null' ? '' : wire.Text);
      },
    );
  }
  for (const [wire, value] of view.client) {
    if (kept('client', wire)) continue;
    const convert = typeof unsetClientProp(wire) === 'boolean' ? (v) => !!v : (v) => (v === null ? '' : String(v));
    track(value, convert, (v) => emit({ SetProp: { id: m.id, prop: { [wire]: v } } }));
  }

  let mask = 0;
  for (const event of [...view.user.keys(), ...view.writeback.keys()]) mask |= MASK[EVENTS[event].mask];
  // The latest edit's number is needed to write the text.
  if (text && view.values.has(text.name)) mask |= MASK.TEXT;
  if (spec.clears && (view.user.has('DateChanged') || view.writeback.has('DateChanged'))) mask |= MASK.TEXT;
  if (view.adapter) mask |= view.adapter.mask(view);
  if (mask !== m.mask) {
    if ((m.mask & MASK.DOWNLOADS) && !(mask & MASK.DOWNLOADS)) forgetDownloads(m.id);
    emit({ Listen: { id: m.id, events: mask } });
    m.mask = mask;
  }

  if (!m.slots) m.slots = new Map();
  for (const slot of spec.slots) {
    const views = view.slots.get(slot.name);
    let host = m.slots.get(slot.name);
    if (!host) {
      if (views === undefined) continue;
      host = { id: m.id, slot: slot.name, children: [] };
      m.slots.set(slot.name, host);
    }
    host.keyed = passes(view) && (view.key !== undefined || m.keys.length > 0 || m.inKeyed);
    if (content) content.show(host);
    else if (typeof views === 'function') startSlot(host, view, slot, views, win);
    else reconcile(host, views || [], win);
  }

  if (view.adapter) view.adapter.configure(m, view, win, fresh);
  if (!kept('menu')) shell.configureMenu(m, view.menu, ROW_MENUS.has(spec.name));

  if (m.handle && m.handle !== view.handle) m.handle._detach(m);
  m.handle = view.handle;
  if (m.handle) m.handle._attach(m);
}

/** Show a slot's children given as a closure, and follow them. */
function startSlot(host, view, slot, builder, win) {
  followSlot(view, slot, builder, win, (views) => reconcile(host, views, win));
}

/** Give `show` a slot's children given as a closure, now and as they change. */
function followSlot(view, slot, builder, win, show) {
  createEffect(() => {
    let views = [];
    // What a scope's builder asks of handles goes with it if it throws.
    const outer = heldBack;
    const asked = [];
    if (passes(view)) heldBack = asked;
    try {
      views = withWindow(win, () => {
        const out = builder();
        return view._views(slot, Array.isArray(out) ? out : [out]);
      });
    } catch (e) {
      report(`error in the children of ui.${view.spec.name}`, e);
      asked.length = 0;
    } finally {
      heldBack = outer;
    }
    if (outer !== null) outer.push(...asked);
    else for (const effect of asked) effect();
    untrack(() => show(views));
  });
}

function componentEvent(m, seq, kind, subject = m.subject) {
  let [event, payload] = typeof kind === 'string' ? [kind, undefined] : Object.entries(kind)[0];
  const { view } = m;
  if (dev !== null) dev.componentEvent(m, event, payload);
  m.rows?.acted(event, payload);
  // Each command chosen in it names its rows (see `chosenRows` in shell.js).
  if (event === 'RowMenuShown' || isLate(m, event, subject)) return;
  // The cells of a widget come and go also while it does nothing for the user.
  if (event !== 'CellsWanted' && event !== 'CellsReleased') repaired.delete(m);
  if (view.adapter && view.adapter.event(m, event, payload)) return;
  if (event === 'Selected' && view.spec.name === 'Sidebar' && !payload.every((key) => hasDestination(m, key))) {
    // The core keeps a destination that goes, and says no more of it.
    if (m.told.has('selected')) selectAgain(m, m.told.get('selected'));
    return;
  }
  let value = payload;
  let more;
  if (event === 'TextChanged' && view.spec.clears) {
    event = 'DateChanged';
    value = null;
  } else if (event === 'DateChanged') {
    value = dateText(view, payload);
  } else if (event === 'ColorChanged') {
    value = hexOf(payload.color);
    more = payload.committed;
  } else if (event === 'CellInput') {
    value = cellInput(payload);
  } else if (event === 'TextChanged') {
    // Record the edit's number first: a write into the text answers it.
    m.seq = seq;
    value = payload.text;
  } else if (event === 'Selected' && view.spec.selectsOne) {
    value = payload.length ? payload[0] : null;
  } else if (event === 'SplitChanged') {
    value = { sizes: payload.sizes, collapsed: payload.collapsed };
  } else if (event === 'LoadFailed' || event === 'DownloadsMissed') {
    value = { ...payload, reason: apiName(payload.reason) };
  } else if (event === 'Pointer') {
    value = pointerEvent(payload);
  }
  const own = event === 'Selected' ? 'selected' : EDITED.get(view.spec.name);
  // Where the app gave one, that is what the core has now.
  if (own !== undefined && OF_RECORD.has(event) && m.told?.has(own)) {
    m.told.set(own, value === null ? 'Null' : wireValue(view.spec.props.get(own), value, 'an event'));
  }
  // The signal first, so a handler that reads it sees the new value.
  for (const handler of [view.writeback.get(event), view.user.get(event)]) {
    if (!handler) continue;
    try {
      handler(value, more);
    } catch (e) {
      report(`error in ${EVENTS[event].handler} handler`, e);
    }
  }
}

/**
 * A picker's date and time as its `value` is written: with seconds where the
 * picker edits them, or where the value has some it must not lose.
 */
function dateText(view, { date, time }) {
  const { name } = view.spec;
  const seconds = view.values.get('seconds');
  const two = (n) => String(n).padStart(2, '0');
  const sign = date.year < 0 ? '-' : date.year > 9999 ? '+' : '';
  const day = `${sign}${String(Math.abs(date.year)).padStart(4, '0')}-${two(date.month)}-${two(date.day)}`;
  const shown = time.second !== 0 || (isReactive(seconds) ? untrack(() => read(seconds)) : seconds);
  const clock = `${two(time.hour)}:${two(time.minute)}${shown ? `:${two(time.second)}` : ''}`;
  return name === 'DatePicker' ? day : name === 'TimePicker' ? clock : `${day}T${clock}`;
}

/** '#RRGGBB', with the alpha where it is not opaque. */
function hexOf({ r, g, b, a }) {
  return `#${[r, g, b, ...(a === 255 ? [] : [a])].map((n) => n.toString(16).padStart(2, '0')).join('')}`.toUpperCase();
}

// ---------------------------------------------------------------------------
// Themes.

const THEME_PRESETS = new Map(variantsOf('ThemePreset').map((n) => [apiName(n), n]));

class DesignKit {
  constructor(wire) {
    this._wire = wire;
    Object.freeze(this);
  }
}

/**
 * A design kit: the few choices a whole theme is built from. What is left
 * out has the core's default (`DesignKit::new` in Rust, docs/THEMING.md).
 */
export function designKit(options = {}) {
  try {
    return new DesignKit(kitValue({ TYPENAME: 'DesignKit' }, options, 'designKit()'));
  } catch (e) {
    throw e instanceof ViewError ? new TypeError(e.message) : e;
  }
}

const snake = (name) => name.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);

/**
 * The wire form of a kit option, checked against the type the schema gives
 * it. Only what was given is sent: the core fills in the rest.
 */
function kitValue(format, value, what) {
  if (format === 'BOOL') return !!value;
  if (format === 'STR') {
    if (typeof value !== 'string') throw new ViewError(`${what} must be a string, got ${JSON.stringify(value)}`);
    return value;
  }
  if (typeof format === 'string') return num(value, what);
  if (format.OPTION) return value === null ? null : kitColor(kitValue(format.OPTION, value, what), what);
  const type = format.TYPENAME;
  if (type === 'FontFamily') return wireFamily(value);
  const container = schema.registry[type];
  if (container.NEWTYPESTRUCT) return kitValue(container.NEWTYPESTRUCT, value, what);
  if (container.ENUM) {
    for (const variant of Object.values(container.ENUM)) {
      const [name, payload] = Object.entries(variant)[0];
      if (payload === 'UNIT') {
        if (value === camel(name)) return name;
      } else if (value && typeof value === 'object' && camel(name) in value) {
        const inner = value[camel(name)];
        if (payload.TUPLE) return { [name]: payload.TUPLE.map((f, i) => kitValue(f, inner[i], what)) };
        return { [name]: kitValue(payload.NEWTYPE, inner, what) };
      }
    }
    const names = Object.values(container.ENUM).map((v) => camel(Object.keys(v)[0]));
    throw new ViewError(`invalid ${what} ${JSON.stringify(value)}: expected ${names.map((n) => `'${n}'`).join(', ')}`);
  }
  // A radius is mostly its base.
  if (type === 'RadiusScale' && typeof value === 'number') return { base: value };
  if (value === null || typeof value !== 'object') {
    throw new ViewError(`${what} must be an object, got ${JSON.stringify(value)}`);
  }
  const fields = new Map(container.STRUCT.map((f) => Object.entries(f)[0]));
  const out = {};
  for (const [name, v] of Object.entries(value)) {
    if (v === undefined) continue;
    const field = snake(name);
    if (!fields.has(field)) {
      throw new ViewError(`${what} has no option '${name}': expected ${[...fields.keys()].map(camel).join(', ')}`);
    }
    out[field] = kitValue(fields.get(field), v, name);
    if (field === 'accent' && out.accent !== 'system') kitColor(out.accent, name);
  }
  return out;
}

function kitColor(value, what) {
  if (!/^#[0-9a-fA-F]{6}([0-9a-fA-F]{2})?$/.test(value)) {
    throw new ViewError(`invalid ${what} ${JSON.stringify(value)}: expected '#rrggbb'`);
  }
  return value;
}

/** 'system' (the platform's look), a preset's name, or a `designKit()`. */
function wireTheme(theme) {
  if (theme instanceof DesignKit) return { Kit: theme._wire };
  if (theme === 'system') return 'System';
  if (THEME_PRESETS.has(theme)) return { Preset: THEME_PRESETS.get(theme) };
  throw new ViewError(
    `invalid theme ${JSON.stringify(theme)}: expected 'system', ${[...THEME_PRESETS.keys()].map((n) => `'${n}'`).join(', ')} or a designKit()`,
  );
}

/**
 * `child` and what is in it, under a theme of its own. It adds no view:
 * the theme is the child's, whose size and place do not change.
 */
export function ThemeScope(props, child) {
  if (!props || props.theme === undefined) throw new ViewError("ThemeScope() needs a 'theme'");
  if (!isReactive(props.theme)) wireTheme(props.theme);
  const view = slotView(child);
  const copy = Object.assign(Object.create(Object.getPrototypeOf(view)), view);
  // The innermost scope around a view is the one it follows.
  if (view.theme === undefined) copy.theme = props.theme;
  if (props.key !== undefined) copy.around = [props.key, ...(view.around ?? [])];
  return copy;
}

// ---------------------------------------------------------------------------
// Alerts.

/**
 * Show an alert. The promise resolves once: to the index in `buttons` of
 * the button chosen, or to `null` when it went away without one (Escape
 * with no cancel button, its window closed, the app quit).
 */
export function showAlert(options) {
  return new Promise((resolve) => {
    const wire = alertOptions(options);
    let win = null; // the app's
    if (options.window === undefined) win = busyWindow();
    else if (options.window !== null) win = windowOf(options.window, 'showAlert');
    const checked = options.suppression && options.suppression.checked;
    showWireAlert(wire, win, isReactive(checked) ? checked : null, options.window?._by).then(resolve);
  });
}

/** Show the alert `options`, on the wire already. */
function showWireAlert(options, win = busyWindow(), checked = null, by = null) {
  return new Promise((resolve) => {
    if (win && !win.open) {
      resolve(null);
      return;
    }
    shell.ask(
      'showAlert()',
      by,
      win,
      (id) => ({ ShowAlert: { id, window: win ? win.id : null, options } }),
      (answer) => {
        try {
          if (answer && checked) checked.set(answer.suppressed);
        } catch (e) {
          report("error in an alert's suppression signal", e);
        }
        resolve(answer ? answer.button : null);
      },
    );
  });
}

/** The window the app is busy with, or its only one. */
const busyWindow = () => currentWindow || handlerWindow || onlyWindow();

function windowOf(handle, what) {
  if (handle instanceof WindowHandle) return handle._win;
  throw new TypeError(`${what}(): window must come from useWindow()${what === 'showAlert' ? ', or be null' : ''}`);
}

/** The app's window, if it has exactly one open. */
function onlyWindow() {
  const [only, another] = windows.values();
  return only && !another ? only : null;
}

const wireButtons = (buttons) =>
  buttons.map((b) => ({
    title: String(b.title),
    role: wireEnum('ButtonRole', b.role === undefined ? 'normal' : b.role, 'button role'),
  }));

function alertOptions(o, what = 'showAlert()') {
  if (!o || typeof o.title !== 'string') throw new TypeError(`${what}: title is required and must be a string`);
  const wire = { ...schema.defaults.alertOptions, title: o.title };
  try {
    if (o.message !== undefined) wire.message = String(o.message);
    if (o.style !== undefined) wire.style = wireEnum('AlertStyle', o.style, 'alert style');
    if (o.behavior !== undefined) wire.behavior = wireEnum('AlertBehavior', o.behavior, 'behavior');
    if (o.presentation !== undefined) {
      wire.presentation = wireEnum('AlertPresentation', o.presentation, 'presentation');
    }
    if (o.buttons !== undefined) wire.buttons = wireButtons(o.buttons);
    if (o.suppression) {
      const { title, checked } = o.suppression;
      wire.suppression = { title: String(title), checked: !!(isReactive(checked) ? checked.peek() : checked) };
    }
  } catch (e) {
    throw e instanceof ViewError ? new TypeError(`${what}: ${e.message}`) : e;
  }
  return wire;
}

// ---------------------------------------------------------------------------
// Mounting and reconciling.
//
// A mounted node (`M`) remembers the view it shows. Everything reactive about
// it (prop effects, a Dyn's rebuild effect) is owned by the reactive owner
// that was current when it mounted: the window, or the Dyn run that built it.
// When a Dyn re-runs, the reactive runtime disposes all of that first, and
// the reconciler then patches the old nodes with the new views, recreating
// the effects (the same strategy as the Rust core's reconciler).

/** Handlers, text seqs and controlled flags by node id. */
const nodes = new Map();

class M {
  constructor(id, view, win) {
    this.id = id;
    this.view = view;
    this.children = [];
    this.seq = 0;
    this.on = view.on;
    this.keys = NONE; // its own part of the path of its keys (see `keysOf`)
    this.inKeyed = false; // whether a scope round it has a part of that path
    this.subject = 0; // counts how often it went on as something else (see `ofAnother`)
    this.switched = 0; // the last time it did, or came with a menu, among all nodes (see `switches`)
    this.surely = false; // whether the record that goes next is another one for sure
    this.again = false; // whether all of it goes, whatever the core has (see `sendWhole`)
    this.whole = undefined; // when it last went so (see `recordOp`)
    this.last = 0; // the last batch with a part of its record
    this.left = 0; // the last one that said that it is another one for sure
    this.users = undefined; // two-way props whose value is the user's (`__renderer` only)
    this.said = undefined; // why the core refused that, as it was reported
    this.told = undefined; // its props as the core has them, if it has a record
    this.sources = new Map(); // where its rows come from, by prop
    this.parts = undefined; // of a sidebar: when the app gave each of those (see `followPart`)
    this.key = undefined; // that path among its siblings, while they are matched
    this.name = undefined; // what it goes by without one, as it is shown
    this.label = ''; // a plain view's accessible name, as it is shown
    this.mask = 0; // the events the node listens for
    this.win = win;
    this.theme = null; // the theme set on the node, as JSON
  }
}

function styleJson(view) {
  return JSON.stringify(Object.assign(JSON.parse(STYLE_DEFAULT), view.style));
}

function maskOf(view) {
  let mask = 0;
  for (const slot of Object.keys(view.on)) if (view.on[slot]) mask |= SLOTS[slot][0];
  return mask;
}

/** Create, configure and (for children) populate a detached node. */
function mountDetached(view, win, content) {
  const id = nextNode++;
  const m = new M(id, view, win);
  nodes.set(id, m);
  let kind = KINDS[view.kind];
  // A grid made by its own kind takes frames before it is shown.
  if (view instanceof Component) kind = view.spec.name === 'CellGrid' ? 'CellGrid' : view.spec.plain ?? { Composite: view.spec.tag };
  emit({ CreateNode: { id, kind } });
  configure(m, view, win, true, content);
  if (view.outside) {
    if (dev !== null) win.kept ??= __detached(createReactiveScope);
    contentScope(win).run(() => view.outside.open(id, win));
  }
  return m;
}

/** Mount `view` under `parent`, before the node `before` (last when null). */
function mountInto(parent, view, before, win, content) {
  const m = mountDetached(view, win, content);
  insert(parent, m, before);
  return m;
}

/** Put `child` (or move it) in `parent`: a node, or a component's slot. */
function insert(parent, child, before) {
  emit(
    parent.slot === undefined
      ? { InsertChild: { parent: parent.id, child: child.id, before } }
      : { InsertSlotChild: { parent: parent.id, slot: parent.slot, child: child.id, before } },
  );
}

/** Whether a prop's value is followed: a closure, or a signal. */
function isReactive(value) {
  return typeof value === 'function' || (value !== null && typeof value === 'object' && typeof value.get === 'function');
}

/** `value` now: what a closure gives, or a signal holds. */
function read(value) {
  if (!isReactive(value)) return value;
  return typeof value === 'function' ? value() : value.get();
}

/**
 * Give `apply` the wire form of `value`, now and, for a signal or closure,
 * whenever it changes. A value that does not convert is reported, and the
 * last one stays.
 */
function track(value, convert, apply) {
  if (!isReactive(value)) {
    apply(convert(value));
    return;
  }
  createEffect(() => {
    let wire;
    try {
      wire = convert(read(value));
    } catch (e) {
      report('error in reactive prop', e);
      return;
    }
    apply(wire);
  });
}

/** The theme a `ThemeScope` gave the node, or none. */
function configureTheme(m, view) {
  const apply = (theme) => {
    const json = JSON.stringify(theme);
    if (json === m.theme) return;
    m.theme = json;
    emit({ SetTheme: { target: { Node: m.id }, theme } });
  };
  if (view.theme !== undefined) track(view.theme, wireTheme, apply);
  else if (m.theme !== null) apply('Inherit');
}

function sendProp(m, name, value) {
  if (name === 'AccessibilityLabel') m.label = value;
  emit({ SetProp: { id: m.id, prop: { [name]: value } } });
}

/**
 * Apply `view` to the node `m`: style, props, listeners and children. The
 * tree drops prop writes that change nothing, so a patch only costs what
 * actually changed. `content`: what a scope shows, if it was built already.
 */
function configure(m, view, win, fresh, content) {
  if (!content?.kept?.('theme')) configureTheme(m, view);
  if (view instanceof Component) {
    configureComponent(m, view, win, fresh, content);
    return;
  }
  const style = styleJson(view);
  if (fresh ? style !== STYLE_DEFAULT : style !== styleJson(m.view)) {
    emit({ SetStyle: { id: m.id, style: JSON.parse(style) } });
  }
  if (!fresh) {
    for (const name of m.view.props.keys()) {
      if (!view.props.has(name)) sendProp(m, name, UNSET.get(name));
    }
  }
  m.view = view;
  m.on = view.on;
  for (const [name, value] of view.props) {
    if (value && value.reactive) {
      const { reactive, convert } = value;
      createEffect(() => {
        let payload;
        try {
          payload = convert(reactive());
        } catch (e) {
          report('error in reactive prop', e);
          return;
        }
        sendProp(m, name, payload);
      });
    } else {
      sendProp(m, name, value);
    }
  }
  if (view.controlled) {
    const read = view.controlled;
    let first = fresh;
    createEffect(() => {
      let text;
      try {
        text = String(read());
      } catch (e) {
        report('error in reactive prop', e);
        return;
      }
      if (first) {
        first = false;
        emit({ SetProp: { id: m.id, prop: { Text: text } } });
      } else {
        emit({ SetText: { id: m.id, text, seq: m.seq } });
      }
    });
  }
  // A controlled field listens for its own edits even without an onInput:
  // the core counts every edit, and a model write must echo the latest
  // seq or the core drops it as stale.
  const mask = maskOf(view) | (view.controlled ? MASK.TEXT : 0);
  if (mask !== m.mask) {
    emit({ Listen: { id: m.id, events: mask } });
    m.mask = mask;
  }
  shell.configureMenu(m, view.menu, false);
  if (view.kind === 'dyn') {
    startDyn(m, view, win);
  } else if (view.kind === 'keyed') {
    startKeyed(m, view, win);
  } else {
    reconcile(m, view.children, win);
  }
}

/**
 * What a component's handlers made of it as it was mounted, which stays: a
 * surface is a button, a grid takes keys. A view that is to be the other
 * thing is mounted anew, so an app does not notice.
 */
function settledAs(view) {
  if (view.spec.name === 'Surface') return view.user.has('Invoked');
  if (view.spec.name === 'CellGrid') return view.values.get('mode') === 'readOnly';
  return true;
}

/** Whether `m` can show `view` without being remounted. */
function patchable(m, view) {
  const old = m.view;
  if (old instanceof Component || view instanceof Component) {
    if (old.spec !== view.spec) return false;
    if (!old.spec.plain) return settledAs(old) === settledAs(view);
    return [...old.values.keys()].every((name) => view.values.has(name) || old.spec.props.get(name).unset !== null);
  }
  if (old.kind !== view.kind || old.outside !== view.outside) return false;
  if (!!old.controlled !== !!view.controlled) return false;
  for (const name of old.props.keys()) {
    if (view.props.has(name)) continue;
    if (!UNSET.has(name)) return false;
    // An editor that loses its name is another one, as in the core: what the
    // user typed into the one before is not in it.
    if (name === 'AccessibilityLabel' && EDITORS.has(old.kind) && m.label !== '') return false;
  }
  return true;
}

/**
 * The props of a plain view that can be taken back, and the value that does.
 * Not those that a component around the view may give it too (a size, a
 * required mark): the wire cannot say that the view has none of its own.
 */
const UNSET = new Map(
  schema.defaults.props
    .flatMap((prop) => Object.entries(prop))
    .filter(([name]) => name !== 'ControlSize' && name !== 'AccessibilityRequired'),
);

/** The kinds the user types in. */
const EDITORS = new Set(['textInput', 'secureInput', 'textArea']);

/** Patch `m` to show `view`, or replace it. Returns the node now in place. */
function patch(parent, m, view, win, content) {
  if (patchable(m, view)) {
    configure(m, view, win, false, content);
    return m;
  }
  const fresh = mountInto(parent, view, m.id, win, content);
  remove(m);
  return fresh;
}

/** Remove a node and its subtree (the core removes the subtree). */
function remove(m) {
  if (dev !== null) dev.removed(m);
  forget(m);
  emit({ RemoveNode: { id: m.id } });
}

/** Drop the bookkeeping of a subtree. */
function forget(m) {
  forgetDownloads(m.id);
  nodes.delete(m.id);
  if (m.view.outside) guard('error while closing a view', () => m.view.outside.close());
  others.delete(m);
  repaired.delete(m);
  for (const child of m.children) forget(child);
  if (m.slots) for (const slot of m.slots.values()) for (const child of slot.children) forget(child);
  if (m.view.adapter) m.view.adapter.forget(m);
  shell.dropMenu(m, true);
  if (m.handle) m.handle._detach(m);
}

/** Whether a view passes its content through: a key in it counts outside. */
const passes = (view) => view instanceof Component && view.spec.name === 'ControlSizeScope';

/** No keys. */
const NONE = [];

/** The keys a view was given itself, of the outermost scope first. */
function ownKeys(view) {
  const { key, around } = view;
  if (around === undefined) return key === undefined || key === null ? NONE : [key];
  return key === undefined || key === null ? around : [...around, key];
}

/**
 * What tells a view from its siblings before anything is matched: the path of
 * all its keys, from the outermost scope to the view, and the view inside the
 * scopes. A scope given a closure is built for that, once, with what it asks
 * of handles held for its turn; its `content` is then shown when the scope is
 * mounted or patched.
 */
function known(view, win) {
  const own = ownKeys(view);
  if (!passes(view)) return { view, own, keys: own, inside: null, content: null, held: null };
  const outer = heldBack;
  const held = [];
  heldBack = held;
  try {
    const content = contentOf(view, win);
    const inside = content.known[0] ?? null;
    const keys = inside === null || inside.keys.length === 0 ? own : [...own, ...inside.keys];
    // Those of a scope in another one are done with that one's.
    if (outer !== null) outer.push(...held);
    return { view, own, keys, inside, content, held: outer === null ? held : null };
  } finally {
    heldBack = outer;
  }
}

/** Build what the scope `view` shows. */
function contentOf(view, win) {
  const [slot] = view.spec.slots;
  const given = view.slots.get(slot.name);
  const content = { known: NONE, show: null };
  if (typeof given !== 'function') {
    content.known = (given ?? []).map((v) => known(v, win));
    content.show = (host) => reconcile(host, given ?? [], win, content.known, true);
    return content;
  }
  let host = null;
  let views;
  let scope;
  const show = () => scope.run(() => reconcile(host, views, win, content.known, true));
  // It is mounted into the run that built it, which disposes it.
  followSlot(view, slot, given, win, (now) => {
    views = now;
    scope = createReactiveScope();
    if (host !== null) {
      scope.run(() => reconcile(host, views, win));
      return;
    }
    content.known = scope.run(() => views.map((v) => known(v, win)));
  });
  content.show = (to) => {
    host = to;
    show();
  };
  return content;
}

/** The path of the keys of a mounted child, with those in it now. */
function keysOf(m) {
  if (!passes(m.view)) return m.keys;
  const inside = contentIn(m);
  const inner = inside === null ? NONE : keysOf(inside);
  return inner.length === 0 ? m.keys : [...m.keys, ...inner];
}

/** The child of a mounted scope. */
const contentIn = (m) => m.slots?.values().next().value?.children[0] ?? null;

/**
 * One value for each path of keys, the same for equal ones: nothing for none,
 * the key itself for one, and for more an object of their own. So a path is
 * none of another length, whatever the keys are.
 */
function pathValues() {
  const paths = new Map();
  return (keys) => {
    if (keys.length < 2) return keys[0];
    let at = paths;
    for (const key of keys) {
      if (!at.has(key)) at.set(key, new Map());
      at = at.get(key);
    }
    return at;
  };
}

/**
 * Reconcile `host`'s children with `views`: each view takes over the child
 * that `claims` finds for it, and the others are mounted. Children move so
 * that only those outside the longest run that kept its order do.
 * `found`: what `known` says of each of them, if it was asked already.
 * `settled`: `host` is a scope that was matched by the whole path of keys,
 * so what is in it is matched too, whichever of them has which key now.
 */
function reconcile(host, views, win, found = views.map((v) => known(v, win)), settled = false) {
  const old = host.children;
  settled &&= old.length === 1 && views.length === 1;
  const path = pathValues();
  for (const m of old) {
    m.key = path(keysOf(m));
    if (passes(m.view)) m.name = nameIn(m);
  }
  const keys = found.map((v) => path(v.keys));
  const names = found.map(nameOf);
  const stays = settled || asTheyAre(old, found, keys, names);
  const from = stays ? null : claims(old, found, keys, names);
  const followedBy = stays ? null : arrange(host, from);
  const next = found.map(({ view, own, content, held: asked }, i) => {
    if (asked !== null) for (const effect of asked) effect();
    const before = old[stays ? i : from[i]];
    if (before !== undefined) before.inKeyed = host.keyed === true;
    const m = before === undefined ? mountInto(host, view, followedBy[i], win, content) : patch(host, before, view, win, content);
    m.keys = own;
    return m;
  });
  host.children = next;
}

/** Whether each child goes to the view in its place, which is most rebuilds: `claims` would say the same. */
function asTheyAre(old, views, keys, names) {
  if (old.length !== views.length) return false;
  for (let i = 0; i < old.length; i++) {
    const m = old[i];
    if (m.key !== keys[i] || (m.key === undefined && (m.name !== names[i] || worthOf(m, views[i]) === 0))) return false;
  }
  return true;
}

/**
 * Remove the children of `host` that no view takes, and move the others:
 * `from` has the index of each view's. Gives what each new one goes before.
 */
function arrange(host, from) {
  const old = host.children;
  const kept = new Set(from);
  old.forEach((child, i) => {
    if (!kept.has(i)) remove(child);
  });
  // Move them, the last first, so that what a child goes before is there.
  const stay = longestIncreasing(from);
  const followedBy = new Array(from.length); // the next child that is kept
  let before = null;
  for (let i = from.length - 1; i >= 0; i--) {
    followedBy[i] = before;
    if (from[i] < 0) continue;
    const m = old[from[i]];
    if (!stay.has(i)) insert(host, m, before);
    before = m.id;
  }
  return followedBy;
}

/** The prop a kind's nodes are known by where they have no key. */
const NAMED_BY = new Map([
  ['Field', 'label'],
  ['LabeledContent', 'label'],
  ['NavigableRow', 'label'],
  ['Section', 'title'],
]);

/** What one of a kind called `name` goes by: a field and a section may both be "Address". */
const named = (spec, name) => (typeof name === 'string' && name !== '' ? `${spec.name}\n${name}` : undefined);

/** What a form's row or section goes by without a key: its label or title. */
function nameOf({ view, inside }) {
  if (inside !== null) return nameOf(inside);
  if (!(view instanceof Component) || !NAMED_BY.has(view.spec.name)) return undefined;
  const value = view.values.get(NAMED_BY.get(view.spec.name));
  try {
    return named(view.spec, isReactive(value) ? untrack(() => read(value)) : value);
  } catch {
    return undefined; // reported where it is shown
  }
}

/** The same of a mounted scope: what is in it goes by now. */
function nameIn(m) {
  const inside = passes(m.view) ? contentIn(m) : null;
  return inside === null ? m.name : nameIn(inside);
}

/**
 * What a view may be the next of a mounted child for: 0 where it is not of
 * its kind, or a scope around another kind; less for one with nothing of the
 * user's in it.
 */
function worthOf(m, { view, inside }) {
  const old = m.view;
  const component = old instanceof Component || view instanceof Component;
  if (component ? old.spec !== view.spec : old.kind !== view.kind) return 0;
  if (inside) {
    const before = contentIn(m);
    if (before) return worthOf(before, inside);
  }
  return PLAIN.has(old.spec ? old.spec.name : old.kind) ? 1 : 2;
}

/** Kinds with nothing of the user's in them: less is lost with one. */
const PLAIN = new Set(['text', 'divider', 'spacer', 'image', 'progressBar', 'Text', 'Divider', 'Image', 'Icon', 'ProgressBar', 'ProgressView']);

/**
 * For each of `views` (as `known` tells of it), the index of the child of
 * `old` it takes over, or -1.
 * The rule is the core's (crates/aluminium-core/src/runtime/matching.rs): by
 * key; without one by name, where as many on each side have it; and then in
 * order, between the neighbours that matched, by kind. What it looks at goes
 * up with the length of the lists, but for the bounded search in `align`.
 */
function claims(old, views, keys, names) {
  const from = new Array(views.length).fill(-1);
  const taken = new Array(old.length).fill(false);
  const add = (o, n) => {
    from[n] = o;
    taken[o] = true;
  };
  const keyed = (n) => keys[n] !== undefined;
  const pool = new Map();
  old.forEach((m, o) => {
    if (m.key === undefined) return;
    if (!pool.has(m.key)) pool.set(m.key, { at: [], next: 0 });
    pool.get(m.key).at.push(o);
  });
  const seen = new Set();
  keys.forEach((key, n) => {
    if (key === undefined) return;
    if (seen.has(key)) warnTwice(views[n].keys?.length > 1 ? views[n].keys : key);
    seen.add(key);
    const free = pool.get(key);
    // Of one key twice, the first is the first and the second the second.
    if (free && free.next < free.at.length) add(free.at[free.next++], n);
  });

  const byName = (list) => {
    const at = new Map();
    list.forEach((name, i) => {
      if (name === undefined) return;
      if (at.has(name)) at.get(name).push(i);
      else at.set(name, [i]);
    });
    return at;
  };
  const oldNames = byName(old.map((m) => (m.key === undefined ? m.name : undefined)));
  for (const [name, now] of byName(names.map((name, n) => (keyed(n) ? undefined : name)))) {
    const before = oldNames.get(name);
    if (before?.length === now.length) now.forEach((n, i) => add(before[i], n));
  }

  const worth = (o, n) => worthOf(old[o], views[n]);
  const matched = [...from];
  const gone = [...taken];
  for (let start = 0; start < views.length; start++) {
    if (matched[start] >= 0) continue;
    let end = start;
    while (end < views.length && matched[end] < 0) end++;
    // What was after the one before these, or before the one after them.
    let between = [];
    for (let o = start > 0 ? matched[start - 1] + 1 : 0; o < old.length && !gone[o]; o++) between.push(o);
    if (between.length === 0 && end < views.length) {
      for (let o = matched[end] - 1; o >= 0 && !gone[o]; o--) between.push(o);
      between.reverse();
    }
    between = between.filter((o) => !taken[o] && old[o].key === undefined);
    const fresh = [];
    for (let n = start; n < end; n++) if (!keyed(n)) fresh.push(n);
    for (const [o, n] of align(between, fresh, worth)) add(o, n);
    start = end;
  }
  // In a list without keys or a form's rows that was all: a view that passed
  // the others is another one.
  const row = (view) => view instanceof Component && NAMED_BY.has(view.spec.name);
  const rowIn = ({ view, inside }) => (inside ? rowIn(inside) : row(view));
  const rowOf = (m) => (passes(m.view) && contentIn(m) ? rowOf(contentIn(m)) : row(m.view));
  if (!old.some((m) => m.key !== undefined || rowOf(m)) && !views.some((view, n) => keyed(n) || rowIn(view))) return from;
  // What has no name either is told by its order alone. One that has is not:
  // a field that left and another that came elsewhere are two fields.
  const left = [];
  old.forEach((m, o) => {
    if (!taken[o] && m.key === undefined && m.name === undefined) left.push(o);
  });
  const rest = [];
  from.forEach((o, n) => {
    if (o < 0 && !keyed(n) && names[n] === undefined) rest.push(n);
  });
  for (const [o, n] of align(left, rest, worth)) add(o, n);
  return from;
}

/** The most comparisons `align` makes for the changed middle of a list. */
const MOST_COMPARED = 1 << 16;

/**
 * The most of `old` and `next` that pair up in order: first of what is worth
 * most, then of the rest. `worth(o, n)` is 0 for two that cannot.
 */
function align(old, next, worth) {
  const pairs = [];
  let start = 0;
  let oldEnd = old.length;
  let nextEnd = next.length;
  while (start < oldEnd && start < nextEnd && worth(old[start], next[start]) > 0) {
    pairs.push([old[start], next[start]]);
    start++;
  }
  while (oldEnd > start && nextEnd > start && worth(old[oldEnd - 1], next[nextEnd - 1]) > 0) {
    pairs.push([old[--oldEnd], next[--nextEnd]]);
  }
  const rows = oldEnd - start;
  const columns = nextEnd - start;
  if (rows === 0 || columns === 0) return pairs;
  if (rows * columns > MOST_COMPARED) {
    // Too many to search: what is in the same place.
    for (let i = 0; i < Math.min(rows, columns); i++) {
      if (worth(old[start + i], next[start + i]) > 0) pairs.push([old[start + i], next[start + i]]);
    }
    return pairs;
  }
  // The longest common subsequence, one of worth 2 counting for more than
  // all of worth 1 together.
  const most = new Uint32Array((rows + 1) * (columns + 1));
  const at = (o, n) => o * (columns + 1) + n;
  const both = (o, n) => {
    const w = worth(old[start + o], next[start + n]);
    return w === 0 ? 0 : (w === 2 ? Math.min(rows, columns) + 1 : 1) + most[at(o + 1, n + 1)];
  };
  for (let o = rows - 1; o >= 0; o--) {
    for (let n = columns - 1; n >= 0; n--) {
      most[at(o, n)] = Math.max(both(o, n), most[at(o + 1, n)], most[at(o, n + 1)]);
    }
  }
  for (let o = 0, n = 0; o < rows && n < columns; ) {
    const here = most[at(o, n)];
    if (here === 0) break;
    if (both(o, n) === here) pairs.push([old[start + o++], next[start + n++]]);
    else if (most[at(o + 1, n)] === here) o++;
    else n++;
  }
  return pairs;
}

let warnedTwice = false;

/** Say once that a list has a key twice. */
function warnTwice(key) {
  if (warnedTwice) return;
  warnedTwice = true;
  console.warn(`the key ${JSON.stringify(key)} is on two views of one list, so they are told apart by their order alone: a key must be unique among its siblings`);
}

function startDyn(m, view, win) {
  const builder = view.builder;
  createEffect(() => {
    let child = null;
    try {
      child = withWindow(win, () => {
        const out = builder();
        if (out && typeof out.then === 'function') {
          throw new Error('got a Promise instead of a view: a Dyn builder must return the view itself');
        }
        return toView(out);
      });
    } catch (e) {
      report('error in Dyn builder', e);
    }
    untrack(() => reconcile(m, child ? [child] : [], win));
  });
}

function startKeyed(m, view, win) {
  createEffect(() => {
    let items;
    let keys;
    let views;
    try {
      ({ items, keys, views } = withWindow(win, () => {
        const items = Array.from(view.items());
        const keys = items.map((item, i) => view.keyOf(item, i));
        const views = items.map((item, i) => toView(view.render(item, i)));
        return { items, keys, views };
      }));
      void items;
    } catch (e) {
      report('error in List builder', e);
      return;
    }
    untrack(() => {
      // A row goes by the list's key for it, and then by its view's.
      const found = views.map((v, i) => {
        const row = known(v, win);
        const same = row.keys === row.own;
        row.own = row.own.length === 0 ? [keys[i]] : [keys[i], ...row.own];
        row.keys = same ? row.own : [keys[i], ...row.keys];
        return row;
      });
      reconcile(m, views, win, found);
    });
  });
}

/** Indexes (into `seq`) of a longest strictly increasing run of non-negative values. */
function longestIncreasing(seq) {
  const tails = [];
  const prev = new Array(seq.length).fill(-1);
  for (let i = 0; i < seq.length; i++) {
    if (seq[i] < 0) continue;
    let lo = 0;
    let hi = tails.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (seq[tails[mid]] < seq[i]) lo = mid + 1;
      else hi = mid;
    }
    if (lo > 0) prev[i] = tails[lo - 1];
    tails[lo] = i;
  }
  const out = new Set();
  let i = tails.length ? tails[tails.length - 1] : -1;
  while (i >= 0) {
    out.add(i);
    i = prev[i];
  }
  return out;
}

// ---------------------------------------------------------------------------
// Events.

function call(m, slot, value) {
  const handler = m.on[slot];
  if (!handler) return;
  try {
    handler(value);
  } catch (e) {
    report(`error in ${SLOTS[slot][1]} handler`, e);
  }
}

// Changes follow the request number, even after the page changes. A late
// question, on the other hand, must release the engine's pending decision.
const downloads = new Map();

function forgetDownloads(id) {
  for (const [number, item] of downloads) if (item.id === id) downloads.delete(number);
}

function endDownloads() {
  downloads.clear();
  emit('EndDownloads');
}

function downloadAnswer(value) {
  if (value === 'refuse') return 'Refuse';
  if (value === 'ask') return { Ask: { name: null } };
  const path = value?.path;
  const p = typeof path === 'string' ? { Utf8: path }
    : path instanceof Uint8Array ? { Unix: Array.from(path) }
    : path instanceof Uint16Array ? { Windows: Array.from(path) } : null;
  if (!p || (value.overwrite !== undefined && typeof value.overwrite !== 'boolean')) {
    throw new ViewError('onDownload must return ask, refuse or a path with optional overwrite');
  }
  return { Save: { path: p, overwrite: value.overwrite ?? false } };
}

function downloadRequested(m, id, subject, { download, user_initiated, ...fields }) {
  const send = (answer) => emit({ AnswerDownload: { id, download, answer } });
  const handler = m?.view.user?.get('DownloadRequested');
  if (!handler || (subject !== undefined && subject !== m.subject)) return send('Refuse');
  const item = { id, cancelled: false };
  downloads.set(download, item);
  const live = () => downloads.get(download) === item && !item.cancelled;
  const fail = (error) => {
    if (!live()) return;
    send('Refuse');
    report('error in onDownload handler', error);
  };
  const answer = (value) => {
    if (!live()) return;
    try {
      send(downloadAnswer(value));
    } catch (error) {
      fail(error);
    }
  };
  try {
    const value = handler({
      ...fields, download, userInitiated: user_initiated,
      onChange(f) { if (live()) item.listener = f; },
      cancel() {
        if (!live()) return;
        item.cancelled = true;
        emit({ CancelDownload: { id, download } });
      },
    });
    if (typeof value?.then === 'function') Promise.resolve(value).then(answer, fail);
    else answer(value);
  } catch (error) {
    fail(error);
  }
}

function downloadChanged(id, { download, state }) {
  const item = downloads.get(download);
  if (!item || item.id !== id) return;
  if (!state.Running) downloads.delete(download);
  if (!item.listener) return;
  const change = state.Running ? { state: 'running', ...state.Running }
    : state.Finished ? { state: 'finished', path: shell.path(state.Finished.path) }
    : state.Failed ? { state: 'failed', ...state.Failed } : { state: 'cancelled' };
  try {
    item.listener(change);
  } catch (error) {
    report('error in download onChange handler', error);
  }
}

function nodeEvent({ id, seq, subject, kind }) {
  const m = nodes.get(id);
  if (kind.DownloadRequested || kind.DownloadChanged) {
    if (m) handlerWindow = m.win;
    if (kind.DownloadRequested) return downloadRequested(m, id, subject, kind.DownloadRequested);
    return downloadChanged(id, kind.DownloadChanged);
  }
  if (!m) return;
  handlerWindow = m.win;
  if (m.view instanceof Component) return componentEvent(m, seq, kind, subject);
  if (kind === 'Clicked') return call(m, 'click');
  if (kind === 'Submitted') return call(m, 'submit');
  const [name, value] = Object.entries(kind)[0];
  switch (name) {
    case 'TextChanged':
      // Record the edit's seq first: a controlled input's answer echoes it.
      m.seq = seq;
      return call(m, 'input', value.text);
    case 'Toggled':
      return call(m, 'toggle', value);
    case 'ValueChanged':
      return call(m, 'change', value);
    case 'SelectionChanged':
      return call(m, 'select', value);
    case 'HoverChanged':
      return call(m, 'hover', value);
    case 'FocusChanged':
      return call(m, 'focus', value);
    case 'KeyDown':
      return call(m, 'keyDown', { key: value.key, modifiers: value.modifiers });
    case 'Pointer':
      return call(m, 'pointer', pointerEvent(value));
    case 'AccessibilityAdjusted':
      return call(m, 'adjust', value);
    default:
      return undefined;
  }
}

const pointerEvent = ({ phase, x, y, button, modifiers, click_count }) => ({
  phase: apiName(phase),
  x,
  y,
  button: button === null ? null : apiName(button),
  modifiers,
  clickCount: click_count,
});

function windowEvent(id, kind) {
  const win = windows.get(id);
  if (!win) {
    if (kind === 'CloseRequested' && kept.delete(id)) emit({ CloseWindow: { window: id } });
    return;
  }
  handlerWindow = win;
  if (kind === 'CloseRequested') {
    let close = true;
    if (win.onCloseRequested) {
      try {
        close = win.onCloseRequested() !== false;
      } catch (e) {
        report('error in onCloseRequested handler', e);
      }
    }
    if (close) closeWindow(win);
    return;
  }
  const [name, value] = Object.entries(kind)[0];
  if (name === 'Resized') win.size.set({ width: value.width, height: value.height });
  else if (name === 'AppearanceChanged') win.appearance.set(value === 'Dark' ? 'dark' : 'light');
}

function dispatch(events) {
  if (typeof events === 'string') events = JSON.parse(events);
  if (watchEvents !== null) events = watchEvents(events);
  if (dev !== null) events = dev.events(events);
  for (const event of events) {
    // Each event is its own batch, as in the core: effects run once per
    // event, after its handler.
    batch(() => {
      if (event.Node) nodeEvent(event.Node);
      else if (event.Window) windowEvent(event.Window.window, event.Window.kind);
      else if (event.Timer && isNodeTimer(event.Timer.id)) nodeTimer(event.Timer.id);
      else if (event.Timer) {
        const timers = globalThis[TIMERS];
        try {
          if (timers) timers.fire(event.Timer.id);
        } catch (e) {
          report('uncaught error in timer callback', e);
        }
      } else if (event.Rejected && event.Rejected.error && event.Rejected.error.Font) {
        const { family, reason } = event.Rejected.error.Font;
        report('registerFont()', `font family ${JSON.stringify(family)}: ${reason}`);
      } else if (event.Undeliverable) {
        const { event: name, error } = event.Undeliverable;
        report('an event from the core was lost (a bug in aluminium)', `${name}: ${error}`);
      } else if (!event.Rejected) {
        shell.shellEvent(event);
      } else {
        rejected(event.Rejected);
      }
    });
    handlerWindow = null;
  }
  flushOps();
}

/**
 * The core refused the op at the place `at` of a batch, and only that. What the
 * app asked for with it has no answer, and the widgets that are `stale` for it,
 * or may be, get their record once more. A host of an earlier wire says only why.
 */
function rejected({ error, batch, op: at, node, request, lost, stale = [], name = '' }) {
  if (error === 'Quitting') shell.settleRequests(() => true);
  // The one that has the id already goes on, and so does who waits for it.
  else if ((request ?? null) !== null && error.DuplicateRequest === undefined) shell.refusedRequest(request);
  if (batch?.generation === generation) {
    // The place 0 is that of the whole batch.
    if (at === 0) noneOf(batch.number);
    else if (error.Unreadable !== undefined && (node ?? null) === null && !ABOUT_NO_RECORD.has(name)) missedOf(batch.number);
  }
  if (error.WindowKept !== undefined) kept.add(error.WindowKept);
  const why = JSON.stringify(error);
  // Whether the app heard this already, when the same record was refused before.
  let heard = false;
  let news = false;
  for (const id of stale) {
    const m = nodes.get(id);
    if (!m) continue;
    missed(m, batch.number);
    const again = !!m.whole?.waits;
    if (again && m.said === why) heard = true;
    else news = true;
    if (again) m.said = why;
  }
  const what = nodes.get(node)?.view.spec?.name;
  const place = batch ? ` (${name ? `${name}, ` : ''}op ${at} of batch ${batch.number}${what ? `, ui.${what}` : ''}${lost ? `, and ${lost} for it` : ''})` : '';
  const say = () => (!heard || news) && report('the core refused an op (a bug in aluminium)', why + place);
  if (batch && error !== 'Quitting' && outsider?.refused({ error, batch: batch.number, node, ofRecord: OF_RECORDS.includes(name) && stale.includes(node), name, unnamed: at === 0 || isUnnamed(error, node ?? null, name), say })) return;
  say();
}

/** The windows that the core did not close, as the one to follow them did not
 *  open: they are none of the app's any more, and close when the user asks. */
const kept = new Set();

// ---------------------------------------------------------------------------
// Startup.

const declared = [];
let started = false;
/** Whether the app runs: from `start` until its last window or the host ends it. */
let live = false;

function loaded() {
  started = true;
  return declared.length;
}

function start() {
  started = true;
  live = true;
  // Roots build when the app runs, as Rust's window builders do.
  const opening = declared.splice(0).map((w) => ({ ...w, win: createWindow(w.options) }));
  for (const { win, options, root } of opening) openWindow(win, options, root);
  for (const bind of binds.splice(0)) bind();
  binds = null;
  flushOps();
  if (dev !== null) dev.started();
}

/** How many nodes, requests, callbacks, views of cells and scopes the runtime keeps. */
function held() {
  const { callbacks, requests } = shell.held();
  return { nodes: nodes.size, alerts: requests, windows: windows.size, callbacks, cells: heldCells(), scopes: __liveScopes() };
}

host().attach({ loaded, start, dispatch, stop, held, capabilities: setCapabilities, ofTheGone: (error) => ofTheGone.has(error) });

function guard(context, f) {
  try {
    return f();
  } catch (e) {
    report(context, e);
    return undefined;
  }
}

/** Do what follows for the window `id`: its alerts and dialogs are its. */
function handling(id) {
  handlerWindow = windows.get(id) ?? null;
}

// ---------------------------------------------------------------------------
// The seam for a renderer that matches views itself (packages/aluminium-react).
// It gives components, as the app's code does, and says which node shows which;
// what a kind takes, what its props are on the wire and what its events give
// stays here. Nothing else of the package is for it.

/** Whether two props say the same: values by what is in them, functions and signals by which they are. */
function saysTheSame(a, b) {
  if (Object.is(a, b)) return true;
  if (typeof a !== 'object' || typeof b !== 'object' || a === null || b === null || isReactive(a) || isReactive(b)) return false;
  const kind = Object.getPrototypeOf(a);
  if (kind !== Object.getPrototypeOf(b) || (kind !== Object.prototype && kind !== Array.prototype && kind !== null)) return false;
  const names = Object.keys(a);
  return names.length === Object.keys(b).length && names.every((name) => name in b && saysTheSame(a[name], b[name]));
}

const sameMaps = (a, b) => a.size === b.size && [...a].every(([name, value]) => b.has(name) && saysTheSame(value, b.get(name)));

/** Whether something of `view` is followed, and needs a scope that ends with it. */
const isFollowed = (view) =>
  view.rows !== undefined || view.menu !== undefined || isReactive(view.theme) || [view.values, view.client, view.layout].some((map) => [...map.values()].some(isReactive));

/** Whether the select or picker `now`, which was `before`, is of something else (see `patch`). */
function isOther(before, now) {
  const name = EDITED.get(now.spec.name);
  if (name === undefined) return false;
  if (name === 'selected' && !saysTheSame(before.values.get('items'), now.values.get('items'))) return true;
  const [a, b] = [before.values.get(name), now.values.get(name)];
  return a !== b && (isSignal(a) || isSignal(b));
}

const NOT_OURS = { show() {} };
const NOBODYS = new Set();

/** Their `id` is no node's. */
const ABOUT_REQUESTS = new Set(['ShowAlert', 'ShowFileDialog', 'ShowDialog', 'CloseDialog', 'StartTimer', 'StopTimer', 'Batch']);

/** What `make` gives belongs to no version of the app's code. */
const nobodys = (make) => (dev === null ? make() : dev.kept(make));

/** A prop or a child that an element of React's is refused for: `<Button>` there, `ui.Button()` here. */
class Refusal extends TypeError {}
const asRefusal = (e) => (e instanceof ViewError ? new Refusal(e.message.replace(/^ui\.(\w+)(\(\))?/, '<$1>')) : e);

/** @internal */
export const __renderer = Object.freeze({
  Refusal,
  /**
   * A view whose children somebody else keeps: a column. `content.open(id, win)`
   * runs when the node `id` is made, before it is shown, and `content.close()`
   * when it goes, with all that is in it: nothing in it is to be removed then.
   *
   * What dev mode asks of the content that a new version gives a window:
   * `settle()` does what it still has to do, before the new version is tried;
   * `trial(win)` throws if it could not be shown, and shows nothing;
   * `follows(content)`: whether it can go on in the place of `content`;
   * `take(content, anew)` has it do that, with nothing that it has by then if
   * `anew`; and `shown(mark)` shows all that was taken, by the code with that
   * mark, and says what did not go on.
   */
  outside: (content) => Object.assign(new V('column'), { outside: content }),
  /** Whether there is a component `kind`. */
  has: (kind) => kind in ui || Object.hasOwn(BUILDERS, kind),
  /**
   * The component `kind` with `props`, checked. Its children are not given. Of a
   * list or a table, `cells` renders the views in its rows: `views` has, by slot (0
   * for a list's accessory, else the column's id), the function of the item that
   * gives what one shows, or nothing. `host.show(entry, id, slot)` gives the view that
   * holds it, once the row is on screen. `host.whenFilled(id, attach)` is to call `attach` when all of
   * that is there. `host.settled(cells, isRow, ask, later)` hears that rows changed: by
   * then `isRow(entry, id)` says which are still there, `entry.item` is what one is
   * of, `entry.made` counts how often that may have changed, and `entry.failed` says
   * that its row is still of the last item, as this one could not be shown.
   * `ask()` gives a number: `host.answered` runs with that one, or a higher one,
   * once the core has had all that was queued, and what it says to that has arrived.
   * `later(then)` runs `then` with the next one asked for, or when the list goes.
   * `cells.rowsAre(isRow)` hears that other rows may be there, or enabled, before the
   * batch with them goes and before the selection is read: `isRow(key)` says whether
   * the core takes a key as selected.
   */
  component(kind, props, cells) {
    try {
      // Its handle comes later, if it has one. What it may be told of is settled when it is shown.
      if (kind === 'CellGrid') return tellsHandle(ui.CellGrid(props));
      if (cells === undefined) return new Component(specOf(kind), props, []);
      const view = ui[kind](props);
      view.rows.props.cells = cells;
      return view;
    } catch (e) {
      throw asRefusal(e);
    }
  },
  /** The items of the first `n` rows of the list or table `view` in `win`: throws
   *  what making these rows throws. */
  firstRows(view, win, n) {
    try {
      return firstRows(view, win, n);
    } catch (e) {
      throw asRefusal(e);
    }
  },
  /** Make the node of `view`, detached. If that fails, there is none. `users`:
   *  the two-way props that only have a first value. */
  mount(view, win, users) {
    const id = nextNode;
    const scope = isFollowed(view) ? contentScope(win).run(() => createReactiveScope()) : null;
    try {
      const m = buildApart(scope ?? contentScope(win), win, () => mountDetached(view, win, NOT_OURS));
      m.outsideScope = scope;
      m.users = users;
      return m;
    } catch (e) {
      const m = nodes.get(id);
      if (m) remove(m);
      if (scope) dispose(scope, 'a view');
      throw asRefusal(e);
    }
  },
  /** Whether the node `m` can go on as `view`, which is of its kind. */
  fits: (m, view) =>
    // A grid of `component` has listened from the start, so it may take keys from any time on.
    (view.spec.name === 'CellGrid' && m.view.spec === view.spec) || patchable(m, view),
  /**
   * The node `m` shows `view` from now on: only what differs is written, and
   * the props named in `again`. It is of the same thing as before, unless a
   * signal that it edits is another one, or a select has other items: a
   * choice on its way was made among those before.
   *
   * `users` names the two-way props whose value is the user's: what `view` has
   * of these is not written. With `all` everything else is, as the core may not
   * have it, but for a record: that is made good by itself (see `missed`).
   */
  patch(m, view, again, users = NOBODYS, all = false) {
    const old = m.view;
    m.users = users;
    const record = RECORDS.get(view.spec.name) ?? NOBODYS;
    if (all) {
      m.style = '-'; // no style, and no theme
      if (m.theme !== null) m.theme = '-';
      if (m.menu && record === NOBODYS) m.menu.sent = '-';
    }
    const sameLayout = sameMaps(old.layout, view.layout) && saysTheSame(old.style, view.style);
    const sameMenu = saysTheSame(old.menu, view.menu);
    const differs = (map) => {
      for (const name of new Set([...old[map].keys(), ...view[map].keys()])) {
        const [before, now] = [old[map].get(name), view[map].get(name)];
        if ((isReactive(before) || isReactive(now)) && !saysTheSame(before, now)) return true;
      }
      return false;
    };
    // Something followed came or went: all that is followed is followed anew.
    const anew =
      all || view.rows !== undefined || !sameMenu || differs('values') || differs('client') || (!sameLayout && old.layout.size + view.layout.size > 0)
      || (old.theme !== view.theme && (isReactive(old.theme) || isReactive(view.theme)));
    if (anew) {
      if (m.outsideScope) dispose(m.outsideScope, 'a view');
      m.outsideScope = isFollowed(view) ? contentScope(m.win).run(() => createReactiveScope()) : null;
    }
    const other = isOther(old, view);
    const kept = (part, name) => {
      if (part === 'values' && users.has(name)) return true;
      if (part === 'layout') return !all && sameLayout && !(anew && view.layout.size > 0);
      if (part === 'menu') return !all && sameMenu && !(anew && view.menu !== undefined);
      if (part === 'theme') return !anew && isReactive(view.theme);
      const value = view[part].get(name);
      if (isReactive(value)) return !anew;
      // A choice that is dropped may be in the core already.
      if (other && part === 'values' && name === EDITED.get(view.spec.name) && view.writeback.size > 0) return false;
      if (all && !(part === 'values' && record.has(name))) return false;
      return !again?.has(name) && old[part].has(name) && saysTheSame(old[part].get(name), value);
    };
    buildApart(m.outsideScope ?? contentScope(m.win), m.win, () => configure(m, view, m.win, false, { ...NOT_OURS, kept, another: () => other }));
    if (!all) return;
    emit({ Listen: { id: m.id, events: m.mask } });
    // Nor may what was taken back have arrived.
    for (const [name, { stream }] of view.spec.props) {
      if (!stream && !view.values.has(name) && !users.has(name) && !record.has(name)) setProp(m, name, 'Null');
    }
    for (const name of view.spec.client.values()) if (!view.client.has(name)) emit({ SetProp: { id: m.id, prop: { [name]: unsetClientProp(name) } } });
    if (view.menu === undefined && view.spec.hasMenu && record === NOBODYS) emit({ SetContextMenu: { id: m.id, entries: [] } });
  },
  /** Put `child`, or move it, before the node `before` (null: last) in the
   *  node `id`, or in its slot `slot`. A builder's node has children, and no slots. */
  place: (id, slot, child, before) => insert({ id, slot: nodes.get(id)?.view.spec?.plain ? undefined : slot }, child, before === null ? null : before.id),
  /** Take the node `id` out, with all that is in it. */
  remove: (id) => emit({ RemoveNode: { id } }),
  /** Take out all that is in the node `id`, known here or not, and the nodes `also`. */
  empty: (id, also) => emit({ RemoveChildren: { id, also } }),
  focus: (m) => emit({ Focus: { id: m.id } }),
  /** Have `who` hear of what is sent and refused (see `outsider`). */
  watch(who) {
    outsider = who;
  },
  /** The node that `op` is about, as the core counts it, or undefined. */
  nodeOf(op) {
    if (op instanceof RawOp) return op.rowsOf;
    const [name, fields] = Object.entries(op)[0];
    if (ABOUT_REQUESTS.has(name)) return undefined;
    return name.startsWith('Insert') ? fields.child : (fields.target?.Node ?? fields.id);
  },
  /** The number of the batch that takes what is queued now. */
  next: () => batchesSent + 1,
  /** The value that `value` has now, where it is a signal. */
  now: (value) => (isReactive(value) ? untrack(() => read(value)) : value),
  /** `m` is gone, here and in the core. Of what is in it nothing is known here. */
  forget(m) {
    forget(m);
    if (m.outsideScope) dispose(m.outsideScope, 'a view');
    m.outsideScope = null;
  },
  /** Give `handle` to the node `m`, which had none. */
  handle(m, handle) {
    m.view.handle = m.handle = handle;
    handle._attach(m);
  },
  /** A handle for a component of the `kind`, with what that adds. It is that one's,
   *  whichever node shows it and whichever code runs, until `endHandle`. */
  makeHandle: (kind) => nobodys(() => Object.assign(ui[kind]?.handle?.() ?? component(kind).handle(), { _stays: true })),
  /** The component of `handle` is gone for good: a call on it does nothing. */
  endHandle: (handle) => handle._end(),
  /** A view that fills its window, as the only one in it does. */
  fill: fillWindow,
  /** The slots of a `kind`: `{ name, single }`, and `main`: the name of the one that takes its children, or null. */
  slots: (kind) => ({ all: specOf(kind).slots, main: specOf(kind).main?.name ?? null }),
  /** What the kind's events are to its props: `handlers`, event by prop; `reported`, two-way prop by event. */
  events: (kind) => {
    const { handlers, reported } = specOf(kind);
    return { handlers, reported };
  },
  /** Run `f` before the next batch goes, once for each `who`. */
  beforeFlush,
  /** The name of the breakpoint of a window that is `width` wide. */
  breakpoint: breakpointOf,
  /** `showDialog`, for a dialog that is a part of what is shown: it stays when dev mode replaces the code. */
  showDialog: (options) => nobodys(() => shell.showDialog(options, true)),
  /** Whether the app runs in dev mode. */
  inDevMode: () => dev !== null,
  /**
   * What `make` gives. In dev mode it is the object of the version before, where
   * the same lines of the app made one. `swap(object)` is then to give it what is
   * new, and called again to take that back: the new version may fail yet.
   */
  lasting: (make, swap) => (dev === null ? make() : dev.lasting(make, swap)),
  /** Where the files of the `stack`, and `files`, have the package `name`: each copy once. Nothing under `alu`, which reads no packages. */
  copiesOf: (name, stack, files) => host().copiesOf?.(name, stack, files) ?? [],
  report,
});

/**
 * What the package's other modules use of this one. They are evaluated
 * before it, so they read this when they are called.
 * @internal
 */
export const __internals = {
  endDownloads,
  Component,
  V,
  ViewError,
  WINDOW_DEFAULT,
  act,
  actOn,
  alertOptions,
  beforeFlush,
  buildApart,
  buildRoot,
  /** Whether who else keeps nodes renders now. */
  rendering: () => !!outsider?.busy(),
  contentScope,
  claims,
  busyWindow,
  capabilities,
  closeWindow,
  component,
  componentEvent,
  configure,
  createWindow,
  declareCommands,
  declared,
  dev: () => dev,
  dispose,
  emit,
  emitApart,
  isApart,
  emitRaw,
  emitSelection,
  live: () => live,
  selectAgain,
  sendAlone,
  batchNow,
  newGeneration,
  renumber,
  sendWhole,
  fillWindow,
  flushOps,
  flushTurn,
  followTheme,
  forget,
  guard,
  handle: (kind) => new Handle(kind),
  handling,
  host,
  isReactive,
  isSignal,
  ofAnother,
  switches,
  switchOver,
  rowsFrom,
  maker,
  makeWindow,
  mountDetached,
  moveWindow,
  nodes,
  num,
  onCleanup,
  opened,
  openWindow,
  patchable,
  primary,
  propsOf,
  read,
  reconcile,
  /** The host ended the script in the middle of something (dev.js). */
  recover() {
    buildDepth = 0;
    currentWindow = null;
    handlerWindow = null;
    inTurn = false;
    flushQueued = false;
  },
  remove,
  report,
  schedule,
  /** Turn dev mode on (dev.js). */
  setDev(d) {
    dev = d;
  },
  showWindow,
  showWireAlert,
  slotView,
  wireButtons,
  wireEnum,
  wireKey,
  trimKeys,
  unowned,
  windowOf,
  windowOptions,
  windows,
  withWindow,
};

/**
 * Which builder or method covers each node kind, prop and node event of the core's
 * vocabulary. The parity test checks this against the schema the core
 * exports, so the JS API cannot silently fall behind the Rust one.
 * @internal
 */
export const __coverage = {
  kinds: {
    Column: 'Column',
    Row: 'Row',
    Spacer: 'Spacer',
    Label: 'Text',
    Button: 'Button',
    TextInput: 'TextInput',
    Checkbox: 'Checkbox',
    Slider: 'Slider',
    Scroll: 'Scroll',
    TextArea: 'TextArea',
    Image: 'Image',
    ProgressBar: 'ProgressBar',
    Select: 'Select',
    Switch: 'Switch',
    RadioGroup: 'RadioGroup',
    NumberInput: 'NumberInput',
    Divider: 'Divider',
    Surface: 'Surface',
    SecureInput: 'SecureInput',
    Shape: 'Shape',
  },
  props: {
    Text: 'text',
    Placeholder: 'placeholder',
    Checked: 'checked',
    Value: 'value',
    Range: 'range',
    Enabled: 'enabled',
    FontSize: 'fontSize',
    Bold: 'bold',
    TextColor: 'color',
    Wrap: 'wrap',
    Align: 'textAlign',
    Source: 'src',
    Symbol: 'symbol',
    ImageTint: 'tint',
    Fit: 'fit',
    Indeterminate: 'indeterminate',
    Items: 'items',
    Selected: 'selected',
    Step: 'step',
    Background: 'background',
    BorderColor: 'borderColor',
    BorderWidth: 'borderWidth',
    CornerRadius: 'cornerRadius',
    Material: 'material',
    FontFamily: 'fontFamily',
    Clickable: 'clickable',
    Hoverable: 'hoverable',
    AccessibilityLabel: 'accessibilityLabel',
    AccessibilityHelp: 'accessibilityHelp',
    AccessibilityRole: 'accessibilityRole',
    AccessibilityHidden: 'accessibilityHidden',
    AccessibilityIdentifier: 'testId',
    Hidden: 'hidden',
    Focusable: 'focusable',
    KeyEquivalent: 'keyEquivalent',
    ButtonRole: 'role',
    ButtonStyle: 'buttonStyle',
    ControlSize: 'controlSize',
    Tooltip: 'tooltip',
    LineLimit: 'lineLimit',
    Truncation: 'truncation',
    Selectable: 'selectable',
    ContextMenu: 'contextMenu',
    PointerEvents: 'pointerEvents',
    Cursor: 'cursor',
    Shadow: 'shadow',
    Opacity: 'opacity',
    CornerRadii: 'cornerRadii',
    Path: 'path',
    Fill: 'fill',
    Stroke: 'stroke',
    FontWeight: 'fontWeight',
    LineHeight: 'lineHeight',
    AccessibilitySelected: 'accessibilitySelected',
    AccessibilityRequired: 'accessibilityRequired',
    Borderless: 'borderless',
    ScrollBars: 'scrollBars',
    Figures: 'figures',
    TextTabKey: 'tabKey',
    FocusRing: 'focusRing',
    Gradient: 'gradient',
    AccessibilityRange: 'accessibilityRange',
  },
  events: {
    Clicked: 'onClick',
    TextChanged: 'onInput',
    Submitted: 'onSubmit',
    Toggled: 'onToggle',
    ValueChanged: 'onChange',
    SelectionChanged: 'onSelect',
    HoverChanged: 'onHover',
    FocusChanged: 'onFocus',
    KeyDown: 'onKeyDown',
    Pointer: 'onPointer',
    AccessibilityAdjusted: 'onAdjust',
  },
  /** The prototype the prop methods live on. */
  viewPrototype: V.prototype,
  /** The wire form of `run()`'s and `showAlert()`'s options. */
  windowOptions,
  alertOptions,
  wireTheme,
  /** The name of the slot a component takes as children, if it has one. */
  mainSlotOf: (name) => (specOf(name).main ? specOf(name).main.name : null),
  /** Every prop and handler some component of `ui` takes. */
  componentNames: () =>
    Object.keys(ui)
      .filter((name) => schema.composites.some((c) => c.name === name))
      .flatMap((name) => {
        const { props, client, handlers } = specOf(name);
        return [...props.keys(), ...client.keys(), ...handlers.keys()];
      }),
  /** Have `watch` see each batch that is sent, as JSON: a text it returns is sent instead. */
  watchSent(watch) {
    watchSent = watch;
  },
  /** Have `watch` see each batch of events: what it returns is handled. */
  watchEvents(watch) {
    watchEvents = watch;
  },
  dispatch,
  watchReports(watch) {
    watchReports = watch;
  },
  /** The nodes there are, by id, and the events each is listened to for. */
  nodes: () => new Map([...nodes].map(([id, m]) => [id, m.mask])),
  held,
  /**
   * The op batch that mounting `view` would send, captured instead of
   * sent: the parity test checks what each builder and setter emits.
   */
  render(view) {
    const saved = pending;
    pending = [];
    const win = {
      id: 0,
      open: true,
      scope: createReactiveScope(),
      size: createSignal({ width: 0, height: 0 }),
      appearance: createSignal('light'),
      rootNode: null,
    };
    try {
      buildApart(win.scope, win, () => forget(mountDetached(toView(view), win)));
      return JSON.parse(`[${bodyOf(pending)}]`);
    } finally {
      pending = saved;
      win.scope.dispose();
    }
  },
};
