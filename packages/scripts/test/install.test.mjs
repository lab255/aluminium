// The packages as somebody gets them: packed, installed by their names with
// npm and with Bun into an empty project outside this repository, and used
// there. Staged libraries are needed first (stage.mjs binaries).
//   node packages/scripts/test/install.test.mjs [npm] [bun] [--release <dir> [--published]] [--windows]
// With --release it takes the tarballs that `stage.mjs release` wrote there.
// With --published it installs what is on npm, as anybody does, without a login,
// once npm has the very packages that <dir>/release.json names.
// With --windows the apps also open real windows, for which it needs a screen.
// On Windows that is done with WinUI too: Microsoft's runtime is fetched by our
// command, into the temporary folder that goes at the end.
//
// Without --published the registry is a small server here. It has our packages, those of the other
// platforms by their manifest alone, and hands every other name on to npm's.
// `aluminium` there is a package of somebody else: asking for it is an error.
import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { basename, join, relative, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { run, test } from '../../aluminium-ts/test/harness.mjs';
import { COMPILER } from '../../aluminium-ts/host/jsx.js';
import { PLATFORMS, currentPlatform } from '../../aluminium-ts/host/platform.js';
import { OLDEST_MACOS, newerThan } from '../../../.github/scripts/macos-oldest.mjs';
import { hasLoaded, windowsOf } from './windows-of.mjs';
import { HOSTS, atVersion, hasTestDriver, pack, platformManifest } from '../stage.mjs';

const NPM = 'https://registry.npmjs.org';
const repository = fileURLToPath(new URL('../../../', import.meta.url)).replace(/[\\/]$/, '');
const windows = process.platform === 'win32';
const key = currentPlatform().key;
const wanted = process.argv.slice(2);
const released = wanted.includes('--release') ? resolve(wanted.splice(wanted.indexOf('--release'), 2)[1]) : null;
const published = wanted.includes('--published') && wanted.splice(wanted.indexOf('--published'), 1).length > 0;
const onScreen = wanted.includes('--windows') && wanted.splice(wanted.indexOf('--windows'), 1).length > 0;
if (published && !released) throw new Error('--published needs --release <dir>, for what should be on npm');
const { version: VERSION, packages } = released
  ? JSON.parse(readFileSync(join(released, 'release.json'), 'utf8'))
  : { version: '0.0.0-install.1' }; // Nobody has published this one, so it can only come from here.
const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'alu-install-'));
process.on('exit', () => rmSync(scratch, { recursive: true, force: true, maxRetries: 5 }));

/** The environment without what leads to a library or to settings of here. */
const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !/^(ALUMINIUM_|ALU_|CARGO_|npm_|NODE_PATH$|NODE_OPTIONS$)/i.test(name)));
// No settings of anybody's: so nobody is logged in.
Object.assign(env, { npm_config_userconfig: join(scratch, 'no-user-npmrc'), npm_config_globalconfig: join(scratch, 'no-global-npmrc'), npm_config_cache: join(scratch, 'npm-cache'), npm_config_update_notifier: 'false', BUN_INSTALL_CACHE_DIR: join(scratch, 'bun-cache'), ALUMINIUM_WINUI_CACHE: join(scratch, 'winui-cache') });

/** Run a program; resolves to `{ code, out }`. */
function sh(cwd, command, args, timeout = 180_000) {
  const shell = windows && !command.endsWith('.exe');
  return new Promise((done) => {
    // cmd tells a script that it finds by a quoted name that it is in `cwd`.
    execFile(shell && /[\\/]/.test(command) ? `"${command}"` : command, args, { cwd, env, shell, encoding: 'utf8', timeout, maxBuffer: 1 << 26 }, (error, stdout, stderr) => {
      done({ code: error ? (error.code ?? 'killed') : 0, out: `${stdout}${stderr}` });
    });
  });
}
async function ok(cwd, command, args, timeout) {
  const { code, out } = await sh(cwd, command, args, timeout);
  assert.equal(code, 0, `${command} ${args.join(' ')}\n${out}`);
  return out;
}

