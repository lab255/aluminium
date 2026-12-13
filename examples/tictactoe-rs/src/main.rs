//! Two-player tic-tac-toe with a running score:
//!
//! * The whole board is ONE signal (`[Option<Player>; 9]`) — every move is a
//!   single write, and all nine cells re-render from it.
//! * The board is a `Grid` of clickable `Surface`s: tokens colour them (the
//!   control background, a hover fill, the success background for the
//!   winning line) and the theme rounds them. Their marks and states are
//!   dynamic *props*, so the board is built once and never rebuilt.
//! * `memo` — win/draw detection runs once per move, not once per widget.
//! * The result is a `Banner`; New Round is also a command (⌘N, Ctrl+N).
//! * Game rules (`evaluate`) are plain functions over the board array, kept
//!   apart from view construction.
//!
//! Run natively:            cargo run -p tictactoe-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p tictactoe-rs

use aluminium::components::{ColumnWidth, Grid, GridColumn};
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

/// The game's state: plain signals, created once for the app so the
/// window and the menu bar share them.
#[derive(Clone, Copy)]
struct Game {
    board: Signal<Board>,
    turn: Signal<Player>,
    /// Who opened the current round.
    starter: Signal<Player>,
    x_wins: Signal<u32>,
    o_wins: Signal<u32>,
    draws: Signal<u32>,
}

impl Game {
    fn new() -> Self {
        Game {
            board: signal([None; 9]),
            turn: signal(Player::X),
            starter: signal(Player::X),
            x_wins: signal(0),
            o_wins: signal(0),
            draws: signal(0),
        }
    }

    /// Place the current player's mark in cell `i`, if the cell is free and
    /// the round is on.
    fn play(self, i: usize) {
        let mut b = self.board.get_untracked();
        if b[i].is_some() || evaluate(&b) != Outcome::Playing {
            return;
        }
        let p = self.turn.get_untracked();
        b[i] = Some(p);
        self.board.set(b);
        // Score the round the moment it ends; otherwise pass the turn.
        match evaluate(&b) {
            Outcome::Win(Player::X, _) => self.x_wins.update(|n| *n += 1),
            Outcome::Win(Player::O, _) => self.o_wins.update(|n| *n += 1),
            Outcome::Draw => self.draws.update(|n| *n += 1),
            Outcome::Playing => self.turn.set(p.other()),
        }
    }

    /// Clear the board, keep the score. The loser opens the next round; on
    /// a draw (or an abandoned round) the opener alternates.
    fn new_round(self) {
        let next = match self.board.with_untracked(evaluate) {
            Outcome::Win(winner, _) => winner.other(),
            _ => self.starter.get_untracked().other(),
        };
        batch(|| {
            self.board.set([None; 9]);
            self.turn.set(next);
            self.starter.set(next);
        });
    }
}

fn main() -> Result<(), aluminium::AluError> {
    app().0.run()
}

/// The app, and the state it owns (returned for the tests).
fn app() -> (App, Game) {
    // The state lives in a scope of its own, which goes when the app and
    // its windows do.
    let (scope, game) = aluminium::reactive::create_scope(Game::new);
    let owner = Owner::new(scope);
    let app = App::new()
        // TODO(WS-10B): declare New Round as a `Command`, so each idiom
        // places it. Until then it is an item of the menu bar.
        .menu_bar(move || {
            MenuBar::new()
                .menu(
                    Menu::new("Game")
                        .item(
                            MenuItem::new("New Round", move || game.new_round())
                                .shortcut(Shortcut::primary('n')),
                        )
                        .separator()
                        .item(MenuItem::role(MenuRole::CloseWindow))
                        .item(MenuItem::role(MenuRole::Quit)),
                )
                .menu(Menu::standard_window())
        })
        .window(
            Window::new("Tic-Tac-Toe", move || {
                owner.hold();
                ui(game)
            })
            // Window sizes are the app's choice; no token describes
            // them. The minimum fits the board, the result banner and
            // the footer inside the window margin on every platform.
            .size(380.0, 480.0)
            // As above.
            .min_size(340.0, 440.0),
        );
    (app, game)
}

/// Owns the scope the app's state lives in, and disposes it when its last
/// holder lets go: the window builder (so the state goes with the app)
/// and each window built from it (so no window outlives its state).
#[derive(Clone)]
struct Owner {
    // Held, never read: the last clone dropped disposes the scope.
    _scope: std::rc::Rc<OwnedScope>,
}

struct OwnedScope(aluminium::reactive::Scope);

impl Drop for OwnedScope {
    fn drop(&mut self) {
        aluminium::reactive::dispose_scope(self.0);
    }
}

impl Owner {
    fn new(scope: aluminium::reactive::Scope) -> Self {
        Owner {
            _scope: std::rc::Rc::new(OwnedScope(scope)),
        }
    }

    /// Keep the state alive while the window being built is open.
    fn hold(&self) {
        let held = self.clone();
        on_cleanup(move || drop(held));
    }
}

