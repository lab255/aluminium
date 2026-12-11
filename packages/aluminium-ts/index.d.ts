// Type definitions for the built-in `aluminium` module.
//
// The module itself is embedded in the `alu` binary (see index.js); these
// declarations exist for editor support and `tsc --noEmit` type checking.
// Map the module name here in your tsconfig:
//
//   "paths": { "aluminium": ["path/to/packages/aluminium-ts/index.d.ts"] }
//
// The runtime globals `alu run` provides (`console`, `setTimeout`, …) are
// declared separately in globals.d.ts, so they never clash with the DOM or
// Node declarations of the same names; add that file to your tsconfig's
// `include` when targeting `alu run` alone.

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

declare const viewBrand: unique symbol;

/**
 * Any view. Only the factories below create views; every builder type
 * extends this one.
 */
export interface View {
  /** @internal Type-level brand; not a runtime property. */
  readonly [viewBrand]: true;
}

/** A view child: a view, or a bare string (becomes `Text`). */
export type Child = View | string;

/** Padding or margin: all edges, or `[horizontal, vertical]`. */
export type Edges = number | [number, number];

/** A hex colour, `'#rrggbb'`. */
export type HexColor = `#${string}`;

// ---------------------------------------------------------------------------
// Builder method groups. Each widget's builder type composes exactly the
// groups the runtime honours for that widget, so calling a method a widget
// would ignore — `Button('x').placeholder('y')` — is a compile error. All
// methods mutate the builder and return it, so calls chain.

/**
 * Flexbox item layout, honoured by every view except spacers. Layout is
 * computed identically on every platform; sizes are logical points.
 */
export interface LayoutMethods extends View {
  /** Padding on all edges, or `[horizontal, vertical]`. */
  padding(p: Edges): this;
  /** Margin on all edges, or `[horizontal, vertical]`. */
  margin(m: Edges): this;
  /** Fixed width. */
  width(n: number): this;
  /** Fixed height. */
  height(n: number): this;
  minWidth(n: number): this;
  minHeight(n: number): this;
  maxWidth(n: number): this;
  maxHeight(n: number): this;
  /** Grow to fill available space along the parent's main axis. */
  grow(): this;
  /** Cross-axis self-alignment, overriding the parent's `align`. */
  alignSelf(a: Alignment): this;
}

/** Stack layout for `Column` and `Row` children. */
export interface StackMethods extends LayoutMethods {
  /** Gap between children. */
  gap(g: number): this;
  /** Cross-axis alignment of children. */
  align(a: Alignment): this;
  /** Main-axis distribution of children. */
  justify(j: Justification): this;
}

/** Widgets whose text size can change. */
export interface FontSizeMethod {
  /** Font size in logical points. */
  fontSize(n: number): this;
}

/** Widgets that can be disabled. */
export interface EnabledMethod {
  /** Reactively enable or disable the widget. */
  enabled(f: () => boolean): this;
}

// ---------------------------------------------------------------------------
// Per-widget builders.

/** A `Column` or `Row`. */
export interface StackBuilder extends StackMethods {}

/** A `Text` label. */
export interface TextBuilder extends LayoutMethods, FontSizeMethod {
  /** Bold text. */
  bold(): this;
  /** Text colour. */
  color(hex: HexColor): this;
  /** Allow wrapping onto multiple lines. */
  wrap(): this;
  /** Horizontal text alignment within the frame. */
  textAlign(a: TextAlignment): this;
}

/** A `Button`. */
export interface ButtonBuilder extends LayoutMethods, FontSizeMethod, EnabledMethod {
  /** Button activated (mouse or keyboard). */
  onClick(f: () => void): this;
}

/** A `TextInput`. */
export interface TextInputBuilder extends LayoutMethods, FontSizeMethod, EnabledMethod {
  /** Placeholder text shown while the field is empty. */
  placeholder(s: string): this;
  /** Reactive value (one-way — pair with `onInput`, or use `bind`). */
  value(f: () => string): this;
  /**
   * Two-way binding: the field shows the signal's value and user edits
   * write back to it. Composes with `onInput` in either call order: the
   * signal is written first, then the handler runs and sees the new value.
   */
  bind(sig: Signal<string>): this;
  /** After every user edit, with the full new text. */
  onInput(f: (text: string) => void): this;
  /** Enter pressed. */
  onSubmit(f: () => void): this;
}

