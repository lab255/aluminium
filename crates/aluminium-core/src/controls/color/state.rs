//! A picker's state and behaviour, shared by its well, its panel and its
//! swatches.

use super::super::dispatch::{reader, Common};
use super::super::flyout;
use super::super::state::Machine;
use super::model::{default_palette, hex, opaque, parse_hex, Hsva};
use super::names::ColorStrings;
use super::{panel, swatches, well, ColorPickerProps, ColorPickerStyle, FlyoutEscape};
use crate::protocol::{ColorUpdate, ControlSize, Rgba};
use crate::reactive::{batch, effect, memo, on_cleanup, signal, untrack, Memo, Signal};
use crate::theme::{use_theme, TextRole, ThemeHandle};
use crate::view::overlay::fitting_edge;
use crate::view::{FocusHandle, OverlayHandle, Popover, View};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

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

/// One mounted picker.
pub(super) struct Picker {
    pub theme: ThemeHandle,
    pub machine: Machine,
    pub size: ControlSize,
    /// Whether the user can choose an alpha.
    pub alpha: Memo<bool>,
    pub hex_field: bool,
    pub strings: ColorStrings,
    /// The colours to choose from; none hides them.
    pub palette: Memo<Vec<Choice>>,
    /// What the user is editing.
    pub color: Signal<Hsva>,
    pub rgba: Memo<Rgba>,
    /// What the user typed in the hex field and has not applied.
    pub typed: Signal<Option<String>>,
    /// The hex field has the keyboard focus.
    pub typing: Cell<bool>,
    /// The part the pointer is dragging.
    pub dragging: Signal<Option<Part>>,
    /// The part the keyboard focus is on.
    pub focus: Signal<Option<Part>>,
    /// The app's handle: the well, the square or a swatch.
    pub handle: FocusHandle,
    /// The width of the picker, 0 while it or anything around it is hidden.
    pub width: Signal<f32>,
    pub test_id: Option<String>,
    source: Rc<dyn Fn() -> Rgba>,
    /// Sets the app's signal; [`Picker::write`] is what calls it.
    store: Rc<dyn Fn(Rgba)>,
    report: Report,
    update: ColorUpdate,
    escape: FlyoutEscape,
    popup: RefCell<Option<OverlayHandle>>,
    /// What Escape restores: the colour from before the flyout opened, or
    /// what the app has set since.
    before: Cell<Hsva>,
    /// A change that is not settled yet.
    going: Cell<bool>,
    /// The hex field took the press of Return that is being handled.
    took_return: Cell<bool>,
    /// The colour this picker last wrote, to tell its own write from the
    /// app's.
    written: Cell<Option<Rgba>>,
    /// The swatch the pointer went down on: a click is of the colour the
    /// user pressed, not of the one the app has put there since.
    pub pressed: Cell<Option<(usize, Rgba)>>,
    /// Unmounted: its signals can no longer be read.
    gone: Cell<bool>,
}