fn ui(game: Game) -> View {
    // One win/draw scan per move, shared by the status line, the banner and
    // all nine cells; the equality cutoff means dependents aren't notified
    // again while the value stays `Playing`.
    let outcome = memo(move || game.board.with(evaluate));

    Page::new()
        .spacing(Space::Group)
        // While the round is on: whose move it is, centred over the board.
        // Once it ends: a banner with the result and a button to play
        // again. One slot, so the page keeps one gap above the board.
        .child(Dyn::new(move || match outcome.get() {
            Outcome::Playing => HStack::new()
                .justify(Justify::Center)
                .child(
                    Text::dynamic(move || format!("{} to move", game.turn.get().mark()))
                        .text_style(TextRole::Title2),
                )
                .into(),
            Outcome::Win(p, line) => result(
                game,
                Severity::Success,
                format!("{} wins", p.mark()),
                format!("Three in the {}.", LINES[line].1),
            ),
            Outcome::Draw => result(
                game,
                Severity::Info,
                "Draw".to_string(),
                "Every cell is taken and nobody has a line.".to_string(),
            ),
        }))
        .child(
            HStack::new()
                .justify(Justify::Center)
                .child(board(game, outcome)),
        )
        .child(Spacer::new())
        // Footer: the running score, and New Round for a round in play.
        .child(
            HStack::new()
                .child(
                    Text::dynamic(move || {
                        format!(
                            "X {} · O {} · Draws {}",
                            game.x_wins.get(),
                            game.o_wins.get(),
                            game.draws.get()
                        )
                    })
                    .color(ColorToken::SecondaryLabel),
                )
                .child(Spacer::new())
                .child(Button::new("New Round").on_click(move || game.new_round())),
        )
        .into()
}

/// The result banner, with a button to play again.
fn result(game: Game, severity: Severity, title: String, message: String) -> View {
    Banner::new(severity, title)
        .message(message)
        .action("Play Again", move || game.new_round())
        .into()
}

/// The 3×3 board: a grid of nine fixed-size cells.
fn board(game: Game, outcome: Memo<Outcome>) -> View {
    let column = GridColumn::new(ColumnWidth::Points(CELL));
    (0..3)
        .fold(
            Grid::new()
                .columns([column, column, column])
                .align(Align::Start),
            |grid, row| grid.row((0..3).map(|c| cell(game, outcome, row * 3 + c))),
        )
        .into()
}

/// A cell's side. A board square is sized for the game, not for text, so
/// no control metric fits it.
const CELL: f32 = 80.0;

/// One cell: a surface whose mark mirrors the board. While it can be
/// played it is a button (clickable, focusable, filled on hover); once
/// marked, or when the round is over, it is not. It fills in the success
/// colour when it is part of the winning line.
///
/// TODO(WS-10): a surface has no reactive enabled state yet, so the cell
/// is rebuilt when it stops (or starts) being playable — one cell per
/// move — instead of patching an `enabled` prop.
fn cell(game: Game, outcome: Memo<Outcome>, i: usize) -> View {
    let hovered = signal(false);
    let playable =
        memo(move || outcome.get() == Outcome::Playing && game.board.with(|b| b[i]).is_none());
    Dyn::new(move || {
        let playable = playable.get();
        if !playable {
            hovered.set(false);
        }
        cell_surface(game, outcome, i, playable, hovered)
    })
    .into()
}

/// The surface of cell `i`, as a button while it is `playable`.
fn cell_surface(
    game: Game,
    outcome: Memo<Outcome>,
    i: usize,
    playable: bool,
    hovered: Signal<bool>,
) -> View {
    let mark = move || game.board.with(|b| b[i]);
    let winning = move || match outcome.get() {
        Outcome::Win(_, line) => LINES[line].0.contains(&i),
        _ => false,
    };
    let radius = use_theme().with(|t| t.metrics.radius.medium);
    let border = use_theme().with(|t| t.metrics.border_width);
    let (row, column) = (i / 3 + 1, i % 3 + 1);
    let surface = Surface::new()
        .dynamic_background(move || {
            if winning() {
                ColorToken::SuccessBackground
            } else if hovered.get() {
                ColorToken::FillHover
            } else {
                ColorToken::ControlBackground
            }
        })
        .border_color(ColorToken::Border)
        .border_width(border)
        .corner_radius(radius)
        .height(CELL)
        .align(Align::Center)
        .justify(Justify::Center)
        .a11y_label(move || {
            let state = mark().map_or("empty", Player::mark);
            format!("Row {row}, column {column}: {state}")
        })
        .test_id(format!("cell-{i}"))
        .child(
            Text::dynamic(move || mark().map_or(String::new(), |p| p.mark().to_string()))
                .text_style(TextRole::LargeTitle)
                .dynamic_color(move || match mark() {
                    Some(Player::X) => ColorToken::Accent,
                    _ => ColorToken::Label,
                })
                .a11y_hidden(true),
        );
    if playable {
        surface
            .on_hover(move |inside| hovered.set(inside))
            .on_click(move || game.play(i))
            .a11y_role(AccessibilityRole::Button)
            .into()
    } else {
        surface.focusable(false).into()
    }
}

#[cfg(test)]
mod owner_tests {
    use super::*;

    /// Dropping the app disposes the state it built, so building it again
    /// (as the test kit does, many times) leaves no signals behind.
    #[test]
    fn dropping_the_app_disposes_its_state() {
        let (app, game) = app();
        assert!(game.board.try_with(|_| ()).is_ok());
        drop(app);
        assert!(game.board.try_with(|_| ()).is_err());
    }
}
