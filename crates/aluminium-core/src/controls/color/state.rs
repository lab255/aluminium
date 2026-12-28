//! A picker's state and behaviour, shared by its well, its panel and its
//! swatches.

use super::super::dispatch::{reader, Common};
use super::super::flyout;
use super::super::state::{Machine, Model};
use super::model::{default_palette, hex, parse_hex, Hsva};
use super::names::ColorStrings;
use super::{native, panel, swatches, well, ColorPickerProps, ColorPickerStyle, FlyoutEscape};
use crate::protocol::{ColorUpdate, ControlSize, Rgba, WidgetId};
use crate::reactive::{batch, effect, memo, on_cleanup, signal, untrack, Memo, Signal};
use crate::theme::{use_theme, ColorToken, Platform, TextRole, ThemeHandle};
use crate::view::{FocusHandle, OverlayHandle, Reactive, View};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// The parts of the panel the keyboard and the pointer change a number
/// with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Part {
    Saturation,
    Brightness,
    Hue,
    Alpha,
}

/// How far a change the user makes has got.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Change {
    /// In the middle of a drag, or one of several key presses:
    /// [`Picker::settle`] says when it is over.
    Going,
    /// A colour chosen: a swatch, a hex code, a value an assistive client
    /// set.
    Chosen,
}

/// Tells the app a colour, and whether it is final.
pub(super) type Report = Rc<dyn Fn(Rgba, bool)>;

/// One colour to choose from.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Choice {
    pub color: Rgba,
    /// The app's name for it.
    pub name: Option<String>,
}

/// What a picker leaves the one an ancestor's rebuild puts in its place,
/// where that keeps the widget with the keyboard focus.
struct Draft {
    /// The picker it is of.
    of: Weak<Picker>,
    /// What it edits ([`Picker::edits`]): the draft is for no other.
    edits: (Model, u64),
    /// What the app had, and whether an alpha could be chosen: with another
    /// of either the app's colour stands.
    known: Rgba,
    alpha: bool,
    color: Hsva,
    going: bool,
    owed: bool,
    tried: Option<Rgba>,
    typed: Option<String>,
    dragging: Option<Part>,
}

/// What a picker with an open flyout leaves the one that goes on with it.
struct Left {
    draft: Draft,
    /// See the fields of [`Picker`].
    before: Hsva,
    pressed: Option<(WidgetId, Rgba)>,
    took_return: bool,
}

/// One mounted picker.
pub(super) struct Picker {
    pub theme: ThemeHandle,
    /// Whether AppKit shows it: it rings a focused view outside its frame,
    /// and clips what is in a surface to its corners, under its border.
    /// Windows and GTK ring it inside, and Win32 clips to rectangles.
    pub appkit: bool,
    pub machine: Machine,
    pub size: Memo<ControlSize>,
    /// Whether the user can choose an alpha.
    pub alpha: Memo<bool>,
    pub hex_field: Memo<bool>,
    pub strings: ColorStrings,
    /// The colours to choose from; none hides them.
    pub palette: Memo<Vec<Choice>>,
    /// What the user is editing.
    pub color: Signal<Hsva>,
    pub rgba: Memo<Rgba>,
    /// What the user typed in the hex field and has not applied.
    pub typed: Signal<Option<String>>,
    /// The hex field, which knows whether it has the keyboard focus.
    pub hex: FocusHandle,
    /// The part the pointer is dragging.
    pub dragging: Signal<Option<Part>>,
    /// The part the keyboard focus is on.
    pub focus: Signal<Option<Part>>,
    /// The app's handle: the well, the square or a swatch.
    pub handle: FocusHandle,
    /// The width of the picker, 0 while it or anything around it is hidden.
    pub width: Signal<f32>,
    pub test_id: Option<String>,
    /// Bumped as a native well reports a colour: it shows that colour, and
    /// has to hear the picker's again where that is another.
    heard: Signal<()>,
    model: Model,
    /// See [`Model::subjects`].
    subjects: Rc<Cell<u64>>,
    source: Rc<dyn Fn() -> Rgba>,
    /// Sets the app's signal; [`Picker::write`] is what calls it.
    store: Rc<dyn Fn(Rgba)>,
    report: Report,
    update: Rc<dyn Fn() -> ColorUpdate>,
    escape: Rc<dyn Fn() -> Option<FlyoutEscape>>,
    popup: RefCell<Option<OverlayHandle>>,
    /// What Escape restores: the colour from before the flyout opened, or
    /// what the app has set since.
    before: Cell<Hsva>,
    /// A change that is not settled yet.
    going: Cell<bool>,
    /// The app heard of a colour that was not final, and of no final one
    /// since. It hears of one when the change is over, also where it
    /// answered with a colour of its own: then that is the final one.
    owed: Cell<bool>,
    /// The colour the app last heard of from the drag going on. A move that
    /// stays on it says nothing again, whatever the app answered.
    tried: Cell<Option<Rgba>>,
    /// The hex field took the press of Return that is being handled.
    took_return: Cell<bool>,
    /// The colour this picker last wrote, to tell its own write from the
    /// app's.
    written: Cell<Option<Rgba>>,
    /// The app's colour, as this picker last heard.
    known: Cell<Rgba>,
    /// The swatch the pointer is held on, and its colour as it went down: a
    /// click is of the colour the user pressed, not of the one the app has
    /// put there since. The gap round a swatch is its own.
    pub pressed: Cell<Option<(WidgetId, Rgba)>>,
    /// Unmounted: its signals can no longer be read.
    gone: Cell<bool>,
}

