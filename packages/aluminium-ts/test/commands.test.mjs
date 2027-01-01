// What handles are asked for while lists and scopes are built: it reaches the
// component that is mounted then, in order, and goes with a builder that
// throws. The core's own are in crates/aluminium-core/tests/held_commands.rs.
// Run like reactive.test.mjs.

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { menuIn, test, run, writes } from './harness.mjs';

let runtime;
let ops = [];
/** The same ops, by batch. */
let batches = [];
let lastBatch = 0;
/** Each command as it was sent last. */
const known = new Map();
const reported = [];
globalThis[Symbol.for('aluminium.host')] = {
  attach: (to) => (runtime = to),
  send: (batch) => {
    // Without the number of the batch: batches.test.mjs has those.
    const all = JSON.parse(batch);
    // A font has none.
    if (all[0].Batch) all.number = lastBatch = all.shift().Batch.id.number;
    for (const { SetCommands: c } of all) for (const command of c?.commands ?? []) known.set(command.id, command);
    batches.push(all);
    ops.push(...all);
  },
  report: (context, error) => reported.push(`${context}: ${error.message ?? error}`),
  teardown() {},
  platform: 'macos',
};
const { run: show, signal, batch, ui, Column, Dyn, List, RowStore, Text, onCleanup, effect, showDialog, showToast, announce, registerFont, useWindow } = await import('../index.js');
const { __internals: internals, __coverage: coverage } = await import('../index.js');
const { register } = await import('../shell.js');

/** What `announce` says at the top of a module, before the app runs. */
const early = [announce(''), announce('Early'), announce('Early', { priority: 'assertive' })];
const earlyOps = ops.length;

/** What is shown, made again for each test. */
const shown = signal(() => Text(''));
let one;
/** The commands of the first window. */
const own = signal(() => []);
show({ title: 'one', commands: () => ({ groups: [{ group: { title: 'Own' }, items: own.get()() }] }) }, () => {
  one = useWindow();
  return Dyn(() => shown.get()());
});
const beside = signal(() => Text(''));
/** The commands of the second window. */
const besides = signal(() => []);
show({ title: 'two', commands: () => ({ groups: [{ group: { title: 'Own' }, items: besides.get()() }] }) }, () => Dyn(() => beside.get()()));
const inside = () => Dyn(() => Column(Text('')));
show({ title: 'plain' }, inside);
show({ title: 'scoped' }, () => ui.ControlSizeScope({ controlSize: 'small' }, inside()));
show({ title: 'both' }, () => Dyn(() => ui.ControlSizeScope({ controlSize: 'small' }, inside())));
show({ title: 'nested' }, () => ui.ControlSizeScope({ controlSize: 'small' }, ui.ControlSizeScope({ controlSize: 'large' }, Column(Text('')))));
show({ title: 'list' }, () => ui.ControlSizeScope({ controlSize: 'small' }, ui.List({ items: ['ada'], key: (key) => key, row: (title) => ({ title }) })));
runtime.loaded();
runtime.start();
const opening = ops;

/** The ops that `call` leads to. */
async function sent(call) {
  runtime.dispatch([]);
  ops = [];
  batches = [];
  call();
  runtime.dispatch([]);
  return ops;
}
/** The messages in `list`: whom each is for, and its text. */
const messages = (list) =>
  list.flatMap(({ SetCompositeProp: p }) => (p?.name === 'postMessage' || p?.name === 'post_message' ? [[p.id, p.value.Text]] : []));
/** The web views made in `list`. */
const WEB = ui.WebView({ url: 'https://example.com/' }).spec.tag;
const made = (list) => list.flatMap(({ CreateNode: c }) => (c?.kind.Composite === WEB ? [c.id] : []));

const page = (handle, key) => ui.WebView({ url: 'https://example.com/', handle, key });
const scope = (content, key) => ui.ControlSizeScope({ controlSize: 'small', key }, content);
/** An even row is a page; an odd one a scope that asks something of it. */
const row = (web, key, own) =>
  key % 2 === 0
    ? page(web, own)
    : scope(() => {
        web.postMessage(`of ${key}`);
        return Text('asks');
      }, own);

const lists = {
  siblings: (keys, web) => ui.VStack({}, ...keys.map((key) => row(web, key, key))),
  'children as a function': (keys, web) => ui.VStack({}, () => keys.map((key) => row(web, key, key))),
  'a List': (keys, web) => List(() => keys, (key) => row(web, key, key)),
  'a keyed List': (keys, web) => List(() => keys, (key) => row(web, key), (key) => key),
};
for (const [what, list] of Object.entries(lists)) {
  test(`${what}: a row that stays asks the component of the new row in front`, async () => {
    const web = ui.WebView.handle();
    const keys = signal([0, 1]);
    shown.set(() => list(keys.get(), web));
    const now = await sent(() => keys.set([2, 1]));
    const [fresh, ...more] = made(now);
    assert.deepEqual(more, []);
    assert.deepEqual(messages(now), [[fresh, 'of 1']]);
  });
}

test('a keyed List that follows its items asks the component of the new row', async () => {
  const web = ui.WebView.handle();
  const keys = signal([0, 1]);
  shown.set(() => List(() => keys.get(), (key) => row(web, key), (key) => key));
  const now = await sent(() => keys.set([2, 1]));
  assert.deepEqual(messages(now), [[made(now)[0], 'of 1']]);
});

test('a builder that throws takes what it asked for with it', async () => {
  const web = ui.WebView.handle();
  const turn = signal(0);
  const build = (text, throws) => () => {
    web.postMessage(text);
    if (throws) throw new Error(text);
    return Text(text);
  };
  shown.set(() => {
    const now = turn.get();
    if (now === 0) return page(web);
    return Column(page(web), scope(build('before')), scope(build('lost', true)), scope(scope(build('lost too', true))), scope(build('after')));
  });
  const now = await sent(() => turn.set(1));
  assert.deepEqual(messages(now).map(([, text]) => text), ['before', 'after']);
  assert.deepEqual(reported.splice(0), ['error in the children of ui.ControlSizeScope: lost', 'error in the children of ui.ControlSizeScope: lost too']);
  // Nothing is left that holds the next one.
  assert.deepEqual(messages(await sent(() => web.postMessage('at once'))).map(([, text]) => text), ['at once']);
});

test('so does one that is built again by itself, and one that is mounted first', async () => {
  const web = ui.WebView.handle();
  const throws = signal(true);
  const content = () => {
    web.postMessage(`throws: ${throws.get()}`);
    if (throws.get()) throw new Error('thrown');
    return Text('');
  };
  const first = await sent(() => shown.set(() => Column(page(web), scope(content))));
  assert.deepEqual(messages(first), []);
  assert.deepEqual(messages(await sent(() => throws.set(false))).map(([, text]) => text), ['throws: false']);
  assert.deepEqual(messages(await sent(() => throws.set(true))), []);
  assert.equal(reported.splice(0).length, 2);
});

test('two windows built again together keep what is asked apart', async () => {
  const [one, two] = [ui.WebView.handle(), ui.WebView.handle()];
  const turn = signal(0);
  const both = (web, name) => () => {
    const now = turn.get();
    return Column(
      page(web, now),
      scope(() => {
        web.postMessage(`${name} ${now}`);
        return Text('');
      }),
    );
  };
  batch(() => {
    shown.set(both(one, 'one'));
    beside.set(both(two, 'two'));
  });
  const now = await sent(() => turn.set(1));
  const [first, second] = made(now);
  assert.deepEqual(messages(now), [
    [first, 'one 1'],
    [second, 'two 1'],
  ]);
  beside.set(() => Text(''));
});

test('a dialog shown by a builder that throws sends its own', async () => {
  const web = ui.WebView.handle();
  const turn = signal(0);
  const dialog = () =>
    Column(
      page(web),
      scope(() => {
        web.postMessage('in the dialog');
        return Text('');
      }),
    );
  const asks = () => {
    showDialog({ title: 'Dialog', content: dialog });
    throw new Error('thrown');
  };
  shown.set(() => (turn.get() === 0 ? Text('') : scope(asks)));
  const now = await sent(() => turn.set(1));
  assert.deepEqual(reported.splice(0), ['error in the children of ui.ControlSizeScope: thrown']);
  assert.deepEqual(messages(now), [[made(now)[0], 'in the dialog']]);
});

test('a dialog says what the toolbar does behind it', async () => {
  const opens = async (options) => {
    const now = await sent(() => shown.set(() => scope(() => (showDialog({ title: 'Dialog', content: () => Text(''), ...options }), Text('')))));
    return now.flatMap(({ ShowDialog: d }) => (d ? [d.dialog.toolbar] : []));
  };
  assert.deepEqual(await opens({}), ['Blocked']);
  assert.deepEqual(await opens({ toolbar: 'blocked' }), ['Blocked']);
  assert.deepEqual(await opens({ toolbar: 'active' }), ['Active']);
  assert.throws(() => showDialog({ title: 'Dialog', content: () => Text(''), toolbar: 'alive' }), /toolbar/);
});

