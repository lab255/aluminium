// aluminium/rows — rows from data: `RowStore`, `ui.List` and `ui.Table`
// (docs/TYPESCRIPT.md, "Lists and tables").
//
// Items stay the app's objects. Each has a record (its texts and flags) in
// the core, sent whole once and by its edits from then on. What changed is
// read off the store's own edits, or found by key and object identity: an
// item that is the same object costs no call of `cell` or `row`. The rows
// are sorted here, and the core is told the new order.
//
// A cell's view is built when its row is on screen: the core asks for it
// (`CellsWanted`) with the callback id in the row's record, and says when it
// is over (`CellsReleased`).

import { createScope, effect as createEffect, probe, signal as createSignal, untrack } from './reactive.js';
import { schema } from './schema.js';
import { __internals as I } from './index.js';
import { callbackOf, callbacksWhere, register, retire } from './shell.js';
import { NODE_TIMERS } from './cells.js';

const own = (o, name) => Object.prototype.hasOwnProperty.call(o, name);

// ---------------------------------------------------------------------------
// The store.

/** The mark of a disabled row in its record. In a text its quotes would be
 *  escaped. */
const DISABLED = '["disabled",{"Bool":true}]';

/** How many edits a store keeps for a list that has not read them yet:
 *  past that, the list compares its rows instead. */
const MAX_EDITS = 1024;

/**
 * Rows that know what changed in them. An edit costs what it changed, not
 * what the store holds. Reading one in a closure or an effect follows it.
 */
export class RowStore {
  constructor(items = []) {
    this._rows = Array.from(items);
    this._version = createSignal(0);
    this._readers = new Set();
    /** Where the rows are that an `update` is changing: they may move, or go. */
    this._updating = [];
  }
  get length() {
    this._version.get();
    return this._rows.length;
  }
  get isEmpty() {
    return this.length === 0;
  }
  get(index) {
    this._version.get();
    return this._rows[index];
  }
  /** The rows now, as an array of their own. */
  toArray() {
    this._version.get();
    return this._rows.slice();
  }
  [Symbol.iterator]() {
    return this.toArray()[Symbol.iterator]();
  }
  push(...items) {
    this.splice(this._rows.length, 0, items);
  }
  extend(items) {
    this.splice(this._rows.length, 0, items);
  }
  insert(index, item) {
    this._within(index, this._rows.length, 'insert');
    this.splice(index, 0, [item]);
  }
  /** Remove the row at `index`, and return it. */
  remove(index) {
    this._within(index, this._rows.length - 1, 'remove');
    const item = this._rows[index];
    this.splice(index, 1);
    return item;
  }
  /** Replace `count` rows from `start` with `items`. */
  splice(start, count, items = []) {
    const added = Array.from(items);
    this._within(start, this._rows.length, 'splice');
    this._within(start + count, this._rows.length, 'splice');
    if (count === 0 && added.length === 0) return;
    this._moving((at) => (at < start ? at : at < start + count ? -1 : at + added.length - count));
    this._rows = replaced(this._rows, start, count, added);
    this._changed({ at: start, remove: count, items: added });
  }
  /** Replace the row at `index` with `f(row)`; what `f` changes in place
   *  counts too, when it returns nothing. Where `f` itself moves the row, it
   *  is replaced where it is then; where `f` removes it, it stays gone. */
  update(index, f) {
    this._within(index, this._rows.length - 1, 'update');
    const row = { at: index };
    this._updating.push(row);
    let next;
    try {
      next = untrack(() => f(this._rows[index]));
    } finally {
      this._updating.splice(this._updating.indexOf(row), 1);
    }
    const { at } = row;
    if (at < 0) return;
    if (next !== undefined) this._rows[at] = next;
    this._changed({ at, set: this._rows[at] });
  }
  /** Move `count` rows from `from` to `to`, an index among the rest. */
  moveRow(from, count, to) {
    const rest = this._rows.length - count;
    this._within(from, rest, 'moveRow');
    this._within(to, rest, 'moveRow');
    if (from === to || count === 0) return;
    this._moving((at) => {
      if (at >= from && at < from + count) return to + at - from;
      const among = at < from ? at : at - count;
      return among < to ? among : among + count;
    });
    moved(this._rows, from, count, to);
    this._changed({ from, count, to });
  }
  /** Replace every row. A row whose key and object are the same is kept. */
  setAll(items) {
    const rows = Array.from(items);
    this._moving((at) => rows.indexOf(this._rows[at]));
    this._rows = rows;
    this._changed(null);
  }
  /** The rows are about to move: the one at `at` to `to(at)`, below 0 when it goes. */
  _moving(to) {
    for (const row of this._updating) if (row.at >= 0) row.at = to(row.at);
  }
  _within(index, last, what) {
    if (!Number.isInteger(index) || index < 0 || index > last) {
      throw new RangeError(`RowStore.${what}(): ${index} is out of range (0 to ${last})`);
    }
  }
  _changed(edit) {
    for (const reader of this._readers) reader.push(edit);
    this._version.set(this._version.peek() + 1);
  }
}

/** `rows` with `count` from `at` replaced. A big array of new ones is not
 *  spread into a call, which has a limit. */
function replaced(rows, at, count, added) {
  if (added.length > 10_000) return rows.slice(0, at).concat(added, rows.slice(at + count));
  rows.splice(at, count, ...added);
  return rows;
}

function moved(rows, from, count, to) {
  const block = rows.splice(from, count);
  if (block.length > 10_000) {
    const tail = rows.splice(to);
    for (const list of [block, tail]) for (const row of list) rows.push(row);
  } else rows.splice(to, 0, ...block);
}

/** What one list has not read of its store's edits. */
class Reader {
  constructor(store) {
    this.store = store;
    this.edits = [];
    /** Items an `update` may have changed in place. */
    this.touched = new Set();
    store._readers.add(this);
  }
  push(edit) {
    if (edit && own(edit, 'set')) this.touched.add(edit.set);
    if (!this.edits) return;
    if (!edit || this.edits.length >= MAX_EDITS) {
      this.edits = null;
      return;
    }
    const last = this.edits.at(-1);
    if (edit.items && last?.items && edit.remove === 0 && edit.at === last.at + last.items.length) {
      for (const item of edit.items) last.items.push(item);
    } else this.edits.push(edit.items ? { ...edit, items: edit.items.slice() } : edit);
  }
  take() {
    const { edits, touched } = this;
    this.edits = [];
    this.touched = new Set();
    return { edits, touched };
  }
  /** What was taken could not be shown: compare the next time. */
  missed(touched) {
    this.edits = null;
    for (const item of touched) this.touched.add(item);
  }
  close() {
    this.store._readers.delete(this);
  }
}

