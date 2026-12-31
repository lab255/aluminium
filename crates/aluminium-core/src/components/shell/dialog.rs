//! `Alert` and `Dialog`: questions with actions by role
//! (`DESIGN_SYSTEM.md` §5.1, contract 2). The presenter orders the
//! actions by the idiom and binds Return and Escape; a destructive action
//! is never the default.

use super::tags;
use crate::components::content::{slot_tagged, Slot};
use crate::components::layout::{GridCollapse, GridColumn};
use crate::protocol::{
    AlertBehavior, AlertButton, AlertOptions, AlertPresentation, AlertStyle, AlertSuppression,
    ButtonRole, ModalToolbar, Prop,
};
use crate::reactive::{signal, Signal};
use crate::runtime::modal_focus::{ModalFocus, ModalPanel};
use crate::style::{Align, Dim, GridCell, Justify};
use crate::theme::{use_theme, ColorToken, Idiom, Platform, Space, TextRole};
use crate::view::{
    key_surface, Button, Column, Dismissal, ElementBuilder, OverlayHandle, OverlayPlacement, Row,
    Surface, Text, View,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// What an action of an [`Alert`] or [`Dialog`] does.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum ActionRole {
    /// The action Return chooses: the one the user most likely wants.
    Default,
    /// Dismisses without acting: Escape chooses it.
    Cancel,
    /// Destroys data. Drawn in the platform's destructive style, and never
    /// the default, so Return never chooses it.
    Destructive,
    /// Any other action.
    #[default]
    Alternate,
}

impl ActionRole {
    /// Whether choosing this action goes ahead with what was asked.
    pub fn confirms(self) -> bool {
        matches!(self, ActionRole::Default | ActionRole::Destructive)
    }

    /// The protocol role: the keyboard binding and style.
    pub fn button_role(self) -> ButtonRole {
        match self {
            ActionRole::Default => ButtonRole::Default,
            ActionRole::Cancel => ButtonRole::Cancel,
            ActionRole::Destructive => ButtonRole::Destructive,
            ActionRole::Alternate => ButtonRole::Normal,
        }
    }
}

/// One action of an [`Alert`] or [`Dialog`]: a title and a role.
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct AlertAction {
    pub title: String,
    pub role: ActionRole,
}

impl AlertAction {
    pub fn new(title: impl Into<String>, role: ActionRole) -> Self {
        Self {
            title: title.into(),
            role,
        }
    }

    /// The default action: Return chooses it.
    pub fn default(title: impl Into<String>) -> Self {
        Self::new(title, ActionRole::Default)
    }

    /// "Cancel": Escape chooses it. Use [`AlertAction::new`] with
    /// [`ActionRole::Cancel`] for another title (apps localise it).
    pub fn cancel() -> Self {
        Self::new("Cancel", ActionRole::Cancel)
    }

    /// A destructive action ("Delete"), never the default.
    pub fn destructive(title: impl Into<String>) -> Self {
        Self::new(title, ActionRole::Destructive)
    }

    /// Any other action ("Don't Save").
    pub fn alternate(title: impl Into<String>) -> Self {
        Self::new(title, ActionRole::Alternate)
    }
}

/// Whether nothing the user can do closes a dialog: no action to click (each
/// closes it), and a [`Dismissal::Explicit`] that takes a click outside and
/// Escape away. Only the app's [`DialogHandle::close`] would.
fn traps_the_user(props: &DialogProps) -> bool {
    props.dismissal == Dismissal::Explicit && props.actions.is_empty()
}

