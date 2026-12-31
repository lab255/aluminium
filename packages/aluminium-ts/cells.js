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
/** By variation selector: the characters it gives other `cells` than theirs. */
const selectors = new Map();
/** The Khmer letters that {@link COENG} takes no cell with. */
let subscripts = null;

const ranges = (text) => text.split(',').map((range) => range.split('-').map(Number));

/** The code points in `text`, as a set. */
function codesIn(text) {
  const out = new Set();
  for (const [first, last] of ranges(text)) for (let c = first; c <= last; c++) out.add(c);
  return out;
}

function loadWidths() {
  widths = new Uint8Array(0x10000).fill(1);
  widths.fill(0, 0, 0x20);
  widths.fill(0, 0x7f, 0xa0);
  for (const [text, cells] of [[schema.cellWidths.zero, 0], [schema.cellWidths.wide, 2]]) {
    for (const [first, last] of ranges(text)) {
      if (first < 0x10000) widths.fill(cells, first, last + 1);
      if (last >= 0x10000) astral.push([first, last, cells]);
    }
  }
  astral.sort((a, b) => a[0] - b[0]);
  for (const { selector, cells, of } of schema.cellWidths.selected) selectors.set(selector, { cells, of: codesIn(of) });
  subscripts = codesIn(schema.cellWidths.khmerSubscript);
}

/**
 * How many cells the grid gives `character`: 0 (a mark that joins the one
 * before it, or a control), 1 or 2. A text is one grapheme, a number one
 * code point.
 */
export function cellWidth(character) {
  if (!widths) loadWidths();
  if (typeof character === 'number') return codeWidth(character);
  return character.length === 1 ? widths[character.charCodeAt(0)] : graphemeWidth(character);
}

/**
 * The cells of a grapheme, as the core counts them (`grapheme_width`): the
 * sum of its characters', at most 2, but for the few that another character
 * after them makes wider or narrower.
 */
function graphemeWidth(text) {
  const codes = Array.from(text, (c) => c.codePointAt(0));
  if (codes.some((code) => code < 0x20 || (code >= 0x7f && code < 0xa0))) return 0;
  let sum = 0;
  let vowel = 0; // the Kirat Rai vowel sign this and what comes after make
  for (let i = codes.length - 1; i >= 0; i--) {
    const code = codes[i];
    const selected = selectors.get(codes[i + 1]);
    if (selected?.of.has(code)) sum += selected.cells;
    else if (code === COENG && joinsKhmer(codes, i + 1)) sum -= 1;
    else if (vowel === VOWEL_E && KIRAT_RAI.has(code)) {
      // Signs that make up one vowel share a cell.
      if (code === VOWEL_AI) sum += 1;
      vowel = code === VOWEL_E ? VOWEL_AI : code === VOWEL_AI ? VOWEL_E : 0;
      continue;
    } else if (vowel === VOWEL_AI && code === VOWEL_AA) {
      // As above.
    } else sum += codeWidth(code);
    vowel = code === VOWEL_E || code === VOWEL_AI ? code : 0;
  }
  return Math.min(sum, 2);
}

const VOWEL_AA = 0x16d63;
const VOWEL_E = 0x16d67;
const VOWEL_AI = 0x16d68;
const KIRAT_RAI = new Set([VOWEL_AA, VOWEL_E, VOWEL_AI, 0x16d69]);
/** The Khmer sign that puts the next letter under the one before. */
const COENG = 0x17d2;

/** Whether the letter from `at` on goes under the one before it. */
function joinsKhmer(codes, at) {
  for (let i = at; i < codes.length; i++) {
    const code = codes[i];
    if (subscripts.has(code)) return true;
    const joiner = code === 0x34f || code === 0x200d || (code >= 0x180b && code <= 0x180f && code !== 0x180e);
    const selector = (code >= 0xfe00 && code <= 0xfe0f) || (code >= 0xe0100 && code <= 0xe01ef);
    if (!joiner && !selector) return false;
  }
  return false;
}

