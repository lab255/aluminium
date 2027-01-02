// Type definitions for the built-in module, `@able.online/aluminium`.
//
// The module itself is embedded in the `alu` binary (see index.js); these
// declarations exist for editor support and `tsc --noEmit` type checking.
// Map the module name here in your tsconfig:
//
//   "paths": { "@able.online/aluminium": ["path/to/packages/aluminium-ts/index.d.ts"] }
//
// The module is written once for every host: the views, the reconciler
// and the signals are JavaScript, and the UI lives in the native core,
// which the module drives with op batches (wire.d.ts). Signals hold their
// values as-is, so a signal holding an object returns that same object.
//
// The runtime globals `alu run` provides (`console`, `setTimeout`, …) are
// declared separately in globals.d.ts, so they never clash with the DOM or
// Node declarations of the same names; add that file to your tsconfig's
// `include` when targeting `alu run` alone.

import type { Key, SystemColor, WebViewFailureReason } from './wire.js';
import type { Cleanup, NewSignalOptions, Scope, SignalOptions, SignalReload } from './reactive.js';
import type { Capabilities, ColorTokenName, DesignKitOptions, LengthTokenName } from './kit.js';
import type { CommandsOptions, MenuEntry, ToolbarItem } from './shell.js';

export type { Cleanup, NewSignalOptions, Scope, SignalOptions, SignalReload };
export type * from './kit.js';
export * from './shell.js';
export { cellStyle, cellWidth } from './cells.js';
export type * from './cells.js';
export { RowStore } from './rows.js';
export type {
  Cell,
  CellLook,
  ColumnWidth,
  Items,
  ListRow,
  RowKey,
  RowsHandle,
  TableColumn,
  TableSort,
} from './rows.js';

/**
 * The design-system components: buttons, fields, forms, pages, tabs and
 * the rest, each as `ui.<Name>(props, ...children)`.
 *
 * ```ts
 * run({ title: 'Hello' }, () => {
 *   const name = signal('');
 *   return ui.Page({},
 *     ui.Form({}, ui.Field({ label: 'Name' }, ui.TextInput({ text: name }))),
 *     ui.Text({ text: () => `Hello, ${name.get()}` }));
 * });
 * ```
 */
export * as ui from './ui.js';

/**
 * A reactive value. Reading it inside `effect`, `computed`, a `Dyn` builder,
 * or any reactive closure (dynamic `Text`, `enabled`, …) subscribes that
 * closure, so it re-runs when the value changes.
 *
 * Values are stored as-is, never copied or serialized: a signal holding an
 * object returns that same object on every read, and setting an equal
 * value (by `Object.is`) notifies nobody — replace objects, don't mutate
 * them.
 */
export interface Signal<T> {
  /** Read the current value (and subscribe the current reactive closure). */
  get(): T;
  /** Read the current value without subscribing. */
  peek(): T;
  /** Replace the value and notify subscribers. */
  set(v: T): void;
  /** Replace the value with `f(current)`. */
  update(f: (v: T) => T): void;
}

/** A derived read-only reactive value. See {@link computed}. */
export interface ReadonlySignal<T> {
  /** Read the current value (and subscribe the current reactive closure). */
  get(): T;
  /** Read the current value without subscribing. */
  peek(): T;
}

/**
 * Create a reactive value holding `initial`. A signal created while UI is
 * being built (a `run` root, a `Dyn` builder) belongs to that build and
 * dies with it; using it afterwards throws.
 */
export function signal<T>(initial: T, options?: NewSignalOptions<T>): Signal<T>;

/**
 * A derived value that recomputes when its inputs change, with an equality
 * cutoff: dependents re-run only when the result actually changes.
 *
 * ```ts
 * const remaining = computed(() => todos.get().filter(t => !t.done).length);
 * ```
 */
export function computed<T>(
  f: (previous: T | undefined) => T,
  options?: SignalOptions<T>,
): ReadonlySignal<T>;

/**
 * Run `f` once now and again whenever any signal it read changes. `f` may
 * return a cleanup, run before the next run and on disposal. Exceptions
 * thrown by `f` are printed to stderr and do not stop the app. Returns a
 * disposer; an effect created while UI is being built is also disposed
 * with that build.
 */
export function effect(f: () => void | Cleanup): () => void;

/**
 * Group several signal writes; subscribers run once, after `f` returns.
 * Event handlers are batched automatically. Returns `f`'s result.
 */
export function batch<T>(f: () => T): T;

/** Run `f` without subscribing to what it reads. */
export function untrack<T>(f: () => T): T;

/** Run `f` when the current owner (an effect, a build) is disposed or re-runs. */
export function onCleanup(f: Cleanup): void;

/**
 * A new ownership scope under the current owner. Effects, signals and
 * cleanups created in `scope.run(f)` are disposed by `scope.dispose()`.
 */
export function createScope(): Scope;

