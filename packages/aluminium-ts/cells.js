// aluminium/cells — `ui.CellGrid`: a grid of character cells with a history
// above it, the screen of a terminal (docs/TYPESCRIPT.md, "Cell grids").
//
// The app keeps the screen's text and writes what changed through the
// grid's handle, in frames. Frames written while the UI still draws the
// last one are joined, so a program that prints faster than the screen
// shows costs no more than the screen does.

import { schema } from './schema.js';
import { __internals as I } from './index.js';

// ---------------------------------------------------------------------------
// Widths.

/** The cells of each character below 0x10000, 1 unless set. */
let widths = null;
/** `[first, last, cells]` above that, in order. */
const astral = [];

function loadWidths() {
  widths = new Uint8Array(0x10000).fill(1);
  widths.fill(0, 0, 0x20);
  widths.fill(0, 0x7f, 0xa0);
  for (const [text, cells] of [[schema.cellWidths.zero, 0], [schema.cellWidths.wide, 2]]) {
    for (const range of text.split(',')) {
      const [first, last] = range.split('-').map(Number);
      if (first < 0x10000) widths.fill(cells, first, last + 1);
      if (last >= 0x10000) astral.push([first, last, cells]);
    }
  }
  astral.sort((a, b) => a[0] - b[0]);
}

/**
 * How many cells the grid gives a character: 0 (a mark that joins the one
 * before it, or a control), 1 or 2.
 */
export function cellWidth(character) {
  if (!widths) loadWidths();
  const code = typeof character === 'number' ? character : character.codePointAt(0);
  if (code === undefined) return 0;
  if (code < 0x10000) return widths[code];
  let low = 0;
  let high = astral.length;
  while (low < high) {
    const mid = (low + high) >> 1;
    if (astral[mid][1] < code) low = mid + 1;
    else high = mid;
  }
  return low < astral.length && astral[low][0] <= code ? astral[low][2] : 1;
}

// ---------------------------------------------------------------------------
// Styles.

/** A style ready to write, as JSON: made once, and used for many cells. */
class CellStyle {
  constructor(json) {
    this.json = json;
    Object.freeze(this);
  }
}

const HEX = /^#([0-9a-fA-F]{2})([0-9a-fA-F]{2})([0-9a-fA-F]{2})$/;

/** 'default', one of the 16 by name, one of the 256 by number, or '#rrggbb'. */
function cellColor(value, what) {
  if (value === undefined || value === 'default') return 'Default';
  if (typeof value === 'number') {
    if (Number.isInteger(value) && value >= 0 && value < 256) return { Indexed: value };
  } else {
    const hex = HEX.exec(value);
    if (hex) {
      const [r, g, b] = hex.slice(1).map((n) => parseInt(n, 16));
      return { Rgba: { r, g, b, a: 255 } };
    }
    if (typeof value === 'string' && !value.startsWith('#')) return { Ansi: I.wireEnum('Ansi', value, what) };
  }
  throw new I.ViewError(`invalid ${what} ${JSON.stringify(value)}: expected 'default', a name such as 'brightRed', 0 to 255, or '#rrggbb'`);
}

const FLAGS = ['bold', 'dim', 'italic', 'strikethrough', 'inverse', 'hidden'];

/** A style to write cells with, kept by the app: `cellStyle({ foreground: 'green', bold: true })`. */
export function cellStyle(style = {}) {
  if (style instanceof CellStyle) return style;
  for (const name of Object.keys(style)) {
    if (!FLAGS.includes(name) && !['foreground', 'background', 'underline'].includes(name)) {
      throw new I.ViewError(`a cell's style has no '${name}': expected foreground, background, underline, ${FLAGS.join(', ')}`);
    }
  }
  const { underline } = style;
  const wire = {
    foreground: cellColor(style.foreground, 'foreground'),
    background: cellColor(style.background, 'background'),
    underline: typeof underline === 'string' ? I.wireEnum('Underline', underline, 'underline') : underline ? 'Single' : 'None',
  };
  for (const flag of FLAGS) wire[flag] = !!style[flag];
  return new CellStyle(JSON.stringify(wire));
}

let plain = null;
const styleJson = (style) => (style === undefined ? (plain ??= cellStyle()) : cellStyle(style)).json;

// ---------------------------------------------------------------------------
// Frames.

const whole = (n, what) => {
  if (!Number.isInteger(n) || n < 0 || n > 0xffff) throw new I.ViewError(`${what} must be a whole number from 0 to 65535, got ${JSON.stringify(n)}`);
  return n;
};

