// A program with one or two apps in WinUI, for host_drive.rs, which uses it
// from outside: node|bun main.mjs <case>. `package.json` and `winui/` beside
// it are .github/scripts/run-winui-hosts.sh's.
import { writeSync } from 'node:fs';

const what = process.argv[2];
const { run } = process.versions.bun ? await import('@able.online/aluminium-bun') : await import('@able.online/aluminium-node');
const windows = what === 'plain' ? undefined : { winui: true };

const app = async (title) => {
  const url = new URL('app.mjs', import.meta.url);
  url.searchParams.set('title', title);
  const code = await run(url, { windows });
  // The host's own loop goes on after an app.
  await new Promise((done) => setTimeout(done, 200));
  writeSync(1, `SAY ${title} returned ${code}\n`);
  return code;
};

let code = await app('Probe One');
if (what === 'two') code += await app('Probe Two');
if (what === 'broken') code += await app('Probe Broken');
// What the exit code is when nobody ends WinUI: the driver has to see that.
if (what === 'left-up') process.removeAllListeners('exit');
if (what === 'main-exit') process.exit(5);
if (what === 'main-throws') throw new Error('meant: the program throws');
process.exitCode = code;
