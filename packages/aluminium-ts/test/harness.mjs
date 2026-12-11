// A minimal test harness that runs unchanged under Node and Bun (and needs
// no test-runner integration from either): register tests with `test`, then
// `await run()`. Failures set a non-zero exit code.

const tests = [];

/** Register a test. `fn` may be async. */
export function test(name, fn) {
  tests.push({ name, fn });
}

/** Run every registered test in order and print a summary. */
export async function run() {
  const runtime = typeof Bun !== 'undefined' ? `bun ${Bun.version}` : `node ${process.version}`;
  let failed = 0;
  for (const { name, fn } of tests) {
    try {
      await fn();
      console.log(`ok - ${name}`);
    } catch (e) {
      failed++;
      console.log(`not ok - ${name}`);
      console.log(String(e && e.stack ? e.stack : e).replace(/^/gm, '    '));
    }
  }
  console.log(`\n${tests.length - failed}/${tests.length} passed on ${runtime}`);
  if (failed > 0) process.exitCode = 1;
}
