// Calculator: a four-function calculator behind a keypad that fills the
// window. The twin of examples/calc-rs.
//
// The whole calculator is a classic immediate-execution state machine
// (entry, accumulator, pending operator, just-evaluated flag) held as plain
// data in ONE signal; plain functions implement every key, and the keypad
// only dispatches labels to them. The keys are drawn in the themed tier
// (`controlStyle: 'themed'`), whose buttons stretch: five rows share the
// height the display leaves and four keys share each row's width.
//
// Run natively:            cargo run -p alu -- run examples/calc.ts
// Validate without a GUI:  cargo run -p alu -- run examples/calc.ts --headless

import { run, signal, ui } from '@able.online/aluminium';

// ---- State machine ------------------------------------------------------

/** Maximum characters in one typed entry — keeps the display in bounds. */
const MAX_ENTRY = 14;

type Op = '+' | '−' | '×' | '÷';

/** The whole calculator as plain (JSON-serializable) data in one signal. */
interface Calc {
  /** Characters typed since the last operator/`=`; empty shows `acc`. */
  entry: string;
  /** The running result — the left operand of `pending`. */
  acc: number;
  /** Operator waiting for its right-hand side. */
  pending: Op | null;
  /** Last applied operation, so `=` can repeat it. */
  last: { op: Op; operand: number } | null;
  /** Set by `=`: the next digit starts fresh, an operator chains. */
  justEvaluated: boolean;
  /** Division by zero happened; shows "Error" until C or a digit. */
  error: boolean;
}

const initial = (): Calc => ({
  entry: '',
  acc: 0,
  pending: null,
  last: null,
  justEvaluated: false,
  error: false,
});

/** Dispatch one key press; returns the next state. */
function press(prev: Calc, key: string): Calc {
  const c: Calc = { ...prev }; // the helpers below mutate this fresh copy
  switch (key) {
    case 'C':
      return initial();
    case '±':
      negate(c);
      break;
    case '%':
      percent(c);
      break;
    case '⌫':
      backspace(c);
      break;
    case '=':
      equals(c);
      break;
    case '+':
    case '−':
    case '×':
    case '÷':
      operator(c, key);
      break;
    case '.':
      dot(c);
      break;
    default:
      digit(c, key);
      break;
  }
  return c;
}

function digit(c: Calc, d: string) {
  // A digit after "Error" or right after `=` starts a fresh calculation.
  if (c.error || c.justEvaluated) Object.assign(c, initial());
  // `%` can leave a formatted exponential result ("1.000000e-14") in the
  // entry; appending would edit its exponent, so such entries are frozen.
  if (c.entry.includes('e')) return;
  // "0" (or "-0") is a placeholder: the first real digit replaces it.
  if (c.entry === '0' || c.entry === '-0') c.entry = c.entry.slice(0, -1);
  if (c.entry.length < MAX_ENTRY) c.entry += d;
}

function dot(c: Calc) {
  if (c.error || c.justEvaluated) Object.assign(c, initial());
  if (c.entry.includes('e')) return; // exponential `%` results are frozen
  if (c.entry === '') c.entry = '0'; // ".5" is typed as "0.5"
  if (!c.entry.includes('.') && c.entry.length < MAX_ENTRY) c.entry += '.';
}

// Immediate execution: an operator first folds the typed entry into the
// accumulator through any pending operator, then waits for the next
// operand. With nothing typed it just replaces the pending operator.
function operator(c: Calc, op: Op) {
  if (c.error) return;
  c.justEvaluated = false; // an operator after `=` chains from the result
  if (c.entry !== '') {
    const v = parse(c.entry);
    const folded = c.pending === null ? v : applyOp(c.pending, c.acc, v);
    if (folded === null) return fail(c);
    c.acc = folded;
    c.entry = '';
  }
  c.pending = op;
}

// `=` applies the pending operator and remembers it, so pressing `=` again
// repeats the same operation on the result.
function equals(c: Calc) {
  if (c.error) return;
  let result: number | null;
  if (c.pending !== null) {
    const v = operand(c);
    c.last = { op: c.pending, operand: v };
    result = applyOp(c.pending, c.acc, v);
  } else if (c.last !== null) {
    result = applyOp(c.last.op, operand(c), c.last.operand);
  } else {
    result = operand(c); // bare `=` just commits the entry
  }
  if (result === null) return fail(c);
  c.acc = result;
  c.entry = '';
  c.pending = null;
  c.justEvaluated = true;
}

// `±` toggles the sign of whatever is showing: the entry string while
// typing (so "12." keeps its dot), otherwise the accumulator.
function negate(c: Calc) {
  if (c.error) return;
  if (c.entry === '') c.acc = -c.acc;
  else if (c.entry.startsWith('-')) c.entry = c.entry.slice(1);
  else c.entry = '-' + c.entry;
}

/** `%` divides whatever is showing by 100. */
function percent(c: Calc) {
  if (c.error) return;
  if (c.entry === '') c.acc /= 100;
  else c.entry = formatNum(parse(c.entry) / 100);
}

