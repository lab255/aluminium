// `dev` with a React app. What a reload keeps is in refresh.test.mjs; here it is the
// command that runs one, and what it says where it cannot reload it.
import { spawn } from 'node:child_process';
import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { ALU, assert, devMode, openFile as open, test } from './kit.mjs';

const packageDir = fileURLToPath(new URL('../', import.meta.url));

/** Nothing tells the loader that this is React, so it is not compiled for a reload:
 *  as on a host that cannot do that. */
const REACT = `const { createElement } = await import(['re', 'act'].join(''));
const { run, Text } = await import(['@able.online', 'aluminium-re' + 'act'].join('/'));

run({ title: 'React' }, createElement(Text, null, 'from React'));
`;
const COUNTER = `import { createElement as h, useState } from 'react';
import { Button, run } from '@able.online/aluminium-react';

function Counter() {
  const [n] = useState(() => (console.log('new state'), 1));
  console.log('one ' + n);
  return h(Button, { label: 'n' });
}
run({ title: 'React' }, h(Counter));
`;
const SIGNALS = `import { run, Text } from '@able.online/aluminium';
run({ title: 'Signals' }, () => Text('from signals'));
`;
/** There `react` is the one of dev mode by whatever name it is asked for. */
const RELOADS = '`alu` can reload it';
const SAYS = "dev mode does not reload React apps here yet: start this one without 'dev'";

/** An app in a directory of its own, which has our packages. */
async function inProject(text, use) {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'react dev ')));
  try {
    mkdirSync(join(dir, 'node_modules/@able.online'), { recursive: true });
    const link = (name, to) => symlinkSync(to, join(dir, 'node_modules', name), 'junction');
    for (const name of ['react', 'oxc-transform']) link(name, join(packageDir, 'node_modules', name));
    link('@able.online/aluminium-react', packageDir);
    link('@able.online/aluminium', join(packageDir, '../aluminium-ts'));
    writeFileSync(join(dir, 'app.js'), text);
    await use(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/** Run `alu-node dev`, `alu-bun dev` or `alu dev` on the app in `dir`: `until(text)` waits for it to say that. */
async function command(dir, use) {
  const [program, ...first] = ALU;
  const child = spawn(program, [...first, 'dev', '--headless', '--poll', '20', join(dir, 'app.js')], { stdio: ['ignore', 'pipe', 'pipe'] });
  const ended = new Promise((done) => child.on('exit', done));
  const app = {
    said: '',
    async until(text) {
      for (const deadline = Date.now() + 20_000; !app.said.includes(text); await new Promise((r) => setTimeout(r, 10))) {
        assert.ok(Date.now() < deadline, `no ${JSON.stringify(text)} in time, after:\n${app.said}`);
      }
    },
    save: (text) => writeFileSync(join(dir, 'app.js'), text),
  };
  for (const out of [child.stdout, child.stderr]) out.setEncoding('utf8').on('data', (text) => (app.said += text));
  try {
    await use(app);
  } finally {
    child.kill();
    await ended;
  }
}

test('dev reloads a React app as it is saved, and shows where one throws as it renders', () =>
  inProject(COUNTER, (dir) =>
    command(dir, async (app) => {
      await app.until('what you save shows at once');
      await app.until('one 1');
      app.save(COUNTER.replace("console.log('one ' + n);", "throw new Error('no such thing');"));
      await app.until('app.js:6:');
      await app.until('no such thing');
      app.save(COUNTER.replace('one ', 'two '));
      await app.until('two 1');
      // Once for the window, and to see whether the saved ones can be shown: React tries what throws twice.
      assert.equal(app.said.split('\n').filter((line) => line === 'new state').length, 4, app.said);
    }),
  ));

test('where dev mode cannot reload a React app it does not start it, and says so in one line with its place', () =>
  inProject(REACT, (dir) =>
    command(dir, async (app) => {
      await app.until('>    4 | ');
      assert.match(app.said, /^app\.js:4:\d+: /);
      assert.equal(app.said.split('\n')[0].replace(/^app\.js:4:\d+: /, ''), SAYS);
      // It goes on as for any app that does not start.
      app.save(SIGNALS);
      await app.until('what you save shows at once');
    }),
  ), { except: { quickjs: RELOADS } });

test('an app that becomes one that dev mode cannot reload stays as it was', () =>
  inProject(SIGNALS, async (dir) => {
    const dev = devMode({});
    const client = dev.client();
    const session = await open(join(dir, 'app.js'), { dev });
    try {
      const { digest } = await client.status();
      const result = await client.apply({ id: 'react', base: digest, files: { 'app.js': REACT } });
      assert.deepEqual([result.outcome, result.version], ['failed', 0]);
      assert.deepEqual(result.errors.map((e) => [e.message, e.at.path, e.at.line]), [[SAYS, 'app.js', 4]]);
      await session.settle();
      assert.deepEqual(session.command({ cmd: 'dump' }).widgets.map((w) => w.text).filter(Boolean), ['from signals']);
    } finally {
      await session.close();
      client.close();
      dev.close();
    }
  }), { except: { quickjs: RELOADS } });

test('an app that only asks for React as it runs is reloaded by `alu`', () =>
  inProject(SIGNALS, async (dir) => {
    const dev = devMode({});
    const client = dev.client();
    const session = await open(join(dir, 'app.js'), { dev });
    try {
      for (const words of ['from React', 'from it again']) {
        const { digest } = await client.status();
        const result = await client.apply({ id: words, base: digest, files: { 'app.js': REACT.replace('from React', words) } });
        assert.deepEqual([result.outcome, result.runtimeErrors], ['applied', []]);
        await session.settle();
        assert.deepEqual(session.command({ cmd: 'dump' }).widgets.map((w) => w.text).filter(Boolean), [words]);
      }
    } finally {
      await session.close();
      client.close();
      dev.close();
    }
  }), { except: { node: 'it cannot', bun: 'it cannot' } });
