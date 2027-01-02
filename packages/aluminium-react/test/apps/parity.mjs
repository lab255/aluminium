// Each kind of the package, with each prop alone: what React sends for it,
// beside what the `@able.online/aluminium` package sends for the same.
import { createElement as h, useState } from 'react';
import * as aluminium from '@able.online/aluminium';
import { __coverage, signal, ui } from '@able.online/aluminium';
import { schema } from '@able.online/aluminium/schema.js';
import * as kit from '@able.online/aluminium-react';
import { offer } from './tools.mjs';

const { flushSync, run, Text, VStack } = kit;
// Lists and tables are of data: rows.test.mjs and table.test.mjs.
const kinds = schema.composites.filter((c) => c.name in kit && !['List', 'Table'].includes(c.name));

// Those that are builders there, with two values of each prop. `anew`: one that
// cannot be taken back.
const anew = (...pair) => Object.assign(pair, { anew: true });
const OUTLINES = [{ viewBox: [8, 8], d: 'M 0 0 L 8 8' }, { viewBox: [8, 8], d: 'M 0 8 L 8 0', fillRule: 'evenOdd' }];
const VIEWS = {
  TextArea: {
    make: () => aluminium.TextArea(),
    props: {
      text: ['one', 'two'], enabled: [false, true], borderless: [true, false], scrollBars: ['overlay', 'classic'], tabKey: ['insertsTab', 'movesFocus'],
      controlSize: anew('small', 'large'), fontSize: anew(12, 20), fontFamily: anew('mono', 'system'), figures: ['tabular', 'proportional'],
    },
    handlers: ['onInput', 'onFocus'],
  },
  Image: { make: (given) => (given.symbol === undefined ? aluminium.Image(given.src) : aluminium.Image('').symbol(given.symbol)), need: { src: 'a.png' }, props: { src: ['a.png', 'b.png'], fit: ['cover', 'stretch'], tint: anew('#112233', { system: 'accent' }), a11yRole: anew('button', 'link') }, handlers: [] },
  Shape: { make: (given) => aluminium.Shape(given.path), need: { path: OUTLINES[0] }, props: { path: OUTLINES, fill: ['#112233', null], stroke: [{ color: '#112233', width: 1 }, { color: '#112233', width: 2, cap: 'round' }], gradient: [{ stops: [[0, '#ffffff'], [1, '#000000']] }, null], opacity: [0.5, 0.25], pointerEvents: [{ press: true }, { hover: true }] }, handlers: ['onPointer'] },
  Box: {
    make: (given) => {
      const box = aluminium.Surface(ui.Text({ text: 'child' }));
      return given.onInvoke || given.onKeyDown ? box.focusable(true) : box; // said by React in any case
    },
    parent: true,
    props: {
      background: ['#112233', { system: 'accent' }], borderColor: ['#112233', '#44556677'], borderWidth: [1, 2.5], cornerRadius: [4, { topLeft: 8 }], material: ['sidebar', null],
      shadow: [{ color: '#112233', y: 2, blur: 4 }, null], opacity: [0.5, 0.25], focusable: [true, false], focusRing: ['hidden', 'shown'], pointerEvents: [{ press: true }, { hover: true }],
      a11yRole: anew('slider', 'group'), a11yRange: [{ value: 1, min: 0, max: 5 }, { value: 2, min: 0, max: 5, step: 0.5, text: 'two' }],
      padding: [8, { top: 4 }], gap: [4, 8], align: ['center', 'end'], justify: ['center', 'space-between'],
    },
    handlers: ['onInvoke', 'onPointer', 'onHover', 'onFocus', 'onKeyDown', 'onAdjust'],
  },
  Scroll: { make: () => aluminium.Scroll(ui.Text({ text: 'child' })), parent: true, props: { scrollBars: ['overlay', 'classic'] }, handlers: [] },
  Spacer: { make: (given) => (given.size === undefined ? aluminium.Spacer() : aluminium.FixedSpacer(given.size)), bare: true, props: { size: [8, 16] }, handlers: [] },
};
for (const [name, { make, props, handlers, need = {}, parent = false, bare = false }] of Object.entries(VIEWS)) {
  kinds.push({ name, make, props, handlers, need, bare, slots: parent ? [{ name: 'content' }] : [], clientProps: bare ? ['Hidden'] : Object.keys(schema.clientProps) });
}
const METHODS = { onInvoke: 'onClick', a11yRange: 'accessibilityRange',  a11yLabel: 'accessibilityLabel', a11yHelp: 'accessibilityHelp', a11yHidden: 'accessibilityHidden', a11ySelected: 'accessibilitySelected', a11yRequired: 'accessibilityRequired', a11yRole: 'accessibilityRole' };
/** The builder for the same. A size or a font is given as one that changes: a
 *  fixed one is in the builder's style as well, which says the same twice. */
