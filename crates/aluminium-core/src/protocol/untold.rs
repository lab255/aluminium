//! The user's values and texts that a backend has queued and not told the core
//! yet, and what the core wrote to the same controls meanwhile.

use super::{Event, Mutation, Prop, TextEdit, WidgetId};
use std::mem::{discriminant, take, Discriminant};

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

    /// Whether the user gave a control a value or a text with this event: one
    /// that [`UntoldValues`] keeps account of.
    pub fn is_users(&self) -> bool {
        self.given().is_some()
    }

    fn is_provisional(&self) -> bool {
        matches!(self, Event::TextEdited(edit) if edit.composing)
    }

    /// What the control shows with this event.
    fn shown(&self) -> Option<Prop> {
        match self {
            Event::TextEdited(TextEdit { text, .. }) | Event::TextChanged { text, .. } => {
                Some(Prop::Text(text.clone()))
            }
            event => event.user_value().map(|(_, prop)| prop),
        }
    }

    /// The control whose value or text the user changed with this event, and
    /// which prop shows it.
    fn given(&self) -> Option<(WidgetId, Discriminant<Prop>)> {
        match self {
            Event::TextEdited(TextEdit { id, .. }) | Event::TextChanged { id, .. } => {
                Some((*id, discriminant(&Prop::Text(String::new()))))
            }
            event => {
                let (id, prop) = event.user_value()?;
                Some((id, discriminant(&prop)))
            }
        }
    }
}

/// For a backend that queues events: a value or a text the user gave a control
/// wins over a write of the core's that was made before the core heard of it
/// (docs/BACKEND_CONTRACT.md, "A queued value of the user's" and "A queued
/// edit").
///
/// Call [`queued`](Self::queued) with each event that is queued,
/// [`holds_back`](Self::holds_back) with each mutation before it is applied,
/// and with each event whose turn has come [`told`](Self::told), or
/// [`dropped`](Self::dropped) if the core is not to hear it. With nothing
/// queued each is a look at an empty list.
#[derive(Debug, Default)]
pub struct UntoldValues {
    controls: Vec<Untold>,
}

#[derive(Debug)]
struct Untold {
    id: WidgetId,
    /// Which prop shows it.
    shown_by: Discriminant<Prop>,
    /// How many are queued, and before them how many of a widget that had
    /// this id and is gone.
    values: usize,
    of_gone: usize,
    /// What the core takes the control to show, where a write was held back.
    owed: Option<Prop>,
    /// That is a `Text` of which no edit has said yet that it was discarded.
    unsaid: bool,
    /// The last edit queued is a provisional one. The account goes on when all
    /// is told: the field holds the writes that come now, and the end of the
    /// composition may be dropped with them.
    composing: bool,
    /// What bounds the value changed, so the control may show another one.
    bounds: bool,
}

impl UntoldValues {
    /// `event` goes into the queue.
    pub fn queued(&mut self, event: &Event) {
        let Some((id, shown_by)) = event.given() else {
            return;
        };
        let composing = event.is_provisional();
        if let Some(control) = self.control(id) {
            control.values += 1;
            control.composing = composing;
            return;
        }
        self.controls.push(Untold {
            id,
            shown_by,
            values: 1,
            of_gone: 0,
            owed: None,
            unsaid: false,
            composing,
            bounds: false,
        });
    }

    /// Whether `mutation`, whose turn it is, must not be applied: a write of a
    /// value or text to a control for which one of the user's is queued.
    pub fn holds_back(&mut self, mutation: &Mutation) -> bool {
        if self.controls.is_empty() {
            return false;
        }
        match mutation {
            Mutation::SetProp { id, prop } => {
                let Some(control) = self.control(*id) else {
                    return false;
                };
                if control.values == 0 && !control.composing {
                    return false;
                }
                if control.shown_by == discriminant(prop) {
                    control.owed = Some(prop.clone());
                    control.unsaid = matches!(prop, Prop::Text(_));
                    return control.values > 0;
                }
                control.bounds |= matches!(
                    prop,
                    Prop::Range { .. } | Prop::Items(_) | Prop::Step(_) | Prop::DateLimits { .. }
                );
            }
            Mutation::Destroy { id } => {
                if let Some(at) = self.controls.iter().position(|c| c.id == *id) {
                    let control = &mut self.controls[at];
                    control.of_gone += take(&mut control.values);
                    control.owed = None;
                    control.unsaid = false;
                    control.composing = false;
                    control.bounds = false;
                    if control.of_gone == 0 {
                        self.end(at);
                    }
                }
            }
            _ => {}
        }
        false
    }

