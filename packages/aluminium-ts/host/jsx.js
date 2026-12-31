// JSX on Node, which reads TypeScript but no `.tsx` and no `.jsx`. The app's
// own `oxc-transform` compiles them: it is an optional peer of the React
// package, and is loaded with the first such file. Bun needs none of this.

import { createRequire } from 'node:module';

/** The versions that are tested, as in the React package's package.json. */
export const COMPILER = 'oxc-transform@~0.165.1';

/** Whether Node has to have the file `path` compiled. */
export const isJsx = (path) => /\.[tj]sx$/.test(path);

const compilers = new Map();

/** The compiler that the file `file` can import, or an error that says how to get it. */
function compilerFor(file) {
  const { resolve } = createRequire(file);
  let path;
  try {
    path = resolve('oxc-transform');
  } catch {
    throw new Error(`Node needs the package 'oxc-transform' for .tsx and .jsx files: npm install --save-dev ${COMPILER}`);
  }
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
export function compileJsx(file, text) {
  const { transformSync } = compilerFor(file);
  const { code, map, errors } = transformSync(file, text, {
    lang: file.endsWith('.tsx') ? 'tsx' : 'jsx',
    sourceType: 'module',
    jsx: { runtime: 'automatic' },
    sourcemap: true,
  });
  const error = errors.find((e) => e.severity === 'Error');
  if (!error) return { code, map };
  // Of a name that is declared twice, the second place is the wrong one.
  const label = /already been declared/.test(error.message) ? error.labels.at(-1) : error.labels[0];
  throw Object.assign(new SyntaxError(error.message), { place: placeOf(text, label?.start ?? 0) });
}
