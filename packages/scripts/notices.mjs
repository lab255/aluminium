// The notices of the code that is compiled into a native library: every Rust
// crate in it, the Rust standard library, and the icons. The packages that
// carry a library carry them as THIRD_PARTY_NOTICES.txt (stage.mjs).
//
//   node packages/scripts/notices.mjs <crate> [<rust triple>]     print them
//
// Each text is the one in the crate's own source. A crate that names a licence
// and has no text of it fails, unless licenses/ has the text (TEXT_OF).

import { execFileSync } from 'node:child_process';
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
];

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
    // Our own code is under the package's own LICENSE.
    if (dir.startsWith(join(root, 'crates'))) continue;
    let found = texts(dir, p.license, p.license_file);
    const [, kept] = TEXT_OF.find(([names]) => names.test(p.name)) ?? [];
    if (!found.length && kept) found = [read(join(root, 'packages/scripts/licenses', kept))];
    if (!found.length) without.push(`${id} (${p.license})`);
    for (const text of found) byText.set(text, [...(byText.get(text) ?? []), `${id} (${p.license ?? 'see below'})`]);
  }
  if (without.length) throw new Error(`no licence text in the source of: ${without.join(', ')}`);
  const parts = [...byText].map(([text, whose]) => `${whose.join('\n')}\n\n${text}`);
  return `Third-party notices\n\nThis library has code and icons of these projects in it, each under the licence\nbelow its name. Where a project offers several licences, one of them is given.\n\n${parts.map((part) => `${'-'.repeat(78)}\n\n${part}\n`).join('\n')}`;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const [crate, triple = /host: (.*)/.exec(execFileSync('rustc', ['-vV'], { encoding: 'utf8' }))[1]] = process.argv.slice(2);
  process.stdout.write(notices(crate, triple));
}
