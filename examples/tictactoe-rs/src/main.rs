//! Two-player tic-tac-toe with a running score:
//!
//! * The whole board is ONE signal (`[Option<Player>; 9]`) — every move is a
//!   single write, and all nine cells re-render from it.
//! * `Button::dynamic` + `enabled` — cell labels and disabled states are
//!   dynamic *props*, so the grid is built once and never rebuilt (no `Dyn`
//!   needed; all state trivially survives).
//! * `memo` — win/draw detection runs once per move, not once per widget.
//! * Game rules (`evaluate`) are plain functions over the board array, kept
//!   apart from view construction.
//!
//! Run natively:            cargo run -p tictactoe-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p tictactoe-rs

use aluminium::prelude::*;

/// A player's mark. Plain `Copy` data, like everything the board holds.
#[derive(Clone, Copy, PartialEq)]
enum Player {
    X,
    O,
}

impl Player {
    fn other(self) -> Player {
        match self {
            Player::X => Player::O,
            Player::O => Player::X,
        }
    }
    fn mark(self) -> &'static str {
        match self {
            Player::X => "X",
            Player::O => "O",
        }
    }
}

/// Nine cells, row-major. `None` is an empty cell.
type Board = [Option<Player>; 9];

/// The eight winning lines, each with the name the status line reports.
const LINES: [([usize; 3], &str); 8] = [
    ([0, 1, 2], "top row"),
    ([3, 4, 5], "middle row"),
    ([6, 7, 8], "bottom row"),
    ([0, 3, 6], "left column"),
    ([1, 4, 7], "middle column"),
    ([2, 5, 8], "right column"),
    ([0, 4, 8], "diagonal"),
    ([2, 4, 6], "anti-diagonal"),
];

/// Where a round stands. `Win` carries the index into [`LINES`] so the
/// status line can say which line won.
#[derive(Clone, Copy, PartialEq)]
enum Outcome {
    Playing,
    Win(Player, usize),
    Draw,
}

/// Pure game rules: scan the eight lines, then check for a full board.
fn evaluate(board: &Board) -> Outcome {
    for (i, (cells, _)) in LINES.iter().enumerate() {
        if let Some(p) = board[cells[0]] {
            if board[cells[1]] == Some(p) && board[cells[2]] == Some(p) {
                return Outcome::Win(p, i);
            }
        }
    }
    if board.iter().all(Option::is_some) {
        Outcome::Draw
    } else {
        Outcome::Playing
    }
}

fn main() -> Result<(), aluminium::AluError> {
    App::new()
        .window(
            Window::new("Tic-Tac-Toe", ui)
                .size(340.0, 460.0)
                .min_size(300.0, 420.0),
        )
        .run()
}

fn ui() -> View {
    // ---- State --------------------------------------------------------
    // Everything lives in the window scope. The grid below uses dynamic
    // props only (no Dyn), so nothing is ever torn down — the scores and
    // the round in progress survive by construction.
    let board = signal::<Board>([None; 9]);
    let turn = signal(Player::X);
    let starter = signal(Player::X); // who opened the current round
    let x_wins = signal(0u32);
    let o_wins = signal(0u32);
    let draws = signal(0u32);

    // One win/draw scan per move, shared by the status line and all nine
    // enabled() bindings; the equality cutoff means dependents aren't
    // notified again while the value stays `Playing`.
    let outcome = memo(move || board.with(evaluate));

    // ---- Actions ------------------------------------------------------
    // Placing a mark. Captures only `Copy` handles, so this one closure is
    // `Copy` and serves all nine cell buttons.
    let play = move |i: usize| {
        let mut b = board.get_untracked();
        if b[i].is_some() || outcome.get_untracked() != Outcome::Playing {
            return; // taken, or round over (those buttons are disabled anyway)
        }
        let p = turn.get_untracked();
        b[i] = Some(p);
        board.set(b);
        // Score the round the moment it ends; otherwise pass the turn.
        match evaluate(&b) {
            Outcome::Win(Player::X, _) => x_wins.update(|n| *n += 1),
            Outcome::Win(Player::O, _) => o_wins.update(|n| *n += 1),
            Outcome::Draw => draws.update(|n| *n += 1),
            Outcome::Playing => turn.set(p.other()),
        }
    };

    // New round: clear the board, keep the score. The loser opens the next
    // round; on a draw (or an abandoned round) the opener alternates.
    let new_round = move || {
        let next = match outcome.get_untracked() {
            Outcome::Win(winner, _) => winner.other(),
            _ => starter.get_untracked().other(),
        };
        board.set([None; 9]);
        turn.set(next);
        starter.set(next);
    };

    // ---- View ---------------------------------------------------------
    Page::new()
        .child(
            VStack::new()
                .grow()
                .align(Align::Center)
                .justify(Justify::Center)
                .child(
                    Text::dynamic(move || match outcome.get() {
                        Outcome::Playing => format!("{} to move", turn.get().mark()),
                        Outcome::Win(p, line) => {
                            format!("{} wins — {}", p.mark(), LINES[line].1)
                        }
                        Outcome::Draw => "Draw".to_string(),
                    })
                    .text_style(TextRole::Title2),
                )
                .child(grid(board, outcome, play))
                .child(Button::new("New round").on_click(new_round))
                .child(
                    Text::dynamic(move || {
                        format!(
                            "X {} · O {} · draws {}",
                            x_wins.get(),
                            o_wins.get(),
                            draws.get()
                        )
                    })
                    .color(ColorToken::SecondaryLabel),
                ),
        )
        .into()
}

/// The 3×3 grid: three fixed rows of three square buttons.
fn grid(
    board: Signal<Board>,
    outcome: Memo<Outcome>,
    play: impl Fn(usize) + Copy + 'static,
) -> VStack {
    VStack::new().children(
        (0..3).map(|row| {
            HStack::new().children((0..3).map(|c| cell(board, outcome, play, row * 3 + c)))
        }),
    )
}

/// A cell's side. A board square is sized for the game, not for text, so
/// no control metric fits it.
const CELL: f32 = 72.0;

/// One cell: a square button whose label mirrors the board and which
/// disables itself once taken — or once the round is over.
fn cell(
    board: Signal<Board>,
    outcome: Memo<Outcome>,
    play: impl Fn(usize) + Copy + 'static,
    i: usize,
) -> Button {
    Button::dynamic(move || board.with(|b| b[i].map_or(String::new(), |p| p.mark().to_string())))
        .control_size(ControlSize::Large)
        .width(CELL)
        .height(CELL)
        .on_click(move || play(i))
        .enabled(move || outcome.get() == Outcome::Playing && board.with(|b| b[i].is_none()))
}
