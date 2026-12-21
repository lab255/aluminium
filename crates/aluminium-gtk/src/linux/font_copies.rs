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
//!
//! A forked child has its parent's copies in its fontconfig and holds the
//! same lock, so they stay for as long as either lives; what the child
//! stores itself goes in a directory of its own. (An exec closes the lock,
//! and the copies are of no use to what runs then.)
//!
//! Nothing is removed that is not shown to be ours: see [`remove`].

use std::ffi::CString;
use std::fs::{File, TryLockError};
use std::hash::{Hash, Hasher};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, PoisonError};

/// What a claim's lock file says, so that no other's is taken for one.
const MARKER: &[u8] = b"aluminium-fonts claim 1\n";

/// A directory for one process's copies, `<name>` ([`is_claim_name`]) in
/// `base`, beside the file `<name>.lock`, which holds [`MARKER`] and is
/// locked for as long as the process, or a fork of it, lives.
struct Claim {
    base: PathBuf,
    name: String,
    /// Closing it ends the claim. Close-on-exec, as all of std's files.
    lock: File,
    /// Who claimed it: a forked child has the claim in its memory too.
    pid: u32,
}

impl Claim {
    fn dir(&self) -> PathBuf {
        self.base.join(&self.name)
    }
}

/// This process's directory, from the first font drawn to the exit.
static OWN: Mutex<Option<Claim>> = Mutex::new(None);

/// The directory for this process's copies: in the session's runtime
/// directory, else in the user's cache.
pub(super) fn storage() -> Option<PathBuf> {
    static AT_EXIT: Once = Once::new();
    let mut own = OWN.lock().unwrap_or_else(PoisonError::into_inner);
    if own
        .as_ref()
        .is_some_and(|claim| claim.pid != std::process::id())
    {
        // This is a fork, with its parent's claim. It keeps the lock, which
        // keeps the copies its fontconfig has.
        std::mem::forget(own.take());
    }
    // Again if something cleared the directory away.
    if !own.as_ref().is_some_and(|claim| claim.dir().is_dir()) {
        *own = bases().iter().find_map(|base| claim(base).ok());
        // SAFETY: a function that lives as long as this code is loaded, and
        // does not unwind.
        AT_EXIT.call_once(|| unsafe {
            libc::atexit(remove_own);
        });
    }
    own.as_ref().map(Claim::dir)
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
    let Some(claim) = own.filter(|claim| claim.pid == std::process::id()) else {
        return;
    };
    let Claim {
        base, name, lock, ..
    } = claim;
    // A forked child that lives on holds the same lock. A new handle can
    // only take it once every old one is closed.
    drop(lock);
    let _ = remove_unheld(&base, &name);
}

/// Remove the claim `name` in `base` unless a process holds its lock.
fn remove_unheld(base: &Path, name: &str) -> io::Result<()> {
    let mut lock = File::options()
        .read(true)
        .write(true)
        // Not through a link, and not waiting for a pipe's other end.
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(base.join(format!("{name}.lock")))?;
    let found = lock.metadata()?;
    let mut says = Vec::new();
    if found.is_file() && found.uid() == user() {
        (&mut lock)
            .take(MARKER.len() as u64 + 1)
            .read_to_end(&mut says)?;
    }
    if says != MARKER {
        return Err(io::ErrorKind::InvalidData.into());
    }
    lock.try_lock()?;
    remove(base, name, &lock)
}

