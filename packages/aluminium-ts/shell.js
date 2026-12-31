// aluminium/shell — what an app has beside its views: commands, context
// menus, toolbars, file dialogs, dialogs, toasts and announcements (docs/TYPESCRIPT.md,
// "Commands, menus and dialogs").
//
// A command, a toast's action and a hosted cell's factory each have a
// callback id. The core says which one ran: the callback of the menu as it
// was shown, even when the app has replaced it since. The package keeps a
// callback until the core retires its id, and never uses an id again.

import { effect as createEffect, createScope, untrack } from './reactive.js';
import { schema } from './schema.js';
import { __internals as I } from './index.js';

// ---------------------------------------------------------------------------
// Callbacks.

const callbacks = new Map();
let nextCallback = 1;

/** An id for `run`, kept until the core retires it. */
export function register(run) {
  const id = nextCallback++;
  callbacks.set(id, run);
  return id;
}

export const callbackOf = (id) => callbacks.get(id);

/** The ids of the callbacks that `is` is true of. */
export const callbacksWhere = (is) => [...callbacks].filter(([, run]) => is(run)).map(([id]) => id);

export function retire(ids) {
  for (const id of ids) callbacks.delete(id);
}

/** The app is over: nothing will run or retire what is left. */
export function clear() {
  callbacks.clear();
  fresh.clear();
  sources.clear();
  registered.clear();
  changedState.clear();
  inBatch.clear();
  dirty = false;
  sentCommands = null;
  sentBars = null;
}

/**
 * Dev mode: the app's code was replaced (dev.js). A callback of the old code
 * does nothing any more; the factories of cells are the lists', which give
 * the core new ones.
 */
export function replaceCallbacks(instead) {
  for (const [id, run] of callbacks) if (typeof run === 'function') callbacks.set(id, instead);
  registered.clear();
}

export const held = () => ({ callbacks: callbacks.size, requests: requests.size });

const invoke = (id, window, what, ...args) => runIn(callbacks.get(id), window, what, ...args);

/** Run `run`, if there is any, for an event of the window `window`. */
function runIn(run, window, what, ...args) {
  if (!run) return;
  I.handling(window);
  try {
    run(...args);
  } catch (e) {
    I.report(`error in ${what}`, e);
  }
}

// ---------------------------------------------------------------------------
// Commands. Every window's `commands` and every context menu's own items
// together are the app's, sent as one `SetCommands`. It goes first in the
// batch, so what names a command comes after it.

/** Who declares commands: a window, or a menu. Each has `items` (by id),
 *  and a window `groups` and `standard`. */
const sources = new Map();
/** The callback each command the core has was registered with. */
const registered = new Map();
/**
 * What the app gave in this turn: commands, menus, the answers of `enabled`.
 * What is done in a menu of rows was made for the record that the rows were of
 * (docs/BINDINGS.md, "Late events"): `made`, here and in a command's callback,
 * is how many switches of rows to another record there had been then. The app
 * changes one thing after the other, so nobody knows which record something is
 * for until the turn ends: what is there still is for what is shown then. Until
 * then, and for good if it went, it counts as made before the turn.
 */
const fresh = new Set();
/** How many switches there had been when the turn began. */
let began = 0;

/** The app gave `one`, which it could not at the last try if `failed`. */
export function gave(one) {
  one.made = began;
  one.failed = false;
  fresh.add(one);
}
/** Whether `one` is for the rows before the switch `switched`, and what is for
 *  those that are shown now could not be read. */
export const outdated = (one, switched) => one.failed && one.made < switched;
/** The ids whose `enabled` or `checked` changed since the last flush. */
const changedState = new Set();
/** The commands ops of this batch name: a menu may go again before it is sent. */
const inBatch = new Map();
let dirty = false;
let sentCommands = null;
/** What the menu bar and the toolbars were last built from. */
let sentBars = null;

function changed() {
  dirty = true;
  I.schedule();
}

/** Every command there is now, by id. */
function commands() {
  const all = new Map();
  for (const source of sources.values()) {
    for (const [id, item] of source.items) if (!all.has(id)) all.set(id, item);
  }
  return all;
}

const ENTRY = ['title', 'icon', 'shortcut', 'role', 'help', 'enabled', 'checked', 'confirm', 'onInvoke'];

function only(o, names, what) {
  for (const name of Object.keys(o)) {
    if (!names.includes(name)) throw new I.ViewError(`${what} has no '${name}': expected ${names.join(', ')}`);
  }
}

const text = (v) => String(I.read(v));

/** A command as declared: its look, and what it runs. */
function command(o, id, what) {
  if (o.title === undefined) throw new I.ViewError(`${what} needs a 'title'`);
  if (typeof o.onInvoke !== 'function') throw new I.ViewError(`${what} needs an 'onInvoke' function`);
  const icon = I.read(o.icon);
  const item = {
    id,
    made: began,
    asked: { made: -1, failed: false }, // when `enabled` last gave something (see `gave`)
    by: o, // the declaration, on which a method runs
    // For `isSame`: a getter of `o` may read what is gone by then.
    plain: [Object.prototype, null].includes(Object.getPrototypeOf(o)),
    signals: ENTRY.map((name) => o[name]).map((value) => (I.isSignal(value) ? value : null)),
    handler: o.onInvoke,
    run: () => o.onInvoke(),
    enabled: true,
    checked: null,
    state: { enabled: o.enabled, checked: o.checked },
    look: {
      title: text(o.title),
      icon: icon === undefined || icon === null ? null : I.wireEnum('Icon', icon, 'icon'),
      shortcut: o.shortcut === undefined ? null : shortcut(o.shortcut),
      role: I.wireEnum('CommandRoleSpec', o.role ?? 'normal', 'command role'),
      help: o.help === undefined ? '' : text(o.help),
      confirm: o.confirm === undefined ? null : confirmation(o.confirm),
    },
  };
  fresh.add(item);
  return item;
}

