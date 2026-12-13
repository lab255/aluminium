//! The HTML diff report: one row per scene with its outcome, the
//! baseline, the capture and the difference mask, uploaded by CI as an
//! artifact on every run.
//!
//! Under each scene is the structured review of `DESIGN_SYSTEM.md` §9.3:
//! the ten [`RUBRIC`] criteria, each scored 0, 1 or 2 against the
//! platform's reference app, the pass rule ([`passes`]: 16 of 20 and no
//! zero), and finding rows of location, criterion and concrete fix. The
//! same checklist is written as `review.md` beside `index.html`, a stub
//! the reviewing agent fills in and posts as its findings.

use super::{Outcome, SceneResult, Tolerance};
use std::fmt::Write as _;
use std::path::Path;

/// The ten criteria of the structured visual review
/// (`DESIGN_SYSTEM.md` §9.3): a short name and what it asks.
pub const RUBRIC: [(&str, &str); 10] = [
    (
        "Spacing rhythm",
        "gaps come from one scale and group related things",
    ),
    ("Alignment", "edges and baselines line up"),
    (
        "Hierarchy",
        "one clear title; secondary text is visibly secondary",
    ),
    (
        "Grouping",
        "related controls are contained; unrelated ones are separated",
    ),
    (
        "Chrome",
        "title bar, toolbar and sidebar look and behave like the platform's",
    ),
    (
        "States",
        "hover, pressed, focused, disabled, selected and error are all present and distinct",
    ),
    ("Dark mode and contrast", "nothing is lost or glaring"),
    (
        "Resizing",
        "minimum size, a large window and compact width all hold together",
    ),
    ("Empty, loading and error states", "they are designed"),
    (
        "Idiom fidelity",
        "placed next to the reference app, nothing looks foreign",
    ),
];

/// The score a scene needs, out of 20 (`DESIGN_SYSTEM.md` §9.3).
pub const PASS_SCORE: u32 = 16;

/// The pass rule, as the report states it.
pub const PASS_RULE: &str = "A scene passes at 16 of 20 with no criterion at zero.";

/// Whether a scene with these scores (each 0 to 2, one per [`RUBRIC`]
/// criterion) passes the review: at least [`PASS_SCORE`] in total and
/// no zero.
pub fn passes(scores: &[u8; 10]) -> bool {
    let total: u32 = scores.iter().map(|&s| u32::from(s.min(2))).sum();
    total >= PASS_SCORE && scores.iter().all(|&s| s > 0)
}

/// The review checklist for one scene, as HTML: a score field (0, 1, 2)
/// per criterion, the running total and verdict, and finding rows.
fn rubric_html(scene: &str) -> String {
    let id = escape(scene);
    let mut rows = String::new();
    for (i, (name, what)) in RUBRIC.iter().enumerate() {
        let n = i + 1;
        let radios: String = (0..=2)
            .map(|v| {
                format!(
                    "<label><input type=\"radio\" name=\"{id}/{n}\" value=\"{v}\" \
                     data-scene=\"{id}\"> {v}</label> "
                )
            })
            .collect();
        let _ = write!(
            rows,
            "<tr class=\"criterion\"><td>{n}</td><td><b>{}</b>: {}</td><td>{radios}</td></tr>",
            escape(name),
            escape(what)
        );
    }
    let finding = "<tr><td contenteditable></td><td contenteditable></td>\
                   <td contenteditable></td></tr>"
        .repeat(3);
    format!(
        "<details class=\"rubric\" open><summary>Review ({}): \
         <span class=\"total\" data-scene=\"{id}\">0 of 20 scored, not yet reviewed</span></summary>\
         <table><tr><th>#</th><th>Criterion</th><th>Score</th></tr>{rows}</table>\
         <p>Findings (location, criterion, concrete fix):</p>\
         <table class=\"findings\"><tr><th>Location</th><th>Criterion</th><th>Fix</th></tr>\
         {finding}</table></details>",
        escape(PASS_RULE)
    )
}