    /// The turn of `event` has come, and the core hears it now. Returns what
    /// has to be applied first, silently: the user's last value once more
    /// where its bounds changed.
    ///
    /// A final edit of a text says from here on that a write was discarded, if
    /// one was held back: the core decides what the field shows. A provisional
    /// one says nothing. If it is the last, the write is returned: the input
    /// method is still composing, and who applies props holds it until the end.
    pub fn told(&mut self, event: &mut Event) -> Option<Mutation> {
        if self.controls.is_empty() {
            return None;
        }
        let (id, _) = event.given()?;
        let (at, last) = self.turn(id)?;
        let control = &mut self.controls[at];
        if event.is_provisional() {
            let owed = control.owed.clone().filter(|_| last && control.unsaid);
            return owed.map(|prop| set(id, prop));
        }
        if take(&mut control.unsaid) {
            say_discarded(event);
        }
        if control.owed.is_some() {
            // From here on that is what the core takes it to show.
            control.owed = event.shown();
        }
        if !last {
            return None;
        }
        let bounds = self.end(at).bounds;
        let shown = if bounds { event.shown() } else { None };
        shown.map(|prop| set(id, prop))
    }

    /// The turn of an event of `id`'s has come, and the core does not hear it.
    /// Returns what has to be applied, silently: the write that was held back
    /// for it, or what the user gave that the core heard since. In the middle of
    /// a composition the field holds that, and has it once more if the end is
    /// dropped too. An end whose composition the core has heard of is told.
    pub fn dropped(&mut self, event: &Event) -> Option<Mutation> {
        if self.controls.is_empty() {
            return None;
        }
        let (id, _) = event.given()?;
        let (at, last) = self.turn(id)?;
        let owed = match last {
            true if self.controls[at].composing => self.controls[at].owed.clone(),
            true => self.end(at).owed,
            false => None,
        };
        owed.map(|prop| set(id, prop))
    }

    /// Takes one event of `id`'s out of the count: where its control is, and
    /// whether that was the last. `None` if it was of a widget that is gone.
    fn turn(&mut self, id: WidgetId) -> Option<(usize, bool)> {
        let at = self.controls.iter().position(|c| c.id == id)?;
        let control = &mut self.controls[at];
        if control.of_gone > 0 {
            control.of_gone -= 1;
            if control.of_gone + control.values == 0 {
                self.end(at);
            }
            return None;
        }
        control.values -= 1;
        Some((at, control.values == 0))
    }

