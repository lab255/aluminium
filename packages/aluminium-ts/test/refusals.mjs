// A turn that changes a bit of everything, with an op more that the core refuses
// at every place of its batch: beside a session of the same app whose core
// refuses nothing, it has to show the same. Then with an op of its own that the
// core cannot read: only that is missing, and nothing of a record is.

import assert from 'node:assert/strict';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const app = fileURLToPath(new URL('./sessions/refusals.ts', import.meta.url));
const persons = new URL('./sessions/persons.ts', import.meta.url).href;

/** What the user sees and can act on, without the numbers of the widgets. */
function shown(session) {
  const { widgets } = session.command({ cmd: 'dump' });
  const plain = widgets.map(({ id, parent, ...w }) => w);
  const focused = session.command({ cmd: 'editing' });
  return { plain, focused: focused?.label };
}

/** What the list and the select show, and what is selected in them. */
function records(session) {
  const rows = session.command({ cmd: 'a11y' }).split('\n').filter((l) => /^ +list-item "/.test(l)).map((l) => l.trim());
  const size = session.command({ cmd: 'dump' }).widgets.find((w) => w.a11yLabel === 'Size');
  return { rows, items: size.items, selected: size.selected };
}

export async function runRefusals(open, host) {
  const [spoilt, clean] = await Promise.all([open(app), open(app)]);
  try {
    let errors = 0;
    const both = async (label, refusals) => {
      await Promise.all([spoilt.act({ cmd: 'click', label }), clean.act({ cmd: 'click', label: 'Accepted' })]);
      errors += refusals;
      assert.equal(spoilt.errors, errors, `the refusals of ${label}`);
      assert.deepEqual(shown(spoilt), shown(clean), `${label}, turn ${turns}`);
    };
    let turns = 0;
    // More places than the batch has ops: from its end on it is the last one.
    for (; turns < 40; turns++) await both('Next place', 1);
    console.log(`ok   ${host} refused at each of ${turns} places`);
  } finally {
    await Promise.all([spoilt.close(), clean.close()]);
  }
  const [lossy, whole] = await Promise.all([open(app), open(app)]);
  try {
    let errors = 0;
    for (let i = 0; i < 40; i++) {
      await Promise.all([lossy.act({ cmd: 'click', label: 'Next op is spoilt' }), whole.act({ cmd: 'click', label: 'Accepted' })]);
      assert.ok(lossy.errors > errors, `an error at ${i}`);
      errors = lossy.errors;
      assert.deepEqual(records(lossy), records(whole), `the records at ${i}`);
    }
    // An op that arrives brings what it says, whatever was lost before it.
    await Promise.all([lossy, whole].map((s) => s.act({ cmd: 'click', label: 'Accepted' })));
    assert.equal(lossy.errors, errors);
    const says = (s) => s.command({ cmd: 'dump' }).widgets.map((w) => w.text).filter((t) => /^(turn|state) /.test(t));
    assert.deepEqual(says(lossy), says(whole));
    console.log(`ok   ${host} each op of a turn lost in its turn: the records are whole`);

    // Of what is in a record nobody can read which widget it was for.
    await Promise.all([lossy.act({ cmd: 'click', label: 'Next record has no name' }), whole.act({ cmd: 'click', label: 'Accepted' })]);
    assert.ok(lossy.errors > errors);
    errors = lossy.errors;
    assert.deepEqual(records(lossy), records(whole));
    await Promise.all([lossy, whole].map((s) => s.act({ cmd: 'click', label: 'Accepted' })));
    assert.equal(lossy.errors, errors);
    assert.deepEqual(records(lossy), records(whole));
    console.log(`ok   ${host} the rows and choices of a turn are lost, and for which widgets: the records are whole`);

    // An alert and a toast in a batch with a refused op.
    await lossy.act({ cmd: 'click', label: 'With an alert' });
    assert.deepEqual(lossy.command({ cmd: 'alerts' }).map((a) => a.title), ['Alert 44']);
    const texts = () => lossy.command({ cmd: 'dump' }).widgets.map((w) => w.text);
    assert.equal(texts().filter((t) => t === 'Toast 44').length, 1);
    await lossy.act({ cmd: 'alert', title: 'Alert 44', button: 0 });
    assert.ok(texts().includes('answers 44:0'));
    // One that is refused itself is answered: with nothing, and an error.
    await lossy.act({ cmd: 'click', label: 'Unread alert' });
    assert.ok(texts().includes('answers 44:0 unread:null'), String(texts()));
    assert.equal(lossy.errors, errors + 2);
    await lossy.act({ cmd: 'click', label: 'No alert' });
    assert.ok(texts().includes('answers 44:0 unread:null never:null'), String(texts()));
    assert.equal(lossy.errors, errors + 3);
    console.log(`ok   ${host} an alert and a toast beside a refused op, and an alert refused itself`);
  } finally {
    await Promise.all([lossy.close(), whole.close()]);
  }
}

/** What the user writes in a stale widget is for nobody: it is not saved for the
 *  person the app goes on to, and does not stay on the screen. */
export async function runPersons(open, host) {
  const all = ['sidebar', 'list', 'table'].flatMap((where) => ['type', 'toggle'].flatMap((act) => ['Refuse', 'Refuse, and the repair too'].map((how) => ({ where, act, how }))));
  let count = 0;
  while (all.length > 0) for (const n of await Promise.all(all.splice(0, 4).map((one) => runPerson(open, one)))) count += n;
  console.log(`ok   ${host} what is written in ${count} stale forms is nobody's`);
}

async function runPerson(open, { where, act, how }) {
  const folder = mkdtempSync(join(tmpdir(), 'aluminium-persons-'));
  const gate = join(folder, 'gate');
  const s = await open(new URL(`${persons}?${new URLSearchParams({ where, act, gate })}`));
  try {
    const text = act === 'type';
    const editor = (i) => s.command({ cmd: 'dump' }).widgets.find((w) => w.a11yLabel === `editor ${i}`);
    const say = async () => {
      await s.act({ cmd: 'click', label: 'Say' });
      const { text } = s.command({ cmd: 'dump' }).widgets.find((w) => w.text?.startsWith('state '));
      return JSON.parse(text.slice(6));
    };
    const forms = await say();
    const use = (by) => {
      for (const [i, { goes }] of forms.entries()) {
        if (goes && by === 'B') continue;
        s.command(text ? { cmd: 'type', label: `editor ${i}`, text: `typed for ${by}` } : { cmd: 'toggle', label: `editor ${i}` });
      }
    };
    if (how === 'Refuse') {
      // The app hears of it only after all that the user does here: it waits for the gate.
      s.command({ cmd: 'click', label: how });
      while (!s.command({ cmd: 'posted' })) await new Promise((r) => setImmediate(r));
      s.command({ cmd: 'flush' });
    } else await s.act({ cmd: 'click', label: how });
    try {
      use('A');
    } finally {
      writeFileSync(gate, '');
    }
    await s.act({ cmd: 'click', label: 'To B' });
    assert.ok(s.errors >= forms.length, `${s.errors} errors`);
    for (const [i, { kind, goes, saved, draft }] of (await say()).entries()) {
      const at = `${how}: ${where}, ${act}, ${kind}, ${goes}`;
      assert.deepEqual(saved, text ? { A: 'note of A', B: 'note of B' } : { A: false, B: true }, at);
      assert.equal(draft, saved.B, at);
      const now = editor(i);
      assert.equal(now === undefined, goes, at);
      if (goes) continue;
      // One that is bound to nothing shows what the app gave it: nothing.
      const want = kind === 'free' ? (text ? '' : false) : saved.B;
      assert.equal(text ? now.text : now.checked, want, at);
    }
    // From then on it is heard, and is B's.
    use('B');
    await s.settle();
    for (const [i, { kind, goes, saved }] of (await say()).entries()) {
      if (!goes) assert.deepEqual(saved, text ? { A: 'note of A', B: 'typed for B' } : { A: false, B: kind === 'free' }, `form ${i}`);
    }
    return forms.length;
  } finally {
    await s.close();
    rmSync(folder, { recursive: true });
  }
}