/// The `review.md` stub: per scene, the ten criteria with a blank score,
/// the total and verdict, and an empty findings table.
pub fn review_stub(title: &str, results: &[SceneResult]) -> String {
    let mut out = format!(
        "# Review: {title}\n\n\
         Structured visual review (`DESIGN_SYSTEM.md` §9.3). For each scene, score \
         every criterion 0, 1 or 2 against the platform's reference app, replacing \
         `_`. {PASS_RULE} Write each finding as a location, the criterion's number \
         and a concrete fix. The images are in `index.html` beside this file.\n"
    );
    for r in results {
        let _ = write!(
            out,
            "\n## {}\n\nOutcome: {}\n\n| # | Criterion | Score |\n|---|---|---|\n",
            r.capture.name,
            r.outcome.label()
        );
        for (i, (name, what)) in RUBRIC.iter().enumerate() {
            let _ = writeln!(out, "| {} | {name}: {what} | _ |", i + 1);
        }
        out.push_str(
            "\nTotal: _ of 20. Verdict: _ (pass, or fail)\n\n\
             | Location | Criterion | Fix |\n|---|---|---|\n| | | |\n",
        );
    }
    out
}

/// Totals each scene's scores as they are picked, and says whether it
/// passes ([`passes`], in the browser).
const SCRIPT: &str = "<script>\
document.addEventListener('change', e => {\
  const scene = e.target.dataset.scene; if (!scene) return;\
  const picked = [...document.querySelectorAll('input[type=radio]:checked')]\
    .filter(i => i.dataset.scene === scene).map(i => +i.value);\
  const total = picked.reduce((a, b) => a + b, 0);\
  const verdict = picked.length < 10 ? 'incomplete'\
    : (total >= 16 && !picked.includes(0) ? 'PASS' : 'FAIL');\
  for (const t of document.querySelectorAll('.total'))\
    if (t.dataset.scene === scene)\
      t.textContent = `${total} of 20, ${picked.length} of 10 scored: ${verdict}`;\
});\
</script>";

