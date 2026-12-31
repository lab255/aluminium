import { run, signal, ui } from 'aluminium';
import './tools.mjs';

run({ title: 'Counter', width: 320, height: 220 }, () => {
  const count = signal(0);
  return ui.Page({},
    ui.Text({ role: 'largeTitle', text: () => `Count: ${count.get()}` }),
    ui.Button({ label: '+1', onInvoke: () => count.set(count.get() + 1) }));
});
