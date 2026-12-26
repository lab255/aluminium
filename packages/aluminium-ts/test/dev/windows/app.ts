// How the windows of a version find those of the one before it.
import { run, signal, Text, ui } from 'aluminium';

const query = signal('');

run({
  title: 'Main',
  key: 'main',
  width: 400,
  height: 300,
  toolbar: () => [{ search: query, prompt: 'Find' }],
}, () =>
  ui.VStack({}, Text(() => `find ${query.get()}`), ui.TextInput({ placeholder: 'Main' })));

// The second.
run({ title: 'Second', key: 'second', width: 300, height: 200 }, () =>
  ui.VStack({}, ui.Text({ text: 'second' }), ui.TextInput({ placeholder: 'Second' })));
