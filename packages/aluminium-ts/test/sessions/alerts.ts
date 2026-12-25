// showAlert(), as alerts.json plays it on QuickJS, Node and Bun.
import { run, showAlert, signal, ui, useWindow } from 'aluminium';
import type { AlertOptions, WindowHandle } from 'aluminium';

const answers = signal<string[]>([]);
const clicks = signal(0);
const silent = signal(false);
let second: WindowHandle;

const ask = (name: string, options: Omit<AlertOptions, 'title'>) => () => {
  void showAlert({ title: name, ...options }).then((answer) => answers.update((a) => [...a, `${name}: ${answer}`]));
};

const YES_NO: AlertOptions['buttons'] = [{ title: 'Yes', role: 'default' }, { title: 'No', role: 'cancel' }];
const PLAIN: AlertOptions['buttons'] = [{ title: 'One' }, { title: 'Two' }];

run({ title: 'Main', width: 500, height: 600 }, () =>
  ui.Page({},
    ui.Button({ label: 'Ask', onInvoke: ask('ask', { buttons: YES_NO }) }),
    ui.Button({ label: 'Ask plainly', onInvoke: ask('plain', { buttons: PLAIN }) }),
    ui.Button({ label: 'Say', onInvoke: ask('say', { behavior: 'nonBlocking', buttons: PLAIN }) }),
    ui.Button({ label: 'Block the app', onInvoke: ask('app', { behavior: 'blockApp', buttons: YES_NO }) }),
    ui.Button({
      label: 'Ask once',
      onInvoke: ask('once', { buttons: YES_NO, suppression: { title: "Don't ask again", checked: silent } }),
    }),
    ui.Button({ label: 'Ask about second', onInvoke: () => ask('elsewhere', { buttons: PLAIN, window: second })() }),
    ui.Button({
      label: 'Ask later',
      onInvoke: async () => {
        await Promise.resolve();
        ask('later', { buttons: PLAIN })();
      },
    }),
    ui.Button({
      label: 'Ask the app later',
      onInvoke: async () => {
        await Promise.resolve();
        ask('app later', { buttons: PLAIN, window: null })();
      },
    }),
    ui.Button({ label: 'Ask the app', onInvoke: ask('own', { buttons: PLAIN, window: null }) }),
    ui.Button({ label: 'Click', onInvoke: () => clicks.update((n) => n + 1) }),
    ui.Text({ text: () => `clicks ${clicks.get()}` }),
    ui.Text({ text: () => `silent ${silent.get()}` }),
    ui.VStack({}, () => answers.get().map((text, key) => ui.Text({ key, text }))),
  ),
);

run({ title: 'Second' }, () => {
  second = useWindow();
  return ui.Page({},
    ui.Button({ label: 'Ask here', onInvoke: ask('here', { behavior: 'nonBlocking', buttons: PLAIN }) }),
  );
});
