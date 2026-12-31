// Commands, menus, toolbars, dialogs, toasts and announcements (docs/TYPESCRIPT.md,
// "Commands, menus and dialogs"). Import them from '@able.online/aluminium'.

import type { AlertButton, AlertOptions, Child, Dynamic, Signal, WindowHandle } from './index.js';
import type { IconName } from './ui.js';

/** What a command's `confirm` asks before the command runs. */
export type Confirmation = Omit<AlertOptions, 'suppression' | 'window'>;

/** What a command and a menu's own item both have. `Args` is what its handler gets. */
export interface CommandLook<Args extends unknown[] = []> {
  title: Dynamic<string>;
  icon?: Dynamic<IconName | null>;
  /**
   * The keys that run it from anywhere in the window: `'primary+shift+k'`,
   * where `primary` is Command on a Mac and Control elsewhere. The others
   * are `shift`, `control`, `alt` and `meta`.
   */
  shortcut?: string;
  /**
   * `'destructive'` is drawn as a warning. `'about'`, `'settings'` and
   * `'quit'` go where the platform has them. Default: `'normal'`.
   */
  role?: 'normal' | 'destructive' | 'about' | 'settings' | 'quit';
  /** What it does, in a sentence: a tooltip, and for screen readers. */
  help?: Dynamic<string>;
  /** Whether it can be chosen. Default: `true`. */
  enabled?: Dynamic<boolean>;
  /** Shows a check mark, or none; without it the item has no place for one. */
  checked?: Dynamic<boolean>;
  /**
   * Chosen. A menu that is open keeps what it showed: the handler that runs
   * is the one it had then, even if the app has replaced it since.
   */
  onInvoke: (...args: Args) => void;
}

/** A command: a menu bar item, and what a toolbar or context menu names by its `id`. */
export interface Command extends CommandLook {
  /** Its name among all of the app's commands. */
  id: string;
  /**
   * Asked before it runs, wherever it was chosen. It runs if the answer is
   * a button of the role `default` or `destructive`.
   */
  confirm?: Confirmation;
}

/** An item of the menu bar: a command, a submenu, or the id of a command. */
export type CommandEntry =
  | string
  | Command
  | { submenu: Dynamic<string>; items: readonly (CommandEntry | null | undefined | false)[] }
  | null
  | undefined
  | false;

/** A menu of the menu bar, or a part of one of the standard ones. */
export interface CommandGroup {
  group: 'app' | 'file' | 'edit' | 'view' | 'window' | 'help' | { title: Dynamic<string> };
  items: readonly CommandEntry[];
}

/** A window's `commands`. */
export interface CommandsOptions {
  /** The platform's own Edit and Window menus and Quit: all, or by name. Default: `false`. */
  standard?: boolean | { edit?: boolean; window?: boolean; quit?: boolean };
  groups?: readonly CommandGroup[];
}

/** An item of a context menu's own. */
export interface MenuItem<Keys = never> extends CommandLook<[Keys] extends [never] ? [] : [keys: Keys]> {
  /** Asked before it runs; not on a row's menu, which asks with `showAlert`. */
  confirm?: [Keys] extends [never] ? Confirmation : never;
}

/**
 * An entry of a context menu: an item, the id of a command, a submenu or a
 * separator. On rows, `Keys` is what the handlers get: the keys of the rows
 * the menu was opened for.
 */
export type MenuEntry<Keys = never> =
  | string
  | MenuItem<Keys>
  | { submenu: Dynamic<string>; items: readonly MenuEntry<Keys>[] }
  | { separator: true }
  | null
  | undefined
  | false;

/** Where a toolbar puts an item. Default: where the platform has such an item. */
export type ToolbarPlacement = 'navigation' | 'primary' | 'secondary' | 'principal' | 'search';

/** An item of a window's toolbar. */
export type ToolbarItem =
  | { command: string; placement?: ToolbarPlacement }
  | {
      /** The text searched for. A signal gets what the user types. */
      search: Dynamic<string>;
      prompt?: Dynamic<string>;
      onSearch?: (text: string) => void;
      placement?: ToolbarPlacement;
      /** Tells two search fields apart: what was typed in one never reaches the other. */
      id?: string;
    }
  | {
      /** The index chosen. A signal gets the user's choice. */
      choice: Dynamic<number>;
      options: Dynamic<readonly (string | { title: string; icon?: IconName })[]>;
      onChoose?: (index: number) => void;
      placement?: ToolbarPlacement;
      id?: string;
    }
  | { flexibleSpace: true }
  | { separator: true }
  | null
  | undefined
  | false;

