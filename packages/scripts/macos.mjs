// What a library needs of macOS that an older one does not have. dyld loads a
// library only if the system has every symbol it is linked to, so one name
// that is too new stops it from loading at all, whether or not it is used. No
// test on a current macOS sees that; the SDK's headers say it.
import { execFileSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

/** The oldest macOS that the packages are for. */
export const OLDEST_MACOS = '11.0';

const run = (command, ...args) => execFileSync(command, args, { encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'pipe'] });
const number = (version) => {
  const [major, minor = 0] = version.split(/[._]/).filter(Boolean).map(Number);
  return major * 100 + minor;
};

/** The headers of the SDK's frameworks, and of the frameworks in those. */
function* headers(dir) {
  for (const entry of readdirSync(dir)) {
    if (!entry.endsWith('.framework')) continue;
    const own = join(dir, entry, 'Headers');
    if (existsSync(own)) for (const file of readdirSync(own)) if (file.endsWith('.h')) yield join(own, file);
    const inner = join(dir, entry, 'Frameworks');
    if (existsSync(inner)) yield* headers(inner);
  }
}

/**
 * The classes and constants of Apple's frameworks that `file` cannot load
 * without and that came after macOS `oldest`, as `name (version)`. A symbol
 * that is linked weakly may be missing, so it is not among them.
 */
export function newerThan(oldest, file) {
  const wanted = new Map();
  for (const [, name, from] of run('nm', '-mu', file).matchAll(/\(undefined\) external (\S+) \(from (\S+)\)/g)) {
    if (/^lib/.test(from)) continue; // The C library, and Objective-C's own.
    const isClass = name.startsWith('_OBJC_CLASS_$_');
    if (isClass || !name.startsWith('_OBJC_')) wanted.set(isClass ? name.slice(14) : name.slice(1), isClass);
  }
  const newer = new Set();
  const sdk = run('xcrun', '--show-sdk-path').trim();
  for (const header of headers(join(sdk, 'System/Library/Frameworks'))) {
    const text = readFileSync(header, 'latin1').replace(/\/\*[^]*?\*\/|\/\/[^\n]*/g, '');
    for (const statement of text.split(/[;{}]|@end/)) {
      const since = /\bmac(?:os|osx)?\s*\(\s*(\d[\d._]*)|\bNS_(?:CLASS_)?AVAILABLE(?:_MAC)?\(\s*(\d[\d_]*)/.exec(statement.split('@interface')[0]);
      if (!since || number(since[1] ?? since[2]) <= number(oldest)) continue;
      const declared = /@interface\s+(\w+)\s*(?:<[^>]*>)?\s*:/.exec(statement)?.[1];
      const names = declared ? [declared] : statement.includes('@interface') ? [] : statement.match(/\w+/g);
      for (const name of names) if (wanted.get(name) === Boolean(declared)) newer.add(`${name} (${since[1] ?? since[2]})`);
    }
  }
  return [...newer].sort();
}
