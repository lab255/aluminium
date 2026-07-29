// Type definitions for the built-in `aluminium` module.
//
// The module itself is embedded in the `alu` binary (see index.js); these
// declarations exist for editor support and `tsc --noEmit` type checking.
// Map the module name here in your tsconfig:
//
//   "paths": { "aluminium": ["path/to/packages/aluminium-ts/index.d.ts"] }

/**
 * A reactive value. Reading it inside `effect`, `computed`, a `Dyn` builder,
 * or any reactive closure (dynamic `Text`, `enabled`, …) subscribes that
 * closure, so it re-runs when the value changes.
 *
 * Values cross the JS ↔ native boundary as JSON, so they must be
 * JSON-serializable (plain objects, arrays, strings, numbers, booleans).
 */
export interface Signal<T> {
  /** Read the current value (and subscribe the current reactive closure). */
  get(): T;
  /** Replace the value and notify subscribers. */
  set(v: T): void;
  /** Replace the value with `f(current)`. */
  update(f: (v: T) => T): void;
}

/** A derived read-only reactive value. See {@link computed}. */
export interface ReadonlySignal<T> {
  /** Read the current value (and subscribe the current reactive closure). */
  get(): T;
}

/** Create a reactive value holding `initial`. */
export function signal<T>(initial: T): Signal<T>;

/**
 * A derived value that recomputes when its inputs change, with an equality
 * cutoff: dependents re-run only when the result actually changes.
 *
 * ```ts
 * const remaining = computed(() => todos.get().filter(t => !t.done).length);
 * ```
 */
export function computed<T>(f: () => T): ReadonlySignal<T>;

/**
 * Run `f` once now and again whenever any signal it read changes.
 * Exceptions thrown by `f` are printed to stderr and do not stop the app.
 */
export function effect(f: () => void): void;

/**
 * Group several signal writes; subscribers run once, after `f` returns.
 * Event handlers are batched automatically.
 */
export function batch(f: () => void): void;

/** Cross-axis alignment (flexbox `align-items` / `align-self`). */
export type Alignment = 'start' | 'center' | 'end' | 'stretch';

/** Main-axis distribution (flexbox `justify-content`). */
export type Justification =
  | 'start'
  | 'center'
  | 'end'
  | 'space-between'
  | 'space-around'
  | 'space-evenly';

/** Horizontal text alignment within a label's frame. */
export type TextAlignment = 'start' | 'center' | 'end';

/**
 * How an `Image` scales into its frame: `contain` letterboxes (aspect
 * preserved, whole image visible), `cover` crops (aspect preserved, frame
 * filled), `stretch` fills both axes independently.
 */
export type ImageFit = 'contain' | 'cover' | 'stretch';

/** A view child: a view builder, or a bare string (becomes `Text`). */
export type Child = V | string;

/**
 * A view builder. All methods mutate the builder and return it, so calls
 * chain: `Text('hi').fontSize(20).bold()`.
 *
 * Layout is flexbox, computed identically on every platform. Not every
 * method affects every widget (e.g. `wrap()` only applies to `Text`);
 * inapplicable settings are ignored.
 */
export interface V {
  // ---- layout ---------------------------------------------------------
  /** Padding on all edges, or `[horizontal, vertical]`. Logical points. */
  padding(p: number | [number, number]): this;
  /** Margin on all edges, or `[horizontal, vertical]`. Logical points. */
  margin(m: number | [number, number]): this;
  /** Gap between children (containers only), logical points. */
  gap(g: number): this;
  /** Fixed width in logical points. */
  width(n: number): this;
  /** Fixed height in logical points. */
  height(n: number): this;
  minWidth(n: number): this;
  minHeight(n: number): this;
  maxWidth(n: number): this;
  maxHeight(n: number): this;
  /** Grow to fill available space along the parent's main axis. */
  grow(): this;
  /** Cross-axis alignment of children (containers only). */
  align(a: Alignment): this;
  /** Main-axis distribution of children (containers only). */
  justify(j: Justification): this;
  /** Cross-axis self-alignment, overriding the parent's `align`. */
  alignSelf(a: Alignment): this;

