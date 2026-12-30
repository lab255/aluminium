// `List`: rows from data, with React for the views in those on screen.
//
// A row is no component. The `aluminium` package compares the items, and tells the
// core of what changed. Where a row on screen holds a view, that is a portal into
// a node of its own, rendered by `CellViews` beside the list. It renders when the
// rows have changed, not with the list's parent: until then there may be cells of
// items that the new functions do not know.
import { createElement, Fragment, memo, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react';
import { signal, __renderer as seam } from 'aluminium';
import { host, ThemeContext } from './host.js';
import { CELLS, Container, containerView, handled, portalInto } from './renderer.js';

/** The cells of one list that are on screen. */
class Cells {
  constructor() {
    this.shown = new Map(); // by the id that the core asked with
    this.accessory = undefined; // what gives the elements
    this.version = 0;
    this.listeners = new Set();
    this.count = 0;
    this.subscribe = (listener) => {
      this.listeners.add(listener);
      return () => this.listeners.delete(listener);
    };
    this.now = () => this.version;
  }
  /** The view for the row `entry`, which came on screen. The core also asks when
   *  the row's text changed, and before it releases what the row had: that is made
   *  anew then, of the same components. */
  show(entry, id) {
    let cell = this.shown.get(id);
    if (cell === undefined) {
      cell = { key: `${++this.count}`, entry, made: -1, element: null, container: new Container(), view: null };
      this.shown.set(id, cell);
      this.render(cell);
      this.changed();
    } else cell.container.close();
    const view = containerView(cell.container, () => {
      if (cell.view !== view || this.shown.get(id) !== cell) return;
      this.shown.delete(id);
      this.changed();
    });
    return (cell.view = view);
  }
  render(cell) {
    cell.made = cell.entry.made;
    try {
      cell.element = this.accessory(cell.entry.item);
    } catch (e) {
      // It gave one for this item a moment ago: what is there stays.
      seam.report('error in the accessory of a <List>', e);
    }
  }
  /** The rows changed, or the functions did: with those every row is made again. */
  settled({ accessory }, isRow) {
    this.accessory = accessory;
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
  return Array.from(cells.shown.values(), (cell) => portalInto(cell.element, cell.container, cell.key));
});

const isSignal = (value) => typeof value?.get === 'function' && typeof value.set === 'function';
const defaultOf = (name) => `default${name[0].toUpperCase()}${name.slice(1)}`;

/** The two-way props of a component of rows. In the `aluminium` package these are
 *  signals: there is one for each here, which has what the app says, or what the
 *  user did where the app only gave a first value. */
class TwoWay {
  constructor(names) {
    this.names = names;
    this.signals = new Map();
  }
  /** What the package is given for them, from `props`. */
  of(props) {
    const given = {};
    for (const name of this.names) {
      const value = props[name];
      const first = value === undefined ? props[defaultOf(name)] : value;
      if (isSignal(value)) given[name] = value;
      else if (this.signals.has(name)) given[name] = this.signals.get(name);
      else if (first !== undefined) this.signals.set(name, (given[name] = signal(first)));
    }
    return given;
  }
  /** Show what the app says, whatever the user did. */
  write(props) {
    for (const [name, own] of this.signals) if (props[name] !== undefined && !isSignal(props[name])) own.set(props[name]);
  }
}

const HostList = host('List');
const SELECTIONS = ['selection', 'multiSelection'];

/** Rows of a title and more, from data. */
export function List(props) {
  const [cells] = useState(() => new Cells());
  const [selections] = useState(() => new TwoWay(SELECTIONS));
  const latest = useRef(props);
  useLayoutEffect(() => {
    latest.current = props;
    selections.write(props);
  });
  const { accessory, onSelect, onActivate, ...given } = props;
  if (given.rowKey === undefined) throw new TypeError("<List> needs 'rowKey': what names a row, as (item) => item.id");
  if (accessory !== undefined && accessory !== null && typeof accessory !== 'function') {
    throw new TypeError('<List> accessory must be a function of the item: (item) => <Button … />');
  }
  if (SELECTIONS.every((name) => given[name] !== undefined || given[defaultOf(name)] !== undefined)) {
    throw new TypeError("<List>: give a 'selection' or a 'multiSelection', not both");
  }
  const own = selections.of(given);
  // One that it had before the other kind was given.
  const now = SELECTIONS.find((name) => given[name] !== undefined);
  if (now !== undefined) for (const name in own) if (name !== now) delete own[name];
  for (const name of SELECTIONS) {
    delete given[name];
    delete given[defaultOf(name)];
  }
  Object.assign(given, own);
  if (onSelect !== undefined || Object.keys(own).length > 0) {
    if (onSelect !== undefined && typeof onSelect !== 'function') throw new TypeError('<List> onSelect must be a function');
    given.onSelect = (keys) => {
      try {
        handled(() => latest.current.onSelect?.(keys));
      } finally {
        selections.write(latest.current);
      }
    };
  }
  if (onActivate !== undefined) given.onActivate = typeof onActivate === 'function' ? (keys) => handled(() => latest.current.onActivate?.(keys)) : onActivate;
  given[CELLS] = { accessory: accessory ?? undefined, host: cells };
  return createElement(Fragment, null, createElement(HostList, given), createElement(ThemeContext, { value: null }, createElement(CellViews, { cells })));
}
