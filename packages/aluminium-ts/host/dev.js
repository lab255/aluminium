// The worker's side of dev mode on Node and Bun (docs/design/DEV_MODE.md,
// §3.3): the modules of each version of the app, made of the text that the
// session has, and not of the files on disk. Only worker.js imports it, and
// only when the embedder passed `dev`.
//
// A module of version 3 has a name of its own, with a mark that dev.js knows:
// `file:///app/list.ts?alu-gen=3` on Node, `/app/list.alu-g3.ts` on Bun.
// `ask` is the session (crates/aluminium-capi/src/dev/script.rs lists what it
// is asked); it knows which files belong to a version, and which are pinned.

import * as nodeModule from 'node:module';
import { dirname, sep } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { compileForRefresh, compileJsx, DEV_REACT, enginesOf, isJsx } from './jsx.js';
import { toInstall } from './missing.js';
import { fileOfPosition, inPackage } from './names.js';

// Bun has no `registerHooks`.
const { registerHooks, SourceMap } = nodeModule;
const BUN = typeof Bun !== 'undefined';
const NODE_MARK = /\?alu-gen=(\d+)$/;
/** A version may be loaded more than once: the mark also counts that, as in dev.js. */
const versionOf = (mark) => mark % 1_000_000_000;

const TAIL_CALLS =
  'Bun leaves a function that ends in a call out of the stack, so dev mode knows less exactly whose code asks for something: ' +
  'after a reload it may leave out what a pinned module asks for, or do what replaced code does. ' +
  'Start the process with BUN_JSC_useTailCalls=0 in its environment, as `alu-bun dev` does.';

const stackHere = () => new Error().stack;
function endsInACall() {
  return stackHere();
}

/** Whether a function that ends in a call is missing in the stacks of this process. */
const losesFrames = () => !endsInACall().includes('endsInACall');

/** An error that says itself what it is: `dev` is part of a `DevError`. */
function known(dev) {
  return Object.assign(new Error(dev.message), { dev });
}

/**
 * What `install` of dev.js asks of a host.
 *
 *   root       the directory of the app's own modules, without a separator
 *              at the end
 *   entry      the entry module, relative to it, with `/`
 *   aluminium  file URL of the `aluminium` module
 *   adapter    file URL of the host package's own module
 *   ask        (message) => reply: the session, at once
 *   reply      (json) => void: to the session
 */
export async function devHost({ root, entry, aluminium, adapter, ask, reply }) {
  const [set, clear] = [globalThis.setTimeout, globalThis.clearTimeout];
  const nativeBase = root.endsWith(sep) ? root : root + sep;
  const base = BUN ? bunPath(nativeBase) : nativeBase;
  const source = (version, path) => ask({ type: 'source', version, path }).text ?? null;
  const loader = { base, entry, aluminium, ask, source, last: null, engines: [], maps: new Map() };
  const { load, mapStack } = BUN ? bunLoader(loader, nativeBase) : await nodeLoader(loader);
  return {
    root: base,
    entry,
    load,
    source,
    importOf: (version, name) => ask({ type: 'importOf', version, name }).at ?? null,
    reply,
    mapStack,
    failure: (error) => error?.dev ?? (BUN ? bunFailure(error, base, mapStack) : nodeFailure(error, loader)),
    now: () => performance.now(),
    own: [aluminium, adapter].flatMap((module) => {
      const url = new URL('.', module);
      return [url.href, fileURLToPath(url)];
    }),
    engines: loader.engines,
    notes: BUN && losesFrames() ? [TAIL_CALLS] : [],
    clock: { set, clear },
    timers: [
      ['setTimeout', 'clearTimeout'],
      ['setInterval', 'clearInterval'],
      ['setImmediate', 'clearImmediate'],
    ],
  };
}

/** The module `specifier` in the file `from`: its path, or an error that says where. */
function resolveIn({ ask }, version, from, specifier) {
  const found = ask({ type: 'resolve', version, from, specifier });
  if (found.error) throw known(found.error);
  return found;
}

/**
 * The module `path` of an app that shows React, compiled for its reload, or
 * `null`. `file` is where it is, and `name` what stacks call it.
 */
function refreshed({ engines, maps }, { file, name, path, mark, text }) {
  const made = located(path, versionOf(mark), () => compileForRefresh(file, path, mark, text));
  if (made === null) return null;
  if (engines.length === 0) engines.push(...enginesOf(file));
  maps.set(name, new SourceMap(made.map));
  return made.code;
}

