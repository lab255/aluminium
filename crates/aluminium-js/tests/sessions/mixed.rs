//! Random forms, stacks and keyed lists, and what the core's builders keep of
//! them from one to the next: the script of the session `mixed`. Whether that
//! is right as far as keys go is told by a model of the rule (`model.rs`),
//! which knows nothing of the matching.

use aluminium_core::components::content::{Field, Form, LabeledContent, NavigableRow, Section};
use aluminium_core::components::layout::{ControlSizeScope, VStack};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::prelude::*;
use aluminium_core::WidgetKind;
use model::Texts;
use serde_json::{json, Value};
use std::cell::Cell;
use std::fmt::Write;
use std::rc::Rc;

#[path = "model.rs"]
mod model;

const SEEDS: u64 = 120;
const CHANGES: usize = 7;
/// Few, so that some are on several rows. Sections and rows share them.
const NAMES: [&str; 5] = ["", "Name", "Address", "City", "Phone"];

/// xorshift64: deterministic, so a failure names its seed.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    fn name(&mut self) -> String {
        NAMES[self.below(NAMES.len())].to_string()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Field,
    Content,
    Navigable,
    Input,
    Box,
    Text,
    Button,
}

const IN_FORMS: [Kind; 4] = [Kind::Field, Kind::Field, Kind::Content, Kind::Navigable];
const IN_STACKS: [Kind; 5] = [
    Kind::Input,
    Kind::Input,
    Kind::Box,
    Kind::Text,
    Kind::Button,
];

#[derive(Clone, Debug)]
struct Item {
    kind: Kind,
    id: String,
    label: String,
    key: Option<String>,
    /// The key of its row in a keyed list: now and then that of another.
    row: String,
    /// The scopes around it, outermost first; the second is one of a control
    /// size. TypeScript has a node for that one, so where it comes or goes
    /// what is in it is mounted again there (the model knows). Which row a
    /// row without any key was is told by its nodes too, so in a list whose
    /// rows are in scopes such a row always has that scope.
    scopes: [Option<Around>; 3],
    /// Whether the control of a form row is in a scope of a control size.
    /// Where that comes or goes the control is mounted again.
    small: bool,
}

/// A scope around a view, and whether its content is a function.
#[derive(Clone, PartialEq, Debug)]
struct Around {
    key: Option<String>,
    late: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum List {
    Form,
    Stack,
    Keyed,
}

#[derive(Clone, Debug)]
struct Part {
    title: String,
    key: Option<String>,
    rows: Vec<Item>,
}

/// What is shown.
#[derive(Clone, Debug)]
struct State {
    list: List,
    /// Whether the rows of a stack or keyed list are in scopes.
    scoped: bool,
    parts: Vec<Part>,
    /// The number of the next row or section, for its id and its key.
    next: usize,
}

impl State {
    fn random(rng: &mut Rng) -> State {
        let list = [List::Form, List::Stack, List::Keyed][rng.below(3)];
        let mut state = State {
            list,
            scoped: list != List::Form && rng.below(3) > 0,
            parts: Vec::new(),
            next: 0,
        };
        let parts = match state.list {
            List::Form => 1 + rng.below(3),
            _ => 1,
        };
        for _ in 0..parts {
            let mut part = state.part(rng);
            for _ in 0..rng.below(5) {
                part.rows.push(state.row(rng));
            }
            state.parts.push(part);
        }
        state
    }

    /// Some have a key; one that is there already now and then.
    fn key(&mut self, rng: &mut Rng) -> Option<String> {
        self.next += 1;
        match rng.below(8) {
            0..=1 => Some(format!("k{}", self.next)),
            2 => Some(format!("k{}", 1 + rng.below(self.next))),
            _ => None,
        }
    }

    fn row(&mut self, rng: &mut Rng) -> Item {
        let key = self.key(rng);
        let kind = match self.list {
            List::Form => IN_FORMS[rng.below(IN_FORMS.len())],
            _ => IN_STACKS[rng.below(IN_STACKS.len())],
        };
        let scopes = match self.scoped {
            true => std::array::from_fn(|_| self.scope(rng, false)),
            false => [None, None, None],
        };
        let id = format!("f{}", self.next);
        let others: Vec<&Item> = self.parts.iter().flat_map(|part| &part.rows).collect();
        let row = match others.len() {
            n if n > 0 && rng.below(3) == 0 => others[rng.below(n)].row.clone(),
            _ => id.clone(),
        };
        let mut item = Item {
            scopes,
            kind,
            id,
            label: rng.name(),
            key,
            row,
            small: self.list == List::Form && rng.below(3) == 0,
        };
        self.settle(&mut item);
        item
    }

