// A small terminal emulator: what a program prints, turned into the edits a
// cell grid takes (`CellEdit` in wire.d.ts), and what the user does in the
// grid (`CellInput`), turned into what a program reads. The grid itself
// interprets nothing (docs/design/WAVE6.md §6.1): this module is for apps
// that have no emulator of their own, and nothing in the package needs it.
// It knows about no views, hosts or signals.
//
// It covers what shells, editors and full-screen programs use of xterm:
// cursor movement, erasing, inserting and deleting, scrolling regions, the
// alternate screen, colours and text styles, the line-drawing characters,
// application cursor keys, bracketed paste, focus and mouse reports.
//
// **Output is untrusted.** Whatever a program prints, this file only ever
// changes its own screen, its title and the modes that say how the user's
// own input is encoded. No sequence is answered (a query gets nothing), so
// output can never type into the program. The clipboard (OSC 52), links
// (OSC 8), notifications, window operations and every string sequence but
// the title are read past and dropped. Everything kept has a limit: the
// screen, the history, a sequence's parameters, the title, and the marks on
// one character.

import { schema } from './schema.js';

// ---------------------------------------------------------------------------
// Cells. A row is a Uint32Array with three numbers a cell:
//   0  the character (bits 0-20) and the flags below; 0 is a blank
//   1  the text colour and most attributes
//   2  the background colour and the underline
// A colour is a tag (none, palette index, RGB) and 24 bits.

const CELL = 3;
const CODE = 0x1fffff;
const WIDE = 1 << 24; // takes this cell and the next
const TRAIL = 1 << 25; // the second half of a wide character
const MARKED = 1 << 26; // has combining marks, in the row's `marks`

const INDEXED = 1 << 24;
const RGB = 2 << 24;
const COLOR = 0x3ffffff;

const BOLD = 1 << 26;
const DIM = 1 << 27;
const ITALIC = 1 << 28;
const INVERSE = 1 << 29;
const HIDDEN = 1 << 30;
const STRIKE = 0x80000000;
const UNDERLINE_SHIFT = 26;
const UNDERLINES = ['None', 'Single', 'Double', 'Curly', 'Dotted', 'Dashed'];

/** The largest screen, whatever the grid says. */
const MAX_SIDE = 2000;
/** The most code units of combining marks one character keeps. */
const MAX_MARKS = 8;
/** The most parameters of one control sequence. */
const MAX_PARAMS = 32;
/** The longest title. */
const MAX_TITLE = 256;

const clamp = (n, low, high) => (n < low ? low : n > high ? high : n);

// ---------------------------------------------------------------------------
// Character widths, by the core's own table.

/** Widths of the characters below 0x10000, 1 unless set. */
let narrow = null;
/** `[first, last, width]` above that, in order. */
const astral = [];

function loadWidths() {
  narrow = new Uint8Array(0x10000).fill(1);
  for (const [text, width] of [[schema.cellWidths.zero, 0], [schema.cellWidths.wide, 2]]) {
    for (const range of text.split(',')) {
      const [first, last] = range.split('-').map(Number);
      if (first < 0x10000) narrow.fill(width, first, last + 1);
      if (last >= 0x10000) astral.push([first, last, width]);
    }
  }
  astral.sort((a, b) => a[0] - b[0]);
}

/** How many cells the grid gives a character: 0, 1 or 2. */
export function charWidth(code) {
  if (!narrow) loadWidths();
  if (code < 0x10000) return narrow[code];
  let low = 0;
  let high = astral.length;
  while (low < high) {
    const mid = (low + high) >> 1;
    if (astral[mid][1] < code) low = mid + 1;
    else high = mid;
  }
  return low < astral.length && astral[low][0] <= code ? astral[low][2] : 1;
}

/**
 * Zero-width characters that are dropped rather than kept on the character
 * before them. Joiners and variation selectors would change how many cells
 * the grid gives the character, which the program counted without them; the
 * others are invisible or reorder text.
 */
const dropped = (code) =>
  code === 0xad ||
  code === 0x61c ||
  code === 0x180e ||
  (code >= 0x200b && code <= 0x200f) ||
  (code >= 0x2028 && code <= 0x202e) ||
  (code >= 0x2060 && code <= 0x206f) ||
  (code >= 0xfe00 && code <= 0xfe0f) ||
  code === 0xfeff ||
  code >= 0xe0000;

/**
 * Characters the grid never joins with their neighbours, so a run of them
 * can be written at once. Any other is written on its own, in its own
 * column: the grid gives an emoji and its skin tone two cells together,
 * where a program counted four.
 */
const plain = (code) =>
  code < 0x300 || (code >= 0x370 && code < 0x530) || (code >= 0x2010 && code < 0xa000) || (code >= 0xac00 && code < 0xd7a4);

/** The line-drawing set (`ESC ( 0`), from `_` to `~`. */
const LINES = ' ◆▒␉␌␍␊°±␤␋┘┐┌└┼⎺⎻─⎼⎽├┤┴┬│≤≥π≠£·';

// ---------------------------------------------------------------------------
// Rows.

class Row {
  constructor(columns) {
    this.cells = new Uint32Array(columns * CELL);
    /** Combining marks by column, for cells with `MARKED`. */
    this.marks = null;
    /** The text goes on in the next row. */
    this.wrapped = false;
    /** `wrapped` as the grid has it. */
    this.sentWrapped = false;
    /** The columns changed since they were painted (none when empty). */
    this.low = Infinity;
    this.high = 0;
  }

  get columns() {
    return this.cells.length / CELL;
  }

  touch(low, high) {
    if (low < this.low) this.low = low;
    if (high > this.high) this.high = high;
  }

  /** Blank it all, in the background `bg`, for use as another line. */
  reset(bg) {
    this.cells.fill(0);
    if (bg) for (let i = 2; i < this.cells.length; i += CELL) this.cells[i] = bg;
    this.marks = null;
    this.wrapped = false;
    this.low = 0;
    this.high = this.columns;
  }

