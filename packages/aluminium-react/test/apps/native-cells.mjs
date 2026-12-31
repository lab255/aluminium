// A cell grid in a real window, for test/native.mjs: its program writes the size
// that it was told, a prompt with what was typed, and each input that it heard.
import { createElement as h, useRef, useState } from 'react';
import { Button, CellGrid, run, VStack } from '@able.online/aluminium-react';

function App() {
  const [small, setSmall] = useState(false);
  const grid = useRef(null);
  const program = useRef({ size: '', typed: '', heard: [] }).current;
  const draw = () =>
    grid.current?.update((frame) => {
      frame.clearAll();
      [program.size, `$ ${program.typed}`, program.heard.join(' ')].forEach((line, row) => frame.put(row, 0, line));
    });
  const terminal = h(CellGrid, {
    ref: grid,
    label: 'Terminal',
    onResize: ({ columns, rows }) => {
      program.size = `size ${columns} by ${rows}`;
      draw();
    },
    onInput: (input) => {
      // Not the focus, which also comes.
      if (input.type !== 'text') return;
      program.typed += input.text;
      program.heard.push(`text:${input.text}`);
      draw();
    },
  });
  // It fills the box around it.
  return h(VStack, null,
    h(VStack, { width: small ? 280 : 360, height: small ? 100 : 200 }, terminal),
    h(Button, { label: 'smaller', onInvoke: () => setSmall(true) }));
}
run({ title: 'Grid', width: 400, height: 300 }, h(App));