    /// A row without any key is always in a scope of a control size.
    fn settle(&self, item: &mut Item) {
        if self.scoped && item.scopes[1].is_none() && item.model(self.list).path.is_empty() {
            item.scopes[1] = Some(Around {
                key: None,
                late: false,
            });
        }
    }

    fn scope(&mut self, rng: &mut Rng, always: bool) -> Option<Around> {
        if !always && rng.below(2) == 0 {
            return None;
        }
        let key = self.key(rng);
        let late = rng.below(2) == 0;
        Some(Around { key, late })
    }

    /// Another key on a row or on a scope around it, a key less, a scope
    /// more or less, or the same keys on others of them.
    fn change_keys(&mut self, rng: &mut Rng, part: usize, row: usize) {
        let at = rng.below(if self.scoped { 14 } else { 1 });
        let key = self.key(rng);
        let scope = self.scope(rng, false);
        let row = &mut self.parts[part].rows[row];
        match at {
            0 => row.key = key,
            1..=3 => row.scopes[at - 1] = scope,
            // One without a key comes or goes: the path stays.
            4..=9 => {
                let which = [0, 2, 1, 1, 1, 1][at - 4];
                match &row.scopes[which] {
                    Some(scope) if scope.key.is_some() => {}
                    Some(_) => row.scopes[which] = None,
                    None => {
                        let late = scope.is_some();
                        row.scopes[which] = Some(Around { key: None, late });
                    }
                }
            }
            _ => row.move_a_key(rng),
        }
    }

    fn part(&mut self, rng: &mut Rng) -> Part {
        Part {
            key: self.key(rng),
            title: rng.name(),
            rows: Vec::new(),
        }
    }

    /// Change some of it; whether that was labels alone.
    fn change(&mut self, rng: &mut Rng) -> bool {
        let told = self.change_some(rng);
        let mut parts = std::mem::take(&mut self.parts);
        for row in parts.iter_mut().flat_map(|part| &mut part.rows) {
            self.settle(row);
        }
        self.parts = parts;
        told
    }

    fn change_some(&mut self, rng: &mut Rng) -> bool {
        let form = self.list == List::Form;
        if !form && rng.below(6) == 0 {
            self.list = match self.list {
                List::Stack => List::Keyed,
                _ => List::Stack,
            };
        }
        if form && rng.below(5) == 0 {
            // To labels no other row had: with those a rebuild too keeps
            // every field where it is.
            for row in self.parts.iter_mut().flat_map(|part| &mut part.rows) {
                if rng.below(2) == 0 {
                    self.next += 1;
                    row.label = format!("{} {}", rng.name(), self.next);
                }
            }
            return true;
        }
        if form && rng.below(3) == 0 {
            let at = rng.below(self.parts.len());
            match rng.below(4) {
                0 if self.parts.len() < 5 => {
                    let part = self.part(rng);
                    self.parts.insert(at, part);
                }
                1 if self.parts.len() > 1 => {
                    self.parts.remove(at);
                }
                2 => self.parts[at].title = rng.name(),
                _ => {
                    let part = self.parts.remove(at);
                    let to = rng.below(self.parts.len() + 1);
                    self.parts.insert(to, part);
                }
            }
        }
        let part = rng.below(self.parts.len());
        for _ in 0..1 + rng.below(3) {
            let count = self.parts[part].rows.len();
            match rng.below(8) {
                6..=7 if count > 0 && form => {
                    let row = &mut self.parts[part].rows[rng.below(count)];
                    row.small = !row.small;
                }
                5..=7 if count > 0 => {
                    let row = rng.below(count);
                    self.change_keys(rng, part, row);
                }
                0..=1 if count < 8 => {
                    let row = self.row(rng);
                    let at = rng.below(count + 1);
                    self.parts[part].rows.insert(at, row);
                }
                2 if count > 0 => {
                    self.parts[part].rows.remove(rng.below(count));
                }
                3 if count > 0 => {
                    self.parts[part].rows[rng.below(count)].label = rng.name();
                }
                _ if count > 1 => {
                    let rows = &mut self.parts[part].rows;
                    let row = rows.remove(rng.below(count));
                    rows.insert(rng.below(count), row);
                }
                _ => {}
            }
        }
        false
    }

    /// What the model has to know of it.
    fn model(&self) -> Vec<model::Part> {
        let part = |part: &Part| model::Part {
            only: self.list != List::Form,
            key: part.key.clone(),
            rows: part.rows.iter().map(|row| row.model(self.list)).collect(),
        };
        self.parts.iter().map(part).collect()
    }