/**
 * A value that is made once, by `create`, and is the same object after a
 * reload in dev mode (docs/TYPESCRIPT.md, "Dev mode"). In an app that is not
 * in dev mode: `create()`, once. It belongs to no window and no `Dyn`.
 *
 * Its own code is not replaced, so make it with a pinned module's.
 */
export function keep<T>(
  key: string,
  create: () => T,
  options?: {
    /**
     * Connect the value to this version's code: runs when the version goes
     * live (at a reload, or the app's start; at once if the app runs), never
     * for a version that fails to start. The function it returns runs before
     * the next version's `bind`, and before `dispose`.
     */
    bind?: (value: T) => void | (() => void);
    /** Runs when a reloaded version no longer asks for the value. */
    dispose?: (value: T) => void;
  },
): T;

/**
 * Run `cleanup` before the next version of the app's code goes live in dev
 * mode, or when this one is dropped because it failed to start. Not when the
 * app ends; in an app that is not in dev mode, never.
 */
export function onReload(cleanup: () => void): void;

/**
 * Cross-axis alignment. `baseline` (in a `Row`) moves children down so their
 * first lines of text meet; in a `Column` it is `start`.
 */
export type Alignment = 'start' | 'center' | 'end' | 'stretch' | 'baseline';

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

/** Padding or margin: all edges, `[horizontal, vertical]`, or per edge (missing edges are 0). */
export type Edges =
  | number
  | [horizontal: number, vertical: number]
  | { left?: number; top?: number; right?: number; bottom?: number };

/** A hex colour, `'#rrggbb'` or `'#rrggbbaa'`. */
export type HexColor = `#${string}`;

/** A semantic platform colour, resolved natively (follows dark mode). */
export type SystemColorName = Uncapitalize<SystemColor>;

/** A colour: hex, or a semantic platform colour. */
export type Color = HexColor | { system: SystemColorName };

/** A platform material (vibrancy) behind a `Surface`. */
export type Material = 'glass' | 'sidebar' | 'popover';

/** The pointer shape over a view. */
export type Cursor =
  | 'default'
  | 'pointingHand'
  | 'text'
  | 'crosshair'
  | 'move'
  | 'grab'
  | 'grabbing'
  | 'resizeHorizontal'
  | 'resizeVertical'
  | 'notAllowed';

/** What assistive technology announces a view as. */
export type AccessibilityRole =
  | 'group'
  | 'text'
  | 'heading'
  | 'button'
  | 'link'
  | 'checkbox'
  | 'switch'
  | 'radioGroup'
  | 'slider'
  | 'progressIndicator'
  | 'popUpButton'
  | 'textField'
  | 'secureTextField'
  | 'textArea'
  | 'spinButton'
  | 'image'
  | 'scrollArea'
  | 'separator'
  | 'list'
  | 'listItem'
  /** A message such as a number of results; {@link announce} has it read. */
  | 'status';

/** A button's semantic role: `default` answers Enter, `cancel` Escape. */
export type ButtonRole = 'normal' | 'default' | 'cancel' | 'destructive';

/** A button's visual style. */
export type ButtonStyle = 'bordered' | 'prominent' | 'plain' | 'link';

/** The platform's control size. */
export type ControlSize = 'small' | 'regular' | 'large';

/**
 * How a scroll view or text area shows its scroll bars: the platform's
 * (`auto`, Fluent's overlay bars on Windows), thin bars over the content
 * (`overlay`), or a classic bar in a gutter of its own (`classic`).
 * Only Windows can draw both of these. On macOS and GNOME the user's system
 * setting decides, and a line in the log says that the prop was ignored.
 */
export type ScrollBars = 'auto' | 'overlay' | 'classic';

/**
 * What Tab does in a `TextArea`: it moves the focus, as in every other field
 * (`movesFocus`, the default), or types a tab (`insertsTab`), and then
 * Ctrl-Tab and Ctrl-Shift-Tab leave the field.
 */
export type TextTabKey = 'movesFocus' | 'insertsTab';

/**
 * Whether a surface has a focus ring while it has the keyboard: as the platform
 * has it (`platform`, the default), also where the platform would have none
 * (`shown`, by the platform's rule still: not after a press of the pointer), or
 * none at all (`hidden`). With `hidden`, show in another way where the focus
 * is. It has no effect on iPad.
 */
export type FocusRingVisibility = 'platform' | 'shown' | 'hidden';

/** Where a label that does not fit is cut. */
export type Truncation = 'none' | 'end' | 'middle';

/**
 * A font family: the system font, monospace, monospaced digits, or the
 * name of a family registered with {@link registerFont} (`{ named }` for
 * a name a built-in one would shadow). A name that is never registered
 * draws in the system font.
 */
export type FontFamily = 'system' | 'mono' | 'monoDigits' | (string & {}) | { named: string };

/** Proportional digits (the default) or tabular ones, all one advance. */
export type Figures = 'proportional' | 'tabular';