  widen(columns) {
    if (columns <= this.columns) return;
    const cells = new Uint32Array(columns * CELL);
    cells.set(this.cells);
    this.cells = cells;
  }

  /** Blank the columns `low..high`, and the other half of a character cut. */
  erase(low, high, bg) {
    this.split(low);
    this.split(high);
    const { cells } = this;
    cells.fill(0, low * CELL, high * CELL);
    if (bg) for (let x = low; x < high; x++) cells[x * CELL + 2] = bg;
    this.touch(low, high);
  }

  /** Blank a wide character whose halves are on either side of `x`. */
  split(x) {
    const { cells } = this;
    if (x <= 0 || x >= this.columns || !(cells[x * CELL] & TRAIL)) return;
    cells[x * CELL] = 0;
    cells[(x - 1) * CELL] = 0;
    this.touch(x - 1, x + 1);
  }

  /** Move the cells from `x` on by `by` (left if negative), up to `end`. */
  shift(x, by, end, bg) {
    this.split(x);
    const { cells } = this;
    if (by > 0) {
      this.split(end - by);
      cells.copyWithin((x + by) * CELL, x * CELL, (end - by) * CELL);
    } else {
      this.split(x - by);
      cells.copyWithin(x * CELL, (x - by) * CELL, end * CELL);
    }
    if (this.marks) {
      const moved = new Map();
      for (const [at, marks] of this.marks) {
        if (at < x) moved.set(at, marks);
        else if (at + by >= x && at + by < end) moved.set(at + by, marks);
      }
      this.marks = moved;
    }
    this.touch(x, end);
    if (by > 0) this.erase(x, x + by, bg);
    else this.erase(end + by, end, bg);
  }

  /**
   * The columns `low..high` as runs to write: `each(first, end, text, a, b)`,
   * with an empty text for blanks in the default style.
   */
  runs(low, high, each) {
    const { cells } = this;
    let x = low;
    while (x < high) {
      const a = cells[x * CELL + 1];
      const b = cells[x * CELL + 2];
      const start = x;
      let n = 0;
      // After the last character that is not a blank.
      let used = 0;
      let end = x;
      let alone = 0;
      for (; x < high && cells[x * CELL + 1] === a && cells[x * CELL + 2] === b; x++) {
        const code = cells[x * CELL];
        if (code & TRAIL) continue;
        const char = code & CODE;
        if (code & MARKED || !plain(char)) {
          // By itself: end the run before it, or be the run.
          if (x === start) alone = code & WIDE ? 2 : 1;
          break;
        }
        if (char <= 0x20) {
          units[n++] = 0x20;
          continue;
        }
        units[n++] = char;
        used = n;
        end = code & WIDE ? x + 2 : x + 1;
      }
      if (alone) {
        const marks = cells[x * CELL] & MARKED ? this.marks.get(x) : '';
        each(x, x + alone, String.fromCodePoint(cells[x * CELL] & CODE) + marks, a, b);
        x += alone;
      } else if (a === 0 && b === 0) {
        if (used > 0) each(start, end, string(used), a, b);
        if (end < x) each(end, x, '', a, b);
      } else {
        each(start, x, string(n), a, b);
      }
    }
  }
}

/** Where `runs` gathers text: plain characters are one code unit each. */
const units = new Uint16Array(MAX_SIDE);
const string = (n) => String.fromCharCode.apply(null, units.subarray(0, n));

// ---------------------------------------------------------------------------
// Styles and colours on the wire.

const ANSI = [
  'Black', 'Red', 'Green', 'Yellow', 'Blue', 'Magenta', 'Cyan', 'White',
  'BrightBlack', 'BrightRed', 'BrightGreen', 'BrightYellow', 'BrightBlue', 'BrightMagenta', 'BrightCyan', 'BrightWhite',
];

function wireCellColor(bits) {
  const value = bits & 0xffffff;
  if (bits & INDEXED) return value < 16 ? { Ansi: ANSI[value] } : { Indexed: value };
  if (bits & RGB) return { Rgba: { r: value >> 16, g: (value >> 8) & 255, b: value & 255, a: 255 } };
  return 'Default';
}

const wireStyle = (a, b) => ({
  foreground: wireCellColor(a & COLOR),
  background: wireCellColor(b & COLOR),
  bold: (a & BOLD) !== 0,
  dim: (a & DIM) !== 0,
  italic: (a & ITALIC) !== 0,
  underline: UNDERLINES[b >>> UNDERLINE_SHIFT],
  strikethrough: (a & STRIKE) !== 0,
  inverse: (a & INVERSE) !== 0,
  hidden: (a & HIDDEN) !== 0,
});

/** The style of plain text. */
export const PLAIN = Object.freeze(wireStyle(0, 0));

// ---------------------------------------------------------------------------
// The emulator.

const GROUND = 0;
const ESCAPE = 1;
const ESCAPE_MORE = 2; // after an intermediate byte: one more ends it
const CSI = 3;
const OSC = 4;
const STRING = 5; // DCS, SOS, PM, APC: read past
const STRING_ESCAPE = 6; // ESC inside an OSC or a string

/** What a row the grid shows holds: nothing, or something not known. */
const BLANK = Symbol('blank');
const UNKNOWN = Symbol('unknown');

/** The bits of the wire's `Modifiers`. */
const SHIFT = 1;
const CONTROL = 2;
const ALT = 4;
const META = 8;

