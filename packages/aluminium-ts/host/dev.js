// The worker's side of dev mode on Node and Bun (docs/design/DEV_MODE.md,
// §3.3): the modules of each version of the app, made of the text that the
// session has, and not of the files on disk. Only worker.js imports it, and
// only when the embedder passed `dev`.
//
// A module of version 3 has a name of its own, with a mark that dev.js knows:
// `file:///app/list.ts?alu-gen=3` on Node, `/app/list.alu-g3.ts` on Bun.
// `ask` is the session (crates/aluminium-capi/src/dev/script.rs lists what it
// is asked); it knows which files belong to a version, and which are pinned.

import { sep } from 'node:path';
import { pathToFileURL } from 'node:url';

const BUN = typeof Bun !== 'undefined';
const NODE_MARK = /\?alu-gen=(\d+)$/;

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
 *   ask        (message) => reply: the session, at once
 *   reply      (json) => void: to the session
 */
export async function devHost({ root, entry, aluminium, ask, reply }) {
  const [set, clear] = [globalThis.setTimeout, globalThis.clearTimeout];
  const base = root.endsWith(sep) ? root : root + sep;
  const source = (version, path) => ask({ type: 'source', version, path }).text ?? null;
  const loader = { base, entry, aluminium, ask, source, last: null };
  const load = BUN ? bunLoader(loader) : await nodeLoader(loader);
  return {
    root: base,
    entry,
    load,
    source,
    importOf: (version, name) => ask({ type: 'importOf', version, name }).at ?? null,
    reply,
    mapStack: (stack) => stack,
    failure: (error) => error?.dev ?? (BUN ? bunFailure(error, base) : nodeFailure(error, loader)),
    now: () => performance.now(),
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

const isRelative = (specifier) => /^\.{1,2}(\/|$)/.test(specifier);

function notFound({ ask }, version, from, specifier) {
  return known(ask({ type: 'notFound', version, from, specifier }).error);
}

// ---------------------------------------------------------------------------
// Node: module hooks.

async function nodeLoader(loader) {
  const { registerHooks } = await import('node:module');
  const { base } = loader;
  const rootUrl = pathToFileURL(base).href;
  const urlOf = (path, version) => `${pathToFileURL(base + path.split('/').join(sep)).href}?alu-gen=${version}`;
  const pathOf = (url) => decodeURIComponent(url.slice(rootUrl.length).replace(NODE_MARK, ''));
  registerHooks({
    resolve(specifier, context, next) {
      if (NODE_MARK.test(specifier)) return { url: specifier, shortCircuit: true };
      const mark = NODE_MARK.exec(context.parentURL ?? '');
      if (!mark) return next(specifier, context);
      const version = Number(mark[1]);
      const from = pathOf(context.parentURL);
      const plain = { ...context, parentURL: context.parentURL.replace(NODE_MARK, '') };
      if (isRelative(specifier)) {
        const { path, file } = resolveIn(loader, version, from, specifier);
        if (path !== undefined) return { url: urlOf(path, version), shortCircuit: true };
        return next(pathToFileURL(file).href, plain);
      }
      try {
        return next(specifier, plain);
      } catch (e) {
        if (e?.code !== 'ERR_MODULE_NOT_FOUND') throw e;
        throw notFound(loader, version, from, specifier);
      }
    },
    load(url, context, next) {
      const mark = NODE_MARK.exec(url);
      if (!mark || !url.startsWith(rootUrl)) return next(url, context);
      const path = pathOf(url);
      loader.last = { path, version: Number(mark[1]) };
      return {
        format: /\.m?ts$/.test(path) ? 'module-typescript' : 'module',
        source: loader.source(Number(mark[1]), path) ?? '',
        shortCircuit: true,
      };
    },
  });
  return (version) => import(urlOf(loader.entry, version));
}

/** V8 names the place of a syntax error in front of the stack, not in it. */
function nodeFailure(error, { last, source, base }) {
  if (!(error instanceof SyntaxError) || typeof error.stack !== 'string') return null;
  const [first, ...rest] = error.stack.split('\n');
  // Some lines of the source follow, the last one with a mark under it.
  const caret = rest.find((line) => /^\s*\^+$/.test(line)) ?? '';
  const at = /^(file:\/\/.*)\?alu-gen=\d+:(\d+)$/.exec(first);
  if (at) {
    const path = decodeURIComponent(at[1]).slice(decodeURIComponent(pathToFileURL(base).href).length);
    return { kind: 'syntax', message: error.message, at: { path, line: Number(at[2]), column: caret.indexOf('^') + 1 || 1 } };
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
// its name, with what it imports written out.

function bunLoader(loader) {
  const { base, ask } = loader;
  const transpiler = new Bun.Transpiler({ loader: 'ts' });
  const fileOf = (path) => base + path.split('/').join(sep);
  const marked = (path, version) => fileOf(path).replace(/(\.m?[tj]s)$/, `.alu-g${version}$1`);
  const aluminium = Bun.fileURLToPath(loader.aluminium);
  const inPackage = (specifier) => Bun.fileURLToPath(new URL(specifier.slice('aluminium/'.length), loader.aluminium));

  /** The name to import `specifier` by, in the file `from`. */
  function target(version, from, specifier, wanted) {
    if (specifier === 'aluminium') return aluminium;
    if (specifier.startsWith('aluminium/')) return inPackage(specifier);
    if (isRelative(specifier)) {
      const { path, file } = resolveIn(loader, version, from, specifier);
      if (path === undefined) return file;
      wanted.push(path);
      return marked(path, version);
    }
    try {
      return Bun.resolveSync(specifier, fileOf(from).slice(0, fileOf(from).lastIndexOf(sep)));
    } catch {
      throw notFound(loader, version, from, specifier);
    }
  }

  /**
   * `text` with the names in its imports as `to` has them. Bun's parser says
   * what a module imports, but not where that is written; and the same name
   * may be in a string or a comment too. So each place that reads like the
   * name gets a mark of its own, and the parser says which marks it finds
   * imported: those are the places.
   */
  function withImports(text, to, refuse) {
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
    const done = new Set();
    const out = text.replace(places, (all, _, name) => {
      if (!marks.has(mark(n++))) return all;
      done.add(name);
      return JSON.stringify(to(name));
    });
    for (const name of names) if (!done.has(name)) refuse(name);
    return out;
  }

  return async (version) => {
    const wanted = [loader.entry];
    const modules = new Map();
    while (wanted.length > 0) {
      const path = wanted.pop();
      if (modules.has(path)) continue;
      modules.set(path, null);
      const text = withImports(
        loader.source(version, path) ?? '',
        (specifier) => target(version, path, specifier, wanted),
        (specifier) => {
          const message = `the name of the import of '${specifier}' has escapes in it: write it out`;
          throw known({ kind: 'resolve', message, version, at: { path, line: 1, column: 1 } });
        },
      );
      modules.set(path, text);
    }
    Bun.plugin({
      name: `aluminium version ${version}`,
      setup(build) {
        for (const [path, contents] of modules) build.module(marked(path, version), () => ({ contents, loader: 'ts' }));
      },
    });
    return import(marked(loader.entry, version));
  };
}

function bunFailure(error, base) {
  // Several syntax errors in one file come together.
  const first = error?.errors?.[0] ?? error;
  const { position } = first ?? {};
  if (!position?.file) return null;
  const file = position.file.replace(/\.alu-g\d+(\.m?[tj]s)$/, '$1');
  const path = (file.startsWith(base) ? file.slice(base.length) : file).split(sep).join('/');
  return { kind: 'syntax', message: first.message, at: { path, line: position.line, column: position.column } };
}
