// A program that prints faster than the screen shows, in a `ui.CellGrid`:
// 50 MB of coloured lines of `ls -l` (docs/design/WAVE6.md §6.7: 25 frames a
// second). Run it with a release build of the host's library, in a window:
//
//   cargo build --release -p aluminium-node -p alu
//   ALUMINIUM_NODE_ADDON=<the library> node packages/aluminium-node/bin/alu-node.js \
//     run packages/aluminium-ts/test/bench/flood.ts
//
// `MB=10` prints less. `EMULATOR=<file>` parses with the `Emulator` of that
// module instead of the few lines here, which know colours and line ends.
import { cellStyle, run, ui } from 'aluminium';
import type { CellFrame, CellStyle } from 'aluminium';

const { process, setImmediate } = globalThis as any;
const megabytes = Number(process.env.MB ?? 50);
const now = () => performance.now();
const pause = () => new Promise((done) => setImmediate(done));

type Runs = [text: string, style: CellStyle][];
interface Screen {
  /** Whether something is not painted yet. */
  readonly behind: boolean;
  write(text: string): void;
  paint(frame: CellFrame): void;
  resize(columns: number, rows: number): void;
}

/** Lines that go up: colours, and nothing else a terminal does. */
class Lines implements Screen {
  private styles = new Map<string, CellStyle>([
    ['0', cellStyle()],
    ['1', cellStyle({ bold: true })],
    ['32', cellStyle({ foreground: 'green' })],
    ['34', cellStyle({ foreground: 'blue' })],
  ]);
  private style = this.styles.get('0')!;
  private rows = 37;
  /** An escape sequence whose end has not come yet. */
  private rest = '';
  private fresh: Runs[] = [];
  private line: Runs = [];
  /** Lines on the screen, and those that go before the next are painted. */
  private filled = 0;
  get behind() {
    return this.fresh.length > 0;
  }
  resize(_columns: number, rows: number) {
    this.rows = rows;
  }
  write(some: string) {
    const text = this.rest + some;
    this.rest = '';
    let at = 0;
    while (at < text.length) {
      let end = at;
      while (end < text.length && text.charCodeAt(end) >= 32) end++;
      if (end > at) this.line.push([text.slice(at, end), this.style]);
      if (text[end] === '\x1b') {
        const m = text.indexOf('m', end);
        if (m < 0) {
          this.rest = text.slice(end);
          break;
        }
        this.style = this.styles.get(text.slice(end + 2, m))!;
        at = m + 1;
      } else {
        if (text[end] === '\n') {
          this.fresh.push(this.line);
          this.line = [];
        }
        at = end + 1;
      }
    }
    // Of what scrolled past unseen, the last 10,000 lines are the history.
    if (this.fresh.length > 20_000) this.fresh = this.fresh.slice(-10_000);
  }
  paint(frame: CellFrame) {
    const lines = this.fresh.splice(0, 200);
    for (let i = 0; i < lines.length; i += this.rows) {
      const some = lines.slice(i, i + this.rows);
      const over = Math.max(0, this.filled + some.length - this.rows);
      if (over > 0) frame.scroll(0, this.rows, over);
      this.filled = Math.min(this.rows, this.filled + some.length);
      some.forEach((runs, n) => {
        let column = 0;
        for (const [text, style] of runs) {
          frame.put(this.filled - some.length + n, column, text, style);
          column += text.length;
        }
      });
    }
  }
}

/** Another emulator, whose `paint()` gives edits as the core takes them. */
async function emulator(file: string): Promise<Screen> {
  const { Emulator } = await import(file);
  const inner = new Emulator(100, 37, 10_000);
  return {
    get behind() {
      return inner.behind;
    },
    write: (text) => inner.write(text),
    resize: (columns, rows) => inner.resize(columns, rows),
    paint(frame) {
      for (const edit of inner.paint(200)) (frame as any)._edits.push(JSON.stringify(edit));
    },
  };
}

const screen: Screen = process.env.EMULATOR ? await emulator(process.env.EMULATOR) : new Lines();
const grid: any = ui.CellGrid.handle();
const size = { columns: 0, rows: 0 };

let frames = 0;
let gap = 0;
let last = 0;
let painting = 0;
let written = 0;
let shown = 0;
let waits = 0;
let asked = 0;
const draw = (frame: CellFrame) => {
  const start = now();
  if (last) gap = Math.max(gap, start - last);
  last = start;
  screen.paint(frame);
  painting += now() - start;
  frames++;
  written = Math.max(written, asked);
  if (screen.behind) grid.requestFrame(draw);
};
const drawn = grid._drawn;
let sent = 0;
const trips: number[] = [];
grid._drawn = () => {
  shown = written;
  trips.push(now() - last);
  drawn();
};

const line = (i: number) =>
  `\x1b[32m-rw-r--r--\x1b[0m  1 user  staff \x1b[1m${String(i).padStart(8)}\x1b[0m Dec 25 09:41 \x1b[34msrc/module_${i}/file.rs\x1b[0m\r\n`;
const middle = (all: number[], part: number) => all.sort((a, b) => a - b)[Math.floor((all.length - 1) * part)]?.toFixed(1);

async function flood() {
  while (size.columns === 0) await pause();
  let text = '';
  for (let i = 0; text.length < 1 << 20; i++) text += line(i);
  const cpu = process.cpuUsage();
  const start = now();
  let bytes = 0;
  let parsing = 0;
  let longest = 0;
  while (bytes < megabytes * 1e6) {
    for (let at = 0; at < text.length; at += 65536) {
      const some = text.slice(at, at + 65536);
      const before = now();
      screen.write(some);
      const took = now() - before;
      parsing += took;
      longest = Math.max(longest, took);
      bytes += some.length;
      asked++;
      grid.requestFrame(draw);
      await pause();
    }
  }
  while (screen.behind || shown < asked) await pause();
  const time = now() - start;
  const { user, system } = process.cpuUsage(cpu);
  const { loadavg } = await import('node:os' as string);
  console.log(
    `${size.columns}×${size.rows}, load ${loadavg()[0].toFixed(1)}: ${(bytes / 1e6).toFixed(0)} MB in ${(time / 1e3).toFixed(2)} s ` +
      `(${(bytes / 1e3 / time).toFixed(1)} MB/s), ${((frames * 1e3) / time).toFixed(1)} frames a second, longest gap ${gap.toFixed(0)} ms\n` +
      `parsing ${parsing.toFixed(0)} ms (longest ${longest.toFixed(1)}), painting ${painting.toFixed(0)} ms, ` +
      `a frame until the UI has drawn it ${middle(trips, 0.5)} ms (95 %: ${middle(trips, 0.95)}), process ${((user + system) / 1e6).toFixed(2)} s of CPU`,
  );
  process.exit(0);
}

run({ title: 'Flood', width: 900, height: 600 }, () => {
  void flood();
  return ui.CellGrid({
    handle: grid,
    label: 'Flood',
    onInput: () => {},
    onResize: (to: { columns: number; rows: number }) => {
      Object.assign(size, to);
      screen.resize(to.columns, to.rows);
      grid.update((frame: CellFrame) => frame.resize(to.columns, to.rows));
    },
  } as any);
});
