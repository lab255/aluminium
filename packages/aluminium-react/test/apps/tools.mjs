// What the test apps offer the tests, by name (`session.app` in kit.mjs), and
// what stands between the app and the core: a log of the batches, a refusal put
// at a chosen place of one, and events held back.
import { __coverage } from '@able.online/aluminium';

// `alu` has no worker, and none of Node's modules.
const host = await import(typeof process === 'undefined' ? './host.quickjs.mjs' : './host.worker.mjs');

/** What the test asked for in the entry's query: `get(name)` and `has(name)`. */
export const { params } = host;
/** Bytes in use after a collection. */
export const { collected } = host;
/** Resolves in a later turn of the event loop. */
export const { turn } = host;
/** The package's renderer.js, which apps have no name for. */
export const { renderer } = host;

/** What the app did, in order. */
export const log = [];
/** What was printed as a warning or an error. */
const told = [];
for (const how of ['warn', 'error']) {
  console[how] = (first, ...more) => told.push([how, first instanceof Error ? first.message : [first, ...more].map(String).join(' ')]);
}

/** The errors that the package told the host of. */
const reported = [];
__coverage.watchReports((context, error) => reported.push(`${context}: ${error?.message ?? error}`));

/** Every batch, as JSON: first that of the first frame. */
const sent = [];
let made = 0; // the highest node of the batches that were forgotten
const refusals = [];
let inject = null; // { skip, at, times, lose, op }
let injected = null;
let spoilt = null; // { prop, how, times }
let holding = null; // the batches of events held back
let probing = null; // refusals that `audit` asks for

/** An op that the core always refuses. */
const NOBODY = 987654321;
const REFUSED = { RemoveNode: { id: NOBODY } };

/** An op in place of `op`, which the host cannot read: 'named', it can still read
 *  what the op is called and which node it is about, if it says more than that.
 *  'strange': the node, but not what to do with it. */
function unread(op, how) {
  const [[name, { id, child, name: prop, ...more }]] = Object.entries(op);
  if (how !== 'named') return { NoSuchOp: how === 'strange' ? { id: id ?? child } : {} };
  if (name.startsWith('Insert')) return { [name]: { child } };
  const said = prop !== undefined || Object.keys(more).length > 0;
  return { [name]: said && !name.includes('Timer') ? { id, name: prop } : {} };
}
let garbled = false;
let lost = null; // { text, how, times, seen }

__coverage.watchSent((json) => {
  sent.push(json);
  if (garbled) {
    garbled = false;
    return `${json.slice(0, -1)},{"SetProp":]`;
  }
  if (lost !== null && lost.times > 0 && json.includes(lost.text)) {
    const { text, how } = lost;
    let found = false;
    const ops = JSON.parse(json).map((op) => (JSON.stringify(op).includes(text) ? ((found = true), unread(op, how)) : op));
    if (found && --lost.times === 0 && lost.then) lost = { text: lost.then, how, times: 1 };
    return JSON.stringify(ops);
  }
  if (spoilt !== null) {
    const { prop, how } = spoilt;
    const bad = how === 'refused' ? { Number: -0.5 } : { InvalidVariant: 1 };
    const ops = JSON.parse(json);
    let found = false;
    for (const { SetCompositeProp: one, SetRecord: record } of ops) {
      if (one?.name === prop) [one.value, found] = [bad, true];
      for (const part of record?.props ?? []) if (part[0] === prop) [part[1], found] = [bad, true];
    }
    if (found && --spoilt.times === 0) spoilt = null;
    return found ? JSON.stringify(ops) : undefined;
  }
  if (inject === null || inject.skip-- > 0) return undefined;
  const ops = JSON.parse(json);
  injected ??= [...ops];
  if (inject.lose) ops.splice(inject.at, 1, unread(ops[inject.at], inject.lose));
  else ops.splice(inject.at, 0, inject.op);
  if (--inject.times === 0) inject = null;
  return JSON.stringify(ops);
});
const plain = (events) =>
  events.filter(({ Rejected }) => {
    if (!Rejected) return true;
    if (probing && !Rejected.batch) return probing(Rejected.error);
    refusals.push(Rejected.error);
    return true;
  });
