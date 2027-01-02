//! The kinds, one file each and each with the same four functions:
//!
//! - `make`: the control, and what it tells of itself;
//! - `set`: one prop. It gives back a prop the kind does not know, for the
//!   caller to refuse by name;
//! - `report`: what a change of the control means for the core, if anything;
//! - `read`: what the control shows now, asked of the control itself.
//!
//! A kind knows neither the session nor the parent. What every widget has
//! (`Enabled`, `Hidden`, names, the place) is not here either. XAML raises
//! events from inside a setter, so no function holds a borrow while it calls
//! XAML: what a kind remembers is in `Cell`s.

pub mod file_uri;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) mod keys;
mod lines;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod log_lines;
mod middle;
mod outline;

#[cfg(target_os = "windows")]
pub mod button;
#[cfg(target_os = "windows")]
pub mod calendar;
#[cfg(target_os = "windows")]
pub mod cell_grid;
#[cfg(target_os = "windows")]
pub mod checkbox;
#[cfg(target_os = "windows")]
pub mod divider;
#[cfg(target_os = "windows")]
mod drawn_text;
#[cfg(target_os = "windows")]
pub mod image;
#[cfg(target_os = "windows")]
pub mod label;
#[cfg(target_os = "windows")]
pub mod log_view;
#[cfg(target_os = "windows")]
pub mod number_input;
#[cfg(target_os = "windows")]
pub mod pointer;
pub(crate) mod presses;
#[cfg(target_os = "windows")]
pub mod progress_bar;
#[cfg(target_os = "windows")]
pub mod radio_group;
#[cfg(target_os = "windows")]
pub mod ring;
#[cfg(target_os = "windows")]
mod roller;
#[cfg(target_os = "windows")]
pub mod scroll;
#[cfg(target_os = "windows")]
#[cfg(target_os = "windows")]
pub mod secure_input;
#[cfg(target_os = "windows")]
pub mod select;
#[cfg(target_os = "windows")]
pub mod shape;
#[cfg(target_os = "windows")]
pub mod slider;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) mod states;
#[cfg(target_os = "windows")]
pub mod surface;
#[cfg(target_os = "windows")]
pub mod switch;
pub mod table;
#[cfg(target_os = "windows")]
pub mod text_input;
#[cfg(target_os = "windows")]
pub mod web_view;

use aluminium_core::protocol::{next_step, snap_to_step};

#[cfg(target_os = "windows")]
pub use windows_only::*;

#[cfg(target_os = "windows")]
mod windows_only {
    use std::cell::Cell;
    use std::ops::Deref;
    use std::rc::Rc;

    use aluminium_core::protocol::{
        AccessibilityAction, ButtonStyle, Event, Key, Modifiers, Prop, ScrollBars, TextEdit,
        TextTabPress, Truncation, WidgetId, WidgetKind,
    };
    use aluminium_windows::line::{Edit, FocusedKey};
    use windows::Win32::Foundation::HWND;
    use windows_core::EventRevoker;

    use super::pointer::Pointer;
    use super::ring::Ring;
    use super::{
        button, calendar, cell_grid, checkbox, divider, image, label, log_view, number_input,
        progress_bar, radio_group, scroll, secure_input, select, shape, slider, surface, switch,
        table, text_input, web_view,
    };
    use crate::bindings::{PointerRoutedEventArgs, UIElement, UIElementCollection};
    use crate::xaml::panel::Part;
    use crate::xaml::usable::{Class, Says, Usable};
    use crate::xaml::Result;

    /// A part of a widget, from its left edge: where it begins, and how wide it is.
    pub type Across = (f32, f32);

