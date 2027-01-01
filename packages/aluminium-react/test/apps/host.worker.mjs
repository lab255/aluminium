// What the test apps need of Node and Bun, where an app runs in a worker.
import { setFlagsFromString } from 'node:v8';
import { runInNewContext } from 'node:vm';
import { parentPort, workerData } from 'node:worker_threads';

export const params = new URL(workerData.entry).searchParams;
const channel = new BroadcastChannel(params.get('channel'));

export function collected() {
  if (typeof Bun !== 'undefined') Bun.gc(true);
  else {
    setFlagsFromString('--expose-gc');
    const gc = runInNewContext('gc');
    gc();
    gc();
  }
  return process.memoryUsage().heapUsed;
}

export const turn = () => new Promise((done) => setImmediate(done));

export const renderer = () => import('../../renderer.js');

/** Let the test call `run(name, args)`, and give it the `log` as the app ends. */
export function answer(run, log) {
  channel.onmessage = async ({ data }) => {
    if (data.call === undefined) return;
    let said;
    try {
      said = { id: data.id, value: await run(data.call, data.args) };
    } catch (e) {
      said = { id: data.id, error: String(e?.stack ?? e) };
    }
    channel.postMessage(said);
  };
  channel.unref?.();
  parentPort.on('message', ({ type }) => {
    if (type === 'stop') channel.postMessage({ ended: log });
  });
}
