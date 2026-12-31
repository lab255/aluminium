// Dev mode reloads a React app: what a component keeps stays (refresh.js).
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { assert, click, HOST, test, texts, type, widgets } from './kit.mjs';

// As `alu-bun dev` runs an app: Bun has to be told before it starts.
if (HOST === 'bun' && process.env.BUN_JSC_useTailCalls === undefined) {
  const env = { ...process.env, BUN_JSC_useTailCalls: '0' };
  process.exit(spawnSync(process.execPath, process.argv.slice(1), { stdio: 'inherit', env }).status ?? 1);
}

const { devMode } = await import(`../../aluminium-${HOST}/dev.js`);
const { open } = await import(`../../aluminium-${HOST}/index.js`);
const packageDir = fileURLToPath(new URL('../', import.meta.url));

/** An app with these `files` in dev mode; `app.tsx` is its entry. */
async function inDevMode(files, use, { without = [], entry = 'app.tsx', options = {} } = {}) {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'react refresh ')));
  const now = { ...files };
  const write = (name, text) => {
    mkdirSync(dirname(join(dir, name)), { recursive: true });
    writeFileSync(join(dir, name), text);
  };
  for (const [name, text] of Object.entries(files)) write(name, text);
  // What the app says in its worker, and what is said to it.
  const said = `refresh ${dir}`;
  write('node_modules/said/index.js', `for (const name of ['log', 'warn', 'error']) {
  console[name] = (...what) => {
    const channel = new BroadcastChannel(${JSON.stringify(said)});
    channel.postMessage(what.map((x) => x?.message ?? String(x)).join(' '));
    channel.close();
  };
}
`);
  write('node_modules/said/package.json', '{ "type": "module", "main": "index.js" }');
  write(entry, `import 'said';${now[entry]}`);
  const channel = new BroadcastChannel(said);
  channel.onmessage = ({ data }) => log.push(data);
  mkdirSync(join(dir, 'node_modules/@able.online'), { recursive: true });
  const link = (name, to) => without.includes(name) || symlinkSync(to, join(dir, 'node_modules', name), 'junction');
  for (const name of ['react', 'oxc-transform', 'zustand']) link(name, join(packageDir, 'node_modules', name));
  link('@able.online/aluminium-react', packageDir);
  link('@able.online/aluminium', join(packageDir, '../aluminium-ts'));
  const log = [];
  const dev = devMode(options);
  const client = dev.client();
  let session;
  let saves = 0;
  try {
    session = await open(join(dir, entry), { dev });
    assert.deepEqual((await client.status()).errors, []);
    await use({
      session,
      log,
      /** Save `files`: the result, which was `applied` unless `outcome` says another. */
      async save(files, { outcome = 'applied', strict = false } = {}) {
        Object.assign(now, files);
        const { digest } = await client.status();
        if (files[entry]) files = { ...files, [entry]: `import 'said';${files[entry]}` };
        const result = await client.apply({ id: `save ${++saves}`, base: digest, files, strict });
        assert.equal(result.outcome, outcome, JSON.stringify([result.errors, result.runtimeErrors]));
        await session.settle();
        return result;
      },
      /** Save `file` with `to` in the place of `from`. */
      edit(file, from, to, options) {
        assert.equal(now[file].split(from).length, 2, `${from} is once in ${file}`);
        return this.save({ [file]: now[file].replace(from, to) }, options);
      },
      do(command) {
        session.command(command);
        return session.settle();
      },
      texts: () => texts(session),
      async until(what) {
        for (const end = Date.now() + 5000; !this.texts().includes(what); await new Promise((r) => setTimeout(r, 5))) {
          assert.ok(Date.now() < end, `${what} in ${this.texts().join()}`);
          await session.settle();
        }
      },
      ids: () => widgets(session).map((w) => w.id),
    });
  } finally {
    await session?.close();
    client.close();
    dev.close();
    channel.close();
    rmSync(dir, { recursive: true, force: true });
  }
}

