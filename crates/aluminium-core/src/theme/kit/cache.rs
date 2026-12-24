//! Built themes, kept so a kit is built once (W6-P).
//!
//! [`DesignKit::build_for`] is a pure function of the kit and the
//! platform, and a build is the expensive part of a kit (its colours are
//! solved by contrast searches). So builds are kept in one process-wide
//! list, keyed by the kit (compared with `PartialEq`: a kit holds floats,
//! so it has no `Hash`) and the platform:
//!
//! - **Built-in kits** ([`DesignKit::aluminium`], [`DesignKit::fluent`],
//!   [`DesignKit::graphite`], [`DesignKit::sorbet`], [`DesignKit::paper`])
//!   are kept for the life of the process: at most one entry per kit and
//!   platform, so a preset switch or [`Theme::aluminium`] after the first
//!   costs a lookup and a clone.
//! - **Every other kit** goes into a most-recently-used list of
//!   [`BuildCache::Recent`] entries (8 by default); a build beyond that
//!   evicts the least recently used. The preview, `validate` and the
//!   contrast report of one kit (and every `ThemeScope` showing it) share
//!   one build.
//!
//! The list cannot grow without bound: built-in entries are limited by the
//! number of built-in kits times the number of platforms, the rest by the
//! policy's count. A kit that is not equal to itself (a NaN parameter) is
//! built but never kept, as no lookup could find it again. The only
//! different values `PartialEq` takes as equal are 0.0 and -0.0, which
//! every parameter treats alike, so equal kits build equal themes.
//!
//! [`Theme::aluminium`]: crate::theme::Theme::aluminium

use super::{build, DesignKit};
use crate::theme::{Platform, Theme};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// How [`DesignKit::build`] keeps the themes it builds (see
/// [`DesignKit::set_build_cache`]). The default,
/// `BuildCache::Recent(8)`, keeps every built-in kit's build for the life
/// of the process and the 8 most recently built other kits.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum BuildCache {
    /// Keep the built-in kits' builds, and the given number of other kits'
    /// most recent builds (0 keeps only the built-in kits).
    Recent(usize),
    /// Build every time and keep nothing (built-in kits included).
    /// Choosing it frees every kept build.
    Off,
}

impl BuildCache {
    /// How many builds of other kits than the built-in ones the default
    /// keeps: enough for a playground's live kit and a few recent edits,
    /// or an app's own handful of kits.
    pub const DEFAULT_RECENT: usize = 8;
}

impl Default for BuildCache {
    fn default() -> Self {
        BuildCache::Recent(Self::DEFAULT_RECENT)
    }
}

struct Entry {
    kit: DesignKit,
    platform: Platform,
    theme: Arc<Theme>,
    /// A built-in kit's build: never evicted.
    built_in: bool,
}

struct Cache {
    policy: BuildCache,
    /// Most recently used first.
    entries: Vec<Entry>,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache {
    policy: BuildCache::Recent(BuildCache::DEFAULT_RECENT),
    entries: Vec::new(),
});

/// The cache, even after a panic elsewhere while it was held: every
/// update leaves it consistent (an entry is pushed or removed whole).
fn cache() -> MutexGuard<'static, Cache> {
    CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn built_in(kit: &DesignKit) -> bool {
    [
        DesignKit::aluminium,
        DesignKit::fluent,
        DesignKit::graphite,
        DesignKit::sorbet,
        DesignKit::paper,
    ]
    .iter()
    .any(|make| make() == *kit)
}

impl Cache {
    /// Drop the least recently used non-built-in entries beyond the
    /// policy's count.
    fn trim(&mut self) {
        let keep = match self.policy {
            BuildCache::Recent(n) => n,
            BuildCache::Off => {
                self.entries.clear();
                return;
            }
        };
        let mut others = 0;
        self.entries.retain(|e| {
            if e.built_in {
                return true;
            }
            others += 1;
            others <= keep
        });
    }
}

impl Cache {
    /// The kept build of `kit` for `platform`, now the most recently used.
    fn get(&mut self, kit: &DesignKit, platform: Platform) -> Option<Arc<Theme>> {
        let i = self
            .entries
            .iter()
            .position(|e| e.platform == platform && e.kit == *kit)?;
        let entry = self.entries.remove(i);
        let theme = entry.theme.clone();
        self.entries.insert(0, entry);
        Some(theme)
    }

