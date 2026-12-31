#!/usr/bin/env bun
// alu-bun: run an Aluminium app on Bun.
//
//   alu-bun run app.ts [--headless]
//   alu-bun dev app.ts          (run it, and show each save of its files)
//
// Exit codes as for `alu`: 0 success, 1 the app failed or reported an
// uncaught error, 2 usage.

import { open, run } from '../index.js';

const usage = `usage: alu-bun run <entry.ts|entry.js> [--headless]
       alu-bun dev <entry.ts|entry.js> [options]`;
const [command, ...rest] = process.argv.slice(2);
const headless = rest.includes('--headless');
const files = rest.filter((a) => a !== '--headless');
if (command === 'dev') {
  const { runDev } = await import('@able.online/aluminium/host/dev-cli.js').catch(() => import('../../aluminium-ts/host/dev-cli.js'));
  process.exitCode = await runDev('alu-bun', rest, {
    script: process.argv[1],
    // For whole stacks, by which dev mode knows whose code asks for something.
    env: { BUN_JSC_useTailCalls: '0' },
    client: new URL('../dev.js', import.meta.url).href,
    host: async () => ({ open, run, devMode: (await import('../dev.js')).devMode }),
  });
} else if (command !== 'run' || files.length !== 1 || rest.some((a) => a.startsWith('--') && a !== '--headless')) {
  process.stderr.write(`${usage}\n`);
  process.exitCode = 2;
} else {
  process.exitCode = await run(files[0], { headless });
}