const COUNTER = `import { useState } from 'react';
import { Button, run, Text, TextInput, VStack } from '@able.online/aluminium-react';

export function Counter({ start }: { start: number }) {
  const [count, setCount] = useState(start);
  return (
    <VStack>
      <Text>Count: {count}</Text>
      <Button label="More" onInvoke={() => setCount(count + 1)} />
      <TextInput a11yLabel="Name" />
    </VStack>
  );
}
run({ title: 'Counter' }, <Counter start={5} />);
`;

test('a save keeps the state, what was typed and the controls', () =>
  inDevMode({ 'app.tsx': COUNTER }, async (app) => {
    await app.do(click('More'));
    await app.do(type('Name', 'Ada'));
    const before = app.ids();
    const result = await app.edit('app.tsx', 'Count: ', 'Sum: ');
    assert.deepEqual([result.runtimeErrors, result.warnings, result.lost.remounted], [[], [], []]);
    assert.ok(app.texts().includes('Sum: 6'), app.texts().join());
    assert.ok(app.texts().includes('Ada'), app.texts().join());
    assert.deepEqual(app.ids(), before);
    // The new code runs.
    await app.edit('app.tsx', 'count + 1', 'count + 10');
    await app.do(click('More'));
    assert.ok(app.texts().includes('Sum: 16'), app.texts().join());
    assert.deepEqual(app.log, []);
  }));

const TWO = `import { useState } from 'react';
import { Button, run, Text, VStack } from '@able.online/aluminium-react';

function Left() {
  const [n, setN] = useState(0);
  return <Button label={\`left \${n}\`} onInvoke={() => setN(n + 1)} />;
}
function Right() {
  const [n, setN] = useState(0);
  return <Button label={\`right \${n}\`} onInvoke={() => setN(n + 1)} />;
}
run({ title: 'Two' }, <VStack><Left /><Right /></VStack>);
`;

test('a component whose hooks changed begins anew, and the result names it: the others go on', () =>
  inDevMode({ 'app.tsx': TWO }, async (app) => {
    await app.do(click('left 0'));
    await app.do(click('right 0'));
    const result = await app.edit('app.tsx', "function Left() {\n", 'function Left() {\n  useState("another");\n');
    assert.deepEqual(result.lost.remounted, ['<Left>']);
    assert.deepEqual(app.texts().filter((t) => /left|right/.test(t)).sort(), ['left 0', 'right 1']);
  }));

test('a version that failed counts for nothing: the next one has the state of what runs', () =>
  inDevMode({ 'app.tsx': TWO }, async (app) => {
    await app.do(click('left 0'));
    // Other hooks, and it throws.
    await app.save({ 'app.tsx': TWO.replace("function Left() {\n", "function Left() {\n  useState('another');\n  throw new Error('no');\n") }, { outcome: 'failed' });
    const result = await app.save({ 'app.tsx': TWO.replaceAll('left $', 'LEFT $') });
    assert.deepEqual(result.lost.remounted, []);
    assert.ok(app.texts().includes('LEFT 1'), app.texts().join());
  }));

test('a version that throws as it renders is refused with its place, and nothing of it ran', () =>
  inDevMode({ 'app.tsx': COUNTER }, async (app) => {
    await app.do(click('More'));
    const before = [app.ids(), app.texts()];
    const bad = COUNTER.replace("  return (\n    <VStack>", "  useEffect(() => console.log('an effect ran'));\n  if (count === 5) throw new Error('nothing to show');\n  return (\n    <VStack>").replace('{ useState }', '{ useEffect, useState }');
    const result = await app.save({ 'app.tsx': bad }, { outcome: 'failed' });
    assert.deepEqual(result.errors.map((e) => [e.kind, e.message, e.at.path, e.at.line, e.at.column]), [['root', 'nothing to show', 'app.tsx', 7, HOST === 'bun' ? 30 : 26]]);
    assert.deepEqual([app.ids(), app.texts()], before);
    // What the binding does not take is found as well.
    const props = await app.save({ 'app.tsx': COUNTER.replace('label="More"', 'lable="More"') }, { outcome: 'failed' });
    assert.match(props.errors[0].message, /has no prop 'lable'/);
    await app.do(click('More'));
    assert.ok(app.texts().includes('Count: 7'), app.texts().join());
    assert.deepEqual(app.log.filter((l) => l.includes('effect')), []);
  }));

