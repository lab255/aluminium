//! The files fontconfig reads registered fonts from: copies of the
//! registry's bytes, in a directory of this process's own under
//! `aluminium-fonts`, in the session's runtime directory or else the user's
//! cache directory.
//!
//! Copies do not outlive their process for long. A clean exit removes this
//! process's directory; one that ended any other way (a signal, an abort)
//! left its directory behind, and the next app to start removes it
//! ([`sweep`]).
//!
//! Whether a process still runs is told by a lock it holds on a file beside
//! its directory, not by its id: ids are used again, and mean nothing
//! between containers that share a directory. The kernel drops the lock
//! however the process ends.

use std::fs::{File, TryLockError};
use std::hash::{Hash, Hasher};
use std::io::{self, Write};
use std::os::raw::c_int;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, PoisonError};

extern "C" {
    fn geteuid() -> u32;
    fn atexit(callback: extern "C" fn()) -> c_int;
}

/// A directory for one process's copies, `<name>`, beside the file
/// `<name>.lock`, which is locked for as long as the process lives.
struct Claim {
    dir: PathBuf,
    lock_path: PathBuf,
    /// Held, not read: closing it ends the claim.
    _lock: File,
    /// Who claimed it: a forked child has the claim in its memory too.
    pid: u32,
}

/// This process's directory, from the first font drawn to the exit.
static OWN: Mutex<Option<Claim>> = Mutex::new(None);

/// The directory for this process's copies: in the session's runtime
/// directory, else in the user's cache.
pub(super) fn storage() -> Option<PathBuf> {
    static AT_EXIT: Once = Once::new();
    let mut own = OWN.lock().unwrap_or_else(PoisonError::into_inner);
    // Again if something cleared the directory away.
    if !own.as_ref().is_some_and(|claim| claim.dir.is_dir()) {
        *own = bases().iter().find_map(|base| claim(base).ok());
        // SAFETY: a function that lives as long as this code is loaded, and
        // does not unwind.
        AT_EXIT.call_once(|| unsafe {
            atexit(remove_own);
        });
    }
    own.as_ref().map(|claim| claim.dir.clone())
}

/// Remove what processes that no longer run left in either directory. Once
/// per process, as the backend starts.
pub(super) fn sweep_once() {
    static SWEPT: Once = Once::new();
    SWEPT.call_once(|| bases().iter().for_each(|base| sweep(base)));
}

/// Where copies can be, in order of preference.
fn bases() -> Vec<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    runtime
        .into_iter()
        .chain([gtk4::glib::user_cache_dir()])
        .map(|base| base.join("aluminium-fonts"))
        .collect()
}

/// At a clean exit.
extern "C" fn remove_own() {
    // Not waiting: a thread that is still drawing may hold it. What stays
    // is swept by the next start.
    let own = match OWN.try_lock() {
        Ok(mut own) => own.take(),
        Err(_) => None,
    };
    if let Some(claim) = own.filter(|claim| claim.pid == std::process::id()) {
        remove(&claim.dir, &claim.lock_path);
    }
}

/// Remove a directory of copies, then its lock file: the other way round, a
/// removal cut short would leave a directory nobody can tell is dead.
fn remove(dir: &Path, lock_path: &Path) {
    match std::fs::remove_dir_all(dir) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => {}
        _ => {
            let _ = std::fs::remove_file(lock_path);
        }
    }
}

