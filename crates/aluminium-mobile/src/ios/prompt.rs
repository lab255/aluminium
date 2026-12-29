//! A page's `prompt`: a dialog like UIKit's, but a view of ours, which decides
//! what stays in sight and when an answer counts.
//!
//! It lies over everything in the window of the page that asks. It is not
//! presented, as UIKit's dialogs are: that would take the keyboard from another
//! window the user types in. So it does itself what a presentation does. No
//! touch gets past it, a screen reader stays in it, and so does the focus of
//! the window: see [`kept_focus`].
//!
//! Who asks is always there, then at least a line of the message, then the
//! field and the buttons, on what the keyboard leaves of the window: see
//! [`PromptView::lay_out`].
//!
//! A page asks when it likes, also while the user types elsewhere. So nothing
//! typed or pressed counts before the user has had the time to see the dialog:
//! see [`PromptView::is_ready`].

use super::dialog::{
    at_most, height_of, is_larger, title_for, width_of, Choice, PageDialog, LINES,
};
use super::web_view::holds_focus;
use super::*;
use crate::rules::beside_keyboard;
use objc2::runtime::{AnyClass, Bool};
use objc2::{AnyThread, Message};
use objc2_foundation::{NSAttributedString, NSDictionary, NSNotificationCenter, NSRange};
use objc2_ui_kit::*;
use std::time::{Duration, Instant};

/// What XCUITest finds the dialog by.
const IDENTIFIER: &str = "page-prompt";

/// How long the dialog must have been on screen, all of it and with nothing
/// over it, in the app in use, before it takes anything; and how long the keys
/// must have been quiet, since those that were meant for something else can
/// still be coming.
const DELAY: Duration = Duration::from_millis(500);

/// How long it takes to come and to go, in seconds.
const FADE: f64 = 0.2;

/// Beside a button's title, and above and below it.
const BUTTON_INSETS: (f64, f64) = (12.0, 7.0);

/// Beside the text in the field.
const FIELD_INSET: f64 = 14.0;

/// The sizes of a dialog.
struct Spaces {
    /// Around it, in what the window has left.
    margin: f64,
    /// Above who asks.
    top: f64,
    /// Beside who asks and the message.
    text: f64,
    /// Beside and below the field and the buttons.
    edge: f64,
    /// Between who asks and the message.
    line: f64,
    /// Above the field and above the buttons.
    gap: f64,
    /// Between buttons.
    between: f64,
    /// The least height of the field and of a button.
    control: f64,
    /// The least and the most width.
    width: (f64, f64),
    /// Whether three buttons are one above the other, as UIKit has them.
    stacked: bool,
}

/// UIKit's.
const ROOMY: Spaces = Spaces {
    margin: 16.0,
    top: 22.0,
    text: 30.0,
    edge: 16.0,
    line: 7.0,
    gap: 16.0,
    between: 8.0,
    control: 48.0,
    width: (320.0, 420.0),
    stacked: true,
};

/// Above the keyboard of a phone on its side.
const TIGHT: Spaces = Spaces {
    margin: 6.0,
    top: 10.0,
    text: 16.0,
    edge: 10.0,
    line: 4.0,
    gap: 6.0,
    between: 6.0,
    control: 34.0,
    width: (680.0, 680.0),
    stacked: false,
};

/// Of the card's corners, as UIKit has them.
const RADIUS: f64 = 34.0;