test('what throws only with the state there is: the error is told, and the next good save shows the window again', () =>
  inDevMode({ 'app.tsx': COUNTER }, async (app) => {
    await app.do(click('More'));
    const bad = COUNTER.replace('  return (\n    <VStack>', "  if (count === 6) throw new Error('six');\n  return (\n    <VStack>");
    const result = await app.save({ 'app.tsx': bad });
    assert.deepEqual(result.runtimeErrors.map((e) => [e.message.split('\n')[0], e.at.line]), [['six', 6]]);
    assert.deepEqual(app.texts(), []);
    const good = await app.save({ 'app.tsx': COUNTER });
    assert.deepEqual(good.runtimeErrors, []);
    assert.ok(app.texts().includes('Count: 5'), app.texts().join());
    await app.do(click('More'));
    assert.ok(app.texts().includes('Count: 6'), app.texts().join());
  }));

test('with `strict` that goes back by itself to the version before, and its first state', () =>
  inDevMode({ 'app.tsx': COUNTER }, async (app) => {
    await app.do(click('More'));
    const bad = COUNTER.replace('  return (\n    <VStack>', "  if (count === 6) throw new Error('six');\n  return (\n    <VStack>");
    const result = await app.save({ 'app.tsx': bad }, { outcome: 'failed', strict: true });
    assert.deepEqual([result.reason, result.errors.map((e) => e.message.split('\n')[0])], ['revertedAfterErrors', ['six']]);
    assert.ok(app.texts().includes('Count: 5'), app.texts().join());
    await app.do(click('More'));
    assert.ok(app.texts().includes('Count: 6'), app.texts().join());
  }));

const STORES = `import { create } from 'zustand';
import { keep } from '@able.online/aluminium';
import { Button, run, Text, VStack } from '@able.online/aluminium-react';

const make = () => create<{ n: number; more: () => void }>((set) => ({ n: 0, more: () => set(({ n }) => ({ n: n + 1 })) }));
const useKept = keep('kept', make);
const useNew = make();
function App() {
  const [kept, other] = [useKept(), useNew()];
  return (
    <VStack>
      <Text>{\`kept \${kept.n}, new \${other.n}\`}</Text>
      <Button label="More" onInvoke={() => { kept.more(); other.more(); }} />
    </VStack>
  );
}
run({ title: 'Stores' }, <App />);
`;

test('a store of npm is made again by each version, and stays in `keep`', () =>
  inDevMode({ 'app.tsx': STORES }, async (app) => {
    await app.do(click('More'));
    for (const label of ['Add', 'Plus']) {
      const result = await app.save({ 'app.tsx': STORES.replace('"More"', `"${label}"`) });
      assert.deepEqual([result.runtimeErrors, result.lost.remounted], [[], []]);
      assert.ok(app.texts().includes(label === 'Add' ? 'kept 1, new 0' : 'kept 2, new 0'), app.texts().join());
      await app.do(click(label));
      assert.ok(app.texts().includes(label === 'Add' ? 'kept 2, new 1' : 'kept 3, new 1'), app.texts().join());
    }
  }));

const EFFECTS = `import { useEffect, useState } from 'react';
import { Button, run, showToast, Text, useWindow, VStack } from '@able.online/aluminium-react';

function App() {
  const [n, setN] = useState(0);
  const win = useWindow();
  useEffect(() => {
    console.log('on 1');
    const timer = setInterval(() => setN((n) => n + 1), 5);
    return () => {
      console.log('off 1');
      win.setTitle('by the clean-up');
      clearInterval(timer);
    };
  }, []);
  return <Text>{n > 2 ? 'ticks' : 'waits'}</Text>;
}
run({ title: 'Effects' }, <App />);
`;

