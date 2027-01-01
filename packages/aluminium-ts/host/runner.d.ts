// The worker-model host contract shared by @able.online/aluminium-node and
// @able.online/aluminium-bun (runner.js implements it).

import type { DevMode } from './dev-mode.js';

/** A driver command (aluminium-capi's `driver` module lists them). */
export interface DriverCommand {
  cmd: string;
  [field: string]: unknown;
}

/**
 * An app's entry module: a path, or a file URL (anything with an `href`,
 * so these declarations need neither DOM nor Node typings).
 */
export type Entry = string | { readonly href: string };

/** What an app asks of Windows. Without effect on other systems. */
export interface WindowsOptions {
  /**
   * **Preview.** Microsoft's WinUI controls in place of the ones Aluminium
   * draws. Default: off. Its runtime is in a folder that you ship with the
   * app (docs/WINUI.md): with `true`, `winui/win32-x64` or `winui/win32-arm64`
   * beside the app's `package.json`, or first beside the program, for an app
   * packed into one; with `runtime`, the folder that you name, by its path or
   * its `file:` URL. A relative path is taken from the process's current
   * directory, not from the app's file. It is not an address to download from:
   * nothing is.
   *
   * Without the whole runtime the app does not start, and says what is
   * missing. Bun has to be 1.4 or later.
   */
  winui?: boolean | { runtime: string | { readonly href: string } };
}

/** `run` options. */
export interface RunOptions {
  /**
   * Run on the headless backend: build and validate the first frame, then
   * return. Default: the platform's native backend.
   */
  headless?: boolean;
  /** What the app asks of Windows, without effect on other systems. */
  windows?: WindowsOptions;
  /**
   * Dev mode: what `devMode()` of the host's `dev` module returned. The
   * session then has the app's errors: they are not printed, and do not
   * count for the exit code. Default: none.
   */
  dev?: DevMode;
}

/** `open` options. */
export type OpenOptions = Pick<RunOptions, 'dev'>;

/**
 * An app opened on the headless backend for a test (`open`). Once
 * `close()` is called every other method throws.
 */
export interface Session {
  /** Uncaught errors the app has reported so far. */
  readonly errors: number;
  /** Run a driver command and return its result (JSON). */
  command(command: DriverCommand): any;
  /**
   * Wait until the app has handled every event batch it was sent and the
   * core has applied every op batch it posted. Rejects if the app's worker
   * exited or the session closed meanwhile, or after `timeout` ms
   * (default 5000).
   */
  settle(options?: { timeout?: number }): Promise<void>;
  /**
   * Run a driver command, then settle. Resolves to the command's result,
   * except for `quit`, which resolves to whether the app had quit once it
   * settled.
   */
  act(command: DriverCommand): Promise<any>;
  /** End the session: the app stops and its worker exits. */
  close(): Promise<void>;
}

/**
 * A host's main-thread native adapter. `App` is the host's own per-launch
 * value; `handle` is a number any thread may use.
 */
export interface MainNative<App = unknown> {
  /** Its name in a dev session: `'node'`, `'bun'`. */
  host: string;
  workerAdapter: string;
  createApp(): { app: App; handle: number };
  applyOps(app: App, json: string): void;
  forward?(app: App, send: (json: string) => void): void;
  capabilities(headless: boolean, winui?: boolean): string;
  run(app: App, headless: boolean, winui?: boolean): void;
  winui: { check(folder: string): string | null; prepare(folder: string): void; stage(options: object): void; end(code: number): void };
  drive(app: App): { command(json: string): string; free(): void };
  delivered(app: App): number;
  free(app: App): void;
  closeHandle(handle: number): void;
  stopped?(held: Record<string, number>): void;
}

/** Run the app whose entry module is `entry` until it quits; resolves to an exit code. */
export function runEntry<App>(native: MainNative<App>, entry: Entry, options?: RunOptions): Promise<number>;

/** Open the app whose entry module is `entry` on the headless backend for a test session. */
export function openEntry<App>(native: MainNative<App>, entry: Entry, options?: OpenOptions): Promise<Session>;