/** Options for {@link registerFont}. */
export interface RegisterFontOptions {
  /**
   * Whether the face has tabular digits. By default a face whose name has
   * the word "Tnum" in it does.
   */
  figures?: Figures;
}

/**
 * Register a font file under `family`, for `fontFamily(family)`. `source`
 * is the file's path (a relative one is relative to the app's entry module
 * under `alu run`) or its bytes. Call it at any time: text already using
 * the family is laid out again in it. Problems with the file are reported
 * and leave the family's other faces in place.
 */
export function registerFont(
  family: string,
  source: string | Uint8Array | ArrayBuffer,
  options?: RegisterFontOptions,
): void;

/** Modifier keys held with a key. */
export interface Modifiers {
  /** The platform's own for shortcuts: Command on a Mac, Control elsewhere. */
  primary?: boolean;
  shift?: boolean;
  control?: boolean;
  alt?: boolean;
  meta?: boolean;
}

/**
 * A key: a single character (`'s'`), a function key (`'F5'`), or a named
 * key (`'enter'`, `'escape'`, `'arrowLeft'`, …).
 */
export type KeyName = string;

/** A key press delivered to `onKeyDown`, in the wire encoding. */
export interface KeyEvent {
  key: Key;
  /** Bits: shift 1, control 2, alt 4, meta 8. */
  modifiers: number;
}

/** A drop shadow. */
export interface Shadow {
  color: Color;
  x?: number;
  y?: number;
  blur?: number;
}

/** A stroke for a shape outline. */
export interface Stroke {
  color: Color;
  width: number;
  cap?: 'butt' | 'round' | 'square';
  join?: 'miter' | 'round' | 'bevel';
}

/** Per-corner radii. */
export interface CornerRadii {
  topLeft?: number;
  topRight?: number;
  bottomRight?: number;
  bottomLeft?: number;
}

/** An outline, scaled from its `viewBox` to the view's frame. */
export interface ShapeOutline {
  viewBox: [width: number, height: number];
  /** As in SVG, with the commands M, L, H, V, Q, C and Z: `'M 0 0 L 8 8'`. */
  d: string;
  /** What is inside. Default: `'nonZero'`. */
  fillRule?: 'nonZero' | 'evenOdd';
}

/** A colour that changes along a line through the shape. */
export interface LinearGradient {
  /** Where it starts, in parts of the frame. Default: `[0, 0]`. */
  from?: [x: number, y: number];
  /** Where it ends. Default: `[0, 1]`, the bottom. */
  to?: [x: number, y: number];
  stops: readonly (readonly [offset: number, color: HexColor])[];
}

/** A pointer over a view, in the view's own points. */
export interface PointerEvent {
  phase: 'down' | 'move' | 'up' | 'cancel';
  x: number;
  y: number;
  /** The button of a press or a drag. */
  button: 'primary' | 'secondary' | 'middle' | null;
  /** Bits: shift 1, control 2, alt 4, meta 8. */
  modifiers: number;
  /** 2 for the second press of a double click. */
  clickCount: number;
}

/** What assistive technology reads of a view that has a value, as a slider does. */
export interface AccessibilityRange {
  value: number;
  min: number;
  max: number;
  /** How far one step goes. Default: 1. */
  step?: number;
  /** The value in words: `'half full'`. */
  text?: string;
}

/** Which pointer interactions a view receives. */
export interface PointerEvents {
  press?: boolean;
  drag?: boolean;
  hover?: boolean;
}

/** A static value, or a reactive closure re-run when what it reads changes. */
export type Reactive<T> = T | (() => T);

// ---------------------------------------------------------------------------
// What the components (`ui`) take.

/** A component's prop: a value, or a signal or closure that it follows. */
export type Dynamic<T> = T | ReadonlySignal<T> | (() => T);

/**
 * A prop the user changes too. A `Signal` is followed and written back; a
 * value, a closure or a `computed` only sets it, and the component's
 * handler (`onInput`, `onToggle`, …) hears of the user's change.
 */
export type Bound<T> = Dynamic<T>;

/** A child of a component; what is `null`, `undefined` or `false` is left out. */
export type SlotChild = Child | null | undefined | false;

/** A slot given as a prop: one view, several, or a closure giving them. */
export type Slot = SlotChild | readonly SlotChild[] | (() => SlotChild | readonly SlotChild[]);

/** A width or height: points, a percentage of what holds it, or its own size. */
export type Size = number | `${number}%` | 'auto';

/**
 * A component's colour: a theme token (`'accent'`), which follows the theme
 * and dark mode, a fixed `Color`, or a fixed one for each appearance.
 */
export type ThemeColor = ColorTokenName | Color | { light: HexColor; dark: HexColor };

/** A component's length: points, a theme token, or a token times a factor. */
export type LengthValue = number | LengthTokenName | readonly [token: LengthTokenName, factor: number];

