//! Stage on the destination volume. The only operation that publishes
//! downloaded bytes is a rename after WebKit finishes and quarantine is set.
use aluminium_apple_web::{file_error, DownloadTarget, FileError};
use aluminium_core::WebDownloadFailure as Failure;
use objc2::rc::Retained;
use objc2_foundation::{
    NSDictionary, NSFileManager, NSNumber, NSProcessInfo, NSSearchPathDirectory,
    NSSearchPathDomainMask, NSString, NSURLQuarantinePropertiesKey,
    NSURLVolumeAvailableCapacityForImportantUsageKey, NSURL,
};
use std::{
    ffi::CString,
    fs, io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

struct Staged {
    dir: PathBuf,
    file: PathBuf,
    url: Retained<NSURL>,
    target: PathBuf,
    overwrite: bool,
    local: bool,
}

fn io_error(e: io::Error) -> FileError {
    let reason = match e.raw_os_error() {
        Some(libc::EEXIST) => Failure::Exists,
        Some(libc::ENOSPC | libc::EDQUOT) => Failure::NoSpace,
        _ => Failure::NotWritable,
    };
    (reason, e.to_string())
}
fn invalid() -> FileError {
    (Failure::NotWritable, "Invalid download path".into())
}
pub(super) fn prepare(
    path: &Path,
    overwrite: bool,
    size: Option<u64>,
) -> Result<Box<dyn DownloadTarget>, FileError> {
    let target = std::path::absolute(path).map_err(io_error)?;
    // A sandbox grant covers the selected name. Probing the parent for
    // write access can fail even when the final move will succeed.
    let parent = target.parent().ok_or_else(invalid)?;
    let path = CString::new(parent.as_os_str().as_bytes()).map_err(|_| invalid())?;
    // SAFETY: a live NUL-terminated path. Only fail early for ordinary
    // permission denial or a missing directory. A sandbox can return
    // EPERM even when the grant covers the selected file.
    if unsafe { libc::access(path.as_ptr(), libc::W_OK | libc::X_OK) } != 0 {
        let error = io::Error::last_os_error();
        if matches!(error.raw_os_error(), Some(libc::EACCES | libc::ENOENT)) {
            return Err(io_error(error));
        }
    }
    match fs::symlink_metadata(&target) {
        Ok(_) if !overwrite => return Err(io_error(io::Error::from_raw_os_error(libc::EEXIST))),
        Ok(m) if m.is_dir() => return Err(invalid()),
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(io_error(e)),
        _ => {}
    }
    let destination = NSURL::from_file_path(&target).ok_or_else(invalid)?;
    let dir = NSFileManager::defaultManager()
        .URLForDirectory_inDomain_appropriateForURL_create_error(
            NSSearchPathDirectory::ItemReplacementDirectory,
            NSSearchPathDomainMask::UserDomainMask,
            Some(&destination),
            true,
        )
        .map_err(|e| file_error(&e))?
        .to_file_path()
        .ok_or_else(invalid)?;
    let file = dir.join("payload");
    let Some(url) = NSURL::from_file_path(&file) else {
        let _ = fs::remove_dir(&dir);
        return Err(invalid());
    };
    let space = volume_space(&dir);
    let staged = Staged {
        dir,
        file,
        url,
        target,
        overwrite,
        local: space.is_some_and(|(_, local)| local),
    };
    // WebKit can report only NSURLErrorCancelled when a blob exhausts
    // the volume. We cannot reclaim an existing destination first.
    if capacity(&staged.dir)
        .or_else(|| space.map(|(free, _)| free))
        .is_some_and(|free| free.saturating_sub(size.unwrap_or(0)) < FLOOR)
    {
        return Err(io_error(io::Error::from_raw_os_error(libc::ENOSPC)));
    }
    Ok(Box::new(staged))
}

const FLOOR: u64 = 4 * 1024 * 1024;

// Include space macOS can reclaim on demand. A sandbox can return
// zero here even on a volume with plenty of free space.
fn capacity(dir: &Path) -> Option<u64> {
    let url = NSURL::from_file_path(dir)?;
    let mut value = None;
    // SAFETY: Foundation returns an NSNumber for this key. Use a fresh
    // URL for each check so it cannot return a cached resource value.
    unsafe {
        url.getResourceValue_forKey_error(
            &mut value,
            NSURLVolumeAvailableCapacityForImportantUsageKey,
        )
        .ok()?
    };
    let bytes = value?.downcast::<NSNumber>().ok()?.as_i64();
    (bytes > 0).then_some(bytes as u64)
}

// Darwin's statfs block counters are 64-bit even on very large volumes.
// Check the private directory on the destination volume, where the app
// can obtain metadata even with a file-only grant.
fn volume_space(dir: &Path) -> Option<(u64, bool)> {
    let path = CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: the live directory path is NUL-terminated.
    if unsafe { libc::statfs(path.as_ptr(), info.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: statfs initialized the buffer on success.
    let info = unsafe { info.assume_init() };
    Some((
        info.f_bfree.saturating_mul(u64::from(info.f_bsize)),
        info.f_flags & libc::MNT_LOCAL as u32 != 0,
    ))
}

/// Remove the staging folder `dir`. WebKit writes in it from another process,
/// and may still be making the file of a transfer that is cancelled: one that
/// comes while the folder is being emptied keeps it. It is made once, so the
/// next try has it. What still does not go, as on a network volume that keeps
/// a file while it is open, is tried again for a minute, without the app
/// waiting.
fn clear(dir: PathBuf) {
    for _ in 0..8 {
        match fs::remove_dir_all(&dir) {
            Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => {}
            Err(e) if e.kind() != io::ErrorKind::NotFound => break,
            _ => return,
        }
    }
    let later = move || {
        let mut wait = Duration::from_millis(50);
        for _ in 0..10 {
            thread::sleep(wait);
            match fs::remove_dir_all(&dir) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => wait *= 2,
                _ => return,
            }
        }
        eprintln!(
            "aluminium: a download's temporary folder stays: {}",
            dir.display()
        );
    };
    let _ = thread::Builder::new()
        .name("aluminium-download-folder".into())
        .spawn(later);
}

impl Drop for Staged {
    fn drop(&mut self) {
        clear(std::mem::take(&mut self.dir));
    }
}
impl DownloadTarget for Staged {
    fn url(&self) -> &NSURL {
        &self.url
    }
    fn low_space(&self) -> bool {
        // Avoid repeated network filesystem calls on the main thread.
        self.local
            && volume_space(&self.dir).is_some_and(|(free, _)| free < FLOOR)
            && capacity(&self.dir).is_none_or(|available| available < FLOOR)
    }
    fn insufficient_space(&self, size: Option<u64>) -> bool {
        // A failed download may already have given back its staging
        // space. Only count the bytes still missing from the file.
        let written = fs::metadata(&self.file).map_or(0, |m| m.len());
        let needed = size.unwrap_or(0).saturating_sub(written);
        capacity(&self.dir)
            .or_else(|| volume_space(&self.dir).map(|(free, _)| free))
            .is_some_and(|free| free.saturating_sub(needed) < FLOOR)
    }
    fn finish(&self) -> Result<(), FileError> {
        quarantine(&self.url)?;
        if self.overwrite {
            fs::rename(&self.file, &self.target).map_err(io_error)
        } else {
            move_exclusive(&self.file, &self.target).map_err(io_error)
        }
    }
}

fn move_exclusive(file: &Path, target: &Path) -> io::Result<()> {
    let from = CString::new(file.as_os_str().as_bytes())?;
    let to = CString::new(target.as_os_str().as_bytes())?;
    // SAFETY: both paths are NUL terminated and alive for the call.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) } == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if !matches!(
        error.raw_os_error(),
        Some(libc::ENOTSUP | libc::EINVAL | libc::ENOSYS)
    ) {
        return Err(error);
    }
    // A filesystem without exclusive rename: reserve the name with O_EXCL.
    let _reserved = fs::File::create_new(target)?;
    if let Err(e) = fs::rename(file, target) {
        let _ = fs::remove_file(target);
        return Err(e);
    }
    Ok(())
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    static kLSQuarantineTypeKey: &'static NSString;
    static kLSQuarantineTypeWebDownload: &'static NSString;
    static kLSQuarantineAgentNameKey: &'static NSString;
}

fn marked(url: &NSURL) -> bool {
    // SAFETY: file URL lives through getxattr, null with zero size queries
    // the length only. Do not follow a link in place of the staged file.
    unsafe {
        libc::getxattr(
            url.fileSystemRepresentation().as_ptr(),
            c"com.apple.quarantine".as_ptr(),
            std::ptr::null_mut(),
            0,
            0,
            libc::XATTR_NOFOLLOW,
        ) > 0
    }
}
fn quarantine(url: &NSURL) -> Result<(), FileError> {
    if marked(url) {
        return Ok(());
    }
    let app = NSProcessInfo::processInfo().processName();
    // SAFETY: LaunchServices exports immutable CFStrings, toll-free
    // bridged to NSString. The quarantine resource takes this dictionary.
    unsafe {
        let fields = NSDictionary::from_slices(
            &[kLSQuarantineTypeKey, kLSQuarantineAgentNameKey],
            &[kLSQuarantineTypeWebDownload, &*app],
        );
        url.setResourceValue_forKey_error(Some(&fields), NSURLQuarantinePropertiesKey)
            .map_err(|e| file_error(&e))?;
    }
    if marked(url) {
        Ok(())
    } else {
        Err((
            Failure::NotWritable,
            "The file could not be marked as downloaded".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Instant;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aluminium-{}-{name}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    /// The file is made by another process at any moment of the removal, once.
    #[test]
    fn a_file_made_while_its_folder_goes_does_not_keep_it() {
        let base = folder("race");
        for i in 0..2_000u64 {
            let dir = base.join(i.to_string());
            fs::create_dir(&dir).unwrap();
            let (file, start) = (dir.join("payload"), Instant::now());
            let begin = start + Duration::from_micros(200);
            let engine = thread::spawn(move || {
                while Instant::now() < begin + Duration::from_nanos(i % 200 * 500) {}
                let _ = fs::write(file, b"abc");
            });
            while Instant::now() < begin {}
            clear(dir.clone());
            engine.join().unwrap();
            assert!(!dir.exists(), "folder {i} stays");
        }
        fs::remove_dir_all(base).unwrap();
    }

    /// What cannot be removed at once is when it can be.
    #[test]
    fn a_folder_that_cannot_go_yet_goes_later() {
        let dir = folder("later");
        fs::write(dir.join("payload"), b"abc").unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
        clear(dir.clone());
        assert!(dir.exists(), "the test's folder can be removed");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        while dir.exists() {
            assert!(Instant::now() < end, "it stays");
            thread::sleep(Duration::from_millis(10));
        }
    }
}
