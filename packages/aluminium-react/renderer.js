// The React renderer: React's elements become Aluminium's components.
//
// - React alone matches. An `Instance` is a record in JavaScript until what it
//   is in is placed under a node that is there. Then its nodes are made detached
//   and attached last. A render that React throws away sends nothing.
// - Props are checked while React renders, by the `aluminium` package. Which are
//   handlers, which are two-way, what they are on the wire and what a slot takes
//   is known there alone (`__renderer` in its index.js).
// - A commit queues ops; they go in one batch at the end of the turn. An op
//   that the core refuses is skipped alone. What it was about is made good once,
//   from what React has by then ("Refused ops" below).
// - A window or a dialog owns what is in it. When it goes, so does all of that,
//   and none of it is taken out one by one.
import * as React from 'react';
import Reconciler from 'react-reconciler';
import { ConcurrentRoot, DefaultEventPriority, DiscreteEventPriority, NoEventPriority } from 'react-reconciler/constants.js';
import * as aluminium from 'aluminium';

const seam = aluminium.__renderer;

const WORDS = '#text'; // a string in a <Text>: a part of that Text's `text`
/** The children of a slot that is a prop. Its only props are `name` and `children`. */
export const SLOT = '#slot';

class Instance {
  constructor(kind, props) {
    this.kind = kind;
    this.props = props;
    this.parent = null;
    this.children = [];
    this.node = null; // the binding's, while there is one
    this.view = null; // what that shows
    this.listeners = null; // one function for each event, for its life
    this.answering = null; // two-way props the user changed, which are not written yet
    this.first = null; // two-way props that only had a first value, and it
    this.handle = null; // for refs
    this.mayGo = false; // see `madeFor`
    this.portals = null; // what is shown in it from elsewhere, by slot
    this.hidden = false; // by Suspense or Activity
    this.made = 0; // the number of the batch that made its node
    this.sent = 0; // and of the last one that had an op for it
    this.repair = null; // the last one it had: { batch, anew }
    this.broken = null; // that, if it was refused as well
    this.said = null; // what the app was told of that
  }
}

/**
 * Where React puts the children of a root or a portal: a node of the core's,
 * once there is one, or a slot of an instance. Without a node, what is put in
 * is only kept.
 */
export class Container {
  constructor(owner = null, slot = undefined) {
    this.owner = owner; // the instance whose slot it is
    this.slot = slot;
    this.id = null; // the node of a window or a dialog
    this.win = null;
    this.children = [];
    this.fills = false; // whether what is in it fills a window
  }
  /** The node `id` of the window `win` is there: what waited is put in. */
  open(id, win) {
    this.id = id;
    this.win = win;
    for (const child of this.children) place(this, child, null);
  }
  /** It is going, and takes its nodes along. */
  close() {
    this.id = null;
    for (const child of this.children) forget(child);
  }
}

// ---------------------------------------------------------------------------
// Props to the package's component.

/** By props object, what they were checked to be: the commit takes it. */
const checked = new WeakMap();

/** The component of these props, and the first values that `default…` props give. */
function componentOf(kind, props) {
  const known = checked.get(props);
  if (known?.kind === kind) return known;
  if (!(kind in aluminium.ui)) throw new TypeError(`<${kind}> is nothing that Aluminium shows: its components are the exports of @aluminium/react`);
  const { reported } = seam.events(kind);
  const given = {};
  const first = new Map();
  for (const name in props) if (!NOT_ITS_OWN.has(name) && props[name] !== undefined) given[name] = props[name];
  for (const { name } of reported.values()) {
    const byDefault = `default${name[0].toUpperCase()}${name.slice(1)}`;
    if (!(byDefault in given)) continue;
    if (given[name] === undefined) first.set(name, given[byDefault]);
    delete given[byDefault];
  }
  // Its words are children, which are not there yet.
  if (kind === 'Text' && given.text === undefined) given.text = '';
  const made = { kind, first, view: seam.component(kind, Object.assign(given, Object.fromEntries(first))) };
  if (props[THEME] !== undefined) made.view.theme = props[THEME];
  checked.set(props, made);
  return made;
}
/** The theme of the scope around, given by the component to its element. */
export const THEME = '#theme';
const NOT_ITS_OWN = new Set(['children', 'ref', 'autoFocus', THEME]);

