// aluminium/dev.js — dev mode: the app's code is replaced while it runs
// (docs/TYPESCRIPT.md, "Dev mode"; docs/design/DEV_MODE.md, §3 to §5).
//
// A host turns it on by calling `install` before it evaluates the app. No
// other module of the package imports this one, and evaluating it does
// nothing, so an app that is not in dev mode never has any of it.
//
// A generation is one evaluation of the app's own modules. A reload makes a
// new one next to the one that runs, in steps: its modules are evaluated,
// its windows' roots are called, and only then, in one turn, the old one
// ends and its nodes are patched with the new views. What fails before that
// turn is dropped, and nothing of the running app was touched.
//
// Which generation some code belongs to is read off its stack: a host gives
// the modules of generation 3 names with a mark in them (`marked` below).
//
//   interface DevHost {
//     load(generation): Promise<void> | void; // evaluate the entry module
//     root: string;                  // the directory reloadable files are in,
//                                    // as in the names of modules, with a
//                                    // separator at the end
//     entry: string;                 // the entry module, relative to it
//     source(generation, path): string | null; // a file's text; `path` is
//                                    // relative to the root, with `/`
//     importOf(generation, name): Place | null; // where a file of the app
//                                    // imports `name`
//     mapStack(stack): string;       // to positions in the original source
//     failure(error): Partial<DevError>; // what its loader knows of `error`
//     reply(json): void;             // a message to the session
//     now(): number;                 // milliseconds
//     clock?: { set, clear };        // real timers, for the time a load has
//     timers: [start, stop][];       // names of globals, for functions
//   }

import { __internals as I } from './index.js';
import { __detached, __owned, __recover, __watchRuns, batch, createScope } from './reactive.js';
import * as shell from './shell.js';