function built(kind, given) {
  const view = kind.make(given);
  for (const [name, value] of Object.entries(given)) {
    if (name in kind.need || name === 'size') continue;
    if (name === 'text') view.text(() => value);
    else if (['fontSize', 'fontFamily', 'controlSize'].includes(name)) view[name](() => value);
    else if (name === 'cornerRadius' && typeof value === 'object') view.cornerRadii(value);
    else view[METHODS[name] ?? name](name === 'grow' ? Number(value) : value);
  }
  return view;
}
const camel = (name) => (/^[A-Z]+$/.test(name) ? name.toLowerCase() : name[0].toLowerCase() + name.slice(1));

const DATES = { DatePicker: ['2026-01-02', '2026-03-04'], TimePicker: ['10:20', '11:30'], DateTimePicker: ['2026-01-02T10:20', '2026-03-04T11:30'] };
const SPECIAL = {
  'ColorPicker palette': [[{ color: '#112233', name: 'one' }], []],
  'ColorPicker value': ['#112233', '#445566'],
  'Tabs tabs': [[{ key: 'a', title: 'A' }, { key: 'b', title: 'B', icon: 'star' }], [{ key: 'a', title: 'A' }]],
  'Tabs selected': ['a', 'b'],
  'Sidebar items': [[{ key: 'a', title: 'A' }, { key: 'b', title: 'B', icon: 'star', section: 'S', badge: '2' }], [{ key: 'b', title: 'B' }]],
  'Sidebar footer': [[{ key: 'f', title: 'F' }], [{ key: 'g', title: 'G' }]],
  'Sidebar selected': ['a', 'b'],
  'Icon icon': ['star', 'heart'],
  // A grid that nobody types in is read-only by itself.
  'CellGrid mode': ['readOnly', 'interactive'],
  'Grid columns': [['1fr', '2fr'], ['1fr']],
};
/** Two values of a prop, and what the kind needs beside. */
function values(kind, p) {
  if (SPECIAL[`${kind.name} ${p.name}`]) return SPECIAL[`${kind.name} ${p.name}`];
  if (DATES[kind.name] && ['value', 'min', 'max'].includes(p.name)) return DATES[kind.name];
  if (p.name === 'disabledDates') return [['2026-01-02'], ['2026-01-03', '2026-01-04']];
  if (p.name === 'disabledWeekdays') return [['Saturday'], ['Sunday']];
  if (p.name === 'icon') return ['star', 'heart'];
  if (p.name === 'shortcut') return ['primary+s', 'ctrl+shift+F5'];
  if (p.name === 'fontFamily') return ['mono', 'Inter'];
  switch (p.type) {
    case 'Bool': return [p.default !== true, p.default === true];
    case 'Int': return [1, 2];
    case 'Number': return [1, 2.5];
    case 'Text': case 'OptText': return ['one', 'two'];
    case 'Enum': return p.names.filter((n) => n !== p.default).map(camel).slice(0, 2);
    case 'Color': return ['#112233', { system: 'accent' }];
    case 'Length': return [12, 24];
    case 'Insets': return [['related', 8], { top: 4, left: 'control' }];
    case 'TextList': return [['x', 'y', 'z'], ['x']];
    case 'Record': return [{ min: 100 }, { min: 200, max: 300 }];
    default: throw new Error(`${kind.name} ${p.name}: no values for a ${p.type}`);
  }
}
const LAYOUT = { width: [100, '50%'], height: [100, 120], minWidth: [10, 20], minHeight: [10, 20], maxWidth: [200, 300], maxHeight: [200, 300], margin: [4, { top: 8 }], grow: [true, 2], shrink: [0, 0.5], alignSelf: ['start', 'end'] };

