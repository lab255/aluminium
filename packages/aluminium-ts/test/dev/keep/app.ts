// What outlives a reload, and what ends with the version that made it.
import { keep, onReload, run, signal, Text, ui } from 'aluminium';
import { connect } from './pinned/connection.ts';

const log: string[] = ((globalThis as { log?: string[] }).log ??= []);
const version = 'one';
const shown = signal('');
const beat = keep('beat', () => signal(''));

const connection = keep('connection', connect, {
  dispose: (c) => (log.push(`${version} closes ${c.id}`), c.close()),
  bind: (c) => {
    log.push(`${version} binds ${c.id}`);
    c.onTick = () => log.push(`${version} hears ${c.id}`);
    return () => {
      log.push(`${version} lets go`);
      c.onTick = null;
    };
  },
});
const counter = keep('counter', () => signal(0));
onReload(() => log.push(`${version} ends`));
log.push(`${version} loads`);

setInterval(() => beat.set(version), 10);

run({ title: 'Keep' }, () =>
  ui.VStack(
    {},
    ui.Text({ text: shown }),
    Text(() => `beat ${beat.get()}`),
    Text(() => `kept ${counter.get()}`),
    ui.Button({ label: 'Count', onInvoke: () => counter.set(counter.get() + 1) }),
    ui.Button({ label: 'Tick', onInvoke: () => connection.tick() }),
    ui.Button({ label: 'Log', onInvoke: () => { shown.set(log.join(', ')); log.length = 0; } }),
  ));