// `⌫` deletes the last typed character. Results (right after `=`) can't be
// edited, and an empty entry has nothing to delete.
function backspace(c: Calc) {
  if (c.error || c.justEvaluated) return;
  c.entry = c.entry.slice(0, -1);
  if (c.entry === '-') c.entry = ''; // a bare sign is not a number
}

/** The right-hand value for `=`: the typed entry, or the accumulator when
 * nothing has been typed (so `5 + =` gives 10, like a desk calculator). */
const operand = (c: Calc): number => (c.entry === '' ? c.acc : parse(c.entry));

function parse(entry: string): number {
  const v = parseFloat(entry);
  return Number.isFinite(v) ? v : 0;
}

/** Apply an operator; `null` signals an unrepresentable result (division
 * by zero, overflow to infinity). */
function applyOp(op: Op, a: number, b: number): number | null {
  let r: number;
  switch (op) {
    case '+':
      r = a + b;
      break;
    case '−':
      r = a - b;
      break;
    case '×':
      r = a * b;
      break;
    case '÷':
      if (b === 0) return null;
      r = a / b;
      break;
  }
  return Number.isFinite(r) ? r : null;
}

/** Enter the error state: everything resets, the display shows "Error",
 * and the next digit press starts fresh. */
function fail(c: Calc) {
  Object.assign(c, initial(), { error: true });
}

/** What the display shows: the entry being typed, or the accumulator. */
function display(c: Calc): string {
  if (c.error) return 'Error';
  return c.entry === '' ? formatNum(c.acc) : c.entry;
}

/** The operation waiting for its right-hand side ("12 ×"), shown above the
 * display; empty when there is none. */
function pending(c: Calc): string {
  return c.error || c.pending === null ? '' : `${formatNum(c.acc)} ${c.pending}`;
}

/** Format a result: round to 12 significant digits so binary float noise
 * (0.1 + 0.2) never reaches the display, print in plain decimal without
 * trailing ".0" noise (exactly like Rust's `f64` `Display`), and fall
 * back to exponential when the plain form would overflow the display. */
function formatNum(v: number): string {
  if (!Number.isFinite(v)) return 'Error';
  if (Object.is(v, -0)) return '-0'; // toPrecision drops the sign of -0
  const rounded = parseFloat(v.toPrecision(12));
  const plain = toPlainDecimal(rounded);
  if (plain.length > MAX_ENTRY) return rounded.toExponential(6).replace('e+', 'e');
  return plain;
}

/** `String(n)` switches to scientific notation below 1e-6 and at 1e21;
 * Rust's `f64` `Display` never does. Expand such forms to plain decimal
 * so both implementations render identically. */
function toPlainDecimal(v: number): string {
  const s = String(v);
  const e = s.indexOf('e');
  if (e === -1) return s;
  let mantissa = s.slice(0, e);
  const exp = parseInt(s.slice(e + 1), 10);
  let sign = '';
  if (mantissa.startsWith('-')) {
    sign = '-';
    mantissa = mantissa.slice(1);
  }
  const dot = mantissa.indexOf('.');
  const digits = dot === -1 ? mantissa : mantissa.slice(0, dot) + mantissa.slice(dot + 1);
  const intLen = (dot === -1 ? mantissa.length : dot) + exp;
  if (intLen <= 0) return sign + '0.' + '0'.repeat(-intLen) + digits;
  if (intLen >= digits.length) return sign + digits + '0'.repeat(intLen - digits.length);
  return sign + digits.slice(0, intLen) + '.' + digits.slice(intLen);
}

// ---- UI -----------------------------------------------------------------

/** The keyboard, row by row; every button dispatches its label to `press`. */
const KEYS = [
  ['C', '±', '%', '÷'],
  ['7', '8', '9', '×'],
  ['4', '5', '6', '−'],
  ['1', '2', '3', '+'],
  ['0', '.', '⌫', '='],
];

/** The operators, drawn prominent. */
const OPERATORS = '÷×−+=';

run({ title: 'Calculator', width: 300, height: 420, minWidth: 260, minHeight: 380 }, () => {
  // All state in one signal: every key press is a pure state transition,
  // and the display follows whatever the state says.
  const calc = signal(initial());

  const key = (label: string) =>
    ui.Button({
      label,
      controlStyle: 'themed',
      buttonStyle: OPERATORS.includes(label) ? 'prominent' : 'bordered',
      onInvoke: () => calc.update((c) => press(c, label)),
      testId: `key-${label}`,
      // No width of its own, so the keys share the row equally whatever
      // their labels' widths.
      width: 0,
      grow: true,
    });

  return ui.Page({},
    ui.VStack({ gap: 'related' },
      ui.Text({
        text: () => pending(calc.get()),
        color: 'secondaryLabel',
        align: 'end',
        a11yHidden: true,
        testId: 'pending',
      }),
      ui.Text({
        text: () => display(calc.get()),
        role: 'largeTitle',
        align: 'end',
        a11yLabel: 'Display',
        testId: 'display',
      }),
    ),
    ui.VStack({ grow: true, controlSize: 'large' },
      ...KEYS.map((row) => ui.HStack({ grow: true, align: 'stretch' }, ...row.map(key))),
    ),
  );
});