// -- The registry -----------------------------------------------------------

const documents = new Map();
const files = new Map();
const asked = [];

const server = createServer(async (request, response) => {
  const path = decodeURIComponent(request.url.split('?')[0]).slice(1);
  asked.push(path);
  const answer = (status, body, type = 'application/json') => response.writeHead(status, { 'content-type': type }).end(body);
  try {
    if (files.has(path)) return answer(200, files.get(path), 'application/octet-stream');
    if (documents.has(path)) return answer(200, JSON.stringify(documents.get(path)));
    if (path === 'aluminium' || path.startsWith('@able.online/') || path.startsWith('-/') || request.method !== 'GET') return answer(404, '{"error":"not found"}');
    const { status, body } = await handedOn(path, request.headers.accept);
    answer(status, body);
  } catch (e) {
    answer(502, JSON.stringify({ error: String(e) }));
  }
});

const known = new Map();
/** What npm's registry says to `path`, asked once. */
function handedOn(path, accept) {
  const id = `${path} ${accept}`;
  if (!known.has(id)) {
    known.set(id, fetch(`${NPM}/${path.replace('/', '%2f')}`, { headers: accept ? { accept } : {} }).then(async (r) => ({ status: r.status, body: Buffer.from(await r.arrayBuffer()) })));
  }
  return known.get(id);
}

function offer(manifest, file) {
  const { name, version } = manifest;
  const at = `files/${name.replace('/', '-')}-${version}.tgz`;
  const bytes = file ? readFileSync(file) : Buffer.from('of another platform: nobody has to fetch it');
  if (file) files.set(at, bytes);
  const hash = (kind, as) => createHash(kind).update(bytes).digest(as);
  const dist = { tarball: `${registry}/${at}`, integrity: `sha512-${hash('sha512', 'base64')}`, shasum: hash('sha1', 'hex') };
  documents.set(name, { name, 'dist-tags': { latest: version, next: version }, versions: { [version]: { ...manifest, dist } } });
}

await new Promise((done) => server.listen(0, '127.0.0.1', done));
const registry = published ? (process.env.ALU_TEST_REGISTRY ?? NPM) : `http://127.0.0.1:${server.address().port}`;
const tarballs = published ? packages : released ? packages.map((p) => ({ ...p, file: join(released, p.file) })) : await pack(join(scratch, 'tarballs'), { version: VERSION, open: true });
if (!published) for (const host of HOSTS) for (const p of PLATFORMS) offer(atVersion(platformManifest(host, p), VERSION));
for (const { name, file } of published ? [] : tarballs) {
  const dir = mkdtempSync(join(scratch, 'manifest-'));
  cpSync(file, join(dir, 'package.tgz'));
  await ok(dir, 'tar', ['-xzf', 'package.tgz', 'package/package.json']);
  offer(JSON.parse(readFileSync(join(dir, 'package', 'package.json'), 'utf8')), file);
  assert.ok(basename(file).startsWith('able.online-aluminium'), `${name} is in ${file}`);
}

if (published) {
  test('npm has each package, byte for byte the one of the release, and its tag', async () => {
    const { tag } = JSON.parse(readFileSync(join(released, 'release.json'), 'utf8'));
    const faults = await Promise.all(packages.map(async ({ name, integrity }) => {
      const response = await fetch(`${registry}/${name.replace('/', '%2f')}`);
      if (!response.ok) return `${name}: ${response.status}`;
      const { versions, 'dist-tags': tags } = await response.json();
      const there = versions[VERSION];
      if (!there) return `${name} has no ${VERSION}, but ${Object.keys(versions).join(', ')}`;
      if (there.dist.integrity !== integrity) return `${name}@${VERSION} is another one: ${there.dist.integrity}`;
      if (tags[tag] !== VERSION) return `${name}: ${tag} is ${tags[tag]}`;
      console.log(`  ${name}@${VERSION}: ${JSON.stringify(tags)}`);
      return null;
    }));
    assert.deepEqual(faults.filter(Boolean), []);
  });
}