    fn end(&mut self, at: usize) -> Untold {
        self.controls.swap_remove(at)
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

fn set(id: WidgetId, prop: Prop) -> Mutation {
    Mutation::SetProp { id, prop }
}

/// The edit in `event` says that a `Text` was discarded.
fn say_discarded(event: &mut Event) {
    match event {
        Event::TextEdited(edit) => edit.discarded_text = true,
        Event::TextChanged { id, text } => {
            let edit = TextEdit::new(*id, take(text)).discarded_text(true);
            *event = Event::TextEdited(edit);
        }
        _ => {}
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

    fn told(untold: &mut UntoldValues, v: f64) -> Option<Mutation> {
        untold.told(&mut value(v))
    }

    #[test]
    fn with_nothing_queued_every_write_goes_through() {
        let mut untold = queue(&[]);
        assert!(!untold.holds_back(&write(50.0)));
        assert_eq!(told(&mut untold, 1.0), None);
        let mut untold = queue(&[1.0]);
        assert_eq!(told(&mut untold, 1.0), None);
        assert!(!untold.holds_back(&write(50.0)));
        assert!(untold.controls.is_empty());
    }

    #[test]
    fn a_write_is_held_back_until_the_last_value_is_told() {
        let mut untold = queue(&[12.0, 13.0]);
        assert!(untold.holds_back(&write(50.0)));
        assert_eq!(told(&mut untold, 12.0), None);
        assert!(untold.holds_back(&write(60.0)));
        assert_eq!(told(&mut untold, 13.0), None);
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
        assert_eq!(untold.dropped(&value(12.0)), Some(write(60.0)));

        // The first of two is dropped: the last still wins.
        let mut untold = queue(&[12.0, 13.0]);
        assert!(untold.holds_back(&write(50.0)));
        assert_eq!(untold.dropped(&value(12.0)), None);
        assert_eq!(told(&mut untold, 13.0), None);

        // The first is told: the core takes the control to show that.
        let mut untold = queue(&[12.0, 13.0]);
        assert!(untold.holds_back(&write(50.0)));
        assert_eq!(told(&mut untold, 12.0), None);
        assert_eq!(untold.dropped(&value(13.0)), Some(write(12.0)));

        // Nothing was held back: nothing is owed.
        let mut untold = queue(&[12.0]);
        assert_eq!(untold.dropped(&value(12.0)), None);
    }

    #[test]
    fn a_step_goes_on_from_what_was_held_back() {
        let mut untold = queue(&[40.0, 7.0]);
        assert_eq!(untold.owed(ID), None);
        assert_eq!(untold.told(&mut value(40.0)), None);
        untold.stepped(&value(41.0));
        assert_eq!(untold.owed(ID), None);
        assert!(untold.holds_back(&write(20.0)));
        assert_eq!(untold.owed(ID), Some(&Prop::Value(20.0)));
        untold.stepped(&value(21.0));
        assert_eq!(untold.owed(ID), Some(&Prop::Value(21.0)));
        assert_eq!(untold.dropped(&value(7.0)), Some(write(21.0)));
        assert_eq!(untold.owed(ID), None);
    }

    #[test]
    fn the_value_is_shown_again_where_its_bounds_changed() {
        let mut untold = queue(&[12.0, 13.0]);
        assert!(!untold.holds_back(&range(10.0)));
        assert!(untold.holds_back(&write(5.0)));
        assert_eq!(told(&mut untold, 12.0), None);
        assert_eq!(told(&mut untold, 13.0), Some(write(13.0)));
    }

    #[test]
    fn a_widget_that_goes_leaves_nothing_to_the_next_of_its_id() {
        let gone = Mutation::Destroy { id: ID };
        let mut untold = queue(&[12.0, 13.0]);
        assert!(!untold.holds_back(&range(10.0)));
        assert!(untold.holds_back(&write(50.0)));
        assert!(!untold.holds_back(&gone));
        assert!(!untold.holds_back(&write(60.0)));
        assert_eq!(untold.dropped(&value(12.0)), None);
        // The new one has a value of its own behind the old one's.
        untold.queued(&value(1.0));
        assert!(untold.holds_back(&write(70.0)));
        assert_eq!(untold.dropped(&value(13.0)), None);
        assert_eq!(untold.dropped(&value(1.0)), Some(write(70.0)));
        assert!(untold.controls.is_empty());

        // The new one is owed nothing, and its bounds are as they were.
        for was_told in [false, true] {
            let mut untold = queue(&[12.0]);
            assert!(!untold.holds_back(&range(10.0)));
            assert!(untold.holds_back(&write(50.0)));
            assert!(!untold.holds_back(&gone));
            untold.queued(&value(1.0));
            assert_eq!(untold.dropped(&value(12.0)), None);
            let shows = match was_told {
                true => told(&mut untold, 1.0),
                false => untold.dropped(&value(1.0)),
            };
            assert_eq!(shows, None);
        }

        let mut untold = queue(&[12.0]);
        assert!(!untold.holds_back(&gone));
        assert_eq!(told(&mut untold, 12.0), None);
        assert!(untold.controls.is_empty());
    }

    fn edit(text: &str) -> TextEdit {
        TextEdit::new(ID, text)
    }
    fn text(text: &str) -> Mutation {
        set(ID, Prop::Text(text.into()))
    }
    /// The edit as the core hears it, and what is applied first.
    fn hears(untold: &mut UntoldValues, edit: TextEdit) -> (TextEdit, Option<Mutation>) {
        let mut event = Event::TextEdited(edit);
        let shows = untold.told(&mut event);
        match event {
            Event::TextEdited(edit) => (edit, shows),
            other => panic!("{other:?}"),
        }
    }
    fn typed(edits: &[TextEdit]) -> UntoldValues {
        let mut untold = UntoldValues::default();
        let edits = edits.iter().cloned();
        edits.for_each(|edit| untold.queued(&Event::TextEdited(edit)));
        untold
    }

    #[test]
    fn the_next_edit_says_that_a_write_was_discarded() {
        let mut untold = typed(&[edit("a"), edit("ab"), edit("abc")]);
        assert_eq!(hears(&mut untold, edit("a")), (edit("a"), None));
        assert!(untold.holds_back(&text("own")));
        let said = edit("ab").discarded_text(true);
        assert_eq!(hears(&mut untold, edit("ab")), (said, None));
        // Once for each write.
        assert_eq!(hears(&mut untold, edit("abc")), (edit("abc"), None));
        assert!(!untold.holds_back(&text("ABC")));

        // The older form of the event.
        let mut untold = UntoldValues::default();
        let changed = |text: &str| {
            let text = text.into();
            Event::TextChanged { id: ID, text }
        };
        untold.queued(&changed("a"));
        assert!(untold.holds_back(&text("own")));
        let mut event = changed("a");
        assert_eq!(untold.told(&mut event), None);
        assert_eq!(event, Event::TextEdited(edit("a").discarded_text(true)));
    }

    #[test]
    fn a_provisional_edit_leaves_it_to_the_final_one() {
        let (first, last) = (edit("か").composing(true), edit("").cancelled(true));
        let mut untold = typed(&[first.clone(), last.clone()]);
        assert!(untold.holds_back(&text("own")));
        assert_eq!(hears(&mut untold, first.clone()), (first.clone(), None));
        let said = last.clone().discarded_text(true);
        assert_eq!(hears(&mut untold, last), (said, None));
        // The final one is not queued yet: who applies the props has it.
        let mut untold = typed(std::slice::from_ref(&first));
        assert!(untold.holds_back(&text("own")));
        assert_eq!(
            hears(&mut untold, first.clone()),
            (first, Some(text("own")))
        );
        // It goes with the field, and with the end.
        assert!(!untold.holds_back(&Mutation::Destroy { id: ID }));
        assert!(untold.controls.is_empty());
    }

    #[test]
    fn a_text_that_is_not_told_gives_way_to_what_the_core_has() {
        let mut untold = typed(&[edit("a"), edit("ab")]);
        assert!(untold.holds_back(&text("own")));
        assert_eq!(untold.dropped(&Event::TextEdited(edit("a"))), None);
        let shows = untold.dropped(&Event::TextEdited(edit("ab")));
        assert_eq!(shows, Some(text("own")));
        let mut untold = typed(&[edit("a"), edit("ab")]);
        assert!(untold.holds_back(&text("own")));
        hears(&mut untold, edit("a"));
        let shows = untold.dropped(&Event::TextEdited(edit("ab")));
        assert_eq!(shows, Some(text("a")));
    }

    /// A dialog comes over the field during a composition that the core has not
    /// heard of: it hears neither the drafts nor the end.
    #[test]
    fn a_write_that_the_field_held_comes_when_the_end_is_not_told() {
        for before in [false, true] {
            let draft = edit("k").composing(true);
            let mut untold = typed(std::slice::from_ref(&draft));
            if before {
                assert!(untold.holds_back(&text("own")));
            }
            let shows = untold.dropped(&Event::TextEdited(draft));
            assert_eq!(shows, before.then(|| text("own")));
            if !before {
                // The field holds it, not the queue.
                assert!(!untold.holds_back(&text("own")));
            }
            let end = Event::TextEdited(edit("K").discarded_text(true));
            untold.queued(&end);
            assert_eq!(untold.dropped(&end), Some(text("own")));
            assert!(untold.controls.is_empty());
        }
    }
}