    /// Where a kind's reports go. It must only take them down: a kind calls
    /// it from inside XAML's events.
    ///
    /// It also makes the kind's controls: ones that assistive technology can
    /// do nothing with while the host says that the user cannot either.
    #[derive(Clone)]
    pub struct Tell {
        event: Rc<dyn Fn(Event)>,
        unblocked: Usable,
        there: Usable,
        inside: Inside,
        keyboard: Usable,
        in_front: InFront,
        on_screen: OnScreen,
        press_held: Usable,
        pointer_free: Usable,
        let_go: LetGo,
        covered: InFront,
        came: InFront,
        to_show: Rc<dyn Fn(Across)>,
        drawn: Rc<dyn Drawn>,
        selected: Rc<Cell<Option<bool>>>,
    }

    /// What a drawn control has around it: surfaces that are widgets too.
    pub(crate) trait Drawn {
        /// The surfaces that show in it, and how wide each is.
        fn parts(&self) -> Vec<(UIElement, f32)>;
        /// The option it draws of the group it is in.
        fn option(&self) -> Option<Part>;
        /// The list around it that can have the focus.
        fn list(&self) -> Option<UIElement>;
    }

    struct Alone;

    impl Drawn for Alone {
        fn parts(&self) -> Vec<(UIElement, f32)> {
            Vec::new()
        }

        fn option(&self) -> Option<Part> {
            None
        }

        fn list(&self) -> Option<UIElement> {
            None
        }
    }

    /// The options of a group: their names, the chosen one, and whether the
    /// user can choose.
    pub struct Choice {
        pub names: Vec<String>,
        pub chosen: usize,
        pub is_enabled: bool,
    }

    /// Whether a window is the one of the widget, or in it.
    type Inside = Rc<dyn Fn(HWND) -> bool>;

    /// Whether the widget is what a press of this pointer would go to.
    type InFront = Rc<dyn Fn(&PointerRoutedEventArgs) -> bool>;

    /// Where on the screen this pointer is, in pixels.
    type OnScreen = Rc<dyn Fn(&PointerRoutedEventArgs) -> Option<(i32, i32)>>;

    /// What held this pointer has let go of it.
    type LetGo = Rc<dyn Fn(&PointerRoutedEventArgs)>;

    impl Tell {
        pub fn new(event: impl Fn(Event) + 'static) -> Self {
            Self::with(event, || true)
        }

        /// `unblocked`: whether nothing blocks the widget, a dialog say. Asked
        /// from inside XAML.
        pub fn with(
            event: impl Fn(Event) + 'static,
            unblocked: impl Fn() -> bool + 'static,
        ) -> Self {
            Self {
                event: Rc::new(event),
                unblocked: Rc::new(unblocked),
                there: Rc::new(|| true),
                inside: Rc::new(|_| true),
                keyboard: Rc::new(|| true),
                in_front: Rc::new(|_| true),
                on_screen: Rc::new(|_| None),
                press_held: Rc::new(|| false),
                pointer_free: Rc::new(|| true),
                let_go: Rc::new(|_| ()),
                covered: Rc::new(|_| false),
                came: Rc::new(|_| false),
                to_show: Rc::new(|_| ()),
                drawn: Rc::new(Alone),
                selected: Rc::default(),
            }
        }

        /// `what`: what is told in the place of an event, if anything.
        pub(super) fn through(mut self, what: impl Fn(Event) -> Option<Event> + 'static) -> Self {
            let event = self.event.clone();
            self.event = Rc::new(move |told| {
                if let Some(told) = what(told) {
                    event(told);
                }
            });
            self
        }

        /// Whether nothing blocks the widget now.
        pub(crate) fn is_unblocked(&self) -> bool {
            (self.unblocked)()
        }

        /// `there`: whether the widget is there still and shows, what it is in
        /// too.
        pub fn when_there(mut self, there: impl Fn() -> bool + 'static) -> Self {
            self.there = Rc::new(there);
            self
        }

        /// Whether another program may do anything with the widget, also by an
        /// action that it got before: nothing blocks it, and it is there and
        /// shows. That it is enabled is XAML's to say.
        pub(crate) fn usable(&self) -> Usable {
            let (unblocked, there) = (self.unblocked.clone(), self.there.clone());
            Rc::new(move || unblocked() && there())
        }

