//! A file's path as the URI XAML loads pictures by.

/// `None` for a path that names no file on a drive or a share. `path` is an
/// absolute Windows path.
pub fn from_path(path: &str) -> Option<String> {
    let path = path.replace('/', "\\");
    // The long forms `canonicalize` gives.
    let path = match path.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(&path).to_string(),
    };
    let bytes = path.as_bytes();
    let (start, rest) = if let Some(share) = path.strip_prefix(r"\\") {
        if share.starts_with(['.', '?', '\\']) || !share.contains('\\') {
            return None;
        }
        ("file://", share)
    } else if bytes.len() > 3 && bytes[0].is_ascii_alphabetic() && &bytes[1..3] == b":\\" {
        ("file:///", path.as_str())
    } else {
        return None;
    };
    // Not percent-encoded: XAML opens what stands here as it is, so that
    // `a%20b` is a file of that name and none with a space. `#` and `%` are
    // fine too, measured with files of such names.
    Some(format!("{start}{}", rest.replace('\\', "/")))
}

#[cfg(test)]
mod tests {
    use super::from_path;

    #[test]
    fn a_path_becomes_a_uri() {
        for (path, uri) in [
            (r"C:\a\b.png", Some("file:///C:/a/b.png")),
            ("C:/a/b.png", Some("file:///C:/a/b.png")),
            (r"C:\a b\50% #1 ü.png", Some("file:///C:/a b/50% #1 ü.png")),
            (r"\\?\C:\a.png", Some("file:///C:/a.png")),
            (r"\\server\share\a.png", Some("file://server/share/a.png")),
            (
                r"\\?\UNC\server\share\a.png",
                Some("file://server/share/a.png"),
            ),
            // Not a drive's or a share's file.
            (r"\\.\pipe\a", None),
            (r"\\server", None),
            (r"C:a.png", None),
            (r"a.png", None),
            ("", None),
        ] {
            assert_eq!(from_path(path).as_deref(), uri, "{path}");
        }
    }
}
