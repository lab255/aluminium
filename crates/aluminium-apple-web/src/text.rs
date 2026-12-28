//! Text that comes from a page.

use std::ptr;

use objc2_core_foundation::{CFRange, CFString};
use objc2_foundation::NSString;

/// `text` in Rust's encoding. A page's string can hold half of a UTF-16
/// pair, which has no UTF-8 form: each such unit becomes U+FFFD, and the text
/// around it stays.
pub fn page_text(text: &NSString) -> String {
    let len = text.length();
    let mut units = vec![0u16; len];
    // Not `getCharacters:range:`. Foundation keeps some strings (the address
    // of a URL it had to escape, for one) as Swift ones, whose method declares
    // the range with other type names. objc2 panics over that in debug builds.
    // SAFETY: the two types are toll-free bridged, the range is the string's,
    // and the buffer has space for all of it.
    unsafe {
        let text: &CFString = &*ptr::from_ref(text).cast();
        let all = CFRange {
            location: 0,
            length: len as isize,
        };
        text.characters(all, units.as_mut_ptr());
    }
    String::from_utf16_lossy(&units)
}