pub(super) struct PromptIvars {
    dialog: Weak<PageDialog>,
    window: WindowId,
    /// The message, and the note about a default that is cut.
    text: String,
    /// What the field begins with.
    /// What the user left in the field, or the default.
    typed: RefCell<String>,
    /// The dialog has gone, but for how it looks.
    leaving: Cell<bool>,
    /// It is all there: no more of it is still to come.
    arrived: Cell<bool>,
    /// Whether the app is the one in use, as its scene last said.
    active: Cell<bool>,
    /// Since when the user can have seen the dialog and the keys are quiet;
    /// `None` while they cannot: see [`PromptView::look`].
    since: Cell<Option<Instant>>,
    /// The dialog itself.
    card: Retained<UIVisualEffectView>,
    /// On the screen's keyboard, wherever that is: when it moves, the dialog
    /// is laid out.
    keyboard: Retained<UIView>,
    title: Retained<UILabel>,
    /// What is below the title. It scrolls only where not even one line of
    /// the message fits with the rest.
    parts: Retained<UIScrollView>,
    /// Around the message.
    body: Retained<UIScrollView>,
    message: Retained<UILabel>,
    field: Retained<UITextField>,
    buttons: Vec<(Choice, &'static str, Retained<UIButton>)>,
}

define_class!(
    // SAFETY: UIView has no special subclassing requirements for overriding
    // these; PromptView does not implement Drop.
    #[unsafe(super(UIView))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumPromptView"]
    #[ivars = PromptIvars]
    pub(super) struct PromptView;

    impl PromptView {
        #[unsafe(method(canBecomeFirstResponder))]
        fn can_become_first_responder(&self) -> bool {
            true
        }

        /// From the first moment to the last, no touch gets to what is behind:
        /// UIKit passes one on while the dialog appears and disappears, and the
        /// second on a button would be for the page.
        #[unsafe(method_id(hitTest:withEvent:))]
        fn hit_test(&self, at: CGPoint, event: Option<&UIEvent>) -> Option<Retained<UIView>> {
            // SAFETY: the inherited implementation, and UIView's own method, as
            // it calls that.
            let (hit, inside): (Option<Retained<UIView>>, bool) = unsafe {
                (
                    msg_send![super(self), hitTest: at, withEvent: event],
                    msg_send![self, pointInside: at, withEvent: event],
                )
            };
            let hit = hit.filter(|_| !self.ivars().leaving.get());
            hit.or_else(|| inside.then(|| Retained::into_super(self.retain())))
        }

        #[unsafe(method(layoutSubviews))]
        fn layout_subviews(&self) {
            // SAFETY: the inherited implementation, as UIKit expects.
            let _: () = unsafe { msg_send![super(self), layoutSubviews] };
            self.lay_out();
        }

        #[unsafe(method(traitCollectionDidChange:))]
        fn traits_changed(&self, previous: Option<&UITraitCollection>) {
            // SAFETY: the inherited implementation, as UIKit expects.
            unsafe { let _: () = msg_send![super(self), traitCollectionDidChange: previous]; }
            self.setNeedsLayout();
        }

        /// The user comes to the window from another: what they typed there is
        /// not for the dialog either.
        #[unsafe(method(becameKey:))]
        fn became_key(&self, _note: &NSNotification) {
            self.ivars().since.set(None);
            self.look();
        }

        /// The user is about to look at something else. The app can be
        /// suspended before the next timer.
        #[unsafe(method(sceneLeaves:))]
        fn scene_leaves(&self, _note: &NSNotification) {
            self.ivars().active.set(false);
            self.look();
        }

        #[unsafe(method(sceneIsBack:))]
        fn scene_is_back(&self, _note: &NSNotification) {
            self.ivars().active.set(true);
            self.look();
        }

        /// Return and Escape, where the field does not take them.
        #[unsafe(method_id(keyCommands))]
        fn key_commands(&self) -> Retained<NSArray<UIKeyCommand>> {
            let mtm = self.mtm();
            let command = |key: &NSString, action| {
                // SAFETY: a method below, which takes the sender.
                unsafe {
                    UIKeyCommand::keyCommandWithInput_modifierFlags_action(
                        key,
                        UIKeyModifierFlags::empty(),
                        action,
                        mtm,
                    )
                }
            };
            // SAFETY: a constant of UIKit's.
            let escape = command(unsafe { UIKeyInputEscape }, sel!(cancel:));
            // A field takes it otherwise, and does nothing with it, but for
            // the text of an input method, which it ends.
            let composes = self.ivars().field.markedTextRange().is_some();
            escape.setWantsPriorityOverSystemBehavior(!composes);
            let accept = command(&NSString::from_str("\r"), sel!(accept:));
            NSArray::from_retained_slice(&[accept, escape])
        }

        #[unsafe(method(accept:))]
        fn accept(&self, _sender: Option<&AnyObject>) {
            if self.takes_key() {
                self.choose(Choice::Accept);
            }
        }

        #[unsafe(method(cancel:))]
        fn cancel(&self, _sender: Option<&AnyObject>) {
            if self.takes_key() {
                self.choose(Choice::Cancel);
            }
        }

        /// Text can come without the delegate having been asked, such as an
        /// input method's.
        #[unsafe(method(edited:))]
        fn edited(&self, field: &UITextField) {
            let typed = &self.ivars().typed;
            if self.takes_key() {
                let text = field.text().unwrap_or_default();
                typed.replace(text.to_string());
            } else {
                field.setText(Some(&NSString::from_str(&typed.borrow())));
            }
        }

        #[unsafe(method(pressed:))]
        fn pressed(&self, sender: &UIButton) {
            let buttons = &self.ivars().buttons;
            if let Some((choice, ..)) = buttons.iter().find(|(.., button)| **button == *sender) {
                self.choose(*choice);
            }
        }

        /// VoiceOver's gesture to leave.
        #[unsafe(method(accessibilityPerformEscape))]
        fn accessibility_perform_escape(&self) -> bool {
            self.choose(Choice::Cancel);
            true
        }
    }

    unsafe impl NSObjectProtocol for PromptView {}

    unsafe impl UITextFieldDelegate for PromptView {
        #[unsafe(method(textField:shouldChangeCharactersInRange:replacementString:))]
        fn may_change(&self, _field: &UITextField, _range: NSRange, _text: &NSString) -> bool {
            self.takes_key()
        }

        /// The focus stays in the field for a Return that does not count.
        #[unsafe(method(textFieldShouldReturn:))]
        fn should_return(&self, _field: &UITextField) -> bool {
            if self.takes_key() {
                self.choose(Choice::Accept);
            }
            false
        }
    }
);

define_class!(
    // SAFETY: UITextField has no special subclassing requirements for
    // overriding these; PromptField does not implement Drop.
    #[unsafe(super(UITextField))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumPromptField"]
    struct PromptField;

    /// Text begins and ends some way in.
    impl PromptField {
        #[unsafe(method(textRectForBounds:))]
        fn text_rect(&self, bounds: CGRect) -> CGRect {
            inset(bounds)
        }

        #[unsafe(method(editingRectForBounds:))]
        fn editing_rect(&self, bounds: CGRect) -> CGRect {
            inset(bounds)
        }
    }
);

impl PromptField {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: UIView's designated initializer.
        unsafe { msg_send![super(this), initWithFrame: CGRect::ZERO] }
    }
}

fn inset(bounds: CGRect) -> CGRect {
    let (at, size) = (bounds.origin, bounds.size);
    let width = (size.width - 2.0 * FIELD_INSET).max(0.0);
    rect(at.x + FIELD_INSET, at.y, width, size.height)
}

