#!/usr/bin/env bun
// alu-bun: run an Aluminium app on Bun.
//
//   alu-bun run app.ts [--headless] [--winui[=folder]]
//   alu-bun dev app.ts          (run it, and show each save of its files)
//
// Exit codes as for `alu`: 0 success, 1 the app failed or reported an
// uncaught error, 2 usage.

import { devCli, winuiArgument } from '../host.js';
import { open, run } from '../index.js';

const usage = `usage: alu-bun run <entry.ts|entry.js> [--headless] [--winui[=<folder>]]
       alu-bun dev <entry.ts|entry.js> [options]`;
const [command, ...rest] = process.argv.slice(2);
const headless = rest.includes('--headless');
const { rest: others, windows } = winuiArgument(rest.filter((a) => a !== '--headless'));
if (command === 'dev') {
  const { runDev } = await devCli();
  process.exitCode = await runDev('alu-bun', rest, {
    script: process.argv[1],
    // For whole stacks, by which dev mode knows whose code asks for something.
    env: { BUN_JSC_useTailCalls: '0' },
    client: new URL('../dev.js', import.meta.url).href,
    host: async () => ({ open, run, devMode: (await import('../dev.js')).devMode }),
  });
} else if (command !== 'run' || others.length !== 1 || others[0].startsWith('--')) {
  process.stderr.write(`${usage}\n`);
  process.exitCode = 2;
} else {
  process.exitCode = await run(others[0], { headless, windows });
}
