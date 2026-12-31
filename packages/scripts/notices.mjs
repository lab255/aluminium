// The notices of the code that is compiled into a native library: every Rust
// crate in it, the Rust standard library, and the icons. The packages that
// carry a library carry them as THIRD_PARTY_NOTICES.txt (stage.mjs).
//
//   node packages/scripts/notices.mjs <crate> [<rust triple>]     print them
//
// Each text is the one in the crate's own source. A crate that names a licence
// and has no text of it fails, unless licenses/ has the text (TEXT_OF).

import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../../', import.meta.url));

/** Crates without a licence text in their source, by the file in licenses/ that has it. */
const TEXT_OF = [
  [/^(objc2(-.*)?|block2|dispatch2)$/, 'objc2.txt'],
  [/^napi(-sys)?$/, 'napi.txt'],
  [/^serde-reflection$/, 'serde-reflection.txt'],
  [/^(webkit6|javascriptcore6)(-sys)?$/, 'webkit6.txt'],
  [/^webview2-com(-sys)?$/, 'webview2-com.txt'],
  // These are in `alu` only.
  [/^oxc([_-](?!browserslist).*)?$/, 'oxc.txt'],
  [/^oxc-browserslist$/, 'oxc-browserslist.txt'],
  [/^rquickjs(-.*)?$/, 'rquickjs.txt'],
  [/^(base64-simd|vsimd)$/, 'simd.txt'],
  [/^json-escape-simd$/, 'json-escape-simd.txt'],
];

/**
 * Compiled libraries in the source of a crate, which are linked in: they have a
 * licence of their own, that neither the crate's manifest nor `cargo deny`
 * tells. With the hash of the one that the texts are for, by the triple.
 */
const BUNDLED = [
  {
    crate: 'webview2-com-sys',
    // As of webview2-com-sys 0.39.1; its files are those of the SDK, byte for byte.
    name: "Microsoft's WebView2 loader (WebView2LoaderStatic.lib of Microsoft.Web.WebView2 1.0.3800.47)",
    files: {
      'x86_64-pc-windows-msvc': ['x64/WebView2LoaderStatic.lib', '89c6b872783b8f6c3cedbff618adb42082d455c615453ae10cfc753f1e8f25d8'],
      'aarch64-pc-windows-msvc': ['arm64/WebView2LoaderStatic.lib', '4a1ca4b518337c508aa0d778b220c6e59558fce21f4fd0d79a6ea944dd9d5208'],
    },
    texts: ['webview2-sdk-LICENSE.txt', 'webview2-sdk-NOTICE.txt'],
  },
];

/** Compiled files in the source of a crate that are not in any library of ours, and why. */
const NOT_LINKED = {
  'rquickjs-sys': ['vendor/wasi-libc/lib/libc.a'], // for wasm32-unknown-unknown (its build.rs)
};

/** The source of another project in a crate's: its name, and its text in the crate or in licenses/. */
const WITHIN = {
  'rquickjs-sys': ['QuickJS-ng (MIT)', (dir) => join(dir, 'quickjs/LICENSE')], // in `alu`
  'json-escape-simd': ['sonic-rs, in json-escape-simd (Apache-2.0)', () => join(root, 'packages/scripts/licenses/sonic-rs.txt')], // in `alu`
};

/** React, which `aluminium-js` has in it (react-bundle.mjs): the package's notices name what is theirs, with one text. */
function react() {
  const [, names, text] = /\n\n((?:\* .*\n)+)\n(MIT License\n[^]*)/.exec(read(join(root, 'packages/aluminium-react/THIRD_PARTY_NOTICES.md')));
  return [text, names.trim().split('\n').map((line) => `${line.slice(2)} (MIT)`)];
}

/** The compiled libraries below `dir`. */
export function compiled(dir) {
  return readdirSync(dir, { recursive: true }).map((path) => path.replaceAll('\\', '/')).filter((path) => /\.(lib|a|dll|dylib|so(\.\d+)*|o|obj)$/i.test(path));
}

/** What `BUNDLED` says of the crate in `dir`, once it is certain that it still says it of these files. */
export function bundled(crate, dir, triple) {
  const known = BUNDLED.find((b) => b.crate === crate);
  if (!known) {
    const found = compiled(dir).filter((file) => !NOT_LINKED[crate]?.includes(file));
    if (found.length) throw new Error(`${crate} has compiled libraries in its source (${found.join(', ')}): find out their licence, and add them to BUNDLED in packages/scripts/notices.mjs`);
    return null;
  }
  const [file, hash] = known.files[triple] ?? [];
  if (!file) throw new Error(`nobody has looked at what ${crate} links for ${triple} (BUNDLED in packages/scripts/notices.mjs)`);
  if (createHash('sha256').update(readFileSync(join(dir, file))).digest('hex') !== hash) {
    throw new Error(`${file} of ${crate} is another one than ${known.name}: take the licence and the notices of its version (BUNDLED in packages/scripts/notices.mjs)`);
  }
  return { name: known.name, texts: known.texts.map((name) => read(join(root, 'packages/scripts/licenses', name))) };
}

