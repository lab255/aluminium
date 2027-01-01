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
// What the package does for the app belongs to somebody: `whose` says to whom,
// and the table in DEV_MODE.md, §3.7, does so for every function there is.
//
//   interface DevHost {
//     load(mark): Promise<void> | void; // evaluate the entry module, with
//                                    // this mark: `versionOf(mark)` is the
//                                    // version whose files it has
//     root: string;                  // the directory reloadable files are in,
//                                    // as in the names of modules, with a
//                                    // separator at the end
//     entry: string;                 // the entry module, relative to it
//     source(version, path): string | null; // a file's text; `path` is
//                                    // relative to the root, with `/`
//     importOf(version, name): Place | null; // where a file of the app
//                                    // imports `name`
//     mapStack(stack): string;       // to positions in the original source
//     failure(error): Partial<DevError>; // what its loader knows of `error`
//     reply(json): void;             // a message to the session
//     now(): number;                 // milliseconds
//     clock?: { set, clear };        // real timers, for the time a load has
//     timers: [start, stop][];       // names of globals, for functions
//     own?: string[];                // what the files of the package itself
//                                    // begin with, where they have a path
//     engines?: string[];            // the same for who else keeps nodes, and
//                                    // for its packages (React)
//     notes?: string[];              // what is less exact here, for people
//   }

import { __internals as I, computed, createScope as scopeOf, effect, keep as keepOf, onReload, registerFont, showAlert } from './index.js';
import { __detached, __owned, __recover, __watchRuns, batch, createScope } from './reactive.js';
import * as shell from './shell.js';

/** The mark in a module's name: QuickJS, Node, Bun. */
const MARK = /(?:#g|\?alu-gen=|\.alu-g)(\d+)/;
const MARKS = new RegExp(MARK, 'g');
/** What a mark starts with, to look for it without a regular expression. */
const MARK_STARTS = ['#g', '?alu-gen=', '.alu-g'];
/** A frame's place, with the mark in it: name, path before and after it, line, column. */
const FRAME = /^\s*at (?:(.*?) \(|async )?(?:file:\/\/)?(.*?)(?:#g|\?alu-gen=|\.alu-g)(\d+)(\.[cm]?[tj]sx?)?:(\d+)(?::(\d+))?\)?$/;

/** A version may be loaded more than once: its mark says how often, before the version. */
const LOADS = 1_000_000_000;
const versionOf = (mark) => mark % LOADS;

/** A frame of a file, which QuickJS and Bun name by its path and Node also by its URL. */
const FILE = /^\s*at (?:.*? \(|async )?((?:file:\/\/)?(?:\/|[A-Za-z]:[\\/]|\\\\).*):\d+(?::\d+)?\)?$/;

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
      const number = parseInt(stack.slice(at + start.length, at + start.length + 17), 10);
      if (number >= 0) return { at, number };
    }
  }
  return null;
}

