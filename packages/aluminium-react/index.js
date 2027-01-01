// @able.online/aluminium-react: React for Aluminium apps. docs/REACT.md is its guide.
import { React } from './version.js';
import * as aluminium from '@able.online/aluminium';
import { createScope, effect, untrack } from '@able.online/aluminium/reactive.js';
import { host, ThemeContext } from './host.js';
import { Container, containerView, contentOf, portalInto, refreshes, renderAsReactDoes, Root, slotOf } from './renderer.js';
import { Text } from './ui.js';

export * from './ui.js';
export { List, Sidebar, Table } from './rows.js';
/** Builders in the `@able.online/aluminium` package, and components here (views.d.ts). */
export const TextArea = host('TextArea');
export const Image = host('Image');
export const Shape = host('Shape');
export const Box = host('Box');
export const Scroll = host('Scroll');
export const Spacer = host('Spacer');
export { flushSync } from './renderer.js';
export {
  announce,
  batch,
  capabilities,
  cellStyle,
  cellWidth,
  computed,
  designKit,
  invokeCommand,
  openFileDialog,
  registerFont,
  RowStore,
  saveFileDialog,
  showAlert,
  showToast,
  signal,
} from '@able.online/aluminium';

const { Children, createContext, createElement, Fragment, StrictMode, use, useCallback, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } = React;
const seam = aluminium.__renderer;

/** The window that a component is in, as the `@able.online/aluminium` package keeps it. */
const WindowContext = createContext(null);

function needWindow(what) {
  const win = use(WindowContext);
  if (win === null) throw new Error(`${what}() is for components that run() shows`);
  return win;
}

function inWindow(element, win) {
  const shown = createElement(WindowContext, { value: win }, element);
  // At the first render React sets effects up twice only where StrictMode is the outermost.
  return element?.type === StrictMode ? createElement(StrictMode, null, shown) : shown;
}

/** Declare a window that shows `element`, at the top level of a module. */
export function run(options, element) {
  // On Node and Bun dev mode compiles the app's modules so that they connect it (refresh.js).
  if (seam.inDevMode() && !refreshes()) throw new Error("dev mode does not reload React apps here yet: start this one without 'dev'");
  const { updates, ...others } = options ?? {};
  if (updates !== undefined && updates !== 'sync' && updates !== 'react') {
    throw new TypeError(`run(): invalid updates ${JSON.stringify(updates)}: expected 'sync' or 'react'`);
  }
  const root = new Root(element, inWindow);
  aluminium.run(others, () => contentOf(root));
  if (updates === 'react') renderAsReactDoes();
  return root;
}

// ---------------------------------------------------------------------------
// Hooks.

/** The value of a signal or `computed`, now and as it changes. */
export function useSignal(signal) {
  if (typeof signal?.get !== 'function' || typeof signal.peek !== 'function') throw new TypeError('useSignal(): expected a signal or a computed');
  const subscribe = useCallback(
    (changed) => {
      const scope = createScope();
      scope.run(() =>
        effect(() => {
          signal.get();
          untrack(changed);
        }),
      );
      return () => scope.dispose();
    },
    [signal],
  );
  return useSyncExternalStore(subscribe, () => signal.peek());
}

/** The window's handle: `setTitle`, `focus`, … and what `showAlert` takes as its `window`. */
export const useWindow = () => needWindow('useWindow').handle;

/** The size of the window's content: `{ width, height }`. */
export const useWindowSize = () => useSignal(needWindow('useWindowSize').size);

/** 'light' or 'dark', as the window is shown. */
export const useAppearance = () => useSignal(needWindow('useAppearance').appearance);

/** 'compact', 'medium' or 'expanded'. A component renders again only when that changes. */
export function useBreakpoint() {
  const { size } = needWindow('useBreakpoint');
  const name = useMemo(() => ({ get: () => seam.breakpoint(size.get().width), peek: () => seam.breakpoint(size.peek().width) }), [size]);
  return useSignal(name);
}

// ---------------------------------------------------------------------------
// Components that are no kind of the core's.

/** What is directly in it is under a theme of its own. It adds no view. */
export function ThemeScope({ theme, children }) {
  const value = useMemo(() => {
    aluminiumScope(theme);
    return { theme };
  }, [theme]);
  return createElement(ThemeContext, { value }, withoutWords(children));
}
/** A bare string is a Text, which has to be a component to have a theme. */
const withoutWords = (children) =>
  Children.map(children, (child) => {
    if (typeof child === 'string' || typeof child === 'number') return createElement(Text, null, child);
    if (child?.type === Fragment) return createElement(Fragment, { key: child.key }, withoutWords(child.props.children));
    return child;
  });
/** Whether it is a theme is known there. */
function aluminiumScope(theme) {
  try {
    aluminium.ThemeScope({ theme }, '');
  } catch (e) {
    throw e instanceof Error ? e : new TypeError(`<ThemeScope>: ${e.message}`);
  }
}

/**
 * Show `children` in another place: the children of the component that a ref
 * is of, or its slot `slot` (`{ in: ref.current, slot }`).
 */
export function createPortal(children, place, key) {
  const [handle, slot] = place !== null && typeof place === 'object' && 'in' in place ? [place.in, place.slot] : [place, undefined];
  return portalInto(children, slotOf(handle, slot), key ?? null);
}

/** A dialog that is open while this is shown. */
export function Dialog({ title, actions, dismissal, toolbar, onClose, children }) {
  const win = needWindow('<Dialog>');
  const [container] = useState(() => new Container());
  const latest = useRef(null);
  useLayoutEffect(() => {
    latest.current = { title, actions, dismissal, toolbar, onClose };
  });
  useLayoutEffect(() => {
    let dialog = null;
    let there = true;
    // With the turn's batch: StrictMode mounts twice in one turn, and shows one dialog.
    seam.beforeFlush(container, () => {
      if (!there) return;
      const { title, actions, dismissal, toolbar } = latest.current;
      dialog = seam.showDialog({ title, actions, dismissal, toolbar, window: win.handle, content: () => containerView(container) });
      dialog.closed.then((action) => {
        if (there) latest.current.onClose?.(action);
      });
    });
    return () => {
      there = false;
      if (!dialog?.isOpen) return;
      // The core takes what is in it out with it.
      container.close();
      dialog.close();
    };
  }, [container, win]);
  return portalInto(children, container);
}
