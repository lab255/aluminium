//! Three-platform contact sheets (`DESIGN_SYSTEM.md` §9.3, WS-7 Phase E):
//! one PNG per scene with its captures side by side, a column per platform
//! (macOS, Linux, Windows) and a row per appearance (light, dark), at the
//! captures' own size, for the design lead's review and the owner's
//! sign-off. `tests/visual/contact-sheets.sh` builds them from a CI run.
//!
//! The captures are read from a directory per platform, as a visual report
//! writes them (`<scene>.actual.png`) or as the goldens hold them
//! (`<scene>.png`). A capture a platform lacks leaves its cell as a
//! striped placeholder, and the index says so.

use super::Image;
use std::path::{Path, PathBuf};

/// The gap between cells and around the sheet, in pixels.
pub const GAP: u32 = 24;
/// The sheet's background: a neutral mid grey that frames light and dark
/// captures alike.
pub const BACKGROUND: [u8; 4] = [128, 128, 128, 255];
/// The two shades of a missing cell's stripes.
const MISSING: [[u8; 4]; 2] = [[200, 60, 60, 255], [150, 40, 40, 255]];
/// The rows of a sheet.
pub const APPEARANCES: [&str; 2] = ["light", "dark"];

/// One platform's column: its title and where its captures are.
#[derive(Clone, Debug)]
pub struct Column {
    pub title: String,
    pub dir: PathBuf,
}

/// The capture of `scene` (with its appearance) in `dir`: the report's
/// `<scene>.actual.png`, else the golden's `<scene>.png`.
pub fn capture_in(dir: &Path, scene: &str) -> Option<Image> {
    [format!("{scene}.actual.png"), format!("{scene}.png")]
        .iter()
        .find_map(|file| Image::load(&dir.join(file)).ok())
}

/// The scenes (without their appearance) captured in any of `columns`
/// whose name is one of `prefixes` or starts with it and a `.`, sorted.
pub fn scenes(columns: &[Column], prefixes: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for column in columns {
        let Ok(entries) = std::fs::read_dir(&column.dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            let Some(stem) = file
                .strip_suffix(".actual.png")
                .or_else(|| file.strip_suffix(".png"))
            else {
                continue;
            };
            let Some(base) = APPEARANCES
                .iter()
                .find_map(|a| stem.strip_suffix(&format!(".{a}")))
            else {
                continue;
            };
            let wanted = prefixes.is_empty()
                || prefixes
                    .iter()
                    .any(|p| base == p || base.starts_with(&format!("{p}.")));
            if wanted && !out.iter().any(|s| s == base) {
                out.push(base.to_string());
            }
        }
    }
    out.sort();
    out
}

/// A scene's sheet: what it shows, cell by cell.
#[derive(Debug)]
pub struct Sheet {
    pub image: Image,
    /// `(appearance, column title)` of each cell with no capture.
    pub missing: Vec<(String, String)>,
}

/// Lay out `scene`'s sheet: one row per appearance, one column per
/// platform, each cell as large as the largest capture in its row and
/// column, the captures top-left in their cells.
pub fn sheet(scene: &str, columns: &[Column]) -> Sheet {
    let cells: Vec<Vec<Option<Image>>> = APPEARANCES
        .iter()
        .map(|a| {
            columns
                .iter()
                .map(|c| capture_in(&c.dir, &format!("{scene}.{a}")))
                .collect()
        })
        .collect();
    let widths: Vec<u32> = (0..columns.len())
        .map(|c| {
            cells
                .iter()
                .filter_map(|row| row[c].as_ref().map(|i| i.width))
                .max()
                .unwrap_or(0)
        })
        .collect();
    let heights: Vec<u32> = cells
        .iter()
        .map(|row| row.iter().flatten().map(|i| i.height).max().unwrap_or(0))
        .collect();
    // An empty column or row still shows its placeholder.
    let fallback = |values: &[u32]| values.iter().copied().max().unwrap_or(0).max(160);
    let widths: Vec<u32> = widths
        .iter()
        .map(|&w| if w == 0 { fallback(&widths) } else { w })
        .collect();
    let heights: Vec<u32> = heights
        .iter()
        .map(|&h| if h == 0 { fallback(&heights) } else { h })
        .collect();
    let width = GAP + widths.iter().map(|w| w + GAP).sum::<u32>();
    let height = GAP + heights.iter().map(|h| h + GAP).sum::<u32>();
    let mut image = Image::filled(width, height, BACKGROUND);
    let mut missing = Vec::new();
    let mut y = GAP;
    for (r, row) in cells.iter().enumerate() {
        let mut x = GAP;
        for (c, cell) in row.iter().enumerate() {
            match cell {
                Some(capture) => image.draw_over(capture, i64::from(x), i64::from(y)),
                None => {
                    stripes(&mut image, x, y, widths[c], heights[r]);
                    missing.push((APPEARANCES[r].to_string(), columns[c].title.clone()));
                }
            }
            x += widths[c] + GAP;
        }
        y += heights[r] + GAP;
    }
    Sheet { image, missing }
}

/// Diagonal stripes over a `w`×`h` cell at (`x`, `y`).
fn stripes(image: &mut Image, x: u32, y: u32, w: u32, h: u32) {
    for yy in y..(y + h).min(image.height) {
        for xx in x..(x + w).min(image.width) {
            let band = ((xx - x + yy - y) / 16) % 2;
            image.set_pixel(xx, yy, MISSING[band as usize]);
        }
    }
}