/**
 * The lengths of a component's edges: one for all of them, `[horizontal,
 * vertical]`, or one for each (none for an edge left out). An array is always
 * the pair: a token times a factor goes inside it, or by its edge.
 */
export type InsetsValue =
  | number
  | LengthTokenName
  | readonly [horizontal: LengthValue, vertical: LengthValue]
  | { left?: LengthValue; top?: LengthValue; right?: LengthValue; bottom?: LengthValue };

/**
 * Acts on the component it is given to, as its `handle` prop. What is asked
 * of it in a function that builds the content of a `ui.ControlSizeScope`
 * (JavaScript may give it one) waits until the views in front of the scope are mounted, and goes to the
 * component that has the handle then, or waits for one that gets it.
 */
export interface Handle {
  /**
   * Give the component's control the keyboard. Before the component is
   * mounted the request waits for it, so it works in a window's root.
   */
  focus(): void;
}

/** A {@link Handle} for any component. */
export function createHandle(): Handle;

/** The panes of a `ui.SplitView` after the user changed them. */
export interface SplitChange {
  sizes: number[];
  collapsed: boolean[];
}

export interface DownloadLimits {
  live?: number;
  liveInApp?: number;
  /** null disables the extra confirmation for a burst of save panels. */
  panels?: number | null;
  withinMs?: number;
}

export type DownloadStrings = Partial<Record<
  'title' | 'message' | 'more' | 'pageTitle' | 'pageMessage' | 'pageMore' |
  'fileTitle' | 'fileMessage' | 'fileMore' | 'allow' | 'refuse', string
>>;

export type DownloadChange =
  | { state: 'running'; received: number; total: number | null }
  | { state: 'finished'; path: import('./shell.js').ChosenPath }
  | { state: 'failed'; reason: import('./wire.js').WebDownloadFailure; detail: string }
  | { state: 'cancelled' };

export interface DownloadRequest {
  readonly download: number;
  readonly url: string;
  readonly name: string;
  readonly mime: string;
  readonly size: number | null;
  readonly origin: string | null;
  readonly trusted: boolean;
  readonly userInitiated: boolean | null;
  onChange(listener: (change: DownloadChange) => void): void;
  cancel(): void;
}

export type DownloadAnswer = 'ask' | 'refuse' | { path: import('./shell.js').ChosenPath; overwrite?: boolean };
/** Check trusted before saving automatically. Without a handler the user is asked. */
export type DownloadHandler = (request: DownloadRequest) => DownloadAnswer | Promise<DownloadAnswer>;

/** Downloads that a page asked for and that never started. */
export interface DownloadsMissed {
  /** `limit`: more at once than `downloadLimits` allows. `dropped`: the web engine started none,
   *  though it was allowed to (before macOS 27 it starts only the last that a page begins in one turn).
   *  Rarely, a dropped file still comes later, to `onDownload`. */
  reason: 'limit' | 'dropped';
  /** How many. What follows is about the last of them. */
  count: number;
  /** It may hold a token: do not log it. */
  url: string;
  /** Where the file would have come from. */
  origin: string | null;
  trusted: boolean;
}

/** Why a `ui.WebView`'s page did not load. */
export interface LoadFailure {
  url: string;
  reason: Uncapitalize<WebViewFailureReason>;
  /** The platform's own words, for a log. */
  detail: string;
}

// ---------------------------------------------------------------------------
// Themes.

/** A design kit made by {@link designKit}. */
export interface DesignKit {
  /** @internal Type-level brand; not a runtime property. */
  readonly [kitBrand]: true;
}

declare const kitBrand: unique symbol;

/**
 * A theme from a few choices: accent, radius, density, type. What is left
 * out has the core's default; `neutral`, `typeScale` and the rest are the
 * finer ones. See docs/THEMING.md.
 */
export function designKit(options?: DesignKitOptions): DesignKit;

/**
 * What components are drawn in: `'system'` (the platform's own look), a
 * preset, or a design kit.
 */
export type Theme = 'system' | 'macos' | 'fluent' | 'adwaita' | 'aluminium' | DesignKit;

/**
 * Give one view, and all it holds, a theme of its own. It adds no view.
 * Changing the theme changes the look in place: nothing is mounted again.
 */
export function ThemeScope(
  props: {
    theme: Dynamic<Theme>;
    /** Tells the scope from its siblings, together with the keys of what is in it. */
    key?: string | number;
  },
  child: Child,
): View;

// ---------------------------------------------------------------------------
// Alerts.

/** A button of an alert. */
export interface AlertButton {
  title: string;
  /**
   * `default` answers Return, `cancel` answers Escape; `destructive` is
   * marked as such where the platform does. Default: `'normal'`.
   */
  role?: ButtonRole;
}

