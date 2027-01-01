// Fast Refresh: after a reload in dev mode React goes on with the new code, and what
// a component keeps stays. The modules of an app are compiled so that they tell their
// components here (host/jsx.js of `@able.online/aluminium`). Nothing else imports this:
// an app that is not in dev mode has none of it.
//
// A component is known by its file and its name. `react-refresh` tells whether the new
// one can have the state of the old one, by the hooks that both call. The reconciler
// does the rest: it renders the new one in the place of the old, with all effects anew.
import { React } from './version.js';
import runtime from 'react-refresh/runtime';
import { __renderer as seam } from '@able.online/aluminium';
import { flush, react, refreshWith } from './renderer.js';

/** React's production build cannot do it: there each reload starts with new state. */
const works = typeof runtime.performReactRefresh === 'function';

/** What the versions told that are not shown yet: one may fail, and then nothing has it. */
let told = [];
let shownMark = 0;

export function register(type, id, mark) {
  if (!works) return;
  if (mark === shownMark) runtime.register(type, id);
  else told.push({ type, id, mark });
}
export const sign = works ? runtime.createSignatureFunctionForTransform : () => (type) => type;

/** `createContext`, for the modules of an app (react-dev.js). */
export const createContext = (value) =>
  seam.lasting(
    () => React.createContext(value),
    (context) => {
      // Between two renders this is what it gives where there is no provider.
      let other = value;
      return () => {
        const now = context._currentValue;
        context._currentValue = context._currentValue2 = other;
        other = now;
      };
    },
  );

/** The roots that are to go on, by React's own: what each shows from now on. */
const waiting = new Map();
/** The names of components on the screen that begin anew. */
const anew = new Set();

const HOOK = '__REACT_DEVTOOLS_GLOBAL_HOOK__';
/** `react-refresh` hears of our roots where React's tools would, but in an object of its own. */
function connect() {
  const own = {};
  runtime.injectIntoGlobalHook(own);
  const hook = own[HOOK];
  const { inject } = hook;
  hook.inject = (internals) =>
    inject.call(hook, {
      ...internals,
      // What the root shows, and what has changed in it, is one render: the new code
      // never gets the old props of the outermost component.
      scheduleRefresh(root, update) {
        settle();
        next(root);
        if (update.staleFamilies.size > 0) findStale(root.current, update.staleFamilies);
        internals.scheduleRefresh(root, update);
      },
      // One that failed, and shows nothing.
      scheduleRoot: next,
    });
  const before = Object.getOwnPropertyDescriptor(globalThis, HOOK);
  Object.defineProperty(globalThis, HOOK, { value: hook, configurable: true, writable: true });
  try {
    react.injectIntoDevTools();
  } finally {
    if (before) Object.defineProperty(globalThis, HOOK, before);
    else delete globalThis[HOOK];
  }
}
if (works) connect();

/** Whatever effects are still due run before the code is another. */
function settle() {
  while (react.flushPassiveEffects());
}
function next(root) {
  waiting.get(root)?.();
  waiting.delete(root);
}

function findStale(fiber, stale) {
  for (let one = fiber; one !== null; one = one.sibling) {
    const family = one.type && runtime.getFamilyByType(one.type);
    if (family && stale.has(family)) anew.add(`<${one.type.displayName ?? one.type.name ?? one.type.type?.name ?? 'a component'}>`);
    if (one.child !== null) findStale(one.child, stale);
  }
}

refreshWith({
  /** Do all that the roots there are have to do now: render what was asked for, and its effects. */
  settle() {
    do flush();
    while (react.flushPassiveEffects());
  },
  /** `show` puts what the root `fiber` is to show from now on in React's queue. */
  take: (fiber, show) => waiting.set(fiber, show),
  /** Show it, by the code with `mark`. Returns the components that began anew. */
  shown(mark) {
    if (mark === shownMark) return [];
    shownMark = mark;
    for (const { type, id, mark: by } of told.splice(0)) if (by === mark) runtime.register(type, id);
    settle();
    if (works) runtime.performReactRefresh();
    // Those with nothing in them that is known.
    for (const root of [...waiting.keys()]) next(root);
    flush();
    settle();
    const names = [...anew];
    anew.clear();
    return names;
  },
});
