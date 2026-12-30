//! Files put into a program's folder, all or none as far as Windows lets it.
//!
//! They are written and read back in a work folder beside it first: an error
//! up to there leaves the program's folder as it was. Then they are moved
//! in, what an earlier stage put there and this one does not is deleted, and
//! the list of what is there is written last. From the first move to the
//! list, a second list (`JOURNAL`) names everything that may be ours, so that
//! whatever stops it, however often, the next stage knows its own files and
//! finishes the job.
//!
//! A file is ours when it has the bytes the pin says, or when one of the two
//! lists names it. Every other file is the app's, also one that comes while
//! a stage runs. The folder is for Windows, so names that differ only in case
//! are one name.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::fetch::{checked, sha256_of};
use crate::pin::{File, LIST};
use crate::work::Folder;
use crate::{Error, Result};

const JOURNAL: &str = "winui-files.unfinished";

/// How both lists start; the name of the pin follows.
const START: &str = "# Put here by aluminium-winui-setup: ";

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

/// A path in the folder. Two that differ only in (ASCII) case are the same;
/// a set keeps the spelling that came first.
#[derive(Debug, Clone)]
struct Name(String);

impl Name {
    fn key(&self) -> impl Iterator<Item = u8> + '_ {
        self.0.bytes().map(|b| b.to_ascii_lowercase())
    }
}

impl Ord for Name {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key().cmp(other.key())
    }
}

