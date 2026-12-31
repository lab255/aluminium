//! The user's values that a backend has queued and not told the core yet, and
//! what the core wrote to the same controls meanwhile.

use super::{Event, Mutation, Prop, WidgetId};
use std::mem::{discriminant, take};

impl Event {
    /// The control that the user gave a value with this event, and that value
    /// as the prop that the control shows it by. `None` for any other event, a
    /// text among them.
    pub fn user_value(&self) -> Option<(WidgetId, Prop)> {
        Some(match *self {
            Event::Toggled { id, value } => (id, Prop::Checked(value)),
            Event::ValueChanged { id, value } => (id, Prop::Value(value)),
            Event::SelectionChanged { id, index } => (id, Prop::Selected(index)),
            Event::DateChanged { id, value } => (id, Prop::DateValue(value)),
            Event::ColorChanged { id, color, .. } => (id, Prop::WellColor(color)),
            _ => return None,
        })
    }
}

/// For a backend that queues events: a value the user gave a control wins over
/// a write of the core's that was made before the core heard of it
/// (docs/BACKEND_CONTRACT.md, "A queued value of the user's").
///
/// Call [`queued`](Self::queued) with each event that is queued,
/// [`holds_back`](Self::holds_back) with each mutation before it is applied,
/// and [`taken`](Self::taken) with each event whose turn has come. With no
/// value queued each is a look at an empty list.
#[derive(Debug, Default)]
pub struct UntoldValues {
    controls: Vec<Untold>,
}

#[derive(Debug)]
struct Untold {
    id: WidgetId,
    /// The last value queued: which prop it is.
    prop: Prop,
    /// How many are queued, and before them how many of a widget that had
    /// this id and is gone.
    values: usize,
    of_gone: usize,
    /// What the core takes the control to show, where a write was held back.
    owed: Option<Prop>,
    /// What bounds the value changed, so the control may show another one.
    bounds: bool,
}

impl UntoldValues {
    /// `event` goes into the queue.
    pub fn queued(&mut self, event: &Event) {
        let Some((id, prop)) = event.user_value() else {
            return;
        };
        if let Some(control) = self.control(id) {
            control.prop = prop;
            control.values += 1;
            return;
        }
        self.controls.push(Untold {
            id,
            prop,
            values: 1,
            of_gone: 0,
            owed: None,
            bounds: false,
        });
    }

    /// Whether `mutation`, whose turn it is, must not be applied: a write of a
    /// value to a control for which one of the user's is queued.
    pub fn holds_back(&mut self, mutation: &Mutation) -> bool {
        if self.controls.is_empty() {
            return false;
        }
        match mutation {
            Mutation::SetProp { id, prop } => {
                let Some(control) = self.control(*id).filter(|c| c.values > 0) else {
                    return false;
                };
                if discriminant(&control.prop) == discriminant(prop) {
                    control.owed = Some(prop.clone());
                    return true;
                }
                control.bounds |= matches!(
                    prop,
                    Prop::Range { .. } | Prop::Items(_) | Prop::Step(_) | Prop::DateLimits { .. }
                );
            }
            Mutation::Destroy { id } => {
                if let Some(control) = self.control(*id) {
                    control.of_gone += take(&mut control.values);
                    control.owed = None;
                    control.bounds = false;
                }
            }
            _ => {}
        }
        false
    }

    /// The turn of `event` has come, and the core hears it now if `told`.
    /// Returns what has to be applied first, silently: the user's last value
    /// once more where its bounds changed, or the write held back for one that
    /// is not told.
    pub fn taken(&mut self, event: &Event, told: bool) -> Option<Mutation> {
        if self.controls.is_empty() {
            return None;
        }
        let (id, value) = event.user_value()?;
        let at = self.controls.iter().position(|c| c.id == id)?;
        let control = &mut self.controls[at];
        if control.of_gone > 0 {
            control.of_gone -= 1;
            if control.of_gone + control.values == 0 {
                self.controls.swap_remove(at);
            }
            return None;
        }
        control.values -= 1;
        if told && control.owed.is_some() {
            // From here on that is what the core takes it to show.
            control.owed = Some(value.clone());
        }
        if control.values > 0 {
            return None;
        }
        let control = self.controls.swap_remove(at);
        let shown = match told {
            true => control.bounds.then_some(value),
            false => control.owed,
        };
        shown.map(|prop| Mutation::SetProp { id, prop })
    }

    /// What the core takes control `id` to show, if the control shows
    /// something else as the write was held back.
    pub fn owed(&self, id: WidgetId) -> Option<&Prop> {
        let control = self.controls.iter().find(|c| c.id == id)?;
        control.owed.as_ref()
    }

    /// The core hears `event`, which was never queued as a value: a step that
    /// is one only now, made from what the core has ([`owed`](Self::owed)).
    pub fn stepped(&mut self, event: &Event) {
        let Some((id, value)) = event.user_value() else {
            return;
        };
        if let Some(owed) = self.control(id).and_then(|c| c.owed.as_mut()) {
            *owed = value;
        }
    }

