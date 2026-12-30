//! Files put into a program's folder, all or none as far as Windows lets it.
//!
//! They are written and read back in a private folder beside it first: an
//! error up to there leaves the program's folder as it was. Then they are
//! moved in, what an earlier stage put there and this one does not is
//! deleted, and the list of what is there is written last. From the first
//! move to the list, a second file (`JOURNAL`) names everything that may be
//! ours, so that whatever stops it, the next stage knows its own files and
//! finishes the job.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::fetch::sha256_of;
use crate::pin::LIST;
use crate::{Error, Result};

const JOURNAL: &str = "winui-files.unfinished";

/// A program to put into the folder.
pub(crate) struct Program<'a> {
    pub name: String,
    /// It is the one that is in the folder, which the caller named.
    pub in_place: bool,
    /// Write it, whole, to a path.
    pub write: &'a dyn Fn(&Path) -> Result<()>,
}

fn failed(path: &Path) -> impl FnOnce(io::Error) -> Error {
    let path = path.to_path_buf();
    move |error| Error::File(path, error)
}

fn is_program(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".exe")
}

/// The paths in a list in `folder`. Only what is inside the folder: anyone
/// may have edited the list.
fn listed(folder: &Path, list: &str) -> Result<BTreeSet<String>> {
    let file = folder.join(list);
    let text = match fs::read_to_string(&file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        text => text.map_err(failed(&file))?,
    };
    let inside = |line: &&str| {
        let mut parts = Path::new(line).components();
        !line.is_empty() && parts.all(|part| matches!(part, Component::Normal(_)))
    };
    Ok(text.lines().filter(inside).map(String::from).collect())
}

fn list(paths: &BTreeSet<String>) -> String {
    paths.iter().map(|p| format!("{p}\n")).collect()
}

/// Put `files`, and a program, into `folder`. Returns what `LIST` says.
///
/// Programs of earlier stages stay, and stay on the list.
pub(crate) fn deliver(
    folder: &Path,
    files: &[(&str, &[u8])],
    program: Option<&Program<'_>>,
) -> Result<String> {
    let folder = &std::path::absolute(folder).map_err(failed(folder))?;
    let _turn = turn(folder)?;
    let before = listed(folder, LIST)?;
    let unfinished = listed(folder, JOURNAL)?;
    let ours: BTreeSet<String> = before.union(&unfinished).cloned().collect();

    let mut now: BTreeSet<String> = files.iter().map(|(path, _)| path.to_string()).collect();
    now.insert(LIST.into());
    now.extend(program.map(|p| p.name.clone()));
    let new_program = |path: &str| program.is_some_and(|p| p.in_place && p.name == path);
    for path in now.iter().filter(|p| *p != LIST && !ours.contains(*p)) {
        if let Some(theirs) = occupied(folder, path).filter(|_| !new_program(path)) {
            return Err(Error::Occupied(theirs));
        }
    }
    now.extend(
        ours.iter()
            .filter(|p| is_program(p) && folder.join(p).is_file())
            .cloned(),
    );
    let text = list(&now);

    // A file that is right already is left alone: a program that runs keeps
    // its DLLs open, and cargo looks at the time a file was written.
    let mut changed: Vec<(&str, &[u8])> = Vec::new();
    for (path, bytes) in files {
        let there = fs::read(folder.join(path));
        if there.ok().as_deref() != Some(*bytes) {
            changed.push((path, bytes));
        }
    }
    let old: Vec<&String> = ours
        .difference(&now)
        .filter(|p| fs::symlink_metadata(folder.join(p)).is_ok())
        .collect();
    let same_list = fs::read(folder.join(LIST)).is_ok_and(|t| t == text.as_bytes());
    if changed.is_empty() && old.is_empty() && program.is_none() && same_list {
        // Nothing but, perhaps, the last step of an earlier stage.
        remove(&folder.join(JOURNAL))?;
        return Ok(text);
    }

    let private = Private::beside(folder)?;
    changed.push((LIST, text.as_bytes()));
    for (path, bytes) in &changed {
        private.put(path, bytes)?;
    }
    if let Some(program) = program {
        (program.write)(&private.0.join(&program.name))?;
    }

    let programs = program.iter().map(|p| p.name.as_str());
    let moved = changed.iter().map(|(path, _)| *path);
    for path in moved.chain(old.iter().map(|p| p.as_str())).chain(programs) {
        can_change(&folder.join(path))?;
    }

    // From here on the folder changes.
    fs::create_dir_all(folder).map_err(failed(folder))?;
    let journal = folder.join(JOURNAL);
    let all: BTreeSet<String> = ours.union(&now).cloned().collect();
    fs::write(&journal, list(&all)).map_err(failed(&journal))?;
    let (last, first) = changed.split_last().expect("the list at least");
    for (path, _) in first {
        private.deliver(path, folder)?;
    }
    if let Some(program) = program {
        private.deliver(&program.name, folder)?;
    }
    for path in old {
        let file = folder.join(path);
        remove(&file)?;
        // A language's folder, when it is empty.
        if let Some(parent) = file.parent().filter(|p| p != folder) {
            let _ = fs::remove_dir(parent);
        }
    }
    private.deliver(last.0, folder)?;
    remove(&journal)?;
    Ok(text)
}

