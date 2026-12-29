//! Seeing that files were saved, for `alu dev`: a client of the dev session,
//! which itself watches nothing.
//!
//! It polls the size, the time and the number of each file: one that takes the
//! place of another may have the size and the time of that. An app is made of tens of
//! them, and so it does not matter how an editor saves: in place, by a
//! rename over the file, or by a delete and a create.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// When a save counts as one.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// How often it looks.
    pub poll: Duration,
    /// How long nothing may have changed, so that saving many files is one
    /// change and no file is read half-written.
    pub quiet: Duration,
    /// How long a file has to be gone to count as removed, or empty to count
    /// as emptied: a save may do either first, and write only then.
    pub missing: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            poll: Duration::from_millis(100),
            quiet: Duration::from_millis(30),
            missing: Duration::from_millis(500),
        }
    }
}

/// What a file looked like; `None` when it was not there.
type Stamp = Option<(u64, Option<SystemTime>, Option<u64>)>;

fn stamp(path: &Path) -> Stamp {
    let found = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    Some((found.len(), found.modified().ok(), file_id(path, &found)))
}

/// The number that the file system has for a file: its inode.
#[cfg(unix)]
fn file_id(_: &Path, found: &Metadata) -> Option<u64> {
    Some(std::os::unix::fs::MetadataExt::ino(found))
}

/// The number that the file system has for a file. The standard library has it
/// for itself (`windows_by_handle`), so this asks the system.
#[cfg(windows)]
fn file_id(path: &Path, _: &Metadata) -> Option<u64> {
    use std::os::windows::io::{AsRawHandle, RawHandle};

    /// `BY_HANDLE_FILE_INFORMATION`.
    #[repr(C)]
    #[derive(Default)]
    struct Information {
        attributes_times_volume_size_links: [u32; 11],
        index_high: u32,
        index_low: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(file: RawHandle, information: *mut Information) -> i32;
    }

    let file = std::fs::File::open(path).ok()?;
    let mut found = Information::default();
    // SAFETY: the handle is open for as long as `file` lives, and
    // `Information` has the layout and the size that the system writes.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut found) } != 0;
    ok.then(|| u64::from(found.index_high) << 32 | u64::from(found.index_low))
}

/// Which files changed since they were last handed out.
pub struct Watcher {
    dir: PathBuf,
    timing: Timing,
    seen: BTreeMap<String, Stamp>,
    changed: BTreeSet<String>,
    last: Instant,
}

impl Watcher {
    pub fn new(dir: PathBuf, timing: Timing) -> Watcher {
        Watcher {
            dir,
            timing,
            seen: BTreeMap::new(),
            changed: BTreeSet::new(),
            last: Instant::now(),
        }
    }

    /// How long to wait before the next look.
    pub fn pause(&self) -> Duration {
        match self.changed.is_empty() {
            true => self.timing.poll,
            false => self.timing.quiet.min(self.timing.poll),
        }
    }

    /// Look at `paths`, at the time `now`. Once a save is over, the files
    /// that may have changed: also those that it sees for the first time, as
    /// they may have changed since the app read them.
    pub fn look(&mut self, paths: &BTreeSet<String>, now: Instant) -> Option<BTreeSet<String>> {
        self.seen.retain(|path, _| paths.contains(path));
        self.changed.retain(|path| paths.contains(path));
        for path in paths {
            let stamp = stamp(&self.dir.join(path));
            if self.seen.get(path) != Some(&stamp) {
                self.seen.insert(path.clone(), stamp);
                self.changed.insert(path.clone());
                self.last = now;
            }
        }
        // Gone or empty: most likely in the middle of a save.
        let begun = |path| self.seen[path].is_none_or(|(size, ..)| size == 0);
        let wait = if self.changed.iter().any(begun) {
            self.timing.missing
        } else {
            self.timing.quiet
        };
        if self.changed.is_empty() || now.duration_since(self.last) < wait {
            return None;
        }
        Some(std::mem::take(&mut self.changed))
    }