        /// What the peers of a control that is the whole widget ask.
        pub(crate) fn says(&self) -> Says {
            let selected = self.selected.clone();
            Says {
                usable: self.usable(),
                selected: Rc::new(move || selected.get()),
            }
        }

        /// `selected`: whether the widget is the chosen one of several, once the
        /// app has said so or not.
        pub(crate) fn chosen_by(mut self, selected: Rc<Cell<Option<bool>>>) -> Self {
            self.selected = selected;
            self
        }

        /// Whether nothing blocks the widget, to be asked later.
        pub(super) fn unblocked(&self) -> Usable {
            self.unblocked.clone()
        }

        /// `inside`: whether a window is that of the widget or in it, and not in
        /// a strip of the shell's there.
        pub fn when_inside(mut self, inside: impl Fn(HWND) -> bool + 'static) -> Self {
            self.inside = Rc::new(inside);
            self
        }

        pub(super) fn is_inside(&self, hwnd: HWND) -> bool {
            (self.inside)(hwnd)
        }

        /// `keyboard`: whether what XAML shows in the widget's window has the
        /// keyboard: XAML keeps a focus for each window, also while another one
        /// has it.
        pub fn when_keyboard(mut self, keyboard: impl Fn() -> bool + 'static) -> Self {
            self.keyboard = Rc::new(keyboard);
            self
        }

        pub(super) fn has_keyboard(&self) -> bool {
            (self.keyboard)()
        }

        /// `in_front`: whether an event of the pointer over the widget is the
        /// widget's, and not that of something else at the same place.
        pub fn when_in_front(
            mut self,
            in_front: impl Fn(&PointerRoutedEventArgs) -> bool + 'static,
        ) -> Self {
            self.in_front = Rc::new(in_front);
            self
        }

        /// `on_screen`: whether a release is a click is decided when its turn
        /// comes, by where it was on the screen. Without a place it is none.
        pub fn when_placed(
            mut self,
            on_screen: impl Fn(&PointerRoutedEventArgs) -> Option<(i32, i32)> + 'static,
        ) -> Self {
            self.on_screen = Rc::new(on_screen);
            self
        }

        pub(super) fn on_screen(&self, args: &PointerRoutedEventArgs) -> Option<(i32, i32)> {
            (self.on_screen)(args)
        }

        /// `press_held`: whether the user holds a press in the widget's window.
        pub fn when_press_held(mut self, press_held: impl Fn() -> bool + 'static) -> Self {
            self.press_held = Rc::new(press_held);
            self
        }

        pub(super) fn is_press_held(&self) -> bool {
            (self.press_held)()
        }

        /// `pointer_free`: whether the pointer is not an open menu's, under which
        /// it hovers nothing.
        pub fn when_pointer_free(mut self, pointer_free: impl Fn() -> bool + 'static) -> Self {
            self.pointer_free = Rc::new(pointer_free);
            self
        }

        pub(crate) fn is_pointer_free(&self) -> bool {
            (self.pointer_free)()
        }

        /// `let_go`: the widget held the pointer, and does not any more.
        pub fn when_let_go(mut self, let_go: impl Fn(&PointerRoutedEventArgs) + 'static) -> Self {
            self.let_go = Rc::new(let_go);
            self
        }

        /// `to_show`: scroll the widget into view, as the app's wish does, and of
        /// one that is wider than the view this part.
        pub fn when_to_show(mut self, to_show: impl Fn(Across) + 'static) -> Self {
            self.to_show = Rc::new(to_show);
            self
        }

        pub(super) fn show(&self, part: Across) {
            (self.to_show)(part)
        }

        /// `covered`: the pointer, which XAML says has left, is still over the
        /// widget, behind something that lets it through.
        pub fn when_covered(
            mut self,
            covered: impl Fn(&PointerRoutedEventArgs) -> bool + 'static,
        ) -> Self {
            self.covered = Rc::new(covered);
            self
        }

