// Dev mode reloads a React app: what a component keeps stays (refresh.js).
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { assert, bundled, click, devMode, HOST, labelled, openFile as open, test, texts, type, widgets } from './kit.mjs';

// As `alu-bun dev` runs an app: Bun has to be told before it starts.
if (HOST === 'bun' && process.env.BUN_JSC_useTailCalls === undefined) {
  const env = { ...process.env, BUN_JSC_useTailCalls: '0' };
  process.exit(spawnSync(process.execPath, process.argv.slice(1), { stdio: 'inherit', env }).status ?? 1);
}

const packageDir = fileURLToPath(new URL('../', import.meta.url));

const onQuickJs = HOST === 'quickjs';
/**
 * `alu` finds no packages. There an app has them in files of its own, one for each, and
 * `--pin` loads those once, as the others load a package.
 */
const PINNED = 'packages';
const forHost = (text) => (onQuickJs ? text?.replace(/\b(import|from) '(said|zustand|level|due|boundary)'/g, `$1 './${PINNED}/$2.js'`) : text);
const placeForHost = (path) => (onQuickJs ? path.replace(/^node_modules\/(\w+)\/index\.js$/, `${PINNED}/$1.js`) : path);

/** An app with these `files` in dev mode; `app.tsx` is its entry. */
async function inDevMode(files, use, { without = [], entry = 'app.tsx', options = {} } = {}) {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'react refresh ')));
  const now = { ...files };
  const write = (name, text) => {
    const path = join(dir, placeForHost(name));
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, forHost(text));
  };
  for (const [name, text] of Object.entries(files)) write(name, text);
  // What the app says in its worker, and what is said to it.
  const said = `refresh ${dir}`;
  const saying = (say) => `const print = console.log;
for (const name of ['log', 'warn', 'error']) {
  console[name] = (...what) => {
    const text = what.map((x) => x?.message ?? String(x)).join(' ');
    ${say}
  };
}
`;
  const SAID = '\x01';
  write('node_modules/said/index.js', saying(onQuickJs
    ? `print(${JSON.stringify(SAID)} + JSON.stringify(text));`
    : `const channel = new BroadcastChannel(${JSON.stringify(said)});
    channel.postMessage(text);
    channel.close();`));
  write('node_modules/said/package.json', '{ "type": "module", "main": "index.js" }');
  if (onQuickJs) {
    options = { pinned: [`${PINNED}/**`], ...options };
    write('node_modules/zustand/index.js', await bundled('zustand'));
  }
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
    session.onLine?.((line) => line.startsWith(SAID) && log.push(JSON.parse(line.slice(SAID.length))));
    assert.deepEqual((await client.status()).errors, []);
    await use({
      session,
      log,
      /** Save `files`: the result, which was `applied` unless `outcome` says another. */
      async save(files, { outcome = 'applied', strict = false } = {}) {
        Object.assign(now, files);
        const { digest } = await client.status();
        if (files[entry]) files = { ...files, [entry]: `import 'said';${files[entry]}` };
        if (onQuickJs) files = Object.fromEntries(Object.entries(files).map(([path, text]) => [path, forHost(text)]));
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
      /** Wait until the app has said `n` things: they come over a channel. A little longer, for one too many. */
      async said(n) {
        for (const end = Date.now() + 5000; log.length < n; await new Promise((r) => setTimeout(r, 5))) assert.ok(Date.now() < end, `${n} of ${log.join()}`);
        await new Promise((r) => setTimeout(r, 20));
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
    assert.deepEqual(result.errors.map((e) => [e.kind, e.message, e.at.path, e.at.line, e.at.column]), [['root', 'nothing to show', 'app.tsx', 7, HOST === 'node' ? 26 : 30]]);
    assert.deepEqual([app.ids(), app.texts()], before);
    // What the binding does not take is found as well.
    const props = await app.save({ 'app.tsx': COUNTER.replace('label="More"', 'lable="More"') }, { outcome: 'failed' });
    assert.equal(props.errors[0].message, "<Button> has no prop 'lable': did you mean 'label'?");
    // Where the element is written: the place of a refused prop is not in the stack of its error.
    const { path, line } = props.errors[0].at;
    assert.deepEqual([path, line], ['app.tsx', 9]);
    await app.do(click('More'));
    assert.ok(app.texts().includes('Count: 7'), app.texts().join());
    assert.deepEqual(app.log.filter((l) => l.includes('effect')), []);
  }));

test('a file is imported by its whole name in dev mode too: what it takes, `run` takes', () =>
  inDevMode({ 'app.tsx': COUNTER, 'Row.tsx': 'export const row = 1;\n' }, async (app) => {
    const written = (name) => COUNTER.replace('\n\n', `\nimport { row } from '${name}';\n\n`).replace('Count:', 'Row {row}:');
    // What each host finds by itself, without dev mode too.
    const finds = { node: [], quickjs: ['./Row'], bun: ['./Row', './Row.js'] }[HOST];
    for (const name of ['./Row', './Row.js']) {
      if (finds.includes(name)) {
        await app.save({ 'app.tsx': written(name) });
        assert.ok(app.texts().includes('Row 1: 5'), app.texts().join());
        await app.save({ 'app.tsx': COUNTER });
        continue;
      }
      const { errors } = await app.save({ 'app.tsx': written(name) }, { outcome: 'failed' });
      assert.deepEqual([errors[0].kind, errors[0].message, errors[0].at.line], ['resolve', `cannot find '${name}', but './Row.tsx' is there: import it by that name`, 3]);
      assert.ok(app.texts().includes('Count: 5'), app.texts().join());
    }
    await app.save({ 'app.tsx': written('./Row.tsx') });
    assert.ok(app.texts().includes('Row 1: 5'), app.texts().join());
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
    await app.said(3);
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

const BOXES = `import { useState } from 'react';
import { Box, run, Scroll, Spacer, Text, VStack } from '@able.online/aluminium-react';

function Tile() {
  const [n, setN] = useState(0);
  return (
    <Box a11yLabel="Tile" background="#ff0000" padding={4} onInvoke={() => setN(n + 1)}>
      <Text>{\`tile \${n}\`}</Text>
      <Spacer size={8} />
    </Box>
  );
}
run({ title: 'Boxes' }, <VStack><Scroll><Tile /></Scroll></VStack>);
`;

test('a box goes on with what is in it, and is drawn and pressed as the new code says', () =>
  inDevMode({ 'app.tsx': BOXES }, async (app) => {
    const tile = () => labelled(app.session, 'Tile');
    await app.do({ cmd: 'clickId', id: tile().id });
    const before = app.ids();
    let result = await app.save({ 'app.tsx': BOXES.replace('#ff0000', '#0000ff').replace('n + 1', 'n + 10').replace('`tile', '`TILE').replace('size={8}', 'size={30}') });
    assert.deepEqual([result.runtimeErrors, result.lost.remounted, app.ids()], [[], [], before]);
    assert.ok(app.texts().includes('TILE 1'), app.texts().join());
    assert.deepEqual(tile().background, [0, 0, 255, 255]);
    await app.do({ cmd: 'clickId', id: tile().id });
    assert.ok(app.texts().includes('TILE 11'), app.texts().join());
    // What the new code no longer says is taken back.
    const height = tile().frame[3];
    result = await app.save({ 'app.tsx': BOXES.replace(' background="#ff0000" padding={4}', '').replace('`tile', '`TILE') });
    assert.deepEqual([result.runtimeErrors, app.ids()], [[], before]);
    assert.deepEqual([tile().background, tile().frame[3]], [[0, 0, 0, 0], height - 8 - 22]);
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
    /** What the effects said since the last time. */
    const effects = async (...names) => {
      await app.said(names.length);
      assert.deepEqual(app.log.splice(0).sort(), names.map((name) => `effect of ${name}`));
    };
    await effects('a', 'b');
    for (const label of ['a 0', 'b 0', 'b 1']) await app.do(click(label));
    // The new code needs the new prop: it never gets the old ones.
    const text = WINDOWS.replaceAll('name=', 'names={[1]} name=').replace('({ name })', '({ name, names })').replace('{\\`\\${name} ', '{\\`').replace('label={`${name} ${n}`}', 'label={`${name.repeat(names.length)}: ${n}`}');
    assert.notEqual(text, WINDOWS);
    let result = await app.save({ 'app.tsx': text });
    assert.deepEqual(result.runtimeErrors, []);
    assert.deepEqual(app.texts().filter((t) => /^[ab]:/.test(t)).sort(), ['a: 1', 'b: 2']);
    await effects('a', 'b');
    // Other hooks, in both.
    result = await app.save({ 'app.tsx': text.replace("useState(0);", "useState(0);\n  useState('more');") });
    assert.deepEqual([result.runtimeErrors, result.lost.remounted], [[], ['<Count>']]);
    assert.deepEqual(app.texts().filter((t) => /^[ab]:/.test(t)).sort(), ['a: 0', 'b: 0']);
    await effects('a', 'b');
    // One goes, another comes.
    await app.save({ 'app.tsx': text.replace("useState(0);", "useState(0);\n  useState('more');").replaceAll("'B'", "'C'").replaceAll("'b'", "'c'").replace('name="b"', 'name="c"') });
    assert.deepEqual(app.texts().filter((t) => /^[abc]:/.test(t)).sort(), ['a: 0', 'c: 0']);
    await effects('a', 'c');
  }));

/** An app's own `sleep`, and what a component starts once and keeps in its module, or in `keep`. */
const NOTES = `import { Suspense, use, useState } from 'react';
import { keep } from '@able.online/aluminium';
import { Button, run, Text, VStack } from '@able.online/aluminium-react';

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));
const cache = new Map<string, Promise<string>>();
const load = (key: string) => cache.get(key) ?? cache.set(key, sleep(10).then(() => \`\${key} is there\`)).get(key)!;
let ticks = 0;
let once = false;
function begin() {
  if (once) return;
  once = true;
  const timer = setInterval(() => {
    if (++ticks < 3) return;
    clearInterval(timer);
    console.log('three ticks');
  }, 2);
}
const Note = ({ name }: { name: string }) => <Text>{use(load(name))}</Text>;
function App() {
  begin();
  const [n, setN] = useState(0);
  return (
    <VStack>
      <Button label={\`n \${n}\`} onInvoke={() => setN(n + 1)} />
      <Suspense fallback={<Text>loading</Text>}><Note name="one" /></Suspense>
    </VStack>
  );
}
run({ title: 'Notes' }, <App />);
`;

test('a timer that a component starts as it renders is held until the version is shown, and stops with one that fails', () =>
  inDevMode({ 'app.tsx': NOTES }, async (app) => {
    await app.until('one is there');
    await app.do(click('n 0'));
    app.log.length = 0;
    await app.edit('app.tsx', 'three ticks', '3 ticks');
    await app.until('one is there');
    for (const end = Date.now() + 5000; !app.log.includes('3 ticks'); await new Promise((r) => setTimeout(r, 5))) assert.ok(Date.now() < end, app.log.join());
    assert.ok(app.texts().includes('n 1'), app.texts().join());
    await app.edit('app.tsx', "  const [n, setN]", "  if (once) throw new Error('no');\n  const [n, setN]", { outcome: 'failed' });
    app.log.length = 0;
    await new Promise((r) => setTimeout(r, 60));
    assert.deepEqual(app.log, []);
  }));

test('what is in `keep` and waits for `node:timers/promises` is settled, whatever becomes of the version that asked', () => {
  const kept = NOTES.replace("import { keep }", "import { setTimeout as sleep } from 'node:timers/promises';\nimport { keep }")
    .replace(/^const sleep.*\n/m, '')
    .replace('= new Map<string, Promise<string>>()', "= keep('cache', () => new Map<string, Promise<string>>())");
  return inDevMode({ 'app.tsx': kept }, async (app) => {
    await app.until('one is there');
    const two = kept.replace('name="one"', 'name="two"');
    await app.save({ 'app.tsx': two.replace('    </VStack>', '      {null!.nothing}\n    </VStack>') }, { outcome: 'failed' });
    await app.save({ 'app.tsx': two });
    await app.until('two is there');
  });
}, { except: { quickjs: '`alu` has none of the modules of Node' } });

const ROWS = `import { useState } from 'react';
import { Button, List, run, Table, Text, VStack } from '@able.online/aluminium-react';

interface Item { id: number }
const items: Item[] = Array.from({ length: 40 }, (_, id) => ({ id }));
const Accessory = ({ item }: { item: Item }) => <Button label={\`do \${item.id}\`} />;
const View = ({ item }: { item: Item }) => <Text>{\`view \${item.id}\`}</Text>;
function App() {
  const [n, setN] = useState(0);
  return (
    <VStack>
      <Button label={\`n \${n}\`} onInvoke={() => setN(n + 1)} />
      <List items={items} rowKey={(i) => i.id} height={100} row={(i) => ({ title: \`row \${i.id}\` })} accessory={(item) => <Accessory item={item} />} />
      <Table
        items={() => items} rowKey={(i) => i.id} height={100} defaultSort={{ column: 'a', direction: 'descending' }}
        columns={[{ id: 'a', title: 'A', cell: (i) => \`cell \${i.id}\`, sortBy: (a, b) => a.id - b.id }, { id: 'b', title: 'B', view: (item) => <View item={item} /> }]}
      />
    </VStack>
  );
}
run({ title: 'Rows', width: 400, height: 400 }, <App />);
`;

test('a version whose rows throw is refused: the first ones of a list and of a table are tried as well', () =>
  inDevMode({ 'app.tsx': ROWS }, async (app) => {
    await app.do(click('n 0'));
    const before = [app.ids(), app.texts()];
    const refused = async (from, to, message) => {
      const { errors } = await app.save({ 'app.tsx': ROWS.replace(from, to) }, { outcome: 'failed' });
      assert.match(errors[0].message, message);
      assert.deepEqual([app.ids(), app.texts()], before, from);
    };
    await refused('<Button label={`do', '<Button lable={`do', /has no prop 'lable'.* \(in a row of a <List> or <Table>/);
    await refused('title: `row ${i.id}`', 'name: `row ${i.id}`', /expected text, or an object with a 'title'.* \(in a row of/);
    await refused('`row ${i.id}`', 'i.no.id', /undefined/);
    await refused('=> `cell ${i.id}`', '=> i.no.id', /undefined/);
    await refused('<Text>{`view', '<Text color="nothing">{`view', /unknown colour.* \(in a row of/);
    // As it is sorted at first: the last items are the first rows.
    await refused('=> `cell ${i.id}`', "=> { if (i.id === 39) throw new Error('the first row'); return ''; }", /the first row \(in a row of/);
    // An error beside the rows does not say so.
    await refused('label={`n', 'lable={`n', /has no prop 'lable'(?!.*in a row of)/);
    // One further down says so, and the others are shown.
    const result = await app.save({ 'app.tsx': ROWS.replace('({ title: `row', "({ ...(i.id === 30 && i.no.id), title: `row") });
    assert.equal(result.runtimeErrors.length, 1);
    assert.ok(app.texts().includes('n 1'), app.texts().join());
    // It comes back, and what was tried out has left nothing.
    await app.save({ 'app.tsx': ROWS });
    assert.deepEqual([app.ids().length, app.texts().sort()], [before[0].length, before[1].sort()]);
  }));

/** The running version listens to a kept store that the new one writes as it renders:
 *  React renders and commits that in the same go. */
const WRITES = (version, { list, writes = false, fails = false }) => `import { useEffect, useState } from 'react';
import { create } from 'zustand';
import { keep } from '@able.online/aluminium';
import { Button, List, run, Table, Text, useWindow, VStack } from '@able.online/aluminium-react';

const useOpened = keep('opened', () => create(() => ({ n: 0 })));
const add = () => useOpened.setState({ n: useOpened.getState().n + 1 });
const items = [{ id: 1 }, { id: 2 }];
const WRITES = ${writes}; // not in the hook: another first value is another hook
const Row = ({ id }) => { const [n, setN] = useState(0); return <Button label={\`row \${id}: \${n}\`} onInvoke={() => setN(n + 1)} />; };
function App() {
  const n = useOpened((s) => s.n);
  const win = useWindow();
  useState(() => { if (WRITES) add(); });
  useEffect(() => { win.setTitle(\`${version} opened \${n}\`); }, [n]);
  if (${fails}) throw new Error('no');
  return (
    <VStack>
      <Text>{\`${version}: \${n}\`}</Text>
      <Button label="add" onInvoke={add} />
      ${list === 'List'
        ? '<List items={items} rowKey={(i) => i.id} height={200} row={(i) => ({ title: `item ${i.id} of ${n}` })} accessory={(i) => <Row id={i.id} />} />'
        : "<Table items={items} rowKey={(i) => i.id} height={200} columns={[{ id: 'a', title: 'A', cell: (i) => `item ${i.id} of ${n}` }, { id: 'b', title: 'B', view: (i) => <Row id={i.id} /> }]} />"}
    </VStack>
  );
}
run({ title: 'Writes', width: 500, height: 500 }, <App />);
`;

for (const list of ['List', 'Table']) {
  test(`the ${list} of the running version is its own while another is tried out, and so is what its effects ask for`, () =>
    inDevMode({ 'app.jsx': WRITES('one', { list }) }, async (app) => {
      const title = () => app.session.command({ cmd: 'dump' }).windows[0].title;
      await app.do(click('row 1: 0'));
      await app.do(click('add'));
      const before = [app.ids(), app.texts()];
      await app.save({ 'app.jsx': WRITES('two', { list, writes: true, fails: true }) }, { outcome: 'failed' });
      // The store is kept, so what was written is there. All else is as it was.
      const n = Number(/^one: (\d+)$/.exec(app.texts().find((t) => t?.startsWith('one: ')))[1]);
      assert.ok(n > 1, `${n}`);
      assert.deepEqual([app.ids(), app.texts()], [before[0], before[1].map((t) => t?.replace('one: 1', `one: ${n}`).replace(' of 1', ` of ${n}`))]);
      assert.equal(title(), `one opened ${n} — dev — error`);
      // One that is shown takes it all over.
      await app.save({ 'app.jsx': WRITES('three', { list, writes: true }) });
      assert.ok(app.texts().includes('row 1: 1'), app.texts().join());
      assert.match(title(), /^three opened \d+ — dev$/);
    }, { entry: 'app.jsx' }));
}

/** The handle of the running version, and a function of its, for whoever finds them. */
const TAKES = `import { useEffect, useState } from 'react';
import { keep } from '@able.online/aluminium';
import { run, Text, useWindow } from '@able.online/aluminium-react';

const shared: { title?: (title: string) => void; win?: ReturnType<typeof useWindow> } = keep('shared', () => ({}));
function App() {
  const win = useWindow();
  // takes
  useEffect(() => {
    shared.win = win;
    shared.title = (title) => win.setTitle(title);
    win.setTitle('mine');
  }, []);
  return <Text>one</Text>;
}
run({ title: 'Takes' }, <App />);
`;

test('what a new version asks for as it renders is not shown, whoever\'s handle or function it finds', () =>
  inDevMode({ 'app.tsx': TAKES }, async (app) => {
    for (const call of ["shared.win!.setTitle('taken')", "shared.title!('taken')", "useState(() => shared.title!('taken'))"]) {
      await app.edit('app.tsx', '// takes', `${call}; throw new Error('no');`, { outcome: 'failed' });
      assert.equal(app.session.command({ cmd: 'dump' }).windows[0].title, 'mine — dev — error', call);
      await app.save({ 'app.tsx': TAKES });
    }
  }));

/** The effect is due when the new version is tried out: that waits for the commit
 *  before the effect, and React runs effects in a turn of their own. */
const DUE = `import { startTransition, useEffect, useLayoutEffect, useState } from 'react';
import { run, Text, useWindow } from '@able.online/aluminium-react';
import { due } from 'due';

function App() {
  const [n, setN] = useState(0);
  const win = useWindow();
  useLayoutEffect(() => {
    due.change = () => startTransition(() => setN(n + 1));
    due.committed?.();
  });
  useEffect(() => {
    due.ran = n;
  });
  // Bound: no code of the app is on the stack that tells whose it is.
  useEffect(win.setTitle.bind(win, \`n \${n}\`));
  return <Text>{\`shows \${n}\`}</Text>;
}
run({ title: 'n 0' }, <App />);
`;

test('an effect of the version that runs is not lost when another one is tried out just then', () =>
  inDevMode({ 'app.tsx': DUE, 'node_modules/due/package.json': '{ "type": "module", "main": "index.js" }', 'node_modules/due/index.js': 'export const due = {};\n' }, async (app) => {
    const title = () => app.session.command({ cmd: 'dump' }).windows[0].title;
    for (const [n, fails] of [[1, true], [2, true], [3, false]]) {
      const next = `import { due } from 'due';
await new Promise<void>((done) => {
  due.committed = done;
  due.change();
});
due.committed = undefined;
console.log(\`tried with \${due.ran}\`);
`;
      const app2 = fails ? DUE.replace('  const win', "  if (n === 0) throw new Error('no');\n  const win") : DUE;
      await app.save({ 'app.tsx': `${next}${app2.replace("import { due } from 'due';\n", '')}` }, { outcome: fails ? 'failed' : 'applied' });
      // It was due, and had not run.
      await app.said(n);
      assert.equal(app.log.findLast((l) => l.startsWith('tried')), `tried with ${n - 1}`);
      assert.match(title(), new RegExp(`^n ${n} `));
      assert.ok(app.texts().includes(`shows ${n}`), app.texts().join());
    }
  }), { except: { quickjs: 'a file that waits at its top level for a timer does not load in `alu`' } });

const ENDS = `import { useEffect } from 'react';
import { computed, createScope, effect, keep, showDialog, Text as Label } from '@able.online/aluminium';
import { Button, run, showAlert, Text, useWindow, VStack } from '@able.online/aluminium-react';
import { level } from 'level';

const V = 1;
const twice = computed(() => level.get() * 2);
function App() {
  const win = useWindow();
  useEffect(() => () => {
    console.log(V, 'twice is', twice.get());
    void showAlert({ title: 'of old code', window: win }).then((answer) => console.log('the alert says', answer));
    showDialog({ title: 'of old code', window: win, content: () => Label('old content') });
    effect(() => console.log('an old effect sees', level.get()));
    createScope().run(() => effect(() => console.log('one in a scope sees', level.get())));
    console.log('late is', keep('late', () => 'of old code'));
  }, []);
  return <VStack><Text>{\`version \${V}\`}</Text><Button label="up" onInvoke={() => level.set(level.peek() + 1)} /></VStack>;
}
run({ title: 'Ends' }, <App />);
`;
const KEPT_LEVEL = { 'node_modules/level/package.json': '{ "type": "module", "main": "index.js" }', 'node_modules/level/index.js': "import { signal } from '@able.online/aluminium';\nexport const level = signal(1);\n" };

test('a clean-up of old code reads what its module computes, and what it begins ends with it', () =>
  inDevMode({ 'app.tsx': ENDS, ...KEPT_LEVEL }, async (app) => {
    // Nothing has read `twice` yet.
    const result = await app.save({ 'app.tsx': ENDS.replace('V = 1', 'V = 2') });
    assert.deepEqual([result.runtimeErrors, result.lost.requests + result.lost.dialogs], [[], 2]);
    await app.do(click('up'));
    const { windows, dialogs = [], alerts = [] } = app.session.command({ cmd: 'dump' });
    assert.deepEqual([windows.length, dialogs.length, alerts.length], [1, 0, 0]);
    assert.ok(!app.texts().includes('old content'), app.texts().join());
    await app.said(6);
    const said = app.log.filter((l) => !l.startsWith('aluminium:'));
    assert.deepEqual(said.sort(), ['1 twice is 2', 'an old effect sees 1', 'late is undefined', 'one in a scope sees 1', 'the alert says null'].sort());
    assert.equal(app.log.filter((l) => l.includes('code from before the last reload still runs')).length, 1, app.log.join('\n'));
    // Nor is it in the way of what the new code keeps.
    app.log.length = 0;
    await app.save({ 'app.tsx': ENDS.replace('V = 1', 'V = 3').replace('  return <VStack>', "  console.log('kept', keep('late', () => 'of new code'));\n  return <VStack>") });
    await app.said(1);
    assert.ok(app.log.includes('kept of new code'), app.log.join('\n'));
  }));

test('a hook in a file that names no React, and is loaded before it, is known', () => {
  const HOOK = 'export const box: any = {};\nexport const useIt = () => {\n  const [a] = box.useState(1);\n  return `it ${a}`;\n};\n';
  const APP = `import { box, useIt } from './it.ts';
import { useState } from 'react';
import { Button, run } from '@able.online/aluminium-react';

box.useState = useState;
function App() {
  const it = useIt();
  const [n, setN] = useState(0);
  return <Button label={\`\${it}, \${n}\`} onInvoke={() => setN(n + 1)} />;
}
run({ title: 'Hook' }, <App />);
`;
  return inDevMode({ 'app.tsx': APP, 'it.ts': HOOK }, async (app) => {
    await app.do(click('it 1, 0'));
    const kept = await app.edit('it.ts', '`it $', '`IT $');
    assert.deepEqual([kept.runtimeErrors, kept.lost.remounted, app.texts()], [[], [], ['IT 1, 1']]);
    // One hook more: App cannot go on with the state it has.
    const anew = await app.edit('it.ts', '  return', '  box.useState(2);\n  return');
    assert.deepEqual([anew.runtimeErrors, anew.lost.remounted, app.texts()], [[], ['<App>'], ['IT 1, 0']]);
  });
});

test('in `alu`, what files told before React was loaded is that of the last version', async () => {
  const late = await import('../../../crates/aluminium-js/src/react/late.js');
  const Shown = () => {};
  for (const mark of [0, 1, 2]) {
    late.register(Shown, `it.ts of ${mark}`, mark);
    assert.equal(late.sign(mark)(Shown, 'one hook'), Shown);
  }
  const told = [];
  late.begin({
    register: (type, id, mark) => told.push([id, mark]),
    sign: () => (type, how) => (told.push(how), type),
  });
  assert.deepEqual(told, [['it.ts of 2', 2], 'one hook']);
  late.register(Shown, 'another', 3);
  assert.deepEqual(told.at(-1), ['another', 3], 'and what comes later is told at once');
});

test('what is thrown is no error: it is said', () =>
  inDevMode({ 'app.tsx': COUNTER }, async (app) => {
    for (const text of [COUNTER.replace('  return (', '  if (count) throw null;\n  return ('), `${COUNTER}throw null;\n`]) {
      const { reason, errors } = await app.save({ 'app.tsx': text }, { outcome: 'failed' });
      assert.match(errors[0].message, /^the code threw null/, reason);
    }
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
    /app\.js:1:1: dev mode needs the package 'oxc-transform' for React: (npm install --save-dev|bun add --dev) oxc-transform@~0\.165\.1, and start dev mode again/,
  );
  const signals = "import { run, Text } from '@able.online/aluminium';\nconst useThing = () => 'plain';\nrun({ title: 'S' }, () => Text(useThing()));\n";
  await inDevMode({ 'app.js': signals }, async (app) => {
    await app.edit('app.js', "'plain'", "'plainer'");
    assert.deepEqual(app.texts(), ['plainer']);
  }, { entry: 'app.js', without: ['oxc-transform'] });
}, { except: { quickjs: '`alu` has the compiler' } });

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

const BUSY = `${onQuickJs ? '' : "import { readFile } from 'node:fs/promises';"}
import { useEffect, useState, useTransition } from 'react';
import { Button, flushSync, run } from '@able.online/aluminium-react';
// It is replaced as something is read, which is between a timer and what React does next.
${onQuickJs ? '' : `for (let i = 0; i < 5; i++) await readFile(${JSON.stringify(fileURLToPath(import.meta.url))});`}

function App() {
  const [n, setN] = useState(0);
  const [, tick] = useState(0);
  const [, start] = useTransition();
  useEffect(() => {});
  useEffect(() => {
    // It takes longer than it waits: so it runs in every turn, and React has always something to do after it.
    const timer = setInterval(() => {
      for (const end = performance.now() + 1.5; performance.now() < end; );
      flushSync(() => tick((t) => t + 1));
    }, 1);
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