    /// Keep `theme` as `kit`'s build for `platform`, if the policy keeps
    /// anything and the kit can be found again. Returns the kept build:
    /// `theme`, or one another thread kept first.
    fn put(&mut self, kit: &DesignKit, platform: Platform, theme: Arc<Theme>) -> Arc<Theme> {
        #[allow(clippy::eq_op)] // a NaN parameter makes a kit unequal to itself
        let findable = kit == kit;
        if self.policy == BuildCache::Off || !findable {
            return theme;
        }
        if let Some(kept) = self.get(kit, platform) {
            return kept;
        }
        self.entries.insert(
            0,
            Entry {
                kit: kit.clone(),
                platform,
                theme: theme.clone(),
                built_in: built_in(kit),
            },
        );
        self.trim();
        theme
    }
}

/// `kit` built for `platform`: a kept build if there is one, else a new
/// one (kept as the policy says).
pub(super) fn build(kit: &DesignKit, platform: Platform) -> Arc<Theme> {
    if let Some(theme) = cache().get(kit, platform) {
        return theme;
    }
    // Built without the lock: a build takes a while and must not block
    // other threads' lookups. Two threads missing on the same kit at once
    // both build it; the second `put` finds the first's and returns it.
    let theme = Arc::new(build::build(kit, platform));
    cache().put(kit, platform, theme)
}

pub(super) fn set_policy(policy: BuildCache) {
    let mut cache = cache();
    cache.policy = policy;
    cache.trim();
}