        /// `came`: XAML says that the pointer came over the widget. Whether the
        /// host tells of each surface it is over now, as it finds them.
        pub fn when_came(
            mut self,
            came: impl Fn(&PointerRoutedEventArgs) -> bool + 'static,
        ) -> Self {
            self.came = Rc::new(came);
            self
        }

        pub(super) fn came(&self, args: &PointerRoutedEventArgs) -> bool {
            (self.came)(args)
        }

        pub(super) fn is_covered(&self, args: &PointerRoutedEventArgs) -> bool {
            (self.covered)(args)
        }

        pub(super) fn let_go(&self, args: &PointerRoutedEventArgs) {
            (self.let_go)(args)
        }

        pub(crate) fn drawn_as(mut self, drawn: impl Drawn + 'static) -> Self {
            self.drawn = Rc::new(drawn);
            self
        }

        pub(super) fn drawn(&self) -> Rc<dyn Drawn> {
            self.drawn.clone()
        }

        pub(super) fn is_in_front(&self, args: &PointerRoutedEventArgs) -> bool {
            (self.in_front)(args)
        }

        /// A control for the widget. Every one that has an automation action
        /// comes from here, or asks [`usable`](Self::usable) itself.
        pub(crate) fn control<C: Class>(&self) -> Result<C> {
            C::make(self.says())
        }

        /// One that is a part of the widget as long as `there` says so.
        pub(crate) fn part<C: Class>(&self, there: Rc<Cell<bool>>) -> Result<C> {
            let usable = self.usable();
            C::make(Says {
                usable: Rc::new(move || there.get() && usable()),
                selected: Rc::new(|| None),
            })
        }
    }

    impl Deref for Tell {
        type Target = dyn Fn(Event);

        fn deref(&self) -> &Self::Target {
            &*self.event
        }
    }

    /// A kind and its handlers, which have to go before the control does.
    pub struct Made<K> {
        pub events: Vec<EventRevoker>,
        pub kind: Rc<K>,
    }

    /// The same, for any kind: the handlers, and the control.
    pub struct Own(pub Vec<EventRevoker>, pub Rc<dyn Control>);