impl PartialOrd for Name {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Name {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Name {}

impl From<&str> for Name {
    fn from(path: &str) -> Self {
        Self(path.into())
    }
}

type Names = BTreeSet<Name>;

/// A list of ours.
struct List {
    pin: String,
    paths: Names,
}

/// The list in `folder`, if there is one. A file of that name in any other
/// form is the app's: so no line of a list ever leads out of the folder.
fn listed(folder: &Path, name: &str) -> Result<Option<List>> {
    let file = folder.join(name);
    let bytes = match fs::read(&file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) if file.is_dir() => return Err(Error::Occupied(file)),
        read => read.map_err(failed(&file))?,
    };
    let inside = |line: &str| {
        let mut parts = Path::new(line).components();
        !line.is_empty() && parts.all(|part| matches!(part, Component::Normal(_)))
    };
    let ours = || {
        let text = std::str::from_utf8(&bytes).ok()?.strip_suffix('\n')?;
        let mut lines = text.lines();
        let pin = lines.next()?.strip_prefix(START)?.to_string();
        let paths: Names = lines.map(Name::from).collect();
        let whole = paths.contains(&LIST.into()) && paths.iter().all(|p| inside(&p.0));
        whole.then_some(List { pin, paths })
    };
    ours().map(Some).ok_or(Error::Occupied(file))
}

fn list(pin: &str, paths: &Names) -> String {
    let paths: String = paths.iter().map(|p| format!("{}\n", p.0)).collect();
    format!("{START}{pin}\n{paths}")
}

/// What was done.
#[derive(Debug)]
pub(crate) struct Delivered {
    /// What `LIST` says.
    pub list: String,
    /// The name of another pin whose files were there.
    pub replaced: Option<String>,
}

/// Put `files` of the pin with this name, and a program, into `folder`.
/// `others` are the pin's files that are not wanted, with their SHA-256.
///
/// Programs of earlier stages stay, and stay on the list.
pub(crate) fn deliver(
    folder: &Path,
    pin: &str,
    files: &[(&str, &[u8])],
    others: &[(File, &str)],
    program: Option<&Program<'_>>,
) -> Result<Delivered> {
    let folder = &std::path::absolute(folder).map_err(failed(folder))?;
    let turn = turn(folder)?;
    let parent = folder.parent().unwrap_or(folder);
    Folder::clear(parent, &turn.of);
    let lists = [listed(folder, LIST)?, listed(folder, JOURNAL)?];
    let lists = || lists.iter().flatten();
    let replaced = lists().map(|l| &l.pin).find(|p| *p != pin).cloned();
    let mut ours: Names = lists().flat_map(|l| l.paths.iter().cloned()).collect();
    for (file, hash) in others {
        if checked(&folder.join(file.path), Some(file.size), hash).is_ok() {
            ours.insert(file.path.into());
        }
    }

    // A file that is right already is left alone: a program that runs keeps
    // its DLLs open, and cargo looks at the time a file was written.
    let mut changed: Vec<(&str, &[u8])> = Vec::new();
    for (path, bytes) in files {
        let there = fs::read(folder.join(path));
        if there.ok().as_deref() != Some(*bytes) {
            changed.push((path, bytes));
        }
    }
    let moved = changed.iter().map(|(path, _)| *path);
    let moved: Vec<&str> = moved.chain(program.map(|p| p.name.as_str())).collect();
    // Ours under another spelling: they get the new one.
    let spelled: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, _)| *path)
        .chain(program.map(|p| p.name.as_str()))
        .filter_map(|path| Some((ours.get(&path.into())?.0.as_str(), path)))
        .filter(|(before, path)| before != path)
        .collect();
    // What is not there now is not ours to replace later. Looked up before
    // the next check, so that nothing comes between the two.
    let there = |path: &str| fs::symlink_metadata(folder.join(path)).is_ok();
    let spelled_anew = |path: &str| spelled.iter().any(|(_, now)| *now == path);
    let mut absent: Names = moved
        .iter()
        .chain(&[LIST, JOURNAL])
        .filter(|p| !there(p) && !spelled_anew(p))
        .map(|p| Name::from(*p))
        .collect();
    for path in moved.iter().filter(|p| !ours.contains(&Name::from(**p))) {
        let in_place = program.is_some_and(|p| p.in_place && p.name == *path);
        if let Some(theirs) = occupied(folder, path).filter(|_| !in_place) {
            return Err(Error::Occupied(theirs));
        }
    }

    let mut now: Names = files.iter().map(|(path, _)| Name::from(*path)).collect();
    now.insert(LIST.into());
    now.extend(program.map(|p| Name(p.name.clone())));
    now.extend(
        ours.iter()
            .filter(|p| is_program(&p.0) && folder.join(&p.0).is_file())
            .cloned(),
    );
    let text = list(pin, &now);
    let old: Vec<&str> = ours
        .difference(&now)
        .map(|p| p.0.as_str())
        .filter(|p| there(p))
        .collect();
    let same_list = fs::read(folder.join(LIST)).is_ok_and(|t| t == text.as_bytes());
    let delivered = Delivered {
        list: text.clone(),
        replaced,
    };
    if changed.is_empty() && old.is_empty() && program.is_none() && same_list {
        // Nothing but, perhaps, the last step of an earlier stage.
        remove(&folder.join(JOURNAL))?;
        return Ok(delivered);
    }

    let work = Folder::new(parent, &turn.of)?;
    // Cargo runs a build script again when a file it names is younger than
    // the script's last start. These are to be older than this start. But an
    // app of another pin has to stage its own again: for it, and once more
    // for this one, the list is as young as it is.
    let earlier = SystemTime::now() - Duration::from_secs(10);
    for (path, bytes) in &changed {
        put(&work, path, bytes, Some(earlier))?;
    }
    let time = delivered.replaced.is_none().then_some(earlier);
    put(&work, LIST, text.as_bytes(), time)?;
    let all: Names = ours.union(&now).cloned().collect();
    put(&work, JOURNAL, list(pin, &all).as_bytes(), None)?;
    if let Some(program) = program {
        (program.write)(&work.join(&program.name))?;
    }

    for path in moved
        .iter()
        .copied()
        .chain(old.iter().copied())
        .chain(spelled.iter().map(|(before, _)| *before))
        .chain([LIST])
    {
        let file = folder.join(path);
        if absent.contains(&path.into()) && there(path) {
            return Err(Error::Occupied(file));
        }
        can_change(&file)?;
    }

    // From here on the folder changes. The journal, too, is whole or not
    // there: it may be the only one that knows an earlier stage's files.
    fs::create_dir_all(folder).map_err(failed(folder))?;
    move_in(&work, JOURNAL, folder, absent.contains(&JOURNAL.into()))?;
    let mut change = || {
        for (before, path) in &spelled {
            respell(folder, before, path)?;
        }
        for path in &moved {
            move_in(&work, path, folder, absent.contains(&Name::from(*path)))?;
            absent.remove(&Name::from(*path));
        }
        for path in &old {
            let file = folder.join(path);
            remove(&file)?;
            remove_empty_parent(&file, folder);
        }
        move_in(&work, LIST, folder, absent.contains(&LIST.into()))
    };
    if let Err(error) = change() {
        // What never got there may be the app's by the next stage, so the
        // journal does not name it any more.
        absent.remove(&LIST.into());
        let came: Names = all.difference(&absent).cloned().collect();
        let _ = put(&work, JOURNAL, list(pin, &came).as_bytes(), None)
            .and_then(|()| move_in(&work, JOURNAL, folder, false));
        return Err(error);
    }
    remove(&folder.join(JOURNAL))?;
    Ok(delivered)
}

