//! A suggested file name is page input, even on platforms with their own filtering.

const RUNS: &str = "app jnlp saver msix command tool sh pkg dmg exe com scr bat cmd msi ps1 vbs js jar lnk url webloc desktop appimage msp mst pif reg cpl hta inf scf wsf wsh vbe jse ps1xml ps2 psd1 psm1 msh sct vb gadget application action workflow applescript scpt scptd osascript terminal inetloc fileloc plugin bundle mpkg prefPane kext xip run bash zsh fish csh ksh pl py rb php mjs cjs deb rpm bin dll dylib so iso";

fn extension(mime: &str) -> &'static str {
    match mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "application/pdf" => "pdf",
        "text/plain" => "txt",
        "text/markdown" | "text/x-markdown" => "md",
        "application/json" | "text/json" => "json",
        "application/zip" | "application/x-zip-compressed" => "zip",
        "application/java-archive" => "jar",
        "application/xml" | "text/xml" => "xml",
        "application/javascript" | "text/javascript" => "js",
        "application/x-sh" | "text/x-shellscript" => "sh",
        "text/html" => "html",
        "text/css" => "css",
        "text/csv" => "csv",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/svg+xml" => "svg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "audio/mpeg" => "mp3",
        "video/mp4" => "mp4",
        "application/gzip" => "gz",
        "application/epub+zip" => "epub",
        _ => "",
    }
}

fn reserved(name: &str) -> bool {
    let base = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        base.as_str(),
        "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || base
        .strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"))
        .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
}

/// A single visible, portable component of at most 200 UTF-8 bytes.
pub fn clean_file_name(raw: &str, mime: &str) -> String {
    let mut name = String::new();
    let mut space = false;
    for c in raw.chars() {
        if c.is_control()
            || matches!(c,
                '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}' |
                '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' |
                '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{feff}' |
                '\u{ffa0}' | '\u{e0000}'..='\u{e007f}'
            )
        {
            continue;
        }
        if c.is_whitespace() {
            space = true;
            continue;
        }
        if space {
            name.push(' ');
            space = false;
        }
        name.push(if "/\\:*?\"<>|".contains(c) { '-' } else { c });
    }
    let ext = extension(mime);
    // Recheck after shortening: discarding a very long suffix can expose
    // an executable extension, a device name or an empty stem.
    loop {
        name = name.trim_matches(['.', ' ']).to_owned();
        if name.is_empty() {
            name.push_str("download");
        }
        if reserved(&name) {
            name.insert(0, '_');
        }
        let suffix = name.rsplit_once('.').map(|(_, s)| s).filter(|s| {
            s.chars().count() <= 16 && !s.contains(' ') && !s.bytes().all(|c| c.is_ascii_digit())
        });
        if !ext.is_empty()
            && suffix.is_none_or(|s| {
                !s.eq_ignore_ascii_case(ext)
                    && !matches!(
                        (ext, s.to_ascii_lowercase().as_str()),
                        ("js", "mjs" | "cjs") | ("sh", "bash" | "zsh" | "fish" | "csh" | "ksh")
                    )
                    && RUNS.split_whitespace().any(|r| s.eq_ignore_ascii_case(r))
            })
        {
            name.push('.');
            name.push_str(ext);
        }
        if name.len() <= 200 {
            return name;
        }
        let split = name
            .rfind('.')
            .filter(|&i| name[i + 1..].chars().count() <= 16)
            .unwrap_or(name.len());
        let end = name.floor_char_boundary(199 - (name.len() - split));
        name.replace_range(end..split, "");
    }
}

/// Break a source into lines, preserving the last three labels and IP addresses.
pub fn origin_lines(
    scheme: &str,
    port: &str,
    host: &str,
    most: usize,
    fits: impl Fn(&str) -> bool,
) -> String {
    let on_lines = |cut: &str, host: &str| {
        // From the end, so that the last line, which is the last to go
        // out of sight, has as much of the owner's name as it can.
        let mut lines = vec![port.to_owned()];
        let mut rest = host;
        while !rest.is_empty() {
            // A separator begins its line, which shows that something is
            // before it.
            let start = rest.rfind(['.', ':']).unwrap_or(0);
            prepend(&mut lines, &rest[start..], &fits);
            rest = &rest[..start];
        }
        prepend(&mut lines, &format!("{scheme}{cut}"), &fits);
        lines.reverse();
        lines
    };
    let mut lines = on_lines("", host);
    if !host.contains(':') && host.parse::<std::net::Ipv4Addr>().is_err() {
        // A host can end in a dot, which ends no label of its own.
        let dots: Vec<_> = host.trim_end_matches('.').match_indices('.').collect();
        for (dot, _) in dots.iter().take((dots.len() + 1).saturating_sub(KEPT)) {
            if lines.len() <= most {
                break;
            }
            lines = on_lines("…", &host[*dot..]);
        }
    }
    lines.join("\n")
}

