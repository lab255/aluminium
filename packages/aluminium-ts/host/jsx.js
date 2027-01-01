// JSX on Node, which reads TypeScript but no `.tsx` and no `.jsx`; and in dev
// mode, on Node and Bun, what React needs to know a component again after a
// reload (Fast Refresh). The app's own `oxc-transform` compiles both: it is an
// optional peer of the React package, and is loaded with the first such file.

import { createRequire } from 'node:module';
import { dirname, sep } from 'node:path';
import { pathToFileURL } from 'node:url';
import { adding } from './missing.js';

/** The versions that are tested, as in the React package's package.json. */
export const COMPILER = 'oxc-transform@~0.165.1';

/** Whether Node has to have the file `path` compiled. */
export const isJsx = (path) => /\.[tj]sx$/.test(path);

const compilers = new Map();

const FOR_JSX = `Node needs the package 'oxc-transform' for .tsx and .jsx files: ${adding(COMPILER, { dev: true })}`;
const FOR_REACT = `dev mode needs the package 'oxc-transform' for React: ${adding(COMPILER, { dev: true })}, and start dev mode again`;

/** Where the file `file` finds `name`, or undefined. */
function found(file, name) {
  try {
    return createRequire(file).resolve(name);
  } catch {
    return undefined;
  }
}

/** The compiler that the file `file` can import, or the error `missing`. */
function compilerFor(file, missing) {
  const path = found(file, 'oxc-transform');
  if (path === undefined) throw new Error(missing);
  if (!compilers.has(path)) compilers.set(path, createRequire(file)(path));
  return compilers.get(path);
}

/** The line and the column, from 1, of the byte `at` of `text`. */
function placeOf(text, at) {
  const before = Buffer.from(text).subarray(0, at).toString().split('\n');
  return { line: before.length, column: before.at(-1).length + 1 };
}

/**
 * The JavaScript of `text`, which is in the file `file` (a path), and its
 * source map. A syntax error has its `place` (`line` and `column`).
 */
export const compileJsx = (file, text) => compile(file, text, { runtime: 'automatic' }, FOR_JSX);

function compile(file, text, jsx, missing) {
  const { transformSync } = compilerFor(file, missing);
  const { code, map, errors } = transformSync(file, text, {
    lang: isJsx(file) ? file.slice(-3) : /\.m?ts$/.test(file) ? 'ts' : 'js',
    sourceType: 'module',
    jsx,
    // As Node reads a `.ts` file without this: a name that is imported is there.
    typescript: { onlyRemoveTypeImports: !isJsx(file) && typeof Bun === 'undefined' },
    sourcemap: true,
  });
  const error = errors.find((e) => e.severity === 'Error');
  if (!error) return { code, map };
  // Of a name that is declared twice, the second place is the wrong one.
  const label = /already been declared/.test(error.message) ? error.labels.at(-1) : error.labels[0];
  throw Object.assign(new SyntaxError(error.message), { place: placeOf(text, label?.start ?? 0) });
}

// ---------------------------------------------------------------------------
// Dev mode.

const REACT = '@able.online/aluminium-react';
/** What a module of the app gets that asks for React in dev mode. */
export const DEV_REACT = `${REACT}/react-dev.js`;
const NAMES_REACT = /['"](?:react|@able\.online\/aluminium-react)(?:\/[^'"\n]*)?['"]/;
const CALLS_A_HOOK = /\buse[A-Z]\w*\s*[(<]/;

/**
 * The module of a React app in dev mode, compiled as `compileJsx` does, with its
 * components and hooks told to `refresh.js` of the React package as those of the
 * version `mark`. `null` for a file with none of these, and for one of an app
 * that does not have that package. `path` is how a component is known: by that
 * and its name.
 */
export function compileForRefresh(file, path, mark, text) {
  const names = NAMES_REACT.test(text);
  if (!names && !isJsx(file) && !CALLS_A_HOOK.test(text)) return null;
  if (found(file, `${REACT}/refresh.js`) === undefined) return null;
  // Only its name says that it has a hook: it may be no React at all.
  if (!names && !isJsx(file) && found(file, 'oxc-transform') === undefined) return null;
  const { code, map } = compile(file, text, { runtime: 'automatic', refresh: true }, FOR_REACT);
  const id = JSON.stringify(`${path} `);
  // At the end, so that every line stays where the map has it.
  const tail =
    `\nimport { register as $AluRegister$, sign as $RefreshSig$ } from ${JSON.stringify(`${REACT}/refresh.js`)};` +
    `\nfunction $RefreshReg$(type, id) { $AluRegister$(type, ${id} + id, ${mark}); }\n`;
  return { code: code + tail, map };
}

/** What the files of React begin with, as the file `file` finds it: ours, and what that renders with. */
export function enginesOf(file) {
  const ours = found(file, `${REACT}/refresh.js`);
  const dirs = [ours, found(ours, 'react-reconciler'), found(ours, 'scheduler')].filter(Boolean).map((path) => dirname(path) + sep);
  return dirs.flatMap((dir) => [dir, pathToFileURL(dir).href]);
}