impl PromptView {
    /// The dialog for `dialog`, which asks for `default`; without `editable`
    /// the user can only give it back. `text` is what it says.
    pub(super) fn new(
        dialog: &Rc<PageDialog>,
        text: String,
        default: &str,
        editable: bool,
        mtm: MainThreadMarker,
    ) -> Retained<Self> {
        let field: Retained<UITextField> = PromptField::new(mtm).into_super();
        field.setText(Some(&NSString::from_str(default)));
        field.setEnabled(editable);
        // What is typed is the page's to have as it is typed, and nothing the
        // system knows of the user belongs in it.
        // SAFETY: each takes the enum its value is of.
        unsafe {
            use UITextInlinePredictionType as Prediction;
            for (setter, no) in [
                (sel!(setAutocorrectionType:), UITextAutocorrectionType::No.0),
                (sel!(setSpellCheckingType:), UITextSpellCheckingType::No.0),
                (sel!(setSmartQuotesType:), UITextSmartQuotesType::No.0),
                (sel!(setSmartDashesType:), UITextSmartDashesType::No.0),
                (
                    sel!(setSmartInsertDeleteType:),
                    UITextSmartInsertDeleteType::No.0,
                ),
                (sel!(setInlinePredictionType:), Prediction::No.0),
            ] {
                set_text_trait(&field, setter, no);
            }
        }
        let buttons = dialog.choices().into_iter().map(|(choice, title)| {
            let look = UIButtonConfiguration::filledButtonConfiguration(mtm);
            let (beside, above) = BUTTON_INSETS;
            look.setContentInsets(NSDirectionalEdgeInsets {
                top: above,
                leading: beside,
                bottom: above,
                trailing: beside,
            });
            if choice != Choice::Accept {
                look.setBaseBackgroundColor(Some(&UIColor::secondarySystemFillColor()));
                look.setBaseForegroundColor(Some(&UIColor::labelColor()));
            }
            look.setTitleAlignment(UIButtonConfigurationTitleAlignment::Center);
            // A capsule's title gets less space than its insets leave.
            look.setCornerStyle(UIButtonConfigurationCornerStyle::Fixed);
            let button = UIButton::buttonWithConfiguration_primaryAction(&look, None);
            (choice, title, button)
        });
        let this = Self::alloc(mtm).set_ivars(PromptIvars {
            dialog: Rc::downgrade(dialog),
            window: dialog.window(),
            text,
            typed: RefCell::new(default.to_owned()),
            leaving: Cell::new(false),
            arrived: Cell::new(false),
            active: Cell::new(false),
            since: Cell::new(None),
            card: UIVisualEffectView::new(mtm),
            keyboard: UIView::new(mtm),
            title: UILabel::new(mtm),
            parts: UIScrollView::new(mtm),
            body: UIScrollView::new(mtm),
            message: UILabel::new(mtm),
            field,
            buttons: buttons.collect(),
        });
        // SAFETY: UIView's designated initializer.
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: CGRect::ZERO] };
        this.fill();
        this
    }

    pub(super) fn field(&self) -> &UITextField {
        &self.ivars().field
    }

    /// The label that says who asks.
    pub(super) fn title_label(&self) -> &UILabel {
        &self.ivars().title
    }

    pub(super) fn message_label(&self) -> &UILabel {
        &self.ivars().message
    }

    /// What it says, without who asks.
    pub(super) fn text(&self) -> &str {
        &self.ivars().text
    }

    pub(super) fn button(&self, choice: Choice) -> Option<&UIButton> {
        let mut buttons = self.ivars().buttons.iter();
        buttons.find_map(|(c, _, button)| (*c == choice).then_some(&**button))
    }

    pub(super) fn has_arrived(&self) -> bool {
        self.ivars().arrived.get()
    }

    /// Whether what the user does counts: see [`DELAY`].
    pub(super) fn is_ready(&self) -> bool {
        let since = self.ivars().since.get();
        since.is_some_and(|since| since.elapsed() >= DELAY) && self.can_be_seen()
    }

    /// Whether nothing is in the user's way to the dialog.
    fn can_be_seen(&self) -> bool {
        self.ivars().active.get() && !self.is_covered()
    }

    /// Whether the window presents something over the dialog, such as a picker
    /// of WebKit's that was still on its way. What was there before the dialog
    /// is below it.
    fn is_covered(&self) -> bool {
        let Some(window) = self.window() else {
            return false;
        };
        let layers = window.subviews();
        let layer_of = |view: &UIView| layers.iter().position(|v| view.isDescendantOfView(&v));
        let own = layer_of(self);
        let mut top = window.rootViewController();
        while let Some(over) = top.and_then(|top| top.presentedViewController()) {
            // One without a layer yet comes on top.
            let layer = over.viewIfLoaded().and_then(|view| layer_of(&view));
            if layer.is_none_or(|layer| Some(layer) > own) {
                return true;
            }
            top = Some(over);
        }
        false
    }

    /// Look at what the user sees, often: the delay begins again each time the
    /// dialog comes into sight, and what covers it gets the keyboard.
    pub(super) fn look(&self) {
        if self.ivars().leaving.get() {
            return;
        }
        if !self.can_be_seen() {
            self.ivars().since.set(None);
            if self.is_covered() && holds_focus(self) {
                self.endEditing(true);
                self.resignFirstResponder();
            }
            return;
        }
        if self.has_arrived() && self.ivars().since.get().is_none() {
            self.ivars().since.set(Some(Instant::now()));
            self.announce(Some(&self.ivars().title));
        }
        self.hold_focus();
    }

    /// Whether a key counts. One that does not shows that the keys are not
    /// quiet yet.
    fn takes_key(&self) -> bool {
        let ready = self.is_ready();
        if !ready && self.ivars().since.get().is_some() {
            self.ivars().since.set(Some(Instant::now()));
        }
        ready
    }

    /// Put the parts in the view.
    fn fill(&self) {
        let mtm = self.mtm();
        let PromptIvars {
            card,
            keyboard,
            title,
            parts,
            body,
            message,
            field,
            buttons,
            ..
        } = self.ivars();
        let dim = RcBlock::new(|traits: NonNull<UITraitCollection>| {
            // SAFETY: UIKit's, for the time of the call.
            let dark =
                unsafe { traits.as_ref().userInterfaceStyle() == UIUserInterfaceStyle::Dark };
            // As much as UIKit's alerts.
            let color = UIColor::colorWithWhite_alpha(0.0, if dark { 0.48 } else { 0.2 });
            NonNull::new(Retained::autorelease_return(color)).expect("a color")
        });
        // SAFETY: the block returns an autoreleased colour.
        let dim = unsafe { UIColor::initWithDynamicProvider(UIColor::alloc(), &dim) };
        self.setBackgroundColor(Some(&dim));
        self.setAccessibilityViewIsModal(true, mtm);

        let glass = AnyClass::get(c"UIGlassEffect").is_some();
        if glass {
            let effect = UIGlassEffect::effectWithStyle(UIGlassEffectStyle::Regular, mtm);
            card.setEffect(Some(&effect));
            let radius = UICornerRadius::fixedRadius(RADIUS);
            card.setCornerConfiguration(&UICornerConfiguration::configurationWithUniformRadius(
                &radius,
            ));
        } else {
            let style = UIBlurEffectStyle::SystemThickMaterial;
            card.setEffect(Some(&UIBlurEffect::effectWithStyle(style, mtm)));
            card.layer().setCornerRadius(RADIUS);
            card.setClipsToBounds(true);
        }
        card.setAccessibilityIdentifier(Some(&NSString::from_str(IDENTIFIER)));
        for label in [title, message] {
            label.setNumberOfLines(0);
            // Since iOS 26 an alert's text begins where text does.
            label.setTextAlignment(if glass {
                NSTextAlignment::Natural
            } else {
                NSTextAlignment::Center
            });
        }
        if glass {
            // SAFETY: a plain setter.
            unsafe { message.setTextColor(Some(&UIColor::secondaryLabelColor())) };
        }
        // SAFETY: a constant of UIKit's.
        title.setAccessibilityTraits(unsafe { UIAccessibilityTraitHeader }, mtm);
        let text = &self.ivars().text;
        message.setText(Some(&NSString::from_str(text)));
        if !text.is_empty() {
            field.setAccessibilityLabel(Some(&NSString::from_str(text)), mtm);
        }
        field.setBackgroundColor(Some(&UIColor::systemBackgroundColor()));
        field.layer().setCornerRadius(FIELD_INSET);
        field.setDelegate(Some(ProtocolObject::from_ref(self)));
        // SAFETY: the target is alive for as long as its views, and has the
        // methods.
        unsafe {
            field.addTarget_action_forControlEvents(
                Some(self),
                sel!(edited:),
                UIControlEvents::EditingChanged,
            );
            for (.., button) in buttons {
                button.addTarget_action_forControlEvents(
                    Some(self),
                    sel!(pressed:),
                    UIControlEvents::TouchUpInside,
                );
            }
        }
        body.addSubview(message);
        parts.addSubview(body);
        parts.addSubview(field);
        for (.., button) in buttons {
            parts.addSubview(button);
        }
        parts.layer().setCornerRadius(RADIUS);
        // The lower ones: kCALayerMinXMaxYCorner and kCALayerMaxXMaxYCorner.
        let lower: usize = 1 << 2 | 1 << 3;
        // SAFETY: a plain setter of CALayer's, which takes an NSUInteger.
        let _: () = unsafe { msg_send![&*parts.layer(), setMaskedCorners: lower] };
        let content = card.contentView();
        content.addSubview(title);
        content.addSubview(parts);

        keyboard.setHidden(true);
        keyboard.setTranslatesAutoresizingMaskIntoConstraints(false);
        self.addSubview(keyboard);
        let guide = self.keyboardLayoutGuide();
        guide.setFollowsUndockedKeyboard(true);
        for constraint in [
            keyboard
                .leadingAnchor()
                .constraintEqualToAnchor(&guide.leadingAnchor()),
            keyboard
                .trailingAnchor()
                .constraintEqualToAnchor(&guide.trailingAnchor()),
            keyboard
                .topAnchor()
                .constraintEqualToAnchor(&guide.topAnchor()),
            keyboard
                .bottomAnchor()
                .constraintEqualToAnchor(&guide.bottomAnchor()),
        ] {
            constraint.setActive(true);
        }
        self.addSubview(card);
    }

    /// Come up over all of `window`.
    pub(super) fn show(&self, window: &UIWindow) {
        self.setFrame(UIView::bounds(window));
        self.setAutoresizingMask(
            UIViewAutoresizing::FlexibleWidth | UIViewAutoresizing::FlexibleHeight,
        );
        self.setAlpha(0.0);
        window.addSubview(self);
        self.layoutIfNeeded();
        let center = NSNotificationCenter::defaultCenter();
        // SAFETY: the observer has the methods, and the centre lets go of one
        // that is gone. The objects are those of the notifications.
        unsafe {
            center.addObserver_selector_name_object(
                self,
                sel!(becameKey:),
                Some(UIWindowDidBecomeKeyNotification),
                Some(window),
            );
            if let Some(scene) = window.windowScene() {
                let state = scene.activationState();
                let active = state == UISceneActivationState::ForegroundActive;
                self.ivars().active.set(active);
                for (name, method) in [
                    (UISceneWillDeactivateNotification, sel!(sceneLeaves:)),
                    (UISceneDidActivateNotification, sel!(sceneIsBack:)),
                ] {
                    center.addObserver_selector_name_object(self, method, Some(name), Some(&scene));
                }
            }
        }
        self.hold_focus();
        let this = self.retain();
        let appear = RcBlock::new(move || this.setAlpha(1.0));
        let this = self.retain();
        let arrived = RcBlock::new(move |_: Bool| this.arrive());
        UIView::animateWithDuration_animations_completion(
            FADE,
            &appear,
            Some(&arrived),
            self.mtm(),
        );
    }

    fn arrive(&self) {
        // Not once it is on its way out.
        if self.ivars().leaving.get() {
            return;
        }
        self.ivars().arrived.set(true);
        self.look();
        self.show_what_scrolls();
    }

    /// Have a screen reader look at the window again, from `first`. In a window
    /// behind, it stays where it is.
    fn announce(&self, first: Option<&UILabel>) {
        if self.window().is_none_or(|window| !window.isKeyWindow()) {
            return;
        }
        // SAFETY: a constant of UIKit's, whose argument is a view or nil.
        unsafe {
            UIAccessibilityPostNotification(
                UIAccessibilityScreenChangedNotification,
                first.map(|label| -> &AnyObject { label }),
            );
        }
    }

    /// There is more to read, or to press.
    fn show_what_scrolls(&self) {
        self.ivars().body.flashScrollIndicators();
        self.ivars().parts.flashScrollIndicators();
    }

    /// The keys of the window are the dialog's, also where nothing can be
    /// typed. In a window behind they are nobody's yet: the one in front keeps
    /// the keyboard. So does what covers the dialog.
    pub(super) fn hold_focus(&self) {
        let Some(window) = self.window() else { return };
        if !window.isKeyWindow()
            || self.ivars().leaving.get()
            || holds_focus(self)
            || !self.can_be_seen()
        {
            return;
        }
        let Some(state) = RUNNING.get() else { return };
        state.keep_focus(self.ivars().window);
        state.taking_focus.set(true);
        let field = self.field();
        if !field.isEnabled() || !field.becomeFirstResponder() {
            self.becomeFirstResponder();
        }
        state.taking_focus.set(false);
        // The app heard what the user typed where the focus was, and may have
        // ended the page for that.
        if self.ivars().leaving.get() {
            self.endEditing(true);
            self.resignFirstResponder();
            state.give_focus_back(self.ivars().window);
        }
    }

    /// Go. The focus is for [`Shared::give_focus_back`].
    pub(super) fn leave(&self, animated: bool) {
        self.ivars().leaving.set(true);
        self.setAccessibilityViewIsModal(false, self.mtm());
        self.announce(None);
        if !animated {
            self.removeFromSuperview();
            return;
        }
        let this = self.retain();
        let disappear = RcBlock::new(move || this.setAlpha(0.0));
        let this = self.retain();
        let gone = RcBlock::new(move |_: Bool| this.removeFromSuperview());
        UIView::animateWithDuration_animations_completion(
            FADE,
            &disappear,
            Some(&gone),
            self.mtm(),
        );
    }

    /// The user's choice. The dialog goes at once, and the page has its answer.
    fn choose(&self, choice: Choice) {
        let (Some(state), Some(dialog)) = (RUNNING.get(), self.ivars().dialog.upgrade()) else {
            return;
        };
        // Not twice, as with two fingers.
        if !self.is_ready() || !dialog.shows(self) {
            return;
        }
        state.choose(&dialog, choice);
    }

    /// Everything goes on the part of the window the keyboard and the safe
    /// area leave. The message gets what the rest leaves of that, but one line
    /// at least, and that ends where all of it does not fit. Where there is too
    /// little for the rest, in this order: smaller spaces; smaller text, down
    /// to the default size; fewer lines for who asks, which lose the beginning
    /// of a long host. If all of that is not enough, what is below the title
    /// scrolls.
    fn lay_out(&self) {
        let (Some(state), Some(dialog)) = (RUNNING.get(), self.ivars().dialog.upgrade()) else {
            // On its way out, as it is.
            return;
        };
        let root = {
            let windows = state.windows.borrow();
            let entry = windows.get(&self.ivars().window.0);
            entry.map(|entry| entry.controller.clone())
        };
        let docked = root.map_or(0.0, |root| root.keyboard_overlap(self));
        let whole = self.bounds().size;
        // The driver moves windows, and UIKit goes on with the insets of
        // before.
        let insets = if state.test_driver {
            NO_INSETS
        } else {
            self.safeAreaInsets()
        };
        let area = rect(
            insets.left,
            insets.top,
            (whole.width - insets.left - insets.right).max(0.0),
            (whole.height - insets.top - insets.bottom.max(docked)).max(0.0),
        );
        let (mut fonts, mut fits) = self.fit(&dialog, area.size);
        let mut frame = fits.frame(area);
        if docked == 0.0 {
            // One that floats has the dialog go above or below it.
            let screen_rect = |r: CGRect| ScreenRect {
                x: r.origin.x,
                y: r.origin.y,
                width: r.size.width,
                height: r.size.height,
            };
            let keyboard = screen_rect(self.ivars().keyboard.frame());
            let place = beside_keyboard(keyboard, screen_rect(area), screen_rect(frame));
            if let Some(place) = place {
                let area = rect(place.x, place.y, place.width, place.height);
                (fonts, fits) = self.fit(&dialog, area.size);
                frame = fits.frame(area);
            }
        }
        // UIKit does this inside the keyboard's animation, or the window's. It
        // can move the dialog, but not make another layout out of one.
        if self.ivars().card.frame().size == frame.size {
            self.put(&fonts, &fits, frame);
        } else {
            let enabled = UIView::areAnimationsEnabled(self.mtm());
            UIView::setAnimationsEnabled(false, self.mtm());
            self.put(&fonts, &fits, frame);
            UIView::setAnimationsEnabled(enabled, self.mtm());
            if self.has_arrived() {
                self.show_what_scrolls();
            }
        }
    }

    /// How the dialog goes on `area`.
    fn fit(&self, dialog: &PageDialog, area: CGSize) -> (Fonts, Fit) {
        let PromptIvars { text, buttons, .. } = self.ivars();
        let traits = self.traitCollection();
        let buttons: Vec<_> = buttons.iter().map(|(choice, t, _)| (*choice, *t)).collect();
        let fit = |fonts: &Fonts, spaces: &'static Spaces, lines: usize| {
            let wide = buttons
                .iter()
                .map(|b| width_with(b, fonts))
                .fold(0.0, f64::max);
            let (least, most) = spaces.width;
            let width = (wide + 2.0 * spaces.edge)
                .clamp(least, most)
                .min(area.width - 2.0 * spaces.margin)
                .max(1.0);
            let inner = (width - 2.0 * spaces.text).max(1.0);
            let who = title_for(dialog.origin(), lines, inner, &fonts.title);
            let who_height = height_of(&who, &fonts.title, inner).ceil();
            let control = spaces.control.max(line_height(&fonts.own) + 12.0);
            let row = (width - 2.0 * spaces.edge).max(1.0);
            let (places, buttons_height) = rows(&buttons, fonts, row, spaces);
            // All but the message and the gap above it.
            let rest = spaces.top
                + who_height
                + spaces.gap
                + control
                + spaces.gap
                + buttons_height
                + spaces.edge;
            let natural = match text.is_empty() {
                true => 0.0,
                false => height_of(text, &fonts.message, inner).ceil(),
            };
            let left = area.height - 2.0 * spaces.margin - rest;
            Fit {
                spaces,
                left: left - if natural > 0.0 { spaces.line } else { 0.0 },
                width,
                inner,
                who,
                who_height,
                control,
                places,
                rest,
                natural,
                line: line_height(&fonts.message),
            }
        };
        let mut sizes = sizes(&traits).into_iter().peekable();
        let (fonts, mut fits) = loop {
            let size = sizes.next().expect("a size");
            let fonts = Fonts::new(&at_most(&traits, Some(size)));
            let whole = title_for(dialog.origin(), usize::MAX, f64::MAX, &fonts.title);
            let mut tries = [&ROOMY, &TIGHT].map(|spaces| fit(&fonts, spaces, LINES));
            let is_whole = |fits: &Fit| fits.who.replace('\n', "") == whole;
            // Text that is larger has to leave the message more than the
            // beginning of a line, and the host its own.
            let good = |f: &Fit| f.left >= f.natural.min(2.5 * f.line) && is_whole(f);
            let enough = |f: &Fit| f.left >= f.least();
            let best = tries.iter().position(good);
            if best.is_none() && sizes.peek().is_some() {
                continue;
            }
            let best = best
                .or_else(|| tries.iter().position(|f| enough(f) && is_whole(f)))
                .or_else(|| tries.iter().position(enough));
            tries.swap(0, best.unwrap_or(1));
            let [fits, _] = tries;
            break (fonts, fits);
        };
        for lines in (1..LINES).rev() {
            if fits.left >= fits.least() {
                break;
            }
            fits = fit(&fonts, &TIGHT, lines);
        }
        // An address, or a host of long labels, takes more lines all the same.
        while fits.left < fits.least() && fits.who.contains('\n') {
            let before = fits.who_height;
            fits.who = without_first_line(&fits.who, fits.inner, &fonts.title);
            fits.who_height = height_of(&fits.who, &fonts.title, fits.inner).ceil();
            let won = before - fits.who_height;
            fits.left += won;
            fits.rest -= won;
        }
        (fonts, fits)
    }

    /// Put every part in its place in `frame`.
    fn put(&self, fonts: &Fonts, fits: &Fit, frame: CGRect) {
        let PromptIvars {
            card,
            title,
            parts,
            body,
            message,
            field,
            buttons,
            ..
        } = self.ivars();
        let spaces = fits.spaces;
        card.setFrame(frame);
        // SAFETY: plain setters.
        unsafe {
            title.setFont(Some(&fonts.title));
            message.setFont(Some(&fonts.message));
            field.setFont(Some(&fonts.own));
        }
        let who = NSString::from_str(&fits.who);
        title.setText(Some(&who));
        if self.ivars().text.is_empty() {
            field.setAccessibilityLabel(Some(&who), self.mtm());
        }
        title.setFrame(rect(spaces.text, spaces.top, fits.inner, fits.who_height));
        let top = spaces.top + fits.who_height;
        let height = (frame.size.height - top).max(0.0);
        parts.setFrame(rect(0.0, top, fits.width, height));
        parts.setContentSize(CGSize::new(fits.width, fits.height() - top));
        let shown = fits.shown();
        let mut y = fits.above();
        body.setFrame(rect(spaces.text, y, fits.inner, shown));
        body.setContentSize(CGSize::new(fits.inner, fits.natural));
        message.setFrame(rect(0.0, 0.0, fits.inner, fits.natural));
        y += shown + spaces.gap;
        let row = fits.width - 2.0 * spaces.edge;
        field.setFrame(rect(spaces.edge, y, row, fits.control));
        y += fits.control + spaces.gap;
        let mirrored = self.effectiveUserInterfaceLayoutDirection()
            == UIUserInterfaceLayoutDirection::RightToLeft;
        for ((choice, title, button), at) in buttons.iter().zip(&fits.places) {
            let (x, width) = (at.origin.x, at.size.width);
            let x = if mirrored { row - x - width } else { x };
            button.setFrame(rect(
                spaces.edge + x,
                y + at.origin.y,
                width,
                at.size.height,
            ));
            set_title(button, title, fonts.of(*choice), at.size.height / 2.0);
        }
        card.layoutIfNeeded();
    }
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> CGRect {
    CGRect::new(CGPoint::new(x, y), CGSize::new(width, height))
}

