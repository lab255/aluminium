//! The rule for keys, as a model of its own: which old row a row with a key
//! takes its text from. It looks at two lists and at the texts in the
//! fields, and shares nothing with the matching it is there to check.
//!
//! * The keys around a view and its own, in order, are its path. A row with
//!   a path has the text of the row that had the same whole path before (of
//!   several the first has that of the first), if that was of its kind, and
//!   else none.
//! * A row without a key never has the text of one that had a path.
//! * No text is in two rows.

use std::collections::BTreeMap;

pub struct Row {
    /// The keys, outermost first.
    pub path: Vec<String>,
    pub kind: String,
    /// The name of the field in it, if there is one. No two are the same.
    pub field: Option<String>,
}

/// A list of rows: the only one there is, or a section of a form.
pub struct Part {
    pub only: bool,
    pub key: Option<String>,
    pub rows: Vec<Row>,
}

type Texts = BTreeMap<String, String>;

/// Check the `texts` in the fields of `new`, where `old_texts` were in those
/// of `old`. `same`: whether both are the same kind of list.
pub fn check(
    old: &[Part],
    old_texts: Texts,
    new: &[Part],
    texts: &Texts,
    same: bool,
) -> Result<(), String> {
    let mut seen = Vec::new();
    for (at, part) in new.iter().enumerate() {
        let before = part_before(old, new, at);
        for (index, row) in part.rows.iter().enumerate() {
            let Some(name) = &row.field else { continue };
            let text = &texts[name];
            if !text.is_empty() {
                if seen.contains(&text) {
                    return Err(format!("{text:?} is in two fields"));
                }
                seen.push(text);
            }
            let from = old.iter().flat_map(|part| &part.rows).find(|row| {
                let field = row.field.as_ref();
                !text.is_empty() && field.is_some_and(|field| old_texts[field] == *text)
            });
            if from.is_some_and(|from| from.path != row.path) {
                let from = &from.expect("one").path;
                return Err(format!("{name} of {:?} has the text of {from:?}", row.path));
            }
            // Which section a section was is told by its key. Without one
            // its title and its place count too, which are not the model's.
            let Some(before) = before.filter(|_| !row.path.is_empty()) else {
                continue;
            };
            let expected = match same {
                true => text_before(before, &old_texts, part, index),
                false => String::new(),
            };
            if *text != expected {
                return Err(format!(
                    "{name} of {:?} has {text:?}, not {expected:?}",
                    row.path
                ));
            }
        }
    }
    Ok(())
}

/// What was in the row of `before` that `part`'s row at `index` was.
fn text_before(before: &Part, old_texts: &Texts, part: &Part, index: usize) -> String {
    let row = &part.rows[index];
    let earlier = part.rows[..index].iter();
    let earlier = earlier.filter(|other| other.path == row.path).count();
    let mut same = before.rows.iter().filter(|old| old.path == row.path);
    let was = same.nth(earlier).filter(|old| old.kind == row.kind);
    let field = was.and_then(|old| old.field.as_ref());
    field
        .map(|field| old_texts[field].clone())
        .unwrap_or_default()
}

/// The part of `old` that the part of `new` at `at` was, where keys tell.
/// One with a key that was not there before was an empty one.
fn part_before<'a>(old: &'a [Part], new: &[Part], at: usize) -> Option<&'a Part> {
    const NEW: &Part = &Part {
        only: false,
        key: None,
        rows: Vec::new(),
    };
    let part = &new[at];
    if part.only {
        return old.first();
    }
    let key = part.key.as_ref()?;
    let earlier = new[..at].iter().filter(|p| p.key.as_ref() == Some(key));
    let mut same = old.iter().filter(|p| p.key.as_ref() == Some(key));
    Some(same.nth(earlier.count()).unwrap_or(NEW))
}
