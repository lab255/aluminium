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

    /// The program's manifest, resource 1.
    pub fn manifest(&self) -> Option<Manifest> {
        let root = self.directory(RESOURCES)?;
        // Three levels: type, name, language.
        let names = self.entry(root, 0, Some(RT_MANIFEST))?;
        let languages = self.entry(root, names.1 & 0x7fff_ffff, Some(1))?;
        let (language, data) = self.entry(root, languages.1 & 0x7fff_ffff, None)?;
        let data = root + data as usize;
        let start = self.place(u32_at(self.bytes, data)?)?;
        let size = u32_at(self.bytes, data + 4)? as usize;
        let text = self.bytes.get(start..start.checked_add(size)?)?;
        Some(Manifest {
            language: language as u16,
            text: String::from_utf8(text.to_vec()).ok()?,
        })
    }

    /// The entry `id`, or the first, of the resource folder at `folder`: its
    /// number and what it points to.
    fn entry(&self, root: usize, folder: u32, id: Option<u32>) -> Option<(u32, u32)> {
        let at = root + folder as usize;
        let named = u16_at(self.bytes, at + 12)? as usize;
        let count = named + u16_at(self.bytes, at + 14)? as usize;
        (0..count)
            .filter_map(|i| {
                let entry = at + 16 + 8 * i;
                Some((u32_at(self.bytes, entry)?, u32_at(self.bytes, entry + 4)?))
            })
            .find(|(found, _)| id.is_none_or(|id| id == *found))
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
    pub(crate) fn program(dll: &str, manifest: &str) -> Vec<u8> {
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
        section.extend(manifest.as_bytes());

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
        let bytes = program("VCRUNTIME140.dll", "<assembly/>");
        let pe = Pe::read(&bytes).unwrap();
        assert_eq!(pe.arch, Some(Arch::X64));
        assert_eq!(pe.imports(), ["vcruntime140.dll"]);
        let manifest = pe.manifest().unwrap();
        assert_eq!((manifest.language, &*manifest.text), (1033, "<assembly/>"));
    }

    #[test]
    fn a_file_cut_anywhere_is_no_panic() {
        let bytes = program("a.dll", "<assembly/>");
        for length in 0..bytes.len() {
            if let Some(pe) = Pe::read(&bytes[..length]) {
                pe.imports();
                assert_eq!(pe.manifest(), None, "{length}");
            }
        }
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
