//! The packages of the pin, from nuget.org into a folder of the user's,
//! checked by their SHA-512.
//!
//! `curl` and `tar` do the work: Windows 10 and later have both, and a build
//! script that needs no HTTP library builds faster.

use std::fmt::Write as _;
use std::fs;
use std::io::{ErrorKind, Read as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use sha2::{Digest, Sha256, Sha512};

use crate::pin::Package;
use crate::work::Folder;
use crate::{Error, Result};

const NUGET: &str = "https://api.nuget.org/v3-flatcontainer";

pub(crate) struct Source {
    base: String,
    cache: PathBuf,
}

impl Source {
    pub fn nuget(cache: Option<PathBuf>) -> Result<Self> {
        let cache = match cache {
            Some(folder) => folder,
            None => default_cache().ok_or(Error::NoCache)?,
        };
        Ok(Self {
            base: NUGET.into(),
            cache,
        })
    }

    /// For a test: a cache, and no network.
    #[cfg(test)]
    pub fn nowhere(cache: PathBuf) -> Self {
        Self {
            base: "file:///nowhere".into(),
            cache,
        }
    }

    /// What `take` makes of the folder with the unpacked package.
    ///
    /// The first time it is downloaded, or taken from the cache's folder if
    /// someone put the package file there, and checked by its SHA-512. Later
    /// anything may have happened to the folder: when `take` finds a file
    /// that is not the pin's ([`Error::Changed`]), the package is brought
    /// once more, and only then is that an error.
    pub fn package<T>(&self, package: &Package, take: impl Fn(&Path) -> Result<T>) -> Result<T> {
        let name = format!("{}.{}", package.name, package.version);
        let folder = self.cache.join(&name);
        let there = fs::symlink_metadata(&folder).is_ok();
        if there {
            match take(&folder) {
                Err(Error::Changed(_)) => {}
                done => return done,
            }
        }
        let by_hand = self.cache.join(format!("{name}.nupkg"));
        let work = Folder::new(&self.cache, &name)?;
        let done = self.bring(package, &by_hand, &work).and_then(|()| {
            if there {
                // Another build may have done the same already.
                let _ = fs::rename(&folder, work.join("old"));
            }
            match fs::rename(work.join("package"), &folder) {
                Err(_) if folder.is_dir() => Ok(()),
                Err(error) => Err(Error::File(folder.clone(), error)),
                Ok(()) => Ok(()),
            }
        });
        drop(work);
        done?;
        take(&folder)
    }

    /// The package, fetched and checked now, unpacked into `folder`.
    pub fn unpack(&self, package: &Package, folder: &Path) -> Result<()> {
        make_folder(folder)?;
        let by_hand = folder.join("package.nupkg");
        let done = self.bring(package, &by_hand, folder);
        let _ = fs::remove_file(folder.join("package.zip"));
        done
    }

    fn bring(&self, package: &Package, by_hand: &Path, work: &Path) -> Result<()> {
        let id = package.name.to_ascii_lowercase();
        let version = package.version;
        let url = format!("{}/{id}/{version}/{id}.{version}.nupkg", self.base);
        let (file, from) = if by_hand.is_file() {
            (by_hand.to_path_buf(), by_hand.display().to_string())
        } else {
            let file = work.join("package.zip");
            download(&url, &file, by_hand)?;
            (file, url)
        };
        let found = sha512(&file)?;
        if found != package.sha512 {
            return Err(Error::Hash {
                from,
                found,
                expected: package.sha512.into(),
            });
        }
        unpack(&file, &work.join("package"))
    }
}

fn default_cache() -> Option<PathBuf> {
    let folder = |name| {
        let value = std::env::var_os(name).filter(|v| !v.is_empty());
        value.map(PathBuf::from)
    };
    let caches = if cfg!(windows) {
        folder("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        folder("HOME").map(|home| home.join("Library/Caches"))
    } else {
        folder("XDG_CACHE_HOME").or_else(|| folder("HOME").map(|home| home.join(".cache")))
    };
    caches.map(|c| c.join("aluminium").join("winui"))
}

/// A tool of the system. On Windows by its path: another of the same name,
/// Git's `tar` for one, may come first in `PATH`.
fn tool(name: &'static str) -> Command {
    match std::env::var_os("SystemRoot").filter(|_| cfg!(windows)) {
        Some(root) => Command::new(
            Path::new(&root)
                .join("System32")
                .join(format!("{name}.exe")),
        ),
        None => Command::new(name),
    }
}

fn run(name: &'static str, command: &mut Command) -> Result<std::process::Output> {
    command.output().map_err(|error| match error.kind() {
        ErrorKind::NotFound => Error::NoTool(name),
        _ => Error::File(name.into(), error),
    })
}

fn download(url: &str, file: &Path, by_hand: &Path) -> Result<()> {
    let mut why = String::new();
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(1));
        }
        // Not with `--retry`: curl 8.14.1 then ends with 0 when it cannot
        // connect.
        let mut curl = tool("curl");
        curl.args(["--fail", "--silent", "--show-error", "--location"])
            .args(["--connect-timeout", "20", "--output"])
            .arg(file)
            .arg(url);
        let output = run("curl", &mut curl)?;
        if output.status.success() {
            return Ok(());
        }
        why = said(&output.stderr);
    }
    Err(Error::Download {
        url: url.into(),
        why,
        by_hand: by_hand.to_path_buf(),
    })
}