test('a scope that writes what its list reads starts the next build after its own', async () => {
  const web = ui.WebView.handle();
  const keys = signal([0, 1]);
  const log = [];
  shown.set(() =>
    List(
      () => keys.get(),
      (key) =>
        key % 2 === 0
          ? page(web)
          : scope(() => {
              const now = keys.peek().join();
              log.push(`build ${now}`);
              onCleanup(() => log.push(`clean up ${now}`));
              effect(() => void log.push(`effect of ${now} reads ${keys.get().join()}`));
              web.postMessage(now);
              if (now === '2,1') keys.set([4, 1]);
              return Text(now);
            }),
      (key) => key,
    ),
  );
  log.length = 0;
  const now = await sent(() => keys.set([2, 1]));
  const pages = made(now);
  assert.equal(pages.length, 2);
  assert.deepEqual(messages(now), [
    [pages[0], '2,1'],
    [pages[1], '4,1'],
  ]);
  for (const over of ['0,1', '2,1']) {
    const at = log.indexOf(`clean up ${over}`);
    assert.ok(at >= 0, log.join('; '));
    const late = log.slice(at + 1).filter((line) => line.startsWith(`effect of ${over} `) || line === `build ${over}`);
    assert.deepEqual(late, [], log.join('; '));
  }
  assert.ok(log.includes('build 4,1'), log.join('; '));
});

/** A page, a scope that asks it to start, and a closure with one that asks it to render. */
const startsUp = (web) => () => {
  const asks = (text) => () =>
    scope(() => {
      web.postMessage(text);
      return Text(text);
    });
  return Column(page(web), asks('initialize')(), Dyn(asks('render')));
};
// Each kind of root of its own. An app cannot open a window once it runs, nor
// does the core ask for a cell while something is built; that both go through
// the same boundary as a dialog is what counts here.
const roots = {
  'a window': (build) => {
    const options = { title: 'three' };
    internals.openWindow(internals.createWindow(options), options, build);
  },
  'a dialog': (build) => void showDialog({ title: 'Dialog', content: build }),
  "a list's cell": (build, list) => {
    const factory = register({ build });
    const cell = { table: 900, row: 1, column: 0, mount: 1 };
    runtime.dispatch([{ Node: { id: list, seq: 0, subject: 0, kind: { CellsWanted: [{ cell, factory }] } } }]);
  },
};
for (const [what, open] of Object.entries(roots)) {
  test(`${what} opened by a scope of a row that stays has its own turns`, async () => {
    for (const throws of [false, true]) {
      const [own, web] = [ui.WebView.handle(), ui.WebView.handle()];
      const opens = signal(false);
      const rows = ui.List({ items: ['one'], key: (row) => row, row: (row) => ({ title: row }) });
      let list = 0;
      const row = (now) =>
        scope(() => {
          if (now) {
            own.postMessage('before');
            open(startsUp(web), list);
            own.postMessage('after');
            if (throws) throw new Error('the builder');
          }
          return Text('');
        });
      await sent(() => shown.set(() => Text('')));
      const first = await sent(() => shown.set(() => Column(page(own), rows, List(() => [opens.get()], row, () => 'preview'))));
      list = first.find(({ CreateNode: c }) => c?.kind.Composite === rows.spec.tag).CreateNode.id;
      const now = await sent(() => opens.set(true));
      const [fresh, ...more] = made(now);
      assert.deepEqual(more, []);
      const texts = (inside) => messages(now).flatMap(([id, text]) => ((id === fresh) === inside ? [text] : []));
      assert.deepEqual(texts(true), ['initialize', 'render']);
      assert.deepEqual(texts(false), throws ? [] : ['before', 'after']);
      assert.equal(reported.splice(0).length, throws ? 1 : 0);
      assert.equal(messages(await sent(() => own.postMessage('later'))).length, 1);
    }
  });
}

/** The user chose in the menu of rows before the app changed `what`: whether it still runs. */
const choices = {
  'nothing changes': [true, () => {}],
  'a row of none of its own goes': [true, ({ stores }) => stores[0].splice(2, 1)],
  'one of its rows goes': [false, ({ stores }) => stores[0].splice(1, 1)],
  // The items of a sidebar are never disabled.
  'one of its rows is disabled': [false, ({ off }) => off.set('bea')],
  'another is disabled': [true, ({ off }) => off.set('cyd')],
  'other rows with the same keys are shown': [false, ({ account }) => account.set(1)],
};
const rowed = {
  List: ({ items, key, disabled, contextMenu }) => ui.List({ items, key, contextMenu, row: (title) => ({ title, disabled: disabled(title) }) }),
  Table: ({ items, key, disabled, contextMenu }) =>
    ui.Table({ items, key, disabled, contextMenu, columns: [{ id: 'name', title: 'Name', cell: (text) => ({ text }) }] }),
  Sidebar: ({ account, names, contextMenu }) =>
    Dyn(() => ui.Sidebar({ selected: null, items: names[account.get()], contextMenu })),
};
for (const [kind, build] of Object.entries(rowed)) {
  test(`a choice in the menu of a ${kind} is for the rows as they are when it runs`, async () => {
    for (const [what, [runs, change]] of Object.entries(choices)) {
      if (kind === 'Sidebar' && what.endsWith('disabled')) continue;
      const [account, off, ran] = [signal(0), signal(null), []];
      const stores = [0, 1].map(() => new RowStore(['ada', 'bea', 'cyd']));
      const names = stores.map((store) => () => store.toArray().map((key) => ({ key, title: key })));
      const items = () => stores[account.get()];
      const contextMenu = [{ title: 'Remove', onInvoke: (keys) => ran.push(keys.join('+')) }];
      const disabled = (name) => off.get() === name;
      const rows = build({ items, account, names, key: (name) => name, disabled, contextMenu });
      await sent(() => shown.set(() => Text('')));
      const first = await sent(() => shown.set(() => rows));
      const list = first.find((op) => op.SetContextMenu).SetContextMenu.id;
      const [{ SetCommands: commands }] = first.filter((op) => op.SetCommands);
      const [callback] = JSON.stringify(commands).match(/(?<="callback":)\d+/);
      // The core tells whose menu it shows, and what was chosen in it.
      runtime.dispatch([{ Node: { id: list, seq: 0, subject: 0, kind: { RowMenuShown: ['ada', 'bea'] } } }]);
      change({ stores, off, account });
      runtime.dispatch([{ Command: { id: `@${list}/0`, callback: Number(callback), window: 1, row_menu: { node: list, subject: 0, keys: ['ada', 'bea'] } } }]);
      assert.deepEqual(ran, runs ? ['ada+bea'] : [], `${kind}, ${what}`);
    }
  });
}

test('a choice in a menu that went is for nothing, also once there is another', async () => {
  for (const other of [false, true]) {
    const stores = [0, 1].map(() => new RowStore(['ada']));
    const [at, menu] = [signal(0), signal(true)];
    const ran = [];
    const contextMenu = [{ title: 'Remove', onInvoke: (keys) => ran.push(keys.join()) }];
    const rows = Dyn(() => {
      const items = stores[at.get()];
      return ui.List({ items, key: (name) => name, row: (title) => ({ title }), ...(menu.get() ? { contextMenu } : {}) });
    });
    await sent(() => shown.set(() => Text('')));
    const first = await sent(() => shown.set(() => rows));
    const node = first.find((op) => op.SetContextMenu).SetContextMenu.id;
    const [callback] = JSON.stringify(first.find((op) => op.SetCommands)).match(/(?<="callback":)\d+/);
    const choose = (subject) =>
      runtime.dispatch([{ Command: { id: `@${node}/0`, callback: Number(callback), window: 1, row_menu: { node, subject, keys: ['ada'] } } }]);
    choose(0);
    assert.deepEqual(ran, ['ada']);
    await sent(() => menu.set(false));
    choose(0);
    // No menu follows the rows while there is none.
    if (other) await sent(() => at.set(1));
    await sent(() => menu.set(true));
    choose(0);
    assert.deepEqual(ran, ['ada'], `another store: ${other}`);
  }
});

const named = (name) => ({ name });

