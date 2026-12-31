// @able.online/aluminium-react: React for Aluminium apps. docs/REACT.md is its guide.
import type { Key, ReactElement, ReactNode, ReactPortal } from 'react';
import type { AlertButton, DialogOptions, Handle, ReadonlySignal, RunOptions, Theme, WindowHandle } from '@able.online/aluminium';

export * from './ui.js';
export { List, Table } from './rows.js';
export type { ListProps, TableColumn, TableProps } from './rows.js';
export { Box, Image, Scroll, Shape, Spacer, TextArea } from './views.js';
export type { BoxProps, ImageProps, ScrollProps, ShapeProps, SpacerProps, TextAreaProps } from './views.js';
export type { Leaf, Parent, ReactProps, TextOf } from './types.js';
export {
  announce,
  batch,
  capabilities,
  cellStyle,
  cellWidth,
  computed,
  designKit,
  invokeCommand,
  openFileDialog,
  registerFont,
  RowStore,
  saveFileDialog,
  showAlert,
  showToast,
  signal,
} from '@able.online/aluminium';
export type {
  AlertButton, AlertOptions, CellCursor, CellFrame, CellGridHandle, CellInput, CellLine, CellSize, CellStyle, CellStyleOptions, ColumnWidth, CommandsOptions, Handle, ListRow, MenuEntry, ReadonlySignal, RowKey, RowsHandle, RunOptions, Signal, TableSort, Theme, ToastOptions,
  WindowHandle,
} from '@able.online/aluminium';

/** Options for {@link run}. */
export interface ReactRunOptions extends RunOptions {
  /**
   * When a state change outside a handler is rendered (a timer, a promise). `'sync'`: in the turn
   * it is made in, so the screen is as current as with signals. `'react'`:
   * when React's scheduler has time, as in react-dom. What a handler changes
   * is rendered before the next event either way, and `startTransition`
   * always gives way. It is the same for all windows. Default: `'sync'`.
   */
  updates?: 'sync' | 'react';
}

/** What a window shows, from {@link run}. */
export interface Root {
  /** Show `element` instead. It throws once the window is closed. */
  render(element: ReactNode): void;
}

/**
 * Declare a window that shows `element`. Call it at the top level of a module,
 * once for each window.
 *
 * ```tsx
 * run({ title: 'Hello' }, <App />);
 * ```
 */
export function run(options: ReactRunOptions, element: ReactNode): Root;

/** Run `f`, and render what it changes before this returns. */
export function flushSync(): void;
export function flushSync<T>(f: () => T): T;

/** The value of a signal or `computed`, now and as it changes. */
export function useSignal<T>(signal: ReadonlySignal<T>): T;

/** The window that the component is in. */
export function useWindow(): WindowHandle;

/** The size of the window's content. */
export function useWindowSize(): { width: number; height: number };

/** How wide the window is, by name. The component renders again only when that changes. */
export function useBreakpoint(): 'compact' | 'medium' | 'expanded';

/** Whether the window is shown light or dark. */
export function useAppearance(): 'light' | 'dark';

/** Give what is directly in it, and all that holds, a theme of its own. It adds no view. */
export function ThemeScope(props: { theme: Theme | ReadonlySignal<Theme>; children?: ReactNode }): ReactElement;

/**
 * Show `children` in another place: among the children of the component that
 * `place` is the handle of, or in one of its slots.
 */
export function createPortal(children: ReactNode, place: Handle | { in: Handle; slot: string }, key?: Key | null): ReactPortal;

/** Props of {@link Dialog}. `title`, `actions`, `dismissal` and `toolbar` are those it opens with. */
export interface DialogProps {
  title: string;
  /** The buttons below the content. Without any the content closes it. */
  actions?: readonly AlertButton[];
  dismissal?: DialogOptions['dismissal'];
  /** What the window's toolbar does meanwhile. With `'active'` its buttons and menus work. Default: `'blocked'`. */
  toolbar?: DialogOptions['toolbar'];
  /**
   * The user closed it, with the button `action`, or without one (`null`).
   * Take the `<Dialog>` away then. It is not called when the app did so.
   */
  onClose?: (action: number | null) => void;
  children?: ReactNode;
}

/** A dialog that is open for as long as this is shown. */
export function Dialog(props: DialogProps): ReactElement;