/// Warn once a thread, in debug builds, of a dialog the user cannot close.
fn warn_trap_once() {
    thread_local! {
        static WARNED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if cfg!(debug_assertions) && !WARNED.with(|w| w.replace(true)) {
        eprintln!(
            "aluminium: a Dialog with `Dismissal::Explicit` and no action is shown: nothing              the user can do closes it. Give it an action, or another dismissal"
        );
    }
}

/// The display order (leading to trailing) of actions with `roles` under
/// `idiom`, as indices into `roles` (`DESIGN_SYSTEM.md` §5.2):
///
/// | Idiom | Order |
/// |---|---|
/// | macOS | the others, Cancel, then the primary action (the default, else the destructive one) rightmost |
/// | Windows | the primary action leftmost, the others, Cancel rightmost |
/// | GNOME | Cancel first, the others, the primary action last |
///
/// "The others" keep their declaration order.
pub fn alert_order(idiom: &Idiom, roles: &[ActionRole]) -> Vec<usize> {
    let primary = roles
        .iter()
        .position(|r| *r == ActionRole::Default)
        .or_else(|| roles.iter().position(|r| *r == ActionRole::Destructive));
    let cancel = roles.iter().position(|r| *r == ActionRole::Cancel);
    let others: Vec<usize> = (0..roles.len())
        .filter(|i| Some(*i) != primary && Some(*i) != cancel)
        .collect();
    let mut order = Vec::with_capacity(roles.len());
    match idiom.platform {
        Platform::Windows => {
            order.extend(primary);
            order.extend(others);
            order.extend(cancel);
        }
        Platform::Linux => {
            order.extend(cancel);
            order.extend(others);
            order.extend(primary);
        }
        _ => {
            order.extend(others);
            order.extend(cancel);
            order.extend(primary);
        }
    }
    order
}

/// The idiom in scope: the theme's (a kit keeps the platform's
/// behavioural conventions, `DESIGN_SYSTEM.md` §2.4).
pub(crate) fn current_idiom() -> Idiom {
    use_theme().with(|t| t.idiom)
}

/// The action Return chooses in a composed dialog: the default action,
/// else the cancel action, which keeps Escape too. Never a destructive
/// one.
fn return_action(roles: &[ActionRole]) -> Option<usize> {
    roles
        .iter()
        .position(|r| *r == ActionRole::Default)
        .or_else(|| roles.iter().position(|r| *r == ActionRole::Cancel))
}

/// At most one action of each of the Default and Cancel roles: a second
/// one keeps its title and becomes an alternate.
fn normalise(actions: &[AlertAction]) -> Vec<ActionRole> {
    let mut seen_default = false;
    let mut seen_cancel = false;
    actions
        .iter()
        .map(|a| match a.role {
            ActionRole::Default if seen_default => ActionRole::Alternate,
            ActionRole::Default => {
                seen_default = true;
                ActionRole::Default
            }
            ActionRole::Cancel if seen_cancel => ActionRole::Alternate,
            ActionRole::Cancel => {
                seen_cancel = true;
                ActionRole::Cancel
            }
            other => other,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Alert

/// The props of an [`Alert`].
#[derive(Clone, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub struct AlertProps {
    pub title: String,
    pub message: Option<String>,
    pub style: AlertStyle,
    /// In declaration order; the idiom decides the display order. Empty
    /// means one "OK" default action.
    pub actions: Vec<AlertAction>,
    /// The title of a "Don't ask again" checkbox (`NSAlert`'s suppression
    /// button), if the alert has one.
    pub suppression: Option<String>,
    /// What the alert blocks until it is answered.
    pub behavior: AlertBehavior,
    /// How it is drawn.
    pub presentation: AlertPresentation,
}

/// A native alert with actions by role (on the platform's own alert:
/// `NSAlert` as a sheet on macOS, the themed in-window dialog on Windows,
/// `AdwAlertDialog` on GNOME).
///
/// The idiom orders the actions ([`alert_order`]); Return chooses the
/// [`ActionRole::Default`] action and Escape the [`ActionRole::Cancel`]
/// one. A destructive action is never the default: with no default action,
/// Return chooses nothing and the alert stays up (a native alert button
/// has one role, and the cancel button keeps Escape). A [`Dialog`],
/// drawn by the core, gives Return to the cancel action instead, which
/// keeps Escape too.
///
/// ```no_run
/// use aluminium_core::components::shell::{Alert, AlertAction};
/// Alert::new("Delete this contact?")
///     .message("You can’t undo this action.")
///     .action(AlertAction::destructive("Delete"))
///     .action(AlertAction::cancel())
///     .on_choose(|chosen| { /* `Some(0)`: Delete */ })
///     .show();
/// ```
#[derive(Clone, Default)]
pub struct Alert {
    pub props: AlertProps,
    /// The `choose` event: the chosen action's index in
    /// [`AlertProps::actions`], or `None` when the alert closed without
    /// one.
    pub on_choose: Option<Rc<dyn Fn(Option<usize>)>>,
    /// Written with the suppression checkbox's state when the alert closes.
    pub suppressed: Option<crate::reactive::Signal<bool>>,
}

impl Alert {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            props: AlertProps {
                title: title.into(),
                ..AlertProps::default()
            },
            on_choose: None,
            suppressed: None,
        }
    }

    pub fn message(mut self, message: impl Into<String>) -> Self {
        self.props.message = Some(message.into());
        self
    }

    pub fn style(mut self, style: AlertStyle) -> Self {
        self.props.style = style;
        self
    }

    /// Append an action.
    pub fn action(mut self, action: AlertAction) -> Self {
        self.props.actions.push(action);
        self
    }

    /// What the alert blocks until it is answered: its window by default.
    pub fn behavior(mut self, behavior: AlertBehavior) -> Self {
        self.props.behavior = behavior;
        self
    }

    /// How the alert is drawn: as alerts look on the platform by default
    /// ([`AlertPresentation::Auto`]).
    pub fn presentation(mut self, presentation: AlertPresentation) -> Self {
        self.props.presentation = presentation;
        self
    }

    pub fn on_choose(mut self, f: impl Fn(Option<usize>) + 'static) -> Self {
        self.on_choose = Some(Rc::new(f));
        self
    }

    /// A "Don't ask again" checkbox titled `title`. It opens as
    /// `suppressed` is, and `suppressed` is set to its state when the alert
    /// closes, whichever way. Skip showing the alert yourself while it is
    /// true.
    ///
    /// On a backend without
    /// [`Capabilities::alert_suppression`](crate::Capabilities::alert_suppression),
    /// whose alerts cannot show the checkbox, the alert is drawn inside its
    /// window as a [`Dialog`] with the checkbox, and blocks just that
    /// window, whatever its [`behavior`](Alert::behavior) (debug builds
    /// warn of another).
    pub fn suppression(
        mut self,
        title: impl Into<String>,
        suppressed: crate::reactive::Signal<bool>,
    ) -> Self {
        self.props.suppression = Some(title.into());
        self.suppressed = Some(suppressed);
        self
    }

    /// The protocol alert under `idiom`, and the declaration index of each
    /// displayed button.
    pub fn options(&self, idiom: &Idiom) -> (AlertOptions, Vec<usize>) {
        let actions = if self.props.actions.is_empty() {
            vec![AlertAction::default("OK")]
        } else {
            self.props.actions.clone()
        };
        let roles = normalise(&actions);
        let order = alert_order(idiom, &roles);
        let mut options = AlertOptions::new(self.props.title.clone())
            .style(self.props.style)
            .behavior(self.props.behavior)
            .presentation(self.props.presentation);
        if let Some(title) = &self.props.suppression {
            let checked = self.suppressed.is_some_and(|s| s.get_untracked());
            options = options.suppression(AlertSuppression::new(title.clone()).checked(checked));
        }
        if let Some(message) = &self.props.message {
            options = options.message(message.clone());
        }
        for &i in &order {
            // The roles as declared: a cancel button keeps Escape, and with
            // no default button the platform leaves Return unbound (one
            // role a button: it cannot answer both).
            options = options
                .button(AlertButton::new(actions[i].title.clone()).role(roles[i].button_role()));
        }
        (options, order)
    }

    /// Show the alert for the current window. Call it while building a
    /// window or handling one of its events.
    pub fn show(self) {
        let on_choose = self.on_choose.clone();
        self.present(move |index, _| {
            if let Some(f) = &on_choose {
                f(index);
            }
        });
    }

    /// Show, then call `then` with the chosen action's role.
    pub(crate) fn show_then(self, then: impl FnOnce(Option<ActionRole>) + 'static) {
        let on_choose = self.on_choose.clone();
        self.present(move |index, role| {
            if let Some(f) = &on_choose {
                f(index);
            }
            then(role);
        });
    }

    fn present(self, done: impl FnOnce(Option<usize>, Option<ActionRole>) + 'static) {
        // Where the platform's alert cannot show the checkbox, the alert
        // is drawn in its window, checkbox and all: the user always sees
        // the box whose state the app hears.
        let native_box =
            crate::runtime::with_current_host(|host, _, _| host.capabilities().alert_suppression)
                .unwrap_or(true);
        if let (Some(title), Some(suppressed), false) =
            (self.props.suppression.clone(), self.suppressed, native_box)
        {
            self.present_dialog(title, suppressed, done);
            return;
        }
        let idiom = current_idiom();
        let (options, order) = self.options(&idiom);
        let actions = if self.props.actions.is_empty() {
            vec![AlertAction::default("OK")]
        } else {
            self.props.actions.clone()
        };
        let roles = normalise(&actions);
        // Closed without a button (Escape where the cancel button also
        // answers Return): the cancel action.
        let cancel = roles.iter().position(|r| *r == ActionRole::Cancel);
        let suppressed = self.suppressed;
        crate::show_alert_with_answer(options, move |answer| {
            if let Some(suppressed) = suppressed {
                suppressed.set(answer.suppressed);
            }
            let index = match answer.button {
                Some(s) => order.get(s).copied(),
                None => cancel,
            };
            done(index, index.map(|i| roles[i]));
        });
    }

    /// The alert as a [`Dialog`]: its message over the suppression
    /// checkbox, which writes `suppressed` when the dialog closes.
    fn present_dialog(
        self,
        title: String,
        suppressed: crate::reactive::Signal<bool>,
        done: impl FnOnce(Option<usize>, Option<ActionRole>) + 'static,
    ) {
        if self.props.behavior != AlertBehavior::Block {
            warn_behavior(&self.props);
        }
        let actions = if self.props.actions.is_empty() {
            vec![AlertAction::default("OK")]
        } else {
            self.props.actions.clone()
        };
        let roles = normalise(&actions);
        // The checkbox's signal lives in the dialog's scope and goes with
        // it; the state it last held outlives it here.
        let checked = Rc::new(std::cell::Cell::new(suppressed.get_untracked()));
        let message = self.props.message.clone();
        let state = checked.clone();
        let content = move || {
            let mut column = crate::view::Column::new().gap(Space::Related);
            if let Some(message) = &message {
                column = column.child(Text::new(message.clone()).wrap());
            }
            let local = crate::reactive::signal(state.get());
            #[cfg(test)]
            LAST_SUPPRESSION.with(|l| l.set(Some(local)));
            let state = state.clone();
            column.child(
                crate::view::Checkbox::new(title.clone())
                    .bind(local)
                    .on_toggle(move |v| state.set(v)),
            )
        };
        let done = RefCell::new(Some(done));
        let mut dialog = Dialog::new(self.props.title.clone(), content).on_action(move |index| {
            suppressed.set(checked.get());
            if let Some(done) = done.borrow_mut().take() {
                done(index, index.map(|i| roles[i]));
            }
        });
        for action in actions {
            dialog = dialog.action(action);
        }
        dialog.open(true);
    }
}

/// Warn, in debug builds, that an alert with a suppression checkbox blocks
/// just its window, not what it asked for.
fn warn_behavior(props: &AlertProps) {
    if cfg!(debug_assertions) {
        #[cfg(test)]
        BEHAVIOR_WARNINGS.with(|w| w.set(w.get() + 1));
        eprintln!(
            "aluminium: the alert {:?} has a suppression checkbox, so it blocks just its window \
             for now; `AlertBehavior::{:?}` is not honoured",
            props.title, props.behavior
        );
    }
}

#[cfg(test)]
thread_local! {
    /// How often `warn_behavior` warned on this thread.
    pub(crate) static BEHAVIOR_WARNINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };

    /// The signal of the suppression checkbox last built, for the test
    /// that it is disposed with its dialog.
    pub(crate) static LAST_SUPPRESSION: std::cell::Cell<Option<crate::reactive::Signal<bool>>> =
        const { std::cell::Cell::new(None) };
}

