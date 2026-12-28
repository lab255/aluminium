// Rust's canonical Windows paths and Node's file URLs name the same modules.
// Exercise the stack that identifies a signal, even on a non-Windows host.
import assert from 'node:assert/strict';
import { pathToFileURL } from 'node:url';
import { compileFunction } from 'node:vm';

globalThis[Symbol.for('aluminium.host')] = { attach() {} };
const { install } = await import('../../aluminium-ts/dev.js');
const { signal } = await import('../../aluminium-ts/index.js');

const root = '\\\\?\\C:\\alu dev\\';
const path = 'src/app.ts';
const url = pathToFileURL(root + 'src\\app.ts', { windows: true });
const text = "signal(0);\nthrow new Error('failed');";
const reads = [];
const app = install({
  root,
  entry: path,
  timers: [],
  mapStack: (stack) => stack,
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