/// Give a file of ours the spelling it has now.
fn respell(folder: &Path, before: &str, path: &str) -> Result<()> {
    let (from, to) = (folder.join(before), folder.join(path));
    let parent = to.parent().expect("inside the folder");
    fs::create_dir_all(parent).map_err(failed(parent))?;
    match step().and_then(|()| fs::rename(&from, &to)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(in_use(&from, error)),
        _ => {
            remove_empty_parent(&from, folder);
            Ok(())
        }
    }
}

/// A language's folder, when it is empty.
fn remove_empty_parent(file: &Path, folder: &Path) {
    if let Some(parent) = file.parent().filter(|p| *p != folder) {
        let _ = fs::remove_dir(parent);
    }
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

/// The only stage into a folder, until it is dropped.
struct Turn {
    /// The folder's name in full, in small letters.
    of: String,
    _lock: fs::File,
}

/// One stage at a time into a folder: cargo runs the build scripts of a
/// workspace's apps side by side. The file is of the user's temporary
/// folder, stays there, and is empty.
fn turn(folder: &Path) -> Result<Turn> {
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
    Ok(Turn {
        of: name,
        _lock: open,
    })
}

/// Write a file into the work folder and read it back.
fn put(work: &Path, path: &str, bytes: &[u8], time: Option<SystemTime>) -> Result<()> {
    let file = work.join(path);
    let parent = file.parent().expect("inside the work folder");
    fs::create_dir_all(parent).map_err(failed(parent))?;
    fs::write(&file, bytes).map_err(failed(&file))?;
    if let Some(time) = time {
        let open = fs::File::options().write(true).open(&file);
        open.and_then(|f| f.set_modified(time))
            .map_err(failed(&file))?;
    }
    if fs::read(&file).map_err(failed(&file))? != bytes {
        let error = io::Error::other("it does not have the bytes that were written");
        return Err(Error::File(file, error));
    }
    Ok(())
}

/// Move a file from the work folder to its place. `new`: nothing was there,
/// and what is there now is the app's.
fn move_in(work: &Path, path: &str, folder: &Path, new: bool) -> Result<()> {
    let (from, to) = (work.join(path), folder.join(path));
    let parent = to.parent().expect("inside the folder");
    fs::create_dir_all(parent).map_err(failed(parent))?;
    step().map_err(|error| in_use(&to, error))?;
    if new {
        // A second name for the file, which the system refuses if there is
        // one like it; then the first one goes.
        match fs::hard_link(&from, &to) {
            Ok(()) => return fs::remove_file(&from).map_err(failed(&from)),
            // A disk without second names (FAT): looked at once more.
            Err(_) if fs::symlink_metadata(&to).is_err() => {}
            Err(_) => return Err(Error::Occupied(to)),
        }
    }
    fs::rename(&from, &to).map_err(|error| in_use(&to, error))
}

fn remove(file: &Path) -> Result<()> {
    match step().and_then(|()| fs::remove_file(file)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(in_use(file, error)),
        _ => Ok(()),
    }
}

/// Before each change of the folder: where a test stops a stage.
#[cfg(not(test))]
fn step() -> io::Result<()> {
    Ok(())
}
#[cfg(test)]
use tests::step;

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
    use std::cell::{Cell, RefCell};

    use super::*;
    use crate::scratch::Scratch;

    thread_local! {
        /// How many changes of a folder a stage of this thread may still make.
        static STEPS: Cell<usize> = const { Cell::new(usize::MAX) };
        /// What the app does before each of them.
        static MEANWHILE: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
    }

    pub(super) fn step() -> io::Result<()> {
        MEANWHILE.with_borrow(|app| app.iter().for_each(|app| app()));
        let left = STEPS.get();
        STEPS.set(left.saturating_sub(1));
        match left {
            0 => Err(io::Error::other("stopped")),
            _ => Ok(()),
        }
    }

    const PIN: &str = "one";

    /// Of one pin, all of its files.
    fn deliver(
        folder: &Path,
        files: &[(&str, &[u8])],
        program: Option<&Program<'_>>,
    ) -> Result<String> {
        super::deliver(folder, PIN, files, &[], program).map(|d| d.list)
    }

    fn of(pin: &str, paths: &[&str]) -> String {
        list(pin, &paths.iter().map(|p| Name::from(*p)).collect())
    }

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
        assert_eq!(text, of(PIN, &["a", "c", LIST]));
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

    /// Stopped twice, before any change it makes: the third stage finishes,
    /// leaves nothing of the others, and nothing of the app's was touched.
    #[test]
    fn a_stage_that_was_stopped_twice_anywhere_is_finished_by_the_next() {
        let stop = |folder: &Path, pin: &str, files: &[(&str, &[u8])], steps: usize| {
            STEPS.set(steps);
            let done = super::deliver(folder, pin, files, &[], None);
            STEPS.set(usize::MAX);
            done.is_err()
        };
        let second = [one("a", "2"), one("only/second", "2")];
        let third = [one("a", "3"), one("b", "3")];
        let mut stops = 0;
        for first_stop in 0.. {
            let mut again = false;
            for second_stop in 0.. {
                let root = Scratch::new();
                deliver(&root, &[one("a", "1"), one("old", "1")], None).unwrap();
                fs::write(root.join("own"), "the app's").unwrap();
                again = stop(&root, "two", &second, first_stop);
                let stopped = stop(&root, "three", &third, second_stop);
                super::deliver(&root, "three", &third, &[], None).unwrap();
                assert_eq!(
                    names(&root),
                    ["a", "b", "own", LIST],
                    "{first_stop} {second_stop}"
                );
                assert_eq!(fs::read_to_string(root.join("a")).unwrap(), "3");
                let list = fs::read_to_string(root.join(LIST)).unwrap();
                assert_eq!(list, of("three", &["a", "b", LIST]));
                stops += 1;
                if !stopped {
                    break;
                }
            }
            if !again {
                break;
            }
        }
        assert!(stops > 30, "{stops}");
    }

    /// What the pin says is ours with no list at all: it was deleted, or a
    /// stage was stopped and its journal too is gone.
    #[test]
    fn the_pins_own_files_are_ours_without_a_list() {
        let root = Scratch::new();
        let files = [one("a", "1"), one("de/b", "1"), one("fr/b", "2")];
        deliver(&root, &files, None).unwrap();
        fs::remove_file(root.join(LIST)).unwrap();
        deliver(&root, &files, None).unwrap();
        assert_eq!(names(&root), ["a", "de/b", "fr/b", LIST]);
        // Those that are not wanted go; what only has such a name stays.
        fs::remove_file(root.join(LIST)).unwrap();
        fs::write(root.join("fr/b"), "x").unwrap();
        let hashes = ["1", "2"].map(|text| sha256_of(text.as_bytes()));
        let file = |path| File {
            package: "",
            size: 1,
            path,
        };
        let others = [(file("de/b"), &*hashes[0]), (file("fr/b"), &*hashes[1])];
        super::deliver(&root, PIN, &files[..1], &others, None).unwrap();
        assert_eq!(names(&root), ["a", "fr/b", LIST]);
        // Other bytes and no list: the app's.
        fs::remove_file(root.join(LIST)).unwrap();
        fs::write(root.join("a"), "x").unwrap();
        let before = all(&root);
        let error = deliver(&root, &files[..1], None);
        assert!(matches!(error, Err(Error::Occupied(_))));
        assert_eq!(all(&root), before);
    }

    #[test]
    fn a_list_that_is_not_ours_is_the_apps() {
        for name in [LIST, JOURNAL] {
            for text in [
                "",
                "my own notes\n",
                "a\nwinui-files.txt\n",
                &of(PIN, &["../precious", LIST]),
                &of(PIN, &["/precious", LIST]),
                &of(PIN, &["", LIST]),
                &of(PIN, &["a"]),
                of(PIN, &["a", LIST]).trim_end(),
            ] {
                let root = Scratch::new();
                fs::write(root.join(name), text).unwrap();
                let error = deliver(&root, &[one("a", "1")], None).unwrap_err();
                let Error::Occupied(file) = &error else {
                    panic!("{error}");
                };
                assert_eq!(*file, root.join(name));
                assert_eq!(all(&root), [(name.to_string(), text.to_string())]);
            }
            let root = Scratch::new();
            fs::create_dir(root.join(name)).unwrap();
            let error = deliver(&root, &[one("a", "1")], None);
            assert!(matches!(error, Err(Error::Occupied(_))));
        }
    }

    /// The new spelling is there, on a disk that tells the two apart too.
    #[test]
    fn a_name_that_changed_only_in_case_is_the_same_file() {
        let root = Scratch::new();
        let before = [
            one("Lang.dll", "1"),
            one("de-de/B.mui", "1"),
            one("Same.dll", "1"),
        ];
        deliver(&root, &before, None).unwrap();
        // Another pin: the same bytes, and others.
        let after = [
            one("lang.dll", "1"),
            one("de-DE/b.mui", "2"),
            one("Same.dll", "1"),
        ];
        let done = super::deliver(&root, "two", &after, &[], None).unwrap();
        assert_eq!(
            done.list,
            of("two", &["de-DE/b.mui", "lang.dll", "Same.dll", LIST])
        );
        let found = names(&root);
        assert_eq!(found.len(), 4, "{found:?}");
        assert!(found.contains(&"lang.dll".into()), "{found:?}");
        for (path, bytes) in after {
            assert_eq!(fs::read(root.join(path)).unwrap(), bytes);
        }
    }

    #[test]
    fn a_program_staged_again_in_another_spelling_is_ours() {
        let root = Scratch::new();
        for (name, bytes) in [("MyApp.exe", "1"), ("myapp.exe", "2")] {
            let write = |path: &Path| fs::write(path, bytes).map_err(failed(path));
            let program = Program {
                name: name.into(),
                in_place: false,
                write: &write,
            };
            let text = deliver(&root, &[one("a", "1")], Some(&program)).unwrap();
            assert_eq!(text, of(PIN, &["a", name, LIST]));
            assert_eq!(names(&root), {
                let mut all = vec!["a", name, LIST];
                all.sort();
                all
            });
            assert_eq!(fs::read_to_string(root.join(name)).unwrap(), bytes);
        }
    }

    /// The app's own tool makes a file while the program is prepared.
    #[test]
    fn a_file_that_comes_while_a_stage_is_prepared_is_the_apps() {
        let root = Scratch::new();
        let theirs = root.join("resources.pri");
        let write = |path: &Path| {
            fs::write(&theirs, "the app's").unwrap();
            fs::write(path, "new").map_err(failed(path))
        };
        let program = Program {
            name: "app.exe".into(),
            in_place: false,
            write: &write,
        };
        let files = [one("a", "1"), one("resources.pri", "2")];
        let error = deliver(&root, &files, Some(&program)).unwrap_err();
        assert!(matches!(&error, Error::Occupied(file) if *file == theirs));
        let all = all(&root);
        assert_eq!(all, [("resources.pri".into(), "the app's".into())]);
    }

    /// And one that comes between two moves, at any of them: it stays, in the
    /// next stage too, which finishes once it is gone.
    #[test]
    fn a_file_that_comes_between_two_moves_is_the_apps() {
        let files = [one("a", "1"), one("resources.pri", "2"), one("z", "1")];
        for path in ["a", "resources.pri", "z", LIST] {
            let root = Scratch::new();
            let theirs = root.join(path);
            let (file, journal) = (theirs.clone(), root.join(JOURNAL));
            MEANWHILE.set(Some(Box::new(move || {
                if journal.exists() && !file.exists() {
                    fs::write(&file, "the app's").unwrap();
                }
            })));
            let first = deliver(&root, &files, None);
            MEANWHILE.set(None);
            for error in [first, deliver(&root, &files, None)] {
                assert!(
                    matches!(&error, Err(Error::Occupied(file)) if *file == theirs),
                    "{path}"
                );
                assert_eq!(fs::read_to_string(&theirs).unwrap(), "the app's");
            }
            fs::remove_file(&theirs).unwrap();
            deliver(&root, &files, None).unwrap();
            assert_eq!(names(&root), ["a", "resources.pri", LIST, "z"]);
        }
    }

    /// A stage that was killed leaves its work folder; the app may have one
    /// that looks the same.
    #[test]
    fn the_work_folder_of_a_killed_stage_goes_and_the_apps_folder_stays() {
        let root = Scratch::new();
        let to = root.join("app");
        let killed = Folder::new(&root, &turn(&to).unwrap().of).unwrap();
        fs::write(killed.join("a.dll"), "").unwrap();
        let left = killed.to_path_buf();
        std::mem::forget(killed);
        for name in [".app.winui-1987", ".winui-1987-0"] {
            fs::create_dir(root.join(name)).unwrap();
            fs::write(root.join(name).join("notes"), "the app's").unwrap();
        }
        deliver(&to, &[one("a", "1")], None).unwrap();
        assert!(!left.exists());
        assert!(root.join(".app.winui-1987/notes").exists());
        assert!(root.join(".winui-1987-0/notes").exists());
    }

    /// As long as a name may be.
    #[test]
    fn a_folder_with_a_long_name_is_staged() {
        let root = Scratch::new();
        // Windows counts the whole path.
        let to = root.join("n".repeat(if cfg!(windows) { 60 } else { 250 }));
        deliver(&to, &[one("a", "1")], None).unwrap();
        assert_eq!(names(&to), ["a", LIST]);
    }

    /// Two apps in one target folder, each with a pin of its own.
    #[test]
    fn another_pins_files_are_replaced_and_said_and_its_app_is_told_by_the_time() {
        let root = Scratch::new();
        let time = || fs::metadata(root.join(LIST)).unwrap().modified().unwrap();
        let stage = |pin: &str, text: &'static str| {
            super::deliver(&root, pin, &[one("a", text)], &[], None).unwrap()
        };
        let start = SystemTime::now() - Duration::from_secs(1);
        assert_eq!(stage("one", "1").replaced, None);
        assert!(time() < start);
        assert_eq!(stage("two", "2").replaced.as_deref(), Some("one"));
        assert!(time() > start, "cargo sees that it changed");
        assert_eq!(stage("two", "2").replaced, None);
        assert_eq!(stage("one", "1").replaced.as_deref(), Some("two"));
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
        assert_eq!(text, of(PIN, &["a", "app.exe", "b.exe", LIST]));
        assert_eq!(names(&root), ["a", "app.exe", "b.exe", LIST]);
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

    /// Windows lets it be written and not be replaced, which shows only
    /// when it is moved: after others were.
    #[test]
    #[cfg(windows)]
    fn a_file_that_fails_late_is_named_and_the_next_stage_finishes() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let root = Scratch::new();
        deliver(&root, &[one("a", "1"), one("b", "1")], None).unwrap();
        let open = fs::OpenOptions::new()
            .read(true)
            .share_mode(3) // reading and writing, not deleting
            .open(root.join("b"))
            .unwrap();
        let error = deliver(&root, &[one("a", "2"), one("b", "2")], None).unwrap_err();
        let Error::InUse { file, by } = &error else {
            panic!("{error}");
        };
        assert!(file.ends_with("b") && !by.is_empty(), "{error}");
        assert_eq!(fs::read_to_string(root.join("a")).unwrap(), "2");
        assert!(root.join(JOURNAL).exists());
        drop(open);
        deliver(&root, &[one("a", "2"), one("b", "2")], None).unwrap();
        assert_eq!(names(&root), ["a", "b", LIST]);
        assert_eq!(fs::read_to_string(root.join("b")).unwrap(), "2");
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
