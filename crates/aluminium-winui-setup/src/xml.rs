//! As much of XML as manifests and Microsoft's package files need: tags,
//! attributes and text, one after the other. No entity but the five
//! everybody has, no CDATA, no DTD.

#[derive(Debug, PartialEq)]
pub(crate) enum Part<'a> {
    Open(Tag<'a>),
    Close,
    /// Without the blanks around it; never empty.
    Text(&'a str),
}

#[derive(Debug, PartialEq)]
pub(crate) struct Tag<'a> {
    /// Without its prefix.
    pub name: &'a str,
    inside: &'a str,
}

impl<'a> Tag<'a> {
    /// The attributes, by the name with its prefix, as they are written.
    pub fn attributes(&self) -> impl Iterator<Item = (&'a str, &'a str)> {
        let mut rest = self.inside;
        std::iter::from_fn(move || {
            let (name, after) = rest.split_once('=')?;
            let after = after.trim_start();
            let quote = after.chars().next().filter(|c| "\"'".contains(*c))?;
            let (value, after) = after[1..].split_once(quote)?;
            rest = after;
            Some((name.trim(), value))
        })
    }

    pub fn attribute(&self, name: &str) -> Option<String> {
        let found = self.attributes().find(|(n, _)| *n == name)?;
        Some(unescape(found.1))
    }
}

pub(crate) fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

pub(crate) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

/// The parts of a document. An empty element opens and closes.
pub(crate) fn parts(text: &str) -> impl Iterator<Item = Part<'_>> {
    let mut rest = text;
    let mut close = false;
    std::iter::from_fn(move || loop {
        if std::mem::take(&mut close) {
            return Some(Part::Close);
        }
        let start = rest.find('<')?;
        let before = rest[..start].trim();
        rest = &rest[start..];
        if !before.is_empty() {
            return Some(Part::Text(before));
        }
        let skip = [("<!--", "-->"), ("<?", "?>"), ("<!", ">")];
        if let Some((_, end)) = skip.iter().find(|(open, _)| rest.starts_with(open)) {
            rest = &rest[rest.find(end)? + end.len()..];
            continue;
        }
        let end = tag_end(rest)?;
        let tag = &rest[1..end];
        rest = &rest[end + 1..];
        if tag.starts_with('/') {
            return Some(Part::Close);
        }
        close = tag.ends_with('/');
        let tag = tag.trim_end_matches('/');
        let (name, inside) = tag.split_once(char::is_whitespace).unwrap_or((tag, ""));
        let name = name.split_once(':').map_or(name, |(_, local)| local);
        return Some(Part::Open(Tag { name, inside }));
    })
}

/// Where the tag at the start of `text` ends: a `>` in a value is no end.
fn tag_end(text: &str) -> Option<usize> {
    let mut quote = None;
    text.char_indices().find_map(|(at, c)| {
        match quote {
            Some(q) if q == c => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '>' => return Some(at),
            None => {}
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_attributes_and_text() {
        let text =
            "\u{feff}<?xml version='1.0'?><!-- <no/> --><a:b x=\"1 > 0\"\n y='&lt;&amp;lt;'>\
                    hi <c/></a:b>";
        let seen: Vec<_> = parts(text.trim_start_matches('\u{feff}')).collect();
        let [Part::Open(b), Part::Text("hi"), Part::Open(c), Part::Close, Part::Close] = &seen[..]
        else {
            panic!("{seen:?}");
        };
        assert_eq!((b.name, c.name), ("b", "c"));
        assert_eq!(b.attribute("x").unwrap(), "1 > 0");
        assert_eq!(b.attribute("y").unwrap(), "<&lt;");
        assert_eq!(b.attribute("z"), None);
    }
}
