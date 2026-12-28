// Saving must not take the keyboard from the editor (macOS, from an
// unsandboxed shell with a display): the gallery runs in dev mode, another app
// is in front with the keyboard, and through 20 saves it stays there.
//
// Run: node packages/aluminium-ts/test/dev-native-macos.mjs <command...>
// where the command is `target/debug/alu`, or node or bun and its `alu-*`
// script. packages/aluminium-{node,bun}/test/native-macos.test.mjs run it.

import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as sleep } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

const SAVES = 20;
const repo = fileURLToPath(new URL('../../../', import.meta.url));
const [command, ...rest] = process.argv.slice(2);
const exec = promisify(execFile);

/** The process whose app is in front: the one that has the keyboard. */
async function foreground(includeName = false) {
  const { stdout } = await exec('lsappinfo', ['front']);
  const asn = stdout.trim();
  const fields = includeName ? ['-only', 'name', '-only', 'pid'] : ['-only', 'pid'];
  const { stdout: info } = await exec('lsappinfo', ['info', ...fields, asn]);
  return { asn, info: info.trim(), pid: Number(/\bpid\s*=\s*(\d+)/.exec(info)?.[1]) };
}

async function front() {
  return (await foreground()).pid;
}

async function nameOf(pid) {
  const { stdout } = await exec('ps', ['-o', 'pid=,ppid=,comm=', '-p', String(pid)]).catch(() => ({ stdout: `${pid}, which ended` }));
  return stdout.trim();
}

// Include the launch chain on timeout without running extra commands while
// sampling the keyboard. Log executable names only, never other apps' arguments.
async function describeFront() {
  const { asn, info, pid } = await foreground(true);
  const chain = [];
  for (let current = pid; current > 0 && chain.length < 32;) {
    const row = await nameOf(current);
    chain.push(row);
    current = Number(row.split(/\s+/)[1]);
  }
  return [`front ${asn} ${info}`, ...chain].join('\n');
}

// Capture the launch state before the finally block stops either app.
async function probe() {
  console.error('test PID', process.pid, 'dev and editor PIDs', children.map(c => c.pid));
  console.error('lsappinfo pid lookup', await foreground().catch(error => error.message));
  console.error(await describeFront().catch(error => error.message));
  for (const [cmd, ...args] of [
    [join(process.env.RUNNER_TEMP, 'front')],
    ['ps', '-ax', '-o', 'pid=,ppid=,comm='],
    ['lsappinfo', 'list'],
  ]) {
    try {
      const { stdout } = await exec(cmd, args, { maxBuffer: 8 * 1024 * 1024, timeout: 10_000 });
      console.error(cmd, cmd === 'ps' ? stdout.split('\n').filter(s => /\/(node|bun)$/.test(s)).join('\n') : stdout);
    } catch (error) {
      console.error(error.message);
    }
  }
}

const children = [];
function start(...args) {
  const env = { ...process.env };
  delete env.ALUMINIUM_HEADLESS;
  const child = spawn(command, [...rest, ...args], { env, stdio: ['ignore', 'pipe', 'inherit'] });
  console.error(args[0], "pid", child.pid, "parent", process.pid);
  children.push(child);
  return child;
}

async function until(what, check, ms = 60_000) {
  const end = Date.now() + ms;
  while (!(await check())) {
    if (Date.now() >= end) {
      const [gallery, editor] = children;
      const apps = editor ? `dev pid ${gallery.pid}, editor pid ${editor.pid}` : `dev pid ${gallery.pid}`;
      const detail = await describeFront().catch(error => error.message);
      assert.fail(`waited too long for ${what} (${apps})\n${detail}`);
    }
    await sleep(20);
  }
}

// The gallery beside a `tests`, where it finds its fonts.
const root = mkdtempSync(join(tmpdir(), 'alu-dev-native-'));
try {
  mkdirSync(join(root, 'examples'));
  symlinkSync(join(repo, 'tests'), join(root, 'tests'));
  const app = join(root, 'examples', 'gallery.ts');
  copyFileSync(join(repo, 'examples', 'gallery.ts'), app);
  const text = readFileSync(app, 'utf8');

  const results = [];
  let running = false;
  const dev = start('dev', app, '--json', '--load-timeout', '30000');
  createInterface({ input: dev.stdout }).on('line', (line) => {
    const { event, data } = JSON.parse(line);
    if (event === 'status' && data.state === 'running') running = true;
    if (event === 'result') results.push(data);
  });
  await until('the gallery to run', () => running);
  // It comes to the front once, as it is launched: that has to be over. The
  // process is the command's, or one that it started.
  await until('the gallery to come to the front', async () => {
    const [pid, parent] = (await nameOf(await front())).split(/\s+/);
    return [pid, parent].includes(String(dev.pid));
  });

  const editor = start('run', join(repo, 'examples', 'todo.ts'));
  await until('the editor to come to the front', async () => (await front()) === editor.pid);
  // Neither moves by itself.
  await sleep(500);
  assert.equal(await front(), editor.pid);

  let looks = 0;
  const others = new Map();
  let saving = true;
  const watching = (async () => {
    while (saving) {
      const pid = await front();
      if (pid !== editor.pid && !others.has(pid)) others.set(pid, `${results.length} saves: ${await nameOf(pid)}`);
      looks++;
    }
  })();
  for (let i = 1; i <= SAVES; i++) {
    writeFileSync(`${app}.new`, `// save ${i}\n${text}`);
    renameSync(`${app}.new`, app);
    await until(`save ${i}`, () => results.length === i);
    const { outcome, runtimeErrors, lost } = results[i - 1];
    assert.deepEqual([outcome, runtimeErrors, lost.remounted], ['applied', [], []]);
  }
  await sleep(300);
  saving = false;
  await watching;
  assert.deepEqual([...others.values()], [], 'another app was in front');
  assert.ok(looks > SAVES, `looked only ${looks} times`);
  console.log(`dev-native: ok, ${SAVES} saves, the editor in front each of ${looks} times`);
} finally {
  await probe().catch(console.error);
  for (const child of children) child.kill();
  rmSync(root, { recursive: true, force: true });
}
