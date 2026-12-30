// What the package does when the core refuses an op, beside a host that answers
// by the rules of "When an op is refused" in docs/BINDINGS.md. The same on the
// real core: refusals.mjs.

import assert from 'node:assert/strict';
import { test, run as runTests, writes } from './harness.mjs';

let runtime;
/** The batches as they were sent: `{ number, ops }`. */
let sent = [];
/** The ops the core has carried out. */
let done = [];
/** What the core has to say; told by `answer`. */
let events = [];
/** Which ops the core refuses, and why; and which batches it cannot read. */
let wrong = () => false;
let garbled = () => false;
const reported = [];
const ASKS = ['ShowAlert', 'ShowFileDialog', 'ShowDialog'];
globalThis[Symbol.for('aluminium.host')] = {
  attach: (to) => (runtime = to),
  send(json) {
    const [{ Batch: head }, ...ops] = JSON.parse(json);
    assert.deepEqual(Object.keys(head), ['id']);
    const { generation, number } = head.id;
    assert.equal(generation, 1);
    assert.ok(number > (sent.at(-1)?.number ?? 0), 'the numbers go up');
    sent.push({ number, ops });
    if (garbled(ops)) {
      reported.push('the host cannot read it');
      return false;
    }
    for (const [i, op] of ops.entries()) {
      const why = wrong(op);
      if (!why) {
        done.push(op);
        continue;
      }
      const error = why === true ? { UnknownNode: 1 } : why;
      const [[name, fields]] = Object.entries(op);
      const request = ASKS.includes(name) ? fields.id : null;
      const id = writes(op)[0]?.id;
      const stale = id !== undefined && ['items', 'rows', 'selected'].includes(writes(op)[0].name) ? [id] : [];
      events.push({ Rejected: { error, batch: head.id, op: i + 1, node: id ?? null, request, lost: 0, stale } });
    }
    return true;
  },
  report: (context, error) => reported.push(`${context}: ${error}`),
  teardown() {},
  platform: 'macos',
};
const { run, signal, showAlert, showDialog, showToast, useWindow, Text, ui, RowStore, __coverage, __internals } = await import('../index.js');

const turn = () => new Promise((resolve) => setTimeout(resolve, 0));
/** The core's answers arrive, and what the package does about them goes out. */
async function answer() {
  await turn();
  while (events.length > 0) {
    const now = events;
    events = [];
    runtime.dispatch(now);
    await turn();
  }
}

const labels = Array.from({ length: 4 }, (_, i) => signal(`label ${i}`));
const store = new RowStore(['ada', 'bea']);
let window;
run({ title: 'Batches' }, () => {
  window = useWindow();
  return ui.VStack({}, ...labels.map((label) => Text(() => label.get())), ui.List({ items: store, key: (key) => key, row: (title) => ({ title }) }));
});
runtime.start();
await answer();
assert.deepEqual(reported, []);

/** The texts among `ops`, in order. */
const texts = (ops) => ops.flatMap((op) => JSON.stringify(op).match(/"(?:text|toast) \d+[a-z]?"/g) ?? []).map((t) => t.slice(1, -1));
const has = (text) => (op) => JSON.stringify(op).includes(`"${text}"`);
function begin() {
  done = [];
  reported.length = 0;
  wrong = garbled = () => false;
  return sent.length;
}

test('every batch has a name, and the numbers go up', async () => {
  const from = begin();
  labels[0].set('text 1');
  await answer();
  labels[0].set('text 2');
  await answer();
  assert.equal(sent.length, from + 2);
  assert.deepEqual(texts(done), ['text 1', 'text 2']);
});

test('nothing is sent again for a refused op, and all the rest was carried out', async () => {
  const from = begin();
  wrong = has('text 11');
  for (const [i, label] of labels.entries()) label.set(`text 1${i}`);
  await turn();
  showToast({ window, message: 'toast 14' });
  await turn();
  labels[1].set('text 15');
  await answer();
  assert.deepEqual(texts(done), ['text 10', 'text 12', 'text 13', 'toast 14', 'text 15']);
  assert.equal(sent.length, from + 3, 'as they were sent');
  assert.equal(reported.length, 1, String(reported));
  assert.match(reported[0], /the core refused an op .*UnknownNode.*op 2 of batch \d+/);
});

test('each refused op of a batch is told of', async () => {
  begin();
  wrong = (op) => ['text 30', 'text 31', 'text 33'].some((text) => has(text)(op));
  for (const [i, label] of labels.entries()) label.set(`text 3${i}`);
  await answer();
  assert.deepEqual(texts(done), ['text 32']);
  assert.equal(reported.length, 3, String(reported));
});

