// The text area, images and shapes: `views.mjs?scene=<name>`.
import { createElement as h, StrictMode, useRef, useState } from 'react';
import { __coverage } from '@able.online/aluminium';
import * as ui from '@able.online/aluminium-react';
import { log, offer, params, untilCollected } from './tools.mjs';

const { flushSync, run, signal } = ui;
const { Image, Shape, TextArea } = ui;
const api = {};
const LINE = { viewBox: [8, 8], d: 'M 0 0 L 8 8' };
const text = signal('of a signal');
const seen = [];
const saw = (handle) => void (handle && seen.push(new WeakRef(handle)));

const scenes = {
  // Every op that they have. The font goes at the second step: that is another control.
  all() {
    const [n, setN] = useState(0);
    const [note, setNote] = useState('note');
    api.next = () => setN((n) => n + 1);
    api.state = () => note;
    return h(ui.VStack, null,
      h(TextArea, { a11yLabel: 'Field', text: n % 2 ? `${note} ${n}` : note, onInput: setNote, borderless: n % 2 === 0, tabKey: n % 2 ? 'insertsTab' : undefined, height: 40 + n }),
      h(TextArea, { a11yLabel: 'Free', defaultText: 'mine', fontSize: n < 2 ? 12 + n : undefined, onFocus: n % 2 ? () => {} : undefined }),
      h(Image, n === 1 ? { a11yLabel: 'Picture', symbol: 'star' } : { a11yLabel: 'Picture', src: `none-${n}.png`, fit: n ? 'cover' : undefined }),
      h(Shape, { a11yLabel: 'Line', path: { ...LINE, d: `M 0 0 L 8 ${n}` }, fill: n % 2 ? '#112233' : undefined, stroke: { color: '#445566', width: 1 + n }, contextMenu: n % 2 ? [{ title: 'One', onInvoke() {} }] : undefined }),
      n % 2 === 1 && h(Shape, { path: LINE }));
  },
  // What they tell of, and what a ref does.
  events() {
    const [n, setN] = useState(0);
    const area = useRef(null);
    api.next = () => setN((n) => n + 1);
    api.focus = () => area.current.focus();
    api.text = (value) => (value === undefined ? text.peek() : text.set(value));
    return h(ui.VStack, null,
      h(ui.TextInput, { a11yLabel: 'Before', autoFocus: true }),
      h(TextArea, { ref: area, a11yLabel: 'Area', text, onFocus: (on) => log.push(`focus ${on} ${n}`) }),
      h(Shape, { a11yLabel: 'Pad', path: LINE, onPointer: (event) => log.push({ ...event, n }), pointerEvents: params.has('hover') ? { hover: true } : undefined }),
      h(ui.ThemeScope, { theme: 'fluent' }, h(TextArea, { a11yLabel: 'Themed' })));
  },
  // The same elements at each render, with new objects that say the same.
  same() {
    const [n, setN] = useState(0);
    api.next = () => setN((n) => n + 1);
    return h(ui.VStack, null, h(TextArea, { text: 'x', fontFamily: { named: 'Some Font' }, onInput: () => n }), h(Shape, { path: { ...LINE }, gradient: { stops: [[0, '#ffffff'], [1, '#000000']] }, onPointer: () => n }));
  },
  // Many that come and go.
  churn() {
    const [n, setN] = useState(0);
    api.renders = async (count) => {
      for (let i = 0; i < count; i++) {
        flushSync(() => setN((n) => n + 1));
        if (i % 50 === 49) await new Promise((done) => setImmediate(done));
      }
    };
    const onPointer = () => {};
    seen.push(new WeakRef(onPointer));
    return h(ui.VStack, { key: n }, h(TextArea, { ref: saw, text }), h(TextArea, { ref: saw, defaultText: 'x' }), h(Image, { ref: saw, src: 'none.png' }), h(Shape, { ref: saw, path: LINE, onPointer }));
  },
};

/** Whether React refuses this while it renders, and in which words. */
function refusal(kind, props, ...children) {
  let error = null;
  class Boundary extends Refuses {
    componentDidCatch(e) {
      error = e;
    }
  }
  flushSync(() => root.render(h(Boundary, null, h(ui[kind], props, ...children))));
  return error && `${error.name}: ${error.message}`;
}
const { Component } = await import('react');
class Refuses extends Component {
  state = { failed: false };
  static getDerivedStateFromError = () => ({ failed: true });
  render() {
    return this.state.failed ? null : this.props.children;
  }
}

const scene = params.get('scene');
const root = run({ title: scene, width: 500, height: 600 }, h(StrictMode, null, h(scenes[scene])));
offer({
  unmount: () => root.render(null),
  /** How many of the generations' handlers and handles are still there, once those that can go went. */
  async kept(most) {
    const left = () => seen.filter((ref) => ref.deref() !== undefined).length;
    await untilCollected(() => left() <= most);
    return { of: seen.length, left: left() };
  },
  refusal,
  /** The event `kind` of the node named `label`, as the core sends one. */
  tell(id, kind) {
    __coverage.dispatch([{ Node: { id, seq: 0, subject: 0, kind } }]);
  },
  ...Object.fromEntries(['next', 'state', 'focus', 'text', 'renders'].map((name) => [name, (...args) => api[name](...args)])),
});
