// Props that a component does not have: what is said of them.
import { Component, createElement as h, useState } from 'react';
import { ui } from '@able.online/aluminium';
import * as kit from '@able.online/aluminium-react';
import { schema } from '@able.online/aluminium/schema.js';
import { offer } from './tools.mjs';

class Boundary extends Component {
  state = { error: null };
  static getDerivedStateFromError = (error) => ({ error });
  render() {
    return this.state.error ? h(kit.Text, null, this.state.error.message) : this.props.children;
  }
}
let show;
function App() {
  const [[kind, props], set] = useState(['Text', {}]);
  show = (...what) => kit.flushSync(() => set(what));
  return h(Boundary, { key: `${kind} ${Object.keys(props)}` }, h(kit[kind], props));
}
kit.run({ title: 'Slips', width: 400, height: 300 }, h(App));

const NEEDS = { List: { items: [], key: (i) => i, row: (i) => i }, Table: { items: [], key: (i) => i, columns: [] } };
/** What `ui[kind]` says of `name`, if it has no such prop. */
function said(kind, name) {
  try {
    ui[kind]({ ...NEEDS[kind], [name]: 'x' });
  } catch (e) {
    return / has no prop '[^]*/.exec(e.message)?.[0] ?? null;
  }
  return null;
}
offer({
  show: (kind, props) => show(kind, props),
  /** Of each kind: the props that are not found again with a letter left out, and what is suggested but is none. */
  slips() {
    const wrong = [];
    let tried = 0;
    for (const { name: kind, props, clientProps, events } of schema.composites) {
      if (!(kind in ui)) continue;
      const names = [...props.map((p) => p.name), ...clientProps.map((wire) => schema.clientProps[wire]), ...events.map((e) => schema.handlers[e]?.handler), ...Object.keys(NEEDS[kind] ?? {}), 'width', 'margin'];
      for (const name of new Set(names)) {
        if (!name || name.length < 4 || said(kind, name)) continue; // hidden
        const slip = name.slice(0, 2) + name.slice(3);
        const answer = said(kind, slip);
        if (answer === null) continue; // another prop's name
        tried++;
        const meant = /did you mean '(\w+)'/.exec(answer)?.[1];
        if (meant === undefined || said(kind, meant)) wrong.push(`${kind} ${slip}: ${answer}`);
      }
    }
    return { tried, wrong };
  },
});
