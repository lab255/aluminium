//! A page's `alert`, `confirm` and `prompt` as a `UIAlertController` over the
//! web view's window. What they show, when a page may open another and the
//! answers are `aluminium-apple-web`'s ([`ScriptDialog`]); here are the order
//! they come in, one at a time in a window, and every way one can go.
//!
//! A dialog leaves the queue before it is answered or taken down, and leaving
//! it unanswered cancels it. So the page always gets one answer, also when
//! its view, its window or the scene goes first. UIKit can take one down
//! without a word, with a controller below it such as WebKit's file menu: while
//! there are dialogs, a timer looks for those that are gone.

use super::*;
use aluminium_apple_web::{CommitOrigin, PageOrigin, ScriptDialog};
use objc2_foundation::{NSComparisonResult, NSDictionary, NSRunLoop, NSTimer};
use objc2_ui_kit::{
    NSFontAttributeName, NSStringDrawing, NSStringDrawingOptions, NSStringNSExtendedStringDrawing,
    UIAlertAction, UIAlertActionStyle, UIAlertController, UIAlertControllerStyle,
    UIContentSizeCategoryCompareToCategory, UIContentSizeCategoryLarge, UIFontTextStyle,
    UIFontTextStyleHeadline, UIFontTextStyleSubheadline, UITraitCollection,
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
    alert: RefCell<Option<Retained<UIAlertController>>>,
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
    pub(super) fn alert(&self) -> Option<Retained<UIAlertController>> {
        self.alert.borrow().clone()
    }

    /// The last lines above a `prompt`'s field, for an alert with `traits`: the
    /// origin on at most `most`, below two words.
    fn origin_line(&self, most: usize, traits: &UITraitCollection) -> String {
        // SAFETY: a constant of UIKit's.
        let style = unsafe { UIFontTextStyleSubheadline };
        let origin = who_asks(self.dialog.origin(), most, style, traits);
        format!("Asked by\n{origin}")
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
        let Some(alert) = self.alert() else {
            return false;
        };
        let up = alert.presentingViewController().is_some()
            && (alert.isBeingPresented()
                || alert
                    .viewIfLoaded()
                    .is_some_and(|view| view.window().is_some()));
        self.gone.replace(!up) && !up
    }

    /// The alert, for a window `height` points high with `traits`.
    fn build(
        self: &Rc<Self>,
        height: f64,
        traits: &UITraitCollection,
        mtm: MainThreadMarker,
    ) -> Retained<UIAlertController> {
        // Under half of a low window is left above the keyboard, and most of
        // that is the field's and the buttons'.
        let default_size = (height < LOW).then(|| {
            // SAFETY: a constant of UIKit's, and a plain getter.
            let (default, size) = unsafe {
                (
                    UIContentSizeCategoryLarge,
                    traits.preferredContentSizeCategory(),
                )
            };
            let larger = UIContentSizeCategoryCompareToCategory(&size, default)
                == NSComparisonResult::Descending;
            larger.then(|| {
                UITraitCollection::traitCollectionWithPreferredContentSizeCategory(default)
            })
        });
        let default_size = default_size.flatten();
        let traits = default_size.as_deref().unwrap_or(traits);
        let most = if height < LOWER { 1 } else { LINES };
        let (mut message, _) = self.dialog.message();
        let default = self.dialog.default_text();
        if let Some((_, Some(note))) = &default {
            message.push('\n');
            message.push_str(note);
        }
        if default.is_some() {
            // The title scrolls away with a long message, up to the field that
            // has the focus. Next to the field is who gets the text.
            message.push_str("\n\n");
            message.push_str(&self.origin_line(most, traits));
        }
        // SAFETY: a constant of UIKit's.
        let style = unsafe { UIFontTextStyleHeadline };
        let title = who_asks(self.dialog.origin(), LINES, style, traits);
        // UIKit scrolls a message that is too long for the screen.
        let alert = UIAlertController::alertControllerWithTitle_message_preferredStyle(
            Some(&NSString::from_str(&title)),
            Some(&NSString::from_str(&message)),
            UIAlertControllerStyle::Alert,
            mtm,
        );
        if default_size.is_some() {
            // SAFETY: UIKit's methods, from iOS 17 on, and a constant.
            unsafe {
                let own: Retained<AnyObject> = msg_send![&alert, traitOverrides];
                let _: () =
                    msg_send![&own, setPreferredContentSizeCategory: UIContentSizeCategoryLarge];
            }
        }
        if let Some((text, read_only)) = default {
            let configure = RcBlock::new(move |field: NonNull<UITextField>| {
                // SAFETY: UIKit passes the new field, on the main thread.
                let field = unsafe { field.as_ref() };
                field.setText(Some(&NSString::from_str(&text)));
                field.setEnabled(read_only.is_none());
            });
            alert.addTextFieldWithConfigurationHandler(Some(&configure));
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
        alert
    }
}

/// The space for a line of an alert, in the narrowest one UIKit makes.
const LINE: f64 = 230.0;

/// The most lines a dialog takes to say who asks, in either place.
const LINES: usize = 4;

/// Windows less high than this show dialogs in the default text size at most:
/// larger, the origin would not fit between the keyboard and the window's top.
const LOW: f64 = 600.0;

/// And those less high than this, such as a phone's on its side, have space for
/// one line of the origin above the field.
const LOWER: f64 = 450.0;

/// `origin` on `most` lines, if it can be, of at most [`LINE`] points in the
/// font `style` has among `traits`.
fn who_asks(
    origin: &PageOrigin,
    most: usize,
    style: &UIFontTextStyle,
    traits: &UITraitCollection,
) -> String {
    let font = UIFont::preferredFontForTextStyle_compatibleWithTraitCollection(style, Some(traits));
    // SAFETY: a constant of UIKit's; its value in the attributes is a font.
    let attributes =
        unsafe { NSDictionary::from_slices(&[NSFontAttributeName], &[&*font as &AnyObject]) };
    origin.lines(most, |line| {
        // SAFETY: the attributes are of the type their names ask for.
        let size = unsafe { NSString::from_str(line).sizeWithAttributes(Some(&attributes)) };
        size.width <= LINE
    })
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

/// Take `alert` down. While it is still arriving UIKit would refuse: then the
/// end of its presentation does it.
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
            alert: RefCell::new(None),
        }));
        self.show_page_dialogs();
    }

    /// Whether something is presented over `window`: a page's dialog, or a
    /// picker of WebKit's. The keyboard is then not the window's.
    pub(super) fn is_covered(&self, window: WindowId) -> bool {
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
            .find(|d| d.window == window && d.alert.borrow().is_some())
            .cloned()
    }

    /// Cancel the dialogs UIKit took down, and present the first one of every
    /// window that shows none.
    fn show_page_dialogs(self: &Rc<Self>) {
        self.cancel_page_dialogs_where(None, PageDialog::is_lost);
        let mut windows = Vec::new();
        let first: Vec<_> = self
            .page_dialogs
            .borrow()
            .iter()
            .filter(|d| {
                let first = !windows.contains(&d.window);
                windows.push(d.window);
                first && d.alert.borrow().is_none()
            })
            .cloned()
            .collect();
        for dialog in first {
            if self.show_page_dialog(&dialog) {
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

    /// Look at the queue again soon, if it is not empty.
    fn watch_page_dialogs(&self) {
        if self.page_dialogs.borrow().is_empty() || self.page_dialogs_due.replace(true) {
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
                .map(|entry| (entry.controller.clone(), entry.window.bounds().size.height))
        };
        let Some((controller, height)) = controller else {
            return false;
        };
        let mut top: Retained<UIViewController> = Retained::into_super(controller);
        while let Some(over) = top.presentedViewController() {
            top = over;
        }
        if top.isBeingDismissed() || top.isBeingPresented() {
            return false;
        }
        let alert = dialog.build(height, &top.traitCollection(), self.mtm);
        let shown = {
            let (dialog, alert) = (Rc::downgrade(dialog), alert.clone());
            RcBlock::new(move || {
                // It went while it was arriving.
                if dialog.upgrade().is_none_or(|d| d.alert().is_none()) {
                    dismiss(&alert, true);
                }
            })
        };
        // The keys are the dialog's from here on.
        self.repeat.take();
        top.presentViewController_animated_completion(&alert, true, Some(&shown));
        if alert.presentingViewController().is_none() {
            return false;
        }
        dialog.dialog.set_shown();
        dialog.alert.replace(Some(alert));
        self.lay_out(dialog.window);
        true
    }

    /// The user pressed one of `dialog`'s buttons; UIKit takes it down.
    pub(super) fn choose(self: &Rc<Self>, dialog: &Rc<PageDialog>, choice: Choice) {
        self.page_dialogs
            .borrow_mut()
            .retain(|d| !Rc::ptr_eq(d, dialog));
        let field = dialog
            .alert
            .take()
            .and_then(|alert| alert.textFields())
            .and_then(|fields| fields.firstObject());
        match choice {
            Choice::Accept => {
                let text = field.map(|field| field.text().unwrap_or_default());
                dialog.dialog.answer(true, text.as_deref());
            }
            Choice::Cancel => dialog.dialog.cancel(),
            Choice::Mute => {
                dialog.dialog.mute();
                dialog.dialog.cancel();
            }
        }
        self.lay_out(dialog.window);
        self.show_page_dialogs();
    }

    /// Web view `view` shows another page (`page` says whose), lost its
    /// process, or is going (`None`).
    pub(super) fn cancel_page_dialogs(&self, view: WidgetId, page: Option<CommitOrigin>) {
        self.cancel_page_dialogs_where(page, |d| d.view == view);
    }

    /// `window` is closing.
    pub(super) fn cancel_page_dialogs_in(&self, window: WindowId) {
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
            if let Some(alert) = dialog.alert.take() {
                // With the view, there may soon be nothing to animate over.
                dismiss(&alert, page.is_some());
            }
            self.lay_out(dialog.window);
        }
        // Not at once: a batch may be on its way.
        self.watch_page_dialogs();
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