/// The text sizes to try for `traits`: the user's, and smaller ones down to the
/// default.
fn sizes(traits: &UITraitCollection) -> Vec<&'static UIContentSizeCategory> {
    // SAFETY: constants of UIKit's.
    let all = unsafe {
        [
            UIContentSizeCategoryAccessibilityExtraExtraExtraLarge,
            UIContentSizeCategoryAccessibilityExtraExtraLarge,
            UIContentSizeCategoryAccessibilityExtraLarge,
            UIContentSizeCategoryAccessibilityLarge,
            UIContentSizeCategoryAccessibilityMedium,
            UIContentSizeCategoryExtraExtraExtraLarge,
            UIContentSizeCategoryExtraExtraLarge,
            UIContentSizeCategoryExtraLarge,
        ]
    };
    // One at the user's size is no smaller than theirs.
    let mut sizes: Vec<_> = all
        .into_iter()
        .filter(|size| !is_smaller(traits, size))
        .collect();
    // SAFETY: a constant of UIKit's.
    sizes.push(unsafe { UIContentSizeCategoryLarge });
    sizes
}

/// Whether the text of `traits` is smaller than `size`.
fn is_smaller(traits: &UITraitCollection, size: &UIContentSizeCategory) -> bool {
    // SAFETY: a plain getter.
    let has = unsafe { traits.preferredContentSizeCategory() };
    !is_larger(traits, size) && *has != *size
}