/** Lists of two stores with the same keys, whose menu is there while `menu` is, and what they have the core do. */
async function listOfTwo(row = (title) => ({ title })) {
  const stores = [0, 1].map(() => new RowStore(['ada', 'bea'].map(named)));
  const [at, menu, ran] = [signal(0), signal(true), []];
  const contextMenu = [{ title: 'Remove', onInvoke: (keys) => ran.push(`${at.peek()}/${keys.join('+')}`) }];
  await sent(() => shown.set(() => Text('')));
  const list = Dyn(() => ui.List({ items: () => stores[at.get()], key: ({ name }) => name, row: (item) => row(item.name, at, item), ...(menu.get() ? { contextMenu } : {}) }));
  const first = await sent(() => shown.set(() => list));
  const node = first.find((op) => op.SetContextMenu).SetContextMenu.id;
  const chosen = (list, row_menu) => {
    const [callback] = JSON.stringify(list.findLast((op) => op.SetCommands)).match(/(?<="callback":)\d+/);
    return { Command: { id: `@${row_menu.node}/0`, callback: Number(callback), window: 1, row_menu } };
  };
  /** What the props of the list are set to in `list`, in order. */
  const props = (list) => list.flatMap(writes).flatMap((p) => (p.id === node && ['items', 'rows', 'subject', 'maybeSubject'].includes(p.name) ? [p.name] : []));
  return { stores, at, menu, ran, node, first, chosen, props };
}

test('a command that does not say which rows it is for runs nothing, and the next one runs', async () => {
  const { node, first, chosen, ran } = await listOfTwo();
  const good = { node, subject: 0, keys: ['ada'] };
  const bad = [
    { ...good, keys: null },
    { ...good, keys: 'ada' },
    { ...good, keys: [1] },
    { subject: 0, keys: ['ada'] },
    { ...good, node: String(node) },
    { ...good, subject: -1 },
    { ...good, subject: 0.5 },
    [],
    0,
    '',
    false,
  ];
  for (const row_menu of bad) {
    runtime.dispatch([chosen(first, row_menu), chosen(first, good)]);
    assert.deepEqual(ran.splice(0), ['0/ada'], JSON.stringify(row_menu));
    const [said, ...more] = reported.splice(0);
    assert.deepEqual(more, []);
    assert.equal(said, `a command from the core was lost (a bug in the host): the command '@${row_menu.node}/0' has the row_menu ${JSON.stringify(row_menu)}`);
  }
});

test('the core hears last whose rows they are, also when a row asks for something at once', async () => {
  const { at, props } = await listOfTwo((title, at) => {
    if (at.peek() === 1) showToast({ message: title, window: one });
    return { title: `${at.peek()} ${title}` };
  });
  const now = await sent(() => at.set(1));
  assert.equal(now.filter((op) => op.ShowToast).length, 2);
  assert.deepEqual(props(now), ['rows', 'subject']);
  assert.ok(now.at(-1).SetRecord);
});

test('the rows of another store and their number are of one batch, whatever is asked for in between', async () => {
  const asks = [() => showToast({ message: 'there', window: one }), () => registerFont('None', '/no/such/font.ttf')];
  for (const ask of asks) {
    const { stores, at, props } = await listOfTwo((title, at) => ({ title: `${at.peek()} ${title}` }));
    // Outside a handler, each write is seen to at once.
    const now = await sent(() => {
      stores[0].push(named('cyd'));
      at.set(1);
      ask();
      stores[1].push(named('dan'));
      ask();
    });
    assert.deepEqual(props(now), ['rows', 'subject']);
    assert.match(JSON.stringify(now), /"rows".*0 cyd.*1 ada.*1 dan/);
    const own = batches.filter((batch) => props(batch).length > 0);
    assert.deepEqual(own.length, 1);
    assert.equal(batches.length, 3);
  }
});

test('what is asked for in the turn does not hold back a list that went', async () => {
  const { at, node } = await listOfTwo((title, at) => ({ title: `${at.peek()} ${title}` }));
  await sent(() => {
    at.set(1);
    shown.set(() => Text(''));
    showToast({ message: 'there', window: one });
  });
  const removed = batches.findIndex((batch) => batch.some((op) => op.RemoveNode));
  const after = batches.slice(removed + 1).flat();
  assert.deepEqual(after.filter((op) => op.SetCompositeProp?.id === node), []);
});

// Those that were made have callbacks, which the core never has to give back.
test('rows that fail to come hold nothing', async () => {
  for (const edits of [false, true]) {
    const lost = {
      get name() {
        throw new Error('no name');
      },
    };
    const stores = [new RowStore([named('ada')]), new RowStore([])];
    const at = signal(0);
    const list = ui.List({ items: () => stores[at.get()], key: ({ name }) => name, row: ({ name }) => ({ title: name, accessory: name === 'ada' ? undefined : () => Text(name) }) });
    await sent(() => shown.set(() => Text('')));
    await sent(() => shown.set(() => list));
    const counts = [];
    for (let i = 0; i < 4; i++) {
      if (edits) {
        await sent(() => stores[0].splice(1, 0, [named(`new ${i}`), lost]));
        await sent(() => stores[0].splice(1, 2));
      } else {
        stores[1].setAll([named(`new ${i}`), lost]);
        await sent(() => at.set(1));
        await sent(() => at.set(0));
      }
      counts.push(coverage.held().callbacks);
    }
    assert.deepEqual(new Set(counts.slice(1)).size, 1, `${edits ? 'edits' : 'another store'}: ${counts}`);
    assert.equal(reported.splice(0).length, 4);
  }
});

test('nor does it hear of a list that is gone again', async () => {
  const { at, props } = await listOfTwo();
  const now = await sent(() => {
    at.set(1);
    shown.set(() => Text(''));
  });
  assert.deepEqual(props(now).filter((name) => name === 'subject'), []);
});

test('a row that cannot be shown is nothing of another store, where both have it', async () => {
  const { stores, at } = await listOfTwo((name, at, { broken }) => {
    if (broken) throw new Error('broken');
    return { title: `${at.peek()} ${name}` };
  });
  const both = { name: 'bea', broken: true };
  stores[1].update(1, () => both);
  await sent(() => stores[0].update(1, () => both));
  const now = JSON.stringify(await sent(() => at.set(1)));
  assert.ok(now.includes('["key",{"Text":"bea"}],["title",{"Text":""}]'), now);
  assert.equal(reported.splice(0).length, 2);
});

