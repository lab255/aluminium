//! What a Windows program file says of itself: its processor, the DLLs it
//! asks for, its manifest. Read here and not by Windows, so that it works
//! for another processor's file and on every host. A file that is cut short
//! or no program gives `None` or nothing.

use crate::pin::Arch;

pub(crate) struct Pe<'a> {
    bytes: &'a [u8],
    /// Address, size in the file and place in the file of each section.
    sections: Vec<(u32, u32, u32)>,
    /// Where the table of directories starts.
    directories: usize,
    pub arch: Option<Arch>,
}

/// The manifest in a program: the language it is stored under, its text.
#[derive(Debug, PartialEq)]
pub(crate) struct Manifest {
    pub language: u16,
    pub text: String,
}

const IMPORTS: usize = 1;
const RESOURCES: usize = 2;
const LATE_IMPORTS: usize = 13;
const RT_MANIFEST: u32 = 24;

impl<'a> Pe<'a> {
    pub fn read(bytes: &'a [u8]) -> Option<Self> {
        if !bytes.starts_with(b"MZ") {
            return None;
        }
        let start = u32_at(bytes, 60)? as usize;
        if bytes.get(start..start + 4)? != b"PE\0\0" {
            return None;
        }
        let arch = match u16_at(bytes, start + 4)? {
            0x8664 => Some(Arch::X64),
            0xaa64 => Some(Arch::Arm64),
            _ => None,
        };
        let count = u16_at(bytes, start + 6)? as usize;
        let optional = start + 24;
        // The directories of a 64-bit program start later.
        let directories = match u16_at(bytes, optional)? {
            0x20b => optional + 112,
            _ => optional + 96,
        };
        let table = optional + u16_at(bytes, start + 20)? as usize;
        let sections = (0..count)
            .map(|i| {
                let at = table + 40 * i;
                Some((
                    u32_at(bytes, at + 12)?,
                    u32_at(bytes, at + 16)?,
                    u32_at(bytes, at + 20)?,
                ))
            })
            .collect::<Option<_>>()?;
        Some(Self {
            bytes,
            sections,
            directories,
            arch,
        })
    }

    /// Where the address is in the file.
    fn place(&self, address: u32) -> Option<usize> {
        self.sections.iter().find_map(|&(start, size, place)| {
            let into = address.checked_sub(start).filter(|i| *i < size)?;
            Some(place as usize + into as usize)
        })
    }

    fn directory(&self, index: usize) -> Option<usize> {
        let address = u32_at(self.bytes, self.directories + 8 * index)?;
        self.place(address)
    }

    /// The DLLs the program asks for, at its start or later, in small
    /// letters.
    pub fn imports(&self) -> Vec<String> {
        let mut found = Vec::new();
        for (index, size, name) in [(IMPORTS, 20, 12), (LATE_IMPORTS, 32, 4)] {
            let Some(mut at) = self.directory(index) else {
                continue;
            };
            while let Some(address) = u32_at(self.bytes, at + name).filter(|a| *a != 0) {
                let text = self.place(address).and_then(|p| self.bytes.get(p..));
                let text = text.and_then(|t| t.split(|b| *b == 0).next());
                found.extend(text.map(|t| String::from_utf8_lossy(t).to_ascii_lowercase()));
                at += size;
            }
        }
        found.sort();
        found.dedup();
        found
    }

    /// The program's manifest; `None` when it has none.
    ///
    /// # Errors
    ///
    /// When it has one that is not the form Windows' own linker writes
    /// (resource 1, in one language, UTF-8), and why.
    pub fn manifest(&self) -> Result<Option<Manifest>, String> {
        const BROKEN: &str = "its resources cannot be read";
        if u32_at(self.bytes, self.directories + 8 * RESOURCES).ok_or(BROKEN)? == 0 {
            return Ok(None);
        }
        let root = self.directory(RESOURCES).ok_or(BROKEN)?;
        // Three levels: type, name, language.
        let kinds = self.entries(root, 0).ok_or(BROKEN)?;
        let Some((_, names)) = kinds.into_iter().find(|(id, _)| *id == RT_MANIFEST) else {
            return Ok(None);
        };
        let [(1, languages)] = self.entries(root, names).ok_or(BROKEN)?[..] else {
            return Err("it has a manifest that is not resource 1, or more than one".into());
        };
        let [(language, data)] = self.entries(root, languages).ok_or(BROKEN)?[..] else {
            return Err("it has manifests in more than one language".into());
        };
        let bytes = || {
            let data = root.checked_add(data as usize)?;
            let start = self.place(u32_at(self.bytes, data)?)?;
            let size = u32_at(self.bytes, data.checked_add(4)?)? as usize;
            self.bytes.get(start..start.checked_add(size)?)
        };
        let text = crate::manifest::text(bytes().ok_or(BROKEN)?)
            .map_err(|why| format!("its manifest cannot be added to: {why}"))?;
        Ok(Some(Manifest {
            language: language as u16,
            text,
        }))
    }