/** Options for {@link showAlert}. */
export interface AlertOptions {
  /** The question or the news, in a line. */
  title: string;
  /** The rest of it, under the title. */
  message?: string;
  /** Default: `'informational'`. */
  style?: 'informational' | 'warning' | 'critical';
  /** The answers, in order. Without any there is one that dismisses it. */
  buttons?: readonly AlertButton[];
  /**
   * What the user cannot use until the alert is answered: its window
   * (`'block'`, the default; every window for an alert without one), every
   * window (`'blockApp'`), or nothing (`'nonBlocking'`).
   */
  behavior?: 'block' | 'blockApp' | 'nonBlocking';
  /** Drawn by the platform, or in the window in the app's theme. Default: `'auto'`. */
  presentation?: 'auto' | 'native' | 'inWindow';
  /** A "Don't ask again" checkbox. A signal given as `checked` gets the answer. */
  suppression?: { title: string; checked?: boolean | Signal<boolean> };
  /**
   * The window it is about, from {@link useWindow}. By default the one
   * whose handler or root is running. From anywhere else (a timer, or after
   * an `await`) it is the app's only window, or with several open, the
   * app's own. `null` makes it the app's own on purpose.
   */
  window?: WindowHandle | null;
}

/**
 * Show an alert. The promise resolves once: to the index in `buttons` of
 * the button chosen, or to `null` when it went away without one (Escape
 * with no `cancel` button, its window closed, the app quit). Escape with a
 * `cancel` button chooses that button.
 *
 * ```ts
 * const answer = await showAlert({
 *   title: 'Delete the list?',
 *   buttons: [{ title: 'Delete', role: 'destructive' }, { title: 'Cancel', role: 'cancel' }],
 * });
 * if (answer === 0) items.set([]);
 * ```
 */
export function showAlert(options: AlertOptions): Promise<number | null>;

// ---------------------------------------------------------------------------
// Builder method groups. Each widget's builder type composes exactly the
// groups the runtime honours for that widget, so calling a method a widget
// would ignore — `Button('x').placeholder('y')` — is a compile error. All
// methods mutate the builder and return it, so calls chain.

/** Honoured by every view. */
export interface BaseMethods extends View {
  /** Hide the view (it keeps no space). */
  hidden(b?: Reactive<boolean>): this;
  /**
   * Set a prop by its wire name and payload (wire.d.ts `Prop`): the escape
   * hatch for a prop that has no method yet. Unknown names throw.
   */
  prop(name: string, value: unknown): this;
}

/**
 * Presentation and accessibility, honoured by every view the platform
 * draws: widgets, `Surface` and `Scroll`, but not the layout-only
 * `Column`, `Row`, `Dyn` and spacers (as in the Rust API; the runtime
 * throws if they are called there). Wrap a stack in a `Surface` to give it
 * any of these.
 */
export interface ViewMethods extends View {
  /** Hover tooltip. */
  tooltip(s: Reactive<string>): this;
  /** The pointer shape over the view. */
  cursor(c: Reactive<Cursor>): this;
  /**
   * The menu a secondary click opens: entries, or a closure or signal of
   * them. `true` asks for the platform's own, where the view has one. A field
   * the user types in keeps the platform's editing menu in its place on macOS
   * (but not a `NumberInput`) and on Windows.
   */
  contextMenu(menu?: boolean | Dynamic<readonly MenuEntry[]>): this;
  /** The name assistive technology announces. */
  accessibilityLabel(s: Reactive<string>): this;
  /** Extra help assistive technology reads after the name. */
  accessibilityHelp(s: Reactive<string>): this;
  /** Override the role assistive technology announces. */
  accessibilityRole(r: Reactive<AccessibilityRole>): this;
  /** Hide the view from assistive technology. */
  accessibilityHidden(b?: Reactive<boolean>): this;
  /** A stable identifier for UI tests. */
  testId(s: Reactive<string>): this;
  /** Tell assistive technology the view is selected. */
  accessibilitySelected(b?: Reactive<boolean>): this;
  /** Tell assistive technology the field must be filled in. */
  accessibilityRequired(b?: Reactive<boolean>): this;
}

/** Views that take the keyboard. */
export interface FocusMethod {
  /** The view gained (`true`) or lost (`false`) keyboard focus. */
  onFocus(f: (focused: boolean) => void): this;
}

/**
 * Flexbox item layout, honoured by every view except spacers. Layout is
 * computed identically on every platform; sizes are logical points.
 */
export interface LayoutMethods extends BaseMethods {
  /** Padding on all edges, or `[horizontal, vertical]`. */
  padding(p: Edges): this;
  /** Margin on all edges, or `[horizontal, vertical]`. */
  margin(m: Edges): this;
  /** Fixed width. */
  width(n: Size): this;
  /** Fixed height. */
  height(n: Size): this;
  minWidth(n: Size): this;
  minHeight(n: Size): this;
  maxWidth(n: Size): this;
  maxHeight(n: Size): this;
  /** Grow to fill available space along the parent's main axis. */
  grow(n?: number): this;
  /** How much the view shrinks when space runs out (default 1). */
  shrink(n: number): this;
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
  fontSize(n: Reactive<number>): this;
  /** Font family. */
  fontFamily(f: Reactive<FontFamily>): this;
  /** Proportional or tabular digits. */
  figures(f: Reactive<Figures>): this;
}

