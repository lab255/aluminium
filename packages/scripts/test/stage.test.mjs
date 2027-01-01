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
import { OLDEST_BUN, OLDEST_MACOS, PLATFORMS, bunFault, cdylibName, currentPlatform, findNativeLibrary, loadFailure, notInstalled, oldestBun } from '../../aluminium-ts/host/platform.js';
import { OLDEST_MACOS as LINKED_FOR } from '../../../.github/scripts/macos-oldest.mjs';
import { bundled, noticesFault, notices } from '../notices.mjs';
import { HOSTS, JS_PACKAGES, atVersion, contentsFault, expectedManifests, hasTestDriver, platformManifest, publishOrder, releaseFault, sameText } from '../stage.mjs';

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
      assert.deepEqual(m.files, [m.main, 'README.md', 'LICENSE', 'THIRD_PARTY_NOTICES.txt']);
    }
  }
  assert.equal(platformManifest(HOSTS[1], PLATFORMS.find((p) => p.os === 'win32')).main, 'aluminium_capi.dll');
  assert.equal(platformManifest(HOSTS[0], PLATFORMS[0]).main, 'aluminium.node');
});

test('every file a package lists exists, and its bin and main are among them', () => {
  for (const dir of JS_PACKAGES) {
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

test('a version reaches every package of ours that a manifest names, and no other', () => {
  const node = JSON.parse(readFileSync(new URL('../../aluminium-node/package.json', import.meta.url), 'utf8'));
  const at = atVersion(node, '9.8.7-next.1');
  assert.equal(at.version, '9.8.7-next.1');
  assert.deepEqual(new Set([...Object.values(at.dependencies), ...Object.values(at.optionalDependencies)]), new Set(['9.8.7-next.1']));
  const react = JSON.parse(readFileSync(new URL('../../aluminium-react/package.json', import.meta.url), 'utf8'));
  const { peerDependencies, dependencies } = atVersion(react, '9.8.7');
  assert.equal(peerDependencies['@able.online/aluminium'], '9.8.7');
  assert.equal(peerDependencies.react, react.peerDependencies.react);
  assert.deepEqual(dependencies, react.dependencies);
});

test('a release has a version and a tag that go together', () => {
  assert.equal(releaseFault('0.1.0-next.1', 'next'), null);
  assert.equal(releaseFault('1.0.0', 'latest'), null);
  assert.match(releaseFault('0.1.0-next.1', 'latest'), /pre-release/);
  for (const version of [undefined, '', '1.0', 'v1.0.0', '01.0.0', '1.0.0-', '1.0.0-01', '1.0.0; x']) assert.match(releaseFault(version, 'next'), /is not a version/, version);
  for (const tag of [undefined, '', '1.0.0', 'a b']) assert.match(releaseFault('1.0.0', tag), /is not a tag/, tag);
});

test('a tarball has what its manifest names, one library at most, and nothing private', () => {
  const manifest = platformManifest(HOSTS[1], PLATFORMS.find((p) => p.os === 'win32'));
  const library = Buffer.from('MZ\0 C:\\Users\\runneradmin\\.cargo /Users/runner/.cargo /home/runner/.cargo');
  const whole = [['package.json', '{}'], ['aluminium_capi.dll', library], ['README.md', ''], ['LICENSE', ''], ['THIRD_PARTY_NOTICES.txt', '']].map(([path, bytes]) => [path, Buffer.from(bytes)]);
  const but = (path, text) => whole.map((file) => (file[0] === path ? [path, Buffer.from(text)] : file));
  const released = { released: true };
  assert.equal(contentsFault(manifest, whole, released), null);
  assert.match(contentsFault(manifest, [...whole, ['Microsoft.UI.Xaml.dll', library]]), /^Microsoft\.UI\.Xaml\.dll is in the package/);
  assert.match(contentsFault(manifest, whole.slice(0, -1)), /^THIRD_PARTY_NOTICES\.txt is not in/);
  assert.match(contentsFault(manifest, but('README.md', 'MZ\0')), /README\.md is not text/);
  for (const folder of ['/Users/somebody', '/home/somebody', 'C:\\Users\\somebody', 'D:/Users/somebody']) {
    const files = but('aluminium_capi.dll', `\0${folder}/.cargo`);
    assert.equal(contentsFault(manifest, files), null);
    assert.ok(contentsFault(manifest, files, released).includes(`names the folder ${folder}`), folder);
  }
  for (const secret of [`npm_${'a1'.repeat(18)}`, `ghp_${'a1'.repeat(18)}`, '-----BEGIN PRIVATE KEY-----']) {
    const fault = contentsFault(manifest, but('README.md', `a ${secret}`), released);
    assert.match(fault, /looks like a secret/);
    assert.ok(!fault.includes(secret));
  }
});

test('a package comes after those it depends on', () => {
  const manifests = expectedManifests().map(({ text }) => JSON.parse(text));
  const names = manifests.map((m) => m.name).sort(publishOrder);
  assert.equal(names.length, 16);
  for (const m of manifests) {
    for (const needs of Object.keys({ ...m.dependencies, ...m.peerDependencies, ...m.optionalDependencies }).filter((n) => names.includes(n))) {
      assert.ok(names.indexOf(needs) < names.indexOf(m.name), `${needs} before ${m.name}`);
    }
  }
});

test('the docs install the newest pre-release of our packages, and do not say that there is none', () => {
  const docs = ['packages/aluminium-ts/README.md', 'packages/aluminium-node/README.md', 'packages/aluminium-bun/README.md', 'packages/aluminium-react/README.md', 'docs/TYPESCRIPT.md', 'docs/REACT.md'];
  for (const doc of docs) {
    const text = readFileSync(new URL(`../../../${doc}`, import.meta.url), 'utf8');
    const ours = [...text.matchAll(/^(?:npm install|bun add) .*$/gm)].flatMap(([line]) => line.match(/@able\.online\/\S+/g) ?? []);
    assert.ok(ours.length >= 2, `${doc} installs ${ours.join(' ')}`);
    for (const name of ours) assert.match(name, /@next$/, doc); // Nobody knows what a plain name gives before there is a `latest`.
    assert.ok(!/not (?:on npm|published) yet/i.test(text), doc);
  }
});

test('an installed host without its library says why, and what to do', () => {
  const root = mkdtempSync(join(tmpdir(), 'alu-stage-'));
  checkouts.push(root);
  const dir = join(root, 'node_modules', '@able.online', 'aluminium-node');
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, 'package.json'), '{"version":"9.8.7"}');
  const scope = '@aluminium-test/none';
  assert.throws(
    () => findNativeLibrary({ env: 'ALU_FAKE_UNSET', scope, file: 'lib.bin', stem: 'fake_host', packageUrl: pathToFileURL(join(dir, 'index.js')).href }),
    (e) => e.message.includes(`${scope}-${currentPlatform().key}@9.8.7`) && e.message.includes('--omit=optional') && !e.message.includes('cargo build'),
  );
  const target = PLATFORMS.find((p) => p.key === 'linux-x64-gnu');
  assert.match(notInstalled({ scope, env: 'E', target, version: '1', musl: true }), /musl, such as Alpine/);
  assert.match(notInstalled({ scope, env: 'E', target: undefined, version: '1', platform: 'freebsd', arch: 'x64' }), /no library for freebsd-x64.*linux-x64-gnu/);
});

test('a Bun that is too old is told from one that is not, and the package says the same', () => {
  const { engines } = JSON.parse(readFileSync(new URL('../../aluminium-bun/package.json', import.meta.url), 'utf8'));
  assert.equal(engines.bun, `>=${OLDEST_BUN}`);
  const oldest = oldestBun('linux', 'arm64');
  assert.deepEqual([oldest, oldestBun('win32', 'x64'), oldestBun('darwin', 'arm64')], [OLDEST_BUN, OLDEST_BUN, OLDEST_BUN]);
  for (const version of [OLDEST_BUN, '1.3.4-canary.2', '1.3.10', '1.4.0', '1.10.0', '2.0.0']) assert.equal(bunFault(version, { oldest }), null, version);
  for (const version of ['0.9.9', '1.2.23', '1.3.3', '1.3.0-canary.9']) {
    assert.equal(bunFault(version, { oldest }), `Aluminium needs Bun 1.3.4 or later, and this is Bun ${version}: run \`bun upgrade\``);
  }
  const onArm = { oldest: oldestBun('win32', 'arm64') };
  assert.match(bunFault('1.3.14', onArm), /needs Bun 1\.4\.0 or later, and this is Bun 1\.3\.14: run/);
  assert.equal(bunFault('1.4.0', onArm), null);
});

test('the notices of a Windows library have those of the WebView2 loader, and only they', () => {
  // `cargo metadata` needs the crates of every system: where they are not all there, CI's stage step has them.
  const text = notices('aluminium-capi', 'x86_64-pc-windows-msvc');
  assert.equal(noticesFault(text, 'win32'), null);
  assert.match(text, /WebView2LoaderStatic\.lib of Microsoft\.Web\.WebView2 1\.0\.\d+\.\d+/);
  assert.match(text, /The name of Microsoft Corporation/);
  const mac = notices('aluminium-capi', 'aarch64-apple-darwin');
  assert.ok(!mac.includes('Microsoft.Web.WebView2'));
  assert.equal(noticesFault(mac, 'darwin'), null);
  assert.match(noticesFault(mac, 'win32'), /without webview2-sdk-LICENSE/);
});

test('the notices of alu are whole, with QuickJS and React', () => {
  const text = notices('alu', 'x86_64-pc-windows-msvc');
  assert.match(text, /QuickJS-ng \(MIT\)\n\nThe MIT License/);
  assert.match(text, /\nreact \(https:\/\/react\.dev\) \(MIT\)\nreact-reconciler \(MIT\)\nreact-refresh \(MIT\)\nscheduler \(MIT\)\n\nMIT License\n\nCopyright \(c\) Meta Platforms, Inc\. and affiliates\.\n[^-]*SOFTWARE\.\n/);
  assert.ok(!notices('aluminium-capi', 'x86_64-pc-windows-msvc').includes('react'));
});

test('a compiled library that nobody has looked at stops the notices', () => {
  const dir = mkdtempSync(join(tmpdir(), 'alu-stage-'));
  checkouts.push(dir);
  mkdirSync(join(dir, 'x64'));
  assert.equal(bundled('some-sys', dir, 'x86_64-pc-windows-msvc'), null);
  writeFileSync(join(dir, 'x64', 'WebView2LoaderStatic.lib'), 'another version');
  assert.throws(() => bundled('some-sys', dir, 'x86_64-pc-windows-msvc'), /some-sys has compiled libraries in its source \(x64\/WebView2LoaderStatic\.lib\)/);
  assert.throws(() => bundled('webview2-com-sys', dir, 'x86_64-pc-windows-msvc'), /is another one than/);
  assert.throws(() => bundled('webview2-com-sys', dir, 'i686-pc-windows-msvc'), /nobody has looked/);
});

test('a library that does not load keeps the reason', () => {
  const cause = new Error('the reason');
  const e = loadFailure(cause, '/a/lib.node', false);
  assert.match(e.message, /\/a\/lib\.node: the reason/);
  assert.equal(e.cause, cause);
});

test('a library that does not load on a macOS that is too old says which one it needs', () => {
  assert.equal(LINKED_FOR, `${OLDEST_MACOS}.0`);
  for (const dir of ['aluminium-node', 'aluminium-bun']) {
    assert.match(readFileSync(new URL(`../../${dir}/README.md`, import.meta.url), 'utf8'), new RegExp(`macOS ${OLDEST_MACOS} or later`), dir);
  }
  if (process.platform !== 'darwin') return;
  const says = (kernel) => loadFailure(new Error('the reason'), '/a/lib.node', false, kernel).message;
  assert.match(says('22.6.0'), /the reason\nAluminium needs macOS 14 or later/); // macOS 13
  assert.doesNotMatch(says('23.0.0'), /macOS/); // macOS 14
  assert.doesNotMatch(says('25.1.0'), /macOS/); // macOS 26
});

await run();
