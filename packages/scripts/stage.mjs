#!/usr/bin/env node
// Lay out the per-platform npm packages that carry Aluminium's prebuilt
// native libraries.
//
// Each host package (`@able.online/aluminium-node`, `@able.online/aluminium-bun`) depends optionally
// on one package per platform in host/platform.js's PLATFORMS table, kept
// under `packages/<host>/npm/<key>/`. Its package.json is committed (npm
// installs only the package whose `os`, `cpu` and `libc` match); the
// library itself is copied in from Cargo's output before packing.
//
//   node packages/scripts/stage.mjs manifests [--check]
//       Write every npm/<key>/package.json, and our packages' versions of each
//       other, from PLATFORMS and the version in aluminium-ts/package.json; or
//       with --check fail if any differs.
//   node packages/scripts/stage.mjs binaries [--profile debug|release]
//                                            [--target <rust triple>]
//       Copy this platform's built libraries (aluminium_node as
//       aluminium.node, aluminium_capi) into npm/<key>/ and confirm with
//       `npm pack --dry-run` that each package would ship its library. The
//       README, the licence and the notices of what is in it are written there
//       too. Prints the staged directories.
//   node packages/scripts/stage.mjs pack <dir> [--version V] [--public]
//       Write the tarballs of the JavaScript packages, and of every platform
//       package that has its library, into <dir>. They are made from copies:
//       the version, and with --public that npm would publish them, are in the
//       tarballs only.
//   node packages/scripts/stage.mjs release <dir> --version V --tag T
//       The same for a release: every platform has to be there, and
//       <dir>/release.json says what was packed, in the order to publish it.

import { copyFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { execFile } from 'node:child_process';
import { createHash } from 'node:crypto';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { PLATFORMS, cdylibName, currentPlatform } from '../aluminium-ts/host/platform.js';
import { notices, noticesFault } from './notices.mjs';

const packagesDir = join(dirname(fileURLToPath(import.meta.url)), '..');

/** The hosts, with the library each platform package ships. */
export const HOSTS = [
  {
    dir: 'aluminium-node',
    stem: 'aluminium_node',
    file: () => 'aluminium.node',
    what: 'Node-API addon',
  },
  {
    dir: 'aluminium-bun',
    stem: 'aluminium_capi',
    file: (os) => cdylibName('aluminium_capi', os),
    what: 'C ABI library for bun:ffi',
  },
];

/** The packages without a library: their version is the first one's. */
export const JS_PACKAGES = ['aluminium-ts', ...HOSTS.map((h) => h.dir), 'aluminium-react'];

/** What a platform package has beside its package.json and its library. */
const PAPERS = ['README.md', 'LICENSE', 'THIRD_PARTY_NOTICES.txt'];

function readJson(path) {
  return JSON.parse(readFileSync(path, 'utf8'));
}

const json = (value) => `${JSON.stringify(value, null, 2)}\n`;

/** The package.json of `host`'s package for `platform`. */
export function platformManifest(host, platform) {
  const parent = readJson(join(packagesDir, host.dir, 'package.json'));
  const file = host.file(platform.os);
  const manifest = {
    name: `${parent.name}-${platform.key}`,
    version: parent.version,
    private: parent.private,
    description: `The ${host.what} of ${parent.name} for ${platform.key} (${platform.rust})`,
    license: parent.license,
    homepage: parent.homepage,
    bugs: parent.bugs,
    repository: { ...parent.repository, directory: `packages/${host.dir}/npm/${platform.key}` },
    os: [platform.os],
    cpu: [platform.cpu],
  };
  if (platform.libc) manifest.libc = [platform.libc];
  manifest.main = file;
  manifest.files = [file, ...PAPERS];
  if (manifest.private === undefined) delete manifest.private;
  return manifest;
}

/** `manifest` with `version` for it and for every package of ours that it names. */
export function atVersion(manifest, version) {
  const ours = new Set(JS_PACKAGES.map((dir) => readJson(join(packagesDir, dir, 'package.json')).name));
  for (const host of HOSTS) for (const p of PLATFORMS) ours.add(`${readJson(join(packagesDir, host.dir, 'package.json')).name}-${p.key}`);
  const result = { ...manifest, version };
  for (const kind of ['dependencies', 'peerDependencies', 'optionalDependencies']) {
    if (manifest[kind]) result[kind] = Object.fromEntries(Object.entries(manifest[kind]).map(([name, range]) => [name, ours.has(name) ? version : range]));
  }
  return result;
}

/** Every file `manifests` owns, with its expected contents. */
export function expectedManifests() {
  const files = [];
  const { version } = readJson(join(packagesDir, JS_PACKAGES[0], 'package.json'));
  for (const dir of JS_PACKAGES) {
    const path = join(packagesDir, dir, 'package.json');
    const manifest = readJson(path);
    const host = HOSTS.find((h) => h.dir === dir);
    if (host) manifest.optionalDependencies = Object.fromEntries(PLATFORMS.map((p) => [`${manifest.name}-${p.key}`, version]));
    files.push({ path, text: json(atVersion(manifest, version)) });
  }
  for (const host of HOSTS) {
    for (const platform of PLATFORMS) {
      files.push({
        path: join(packagesDir, host.dir, 'npm', platform.key, 'package.json'),
        text: json({ ...platformManifest(host, platform), version }),
      });
    }
  }
  return files;
}

/**
 * Whether a file on disk says `expected`, ignoring line endings: a Windows
 * checkout (core.autocrlf) has CRLF where the generator writes LF.
 */
export function sameText(current, expected) {
  return current !== null && current.replace(/\r\n/g, '\n') === expected;
}

function manifests(check) {
  const stale = [];
  for (const { path, text } of expectedManifests()) {
    const current = existsSync(path) ? readFileSync(path, 'utf8') : null;
    if (sameText(current, text)) continue;
    if (check) {
      stale.push(path);
    } else {
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, text);
      console.log(`wrote ${path}`);
    }
  }
  if (stale.length) {
    console.error(`out of date with PLATFORMS (run: node packages/scripts/stage.mjs manifests):\n  ${stale.join('\n  ')}`);
    process.exitCode = 1;
  }
}