// ---------------------------------------------------------------------------
// Dialog

/// The props of a [`Dialog`].
#[derive(Clone, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub struct DialogProps {
    pub title: String,
    /// In declaration order; the idiom decides the display order.
    pub actions: Vec<AlertAction>,
    /// What dismisses it besides its buttons and the app.
    pub dismissal: Dismissal,
    /// What the window's toolbar does meanwhile.
    pub toolbar: ModalToolbar,
}

/// A dialog with custom content and actions by role, in the window's
/// overlay layer above a scrim: a sheet-like panel on macOS, an in-window
/// dialog on Windows, an `AdwDialog`-like panel on GNOME.
///
/// The actions are ordered as an [`Alert`]'s ([`alert_order`]). The
/// default action is the window's default button (Return), the cancel
/// action its cancel button (Escape, and a click outside the panel, unless
/// [`Dialog::dismissal`] says otherwise).
/// Choosing any action closes the dialog. On Windows the buttons share the
/// row's width equally.
///
/// ```no_run
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::shell::{AlertAction, Dialog};
/// let name = signal(String::new());
/// let handle = Dialog::new("Rename", move || TextInput::new().bind(name))
///     .action(AlertAction::default("Rename"))
///     .action(AlertAction::cancel())
///     .on_action(|i| { /* 0: Rename, 1: Cancel */ })
///     .show();
/// # let _ = handle;
/// ```
#[derive(Clone)]
pub struct Dialog {
    pub props: DialogProps,
    /// The `content` slot.
    pub content: Slot,
    /// The `action` event: the chosen action's index in
    /// [`DialogProps::actions`] (`None`: dismissed without one, by a click
    /// outside or Escape with no cancel action).
    pub on_action: Option<Rc<dyn Fn(Option<usize>)>>,
}

