// A host-lifecycle fixture: an alert is pending when the app stops, and its
// handler goes on after that, each button's in its own way.
import { Button, Column, createScope, run, showAlert } from 'aluminium';

const ask = () => showAlert({ title: 'ask', behavior: 'nonBlocking' });

run({ title: 'Pending', width: 240, height: 240 }, () =>
  Column(
    Button('Dispose').onClick(async () => {
      const scope = createScope();
      try {
        await ask();
      } finally {
        await null;
        scope.dispose();
      }
    }),
    Button('Leak').onClick(async () => {
      try {
        await ask();
      } finally {
        await null;
        createScope();
      }
    }),
    Button('Hang').onClick(async () => {
      await ask();
      await new Promise(() => {});
    }),
    Button('Spin').onClick(async () => {
      await ask();
      for (;;) await null;
    }),
    Button('Exit').onClick(async () => {
      await ask();
      process.exit(0);
    }),
  ),
);
