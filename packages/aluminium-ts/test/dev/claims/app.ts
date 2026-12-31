// What a version does to what is not its own: another one's timers, and what
// is kept.
import { keep, onReload, run, signal, ui } from 'aluminium';

const version = 'one';
/** Longer than a version may take to load: a timer is to be there when it comes. */
const LONG = 1000;
const log: string[] = ((globalThis as { log?: string[] }).log ??= []);
console.warn = (text: string) => log.push(text.replace(/:\d+\)/, ')'));
const shown = signal('');
interface Shared {
  timer?: ReturnType<typeof setTimeout>;
  beat: ReturnType<typeof setInterval>;
  beats: number;
  later: (() => void)[];
}
const shared = keep('shared', (): Shared => {
  const s: Shared = { beat: setInterval(() => s.beats++, 10), beats: 0, later: [] };
  return s;
}, { dispose: (s) => clearInterval(s.beat) });
// module

run({ title: 'Claims' }, () => {
  // root
  return ui.VStack(
    {},
    ui.Text({ text: shown }),
    ui.Button({ label: 'Start', onInvoke: () => { shown.set('pending'); shared.timer = setTimeout(() => shown.set(`the timer of ${version}`), LONG); } }),
    ui.Button({ label: 'Stop', onInvoke: () => clearTimeout(shared.timer) }),
    ui.Button({ label: 'Beats', onInvoke: () => { shown.set(shared.beats > 0 ? 'it beats' : 'it is still'); shared.beats = 0; } }),
    ui.Button({ label: 'Wait', onInvoke: () => { void new Promise<void>((resolve) => shared.later.push(resolve)).then(() => {
      // late
    }); } }),
    ui.Button({ label: 'Go on', onInvoke: () => shared.later.splice(0).forEach((f) => f()) }),
    ui.Button({ label: 'Log', onInvoke: () => { shown.set(log.join('; ') || 'nothing'); log.length = 0; } }),
  );
});