/// A shown [`Dialog`].
#[derive(Clone)]
pub struct DialogHandle(OverlayHandle);

impl DialogHandle {
    /// Close the dialog without an action.
    pub fn close(&self) {
        self.0.close();
    }

    pub fn is_open(&self) -> bool {
        self.0.is_open()
    }
}

impl Dialog {
    pub fn new<V: Into<View>>(title: impl Into<String>, content: impl Fn() -> V + 'static) -> Self {
        Self {
            props: DialogProps {
                title: title.into(),
                actions: Vec::new(),
                dismissal: Dismissal::default(),
                toolbar: ModalToolbar::default(),
            },
            content: crate::components::content::slot(content),
            on_action: None,
        }
    }

    /// Append an action.
    pub fn action(mut self, action: AlertAction) -> Self {
        self.props.actions.push(action);
        self
    }

    /// What dismisses it besides its buttons and the app: a click outside
    /// and Escape by default, which choose the cancel action. With
    /// [`Dismissal::Explicit`] the cancel button loses Escape.
    pub fn dismissal(mut self, dismissal: Dismissal) -> Self {
        self.props.dismissal = dismissal;
        self
    }

    /// What the window's toolbar does while the dialog is shown. By default
    /// nothing in it reacts, as behind a dialog of the system's own. With
    /// [`ModalToolbar::Active`] its buttons and menus work.
    pub fn toolbar(mut self, toolbar: ModalToolbar) -> Self {
        self.props.toolbar = toolbar;
        self
    }