/** What `inst` shows now, with what is the instance's own. */
function viewOf(inst) {
  const { view, first } = componentOf(inst.kind, inst.props);
  // An element may be shown twice, with one props object.
  checked.delete(inst.props);
  const { reported } = seam.events(inst.kind);
  for (const event of view.user.keys()) view.user.set(event, listener(inst, event));
  for (const [event, { name }] of reported) {
    if (first.has(name) || (inst.first?.has(name) && !view.values.has(name))) {
      // Only its first value counts, also when that is taken away: from then on
      // it is the user's. What the app said until now goes on as that.
      inst.first ??= new Map();
      const last = inst.node === null ? undefined : inst.view.values.get(name);
      if (!inst.first.has(name)) inst.first.set(name, last === undefined || typeof last?.get === 'function' ? first.get(name) : last);
      view.values.set(name, inst.first.get(name));
    } else {
      // The app says it from now on, also where that is what it was at first.
      if (inst.first?.delete(name)) (inst.answering ??= new Set()).add(name);
      // One that shows what the app says has to hear of the user, also where the app does not.
      if (view.values.has(name) && !view.writeback.has(event)) view.writeback.set(event, () => changed(inst, event, name));
    }
  }
  if (inst.kind === 'Text' && inst.children.length > 0) view.values.set('text', wordsOf(inst));
  if (inst.hidden && canHide(inst.kind)) view.client.set('Hidden', true);
  if (inst.handle !== null) view.handle = inst.handle;
  return inst.parent instanceof Container && inst.parent.fills ? seam.fill(view) : view;
}

const wordsOf = (inst) => inst.children.filter((c) => !c.hidden).map((c) => c.props.text).join('');

const hideable = new Map();
function canHide(kind) {
  if (!hideable.has(kind)) hideable.set(kind, takesProp(kind, 'hidden', true));
  return hideable.get(kind);
}
function takesProp(kind, name, value) {
  try {
    seam.component(kind, { [name]: value });
    return true;
  } catch (e) {
    return !String(e.message).includes(`has no prop '${name}'`);
  }
}

// ---------------------------------------------------------------------------
// Events.

/** How many handlers run now: what they ask for is rendered after them. */
let handling = 0;

/**
 * One function for each event of an instance: it calls what the committed props
 * have. What that asks for is rendered and committed before the next event.
 */
function listener(inst, event) {
  inst.listeners ??= new Map();
  let run = inst.listeners.get(event);
  if (run === undefined) {
    const [[prop]] = [...seam.events(inst.kind).handlers].filter(([, e]) => e === event);
    run = (value, more) => {
      const before = priority;
      priority = DiscreteEventPriority;
      handling++;
      try {
        return inst.props[prop]?.(value, more);
      } finally {
        handling--;
        priority = before;
        if (handling === 0) flush();
        answer(inst);
      }
    };
    inst.listeners.set(event, run);
  }
  return run;
}

/** The user changed the two-way prop `name`, which shows what the app says. */
function changed(inst, event, name) {
  (inst.answering ??= new Set()).add(name);
  if (!inst.view.user.has(event)) answer(inst);
}

/** The control shows what the props say, whatever the user did and the app made of it. */
function answer(inst) {
  const names = inst.answering;
  inst.answering = null;
  if (names !== null && names.size > 0 && inst.node !== null) seam.patch(inst.node, inst.view, names);
}

// ---------------------------------------------------------------------------
// Nodes.

/** Where the children of `parent` go: `{ id, slot }`, or null while that is not there. */
function placeOf(parent) {
  if (parent instanceof Container) {
    if (parent.owner === null) return parent.id === null ? null : { id: parent.id, slot: undefined, win: parent.win };
    return inside(parent.owner, parent.slot);
  }
  return parent.kind === SLOT ? inside(parent.parent, parent.props.name) : inside(parent, seam.slots(parent.kind).main);
}
const inside = (inst, slot) => (inst === null || inst.node === null ? null : { id: inst.node.id, slot, win: inst.node.win });

/** Make the nodes of `inst` and of all that is in it, detached. */
function make(inst, win) {
  if (inst.kind !== SLOT) {
    inst.view = viewOf(inst);
    inst.node = seam.mount(inst.view, win);
    shownBy.set(inst.node.id, inst);
  }
  for (const child of inst.children) if (child.kind !== WORDS) placeNew(inst, child);
  for (const portal of inst.portals?.values() ?? []) for (const child of portal.children) placeNew(portal, child);
}
/** Put `child` last among those that are there. */
const placeNew = (parent, child) => place(parent, child, forOne(parent) === null ? null : nextOf(child));

/** Put `child` in `parent`, or move it. Its nodes are made if there are none. */
function place(parent, child, before) {
  const at = placeOf(parent);
  if (at === null) return;
  if (child.kind === SLOT) {
    if (child.children.some((c) => c.node === null)) make(child, at.win);
    return;
  }
  if (child.node === null) {
    try {
      make(child, at.win);
    } catch (e) {
      // Nothing of a commit that failed stays, in the core or here.
      unplace(child);
      throw e;
    }
  }
  seam.place(at.id, at.slot, child.node, before);
  if (!child.hidden) sinkOthers(child);
}

