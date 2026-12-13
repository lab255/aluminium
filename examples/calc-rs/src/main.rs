//! A four-function calculator — a classic immediate-execution state machine
//! behind a keypad that fills the window:
//!
//! * The whole calculator lives in ONE `signal` holding plain data; plain
//!   helper functions implement every key, and the UI only dispatches
//!   button labels to them.
//! * `Text::dynamic` + `align_text(TextAlign::End)` — the display
//!   re-renders from state and right-aligns like a real calculator, with
//!   the pending operation above it in the secondary colour.
//! * The keypad is drawn in the themed tier (`ThemeScope::control_style`),
//!   whose buttons stretch: five rows share the height the display leaves
//!   and four keys share each row's width, so the keypad fills the window
//!   at any size. Operators are prominent (the accent), the rest bordered.
//! * Spacing comes from the theme (`Page`, `VStack`, `HStack`), the display
//!   from text roles and the keys from `ControlSize::Large`. No numbers.
//!
//! Run natively:            cargo run -p calc-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p calc-rs

use aluminium::prelude::*;

/// Maximum characters in one typed entry — keeps the display in bounds.
const MAX_ENTRY: usize = 14;

/// The keyboard, row by row; every button dispatches its label to `press`.
const KEYS: [[&str; 4]; 5] = [
    ["C", "±", "%", "÷"],
    ["7", "8", "9", "×"],
    ["4", "5", "6", "−"],
    ["1", "2", "3", "+"],
    ["0", ".", "⌫", "="],
];

/// An arithmetic operator awaiting (or last given) a right-hand side.
#[derive(Clone, Copy, PartialEq)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
}

/// The whole calculator: a classic immediate-execution machine as plain
/// data. The helpers below mutate it; the UI only displays it.
#[derive(Clone, PartialEq, Default)]
struct Calc {
    /// Characters typed since the last operator/`=`; empty shows `acc`.
    entry: String,
    /// The running result — the left operand of `pending`.
    acc: f64,
    /// Operator waiting for its right-hand side.
    pending: Option<Op>,
    /// Last applied (operator, operand), so `=` can repeat it.
    last: Option<(Op, f64)>,
    /// Set by `=`: the next digit starts fresh, an operator chains.
    just_evaluated: bool,
    /// Division by zero happened; shows "Error" until C or a digit.
    error: bool,
}

fn main() -> Result<(), aluminium::AluError> {
    app().run()
}

/// The app `main` runs. Public so the layout tests (`tests/layout.rs`)
/// can build exactly this app headlessly.
pub fn app() -> App {
    App::new().window(
        Window::new("Calculator", ui)
            // Window sizes are the app's choice; no token describes them.
            .size(300.0, 420.0)
            // Tall enough for five rows of large keys at the tallest
            // platform's control height (GNOME's) under the display, with
            // the page's margins kept (`tests/native_fit.rs`).
            .min_size(260.0, 380.0),
    )
}

/// Whether `key` is an operator, drawn prominent.
fn is_operator(key: &str) -> bool {
    matches!(key, "÷" | "×" | "−" | "+" | "=")
}

fn ui() -> View {
    // All state in one signal: every key press is a pure state transition,
    // and the display re-renders from whatever the state says.
    let calc = signal(Calc::default());

    Page::new()
        .child(
            VStack::new()
                .spacing(Space::Related)
                .child(
                    Text::dynamic(move || calc.with(pending))
                        .color(ColorToken::SecondaryLabel)
                        .align_text(TextAlign::End)
                        .a11y_hidden(true)
                        .test_id("pending"),
                )
                .child(
                    Text::dynamic(move || calc.with(display))
                        .text_style(TextRole::LargeTitle)
                        .align_text(TextAlign::End)
                        .a11y_label("Display")
                        .test_id("display"),
                ),
        )
        .child(ThemeScope::control_style(
            ControlStyle::Themed,
            VStack::new()
                .grow()
                .control_size(ControlSize::Large)
                .children(KEYS.iter().map(|row| key_row(calc, row))),
        ))
        .into()
}

