//! A guard for an app that has nothing to do with an ops client: its views
//! behave the same whether or not one exists.
//!
//! [`rust_views_ignore_an_ops_client`] runs the test binary it is called
//! from twice more, the second time with a client's composite in every
//! core, attached to nothing. Each run writes the batches every test's
//! cores send, whoever applies them, and the two have to be the same. The
//! core itself writes them, so no test with a core is left out; one whose
//! core sends nothing proves nothing, and fails too. (What has no core has
//! no client either.)

use crate::protocol::{Mutation, RowId, WidgetId};
use crate::runtime::tree::composite::lookup;
use crate::runtime::tree::{NodeId, Op};
use crate::UiCore;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// The directory to write the batches to, one file per test.
const TRACE_ENV: &str = "ALUMINIUM_HEADLESS_TRACE";
/// Set: every driver's core has a detached client composite.
const CLIENT_ENV: &str = "ALUMINIUM_HEADLESS_DETACHED_CLIENT";
/// The file of a core on a thread that is no test's.
const NO_TEST: &str = "(a thread without a name)";

/// The file for the running test, if traces are being written.
fn trace_file() -> Option<BufWriter<File>> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    let dir = DIR.get_or_init(|| std::env::var_os(TRACE_ENV).map(PathBuf::from));
    let dir = dir.as_ref()?;
    let thread = std::thread::current();
    let test = thread.name().unwrap_or(NO_TEST).replace("::", ".");
    let file = File::options()
        .create(true)
        .append(true)
        .open(dir.join(test));
    Some(BufWriter::new(file.expect("a trace file")))
}

/// Called for each new core, in a build with debug assertions: the test has
/// a file from here on, empty until a batch is sent.
pub(crate) fn trace_core(core: &UiCore) {
    static CLIENT: OnceLock<bool> = OnceLock::new();
    trace_file();
    if !CLIENT.get_or_init(|| std::env::var_os(CLIENT_ENV).is_some()) {
        return;
    }
    let kind = lookup("VStack").expect("a kind").kind.node_kind();
    let id = NodeId(NodeId::RESERVED - 1); // no test's own
    let made = core.apply_ops(&[Op::CreateNode { id, kind }]);
    made.expect("a detached node");
}

/// Called for each batch a core sends, in a build with debug assertions.
pub(crate) fn trace_batch(batch: &[Mutation]) {
    if batch.is_empty() {
        return;
    }
    let Some(mut file) = trace_file() else {
        forget_midnights();
        return;
    };
    for mutation in settled(batch) {
        match mutation {
            Mutation::StartTimer { id, ms } if until_midnight(*ms) => {
                writeln!(file, "StartTimer {{ id: {id:?}, ms: until midnight }}")
            }
            _ => writeln!(file, "{mutation:?}"),
        }
        .expect("a trace line");
    }
    writeln!(file, "--").expect("a trace line");
}