/** Of several that are hidden beside `inst`, all come after it. */
function sinkOthers(inst) {
  const others = besides(inst);
  if (others.length > 0) crowded.set(...forOne(inst.parent));
  if (others.length < 2) return;
  const { id, slot } = placeOf(inst.parent);
  for (const other of others) seam.place(id, slot, other.node, null);
}

/** The node of `inst` is gone in the core, with all that was in it. */
function forget(inst) {
  for (const child of inst.children) forget(child);
  for (const portal of inst.portals?.values() ?? []) for (const child of portal.children) forget(child);
  if (inst.node === null) return;
  shownBy.delete(inst.node.id);
  seam.forget(inst.node);
  inst.node = null;
  inst.answering = null;
  inst.repair = inst.broken = null;
}

function unplace(child) {
  if (child.kind === SLOT) child.children.forEach(unplace);
  else if (child.node !== null) {
    leave(child);
    forget(child);
  }
}

/** Whether the core has a node for it, as far as anybody knows. */
const isThere = (inst) => inst.node !== null && !inst.broken?.anew;

/** The slot for one view that is `parent`, or that it is in: `[owner, name]`; else null. */
function forOne(parent) {
  const [owner, name] =
    parent instanceof Container ? [parent.owner, parent.slot] : parent.kind === SLOT ? [parent.parent, parent.props.name] : [parent, seam.slots(parent.kind).main];
  return owner !== null && seam.slots(owner.kind).all.find((slot) => slot.name === name)?.single ? [owner, name] : null;
}

/** All that React has in the slot `name` of `owner`, whoever gives it. */
function allIn(owner, name) {
  const own = seam.slots(owner.kind).main === name ? owner.children : (owner.children.find((c) => c.kind === SLOT && c.props.name === name)?.children ?? []);
  return [...own, ...(owner.portals?.get(name)?.children ?? [])];
}

/** Those beside `inst` in a slot for one view, which are hidden or going; none elsewhere. */
function besides(inst) {
  const slot = forOne(inst.parent);
  return slot === null ? [] : allIn(...slot).filter((c) => c !== inst && isThere(c));
}

/**
 * The node that `inst` goes before, or null: the next in its slot. The core
 * shows the first in a slot for one view: that is the one that is not hidden.
 */
function nextOf(inst) {
  if (forOne(inst.parent) !== null) return inst.hidden ? null : (besides(inst)[0]?.node ?? null);
  const { children } = inst.parent;
  return children.slice(children.indexOf(inst) + 1).find(isThere)?.node ?? null;
}

// ---------------------------------------------------------------------------
// Refused ops. That is a fault of ours or of the host, never of a component. The
// binding reports it; here what it was about is made good, once and at once:
// - nodes made in that batch are made anew, with all that is in them;
// - a node that was there has all its values and its place written again;
// - a node that was to go is taken out again.
// A record is the binding's to repair. If the repair is refused as well, the app
// is told what is not right, and the next change of it tries again.
//
// The core says which batch and mostly which node. Where it cannot read the
// node, all that the batch was about is repaired: each instance has the number
// of its last batch, so nothing is kept of the batches themselves.

/** What the nodes show, by id. */
const shownBy = new Map();
/** The ops of the batches with a repair: what each was about, by its place. */
const repairs = new Map();
/** What is to be repaired before the next batch, and the oldest batch refused. */
const faulty = new Map();
/** Of these the core did not say what was lost. */
const inDoubt = new Set();
/** The containers whose children are to be put in order again. */
const untidy = new Set();
/** The nodes that were taken out, by the outermost, until the core has had that:
 *  { batch, ids, tried, stuck, said }. */
const leaving = new Map();
let left = 0; // how many ids that keeps
const MANY = 1000;
/** For tests. */
export const keptOfLeaving = () => left;
/** The last op that gave the keyboard to one: { inst, batch }. */
let focused = null;

function eachIn(inst, f) {
  for (const child of inst.children) eachIn(child, f);
  for (const portal of inst.portals?.values() ?? []) for (const child of portal.children) eachIn(child, f);
  f(inst);
}

/** Take the nodes of `inst` out. What is in it goes with it, unless the core
 *  never put it there: then it is taken out by itself (`whole`). */
function leave(inst, whole = false) {
  const ids = [];
  eachIn(inst, (one) => one.node !== null && ids.push(one.node.id));
  for (const id of whole ? ids : ids.slice(-1)) seam.remove(id);
  leaving.set(ids.at(-1), { batch: Infinity, ids, tried: whole, stuck: false, said: false });
  if (whole) repairing++;
  left += ids.length;
  if (left >= MANY && fencing === 0) fence();
  for (const entry of leaving.size > 1 && stuck > 0 ? leaving.values() : []) if (entry.stuck) leaveAgain(entry);
}
let stuck = 0;

