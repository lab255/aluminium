// Lists and tables of rows from data for React (docs/REACT.md, "Lists" and "Tables").
import type { ReactElement, ReactNode, Ref } from 'react';
import type {
  Cell, ColumnWidth, ListRow as Row, MenuEntry, ReadonlySignal, RowKey, RowsHandle, RowStore, Signal, TableColumn as Column, TableSort, ui,
} from '@able.online/aluminium';
import type { ReactProps } from './types.js';

/** The user can select one row, or none. */
interface SelectsOne<K extends RowKey> {
  /** The selected row's key, or `null`: the list shows that, whatever the user does. A signal is written to. */
  selection?: K | null | Signal<K | null>;
  /** The row that is selected at first. After that it is the user's. */
  defaultSelection?: K | null;
  multiSelection?: undefined;
  defaultMultiSelection?: undefined;
  /** What the user can select, when no selection says it. */
  selectionMode?: 'none' | 'single';
  /** The user changed the selection: the row's key, or `null`. */
  onSelect?: (key: K | null) => void;
}

/** The user can select several rows. */
type SelectsSeveral<K extends RowKey> = {
  selection?: undefined;
  defaultSelection?: undefined;
  /** The user changed the selection: the rows' keys. */
  onSelect?: (keys: K[]) => void;
} & (
  | {
      /** The selected rows' keys: the list shows those, whatever the user does. A signal is written to. */
      multiSelection: readonly K[] | Signal<K[]>;
      defaultMultiSelection?: readonly K[];
      selectionMode?: 'none' | 'multiple';
    }
  | {
      multiSelection?: undefined;
      /** The rows that are selected at first. After that it is the user's. */
      defaultMultiSelection: readonly K[];
      selectionMode?: 'none' | 'multiple';
    }
  | { multiSelection?: undefined; defaultMultiSelection?: undefined; selectionMode: 'multiple' }
);

type Base<P> = Omit<
  ReactProps<P>,
  'ref' | 'buildRows' | 'items' | 'row' | 'selection' | 'multiSelection' | 'selectionMode' | 'onSelect' | 'onActivate' | 'contextMenu' | 'children'
>;

/** What the rows of a list and a table both take. */
interface RowsProps<T, K extends RowKey> {
  /** The data. Replace an object to change its row: the same object is not read again. */
  items: readonly T[] | RowStore<T> | ReadonlySignal<readonly T[] | RowStore<T>>;
  /**
   * Names a row: what a selection holds and events report. No two rows have
   * the same. `index` is where the row is among `items` now: with it, a row
   * that moves is another row.
   */
  rowKey: (item: T, index: number) => K;
  /** A double click, or Return: the selected rows' keys (see `activation`). */
  onActivate?: (keys: K[]) => void;
  /** The menu of a row, or of the selection it is in: the handlers get the keys. */
  contextMenu?: readonly MenuEntry<K[]>[];
  /** `scrollTo(key)`, and `focus()`. */
  ref?: Ref<RowsHandle<K>>;
  children?: never;
}

interface ListOwnProps<T, K extends RowKey> extends Base<ui.ListBaseProps>, RowsProps<T, K> {
  /** What is shown of an item: a title, or more. No component: no hooks, and no elements. Signals it reads are followed. */
  row: (item: T) => string | (Omit<Row, 'accessory'> & { accessory?: never });
  /**
   * What a row shows at its trailing edge: `(note) => <Star note={note} />`.
   * It is asked for each row, and rendered for those on screen, so what a
   * component in it keeps with `useState` is lost when its row scrolls away.
   * For a row without one give `null`.
   */
  accessory?: ((item: T) => ReactNode) | null;
  /**
   * Which rows exist as widgets. `'visible'` builds only those on screen (and
   * a few beyond); choose it for a long list. Default: `'all'`, with a
   * warning past 500 rows unless you set it.
   */
  buildRows?: 'all' | 'visible';
}

/** Props of {@link List}. */
export type ListProps<T, K extends RowKey = RowKey> = ListOwnProps<T, K> & (SelectsOne<K> | SelectsSeveral<K>);

/** Rows of a title and more, from data. */
export function List<T, K extends RowKey = RowKey>(props: ListOwnProps<T, K> & SelectsSeveral<K>): ReactElement;
export function List<T, K extends RowKey = RowKey>(props: ListOwnProps<T, K> & SelectsOne<K>): ReactElement;
export function List<T, K extends RowKey = RowKey>(props: ListProps<T, K>): ReactElement;

/** What a cell shows as data. */
type CellData = Exclude<Cell, object> | (Omit<Extract<Cell, object>, 'view'> & { view?: never });

/** A column of a {@link Table}. */
export type TableColumn<T> = Omit<Column<T>, 'cell'> &
  (
    | {
        /** What is shown of an item: text, a number, or either with more. No component: no hooks, and no elements. Signals it reads are followed. */
        cell: (item: T) => CellData;
        /**
         * Components in the cell, beside what `cell` gives: `(file) => <State file={file} />`.
         * It is asked for each row, and rendered for those on screen, so what a
         * component in it keeps with `useState` is lost when its row scrolls
         * away. For a cell without one give `null`.
         */
        view?: ((item: T) => ReactNode) | null;
      }
    | { cell?: undefined; view: (item: T) => ReactNode }
  );

interface TableOwnProps<T, K extends RowKey> extends Base<ui.TableBaseProps>, RowsProps<T, K> {
  columns: readonly TableColumn<T>[];
  /** Which rows exist as widgets: those on screen (and a few beyond), or all. Default: `'visible'`. */
  buildRows?: 'all' | 'visible';
  disabled?: (item: T) => boolean;
  rowTestId?: (item: T) => string | null | undefined;
  /** What it is sorted by, or `null`: the table shows that, whatever the user does. A signal is written to. */
  sort?: TableSort | null | Signal<TableSort | null>;
  /** What it is sorted by at first. After that it is the user's. */
  defaultSort?: TableSort | null;
  /** The user chose a column's sort. Columns without a `sortBy` are the app's to sort. */
  onSort?: (sort: TableSort) => void;
  /** The columns' order and widths: the table shows those, whatever the user does. A signal is written to. */
  layout?: readonly ColumnWidth[] | Signal<ColumnWidth[]>;
  /** The columns' order and widths at first, as saved. After that they are the user's. */
  defaultLayout?: readonly ColumnWidth[];
  /** The user moved a column or changed its width: all columns, to save. */
  onColumnsChange?: (columns: ColumnWidth[]) => void;
}

/** Props of {@link Table}. */
export type TableProps<T, K extends RowKey = RowKey> = TableOwnProps<T, K> & (SelectsOne<K> | SelectsSeveral<K>);

/** Rows from data under column headers. */
export function Table<T, K extends RowKey = RowKey>(props: TableOwnProps<T, K> & SelectsSeveral<K>): ReactElement;
export function Table<T, K extends RowKey = RowKey>(props: TableOwnProps<T, K> & SelectsOne<K>): ReactElement;
export function Table<T, K extends RowKey = RowKey>(props: TableProps<T, K>): ReactElement;
