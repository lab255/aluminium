// Lists and tables of rows from data (docs/TYPESCRIPT.md, "Lists and
// tables").

import type { Dynamic, Handle, ReadonlySignal, Signal, SlotChild, View } from './index.js';
import type { MenuEntry } from './shell.js';
import type { IconName, ListBaseProps, TableBaseProps } from './ui.js';

/** What names a row among the others. */
export type RowKey = string | number;

/**
 * Rows that know what changed in them: an edit costs what it changed, not
 * what the store holds. Reading one in a closure or an effect follows it.
 */
export class RowStore<T> implements Iterable<T> {
  constructor(items?: Iterable<T>);
  readonly length: number;
  readonly isEmpty: boolean;
  get(index: number): T | undefined;
  /** The rows now, as an array of their own. */
  toArray(): T[];
  [Symbol.iterator](): IterableIterator<T>;
  push(...items: T[]): void;
  extend(items: Iterable<T>): void;
  insert(index: number, item: T): void;
  /** Remove the row at `index`, and return it. */
  remove(index: number): T;
  /** Replace `count` rows from `start` with `items`. */
  splice(start: number, count: number, items?: Iterable<T>): void;
  /** Replace the row at `index` with `f(row)`; what `f` changes in place counts too, when it returns nothing. */
  update(index: number, f: (item: T) => T | void): void;
  /** Move `count` rows from `from` to `to`, an index among the rest. */
  moveRow(from: number, count: number, to: number): void;
  /** Replace every row. */
  setAll(items: Iterable<T>): void;
}

/** Where rows come from. Replace an object to change its row: the same object is not read again. */
export type Items<T> = readonly T[] | RowStore<T> | ReadonlySignal<readonly T[] | RowStore<T>> | (() => readonly T[] | RowStore<T>);

/** Scrolls a list or table. */
export interface RowsHandle<K extends RowKey = RowKey> extends Handle {
  /** Show the row with this key. Default: `'nearest'`, which moves no further than it must. */
  scrollTo(key: K, align?: 'nearest' | 'start' | 'center' | 'end'): void;
}

/** What the rows of a list and a table both take. */
interface RowsProps<T, K extends RowKey> {
  items: Items<T>;
  /**
   * Names a row: what a selection holds and events report. No two rows have
   * the same. `index` is where the row is among `items` now: with it, a row
   * that moves is another row. A key of the item's own is better, and
   * changes to a store cost more without one.
   */
  key: (item: T, index: number) => K;
  /** A double click, or Return: the selected rows' keys (see `activation`). */
  onActivate?: (keys: K[]) => void;
  /** The menu of a row, or of the selection it is in: the handlers get the keys. */
  contextMenu?: readonly MenuEntry<K[]>[] | (() => readonly MenuEntry<K[]>[]);
  handle?: RowsHandle<K>;
}

/** At most one row can be selected. */
interface SelectsOne<K extends RowKey> {
  /** The selected row's key: the user can select one. */
  selection?: Signal<K | null>;
  multiSelection?: undefined;
  /** What the user can select, when no signal says it. */
  selectionMode?: 'none' | 'single';
  /** The user changed the selection: the row's key, or `null`; with `multiSelection` or `selectionMode: 'multiple'` the rows' keys. */
  onSelect?: (key: K | null) => void;
}

/** Several rows can be selected: by the signal, or by the mode. */
type SelectsSeveral<K extends RowKey> = {
  selection?: undefined;
  /** The user changed the selection: the rows' keys. */
  onSelect?: (keys: K[]) => void;
} & (
  | {
      /** The selected rows' keys: the user can select several. */
      multiSelection: Signal<K[]>;
      selectionMode?: 'none' | 'multiple';
    }
  | { multiSelection?: undefined; selectionMode: 'multiple' }
);

/** What a list shows of an item. */
export interface ListRow {
  title: string;
  subtitle?: string | null;
  icon?: IconName | null;
  /** Text at the trailing edge. */
  detail?: string | null;
  /** Builds a view at the trailing edge, when the row is on screen. */
  accessory?: (() => SlotChild) | null;
  disabled?: boolean;
  testId?: string;
  /** Where the row differs from the list's `titleLines`. */
  titleLines?: number;
  subtitleLines?: number;
}

/** Props of {@link List}. */
export type ListProps<T, K extends RowKey = RowKey> = ListOwnProps<T, K> & (SelectsOne<K> | SelectsSeveral<K>);