/// What is in the way of `path`: a file or folder of that name, or a file
/// where it needs a folder.
fn occupied(folder: &Path, path: &str) -> Option<PathBuf> {
    let file = folder.join(path);
    if fs::symlink_metadata(&file).is_ok() {
        return Some(file);
    }
    let mut above = file.ancestors().skip(1).take_while(|a| *a != folder);
    above
        .find(|a| a.exists() && !a.is_dir())
        .map(Path::to_path_buf)
}

/// One stage at a time into a folder: cargo runs the build scripts of a
/// workspace's apps side by side. The file is of the user's temporary
/// folder, stays there, and is empty.
fn turn(folder: &Path) -> Result<fs::File> {
    // By the parent's real name: the folder itself may not be there yet.
    let parent = folder.parent().unwrap_or(folder);
    fs::create_dir_all(parent).map_err(failed(parent))?;
    let name = fs::canonicalize(parent).map_err(failed(parent))?;
    let name = name.join(folder.file_name().unwrap_or_default());
    let name = name.to_string_lossy().to_lowercase();
    let file = format!("aluminium-winui-{}.lock", &sha256_of(name.as_bytes())[..16]);
    let file = std::env::temp_dir().join(file);
    let open = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&file);
    let open = open.map_err(failed(&file))?;
    open.lock().map_err(failed(&file))?;
    Ok(open)
}

/// The private folder, gone when it is dropped.
struct Private(PathBuf);

impl Private {
    /// On the same disk as `folder`, so that a move is only a new name.
    fn beside(folder: &Path) -> Result<Self> {
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        let parent = folder.parent().unwrap_or(folder);
        let ours = format!(".{name}.winui-");
        // Those of stages that were killed: this is the only one here now.
        for entry in fs::read_dir(parent).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let process = name.to_str().and_then(|n| n.strip_prefix(&ours));
            if process.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        let private = parent.join(format!("{ours}{}", std::process::id()));
        fs::create_dir_all(&private).map_err(failed(&private))?;
        Ok(Self(private))
    }

    fn put(&self, path: &str, bytes: &[u8]) -> Result<()> {
        let file = self.0.join(path);
        let parent = file.parent().expect("inside the private folder");
        fs::create_dir_all(parent).map_err(failed(parent))?;
        fs::write(&file, bytes).map_err(failed(&file))?;
        // Cargo runs a build script again when a file it names is younger
        // than the script's last start. These are younger than this start.
        let earlier = SystemTime::now() - Duration::from_secs(10);
        let open = fs::File::options().write(true).open(&file);
        open.and_then(|f| f.set_modified(earlier))
            .map_err(failed(&file))?;
        if fs::read(&file).map_err(failed(&file))? != bytes {
            let error = io::Error::other("it does not have the bytes that were written");
            return Err(Error::File(file, error));
        }
        Ok(())
    }

    fn deliver(&self, path: &str, folder: &Path) -> Result<()> {
        let to = folder.join(path);
        let parent = to.parent().expect("inside the folder");
        fs::create_dir_all(parent).map_err(failed(parent))?;
        fs::rename(self.0.join(path), &to).map_err(|error| in_use(&to, error))
    }
}

impl Drop for Private {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn remove(file: &Path) -> Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(in_use(file, error)),
        _ => Ok(()),
    }
}

/// Whether Windows will let `file` be replaced or deleted, asked before
/// anything is: it refuses for a file that a program has open or runs from.
#[cfg(windows)]
fn can_change(file: &Path) -> Result<()> {
    match fs::OpenOptions::new().write(true).open(file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(in_use(file, error)),
        _ => Ok(()),
    }
}

#[cfg(not(windows))]
fn can_change(_: &Path) -> Result<()> {
    Ok(())
}

