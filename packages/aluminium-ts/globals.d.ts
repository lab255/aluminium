// Runtime globals that `alu run` provides on QuickJS, beyond the ES standard
// library: `console` and the timer functions.
//
// These are kept out of index.d.ts because the DOM lib and @types/node
// declare the same names. Include this file only when your project targets
// `alu run` alone (`"lib": ["ES2022"]`, `"types": []`), for example:
//
//   "include": ["*.ts", "path/to/packages/aluminium-ts/globals.d.ts"]

/** The id `setTimeout` and `setInterval` return. */
type AluminiumTimerId = number;

/**
 * Call `callback(...args)` once, after at least `delay` milliseconds, on the
 * UI thread between events. Delays below 1ms (including negative and `NaN`)
 * run after 1ms; delays above 2³¹−1ms are clamped to that. Timers created
 * while the module evaluates start when the first window opens.
 */
declare function setTimeout<A extends unknown[]>(
  callback: (...args: A) => void,
  delay?: number,
  ...args: A
): AluminiumTimerId;

/**
 * Call `callback(...args)` every `delay` milliseconds until cleared, on the
 * UI thread between events. Delays are clamped like `setTimeout`'s.
 */
declare function setInterval<A extends unknown[]>(
  callback: (...args: A) => void,
  delay?: number,
  ...args: A
): AluminiumTimerId;

/** Cancel a pending `setTimeout`. Unknown or spent ids are ignored. */
declare function clearTimeout(id: AluminiumTimerId | undefined): void;

/** Cancel a `setInterval`. Unknown or cleared ids are ignored. */
declare function clearInterval(id: AluminiumTimerId | undefined): void;

/**
 * Console output. `log`, `info`, `debug`, `dir`, `table`, `count` and the
 * `time*` family write to stdout; `warn`, `error`, `trace` and failed
 * `assert`s write to stderr. Arguments are formatted like Node's: a leading
 * string may use `%s %d %i %f %j %o %O %c %%`, and errors print with their
 * stack mapped to TypeScript source lines.
 */
interface AluminiumConsole {
  log(...data: unknown[]): void;
  info(...data: unknown[]): void;
  debug(...data: unknown[]): void;
  warn(...data: unknown[]): void;
  error(...data: unknown[]): void;
  dir(item?: unknown): void;
  table(...data: unknown[]): void;
  trace(...data: unknown[]): void;
  assert(condition?: boolean, ...data: unknown[]): void;
  count(label?: string): void;
  countReset(label?: string): void;
  time(label?: string): void;
  timeLog(label?: string, ...data: unknown[]): void;
  timeEnd(label?: string): void;
  group(...data: unknown[]): void;
  groupCollapsed(...data: unknown[]): void;
  groupEnd(): void;
  clear(): void;
}

declare var console: AluminiumConsole;
