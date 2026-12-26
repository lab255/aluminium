//! A window with a sidebar that collapses and a toolbar with search fields,
//! built in Rust and by an ops client: the backends' native tests of the
//! items that stay (docs/BACKEND_CONTRACT.md, "Toolbars") include this file.

use aluminium_core::components::shell::{NavigationSplit, Toolbar, ToolbarItem};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{ToolbarPlacement, WindowId};
use aluminium_core::tree::composite::{lookup, Value};
use aluminium_core::tree::{NodeId, Op, ToolbarItemRoleSpec, ToolbarItemSpec, WindowOptions};

/// The sidebar is beside the content at this window width, and collapsed at
/// the others: at `NARROW` the toolbar has room for its fields, at `TINY`
/// it has not.
pub const WIDE: f32 = 1000.0;
pub const NARROW: f32 = 580.0;
pub const TINY: f32 = 300.0;
pub const HEIGHT: f32 = 400.0;
/// The window's least size, below any the tests ask for.
const MIN: f32 = 100.0;

/// The toolbar's search fields, by prompt, in order.
pub const FIELDS: [&str; 2] = ["Filter", "Find"];
pub const SHOW_SIDEBAR: &str = "Show Sidebar";

/// The window in Rust. The `client`'s has to be opened with [`client_ops`]:
/// apply them to the core and flush.
pub fn app(client: bool) -> App {
    if client {
        return App::new();
    }
    let search = |prompt: &str| ToolbarItem::search(prompt).placement(ToolbarPlacement::Search);
    App::new().window(
        Window::new("Mail", || {
            NavigationSplit::new(|| Text::new("The sidebar"), || Text::new("Content")).into()
        })
        .size(WIDE, HEIGHT)
        .min_size(MIN, MIN)
        .toolbar(move || {
            Toolbar::new()
                .item(search(FIELDS[0]))
                .item(search(FIELDS[1]))
                .into()
        }),
    )
}

pub fn client_ops() -> Vec<Op> {
    let create = |id: u64, kind: &str| Op::CreateNode {
        id: NodeId(id),
        kind: lookup(kind).expect("a kind").kind.node_kind(),
    };
    let text = |id: u64, text: &str| Op::SetCompositeProp {
        id: NodeId(id),
        name: "text".into(),
        value: Value::Text(text.into()),
    };
    let slot = |slot: &str, child: u64| Op::InsertSlotChild {
        parent: NodeId(1),
        slot: slot.into(),
        child: NodeId(child),
        before: None,
    };
    let search = |prompt: &str| {
        let mut item = ToolbarItemSpec::new(ToolbarItemRoleSpec::Search {
            id: prompt.to_lowercase(),
            placeholder: prompt.into(),
            text: String::new(),
        });
        item.placement = Some(ToolbarPlacement::Search);
        item
    };
    let mut options = WindowOptions::new("Mail").size(WIDE, HEIGHT);
    (options.min_width, options.min_height) = (MIN, MIN);
    vec![
        create(1, "NavigationSplit"),
        create(2, "Text"),
        text(2, "The sidebar"),
        create(3, "Text"),
        text(3, "Content"),
        slot("sidebar", 2),
        slot("content", 3),
        Op::OpenWindow {
            window: WindowId(1),
            options,
            root: NodeId(1),
        },
        Op::SetToolbar {
            window: WindowId(1),
            items: FIELDS.iter().map(|prompt| search(prompt)).collect(),
        },
    ]
}