struct Fonts {
    title: Retained<UIFont>,
    message: Retained<UIFont>,
    /// Of the field.
    own: Retained<UIFont>,
    /// Of OK, and of the other buttons.
    accept: Retained<UIFont>,
    other: Retained<UIFont>,
}

impl Fonts {
    fn new(traits: &UITraitCollection) -> Self {
        let font = |style: &UIFontTextStyle| {
            UIFont::preferredFontForTextStyle_compatibleWithTraitCollection(style, Some(traits))
        };
        // SAFETY: constants of UIKit's, and a plain getter.
        unsafe {
            let own = font(UIFontTextStyleBody);
            let size = own.pointSize();
            Self {
                title: font(UIFontTextStyleHeadline),
                message: font(UIFontTextStyleSubheadline),
                accept: UIFont::systemFontOfSize_weight(size, UIFontWeightSemibold),
                other: UIFont::systemFontOfSize_weight(size, UIFontWeightMedium),
                own,
            }
        }
    }

    /// Of a button.
    fn of(&self, choice: Choice) -> &UIFont {
        match choice {
            Choice::Accept => &self.accept,
            Choice::Cancel | Choice::Mute => &self.other,
        }
    }
}

fn line_height(font: &UIFont) -> f64 {
    // SAFETY: a plain getter.
    unsafe { font.lineHeight() }.ceil()
}