function confirmation(options) {
  for (const name of ['suppression', 'window']) {
    if (options && options[name] !== undefined) throw new I.ViewError(`a command's 'confirm' takes no '${name}'`);
  }
  return I.alertOptions(options, 'confirm');
}

/** `'primary+shift+k'`: Command on a Mac and Control elsewhere, Shift, K. The
 *  core's rule (`tree/composite/keys.rs`), with its tables. */
export function shortcut(value) {
  const { modifiers: bits } = schema.shortcuts;
  const parts = String(value).split('+');
  let key = parts.pop();
  // `primary++` is the plus key.
  if (I.trimKeys(key) === '' && parts.length && I.trimKeys(parts.at(-1)) === '') {
    parts.pop();
    key = 'plus';
  }
  const invalid = (why) =>
    new I.ViewError(`invalid shortcut ${JSON.stringify(value)}: ${why} (write it as 'primary+shift+k', 'ctrl+F5' or 'alt+ArrowLeft')`);
  let modifiers = 0;
  for (const part of parts) {
    const name = I.trimKeys(part).toLowerCase();
    if (!Object.hasOwn(bits, name)) throw invalid(`'${part}' is none of ${Object.keys(bits).join(', ')}`);
    modifiers |= bits[name] ?? I.primary();
  }
  if (key === '') throw invalid('it has no key');
  try {
    return { key: I.wireKey(key), modifiers };
  } catch (e) {
    throw invalid(e.message);
  }
}

/**
 * Menu entries on the wire, with the commands they bring in `items`.
 * `own(o, path)` makes the command of an entry that is not an id.
 */
function entries(list, items, own, what, path = '') {
  if (!Array.isArray(list)) throw new I.ViewError(`${what} must be an array of entries`);
  const out = [];
  list.forEach((entry, i) => {
    if (entry === null || entry === undefined || entry === false) return;
    const at = path === '' ? String(i) : `${path}.${i}`;
    if (typeof entry === 'string') {
      out.push({ Command: entry });
    } else if (entry.separator) {
      out.push('Separator');
    } else if (entry.submenu !== undefined) {
      only(entry, ['submenu', 'items'], `a submenu of ${what}`);
      out.push({ Submenu: { title: text(entry.submenu), entries: entries(entry.items, items, own, what, at) } });
    } else {
      const item = own(entry, at);
      if (items.has(item.id)) throw new I.ViewError(`${what}: there are two commands with the id '${item.id}'`);
      items.set(item.id, item);
      out.push({ Command: item.id });
    }
  });
  return out;
}

const GROUPS = ['app', 'file', 'edit', 'view', 'window', 'help'];
const STANDARD = ['edit', 'window', 'quit'];

/** A window's `commands`, checked and on the wire. */
export function lowerCommands(options) {
  const { standard = false, groups = [] } = options ?? {};
  if (options) only(options, ['standard', 'groups'], 'commands');
  const items = new Map();
  const out = new Map();
  for (const group of groups) {
    only(group, ['group', 'items'], 'a command group');
    const name = group.group;
    let wire;
    if (GROUPS.includes(name)) wire = name[0].toUpperCase() + name.slice(1);
    else if (name && typeof name === 'object' && name.title !== undefined) wire = { Custom: text(name.title) };
    else throw new I.ViewError(`unknown command group ${JSON.stringify(name)}: expected ${GROUPS.map((g) => `'${g}'`).join(', ')} or { title }`);
    const own = (o) => {
      if (typeof o.id !== 'string' || o.id === '') throw new I.ViewError(`the command ${JSON.stringify(o.title)} needs an 'id'`);
      only(o, ['id', ...ENTRY], `the command '${o.id}'`);
      return command(o, o.id, `the command '${o.id}'`);
    };
    const list = entries(group.items, items, own, 'commands');
    if (JSON.stringify(list).includes('"Separator"')) {
      throw new I.ViewError('a command group has no separators: start another group');
    }
    const key = JSON.stringify(wire);
    if (!out.has(key)) out.set(key, [wire, []]);
    out.get(key)[1].push(...list);
  }
  if (standard !== null && typeof standard === 'object') only(standard, STANDARD, 'standard commands');
  const on = (name) => (typeof standard === 'object' && standard !== null ? !!standard[name] : !!standard);
  return { items, groups: out, standard: Object.fromEntries(STANDARD.map((name) => [name, on(name)])) };
}

/** Follow a command's `enabled` and `checked`. */
function follow(item) {
  for (const name of ['enabled', 'checked']) {
    const value = item.state[name];
    if (value === undefined) continue;
    if (!I.isReactive(value)) {
      item[name] = !!value;
      continue;
    }
    if (name === 'checked') item.checked = false;
    let first = true;
    createEffect(() => {
      let now;
      try {
        now = !!I.read(value);
      } catch (e) {
        I.report(`error in '${name}' of the command '${item.id}'`, e);
        if (name === 'enabled') item.asked.failed = true;
        return;
      }
      if (name === 'enabled') gave(item.asked);
      if (now === item[name] && !first) return;
      item[name] = now;
      if (!first) {
        changedState.add(item.id);
        I.schedule();
      }
      first = false;
    });
  }
}