test('one that asks for something has no answer, but for the one that has the number already', async () => {
  begin();
  const answers = [];
  const ask = (name) => void showAlert({ title: name, window }).then((button) => answers.push([name, button]));
  wrong = has('refused');
  ask('there');
  ask('refused');
  await answer();
  assert.deepEqual(answers, [['refused', null]]);
  const { id } = done.find((op) => op.ShowAlert).ShowAlert;
  // One with its number is refused. It says nothing of the alert that is open.
  runtime.dispatch([{ Rejected: { error: { DuplicateRequest: id }, batch: { generation: 1, number: sent.at(-1).number }, op: 1, node: null, request: id, lost: 0, stale: [] } }]);
  await answer();
  assert.equal(answers.length, 1);
  runtime.dispatch([{ Alert: { id, button: 0, suppressed: false } }]);
  await answer();
  assert.deepEqual(answers, [['refused', null], ['there', 0]]);
});

test('a dialog that is refused leaves no view behind', async () => {
  begin();
  const before = __coverage.held();
  wrong = (op) => op.ShowDialog !== undefined;
  const { closed } = showDialog({ title: 'Refused', window, content: () => Text('text 40') });
  await answer();
  assert.equal(await closed, null);
  const { content } = sent.flatMap(({ ops }) => ops).findLast((op) => op.ShowDialog).ShowDialog;
  assert.equal(done.filter((op) => op.RemoveNode?.id === content).length, 1);
  assert.deepEqual(__coverage.held(), before);
});

test('a dialog that closed removes its own', async () => {
  begin();
  const { closed } = showDialog({ title: 'Shown', window, content: () => Text('text 41') });
  await answer();
  const { id, content } = done.find((op) => op.ShowDialog).ShowDialog;
  runtime.dispatch([{ Dialog: { id, action: null } }]);
  assert.equal(await closed, null);
  await answer();
  assert.ok(!done.some((op) => op.RemoveNode?.id === content));
});

test('an op that is no JSON throws where it is made, and takes nothing with it', async () => {
  begin();
  labels[0].set('text 50');
  assert.throws(() => __internals.emitRaw('{"SetProp":'), SyntaxError);
  labels[1].set('text 51');
  await answer();
  assert.deepEqual(texts(done), ['text 50', 'text 51']);
  assert.deepEqual(reported, []);
});

test('of a batch that no host can read, the records go again, whole', async () => {
  const from = begin();
  garbled = (ops) => texts(ops).includes('text 60');
  store.push('cyd');
  labels[0].set('text 60');
  await answer();
  assert.equal(sent.length, from + 2);
  const [{ SetRecord: record }, ...more] = done;
  assert.deepEqual(more, []);
  assert.match(JSON.stringify(record.props), /^\[\["items",.*ada.*bea.*cyd/);
  assert.deepEqual(reported, ['the host cannot read it']);
  // One that it can never read is not sent for ever.
  garbled = () => true;
  store.push('dan');
  await answer();
  assert.equal(sent.length, from + 4);
  await answer();
  assert.equal(sent.length, from + 4);
  garbled = () => false;
  store.push('eve');
  await answer();
  assert.match(JSON.stringify(done.at(-1).SetRecord.props), /^\[\["items",.*dan.*eve/);
});

test('a window that the core keeps, for the one after it did not open, closes for the user', async () => {
  begin();
  const { id } = [...__internals.windows.values()][0];
  const gone = id + 100;
  runtime.dispatch([{ Rejected: { error: { WindowKept: gone }, batch: { generation: 1, number: sent.at(-1).number }, op: 4, node: null, request: null, lost: 0, stale: [] } }]);
  await answer();
  assert.deepEqual(done, []);
  for (const closed of [1, 1]) {
    runtime.dispatch([{ Window: { window: gone, kind: 'CloseRequested' } }]);
    await answer();
    assert.equal(done.filter((op) => op.CloseWindow?.window === gone).length, closed);
  }
});

test('what is refused as a whole is told of, and nothing is sent for it', async () => {
  const from = begin();
  labels[0].set('text 70');
  await turn();
  events.push({ Rejected: { error: { BadBatch: 'number 1 comes after 2' }, batch: { generation: 1, number: sent.at(-1).number }, op: 0, node: null, request: null, lost: 0, stale: [] } });
  await answer();
  assert.equal(sent.length, from + 1);
  assert.equal(reported.length, 1, String(reported));
});

test('a host of an earlier wire says only why', async () => {
  const from = begin();
  runtime.dispatch([{ Rejected: { error: 'NoRoot' } }]);
  await answer();
  assert.equal(sent.length, from);
  assert.equal(reported.length, 1, String(reported));
});

test('an app that quits settles what it asked for', async () => {
  begin();
  const asked = showAlert({ title: 'Last', window });
  await answer();
  runtime.dispatch([{ Rejected: { error: 'Quitting', batch: { generation: 1, number: sent.at(-1).number }, op: 0, node: null, request: null, lost: 0, stale: [] } }]);
  assert.equal(await asked, null);
});

await runTests('batches');
