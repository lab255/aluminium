// The npm layout: the per-platform packages stay in sync with PLATFORMS, and
// a host finds the right native library. Runs under Node and Bun:
//   node packages/scripts/test/stage.test.mjs
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, utimesSync, writeFileSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { test, run } from '../../aluminium-ts/test/harness.mjs';
import { PLATFORMS, cdylibName, currentPlatform, findNativeLibrary } from '../../aluminium-ts/host/platform.js';
import { HOSTS, expectedManifests, hasTestDriver, platformManifest, sameText } from '../stage.mjs';

test('every committed npm manifest matches PLATFORMS (stage.mjs manifests --check)', () => {
  for (const { path, text } of expectedManifests()) {
    assert.ok(existsSync(path), `${path} is missing`);
    assert.ok(sameText(readFileSync(path, 'utf8'), text), `${path} is out of date`);
  }
});

test('a CRLF checkout of an up-to-date manifest is up to date; a changed one is not', () => {
  const text = '{\n  "name": "x"\n}\n';
  assert.ok(sameText(text.replace(/\n/g, '\r\n'), text));
  assert.ok(sameText(text, text));
  assert.ok(!sameText('{\r\n  "name": "y"\r\n}\r\n', text));
  assert.ok(!sameText(null, text));
});

test('each platform package is installable only where it runs and ships one library', () => {
  for (const host of HOSTS) {
    for (const platform of PLATFORMS) {
      const m = platformManifest(host, platform);
      assert.deepEqual(m.os, [platform.os]);
      assert.deepEqual(m.cpu, [platform.cpu]);
      assert.equal(m.libc?.[0], platform.os === 'linux' ? 'glibc' : undefined, m.name);
      assert.deepEqual(m.files, [m.main]);
    }
  }
  assert.equal(platformManifest(HOSTS[1], PLATFORMS.find((p) => p.os === 'win32')).main, 'aluminium_capi.dll');
  assert.equal(platformManifest(HOSTS[0], PLATFORMS[0]).main, 'aluminium.node');
});

test('every file a package lists exists, and its bin and main are among them', () => {
  for (const dir of ['aluminium-ts', ...HOSTS.map((h) => h.dir)]) {
    const root = new URL(`../../${dir}/`, import.meta.url);
    const pkg = JSON.parse(readFileSync(new URL('package.json', root), 'utf8'));
    for (const file of pkg.files) assert.ok(existsSync(new URL(file, root)), `${dir}: ${file} is listed but missing`);
    const shipped = new Set(pkg.files.map((f) => f.replace(/^\.\//, '')));
    for (const file of [pkg.main, ...Object.values(pkg.bin ?? {})]) {
      assert.ok(shipped.has(file.replace(/^\.\//, '')), `${dir}: ${file} is not in files`);
    }
  }
});

test('platform keys are unique and the current platform has a package', () => {
  assert.equal(new Set(PLATFORMS.map((p) => p.key)).size, PLATFORMS.length);
  assert.equal(new Set(PLATFORMS.map((p) => p.rust)).size, PLATFORMS.length);
  assert.ok(currentPlatform(), `no package for ${process.platform}-${process.arch}`);
});

const checkouts = [];
process.on('exit', () => checkouts.forEach((dir) => rmSync(dir, { recursive: true, force: true })));

function fakeCheckout() {
  const root = mkdtempSync(join(tmpdir(), 'alu-stage-'));
  checkouts.push(root);
  const pkg = join(root, 'packages', 'host');
  const key = currentPlatform().key;
  mkdirSync(join(pkg, 'npm', key), { recursive: true });
  mkdirSync(join(root, 'target', 'debug'), { recursive: true });
  return {
    packageUrl: pathToFileURL(join(pkg, 'index.js')).href,
    staged: join(pkg, 'npm', key, 'lib.bin'),
    built: join(root, 'target', 'debug', cdylibName('fake_host')),
    targetDir: join(root, 'target'),
  };
}

test('a library with the native test driver in it is not staged', () => {
  const target = join(fakeCheckout().targetDir);
  const library = join(target, 'debug', cdylibName(HOSTS[0].stem));
  const staged = HOSTS.map((host) => fileURLToPath(new URL(`../../${host.dir}/npm/${currentPlatform().key}/${host.file(currentPlatform().os)}`, import.meta.url)));
  const before = staged.map((file) => existsSync(file) && readFileSync(file));
  // What is there now, if anything was staged, has none.
  for (const bytes of before) assert.ok(!bytes || !hasTestDriver(bytes));
  writeFileSync(library, 'a library \0__driveNative\0 of our tests');
  const node = process.versions.bun ? 'node' : process.execPath;
  const { status, stderr } = spawnSync(node, [fileURLToPath(new URL('../stage.mjs', import.meta.url)), 'binaries'], {
    env: { ...process.env, CARGO_TARGET_DIR: target },
    encoding: 'utf8',
  });
  assert.notEqual(status, 0);
  assert.match(stderr, /has the native test driver in it/);
  staged.forEach((file, i) => assert.ok(before[i] ? before[i].equals(readFileSync(file)) : !existsSync(file), file));
});

function find(c) {
  const saved = process.env.CARGO_TARGET_DIR;
  process.env.CARGO_TARGET_DIR = c.targetDir;
  try {
    return findNativeLibrary({ env: 'ALU_FAKE_UNSET', scope: '@aluminium-test/none', file: 'lib.bin', stem: 'fake_host', packageUrl: c.packageUrl });
  } finally {
    if (saved === undefined) delete process.env.CARGO_TARGET_DIR;
    else process.env.CARGO_TARGET_DIR = saved;
  }
}

test('a fresh cargo build wins over an older staged library', () => {
  const c = fakeCheckout();
  writeFileSync(c.staged, 'staged');
  writeFileSync(c.built, 'built');
  utimesSync(c.staged, new Date(1_000_000), new Date(1_000_000));
  assert.equal(find(c), c.built);
});

test('a freshly staged library wins over an older cargo build', () => {
  const c = fakeCheckout();
  writeFileSync(c.staged, 'staged');
  writeFileSync(c.built, 'built');
  utimesSync(c.built, new Date(1_000_000), new Date(1_000_000));
  assert.equal(find(c), c.staged);
});

test('with nothing built the error names every place it looked', () => {
  const c = fakeCheckout();
  assert.throws(() => find(c), (e) => e.message.includes(c.staged) && e.message.includes(c.built) && e.message.includes('cargo build -p fake-host'));
});

await run();