function option(args, name, fallback) {
  const at = args.indexOf(name);
  return at >= 0 ? args[at + 1] : fallback;
}

/** What a library built with the `native-driver` feature holds: it is for our own tests. */
const TEST_DRIVER = '__driveNative';

/** Whether the library `bytes` has the native test driver in it. */
export const hasTestDriver = (bytes) => bytes.includes(TEST_DRIVER);

async function binaries(args) {
  const profile = option(args, '--profile', 'debug');
  const triple = option(args, '--target');
  const platform = triple ? PLATFORMS.find((p) => p.rust === triple) : currentPlatform();
  if (!platform) throw new Error(`no package for ${triple ?? `${process.platform}-${process.arch}`}`);
  const targetDir = process.env.CARGO_TARGET_DIR || join(packagesDir, '..', 'target');
  const built = join(targetDir, ...(triple ? [triple] : []), profile);
  for (const host of HOSTS) {
    const source = join(built, cdylibName(host.stem, platform.os));
    if (!existsSync(source)) throw new Error(`${source} is missing; build it with cargo build -p ${host.stem.replace('_', '-')}`);
    if (hasTestDriver(readFileSync(source))) throw new Error(`${source} has the native test driver in it; build it without the native-driver feature`);
    const dir = join(packagesDir, host.dir, 'npm', platform.key);
    const file = host.file(platform.os);
    copyFileSync(source, join(dir, file));
    copyFileSync(join(packagesDir, '..', 'LICENSE'), join(dir, 'LICENSE'));
    writeFileSync(join(dir, 'README.md'), platformReadme(host, platform));
    writeFileSync(join(dir, 'THIRD_PARTY_NOTICES.txt'), notices(host.stem.replace('_', '-'), platform.rust));
    const pack = await npmPack(dir, ['--dry-run']);
    const paths = pack.files.map((f) => f.path).sort();
    for (const wanted of [file, ...PAPERS]) {
      if (!paths.includes(wanted)) throw new Error(`npm pack in ${dir} leaves out ${wanted}: ${paths.join(', ')}`);
    }
    console.log(`${dir}: ${pack.name}@${pack.version} ${paths.join(' ')} (${pack.unpackedSize} bytes)`);
  }
}

