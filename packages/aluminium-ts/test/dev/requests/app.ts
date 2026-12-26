// What the old code waits for when it is replaced, and what the user may
// still choose of it.
import { run, showAlert, showDialog, signal, Text, ui } from 'aluminium';

const log: string[] = ((globalThis as { log?: string[] }).log ??= []);
const version = 'one';
const shown = signal('');

const ask = async () => {
  const answer = await showAlert({ title: 'Sure?', buttons: ['Yes', 'No'] });
  log.push(`${version} answered ${answer}`);
};
const dialog = async () => {
  const answer = await showDialog({ title: 'Edit', content: () => ui.Text({ text: `in ${version}` }) }).closed;
  log.push(`${version} closed ${answer}`);
};

run({
  title: 'Requests',
  commands: {
    groups: [{
      group: { title: 'Things' },
      items: [{ id: 'say', title: 'Say', onInvoke: () => log.push(`${version} says`) }],
    }],
  },
}, () =>
  ui.VStack(
    {},
    ui.Text({ text: shown }),
    ui.Button({ label: 'Ask', onInvoke: ask }),
    ui.Button({ label: 'Dialog', onInvoke: dialog }),
    ui.Button({ label: 'Log', onInvoke: () => { shown.set(log.join(', ') || 'nothing'); log.length = 0; } }),
    Text('menu').contextMenu([{ title: 'Old', onInvoke: () => log.push(`${version} chosen`) }]),
  ));