/** Declare what the window `win` was given as `commands`. */
export function declareCommands(win, options) {
  if (options === undefined) return;
  I.onCleanup(() => {
    sources.delete(win);
    changed();
  });
  createEffect(() => {
    let source;
    try {
      source = lowerCommands(I.read(options));
    } catch (e) {
      I.report('error in commands', e);
      if (sources.has(win)) sources.get(win).failed = true;
      return;
    }
    for (const [other, { items }] of sources) {
      if (other === win) continue;
      for (const id of source.items.keys()) {
        if (items.has(id)) I.report('commands', new I.ViewError(`two windows declare the command '${id}'`));
      }
    }
    for (const item of source.items.values()) {
      item.from = source;
      follow(item);
    }
    gave(source);
    sources.set(win, source);
    changed();
  });
}

/** Run the command `id` as its menu item would. Nothing happens while it is disabled. */
export function invokeCommand(id) {
  I.act('invokeCommand()', null, () => invokeNow(id));
}

function invokeNow(id) {
  const item = commands().get(id);
  if (!item) throw new TypeError(`invokeCommand(): there is no command '${id}'`);
  if (!item.enabled) return;
  const run = () => {
    try {
      item.run();
    } catch (e) {
      I.report(`error in the command '${id}'`, e);
    }
  };
  if (!item.look.confirm) {
    run();
    return;
  }
  const buttons = inPlatformOrder(item.look.confirm.buttons);
  I.showWireAlert({ ...item.look.confirm, buttons }).then((button) => {
    const role = button === null ? null : buttons[button].role;
    // It may have been disabled, or have gone, while the user was asked.
    const now = commands().get(id);
    if ((role === 'Default' || role === 'Destructive') && now?.enabled) run();
  });
}

/** A confirmation's buttons where the platform has them, as the core puts
 *  those of a command chosen from a menu (`alert_order`). */
function inPlatformOrder(buttons) {
  if (buttons.length === 0) return [{ title: 'OK', role: 'Default' }];
  const of = (role) => buttons.find((b) => b.role === role);
  const primary = of('Default') ?? of('Destructive');
  const cancel = of('Cancel');
  const others = buttons.filter((b) => b !== primary && b !== cancel);
  const order = {
    windows: [primary, ...others, cancel],
    linux: [cancel, ...others, primary],
  }[I.host().platform] ?? [...others, cancel, primary];
  return order.filter(Boolean);
}

const looks = (item) => JSON.stringify(item.look);
/** Whether `item` does what `known` was registered for, and says the same: the
 *  user chose, and answered its confirmation, by what they read. */
const isStill = (known, item) => known.handler === item.handler && known.look === looks(item);

/**
 * Whether a function that is a method finds the same in the declarations `a`
 * and `b`. A plain object has only what `only` lets it have, so one that is
 * made anew at each render is the same with the same signals. An object of a
 * class may keep to itself which record it is for. Neither is read again.
 */
const isSame = (a, b) => a.by === b.by || (a.plain && b.plain && a.signals.every((signal, i) => signal === b.signals[i]));

function wireCommand(item) {
  let known = registered.get(item.id);
  // What the user has chosen already is for the declaration there was then, also
  // while they are asked: another one has a callback of its own.
  if (!known || !isStill(known, item) || !isSame(known, item)) {
    const run = (keys) => item.run(keys);
    run.made = item.made;
    run.command = known = { id: item.id, by: item.by, plain: item.plain, signals: item.signals, handler: item.handler, look: looks(item), menu: item.menu, callback: register(run), run };
    registered.set(item.id, known);
  }
  const { enabled, checked } = item;
  return { ...schema.defaults.command, id: item.id, ...item.look, enabled, checked, callback: known.callback };
}

/** What was made in the turn that ends, and is there still, is for what the app
 *  shows now. */
function endTurn(known) {
  began = I.switches();
  for (const one of fresh) {
    // What came after it could not be built, so it may be for the rows before.
    if (one.failed || one.from?.failed) continue;
    one.made = began;
    const own = registered.get(one.id);
    if (own && known.get(one.id) === one) own.run.made = began;
  }
  fresh.clear();
}

/** Put what commands and menus need into the batch about to go. `within` a
 *  turn: the app may change more of them. */
