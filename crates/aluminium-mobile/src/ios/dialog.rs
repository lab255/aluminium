//! A page's `alert` and `confirm` as a `UIAlertController` over the web view's
//! window, and its `prompt` as a view of ours ([`PromptView`]). What they
//! show, when a page may open another and the answers are
//! `aluminium-apple-web`'s ([`ScriptDialog`]); here are the order they come in,
//! one at a time in a window, and every way one can go.
//!
//! A dialog leaves the queue before it is answered or taken down, and leaving
//! it unanswered cancels it. So the page always gets one answer, also when
//! its view, its window or the scene goes first. UIKit can take an alert down
//! without a word, with a controller below it such as WebKit's file menu: while
//! there are dialogs, a timer looks for those that are gone.

use super::prompt::PromptView;
use super::*;
use aluminium_apple_web::{CommitOrigin, PageOrigin, ScriptDialog};
use objc2_foundation::{NSComparisonResult, NSDictionary, NSRunLoop, NSTimer};
use objc2_ui_kit::{
    NSFontAttributeName, NSStringDrawing, NSStringDrawingOptions, NSStringNSExtendedStringDrawing,
    UIAlertAction, UIAlertActionStyle, UIAlertController, UIAlertControllerStyle,
    UIContentSizeCategory, UIContentSizeCategoryCompareToCategory, UIContentSizeCategoryLarge,
    UIFontTextStyleHeadline, UITraitCollection,
};
use std::time::{Duration, Instant};

/// How long UIKit may refuse a dialog whose turn it is, such as while another
/// one is going, before it is cancelled.
const PATIENCE: Duration = Duration::from_secs(5);

/// How often the queue is looked at while it is not empty, in seconds.
const PACE: f64 = 0.1;

/// One request of a page, waiting or on screen.
pub(super) struct PageDialog {
    view: WidgetId,
    window: WindowId,
    dialog: ScriptDialog,
    /// When UIKit first refused it.
    refused: Cell<Option<Instant>>,
    /// It was off the screen at the last look.
    gone: Cell<bool>,
    /// Set once it is on screen.
    shown: RefCell<Option<Shown>>,
}

/// A dialog on screen.
#[derive(Clone)]
pub(super) enum Shown {
    /// An `alert` or a `confirm`.
    Alert(Retained<UIAlertController>),
    Prompt(Retained<PromptView>),
}

impl Shown {
    pub(super) fn view(&self) -> Option<Retained<UIView>> {
        match self {
            Self::Alert(alert) => alert.viewIfLoaded(),
            Self::Prompt(prompt) => Some(Retained::into_super(prompt.clone())),
        }
    }

    pub(super) fn prompt(&self) -> Option<&PromptView> {
        match self {
            Self::Alert(_) => None,
            Self::Prompt(prompt) => Some(prompt),
        }
    }

    pub(super) fn is_arriving(&self) -> bool {
        match self {
            Self::Alert(alert) => alert.isBeingPresented(),
            Self::Prompt(prompt) => !prompt.has_arrived(),
        }
    }

    /// Take it down. While an alert is still arriving UIKit would refuse: then
    /// the end of its presentation does it.
    fn dismiss(&self, animated: bool) {
        match self {
            Self::Alert(alert) => dismiss(alert, animated),
            Self::Prompt(prompt) => prompt.leave(animated),
        }
    }
}

/// The buttons of a dialog.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Choice {
    Accept,
    Cancel,
    /// Cancel, and show no more of the page's dialogs.
    Mute,
}

impl PageDialog {
    pub(super) fn shown(&self) -> Option<Shown> {
        self.shown.borrow().clone()
    }

    /// Whether `prompt` is this one, still without an answer.
    pub(super) fn shows(&self, prompt: &PromptView) -> bool {
        let shown = self.shown.borrow();
        let shown = shown.as_ref().and_then(Shown::prompt);
        shown.is_some_and(|shown| std::ptr::eq(shown, prompt))
    }

    pub(super) fn window(&self) -> WindowId {
        self.window
    }

    /// Who asks.
    pub(super) fn origin(&self) -> &PageOrigin {
        self.dialog.origin()
    }

