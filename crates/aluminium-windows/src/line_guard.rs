//! Which half of the Win32 backend may use what (`win32/line.rs`): the shell
//! reaches the content through the trait `Content` alone, the content the
//! shell through `Shell`, but for what [`CROSSINGS`] names. The types keep the
//! first; this reads the source for both, on every host.

use std::path::Path;

/// The modules of the shell.
const SHELL: &[&str] = &[
    "alerts",
    "appearance",
    "appliance",
    "batch",
    "chrome",
    "command_bar",
    "command_bar_uia",
    "dialogs",
    "dispatch",
    "drawn_alert",
    "drawn_alert_uia",
    "drawn_menu",
    "drawn_menu_bar",
    "drawn_menu_bar_uia",
    "drawn_menu_uia",
    "environment",
    "focus",
    "keyboard",
    "lifecycle",
    "menus",
    "mod",
    "notices",
    "procs",
    "services",
    "tray",
];

/// What both use, and neither owns.
const FLOOR: &[&str] = &[
    "annotate",
    "buffer",
    "capture",
    "cell_places",
    "cell_rows",
    "clipboard",
    "comctl",
    "cues",
    "draw",
    "fonts",
    "input_method",
    "kit",
    "line",
    "locale",
    "metrics",
    "modals",
    "outside_text",
    "palette",
    "pan",
    "placeholder",
    "state",
    "text",
    "typed",
    "ui_thread",
    "util",
    "window",
];

/// What the content uses of the shell's modules all the same: the wrapping of
/// every window procedure, and the height that the strips take.
const CROSSINGS: &[(&str, &str)] = &[
    ("command_bar", "content_top_px"),
    ("procs", "class_proc"),
    ("procs", "guarded"),
    ("procs", "panicked"),
];

/// The parts of `Shared` that the content may use: the core and what both draw
/// with. `state` is its own half, which has the same name.
const SHARED: &[&str] = &["state", "core", "kit"];

/// The functions of `content.rs` that look at the shell's half of the state:
/// whether it is in use, and what the tests and the driver ask. `deref` lends
/// `Shared`, whose `state` the content's own hides.
const SHELLS_HALF: &[&str] = &[
    "try_state",
    "try_state_mut",
    "shell_state",
    "shell_state_mut",
    "changing",
    "deref",
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Side {
    Shell,
    Floor,
    Content,
}

/// The side of module `name`. One that no list names is the content's.
fn side(name: &str) -> Side {
    match name {
        _ if SHELL.contains(&name) => Side::Shell,
        _ if FLOOR.contains(&name) => Side::Floor,
        _ => Side::Content,
    }
}

/// The names and signs of `source`, without its comments. `::` is one sign.
fn tokens(source: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for line in source.lines() {
        let line = line.split("//").next().unwrap_or("");
        let mut rest = line.trim_start();
        while let Some(first) = rest.chars().next() {
            let word = |c: char| c.is_alphanumeric() || c == '_';
            let len = match first {
                c if word(c) => rest.find(|c| !word(c)).unwrap_or(rest.len()),
                _ if rest.starts_with("::") => 2,
                c => c.len_utf8(),
            };
            all.push(rest[..len].to_string());
            rest = rest[len..].trim_start();
        }
    }
    all
}

/// What `tokens` use of the modules in `names`: the module, and the item where
/// one is named with it.
fn uses(tokens: &[String], names: &[&str]) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let at = |i: usize| tokens.get(i).map_or("", String::as_str);
    let mut i = 0;
    while i < tokens.len() {
        let named = names.contains(&at(i));
        if named && at(i + 1) == "::" && at(i + 2) == "{" {
            // `use super::module::{one, other as another}`.
            let mut j = i + 3;
            while !matches!(at(j), "}" | "") {
                if at(j) != "," {
                    found.push((at(i).into(), at(j).into()));
                    while !matches!(at(j), "," | "}" | "") {
                        j += 1;
                    }
                } else {
                    j += 1;
                }
            }
        } else if named && at(i + 1) == "::" {
            found.push((at(i).into(), at(i + 2).into()));
        } else if named && i > 1 && at(i - 1) == "::" && at(i - 2) == "super" {
            // `use super::module`.
            found.push((at(i).into(), String::new()));
        } else if at(i) == "super" && at(i + 1) == "::" && at(i + 2) == "{" {
            // `use super::{module, module::item}`: the first of them.
            let (mut j, mut depth) = (i + 3, 1);
            while depth > 0 && j < tokens.len() {
                match at(j) {
                    "{" => depth += 1,
                    "}" => depth -= 1,
                    name if depth == 1
                        && names.contains(&name)
                        && matches!(at(j + 1), "," | "}") =>
                    {
                        found.push((name.into(), String::new()))
                    }
                    _ => {}
                }
                j += 1;
            }
        }
        i += 1;
    }
    found
}

