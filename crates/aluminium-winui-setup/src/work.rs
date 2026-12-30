//! Work folders: short names, none twice, gone when they are dropped.
//!
//! They hold Microsoft's files, so they are never in the system's temporary
//! folder, only beside what is made: in `target`, in the cache, or beside
//! the folder an app names.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::{Error, Result};

const START: &str = ".winui-";
/// Says whose the folder is. A name proves nothing.
const MARKER: &str = "winui-work";

pub(crate) struct Folder(PathBuf);

fn marker(owner: &str) -> String {
    format!("A work folder of aluminium-winui-setup, which deletes it. For:\n{owner}\n")
}

impl Folder {
    /// A new folder in `parent`, for the work on `owner`.
    pub fn new(parent: &Path, owner: &str) -> Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        fs::create_dir_all(parent).map_err(|e| Error::File(parent.into(), e))?;
        loop {
            let next = NEXT.fetch_add(1, Ordering::Relaxed);
            let folder = parent.join(format!("{START}{}-{next}", std::process::id()));
            match fs::create_dir(&folder) {
                // Of a process that had our number, or anyone's.
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                made => made.map_err(|e| Error::File(folder.clone(), e))?,
            }
            let folder = Self(folder);
            let file = folder.0.join(MARKER);
            fs::write(&file, marker(owner)).map_err(|e| Error::File(file, e))?;
            return Ok(folder);
        }
    }

    /// Delete what processes that were killed left in `parent` of their work
    /// on `owner`. Only for who knows that nobody else works on it now.
    pub fn clear(parent: &Path, owner: &str) {
        for entry in fs::read_dir(parent).into_iter().flatten().flatten() {
            let ours = entry.file_name().to_string_lossy().starts_with(START)
                && fs::read(entry.path().join(MARKER)).is_ok_and(|t| t == marker(owner).as_bytes());
            if ours {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

impl std::ops::Deref for Folder {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Scratch;

    #[test]
    fn no_two_are_the_same_and_each_goes_with_its_owner() {
        let root = Scratch::new();
        let folders: Vec<_> = (0..3).map(|_| Folder::new(&root, "x").unwrap()).collect();
        assert_eq!(fs::read_dir(&*root).unwrap().count(), 3);
        drop(folders);
        assert_eq!(fs::read_dir(&*root).unwrap().count(), 0);
    }

    #[test]
    fn only_a_folder_that_says_so_is_deleted() {
        let root = Scratch::new();
        let make = |name: &str, file: &str, text: &str| {
            fs::create_dir_all(root.join(name)).unwrap();
            fs::write(root.join(name).join(file), text).unwrap();
        };
        make(".winui-1-0", "notes", "the app's");
        make(".winui-1-1", MARKER, "the app's");
        make(".winui-1-2", MARKER, &marker("other"));
        make(".winui-1-3", MARKER, &marker("x"));
        make("mine", MARKER, &marker("x"));
        Folder::clear(&root, "x");
        let there = |name: &str| root.join(name).exists();
        assert!(there(".winui-1-0") && there(".winui-1-1") && there(".winui-1-2"));
        assert!(!there(".winui-1-3") && there("mine"));
    }
}