/// Make a directory in `base` for this process.
fn claim(base: &Path) -> io::Result<Claim> {
    private_dir(base)?;
    let pid = std::process::id();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    for attempt in 0..100 {
        let dir = base.join(format!("{pid}-{now:x}-{attempt}"));
        let lock_path = dir.with_extension("lock");
        let lock = match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&lock_path)
        {
            Ok(lock) => lock,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        };
        match lock.try_lock() {
            Ok(()) => {}
            // A sweep got to the new file first, and removes it.
            Err(TryLockError::WouldBlock) => continue,
            // A file system without locks: the copies work all the same,
            // and a sweep, which cannot lock either, leaves them.
            Err(TryLockError::Error(_)) => {}
        }
        // Or it has already: a lock on a removed file protects nothing.
        let ours = lock.metadata()?;
        let there = std::fs::symlink_metadata(&lock_path)
            .is_ok_and(|now| (now.dev(), now.ino()) == (ours.dev(), ours.ino()));
        if !there {
            continue;
        }
        if let Err(err) = std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            let _ = std::fs::remove_file(&lock_path);
            return Err(err);
        }
        return Ok(Claim {
            dir,
            lock_path,
            _lock: lock,
            pid,
        });
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Remove the directories in `base` whose process has ended: those whose
/// lock is free. `base` is not made if it is not there.
fn sweep(base: &Path) {
    let Ok(entries) = check_private(base).and_then(|()| std::fs::read_dir(base)) else {
        return;
    };
    for lock_path in entries.flatten().map(|entry| entry.path()) {
        if lock_path.extension().is_none_or(|e| e != "lock") {
            continue;
        }
        let Ok(lock) = File::options().read(true).write(true).open(&lock_path) else {
            continue;
        };
        if lock.try_lock().is_ok() {
            remove(&lock_path.with_extension(""), &lock_path);
        }
    }
}

/// Make `dir`, or see that it is one that only this user can write.
fn private_dir(dir: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    check_private(dir)
}

