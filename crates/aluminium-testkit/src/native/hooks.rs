//! How a backend's test driver supplies the conformance inputs and the
//! accessibility dump, without the backend depending on the test kit.
//!
//! The test kit depends on the backends, so a backend cannot implement a
//! test-kit trait. Instead, a driver offers each capability as an
//! **inherent public method** with the name and parameters below, and the
//! test kit calls it by name. Until a driver has the method, the call
//! resolves to the fallback in [`DriverHooks`], which refuses, so the
//! scenarios that need it fail and are listed as expected failures. Rust
//! resolves an inherent method before a trait method of the same name, so
//! adding the method to the driver is all a backend does; nothing in the
//! test kit changes.
//!
//! | Inherent method on the driver | Used for |
//! |---|---|
//! | `fn a11y_tree(&self) -> String` | [`Step::A11y`](crate::Step::A11y): the platform tree in the [`crate::a11y`] format |
//! | `fn key_press(&mut self, window: WindowId, key: Key, modifiers: Modifiers)` | [`Step::Key`](crate::Step::Key), through the platform's key event delivery |
//! | `fn compose_text(&mut self, id: WidgetId, text: &str)` | [`Step::Compose`](crate::Step::Compose): set marked text through the input method path |
//! | `fn commit_composition(&mut self, id: WidgetId, text: &str)` | [`Step::CommitComposition`](crate::Step::CommitComposition) |
//! | `fn cancel_composition(&mut self, id: WidgetId)` | [`Step::CancelComposition`](crate::Step::CancelComposition) |
//! | `fn simulate_scale(&mut self, window: WindowId, scale: f32)` | [`Step::Scale`](crate::Step::Scale) |
//! | `fn simulate_system_appearance(&mut self, appearance: Option<Appearance>)` | [`Step::SystemAppearance`](crate::Step::SystemAppearance) |
//! | `fn cancel_file_dialogs(&mut self)` | [`Step::CancelFileDialogs`](crate::Step::CancelFileDialogs) |
//!
//! Each may instead return `Result<(), String>` (`Result<String, String>`
//! for `a11y_tree`) to report that it could not act. The receiver must be
//! exactly as shown (`&self` or `&mut self`): with another receiver the
//! fallback may still win. A method that exists but is never used shows
//! up as its scenarios still failing with the fallback's message
//! ("... has no `key_press`"), never as a silent pass.
//!
//! When the core's `BackendTestDriver` gains these methods (a request to
//! WS-1), this indirection goes away.

use aluminium_core::{Appearance, Key, Modifiers, WidgetId, WindowId};

/// The fallbacks: each refuses, naming the method the driver lacks.
pub trait DriverHooks {
    fn a11y_tree(&self) -> Result<String, String> {
        Err(missing("a11y_tree(&self) -> String"))
    }
    fn key_press(
        &mut self,
        window: WindowId,
        key: Key,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        let _ = (window, key, modifiers);
        Err(missing("key_press(&mut self, WindowId, Key, Modifiers)"))
    }
    fn compose_text(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        let _ = (id, text);
        Err(missing("compose_text(&mut self, WidgetId, &str)"))
    }
    fn commit_composition(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        let _ = (id, text);
        Err(missing("commit_composition(&mut self, WidgetId, &str)"))
    }
    fn cancel_composition(&mut self, id: WidgetId) -> Result<(), String> {
        let _ = id;
        Err(missing("cancel_composition(&mut self, WidgetId)"))
    }
    fn simulate_scale(&mut self, window: WindowId, scale: f32) -> Result<(), String> {
        let _ = (window, scale);
        Err(missing("simulate_scale(&mut self, WindowId, f32)"))
    }
    fn simulate_system_appearance(&mut self, appearance: Option<Appearance>) -> Result<(), String> {
        let _ = appearance;
        Err(missing(
            "simulate_system_appearance(&mut self, Option<Appearance>)",
        ))
    }
    fn cancel_file_dialogs(&mut self) -> Result<(), String> {
        Err(missing("cancel_file_dialogs(&mut self)"))
    }
}

fn missing(signature: &str) -> String {
    format!("the test driver has no `{signature}` (see aluminium_testkit::native::hooks)")
}

/// What a hook may return: nothing (it acted), a value, or a `Result`.
pub trait HookOutput<T> {
    fn into_hook(self) -> Result<T, String>;
}

impl HookOutput<()> for () {
    fn into_hook(self) -> Result<(), String> {
        Ok(())
    }
}

impl HookOutput<String> for String {
    fn into_hook(self) -> Result<String, String> {
        Ok(self)
    }
}

impl<T> HookOutput<T> for Result<T, String> {
    fn into_hook(self) -> Result<T, String> {
        self
    }
}

