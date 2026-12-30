// Faults put in one at a time, and the test that has to find each:
//   node test/mutants.mjs [words of a fault's name]
// By hand, not in CI: after a change to the renderer, or to a test named here.
// Each runs in a copy of the packages, in a temporary directory.
import { spawn } from 'node:child_process';
import { cpSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const RENDERER = 'aluminium-react/renderer.js';
const SEAM = 'aluminium-ts/index.js';
const INDEX = 'aluminium-react/index.js';
const mutants = {
  'a handler of the first render': [RENDERER, 'return inst.props[prop]?.(value, more);', 'return (inst.oldest ??= inst.props)[prop]?.(value, more);', 'apps', '2, 7: counter'],
  'an event is not rendered before the next': [RENDERER, 'if (handling === 0) flush();', '', 'apps', '2, 7: counter'],
  'a window that closes does not unmount': [RENDERER, '    this._closed = true;', '    return;', 'traces', 'R6: a window closes'],
  'what is removed is not forgotten here': [RENDERER, '  seam.forget(inst.node);\n', '', 'lifetimes', '4: nothing is held after teardown'],
  'what is removed is not removed in the core': [RENDERER, '    seam.remove(child.node);\n    forget(child);\n  }\n}', '    forget(child);\n  }\n}', 'lifetimes', '4: nothing is held after teardown'],
  'a commit that fails leaves its nodes': [RENDERER, '      if (child.node !== null) seam.remove(child.node);\n', '', 'lifetimes', '5, 4: commit'],
  'what is followed is not ended': [SEAM, "    if (m.outsideScope) dispose(m.outsideScope, 'a view');\n    m.outsideScope = null;", '    m.outsideScope = null;', 'package', 'a signal given as a prop'],
  'a refused value is not put back': [RENDERER, '        answer(inst);\n', '', 'apps', '5, 7: form: Select'],
  'nor one that no handler answers': [RENDERER, 'if (!inst.view.user.has(event)) answer(inst);', '', 'apps', '5, 7: form: Slider'],
  'a first value counts at each render': [RENDERER, 'if (inst.first.has(name)) view.values.set(name, inst.first.get(name));', 'if (false) ;', 'package', 'a `default…` prop counts once'],
  'the words are written only once': [RENDERER, "if (inst.kind === 'Text' && inst.children.length > 0)", "if (inst.kind === 'Text' && inst.node === null && inst.children.length > 0)", 'apps', '2, 7: counter'],
  'a new child is put last': [RENDERER, '  else place(parent, child, nextOf(child));', '  else place(parent, child, null);', 'apps', '1, 2, 7: editor'],
  'a prop is not checked while rendering': [RENDERER, '    if (kind !== SLOT) componentOf(kind, props);\n', '', 'lifetimes', '5, 4: fraction'],
  'a slot for one takes two': [RENDERER, '  if (count > 1) throw', '  if (false) throw', 'lifetimes', '5, 4: second'],
  'the root of a closed window renders': [RENDERER, "    if (this._closed) throw new Error('render(): the window of this root is closed');\n", '', 'review', 'the root of a window'],
  'a name of the config is missing': [RENDERER, '  suspendOnActiveViewTransition() {},\n', '', 'host-config', 'host config'],
  'the first frame has a second batch': [RENDERER, '    this._show(this._element);\n  }', '    setTimeout(() => this._show(this._element));\n  }', 'apps', '7: counter: the first frame'],
  'a select with other items is as before': [SEAM, 'const other = isOther(old, view);', 'const other = false;', 'refusal', 'a choice on its way'],
  'a dialog is shown at each set-up': [INDEX, '      if (!there) return;\n', '', 'package', 'a dialog that goes in the turn'],
  'a signal is read once': [INDEX, '  return useSyncExternalStore(subscribe, () => signal.peek());', '  return signal.peek();', 'package', 'useSignal follows'],
};

const packages = fileURLToPath(new URL('../../', import.meta.url));
const target = join(packages, '../target/debug');
const env = {
  ...process.env,
  ALUMINIUM_NODE_ADDON: process.env.ALUMINIUM_NODE_ADDON ?? join(target, { darwin: 'libaluminium_node.dylib', win32: 'aluminium_node.dll' }[process.platform] ?? 'libaluminium_node.so'),
};
const dir = mkdtempSync(join(realpathSync(tmpdir()), 'react-mutants-'));

/** A copy of the packages, with their own `aluminium`; npm's others are linked. */
function copy(name) {
  const to = join(dir, name);
  for (const p of ['aluminium-ts', 'aluminium-node', 'aluminium-react']) {
    cpSync(join(packages, p), join(to, p), { recursive: true, filter: (from) => !/[\\/](node_modules|npm|dist)$/.test(from) });
  }
  cpSync(join(packages, 'aluminium-react/node_modules'), join(to, 'aluminium-react/node_modules'), { recursive: true, filter: (from) => !/[\\/]node_modules[\\/](aluminium|typescript|@typescript)$/.test(from) });
  symlinkSync(join(to, 'aluminium-ts'), join(to, 'aluminium-react/node_modules/aluminium'), 'junction');
  return to;
}
const run = (at, file, words) =>
  new Promise((done) => {
    const child = spawn(process.execPath, [join(at, `aluminium-react/test/${file}.test.mjs`), ...(words ? [words] : [])], { env });
    let said = '';
    for (const out of [child.stdout, child.stderr]) out.setEncoding('utf8').on('data', (text) => (said += text));
    const late = setTimeout(() => child.kill(), 90_000);
    child.on('close', (code) => {
      clearTimeout(late);
      const [, passed, failed] = /(\d+) passed, (\d+) failed\s*$/.exec(said) ?? [0, 0, 0];
      done({ code, passed: +passed, failed: +failed, why: /^FAIL [^\n]*\n([^\n]*)/m.exec(said)?.[1] ?? said.trim().split('\n').at(-1) });
    });
  });

const words = process.argv.slice(2).join(' ');
const queue = Object.entries(mutants).filter(([name]) => name.includes(words));
let bad = 0;
async function worker(_, n) {
  const at = copy(`copy${n}`);
  for (let next; (next = queue.shift()); ) {
    const [name, [file, from, to, test, which]] = next;
    const path = join(at, file);
    const text = readFileSync(path, 'utf8');
    if (text.split(from).length !== 2) {
      bad++;
      console.log(`NO PLACE   ${name}: its text is there ${text.split(from).length - 1} times`);
      continue;
    }
    const clean = await run(at, test, which);
    writeFileSync(path, text.replace(from, () => to));
    const broken = await run(at, test, which);
    writeFileSync(path, text);
    const found = clean.code === 0 && clean.passed > 0 && broken.code !== 0;
    if (!found) bad++;
    console.log(`${found ? 'found     ' : 'NOT FOUND '} ${name}: ${test}, "${which}": ${clean.passed} pass without it, ${broken.failed} fail with it. ${String(broken.why).slice(0, 110)}`);
  }
}
try {
  await Promise.all(Array.from({ length: 4 }, worker));
} finally {
  rmSync(dir, { recursive: true, force: true });
}
console.log(bad === 0 ? 'every fault was found' : `${bad} not found`);
process.exitCode = bad === 0 ? 0 : 1;
