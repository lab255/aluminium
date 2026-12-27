//! What tells a view from its siblings when the list around it is built
//! again: [`ViewKey`].

use super::{ElementKind, View};
use crate::runtime::tree::NodeId;
use std::cell::Cell;
use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;

/// The key of a view among its siblings: a string or a whole number the app
/// chooses, such as a record's id. See [`View::key`](super::View::key).
///
/// ```
/// use aluminium_core::prelude::*;
/// assert_eq!(ViewKey::from(7_u32), ViewKey::from(7_i64));
/// assert_ne!(ViewKey::from(7), ViewKey::from("7"));
/// ```
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct ViewKey(Key);

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Key {
    /// An ops client's node: what the view stands for.
    Client(NodeId),
    /// A part a component names (its title, its content).
    Part(&'static str),
    Text(Rc<str>),
    Number(i128),
    /// A row of a keyed list: a number of its own for each key of each list,
    /// handed on while a row has that key ([`RowIds`]).
    Row(u64),
    /// The keys of a view and of what is around it and passes it through (a
    /// scope), the outermost first: at least two, none of them a path.
    Path(Rc<[ViewKey]>),
}

impl ViewKey {
    /// The key of what stands for the client's node `id`.
    pub(crate) fn client(id: NodeId) -> Self {
        ViewKey(Key::Client(id))
    }

    /// The key of the part a component names `name`.
    pub(crate) fn part(name: &'static str) -> Self {
        ViewKey(Key::Part(name))
    }

    /// Whether the app gave it, rather than a component or the core.
    pub(crate) fn is_the_apps(&self) -> bool {
        matches!(
            self.0,
            Key::Text(_) | Key::Number(_) | Key::Row(_) | Key::Path(_)
        )
    }

    /// Whether it is that of a keyed list's row, or in one: those may be
    /// there twice.
    pub(crate) fn is_a_rows(&self) -> bool {
        match &self.0 {
            Key::Row(_) => true,
            Key::Path(keys) => keys[0].is_a_rows(),
            _ => false,
        }
    }

    /// The key of something with this key around a view with the key
    /// `inner`: both, each on its own.
    pub(crate) fn around(&self, inner: Option<&ViewKey>) -> Self {
        let Some(inner) = inner else {
            return self.clone();
        };
        let keys = |key: &ViewKey| match &key.0 {
            Key::Path(keys) => keys.to_vec(),
            _ => vec![key.clone()],
        };
        ViewKey(Key::Path([keys(self), keys(inner)].concat().into()))
    }

    /// The client's node this is the key of.
    pub(crate) fn client_id(&self) -> Option<NodeId> {
        match self.0 {
            Key::Client(id) => Some(id),
            _ => None,
        }
    }
}

/// The keys of the rows a keyed list shows, whatever type the app's are of.
/// Each has a number that no key of another list has, so what is carried
/// over from another kind of list, or from one with keys of another type,
/// matches none of its rows.
pub(crate) struct RowIds<K>(HashMap<K, u64>);

impl<K> Default for RowIds<K> {
    fn default() -> Self {
        RowIds(HashMap::new())
    }
}

impl<K: Eq + Hash + Clone> RowIds<K> {
    /// The numbers for `keys`, those of `self` where it had them, and each
    /// key as the matching takes it. Equal keys are one.
    pub(crate) fn next<'a>(&self, keys: impl Iterator<Item = &'a K>) -> (Self, Vec<ViewKey>)
    where
        K: 'a,
    {
        thread_local! {
            static ROWS: Cell<u64> = const { Cell::new(0) };
        }
        let mut next = HashMap::with_capacity(keys.size_hint().0);
        let ids = keys.map(|key| {
            let known = || self.0.get(key).copied();
            let new = || ROWS.replace(ROWS.get() + 1);
            let id = match next.get(key) {
                Some(id) => *id,
                None => {
                    let id = known().unwrap_or_else(new);
                    next.insert(key.clone(), id);
                    id
                }
            };
            ViewKey(Key::Row(id))
        });
        let ids = ids.collect();
        (RowIds(next), ids)
    }
}

/// As the app wrote it, for a message.
impl std::fmt::Display for ViewKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            Key::Client(id) => write!(f, "{id:?}"),
            Key::Part(name) => f.write_str(name),
            Key::Text(text) => write!(f, "{text:?}"),
            Key::Number(number) => write!(f, "{number}"),
            Key::Row(row) => write!(f, "row {row}"),
            Key::Path(keys) => {
                for (i, key) in keys.iter().enumerate() {
                    let sep = if i > 0 { " > " } else { "" };
                    write!(f, "{sep}{key}")?;
                }
                Ok(())
            }
        }
    }
}

impl From<&str> for ViewKey {
    fn from(key: &str) -> Self {
        ViewKey(Key::Text(key.into()))
    }
}

impl From<String> for ViewKey {
    fn from(key: String) -> Self {
        ViewKey(Key::Text(key.into()))
    }
}

impl From<&String> for ViewKey {
    fn from(key: &String) -> Self {
        key.as_str().into()
    }
}

