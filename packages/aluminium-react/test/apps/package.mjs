// Hooks, dialogs, portals, themes and refs: `package.mjs?scene=<name>`.
import { createElement as h, Fragment, memo, StrictMode, useEffect, useLayoutEffect, useRef, useState } from 'react';
import {
  announce, Button, Checkbox, computed, createPortal, Dialog, flushSync, LogView, NavigationSplit, Page, run, showAlert, showToast, signal, StatusBar, Text,
  TextInput, ThemeScope, useAppearance, useBreakpoint, useSignal, useWindow, useWindowSize, VStack,
} from '@able.online/aluminium-react';
import * as short from 'aluminium';
import { log, offer, params } from './tools.mjs';

const api = {};
const count = signal(0);
const half = computed(() => Math.floor(count.get() / 2));
const text = signal('from a signal');

function Signals() {
  const n = useSignal(half);
  const [there, setThere] = useState(true);
  api.set = (n) => count.set(n);
  api.leave = () => setThere(false);
  api.text = (t) => (t === undefined ? text.peek() : text.set(t));
  log.push(`renders ${n}`);
  return h(Page, null, h(Text, null, `half is ${n}`), there && h(Follows), h(TextInput, { a11yLabel: 'Signal', text }));
}
function Follows() {
  useEffect(() => () => log.push('left'), []);
  return h(Text, null, `count is ${useSignal(count)}`);
}

function Window() {
  const win = useWindow();
  const { width, height } = useWindowSize();
  api.title = (t) => win.setTitle(t);
  return h(Page, null, h(Text, null, `${width} by ${height}, ${useAppearance()}`), h(Wide));
}
const Wide = memo(() => {
  const at = useBreakpoint();
  useEffect(() => void log.push(at));
  return h(Text, null, at);
});

function Dialogs() {
  const [open, setOpen] = useState(params.has('open'));
  const [n, setN] = useState(0);
  const [there, setThere] = useState(true);
  const [toolbar, setToolbar] = useState(params.get('toolbar') ?? undefined);
  api.open = setOpen;
  api.toolbar = (value) => flushSync(() => setToolbar(value));
  api.leave = () => setThere(false);
  useEffect(() => void log.push(`open ${open}`), [open]);
  if (!there) return h(Text, null, 'gone');
  return h(Page, null, h(Button, { label: 'Ask', onInvoke: () => setOpen(true) }), h(Text, null, `n is ${n}`),
    open && h(Dialog, {
      title: 'Details',
      toolbar,
      actions: params.has('actions') ? [{ title: 'Done' }, { title: 'Cancel' }] : undefined,
      onClose(action) {
        log.push(`closed with ${action}, n is ${n}`);
        setOpen(false);
      },
    }, h(Text, null, `in it ${n}`), h(Button, { label: 'More', onInvoke: () => setN(n + 1) }), h(Button, { label: 'Close it', onInvoke: () => setOpen(false) }), h(Leaves)));
}
function Leaves() {
  useEffect(() => {
    log.push('+in it');
    return () => log.push('-in it');
  }, []);
  return null;
}

function Portals() {
  const bar = useRef(null);
  const box = useRef(null);
  const [to, setTo] = useState(null);
  const [n, setN] = useState(0);
  api.to = (name) => setTo(name);
  api.next = () => setN((n) => n + 1);
  const places = { bar: () => ({ in: bar.current, slot: 'trailing' }), box: () => box.current, wrong: () => ({ in: bar.current, slot: 'middle' }), none: () => ({}) };
  return h(Page, null,
    h(VStack, { ref: box }, h(Text, null, 'own')),
    h(StatusBar, { ref: bar, leading: h(Text, null, 'left') }),
    to && createPortal(h(Button, { label: `carried ${n}`, onInvoke: () => setN(n + 1) }), places[to]()));
}

function Themes() {
  const [theme, setTheme] = useState('fluent');
  const [on, setOn] = useState(true);
  api.theme = setTheme;
  api.scope = setOn;
  const inside = h(Fragment, null, h(VStack, null, h(Button, { label: 'deep' })), 'bare', h(NavigationSplit, { sidebar: h(Text, null, 'side'), detail: h(Text, null, 'detail') }));
  return h(Page, null, h(Button, { label: 'outside' }), on ? h(ThemeScope, { theme }, inside) : inside);
}

