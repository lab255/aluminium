// aluminium — the built-in module served to TypeScript/JavaScript apps by
// `alu run`. This file is embedded into the binary (see crates/aluminium-js)
// and executed on QuickJS, so it is plain modern JavaScript — no TS syntax.
//
// The `__alu_*` host functions are installed on globalThis by the Rust
// runtime. Signals live on the Rust side as real aluminium-core signals
// (JSON-encoded values), so reads inside effects, dynamic props, and Dyn
// builders participate in the core's dependency tracking automatically.

/** JSON-encode a value for the host boundary. `undefined` becomes `null`. */
function enc(v) {
  const j = JSON.stringify(v);
  return j === undefined ? 'null' : j;
}

/** A reactive value backed by a Rust signal. */
class Signal {
  constructor(id) {
    this._id = id;
  }
  /** Read the value; inside an effect/computed/Dyn this subscribes it. */
  get() {
    return JSON.parse(__alu_signal_get(this._id));
  }
  /** Replace the value and notify subscribers. */
  set(v) {
    __alu_signal_set(this._id, enc(v));
  }
  /** Replace the value with `f(current)`. */
  update(f) {
    this.set(f(this.get()));
  }
}

/** Create a reactive value. Values cross the boundary as JSON. */
export function signal(initial) {
  return new Signal(__alu_signal_new(enc(initial)));
}

/**
 * Run `f` once now and again whenever any signal it read changes.
 * Exceptions thrown by `f` are printed to stderr and do not stop the app.
 */
export function effect(f) {
  __alu_effect(f);
}

/** Group several writes; subscribers run once, after `f` returns. */
export function batch(f) {
  __alu_batch(f);
}

/**
 * A derived value with an equality cutoff: dependents re-run only when the
 * (JSON-encoded) result actually changes, not on every input change.
 */
export function computed(f) {
  const out = signal(undefined);
  let last;
  effect(() => {
    const j = enc(f());
    if (j !== last) {
      last = j;
      __alu_signal_set(out._id, j);
    }
  });
  return { get: () => out.get() };
}

/**
 * The window's content size as a reactive `{ get(): {width, height} }`.
 * Call it while building UI (inside the `run` root or a `Dyn` builder) and
 * keep the returned handle; `get()` can then be used anywhere reactive.
 */
export function useWindowSize() {
  const h = __alu_use_window_size();
  return { get: () => JSON.parse(__alu_signal_get(h)) };
}

/**
 * The window's breakpoint ('compact' | 'medium' | 'expanded') with a change
 * cutoff: pixel-by-pixel resizes never re-run dependents. Call while
 * building UI, like `useWindowSize`.
 */
export function useBreakpoint() {
  const h = __alu_use_breakpoint();
  return { get: () => JSON.parse(__alu_signal_get(h)) };
}

// ---------------------------------------------------------------------------
// View builders. A view is a plain descriptor object the Rust runtime walks
// into aluminium-core view builders; the chainable methods just record style,
// props, and handlers.

class V {
  constructor(kind) {
    this.kind = kind;
    this.style = {};
    this.props = {};
    // `on` holds the composed handlers the Rust walker reads. User
    // handlers and bind() writebacks are tracked separately so setting
    // one never clobbers the other, whatever the call order.
    this.on = {};
    this._user = {};
    this._writeback = {};
  }

  /**
   * Rebuild the composed handler for `slot` from the latest user handler
   * and the bind() writeback. The signal write runs first, then the user
   * handler — so a handler that reads the bound signal sees the new value
   * (identical to the Rust core's order).
   */
  _compose(slot) {
    const user = this._user[slot];
    const writeback = this._writeback[slot];
    if (user && writeback) {
      this.on[slot] = (v) => { writeback(v); user(v); };
    } else {
      this.on[slot] = user || writeback;
    }
  }

