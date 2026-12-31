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
//       Write every npm/<key>/package.json and the hosts' optionalDependencies
//       from PLATFORMS, or with --check fail if any differs.
//   node packages/scripts/stage.mjs binaries [--profile debug|release]
//                                            [--target <rust triple>]
//       Copy this platform's built libraries (aluminium_node as
//       aluminium.node, aluminium_capi) into npm/<key>/ and confirm with
//       `npm pack --dry-run` that each package would ship its library.
//       Prints the staged directories.

import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { PLATFORMS, cdylibName, currentPlatform } from '../aluminium-ts/host/platform.js';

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
    os: [platform.os],
    cpu: [platform.cpu],
  };
  if (platform.libc) manifest.libc = [platform.libc];
  manifest.main = file;
  manifest.files = [file];
  if (manifest.private === undefined) delete manifest.private;
  return manifest;
}

/** The optionalDependencies `host`'s package.json should list. */
export function optionalDependencies(host) {
  const parent = readJson(join(packagesDir, host.dir, 'package.json'));
  return Object.fromEntries(PLATFORMS.map((p) => [`${parent.name}-${p.key}`, parent.version]));
}

/** Every file `manifests` owns, with its expected contents. */
export function expectedManifests() {
  const files = [];
  for (const host of HOSTS) {
    for (const platform of PLATFORMS) {
      files.push({
        path: join(packagesDir, host.dir, 'npm', platform.key, 'package.json'),
        text: json(platformManifest(host, platform)),
      });
    }
    const parentPath = join(packagesDir, host.dir, 'package.json');
    const parent = readJson(parentPath);
    files.push({ path: parentPath, text: json({ ...parent, optionalDependencies: optionalDependencies(host) }) });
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

function binaries(args) {
  const profile = option(args, '--profile', 'debug');
  const triple = option(args, '--target');
  const platform = triple ? PLATFORMS.find((p) => p.rust === triple) : currentPlatform();
  if (!platform) throw new Error(`no package for ${triple ?? `${process.platform}-${process.arch}`}`);
  const targetDir = process.env.CARGO_TARGET_DIR || join(packagesDir, '..', 'target');
  const built = join(targetDir, ...(triple ? [triple] : []), profile);
  const npm = process.platform === 'win32' ? 'npm.cmd' : 'npm';
  for (const host of HOSTS) {
    const source = join(built, cdylibName(host.stem, platform.os));
    if (!existsSync(source)) throw new Error(`${source} is missing; build it with cargo build -p ${host.stem.replace('_', '-')}`);
    if (hasTestDriver(readFileSync(source))) throw new Error(`${source} has the native test driver in it; build it without the native-driver feature`);
    const dir = join(packagesDir, host.dir, 'npm', platform.key);
    const file = host.file(platform.os);
    copyFileSync(source, join(dir, file));
    const [pack] = JSON.parse(
      execFileSync(npm, ['pack', '--dry-run', '--json', '--ignore-scripts'], {
        cwd: dir,
        encoding: 'utf8',
        shell: process.platform === 'win32',
        env: { ...process.env, npm_config_update_notifier: 'false', npm_config_offline: 'true' },
      }),
    );
    const paths = pack.files.map((f) => f.path).sort();
    if (!paths.includes(file)) throw new Error(`npm pack in ${dir} leaves out ${file}: ${paths.join(', ')}`);
    console.log(`${dir}: ${pack.name}@${pack.version} ${paths.join(' ')} (${pack.unpackedSize} bytes)`);
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const [command, ...args] = process.argv.slice(2);
  if (command === 'manifests') manifests(args.includes('--check'));
  else if (command === 'binaries') binaries(args);
  else {
    console.error('usage: stage.mjs manifests [--check] | binaries [--profile P] [--target TRIPLE]');
    process.exitCode = 2;
  }
}