/// Write `index.html`, `review.md` and each scene's images into `dir`.
/// Returns the report's path.
pub fn write(
    dir: &Path,
    title: &str,
    tolerance: &Tolerance,
    results: &[SceneResult],
) -> Result<std::path::PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut rows = String::new();
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for r in results {
        *counts.entry(r.outcome.label()).or_default() += 1;
        let name = &r.capture.name;
        let mut cells = Vec::new();
        for (kind, image) in [
            ("baseline", r.baseline.as_ref()),
            ("actual", r.capture.image.as_ref()),
            (
                "diff",
                match &r.outcome {
                    Outcome::Pixels(d) => d.mask.as_ref(),
                    _ => None,
                },
            ),
        ] {
            match image {
                Some(image) => {
                    let file = format!("{name}.{kind}.png");
                    image.save(&dir.join(&file))?;
                    cells.push(format!(
                        "<td><a href=\"{file}\"><img src=\"{file}\" alt=\"{kind}\" \
                         style=\"max-width:360px\"></a><br><small>{}x{} @{}x</small></td>",
                        image.width, image.height, image.scale
                    ));
                }
                None => cells.push("<td>—</td>".into()),
            }
        }
        let layout_file = format!("{name}.layout.txt");
        std::fs::write(dir.join(&layout_file), &r.capture.layout)
            .map_err(|e| format!("{layout_file}: {e}"))?;
        let class = if r.outcome.failed() { "fail" } else { "ok" };
        let source = |image: Option<&super::Image>| {
            image
                .and_then(|i| i.source.as_deref())
                .unwrap_or("not recorded")
                .to_string()
        };
        let pixels_from = if r.capture.image.is_some() || r.baseline.is_some() {
            format!(
                "<p><small>Pixels from: capture {}; baseline {}</small></p>",
                escape(&source(r.capture.image.as_ref())),
                escape(&source(r.baseline.as_ref()))
            )
        } else {
            String::new()
        };
        let _ = writeln!(
            rows,
            "<tr class=\"{class}\"><th>{}<br><a href=\"{layout_file}\">layout</a></th>\
             <td>{}<pre>{}</pre>{pixels_from}</td>{}</tr>\n\
             <tr><td></td><td colspan=\"4\">{}</td></tr>",
            escape(name),
            escape(r.outcome.label()),
            escape(&r.outcome.detail()),
            cells.join(""),
            rubric_html(name)
        );
    }
    let summary: Vec<String> = counts.iter().map(|(k, v)| format!("{v} {k}")).collect();
    let html = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>{title}</title>\n\
         <style>body{{font:14px system-ui;margin:24px}}table{{border-collapse:collapse}}\
         td,th{{border:1px solid #ccc;padding:6px;vertical-align:top;text-align:left}}\
         tr.fail th{{background:#fdd}}tr.ok th{{background:#efe}}pre{{white-space:pre-wrap;max-width:420px}}</style>\n\
         <h1>{title}</h1>\n<p>{}. Report-only in wave 3 (decision D6). Tolerance: a pixel differs above \
         ΔE2000 {}; anti-aliased pixels ignored: {}; a scene fails above {}% of pixels or a connected \
         region over {} device pixels. The layout must match before pixels are compared.</p>\n\
         <p>Review each scene with the rubric of DESIGN_SYSTEM.md §9.3 under it: score every \
         criterion 0, 1 or 2 against the platform's reference app. {} Findings are a location, \
         the criterion and a concrete fix. The same checklist, to fill in and post, is \
         <a href=\"review.md\">review.md</a>.</p>\n\
         <table><tr><th>Scene</th><th>Outcome</th><th>Baseline</th><th>Capture</th><th>Difference</th></tr>\n{rows}</table>\n{SCRIPT}\n",
        summary.join(", "),
        tolerance.delta_e,
        tolerance.ignore_antialiasing,
        tolerance.max_fraction * 100.0,
        tolerance.max_region,
        escape(PASS_RULE),
        title = escape(title),
    );
    let review = dir.join("review.md");
    std::fs::write(&review, review_stub(title, results))
        .map_err(|e| format!("{}: {e}", review.display()))?;
    let path = dir.join("index.html");
    std::fs::write(&path, html).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual::{Capture, Image};

    fn result(name: &str, outcome: Outcome) -> SceneResult {
        let mut image = Image::filled(4, 4, [255, 255, 255, 255]);
        image.fill_rect(0, 0, 2, 4, [0, 0, 0, 255]);
        image.source = Some(crate::visual::capture::DRIVER.into());
        SceneResult {
            capture: Capture {
                name: name.into(),
                layout: "window 1 \"w\" 4x4\n  Label #1 [0,0 4x4]\n".into(),
                image: Some(image),
                no_image: None,
            },
            baseline: None,
            outcome,
        }
    }

    #[test]
    fn the_report_has_the_rubric_for_every_scene() {
        let dir = std::env::temp_dir().join(format!("alu-report-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let results = [
            result("counter.light", Outcome::New),
            result("counter.dark", Outcome::Pass),
        ];
        let path = write(
            &dir,
            "Visual snapshots: test",
            &Tolerance::default(),
            &results,
        )
        .unwrap();
        let html = std::fs::read_to_string(path).unwrap();
        let review = std::fs::read_to_string(dir.join("review.md")).unwrap();
        assert!(html.contains(PASS_RULE) && review.contains(PASS_RULE));
        for scene in ["counter.light", "counter.dark"] {
            // Ten score fields of three values each, per scene.
            for n in 1..=10 {
                for v in 0..=2 {
                    let field = format!("name=\"{scene}/{n}\" value=\"{v}\"");
                    assert!(html.contains(&field), "{field}");
                }
            }
            assert!(html.contains(&format!("class=\"total\" data-scene=\"{scene}\"")));
            // The stub's section: each criterion with a blank score.
            let section = review
                .split(&format!("## {scene}\n"))
                .nth(1)
                .unwrap_or_else(|| panic!("no section for {scene}"));
            let section = section.split("\n## ").next().unwrap();
            for (i, (name, what)) in RUBRIC.iter().enumerate() {
                let row = format!("| {} | {name}: {what} | _ |", i + 1);
                assert!(section.contains(&row), "{scene}: {row}");
                assert!(html.contains(&escape(name)), "{name}");
            }
            assert!(section.contains("| Location | Criterion | Fix |"));
        }
        assert_eq!(html.matches("<details class=\"rubric\"").count(), 2);
        assert_eq!(html.matches("<th>Location</th>").count(), 2);
        // Which path produced the pixels.
        assert!(html.contains("Pixels from: capture driver: BackendTestDriver::capture"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_scene_passes_at_sixteen_with_no_zero() {
        assert!(passes(&[2, 2, 2, 2, 2, 2, 1, 1, 1, 1]));
        assert!(!passes(&[2, 2, 2, 2, 2, 1, 1, 1, 1, 1])); // 15
        assert!(!passes(&[2, 2, 2, 2, 2, 2, 2, 2, 2, 0])); // 18, a zero
        assert!(passes(&[2; 10]));
    }
}
