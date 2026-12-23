//! The cell grid at twice the body font (`WAVE6.md` §1.3, rule 3): a
//! preset's 26 pt body, with nothing clipped. Cells are measured from that
//! font, so a fixed grid is whole cells of it, and the fallback's labels
//! (the `cell_grid` capability off) hold their lines.

use aluminium_core::cells::{CellGridHandle, GridSize};
use aluminium_core::headless::headless_capabilities;
use aluminium_core::prelude::*;
use aluminium_core::protocol::*;
use aluminium_core::PlatformMetrics;
use aluminium_testkit::polish::{self, MountOptions, Preset};

const COLUMNS: u16 = 40;
const ROWS: u16 = 6;

fn grid(handle: &CellGridHandle) -> View {
    Column::new()
        .padding(10.0)
        .child(Text::new("Console"))
        .child(
            CellGrid::new(handle)
                .label("console")
                .size(GridSize::Fixed {
                    columns: COLUMNS,
                    rows: ROWS,
                })
                .test_id("console"),
        )
        .into()
}

fn mount(preset: Preset, native: bool) -> (polish::Layout, CellGridHandle) {
    let handle = CellGridHandle::new();
    handle.sender().update(|f| {
        f.put(0, 0, "cargo build --release", CellStyle::new());
        f.put(1, 0, "   Compiling aluminium v0.1.0", CellStyle::new());
        f.put(2, 0, "wide: 漢字かな", CellStyle::new());
    });
    let mut capabilities = headless_capabilities();
    capabilities.cell_grid = native;
    let options = MountOptions::new(preset, (900.0, 700.0))
        .text_scale(2.0)
        .capabilities(capabilities);
    let content = handle.clone();
    let layout = polish::mount_with(options, move || grid(&content));
    (layout, handle)
}

#[test]
fn nothing_is_clipped_at_twice_the_body_font() {
    for preset in Preset::ALL {
        for native in [true, false] {
            let (layout, _handle) = mount(preset, native);
            assert_eq!(
                polish::no_clipped_text(&layout),
                [],
                "{preset} native {native}"
            );
            let body = layout.metrics.body_font().size;
            assert_eq!(body, 26.0, "{preset}: the 200% body font");
            let style = TextStyle::new(body).family(FontFamily::Mono);
            let scale = layout.windows[0].scale;
            let cell = HeuristicMeasurer::for_platform(layout.metrics.platform())
                .cell_metrics(&style, scale);
            if native {
                // The grid is whole cells of the 26 pt font.
                let node = layout
                    .nodes
                    .iter()
                    .find(|n| n.kind == WidgetKind::CellGrid)
                    .expect("a native grid");
                assert!(
                    (node.frame.width - COLUMNS as f32 * cell.width).abs() < 0.01
                        && (node.frame.height - ROWS as f32 * cell.height).abs() < 0.01,
                    "{preset}: {:?} for {cell:?}",
                    node.frame
                );
            } else {
                // The fallback's labels carry the lines, in the grid's font.
                let lines: Vec<&polish::Node> = layout
                    .nodes
                    .iter()
                    .filter(|n| n.kind == WidgetKind::Label && n.text.contains("Compiling"))
                    .collect();
                assert_eq!(lines.len(), 1, "{preset}: the fallback shows the output");
                assert_eq!(lines[0].font.size, body, "{preset}");
            }
        }
    }
}