function codeWidth(code) {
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
    if (!Number.isInteger(by) || by < -0x8000 || by > 0x7fff) {
      throw new I.ViewError(`by must be a whole number from -32768 to 32767, got ${JSON.stringify(by)}`);
    }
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

/** The core's timer of each grid or list, above the ids of `setTimeout`. */
export const NODE_TIMERS = 2 ** 40;
/** The shortest time from one frame to the next: 60 a second. */
const FRAME_MS = 16;

export const isNodeTimer = (id) => id >= NODE_TIMERS;

/** The UI has drawn the last frame of a grid, or has answered a list. */
export function nodeTimer(id) {
  const m = I.nodes.get(id - NODE_TIMERS);
  if (m?.rows) m.rows.answered();
  else m?.handle?._drawn?.();
}

/** What an edit has to do with the program and not with what is on its screen. */
const OUTLIVES_CLEAR = ['{"Resize":', '{"Title":'];

/** A handle for a `ui.CellGrid`: it writes to the grid. */
function gridHandle() {
  const handle = I.handle('CellGrid');
  let edits = [];
  let draw = null;
  // The flush `draw` was asked for in: it is for a later one.
  let askedIn = 0;
  let busy = false;
  const send = () => {
    const node = handle._node;
    if (!node || busy || (!draw && edits.length === 0)) return;
    const early = draw !== null && askedIn === I.flushTurn();
    if (early && edits.length === 0) return due();
    // From here on: what is asked for while this frame is drawn is for a
    // later one, even when this one turns out to write nothing.
    busy = true;
    if (draw && !early) {
      const f = draw;
      draw = null;
      const mine = [];
      I.guard('error while drawing a cell grid', () => {
        f(new CellFrame(mine));
        // It may have taken the grid away.
        if (handle._node === node) for (const edit of mine) edits.push(edit);
      });
      if (handle._node !== node) return;
    }
    if (edits.length > 0) {
      const json = `{"UpdateCells":{"id":${node.id},"frame":{"edits":[${edits.join(',')}]}}}`;
      edits = [];
      try {
        I.emitRaw(json);
      } catch (e) {
        busy = false;
        throw e;
      }
    }
    // It starts when the core has taken the frame: a UI that is behind is
    // sent nothing more until it has caught up. Apart from the frame, so
    // that a batch the core refuses cannot take it along.
    I.emitApart({ StartTimer: { id: NODE_TIMERS + node.id, ms: FRAME_MS, repeat: false } });
  };
  const due = () => {
    if (handle._node && !busy) I.beforeFlush(handle, send);
  };
  handle.update = (write) => {
    // All of it or, if it throws, nothing.
    const mine = [];
    write(new CellFrame(mine));
    I.actOn('CellGridHandle.update()', handle._by, () => {
      if (handle._over) return;
      for (const edit of mine) edits.push(edit);
      due();
    });
  };
  handle.requestFrame = (write) => {
    if (typeof write !== 'function') throw new TypeError('requestFrame() expects a function');
    I.actOn('CellGridHandle.requestFrame()', handle._by, () => {
      if (handle._over) return;
      draw = write;
      askedIn = I.flushTurn();
      due();
    });
  };
  handle._drawn = () => {
    busy = false;
    if (draw || edits.length > 0) due();
  };
  // The user emptied the grid: what was written for the screen before that
  // is not shown any more.
  handle._cleared = () => {
    draw = null;
    edits = edits.filter((edit) => OUTLIVES_CLEAR.some((name) => edit.startsWith(name)));
    // The last frame may have reached the grid after that.
    if (busy) edits.push('"ClearAll"', '"ClearHistory"');
  };
  // The same component has another node, which is empty. The core tells the app the
  // size of a grid that fits its frame, but not one that the app has set.
  let shown = false;
  const emptied = (m) =>
    I.beforeFlush(m, () => {
      if (handle._node !== m) return;
      const [columns, rows] = ['columns', 'rows'].map((name) => {
        const value = m.view.values.get(name);
        return Math.trunc((I.isReactive(value) ? I.read(value) : value) ?? 0);
      });
      if (columns >= 1 && rows >= 1) m.view.user.get('CellsResized')?.({ columns, rows });
    });
  const { _attach, _detach, _end } = handle;
  handle._attach = (m) => {
    const same = handle._node === m;
    _attach.call(handle, m);
    if (same) return;
    due();
    if (shown && handle._stays) emptied(m);
    shown = true;
  };
  handle._detach = (m) => {
    if (handle._node !== m) return;
    _detach.call(handle, m);
    if (busy) I.emitApart({ StopTimer: { id: NODE_TIMERS + m.id } });
    busy = false;
    edits = [];
    // Where the same component is made anew, a program that draws each frame
    // as the last one is drawn goes on.
    if (!handle._stays) draw = null;
  };
  handle._end = () => {
    _end.call(handle);
    edits = [];
    draw = null;
  };
  return I.dev()?.remembers(handle) ?? handle;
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
  if (given.onInput === undefined) {
    const { mode } = given;
    const settled = (v) => (v === undefined || v === null || v === 'auto' ? 'readOnly' : v);
    given.mode = I.isReactive(mode) ? () => settled(I.read(mode)) : settled(mode);
  }
  const view = grid(given, ...children);
  return given.handle ? tellsHandle(view) : view;
}

/** The grid `view`, which has a handle, or may have one later. */
export function tellsHandle(view) {
  view.adapter = clears;
  return view;
}

/** Tells a grid's handle that the user chose Clear, before the app hears of it. */
const clears = {
  mask: () => schema.eventMask.CELLS,
  configure() {},
  event(m, event) {
    if (event === 'CellsCleared') m.handle?._cleared?.();
    return false;
  },
  forget() {},
};
CellGrid.handle = gridHandle;

/** The generated component, made when it is first used. */
let make = null;
function grid(props, ...children) {
  make ??= I.component('CellGrid');
  return make(props, ...children);
}
