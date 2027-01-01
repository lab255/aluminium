#!/usr/bin/env node
// alu-node: run an Aluminium app on Node.js.
//
//   alu-node run app.ts [--headless]
//   alu-node dev app.ts          (run it, and show each save of its files)
//
// Exit codes as for `alu`: 0 success, 1 the app failed or reported an
// uncaught error, 2 usage.

import { devCli } from '../host.js';
import { open, run } from '../index.js';

const usage = `usage: alu-node run <entry.ts|.tsx|.js|.jsx> [--headless]
       alu-node dev <entry.ts|.tsx|.js|.jsx> [options]`;
const [command, ...rest] = process.argv.slice(2);
const headless = rest.includes('--headless');
const files = rest.filter((a) => a !== '--headless');
if (command === 'dev') {
  const { runDev } = await devCli();
  process.exitCode = await runDev('alu-node', rest, {
    script: process.argv[1],
    client: new URL('../dev.js', import.meta.url).href,
    host: async () => ({ open, run, devMode: (await import('../dev.js')).devMode }),
  });
} else if (command !== 'run' || files.length !== 1 || rest.some((a) => a.startsWith('--') && a !== '--headless')) {
  process.stderr.write(`${usage}\n`);
  process.exitCode = 2;
} else {
  process.exitCode = await run(files[0], { headless });
}
