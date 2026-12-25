// Type definitions for `aluminium/terminal.js`: a small terminal emulator
// for apps that show a program's output in a cell grid and have no emulator
// of their own.

import type { CellEdit, CellInput } from './wire.js';

/** How many cells the grid gives a character: 0, 1 or 2 (the core's table). */
export function charWidth(code: number): 0 | 1 | 2;

/**
 * The screen and history that a program's output makes.
 *
 * Output is untrusted. It changes the screen, the title and how input is
 * encoded, and nothing else. No sequence reads or writes the clipboard,
 * opens anything or is answered, so a program that waits for the terminal
 * to answer a query gets no answer. Everything kept has a limit.
 */
export class Emulator {
  /** A screen of `columns` by `rows` (2,000 at most) and `history` lines, 10,000 by default. */
  constructor(columns: number, rows: number, history?: number);

  /** The title the program set, without controls, or `''`. */
  readonly title: string;
  /** The program wants the mouse: 0 for no, or the xterm mode that says which reports. */
  readonly mouse: 0 | 9 | 1000 | 1002 | 1003;
  /**
   * The grid's history lacks lines: more scrolled past than one frame
   * shows, or the size changed. Call `catchUp` when output has been quiet
   * for a moment.
   */
  readonly behind: boolean;

  /** Take output. Bytes need a streaming `TextDecoder` first. */
  write(text: string): void;
  /**
   * The edits that make the grid show the screen as it is now, for one
   * `UpdateCells`. Call it once a frame, however much was written. Up to
   * `lines` rows (200 by default) scroll through the grid; past that it
   * goes straight to the latest screen, and is `behind`.
   */
  paint(lines?: number): CellEdit[];
  /** Have the next `paint` replace the grid's whole history. */
  catchUp(): void;
  /** Have the next `paint` send everything: another grid shows this now. */
  repaint(): void;
  /** The grid has a new size (`CellsResized`), and moved its rows as the core does. */
  resize(columns: number, rows: number): void;
  /** Drop the history, and all of the screen but the line with the cursor. */
  clear(): void;

  /** What the program reads for what the user did, or `''` for nothing. */
  encode(input: CellInput): string;
  /**
   * The same for pasted text: without control characters but tabs and
   * Return, so it cannot press keys or end the bracket it is pasted in.
   */
  paste(text: string): string;
}
