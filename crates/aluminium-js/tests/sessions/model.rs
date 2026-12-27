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
//!
//! Two exceptions (docs/REACTIVITY.md, "What is still mounted again"), and
//! nothing beside them: a row that is the one of before has no text
//!
//! * in TypeScript, where a scope of a control size around it came or went;
//! * in both languages, where one around the control of a form row did.

use std::collections::BTreeMap;

pub struct Row {
    /// The keys, outermost first.
    pub path: Vec<String>,
    pub kind: String,
    /// Whether a scope of a control size is around it.
    pub sized: bool,
    /// How many of the keys are inside that one.
    pub inside: usize,
    /// Whether one is around the control in it.
    pub small: bool,
    /// The name of the field in it, if there is one. No two are the same.
    pub field: Option<String>,
}

/// A list of rows: the only one there is, or a section of a form.
pub struct Part {
    pub only: bool,
    pub key: Option<String>,
    pub rows: Vec<Row>,
}

pub type Texts = BTreeMap<String, String>;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Language {
    Rust,
    TypeScript,
}

/// How many rows were of each case.
#[derive(Default, Debug)]
pub struct Seen {
    /// Mounted again for the scope around the row, and around the control.
    scope: usize,
    control: usize,
    /// Kept in Rust, though the scope around the row came or went.
    kept: usize,
    /// Kept, and one of several of one path.
    several: usize,
    /// Kept, though a key moved into the scope or out of it.
    moved: usize,
}

impl Seen {
    pub fn add(&mut self, more: Seen) {
        self.scope += more.scope;
        self.control += more.control;
        self.kept += more.kept;
        self.several += more.several;
        self.moved += more.moved;
    }

    pub fn each(&self) -> [usize; 5] {
        [
            self.scope,
            self.control,
            self.kept,
            self.several,
            self.moved,
        ]
    }
}

/// Whether `row`, which was `old`, is mounted again all the same.
fn excepted(language: Language, old: &Row, row: &Row) -> bool {
    let scope = language == Language::TypeScript && old.sized != row.sized;
    scope || old.small != row.small
}

/// What is in the fields of `new` in TypeScript, where Rust has `texts`:
/// `here` were the texts of `old` in Rust and `there` those in TypeScript.
/// Of a row without a path only Rust tells which one it was, so a text there
/// says from which row it is.
pub fn in_typescript(
    old: &[Part],
    here: &Texts,
    there: &Texts,
    new: &[Part],
    texts: &Texts,
) -> Texts {
    let mut out = texts.clone();
    let before: Vec<&Row> = old.iter().flat_map(|part| &part.rows).collect();
    for row in new.iter().flat_map(|part| &part.rows) {
        let Some(name) = &row.field else { continue };
        let text = &texts[name];
        let from = before.iter().find_map(|old| {
            let field = old.field.as_ref()?;
            (!text.is_empty() && here[field] == *text).then_some((old, field))
        });
        if let Some((old, field)) = from {
            let text = match excepted(Language::TypeScript, old, row) {
                true => String::new(),
                false => there[field].clone(),
            };
            out.insert(name.clone(), text);
        }
    }
    out
}

/// Check the `texts` in the fields of `new`, where `old_texts` were in those
/// of `old`. `same`: whether both are the same kind of list.
pub fn check(
    language: Language,
    old: &[Part],
    old_texts: Texts,
    new: &[Part],
    texts: &Texts,
    same: bool,
) -> Result<Seen, String> {
    let mut seen = Vec::new();
    let mut cases = Seen::default();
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
            let was = row_before(before, part, index).filter(|_| same);
            let expected = match was {
                Some(old) if !excepted(language, old, row) => {
                    cases.kept += usize::from(old.sized != row.sized);
                    let moved = old.sized && row.sized && old.inside != row.inside;
                    cases.moved += usize::from(moved);
                    let several = part.rows.iter().filter(|other| other.path == row.path);
                    cases.several += usize::from(several.count() > 1);
                    let field = old.field.as_ref().expect("of one kind");
                    old_texts[field].clone()
                }
                Some(old) => {
                    cases.scope += usize::from(old.sized != row.sized);
                    cases.control += usize::from(old.small != row.small);
                    String::new()
                }
                None => String::new(),
            };
            if *text != expected {
                return Err(format!(
                    "{name} of {:?} has {text:?}, not {expected:?}",
                    row.path
                ));
            }
        }
    }
    Ok(cases)
}

/// The row of `before` that `part`'s row at `index` was.
fn row_before<'a>(before: &'a Part, part: &Part, index: usize) -> Option<&'a Row> {
    let row = &part.rows[index];
    let earlier = part.rows[..index].iter();
    let earlier = earlier.filter(|other| other.path == row.path).count();
    let mut same = before.rows.iter().filter(|old| old.path == row.path);
    same.nth(earlier).filter(|old| old.kind == row.kind)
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