function platformReadme(host, platform) {
  const { name } = readJson(join(packagesDir, host.dir, 'package.json'));
  return `# ${name}-${platform.key}

The ${host.what} of [${name}](https://www.npmjs.com/package/${name}) for
\`${platform.key}\` (\`${platform.rust}\`).

npm installs this package by itself, as an optional dependency of
\`${name}\`, on the systems it is for. There is no reason to depend on it
directly.

MIT licence. The code of other projects that is compiled into the library is
listed in \`THIRD_PARTY_NOTICES.txt\`.
`;
}

/** A home folder, by whose it is: only that of GitHub's runners is nobody's. */
const HOME = /(?:\/Users\/|\/home\/|[a-z]:[\\/]Users[\\/])([\w.-]+)/gi;
const RUNNERS = ['runner', 'runneradmin'];
const SECRET = /\b(?:npm_|gh[pousr]_|github_pat_)\w{30}|-----BEGIN [A-Z ]*PRIVATE KEY-----/;

/**
 * Why a tarball with `files`, as `[path, bytes]`, is not what `manifest` says,
 * or null. It has the files that are named there and no other, and one of them
 * at most is not text: our library. So nothing of Microsoft's runtime is in it.
 * In a `released` one there is also no folder of a person, and no secret.
 */
export function contentsFault(manifest, files, { released = false } = {}) {
  const wanted = new Set(['package.json', ...manifest.files]);
  const library = manifest.os ? manifest.main : null;
  for (const [path, bytes] of files) {
    if (!wanted.delete(path)) return `${path} is in the package and not in its files`;
    if (path !== library && bytes.includes(0)) return `${path} is not text`;
    if (!released) continue;
    const text = bytes.toString('latin1');
    for (const [folder, whose] of text.matchAll(HOME)) {
      if (!RUNNERS.includes(whose.toLowerCase())) return `${path} names the folder ${folder}`;
    }
    if (SECRET.test(text)) return `${path} has what looks like a secret`; // Which is not said in a log.
  }
  return wanted.size > 0 ? `${[...wanted].join(', ')} is not in the package` : null;
}

/** A cache of npm's own for this run: packing needs nothing of the user's. */
let npmCache = null;

/** `npm pack` in `dir`: what it says of the tarball. */
async function npmPack(dir, args) {
  if (!npmCache) {
    npmCache = mkdtempSync(join(tmpdir(), 'alu-npm-'));
    process.on('exit', () => rmSync(npmCache, { recursive: true, force: true }));
  }
  const windows = process.platform === 'win32';
  const { stdout } = await promisify(execFile)(windows ? 'npm.cmd' : 'npm', ['pack', '--json', '--ignore-scripts', ...args.map((a) => (windows ? `"${a}"` : a))], {
    cwd: dir,
    encoding: 'utf8',
    shell: windows,
    env: { ...process.env, npm_config_update_notifier: 'false', npm_config_offline: 'true', npm_config_cache: npmCache },
  });
  return Object.values(JSON.parse(stdout))[0];
}

