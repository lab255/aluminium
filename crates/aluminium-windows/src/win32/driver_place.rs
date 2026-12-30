//! What the first composition in a process that has no input method of its own
//! leaves in the user's registry. The test driver runs on people's own
//! machines, so it takes it away again.

use windows::core::{w, PCWSTR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteTreeW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
};

/// Where Windows keeps the place of its default composition window.
const KEY: PCWSTR = w!("Software\\Microsoft\\CTF\\CUAS");

/// Takes the key away when dropped, if there was none before.
pub(super) struct Place {
    there: bool,
}

impl Place {
    pub(super) fn keep() -> Self {
        Place {
            there: Self::there(),
        }
    }

    pub(super) fn there() -> bool {
        let mut key = HKEY::default();
        // SAFETY: the key is valid for the write, and closed.
        unsafe {
            let there = RegOpenKeyExW(HKEY_CURRENT_USER, KEY, None, KEY_READ, &mut key).is_ok();
            if there {
                let _ = RegCloseKey(key);
            }
            there
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if !self.there {
            // SAFETY: a key that came while this lived, if any.
            let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, KEY) };
        }
    }
}
