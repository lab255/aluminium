//! The versions of an app's own files: text, digests, which files a version
//! may change, and how a module finds another. Every host resolves through
//! here, so an app loads the same way on QuickJS, Node and Bun.

use super::{DevError, ErrorKind, Place};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// The files of a version, by path: relative to the root, with `/`.
pub(crate) type Files = BTreeMap<String, Arc<str>>;

/// One attempt to run the app: its files as text, whatever became of it.
#[derive(Clone, Default)]
pub(crate) struct Version {
    pub files: Files,
    /// Files a change set removed: they are not read from the disk again.
    pub removed: BTreeSet<String>,
    /// The pinned modules it imported, with the digest they had.
    pub pinned: BTreeMap<String, String>,
    /// The files whose text a client gave, and which the disk may not have.
    pub given: BTreeSet<String>,
    /// What its imports led to so far, or would have if it were not removed.
    pub reached: BTreeSet<String>,
}

impl Version {
    /// The files as they are for the next version, which nothing imports yet.
    pub fn next(&self) -> Version {
        Version {
            pinned: BTreeMap::new(),
            reached: BTreeSet::new(),
            ..self.clone()
        }
    }

    /// Give the file `path`, a canonical one, a text, or remove it.
    pub fn set(&mut self, path: &str, text: Option<&str>) {
        match text {
            Some(text) => {
                self.removed.remove(path);
                self.files.insert(path.into(), text.into());
                self.given.insert(path.into());
            }
            None => {
                self.files.remove(path);
                self.given.remove(path);
                self.removed.insert(path.into());
            }
        }
    }

    /// It has loaded: forget the files that it no longer imports. Those that
    /// a client gave stay: an `import()` may ask for them later, and the disk
    /// may not have them.
    pub fn settle(&mut self) {
        let Version {
            files,
            given,
            reached,
            ..
        } = self;
        files.retain(|path, _| reached.contains(path) || given.contains(path));
    }

    /// The version's name: SHA-256, in hex, of its files in path order, each
    /// as `path NUL sha256(text) LF`.
    pub fn digest(&self) -> String {
        let mut all = Sha256::new();
        for (path, text) in &self.files {
            all.update(path.as_bytes());
            all.update([0]);
            all.update(text_digest(text).as_bytes());
            all.update(b"\n");
        }
        hex(&all.finalize())
    }
}