function leaveAgain(entry) {
  if (entry.stuck) stuck--;
  entry.stuck = false;
  entry.tried = true;
  entry.batch = Infinity;
  for (const id of entry.ids) seam.remove(id);
}

/** The batch `number` goes. */
function sent(ops, number) {
  let about = null;
  const note = (at, what, op) => (about ??= new Map()).set(at, { ...what, op: nameOf(op) });
  ops.forEach((op, i) => {
    const id = seam.nodeOf(op);
    if (id === undefined) return;
    const inst = shownBy.get(id);
    if (inst !== undefined) {
      inst.sent = number;
      if (op.CreateNode) inst.made = number;
      if (op.Focus) focused = { inst, batch: number };
      if (inst.repair?.batch === Infinity) inst.repair.batch = number;
      if (inst.repair?.batch === number) note(i + 1, { inst }, op);
    }
    if (!op.RemoveNode) return;
    const entry = leaving.get(id);
    if (entry !== undefined) entry.batch = number;
    if (inst === undefined) for (const one of retried()) if (one.ids.includes(id)) note(i + 1, { entry: one }, op);
  });
  if (about !== null) repairs.set(number, about);
  if (fencing === Infinity) fencing = number;
}
const retried = () => [...(repairing > 0 ? leaving.values() : [])].filter((entry) => entry.tried);
let repairing = 0;

/** The batch whose timer is to come back (Infinity: the next one), or 0. */
let fencing = 0;
let fenceNext = false;
/** Find out when the core has had what is queued now. */
function fence() {
  if (fencing !== 0) return void (fenceNext = true);
  fencing = Infinity;
  seam.fence(heard);
}

/** All that was refused of the batches up to the one with the timer was heard. */
function heard() {
  const number = fencing;
  fencing = 0;
  for (const batch of repairs.keys()) if (batch <= number) repairs.delete(batch);
  for (const [id, entry] of leaving) {
    if (entry.batch > number || entry.stuck) continue;
    gone(id, entry);
  }
  const more = fenceNext || left >= MANY;
  fenceNext = false;
  if (more) fence();
}
function gone(id, entry) {
  leaving.delete(id);
  left -= entry.ids.length;
  if (entry.stuck) stuck--;
  if (entry.tried) repairing--;
}

/** What `op` says, for the app's developer. */
function nameOf(op) {
  if (op.json !== undefined) return Object.keys(JSON.parse(op.json))[0];
  const [name, fields] = Object.entries(op)[0];
  return [name, fields.name ?? (name === 'SetProp' ? Object.keys(fields.prop)[0] : null)].filter(Boolean).join(' ');
}

/** The core refused an op (see `outsider` in the binding). Whether the app need
 *  not hear of it. */
function refused({ error, batch, at, node, stale = [] }) {
  const known = repairs.get(batch)?.get(at);
  if (node === null) {
    if (known?.entry) return refusedToGo(known.entry, batch, error);
    if (known?.inst.node) return refusedFor(known.inst, batch, error, known.op);
    if (fencing === batch) fencing = 0;
    // Nobody can say which it was.
    for (const inst of shownBy.values()) {
      if (inst.sent !== batch) continue;
      repair(inst, batch);
      inDoubt.add(inst);
    }
    for (const entry of [...leaving.values()]) if (entry.batch >= batch && entry.batch !== Infinity) refusedToGo(entry, batch, error);
    return false;
  }
  const inst = shownBy.get(node);
  if (inst !== undefined) {
    if (stale.includes(node)) return false; // a part of its record
    return refusedFor(inst, batch, error, known?.inst === inst ? known.op : 'an op');
  }
  const entry = [...leaving.values()].find(({ ids }) => ids.includes(node));
  if (entry === undefined) return false;
  // What was to go is gone, or never was.
  return error.UnknownNode === node || refusedToGo(entry, batch, error);
}

function refusedToGo(entry, batch, error) {
  if (entry.stuck || batch < entry.batch && entry.tried) return false; // it was sent again since
  if (entry.tried) {
    entry.stuck = true;
    stuck++;
    if (!entry.said) seam.report('a component that was removed is still shown', `the core refused RemoveNode twice (a bug in aluminium): ${JSON.stringify(error)}`);
    return (entry.said = true);
  }
  repairing++;
  leaveAgain(entry);
  fence();
  return false;
}

