// The host's side of dev mode, shared by @able.online/aluminium-node/dev and
// @able.online/aluminium-bun/dev (docs/TYPESCRIPT.md, "Dev mode").

/**
 * What a client may do: `read` the status, the errors and the events,
 * `replace` the app's code, and give it `input` (for later versions).
 */
export type DevRight = 'read' | 'replace' | 'input';

/** `devMode` options. */
export interface DevOptions {
  /** The most any client may do. Default: `['read', 'replace']`. */
  rights?: readonly DevRight[];
  /** The directory of the files that can be replaced. Default: the entry module's. */
  root?: string;
  /**
   * Globs of paths under the root (`'src/terminal/**'`): modules that are
   * loaded once and stay. A change to one needs a restart. Default: none.
   */
  pinned?: readonly string[];
  /** How long a version has to load and to build its windows. Default: 5000. */
  loadTimeoutMs?: number;
  /**
   * How long one event may keep the app's code busy; `null` for no limit.
   * Default: 10000. Only QuickJS can end code: on Node and Bun this does
   * nothing.
   */
  turnTimeoutMs?: number | null;
  /**
   * How many versions stay, to go back to. The original and the last good one
   * always do. Default: 20.
   */
  history?: number;
  /**
   * What signals do over a reload that do not say it themselves
   * (`signal(…, { reload })`): keep their value where that is sure, or start
   * anew. Default: `'auto'`.
   */
  state?: 'auto' | 'reset';
}

/** An app's dev session. */
export interface DevMode {
  /** For `devClient`, on another thread. A number that no other session gets. */
  readonly handle: number;
  /** A client on this thread. */
  client(options?: DevClientOptions): DevClient;
  /** Free the session, once its app is over. Again, it does nothing. */
  close(): void;
}

export interface DevClientOptions {
  /** What this client may do, as far as the session allows it. Default: all of that. */
  rights?: readonly DevRight[];
}

/** Files to replace, together or not at all. */
export interface ChangeSet {
  /** The driver's own name for it; it comes back in the result. */
  id: string;
  /** The digest of the version it was made from (`status().digest`). */
  base: string;
  /**
   * Each path (relative to the root, with `/`) and its new text: JavaScript,
   * or TypeScript whose types can be erased. `null` removes the file.
   */
  files: Record<string, string | null>;
  /** Go back at once if the new version reports an error while it draws. Default: false. */
  strict?: boolean;
}

export interface DevError {
  kind: 'syntax' | 'resolve' | 'load' | 'noWindows' | 'root' | 'runtime' | 'timeout' | 'engine';
  message: string;
  /** In the original source; absent only when the runtime gave no stack. */
  at?: { path: string; line: number; column: number };
  /** Innermost first. */
  stack?: { function?: string; path: string; line: number; column: number }[];
  /** What was running: `'effect'`, `'reactive prop'`, `'onInvoke handler'`, … */
  context?: string;
  /** The version whose error it is. */
  version: number;
  /** The paths where an import was looked for: one of them may be made. */
  tried?: string[];
}

/** A signal that started anew, or several of one line. */
export interface LostSignal {
  /** `path:line`. */
  at: string;
  /**
   * `ambiguous`: the same lines, or the same key, make several signals, and
   * so nothing says which is which.
   */
  reason: 'lineChanged' | 'ambiguous' | 'shape' | 'notPlainData' | 'tooLarge' | 'version';
  /** How many there are, if more than one. */
  count?: number;
  /** How to keep them. */
  advice?: string;
}

export interface DevResult {
  /** The change set's. */
  id: string;
  outcome: 'applied' | 'failed' | 'needsRestart';
  /** Why it was not applied. */
  reason?:
    | 'staleBase'
    | 'outsideRoot'
    | 'noVersion'
    | 'load'
    | 'noWindows'
    | 'root'
    | 'timeout'
    | 'revertedAfterErrors'
    /** `strict`: it reported errors, and the version before did not start again, or did so with errors. */
    | 'restoreFailed'
    | 'pinned'
    | 'commitFailed'
    | 'unresponsive'
    | 'stopped';
  /** The version that runs now, and its digest. */
  version: number;
  digest: string;
  /** Why it was not applied. */
  errors: DevError[];
  /** It was applied, and reported these while it drew. */
  runtimeErrors: DevError[];
  kept: { nodes: number; signals: number; slots: string[] };
  lost: {
    remounted: string[];
    signals: LostSignal[];
    requests: number;
    timers: number;
    dialogs: number;
  };
  /** What an open window does not follow: `'window 1: width'`. */
  ignored: string[];
  /** Advice on code that a reload had to work around. */
  warnings: string[];
  /**
   * The fields of `keep`'s objects that were set while the code loaded, when
   * the version before still ran: `'connection.onData'`. They stay as they
   * are, also when the load failed. Set them in `bind`.
   */
  keptChanged: string[];
  ms: { load: number; build: number; commit: number; applied?: number };
}

export interface DevModule {
  path: string;
  /** SHA-256 of its text, in hex. */
  digest: string;
  pinned: boolean;
}

export interface DevStatus {
  state: 'starting' | 'running' | 'error' | 'broken' | 'unresponsive' | 'stopped';
  /** The version that runs, its digest, and the id of its change set; `null` before there is one. */
  version: number | null;
  digest: string | null;
  change: string | null;
  lastGood: number | null;
  root: string;
  modules: DevModule[];
  /** The version that failed last, if nothing started since. */
  failed?: { version: number; modules: DevModule[] };
  /** Every path that a watcher would watch. */
  watched: string[];
  windows: { id: number; title: string }[];
  errors: DevError[];
  indicator: 'title';
  /** What dev mode does less exactly in this process, and what helps. */
  notes: string[];
}

export interface DevEvents {
  result: DevResult;
  error: DevError;
  status: DevStatus;
  restart: { reason: 'pinned' | 'commitFailed' | 'unresponsive' | 'asked' };
}

/** Who drives a session. A request that is refused rejects with a `DevRefusal`. */
export interface DevClient {
  hello(): Promise<{ devProtocol: number; rights: DevRight[]; app: string; host: string; headless: boolean }>;
  status(): Promise<DevStatus>;
  errors(): Promise<DevError[]>;
  /** Replace files, all of them or none. */
  apply(change: ChangeSet): Promise<DevResult>;
  /** Put an earlier version in place again, as a new one. */
  revert(to: 'previous' | 'lastGood' | 'original' | number, options?: { id?: string }): Promise<DevResult>;
  /** Tell everyone that the app is to start again; who runs it does that. */
  restart(): Promise<{ accepted: boolean }>;
  /** End the app. */
  stop(): Promise<{}>;
  /** A request by its name, for a program that hands them on. */
  request(method: string, params?: object): Promise<any>;
  /** Call `listener` for each event of this name; returns what stops that. */
  on<E extends keyof DevEvents>(event: E, listener: (data: DevEvents[E]) => void): () => void;
  close(): void;
}

/** A request that was not carried out at all. */
export class DevRefusal extends Error {
  readonly code: 'rights' | 'unknownMethod' | 'badRequest' | 'notRunning';
}

/**
 * The change set that brings `paths` (relative to `root`, with `/`) to what
 * they are on the disk now. A file that is not there is removed.
 */
export function changeSetFromFiles(
  root: string,
  paths: Iterable<string>,
  options: { id?: string; base: string; strict?: boolean },
): ChangeSet;
