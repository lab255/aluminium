// A turn that changes a bit of everything, with an op that the core refuses
// at every place of its batch: beside a session of the same app whose core
// refuses nothing, it has to show the same, at once.

import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';

const app = fileURLToPath(new URL('./sessions/refusals.ts', import.meta.url));

/** What the user sees and can act on, without the numbers of the widgets. */
function shown(session) {
  const { widgets } = session.command({ cmd: 'dump' });
  const plain = widgets.map(({ id, parent, ...w }) => w);
  const focused = session.command({ cmd: 'editing' });
  return { plain, focused: focused?.label };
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
  const [twice, once] = await Promise.all([open(app), open(app)]);
  try {
    for (let i = 0; i < 40; i++) {
      await Promise.all([twice.act({ cmd: 'click', label: 'Its repair too' }), once.act({ cmd: 'click', label: 'Accepted' })]);
      assert.equal(twice.errors, 2 * (i + 1));
      assert.deepEqual(shown(twice), shown(once), `refused twice at ${i}`);
    }
    // An alert and a toast on their way at the refusal.
    await Promise.all([twice.act({ cmd: 'click', label: 'With an alert' }), once.act({ cmd: 'click', label: 'Accepted' })]);
    assert.deepEqual(twice.command({ cmd: 'alerts' }).map((a) => a.title), ['Alert 41']);
    const texts = () => twice.command({ cmd: 'dump' }).widgets.map((w) => w.text);
    assert.equal(texts().filter((t) => t === 'Toast 41').length, 1);
    await twice.act({ cmd: 'alert', title: 'Alert 41', button: 0 });
    assert.ok(texts().includes('answers 41:0'));
    // One that is refused itself is answered: with nothing, and an error.
    await twice.act({ cmd: 'click', label: 'No alert' });
    assert.ok(texts().includes('answers 41:0 never:null'), String(texts()));
    assert.equal(twice.errors, 82);
    console.log(`ok   ${host} a repair refused as well, an alert and a toast on their way`);
  } finally {
    await Promise.all([twice.close(), once.close()]);
  }
}
