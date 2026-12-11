//! Source maps for type-stripped modules, so stack traces point at the
//! TypeScript source rather than the generated JavaScript.
//!
//! oxc re-prints the AST when it strips types, so generated lines drift from
//! the source (a removed `interface` shifts everything below it). Every
//! module transpiled for execution registers a [`LineMap`] under its module
//! name (the canonical path QuickJS puts in stack frames), and
//! [`rewrite_stack`] maps `file:line:col` frame locations back through it.
//! JavaScript modules are executed verbatim and need no map.
//!
//! Maps belong to an *owner*, the engine that loaded the module: two apps
//! loaded on one thread may load different versions of the same path, and
//! each must keep mapping through its own.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// One generated → original position pair. Lines and columns are 0-based,
/// as in the source map format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Mapping {
    dst_line: u32,
    dst_col: u32,
    src_line: u32,
    src_col: u32,
}

/// A compact generated → original position index for one module.
#[derive(Clone, Debug, Default)]
pub(crate) struct LineMap {
    /// Sorted by generated position.
    mappings: Vec<Mapping>,
}

impl LineMap {
    /// Build from `(dst_line, dst_col, src_line, src_col)` tuples, 0-based.
    pub(crate) fn from_tokens(tokens: impl IntoIterator<Item = (u32, u32, u32, u32)>) -> Self {
        let mut mappings: Vec<Mapping> = tokens
            .into_iter()
            .map(|(dst_line, dst_col, src_line, src_col)| Mapping {
                dst_line,
                dst_col,
                src_line,
                src_col,
            })
            .collect();
        mappings.sort_unstable();
        mappings.dedup_by_key(|m| (m.dst_line, m.dst_col));
        LineMap { mappings }
    }

    /// Map a 1-based generated `(line, col)` to the 1-based original
    /// position. Picks the closest mapping at or before the column on the
    /// same generated line; failing that, the first mapping on the line;
    /// failing that, the closest mapping before the line.
    pub(crate) fn original(&self, line: u32, col: u32) -> Option<(u32, u32)> {
        let dst_line = line.checked_sub(1)?;
        let dst_col = col.saturating_sub(1);
        let at = self
            .mappings
            .partition_point(|m| (m.dst_line, m.dst_col) <= (dst_line, dst_col));
        let before = at.checked_sub(1).map(|i| self.mappings[i]);
        let chosen = match before {
            Some(m) if m.dst_line == dst_line => Some(m),
            _ => match self.mappings.get(at) {
                Some(m) if m.dst_line == dst_line => Some(*m),
                _ => before,
            },
        }?;
        Some((chosen.src_line + 1, chosen.src_col + 1))
    }
}

/// Identifies the engine that owns a set of maps (its QuickJS context
/// address; engines are pinned for the thread's life, so it is never
/// reused).
pub(crate) type Owner = usize;

thread_local! {
    /// Maps of every transpiled module on this thread, by owner and module
    /// name. The QuickJS runtime is thread-bound, so its stack frames are
    /// too.
    static MAPS: RefCell<HashMap<(Owner, String), Rc<LineMap>>> = RefCell::new(HashMap::new());
}

/// Register `owner`'s map for a module about to be executed under `name`.
pub(crate) fn register(owner: Owner, name: &str, map: LineMap) {
    MAPS.with(|maps| {
        maps.borrow_mut()
            .insert((owner, name.to_string()), Rc::new(map));
    });
}

fn lookup(owner: Owner, name: &str) -> Option<Rc<LineMap>> {
    MAPS.with(|maps| maps.borrow().get(&(owner, name.to_string())).cloned())
}

/// Rewrite the `file:line:col` location of every stack frame whose file has
/// a registered map. Frames of unmapped files (plain JavaScript, the
/// built-in `aluminium` module, `native`) pass through unchanged.
pub(crate) fn rewrite_stack(owner: Owner, stack: &str) -> String {
    let mut out = String::with_capacity(stack.len());
    for (i, line) in stack.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&rewrite_frame(owner, line));
    }
    out
}

/// QuickJS frames look like `    at name (file:line:col)` or
/// `    at file:line:col`. A path may itself contain parentheses
/// (`folder (copy)/app.ts`), so no single `(` can be trusted as the
/// delimiter: each candidate start — after `at `, then after every `(`
/// from left to right — is tried, and the first whose location names a
/// file with a registered map wins.
fn rewrite_frame(owner: Owner, line: &str) -> String {
    let trimmed = line.trim_start();
    if !trimmed.starts_with("at ") {
        return line.to_string();
    }
    let after_at = line.len() - trimmed.len() + 3;
    let parenthesized = line.ends_with(')');
    let candidates = std::iter::once((after_at, line.len())).chain(
        line.match_indices('(')
            .filter(|_| parenthesized)
            .map(|(open, _)| (open + 1, line.len() - 1)),
    );
    for (start, end) in candidates {
        if start > end {
            continue;
        }
        if let Some(mapped) = map_location(owner, &line[start..end]) {
            return format!("{}{}{}", &line[..start], mapped, &line[end..]);
        }
    }
    line.to_string()
}