/// Build the picker in the scope being mounted: the platform's own well
/// where `native`, or drawn.
pub(super) fn build(
    props: ColorPickerProps,
    native: bool,
    model: Model,
    mut common: Common,
    test_id: Option<String>,
    store: Rc<dyn Fn(Rgba)>,
    report: Report,
) -> View {
    let source = reader(props.value);
    let known = untrack(|| source());
    let color = signal(Hsva::of(known, None));
    let handle = common
        .interaction
        .focus_handle
        .get_or_insert_with(FocusHandle::new)
        .clone();
    let alpha = {
        let alpha = reader(props.alpha);
        memo(move || alpha())
    };
    let has_palette = !matches!(props.palette, Reactive::Static(None));
    let palette = {
        let (given, style) = (reader(props.palette), props.style);
        memo(move || match given() {
            Some(given) => given,
            None if style == ColorPickerStyle::Swatches => default_palette()
                .into_iter()
                .map(|color| Choice { color, name: None })
                .collect(),
            None => Vec::new(),
        })
    };
    let hex_field = {
        let shown = reader(props.hex_field);
        memo(move || shown().unwrap_or(true))
    };
    let size = {
        let size = reader(props.size);
        memo(move || size())
    };
    let picker = Rc::new(Picker {
        theme: use_theme(),
        appkit: crate::runtime::with_current_host(|host, _, _| host.platform())
            .is_none_or(|platform| platform == Platform::MacOS),
        machine: Machine::new(reader(props.enabled)),
        size,
        alpha,
        hex_field,
        strings: props.strings,
        palette,
        color,
        rgba: memo(move || color.get().rgba()),
        typed: signal(None),
        hex: FocusHandle::new(),
        dragging: signal(None),
        focus: signal(None),
        handle,
        width: signal(f32::INFINITY),
        test_id,
        heard: signal(()),
        model,
        subjects: model.subjects(),
        source,
        store,
        report,
        update: reader(props.update),
        escape: reader(props.escape),
        popup: RefCell::default(),
        before: Cell::new(color.get_untracked()),
        going: Cell::new(false),
        owed: Cell::new(false),
        tried: Cell::new(None),
        took_return: Cell::new(false),
        written: Cell::new(None),
        known: Cell::new(known),
        pressed: Cell::new(None),
        gone: Cell::new(false),
    });
    picker.follow_app();
    let p = Rc::downgrade(&picker);
    model.on_another(move || {
        if let Some(p) = p.upgrade() {
            p.cancel();
        }
    });
    if native {
        return native::build(&picker, has_palette, common);
    }
    match props.style {
        ColorPickerStyle::Automatic | ColorPickerStyle::Well => {
            let p = picker.clone();
            let view = well::build(&picker, common);
            crate::runtime::after_batch(move || p.go_on_open());
            view
        }
        ColorPickerStyle::Inline => panel::in_page(&picker, common),
        ColorPickerStyle::Swatches => swatches::in_page(&picker, common),
    }
}

