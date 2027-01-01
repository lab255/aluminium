// What the test apps need of QuickJS, where quickjs.mjs asks by evaluating
// scripts. It starts an app by an entry that sets `testQuery` first.
const asked = new Map(globalThis.testQuery);
export const params = { get: (name) => asked.get(name) ?? null, has: (name) => asked.has(name) };

/** The host collects between the turns and sets this; there is no other way to ask for it. */
export const collected = () => globalThis.testBytes;

export const turn = () => new Promise((done) => setTimeout(done, 0));

// Its place in the program.
export const renderer = () => import('/alu:react/ours/renderer.js');

export function answer(run, log, held) {
  const answers = [];
  globalThis.testCall = async (id, call, args) => {
    try {
      answers.push({ id, value: await run(call, args) });
    } catch (e) {
      answers.push({ id, error: `${e}\n${e?.stack}` });
    }
  };
  globalThis.testAnswers = () => JSON.stringify(answers.splice(0));
  /** Once it has ended. */
  globalThis.testEnd = () => JSON.stringify({ log, held: held() });
}
