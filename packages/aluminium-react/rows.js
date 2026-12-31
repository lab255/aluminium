// `List` and `Table`: rows from data, with React for the views in those on screen.
//
// A row is no component. The `@able.online/aluminium` package compares the items, and tells the
// core of what changed. Where a row on screen holds a view, that is a portal into
// a node of its own, rendered by `CellViews` beside the list. It renders when the
// rows have changed, not with the list's parent: until then there may be cells of
// items that the new functions do not know.
import { createElement, Fragment, memo, Suspense, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react';
import { createScope, effect, signal, untrack, __renderer as seam } from '@able.online/aluminium';
import { host, ThemeContext } from './host.js';
import { CellContainer, CELLS, Container, containerView, handled, portalInto, rowsToTry } from './renderer.js';

/** The cells with a view of one list or table that are on screen.
 *
 *  The core releases a cell when its row leaves the screen, but also when it makes
 *  the row anew: then it asks for the same cell again. It does not say which it is.
 *  So a cell is one of two things: held, with a view, or released, without. The
 *  components of a released one stay until the core has had all that it was sent by
 *  then (`goes` is the number of that answer). If it has not asked again, they go
 *  (`answered`). While React hides the list no answer counts: it is asked anew when
 *  the list is shown. A cell whose row is no longer in the data goes at once. */
class Cells {
  constructor(kind) {
    this.kind = kind;
    this.shown = new Map(); // by the id that the core asked with
    this.views = new Map(); // what gives the elements, by slot
    this.version = 0;
    this.listeners = new Set();
    this.count = 0;
    this.visible = false; // not before React has shown it, nor while that hides it
    this.ask = null; // for an answer once the core has had what is queued now: its number
    this.later = null; // to do something with the next that is asked for
    this.subscribe = (listener) => {
      this.listeners.add(listener);
      return () => this.listeners.delete(listener);
    };
    this.now = () => this.version;
  }
  /** The view in `slot` of the row `entry`, which came on screen. The core also asks when
   *  it gives the row another cell, as when all rows are sent again, and before it
   *  releases what the row had: that is made anew then, of the same components. */
  show(entry, id, slot) {
    let cell = this.shown.get(id);
    if (cell === undefined) {
      // `filled`: React has put in what it shows. `attach`: what waits for that.
      cell = { key: `${++this.count}`, entry, slot, made: -1, element: null, container: new CellContainer((then) => this.later(then), () => this.ask()), view: null, goes: 0, filled: false, attach: null };
      this.shown.set(id, cell);
      this.render(cell);
      this.changed();
    } else cell.container.close();
    const view = containerView(cell.container, () => {
      // The first: the row has another view by now. The core no longer asks for that
      // before it releases the one before (since #186), but it would be no fault.
      if (cell.view !== view || this.shown.get(id) !== cell) return;
      cell.view = null;
      if (this.visible) cell.goes = this.ask();
    });
    return (cell.view = view);
  }
  whenFilled(id, attach) {
    const cell = this.shown.get(id);
    if (cell.filled) attach();
    else cell.attach = attach;
  }
  /** React has rendered `cells`, and what they show is in their containers. */
  filled(cells) {
    for (const cell of cells) {
      cell.filled = true;
      cell.attach?.();
      cell.attach = null;
    }
  }
  /** React shows the list, or Suspense or Activity hides it. */
  see(visible) {
    this.visible = visible;
    if (!visible) return;
    // What was released goes with an answer that is still to come.
    for (const cell of this.shown.values()) if (cell.view === null) cell.goes = this.ask();
  }
  /** The answer `number` is there. */
  answered(number) {
    if (!this.visible) return;
    let changed = false;
    for (const [id, cell] of this.shown) if (cell.view === null && cell.goes <= number) changed = this.shown.delete(id);
    if (changed) this.changed();
  }
  render(cell) {
    cell.made = cell.entry.made;
    try {
      cell.element = this.views.get(cell.slot)?.(cell.entry.item);
    } catch (e) {
      // It gave one for this item a moment ago: what is there stays.
      seam.report(this.kind === 'List' ? 'error in the accessory of a <List>' : `error in the view of a <${this.kind}>'s column '${cell.slot}'`, e);
    }
  }
  /** The rows changed, or the functions did: with those every row is made again. */
  settled({ views }, isRow, ask, later) {
    this.views = views;
    this.ask = ask;
    this.later = later;
    let changed = false;
    for (const [id, cell] of this.shown) {
      const there = isRow(cell.entry, id);
      // Where the item could not be shown, the row is that of the last one still.
      if (there && (cell.entry.failed || cell.made === cell.entry.made)) continue;
      changed = true;
      if (there) this.render(cell);
      else {
        this.shown.delete(id);
        // The core takes what is in it out with it.
        cell.container.close();
      }
    }
    if (changed) this.changed();
  }
  changed() {
    this.version++;
    for (const listener of this.listeners) listener();
  }
}

const CellViews = memo(function CellViews({ cells }) {
  useSyncExternalStore(cells.subscribe, cells.now);
  // React ends this effect too when it hides the list, and runs it again after.
  useLayoutEffect(() => {
    cells.see(true);
    return () => cells.see(false);
  }, [cells]);
  return createElement(Portals, { cells, shown: [...cells.shown.values()] });
});
/** On its own: where a component renders children from a store, React 19.3 loses
 *  some that it hid while another one waited (not where they are its props). */
function Portals({ cells, shown }) {
  useLayoutEffect(() => cells.filled(shown));
  // A row that waits for its data has an empty cell: the others stay, and so does the list.
  return shown.map((cell) => portalInto(createElement(Suspense, null, cell.element), cell.container, cell.key));
}

const isSignal = (value) => typeof value?.get === 'function' && typeof value.set === 'function';
const defaultOf = (name) => `default${name[0].toUpperCase()}${name.slice(1)}`;

const SELECTIONS = ['selection', 'multiSelection'];
/** The selection `value` of the prop `kind`, as a list of keys. */
const keysOf = (kind, value) => (kind === 'multiSelection' ? [...(value ?? [])] : value === null || value === undefined ? [] : [value]);
const valueOf = (kind, keys) => (kind === 'multiSelection' ? keys : (keys[0] ?? null));
/** Whether they are the same rows: the core has a key as text. */
const sameKeys = (a, b) => a.length === b.length && a.every((key) => b.some((other) => String(other) === String(key)));

/** What is selected in a list or a table, whichever prop says so. In the `@able.online/aluminium` package
 *  that is a signal: the app's own, or one that is kept here.
 *
 *  That one never has a key whose row is not there, nor (in a table) one whose row
 *  is disabled. The core refuses such a key and says so each time it is written, so
 *  putting back what the app says would go on for ever. What the app wishes for is
 *  kept beside it, and handed on once its row is there and enabled (`settle`). When a
 *  row goes, or is disabled, the core takes its key out by itself, and the app hears
 *  of that once. */
class Selection {
  constructor() {
    this.now = undefined; // what `of` gave for the last commit, or null
    this.waits = []; // keys of a first value whose rows have not come yet
    this.had = []; // what was handed on or heard last
    this.isRow = () => false; // whether a key is that of a row that is there and enabled
  }
  /** What the package is given for `props`, or null: `source`, the signal; `own`,
   *  whether it is kept here; `says`, the keys that the app wants, or null where it
   *  leaves them to the user; `first`, those that are selected at first; `most`,
   *  how many can be, by the `mode`. React may render and not commit: nothing
   *  changes here until `commit`. */
  of(props, mode) {
    const before = this.now?.own ? this.now.kind : undefined; // taken away, it stays
    const kind = SELECTIONS.find((name) => props[name] !== undefined) ?? SELECTIONS.find((name) => props[defaultOf(name)] !== undefined) ?? before;
    if (kind === undefined) return null;
    const value = props[kind];
    if (isSignal(value)) return { kind, source: value, own: false, says: null };
    const says = value === undefined ? null : keysOf(kind, value);
    const first = says === null && this.now === undefined ? keysOf(kind, props[defaultOf(kind)]) : [];
    const source = this.now?.own && kind === this.now.kind ? this.now.source : signal(valueOf(kind, this.kept(kind)));
    return { kind, source, own: true, says, first, most: mode === 'none' ? 0 : mode === 'single' ? 1 : Infinity };
  }
  /** What stays selected when another prop says it. A first value that comes later
   *  counts for nothing. */
  kept(kind) {
    const now = this.now ? keysOf(this.now.kind, this.now.source.peek()) : [];
    return kind === 'multiSelection' ? now : now.slice(0, 1);
  }
  /** React shows a list with `selected`, which `of` gave; `isRow(key)` says which rows it has. */
  commit(selected, isRow = this.isRow) {
    this.isRow = isRow;
    if (selected !== this.now) {
      if (this.now === undefined && selected?.own) this.waits = selected.first;
      else if (selected?.says !== null || this.now?.says !== null) this.waits = [];
      this.now = selected;
    }
    this.settle();
  }
  /** Hand on what the app says, whatever the user did, of the rows that are there. */
  settle() {
    const { now, isRow } = this;
    if (!now?.own) return;
    const has = keysOf(now.kind, now.source.peek()).filter(isRow);
    let keys = now.says?.filter(isRow).slice(0, now.most);
    if (keys === undefined) {
      const come = this.waits.filter(isRow);
      this.waits = this.waits.filter((key) => !come.includes(key));
      keys = now.kind === 'multiSelection' ? [...has, ...come] : [...come, ...has].slice(0, 1);
    }
    // A key whose row has just gone may be in there still: the core is about to say so.
    if (!sameKeys(keys, has)) now.source.set(valueOf(now.kind, keys));
    this.had = keysOf(now.kind, now.source.peek());
  }
  /** The core said what is selected, and that is in the signal by now. */
  heard() {
    if (!this.now?.own) return;
    const has = keysOf(this.now.kind, this.now.source.peek());
    // Where only rows went, the user has chosen nothing.
    if (this.had.every(this.isRow) || !sameKeys(this.had.filter(this.isRow), has)) this.waits = [];
    this.had = has;
  }
  /** `onSelect` for the package: the app's of the last commit, which `latest` has. */
  handler(latest) {
    return (keys) => {
      this.heard();
      try {
        handled(() => latest.current.onSelect?.(keys));
      } finally {
        this.settle();
      }
    };
  }
}

const HostSidebar = host('Sidebar');
const isRead = (value) => typeof value === 'function' || isSignal(value);

/** Destinations, with one selected: records, as in the catalogue. That has the
 *  selection of this one too, but for a key whose row is not there: see `Selection`.
 *  The core keeps a destination that a filter hides, and says nothing of it. */
export function Sidebar(props) {
  const { items, footer, selected, defaultSelected, onSelect } = props;
  // They may be signals.
  const [, again] = useState(0);
  useLayoutEffect(() => {
    const read = [items, footer].filter(isRead);
    if (read.length === 0) return undefined;
    const scope = createScope();
    let first = true;
    scope.run(() =>
      effect(() => {
        for (const list of read) typeof list === 'function' ? list() : list.get();
        if (!first) untrack(() => again((n) => n + 1));
        first = false;
      }),
    );
    return () => scope.dispose();
  }, [items, footer]);
  const isRow = (key) => [items, footer].some((list) => [...(seam.now(list) ?? [])].some((item, i) => String(item.key ?? i) === String(key)));
  // A first value whose row was not there, until the user selects something.
  const [waits, wait] = useState(() => (selected === undefined && defaultSelected !== undefined && defaultSelected !== null && !isRow(defaultSelected) ? defaultSelected : null));
  if (waits !== null && selected !== undefined) wait(null);
  const given = { ...props };
  if (waits !== null && selected === undefined) {
    delete given.defaultSelected;
    if (isRow(waits)) given.selected = waits;
    if (onSelect === undefined || typeof onSelect === 'function') {
      given.onSelect = (key) => {
        wait(null);
        onSelect?.(key);
      };
    }
  } else if (selected !== undefined && selected !== null && !isRead(selected) && !isRow(selected)) given.selected = null;
  return createElement(HostSidebar, given);
}

/** How a table is sorted, or its layout: the prop `name`. The app may say it and the
 *  user may change it. In the `@able.online/aluminium` package that is a signal. There is one here,
 *  which has what the app says, or what the user did where the app gave a first value or
 *  none (`nothing`): one that comes later counts for nothing. */
class Choice {
  constructor(name, nothing) {
    this.name = name;
    this.nothing = nothing;
    this.first = true; // before the first commit
    this.source = null;
    this.own = false; // whether the signal is ours
  }
  /** What the package is given for `props`: `{ source, own }`. React may render and
   *  not commit: nothing changes here until `commit`. */
  of(props) {
    const value = props[this.name];
    if (isSignal(value)) return { source: value, own: false };
    if (this.own) return { source: this.source, own: true };
    return { source: signal(value ?? (this.first ? props[defaultOf(this.name)] : this.source.peek()) ?? this.nothing), own: true };
  }
  /** React shows `props`, for which `of` gave `now`. */
  commit(props, { source, own }) {
    this.first = false;
    this.source = source;
    this.own = own;
    this.write(props);
  }
  /** Show what the app says, whatever the user did. */
  write(props) {
    const value = props[this.name];
    if (value !== undefined && !isSignal(value)) this.source.set(value);
  }
}

/** By kind, what else than the rows selected the user may change, and the handler that hears of it. */
const CHOICES = { List: [], Table: [['sort', 'onSort', null], ['layout', 'onColumnsChange', []]] };
const HOSTS = { List: host('List'), Table: host('Table') };

/** What the `views` show for the items `first`, in the place of `CellViews`: dev mode
 *  looks whether they can be rendered. */
const tried = (first, views) =>
  portalInto(
    first.map((item, i) => [...views].map(([slot, view]) => createElement(Suspense, { key: `${i} ${slot}` }, view(item)))),
    new Container(),
  );

/** The list or table `kind`, with `views` in its rows by slot. `given`: its
 *  props as the package takes them, with those that React says another way still in. */
function useRows(kind, props, given, views) {
  const [cells] = useState(() => new Cells(kind));
  const [selection] = useState(() => new Selection());
  const [choices] = useState(() => CHOICES[kind].map(([name, on, nothing]) => [new Choice(name, nothing), on]));
  const latest = useRef(props);
  if (given.rowKey === undefined) throw new TypeError(`<${kind}> needs 'rowKey': what names a row, as (item) => item.id`);
  if (SELECTIONS.every((name) => given[name] !== undefined || given[defaultOf(name)] !== undefined)) {
    throw new TypeError(`<${kind}>: give a 'selection' or a 'multiSelection', not both`);
  }
  for (const on of ['onSelect', ...choices.map(([, on]) => on)]) {
    if (props[on] !== undefined && typeof props[on] !== 'function') throw new TypeError(`<${kind}> ${on} must be a function`);
  }
  const selected = selection.of(given, given.selectionMode);
  const now = choices.map(([choice]) => choice.of(given));
  useLayoutEffect(() => {
    latest.current = props;
    selection.commit(selected);
    choices.forEach(([choice], i) => choice.commit(props, now[i]));
  });
  for (const name of [...SELECTIONS, ...choices.map(([choice]) => choice.name)]) {
    delete given[name];
    delete given[defaultOf(name)];
  }
  if (selected !== null) given[selected.kind] = selected.source;
  if (props.onSelect !== undefined || selected !== null) given.onSelect = selection.handler(latest);
  choices.forEach(([choice, on], i) => {
    given[choice.name] = now[i].source;
    given[on] = (value) => {
      try {
        handled(() => latest.current[on]?.(value));
      } finally {
        choice.write(latest.current);
      }
    };
  });
  const { onActivate } = props;
  if (typeof onActivate === 'function') given.onActivate = (keys) => handled(() => latest.current.onActivate?.(keys));
  given[CELLS] = { views, host: cells, rowsAre: (isRow) => selection.commit(selected, isRow) };
  const first = rowsToTry(kind, given);
  const inRows = first === null ? createElement(CellViews, { cells }) : tried(first, views);
  return createElement(Fragment, null, createElement(HOSTS[kind], given), createElement(ThemeContext, { value: null }, inRows));
}

/** Rows of a title and more, from data. */
export function List(props) {
  const { accessory, ...given } = props;
  if (accessory !== undefined && accessory !== null && typeof accessory !== 'function') {
    throw new TypeError('<List> accessory must be a function of the item: (item) => <Button … />');
  }
  return useRows('List', props, given, new Map(accessory ? [[0, accessory]] : []));
}

const NO_TEXT = () => '';

/** Rows from data under column headers. */
export function Table(props) {
  const given = { ...props };
  const views = new Map();
  for (const name of ['sort', 'defaultSort']) {
    const value = props[name];
    if (value === undefined || value === null || (name === 'sort' && isSignal(value))) continue;
    if (typeof value.column !== 'string' || !['ascending', 'descending'].includes(value.direction)) {
      throw new TypeError(`<Table> ${name} must be null, or { column, direction: 'ascending' or 'descending' }`);
    }
  }
  for (const name of ['layout', 'defaultLayout']) {
    const value = props[name];
    if (value !== undefined && !Array.isArray(value) && !(name === 'layout' && isSignal(value))) throw new TypeError(`<Table> ${name} must be an array of { id, width }`);
  }
  if (Array.isArray(props.columns)) {
    given.columns = props.columns.map((column) => {
      const { view, ...rest } = column;
      if (view !== undefined && view !== null) {
        if (typeof view !== 'function') throw new TypeError(`<Table>: the 'view' of the column '${column.id}' must be a function of the item: (item) => <Button … />`);
        views.set(column.id, view);
        rest.cell ??= NO_TEXT;
      }
      // The package goes by its `onSort`, which is always there.
      rest.sortable ??= rest.sortBy !== undefined || props.onSort !== undefined;
      return rest;
    });
  }
  return useRows('Table', props, given, views);
}
