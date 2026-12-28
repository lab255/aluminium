//! What a failed load is to the app.

use aluminium_core::protocol::{WebViewFailure, WebViewFailureReason, WidgetId};
use objc2_foundation::{NSError, NSURLErrorFailingURLErrorKey, NSURL};

use crate::navigation::url_string;
use crate::page_text;

/// What to tell the app of `error`, a load of web view `id` that failed;
/// `None` for a load that was stopped: by a newer one, a refusal, or WebKit
/// handing it to something else. `wanted` is the address to name if the error
/// names none.
pub fn load_failure(
    id: WidgetId,
    error: &NSError,
    wanted: impl FnOnce() -> Option<String>,
) -> Option<WebViewFailure> {
    let (domain, code) = (page_text(&error.domain()), error.code());
    let reason = failure_reason(&domain, code)?;
    // SAFETY: Foundation's immutable constant.
    let key = unsafe { NSURLErrorFailingURLErrorKey };
    let url = error
        .userInfo()
        .objectForKey(key)
        .and_then(|url| url.downcast::<NSURL>().ok())
        .filter(|url| url.absoluteString().is_some())
        .map(|url| url_string(&url))
        .or_else(wanted)
        .unwrap_or_default();
    let words = page_text(&error.localizedDescription());
    Some(WebViewFailure::new(id, url, reason).detail(format!("{words} ({domain} {code})")))
}

/// What an `NSError` of a failed load is to the app; `None` for a load that
/// was stopped and has not failed.
fn failure_reason(domain: &str, code: isize) -> Option<WebViewFailureReason> {
    use WebViewFailureReason as R;
    // The codes are Foundation's `NSURLError...` (`NSURLError.h`) and
    // WebKit's `WKErrorDomain` predecessors (`WebKitErrors.h`).
    Some(match (domain, code) {
        ("NSURLErrorDomain", -999) => return None, // cancelled
        // Interrupted by a policy change (a refusal, a download), or
        // handled by a plug-in.
        ("WebKitErrorDomain", 102 | 204) => return None,
        ("NSURLErrorDomain", -1003 | -1006) => R::HostNotFound,
        ("NSURLErrorDomain", -1001) => R::TimedOut,
        // Cannot connect, connection lost, not connected, roaming off,
        // call active, data not allowed.
        ("NSURLErrorDomain", -1004 | -1005 | -1009 | -1018 | -1019 | -1020) => R::Unreachable,
        // No secure connection, and the certificate errors after it.
        ("NSURLErrorDomain", -1206..=-1200) => R::Certificate,
        _ => R::Other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_load_has_not_failed() {
        assert_eq!(failure_reason("NSURLErrorDomain", -999), None);
        assert_eq!(failure_reason("WebKitErrorDomain", 102), None);
        assert_eq!(
            failure_reason("NSURLErrorDomain", -1003),
            Some(WebViewFailureReason::HostNotFound)
        );
        assert_eq!(
            failure_reason("AnotherDomain", -999),
            Some(WebViewFailureReason::Other)
        );
    }
}