test('edits that failed in the middle are made once they can be', async () => {
  const { stores, props } = await listOfTwo();
  const late = {
    get name() {
      return this.is ?? assert.fail('no name yet');
    },
  };
  const failed = await sent(() => {
    batch(() => {
      stores[0].insert(0, named('new'));
      stores[0].push(late);
    });
  });
  assert.deepEqual(props(failed), []);
  assert.equal(reported.splice(0).length, 1);
  const now = await sent(() => stores[0].update(3, (row) => Object.assign(row, { is: 'last' })));
  assert.deepEqual(props(now), ['items', 'maybeSubject']);
  assert.deepEqual(JSON.stringify(now).match(/(?<="title",{"Text":")\w+/g), ['new', 'ada', 'bea', 'last']);
});

/** The core refused an op about the widget `node`, in the batch it had last. */
const refusal = (node, error = { UnknownNode: 987654321 }, number = lastBatch) => ({
  Rejected: { error, batch: { generation: 1, number }, op: 1, node, request: null, lost: 0, stale: [node] },
});

test('after a refusal the core has all rows before a menu can open for them', async () => {
  // All rows at once, and with them the menu that there is.
  const { stores, at, menu, props, chosen, node, ran } = await listOfTwo();
  await sent(() => menu.set(false));
  await sent(() => at.set(1));
  assert.deepEqual(props(await sent(() => runtime.dispatch([refusal(node)]))), ['items', 'maybeSubject']);
  await sent(() => menu.set(true));
  const now = await sent(() => runtime.dispatch([refusal(node)]));
  assert.deepEqual(props(now), ['items', 'maybeSubject']);
  const { subject, menu: entries } = now.find((op) => op.SetRecord).SetRecord;
  assert.deepEqual(entries, [{ Command: `@${node}/0` }]);
  runtime.dispatch([{ Command: { id: `@${node}/0`, callback: known.get(`@${node}/0`).callback, window: 1, row_menu: { node, subject, keys: ['ada'] } } }]);
  assert.deepEqual(ran, ['1/ada']);
  // And from then on what changed.
  assert.deepEqual(props(await sent(() => stores[1].push(named('cyd')))), ['rows']);
  assert.equal(reported.splice(0).length, 2);
});

test('after a refusal an edit in the same store sends all rows once', async () => {
  const { stores, props, node } = await listOfTwo();
  const now = await sent(() => {
    runtime.dispatch([refusal(node)]);
    stores[0].push(named('cyd'));
  });
  // The core has the first of them on its way, so the second is an edit.
  assert.deepEqual(props(now), ['items', 'maybeSubject', 'rows']);
  assert.deepEqual(props(await sent(() => stores[0].push(named('dan')))), ['rows']);
  assert.equal(reported.splice(0).length, 1);
});

test('after a refusal the core has the rows of another store, also if they read the same', async () => {
  const at = signal(0);
  const stores = ['one', 'two', 'two'].map((title) => new RowStore([{ key: 'ada', title }]));
  const contextMenu = [{ title: 'Remove', onInvoke: () => {} }];
  const first = await sent(() => shown.set(() => ui.List({ items: () => stores[at.get()], key: ({ key }) => key, row: ({ title }) => ({ title }), contextMenu })));
  const { id } = first.find((op) => op.SetContextMenu).SetContextMenu;
  await sent(() => at.set(1));
  runtime.dispatch([refusal(id)]);
  // Nothing differs from the rows that were sent, but the core has none of those yet.
  const now = await sent(() => {
    at.set(2);
    runtime.dispatch([refusal(id)]);
  });
  assert.deepEqual(now.flatMap(writes).map((p) => p.name), ['items', 'accessoryKeys', 'subject']);
  assert.match(JSON.stringify(now), /two/);
  assert.equal(reported.splice(0).length, 2);
});

test('after a refusal nothing is sent for a list that is gone again', async () => {
  const { at, node } = await listOfTwo();
  const now = await sent(() => {
    batch(() => {
      at.set(1);
      shown.set(() => Text(''));
    });
    runtime.dispatch([refusal(node)]);
  });
  // It goes with what it is in, so any op for it would be refused.
  assert.ok(now.some((op) => op.RemoveNode));
  assert.deepEqual(now.flatMap(writes).filter((p) => p.id === node), []);
  assert.equal(reported.splice(0).length, 1);
});

test('a refusal that is older than the whole record is over', async () => {
  const { at, node, props } = await listOfTwo();
  await sent(() => at.set(1));
  const [older, newer] = [lastBatch, (await sent(() => at.set(0)), lastBatch)];
  // Both refused: the first report has the record sent as it is now.
  assert.deepEqual(props(await sent(() => runtime.dispatch([refusal(node, undefined, older)]))), ['items', 'maybeSubject']);
  assert.deepEqual(props(await sent(() => runtime.dispatch([refusal(node, undefined, newer)]))), []);
  assert.equal(reported.splice(0).length, 2);
});

test('a record that is refused again waits for a change, and the app hears of it once', async () => {
  const { stores, node, props } = await listOfTwo();
  const error = { BadRecord: 'List: no' };
  assert.deepEqual(props(await sent(() => runtime.dispatch([refusal(node, error)]))), ['items', 'maybeSubject']);
  // That one was refused as well. Nothing changed, so nothing is sent.
  assert.deepEqual(await sent(() => runtime.dispatch([refusal(node, error)])), []);
  assert.equal(reported.splice(0).length, 2);
  for (const name of ['cyd', 'dan']) {
    assert.deepEqual(props(await sent(() => stores[0].push(named(name)))), ['items', 'maybeSubject'], name);
    assert.deepEqual(await sent(() => runtime.dispatch([refusal(node, error)])), []);
  }
  assert.deepEqual(reported.splice(0), [], 'the same again');
  // The change came before the report of the refusal: that state is a newer one.
  await sent(() => stores[0].push(named('eve')));
  const whole = lastBatch;
  assert.deepEqual(props(await sent(() => stores[0].push(named('fay')))), ['rows']);
  assert.deepEqual(props(await sent(() => runtime.dispatch([refusal(node, error, whole)]))), ['items', 'maybeSubject']);
  // And then it is there.
  runtime.dispatch([{ Node: { id: node, seq: 0, subject: 0, kind: { Activated: ['ada'] } } }]);
  assert.deepEqual(props(await sent(() => stores[0].push(named('gus')))), ['rows']);
  reported.splice(0);
});

test('a scope at the root of a window has its content fill it, and takes no layout', async () => {
  const styles = (now) => now.flatMap(({ SetStyle: s }) => (s ? [[s.id, s.style.flex_grow, s.style.min_height]] : []));
  for (const content of [Column(Text('')), () => Column(Text('')), () => [Column(Text(''))], () => scope(Column(Text(''))), Dyn(() => scope(Column(Text(''))))]) {
    const now = await sent(() => shown.set(() => scope(content)));
    const kinds = new Map(now.flatMap(({ CreateNode: c }) => (c ? [[c.id, c.kind]] : [])));
    const filled = styles(now).filter(([, grow]) => grow === 1);
    assert.ok(filled.some(([id]) => kinds.get(id) === 'Column'), JSON.stringify(now));
    for (const [id, , height] of filled) {
      assert.notEqual(typeof kinds.get(id), 'object', 'a scope');
      assert.deepEqual(height, { Px: 0 });
    }
    await sent(() => shown.set(() => Text('')));
  }
});

/**
 * What the core has of the last window's commands, menus and rows, where it
 * refuses the ops that `refuses` says, and those that name a command it has not.
 */
function coreOf(refuses = () => false) {
  const core = { commands: new Map(), menus: new Map(), subjects: new Map(), stale: new Set(), refused: 0 };
  const known = (entries) => entries.every(({ Command: id }) => core.commands.has(id));
  const PARTS = ['items', 'rows', 'columns', 'footer', 'selected', 'accessoryKeys'];
  /** Carry `op` out. Whether it could be. */
  const apply = (op) => {
    const { SetCommands: c, SetCommandState: s, SetContextMenu: m, SetRecord: r } = op;
    if (refuses(op) || (m && !known(m.entries)) || (r && !known(r.menu))) return false;
    if (c) core.commands = new Map(c.commands.map((one) => [one.id, one]));
    else if (s) core.commands.get(s.command).enabled = s.enabled;
    else if (m) core.menus.set(m.id, m.entries);
    else if (r) {
      core.menus.set(r.id, r.menu);
      core.subjects.set(r.id, r.subject);
      core.stale.delete(r.id);
    }
    return true;
  };
  core.take = () => {
    while (batches.length > 0) {
      const all = batches.shift();
      const events = [];
      for (const [i, op] of all.entries()) {
        const id = op.SetContextMenu?.id ?? op.SetRecord?.id ?? (PARTS.includes(op.SetCompositeProp?.name) ? op.SetCompositeProp.id : undefined);
        const edits = op.SetRecord?.props.some(([name]) => name === 'rows') ?? true;
        if (core.stale.has(id) && edits) continue;
        if (apply(op)) continue;
        core.refused++;
        if (id !== undefined) core.stale.add(id);
        const error = { BadBatch: 'not this one' };
        events.push({ Rejected: { error, batch: { generation: 1, number: all.number }, op: i + 1, node: id ?? null, request: null, lost: 0, stale: id === undefined ? [] : [id] } });
      }
      if (events.length > 0) runtime.dispatch(events);
    }
  };
  /** Open the menu of the row `ada` of `node`: what choosing each entry sends. */
  core.open = (node) =>
    (core.stale.has(node) ? [] : core.menus.get(node) ?? []).flatMap(({ Command: id }) => {
      const { callback, enabled } = core.commands.get(id);
      const row_menu = { node, subject: core.subjects.get(node) ?? 0, keys: ['ada'] };
      return enabled ? [() => runtime.dispatch([{ Command: { id, callback, window: 1, row_menu } }])] : [];
    });
  return core;
}

/** The two accounts of an app, whose rows and commands are for the one it is `at`. */
async function accounts(kind, { named: byName = false, refuses, menuFirst = false, ...more } = {}) {
  const core = coreOf(refuses);
  const ran = [];
  const stores = [0, 1].map(() => new RowStore(['ada', 'bea']));
  // Two signals, so that a test says what hears of the switch first.
  const [rows, at, version, fails] = [signal(0), signal(0), signal(0), signal(false)];
  const remove = () => {
    const [mine, by] = more.still ? [] : [at.get(), version.get()];
    if (fails.get()) throw new Error('not known yet');
    return { title: 'Remove', onInvoke: more.pick?.() ?? more.handler ?? (() => ran.push(`${mine}.${by}`)), ...more.state, ...more.look?.(mine) };
  };
  shown.set(() => Text(''));
  runtime.dispatch([]);
  batches = [];
  own.set(byName ? () => [{ id: 'remove', ...remove() }] : () => []);
  const contextMenu = !byName ? () => [remove()] : more.entries ? () => more.entries(at.get(), version.get()) : ['remove'];
  const build = {
    List: () => ui.List({ items: () => stores[rows.get()], key: (key) => key, contextMenu, row: (title) => ({ title }) }),
    Table: () => ui.Table({ items: () => stores[rows.get()], key: (key) => key, contextMenu, columns: [{ id: 'name', title: 'Name', cell: (text) => ({ text }) }] }),
    Sidebar: () => {
      const items = stores.map((store) => signal(store.toArray().map((key) => ({ key, title: key }))));
      return Dyn(() => ui.Sidebar({ selected: null, items: items[rows.get()], contextMenu }));
    },
  }[kind];
  shown.set(build);
  runtime.dispatch([]);
  const { id: node } = batches.flat().map(menuIn).findLast((menu) => menu?.entries.length > 0);
  core.take();
  const turn = (change) => {
    change();
    runtime.dispatch([]);
    core.take();
  };
  /** Go to the other account; `beside` is what else the app does in between, and `before` first. */
  const go = (beside = () => {}, before = () => {}) =>
    turn(() => {
      before();
      const to = 1 - at.peek();
      const first = menuFirst ? [at, rows] : [rows, at];
      first[0].set(to);
      beside();
      first[1].set(to);
    });
  const choose = () => {
    const all = core.open(node);
    for (const run of all) run();
    return [all.length, ran.splice(0).join()];
  };
  return { core, node, ran, stores, at, version, fails, turn, go, choose };
}
const KINDS = ['List', 'Table', 'Sidebar'];
/** Each kind with a menu's own item and with a command of the window's. */
const everyWay = (check) => async () => {
  for (const kind of KINDS) {
    for (const named of [false, true]) {
      for (const menuFirst of [false, true]) await check({ kind, named, menuFirst, way: `${kind}, named: ${named}, menu first: ${menuFirst}` });
    }
  }
};

test(
  'a callback made for the rows before runs nothing for others with the same keys',
  everyWay(async ({ kind, named, menuFirst, way }) => {
    for (const [what, beside] of Object.entries({ toast: () => showToast({ message: 'Switched', window: one }), font: () => registerFont('Mine', new Uint8Array([1])) })) {
      let stop = false;
      const app = await accounts(kind, { named, menuFirst, refuses: (op) => stop && op.SetCommands });
      assert.deepEqual(app.choose(), [1, '0.0'], way);
      stop = true;
      app.go(beside);
      assert.ok(app.core.refused > 0, `${way}, ${what}`);
      // Whatever came of the rows, what the first account had is not done to them.
      app.turn(() => app.stores[1].push('cyd'));
      const [, did] = app.choose();
      assert.ok(did === '' || did === '1.0', `${way}, ${what}: ${did}`);
      stop = false;
      app.turn(() => app.version.set(1));
      app.turn(() => app.stores[1].push('dan'));
      assert.deepEqual(app.choose(), [1, '1.1'], `${way}, ${what}`);
      reported.splice(0);
    }
  }),
);

test('a handler that never changes serves every record, also where the core was not told again', async () => {
  for (const kind of KINDS) {
    const ran = [];
    const app = await accounts(kind, { handler: () => ran.push('any') });
    for (const _ of [1, 2, 3]) {
      app.go(() => showToast({ message: 'Switched', window: one }));
      assert.equal(app.choose()[0], 1);
      assert.deepEqual(ran.splice(0), ['any'], kind);
    }
  }
});

test(
  'an open menu runs what it was opened with, if that was replaced for the same record',
  everyWay(async ({ kind, named, menuFirst, way }) => {
    const app = await accounts(kind, { named, menuFirst });
    // Rows that stay, then the first ones of a record, right after the switch.
    for (const mine of [0, 1, 0]) {
      if (mine !== app.at.peek()) app.go();
      const was = app.version.peek();
      const [open] = app.core.open(app.node);
      app.turn(() => app.version.set(was + 1));
      open();
      assert.deepEqual(app.ran.splice(0), [`${mine}.${was}`], way);
      const [late] = app.core.open(app.node);
      app.go();
      late();
      assert.deepEqual(app.ran, [], way);
      app.go();
    }
  }),
);

test(
  'a menu that cannot be built for other rows is none, until it can',
  everyWay(async ({ kind, named, menuFirst, way }) => {
    const app = await accounts(kind, { named, menuFirst });
    const failed = (n) => assert.deepEqual(reported.splice(0), Array(n).fill(`error in ${named ? 'commands' : 'a context menu'}: not known yet`), way);
    // For the same rows the last one stays.
    app.turn(() => app.fails.set(true));
    failed(1);
    assert.deepEqual(app.choose(), [1, '0.0'], way);
    app.turn(() => app.fails.set(false));
    assert.deepEqual(app.choose(), [1, '0.0'], way);
    const [open] = app.core.open(app.node);
    app.go(undefined, () => app.fails.set(true));
    reported.splice(0);
    open();
    assert.deepEqual(app.ran, [], way);
    assert.deepEqual(app.choose(), [named ? 1 : 0, ''], way);
    // A command in the menu bar is for no rows.
    if (named) {
      const { callback } = app.core.commands.get('remove');
      runtime.dispatch([{ Command: { id: 'remove', callback, window: 1 } }]);
      assert.deepEqual(app.ran.splice(0), ['0.0'], way);
    }
    app.turn(() => app.version.set(1));
    failed(1);
    assert.deepEqual(app.choose()[1], '', way);
    app.turn(() => app.fails.set(false));
    assert.deepEqual(app.choose(), [1, '1.1'], way);
    // It failed for the rows it is of, and these go: before they do.
    app.turn(() => app.fails.set(true));
    assert.deepEqual(app.choose(), [1, '1.1'], way);
    app.go();
    assert.equal(app.choose()[1], '', way);
    app.turn(() => app.fails.set(false));
    assert.deepEqual(app.choose(), [1, '0.1'], way);
    reported.splice(0);
  }),
);

test(
  'nor is one that failed for other rows after them, or after the same turn built it for the ones before',
  everyWay(async ({ kind, named, menuFirst, way }) => {
    for (const again of [false, true]) {
      const app = await accounts(kind, { named, menuFirst });
      app.go(() => {
        if (again) app.version.set(1);
        app.fails.set(true);
      });
      const [, did] = app.choose();
      // Made for the other account before that failed, it may be there.
      assert.ok(did === '' || (menuFirst && did === `1.${Number(again)}`), `${way}, again: ${again}: ${did}`);
      if (!named) assert.deepEqual(app.core.menus.get(app.node), [], way);
      const [open] = app.core.open(app.node);
      app.turn(() => app.fails.set(false));
      open?.();
      assert.doesNotMatch(app.ran.splice(0).join(), /^0/, way);
      assert.deepEqual(app.choose(), [1, `1.${Number(again)}`], way);
      // From here on it is these rows' own.
      app.turn(() => app.fails.set(true));
      assert.deepEqual(app.choose(), [1, `1.${Number(again)}`], way);
      app.turn(() => app.fails.set(false));
      app.turn(() => app.version.set(2));
      assert.deepEqual(app.choose(), [1, '1.2'], way);
      reported.splice(0);
    }
  }),
);

test(
  'what the turn made for the rows before, after they went, is not for the others',
  everyWay(async ({ kind, named, menuFirst, way }) => {
    let from = Infinity;
    const app = await accounts(kind, { named, menuFirst, refuses: (op) => op.SetCommands && --from < 0 });
    from = 1; // the core has what the toast sends, and not what comes after it
    app.go(() => {
      app.version.set(1);
      showToast({ message: 'Switched', window: one });
    });
    app.turn(() => app.stores[1].push('cyd'));
    const [, did] = app.choose();
    assert.ok(did === '' || (menuFirst && did === '1.1'), `${way}: ${did}`);
    reported.splice(0);
  }),
);

test('a menu that says the same for all rows fails, recovers, and is there for other rows', async () => {
  for (const kind of KINDS) {
    const app = await accounts(kind, { still: true, handler: () => app.ran.push('ran') });
    app.turn(() => app.fails.set(true));
    app.turn(() => app.fails.set(false));
    app.go();
    assert.deepEqual(app.choose(), [1, 'ran'], kind);
    reported.splice(0);
  }
});

test('a command that was replaced before the core hears of it is for the rows it was made for', async () => {
  for (const kind of KINDS) {
    const ran = [];
    const handlers = [() => ran.push('first'), () => ran.push('second')];
    const which = signal(0);
    const app = await accounts(kind, { named: true, still: true, pick: () => handlers[which.get()] });
    app.go();
    const [open] = app.core.open(app.node);
    which.set(1);
    open();
    assert.deepEqual(ran, [], kind);
    app.turn(() => {});
    app.choose();
    assert.deepEqual(ran, ['second'], kind);
  }
});

test('a list that is new knows nothing of the commands before it', async () => {
  let stop = false;
  const app = await accounts('List', { named: true, refuses: (op) => stop && op.SetCommands });
  stop = true;
  let node;
  app.turn(() => {
    app.at.set(1);
    showToast({ message: 'Switched', window: one });
    shown.set(() => Text(''));
    shown.set(() => ui.List({ items: app.stores[1], key: (key) => key, contextMenu: ['remove'], row: (title) => ({ title }) }));
    node = Math.max(...internals.nodes.keys());
  });
  assert.equal(app.core.refused, 1);
  const [open] = app.core.open(node);
  open();
  assert.deepEqual(app.ran, []);
  reported.splice(0);
});

test('a command that says something else for other rows, or is not in their menu, runs nothing there', async () => {
  for (const kind of KINDS) {
    for (const [what, look] of Object.entries({
      'another title': (mine) => ({ title: `Remove of ${mine}` }),
      'another confirmation': (mine) => ({ confirm: { title: `Remove of ${mine}?`, buttons: [{ title: 'Remove', role: 'default' }] } }),
      'no such entry': () => ({}),
    })) {
      const ran = [];
      const all = what !== 'no such entry';
      let stop = false;
      const app = await accounts(kind, {
        named: true,
        handler: () => ran.push(what),
        look,
        entries: (mine, by) => ((all || mine === 0) && by < 2 ? ['remove'] : []),
        // The menu goes with the number of the rows: refused, both are the old ones.
        refuses: (op) => stop && (op.SetCommands || (!all && menuIn(op))),
      });
      const choose = () => {
        app.choose();
        return ran.splice(0);
      };
      assert.deepEqual(choose(), [what], kind);
      stop = true;
      app.go(() => showToast({ message: 'Switched', window: one }));
      app.turn(() => app.stores[1].push('cyd'));
      assert.ok(app.core.refused > 0);
      assert.deepEqual(choose(), [], `${kind}, ${what}`);
      stop = false;
      app.go();
      app.turn(() => app.version.set(1));
      assert.deepEqual(choose(), [what], kind);
      // For the same rows an open menu may have what is not in it any more.
      const [open] = app.core.open(app.node);
      app.turn(() => app.version.set(2));
      assert.deepEqual(app.core.open(app.node), [], kind);
      open();
      assert.deepEqual(ran.splice(0), [what], kind);
      reported.splice(0);
    }
  }
});

test('where two windows declare a command, the one made for other rows does not vouch for the other', async () => {
  const ran = [];
  const app = await accounts('List', { named: true, still: true, handler: () => ran.push('before') });
  // The first window's is the one that runs. The second's is made again for the other account.
  app.turn(() => besides.set(() => [{ id: 'remove', title: `Remove ${app.at.get()}`, onInvoke: () => ran.push('beside') }]));
  app.go();
  const [open] = app.core.open(app.node);
  app.turn(() => own.set(() => [{ id: 'remove', title: 'Remove', onInvoke: () => ran.push('after') }]));
  open();
  assert.deepEqual(ran, []);
  assert.equal(app.choose()[0], 1);
  assert.deepEqual(ran, ['after']);
  app.turn(() => besides.set(() => []));
  assert.deepEqual([...new Set(reported.splice(0))], ["commands: two windows declare the command 'remove'"]);
});

test('a menu that was withdrawn does nothing where the core has it still', async () => {
  let stop = false;
  const app = await accounts('List', { refuses: (op) => stop && menuIn(op) });
  const [open] = app.core.open(app.node);
  stop = true;
  app.go(() => app.fails.set(true));
  app.turn(() => app.stores[1].push('cyd'));
  open();
  assert.equal(app.core.menus.get(app.node).length, 1);
  const [, did] = app.choose();
  assert.equal(did, '');
  reported.splice(0);
  // Not the command of the window's either, that is for all rows.
  const [fails, ran, at] = [signal(false), [], signal(0)];
  const stores = [0, 1].map(() => new RowStore(['ada']));
  const contextMenu = () => {
    if (fails.get()) throw new Error('not known yet');
    return ['remove'];
  };
  own.set(() => [{ id: 'remove', title: 'Remove', onInvoke: () => ran.push('ran') }]);
  shown.set(() => Text(''));
  runtime.dispatch([]);
  shown.set(() => ui.List({ items: () => stores[at.get()], key: (key) => key, contextMenu, row: (title) => ({ title }) }));
  runtime.dispatch([]);
  stop = false;
  app.core.take();
  const node = Math.max(...app.core.menus.keys());
  app.core.open(node)[0]();
  assert.deepEqual(ran.splice(0), ['ran']);
  const entries = app.core.menus.get(node);
  fails.set(true);
  at.set(1);
  runtime.dispatch([]);
  app.core.take();
  assert.deepEqual(app.core.menus.get(node), []);
  app.core.menus.set(node, entries);
  app.core.open(node)[0]();
  assert.deepEqual(ran, []);
  reported.splice(0);
});

test('a scope round a plain view is not the root of its window, which that fills', () => {
  const kind = (title) => {
    const { root } = opening.find((op) => op.OpenWindow?.options.title === title).OpenWindow;
    return opening.find((op) => op.CreateNode?.id === root).CreateNode.kind;
  };
  for (const title of ['one', 'plain', 'scoped', 'both', 'nested']) assert.equal(kind(title), 'Column', title);
  assert.notEqual(kind('list'), 'Column');
});

test('a command in a menu of rows runs nothing while it is disabled, or not known not to be, for them', async () => {
  for (const named of [false, true]) {
    for (const [kind, still] of KINDS.flatMap((kind) => [[kind, false], [kind, true]])) {
      const way = `${kind}, named: ${named}, the same command for both: ${still}`;
      const [can, throws] = [signal(true), signal(false)];
      const enabled = () => {
        if (throws.get()) throw new Error('not known yet');
        return can.get();
      };
      const ran = [];
      const app = await accounts(kind, { named, still, handler: () => ran.push('ran'), state: { enabled } });
      const choose = () => {
        app.choose();
        return ran.splice(0).join();
      };
      const [open] = app.core.open(app.node);
      // The core has not heard of it when the user chooses.
      can.set(false);
      open();
      assert.deepEqual(ran, [], way);
      app.turn(() => can.set(true));
      assert.equal(choose(), 'ran', way);
      // It is known for these rows, and not for the others.
      app.turn(() => throws.set(true));
      assert.equal(choose(), 'ran', way);
      app.go();
      assert.equal(choose(), '', way);
      app.turn(() => throws.set(false));
      assert.equal(choose(), 'ran', way);
      // It said so for the others too, in the turn that showed them.
      app.go(() => {
        can.set(false);
        can.set(true);
      });
      app.turn(() => throws.set(true));
      assert.equal(choose(), 'ran', way);
      app.turn(() => throws.set(false));
      // The commands of both were asked, some more than once.
      assert.ok(reported.splice(0).length >= (still ? 1 : 2), way);
    }
  }
});

test(
  'what the app disables runs nothing, also where it replaced the handler as well',
  everyWay(async ({ kind, named, menuFirst, way }) => {
    const may = signal(true);
    const app = await accounts(kind, { named, menuFirst, state: { enabled: () => may.get() } });
    const [open, again] = [app.core.open(app.node)[0], app.core.open(app.node)[0]];
    app.turn(() =>
      batch(() => {
        may.set(false);
        app.version.set(1);
      }),
    );
    open();
    assert.deepEqual(app.ran, [], way);
    app.turn(() => may.set(true));
    again();
    assert.deepEqual(app.ran, ['0.0'], way);
  }),
);

test('a row whose key is of another type now is another row', async () => {
  const view = () => Text('view');
  const ids = (list) => [...JSON.stringify(list).matchAll(/"(?:accessory|view)",{"Int":(\d+)/g)].map(([, id]) => id);
  for (const kind of ['List', 'Table']) {
    for (const how of ['update', 'setAll']) {
      const ran = [];
      const store = new RowStore([{ id: 42 }, { id: 7 }]);
      const contextMenu = [{ title: 'Remove', onInvoke: ([key]) => ran.push(key) }];
      const shape = kind === 'List' ? { row: () => ({ title: 'Row', accessory: view }) } : { columns: [{ id: 'name', title: 'Name', cell: () => ({ view }) }] };
      await sent(() => shown.set(() => Text('')));
      const first = await sent(() => shown.set(() => ui[kind]({ items: store, key: ({ id }) => id, contextMenu, ...shape })));
      const id = first.find((op) => op.SetContextMenu).SetContextMenu.id;
      const { callback } = known.get(`@${id}/0`);
      const choose = (subject, key) =>
        runtime.dispatch([{ Command: { id: `@${id}/0`, callback, window: 1, row_menu: { node: id, subject, keys: [key] } } }]);
      choose(0, '42');
      assert.deepEqual(ran.splice(0), [42]);
      const now = await sent(() => (how === 'update' ? store.update(0, () => ({ id: '42' })) : store.setAll([{ id: '42' }, { id: 7 }])));
      assert.equal(ids(now).filter((id) => !ids(first).includes(id)).length, 1, `${kind}, ${how}: its view`);
      choose(0, '42');
      assert.deepEqual(ran, [], `${kind}, ${how}: made for the row before`);
      const { value } = writes(now.at(-1)).at(-1);
      choose(value.Int, '42');
      choose(value.Int, '7');
      assert.deepEqual(ran, ['42', 7], `${kind}, ${how}`);
      const later = await sent(() => store.update(1, () => ({ id: 7 })));
      assert.ok(!later.some((op) => op.SetRecord));
    }
  }
});

test('a view made by the same function is made again for other rows, and only for them', async () => {
  const view = () => Text('view');
  const shape = { key: ({ id }) => id, row: () => ({ title: 'Row', accessory: view }) };
  const [red, blue] = [0, 1].map(() => [{ id: 1 }, { id: 2 }]);
  const ids = (list) => JSON.stringify(list).match(/(?<="accessory\\?",\{\\?"Int\\?":)\d+/g) ?? [];
  const views = async (build, change) => {
    await sent(() => shown.set(() => Text('')));
    const first = ids(await sent(() => shown.set(build)));
    assert.equal(first.length, 2);
    return ids(await sent(change)).filter((id) => !first.includes(id)).length;
  };
  // Stores, and signals, of the very same rows.
  const at = signal(0);
  const stores = [red, red].map((rows) => new RowStore(rows));
  assert.equal(await views(() => ui.List({ ...shape, items: () => stores[at.get()] }), () => at.set(1)), 2);
  const signals = [signal(red), signal(red)];
  assert.equal(await views(() => Dyn(() => ui.List({ ...shape, items: signals[at.get()] })), () => at.set(0)), 2);
  // Two plain arrays may be of one record, and nobody knows: what is typed stays.
  const rows = signal(red);
  const list = () => Dyn(() => ui.List({ ...shape, items: rows.get() }));
  assert.equal(await views(list, () => rows.set([...red])), 0);
  assert.equal(await views(list, () => rows.set(red.map((row) => ({ ...row })))), 0);
  assert.equal(await views(list, () => rows.set(blue)), 0);
  // An edit is of the same record.
  assert.equal(await views(() => ui.List({ ...shape, items: stores[0] }), () => stores[0].update(0, (row) => ({ ...row }))), 0);
  // So is one after a switch.
  assert.equal(await views(() => Dyn(() => ui.List({ ...shape, items: signals[at.get()] })), () => at.set(1)), 2);
  assert.equal(ids(await sent(() => signals[1].set([...red, { id: 3 }]))).length, 1);
});

test('a row that fails has none of the text it had in another array', async () => {
  const [good, bad] = [{ id: 1, title: 'Of the first' }, { id: 1 }];
  const key = ({ id }) => id;
  const row = ({ title }) => {
    if (!title) throw new Error('not loaded');
    return { title };
  };
  const [at, rows] = [signal(0), signal([good])];
  const sources = [() => rows.get(), () => [bad]];
  await sent(() => shown.set(() => Dyn(() => ui.List({ key, row, items: sources[at.get()] }))));
  // In the same one it has the last that could be made.
  assert.deepEqual(await sent(() => rows.set([bad])), []);
  const now = JSON.stringify(await sent(() => at.set(1)));
  assert.match(now.replaceAll('\\', ''), /"title",\{"Text":""\}/);
  assert.equal(reported.splice(0).length, 2);
});

test('a part of a sidebar that cannot be read stays for the same record, and goes for another', async () => {
  for (const part of ['items', 'footer']) {
    const ran = [];
    for (const [contextMenu, first] of [undefined, [{ title: 'Remove', onInvoke: () => ran.push(part) }]].flatMap((menu) => [[menu, true], [menu, false]])) {
      const [at, fails] = [signal(0), signal(false)];
      const other = part === 'items' ? 'footer' : 'items';
      const rows = (name, key) => [{ key, title: `${name} ${key}` }];
      const failing = (name) => () => {
        if (fails.get()) throw new Error('not loaded');
        return rows(name, part);
      };
      // The first is the same for all, and may fail before the other says that the record is another.
      const same = failing('any');
      const last = (now, name) => now.flatMap(writes).findLast((p) => p.name === name)?.value;
      for (const given of [failing, () => same]) {
        at.set(0);
        fails.set(false);
        await sent(() => shown.set(() => Text('')));
        await sent(() =>
          shown.set(() =>
            Dyn(() => {
              const name = `account ${at.get()}`;
              const [mine, its] = [{ [part]: given(name) }, { [other]: signal(rows(name, other)) }];
              return ui.Sidebar({ ...(first ? mine : its), ...(first ? its : mine), contextMenu });
            }),
          ),
        );
        const what = `${part}, first: ${first}, menu: ${!!contextMenu}, a function for all: ${given !== failing}`;
        assert.equal(last(await sent(() => fails.set(true)), part), undefined, what);
        assert.equal(last(await sent(() => fails.set(false)), part) === undefined, false, what);
        const now = await sent(() =>
          batch(() => {
            fails.set(true);
            at.set(1);
          }),
        );
        assert.equal(last(now, part), 'Null', what);
        assert.match(JSON.stringify(last(now, other)), /account 1/, what);
        if (contextMenu) {
          // Where the core shows them still, they are nothing to act on.
          const { id } = now.findLast((op) => op.SetRecord).SetRecord;
          const { subject } = internals.nodes.get(id);
          const { callback } = known.get(`@${id}/0`);
          for (const [key, runs] of [[part, 0], [other, 1]]) {
            runtime.dispatch([{ Command: { id: `@${id}/0`, callback, window: 1, row_menu: { node: id, subject, keys: [key] } } }]);
            assert.equal(ran.splice(0).length, runs, `${what}: ${key}`);
          }
        }
        assert.match(JSON.stringify(last(await sent(() => fails.set(false)), part)), given === failing ? /account 1/ : /any/, what);
        assert.ok(reported.splice(0).length > 0);
      }
    }
  }
});

test('the menu of rows comes with their number, without the commands that are gone', async () => {
  const app = await accounts('List', { named: true });
  app.turn(() => own.set(() => []));
  assert.deepEqual(app.core.menus.get(app.node), [{ Command: 'remove' }]);
  // The core takes no menu that names a command which is gone.
  app.go();
  assert.deepEqual(app.core.menus.get(app.node), []);
  app.turn(() => own.set(() => [{ id: 'remove', title: 'Remove', onInvoke: () => app.ran.push('back') }]));
  assert.deepEqual(app.choose(), [1, 'back']);
});

test('a list of another store is told to be of something else where its rows have views', async () => {
  for (const views of [false, true]) {
    const stores = [0, 1].map(() => new RowStore([named('ada')]));
    const at = signal(0);
    const cell = ({ name }) => (views ? { view: () => Text(name) } : { text: name });
    await sent(() => shown.set(() => Text('')));
    await sent(() => shown.set(() => ui.Table({ items: () => stores[at.get()], key: ({ name }) => name, columns: [{ id: 'name', title: 'Name', cell }] })));
    const now = (await sent(() => at.set(1))).flatMap(writes).map((p) => p.name);
    assert.deepEqual(now, views ? ['columns', 'rows', 'subject'] : []);
  }
});

/** What the core is told in the turn of `change` of rows, and of whose they are. */
const says = async (change) =>
  (await sent(change)).flatMap(writes).flatMap(({ name }) => (['items', 'rows', 'subject', 'maybeSubject'].includes(name) ? [name] : []));

test('two plain arrays may be of one record: the menu is for nothing, and the views stay', async () => {
  const view = () => Text('view');
  const shapes = {
    List: { row: () => ({ title: 'Row', accessory: view }) },
    Table: { columns: [{ id: 'name', title: 'Name', cell: () => ({ view }) }] },
  };
  const records = [{ id: 1 }, { id: 2 }];
  for (const [kind, shape] of Object.entries(shapes)) {
    for (const contextMenu of [undefined, [{ title: 'Remove', onInvoke: () => {} }]]) {
      const [items, menu] = [signal([...records]), signal(true)];
      const what = `${kind}, a menu: ${!!contextMenu}`;
      await sent(() => shown.set(() => Text('')));
      await sent(() => shown.set(() => Dyn(() => ui[kind]({ ...shape, items: items.get(), key: ({ id }) => id, contextMenu: menu.get() ? contextMenu : undefined }))));
      assert.deepEqual(await says(() => items.set([...records])), ['rows', 'maybeSubject'], what);
      assert.deepEqual(await says(() => items.set(records.map((record) => ({ ...record })))), ['rows', 'maybeSubject'], what);
      // A store, or another signal, is another's for sure; also in one turn with a doubt.
      assert.deepEqual(await says(() => items.set(new RowStore(records))), ['rows', 'subject'], what);
      assert.deepEqual(await says(() => items.set(signal(records))), ['rows', 'subject'], what);
      assert.deepEqual(await says(() => items.peek().set([...records])), [], what);
      if (contextMenu) assert.deepEqual(await says(() => menu.set(false)), ['rows', 'maybeSubject'], what);
    }
  }
});

test('a command that was chosen runs on the object it was chosen for, and a new choice on the one there is', async () => {
  const ran = [];
  class Remove {
    id = 'remove';
    title = 'Remove';
    #from;
    constructor(from) {
      this.#from = from;
    }
    onInvoke() {
      ran.push(this.#from);
    }
  }
  const at = signal(0);
  const both = [new Remove('red'), new Remove('blue')];
  const choose = (callback) => {
    runtime.dispatch([{ Command: { id: 'remove', callback, window: 1, row_menu: null } }]);
    return ran.splice(0);
  };
  await sent(() => own.set(() => [both[at.get()]]));
  const red = known.get('remove').callback;
  await sent(() => at.set(1));
  const blue = known.get('remove').callback;
  // Chosen before the app went on, and asked about or on its way since.
  assert.deepEqual(choose(red), ['red']);
  assert.deepEqual(choose(blue), ['blue']);
  // In a menu of the rows there are now it is the one of now, also where the
  // core was not told of that: it says the same.
  const list = await sent(() => shown.set(() => ui.List({ items: ['ada'], key: (name) => name, row: (title) => ({ title }), contextMenu: ['remove'] })));
  const { id: node } = list.find((op) => op.SetContextMenu).SetContextMenu;
  runtime.dispatch([{ Command: { id: 'remove', callback: red, window: 1, row_menu: { node, subject: 0, keys: ['ada'] } } }]);
  assert.deepEqual(ran.splice(0), ['blue']);
  await sent(() => shown.set(() => Text('')));
  await sent(() => own.set(() => []));
});

test('commands made anew at each render are sent once', async () => {
  const [drawn, flag, ran] = [signal(0), signal(false), []];
  const onInvoke = function () {
    ran.push(this.checked === flag);
  };
  const checked = signal(flag);
  const toggles = signal(false);
  await sent(() =>
    own.set(() => {
      drawn.get();
      return [{ id: 'remove', title: () => 'Remove', enabled: () => true, confirm: { title: 'Remove?' }, checked: checked.get(), onInvoke }];
    }),
  );
  const { callback } = known.get('remove');
  assert.deepEqual(await sent(() => drawn.set(1)), []);
  // Another signal is something that the function can tell.
  await sent(() => checked.set(toggles));
  const after = known.get('remove').callback;
  assert.notEqual(after, callback);
  for (const callback_ of [callback, after]) runtime.dispatch([{ Command: { id: 'remove', callback: callback_, window: 1, row_menu: null } }]);
  assert.deepEqual(ran, [true, false]);
  await sent(() => own.set(() => []));
});

test('two commands are compared without a look at the declaration of a document that is closed', async () => {
  const open = new Map(['red', 'blue'].map((id) => [id, { write: true }]));
  const active = signal('red');
  const onInvoke = () => {};
  const save = (id) => ({ id: 'save', title: 'Save', onInvoke, get enabled() { return open.get(id).write; } });
  await sent(() => own.set(() => [save(active.get())]));
  const { callback } = known.get('save');
  await sent(() => {
    open.delete('red');
    active.set('blue');
  });
  assert.deepEqual(reported.splice(0), []);
  assert.equal(known.get('save').callback, callback, 'a getter makes no other command');
  await sent(() => own.set(() => []));
});

test('downloads take an explicit answer and follow their number across a change of page', async () => {
  const changes = [];
  let request;
  const url = signal('https://example.org/');
  let decide = async () => ({ path: Uint8Array.of(0xff), overwrite: true });
  await sent(() => shown.set(() => Text('before')));
  const created = await sent(() => shown.set(() => ui.WebView({
    url, downloadLimits: { panels: null, liveInApp: 6 }, downloadStrings: { allow: 'Yes' },
    onDownload(q) {
      request = q;
      q.onChange((state) => changes.push(state));
      return decide(q);
    },
  })));
  const [id] = made(created);
  assert.ok(created.some((op) => op.Listen?.id === id && op.Listen.events === 65536));
  assert.ok(created.some((op) => op.SetCompositeProp?.name === 'downloadPanels' && op.SetCompositeProp.value.Int === -1));
  const send = (kind, subject = 0) => runtime.dispatch([{ Node: { id, seq: 0, subject, kind } }]);
  const ask = async (download, subject = 0) => {
    ops = [];
    send({ DownloadRequested: { download, name: 'notes', user_initiated: true } }, subject);
    await Promise.resolve();
    runtime.dispatch([]);
    return ops.filter((op) => op.AnswerDownload).map((op) => op.AnswerDownload);
  };
  assert.deepEqual(await ask(1), [{ id, download: 1, answer: { Save: { path: { Unix: [255] }, overwrite: true } } }]);
  assert.equal(request.userInitiated, true);
  await sent(() => url.set('https://example.org/b'));
  assert.deepEqual(await ask(2), [{ id, download: 2, answer: 'Refuse' }]);
  send({ DownloadChanged: { download: 1, state: { Finished: { path: { Unix: [255] } } } } });
  send({ DownloadChanged: { download: 1, state: 'Cancelled' } });
  assert.deepEqual(changes, [{ state: 'finished', path: Uint8Array.of(255) }]);
  for (decide of [() => {}, () => { throw Error('handler'); }, async () => { throw Error('async'); }]) {
    assert.equal((await ask(3, 1))[0].answer, 'Refuse');
    assert.match(reported.shift(), /onDownload/);
  }
  decide = () => 'ask';
  assert.deepEqual((await ask(4, 1))[0].answer, { Ask: { name: null } });
  const cancelling = await sent(() => { request.cancel(); request.cancel(); });
  assert.deepEqual(cancelling.filter((op) => op.CancelDownload), [{ CancelDownload: { id, download: 4 } }]);
  let resolve;
  decide = () => new Promise((yes) => { resolve = yes; });
  assert.deepEqual(await ask(5, 1), []);
  assert.ok((await sent(() => internals.endDownloads())).includes('EndDownloads'));
  ops = [];
  resolve('ask');
  await Promise.resolve();
  runtime.dispatch([]);
  assert.ok(!ops.some((op) => op.AnswerDownload));
  await sent(() => shown.set(() => Text('after')));
});

test('downloads that never start reach onDownloadsMissed', async () => {
  const heard = [];
  const created = await sent(() => shown.set(() => ui.WebView({
    url: 'https://example.org/', onDownloadsMissed: (missed) => heard.push(missed),
  })));
  const [id] = made(created);
  assert.ok(created.some((op) => op.Listen?.id === id && op.Listen.events === 131072));
  const missed = { count: 49, url: 'https://example.org/a', origin: 'https://example.org', trusted: true };
  runtime.dispatch([{ Node: { id, seq: 0, subject: 0, kind: { DownloadsMissed: { reason: 'Dropped', ...missed } } } }]);
  assert.deepEqual(heard, [{ reason: 'dropped', ...missed }]);
  await sent(() => shown.set(() => Text('after')));
});

test('announce() sends one op for the window it concerns, and none that is not read', async () => {
  runtime.capabilities(JSON.stringify({ announcements: true }));
  const said = [];
  const announced = (await sent(() => {
    said.push(announce('Saved', { window: one }), announce('Offline', { window: one, priority: 'assertive' }), announce('', { window: one }));
    // Several windows and none that is busy: the app says it.
    said.push(announce('Done'));
  })).filter((op) => op.Announce).map((op) => op.Announce);
  assert.deepEqual(said, [true, true, false, true]);
  assert.deepEqual(announced, [
    { window: 1, message: 'Saved', priority: 'Polite' },
    { window: 1, message: 'Offline', priority: 'Assertive' },
    { window: null, message: 'Done', priority: 'Polite' },
  ]);
  assert.throws(() => announce(), /message must be a string/);
  assert.throws(() => announce('x', { priority: 'loud' }), /invalid priority "loud"/);
  runtime.capabilities(JSON.stringify({ announcements: false }));
  // The core is told all the same: it says in debug builds what is missing.
  const unable = await sent(() => assert.equal(announce('Saved', { window: one }), false));
  assert.equal(unable.filter((op) => op.Announce).length, 1);
});

test('announce() says and sends nothing before the app runs', () => {
  assert.deepEqual(early, [false, false, false]);
  assert.equal(earlyOps, 0);
  assert.deepEqual(opening.filter((op) => op.Announce), []);
});

test('announce() sends nothing for a window that what was queued closes', async () => {
  runtime.capabilities(JSON.stringify({ announcements: true }));
  const win = [...internals.windows.values()].at(-1);
  const all = await sent(() => {
    internals.beforeFlush(win, () => internals.closeWindow(win));
    assert.equal(announce('Too late', { window: win.handle }), false);
  });
  assert.deepEqual(all.filter((op) => op.CloseWindow || op.Announce), [{ CloseWindow: { window: win.id } }]);
});

for (const end of ['stop', 'close']) {
  test(`announce() says and sends nothing once the app has ended (${end})`, () => {
    const app = fileURLToPath(new URL('./fixtures/announce-end.mjs', import.meta.url));
    const { stdout, stderr } = spawnSync(process.execPath, [app, end], { encoding: 'utf8' });
    assert.equal(stderr, '');
    assert.deepEqual(JSON.parse(stdout), { said: [true, false, false, false, false], announced: ['While it runs'] });
  });
}

test('nothing else was reported', () => assert.deepEqual(reported, []));

await run();