/// Who asks, without the first of its lines but with "…" for it. The last line
/// has the end of the host.
fn without_first_line(who: &str, width: f64, font: &UIFont) -> String {
    let rest = who.split_once('\n').map_or(who, |(_, rest)| rest);
    let rest = rest.trim_start_matches('…');
    let (first, others) = match rest.split_once('\n') {
        Some((first, others)) => (first, Some(others)),
        None => (rest, None),
    };
    // The line was full.
    let mut first = first.chars();
    let mut line = format!("…{}", first.as_str());
    while width_of(&line, font) > width && first.next().is_some() {
        line = format!("…{}", first.as_str());
    }
    match others {
        Some(others) => format!("{line}\n{others}"),
        None => line,
    }
}

/// Have `button` show `title` in `font`, with corners of `radius`.
fn set_title(button: &UIButton, title: &str, font: &UIFont, radius: f64) {
    let Some(look) = button.configuration() else {
        return;
    };
    let middle = NSMutableParagraphStyle::new();
    middle.setAlignment(NSTextAlignment::Center);
    // SAFETY: constants of UIKit's; their values in the attributes are a font
    // and a paragraph style.
    let title = unsafe {
        let attributes = NSDictionary::from_slices(
            &[NSFontAttributeName, NSParagraphStyleAttributeName],
            &[font as &AnyObject, &middle as &AnyObject],
        );
        NSAttributedString::new_with_attributes(&NSString::from_str(title), &attributes)
    };
    // UIKit draws a button again for each that is set.
    let background = look.background();
    if look.attributedTitle().as_deref() != Some(&*title) || background.cornerRadius() != radius {
        background.setCornerRadius(radius);
        look.setBackground(&background);
        look.setAttributedTitle(Some(&title));
        button.setConfiguration(Some(&look));
    }
}

