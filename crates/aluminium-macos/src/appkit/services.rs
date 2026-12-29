//! App-level services (WS-1 Phase D): the clipboard, opening URLs,
//! announcements, the activation policy, and the dispatch of the app-level mutations that the
//! web view, log view and status item modules handle.
//!
//! **Boundaries the test driver replaces.** Tests must not touch the
//! user's clipboard or open a browser, so [`Services`] is built for one
//! of two worlds:
//!
//! * [`MacosBackend`](crate::MacosBackend) writes the general pasteboard
//!   (`+[NSPasteboard generalPasteboard]`) and opens URLs with
//!   `-[NSWorkspace openURL:]`.
//! * The test driver writes a private pasteboard of its own
//!   (`+[NSPasteboard pasteboardWithUniqueName]`, released when the driver
//!   drops) through the same code, and records URLs instead of opening
//!   them. [`ns_url`] turns the protocol's string into the `NSURL` both
//!   paths use, so a test can check that LaunchServices has a handler for
//!   exactly the URL the backend would open.

use std::rc::Rc;

use aluminium_core::protocol::{ActivationPolicy, AnnouncementPriority, Mutation};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, MainThreadMarker};
use objc2_app_kit::{
    NSAccessibilityAnnouncementKey, NSAccessibilityAnnouncementRequestedNotification,
    NSAccessibilityPostNotificationWithUserInfo, NSAccessibilityPriorityKey,
    NSAccessibilityPriorityLevel, NSApplication, NSApplicationActivationPolicy, NSPasteboard,
    NSPasteboardTypeString, NSWorkspace,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

use super::app::Shared;
use super::status_item::StatusItems;

/// Where `OpenUrl` goes.
enum UrlSink {
    /// `-[NSWorkspace openURL:]`.
    Workspace,
    /// The test driver: recorded, never opened.
    Recorded(Vec<String>),
}

/// The app-level native state this phase adds, apart from `State` so the
/// modules that own it borrow it on their own.
pub(super) struct Services {
    pasteboard: Retained<NSPasteboard>,
    /// Built for the test driver: the pasteboard is its private one,
    /// released on drop, and the activation policy is restored.
    private_pasteboard: bool,
    urls: UrlSink,
    /// The test driver changed the activation policy from `Regular`; it is
    /// restored when the controller drops, so one driver's accessory policy
    /// cannot leak into the next test. (A real app keeps its policy to the
    /// end: restoring it at exit would flash a Dock icon.)
    policy_changed: Option<MainThreadMarker>,
    pub(super) status_items: StatusItems,
}

impl Services {
    pub(super) fn new(test_driver: bool) -> Self {
        let pasteboard = if test_driver {
            NSPasteboard::pasteboardWithUniqueName()
        } else {
            NSPasteboard::generalPasteboard()
        };
        Self {
            pasteboard,
            private_pasteboard: test_driver,
            urls: if test_driver {
                UrlSink::Recorded(Vec::new())
            } else {
                UrlSink::Workspace
            },
            policy_changed: None,
            status_items: StatusItems::default(),
        }
    }

    /// The text on the pasteboard this backend writes (`None`: no text).
    pub(super) fn clipboard_text(&self) -> Option<String> {
        // SAFETY: `NSPasteboardTypeString` is an immutable AppKit constant.
        self.pasteboard
            .stringForType(unsafe { NSPasteboardTypeString })
            .map(|s| s.to_string())
    }

    /// The URLs recorded instead of opened (the test driver), in order.
    pub(super) fn opened_urls(&self) -> Vec<String> {
        match &self.urls {
            UrlSink::Recorded(urls) => urls.clone(),
            UrlSink::Workspace => Vec::new(),
        }
    }
}

impl Drop for Services {
    fn drop(&mut self) {
        if self.private_pasteboard {
            // SAFETY: `releaseGlobally` takes no arguments; the pasteboard
            // is this driver's own, unique-named one.
            let _: () = unsafe { msg_send![&*self.pasteboard, releaseGlobally] };
        }
        if let Some(mtm) = self.policy_changed {
            NSApplication::sharedApplication(mtm)
                .setActivationPolicy(NSApplicationActivationPolicy::Regular);
        }
    }
}

/// The `NSURL` for a protocol URL string, or `None` when it does not parse.
pub(crate) fn ns_url(url: &str) -> Option<Retained<NSURL>> {
    NSURL::URLWithString(&NSString::from_str(url))
}

/// `Mutation::Announce`: ask VoiceOver to read `message` out. AppKit wants
/// the notification posted for the application element
/// (`NSAccessibilityConstants.h`), so the window it concerns does not
/// matter: it may be hidden or gone, and nothing is activated or focused.
/// Without an assistive app nobody hears it.
fn announce(mtm: MainThreadMarker, message: &str, priority: AnnouncementPriority) {
    let level = match priority {
        AnnouncementPriority::Assertive => NSAccessibilityPriorityLevel::High,
        _ => NSAccessibilityPriorityLevel::Medium,
    };
    let text = NSString::from_str(message);
    let level = NSNumber::new_isize(level.0);
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: the keys and the name are immutable AppKit constants, their
    // values the string and number AppKit documents for them, and the
    // element is the application, on the main thread.
    unsafe {
        let info = NSDictionary::<NSString, AnyObject>::from_slices(
            &[NSAccessibilityAnnouncementKey, NSAccessibilityPriorityKey],
            &[&*text as &AnyObject, &*level as &AnyObject],
        );
        NSAccessibilityPostNotificationWithUserInfo(
            &app,
            NSAccessibilityAnnouncementRequestedNotification,
            Some(&info),
        );
    }
}

impl Shared {
    /// Apply one of the app-level mutations this phase adds.
    pub(super) fn apply_service_mutation(self: &Rc<Self>, mutation: Mutation) {
        match mutation {
            Mutation::SetClipboardText { text } => self.set_clipboard_text(&text),
            Mutation::OpenUrl { url } => self.open_url(url),
            Mutation::Announce {
                message, priority, ..
            } => {
                let mtm = self.state.borrow().mtm;
                announce(mtm, &message, priority);
            }
            Mutation::SetActivationPolicy { policy } => self.set_activation_policy(policy),
            Mutation::AppendText { id, text } => self.append_log_text(id, &text),
            Mutation::DownloadNavigation { id, navigation } => {
                aluminium_apple_web::download_navigation(&**self, id, navigation)
            }
            Mutation::AnswerWebDownload {
                id,
                download,
                answer,
            } => aluminium_apple_web::answer_download(&**self, id, download, answer),
            Mutation::CancelWebDownload { id, download } => {
                aluminium_apple_web::cancel_download(&**self, id, download)
            }
            Mutation::DecideNavigation {
                id,
                navigation,
                allow,
            } => self.decide_navigation(id, navigation, allow),
            Mutation::PostWebMessage { id, message } => self.post_web_message(id, message),
            Mutation::ReloadWebView { id } => self.reload_web_view(id),
            other => aluminium_core::unhandled!("appkit", "Mutation", &other),
        }
    }

    fn set_clipboard_text(&self, text: &str) {
        let pasteboard = self.services.borrow().pasteboard.clone();
        // The pasteboard must be cleared before it is written: declaring
        // ownership is what lets other apps see the change.
        pasteboard.clearContents();
        // SAFETY: `NSPasteboardTypeString` is an immutable AppKit constant.
        let written = pasteboard
            .setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
        if !written {
            eprintln!("aluminium-macos: the pasteboard refused the clipboard text");
        }
    }

    fn open_url(&self, url: String) {
        let Some(ns) = ns_url(&url) else {
            eprintln!("aluminium-macos: OpenUrl: not a URL: {url:?}");
            return;
        };
        let mut services = self.services.borrow_mut();
        match &mut services.urls {
            UrlSink::Recorded(urls) => urls.push(url),
            UrlSink::Workspace => {
                drop(services);
                if !NSWorkspace::sharedWorkspace().openURL(&ns) {
                    eprintln!("aluminium-macos: OpenUrl: no app opened {url:?}");
                }
            }
        }
    }

    fn set_activation_policy(&self, policy: ActivationPolicy) {
        let mtm = self.state.borrow().mtm;
        let native = match policy {
            ActivationPolicy::Regular => NSApplicationActivationPolicy::Regular,
            ActivationPolicy::Accessory => NSApplicationActivationPolicy::Accessory,
            ActivationPolicy::Prohibited => NSApplicationActivationPolicy::Prohibited,
            other => {
                aluminium_core::unhandled!("appkit", "ActivationPolicy", &other);
                return;
            }
        };
        NSApplication::sharedApplication(mtm).setActivationPolicy(native);
        let mut services = self.services.borrow_mut();
        if services.private_pasteboard {
            services.policy_changed =
                (native != NSApplicationActivationPolicy::Regular).then_some(mtm);
        }
    }
}
