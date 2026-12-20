//! A file-system path as it crosses the wire, without loss.
//!
//! A path from the platform need not be text: a Unix file name is any bytes
//! but `/` and NUL (GTK hands over `sample-\xff.txt` as it is), and a
//! Windows one is any 16-bit units, unpaired surrogates included. JSON and
//! postcard only encode a path that is valid UTF-8, so [`NativePath`] tags
//! it instead: [`Utf8`](NativePath::Utf8) whenever it is valid Unicode, on
//! every platform, and otherwise the host's own units.

use std::path::{Path, PathBuf};

/// A path, losslessly: text when it is valid Unicode, else the host's raw
/// units. A binding gets a string for `Utf8`, and a byte buffer (`Unix`) or
/// a buffer of UTF-16 units (`Windows`) otherwise.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum NativePath {
    /// Valid Unicode, on any platform.
    Utf8(String),
    /// A Unix path that is not valid UTF-8: its bytes.
    Unix(Vec<u8>),
    /// A Windows path that is not valid UTF-16: its 16-bit units.
    Windows(Vec<u16>),
}

impl NativePath {
    /// The path, tagged by what it holds. Never fails, never loses data.
    pub fn from_path(path: &Path) -> Self {
        if let Some(text) = path.to_str() {
            return NativePath::Utf8(text.to_owned());
        }
        Self::raw(path)
    }

    #[cfg(unix)]
    fn raw(path: &Path) -> Self {
        use std::os::unix::ffi::OsStrExt;
        NativePath::Unix(path.as_os_str().as_bytes().to_vec())
    }

    #[cfg(windows)]
    fn raw(path: &Path) -> Self {
        use std::os::windows::ffi::OsStrExt;
        NativePath::Windows(path.as_os_str().encode_wide().collect())
    }

    #[cfg(not(any(unix, windows)))]
    fn raw(path: &Path) -> Self {
        NativePath::Utf8(path.to_string_lossy().into_owned())
    }

    /// The path on this host. Exact for `Utf8` and for the host's own
    /// units; another platform's raw units (bytes on Windows, UTF-16 on
    /// Unix) are decoded lossily, with U+FFFD for what does not decode.
    pub fn to_path_buf(&self) -> PathBuf {
        match self {
            NativePath::Utf8(text) => PathBuf::from(text),
            NativePath::Unix(bytes) => {
                #[cfg(unix)]
                {
                    use std::os::unix::ffi::OsStrExt;
                    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
                }
                #[cfg(not(unix))]
                {
                    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
                }
            }
            NativePath::Windows(units) => {
                #[cfg(windows)]
                {
                    use std::os::windows::ffi::OsStringExt;
                    PathBuf::from(std::ffi::OsString::from_wide(units))
                }
                #[cfg(not(windows))]
                {
                    PathBuf::from(String::from_utf16_lossy(units))
                }
            }
        }
    }
}

impl From<&Path> for NativePath {
    fn from(path: &Path) -> Self {
        NativePath::from_path(path)
    }
}

impl From<&NativePath> for PathBuf {
    fn from(path: &NativePath) -> Self {
        path.to_path_buf()
    }
}

/// `serde(with)` for a `Vec<PathBuf>` field that crosses the wire as
/// `Vec<NativePath>`, so the Rust type stays a `PathBuf`.
#[cfg(feature = "wire")]
pub(crate) mod paths {
    use super::NativePath;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::path::PathBuf;

    pub fn serialize<S: Serializer>(paths: &[PathBuf], s: S) -> Result<S::Ok, S::Error> {
        paths
            .iter()
            .map(|p| NativePath::from_path(p))
            .collect::<Vec<_>>()
            .serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<PathBuf>, D::Error> {
        Ok(Vec::<NativePath>::deserialize(d)?
            .iter()
            .map(NativePath::to_path_buf)
            .collect())
    }
}

/// `serde(with)` for an `Option<PathBuf>` field that crosses the wire as
/// `Option<NativePath>`.
#[cfg(feature = "wire")]
pub(crate) mod optional_path {
    use super::NativePath;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::path::PathBuf;

    pub fn serialize<S: Serializer>(path: &Option<PathBuf>, s: S) -> Result<S::Ok, S::Error> {
        path.as_deref().map(NativePath::from_path).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<PathBuf>, D::Error> {
        Ok(Option::<NativePath>::deserialize(d)?.map(|p| p.to_path_buf()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_paths_are_text_on_every_platform() {
        let path = Path::new("/tmp/résumé 界.txt");
        assert_eq!(
            NativePath::from_path(path),
            NativePath::Utf8("/tmp/résumé 界.txt".into())
        );
        assert_eq!(NativePath::from_path(path).to_path_buf(), path);
    }

    #[cfg(unix)]
    #[test]
    fn a_unix_path_that_is_not_utf8_keeps_its_bytes() {
        use std::os::unix::ffi::OsStrExt;
        let path = Path::new(std::ffi::OsStr::from_bytes(b"/tmp/sample-\xff.txt"));
        let native = NativePath::from_path(path);
        assert_eq!(native, NativePath::Unix(b"/tmp/sample-\xff.txt".to_vec()));
        assert_eq!(native.to_path_buf(), path);
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_path_that_is_not_utf16_keeps_its_units() {
        use std::os::windows::ffi::OsStringExt;
        // An unpaired high surrogate.
        let units = [0x43, 0x3a, 0x5c, 0xd800, 0x2e, 0x74];
        let path = PathBuf::from(std::ffi::OsString::from_wide(&units));
        let native = NativePath::from_path(&path);
        assert_eq!(native, NativePath::Windows(units.to_vec()));
        assert_eq!(native.to_path_buf(), path);
    }

    #[test]
    fn another_platforms_units_decode_lossily() {
        #[cfg(not(unix))]
        assert_eq!(
            NativePath::Unix(b"a\xffb".to_vec()).to_path_buf(),
            PathBuf::from("a\u{fffd}b")
        );
        #[cfg(not(windows))]
        assert_eq!(
            NativePath::Windows(vec![0x61, 0xd800, 0x62]).to_path_buf(),
            PathBuf::from("a\u{fffd}b")
        );
    }
}