    fn control(&mut self, id: WidgetId) -> Option<&mut Untold> {
        self.controls.iter_mut().find(|c| c.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: WidgetId = WidgetId(7);

    fn value(value: f64) -> Event {
        Event::ValueChanged { id: ID, value }
    }
    fn write(value: f64) -> Mutation {
        Mutation::SetProp {
            id: ID,
            prop: Prop::Value(value),
        }
    }
    fn range(max: f64) -> Mutation {
        let prop = Prop::Range { min: 0.0, max };
        Mutation::SetProp { id: ID, prop }
    }
    fn queue(values: &[f64]) -> UntoldValues {
        let mut untold = UntoldValues::default();
        values.iter().for_each(|v| untold.queued(&value(*v)));
        untold
    }

    #[test]
    fn with_nothing_queued_every_write_goes_through() {
        let mut untold = queue(&[]);
        assert!(!untold.holds_back(&write(50.0)));
        assert_eq!(untold.taken(&value(1.0), true), None);
        let mut untold = queue(&[1.0]);
        assert_eq!(untold.taken(&value(1.0), true), None);
        assert!(!untold.holds_back(&write(50.0)));
        assert!(untold.controls.is_empty());
    }

    #[test]
    fn a_write_is_held_back_until_the_last_value_is_told() {
        let mut untold = queue(&[12.0, 13.0]);
        assert!(untold.holds_back(&write(50.0)));
        assert_eq!(untold.taken(&value(12.0), true), None);
        assert!(untold.holds_back(&write(60.0)));
        assert_eq!(untold.taken(&value(13.0), true), None);
        assert!(!untold.holds_back(&write(70.0)));
    }

    #[test]
    fn only_a_write_of_that_value_to_that_control() {
        let mut untold = queue(&[12.0]);
        let other = Mutation::SetProp {
            id: WidgetId(8),
            prop: Prop::Value(50.0),
        };
        let enabled = Mutation::SetProp {
            id: ID,
            prop: Prop::Enabled(false),
        };
        assert!(!untold.holds_back(&other));
        assert!(!untold.holds_back(&enabled));
        assert!(!untold.holds_back(&range(10.0)));
    }

    #[test]
    fn what_was_held_back_comes_where_the_value_is_not_told() {
        let mut untold = queue(&[12.0]);
        assert!(untold.holds_back(&write(50.0)));
        assert!(untold.holds_back(&write(60.0)));
        assert_eq!(untold.taken(&value(12.0), false), Some(write(60.0)));

        // The first of two is dropped: the last still wins.
        let mut untold = queue(&[12.0, 13.0]);
        assert!(untold.holds_back(&write(50.0)));
        assert_eq!(untold.taken(&value(12.0), false), None);
        assert_eq!(untold.taken(&value(13.0), true), None);

        // The first is told: the core takes the control to show that.
        let mut untold = queue(&[12.0, 13.0]);
        assert!(untold.holds_back(&write(50.0)));
        assert_eq!(untold.taken(&value(12.0), true), None);
        assert_eq!(untold.taken(&value(13.0), false), Some(write(12.0)));

        // Nothing was held back: nothing is owed.
        let mut untold = queue(&[12.0]);
        assert_eq!(untold.taken(&value(12.0), false), None);
    }

    #[test]
    fn a_step_goes_on_from_what_was_held_back() {
        let mut untold = queue(&[40.0, 7.0]);
        assert_eq!(untold.owed(ID), None);
        assert_eq!(untold.taken(&value(40.0), true), None);
        untold.stepped(&value(41.0));
        assert_eq!(untold.owed(ID), None);
        assert!(untold.holds_back(&write(20.0)));
        assert_eq!(untold.owed(ID), Some(&Prop::Value(20.0)));
        untold.stepped(&value(21.0));
        assert_eq!(untold.owed(ID), Some(&Prop::Value(21.0)));
        assert_eq!(untold.taken(&value(7.0), false), Some(write(21.0)));
        assert_eq!(untold.owed(ID), None);
    }

    #[test]
    fn the_value_is_shown_again_where_its_bounds_changed() {
        let mut untold = queue(&[12.0, 13.0]);
        assert!(!untold.holds_back(&range(10.0)));
        assert!(untold.holds_back(&write(5.0)));
        assert_eq!(untold.taken(&value(12.0), true), None);
        assert_eq!(untold.taken(&value(13.0), true), Some(write(13.0)));
    }

    #[test]
    fn a_widget_that_goes_leaves_nothing_to_the_next_of_its_id() {
        let gone = Mutation::Destroy { id: ID };
        let mut untold = queue(&[12.0, 13.0]);
        assert!(!untold.holds_back(&range(10.0)));
        assert!(untold.holds_back(&write(50.0)));
        assert!(!untold.holds_back(&gone));
        assert!(!untold.holds_back(&write(60.0)));
        assert_eq!(untold.taken(&value(12.0), false), None);
        // The new one has a value of its own behind the old one's.
        untold.queued(&value(1.0));
        assert!(untold.holds_back(&write(70.0)));
        assert_eq!(untold.taken(&value(13.0), false), None);
        assert_eq!(untold.taken(&value(1.0), false), Some(write(70.0)));
        assert!(untold.controls.is_empty());

        // The new one is owed nothing, and its bounds are as they were.
        for told in [false, true] {
            let mut untold = queue(&[12.0]);
            assert!(!untold.holds_back(&range(10.0)));
            assert!(untold.holds_back(&write(50.0)));
            assert!(!untold.holds_back(&gone));
            untold.queued(&value(1.0));
            assert_eq!(untold.taken(&value(12.0), false), None);
            assert_eq!(untold.taken(&value(1.0), told), None);
        }

        let mut untold = queue(&[12.0]);
        assert!(!untold.holds_back(&gone));
        assert_eq!(untold.taken(&value(12.0), true), None);
        assert!(untold.controls.is_empty());
    }
}