/** Widgets that can be disabled. */
export interface EnabledMethod {
  /** Reactively enable or disable the widget. */
  enabled(f: () => boolean): this;
  /** The platform's control size. */
  controlSize(s: Reactive<ControlSize>): this;
}

/** A drawn outline, what fills it, and the pointer over it. */
export interface DrawnMethods {
  /** Opacity, 0 to 1. */
  opacity(n: Reactive<number>): this;
  /** Which pointer interactions the view receives. */
  pointerEvents(m: Reactive<PointerEvents>): this;
  /** The pointer pressed, dragged or let go, or what `pointerEvents()` asks for. */
  onPointer(f: (event: PointerEvent) => void): this;
  /** A drawn outline in place of the box, in the view's frame. */
  path(p: Reactive<ShapeOutline>): this;
  /** Shape fill; see `path`. */
  fill(c: Reactive<Color | null>): this;
  /** Shape stroke; see `path`. */
  stroke(s: Reactive<Stroke | null>): this;
  /** Shape fill that changes along a line; see `path`. */
  gradient(g: Reactive<LinearGradient | null>): this;
}

/** The visual layer of a `Surface`, and the pointer and keys it takes. */
export interface SurfaceMethods extends DrawnMethods, FocusMethod {
  /** A drop shadow, or `null` for none. */
  shadow(s: Reactive<Shadow | null>): this;
  /** Whether the surface takes keyboard focus. */
  focusable(b?: Reactive<boolean>): this;
  /** Whether the surface has a focus ring while it has the keyboard. */
  focusRing(r: Reactive<FocusRingVisibility>): this;
  /** The pointer entered (`true`) or left (`false`) the surface. */
  onHover(f: (hovered: boolean) => void): this;
  /** A key was pressed while the surface had focus. */
  onKeyDown(f: (event: KeyEvent) => void): this;
  /**
   * Give a drawn control a value for assistive technology, which reads it
   * and, with `onAdjust`, sets it; `null` for none. The surface needs the
   * role `'slider'` or `'spinButton'`, and does its own pointer and keys.
   */
  accessibilityRange(r: Reactive<AccessibilityRange | null>): this;
  /** Assistive technology set the `accessibilityRange` to another value, which is within it. */
  onAdjust(f: (value: number) => void): this;
  /** Fill colour. */
  background(c: Reactive<Color>): this;
  /** Border colour. */
  borderColor(c: Reactive<Color>): this;
  /** Border width in logical points. */
  borderWidth(n: Reactive<number>): this;
  /** One radius for every corner. */
  cornerRadius(n: Reactive<number>): this;
  /** A radius per corner. */
  cornerRadii(r: Reactive<CornerRadii>): this;
  /** A platform material behind the content, or `null` for none. */
  material(m: Reactive<Material | null>): this;
}

// ---------------------------------------------------------------------------
// Per-widget builders.

/**
 * A `Column` or `Row`: layout only. It draws nothing, so it takes no
 * handlers and no visual props; wrap it in a `Surface` for those.
 */
export interface StackBuilder extends StackMethods {}

/** A `Surface`: a stack with a background, border, corners and material. */
export interface SurfaceBuilder extends StackMethods, ViewMethods, SurfaceMethods {
  /** Clicked. Makes the surface clickable and focusable. */
  onClick(f: () => void): this;
  /** Whether the surface takes clicks (set by `onClick`). */
  clickable(b?: Reactive<boolean>): this;
  /** Whether the surface reports hover (set by `onHover`). */
  hoverable(b?: Reactive<boolean>): this;
}

/** A `Shape`: an outline with a fill, a stroke or a gradient. */
export interface ShapeBuilder extends LayoutMethods, ViewMethods, DrawnMethods {}

/** A `Text` label. */
export interface TextBuilder extends LayoutMethods, ViewMethods, FontSizeMethod {
  /** Bold text. */
  bold(b?: Reactive<boolean>): this;
  /** Text colour, or `null` for the platform default. */
  color(c: Reactive<Color | null>): this;
  /** Allow wrapping onto multiple lines. */
  wrap(w?: Reactive<boolean>): this;
  /** Horizontal text alignment within the frame. */
  textAlign(a: Reactive<TextAlignment>): this;
  /** Replace the text. */
  text(t: Reactive<string>): this;
  /** At most this many lines (0: no limit). */
  lineLimit(n: Reactive<number>): this;
  /** Where text that does not fit is cut. */
  truncation(t: Reactive<Truncation>): this;
  /** Let the user select and copy the text. */
  selectable(b?: Reactive<boolean>): this;
  /**
   * A numeric font weight, 1 to 1000 (400 regular, 600 semibold, 700
   * bold). A backend without numeric weights shows bold from 600 up.
   */
  fontWeight(n: Reactive<number>): this;
  /**
   * Line height as a multiple of the font's natural line height (`1.5`
   * spaces lines half again as far apart), or `null` for the natural one.
   * A backend without line heights keeps the natural one.
   */
  lineHeight(n: Reactive<number | null>): this;
}