#[cfg(not(windows))]
fn in_use(file: &Path, error: io::Error) -> Error {
    Error::File(file.to_path_buf(), error)
}

/// The error for a file that could not be replaced or deleted. When programs
/// have it open it names them.
#[cfg(windows)]
fn in_use(file: &Path, error: io::Error) -> Error {
    const SHARING: i32 = 32;
    const LOCKED: i32 = 33;
    const MAPPED: i32 = 1224;
    let by = users::of(file);
    if by.is_empty()
        && ![SHARING, LOCKED, MAPPED]
            .map(Some)
            .contains(&error.raw_os_error())
    {
        return Error::File(file.to_path_buf(), error);
    }
    Error::InUse {
        file: file.to_path_buf(),
        by,
    }
}

/// Windows' Restart Manager, which installers ask the same question.
#[cfg(windows)]
mod users {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt as _;
    use std::path::Path;
    use std::ptr::null;

    /// `RM_PROCESS_INFO`.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct User {
        process: u32,
        started: [u32; 2],
        name: [u16; 256],
        service: [u16; 64],
        kind: u32,
        status: u32,
        session: u32,
        restartable: i32,
    }

    #[link(name = "rstrtmgr")]
    extern "system" {
        fn RmStartSession(session: *mut u32, flags: u32, key: *mut u16) -> u32;
        fn RmRegisterResources(
            session: u32,
            files: u32,
            names: *const *const u16,
            processes: u32,
            _: *const c_void,
            services: u32,
            _: *const c_void,
        ) -> u32;
        fn RmGetList(
            session: u32,
            needed: *mut u32,
            count: *mut u32,
            users: *mut User,
            reasons: *mut u32,
        ) -> u32;
        fn RmEndSession(session: u32) -> u32;
    }

    /// The programs that have `file` open, by name and process number.
    /// Empty when there is none or Windows does not say.
    pub fn of(file: &Path) -> Vec<String> {
        let name: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
        let mut key = [0; 33];
        let mut session = 0;
        let empty = User {
            process: 0,
            started: [0; 2],
            name: [0; 256],
            service: [0; 64],
            kind: 0,
            status: 0,
            session: 0,
            restartable: 0,
        };
        let mut users = vec![empty; 16];
        let (mut needed, mut count, mut reasons) = (0, users.len() as u32, 0);
        // SAFETY: the key has room for 32 characters and a zero; the file's
        // name ends in one; `count` says how many `users` has room for; the
        // session is ended once.
        let listed = unsafe {
            if RmStartSession(&mut session, 0, key.as_mut_ptr()) != 0 {
                return Vec::new();
            }
            let names = [name.as_ptr()];
            let asked = RmRegisterResources(session, 1, names.as_ptr(), 0, null(), 0, null()) == 0;
            let listed = asked
                && RmGetList(
                    session,
                    &mut needed,
                    &mut count,
                    users.as_mut_ptr(),
                    &mut reasons,
                ) == 0;
            RmEndSession(session);
            listed
        };
        users.truncate(if listed { count as usize } else { 0 });
        let name = |user: &User| {
            let end = user.name.iter().position(|c| *c == 0);
            let name = String::from_utf16_lossy(&user.name[..end.unwrap_or(256)]);
            format!("{name} (process {})", user.process)
        };
        users.iter().map(name).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Scratch;

    /// Every file under `folder` with its text.
    fn all(folder: &Path) -> Vec<(String, String)> {
        fn walk(folder: &Path, root: &Path, found: &mut Vec<(String, String)>) {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, root, found);
                } else {
                    let name = path.strip_prefix(root).unwrap().to_str().unwrap();
                    let text = fs::read_to_string(&path).unwrap();
                    found.push((name.replace('\\', "/"), text));
                }
            }
        }
        let mut found = Vec::new();
        walk(folder, folder, &mut found);
        found.sort();
        found
    }

    fn names(folder: &Path) -> Vec<String> {
        all(folder).into_iter().map(|(name, _)| name).collect()
    }

    fn one(path: &'static str, text: &'static str) -> (&'static str, &'static [u8]) {
        (path, text.as_bytes())
    }

    #[test]
    fn files_come_change_and_go_and_the_list_follows() {
        let root = Scratch::new();
        let to = root.join("new/app");
        deliver(&to, &[one("a", "1"), one("de/b", "2"), one("c", "3")], None).unwrap();
        fs::write(to.join("own"), "the app's").unwrap();
        let text = deliver(&to, &[one("a", "4"), one("c", "3")], None).unwrap();
        assert_eq!(text, "a\nc\nwinui-files.txt\n");
        assert_eq!(fs::read_to_string(to.join(LIST)).unwrap(), text);
        assert_eq!(names(&to), ["a", "c", "own", LIST]);
        assert_eq!(fs::read_to_string(to.join("a")).unwrap(), "4");
        assert!(!to.join("de").exists(), "the empty folder goes too");
        // Nothing is left beside it.
        assert_eq!(fs::read_dir(root.join("new")).unwrap().count(), 1);
    }

    #[test]
    fn a_file_of_the_apps_is_never_replaced() {
        let root = Scratch::new();
        fs::write(root.join("resources.pri"), "the app's").unwrap();
        fs::write(root.join("de"), "a file").unwrap();
        let before = all(&root);
        for (path, theirs) in [("resources.pri", "resources.pri"), ("de/b", "de")] {
            let error = deliver(&root, &[one("a", "1"), one(path, "2")], None).unwrap_err();
            let Error::Occupied(file) = &error else {
                panic!("{error}");
            };
            assert_eq!(*file, root.join(theirs));
            assert_eq!(all(&root), before);
        }
    }

    #[test]
    fn a_stage_that_stopped_halfway_is_finished_by_the_next() {
        let root = Scratch::new();
        deliver(&root, &[one("a", "1"), one("old", "1")], None).unwrap();
        // One stopped after its first moves: a new file is there, and only
        // the journal says whose it is.
        fs::write(root.join(JOURNAL), "a\nb\nold\nwinui-files.txt\n").unwrap();
        fs::write(root.join("b"), "2").unwrap();
        // It was killed, so its private folder is still there.
        let name = root.file_name().unwrap().to_str().unwrap();
        let private = root.with_file_name(format!(".{name}.winui-1"));
        fs::create_dir_all(private.join("de")).unwrap();
        deliver(&root, &[one("a", "3"), one("b", "3")], None).unwrap();
        assert_eq!(names(&root), ["a", "b", LIST]);
        assert!(!private.exists());
        // One stopped before its very last step.
        fs::write(root.join(JOURNAL), "a\n").unwrap();
        deliver(&root, &[one("a", "3"), one("b", "3")], None).unwrap();
        assert_eq!(names(&root), ["a", "b", LIST]);
    }

    /// A move that fails after another was made. (Windows sees this one
    /// before the first.)
    #[test]
    fn an_error_between_two_moves_is_mended_by_the_next_stage() {
        let root = Scratch::new();
        deliver(&root, &[one("b", "1")], None).unwrap();
        fs::remove_file(root.join("b")).unwrap();
        fs::create_dir_all(root.join("b/in the way")).unwrap();
        deliver(&root, &[one("a", "2"), one("b", "2")], None).unwrap_err();
        assert_eq!(root.join("a").exists(), cfg!(not(windows)));
        assert_eq!(
            fs::read_to_string(root.join(LIST)).unwrap(),
            "b\nwinui-files.txt\n"
        );
        fs::remove_dir_all(root.join("b")).unwrap();
        // `a` is ours, though the list does not say so.
        deliver(&root, &[one("a", "3"), one("b", "3")], None).unwrap();
        assert_eq!(names(&root), ["a", "b", LIST]);
    }

    #[test]
    fn an_error_before_the_moves_leaves_the_folder_as_it_was() {
        let root = Scratch::new();
        let to = root.join("app");
        deliver(&to, &[one("a", "1"), one("old", "1")], None).unwrap();
        let before = all(&to);
        let broken = Program {
            name: "app.exe".into(),
            in_place: false,
            write: &|path| {
                fs::write(path, "half").unwrap();
                Err(Error::NoCache)
            },
        };
        let error = deliver(&to, &[one("a", "2"), one("b", "2")], Some(&broken));
        assert!(matches!(error, Err(Error::NoCache)));
        assert_eq!(all(&to), before);
        assert_eq!(fs::read_dir(&*root).unwrap().count(), 1);
    }

    #[test]
    fn a_program_is_ours_once_we_put_it_there() {
        let root = Scratch::new();
        let write = |path: &Path| fs::write(path, "new").map_err(failed(path));
        let program = |name: &str, in_place| Program {
            name: name.into(),
            in_place,
            write: &write,
        };
        fs::write(root.join("app.exe"), "the app's").unwrap();
        let error = deliver(&root, &[], Some(&program("app.exe", false)));
        assert!(matches!(error, Err(Error::Occupied(_))));
        // The caller named this very file.
        deliver(&root, &[], Some(&program("app.exe", true))).unwrap();
        // Again, and another one; the first stays on the list.
        deliver(&root, &[], Some(&program("app.exe", false))).unwrap();
        deliver(&root, &[], Some(&program("b.exe", false))).unwrap();
        let text = deliver(&root, &[one("a", "1")], None).unwrap();
        assert_eq!(text, "a\napp.exe\nb.exe\nwinui-files.txt\n");
        assert_eq!(names(&root), ["a", "app.exe", "b.exe", LIST]);
    }

    /// The list is a file anyone may edit.
    #[test]
    fn a_list_reaches_nothing_outside_the_folder() {
        let root = Scratch::new();
        let to = root.join("app");
        fs::create_dir_all(&to).unwrap();
        fs::write(root.join("precious"), "").unwrap();
        let absolute = root.join("precious");
        let list = format!("../precious\n{}\n\n", absolute.display());
        fs::write(to.join(LIST), list).unwrap();
        deliver(&to, &[one("a", "1")], None).unwrap();
        assert!(absolute.exists());
    }

    /// Two build scripts at once, as cargo runs those of one workspace.
    #[test]
    fn two_at_once_take_turns() {
        let root = Scratch::new();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| deliver(&root, &[one("a", "1"), one("b", "2")], None).unwrap());
            }
        });
        assert_eq!(names(&root), ["a", "b", LIST]);
    }

    /// What cargo needs so that it does not run the script again for nothing.
    #[test]
    fn a_right_file_is_left_alone_and_a_new_one_is_older_than_the_script() {
        let root = Scratch::new();
        let start = SystemTime::now();
        let time = || fs::metadata(root.join("a")).unwrap().modified().unwrap();
        deliver(&root, &[one("a", "1")], None).unwrap();
        let first = time();
        assert!(first < start);
        deliver(&root, &[one("a", "1"), one("b", "1")], None).unwrap();
        assert_eq!(time(), first);
    }

    #[test]
    #[cfg(windows)]
    fn a_file_in_use_names_the_program_and_changes_nothing() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let root = Scratch::new();
        deliver(&root, &[one("a", "1"), one("old", "1")], None).unwrap();
        for file in ["a", "old"] {
            let open = fs::OpenOptions::new()
                .read(true)
                .share_mode(1) // reading
                .open(root.join(file))
                .unwrap();
            let error = deliver(&root, &[one("b", "2"), one("a", "2")], None).unwrap_err();
            let Error::InUse { by, .. } = &error else {
                panic!("{error}");
            };
            let us = format!("(process {})", std::process::id());
            assert!(by.iter().any(|by| by.ends_with(&us)), "{error}");
            assert_eq!(names(&root), ["a", "old", LIST]);
            drop(open);
        }
        deliver(&root, &[one("b", "2"), one("a", "2")], None).unwrap();
        assert_eq!(names(&root), ["a", "b", LIST]);
    }

    /// As in a program that runs: nobody has the file open, and Windows
    /// still does not let go of it.
    #[test]
    #[cfg(windows)]
    fn a_dll_that_is_loaded_is_in_use() {
        use std::ffi::c_void;
        use std::os::windows::ffi::OsStrExt as _;
        #[link(name = "kernel32")]
        extern "system" {
            fn LoadLibraryW(name: *const u16) -> *mut c_void;
            fn FreeLibrary(library: *mut c_void) -> i32;
        }
        let root = Scratch::new();
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let dll = fs::read(system.join("System32").join("version.dll")).unwrap();
        deliver(&root, &[("a.dll", &dll), one("b", "1")], None).unwrap();
        let name = root.join("a.dll");
        let name: Vec<u16> = name.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: the name ends in a zero.
        let library = unsafe { LoadLibraryW(name.as_ptr()) };
        assert!(!library.is_null());
        for files in [&[one("a.dll", "2"), one("b", "2")][..], &[one("b", "2")]] {
            let error = deliver(&root, files, None).unwrap_err();
            let Error::InUse { file, by } = &error else {
                panic!("{error}");
            };
            assert!(file.ends_with("a.dll") && !by.is_empty(), "{error}");
            assert_eq!(fs::read(root.join("b")).unwrap(), b"1");
            // The same files as before are no reason to stop.
            deliver(&root, &[("a.dll", &dll), one("b", "1")], None).unwrap();
        }
        // SAFETY: loaded above, and nothing of it is used.
        unsafe { FreeLibrary(library) };
        deliver(&root, &[one("a.dll", "2"), one("b", "2")], None).unwrap();
        assert_eq!(fs::read(root.join("b")).unwrap(), b"2");
    }
}
