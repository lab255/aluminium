// What pinned code asks for itself, and what it calls for a version that is over.
import { invokeCommand, keep, run, signal, ui } from 'aluminium';
import { Link } from './pinned/link.ts';

const version = 'one';
const log: string[] = ((globalThis as { log?: string[] }).log ??= []);
// Each is told of once, which other sessions look at.
console.warn = () => {};
const shown = signal('');
const link = keep('link', () => new Link(), { dispose: (l) => l.close() });
// module
const does = (what: string) => ui.Button({ label: what, onInvoke: () => link.soon(what) });

run({
  title: 'Pinned',
  commands: { groups: [{ group: { title: 'Things' }, items: [{ id: 'say', title: 'Say', onInvoke: () => log.push(`${version} says`) }] }] },
}, () =>
  ui.VStack(
    {},
    ui.Text({ text: shown }),
    ...['call', 'tail call', 'timer', 'timer, tail call', 'timer, bound', 'await', 'then', 'then, tail call', 'message'].map(does),
    ui.Button({ label: 'request', onInvoke: () => link.request() }),
    ui.Button({ label: 'request, await', onInvoke: () => { void link.requestAwait(); } }),
    ui.Button({ label: 'settle', onInvoke: () => { setTimeout(() => link.settle(), 0); } }),
    ui.Button({ label: 'set a function', onInvoke: () => { link.onMessage = () => { invokeCommand('say'); }; } }),
    ui.Button({ label: 'set a tail call', onInvoke: () => { link.onMessage = () => invokeCommand('say'); } }),
    ui.Button({ label: 'set a bound one', onInvoke: () => { link.onMessage = invokeCommand.bind(null, 'say'); } }),
    ui.Button({ label: 'set the bare one', onInvoke: () => { link.onMessage = invokeCommand as () => void; } }),
    ui.Button({ label: 'Log', onInvoke: () => { shown.set(log.join('; ') || 'nothing'); log.length = 0; } }),
  ));