    /// The buttons in the order they are added.
    pub(super) fn choices(&self) -> Vec<(Choice, &'static str)> {
        let mut choices = vec![(Choice::Accept, "OK")];
        if self.dialog.cancellable() {
            choices.push((Choice::Cancel, "Cancel"));
        }
        if let Some(offer) = self.dialog.mute_offer() {
            choices.push((Choice::Mute, offer));
        }
        choices
    }

    /// Whether UIKit took it down without a choice. A pressed button is
    /// handled once the alert is off the screen, so the first look is not
    /// enough.
    fn is_lost(&self) -> bool {
        let Some(Shown::Alert(alert)) = self.shown() else {
            // Nothing else takes a `prompt` down.
            return false;
        };
        let up = alert.presentingViewController().is_some()
            && (alert.isBeingPresented()
                || alert
                    .viewIfLoaded()
                    .is_some_and(|view| view.window().is_some()));
        self.gone.replace(!up) && !up
    }

    /// The dialog, for a window `height` points high with `traits`.
    fn build(
        self: &Rc<Self>,
        height: f64,
        traits: &UITraitCollection,
        mtm: MainThreadMarker,
    ) -> Shown {
        let (mut message, _) = self.dialog.message_on(MESSAGE_LINES);
        if let Some((default, read_only)) = self.dialog.default_text() {
            if let Some(note) = &read_only {
                message.push('\n');
                message.push_str(note);
            }
            let editable = read_only.is_none();
            return Shown::Prompt(PromptView::new(self, message, &default, editable, mtm));
        }
        // SAFETY: a constant of UIKit's.
        let default = unsafe { UIContentSizeCategoryLarge };
        let most = (height < LOW).then_some(default);
        // SAFETY: a constant of UIKit's.
        let style = unsafe { UIFontTextStyleHeadline };
        let font = UIFont::preferredFontForTextStyle_compatibleWithTraitCollection(
            style,
            Some(&at_most(traits, most)),
        );
        let title = title_for(self.origin(), LINES, LINE, &font);
        // UIKit scrolls a message that is too long for the screen.
        let alert = UIAlertController::alertControllerWithTitle_message_preferredStyle(
            Some(&NSString::from_str(&title)),
            Some(&NSString::from_str(&message)),
            UIAlertControllerStyle::Alert,
            mtm,
        );
        if most.is_some_and(|most| is_larger(traits, most)) {
            // SAFETY: UIKit's methods, from iOS 17 on, and a constant.
            unsafe {
                let own: Retained<AnyObject> = msg_send![&alert, traitOverrides];
                let _: () = msg_send![&own, setPreferredContentSizeCategory: default];
            }
        }
        for (choice, title) in self.choices() {
            // Weak: the alert keeps its handlers, and the dialog the alert.
            let dialog = Rc::downgrade(self);
            let chosen = RcBlock::new(move |_: NonNull<UIAlertAction>| {
                if let (Some(state), Some(dialog)) = (RUNNING.get(), dialog.upgrade()) {
                    state.choose(&dialog, choice);
                }
            });
            // Escape on a hardware keyboard presses the Cancel button. An
            // `alert` has no other than OK.
            let cancels = match choice {
                Choice::Accept => !self.dialog.cancellable(),
                Choice::Cancel => true,
                Choice::Mute => false,
            };
            let action = UIAlertAction::actionWithTitle_style_handler(
                Some(&NSString::from_str(title)),
                if cancels {
                    UIAlertActionStyle::Cancel
                } else {
                    UIAlertActionStyle::Default
                },
                Some(&chosen),
                mtm,
            );
            alert.addAction(&action);
            if choice == Choice::Accept {
                // And Return this one.
                alert.setPreferredAction(Some(&action));
            }
        }
        Shown::Alert(alert)
    }
}

/// The space for a line of an alert, in the narrowest one UIKit makes.
const LINE: f64 = 230.0;

/// The most of a page's own lines a dialog shows; long ones wrap to more.
const MESSAGE_LINES: usize = 40;

/// The most lines a dialog takes to say who asks.
pub(super) const LINES: usize = 4;