function refusedFor(inst, batch, error, op) {
  // Of what it is in, or goes before: that is reported by itself.
  const follows = error.UnknownNode !== undefined;
  if (inst.broken !== null) return true;
  if (inst.repair === null || batch > inst.repair.batch) {
    repair(inst, batch);
    return follows;
  }
  if (batch < inst.repair.batch) return follows; // it was made good since
  // It goes before, or in, one that is not there: that is told by itself.
  const without = shownBy.get(error.NotAChild?.child ?? error.UnknownNode);
  if (without !== undefined && without !== inst && without.broken?.anew) return true;
  inst.broken = inst.repair;
  if (inst.broken.anew) {
    untidy.add(inst.parent);
    seam.beforeFlush(faulty, repairAll);
  }
  const why = JSON.stringify(error);
  if (inst.said === why) return true;
  inst.said = why;
  seam.report(`<${inst.kind}> does not show what it should until it changes again`, `the core refused ${op} twice (a bug in aluminium): ${why}`);
  return true;
}

function repair(inst, batch) {
  if (inst.repair !== null && batch < inst.repair.batch && inst.repair.batch !== Infinity) return;
  faulty.set(inst, Math.min(batch, faulty.get(inst) ?? batch));
  seam.beforeFlush(faulty, repairAll);
}

const around = (it) => (it instanceof Instance ? it.parent : it.owner);

/** Something of `inst` changes: what is broken there is tried again. */
function retry(inst) {
  let top = null;
  for (let up = inst; up; up = around(up)) if (up.broken && (up === inst || up.broken.anew)) top = up;
  if (top === null) return false;
  faulty.set(top, Infinity);
  seam.beforeFlush(faulty, repairAll);
  return true;
}

function repairAll() {
  const all = new Map([...faulty].filter(([inst]) => inst.node !== null));
  faulty.clear();
  const isNew = (inst) => inst.repair?.batch === Infinity ? inst.repair.anew : inst.broken !== null ? inst.broken.anew : inst.made >= all.get(inst);
  const news = new Set([...all.keys()].filter(isNew));
  const inNew = (inst) => {
    for (let up = inst.parent; up; up = around(up)) if (news.has(up)) return true;
    return false;
  };
  const parents = new Set(untidy);
  untidy.clear();
  for (const [inst, batch] of all) {
    if (inNew(inst)) continue;
    const focus = focused !== null && focused.batch >= batch ? focused.inst : null;
    const isAnew = news.has(inst);
    let hasFocus = false;
    eachIn(isAnew ? inst : { children: [], node: null }, (one) => (hasFocus ||= one === focus));
    try {
      if (isAnew) {
        const at = placeOf(inst.parent);
        leave(inst, true);
        forget(inst);
        make(inst, at.win);
      } else update(inst, batch);
      parents.add(inst.parent);
    } catch (e) {
      seam.report(`error in <${inst.kind}>`, e);
    }
    const mended = (one) => {
      one.repair = { batch: Infinity, anew: isAnew };
      one.broken = null;
    };
    if (isAnew) eachIn(inst, mended);
    else mended(inst);
    if ((hasFocus || inst === focus) && focus.node !== null) seam.focus(focus.node);
  }
  inDoubt.clear();
  for (const parent of parents) arrange(parent);
  fence();
}

/** Give all in `parent` their place again. Where that is as it was, the core
 *  does nothing. */
function arrange(parent) {
  const at = placeOf(parent);
  if (at === null) return;
  const slot = forOne(parent);
  const here = (slot === null ? parent.children : allIn(...slot).toSorted((a, b) => a.hidden - b.hidden)).filter(isThere);
  // The children that portals put here come after its own.
  let before = (parent instanceof Instance && slot === null && (parent.kind === SLOT ? parent.parent : parent).portals?.get(at.slot)?.children.find(isThere)?.node) || null;
  for (const child of here.toReversed()) {
    seam.place(at.id, at.slot, child.node, before);
    before = child.node;
  }
}

seam.watch({ sent, refused, busy: () => react.isAlreadyRendering() });

// ---------------------------------------------------------------------------
// Updates: once for each instance, at the end of the commit.

const dirty = new Set();

/** `lost`: the batch of which something did not arrive. All is written again. */
function update(inst, lost = null) {
  if (inst.node === null) return;
  const view = viewOf(inst);
  const names = inst.answering;
  inst.answering = null;
  // The core has settled what it is (a surface that is a button): another node
  // takes its place.
  if (!seam.fits(inst.node, view)) return anew(inst);
  inst.view = view;
  if (lost !== null) seam.patch(inst.node, view, names, new Set(inst.first?.keys()), inDoubt.has(inst) ? lost : null);
  else seam.patch(inst.node, view, names);
}

/** Other nodes take the place of those of `inst` and of all that is in it.
 *  React's part of these stays. */