  // ---- layout ---------------------------------------------------------
  padding(p) { this.style.padding = p; return this; }
  margin(m) { this.style.margin = m; return this; }
  gap(g) { this.style.gap = g; return this; }
  width(n) { this.style.width = n; return this; }
  height(n) { this.style.height = n; return this; }
  minWidth(n) { this.style.minWidth = n; return this; }
  minHeight(n) { this.style.minHeight = n; return this; }
  maxWidth(n) { this.style.maxWidth = n; return this; }
  maxHeight(n) { this.style.maxHeight = n; return this; }
  grow() { this.style.grow = true; return this; }
  align(a) { this.style.align = a; return this; }
  justify(j) { this.style.justify = j; return this; }
  alignSelf(a) { this.style.alignSelf = a; return this; }

  // ---- text -----------------------------------------------------------
  fontSize(n) { this.style.fontSize = n; return this; }
  bold() { this.style.bold = true; return this; }
  color(hex) { this.style.color = hex; return this; }
  wrap() { this.style.wrap = true; return this; }
  textAlign(a) { this.style.textAlign = a; return this; }

  // ---- widget props ---------------------------------------------------
  placeholder(s) { this.props.placeholder = s; return this; }
  checked(f) { this.props.checked = f; return this; }
  value(f) { this.props.value = f; return this; }
  enabled(f) { this.props.enabled = f; return this; }
  text(f) { this.props.text = f; return this; }
  fit(mode) { this.props.fit = mode; return this; }
  range(min, max) { this.min = min; this.max = max; return this; }
  indeterminate(f) { this.props.indeterminate = f; return this; }
  selected(f) { this.props.selected = f; return this; }
  step(n) { this.props.step = n; return this; }

  /**
   * Two-way binding. TextInput/TextArea ↔ Signal<string>, Checkbox/Switch ↔
   * Signal<boolean>, Slider/NumberInput ↔ Signal<number>, Select/RadioGroup
   * ↔ Signal<number> (the selected index). The widget shows the signal's
   * value and user edits write back to it. The writeback composes with
   * onInput/onToggle/onChange/onSelect in either call order: the signal is
   * updated first, then the handler runs, so the handler sees the new value.
   */
  bind(sig) {
    if (this.kind === 'textInput') {
      this.props.value = () => sig.get();
      this._writeback.input = (t) => sig.set(t);
      this._compose('input');
    } else if (this.kind === 'textArea') {
      this.props.text = () => sig.get();
      this._writeback.input = (t) => sig.set(t);
      this._compose('input');
    } else if (this.kind === 'checkbox' || this.kind === 'switch') {
      this.props.checked = () => sig.get();
      this._writeback.toggle = (v) => sig.set(v);
      this._compose('toggle');
    } else if (this.kind === 'slider' || this.kind === 'numberInput') {
      this.props.value = () => sig.get();
      this._writeback.change = (v) => sig.set(v);
      this._compose('change');
    } else if (this.kind === 'select' || this.kind === 'radioGroup') {
      this.props.selected = () => sig.get();
      this._writeback.select = (i) => sig.set(i);
      this._compose('select');
    } else {
      throw new TypeError(`bind() is not supported on ${this.kind}`);
    }
    return this;
  }

  // ---- handlers -------------------------------------------------------
  onClick(f) { this.on.click = f; return this; }
  onInput(f) { this._user.input = f; this._compose('input'); return this; }
  onSubmit(f) { this.on.submit = f; return this; }
  onToggle(f) { this._user.toggle = f; this._compose('toggle'); return this; }
  onChange(f) { this._user.change = f; this._compose('change'); return this; }
  onSelect(f) { this._user.select = f; this._compose('select'); return this; }
}

/** Vertical stack. Children may be views or bare strings (become Text). */
export function Column(...children) {
  const v = new V('column');
  v.children = children;
  return v;
}

/** Horizontal stack. Children may be views or bare strings (become Text). */
export function Row(...children) {
  const v = new V('row');
  v.children = children;
  return v;
}

/** Static text, or reactive text when given a `() => string` closure. */
export function Text(text) {
  const v = new V('text');
  v.text = text;
  return v;
}