    impl<K: Control + 'static> From<Made<K>> for Own {
        fn from(made: Made<K>) -> Self {
            Self(made.events, made.kind)
        }
    }

    /// What the host holds of a kind.
    pub trait Control {
        fn element(&self) -> Result<UIElement>;
        /// It is in a surface that is a field's chrome, which draws the box and has
        /// the room around the text.
        fn in_chrome(&self) -> Result<()> {
            Ok(())
        }
        /// The part of it that has the focus when it has: its element, but for
        /// a control made of others.
        fn focus_part(&self) -> Result<UIElement> {
            self.element()
        }
        /// A prop the kind does not know comes back.
        fn set(&self, prop: Prop) -> Result<Option<Prop>>;
        fn read(&self) -> Result<Read>;
        /// XAML's list of the widgets inside, of a kind that has such.
        fn children(&self) -> Result<Option<UIElementCollection>> {
            Ok(None)
        }
        /// The turn of an edit of its: as it is told, with what is known only
        /// now. `late`: a dialog came after it. `None`: it is not told, and
        /// once the last one had its turn the field shows what the core knows.
        fn telling(&self, edit: TextEdit, late: bool) -> Option<TextEdit> {
            (!late).then_some(edit)
        }
        /// Whether assistive technology may ask it for `action` now.
        fn offers(&self, _action: AccessibilityAction) -> bool {
            false
        }
        /// The turn of a step up or down that it asked for with
        /// `AccessibilityAdjusted`: what the core is told, from the value that
        /// it has by now. That is `held`, if a write of it was held back.
        fn stepped(&self, _by: f64, _held: Option<Prop>) -> Option<Event> {
            None
        }
        /// The core hears `event`, one of its own.
        fn told(&self, _event: &Event) {}
        /// The core does not hear of what the user changed, for a dialog came:
        /// show what it knows.
        fn put_back(&self) -> Result<()> {
            Ok(())
        }
        /// Whether an input method has marked text in it, or just had: the
        /// focus is not told before that has ended for the core too.
        fn is_composing(&self) -> bool {
            false
        }
        /// The focus has left it, or never was in it, and is about to be told:
        /// tell what the user typed and has not confirmed. Whether there was
        /// any.
        fn leaving(&self) -> bool {
            false
        }
        /// A command of the Edit menu, for the control with the focus.
        fn edit(&self, _command: Edit) -> Result<()> {
            Ok(())
        }
        /// Who has this key while the focus is in it, where the contract's table
        /// does not say so for its kind.
        fn own_key(&self, _key: Key, _modifiers: Modifiers) -> Option<FocusedKey> {
            None
        }
        /// The user's region may be another one: how dates are written.
        fn region(&self) -> Result<()> {
            Ok(())
        }
        /// What Tab does in it. `None`: as in every other control, or it is no
        /// press of Tab.
        fn tab(&self, _key: Key, _modifiers: Modifiers) -> Option<TextTabPress> {
            None
        }
        /// Type a tab, as [`tab`](Control::tab) said.
        fn type_tab(&self) -> Result<()> {
            Ok(())
        }
        fn as_scroll(&self) -> Option<&scroll::Scroll> {
            None
        }
        fn as_table(&self) -> Option<&table::Table> {
            None
        }
        fn as_web(&self) -> Option<&web_view::WebPlace> {
            None
        }
        fn as_cells(&self) -> Option<&cell_grid::CellGrid> {
            None
        }
        /// The core gave it another frame, which its element has by now. For
        /// what depends on it: `SizeChanged` does not come for each one.
        fn framed(&self) -> Result<()> {
            Ok(())
        }
        /// A log has `text` more.
        fn append(&self, _text: &str) {}
        /// All that the batch had for it is there: for what is to be shown once
        /// then, and not after each change.
        fn settle(&self) -> Result<()> {
            Ok(())
        }
        /// End what the user is in the middle of with it, as if they had left
        /// it: the window is not the active one any more, or the widget goes or
        /// is `hidden`. It keeps the focus if it has it. Nothing happens where
        /// there is none.
        fn cancel(&self, _hidden: bool) {}
        /// A dialog came over it: what is being composed in it is cancelled.
        fn abandon(&self) -> Result<()> {
            Ok(())
        }
        /// Where the pointer's events go, of a surface or a shape. `None`: a
        /// control of XAML's, which has them itself, or nothing takes them.
        fn pointer(&self) -> Option<&Pointer> {
            None
        }
        /// Whether what is in it shows at this place of it, with the size of its
        /// frame now: a surface cuts that inside its border.
        fn shows_inside(&self, _at: (f32, f32), _size: (f32, f32)) -> bool {
            true
        }
        /// Show the focus ring so, or none. A kind of XAML's shows its own.
        fn ring(&self, _ring: Option<Ring>) -> Result<()> {
            Ok(())
        }
        /// What the keyboard can do with a kind of ours, a surface. `None`:
        /// XAML's own controls know that themselves.
        fn keys(&self) -> Option<Keys> {
            None
        }
        /// The options of a group that is drawn.
        fn choice(&self) -> Option<Choice> {
            None
        }
        /// Whether something of it is open that has the focus in its place: a
        /// drop-down's list.
        fn is_open(&self) -> bool {
            false
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub struct Keys {
        /// It can have the focus, and tells of the keys then.
        pub takes: bool,
        /// Space clicks it.
        pub click: bool,
    }

    /// Widget `id` of `kind`, for the content. `None`: a kind that is not
    /// there yet.
    pub(crate) fn make(kind: WidgetKind, id: WidgetId, tell: Tell) -> Result<Option<Own>> {
        Ok(Some(match kind {
            WidgetKind::Label => label::make(tell)?.into(),
            WidgetKind::Button => button::make(id, tell)?.into(),
            WidgetKind::Checkbox => checkbox::make(id, tell)?.into(),
            WidgetKind::Switch => switch::make(id, tell)?.into(),
            WidgetKind::RadioGroup => radio_group::make(id, tell)?.into(),
            WidgetKind::Slider => slider::make(id, tell)?.into(),
            WidgetKind::Select => select::make(id, tell)?.into(),
            WidgetKind::TextInput => text_input::make(id, tell)?.into(),
            WidgetKind::TextArea => text_input::make_area(id, tell)?.into(),
            WidgetKind::SecureInput => secure_input::make(id, tell)?.into(),
            WidgetKind::NumberInput => number_input::make(id, tell)?.into(),
            WidgetKind::ProgressBar => progress_bar::make(&tell)?.into(),
            WidgetKind::Scroll => scroll::make(tell)?.into(),
            WidgetKind::Image => image::make()?.into(),
            WidgetKind::Divider => divider::make()?.into(),
            WidgetKind::Surface => surface::make(id, tell)?.into(),
            WidgetKind::Shape => shape::make(id, tell)?.into(),
            WidgetKind::LogView => log_view::make(tell)?.into(),
            WidgetKind::WebView => web_view::make(tell)?.into(),
            WidgetKind::DatePicker => calendar::make(id, tell)?.into(),
            WidgetKind::Table => table::make(id, tell)?.into(),
            WidgetKind::CellGrid => cell_grid::make(id, tell)?.into(),
            _ => return Ok(None),
        }))
    }

    /// What a control shows, in the words of the core's snapshot. `None` is
    /// what the kind has not got.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct Read {
        pub text: Option<String>,
        pub checked: Option<bool>,
        pub value: Option<f64>,
        pub selected: Option<usize>,
        pub indeterminate: Option<bool>,
        /// Where a label cuts a text that is too long for it.
        pub truncation: Option<Truncation>,
        pub style: Option<ButtonStyle>,
        /// How much there is of a surface or a shape, from 0 to 1.
        pub opacity: Option<f32>,
        /// The bars that the app asked for.
        pub scroll_bars: Option<ScrollBars>,
    }
}

