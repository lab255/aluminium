// A widget never names another record than the one it shows, also where a part
// of that one did not arrive: the core refused it, or no host could read it.
// Until a whole record is there nobody hears what is done in the widget; from
// then on each thing that the user does is heard once.

import assert from 'node:assert/strict';

const app = new URL('./sessions/whose.ts', import.meta.url);
const NAMES = { List: 'listed', Table: 'tabled', Sidebar: 'nav' };
const click = (label) => ({ cmd: 'click', label });
const text = (session, prefix) => session.command({ cmd: 'dump' }).widgets.find((w) => w.text.startsWith(prefix)).text.slice(prefix.length);
const select = (session) => session.command({ cmd: 'dump' }).widgets.find((w) => w.a11yLabel === 'Size');

/** What the widget shows: whose rows they are, and which of them is selected. */
function shown(session, widget) {
  if (widget === 'Select') {
    const { items, enabled } = select(session);
    return { of: items[0][0], labels: items, keys: ['0', '1'], selected: [], enabled };
  }
  const lines = session.command({ cmd: 'a11y' }).split('\n').filter((l) => /^ +(row|list-item) "/.test(l) && l.includes(`${NAMES[widget]}"`));
  const rows = lines.map((l) => /"(\w) (\d+)/.exec(l).slice(1));
  assert.ok(rows.length > 0, `no rows of the ${widget}`);
  assert.equal(new Set(rows.map(([name]) => name)).size, 1, `rows of one account: ${lines}`);
  const labels = lines.map((l) => /"([^"]*)"/.exec(l)[1]);
  return { of: rows[0][0], labels, keys: rows.map(([, key]) => key), selected: rows.filter((_, i) => lines[i].includes(' selected')).map(([, key]) => key) };
}

/** The user does all there is to do on each row. With `hears`, each is heard once, of what is shown; else none is. */
async function acts(session, widget, hears) {
  const { of, keys, labels } = shown(session, widget);
  const did = async (what, key, commands) => {
    const before = text(session, 'did ').length;
    for (const c of commands) await session.act(c);
    assert.equal(text(session, 'did ').slice(before), hears ? `${what} ${key} of ${of};` : '', `${what} on ${key} of ${of}`);
  };
  if (widget === 'Select') {
    for (const index of [1, 0]) await did('size', index, [{ cmd: 'select', id: select(session).id, index }]);
    return;
  }
  for (const [i, key] of keys.entries()) {
    const label = labels[i];
    const row = (how) => ({ cmd: 'row', of: 'Table', index: i, do: how });
    const menu = await session.act(widget === 'Table' ? row('menu') : { cmd: 'contextMenu', label }).catch(() => null);
    const titles = (menu?.items ?? []).map((item) => item.title);
    assert.deepEqual(titles, hears ? [`Delete of ${of}`] : [], `the menu of ${label}`);
    if (titles.length > 0) await did('delete', key, [{ cmd: 'choose', path: titles }]);
  }
  // The other one first: one that is selected already is not selected again.
  const { selected } = shown(session, widget);
  if (hears) assert.equal(selected.length, 1, `one row of ${of} is selected: ${selected}`);
  for (const key of keys.toSorted((a, b) => selected.includes(a) - selected.includes(b))) {
    const i = keys.indexOf(key);
    await did('select', key, widget === 'Table' ? [{ cmd: 'row', of: 'Table', index: i, do: 'click' }] : ['down', 'up'].map((phase) => ({ cmd: 'pointer', label: labels[i], phase })));
  }
}

/** Open the app with one fault. */
async function open1(open, query) {
  const entry = new URL(app);
  entry.search = new URLSearchParams(query);
  return open(entry);
}

/** The widget has a whole record again, and goes on with it. */
async function goesOn(session, widget, of) {
  assert.equal(shown(session, widget).of, of);
  await acts(session, widget, true);
}

async function play(open, { widget, part, how, often, when }) {
  const session = await open1(open, { widget, part, how, often });
  try {
    await acts(session, widget, true);
    const before = shown(session, widget);
    const to = when === 'edit' ? 'A' : 'B';
    await session.act(click(when === 'edit' ? 'Edit 42, fails' : 'Fails at B'));
    if (often === 'once') {
      // The repair was sent at the report.
      assert.equal(session.errors, 1);
      await goesOn(session, widget, to);
    } else {
      // It is refused as well, and not sent again for that. The app hears one
      // error of the two, where they are the same.
      assert.ok([1, 2].includes(session.errors), `${session.errors} errors`);
      const { errors } = session;
      assert.deepEqual(shown(session, widget).labels, before.labels, 'it stays as it was');
      await acts(session, widget, false);
      for (const other of Object.keys(NAMES)) if (other !== widget) assert.equal(shown(session, other).of, to);
      await session.act({ cmd: 'flush' });
      assert.equal(session.errors, errors, 'nothing is sent while the app does nothing');
      // The next change of the data brings all.
      await session.act(click('Works'));
      await acts(session, widget, false);
      await session.act(click('Edit 42'));
      await goesOn(session, widget, to);
    }
    const { errors } = session;
    await session.act(click('Edit 42'));
    await goesOn(session, widget, to);
    await session.act(click('Go to C'));
    await goesOn(session, widget, 'C');
    assert.equal(session.errors, errors);
  } finally {
    await session.close();
  }
}

/** The app goes on before it hears of the refusal, and then does nothing. */
async function playUnheard(open, { widget, part, how, next }) {
  const session = await open1(open, { widget, part, how, often: 'once' });
  try {
    await acts(session, widget, true);
    session.command(click('Fails at B'));
    session.command(click(next));
    await session.act({ cmd: 'flush' });
    assert.equal(session.errors, 1);
    await goesOn(session, widget, next === 'Go to C' ? 'C' : 'B');
    if (next === 'Edit 42') assert.ok(shown(session, widget).labels.some((l) => l.includes('edited') || / 1$/.test(l)));
  } finally {
    await session.close();
  }
}

export async function runWhose(open, host) {
  const cases = [];
  for (const widget of [...Object.keys(NAMES), 'Select']) {
    const parts = widget === 'Select' ? ['rows', 'selected', 'subject'] : ['rows', 'menu', 'selected', 'subject', 'other'];
    for (const part of parts) {
      for (const how of ['refused', 'unreadable']) {
        for (const often of ['once', 'always']) {
          cases.push([play, { widget, part, how, often, when: 'switch' }]);
          if (part === 'rows') cases.push([play, { widget, part, how, often, when: 'edit' }]);
        }
        for (const next of ['Go to C', 'Edit 42']) cases.push([playUnheard, { widget, part, how, next }]);
      }
    }
  }
  const count = cases.length;
  const failed = [];
  await Promise.all(Array.from({ length: 6 }, async () => {
    for (let c; (c = cases.shift()) !== undefined; ) await c[0](open, c[1]).catch((e) => failed.push(`${Object.values(c[1]).join(' ')}: ${e.message}`));
  }));
  assert.deepEqual(failed, []);
  console.log(`ok   ${host} ${count} ways for a part of a record to be lost: nobody hears of another record, and then each act once`);
  // The test finds a binding that says the rows are the new record's all the same.
  for (const widget of Object.keys(NAMES)) {
    const session = await open1(open, { widget, part: 'rows', how: 'refused', often: 'once' });
    try {
      await session.act(click('Vouch'));
      await assert.rejects(acts(session, widget, true), /of A/, `${widget}: a wrong subject was not found`);
    } finally {
      await session.close();
    }
  }
  console.log(`ok   ${host} a subject without its rows is found`);
}