/** Write the tarballs of what is staged into `out`; resolves to `{ name, version, file, size, unpackedSize }` of each. */
export async function pack(out, { version, open = false, released = false } = {}) {
  const scratch = mkdtempSync(join(tmpdir(), 'alu-pack-'));
  mkdirSync(out, { recursive: true });
  try {
    const platforms = HOSTS.flatMap((host) => PLATFORMS.filter((p) => existsSync(join(packagesDir, host.dir, 'npm', p.key, host.file(p.os)))).map((p) => `${host.dir}/npm/${p.key}`));
    // At the same time: a library takes long to compress.
    return await Promise.all([...JS_PACKAGES, ...platforms].map(async (dir) => {
      const from = join(packagesDir, dir);
      const given = readJson(join(from, 'package.json'));
      const to = join(scratch, dir.replace(/\W/g, '-'));
      for (const file of given.files) {
        if (!existsSync(join(from, file))) throw new Error(`${dir}: ${file} is in its files and is not there`);
        cpSync(join(from, file), join(to, file), { recursive: true });
      }
      if (given.os) {
        const fault = noticesFault(readFileSync(join(from, 'THIRD_PARTY_NOTICES.txt'), 'utf8'), given.os[0]);
        if (fault) throw new Error(`${given.name}: ${fault}`);
      }
      const manifest = atVersion(given, version ?? given.version);
      // Neither means anything outside this repository.
      delete manifest.scripts;
      delete manifest.devDependencies;
      if (open) {
        delete manifest.private;
        manifest.publishConfig = { access: 'public' };
      }
      writeFileSync(join(to, 'package.json'), json(manifest));
      const { name, version: packed, filename, size, unpackedSize, files } = await npmPack(to, ['--pack-destination', resolve(out)]);
      const fault = contentsFault(manifest, files.map(({ path }) => [path, readFileSync(join(to, path))]), { released });
      if (fault) throw new Error(`${name}: ${fault}`);
      // npm has said "@scope/name-1.tgz" for the file scope-name-1.tgz.
      return { name, version: packed, file: join(resolve(out), filename.replace(/^@/, '').replace('/', '-')), size, unpackedSize };
    }));
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

/** Why `version` cannot be released under `tag`, or null. */
export function releaseFault(version, tag) {
  const found = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(-(?:0|[1-9]\d*|\d*[a-z-][\da-z-]*)(?:\.(?:0|[1-9]\d*|\d*[a-z-][\da-z-]*))*)?$/i.exec(version ?? '');
  if (!found) return `'${version}' is not a version such as 0.1.0 or 0.1.0-next.1`;
  if (!/^[a-z][a-z-]*$/.test(tag ?? '')) return `'${tag}' is not a tag such as next or latest`;
  if (found[4] && tag === 'latest') return `${version} is a pre-release: npm install would give it to everybody under the tag latest`;
  return null;
}

/** Whether npm has to have the package `a` before `b`, as a number for `sort`: what others depend on comes first. */
export function publishOrder(a, b) {
  const rank = (name) => (PLATFORMS.some((p) => name.endsWith(`-${p.key}`)) ? 0 : name.endsWith('/aluminium') ? 1 : 2);
  return rank(a) - rank(b) || a.localeCompare(b);
}

async function release(out, version, tag) {
  const fault = releaseFault(version, tag);
  if (fault) throw new Error(fault);
  const packed = await pack(out, { version, open: true, released: true });
  const names = new Set(packed.map((p) => p.name));
  const missing = expectedManifests().map(({ text }) => JSON.parse(text).name).filter((name) => !names.has(name));
  if (missing.length) throw new Error(`these have no library staged: ${missing.join(', ')}`);
  const packages = packed.sort((a, b) => publishOrder(a.name, b.name)).map(({ name, file, size, unpackedSize }) => ({
    name,
    file: basename(file),
    integrity: `sha512-${createHash('sha512').update(readFileSync(file)).digest('base64')}`,
    size,
    unpackedSize,
  }));
  writeFileSync(join(out, 'release.json'), json({ version, tag, commit: process.env.GITHUB_SHA, packages }));
  return packed;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const [command, ...args] = process.argv.slice(2);
  if (command === 'manifests') manifests(args.includes('--check'));
  else if (command === 'binaries') await binaries(args);
  else if (['pack', 'release'].includes(command) && args[0] && !args[0].startsWith('-')) {
    const version = option(args, '--version');
    const packed = command === 'pack' ? pack(args[0], { version, open: args.includes('--public') }) : release(args[0], version, option(args, '--tag'));
    for (const p of await packed) {
      console.log(`${p.name}@${p.version} ${(p.size / 1e6).toFixed(2)} MB packed, ${(p.unpackedSize / 1e6).toFixed(2)} MB unpacked`);
    }
  } else {
    console.error('usage: stage.mjs manifests [--check] | binaries [--profile P] [--target TRIPLE] | pack <dir> [--version V] [--public] | release <dir> --version V --tag T');
    process.exitCode = 2;
  }
}