test('the tarballs are of the packages for npm, and of this platform', () => {
  const names = tarballs.map((t) => t.name);
  for (const name of ['', '-node', '-bun', '-react', `-node-${key}`, `-bun-${key}`]) {
    assert.ok(names.includes(`@able.online/aluminium${name}`), `@able.online/aluminium${name} is not among ${names.join(', ')}: run stage.mjs binaries first`);
  }
});

if (process.platform === 'darwin' && !released) { // needs.mjs has asked this of a release.
  test(`the libraries need nothing newer than macOS ${OLDEST_MACOS}`, () => {
    for (const host of HOSTS) {
      const file = fileURLToPath(new URL(`../../${host.dir}/npm/${key}/${host.file('darwin')}`, import.meta.url));
      assert.deepEqual(newerThan(OLDEST_MACOS, file), [], file);
      assert.ok(newerThan('10.0', file).length > 0, 'the headers date what the library uses');
    }
  });
}

// -- The project ------------------------------------------------------------

const SIGNALS = `import { run, signal, ui } from '@able.online/aluminium';

run({ title: 'Signals', width: 320, height: 220 }, () => {
  const count = signal(0);
  return ui.Page({},
    ui.Text({ text: () => \`count is \${count.get()}\` }),
    ui.Button({ label: 'More', onInvoke: () => count.update((c) => c + 1) }),
  );
});
`;
const REACT = `import { useState } from 'react';
import { signal } from '@able.online/aluminium';
import { Button, Page, run, Text, useSignal } from '@able.online/aluminium-react';

const clicks = signal(0);
function Counter() {
  const [count, setCount] = useState(0);
  const twice = useSignal(clicks) * 2;
  return (
    <Page>
      <Text>{\`count is \${count}\`}</Text>
      <Text>{\`twice is \${twice}\`}</Text>
      <Button label="More" onInvoke={() => { setCount((c) => c + 1); clicks.update((c) => c + 1); }} />
    </Page>
  );
}

run({ title: 'React', width: 320, height: 220 }, <Counter />);
`;
/** Opens an app, clicks its button, and says what it shows. */
const CLICKS = (host) => `import { open } from '${host}';

const session = await open(process.argv[2]!);
const texts = () => (session.command({ cmd: 'dump' }) as { widgets: { text?: string }[] }).widgets.map((w) => w.text).filter((t) => t?.includes(' is '));
const before = texts();
await session.act({ cmd: 'click', label: 'More' });
console.log(JSON.stringify([before, texts(), session.errors]));
await session.close();
`;
const tsconfig = (types) => ({
  compilerOptions: { target: 'ES2022', module: 'NodeNext', moduleResolution: 'NodeNext', jsx: 'react-jsx', strict: true, lib: ['ES2022'], types: [types], outDir: 'out', rootDir: '.' },
  include: ['*.ts', '*.tsx'],
});

/** Whether the version `said` is before `major.minor`. */
function olderThan(said, [major, minor]) {
  const [a, b] = said.trim().split('.').map(Number);
  return a < major || (a === major && b < minor);
}

/** Every file and link below `dir`, as paths. */
function* walk(dir) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    yield path;
    if (entry.isDirectory()) yield* walk(path);
  }
}

/** Nothing in the project leads out of it. */
function assertAlone(dir) {
  for (const path of walk(join(dir, 'node_modules'))) {
    if (lstatSync(path).isSymbolicLink()) {
      const to = realpathSync(path);
      assert.ok(!relative(dir, to).startsWith('..'), `${path} links to ${readlinkSync(path)}`);
    } else if (/@able\.online.*\.(js|ts|json|md|txt)$/.test(path)) {
      assert.ok(!readFileSync(path, 'utf8').includes(repository), `${path} names ${repository}`);
    }
  }
}