    pub fn on_action(mut self, f: impl Fn(Option<usize>) + 'static) -> Self {
        self.on_action = Some(Rc::new(f));
        self
    }

    /// Show the dialog on the current window's overlay layer. Call it while
    /// building a window or handling one of its events.
    pub fn show(self) -> DialogHandle {
        self.open(false)
    }

    /// [`show`](Dialog::show), or, for an [`Alert`] drawn this way
    /// (`alert`), with an alert's Return: with no default action it chooses
    /// nothing, and reaches nothing beneath.
    fn open(self, alert: bool) -> DialogHandle {
        let Dialog {
            props,
            content,
            on_action,
        } = self;
        if traps_the_user(&props) {
            warn_trap_once();
        }
        let idiom = current_idiom();
        let roles = normalise(&props.actions);
        let order = alert_order(&idiom, &roles);
        // A modal surface sends Return, Escape and key equivalents only to
        // the dialog's buttons, so they keep their keyboard roles. Without
        // one, role surfaces stand in where the backend takes them, and
        // the panel claims the keys while it has focus.
        let modal =
            crate::runtime::with_current_host(|host, _, _| host.capabilities().modal_surfaces)
                .unwrap_or(false);
        let roles_cap = !modal
            && crate::view::chrome::supports(
                |c| c.surface_button_roles,
                "surface_button_roles",
                "Escape cancelling a dialog from any control in it",
            );
        let slot: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
        // Choose action `i` (or none) and close, once.
        let choose: Rc<dyn Fn(Option<usize>)> = {
            let slot = slot.clone();
            Rc::new(move |i| {
                let handle = slot.borrow().clone();
                if let Some(h) = handle {
                    if !h.is_open() {
                        return;
                    }
                    h.close();
                }
                if let Some(f) = &on_action {
                    f(i);
                }
            })
        };
        let cancel = roles.iter().position(|r| *r == ActionRole::Cancel);
        let declared_default = roles.contains(&ActionRole::Default);
        let default = return_action(&roles).filter(|_| declared_default || !alert);
        // With no default action Return goes to the cancel action, whose
        // button keeps Escape: a role surface takes Return where the
        // backend has them (inside the modal surface, or ahead of the
        // content beneath without one), the panel's handler otherwise. An
        // alert's surface takes it and chooses nothing.
        let surface_roles = crate::runtime::with_current_host(|host, _, _| {
            host.capabilities().surface_button_roles
        })
        .unwrap_or(false);
        let return_surface = (default.is_some() || alert)
            && (roles_cap || (modal && surface_roles && !declared_default));
        // Escape's: what no cancel button in a modal surface has.
        let dismissal = props.dismissal;
        let escape_surface =
            roles_cap || (modal && surface_roles && dismissal.escape() && cancel.is_none());
        let toolbar = props.toolbar;
        let title = props.title.clone();
        let focus = crate::runtime::FocusHandle::default();
        let panel_handle = focus.clone();
        // The buttons, by action, and whether the panel itself takes the
        // focus: see `ModalFocus`, below.
        let handles: Vec<_> = roles
            .iter()
            .map(|_| crate::runtime::FocusHandle::default())
            .collect();
        let button_handles = handles.clone();
        let panel_focusable: Rc<Cell<Option<Signal<bool>>>> = Rc::default();
        let panel_signal = panel_focusable.clone();
        // On macOS the panel holds the focus until the user moves it, as
        // `NSAlert`'s does with full keyboard access off. Elsewhere the
        // focus shows, so it starts on a control; the keys the panel's
        // handler claims are the role surfaces' there.
        let on_panel = idiom.platform == Platform::MacOS || !(modal || roles_cap);
        let first_button = default.or_else(|| {
            let harmless = |r: &ActionRole| *r != ActionRole::Destructive;
            order.iter().copied().find(|&i| harmless(&roles[i]))
        });
        let first_button = first_button.filter(|_| !alert || default.is_some());
        let build = move || -> View {
            // Windows' buttons share the row in equal widths.
            let equal = idiom.platform == Platform::Windows;
            let mut buttons = Row::new().gap(Space::Button).justify(if equal {
                Justify::Start
            } else {
                Justify::End
            });
            if equal {
                equal_columns(&mut buttons, order.len());
            }
            for (column, &i) in (0_u16..).zip(&order) {
                let choose = choose.clone();
                // The cancel action's keyboard binding is the scrim's when
                // the backend takes roles on surfaces: it comes before any
                // button of the content beneath.
                let role = match roles[i].button_role() {
                    // Return and Escape are the role surfaces' below.
                    ButtonRole::Default | ButtonRole::Cancel if roles_cap => ButtonRole::Normal,
                    ButtonRole::Cancel if !dismissal.escape() => ButtonRole::Normal,
                    role => role,
                };
                let mut button = Button::new(props.actions[i].title.clone())
                    .role(role)
                    .focus_handle(&button_handles[i])
                    .on_click(move || choose(Some(i)));
                if equal {
                    button.el_mut().style.semantics_mut().cell = Some(GridCell {
                        row: 0,
                        column,
                        span: 1,
                        row_span: 1,
                        justify: None,
                        behind: false,
                    });
                }
                buttons = buttons.child(slot_tagged(button, tags::DIALOG_BUTTON));
            }
            let footer = footer_band(buttons);
            // The panel takes focus as the dialog opens and claims Return
            // and Escape, so the window's default button beneath does not
            // answer them.
            let (choose_return, choose_escape) = (choose.clone(), choose.clone());
            let mut panel = crate::view::overlay::takes_presses(Surface::new());
            let focusable = signal(true);
            panel_signal.set(Some(focusable));
            panel
                .el_mut()
                .push_dynamic(Prop::Focusable, move || focusable.get());
            // No wider than the window: what is in it gives way first (a
            // form stacks, a date field wraps, equal buttons give up their
            // one width).
            panel.el_mut().style.max_width = Dim::Percent(100.0); // all of it
            let panel = slot_tagged(
                crate::components::content::paint_component(
                    panel
                        .focus_handle(&focus)
                        .on_key_press(move |key, modifiers| {
                            if !modifiers.is_empty() {
                                return false;
                            }
                            match key {
                                crate::protocol::Key::Enter if default.is_some() => {
                                    choose_return(default);
                                    true
                                }
                                crate::protocol::Key::Enter => alert,
                                crate::protocol::Key::Escape => {
                                    if dismissal.escape() {
                                        choose_escape(cancel);
                                    }
                                    true
                                }
                                _ => false,
                            }
                        })
                        .padding(Space::Group)
                        .gap(Space::Group)
                        .a11y_label(title.clone())
                        .child(slot_tagged(
                            Text::new(title.clone()).text_style(TextRole::Headline),
                            tags::DIALOG_TITLE,
                        ))
                        .child(crate::components::content::build_slot(&content))
                        .child(footer),
                    |c| c.dialog,
                ),
                tags::DIALOG,
            );
            let choose_outside = choose.clone();
            let mut scrim = Surface::new()
                .background(ColorToken::Scrim)
                .focusable(false)
                .a11y_hidden(true)
                .on_click(move || {
                    if dismissal.outside() {
                        choose_outside(cancel);
                    }
                });
            scrim.el_mut().style = crate::style::Style {
                absolute: Some([Some(0.0); 4]), // pinned on all four edges
                ..crate::style::Style::default()
            };
            // One surface has one action: where the click and the key
            // differ, Escape has a surface of its own.
            let shared = dismissal.outside() == dismissal.escape();
            if escape_surface && shared {
                scrim
                    .el_mut()
                    .push_static_prop(Prop::ButtonRole(ButtonRole::Cancel));
            }
            // Return's binding, from any control in the dialog, ahead of
            // the buttons beneath: a role surface, like the scrim's Escape
            // (without a modal surface only).
            let mut column = Column::new()
                .grow()
                .justify(Justify::Center)
                .align(Align::Center)
                .child(scrim);
            if escape_surface && !shared {
                let choose = choose.clone();
                column = column.child(key_surface(ButtonRole::Cancel, move || choose(cancel)));
            }
            if return_surface {
                let choose_default = choose.clone();
                column = column.child(key_surface(ButtonRole::Default, move || {
                    if default.is_some() {
                        choose_default(default)
                    }
                }));
            }
            column.child(panel).into()
        };
        // An `.autofocus()` in the content, or a handle's request, wins on
        // every platform. Else the first control of the content, else the
        // button Return chooses, else the first that destroys nothing; the
        // panel only when there is nothing of the kind.
        let pick = move |inside: &[crate::protocol::WidgetId]| {
            let buttons: Vec<_> = handles.iter().filter_map(|h| h.widget()).collect();
            let content = inside.iter().find(|w| !buttons.contains(w)).copied();
            content.or_else(|| {
                let first = handles[first_button?].widget();
                first.filter(|w| inside.contains(w))
            })
        };
        let handle = crate::view::overlay::show_modal(
            OverlayPlacement::Fill,
            build,
            modal,
            toolbar,
            ModalFocus {
                pick: Rc::new(pick),
                panel: Some(ModalPanel {
                    handle: panel_handle,
                    focusable: panel_focusable,
                }),
                on_panel,
            },
        );
        *slot.borrow_mut() = Some(handle.clone());
        DialogHandle(handle)
    }
}

