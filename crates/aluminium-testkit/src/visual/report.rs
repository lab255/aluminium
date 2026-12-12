//! The HTML diff report: one row per scene with its outcome, the
//! baseline, the capture and the difference mask, uploaded by CI as an
//! artifact on every run.

use super::{Outcome, SceneResult, Tolerance};
use std::fmt::Write as _;
use std::path::Path;

/// Write `index.html` and each scene's images into `dir`. Returns the
/// report's path.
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
        let _ = writeln!(
            rows,
            "<tr class=\"{class}\"><th>{}<br><a href=\"{layout_file}\">layout</a></th>\
             <td>{}<pre>{}</pre></td>{}</tr>",
            escape(name),
            escape(r.outcome.label()),
            escape(&r.outcome.detail()),
            cells.join("")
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
         <table><tr><th>Scene</th><th>Outcome</th><th>Baseline</th><th>Capture</th><th>Difference</th></tr>\n{rows}</table>\n",
        summary.join(", "),
        tolerance.delta_e,
        tolerance.ignore_antialiasing,
        tolerance.max_fraction * 100.0,
        tolerance.max_region,
        title = escape(title),
    );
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
