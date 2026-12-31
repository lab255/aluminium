// Rust's canonical Windows paths and Node's file URLs name the same modules.
// Exercise the stack that identifies a signal, even on a non-Windows host.
import assert from 'node:assert/strict';
import { pathToFileURL } from 'node:url';
import { compileFunction } from 'node:vm';

globalThis[Symbol.for('aluminium.host')] = { attach() {} };
const { install } = await import('../../aluminium-ts/dev.js');
const { signal } = await import('../../aluminium-ts/index.js');

const root = process.argv[2] === 'UNC' ? '\\\\?\\UNC\\SERVER\\share\\alu dev\\' : '\\\\?\\C:\\alu dev\\';
const path = 'src/App.ts';
// Bun's names have no scheme, and backslashes.
const onBun = `${root}src\\App.alu-g0.tsx`;
const url = pathToFileURL(root + 'src\\App.ts', { windows: true });
const text = "signal(0);\nthrow new Error('failed');";
const reads = [];
const app = install({
  root,
  entry: path,
  timers: [],
  mapStack: (stack) => stack + `\n    at async ${url}?alu-gen=0:3:9\n    at far (${onBun}:4:5)`,
  failure: () => null,
  reply() {},
  source(version, file) {
    reads.push([version, file]);
    return file === path ? text : null;
  },
  load(mark) {
    compileFunction(text, ['signal'], { filename: `${url}?alu-gen=${mark}` })(signal);
  },
});
const error = await app.first().catch((e) => e.dev);
assert.deepEqual(reads, [[0, path]]);
assert.deepEqual(error.at, { path, line: 2, column: 7 });
assert.deepEqual(error.stack.slice(-2), [{ path, line: 3, column: 9 }, { function: 'far', path: 'src/App.tsx', line: 4, column: 5 }]);