/** What `compile` gives. Its error says where in the module `path` it is. */
function located(path, version, compile) {
  try {
    return compile();
  } catch (e) {
    throw known({ kind: e.place ? 'syntax' : 'load', message: e.message, version, at: { path, ...(e.place ?? { line: 1, column: 1 }) } });
  }
}

/** The place on disk of one in the module `name`, which has the same where nothing was compiled. */
function placeOf({ maps }, name, line, column) {
  const map = maps.get(name);
  let found = map?.findEntry(line - 1, column - 1);
  // Bun knows nothing of a place before the first on its line that has one.
  if (map && found?.originalLine === undefined) found = map.findEntry(line - 1, Number.MAX_SAFE_INTEGER);
  return found?.originalLine === undefined ? { line, column } : { line: found.originalLine + 1, column: found.originalColumn + 1 };
}

const isRelative = (specifier) => /^\.{1,2}(\/|$)/.test(specifier);

function notFound({ ask }, version, from, specifier) {
  const { error } = ask({ type: 'notFound', version, from, specifier });
  return known({ ...error, message: error.message + toInstall(specifier) });
}

// ---------------------------------------------------------------------------
// Node: module hooks.

async function nodeLoader(loader) {
  const { base } = loader;
  const rootUrl = pathToFileURL(base).href;
  const urlOf = (path, mark) => `${pathToFileURL(base + path.split('/').join(sep)).href}?alu-gen=${mark}`;
  const pathOf = (url) => decodeURIComponent(url.slice(rootUrl.length).replace(NODE_MARK, ''));
  // With the types blanked out every place is that on disk; what was compiled has a map.
  const { maps } = loader;
  /** The modules that were compiled for a reload of React. */
  const ofReact = new Set();
  registerHooks({
    resolve(specifier, context, next) {
      if (NODE_MARK.test(specifier)) return { url: specifier, shortCircuit: true };
      const found = NODE_MARK.exec(context.parentURL ?? '');
      if (!found) return next(specifier, context);
      const mark = Number(found[1]);
      const version = versionOf(mark);
      const from = pathOf(context.parentURL);
      const plain = { ...context, parentURL: context.parentURL.replace(NODE_MARK, '') };
      if (isRelative(specifier)) {
        const { path, file } = resolveIn(loader, version, from, specifier);
        if (path !== undefined) return { url: urlOf(path, mark), shortCircuit: true };
        return next(pathToFileURL(file).href, plain);
      }
      try {
        return next(specifier === 'react' && ofReact.has(context.parentURL) ? DEV_REACT : specifier, plain);
      } catch (e) {
        if (e?.code !== 'ERR_MODULE_NOT_FOUND') throw e;
        throw notFound(loader, version, from, specifier);
      }
    },
    load(url, context, next) {
      const found = NODE_MARK.exec(url);
      if (!found || !url.startsWith(rootUrl)) return next(url, context);
      const path = pathOf(url);
      const version = versionOf(Number(found[1]));
      loader.last = { path, version };
      const text = loader.source(version, path) ?? '';
      // The URL has a plain path on Windows, where a package can be looked for.
      const file = fileURLToPath(url.replace(NODE_MARK, ''));
      const source = refreshed(loader, { file, name: url, path, mark: Number(found[1]), text });
      if (source !== null) {
        ofReact.add(url);
        return { format: 'module', source, shortCircuit: true };
      }
      if (isJsx(path)) {
        const { code, map } = located(path, version, () => compileJsx(file, text));
        maps.set(url, new SourceMap(map));
        return { format: 'module', source: code, shortCircuit: true };
      }
      return { format: /\.m?ts$/.test(path) ? 'module-typescript' : 'module', source: text, shortCircuit: true };
    },
  });
  // Node's own support for source maps would leave the marks out.
  const mapStack = (stack) =>
    maps.size === 0
      ? stack
      : stack.replace(/(file:\/\/\S*?\?alu-gen=\d+):(\d+):(\d+)/g, (_, url, line, column) => {
          const at = placeOf(loader, url, Number(line), Number(column));
          return `${url}:${at.line}:${at.column}`;
        });
  return { load: (mark) => import(urlOf(loader.entry, mark)), mapStack };
}