function anew(inst) {
  const at = placeOf(inst.parent);
  const before = nextOf(inst);
  leave(inst);
  forget(inst);
  make(inst, at.win);
  seam.place(at.id, at.slot, inst.node, before);
}

function updateAll() {
  if (crowded.size > 0) uncrowd();
  for (const inst of dirty) {
    dirty.delete(inst);
    if (retry(inst)) continue;
    try {
      update(inst);
    } catch (e) {
      seam.report(`error in <${inst.kind}>`, e);
    }
  }
}

const said = new Set();
function hide(inst, hidden) {
  inst.hidden = hidden;
  if (inst.kind === WORDS) return dirty.add(inst.parent);
  if (inst.kind !== SLOT && inst.node !== null && besides(inst).length > 0) place(inst.parent, inst, nextOf(inst));
  if (inst.kind !== SLOT && canHide(inst.kind)) return dirty.add(inst);
  // What cannot be hidden itself has what is in it hidden.
  if (inst.kind !== SLOT && !said.has(inst.kind)) {
    said.add(inst.kind);
    console.warn(`<${inst.kind}> cannot be hidden: Suspense and Activity hide what is in it, and what it shows itself stays`);
  }
  for (const child of inst.children) hide(child, hidden);
}

// ---------------------------------------------------------------------------
// Who may be in whom: refused before the first op.

function link(parent, child, before) {
  const from = parent.children.indexOf(child);
  if (from >= 0) parent.children.splice(from, 1);
  else if (!(parent instanceof Container)) check(parent, child);
  else if (parent.owner !== null) single(parent.owner, parent.slot, child);
  child.parent = parent;
  parent.children.splice(before === null ? parent.children.length : parent.children.indexOf(before), 0, child);
}

function check(parent, child) {
  if (child.kind === WORDS) return;
  // The owner of a slot is not known before it is put there: then it is checked.
  if (parent.kind === SLOT) return parent.parent && single(parent.parent, parent.props.name, child);
  const { all, main } = seam.slots(parent.kind);
  if (child.kind === SLOT) {
    const { name } = child.props;
    if (main !== null || !all.some((slot) => slot.name === name)) throw new TypeError(`<${parent.kind}> has no slot '${name}'`);
    if (child.children.filter(isShown).length > 1) single(parent, name, null, child.children);
    return;
  }
  if (main === null) throw new TypeError(`<${parent.kind}> takes no children`);
  single(parent, main, child);
}

const OFFSCREEN = 22; // the tag of what Suspense and Activity hide, in the pinned reconciler
const HOSTS = new Set([3, 4, 5]); // a root, a portal, a component of the core

/** `inst`, just made for `fiber` in `around`: whether Suspense or Activity may
 *  hide it. That counts only in a slot for one view. */
function madeFor(fiber, around, inst) {
  if (around !== '' && around !== SLOT && !seam.slots(around).all[0]?.single) return inst;
  let up = fiber.return;
  while (up !== null && up.tag !== OFFSCREEN && !HOSTS.has(up.tag)) up = up.return;
  inst.mayGo = up?.tag === OFFSCREEN;
  return inst;
}
/** React hides after it has put in what is new, so of what may be hidden this is
 *  known at the end of the commit only (`uncrowd`). */
const isShown = (inst) => !inst.hidden && !inst.mayGo;

/** The owners of slots for one view that had another put in, or shown again. */
const crowded = new Map();
function uncrowd() {
  for (const [owner, name] of crowded) {
    const count = owner.node === null ? 0 : allIn(owner, name).filter((c) => !c.hidden).length;
    if (count > 1) seam.report('a component shows one of several views', tooMany(owner, name, count));
  }
  crowded.clear();
}
const tooMany = (owner, name, count) => new TypeError(`<${owner.kind}> shows one view as its ${name}, got ${count}: put them in a VStack`);

/** A slot for one view takes one that is not hidden, whoever gives it. */
function single(owner, name, child, there = []) {
  const slot = seam.slots(owner.kind).all.find((s) => s.name === name);
  if (slot === undefined) throw new TypeError(`<${owner.kind}> has no slot '${name}'`);
  if (!slot.single) return;
  const all = new Set([...allIn(owner, name), ...there, ...(child === null ? [] : [child])]);
  const count = [...all].filter(isShown).length;
  if (count > 1) throw tooMany(owner, name, count);
}

function add(parent, child, before = null) {
  link(parent, child, before);
  if (child.kind === WORDS) dirty.add(parent);
  else place(parent, child, nextOf(child));
  retry(child);
}

function take(parent, child) {
  const at = parent.children.indexOf(child);
  if (at < 0) return; // it was refused
  parent.children.splice(at, 1);
  dirty.delete(child);
  if (child.kind === WORDS) dirty.add(parent);
  else if (placeOf(parent) !== null) unplace(child);
  retry(parent);
}