// ---------------------------------------------------------------------------
// Records: a row as the core has it, written as JSON straight away (there
// may be 100,000 of them).

const q = JSON.stringify;
const LINES = (n, what) => {
  if (!Number.isInteger(n) || n < 0) throw new I.ViewError(`${what} must be a whole number, got ${q(n)}`);
  return `{"Int":${n}}`;
};
const iconText = (icon, what) => {
  if (!schema.icons.includes(icon)) {
    throw new I.ViewError(`${what}: unknown icon ${q(icon)} (the names are ui.IconName)`);
  }
  return `{"Text":${q(icon)}}`;
};
const textValue = (v) => `{"Text":${q(String(v))}}`;
const flagValue = (v) => `{"Bool":${!!v}}`;

/** Whether `id` is a factory of the row `entry` still. */
function isOf(entry, id) {
  for (const view of entry.views?.values() ?? []) if (view.id === id) return true;
  return false;
}

/** What the core asks for by its callback id when a row is on screen: `build`
 *  gives the view, or is who renders it (`rowsOf` in `__renderer`). */
class Factory {
  constructor(build, entry, slot) {
    this.build = build;
    this.entry = entry;
    this.slot = slot;
    this.m = entry.m;
  }
}

/** Drop the factories in `views` that are neither the core's nor in `keep`:
 *  it was never told of them, so it never retires them. */
function dropUnsent(entry, views, keep) {
  if (!views) return;
  for (const [slot, { id }] of views) {
    if (entry.core?.get(slot)?.id !== id && keep?.get(slot)?.id !== id) retire([id]);
  }
}

/** The factory `build` of the view `slot` of `entry`: the id the core asks
 *  for it with. The same function keeps its id while the rows are of the same
 *  record: what it built for another one may read and write that. */
function factory(entry, slot, build, what) {
  if (typeof build !== 'function' && typeof build?.show !== 'function') throw new I.ViewError(`${what} must be a function returning a view`);
  const known = entry.views?.get(slot);
  const { era } = entry;
  const id = known?.build === build && known.era === era ? known.id : register(new Factory(build, entry, slot));
  entry.next ??= new Map();
  entry.next.set(slot, { build, id, era });
  return `{"Int":${id}}`;
}

const TRUNCATION = { none: 'None', middle: 'Middle', end: 'End' };

const CELL_FIELDS = {
  detail: textValue,
  icon: (v) => iconText(v, "a cell's icon"),
  lines: (v) => LINES(v, "a cell's lines"),
  detailLines: (v) => LINES(v, "a cell's detailLines"),
  truncation: (v) => {
    if (!TRUNCATION[v]) throw new I.ViewError(`invalid truncation ${q(v)}: expected 'none', 'middle' or 'end'`);
    return `{"Text":"${TRUNCATION[v]}"}`;
  },
  secondary: flagValue,
};

/** The record of a table's row: `item` in each of `columns`. */
function tableRecord(entry, { columns, disabled, rowTestId, cells: hosted }) {
  const { item } = entry;
  let cells = '';
  let options = '';
  for (let i = 0; i < columns.length; i++) {
    const cell = columns[i].cell(item);
    let text = '';
    let more = '';
    if (typeof cell === 'string') text = cell;
    else if (typeof cell === 'number') {
      text = String(cell);
      more = ',["number",{"Bool":true}]';
    } else if (cell && typeof cell === 'object') {
      if (cell.number !== undefined) {
        text = String(cell.number);
        more = ',["number",{"Bool":true}]';
      } else if (cell.text !== undefined) text = String(cell.text);
      for (const name in cell) {
        const value = cell[name];
        if (value === undefined || value === null || name === 'text' || name === 'number') continue;
        if (name === 'view' && hosted) throw new I.ViewError("a cell has no 'view' here: it is a prop of the column");
        if (name === 'view') more += `,["view",${factory(entry, i, value, "a cell's view")}]`;
        else if (own(CELL_FIELDS, name)) more += `,["${name}",${CELL_FIELDS[name](value)}]`;
        else throw new I.ViewError(`a cell has no '${name}': expected text, number, view, ${Object.keys(CELL_FIELDS).join(', ')}`);
      }
    } else if (cell !== null && cell !== undefined) {
      throw new I.ViewError(`the column '${columns[i].id}' gave ${q(cell)} for a cell: expected text, a number or an object`);
    }
    // By the column's name: columns that change places keep their views' ids.
    const { id: slot } = columns[i];
    if (isShown(hosted?.views.get(slot)?.(item))) more += `,["view",${factory(entry, slot, hosted.host)}]`;
    cells += `${i ? ',' : ''}{"Text":${q(text)}}`;
    if (more) options += `${options ? ',' : ''}{"Record":[["column",{"Int":${i}}]${more}]}`;
  }
  let out = `{"Record":[["key",{"Text":${q(entry.key)}}],["cells",{"List":[${cells}]}]`;
  if (options) out += `,["cellOptions",{"List":[${options}]}]`;
  if (disabled && disabled(item)) out += `,${DISABLED}`;
  const id = rowTestId && rowTestId(item);
  if (id !== undefined && id !== null) out += `,["testId",${textValue(id)}]`;
  return `${out}]}`;
}

const ROW_FIELDS = {
  title: textValue,
  subtitle: textValue,
  icon: (v) => iconText(v, "a row's icon"),
  detail: textValue,
  disabled: flagValue,
  testId: textValue,
  titleLines: (v) => LINES(v, "a row's titleLines"),
  subtitleLines: (v) => LINES(v, "a row's subtitleLines"),
};

/** The record of a list's row. */
function listRecord(entry, { row, cells }) {
  let shown = row(entry.item);
  if (typeof shown === 'string') shown = { title: shown };
  if (!shown || typeof shown !== 'object' || shown.title === undefined) {
    throw new I.ViewError(`ui.List row() gave ${q(shown)}: expected text, or an object with a 'title'`);
  }
  let out = `{"Record":[["key",{"Text":${q(entry.key)}}]`;
  for (const name in shown) {
    const value = shown[name];
    if (value === undefined || value === null) continue;
    if (name === 'accessory' && cells) throw new I.ViewError("a row has no 'accessory' here: it is a prop of the list");
    if (name === 'accessory') out += `,["accessory",${factory(entry, 0, value, "a row's accessory")}]`;
    else if (own(ROW_FIELDS, name)) out += `,["${name}",${ROW_FIELDS[name](value)}]`;
    else throw new I.ViewError(`a row has no '${name}': expected accessory, ${Object.keys(ROW_FIELDS).join(', ')}`);
  }
  if (isShown(cells?.views.get(0)?.(entry.item))) out += `,["accessory",${factory(entry, 0, cells.host)}]`;
  return `${out}]}`;
}
const isShown = (view) => view !== null && view !== undefined && typeof view !== 'boolean';