export function settle(ops, within) {
  const known = commands();
  if (dirty) {
    dirty = false;
    const items = new Map(known);
    // An op of this batch may name a command that is gone again.
    for (const [id, item] of inBatch) {
      if (items.has(id)) continue;
      items.set(id, item);
      changed();
    }
    const groups = new Map();
    const standard = { edit: false, window: false, quit: false };
    for (const source of sources.values()) {
      for (const [key, [wire, list]] of source.groups ?? []) {
        if (!groups.has(key)) groups.set(key, [wire, []]);
        groups.get(key)[1].push(...list);
      }
      for (const name of STANDARD) if (source.standard?.[name]) standard[name] = true;
    }
    for (const id of [...registered.keys()]) if (!items.has(id)) registered.delete(id);
    for (const m of partial) ops.push({ SetContextMenu: { id: m.id, entries: menuOf(m) } });
    const op = {
      SetCommands: { commands: [...items.values()].map(wireCommand), groups: [...groups.values()], standard },
    };
    const json = JSON.stringify(op);
    if (json !== (sentCommands ?? EMPTY)) {
      ops.unshift(op);
      sentCommands = json;
      changedState.clear();
      const shown = [...items.values()].filter((item) => !item.menu);
      const bars = JSON.stringify([shown.map((item) => [item.id, item.look, registered.get(item.id).callback]), op.SetCommands.groups, standard]);
      if (sentBars !== null && bars !== sentBars) ops.push(...toolbarsAgain());
      sentBars = bars;
    }
  }
  for (const id of changedState) {
    const item = known.get(id);
    if (item) ops.push({ SetCommandState: { command: id, enabled: item.enabled, checked: item.checked } });
  }
  if (changedState.size > 0) sentCommands = '';
  changedState.clear();
  inBatch.clear();
  if (!within) endTurn(known);
}

const EMPTY = JSON.stringify({ SetCommands: { commands: [], groups: [], standard: { edit: false, window: false, quit: false } } });

// ---------------------------------------------------------------------------
// Context menus.

/**
 * Give the node `m` the menu `value`: entries, or a closure or signal of
 * them; `undefined` for none. On rows, the handlers of the menu's own
 * items get the keys the menu was opened for.
 */
export function configureMenu(m, value, rows) {
  if (value === undefined) {
    if (!m.menu) return;
    dropMenu(m);
    I.emit({ SetContextMenu: { id: m.id, entries: [] } });
    // Nobody follows its rows from here on (see `rowsFrom`).
    // What is typed in them has nothing to do with it.
    if (rows) I.ofAnother(m, false);
    return;
  }
  if (!m.menu) {
    m.menu = { items: new Map(), sent: '[]', made: 0, failed: false, withdrawn: false, gone: false };
    // What was made before knows nothing of these rows.
    if (rows) m.switched = I.switchOver();
  }
  const { menu } = m;
  createEffect(() => {
    const items = new Map();
    let wire;
    try {
      const own = (o, path) => {
        only(o, ENTRY, 'a menu item');
        const item = command(o, `@${m.id}/${path}`, 'a menu item');
        if (rows) {
          if (o.confirm !== undefined) throw new I.ViewError("a row's menu item takes no 'confirm': ask with showAlert()");
          item.run = (keys) => o.onInvoke(keys);
        }
        item.menu = menu;
        item.from = menu;
        return item;
      };
      wire = entries(I.read(value) ?? [], items, own, 'a context menu');
    } catch (e) {
      I.report('error in a context menu', e);
      menu.failed = true;
      if (rows) withdraw(m);
      return;
    }
    gave(menu);
    menu.withdrawn = false;
    for (const item of items.values()) follow(item);
    menu.items = items;
    sources.set(menu, menu);
    changed();
    wire = knownOnly(wire, 'a context menu');
    const json = JSON.stringify(wire);
    if (json === menu.sent) return;
    menu.sent = json;
    I.emit({ SetContextMenu: { id: m.id, entries: wire } });
  });
}

/** The menus that were sent without the commands that were gone. */
const partial = new Set();

/**
 * The entries of the menu of `m`. The core takes none that names a command
 * which is gone: it is without that until there is one again.
 */
export function menuOf(m) {
  if (!m.menu) return [];
  const all = commands();
  const whole = JSON.parse(m.menu.sent);
  const entries = namedOnly(whole, (id) => all.has(id));
  if (JSON.stringify(entries) === m.menu.sent) partial.delete(m);
  else partial.add(m);
  return entries;
}

/** The rows of `m` are of another record now. */
export function ofAnother(m) {
  if (m.menu) withdraw(m);
}

/**
 * Where the menu of the rows of `m` could not be built, the one it has stays
 * while they are of the same record; of another, there is none until one can be
 * built.
 */
function withdraw(m) {
  const { menu } = m;
  if (menu.withdrawn || !outdated(menu, m.switched)) return;
  menu.withdrawn = true;
  menu.items = new Map();
  changed();
  if (menu.sent === '[]') return;
  menu.sent = '[]';
  I.emit({ SetContextMenu: { id: m.id, entries: [] } });
}

/**
 * The app's own keys of the rows that a choice in their menu was made for, or
 * `null` where it acts on something else by now: the core made it before it
 * heard of what the app changed since. The node is of something else, or a row
 * is gone or disabled.
 */
function chosenRows({ node, subject, keys }) {
  const m = I.nodes.get(node);
  if (!m?.menu || m.menu.withdrawn || m.subject !== subject) return null;
  if (m.rows) return m.rows.mayActOn(keys) ? m.rows.raws(keys) : null;
  // A sidebar's; a record without a key goes by its place.
  const keyOf = (record, i) => String(record.key ?? i);
  const there = new Set([...m.sources.values()].flatMap(({ value }) => (value ?? []).map(keyOf)));
  return keys.every((key) => there.has(key)) ? keys : null;
}

/** Whether `menu` says for which rows a menu was opened. A host may be written
 *  by hand. */
const namesRows = ({ node, subject, keys }) =>
  [node, subject].every((n) => Number.isSafeInteger(n) && n >= 0) && Array.isArray(keys) && keys.every((key) => typeof key === 'string');