    /// As mixed.ts reads it.
    fn json(&self, seed: u64, relabel: bool) -> Value {
        let with_key = |mut value: Value, key: &Option<String>| {
            if let Some(key) = key {
                value["key"] = json!(key);
            }
            value
        };
        let row = |row: &Item| {
            let kind = format!("{:?}", row.kind).to_lowercase();
            let mut value = json!({ "kind": kind, "id": row.id, "label": row.label });
            if self.scoped {
                let scope = |scope: &Option<Around>| match scope {
                    Some(scope) => with_key(json!({ "late": scope.late }), &scope.key),
                    None => Value::Null,
                };
                value["scopes"] = row.scopes.iter().map(scope).collect();
            }
            if self.list == List::Keyed && row.row != row.id {
                value["row"] = json!(row.row);
            }
            if row.small {
                value["small"] = json!(true);
            }
            with_key(value, &row.key)
        };
        let part = |part: &Part| {
            let rows: Vec<Value> = part.rows.iter().map(row).collect();
            with_key(json!({ "title": part.title, "rows": rows }), &part.key)
        };
        let parts: Vec<Value> = self.parts.iter().map(part).collect();
        let list = format!("{:?}", self.list).to_lowercase();
        json!({ "seed": seed, "list": list, "relabel": relabel, "parts": parts })
    }

    fn view(&self) -> View {
        let rows = self.parts.iter().flat_map(|part| &part.rows);
        match self.list {
            List::Form => {}
            List::Stack => return VStack::new().children(rows.map(Item::view)).into(),
            List::Keyed => {
                let rows: Vec<Item> = rows.cloned().collect();
                let id = |row: &Item| row.row.clone();
                return list_keyed(move || rows.clone(), id, |_, row| row.view());
            }
        }
        let form = self.parts.iter().fold(Form::new(), |form, part| {
            let mut section = Section::new(part.title.clone());
            if let Some(key) = &part.key {
                section = section.key(key);
            }
            form.section(part.rows.iter().fold(section, Item::add_to))
        });
        form.into()
    }
}

fn input(id: &str) -> TextInput {
    TextInput::new().a11y_label(id)
}

/// The control of a form row.
fn control(id: &str, small: bool) -> View {
    match small {
        true => ControlSizeScope::new(ControlSize::Small, input(id)).into(),
        false => input(id).into(),
    }
}

impl Item {
    /// Give the key of the view or of a scope around it to the next one out
    /// or in that has none: the path is the same.
    fn move_a_key(&mut self, rng: &mut Rng) {
        let scopes = self.scopes.iter_mut().flatten().map(|scope| &mut scope.key);
        let mut keys: Vec<&mut Option<String>> = scopes.chain([&mut self.key]).collect();
        let first = rng.below(keys.len());
        for at in (0..keys.len() - 1).map(|i| (first + i) % (keys.len() - 1)) {
            if keys[at].is_some() != keys[at + 1].is_some() {
                let (outer, inner) = keys.split_at_mut(at + 1);
                std::mem::swap(&mut *outer[at], &mut *inner[0]);
                return;
            }
        }
    }

    fn view(&self) -> View {
        let view: View = match self.kind {
            Kind::Input => input(&self.id).into(),
            Kind::Box => VStack::new().child(input(&self.id)).into(),
            Kind::Text => Text::new("text").into(),
            _ => Button::new("button").into(),
        };
        let keyed = |view: View, key: &Option<String>| match key {
            Some(key) => view.key(key),
            None => view,
        };
        let [outer, size, inner] = &self.scopes;
        let themed = |view: View, scope: &Option<Around>| match scope {
            None => view,
            Some(scope) => keyed(
                match scope.late {
                    true => ThemeScope::new_with(Theme::system(), move || view).into(),
                    false => ThemeScope::new(Theme::system(), view).into(),
                },
                &scope.key,
            ),
        };
        let view = themed(keyed(view, &self.key), inner);
        let view = match size {
            None => view,
            Some(scope) => {
                let sized = move || View::from(ControlSizeScope::new(ControlSize::Small, view));
                let sized = match scope.late {
                    true => ThemeScope::modify_with(|_| {}, sized).into(),
                    false => sized(),
                };
                keyed(sized, &scope.key)
            }
        };
        themed(view, outer)
    }

    /// What the model has to know of it.
    fn model(&self, list: List) -> model::Row {
        let [outer, size, inner] = &self.scopes;
        let scopes = [outer, size, inner].into_iter().flatten();
        let keys = scopes.map(|scope| &scope.key).chain([&self.key]);
        let row = (list == List::Keyed).then(|| self.row.clone());
        model::Row {
            path: row.into_iter().chain(keys.flatten().cloned()).collect(),
            kind: format!("{:?}", self.kind),
            sized: size.is_some(),
            inside: inner.iter().filter(|s| s.key.is_some()).count() + self.key.iter().count(),
            small: self.small,
            field: matches!(
                self.kind,
                Kind::Field | Kind::Content | Kind::Input | Kind::Box
            )
            .then(|| self.id.clone()),
        }
    }

