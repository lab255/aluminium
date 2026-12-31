// Each kind of the package, with each prop alone: what React sends for it,
// beside what the `aluminium` package sends for the same.
import { createElement as h, useState } from 'react';
import { __coverage, signal, ui } from 'aluminium';
import { schema } from 'aluminium/schema.js';
import * as kit from '@able.online/aluminium-react';
import { offer } from './tools.mjs';

const { flushSync, run, Text, VStack } = kit;
// Lists and tables are of data: rows.test.mjs and table.test.mjs.
const kinds = schema.composites.filter((c) => c.name in kit && !['List', 'Table'].includes(c.name));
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
  switch (p.type) {
    case 'Bool': return [p.default !== true, p.default === true];
    case 'Int': return [1, 2];
    case 'Number': return [1, 2.5];
    case 'Text': case 'OptText': return ['one', 'two'];
    case 'Enum': return p.names.filter((n) => n !== p.default).map(camel).slice(0, 2);
    case 'Color': return ['#112233', { system: 'accent' }];
    case 'Length': return [12, 24];
    case 'TextList': return [['x', 'y', 'z'], ['x']];
    case 'Record': return [{ min: 100 }, { min: 200, max: 300 }];
    default: throw new Error(`${kind.name} ${p.name}: no values for a ${p.type}`);
  }
}
const LAYOUT = { width: [100, '50%'], height: [100, 120], minWidth: [10, 20], minHeight: [10, 20], maxWidth: [200, 300], maxHeight: [200, 300], margin: [4, { top: 8 }], grow: [true, 2], shrink: [0, 0.5], alignSelf: ['start', 'end'] };

/** `{ name, need, pair, twoWay }` for each prop of a kind that the package types. */
function* props(kind) {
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
    const own = kind.props.some((p) => p.name === 'a11yLabel');
    const hasLabel = own || kind.clientProps.includes('AccessibilityLabel');
    const beside = hasLabel ? { name: 'a11yLabel', pair: ['one', 'two'] } : cases.find((c) => c.pair.length === 2 && !c.twoWay && !c.layout && !(c.name in need) && c.name !== 'footer'); // that goes in a record
    flushSync(() => show(element(name, { ...need, ...given, [beside.name]: beside.pair[second ? 1 : 0] })));
    return hasLabel && !own ? '"AccessibilityLabel"' : `"name":"${beside.name}"`;
  },
  info: (i) => {
    const { name, pair, twoWay = false, required = false, layout = false, handler = false } = cases[i];
    return { name, twoWay, required, layout, handler, pairs: pair.length, same: JSON.stringify(pair[0]) === JSON.stringify(pair[1]) };
  },
  /** What `aluminium` sends for the same. `followed`: with a signal, as a controlled prop hears of the user. */
  twin(name, i, { followed = false, second = false } = {}) {
    const { need, pair, name: prop } = cases[i];
    const kind = kinds.find((k) => k.name === name);
    const given = { ...need };
    const value = pair[second ? 1 : 0];
    if (prop !== null) given[prop] = followed ? signal(value) : value;
    // It may be written through a ref later: from the start it hears what its handle needs.
    if (name === 'CellGrid') given.handle = ui.CellGrid.handle();
    return plain(__coverage.render(ui[name](given, ...(kids(kind) ? [ui.Text({ text: 'child' })] : []))));
  },
  plain,
});
let cases = [];
const element = (name, given) => h(kit[name], { key: 'x', ...given }, ...(kids(kinds.find((k) => k.name === name)) ? [h(Text, { key: 'c', text: 'child' })] : []));
