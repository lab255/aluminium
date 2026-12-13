// A host-lifecycle fixture: the app's worker exits (code 7) when the
// button is clicked, after the app has started.
import { Column, Button, run } from 'aluminium';

run({ title: 'Exit on click', width: 240, height: 120 }, () =>
  Column(Button('Exit').onClick(() => process.exit(7))).padding(20),
);