    fn add_to(section: Section, item: &Item) -> Section {
        let (id, label, small) = (item.id.clone(), item.label.clone(), item.small);
        macro_rules! keyed {
            ($row:expr) => {
                match &item.key {
                    Some(key) => $row.key(key),
                    None => $row,
                }
            };
        }
        match item.kind {
            Kind::Field => section.field(keyed!(Field::new(label, move || control(&id, small)))),
            Kind::Content => section.content(keyed!(LabeledContent::new(label, move || control(
                &id, small
            )))),
            _ => section.row(keyed!(NavigableRow::new(label, || {}))),
        }
    }
}

/// `mixed.json`: every state of every seed, and what is in each field then.
pub fn script() -> String {
    let mut parts = Vec::new();
    let (mut kept, mut lost) = (0, 0);
    let mut seen = model::Seen::default();
    for seed in 1..=SEEDS {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut state = State::random(&mut rng);
        let slot = Rc::new(Cell::new(None));
        let (to, first) = (slot.clone(), state.clone());
        let mut ui = HeadlessUi::new(App::new().window(Window::new("Mixed", move || {
            let shown = signal(first.clone());
            to.set(Some(shown));
            Dyn::new(move || shown.with(State::view)).into()
        })));
        ui.flush();
        let shown = slot.get().expect("built");
        let mut steps = Vec::new();
        let mut relabel = false;
        // What was in the fields, here and in TypeScript.
        let mut before: Option<(State, [Texts; 2])> = None;
        for turn in 0..=CHANGES {
            if turn > 0 {
                relabel = state.change(&mut rng);
                shown.set(state.clone());
                ui.flush();
            }
            let text = state.json(seed, relabel).to_string();
            steps.push(json!({ "cmd": "type", "label": "State", "text": text }));
            let inputs = ui.widgets.iter();
            let inputs = inputs.filter(|(_, w)| w.kind == WidgetKind::TextInput);
            let mut inputs: Vec<_> = inputs
                .map(|(id, w)| (*id, w.a11y_label.clone().expect("a name"), w.text.clone()))
                .collect();
            inputs.sort_by(|a, b| a.1.cmp(&b.1));
            let texts = inputs
                .iter()
                .map(|(_, name, text)| (name.clone(), text.clone()));
            let texts: Texts = texts.collect();
            let mut there = texts.clone();
            if let Some((old, [here_before, there_before])) = before.take() {
                let same = old.list == state.list;
                let (was, is) = (old.model(), state.model());
                there = model::in_typescript(&was, &here_before, &there_before, &is, &texts);
                let mut check = |language, old_texts: Texts, texts: &Texts| {
                    let told = model::check(language, &was, old_texts, &is, texts, same);
                    let told = told
                        .unwrap_or_else(|e| panic!("seed {seed}, turn {turn}, {language:?}: {e}"));
                    seen.add(told);
                };
                check(model::Language::Rust, here_before, &texts);
                check(model::Language::TypeScript, there_before, &there);
            }
            let mark = format!("s{turn}");
            for (id, name, text) in inputs {
                match text.is_empty() {
                    true => lost += 1,
                    false => kept += 1,
                }
                if text.is_empty() {
                    ui.type_text(id, &format!("{mark}.{name}"));
                }
            }
            steps.push(json!({ "check": "fields", "is": there, "mark": mark }));
            let typed = |texts: Texts| -> Texts {
                let typed = texts.into_iter().map(|(name, text)| match text.is_empty() {
                    true => (name.clone(), format!("{mark}.{name}")),
                    false => (name, text),
                });
                typed.collect()
            };
            before = Some((state.clone(), [typed(texts), typed(there)]));
        }
        parts.push((format!("seed {seed}"), steps));
    }
    // Neither all kept nor all made again.
    assert!(kept > 500 && lost > 100, "{kept} kept, {lost} new");
    // Each exception was met, and each case they are not to hide.
    assert!(seen.each().iter().all(|n| *n >= 10), "{seen:?}");
    let mut out = String::from("[\n");
    for (i, (name, steps)) in parts.iter().enumerate() {
        let steps: Vec<String> = steps.iter().map(|step| format!("    {step}")).collect();
        let end = if i + 1 < parts.len() { "," } else { "" };
        let steps = steps.join(",\n");
        let _ = writeln!(
            out,
            "  {{ \"name\": {}, \"do\": [\n{steps}] }}{end}",
            json!(name)
        );
    }
    out + "]\n"
}