/** What the notices of a library for `os` have to have, and `text` has not. */
export function noticesFault(text, os) {
  const wanted = os === 'win32' ? BUNDLED[0].texts.map((name) => [name, read(join(root, 'packages/scripts/licenses', name))]) : [];
  for (const [name, part] of [['the Rust standard library', RUST], ...wanted]) {
    if (!text.replace(/\r\n/g, '\n').includes(part)) return `its notices are without ${name}`;
  }
  return null;
}

/** Of the licences to choose from, the first of these. */
const CHOICE = ['MIT', 'Apache', 'BSD', 'ISC', 'ZLIB'];

const cargo = (args) => execFileSync('cargo', args, { cwd: root, encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'inherit'] });

/** `name version` of every crate that is compiled into `crate` for `triple`. */
function crates(crate, triple) {
  const tree = cargo(['tree', '--color', 'never', '--locked', '-p', crate, '--target', triple, '-e', 'normal,no-proc-macro', '--prefix', 'none', '-f', '{p}']);
  const names = tree.split('\n').map((line) => /^(\S+) v(\S+)/.exec(line)).filter(Boolean).map(([, name, version]) => `${name} ${version}`);
  return [...new Set(names)].sort();
}

/** The licence texts in `dir`: all of them, or of alternatives the first of CHOICE. */
export function texts(dir, license, file) {
  const names = readdirSync(dir).filter((name) => /^(licen[cs]es?|copying|unlicense|notice|copyright)([-_.].*)?$/i.test(name) && !/\.(rs|html|toml)$/i.test(name));
  let found = names.filter((name) => existsSync(join(dir, name)) && !readdirSyncOrNull(join(dir, name)));
  if (file && !found.length) found = [file];
  if (/ OR |\//.test(license ?? '')) {
    for (const kind of CHOICE) {
      const one = found.filter((name) => name.toUpperCase().includes(kind.toUpperCase()));
      if (one.length) {
        found = [...one, ...found.filter((name) => /notice|copyright/i.test(name) && !one.includes(name))];
        break;
      }
    }
  }
  return found.sort().map((name) => read(join(dir, name)));
}

const read = (file) => readFileSync(file, 'utf8').replace(/\r\n/g, '\n').trim();

function readdirSyncOrNull(path) {
  try {
    return readdirSync(path);
  } catch {
    return null;
  }
}

const RUST = `Copyright (c) The Rust Project Contributors

Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.`;

/** The notices of `crate`'s library for `triple`. */
export function notices(crate, triple) {
  const metadata = JSON.parse(cargo(['metadata', '--format-version', '1', '--locked', '--filter-platform', triple]));
  const packages = new Map(metadata.packages.map((p) => [`${p.name} ${p.version}`, p]));
  /** Crates by the text they share. */
  const byText = new Map([
    [RUST, ['The Rust standard library (MIT OR Apache-2.0)']],
    [read(join(root, 'crates/aluminium-core/src/view/icons/LICENSE-lucide.txt')), ['Lucide icons (ISC, and MIT for those from Feather)']],
  ]);
  const without = [];
  for (const id of crates(crate, triple)) {
    const p = packages.get(id);
    if (!p) throw new Error(`cargo metadata does not know ${id}`);
    const dir = dirname(p.manifest_path);
    if (p.name === 'aluminium-js') byText.set(...react());
    // Our own code is under the package's own LICENSE.
    if (dir.startsWith(join(root, 'crates'))) continue;
    let found = texts(dir, p.license, p.license_file);
    const [, kept] = TEXT_OF.find(([names]) => names.test(p.name)) ?? [];
    if (!found.length && kept) found = [read(join(root, 'packages/scripts/licenses', kept))];
    if (!found.length) without.push(`${id} (${p.license})`);
    for (const text of found) byText.set(text, [...(byText.get(text) ?? []), `${id} (${p.license ?? 'see below'})`]);
    if (WITHIN[p.name]) {
      const [name, file] = WITHIN[p.name];
      byText.set(read(file(dir)), [name]);
    }
    const more = bundled(p.name, dir, triple);
    for (const text of more?.texts ?? []) byText.set(text, [more.name]);
  }
  if (without.length) throw new Error(`no licence text in the source of: ${without.join(', ')}`);
  const parts = [...byText].map(([text, whose]) => `${whose.join('\n')}\n\n${text}`);
  return `Third-party notices\n\nThis library has code and icons of these projects in it, each under the licence\nbelow its name. Where a project offers several licences, one of them is given.\n\n${parts.map((part) => `${'-'.repeat(78)}\n\n${part}\n`).join('\n')}`;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const [crate, triple = /host: (.*)/.exec(execFileSync('rustc', ['-vV'], { encoding: 'utf8' }))[1]] = process.argv.slice(2);
  process.stdout.write(notices(crate, triple));
}
