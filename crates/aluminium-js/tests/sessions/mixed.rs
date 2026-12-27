//! Random forms, stacks and keyed lists, and what the core's builders keep of
//! them from one to the next: the script of the session `mixed`. Whether that
//! is right as far as keys go is told by a model of the rule (`model.rs`),
//! which knows nothing of the matching.

use aluminium_core::components::content::{Field, Form, LabeledContent, NavigableRow, Section};
use aluminium_core::components::layout::{ControlSizeScope, VStack};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::prelude::*;
use aluminium_core::WidgetKind;
use serde_json::{json, Map, Value};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::rc::Rc;

#[path = "model.rs"]
mod model;

const SEEDS: u64 = 80;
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
    /// The scopes around it, outermost first. In a list whose rows are in
    /// scopes the second is one of a control size, which TypeScript has a
    /// node for, so it does not come and go.
    scopes: [Option<Around>; 3],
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
        let list = [List::Form, List::Form, List::Stack, List::Keyed][rng.below(4)];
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
            true => [
                self.scope(rng, false),
                self.scope(rng, true),
                self.scope(rng, false),
            ],
            false => [None, None, None],
        };
        Item {
            scopes,
            kind,
            id: format!("f{}", self.next),
            label: rng.name(),
            key,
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

    /// Another key on a row or on a scope around it, a key less, or a scope
    /// more or less.
    fn change_keys(&mut self, rng: &mut Rng, part: usize, row: usize) {
        let at = rng.below(if self.scoped { 4 } else { 1 });
        let key = self.key(rng);
        let theme = self.scope(rng, false);
        let row = &mut self.parts[part].rows[row];
        match at {
            0 => row.key = key,
            2 => row.scopes[1].as_mut().expect("always one").key = key,
            _ => row.scopes[at - 1] = theme,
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
            match rng.below(6) {
                5 if count > 0 => {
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
                let id = |row: &Item| row.id.clone();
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

impl Item {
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
        let row = (list == List::Keyed).then(|| self.id.clone());
        model::Row {
            path: row.into_iter().chain(keys.flatten().cloned()).collect(),
            kind: format!("{:?}", self.kind),
            field: matches!(
                self.kind,
                Kind::Field | Kind::Content | Kind::Input | Kind::Box
            )
            .then(|| self.id.clone()),
        }
    }

    fn add_to(section: Section, item: &Item) -> Section {
        let (id, label) = (item.id.clone(), item.label.clone());
        macro_rules! keyed {
            ($row:expr) => {
                match &item.key {
                    Some(key) => $row.key(key),
                    None => $row,
                }
            };
        }
        match item.kind {
            Kind::Field => section.field(keyed!(Field::new(label, move || input(&id)))),
            Kind::Content => {
                section.content(keyed!(LabeledContent::new(label, move || input(&id))))
            }
            _ => section.row(keyed!(NavigableRow::new(label, || {}))),
        }
    }
}

/// `mixed.json`: every state of every seed, and what is in each field then.
pub fn script() -> String {
    let mut parts = Vec::new();
    let (mut kept, mut lost) = (0, 0);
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
        let mut before: Option<(State, BTreeMap<String, String>)> = None;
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
            let texts: BTreeMap<String, String> = texts.collect();
            if let Some((old, old_texts)) = before.take() {
                let same = old.list == state.list;
                let told = model::check(&old.model(), old_texts, &state.model(), &texts, same);
                told.unwrap_or_else(|e| panic!("seed {seed}, turn {turn}: {e}"));
            }
            let mark = format!("s{turn}");
            let typed = texts.into_iter().map(|(name, text)| match text.is_empty() {
                true => (name.clone(), format!("{mark}.{name}")),
                false => (name, text),
            });
            before = Some((state.clone(), typed.collect()));
            let mut fields = Map::new();
            for (id, name, text) in inputs {
                match text.is_empty() {
                    true => lost += 1,
                    false => kept += 1,
                }
                if text.is_empty() {
                    ui.type_text(id, &format!("{mark}.{name}"));
                }
                fields.insert(name, json!(text));
            }
            steps.push(json!({ "check": "fields", "is": fields, "mark": mark }));
        }
        parts.push((format!("seed {seed}"), steps));
    }
    // Neither all kept nor all made again.
    assert!(kept > 500 && lost > 100, "{kept} kept, {lost} new");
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