/**
 * What a choice of the command `id` in the menu of the rows of `m` runs, made
 * with `callback`: what the app has for the command now, if that still does
 * and says the same, on the object it has now; else `callback`, if that was
 * made for the record that they are of now. An open menu is a snapshot, so one
 * that was replaced since runs, but not one that another record's rows had.
 * `null`: nothing.
 */
function runOf(m, id, callback) {
  const { switched } = m;
  const item = commands().get(id);
  // What the app says now comes first, also for one that was replaced. It may
  // not have been able to say what it has for this record.
  if (item && (!item.enabled || outdated(item.from, switched) || outdated(item.asked, switched))) return null;
  const run = callbacks.get(callback);
  if (item && run?.command?.id === id && isStill(run.command, item)) return item.run;
  return run?.made >= switched ? run : null;
}

/** A command was chosen; one of a menu of rows is for those, or for nothing. */
function commandEvent({ id, callback, window, row_menu: menu }) {
  const ofRows = menu !== undefined && menu !== null;
  if (ofRows && !namesRows(menu)) {
    I.report('a command from the core was lost (a bug in the host)', new Error(`the command '${id}' has the row_menu ${JSON.stringify(menu)}`));
    return;
  }
  const keys = ofRows ? chosenRows(menu) : undefined;
  if (keys === null) return;
  const run = ofRows ? runOf(I.nodes.get(menu.node), id, callback) : callbacks.get(callback);
  // An item of a menu's own is for what its view showed. One of the menu bar's that
  // is in it too acts on what is current.
  if (run?.command?.menu?.gone) return;
  runIn(run, window, `the command '${id}'`, keys);
}

/** The node `m` has no menu any more. `gone`: nor is there the node, and its menu
 *  is over, also one that is still open. */
export function dropMenu(m, gone = false) {
  if (gone && m.menu) m.menu.gone = true;
  if (!m.menu) return;
  sources.delete(m.menu);
  partial.delete(m);
  m.menu = null;
  changed();
}

/** `list` without what names no command, which is reported. */
function knownOnly(list, what) {
  const all = commands();
  const known = (id) => {
    const item = all.get(id);
    if (item) inBatch.set(id, item);
    else I.report(what, new I.ViewError(`there is no command '${id}'`));
    return !!item;
  };
  return namedOnly(list, known);
}

/** `list` without the entries of commands that are not `known`. */
function namedOnly(list, known) {
  const walk = (entries) =>
    entries.flatMap((e) => {
      if (e.Command !== undefined) return known(e.Command) ? [e] : [];
      if (e.Submenu) return [{ Submenu: { title: e.Submenu.title, entries: walk(e.Submenu.entries) } }];
      if (e.role?.Command !== undefined) return known(e.role.Command) ? [e] : [];
      return [e];
    });
  return walk(list);
}

// ---------------------------------------------------------------------------
// Toolbars.

/**
 * A toolbar's items on the wire, and its fields: where each one's wire id
 * goes (`role`), and what tells it from the others.
 */
export function lowerToolbar(list) {
  if (!Array.isArray(list)) throw new I.ViewError('toolbar must be an array of items');
  const ids = new Set();
  const fields = [];
  const items = [];
  const field = (item, kind, handler, what, look, role) => {
    const { id } = item;
    if (id !== undefined) {
      if (typeof id !== 'string' || id === '') throw new I.ViewError(`the id of a toolbar item must be a text, got ${JSON.stringify(id)}`);
      if (ids.has(id)) throw new I.ViewError(`the toolbar has two items with the id '${id}'`);
      ids.add(id);
    }
    const value = item[kind];
    fields.push({ kind, id, handler, what, look: JSON.stringify(look), role, binding: typeof value?.set === 'function' ? value : null });
  };
  for (const item of list) {
    if (item === null || item === undefined || item === false) continue;
    const placement = item.placement === undefined ? null : I.wireEnum('ToolbarPlacement', item.placement, 'toolbar placement');
    let role;
    if (item.command !== undefined) {
      only(item, ['command', 'placement'], 'a toolbar command');
      role = { Command: String(item.command) };
    } else if (item.search !== undefined) {
      only(item, ['search', 'prompt', 'onSearch', 'placement', 'id'], 'a toolbar search field');
      const placeholder = item.prompt === undefined ? '' : text(item.prompt);
      role = { Search: { id: '', placeholder, text: text(item.search) } };
      field(item, 'search', item.onSearch, 'onSearch', placeholder, role.Search);
    } else if (item.choice !== undefined) {
      only(item, ['choice', 'options', 'onChoose', 'placement', 'id'], 'a toolbar choice');
      const options = I.read(item.options).map((o) =>
        typeof o === 'string' ? [o, null] : [String(o.title), o.icon === undefined ? null : I.wireEnum('Icon', o.icon, 'icon')],
      );
      role = { Choice: { id: '', options, selected: I.num(I.read(item.choice), 'choice') } };
      field(item, 'choice', item.onChoose, 'onChoose', options, role.Choice);
    } else if (item.flexibleSpace) role = 'FlexibleSpace';
    else if (item.separator) role = 'Separator';
    else throw new I.ViewError(`unknown toolbar item ${JSON.stringify(item)}: expected { command }, { search }, { choice }, { flexibleSpace } or { separator }`);
    items.push({ role, placement });
  }
  return { items, fields };
}

