// The Bun adapter (main-native.js) over a stand-in C ABI that hands every
// app the same address, as the allocator may once alu_app_drive_headless
// has freed an AluApp: each launch must keep its own event callback and
// delivery count. Deterministic, unlike waiting for the real allocator.
// Run: bun packages/aluminium-bun/test/adapter.test.mjs
import assert from 'node:assert/strict';
import { CFunction, ptr } from 'bun:ffi';
import { createMainNative } from '../main-native.js';

const ADDRESS = 0x1000;
const callbacks = []; // [address, callback pointer], in installation order
let drivers = 0;
const fake = {
  newApp: () => ({ app: ADDRESS, handle: 0x2000 + callbacks.length }),
  setEventCallback(address, callback) {
    callbacks.push([address, callback]);
  },
  driveHeadless: () => ++drivers,
  driverCommand: () => 'null',
  driverFree() {},
  free() {},
  handleFree() {},
};
const native = createMainNative(fake);

/** Deliver one event batch through a callback the adapter installed. */
function deliver(callback, json) {
  const call = CFunction({ ptr: callback, args: ['ptr', 'ptr', 'usize'], returns: 'void' });
  const bytes = new TextEncoder().encode(json);
  call(null, ptr(bytes), bytes.length);
}

let failed = 0;
async function test(name, body) {
  try {
    await body();
    console.log(`ok   ${name}`);
  } catch (e) {
    failed++;
    console.log(`FAIL ${name}\n${e.stack || e}`);
  }
}

await test('two launches at one address keep their own callbacks and counts', () => {
  const heardA = [];
  const heardB = [];
  const a = native.createApp().app;
  native.forward(a, (json) => heardA.push(json));
  const driverA = native.drive(a);
  const b = native.createApp().app;
  native.forward(b, (json) => heardB.push(json));
  const driverB = native.drive(b);
  const [[addressA, callbackA], [addressB, callbackB]] = callbacks;
  assert.equal(addressA, addressB, 'the stand-in reuses the address');
  assert.notEqual(callbackA, callbackB);

  deliver(callbackB, '["b1"]');
  assert.equal(native.delivered(b), 1);
  // A ends: its callback goes, B's stays, and B's count is untouched.
  driverA.free();
  assert.equal(native.delivered(b), 1, "ending A reset B's delivery count");
  deliver(callbackB, '["b2"]');
  assert.equal(native.delivered(b), 2);
  assert.deepEqual(heardB, ['["b1"]', '["b2"]']);
  assert.deepEqual(heardA, []);
  driverB.free();
});

console.log(`${failed ? 0 : 1} passed, ${failed} failed`);
if (failed) process.exitCode = 1;