/// Windows less high than this show alerts in the default text size at most.
const LOW: f64 = 600.0;

/// Whether the text of `traits` is larger than `size`.
pub(super) fn is_larger(traits: &UITraitCollection, size: &UIContentSizeCategory) -> bool {
    // SAFETY: a plain getter.
    let has = unsafe { traits.preferredContentSizeCategory() };
    UIContentSizeCategoryCompareToCategory(&has, size) == NSComparisonResult::Descending
}

/// What decides about fonts: `traits`, or `most` if their text is larger.
pub(super) fn at_most(
    traits: &UITraitCollection,
    most: Option<&UIContentSizeCategory>,
) -> Retained<UITraitCollection> {
    match most.filter(|most| is_larger(traits, most)) {
        Some(most) => UITraitCollection::traitCollectionWithPreferredContentSizeCategory(most),
        None => Retained::from(traits),
    }
}

/// `origin` on `most` lines, if it can be, of at most `width` points in `font`.
pub(super) fn title_for(origin: &PageOrigin, most: usize, width: f64, font: &UIFont) -> String {
    origin.lines(most, |line| width_of(line, font) <= width)
}

/// The width of `text` in `font` on one line.
pub(super) fn width_of(text: &str, font: &UIFont) -> f64 {
    // SAFETY: a constant of UIKit's; its value in the attributes is a font.
    let attributes =
        unsafe { NSDictionary::from_slices(&[NSFontAttributeName], &[font as &AnyObject]) };
    // SAFETY: the attributes are of the type their names ask for.
    unsafe { NSString::from_str(text).sizeWithAttributes(Some(&attributes)) }.width
}

/// The height of `text` in `font` on lines `width` points wide.
pub(super) fn height_of(text: &str, font: &UIFont, width: f64) -> f64 {
    // SAFETY: a constant of UIKit's; its value in the attributes is a font.
    let attributes =
        unsafe { NSDictionary::from_slices(&[NSFontAttributeName], &[font as &AnyObject]) };
    // SAFETY: the attributes are of the type their names ask for.
    let place = unsafe {
        NSString::from_str(text).boundingRectWithSize_options_attributes_context(
            CGSize::new(width, f64::MAX),
            NSStringDrawingOptions::UsesLineFragmentOrigin,
            Some(&attributes),
            None,
        )
    };
    place.size.height
}

fn dismiss(alert: &UIAlertController, animated: bool) {
    if alert.isBeingPresented() {
        return;
    }
    if let Some(presenter) = alert.presentingViewController() {
        presenter.dismissViewControllerAnimated_completion(animated, None);
    }
}

impl Shared {
    /// Show what a page of `view` asks. With no window on a scene, or with
    /// the page's dialogs stopped, `dialog` is dropped, which cancels it.
    pub(super) fn present_page_dialog(self: &Rc<Self>, view: WidgetId, dialog: ScriptDialog) {
        let native = self
            .widgets
            .borrow()
            .get(&view.0)
            .and_then(|entry| entry.native.view().window());
        let window = native.and_then(|native| self.window_id(&native));
        let Some(window) = window.filter(|_| self.scene.borrow().is_some()) else {
            return;
        };
        if !dialog.admit() {
            return;
        }
        self.page_dialogs.borrow_mut().push(Rc::new(PageDialog {
            view,
            window,
            dialog,
            refused: Cell::new(None),
            gone: Cell::new(false),
            shown: RefCell::new(None),
        }));
        self.show_page_dialogs();
    }

    /// The `prompt` on screen in `window`.
    pub(super) fn prompt_in(&self, window: WindowId) -> Option<Retained<PromptView>> {
        match self.page_dialog_up(window)?.shown()? {
            Shown::Prompt(prompt) => Some(prompt),
            Shown::Alert(_) => None,
        }
    }

    /// Whether something is over all of `window`: a page's dialog, or a picker
    /// of WebKit's. The keyboard is then not the window's.
    pub(super) fn is_covered(&self, window: WindowId) -> bool {
        if self.prompt_in(window).is_some() {
            return true;
        }
        let controller = self
            .windows
            .borrow()
            .get(&window.0)
            .map(|entry| entry.controller.clone());
        controller
            .and_then(|controller| controller.presentedViewController())
            .is_some_and(|presented| !presented.isBeingDismissed())
    }

