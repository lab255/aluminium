// `ui.CellGrid`: the screen of a terminal (docs/TYPESCRIPT.md, "Cell
// grids").

import type { Handle, HexColor, View } from './index.js';
import type { MenuEntry } from './shell.js';
import type { CellGridBaseProps } from './ui.js';
import type { Key } from './wire.js';

/** How many cells the grid gives one grapheme (0, 1 or 2): a text such as `'❤️'`, or a character by its code point. */
export function cellWidth(character: string | number): 0 | 1 | 2;

export type AnsiColorName =
  | 'black'
  | 'red'
  | 'green'
  | 'yellow'
  | 'blue'
  | 'magenta'
  | 'cyan'
  | 'white'
  | 'brightBlack'
  | 'brightRed'
  | 'brightGreen'
  | 'brightYellow'
  | 'brightBlue'
  | 'brightMagenta'
  | 'brightCyan'
  | 'brightWhite';

/** The grid's own, one of the 16 by name, one of the 256 by number, or `'#rrggbb'`. */
export type CellColor = 'default' | AnsiColorName | number | HexColor;

/** How a cell's text looks. All are off, and the colours the grid's own, unless given. */
export interface CellStyleOptions {
  foreground?: CellColor;
  background?: CellColor;
  bold?: boolean;
  dim?: boolean;
  italic?: boolean;
  strikethrough?: boolean;
  inverse?: boolean;
  hidden?: boolean;
  underline?: boolean | 'none' | 'single' | 'double' | 'curly';
}

declare const cellStyleBrand: unique symbol;
/** A style made by {@link cellStyle}. */
export interface CellStyle {
  /** @internal Type-level brand; not a runtime property. */
  readonly [cellStyleBrand]: true;
}

/** A style ready to write with. Make one once and use it for many cells. */
export function cellStyle(style?: CellStyleOptions): CellStyle;

/** The cursor of a program. */
export interface CellCursor {
  row: number;
  column: number;
  /** Default: `'block'`. */
  shape?: 'block' | 'underline' | 'bar';
  /** Over a character two cells wide. */
  wide?: boolean;
  /** Default: `true`, where the grid's `cursorBlink` allows it. */
  blink?: boolean;
}

/** A line of the history. */
export interface CellLine {
  runs: readonly (readonly [text: string, style?: CellStyle | CellStyleOptions])[];
  /** Its text goes on in the next line. */
  wrapped?: boolean;
}

/** What `update()` writes: edits, carried out in order. */
export interface CellFrame {
  /** Write `text` from a cell on, in one row. */
  put(row: number, column: number, text: string, style?: CellStyle | CellStyleOptions): this;
  /** Empty the cells of `row` from `first` up to `end`. */
  clear(row: number, first: number, end: number): this;
  /** Move the rows from `top` up to `bottom` by `by`: up, if positive. What leaves the top of the screen goes to the history. */
  scroll(top: number, bottom: number, by: number): this;
  /** Whether the text of `row` goes on in the next: it is copied as one line. */
  wrapped(row: number, wrapped?: boolean): this;
  /** The program's screen has another size. */
  resize(columns: number, rows: number): this;
  /** Put the cursor somewhere; `null` hides it. */
  cursor(cursor: CellCursor | null): this;
  /** Empty the screen; the history stays. */
  clearAll(): this;
  clearHistory(): this;
  /** The history, oldest line first. */
  replaceHistory(lines: readonly CellLine[]): this;
  /** The program's title, said by screen readers with the grid's label. */
  title(title: string): this;
  /** What this frame writes is the user's own typing: it is not announced. */
  echo(): this;
}

/** Writes to a {@link CellGrid}: make one with `CellGrid.handle()`. */
export interface CellGridHandle extends Handle {
  /**
   * Write to the grid. What is written while the UI still draws the last
   * frame goes with the next one, in order. If `write` throws, nothing of
   * it is written. In a function that builds the content of a scope `write`
   * is called at the scope's turn, as for every {@link Handle}.
   */
  update(write: (frame: CellFrame) => void): void;
  /**
   * Have `write` called when the UI is ready for the next frame: once, the
   * last one asked for. For a program that prints faster than the screen
   * shows, and keeps its own screen. Asked for again while it is called, it
   * is called for the next frame, at the display's pace, also when it had
   * nothing to write.
   */
  requestFrame(write: (frame: CellFrame) => void): void;
}

/** A size in cells. */
export interface CellSize {
  columns: number;
  rows: number;
}

/** What the user did in a grid. `modifiers` are bits: shift 1, control 2, alt 4, meta 8. */
export type CellInput =
  | { type: 'text'; text: string }
  /** A key that is no text, or has a modifier; `key` as in `KeyEvent`. */
  | { type: 'key'; key: Key; modifiers: number }
  | { type: 'paste'; text: string }
  /** With `mouseReport` only. */
  | {
      type: 'pointer';
      action: 'press' | 'release' | 'move';
      /** The button; for a move the one held, if any. */
      button: 'primary' | 'secondary' | 'middle' | null;
      row: number;
      column: number;
      modifiers: number;
    }
  | { type: 'focus'; focused: boolean };

/** Props of {@link CellGrid}. */
export interface CellGridProps extends CellGridBaseProps {
  /** What the user typed, pasted or pointed at. Without it the grid only shows. */
  onInput?: (input: CellInput) => void;
  /** How many whole cells fit: at first, and when it changes. Not for a grid of `columns` by `rows`. */
  onResize?: (size: CellSize) => void;
  /**
   * The user chose Clear, and the grid is empty. Empty the program's own
   * screen too, and write a whole frame: what was written or asked for
   * before it, and is not drawn yet, is dropped (but for `resize` and
   * `title`, which are not of that screen).
   */
  onClear?: () => void;
  /**
   * Whether the grid takes text and keys. `'auto'`, the default: when it has
   * an `onInput`.
   */
  mode?: CellGridBaseProps['mode'];
  /** Replaces the standard menu (Copy, Paste, Select All, Clear); `false`: no menu. An empty list replaces nothing. */
  contextMenu?: false | readonly MenuEntry[] | (() => readonly MenuEntry[]);
  handle?: CellGridHandle;
}

/**
 * A grid of character cells with a history above it, written through its
 * handle. `capabilities.cellGrid` says whether the platform has one.
 */
export function CellGrid(props: CellGridProps): View;
export namespace CellGrid {
  /** A handle to pass as `handle`. */
  function handle(): CellGridHandle;
}