/// SHA-256 of a file's text, in hex.
pub fn text_digest(text: &str) -> String {
    hex(&Sha256::digest(text.as_bytes()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What may be left out at the end of a module's name, in the order it is tried.
const ENDS: [&str; 4] = [".ts", ".js", ".tsx", ".jsx"];

/// Whether a file with this name can be a module that is replaced.
pub(crate) fn is_module(path: &str) -> bool {
    [".ts", ".mts", ".tsx", ".js", ".mjs", ".jsx"]
        .iter()
        .any(|end| path.ends_with(end))
}

/// `path` as a version names it: relative, with `/`, and without `.` and
/// `..`. `None` if it is not inside the root.
pub(crate) fn inside(path: &str) -> Option<String> {
    if path.contains('\0') || path.contains('\\') || path.contains(':') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    if path.starts_with('/') {
        return None;
    }
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Whether the glob `pattern` matches `path`: `*` is any text without a
/// `/`, `**` any text, `?` one character that is not a `/`.
pub(crate) fn glob(pattern: &str, path: &str) -> bool {
    fn matches(pattern: &[u8], path: &[u8]) -> bool {
        match pattern {
            [] => path.is_empty(),
            // `src/**/a.ts` is also `src/a.ts`.
            [b'*', b'*', b'/', rest @ ..] => {
                matches(rest, path)
                    || (0..path.len()).any(|i| path[i] == b'/' && matches(rest, &path[i + 1..]))
            }
            [b'*', b'*', rest @ ..] => (0..=path.len()).any(|i| matches(rest, &path[i..])),
            [b'*', rest @ ..] => {
                let end = path.iter().position(|&c| c == b'/').unwrap_or(path.len());
                (0..=end).any(|i| matches(rest, &path[i..]))
            }
            [b'?', rest @ ..] => {
                matches!(path, [c, ..] if *c != b'/') && {
                    // One character, however many bytes it takes.
                    let next = (1..path.len()).find(|&i| path[i] & 0xC0 != 0x80);
                    matches(rest, &path[next.unwrap_or(path.len())..])
                }
            }
            [c, rest @ ..] => path.first() == Some(c) && matches(rest, &path[1..]),
        }
    }
    matches(pattern.as_bytes(), path.as_bytes())
}

/// The root of an app's files, and which of them stay as they were loaded.
#[derive(Clone, Default)]
pub(crate) struct Root {
    pub dir: PathBuf,
    pub pinned: Vec<String>,
    /// The disk takes `App.ts` and `app.ts` for one file.
    pub ignores_case: bool,
}

/// The one name of a file, however it was spelled.
pub(crate) struct Canonical {
    /// Relative to the root: links are followed, and letters are in the case
    /// that the disk has them in.
    pub path: String,
    /// It is behind a link that leads out of the root (`path` is the link's):
    /// the host loads it once.
    pub outside: bool,
}

/// What an import leads to.
pub(crate) enum Found {
    /// A module of the version, by its path.
    Module(String),
    /// A file the host loads itself, once: a pinned one, or no module.
    File(PathBuf),
    /// Nothing, at these paths.
    Nothing(Vec<String>),
}

impl Root {
    pub fn is_pinned(&self, path: &str) -> bool {
        self.pinned.iter().any(|p| glob(p, path))
    }

    pub fn file(&self, path: &str) -> PathBuf {
        path.split('/')
            .fold(self.dir.clone(), |dir, part| dir.join(part))
    }

    /// The one name of the file `path`; `None` if `path` leads out of the
    /// root. Everything that names a file is compared by this. Of a file that
    /// is not there, the directory that is counts.
    pub fn canonical(&self, version: &Version, path: &str) -> Option<Canonical> {
        let given = inside(path)?;
        let mut there: Vec<&str> = given.split('/').collect();
        let mut missing = Vec::new();
        let found = loop {
            let at = there.iter().fold(self.dir.clone(), |dir, p| dir.join(p));
            if let Ok(real) = at.canonicalize() {
                break real;
            }
            // A link to something that is not there may lead anywhere.
            if at.symlink_metadata().is_ok_and(|m| m.is_symlink()) {
                return Some(Canonical {
                    path: given,
                    outside: true,
                });
            }
            match there.pop() {
                Some(part) => missing.insert(0, part.to_string()),
                None => break self.dir.clone(),
            }
        };
        let Ok(found) = found.strip_prefix(&self.dir) else {
            return Some(Canonical {
                path: given,
                outside: true,
            });
        };
        let is_there = missing.is_empty();
        let parts = found.iter().map(|p| p.to_string_lossy().into_owned());
        let mut path = parts.chain(missing).collect::<Vec<_>>().join("/");
        // No disk says how this one is written, but the version may know.
        if !is_there && self.ignores_case {
            let mut known = version.files.keys().chain(&version.removed);
            if let Some(known) = known.find(|k| k.to_lowercase() == path.to_lowercase()) {
                path.clone_from(known);
            }
        }
        Some(Canonical {
            path,
            outside: false,
        })
    }

    /// The text of `path`, a canonical one, in `version`. A file on the disk that the version
    /// does not know joins it.
    pub fn read(&self, version: &mut Version, path: &str) -> Option<Arc<str>> {
        if version.files.contains_key(path) || version.removed.contains(path) {
            version.reached.insert(path.into());
            return version.files.get(path).cloned();
        }
        // A link that leads out of the root is no file of the app.
        let is = self.canonical(version, path)?;
        if is.outside || is.path != path {
            return None;
        }
        let text: Arc<str> = std::fs::read_to_string(self.file(path)).ok()?.into();
        version.files.insert(path.into(), text.clone());
        version.reached.insert(path.into());
        Some(text)
    }

    /// The module that `specifier` (`./x`, `../x.ts`) names in `from`: as it
    /// is written, then with each of [`ENDS`]. With `js_is_ts` a name written
    /// with `.js` or `.jsx` is also that of the TypeScript it would be compiled
    /// from: Bun takes it so without dev mode too, and no other host does.
    pub fn resolve(
        &self,
        version: &mut Version,
        from: &str,
        specifier: &str,
        js_is_ts: bool,
    ) -> Found {
        let dir = from.rsplit_once('/').map_or("", |(dir, _)| dir);
        let Some(base) = inside(format!("{dir}/{specifier}").trim_start_matches('/')) else {
            // Outside the root: the host's own business, if it is there.
            let file = self.file(dir).join(specifier);
            for end in [""].into_iter().chain(ENDS) {
                let mut name = file.clone().into_os_string();
                name.push(end);
                if let Ok(file) = PathBuf::from(name).canonicalize() {
                    if file.is_file() {
                        return Found::File(file);
                    }
                }
            }
            return Found::Nothing(vec![normal(&file).display().to_string()]);
        };
        let mut tried = vec![base.clone()];
        if base
            .rsplit('/')
            .next()
            .is_some_and(|name| !name.contains('.'))
            || !is_module(&base)
        {
            tried.extend(ENDS.map(|end| format!("{base}{end}")));
        } else if js_is_ts {
            if let Some(stem) = base.strip_suffix(".js") {
                tried.extend([format!("{stem}.ts"), format!("{stem}.tsx")]);
            } else if let Some(stem) = base.strip_suffix(".jsx") {
                tried.push(format!("{stem}.tsx"));
            }
        }
        for path in &mut tried {
            let Some(is) = self.canonical(version, path) else {
                continue;
            };
            path.clone_from(&is.path);
            let file = self.file(path);
            // What the app does not replace: pinned, or behind a link that
            // leads out of the root.
            let stays = is.outside || self.is_pinned(path);
            if stays && !version.removed.contains(path) && file.is_file() {
                if is_module(path) {
                    let text = std::fs::read_to_string(&file).unwrap_or_default();
                    version.pinned.insert(path.clone(), text_digest(&text));
                }
                return Found::File(file);
            }
            if stays {
                continue;
            }
            if is_module(path) {
                if self.read(version, path).is_some() {
                    return Found::Module(path.clone());
                }
            } else if file.is_file() {
                return Found::File(file);
            }
        }
        Found::Nothing(tried)
    }

    /// The name by which to import the file that `specifier`, which led to
    /// nothing in `from`, may have meant: `./Row.tsx` for `./Row.js`.
    pub fn nearby(&self, version: &Version, from: &str, specifier: &str) -> Option<String> {
        let stem = ENDS.iter().find_map(|end| specifier.strip_suffix(end))?;
        let dir = from.rsplit_once('/').map_or("", |(dir, _)| dir);
        [".ts", ".tsx", ".js", ".jsx"].iter().find_map(|end| {
            let name = format!("{stem}{end}");
            let path = inside(format!("{dir}/{name}").trim_start_matches('/'))?;
            let path = self.canonical(version, &path)?.path;
            let there = version.files.contains_key(&path)
                || (!version.removed.contains(&path) && self.file(&path).is_file());
            there.then_some(name)
        })
    }
}

/// `path` without `.` and `..`, for people to read.
fn normal(path: &Path) -> PathBuf {
    path.components().fold(PathBuf::new(), |mut to, part| {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                to.pop();
            }
            part => to.push(part),
        }
        to
    })
}

/// Where `text` names `specifier` as an import: line and column, from 1.
fn import_place(text: &str, specifier: &str) -> (u32, u32) {
    for quote in ['\'', '"'] {
        let quoted = format!("{quote}{specifier}{quote}");
        for (at, _) in text.match_indices(&quoted) {
            let before = text[..at].trim_end().trim_end_matches('(').trim_end();
            if before.ends_with("from") || before.ends_with("import") {
                return place(text, at);
            }
        }
    }
    (1, 1)
}

/// The line and the column of byte `at`, from 1, in characters.
fn place(text: &str, at: usize) -> (u32, u32) {
    let before = &text[..at];
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    let line = before.matches('\n').count() + 1;
    (line as u32, before[start..].chars().count() as u32 + 1)
}

/// The error of an import that leads nowhere.
pub(crate) fn not_found(
    version: u64,
    files: &Version,
    from: &str,
    specifier: &str,
    tried: Vec<String>,
    nearby: Option<&str>,
) -> DevError {
    let text = files.files.get(from).map_or("", |t| t);
    let (line, column) = import_place(text, specifier);
    let message = if tried.is_empty() {
        format!("cannot find the package '{specifier}'")
    } else if let Some(name) = nearby {
        format!("cannot find '{specifier}', but '{name}' is there: import it by that name")
    } else {
        format!("cannot find '{specifier}' (tried {})", tried.join(", "))
    };
    DevError {
        at: Some(Place {
            path: from.into(),
            line,
            column,
        }),
        tried,
        ..DevError::new(ErrorKind::Resolve, message, version)
    }
}

/// Where a file of `version` imports `name`: for a runtime that says what
/// was not exported, but not to whom.
pub(crate) fn import_of(version: &Version, name: &str) -> Option<Place> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    for (path, text) in &version.files {
        for (start, _) in text.match_indices("import") {
            // Up to the module's name: `import { a, b } from '…'`.
            let rest = &text[start..];
            let Some(end) = rest.find(['\'', '"', ';']) else {
                continue;
            };
            for (at, _) in rest[..end].match_indices(name) {
                let after = &rest[at + name.len()..];
                if !rest[..at].ends_with(is_word) && !after.starts_with(is_word) {
                    let (line, column) = place(text, start + at);
                    return Some(Place {
                        path: path.clone(),
                        line,
                        column,
                    });
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_stays_inside_the_root_or_is_refused() {
        assert_eq!(inside("a/./b/../c.ts").as_deref(), Some("a/c.ts"));
        assert_eq!(inside("a.ts").as_deref(), Some("a.ts"));
        for out in [
            "../a.ts",
            "a/../../b.ts",
            "/etc/passwd",
            "C:/a.ts",
            "a\\..\\b",
            "",
            ".",
            "a\0",
        ] {
            assert_eq!(inside(out), None, "{out:?}");
        }
    }

    #[test]
    fn a_glob_matches_whole_paths() {
        assert!(glob("src/terminal/**", "src/terminal/a/b.ts"));
        assert!(glob("**/*.gen.ts", "a/b/c.gen.ts"));
        assert!(glob("**/*.gen.ts", "c.gen.ts"));
        assert!(glob("lib/?.ts", "lib/é.ts"));
        assert!(!glob("src/*", "src/a/b.ts"));
        assert!(!glob("src", "src/a.ts"));
        assert!(!glob("lib/?.ts", "lib/ab.ts"));
    }

    #[test]
    fn the_digest_is_the_one_a_driver_can_compute() {
        let mut version = Version::default();
        // printf '' | shasum -a 256
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(version.digest(), empty);
        version.files.insert("b.ts".into(), "".into());
        version.files.insert("a.ts".into(), "x".into());
        let x = "2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881";
        assert_eq!(text_digest("x"), x);
        let listed = format!("a.ts\0{x}\nb.ts\0{empty}\n");
        assert_eq!(version.digest(), text_digest(&listed));
    }

    #[test]
    fn a_missing_import_is_named_where_it_is_written() {
        let mut version = Version::default();
        let text = "// './b'\nconst s = './b';\nimport { x } from './b';\n";
        version.files.insert("a.ts".into(), text.into());
        let error = not_found(3, &version, "a.ts", "./b", vec!["b".into()], None);
        let at = error.at.unwrap();
        assert_eq!((at.line, at.column), (3, 19));
        let at = import_of(&version, "x").unwrap();
        assert_eq!((at.path.as_str(), at.line, at.column), ("a.ts", 3, 10));
    }

    #[test]
    fn a_js_name_is_that_of_a_ts_file_only_where_the_host_takes_it_so() {
        // There is no `ui` on the disk.
        let root = Root {
            dir: Path::new(env!("CARGO_MANIFEST_DIR"))
                .canonicalize()
                .unwrap(),
            ..Root::default()
        };
        let mut version = Version::default();
        version.set("ui/Row.tsx", Some("export const n = 1;"));
        let mut found =
            |name: &str, js_is_ts| match root.resolve(&mut version, "ui/app.tsx", name, js_is_ts) {
                Found::Module(path) => Ok(path),
                Found::File(file) => panic!("{file:?}"),
                Found::Nothing(tried) => Err((tried, root.nearby(&version, "ui/app.tsx", name))),
            };
        for name in ["./Row.js", "./Row.jsx"] {
            assert_eq!(found(name, true), Ok("ui/Row.tsx".into()));
            let (tried, nearby) = found(name, false).unwrap_err();
            assert_eq!(tried.len(), 1, "{tried:?}");
            assert_eq!(nearby.as_deref(), Some("./Row.tsx"));
        }
        for js_is_ts in [true, false] {
            assert_eq!(found("./Row.tsx", js_is_ts), Ok("ui/Row.tsx".into()));
            assert_eq!(found("./Gone.js", js_is_ts).unwrap_err().1, None);
        }
        version.set("ui/Row.tsx", None);
        assert_eq!(root.nearby(&version, "ui/app.tsx", "./Row.js"), None);
    }
}