test('all effects run again: the old clean-up first, which may do what it could before', () =>
  inDevMode({ 'app.tsx': EFFECTS }, async (app) => {
    await app.until('ticks');
    await app.save({ 'app.tsx': EFFECTS.replaceAll(' 1\'', " 2'").replace("'ticks'", "'goes on'") });
    assert.deepEqual(app.log, ['on 1', 'off 1', 'on 2']);
    assert.match(app.session.command({ cmd: 'dump' }).windows[0].title, /^by the clean-up/);
    await app.until('goes on');
  }));

const THEME = `import { createContext, useContext, useState } from 'react';
export const Name = createContext({ name: 'nobody' });
export function useName() {
  const { name } = useContext(Name);
  const [loud] = useState(true);
  return loud ? name.toUpperCase() : name;
}
`;
const SHOWS = `import { useState } from 'react';
import { Button, run, Text, VStack } from '@able.online/aluminium-react';
import { Name, useName } from './name.ts';

const Child = () => {
  const [n, setN] = useState(0);
  const name = useName();
  return <Button label={\`\${name} \${n}\`} onInvoke={() => setN(n + 1)} />;
};
const Default = () => <Text>{useName()}</Text>;
const value = { name: 'ada' };
run({ title: 'Context' }, <VStack><Name value={value}><Child /></Name><Default /></VStack>);
`;

test('what is below a context keeps its state, and hooks in a .ts file count', () =>
  inDevMode({ 'app.tsx': SHOWS, 'name.ts': THEME }, async (app) => {
    await app.do(click('ADA 0'));
    const ids = app.ids();
    let result = await app.edit('app.tsx', '{useName()}', 'is {useName()}');
    assert.deepEqual([result.lost.remounted, app.ids()], [[], ids]);
    assert.ok(app.texts().includes('ADA 1') && app.texts().includes('is NOBODY'), app.texts().join());
    // The default is another, by code further down the line that makes the context.
    await app.save({ 'name.ts': THEME.replace("createContext({ name: 'nobody' })", 'createContext(nobody)').replace('export const Name', "const nobody = { name: 'none' };\nexport const Name") });
    result = await app.save({ 'name.ts': THEME.replace("createContext({ name: 'nobody' })", 'createContext(nobody)').replace('export const Name', "const nobody = { name: 'no one' };\nexport const Name") });
    assert.ok(app.texts().includes('is NO ONE'), app.texts().join());
    // The hook in the .ts file has another hook in it.
    await app.do(click('ADA 0'));
    assert.ok(app.texts().includes('ADA 1'), app.texts().join());
    result = await app.save({ 'name.ts': THEME.replace("createContext({ name: 'nobody' })", 'createContext(nobody)').replace('export const Name', "const nobody = { name: 'no one' };\nexport const Name").replace('useState(true)', 'useState(false)') });
    assert.deepEqual(result.lost.remounted.sort(), ['<Child>', '<Default>']);
    assert.ok(app.texts().includes('ada 0'), app.texts().join());
  }));

const PARTS = `import { Component, memo, useRef, useState } from 'react';
import { Button, Dialog, flushSync, List, run, signal, Text, TextInput, useSignal, VStack } from '@able.online/aluminium-react';
import { level, up } from 'level';

const total = signal(0);
const Row = ({ item }) => {
  const [n, setN] = useState(0);
  return <Button label={\`row \${item.id}: \${n}\`} onInvoke={() => setN(n + 1)} />;
};
const Memo = memo(function Memo() {
  const [n, setN] = useState(0);
  return <Button label={\`memo \${n}\`} onInvoke={() => setN(n + 1)} />;
});
class Old extends Component {
  state = { n: 0 };
  render() {
    return <Button label={\`class \${this.state.n}\`} onInvoke={() => this.setState({ n: this.state.n + 1 })} />;
  }
}
const items = [{ id: 1 }, { id: 2 }];
function App() {
  const [open, setOpen] = useState(false);
  const [said, setSaid] = useState('');
  const [more, setMore] = useState(false);
  const field = useRef(null);
  const sum = useSignal(total);
  return (
    <VStack>
      <Text>{\`total \${sum}\`}</Text>
      <Button label="add" onInvoke={() => total.set(total.peek() + 1)} />
      <Memo />
      <Old />
      <Text text={level} />
      <Button label="up" onInvoke={up} />
      <Button label="more" onInvoke={() => flushSync(() => setMore(true))} />
      {more && <TextInput a11yLabel="Field" ref={field} />}
      <Button label="to field" onInvoke={() => field.current.focus()} />
      <Button label="open" onInvoke={() => setOpen(true)} />
      <Text>{said}</Text>
      {open && (
        <Dialog title="Ask" actions={[{ title: 'Done' }]} onClose={(a) => { setOpen(false); setSaid(\`closed by \${a}\`); }}>
          <Row item={{ id: 'in it' }} />
        </Dialog>
      )}
      <List items={items} rowKey={(i) => i.id} row={(i) => ({ title: \`title \${i.id}\` })} accessory={(item) => <Row item={item} />} height={200} />
    </VStack>
  );
}
run({ title: 'Parts', width: 500, height: 600 }, <App />);
`;