/// Map `file:line:col` (or `file:line`) through the file's registered map.
fn map_location(owner: Owner, location: &str) -> Option<String> {
    let mut parts = location.rsplitn(3, ':');
    let last: u32 = parts.next()?.parse().ok()?;
    let middle = parts.next()?;
    let (file, line, col) = match (middle.parse::<u32>(), parts.next()) {
        (Ok(line), Some(file)) => (file, line, Some(last)),
        // `file:line` — the "middle" part is the file.
        _ => {
            let file = location.rsplit_once(':')?.0;
            (file, last, None)
        }
    };
    let map = lookup(owner, file)?;
    let (src_line, src_col) = map.original(line, col.unwrap_or(1))?;
    Some(match col {
        Some(_) => format!("{file}:{src_line}:{src_col}"),
        None => format!("{file}:{src_line}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_OWNER: Owner = 0;

    fn map() -> LineMap {
        // Generated line 0 ← source line 7; generated line 2 has two
        // mappings, to source lines 9 and 10.
        LineMap::from_tokens([(0, 0, 7, 0), (2, 1, 9, 2), (2, 10, 10, 4)])
    }

    #[test]
    fn maps_to_the_closest_mapping_on_the_same_line() {
        let m = map();
        assert_eq!(m.original(1, 1), Some((8, 1)));
        assert_eq!(m.original(3, 2), Some((10, 3)));
        assert_eq!(m.original(3, 9), Some((10, 3)));
        assert_eq!(m.original(3, 11), Some((11, 5)));
        assert_eq!(m.original(3, 99), Some((11, 5)));
    }

    #[test]
    fn falls_back_to_the_first_mapping_on_the_line_then_the_previous_one() {
        let m = map();
        // Column before the first mapping on generated line 3.
        assert_eq!(m.original(3, 1), Some((10, 3)));
        // A generated line with no mappings uses the closest earlier one.
        assert_eq!(m.original(2, 5), Some((8, 1)));
        assert_eq!(m.original(0, 1), None);
    }

    #[test]
    fn rewrites_only_registered_frames() {
        register(TEST_OWNER, "/tmp/sourcemap-test/app.ts", map());
        let stack = "    at boom (/tmp/sourcemap-test/app.ts:3:2)\n    \
                     at <anonymous> (/tmp/sourcemap-test/app.ts:1:1)\n    \
                     at /tmp/sourcemap-test/app.ts:3:11\n    \
                     at helper (/tmp/sourcemap-test/lib.js:3:2)\n    \
                     at map (native)";
        assert_eq!(
            rewrite_stack(TEST_OWNER, stack),
            "    at boom (/tmp/sourcemap-test/app.ts:10:3)\n    \
             at <anonymous> (/tmp/sourcemap-test/app.ts:8:1)\n    \
             at /tmp/sourcemap-test/app.ts:11:5\n    \
             at helper (/tmp/sourcemap-test/lib.js:3:2)\n    \
             at map (native)"
        );
    }

    #[test]
    fn rewrites_frames_whose_path_contains_parentheses() {
        register(TEST_OWNER, "/tmp/folder (copy)/app.ts", map());
        assert_eq!(
            rewrite_stack(TEST_OWNER, "    at f (/tmp/folder (copy)/app.ts:3:2)"),
            "    at f (/tmp/folder (copy)/app.ts:10:3)"
        );
        register(TEST_OWNER, "/tmp/a(b/app.ts", map());
        assert_eq!(
            rewrite_stack(TEST_OWNER, "    at <anonymous> (/tmp/a(b/app.ts:3:11)"),
            "    at <anonymous> (/tmp/a(b/app.ts:11:5)",
            "an unbalanced parenthesis in the path"
        );
        assert_eq!(
            rewrite_stack(TEST_OWNER, "    at /tmp/folder (copy)/app.ts:1:1"),
            "    at /tmp/folder (copy)/app.ts:8:1",
            "an anonymous frame without parentheses"
        );
    }

    #[test]
    fn maps_are_kept_per_owner() {
        register(1, "/tmp/sourcemap-owner/app.ts", map());
        register(
            2,
            "/tmp/sourcemap-owner/app.ts",
            LineMap::from_tokens([(0, 0, 40, 0)]),
        );
        let frame = "    at f (/tmp/sourcemap-owner/app.ts:1:1)";
        assert_eq!(
            rewrite_stack(1, frame),
            "    at f (/tmp/sourcemap-owner/app.ts:8:1)"
        );
        assert_eq!(
            rewrite_stack(2, frame),
            "    at f (/tmp/sourcemap-owner/app.ts:41:1)"
        );
        assert_eq!(rewrite_stack(3, frame), frame, "an owner with no map");
    }

    #[test]
    fn handles_windows_paths_and_line_only_locations() {
        register(TEST_OWNER, r"C:\proj\app.ts", map());
        assert_eq!(
            rewrite_stack(TEST_OWNER, r"    at f (C:\proj\app.ts:3:11)"),
            r"    at f (C:\proj\app.ts:11:5)"
        );
        assert_eq!(
            rewrite_stack(TEST_OWNER, r"    at f (C:\proj\app.ts:3)"),
            r"    at f (C:\proj\app.ts:10)"
        );
    }
}