/** `{ name, need, pair, twoWay }` for each prop of a kind that the package types. */
function* props(kind) {
  if (kind.make) return yield* viewProps(kind);
  const need = {};
  for (const p of kind.props) if (p.required) need[p.name] = values(kind, p)[0];
  yield { name: null, need, pair: [] };
  for (const p of kind.props) {
    if (p.stream || p.name === 'contextMenu') continue;
    yield { name: p.name, need, pair: values(kind, p), twoWay: p.reportedBy !== null && p.reportedBy !== undefined, required: p.required };
  }
  const own = new Set(kind.props.map((p) => p.name));
  for (const wire of kind.clientProps) {
    const name = schema.clientProps[wire];
    if (!own.has(name)) yield { name, need, pair: ['Hidden', 'AccessibilityHidden', 'AccessibilitySelected', 'AccessibilityRequired'].includes(wire) ? [true, false] : ['one', 'two'] };
  }
  if (kind.outerLayout) for (const [name, pair] of Object.entries(LAYOUT)) if (!own.has(name) && taken(kind, name, pair[0], need)) yield { name, need, pair, layout: true };
  for (const event of kind.events) {
    const name = schema.handlers[event]?.handler;
    if (name && taken(kind, name, () => {}, need)) yield { name, need, pair: [() => {}], handler: true };
  }
  if (kind.contextMenu) yield { name: 'contextMenu', need, pair: [[{ title: 'One', onInvoke() {} }]] };
}
function* viewProps({ need, props, clientProps, handlers, bare }) {
  yield { name: null, need, pair: [] };
  for (const [name, pair] of Object.entries({ ...props, ...(!bare && { cursor: ['pointingHand', 'text'] }) })) yield { name, need, pair, twoWay: name === 'text', required: name in need, anew: pair.anew };
  for (const wire of clientProps) yield { name: schema.clientProps[wire], need, pair: ['Hidden', 'AccessibilityHidden', 'AccessibilitySelected', 'AccessibilityRequired'].includes(wire) ? [true, false] : ['one', 'two'] };
  if (bare) return;
  for (const [name, pair] of Object.entries(LAYOUT)) yield { name, need, pair, layout: true };
  for (const name of handlers) yield { name, need, pair: [() => {}], handler: true };
  yield { name: 'contextMenu', need, pair: [[{ title: 'One', onInvoke() {} }]] };
}
/** The layout and events that a kind leaves out are left out here too. */
function taken(kind, name, value, need) {
  try {
    __coverage.render(ui[kind.name]({ ...need, [name]: value }));
    return true;
  } catch (e) {
    if (String(e.message ?? e).includes(`has no prop '${name}'`)) return false;
    throw e;
  }
}