/** A `TextArea`. */
export interface TextAreaBuilder extends LayoutMethods, FontSizeMethod, EnabledMethod {
  /** Reactive text content (one-way — pair with `onInput`, or use `bind`). */
  text(f: () => string): this;
  /** Two-way binding; composes with `onInput` like `TextInput.bind`. */
  bind(sig: Signal<string>): this;
  /** After every user edit, with the full new text. */
  onInput(f: (text: string) => void): this;
}

/** A `Checkbox`. */
export interface CheckboxBuilder extends LayoutMethods, FontSizeMethod, EnabledMethod {
  /** Reactive checked state (one-way — pair with `onToggle`). */
  checked(f: () => boolean): this;
  /** Two-way binding; composes with `onToggle`. */
  bind(sig: Signal<boolean>): this;
  /** User toggled the checkbox; `v` is the new state. */
  onToggle(f: (v: boolean) => void): this;
}

/** A `Switch`. */
export interface SwitchBuilder extends LayoutMethods, EnabledMethod {
  /** Reactive on/off state (one-way — pair with `onToggle`). */
  checked(f: () => boolean): this;
  /** Two-way binding; composes with `onToggle`. */
  bind(sig: Signal<boolean>): this;
  /** User flipped the switch; `v` is the new state. */
  onToggle(f: (v: boolean) => void): this;
}

/** A `Slider`. */
export interface SliderBuilder extends LayoutMethods, EnabledMethod {
  /** Reactive value (one-way — pair with `onChange`). */
  value(f: () => number): this;
  /** Two-way binding; composes with `onChange`. */
  bind(sig: Signal<number>): this;
  /** User moved the slider; fires continuously during a drag. */
  onChange(f: (v: number) => void): this;
}

/** A `NumberInput`. */
export interface NumberInputBuilder extends LayoutMethods, FontSizeMethod, EnabledMethod {
  /** Arrow-click increment; the default is 1. */
  step(n: number): this;
  /** Reactive value (one-way — pair with `onChange`). */
  value(f: () => number): this;
  /** Two-way binding; composes with `onChange`. */
  bind(sig: Signal<number>): this;
  /**
   * User committed a value (arrow click, or a typed edit committed by
   * Enter or focus loss), already clamped to the range.
   */
  onChange(f: (v: number) => void): this;
}

/** A `Select`. */
export interface SelectBuilder extends LayoutMethods, EnabledMethod {
  /**
   * Reactive selected index (one-way — pair with `onSelect`).
   * Out-of-range indices clamp to the item count.
   */
  selected(f: () => number): this;
  /** Two-way binding of the selected index; composes with `onSelect`. */
  bind(sig: Signal<number>): this;
  /**
   * User picked an option, with its index. Programmatic changes (including
   * selection clamps) never fire this.
   */
  onSelect(f: (index: number) => void): this;
}

/** A `RadioGroup`. */
export interface RadioGroupBuilder extends LayoutMethods, FontSizeMethod, EnabledMethod {
  /**
   * Reactive selected index (one-way — pair with `onSelect`).
   * Out-of-range indices clamp to the item count.
   */
  selected(f: () => number): this;
  /** Two-way binding of the selected index; composes with `onSelect`. */
  bind(sig: Signal<number>): this;
  /**
   * User picked an option, with its index. Programmatic changes (including
   * selection clamps) never fire this.
   */
  onSelect(f: (index: number) => void): this;
}

/** An `Image`. */
export interface ImageBuilder extends LayoutMethods {
  /** How the image scales into its frame; the default is `'contain'`. */
  fit(mode: ImageFit): this;
}

/** A `ProgressBar`. */
export interface ProgressBarBuilder extends LayoutMethods {
  /** Change the value range; the default is `[0, 1]`. */
  range(min: number, max: number): this;
  /** Reactive value within the range. */
  value(f: () => number): this;
  /**
   * Reactively switch the platform's indeterminate animation on or off.
   * While indeterminate, the value is ignored.
   */
  indeterminate(f: () => boolean): this;
}

