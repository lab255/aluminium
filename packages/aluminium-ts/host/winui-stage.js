// `alu-node winui stage` and `alu-bun winui stage`: Microsoft's WinUI runtime
// into the app's folder, where the app finds it (winui.js). Only this command
// fetches anything, and only when its user says that they accept the licences.

import { existsSync, mkdirSync, readdirSync, rmdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, relative, resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { packageAbove, runtimeFolder } from './winui.js';

const usage = (name) => `usage: ${name} winui stage [folder] --accept-microsoft-licence [options]

Put Microsoft's WinUI runtime into a folder that you ship with your app
(docs/WINUI.md): winui/win32-<arch> beside the nearest package.json, or the
folder that you name. On Windows only. What is not on this computer yet is
fetched from nuget.org, and nothing is installed.

  --accept-microsoft-licence  you have read Microsoft's licences, and your app
                              keeps their terms
  --arch <x64|arm64>          the processor (default: this computer's)
  --languages <de-DE,fr-FR>   languages of WinUI's own texts; English is always
                              there (default: all)
`;

const options = {
  'accept-microsoft-licence': { type: 'boolean', default: false },
  arch: { type: 'string' },
  languages: { type: 'string' },
};

/**
 * Carry out `<name> winui <args>`; returns the exit code: 1 when it does not
 * work, 2 for a wrong command. `stage` is the native library's. A test passes
 * its own `process_`.
 */
export function winuiCommand(name, args, stage, process_ = process) {
  let given;
  try {
    given = parseArgs({ args, options, allowPositionals: true });
    const [command, ...folders] = given.positionals;
    if (command !== 'stage') throw new Error(command === undefined ? 'say `stage`' : `there is no \`${command}\``);
    if (folders.length > 1) throw new Error('one folder at a time');
  } catch (e) {
    process.stderr.write(`${name} winui: ${e.message}\n\n${usage(name)}`);
    return 2;
  }
  const { values, positionals: [, named] } = given;
  const arch = values.arch ?? process_.arch;
  const cwd = process_.cwd();
  const top = packageAbove(cwd) ?? cwd;
  const folder = named === undefined ? join(top, runtimeFolder(arch)) : resolve(cwd, named);
  if (process_.platform !== 'win32') {
    process.stderr.write(
      `${name}: winui stage runs on Windows only. Run it on Windows, or in a Windows job of your CI, and copy the folder it makes to ${relative(cwd, folder) || '.'} here\n`,
    );
    return 1;
  }
  const accepted = values['accept-microsoft-licence'];
  // The runtime is fetched, not written by the app's people: it stays out of
  // their repository, unless the folder is theirs already.
  const ours = accepted && named === undefined ? ignored(join(top, 'winui')) : null;
  try {
    stage({
      folder,
      arch,
      ...(values.languages === undefined ? {} : { languages: values.languages.split(',').filter(Boolean) }),
      acceptMicrosoftLicence: accepted,
    });
    return 0;
  } catch (e) {
    ours?.undo();
    process.stderr.write(`${name}: ${e.message}\n`);
    return 1;
  }
}

/** Make `folder` with a `.gitignore` for all in it, or null if it is there. */
function ignored(folder) {
  if (existsSync(folder)) return null;
  const file = join(folder, '.gitignore');
  mkdirSync(folder, { recursive: true });
  writeFileSync(file, '# Microsoft\'s WinUI runtime: `winui stage` puts it here (docs/WINUI.md).\n*\n');
  return {
    /** Nothing came into it: as it was. */
    undo() {
      if (readdirSync(folder).join() !== '.gitignore') return;
      rmSync(file);
      rmdirSync(folder);
    },
  };
}