// ---------------------------------------------------------------------------
// The rows of one list or table.

function comparatorOf({ sort: by, columns }) {
  const sort = by?.get();
  const column = sort && columns.find((c) => c.id === sort.column);
  if (!column?.sortBy) return { id: null, by: null };
  const { sortBy } = column;
  const down = sort.direction === 'descending';
  return { id: `${sort.column} ${down}`, by: down ? (a, b) => sortBy(b, a) : sortBy };
}

function arrayOf(items) {
  if (items === null || items === undefined || typeof items[Symbol.iterator] !== 'function') {
    throw new I.ViewError(`items must be an array, a RowStore, or a signal or closure of one, got ${q(items)}`);
  }
  return Array.isArray(items) ? items : Array.from(items);
}

/** The items of the first `n` rows that the list or table `view` would show in `win`.
 *  Throws what the app's functions for these rows throw. Nothing is shown or kept. */
export function firstRows(view, win, n) {
  const { props: how, record } = view.rows;
  return untrack(() => {
    const given = how.items instanceof RowStore ? how.items : I.withWindow(win, () => I.read(how.items));
    const items = given instanceof RowStore ? given._rows.slice() : arrayOf(given).slice();
    const { by } = comparatorOf(how);
    if (by) items.sort(by);
    const first = items.slice(0, n);
    first.forEach((item, i) => {
      const entry = { m: null, era: 0, item, key: String(how.key(item, i)), views: null, core: null, next: null };
      try {
        record(entry, how);
      } finally {
        dropUnsent(entry, entry.next);
      }
    });
    return first;
  });
}

/** Past this many places that changed, new rows go to the end and one
 *  `order` puts every row where it belongs. */
const MAX_SPLICES = 64;

class Rows {
  constructor(m) {
    this.m = m;
    /** The rows as the core has them, in its order. */
    this.shown = [];
    this.byKey = new Map();
    this.sent = false;
    this.reader = null;
    /** Whether the items are of another source than the rows shown, and how
     *  sure that is (see `rowsFrom`). */
    this.other = null;
    /** Rows whose record changed by itself: its signals did. */
    this.dirty = new Set();
    /** Rows whose record read signals that the last view's functions followed:
     *  nothing follows them until it is made again. */
    this.stale = new Set();
    this.warned = false;
    this.sortedBy = null;
    this.selected = undefined;
    /** The keys that the last batch to take rows away took, and whether it
     *  selects as well. */
    this.gone = { batch: -1, keys: new Set(), selects: false };
    /** The batch that last selected rows. */
    this.selectedIn = -1;
    /** What the core is about to say that it has left selected (see `late`):
     *  forgotten with the next write or event of the user, or when the core has
     *  said all that it had to (see `answered`). */
    this.left = null;
    /** Whether the timer that ends this runs, and whether to start it again then. */
    this.waiting = false;
    this.asked = false;
    this.timer = null; // the op that starts it
    this.answers = 0; // how many there were
    this.closed = false;
    this.asks = () => this.ask();
    /** Whether the core takes `key` as selected: its row is there, and enabled. */
    this.isRow = (key) => this.mayActOn([String(key)]);
    this.then = []; // what waits for one: [its number, function]
    this.later = (then) => (this.closed ? then() : this.then.push([Infinity, then]));
    /** Whether the app's selection was sent again since the user's last. */
    this.again = false;
    /** Whether some of what changed here was not sent. */
    this.partial = false;
    this.sort = undefined;
    this.layout = undefined;
    this.own = {};
  }

  /** Follow the items of `view`, whose functions may be new. */
  follow(view) {
    const { props, record } = view.rows;
    this.record = record;
    this.view = view;
    this.scope = createScope();
    // The old view's functions follow nothing any more.
    for (const entry of this.shown) {
      if (entry.followed) this.stale.add(entry);
      entry.followed = null;
    }
    let fresh = this.sent && !this.sameRows(props);
    this.how = props;
    createEffect(() => {
      let items;
      let compare;
      let edits = null;
      let touched = new Set();
      try {
        items = this.read(props.items);
        // The rows as they are now, and what changed in them until now. The
        // app's functions may change the store while they are shown: that is
        // another change, which runs this again.
        if (this.reader) ({ edits, touched } = this.reader.take());
        compare = this.comparator();
        const direct = edits && !compare.by && !this.sortedBy && this.sent && !fresh && !this.byPlace();
        if (!direct) {
          edits = null;
          items = items.slice();
        }
        if (compare.by) items.sort(compare.by);
      } catch (e) {
        this.reader?.missed(touched);
        I.report(`error in the items of ui.${view.spec.name}`, e);
        untrack(() => this.leave());
        return;
      }
      untrack(() => {
        try {
          this.settle();
          const sort = compare.id !== this.sortedBy;
          this.sortedBy = compare.id;
          if (edits) this.replay(edits);
          else this.show(items, touched, { fresh, sort });
          this.other = null;
        } catch (e) {
          I.report(`error in the rows of ui.${view.spec.name}`, e);
          // Part of what changed may be made here, and none of it is sent.
          this.reader?.missed(touched);
          this.partial = true;
          this.strays();
          this.leave();
        }
        this.tellHost();
        this.how.cells?.rowsAre(this.isRow);
        fresh = false;
        this.warn();
      });
    });
  }

  /** Have who renders the cells look which are still a row's, and what these show. */
  tellHost() {
    this.how.cells?.host.settled(this.how.cells, (entry, id) => this.byKey.get(entry.key) === entry && isOf(entry, id), this.asks, this.later);
  }

  /** The items could not be shown. The rows stay as they are, unless those are
   *  another source's: what is done in them would be done to this one's. */
  leave() {
    if (!this.other) return;
    this.reader?.missed(new Set());
    this.dirty.clear();
    if (this.shown.length > 0) this.show([], new Set(), { fresh: false, sort: false });
    this.other = null;
  }