pub(super) fn policy() -> BuildCache {
    cache().policy
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::kit::Neutral;

    fn fresh(policy: BuildCache) -> Cache {
        Cache {
            policy,
            entries: Vec::new(),
        }
    }

    /// (built-in, other) entries.
    fn counts(cache: &Cache) -> (usize, usize) {
        let built_in = cache.entries.iter().filter(|e| e.built_in).count();
        (built_in, cache.entries.len() - built_in)
    }

    fn custom(hue: f32) -> DesignKit {
        DesignKit::new("Custom").neutral(Neutral::tinted(hue, 0.01))
    }

    fn put(cache: &mut Cache, kit: &DesignKit, platform: Platform) -> Arc<Theme> {
        let theme = Arc::new(build::build(kit, platform));
        cache.put(kit, platform, theme)
    }

    #[test]
    fn custom_kits_are_bounded_most_recently_used_first() {
        let mut cache = fresh(BuildCache::Recent(3));
        for hue in 0..10 {
            put(&mut cache, &custom(hue as f32 * 10.0), Platform::MacOS);
            assert!(counts(&cache).1 <= 3);
        }
        assert_eq!(counts(&cache), (0, 3));
        // The three most recent are kept; using the oldest of them makes
        // it the newest, so the next build evicts the one after it.
        assert!(cache.get(&custom(60.0), Platform::MacOS).is_none());
        assert!(cache.get(&custom(70.0), Platform::MacOS).is_some());
        put(&mut cache, &custom(200.0), Platform::MacOS);
        assert!(cache.get(&custom(70.0), Platform::MacOS).is_some());
        assert!(cache.get(&custom(80.0), Platform::MacOS).is_none());
        assert!(cache.get(&custom(90.0), Platform::MacOS).is_some());
    }

    #[test]
    fn built_in_kits_are_kept_whatever_the_custom_traffic() {
        let mut cache = fresh(BuildCache::Recent(2));
        let platforms = [Platform::MacOS, Platform::Windows, Platform::Linux];
        let presets = [
            DesignKit::aluminium(),
            DesignKit::fluent(),
            DesignKit::graphite(),
            DesignKit::sorbet(),
            DesignKit::paper(),
        ];
        for _ in 0..2 {
            for kit in &presets {
                for platform in platforms {
                    put(&mut cache, kit, platform);
                }
            }
            for hue in 0..20 {
                put(&mut cache, &custom(hue as f32), Platform::Linux);
            }
        }
        // One entry per built-in kit and platform, however often built.
        assert_eq!(counts(&cache), (15, 2));
        for kit in &presets {
            for platform in platforms {
                assert!(
                    cache.get(kit, platform).is_some(),
                    "{} {platform:?}",
                    kit.name
                );
            }
        }
        // Recent(0) keeps only the built-in kits; Off keeps nothing.
        cache.policy = BuildCache::Recent(0);
        cache.trim();
        assert_eq!(counts(&cache), (15, 0));
        cache.policy = BuildCache::Off;
        cache.trim();
        assert_eq!(counts(&cache), (0, 0));
        put(&mut cache, &presets[0], Platform::MacOS);
        assert_eq!(counts(&cache), (0, 0));
    }

    #[test]
    fn a_kit_unequal_to_itself_is_built_but_never_kept() {
        let mut cache = fresh(BuildCache::default());
        let mut kit = custom(10.0);
        kit.radius.base = f32::NAN;
        let theme = put(&mut cache, &kit, Platform::MacOS);
        assert_eq!(*theme, build::build(&kit, Platform::MacOS));
        assert_eq!(counts(&cache), (0, 0));
    }

    #[test]
    fn the_same_kit_on_another_platform_is_another_build() {
        let mut cache = fresh(BuildCache::default());
        let kit = custom(10.0);
        let mac = put(&mut cache, &kit, Platform::MacOS);
        let windows = put(&mut cache, &kit, Platform::Windows);
        assert_ne!(mac.idiom, windows.idiom);
        assert!(Arc::ptr_eq(
            &mac,
            &cache.get(&kit, Platform::MacOS).unwrap()
        ));
        assert!(Arc::ptr_eq(
            &windows,
            &cache.get(&kit, Platform::Windows).unwrap()
        ));
    }

    /// Through the public API: a kept build equals a fresh one for every
    /// built-in kit on every platform; a built-in kit's second build is
    /// the first one's; `Off` builds every time and `Recent` keeps again.
    /// One test, as the policy is process-wide.
    #[test]
    fn kept_builds_equal_fresh_ones_and_the_policy_applies() {
        let platforms = [Platform::MacOS, Platform::Windows, Platform::Linux];
        for kit in crate::theme::kit::built_in_kits() {
            for platform in platforms {
                let fresh = build::build(&kit, platform);
                assert_eq!(kit.build_for(platform), fresh, "{} {platform:?}", kit.name);
                assert_eq!(kit.build_for(platform), fresh, "{} {platform:?}", kit.name);
            }
        }
        assert_eq!(DesignKit::build_cache(), BuildCache::default());
        let kit = DesignKit::sorbet();
        let first = super::build(&kit, Platform::Linux);
        assert!(Arc::ptr_eq(&first, &super::build(&kit, Platform::Linux)));
        DesignKit::set_build_cache(BuildCache::Off);
        assert_eq!(DesignKit::build_cache(), BuildCache::Off);
        let off = super::build(&kit, Platform::Linux);
        assert!(!Arc::ptr_eq(&first, &off));
        assert_eq!(*first, *off);
        assert!(!Arc::ptr_eq(&off, &super::build(&kit, Platform::Linux)));
        DesignKit::set_build_cache(BuildCache::default());
        let again = super::build(&kit, Platform::Linux);
        assert!(Arc::ptr_eq(&again, &super::build(&kit, Platform::Linux)));
        assert_eq!(*again, *first);
    }

    #[test]
    fn kits_differing_only_in_the_sign_of_zero_build_equal_themes() {
        let mut negative = DesignKit::new("Zeros");
        negative.neutral.hue = -0.0;
        negative.neutral.chroma = -0.0;
        negative.neutral.contrast = -0.0;
        negative.radius.base = -0.0;
        negative.stroke.contrast = -0.0;
        negative.focus_ring.offset = -0.0;
        let mut positive = negative.clone();
        positive.neutral.hue = 0.0;
        positive.neutral.chroma = 0.0;
        positive.neutral.contrast = 0.0;
        positive.radius.base = 0.0;
        positive.stroke.contrast = 0.0;
        positive.focus_ring.offset = 0.0;
        assert_eq!(negative, positive);
        for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
            assert_eq!(
                build::build(&negative, platform),
                build::build(&positive, platform)
            );
        }
    }
}
