// A small app for main.mjs: a button, a field, a dialog. It says on stdout what
// it hears.
import { writeSync } from 'node:fs';
import { Button, Column, Surface, Text, TextInput, run, showAlert } from '@able.online/aluminium';

const say = (line) => writeSync(1, `SAY ${line}\n`);
const title = new URL(import.meta.url).searchParams.get('title') ?? 'Probe One';
if (title === 'Probe Broken') throw new Error('meant: the code does not load');

// Once: the driver presses nothing before the pointer is heard of at all.
let over = false;
const hovered = () => {
  if (!over) say('over');
  over = true;
};

run({ title, width: 420, height: 420 }, () =>
  Column(
    Surface(Text('Come here')).onHover(hovered),
    Button('Press').onClick(() => say('pressed')),
    TextInput().placeholder('Type here').accessibilityLabel('Type here').onInput((text) => say(`typed ${text}`)),
    Button('Ask').onClick(async () => {
      const answer = await showAlert({
        title: 'Shall it go on?',
        buttons: [{ title: 'Go on', role: 'default' }, { title: 'Not now', role: 'cancel' }],
      });
      say(`answer ${answer}`);
    }),
    Button('Fail').onClick(() => {
      say('fails');
      throw new Error('meant: a handler that throws');
    }),
    Button('Ask and leave').onClick(() => {
      void showAlert({ title: 'Is it still there?', buttons: [{ title: 'Yes', role: 'default' }] });
      // Once the dialog is there, as the driver sees.
      setTimeout(() => {
        say('leaves');
        process.exit(7);
      }, 3000);
    }),
    Button('Leave').onClick(() => {
      say('leaves');
      process.exit(7);
    }),
  ).padding(16).gap(8));