const TOOLS = {
  // The two ends of the range for React: npm takes the newest, Bun the oldest.
  npm: { host: 'node', runtime: process.execPath, react: '~19.3.0', add: ['install', '--no-audit', '--no-fund'], dev: '--save-dev', types: '@types/node', lock: 'package-lock.json' },
  bun: { host: 'bun', runtime: 'bun', react: '19.3.0', add: ['add'], dev: '--dev', types: '@types/bun', lock: 'bun.lock' },
};

for (const [tool, { host, runtime, react, add, dev, types, lock }] of Object.entries(TOOLS)) {
  if (wanted.length > 0 && !wanted.includes(tool)) continue;
  const dir = join(scratch, `project ${tool}`);
  const hostName = `@able.online/aluminium-${host}`;
  const cli = join(dir, 'node_modules', '.bin', `alu-${host}${windows ? (host === 'bun' ? '.exe' : '.cmd') : ''}`);
  const library = join(dir, 'node_modules', '@able.online', `aluminium-${host}-${key}`);
  const project = (at) => {
    mkdirSync(at, { recursive: true });
    writeFileSync(join(at, 'package.json'), '{ "name": "project", "private": true, "type": "module" }\n');
    writeFileSync(join(at, '.npmrc'), `registry=${registry}/\n`);
  };

  test(`${tool}: installs by name, with one library and nothing of others`, async () => {
    project(dir);
    asked.length = 0;
    await ok(dir, tool, [...add, '@able.online/aluminium@next', `${hostName}@next`, '@able.online/aluminium-react@next', `react@${react}`]);
    await ok(dir, tool, [...add, dev, 'typescript@7.0.2', '@types/react@~19.3.0', types]);
    if (!published) assert.ok(!asked.includes('aluminium'), `${tool} asked for the package of somebody else`);
    assert.ok(!existsSync(join(dir, 'node_modules', 'oxc-transform')), 'the compiler comes only when it is asked for');
    const ours = readdirSync(join(dir, 'node_modules', '@able.online')).sort();
    assert.deepEqual(ours, ['aluminium', `aluminium-${host}`, `aluminium-${host}-${key}`, 'aluminium-react']);
    for (const name of ours) assert.equal(JSON.parse(readFileSync(join(dir, 'node_modules', '@able.online', name, 'package.json'), 'utf8')).version, VERSION, name);
    const fetched = asked.filter((p) => p.startsWith('files/') && /-(darwin|linux|win32)-/.test(p));
    if (!published) assert.deepEqual([...new Set(fetched)], [`files/@able.online-aluminium-${host}-${key}-${VERSION}.tgz`]);
    const text = readFileSync(join(dir, lock), 'utf8');
    assert.ok(!/node_modules\/aluminium"|"aluminium"|\/aluminium\/-\//.test(text), `${lock} names the package of somebody else`);
    assert.ok(text.includes(VERSION));
    assert.ok(!existsSync(join(dir, 'node_modules', 'aluminium')));
    const installed = JSON.parse(readFileSync(join(dir, 'node_modules', 'react', 'package.json'), 'utf8')).version;
    assert.match(installed, tool === 'bun' ? /^19\.3\.0$/ : /^19\.3\.[1-9]/);
    assertAlone(dir);
  });

  test(`${tool}: each package has its papers`, () => {
    const at = (name, file) => readFileSync(join(dir, 'node_modules', '@able.online', name, file), 'utf8');
    for (const name of ['aluminium', `aluminium-${host}`, 'aluminium-react', `aluminium-${host}-${key}`]) {
      assert.match(at(name, 'LICENSE'), /MIT/, name);
      assert.ok(at(name, 'README.md').startsWith(`# @able.online/${name}`), name);
      const { repository: from, homepage, private: closed } = JSON.parse(at(name, 'package.json'));
      assert.ok(from?.url && homepage && !closed, name);
    }
    // What is compiled in, and what is copied: each with its licence.
    assert.match(at(`aluminium-${host}-${key}`, 'THIRD_PARTY_NOTICES.txt'), /Apache License/);
    assert.match(at('aluminium-react', 'THIRD_PARTY_NOTICES.md'), /Meta Platforms|Facebook/);
  });

  test(`${tool}: a signals app and a React app typecheck, and Node gets JavaScript`, async () => {
    writeFileSync(join(dir, 'app.ts'), SIGNALS);
    writeFileSync(join(dir, 'react.tsx'), REACT);
    writeFileSync(join(dir, 'clicks.ts'), CLICKS(hostName));
    writeFileSync(join(dir, 'tsconfig.json'), JSON.stringify(tsconfig(types.slice('@types/'.length))));
    await ok(dir, runtime, [join('node_modules', 'typescript', 'bin', 'tsc'), '-p', '.']);
    // It would find a mistake.
    writeFileSync(join(dir, 'wrong.ts'), "import { ui } from '@able.online/aluminium';\nui.Button({ label: 3 });\n");
    const { code, out } = await sh(dir, runtime, [join('node_modules', 'typescript', 'bin', 'tsc'), '-p', '.', '--noEmit']);
    rmSync(join(dir, 'wrong.ts'));
    assert.notEqual(code, 0);
    assert.match(out, /wrong\.ts.*TS2/);
  });

  test(`${tool}: both apps run and answer a click`, async () => {
    const say = async (app) => JSON.parse(await ok(dir, runtime, ['clicks.ts', app]));
    assert.deepEqual(await say('app.ts'), [['count is 0'], ['count is 1'], 0]);
    assert.deepEqual(await say(tool === 'bun' ? 'react.tsx' : join('out', 'react.js')), [['count is 0', 'twice is 0'], ['count is 1', 'twice is 2'], 0]);
  });

  if (host === 'node') {
    test(`${tool}: a .tsx file runs with the compiler that Node asks for`, async () => {
      const { code, out } = await sh(dir, runtime, ['clicks.ts', 'react.tsx']);
      assert.notEqual(code, 0);
      assert.ok(out.includes(`npm install --save-dev ${COMPILER}`), out);
      await ok(dir, 'npm', ['install', '--no-audit', '--no-fund', '--save-dev', COMPILER]);
      assert.deepEqual(JSON.parse(await ok(dir, runtime, ['clicks.ts', 'react.tsx'])), [['count is 0', 'twice is 0'], ['count is 1', 'twice is 2'], 0]);
    });
  }

  if (onScreen) {
    test(`${tool}: both apps open a real window, and end by themselves`, async () => {
      const file = join(library, HOSTS.find((h) => h.dir === `aluminium-${host}`).file(process.platform));
      assert.ok(!hasTestDriver(readFileSync(file)), `${file} has the test driver in it`);
      await Promise.all([['app.ts', 'Signals'], [tool === 'bun' ? 'react.tsx' : join('out', 'react.js'), 'React']].map(([app, title]) => opensWindow(app, title)));
    });
  }

  if (onScreen && windows) {
    test(`${tool}: winui stage fills the app's folder, and both apps open a window with it`, async () => {
      const folder = join(dir, 'winui');
      const refused = await sh(dir, cli, ['winui', 'stage']);
      assert.notEqual(refused.code, 0, refused.out);
      assert.match(refused.out, /--accept-microsoft-licence/);
      assert.ok(!existsSync(folder), 'nothing is there without consent');
      if (host === 'bun' && olderThan(await ok(dir, runtime, ['--version']), [1, 4])) {
        // The normal look runs there, and the message says what WinUI needs.
        const { code, out } = await sh(dir, cli, ['run', 'app.ts', '--winui']);
        assert.equal(code, 1, out);
        assert.match(out, /needs Bun 1\.4 or later, and this is Bun 1\..*bun upgrade/);
        return;
      }
      await ok(dir, cli, ['winui', 'stage', '--accept-microsoft-licence', '--languages', 'en-US'], 600_000);
      assert.ok(existsSync(join(folder, `win32-${process.arch}`, 'Microsoft.UI.Xaml.dll')), 'the runtime is there');
      for (const [app, title] of [['app.ts', 'Signals'], [tool === 'bun' ? 'react.tsx' : join('out', 'react.js'), 'React']]) {
        await opensWindow(app, title, { winui: true });
      }
      await opensWindow('app.ts', 'Signals'); // The folder alone changes nothing.
    });
  }

  /** `app` shows a window called `title` for the system, and then ends with 0; on Windows, with WinUI loaded or not. */
  async function opensWindow(app, title, { winui = false } = {}) {
    const script = join(dir, 'node_modules', '@able.online', `aluminium-${host}`, 'bin', `alu-${host}.js`);
    // The app closes its windows after this long, which ends it.
    const child = spawn(runtime, [script, 'run', app, ...(winui ? ['--winui'] : [])], { cwd: dir, env: { ...env, ALUMINIUM_SMOKE_MS: '12000' }, stdio: ['ignore', 'pipe', 'pipe'] });
    let out = '';
    for (const stream of [child.stdout, child.stderr]) stream.on('data', (text) => { out += text; });
    let code = null;
    const ended = new Promise((done) => child.on('close', (status, signal) => done(code = status ?? signal)));
    const late = setTimeout(() => child.kill('SIGKILL'), 60_000);
    let seen = [];
    try {
      while (code === null && !seen.includes(title)) {
        seen = await windowsOf(child.pid);
        await new Promise((done) => setTimeout(done, 200));
      }
      assert.ok(seen.includes(title), `no window "${title}" of ${child.pid}, but ${JSON.stringify(seen)}; it ended with ${code}\n${out}`);
      if (windows) assert.equal(await hasLoaded(child.pid, 'Microsoft.UI.Xaml.dll'), winui, `WinUI is ${winui ? 'not ' : ''}loaded\n${out}`);
      assert.equal(await ended, 0, out);
      assert.match(out, /ALUMINIUM_SMOKE_ELAPSED_MS=/, 'its own timer ended it');
      console.log(`  ${host} on ${key}: ${app}${winui ? ' --winui' : ''} showed ${JSON.stringify(seen)} and ended with 0`);
    } finally {
      clearTimeout(late);
      if (code === null) child.kill('SIGKILL');
      await ended;
    }
  }

  test(`${tool}: alu-${host} runs an app, says how it is used, and reloads one`, async () => {
    await ok(dir, cli, ['run', 'app.ts', '--headless']);
    const { code, out } = await sh(dir, cli, []);
    assert.equal(code, 2, out);
    assert.match(out, new RegExp(`usage: alu-${host} run`));
    await develops('app.ts', (event, data, line) => {
      if (event === 'status' && data.state === 'running') writeFileSync(join(dir, 'app.ts'), SIGNALS.replace('count is', 'now it is'));
      return line.includes('"applied"');
    });
  });

  // React's own part of dev mode is found by name: `react-refresh`, and what the app's `react` becomes.
  test(`${tool}: a React app reloads in dev mode, with the compiler`, async () => {
    const compiler = join(dir, 'node_modules', 'oxc-transform');
    if (!existsSync(compiler)) {
      await develops('react.tsx', (event, data, line) => line.includes(`${tool === 'bun' ? 'bun add --dev' : 'npm install --save-dev'} ${COMPILER}`));
      await ok(dir, tool, [...add, dev, COMPILER]);
    }
    let result;
    await develops('react.tsx', (event, data, line) => {
      if (event === 'status' && data.state === 'running') writeFileSync(join(dir, 'react.tsx'), REACT.replace('count is', 'now it is'));
      if (line.includes('"applied"')) result = data;
      return result !== undefined;
    });
    writeFileSync(join(dir, 'react.tsx'), REACT);
    assert.deepEqual([result.runtimeErrors, result.lost.remounted], [[], []], JSON.stringify(result));
  });

  // The README of the React package, to the letter: its files, its commands, its scripts.
  test(`${tool}: the first app of the README starts, and so does one of two files`, async () => {
    const readme = readFileSync(join(dir, 'node_modules', '@able.online', 'aluminium-react', 'README.md'), 'utf8').replace(/\r\n/g, '\n');
    const at = join(scratch, `readme ${tool}`);
    mkdirSync(at);
    writeFileSync(join(at, '.npmrc'), `registry=${registry}/\n`);
    const files = [...readme.matchAll(/`([\w.]+)`[^`\n]*(?:`[^`]+`)?:\n\n```\w+\n([^]*?)```/g)];
    assert.deepEqual(files.map((f) => f[1]), ['package.json', 'app.tsx', 'tsconfig.json']);
    for (const [, name, text] of files) writeFileSync(join(at, name), tool === 'bun' ? text.replaceAll('alu-node', 'alu-bun') : text);
    const installs = [...readme.matchAll(/^npm install (.*)$/gm)].map((m) => m[1]);
    assert.equal(installs.length, 2);
    for (const line of installs) {
      const words = line.split(' ').map((w) => (tool === 'bun' ? w.replace('aluminium-node', 'aluminium-bun').replace('--save-dev', '--dev') : w));
      await ok(at, tool, [add[0], ...words]);
    }
    const script = (name, ...more) => sh(at, tool, ['run', name, ...(more.length > 0 && tool === 'npm' ? ['--'] : []), ...more]);
    const fine = async () => {
      for (const [name, ...more] of [['check'], ['start', '--headless']]) {
        const { code, out } = await script(name, ...more);
        assert.equal(code, 0, `${name}: ${out}`);
        assert.ok(!/warning|error/i.test(out), out);
      }
    };
    await fine();
    writeFileSync(join(at, 'Row.tsx'), "import { Text } from '@able.online/aluminium-react';\nexport const Row = ({ n }: { n: number }) => <Text>row {n}</Text>;\n");
    const app = files[1][2].replace('\n\n', "\nimport { Row } from './Row.tsx';\n\n").replace('<Button', '<Row n={count} />\n      <Button');
    writeFileSync(join(at, 'app.tsx'), app);
    await fine();
  });

  /** Run `app` in dev mode until `until(event, data, line)` says so, of what it prints. */
  async function develops(app, until) {
    // Without the command's own wrapper, so that the end of it is the end.
    const script = join(dir, 'node_modules', '@able.online', `aluminium-${host}`, 'bin', `alu-${host}.js`);
    const child = spawn(runtime, [script, 'dev', '--headless', '--json', '--poll', '20', app], { cwd: dir, env, stdio: ['ignore', 'pipe', 'pipe'] });
    const ended = new Promise((done) => child.on('exit', done));
    const lines = [];
    const late = setTimeout(() => child.kill(), 60_000);
    let seen = false;
    try {
      child.stderr.on('data', (text) => lines.push(String(text)));
      for await (const line of createInterface({ input: child.stdout })) {
        lines.push(line);
        const { event, data } = JSON.parse(line);
        if ((seen = until(event, data, line))) break;
      }
      assert.ok(seen, `${app} in dev mode said only:\n${lines.join('\n')}`);
    } finally {
      clearTimeout(late);
      child.kill();
      await ended;
    }
  }

  test(`${tool}: without its library a host says which package is missing`, async () => {
    const bare = join(scratch, `project ${tool} without`);
    project(bare);
    writeFileSync(join(bare, 'app.ts'), SIGNALS);
    await ok(bare, tool, [...add, '--omit=optional', '@able.online/aluminium@next', `${hostName}@next`]);
    assert.ok(existsSync(library) && !existsSync(join(bare, 'node_modules', '@able.online', `aluminium-${host}-${key}`)));
    const { code, out } = await sh(bare, runtime, [join('node_modules', '@able.online', `aluminium-${host}`, 'bin', `alu-${host}.js`), 'run', 'app.ts', '--headless']);
    assert.notEqual(code, 0, out);
    assert.match(out, /is not installed, the package with/);
    assert.ok(out.includes(`${hostName}-${key}@${VERSION}`), out);
  });
}

await run();
server.close();
server.closeAllConnections();