interface ListOwnProps<T, K extends RowKey>
  extends Omit<ListBaseProps, 'key' | 'buildRows'>,
    RowsProps<T, K> {
  /** What is shown of an item: a title, or more. Signals it reads are followed. */
  row: (item: T) => string | ListRow;
  /**
   * Which rows exist as widgets. `'visible'` builds only those on screen (and
   * a few beyond); choose it for a long list. Default: `'all'`, with a
   * warning past 500 rows unless you set it.
   */
  buildRows?: 'all' | 'visible';
}

/** What a cell shows beside its text. */
export interface CellLook {
  /** A second line, or text after the first. */
  detail?: string | null;
  icon?: IconName | null;
  lines?: number;
  detailLines?: number;
  truncation?: 'none' | 'middle' | 'end';
  /** In the secondary colour. */
  secondary?: boolean;
}

/** A cell: its text, a number (which trails, in tabular digits), or either with more. */
export type Cell =
  | string
  | number
  | null
  | undefined
  | (CellLook & { text?: string; number?: number | string; view?: (() => SlotChild) | null });

/** A column of a {@link Table}. */
export interface TableColumn<T> {
  /** Its name in `sort` and `layout`. */
  id: string;
  title?: string;
  /** What is shown of an item. Signals it reads are followed; `view` is built when the row is on screen. */
  cell: (item: T) => Cell;
  /** Points, `'fit'` for its widest text, or limits. Default: a share of the table. */
  width?: number | 'fit' | { min?: number; ideal?: number; max?: number };
  /** Default: numbers trail, and the rest leads. */
  align?: 'start' | 'center' | 'end';
  /** Compares two items, as `Array.prototype.sort` does: the table sorts by this column. */
  sortBy?: (a: T, b: T) => number;
  /** Whether a click on the header sorts. Default: with `sortBy`, or `onSort`. */
  sortable?: boolean;
  /** Default: `true`. */
  resizable?: boolean;
}

/** The column a table is sorted by. */
export interface TableSort {
  column: string;
  direction: 'ascending' | 'descending';
}

/** A column's place and width: as listed, leading first. */
export interface ColumnWidth {
  id: string;
  width?: number;
}

/** Props of {@link Table}. */
export type TableProps<T, K extends RowKey = RowKey> = TableOwnProps<T, K> & (SelectsOne<K> | SelectsSeveral<K>);

interface TableOwnProps<T, K extends RowKey>
  extends Omit<TableBaseProps, 'key' | 'buildRows'>,
    RowsProps<T, K> {
  columns: readonly TableColumn<T>[];
  /** Which rows exist as widgets: those on screen (and a few beyond), or all. Default: `'visible'`. */
  buildRows?: 'all' | 'visible';
  disabled?: (item: T) => boolean;
  rowTestId?: (item: T) => string | null | undefined;
  /** What it is sorted by. Without a signal the table keeps it itself. */
  sort?: Signal<TableSort | null>;
  /** The user chose a column's sort. Columns without a `sortBy` are the app's to sort. */
  onSort?: (sort: TableSort) => void;
  /** The columns' order and widths, to save. */
  layout?: Signal<ColumnWidth[]>;
  onColumnsChange?: (columns: ColumnWidth[]) => void;
}

/** Rows of a title and more, from data. */
export function List<T, K extends RowKey = RowKey>(props: ListOwnProps<T, K> & SelectsSeveral<K>): View;
export function List<T, K extends RowKey = RowKey>(props: ListOwnProps<T, K> & SelectsOne<K>): View;
export function List<T, K extends RowKey = RowKey>(props: ListProps<T, K>): View;
export namespace List {
  /** A handle to pass as `handle`. */
  function handle<K extends RowKey = RowKey>(): RowsHandle<K>;
}

/** Rows from data under column headers. */
export function Table<T, K extends RowKey = RowKey>(props: TableOwnProps<T, K> & SelectsSeveral<K>): View;
export function Table<T, K extends RowKey = RowKey>(props: TableOwnProps<T, K> & SelectsOne<K>): View;
export function Table<T, K extends RowKey = RowKey>(props: TableProps<T, K>): View;
export namespace Table {
  /** A handle to pass as `handle`. */
  function handle<K extends RowKey = RowKey>(): RowsHandle<K>;
}
