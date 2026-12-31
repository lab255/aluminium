//! What is told of a press whose events waited in the queue while a dialog came
//! over the window. Every `Down` that is told gets exactly one end, and what
//! was not told has none. Plain Rust, tested on every system.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use aluminium_core::protocol::{PointerPhase, WidgetId};

/// The presses whose `Down` came too late to be told.
#[derive(Default, Debug)]
pub struct Presses(Vec<WidgetId>);

impl Presses {
    /// What to tell of `phase` on `id`, whose turn it is; `late`: a dialog has
    /// come since it happened. `None`: nothing.
    pub fn told(&mut self, id: WidgetId, phase: PointerPhase, late: bool) -> Option<PointerPhase> {
        let unheard = self.0.contains(&id);
        match phase {
            PointerPhase::Down => {
                self.0.retain(|other| *other != id);
                if late {
                    self.0.push(id);
                }
                (!late).then_some(phase)
            }
            PointerPhase::Up | PointerPhase::Cancel if unheard => {
                self.0.retain(|other| *other != id);
                None
            }
            PointerPhase::Up if late => Some(PointerPhase::Cancel),
            PointerPhase::Up | PointerPhase::Cancel => Some(phase),
            _ => (!late && !unheard).then_some(phase),
        }
    }

    /// Widget `id` is gone, and its press with it.
    pub fn forget(&mut self, id: WidgetId) {
        self.0.retain(|other| *other != id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PointerPhase::{Cancel, Down, Move, Up};

    /// Of `events`, each with whether it is late, those that are told.
    fn told(events: &[(PointerPhase, bool)]) -> Vec<PointerPhase> {
        let mut presses = Presses::default();
        let id = WidgetId(1);
        let told = events
            .iter()
            .filter_map(|(phase, late)| presses.told(id, *phase, *late));
        let told = told.collect();
        assert!(presses.0.is_empty(), "{events:?}");
        told
    }

    #[test]
    fn a_press_that_was_told_has_one_end() {
        let (on, late) = (false, true);
        for (events, want) in [
            (
                &[(Down, on), (Move, on), (Up, on)][..],
                &[Down, Move, Up][..],
            ),
            (&[(Down, on), (Move, late), (Up, late)], &[Down, Cancel]),
            (&[(Down, on), (Move, late), (Cancel, late)], &[Down, Cancel]),
            // The dialog ends the press after it came.
            (&[(Down, on), (Cancel, on)], &[Down, Cancel]),
            (&[(Down, late), (Move, late), (Up, late)], &[]),
            (&[(Down, late), (Cancel, on)], &[]),
            // The dialog is gone again, and the button still down.
            (&[(Down, late), (Move, on), (Up, on)], &[]),
            (
                &[(Down, late), (Up, late), (Down, on), (Up, on)],
                &[Down, Up],
            ),
            (&[(Move, late), (Move, on)], &[Move]),
        ] {
            assert_eq!(told(events), want, "{events:?}");
        }
    }

    #[test]
    fn each_widget_has_its_own() {
        let mut presses = Presses::default();
        let (one, two) = (WidgetId(1), WidgetId(2));
        assert_eq!(presses.told(one, Down, true), None);
        assert_eq!(presses.told(two, Down, false), Some(Down));
        assert_eq!(presses.told(two, Up, false), Some(Up));
        assert_eq!(presses.told(one, Up, false), None);
        assert_eq!(presses.told(one, Down, true), None);
        presses.forget(one);
        assert_eq!(presses.told(one, Up, false), Some(Up));
    }
}