/** V8 names the place of a syntax error in front of the stack, not in it. */
function nodeFailure(error, loader) {
  const { last, source, base } = loader;
  if (!(error instanceof SyntaxError) || typeof error.stack !== 'string') return null;
  const [first, ...rest] = error.stack.split('\n');
  // Some lines of the source follow, the last one with a mark under it.
  const caret = rest.find((line) => /^\s*\^+$/.test(line)) ?? '';
  const at = /^((file:\/\/.*)\?alu-gen=\d+):(\d+)$/.exec(first);
  if (at) {
    const path = decodeURIComponent(at[2]).slice(decodeURIComponent(pathToFileURL(base).href).length);
    return { kind: 'syntax', message: error.message, at: { path, ...placeOf(loader, at[1], Number(at[3]), caret.indexOf('^') + 1 || 1) } };
  }
  // It names no place for what it finds only after parsing: a name that is
  // declared twice. The module was the last one that was loaded.
  const name = /^Identifier '(.+)' has already been declared$/.exec(error.message)?.[1];
  if (!name || !last) return null;
  const declares = new RegExp(`\\b(?:let|const|var|class|function\\*?|import)\\b[^;=]*?(?<![\\w$])${name.replace(/\$/g, '\\$')}(?![\\w$])`, 'g');
  const text = source(last.version, last.path) ?? '';
  const found = [...text.matchAll(declares)][1];
  const before = found ? text.slice(0, found.index + found[0].length - name.length).split('\n') : [''];
  return { kind: 'syntax', message: error.message, at: { path: last.path, line: before.length, column: before.at(-1).length + 1 } };
}

// ---------------------------------------------------------------------------
// Bun: its plugins are not asked about static imports of a running program,
// so the modules of a version are found first, and each is registered under
// its name, with what it imports written out. That moves what follows on the
// same line: `mapStack` has the columns of the file on disk.

// Rust canonicalises Windows paths with a verbatim prefix that Bun cannot
// import. Keep it where ordinary Win32 lookup could fail or name another
// file. MAX_PATH counts UTF-16 units including the terminating zero.
function bunPath(file) {
  if (!file.startsWith('\\\\?\\')) return file;
  let plain = file.slice(4);
  if (/^UNC\\/i.test(plain)) plain = '\\\\' + plain.slice(4);
  else if (!/^[a-z]:\\/i.test(plain)) return file;
  if (plain.length >= 260 || /[ .](?:\\|$)/.test(plain)) return file;
  if (/\\(?:con|prn|aux|nul|com[1-9¹²³]|lpt[1-9¹²³])(?:\.|\\|$)/i.test(plain)) return file;
  return plain;
}