/** A package has the signal, so it is the same one in each version. */
const LEVEL = {
  'node_modules/level/package.json': '{ "type": "module", "main": "index.js" }',
  'node_modules/level/index.js': "import { signal } from '@able.online/aluminium';\nexport const level = signal('level 1');\nexport const up = () => level.set('level 2');\n",
};

test('rows, dialogs, refs, memo and signals go on; a class begins anew', () =>
  inDevMode({ 'app.tsx': PARTS, ...LEVEL }, async (app) => {
    for (const label of ['more', 'add', 'memo 0', 'class 0', 'row 2: 0', 'open']) await app.do(click(label));
    await app.do(click('row in it: 0'));
    const result = await app.save({ 'app.tsx': PARTS.replaceAll('`row $', '`ROW $').replace('`memo $', '`MEMO $').replace('`total $', '`TOTAL $').replace('closed by', 'CLOSED by') });
    assert.deepEqual([result.runtimeErrors, result.lost.remounted, result.lost.dialogs], [[], [], 0]);
    for (const text of ['TOTAL 1', 'MEMO 1', 'class 0', 'ROW 1: 0', 'ROW 2: 1', 'ROW in it: 1']) assert.ok(app.texts().includes(text), `${text} in ${app.texts().join()}`);
    // All of it works.
    await app.do(click('ROW in it: 1'));
    assert.ok(app.texts().includes('ROW in it: 2'), app.texts().join());
    await app.do(click('Done'));
    await app.until('CLOSED by 0');
    assert.ok(!app.texts().includes('ROW in it: 2'), app.texts().join());
    for (const label of ['add', 'ROW 2: 1', 'MEMO 1', 'up', 'to field']) await app.do(click(label));
    for (const text of ['TOTAL 2', 'MEMO 2', 'ROW 2: 2', 'level 2']) assert.ok(app.texts().includes(text), `${text} in ${app.texts().join()}`);
    assert.equal(app.session.command({ cmd: 'editing' }).label, 'Field');
    assert.deepEqual(app.log, []);
  }));

const WINDOWS = `import { useEffect, useState } from 'react';
import { Button, run } from '@able.online/aluminium-react';

function Count({ name }) {
  const [n, setN] = useState(0);
  useEffect(() => console.log('effect of ' + name), [name]);
  return <Button label={\`\${name} \${n}\`} onInvoke={() => setN(n + 1)} />;
}
run({ title: 'A', key: 'a' }, <Count name="a" />);
run({ title: 'B', key: 'b' }, <Count name="b" />);
`;