/// A dialog with some [`Spaces`], [`Fonts`] and the most lines for who asks.
struct Fit {
    spaces: &'static Spaces,
    /// The height left for the message; negative if not even the rest fits.
    left: f64,
    width: f64,
    /// Of who asks and the message.
    inner: f64,
    who: String,
    who_height: f64,
    /// Of the field.
    control: f64,
    /// Of the buttons, below the field.
    places: Vec<CGRect>,
    /// The height without the message and the gap above it.
    rest: f64,
    /// The height of all of the message.
    natural: f64,
    /// And of a line of it.
    line: f64,
}

impl Fit {
    /// The gap above the message.
    fn above(&self) -> f64 {
        match self.natural > 0.0 {
            true => self.spaces.line,
            false => 0.0,
        }
    }

    /// The height of all of the dialog.
    fn height(&self) -> f64 {
        self.rest + self.above() + self.shown()
    }

    /// Its place in the middle of `area`, as high as that at most.
    fn frame(&self, area: CGRect) -> CGRect {
        let height = self.height().min(area.size.height).max(0.0);
        rect(
            area.origin.x + (area.size.width - self.width) / 2.0,
            area.origin.y + (area.size.height - height) / 2.0,
            self.width,
            height,
        )
    }

    /// The height the message has to have.
    fn least(&self) -> f64 {
        self.natural.min(self.line)
    }