impl Picker {
    /// Follow what the app changes: the colour, and whether the picker,
    /// with what is around it, is enabled and shown.
    fn follow_app(self: &Rc<Self>) {
        let p = self.clone();
        let first = Cell::new(true);
        effect(move || {
            let color = (p.source)();
            // What the picker is built with is in place already.
            if !first.replace(false) {
                untrack(|| p.app_changed(color));
            }
        });

        let p = self.clone();
        let usable = memo(move || p.width.get() > 0.0 && p.machine.is_enabled());
        let p = self.clone();
        effect(move || {
            if !usable.get() {
                untrack(|| p.cancel());
            }
        });

        // Its slider goes, whatever is held on it.
        let p = self.clone();
        effect(move || {
            if !p.alpha.get() {
                untrack(|| p.part_gone(Part::Alpha));
            }
        });

        // The flyout goes with the picker, unless another takes its place:
        // nothing would take a choice.
        let weak = Rc::downgrade(self);
        on_cleanup(move || {
            if let Some(p) = weak.upgrade() {
                p.gone.set(true);
                let popup = p.popup.borrow_mut().take();
                match (popup, untrack(|| p.draft())) {
                    (Some(popup), Some(draft)) => popup.leave(Rc::new(Left {
                        draft,
                        before: p.before.get(),
                        pressed: p.pressed.get(),
                        took_return: p.took_return.get(),
                    })),
                    (Some(popup), None) => popup.close(),
                    (None, _) => {}
                }
            }
        });
    }

    /// The app's signal changed, or this picker wrote it.
    fn app_changed(&self, color: Rgba) {
        self.known.set(color);
        if self.written.take() == Some(color) {
            return;
        }
        self.adopt(color);
    }

    /// Show `color`, the app's, dropping what the user was changing; it is
    /// what Escape restores from now on.
    fn adopt(&self, color: Rgba) {
        let color = Hsva::of(color, Some(self.color.get_untracked()));
        batch(|| {
            self.going.set(false);
            self.show(color);
            self.before.set(color);
        });
    }

    fn show(&self, color: Hsva) {
        batch(|| {
            self.forget_typed();
            if self.color.get_untracked() != color {
                self.color.set(color);
            }
        });
    }

    /// The hex field is not there: neither is what was typed in it.
    pub fn drop_typed(&self) {
        untrack(|| self.forget_typed());
    }

    fn forget_typed(&self) {
        if self.typed.with_untracked(Option::is_some) {
            self.typed.set(None);
        }
    }

    pub fn id(&self, part: &str) -> Option<String> {
        self.test_id.as_ref().map(|id| format!("{id}.{part}"))
    }

    pub fn is_enabled(&self) -> bool {
        !self.gone.get() && untrack(|| self.machine.is_enabled())
    }

    /// The colour in words, for assistive technology (tracked). It waits
    /// for the end of a drag, when there is one thing to say.
    pub fn spoken(&self) -> Memo<String> {
        let names = self.strings.names.clone();
        let (rgba, dragging) = (self.rgba, self.dragging);
        let settled = signal(rgba.get_untracked());
        effect(move || {
            if dragging.get().is_none() {
                settled.set(rgba.get());
            }
        });
        memo(move || names.spoken(settled.get()))
    }

    /// `color` as a part of the picker shows it (tracked): faint while the
    /// picker is disabled.
    pub fn tint(&self, color: Rgba) -> Rgba {
        const DISABLED: f32 = 0.4;
        match self.machine.is_enabled() {
            true => color,
            false => Rgba {
                a: (f32::from(color.a) * DISABLED).round() as u8,
                ..color
            },
        }
    }

    // ---- a native well -------------------------------------------------------

    pub fn model(&self) -> Model {
        self.model
    }

    /// What it edits, by which one that takes its place knows its own: also
    /// where a client's node stands for something else since.
    fn edits(&self) -> (Model, u64) {
        (self.model, self.subjects.get())
    }