/// Lay `buttons` out in `count` columns of one width. A grid rather than
/// buttons growing from a basis of nothing: those would ask the panel for
/// no width, and a dialog with little else in it would be narrower than
/// its buttons. The columns ask for the widest button's width each, so the
/// panel always has room for the row; in a window without that room they
/// give up being equal, then stack ([`GridCollapse::Stack`]).
fn equal_columns(buttons: &mut Row, count: usize) {
    let style = &mut buttons.el_mut().style;
    let grid = style.grid_mut();
    grid.columns = vec![GridColumn::fill(); count];
    grid.collapse = GridCollapse::Stack;
    style.set_row_gap(Space::Button.into());
}

/// A dialog's buttons: on the panel, or, where the theme gives the footer
/// a background (Fluent, R5-W17), in a band across the panel's foot under
/// a separator, its lower corners the panel's.
fn footer_band(buttons: Row) -> View {
    let theme = use_theme();
    let band = crate::reactive::untrack(|| {
        theme.with(|t| {
            t.components
                .dialog_footer
                .rest
                .background
                .is_some()
                .then(|| {
                    let radius = t
                        .components
                        .dialog
                        .rest
                        .radius
                        .map_or(0.0, |r| r.resolve(t));
                    (t.space(Space::Group), radius)
                })
        })
    });
    let Some((inset, radius)) = band else {
        return buttons.into();
    };
    let mut band = crate::components::content::paint_component(
        Surface::new().padding(Space::Group).child(buttons),
        |c| c.dialog_footer,
    )
    .corner_radii(crate::protocol::CornerRadii {
        top_left: 0.0,
        top_right: 0.0,
        bottom_right: radius,
        bottom_left: radius,
    });
    // Out to the panel's edges, past its padding: its top border is the
    // separator, its others on the panel's own.
    let margin = &mut band.el_mut().style.margin;
    margin.left = -inset;
    margin.right = -inset;
    margin.bottom = -inset;
    slot_tagged(band, tags::DIALOG_FOOTER).into()
}

#[cfg(test)]
mod trap_tests {
    use super::*;

    #[test]
    fn only_an_explicit_dialog_without_actions_traps_the_user() {
        let dialog = |dismissal, action: bool| {
            let mut d = Dialog::new("t", || crate::view::Text::new("x")).dismissal(dismissal);
            if action {
                d = d.action(AlertAction::cancel());
            }
            d.props
        };
        assert!(traps_the_user(&dialog(Dismissal::Explicit, false)));
        assert!(!traps_the_user(&dialog(Dismissal::Explicit, true)));
        assert!(!traps_the_user(&dialog(Dismissal::EscapeOnly, false)));
        assert!(!traps_the_user(&dialog(Dismissal::OutsideOrEscape, false)));
    }
}