__coverage.watchEvents((events) => {
  if (holding === null) return plain(events);
  if (events.length > 0) holding.push(events);
  return [];
});

/**
 * Wait until `done()`, with a collection after each turn. A weak reference says
 * nothing before its object was collected, and JavaScriptCore keeps for a while
 * what an old word on the stack looks like. What is really kept is there still
 * after `ms`, and the test then says what.
 */
export async function untilCollected(done, ms = 5000) {
  const end = performance.now() + ms;
  do {
    await new Promise((next) => setTimeout(next, 5));
    collected();
  } while (!done() && performance.now() < end);
}

/** The highest number that a node was made with. */
const highest = () => sent.reduce((top, b) => Math.max(top, ...[...b.matchAll(/"CreateNode":\{"id":(\d+)/g)].map((m) => +m[1])), made);

/** Ask the core itself which nodes it has, against those that the binding has:
 *  `lost` are only here, `leaked` only there. It removes the leaked. */
async function audit() {
  const here = __coverage.nodes();
  const top = Math.max(0, ...here.keys(), highest());
  const others = Array.from({ length: top }, (_, i) => i + 1).filter((id) => !here.has(id));
  const { send } = globalThis[Symbol.for('aluminium.host')];
  const unknown = new Set();
  await new Promise((done) => {
    probing = ({ UnknownNode: id }) => {
      if (id === NOBODY) done();
      else unknown.add(id);
      return false;
    };
    for (const [id, mask] of here) send(JSON.stringify([{ Listen: { id, events: mask } }]));
    for (const id of others) send(JSON.stringify([{ RemoveNode: { id } }]));
    send(JSON.stringify([REFUSED]));
  });
  probing = null;
  return { here: here.size, lost: [...here.keys()].filter((id) => unknown.has(id)), leaked: others.filter((id) => !unknown.has(id)) };
}

const api = {
  hold() {
    holding = [];
  },
  /** Give the app what was held: as one batch, or each as it came. The events called
   *  `first` come before the others. */
  release(asOne, first = null) {
    const held = first === null ? holding : [holding.flat().toSorted((a, b) => (first in b) - (first in a))];
    holding = null;
    for (const events of asOne ? [held.flat()] : held) __coverage.dispatch(events);
  },
  waiting: () => holding.length,
  /** Refuse op `at` of the batch after the next `skip`, and of the `times` - 1 after it.
   *  `lose`: the op that is there does not arrive: see `unread`. `op`: that one, instead. */
  inject(skip, at, times = 1, lose = null, op = REFUSED) {
    inject = { skip, at, times, lose, op };
    injected = null;
  },
  /** The next `times` batches that write `prop` do not bring it: 'refused' by the core, or 'unreadable' for the host. */
  spoil(prop, how, times = Infinity) {
    spoilt = prop && { prop, how, times };
  },
  /** In the next `times` batches with such ops, no op that has `text` in its JSON arrives. */
  lose(text, how, times = Infinity, then = null) {
    lost = text && { text, how, times, then };
  },
  /** No host can read the next batch. */
  garble: () => void (garbled = true),
  /** The batch that was refused, without the op put in it; or null. */
  injected: () => injected,
  /** Keep nothing of what was sent, in a test of what else is kept. */
  forgetSent() {
    made = highest();
    sent.length = 0;
  },
  mark: () => sent.length,
  since: (mark) => sent.slice(mark).map((b) => JSON.parse(b)),
  refusals: () => refusals,
  audit,
  held: __coverage.held,
  told: () => told,
  reported: () => reported,
  log: () => log,
  clearLog: () => void log.splice(0),
};
export const offer = (more) => Object.assign(api, more);

host.answer(async (call, args) => {
  const value = await api[call](...args);
  // What it asked for is rendered and sent by then.
  await turn();
  return value;
}, log, __coverage.held);