thread_local! {
    /// The lengths of the timers until midnight that no trace has shown
    /// yet, one for each timer.
    static UNTIL_MIDNIGHT: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

/// A calendar starts a timer of `ms` that ends at midnight: the one timer
/// whose length depends on when it starts, so another each run.
pub(crate) fn note_until_midnight(ms: u64) {
    UNTIL_MIDNIGHT.with_borrow_mut(|all| all.push(ms));
}

/// Called when a core closes, in a build with debug assertions: a timer it
/// has not sent by now is never started.
pub(crate) fn forget_midnights() {
    let _ = UNTIL_MIDNIGHT.try_with(|all| all.take());
}

/// Whether a timer of `ms` was noted. That uses the note up: the next one
/// of this length is another timer.
fn until_midnight(ms: u64) -> bool {
    UNTIL_MIDNIGHT.with_borrow_mut(|all| {
        let noted = all.iter().position(|noted| *noted == ms);
        noted.map(|at| all.swap_remove(at)).is_some()
    })
}

/// `batch` in an order that is the same each time: a table sends the
/// `PutRows` and `Destroy`s of several rows in the order of a hash map. Two
/// writes to one row stay as they were sent.
fn settled(batch: &[Mutation]) -> Vec<&Mutation> {
    /// The kind of a mutation that may move, its widget and its rows.
    type Place = (u8, WidgetId, Vec<RowId>);
    fn place(m: &Mutation) -> Option<Place> {
        match m {
            Mutation::PutRows { id, rows } => {
                Some((0, *id, rows.iter().map(|row| row.id).collect()))
            }
            Mutation::Destroy { id } => Some((1, *id, Vec::new())),
            _ => None,
        }
    }
    /// Whether two writes share a row but not all of them: no sort by place
    /// would keep those in order, so their run stays as it is.
    fn overlap(run: &[(Option<Place>, &Mutation)]) -> bool {
        let mut writer = HashMap::new();
        run.iter().filter_map(|(place, _)| place.as_ref()).any(|p| {
            p.2.iter()
                .any(|row| *writer.entry((p.1, *row)).or_insert(&p.2) != &p.2)
        })
    }
    let mut placed: Vec<_> = batch.iter().map(|m| (place(m), m)).collect();
    let kind = |p: &Option<Place>| p.as_ref().map(|p| p.0);
    for run in placed.chunk_by_mut(|a, b| kind(&a.0) == kind(&b.0)) {
        if kind(&run[0].0).is_some() && !overlap(run) {
            run.sort_by(|a, b| a.0.cmp(&b.0));
        }
    }
    placed.into_iter().map(|(_, m)| m).collect()
}

/// The directory of the two runs' traces, up to hundreds of megabytes: it goes
/// with this, also when a run fails or its traces cannot be read.
struct Traces(std::path::PathBuf);

impl Drop for Traces {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs this test binary's tests with and without a detached client, but for
/// those whose names contain one of `skip` (the caller itself among them),
/// and panics if any test does not send the same batches, or fails, or has
/// a core that sends none and is not in `silent` (the exact list, in order,
/// with dots for `::`). Returns how many tests sent any: none without debug
/// assertions.
#[doc(hidden)]
pub fn rust_views_ignore_an_ops_client(skip: &[&str], silent: &[&str]) -> usize {
    let root = std::env::temp_dir().join(format!("aluminium-detached-{}", std::process::id()));
    let root = Traces(root);
    let runs = ["without", "with"].map(|name| {
        let dir = root.0.join(name);
        std::fs::create_dir_all(&dir).expect("a directory for the traces");
        let mut run = Command::new(std::env::current_exe().expect("this binary"));
        for name in skip {
            run.args(["--skip", name]);
        }
        run.env(TRACE_ENV, &dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        match name {
            "with" => run.env(CLIENT_ENV, "1"),
            _ => run.env_remove(CLIENT_ENV),
        };
        (name, dir, run.spawn().expect("the tests again"))
    });
    let [without, with] = runs.map(|(name, dir, run)| {
        let output = run.wait_with_output().expect("the tests again");
        let said = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(output.status.success(), "{name} a client:\n{said}");
        traces(&dir)
    });
    drop(root);
    let quiet = |(name, trace): (&String, &String)| trace.is_empty().then(|| name.clone());
    let quiet: Vec<String> = without.iter().filter_map(quiet).collect();
    assert_eq!(quiet, silent, "tests with a core that sends no batch");
    let mut differ = Vec::new();
    for name in without.keys().chain(with.keys()) {
        let (a, b) = (without.get(name), with.get(name));
        if a != b
            && !differ
                .iter()
                .any(|d: &String| d.starts_with(&format!("{name}:")))
        {
            let lines = |t: Option<&String>| -> Vec<String> {
                t.map(|t| t.lines().map(str::to_owned).collect())
                    .unwrap_or_default()
            };
            let (a, b) = (lines(a), lines(b));
            let at = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
            differ.push(format!(
                "{name}: line {at}\n  without: {:?}\n  with:    {:?}",
                a.get(at),
                b.get(at)
            ));
        }
    }
    assert!(
        differ.is_empty(),
        "{} tests differ:\n{}",
        differ.len(),
        differ.join("\n")
    );
    without.len() - silent.len()
}

fn traces(dir: &Path) -> BTreeMap<String, String> {
    let entries = std::fs::read_dir(dir).expect("the traces");
    entries
        .map(|entry| {
            let entry = entry.expect("a trace");
            let name = entry.file_name().to_string_lossy().into_owned();
            let trace = std::fs::read(entry.path()).expect("a trace");
            (name, String::from_utf8_lossy(&trace).into_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::TableRow;

    #[test]
    fn a_note_of_a_timer_until_midnight_is_for_that_timer() {
        note_until_midnight(52_200_000);
        note_until_midnight(52_200_000);
        let noted = [(); 3].map(|()| until_midnight(52_200_000));
        assert_eq!(noted, [true, true, false]);
        // One a core never sent goes with the core.
        let window = crate::Window::new("One", || crate::view::Text::new("text").into());
        let ui = crate::headless::HeadlessUi::new(crate::App::new().window(window));
        note_until_midnight(52_200_000);
        drop(ui);
        assert!(!until_midnight(52_200_000));
    }

    #[test]
    fn two_writes_to_one_row_keep_their_order() {
        let put = |rows: &[u64], height: f32| {
            let row = |id: &u64| TableRow::new(RowId(*id), 0, height, Vec::new());
            Mutation::PutRows {
                id: WidgetId(1),
                rows: rows.iter().map(row).collect(),
            }
        };
        let trace = |batch: &[Mutation]| format!("{:?}", settled(batch));
        let same = |a: Mutation, b: Mutation| trace(&[a.clone(), b.clone()]) == trace(&[b, a]);
        assert!(same(put(&[2], 1.0), put(&[1], 1.0)));
        assert!(!same(put(&[1], 1.0), put(&[1], 2.0)));
        assert!(!same(put(&[1, 2], 1.0), put(&[1], 2.0)));
    }
}