/// The fields of `Shared`, as `state.rs` lists them.
fn fields_of_shared(state: &[String]) -> Vec<String> {
    let start = state
        .windows(3)
        .position(|w| w[0] == "struct" && w[1] == "Shared" && w[2] == "{")
        .expect("struct Shared");
    let mut fields = Vec::new();
    for w in state[start..].windows(6) {
        if w[0] == "}" {
            break;
        }
        if w[..4] == ["pub", "(", "super", ")"] && w[5] == ":" {
            fields.push(w[4].clone());
        }
    }
    fields
}

/// What in module `name` crosses the line.
fn crossings(name: &str, tokens: &[String], modules: &[String], fields: &[String]) -> Vec<String> {
    let of = |wanted: Side| -> Vec<&str> {
        let all = modules.iter().map(String::as_str);
        all.filter(|m| side(m) == wanted).collect()
    };
    let mut found = Vec::new();
    match side(name) {
        Side::Floor => {}
        Side::Shell => {
            for (module, item) in uses(tokens, &of(Side::Content)) {
                // `run` names the content that its session starts with, and
                // the tests ask for the capabilities without a session.
                let named = matches!(
                    (name, &*module, &*item),
                    ("mod", "content", "Win32Content") | ("mod", "web_view", "runtime_available")
                );
                if !named {
                    found.push(format!("{name} uses {module}::{item}"));
                }
            }
            for w in tokens.windows(4) {
                // `shared.content.borrow_mut()` is where the trait is kept.
                let kept = w[3] == "borrow_mut" || w[3] == "borrow";
                if w[0] == "." && w[1] == "content" && w[2] == "." && !kept {
                    found.push(format!("{name} looks into the content's state"));
                }
            }
        }
        Side::Content => {
            for (module, item) in uses(tokens, &of(Side::Shell)) {
                if !CROSSINGS.contains(&(&*module, &*item)) {
                    found.push(format!("{name} uses {module}::{item}"));
                }
            }
            for w in tokens.windows(3) {
                let shared = matches!(&*w[0], "shared" | "self") && w[1] == ".";
                if shared && fields.contains(&w[2]) && !SHARED.contains(&&*w[2]) {
                    found.push(format!("{name} uses Shared::{}", w[2]));
                }
            }
            let mut function = "";
            for w in tokens.windows(5) {
                if w[0] == "fn" {
                    function = &w[1];
                }
                // `shell.shared` but for its core and its kit; the same half
                // through a reference to `Shared`; or through a helper.
                let to_shared = w[..3] == ["shell", ".", "shared"]
                    && !(w[3] == "." && matches!(&*w[4], "core" | "kit"));
                let lent = w[1..] == ["(", ")", ".", "state"];
                let lent = lent && matches!(&*w[0], "as_ref" | "deref");
                let asks = w[1].starts_with("shell_state") && w[0] != "fn";
                let names = w[1] == "Shared" && name != "content";
                let helps = name == "content" && SHELLS_HALF.contains(&function);
                if (to_shared || lent || asks || names) && !helps {
                    found.push(format!("{name}, {function}: reaches the shell's half"));
                }
            }
        }
    }
    found
}