class Generation {
  /** `load`: how often its version was loaded before. */
  constructor(number, load = 0) {
    /** Of its version. */
    this.number = number;
    /** In the names of its modules. */
    this.mark = load * LOADS + number;
    /** 'loading', 'building', 'committing', 'live', 'dropped' or 'over'. */
    this.state = 'loading';
    /** Owns what the modules make at their top level. */
    this.scope = __detached(createScope);
    /** Its computed values, and what its clean-ups in React begin (`goOn`): these end last. */
    this.late = __detached(createScope);
    /** The signals to carry, by what each is known by: `chainOf`, or its key. */
    this.signals = new Map();
    /** What `lasting` gave, by the same, and what swaps in what is new of it. */
    this.lasting = new Map();
    this.swaps = [];
    /** What makes several signals: known from the load before this one, and seen in this one. */
    this.repeats = new Set();
    this.seenTwice = new Set();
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
    /** Those that it made: nobody else sees them before the commit. */
    this.made = new Map();
    /** Whether it went live, and `bind`s ran. */
    this.bound = false;
    this.warnings = [];
    /** The fields of kept objects that were set while it loaded: see `tellFields`. */
    this.keptChanged = new Set();
    /** The last load there is: no signal has a value from before. */
    this.afresh = false;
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
  /** The slot that is being made, or disposed of. */
  let making = null;
  let disposing = null;
  /** The version whose clean-ups run. */
  let cleaning = null;
  /** The timers that a `keep` factory started: handle to slot. */
  const keptTimers = new Map();
  /** Whose signals a root makes: the window's name. */
  let rootOf = null;
  let keeping = 0;
  /** Which `run()` calls had their window closed by the user. */
  const closedByUser = new Set();
  /** The windows of the first version, in their order. */
  let opening = [];
  /** The nodes there were before the commit that goes on, or `null`. */
  let before = null;
  /** The one whose content somebody else ends just now (React): that is a clean-up,
   *  and may do what the version could until then. */
  let ending = null;
  /** The one that is being dropped. */
  let dropping = null;
  /** Whose code the package calls right now, for what has none on its stack. */
  let acting = null;
  /** Who made the bound function that runs right now (`ownBinds`). */
  let binder = null;
  /** What was left out and told of. */
  const told = new Set();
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

  /** The engine's own, which `ownPromises` replaces. */
  const { then } = Promise.prototype;
  /** Run `f`, which is no code of the app's, once this turn is over. */
  const soon = (f) => void then.call(Promise.resolve(), f);

  // -------------------------------------------------------------------------
  // Whose code is this?

  const here = () => new Error().stack || '';

  /** The generation of the innermost app code in `stack`, or `null`. */
  function generationOf(stack) {
    const mark = markIn(stack);
    return mark ? (all.get(mark.number) ?? GONE) : null;
  }

  const isOver = (generation) => (generation?.state === 'over' && generation !== ending) || generation?.state === 'dropped';
  /** There is, or was, code of another version than the first. */
  const several = () => next !== null || replacedAny;

  /** Of generations that all have a part in a call, the one that may do least. */
  const least = (known) => known.find(isOver) ?? known.find((g) => g.starting) ?? known[0] ?? null;

  /**
   * The mark in `stack` of the app code that a call counts as, or `null`: the
   * innermost, unless code that is over, or else that is starting, is further
   * out. That one set it going.
   */
  function markOf(stack) {
    const first = markIn(stack);
    if (!first || !several()) return first;
    const marks = [...stack.matchAll(MARKS)].map(({ index, 1: number }) => ({ at: index, number: Number(number) }));
    const of = marks.map(({ number }) => all.get(number) ?? GONE);
    return marks[of.indexOf(least(of))];
  }

  const codeOf = (stack) => {
    const mark = markOf(stack);
    return mark && (all.get(mark.number) ?? GONE);
  };

  /** Whether `stack` has code that is loaded once: a pinned module's, a package's. */
  const hasPinned = (stack) =>
    stack.split('\n').some((line) => {
      const place = FILE.exec(line)?.[1];
      return place !== undefined && !markIn(line) && !host.own?.some((start) => place.startsWith(start));
    });

  /** Whether React or the like makes the call of `stack` itself: it goes on, whatever code replaces the app's. */
  function byEngine(stack) {
    if (!host.engines?.length) return false;
    const begins = (place) => (start) => place.startsWith(start);
    for (const line of stack.split('\n')) {
      const place = FILE.exec(line)?.[1];
      if (place !== undefined && !host.own?.some(begins(place))) return !markIn(line) && host.engines.some(begins(place));
    }
    return false;
  }

  /**
   * Whose a call is that was made with the handle of `by`: the handle's; that
   * of the app's code on the `stack`; that of who bound the function that is
   * called. Where these are of several versions, the one counts that may do
   * less: neither old code nor a version that starts has the running one's
   * rights because it found a handle of its. If there is none of them, a
   * pinned module on the stack asks for itself: `KEPT`. If not that either,
   * it is the code that the package is calling, or that gave a promise the
   * callback which runs. `null`: nobody can tell.
   */
  function whose(by, stack) {
    const inApp = codeOf(stack);
    const known = [by, inApp, binder].filter((g) => g && g !== KEPT);
    const code = known.length > (by && by !== KEPT ? 1 : 0) || binder === KEPT || hasPinned(stack);
    // While React tries out a version it may also render the running one, whose effects run then.
    if (acting?.starting && inApp === live && least(known) === live && I.rendering()) return live;
    // What a version sets going as it starts never shows before the commit.
    // Else what the package is calling counts only if nothing says more; and
    // what is kept goes on, whoever set it going.
    if (acting?.starting || (acting && !code && !(by === KEPT && isOver(acting)))) known.push(acting);
    return least(known) ?? (code || by === KEPT ? KEPT : null);
  }

  /**
   * Whose code makes a value or starts a timer: the innermost, or who bound the
   * function, if that may do less. Code further out only led to it: a write
   * by code that is over may have the running version draw something anew.
   */
  const makerIn = (stack) => least([binder, generationOf(stack)].filter((g) => g && g !== KEPT));

  /** The generation that asks for `what`, or `null` if it is left out, which is told once. */
  function asker(what, by, stack) {
    let asks = whose(by, stack) ?? (several() ? null : live);
    // It is asked for in the name of the session, so of whatever version runs.
    if (asks === KEPT) asks = live;
    if (asks && !isOver(asks)) return asks;
    if (asks) tellLate(asks, stack);
    else {
      tellOnce(
        what,
        `aluminium: ${what} was left out: nothing tells whether the code that runs asked for it, or code from before a reload. ` +
          "Call it in a function of the app's own, or pass it a window",
      );
    }
    return null;
  }

  /** Call `f`, which is code of `generation`. */
  function as(generation, f) {
    const was = acting;
    acting = generation;
    try {
      return f();
    } finally {
      acting = was;
    }
  }

  /** The frame of `stack` that `markOf` counts. A stack is long. */
  function frameOf(stack) {
    const mark = markOf(stack);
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
    // FRAME removed file://. A URL with a host names a network share.
    if (!path.startsWith('/')) return '//' + path;
    return /^\/[a-zA-Z]:/.test(path) ? path.slice(1) : path;
  }

  // Node drops the verbatim prefix of Rust's canonical Windows paths and
  // lowercases the host of a UNC path. Keep the case of the files themselves.
  function stackPath(path) {
    return path.replace(/\\/g, '/')
      .replace(/^\/\/\?\/(?=[A-Za-z]:\/)/, '')
      .replace(/^\/\/\?\/UNC\//i, '//')
      .replace(/^\/\/[^/]+/, (host) => host.toLowerCase());
  }
  const root = stackPath(host.root);
  function relative(file) {
    const path = stackPath(file);
    return path.startsWith(root) ? path.slice(root.length) : path;
  }

  // -------------------------------------------------------------------------
  // Errors.

  /** `error` as the session has it. */
  function describe(error, kind, generation, context) {
    const known = host.failure(error) ?? {};
    let message;
    let stack = '';
    try {
      message = typeof error?.message === 'string' ? error.message : error === null || error === undefined ? `the code threw ${error}: throw an Error, which says where` : String(error);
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
    const by = generationOf(stack) ?? acting;
    if (dropping && by !== live) {
      dropping.errors.push(describe(error, 'runtime', dropping, context));
      return;
    }
    if (before && by && by !== next) {
      // The code that is replaced, as it ends: the change is told of it, and
      // the error stays that of its own version.
      const number = by === GONE ? versionOf(markIn(stack).number) : by.number;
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
    // A component's own state is React's to keep.
    if (!generation?.starting || keeping > 0 || I.rendering()) return make(initial);
    const stack = here();
    if (generationOf(stack) !== generation) return make(initial);
    const chain = chainOf(generation, stack);
    const key = how.key === undefined ? chain.key : `key ${how.key}`;
    const entry = { place: chain.place, root: rootOf, how, initial, shape: shapeOf(initial), signal: null, from: null, value: undefined };
    const made = generation.signals.get(key) ?? [];
    generation.signals.set(key, made);
    made.push(entry);
    if (generation.repeats.has(key) || (chain.cut && how.key === undefined)) made.unsure = true;
    const old = generation === live ? undefined : live.signals.get(key);
    if (old) {
      if (isAmbiguous(old, made)) {
        // The first of them has a value that it may have no right to, and its
        // code may have read it: the version is loaded again.
        if (made.some((other) => other.from)) generation.seenTwice.add(key);
      } else if (!generation.afresh && !startsAnew(how, generation)) {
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

  /**
   * What `make` gives, or what the version before got by the same lines. As with
   * a signal, never by a guess: where they make several, each is new.
   */
  function lasting(make, swap) {
    const generation = running ? next : live;
    if (!generation?.starting || keeping > 0 || I.rendering()) return make();
    const stack = here();
    if (generationOf(stack) !== generation) return make();
    const chain = chainOf(generation, stack);
    const key = `lasting ${chain.key}`;
    const made = generation.lasting.get(key) ?? [];
    generation.lasting.set(key, made);
    const old = generation === live ? [] : (live.lasting.get(key) ?? []);
    const known = old.length === 1 && !chain.cut && !generation.repeats.has(key) && !generation.afresh && !generation.resets;
    // The first of them is that of the version before, and may be used already.
    if (made.length === 1 && known) generation.seenTwice.add(key);
    const value = known && made.length === 0 ? old[0] : make();
    made.push(value);
    if (value === old[0]) generation.swaps.push(swap(value));
    return value;
  }

  /** The author, or who runs the app, wants no value to be kept. */
  const startsAnew = ({ key, reset }, { resets }) => key === undefined && (reset ?? resets ?? false);

  const isAmbiguous = (old, made) => old.length > 1 || made.length > 1 || !!old.unsure || !!made.unsure;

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
    const at = frameOf(line);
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
        // Also where the app's own `equals` sees no difference.
        const node = entry.signal._s;
        const equals = node._equals;
        node._equals = () => false;
        node.set(first);
        node._equals = equals;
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
        if (making && typeof callback === 'function') {
          const slot = making;
          const done = (...args) => {
            keptTimers.delete(handle);
            callback(...args);
          };
          const handle = set(repeats ? callback : done, ...rest);
          keptTimers.set(handle, slot);
          return handle;
        }
        const stack = here();
        const generation = keeping > 0 || typeof callback !== 'function' || byEngine(stack) ? null : makerIn(stack);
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
          as(generation, () => callback(...args));
        };
        const handle = set(fire, ...rest);
        generation.timers.set(handle, clear);
        return handle;
      });
    }
    for (const [, stop, , clear] of originals) {
      define(stop, (given) => {
        const [of, handle, slot] = timerOf(given);
        const stopNow = () => {
          of?.timers.delete(handle);
          of?.waiting.delete(handle);
          keptTimers.delete(handle);
          clear(handle);
        };
        if (!several()) return stopNow();
        const stack = here();
        const asks = whose(of, stack);
        // That of a slot it made and that no other version has, or that is
        // being disposed of.
        const own = slot && (slot === disposing || (slot.by === asks && slots.get(slot.key) !== slot));
        // It stops nobody else's. One that a pinned module started for it
        // belongs to nobody that can be told: a clean-up may stop it.
        if (!own && isOver(asks) && !(cleaning && !of && !slot)) return of && tellLate(asks, stack);
        if (!own && asks?.starting && of !== asks) asks.deferred.push({ effect: stopNow, stack });
        // With no one to ask for it, it is a pinned module's own.
        else stopNow();
      });
    }
  }

  /**
   * Have a promise's callbacks run for the code that gave them. They may have
   * no frame of their own: a bound function, and on Bun also one that ends in
   * a call (`() => showToast('Saved')`). What goes on after an `await` has one.
   */
  function ownPromises() {
    const value = function (done, failed) {
      const stack = here();
      const generation = keeping > 0 || byEngine(stack) ? null : (generationOf(stack) ?? acting);
      const own = (f) => (generation && typeof f === 'function' ? (result) => as(generation, () => f(result)) : f);
      return then.call(this, own(done), own(failed));
    };
    Object.defineProperty(value, 'name', { value: 'then' });
    Object.defineProperty(Promise.prototype, 'then', { value, writable: true, configurable: true, enumerable: false });
  }

  /**
   * Have the package's functions remember who binds them. A bound function
   * has no frame, so one that a pinned module calls later looks as if that
   * module had called the function itself. One that makes something is bound
   * by whose code makes it (`makerIn`), one that asks by who may ask.
   */
  function ownBinds() {
    const { openFileDialog, saveFileDialog, showDialog, showToast, invokeCommand } = shell;
    const makers = [computed, effect, scopeOf, ...host.timers.map(([start]) => globalThis[start])];
    for (const f of makers) rememberBinder(f, (stack) => makerIn(stack) ?? whose(null, stack));
    const functions = [keepOf, onReload, registerFont, showAlert, openFileDialog, saveFileDialog, showDialog, showToast, invokeCommand];
    for (const f of [...functions, ...host.timers.map(([, clear]) => globalThis[clear])]) rememberBinder(f);
  }

  function rememberBinder(f, binds = (stack) => whose(null, stack)) {
    if (Object.hasOwn(f, 'bind')) return;
    const value = function (...given) {
      const bound = Function.prototype.bind.apply(f, given);
      const by = keeping > 0 ? KEPT : binds(here());
      if (by === null) return bound;
      return (...args) => {
        const was = binder;
        binder = by;
        try {
          return bound(...args);
        } finally {
          binder = was;
        }
      };
    };
    Object.defineProperty(f, 'bind', { value, configurable: true, writable: true });
  }

  /** The same for the methods of a handle, which it is. */
  function remembers(handle) {
    for (const of of [handle, Object.getPrototypeOf(handle)]) {
      for (const name of Object.getOwnPropertyNames(of)) {
        const { value } = Object.getOwnPropertyDescriptor(of, name);
        if (typeof value === 'function' && name !== 'constructor' && !name.startsWith('_')) rememberBinder(value);
      }
    }
    return handle;
  }

  /** Whose timer `handle` is, its handle (Node also takes a timer's number), and the slot it belongs to. */
  function timerOf(handle) {
    for (const [generation, timers] of [[live, live.timers], [next, next?.timers], [null, keptTimers]]) {
      if (!timers) continue;
      const number = typeof handle === 'number' || typeof handle === 'string';
      const known = timers.has(handle) ? handle : number ? [...timers.keys()].find((k) => Number(k) === Number(handle)) : undefined;
      if (known !== undefined) return [generation, known, keptTimers.get(known)];
    }
    return [null, handle];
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

  /** The code of `version` replaces the code that runs, or not. */
  async function reload({ version, timeoutMs, state }) {
    if (broken) return refuse(version, 'needsRestart', 'commitFailed', []);
    const started = host.now();
    let generation = null;
    // Once; and again when signals turn out to be several that seemed to be
    // the only one of theirs. From then on it is known which: none has had a
    // value that is not its own. The third time, none has one from before at
    // all: then nothing can turn out to be wrong, so there is no fourth.
    // Of the three, one may be for a slot that the version that runs made.
    let clashed = false;
    for (let load = 0; ; load++) {
      const before = generation;
      generation = next = new Generation(version, load);
      generation.started = started;
      generation.copies = new Map();
      generation.resets = state === 'reset';
      if (before) {
        generation.repeats = new Set([...before.repeats, ...before.seenTwice]);
        generation.warnings = before.warnings;
        generation.keptChanged = before.keptChanged;
        generation.afresh = load === 2;
      }
      all.set(generation.mark, generation);
      I.declared.length = 0;
      generation.fields = fieldsOfKept();
      let failed = null;
      try {
        await inTime(host.load(generation.mark), timeoutMs === undefined ? undefined : Math.max(started + timeoutMs - host.now(), 0));
      } catch (e) {
        failed = { reason: e === LATE ? 'timeout' : 'load', error: e };
      }
      // The host gave up on it meanwhile.
      if (generation !== next) return;
      let plans;
      if (!failed) [plans, failed] = built(generation);
      if (generation.seenTwice.size > 0 && failed?.reason !== 'timeout') {
        const { length } = generation.errors;
        drop(generation);
        for (const { at, message } of generation.errors.slice(length)) {
          generation.warnings.push(`a clean-up failed (${at.path}:${at.line}): ${message}`);
        }
        continue;
      }
      // The version that runs made a slot that this one made too, and keeps it.
      const taken = failed ? undefined : [...generation.made.keys()].find((key) => slots.has(key));
      if (taken !== undefined && !clashed && load < 2) {
        clashed = true;
        drop(generation);
        continue;
      }
      if (taken !== undefined) {
        const message = `keep('${taken}') was made by the version that runs while this one was loading, and it is not loaded again`;
        failed = { reason: 'load', error: new Error(message) };
      }
      if (failed) fail(generation, failed.reason, failed.error);
      else commit(generation, plans);
      return;
    }
  }

  /** What the windows will show, or why the version `failed`. */
  function built(generation) {
    if (I.declared.length === 0) return [null, { reason: 'noWindows', error: noWindows() }];
    generation.loaded = host.now();
    // What the version that runs has still to do is done as its own, and before the
    // values of its signals are taken over.
    as(live, () => {
      for (const win of I.windows.values()) I.guard('uncaught error', () => win.rootNode?.view.outside?.settle?.());
    });
    generation.state = 'building';
    try {
      catchUp(generation);
      return [as(generation, () => build(generation, I.declared.splice(0))), null];
    } catch (error) {
      return [null, { reason: 'root', error }];
    } finally {
      generation.built = host.now();
      tellFields(generation);
    }
  }

  const LATE = {};
  const NO_WINDOWS = {};

  /** Where an error is that no line is to blame for. */
  const atEntry = () => ({ path: host.entry, line: 1, column: 1 });

  /** Evaluate the entry module for the first time, in as much time as later. */
  async function first(timeoutMs) {
    try {
      await inTime(host.load(0), timeoutMs);
      if (I.declared.length === 0) throw NO_WINDOWS;
    } catch (e) {
      const described =
        e === LATE ? lateLoad(live) : e === NO_WINDOWS ? describeLoad(noWindows(), 'noWindows', live) : describeLoad(e, 'load', live);
      send({ type: 'failed', error: described });
      throw Object.assign(new Error(shown(described)), { dev: described });
    }
    const names = nameWindows(I.declared);
    opening = I.declared.map(({ options }, i) => ({ options, name: names[i] }));
  }

  const noWindows = () => new Error("the app never called run(...) from '@able.online/aluminium'");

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
    if (error === LATE) described = lateLoad(generation);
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
    send({ type: 'result', version, outcome, reason, errors, warnings: generation?.warnings ?? [], keptChanged: [...(generation?.keptChanged ?? [])], ms });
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
    all.delete(generation.mark);
    I.declared.length = 0;
    I.guard('error in an onReload clean-up', () => runCleanups(generation));
    tellFields(generation);
    for (const plan of generation.plans ?? []) {
      if (plan.scope) I.dispose(plan.scope, 'a window');
      else {
        I.windows.delete(plan.win.id);
        I.dispose(plan.win.scope, 'a window');
      }
    }
    I.dispose(generation.scope, 'a version');
    I.dispose(generation.late, 'a version');
    stopTimers(generation);
    // Never sent: it goes away without an answer.
    shell.dropRequests((by) => by === generation);
    for (const [key, slot] of generation.made) as(generation, () => disposeSlot(slot, generation.slots.get(key)?.dispose));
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
        cleanUp(generation, () => as(generation, cleanup));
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
    tryOut(generation, plans);
    return plans;
  }

  /** Throws what the content of a window would that somebody else keeps. */
  function tryOut({ swaps }, plans) {
    const all = plans.filter(({ view }) => view.outside?.trial);
    if (all.length === 0) return;
    for (const swap of swaps) swap();
    try {
      for (const { view, win } of all) view.outside.trial(win);
    } finally {
      // The version that runs has its own until the commit.
      for (const swap of swaps) swap();
    }
  }

  function rootView(win, name, scope, root) {
    rootOf = name;
    try {
      return I.buildApart(scope, win, () => I.buildRoot(root));
    } finally {
      rootOf = null;
    }
  }

  /**
   * Whether the window's root node can show `view`. Any builder's view can be
   * put in that of another, but for one whose content somebody else keeps:
   * nothing here knows what is in it. That says itself what it can follow.
   */
  const fits = (m, view) =>
    follows(m, view) ||
    ([m.view, view].some((v) => v instanceof I.Component || v.outside) ? I.patchable(m, view) : true);
  const follows = (m, view) => !!(m?.view.outside && view.outside?.follows?.(m.view.outside));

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
    // What the old code has still queued goes as its own: from the next batch
    // on the core drops what that would show and has not shown yet.
    I.flushOps();
    I.newGeneration();
    // So a timer that lists and grids wait for may never come.
    for (const m of I.nodes.values()) {
      m.handle?._drawn?.();
      m.rows?.answered();
    }
    let lost;
    try {
      lost = batch(() => as(generation, () => {
        I.endDownloads();
        return replace(old, generation, plans);
      }));
    } catch (e) {
      stop(generation, e);
      return;
    }
    generation.committed = host.now();
    I.guard('error in an onResize handler', () => sizesAgain());
    I.flushOps();
    // What the new code does at once, in promises, counts too.
    soon(() => finish(generation, lost));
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
    as(old, () => {
      for (const { win, scope } of plans) if (scope) I.dispose(win.scope, 'a window');
      I.dispose(old.scope, 'a version');
    });
    const timers = stopTimers(old);
    const { requests, dialogs } = shell.endRequests((by) => by !== generation);
    shell.replaceCallbacks(replaced);
    old.state = 'over';
    replacedAny = true;
    live = generation;
    for (const [key, slot] of generation.made) slots.set(key, slot);
    generation.made.clear();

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
    goOn(old, generation, plans, [...generation.gone, ...moved.map(([, was]) => was)]);
    as(old, () => I.dispose(old.late, 'a version'));
    // Those clean-ups may have asked for more: it is not shown.
    const late = shell.endRequests((by) => by === old);
    all.delete(old.mark);
    // The windows that open first: an app with none ends.
    for (const { win, options, view, opens } of plans) {
      if (!opens) continue;
      I.buildApart(win.scope, win, () => I.showWindow(win, options, view));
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
    return { timers, requests: requests + late.requests, dialogs: dialogs + late.dialogs, ignored };
  }

  /**
   * What somebody else keeps in the windows goes on with the new code, and ends in
   * those that are `closing`. The old code's part in it ends then, and not before:
   * its clean-ups run in there.
   */
  function goOn(old, generation, plans, closing) {
    for (const swap of generation.swaps.splice(0)) swap();
    const all = plans.filter(({ view }) => view.outside?.shown);
    const ends = closing.filter((win) => win.rootNode?.view.outside?.shown);
    if (all.length + ends.length === 0) return;
    ending = old;
    try {
      for (const { rootNode } of ends) I.guard('error while closing a view', () => rootNode.view.outside.close());
      for (const { win, view, opens } of all) if (!opens) view.outside.take(win.rootNode.view.outside, !!generation.resets);
      for (const { win, view } of all) {
        const run = () => generation.remounted.push(...view.outside.shown(generation.mark));
        I.guard('uncaught error', () => (win.kept ? win.kept.run(run) : run()));
      }
    } finally {
      ending = null;
      stopTimers(old);
    }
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
    I.buildApart(scope, win, () => {
      const root = win.rootNode;
      if (view instanceof I.Component || view.outside) I.configure(root, view, win, false);
      else I.reconcile(root, [I.fillWindow(view)], win);
      if (options.theme !== undefined) I.followTheme(win, options.theme);
      else if (win.themed) I.emit({ SetTheme: { target: { Window: win.id }, theme: 'Inherit' } });
      win.themed = options.theme !== undefined;
      shell.declareToolbar(win, options.toolbar);
      I.opened(win);
    });
    return Object.keys(wire)
      .filter((name) => name !== 'title' && name !== 'appearance' && JSON.stringify(wire[name]) !== JSON.stringify(old[name]))
      .map((name) => `window ${win.id}: ${name.replace(/_([a-z])/g, (_, c) => c.toUpperCase())}`);
  }

  function tellOnce(what, message) {
    if (told.has(what)) return;
    told.add(what);
    globalThis.console?.warn(message);
  }

  /** Say once for each version that its code, or what it left behind, still goes on. */
  function tellLate(asks, stack) {
    const code = codeOf(stack) ?? binder ?? acting;
    const at = frameOf(stack);
    const where = at ? ` (${at.path}:${at.line})` : '';
    if (code && !isOver(code)) {
      tellOnce(
        `handles ${asks.number}`,
        `aluminium: a handle from before the last reload is still used${where}: what it does is left out. Get it anew in each version, or make it in keep()`,
      );
      return;
    }
    tellOver(asks, stack);
  }
  function tellOver(asks, stack) {
    const at = frameOf(stack);
    const where = at ? ` (${at.path}:${at.line})` : '';
    const number = versionOf(markOf(stack)?.number ?? asks.number);
    tellOnce(number, `aluminium: code from before the last reload still runs${where}: what it does to the windows is left out`);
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
      keptChanged: [...generation.keptChanged],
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
    generation.plans = generation.gone = generation.copies = generation.fields = undefined;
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
      else if ((generation.afresh || isAmbiguous(old, made)) && old.some(hasChanged) && !startsAnew(made[0].how, generation)) {
        yield { at: made[0].place, reason: 'ambiguous', ...several, advice: isAmbiguous(old, made) ? adviceOn(made) : ALL_AFRESH };
      }
    }
  }

  const ALL_AFRESH =
    'other signals turned out to be several, so this version starts with none of the old values: a key for each of those keeps the rest';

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
    const generation = asker('keep()', null, here());
    let slot = generation?.made.get(key) ?? slots.get(key);
    // Old code makes nothing that a new version would find.
    if (generation === ending && generation && !slot) tellOver(generation, here());
    if (!generation || generation === ending) return slot?.value;
    if (!slot) {
      slot = { key, by: generation, value: undefined, dispose: options?.dispose };
      const was = making;
      making = slot;
      keeping++;
      try {
        slot.value = I.unowned(create);
      } finally {
        keeping--;
        making = was;
      }
      // The version that runs does not see it: this one may fail.
      (generation.starting && generation !== live ? generation.made : slots).set(key, slot);
    }
    if (!generation.slots.has(key)) {
      const asked = { dispose: options?.dispose, bind: options?.bind };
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
      const unbind = as(generation, () => I.unowned(() => generation.scope.run(() => asked.bind(slots.get(key).value))));
      if (typeof unbind === 'function') asked.unbind = unbind;
    });
  }

  /** The fields of what is kept, by which it calls the app, as they are when a load begins. */
  function fieldsOfKept() {
    const all = [];
    for (const [key, { value }] of slots) {
      if (value === null || typeof value !== 'object') continue;
      const fields = new Map();
      for (const name of Object.keys(value)) {
        const field = Object.getOwnPropertyDescriptor(value, name);
        if (field.writable) fields.set(name, field.value);
      }
      all.push({ key, value, fields });
    }
    return all;
  }

  /**
   * Tell that a field with a function was set while the version loaded: in
   * the result each time, in words once. That is for `bind` to do: the version before still runs,
   * and may go on. Nothing tells who set it, the new code or what is kept
   * itself, so it stays as it is.
   */
  function tellFields(generation) {
    for (const { key, value, fields } of generation.fields ?? []) {
      for (const [name, was] of fields) {
        const now = value[name];
        const field = `keep('${key}').${name}`;
        if (now === was || (typeof now !== 'function' && typeof was !== 'function')) continue;
        generation.keptChanged.add(`${key}.${name}`);
        if (told.has(field)) continue;
        told.add(field);
        generation.warnings.push(`${field} was set while the code loaded, when the version before still ran: if the new code did it, that belongs in keep's \`bind\``);
      }
    }
    generation.fields = undefined;
  }

  function disposeSlot(slot, dispose) {
    if (!dispose) return;
    const was = disposing;
    disposing = slot;
    try {
      cleanUp(slot.by, () => I.guard(`error while disposing of keep('${slot.key}')`, () => dispose(slot.value)));
    } finally {
      disposing = was;
    }
  }

  /** Call `f`, a clean-up of `generation`, which may be over by now. */
  function cleanUp(generation, f) {
    const was = cleaning;
    cleaning = generation;
    try {
      return f();
    } finally {
      cleaning = was;
    }
  }

  /** What the new code did not ask for goes; the rest is disposed of its way. */
  function disposeSlots(old, generation) {
    for (const [key, slot] of [...slots]) {
      const asked = generation.slots.get(key);
      if (asked) slot.dispose = asked.dispose;
      else {
        slots.delete(key);
        as(old, () => disposeSlot(slot, slot.dispose));
      }
    }
  }

  // -------------------------------------------------------------------------
  // What index.js asks (`dev`), and what the host does.

  /**
   * The events from the front: what is left is what was not handled. Their
   * handlers are the running version's.
   */
  function* drain() {
    try {
      while (queue.length > 0) {
        acting = live;
        yield queue.shift();
      }
    } finally {
      acting = null;
    }
  }

  /**
   * What code that is over makes: an effect that never runs, a computed value
   * that is worked out at each read and follows nothing, and a scope that is
   * disposed, in which its code still runs and makes no more than that.
   */
  function dead(kind, make, f, generation) {
    if (kind === 'effect') return () => {};
    if (kind === 'computed') {
      const get = () => __detached(() => f(undefined));
      return { get, peek: get };
    }
    const scope = make();
    scope.dispose();
    scope.run = (g) => __detached(() => as(generation, g));
    return scope;
  }

  I.setDev({
    soon,
    reported,
    signal,
    lasting,
    keep,
    /** What `make` gives is no version's. */
    kept(make) {
      keeping++;
      try {
        return make();
      } finally {
        keeping--;
      }
    },
    title,
    root(win, build) {
      win.first = opening.shift();
      rootOf = win.name = win.first.name;
      live.state = 'building';
      try {
        return as(live, build);
      } finally {
        rootOf = null;
        live.state = 'committing';
      }
    },
    /** Make something: code at the top level of a module has an owner here. */
    owned(kind, make, f) {
      // In a clean-up of the old code: it ends with that.
      if (ending !== null && keeping === 0 && makerIn(here()) === ending) return ending.late.run(make);
      // What a component makes lasts as long as its state, which nobody but React knows.
      if (keeping > 0 || __owned() || I.rendering()) {
        const by = several() ? makerIn(here()) : null;
        return isOver(by) ? dead(kind, make, f, by) : make();
      }
      const generation = whose(null, here());
      if (generation === null || generation === KEPT) return make();
      if (!isOver(generation) && !generation.scope.disposed) return generation[kind === 'computed' ? 'late' : 'scope'].run(make);
      return dead(kind, make, f, generation);
    },
    onReload(cleanup) {
      if (typeof cleanup !== 'function') throw new TypeError('onReload() expects a function');
      asker('onReload()', null, here())?.cleanups.push(cleanup);
    },
    /** Whether `run()` may be called now. */
    declares: () => (running ? next !== null && next.state === 'loading' && generationOf(here()) === next : live.state === 'loading'),
    /**
     * Whose a handle is that is made now, or a request that is made with the
     * handle of `by`. What pinned code makes, and `keep`, is no version's.
     */
    asking(by, handle) {
      if (handle) remembers(handle);
      return keeping > 0 ? KEPT : (whose(by, here()) ?? KEPT);
    },
    remembers,
    /**
     * Whether to do `effect` now, which is what the app asks for with `what`
     * and the handle of `by`: the one place that decides it. A version that is
     * starting shows nothing, so that waits for the commit; and one that was
     * replaced, or dropped, changes nothing any more.
     */
    acts(what, by, effect, gone) {
      if (!several()) return true;
      const stack = here();
      const asks = asker(what, by, stack);
      if (asks?.starting && I.rendering()) gone?.(); // it is asked for again once that is shown
      else if (asks?.starting) asks.deferred.push({ effect, stack });
      else if (asks) return true;
      else gone?.();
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
      return drain();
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
      const notes = host.notes ?? [];
      for (const note of notes) globalThis.console?.warn(`aluminium: ${note}`);
      send({ type: 'started', runtimeErrors: errors, windows: windowList(), notes });
    },
  });
  ownTimers();
  ownPromises();
  ownBinds();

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
      if (next?.state === 'loading') fail(next, 'timeout', LATE);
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
      making = disposing = cleaning = null;
      acting = binder = null;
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

/** Whose a handle is that is made for good: in `keep`, or by a pinned module. */
const KEPT = { state: 'live', starting: false };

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
