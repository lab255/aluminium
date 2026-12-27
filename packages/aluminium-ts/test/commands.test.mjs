// What handles are asked for while lists and scopes are built: it reaches the
// component that is mounted then, in order, and goes with a builder that
// throws. The core's own are in crates/aluminium-core/tests/held_commands.rs.
// Run like reactive.test.mjs.

import assert from 'node:assert/strict';
import { test, run } from './harness.mjs';

let runtime;
let ops = [];
/** The same ops, by batch. */
let batches = [];
const reported = [];
globalThis[Symbol.for('aluminium.host')] = {
  attach: (to) => (runtime = to),
  send: (batch) => {
    const all = JSON.parse(batch);
    batches.push(all);
    ops.push(...all);
  },
  report: (context, error) => reported.push(`${context}: ${error.message}`),
  teardown() {},
  platform: 'macos',
};
const { run: show, signal, batch, ui, Column, Dyn, List, RowStore, Text, onCleanup, effect, showDialog, showToast, registerFont, useWindow } = await import('../index.js');
const { __internals: internals, __coverage: coverage } = await import('../index.js');
const { register } = await import('../shell.js');

/** What is shown, made again for each test. */
const shown = signal(() => Text(''));
let one;
show({ title: 'one' }, () => {
  one = useWindow();
  return Dyn(() => shown.get()());
});
const beside = signal(() => Text(''));
show({ title: 'two' }, () => Dyn(() => beside.get()()));
runtime.loaded();
runtime.start();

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
      runtime.dispatch([{ Command: { id: 'remove', callback: Number(callback), window: 1, row_menu: { node: list, subject: 0, keys: ['ada', 'bea'] } } }]);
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
      runtime.dispatch([{ Command: { id: 'remove', callback: Number(callback), window: 1, row_menu: { node, subject, keys: ['ada'] } } }]);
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
    return { Command: { id: 'remove', callback: Number(callback), window: 1, row_menu } };
  };
  /** What the props of the list are set to in `list`, in order. */
  const props = (list) => list.flatMap(({ SetCompositeProp: p }) => (p?.id === node && ['items', 'rows', 'subject'].includes(p.name) ? [p.name] : []));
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
    assert.equal(said, `a command from the core was lost (a bug in the host): the command 'remove' has the row_menu ${JSON.stringify(row_menu)}`);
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
  assert.equal(now.at(-1).SetCompositeProp?.name, 'subject');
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
    assert.deepEqual(props(now), ['rows', 'rows', 'rows', 'subject']);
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
  assert.deepEqual(props(now), ['items', 'subject']);
  assert.deepEqual(JSON.stringify(now).match(/(?<="title",{"Text":")\w+/g), ['new', 'ada', 'bea', 'last']);
});

const refused = { Rejected: { error: { UnknownNode: 987654321 } } };

test('after a refusal the core has all rows before a menu can open for them', async () => {
  // Nothing is sent for the refusal, all rows with the next thing that is.
  const { stores, at, menu, props, chosen, node, ran } = await listOfTwo();
  await sent(() => menu.set(false));
  await sent(() => at.set(1));
  assert.deepEqual(props(await sent(() => runtime.dispatch([refused]))), []);
  const now = await sent(() => menu.set(true));
  assert.deepEqual(props(now), ['items', 'subject']);
  const { value } = now.findLast((op) => op.SetCompositeProp?.name === 'subject').SetCompositeProp;
  runtime.dispatch([chosen(now, { node, subject: value.Int, keys: ['ada'] })]);
  assert.deepEqual(ran, ['1/ada']);
  // And from then on what changed.
  assert.deepEqual(props(await sent(() => stores[1].push(named('cyd')))), ['rows']);
  assert.equal(reported.splice(0).length, 1);
});

test('after a refusal an edit in the same store sends all rows once', async () => {
  const { stores, props } = await listOfTwo();
  runtime.dispatch([refused]);
  assert.deepEqual(props(await sent(() => stores[0].push(named('cyd')))), ['items', 'subject']);
  assert.deepEqual(props(await sent(() => stores[0].push(named('dan')))), ['rows']);
  assert.equal(reported.splice(0).length, 1);
});

test('after a refusal nothing is sent for a list that is gone again', async () => {
  const { at, node } = await listOfTwo();
  runtime.dispatch([refused]);
  const now = await sent(() => {
    batch(() => at.set(1));
    shown.set(() => Text(''));
  });
  // It goes with what it is in, so any op for it would be refused.
  assert.ok(now.some((op) => op.RemoveNode));
  const after = now.filter((op) => op.SetCompositeProp?.id === node);
  assert.deepEqual(after, []);
  assert.equal(reported.splice(0).length, 1);
});

test('of two switches on their way at a refusal neither is known to have arrived', async () => {
  const { at, node, first, chosen, ran } = await listOfTwo();
  const choose = (subject) => runtime.dispatch([chosen(first, { node, subject, keys: ['ada'] })]);
  at.set(1);
  await sent(() => at.set(0));
  runtime.dispatch([refused]);
  choose(1);
  choose(2);
  assert.deepEqual(ran, []);
  // Not where the core named the last one since.
  await sent(() => at.set(1));
  choose(4);
  runtime.dispatch([refused]);
  choose(4);
  assert.deepEqual(ran, ['1/ada', '1/ada']);
  assert.equal(reported.splice(0).length, 2);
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

test('edits on their way before the switch at a refusal make its number no proof', async () => {
  const { stores, at, node, first, chosen, ran } = await listOfTwo();
  const choose = (subject) => runtime.dispatch([chosen(first, { node, subject, keys: ['ada'] })]);
  await sent(() => stores[0].push(named('cyd')));
  await sent(() => at.set(1));
  runtime.dispatch([refused]);
  choose(1);
  assert.deepEqual(ran, []);
  // The core named that number before the refusal: all before it arrived.
  await sent(() => stores[1].push(named('cyd')));
  await sent(() => stores[1].push(named('dan')));
  const last = 3;
  await sent(() => at.set(0));
  choose(last + 1);
  assert.deepEqual(ran.splice(0), ['0/ada']);
  runtime.dispatch([refused]);
  choose(last + 1);
  assert.deepEqual(ran, ['0/ada']);
  assert.equal(reported.splice(0).length, 2);
});

test('nothing else was reported', () => assert.deepEqual(reported, []));

await run();