    /// The height the message gets. Where that is not all of it, it ends
    /// within a line, which shows that there is more.
    fn shown(&self) -> f64 {
        let most = self.left.max(self.least());
        if most >= self.natural {
            return self.natural;
        }
        let lines = (most / self.line - 0.5).floor();
        match lines >= 1.0 {
            true => (lines + 0.5) * self.line,
            false => most,
        }
    }
}

/// The width a button needs for its title on one line.
fn width_with((choice, title): &(Choice, &str), fonts: &Fonts) -> f64 {
    // UIKit rounds.
    width_of(title, fonts.of(*choice)).ceil() + 2.0 * BUTTON_INSETS.0 + 1.0
}

/// Where `buttons` go on `width` points, in their order, and how high they are
/// together. As in UIKit's alerts, OK is the last of two in a row, where text
/// ends, and the first of a stack, whose last is Cancel. In a low window the
/// offer to stop the dialogs is in the row too, or below it. A title that is
/// too long for a row makes it a stack.
fn rows(
    buttons: &[(Choice, &str)],
    fonts: &Fonts,
    width: f64,
    spaces: &Spaces,
) -> (Vec<CGRect>, f64) {
    use Choice::{Accept, Cancel, Mute};
    let wants = |choice| {
        let button = buttons.iter().find(|b| b.0 == choice);
        button.map(|button| width_with(button, fonts))
    };
    let pair = (width - spaces.between) / 2.0;
    let pairs = [Accept, Cancel]
        .iter()
        .all(|c| wants(*c).is_some_and(|w| w <= pair));
    let all: Vec<_> = [Mute, Cancel, Accept]
        .into_iter()
        .filter(|c| wants(*c).is_some())
        .collect();
    let sum = all.iter().filter_map(|c| wants(*c)).sum::<f64>()
        + spaces.between * (all.len() as f64 - 1.0);
    let rows: Vec<Vec<(Choice, f64)>> = if pairs && all.len() == 2 {
        vec![vec![(Cancel, pair), (Accept, pair)]]
    } else if !spaces.stacked && sum <= width {
        // The rest goes to all of them.
        let more = (width - sum) / all.len() as f64;
        let row = all.iter().filter_map(|c| Some((*c, wants(*c)? + more)));
        vec![row.collect()]
    } else if !spaces.stacked && pairs {
        vec![vec![(Cancel, pair), (Accept, pair)], vec![(Mute, width)]]
    } else {
        let stack = [Accept, Mute, Cancel]
            .into_iter()
            .filter(|c| wants(*c).is_some());
        stack.map(|c| vec![(c, width)]).collect()
    };
    let mut places = vec![CGRect::ZERO; buttons.len()];
    let mut y = 0.0;
    for row in rows {
        let height = row.iter().fold(spaces.control, |height, (choice, width)| {
            let title = buttons.iter().find(|b| b.0 == *choice).map_or("", |b| b.1);
            let inner = (width - 2.0 * BUTTON_INSETS.0).max(1.0);
            let has = height_of(title, fonts.of(*choice), inner).ceil();
            height.max(has + 2.0 * BUTTON_INSETS.1)
        });
        let mut x = 0.0;
        for (choice, width) in row {
            if let Some(at) = buttons.iter().position(|b| b.0 == choice) {
                places[at] = rect(x, y, width, height);
            }
            x += width + spaces.between;
        }
        y += height + spaces.between;
    }
    (places, y - spaces.between)
}
