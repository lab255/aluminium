// Tic-tac-toe: the twin of examples/tictactoe-rs. A grid of surfaces that are
// buttons while they can be played, in the theme's colours, and one place
// that shows whose move it is or how the round ended.
//
// Run natively:            cargo run -p alu -- run examples/tictactoe.ts
// Validate without a GUI:  cargo run -p alu -- run examples/tictactoe.ts --headless

import { batch, computed, Dyn, run, signal, Spacer, ui } from '@able.online/aluminium';

type Player = 'X' | 'O';
type Board = readonly (Player | null)[];

/** The lines that win, and what each is called. */
const LINES: readonly { cells: readonly number[]; name: string }[] = [
  { cells: [0, 1, 2], name: 'top row' },
  { cells: [3, 4, 5], name: 'middle row' },
  { cells: [6, 7, 8], name: 'bottom row' },
  { cells: [0, 3, 6], name: 'left column' },
  { cells: [1, 4, 7], name: 'middle column' },
  { cells: [2, 5, 8], name: 'right column' },
  { cells: [0, 4, 8], name: 'diagonal' },
  { cells: [2, 4, 6], name: 'anti-diagonal' },
];

/** Where a round stands; a win is the index of its line in `LINES`. */
function evaluate(board: Board): number | 'playing' | 'draw' {
  const won = LINES.findIndex(({ cells: [a, b, c] }) => board[a!] && board[a!] === board[b!] && board[a!] === board[c!]);
  if (won >= 0) return won;
  return board.includes(null) ? 'playing' : 'draw';
}

const EMPTY: Board = Array(9).fill(null);
const other = (p: Player): Player => (p === 'X' ? 'O' : 'X');

const board = signal<Board>(EMPTY);
const turn = signal<Player>('X');
const wins = { X: signal(0), O: signal(0) };
const draws = signal(0);
/** Who opened this round. */
let starter: Player = 'X';

/** Read once a move, by everything below. */
const outcome = computed(() => evaluate(board.get()));

function play(i: number) {
  if (board.peek()[i] || evaluate(board.peek()) !== 'playing') return;
  const player = turn.peek();
  batch(() => {
    board.update((b) => b.map((mark, at) => (at === i ? player : mark)));
    const now = evaluate(board.peek());
    if (now === 'playing') turn.set(other(player));
    else (now === 'draw' ? draws : wins[player]).update((n) => n + 1);
  });
}

/** Clear the board and keep the score. The loser opens, or else the other. */
function newRound() {
  const last = evaluate(board.peek());
  starter = other(typeof last === 'number' ? turn.peek() : starter);
  batch(() => {
    board.set(EMPTY);
    turn.set(starter);
  });
}

function status() {
  const now = outcome.get();
  if (now === 'playing') {
    return ui.HStack({ justify: 'center' }, ui.Text({ text: () => `${turn.get()} to move`, role: 'title2' }));
  }
  const again = { action: 'Play Again', onInvoke: newRound };
  return now === 'draw'
    ? ui.Banner({ severity: 'info', title: 'Draw', message: 'Every cell is taken and nobody has a line.', ...again })
    : ui.Banner({
        severity: 'success',
        title: `${turn.peek()} wins`,
        message: `Three in the ${LINES[now]!.name}.`,
        ...again,
      });
}

/** One cell: a button while it can be played, and then only its mark. */
function cell(i: number) {
  const mark = () => board.get()[i];
  const playable = computed(() => outcome.get() === 'playing' && !mark());
  const winning = () => {
    const now = outcome.get();
    return typeof now === 'number' && LINES[now]!.cells.includes(i);
  };
  return Dyn(() => ui.Surface({
    role: 'none',
    height: 80,
    align: 'center',
    justify: 'center',
    background: () => (winning() ? 'successBackground' : 'controlBackground'),
    hoverBackground: 'fillHover',
    borderColor: 'border',
    borderWidth: 'borderWidth',
    cornerRadius: 'radiusMedium',
    a11yLabel: () => `Row ${Math.floor(i / 3) + 1}, column ${(i % 3) + 1}: ${mark() ?? 'empty'}`,
    testId: `cell-${i}`,
    onInvoke: playable.get() ? () => play(i) : undefined,
  },
    ui.Text({
      text: () => mark() ?? '',
      role: 'largeTitle',
      color: () => (mark() === 'X' ? 'accent' : 'label'),
      a11yHidden: true,
    }),
  ));
}

run({
  title: 'Tic-Tac-Toe',
  width: 380,
  height: 480,
  minWidth: 340,
  minHeight: 440,
  commands: {
    standard: true,
    groups: [{
      group: { title: 'Game' },
      items: [{ id: 'game.new_round', title: 'New Round', shortcut: 'primary+n', onInvoke: newRound }],
    }],
  },
}, () => ui.Page({ gap: 'group' },
  Dyn(status),
  ui.HStack({ justify: 'center' },
    ui.Grid({ columns: ['80', '80', '80'], align: 'start' }, ...EMPTY.map((_, i) => cell(i))),
  ),
  Spacer(),
  ui.HStack({},
    ui.Text({
      text: () => `X ${wins.X.get()} · O ${wins.O.get()} · Draws ${draws.get()}`,
      color: 'secondaryLabel',
    }),
    Spacer(),
    ui.Button({ label: 'New Round', onInvoke: newRound }),
  ),
));