  /** Whether a row that is shown has a view. */
  hostsViews() {
    return this.shown.some((entry) => entry.views?.size > 0);
  }

  /** Rows that were made for edits which failed before they were shown. */
  strays() {
    const shown = new Set(this.shown);
    for (const entry of this.byKey.values()) if (!shown.has(entry)) this.drop(entry);
  }

  /** Whether `how` makes each row's record as the last view did. */
  sameRows(how) {
    const old = this.how;
    const same = (a, b) => a.length === b.length && a.every((v, i) => v === b[i]);
    const made = (h) => [h.row, h.disabled, h.rowTestId, h.key, ...(h.columns ?? []).flatMap((c) => [c.id, c.cell]), ...(h.cells ? [...h.cells.views].flat() : [])];
    return same(made(old), made(how));
  }

  /** The items now, followed: a store's, a signal's, a closure's or an array.
   *  A store that is the same as before keeps its reader, however it is given. */
  read(source) {
    const from = (items) => {
      const other = I.rowsFrom(this.m, 'items', { given: source, value: items, store: items instanceof RowStore });
      if (other && this.other !== 'surely') this.other = other;
    };
    let items = source;
    if (!(source instanceof RowStore)) {
      try {
        items = I.withWindow(this.m.win, () => I.read(source));
      } catch (e) {
        from(undefined); // which store it would have been, nobody knows
        throw e;
      }
    }
    from(items);
    if (items instanceof RowStore) {
      if (this.reader?.store !== items) {
        this.reader?.close();
        this.reader = new Reader(items);
        this.reader.edits = null; // compared the first time
      }
      items._version.get();
      return items._rows;
    }
    this.reader?.close();
    this.reader = null;
    return arrayOf(items);
  }

  /** Whether `key` may name a row by where it is: an edit of one row can then
   *  rename every other. */
  byPlace() {
    return this.how.key.length !== 1;
  }

  /** How the rows are sorted now: `by` compares two items. */
  comparator() {
    return comparatorOf(this.how);
  }

  /** The key of `item`, as text the core can have it by. */
  keyOf(item, index, taken) {
    const { key: name } = this.how;
    // An index that `byPlace` does not see is none, not one that goes stale.
    const raw = this.reader && !this.byPlace() ? name(item) : name(item, index);
    let key = String(raw);
    if (taken(key)) {
      if (!this.repeated) {
        this.repeated = true;
        I.report(`ui.${this.view.spec.name}`, new I.ViewError(`two rows have the key ${q(key)}: a key names one row`));
      }
      let n = 2;
      while (taken(`${key} (${n})`)) n++;
      key = `${key} (${n})`;
    }
    return { raw, key };
  }

  entry(item, { raw, key }) {
    // `views`: its factories; `core`: those the core has.
    // `failed`: its record is not of `item`, which could not be shown.
    // `era`: how often it became the row of another record. `made`: how often its
    // record was made.
    return { m: this.m, era: 0, made: 0, item, raw, key, json: '', views: null, core: null, next: null, followed: null, failed: false };
  }

  /** Whether `raw` is another key than the one of `entry` which the core has by
   *  the same text, as 42 and '42': then it is another row, and a choice on its
   *  way was for the one before. */
  renamed(entry, raw) {
    if (Object.is(entry.raw, raw)) return false;
    entry.raw = raw;
    I.renumber(this.m);
    return true;
  }

  /** Make the record of `entry`. Whether it is another than the core has.
   *  `other`: the one it has is of another source's row. */
  make(entry, other) {
    entry.made++;
    const had = entry.json;
    if (other) entry.json = '';
    entry.followed?.dispose();
    entry.followed = null;
    this.stale.delete(entry);
    const { value, read } = probe(() => this.try(entry));
    let json = value;
    if (read) {
      dropUnsent(entry, entry.next, entry.views);
      // It reads signals: made again when they change.
      let first = true;
      entry.followed = this.scope.run(() => createScope());
      entry.followed.run(() =>
        createEffect(() => {
          const now = this.try(entry);
          if (first) json = now;
          else {
            entry.made++;
            const changed = this.took(entry, now);
            if (changed) this.dirty.add(entry);
            // What `cells` give for it may read the signal alone.
            if (changed || this.how.cells) {
              I.beforeFlush(this, () => {
                this.settle();
                this.how.cells?.rowsAre(this.isRow); // it may be disabled now, or enabled
              });
            }
          }
          first = false;
        }),
      );
    }
    this.took(entry, json);
    return entry.json !== had;
  }

  try(entry) {
    entry.next = null;
    entry.failed = false;
    try {
      return this.record(entry, this.how);
    } catch (e) {
      entry.failed = true;
      I.report(`error in a row of ui.${this.view.spec.name}`, e);
      dropUnsent(entry, entry.next, entry.views);
      // The last one that was made of this row, if there is one.
      entry.next = entry.json ? entry.views : null;
      return entry.json || this.blank(entry);
    }
  }

  blank(entry) {
    const shown = this.how.columns ? '["cells",{"List":[]}]' : '["title",{"Text":""}]';
    return `{"Record":[["key",{"Text":${q(entry.key)}}],${shown}]}`;
  }

  took(entry, json) {
    dropUnsent(entry, entry.views, entry.next);
    entry.views = entry.next;
    entry.next = null;
    if (entry.json === json) return false;
    entry.json = json;
    return true;
  }

  // What is sent: every row once, then edits.

  write(name, json) {
    this.left = null;
    const edits = name === 'rows' ? json : undefined;
    I.emitRaw(`{"SetCompositeProp":{"id":${this.m.id},"name":"${name}","value":{"List":[${json}]}}}`, this.m.id, edits);
  }

  edits(list) {
    if (list.length === 0) return;
    if (this.partial) I.sendWhole(this.m);
    else this.write('rows', list.join(','));
  }

  /** Every row, whatever the core has. */
  whole() {
    this.left = null;
    this.partial = false;
    const all = records(this.shown, 0, this.shown.length);
    // What was queued and is not sent now is no row's, and the core never
    // hears of it.
    const has = new Set();
    for (const { views } of this.shown) for (const { id } of views?.values() ?? []) has.add(id);
    retire(callbacksWhere((run) => run instanceof Factory && run.m === this.m).filter((id) => !has.has(id)));
    return all;
  }

  /** The rows whose own signals changed. */
  settle() {
    const { dirty } = this;
    if (dirty.size > 0) {
      this.dirty = new Set();
      this.edits(this.sets(dirty));
    }
    this.tellHost();
  }