    /// When the app hears of a colour (tracked).
    pub fn update_now(&self) -> ColorUpdate {
        (self.update)()
    }

    /// What a native well shows (tracked).
    pub fn native_color(&self) -> Rgba {
        self.heard.get();
        self.rgba.get()
    }

    /// The user chose `color` in a native well's panel, or is choosing it
    /// where it is not `committed`. The same as if they had done it in the
    /// drawn one: a well that is disabled or hidden by now changes nothing.
    ///
    /// A colour the well shows for the app's own is no choice of another: a
    /// drag the app refused ends with it. The app's stands as it is, with
    /// an alpha the well may not have.
    pub fn native_changed(&self, color: Rgba, committed: bool) {
        if self.gone.get() {
            return;
        }
        self.heard.set(());
        if self.width.get_untracked() <= 0.0 {
            return;
        }
        let change = match committed {
            true => Change::Chosen,
            false => Change::Going,
        };
        let color = self.as_offered(color);
        let known = untrack(|| (self.source)());
        let color = match color == self.as_offered(known) {
            true => known,
            false => color,
        };
        self.change(change, |now| *now = Hsva::of(color, Some(*now)));
    }

    /// `color` as the user can choose it.
    fn as_offered(&self, color: Rgba) -> Rgba {
        match self.alpha.get_untracked() {
            true => color,
            false => Rgba { a: 255, ..color },
        }
    }

    // ---- editing -------------------------------------------------------------

    /// Change the colour as the user does.
    pub fn edit(&self, change: Change, f: impl FnOnce(&mut Hsva)) {
        self.change(change, |color| {
            f(color);
            if !self.alpha.get_untracked() {
                color.a = 1.0;
            }
        });
    }

    fn change(&self, change: Change, f: impl FnOnce(&mut Hsva)) {
        if !self.is_enabled() {
            return;
        }
        let mut color = self.color.get_untracked();
        f(&mut color);
        batch(|| {
            self.show(color);
            match change {
                Change::Going => {
                    self.going.set(true);
                    if untrack(|| (self.update)()) == ColorUpdate::Live {
                        self.write(false);
                    }
                }
                Change::Chosen => {
                    self.going.set(false);
                    self.write(true);
                }
            }
        });
    }

    /// Choose `color`.
    pub fn choose(&self, color: Rgba) {
        self.edit(Change::Chosen, |now| *now = Hsva::of(color, Some(*now)));
    }

    /// A change is over: the pointer let go, or the focus went on.
    pub fn settle(&self) {
        let owed = self.owed.get();
        if self.going.take() || owed {
            self.write(true);
        }
    }

    /// Give the app the colour as it stands, unless it has it; `committed`
    /// says it is final. A picker that has since been disabled shows the
    /// app's instead.
    fn write(&self, committed: bool) {
        let had = untrack(|| (self.source)());
        if !self.is_enabled() {
            self.owed.set(false);
            return self.adopt(had);
        }
        let color = self.color.get_untracked().rgba();
        let dragged = !committed && self.dragging.get_untracked().is_some();
        let tried = self.tried.replace(dragged.then_some(color));
        if dragged && had != color && tried == Some(color) {
            // The app has answered this one.
            return self.adopt(had);
        }
        if had != color {
            self.written.set(Some(color));
            (self.store)(color);
        }
        if had != color || committed {
            self.owed.set(!committed);
            (self.report)(color, committed);
        }
        // The app may have answered with a colour of its own.
        let now = untrack(|| (self.source)());
        self.known.set(now);
        if now != color {
            self.written.set(None);
            self.adopt(now);
        }
    }

    /// The text the hex field shows (tracked).
    pub fn hex_text(&self) -> String {
        self.typed
            .get()
            .unwrap_or_else(|| hex(self.rgba.get(), self.alpha.get()))
    }

    /// The user changed the text of the hex field. An assistive client that
    /// sets it without going there gives it whole, and never leaves it.
    pub fn typed(&self, text: String) {
        if !self.is_enabled() {
            return;
        }
        let whole = parse_hex(&text, self.alpha.get_untracked()).is_some();
        self.typed.set(Some(text));
        if whole && !self.hex.is_focused() {
            self.apply_typed();
        }
    }