test('each of several windows goes on, and what it is given changes with its code', () =>
  inDevMode({ 'app.tsx': WINDOWS }, async (app) => {
    for (const label of ['a 0', 'b 0', 'b 1']) await app.do(click(label));
    app.log.length = 0;
    // The new code needs the new prop: it never gets the old ones.
    const text = WINDOWS.replaceAll('name=', 'names={[1]} name=').replace('({ name })', '({ name, names })').replace('{\\`\\${name} ', '{\\`').replace('label={`${name} ${n}`}', 'label={`${name.repeat(names.length)}: ${n}`}');
    assert.notEqual(text, WINDOWS);
    let result = await app.save({ 'app.tsx': text });
    assert.deepEqual(result.runtimeErrors, []);
    assert.deepEqual(app.texts().filter((t) => /^[ab]:/.test(t)).sort(), ['a: 1', 'b: 2']);
    assert.deepEqual(app.log, ['effect of a', 'effect of b']);
    // Other hooks, in both.
    result = await app.save({ 'app.tsx': text.replace("useState(0);", "useState(0);\n  useState('more');") });
    assert.deepEqual([result.runtimeErrors, result.lost.remounted], [[], ['<Count>']]);
    assert.deepEqual(app.texts().filter((t) => /^[ab]:/.test(t)).sort(), ['a: 0', 'b: 0']);
    // One goes, another comes.
    app.log.length = 0;
    await app.save({ 'app.tsx': text.replace("useState(0);", "useState(0);\n  useState('more');").replaceAll("'B'", "'C'").replaceAll("'b'", "'c'").replace('name="b"', 'name="c"') });
    assert.deepEqual(app.texts().filter((t) => /^[abc]:/.test(t)).sort(), ['a: 0', 'c: 0']);
    assert.deepEqual(app.log.sort(), ['effect of a', 'effect of c']);
  }));

test('where dev mode is to keep no state, React keeps none', () =>
  inDevMode({ 'app.tsx': COUNTER }, async (app) => {
    for (const [from, to] of [['Count: ', 'Sum: '], ['Sum: ', 'Total: ']]) {
      await app.do(click('More'));
      await app.edit('app.tsx', from, to);
      assert.ok(app.texts().includes(`${to}5`), app.texts().join());
    }
  }, { options: { state: 'reset' } }));

test('without the compiler dev mode says what is missing, and an app of signals needs none', async () => {
  await assert.rejects(
    inDevMode({ 'app.js': "import { run, Text } from '@able.online/aluminium-react';\n" }, () => {}, { entry: 'app.js', without: ['oxc-transform'] }),
    /app\.js:1:1: dev mode needs the package 'oxc-transform' for React: npm install --save-dev oxc-transform@~0\.165\.1/,
  );
  const signals = "import { run, Text } from '@able.online/aluminium';\nconst useThing = () => 'plain';\nrun({ title: 'S' }, () => Text(useThing()));\n";
  await inDevMode({ 'app.js': signals }, async (app) => {
    await app.edit('app.js', "'plain'", "'plainer'");
    assert.deepEqual(app.texts(), ['plainer']);
  }, { entry: 'app.js', without: ['oxc-transform'] });
});

const BOUNDARY = `import { Component, StrictMode, useState, useTransition } from 'react';
import { Button, run, Text, VStack } from '@able.online/aluminium-react';
import { Boundary } from 'boundary';

function Part() {
  return <Text>part</Text>;
}
function App() {
  const [n, setN] = useState(0);
  const [, start] = useTransition();
  return (
    <VStack>
      <Button label={\`count \${n}\`} onInvoke={() => start(async () => { await null; start(() => setN((n) => n + 1)); })} />
      <Boundary><Part /></Boundary>
    </VStack>
  );
}
run({ title: 'Boundary' }, <StrictMode><App /></StrictMode>);
`;
const PACKAGE = {
  'node_modules/boundary/package.json': '{ "type": "module", "main": "index.js" }',
  'node_modules/boundary/index.js': `import { Component, createElement } from 'react';
import { Text } from '@able.online/aluminium-react';
export class Boundary extends Component {
  state = { error: null };
  static getDerivedStateFromError(error) { return { error }; }
  render() { return this.state.error ? createElement(Text, null, 'caught') : this.props.children; }
}
`,
};

