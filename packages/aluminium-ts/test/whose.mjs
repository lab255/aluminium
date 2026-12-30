// A widget never names another record than the one whose rows it shows, also
// where an op of the switch did not arrive: the core refused it, or no host
// could read it. Whatever is done in it then reaches the record on the screen,
// or nothing.

import assert from 'node:assert/strict';

const app = new URL('./sessions/whose.ts', import.meta.url);
const NAMES = { List: 'listed', Table: 'tabled', Sidebar: 'nav' };
const click = (label) => ({ cmd: 'click', label });
const text = (session, prefix) => session.command({ cmd: 'dump' }).widgets.find((w) => w.text.startsWith(prefix)).text.slice(prefix.length);

/** What the widget shows: whose rows, and the keys of those selected. */
function shown(session, widget) {
  const lines = session.command({ cmd: 'a11y' }).split('\n').filter((l) => /^ +(row|list-item) "/.test(l) && l.includes(`${NAMES[widget]}"`));
  const rows = lines.map((l) => /"(\w) (\d+)/.exec(l).slice(1));
  assert.ok(rows.length > 0, `no rows of the ${widget}`);
  assert.equal(new Set(rows.map(([name]) => name)).size, 1, `rows of one account: ${lines}`);
  const labels = lines.map((l) => /"([^"]*)"/.exec(l)[1]);
  return { of: rows[0][0], labels, keys: rows.map(([, key]) => key), selected: rows.filter((_, i) => lines[i].includes(' selected')).map(([, key]) => key) };
}

const SELECTED = { A: '41', B: '42', C: '41' };
/** The user does all there is to do on the row `key`. What reached the app is of what is shown. */
async function acts(session, widget, { must = false, first = true } = {}) {
  const { of, keys, labels, selected } = shown(session, widget);
  if (first) assert.ok(must ? selected.join() === SELECTED[of] : ['', SELECTED[of]].includes(selected.join()), `${of} has ${selected} selected`);
  for (const [i, key] of keys.entries()) {
    const label = labels[i];
    const did = async (what, commands) => {
      const before = text(session, 'did ').length;
      for (const c of commands()) await session.act(c);
      const now = text(session, 'did ').slice(before);
      const wanted = `${what} ${key} of ${of};`;
      assert.ok(now === wanted || (!must && now === ''), `${what} on ${label} did "${now}"`);
    };
    const row = (how) => ({ cmd: 'row', of: 'Table', index: i, do: how });
    const menu = await session.act(widget === 'Table' ? row('menu') : { cmd: 'contextMenu', label }).catch(() => null);
    const titles = (menu?.items ?? []).map((item) => item.title);
    assert.ok(titles.join() === `Delete of ${of}` || (!must && titles.length === 0), `the menu of ${label}: ${titles}`);
    if (titles.length > 0) await did('delete', () => [{ cmd: 'choose', path: titles }]);
    // One that is selected already is not selected again.
    if (!shown(session, widget).selected.includes(key)) await did('select', () => (widget === 'Table' ? [row('click')] : ['down', 'up'].map((phase) => ({ cmd: 'pointer', label, phase }))));
  }
}

async function play(open, widget, op, how, { vouch = false } = {}) {
  const entry = new URL(app);
  entry.search = new URLSearchParams({ widget, op, how });
  const session = await open(entry);
  try {
    await session.act(click('Fails at B'));
    assert.ok(session.errors > 0, 'nothing failed');
    assert.equal(text(session, 'at '), 'B');
    if (vouch) await session.act(click('Vouch'));
    if (op === 'rows') assert.equal(shown(session, widget).of, 'A');
    await acts(session, widget);
    // The others have all of B.
    for (const other of Object.keys(NAMES)) if (other !== widget) assert.equal(shown(session, other).of, 'B');
    const { errors } = session;
    // An edit that arrives brings the rest.
    await session.act(click('Works'));
    await session.act(click('Edit 42'));
    await acts(session, widget, { first: false });
    if (op === 'rows' && widget !== 'Sidebar') assert.equal(shown(session, widget).of, 'B');
    await session.act(click('Go to C'));
    assert.equal(shown(session, widget).of, 'C');
    await acts(session, widget, { must: true });
    // A batch of that op alone.
    if (op === 'rows' && widget !== 'Sidebar') {
      await session.act(click('Edit 42, fails'));
      assert.ok(session.errors > errors);
      await acts(session, widget, { first: false });
      await session.act(click('Works'));
      await session.act(click('Edit 42'));
      await acts(session, widget, { must: true, first: false });
    }
  } finally {
    await session.close();
  }
}

/** The same of a select: its choices are those before. */
async function playSelect(open, _, op, how) {
  const entry = new URL(app);
  entry.search = new URLSearchParams({ widget: 'Select', op, how });
  const session = await open(entry);
  try {
    const select = () => session.command({ cmd: 'dump' }).widgets.find((w) => w.a11yLabel === 'Size');
    const chooses = async (must) => {
      const of = select().items[0][0];
      const before = text(session, 'did ').length;
      await session.act({ cmd: 'select', id: select().id, index: 1 });
      const now = text(session, 'did ').slice(before);
      assert.ok(now === `size 1 of ${of};` || (!must && now === ''), `a choice of ${of} did "${now}"`);
    };
    await session.act(click('Fails at B'));
    assert.ok(session.errors > 0, 'nothing failed');
    if (op === 'items') assert.equal(select().items[0], 'A small');
    await chooses(false);
    await session.act(click('Works'));
    await session.act(click('Go to C'));
    assert.equal(select().items[0], 'C small');
    await chooses(true);
  } finally {
    await session.close();
  }
}

export async function runWhose(open, host) {
  const cases = Object.keys(NAMES).flatMap((widget) => ['rows', 'menu', 'selected', 'subject'].flatMap((op) => ['refused', 'unreadable'].map((how) => [widget, op, how])));
  for (const op of ['items', 'subject']) for (const how of ['refused', 'unreadable']) cases.push(['Select', op, how]);
  const count = cases.length;
  const failed = [];
  await Promise.all(Array.from({ length: 4 }, async () => {
    for (let c; (c = cases.shift()) !== undefined; ) await (c[0] === 'Select' ? playSelect : play)(open, ...c).catch((e) => failed.push(`${c.join(' ')}: ${e.message}`));
  }));
  assert.deepEqual(failed, []);
  console.log(`ok   ${host} ${count} ways for an op of a switch to be lost: no widget names another record than it shows`);
  // The test finds a binding that says the rows are the new record's all the same.
  for (const widget of Object.keys(NAMES)) {
    await assert.rejects(play(open, widget, 'rows', 'refused', { vouch: true }), /did "|the menu of/, `${widget}: a wrong subject was not found`);
  }
  console.log(`ok   ${host} a subject without its rows is found`);
}