    /// Apply what was typed in the hex field, or drop it where it is no
    /// colour; whether anything was.
    pub fn apply_typed(&self) -> bool {
        let Some(text) = self.typed.get_untracked() else {
            return false;
        };
        let alpha = self.alpha.get_untracked();
        batch(|| {
            self.forget_typed();
            match parse_hex(&text, alpha) {
                // The colour already, in other words: nothing changed. A
                // code without an alpha is of an opaque colour.
                Some(color) if color == self.rgba.get_untracked() => {}
                Some(color) => self.choose(color),
                None => {}
            }
        });
        true
    }

    /// Return was pressed in the hex field. The key goes on to the default
    /// button, which is the flyout's own ([`Picker::accept`]).
    pub fn submit_typed(&self) {
        self.took_return.set(self.apply_typed());
    }

    // ---- focus ---------------------------------------------------------------

    /// A rebuild may keep the focused widget, now `part`'s with `handle`:
    /// then the focus is there, and what the user was in the middle of goes
    /// on, a drag of `part` with it. The hex field is no `part`: it follows its own focus.
    pub fn follow_kept_focus(self: &Rc<Self>, handle: &FocusHandle, part: Option<Part>) {
        let (p, left) = (self.clone(), handle.clone());
        on_cleanup(move || {
            if let Some(draft) = untrack(|| p.draft()) {
                left.set_carried(Rc::new(draft));
            }
        });
        let (p, handle) = (self.clone(), handle.clone());
        crate::runtime::after_batch(move || {
            // Taken in any case: it is of this rebuild alone.
            let draft = handle.take_carried();
            let draft = draft.and_then(|draft| draft.downcast::<Draft>().ok());
            if p.gone.get() {
                return;
            }
            let focused = handle.is_focused();
            // A press can change the colour before it moves the focus.
            let dragged = |draft: &&Rc<Draft>| part.is_some() && draft.dragging == part;
            if let Some(draft) = draft.as_ref().filter(|draft| focused || dragged(draft)) {
                p.go_on(draft);
            }
            if let Some(part) = part.filter(|_| focused) {
                p.focus_moved(part, true);
            }
        });
    }

    /// What the user is in the middle of. `None` once the picker's signals
    /// are gone: a flyout's parts can go after them.
    fn draft(self: &Rc<Self>) -> Option<Draft> {
        Some(Draft {
            of: Rc::downgrade(self),
            edits: self.edits(),
            known: self.known.get(),
            alpha: self.alpha.try_get()?,
            color: self.color.try_get()?,
            going: self.going.get(),
            owed: self.owed.get(),
            tried: self.tried.get(),
            typed: self.typed.try_get()?,
            dragging: self.dragging.try_get()?,
        })
    }

    /// Go on with `draft`, if it is another picker's of the same model: a
    /// rebuild can put a picker of something else in this place. Whether it
    /// did.
    fn go_on(self: &Rc<Self>, draft: &Draft) -> bool {
        let own = Weak::ptr_eq(&draft.of, &Rc::downgrade(self));
        let same = draft.edits == self.edits()
            && draft.known == self.known.get()
            && draft.alpha == self.alpha.get_untracked();
        if own || !same || !self.is_enabled() {
            return false;
        }
        batch(|| {
            self.show(draft.color);
            self.going.set(draft.going);
            self.owed.set(draft.owed);
            self.tried.set(draft.tried);
            if draft.typed.is_some() && self.hex_field.get_untracked() {
                self.typed.set(draft.typed.clone());
            }
            if draft.dragging.is_some() {
                self.dragging.set(draft.dragging);
            }
        });
        true
    }

    /// The focus came to `part` or left it.
    pub fn focus_moved(&self, part: Part, focused: bool) {
        if focused {
            self.focus.set(Some(part));
            return;
        }
        // Not where it went on to another part of the square.
        if self.focus.get_untracked() == Some(part) {
            self.focus.set(None);
            if self.dragging.get_untracked().is_none() {
                self.settle();
            }
        }
    }