fn unpack(file: &Path, folder: &Path) -> Result<()> {
    make_folder(folder)?;
    // GNU's tar, on Linux, does not read zip files.
    let (name, mut command) = if cfg!(target_os = "linux") {
        let mut unzip = tool("unzip");
        unzip.arg("-qo").arg(file).arg("-d").arg(folder);
        ("unzip", unzip)
    } else {
        let mut tar = tool("tar");
        tar.arg("-xf").arg(file).arg("-C").arg(folder);
        ("tar", tar)
    };
    let output = run(name, &mut command)?;
    if output.status.success() {
        return Ok(());
    }
    Err(Error::Unpack(file.to_path_buf(), said(&output.stderr)))
}

/// What a tool wrote, on one line: cargo shows an error's first line only.
pub(crate) fn said(output: &[u8]) -> String {
    let text = String::from_utf8_lossy(output);
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    lines.join("; ")
}

fn make_folder(folder: &Path) -> Result<()> {
    fs::create_dir_all(folder).map_err(|error| Error::File(folder.to_path_buf(), error))
}

/// The file's bytes, if they are the pin's.
pub(crate) fn checked(path: &Path, size: Option<u64>, sha256: &str) -> Result<Vec<u8>> {
    match fs::read(path) {
        Ok(bytes)
            if size.is_none_or(|size| bytes.len() as u64 == size)
                && sha256_of(&bytes) == sha256 =>
        {
            Ok(bytes)
        }
        // Windows says "access denied" for it.
        Err(_) if path.is_dir() => Err(Error::Changed(path.to_path_buf())),
        Ok(_) => Err(Error::Changed(path.to_path_buf())),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Err(Error::Changed(path.to_path_buf()))
        }
        Err(error) => Err(Error::File(path.to_path_buf(), error)),
    }
}

