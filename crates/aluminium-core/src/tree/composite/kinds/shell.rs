//! Kinds for the app shell's views: navigation split, sidebar, tabs and
//! status bar.

use std::rc::Rc;

use super::pick;
use crate::components::shell::{
    Inspector, NavigationSplit, Sidebar, SidebarItem, SidebarSection, StatusBar, Tab, Tabs,
    TabsStyle,
};
use crate::protocol::Icon;
use crate::tree::composite::PropDefault;
use crate::tree::composite::{
    Composite, CompositeSpec, FieldSpec, PropSpec, PropType, Record, SlotChild, SlotSpec,
};
use crate::tree::NodeEventKind;
use crate::view::{Column, View};

// --- Navigation split -------------------------------------------------------

/// A slot's first child as a builder closure, or an empty column.
fn first_builder(c: &Composite, name: &str) -> impl Fn() -> View + 'static {
    let child: Option<Rc<SlotChild>> = c.first(name).map(Rc::new);
    move || match &child {
        Some(child) => child.view(),
        None => Column::new().into(),
    }
}

pub(crate) static NAVIGATION_SPLIT: CompositeSpec = CompositeSpec::new(
    "NavigationSplit",
    "components::shell::NavigationSplit",
    |c| {
        let mut split =
            NavigationSplit::new(first_builder(c, "sidebar"), first_builder(c, "content"))
                .collapse_below(c.number("collapseBelow") as f32);
        if let Some(name) = c.opt_text("autosave") {
            split = split.autosave(name);
        }
        if c.first("inspector").is_some() {
            split = split.inspector(
                Inspector::new(first_builder(c, "inspector"))
                    .collapse_below(c.number("inspectorCollapseBelow") as f32),
            );
        }
        split.into()
    },
)
.doc(
    "A sidebar, content and an optional inspector on a split view. Below \
     `collapseBelow` the sidebar collapses; a Show Sidebar item in the window's \
     toolbar (or, without one, a sidebar button above the content) shows it.",
)
.props(&[
    PropSpec::number(
        "collapseBelow",
        crate::components::shell::COMPACT_WIDTH as f64,
        "The window width below which the sidebar collapses.",
    ),
    PropSpec::number(
        "inspectorCollapseBelow",
        crate::components::shell::INSPECTOR_WIDTH as f64,
        "The window width below which the inspector hides.",
    ),
    PropSpec::opt_text("autosave", "A name to save the divider positions under."),
])
.slots(&[
    SlotSpec::new("sidebar", "The sidebar (a `Sidebar`, usually)."),
    SlotSpec::new("content", "The content pane."),
    SlotSpec::new("inspector", "The trailing inspector pane, if any."),
]);

// --- Sidebar ------------------------------------------------------------------

const ITEM_FIELDS: &[FieldSpec] = &[
    FieldSpec::text("key"),
    FieldSpec::text("title"),
    FieldSpec::text("icon"),
    FieldSpec::text("badge"),
    FieldSpec::text("section"),
];

fn sidebar_item(i: usize, record: &Record) -> SidebarItem<String> {
    let key = record.text("key").unwrap_or_else(|| i.to_string());
    let mut item = SidebarItem::new(key, record.text("title").unwrap_or_default());
    if let Some(icon) = record.text("icon").and_then(|name| Icon::from_name(&name)) {
        item = item.icon(icon);
    }
    if let Some(badge) = record.text("badge") {
        item = item.badge(badge);
    }
    item
}

pub(crate) static SIDEBAR: CompositeSpec =
    CompositeSpec::new("Sidebar", "components::shell::Sidebar", |c| {
        let selected = c.bound_reporting::<Option<String>>("selected", {
            let emit = c.emitter_with(NodeEventKind::Selected);
            move |key: Option<String>| emit(key.into_iter().collect())
        });
        let mut sidebar = Sidebar::new(selected);
        // Consecutive items with the same `section` share a section; an
        // item without one is in an untitled section.
        let mut current: Option<(Option<String>, SidebarSection<String>)> = None;
        for (i, record) in c.records("items").iter().enumerate() {
            let title = record.text("section");
            let item = sidebar_item(i, record);
            match &mut current {
                Some((open, section)) if *open == title => section.items.push(item),
                _ => {
                    if let Some((_, section)) = current.take() {
                        sidebar = sidebar.section(section);
                    }
                    let section = match &title {
                        Some(t) => SidebarSection::new(t.clone()),
                        None => SidebarSection::untitled(),
                    };
                    current = Some((title, section.item(item)));
                }
            }
        }
        if let Some((_, section)) = current {
            sidebar = sidebar.section(section);
        }
        for (i, record) in c.records("footer").iter().enumerate() {
            sidebar = sidebar.footer(sidebar_item(i, record));
        }
        if let Some(label) = c.opt_text("label") {
            sidebar = sidebar.label(label);
        }
        sidebar.into()
    })
    .doc(
        "Sections of destinations with one selection. Reports `Selected` with the \
     destination's key when the user chooses one.",
    )
    .props(&[
        PropSpec::new(
            "items",
            PropType::Records(ITEM_FIELDS),
            PropDefault::Null,
            "The destinations: records with a `key` (its index when unset), `title`, \
         `icon` (a symbol name), `badge` and `section` (consecutive items with the \
         same section title share a section; none: untitled).",
        ),
        PropSpec::new(
            "footer",
            PropType::Records(ITEM_FIELDS),
            PropDefault::Null,
            "Destinations pinned at the foot of the sidebar, sharing the selection.",
        ),
        PropSpec::opt_text("label", "The sidebar's accessible name."),
        PropSpec::opt_text(
            "selected",
            "The current destination's key; the user's choice writes it back.",
        )
        .bound(),
    ])
    .events(&["Selected"]);

