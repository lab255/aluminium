// An app of its own that ends as its argument says, by the host (`stop`) or
// with its last window (`close`), and then announces. Prints what it was
// told and the announcements that were sent, as JSON (commands.test.mjs).

let runtime;
const announced = [];
globalThis[Symbol.for('aluminium.host')] = {
  attach: (to) => (runtime = to),
  send: (batch) => announced.push(...JSON.parse(batch).flatMap((op) => (op.Announce ? [op.Announce.message] : []))),
  report: (context, error) => console.error(context, error),
  teardown() {},
  platform: 'macos',
};
const { announce, run, Text, useWindow } = await import('../../index.js');
let window;
run({ title: 'one' }, () => {
  window = useWindow();
  return Text('');
});
runtime.loaded();
runtime.capabilities(JSON.stringify({ announcements: true }));
runtime.start();
const said = [announce('While it runs')];
if (process.argv[2] === 'stop') runtime.stop();
else runtime.dispatch([{ Window: { window: 1, kind: 'CloseRequested' } }]);
said.push(announce(''), announce('Late'), announce('Late', { priority: 'assertive' }), announce('Late', { window }));
console.log(JSON.stringify({ said, announced }));
