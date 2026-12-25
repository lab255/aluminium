// `ui.CellGrid` and a program that writes in it, for cells.json.
import * as aluminium from 'aluminium';
import { capabilities, cellStyle, cellWidth, run, Show, signal, Text, ui } from 'aluminium';

const log = signal('');
const say = (text: string) => log.set(text);
const held = signal('');
const shown = signal(true);
const size = signal('');
const grid = ui.CellGrid.handle();
const green = cellStyle({ foreground: 'green', bold: true });

/** The program's own screen: what it believes the grid shows. */
let screen = ['$ make', 'ok'];
let columns = 20;
let drawn = 0;
let sizes = 0;

/** Write the whole screen. */
const redraw = () =>
  grid.update((frame) => {
    frame.clearAll();
    screen.forEach((line, row) => frame.put(row, 0, line, row === 0 ? green : undefined));
    frame.cursor({ row: screen.length - 1, column: screen.at(-1)!.length });
  });

/** Add a line, and write only that. */
const partial = (line: string) => {
  screen.push(line);
  grid.update((frame) => frame.put(screen.length - 1, 0, line));
};

// Before there is a window: it goes with the first frame.
grid.update((frame) => frame.put(4, 0, 'starting'));

run({ title: 'Cells', width: 400, height: 500 }, () =>
  ui.Page(
    {},
    ui.Text({ text: log }),
    ui.Text({ text: size }),
    ui.Text({ text: held }),
    Text(() => `a grid here: ${capabilities.cellGrid}`),
    Text(`widths ${cellWidth('a')} ${cellWidth('漢')} ${cellWidth('\u0301')} ${cellWidth('😀')}`),
    Show(
      () => shown.get(),
      () =>
        ui.CellGrid({
          label: 'Terminal',
          height: 100,
          handle: grid,
          onInput: (input) => {
            say(JSON.stringify(input));
            if (input.type === 'text') grid.update((frame) => frame.put(3, 0, input.text).echo());
          },
          onResize: (s) => {
            columns = s.columns;
            size.set(`${s.columns} by ${s.rows}`);
            sizes++;
            redraw();
          },
          onClear: () => {
            // What came before this is gone; the prompt stays.
            screen = [`$ (${columns})`];
            redraw();
          },
        }),
    ),
    ui.Button({ label: 'Print', onInvoke: () => partial(`line ${screen.length}`) }),
    ui.Button({
      label: 'Flood',
      onInvoke: () => {
        for (let i = 0; i < 1000; i++) {
          grid.requestFrame((frame) => {
            drawn++;
            frame.put(2, 0, `flood ${i}`);
          });
        }
      },
    }),
    ui.Button({ label: 'Drawn', onInvoke: () => say(`drawn ${drawn}, ${sizes} sizes`) }),
    ui.Button({ label: 'Hide', onInvoke: () => shown.update((s) => !s) }),
    ui.Button({
      label: 'Held',
      onInvoke: () => {
        const { nodes, callbacks, scopes } = (aluminium as any).__coverage.held();
        held.set(`${nodes} nodes, ${callbacks} callbacks, ${scopes} scopes`);
      },
    }),
  ),
);
