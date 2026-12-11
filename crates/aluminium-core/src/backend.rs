//! The backend trait implemented by each platform crate.

use crate::error::AluError;
use crate::runtime::UiCore;

/// A platform backend: owns the native event loop and applies mutation
/// batches from the [`UiCore`]. See `docs/BACKEND_CONTRACT.md`.
pub trait Backend {
    /// Take over the current thread, drive the UI until quit.
    ///
    /// Implementations must, in order:
    /// 1. call [`UiCore::set_measurer`] with a platform text measurer,
    /// 2. call [`UiCore::init`] and apply the returned mutations,
    /// 3. show the created window(s),
    /// 4. run the native event loop, translating user interactions into
    ///    [`crate::protocol::Event`]s, feeding each to
    ///    [`UiCore::handle_event`], and applying the returned mutations —
    ///    until a `Mutation::Quit` is applied.
    fn run(self, core: UiCore) -> Result<(), AluError>;
}

/// Report a protocol value a backend does not handle.
///
/// Every protocol enum is `#[non_exhaustive]`, so a backend's `match` on one
/// needs a wildcard arm. That arm calls this macro: in debug builds it prints
/// one line to stderr the first time each `(backend, category, variant)` is
/// seen; in release builds it does nothing. Unsupported features must also be
/// declared through [`Capabilities`](crate::protocol::Capabilities) so apps
/// and tests can see them.
///
/// ```ignore
/// match mutation {
///     Mutation::Quit => quit(),
///     other => aluminium_core::unhandled!("appkit", "Mutation", &other),
/// }
/// ```
#[macro_export]
macro_rules! unhandled {
    ($backend:expr, $category:expr, $value:expr) => {
        if cfg!(debug_assertions) {
            $crate::backend::log_unhandled_once($backend, $category, $value);
        }
    };
}

/// Implementation of [`unhandled!`]; call the macro instead so the
/// debug-build check uses the calling crate's profile.
#[doc(hidden)]
pub fn log_unhandled_once(backend: &str, category: &str, value: &dyn std::fmt::Debug) {
    if let Some(message) = first_unhandled_report(backend, category, value) {
        eprintln!("{message}");
    }
}

/// The report line for the first sighting of a `(backend, category,
/// variant)`; `None` once it has been reported. The variant is the leading
/// identifier of the value's `Debug` output, so payloads don't matter.
fn first_unhandled_report(
    backend: &str,
    category: &str,
    value: &dyn std::fmt::Debug,
) -> Option<String> {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

    let debug = format!("{value:?}");
    let variant: String = debug
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    let key = format!("{backend}/{category}/{variant}");
    let mut seen = SEEN
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    seen.insert(key).then(|| {
        format!("aluminium {backend}: unhandled {category} `{variant}` ignored (reported once per variant)")
    })
}

#[cfg(test)]
mod tests {
    use super::first_unhandled_report;
    use crate::protocol::{Prop, WidgetId};

    #[test]
    fn unhandled_reports_each_variant_once_regardless_of_payload() {
        let first = first_unhandled_report("probe", "Prop", &Prop::Text("a".into()));
        assert!(first.is_some_and(|m| m.contains("unhandled Prop `Text`")));
        assert_eq!(
            first_unhandled_report("probe", "Prop", &Prop::Text("b".into())),
            None
        );
        // A different variant, category or backend is reported separately.
        assert!(first_unhandled_report("probe", "Prop", &Prop::Enabled(true)).is_some());
        assert!(first_unhandled_report("probe", "WidgetId", &WidgetId(1)).is_some());
        assert!(first_unhandled_report("other", "Prop", &Prop::Text("a".into())).is_some());
    }
}
