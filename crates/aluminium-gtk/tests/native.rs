//! Native GTK tests: real widgets on a real (usually virtual) display,
//! driven through `GtkTestDriver`.
//!
//! GTK is single-threaded and must stay on the thread that initialized it,
//! so this file has its own harness (`harness = false`): every case runs in
//! turn on the main thread.
//!
//! Display: an existing `DISPLAY` or `WAYLAND_DISPLAY` is used as is.
//! Otherwise the harness starts a private `Xvfb` when one is installed (the
//! GitHub Ubuntu runners have it), so a plain `cargo test` exercises the
//! backend. With no display at all the suite is skipped, unless
//! `ALUMINIUM_GTK_REQUIRE_DISPLAY=1`, which turns that into a failure.
//!
//! Filter cases with a substring argument: `cargo test -p aluminium-gtk
//! --test native -- radio`.

#[cfg(target_os = "linux")]
#[path = "native/after_dialog.rs"]
mod after_dialog;
#[cfg(target_os = "linux")]
#[path = "native/alert_behavior.rs"]
mod alert_behavior;
#[cfg(target_os = "linux")]
#[path = "native/appliance_e.rs"]
mod appliance_e;
#[cfg(target_os = "linux")]
#[path = "native/apps.rs"]
mod apps;
#[cfg(target_os = "linux")]
#[path = "native/assist.rs"]
mod assist;
#[cfg(target_os = "linux")]
#[path = "native/behind.rs"]
mod behind;
#[cfg(target_os = "linux")]
#[path = "native/behind_again.rs"]
mod behind_again;
#[cfg(target_os = "linux")]
#[path = "native/cases.rs"]
mod cases;
#[cfg(target_os = "linux")]
#[path = "native/cell_grid.rs"]
mod cell_grid;
#[cfg(target_os = "linux")]
#[path = "native/chrome_d.rs"]
mod chrome_d;
#[cfg(target_os = "linux")]
#[path = "native/click_focus.rs"]
mod click_focus;
#[cfg(target_os = "linux")]
#[path = "native/composition.rs"]
mod composition;
#[cfg(target_os = "linux")]
#[path = "native/conformance.rs"]
mod conformance;
#[cfg(target_os = "linux")]
#[path = "native/dates.rs"]
mod dates;
#[cfg(target_os = "linux")]
#[path = "native/edit_menu.rs"]
mod edit_menu;
#[cfg(target_os = "linux")]
#[path = "native/fonts.rs"]
mod fonts;
#[cfg(target_os = "linux")]
#[path = "native/harness.rs"]
mod harness;
#[cfg(target_os = "linux")]
#[path = "native/hover.rs"]
mod hover;
#[cfg(target_os = "linux")]
#[path = "native/left_press.rs"]
mod left_press;
#[cfg(target_os = "linux")]
#[path = "native/list_rows.rs"]
mod list_rows;
#[cfg(target_os = "linux")]
#[path = "native/menu_focus.rs"]
mod menu_focus;
#[cfg(target_os = "linux")]
#[path = "native/overrides.rs"]
mod overrides;
#[cfg(target_os = "linux")]
#[path = "native/phase_d.rs"]
mod phase_d;
#[cfg(target_os = "linux")]
#[path = "native/pickers.rs"]
mod pickers;
#[cfg(target_os = "linux")]
#[path = "native/polish.rs"]
mod polish;
#[cfg(target_os = "linux")]
#[path = "native/press_cut.rs"]
mod press_cut;
#[cfg(target_os = "linux")]
#[path = "native/primitives.rs"]
mod primitives;
#[cfg(target_os = "linux")]
#[path = "native/review.rs"]
mod review;
#[cfg(target_os = "linux")]
#[path = "native/review_c.rs"]
mod review_c;
#[cfg(target_os = "linux")]
#[path = "native/review_d.rs"]
mod review_d;
#[cfg(target_os = "linux")]
#[path = "../../aluminium-core/tests/common/ring_pages.rs"]
mod ring_pages;
#[cfg(target_os = "linux")]
#[path = "../../aluminium-core/tests/common/ring_rule.rs"]
mod ring_rule;
#[cfg(target_os = "linux")]
#[path = "native/rings.rs"]
mod rings;
#[cfg(target_os = "linux")]
#[path = "../../aluminium-core/tests/common/split_toolbar.rs"]
mod split_toolbar;
#[cfg(target_os = "linux")]
#[path = "native/status_popover.rs"]
mod status_popover;
#[cfg(target_os = "linux")]
#[path = "native/table.rs"]
mod table;
#[cfg(target_os = "linux")]
#[path = "native/themed_d.rs"]
mod themed_d;
#[cfg(target_os = "linux")]
#[path = "native/toolbar.rs"]
mod toolbar;
#[cfg(target_os = "linux")]
#[path = "native/touch.rs"]
mod touch;
#[cfg(target_os = "linux")]
#[path = "native/tray.rs"]
mod tray;
#[cfg(target_os = "linux")]
#[path = "native/visible_edges.rs"]
mod visible_edges;
#[cfg(target_os = "linux")]
#[path = "native/vocabulary.rs"]
mod vocabulary;

fn main() {
    #[cfg(target_os = "linux")]
    {
        let code = harness::run(
            &[
                cases::ALL,
                vocabulary::CASES,
                review::CASES,
                behind::CASES,
                behind_again::CASES,
                composition::CASES,
                menu_focus::CASES,
                left_press::CASES,
                press_cut::CASES,
                click_focus::CASES,
                conformance::CASES,
                after_dialog::CASES,
                primitives::CASES,
                review_c::CASES,
                phase_d::CASES,
                chrome_d::CASES,
                review_d::CASES,
                themed_d::CASES,
                appliance_e::CASES,
                alert_behavior::CASES,
                visible_edges::CASES,
                overrides::CASES,
                dates::CASES,
                pickers::CASES,
                status_popover::CASES,
                hover::CASES,
                list_rows::CASES,
                fonts::CASES,
                edit_menu::CASES,
                cell_grid::CASES,
                table::CASES,
                toolbar::CASES,
                touch::CASES,
                assist::CASES,
                polish::CASES,
                rings::CASES,
            ]
            .concat(),
        );
        for dir in [appliance_e::pages_dir(), overrides::pages_dir()] {
            let _ = std::fs::remove_dir_all(dir);
        }
        std::process::exit(code);
    }
    #[cfg(not(target_os = "linux"))]
    println!("native GTK tests run on Linux only");
}