/** A `Button`. */
export interface ButtonBuilder extends LayoutMethods, ViewMethods, FocusMethod, FontSizeMethod, EnabledMethod {
  /** Button activated (mouse or keyboard). */
  onClick(f: () => void): this;
  /** Replace the label. */
  text(t: Reactive<string>): this;
  /** Semantic role: `default` answers Enter, `cancel` Escape. */
  role(r: Reactive<ButtonRole>): this;
  /** Visual style. */
  buttonStyle(s: Reactive<ButtonStyle>): this;
  /** A keyboard shortcut that clicks the button. */
  keyEquivalent(key: KeyName, modifiers?: Modifiers): this;
}

/** A `TextInput` or `SecureInput`. */
export interface TextInputBuilder extends LayoutMethods, ViewMethods, FocusMethod, FontSizeMethod, EnabledMethod {
  /** Placeholder text shown while the field is empty. */
  placeholder(s: string): this;
  /**
   * A plain field with no field box (no bezel, border or background): the
   * text sits on the content behind it, as a note's title does.
   */
  borderless(b?: boolean): this;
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
export interface TextAreaBuilder extends LayoutMethods, ViewMethods, FocusMethod, FontSizeMethod, EnabledMethod {
  /** Reactive text content (one-way — pair with `onInput`, or use `bind`). */
  text(f: () => string): this;
  /** Two-way binding; composes with `onInput` like `TextInput.bind`. */
  bind(sig: Signal<string>): this;
  /** After every user edit, with the full new text. */
  onInput(f: (text: string) => void): this;
  /** A plain editor with no frame or background, as a note's body. */
  borderless(b?: boolean): this;
  /**
   * How the scroll bars show; `auto` by default. A value, or a function
   * (`() => bars.get()`) that the view follows. On Windows a text area's
   * presentation is fixed when it is created.
   */
  scrollBars(b: Reactive<ScrollBars>): this;
  /**
   * What Tab does here; `movesFocus` by default. An editor of code or tables
   * asks for `insertsTab`, and Ctrl-Tab then leaves it. A value, or a
   * function that the view follows.
   */
  tabKey(t: Reactive<TextTabKey>): this;
}

/** A `Checkbox`. */
export interface CheckboxBuilder extends LayoutMethods, ViewMethods, FocusMethod, FontSizeMethod, EnabledMethod {
  /** Reactive checked state (one-way — pair with `onToggle`). */
  checked(f: () => boolean): this;
  /** Two-way binding; composes with `onToggle`. */
  bind(sig: Signal<boolean>): this;
  /** User toggled the checkbox; `v` is the new state. */
  onToggle(f: (v: boolean) => void): this;
}

/** A `Switch`. */
export interface SwitchBuilder extends LayoutMethods, ViewMethods, FocusMethod, EnabledMethod {
  /** Reactive on/off state (one-way — pair with `onToggle`). */
  checked(f: () => boolean): this;
  /** Two-way binding; composes with `onToggle`. */
  bind(sig: Signal<boolean>): this;
  /** User flipped the switch; `v` is the new state. */
  onToggle(f: (v: boolean) => void): this;
}

/** A `Slider`. */
export interface SliderBuilder extends LayoutMethods, ViewMethods, FocusMethod, EnabledMethod {
  /** Reactive value (one-way — pair with `onChange`). */
  value(f: () => number): this;
  /** Two-way binding; composes with `onChange`. */
  bind(sig: Signal<number>): this;
  /** User moved the slider; fires continuously during a drag. */
  onChange(f: (v: number) => void): this;
}

/** A `NumberInput`. */
export interface NumberInputBuilder extends LayoutMethods, ViewMethods, FocusMethod, FontSizeMethod, EnabledMethod {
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
export interface SelectBuilder extends LayoutMethods, ViewMethods, FocusMethod, EnabledMethod {
  /** Replace the options. */
  items(items: Reactive<string[]>): this;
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
export interface RadioGroupBuilder extends LayoutMethods, ViewMethods, FocusMethod, FontSizeMethod, EnabledMethod {
  /** Replace the options. */
  items(items: Reactive<string[]>): this;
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
export interface ImageBuilder extends LayoutMethods, ViewMethods {
  /** How the image scales into its frame; the default is `'contain'`. */
  fit(mode: Reactive<ImageFit>): this;
  /** Replace the file path. */
  src(path: Reactive<string>): this;
  /** Show a platform symbol (an SF Symbol name on macOS) instead of a file. */
  symbol(name: Reactive<string>): this;
  /** Tint a template image or symbol. */
  tint(c: Reactive<Color>): this;
}

/** A `ProgressBar`. */
export interface ProgressBarBuilder extends LayoutMethods, ViewMethods {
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
export interface DividerBuilder extends LayoutMethods, ViewMethods {}

/** A `Scroll` viewport. */
export interface ScrollBuilder extends LayoutMethods, ViewMethods {
  /**
   * How the scroll bars show; `auto` by default. A value, or a function
   * (`() => bars.get()`) that the view follows.
   */
  scrollBars(b: Reactive<ScrollBars>): this;
}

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
/** Single-line text entry that hides what is typed. */
export function SecureInput(): TextInputBuilder;
/**
 * A vertical stack with a visual layer: background, border, corners,
 * material. Bare strings become `Text`.
 */
export function Surface(...children: Child[]): SurfaceBuilder;
/**
 * An outline drawn in the view's frame:
 * `Shape({ viewBox: [8, 8], d: 'M 0 0 L 8 8' }).stroke({ color: '#336699', width: 1 })`.
 * Without a size of its own it is as big as its `viewBox`.
 */
export function Shape(path: Reactive<ShapeOutline>): ShapeBuilder;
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
 * One view per item of a reactive list, stacked vertically. Every row
 * re-renders when `items()` changes and is patched in place. Without `key`
 * rows are matched in order; with `key(item, index)`, a row whose key
 * survives keeps its native widgets through insertions, removals and
 * reorders (moved rows are moved, not rebuilt).
 */
export function List<T>(
  items: () => T[],
  render: (item: T, index: number) => Child,
  key?: (item: T, index: number) => string | number,
): DynBuilder;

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

/** The window's effective appearance as a reactive value. Call while building UI. */
export function useAppearance(): ReadonlySignal<'light' | 'dark'>;

/** Acts on a window; from {@link useWindow}. It does nothing once the window is closed. */
export interface WindowHandle {
  /** Whether the window is still open. */
  readonly isOpen: boolean;
  setTitle(title: string): void;
  /** Force light or dark, or follow the system. */
  setAppearance(appearance: 'system' | 'light' | 'dark'): void;
  /** Bring the window to the front and give it the keyboard. */
  focus(): void;
}

/**
 * What the platform's backend can do, by name: `capabilities.cellGrid`.
 * Known from the first render on. One read in a closure is followed: a few
 * (`statusItems`) are only known once the app has started.
 */
export const capabilities: Capabilities;

/** The window being built. Call while building UI and keep the handle. */
export function useWindow(): WindowHandle;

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
  /** Let the content extend under a transparent title bar. */
  titlebarTransparent?: boolean;
  /** Let a drag on the window background move the window. */
  movableByBackground?: boolean;
  /** Force light or dark, or follow the system (the default). */
  appearance?: 'system' | 'light' | 'dark';
  /** The window's backdrop: the default, a glass material, or a solid colour. */
  background?: 'default' | 'glass' | { solid: Color };
  /** The theme of its components, or one to follow. Default: the platform's look. */
  theme?: Dynamic<Theme>;
  /**
   * A name to save the window's place and size under: the next run opens
   * it there. Two windows need two names.
   */
  autosave?: string;
  /**
   * Whether opening the window brings the app to the front: the windows of
   * the app's launch do (`'auto'`, the default), it always does, or never.
   */
  activation?: 'auto' | 'always' | 'never';
  /**
   * Which window this is after a reload in dev mode. Default: the place of
   * its `run()` call among the others.
   */
  key?: string;
  /** Where it opens, when nothing was saved. `x`, `y` is its top-left corner. */
  placement?: 'auto' | 'centered' | { x: number; y: number };
  /** How the title bar and the content relate. Default: `'plain'`. */
  style?: 'plain' | 'unified' | 'fullSizeContent';
  /** A second title line, where the platform has one. */
  subtitle?: string;
  /** What the user may do to the window. All are on by default. */
  controls?: { resizable?: boolean; minimizable?: boolean; zoomable?: boolean; closable?: boolean };
  /**
   * The app's commands: its menu bar, and what toolbars and context menus
   * name by id. Those of every window are the app's.
   */
  commands?: Dynamic<CommandsOptions>;
  /** The window's toolbar, leading first. */
  toolbar?: Dynamic<readonly ToolbarItem[]>;
  /**
   * The window's close button was pressed. Return `false` to keep the
   * window open; anything else closes it.
   */
  onCloseRequested?: () => boolean | void;
}

/**
 * Declare a window. `root` builds the window's UI; it runs once, when the
 * app starts, inside the window's reactive scope. Call `run` at module top
 * level (once per window) — the runtime starts the platform event loop
 * after the module finishes evaluating, and calling `run` after startup
 * (from a handler or effect) throws.
 */
export function run(options: RunOptions, root: () => Child): void;
