// Types for aluminium/reactive (reactive.js): the JavaScript reactive
// runtime the `aluminium` module's signals are built on. It keeps object
// identity and never crosses into native code.

/** A writable reactive value. */
export interface Signal<T> {
  /** Read the value; inside an effect or computed value this subscribes it. */
  get(): T;
  /** Read the value without subscribing. */
  peek(): T;
  /** Replace the value. Equal values notify nobody. */
  set(value: T): void;
  /** Replace the value with `f(current)`; the read is not tracked. */
  update(f: (current: T) => T): void;
}

/** A read-only reactive value, such as a computed value. */
export interface ReadonlySignal<T> {
  /** Read the value; inside an effect or computed value this subscribes it. */
  get(): T;
  /** Read the value without subscribing. */
  peek(): T;
}

/** Options for {@link signal} and {@link computed}. */
export interface SignalOptions<T> {
  /**
   * When a new value counts as unchanged, so nothing is notified. The
   * default is `Object.is`; `false` notifies on every write. For a computed
   * value it only ever compares two successful results: the first
   * evaluation, and the first success after a throw, fill the cache without
   * calling it. If it throws, the error is cached and rethrown like an
   * evaluation error until a dependency changes.
   */
  equals?: false | ((previous: T, next: T) => boolean);
}

/**
 * What a signal's value does over a reload in dev mode (docs/TYPESCRIPT.md,
 * "What is kept"). In an app that is not in dev mode it does nothing.
 *
 * - `'auto'`: the value stays while the lines that led to the signal are
 *   unchanged, and made no other signal.
 * - `'reset'`: it starts anew each time.
 * - `{ key }`: it stays under a name of its own, which no other signal of the
 *   app has, wherever the line goes. For signals made in a loop:
 *   `` { key: `draft/${id}` } ``.
 */
export type SignalReload<T> =
  | 'auto'
  | 'reset'
  | {
      key: string;
      /** Raise it when what the value means changes. Default: 0. */
      version?: number;
      /** Makes the value from that of another version. Without it, the signal starts anew. */
      migrate?: (old: unknown, oldVersion: number) => T;
    };

/** Options for {@link signal}. */
export interface NewSignalOptions<T> extends SignalOptions<T> {
  /** Default: `'auto'`, or `'reset'` in a dev session with `state: 'reset'`. */
  reload?: SignalReload<T>;
}

/** A function run on disposal, or before an effect re-runs. */
export type Cleanup = () => void;

/**
 * Create a reactive value. Values are stored as-is: a signal holding an
 * object returns that same object on every read.
 */
export function signal<T>(initial: T, options?: NewSignalOptions<T>): Signal<T>;

/**
 * A lazy, cached derived value with an equality cutoff. `fn` receives the
 * previous value (`undefined` on the first run or after a throw).
 */
export function computed<T>(
  fn: (previous: T | undefined) => T,
  options?: SignalOptions<T>,
): ReadonlySignal<T>;

/**
 * Run `fn` now and whenever what it read changes. A returned function is a
 * cleanup. Returns a disposer.
 */
export function effect(fn: () => void | Cleanup): () => void;

/** Defer effects until `fn` returns; returns `fn`'s result. */
export function batch<T>(fn: () => T): T;

/** Run `fn` without tracking its reads. */
export function untrack<T>(fn: () => T): T;

/** Run `fn` when the current owner is disposed or re-runs. */
export function onCleanup(fn: Cleanup): void;

/** An ownership scope. */
export interface Scope {
  /** Run `fn` with this scope as owner, without tracking its reads. */
  run<T>(fn: () => T): T;
  /** Dispose everything created in the scope and run its cleanups. */
  dispose(): void;
  /** True once disposed. */
  readonly disposed: boolean;
}

/** Create a scope owned by the current owner (or a root at top level). */
export function createScope(): Scope;
