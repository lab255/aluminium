// `List` and `Table`: rows from data, with React for the views in those on screen.
//
// A row is no component. The `aluminium` package compares the items, and tells the
// core of what changed. Where a row on screen holds a view, that is a portal into
// a node of its own, rendered by `CellViews` beside the list. It renders when the
// rows have changed, not with the list's parent: until then there may be cells of
// items that the new functions do not know.
import { createElement, Fragment, memo, Suspense, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react';
import { signal, __renderer as seam } from 'aluminium';
import { host, ThemeContext } from './host.js';
import { CELLS, Container, containerView, handled, portalInto } from './renderer.js';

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
    this.subscribe = (listener) => {
      this.listeners.add(listener);
      return () => this.listeners.delete(listener);
    };
    this.now = () => this.version;
  }
  /** The view in `slot` of the row `entry`, which came on screen. The core also asks when
   *  the row's text changed, and before it releases what the row had: that is made
   *  anew then, of the same components. */
  show(entry, id, slot) {
    let cell = this.shown.get(id);
    if (cell === undefined) {
      // `filled`: React has put in what it shows. `attach`: what waits for that.
      cell = { key: `${++this.count}`, entry, slot, made: -1, element: null, container: new Container(), view: null, goes: 0, filled: false, attach: null };
      this.shown.set(id, cell);
      this.render(cell);
      this.changed();
    } else cell.container.close();
    const view = containerView(cell.container, () => {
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
  settled({ views }, isRow, ask) {
    this.views = views;
    this.ask = ask;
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

/** What the app may say and the user may change: which rows are selected, one or
 *  several, or how a table is sorted. `names` are the props that say it, each in its
 *  way. In the `aluminium` package that is a signal. There is one here, which has
 *  what the app says, or what the user did where the app only gave a first value. */
class Choice {
  constructor(names) {
    this.names = names;
    this.kind = undefined; // the prop of the last commit, or null
    this.source = null; // the signal of that
    this.own = false; // whether it is ours
  }
  /** What the package is given for `props`: `{ kind, source, own }`, or null. React
   *  may render and not commit: nothing changes here until `commit`. */
  of(props) {
    const before = this.own ? this.kind : undefined; // taken away, it stays
    const kind = this.names.find((name) => props[name] !== undefined) ?? this.names.find((name) => props[defaultOf(name)] !== undefined) ?? before;
    if (kind === undefined) return null;
    const value = props[kind];
    if (isSignal(value)) return { kind, source: value, own: false };
    if (this.own && kind === this.kind) return { kind, source: this.source, own: true };
    return { kind, source: signal(value ?? (this.kind === undefined ? props[defaultOf(kind)] : this.kept(kind))), own: true };
  }
  /** A first value that comes later counts for nothing: what is selected stays. */
  kept(kind) {
    const now = this.source?.peek() ?? null;
    if (kind === this.kind) return now;
    if (kind === 'multiSelection') return now === null ? [] : [now];
    return now?.[0] ?? null;
  }
  /** React shows `props`, for which `of` gave `now`. */
  commit(props, now) {
    this.kind = now?.kind ?? null;
    this.source = now?.source ?? null;
    this.own = now?.own ?? false;
    this.write(props);
  }
  /** Show what the app says, whatever the user did. */
  write(props) {
    const value = props[this.kind];
    if (value !== undefined && !isSignal(value)) this.source.set(value);
  }
}

/** By kind, what the user may change and the handler that hears of it. */
const CHOICES = {
  List: [[['selection', 'multiSelection'], 'onSelect']],
  Table: [[['selection', 'multiSelection'], 'onSelect'], [['sort'], 'onSort'], [['layout'], 'onColumnsChange']],
};
const HOSTS = { List: host('List'), Table: host('Table') };

/** The list or table `kind`, with `views` in its rows by slot. `given`: its
 *  props as the package takes them, with those that React says another way still in. */
function useRows(kind, props, given, views) {
  const [cells] = useState(() => new Cells(kind));
  const [choices] = useState(() => CHOICES[kind].map(([names, on]) => [new Choice(names), on]));
  const latest = useRef(props);
  if (given.rowKey === undefined) throw new TypeError(`<${kind}> needs 'rowKey': what names a row, as (item) => item.id`);
  if (choices[0][0].names.every((name) => given[name] !== undefined || given[defaultOf(name)] !== undefined)) {
    throw new TypeError(`<${kind}>: give a 'selection' or a 'multiSelection', not both`);
  }
  const now = choices.map(([choice]) => choice.of(given));
  useLayoutEffect(() => {
    latest.current = props;
    choices.forEach(([choice], i) => choice.commit(props, now[i]));
  });
  choices.forEach(([choice, on], i) => {
    for (const name of choice.names) {
      delete given[name];
      delete given[defaultOf(name)];
    }
    if (now[i] !== null) given[now[i].kind] = now[i].source;
    const handler = props[on];
    if (handler !== undefined && typeof handler !== 'function') throw new TypeError(`<${kind}> ${on} must be a function`);
    if (handler === undefined && now[i] === null) return;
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
  given[CELLS] = { views, host: cells };
  return createElement(Fragment, null, createElement(HOSTS[kind], given), createElement(ThemeContext, { value: null }, createElement(CellViews, { cells })));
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
  // One that nobody gave is the table's own, so that it stays when the app gives a first one.
  if (given.defaultSort === undefined) given.defaultSort = null;
  if (given.defaultLayout === undefined) given.defaultLayout = [];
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
