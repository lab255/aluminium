// R2 in the signals API: one `Dyn` for two records, with no key.
import { Dyn, run, signal, ui } from 'aluminium';
import { offer } from './tools.mjs';

const models = { a: signal('text a'), b: signal('text b') };
const at = signal('a');
run({ title: 'reuse', width: 500, height: 600 }, () =>
  Dyn(() => {
    const id = at.get();
    const save = (text) => models[id].set(text);
    return ui.Page({}, ui.Text({ text: `record ${id}` }),
      ui.TextInput({ a11yLabel: 'Field', text: models[id] }),
      ui.Button({ label: 'Save', onInvoke: () => save(models[id].peek()) }));
  }));
offer({
  show: (id) => at.set(id),
  state: () => ({ a: models.a.peek(), b: models.b.peek() }),
});