  /** Edits that give the core the records of `changed`, by where they are. */
  sets(changed) {
    if (changed.size === 0) return [];
    const at = [];
    if (changed.size === 1) {
      const [entry] = changed;
      const i = this.shown.indexOf(entry);
      if (i >= 0) at.push(i);
    } else {
      for (let i = 0; i < this.shown.length; i++) if (changed.has(this.shown[i])) at.push(i);
    }
    const out = [];
    for (let i = 0; i < at.length; ) {
      let n = i + 1;
      while (n < at.length && at[n] === at[n - 1] + 1) n++;
      out.push(`{"Record":[["at",{"Int":${at[i]}}],["set",{"List":[${records(this.shown, at[i], at[n - 1] + 1)}]}]]}`);
      i = n;
    }
    return out;
  }

  /** `entry` is no row any more: nothing of it is left but its key. */
  release(entry) {
    entry.followed?.dispose();
    dropUnsent(entry, entry.views, null);
    this.dirty.delete(entry);
    this.stale.delete(entry);
    if (!isBound(this.how)) return;
    const batch = I.batchNow();
    if (this.gone.batch !== batch) this.gone = { batch, keys: new Set(), selects: this.selectedIn === batch };
    this.gone.keys.add(entry.key);
  }

  drop(entry) {
    this.release(entry);
    if (this.byKey.get(entry.key) === entry) this.byKey.delete(entry.key);
  }

  /**
   * Whether the core's selection `keys` is not the user's word, or came too
   * late. It names a row that the app took away before it heard of it: the core
   * drops that key with its row, and says what is left. That is not the user's
   * doing either, so what the app has selected is sent again. The core says
   * nothing where the batch that took the row away selects as well. Of rows that
   * an older batch took nothing is known: a report too many does less harm than
   * a choice of the user's that is lost.
   */
  late(keys) {
    const left = this.left;
    this.left = null;
    const gone = keys.filter((key) => !this.byKey.has(key));
    if (gone.length > 0) {
      if (!this.gone.selects && gone.every((key) => this.gone.keys.has(key))) {
        this.left = named(keys.filter((key) => this.byKey.has(key)));
        if (!this.waiting) this.startTimer();
        this.waiting = true;
      }
      return true;
    }
    if (left === null || left !== named(keys)) return false;
    const value = JSON.parse(this.selected ?? UNBOUND.selected);
    const own = value.List.map(({ Text }) => Text);
    if (named(own) === left) return true;
    // Of an app's selection that went as well, the core's is what is left.
    if (!own.some((key) => this.byKey.has(key))) return false;
    I.selectAgain(this.m, value);
    this.again = true;
    return true;
  }

  /** The core has had the timer that `late` asked for, and so all before it. */
  answered() {
    this.answers++;
    while (this.then[0]?.[0] <= this.answers) this.then.shift()[1]();
    this.how.cells?.host.answered(this.answers);
    this.waiting = this.asked;
    if (this.asked) return void ((this.asked = false), this.startTimer());
    this.left = null;
  }

  /** Have `answered` run once the core has had what is queued now, and say which
   *  answer that is. A timer that is not sent yet will do. Once the list is gone
   *  there is none. */
  ask() {
    if (this.closed) return this.answers;
    if (!this.waiting) this.startTimer();
    else if (!I.isApart(this.timer)) this.asked = true;
    this.waiting = true;
    const number = this.answers + (this.asked ? 2 : 1);
    for (let i = this.then.length; this.then[--i]?.[0] === Infinity;) this.then[i][0] = number;
    return number;
  }
  startTimer() {
    this.timer = { StartTimer: { id: NODE_TIMERS + this.m.id, ms: 1, repeat: false } };
    I.emitApart(this.timer);
  }

  /** The user did `event` in the list. A double click on a row that is gone is
   *  as late as its first click. */
  acted(event, payload) {
    if (event === 'Activated' ? payload.some((key) => this.byKey.has(key)) : ACTS.has(event)) this.left = null;
  }

  add(item, index) {
    const entry = this.entry(item, this.keyOf(item, index, (key) => this.byKey.has(key)));
    this.byKey.set(entry.key, entry);
    this.make(entry);
    return entry;
  }

  /** Make the store's own edits here and in the core. */
  replay(edits) {
    const out = [];
    for (const edit of edits) {
      if (edit.items) {
        for (let i = edit.at; i < edit.at + edit.remove; i++) this.drop(this.shown[i]);
        const added = edit.items.map((item, i) => this.add(item, edit.at + i));
        this.shown = replaced(this.shown, edit.at, edit.remove, added);
        out.push(splice(edit.at, edit.remove, added));
      } else if (own(edit, 'set')) {
        const entry = this.shown[edit.at];
        const { raw, key } = this.keyOf(edit.set, edit.at, (k) => k !== entry.key && this.byKey.has(k));
        if (key === entry.key) {
          entry.item = edit.set;
          const renamed = this.renamed(entry, raw);
          if (renamed) entry.era++;
          if (this.make(entry, renamed)) out.push(...this.sets(new Set([entry])));
        } else {
          this.drop(entry);
          this.shown[edit.at] = this.add(edit.set, edit.at);
          out.push(splice(edit.at, 1, [this.shown[edit.at]]));
        }
      } else {
        moved(this.shown, edit.from, edit.count, edit.to);
        out.push(move(edit.from, edit.count, edit.to));
      }
    }
    const changed = new Set();
    for (const entry of this.stale) if (this.make(entry)) changed.add(entry);
    out.push(...this.sets(changed));
    this.edits(out);
  }

