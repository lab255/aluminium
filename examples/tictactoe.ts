// Tic-tac-toe — two players, one window, and a running score. A direct port
// of examples/tictactoe-rs: the whole board in ONE array signal, dynamic
// button labels and enabled() bindings (the grid is built once, never
// rebuilt), a computed() for win/draw detection, and game rules kept in
// plain functions apart from the view.
//
// Run natively:            cargo run -p alu -- run examples/tictactoe.ts
// Validate without a GUI:  cargo run -p alu -- run examples/tictactoe.ts --headless

// Layout values are the default macOS theme's, as the Rust twin gets them
// from tokens (window margin 20, control spacing 8, button spacing 12; text
// roles as point sizes) until the design kit reaches TypeScript (WS-8
// Phase D).

import { signal, computed, Column, Row, Text, Button, run } from 'aluminium';

type Player = 'X' | 'O';
/** One board cell: a mark, or '' while empty. */
type Cell = Player | '';

/** Where a round stands; a win remembers which line won for the status. */
type Outcome =
  | { kind: 'playing' }
  | { kind: 'win'; player: Player; line: string }
  | { kind: 'draw' };

/** The eight winning lines, each with the name the status line reports. */
const LINES: [number[], string][] = [
  [[0, 1, 2], 'top row'],
  [[3, 4, 5], 'middle row'],
  [[6, 7, 8], 'bottom row'],
  [[0, 3, 6], 'left column'],
  [[1, 4, 7], 'middle column'],
  [[2, 5, 8], 'right column'],
  [[0, 4, 8], 'diagonal'],
  [[2, 4, 6], 'anti-diagonal'],
];

/** Pure game rules: scan the eight lines, then check for a full board. */
function evaluate(board: Cell[]): Outcome {
  for (const [cells, line] of LINES) {
    const p = board[cells[0]];
    if (p !== '' && board[cells[1]] === p && board[cells[2]] === p) {
      return { kind: 'win', player: p, line };
    }
  }
  return board.every((c: Cell) => c !== '') ? { kind: 'draw' } : { kind: 'playing' };
}

const other = (p: Player): Player => (p === 'X' ? 'O' : 'X');

run({ title: 'Tic-Tac-Toe', width: 340, height: 460, minWidth: 300, minHeight: 420 }, () => {
  // ---- State ----------------------------------------------------------
  // Everything lives in the root scope. The grid uses dynamic props only
  // (no Dyn), so nothing is ever torn down — scores and the round in
  // progress survive by construction.
  const board = signal<Cell[]>(Array(9).fill(''));
  const turn = signal<Player>('X');
  const starter = signal<Player>('X'); // who opened the current round
  const xWins = signal(0);
  const oWins = signal(0);
  const draws = signal(0);

  // One win/draw scan per move, shared by the status line and all nine
  // enabled() bindings.
  const outcome = computed(() => evaluate(board.get()));

  // ---- Actions --------------------------------------------------------
  // Placing a mark, shared by all nine cell buttons.
  const play = (i: number) => {
    const b = [...board.get()];
    if (b[i] !== '' || outcome.get().kind !== 'playing') return; // taken or round over
    const p = turn.get();
    b[i] = p;
    board.set(b);
    // Score the round the moment it ends; otherwise pass the turn.
    const after = evaluate(b);
    if (after.kind === 'win') (after.player === 'X' ? xWins : oWins).update((n: number) => n + 1);
    else if (after.kind === 'draw') draws.update((n: number) => n + 1);
    else turn.set(other(p));
  };

  // New round: clear the board, keep the score. The loser opens the next
  // round; on a draw (or an abandoned round) the opener alternates.
  const newRound = () => {
    const end = outcome.get();
    const next = end.kind === 'win' ? other(end.player) : other(starter.get());
    board.set(Array(9).fill(''));
    turn.set(next);
    starter.set(next);
  };

  // One cell: a square button whose label mirrors the board and which
  // disables itself once taken — or once the round is over.
  const cell = (i: number) =>
    Button(() => board.get()[i])
      .controlSize('large')
      .width(72)
      .height(72)
      .onClick(() => play(i))
      .enabled(() => outcome.get().kind === 'playing' && board.get()[i] === '');

  return Column(
    Column(
    Text(() => {
      const o = outcome.get();
      if (o.kind === 'win') return `${o.player} wins — ${o.line}`;
      if (o.kind === 'draw') return 'Draw';
      return `${turn.get()} to move`;
    })
      // The title 2 role: 17 pt.
      .fontSize(17),
    Column(
      Row(cell(0), cell(1), cell(2)).gap(8),
      Row(cell(3), cell(4), cell(5)).gap(8),
      Row(cell(6), cell(7), cell(8)).gap(8),
    ).gap(8),
    Button('New round').onClick(newRound),
    Text(() => `X ${xWins.get()} · O ${oWins.get()} · draws ${draws.get()}`).color({ system: 'secondaryLabel' }),
    )
      .grow()
      .gap(8)
      .align('center')
      .justify('center'),
  )
    .padding(20)
    .gap(8);
});
