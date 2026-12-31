// What a version that did not start, or was replaced, left to be called.
import { computed, createScope, Dyn, effect, keep, onReload, run, showAlert, signal, ui, useWindow } from 'aluminium';
import type { WindowHandle } from 'aluminium';

/** Longer than a version may take to load: these are to be there when it comes. */
const LONG = 1000;

const version = 'one';
interface Shared {
  log: string[];
  later: (() => void)[];
  win?: WindowHandle;
  timer?: ReturnType<typeof setTimeout>;
  /** What a version gave away, for whatever version calls it. */
  given?: { make: () => () => number; effect: () => unknown; start: () => unknown };
}
const shared: Shared = ((globalThis as { shared?: Shared }).shared ??= { log: [], later: [] });
const { log } = shared;
console.warn = () => {};
const shown = signal('');
const count = keep('count', () => signal(0));
/** Something with a timer of its own, which `dispose` stops. */
const resource = (key: string) =>
  keep(key, () => {
    const r = { timer: setTimeout(() => log.push(`${key} of ${version} fired`), LONG) };
    return r;
  }, { dispose: (r) => { log.push(`${version} disposes`); clearTimeout(r.timer); } });
const later = () => new Promise<void>((resolve) => shared.later.push(resolve));
const follow = () => {
  effect(() => { log.push(`effect of ${version} at ${count.get()}`); });
  const double = computed(() => count.get() * 2);
  createScope().run(() => effect(() => { log.push(`scope of ${version} at ${double.get()}`); }));
};
const give = () => {
  shared.given = {
    make: () => {
      effect(() => { log.push(`effect of ${version}`); });
      createScope().run(() => effect(() => { log.push(`scope of ${version}`); }));
      return computed(() => count.get()).get;
    },
    effect: effect.bind(null, () => { log.push(`bound effect of ${version}`); }),
    start: setTimeout.bind(null, () => log.push(`bound timer of ${version}`), 5),
  };
};
/** In a scope of the version that runs, which owns what is made in it. */
const use = () => createScope().run(() => {
  const get = shared.given!.make();
  shared.given!.effect();
  shared.given!.start();
  effect(() => { get(); log.push(`read by ${version}`); });
});
const names = ['Ada'];
for (const name of names) signal(name);
// module

run({ title: 'Rights' }, () => {
  shared.win = useWindow();
  return ui.VStack(
    {},
    ui.Text({ text: shown }),
    ui.Button({ label: 'Start', onInvoke: () => { shared.timer = setTimeout(() => log.push(`the timer of ${version}`), LONG); } }),
    ui.Button({ label: 'Go on', onInvoke: () => shared.later.splice(0).forEach((f) => f()) }),
    ui.Button({ label: 'Give', onInvoke: give }),
    ui.Button({ label: 'Use', onInvoke: use }),
    ui.Button({ label: 'Add', onInvoke: () => count.update((n) => n + 1) }),
    ui.Button({ label: 'Log', onInvoke: () => { shown.set(log.join('; ') || 'nothing'); log.length = 0; } }),
  );
});