/// Build the picker in the scope being mounted.
pub(super) fn build(
    props: ColorPickerProps,
    mut common: Common,
    test_id: Option<String>,
    store: Rc<dyn Fn(Rgba)>,
    report: Report,
) -> View {
    let source = reader(props.value);
    let color = signal(Hsva::of(untrack(|| source()), None));
    let handle = common
        .interaction
        .focus_handle
        .get_or_insert_with(FocusHandle::new)
        .clone();
    let alpha = {
        let alpha = reader(props.alpha);
        memo(move || alpha())
    };
    let palette = {
        let (given, style) = (props.palette.map(reader), props.style);
        memo(move || match &given {
            Some(given) => given(),
            None if style == ColorPickerStyle::Swatches => default_palette()
                .into_iter()
                .map(|color| Choice { color, name: None })
                .collect(),
            None => Vec::new(),
        })
    };
    let picker = Rc::new(Picker {
        theme: use_theme(),
        machine: Machine::new(reader(props.enabled)),
        size: props.size,
        alpha,
        hex_field: props.hex_field.unwrap_or(true),
        strings: props.strings,
        palette,
        color,
        rgba: memo(move || color.get().rgba()),
        typed: signal(None),
        typing: Cell::new(false),
        dragging: signal(None),
        focus: signal(None),
        handle,
        width: signal(f32::INFINITY),
        test_id,
        source,
        store,
        report,
        update: props.update,
        escape: props.escape.unwrap_or_default(),
        popup: RefCell::default(),
        before: Cell::new(color.get_untracked()),
        going: Cell::new(false),
        took_return: Cell::new(false),
        written: Cell::new(None),
        pressed: Cell::new(None),
        gone: Cell::new(false),
    });
    picker.follow_app();
    match props.style {
        ColorPickerStyle::Automatic | ColorPickerStyle::Well => well::build(&picker, common),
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

        // The flyout goes with the picker: nothing would take a choice.
        let weak = Rc::downgrade(self);
        on_cleanup(move || {
            if let Some(p) = weak.upgrade() {
                p.gone.set(true);
                p.close_popup();
            }
        });
    }

    /// The app's signal changed, or this picker wrote it.
    fn app_changed(&self, color: Rgba) {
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

    // ---- editing -------------------------------------------------------------

    /// Change the colour as the user does.
    pub fn edit(&self, change: Change, f: impl FnOnce(&mut Hsva)) {
        if !self.is_enabled() {
            return;
        }
        let mut color = self.color.get_untracked();
        f(&mut color);
        if !self.alpha.get_untracked() {
            color.a = 1.0;
        }
        batch(|| {
            self.show(color);
            match change {
                Change::Going => {
                    self.going.set(true);
                    if self.update == ColorUpdate::Live {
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
        if self.going.take() {
            self.write(true);
        }
    }

    /// Give the app the colour as it stands, unless it has it; `committed`
    /// says it is final. A picker that has since been disabled shows the
    /// app's instead.
    fn write(&self, committed: bool) {
        let had = untrack(|| (self.source)());
        if !self.is_enabled() {
            return self.adopt(had);
        }
        let color = self.color.get_untracked().rgba();
        if had != color {
            self.written.set(Some(color));
            (self.store)(color);
        }
        if had != color || committed {
            (self.report)(color, committed);
        }
        // The app may have answered with a colour of its own.
        let now = untrack(|| (self.source)());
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
        if whole && !self.typing.get() {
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
                // The colour already, in other words: nothing changed.
                Some(color) if color == opaque_unless(self.rgba.get_untracked(), alpha) => {}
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

    // ---- dragging ------------------------------------------------------------

    /// The pointer went down on `part`: it drags it until
    /// [`Picker::release`], if it may.
    pub fn grab(&self, part: Part) {
        if self.is_enabled() {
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
        self.before.set(self.color.get_untracked());
        let p = self.clone();
        let (escaped, dismissed) = (Rc::downgrade(self), Rc::downgrade(self));
        let edge = fitting_edge(&self.handle, panel::popup_size(self));
        let popup = Popover::new(move || {
            let q = p.clone();
            flyout::content(&p.theme, move || panel::popped_up(&q))
        })
        .anchor(&self.handle)
        .edge(edge)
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
        .show();
        if popup.is_open() {
            *self.popup.borrow_mut() = Some(popup);
        }
    }

    pub fn is_open(&self) -> bool {
        self.popup.borrow().is_some()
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
        match self.escape {
            FlyoutEscape::Keep => {
                self.close_popup();
                self.finish();
            }
            FlyoutEscape::Revert => batch(|| {
                self.end_drag();
                self.going.set(false);
                self.show(self.before.get());
                self.close_popup();
                if untrack(|| (self.source)()) != self.before.get().rgba() {
                    self.write(true);
                }
            }),
        }
    }

    /// Return was pressed in the flyout and nothing there took it: closes
    /// it and keeps the colour, so that the keyboard can do what a click
    /// outside does. The press that applied a hex code only did that.
    pub fn accept(&self) {
        if !self.took_return.take() && self.is_open() {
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
}

fn opaque_unless(color: Rgba, alpha: bool) -> Rgba {
    match alpha {
        true => color,
        false => opaque(color),
    }
}
