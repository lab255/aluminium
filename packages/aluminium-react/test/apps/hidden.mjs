// A list, or a table with a view in two of its columns, in each kind of container, which Suspense and Activity hide and show.
import { offer, params } from './tools.mjs';
import * as React from 'react';
import * as kit from '@able.online/aluminium-react';

const { createElement: h, Activity, Suspense, use, useEffect, useLayoutEffect, useState } = React;
const { List, Table, Text, VStack } = kit;
const p = JSON.parse(params.get('props'));

const answers = new Map();
const answer = (key) => {
  if (!answers.has(key)) answers.set(key, Promise.withResolvers());
  return answers.get(key);
};
const effects = new Set();
const layoutEffects = new Set();
const during = (set, it) => () => {
  set.add(it);
  return () => set.delete(it);
};
let made = 0;
function Cell({ item, column = 0 }) {
  const [me] = useState(() => ++made);
  if (item.waits) use(answer(item.waits).promise);
  useEffect(during(effects, me), []);
  useLayoutEffect(during(layoutEffects, me), []);
  return h(Text, null, `C|${item.id * 2 + column}|${me}`);
}
const Beside = ({ waits }) => (waits ? `beside ${use(answer(waits).promise)}` : 'beside');

const text = () => h(Text, null, 'text');
const AROUND = {
  VStack: (list) => h(VStack, null, list),
  Fragment: (list) => [list, h(Text, { key: 't' }, 'text')],
  Page: (list) => h(kit.Page, null, list),
  Form: (list) => h(kit.Form, null, h(kit.Section, null, list)),
  Section: (list) => h(kit.Section, null, list),
  Field: (list) => h(kit.Field, { label: 'field' }, list),
  LabeledContent: (list) => h(kit.LabeledContent, { label: 'label' }, list),
  Surface: (list) => h(kit.Surface, null, list),
  Inset: (list) => h(kit.Inset, null, list),
  Grid: (list) => h(kit.Grid, null, list),
  Group: (list) => h(kit.Group, null, list),
  ControlSizeScope: (list) => h(kit.ControlSizeScope, { controlSize: 'small' }, list),
  ThemeScope: (list) => h(kit.ThemeScope, { theme: 'fluent' }, list),
  SplitView: (list) => h(kit.SplitView, null, h(kit.Pane, null, list), h(kit.Pane, null, text())),
  NavigationSplit: (list) => h(kit.NavigationSplit, { sidebar: text(), detail: list }),
  Tabs: (list) => h(kit.Tabs, { tabs: [{ key: 'a', title: 'a' }], selected: 'a' }, list),
  Dialog: (list) => h(kit.Dialog, { title: 'dialog', actions: [{ title: 'OK', role: 'default' }], onClose() {} }, list),
};

let set;
function App() {
  const [{ items, hides, beside, sibling, turned }, change] = useState({ items: p.items, hides: false, beside: null, sibling: false, turned: false });
  set = (more) => kit.flushSync(() => change((now) => ({ ...now, ...more })));
  const props = { key: 'list', items, rowKey: (it) => it.id, buildRows: p.buildRows, height: 150 };
  const row = (it) => `row ${it.id}`;
  const columns = [
    { id: 'row', cell: row, view: (item) => h(Cell, { item }) },
    { id: 'more', view: (item) => h(Cell, { item, column: 1 }) },
  ];
  const list = p.table ? h(Table, { ...props, columns: turned ? columns.toReversed() : columns }) : h(List, { ...props, row, accessory: (item) => h(Cell, { item }) });
  return h(
    VStack,
    null,
    sibling && h(Text, null, 'sibling'),
    h(Activity, { mode: hides ? 'hidden' : 'visible' }, h(Suspense, { fallback: 'loading' }, AROUND[p.around](list), h(Beside, { waits: beside }))),
  );
}
// Wide enough for a NavigationSplit to show both of its panes.
kit.run({ title: 'Hidden', width: 900, height: 400 }, h(App));
offer({
  set: (more) => void set(more),
  answer: (key) => void answer(key).resolve(key),
  effects: () => [...effects].sort((a, b) => a - b),
  layoutEffects: () => [...layoutEffects].sort((a, b) => a - b),
});
