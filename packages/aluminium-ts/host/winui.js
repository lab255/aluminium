// The optional WinUI look on Windows under Node and Bun (docs/WINUI.md), a
// preview: where the app's copy of Microsoft's runtime is, and what has to be
// so before any of it is loaded.

import { existsSync, statSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

/** From this version on, Bun's main thread has an `exit` event also after a
 *  worker used `process`. WinUI has to be ended there. */
const OLDEST_BUN = [1, 4];

/** What the functions here need to know of the process; a test passes its own. */
const here = () => ({
  platform: process.platform,
  arch: process.arch,
  bun: process.versions.bun,
  execPath: process.execPath,
  headless: process.env.ALUMINIUM_HEADLESS !== undefined,
  onExit: (then) => process.on('exit', then),
});

/** The `windows.winui` of a run's options, checked: null, or `{ runtime? }`. */
function asked(windows) {
  const winui = windows?.winui;
  if (winui === undefined || winui === false) return null;
  if (winui === true) return {};
  const runtime = winui?.runtime;
  if (typeof runtime === 'string' && runtime !== '') {
    // One letter is a drive of Windows.
    if (!/^[a-z][a-z0-9+.-]+:/i.test(runtime)) return { runtime: resolve(runtime) };
    return { runtime: fromUrl(runtime) };
  }
  if (typeof runtime?.href === 'string') return { runtime: fromUrl(runtime.href) };
  throw new TypeError("aluminium: windows.winui is true, or { runtime } with the folder's path or file URL");
}

function fromUrl(href) {
  if (!/^file:/i.test(href)) {
    throw new TypeError(`aluminium: windows.winui.runtime is a folder on this computer, a path or a file URL, and not ${href}`);
  }
  return fileURLToPath(href);
}

/** The nearest directory at or above `dir` with a package.json, or null. */
export function packageAbove(dir) {
  for (;;) {
    if (existsSync(join(dir, 'package.json'))) return dir;
    const up = dirname(dir);
    if (up === dir) return null;
    dir = up;
  }
}

const isFolder = (path) => statSync(path, { throwIfNoEntry: false })?.isDirectory() ?? false;

/** Where in an app's folder the runtime is, for Node's name of a processor. */
export const runtimeFolder = (arch) => join('winui', `win32-${arch}`);

/** Where the runtime may be for an app that does not say it, the first first. */
export function runtimePlaces(entry, { arch, execPath }) {
  const folder = runtimeFolder(arch);
  const dir = dirname(entry);
  const places = [join(packageAbove(dir) ?? dir, folder)];
  // An app packed into one program has its files beside that.
  if (!/^(node|bun)(\.exe)?$/i.test(basename(execPath))) places.unshift(join(dirname(execPath), folder));
  return [...new Set(places)];
}

function refuseOldBun(bun) {
  if (bun === undefined) return;
  const [major, minor] = bun.split('.').map(Number);
  const [needMajor, needMinor] = OLDEST_BUN;
  if (major > needMajor || (major === needMajor && minor >= needMinor)) return;
  throw new Error(`this app asks for WinUI (windows.winui), which needs Bun ${OLDEST_BUN.join('.')} or later, and this is Bun ${bun}`);
}

/** The adapters whose WinUI this process ends at its exit. */
const ending = new WeakSet();

/**
 * Bring WinUI up if the run of the app at `entryUrl` asks for it, and have it ended when
 * the process exits. Returns whether the run is WinUI's: not on another
 * system, and not without windows. Throws, with nothing of WinUI loaded, if
 * the runtime is not there or not whole.
 */
export function startWinUi(native, entryUrl, { windows, headless }, process_ = here()) {
  const wanted = asked(windows);
  if (!wanted || process_.platform !== 'win32' || headless || process_.headless) return false;
  refuseOldBun(process_.bun);
  const places = wanted.runtime ? [wanted.runtime] : runtimePlaces(fileURLToPath(entryUrl), process_);
  const folder = places.find(isFolder);
  const wrong = folder ? native.winui.check(folder) : `its runtime is not in ${places.join(' or ')}`;
  if (wrong) {
    const run = { node: 'npx --no-install alu-node', bun: 'bunx --no-install alu-bun' }[native.host];
    const named = wanted.runtime ? ` "${wanted.runtime}"` : '';
    throw new Error(
      `this app asks for WinUI (windows.winui), but ${wrong}.\n` +
        `Run \`${run} winui stage${named} --accept-microsoft-licence\` in the app's folder, and ship the folder that it fills whole (docs/WINUI.md)`,
    );
  }
  native.winui.prepare(folder);
  if (!ending.has(native)) {
    ending.add(native);
    process_.onExit((code) => {
      try {
        native.winui.end(code ?? 0);
      } catch (e) {
        process.stderr.write(`alu: ${e.message}\n`);
      }
    });
  }
  return true;
}

/**
 * Take `--winui` and `--winui=<folder>` out of a command's arguments: the
 * others, and the `windows` of the run's options.
 */
export function winuiArgument(args) {
  const rest = [];
  let windows;
  for (const arg of args) {
    if (arg === '--winui') windows = { winui: true };
    else if (arg.startsWith('--winui=') && arg.length > 8) windows = { winui: { runtime: arg.slice(8) } };
    else rest.push(arg);
  }
  return { rest, windows };
}
