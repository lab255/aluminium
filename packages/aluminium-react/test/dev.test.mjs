// Dev mode does not reload a React app yet, and says so.
import { spawn } from 'node:child_process';
import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { assert, HOST, test } from './kit.mjs';

const { devMode } = await import(`../../aluminium-${HOST}/dev.js`);
const { open } = await import(`../../aluminium-${HOST}/index.js`);
const packageDir = fileURLToPath(new URL('../', import.meta.url));

const REACT = `import { createElement } from 'react';
import { run, Text } from '@able.online/aluminium-react';

run({ title: 'React' }, createElement(Text, null, 'from React'));
`;
const SIGNALS = `import { run, Text } from '@able.online/aluminium';
run({ title: 'Signals' }, () => Text('from signals'));
`;
const SAYS = "dev mode does not reload React apps yet: start this one without 'dev'";

/** An app in a directory of its own, which has our packages. */
async function inProject(text, use) {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'react dev ')));
  try {
    mkdirSync(join(dir, 'node_modules/@able.online'), { recursive: true });
    const link = (name, to) => symlinkSync(to, join(dir, 'node_modules', name), 'junction');
    link('react', join(packageDir, 'node_modules/react'));
    link('@able.online/aluminium-react', packageDir);
    link('@able.online/aluminium', join(packageDir, '../aluminium-ts'));
    writeFileSync(join(dir, 'app.js'), text);
    await use(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test('dev mode does not start a React app, and says so in one line with its place', () =>
  inProject(REACT, async (dir) => {
    const cli = fileURLToPath(new URL(`../../aluminium-${HOST}/bin/alu-${HOST}.js`, import.meta.url));
    const child = spawn(process.execPath, [cli, 'dev', '--headless', '--poll', '20', join(dir, 'app.js')], { stdio: ['ignore', 'pipe', 'pipe'] });
    const ended = new Promise((done) => child.on('exit', done));
    let said = '';
    const until = async (text) => {
      for (const deadline = Date.now() + 20_000; !said.includes(text); await new Promise((r) => setTimeout(r, 10))) {
        assert.ok(Date.now() < deadline, `no ${JSON.stringify(text)} in time, after:\n${said}`);
      }
    };
    for (const out of [child.stdout, child.stderr]) out.setEncoding('utf8').on('data', (text) => (said += text));
    try {
      await until('>    4 | ');
      assert.match(said, /^app\.js:4:\d+: /);
      assert.equal(said.split('\n')[0].replace(/^app\.js:4:\d+: /, ''), SAYS);
      // It goes on as for any app that does not start.
      writeFileSync(join(dir, 'app.js'), SIGNALS);
      await until('what you save shows at once');
    } finally {
      child.kill();
      await ended;
    }
  }));

test('an app that becomes a React app in dev mode stays as it was', () =>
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
  }));