    /// The entries of the resource folder at `folder`: the number of each and
    /// where it points to. One with a name has the highest bit in its number.
    fn entries(&self, root: usize, folder: u32) -> Option<Vec<(u32, u32)>> {
        let at = root.checked_add((folder & 0x7fff_ffff) as usize)?;
        let named = u16_at(self.bytes, at.checked_add(12)?)? as usize;
        let count = named + u16_at(self.bytes, at + 14)? as usize;
        (0..count)
            .map(|i| {
                let entry = at + 16 + 8 * i;
                Some((u32_at(self.bytes, entry)?, u32_at(self.bytes, entry + 4)?))
            })
            .collect()
    }
}

/// The DLLs of Microsoft's C and C++ libraries that Windows does not have:
/// they come with an installer of their own. The rest of the C library
/// (`ucrtbase.dll`, `api-ms-win-crt-*`) is part of Windows 10 and later.
pub(crate) fn needs_visual_cpp(imports: &[String]) -> Vec<&str> {
    const BEGINNINGS: [&str; 5] = ["vcruntime", "msvcp", "concrt", "vccorlib", "ucrtbased"];
    let names = imports.iter().map(String::as_str);
    names
        .filter(|n| BEGINNINGS.iter().any(|b| n.starts_with(b)))
        .collect()
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let two = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(two.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let four = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(four.try_into().ok()?))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A program with one section that asks for one DLL and has a manifest.
    pub(crate) fn program(dll: &str, manifest: &[u8]) -> Vec<u8> {
        const BASE: u32 = 0x1000;
        const PLACE: usize = 0x200;
        let mut section = Vec::new();
        let put = |section: &mut Vec<u8>, words: &[u32]| {
            for word in words {
                section.extend(word.to_le_bytes());
            }
        };
        // 0: the imports, one and an empty one; 40: its name.
        put(&mut section, &[0, 0, 0, BASE + 40, 0, 0, 0, 0, 0, 0]);
        section.extend(dll.as_bytes());
        section.resize(80, 0);
        // 80: the resources: type 24, name 1, language 1033, data.
        let folder = |id: u32, to: u32| [0, 0, 0, 1 << 16, id, to];
        put(&mut section, &folder(24, 24 | 1 << 31));
        put(&mut section, &folder(1, 48 | 1 << 31));
        put(&mut section, &folder(1033, 72));
        put(&mut section, &[BASE + 168, manifest.len() as u32, 0, 0]);
        assert_eq!(section.len(), 168);
        section.extend(manifest);

        let mut file = vec![0; PLACE];
        let mut write = |at: usize, bytes: &[u8]| file[at..at + bytes.len()].copy_from_slice(bytes);
        write(0, b"MZ");
        write(60, &64u32.to_le_bytes());
        write(64, b"PE\0\0");
        write(68, &0x8664u16.to_le_bytes());
        write(70, &1u16.to_le_bytes());
        write(84, &240u16.to_le_bytes());
        write(88, &0x20bu16.to_le_bytes());
        write(88 + 112 + 8, &BASE.to_le_bytes());
        write(88 + 112 + 16, &(BASE + 80).to_le_bytes());
        let table = 88 + 240;
        write(table + 12, &BASE.to_le_bytes());
        write(table + 16, &(section.len() as u32).to_le_bytes());
        write(table + 20, &(PLACE as u32).to_le_bytes());
        file.extend(section);
        file
    }

    #[test]
    fn a_program_is_read() {
        let bytes = program("VCRUNTIME140.dll", b"<assembly/>");
        let pe = Pe::read(&bytes).unwrap();
        assert_eq!(pe.arch, Some(Arch::X64));
        assert_eq!(pe.imports(), ["vcruntime140.dll"]);
        let manifest = pe.manifest().unwrap().unwrap();
        assert_eq!((manifest.language, &*manifest.text), (1033, "<assembly/>"));
    }

    #[test]
    fn a_file_cut_anywhere_is_no_panic() {
        let bytes = program("a.dll", b"<assembly/>");
        for length in 0..bytes.len() {
            if let Some(pe) = Pe::read(&bytes[..length]) {
                pe.imports();
                assert!(!matches!(pe.manifest(), Ok(Some(_))), "{length}");
            }
        }
    }

    /// None is one thing, one we cannot read another.
    #[test]
    fn a_manifest_of_another_form_is_an_error() {
        let wide: Vec<u8> = "<assembly/>"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let error = Pe::read(&program("a.dll", &wide)).unwrap().manifest();
        assert!(error.unwrap_err().contains("UTF-16"));
        let bytes = program("a.dll", b"<assembly/>");
        let changed = |at: usize, from: u32, to: u32| {
            let mut bytes = bytes.clone();
            let at = 0x200 + 80 + at;
            assert_eq!(u32_at(&bytes, at), Some(from));
            bytes[at..at + 4].copy_from_slice(&to.to_le_bytes());
            bytes
        };
        // Another name than 1; and no manifest among the resources.
        let other = changed(24 + 16, 1, 2);
        assert!(Pe::read(&other).unwrap().manifest().is_err());
        let none = changed(16, 24, 16);
        assert_eq!(Pe::read(&none).unwrap().manifest(), Ok(None));
    }

    #[test]
    fn only_what_windows_lacks_is_named() {
        let imports = [
            "api-ms-win-crt-heap-l1-1-0.dll",
            "msvcp140.dll",
            "kernel32.dll",
        ];
        let imports = imports.map(String::from);
        assert_eq!(needs_visual_cpp(&imports), ["msvcp140.dll"]);
    }
}