/// The hook-backed half of [`TestDriverExt`](crate::TestDriverExt):
/// `input` and `accessibility_dump`, calling the hooks on the field
/// `$inner` of `self`. It must expand where `$inner` has a concrete type,
/// so that inherent methods are found.
macro_rules! hooked_methods {
    ($inner:ident) => {
        fn input(&mut self, input: &$crate::Input) -> Result<(), String> {
            #[allow(unused_imports)]
            use $crate::native::hooks::DriverHooks as _;
            use $crate::native::hooks::HookOutput as _;
            use $crate::Input;
            match input {
                Input::Key {
                    window,
                    key,
                    modifiers,
                } => self.$inner.key_press(*window, *key, *modifiers).into_hook(),
                Input::Compose { id, text } => self.$inner.compose_text(*id, text).into_hook(),
                Input::CommitComposition { id, text } => {
                    self.$inner.commit_composition(*id, text).into_hook()
                }
                Input::CancelComposition { id } => self.$inner.cancel_composition(*id).into_hook(),
                Input::Scale { window, scale } => {
                    self.$inner.simulate_scale(*window, *scale).into_hook()
                }
                Input::SystemAppearance(appearance) => self
                    .$inner
                    .simulate_system_appearance(Some(*appearance))
                    .into_hook(),
                Input::CancelFileDialogs => self.$inner.cancel_file_dialogs().into_hook(),
            }
        }

        fn accessibility_dump(&self) -> Result<String, String> {
            #[allow(unused_imports)]
            use $crate::native::hooks::DriverHooks as _;
            use $crate::native::hooks::HookOutput as _;
            self.$inner.a11y_tree().into_hook()
        }
    };
}
pub(crate) use hooked_methods;

#[cfg(test)]
mod tests {
    //! The resolution rule the hooks rely on.

    use super::*;
    use crate::{Input, TestDriverExt, WindowAction, WindowReadback};
    use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
    use std::time::Duration;

    /// A driver that implements two hooks itself.
    #[derive(Default)]
    struct Capable {
        keys: Vec<Key>,
    }
    impl Capable {
        pub fn a11y_tree(&self) -> String {
            "window \"w\"\n".to_string()
        }
        pub fn key_press(&mut self, _: WindowId, key: Key, _: Modifiers) {
            self.keys.push(key);
        }
        pub fn cancel_file_dialogs(&mut self) -> Result<(), String> {
            Err("no panel is open".into())
        }
    }
    impl DriverHooks for Capable {}

    /// A driver that implements none.
    struct Bare;
    impl DriverHooks for Bare {}

    struct Wrap<D> {
        inner: D,
    }

    macro_rules! ext_for {
        ($ty:ty) => {
            impl BackendTestDriver for Wrap<$ty> {
                fn pump(&mut self, _: Duration) {}
                fn snapshot(&self, _: aluminium_core::WidgetId) -> Option<WidgetSnapshot> {
                    None
                }
                fn perform(&mut self, _: aluminium_core::WidgetId, _: NativeAction) {}
            }
            impl TestDriverExt for Wrap<$ty> {
                fn perform_window(&mut self, _: WindowId, _: &WindowAction) {}
                fn window(&self, _: WindowId) -> WindowReadback {
                    WindowReadback::Unverifiable
                }
                hooked_methods!(inner);
            }
        };
    }
    ext_for!(Capable);
    ext_for!(Bare);

    #[test]
    fn inherent_methods_win_over_the_fallbacks() {
        let mut capable = Wrap {
            inner: Capable::default(),
        };
        let key = Input::Key {
            window: WindowId(1),
            key: Key::Enter,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(capable.input(&key), Ok(()));
        assert_eq!(capable.inner.keys, [Key::Enter]);
        assert_eq!(capable.accessibility_dump().unwrap(), "window \"w\"\n");
        assert_eq!(
            capable.input(&Input::CancelFileDialogs),
            Err("no panel is open".to_string())
        );
        // Not implemented: the fallback refuses.
        let scale = Input::Scale {
            window: WindowId(1),
            scale: 2.0,
        };
        assert!(capable
            .input(&scale)
            .unwrap_err()
            .contains("simulate_scale"));
    }

    #[test]
    fn a_driver_without_hooks_refuses_every_input() {
        let mut bare = Wrap { inner: Bare };
        assert!(bare
            .accessibility_dump()
            .unwrap_err()
            .contains("has no `a11y_tree(&self) -> String`"));
        for input in [
            Input::Key {
                window: WindowId(1),
                key: Key::Tab,
                modifiers: Modifiers::NONE,
            },
            Input::Compose {
                id: aluminium_core::WidgetId(1),
                text: "x".into(),
            },
            Input::CommitComposition {
                id: aluminium_core::WidgetId(1),
                text: "x".into(),
            },
            Input::CancelComposition {
                id: aluminium_core::WidgetId(1),
            },
            Input::Scale {
                window: WindowId(1),
                scale: 2.0,
            },
            Input::SystemAppearance(Appearance::Dark),
            Input::CancelFileDialogs,
        ] {
            let error = bare.input(&input).unwrap_err();
            assert!(
                error.contains("the test driver has no"),
                "{input:?}: {error}"
            );
        }
    }
}