    /// `part` was taken away: it reports neither the end of a drag nor that
    /// the focus left it.
    pub fn part_gone(&self, part: Part) {
        if self.gone.get() {
            return;
        }
        self.release(part);
        if self.focus.get_untracked() == Some(part) {
            self.focus_moved(part, false);
        }
    }

    /// Whether the pointer is held on a part of the picker. A swatch taken
    /// away under it hears of no end of its press.
    fn holds_pointer(&self) -> bool {
        let there = |at| crate::runtime::with_current_host(|host, _, _| host.widget_rect(at));
        let gone = |(at, _)| there(at).flatten().is_none();
        if self.pressed.get().is_some_and(gone) {
            self.pressed.set(None);
        }
        self.dragging.get_untracked().is_some() || self.pressed.get().is_some()
    }

    /// Bring `part`, which has the keyboard focus, into view in a flyout too
    /// high for the window. Not under a pointer that is held: it would then
    /// lie on another part.
    pub fn reveal(&self, part: &FocusHandle) {
        if self.is_open() && !self.holds_pointer() {
            part.scroll_to_visible();
        }
    }

    /// Before a part of the flyout is built again or taken away: if the
    /// focus goes with it, it goes on to `to`, so that the keyboard stays in
    /// the flyout.
    pub fn keep_focus(&self, to: &FocusHandle) {
        let popup = self.popup.borrow().clone();
        if let Some(popup) = popup.filter(OverlayHandle::has_focus) {
            let to = to.clone();
            crate::runtime::after_batch(move || {
                if popup.lost_focus() {
                    to.focus_if_mounted();
                }
            });
        }
    }

    // ---- dragging ------------------------------------------------------------

    /// The pointer went down on `part`: it drags it until
    /// [`Picker::release`], if it may.
    pub fn grab(&self, part: Part) {
        if self.is_enabled() {
            self.tried.set(None);
            self.dragging.set(Some(part));
        }
    }

    pub fn drags(&self, part: Part) -> bool {
        self.dragging.get_untracked() == Some(part)
    }

    /// The pointer let go of `part`, or was taken away from it (the window
    /// lost the keyboard, the part went): the colour it got to stays.
    pub fn release(&self, part: Part) {
        if !self.gone.get() && self.drags(part) {
            batch(|| {
                self.dragging.set(None);
                self.settle();
            });
        }
    }

    // ---- the flyout ----------------------------------------------------------

    pub fn open(self: &Rc<Self>) {
        if !self.is_enabled() || self.popup.borrow().is_some() {
            return;
        }
        self.start_afresh();
        self.pop_up(None);
    }

    /// Go on with the flyout that the picker before this one had open, if
    /// this one has its widget and edits the same.
    fn go_on_open(self: &Rc<Self>) {
        if self.gone.get() {
            return;
        }
        let Some((popup, left)) = crate::view::overlay::left_to(&self.handle) else {
            return;
        };
        let left = left.downcast::<Left>().ok();
        let left = left.filter(|left| left.draft.edits == self.edits());
        let usable = self.is_enabled() && self.width.get_untracked() > 0.0;
        match left.filter(|_| usable) {
            Some(left) => {
                if self.go_on(&left.draft) {
                    self.before.set(left.before);
                }
                self.pressed.set(left.pressed);
                self.took_return.set(left.took_return);
                self.pop_up(Some(popup));
            }
            None => popup.close(),
        }
    }

    /// Show the flyout, in place of the one in `over` if there is one.
    fn pop_up(self: &Rc<Self>, over: Option<OverlayHandle>) {
        let shown = match &over {
            None => panel::Shown::Opened,
            Some(over) => panel::Shown::GoesOn {
                focused: over.has_focus(),
            },
        };
        let (p, q) = (self.clone(), self.clone());
        let (escaped, dismissed) = (Rc::downgrade(self), Rc::downgrade(self));
        let popup = flyout::popover(
            &self.theme,
            &self.handle,
            move || panel::popup_size(&q),
            move || panel::popped_up(&p, shown),
            over.as_ref(),
        )
        .on_escape(move || {
            if let Some(p) = escaped.upgrade() {
                p.escape();
            }
        })
        .on_dismiss(move || {
            if let Some(p) = dismissed.upgrade() {
                // Closed by the picker itself when it is taken already.
                if p.popup.borrow_mut().take().is_some() {
                    p.finish();
                }
            }
        })
        .show_over(over);
        if popup.is_open() {
            *self.popup.borrow_mut() = Some(popup);
        }
    }