/** A `Divider`. */
export interface DividerBuilder extends LayoutMethods {}

/** A `Scroll` viewport. */
export interface ScrollBuilder extends LayoutMethods {}

/** A reactive subtree from `Dyn`, `Show` or `List`. */
export interface DynBuilder extends LayoutMethods {}

/** A `Spacer` or `FixedSpacer`; it has no builder methods. */
export interface SpacerView extends View {}

// ---------------------------------------------------------------------------
// Factories.

/** Vertical stack. Bare strings become `Text`. */
export function Column(...children: Child[]): StackBuilder;
/** Horizontal stack. Bare strings become `Text`. */
export function Row(...children: Child[]): StackBuilder;
/** Static text, or reactive text from a `() => string` closure. */
export function Text(text: string | (() => string)): TextBuilder;
/** Push button. The label may be a string or a reactive `() => string`. */
export function Button(label: string | (() => string)): ButtonBuilder;
/** Single-line text entry. Pair with `.bind(signal)` or `.onInput(f)`. */
export function TextInput(): TextInputBuilder;
/** Checkbox with a built-in label. */
export function Checkbox(label: string): CheckboxBuilder;
/** Horizontal slider over `[min, max]`. */
export function Slider(min: number, max: number): SliderBuilder;
/** Multi-line text entry. Pair with `.bind(signal)` or `.onInput(f)`. */
export function TextArea(): TextAreaBuilder;
/**
 * Image loaded from a file path (absolute, or relative to the process
 * working directory), static or reactive. A path that fails to load
 * renders as empty. Images have no intrinsic layout size — give them an
 * explicit `width()`/`height()` (the default is 100×100).
 */
export function Image(src: string | (() => string)): ImageBuilder;
/** Horizontal progress bar, determinate over `[0, 1]` by default. */
export function ProgressBar(): ProgressBarBuilder;
/**
 * Drop-down of exclusive options, from a static string array or a reactive
 * `() => string[]`. When the list shrinks under the current selection, the
 * selection clamps to the last item without firing `onSelect`.
 */
export function Select(items: string[] | (() => string[])): SelectBuilder;
/** Bare on/off toggle switch, with no built-in label. */
export function Switch(): SwitchBuilder;
/**
 * Vertical stack of mutually exclusive radio buttons — one logical widget,
 * from a static string array or a reactive `() => string[]`. When the list
 * shrinks under the current selection, the selection clamps to the last
 * item without firing `onSelect`.
 */
export function RadioGroup(items: string[] | (() => string[])): RadioGroupBuilder;
/**
 * Editable numeric field with increment/decrement arrows (a spin box) over
 * `[min, max]`. Arrow clicks step the value by `step()` (default 1); typed
 * edits commit on Enter or focus loss (unparseable input reverts
 * silently). Committed values are clamped to the range.
 */
export function NumberInput(min: number, max: number): NumberInputBuilder;
/**
 * Thin separator line: 1pt thick along the parent stack's main axis and
 * stretched across the cross axis (full width in a `Column`, full height
 * in a `Row`).
 */
export function Divider(): DividerBuilder;
/** Vertical scrolling viewport around one content view. */
export function Scroll(content: Child): ScrollBuilder;
/** Flexible empty space that expands along the parent's main axis. */
export function Spacer(): SpacerView;
/** Fixed-size empty space (logical points). */
export function FixedSpacer(size: number): SpacerView;
/**
 * A reactive subtree: `builder` re-runs when signals it reads change, and
 * the previous subtree (widgets, effects, signals created inside it) is
 * torn down and rebuilt. Keep long-lived state *outside* the builder.
 */
export function Dyn(builder: () => Child): DynBuilder;
/** Conditionally mount a view. Sugar over `Dyn`. */
export function Show(cond: () => boolean, view: () => Child): DynBuilder;
/**
 * One view per item of a reactive list, stacked vertically. The whole list
 * re-renders when `items()` changes. Sugar over `Dyn`.
 */
export function List<T>(items: () => T[], render: (item: T, index: number) => Child): DynBuilder;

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