function Refs() {
  const [open, setOpen] = useState(false);
  const field = useRef(null);
  const lines = useRef(null);
  api.open = setOpen;
  api.write = (t) => lines.current.append(t);
  api.focus = () => field.current.focus();
  api.refs = () => [field.current !== null, lines.current !== null];
  useLayoutEffect(() => {
    if (open) lines.current.append('from an effect\n');
  }, [open]);
  return h(Page, null, h(TextInput, { a11yLabel: 'First' }), open && h(VStack, null, h(TextInput, { a11yLabel: 'Second', autoFocus: true }), h(TextInput, { a11yLabel: 'Third', ref: field }), h(LogView, { ref: lines })));
}

function Actions() {
  const [said, setSaid] = useState('nothing');
  api.flush = () => {
    const before = said;
    const value = flushSync(() => (setSaid('flushed'), 7));
    return [before, value, log.at(-1)];
  };
  useLayoutEffect(() => void log.push(said));
  return h(Page, null, h(Text, null, `said ${said}`),
    h(Button, { label: 'Alert', async onInvoke() {
      setSaid('asked');
      setSaid(`${await showAlert({ title: 'Sure?', behavior: 'nonBlocking', buttons: [{ title: 'Yes' }, { title: 'No' }] })}`);
    } }),
    h(Button, { label: 'Toast', onInvoke() {
      setSaid('toasted');
      showToast({ message: 'Saved', action: { title: 'Undo', onInvoke: () => setSaid('undone') } });
      announce('Saved');
    } }));
}

/** `updates: 'react'`: a change from outside waits for React's scheduler. */
function Later() {
  const [n, setN] = useState(0);
  api.next = () => {
    setN((n) => n + 1);
    queueMicrotask(() => queueMicrotask(() => log.push('turn over')));
  };
  useLayoutEffect(() => void log.push(`shows ${n}`));
  return h(Page, null, h(Text, null, `n is ${n}`), h(Button, { label: '+1', onInvoke: () => setN(n + 1) }), h(Checkbox, { label: 'free', defaultChecked: true }));
}

/** What is there for a moment, or changes when it does not count. */
function Brief() {
  const [there, setThere] = useState(true);
  const [open, setOpen] = useState(false);
  const [n, setN] = useState(1);
  api.leave = () => setThere(false);
  api.next = () => setN(n + 1);
  api.set = (n) => count.set(n);
  api.blink = () => {
    flushSync(() => setOpen(true));
    flushSync(() => setOpen(false));
  };
  return h(Page, null,
    h(TextInput, { a11yLabel: 'Draft', defaultText: `first ${n}` }),
    there && h(Checkbox, { label: 'Follows', enabled: even }),
    open && h(Dialog, { title: 'Brief' }, h(Text, null, 'in it')));
}
const even = computed(() => count.get() % 2 === 0);

/** This package imports `@able.online/aluminium`, and the app `aluminium`. */
const shorts = short.signal(0);
function Names() {
  const n = useSignal(shorts);
  return h(Page, null, h(Text, null, `the same: ${short.signal === signal}`), h(Text, null, `count is ${n}`),
    h(Button, { label: 'More', onInvoke: () => short.batch(() => shorts.update((n) => n + 1)) }));
}

/** What an app gets wrong. */
function Wrong() {
  const what = params.get('what');
  if (what === 'div') return h('div', null, 'x');
  if (what === 'theme') return h(ThemeScope, { theme: 'windows95' }, h(Text, null, 'x'));
  if (what === 'signal') return h(Text, null, useSignal(3));
  return null;
}

const scenes = { signals: Signals, window: Window, dialogs: Dialogs, portals: Portals, themes: Themes, refs: Refs, actions: Actions, later: Later, brief: Brief, names: Names, wrong: Wrong };
const options = { title: 'Package', width: 700, height: 600, ...(params.get('scene') === 'later' && { updates: params.get('updates') ?? undefined }) };
const root = run(options, h(StrictMode, null, h(scenes[params.get('scene')])));
offer({
  unmount: () => root.render(null),
  render: (t) => root.render(h(Text, null, t)),
  ...Object.fromEntries(['set', 'text', 'leave', 'title', 'open', 'to', 'next', 'theme', 'scope', 'write', 'focus', 'refs', 'flush', 'blink', 'toolbar'].map((name) => [name, (...args) => api[name](...args)])),
});
