// What an import that leads nowhere comes to on Node and Bun: one line with its
// place, and what to do about it. The engines give a stack of their own
// functions (Node) or an object without one (Bun). Only used once one failed,
// but for the two names.

import { existsSync, readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { fileOfPosition, PACKAGE } from './names.js';

const BUN = typeof Bun !== 'undefined';

/** React as the package for it takes it: the peer range in its package.json. */
export const REACT = 'react@~19.3.0';

/** The command that adds `what` to an app, with this runtime's own tool. */
export const adding = (what, { dev = false } = {}) => (BUN ? `bun add ${dev ? '--dev ' : ''}${what}` : `npm install ${dev ? '--save-dev ' : ''}${what}`);

/** What to install for the packages that an app of ours needs. Of another one the
 *  name alone is no reason to fetch it: it may be a slip. */
const OURS = new Map([
  ['react', REACT],
  [`${PACKAGE}-react`, `${PACKAGE}-react`],
]);
const packageOf = (specifier) => /^(?:@[^/]+\/)?[^/]+/.exec(specifier)?.[0];
export const toInstall = (specifier) => {
  const name = packageOf(specifier);
  return OURS.has(name) ? `. Install it: ${adding(OURS.get(name))}` : '';
};

const ENDS = ['.ts', '.tsx', '.js', '.jsx'];
/** The specifier that means the file which `specifier`, in the file `from`, may have meant, or null. */
function nearby(from, specifier) {
  const stem = specifier.replace(/\.[jt]sx?$/, '');
  const end = ENDS.find((e) => stem + e !== specifier && existsSync(resolve(dirname(from), stem + e)));
  return end === undefined ? null : stem + end;
}

/** The imports written in `text`: `{ specifier, line, column }`. */
function importsOf(text) {
  return [...text.matchAll(/\b(?:from|import)\s*\(?\s*(['"])([^'"\n]+)\1/g)].map((found) => {
    const before = text.slice(0, found.index + found[0].search(/['"]/)).split('\n');
    return { specifier: found[2], line: before.length, column: before.at(-1).length + 1 };
  });
}

/** What to say of `error` if it is an import that was not found, or null. */
export function missing(error) {
  if (error?.code !== 'ERR_MODULE_NOT_FOUND') return null;
  const said = /^Cannot find (package|module) '([^]*)' (?:imported )?from '?([^]*?)'?$/.exec(error.message);
  if (said === null) return null;
  const kind = said[1];
  // Bun has the bytes of a name here, as in the places of its errors.
  const [whole, from] = [said[2], said[3]].map(fileOfPosition);
  const isFile = kind === 'module' && /^(?:\.{0,2}[\\/]|[A-Za-z]:)/.test(whole);
  // Bun names what is asked of the package, such as `react/jsx-runtime`.
  const name = isFile ? whole : packageOf(whole);
  // Nobody imports the app's entry but the worker.
  if (from === fileURLToPath(new URL('./worker.js', import.meta.url))) return isFile ? `there is no file ${name}` : null;
  let text = '';
  try {
    text = readFileSync(from, 'utf8');
  } catch {
    // Said without the place, then.
  }
  const means = isFile ? (s) => /^\.{1,2}\//.test(s) && resolve(dirname(from), s) === resolve(dirname(from), name) : (s) => s === name || s.startsWith(`${name}/`);
  const at = importsOf(text).find(({ specifier }) => means(specifier));
  const where = at ? `${from}:${at.line}:${at.column}` : from;
  if (!isFile) return `${where}: cannot find the package '${name}'${toInstall(name)}`;
  const specifier = at?.specifier ?? name;
  const near = nearby(from, specifier);
  return `${where}: cannot find '${specifier}'${near === null ? '' : `, but '${near}' is there: import it by that name`}`;
}

/**
 * The places of the packages called `name` that the files in `stack`, and the
 * `files` besides, would import: two of them are two copies.
 */
export function copiesOf(name, stack, files) {
  const places = new Map();
  for (const line of [...files, ...String(stack).split('\n')]) {
    const file = /((?:file:\/\/\/?|[A-Za-z]:[\\/]|\/)[^]*?)(?::\d+)*\)?$/.exec(line.trim())?.[1];
    try {
      const real = createRequire(file.startsWith('file:') ? fileURLToPath(file) : file).resolve(`${name}/package.json`);
      if (!places.has(real)) places.set(real, `${dirname(real)} (${JSON.parse(readFileSync(real, 'utf8')).version})`);
    } catch {
      // No file, or one that has no such package.
    }
  }
  return [...places.values()];
}
