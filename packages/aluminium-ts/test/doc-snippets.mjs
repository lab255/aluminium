// Typecheck the complete programs in the docs: every ```ts block whose
// first line is an `import`. Other blocks are signature listings or
// fragments and are left alone. Run by `npm run typecheck`.
//
// Each program is written to its own file in a scratch directory and
// compiled as a module, with the settings the examples use.

import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const pkg = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const root = resolve(pkg, '../..');
const sources = ['docs/TYPESCRIPT.md', 'packages/aluminium-ts/README.md'];

/** `{ file, line, indent, code }` for every complete ```ts program in `file`. */
function programs(file) {
  const text = readFileSync(join(root, file), 'utf8');
  const lines = text.split(/\r?\n/);
  const found = [];
  for (let i = 0; i < lines.length; i++) {
    const open = /^( *)```(ts|typescript)\s*$/.exec(lines[i]);
    if (!open) continue;
    const indent = open[1];
    const body = [];
    let j = i + 1;
    while (j < lines.length && lines[j] !== `${indent}\`\`\``) {
      body.push(lines[j].startsWith(indent) ? lines[j].slice(indent.length) : lines[j]);
      j++;
    }
    if (j === lines.length) throw new Error(`${file}:${i + 1}: unterminated code block`);
    if (body[0]?.startsWith('import ')) found.push({ file, line: i + 2, indent: indent.length, code: body.join('\n') });
    i = j;
  }
  return found;
}

const snippets = sources.flatMap(programs);
if (snippets.length === 0) throw new Error('no ```ts programs found in the docs');

const dir = mkdtempSync(join(tmpdir(), 'alu-doc-snippets-'));
try {
  const names = snippets.map((snippet, n) => {
    const name = `snippet${n}.ts`;
    writeFileSync(join(dir, name), `${snippet.code}\nexport {};\n`);
    return name;
  });
  writeFileSync(
    join(dir, 'tsconfig.json'),
    JSON.stringify({
      compilerOptions: {
        target: 'ES2022',
        module: 'ESNext',
        moduleResolution: 'bundler',
        strict: true,
        noEmit: true,
        lib: ['ES2022'],
        types: [],
        paths: { aluminium: [join(pkg, 'index.d.ts')], 'aluminium/*': [join(pkg, '*')] },
      },
      files: [...names, join(pkg, 'globals.d.ts')],
    }),
  );
  // `exports` hides bin/, so find it from the package manifest.
  const manifest = createRequire(import.meta.url).resolve('typescript/package.json');
  const tsc = join(dirname(manifest), JSON.parse(readFileSync(manifest, 'utf8')).bin.tsc);
  const result = spawnSync(process.execPath, [tsc, '-p', join(dir, 'tsconfig.json'), '--pretty', 'false'], {
    encoding: 'utf8',
  });
  if (result.error) throw result.error;
  // Point diagnostics back at the Markdown: `snippetN.ts(l,c)` becomes
  // `docs/FILE.md:line:column`.
  const output = `${result.stdout}${result.stderr}`.replace(
    /(?:[^\s(]*[\\/])?snippet(\d+)\.ts\((\d+),(\d+)\)/g,
    (_, n, l, c) => {
      const snippet = snippets[Number(n)];
      return `${snippet.file}:${snippet.line + Number(l) - 1}:${snippet.indent + Number(c)}`;
    },
  );
  if (result.status !== 0) {
    process.stderr.write(output);
    process.exitCode = 1;
  } else {
    const where = sources.map((s) => relative(pkg, join(root, s))).join(', ');
    console.log(`${snippets.length} doc programs typecheck (${where})`);
  }
} finally {
  rmSync(dir, { recursive: true, force: true });
}
