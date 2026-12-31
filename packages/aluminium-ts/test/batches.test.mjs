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
const { createHandle, run, signal, showAlert, showDialog, showToast, useWindow, Dyn, Text, ui, RowStore, __coverage, __internals } = await import('../index.js');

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
const menu = signal('Open');
const shown = signal(true);
const fields = signal([]);
let window;
run({ title: 'Batches' }, () => {
  window = useWindow();
  return ui.VStack(
    {},
    ...labels.map((label) => Text(() => label.get())),
    ui.List({ items: store, key: (key) => key, row: (title) => ({ title }) }),
    Dyn(() => shown.get() && ui.List({ items: ['one'], key: (key) => key, row: (title) => ({ title }), onSelect() {}, contextMenu: () => [{ title: menu.get(), onInvoke() {} }] })),
    Dyn(() => ui.VStack({}, ...fields.get().map(({ label, handle }) => ui.TextInput({ key: label, a11yLabel: label, handle })))),
  );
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

/** The records that went whole, of the widget `id`. */
const whole = (id) => done.flatMap((op) => (op.SetRecord?.id === id ? [op.SetRecord] : []));
/** The list with a menu, which holds no selection. */
let free = [...__internals.nodes.values()].findLast((m) => m.view.spec?.name === 'List').id;
/** Another one in its place, of which nothing was refused. */
async function another() {
  shown.set(false);
  await answer();
  shown.set(true);
  await answer();
  free = [...__internals.nodes.values()].findLast((m) => m.view.spec?.name === 'List').id;
  begin();
}
const refuse = (fields) => events.push({ Rejected: { batch: { generation: 1, number: sent.at(-1).number }, op: 1, node: null, request: null, lost: 0, stale: [], ...fields } });

test('a batch that no host can read has no answer to what it asked', async () => {
  for (const later of [false, true]) {
    const from = begin();
    const answers = [];
    if (!later) garbled = (ops) => ops.some((op) => ASKS.some((name) => op[name]));
    void showAlert({ title: 'Unread', window }).then((button) => answers.push(button));
    void showDialog({ title: 'Unread', window, content: () => Text('text 80') }).closed.then((action) => answers.push(action));
    await turn();
    // The core says the same of one that it takes none of.
    if (later) for (const { number } of sent.slice(from)) refuse({ error: { BadBatch: 'why' }, op: 0, batch: { generation: 1, number } });
    await answer();
    assert.deepEqual(answers, [null, null]);
    assert.equal(__coverage.held().alerts, 0);
  }
});

test('an answer is that of its own batch', async () => {
  begin();
  const answers = [];
  void showAlert({ title: 'Read', window }).then((button) => answers.push(button));
  await turn();
  garbled = () => true;
  labels[0].set('text 81');
  await answer();
  refuse({ error: { BadBatch: 'why' }, op: 0 });
  await answer();
  assert.deepEqual(answers, []);
  const { id } = done.find((op) => op.ShowAlert).ShowAlert;
  runtime.dispatch([{ Alert: { id, button: 0, suppressed: false } }]);
  await answer();
  assert.deepEqual(answers, [0]);
});

test('an op that names no node may have been for any record in its batch', async () => {
  begin();
  store.push('fay');
  await turn();
  refuse({ error: { Unreadable: 'no id' } });
  labels[0].set('text 82');
  await answer();
  assert.equal(done.filter((op) => op.SetRecord).length, 1);
  assert.match(JSON.stringify(done.find((op) => op.SetRecord)), /fay/);
  assert.deepEqual(whole(free), [], 'it had nothing in it');
  // Of a batch with no record in it, nothing goes again; nor for an op with a
  // node, or one that writes to no record.
  begin();
  labels[0].set('text 83');
  await turn();
  refuse({ error: { Unreadable: 'no id' } });
  await answer();
  store.push('gus');
  await turn();
  refuse({ error: { Unreadable: 'text' }, node: free });
  await answer();
  refuse({ error: { Unreadable: 'text' }, name: 'ShowToast' });
  await answer();
  assert.deepEqual(done.filter((op) => op.SetRecord), []);
});

test('a record that no one can read stays that of another', async () => {
  await another();
  const m = __internals.nodes.get(free);
  __internals.ofAnother(m);
  await turn();
  assert.deepEqual(whole(free).map(({ maybe }) => maybe), [false]);
  refuse({ error: { Unreadable: 'no id' } });
  await answer();
  const [first, again] = whole(free);
  assert.deepEqual([again.maybe, again.subject], [false, first.subject]);
  assert.match(JSON.stringify(again.props), /^\[\["items".*one/);
  // The core drops the selection of another record. If it has this one, what the
  // user chose in it since stays.
  assert.ok(!again.props.some(([name]) => name === 'selected'));
});

test('a repair says nothing of a selection that the app does not hold', async () => {
  await another();
  refuse({ error: 'NoRoot', node: free, stale: [free] });
  await answer();
  const [record, ...more] = whole(free);
  assert.deepEqual(more, []);
  assert.equal(record.maybe, true);
  assert.ok(!record.props.some(([name]) => name === 'selected'), JSON.stringify(record));
});

test('what a menu names came back before the core said that the repair failed', async () => {
  for (const late of [false, true]) {
    await another();
    refuse({ error: 'NoRoot', node: free, stale: [free] });
    await answer();
    assert.equal(whole(free).length, 1);
    if (!late) refuse({ error: 'NoRoot', node: free, stale: [free] });
    if (!late) await answer();
    assert.equal(whole(free).length, 1, 'it waits');
    const failed = sent.at(-1).number;
    __internals.emit({ SetCommands: { commands: [], groups: [] } });
    await answer();
    if (late) refuse({ error: 'NoRoot', node: free, stale: [free], batch: { generation: 1, number: failed } });
    await answer();
    assert.equal(whole(free).length, 2, `late: ${late}`);
    // Once, and no more.
    refuse({ error: 'NoRoot', node: free, stale: [free] });
    await answer();
    assert.equal(whole(free).length, 2);
    menu.set(late ? 'Open' : 'Show');
    await answer();
    assert.equal(whole(free).length, 3);
  }
});

test('commands in the batch of a repair may come after it', async () => {
  await another();
  __internals.emit({ SetContextMenu: { id: free, entries: [] } });
  __internals.emit({ SetCommands: { commands: [], groups: [] } });
  runtime.dispatch([{ Rejected: { error: 'NoRoot', batch: { generation: 1, number: sent.at(-1).number }, op: 1, node: free, request: null, lost: 0, stale: [free] } }]);
  await turn();
  const from = whole(free).length;
  assert.equal(from, 1);
  refuse({ error: 'NoRoot', node: free, stale: [free] });
  await answer();
  assert.equal(whole(free).length, from + 1);
});

/** Wait until at most `most` of what `held` counts are left, for five seconds. A
 *  weak reference says nothing before its object was collected, and an engine may
 *  take several turns for that. */
async function collected(held, most = 0) {
  if (!globalThis.gc && !globalThis.Bun) {
    const { setFlagsFromString } = await import('node:v8');
    setFlagsFromString('--expose-gc');
    globalThis.gc = (await import('node:vm')).runInNewContext('gc');
  }
  for (const end = performance.now() + 5000; held() > most && performance.now() < end; ) {
    await turn();
    globalThis.Bun ? Bun.gc(true) : globalThis.gc();
  }
}

test('a widget that is gone is held by nothing', async () => {
  await another();
  refuse({ error: 'NoRoot', node: free, stale: [free] });
  await answer();
  const gone = new WeakRef(__internals.nodes.get(free));
  shown.set(false);
  await answer();
  assert.equal(__internals.nodes.has(free), false);
  // The core keeps what a command runs until it has let go of it.
  const callbacks = sent.flatMap(({ ops }) => JSON.stringify(ops).match(/(?<="callback":)\d+/g) ?? []).map(Number);
  runtime.dispatch([{ CallbacksRetired: { callbacks } }]);
  await collected(() => (gone.deref() ? 1 : 0));
  assert.equal(gone.deref(), undefined);
});

test('a handle without a component is held by nothing, whatever was asked of it', async () => {
  const kinds = [createHandle, ui.List.handle, ui.CellGrid.handle];
  const refs = [];
  for (let i = 0; i < 100; i++) {
    const [field, list, grid] = kinds.map((make) => make());
    fields.set([{ handle: field, label: 'one' }]);
    await answer();
    fields.set([]);
    await answer();
    for (const handle of [field, list, grid]) handle.focus();
    list.scrollTo('a');
    grid.update((frame) => frame.put(0, 0, 'x'));
    grid.requestFrame(() => {});
    refs.push(...[field, list, grid].map((handle) => new WeakRef(handle)));
  }
  await answer();
  const held = () => refs.filter((ref) => ref.deref()).length;
  await collected(held, kinds.length);
  // An engine may still have the last ones in a register.
  assert.ok(held() <= kinds.length, `${held()} of ${refs.length}`);
});

test('a handle asked for the keyboard gives it to the component that gets it next, the last one asked last', async () => {
  const [first, second] = [createHandle(), createHandle()];
  const show = async (...labels) => {
    const from = begin();
    fields.set(labels.map((label) => ({ label, handle: { first, second }[label] })));
    await answer();
    const ops = sent.slice(from).flatMap((batch) => batch.ops);
    const label = ({ Focus: { id } }) => labels.find((label) => ops.some((op) => writes(op)[0]?.id === id && JSON.stringify(op).includes(`"${label}"`)));
    return ops.filter((op) => op.Focus).map(label);
  };
  second.focus();
  first.focus();
  assert.deepEqual(await show('first', 'second'), ['second', 'first']);
  assert.deepEqual(await show(), []);
  first.focus();
  second.focus();
  first.focus();
  assert.deepEqual(await show('first', 'second'), ['second', 'first']);
  // One that went before it was sent is not the next one's.
  second.focus();
  await show();
  assert.deepEqual(await show('second'), []);
});

await runTests('batches');