/** Push button. The label may be a string or a reactive `() => string`. */
export function Button(label) {
  const v = new V('button');
  v.text = label;
  return v;
}

/** Single-line text entry. Pair with `.bind(signal)` or `.onInput(f)`. */
export function TextInput() {
  return new V('textInput');
}

/** Checkbox with a built-in label. */
export function Checkbox(label) {
  const v = new V('checkbox');
  v.text = label;
  return v;
}

/** Horizontal slider over `[min, max]`. */
export function Slider(min, max) {
  const v = new V('slider');
  v.min = min;
  v.max = max;
  return v;
}

/** Multi-line text entry. Pair with `.bind(signal)` or `.onInput(f)`. */
export function TextArea() {
  return new V('textArea');
}

/**
 * Image loaded from a file path (absolute, or relative to the process
 * working directory). The path may be a string or a reactive
 * `() => string`. A path that fails to load renders as empty.
 */
export function Image(src) {
  const v = new V('image');
  v.src = src;
  return v;
}

/** Horizontal progress bar, determinate over `[0, 1]` by default. */
export function ProgressBar() {
  return new V('progressBar');
}

/**
 * Drop-down of exclusive options. `items` may be a string array or a
 * reactive `() => string[]`; when the list shrinks under the current
 * selection, the selection clamps to the last item without firing
 * `onSelect`.
 */
export function Select(items) {
  const v = new V('select');
  v.items = items;
  return v;
}

/** Bare on/off toggle switch, with no built-in label. */
export function Switch() {
  return new V('switch');
}

/**
 * Vertical stack of mutually exclusive radio buttons — one logical widget.
 * `items` may be a string array or a reactive `() => string[]`; when the
 * list shrinks under the current selection, the selection clamps to the
 * last item without firing `onSelect`.
 */
export function RadioGroup(items) {
  const v = new V('radioGroup');
  v.items = items;
  return v;
}

/**
 * Editable numeric field with increment/decrement arrows (a spin box) over
 * `[min, max]`. Arrow clicks step the value by `.step(n)` (default 1);
 * typed edits commit on Enter or focus loss (unparseable input reverts
 * silently). Committed values are clamped to the range.
 */
export function NumberInput(min, max) {
  const v = new V('numberInput');
  v.min = min;
  v.max = max;
  return v;
}

/**
 * Thin separator line: 1pt thick along the parent stack's main axis and
 * stretched across the cross axis (full width in a Column, full height in
 * a Row).
 */
export function Divider() {
  return new V('divider');
}

/** Vertical scrolling viewport around one content view. */
export function Scroll(content) {
  const v = new V('scroll');
  v.content = content;
  return v;
}

/** Flexible empty space that expands to fill the parent's main axis. */
export function Spacer() {
  return new V('spacer');
}

/** Fixed-size empty space (logical points). */
export function FixedSpacer(size) {
  const v = new V('spacer');
  v.size = size;
  return v;
}

/**
 * A reactive subtree: `builder` re-runs when signals it reads change, and
 * the previous subtree (widgets, effects, signals created inside) is torn
 * down and rebuilt. Keep long-lived state *outside* the builder.
 */
export function Dyn(builder) {
  const v = new V('dyn');
  v.builder = builder;
  return v;
}

/** Conditionally mount a view. Sugar over `Dyn`. */
export function Show(cond, view) {
  return Dyn(() => (cond() ? view() : Column()));
}

/**
 * One view per item of a reactive list, stacked vertically. The whole list
 * re-renders when `items()` changes. Sugar over `Dyn`.
 */
export function List(items, render) {
  return Dyn(() => Column(...items().map((item, i) => render(item, i))));
}

/**
 * Declare the app's window and start it. `root` builds the window's UI; it
 * runs once at startup inside the window's reactive scope. Call at module
 * top level — calling after startup throws.
 */
export function run(options, root) {
  __alu_run(options, root);
}
