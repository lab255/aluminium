// The React renderer: React's elements become Aluminium's components.
//
// - React alone matches. An `Instance` is a record in JavaScript until what it
//   is in is placed under a node that is there. Then its nodes are made detached
//   and attached last. A render that React throws away sends nothing.
// - Props are checked while React renders, by the `@able.online/aluminium` package. Which are
//   handlers, which are two-way, what they are on the wire and what a slot takes
//   is known there alone (`__renderer` in its index.js).
// - A commit queues ops; they go in one batch at the end of the turn. An op
//   that the core refuses is skipped alone. What it was about is made good once,
//   from what React has by then ("Refused ops" below).
// - A window or a dialog owns what is in it. When it goes, so does all of that,
//   and none of it is taken out one by one.
import { React } from './version.js';
import Reconciler from 'react-reconciler';
import { ConcurrentRoot, DefaultEventPriority, DiscreteEventPriority, NoEventPriority } from 'react-reconciler/constants.js';
import * as aluminium from '@able.online/aluminium';

const seam = aluminium.__renderer;

const WORDS = '#text'; // a string in a <Text>: a part of that Text's `text`
/** The children of a slot that is a prop. Its only props are `name` and `children`. */
export const SLOT = '#slot';

const NOBODYS = new Set();

class Instance {
  constructor(kind, props, home) {
    this.kind = kind;
    this.home = home; // the container it is rendered into
    this.props = props;
    this.parent = null;
    this.children = [];
    this.node = null; // the binding's, while there is one
    this.view = null; // what that shows
    this.listeners = null; // one function for each event, for its life
    this.answering = null; // two-way props the user changed, which are not written yet
    this.users = NOBODYS; // two-way props whose value is the user's
    this.handle = null; // for refs
    this.mayGo = false; // see `madeFor`
    this.portals = null; // what is shown in it from elsewhere, by slot
    this.hidden = false; // by Suspense or Activity
    this.whole = 0; // the number of the last batch that all of it went in
    this.again = false; // whether that was to make it good
    this.broken = false; // whether that was refused as well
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
    this.sent = 0; // the number of the last batch with an op for what is in it
    this.remade = 0; // and of the one that made all of it anew, if it had to be
    this.broken = false; // whether that was refused as well
    this.gone = []; // the nodes taken out in a repair since, whether that arrived or not
    this.emptied = []; // and those that it took out itself
  }
  /** The node `id` of the window `win` is there: what waited is put in. */
  open(id, win) {
    this.id = id;
    this.win = win;
    homes.add(this);
    for (const child of this.children) place(this, child, null);
    uncrowd();
  }
  /** It is going, and takes its nodes along. */
  close() {
    this.id = null;
    homes.delete(this);
    lost.delete(this);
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
  if (!seam.has(kind)) throw new seam.Refusal(`<${kind}> is nothing that Aluminium shows: its components are the exports of @able.online/aluminium-react`);
  const { reported } = seam.events(kind);
  const given = {};
  const first = new Map();
  const cells = props[CELLS];
  for (const name in props) if (!NOT_ITS_OWN.has(name) && props[name] !== undefined) given[name] = props[name];
  for (const { name } of reported.values()) {
    const byDefault = `default${name[0].toUpperCase()}${name.slice(1)}`;
    if (!(byDefault in given)) continue;
    if (given[name] === undefined) first.set(name, given[byDefault]);
    delete given[byDefault];
  }
  // Its words are children, which are not there yet.
  if (kind === 'Text' && given.text === undefined) given.text = '';
  if (cells !== undefined) {
    // React has a `key` of its own.
    given.key = given.rowKey;
    delete given.rowKey;
  }
  const made = { kind, first, view: seam.component(kind, Object.assign(given, Object.fromEntries(first)), cells) };
  if (props[THEME] !== undefined) made.view.theme = props[THEME];
  checked.set(props, made);
  return made;
}
/** The theme of the scope around, given by the component to its element. */
export const THEME = '#theme';
/** What renders the views in the rows of a list, given by the component too. */
export const CELLS = '#cells';
const NOT_ITS_OWN = new Set(['children', 'ref', 'autoFocus', THEME, CELLS]);

/** What `inst` shows now, with what is the instance's own. */
function viewOf(inst) {
  const { view, first } = componentOf(inst.kind, inst.props);
  // An element may be shown twice, with one props object.
  checked.delete(inst.props);
  const { reported } = seam.events(inst.kind);
  for (const event of view.user.keys()) view.user.set(event, listener(inst, event));
  const before = inst.node === null ? null : inst.view.values;
  const were = inst.users;
  inst.users = NOBODYS;
  // What the user selects in rows is in a signal of the component's (rows.js).
  for (const [event, { name }] of view.adapter === null ? reported : []) {
    if (view.values.has(name) && !first.has(name)) {
      // The app says it, whatever the user left there before.
      if (were.has(name)) (inst.answering ??= new Set()).add(name);
      // It has to hear of the user, also where the app does not.
      if (!view.writeback.has(event)) view.writeback.set(event, () => changed(inst, event, name));
      continue;
    }
    // A first value counts when the node is made. From then on it is the
    // user's: the view goes on with what it had, and that is not written.
    if (inst.users === NOBODYS) inst.users = new Set();
    inst.users.add(name);
    if (before?.has(name)) view.values.set(name, seam.now(before.get(name)));
    else if (before !== null) view.values.delete(name);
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

/** Run the handler `f`. What it asks for is rendered when this returns. */
export function handled(f) {
  const before = priority;
  priority = DiscreteEventPriority;
  handling++;
  try {
    return f();
  } finally {
    handling--;
    priority = before;
    if (handling === 0) flush();
  }
}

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
      try {
        return handled(() => inst.props[prop]?.(value, more));
      } finally {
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
  if (names !== null && names.size > 0 && inst.node !== null) seam.patch(inst.node, inst.view, names, inst.users);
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
    inst.answering = null;
    inst.broken = false;
    whole(inst, false);
    inst.node = seam.mount(inst.view, win, inst.users);
    shownBy.set(inst.node.id, inst);
  }
  for (const child of inst.children) if (child.kind !== WORDS) place(inst, child, null);
  for (const portal of inst.portals?.values() ?? []) for (const child of portal.children) place(portal, child, null);
}
/** All of `inst` goes with the next batch. */
function whole(inst, again) {
  inst.whole = seam.next();
  inst.again = again;
}
/** Put `child` in `parent`, or move it. Its nodes are made if there are none. */
function place(parent, child, before) {
  const at = placeOf(parent);
  if (at === null) return;
  if (child.kind === SLOT) {
    if (child.children.some((c) => c.node === null)) make(child, at.win);
    return;
  }
  if (child.node === null) make(child, at.win);
  seam.place(at.id, at.slot, child.node, before);
  crowd(child);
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
}

function unplace(child) {
  if (child.kind === SLOT) child.children.forEach(unplace);
  else if (child.node !== null) takeOut(child);
}
function takeOut(inst) {
  const home = homeOf(inst);
  if (home.broken) goes(inst);
  seam.remove(inst.node.id);
  home.sent = seam.next();
  forget(inst);
}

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

/**
 * The node that `inst` goes before, or null: the next one that is there. In a
 * slot for one view the order is made at the end of the commit (`uncrowd`).
 */
function nextOf(inst) {
  if (forOne(inst.parent) !== null) return null;
  const { children } = inst.parent;
  return children.slice(children.indexOf(inst) + 1).find((c) => c.node !== null)?.node ?? null;
}

// ---------------------------------------------------------------------------
// Refused ops. That is a fault of ours or of the host, never of a component. The
// binding reports it, and makes good what is of a record. The rest is made good
// here, once, from what React has by then:
// - Where the core names the node, its component has all of its values and its
//   place written again, or is made anew if the core has no such node.
// - Where it does not, or something that React took out is still there, all that
//   is in that window or dialog is made anew. React's part of it stays: state,
//   effects and refs. What the user typed there and the app does not hold goes.
// If that is refused as well, the app is told, and the next change tries again.

/** What the nodes show, by id. */
const shownBy = new Map();
/** The containers that have a node: windows and dialogs. */
const homes = new Set();
/** What is to be made good before the next batch: components, with the batch of
 *  which something was refused and whether to make them anew; and containers. */
const faulty = new Map();
const lost = new Set();
/** The last op that gave the keyboard to a node: { id, batch }. */
let focused = null;

/** The window or dialog that `inst` is in. */
function homeOf(inst) {
  let { home } = inst;
  while (home.owner !== null) home = home.owner.home;
  return home;
}

function eachIn(inst, f) {
  for (const child of inst.children) eachIn(child, f);
  for (const portal of inst.portals?.values() ?? []) for (const child of portal.children) eachIn(child, f);
  f(inst);
}

/** The batch `number` goes. */
function sent(ops, number) {
  for (const op of ops) {
    const id = seam.nodeOf(op);
    const inst = shownBy.get(id);
    if (inst === undefined) continue;
    homeOf(inst).sent = number;
    if (op.Focus) focused = { id, batch: number };
  }
}

/** The nodes that the core has taken out with a row's cell, each with the last batch
 *  that may have an op for it: the app had not heard of it. */
const taken = new Map();
/** How many there are (tests). */
export const takenNodes = () => taken.size;

/** What is in a row's cell. `later(then)` runs `then` once the core has had what is
 *  queued now, some time. */
export class CellContainer extends Container {
  constructor(later, ask) {
    super();
    this.later = later;
    this.ask = ask;
  }
  /** An op of the batch `batch` was refused, as the core does not have the node `id`,
   *  which is in here. Where the row has gone, the core is about to say so. */
  misses(id, batch, say) {
    this.later(() => batch <= taken.get(id) || say());
    this.ask();
  }
  close() {
    if (this.id !== null) {
      const ids = [this.id];
      for (const child of this.children) eachIn(child, ({ node }) => node !== null && ids.push(node.id));
      for (const id of ids) taken.set(id, seam.next());
      this.later(() => ids.forEach((id) => taken.delete(id)));
    }
    super.close();
  }
}

/** The core refused an op (see `outsider` in the binding). Whether the app need
 *  not hear of it. */
function refused({ error, batch, node, ofRecord, name, unnamed, say }) {
  if (unnamed) return refusedIn(batch, error);
  const inst = shownBy.get(node);
  // What was to go is gone, or never was.
  if (inst === undefined && name === 'RemoveNode' && error.UnknownNode === node) return true;
  // It was sent before the app heard that the row left the screen.
  if (batch <= taken.get(error.UnknownNode)) return true;
  if (inst === undefined) return false;
  if (!ofRecord && refusedFor(inst, batch, error, name)) return true;
  const missing = shownBy.get(error.UnknownNode);
  const home = missing ? homeOf(missing) : [...homes].find(({ id }) => id === error.UnknownNode);
  if (!(home instanceof CellContainer)) return false;
  home.misses(error.UnknownNode, batch, say);
  return true;
}

function refusedFor(inst, batch, error, name) {
  if (inst.broken) return true;
  if (batch < inst.whole) return false; // it was made good since
  const isThere = name !== 'CreateNode' && error.UnknownNode !== inst.node.id;
  if (batch > inst.whole || !inst.again) {
    const known = faulty.get(inst);
    // One that was being made has never had what the user sets from then on.
    const anew = !isThere || batch === inst.whole || !!known?.anew;
    faulty.set(inst, { batch: Math.min(batch, known?.batch ?? batch), anew });
    seam.beforeFlush(faulty, repairAll);
    return false;
  }
  if (!isThere || name.startsWith('Insert')) scrap(inst);
  inst.broken = true;
  const why = JSON.stringify(error);
  if (inst.said !== why) seam.report(`<${inst.kind}> does not show what it should until it changes again`, `the core refused ${name} twice (a bug in aluminium): ${why}`);
  inst.said = why;
  return true;
}

/** Of something in the batch `batch` nobody knows what it was about: it may be any
 *  home with an op in that batch or a later one. So a window that had none in it, but
 *  one before the app heard of this, is made anew as well. */
function refusedIn(batch, error) {
  for (const home of homes) {
    if (home.sent < batch || batch < home.remade || home.broken) continue;
    if (batch > home.remade) {
      makeGood(home);
      seam.report('all that a window or a dialog shows is made anew', `the core refused an op, and nobody knows of what (a bug in aluminium): ${JSON.stringify(error)}`);
    } else {
      home.broken = true;
      seam.report('a window or a dialog does not show what it should until something in it changes', `the core refused an op twice (a bug in aluminium): ${JSON.stringify(error)}`);
    }
  }
  return false;
}
function makeGood(home) {
  if (!homes.has(home)) return; // it closed
  lost.add(home);
  seam.beforeFlush(faulty, repairAll);
}

/** Take out the nodes of `inst`, each by itself: the core may not have put one
 *  in the other. */
function scrap(inst) {
  goes(inst);
  eachIn(inst, (one) => one.node !== null && seam.remove(one.node.id));
  homeOf(inst).sent = seam.next();
  forget(inst);
}
/** The core may have nodes of `inst` that it put nowhere. */
function goes(inst) {
  const { gone } = homeOf(inst);
  eachIn(inst, (one) => one.node !== null && gone.push(one.node.id));
}

function repairAll() {
  for (const home of lost) remake(home);
  lost.clear();
  const all = [...faulty].toSorted(([, a], [, b]) => b.anew - a.anew);
  faulty.clear();
  for (const [inst, { batch, anew }] of all) {
    // It may be gone, or made anew with what it is in.
    if (inst.node === null || inst.whole === seam.next()) continue;
    let focus = null;
    eachIn(inst, (one) => {
      if (focused !== null && focused.batch >= batch && one.node?.id === focused.id) focus = one;
    });
    attempt(inst, () => {
      if (anew) {
        const { win } = inst.node;
        scrap(inst);
        make(inst, win);
        eachIn(inst, (one) => whole(one, true));
      } else rewrite(inst);
      arrange(inst.parent);
      if (focus !== null) seam.focus(focus.node);
    });
  }
  uncrowd();
}

function attempt(inst, f) {
  try {
    f();
  } catch (e) {
    seam.report(`error in <${inst.kind}>`, e);
  }
}

/** All that `home` shows is made anew, whatever the core has in it. */
function remake(home) {
  home.children.forEach(goes);
  // Once more if the last time did not arrive.
  home.emptied = home.broken ? [...home.emptied, ...home.gone] : home.gone;
  home.gone = [];
  seam.empty(home.id, home.emptied);
  home.sent = home.remade = seam.next();
  home.broken = false;
  for (const child of home.children) forget(child);
  for (const child of home.children) attempt(child, () => place(home, child, null));
}

/** The node of `inst` has all of its values written again. */
function rewrite(inst) {
  whole(inst, true);
  inst.broken = false;
  update(inst, true);
}

/** Give all in `parent` their place again. Where that is as it was, the core
 *  does nothing. */
function arrange(parent) {
  const at = placeOf(parent);
  if (at === null) return;
  // The children that portals put here come after its own.
  let before = (parent instanceof Instance && (parent.kind === SLOT ? parent.parent : parent).portals?.get(at.slot)?.children.find((c) => c.node !== null)?.node) || null;
  for (const child of parent.children.toReversed()) {
    if (child.node === null) continue;
    seam.place(at.id, at.slot, child.node, before);
    crowd(child);
    before = child.node;
  }
}

/** What was refused twice, and `inst` is in: the outermost. It is not there. Null
 *  also where React has taken that out. */
function missing(inst) {
  let [top, last] = [null, null];
  for (let up = inst; up; up = up instanceof Instance ? up.parent : up.owner) {
    if (up instanceof Instance && up.broken && up.node === null) top = up;
    last = up;
  }
  return last instanceof Container ? top : null;
}

/** `child` was put in `parent`, or taken out. What was refused twice there is
 *  tried again as if it had changed itself. */
function changedIn(parent, child) {
  const inst = (parent instanceof Container ? parent.owner : parent.kind === SLOT ? parent.parent : parent) ?? child;
  if (homeOf(inst).broken || inst.broken || inst.node === null) dirty.add(inst);
}

seam.watch({ sent, refused, has: (id) => shownBy.has(id), busy: () => react.isAlreadyRendering() });

// ---------------------------------------------------------------------------
// Updates: once for each instance, at the end of the commit.

const dirty = new Set();

/** `all`: what is as it was is written again too. */
function update(inst, all = false) {
  const view = viewOf(inst);
  const names = inst.answering;
  inst.answering = null;
  // The core has settled what it is (a surface that is a button): another node
  // takes its place.
  if (!seam.fits(inst.node, view)) return anew(inst);
  inst.view = view;
  seam.patch(inst.node, view, names, inst.users, all);
}

/** Other nodes take the place of those of `inst` and of all that is in it.
 *  React's part of these stays. */
function anew(inst) {
  takeOut(inst);
  place(inst.parent, inst, nextOf(inst));
}

function updateAll() {
  for (const inst of dirty) {
    dirty.delete(inst);
    if (homeOf(inst).broken) makeGood(homeOf(inst));
    attempt(inst, () => {
      if (inst.node !== null) return inst.broken ? (rewrite(inst), arrange(inst.parent)) : update(inst);
      const top = missing(inst);
      if (top === null) return;
      place(top.parent, top, nextOf(top));
      eachIn(top, (one) => whole(one, true));
    });
  }
  uncrowd();
}

const said = new Set();
/** Suspense or Activity hides `inst`, or shows it again. */
function hide(inst, hidden) {
  inst.hidden = hidden;
  if (inst.kind === WORDS) return dirty.add(inst.parent);
  if (inst.kind !== SLOT) crowd(inst);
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
    if (main !== null || !all.some((slot) => slot.name === name)) throw new seam.Refusal(`<${parent.kind}> has no slot '${name}'`);
    if (child.children.filter(isShown).length > 1) single(parent, name, null, child.children);
    return;
  }
  if (main === null) throw new seam.Refusal(`<${parent.kind}> takes no children`);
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

/** The slots for one view that had one put in, hidden or shown again, by owner. */
const crowded = new Map();
function crowd(inst) {
  const slot = forOne(inst.parent);
  if (slot === null || allIn(...slot).length < 2) return;
  const [owner, name] = slot;
  if (!crowded.has(owner)) crowded.set(owner, new Set());
  crowded.get(owner).add(name);
}
/** The core shows the first in such a slot. The commit is through: that is to
 *  be the one that is not hidden now. */
function uncrowd() {
  for (const [owner, names] of crowded) {
    for (const name of owner.node === null ? [] : names) {
      const here = allIn(owner, name).filter((c) => c.node !== null);
      const count = here.filter((c) => !c.hidden).length;
      if (count > 0) for (const one of here) if (one.hidden) seam.place(owner.node.id, name, one.node, null);
      if (count > 1) seam.report('a component shows one of several views', tooMany(owner, name, count));
    }
  }
  crowded.clear();
}
const tooMany = (owner, name, count) => new seam.Refusal(`<${owner.kind}> shows one view as its ${name}, got ${count}: put them in a VStack`);

/** A slot for one view takes one that is not hidden, whoever gives it. */
function single(owner, name, child, there = []) {
  const slot = seam.slots(owner.kind).all.find((s) => s.name === name);
  if (slot === undefined) throw new seam.Refusal(`<${owner.kind}> has no slot '${name}'`);
  if (!slot.single) return;
  const all = new Set([...allIn(owner, name), ...there, ...(child === null ? [] : [child])]);
  const count = [...all].filter(isShown).length;
  if (count > 1) throw tooMany(owner, name, count);
}

function add(parent, child, before = null) {
  link(parent, child, before);
  if (child.kind === WORDS) dirty.add(parent);
  else place(parent, child, nextOf(child));
  changedIn(parent, child);
}

function take(parent, child) {
  const at = parent.children.indexOf(child);
  if (at < 0) return; // it was refused
  parent.children.splice(at, 1);
  child.parent = null;
  dirty.delete(child);
  if (child.kind === WORDS) dirty.add(parent);
  else if (placeOf(parent) !== null) unplace(child);
  changedIn(parent, child);
}

// ---------------------------------------------------------------------------
// The host config. test/host-config.test.mjs holds it against what the pinned
// reconciler reads.

let priority = NoEventPriority;
/** What is not marked as a transition renders in the turn it was asked in. */
let ordinary = DiscreteEventPriority;
export const renderAsReactDoes = () => void (ordinary = DefaultEventPriority);

export const hostConfig = {
  rendererPackageName: '@able.online/aluminium-react',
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
    return madeFor(fiber, around, new Instance(kind, props, root));
  },
  createTextInstance(text, root, around, fiber) {
    if (around === 'Text') return new Instance(WORDS, { text }, root);
    refuseIn(around, WORDS);
    return madeFor(fiber, around, new Instance('Text', { text }, root)); // as in the signals API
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
    throw new seam.Refusal('a <Fragment> has nothing of its own to refer to: put the ref on a component in it');
  },

  /** The app may keep a ref of what is gone. What that showed, and its root, are
   *  not to stay for that; what a portal puts there is only kept. */
  detachDeletedInstance(inst) {
    if (!inst.handle) return;
    seam.endHandle(inst.handle);
    Object.assign(inst, new Instance(inst.kind, null, NOWHERE), { handle: inst.handle, portals: inst.portals });
  },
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

/** Where what is gone is. */
const NOWHERE = new Container();

/** The component of a handle, for portals. */
const byHandle = new WeakMap();

function refuseIn(around, kind) {
  if (around === '' || around === SLOT || kind === SLOT || seam.slots(around).main !== null) return;
  throw new seam.Refusal(`<${around}> takes no children${around === 'Text' ? ' but text' : ''}`);
}

export const react = Reconciler(hostConfig);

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
    this._count = 0; // how often all of it began anew
  }
  /** Show `element` instead: what is the same in it stays. */
  render(element) {
    if (this._closed) throw new Error('render(): the window of this root is closed');
    this._element = element;
    if (this._fiber !== null) this._show(element);
  }
  /** Go on where `old` is, with what that has shown: dev mode replaced the code that made it. */
  _take(old, anew) {
    Object.assign(this, { _win: old._win, _container: old._container, _fiber: old._fiber, _count: old._count + (anew ? 1 : 0) });
    old._win = old._container = old._fiber = null;
    refresh.take(this._fiber, () => this._queue());
  }
  _open(id, win) {
    this._win = win;
    this._container.open(id, win);
    const uncaught = (error, { componentStack }) => seam.report('uncaught error in a React component', withStack(explained(error), componentStack));
    // A boundary shows it: the app goes on.
    const caught = (error, { componentStack }) => console.error(withStack(explained(error), componentStack));
    this._fiber = react.createContainer(this._container, ConcurrentRoot, null, false, null, '', uncaught, caught, (error) => console.warn(error), null);
    this._show(this._element);
  }
  _queue(element = this._element) {
    let shown = element === null ? null : this._around(element, this._win);
    if (shown !== null && this._count > 0) shown = React.createElement(React.Fragment, { key: `${this._count}` }, shown);
    react.updateContainerSync(shown, this._fiber, null, null);
  }
  /** Whole when this returns, its effects too. */
  _show(element) {
    this._queue(element);
    // From an effect React does it after the commit that it is in.
    if (react.isAlreadyRendering()) return;
    flush();
    while (react.flushPassiveEffects());
  }
  _close() {
    if (this._closed) return;
    this._closed = true;
    this._container.close();
    if (this._fiber !== null) this._show(null);
    // The app may keep this. What it showed is not to stay for that.
    this._element = this._win = this._fiber = this._container = null;
  }
}