/// The modules of the backend with their source, tests and test drivers left
/// out. A file in a directory counts as the directory's.
fn modules(dir: &Path, within: Option<&str>, all: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).expect("the source") {
        let path = entry.expect("an entry").path();
        let stem = path.file_stem().expect("a name").to_string_lossy();
        if stem.contains("test") || stem.contains("driver") || stem == "fiber" {
            continue;
        }
        if path.is_dir() {
            modules(&path, Some(within.unwrap_or(&stem)), all);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let source = std::fs::read_to_string(&path).expect("a source file");
            all.push((within.unwrap_or(&stem).to_string(), source));
        }
    }
}

#[test]
fn each_half_keeps_to_its_side_of_the_line() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/win32");
    let mut all = Vec::new();
    modules(&root, None, &mut all);
    let names: Vec<String> = all.iter().map(|(name, _)| name.clone()).collect();
    for listed in SHELL.iter().chain(FLOOR) {
        let there = names.iter().any(|name| name == listed);
        assert!(there, "no module {listed}: take it off the list");
    }
    let state = &all.iter().find(|(name, _)| name == "state").unwrap().1;
    let fields = fields_of_shared(&tokens(state));
    assert!(
        fields.iter().any(|f| f == "menus") && fields.len() > 20,
        "{fields:?}"
    );
    let found: Vec<String> = all
        .iter()
        .flat_map(|(name, source)| crossings(name, &tokens(source), &names, &fields))
        .collect();
    assert!(
        found.is_empty(),
        "over the line (win32/line.rs): {found:#?}"
    );
}

/// A content of another crate is called by its toolkit from inside that one's
/// code, where the app must not be: it can queue, and not tell. So the
/// compiler keeps it, as long as these are not `pub`.
#[test]
fn another_crate_cannot_tell_the_core_at_once() {
    let line = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/win32/line.rs");
    let line = tokens(&std::fs::read_to_string(line).expect("the source"));
    for tells in ["deliver_now", "deliver_queued", "menu_asked_now"] {
        let at = line.iter().position(|t| t == tells).expect(tells);
        let before = line[..at].join(" ");
        assert!(before.ends_with("pub ( super ) fn"), "{tells} is public");
    }
}

#[test]
fn a_crossing_is_found_however_it_is_written() {
    let names = ["menus", "procs", "content", "table"].map(String::from);
    let fields = ["state", "quit"].map(String::from);
    let of = |name: &str, source: &str| crossings(name, &tokens(source), &names, &fields);
    for crossing in [
        "use super::menus;",
        "use super::{state, menus};",
        "use super::menus::bounds;",
        "use super::{state::State, menus::{bounds, other}};",
        "super::menus::close(shared);",
        "use super::procs::{guarded, wake_loop};",
        "if shared.quit.get() {}",
        "shared\n    .quit",
        "fn paint() { shared.shell.shared.state.borrow_mut(); }",
        "fn try_state() { shared.shell.shared.state.borrow(); }",
        "let st = shared.shell_state();",
        "let shell = shared.shell.shared.clone(); shell.state.borrow();",
        "shared.as_ref().state.borrow();",
        "fn paint(shared: &Shared) {}",
    ] {
        assert!(!of("table", crossing).is_empty(), "{crossing}");
    }
    for fine in [
        "use super::procs::{guarded, panicked as p};",
        "// super::menus::close(shared)",
        "shared.state.borrow(); shared.shell.quit();",
        "let kit = &shell.shared.kit;",
        "use super::content::Win32Content;",
    ] {
        assert_eq!(of("table", fine), Vec::<String>::new(), "{fine}");
    }
    for crossing in [
        "use super::table;",
        "st.content.widgets.len()",
        "use super::content::Win32Content;",
    ] {
        assert!(!of("menus", crossing).is_empty(), "{crossing}");
    }
    assert!(of("menus", "shared.content().tick(); content.tick()").is_empty());
    let half = "self.shell.shared.state.borrow() }";
    assert!(of("content", &format!("fn try_state() {{ {half}")).is_empty());
    assert!(!of("content", &format!("fn place() {{ {half}")).is_empty());
}
