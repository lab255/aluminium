// Where a host finds its native library: the platform table shared by the
// Node and Bun packages and by the staging script (packages/scripts).
//
// Each host package lists one optional dependency per platform
// (`@able.online/aluminium-node-<key>`, `@able.online/aluminium-bun-<key>`) holding that
// platform's prebuilt library; npm installs only the one whose `os` and
// `cpu` match. Inside the repository the hosts fall back to a binary staged
// in their own `npm/<key>/` directory or Cargo's `target/` build, the newest.

import { existsSync, readFileSync, statSync } from 'node:fs';
import { createRequire } from 'node:module';
import { release } from 'node:os';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

/** Every platform with a package, by key. `rust` is Cargo's target triple. */
export const PLATFORMS = [
  { key: 'darwin-arm64', os: 'darwin', cpu: 'arm64', rust: 'aarch64-apple-darwin' },
  { key: 'darwin-x64', os: 'darwin', cpu: 'x64', rust: 'x86_64-apple-darwin' },
  { key: 'linux-x64-gnu', os: 'linux', cpu: 'x64', libc: 'glibc', rust: 'x86_64-unknown-linux-gnu' },
  { key: 'linux-arm64-gnu', os: 'linux', cpu: 'arm64', libc: 'glibc', rust: 'aarch64-unknown-linux-gnu' },
  { key: 'win32-x64-msvc', os: 'win32', cpu: 'x64', rust: 'x86_64-pc-windows-msvc' },
  { key: 'win32-arm64-msvc', os: 'win32', cpu: 'arm64', rust: 'aarch64-pc-windows-msvc' },
];

/** The platform this process runs on, or `undefined` if none matches. */
export function currentPlatform(platform = process.platform, arch = process.arch) {
  return PLATFORMS.find((p) => p.os === platform && p.cpu === arch);
}

/** Whether this Linux has musl for its C library, as Alpine does: its `ldd` says so. */
export function hasMusl(ldd = '/usr/bin/ldd') {
  if (process.platform !== 'linux') return false;
  try {
    return readFileSync(ldd, 'latin1').includes('musl');
  } catch {
    return false;
  }
}

/** The file name Cargo gives a `cdylib` named `stem` on `os`. */
export function cdylibName(stem, os = process.platform) {
  if (os === 'win32') return `${stem}.dll`;
  if (os === 'darwin') return `lib${stem}.dylib`;
  return `lib${stem}.so`;
}

/**
 * Find a host's native library.
 *
 * - `env`: an environment variable naming the file, checked first;
 * - `scope`: the per-platform package prefix (`@able.online/aluminium-node`);
 * - `file`: the library's name inside that package (and in `npm/<key>/`);
 * - `stem`: the Cargo crate's library name, for the `target/` fallback;
 * - `packageUrl`: the host package's `import.meta.url` base.
 *
 * Returns the path. Without a library it throws: in an installed package with
 * what to do, in a checkout with every place it looked.
 */
export function findNativeLibrary({ env, scope, file, stem, packageUrl }) {
  const tried = [];
  const fromEnv = process.env[env];
  if (fromEnv) {
    if (existsSync(fromEnv)) return fromEnv;
    throw new Error(`${env} names ${fromEnv}, which does not exist`);
  }
  const target = currentPlatform();
  const packageDir = fileURLToPath(new URL('.', packageUrl));
  if (target) {
    const name = `${scope}-${target.key}`;
    try {
      return createRequire(packageUrl).resolve(`${name}/${file}`);
    } catch {
      tried.push(`the ${name} package`);
    }
  } else {
    tried.push(`a prebuilt package (none for ${process.platform}-${process.arch})`);
  }
  if (/[\\/]node_modules[\\/]/.test(packageDir)) {
    throw new Error(notInstalled({ scope, env, target, version: versionIn(packageDir), musl: hasMusl() }));
  }
  // A checkout of the repository: a library staged in npm/<key>/ by
  // packages/scripts/stage.mjs, or Cargo's own output, whichever is newest
  // (so a stale staged copy never shadows a fresh `cargo build`).
  const targetDir = process.env.CARGO_TARGET_DIR || join(packageDir, '..', '..', 'target');
  const staged = target ? [join(packageDir, 'npm', target.key, file)] : [];
  const builds = [...staged, ...['debug', 'release'].map((profile) => join(targetDir, profile, cdylibName(stem)))]
    .filter((path) => {
      tried.push(path);
      return existsSync(path);
    })
    .sort((a, b) => statSync(b).mtimeMs - statSync(a).mtimeMs);
  if (builds.length) return builds[0];
  throw new Error(
    `cannot find the Aluminium native library for ${process.platform}-${process.arch}. Looked for:\n  ${tried.join('\n  ')}\n` +
      `Install the matching ${scope}-<platform> package, build it with \`cargo build -p ${stem.replace(/_/g, '-')}\`, or set ${env}.`,
  );
}

