// Typecheck the complete programs in docs/REACT.md: each ```tsx block whose
// first line is an `import`. Run by `npm run typecheck`.
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = fileURLToPath(new URL('..', import.meta.url));
const text = readFileSync(join(here, '../../docs/REACT.md'), 'utf8').replace(/\r\n/g, '\n');
const programs = [...text.matchAll(/^```tsx\n(import [^]*?)^```$/gm)];
if (programs.length < 4) throw new Error(`only ${programs.length} programs found in docs/REACT.md`);

// In the package, so that they import it by its name.
mkdirSync(join(here, 'dist'), { recursive: true });
const dir = mkdtempSync(join(here, 'dist/docs-'));
try {
  for (const { 1: code, index } of programs) {
    // Named after the line it starts at.
    writeFileSync(join(dir, `line${text.slice(0, index).split('\n').length + 1}.tsx`), code);
  }
  writeFileSync(join(dir, 'tsconfig.json'), JSON.stringify({ extends: '../../test/tsconfig.json', include: ['*.tsx', '../../../aluminium-ts/globals.d.ts'] }));
  const tsc = join(dirname(createRequire(import.meta.url).resolve('typescript/package.json')), 'bin/tsc');
  const { status } = spawnSync(process.execPath, [tsc, '-p', dir], { stdio: 'inherit' });
  if (status !== 0) process.exitCode = 1;
  else console.log(`docs/REACT.md: ${programs.length} programs typecheck`);
} finally {
  rmSync(dir, { recursive: true, force: true });
}
