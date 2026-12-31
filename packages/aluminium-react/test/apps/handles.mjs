// The app keeps the refs of what is gone: of a window, and of dialogs.
import { createElement as h, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Button, createPortal, Dialog, Group, LogView, run, Text, TextInput, VStack } from '@able.online/aluminium-react';
import { offer, untilCollected } from './tools.mjs';

const settled = () => new Promise((done) => setTimeout(done, 5));
/** What each `Leaf` was given, and its handles while the app keeps them. */
const models = [];
const handles = [];
let kept = [];
const made = (name) => {
  const model = { name };
  models.push(new WeakRef(model));
  return model;
};
function Leaf({ model, all }) {
  const [field, group, lines] = [useRef(null), useRef(null), useRef(null)];
  useLayoutEffect(() => {
    kept.push(...[field, group, lines].map((ref) => ref.current).filter(Boolean));
    handles.push(new WeakRef(field.current));
  }, []);
  useEffect(() => field.current.focus(), []);
  return h(VStack, null, h(Text, null, model.name), h(TextInput, { ref: field, a11yLabel: 'Field', onInput: () => model.name }),
    all && h(Group, { ref: group, title: model.name }, h(LogView, { ref: lines })));
}

const api = {};
function App() {
  const [shown, show] = useState(null);
  const [into, setInto] = useState(null);
  const [n, setN] = useState(0);
  Object.assign(api, { show, setInto });
  return h(VStack, null, h(Button, { label: `n ${n}`, onInvoke: () => setN(n + 1) }),
    shown && h(Dialog, { title: 'Details' }, h(Leaf, { model: shown })), into && createPortal(h(Text, null, `put there ${n}`), into));
}
run({ title: 'first' }, h(App));
let root = run({ title: 'second' }, h(Leaf, { model: made('second'), all: true }));
const window = new WeakRef(root);

const alive = (refs) => refs.filter((ref) => ref.deref() !== undefined).length;
offer({
  /** Open and close a dialog `times` times. `late`: something asks for its field after that. */
  async dialogs(times, late) {
    kept = [];
    for (let i = 0; i < times; i++) {
      api.show(made(`dialog ${i}`));
      await settled();
      const mine = kept;
      kept = [];
      api.show(null);
      await settled();
      if (late) for (const handle of mine) handle.focus();
    }
  },
  /** Every call there is, on the handles of the window that closed. */
  late() {
    const lines = kept[2];
    for (const handle of kept) handle.focus();
    for (let i = 0; i < 50; i++) lines.append(`line ${i}`);
    return lines._waiting.length;
  },
  portal: () => api.setInto(kept[1]),
  drop: () => void ((kept = []), (root = null)),
  dropRoot: () => void (root = null),
  /** What there is still, once at most so many `models` and `handles` are left and no root. */
  async alive(most) {
    const now = () => ({ models: alive(models), handles: alive(handles), root: window.deref() !== undefined });
    await untilCollected(() => {
      const { models, handles, root } = now();
      return models <= most.models && handles <= most.handles && !root;
    });
    return now();
  },
});