  // ---- text -----------------------------------------------------------
  /**
   * Font size in logical points (Text, Button, TextInput, TextArea,
   * Checkbox, RadioGroup, NumberInput; sizes layout elsewhere).
   */
  fontSize(n: number): this;
  /** Bold text (Text). */
  bold(): this;
  /** Text color as `'#rrggbb'` (Text). */
  color(hex: string): this;
  /** Allow wrapping onto multiple lines (Text). */
  wrap(): this;
  /** Horizontal text alignment within the frame (Text). */
  textAlign(a: TextAlignment): this;

  // ---- widget props ---------------------------------------------------
  /** Placeholder text (TextInput). */
  placeholder(s: string): this;
  /** Reactive checked state (Checkbox, Switch). */
  checked(f: () => boolean): this;
  /**
   * Reactive value: `() => string` for TextInput, `() => number` for
   * Slider, ProgressBar, and NumberInput.
   */
  value(f: () => string | number): this;
  /**
   * Reactively enable/disable (Button, TextInput, TextArea, Checkbox,
   * Slider, Select, Switch, RadioGroup, NumberInput).
   */
  enabled(f: () => boolean): this;
  /** Reactive text content (TextArea; one-way — pair with `onInput`). */
  text(f: () => string): this;
  /** How the image scales into its frame (Image; default `'contain'`). */
  fit(mode: ImageFit): this;
  /** Change the value range (ProgressBar; the default is `[0, 1]`). */
  range(min: number, max: number): this;
  /**
   * Reactively switch the platform's indeterminate animation on or off
   * (ProgressBar). While indeterminate, the value is ignored.
   */
  indeterminate(f: () => boolean): this;
  /**
   * Reactive selected index (Select, RadioGroup; one-way — pair with
   * `onSelect`). Out-of-range indices clamp to the item count.
   */
  selected(f: () => number): this;
  /** Arrow-click increment (NumberInput; the default is 1). */
  step(n: number): this;

  /**
   * Two-way binding: the widget shows the signal's value and user edits
   * write back to it. `TextInput.bind(Signal<string>)`,
   * `TextArea.bind(Signal<string>)`, `Checkbox.bind(Signal<boolean>)`,
   * `Switch.bind(Signal<boolean>)`, `Slider.bind(Signal<number>)`,
   * `NumberInput.bind(Signal<number>)`, `Select.bind(Signal<number>)` and
   * `RadioGroup.bind(Signal<number>)` (the selected index).
   *
   * Composes with `onInput`/`onToggle`/`onChange`/`onSelect` in either
   * call order: the signal is updated first, then the handler runs (so
   * reading the bound signal inside the handler sees the new value).
   */
  bind(sig: Signal<string> | Signal<boolean> | Signal<number>): this;

  // ---- handlers -------------------------------------------------------
  /** Button activated (mouse or keyboard). */
  onClick(f: () => void): this;
  /** After every user edit, with the full new text (TextInput, TextArea). */
  onInput(f: (text: string) => void): this;
  /** Enter pressed in a TextInput. */
  onSubmit(f: () => void): this;
  /** User toggled a Checkbox or flipped a Switch; `v` is the new state. */
  onToggle(f: (v: boolean) => void): this;
  /**
   * User moved a Slider (fires continuously during drag) or committed a
   * NumberInput value (arrow click, or a typed edit committed by
   * Enter/focus loss, already clamped to the range).
   */
  onChange(f: (v: number) => void): this;
  /**
   * User picked an option in a Select or RadioGroup, with its index.
   * Programmatic changes (including selection clamps) never fire this.
   */
  onSelect(f: (index: number) => void): this;
}