// ---------------------------------------------------------------------------
// The host config. test/host-config.test.mjs holds it against what the pinned
// reconciler reads.

let priority = NoEventPriority;
/** What is not marked as a transition renders in the turn it was asked in. */
let ordinary = DiscreteEventPriority;
export const renderAsReactDoes = () => void (ordinary = DefaultEventPriority);

export const hostConfig = {
  rendererPackageName: '@aluminium/react',
  rendererVersion: '0.1.0',
  extraDevToolsConfig: null,
  isPrimaryRenderer: true,
  warnsIfNotActing: false,
  supportsMutation: true,
  supportsPersistence: false,
  supportsHydration: false,
  supportsResources: false,
  supportsSingletons: false,
  supportsTestSelectors: false,
  supportsMicrotasks: true,
  /** What React does at the end of the turn is in the turn's batch. */
  scheduleMicrotask(f) {
    queueMicrotask(f);
    seam.beforeFlush('react', flushBeforeBatch);
  },
  scheduleTimeout: setTimeout,
  cancelTimeout: clearTimeout,
  noTimeout: -1,

  // While React renders: records only.
  getRootHostContext: () => '', // the kind around, or nothing
  getChildHostContext: (_, kind) => kind,
  /** Called at each render of a component, new or not: the place to check its props. */
  shouldSetTextContent(kind, props) {
    if (kind !== SLOT) componentOf(kind, props);
    return false;
  },
  createInstance(kind, props, root, around, fiber) {
    refuseIn(around, kind);
    return madeFor(fiber, around, new Instance(kind, props));
  },
  createTextInstance(text, root, around, fiber) {
    if (around === 'Text') return new Instance(WORDS, { text });
    refuseIn(around, WORDS);
    return madeFor(fiber, around, new Instance('Text', { text })); // as in the signals API
  },
  appendInitialChild: (parent, child) => link(parent, child, null),
  finalizeInitialChildren: (inst, kind, props) => props.autoFocus === true,

  // While React commits.
  prepareForCommit: () => null,
  resetAfterCommit: updateAll,
  appendChild: add,
  insertBefore: add,
  removeChild: take,
  appendChildToContainer: add,
  insertInContainerBefore: add,
  removeChildFromContainer: take,
  clearContainer() {},
  commitUpdate(inst, kind, old, props) {
    inst.props = props;
    if (kind !== SLOT) dirty.add(inst);
  },
  commitTextUpdate(inst, old, text) {
    inst.props = { text };
    dirty.add(inst.kind === WORDS ? inst.parent : inst);
  },
  commitMount: (inst) => hostConfig.getPublicInstance(inst).focus(),
  hideInstance: (inst) => hide(inst, true),
  unhideInstance: (inst) => hide(inst, false),
  hideTextInstance: (inst) => hide(inst, true),
  unhideTextInstance: (inst) => hide(inst, false),
  /** A ref gives the component's handle: `focus()`, and what its kind adds. */
  getPublicInstance(inst) {
    if (inst.kind === SLOT || inst.kind === WORDS) return null;
    if (inst.handle === null) {
      inst.handle = seam.makeHandle(inst.kind);
      byHandle.set(inst.handle, inst);
      if (inst.node !== null) seam.handle(inst.node, inst.handle);
    }
    return inst.handle;
  },

  setCurrentUpdatePriority(p) {
    priority = p;
  },
  getCurrentUpdatePriority: () => priority,
  resolveUpdatePriority: () => (priority === NoEventPriority ? ordinary : priority),
  shouldAttemptEagerTransition: () => false,
  resolveEventType: () => null,
  resolveEventTimeStamp: () => -1.1,
  trackSchedulerEvent() {},
  requestPostPaintCallback() {},

  // Nothing holds a commit back.
  maySuspendCommit: () => false,
  maySuspendCommitOnUpdate: () => false,
  maySuspendCommitInSyncRender: () => false,
  preloadInstance: () => true,
  startSuspendingCommit: () => null,
  suspendInstance() {},
  suspendOnActiveViewTransition() {},
  waitForCommitToBeReady: () => null,
  getSuspendedCommitReason: () => null,

  // <ViewTransition>: the change is made, and nothing moves.
  startViewTransition(state, root, types, mutate, layout, afterMutation, spawned) {
    mutate();
    layout();
    spawned();
    return null;
  },
  createViewTransitionInstance: () => null,
  measureInstance: () => null,
  wasInstanceInViewport: () => false,
  hasInstanceChanged: () => false,
  hasInstanceAffectedParent: () => false,
  applyViewTransitionName() {},
  cancelViewTransitionName() {},
  restoreViewTransitionName() {},
  cancelRootViewTransitionName() {},
  restoreRootViewTransitionName() {},
  createFragmentInstance() {
    throw new TypeError('a <Fragment> has nothing of its own to refer to: put the ref on a component in it');
  },

  detachDeletedInstance() {},
  getInstanceFromNode: () => null,
  getInstanceFromScope: () => null,
  prepareScopeUpdate() {},
  beforeActiveInstanceBlur() {},
  preparePortalMount() {},
  NotPendingTransition: null,
  HostTransitionContext: React.createContext(null),
  resetFormInstance() {},
  bindToConsole: (name, args) => console[name].bind(console, ...args),
};