test('what a boundary catches is its to show, and it recovers with the next save; transitions go on', () =>
  inDevMode({ 'app.tsx': BOUNDARY, ...PACKAGE }, async (app) => {
    await app.do(click('count 0'));
    await app.until('count 1');
    await app.edit('app.tsx', '<Text>part</Text>;', "null.x;");
    assert.ok(app.texts().includes('caught') && app.texts().includes('count 1'), app.texts().join());
    await app.save({ 'app.tsx': BOUNDARY.replace('>part<', '>whole<') });
    assert.ok(app.texts().includes('whole') && app.texts().includes('count 1'), app.texts().join());
    await app.do(click('count 1'));
    await app.until('count 2');
  }));

const BUSY = `import { readFile } from 'node:fs/promises';
import { useEffect, useState, useTransition } from 'react';
import { Button, flushSync, run, VStack } from '@able.online/aluminium-react';
// It is replaced as something is read, which is between a timer and what React does next.
for (let i = 0; i < 5; i++) await readFile(${JSON.stringify(fileURLToPath(import.meta.url))});

function App() {
  const [n, setN] = useState(0);
  const [, tick] = useState(0);
  const [, start] = useTransition();
  useEffect(() => {});
  useEffect(() => {
    const timer = setInterval(() => flushSync(() => tick((t) => t + 1)), 1);
    return () => clearInterval(timer);
  }, []);
  return <Button label={\`busy \${n}\`} onInvoke={() => start(() => setN(n + 1))} />;
}
run({ title: 'Busy' }, <App />);
`;

test('a save while React waits for its turn: it goes on', () =>
  inDevMode({ 'app.tsx': BUSY }, async (app) => {
    let text = BUSY;
    for (let n = 0; n < 12; n++) {
      await app.save({ 'app.tsx': (text += '\n') });
      await app.do(click(`busy ${n}`));
      await app.until(`busy ${n + 1}`);
    }
  }));

test('an app without JSX is reloaded as well, and one that shows signals becomes one of React and back', () =>
  inDevMode({
    'app.js': `import { createElement as h, useState } from 'react';
import { Button, run } from '@able.online/aluminium-react';
function App() {
  const [n, setN] = useState(0);
  return h(Button, { label: \`n \${n}\`, onInvoke: () => setN(n + 1) });
}
run({ title: 'JS' }, h(App));
`,
  }, async (app) => {
    await app.do(click('n 0'));
    await app.edit('app.js', '`n $', '`N $');
    assert.deepEqual(app.texts().filter((t) => /^n/i.test(t)), ['N 1']);
    const signals = "import { run, Text } from '@able.online/aluminium';\nrun({ title: 'JS' }, () => Text('of signals'));\n";
    const react = "import { createElement as h } from 'react';\nimport { run, Text } from '@able.online/aluminium-react';\nrun({ title: 'JS' }, h(Text, null, 'of React'));\n";
    await app.save({ 'app.js': signals });
    assert.deepEqual(app.texts(), ['of signals']);
    await app.save({ 'app.js': react });
    assert.deepEqual(app.texts(), ['of React']);
    await app.edit('app.js', 'of React', 'of React, again');
    assert.deepEqual(app.texts(), ['of React, again']);
    assert.deepEqual(app.log, []);
  }, { entry: 'app.js' }));

test('a mistake in a file that was compiled has the place that it has on disk', () =>
  inDevMode({ 'app.tsx': SHOWS, 'name.ts': THEME }, async (app) => {
    const at = async (files) => {
      const { errors } = await app.save(files, { outcome: 'failed' });
      return [errors[0].kind, errors[0].at.path, errors[0].at.line];
    };
    assert.deepEqual(await at({ 'name.ts': THEME.replace('return loud', 'return return loud') }), ['syntax', 'name.ts', 6]);
    assert.deepEqual(await at({ 'name.ts': `${THEME}\n\ninterface Wide {\n  a: string;\n}\nnull.x;\n` }), ['load', 'name.ts', 13]);
    assert.deepEqual(await at({ 'name.ts': THEME.replace('return loud', 'null.x;\n  return loud') }), ['root', 'name.ts', 6]);
    await app.save({ 'name.ts': THEME });
  }));