  /** Show `items`, whatever they were before. */
  show(items, touched, { fresh, sort }) {
    const { shown: old, other } = this;
    const next = [];
    const byKey = new Map();
    const changed = new Set();
    const known = this.byKey.size > 0 ? this.byKey : null;
    const taken = (key) => byKey.has(key);
    const keyOf = (item, i) => {
      try {
        return this.keyOf(item, i, taken);
      } catch (e) {
        // The rows made for these items are none: the core never has them.
        for (const entry of next) if (known?.get(entry.key) !== entry) this.release(entry);
        throw e;
      }
    };
    for (let i = 0; i < items.length; i++) {
      const item = items[i];
      const name = keyOf(item, i);
      let entry = known?.get(name.key);
      const renamed = entry !== undefined && this.renamed(entry, name.raw);
      if (!entry) {
        entry = this.entry(item, name);
        this.make(entry);
      } else {
        // The same function shows another record then. Two plain arrays may be
        // of the same one, copied: there its views stay, and what is typed.
        const renewed = renamed || other === 'surely';
        if (renewed) entry.era++;
        if (fresh || this.stale.has(entry) || entry.item !== item || touched.has(item) || renewed || (other && entry.failed)) {
          entry.item = item;
          if (this.make(entry, other || renamed)) changed.add(entry);
        }
      }
      byKey.set(name.key, entry);
      next.push(entry);
    }
    if (!this.sent) {
      this.sent = true;
      this.shown = next;
      this.byKey = byKey;
      this.write('items', records(next, 0, next.length));
      return;
    }
    this.byKey = byKey;
    let out;
    if (old.length === 0 || next.length === 0) {
      // All of them come, or all go: there is nothing to compare.
      for (const entry of old) this.release(entry);
      out = old.length === next.length ? [] : [splice(0, old.length, next)];
    } else {
      const kept = new Set(next);
      for (const entry of old) if (!kept.has(entry)) this.release(entry);
      out = reorder(old, next, kept, sort);
    }
    this.shown = next;
    // A row is as it is now where it was inserted.
    this.edits([...out, ...this.sets(changed)]);
  }

  warn() {
    if (this.warned || this.view.spec.name !== 'List' || this.how.buildRows !== undefined) return;
    const n = this.shown.length;
    if (n <= schema.longList) return;
    this.warned = true;
    if (globalThis.process?.env?.NODE_ENV === 'production') return;
    const label = I.read(this.how.label);
    const name = label ? `the list "${label}"` : 'a list';
    const count = String(n).replace(/\B(?=(\d{3})+$)/g, ',');
    globalThis.console?.warn(
      `aluminium: ${name} builds all of its ${count} rows, which is slow.\n` +
        "Set `buildRows: 'visible'` to build only the rows on screen, or\n" +
        "`buildRows: 'all'` to keep this and silence the warning.",
    );
  }

  /** The app's own keys for the core's. */
  raws(keys) {
    return keys.map((key) => (this.byKey.has(key) ? this.byKey.get(key).raw : key));
  }

  /** Whether the rows with the core's `keys` are all there, and enabled. */
  mayActOn(keys) {
    return keys.every((key) => {
      const entry = this.byKey.get(key);
      return entry !== undefined && !entry.json.includes(DISABLED);
    });
  }

  close() {
    this.closed = true;
    for (const [, then] of this.then.splice(0)) then();
    this.reader?.close();
    this.reader = null;
    this.scope?.dispose();
    for (const entry of this.shown) dropUnsent(entry, entry.views, null);
    this.shown = [];
    this.byKey = new Map();
    this.dirty.clear();
    this.stale.clear();
  }
}

/** The records of `entries` from `from` to `to`, for a list. */
function records(entries, from, to) {
  const out = new Array(to - from);
  for (let i = from; i < to; i++) {
    const entry = entries[i];
    entry.core = entry.views;
    out[i - from] = entry.json;
  }
  return out.join(',');
}

const int = (name, n) => `["${name}",{"Int":${n}}]`;
const splice = (at, remove, added) =>
  `{"Record":[${int('at', at)},${int('remove', remove)},["insert",{"List":[${records(added, 0, added.length)}]}]]}`;
const move = (from, count, to) => `{"Record":[${int('from', from)},${int('count', count)},${int('to', to)}]}`;

/**
 * The edits that make the rows `old` the rows `next`, by identity: splices
 * where the ones kept are in their old order, one move where a block
 * moved, or else one `order`, which a sort (`sort`) always is.
 */
function reorder(old, next, kept, sort) {
  let start = 0;
  while (start < old.length && start < next.length && old[start] === next[start]) start++;
  let oldEnd = old.length;
  let end = next.length;
  while (oldEnd > start && end > start && old[oldEnd - 1] === next[end - 1]) {
    oldEnd--;
    end--;
  }
  if (start === oldEnd && start === end) return [];
  const was = new Map();
  for (let i = start; i < oldEnd; i++) was.set(old[i], i);
  let last = -1;
  let inOrder = true;
  let survivors = 0;
  for (let i = start; i < end; i++) {
    const at = was.get(next[i]);
    if (at === undefined) continue;
    survivors++;
    if (at < last) inOrder = false;
    last = at;
  }
  if (inOrder) {
    const out = splices(old, next, kept, was, start, oldEnd, end);
    if (out) return out;
  }
  const same = survivors === oldEnd - start && survivors === end - start;
  if (same && !sort) {
    // One block moved: the rest is as it was, `old` turned round.
    const by = was.get(next[start]) - start;
    const n = oldEnd - start;
    let turned = true;
    for (let i = 0; turned && i < n; i++) turned = next[start + i] === old[start + ((i + by) % n)];
    if (turned) return [move(start, by, oldEnd - by)];
  }
  const out = [];
  const added = [];
  for (let i = start; i < end; i++) {
    if (was.has(next[i])) continue;
    was.set(next[i], old.length + added.length);
    added.push(next[i]);
  }
  if (added.length > 0) out.push(splice(old.length, 0, added));
  const order = [];
  for (let i = 0; i < start; i++) order.push(i);
  for (let i = start; i < end; i++) order.push(was.get(next[i]));
  for (let i = oldEnd; i < old.length; i++) order.push(i);
  let gone = 0;
  for (let i = start; i < oldEnd; i++) {
    if (kept.has(old[i])) continue;
    order.push(i);
    gone++;
  }
  out.push(`{"Record":[["order",{"List":[${order.map((i) => `{"Int":${i}}`).join(',')}]}]]}`);
  if (gone > 0) out.push(splice(next.length, gone, []));
  return out;
}

/** One splice for each place that changed, if they are few. */
function splices(old, next, kept, was, start, oldEnd, end) {
  const out = [];
  let i = start;
  let j = start;
  while (i < oldEnd || j < end) {
    if (i < oldEnd && j < end && old[i] === next[j]) {
      i++;
      j++;
      continue;
    }
    if (out.length === MAX_SPLICES) return null;
    let remove = 0;
    while (i < oldEnd && !kept.has(old[i])) {
      i++;
      remove++;
    }
    const at = j;
    while (j < end && !was.has(next[j])) j++;
    out.push(splice(at, remove, next.slice(at, j)));
  }
  return out;
}

// ---------------------------------------------------------------------------
// The components.

const COLUMN = ['id', 'title', 'cell', 'width', 'align', 'sortBy', 'sortable', 'resizable'];

