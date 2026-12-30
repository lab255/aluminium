// The journal of the package: what it does when the core refuses an op, beside
// a host that answers by the rules of "The outcome of a batch" in
// docs/BINDINGS.md. The same on the real core: refusals.mjs.

import assert from 'node:assert/strict';
import { test, run as runTests } from './harness.mjs';

let runtime;
/** The batches as they were sent: `{ head, ops }`. */
let sent = [];
/** The ops the core has carried out. */
let done = [];
/** What the core has to say; told by `answer`. */
let events = [];
let refused = null;
/** Which ops the core refuses, and which it cannot read. */
let wrong = () => false;
let unreadable = () => false;
const reported = [];
globalThis[Symbol.for('aluminium.host')] = {
  attach: (to) => (runtime = to),
  send(json) {
    const [{ Batch: head }, ...ops] = JSON.parse(json);
    if (ops.some(unreadable)) return false;
    sent.push({ head, ops });
    const last = sent.at(-2)?.head.id.number ?? 0;
    assert.ok(head.id.number > last, 'the numbers go up');
    if (refused !== null && head.resumes !== refused) return true;
    assert.equal(head.resumes, refused, 'only what follows a refusal resumes');
    refused = null;
    const at = ops.findIndex(wrong);
    done.push(...(at < 0 ? ops : ops.slice(0, at)));
    if (at >= 0) {
      refused = head.id.number;
      events.push({ Rejected: { error: { UnknownNode: 1 }, batch: head.id, op: at + 1 } });
    } else if (head.confirm) events.push({ Accepted: { batch: head.id } });
    return true;
  },
  report: (context, error) => reported.push(`${context}: ${error}`),
  teardown() {},
  platform: 'macos',
};
const { run, signal, showToast, useWindow, Text, ui, __coverage } = await import('../index.js');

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
let window;
run({ title: 'Batches' }, () => {
  window = useWindow();
  return ui.VStack({}, ...labels.map((label) => Text(() => label.get())));
});
runtime.start();
await answer();
assert.deepEqual(reported, []);

/** The texts among `ops`, in order. */
const texts = (ops) => ops.flatMap((op) => JSON.stringify(op).match(/"(?:text|toast) \d+[a-z]?"/g) ?? []).map((t) => t.slice(1, -1));
const has = (text) => (op) => JSON.stringify(op).includes(`"${text}"`);
function begin() {
  sent = sent.slice(-1);
  done = [];
  reported.length = 0;
  wrong = unreadable = () => false;
  return sent.length;
}

test('every batch has a name, and the numbers go up', async () => {
  const from = begin();
  labels[0].set('text 1');
  await answer();
  labels[0].set('text 2');
  await answer();
  assert.deepEqual(sent.slice(from).map(({ head }) => [head.id.generation, head.resumes]), [[1, null], [1, null]]);
  assert.deepEqual(texts(done), ['text 1', 'text 2']);
});

test('what was after the refused op is sent again, once', async () => {
  begin();
  wrong = has('text 11');
  for (const [i, label] of labels.entries()) label.set(`text 1${i}`);
  await answer();
  assert.deepEqual(texts(done), ['text 10', 'text 12', 'text 13']);
  assert.equal(reported.length, 1, String(reported));
});

test('batches on their way at the refusal are sent again in order, a toast once', async () => {
  begin();
  wrong = has('text 20');
  labels[0].set('text 20');
  await turn();
  showToast({ window, message: 'toast 21' });
  await turn();
  labels[1].set('text 22');
  await answer();
  assert.deepEqual(texts(done), ['toast 21', 'text 22']);
  assert.equal(reported.length, 1, String(reported));
});

test('a refusal in what is sent again is made good as well', async () => {
  begin();
  wrong = (op) => ['text 30', 'text 31', 'text 33'].some((text) => has(text)(op));
  for (const [i, label] of labels.entries()) label.set(`text 3${i}`);
  await answer();
  assert.deepEqual(texts(done), ['text 32']);
  assert.equal(reported.length, 3, String(reported));
  labels[0].set('text 34');
  await answer();
  assert.deepEqual(texts(done), ['text 32', 'text 34'], 'and goes on');
});

test('one op that cannot be read does not take the others with it', async () => {
  begin();
  unreadable = has('text 41');
  for (const [i, label] of labels.entries()) label.set(`text 4${i}`);
  await answer();
  assert.deepEqual(texts(done), ['text 40', 'text 42', 'text 43']);
});

test('one that cannot be read in what is sent again does not hold up the rest', async () => {
  begin();
  // The core refuses 50; by the time the rest comes again, 51 is not readable.
  wrong = has('text 50');
  for (const [i, label] of labels.entries()) label.set(`text 5${i}`);
  await turn();
  unreadable = has('text 51');
  await answer();
  assert.deepEqual(texts(done), ['text 52', 'text 53']);
  labels[0].set('text 54');
  await answer();
  assert.deepEqual(texts(done), ['text 52', 'text 53', 'text 54']);
});

test('the journal is let go of once the core has answered for it', async () => {
  const from = begin();
  let most = 0;
  for (let i = 0; i < 500; i++) {
    labels[0].set(`text ${100 + i}`);
    await answer();
    most = Math.max(most, __coverage.journal().batches);
  }
  assert.ok(most > 1 && most <= 66, `at most ${most} batches kept`);
  const asks = sent.slice(from).filter(({ head }) => head.confirm).length;
  assert.ok(asks > 0 && asks < 12, `${asks} asked in 500 batches`);
  begin();
  labels[1].set('x'.repeat(1 << 17));
  await answer();
  assert.equal(__coverage.journal().batches, 0, 'a large batch is asked for at once');
});

test('nothing waits twice for the answer', async () => {
  const from = begin();
  for (let i = 0; i < 200; i++) {
    labels[0].set(`text ${100 + i}`);
    await turn();
  }
  assert.equal(sent.slice(from).filter(({ head }) => head.confirm).length, 1);
  await answer();
  assert.ok(__coverage.journal().batches < 200);
});

test('a refusal of another generation, or of an answered batch, changes nothing', async () => {
  const from = begin();
  runtime.dispatch([{ Rejected: { error: 'NoRoot', batch: { generation: 7, number: 1 }, op: 1 } }]);
  await answer();
  assert.equal(sent.length, from);
  labels[0].set('text 60');
  await answer();
  assert.deepEqual(texts(done), ['text 60']);
});

test('a batch refused as a whole is not sent again', async () => {
  const from = begin();
  labels[0].set('text 70');
  await turn();
  events.push({ Rejected: { error: { BadBatch: 'generation 2 has followed generation 1' }, batch: sent.at(-1).head.id, op: 0 } });
  await answer();
  assert.equal(sent.length, from + 1);
  assert.equal(reported.length, 1, String(reported));
});

await runTests('batches');