/**
 * Give each of `fields` its id on the wire. What the user types or chooses
 * belongs to the field that was shown, so an id is never that of another
 * field: the one a field had stays its own while it is the same field, and
 * goes with it. The same field has the same `id`, writes the same signal
 * and, with another look, has the same handler still (a choice's numbers
 * mean something only among the same options).
 */
function nameFields(toolbar, fields) {
  const left = [...toolbar.fields.values()];
  // The code that made the field was replaced (dev mode): its signals and its
  // handlers are others, and what is left to know the field by is its `id`.
  const { replaced } = toolbar;
  const same = (a, b) =>
    a.kind === b.kind &&
    a.id === b.id &&
    (replaced || (a.binding === b.binding && (a.look === b.look || (a.kind === 'search' && a.handler === b.handler))));
  const keep = (field, old) => {
    field.role.id = old.role.id;
    left.splice(left.indexOf(old), 1);
  };
  for (const field of fields) {
    const old = left.find((o) => same(o, field) && o.handler === field.handler);
    if (old) keep(field, old);
  }
  // A closure made anew is another handler of the same field, where there is
  // no doubt which field that is.
  const rest = fields.filter((f) => f.role.id === '');
  const pairs = rest.map((field) => {
    const old = left.filter((o) => same(o, field));
    return old.length === 1 && rest.filter((f) => same(old[0], f)).length === 1 ? old[0] : null;
  });
  rest.forEach((field, i) => {
    if (pairs[i]) keep(field, pairs[i]);
    else field.role.id = `${field.id ?? field.kind}#${++toolbar.named}`;
  });
  toolbar.fields = new Map(fields.map((f) => [f.role.id, f]));
}

/** Follow what the window `win` was given as `toolbar`. */
export function declareToolbar(win, value) {
  if (value === undefined) {
    if (win.toolbar && win.toolbar.sent !== '[]') I.emit({ SetToolbar: { window: win.id, items: [] } });
    win.toolbar = undefined;
    return;
  }
  // A window has one already when its code was replaced (dev mode).
  win.toolbar = { items: [], fields: new Map(), named: 0, sent: '[]', ...win.toolbar, replaced: win.toolbar !== undefined };
  createEffect(() => {
    let lowered;
    try {
      lowered = lowerToolbar(I.read(value));
    } catch (e) {
      I.report('error in a toolbar', e);
      return;
    }
    const { toolbar } = win;
    if (toolbar.replaced) keepTyped(toolbar, lowered.fields);
    nameFields(toolbar, lowered.fields);
    toolbar.replaced = false;
    const items = knownOnly(lowered.items, 'a toolbar');
    const json = JSON.stringify(items);
    if (json === toolbar.sent) return;
    toolbar.items = items;
    toolbar.sent = json;
    I.emit({ SetToolbar: { window: win.id, items } });
  });
}

/** What the user typed stays in a search field that follows no signal. */
function keepTyped(toolbar, fields) {
  for (const field of fields) {
    if (field.kind !== 'search' || field.binding) continue;
    const old = [...toolbar.fields.values()].filter((o) => o.kind === 'search' && o.id === field.id);
    if (old.length === 1) field.role.text = old[0].role.text;
  }
}

/** The toolbars a change of the commands builds anew, with what the user
 *  has typed in them. */
function toolbarsAgain() {
  const out = [];
  for (const { id, toolbar } of I.windows.values()) {
    if (toolbar?.items.some((item) => item.role.Search?.text)) {
      out.push({ SetToolbar: { window: id, items: toolbar.items } });
    }
  }
  return out;
}

/** The user typed in a toolbar's field, or chose in it. */
function toolbarEvent(window, id, role, name, value) {
  const win = I.windows.get(window);
  if (!win?.toolbar) return;
  const { toolbar } = win;
  const field = toolbar.fields.get(id);
  // Of a field that is gone: nobody is left to hear it.
  if (!field) return;
  const item = toolbar.items.find((i) => i.role[role]?.id === id);
  // The field shows it already: a write of the same value sends nothing.
  if (item) {
    item.role[role][name] = value;
    toolbar.sent = JSON.stringify(toolbar.items);
  }
  I.handling(window);
  field.binding?.set(value);
  if (!field.handler) return;
  try {
    field.handler(value);
  } catch (e) {
    I.report(`error in ${field.what} handler`, e);
  }
}

// ---------------------------------------------------------------------------
// Requests: what the app asks for and the core answers once.

/** The requests without an answer, by id. Each has the `op` that asks, and the
 *  number of the `batch` that it went in. */
const requests = new Map();
let nextRequest = 1;

/**
 * Ask with the op `make(id)`, for `win` (`null` for the app). `settle` runs
 * once: with the answer, or `null` when it went away without one. `what` and
 * `by`: see `act` in index.js.
 */
export function ask(what, by, win, make, settle) {
  const id = nextRequest++;
  const request = { win, settle, by: I.dev()?.asking(by) };
  requests.set(id, request);
  // Of code that was replaced: it goes away without an answer.
  // One that was answered while it waited for its window is not sent.
  send(what, by, win, () => (requests.has(id) ? (request.op = make(id)) : null), () => answer(id, null));
  return id;
}

/**
 * Dev mode: the code that `gone` names was replaced. What it asked for is
 * settled without an answer, and its dialogs close, but for one that `stays`.
 * How many there were.
 */