/// See that `dir` is one that only this user can write.
fn check_private(dir: &Path) -> io::Result<()> {
    // Not through a link: it could lead anywhere.
    let found = std::fs::symlink_metadata(dir)?;
    // SAFETY: a plain getter.
    if !found.is_dir() || found.uid() != unsafe { geteuid() } {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if found.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// The file in `dir` that holds exactly `data`, written unless it is there.
pub(super) fn store(dir: &Path, data: &[u8]) -> io::Result<PathBuf> {
    let hash = |salt: u8| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (salt, data).hash(&mut hasher);
        hasher.finish()
    };
    let path = dir.join(format!("{:016x}{:016x}.ttf", hash(0), hash(1)));
    let holds_it = || -> io::Result<bool> {
        let regular = std::fs::symlink_metadata(&path)?.is_file();
        Ok(regular && std::fs::read(&path)? == data)
    };
    if !matches!(holds_it(), Ok(true)) {
        // Written beside, then renamed: another process reading the same
        // font never sees half a file.
        let partial = path.with_extension(format!("{}.part", std::process::id()));
        let _ = std::fs::remove_file(&partial);
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&partial)
            .and_then(|mut file| file.write_all(data))
            .and_then(|()| std::fs::rename(&partial, &path));
        if let Err(err) = written {
            let _ = std::fs::remove_file(&partial);
            return Err(err);
        }
        if !holds_it()? {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    Ok(path)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A directory of the test's own, removed when it is done.
    pub(crate) struct Scratch(pub(crate) PathBuf);
    impl Scratch {
        pub(crate) fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("alu-{name}-{}", std::process::id()));
            private_dir(&dir).unwrap();
            Scratch(dir)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .map(|e| e.unwrap().file_name().into_string().unwrap())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    #[test]
    fn a_stored_copy_is_compared_by_content_not_length() {
        let dir = Scratch::new("store");
        let path = store(&dir.0, b"the font").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"the font");
        assert_eq!(store(&dir.0, b"the font").unwrap(), path);
        // Of the same length, and not the font.
        std::fs::write(&path, b"no font!").unwrap();
        assert_eq!(store(&dir.0, b"the font").unwrap(), path);
        assert_eq!(std::fs::read(&path).unwrap(), b"the font");
        assert_ne!(store(&dir.0, b"another!").unwrap(), path);
        let files = std::fs::read_dir(&dir.0).unwrap().count();
        assert_eq!(files, 2, "no partial files are left");
    }

    #[test]
    fn the_storage_is_private_to_the_user() {
        let dir = Scratch::new("private");
        let open = dir.0.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
        private_dir(&open).unwrap();
        let mode = std::fs::metadata(&open).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        // A link in its place is refused.
        let link = dir.0.join("link");
        std::os::unix::fs::symlink(&open, &link).unwrap();
        assert!(private_dir(&link).is_err());
        let file = store(&open, b"the font").unwrap();
        let mode = std::fs::metadata(file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_sweep_removes_only_what_no_process_holds() {
        let dir = Scratch::new("sweep");
        let base = dir.0.join("aluminium-fonts");
        sweep(&base);
        assert!(!base.exists(), "a sweep makes nothing");

        let live = claim(&base).unwrap();
        let copy = store(&live.dir, b"live").unwrap();
        let dead = claim(&base).unwrap();
        store(&dead.dir, b"dead").unwrap();
        assert_ne!(live.dir, dead.dir);
        // Dropping a claim closes its lock file, as the end of its process
        // does. One ended before it had a directory, too.
        drop(dead);
        std::fs::write(base.join("early.lock"), b"").unwrap();
        // Not a copy of ours.
        std::fs::write(base.join("other"), b"").unwrap();
        let mut kept = vec!["other".to_owned()];
        for path in [&live.dir, &live.lock_path] {
            kept.push(path.file_name().unwrap().to_str().unwrap().to_owned());
        }
        kept.sort();
        // A process another test is starting has this one's files open for
        // a moment, and with them the lock just dropped.
        let sweep_to = |expected: &[String]| {
            for _ in 0..100 {
                sweep(&base);
                if names(&base) == expected {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert_eq!(names(&base), expected);
        };
        sweep_to(&kept);
        assert_eq!(std::fs::read(copy).unwrap(), b"live");
        drop(live);
        sweep_to(&["other".to_owned()]);
    }

    #[test]
    fn a_sweep_does_not_follow_a_link() {
        let dir = Scratch::new("sweep-link");
        let real = dir.0.join("real");
        drop(claim(&real).unwrap());
        let link = dir.0.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        sweep(&link);
        assert_eq!(names(&real).len(), 2);
    }

    /// What the test below has its child processes do.
    const CHILD: &str = "ALUMINIUM_TEST_FONT_COPIES";

    /// With processes of their own: a clean exit leaves nothing, and what
    /// killed ones leave, in the runtime and in the cache directory, goes
    /// when the next one starts.
    #[test]
    fn copies_go_with_their_process() {
        if let Ok(end) = std::env::var(CHILD) {
            sweep_once();
            let copy = store(&storage().unwrap(), b"the font").unwrap();
            assert!(copy.is_file());
            match end.as_str() {
                "exit" => std::process::exit(0),
                _ => std::process::abort(),
            }
        }
        let dir = Scratch::new("processes");
        let [runtime, cache] = ["runtime", "cache"].map(|name| dir.0.join(name));
        let run = |end: &str, with_runtime: bool| {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .args(["--exact", "--nocapture"])
                .arg("linux::font_copies::tests::copies_go_with_their_process")
                .env(CHILD, end)
                .env("XDG_CACHE_HOME", &cache)
                .env_remove("XDG_RUNTIME_DIR");
            if with_runtime {
                child.env("XDG_RUNTIME_DIR", &runtime);
            }
            let status = child.output().unwrap().status;
            assert_eq!(status.success(), end == "exit", "{end}: {status}");
        };
        let left = || [&runtime, &cache].map(|base| names(&base.join("aluminium-fonts")).len());
        // Each killed process leaves a directory and its lock file.
        run("abort", false);
        assert_eq!(left(), [0, 2]);
        run("abort", true);
        assert_eq!(left(), [2, 0], "the cache is swept, though not used");
        run("exit", true);
        assert_eq!(left(), [0, 0]);
        run("exit", false);
        assert_eq!(left(), [0, 0]);
    }
}
