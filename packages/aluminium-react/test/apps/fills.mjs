// A view that fills its space by default, with the sizes that the test gives it:
// `fills.mjs?kind=List`, `&with=ui` its twin with signals, `&root` as all that is in
// the window.
import { computed, run, Scroll, signal, ui } from '@able.online/aluminium';
import { offer, params } from './tools.mjs';

const kind = params.get('kind');
const root = params.has('root');
const rows = [{ id: 1, name: 'one' }];
const api = {};
let given = JSON.parse(params.get('props') ?? '{}');
const WINDOW = { title: 'Fills', width: 600, height: 400 };
const PROPS = {
  List: { items: rows, row: (it) => it.name },
  Table: { items: rows, columns: [{ id: 'name', title: 'Name', cell: (it) => it.name }] },
  WebView: { url: 'about:blank' },
};

if (params.get('with') === 'ui') {
  const said = signal(given);
  api.set = (next) => said.set(next);
  const follows = Object.fromEntries(['width', 'height', 'grow'].map((name) => [name, computed(() => said.get()[name])]));
  const props = { ...PROPS[kind] };
  if (props.items) props.key = (it) => it.id;
  const view = () => {
    if (kind === 'NavigationSplit') return ui.NavigationSplit({ ...follows, sidebar: ui.Text({ text: 'a side' }), content: ui.Text({ text: 'the rest' }) });
    if (kind === 'SplitView') return ui.SplitView(follows, ui.Pane({}, ui.Text({ text: 'a pane' })), ui.Pane({}, ui.Text({ text: 'another' })));
    return ui[kind]({ ...props, ...follows });
  };
  // Not a component: its methods take no signal.
  const scroll = () => {
    const { width, height, grow } = given;
    let made = Scroll(ui.Text({ text: 'a line' }));
    if (width !== undefined) made = made.width(width);
    if (height !== undefined) made = made.height(height);
    return grow === undefined ? made : made.grow(grow);
  };
  const shown = kind === 'Scroll' ? scroll : view;
  const Stack = params.has('row') ? ui.HStack : ui.VStack;
  run(WINDOW, () => (root ? shown() : ui.VStack({}, Stack({ width: 600, height: 400, spacing: 0 }, shown(), ui.VStack({ width: 100, height: 100, shrink: 0 })))));
} else {
  const { createElement: h, useState } = await import('react');
  const kit = await import('@able.online/aluminium-react');
  const props = { ...PROPS[kind] };
  if (props.items) props.rowKey = (it) => it.id;
  if (kind === 'NavigationSplit') Object.assign(props, { sidebar: h(kit.Text, null, 'a side'), content: h(kit.Text, null, 'the rest') });
  const pane = (text) => h(kit.Pane, { key: text }, h(kit.Text, null, text));
  const inside = { SplitView: [pane('a pane'), pane('another')], Scroll: [h(kit.Text, { key: 1 }, 'a line')], Box: [h(kit.Text, { key: 1 }, 'a line')] }[kind] ?? [];
  function App() {
    const [said, setSaid] = useState(given);
    api.set = (next) => kit.flushSync(() => setSaid(next));
    const view = h(kit[kind], { ...props, ...said }, ...inside);
    const Stack = params.has('row') ? kit.HStack : kit.VStack;
    return root ? view : h(kit.VStack, null, h(Stack, { width: 600, height: 400, spacing: 0 }, view, h(kit.VStack, { width: 100, height: 100, shrink: 0 })));
  }
  kit.run(WINDOW, h(App));
}
offer({ set: (next) => void api.set(next) });
