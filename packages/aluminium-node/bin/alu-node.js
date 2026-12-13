#!/usr/bin/env node
// alu-node: run an Aluminium app on Node.js.
//
//   alu-node run app.ts [--headless]
//
// Exit codes as for `alu run`: 0 success, 1 the app failed or reported an
// uncaught error, 2 usage.

import { run } from '../index.js';

const usage = 'usage: alu-node run <entry.ts|entry.js> [--headless]';
const [command, ...rest] = process.argv.slice(2);
const headless = rest.includes('--headless');
const files = rest.filter((a) => a !== '--headless');
if (command !== 'run' || files.length !== 1 || rest.some((a) => a.startsWith('--') && a !== '--headless')) {
  process.stderr.write(`${usage}\n`);
  process.exitCode = 2;
} else {
  process.exitCode = await run(files[0], { headless });
}
