// Every test file on this host (Node or Bun), a few at a time:
//   node test/all.mjs    bun test/all.mjs
import { spawn } from 'node:child_process';
import { readdirSync } from 'node:fs';
import { availableParallelism } from 'node:os';
import { fileURLToPath } from 'node:url';

const here = fileURLToPath(new URL('.', import.meta.url));
const files = readdirSync(here).filter((f) => f.endsWith('.test.mjs')).sort();
const failed = [];

const one = (file) =>
  new Promise((done) => {
    const child = spawn(process.execPath, [here + file], { stdio: ['ignore', 'pipe', 'pipe'] });
    let said = '';
    for (const out of [child.stdout, child.stderr]) out.setEncoding('utf8').on('data', (text) => (said += text));
    child.on('close', (code, signal) => {
      console.log(`--- ${file}\n${said.trimEnd()}`);
      if (code !== 0) failed.push(`${file} (${signal ?? code})`);
      done();
    });
  });

const queue = [...files];
await Promise.all(Array.from({ length: Math.min(3, availableParallelism()) }, async () => {
  while (queue.length > 0) await one(queue.shift());
}));
console.log(failed.length === 0 ? `all ${files.length} test files passed` : `FAILED: ${failed.join(', ')}`);
process.exitCode = files.length > 0 && failed.length === 0 ? 0 : 1;