/// Remove the claim `name` in `base`, whose `lock` is held: the copies in
/// its directory, the directory if that leaves it empty, and then the lock
/// file, without which nobody could tell that what is left is dead. Only
/// regular files with names [`store`] gives go, and nothing is reached
/// through a link.
fn remove(base: &Path, name: &str, lock: &File) -> io::Result<()> {
    let base_dir = open_dir(base)?;
    let lock_name = format!("{name}.lock");
    let (there, held) = (stat_in(&base_dir, &lock_name)?, lock.metadata()?);
    if (there.st_dev, there.st_ino) != (held.dev(), held.ino()) {
        return Err(io::ErrorKind::NotFound.into());
    }
    match open_dir(&base.join(name)) {
        Ok(dir) => {
            if dir.metadata()?.uid() != user() {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            for entry in std::fs::read_dir(base.join(name))?.flatten() {
                let Ok(file) = entry.file_name().into_string() else {
                    continue;
                };
                let regular = |file: &libc::stat| file.st_mode & libc::S_IFMT == libc::S_IFREG;
                if is_copy_name(&file) && stat_in(&dir, &file).is_ok_and(|f| regular(&f)) {
                    unlink_in(&dir, &file, 0)?;
                }
            }
            unlink_in(&base_dir, name, libc::AT_REMOVEDIR)?;
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    unlink_in(&base_dir, &lock_name, 0)
}

/// `<process id>-<time in hexadecimal>-<attempt>`, as [`claim`] writes it.
fn is_claim_name(name: &str) -> bool {
    let mut parts = name.split('-');
    let mut next = || parts.next();
    let (Some(pid), Some(now), Some(attempt)) = (next(), next(), next()) else {
        return false;
    };
    let (Ok(pid), Ok(now), Ok(attempt)) = (
        pid.parse::<u32>(),
        u128::from_str_radix(now, 16),
        attempt.parse::<u32>(),
    ) else {
        return false;
    };
    attempt < ATTEMPTS && claim_name(pid, now, attempt) == name
}

fn claim_name(pid: u32, now: u128, attempt: u32) -> String {
    format!("{pid}-{now:x}-{attempt}")
}

/// `<32 hexadecimal digits>.ttf`, or `.<process id>.part` for a file still
/// being written, as [`store`] names them.
fn is_copy_name(name: &str) -> bool {
    let Some((hash, rest)) = name.split_once('.') else {
        return false;
    };
    let digit = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    let writer = |rest: &str| {
        rest.strip_suffix(".part")
            .and_then(|pid| Some(pid.parse::<u32>().ok()?.to_string() == pid))
            .unwrap_or(false)
    };
    hash.len() == 32 && hash.bytes().all(digit) && (rest == "ttf" || writer(rest))
}

/// Open a directory, not through a link.
fn open_dir(path: &Path) -> io::Result<File> {
    File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
}

/// What `name` in `dir` is itself, link or not.
fn stat_in(dir: &File, name: &str) -> io::Result<libc::stat> {
    let name = CString::new(name)?;
    let mut found = std::mem::MaybeUninit::uninit();
    // SAFETY: an open directory, a NUL-terminated name, and room for the
    // answer, which is written on success.
    unsafe {
        match libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            found.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        ) {
            0 => Ok(found.assume_init()),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

/// Remove `name` from `dir`; a link goes itself, not what it is to.
fn unlink_in(dir: &File, name: &str, flags: libc::c_int) -> io::Result<()> {
    let name = CString::new(name)?;
    // SAFETY: an open directory and a NUL-terminated name.
    match unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), flags) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// The user this process acts as.
fn user() -> u32 {
    // SAFETY: a plain getter.
    unsafe { libc::geteuid() }
}

/// How many names [`claim`] tries.
const ATTEMPTS: u32 = 100;

/// Make a directory in `base` for this process.
fn claim(base: &Path) -> io::Result<Claim> {
    private_dir(base)?;
    let pid = std::process::id();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    for attempt in 0..ATTEMPTS {
        let name = claim_name(pid, now, attempt);
        let lock_path = base.join(format!("{name}.lock"));
        let mut lock = match std::fs::OpenOptions::new()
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
            // A sweep is looking at the new file.
            Err(TryLockError::WouldBlock) => continue,
            // A file system without locks: the copies work all the same,
            // and a sweep, which cannot lock either, leaves them.
            Err(TryLockError::Error(_)) => {}
        }
        // Or something removed it already: a lock on a removed file protects nothing.
        let ours = lock.metadata()?;
        let there = std::fs::symlink_metadata(&lock_path)
            .is_ok_and(|now| (now.dev(), now.ino()) == (ours.dev(), ours.ino()));
        if !there {
            continue;
        }
        let made = lock.write_all(MARKER).and_then(|()| {
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(base.join(&name))
        });
        if let Err(err) = made {
            let _ = std::fs::remove_file(&lock_path);
            return Err(err);
        }
        return Ok(Claim {
            base: base.to_owned(),
            name,
            lock,
            pid,
        });
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Remove the directories in `base` whose process has ended: those whose
/// lock is free. Whatever else is there is left alone, and `base` is not
/// made if it is not there.
fn sweep(base: &Path) {
    let Ok(entries) = check_private(base).and_then(|()| std::fs::read_dir(base)) else {
        return;
    };
    for entry in entries.flatten() {
        let file = entry.file_name();
        let name = file.to_str().and_then(|f| f.strip_suffix(".lock"));
        if let Some(name) = name.filter(|name| is_claim_name(name)) {
            let _ = remove_unheld(base, name);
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
    if !found.is_dir() || found.uid() != user() {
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
        let copy = store(&live.dir(), b"live").unwrap();
        let dead = claim(&base).unwrap();
        store(&dead.dir(), b"dead").unwrap();
        assert_ne!(live.dir(), dead.dir());
        // Dropping a claim closes its lock file, as the end of its process
        // does. One ended before it had a directory, too.
        drop(dead);
        std::fs::write(base.join("1-a-0.lock"), MARKER).unwrap();
        // Not a copy of ours.
        std::fs::write(base.join("other"), b"").unwrap();
        let mut kept = vec![
            "other".to_owned(),
            live.name.clone(),
            format!("{}.lock", live.name),
        ];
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

    /// Everything a sweep must not take for its own, each with nothing else
    /// wrong with it, beside a dead claim that does go.
    #[test]
    fn a_sweep_leaves_what_is_not_ours() {
        use std::os::unix::fs::symlink;
        let dir = Scratch::new("foreign");
        let base = dir.0.join("aluminium-fonts");
        let outside = dir.0.join("outside");
        private_dir(&base).unwrap();
        private_dir(&outside).unwrap();
        let copy = format!("{:032x}.ttf", 1);
        let plant = |name: &str, says: &[u8]| {
            std::fs::create_dir(base.join(name)).unwrap();
            std::fs::write(base.join(name).join(&copy), b"").unwrap();
            std::fs::write(base.join(format!("{name}.lock")), says).unwrap();
        };
        plant("1-a-0", MARKER);
        // Another's lock and directory, by its name, and by what it says.
        for name in ["editor", "01-a-0", "1-A-0", "1-a-100", "1-a-0-0"] {
            plant(name, MARKER);
        }
        plant("2-a-0", b"");
        plant("3-a-0", b"aluminium-fonts claim 1\nand more");
        // The lock is a link to one that would do.
        plant("4-a-0", MARKER);
        std::fs::rename(base.join("4-a-0.lock"), outside.join("lock")).unwrap();
        symlink(outside.join("lock"), base.join("4-a-0.lock")).unwrap();
        // The directory is a link to one with a copy in it.
        std::fs::write(outside.join(&copy), b"").unwrap();
        symlink(&outside, base.join("5-a-0")).unwrap();
        std::fs::write(base.join("5-a-0.lock"), MARKER).unwrap();
        // Our own, with other files in it: a name we do not give, and a
        // directory and a link that have one we do.
        plant("6-a-0", MARKER);
        let ours = base.join("6-a-0");
        std::fs::write(ours.join("notes.ttf"), b"").unwrap();
        std::fs::write(ours.join(format!("{:032x}.x.part", 2)), b"").unwrap();
        std::fs::write(ours.join(format!("{:032x}.7.part", 2)), b"").unwrap();
        std::fs::create_dir(ours.join(format!("{:032x}.ttf", 3))).unwrap();
        symlink(outside.join(&copy), ours.join(format!("{:032x}.ttf", 4))).unwrap();

        let before = names(&base);
        let through_a_link = remove_unheld(&base, "4-a-0").unwrap_err();
        assert_eq!(through_a_link.raw_os_error(), Some(libc::ELOOP));
        sweep(&base);
        let mut expected = before;
        expected.retain(|n| n != "1-a-0" && n != "1-a-0.lock");
        assert_eq!(names(&base), expected);
        for name in [
            "editor", "01-a-0", "1-A-0", "1-a-100", "1-a-0-0", "2-a-0", "3-a-0", "4-a-0",
        ] {
            assert_eq!(names(&base.join(name)), [copy.as_str()], "{name}");
        }
        assert_eq!(names(&outside), [copy.as_str(), "lock"]);
        let mut left = [
            "notes.ttf".to_owned(),
            format!("{:032x}.x.part", 2),
            format!("{:032x}.ttf", 3),
            format!("{:032x}.ttf", 4),
        ];
        left.sort();
        assert_eq!(names(&ours), left, "only our two copies went");
    }

    /// Tells the test below that it is the parent, how to fork, and where
    /// its child reports.
    const FORK: &str = "ALUMINIUM_TEST_FONT_FORK";

    /// A parent that exits cleanly before its child. A fork still has the
    /// parent's copy, and a directory of its own for what it stores; the
    /// copies of both go when both have ended. An exec'd child has neither
    /// the lock nor a use for the copies, which go with the parent.
    #[test]
    fn a_live_fork_keeps_its_parents_copies() {
        if let Ok(how) = std::env::var(FORK) {
            fork_and_exit(&how);
        }
        for how in ["fork", "exec"] {
            let dir = Scratch::new(how);
            let base = dir.0.join("aluminium-fonts");
            let parent = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "--nocapture"])
                .arg("linux::font_copies::tests::a_live_fork_keeps_its_parents_copies")
                .env(FORK, how)
                .env("XDG_RUNTIME_DIR", &dir.0)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(parent.success(), "{how}: {parent}");
            // The parent has ended; the child waits for a file from here.
            let wait_for = |path: &Path| {
                for _ in 0..500 {
                    if path.exists() {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                panic!("{how}: no {}", path.display());
            };
            if how == "exec" {
                assert!(dir.0.join("exec-runs").exists());
                assert_eq!(names(&base), [""; 0], "the parent's went");
                std::fs::write(dir.0.join("go"), b"").unwrap();
                wait_for(&dir.0.join("done"));
                continue;
            }
            // Not a sweep's either, while the child lives.
            sweep(&base);
            assert_eq!(
                names(&base).len(),
                2,
                "the parent's stay: {:?}",
                names(&base)
            );
            std::fs::write(dir.0.join("go"), b"").unwrap();
            // Nor once the child has a directory of its own.
            wait_for(&dir.0.join("stored"));
            sweep(&base);
            std::fs::write(dir.0.join("swept"), b"").unwrap();
            wait_for(&dir.0.join("done"));
            let report = std::fs::read_to_string(dir.0.join("done")).unwrap();
            assert_eq!(report, "parent's copy: true, own directory: true");
            // The child's own went with it, or go now that it has ended.
            for _ in 0..500 {
                sweep(&base);
                if names(&base).is_empty() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert_eq!(names(&base), [""; 0]);
        }
    }

    /// The parent and, in it, the child of the test above.
    fn fork_and_exit(how: &str) -> ! {
        let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap());
        let parents = storage().unwrap();
        let copy = store(&parents, b"the font").unwrap();
        let script =
            "touch exec-runs; for i in $(seq 500); do [ -e go ] && break; sleep 0.02; done; \
                      echo > done";
        let script = CString::new(format!("cd '{}'; {script}", dir.display())).unwrap();
        // SAFETY: the child runs only what follows; no other thread of this
        // process holds a lock it takes (libtest waits for this test).
        match unsafe { libc::fork() } {
            -1 => panic!("{}", io::Error::last_os_error()),
            0 if how == "exec" => unsafe {
                let sh = c"/bin/sh";
                libc::execl(
                    sh.as_ptr(),
                    sh.as_ptr(),
                    c"-c".as_ptr(),
                    script.as_ptr(),
                    std::ptr::null::<libc::c_char>(),
                );
                libc::_exit(1)
            },
            0 => {
                // Not for ever, should the test have failed.
                let wait_for = |name: &str| {
                    for _ in 0..500 {
                        if dir.join(name).exists() {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                };
                wait_for("go");
                let own = storage().unwrap();
                let apart = own != parents && store(&own, b"another").is_ok();
                std::fs::write(dir.join("stored"), b"").unwrap();
                wait_for("swept");
                let kept = std::fs::read(&copy).is_ok_and(|data| data == b"the font");
                let report = format!("parent's copy: {kept}, own directory: {apart}");
                std::fs::write(dir.join("report"), report).unwrap();
                std::fs::rename(dir.join("report"), dir.join("done")).unwrap();
                std::process::exit(0)
            }
            _ => {
                // The lock is closed once the shell runs.
                while how == "exec" && !dir.join("exec-runs").exists() {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                std::process::exit(0)
            }
        }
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
