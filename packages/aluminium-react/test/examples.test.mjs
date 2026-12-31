// The examples against their twins of the signals API (examples/*.ts): the
// same session is played on both, and they show the same after every step.
// Bun runs the `.tsx` files; for Node they are compiled first, as docs/REACT.md
// says an app has to be.
import { spawnSync } from 'node:child_process';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { SESSIONS, wrap } from '../../aluminium-ts/test/example-sessions.mjs';
import { assert, HOST, shown, test, widgets } from './kit.mjs';

const { open } = await import(`../../aluminium-${HOST}/index.js`);
const here = fileURLToPath(new URL('..', import.meta.url));
const root = join(here, '../..');

if (HOST === 'node') {
  const tsc = join(dirname(createRequire(import.meta.url).resolve('typescript/package.json')), 'bin/tsc');
  const built = spawnSync(process.execPath, [tsc, '-p', join(here, 'examples/tsconfig.json')], { encoding: 'utf8' });
  assert.equal(built.status, 0, built.stdout + built.stderr);
}
const ours = (name) => join(here, HOST === 'node' ? `dist/${name}.js` : `examples/${name}.tsx`);

/** Play the session of examples/`name`.ts on `file`: what `see` saw at first and after every step. */
async function play(file, name, see) {
  const session = await open(file);
  try {
    const seen = [see(session)];
    const act = session.act.bind(session);
    session.act = async (command) => {
      const answer = await act(command);
      // A list selects as the button goes down; a component that is pressed waits for it to come up.
      if (command.phase !== 'down') seen.push([command.cmd, command.label ?? command.path ?? command.text ?? command.button, see(session)]);
      return answer;
    };
    await SESSIONS[`${name}.ts`](wrap(session));
    assert.equal(session.errors, 0, 'the app reported errors');
    return seen;
  } finally {
    await session.close();
  }
}

async function twins(name, see) {
  const signals = await play(join(root, `examples/${name}.ts`), name, see);
  const react = await play(ours(name), name, see);
  assert.ok(signals.length > 3);
  assert.deepEqual(react, signals);
}

for (const name of ['counter', 'temperature']) {
  test(`${name}.tsx shows what ${name}.ts does`, () => twins(name, shown));
}

test('showcase-notes.tsx does what showcase-notes.ts does', () =>
  // Its lists and its editor are others; the window, the note's title and the status bar are not.
  twins('showcase-notes', (session) => {
    const { windows } = session.command({ cmd: 'dump' });
    const all = widgets(session);
    const at = (label) => all.filter((w) => w.a11yLabel === label).map((w) => w.text);
    const status = all.map((w) => w.text).filter((t) => /^(\d+ notes?|Edited .*|Note moved to Trash|Moved to .*)$/.test(t));
    return { title: windows[0].title, note: at('Title'), status, asks: at('Folder name') };
  }));