/// One keypad row: four keys that share its width and stretch to its
/// height, each dispatching its label.
fn key_row(calc: Signal<Calc>, keys: &[&'static str; 4]) -> View {
    HStack::new()
        .grow()
        .align(Align::Stretch)
        .children(keys.iter().map(|&key| {
            let style = if is_operator(key) {
                ButtonStyle::Prominent
            } else {
                ButtonStyle::Bordered
            };
            Button::new(key)
                .button_style(style)
                .on_click(move || calc.update(|c| press(c, key)))
                .test_id(format!("key-{key}"))
                // No width of its own, so the keys share the row equally
                // whatever their labels' widths.
                .width(0.0)
                .grow()
        }))
        .into()
}

// ---- State machine --------------------------------------------------------

/// Dispatch one key press. Every button routes here with its label.
fn press(c: &mut Calc, key: &str) {
    match key {
        "C" => *c = Calc::default(),
        "±" => negate(c),
        "%" => percent(c),
        "⌫" => backspace(c),
        "=" => equals(c),
        "÷" => operator(c, Op::Div),
        "×" => operator(c, Op::Mul),
        "−" => operator(c, Op::Sub),
        "+" => operator(c, Op::Add),
        "." => dot(c),
        d => digit(c, d),
    }
}

fn digit(c: &mut Calc, d: &str) {
    // A digit after "Error" or right after `=` starts a fresh calculation.
    if c.error || c.just_evaluated {
        *c = Calc::default();
    }
    // `%` can leave a formatted exponential result ("1.000000e-14") in the
    // entry; appending would edit its exponent, so such entries are frozen.
    if c.entry.contains('e') {
        return;
    }
    // "0" (or "-0") is a placeholder: the first real digit replaces it.
    if c.entry == "0" || c.entry == "-0" {
        c.entry.truncate(c.entry.len() - 1);
    }
    if c.entry.len() < MAX_ENTRY {
        c.entry.push_str(d);
    }
}

fn dot(c: &mut Calc) {
    if c.error || c.just_evaluated {
        *c = Calc::default();
    }
    if c.entry.contains('e') {
        return; // exponential `%` results are frozen
    }
    if c.entry.is_empty() {
        c.entry.push('0'); // ".5" is typed as "0.5"
    }
    if !c.entry.contains('.') && c.entry.len() < MAX_ENTRY {
        c.entry.push('.');
    }
}

/// Immediate execution: an operator first folds the typed entry into the
/// accumulator through any pending operator, then waits for the next
/// operand. With nothing typed it just replaces the pending operator.
fn operator(c: &mut Calc, op: Op) {
    if c.error {
        return;
    }
    c.just_evaluated = false; // an operator after `=` chains from the result
    if !c.entry.is_empty() {
        let v = parse(&c.entry);
        let folded = match c.pending {
            Some(p) => apply(p, c.acc, v),
            None => Some(v),
        };
        let Some(r) = folded else {
            fail(c);
            return;
        };
        c.acc = r;
        c.entry.clear();
    }
    c.pending = Some(op);
}

/// `=` applies the pending operator and remembers it, so pressing `=`
/// again repeats the same operation on the result.
fn equals(c: &mut Calc) {
    if c.error {
        return;
    }
    let result = if let Some(p) = c.pending {
        let v = operand(c);
        c.last = Some((p, v));
        apply(p, c.acc, v)
    } else if let Some((p, v)) = c.last {
        apply(p, operand(c), v)
    } else {
        Some(operand(c)) // bare `=` just commits the entry
    };
    let Some(r) = result else {
        fail(c);
        return;
    };
    c.acc = r;
    c.entry.clear();
    c.pending = None;
    c.just_evaluated = true;
}

/// `±` toggles the sign of whatever is showing: the entry string while
/// typing (so "12." keeps its dot), otherwise the accumulator.
fn negate(c: &mut Calc) {
    if c.error {
        return;
    }
    if c.entry.is_empty() {
        c.acc = -c.acc;
    } else if let Some(stripped) = c.entry.strip_prefix('-') {
        c.entry = stripped.to_string();
    } else {
        c.entry.insert(0, '-');
    }
}

/// `%` divides whatever is showing by 100.
fn percent(c: &mut Calc) {
    if c.error {
        return;
    }
    if c.entry.is_empty() {
        c.acc /= 100.0;
    } else {
        c.entry = format_num(parse(&c.entry) / 100.0);
    }
}

/// `⌫` deletes the last typed character. Results (right after `=`) can't
/// be edited, and an empty entry has nothing to delete.
fn backspace(c: &mut Calc) {
    if c.error || c.just_evaluated {
        return;
    }
    c.entry.pop();
    if c.entry == "-" {
        c.entry.clear(); // a bare sign is not a number
    }
}

/// The right-hand value for `=`: the typed entry, or the accumulator when
/// nothing has been typed (so `5 + =` gives 10, like a desk calculator).
fn operand(c: &Calc) -> f64 {
    if c.entry.is_empty() {
        c.acc
    } else {
        parse(&c.entry)
    }
}

fn parse(entry: &str) -> f64 {
    entry.parse().unwrap_or(0.0)
}

/// Apply an operator; `None` signals an unrepresentable result (division
/// by zero, overflow to infinity).
fn apply(op: Op, a: f64, b: f64) -> Option<f64> {
    let r = match op {
        Op::Add => a + b,
        Op::Sub => a - b,
        Op::Mul => a * b,
        Op::Div => {
            if b == 0.0 {
                return None;
            }
            a / b
        }
    };
    r.is_finite().then_some(r)
}

/// Enter the error state: everything resets, the display shows "Error",
/// and the next digit press starts fresh.
fn fail(c: &mut Calc) {
    *c = Calc {
        error: true,
        ..Calc::default()
    };
}

/// The operation waiting for its right-hand side ("12 ×"), shown above
/// the display; empty when there is none.
fn pending(c: &Calc) -> String {
    match c.pending {
        Some(op) if !c.error => {
            let symbol = match op {
                Op::Add => "+",
                Op::Sub => "−",
                Op::Mul => "×",
                Op::Div => "÷",
            };
            format!("{} {symbol}", format_num(c.acc))
        }
        _ => String::new(),
    }
}

/// What the display shows: the entry being typed, or the accumulator.
fn display(c: &Calc) -> String {
    if c.error {
        "Error".to_string()
    } else if c.entry.is_empty() {
        format_num(c.acc)
    } else {
        c.entry.clone()
    }
}

/// Format a result: round to 12 significant digits so binary float noise
/// (0.1 + 0.2) never reaches the display — Rust's `Display` for `f64`
/// already prints no trailing ".0" — and fall back to exponential notation
/// when the plain form would overflow the display.
fn format_num(v: f64) -> String {
    if !v.is_finite() {
        return "Error".to_string();
    }
    let rounded: f64 = format!("{v:.11e}").parse().unwrap_or(v);
    let plain = rounded.to_string();
    if plain.len() > MAX_ENTRY {
        format!("{rounded:.6e}")
    } else {
        plain
    }
}
