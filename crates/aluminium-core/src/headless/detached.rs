//! A guard for an app that has nothing to do with an ops client: its views
//! behave the same whether or not one exists.
//!
//! [`rust_views_ignore_an_ops_client`] runs the test binary it is called
//! from twice more, the second time with a client's composite in every
//! core, attached to nothing. Each run writes the batches every test's
//! headless drivers apply, and the two have to be the same.

use super::HeadlessUi;
use crate::protocol::Mutation;
use crate::runtime::tree::composite::lookup;
use crate::runtime::tree::{NodeId, Op};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// The directory to write the batches to, one file per test.
const TRACE_ENV: &str = "ALUMINIUM_HEADLESS_TRACE";
/// Set: every driver's core has a detached client composite.
const CLIENT_ENV: &str = "ALUMINIUM_HEADLESS_DETACHED_CLIENT";

/// Called for each new driver.
pub(super) fn attach(ui: &HeadlessUi) {
    if std::env::var_os(CLIENT_ENV).is_none() {
        return;
    }
    let kind = lookup("VStack").expect("a kind").kind.node_kind();
    let id = NodeId(NodeId::RESERVED - 1); // no test's own
    let made = ui.core().apply_ops(&[Op::CreateNode { id, kind }]);
    made.expect("a detached node");
}

/// Called for each batch a driver applies.
pub(super) fn record(batch: &[Mutation]) {
    let Some(dir) = std::env::var_os(TRACE_ENV) else {
        return;
    };
    let thread = std::thread::current();
    let Some(test) = thread.name().filter(|_| !batch.is_empty()) else {
        return;
    };
    let file = Path::new(&dir).join(test.replace("::", "."));
    let file = std::fs::File::options()
        .create(true)
        .append(true)
        .open(file);
    let mut file = std::io::BufWriter::new(file.expect("a trace file"));
    for mutation in batch {
        writeln!(file, "{mutation:?}").expect("a trace line");
    }
    writeln!(file, "--").expect("a trace line");
}

/// Runs this test binary's tests with and without a detached client, but for
/// those whose names contain one of `skip` (the caller itself among them),
/// and panics if any test does not send the same batches, or fails.
/// Returns how many tests sent any.
#[doc(hidden)]
pub fn rust_views_ignore_an_ops_client(skip: &[&str]) -> usize {
    let root = std::env::temp_dir().join(format!("aluminium-detached-{}", std::process::id()));
    let runs = ["without", "with"].map(|name| {
        let dir = root.join(name);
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
    std::fs::remove_dir_all(&root).ok();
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
    without.len()
}

fn traces(dir: &Path) -> BTreeMap<String, String> {
    let entries = std::fs::read_dir(dir).expect("the traces");
    entries
        .map(|entry| {
            let entry = entry.expect("a trace");
            let name = entry.file_name().to_string_lossy().into_owned();
            let trace = std::fs::read(entry.path()).expect("a trace");
            (name, settled(&String::from_utf8_lossy(&trace)))
        })
        .collect()
}

/// `trace` with each run of `PutRows`, and of `Destroy`, sorted: a table
/// sends those of several rows in the order of a hash map, another one each
/// time.
fn settled(trace: &str) -> String {
    let any_order = |line: &str| {
        let kinds = ["PutRows {", "Destroy {"];
        kinds.into_iter().find(|kind| line.starts_with(kind))
    };
    let mut lines: Vec<&str> = trace.lines().collect();
    for run in lines.chunk_by_mut(|a, b| any_order(a).is_some() && any_order(a) == any_order(b)) {
        run.sort_unstable();
    }
    lines.join("\n")
}