/** What `update()` writes: edits, in order. Each method returns the frame. */
class CellFrame {
  constructor(edits) {
    this._edits = edits;
  }
  /** Write `text` from a cell on, in one row. */
  put(row, column, text, style) {
    this._edits.push(
      `{"Put":{"row":${whole(row, 'row')},"column":${whole(column, 'column')},"text":${JSON.stringify(String(text))},"style":${styleJson(style)}}}`,
    );
    return this;
  }
  /** Empty the cells of `row` from `first` up to `end`. */
  clear(row, first, end) {
    return this._edit('Clear', { row: whole(row, 'row'), first: whole(first, 'first'), end: whole(end, 'end') });
  }
  /** Move the rows from `top` up to `bottom` by `by`: up, if positive. The
   *  ones that leave the top of the screen go to the history. */
  scroll(top, bottom, by) {
    if (!Number.isInteger(by)) throw new I.ViewError(`by must be a whole number, got ${JSON.stringify(by)}`);
    return this._edit('Scroll', { top: whole(top, 'top'), bottom: whole(bottom, 'bottom'), by });
  }
  /** Whether the text of `row` goes on in the next: copied as one line. */
  wrapped(row, wrapped = true) {
    return this._edit('Wrapped', { row: whole(row, 'row'), wrapped: !!wrapped });
  }
  /** The program's screen has another size. */
  resize(columns, rows) {
    return this._edit('Resize', { columns: whole(columns, 'columns'), rows: whole(rows, 'rows') });
  }
  /** Put the cursor at `{ row, column, shape, wide, blink }`; `null` hides it. */
  cursor(cursor) {
    if (cursor === null) return this._edit('Cursor', null);
    return this._edit('Cursor', {
      row: whole(cursor.row, 'row'),
      column: whole(cursor.column, 'column'),
      shape: I.wireEnum('CursorShape', cursor.shape ?? 'block', 'cursor shape'),
      wide: !!cursor.wide,
      blink: cursor.blink === undefined ? true : !!cursor.blink,
    });
  }
  /** Empty the screen; the history stays. */
  clearAll() {
    this._edits.push('"ClearAll"');
    return this;
  }
  clearHistory() {
    this._edits.push('"ClearHistory"');
    return this;
  }
  /** The history, oldest line first: `{ runs: [[text, style]], wrapped }`. */
  replaceHistory(lines) {
    const json = lines.map(({ runs, wrapped }) => {
      const parts = runs.map(([text, style]) => `[${JSON.stringify(String(text))},${styleJson(style)}]`);
      return `{"runs":[${parts.join(',')}],"wrapped":${!!wrapped}}`;
    });
    this._edits.push(`{"ReplaceHistory":[${json.join(',')}]}`);
    return this;
  }
  /** The program's title, said by screen readers with the grid's label. */
  title(title) {
    return this._edit('Title', String(title));
  }
  /** What this frame writes is the user's own typing: it is not announced. */
  echo() {
    this._edits.push('"Echo"');
    return this;
  }
  _edit(name, value) {
    this._edits.push(`{"${name}":${JSON.stringify(value)}}`);
    return this;
  }
}

/** The core's timer of each grid, above the ids of `setTimeout`. */
const FRAME_TIMERS = 2 ** 40;
/** The shortest time from one frame to the next: 60 a second. */
const FRAME_MS = 16;

export const isFrameTimer = (id) => id >= FRAME_TIMERS;

/** The UI has drawn the last frame of a grid. */
export function framesDue(id) {
  I.nodes.get(id - FRAME_TIMERS)?.handle?._drawn?.();
}

/** A handle for a `ui.CellGrid`: it writes to the grid. */
function gridHandle() {
  const handle = I.handle('CellGrid');
  let edits = [];
  let draw = null;
  let busy = false;
  const send = () => {
    const node = handle._node;
    if (!node || busy) return;
    if (draw) {
      const f = draw;
      draw = null;
      I.guard('error while drawing a cell grid', () => f(new CellFrame(edits)));
    }
    if (edits.length === 0) return;
    const json = `{"UpdateCells":{"id":${node.id},"frame":{"edits":[${edits.join(',')}]}}}`;
    edits = [];
    busy = true;
    I.emitRaw(json);
    // It starts when the core has taken the frame: a UI that is behind is
    // sent nothing more until it has caught up.
    I.emit({ StartTimer: { id: FRAME_TIMERS + node.id, ms: FRAME_MS, repeat: false } });
  };
  const due = () => {
    if (handle._node && !busy) I.beforeFlush(handle, send);
  };
  handle.update = (write) => {
    // All of it or, if it throws, nothing.
    const mine = [];
    write(new CellFrame(mine));
    for (const edit of mine) edits.push(edit);
    due();
  };
  handle.requestFrame = (write) => {
    if (typeof write !== 'function') throw new TypeError('requestFrame() expects a function');
    draw = write;
    due();
  };
  handle._drawn = () => {
    busy = false;
    if (draw || edits.length > 0) due();
  };
  const { _attach, _detach } = handle;
  handle._attach = (m) => {
    const same = handle._node === m;
    _attach.call(handle, m);
    if (!same) due();
  };
  handle._detach = (m) => {
    if (handle._node !== m) return;
    _detach.call(handle, m);
    if (busy) I.emit({ StopTimer: { id: FRAME_TIMERS + m.id } });
    busy = false;
    edits = [];
    draw = null;
  };
  return handle;
}

// ---------------------------------------------------------------------------
// Input.

/** What the user did, as `onInput` gets it. */
export function cellInput(input) {
  if (input.Text !== undefined) return { type: 'text', text: input.Text };
  if (input.Paste !== undefined) return { type: 'paste', text: input.Paste };
  if (input.Focus !== undefined) return { type: 'focus', focused: input.Focus };
  if (input.Key) return { type: 'key', ...input.Key };
  const { action, ...at } = input.Pointer;
  const [name, button] = Object.entries(action)[0];
  const held = name === 'Move' ? button.held : button;
  return { type: 'pointer', action: name.toLowerCase(), button: held && held.toLowerCase(), ...at };
}

// ---------------------------------------------------------------------------
// The component.

/**
 * A grid of character cells, written through its handle
 * (`ui.CellGrid.handle()`), which reports what the user types.
 */
export function CellGrid(props = {}, ...children) {
  const given = { ...I.propsOf('CellGrid', props) };
  // Without `onInput` nobody can type in it.
  if (given.mode === undefined && given.onInput === undefined) given.mode = 'readOnly';
  return grid(given, ...children);
}
CellGrid.handle = gridHandle;

/** The generated component, made when it is first used. */
let make = null;
function grid(props, ...children) {
  make ??= I.component('CellGrid');
  return make(props, ...children);
}