/// Write each scene's sheet as `<out>/<scene>.png` and an index,
/// `<out>/README.md`, that names the columns and rows and lists every
/// missing capture. `title` heads the index; `source` says where the
/// captures came from (a CI run). Returns the scenes written.
pub fn write(
    out: &Path,
    title: &str,
    source: &str,
    columns: &[Column],
    prefixes: &[String],
) -> Result<Vec<String>, String> {
    let scenes = scenes(columns, prefixes);
    if scenes.is_empty() {
        return Err("no captures of the scenes asked for".into());
    }
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let titles: Vec<&str> = columns.iter().map(|c| c.title.as_str()).collect();
    let mut index = format!(
        "# {title}\n\n{source}\n\nOne sheet per scene: a column per platform ({}), \
         a row per appearance (light, then dark), each capture at its own size \
         (1x) on a grey ground. A striped red cell has no capture. Built by \
         `tests/visual/contact-sheets.sh`.\n\n| Scene | Sheet | Missing |\n|---|---|---|\n",
        titles.join(", ")
    );
    for scene in &scenes {
        let sheet = sheet(scene, columns);
        let file = format!("{scene}.png");
        sheet.image.save(&out.join(&file))?;
        let missing: Vec<String> = sheet
            .missing
            .iter()
            .map(|(a, c)| format!("{c} {a}"))
            .collect();
        index.push_str(&format!(
            "| `{scene}` | [{file}]({file}) | {} |\n",
            if missing.is_empty() {
                "—".to_string()
            } else {
                missing.join(", ")
            }
        ));
    }
    std::fs::write(out.join("README.md"), index).map_err(|e| e.to_string())?;
    Ok(scenes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("alu-sheets-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn shade(w: u32, h: u32, v: u8) -> Image {
        Image::filled(w, h, [v, v, v, 255])
    }

    /// Cells are as large as the largest capture in their row and column;
    /// a capture sits top-left in its cell; a missing one is striped and
    /// listed; report and golden file names are both read.
    #[test]
    fn a_sheet_lays_the_platforms_out_side_by_side() {
        let root = dir("layout");
        let (mac, linux) = (root.join("mac"), root.join("linux"));
        std::fs::create_dir_all(&mac).unwrap();
        std::fs::create_dir_all(&linux).unwrap();
        shade(40, 30, 10)
            .save(&mac.join("app.light.actual.png"))
            .unwrap();
        shade(40, 30, 20)
            .save(&mac.join("app.dark.actual.png"))
            .unwrap();
        shade(50, 20, 30)
            .save(&linux.join("app.light.png"))
            .unwrap();
        let columns = [
            Column {
                title: "macOS".into(),
                dir: mac.clone(),
            },
            Column {
                title: "Linux".into(),
                dir: linux.clone(),
            },
        ];
        let sheet = sheet("app", &columns);
        assert_eq!(
            (sheet.image.width, sheet.image.height),
            (GAP + 40 + GAP + 50 + GAP, GAP + 30 + GAP + 30 + GAP)
        );
        assert_eq!(sheet.image.pixel(GAP, GAP)[0], 10);
        assert_eq!(sheet.image.pixel(GAP, GAP + 30 + GAP)[0], 20);
        assert_eq!(sheet.image.pixel(GAP + 40 + GAP, GAP)[0], 30);
        // Below the shorter Linux capture: the ground.
        assert_eq!(sheet.image.pixel(GAP + 40 + GAP, GAP + 25), BACKGROUND);
        // Linux dark is missing.
        let cell = sheet.image.pixel(GAP + 40 + GAP + 1, GAP + 30 + GAP + 1);
        assert!(MISSING.contains(&cell), "{cell:?}");
        assert_eq!(sheet.missing, [("dark".to_string(), "Linux".to_string())]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Only the scenes asked for, by example or by full name, each once;
    /// the index lists them and what is missing.
    #[test]
    fn sheets_are_written_for_the_scenes_asked_for() {
        let root = dir("write");
        let mac = root.join("mac");
        std::fs::create_dir_all(&mac).unwrap();
        for scene in [
            "gallery.light",
            "gallery.dark",
            "gallery.forms.light",
            "gallery-old.light",
            "counter.light",
        ] {
            shade(8, 8, 50)
                .save(&mac.join(format!("{scene}.actual.png")))
                .unwrap();
        }
        std::fs::write(mac.join("gallery.light.layout.txt"), "x").unwrap();
        let columns = [
            Column {
                title: "macOS".into(),
                dir: mac,
            },
            Column {
                title: "Windows".into(),
                dir: root.join("none"),
            },
        ];
        assert_eq!(
            scenes(&columns, &["gallery".to_string()]),
            ["gallery", "gallery.forms"]
        );
        let out = root.join("out");
        let written = write(&out, "Sheets", "From run 1.", &columns, &["gallery".into()]).unwrap();
        assert_eq!(written, ["gallery", "gallery.forms"]);
        assert!(out.join("gallery.png").exists() && out.join("gallery.forms.png").exists());
        let index = std::fs::read_to_string(out.join("README.md")).unwrap();
        assert!(
            index.contains(
                "| `gallery` | [gallery.png](gallery.png) | Windows light, Windows dark |"
            ),
            "{index}"
        );
        assert!(index.contains("macOS, Windows"), "{index}");
        assert!(write(&out, "t", "s", &columns, &["nothing".into()]).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
