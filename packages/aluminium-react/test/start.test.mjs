// What somebody meets who starts with the package: its versions in the docs,
// and the errors for an app that is not set up right.
import { spawnSync } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { REACT } from '../../aluminium-ts/host/missing.js';
import { ALU, assert, HOST, test } from './kit.mjs';

const packageDir = fileURLToPath(new URL('../', import.meta.url));
const read = (file) => readFileSync(join(packageDir, file), 'utf8');
const [program, ...first] = ALU;
const reads = { except: { quickjs: '`alu` reads no packages' } };
const add = HOST === 'bun' ? 'bun add' : 'npm install';

/** Run `app.tsx` of these files, in a project that has our packages but for `without`: `[status, stderr]`. */
function start(files, { without = [], real = [], command = [program, ...first, 'run', '--headless'], entry = 'app.tsx' } = {}) {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'react start #é ')));
  try {
    mkdirSync(join(dir, 'node_modules/@able.online'), { recursive: true });
    const has = { react: 'node_modules/react', 'react-reconciler': 'node_modules/react-reconciler', scheduler: 'node_modules/scheduler', 'oxc-transform': 'node_modules/oxc-transform', '@able.online/aluminium-react': '.', '@able.online/aluminium': '../aluminium-ts' };
    for (const [name, at] of Object.entries(has)) {
      if (without.includes(name)) continue;
      const to = join(dir, 'node_modules', name);
      // A package behind a link finds its own packages where it really is.
      if (real.includes(name)) cpSync(join(packageDir, at), to, { recursive: true, filter: (file) => !/[\\/](?:test|examples|dist)$/.test(file) && (at !== '.' || !file.slice(packageDir.length).startsWith('node_modules')) });
      else symlinkSync(join(packageDir, at), to, 'junction');
    }
    for (const [name, text] of Object.entries(files)) {
      mkdirSync(dirname(join(dir, name)), { recursive: true });
      writeFileSync(join(dir, name), text);
    }
    const { status, stderr } = spawnSync(command[0], [...command.slice(1), join(dir, entry)], { encoding: 'utf8', timeout: 30_000 });
    return [status, stderr.replaceAll(dir, '~').replaceAll('\\', '/')];
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

const APP = `import { useState } from 'react';
import { run, Text } from '@able.online/aluminium-react';
import { Row } from './Row.tsx';

function App() {
  const [n] = useState(1);
  return <Row n={n} />;
}
run({ title: 'Start' }, <App />);
`;
const ROW = "import { Text } from '@able.online/aluminium-react';\nexport const Row = ({ n }: { n: number }) => <Text>row {n}</Text>;\n";

test('the docs install the React that the package takes', () => {
  const { peerDependencies: peers, devDependencies } = JSON.parse(read('package.json'));
  assert.equal(REACT, `react@${peers.react}`);
  assert.ok(devDependencies.react.startsWith(peers.react.slice(1, -1)), 'and it is tested with that');
  for (const doc of ['README.md', '../../docs/REACT.md']) {
    const named = [...read(doc).matchAll(/(?<![\w/-])(@types\/react|react)@(\S+)/g)];
    assert.deepEqual(new Set(named.map((m) => m[1])), new Set(['react', '@types/react']), doc);
    for (const [, name, range] of named) assert.equal(range, peers[name], `${name} in ${doc}`);
    for (const [line] of read(doc).matchAll(/^(?:npm install|bun add) .*$/gm)) assert.ok(!/ (?:@types\/)?react(?: |$)/.test(line), `${doc} leaves out the version: ${line}`);
  }
});

test('a file is imported by its whole name, and the error for another one names it', () => {
  assert.deepEqual(start({ 'app.tsx': APP, 'Row.tsx': ROW }), [0, '']);
  const [status, said] = start({ 'app.tsx': APP.replace('./Row.tsx', './Row.js'), 'Row.tsx': ROW });
  // Bun finds it by itself.
  if (HOST === 'bun') return assert.deepEqual([status, said], [0, '']);
  assert.equal(status, 1);
  assert.match(said, /'\.\/Row\.tsx' is there: import it by that name\n$/);
  if (HOST === 'node') {
    assert.equal(said, "alu: ~/app.tsx:3:21: cannot find './Row.js', but './Row.tsx' is there: import it by that name\n");
    assert.equal(start({ 'app.tsx': APP.replace('./Row.tsx', './Row'), 'Row.tsx': ROW })[1], "alu: ~/app.tsx:3:21: cannot find './Row', but './Row.tsx' is there: import it by that name\n");
  }
});

test('a file that is not there is said with its place, in one line', () => {
  assert.deepEqual(start({ 'app.tsx': APP }), [1, "alu: ~/app.tsx:3:21: cannot find './Row.tsx'\n"]);
  assert.deepEqual(start({}), [1, 'alu: there is no file ~/app.tsx\n']);
}, { except: { quickjs: 'its errors are its own' } });

test('a package that is not installed is named, with the command for those of ours', () => {
  const app = { 'app.tsx': APP, 'Row.tsx': ROW };
  assert.deepEqual(start(app, { without: ['react'] }), [1, `alu: ~/app.tsx:1:26: cannot find the package 'react'. Install it: ${add} ${REACT}\n`]);
  assert.deepEqual(start(app, { without: ['@able.online/aluminium-react'] }), [1, `alu: ~/app.tsx:2:27: cannot find the package '@able.online/aluminium-react'. Install it: ${add} @able.online/aluminium-react\n`]);
  assert.deepEqual(start({ ...app, 'app.tsx': `import 'raect';\n${APP}` }), [1, "alu: ~/app.tsx:1:8: cannot find the package 'raect'\n"], 'no command for what may be a slip');
}, reads);

test('two copies of React are named', () => {
  const copy = (at) => ({ [`${at}/package.json`]: '{ "name": "react", "version": "19.3.0", "main": "index.js" }', [`${at}/index.js`]: read('node_modules/react/cjs/react.development.js') });
  const library = {
    'app.tsx': `import { useThing } from 'things';\n${APP.replace('useState(1)', '[useThing()]')}`,
    'Row.tsx': ROW,
    'node_modules/things/package.json': '{ "name": "things", "type": "module", "main": "index.js" }',
    'node_modules/things/index.js': "import { useState } from 'react';\nexport function useThing() {\n  const [n] = useState(1);\n  return n;\n}\n",
  };
  const [status, said] = start({ ...library, ...copy('node_modules/things/node_modules/react') }, { real: ['react'] });
  assert.equal(status, 1);
  assert.match(said, /uncaught error in a React component: TypeError: there are two copies of React, and a hook works only in the one that shows the app: /);
  assert.ok(said.includes('~/node_modules/things/node_modules/react (19.3.0)'), said);
  assert.match(said, /Keep one of them: `npm ls react` says/);
  assert.match(said, /useThing.*things\/index\.js:3/);
  // The package for React has one of its own, and the app another: also where the stack is too short to say so.
  const [, other] = start({ 'app.tsx': APP.replace('function App', 'Error.stackTraceLimit = 2;\nfunction App'), 'Row.tsx': ROW, ...copy('node_modules/@able.online/aluminium-react/node_modules/react') }, { real: ['react', 'react-reconciler', 'scheduler', '@able.online/aluminium-react'] });
  assert.ok(other.includes('there are two copies of React') && other.includes('~/node_modules/@able.online/aluminium-react/node_modules/react (19.3.0)') && other.includes('~/node_modules/react ('), other);
}, reads);

test('where there is one React, a hook that finds none is not put down to two', () => {
  const [status, said] = start({ 'app.tsx': APP.replace('useState(1)', '[(null as any).useThing]'), 'Row.tsx': ROW });
  assert.equal(status, 1);
  assert.match(said, /a hook was called outside of a component, or in another copy of React: `npm ls react` lists the copies \(.*useThing.*\)/);
  assert.doesNotMatch(said, /there are two copies/);
});

test('an app that is started without its host says by what to start it', () => {
  const plain = "import { createElement } from 'react';\nimport { run, Text } from '@able.online/aluminium-react';\nrun({ title: 'Plain' }, createElement(Text, null, 'plain'));\n";
  const [status, said] = start({ 'app.js': plain, 'package.json': '{ "type": "module" }' }, { command: [process.execPath], entry: 'app.js' });
  assert.equal(status, 1);
  assert.ok(said.includes(`start it with \`${HOST === 'bun' ? 'bunx --no-install alu-bun' : 'npx --no-install alu-node'} run <file>\`, or by a script in package.json`), said);
}, { except: { quickjs: 'this is for Node and Bun' } });

test('another React than the package is for is refused at the start, with both versions', () => {
  const real = ['react', 'react-reconciler', 'scheduler', '@able.online/aluminium-react'];
  const build = read('node_modules/react/cjs/react.development.js');
  const { version } = JSON.parse(read('node_modules/react/package.json'));
  const startWith = (other, change = (text) => text) => {
    const text = change(build).replaceAll(`"${version}"`, `"${other}"`);
    assert.ok(text.includes(`"${other}"`));
    return start({ 'app.tsx': APP, 'Row.tsx': ROW, 'node_modules/react/cjs/react.development.js': text }, { real });
  };
  const refused = (other) => [1, `alu: this is React ${other}, and this version of @able.online/aluminium-react works only with React 19.3. Install that: ${add} ${REACT}\n`];
  assert.deepEqual(startWith('19.2.9'), refused('19.2.9'));
  assert.deepEqual(startWith('19.4.0'), refused('19.4.0'));
  // An older one does not have all that is used here, nor the insides that the reconciler reads.
  assert.deepEqual(startWith('18.3.1', (text) => text.replaceAll('exports.use =', 'exports.unused =').replaceAll('exports.__CLIENT_INTERNALS', 'exports.__SECRET_INTERNALS')), refused('18.3.1'));
  assert.deepEqual(startWith('19.3.99'), [0, '']);
}, reads);

test('a prop that is not there: first what is meant, and where the element is written', () => {
  const [status, said] = start({ 'app.tsx': APP.replace('<Row n={n} />', '(\n    <Row n={n} />\n  )'), 'Row.tsx': ROW.replace('<Text>', '<><Text colour="red">').replace('</Text>', '</Text></>') });
  assert.equal(status, 1);
  const lines = said.split('\n');
  assert.ok(lines[0].endsWith(`uncaught error in a React component: ${HOST === 'quickjs' ? '' : 'TypeError: '}<Text> has no prop 'colour': did you mean 'color'?`), said);
  // The production build, which `alu run` has, does not know where: there it is the component's place.
  if (HOST === 'quickjs') assert.equal(lines[1], 'in the components', said);
  assert.match(said.slice(said.indexOf('\n'), said.indexOf('\nrefused')), /\n +at .*Row.*~\/Row\.tsx:2:/, said);
  if (HOST !== 'quickjs') assert.match(lines[1], /^ +at .*Row.*~\/Row\.tsx:2:/, said);
  const at = (text) => lines.findIndex((line) => line.startsWith(text));
  assert.ok(at('in the components') > 0 && at('refused') > at('in the components'), said);
  assert.equal(said.split("has no prop 'colour'").length, 2, said);
  assert.doesNotMatch(lines.slice(0, at('refused')).join('\n'), /host\.js|renderer\.js/);
});