// --- Tabs -----------------------------------------------------------------------

const TAB_FIELDS: &[FieldSpec] = &[
    FieldSpec::text("key"),
    FieldSpec::text("title"),
    FieldSpec::text("icon"),
];

pub(crate) static TABS: CompositeSpec =
    CompositeSpec::new("Tabs", "components::shell::Tabs", |c| {
        let selected = c.bound_reporting::<String>("selected", {
            let emit = c.emitter_with(NodeEventKind::Selected);
            move |key: String| emit(vec![key])
        });
        let style = pick(
            c,
            "style",
            &[
                ("Automatic", TabsStyle::Automatic),
                ("Segmented", TabsStyle::Segmented),
                ("Bar", TabsStyle::Bar),
            ],
        );
        let mut tabs = Tabs::new(selected).style(style).label(c.text("label"));
        // Each `content` child is the content of the tab at its index.
        let contents = c.slot("content");
        let mut contents = contents.into_iter().map(Rc::new);
        for (i, record) in c.records("tabs").iter().enumerate() {
            let key = record.text("key").unwrap_or_else(|| i.to_string());
            let content = contents.next();
            let mut tab =
                Tab::new(
                    key,
                    record.text("title").unwrap_or_default(),
                    move || match &content {
                        Some(child) => child.view(),
                        None => Column::new().into(),
                    },
                );
            if let Some(icon) = record.text("icon").and_then(|name| Icon::from_name(&name)) {
                tab = tab.icon(icon);
            }
            tabs = tabs.tab(tab);
        }
        tabs.into()
    })
    .doc(
        "Peer views, one current. Each tab's content is kept while another is \
     current. Reports `Selected` with the tab's key when the user switches.",
    )
    .props(&[
        PropSpec::new(
            "tabs",
            PropType::Records(TAB_FIELDS),
            PropDefault::Null,
            "The tabs: records with a `key` (its index when unset), `title` and `icon`; \
         the `content` slot child at the same index is the tab's content.",
        ),
        PropSpec::text(
            "selected",
            "The current tab's key; the user's choice writes it back. Set it to a tab's key.",
        )
        .bound(),
        PropSpec::choice(
            "style",
            &["Automatic", "Segmented", "Bar"],
            "Automatic",
            "How the tab strip is presented.",
        ),
        PropSpec::new(
            "label",
            PropType::Text,
            PropDefault::Text("Tabs"),
            "The tab strip's accessible name.",
        ),
    ])
    .slots(&[SlotSpec::new(
        "content",
        "The tabs' contents, in the order of `tabs`.",
    )])
    .events(&["Selected"]);

// --- Status bar -----------------------------------------------------------------

pub(crate) static STATUS_BAR: CompositeSpec =
    CompositeSpec::new("StatusBar", "components::shell::StatusBar", |c| {
        let mut bar = StatusBar::new();
        if let Some(text) = c.opt_text("text") {
            bar = bar.text(text);
        }
        for child in c.slot("leading") {
            bar = bar.leading(child.view());
        }
        if let Some(text) = c.opt_text("trailingText") {
            bar = bar.trailing_text(text);
        }
        for child in c.slot("trailing") {
            bar = bar.trailing(child.view());
        }
        bar.into()
    })
    .doc(
        "Leading and trailing status items along the bottom of a window. Not shown \
         on GNOME, which has no status bars.",
    )
    .props(&[
        PropSpec::opt_text("text", "Leading status text, before the leading items."),
        PropSpec::opt_text(
            "trailingText",
            "Trailing status text, before the trailing items.",
        ),
    ])
    .slots(&[
        SlotSpec::new("leading", "Leading status items."),
        SlotSpec::new("trailing", "Trailing status items."),
    ]);
