//! Random forms and stacks, and what the core's builders keep of them from
//! one to the next: the script of the session `mixed`.

use aluminium_core::components::content::{Field, Form, LabeledContent, NavigableRow, Section};
use aluminium_core::components::layout::VStack;
use aluminium_core::headless::HeadlessUi;
use aluminium_core::prelude::*;
use aluminium_core::WidgetKind;
use serde_json::{json, Map, Value};
use std::cell::Cell;
use std::fmt::Write;
use std::rc::Rc;

const SEEDS: u64 = 60;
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
    form: bool,
    parts: Vec<Part>,
    /// The number of the next row or section, for its id and its key.
    next: usize,
}

impl State {
    fn random(rng: &mut Rng) -> State {
        let mut state = State {
            form: rng.below(3) > 0,
            parts: Vec::new(),
            next: 0,
        };
        for _ in 0..if state.form { 1 + rng.below(3) } else { 1 } {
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
        let kind = match self.form {
            true => IN_FORMS[rng.below(IN_FORMS.len())],
            false => IN_STACKS[rng.below(IN_STACKS.len())],
        };
        Item {
            kind,
            id: format!("f{}", self.next),
            label: rng.name(),
            key,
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
        if self.form && rng.below(5) == 0 {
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
        if self.form && rng.below(3) == 0 {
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
            match rng.below(5) {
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
            let value = json!({ "kind": kind, "id": row.id, "label": row.label });
            with_key(value, &row.key)
        };
        let part = |part: &Part| {
            let rows: Vec<Value> = part.rows.iter().map(row).collect();
            with_key(json!({ "title": part.title, "rows": rows }), &part.key)
        };
        let parts: Vec<Value> = self.parts.iter().map(part).collect();
        let list = if self.form { "form" } else { "stack" };
        json!({ "seed": seed, "list": list, "relabel": relabel, "parts": parts })
    }

    fn view(&self) -> View {
        if !self.form {
            let rows = self.parts.iter().flat_map(|part| &part.rows);
            return VStack::new().children(rows.map(Item::view)).into();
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
        match &self.key {
            Some(key) => view.key(key),
            None => view,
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
            let mark = format!("s{turn}");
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
