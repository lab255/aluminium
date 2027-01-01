// Signals that turn out to be several while a version starts.
import { keep, onReload, run, signal, Text, ui } from 'aluminium';
import type { Signal } from 'aluminium';
import { names } from './names.ts';

const log: string[] = ((globalThis as { log?: string[] }).log ??= []);
const shown = signal('');
/** All of them are equal, so a write changes nothing: the text is changed in place. */
interface Draft { text: string }
const same = { equals: () => true };
const rows: { name: string; read: string; draft: Signal<Draft> }[] = [];
/** What it reads as it is made stays in the row. */
function row(name: string) {
  const draft = signal<Draft>({ text: '' }, same);
  rows.push({ name, read: draft.peek().text || 'empty', draft });
}
const kept = keep('kept', () => (log.push('makes'), {}), { dispose: () => log.push('drops') });
onReload(() => log.push('ends'));
log.push('loads');
// at the top level
for (const name of names) row(name);
// module

run({ title: 'Ambiguous' }, () => {
  log.push('root');
  // root
  return ui.VStack(
    {},
    ui.Text({ text: shown }),
    ...rows.map(({ name, read }) => Text(`${name} reads ${read}`)),
    ui.Button({ label: 'Write', onInvoke: () => rows.forEach((r) => (r.draft.peek().text = `${r.name} draft`)) }),
    ui.Button({ label: 'Show', onInvoke: () => shown.set(rows.map((r) => `${r.name}: ${r.draft.peek().text}`).join(', ')) }),
    ui.Button({ label: 'Log', onInvoke: () => { shown.set(log.join(', ')); log.length = 0; } }),
  );
});
