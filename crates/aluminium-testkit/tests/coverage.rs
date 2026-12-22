//! The conformance scenarios exercise every `Prop`, `Event` and `Mutation`
//! variant.
//!
//! The variants are enumerated from the source of
//! `aluminium-core/src/protocol.rs` (the enums are `#[non_exhaustive]`, so
//! no match outside the core can list them, and the source is included at
//! compile time, so a new variant rebuilds and re-runs this test). The
//! scenarios run on the [`RecordingTarget`], which records every prop the
//! core sends (in `Create` and `SetProp`) and every event delivered to it.
//! A variant that no scenario produces fails the test unless
//! `tests/conformance/uncovered.txt` exempts it with a reason; an
//! exemption for a variant that is covered, or that does not exist, fails
//! too.

use aluminium_testkit::conformance::scenarios;
use aluminium_testkit::{run, Coverage, RecordingTarget, Step};
use std::collections::BTreeMap;

const PROTOCOL: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../aluminium-core/src/protocol.rs"
));

const UNCOVERED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/conformance/uncovered.txt"
));

/// The variant names of `pub enum <name>` in `source`, in order.
fn variants(source: &str, name: &str) -> Vec<String> {
    let header = format!("pub enum {name} {{");
    let mut lines = source.lines().skip_while(|l| l.trim() != header);
    assert!(lines.next().is_some(), "no `{header}` in protocol.rs");
    let mut depth = 1i32;
    let mut out = Vec::new();
    for line in lines {
        let code = line.split("//").next().unwrap_or("").trim();
        if depth == 1 && code.starts_with(|c: char| c.is_ascii_uppercase()) {
            out.push(
                code.chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect(),
            );
        }
        for c in code.chars() {
            match c {
                '{' | '(' | '[' => depth += 1,
                '}' | ')' | ']' => depth -= 1,
                _ => {}
            }
        }
        if depth == 0 {
            return out;
        }
    }
    panic!("`{header}` is not closed");
}

/// `Enum::Variant: reason` lines.
fn exemptions(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (name, reason) = line
            .split_once(": ")
            .unwrap_or_else(|| panic!("uncovered.txt: expected `Enum::Variant: reason`: {line:?}"));
        assert!(
            !reason.trim().is_empty(),
            "uncovered.txt: {name} needs a reason"
        );
        assert!(
            out.insert(name.trim().to_string(), reason.trim().to_string())
                .is_none(),
            "uncovered.txt: {name} listed twice"
        );
    }
    out
}

/// What the scenarios produce, run on the recorder.
fn scenario_coverage() -> Coverage {
    let mut total = Coverage::default();
    for scenario in scenarios() {
        // The recorder has no accessibility dump; those steps change
        // nothing.
        let mut steps = scenario.clone();
        steps.steps.retain(|s| !matches!(s, Step::A11y { .. }));
        let mut recorder = RecordingTarget::for_scenario(&scenario);
        let result = run(&steps, &mut recorder);
        // The recorder models no table rows (it never reports rows in view,
        // so none are built): the table scenarios (`conformance/tables.rs`)
        // run as far as it can follow them, keeping what the mount and the
        // steps before produced. Every other scenario runs to its end.
        if !scenario.name.starts_with("table-") {
            result.unwrap_or_else(|e| panic!("{e}"));
        }
        total.extend(recorder.coverage());
    }
    total
}

/// Every problem: variants neither covered nor exempt, stale exemptions,
/// and covered names that are not variants.
fn problems(source: &str, coverage: &Coverage, exempt: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    for (enum_name, seen) in [
        ("Prop", &coverage.props),
        ("Event", &coverage.events),
        ("Mutation", &coverage.mutations),
    ] {
        let all = variants(source, enum_name);
        for variant in &all {
            let key = format!("{enum_name}::{variant}");
            match (seen.contains(variant), exempt.get(&key)) {
                (false, None) => out.push(format!(
                    "{key} is produced by no conformance scenario: add one to \
                     aluminium-testkit/src/conformance.rs (or exempt it, with a reason, in \
                     tests/conformance/uncovered.txt)"
                )),
                (true, Some(_)) => out.push(format!(
                    "{key} is covered now: remove it from tests/conformance/uncovered.txt"
                )),
                _ => {}
            }
        }
        for name in seen {
            if !all.contains(name) {
                out.push(format!(
                    "recorded {enum_name}::{name}, which protocol.rs does not declare"
                ));
            }
        }
    }
    for key in exempt.keys() {
        let known = key
            .split_once("::")
            .is_some_and(|(e, v)| variants(source, e).iter().any(|x| x == v));
        if !known {
            out.push(format!(
                "uncovered.txt exempts {key}, which is not a Prop, Event or Mutation variant"
            ));
        }
    }
    out
}

#[test]
fn the_variant_parser_reads_protocol_rs() {
    let props = variants(PROTOCOL, "Prop");
    for v in [
        "Text",
        "Range",
        "TextColor",
        "AccessibilityLabel",
        "Hidden",
        "Selectable",
    ] {
        assert!(
            props.iter().any(|p| p == v),
            "Prop::{v} not found in {props:?}"
        );
    }
    let events = variants(PROTOCOL, "Event");
    for v in [
        "WindowResized",
        "Clicked",
        "TextEdited",
        "KeyDown",
        "WindowScaleChanged",
    ] {
        assert!(
            events.iter().any(|e| e == v),
            "Event::{v} not found in {events:?}"
        );
    }
    // Fields of struct variants are not variants.
    assert!(!props.iter().any(|p| p == "min" || p == "max"));
    assert!(!events.iter().any(|e| e == "window" || e == "id"));
}

#[test]
fn every_prop_event_and_mutation_variant_has_a_scenario() {
    let problems = problems(PROTOCOL, &scenario_coverage(), &exemptions(UNCOVERED));
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

/// The check itself: a variant added to the protocol with no scenario
/// fails it.
#[test]
fn a_new_variant_without_a_scenario_fails() {
    let coverage = scenario_coverage();
    let exempt = exemptions(UNCOVERED);
    // Windows checkouts may have CRLF line endings.
    let protocol = PROTOCOL.replace("\r\n", "\n");
    for (enum_name, anchor) in [
        ("Prop", "pub enum Prop {\n"),
        ("Event", "pub enum Event {\n"),
        ("Mutation", "pub enum Mutation {\n"),
    ] {
        let source = protocol.replacen(
            anchor,
            &format!("{anchor}    /// A variant no scenario knows.\n    Unscripted(bool),\n"),
            1,
        );
        assert_ne!(source, protocol);
        let problems = problems(&source, &coverage, &exempt);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].starts_with(&format!(
                "{enum_name}::Unscripted is produced by no conformance scenario"
            )),
            "{}",
            problems[0]
        );
    }
}

/// `Mutation::SetWindowBackground` has a scenario of its own rather than
/// resting on an example app that happens to use a kit (WS-9 Phase D).
#[test]
fn the_window_background_scenario_sends_set_window_background() {
    let scenario = scenarios()
        .into_iter()
        .find(|s| s.name == "window-background")
        .expect("a window-background scenario");
    let mut recorder = RecordingTarget::new(scenario.app());
    run(&scenario, &mut recorder).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        recorder
            .coverage()
            .mutations
            .contains("SetWindowBackground"),
        "the scenario's kit window sends no SetWindowBackground"
    );
}