function bunLoader(loader, nativeBase) {
  const { base, ask } = loader;
  const loaderOf = (path) => (isJsx(path) ? 'tsx' : 'ts');
  const transpilers = { ts: new Bun.Transpiler({ loader: 'ts' }), tsx: new Bun.Transpiler({ loader: 'tsx' }) };
  // Virtual names share one spelling of the root for stack mapping.
  // For disk lookups decide on the complete path, which may be much longer.
  const fileOf = (path) => base + path.split('/').join(sep);
  const marked = (path, mark) => fileOf(path).replace(/(\.(?:m?[tj]s|[tj]sx))$/, `.alu-g${mark}$1`);
  /** What was written out, by the name of the module and the line. */
  const written = new Map();

  /** The name to import `specifier` by, in the file `from`, which was compiled `forReact` or not. */
  function target(mark, from, specifier, wanted, forReact) {
    const version = versionOf(mark);
    const own = inPackage(specifier, loader.aluminium);
    if (own) return Bun.fileURLToPath(own);
    if (isRelative(specifier)) {
      const { path, file } = resolveIn(loader, version, from, specifier);
      if (path === undefined) return bunPath(file);
      wanted.push(path);
      return marked(path, mark);
    }
    try {
      const dir = dirname(nativeBase + from.split('/').join(sep));
      return bunPath(Bun.resolveSync(forReact && specifier === 'react' ? DEV_REACT : specifier, bunPath(dir)));
    } catch {
      throw notFound(loader, version, from, specifier);
    }
  }

  /**
   * `text` with the names in its imports as `to` has them. Bun's parser says
   * what a module imports, but not where that is written; and the same name
   * may be in a string or a comment too. So each place that reads like the
   * name gets a mark of its own, and the parser says which marks it finds
   * imported: those are the places. `lines` gets what was written where: the
   * columns from which on, in the new text, and how long it and what it
   * replaces are.
   */
  function withImports(transpiler, text, to, refuse, lines) {
    const imported = (code) => {
      const scan = (c) => transpiler.scanImports(c).filter((i) => i.kind !== 'require-call').map((i) => i.path);
      // `import(a ? './b.ts' : './c.ts')` it knows only once it has split it.
      return new Set([...scan(code), ...(/\bimport\b[^'"`]*\(/.test(code) ? scan(transpiler.transformSync(code)) : [])]);
    };
    let names;
    try {
      names = imported(text);
    } catch {
      return text; // A syntax error: importing it says where.
    }
    if (names.size === 0) return text;
    const escaped = [...names].map((n) => n.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('|');
    const places = new RegExp(`(['"\`])(${escaped})\\1`, 'g');
    let word = 'alu_import';
    while (text.includes(word)) word += '_';
    const mark = (n) => `${word}_${n}_`;
    let n = 0;
    const marks = imported(text.replace(places, (_, quote) => `${quote}${mark(n++)}${quote}`));
    n = 0;
    let line = 1;
    let start = 0; // of the line, in `text`
    let seen = 0;
    const out = text.replace(places, (all, _, name, at) => {
      if (!marks.has(mark(n++))) return all;
      const name_ = JSON.stringify(to(name));
      for (let end; (end = text.indexOf('\n', seen)) >= 0 && end < at; line++) start = seen = end + 1;
      if (!lines.has(line)) lines.set(line, []);
      const before = lines.get(line).reduce((sum, w) => sum + w.length - w.was, 0);
      lines.get(line).push({ at: at - start + before, length: name_.length, was: all.length });
      return name_;
    });
    // One that is left has escapes in it, so it was not found above: it would
    // be the file on disk.
    const left = imported(text.replace(places, (all) => all[0] + word + all[0]));
    for (const name of left) if (name !== word) refuse(name);
    return out;
  }

  /** `stack` with the places that the files have on disk. */
  function mapStack(stack) {
    if (written.size === 0 && loader.maps.size === 0) return stack;
    // Bun leaves out the first column.
    return stack.replace(/^(.*\.alu-g\d+\.(?:m?[tj]s|[tj]sx)):(\d+)(?::(\d+))?/gm, (_, place, line, column = 1) => {
      const name = place.slice(place.indexOf(base));
      const there = written.get(name)?.get(Number(line));
      const at = placeOf(loader, name, Number(line), there ? columnOnDisk(there, column - 1) + 1 : Number(column));
      return `${place}:${at.line}:${at.column}`;
    });
  }

  /** Both from 0. A place in the name of an import is where that begins. */
  function columnOnDisk(there, column) {
    let more = 0;
    for (const { at, length, was } of there) {
      if (column < at) break;
      if (column < at + length) return at - more;
      more += length - was;
    }
    return column - more;
  }

  async function load(mark) {
    const version = versionOf(mark);
    const wanted = [loader.entry];
    const modules = new Map();
    while (wanted.length > 0) {
      const path = wanted.pop();
      if (modules.has(path)) continue;
      modules.set(path, null);
      const lines = new Map();
      const onDisk = loader.source(version, path) ?? '';
      // A package is looked for with a plain path on Windows.
      const file = bunPath(nativeBase + path.split('/').join(sep));
      const compiled = refreshed(loader, { file, name: marked(path, mark), path, mark, text: onDisk });
      const text = withImports(
        transpilers[compiled === null ? loaderOf(path) : 'ts'],
        compiled ?? onDisk,
        (specifier) => target(mark, path, specifier, wanted, compiled !== null),
        (specifier) => {
          const message = `the name of the import of '${specifier}' has escapes in it: write it out`;
          throw known({ kind: 'resolve', message, version, at: { path, line: 1, column: 1 } });
        },
        lines,
      );
      if (lines.size > 0) written.set(marked(path, mark), lines);
      modules.set(path, { contents: text, loader: compiled === null ? loaderOf(path) : 'ts' });
    }
    Bun.plugin({
      name: `aluminium version ${mark}`,
      setup(build) {
        for (const [path, module] of modules) build.module(marked(path, mark), () => module);
      },
    });
    return import(marked(loader.entry, mark));
  }

  return { load, mapStack };
}

function bunFailure(error, base, mapStack) {
  // Several syntax errors in one file come together.
  const first = error?.errors?.[0] ?? error;
  const { position } = first ?? {};
  if (!position?.file) return null;
  const [line, column] = /(\d+):(\d+)$/.exec(mapStack(`${position.file}:${position.line}:${position.column}`)).slice(1).map(Number);
  const file = fileOfPosition(position.file).replace(/\.alu-g\d+(\.(?:m?[tj]s|[tj]sx))$/, '$1');
  const path = (file.startsWith(base) ? file.slice(base.length) : file).split(sep).join('/');
  return { kind: 'syntax', message: first.message, at: { path, line, column } };
}
