// A Bun before the oldest one that the package is for is refused, with both
// versions, before the library is looked for: by the command, and in a program
// that calls `run` or `open` itself. This Bun says that it is an old one, and
// the library's name leads nowhere, which would be the error otherwise.
// Run: bun packages/aluminium-bun/test/oldest.test.mjs
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { oldestBun } from '../../aluminium-ts/host/platform.js';
import { run, test } from '../../aluminium-ts/test/harness.mjs';

const dir = mkdtempSync(join(tmpdir(), 'alu-oldest-'));
process.on('exit', () => rmSync(dir, { recursive: true, force: true }));
const file = (name, text) => (writeFileSync(join(dir, name), text), join(dir, name));
const old = (version) => file(`bun-${version}.mjs`, `Object.defineProperty(process, 'versions', { value: { ...process.versions, bun: '${version}' } });`);
const app = file('app.ts', "import { run, ui } from '@able.online/aluminium';\nrun({ title: 'Old' }, () => ui.Page({}));\n");
const index = JSON.stringify(new URL('../index.js', import.meta.url).href);
const program = (call) => file(`${call}.mjs`, `import { ${call} } from ${index};\nconst it = await ${call}(${JSON.stringify(app)}, { headless: true });\nprocess.exitCode = it;\n`);
const command = fileURLToPath(new URL('../bin/alu-bun.js', import.meta.url));

const start = (version, ...args) => {
  const { status, stderr } = spawnSync(process.execPath, ['--preload', old(version), ...args], {
    encoding: 'utf8',
    timeout: 60_000,
    env: { ...process.env, ALUMINIUM_CAPI_LIB: join(dir, 'no library') },
  });
  return { status, stderr };
};
const REFUSED = `Aluminium needs Bun ${oldestBun()} or later, and this is Bun 1.3.3: run \`bun upgrade\``;
const WAYS = {
  'alu-bun run': [command, 'run', app, '--headless'],
  'alu-bun dev': [command, 'dev', '--headless', app],
  'run() in a program': [program('run')],
  'open() in a program': [program('open')],
};
// On another system this command ends before it needs the library.
if (process.platform === 'win32') WAYS['alu-bun winui stage'] = [command, 'winui', 'stage', '--accept-microsoft-licence', join(dir, 'runtime')];

for (const [way, args] of Object.entries(WAYS)) {
  test(`${way}: an old Bun is refused before the library is looked for`, () => {
    const { status, stderr } = start('1.3.3', ...args);
    assert.equal(status, 1, stderr);
    assert.ok(stderr.includes(REFUSED), stderr);
    assert.ok(!stderr.includes('no library'), stderr);
    // The oldest one gets to the library.
    const oldest = start(oldestBun(), ...args);
    assert.equal(oldest.status, 1, oldest.stderr);
    assert.ok(oldest.stderr.includes('no library') && !oldest.stderr.includes('needs Bun'), oldest.stderr);
  });
}

await run();
