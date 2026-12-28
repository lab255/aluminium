// A native run under Node: the app's code busy-loops in its worker, for 200 ms
// and until the resize is over (a loaded machine takes its time), while the addon's resize probe resizes the window from the UI
// thread. The resize, and the core's relayout that moves the marker label
// to the new bottom edge, must finish while the loop is still running.
// Prints `busy-resize: ok` and the timings; any failed check is thrown,
// which the host reports and turns into exit code 1. Started by
// native-macos.test.mjs with ALUMINIUM_SMOKE_MS, which ends the run.

import { workerData } from 'node:worker_threads';
import { run, Column, Text, useWindowSize } from 'aluminium';
import { loadNative } from '../../native.js';

const TITLE = 'Busy resize probe';
const MARKER = 'probe-marker';
const native = loadNative();

let size: { get(): { width: number; height: number } } | null = null;

run({ title: TITLE, width: 400, height: 300 }, () => {
  size = useWindowSize();
  return Column(Text('The app is busy for 200 ms'), Text(MARKER)).justify('end').padding(12);
});

function check(condition: boolean, what: string, detail: unknown) {
  if (!condition) throw new Error(`busy-resize: ${what}: ${JSON.stringify(detail)}`);
}

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));

setTimeout(async () => {
  // Grow the window unless a frame the backend restored from an earlier
  // run is already large; shrink it then.
  const start = size!.get();
  const dw = start.width < 800 ? 240 : -240;
  const dh = start.height < 600 ? 180 : -180;
  const busyStart = Date.now();
  let probed = false;
  // Where the resize waits for this loop, it is never over in it.
  const over = () => Date.now() - busyStart >= 200 && native.__resizeProbeResult(workerData.handle);
  while (!over() && Date.now() - busyStart < 5000) {
    // App code that does not yield. 50 ms in, it asks the UI thread for
    // the resize (queued from this thread, no waiting) and loops on.
    if (!probed && Date.now() - busyStart >= 50) {
      native.__resizeProbe(workerData.handle, TITLE, dw, dh, MARKER);
      probed = true;
    }
  }
  const busyEnd = Date.now();
  let record = null;
  for (let i = 0; i < 100 && record === null; i++) {
    const json = native.__resizeProbeResult(workerData.handle);
    record = json ? JSON.parse(json) : null;
    if (record === null) await sleep(20);
  }
  check(record !== null && !record.error, 'the probe ran', record);
  const timings = {
    busy: busyEnd - busyStart,
    queuedAfterBusyStart: record.queued - busyStart,
    waitedOnUiThread: record.started - record.queued,
    resizeTook: record.finished - record.started,
    finishedBeforeBusyEnd: busyEnd - record.finished,
  };
  check(timings.queuedAfterBusyStart >= 0, 'the resize was queued during the busy loop', timings);
  check(record.finished < busyEnd, 'the resize finished before the busy loop ended', timings);
  const [width, height] = record.content;
  check(
    width === record.contentBefore[0] + dw && height === record.contentBefore[1] + dh,
    'the window has its new size',
    record,
  );
  check(
    record.markerBefore !== null &&
      record.markerAfter !== null &&
      Math.abs(record.markerAfter[1] - record.markerBefore[1] - dh) < 1,
    'the core relaid the content out during the resize (the bottom label moved by as much as the window height changed)',
    record,
  );
  // The app hears of the new size once it is free again.
  for (let i = 0; i < 100; i++) {
    const s = size!.get();
    if (s.width === width && s.height === height) {
      console.log(`busy-resize: ok ${JSON.stringify(timings)}`);
      return;
    }
    await sleep(20);
  }
  check(false, 'the app was told the new size', size!.get());
}, 500);