/** `error`, or what it means if a hook found no React around it: then it is of another copy of React. */
function explained(error) {
  // "Cannot read properties of null (reading 'useState')", as each engine says it.
  if (!(error instanceof TypeError) || !/\bnull\b/.test(error.message) || !/['.]use(?:[A-Z]\w*)?'/.test(error.message)) return error;
  // The one that shows the app is the reconciler's. (`alu` has no `resolve` here, and one React.)
  const copies = seam.copiesOf('react', error.stack, [import.meta.url, import.meta.resolve?.('react-reconciler')]);
  const why = copies.length > 1
    ? `there are two copies of React, and a hook works only in the one that shows the app: ${copies.join(' and ')}. Keep one of them: \`npm ls react\` says which package brings the other`
    : `a hook was called outside of a component, or in another copy of React: \`npm ls react\` lists the copies (${error.message})`;
  const more = new TypeError(why, { cause: error });
  more.stack = stackOf(why, framesOf(error));
  return more;
}
/** Whether a stack begins with what the error says. In QuickJS it is the frames alone. */
const SAYS = !/^\s*at /.test(new Error('-').stack);
/** A stack as this engine has them, of a TypeError that says `message`. */
const stackOf = (message, ...lines) => (SAYS ? [`TypeError: ${message}`, ...lines] : lines).join('\n');
/** The stack of `error` without what it says, which some engines have before it. */
function framesOf({ message, stack = '' }) {
  const at = SAYS ? stack.indexOf(message) : -1;
  return at < 0 ? stack : stack.slice(at + message.length + 1);
}
/** What `stack` says of the component that only makes the element of its kind (host.js): nothing that the next line does not. */
const withoutHosts = (stack) => stack.replace(/\n[^\n]*[\\/](?:aluminium-react|ours)[\\/]host\.js:[^\n]*/g, '');

/**
 * `error` with the components that it came from. What an element was refused for
 * has nothing of the app's in its own stack, but React's and ours: that comes last.
 * React's development build knows where the element was written. To be called
 * while React tells of the error.
 */
function withStack(error, stack) {
  if (!(error instanceof Error) || !stack) return error;
  const more = new Error(error.message, { cause: error });
  const components = `in the components${withoutHosts(stack)}`;
  if (error instanceof seam.Refusal) {
    const written = withoutHosts(React.captureOwnerStack?.() ?? '').replace(/\n[^\n]*\(<anonymous>\)/g, '').slice(1);
    more.stack = stackOf(error.message, ...(written ? [written] : []), components, 'refused', framesOf(error));
  } else more.stack = `${error.stack ?? error}\n${components}`;
  return more;
}

/** What a window of React's shows, for the package's `run`. In dev mode a new one follows one that is open. */
export const contentOf = (root) =>
  seam.outside({
    root,
    open: (id, win) => root._open(id, win),
    close: () => root._close(),
    follows: ({ root: old }) => old instanceof Root && old._fiber !== null,
    take: ({ root: old }, anew) => root._take(old, anew),
    shown: (mark) => refresh.shown(mark),
    settle: () => refresh?.settle(),
    trial: (win) => trial(root._around(React.createElement(React.Fragment, null, root._element, React.createElement(Never)), win), win),
  });

/** Dev mode (refresh.js): what React goes on with after a reload; else `null`. */
let refresh = null;
export const refreshWith = (it) => void (refresh = it);
export const refreshes = () => refresh !== null;

/** In what is only tried out: the window that it is for, and what the rows threw. In
 *  the tree, as React may render what is shown in the same go. */
const Trying = React.createContext(null);
/** How many rows of a list or table are tried: about what a window shows. */
const ROWS_TRIED = 20;
/** What the `views` show in the first rows of a list or table that is only tried
 *  out; else `null`. Nothing is shown then, so the core asks for no row. */
export function rowsTried(kind, given, views) {
  const trying = React.use(Trying);
  if (trying === null) return null;
  let first;
  try {
    first = seam.firstRows(componentOf(kind, given).view, trying.win, ROWS_TRIED);
  } catch (error) {
    trying.byRows.add(error);
    throw error;
  }
  const cells = first.map((item, i) => [...views].map(([slot, view]) => React.createElement(TriedCell, { key: `${i} ${slot}`, item, view })));
  return portalInto(cells, new Container());
}
/** Notes what is thrown in it, and throws that on. */
class TriedCell extends React.Component {
  static contextType = Trying;
  state = null;
  static getDerivedStateFromError = (error) => ({ error });
  render() {
    if (this.state === null) return React.createElement(React.Suspense, null, React.createElement(CellOf, this.props));
    this.context.byRows.add(this.state.error);
    throw this.state.error;
  }
}
const CellOf = ({ item, view }) => view(item);

const NEVER = new Promise(() => {});
const Never = () => React.use(NEVER);
/**
 * Throw what `element` would throw as it is rendered for the first time. Its last
 * child is a `Never`, which waits where nothing can be shown meanwhile: React
 * renders all that is before it, and throws that away. No effect has run and no
 * ref is set. Only an error is committed, and that shows nothing.
 *
 * React has one queue for all roots: what the others still had to do is done by now
 * (`settle`), or it would be done here, as the new version's.
 */
function trial(element, win) {
  let failed = null;
  const container = new Container();
  const root = react.createContainer(container, ConcurrentRoot, null, false, null, '', (error, { componentStack }) => (failed ??= { error, told: withStack(explained(error), componentStack) }), () => {}, () => {}, null);
  const trying = { win, byRows: new Set() };
  for (const shown of [React.createElement(Trying, { value: trying }, element), null]) {
    react.updateContainerSync(shown, root, null, null);
    flush();
  }
  if (failed === null) return;
  const error = failed.told;
  if (!trying.byRows.has(failed.error) || !(error instanceof Error)) throw error;
  const more = new Error(`${error.message} (in a row of a <List> or <Table>, which dev mode tried before any effect ran)`, { cause: error });
  more.stack = error.stack;
  throw more;
}

/** The same for a container alone, whose children a portal gives. */
export const containerView = (container, closed) =>
  seam.outside({
    open(id, win) {
      container.open(id, win);
      this.id = id;
    },
    close() {
      // It may show in another node by now.
      if (container.id === this.id) container.close();
      closed?.();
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