/** The mark in a module's name: QuickJS, Node, Bun. */
const MARK = /(?:#g|\?alu-gen=|\.alu-g)(\d+)/;
const MARKS = new RegExp(MARK, 'g');
/** What a mark starts with, to look for it without a regular expression. */
const MARK_STARTS = ['#g', '?alu-gen=', '.alu-g'];
/** A frame's place, with the mark in it: name, path before and after it, line, column. */
const FRAME = /^\s*at (?:(.*?) \()?(?:file:\/\/)?(.*?)(?:#g|\?alu-gen=|\.alu-g)(\d+)(\.[cm]?[tj]s)?:(\d+)(?::(\d+))?\)?$/;

/** How deep a stack is looked at. A timer's owner may be far below. */
const STACK = 100;
/** How much of a signal's value is looked at to carry it. */
const MAX_VALUES = 10_000;

/** `text` without the marks of generations: for people. */
export const unmarked = (text) => text.replace(MARKS, '');

/** The first mark in `stack`: where it is and its number, or `null`. */
function markIn(stack) {
  for (const start of MARK_STARTS) {
    for (let at = stack.indexOf(start); at >= 0; at = stack.indexOf(start, at + 1)) {
      const number = parseInt(stack.slice(at + start.length, at + start.length + 12), 10);
      if (number >= 0) return { at, number };
    }
  }
  return null;
}

class Generation {
  constructor(number) {
    this.number = number;
    /** 'loading', 'building', 'committing', 'live', 'dropped' or 'over'. */
    this.state = 'loading';
    /** Owns what the modules make at their top level. */
    this.scope = __detached(createScope);
    /** The signals to carry, by what each is known by: `chainOf`, or its key. */
    this.signals = new Map();
    /** Its files' lines, and what the lines of stacks are, for `signal`. */
    this.lines = new Map();
    this.links = new Map();
    this.reset = [];
    this.cleanups = [];
    /** Running timers: handle to what stops it. */
    this.timers = new Map();
    /** Timers that fired before the generation was live. */
    this.waiting = new Map();
    /** What its code asked for that shows: done at the commit (`acts`). */
    this.deferred = [];
    /** The `keep` slots it asked for: how to bind and dispose of each. */
    this.slots = new Map();
    /** Whether it went live, and `bind`s ran. */
    this.bound = false;
    this.warnings = [];
    this.errors = [];
    this.remounted = [];
  }
  get starting() {
    return this.state === 'loading' || this.state === 'building';
  }
}

/** Turn dev mode on. Returns what the host drives it by. */
export function install(host) {
  Error.stackTraceLimit = Math.max(Error.stackTraceLimit || 0, STACK);
  /** The generation that runs, or is about to for the first time. */
  let live = new Generation(0);
  /** The one that is on its way, if any. */
  let next = null;
  const all = new Map([[0, live]]);
  /** `keep`: what is made once. */
  const slots = new Map();
  /** Whose signals a root makes: the window's name. */
  let rootOf = null;
  let keeping = 0;
  /** Which `run()` calls had their window closed by the user. */
  const closedByUser = new Set();
  /** The windows of the first version, in their order. */
  let opening = [];
  /** The nodes there were before the commit that goes on, or `null`. */
  let before = null;
  /** The one that is being dropped, and the one whose slots are disposed of. */
  let dropping = null;
  let disposing = null;
  /** The versions whose late code was told of. */
  const late = new Set();
  let inError = false;
  /** The one whose result is about to be sent, and what sends it. */
  let telling = null;
  let tell = null;
  let broken = false;
  let running = false;
  /** There has been a generation that no longer runs. */
  let replacedAny = false;
  let queue = [];

  const send = (message) => host.reply(JSON.stringify(message));

  // -------------------------------------------------------------------------
  // Whose code is this?

  const here = () => new Error().stack || '';

  /** The generation of the innermost app code in `stack`, or `null`. */
  function generationOf(stack) {
    const mark = markIn(stack);
    return mark ? (all.get(mark.number) ?? GONE) : null;
  }

  /** The innermost frame of `stack` in the app's own files. A stack is long. */
  function innermost(stack) {
    const mark = markIn(stack);
    if (!mark) return undefined;
    const end = stack.indexOf('\n', mark.at);
    return frames(stack.slice(stack.lastIndexOf('\n', mark.at) + 1, end < 0 ? undefined : end))[0];
  }

  /** The frames of `stack` in the app's own files, innermost first. */
  function frames(stack) {
    const out = [];
    for (const line of host.mapStack(stack).split('\n')) {
      const m = FRAME.exec(line);
      if (!m) continue;
      const file = decode(m[2], line) + (m[4] ?? '');
      out.push({
        ...(m[1] && m[1] !== '<anonymous>' ? { function: m[1] } : {}),
        path: relative(file),
        line: Number(m[5]),
        column: Number(m[6] ?? 1),
      });
    }
    return out;
  }

  /** Node's stacks name modules by URL. */
  function decode(path, line) {
    if (!line.includes('file://')) return path;
    try {
      path = decodeURIComponent(path);
    } catch {
      // As it is, then.
    }
    return /^\/[a-zA-Z]:/.test(path) ? path.slice(1) : path;
  }

  function relative(file) {
    const slashes = file.replace(/\\/g, '/');
    const root = host.root.replace(/\\/g, '/');
    return slashes.startsWith(root) ? slashes.slice(root.length) : slashes;
  }

  // -------------------------------------------------------------------------
  // Errors.

  /** `error` as the session has it. */
  function describe(error, kind, generation, context) {
    const known = host.failure(error) ?? {};
    let message;
    let stack = '';
    try {
      message = typeof error?.message === 'string' ? error.message : String(error);
      if (typeof error?.stack === 'string') stack = error.stack;
    } catch {
      message = 'an error that cannot be read';
    }
    const path = frames(stack);
    const out = { kind, message: unmarked(message), version: generation.number };
    if (path.length > 0) {
      out.at = { path: path[0].path, line: path[0].line, column: path[0].column };
      out.stack = path;
    }
    if (context !== undefined) out.context = context.replace(/^(uncaught )?error (in|while) /, '').replace(/^a /, '');
    return Object.assign(out, known);
  }

  /** The app reported an uncaught error (index.js). */
  function reported(context, error) {
    let stack = '';
    try {
      if (typeof error?.stack === 'string') stack = error.stack;
    } catch {
      // Described below, as one that cannot be read.
    }
    if (!stack) stack = here();
    const by = generationOf(stack) ?? disposing;
    if (dropping && by !== live) {
      dropping.errors.push(describe(error, 'runtime', dropping, context));
      return;
    }
    if (before && by && by !== next) {
      // The code that is replaced, as it ends: the change is told of it, and
      // the error stays that of its own version.
      const number = by === GONE ? markIn(stack).number : by.number;
      next.errors.push(describe(error, 'runtime', { number }, context));
      return;
    }
    // Of code that ended before: whatever it still does concerns nobody.
    if (by === GONE || by?.state === 'dropped' || by?.state === 'over') return;
    const generation = by && by === next ? next : before ? next : live;
    const described = describe(error, 'runtime', generation, context);
    if (generation === next || generation === telling || !running) generation.errors.push(described);
    else {
      send({ type: 'error', error: described });
      showError(true);
    }
  }

  /** Put the mark of an error after the windows' titles, or take it away. */
  function showError(is) {
    if (inError === is) return;
    inError = is;
    for (const win of I.windows.values()) {
      if (win.open && !win.afterOpen) I.emit({ SetWindowTitle: { window: win.id, title: title(win, win.title) } });
    }
  }

  function title(win, text) {
    win.title = text;
    return `${text} — dev${inError ? ' — error' : ''}`;
  }

  // -------------------------------------------------------------------------
  // Signals.

  /**
   * A signal that is made while its generation starts has the value the one
   * before it had, if both are known by the same thing, and by nothing that
   * another signal has too: never by a guess.
   */
  function signal(initial, reload, make) {
    const how = reload === undefined ? {} : howOf(reload);
    const generation = running ? next : live;
    // Made by what runs already, or for a slot, which lives on by itself.
    if (!generation?.starting || keeping > 0) return make(initial);
    const stack = here();
    if (generationOf(stack) !== generation) return make(initial);
    const chain = chainOf(generation, stack);
    const key = how.key === undefined ? chain.key : `key ${how.key}`;
    const entry = { place: chain.place, root: rootOf, how, initial, shape: shapeOf(initial), signal: null, from: null, value: undefined };
    const made = generation.signals.get(key) ?? [];
    generation.signals.set(key, made);
    made.push(entry);
    if (chain.cut && how.key === undefined) made.cut = true;
    const old = generation === live ? undefined : live.signals.get(key);
    if (old && !startsAnew(how, generation)) {
      if (isAmbiguous(old, made)) {
        // The first of them did not know yet.
        for (const other of made) if (other.from) forgetOld(other);
      } else {
        const { reason, value, first } = carried(old[0], entry, generation);
        if (reason) generation.reset.push({ at: entry.place, reason, root: rootOf });
        else {
          entry.from = old[0].signal;
          entry.value = value;
          initial = first;
        }
      }
    }
    entry.signal = make(initial);
    return entry.signal;
  }

  /** The author, or who runs the app, wants no value to be kept. */
  const startsAnew = ({ key, reset }, { resets }) => key === undefined && (reset ?? resets ?? false);

  const isAmbiguous = (old, made) => old.length > 1 || made.length > 1 || !!old.cut || !!made.cut;

  function forgetOld(entry) {
    entry.from = null;
    entry.value = undefined;
    entry.signal._s.set(entry.initial);
  }

  /** What the author said with `signal(…, { reload })`. */
  function howOf(reload) {
    if (reload === 'auto') return { reset: false };
    if (reload === 'reset') return { reset: true };
    const { key, version = 0, migrate } = reload ?? {};
    if (typeof key !== 'string' || key === '') {
      throw new TypeError("signal(): reload is 'auto', 'reset' or { key: 'a name of its own' }");
    }
    if (typeof version !== 'number') throw new TypeError('signal(): the version of its key is a number');
    if (migrate !== undefined && typeof migrate !== 'function') throw new TypeError('signal(): migrate is a function');
    return { key, version, migrate };
  }

  /**
   * What the signal `entry` takes over from `old`: its `value`, and what that
   * makes the `first` one of the new signal; or the `reason` why it does not.
   */
  function carried(old, entry, generation) {
    const value = old.signal._s.peek();
    const { version, migrate } = entry.how;
    if (version !== old.how.version && version !== undefined) {
      if (!migrate) return { reason: 'version' };
      const failed = whyNot(old, value, value);
      if (failed) return { reason: failed };
      const was = copyPlain(value, generation.copies);
      return I.guard('error in the migrate of a signal', () => ({ value, first: migrate(was, old.how.version ?? 0) })) ?? { reason: 'version' };
    }
    const reason = whyNot(old, value, entry.initial);
    return reason ? { reason } : { value, first: copyPlain(value, generation.copies) };
  }

  /**
   * What a signal is known by that has no key: the app's lines that led to
   * it, innermost first, each as its text and the column in it. A line's
   * number is no part of it, as that changes with every line above. `cut`: the
   * stack does not go back to the beginning, so there may be others like it.
   */
  function chainOf(generation, stack) {
    let place = '';
    let cut = false;
    let frames = 0;
    let key = rootOf ?? '';
    for (const line of stack.split('\n')) {
      if (!/^\s*at /.test(line)) continue;
      frames++;
      let link = generation.links.get(line);
      if (link === undefined) generation.links.set(line, (link = linkOf(generation, line)));
      if (link === null) continue;
      place ||= link.place;
      cut ||= link.text === undefined;
      key += `\n${link.text}`;
    }
    return { place, key, cut: cut || frames >= Error.stackTraceLimit };
  }

  /** What the line of a stack says about the app's code; `null` if nothing. */
  function linkOf(generation, line) {
    const at = innermost(line);
    if (!at) return null;
    const code = linesOf(generation, at.path)[at.line - 1];
    const text = code?.trim();
    return {
      place: `${at.path}:${at.line}`,
      text: text ? `${at.path}|${at.column - code.indexOf(text)}|${text}` : undefined,
    };
  }

  /** The lines of a file, which are asked for once while its version starts. */
  function linesOf(generation, path) {
    let lines = generation.lines.get(path);
    if (!lines) generation.lines.set(path, (lines = (host.source(generation.number, path) ?? '').split('\n')));
    return lines;
  }

  /** Why the signal `old` with `value` does not go on as one of `initial`. */
  function whyNot(old, value, initial) {
    const shape = shapeOf(initial);
    // Its first value may have been empty: what is in it since is no change
    // of the code. That its first value is another now is one.
    if (shape !== null && shapeOf(value) !== null && shape !== shapeOf(value) && shape !== old.shape) return 'shape';
    const left = { count: MAX_VALUES };
    if (!isPlain(value, left, new Set())) return left.count < 0 ? 'tooLarge' : 'notPlainData';
    return null;
  }

  /** Values the running app changed since a signal took them over. */
  function catchUp(generation) {
    for (const [key, made] of generation.signals) {
      for (const entry of made) {
        if (!entry.from) continue;
        const now = entry.from._s.peek();
        if (Object.is(now, entry.value) || !isPlain(now, { count: MAX_VALUES }, new Set())) continue;
        const { reason, first } = carried(live.signals.get(key)[0], entry, generation);
        if (reason) continue;
        entry.value = now;
        entry.signal._s.set(first);
      }
    }
  }

  // -------------------------------------------------------------------------
  // Timers.

  /** Have the global timer functions know whose timers they start. */
  function ownTimers() {
    const originals = host.timers.map(([start, stop]) => [start, stop, globalThis[start], globalThis[stop]]);
    for (const [start, , set, clear] of originals) {
      const repeats = start === 'setInterval';
      define(start, (callback, ...rest) => {
        const generation = keeping > 0 || typeof callback !== 'function' ? null : generationOf(here());
        // A kept thing's own, which goes on.
        if (generation === null) return set(callback, ...rest);
        // Code that was replaced goes on, after an `await` say. It starts nothing.
        if (generation.state === 'over' || generation.state === 'dropped') return set(() => {}, 0);
        const fire = (...args) => {
          if (generation.starting) {
            generation.waiting.set(handle, () => fire(...args));
            return;
          }
          if (!repeats) generation.timers.delete(handle);
          callback(...args);
        };
        const handle = set(fire, ...rest);
        generation.timers.set(handle, clear);
        return handle;
      });
    }
    for (const [, stop, , clear] of originals) {
      define(stop, (handle) => {
        for (const generation of [live, next]) {
          generation?.timers.delete(handle);
          generation?.waiting.delete(handle);
        }
        clear(handle);
      });
    }
  }

  function define(name, value) {
    Object.defineProperty(value, 'name', { value: name });
    Object.defineProperty(globalThis, name, { value, writable: true, configurable: true, enumerable: false });
  }

  /** The timers that were due before the generation was live. */
  function fireWaiting(generation) {
    // One of them may stop another.
    for (const [handle, fire] of generation.waiting) {
      generation.waiting.delete(handle);
      I.guard('uncaught error in timer callback', fire);
    }
  }

  function stopTimers(generation) {
    const n = generation.timers.size;
    for (const [handle, clear] of generation.timers) clear(handle);
    generation.timers.clear();
    generation.waiting.clear();
    return n;
  }

  // -------------------------------------------------------------------------
  // The steps of a reload.

  /** The code of generation `number` replaces the code that runs, or not. */
  async function reload({ version, timeoutMs, state }) {
    const started = host.now();
    if (broken) return refuse(version, 'needsRestart', 'commitFailed', []);
    const generation = (next = new Generation(version));
    generation.copies = new Map();
    generation.resets = state === 'reset';
    generation.started = started;
    all.set(version, generation);
    I.declared.length = 0;
    generation.calls = callsOfKept();
    try {
      await inTime(host.load(version), timeoutMs);
    } catch (e) {
      if (generation === next) fail(generation, e === LATE ? 'timeout' : 'load', e);
      return;
    }
    // The host gave up on it meanwhile.
    if (generation === next) proceed(generation);
  }

  function proceed(generation) {
    if (I.declared.length === 0) {
      fail(generation, 'noWindows', noWindows());
      return;
    }
    generation.loaded = host.now();
    generation.state = 'building';
    let plans;
    try {
      catchUp(generation);
      plans = build(generation, I.declared.splice(0));
    } catch (e) {
      fail(generation, 'root', e);
      return;
    }
    generation.built = host.now();
    generation.calls = generation.calls.map(putBack);
    for (const kept of generation.calls) warnOf(generation, kept);
    commit(generation, plans);
  }

  const LATE = {};

  /** Where an error is that no line is to blame for. */
  const atEntry = () => ({ path: host.entry, line: 1, column: 1 });

  /** Evaluate the entry module for the first time, in as much time as later. */
  async function first(timeoutMs) {
    try {
      await inTime(host.load(0), timeoutMs);
      if (I.declared.length === 0) throw null;
    } catch (e) {
      const described =
        e === LATE ? lateLoad(live) : e === null ? describeLoad(noWindows(), 'noWindows', live) : describeLoad(e, 'load', live);
      send({ type: 'failed', error: described });
      throw Object.assign(new Error(shown(described)), { dev: described });
    }
    const names = nameWindows(I.declared);
    opening = I.declared.map(({ options }, i) => ({ options, name: names[i] }));
  }

  const noWindows = () => new Error("the app never called run(...) from the 'aluminium' module");

  /** Why a version did not start; always with a place. */
  function describeLoad(error, kind, generation) {
    const described = describe(error, kind, generation);
    if (described.at) return described;
    // Some engines do not say who imports what is not exported.
    const name = kind === 'load' && /\bexport\b.*?['"`]([^'"`]+)['"`]/i.exec(described.message)?.[1];
    const at = name ? host.importOf(generation.number, name) : null;
    if (at) described.kind = 'syntax';
    // A throw without a stack says nothing at all of where it was.
    return { ...described, at: at ?? atEntry() };
  }

  /** `loading`, or LATE after `ms`. By a real timer, where there is one. */
  function inTime(loading, ms) {
    if (!host.clock || ms === undefined) return loading;
    let timer;
    const late = new Promise((_, reject) => {
      timer = host.clock.set(() => reject(LATE), ms);
    });
    return Promise.race([loading, late]).finally(() => host.clock.clear(timer));
  }

  const lateLoad = ({ number }) => ({ kind: 'timeout', message: LATE_MESSAGE, version: number, at: atEntry() });

  function fail(generation, reason, error) {
    drop(generation);
    const kind = { root: 'root', timeout: 'timeout', noWindows: 'noWindows' }[reason] ?? 'load';
    let described;
    if (error === LATE || error === null) described = lateLoad(generation);
    else described = describeLoad(error, kind, generation);
    refuse(generation.number, 'failed', reason, [described, ...generation.errors], generation);
    showError(true);
    I.flushOps();
  }

  function refuse(version, outcome, reason, errors, generation) {
    const ms = { load: 0, build: 0, commit: 0 };
    if (generation) {
      const now = host.now();
      ms.load = (generation.loaded ?? now) - generation.started;
      if (generation.loaded) ms.build = now - generation.loaded;
    }
    send({ type: 'result', version, outcome, reason, errors, warnings: generation?.warnings ?? [], ms });
  }

  /** The generation failed to start: nothing of it stays. */
  function drop(generation) {
    dropping = generation;
    try {
      dropAll(generation);
    } finally {
      dropping = null;
    }
  }

  function dropAll(generation) {
    generation.state = 'dropped';
    replacedAny = true;
    next = null;
    all.delete(generation.number);
    I.declared.length = 0;
    I.guard('error in an onReload clean-up', () => runCleanups(generation));
    generation.calls?.forEach((kept) => warnOf(generation, putBack(kept)));
    for (const plan of generation.plans ?? []) {
      if (plan.scope) I.dispose(plan.scope, 'a window');
      else {
        I.windows.delete(plan.win.id);
        I.dispose(plan.win.scope, 'a window');
      }
    }
    I.dispose(generation.scope, 'a version');
    stopTimers(generation);
    shell.dropRequests((by) => by === generation);
    for (const [key, { made }] of generation.slots) {
      if (made) disposeSlot(key, generation.slots.get(key).dispose);
    }
  }

  /** Unbind and clean up: every one of them runs, and the first error is thrown. */
  function runCleanups(generation) {
    let failed = null;
    const unbinds = [];
    for (const slot of generation.slots.values()) {
      if (slot.unbind) unbinds.push(slot.unbind);
      slot.unbind = undefined;
    }
    for (const cleanup of [...unbinds, ...generation.cleanups.splice(0)]) {
      try {
        cleanup();
      } catch (e) {
        failed ??= { error: e };
      }
    }
    if (failed) throw failed.error;
  }

  /**
   * Find each declared window's open one, and call its root. Nothing is
   * sent: a root that is of another kind than the window's gets a new window.
   */
  function build(generation, declared) {
    const plans = (generation.plans = []);
    const open = new Map([...I.windows.values()].map((win) => [win.name, win]));
    const names = nameWindows(declared);
    declared.forEach(({ options, root }, i) => {
      const name = names[i];
      const win = open.get(name);
      // The user closed it: it stays closed.
      if (!win && closedByUser.has(name)) return;
      if (win) {
        open.delete(name);
        const plan = { win, options, name, opens: false, scope: __detached(createScope), view: null };
        plans.push(plan);
        plan.view = rootView(win, name, plan.scope, root);
        // Of another kind: it is shown in another window, which is this one
        // for the app, and the root is not called again.
        plan.opens = !fits(win.rootNode, plan.view);
        return;
      }
      const fresh = __detached(() => I.makeWindow(options));
      const plan = { win: fresh, options, name, opens: true, scope: null, view: null };
      plans.push(plan);
      plan.view = rootView(fresh, name, fresh.scope, root);
    });
    generation.gone = [...open.values()];
    return plans;
  }

  function rootView(win, name, scope, root) {
    rootOf = name;
    try {
      return scope.run(() => I.withWindow(win, () => I.buildRoot(root)));
    } finally {
      rootOf = null;
    }
  }

  /** Whether the window's root node can show `view`. */
  const fits = (m, view) =>
    m.view instanceof I.Component || view instanceof I.Component ? I.patchable(m, view) : true;

  /** A window by its `key`, or else by the place of its `run()` call. */
  function nameWindows(declared) {
    const taken = new Set();
    return declared.map(({ options }, i) => {
      let name = options.key === undefined ? `#${i + 1}` : `key ${options.key}`;
      while (taken.has(name)) name += '+';
      taken.add(name);
      return name;
    });
  }

  function commit(generation, plans) {
    const old = live;
    generation.state = 'committing';
    before = new Set(I.nodes.keys());
    let lost;
    try {
      lost = batch(() => replace(old, generation, plans));
    } catch (e) {
      stop(generation, e);
      return;
    }
    generation.committed = host.now();
    I.guard('error in an onResize handler', () => sizesAgain());
    I.flushOps();
    // What the new code does at once, in promises, counts too.
    Promise.resolve().then(() => finish(generation, lost));
  }

  /** Neither version is whole. Nothing is patched from here on. */
  function stop(generation, error) {
    broken = true;
    before = null;
    live = generation;
    next = null;
    generation.state = 'live';
    refuse(generation.number, 'needsRestart', 'commitFailed', [describe(error, 'engine', generation), ...generation.errors], generation);
    showError(true);
    I.flushOps();
  }

  function replace(old, generation, plans) {
    runCleanups(old);
    generation.calls.forEach(putBack);
    for (const { win, scope } of plans) if (scope) I.dispose(win.scope, 'a window');
    I.dispose(old.scope, 'a version');
    const timers = stopTimers(old);
    const { requests, dialogs } = shell.endRequests((by) => by !== generation);
    shell.replaceCallbacks(replaced);
    old.state = 'over';
    replacedAny = true;
    all.delete(old.number);
    live = generation;

    const moved = [];
    for (const { win, options, opens, scope } of plans) {
      if (!scope) continue;
      if (opens) moved.push([win, I.moveWindow(win, options)]);
      win.scope = scope;
      // Until the window shows the new code (`opened`).
      win.afterOpen = [];
    }
    const ignored = [];
    for (const plan of plans) {
      const { win, options } = plan;
      win.onCloseRequested = options.onCloseRequested;
      win.name = plan.name;
      I.declareCommands(win, options);
    }
    for (const { effect, stack } of generation.deferred.splice(0)) {
      I.guard('error in what the code asked for as it started', () => {
        try {
          effect();
        } catch (e) {
          // It says where the app's code asked.
          if (e instanceof Error) e.stack += `\n${stack}`;
          throw e;
        }
      });
    }
    // The windows that open first: an app with none ends.
    for (const { win, options, view, opens } of plans) {
      if (!opens) continue;
      win.scope.run(() => I.withWindow(win, () => I.showWindow(win, options, view)));
      shows(win, options);
    }
    for (const plan of plans) if (!plan.opens) ignored.push(...patchWindow(plan));
    for (const [win, was] of moved) {
      generation.remounted.push(`window ${win.id}`);
      I.closeWindow(was);
    }
    for (const win of generation.gone) I.closeWindow(win);
    disposeSlots(old, generation);
    bindSlots(generation);
    return { timers, requests, dialogs, ignored };
  }

  /** What the window was given, to see what the next version changes. */
  function shows(win, options) {
    win.shown = I.windowOptions(options);
    win.themed = options.theme !== undefined;
  }

  /** The open window follows its options, and its nodes its view. */
  function patchWindow({ win, options, view, scope }) {
    const wire = I.windowOptions(options);
    const old = win.shown;
    win.shown = wire;
    // The app may have set another since: that stays, until its code changes.
    if (wire.title !== old.title) I.emit({ SetWindowTitle: { window: win.id, title: title(win, wire.title) } });
    if (wire.appearance !== old.appearance) {
      I.emit({ SetWindowAppearance: { window: win.id, appearance: wire.appearance } });
    }
    scope.run(() =>
      I.withWindow(win, () => {
        const root = win.rootNode;
        if (view instanceof I.Component) I.configure(root, view, win, false);
        else I.reconcile(root, [I.fillWindow(view)], win);
        if (options.theme !== undefined) I.followTheme(win, options.theme);
        else if (win.themed) I.emit({ SetTheme: { target: { Window: win.id }, theme: 'Inherit' } });
        win.themed = options.theme !== undefined;
        shell.declareToolbar(win, options.toolbar);
        I.opened(win);
      }),
    );
    return Object.keys(wire)
      .filter((name) => name !== 'title' && name !== 'appearance' && JSON.stringify(wire[name]) !== JSON.stringify(old[name]))
      .map((name) => `window ${win.id}: ${name.replace(/_([a-z])/g, (_, c) => c.toUpperCase())}`);
  }

  /** Say once for each version that its code still goes on. */
  function tellLate(asks, stack) {
    const number = markIn(stack)?.number ?? asks.number;
    if (late.has(number)) return;
    late.add(number);
    const at = innermost(stack);
    const where = at ? ` (${at.path}:${at.line})` : '';
    globalThis.console?.warn(`aluminium: code from before the last reload still runs${where}: what it does to the windows is left out`);
  }

  /** A callback of the old code, in a menu that is still open say. */
  function replaced() {
    globalThis.console?.warn('aluminium: what was chosen belongs to the code before the last reload: nothing was run');
  }

  /** The new code hears how big each cell grid is, as it did not see it. */
  function sizesAgain() {
    for (const m of I.nodes.values()) {
      if (m.resized !== undefined) I.componentEvent(m, 0, { CellsResized: m.resized });
    }
  }

  function finish(generation, lost) {
    if (next !== generation) return;
    generation.state = 'live';
    next = null;
    // Whatever the app's code does from here on is told with the result.
    telling = generation;
    let kept = 0;
    for (const id of I.nodes.keys()) if (before.has(id)) kept++;
    before = null;
    const changed = [...lostLines(generation)];
    fireWaiting(generation);
    const result = {
      type: 'result',
      version: generation.number,
      outcome: 'applied',
      errors: [],
      runtimeErrors: [],
      kept: {
        nodes: kept,
        signals: [...generation.signals.values()].flat().filter((s) => s.from).length,
        slots: [...generation.slots.keys()],
      },
      lost: {
        remounted: generation.remounted,
        signals: [...generation.reset.map(({ at, reason }) => ({ at, reason })), ...changed],
        requests: lost.requests,
        timers: lost.timers,
        dialogs: lost.dialogs,
      },
      ignored: lost.ignored,
      warnings: generation.warnings,
      ms: {
        load: generation.loaded - generation.started,
        build: generation.built - generation.loaded,
        commit: generation.committed - generation.built,
      },
      windows: windowList(),
    };
    tell = () => {
      telling = tell = null;
      result.runtimeErrors = generation.errors.splice(0);
      showError(result.runtimeErrors.length > 0);
      I.flushOps();
      send(result);
    };
    // That nobody handled a promise is known only after all of them ran:
    // see `idle` for QuickJS.
    host.clock?.set(tell, 0);
    // What only the next reload needs stays; what this one needed goes.
    generation.plans = generation.gone = generation.copies = generation.calls = undefined;
    for (const made of generation.signals.values()) for (const entry of made) entry.from = entry.value = undefined;
    generation.lines.clear();
    generation.links.clear();
    previous = generation.signals;
  }

  /**
   * The signals of the version before that nothing in this one is known to
   * be: their line is there no more, or it is that of several. Told once for
   * each line, however many signals it made.
   */
  let previous = new Map();
  function* lostLines(generation) {
    for (const [key, old] of previous) {
      const made = generation.signals.get(key);
      const count = Math.max(old.length, made?.length ?? 0);
      const several = count > 1 ? { count } : {};
      if (!made) yield { at: old[0].place, reason: 'lineChanged', ...several };
      else if (isAmbiguous(old, made) && old.some(hasChanged) && !startsAnew(made[0].how, generation)) {
        yield { at: made[0].place, reason: 'ambiguous', ...several, advice: adviceOn(made) };
      }
    }
  }

  /** Whether starting anew loses anything. Data may have been changed in place. */
  function hasChanged({ signal, initial }) {
    const value = signal._s.peek();
    return !Object.is(value, initial) || (value !== null && typeof value === 'object');
  }

  function adviceOn(made) {
    const { key } = made[0].how;
    if (key !== undefined) return `more than one signal has the key '${key}': give each a key of its own`;
    return "the same lines make several signals, and nothing tells which is which: signal(…, { reload: { key: '…' } }), with a key for each, keeps them";
  }

  const windowList = () =>
    [...I.windows.values()].filter((win) => win.open).map((win) => ({ id: win.id, title: win.title }));

  // -------------------------------------------------------------------------
  // `keep`.

  function keep(key, create, options) {
    const generation = generationOf(here()) ?? live;
    let slot = slots.get(key);
    const made = !slot;
    if (made) {
      keeping++;
      try {
        slot = { value: I.unowned(create), dispose: options?.dispose };
      } finally {
        keeping--;
      }
      slots.set(key, slot);
    }
    if (generation !== GONE && !generation.slots.has(key)) {
      const asked = { made, dispose: options?.dispose, bind: options?.bind };
      generation.slots.set(key, asked);
      if (generation.bound) bindSlot(generation, key, asked);
    }
    return slot.value;
  }

  /** Connect what is kept to the code that is live now. */
  function bindSlots(generation) {
    generation.bound = true;
    for (const [key, asked] of [...generation.slots]) bindSlot(generation, key, asked);
  }

  function bindSlot(generation, key, asked) {
    if (!asked.bind) return;
    I.guard(`error in the bind of keep('${key}')`, () => {
      const unbind = I.unowned(() => generation.scope.run(() => asked.bind(slots.get(key).value)));
      if (typeof unbind === 'function') asked.unbind = unbind;
    });
  }

  /** The fields that were warned of: once is enough. */
  const warned = new Set();
  function warnOf(generation, { key, fields }) {
    for (const name of fields.keys()) {
      const field = `keep('${key}').${name}`;
      if (warned.has(field)) continue;
      warned.add(field);
      generation.warnings.push(`${field} was set while the code loaded, when the version before still ran: set it in keep's \`bind\``);
    }
  }

  /**
   * The functions in the fields of what is kept, by which it calls the app.
   * That is for `bind` to set. New code that sets them while it loads takes
   * them from the code that still runs, and may never replace it.
   */
  function callsOfKept() {
    const calls = [];
    for (const [key, { value }] of slots) {
      if (value === null || typeof value !== 'object') continue;
      const fields = new Map();
      for (const name of Object.keys(value)) {
        const field = Object.getOwnPropertyDescriptor(value, name);
        if (field.writable) fields.set(name, field.value);
      }
      calls.push({ key, value, fields });
    }
    return calls;
  }

  /** Set the fields that hold another function by now; returns how to undo it. */
  function putBack({ key, value, fields }) {
    const were = new Map();
    for (const [name, was] of fields) {
      const now = value[name];
      if (now === was || (typeof now !== 'function' && typeof was !== 'function')) continue;
      were.set(name, now);
      value[name] = was;
    }
    return { key, value, fields: were };
  }

  function disposeSlot(key, dispose) {
    const slot = slots.get(key);
    slots.delete(key);
    if (dispose) I.guard(`error while disposing of keep('${key}')`, () => dispose(slot.value));
  }

  /** What the new code did not ask for goes; the rest is disposed of its way. */
  function disposeSlots(old, generation) {
    disposing = old;
    for (const [key, slot] of [...slots]) {
      const asked = generation.slots.get(key);
      if (!asked) disposeSlot(key, slot.dispose);
      else slot.dispose = asked.dispose;
    }
    disposing = null;
  }

  // -------------------------------------------------------------------------
  // What index.js asks (`dev`), and what the host does.

  I.setDev({
    reported,
    signal,
    keep,
    title,
    root(win, build) {
      win.first = opening.shift();
      rootOf = win.name = win.first.name;
      live.state = 'building';
      try {
        return build();
      } finally {
        rootOf = null;
        live.state = 'committing';
      }
    },
    /** Make something: code at the top level of a module has an owner here. */
    owned(make) {
      if (keeping > 0 || __owned()) return make();
      const generation = generationOf(here());
      if (generation === null || generation.scope.disposed) return make();
      return generation.scope.run(make);
    },
    onReload(cleanup) {
      if (typeof cleanup !== 'function') throw new TypeError('onReload() expects a function');
      const generation = generationOf(here()) ?? live;
      if (generation !== GONE) generation.cleanups.push(cleanup);
    },
    /** Whether `run()` may be called now. */
    declares: () => (running ? next !== null && next.state === 'loading' && generationOf(here()) === next : live.state === 'loading'),
    /** Whose request this is. */
    asking: () => generationOf(here()) ?? (before || next?.state === 'building' ? next : live),
    /**
     * Whether to do now what the app asks of a window: the one place that
     * decides it. A version that is starting shows nothing, so its `effect`
     * waits for the commit; and one that was replaced, or dropped, changes
     * nothing any more. `by` is whose handle it is, for a call that has no
     * code of the app's in its stack (`promise.then(handle.focus)`).
     */
    acts(effect, by, gone) {
      if (!next && !replacedAny) return true;
      const stack = here();
      const asks = generationOf(stack) ?? by;
      if (!asks || asks === live) return true;
      if (asks === next && next.starting) {
        next.deferred.push({ effect, stack });
        return false;
      }
      if (asks === next) return true;
      tellLate(asks, stack);
      gone?.();
      return false;
    },
    componentEvent(m, event, payload) {
      if (event === 'CellsResized') m.resized = payload;
    },
    removed(m) {
      // Not what is in it, which goes with it.
      if (before?.has(m.id)) next.remounted.push(`${m.view.spec?.name ?? m.view.kind} ${m.id}`);
    },
    closed(win) {
      if (before || !running) return;
      closedByUser.add(win.name);
      send({ type: 'windows', windows: windowList() });
    },
    events(events) {
      queue = events.slice();
      return drain(queue);
    },
    started() {
      bindSlots(live);
      running = true;
      live.state = 'live';
      for (const win of I.windows.values()) if (win.first) shows(win, win.first.options);
      telling = live;
      fireWaiting(live);
      telling = null;
      previous = live.signals;
      live.lines.clear();
      live.links.clear();
      const errors = live.errors.splice(0);
      if (errors.length > 0) showError(true);
      I.flushOps();
      send({ type: 'started', runtimeErrors: errors, windows: windowList() });
    },
  });
  ownTimers();

  return {
    /** Handle a message of the session. Resolves when it is done. */
    async command(message) {
      if (message.cmd === 'load') await reload(message);
    },
    /** Evaluate version 0. What it throws has the `DevError` as `dev`. */
    first,
    /**
     * All jobs have run (QuickJS). If the load still waits, it is for
     * something that comes only once events do, which its module's top level
     * holds up.
     */
    idle() {
      tell?.();
      if (next?.state === 'loading') fail(next, 'timeout', null);
    },
    /** An error that no code of the package saw: a rejected promise. */
    reported,
    /** Follow what the host cuts short. */
    watch: __watchRuns,
    /** The host ended the script where `stack` was: it ran for too long. */
    interrupted(stack, ms) {
      I.recover();
      rootOf = null;
      keeping = 0;
      // The engine knows the last call before the loop, or one in it.
      const error = { message: `ended after ${ms} ms: an endless loop, here or a little further on?`, stack };
      if (!running) send({ type: 'failed', error: describeLoad(error, 'timeout', live) });
      else if (next?.starting) fail(next, 'timeout', error);
      else if (before) stop(next, error);
      else {
        send({ type: 'error', error: describe(error, 'timeout', live) });
        showError(true);
      }
      I.guard('uncaught error in effect', __recover);
      I.flushOps();
      return queue.splice(0);
    },
  };
}

/** An error for people, on one line. */
const shown = ({ at, message }) => `${at.path}:${at.line}:${at.column}: ${message}`;

const LATE_MESSAGE = 'the module did not finish loading: it waits, at its top level, for something that does not come';

/** Code of a generation that is over. */
const GONE = new (class {
  state = 'over';
  scope = { disposed: true };
  timers = new Map();
  starting = false;
})();

/** Hand out `queue` from the front: what is left is what was not handled. */
function* drain(queue) {
  while (queue.length > 0) yield queue.shift();
}

// ---------------------------------------------------------------------------
// Values.

/** What a value is, as far as two of them are of one kind; `null` for none. */
function shapeOf(value) {
  if (value === null || value === undefined) return null;
  if (typeof value !== 'object') return typeof value;
  if (Array.isArray(value)) return 'array';
  if (value instanceof Date) return 'date';
  if (value instanceof Map) return 'map';
  if (value instanceof Set) return 'set';
  return `object ${Object.keys(value).sort().join()}`;
}

/** Whether `value` is data and no code: nothing in it belongs to a version. */
function isPlain(value, left, seen) {
  if (--left.count < 0) return false;
  if (value === null || typeof value !== 'object') return typeof value !== 'function' && typeof value !== 'symbol';
  if (seen.has(value)) return true;
  seen.add(value);
  if (value instanceof Date) return Object.getPrototypeOf(value) === Date.prototype;
  const all = (values) => {
    for (const v of values) if (!isPlain(v, left, seen)) return false;
    return true;
  };
  const proto = Object.getPrototypeOf(value);
  if (proto === Array.prototype) return all(value);
  if (proto === Map.prototype) return all(value.keys()) && all(value.values());
  if (proto === Set.prototype) return all(value);
  if (proto !== Object.prototype && proto !== null) return false;
  for (const name of Reflect.ownKeys(value)) {
    const { value: v, get, set, enumerable } = Object.getOwnPropertyDescriptor(value, name);
    if (typeof name === 'symbol' || get || set || !enumerable || !isPlain(v, left, seen)) return false;
  }
  return true;
}

/**
 * A copy of plain data, which the new code may change while the old one still
 * runs. What was one object in two signals is one again (`copies`).
 */
function copyPlain(value, copies) {
  if (value === null || typeof value !== 'object') return value;
  const known = copies.get(value);
  if (known) return known;
  const into = (copy) => {
    copies.set(value, copy);
    return copy;
  };
  if (value instanceof Date) return into(new Date(value.getTime()));
  if (Array.isArray(value)) {
    const copy = into(new Array(value.length));
    for (let i = 0; i < value.length; i++) if (i in value) copy[i] = copyPlain(value[i], copies);
    return copy;
  }
  if (value instanceof Map) {
    const copy = into(new Map());
    for (const [k, v] of value) copy.set(copyPlain(k, copies), copyPlain(v, copies));
    return copy;
  }
  if (value instanceof Set) {
    const copy = into(new Set());
    for (const v of value) copy.add(copyPlain(v, copies));
    return copy;
  }
  const copy = into(Object.create(Object.getPrototypeOf(value)));
  for (const name of Object.keys(value)) copy[name] = copyPlain(value[name], copies);
  return copy;
}