    /// Nothing the last flyout left behind, whatever closed it, is this
    /// one's.
    fn start_afresh(&self) {
        batch(|| {
            self.end_drag();
            self.settle();
            self.forget_typed();
            self.focus.set(None);
        });
        self.took_return.set(false);
        self.pressed.set(None);
        self.before.set(self.color.get_untracked());
    }

    pub fn is_open(&self) -> bool {
        self.popup.borrow().is_some()
    }

    /// Whether what had the keyboard focus in the flyout is gone, and
    /// nothing asks for it.
    pub fn lost_focus(&self) -> bool {
        let popup = self.popup.borrow().clone();
        popup.is_some_and(|popup| popup.lost_focus())
    }

    fn close_popup(&self) {
        let popup = self.popup.borrow_mut().take();
        if let Some(popup) = popup {
            popup.close();
        }
    }

    /// The flyout was closed by a click outside it or by Return: what it
    /// shows is chosen.
    fn finish(&self) {
        if self.gone.get() {
            return;
        }
        batch(|| {
            self.end_drag();
            self.apply_typed();
            self.settle();
        });
    }

    /// Escape was pressed in the flyout.
    pub fn escape(&self) {
        if !self.is_open() {
            return;
        }
        match untrack(|| (self.escape)()).unwrap_or_default() {
            FlyoutEscape::Keep => self.keep(),
            FlyoutEscape::Revert => batch(|| {
                self.end_drag();
                self.going.set(false);
                self.show(self.before.get());
                self.close_popup();
                if self.owed.get() || untrack(|| (self.source)()) != self.before.get().rgba() {
                    self.write(true);
                }
            }),
        }
    }

    /// Return was pressed in the flyout and nothing there took it: closes
    /// it and keeps the colour, so that the keyboard can do what a click
    /// outside does. The press that applied a hex code only did that.
    pub fn accept(&self) {
        if !self.took_return.take() {
            self.keep();
        }
    }

    /// Close the flyout, if it is open, and keep the colour.
    pub fn keep(&self) {
        if self.is_open() {
            self.close_popup();
            self.finish();
        }
    }

    /// The picker was disabled or hidden, or what it is in was: close the
    /// flyout and drop what the app does not have.
    fn cancel(&self) {
        self.end_drag();
        self.close_popup();
        self.forget_typed();
        self.owed.set(false);
        if self.going.take() {
            self.adopt(untrack(|| (self.source)()));
        }
    }

    fn end_drag(&self) {
        if self.dragging.get_untracked().is_some() {
            self.dragging.set(None);
        }
    }

    // ---- measuring -----------------------------------------------------------

    /// The least side of what the pointer can hit (tracks the theme).
    pub fn unit(&self) -> f32 {
        self.theme.with(|t| t.layout.min_hit_target)
    }

    /// How many [`unit`](Self::unit)s wide the panel is: 240 points with a
    /// 13-point body font, and as much wider as the font is larger.
    pub fn units(&self) -> usize {
        const WIDTH: f32 = 240.0;
        const BODY: f32 = 13.0;
        let body = self.theme.type_style(TextRole::Body).size;
        (WIDTH * body / BODY / self.unit()).round().max(1.0) as usize
    }

    /// The width of the panel (tracks the theme).
    pub fn panel_width(&self) -> f32 {
        self.units() as f32 * self.unit()
    }

    /// The colour of the edge of a colour, which may be the window's own: a
    /// hairline, and one that stands out where the user or the theme asks
    /// for more contrast (tracked).
    pub fn edge(&self) -> ColorToken {
        let increase = self.theme.increase_contrast();
        match self.theme.with(|t| t.resolves_high(increase)) {
            true => ColorToken::StrongBorder,
            false => ColorToken::Separator,
        }
    }
}
