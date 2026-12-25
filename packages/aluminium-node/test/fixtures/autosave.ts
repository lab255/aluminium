// A native run under Node: a window with `autosave` opens where the last
// run left it. Prints the content size it opened with; the first run then
// has the addon's resize probe resize the window from the UI thread, as a
// user's drag would, which AppKit saves. Started twice by
// native-macos.test.mjs with ALUMINIUM_SMOKE_MS, which ends each run.

import { workerData } from 'node:worker_threads';
import { run, ui, useWindowSize } from 'aluminium';
import { loadNative } from '../../native.js';

const TITLE = 'Autosave probe';
const MARKER = 'autosave-marker';
const native = loadNative();
const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));

let size: { get(): { width: number; height: number } } | null = null;

run({ title: TITLE, width: 360, height: 240, autosave: 'aluminium-test-autosave' }, () => {
  size = useWindowSize();
  return ui.Page({}, ui.Text({ text: MARKER }));
});

setTimeout(async () => {
  const show = (what: string) => {
    const { width, height } = size!.get();
    console.log(`autosave: ${what} ${width}x${height}`);
  };
  show('opened');
  if (size!.get().width !== 360) return;
  native.__resizeProbe(workerData.handle, TITLE, 140, 60, MARKER);
  for (let i = 0; i < 100 && size!.get().width === 360; i++) await sleep(20);
  show('resized');
}, 500);
