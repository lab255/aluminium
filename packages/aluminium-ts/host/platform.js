// Where a host finds its native library: the platform table shared by the
// Node and Bun packages and by the staging script (packages/scripts).
//
// Each host package lists one optional dependency per platform
// (`@able.online/aluminium-node-<key>`, `@able.online/aluminium-bun-<key>`) holding that
// platform's prebuilt library; npm installs only the one whose `os` and
// `cpu` match. Inside the repository the hosts fall back to a binary staged
// in their own `npm/<key>/` directory or Cargo's `target/` build, the newest.

import { existsSync, statSync } from 'node:fs';
import { createRequire } from 'node:module';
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
 * Returns the path, or throws naming every place it looked.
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

/** The directory of a module, from its `import.meta.url`. */
export function moduleDir(url) {
  return dirname(fileURLToPath(url));
}
