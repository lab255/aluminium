//! What a download says of itself on stderr.

use std::io::{IsTerminal as _, Write as _};

/// As people read it: millions of bytes.
pub(crate) fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

/// One download. In a terminal it has one line that changes; in a log, a line
/// for each quarter.
pub(crate) struct Meter {
    name: String,
    of: u64,
    terminal: bool,
    quarters: u64,
}

impl Meter {
    pub fn new(name: String, of: u64) -> Self {
        Self {
            name,
            of,
            terminal: std::io::stderr().is_terminal(),
            quarters: 0,
        }
    }

    /// So much is there.
    pub fn at(&mut self, done: u64) {
        if let Some(text) = self.text(done) {
            let mut to = std::io::stderr();
            let _ = to.write_all(text.as_bytes()).and_then(|()| to.flush());
        }
    }

    /// It is over. Another attempt starts at nothing again.
    pub fn end(&mut self, whole: bool) {
        if whole {
            self.at(self.of);
        }
        if self.terminal {
            eprintln!();
        }
        self.quarters = 0;
    }

    fn text(&mut self, done: u64) -> Option<String> {
        let line = format!(
            "  {}: {} of {}",
            self.name,
            megabytes(done),
            megabytes(self.of)
        );
        if self.terminal {
            // Never shorter than before, but for a new attempt.
            return Some(format!("\r{line}   "));
        }
        let quarters = (done * 4).checked_div(self.of).unwrap_or(0);
        let more = quarters > self.quarters;
        self.quarters = quarters.max(self.quarters);
        more.then(|| line + "\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meter(terminal: bool) -> Meter {
        Meter {
            terminal,
            ..Meter::new("X 1".into(), 8_000_000)
        }
    }

    #[test]
    fn a_log_gets_a_line_for_each_quarter() {
        let mut log = meter(false);
        let sizes = [0, 1_999_999, 2_000_000, 2_100_000, 6_500_000, 8_000_000];
        let said: Vec<_> = sizes.into_iter().filter_map(|n| log.text(n)).collect();
        let line = |at| format!("  X 1: {at} MB of 8.0 MB\n");
        assert_eq!(said, [line("2.0"), line("6.5"), line("8.0")]);
    }

    #[test]
    fn a_terminal_has_one_line() {
        let mut terminal = meter(true);
        for n in [0, 1, 1] {
            let said = terminal.text(n).unwrap();
            assert!(said.starts_with('\r') && !said.contains('\n'));
        }
    }
}