/** The core's records of `columns`. */
function columnRecords(columns, sorts) {
  const seen = new Set();
  return columns.map((column) => {
    for (const name of Object.keys(column)) {
      if (!COLUMN.includes(name)) throw new I.ViewError(`a column has no '${name}': expected ${COLUMN.join(', ')}`);
    }
    const { id, title, width, align, sortBy, sortable, resizable } = column;
    if (typeof id !== 'string' || id === '') throw new I.ViewError("a column needs an 'id'");
    if (seen.has(id)) throw new I.ViewError(`two columns have the id '${id}'`);
    seen.add(id);
    if (typeof column.cell !== 'function') throw new I.ViewError(`the column '${id}' needs a 'cell' function`);
    if (sortBy !== undefined && typeof sortBy !== 'function') throw new I.ViewError(`the column '${id}': sortBy compares two items`);
    const out = { key: id, title: String(title ?? '') };
    if (width === 'fit') out.fit = true;
    else if (typeof width === 'number') out.width = width;
    else if (width && typeof width === 'object') {
      for (const name of Object.keys(width)) {
        if (!['min', 'ideal', 'max'].includes(name)) throw new I.ViewError(`the column '${id}': a width is points, 'fit' or { min, ideal, max }`);
      }
      Object.assign(out, { minWidth: width.min, idealWidth: width.ideal, maxWidth: width.max });
    } else if (width !== undefined) throw new I.ViewError(`the column '${id}': a width is points, 'fit' or { min, ideal, max }`);
    if (align !== undefined) out.align = I.wireEnum('TextAlign', align, `alignment of the column '${id}'`);
    out.sortable = sortable ?? (sortBy !== undefined || sorts);
    if (resizable !== undefined) out.resizable = !!resizable;
    return out;
  });
}

/** What each adds to the props its kind has. */
const ADAPTED = {
  List: { needs: ['items', 'key', 'row'], takes: ['selection', 'multiSelection', 'selectionMode', 'onSelect', 'onActivate', 'buildRows'] },
  Table: {
    needs: ['items', 'key', 'columns'],
    takes: ['selection', 'multiSelection', 'selectionMode', 'onSelect', 'onActivate', 'buildRows', 'disabled', 'rowTestId', 'sort', 'onSort', 'layout', 'onColumnsChange'],
  },
};
const defaultOf = (kind, prop) =>
  schema.composites.find((c) => c.name === kind).props.find((p) => p.name === prop).default.toLowerCase();

/** The kind's own props these stand for. */
const HIDDEN = ['rows', 'selected', 'sortMode', 'accessoryKeys', 'accessory', 'scrollTo'];

/** The props that `name` takes beside its kind's own, and those of the kind's that it has not. */
export const adaptsOf = (name) =>
  Object.hasOwn(ADAPTED, name) ? { more: [...ADAPTED[name].needs, ...ADAPTED[name].takes].filter((prop) => prop !== 'key'), hides: HIDDEN } : { more: [], hides: [] };

function adapted(name, record) {
  const { needs, takes } = ADAPTED[name];
  const make = (props = {}, ...children) => {
    const rest = {};
    const rows = {};
    for (const [prop, value] of Object.entries(I.propsOf(name, props))) {
      if (value === undefined) continue;
      if (HIDDEN.includes(prop)) throw new I.ViewError(`ui.${name}() has no prop '${prop}'`);
      (needs.includes(prop) || takes.includes(prop) ? rows : rest)[prop] = value;
    }
    for (const prop of needs) if (rows[prop] === undefined) throw new I.ViewError(`ui.${name}() needs '${prop}'`);
    for (const prop of ['key', 'row', 'disabled', 'rowTestId', 'onSelect', 'onActivate', 'onSort', 'onColumnsChange']) {
      if (rows[prop] !== undefined && typeof rows[prop] !== 'function') throw new I.ViewError(`ui.${name} ${prop} must be a function`);
    }
    if (rows.selection !== undefined && rows.multiSelection !== undefined) {
      throw new I.ViewError(`ui.${name}(): give 'selection' or 'multiSelection', not both`);
    }
    for (const prop of ['selection', 'multiSelection', 'sort', 'layout']) {
      if (rows[prop] !== undefined && typeof rows[prop].set !== 'function') throw new I.ViewError(`ui.${name} ${prop} must be a signal`);
    }
    const mode = rows.multiSelection ? 'multiple' : rows.selection || rows.onSelect ? 'single' : defaultOf(name, 'selection');
    rest.selection = rows.selectionMode ?? mode;
    rows.multiple = rest.selection === 'multiple';
    // Said even when it is the default: the core's own warning is Rust's.
    rest.buildRows = rows.buildRows ?? defaultOf(name, 'buildRows');
    rows.label = rest.label;
    if (rows.columns) {
      if (!Array.isArray(rows.columns)) throw new I.ViewError('ui.Table columns must be an array');
      rest.columns = columnRecords(rows.columns, rows.onSort !== undefined);
      rest.sortMode = 'app';
    }
    const view = I.component(name)(rest, ...children);
    view.rows = { props: rows, record };
    view.adapter = adapter;
    return view;
  };
  Object.defineProperty(make, 'name', { value: name });
  make.handle = () => {
    const handle = I.handle(name);
    handle.scrollTo = (key, align = 'nearest') => {
      if (!['nearest', 'start', 'center', 'end'].includes(align)) {
        throw new TypeError(`scrollTo(): align is 'nearest', 'start', 'center' or 'end', not ${q(align)}`);
      }
      const to = align[0].toUpperCase() + align.slice(1);
      handle._write('scrollTo', { Record: [['key', { Text: String(key) }], ['align', { Text: to }]] });
    };
    return I.dev()?.remembers(handle) ?? handle;
  };
  return make;
}

/** What the core has for each bound prop until it is told something. */
const UNBOUND = { sort: 'null', layout: '{"List":[]}', selected: '{"List":[]}' };

/** Send the prop `name` whenever `json()` is not what the core has. */
function followBound(rows, name, json) {
  createEffect(() => {
    let value;
    try {
      value = json();
    } catch (e) {
      I.report(`error in ${name} of ui.${rows.view.spec.name}`, e);
      return;
    }
    const text = JSON.stringify(value);
    if (text === (rows[name] ?? UNBOUND[name])) return;
    rows[name] = text;
    const op = { SetCompositeProp: { id: rows.m.id, name, value: value ?? 'Null' } };
    if (name === 'selected') {
      rows.m.told.set(name, value);
      rows.left = null;
      rows.selectedIn = I.batchNow();
      if (rows.gone.batch === rows.selectedIn) rows.gone.selects = true;
      I.emitSelection(rows.m.id, op);
    } else I.emit(op);
  });
}

