// One `CellGrid` with a program that writes in it, and the props that the test
// gives it: `cells.mjs?strict` in StrictMode, `cells.mjs?with=ui` its twin with
// signals. The program is the same for both.
import { cellStyle, run, signal, ui } from 'aluminium';
import { collected, log, offer, params, untilCollected } from './tools.mjs';

const green = cellStyle({ foreground: 'green', bold: true });
const api = {};
/** The props, as JSON can say them, and `shown`. */
let given = { label: 'Terminal', height: 100, width: 300, type: true, sizes: true, clears: true, ...JSON.parse(params.get('props') ?? '{}') };

/** The program: it keeps its own screen, and writes to `grid()`, if there is one. */
const program = {
  screen: ['$ make', 'ok'],
  size: null,
  drawn: 0,
  grid: () => null,
  redraw() {
    this.grid()?.update((frame) => {
      frame.clearAll();
      this.screen.forEach((line, row) => frame.put(row, 0, line, row === 0 ? green : undefined));
      frame.cursor({ row: this.screen.length - 1, column: this.screen.at(-1).length });
    });
  },
  /** Add a line, and write only that. */
  print(line) {
    this.screen.push(line);
    this.grid()?.update((frame) => frame.put(this.screen.length - 1, 0, line));
  },
  /** Draw a frame for each that the screen has shown, until `stop`. */
  loop(at = 3) {
    this.looping = true;
    const draw = (frame) => {
      frame.put(at, 0, `frame ${++this.drawn}`);
      if (this.looping) this.grid()?.requestFrame(draw);
    };
    this.grid()?.requestFrame(draw);
  },
};
const HANDLERS = {
  type: ['onInput', (input) => {
    log.push(`input ${JSON.stringify(input)}`);
    if (input.type === 'text') program.grid()?.update((frame) => frame.put(3, 0, input.text).echo());
  }],
  sizes: ['onResize', (size) => {
    log.push(`size ${size.columns} by ${size.rows}`);
    program.size = size;
    program.redraw();
  }],
  clears: ['onClear', () => {
    log.push('clear');
    program.screen = [`$ (${program.size?.columns})`];
    program.redraw();
  }],
};
const MENU = [{ title: 'Mine', onInvoke: () => log.push('mine') }];
/** The component's props. `say(name, f)` is the handler for that. */
function propsOf({ shown, type, sizes, clears, menu, gridKey, ref, effect, ...props }, say) {
  for (const [name, on] of Object.entries({ type, sizes, clears })) if (on) props[HANDLERS[name][0]] = say(...HANDLERS[name]);
  if (menu !== undefined) props.contextMenu = menu && MENU;
  return props;
}