/// How many labels of a host always stay: one more than a public suffix such
/// as `co.uk` has.
const KEPT: usize = 3;

/// Put `part` before the last of `lines`, which go upwards, or on a line of its
/// own, or, if it is longer than one, on as many as it takes.
fn prepend(lines: &mut Vec<String>, part: &str, fits: &impl Fn(&str) -> bool) {
    let line = lines.last_mut().expect("a line");
    let longer = format!("{part}{line}");
    if fits(&longer) {
        *line = longer;
        return;
    }
    if fits(part) {
        lines.push(part.to_owned());
        return;
    }
    for c in part.chars().rev() {
        let line = lines.last_mut().expect("a line");
        let longer = format!("{c}{line}");
        if line.is_empty() || fits(&longer) {
            *line = longer;
        } else {
            lines.push(c.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invisible_fillers_cannot_displace_the_extension() {
        for code in [0xad, 0x115f, 0x1160, 0x180e, 0x2800, 0x3164, 0xffa0]
            .into_iter()
            .chain(0x2060..=0x206f)
            .chain(0xe0000..=0xe007f)
        {
            let filler = char::from_u32(code).unwrap().to_string().repeat(40);
            assert_eq!(
                clean_file_name(
                    &format!("invoice.pdf{filler}.command"),
                    "application/octet-stream"
                ),
                "invoice.pdf.command"
            );
        }
    }
    #[test]
    fn suggestions() {
        for (raw, mime, expected) in [
            (" ... ", "application/pdf", "download.pdf"),
            (
                "Letter to Dr. Smith",
                "application/pdf",
                "Letter to Dr. Smith.pdf",
            ),
            ("Report v1.2", "text/markdown", "Report v1.2.md"),
            (
                "note.abcdefghijklmnopq",
                "application/pdf",
                "note.abcdefghijklmnopq.pdf",
            ),
            ("module.mjs", "text/javascript", "module.mjs"),
            ("module.CJS", "application/javascript", "module.CJS"),
            ("run.bash", "application/x-sh", "run.bash"),
            ("go.jnlp", "text/plain", "go.jnlp.txt"),
            ("go.saver", "text/plain", "go.saver.txt"),
            ("go.msix", "text/plain", "go.msix.txt"),
            (".. a /b\\c:\u{202e}  d. ", "text/plain", "a -b-c- d.txt"),
            ("NUL.txt", "text/plain", "_NUL.txt"),
            ("com²", "text/plain", "_com².txt"),
            ("run.command", "text/plain", "run.command.txt"),
            ("tool.jar", "application/zip", "tool.jar.zip"),
            ("tool.jar", "application/java-archive", "tool.jar"),
            ("setup.exe", "application/octet-stream", "setup.exe"),
            ("doc.svg", "application/xml", "doc.svg"),
            ("a.ipynb", "application/json", "a.ipynb"),
            ("a.geojson", "application/json", "a.geojson"),
            ("a.docx", "application/zip", "a.docx"),
            ("a.xlsx", "application/zip", "a.xlsx"),
            ("a.epub", "application/zip", "a.epub"),
            ("a\u{200d}\u{200c}b", "unknown", "a\u{200d}\u{200c}b"),
        ] {
            assert_eq!(clean_file_name(raw, mime), expected);
        }
        for ext in RUNS.split_whitespace() {
            let name = format!("report.{ext}");
            assert_eq!(
                clean_file_name(&name, "application/pdf"),
                format!("{name}.pdf")
            );
        }
    }
    #[test]
    fn shortening_rechecks_the_stem() {
        for length in 199..=205 {
            for cut in [".", " ", "🎈"] {
                let raw = format!("{}{}{}", "x".repeat(198), cut, "x".repeat(length - 199));
                let name = clean_file_name(&raw, "unknown");
                assert!(name.len() <= 200 && !name.ends_with([' ', '.']));
                assert_eq!(name, clean_file_name(&name, "unknown"));
            }
            let raw = format!("NUL.{}.txt", "💜".repeat(length));
            let name = clean_file_name(&raw, "text/plain");
            assert!(name.starts_with("_NUL.") && name.ends_with(".txt") && name.len() <= 200);
        }
    }

    #[test]
    fn portable_and_stable() {
        for n in 0..=205 {
            for tail in [
                " . .",
                "☃💜.PDF",
                "x.exe",
                ".txt",
                " .",
                " .💜",
                "\u{061c}\u{feff}<>|/\u{0000}",
            ] {
                for mime in ["application/pdf", "unknown", "text/plain"] {
                    let raw = format!("CON{}{tail}", "x".repeat(n));
                    let name = clean_file_name(&raw, mime);
                    assert!(!name.is_empty() && name.len() <= 200 && !reserved(&name));
                    assert!(
                        !name.contains(['/', '\\', '<', '>', '|', '\u{061c}', '\u{feff}'])
                            && !name.chars().any(char::is_control)
                    );
                    assert_eq!(clean_file_name(&name, mime), name);
                }
            }
        }
    }
}
