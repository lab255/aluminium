//! What a surface tells assistive technology of its state: what the control
//! that its role names would (`surface_accessibility_state`). A drawn control
//! is a surface, and this is all that says how it stands.

use aluminium_core::protocol::{
    AccessibilityActions, AccessibilityRange, AccessibilityRole as Role, Prop,
};

/// The state as the core gave it.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct States {
    checked: bool,
    /// Neither on nor off, or, of a progress bar, with no value to tell.
    indeterminate: bool,
    value: Option<f64>,
    range: Option<(f64, f64)>,
    /// In the place of the two while set, and what an assistive client sets.
    adjustable: Option<Box<AccessibilityRange>>,
    items: Vec<String>,
    chosen: usize,
    /// The value of a group in words: a date picker's date.
    text: String,
    /// None as long as nothing was said of it.
    selected: Option<bool>,
    actions: AccessibilityActions,
}

/// What it says in a role.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Said {
    pub toggle: Option<Toggle>,
    pub range: Option<Limits>,
    /// The value in words.
    pub text: Option<String>,
    pub selected: Option<bool>,
    /// What an assistive client may ask of it beside that.
    pub actions: AccessibilityActions,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Toggle {
    Off,
    On,
    Mixed,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Limits {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub small: f64,
    pub large: f64,
    /// An assistive client may set it.
    pub is_writable: bool,
    /// It asks the app for the value, and is not a press on the track.
    pub is_asked: bool,
}

impl States {
    /// Take `prop`, or hand it back.
    pub fn set(&mut self, prop: Prop) -> Option<Prop> {
        match prop {
            Prop::Checked(on) => self.checked = on,
            Prop::Indeterminate(on) => self.indeterminate = on,
            Prop::Value(value) => self.value = Some(value),
            Prop::Range { min, max } => self.range = Some((min, max)),
            Prop::AccessibilityRange(range) => self.adjustable = range,
            Prop::Items(items) => self.items = items,
            Prop::Selected(index) => self.chosen = index,
            Prop::Text(text) => self.text = text,
            Prop::AccessibilitySelected(on) => self.selected = Some(on),
            Prop::AccessibilityActions(actions) => self.actions = actions,
            other => return Some(other),
        }
        None
    }

    pub fn actions(&self) -> AccessibilityActions {
        self.actions
    }

    /// The options of a radio group, and which is chosen.
    pub fn options(&self, role: Role) -> Option<(&[String], usize)> {
        let has = role == Role::RadioGroup && !self.items.is_empty();
        has.then_some((&self.items, self.chosen))
    }

    pub fn said(&self, role: Role) -> Said {
        let toggle = match (self.indeterminate, self.checked) {
            (true, _) => Toggle::Mixed,
            (_, true) => Toggle::On,
            (_, false) => Toggle::Off,
        };
        let is_range = match role {
            Role::Slider | Role::ProgressIndicator | Role::SpinButton => true,
            // A split view's divider.
            Role::Separator => self.adjustable.is_some(),
            _ => false,
        };
        let text = match role {
            // Its words only: a client that finds a number too reads these.
            _ if is_range => (self.adjustable.as_ref()).and_then(|range| range.words()),
            Role::PopUpButton => Some(self.items.get(self.chosen).map_or("", String::as_str)),
            Role::Group | Role::ColorWell => Some(self.text.as_str()).filter(|t| !t.is_empty()),
            _ => None,
        };
        let selected = match role {
            Role::ListItem | Role::RadioButton => Some(self.selected.unwrap_or(false)),
            _ if selects(self.actions) => Some(self.selected.unwrap_or(false)),
            _ => self.selected,
        };
        Said {
            toggle: matches!(role, Role::Checkbox | Role::Switch).then_some(toggle),
            range: self.limits(role).filter(|_| is_range),
            text: text.map(str::to_owned),
            selected,
            actions: self.actions,
        }
    }

    fn limits(&self, role: Role) -> Option<Limits> {
        if let Some(range) = &self.adjustable {
            return Some(Limits {
                value: range.value,
                min: range.min,
                max: range.max,
                small: range.step,
                large: (range.max - range.min) / 10.0,
                is_writable: true,
                is_asked: true,
            });
        }
        let (min, max) = self.range.filter(|_| !self.indeterminate)?;
        Some(Limits {
            value: self.value.unwrap_or(min),
            min,
            max,
            small: (max - min) / 100.0,
            large: (max - min) / 10.0,
            is_writable: role == Role::Slider,
            is_asked: false,
        })
    }
}

/// Whether they are of something that can be selected.
fn selects(actions: AccessibilityActions) -> bool {
    actions.contains(AccessibilityActions::SELECT) || actions.contains(AccessibilityActions::EXTEND)
}

impl Limits {
    /// Whether an assistive client may ask for `value`.
    pub fn has(&self, value: f64) -> bool {
        value.is_finite() && value >= self.min && value <= self.max
    }

    /// Where on a track of `width` a press gives `value`: the middle of the
    /// thumb goes from half its width to that before the end.
    pub fn place(&self, value: f64, width: f32, thumb: f32) -> f32 {
        let part = match self.max > self.min {
            true => ((value - self.min) / (self.max - self.min)).clamp(0.0, 1.0),
            false => 0.0,
        };
        thumb / 2.0 + part as f32 * (width - thumb).max(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn states(props: impl IntoIterator<Item = Prop>) -> States {
        let mut states = States::default();
        for prop in props {
            assert_eq!(states.set(prop), None);
        }
        states
    }

    #[test]
    fn each_role_says_what_its_control_does() {
        let on = states([Prop::Checked(true)]);
        assert_eq!(on.said(Role::Switch).toggle, Some(Toggle::On));
        assert_eq!(on.said(Role::Button), Said::default());
        let mixed = states([Prop::Checked(true), Prop::Indeterminate(true)]);
        assert_eq!(mixed.said(Role::Checkbox).toggle, Some(Toggle::Mixed));

        // A row says that it can be selected; anything else once it was told.
        assert_eq!(on.said(Role::ListItem).selected, Some(false));
        let day = states([Prop::AccessibilitySelected(true)]);
        assert_eq!(day.said(Role::Cell).selected, Some(true));

        // So does whatever offers it.
        let press = states([Prop::AccessibilityActions(AccessibilityActions::PRESS)]);
        assert_eq!(press.said(Role::Group).selected, None);
        for selects in [AccessibilityActions::SELECT, AccessibilityActions::EXTEND] {
            let row = states([Prop::AccessibilityActions(selects)]);
            assert_eq!(row.said(Role::Group).selected, Some(false));
        }

        let items = Prop::Items(vec!["a".into(), "b".into()]);
        let drop = states([items.clone(), Prop::Selected(1)]);
        assert_eq!(drop.said(Role::PopUpButton).text.as_deref(), Some("b"));
        assert_eq!(drop.options(Role::PopUpButton), None);
        assert_eq!(drop.options(Role::RadioGroup).map(|(_, at)| at), Some(1));
        let date = states([Prop::Text("4 May".into())]);
        assert_eq!(date.said(Role::Group).text.as_deref(), Some("4 May"));
    }

    #[test]
    fn a_range_says_its_number_and_its_words() {
        let bar = [Prop::Range { min: 0.0, max: 4.0 }, Prop::Value(1.0)];
        let said = states(bar.clone()).said(Role::ProgressIndicator);
        let range = said.range.unwrap();
        assert_eq!((range.value, range.is_writable), (1.0, false));
        assert_eq!(said.text, None);
        assert!(
            states(bar.clone())
                .said(Role::Slider)
                .range
                .unwrap()
                .is_writable
        );
        let busy = states(bar.into_iter().chain([Prop::Indeterminate(true)]));
        assert_eq!(busy.said(Role::ProgressIndicator).range, None);

        let month = AccessibilityRange::new(3.0, 1.0, 12.0, 1.0).text("March");
        let said = states([Prop::AccessibilityRange(Some(Box::new(month)))]).said(Role::SpinButton);
        let range = said.range.unwrap();
        assert_eq!((range.value, range.small, range.is_asked), (3.0, 1.0, true));
        assert_eq!(said.text.as_deref(), Some("March"));
        assert!(range.has(12.0) && !range.has(13.0) && !range.has(f64::NAN));
        assert_eq!(states([]).said(Role::Separator).range, None);
    }

    #[test]
    fn a_value_has_a_place_on_the_track() {
        let slider = states([Prop::Range { min: 1.0, max: 3.0 }]);
        let range = slider.said(Role::Slider).range.unwrap();
        assert_eq!(range.place(1.0, 200.0, 20.0), 10.0);
        assert_eq!(range.place(2.0, 200.0, 20.0), 100.0);
        assert_eq!(range.place(3.0, 200.0, 20.0), 190.0);
    }
}