/** Ops with the nodes numbered in their order, and without what is around them. */
function plain(ops) {
  const ids = new Map();
  const number = (id) => (ids.has(id) ? ids.get(id) : ids.set(id, ids.size).get(id));
  const callbacks = (text) => text.replace(/"@\d+\//g, '"@/').replace(/"callback":\d+/g, '"callback":0');
  return ops
    .filter((op) => !op.RemoveNode && !op.SetCommands)
    .map((op) => {
      const [[name, given]] = Object.entries(op);
      const f = { ...given };
      for (const key of ['id', 'parent', 'child', 'before']) if (typeof f[key] === 'number') f[key] = number(f[key]);
      return callbacks(JSON.stringify({ [name]: f }));
    });
}

let show;
function App() {
  const [shown, set] = useState(null);
  show = set;
  return h(VStack, null, shown);
}
const root = run({ title: 'Parity', width: 400, height: 300 }, h(App));
const kids = (kind) => (kind.slots.length === 1 && !kind.slots[0].aside && kind.name !== 'Text' ? 1 : 0);
offer({
  unmount: () => root.render(null),
  kinds: () => kinds.map((k) => k.name),
  /** The kinds that this package leaves out. */
  missing: () => schema.composites.map((c) => c.name).filter((name) => !(name in kit)),
  cases: (name) => {
    cases = [...props(kinds.find((k) => k.name === name))];
    return cases.map((c) => c.name);
  },
  /** Show case `i` of the kind with its first value, by its own way or as a first value. */
  show(name, i, by) {
    const { need, pair, name: prop } = cases[i];
    const given = { ...need };
    if (prop !== null) given[by === 'default' ? `default${prop[0].toUpperCase()}${prop.slice(1)}` : prop] = pair[0];
    flushSync(() => show(element(name, given)));
  },
  hide: () => flushSync(() => show(null)),
  /** Give the prop its second value, or none. */
  change(name, i, to) {
    const { need, pair, name: prop } = cases[i];
    flushSync(() => show(element(name, { ...need, [prop]: to === 'none' ? undefined : pair[1] })));
  },
  /** Show the two-way prop of case `i` in one of these ways, or none, beside the
   *  first or the second value of another prop. What the op for that says. */
  way(name, i, way, second) {
    const { need, pair, name: prop } = cases[i];
    const byDefault = `default${prop[0].toUpperCase()}${prop.slice(1)}`;
    const given = { 'first A': { [byDefault]: pair[0] }, 'first B': { [byDefault]: pair[1] }, A: { [prop]: pair[0] }, B: { [prop]: pair[1] }, none: {} }[way];
    const kind = kinds.find((k) => k.name === name);
    const own = !kind.make && kind.props.some((p) => p.name === 'a11yLabel');
    const hasLabel = own || kind.clientProps.includes('AccessibilityLabel');
    const beside = hasLabel ? { name: 'a11yLabel', pair: ['one', 'two'] } : cases.find((c) => c.pair.length === 2 && !c.twoWay && !c.layout && !(c.name in need) && c.name !== 'footer'); // that goes in a record
    flushSync(() => show(element(name, { ...need, ...given, [beside.name]: beside.pair[second ? 1 : 0] })));
    return hasLabel && !own ? '"AccessibilityLabel"' : `"name":"${beside.name}"`;
  },
  info: (i) => {
    const { name, pair, twoWay = false, required = false, layout = false, handler = false, anew = false } = cases[i];
    return { name, twoWay, required, layout, handler, anew, pairs: pair.length, same: JSON.stringify(pair[0]) === JSON.stringify(pair[1]) };
  },
  /** What `aluminium` sends for the same. `followed`: with a signal, as a controlled prop hears of the user. */
  twin(name, i, { followed = false, second = false } = {}) {
    const { need, pair, name: prop } = cases[i];
    const kind = kinds.find((k) => k.name === name);
    const given = { ...need };
    const value = pair[second ? 1 : 0];
    if (kind.make) return plain(__coverage.render(built(kind, prop === null ? given : { ...given, [prop]: value })));
    if (prop !== null) given[prop] = followed ? signal(value) : value;
    // It may be written through a ref later: from the start it hears what its handle needs.
    if (name === 'CellGrid') given.handle = ui.CellGrid.handle();
    return plain(__coverage.render(ui[name](given, ...(kids(kind) ? [ui.Text({ text: 'child' })] : []))));
  },
  plain,
});
let cases = [];
const element = (name, given) => h(kit[name], { key: 'x', ...given }, ...(kids(kinds.find((k) => k.name === name)) ? [h(Text, { key: 'c', text: 'child' })] : []));
