// `.tsx` and `.jsx` files on Node, which compiles them with `oxc-transform`,
// and on Bun, which reads them itself. The examples run as `.tsx` too.
import { spawn, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { COMPILER } from '../../aluminium-ts/host/jsx.js';
import { assert, HOST, test } from './kit.mjs';

const { devMode } = await import(`../../aluminium-${HOST}/dev.js`);
const { open } = await import(`../../aluminium-${HOST}/index.js`);
const packageDir = fileURLToPath(new URL('../', import.meta.url));
const cli = fileURLToPath(new URL(`../../aluminium-${HOST}/bin/alu-${HOST}.js`, import.meta.url));
const onNode = HOST === 'node';

/** Run `use` in a project (spaces and a sign in its name) with these files, which has our packages. */
async function inProject(files, use, { compiler = true } = {}) {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'react jsx #é ')));
  try {
    mkdirSync(join(dir, 'node_modules/@able.online'), { recursive: true });
    const link = (name, to) => symlinkSync(to, join(dir, 'node_modules', name), 'junction');
    link('react', join(packageDir, 'node_modules/react'));
    link('@able.online/aluminium-react', packageDir);
    link('@able.online/aluminium', join(packageDir, '../aluminium-ts'));
    if (compiler) link('oxc-transform', join(packageDir, 'node_modules/oxc-transform'));
    for (const [name, text] of Object.entries(files)) writeFileSync(join(dir, name), text);
    await use(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}
const run = (file) => spawnSync(process.execPath, [cli, 'run', '--headless', file], { encoding: 'utf8', timeout: 30_000 });
const texts = (session) => session.command({ cmd: 'dump' }).widgets.map((w) => w.text).filter(Boolean);

const APP = `import { useState } from 'react';
import { Button, run, Text, VStack } from '@able.online/aluminium-react';
import { Line } from './line.jsx';

interface Props {
  first: number;
}
enum Step {
  One = 1,
}

function Counter({ first }: Props) {
  const [n, setN] = useState<number>(first);
  return (
    <VStack>
      <Line>{\`n is \${n} é\`}</Line>
      <Button label="Add" onInvoke={() => setN(n + Step.One)} />
    </VStack>
  );
}

run({ title: 'JSX' }, <Counter first={1} />);
`;
const LINE = "import { Text } from '@able.online/aluminium-react';\nexport const Line = ({ children }) => <Text>{children}</Text>;\n";

test('an app of .tsx and .jsx files runs', () =>
  inProject({ 'app.tsx': APP, 'line.jsx': LINE }, async (dir) => {
    const session = await open(join(dir, 'app.tsx'));
    try {
      assert.ok(texts(session).includes('n is 1 é'), texts(session));
      await session.act({ cmd: 'click', label: 'Add' });
      assert.ok(texts(session).includes('n is 2 é'), texts(session));
      assert.equal(session.errors, 0);
    } finally {
      await session.close();
    }
  }));

test('an error has the place that it has in the .tsx file', () =>
  inProject({ 'app.tsx': APP.replace('  return (', "  if (n === 1) throw new Error('at once');\n  return ("), 'line.jsx': LINE }, (dir) => {
    const { stderr, status } = run(join(dir, 'app.tsx'));
    assert.equal(status, 1);
    assert.match(stderr, /at once/);
    assert.match(stderr, onNode ? /Counter.*app\.tsx:14:22/ : /Counter.*app\.tsx:14:26/);
  }));

test('a syntax error in a .tsx file has its place', () =>
  inProject({ 'app.tsx': APP.replace('<Line>', "{'😀é'}<Line"), 'line.jsx': LINE }, (dir) => {
    const { stderr, status } = run(join(dir, 'app.tsx'));
    assert.equal(status, 1);
    assert.match(stderr, /é \w+[\\/]app\.tsx:16:\d+: \S+/);
  }));

test('the compiler that is asked for is the one that the package takes', () => {
  const { peerDependencies, peerDependenciesMeta, devDependencies } = JSON.parse(readFileSync(join(packageDir, 'package.json'), 'utf8'));
  assert.equal(COMPILER, `oxc-transform@${peerDependencies['oxc-transform']}`);
  assert.equal(peerDependencies['oxc-transform'], `~${devDependencies['oxc-transform']}`);
  assert.deepEqual(peerDependenciesMeta['oxc-transform'], { optional: true });
  for (const doc of ['../../docs/REACT.md', 'README.md', '../aluminium-node/README.md']) {
    assert.ok(readFileSync(join(packageDir, doc), 'utf8').includes(`npm install --save-dev ${COMPILER}`), doc);
  }
});

test('without the compiler Node says what to install, and an app without JSX runs', () =>
  inProject({ 'app.tsx': APP, 'line.jsx': LINE, 'plain.ts': "import { createElement } from 'react';\nimport { run, Text } from '@able.online/aluminium-react';\nrun({ title: 'Plain' }, createElement(Text, null, 'plain'));\n" }, (dir) => {
    const jsx = run(join(dir, 'app.tsx'));
    if (onNode) {
      assert.equal(jsx.status, 1);
      assert.ok(jsx.stderr.includes(`app.tsx: Node needs the package 'oxc-transform' for .tsx and .jsx files: npm install --save-dev ${COMPILER}`), jsx.stderr);
    } else assert.deepEqual([jsx.status, jsx.stderr], [0, '']);
    const plain = run(join(dir, 'plain.ts'));
    assert.deepEqual([plain.status, plain.stderr], [0, '']);
  }, { compiler: false }));

// A React app is refused there (dev.test.mjs), but not JSX.
const DEV = `import { run, ui } from '@able.online/aluminium';

interface Props {
  title: string;
}
const shown = ({ title }: Props) => (
  <b
    title={title}
  />
);

run({ title: 'Dev' }, () =>
  ui.VStack(
    {},
    ui.Text({ text: shown({ title: 'one' }).props.title }),
    ui.Button({
      label: 'Throw',
      onInvoke: () => {
        throw new Error('far');
      },
    }),
  ),
);
`;

test('dev mode replaces .tsx files with JSX, and its errors have their places', () =>
  inProject({ 'app.tsx': DEV }, async (dir) => {
    const dev = devMode({});
    const client = dev.client();
    const session = await open(join(dir, 'app.tsx'), { dev });
    const apply = async (text) => {
      const { digest } = await client.status();
      const result = await client.apply({ id: 'x', base: digest, files: { 'app.tsx': text } });
      await session.settle();
      return result;
    };
    try {
      for (const word of ['two', 'three']) {
        assert.equal((await apply(DEV.replace('one', word))).outcome, 'applied');
        assert.ok(texts(session).includes(word), texts(session));
      }
      const told = new Promise((done) => client.on('error', done));
      await session.act({ cmd: 'click', label: 'Throw' });
      const { message, at } = await told;
      assert.deepEqual([message, at.path, at.line, at.column], ['far', 'app.tsx', 19, onNode ? 15 : 19]);
      const broken = await apply(DEV.replace('title={title}', "/* 😀é */ title={title} title=;"));
      assert.deepEqual([broken.outcome, broken.reason], ['failed', 'load']);
      // Bun 1.3 counts one too few after the letters before it; 1.5 is right.
      const column = !onNode && Bun.semver.satisfies(Bun.version, '<1.4') ? 34 : 35;
      assert.deepEqual([broken.errors[0].kind, broken.errors[0].at.path, broken.errors[0].at.line, broken.errors[0].at.column], ['syntax', 'app.tsx', 8, column]);
      const twice = await apply(DEV.replace('run({', 'const shown = 1;\nrun({'));
      assert.deepEqual([twice.errors[0].kind, twice.errors[0].at.line], ['syntax', 12]);
      const missing = await apply(DEV.replace('{ run, ui }', '{ run, nothing, ui }').replace("text: ", 'text: nothing ?? '));
      assert.deepEqual([missing.errors[0].kind, missing.errors[0].at.path, missing.errors[0].at.line], ['syntax', 'app.tsx', 1]);
    } finally {
      await session.close();
      client.close();
      dev.close();
    }
  }));

test('what an app prints in dev mode has the places in the .tsx file', () =>
  inProject({ 'app.tsx': DEV.replace('run({', "console.error(new Error('printed'));\nrun({") }, async (dir) => {
    const child = spawn(process.execPath, [cli, 'dev', '--headless', join(dir, 'app.tsx')], { stdio: ['ignore', 'ignore', 'pipe'] });
    const ended = new Promise((done) => child.on('exit', done));
    try {
      let said = '';
      child.stderr.setEncoding('utf8').on('data', (text) => (said += text));
      for (const deadline = Date.now() + 20_000; !said.includes('what you save shows'); await new Promise((r) => setTimeout(r, 10))) {
        assert.ok(Date.now() < deadline, said);
      }
      assert.match(said, /Error: printed\n.*app\S*\.tsx\S*:12:\d+/);
    } finally {
      child.kill();
      await ended;
    }
  }));

test('dev mode says what to install too', () =>
  onNode &&
  inProject({ 'app.tsx': DEV }, async (dir) => {
    const dev = devMode({});
    const client = dev.client();
    try {
      await assert.rejects(open(join(dir, 'app.tsx'), { dev }), new RegExp(COMPILER));
      const { errors } = await client.status();
      assert.deepEqual([errors[0].at.path, errors[0].message.includes(`npm install --save-dev ${COMPILER}`)], ['app.tsx', true]);
    } finally {
      client.close();
      dev.close();
    }
  }, { compiler: false }));