export function endRequests(gone) {
  const ended = { requests: 0, dialogs: 0 };
  for (const [id, request] of [...requests]) {
    if (request.stays || !gone(request.by)) continue;
    if (request.dialog) {
      ended.dialogs++;
      I.emit({ CloseDialog: { id } });
    } else ended.requests++;
    answer(id, null);
  }
  return ended;
}

/** Dev mode: what the dropped code asked for was never sent, and has no answer. */
export function dropRequests(gone) {
  for (const [id, request] of [...requests]) if (gone(request.by)) answer(id, null);
}

/** Send `make()` in a batch of its own, after what is already queued, so
 *  nothing else that the core refuses can take it along. */
function send(what, by, win, make, gone) {
  const show = () => {
    const op = make();
    if (op) I.sendAlone(op);
  };
  I.act(what, by, () => (win?.afterOpen ? win.afterOpen.push(show) : show()), gone);
}

function answer(id, value, refused = false) {
  const request = requests.get(id);
  if (!request) return;
  requests.delete(id);
  request.settle(value, refused);
}

/** Settle, without an answer, the requests whose window or app is gone. */
export function settleRequests(gone) {
  for (const [id, request] of [...requests]) if (gone(request)) answer(id, null);
}

/** The core refused the request `id`: it is settled without an answer. */
export const refusedRequest = (id) => answer(id, null, true);

/** The requests among `ops` go in the batch `number`. */
export function requestsIn(ops, number) {
  if (requests.size === 0) return;
  for (const request of requests.values()) if (request.op && ops.includes(request.op)) request.batch = number;
}

/** So is each request of the batch `number`, of which nothing was read. */
export function refusedRequests(number) {
  for (const [id, request] of [...requests]) if (request.batch === number) refusedRequest(id);
}

/** The window an option names, or else the one the app is busy with. */
export function targetWindow(options, what) {
  if (options.window === undefined || options.window === null) {
    const win = I.busyWindow();
    if (win) return win;
    throw new TypeError(`${what}(): which window? Pass 'window', from useWindow()`);
  }
  return I.windowOf(options.window, what);
}

function checked(what, f) {
  try {
    return f();
  } catch (e) {
    throw e instanceof I.ViewError ? new TypeError(`${what}(): ${e.message}`) : e;
  }
}

const FILE_DIALOG = ['title', 'message', 'allowedExtensions', 'defaultFilename', 'multiple', 'directories', 'presentation', 'window'];

function fileDialog(kind, options, what) {
  return new Promise((resolve) => {
    const wire = checked(what, () => {
      only(options, FILE_DIALOG, 'its options');
      const w = { ...schema.defaults.fileDialog };
      if (options.title !== undefined) w.title = String(options.title);
      if (options.message !== undefined) w.message = String(options.message);
      if (options.allowedExtensions !== undefined) w.allowed_extensions = options.allowedExtensions.map(String);
      if (options.defaultFilename !== undefined) w.default_filename = String(options.defaultFilename);
      if (options.multiple !== undefined) w.multiple = !!options.multiple;
      if (options.directories !== undefined) w.directories = !!options.directories;
      if (options.presentation !== undefined) w.presentation = I.wireEnum('DialogPresentation', options.presentation, 'presentation');
      return w;
    });
    const win = targetWindow(options, what);
    if (!win.open) {
      resolve([]);
      return;
    }
    ask(
      `${what}()`,
      options.window?._by,
      win,
      (id) => ({ ShowFileDialog: { id, window: win.id, kind, options: wire } }),
      (paths) => resolve((paths ?? []).map(path)),
    );
  });
}

/** A path as the host's file APIs take it: text, or its own units where it
 *  is not Unicode. */
export function path(p) {
  if (p.Utf8 !== undefined) return p.Utf8;
  return p.Unix ? Uint8Array.from(p.Unix) : Uint16Array.from(p.Windows);
}

/** Ask the user for files to open: their paths, none when cancelled. */
export function openFileDialog(options = {}) {
  return fileDialog('Open', options, 'openFileDialog');
}

/** Ask the user where to save: a path, or `null` when cancelled. */
export function saveFileDialog(options = {}) {
  return fileDialog('Save', options, 'saveFileDialog').then((paths) => paths[0] ?? null);
}

/** An open dialog: see {@link showDialog}. */
class DialogHandle {
  constructor() {
    this._id = 0;
    this._open = true;
    this._by = I.maker(this);
    this.closed = new Promise((resolve) => (this._resolve = resolve));
  }
  get isOpen() {
    return this._open;
  }
  /** Close it, as if the user had dismissed it. */
  close() {
    I.act('DialogHandle.close()', this._by, () => {
      if (this._id !== 0 && this._open) I.emit({ CloseDialog: { id: this._id } });
      else this._closeEarly = true;
    });
  }
  _settle(action) {
    if (!this._open) return;
    this._open = false;
    this._resolve(action);
  }
}

/**
 * Show a dialog around a view of the app's own, with `actions` below it.
 * `stays`, for who else keeps nodes: see `endRequests`.
 */
