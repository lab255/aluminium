//! A cell grid's accessible text (§6.8): every line the core keeps,
//! history and screen, as on AppKit and GTK (the lines `UiCore::cell_text`
//! publishes), with the offsets and ranges of `text_ranges.rs`.

use std::sync::Arc;

use aluminium_core::cells::CellText;
use aluminium_core::protocol::TextPoint;

pub(super) use crate::text_ranges::Unit;
use crate::text_ranges::{RangeText, TextLines};

/// The published text with its offsets.
pub(in super::super) type A11yText = RangeText<Arc<CellText>>;

impl TextLines for Arc<CellText> {
    fn each(&self, line: &mut dyn FnMut(u64, &str, bool)) {
        for (n, l) in self.lines() {
            line(n, &l.text, l.wrapped);
        }
    }

    fn line(&self, n: u64) -> Option<&str> {
        CellText::line(self, n)
    }

    fn first_line(&self) -> u64 {
        CellText::first_line(self)
    }

    fn caret(&self) -> Option<TextPoint> {
        self.caret
    }

    fn selection(&self) -> Option<(TextPoint, TextPoint)> {
        self.selection
    }
}