pub(crate) fn sha256_of(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(hash: &[u8]) -> String {
    let mut hex = String::new();
    for byte in hash {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn sha512(path: &Path) -> Result<String> {
    let failed = |error| Error::File(path.to_path_buf(), error);
    let mut file = fs::File::open(path).map_err(failed)?;
    let mut hash = Sha512::new();
    let mut part = vec![0; 1 << 16];
    loop {
        match file.read(&mut part).map_err(failed)? {
            0 => break,
            n => hash.update(&part[..n]),
        }
    }
    Ok(hex(&hash.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Scratch;

    /// `a.txt` with "hello" in it, as a zip file without compression.
    const ZIP: &[u8] = b"PK\x03\x04\x0a\0\0\0\0\0\0\0\x21\0\x86\xa6\x10\x36\x05\0\0\0\x05\0\0\0\
        \x05\0\0\0a.txthelloPK\x01\x02\x0a\0\x0a\0\0\0\0\0\0\0\x21\0\x86\xa6\x10\x36\x05\0\0\0\
        \x05\0\0\0\x05\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0a.txtPK\x05\x06\0\0\0\0\x01\0\x01\0\
        \x33\0\0\0\x28\0\0\0\0\0";

    fn package(sha512: &str) -> Package {
        Package {
            name: "Some.Package",
            version: "1.0",
            sha512: String::from(sha512).leak(),
            classes: None,
        }
    }

    fn hash_of(bytes: &[u8]) -> String {
        let folder = Scratch::new();
        fs::write(folder.join("x"), bytes).unwrap();
        sha512(&folder.join("x")).unwrap()
    }

    /// A server that is a folder.
    fn source(root: &Path) -> Source {
        let served = root.join("served/some.package/1.0");
        fs::create_dir_all(&served).unwrap();
        fs::write(served.join("some.package.1.0.nupkg"), ZIP).unwrap();
        let path = root.join("served").display().to_string().replace('\\', "/");
        Source {
            base: format!("file:///{}", path.trim_start_matches('/')),
            cache: root.join("cache"),
        }
    }

    /// The one file of the package, unpacked: "hello".
    fn hello(folder: &Path) -> Result<Vec<u8>> {
        checked(&folder.join("a.txt"), Some(5), &sha256_of(b"hello"))
    }

    fn left(cache: &Path) -> Vec<String> {
        let entries = fs::read_dir(cache).unwrap();
        entries
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    #[test]
    fn a_package_is_fetched_once() {
        let root = Scratch::new();
        let source = source(&root);
        let package = package(&hash_of(ZIP));
        assert_eq!(source.package(&package, hello).unwrap(), b"hello");
        assert_eq!(left(&source.cache), ["Some.Package.1.0"]);
        // The second time nothing is asked for.
        fs::remove_dir_all(root.join("served")).unwrap();
        assert_eq!(source.package(&package, hello).unwrap(), b"hello");
    }

    #[test]
    fn a_cache_that_was_changed_is_fetched_again_once() {
        let root = Scratch::new();
        let source = source(&root);
        let package = package(&hash_of(ZIP));
        let folder = source.cache.join("Some.Package.1.0");
        // Empty, with another file's bytes, and cut short.
        for content in [None, Some("jello"), Some("")] {
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            if let Some(content) = content {
                fs::write(folder.join("a.txt"), content).unwrap();
            }
            assert_eq!(source.package(&package, hello).unwrap(), b"hello");
            assert_eq!(left(&source.cache), ["Some.Package.1.0"]);
        }
        // A folder instead of the file.
        fs::remove_file(folder.join("a.txt")).unwrap();
        fs::create_dir(folder.join("a.txt")).unwrap();
        assert_eq!(source.package(&package, hello).unwrap(), b"hello");
        // A size in the pin that is not the file's, with its hash.
        let size = source.package(&package, |folder| {
            checked(&folder.join("a.txt"), Some(99), &sha256_of(b"hello"))
        });
        assert!(matches!(size, Err(Error::Changed(_))));
        // A file instead of the folder.
        fs::remove_dir_all(&folder).unwrap();
        fs::write(&folder, "").unwrap();
        assert_eq!(source.package(&package, hello).unwrap(), b"hello");
        // The right package without the file: an error, not a third time.
        let error = source.package(&package, |folder| {
            checked(&folder.join("b.txt"), Some(5), &sha256_of(b"hello"))
        });
        assert!(matches!(error, Err(Error::Changed(_))));
        // Offline the error is the network's, and the folder stays.
        fs::write(folder.join("a.txt"), "jello").unwrap();
        fs::remove_dir_all(root.join("served")).unwrap();
        let error = source.package(&package, hello).unwrap_err();
        assert!(matches!(error, Error::Download { .. }), "{error}");
        assert_eq!(left(&source.cache), ["Some.Package.1.0"]);
    }

    #[test]
    fn a_package_with_another_hash_is_refused_and_not_kept() {
        let root = Scratch::new();
        let source = source(&root);
        let error = source.package(&package("00"), hello).unwrap_err();
        let Error::Hash { found, .. } = &error else {
            panic!("{error}");
        };
        assert_eq!(*found, hash_of(ZIP));
        assert!(error.to_string().contains("SHA-512"), "{error}");
        assert!(left(&source.cache).is_empty());
    }

    #[test]
    fn without_a_network_the_error_says_what_to_do() {
        let root = Scratch::new();
        let mut source = source(&root);
        // A port nobody listens on.
        source.base = "http://127.0.0.1:9".into();
        let error = source.package(&package("00"), hello).unwrap_err();
        let Error::Download { url, by_hand, .. } = &error else {
            panic!("{error}");
        };
        assert_eq!(
            url,
            "http://127.0.0.1:9/some.package/1.0/some.package.1.0.nupkg"
        );
        assert_eq!(*by_hand, source.cache.join("Some.Package.1.0.nupkg"));
        assert!(error.to_string().contains(&by_hand.display().to_string()));
        assert!(left(&source.cache).is_empty());

        // And doing it helps; a wrong file stays the user's.
        fs::write(by_hand, "other").unwrap();
        let error = source.package(&package(&hash_of(ZIP)), hello).unwrap_err();
        assert!(matches!(error, Error::Hash { .. }), "{error}");
        assert!(by_hand.is_file());
        fs::write(by_hand, ZIP).unwrap();
        source.package(&package(&hash_of(ZIP)), hello).unwrap();
    }

    #[test]
    fn a_file_that_does_not_unpack_is_named() {
        let root = Scratch::new();
        let source = source(&root);
        fs::create_dir_all(&source.cache).unwrap();
        fs::write(source.cache.join("Some.Package.1.0.nupkg"), "no zip").unwrap();
        let error = source
            .package(&package(&hash_of(b"no zip")), hello)
            .unwrap_err();
        assert!(matches!(error, Error::Unpack(..)), "{error}");
        assert!(!source.cache.join("Some.Package.1.0").exists());
    }
}