/** What the user does in a list, but for selecting and activating rows. */
const ACTS = new Set(['SortRequested', 'ColumnsChanged', 'RowMenuShown']);
/** Whether the app has the selection in a signal. */
const isBound = (props) => !!(props?.selection || props?.multiSelection);
/** The keys as one text, whatever their order. */
const named = (keys) => JSON.stringify([...keys].sort());
const keysValue = (keys) => ({ List: keys.map((k) => ({ Text: String(k) })) });
const direction = (d) => {
  if (d !== 'ascending' && d !== 'descending') throw new I.ViewError(`invalid sort direction ${q(d)}: expected 'ascending' or 'descending'`);
  return d === 'descending' ? 'Descending' : 'Ascending';
};
const sortValue = (s) => (s ? { Record: [['column', { Text: s.column }], ['direction', { Text: direction(s.direction) }]] } : null);
const layoutValue = (columns) => ({
  List: columns.map((c) => ({ Record: [['key', { Text: c.id }], ['width', { Number: c.width ?? 0 }]] })),
});

const adapter = {
  mask({ rows: { props } }) {
    const { SELECTION, ACTIVATED, ROWS } = schema.eventMask;
    const selects = props.selection || props.multiSelection || props.onSelect;
    return (selects ? SELECTION : 0) | (props.onActivate ? ACTIVATED : 0) | (props.columns ? ROWS : 0);
  },

  configure(m, view) {
    const { props } = view.rows;
    const rows = (m.rows ??= new Rows(m));
    if (props.columns) {
      // The app's signal, or one of the table's own, so a click sorts.
      props.sort ??= rows.own.sort ??= createSignal(null);
      followBound(rows, 'sort', () => sortValue(props.sort.get()));
      if (props.layout) followBound(rows, 'layout', () => layoutValue(props.layout.get()));
    }
    rows.follow(view);
    for (const [name, has] of [['layout', props.layout], ['selected', props.selection || props.multiSelection]]) {
      if (has || (rows[name] ?? UNBOUND[name]) === UNBOUND[name]) continue;
      rows[name] = undefined;
      if (name === 'selected') m.told.set(name, 'Null');
      I.emit({ SetCompositeProp: { id: m.id, name, value: 'Null' } });
    }
    if (props.multiSelection) followBound(rows, 'selected', () => keysValue(props.multiSelection.get()));
    else if (props.selection) {
      followBound(rows, 'selected', () => {
        const key = props.selection.get();
        return keysValue(key === null || key === undefined ? [] : [key]);
      });
    }
  },

  event(m, event, payload) {
    const { rows } = m;
    const { props } = m.view.rows;
    const tell = (name, value) => I.guard(`error in ${name} handler`, () => props[name]?.(value));
    switch (event) {
      case 'Selected': {
        const bound = isBound(props);
        if (bound ? rows.late(payload) : payload.some((key) => !rows.byKey.has(key))) return true;
        // Sent back if it may have crossed what was sent again.
        if (bound && !rows.again) rows.selected = JSON.stringify(keysValue(payload));
        if (bound) m.told.set('selected', keysValue(payload));
        rows.again = false;
        const keys = rows.raws(payload);
        const one = keys.length ? keys[0] : null;
        props.multiSelection?.set(keys);
        props.selection?.set(one);
        tell('onSelect', props.multiple ? keys : one);
        return true;
      }
      case 'Activated':
        tell('onActivate', rows.raws(payload));
        return true;
      case 'SortRequested': {
        const sort = { column: payload.column, direction: payload.direction.toLowerCase() };
        rows.sort = JSON.stringify(sortValue(sort));
        props.sort.set(sort);
        tell('onSort', sort);
        return true;
      }
      case 'ColumnsChanged': {
        const columns = payload.map(({ id, width }) => ({ id, width }));
        if (props.layout) rows.layout = JSON.stringify(layoutValue(columns));
        props.layout?.set(columns);
        tell('onColumnsChange', columns);
        return true;
      }
      case 'CellsWanted':
        for (const { cell, factory: id } of payload) buildCell(m, cell, id);
        return true;
      case 'CellsReleased':
        for (const cell of payload) endCell(m, cellName(cell));
        return true;
      default:
        return false;
    }
  },

  forget(m) {
    m.rows?.close();
    if (m.cells) for (const name of [...m.cells.keys()]) endCell(m, name);
  },
};

// ---------------------------------------------------------------------------
// Cells with a view.

const cellName = (cell) => `${cell.table}/${cell.row}/${cell.column}/${cell.mount}`;
let cells = 0;

/** How many cells have a view now. */
export const heldCells = () => cells;

function buildCell(m, cell, id) {
  const { build, entry, slot } = callbackOf(id) ?? {};
  if (!build) return; // its row went: the core has released the cell too
  // The cell's own, under its window: it lives until the core releases it,
  // whatever builds the list again.
  const scope = m.win.scope.run(() => createScope());
  let content = null;
  I.guard(`error in a cell of ui.${m.view.spec.name}`, () => {
    content = I.buildApart(scope, m.win, () => I.mountDetached(I.slotView(typeof build === 'function' ? build() : build.show(entry, id, slot)), m.win));
  });
  m.cells ??= new Map();
  const name = cellName(cell);
  const held = { scope, content, attached: false };
  m.cells.set(name, held);
  cells++;
  if (!content) return;
  // With all that is in it. The row may be gone in the core: that takes the
  // cell out as it is attached, and what came later would be put nowhere.
  const attach = () => {
    if (held.attached || m.cells.get(name) !== held) return;
    held.attached = true;
    I.emit({ AttachCell: { cell, content: content.id } });
  };
  if (typeof build === 'function') attach();
  else build.whenFilled(id, attach);
}

/** The core has released the cell, and removed what was in it if it had that. */
function endCell(m, name) {
  const held = m.cells?.get(name);
  if (!held) return;
  m.cells.delete(name);
  cells--;
  if (held.content) (held.attached ? I.forget : I.remove)(held.content);
  I.dispose(held.scope, 'a cell');
}

/**
 * A list of rows from data: `items` (an array, a {@link RowStore}, or a
 * signal or closure of one), each with a `key` and shown by `row`.
 */
export const List = adapted('List', listRecord);

/** A table of rows from data, under column headers. */
export const Table = adapted('Table', tableRecord);
