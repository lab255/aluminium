// A host-lifecycle fixture: a clock that nobody stops, of 1 ms, so that it
// ticks between the app's end and its worker's. `?clock=` says what it does.
import { workerData } from 'node:worker_threads';
import { Button, Column, Dyn, onCleanup, run, signal, Text } from 'aluminium';

// Not of import.meta.url, which has no query on Bun.
const what = new URL(workerData.entry).searchParams.get('clock');
let over = false;

run({ title: 'Clock', width: 240, height: 240 }, () => {
  let time;
  // Before the signal's own clean-up and after it: one of the two finds it gone.
  const use = () => what === 'cleanup' && time.set(1);
  onCleanup(use);
  time = signal(0);
  onCleanup(use);
  onCleanup(() => (over = true));

  if (what === 'signal') setInterval(() => time.set(time.peek() + 1), 1);
  if (what === 'other') {
    setInterval(() => {
      if (over) throw new TypeError('not of a signal');
    }, 1);
  }

  const version = signal(0);
  let first;
  return Column(
    Text(() => `at ${time.get()}`),
    // Its signal goes with the rebuild, and the app runs on.
    Dyn(() => {
      const mine = signal(0);
      first ??= mine;
      return Text(`version ${version.get()}`);
    }),
    Button('Use a dead one').onClick(() => {
      version.set(1);
      setTimeout(() => first.set(1), 1);
    }),
  );
});