/// The choice `index` among `count`: the last one when there are fewer.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn in_range(index: usize, count: usize) -> usize {
    index.min(count.saturating_sub(1))
}

/// The range the app gave, as far as it is one: with ends that are numbers,
/// and the end not before the start.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn bounds((min, max): (f64, f64)) -> (f64, f64) {
    let start = if min.is_finite() { min } else { 0.0 };
    let end = if max.is_finite() { max } else { start };
    (start, end.max(start))
}

/// Minimum, maximum and value for XAML, which takes no NaN. A range without
/// a length shows an empty bar.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn shown(range: (f64, f64), value: f64) -> (f64, f64, f64) {
    let (start, end) = bounds(range);
    if end == start {
        return (start, start + 1.0, start);
    }
    let value = if value.is_nan() { start } else { value };
    (start, end, value.clamp(start, end))
}

/// What the core takes for a slider's `value`, chosen by the user.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn taken(value: f64, range: (f64, f64), step: f64) -> f64 {
    let (min, max) = bounds(range);
    snap_to_step(value, min, max, step)
}

/// The steps the control knows of, for a track of `length`: about a millionth
/// of it, and a power of two. So what lies halfway between two of the core's
/// steps (11.5 between 1 and 22) stays there, and does not become a little less.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn grid(length: f64) -> f64 {
    let power = length.log2().floor() - 20.0;
    2f64.powi(power.clamp(-1022.0, 1003.0) as i32)
}

