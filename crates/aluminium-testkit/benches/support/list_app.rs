//! The 1,000-row list app the `list` bench measures, shared with
//! `tests/bench_list.rs`, which checks a mount frees what it allocates.

use aluminium_core::headless::headless_capabilities;
use aluminium_core::prelude::*;
use aluminium_core::reactive::{create_scope, dispose_scope, Scope};
use aluminium_core::{HeuristicMeasurer, UiCore};
use std::hint::black_box;

pub const ROWS: u32 = 1_000;

#[derive(Clone)]
pub struct Item {
    pub id: u32,
    pub title: String,
}

pub fn items(generation: u32) -> Vec<Item> {
    (0..ROWS)
        .map(|id| Item {
            id,
            title: format!("Row {id} · revision {generation}"),
        })
        .collect()
}

fn row(item: &Item) -> View {
    Row::new()
        .gap(8.0)
        .child(Text::new(item.title.clone()))
        .child(Button::new("Remove"))
        .into()
}

/// A started core showing the list, and the signal that drives it. The
/// signal lives in its own reactive scope, disposed when the mount drops,
/// so repeated mounts do not keep their rows for the thread's lifetime.
pub struct Mount {
    pub core: UiCore,
    pub list: Signal<Vec<Item>>,
    scope: Scope,
}

impl Drop for Mount {
    fn drop(&mut self) {
        dispose_scope(self.scope);
    }
}

pub fn mount() -> Mount {
    let (scope, list) = create_scope(|| signal(items(0)));
    let app = App::new().window(
        Window::new("Bench", move || {
            Scroll::new(list_keyed(
                move || list.get(),
                |item| item.id,
                |_, item| row(item),
            ))
            .into()
        })
        .size(600.0, 800.0),
    );
    let core = UiCore::new(app);
    core.set_measurer(HeuristicMeasurer);
    core.set_capabilities(headless_capabilities());
    black_box(core.init());
    Mount { core, list, scope }
}