/** The version in the package.json of `dir`. */
function versionIn(dir) {
  return JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8')).version;
}

/** Why an installed `scope` has no library for this system, and what to do. */
export function notInstalled({ scope, env, target, version, musl, platform = process.platform, arch = process.arch }) {
  const own = `Or build the library yourself, and name its file in ${env}.`;
  const there = `There are libraries for ${PLATFORMS.map((p) => p.key).join(', ')}.`;
  if (!target) return `${scope} has no library for ${platform}-${arch}. ${there} ${own}`;
  if (musl) return `${scope} has no library for a Linux with musl, such as Alpine: it needs one with glibc. ${there} ${own}`;
  const name = `${scope}-${target.key}`;
  return (
    `${name} is not installed, the package with ${scope}'s library for this system.\n` +
    `It is an optional dependency, which is left out by --omit=optional and --no-optional, and when node_modules or the lockfile was made on another system.\n` +
    `Install the dependencies again here without those options, or add it by name: ${name}@${version}`
  );
}

/** What Aluminium needs of Linux beside the C library. */
const LINUX_NEEDS = 'GTK 4.14, libadwaita 1.5 and WebKitGTK 6.0, or later';
const LINUX_PACKAGES =
  'Debian and Ubuntu have them in libgtk-4-1 libadwaita-1-0 libwebkitgtk-6.0-4, Fedora in gtk4 libadwaita webkitgtk6.0.';
/** The oldest release of each that has all of it. */
const LINUX_RELEASES = 'Ubuntu 24.04, Debian 13 and Fedora 40 are the oldest that are new enough.';

/** The oldest macOS that the packages are for. */
export const OLDEST_MACOS = 14;

/**
 * The oldest Bun that the packages are for. Before it, bun:ffi hands a library
 * a wrong address where that is a small number, as they are on Linux.
 */
export const OLDEST_BUN = '1.3.4';

/** The same for a system: Bun for Windows on arm64 is without bun:ffi before 1.4. */
export const oldestBun = (platform = process.platform, arch = process.arch) => (platform === 'win32' && arch === 'arm64' ? '1.4.0' : OLDEST_BUN);

/** Why Bun `version` is too old for `what`, which needs `oldest`, or null. */
export function bunFault(version, { oldest = oldestBun(), what = 'Aluminium' } = {}) {
  const [there, needed] = [version, oldest].map((v) => v.split('.').map((part) => parseInt(part, 10)));
  const differs = needed.findIndex((part, i) => part !== there[i]);
  if (differs < 0 || there[differs] > needed[differs]) return null;
  return `${what} needs Bun ${oldest} or later, and this is Bun ${version}: run \`bun upgrade\``;
}

/** The error for a library that is there and does not load, from what the runtime threw. */
export function loadFailure(error, path, musl = hasMusl(), kernel = release()) {
  const why = error?.message ?? String(error);
  let hint = '';
  if (process.platform === 'linux') {
    if (musl) hint = '\nThe library is for a Linux with glibc; this one has musl.';
    else if (/GLIBC(XX)?_\d/.test(why)) hint = `\nThis Linux is older than the library needs. ${LINUX_RELEASES}`;
    else if (/cannot open shared object file|undefined symbol/.test(why)) hint = `\nIt needs ${LINUX_NEEDS}. ${LINUX_PACKAGES} ${LINUX_RELEASES}`;
  }
  // Darwin 20 is macOS 11, and so on up to Darwin 24 and macOS 15.
  if (process.platform === 'darwin' && parseInt(kernel, 10) - 9 < OLDEST_MACOS) hint = `\nAluminium needs macOS ${OLDEST_MACOS} or later; this is an older one.`;
  return new Error(`cannot load Aluminium's native library ${path}: ${why}${hint}`, { cause: error });
}

/** The directory of a module, from its `import.meta.url`. */
export function moduleDir(url) {
  return dirname(fileURLToPath(url));
}