if (params.get('with') === 'ui') {
  // What changes goes to a grid that stays, as signals do it: one for each prop.
  const grid = ui.CellGrid.handle();
  program.grid = () => (shown.peek() ? grid : null);
  const shown = signal(true);
  const signals = Object.fromEntries(['label', 'fontSize', 'history'].map((name) => [name, signal(given[name] ?? null)]));
  api.set = (change) => {
    given = { ...given, ...change };
    if ('shown' in change) shown.set(change.shown);
    for (const [name, value] of Object.entries(change)) signals[name]?.set(value);
  };
  run({ title: 'Cells', width: 400, height: 300 }, () => ui.VStack({}, () => {
    if (!shown.get()) return [];
    const props = propsOf(given, (_, f) => f);
    for (const name in signals) if (name in props) props[name] = signals[name];
    return ui.CellGrid({ handle: grid, ...props });
  }));
} else {
  const React = await import('react');
  const kit = await import('@able.online/aluminium-react');
  const { Activity, createElement: h, Component, StrictMode, useEffect, useLayoutEffect, useRef, useState } = React;
  const { CellGrid, Dialog, flushSync, Text, VStack } = kit;

  class Boundary extends Component {
    state = { error: null };
    static getDerivedStateFromError = (error) => ({ error });
    render() {
      return this.state.error ? h(Text, null, `caught: ${this.state.error.message}`) : this.props.children;
    }
  }
  let rendered = 0;
  let mounts = 0;
  /** The handles that a ref was given, held as the app might. */
  const handles = new Set();
  function Terminal({ given, n }) {
    const ref = useRef(null);
    const { ref: how, effect } = given;
    program.grid = () => ref.current;
    useLayoutEffect(() => {
      if (ref.current) handles.add(ref.current);
      if (effect) ref.current.update((frame) => frame.put(effect === 'fixed' ? 0 : 4, 0, `mount ${++mounts}`));
    }, [effect]);
    useEffect(() => {
      log.push('in');
      return () => log.push('out');
    }, []);
    rendered++;
    const props = propsOf(given, (on, f) => (value) => {
      if (n > 0) log.push(`${on} of render ${n}`);
      f(value);
    });
    if (how !== 'none') props.ref = ref;
    return h(CellGrid, props);
  }
  function App() {
    const [p, setP] = useState(given);
    const [n, again] = useState(0);
    api.set = (change) => flushSync(() => setP((given = { ...given, ...change })));
    api.again = () => flushSync(() => again((n) => n + 1));
    const { shown = true, visible = true, dialog, gridKey } = p;
    const grid = shown && h(Boundary, { key: gridKey }, h(Terminal, { given: { ...p, visible: undefined, dialog: undefined }, n }));
    if (dialog) return h(VStack, null, h(Dialog, { title: 'In it' }, grid));
    return h(VStack, null, h(Activity, { mode: visible ? 'visible' : 'hidden' }, grid));
  }
  const root = kit.run({ title: 'Cells', width: 400, height: 300 }, params.has('strict') ? h(StrictMode, null, h(App)) : h(App));
  /** The frames written by `line`, which nobody else holds. */
  const kept = [];
  const line = (n) => {
    const model = { n };
    kept.push(new WeakRef(model));
    return (frame) => frame.put(0, 0, `late ${model.n}`);
  };
  Object.assign(api, {
    unmount: () => root.render(null),
    rendered: () => rendered,
    /** Write through each handle that a ref was given, whose grids are gone; the frames that are kept. */
    async late() {
      for (const handle of handles) {
        handle.update(line(1));
        handle.requestFrame(line(2));
        handle.focus();
      }
      await untilCollected(() => kept.every((r) => r.deref() === undefined));
      return [handles.size, kept.filter((r) => r.deref() !== undefined).length];
    },
    /** Ask for a frame, and take the grid away before it is drawn. */
    goWaiting() {
      program.grid().requestFrame(line(0));
      api.set({ shown: false });
    },
    /** Show a grid, write in it and take it away, `times` times. */
    comeAndGo(times) {
      handles.clear();
      for (let i = 0; i < times; i++) {
        api.set({ shown: true });
        program.print(`line ${i}`);
        program.grid().requestFrame((frame) => frame.put(0, 0, `${i}`));
        program.screen = ['$'];
        api.set({ shown: false });
        handles.clear();
      }
    },
  });
}
offer({
  set: (change) => void api.set(change),
  again: () => void api.again(),
  unmount: () => void api.unmount(),
  rendered: () => api.rendered(),
  late: () => api.late(),
  goWaiting: () => void api.goWaiting(),
  comeAndGo: (times) => void api.comeAndGo(times),
  print: (...lines) => lines.forEach((line) => program.print(line)),
  /** Print `times` lines at the foot of the screen, which send as many to the history. */
  roll(times) {
    program.grid().update((frame) => {
      for (let i = 0; i < times; i++) frame.scroll(0, program.size.rows, 1).put(program.size.rows - 1, 0, `rolled ${i}`);
    });
  },
  screen: () => program.screen,
  drawn: () => program.drawn,
  loop: () => program.loop(),
  stop: () => void (program.looping = false),
  /** Ask for `times` frames at once. */
  flood(times) {
    for (let i = 0; i < times; i++) {
      program.grid().requestFrame((frame) => {
        program.drawn++;
        frame.put(2, 0, `flood ${i}`);
      });
    }
  },
  write: (times) => {
    for (let i = 0; i < times; i++) program.grid().update((frame) => frame.put(2, 0, `${i}`));
  },
  has: () => program.grid() !== null,
  heap: collected,
});