/** Vertical stack. Bare strings become `Text`. */
export function Column(...children: Child[]): V;
/** Horizontal stack. Bare strings become `Text`. */
export function Row(...children: Child[]): V;
/** Static text, or reactive text from a `() => string` closure. */
export function Text(text: string | (() => string)): V;
/** Push button. The label may be a string or a reactive `() => string`. */
export function Button(label: string | (() => string)): V;
/** Single-line text entry. Pair with `.bind(signal)` or `.onInput(f)`. */
export function TextInput(): V;
/** Checkbox with a built-in label. */
export function Checkbox(label: string): V;
/** Horizontal slider over `[min, max]`. */
export function Slider(min: number, max: number): V;
/** Multi-line text entry. Pair with `.bind(signal)` or `.onInput(f)`. */
export function TextArea(): V;
/**
 * Image loaded from a file path (absolute, or relative to the process
 * working directory), static or reactive. A path that fails to load
 * renders as empty. Images have no intrinsic layout size — give them an
 * explicit `width()`/`height()` (the default is 100×100).
 */
export function Image(src: string | (() => string)): V;
/** Horizontal progress bar, determinate over `[0, 1]` by default. */
export function ProgressBar(): V;
/**
 * Drop-down of exclusive options, from a static string array or a reactive
 * `() => string[]`. When the list shrinks under the current selection, the
 * selection clamps to the last item without firing `onSelect`.
 */
export function Select(items: string[] | (() => string[])): V;
/** Bare on/off toggle switch, with no built-in label. */
export function Switch(): V;
/**
 * Vertical stack of mutually exclusive radio buttons — one logical widget,
 * from a static string array or a reactive `() => string[]`. When the list
 * shrinks under the current selection, the selection clamps to the last
 * item without firing `onSelect`.
 */
export function RadioGroup(items: string[] | (() => string[])): V;
/**
 * Editable numeric field with increment/decrement arrows (a spin box) over
 * `[min, max]`. Arrow clicks step the value by `step()` (default 1); typed
 * edits commit on Enter or focus loss (unparseable input reverts
 * silently). Committed values are clamped to the range.
 */
export function NumberInput(min: number, max: number): V;
/**
 * Thin separator line: 1pt thick along the parent stack's main axis and
 * stretched across the cross axis (full width in a `Column`, full height
 * in a `Row`).
 */
export function Divider(): V;
/** Vertical scrolling viewport around one content view. */
export function Scroll(content: Child): V;
/** Flexible empty space that expands along the parent's main axis. */
export function Spacer(): V;
/** Fixed-size empty space (logical points). */
export function FixedSpacer(size: number): V;
/**
 * A reactive subtree: `builder` re-runs when signals it reads change, and
 * the previous subtree (widgets, effects, signals created inside it) is
 * torn down and rebuilt. Keep long-lived state *outside* the builder.
 */
export function Dyn(builder: () => Child): V;
/** Conditionally mount a view. Sugar over `Dyn`. */
export function Show(cond: () => boolean, view: () => Child): V;
/**
 * One view per item of a reactive list, stacked vertically. The whole list
 * re-renders when `items()` changes. Sugar over `Dyn`.
 */
export function List<T>(items: () => T[], render: (item: T, index: number) => Child): V;

/**
 * The window's content size as a reactive value. Call while building UI
 * (inside the `run` root or a `Dyn` builder) and keep the handle; `get()`
 * then works in any reactive closure.
 */
export function useWindowSize(): ReadonlySignal<{ width: number; height: number }>;

/**
 * The window's size class with a change cutoff: dependents re-run when the
 * breakpoint changes, not on every resize pixel. Thresholds: compact
 * < 600 pt ≤ medium < 1000 pt ≤ expanded. Call while building UI.
 */
export function useBreakpoint(): ReadonlySignal<'compact' | 'medium' | 'expanded'>;

/** Options for {@link run}. Sizes are content-area logical points. */
export interface RunOptions {
  /** Window title (required). */
  title: string;
  /** Initial content width. Default 480. */
  width?: number;
  /** Initial content height. Default 360. */
  height?: number;
  /** Minimum content width. Default 200. */
  minWidth?: number;
  /** Minimum content height. Default 150. */
  minHeight?: number;
}

/**
 * Declare the app's window and start it. `root` builds the window's UI; it
 * runs once at startup inside the window's reactive scope. Call `run` at
 * module top level — the runtime starts the platform event loop after the
 * module finishes evaluating, and calling `run` after startup (from a
 * handler or effect) throws.
 */
export function run(options: RunOptions, root: () => Child): void;