/// Where an arrow takes a slider from `value`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn arrow(value: f64, range: (f64, f64), step: f64, up: bool) -> f64 {
    let (min, max) = bounds(range);
    let value = if value.is_nan() { min } else { value };
    if step.is_finite() && step > 0.0 {
        return next_step(value, min, max, step, up);
    }
    let part = (max - min) / 100.0;
    let to = if up { value + part } else { value - part };
    to.clamp(min, max)
}

#[cfg(test)]
mod tests {
    use super::{arrow, grid, in_range, shown, taken};

    #[test]
    fn a_value_is_shown_within_its_range() {
        let nan = f64::NAN;
        for (range, value, want) in [
            ((0.0, 1.0), 0.5, (0.0, 1.0, 0.5)),
            ((0.0, 1.0), 2.0, (0.0, 1.0, 1.0)),
            ((-10.0, -5.0), -20.0, (-10.0, -5.0, -10.0)),
            ((0.0, 1.0), nan, (0.0, 1.0, 0.0)),
            ((5.0, 5.0), 5.0, (5.0, 6.0, 5.0)),
            ((9.0, 1.0), 3.0, (9.0, 10.0, 9.0)),
            ((nan, nan), nan, (0.0, 1.0, 0.0)),
            ((0.0, f64::INFINITY), 3.0, (0.0, 1.0, 0.0)),
        ] {
            assert_eq!(shown(range, value), want, "{value} in {range:?}");
        }
    }

    #[test]
    fn a_slider_takes_what_is_in_its_range() {
        let (nan, more) = (f64::NAN, f64::INFINITY);
        // The steps count from the minimum: 1, 5, 9 and the end, 11.
        for (value, want) in [(2.6, 1.0), (3.1, 5.0), (9.9, 9.0), (10.1, 11.0)] {
            assert_eq!(taken(value, (1.0, 11.0), 4.0), want, "{value}");
        }
        // Ends that are no numbers are the ends that are shown.
        assert_eq!(taken(0.5, (nan, 1.0), 0.25), 0.5);
        assert_eq!(taken(0.5, (nan, nan), 0.25), 0.0);
        assert_eq!(taken(0.5, (2.0, more), 0.0), 2.0);
        assert_eq!(taken(5.6, (5.0, 5.0), 0.0), 5.0);
    }

    #[test]
    fn a_tie_stays_one_on_the_grid() {
        // As WinUI rounds, then the core.
        let on = |value: f64, length| (value / grid(length)).round() * grid(length);
        for (value, range, step) in [
            (11.5, (1.0, 22.0), 21.0),
            (0.5, (0.0, 1.0), 1.0),
            (-0.75, (-1.0, 1.0), 0.5),
            (150.0, (0.0, 1e6), 100.0),
        ] {
            let native = on(value, range.1 - range.0);
            assert_eq!(native, value);
            let (native, own) = (taken(native, range, step), taken(value, range, step));
            assert_eq!(native, own, "{value} in {range:?}");
        }
        for length in [f64::MIN_POSITIVE, 1.0, f64::MAX, f64::INFINITY] {
            let grid = grid(length);
            assert!(grid.is_finite() && grid > 0.0, "{length}: {grid}");
        }
    }

    #[test]
    fn an_arrow_is_one_step() {
        let nan = f64::NAN;
        for (value, range, step, up, want) in [
            (11.0, (1.0, 11.0), 4.0, false, 9.0),
            (9.0, (1.0, 11.0), 4.0, true, 11.0),
            (0.5, (0.0, 1.0), 0.0, true, 0.51),
            (0.5, (0.0, 1.0), nan, false, 0.49),
            (1.0, (0.0, 1.0), 0.0, true, 1.0),
            (nan, (nan, nan), 0.1, true, 0.0),
        ] {
            let to = arrow(value, range, step, up);
            assert!((to - want).abs() < 1e-12, "{value} in {range:?}: {to}");
        }
    }

    #[test]
    fn a_choice_stays_among_the_items() {
        assert_eq!([in_range(1, 3), in_range(5, 3), in_range(5, 0)], [1, 2, 0]);
    }
}