macro_rules! number_keys {
    ($($number:ty),*) => {$(
        impl From<$number> for ViewKey {
            fn from(key: $number) -> Self {
                ViewKey(Key::Number(key as i128))
            }
        }
    )*};
}

number_keys!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

/// [`View::key`] on whatever becomes a view, so that a builder needs no
/// conversion first: `TextInput::new().key(user.id)`.
///
/// The rows and sections of a [`Form`](crate::components::content::Form)
/// have a `key` of their own, and stay what they are.
pub trait WithKey: Into<View> + Sized {
    /// Tell this view from the ones beside it by `key`: see [`View::key`].
    fn key(self, key: impl Into<ViewKey>) -> View {
        self.into().key(key)
    }
}

impl<V: Into<View>> WithKey for V {}

/// What a child is, as far as it is known before it is built: only a child
/// of the same shape can be patched.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Shape {
    Element(ElementKind),
    /// A control whose tier is resolved at mount: the native `kind`, or the
    /// themed composition of virtual nodes and surfaces. A mounted child
    /// has this shape whatever it is made of (`CoreInner::controls`).
    Control(ElementKind),
    /// A rebuild host.
    Dyn,
    /// A keyed list.
    Keyed,
    /// Known only once it is built.
    Unknown,
}

impl Shape {
    /// Whether a view of this shape may patch a mounted child of shape
    /// `old`.
    pub(crate) fn fits(self, old: Shape) -> bool {
        match (self, old) {
            (Shape::Unknown, _) | (_, Shape::Unknown) => true,
            // The native tier of a control, or one that has no other.
            (Shape::Control(kind), Shape::Element(other))
            | (Shape::Element(other), Shape::Control(kind)) => kind == other,
            _ => self == old,
        }
    }

    /// Whether a widget of this shape holds nothing of the user's.
    pub(crate) fn is_plain(self) -> bool {
        use ElementKind as K;
        matches!(
            self,
            Shape::Element(K::Label | K::Image | K::Divider | K::ProgressBar | K::Spacer)
                | Shape::Control(K::ProgressBar)
        )
    }
}

/// Where a view is among the views beside it: the last step of a path, each
/// step a list of siblings. A form puts the cells of all its rows into one
/// grid, so a cell's path is its section, its row and its part of the row.
/// The views of one row share the steps above their own.
#[derive(Debug)]
pub(crate) struct Place {
    pub above: Option<Rc<Place>>,
    /// Of a view in scopes, the path of all their keys and its own.
    pub key: Option<ViewKey>,
    /// The part of `key` that is of what the view passes through. A key the
    /// view is given goes around it.
    pub inner: Option<ViewKey>,
    /// What the user knows it by where the app gave no key: a form row's
    /// label, a section's title.
    pub name: Option<Rc<str>>,
    /// Which of a component's rows it is (a field, a section): only another
    /// of these can take it over, and names count among these.
    pub kind: Option<&'static str>,
}

impl Place {
    /// A step under `above` for something the app may have given a `key`,
    /// and that is of a kind with a `name`, which may be empty.
    pub(crate) fn new(
        above: Option<&Rc<Place>>,
        key: Option<ViewKey>,
        name: Option<(&'static str, &str)>,
    ) -> Rc<Self> {
        Rc::new(Place {
            above: above.cloned(),
            key,
            inner: None,
            kind: name.map(|(kind, _)| kind),
            name: name
                .map(|(_, text)| text)
                .filter(|text| !text.is_empty())
                .map(Into::into),
        })
    }

    /// The last step, for the part `name` of `above`.
    pub(crate) fn part(above: &Rc<Place>, name: &'static str) -> Rc<Self> {
        Place::new(Some(above), Some(ViewKey::part(name)), None)
    }

    /// The place of a scope (`outer`, where it has one itself) around a view
    /// at `inner`: that of the view, with the keys of both. Whether the view
    /// was there when the scope was made or came later is all the same.
    pub(crate) fn of_scope(
        outer: Option<Rc<Place>>,
        inner: Option<Rc<Place>>,
    ) -> Option<Rc<Place>> {
        let Some(inner) = inner else {
            return outer;
        };
        let own = inner.app_key();
        let place = outer.as_ref().unwrap_or(&inner);
        let key = match &outer {
            None => inner.key.clone(),
            Some(outer) => match &outer.key {
                None => own.cloned(),
                Some(key) if key.client_id().is_some() => Some(key.clone()),
                Some(key) => Some(key.around(own)),
            },
        };
        Some(Rc::new(Place {
            above: place.above.clone(),
            key,
            inner: own.cloned(),
            name: place.name.clone(),
            kind: place.kind,
        }))
    }

    /// The key the app gave the last step.
    pub(crate) fn app_key(&self) -> Option<&ViewKey> {
        self.key.as_ref().filter(|key| key.is_the_apps())
    }

    /// The steps, the outermost first.
    pub(crate) fn steps(self: &Rc<Self>) -> Vec<&Rc<Place>> {
        let mut steps = vec![self];
        while let Some(above) = &steps[steps.len() - 1].above {
            steps.push(above);
        }
        steps.reverse();
        steps
    }
}
