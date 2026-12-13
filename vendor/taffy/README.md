# Vendored taffy 0.12.2 with one cache patch

This is [taffy](https://github.com/DioxusLabs/taffy) 0.12.2 (MIT; upstream
licence and Visly attribution in `LICENSE.md`, upstream readme in
`README.upstream.md`, upstream `rustfmt.toml`), unchanged except for
`src/tree/cache.rs`. Examples
and the lockfile are removed; the `[[example]]` targets are dropped from
`Cargo.toml`.

It is packaged as **`aluminium-taffy` 0.12.2-alu.1** (the library is still
named `taffy`), and aluminium-core depends on it by path and exact version
through the workspace's `taffy` dependency (WS-9 Phase D, approved by the
wave-4 coordinator). A `[patch.crates-io]` in the workspace root would only
reach builds rooted in this repository: an app depending on aluminium-core
resolved registry taffy and lost the fix. `aluminium-core/tests/
downstream_taffy.rs` checks what an app outside the workspace resolves. The
directory is excluded from the workspace, so its lints and tests stay
upstream's; `cargo fmt --all` still formats path dependencies, which is
why upstream's `rustfmt.toml` is kept (with it the code is unchanged). Remove it when aluminium-core moves to a taffy release with the
fix (0.16 rewrote the cache and does not need it; the upgrade is its own
backlog item).

## The problem

taffy's measure cache keeps one entry per *slot*, and the slot depends only
on which dimensions are known and whether the other axis is min-content. The
key compared on lookup also includes the parent's width. A stretched flex
item is measured twice under the same slot with different parent widths:
once with the parent's width known, and once without it, during the
parent's cross-size pass. Each store evicts the other entry, so at every
nesting level the whole subtree is measured again: layout cost doubles per
level of nested stretch containers.

Plain taffy 0.12.2, one leaf in `k` nested `flex-direction: column`
containers (default `align-items: stretch`), measure calls per layout:

| k | 0 | 1 | 2 | 3 | 4 | 5 | 6 |
|---|---|---|---|---|---|---|---|
| 0.12.2 | 4 | 10 | 22 | 46 | 94 | 190 | 382 |
| patched | 4 | 7 | 7 | 7 | 7 | 7 | 7 |

In Aluminium this made a two-field `Form` in six nested columns take 3,368
text measurements, and theme-rs's preview 3.36 million at init (about 6.5 s
per layout in debug). `layout_cost_tests.rs` in aluminium-core pins the flat
count.

## The patch

Each slot gets a second way: storing into an occupied slot moves the old
entry to the second way instead of dropping it, so two parent sizes coexist.
Lookup already scans every entry by key, so it needs no change. The cache
grows from 9 to 18 entries per node.

```diff
--- a/src/tree/cache.rs
+++ b/src/tree/cache.rs
@@ -139,7 +139,8 @@
     /// The cache entry for the node's final layout
     final_layout_entry: Option<CacheEntry<LayoutOutput>>,
     /// The cache entries for the node's preliminary size measurements
-    measure_entries: [Option<CacheEntry<Size<f32>>>; CACHE_SIZE],
+    // ALUMINIUM PATCH: two ways per slot (see vendor/taffy/README.md).
+    measure_entries: [Option<CacheEntry<Size<f32>>>; 2 * CACHE_SIZE],
     /// Tracks if all cache entries are empty
     is_empty: bool,
 }
@@ -153,7 +154,7 @@
 impl Cache {
     /// Create a new empty cache
     pub const fn new() -> Self {
-        Self { final_layout_entry: None, measure_entries: [None; CACHE_SIZE], is_empty: true }
+        Self { final_layout_entry: None, measure_entries: [None; 2 * CACHE_SIZE], is_empty: true }
     }
 
     /// Return the cache slot to cache the current computed result in
@@ -252,7 +253,14 @@
             RunMode::ComputeSize => {
                 self.is_empty = false;
                 let cache_slot = Self::compute_cache_slot(input.known_dimensions, input.available_space);
-                self.measure_entries[cache_slot] = Some(CacheEntry { key, content: layout_output.size });
+                // ALUMINIUM PATCH: the entry a slot held moves to its second
+                // way instead of being dropped, so a node measured under two
+                // parent sizes (a stretched flex item: once with the
+                // parent's width, once without, in the cross-size pass) keeps
+                // both, and nested stretch layouts stay linear in depth.
+                let entry = Some(CacheEntry { key, content: layout_output.size });
+                self.measure_entries[CACHE_SIZE + cache_slot] = self.measure_entries[cache_slot].take();
+                self.measure_entries[cache_slot] = entry;
             }
             RunMode::PerformHiddenLayout => {}
         }
@@ -265,7 +273,7 @@
         }
         self.is_empty = true;
         self.final_layout_entry = None;
-        self.measure_entries = [None; CACHE_SIZE];
+        self.measure_entries = [None; 2 * CACHE_SIZE];
         ClearState::Cleared
     }
 
```