/** Run the command `id` as its menu item would, its `confirm` included. A disabled one does nothing. */
export function invokeCommand(id: string): void;

/** Options for {@link openFileDialog}. */
export interface OpenFileOptions {
  /** Additional text where the platform supports it. */
  message?: string;
  title?: string;
  /** Without the dot: `['png', 'jpg']`. Default: every file. */
  allowedExtensions?: readonly string[];
  /** Default: `false`. */
  multiple?: boolean;
  /** Choose directories, not files. Default: `false`. */
  directories?: boolean;
  /** A window of its own, or a sheet of its window where there are any. Default: `'modal'`. */
  presentation?: 'modal' | 'sheet';
  /** The window it belongs to. Default: the one whose handler is running, or the only one. */
  window?: WindowHandle;
}

/** Options for {@link saveFileDialog}. */
export interface SaveFileOptions extends Omit<OpenFileOptions, 'multiple' | 'directories'> {
  defaultFilename?: string;
}

/**
 * A path the user chose: text, or the platform's own units where it is not
 * Unicode (bytes, or on Windows 16-bit ones).
 */
export type ChosenPath = string | Uint8Array | Uint16Array;

/** Ask the user for files to open: their paths, none when cancelled. */
export function openFileDialog(options?: OpenFileOptions): Promise<ChosenPath[]>;

/** Ask the user where to save: a path, or `null` when cancelled. */
export function saveFileDialog(options?: SaveFileOptions): Promise<ChosenPath | null>;

/** An open dialog, from {@link showDialog}. */
export interface Dialog {
  readonly isOpen: boolean;
  /** Close it, as if the user had dismissed it. */
  close(): void;
  /** Resolves once, when it is gone: the action's index, or `null` when dismissed. */
  readonly closed: Promise<number | null>;
}

/** Options for {@link showDialog}. */
export interface DialogOptions {
  title: string;
  /** Builds what is in it. It gets the dialog, for a button that closes it. */
  content: (dialog: Dialog) => Child;
  /** The buttons below the content. Without any the content closes it. */
  actions?: readonly AlertButton[];
  /**
   * What closes it beside its buttons. With `'explicit'` nothing does: give
   * the user a way out. Default: `'outsideOrEscape'`.
   */
  dismissal?: 'outsideOrEscape' | 'escapeOnly' | 'explicit';
  /**
   * What the window's toolbar does meanwhile. With `'active'` its buttons and
   * menus work; its search fields do not, as the keyboard stays in the
   * dialog. Default: `'blocked'`, nothing in it reacts.
   */
  toolbar?: 'blocked' | 'active';
  window?: WindowHandle;
}

/** Show a dialog around a view of the app's own, with `actions` below it. */
export function showDialog(options: DialogOptions): Dialog;

/** Options for {@link showToast}. */
export interface ToastOptions {
  message: string;
  action?: { title: string; onInvoke: () => void };
  /** How long it stays, in milliseconds. */
  timeout?: number;
  window?: WindowHandle;
}

/** Show a short message that goes away by itself. */
export function showToast(options: string | ToastOptions): void;

/** Options for {@link announce}. */
export interface AnnounceOptions {
  /**
   * `'polite'` waits until the screen reader has read what it is reading.
   * `'assertive'` goes before what waits: only for what the user has to hear
   * now, such as a lost connection. Default: `'polite'`.
   */
  priority?: 'polite' | 'assertive';
  /**
   * The window it concerns. Default: the one whose handler is running, or
   * the only one; the app when neither tells.
   */
  window?: WindowHandle;
}

/**
 * Have a screen reader read `message` out, without moving the focus: a
 * finished task, a number of results. An empty message does nothing.
 * Give the view that shows the message the role `'status'`; Aluminium asks
 * for nothing to be read when its text changes, only for the message, once. A
 * toast announces itself.
 *
 * `false` when nothing is sent to be read: an empty message, a closed window,
 * an app that does not run (before the `run()` root is built, or after the
 * app has ended), or a platform without `capabilities.announcements`. `true`
 * does not say that a screen reader is running.
 */
export function announce(message: string, options?: AnnounceOptions): boolean;
