// Pickers, the pointer, a drawn shape, assistive technology and the parts
// of a sidebar, for inputs.json.
import * as aluminium from 'aluminium';
import { run, Shape, signal, Surface, Text, ui } from 'aluminium';

const log = signal('');
const say = (text: string) => log.set(text);
const day = signal<string | null>('2026-12-25');
const colour = signal('#336699');
const level = signal(3);
const page = signal<string | null>('home');
const held = signal('');

run({ title: 'Inputs', width: 700, height: 700 }, () =>
  ui.NavigationSplit({
    sidebar: ui.Sidebar({
      label: 'Pages',
      items: [
        { key: 'home', title: 'Home', icon: 'home' },
        { key: 'mail', title: 'Mail' },
      ],
      selected: page,
      contextMenu: [{ title: 'Rename', onInvoke: (keys) => say(`rename ${JSON.stringify(keys)}`) }],
      footerAction: ui.Button({ label: 'New page', onInvoke: () => say('new page') }),
    }),
    content: ui.Page(
      {},
      ui.Text({ text: log }),
      ui.Text({ text: held }),
      Text(() => `day ${day.get()}, colour ${colour.get()}, level ${level.get()}, page ${page.get()}`),
      ui.DatePicker({ a11yLabel: 'Day', value: day, onChange: (value) => say(`date ${value}`) }),
      ui.ColorPicker({ a11yLabel: 'Colour', value: colour, pickerStyle: 'inline', onChange: (value, final) => say(`colour ${value} ${final}`) }),
      Surface(
        Shape(() => ({ viewBox: [100, 10], d: `M 0 0 L ${level.get() * 10} 0 L ${level.get() * 10} 10 L 0 10 Z` }))
          .gradient({ from: [0, 0], to: [1, 0], stops: [[0, '#003366'], [1, '#3399ff']] })
          .testId('fill'),
      )
        .width(100)
        .height(10)
        .accessibilityLabel('Level')
        .accessibilityRole('slider')
        .accessibilityRange(() => ({ value: level.get(), min: 0, max: 10, text: `${level.get()} of 10` }))
        .onAdjust((value) => level.set(value))
        .onPointer((e) => say(`${e.phase} ${e.x} ${e.y} ${e.button} ${e.clickCount}`)),
      ui.List({
        label: 'Rows',
        items: ['Locked', 'Open row'],
        key: (row) => row,
        row: (row) => ({ title: row, disabled: row === 'Locked', testId: `row.${row.length}` }),
        onSelect: (key) => say(`row ${key}`),
      }),
      ui.Button({
        label: 'Held',
        onInvoke: () => {
          const { nodes, callbacks, scopes } = (aluminium as any).__coverage.held();
          held.set(`${nodes} nodes, ${callbacks} callbacks, ${scopes} scopes`);
        },
      }),
    ),
  }),
);
