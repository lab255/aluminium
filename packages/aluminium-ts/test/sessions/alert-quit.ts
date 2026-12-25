// An alert still on show when the app quits: its promise resolves to null.
// Nothing is left to show the answer in, so it is thrown, which a host
// counts among the app's errors.
import { run, showAlert, ui } from 'aluminium';

run({ title: 'Quit' }, () =>
  ui.Page({}, ui.Button({
    label: 'Ask',
    onInvoke: async () => {
      const answer = await showAlert({ title: 'ask', behavior: 'nonBlocking' });
      throw new Error(`answered ${answer}`);
    },
  })),
);