export function showDialog(options, stays) {
  if (!options || typeof options.title !== 'string') throw new TypeError('showDialog(): title is required and must be a string');
  if (typeof options.content !== 'function') throw new TypeError('showDialog(): content must be a function returning a view');
  const wire = checked('showDialog', () => {
    only(options, ['title', 'content', 'actions', 'dismissal', 'toolbar', 'window'], 'its options');
    const w = { ...schema.defaults.dialog, title: options.title };
    if (options.actions !== undefined) w.actions = I.wireButtons(options.actions);
    if (options.dismissal !== undefined) w.dismissal = I.wireEnum('DismissalSpec', options.dismissal, 'dismissal');
    if (options.toolbar !== undefined) w.toolbar = I.wireEnum('ModalToolbar', options.toolbar, 'toolbar');
    return w;
  });
  const win = targetWindow(options, 'showDialog');
  const dialog = new DialogHandle();
  if (!win.open) {
    dialog._settle(null);
    return dialog;
  }
  let scope = null;
  let content = null;
  const make = (id) => {
    // Now, and not when it was asked for: in dev mode the window has the
    // scope of the code that asks once that code runs.
    scope = I.contentScope(win).run(() => createScope());
    try {
      content = I.buildApart(scope, win, () => I.mountDetached(I.slotView(options.content(dialog)), win));
    } catch (e) {
      I.report('error in the content of a dialog', e);
    }
    if (!content || dialog._closeEarly) {
      if (content) I.remove(content);
      content = null;
      answer(id, null);
      return null;
    }
    dialog._id = id;
    requests.get(id).dialog = true;
    return { ShowDialog: { id, window: win.id, dialog: wire, content: content.id } };
  };
  const asked = ask('showDialog()', options.window?._by, win, make, (action, refused) => {
    // The core removes the content with the dialog, if there was one.
    if (content && refused) I.remove(content);
    else if (content) I.forget(content);
    if (scope) I.dispose(scope, 'a dialog');
    dialog._settle(action);
  });
  if (stays === true && requests.has(asked)) requests.get(asked).stays = true;
  return dialog;
}

let nextToast = 1;

/** Show a short message that goes away by itself. */
export function showToast(options) {
  const o = typeof options === 'string' ? { message: options } : options;
  if (!o || typeof o.message !== 'string') throw new TypeError('showToast(): message is required and must be a string');
  const toast = checked('showToast', () => {
    only(o, ['message', 'action', 'timeout', 'window'], 'its options');
    const w = { ...schema.defaults.toast, id: `toast${nextToast++}`, message: o.message };
    if (o.timeout !== undefined) {
      const ms = Math.round(I.num(o.timeout, 'timeout'));
      if (!Number.isSafeInteger(ms) || ms < 0) throw new I.ViewError(`timeout must be 0 or more milliseconds, got ${JSON.stringify(o.timeout)}`);
      w.timeout_ms = ms;
    }
    return w;
  });
  const { action } = o;
  if (action !== undefined && (typeof action?.title !== 'string' || typeof action.onInvoke !== 'function')) {
    throw new TypeError("showToast(): an action has a 'title' and an 'onInvoke' function");
  }
  const win = targetWindow(o, 'showToast');
  if (!win.open) return;
  send('showToast()', o.window?._by, win, () => {
    if (action) toast.action = { title: action.title, callback: register(() => action.onInvoke()) };
    return { ShowToast: { window: win.id, toast } };
  });
}

/** Have a screen reader read `message` out, without moving the focus. */
export function announce(message, options = {}) {
  if (typeof message !== 'string') throw new TypeError('announce(): message must be a string');
  const priority = checked('announce', () => {
    only(options, ['priority', 'window'], 'its options');
    return I.wireEnum('AnnouncementPriority', options.priority ?? 'polite', 'priority');
  });
  const win = options.window ? I.windowOf(options.window, 'announce') : I.busyWindow();
  const heard = () => I.live() && (!win || win.open);
  // First: what the backend can do is not known before the app runs.
  if (message === '' || !heard()) return false;
  // Not followed: an effect that announces does not run again for this.
  let said = untrack(() => I.capabilities.announcements);
  const show = () => {
    I.flushOps(true);
    // What was queued can close the window, or end the app.
    if (!heard()) said = false;
    // Sent without the capability too: the core says once, in debug builds,
    // what is missing.
    else I.sendAlone({ Announce: { window: win ? win.id : null, message, priority } });
  };
  const later = () => (win?.afterOpen ? win.afterOpen.push(show) : show());
  I.act('announce()', options.window?._by, later, () => (said = false));
  return said;
}

// ---------------------------------------------------------------------------
// Events.

/** Handle an event of the app that is not a node's or a window's. */
export function shellEvent(event) {
  if (event.Command) commandEvent(event.Command);
  else if (event.CallbacksRetired) retire(event.CallbacksRetired.callbacks);
  else if (event.ToastAction) invoke(event.ToastAction.callback, event.ToastAction.window, "a toast's action");
  else if (event.ToolbarSearch) toolbarEvent(event.ToolbarSearch.window, event.ToolbarSearch.item, 'Search', 'text', event.ToolbarSearch.text);
  else if (event.ToolbarChoice) toolbarEvent(event.ToolbarChoice.window, event.ToolbarChoice.item, 'Choice', 'selected', event.ToolbarChoice.selected);
  else if (event.Alert) answer(event.Alert.id, event.Alert);
  else if (event.FileDialog) answer(event.FileDialog.id, event.FileDialog.paths);
  else if (event.Dialog) answer(event.Dialog.id, event.Dialog.action);
  else return false;
  return true;
}