export class Emulator {
  constructor(columns, rows, history = 10000) {
    columns = clamp(columns, 1, MAX_SIDE);
    rows = clamp(rows, 1, MAX_SIDE);
    this.columns = columns;
    this.height = rows;
    /** The most lines the history keeps. */
    this.limit = history;
    /** The history, oldest first, from `from` on: `{ runs, wrapped }`. */
    this.history = [];
    this.from = 0;
    /** Rows that left the screen and are not in the history yet. */
    this.left = [];
    this.leftFrom = 0;
    /** Rows to use again. */
    this.spare = [];
    this.title = '';
    this.styles = new Map();

    // What the grid shows, by row.
    this.shown = new Array(rows).fill(UNKNOWN);
    this.sentCursor = '';
    this.sentTitle = '';
    /** The next frame replaces the grid's history with this one. */
    this.stale = false;
    /** Whether the grid's history lacks lines, until `catchUp`. */
    this.behind = false;
    /** The next frame shows old text again: screen readers skip it. */
    this.quiet = false;

    this.main = this.#blankRows();
    this.rows = this.main;
    this.state = GROUND;
    this.params = [];
    this.high = 0; // a surrogate whose other half has not come
    this.reset();
  }

  #blankRows() {
    return Array.from({ length: this.height }, () => new Row(this.columns));
  }

  /** Modes, cursor and pen as at the start (`ESC c`). */
  reset() {
    this.x = 0;
    this.y = 0;
    this.a = 0;
    this.b = 0;
    this.top = 0;
    this.bottom = this.height - 1;
    this.saved = null;
    this.savedMain = null;
    this.insert = false;
    this.origin = false;
    this.wrap = true;
    this.visible = true;
    this.shape = 'Block';
    this.blink = true;
    this.lines = [false, false];
    this.charset = 0;
    this.last = 0;
    // How input is encoded.
    this.appCursor = false;
    this.bracketed = false;
    this.focusReports = false;
    this.mouse = 0; // 0, 9, 1000, 1002 or 1003
    this.sgrMouse = false;
  }

  get #bg() {
    return this.b & COLOR;
  }

  // ---- text ---------------------------------------------------------------

  write(text) {
    const n = text.length;
    let i = 0;
    while (i < n) {
      const c = text.charCodeAt(i);
      if (this.state === GROUND) {
        if (c >= 0x20 && c < 0x7f) {
          this.high = 0;
          i = this.#ascii(text, i, n);
          continue;
        }
        i++;
        if (c < 0x20) {
          this.high = 0;
          this.#control(c);
        } else if (c >= 0xd800 && c < 0xdc00) {
          this.high = c;
        } else if (c >= 0xdc00 && c < 0xe000) {
          if (this.high) this.#print(((this.high - 0xd800) << 10) + (c - 0xdc00) + 0x10000);
          this.high = 0;
        } else if (c >= 0xa0) {
          this.high = 0;
          this.#print(c);
        }
        continue;
      }
      if (this.state === OSC || this.state === STRING) {
        i = this.#string(text, i, n);
        continue;
      }
      i++;
      this.#sequence(c);
    }
  }

  /** Write the printable ASCII from `i`; returns where it ends. */
  #ascii(text, i, n) {
    if (this.lines[this.charset] || this.insert) {
      const c = text.charCodeAt(i);
      this.#print(this.lines[this.charset] && c >= 0x5f ? LINES.codePointAt(c - 0x5f) : c);
      return i + 1;
    }
    const { a, b, columns } = this;
    while (i < n) {
      let c = text.charCodeAt(i);
      if (c < 0x20 || c >= 0x7f) break;
      this.#fit(1);
      const row = this.rows[this.y];
      const { cells } = row;
      const start = this.x;
      row.split(start);
      let x = start;
      let at = x * CELL;
      while (x < columns && c >= 0x20 && c < 0x7f) {
        cells[at] = c;
        cells[at + 1] = a;
        cells[at + 2] = b;
        at += CELL;
        x++;
        i++;
        if (i >= n) break;
        c = text.charCodeAt(i);
      }
      // The second half of a character whose first half is gone.
      if (x < row.columns && cells[at] & TRAIL) {
        cells[at] = 0;
        row.touch(x, x + 1);
      }
      row.touch(start, x);
      this.x = x;
      this.last = text.charCodeAt(i - 1);
    }
    return i;
  }

  /** Make room for `width` cells, on the next row if need be; false if there is none. */
  #fit(width) {
    if (this.x + width <= this.columns) return true;
    if (!this.wrap) {
      this.x = this.columns - 1;
      return width === 1;
    }
    const row = this.rows[this.y];
    // The column a wide character did not fit in.
    if (this.x < this.columns) row.erase(this.x, this.columns, this.#bg);
    row.wrapped = true;
    this.x = 0;
    this.#lineFeed();
    return true;
  }

  #print(code) {
    const width = charWidth(code);
    if (width === 0) return this.#mark(code);
    if (width > this.columns || !this.#fit(width)) return;
    const row = this.rows[this.y];
    const { x } = this;
    if (this.insert) row.shift(x, Math.min(width, this.columns - x), this.columns, this.#bg);
    row.split(x);
    row.split(x + width);
    const at = x * CELL;
    row.cells[at] = width === 2 ? code | WIDE : code;
    row.cells[at + 1] = this.a;
    row.cells[at + 2] = this.b;
    if (width === 2) {
      row.cells[at + 3] = TRAIL;
      row.cells[at + 4] = this.a;
      row.cells[at + 5] = this.b;
    }
    row.touch(x, x + width);
    this.x = x + width;
    this.last = code;
  }

  /** Put a combining mark on the character before the cursor. */
  #mark(code) {
    if (dropped(code)) return;
    const row = this.rows[this.y];
    let x = this.x - 1;
    if (x > 0 && row.cells[x * CELL] & TRAIL) x--;
    if (x < 0 || (row.cells[x * CELL] & CODE) === 0) return;
    row.marks ??= new Map();
    const have = row.cells[x * CELL] & MARKED ? row.marks.get(x) : '';
    if (have.length >= MAX_MARKS) return;
    row.marks.set(x, have + String.fromCodePoint(code));
    row.cells[x * CELL] |= MARKED;
    row.touch(x, x + (row.cells[x * CELL] & WIDE ? 2 : 1));
  }

  #control(c) {
    if (c !== 0x1b) this.last = 0;
    switch (c) {
      case 0x08:
        this.x = Math.max(0, Math.min(this.x, this.columns - 1) - 1);
        break;
      case 0x09:
        this.#tab(1);
        break;
      case 0x0a:
      case 0x0b:
      case 0x0c:
        this.#lineFeed();
        break;
      case 0x0d:
        this.x = 0;
        break;
      case 0x0e:
        this.charset = 1;
        break;
      case 0x0f:
        this.charset = 0;
        break;
      case 0x1b:
        this.state = ESCAPE;
        break;
    }
  }

  #tab(n) {
    if (n > 0 && this.x >= this.columns) return;
    const x = Math.min(this.x, this.columns - 1);
    const stop = n > 0 ? (x >> 3) + n : ((x + 7) >> 3) + n;
    this.x = clamp(stop * 8, 0, this.columns - 1);
  }

  #lineFeed() {
    this.x = Math.min(this.x, this.columns - 1);
    if (this.y === this.bottom) this.#scroll(this.top, 1);
    else if (this.y < this.height - 1) this.y++;
  }

  // ---- rows ---------------------------------------------------------------

  #row() {
    const row = this.spare.pop() ?? new Row(this.columns);
    row.widen(this.columns);
    row.reset(this.#bg);
    return row;
  }

  #free(row) {
    if (this.spare.length < 2 * this.height) this.spare.push(row);
  }

  /** Scroll the rows from `top` to the region's bottom up by `n`. */
  #scroll(top, n) {
    const { rows, bottom } = this;
    n = Math.min(n, bottom - top + 1);
    const whole = top === 0 && bottom === this.height - 1;
    for (let i = 0; i < n; i++) {
      const [gone] = whole ? [rows.shift()] : rows.splice(top, 1);
      if (top === 0 && rows === this.main && this.limit > 0) this.#leave(gone);
      else this.#free(gone);
      if (whole) rows.push(this.#row());
      else rows.splice(bottom, 0, this.#row());
    }
  }

  /** Scroll the rows from `top` to the region's bottom down by `n`. */
  #scrollDown(top, n) {
    n = Math.min(n, this.bottom - top + 1);
    for (let i = 0; i < n; i++) {
      this.#free(this.rows.splice(this.bottom, 1)[0]);
      this.rows.splice(top, 0, this.#row());
    }
  }

  /** A row goes to the history, once it is painted. */
  #leave(row) {
    this.left.push(row);
    if (this.left.length - this.leftFrom > this.limit) {
      // More than the history holds: the oldest would not be in it.
      this.#free(this.left[this.leftFrom]);
      this.left[this.leftFrom++] = null;
      if (this.leftFrom > 1024 && this.leftFrom > this.left.length / 2) {
        this.left.splice(0, this.leftFrom);
        this.leftFrom = 0;
      }
    }
  }

  // ---- sequences ----------------------------------------------------------

  /** Read past a string sequence, keeping the start of an OSC. */
  #string(text, i, n) {
    const start = i;
    let c = 0;
    for (; i < n; i++) {
      c = text.charCodeAt(i);
      if (c === 0x07 || c === 0x1b || c === 0x18 || c === 0x1a) break;
    }
    if (this.state === OSC) {
      this.osc += text.slice(start, Math.min(i, start + MAX_TITLE + 2 - this.osc.length));
    }
    if (i === n) return n;
    if (c === 0x1b) {
      this.wasOsc = this.state === OSC;
      this.state = STRING_ESCAPE;
    } else {
      if (c === 0x07 && this.state === OSC) this.#title();
      this.state = GROUND;
    }
    return i + 1;
  }

  /** OSC 0 and 2 set the title. Every other OSC is dropped. */
  #title() {
    const text = /^[02];(.*)$/su.exec(this.osc);
    // Without controls, characters that reorder text, and half characters.
    if (text) this.title = text[1].replace(/[\0-\x1f\x7f-\x9f\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069\ud800-\udfff]/gu, '');
  }

  #sequence(c) {
    if (this.state === STRING_ESCAPE) {
      this.state = GROUND;
      if (c === 0x5c) {
        if (this.wasOsc) this.#title();
        return;
      }
      // Not the string's end: a sequence of its own.
      this.state = ESCAPE;
    }
    if (c === 0x18 || c === 0x1a) {
      this.state = GROUND;
      return;
    }
    if (c === 0x1b) {
      this.state = ESCAPE;
      return;
    }
    if (c < 0x20) {
      // Controls act in the middle of a sequence.
      this.#control(c);
      return;
    }
    if (this.state === ESCAPE) return this.#escape(c);
    if (this.state === ESCAPE_MORE) {
      if (c < 0x30) return; // another intermediate
      this.state = GROUND;
      if (this.mark === 0x28) this.lines[0] = c === 0x30;
      else if (this.mark === 0x29) this.lines[1] = c === 0x30;
      return;
    }
    // CSI.
    const { params } = this;
    if (c >= 0x30 && c <= 0x39) {
      const last = params.length - 1;
      params[last].value = Math.min(Math.max(params[last].value, 0) * 10 + c - 0x30, 65535);
    } else if (c === 0x3b || c === 0x3a) {
      if (params.length < MAX_PARAMS) params.push({ value: -1, sub: c === 0x3a });
      else this.mark = -1; // too long to mean anything
    } else if (c < 0x40) {
      // A private marker or an intermediate byte: one is remembered.
      this.mark = this.mark === 0 ? c : -1;
    } else {
      this.state = GROUND;
      if (c <= 0x7e) this.#csi(c);
    }
  }

  #escape(c) {
    this.state = GROUND;
    if (c !== 0x5b) this.last = 0;
    switch (c) {
      case 0x5b: // [
        this.state = CSI;
        this.mark = 0;
        this.params = [{ value: -1, sub: false }];
        break;
      case 0x5d: // ]
        this.state = OSC;
        this.osc = '';
        break;
      case 0x50: // P
      case 0x58: // X
      case 0x5e: // ^
      case 0x5f: // _
        this.state = STRING;
        break;
      case 0x37: // 7
        this.#save();
        break;
      case 0x38: // 8
        this.#restore();
        break;
      case 0x44: // D
        this.#lineFeed();
        break;
      case 0x45: // E
        this.x = 0;
        this.#lineFeed();
        break;
      case 0x4d: // M
        this.x = Math.min(this.x, this.columns - 1);
        if (this.y === this.top) this.#scrollDown(this.top, 1);
        else if (this.y > 0) this.y--;
        break;
      case 0x63: // c
        this.#alternate(false);
        this.reset();
        for (const row of this.rows) row.reset(0);
        break;
      default:
        if (c < 0x30) {
          this.mark = c;
          this.state = ESCAPE_MORE;
        }
    }
  }

  #save() {
    const { x, y, a, b, origin, charset } = this;
    this.saved = { x, y, a, b, origin, charset, lines: [...this.lines] };
  }

  #restore() {
    Object.assign(this, this.saved ?? { x: 0, y: 0, a: 0, b: 0, origin: false, charset: 0, lines: [false, false] });
    this.lines = [...this.lines];
    this.x = clamp(this.x, 0, this.columns);
    this.y = clamp(this.y, 0, this.height - 1);
  }

  #alternate(on) {
    if ((this.rows !== this.main) === on) return;
    if (on) {
      this.rows = this.#blankRows();
      this.savedMain = this.saved;
      this.saved = null;
    } else {
      this.rows = this.main;
      this.saved = this.savedMain;
    }
  }

  #moveTo(x, y) {
    const low = this.origin ? this.top : 0;
    const high = this.origin ? this.bottom : this.height - 1;
    this.x = clamp(x, 0, this.columns - 1);
    this.y = clamp(low + y, low, high);
  }

  #csi(c) {
    const { params, mark, last } = this;
    // Only a character printed just before can be repeated.
    this.last = 0;
    /** Parameter `i`, where 0 and none mean `none`. */
    const p = (i, none = 1) => (i < params.length && params[i].value > 0 ? params[i].value : none);
    if (mark === 0x3f) {
      if (c === 0x68 || c === 0x6c) for (const { value } of params) this.#mode(value, c === 0x68);
      return;
    }
    if (mark === 0x20) {
      if (c === 0x71) this.#cursorStyle(p(0, 0));
      return;
    }
    if (mark === 0x21) {
      if (c === 0x70) this.#softReset();
      return;
    }
    if (mark !== 0) return;
    const { rows, columns } = this;
    const row = rows[this.y];
    // The cursor waits past the last column until the next character; for
    // every sequence it is in the last one.
    const x = Math.min(this.x, columns - 1);
    const inside = this.y >= this.top && this.y <= this.bottom;
    switch (String.fromCharCode(c)) {
      case '@':
        row.shift(x, Math.min(p(0), columns - x), columns, this.#bg);
        this.x = x;
        break;
      case 'P':
        row.shift(x, -Math.min(p(0), columns - x), columns, this.#bg);
        this.x = x;
        break;
      case 'X':
        row.erase(x, Math.min(columns, x + p(0)), this.#bg);
        this.x = x;
        break;
      case 'A':
      case 'F':
        this.y = Math.max(this.y >= this.top ? this.top : 0, this.y - p(0));
        this.x = c === 0x46 ? 0 : x;
        break;
      case 'B':
      case 'e':
      case 'E':
        this.y = Math.min(this.y <= this.bottom ? this.bottom : this.height - 1, this.y + p(0));
        this.x = c === 0x45 ? 0 : x;
        break;
      case 'C':
      case 'a':
        this.x = Math.min(columns - 1, x + p(0));
        break;
      case 'D':
        this.x = Math.max(0, x - p(0));
        break;
      case 'G':
      case '`':
        this.x = Math.min(columns, p(0)) - 1;
        break;
      case 'H':
      case 'f':
        this.#moveTo(p(1) - 1, p(0) - 1);
        break;
      case 'd':
        this.#moveTo(x, p(0) - 1);
        break;
      case 'I':
        this.#tab(p(0));
        break;
      case 'Z':
        this.#tab(-p(0));
        break;
      case 'J':
        this.#eraseScreen(p(0, 0));
        break;
      case 'K':
        this.#eraseLine(row, p(0, 0));
        break;
      case 'L':
        if (inside) this.#scrollDown(this.y, p(0));
        this.x = inside ? 0 : this.x;
        break;
      case 'M':
        if (inside) this.#deleteLines(p(0));
        break;
      case 'S':
        this.#scroll(this.top, p(0));
        break;
      case 'T':
        if (params.length === 1) this.#scrollDown(this.top, p(0));
        break;
      case 'b':
        // Never more than a screenful, whatever it asks for.
        if (last) for (let i = Math.min(p(0), columns * this.height); i > 0; i--) this.#print(last);
        this.last = 0;
        break;
      case 'h':
      case 'l':
        if (params.some(({ value }) => value === 4)) this.insert = c === 0x68;
        break;
      case 'm':
        this.#style();
        break;
      case 'r': {
        const top = p(0) - 1;
        const bottom = Math.min(p(1, this.height), this.height) - 1;
        if (top < bottom) {
          this.top = top;
          this.bottom = bottom;
          this.#moveTo(0, 0);
        }
        break;
      }
      case 's':
        this.#save();
        break;
      case 'u':
        this.#restore();
        break;
    }
  }

  /** Deleted lines are gone, also from the top row: not history. */
  #deleteLines(n) {
    n = Math.min(n, this.bottom - this.y + 1);
    for (let i = 0; i < n; i++) {
      this.#free(this.rows.splice(this.y, 1)[0]);
      this.rows.splice(this.bottom, 0, this.#row());
    }
    this.x = 0;
  }

  #eraseLine(row, what) {
    if (what > 2) return;
    // Erasing to the end keeps the last column's character while the cursor
    // waits past it: `grep` and compilers erase after every coloured word.
    const end = what === 1 ? Math.min(this.x, this.columns - 1) + 1 : row.columns;
    row.erase(what === 0 ? this.x : 0, end, this.#bg);
    if (what !== 1) row.wrapped = false;
  }

  #eraseScreen(what) {
    if (what === 3) {
      this.#forget();
      return;
    }
    if (what > 2) return;
    this.rows.forEach((row, y) => {
      if (y === this.y && what !== 2) this.#eraseLine(row, what);
      else if (what === 2 || (what === 0 ? y > this.y : y < this.y)) this.#eraseLine(row, 2);
    });
  }

  /** Drop the history. */
  #forget() {
    this.history = [];
    this.from = 0;
    this.left = [];
    this.leftFrom = 0;
    this.stale = true;
  }

  /** Drop the history and all but the cursor's line, which goes to the top. */
  clear() {
    if (this.rows === this.main) {
      const [line] = this.rows.splice(this.y, 1);
      for (const row of this.rows) row.reset(0);
      this.rows.unshift(line);
      this.y = 0;
    }
    this.#forget();
  }

  #softReset() {
    const { x, y, mouse, sgrMouse, focusReports, bracketed } = this;
    const { savedMain } = this;
    this.reset();
    Object.assign(this, { x, y, mouse, sgrMouse, focusReports, bracketed, savedMain });
  }

  #cursorStyle(n) {
    if (n > 6) return;
    this.shape = n <= 2 ? 'Block' : n <= 4 ? 'Underline' : 'Bar';
    this.blink = n === 0 || n % 2 === 1;
  }

  #mode(mode, on) {
    switch (mode) {
      case 1:
        this.appCursor = on;
        break;
      case 6:
        this.origin = on;
        this.#moveTo(0, 0);
        break;
      case 7:
        this.wrap = on;
        break;
      case 12:
        this.blink = on;
        break;
      case 25:
        this.visible = on;
        break;
      case 47:
      case 1047:
        this.#alternate(on);
        break;
      case 1048:
        if (on) this.#save();
        else this.#restore();
        break;
      case 1049:
        if (on) {
          this.#save();
          this.#alternate(true);
        } else {
          this.#alternate(false);
          this.#restore();
        }
        break;
      case 9:
      case 1000:
      case 1002:
      case 1003:
        this.mouse = on ? mode : 0;
        break;
      case 1004:
        this.focusReports = on;
        break;
      case 1006:
        this.sgrMouse = on;
        break;
      case 2004:
        this.bracketed = on;
        break;
    }
  }

  /** `CSI m`: colours and attributes. */
  #style() {
    const { params } = this;
    const attribute = (bit, on) => {
      this.a = (on ? this.a | bit : this.a & ~bit) >>> 0;
    };
    const underline = (n) => {
      this.b = ((this.b & COLOR) | (n << UNDERLINE_SHIFT)) >>> 0;
    };
    const color = (background, bits) => {
      if (background) this.b = ((this.b & ~COLOR) | bits) >>> 0;
      else this.a = ((this.a & ~COLOR) | bits) >>> 0;
    };
    for (let i = 0; i < params.length; i++) {
      const n = Math.max(params[i].value, 0);
      // The parts after a colon belong to this parameter.
      const subs = [];
      while (i + 1 < params.length && params[i + 1].sub) subs.push(params[++i].value);
      switch (n) {
        case 0:
          this.a = 0;
          this.b = 0;
          break;
        case 1:
          attribute(BOLD, true);
          break;
        case 2:
          attribute(DIM, true);
          break;
        case 3:
          attribute(ITALIC, true);
          break;
        case 4:
          underline(subs.length ? clamp(subs[0], 0, 5) : 1);
          break;
        case 7:
          attribute(INVERSE, true);
          break;
        case 8:
          attribute(HIDDEN, true);
          break;
        case 9:
          attribute(STRIKE, true);
          break;
        case 21:
          underline(2);
          break;
        case 22:
          attribute(BOLD | DIM, false);
          break;
        case 23:
          attribute(ITALIC, false);
          break;
        case 24:
          underline(0);
          break;
        case 27:
          attribute(INVERSE, false);
          break;
        case 28:
          attribute(HIDDEN, false);
          break;
        case 29:
          attribute(STRIKE, false);
          break;
        case 38:
        case 48:
        case 58: {
          // `38;2;r;g;b` and `38;5;n`, or with colons, where RGB may have
          // a colour space before it.
          let parts = subs;
          if (!subs.length) {
            const count = params[i + 1]?.value === 2 ? 4 : params[i + 1]?.value === 5 ? 2 : 0;
            parts = params.slice(i + 1, i + 1 + count).map(({ value }) => value);
            i += count;
          }
          if (n === 58) break; // the underline's colour: the grid has none
          if (parts[0] === 5 && parts.length >= 2 && parts[1] <= 255) {
            color(n === 48, INDEXED | Math.max(parts[1], 0));
          } else if (parts[0] === 2 && parts.length >= 4) {
            const [r, g, b] = parts.slice(-3).map((v) => clamp(v, 0, 255));
            color(n === 48, RGB | (r << 16) | (g << 8) | b);
          }
          break;
        }
        case 39:
          color(false, 0);
          break;
        case 49:
          color(true, 0);
          break;
        default:
          if (n >= 30 && n <= 37) color(false, INDEXED | (n - 30));
          else if (n >= 40 && n <= 47) color(true, INDEXED | (n - 40));
          else if (n >= 90 && n <= 97) color(false, INDEXED | (n - 82));
          else if (n >= 100 && n <= 107) color(true, INDEXED | (n - 92));
      }
    }
  }

  // ---- size ---------------------------------------------------------------

  /**
   * Take the grid's new size, as the grid did: blank rows below the cursor
   * go first, then rows from the top, to the history. Lines are not
   * wrapped again; what a narrower grid cuts comes back when it widens.
   */
  resize(columns, rows) {
    while (this.#leaving) this.#keep(this.#next());
    columns = clamp(columns, 1, MAX_SIDE);
    rows = clamp(rows, 1, MAX_SIDE);
    const alternate = this.rows !== this.main;
    if (columns !== this.columns || rows !== this.height) {
      this.columns = columns;
      this.main = this.#resized(this.main, rows, alternate ? this.savedMain?.y ?? 0 : this.y, true, (gone) => {
        if (alternate && this.savedMain) this.savedMain.y = Math.max(0, this.savedMain.y - gone);
        else this.y -= gone;
      });
      this.rows = alternate
        ? this.#resized(this.rows, rows, this.y, false, (gone) => {
            this.y -= gone;
          })
        : this.main;
      this.height = rows;
      this.top = 0;
      this.bottom = rows - 1;
      this.x = clamp(this.x, 0, columns);
      this.y = clamp(this.y, 0, rows - 1);
      this.spare = [];
      // And the rows that no longer fit.
      while (this.#leaving) this.#keep(this.#next());
    }
    // The grid moved its own rows, and may have taken a frame made for the
    // old size: nothing it shows is known, and its history may differ.
    this.#unknown();
    this.behind = true;
  }

  #resized(rows, height, cursor, keep, moved) {
    const blank = (row) => !row.wrapped && row.cells.every((v) => v === 0);
    while (rows.length > height && rows.length - 1 > cursor && blank(rows[rows.length - 1])) rows.pop();
    const gone = Math.max(0, rows.length - height);
    for (const row of rows.splice(0, gone)) if (keep && this.limit > 0) this.#leave(row);
    moved(gone);
    for (const row of rows) row.widen(this.columns);
    while (rows.length < height) rows.push(new Row(this.columns));
    return rows;
  }

  // ---- painting -----------------------------------------------------------

  /** Another grid shows this now, or it lost its rows: send it everything. */
  repaint() {
    this.#unknown();
    this.catchUp();
  }

  /** The grid's rows are not what was last painted. */
  #unknown() {
    this.shown = new Array(this.height).fill(UNKNOWN);
    this.sentCursor = '';
    this.sentTitle = null;
    this.quiet = true;
  }

  /** Have the next frame replace the grid's history with this one. */
  catchUp() {
    this.stale = true;
  }

  get #leaving() {
    return this.left.length > this.leftFrom;
  }

  #wire(a, b) {
    if (a === 0 && b === 0) return PLAIN;
    let row = this.styles.get(a);
    if (!row) {
      if (this.styles.size > 1024) this.styles.clear();
      this.styles.set(a, (row = new Map()));
    }
    let style = row.get(b);
    if (!style) {
      if (row.size > 1024) row.clear();
      row.set(b, (style = wireStyle(a, b)));
    }
    return style;
  }

  /** The edits that make the grid's row `y` show `row`. */
  #paintRow(edits, y, row) {
    const was = this.shown[y];
    const low = was === row ? row.low : 0;
    const high = Math.min(was === row ? row.high : this.columns, this.columns);
    if (low < high) {
      // Never from the middle of a wide character.
      const { cells } = row;
      const from = cells[low * CELL] & TRAIL ? low - 1 : low;
      const to = high < this.columns && cells[high * CELL] & TRAIL ? high + 1 : high;
      row.runs(from, to, (first, end, text, a, b) => {
        if (text) edits.push({ Put: { row: y, column: first, text, style: this.#wire(a, b) } });
        else if (was !== BLANK) edits.push({ Clear: { row: y, first, end } });
      });
    }
    const wrapped = was === row ? row.sentWrapped : was === BLANK ? false : undefined;
    if (wrapped !== row.wrapped) edits.push({ Wrapped: { row: y, wrapped: row.wrapped } });
    row.sentWrapped = row.wrapped;
    row.low = Infinity;
    row.high = 0;
    this.shown[y] = row;
  }

  /** Keep a row that left the screen as a line of the history. */
  #keep(row) {
    const runs = [];
    let end = row.columns;
    const { cells } = row;
    while (end > 0 && !cells[end * CELL - 3] && !cells[end * CELL - 2] && !cells[end * CELL - 1]) end--;
    row.runs(0, end, (first, last, text, a, b) => {
      runs.push([text || ' '.repeat(last - first), this.#wire(a, b)]);
    });
    this.history.push({ runs, wrapped: row.wrapped });
    if (this.history.length - this.from > this.limit) {
      this.history[this.from++] = null;
      if (this.from > 1024 && this.from > this.history.length / 2) {
        this.history.splice(0, this.from);
        this.from = 0;
      }
    }
  }

  /**
   * The edits that make the grid show the screen as it is now. Up to
   * `lines` rows that left the screen scroll into the grid's history. When
   * more did, nobody could have read them: the grid goes straight to the
   * latest screen, and its history is `behind` until `catchUp`.
   */
  paint(lines = 200) {
    const edits = [];
    const { height, shown, rows } = this;
    const left = this.left.length - this.leftFrom;
    if (this.stale || left > lines) {
      while (this.#leaving) this.#keep(this.#next());
      if (this.stale) edits.push({ ReplaceHistory: this.history.slice(this.from) });
      this.behind = !this.stale;
      this.quiet ||= this.stale;
      this.stale = false;
      this.shown = new Array(height).fill(UNKNOWN);
      this.sentCursor = '';
    } else {
      for (let done = 0; done < left; ) {
        const step = Math.min(height, left - done);
        for (let i = 0; i < step; i++) {
          const row = this.#next();
          this.#paintRow(edits, i, row);
          this.#keep(row);
          this.#free(row);
        }
        edits.push({ Scroll: { top: 0, bottom: height, by: step } });
        shown.splice(0, step);
        for (let i = 0; i < step; i++) shown.push(BLANK);
        done += step;
      }
    }
    for (let y = 0; y < height; y++) this.#paintRow(edits, y, rows[y]);
    if (this.quiet) edits.push('Echo');
    this.quiet = false;
    this.#paintCursor(edits);
    if (this.sentTitle !== this.title) {
      edits.push({ Title: this.title });
      this.sentTitle = this.title;
    }
    return edits;
  }

  #next() {
    const row = this.left[this.leftFrom];
    this.left[this.leftFrom++] = null;
    if (this.leftFrom === this.left.length) {
      this.left = [];
      this.leftFrom = 0;
    }
    return row;
  }

  #paintCursor(edits) {
    const column = Math.min(this.x, this.columns - 1);
    const code = this.rows[this.y].cells[column * CELL];
    const cursor =
      !this.visible
        ? null
        : { row: this.y, column, shape: this.shape, wide: (code & WIDE) !== 0, blink: this.blink };
    const sent = JSON.stringify(cursor);
    if (sent === this.sentCursor) return;
    this.sentCursor = sent;
    edits.push({ Cursor: cursor });
  }

  // ---- input --------------------------------------------------------------

  /** What a program reads for a `CellInput` (wire.d.ts); '' for nothing. */
  encode(input) {
    if (input.Text !== undefined) return input.Text;
    if (input.Paste !== undefined) return this.paste(input.Paste);
    if (input.Key) return this.#key(input.Key.key, input.Key.modifiers);
    if (input.Pointer) return this.#pointer(input.Pointer);
    if (input.Focus !== undefined && this.focusReports) return input.Focus ? '\x1b[I' : '\x1b[O';
    return '';
  }

  /**
   * Pasted text: line ends as Return, and no other control characters but
   * tabs, so what was copied cannot end the bracket or press a key.
   */
  paste(text) {
    const clean = text.replace(/\r?\n/g, '\r').replace(/[\0-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]/g, '');
    if (!clean) return '';
    return this.bracketed ? `\x1b[200~${clean}\x1b[201~` : clean;
  }

  #key(key, modifiers) {
    const shift = (modifiers & SHIFT) !== 0;
    const control = (modifiers & CONTROL) !== 0;
    const escape = modifiers & (ALT | META) ? '\x1b' : '';
    /** xterm's modifier parameter. */
    const m = 1 + (modifiers & SHIFT) + (modifiers & ALT ? 2 : 0) + (control ? 4 : 0) + (modifiers & META ? 8 : 0);
    const letter = (c) => (m > 1 ? `\x1b[1;${m}${c}` : `\x1b${this.appCursor ? 'O' : '['}${c}`);
    const tilde = (n) => (m > 1 ? `\x1b[${n};${m}~` : `\x1b[${n}~`);
    if (typeof key === 'object') {
      if (key.F !== undefined) {
        if (key.F >= 1 && key.F <= 4) {
          const c = 'PQRS'[key.F - 1];
          return m > 1 ? `\x1b[1;${m}${c}` : `\x1bO${c}`;
        }
        const n = [15, 17, 18, 19, 20, 21, 23, 24][key.F - 5];
        return n ? tilde(n) : '';
      }
      return escape + (control ? controlled(key.Character) : key.Character);
    }
    switch (key) {
      case 'Enter':
        return `${escape}\r`;
      case 'Tab':
        return shift ? '\x1b[Z' : `${escape}\t`;
      case 'Space':
        return escape + (control ? '\0' : ' ');
      case 'Escape':
        return `${escape}\x1b`;
      case 'Backspace':
        return escape + (control ? '\b' : '\x7f');
      case 'Insert':
        return tilde(2);
      case 'Delete':
        return tilde(3);
      case 'PageUp':
        return tilde(5);
      case 'PageDown':
        return tilde(6);
      case 'ArrowUp':
        return letter('A');
      case 'ArrowDown':
        return letter('B');
      case 'ArrowRight':
        return letter('C');
      case 'ArrowLeft':
        return letter('D');
      case 'Home':
        return letter('H');
      case 'End':
        return letter('F');
      default:
        return '';
    }
  }

  #pointer({ action, row, column, modifiers }) {
    if (!this.mouse) return '';
    const [what, detail] = Object.entries(action)[0];
    const button = what === 'Move' ? detail.held : detail;
    if (what === 'Move' && (this.mouse < 1002 || (this.mouse === 1002 && !button))) return '';
    if (what === 'Release' && this.mouse === 9) return '';
    let code = button ? ['Primary', 'Middle', 'Secondary'].indexOf(button) : 3;
    if (what === 'Move') code += 32;
    if (this.mouse !== 9) {
      code += (modifiers & SHIFT ? 4 : 0) + (modifiers & (ALT | META) ? 8 : 0) + (modifiers & CONTROL ? 16 : 0);
    }
    const x = clamp(column, 0, this.columns - 1) + 1;
    const y = clamp(row, 0, this.height - 1) + 1;
    if (this.sgrMouse) return `\x1b[<${code};${x};${y}${what === 'Release' ? 'm' : 'M'}`;
    // The old form has one byte for each, and cannot say more than 94
    // without leaving ASCII.
    if (x > 94 || y > 94) return '';
    if (what === 'Release') code |= 3;
    return `\x1b[M${String.fromCharCode(32 + code, 32 + x, 32 + y)}`;
  }
}

/** The control character Ctrl makes of a key's character. */
function controlled(char) {
  const upper = char.toUpperCase();
  if (upper >= '@' && upper <= '_') return String.fromCharCode(upper.charCodeAt(0) & 31);
  const digit = '2345678'.indexOf(char);
  if (digit >= 0) return '\0\x1b\x1c\x1d\x1e\x1f\x7f'[digit];
  if (char === ' ') return '\0';
  if (char === '/' || char === '-') return '\x1f';
  if (char === '?') return '\x7f';
  return char;
}