    /// The dialog on screen in `window`.
    pub(super) fn page_dialog_up(&self, window: WindowId) -> Option<Rc<PageDialog>> {
        let dialogs = self.page_dialogs.borrow();
        dialogs
            .iter()
            .find(|d| d.window == window && d.shown.borrow().is_some())
            .cloned()
    }

    /// Cancel the dialogs UIKit took down, and present the first one of every
    /// window that shows none.
    fn show_page_dialogs(self: &Rc<Self>) {
        self.give_all_focus_back();
        self.cancel_page_dialogs_where(None, PageDialog::is_lost);
        // Something may have come over a `prompt`, or taken the focus behind it.
        let prompts: Vec<_> = {
            let dialogs = self.page_dialogs.borrow();
            dialogs.iter().filter_map(|d| d.shown()).collect()
        };
        for prompt in prompts.iter().filter_map(Shown::prompt) {
            prompt.look();
        }
        let mut windows = Vec::new();
        let first: Vec<_> = self
            .page_dialogs
            .borrow()
            .iter()
            .filter(|d| {
                let first = !windows.contains(&d.window);
                windows.push(d.window);
                first && d.shown.borrow().is_none()
            })
            .cloned()
            .collect();
        for dialog in first {
            // One before it may have ended its page.
            if !self.has_page_dialog(&dialog) || self.show_page_dialog(&dialog) {
                continue;
            }
            let refused = dialog.refused.get().unwrap_or_else(Instant::now);
            dialog.refused.set(Some(refused));
            if refused.elapsed() > PATIENCE {
                // Nowhere to show it.
                self.page_dialogs
                    .borrow_mut()
                    .retain(|d| !Rc::ptr_eq(d, &dialog));
            }
        }
        self.watch_page_dialogs();
    }

    fn has_page_dialog(&self, dialog: &Rc<PageDialog>) -> bool {
        let dialogs = self.page_dialogs.borrow();
        dialogs.iter().any(|d| Rc::ptr_eq(d, dialog))
    }

    /// Look at the queue again soon, if it is not empty.
    fn watch_page_dialogs(&self) {
        if (self.page_dialogs.borrow().is_empty() && !self.focus_waits())
            || self.page_dialogs_due.replace(true)
        {
            return;
        }
        let show = RcBlock::new(|_: NonNull<NSTimer>| {
            if let Some(state) = RUNNING.get() {
                state.page_dialogs_due.set(false);
                state.show_page_dialogs();
            }
        });
        // SAFETY: the timer copies the block and runs it on the main run loop.
        unsafe {
            let timer = NSTimer::timerWithTimeInterval_repeats_block(PACE, false, &show);
            NSRunLoop::mainRunLoop()
                .addTimer_forMode(&timer, objc2_foundation::NSRunLoopCommonModes);
        }
    }

    /// False if UIKit takes no presentation now.
    fn show_page_dialog(&self, dialog: &Rc<PageDialog>) -> bool {
        let controller = {
            let windows = self.windows.borrow();
            let entry = windows.get(&dialog.window.0);
            entry
                .filter(|entry| entry.shown.get())
                .map(|entry| (entry.controller.clone(), entry.window.clone()))
        };
        let Some((controller, window)) = controller else {
            return false;
        };
        let mut top: Retained<UIViewController> = Retained::into_super(controller);
        while let Some(over) = top.presentedViewController() {
            top = over;
        }
        if top.isBeingDismissed() || top.isBeingPresented() {
            return false;
        }
        let height = window.bounds().size.height;
        let shown = dialog.build(height, &top.traitCollection(), self.mtm);
        // The keys are the dialog's from here on.
        self.repeat.take();
        match &shown {
            Shown::Alert(alert) => {
                let arrived = {
                    let (dialog, alert) = (Rc::downgrade(dialog), alert.clone());
                    RcBlock::new(move || {
                        // It went while it was arriving.
                        if dialog.upgrade().is_none_or(|d| d.shown.borrow().is_none()) {
                            dismiss(&alert, true);
                        }
                    })
                };
                top.presentViewController_animated_completion(alert, true, Some(&arrived));
                if alert.presentingViewController().is_none() {
                    return false;
                }
            }
            Shown::Prompt(prompt) => prompt.show(&window),
        }
        if !self.has_page_dialog(dialog) {
            // It took the focus from a field, which told the app what the user
            // had typed, and the app ended the page for that.
            shown.dismiss(false);
            self.give_focus_back(dialog.window);
            return true;
        }
        dialog.dialog.set_shown();
        dialog.shown.replace(Some(shown));
        self.lay_out(dialog.window);
        true
    }