    /// Whether `paths`, which were read after [`look`](Self::look) handed
    /// them out, are still as it saw them. If not, what was read may be half
    /// of a save: the next look sees that one.
    pub fn unchanged<'a>(&self, paths: impl IntoIterator<Item = &'a String>) -> bool {
        paths.into_iter().all(|path| {
            let seen = self.seen.get(path);
            seen.is_none_or(|seen| *seen == stamp(&self.dir.join(path)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Files(PathBuf);

    impl Files {
        fn new(name: &str) -> Files {
            let dir = std::env::temp_dir().join(format!("alu watch {name} {}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("a directory");
            Files(dir)
        }
        fn write(&self, path: &str, text: &str) {
            std::fs::write(self.0.join(path), text).expect("a file");
        }
        fn remove(&self, path: &str) {
            std::fs::remove_file(self.0.join(path)).expect("the file");
        }
    }

    impl Drop for Files {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn set(paths: &[&str]) -> BTreeSet<String> {
        paths.iter().map(|p| p.to_string()).collect()
    }

    /// A watcher that has handed out what it saw first.
    fn watching(files: &Files, paths: &BTreeSet<String>, now: Instant) -> Watcher {
        let mut watcher = Watcher::new(files.0.clone(), Timing::default());
        assert_eq!(watcher.look(paths, now), None);
        assert_eq!(watcher.look(paths, now + ms(1000)), Some(paths.clone()));
        assert_eq!(watcher.look(paths, now + ms(2000)), None);
        watcher
    }

    const fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn saving_two_files_is_one_change() {
        let files = Files::new("two");
        files.write("a", "1");
        files.write("b", "1");
        let (paths, now) = (set(&["a", "b"]), Instant::now());
        let mut watcher = watching(&files, &paths, now);
        assert_eq!(watcher.pause(), ms(100));
        files.write("a", "22");
        assert_eq!(watcher.look(&paths, now + ms(3000)), None);
        assert_eq!(watcher.pause(), ms(30));
        files.write("b", "22");
        assert_eq!(watcher.look(&paths, now + ms(3020)), None);
        assert_eq!(
            watcher.look(&paths, now + ms(3040)),
            None,
            "b has just changed"
        );
        assert_eq!(watcher.look(&paths, now + ms(3050)), Some(paths.clone()));
        assert_eq!(watcher.look(&paths, now + ms(4000)), None);
    }

    #[test]
    fn a_file_that_is_saved_while_it_is_read_is_read_again() {
        let files = Files::new("reading");
        files.write("a", "1");
        let (paths, now) = (set(&["a"]), Instant::now());
        let mut watcher = watching(&files, &paths, now);
        files.write("a", "22");
        assert_eq!(watcher.look(&paths, now + ms(3000)), None);
        let changed = watcher.look(&paths, now + ms(3030)).expect("a save");
        assert!(watcher.unchanged(&changed));
        // The next save begins, by emptying the file, as it is read.
        files.write("a", "");
        assert!(!watcher.unchanged(&changed));
        files.write("a", "333");
        assert_eq!(watcher.look(&paths, now + ms(3130)), None);
        let changed = watcher.look(&paths, now + ms(3160)).expect("that save");
        assert!(watcher.unchanged(&changed));
    }

    #[test]
    fn a_file_that_is_empty_for_a_moment_is_being_saved() {
        let files = Files::new("empty");
        files.write("a", "1");
        let (paths, now) = (set(&["a"]), Instant::now());
        let mut watcher = watching(&files, &paths, now);
        files.write("a", "");
        assert_eq!(watcher.look(&paths, now + ms(3000)), None);
        assert_eq!(watcher.look(&paths, now + ms(3400)), None);
        files.write("a", "22");
        assert_eq!(watcher.look(&paths, now + ms(3420)), None);
        assert_eq!(watcher.look(&paths, now + ms(3450)), Some(paths.clone()));
        // One that stays empty was emptied.
        files.write("a", "");
        assert_eq!(watcher.look(&paths, now + ms(5000)), None);
        assert_eq!(watcher.look(&paths, now + ms(5500)), Some(paths));
    }

    #[test]
    fn a_file_that_takes_the_place_of_another_is_seen_whatever_its_size_and_time() {
        let files = Files::new("same");
        files.write("a", "one");
        let (paths, now) = (set(&["a"]), Instant::now());
        let mut watcher = watching(&files, &paths, now);
        let before = std::fs::metadata(files.0.join("a")).expect("the file");
        files.write("new", "two");
        let new = std::fs::File::options()
            .write(true)
            .open(files.0.join("new"));
        let time = before.modified().expect("a time");
        new.and_then(|f| f.set_modified(time)).expect("its time");
        std::fs::rename(files.0.join("new"), files.0.join("a")).expect("a rename");
        let after = std::fs::metadata(files.0.join("a")).expect("the file");
        assert_eq!((after.len(), after.modified().ok()), (3, Some(time)));
        assert_eq!(watcher.look(&paths, now + ms(3000)), None);
        assert_eq!(watcher.look(&paths, now + ms(3030)), Some(paths));
    }

    #[test]
    fn a_file_that_is_replaced_is_changed_and_one_that_stays_away_is_removed() {
        let files = Files::new("gone");
        files.write("a", "1");
        let (paths, now) = (set(&["a", "not there"]), Instant::now());
        let mut watcher = watching(&files, &paths, now);
        files.remove("a");
        assert_eq!(watcher.look(&paths, now + ms(3000)), None);
        assert_eq!(watcher.look(&paths, now + ms(3400)), None);
        files.write("new", "22");
        std::fs::rename(files.0.join("new"), files.0.join("a")).expect("a rename");
        assert_eq!(watcher.look(&paths, now + ms(3420)), None);
        assert_eq!(watcher.look(&paths, now + ms(3450)), Some(set(&["a"])));
        files.remove("a");
        assert_eq!(watcher.look(&paths, now + ms(5000)), None);
        assert_eq!(watcher.look(&paths, now + ms(5500)), Some(set(&["a"])));
        files.write("not there", "1");
        assert_eq!(watcher.look(&paths, now + ms(6000)), None);
        assert_eq!(
            watcher.look(&paths, now + ms(6030)),
            Some(set(&["not there"]))
        );
    }
}
