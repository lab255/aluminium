//! Shared by the gallery's tests: the app mounted headless, optionally
//! under one platform's metrics, layout table and idiom.

#![allow(dead_code)]

use aluminium::headless::{headless_capabilities, HeadlessUi};
use aluminium::runtime::UiCore;
use aluminium::theme::{Idiom, LayoutMetrics, Platform, Theme};
use aluminium::{
    Appearance, ControlMetrics, ControlSize, DefaultMetrics, PlatformMetrics, PointerButton, Rgba,
    SystemColor, TextStyle, WidgetKind, WindowId,
};

use super::gallery;

/// The gallery's only window.
pub const W: WindowId = WindowId(1);

/// The three platforms, with their names.
pub const PLATFORMS: [(&str, Platform); 3] = [
    ("macos", Platform::MacOS),
    ("windows", Platform::Windows),
    ("gnome", Platform::Linux),
];

/// The headless default metrics, reporting `platform` and its layout
/// table, so the core's platform conventions (the menu bar, Return, the
/// primary menu) follow it.
pub struct On(pub Platform);

impl PlatformMetrics for On {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> TextStyle {
        DefaultMetrics.body_font()
    }
    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        DefaultMetrics.system_color(color, appearance)
    }
    fn platform(&self) -> Platform {
        self.0
    }
    fn layout_metrics(&self) -> LayoutMetrics {
        LayoutMetrics::for_platform(self.0)
    }
}

/// The gallery as `main` runs it, headless with the default metrics.
pub fn mount() -> HeadlessUi {
    HeadlessUi::new(gallery::app())
}

/// The gallery on `platform`: its metrics, and a theme with its layout
/// table and idiom. With `menu_bar: false` the backend has no menu bar
/// (Windows and GNOME apps), so commands go to the toolbar and the
/// primary menu.
pub fn mount_on(platform: Platform, menu_bar: bool) -> HeadlessUi {
    let theme = Theme::macos()
        .with_layout(LayoutMetrics::for_platform(platform))
        .with_idiom(Idiom::for_platform(platform));
    let core = UiCore::new(gallery::app().theme(theme));
    core.set_metrics(On(platform));
    let mut capabilities = headless_capabilities();
    capabilities.menu_bar = menu_bar;
    let mut ui = HeadlessUi::from_core(core, capabilities);
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    ui
}

/// Click the visible widget showing `text` with the primary button, at
/// its centre, through pointer events (a list row selects on a press).
/// When several show it (a sidebar row and its page's heading), the
/// leftmost, then topmost, is clicked: the sidebar row. The choice must
/// not depend on the widget map's order, or the snapshots would flake.
pub fn click_text(ui: &mut HeadlessUi, text: &str) {
    let id = ui
        .widgets
        .iter()
        .filter(|(id, w)| w.text == text && !ui.is_hidden(**id))
        .map(|(id, _)| *id)
        .min_by(|a, b| {
            let (fa, fb) = (ui.absolute_frame(*a), ui.absolute_frame(*b));
            (fa.x, fa.y, a.0)
                .partial_cmp(&(fb.x, fb.y, b.0))
                .expect("finite frames")
        })
        .unwrap_or_else(|| panic!("no visible {text:?}"));
    let f = ui.absolute_frame(id);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    let window = ui.window_of(id);
    ui.pointer_down(window, x, y, PointerButton::Primary);
    ui.pointer_up(window, x, y, PointerButton::Primary);
}

/// Select `destination` in the sidebar, by clicking its row.
pub fn go(ui: &mut HeadlessUi, destination: gallery::Destination) {
    click_text(ui, destination.title());
    assert!(
        ui.find_by_test_id(&format!("nav.{}", destination.id()))
            .is_some(),
        "{destination:?}: its page is shown"
    );
}

/// Show the collapsed sidebar with the window's Show Sidebar toggle: the
/// shell toolbar's item (WS-10B2), a native toolbar item where the backend
/// has toolbars and the composed toolbar's button where it has none.
pub fn show_sidebar(ui: &mut HeadlessUi) {
    if let Some(item) = ui.toolbar_item(W, "Show Sidebar").map(|i| i.id) {
        ui.click_toolbar(W, item)
            .expect("the Show Sidebar toolbar item");
        return;
    }
    let id = ui
        .widgets
        .iter()
        .find(|(id, w)| w.a11y_label.as_deref() == Some("Show Sidebar") && !ui.is_hidden(**id))
        .map(|(id, _)| *id)
        .expect("a Show Sidebar toggle");
    let f = ui.absolute_frame(id);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    ui.pointer_down(W, x, y, PointerButton::Primary);
    ui.pointer_up(W, x, y, PointerButton::Primary);
}