/** The component of a handle, for portals. */
const byHandle = new WeakMap();

function refuseIn(around, kind) {
  if (around === '' || around === SLOT || kind === SLOT || seam.slots(around).main !== null) return;
  throw new TypeError(`<${around}> takes no children${around === 'Text' ? ' but text' : ''}`);
}

const react = Reconciler(hostConfig);

/** Render what was asked for, and what its effects ask for. */
export function flush() {
  react.flushSyncWork();
}
function flushBeforeBatch() {
  // A handler that has something sent at once (a toast) goes on: its state is rendered after it.
  if (handling > 0) seam.beforeFlush('react', flushBeforeBatch);
  else flush();
}

/** Run `f`, and render what it asks for before this returns. */
export function flushSync(f) {
  const before = priority;
  priority = DiscreteEventPriority;
  try {
    return f?.();
  } finally {
    priority = before;
    // While React commits it renders that after the commit.
    if (!react.isAlreadyRendering()) flush();
  }
}

// ---------------------------------------------------------------------------
// Roots and portals.

/** What a window shows of React. */
export class Root {
  /** `around(element, win)`: what the package puts around it. */
  constructor(element, around) {
    this._element = element;
    this._around = around;
    this._win = null;
    this._container = new Container();
    this._container.fills = true;
    this._fiber = null;
    this._closed = false;
  }
  /** Show `element` instead: what is the same in it stays. */
  render(element) {
    if (this._closed) throw new Error('render(): the window of this root is closed');
    this._element = element;
    if (this._fiber !== null) this._show(element);
  }
  _open(id, win) {
    this._win = win;
    this._container.open(id, win);
    const uncaught = (error, { componentStack }) => seam.report('uncaught error in a React component', withStack(error, componentStack));
    // A boundary shows it: the app goes on.
    const caught = (error, { componentStack }) => console.error(withStack(error, componentStack));
    this._fiber = react.createContainer(this._container, ConcurrentRoot, null, false, null, '', uncaught, caught, (error) => console.warn(error), null);
    this._show(this._element);
  }
  /** Whole when this returns, its effects too. */
  _show(element) {
    react.updateContainerSync(element === null ? null : this._around(element, this._win), this._fiber, null, null);
    // From an effect React does it after the commit that it is in.
    if (react.isAlreadyRendering()) return;
    flush();
    while (react.flushPassiveEffects());
  }
  _close() {
    this._closed = true;
    this._container.close();
    if (this._fiber !== null) this._show(null);
    // The app may keep this. What it showed is not to stay for that.
    this._element = this._win = this._fiber = this._container = null;
  }
}

function withStack(error, stack) {
  if (!(error instanceof Error) || !stack) return error;
  const more = new Error(error.message, { cause: error });
  more.stack = `${error.stack ?? error}\nin the components${stack}`;
  return more;
}

/** What a window of React's shows, for the package's `run`. */
export const contentOf = (root) => seam.outside({ open: (id, win) => root._open(id, win), close: () => root._close() });

/** The same for a container alone, whose children a portal gives. */
export const containerView = (container) =>
  seam.outside({
    open(id, win) {
      container.open(id, win);
      this.id = id;
    },
    close() {
      // It may show in another node by now.
      if (container.id === this.id) container.close();
    },
  });

export const portalInto = (children, container, key = null) => react.createPortal(children, container, null, key);

/** The container that is the slot `name` of the component with `handle`. */
export function slotOf(handle, name) {
  const inst = byHandle.get(handle);
  if (inst === undefined) throw new TypeError("createPortal(): its place is a component's ref, or { in: ref, slot: name }");
  const { all, main } = seam.slots(inst.kind);
  const slot = name ?? main;
  if (!all.some((s) => s.name === slot)) {
    throw new TypeError(slot === null ? `createPortal(): <${inst.kind}> takes no children: name a slot` : `createPortal(): <${inst.kind}> has no slot '${slot}'`);
  }
  inst.portals ??= new Map();
  if (!inst.portals.has(slot)) inst.portals.set(slot, new Container(inst, slot));
  return inst.portals.get(slot);
}