    /// The user pressed one of `dialog`'s buttons, which takes it down.
    pub(super) fn choose(self: &Rc<Self>, dialog: &Rc<PageDialog>, choice: Choice) {
        self.page_dialogs
            .borrow_mut()
            .retain(|d| !Rc::ptr_eq(d, dialog));
        let shown = dialog.shown.take();
        let prompt = shown.as_ref().and_then(Shown::prompt);
        match choice {
            Choice::Accept => {
                let text = prompt.map(|prompt| prompt.field().text().unwrap_or_default());
                dialog.dialog.answer(true, text.as_deref());
            }
            Choice::Cancel => dialog.dialog.cancel(),
            Choice::Mute => {
                dialog.dialog.mute();
                dialog.dialog.cancel();
            }
        }
        if let Some(prompt) = prompt {
            prompt.leave(true);
        }
        self.lay_out(dialog.window);
        self.show_page_dialogs();
        // Unless the next one has it now.
        self.give_focus_back(dialog.window);
        self.watch_page_dialogs();
    }

    /// Web view `view` shows another page (`page` says whose), lost its
    /// process, or is going (`None`).
    pub(super) fn cancel_page_dialogs(&self, view: WidgetId, page: Option<CommitOrigin>) {
        self.cancel_page_dialogs_where(page, |d| d.view == view);
    }

    /// `window` is closing.
    pub(super) fn cancel_page_dialogs_in(&self, window: WindowId) {
        self.forget_window_focus(window);
        self.cancel_page_dialogs_where(None, |d| d.window == window);
    }

    /// The scene is going, and with it every window's place on the screen.
    pub(super) fn cancel_all_page_dialogs(&self) {
        self.cancel_page_dialogs_where(None, |_| true);
    }

    fn cancel_page_dialogs_where(
        &self,
        page: Option<CommitOrigin>,
        which: impl Fn(&PageDialog) -> bool,
    ) {
        let (gone, kept): (Vec<_>, Vec<_>) = self
            .page_dialogs
            .take()
            .into_iter()
            .partition(|dialog| which(dialog));
        self.page_dialogs.replace(kept);
        if gone.is_empty() {
            return;
        }
        for dialog in gone {
            match page {
                Some(origin) => dialog.dialog.page_left(origin),
                None => dialog.dialog.cancel(),
            }
            if let Some(shown) = dialog.shown.take() {
                // With the view, there may soon be nothing to animate over.
                shown.dismiss(page.is_some());
            }
            self.lay_out(dialog.window);
            self.give_focus_back(dialog.window);
        }
        // Not at once: a batch may be on its way.
        self.watch_page_dialogs();
    }

    /// The keyboard has moved: a `prompt` of a page makes room for it. UIKit
    /// does so for its own dialogs.
    pub(super) fn move_page_dialog(&self, window: WindowId) {
        let Some(prompt) = self.prompt_in(window) else {
            return;
        };
        prompt.setNeedsLayout();
        // One that is still coming goes to its place at once.
        if prompt.has_arrived() {
            let lay_out = RcBlock::new(move || prompt.layoutIfNeeded());
            UIView::animateWithDuration_animations(0.25, &lay_out, self.mtm);
        }
    }

    /// The keyboard has become the window's, or is no longer.
    fn lay_out(&self, window: WindowId) {
        let windows = self.windows.borrow();
        let view = windows
            .get(&window.0)
            .and_then(|entry| entry.controller.view());
        if let Some(view) = view {
            view.setNeedsLayout();
        }
    }
}
